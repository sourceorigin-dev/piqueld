//! Read-only host configuration for the piqueld daemon: its configuration
//! file, the DNS provider accounts it names, the private state and runtime
//! directories it prepares, and the clients of the local APIs it reads
//! through socket files, such as `tailscaled`'s.

mod build;
mod credential;
pub mod directories;
pub mod dns;
mod github;
mod listeners;
mod notifications;
pub mod runtime_dir;
mod ssh_hosts;
pub mod tailscale;
mod telemetry;
mod tunnel;
pub mod unix_http;
pub mod unix_socket;
mod view;
pub use build::BuildConfig;
use credential::Resolution;
pub use credential::{Credential, CredentialError, CredentialFile};
pub use github::{GithubAppConfig, GithubConfig};
pub use listeners::ListenError;
pub use notifications::{DestinationConfig, NotificationsConfig};
pub use ssh_hosts::{SshHostConfig, SshRepositoryConfig};
pub use telemetry::{Headers, HeadersError, OtlpEndpoint, TelemetryConfig};
pub use tunnel::{TunnelConfig, TunnelConfigError, TunnelCredentials};

use piqueld_core::ErrorChain as _;
use piqueld_core::TomlDiagnostic;
use piqueld_core::names::{AppsHostname, DNS_LABEL, is_label};
use piqueld_core::settings::{APPS_HOSTNAME, ConfiguredSettings, Requirement, SettingLayers};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use thiserror::Error;
use utoipa::ToSchema;

/// Implements [`ToSchema`] for `#[serde(try_from = "Raw")]` types as the
/// schema of `Raw`, the TOML form they are read from.
macro_rules! schema_from_raw {
    ($($type:ident => $raw:ty),* $(,)?) => {$(
        impl utoipa::PartialSchema for $type {
            fn schema() -> utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> {
                <$raw as utoipa::PartialSchema>::schema()
            }
        }

        impl utoipa::ToSchema for $type {
            fn name() -> std::borrow::Cow<'static, str> {
                stringify!($type).into()
            }

            fn schemas(
                schemas: &mut Vec<(String, utoipa::openapi::RefOr<utoipa::openapi::schema::Schema>)>,
            ) {
                <$raw as utoipa::ToSchema>::schemas(schemas);
            }
        }
    )*};
}
pub(crate) use schema_from_raw;

/// The daemon's configuration file, `/etc/piqueld/config.toml` unless
/// `piqueld --config` selects another. Every setting is optional unless it
/// says otherwise. The daemon reads the file once at startup, so restart it
/// to apply a change.
///
/// Daemon settings, such as how long history is kept, change while the
/// daemon runs, through `piquelctl settings`, the API and the dashboard,
/// unless `settings` sets them here.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DaemonConfig {
    /// API listeners and state directories.
    #[serde(default)]
    pub server: ServerConfig,
    /// The website's origin.
    #[serde(default)]
    pub auth: AuthConfig,
    /// The daemon's own tailnet node, which serves the website over HTTPS.
    #[serde(default)]
    pub tailscale: TailscaleConfig,
    /// The Docker Engine piqueld manages.
    #[serde(default)]
    pub docker: DockerConfig,
    /// Where images build.
    #[serde(default)]
    pub build: BuildConfig,
    /// The managed HTTP gateway that serves applications' routes.
    #[serde(default)]
    pub ingress: IngressConfig,
    /// DNS provider accounts, for certificates and routes' DNS records.
    #[serde(default)]
    pub dns: DnsConfig,
    /// Export of the daemon's traces, metrics and logs over OTLP.
    #[serde(default)]
    pub telemetry: TelemetryConfig,
    /// The GitHub App piqueld acts as.
    #[serde(default)]
    pub github: GithubConfig,
    /// Notification destinations this file declares.
    #[serde(default)]
    pub notifications: NotificationsConfig,
    /// Machines this file declares, by `<name>`, such as
    /// `[machines.nixosbtw]` with `docker = "tcp://nixosbtw:2375"`, or
    /// `[machines.host]` for the host's own settings. Settings a machine
    /// omits take the defaults of a machine added in the dashboard, the
    /// host's included: set `previews = {}` for the host to keep running
    /// previews there. Each pins the machine of its name: the API,
    /// `piquelctl machine` and the dashboard can't change it, and a machine
    /// of that name set through them is kept, unused, until the file no
    /// longer declares it.
    #[serde(default)]
    #[schema(value_type = BTreeMap<String, piqueld_core::machines::MachineSettings>)]
    pub machines:
        BTreeMap<piqueld_core::machines::MachineName, piqueld_core::machines::MachineSettings>,
    /// The former place of the daemon setting `checkouts.max_bytes`.
    #[serde(default)]
    pub checkouts: CheckoutsConfig,
    /// Daemon settings this file pins, by section: `retention.event_days`
    /// is `event_days` under `[settings.retention]`. The API, `piquelctl
    /// settings` and the dashboard show a pinned setting as set in the
    /// configuration file, and can't change it; one the file omits takes the
    /// value set through the API, else its default. TOML has no null, so
    /// `"none"` pins a setting such as `auth.max_token_days` to no limit.
    /// An unknown section or setting, or a value the setting doesn't take,
    /// fails the file. You can pin `build.unavailable` before connecting a
    /// build machine. It applies once you connect one.
    #[serde(default, deserialize_with = "DaemonConfig::pinned_settings")]
    #[schema(value_type = piqueld_core::settings::Settings)]
    pub settings: ConfiguredSettings,
    /// Where piqueld reads its release channels' feeds.
    #[serde(default)]
    pub updates: UpdatesConfig,
}

