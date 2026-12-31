//! The managed gateway, its routes, DNS records and certificates.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::EnvironmentId;
pub use crate::names::{
    AppsHostname, TailnetHostname, TailnetHostnameError, TailnetTag, TailnetTagError,
};
use crate::names::{compared_as_string, string_enum};
pub use crate::tailnet::BackendState;

/// Managed gateway health, per listener, and route diagnostics.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct IngressStatus {
    /// Whether the gateway runs: while public or private traffic is on.
    pub enabled: bool,
    /// Whether the gateway has accepted its desired configuration (or is
    /// stopped), and in tunnel mode whether the tunnel is connected. Public
    /// routes depend only on this.
    pub healthy: bool,
    /// Where the gateway stands: pending while it or its tunnel starts or a
    /// listener change applies, and degraded while it, its tunnel or an
    /// application's network fails. Absent from older daemons.
    #[serde(
        default,
        deserialize_with = "super::CheckState::known",
        skip_serializing_if = "Option::is_none"
    )]
    pub readiness: Option<super::CheckState>,
    /// Whether the gateway accepted its desired configuration (or is
    /// stopped), whatever one application's network does. Unlike `healthy`,
    /// another application's failure does not clear it.
    #[serde(default)]
    pub gateway: bool,
    /// Safe diagnostic, with detailed causes in daemon logs.
    pub message: String,
    /// How public routes reach the gateway.
    #[serde(default)]
    pub public: PublicIngressStatus,
    /// Whether public routes reach the gateway. Absent from older daemons.
    #[serde(
        default,
        deserialize_with = "super::CheckState::known",
        skip_serializing_if = "Option::is_none"
    )]
    pub public_readiness: Option<super::CheckState>,
    /// The private listener and the apps tailnet node carrying its traffic.
    #[serde(default)]
    pub private: PrivateIngressStatus,
    /// Deployed routes and their latest independent HTTPS probes, limited to
    /// applications the caller can read.
    pub routes: Vec<RouteStatus>,
}

/// How public routes reach piqueld: the `ingress.public` setting turns
/// public traffic on, and the selected Cloudflare Tunnel, saved in Settings
/// or `[ingress.tunnel]`, carries it instead of the host's ports.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PublicTraffic {
    /// Public routes are not served, and ports 80 and 443 stay closed.
    #[default]
    Off,
    /// Public routes arrive on the host's ports 80 and 443.
    Direct,
    /// Public routes arrive through the Cloudflare Tunnel; no inbound port
    /// is open. Without its credentials, public routes are not served,
    /// and the ports stay closed.
    Tunnel,
}

impl PublicTraffic {
    /// The mode while the public traffic switch is `public`, with a tunnel
    /// `selected` or not.
    #[must_use]
    pub const fn of(public: bool, selected: bool) -> Self {
        match (public, selected) {
            (false, _) => Self::Off,
            (true, false) => Self::Direct,
            (true, true) => Self::Tunnel,
        }
    }

    /// How the CLI and the dashboard name it.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Direct => "ports 80 and 443",
            Self::Tunnel => "Cloudflare Tunnel",
        }
    }
}

/// How public routes reach the gateway, with the tunnel's connection.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PublicIngressStatus {
    /// Public traffic is off: public routes are not served.
    #[default]
    Off,
    /// The gateway publishes ports 80 and 443 on the host.
    Direct,
    /// `cloudflared` connects out to Cloudflare, which terminates TLS and
    /// forwards to the gateway. No inbound port is open.
    Tunnel {
        /// Tunnel ID from its credentials file.
        id: String,
        /// `cloudflared` holds a connection to Cloudflare's edge, from its
        /// healthcheck of `/ready`.
        connected: bool,
        /// Safe diagnostic, with detailed causes in daemon logs.
        message: String,
    },
}

/// The gateway's private listener, reached through the apps tailnet node.
/// A broken node degrades only private routes.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct PrivateIngressStatus {
    /// Whether private traffic is on.
    pub enabled: bool,
    /// The node is logged in and the gateway serves the private listener.
    pub healthy: bool,
    /// Where the node stands: pending while it starts or waits for a person.
    /// Absent from older daemons.
    #[serde(
        default,
        deserialize_with = "super::CheckState::known",
        skip_serializing_if = "Option::is_none"
    )]
    pub readiness: Option<super::CheckState>,
    /// Tailscale backend state of the node, such as `Running` or `NeedsLogin`,
    /// or `Failed` once the gateway or the node has been down for a minute
    /// without waiting for a person.
    pub state: String,
    /// The node's fully qualified `MagicDNS` name.
    pub dns_name: Option<String>,
    /// The node's tailnet addresses, which private hostnames must resolve to.
    pub addresses: Vec<String>,
    /// Next step or failure without a login URL. Operators with
    /// `settings:manage` can get the pending link from Tailscale Services.
    pub message: String,
    /// Status of automatic Tailscale Service management through the Tailscale
    /// API, when `[ingress.private.services]` is configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub services_api: Option<TailnetServicesApiStatus>,
}

