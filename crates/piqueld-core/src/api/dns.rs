//! DNS provider accounts stored in the database: what the API takes to
//! create or change one, and what it returns, never their credentials.
use crate::names::string_enum;
pub use crate::names::{DnsProviderName, DnsProviderNameError};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

string_enum! {
    #[serde]
    /// The API a DNS provider account speaks.
    pub enum DnsProviderKind {
        /// Cloudflare.
        Cloudflare => "cloudflare",
        /// OVH.
        Ovh => "ovh",
    }
}

string_enum! {
    #[serde]
    /// An OVH API region.
    pub enum OvhEndpoint {
        /// OVH Europe.
        OvhEu => "ovh-eu",
        /// OVH Canada.
        OvhCa => "ovh-ca",
        /// OVH US.
        OvhUs => "ovh-us",
    }
}

impl DnsProviderKind {
    /// The provider's name, for people: `Cloudflare`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Cloudflare => "Cloudflare",
            Self::Ovh => "OVH",
        }
    }
}

impl OvhEndpoint {
    /// The region of the OVH accounts the endpoint serves, for people:
    /// `Europe`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::OvhEu => "Europe",
            Self::OvhCa => "Canada",
            Self::OvhUs => "United States",
        }
    }

    /// The region's API base URL.
    #[must_use]
    pub const fn url(self) -> &'static str {
        match self {
            Self::OvhEu => "https://eu.api.ovh.com/1.0",
            Self::OvhCa => "https://ca.api.ovh.com/1.0",
            Self::OvhUs => "https://api.us.ovhcloud.com/1.0",
        }
    }
}

/// A DNS provider account's credentials, selected by `kind`. The API takes
/// them but never returns them. Surrounding whitespace is removed.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum DnsCredentials {
    /// A Cloudflare account.
    Cloudflare {
        /// An API token scoped to Zone:Read and DNS:Edit on the zones
        /// piqueld may use.
        api_token: String,
    },
    /// An OVH account. The consumer key needs `GET` on `/domain/zone`, and
    /// `POST` and `DELETE` on `/domain/zone/*`; to manage records, also
    /// `GET` and `PUT` on `/domain/zone/*`.
    Ovh {
        /// The account's API region.
        endpoint: OvhEndpoint,
        /// The application key, which identifies the application.
        application_key: String,
        /// The application secret, which signs requests.
        application_secret: String,
        /// The consumer key, which authorizes the application on the
        /// account.
        consumer_key: String,
    },
}

impl DnsCredentials {
    /// The API region of an OVH account; `None` for others.
    #[must_use]
    pub const fn endpoint(&self) -> Option<OvhEndpoint> {
        match self {
            Self::Ovh { endpoint, .. } => Some(*endpoint),
            Self::Cloudflare { .. } => None,
        }
    }

    /// The API the account speaks.
    #[must_use]
    pub const fn kind(&self) -> DnsProviderKind {
        match self {
            Self::Cloudflare { .. } => DnsProviderKind::Cloudflare,
            Self::Ovh { .. } => DnsProviderKind::Ovh,
        }
    }

    /// The credentials without surrounding whitespace, or `None` when one
    /// is empty.
    #[must_use]
    pub fn trimmed(mut self) -> Option<Self> {
        let fields = match &mut self {
            Self::Cloudflare { api_token } => vec![api_token],
            Self::Ovh {
                application_key,
                application_secret,
                consumer_key,
                ..
            } => vec![application_key, application_secret, consumer_key],
        };
        for field in fields {
            let trimmed = field.trim();
            if trimmed.is_empty() {
                return None;
            }
            *field = trimmed.to_owned();
        }
        Some(self)
    }
}

/// Names the kind, never the credentials.
impl std::fmt::Debug for DnsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DnsCredentials({}, redacted)", self.kind())
    }
}