impl DaemonConfig {
    /// The standalone JSON Schema of the configuration file, published as
    /// `docs/piqueld-config.schema.json` for editor completion and inline
    /// errors. It covers structure only: cross-field rules and ranges are
    /// checked when the configuration loads.
    #[must_use]
    pub fn json_schema() -> Value {
        let mut schema =
            piqueld_core::json_schema::standalone::<Self>("piqueld daemon configuration");
        ConfiguredSettings::write_null_as_none(&mut schema);
        schema
    }

    /// Returns the built-in configuration after applying the same validation
    /// used for file-backed configuration.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Invalid`] if a built-in default violates a
    /// configuration invariant.
    pub fn validated_default() -> Result<Self, ConfigError> {
        let config = Self::default();
        config.validate()?;
        Ok(config)
    }

    /// Reads, parses, and validates configuration without modifying its source.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] when the file cannot be read or the configuration
    /// is malformed or invalid.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let source = std::fs::read_to_string(path).map_err(ConfigError::Read)?;
        Self::from_toml(&source)
    }

    /// Checks a configuration file as [`Self::load`] would, without reading
    /// credential files or touching anything else on the host. This is
    /// `piqueld check-config`, which can run where the credentials are absent,
    /// such as a Nix build. Credential files are only located: their contents
    /// (readable, non-empty, a tunnel credentials file, a valid webhook URL)
    /// are checked at startup.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] when the file cannot be read or the configuration
    /// is malformed or invalid.
    pub fn check(path: impl AsRef<Path>) -> Result<(), ConfigError> {
        Self::load_structural(path).map(drop)
    }

    /// Loads a configuration file as [`Self::check`] checks it, locating
    /// credential files without reading them, for a tool that needs its
    /// settings but runs outside the service, such as `piqueld update`.
    ///
    /// # Errors
    /// Returns read, parse, and validation failures.
    pub fn load_structural(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Resolution::Structural.during(|| Self::load(path))
    }

    /// Parses and validates a TOML configuration document. An unset
    /// `auth.public_url` becomes the dashboard hostname's HTTPS origin.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] when the document is malformed or violates a
    /// host configuration invariant.
    pub fn from_toml(source: &str) -> Result<Self, ConfigError> {
        let mut config: Self = toml::from_str(source)
            .map_err(|error| ConfigError::Parse(TomlDiagnostic::new(source, &error)))?;
        if config.auth.public_url.is_none() {
            config.auth.public_url = config
                .ingress
                .private
                .dashboard_hostname
                .as_ref()
                .map(|hostname| format!("https://{hostname}"));
        }
        config.pin_legacy_settings()?;
        config.validate()?;
        Ok(config)
    }

    /// Pins the daemon settings set at their paths outside `[settings]`,
    /// such as `[ingress] enabled`, or under their former keys, as though
    /// `[settings]` set them. `[ingress] enabled = false` also pins private
    /// traffic off unless `[settings.ingress] private` sets it.
    ///
    /// # Errors
    /// [`ConfigError::Invalid`] when two of a setting's places set it.
    fn pin_legacy_settings(&mut self) -> Result<(), ConfigError> {
        let explicit_private = self.settings.pins("ingress.private");
        let former_public = self.settings.take("ingress.enabled");
        let former_private = self.settings.take("ingress.private_enabled");
        let checked = former_private.as_ref().is_none_or(Value::is_boolean);
        let all_off = [
            former_public.as_ref(),
            self.ingress.enabled.map(Value::from).as_ref(),
        ]
        .contains(&Some(&Value::Bool(false)));
        let legacy = [
            (
                "build.parallel",
                "[build] parallel",
                self.build
                    .parallel
                    .map(|parallel| Value::from(parallel.get())),
            ),
            (
                "checkouts.max_bytes",
                "[checkouts] max_bytes",
                self.checkouts
                    .max_bytes
                    .map(|max_bytes| Value::from(max_bytes.get())),
            ),
            (
                "ingress.public",
                "[settings.ingress] enabled",
                former_public,
            ),
            (
                "ingress.public",
                "[ingress] enabled",
                self.ingress.enabled.map(Value::from),
            ),
            (
                "ingress.private",
                "[settings.ingress] private_enabled",
                former_private,
            ),
            (
                "ingress.private",
                "[ingress.private] enabled",
                self.ingress.private.enabled.map(Value::from),
            ),
            (
                APPS_HOSTNAME,
                "[ingress.private] hostname",
                (self.ingress.private.hostname.as_ref()).map(|name| Value::from(name.as_str())),
            ),
            (
                "telemetry.containers",
                "[telemetry] containers",
                self.telemetry.containers.map(Value::from),
            ),
        ];
        for (key, path, value) in legacy {
            self.settings
                .pin_legacy(key, path, value)
                .map_err(|error| ConfigError::Invalid(format!("[settings]: {error}")))?;
        }
        if all_off && !explicit_private && checked {
            self.settings.set("ingress.private", false.into());
        }
        Ok(())
    }

    /// Reads the `[settings]` table, by section and field, refusing a
    /// number that isn't finite, such as `nan`, which no setting takes.
    fn pinned_settings<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<ConfiguredSettings, D::Error> {
        use serde::de::Error as _;
        let sections =
            BTreeMap::<String, BTreeMap<String, toml::Value>>::deserialize(deserializer)?;
        let mut pinned = BTreeMap::new();
        for (section, fields) in sections {
            let mut values = BTreeMap::new();
            for (field, value) in fields {
                if let toml::Value::Float(number) = value
                    && !number.is_finite()
                {
                    return Err(D::Error::custom(format!(
                        "[settings]: {section}.{field} must be a finite number, not {number}"
                    )));
                }
                values.insert(
                    field,
                    serde_json::to_value(value).map_err(D::Error::custom)?,
                );
            }
            pinned.insert(section, values);
        }
        Ok(pinned.into())
    }

    /// What the configuration file offers the daemon settings that need it,
    /// such as a build machine. The daemon adds what it offers through the
    /// API, such as a stored build machine.
    #[must_use]
    pub fn requirements(&self) -> BTreeSet<Requirement> {
        self.build
            .remote
            .iter()
            .map(|_| Requirement::BuildMachine)
            .collect()
    }

    /// Checks cross-field and range invariants that serde cannot express:
    /// non-zero ports, distinct absolute state directories, a data directory
    /// Docker can bind-mount, the public origin, the Docker socket path,
    /// `server.allowed_hosts` DNS hostname syntax, and the daemon settings.
    fn validate(&self) -> Result<(), ConfigError> {
        self.telemetry.validate()?;
        self.notifications.validate()?;
        for (name, machine) in &self.machines {
            machine
                .check(name)
                .map_err(|error| ConfigError::Invalid(format!("machines.{name}: {error}")))?;
        }
        self.dns.validate()?;
        self.checkouts.validate_ssh()?;
        self.settings
            .check(&Requirement::ALL.into())
            .map_err(|error| ConfigError::Invalid(format!("[settings]: {error}")))?;
        for (name, path) in [
            ("server.data_dir", &self.server.data_dir),
            ("server.runtime_dir", &self.server.runtime_dir),
        ] {
            absolute_path(name, path)?;
            ConfigError::require(
                path.file_name().is_some(),
                format!("{name} must name a directory"),
            )?;
        }
        ConfigError::require(
            !self.server.data_dir.to_string_lossy().contains([':', ',']),
            "server.data_dir must not contain ':' or ','",
        )?;
        ConfigError::require(
            self.server.data_dir != self.server.runtime_dir,
            "server.data_dir and server.runtime_dir must be different directories",
        )?;
        ConfigError::require(
            url::Url::parse(&self.updates.feed_url).is_ok_and(|url| {
                matches!(url.scheme(), "http" | "https")
                    && url.username().is_empty()
                    && url.password().is_none()
            }),
            "updates.feed_url must be an HTTP or HTTPS URL without credentials",
        )?;
        if let Some(public_url) = &self.auth.public_url {
            AuthConfig::validate_origin(public_url)
                .map_err(|error| ConfigError::Invalid(error.to_string()))?;
        }
        self.tailscale.validate()?;
        self.ingress.validate(&self.settings)?;
        self.check_mcp_hostname()?;
        if self.settings.pins(APPS_HOSTNAME) {
            let pinned = SettingLayers {
                configured: self.settings.clone(),
                ..SettingLayers::default()
            };
            self.check_apps_hostname(&pinned.effective().ingress.apps_hostname)?;
        }
        absolute_file("docker.socket", &self.docker.socket)?;
        self.docker.validate()?;
        ConfigError::require(
            self.server.allowed_hosts.iter().all(|host| {
                host.len() <= 253 && host.split('.').all(|label| is_label(label, DNS_LABEL))
            }),
            "server.allowed_hosts must contain DNS hostnames without schemes, ports, or wildcards",
        )?;
        ConfigError::require(
            self.server.port != 0,
            "server.port must be greater than zero",
        )
    }

    /// Checks that `apps`, the apps node's name, isn't the one `[tailscale]`
    /// gives the dashboard node.
    ///
    /// # Errors
    /// [`ConfigError::Invalid`] when the two names match, ignoring ASCII case.
    pub fn check_apps_hostname(&self, apps: &AppsHostname) -> Result<(), ConfigError> {
        ConfigError::require(
            self.tailscale.enabled != Some(true) || !apps.matches(&self.tailscale.hostname),
            format!(
                "tailscale.hostname and the apps node's name can't both be {apps}: change tailscale.hostname, or pin another name for the apps node as settings.ingress.apps_hostname or ingress.private.hostname"
            ),
        )
    }

    /// Effective website origin. The dashboard hostname fills an unset value
    /// at load, and otherwise a tailnet node does when it joins, before
    /// authentication starts. With neither, it is
    /// [`ServerConfig::localhost_url`].
    #[must_use]
    pub fn public_url(&self) -> std::borrow::Cow<'_, str> {
        self.auth.public_url.as_deref().map_or_else(
            || self.server.localhost_url().into(),
            std::borrow::Cow::Borrowed,
        )
    }

    /// [`Self::public_url`] as browsers write it, once something serves it.
    ///
    /// # Errors
    /// Returns an invalid `auth.public_url`, or `server.listen_mode = "off"`
    /// when the website is at [`ServerConfig::localhost_url`].
    pub fn served_origin(&self) -> Result<String, ConfigError> {
        ConfigError::require(
            self.auth.public_url.is_some() || self.server.listener_port().is_some(),
            "server.listen_mode is off, so nothing serves localhost",
        )?;
        AuthConfig::canonical_origin(&self.public_url())
            .map_err(|error| ConfigError::Invalid(error.to_string()))
    }

    /// Checks that `ingress.mcp_hostname`, when set, differs from
    /// `auth.public_url`'s host, `ingress.webhook_hostname` and
    /// `ingress.private.dashboard_hostname`. Runs on loading, and again on a
    /// stored MCP hostname before it applies.
    ///
    /// # Errors
    /// Names the hostname it collides with.
    pub fn check_mcp_hostname(&self) -> Result<(), ConfigError> {
        let Some(mcp) = &self.ingress.mcp_hostname else {
            return Ok(());
        };
        ConfigError::require(
            self.website_host().as_ref() != Some(mcp),
            "ingress.mcp_hostname must differ from auth.public_url's host",
        )?;
        ConfigError::require(
            self.ingress.webhook_hostname.as_ref() != Some(mcp),
            "ingress.mcp_hostname must differ from ingress.webhook_hostname",
        )?;
        ConfigError::require(
            self.ingress.private.dashboard_hostname.as_ref() != Some(mcp),
            "ingress.private.dashboard_hostname must differ from ingress.mcp_hostname",
        )
    }

    /// Checks that `ingress.webhook_hostname`, when set, differs from
    /// `auth.public_url`'s host, `ingress.mcp_hostname` and
    /// `ingress.private.dashboard_hostname`. Runs on a stored webhook
    /// hostname before it is saved and before it applies.
    ///
    /// # Errors
    /// Names the hostname it collides with.
    pub fn check_webhook_hostname(&self) -> Result<(), ConfigError> {
        let Some(webhooks) = &self.ingress.webhook_hostname else {
            return Ok(());
        };
        ConfigError::require(
            self.website_host().as_ref() != Some(webhooks),
            "ingress.webhook_hostname must differ from auth.public_url's host",
        )?;
        ConfigError::require(
            self.ingress.private.dashboard_hostname.as_ref() != Some(webhooks),
            "ingress.private.dashboard_hostname must differ from ingress.webhook_hostname",
        )?;
        self.check_mcp_hostname()
    }

    /// The canonical host of `auth.public_url`, when set.
    fn website_host(&self) -> Option<piqueld_core::manifest::Hostname> {
        (self.auth.public_url.as_deref())
            .and_then(|url| url::Url::parse(url).ok())
            .and_then(|url| {
                url.host_str()
                    .and_then(|host| piqueld_core::manifest::Hostname::parse_canonical(host).ok())
            })
    }
}

