//! piqueld uses HTTP-01 for exact public names served directly and DNS-01 for
//! private domains and public wildcards. The apps node issues Tailscale
//! Service certificates. DNS credentials stay in the daemon.
//!
//! A DNS-01 certificate covers the wildcard of a hostname's parent when that
//! parent lies inside the provider's zone, otherwise the exact hostname.
//!
//! ```text
//! admin.piquel.fr, staging.piquel.fr         -> *.piquel.fr
//! auth.staging.piquel.fr, *.staging.piquel.fr -> *.staging.piquel.fr
//! piquel.fr (parent `fr` is outside the zone) -> piquel.fr
//! ```
//!
//! Issuance and renewal are daemon-scoped journal actions with
//! `ingress_certificate_*` phases. Files live under `<data_dir>/ingress`:
//!
//! ```text
//! acme/account-<directory hash>.json        ACME account key (0600)
//! certificates/<name>.pem                   private key, then chain (0600)
//! ```
//!
//! where `<name>` is the hostname, or `_wildcard.<parent>` for wildcards.

use super::{
    Ingress,
    backoff::{Backoff, BackoffPolicy},
    wire::Journaled,
};
use super::{IngressError, Result};
use instant_acme::{
    Account, AuthorizationStatus, ChallengeType, Identifier, NewAccount, NewOrder, OrderStatus,
    RetryPolicy,
};
use piqueld_config::directories::PrivateFile;
use piqueld_config::dns::{
    Checked, Dns, ZoneError,
    provider::{DnsError, DnsProvider, DnsProviderConfig, Record, RecordId, Zone},
};
use piqueld_core::ErrorChain as _;
use piqueld_core::Phase;
use piqueld_core::{
    api::{AcmeSettings, CertificateStatus, DnsStatus},
    manifest::{Hostname, RouteHostname, TailnetService},
    observability::DiagnosticCode,
};
use piqueld_store::{ingress::AcmeChallenge, now_ms};
use rcgen::{CertificateParams, DistinguishedName, KeyPair, PKCS_ECDSA_P384_SHA384};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

/// A failing certificate this close to expiry raises a daemon condition.
const EXPIRY_WARNING_MS: i64 = 14 * 24 * 3600 * 1000;
/// Retries of a failed certificate order.
const ISSUANCE_BACKOFF: BackoffPolicy = BackoffPolicy {
    first_ms: 5 * 60 * 1000,
    max_ms: 6 * 3600 * 1000,
};
/// Retries of a Tailscale Service's certificate the apps node failed to hand
/// over, short so an approval in the admin console is soon noticed.
const TAILNET_BACKOFF: BackoffPolicy = BackoffPolicy {
    first_ms: 60 * 1000,
    max_ms: 10 * 60 * 1000,
};
/// Longest the apps node may take to hand over a certificate, issuing it
/// first if needed.
const TAILNET_TIMEOUT: Duration = Duration::from_mins(2);
/// Retries of a leftover challenge record that failed to delete.
const CHALLENGE_BACKOFF: BackoffPolicy = BackoffPolicy {
    first_ms: 60 * 1000,
    max_ms: 3600 * 1000,
};
/// Longest wait for one ACME step, polling included: instant-acme's HTTP
/// client has no deadline of its own.
const ACME_TIMEOUT: Duration = Duration::from_mins(2);
/// Longest a DNS-01 record may take to become visible before the challenge is
/// given up.
const PROPAGATION_TIMEOUT: Duration = Duration::from_mins(10);

/// The gateway sends HTTP-01 requests here during validation.
pub(super) const CHALLENGE_SOCKET: &str = "acme.sock";

/// The single name a certificate covers.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum CertificateName {
    /// `*.<parent>`, covering every direct child of the parent.
    Wildcard(Hostname),
    /// One exact hostname.
    Exact(Hostname),
}

impl CertificateName {
    /// Whether Tailscale issues this certificate, a Tailscale Service's,
    /// rather than the ACME CA.
    fn tailnet(&self) -> bool {
        matches!(self, Self::Exact(hostname) if RouteHostname::from(hostname.clone()).tailnet_service().is_some())
    }

    /// The name covering `hostname`, which belongs to `zone`.
    pub(crate) fn covering(hostname: &RouteHostname, zone: &Hostname) -> Self {
        if let Some(parent) = hostname.wildcard() {
            return Self::Wildcard(parent);
        }
        let hostname = hostname.domain();
        match hostname.parent() {
            Some(parent) if parent.is_within(zone) => Self::Wildcard(parent),
            _ => Self::Exact(hostname),
        }
    }

    /// The domain whose `_acme-challenge` record proves control.
    fn domain(&self) -> &Hostname {
        match self {
            Self::Wildcard(domain) | Self::Exact(domain) => domain,
        }
    }

    /// The DNS-01 challenge record name.
    fn challenge(&self) -> String {
        format!("_acme-challenge.{}", self.domain())
    }

    /// Storage file name. Hostnames cannot contain `_`, so the wildcard
    /// prefix never collides with an exact name.
    fn file(&self) -> String {
        match self {
            Self::Wildcard(parent) => format!("_wildcard.{parent}.pem"),
            Self::Exact(hostname) => format!("{hostname}.pem"),
        }
    }

    /// Parses a storage file name.
    fn from_file(file: &str) -> Option<Self> {
        let name = file.strip_suffix(".pem")?;
        match name.strip_prefix("_wildcard.") {
            Some(parent) => Hostname::parse(parent).ok().map(Self::Wildcard),
            None => Hostname::parse(name).ok().map(Self::Exact),
        }
    }
}

/// `*.example.com` or `example.com`.
impl std::fmt::Display for CertificateName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Wildcard(parent) => write!(f, "*.{parent}"),
            Self::Exact(hostname) => hostname.fmt(f),
        }
    }
}

/// A new private key and the request for a certificate of one name, which
/// finalizes an ACME order.
struct SigningRequest {
    /// PEM PKCS#8 private key, wiped from memory when dropped.
    key: Zeroizing<String>,
    /// DER certificate signing request, signed by the key.
    der: Vec<u8>,
}

impl SigningRequest {
    /// Generates an ECDSA P-384 key and its request for a certificate of
    /// `name` alone, with an empty subject.
    fn new(name: &CertificateName) -> Result<Self> {
        let key =
            KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).map_err(IngressError::SigningRequest)?;
        let mut params =
            CertificateParams::new(vec![name.to_string()]).map_err(IngressError::SigningRequest)?;
        params.distinguished_name = DistinguishedName::new();
        let request = params
            .serialize_request(&key)
            .map_err(IngressError::SigningRequest)?;
        Ok(Self {
            key: Zeroizing::new(key.serialize_pem()),
            der: request.der().to_vec(),
        })
    }
}

/// A stored certificate chain and its private key.
#[derive(Clone)]
struct Stored {
    /// PEM chain, leaf first.
    chain: String,
    /// PEM private key, wiped from memory when dropped.
    key: Zeroizing<String>,
    /// When the certificate becomes valid, in Unix milliseconds.
    not_before_ms: i64,
    /// When the certificate expires, in Unix milliseconds.
    not_after_ms: i64,
}