/// Status of the Tailscale API credentials piqueld uses to create and delete
/// Tailscale Services for private routes on `ts.net` hostnames.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TailnetServicesApiStatus {
    /// Whether the Tailscale API credentials are working.
    pub healthy: bool,
    /// Where the integration stands: pending until the first credential
    /// check, and degraded without a tag to log nodes in with. Absent from
    /// older daemons.
    #[serde(
        default,
        deserialize_with = "super::CheckState::known",
        skip_serializing_if = "Option::is_none"
    )]
    pub readiness: Option<super::CheckState>,
    /// Safe diagnostic describing the credential check or latest failure.
    pub message: String,
}

/// Stored or configured Tailscale Services API integration and its live health.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TailnetServicesIntegration {
    /// Pending apps-node login, visible only with `settings:manage`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_url: Option<String>,
    /// Whether automatic Tailscale Service management is configured.
    pub configured: bool,
    /// Where the active credentials come from: absent (`default`), stored
    /// through the API (`changed`), or pinned in `[ingress.private.services]`
    /// (`configured`).
    #[serde(default)]
    pub source: super::SettingSource,
    /// Whether credentials are stored in the database, including unused ones
    /// left behind when `[ingress.private.services]` pins the integration.
    #[serde(default)]
    pub stored: bool,
    /// The active Tailscale OAuth client ID, when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_client_id: Option<String>,
    /// Optional Tailscale ACL tag attached to created Services and to the
    /// auth keys that log piqueld's nodes in, such as `tag:piqueld`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<TailnetTag>,
    /// Latest credential check or failure, when configured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<TailnetServicesApiStatus>,
}

/// What `PUT /api/v1/system/tailnet-services` takes: the Tailscale OAuth
/// client credentials and optional ACL tag.
#[derive(Clone, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TailnetServicesRequest {
    /// Tailscale OAuth client ID.
    pub oauth_client_id: String,
    /// Tailscale OAuth client secret; required when first storing, optional
    /// when updating only the client ID or tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth_client_secret: Option<String>,
    /// Optional Tailscale ACL tag attached to created Services and to the
    /// single-use auth keys that log piqueld's nodes in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<TailnetTag>,
}

impl TailnetServicesRequest {
    /// The request without whitespace around the client ID and secret, or
    /// `None` when either is empty or the client ID holds whitespace.
    #[must_use]
    pub fn trimmed(mut self) -> Option<Self> {
        let id = self.oauth_client_id.trim();
        if id.is_empty() || id.contains(char::is_whitespace) {
            return None;
        }
        self.oauth_client_id = id.to_owned();
        if let Some(secret) = &mut self.oauth_client_secret {
            let trimmed = secret.trim();
            if trimmed.is_empty() {
                return None;
            }
            *secret = trimmed.to_owned();
        }
        Some(self)
    }
}

impl std::fmt::Debug for TailnetServicesRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TailnetServicesRequest")
            .field("oauth_client_id", &self.oauth_client_id)
            .field(
                "oauth_client_secret",
                &self.oauth_client_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("tag", &self.tag)
            .finish()
    }
}

impl PublicIngressStatus {
    /// The public traffic mode this status reports.
    #[must_use]
    pub const fn mode(&self) -> PublicTraffic {
        match self {
            Self::Off => PublicTraffic::Off,
            Self::Direct => PublicTraffic::Direct,
            Self::Tunnel { .. } => PublicTraffic::Tunnel,
        }
    }
}

impl PrivateIngressStatus {
    /// Whether the listener has been down too long to still be starting.
    #[must_use]
    pub fn failed(&self) -> bool {
        BackendState::from(self.state.clone()) == BackendState::Failed
    }

    /// The node's tailnet domain, such as `tail1234.ts.net`, the parent of
    /// its `MagicDNS` name, once it has one.
    #[must_use]
    pub fn tailnet(&self) -> Option<crate::manifest::Hostname> {
        crate::manifest::Hostname::parse(self.dns_name.as_deref()?)
            .ok()?
            .parent()
    }
}