/// The website's origin.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AuthConfig {
    /// The website's canonical origin, such as `https://piqueld.example.com`.
    /// Passkeys only work on this origin, and API mutations and WebSocket
    /// upgrades that send an `Origin` header must match it. It must be HTTPS,
    /// except `http://localhost` or a subdomain of it, such as
    /// `http://dev.localhost`, for development. When unset, it is
    /// `https://` followed by `ingress.private.dashboard_hostname` if that is
    /// set, otherwise the tailnet node's HTTPS URL if `tailscale.enabled` is
    /// `true`, otherwise the address chosen during onboarding, otherwise
    /// `http://localhost:` followed by `server.port`.
    pub public_url: Option<String>,
}

impl AuthConfig {
    /// Validates the canonical origin used for `WebAuthn`, links, and CSRF checks.
    ///
    /// The URL must be a bare origin with a DNS hostname: no credentials, path,
    /// query, or fragment.
    ///
    /// ```text
    /// https://piqueld.example.com   accepted
    /// http://localhost:8080         accepted (development)
    /// http://dev.localhost:8080     accepted (development)
    /// https://10.0.0.1              rejected (no DNS hostname)
    /// https://example.com/piqueld   rejected (path)
    /// ```
    /// # Errors
    /// Requires HTTPS, except for HTTP development on `localhost` or its
    /// subdomains, which browsers resolve to loopback and treat as secure.
    #[cfg_attr(
        dylint_lib = "standard_lints",
        expect(
            map_err_ignore,
            reason = "the error is a fixed message that already names the setting"
        )
    )]
    pub fn validate_origin(value: &str) -> Result<url::Url, InvalidOrigin> {
        let url = url::Url::parse(value).map_err(|_| InvalidOrigin("invalid public_url"))?;
        if url.domain().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
            || !(url.scheme() == "https"
                || (url.scheme() == "http"
                    && url.domain().is_some_and(piqueld_core::auth::is_localhost)))
        {
            return Err(InvalidOrigin(
                "public_url must be an HTTPS origin (or http://localhost or a subdomain of it for development)",
            ));
        }
        Ok(url)
    }

    /// The origin `value` names as browsers write it, without a trailing
    /// slash or the scheme's default port.
    ///
    /// # Errors
    /// As [`Self::validate_origin`].
    pub fn canonical_origin(value: &str) -> Result<String, InvalidOrigin> {
        Ok(Self::validate_origin(value)?.origin().ascii_serialization())
    }
}