impl Stored {
    /// Starts the chain in a stored file; the private key precedes it.
    const CHAIN_START: &str = "-----BEGIN CERTIFICATE-----";

    /// The stored file: the private key, then the chain.
    fn bundle(&self) -> Zeroizing<String> {
        Self::joined(&[self.key.trim_end(), "\n", &self.chain])
    }

    /// `parts` joined in one buffer sized to fit them, so building a text
    /// holding the key leaves no unwiped copy of it behind.
    fn joined(parts: &[&str]) -> Zeroizing<String> {
        let size = parts.iter().map(|part| part.len()).sum();
        let mut joined = Zeroizing::new(String::with_capacity(size));
        for part in parts {
            joined.push_str(part);
        }
        joined
    }

    /// Parses a file written by [`Self::bundle`], or a key pair the apps node
    /// hands over, which has the same layout: a PEM private key, PKCS#8 or
    /// SEC 1, then the chain.
    fn from_bundle(bundle: &str) -> Result<Self> {
        let start = bundle
            .find(Self::CHAIN_START)
            .filter(|&start| !bundle[..start].trim().is_empty())
            .ok_or(IngressError::NoPrivateKey)?;
        let (key, chain) = bundle.split_at(start);
        Self::parse(chain.to_owned(), Self::joined(&[key.trim_end(), "\n"]))
    }

    /// Reads the leaf's validity period.
    fn parse(chain: String, key: Zeroizing<String>) -> Result<Self> {
        let crate::certificate::Validity {
            not_before_ms,
            not_after_ms,
        } = crate::certificate::Validity::of_leaf(chain.as_bytes())
            .map_err(IngressError::DecodeCertificate)?;
        Ok(Self {
            chain,
            key,
            not_before_ms,
            not_after_ms,
        })
    }

    /// Reads Caddy's chain and key for `host`. Returns `None` outside the validity
    /// period, for a mismatched key or unless the sole alternative name is `host`.
    /// Returns an error if either file cannot be read or decoded.
    fn legacy(path: &std::path::Path, host: &Hostname, now: i64) -> Result<Option<Self>> {
        let chain = std::fs::read_to_string(path.join(format!("{host}.crt")))?;
        let key = Zeroizing::new(std::fs::read_to_string(path.join(format!("{host}.key")))?);
        let stored = Self::parse(chain, key)?;
        if !(stored.not_before_ms..stored.not_after_ms).contains(&now) {
            return Ok(None);
        }
        let leaf = openssl::x509::X509::from_pem(stored.chain.as_bytes())?;
        let private = openssl::pkey::PKey::private_key_from_pem(stored.key.as_bytes())?;
        let valid = leaf
            .subject_alt_names()
            .is_some_and(|names| names.len() == 1 && names[0].dnsname() == Some(host.as_str()))
            && leaf.public_key()?.public_eq(&private);
        Ok(valid.then_some(stored))
    }

    /// Less than a third of the certificate's lifetime remains.
    fn due(&self, now_ms: i64) -> bool {
        (self.not_after_ms - now_ms) * 3 < self.not_after_ms - self.not_before_ms
    }
}

/// Who issues a hostname's certificate.
#[derive(Clone)]
enum Issuer {
    /// A public exact hostname served directly on port 80.
    Http,
    /// The ACME CA, through a DNS-01 challenge in `zone`, which `provider`
    /// holds.
    Dns {
        /// The DNS provider that owns the zone.
        provider: Arc<DnsProviderConfig>,
        /// Zone the DNS challenge records go in.
        zone: Zone,
    },
    /// Tailscale, through the apps node hosting this Tailscale Service.
    Tailnet(TailnetService),
}

impl Issuer {
    /// How failures to issue are retried.
    const fn backoff(&self) -> BackoffPolicy {
        match self {
            Self::Dns { .. } | Self::Http => ISSUANCE_BACKOFF,
            Self::Tailnet(_) => TAILNET_BACKOFF,
        }
    }
}

/// A certificate to issue or renew now.
struct Due {
    /// Name the certificate is issued for.
    name: CertificateName,
    /// Who issues it.
    issuer: Issuer,
    /// How long the certificate the apps node hands over must stay valid: a
    /// third of the stored one's lifetime, so a renewal is not due again at
    /// once. Zero for a new certificate.
    min_validity: Duration,
    /// A stored certificate is being replaced.
    renewal: bool,
}

/// The issuer of a hostname's certificate, or why there is none.
type Owner = std::result::Result<Issuer, ZoneError>;

/// What piqueld knows about one certificate name.
#[derive(Default)]
struct Entry {
    /// The stored certificate, if one exists.
    stored: Option<Stored>,
    /// Hostnames that currently need this certificate.
    hostnames: BTreeSet<RouteHostname>,
    /// Latest failure, cleared by a successful issuance.
    error: Option<String>,
    /// Why no provider zone owns the hostnames, recomputed every pass.
    unowned: Option<ZoneError>,
    /// When the next attempt may be made after failures.
    backoff: Backoff,
}

/// DNS providers, the ACME account and every known certificate.
pub(super) struct Certificates {
    /// DNS providers that issue challenge records and route records.
    pub(super) dns: Dns,
    /// The ACME account's directory and contact, which
    /// [`Ingress::prepare_acme`] changes.
    acme: parking_lot::RwLock<AcmeSettings>,
    /// `<data_dir>/ingress`.
    directory: PathBuf,
    /// ACME account, loaded or registered on first use.
    account: tokio::sync::Mutex<Option<Account>>,
    /// Every known certificate name, with its state.
    entries: parking_lot::RwLock<BTreeMap<CertificateName, Entry>>,
    /// Backoff of leftover challenge records that failed to delete, by
    /// record name. Kept in memory: a restart retries them at once.
    challenge_backoff: parking_lot::Mutex<BTreeMap<String, Backoff>>,
    /// How long a TXT record may take to reach every authoritative nameserver;
    /// 10 minutes, because OVH propagation is slow.
    pub(super) propagation_timeout: Duration,
    /// Root CA trusted for the ACME directory instead of the system roots.
    #[cfg(test)]
    pub(super) acme_root: Option<PathBuf>,
}

