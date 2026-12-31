//! DNS across the configured providers (`[[dns.providers]]` in daemon TOML).
//!
//! piqueld calls provider APIs itself, so DNS credentials never enter a
//! container. Providers publish ACME DNS-01 TXT records and, when
//! `manage_records` is set, routes' A/AAAA/CNAME records; [`provider`] holds
//! the provider abstraction and each provider's API.
//!
//! [`Dns`] discovers each provider's zones and assigns every hostname to the
//! provider with the longest matching zone. It also waits for records to
//! propagate to a zone's nameservers, and resolves route hostnames on them.
mod propagation;
pub mod provider;
mod zones;

pub use propagation::PropagationError;
pub use zones::ZoneError;

use piqueld_core::{
    ErrorChain as _,
    api::{DnsProviderName, DnsProviderStatus},
    manifest::Hostname,
};
use provider::{DnsError, DnsProvider, DnsProviderConfig, Zone};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};
use zones::Zones;

/// The latest zone discovery of one provider.
#[derive(Default)]
struct Discovery {
    /// Zones from the last successful discovery; a failed refresh keeps them.
    zones: Vec<Zone>,
    /// The latest discovery failure, cleared by a success.
    error: Option<String>,
    /// Failed discoveries since the last success, which lengthen the wait
    /// before the next.
    failures: u32,
    /// When [`Dns::refresh`] discovers this provider's zones again; `None`
    /// until the first discovery.
    due: Option<Instant>,
}

impl Discovery {
    /// Zones are rediscovered this long after a success.
    const REFRESH: Duration = Duration::from_hours(1);
    /// The wait after a first failure, doubling with each further one.
    const RETRY: Duration = Duration::from_mins(1);
    /// The longest wait after failures.
    const MAX_RETRY: Duration = Duration::from_mins(15);

    /// Whether [`Dns::refresh`] should discover this provider's zones at `now`.
    fn is_due(&self, now: Instant) -> bool {
        self.due.is_none_or(|due| due <= now)
    }

    /// Records a discovery that ended at `now`. A failure keeps the old
    /// zones and backs off before the next attempt.
    fn record(&mut self, result: Result<Vec<Zone>, DnsError>, now: Instant) {
        match result {
            Ok(zones) => {
                *self = Self {
                    zones,
                    due: Some(now + Self::REFRESH),
                    ..Self::default()
                };
            }
            Err(error) => {
                tracing::warn!(error = %error.chain_line(), "DNS zone discovery failed");
                self.error = Some(error.discovery_message());
                let wait = Self::RETRY.saturating_mul(1 << self.failures.min(4));
                self.failures += 1;
                self.due = Some(now + wait.min(Self::MAX_RETRY));
            }
        }
    }
}

/// The zones a provider's credentials reached when [`Dns::check`] checked
/// them, which [`Dns::replace`] records as the provider's discovery.
pub struct Checked {
    /// The checked provider.
    provider: DnsProvider,
    /// The zones it listed.
    zones: Vec<Zone>,
}

/// One configured provider and its latest zone discovery.
struct Account {
    /// The provider, shared with the owners [`Dns::zone_for`] hands out.
    config: Arc<DnsProviderConfig>,
    /// Its latest zone discovery.
    discovery: Discovery,
}

impl Account {
    /// The account for `config`, taken from `previous` when it lists the
    /// same provider: the whole account when `config` is unchanged, so a
    /// discovery in flight still lands, otherwise only its discovery.
    fn reuse(config: DnsProviderConfig, previous: &mut Vec<Self>) -> Self {
        let Some(index) = (previous.iter()).position(|old| old.config.provider == config.provider)
        else {
            return Self {
                config: Arc::new(config),
                discovery: Discovery::default(),
            };
        };
        let old = previous.swap_remove(index);
        if *old.config == config {
            return old;
        }
        Self {
            config: Arc::new(config),
            discovery: old.discovery,
        }
    }