/// Why a `public_url` can't be the website's origin.
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("{0}")]
pub struct InvalidOrigin(pub &'static str);

/// The daemon's own tailnet node, which serves the website (dashboard and
/// API) over HTTPS with a tailnet certificate. The tailnet needs `MagicDNS`
/// and HTTPS certificates enabled.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TailscaleConfig {
    /// Join the tailnet as a node and serve the website on its `https_port`.
    /// piqueld starts its own `tailscaled` and runs the `tailscale` CLI to
    /// log the node in and change its Serve configuration, so both must be
    /// on `PATH`. `false` turns the node off: none connects, and one saved in
    /// Settings or with `piquelctl tailnet connect` stays saved but stopped.
    /// Omit it to manage the node there. With `false`, piqueld refuses to
    /// start while nothing but the node serves the dashboard.
    pub enabled: Option<bool>,
    /// The node's name, a single DNS label, which becomes
    /// `<hostname>.<tailnet>.ts.net`.
    pub hostname: String,
    /// The key is used only for the first login. Later starts reuse the
    /// node's state, but the file must exist until you remove this setting.
    /// Without a key, run `piqueld tailnet-login-url` on the host while
    /// startup waits. If the daemon uses `--config`, pass the same file
    /// before `tailnet-login-url`.
    pub auth_key_file: Option<CredentialFile>,
    /// The node port serving the website over HTTPS.
    #[schema(value_type = u16, minimum = 1, maximum = 65_535)]
    pub https_port: NonZeroU16,
}