impl Certificates {
    /// Loads certificates stored under `directory/certificates`. Unreadable
    /// ones are logged and reissued when a route needs them.
    pub(super) fn new(dns: Dns, acme: AcmeSettings, directory: PathBuf) -> Self {
        let mut entries = BTreeMap::new();
        for entry in std::fs::read_dir(directory.join("certificates"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let Some(name) = entry
                .file_name()
                .to_str()
                .and_then(CertificateName::from_file)
            else {
                continue;
            };
            match std::fs::read_to_string(entry.path())
                .map(Zeroizing::new)
                .map_err(IngressError::from)
                .and_then(|bundle| Stored::from_bundle(&bundle))
            {
                Ok(stored) => {
                    entries.insert(
                        name,
                        Entry {
                            stored: Some(stored),
                            ..Entry::default()
                        },
                    );
                }
                Err(error) => {
                    log_error!(
                        WARN,
                        error,
                        certificate=%name,
                        "ignoring unreadable stored certificate",
                    );
                }
            }
        }
        let now = now_ms();
        let issuers = directory.join("data/caddy/certificates");
        for issuer in std::fs::read_dir(issuers).into_iter().flatten().flatten() {
            if issuer.file_name() == "local" {
                continue;
            }
            for file in std::fs::read_dir(issuer.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let Some(host) = file
                    .file_name()
                    .to_str()
                    .and_then(|s| Hostname::parse(s).ok())
                else {
                    continue;
                };
                let name = CertificateName::Exact(host.clone());
                if directory.join("certificates").join(name.file()).exists() {
                    continue;
                }
                match Stored::legacy(&file.path(), &host, now) {
                    Ok(Some(stored)) => {
                        let entry = entries.entry(name).or_default();
                        if entry
                            .stored
                            .as_ref()
                            .is_none_or(|old| old.not_after_ms < stored.not_after_ms)
                        {
                            entry.stored = Some(stored);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        log_error!(WARN, error, certificate=%host, "ignoring unreadable Caddy certificate");
                    }
                }
            }
        }
        Self {
            dns,
            acme: parking_lot::RwLock::new(acme),
            directory,
            account: tokio::sync::Mutex::new(None),
            entries: parking_lot::RwLock::new(entries),
            challenge_backoff: parking_lot::Mutex::default(),
            propagation_timeout: PROPAGATION_TIMEOUT,
            #[cfg(test)]
            acme_root: None,
        }
    }

    /// Certificate chains and keys for the gateway's accepted routes, even
    /// before the first DNS discovery pass finishes.
    pub(super) fn loaded(
        &self,
        desired: &BTreeSet<RouteHostname>,
        public: &BTreeSet<RouteHostname>,
    ) -> Vec<(String, Zeroizing<String>)> {
        let now = now_ms();
        let names: BTreeSet<_> = desired
            .iter()
            .map(|host| self.stored_covering(host, now))
            .chain(
                public
                    .iter()
                    .map(|host| CertificateName::Exact(host.domain())),
            )
            .collect();
        let entries = self.entries.read();
        names
            .iter()
            .filter_map(|name| entries.get(name)?.stored.as_ref())
            .map(|stored| (stored.chain.clone(), stored.key.clone()))
            .collect()
    }

    /// Retries a pending certificate on the next pass after host approval.
    pub(super) fn retry_tailnet_service(&self, service: &TailnetService) {
        if let Some(entry) = self.entries.write().values_mut().find(|entry| {
            entry
                .hostnames
                .iter()
                .any(|name| name.tailnet_service().as_ref() == Some(service))
        }) {
            entry.backoff = Backoff::default();
        }
    }

    /// Why `hostname` has no certificate to serve: no provider zone owns it,
    /// or its issuance failed. `None` while one is stored or being issued.
    pub(super) fn problem(&self, hostname: &RouteHostname) -> Option<String> {
        let entries = self.entries.read();
        entries
            .values()
            .find(|entry| entry.hostnames.contains(hostname))
            .filter(|entry| entry.stored.is_none())
            .and_then(Entry::problem)
    }

    /// Refreshes provider zones when they are stale, then records which
    /// hostnames need which certificate name. Returns the certificates that
    /// are missing or due for renewal and past their failure backoff.
    ///
    /// A hostname no zone owns, for instance while discovery fails after a
    /// restart, keeps a stored certificate covering it and reports why.
    async fn due(
        &self,
        desired: &BTreeSet<RouteHostname>,
        public: &BTreeSet<RouteHostname>,
        now_ms: i64,
    ) -> Vec<Due> {
        self.dns.refresh().await;
        let mut wanted: BTreeMap<CertificateName, (BTreeSet<RouteHostname>, Owner)> =
            BTreeMap::new();
        for hostname in desired.union(public) {
            let owner = match hostname.tailnet_service() {
                None if public.contains(hostname) => Ok(Issuer::Http),
                Some(service) => Ok(Issuer::Tailnet(service)),
                None => (self.dns.zone_for(&hostname.domain()).await)
                    .map(|(provider, zone)| Issuer::Dns { provider, zone }),
            };
            let name = match &owner {
                Ok(Issuer::Dns { zone, .. }) => CertificateName::covering(hostname, &zone.name),
                Ok(Issuer::Tailnet(_) | Issuer::Http) => CertificateName::Exact(hostname.domain()),
                Err(_) => self.stored_covering(hostname, now_ms),
            };
            wanted
                .entry(name)
                .or_insert_with(|| (BTreeSet::new(), owner))
                .0
                .insert(hostname.clone());
        }
        let mut entries = self.entries.write();
        for entry in entries.values_mut() {
            entry.hostnames.clear();
            entry.unowned = None;
        }
        let mut due = Vec::new();
        for (name, (hostnames, owner)) in wanted {
            let entry = entries.entry(name.clone()).or_default();
            entry.hostnames = hostnames;
            match owner {
                Err(error) => entry.unowned = Some(error),
                Ok(issuer)
                    if entry
                        .stored
                        .as_ref()
                        .is_none_or(|stored| stored.due(now_ms))
                        && entry.backoff.ready(now_ms) =>
                {
                    due.push(Due {
                        name,
                        issuer,
                        min_validity: entry.stored.as_ref().map_or(Duration::ZERO, |stored| {
                            Duration::from_millis(
                                u64::try_from((stored.not_after_ms - stored.not_before_ms) / 3)
                                    .unwrap_or_default(),
                            )
                        }),
                        renewal: entry.stored.is_some(),
                    });
                }
                Ok(_) => {}
            }
        }
        due
    }

    /// Replaces the DNS providers as [`Ingress::replace_dns`] describes.
    async fn replace_dns(&self, providers: Vec<DnsProviderConfig>, checked: Option<Checked>) {
        if !self.dns.replace(providers, checked).await {
            return;
        }
        for entry in self.entries.write().values_mut() {
            entry.backoff = Backoff::default();
        }
        self.challenge_backoff.lock().clear();
    }

    /// Selects a currently valid certificate first, then the one assigned
    /// by DNS discovery, preferring a wildcard on ties. Tailscale Services
    /// always use their exact names.
    fn stored_covering(&self, hostname: &RouteHostname, now_ms: i64) -> CertificateName {
        if let Some(parent) = hostname.wildcard() {
            return CertificateName::Wildcard(parent);
        }
        let exact = CertificateName::Exact(hostname.domain());
        if hostname.tailnet_service().is_some() {
            return exact;
        }
        let entries = self.entries.read();
        let priority = |name: &CertificateName| {
            let entry = entries.get(name)?;
            let stored = entry.stored.as_ref()?;
            let valid = (stored.not_before_ms..stored.not_after_ms).contains(&now_ms);
            Some((valid, entry.hostnames.contains(hostname)))
        };
        if let Some(parent) = exact.domain().parent() {
            let wildcard = CertificateName::Wildcard(parent);
            if let Some(rank) = priority(&wildcard)
                && priority(&exact).is_none_or(|other| rank >= other)
            {
                return wildcard;
            }
        }
        exact
    }

    /// Where the certificate for `name` is stored.
    fn path(&self, name: &CertificateName) -> PathBuf {
        self.directory.join("certificates").join(name.file())
    }

    /// Per-certificate names, hostnames, expiry and last error.
    fn status(&self) -> Vec<CertificateStatus> {
        self.entries
            .read()
            .iter()
            .map(|(name, entry)| CertificateStatus {
                name: name.to_string(),
                hostnames: entry.hostnames.iter().map(ToString::to_string).collect(),
                expires_at_ms: entry.stored.as_ref().map(|stored| stored.not_after_ms),
                error: entry.problem(),
            })
            .collect()
    }
}

/// An ACME account [`Ingress::prepare_acme`] opened, which new orders use
/// once applied.
pub struct AcmeChange<'a> {
    /// The certificates whose account changes.
    certificates: &'a Certificates,
    /// The account in use, locked until the change is applied or dropped.
    cached: tokio::sync::MutexGuard<'a, Option<Account>>,
    /// The opened account.
    account: Account,
    /// Its settings.
    acme: AcmeSettings,
}

impl AcmeChange<'_> {
    /// Switches new orders and renewals to the account, and retries failed
    /// DNS-01 certificates at once.
    pub fn apply(mut self) {
        *self.cached = Some(self.account);
        *self.certificates.acme.write() = self.acme;
        for (name, entry) in self.certificates.entries.write().iter_mut() {
            if !name.tailnet() {
                entry.backoff = Backoff::default();
            }
        }
    }
}