/// The records a route's hostname needs. piqueld creates them where its DNS
/// provider manages records (see [`DnsRecordState`]); otherwise operators
/// copy them to their DNS provider.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DnsRecords {
    /// Public routes: A/AAAA records to this server's public addresses.
    ServerAddresses {
        /// `[ingress] public_addresses`; empty when not configured.
        #[serde(default)]
        addresses: Vec<String>,
    },
    /// Public routes in tunnel mode: a proxied CNAME record to the tunnel.
    TunnelCname {
        /// `<tunnel-id>.cfargotunnel.com`.
        target: String,
    },
    /// Private routes: the apps tailnet node's addresses, empty until it has
    /// joined the tailnet.
    TailnetAddresses {
        /// IPv4 and IPv6 tailnet addresses.
        addresses: Vec<String>,
    },
    /// Private routes on a Tailscale Service's `ts.net` hostname: none, since
    /// `MagicDNS` answers once the service is approved for the apps node.
    TailnetService {
        /// The service, as Tailscale spells it: `svc:<service>`.
        service: String,
    },
}

/// `A/AAAA -> 192.0.2.1`, the tunnel's CNAME, the tailnet addresses, or the
/// Tailscale Service.
impl std::fmt::Display for DnsRecords {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ServerAddresses { addresses } if addresses.is_empty() => {
                formatter.write_str("A/AAAA -> this server's public addresses")
            }
            Self::TunnelCname { target } => write!(formatter, "CNAME (proxied) -> {target}"),
            Self::TailnetAddresses { addresses } if addresses.is_empty() => {
                formatter.write_str("A/AAAA -> the apps node's tailnet addresses, once it joins")
            }
            Self::ServerAddresses { addresses } | Self::TailnetAddresses { addresses } => {
                write!(formatter, "A/AAAA -> {}", addresses.join(", "))
            }
            Self::TailnetService { service } => write!(formatter, "MagicDNS -> {service}"),
        }
    }
}

string_enum! {
    #[serde]
    /// Who keeps a route's DNS records current.
    #[derive(Default)]
    pub enum DnsRecordState {
        /// The operator: no provider with `manage_records` hosts the hostname's
        /// zone, or a direct public route has no `[ingress] public_addresses`.
        #[default]
        Manual => "manual",
        /// piqueld created the records and keeps them current.
        Managed => "managed",
        /// piqueld will manage the records but has not written them yet: the
        /// gateway has not applied the route, the apps node has no addresses
        /// yet, or the provider failed and the change is retried.
        Pending => "pending",
        /// A record piqueld does not own already exists at the hostname. piqueld
        /// never overwrites it; remove it to let piqueld manage the hostname.
        DnsConflict => "dns_conflict",
        /// Tailscale: `MagicDNS` answers for a Tailscale Service's `ts.net`
        /// hostname, so there are no records to keep.
        Tailscale => "tailscale",
    }
}

string_enum! {
    #[serde]
    /// A Tailscale program piqueld runs from its `PATH` to connect a tailnet node.
    pub enum TailscaleProgram {
        /// The CLI that logs the node in and changes what it serves.
        Tailscale => "tailscale",
        /// The daemon that owns the node.
        Tailscaled => "tailscaled",
    }
}

impl TailscaleProgram {
    /// How to make Tailscale available to piqueld.
    pub const INSTALL: &str = "Install Tailscale on the daemon's host and check the service's PATH. \
                               On NixOS, update the piqueld flake input and rebuild.";
}