impl Default for TailscaleConfig {
    fn default() -> Self {
        Self {
            enabled: None,
            hostname: "piqueld".into(),
            auth_key_file: None,
            https_port: const { NonZeroU16::new(443).expect("443 is not zero") },
        }
    }
}

impl TailscaleConfig {
    /// Whether the configuration file turns the node off, rather than
    /// leaving it to Settings.
    #[must_use]
    pub fn is_off(&self) -> bool {
        self.enabled == Some(false)
    }

    /// Checks the node name.
    fn validate(&self) -> Result<(), ConfigError> {
        dns_label("tailscale.hostname", &self.hostname)
    }
}

/// Requires a tailnet node name: a single DNS label.
fn dns_label(name: &str, value: &str) -> Result<(), ConfigError> {
    ConfigError::require(
        is_label(value, DNS_LABEL),
        format!("{name} must be a single DNS label"),
    )
}

/// The managed Caddy gateway that serves applications' routes.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct IngressConfig {
    /// Former form of `[settings.ingress] public`, which pins public traffic
    /// on or off. `false` also pins private traffic off unless
    /// `[settings.ingress] private` sets it. Omit to manage it in Settings.
    #[serde(default)]
    pub enabled: Option<bool>,
    /// This server's public IPv4 and IPv6 addresses, such as
    /// `["203.0.113.10", "2001:db8::10"]`. Public routes in zones whose DNS
    /// provider sets `manage_records` get A and AAAA records to them; without
    /// any, those records stay manual. Unused with `tunnel`. Setting it, even
    /// to `[]`, pins it; when omitted, the addresses saved in Settings, with
    /// `piquelctl dns addresses set` or through the API apply.
    #[serde(default)]
    #[schema(value_type = Option<Vec<String>>)]
    pub public_addresses: Option<Vec<std::net::IpAddr>>,
    /// The ACME account DNS-01 certificates are ordered with.
    #[serde(default)]
    pub acme: AcmeConfig,
    /// The apps tailnet node, which serves private routes.
    #[serde(default)]
    pub private: PrivateIngressConfig,
    /// The Cloudflare Tunnel that replaces ports 80 and 443 for public routes.
    #[serde(default)]
    pub tunnel: TunnelConfig,
    /// A public hostname that serves GitHub push webhooks, and nothing else,
    /// for applications whose repository syncs with `webhook`, while public
    /// traffic, `ingress.public`, is on, or through a reverse proxy of your
    /// own. No application may route it or its subdomains. When unset, the
    /// hostname stored with `piquelctl addresses set-webhook`, in Settings or
    /// through the API applies.
    #[serde(default)]
    pub webhook_hostname: Option<piqueld_core::manifest::Hostname>,
    /// A public hostname, such as `mcp.example.com`, that serves the MCP
    /// endpoint and its OAuth discovery and sign-in endpoints, and nothing
    /// else, so that MCP clients on the internet, such as claude.ai, can
    /// reach it, while public traffic, `ingress.public`, is on. No application may route it
    /// or its subdomains. Must differ from `ingress.webhook_hostname`,
    /// `ingress.private.dashboard_hostname` and `auth.public_url`'s host.
    /// When unset, the hostname stored during onboarding, with `piquelctl
    /// addresses set-mcp` or through the API applies.
    #[serde(default)]
    pub mcp_hostname: Option<piqueld_core::manifest::Hostname>,
}

impl IngressConfig {
    /// Checks the ACME account, that the dashboard hostname has private
    /// ingress to serve it, and that the webhook and dashboard hostnames
    /// differ.
    fn validate(&self, settings: &ConfiguredSettings) -> Result<(), ConfigError> {
        self.acme.validate()?;
        self.check_dashboard(settings.enabled("ingress.private"))
    }

    /// Checks the dashboard hostname against the effective private traffic
    /// switch and the webhook hostname.
    ///
    /// # Errors
    /// Returns the conflicting setting when the private listener cannot serve this hostname.
    pub fn check_dashboard(&self, private: bool) -> Result<(), ConfigError> {
        if let Some(dashboard) = &self.private.dashboard_hostname {
            ConfigError::require(
                private,
                "ingress.private.dashboard_hostname requires private traffic, ingress.private",
            )?;
            ConfigError::require(
                self.webhook_hostname.as_ref() != Some(dashboard),
                "ingress.private.dashboard_hostname must differ from ingress.webhook_hostname",
            )?;
        }
        Ok(())
    }
}

/// The `[ingress.private]` settings, with the auth key read. Its schema, and
/// its documentation, are those of its TOML form, `RawPrivateIngressConfig`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(try_from = "RawPrivateIngressConfig")]
pub struct PrivateIngressConfig {
    /// Pins private traffic on or off.
    pub enabled: Option<bool>,
    /// Pins the node's name, the daemon setting `ingress.apps_hostname`.
    pub hostname: Option<AppsHostname>,
    /// Auth key for the first login, read from `auth_key_file`.
    pub auth_key: Option<Credential>,
    /// Private hostname serving the website to the tailnet. The private
    /// listener forwards it to a socket in the gateway's control mount,
    /// which the daemon serves.
    pub dashboard_hostname: Option<piqueld_core::manifest::Hostname>,
    /// Tailscale API credentials for creating and deleting Tailscale Services
    /// automatically for `ts.net` routes.
    pub services: TailnetServicesConfig,
}