impl Entry {
    /// What keeps this certificate from being issued: no owning zone, or the
    /// latest failure.
    fn problem(&self) -> Option<String> {
        self.unowned
            .as_ref()
            .map(ToString::to_string)
            .or_else(|| self.error.clone())
    }
}

impl Certificates {
    /// Loads the account saved for `acme`'s directory and sets its contact
    /// to `acme`'s email, or registers one with it, accepting the CA's terms
    /// of service, and saves it under `acme/`. With `journal`, for an
    /// order, each of those requests first commits its next request, and a
    /// refused contact update is logged and the account used as it is;
    /// without, the refusal is returned.
    async fn open_account(
        &self,
        acme: &AcmeSettings,
        journal: Option<&Journaled<'_>>,
        cancellation: &CancellationToken,
    ) -> Result<Account> {
        let directory = acme.directory();
        let path = self.directory.join("acme").join(format!(
            "account-{}.json",
            Ingress::short_hash(directory.as_bytes())
        ));
        #[cfg(test)]
        let builder = match &self.acme_root {
            Some(root) => Account::builder_with_root(root)?,
            None => Account::builder()?,
        };
        #[cfg(not(test))]
        let builder = Account::builder()?;
        let contact = acme.email().map(|email| format!("mailto:{email}"));
        let contact: Vec<_> = contact.as_deref().into_iter().collect();
        if tokio::fs::try_exists(&path).await? {
            let credentials = serde_json::from_slice(&tokio::fs::read(&path).await?)
                .map_err(IngressError::DecodeAccount)?;
            let account = Self::acme(
                cancellation,
                "load ACME account",
                builder.from_credentials(credentials),
            )
            .await?;
            let Some(journal) = journal else {
                Self::acme(
                    cancellation,
                    "update ACME account contact",
                    account.update_contacts(&contact),
                )
                .await?;
                return Ok(account);
            };
            journal.request().await?;
            if let Err(error) = Self::acme(
                cancellation,
                "update ACME account contact",
                account.update_contacts(&contact),
            )
            .await
            {
                log_error!(WARN, error, %directory, "could not update the ACME account's contact; ordering with the account as it is");
            }
            return Ok(account);
        }
        if let Some(journal) = journal {
            journal.request().await?;
        }
        let (account, credentials) = Self::acme(
            cancellation,
            "register ACME account",
            builder.create(
                &NewAccount {
                    contact: &contact,
                    terms_of_service_agreed: true,
                    only_return_existing: false,
                },
                directory.to_owned(),
                None,
            ),
        )
        .await?;
        piqueld_config::directories::prepare_data_dir(&self.directory.join("acme")).await?;
        PrivateFile::at(path)
            .write(serde_json::to_vec(&credentials)?)
            .await?;
        Ok(account)
    }

    /// Awaits one ACME `step`, bounded by [`ACME_TIMEOUT`] and interrupted by
    /// `cancellation`. Every ACME call goes through here.
    async fn acme<T>(
        cancellation: &CancellationToken,
        step: &'static str,
        future: impl Future<Output = std::result::Result<T, instant_acme::Error>>,
    ) -> Result<T> {
        cancellation
            .run_until_cancelled(tokio::time::timeout(ACME_TIMEOUT, future))
            .await
            .ok_or(IngressError::AcmeShutdown { step })?
            .map_err(|source| IngressError::AcmeTimedOut {
                step,
                seconds: ACME_TIMEOUT.as_secs(),
                source,
            })?
            .map_err(|source| IngressError::Acme { step, source })
    }
}

impl Ingress {
    /// Checks whether one DNS account owns the dashboard's longest matching zone.
    pub(crate) async fn check_dashboard_zone(
        &self,
        hostname: &Hostname,
    ) -> std::result::Result<(), ZoneError> {
        self.certificates.dns.refresh().await;
        self.certificates.dns.zone_for(hostname).await.map(|_| ())
    }

    /// Checks what [`Self::check_dashboard_zone`] does, and that the owning
    /// account passed its last check, before setup moves the dashboard.
    pub(crate) async fn check_setup_zone(
        &self,
        hostname: &Hostname,
    ) -> std::result::Result<(), ZoneError> {
        self.certificates.dns.refresh().await;
        self.certificates.dns.check_owner(hostname).await
    }

    /// Whether `hostname`, if any, can still renew its certificate after
    /// changing the named DNS account or removing it with `None`.
    pub(crate) async fn preserves_dns(
        &self,
        hostname: Option<&Hostname>,
        name: &piqueld_core::api::DnsProviderName,
        checked: Option<&Checked>,
    ) -> bool {
        let Some(hostname) = hostname else {
            return true;
        };
        self.certificates
            .dns
            .preserves_zone(hostname, name, checked)
            .await
    }

    /// DNS providers and certificates for system status.
    pub async fn dns_status(&self) -> DnsStatus {
        DnsStatus {
            providers: self.certificates.dns.status().await,
            certificates: self.certificates.status(),
        }
    }

    /// The ACME account's directory and contact in effect.
    pub fn acme(&self) -> AcmeSettings {
        self.certificates.acme.read().clone()
    }

    /// Uses `acme` for the ACME account, without contacting the CA: the next
    /// order opens its account. For settings restored as the daemon starts.
    pub fn restore_acme(&self, acme: AcmeSettings) {
        *self.certificates.acme.write() = acme;
    }