/// Login and certificate state of the daemon's own tailnet node.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TailnetStatus {
    /// The node is connected, or connecting.
    pub enabled: bool,
    /// Who sets the node: nobody, the API, or the configuration file's
    /// `[tailscale]`, which the API can't change. A node the file sets that
    /// isn't enabled is turned off by its `enabled = false`.
    #[serde(default)]
    pub source: super::SettingSource,
    /// The name the API connected the node as, which a rename or a retry
    /// starts from. It stays while the configuration file turns the node
    /// off. `None` without one, or when the file sets the node.
    #[serde(default)]
    pub hostname: Option<TailnetHostname>,
    /// The URL that logs the node in, while it waits for a login.
    #[serde(default)]
    pub login_url: Option<String>,
    /// The node is logged in and serves an unexpired certificate.
    pub healthy: bool,
    /// Where the node stands: pending while it starts or waits for a person.
    /// Absent from older daemons.
    #[serde(
        default,
        deserialize_with = "super::CheckState::known",
        skip_serializing_if = "Option::is_none"
    )]
    pub readiness: Option<super::CheckState>,
    /// Tailscale backend state, such as `Running` or `NeedsLogin`, or
    /// `Failed` when piqueld couldn't start the node.
    #[schema(value_type = String)]
    pub state: BackendState,
    /// The node's fully qualified `MagicDNS` name.
    pub dns_name: Option<String>,
    /// The node's HTTPS origin, including a non-443 port, once it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Expiry of the served HTTPS certificate.
    pub certificate_expires_at_ms: Option<i64>,
    /// Whether `auth.public_url` is the node's HTTPS origin.
    pub public_url_matches: bool,
    /// Safe diagnostic, with detailed causes in daemon logs.
    pub message: String,
    /// A Tailscale program the node needs that isn't on the daemon's `PATH`:
    /// `tailscale`, which logs it in and changes what it serves, or
    /// `tailscaled`, which runs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing_program: Option<TailscaleProgram>,
}

impl TailnetStatus {
    /// Whether the configuration file's `[tailscale] enabled = false` turns
    /// the node off.
    #[must_use]
    pub const fn turned_off(&self) -> bool {
        !self.enabled && matches!(self.source, super::SettingSource::Configured)
    }

    /// The node's HTTPS origin when it is enabled, healthy and running, or
    /// `None` otherwise.
    #[must_use]
    pub fn serving_url(&self) -> Option<&str> {
        self.url
            .as_deref()
            .filter(|_| self.enabled && self.healthy && self.state == BackendState::Running)
    }
}

/// Connect a dedicated node by name.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TailnetNodeRequest {
    /// The node's name, which becomes `<hostname>.<tailnet>.ts.net`.
    pub hostname: TailnetHostname,
}

/// The apps node would share its name on the tailnet.
#[derive(Debug, thiserror::Error)]
pub enum AppsNodeNameConflict {
    /// A dedicated dashboard node has it, or would take it.
    #[error(
        "The dashboard node and the apps node can't both be named {0}: choose different names. The daemon setting ingress.apps_hostname names the apps node"
    )]
    DashboardNode(AppsHostname),
    /// The Tailscale Service of a private route has it. The route isn't named,
    /// since the caller may not be allowed to read its application.
    #[error(
        "A private route's Tailscale Service is already named {0}: choose another apps node name"
    )]
    Service(AppsHostname),
}

impl AppsHostname {
    /// Checks this name against `dashboard`, the dashboard node's.
    ///
    /// # Errors
    /// Returns an error when the two names match, ignoring ASCII case.
    pub fn check_dashboard_node(&self, dashboard: &str) -> Result<(), AppsNodeNameConflict> {
        if self.matches(dashboard) {
            return Err(AppsNodeNameConflict::DashboardNode(self.clone()));
        }
        Ok(())
    }
}

impl TailnetNodeRequest {
    /// Checks a dedicated name against the reserved apps node name.
    ///
    /// # Errors
    /// Returns an error when the two names match, ignoring ASCII case.
    pub fn check_name(&self, apps_hostname: &AppsHostname) -> Result<(), AppsNodeNameConflict> {
        apps_hostname.check_dashboard_node(self.hostname.as_str())
    }
}

impl std::fmt::Display for TailnetNodeRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.hostname.fmt(f)
    }
}

/// Everything piqueld does with Tailscale, from
/// `GET /api/v1/system/tailscale`: how ready each capability is, and the
/// dashboard node and Tailscale Services integration behind them.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TailscaleOverview {
    /// One verdict per capability, in a stable order.
    pub capabilities: Vec<TailscaleCapability>,
    /// The dashboard node.
    pub dashboard: TailnetStatus,
    /// The OAuth client behind Tailscale Services and automatic enrollment.
    pub services: TailnetServicesIntegration,
}

/// How ready one Tailscale capability is, and what to do next.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct TailscaleCapability {
    /// Which capability this is.
    pub id: TailscaleCapabilityId,
    /// Where it stands.
    pub state: super::CheckState,
    /// What was found, without secrets.
    pub message: String,
    /// What to do next; absent when nothing is needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
}