/// The apps tailnet node: a second tailnet node, a Tailscale container
/// beside the gateway, that carries private routes' traffic to the
/// gateway's private listener. It is separate from the daemon's own node
/// (`[tailscale]`), so it can have its own ACLs and tags.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct RawPrivateIngressConfig {
    /// Former form of `[settings.ingress] private`, which pins private
    /// traffic on or off. Omit to manage it in Settings.
    #[serde(default)]
    enabled: Option<bool>,
    /// Pins the apps node's name, a single DNS label, which becomes
    /// `<hostname>.<tailnet>.ts.net`: the daemon setting
    /// `ingress.apps_hostname`. It must differ from the dashboard node's
    /// name, even with private traffic off. Omit to manage it in Settings,
    /// where it starts as `piqueld-apps`. Setting
    /// `[settings.ingress] apps_hostname` too is refused.
    #[serde(default)]
    hostname: Option<AppsHostname>,
    /// Auth key used only for the apps node's first login. Leave unset
    /// for automatic tagged login or use the login link in Settings.
    /// While configured the file must remain readable at startup.
    #[serde(default)]
    auth_key_file: Option<CredentialFile>,
    /// A private hostname, such as `piqueld.example.com`, on which the
    /// gateway serves the website (dashboard and API) to the tailnet, with a
    /// DNS-01 certificate. An unset `auth.public_url` becomes its HTTPS
    /// origin. No application may route it or its subdomains. Requires
    /// private traffic, `ingress.private`, and must differ from
    /// `ingress.webhook_hostname` and `ingress.mcp_hostname`. When the file
    /// leaves the dashboard origin unset, a custom domain saved during
    /// onboarding also sets this hostname.
    #[serde(default)]
    dashboard_hostname: Option<piqueld_core::manifest::Hostname>,
    /// Automatic creation and deletion of Tailscale Services for private
    /// routes on `<service>.<tailnet>.ts.net` hostnames, through the
    /// Tailscale API. Leave unset to define Services manually in the
    /// Tailscale admin console.
    #[serde(default)]
    services: TailnetServicesConfig,
}

impl TryFrom<RawPrivateIngressConfig> for PrivateIngressConfig {
    type Error = String;
    fn try_from(raw: RawPrivateIngressConfig) -> Result<Self, Self::Error> {
        Ok(Self {
            enabled: raw.enabled,
            hostname: raw.hostname,
            auth_key: raw
                .auth_key_file
                .map(|file| Credential::read("auth_key", file))
                .transpose()
                .map_err(|error| error.chain())?,
            dashboard_hostname: raw.dashboard_hostname,
            services: raw.services,
        })
    }
}

schema_from_raw!(PrivateIngressConfig => RawPrivateIngressConfig);

/// The `[ingress.private.services]` settings, with the OAuth secret read.
/// Its schema, and its documentation, are those of its TOML form,
/// `RawTailnetServicesConfig`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(try_from = "RawTailnetServicesConfig")]
pub struct TailnetServicesConfig {
    /// Tailscale API credentials when automatic Service management is
    /// configured; `None` when Services are defined manually.
    pub api: Option<TailscaleApiConfig>,
}

/// Tailscale OAuth client credentials and optional tag for managing
/// Tailscale Services through `api.tailscale.com`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TailscaleApiConfig {
    /// Public OAuth client ID from the Tailscale admin console.
    pub oauth_client_id: String,
    /// OAuth client secret, read from `oauth_client_secret_file`.
    pub oauth_client_secret: Credential,
    /// Optional ACL tag attached to every Service piqueld creates and used
    /// when minting a single-use auth key for the apps node.
    pub tag: Option<tailscale::TailnetTag>,
}

/// Automatic Tailscale Service management through the Tailscale API.
/// Set `oauth_client_id` and `oauth_client_secret_file` together, or neither.
/// The OAuth client needs `Services: Write` (`services`) and write access
/// to Devices Core (`devices:core`) for host approval. Also grant
/// `Auth Keys: Write` (`auth_keys`) when minting the apps node's login key.
/// Setting this section pins the integration and prevents changing it through
/// the dashboard or `piquelctl tailnet services`.
#[derive(Default, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
struct RawTailnetServicesConfig {
    /// OAuth client ID from **Settings -> OAuth clients** in the Tailscale
    /// admin console. Requires `oauth_client_secret_file`.
    oauth_client_id: Option<String>,
    /// File holding the OAuth client secret (`tskey-client-…`). Requires
    /// `oauth_client_id`.
    oauth_client_secret_file: Option<CredentialFile>,
    /// Tailscale ACL tag attached to every Service piqueld creates and to
    /// single-use auth keys minted for the apps node, such as `tag:piqueld`.
    /// The OAuth client must own this tag.
    tag: Option<tailscale::TailnetTag>,
}

impl TryFrom<RawTailnetServicesConfig> for TailnetServicesConfig {
    type Error = String;
    fn try_from(raw: RawTailnetServicesConfig) -> Result<Self, Self::Error> {
        let api = match (raw.oauth_client_id, raw.oauth_client_secret_file, raw.tag) {
            (None, None, None) => None,
            (Some(id), Some(secret_file), tag) => {
                if id.is_empty() || id.chars().any(char::is_whitespace) {
                    return Err(
                        "ingress.private.services.oauth_client_id must be non-empty and contain no whitespace"
                            .into(),
                    );
                }
                let oauth_client_secret = Credential::read("oauth_client_secret", secret_file)
                    .map_err(|error| error.chain())?;
                Some(TailscaleApiConfig {
                    oauth_client_id: id,
                    oauth_client_secret,
                    tag,
                })
            }
            (Some(_), None, _) => {
                return Err(
                    "ingress.private.services.oauth_client_id requires oauth_client_secret_file"
                        .into(),
                );
            }
            (None, Some(_), _) => {
                return Err(
                    "ingress.private.services.oauth_client_secret_file requires oauth_client_id"
                        .into(),
                );
            }
            (None, None, Some(_)) => {
                return Err(
                    "ingress.private.services.tag requires oauth_client_id and oauth_client_secret_file"
                        .into(),
                );
            }
        };
        Ok(Self { api })
    }
}