    /// The number of DNS-01 certificates, and of those a route still needs
    /// whose latest order or renewal failed.
    pub fn certificate_counts(&self) -> (usize, usize) {
        let entries = self.certificates.entries.read();
        let acme = entries
            .iter()
            .filter(|(name, _)| !name.tailnet())
            .map(|(_, entry)| entry);
        let failing = acme
            .clone()
            .filter(|entry| !entry.hostnames.is_empty() && entry.problem().is_some())
            .count();
        (acme.count(), failing)
    }

    /// Opens the ACME account `acme` names: loads the account saved for its
    /// directory and sets its contact to `acme`'s email, or registers a new
    /// one. New orders and renewals wait until the change is applied, which
    /// switches them to it, or dropped, which keeps the account in use.
    /// Returns `None` when `acme` names the account in use. Certificates
    /// already issued stay, and are renewed with the new account when due.
    ///
    /// # Errors
    /// Returns the CA's refusal, or a step that took over 2 minutes.
    pub async fn prepare_acme(&self, acme: AcmeSettings) -> Result<Option<AcmeChange<'_>>> {
        let certificates = &self.certificates;
        let cached = certificates.account.lock().await;
        if certificates.acme.read().same_account(&acme) {
            return Ok(None);
        }
        let account = certificates
            .open_account(&acme, None, &CancellationToken::new())
            .await?;
        Ok(Some(AcmeChange {
            certificates,
            cached,
            account,
            acme,
        }))
    }

    /// Replaces the DNS providers with `providers`, the one `checked` names
    /// with the zones its check listed. The certificate and records loops
    /// discover the zones of the others that changed. When the providers
    /// change, such as by new credentials, failed certificates and leftover
    /// challenge records are retried at once.
    pub async fn replace_dns(&self, providers: Vec<DnsProviderConfig>, checked: Option<Checked>) {
        self.certificates.replace_dns(providers, checked).await;
    }

    /// Lists the zones `provider` can manage, which checks its credentials.
    ///
    /// # Errors
    /// Returns the provider's refusal or API failure.
    pub async fn check_dns(&self, provider: DnsProvider) -> std::result::Result<Checked, DnsError> {
        self.certificates.dns.check(provider).await
    }

    /// Checks every DNS provider's credentials and zones now instead of at
    /// the next hourly discovery, then reports the result.
    pub async fn refresh_dns(&self) -> DnsStatus {
        self.certificates.dns.discover().await;
        self.dns_status().await
    }

    /// One maintenance pass over the certificates `desired` hostnames need:
    ///
    /// 1. Issues missing certificates and renews due ones (see
    ///    [`Certificates::due`]), one at a time. Tailscale Services wait
    ///    until the apps node is healthy on the matching tailnet.
    /// 2. Deletes certificates no route needs once they have expired.
    /// 3. Raises `certificate_renewal_failed` while a needed certificate that
    ///    failed to renew expires within 14 days.
    ///
    /// `cancellation` stops zone discovery, which can wait behind forced
    /// discoveries, and interrupts the order in progress, which still deletes
    /// its TXT record; the pass stops after it.
    pub(super) async fn maintain_certificates(
        &self,
        public: &BTreeSet<RouteHostname>,
        desired: &BTreeSet<RouteHostname>,
        now_ms: i64,
        cancellation: &CancellationToken,
    ) {
        let certificates = &self.certificates;
        let started = std::time::Instant::now();
        let Some(due) = cancellation
            .run_until_cancelled(certificates.due(desired, public, now_ms))
            .await
        else {
            return;
        };
        self.delete_leftover_challenges(now_ms).await;
        for due in due {
            if let Issuer::Tailnet(service) = &due.issuer {
                let private = &self.health.read().await.private;
                if !private.healthy || private.tailnet().as_ref() != Some(service.tailnet()) {
                    continue;
                }
            }
            let phase = if due.renewal {
                Phase::IngressCertificateRenew
            } else {
                Phase::IngressCertificateIssue
            };
            let result = self.issue_certificate(phase, &due, cancellation).await;
            let mut entries = certificates.entries.write();
            let entry = entries.entry(due.name.clone()).or_default();
            match result {
                Ok(stored) => {
                    tracing::info!(certificate=%due.name, phase=%phase, "obtained certificate");
                    *entry = Entry {
                        stored: Some(stored),
                        hostnames: std::mem::take(&mut entry.hostnames),
                        ..Entry::default()
                    };
                }
                Err(error) => {
                    log_error!(
                        WARN,
                        error,
                        certificate=%due.name,
                        phase=%phase,
                        "certificate failed; will retry with backoff",
                    );
                    let failed_at_ms = now_ms.saturating_add(
                        i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX),
                    );
                    entry.backoff.fail(due.issuer.backoff(), failed_at_ms);
                    entry.error = Some(error.chain());
                }
            }
            drop(entries);
            if cancellation.is_cancelled() {
                return;
            }
        }
        self.retire_certificates(now_ms).await;
        let expiring = certificates.entries.read().values().any(|entry| {
            !entry.hostnames.is_empty()
                && entry.problem().is_some()
                && entry
                    .stored
                    .as_ref()
                    .is_some_and(|stored| stored.not_after_ms - now_ms < EXPIRY_WARNING_MS)
        });
        if let Err(error) = self
            .store
            .observe_condition(
                DiagnosticCode::CertificateRenewalFailed.as_str(),
                None,
                expiring,
                now_ms,
                180_000,
            )
            .await
        {
            log_error!(
                ERROR,
                error,
                "certificate expiry observation could not be recorded"
            );
        }
    }

    /// Forgets certificates no route needs: unissued ones at once, stored ones
    /// once their expired file is deleted in a journal action. A failed
    /// deletion is retried on the next pass.
    async fn retire_certificates(&self, now_ms: i64) {
        let expired: Vec<_> = {
            let mut entries = self.certificates.entries.write();
            entries.retain(|_, entry| !entry.hostnames.is_empty() || entry.stored.is_some());
            entries
                .iter()
                .filter(|(_, entry)| {
                    entry.hostnames.is_empty()
                        && entry
                            .stored
                            .as_ref()
                            .is_some_and(|stored| stored.not_after_ms <= now_ms)
                })
                .map(|(name, _)| name.clone())
                .collect()
        };
        for name in expired {
            let result = async {
                let journal = self
                    .certificate_action(Phase::IngressCertificateDelete, &name.to_string())
                    .await?;
                let result = async {
                    journal.request().await?;
                    PrivateFile::at(self.certificates.path(&name))
                        .remove()
                        .await
                        .map_err(IngressError::DeleteCertificate)
                }
                .await;
                journal.finish(result).await
            }
            .await;
            match result {
                Ok(()) => {
                    self.certificates.entries.write().remove(&name);
                }
                Err(error) => {
                    log_error!(
                        WARN,
                        error,
                        certificate=%name,
                        "expired certificate could not be deleted; will retry",
                    );
                }
            }
        }
    }

    /// Obtains and stores one certificate in its own journal action.
    async fn issue_certificate(
        &self,
        phase: Phase,
        due: &Due,
        cancellation: &CancellationToken,
    ) -> Result<Stored> {
        let name = &due.name;
        let journal = self.certificate_action(phase, &name.to_string()).await?;
        let result = async {
            let stored = match &due.issuer {
                Issuer::Http => {
                    self.complete_order(&journal, name, None, cancellation)
                        .await?
                }
                Issuer::Dns { provider, zone } => {
                    (self.order_certificate(&journal, name, (provider, zone), cancellation)).await?
                }
                Issuer::Tailnet(service) => {
                    journal.request().await?;
                    self.tailnet_certificate(name, service, due.min_validity)
                        .await?
                }
            };
            piqueld_config::directories::prepare_data_dir(
                &self.certificates.directory.join("certificates"),
            )
            .await?;
            let mut bundle = stored.bundle();
            PrivateFile::at(self.certificates.path(name))
                .write(std::mem::take(&mut *bundle).into_bytes())
                .await?;
            Ok(stored)
        }
        .await;
        journal.finish(result).await
    }

    /// The certificate of a Tailscale Service the apps node hosts, valid for at
    /// least `min_validity`: `tailscaled` issues it on first use and renews
    /// it before handing it over when it expires sooner.
    async fn tailnet_certificate(
        &self,
        name: &CertificateName,
        service: &TailnetService,
        min_validity: Duration,
    ) -> Result<Stored> {
        let node = self.node().ok_or(IngressError::NoAppsNode)?;
        let hostname = name.domain();
        let api = piqueld_config::tailscale::LocalApi::new(
            node.socket_path().to_owned(),
            TAILNET_TIMEOUT,
        );
        let pair = (api.key_pair(hostname.as_str(), min_validity).await).map_err(|source| {
            IngressError::TailnetCertificate {
                service: Box::new(service.clone()),
                source,
            }
        })?;
        Stored::from_bundle(&Zeroizing::new(String::from_utf8_lossy(&pair).into_owned()))
    }

    /// Opens an action of the certificate loop on `resource`, whose failure
    /// is a failed renewal.
    async fn certificate_action(&self, phase: Phase, resource: &str) -> Result<Journaled<'_>> {
        self.journal_as(DiagnosticCode::CertificateRenewalFailed, phase, resource)
            .await
    }

    /// Runs the ACME order, deleting its TXT record afterwards whether the
    /// order succeeded, failed or was interrupted by shutdown. A record left
    /// by an earlier attempt is deleted first, and the order fails while it
    /// can't be: too many TXT values at one name make the CA reject the
    /// validation. A record whose deletion fails here stays saved, and the
    /// next pass retries it.
    async fn order_certificate(
        &self,
        journal: &Journaled<'_>,
        certificate: &CertificateName,
        (provider, zone): (&Arc<DnsProviderConfig>, &Zone),
        cancellation: &CancellationToken,
    ) -> Result<Stored> {
        let name = certificate.challenge();
        let dns = &self.certificates.dns;
        if let Some(leftover) = self.store.acme_challenge(&name).await? {
            let owner = dns.zone_for(&leftover.zone).await?;
            self.delete_challenge(journal, &leftover, owner)
                .await
                .map_err(|error| IngressError::DeleteLeftoverChallenge(Box::new(error)))?;
        }
        let result =
            (self.complete_order(journal, certificate, Some((provider, zone)), cancellation)).await;
        let deleted = async {
            match self.store.acme_challenge(&name).await? {
                Some(challenge) => {
                    let owner = (Arc::clone(provider), zone.clone());
                    self.delete_challenge(journal, &challenge, owner).await
                }
                None => Ok(()),
            }
        }
        .await;
        if let Err(error) = deleted {
            log_error!(
                WARN,
                error,
                certificate=%certificate,
                "ACME challenge record could not be deleted; the next pass retries",
            );
        }
        result
    }

    /// Deletes the challenge records saved by earlier attempts, such as
    /// before a restart or for a certificate no longer needed, each in its
    /// own journal action. A record that fails is retried with
    /// [`CHALLENGE_BACKOFF`], not every pass. A record whose zone no
    /// provider owns now is kept, unjournaled, until one does.
    async fn delete_leftover_challenges(&self, now_ms: i64) {
        let challenges = match self.store.acme_challenges().await {
            Ok(challenges) => challenges,
            Err(error) => {
                log_error!(
                    WARN,
                    error,
                    "could not read leftover ACME challenge records"
                );
                return;
            }
        };
        let backoff = &self.certificates.challenge_backoff;
        for challenge in challenges {
            let ready = backoff
                .lock()
                .get(&challenge.name)
                .is_none_or(|backoff| backoff.ready(now_ms));
            if !ready {
                continue;
            }
            let owner = match self.certificates.dns.zone_for(&challenge.zone).await {
                Ok(owner) => owner,
                Err(error) => {
                    log_error!(
                        WARN,
                        error,
                        record=%challenge.name,
                        "leftover ACME challenge record's zone is unknown; keeping it",
                    );
                    continue;
                }
            };
            let result = async {
                let journal = self
                    .certificate_action(Phase::IngressCertificateChallengeDelete, &challenge.name)
                    .await?;
                let result = self.delete_challenge(&journal, &challenge, owner).await;
                journal.finish(result).await
            }
            .await;
            if let Err(error) = result {
                log_error!(
                    WARN,
                    error,
                    record=%challenge.name,
                    "leftover ACME challenge record could not be deleted; will retry with backoff",
                );
                let mut backoff = backoff.lock();
                let entry = backoff.entry(challenge.name).or_default();
                entry.fail(CHALLENGE_BACKOFF, now_ms);
            }
        }
    }

    /// Deletes and unpublishes a saved challenge record through its zone's
    /// `owner` (provider and zone) in the current journal action, then
    /// forgets it and its backoff. A record whose creation never returned its
    /// ID is found by its value, when the provider may list records. Retrying
    /// after a failed publish converges, since a record that is already gone
    /// counts as deleted.
    async fn delete_challenge(
        &self,
        journal: &Journaled<'_>,
        challenge: &AcmeChallenge,
        (provider, zone): (Arc<DnsProviderConfig>, Zone),
    ) -> Result<()> {
        let dns = &self.certificates.dns;
        let provider = &provider.provider;
        let ids = if let Some(id) = &challenge.record_id {
            vec![RecordId(id.clone())]
        } else {
            match provider.records(dns.http(), &zone, &challenge.name).await {
                Ok(found) => found
                    .into_iter()
                    .filter(|found| found.record == Record::Txt(challenge.value.clone()))
                    .map(|found| found.id)
                    .collect(),
                Err(error) if error.is_denied() => {
                    log_error!(
                        WARN,
                        error,
                        record=%challenge.name,
                        "could not look for an ACME challenge record created without an ID; it is left in place",
                    );
                    Vec::new()
                }
                Err(error) => return Err(error.into()),
            }
        };
        for id in &ids {
            journal.request().await?;
            provider.delete_record(dns.http(), &zone, id).await?;
        }
        journal.request().await?;
        provider.publish(dns.http(), &zone).await?;
        self.store.forget_acme_challenge(&challenge.name).await?;
        self.certificates
            .challenge_backoff
            .lock()
            .remove(&challenge.name);
        Ok(())
    }

    /// Serves the active HTTP-01 key authorization for its exact host and token.
    fn http_challenge(host: String, token: String, value: String) -> axum::Router {
        use axum::{
            extract::Path,
            http::{HeaderMap, StatusCode, header::HOST, uri::Authority},
        };
        axum::Router::new().route(
            "/.well-known/acme-challenge/{token}",
            axum::routing::get(
                move |headers: HeaderMap, Path(requested): Path<String>| async move {
                    let authority = headers
                        .get(HOST)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<Authority>().ok());
                    (requested == token
                        && authority.is_some_and(|a| a.host().eq_ignore_ascii_case(&host)))
                    .then_some(value)
                    .ok_or(StatusCode::NOT_FOUND)
                },
            ),
        )
    }

    /// Returns the chain for `name` and a fresh P-384 key. Pending authorizations
    /// use DNS-01 with `dns_owner` and HTTP-01 otherwise. Returns an error if
    /// issuance fails or cancellation interrupts ACME or DNS propagation.
    async fn complete_order(
        &self,
        journal: &Journaled<'_>,
        name: &CertificateName,
        dns_owner: Option<(&Arc<DnsProviderConfig>, &Zone)>,
        cancellation: &CancellationToken,
    ) -> Result<Stored> {
        let account = self.acme_account(journal, cancellation).await?;
        let identifiers = [Identifier::Dns(name.to_string())];
        journal.request().await?;
        let mut order = Certificates::acme(
            cancellation,
            "create ACME order",
            account.new_order(&NewOrder::new(&identifiers)),
        )
        .await?;
        let dns = &self.certificates.dns;
        let mut responder = None;
        {
            let mut authorizations = order.authorizations();
            let mut authorization =
                Certificates::acme(cancellation, "read ACME authorization", async {
                    authorizations.next().await.transpose()
                })
                .await?
                .ok_or(IngressError::NoAuthorization)?;
            match authorization.status {
                AuthorizationStatus::Valid => {}
                AuthorizationStatus::Pending => {
                    if let Some((provider, zone)) = dns_owner {
                        let mut challenge = authorization
                            .challenge(ChallengeType::Dns01)
                            .ok_or(IngressError::NoDns01Challenge)?;
                        let value = challenge.key_authorization().dns_value();
                        let challenge_name = name.challenge();
                        let mut saved = AcmeChallenge {
                            name: challenge_name.clone(),
                            zone: zone.name.clone(),
                            value: value.clone(),
                            record_id: None,
                        };
                        self.store.save_acme_challenge(&saved).await?;
                        journal.request().await?;
                        let provider = &provider.provider;
                        let id = provider
                            .upsert(
                                dns.http(),
                                zone,
                                &challenge_name,
                                None,
                                &Record::Txt(value.clone()),
                            )
                            .await?;
                        saved.record_id = Some(id.0);
                        self.store.save_acme_challenge(&saved).await?;
                        provider.publish(dns.http(), zone).await?;
                        cancellation
                            .run_until_cancelled(dns.wait_visible(
                                &zone.name,
                                &challenge_name,
                                &value,
                                self.certificates.propagation_timeout,
                            ))
                            .await
                            .ok_or(IngressError::Shutdown)??;
                        journal.request().await?;
                        Certificates::acme(
                            cancellation,
                            "answer DNS-01 challenge",
                            challenge.set_ready(),
                        )
                        .await?;
                    } else {
                        let mut challenge = authorization
                            .challenge(ChallengeType::Http01)
                            .ok_or(IngressError::NoHttp01Challenge)?;
                        let listener =
                            Self::bind_control(&self.directory, CHALLENGE_SOCKET).await?;
                        let app = Self::http_challenge(
                            name.to_string(),
                            challenge.token.clone(),
                            challenge.key_authorization().as_str().to_owned(),
                        );
                        responder = Some(axum::serve(listener, app));
                        journal.request().await?;
                        Certificates::acme(
                            cancellation,
                            "answer HTTP-01 challenge",
                            challenge.set_ready(),
                        )
                        .await?;
                    }
                }
                status => {
                    return Err(IngressError::AuthorizationStatus {
                        status: format!("{status:?}"),
                    });
                }
            }
        }
        let retries = RetryPolicy::new().timeout(ACME_TIMEOUT);
        let validation = Certificates::acme(
            cancellation,
            "wait for ACME validation",
            order.poll_ready(&retries),
        );
        let status = if let Some(server) = responder {
            tokio::select! {
                result = validation => result?,
                result = server => {
                    result?;
                    return Err(IngressError::Shutdown);
                }
            }
        } else {
            validation.await?
        };
        if status != OrderStatus::Ready {
            return Err(IngressError::OrderNotReady {
                status: format!("{status:?}"),
                problem: order
                    .state()
                    .error
                    .as_ref()
                    .map_or_else(String::new, |problem| format!(": {problem}")),
            });
        }
        let request = SigningRequest::new(name)?;
        journal.request().await?;
        let finalize = order.finalize_csr(&request.der);
        Certificates::acme(cancellation, "finalize ACME order", finalize).await?;
        let download = order.poll_certificate(&retries);
        let chain = Certificates::acme(cancellation, "download ACME certificate", download).await?;
        Stored::parse(chain, request.key)
    }

    /// The ACME account for the configured directory, registered on first use.
    /// Each directory has its own account file, so changing CAs registers anew.
    async fn acme_account(
        &self,
        journal: &Journaled<'_>,
        cancellation: &CancellationToken,
    ) -> Result<Account> {
        let certificates = &self.certificates;
        let mut cached = certificates.account.lock().await;
        if let Some(account) = &*cached {
            return Ok(account.clone());
        }
        let acme = certificates.acme.read().clone();
        let account = certificates
            .open_account(&acme, Some(journal), cancellation)
            .await?;
        *cached = Some(account.clone());
        Ok(account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str) -> Hostname {
        Hostname::parse(name).expect("the hostname parses")
    }

    fn route(name: &str) -> RouteHostname {
        RouteHostname::parse(name).expect("the route hostname parses")
    }

    #[test]
    fn hostnames_share_their_parent_wildcard_inside_the_zone() {
        for (hostname, zone, name) in [
            ("admin.piquel.fr", "piquel.fr", "*.piquel.fr"),
            ("staging.piquel.fr", "piquel.fr", "*.piquel.fr"),
            ("auth.staging.piquel.fr", "piquel.fr", "*.staging.piquel.fr"),
            ("pr-12.dev.piquel.fr", "piquel.fr", "*.dev.piquel.fr"),
            ("piquel.fr", "piquel.fr", "piquel.fr"),
            ("dev.piquel.fr", "dev.piquel.fr", "dev.piquel.fr"),
            ("a.dev.piquel.fr", "dev.piquel.fr", "*.dev.piquel.fr"),
            ("*.piquel.fr", "piquel.fr", "*.piquel.fr"),
            ("*.dev.piquel.fr", "dev.piquel.fr", "*.dev.piquel.fr"),
        ] {
            let covering = CertificateName::covering(&route(hostname), &host(zone));
            assert_eq!(covering.to_string(), name, "{hostname} in {zone}");
            assert_eq!(
                CertificateName::from_file(&covering.file()),
                Some(covering.clone())
            );
        }
        assert_eq!(
            CertificateName::Wildcard(host("piquel.fr")).challenge(),
            "_acme-challenge.piquel.fr"
        );
    }

    #[test]
    fn a_signing_request_has_a_new_p384_key_for_its_one_name() {
        use openssl::{nid::Nid, pkey::PKey, x509::X509Req};
        use x509_parser::prelude::{FromDer as _, GeneralName, ParsedExtension};
        let name = CertificateName::Wildcard(host("piquel.fr"));
        let request = SigningRequest::new(&name).expect("the request is generated");

        let key = PKey::private_key_from_pem(request.key.as_bytes()).expect("the key parses");
        let curve = key.ec_key().expect("the key is ECDSA").group().curve_name();
        assert_eq!(curve, Some(Nid::SECP384R1));
        assert!(
            request
                .key
                .trim_end()
                .ends_with("-----END PRIVATE KEY-----")
        );
        let signed = X509Req::from_der(&request.der)
            .expect("the request parses")
            .verify(&key)
            .expect("the signature is checked");
        assert!(signed, "the stored key signs the request");

        let (_, parsed) =
            x509_parser::certification_request::X509CertificationRequest::from_der(&request.der)
                .expect("the request parses");
        let names: Vec<_> = parsed
            .requested_extensions()
            .expect("the request has extensions")
            .filter_map(|extension| match extension {
                ParsedExtension::SubjectAlternativeName(names) => Some(&names.general_names),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(names, [&GeneralName::DNSName("*.piquel.fr")]);
        let other = SigningRequest::new(&name).expect("the request is generated");
        assert_ne!(other.key, request.key);
    }

    #[test]
    fn renewal_is_due_with_a_third_of_the_lifetime_left() {
        let day = 24 * 3600 * 1000;
        let stored = Stored {
            chain: String::new(),
            key: Zeroizing::default(),
            not_before_ms: 0,
            not_after_ms: 90 * day,
        };
        assert!(!stored.due(59 * day));
        assert!(stored.due(61 * day));
    }

    #[tokio::test]
    async fn a_stored_wildcard_keeps_serving_while_no_zone_is_known() {
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let certificates = Certificates::new(
            Dns::new(Vec::new()).expect("the value is valid"),
            AcmeSettings::default(),
            directory.path().into(),
        );
        let stored = Stored {
            chain: "chain".into(),
            key: Zeroizing::new("key".into()),
            not_before_ms: 0,
            not_after_ms: i64::MAX,
        };
        certificates.entries.write().insert(
            CertificateName::Wildcard(host("piquel.fr")),
            Entry {
                stored: Some(stored),
                ..Entry::default()
            },
        );
        let desired = [route("admin.piquel.fr"), route("other.fr")].into();
        assert!(
            certificates
                .due(&desired, &BTreeSet::new(), 0)
                .await
                .is_empty()
        );
        assert_eq!(
            certificates.loaded(&desired, &BTreeSet::new()),
            [("chain".to_owned(), Zeroizing::new("key".to_owned()))]
        );
        assert_eq!(certificates.problem(&route("admin.piquel.fr")), None);
        assert_eq!(
            certificates.problem(&route("other.fr")).as_deref(),
            Some("no configured DNS provider zone contains other.fr")
        );
        let problems: Vec<_> = certificates
            .status()
            .into_iter()
            .map(|status| (status.name, status.error.expect("the error is set")))
            .collect();
        assert_eq!(
            problems,
            [
                (
                    "*.piquel.fr".to_owned(),
                    "no configured DNS provider zone contains admin.piquel.fr".to_owned()
                ),
                (
                    "other.fr".to_owned(),
                    "no configured DNS provider zone contains other.fr".to_owned()
                ),
            ]
        );
    }

    #[tokio::test]
    async fn dashboard_discovers_its_zone_before_the_first_background_refresh() {
        use piqueld_config::dns::provider::test_provider::TestProvider;
        let engine = crate::ingress::tests::Engine::unused().await;
        let dns = piqueld_config::DnsConfig {
            providers: vec![DnsProvider::Test(TestProvider::new(&["example.com"])).into()],
        };
        let ingress = engine
            .ingress(true)
            .with_dns(&dns, AcmeSettings::default())
            .expect("DNS client");
        ingress
            .check_dashboard_zone(&host("dashboard.example.com"))
            .await
            .expect("discover the zone on demand");
    }

    #[tokio::test]
    async fn an_unreachable_certificate_authority_keeps_the_account_in_use() {
        let engine = crate::ingress::tests::Engine::unused().await;
        let ingress = engine.ingress(true);
        let unreachable = AcmeSettings {
            directory: Some("https://127.0.0.1:1/directory".into()),
            email: None,
        };
        assert!(ingress.prepare_acme(unreachable).await.is_err());
        assert_eq!(ingress.acme(), AcmeSettings::default());
        let explicit_default = AcmeSettings {
            directory: Some(piqueld_core::api::LETS_ENCRYPT_DIRECTORY.into()),
            email: Some(String::new()),
        };
        assert!(
            ingress
                .prepare_acme(explicit_default)
                .await
                .expect("no CA is contacted")
                .is_none(),
            "settings naming the account in use change nothing"
        );
    }

    #[tokio::test]
    async fn new_dns_credentials_retry_failed_certificates_at_once() {
        use piqueld_config::dns::provider::test_provider::TestProvider;
        let provider =
            |zone| DnsProviderConfig::from(DnsProvider::Test(TestProvider::new(&[zone])));
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let old = provider("piquel.fr");
        let certificates = Certificates::new(
            Dns::new(vec![old.clone()]).expect("the client builds"),
            AcmeSettings::default(),
            directory.path().into(),
        );
        let mut failed = Backoff::default();
        failed.fail(ISSUANCE_BACKOFF, 0);
        let entry = Entry {
            backoff: failed,
            ..Entry::default()
        };
        let name = CertificateName::Wildcard(host("piquel.fr"));
        certificates.entries.write().insert(name.clone(), entry);
        let challenge = name.challenge();
        certificates
            .challenge_backoff
            .lock()
            .insert(challenge, failed);
        let desired = [route("admin.piquel.fr")].into();
        let due = async || {
            let due = certificates.due(&desired, &BTreeSet::new(), 0).await;
            due.into_iter().map(|due| due.name).collect::<Vec<_>>()
        };
        assert_eq!(due().await, []);

        certificates.replace_dns(vec![old], None).await;
        assert_eq!(due().await, [], "the same credentials wait out the failure");
        assert_eq!(certificates.challenge_backoff.lock().len(), 1);

        certificates
            .replace_dns(vec![provider("piquel.fr")], None)
            .await;
        assert_eq!(due().await, [name], "new credentials retry at once");
        assert!(certificates.challenge_backoff.lock().is_empty());
    }
}