/// Creates or changes a DNS provider account stored in the database.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DnsProviderRequest {
    /// The account's credentials. Required to create an account; omitted,
    /// an existing one keeps its credentials.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credentials: Option<DnsCredentials>,
    /// Create, update and delete routes' A, AAAA and CNAME records in the
    /// account's zones. Omitted, an existing account keeps its setting, and
    /// a new one leaves its zones manual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manage_records: Option<bool>,
}

/// A DNS provider account stored in the database, without its credentials.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DnsProviderAccount {
    /// Its unique name.
    pub name: DnsProviderName,
    /// The API it speaks.
    pub kind: DnsProviderKind,
    /// The API region of an OVH account; absent for others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<OvhEndpoint>,
    /// piqueld manages routes' DNS records in its zones.
    pub manage_records: bool,
    /// When it was created, in Unix milliseconds.
    pub created_at_ms: i64,
    /// When it last changed, in Unix milliseconds.
    pub updated_at_ms: i64,
}

/// A read-only entry from `[[dns.providers]]`, without credentials.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct FileDnsProvider {
    /// Its unique name, if the file sets one. piqueld uses it instead of the
    /// stored account of the same name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<DnsProviderName>,
    /// Provider kind, such as `cloudflare` or `ovh`.
    pub kind: String,
    /// The API region of an OVH account; absent for others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<OvhEndpoint>,
    /// Whether piqueld manages routes' DNS records in its zones.
    pub manage_records: bool,
}

/// All DNS providers, without credentials.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DnsProviders {
    /// Whether the daemon blocks changes to stored accounts.
    pub pinned: bool,
    /// Read-only providers in configuration file order.
    #[serde(default)]
    pub file: Vec<FileDnsProvider>,
    /// The stored accounts, by name. piqueld doesn't use one whose name is
    /// also in `file`.
    pub accounts: Vec<DnsProviderAccount>,
}

impl DnsProviders {
    /// Whether the host file or the database provides a DNS account.
    #[must_use]
    pub fn configured(&self) -> bool {
        self.pinned || !self.file.is_empty() || !self.accounts.is_empty()
    }

    /// Whether the configuration file names a provider `name`, which piqueld
    /// uses instead of the stored account of that name.
    #[must_use]
    pub fn pins(&self, name: &DnsProviderName) -> bool {
        (self.file.iter()).any(|provider| provider.name.as_ref() == Some(name))
    }

    /// The stored accounts piqueld uses: those the file doesn't pin.
    pub fn active_accounts(&self) -> impl Iterator<Item = &DnsProviderAccount> {
        (self.accounts.iter()).filter(|account| !self.pins(&account.name))
    }

    /// The Cloudflare providers that can manage a tunnel, file entries
    /// first: each one's name, and whether piqueld manages routes' DNS
    /// records in its zones. Unnamed file entries are left out.
    #[must_use]
    pub fn cloudflare(&self) -> Vec<(DnsProviderName, bool)> {
        let kind = DnsProviderKind::Cloudflare;
        let file = (self.file.iter())
            .filter(|provider| provider.kind == kind.as_str())
            .filter_map(|provider| Some((provider.name.clone()?, provider.manage_records)));
        let stored = (self.active_accounts())
            .filter(|account| account.kind == kind)
            .map(|account| (account.name.clone(), account.manage_records));
        file.chain(stored).collect()
    }
}

/// A Cloudflare account that owns one or more zones visible to a DNS token.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct CloudflareAccount {
    /// Cloudflare's account ID.
    pub id: String,
    /// Account name as shown by Cloudflare.
    pub name: String,
}

/// Where piqueld created a Cloudflare Tunnel. An imported tunnel has no owner here.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TunnelOwner {
    /// Name of the Cloudflare DNS provider used to manage the tunnel, from
    /// the configuration file or stored.
    pub provider: DnsProviderName,
    /// Cloudflare account that owns the tunnel.
    pub account_id: String,
    /// Tunnel name in Cloudflare.
    pub name: String,
}