schema_from_raw!(TailnetServicesConfig => RawTailnetServicesConfig);

/// The certificate authority (CA) piqueld orders DNS-01 certificates from,
/// for hostnames a public CA cannot reach over HTTP, such as those of
/// private routes. The gateway obtains other certificates itself. Each field
/// set here pins it; an omitted one takes the value saved in Settings, with
/// `piquelctl dns acme set` or through the API, or its default.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct AcmeConfig {
    /// The ACME directory URL of the CA, which must be HTTPS. The default is
    /// Let's Encrypt's production CA.
    pub directory: Option<String>,
    /// An email address the CA may send expiry and policy notices to; `""`
    /// pins none. piqueld gives it to the CA each time it opens its account:
    /// at the first order after it starts, and when the settings change.
    pub email: Option<String>,
}

impl AcmeConfig {
    /// The fields this file pins, as settings.
    #[must_use]
    pub fn pinned(&self) -> piqueld_core::api::AcmeSettings {
        piqueld_core::api::AcmeSettings {
            directory: self.directory.clone(),
            email: self.email.clone(),
        }
    }

    /// Requires an HTTPS directory URL and an email address without whitespace.
    fn validate(&self) -> Result<(), ConfigError> {
        self.pinned()
            .check()
            .map_err(|error| ConfigError::Invalid(format!("ingress.acme: {error}")))
    }
}

/// DNS provider accounts. piqueld uses them to obtain DNS-01 certificates
/// and, where `manage_records` is set, to maintain routes' DNS records. It
/// discovers each account's zones through the provider's API at startup and
/// hourly; a hostname belongs to the provider with the longest matching
/// zone.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DnsConfig {
    /// DNS provider accounts, one `[[dns.providers]]` table each, selected by
    /// `kind`. These accounts are read-only in the dashboard and piquelctl.
    /// You can add other accounts alongside them.
    #[serde(default)]
    #[schema(default = json!([]))]
    pub providers: Vec<dns::provider::DnsProviderConfig>,
}

impl DnsConfig {
    /// Refuses two providers of the same name.
    fn validate(&self) -> Result<(), ConfigError> {
        let mut names = BTreeSet::new();
        for name in self
            .providers
            .iter()
            .filter_map(|provider| provider.name.as_ref())
        {
            ConfigError::require(
                names.insert(name),
                format!("dns.providers: {name} is declared twice"),
            )?;
        }
        Ok(())
    }
}

/// The Git checkouts deployments read manifests from and build sources in,
/// under `<data_dir>/checkouts`.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct CheckoutsConfig {
    /// Pins the daemon setting `checkouts.max_bytes`, the most bytes all
    /// checkouts may take at once, as `[settings.checkouts]` would. The
    /// daemon refuses a configuration that sets both. Omit it to change it
    /// from the dashboard or with `piquelctl settings`.
    #[schema(value_type = Option<u64>, minimum = 1)]
    pub max_bytes: Option<std::num::NonZeroU64>,
    /// Deploy keys pinned by SSH repository URL.
    #[schema(default = json!([]))]
    pub ssh_repositories: Vec<SshRepositoryConfig>,
    /// Trusted server keys shared by repositories on the same host and port.
    #[schema(default = json!([]))]
    pub ssh_hosts: Vec<SshHostConfig>,
}

/// Rejects relative paths, naming the offending setting in the error.
fn absolute_path(name: &str, path: &Path) -> Result<(), ConfigError> {
    ConfigError::require(
        path.is_absolute(),
        format!("{name} must be an absolute path"),
    )
}

/// Requires an absolute path that ends in a file name (not `/` or `..`).
fn absolute_file(name: &str, path: &Path) -> Result<(), ConfigError> {
    absolute_path(name, path)?;
    ConfigError::require(
        path.file_name().is_some(),
        format!("{name} must name a file"),
    )
}

/// Where the daemon keeps its state and serves its API. The Unix socket
/// `<runtime_dir>/piqueld.sock` always serves the API; `listen_mode` adds
/// TCP listeners, which also serve the dashboard.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// The absolute path of the private directory holding the database,
    /// `secrets.key` and the rest of the daemon's state. Missing directories
    /// are created with mode `0700`. It can't contain `:` or `,`, which
    /// Docker would read as separators when piqueld mounts it into the
    /// ingress containers.
    #[schema(value_type = String)]
    pub data_dir: PathBuf,
    /// The absolute path of the directory holding the Unix API socket,
    /// `piqueld.sock`. It must already exist, owned by the daemon's user and
    /// with full access for it. Its group may read or traverse it, as with
    /// mode `0750`, `0740` or `0710`, only when it is the daemon's effective
    /// group; otherwise use `0700`. Group write and any access by others are
    /// refused. Every directory above it must be owned by root or the
    /// daemon's user and writable only by its owner, unless sticky, like
    /// `/tmp`. It must differ from `data_dir`.
    #[schema(value_type = String)]
    pub runtime_dir: PathBuf,
    /// The TCP addresses that serve the API and dashboard over plain HTTP,
    /// besides the Unix socket. Every request must still authenticate.
    ///
    /// - `off`: no plain HTTP listener. The Unix socket stays available.
    /// - `localhost`: IPv4 and IPv6 loopback, `127.0.0.1` and `::1`.
    ///
    /// For remote HTTPS access, connect a tailnet node in Settings or
    /// configure `[tailscale]`.
    pub listen_mode: ListenMode,
    /// DNS hostnames, such as `dashboard.example.com`, that TCP requests
    /// may use besides `localhost` and IP addresses. Write exact hostnames,
    /// without schemes, ports or wildcards, and only names trusted
    /// operators control.
    pub allowed_hosts: Vec<String>,
    /// The loopback HTTP port when `listen_mode` is `localhost`.
    #[schema(minimum = 1, maximum = 65_535)]
    pub port: u16,
}