    /// Every account's zones, in configuration order.
    fn zones(accounts: &[Self]) -> Zones<'_> {
        Zones(
            accounts
                .iter()
                .map(|account| account.discovery.zones.as_slice())
                .collect(),
        )
    }
}

/// Configured providers with their discovered zones. [`Self::replace`]
/// changes the providers while the daemon runs.
pub struct Dns {
    /// One entry per provider, in configuration order.
    accounts: RwLock<Vec<Account>>,
    /// Shared client for provider APIs; never follows redirects or proxies.
    http: reqwest::Client,
    /// Held for a whole discovery, so discoveries never overlap and an older
    /// one cannot overwrite a newer result.
    discovering: Mutex<()>,
    /// Addresses of each nameserver queried for propagation and route
    /// hostnames instead of each zone's NS records.
    #[cfg(any(test, feature = "testing"))]
    pub nameservers: Option<Vec<Vec<std::net::SocketAddr>>>,
}

impl Dns {
    /// Longest a provider API request may take.
    const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

    /// Creates the inert integration; zones are discovered by [`Self::refresh`].
    ///
    /// # Errors
    /// Returns HTTP client initialization failures.
    pub fn new(providers: Vec<DnsProviderConfig>) -> reqwest::Result<Self> {
        Ok(Self {
            accounts: RwLock::new(
                providers
                    .into_iter()
                    .map(|config| Account {
                        config: Arc::new(config),
                        discovery: Discovery::default(),
                    })
                    .collect(),
            ),
            http: reqwest::Client::builder()
                .timeout(Self::REQUEST_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .no_proxy()
                .build()?,
            discovering: Mutex::new(()),
            #[cfg(any(test, feature = "testing"))]
            nameservers: None,
        })
    }

    /// Replaces the providers with `providers`, in their order. A provider
    /// with the same account and credentials as before keeps its discovered
    /// zones; the next [`Self::refresh`] discovers the others. The provider
    /// `checked` names takes its zones as a discovery made now instead.
    /// Owners that [`Self::zone_for`] handed out before keep their provider.
    ///
    /// Returns whether the providers changed, other than in
    /// `manage_records`, or took freshly checked credentials.
    pub async fn replace(
        &self,
        providers: Vec<DnsProviderConfig>,
        checked: Option<Checked>,
    ) -> bool {
        let mut accounts = self.accounts.write().await;
        let mut previous = std::mem::take(&mut *accounts);
        let mut changed = !(previous.iter().map(|account| &account.config.provider))
            .eq(providers.iter().map(|config| &config.provider));
        for config in providers {
            let mut account = Account::reuse(config, &mut previous);
            if let Some(checked) =
                (checked.as_ref()).filter(|checked| checked.provider == account.config.provider)
            {
                account.config = Arc::new((*account.config).clone());
                (account.discovery).record(Ok(checked.zones.clone()), Instant::now());
                changed = true;
            }
            accounts.push(account);
        }
        changed
    }

    /// Lists the zones `provider` can manage, which checks its credentials,
    /// for [`Self::replace`] to use once it applies the provider.
    ///
    /// # Errors
    /// Returns the provider's refusal or API failure.
    pub async fn check(&self, provider: DnsProvider) -> Result<Checked, DnsError> {
        let zones = provider.zones(&self.http).await?;
        Ok(Checked { provider, zones })
    }

    /// The client used for provider APIs.
    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// Whether any provider manages routes' records.
    pub async fn manages_any_records(&self) -> bool {
        (self.accounts.read().await.iter()).any(|account| account.config.manage_records)
    }

    /// Rediscovers each provider's zones that are older than an hour, or
    /// whose failed discovery has waited out its backoff: 1 minute, doubling
    /// up to 15.
    pub async fn refresh(&self) {
        self.discover_where(Discovery::is_due).await;
    }

    /// Lists every provider's zones now, which also checks their credentials.
    /// Failures are kept per provider for status, and their old zones stay in
    /// use.
    pub async fn discover(&self) {
        self.discover_where(|_, _| true).await;
    }

    /// Discovers the zones of the providers `wanted` selects, one at a time.
    /// A provider replaced meanwhile drops its result.
    async fn discover_where(&self, wanted: impl Fn(&Discovery, Instant) -> bool) {
        let _discovering = self.discovering.lock().await;
        let now = Instant::now();
        let wanted: Vec<Arc<DnsProviderConfig>> = (self.accounts.read().await.iter())
            .filter(|account| wanted(&account.discovery, now))
            .map(|account| Arc::clone(&account.config))
            .collect();
        for config in wanted {
            let result = config.provider.zones(&self.http).await;
            let mut accounts = self.accounts.write().await;
            if let Some(account) =
                (accounts.iter_mut()).find(|account| Arc::ptr_eq(&account.config, &config))
            {
                account.discovery.record(result, Instant::now());
            }
        }
    }

    /// The provider and zone that own `hostname`.
    ///
    /// # Errors
    /// No zone contains it, or its longest matching zone has two providers.
    pub async fn zone_for(
        &self,
        hostname: &Hostname,
    ) -> Result<(Arc<DnsProviderConfig>, Zone), ZoneError> {
        let accounts = self.accounts.read().await;
        Account::zones(&accounts)
            .owner(hostname)
            .map(|(index, zone)| (Arc::clone(&accounts[index].config), zone.clone()))
    }

    /// Checks that `hostname` has an owner, as [`Self::zone_for`] does, whose
    /// latest discovery succeeded.
    ///
    /// # Errors
    /// [`Self::zone_for`]'s errors, or the owner's discovery failure.
    pub async fn check_owner(&self, hostname: &Hostname) -> Result<(), ZoneError> {
        let accounts = self.accounts.read().await;
        let (index, zone) = Account::zones(&accounts).owner(hostname)?;
        match &accounts[index].discovery.error {
            None => Ok(()),
            Some(error) => Err(ZoneError::CheckFailed {
                zone: zone.name.clone(),
                error: error.clone(),
            }),
        }
    }

    /// Whether replacing account `name` with `checked` (or deleting it with
    /// `None`) keeps a unique owner for `hostname` in the same or a more
    /// specific zone. An already broken configuration can still be repaired.
    pub async fn preserves_zone(
        &self,
        hostname: &Hostname,
        name: &DnsProviderName,
        checked: Option<&Checked>,
    ) -> bool {
        self.refresh().await;
        let accounts = self.accounts.read().await;
        let Ok((_, current)) = Account::zones(&accounts).owner(hostname) else {
            return true;
        };
        let remaining = accounts
            .iter()
            .filter(|account| account.config.name.as_ref() != Some(name))
            .map(|account| account.discovery.zones.as_slice())
            .chain(checked.map(|replacement| replacement.zones.as_slice()));
        Zones(remaining.collect())
            .owner(hostname)
            .is_ok_and(|(_, next)| next.name.is_within(&current.name))
    }

    /// Per-provider kind, zones and discovery health.
    pub async fn status(&self) -> Vec<DnsProviderStatus> {
        let accounts = self.accounts.read().await;
        let zones = Account::zones(&accounts);
        accounts
            .iter()
            .enumerate()
            .map(|(index, Account { config, discovery })| {
                let conflicts = zones.conflicts(index);
                let message = match (&discovery.error, conflicts.is_empty()) {
                    (Some(error), _) => format!("Zone discovery failed: {error}"),
                    (None, false) => format!(
                        "Zones also claimed by another provider are not used: {}",
                        conflicts.join(", ")
                    ),
                    (None, true) if discovery.zones.is_empty() => "No zones discovered yet".into(),
                    (None, true) => "Zones discovered".into(),
                };
                DnsProviderStatus {
                    name: config.name.clone(),
                    kind: config.provider.kind().into(),
                    manage_records: config.manage_records,
                    zones: discovery.zones.iter().map(|z| z.name.to_string()).collect(),
                    healthy: discovery.error.is_none() && conflicts.is_empty(),
                    readiness: None,
                    message,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