string_enum! {
    #[serde]
    /// A capability Tailscale gives piqueld.
    pub enum TailscaleCapabilityId {
        /// piqueld's own node serves the dashboard and API on the tailnet.
        DashboardNode => "dashboard_node",
        /// The gateway's apps node serves private routes.
        AppsNode => "apps_node",
        /// piqueld creates and approves Tailscale Services, and enrolls nodes
        /// with keys it mints, through an OAuth client.
        Services => "services",
        /// Tokens and agents can be bound to a tailnet user or tag.
        TokenBindings => "token_bindings",
    }
}

impl TailscaleCapabilityId {
    /// Display name, e.g. `Dashboard node`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::DashboardNode => "Dashboard node",
            Self::AppsNode => "Apps node",
            Self::Services => "Tailscale Services",
            Self::TokenBindings => "Tailnet-bound tokens",
        }
    }
}

/// What `PUT /api/v1/system/tailscale` connects: a dedicated dashboard node,
/// the OAuth client, or both. What it leaves out stays as it is.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TailscaleRequest {
    /// The dedicated dashboard node's name, which becomes
    /// `<hostname>.<tailnet>.ts.net`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<TailnetHostname>,
    /// The OAuth client. With a tag, piqueld also enrolls a new dashboard
    /// node with a key it mints, so it needs no login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<TailnetServicesRequest>,
}

/// The DNS providers piqueld uses, from the configuration file or stored in
/// the database, and the DNS-01 certificates it issues through them.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DnsStatus {
    /// Providers in configuration file order, then stored accounts by name.
    pub providers: Vec<DnsProviderStatus>,
    /// Certificates that routes need, or that are kept until they expire.
    pub certificates: Vec<CertificateStatus>,
}

/// Zone discovery state of one configured DNS provider.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct DnsProviderStatus {
    /// The provider's name; absent for an unnamed one in the configuration
    /// file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<super::DnsProviderName>,
    /// Provider kind, such as `cloudflare` or `ovh`.
    pub kind: String,
    /// piqueld manages routes' DNS records in this provider's zones.
    #[serde(default)]
    pub manage_records: bool,
    /// Zones discovered through the provider's API, including conflicting ones.
    pub zones: Vec<String>,
    /// The latest discovery succeeded and no zone is claimed by another provider.
    pub healthy: bool,
    /// Where the provider stands: pending until it finds a zone. Absent from
    /// older daemons.
    #[serde(
        default,
        deserialize_with = "super::CheckState::known",
        skip_serializing_if = "Option::is_none"
    )]
    pub readiness: Option<super::CheckState>,
    /// Safe diagnostic: the discovery error or the conflicting zones.
    pub message: String,
}

/// One certificate issued through DNS-01, which covers a single name.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct CertificateStatus {
    /// Covered name: a wildcard such as `*.example.com`, or an exact hostname.
    pub name: String,
    /// Route hostnames served with it; empty once no route needs it.
    pub hostnames: Vec<String>,
    /// Expiry of the stored certificate, absent until one is issued.
    pub expires_at_ms: Option<i64>,
    /// Latest issuance or renewal failure, cleared by the next success.
    pub error: Option<String>,
}

/// HTTPS readiness is separate from application rollout success.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
pub struct RouteStatus {
    /// Owning environment identity.
    pub environment_id: EnvironmentId,
    /// The route's name, when it has one.
    #[serde(default)]
    pub name: Option<crate::RouteName>,
    /// Exact public DNS hostname.
    pub hostname: String,
    /// Effective visibility, which selects the listener serving the route.
    pub visibility: crate::manifest::Visibility,
    /// The records the hostname needs.
    pub dns: DnsRecords,
    /// Whether piqueld manages those records.
    #[serde(default)]
    pub dns_state: DnsRecordState,
    /// Backend service or redirect.
    #[serde(flatten)]
    pub target: crate::manifest::RouteTarget,
    /// disabled, pending, ready, or failed.
    pub state: String,
    /// Diagnostic explaining DNS, TLS, or gateway readiness.
    pub message: String,
}

string_enum! {
    /// Whether a route serves trusted HTTPS. [`RouteStatus::state`] keeps
    /// it a `String`, so a client still reads a state a newer daemon adds.
    pub enum RouteState {
        /// Ingress, or the private listener the route needs, is disabled.
        Disabled => "disabled",
        /// The gateway or HTTPS is not verified yet.
        Pending => "pending",
        /// DNS and trusted HTTPS are verified from the daemon.
        Ready => "ready",
        /// The route can't be served, such as without a certificate.
        Failed => "failed",
    }
}
compared_as_string!(RouteState);