/// Where the API and dashboard listen over plain HTTP.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ListenMode {
    /// No plain HTTP listeners.
    #[default]
    Off,
    /// IPv4 and IPv6 loopback.
    Localhost,
}

impl std::fmt::Display for ListenMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Off => "off",
            Self::Localhost => "localhost",
        })
    }
}

impl ServerConfig {
    /// The loopback HTTP listener's origin, `http://localhost:<port>`, the
    /// website's origin when nothing else sets one. Nothing serves it while
    /// `listen_mode` is `off`.
    #[must_use]
    pub fn localhost_url(&self) -> String {
        format!("http://localhost:{}", self.port)
    }

    /// The loopback HTTP listener's port, or `None` while `listen_mode` is
    /// `off`.
    #[must_use]
    pub const fn listener_port(&self) -> Option<u16> {
        match self.listen_mode {
            ListenMode::Off => None,
            ListenMode::Localhost => Some(self.port),
        }
    }

    /// Unix API socket path inside the runtime directory.
    #[must_use]
    pub fn socket_path(&self) -> PathBuf {
        self.runtime_dir.join(runtime_dir::SOCKET_NAME)
    }

    /// Embedded database path inside the data directory.
    #[must_use]
    pub fn database_path(&self) -> PathBuf {
        self.data_dir.join("piqueld.db")
    }

    /// Private tailnet node state inside the data directory, so the node
    /// identity (and the passkeys bound to its name) follows the data.
    #[must_use]
    pub fn tailscale_dir(&self) -> PathBuf {
        self.data_dir.join("tailscale")
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            data_dir: PathBuf::from("/var/lib/piqueld"),
            runtime_dir: PathBuf::from("/run/piqueld"),
            listen_mode: ListenMode::default(),
            port: 7845,
            allowed_hosts: Vec::new(),
        }
    }
}

/// The Docker Engine piqueld deploys to. The daemon
/// serves its API while Docker is down, and starts deploying once Docker
/// answers as the only manager of its Swarm.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct DockerConfig {
    /// The absolute path of the Docker Engine's Unix socket.
    #[schema(value_type = String)]
    pub socket: PathBuf,
    /// Initialize a Docker Engine that is not part of a Swarm as a Swarm
    /// manager, on `swarm_address`.
    pub auto_initialize_swarm: bool,
    /// The IP address this host's Swarm listens on and advertises to the
    /// other machines, such as the host's tailnet address. Without it, the
    /// Swarm is initialized on 127.0.0.1, which no other machine can join.
    /// Swarm can't move an existing manager to another address:
    /// `piqueld swarm recreate` re-creates the Swarm on this one.
    #[schema(value_type = Option<String>)]
    pub swarm_address: Option<std::net::IpAddr>,
}

impl Default for DockerConfig {
    fn default() -> Self {
        Self {
            socket: PathBuf::from("/var/run/docker.sock"),
            auto_initialize_swarm: true,
            swarm_address: None,
        }
    }
}

impl DockerConfig {
    /// Refuses a `swarm_address` no other machine reaches.
    fn validate(&self) -> Result<(), ConfigError> {
        ConfigError::require(
            !self
                .swarm_address
                .is_some_and(|address| address.is_loopback() || address.is_unspecified()),
            "docker.swarm_address must be an address other machines reach, not a loopback or unspecified one".to_owned(),
        )
    }
}

/// Where piqueld reads its release channels' feeds. The daemon settings
/// `updates.check` and `updates.channel` choose whether it checks, and which.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct UpdatesConfig {
    /// The HTTP(S) URL of the directory holding the channels' feeds,
    /// `stable.json` and `nightly.json`, such as a mirror's, without a user
    /// name or password, which the settings would show.
    pub feed_url: String,
}

impl Default for UpdatesConfig {
    fn default() -> Self {
        Self {
            feed_url: piqueld_core::version::FEEDS_URL.to_owned(),
        }
    }
}

/// Configuration loading or validation failure.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// Reading the source file failed.
    #[error("could not read configuration")]
    Read(#[source] std::io::Error),
    /// The TOML document was syntactically malformed, had the wrong shape,
    /// contained unknown keys, or named an unreadable credential file. Never
    /// carries configuration source text.
    #[error("configuration could not be parsed")]
    Parse(#[source] TomlDiagnostic),
    /// A parsed setting violated a semantic invariant.
    #[error("configuration is invalid: {0}")]
    Invalid(String),
}

impl ConfigError {
    /// A configuration check: fails with [`Self::Invalid`] and `message`
    /// unless `valid`.
    fn require(valid: bool, message: impl Into<String>) -> Result<(), Self> {
        if valid {
            Ok(())
        } else {
            Err(Self::Invalid(message.into()))
        }
    }
}

#[cfg(test)]
mod tests;
