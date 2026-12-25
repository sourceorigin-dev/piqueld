//! The addresses piqueld serves itself at, and changing the stored MCP and
//! webhook hostnames, which applies when piqueld restarts.
use super::{ApplicationError, ApplicationService, Author};
use piqueld_config::{ConfigError, DaemonConfig};
use piqueld_core::api::{
    Addresses, AddressesChange, GithubAppFollowUp, PublicTraffic, SettingSource,
};
use piqueld_core::manifest::Hostname;

/// A public hostname piqueld serves itself at that can change once set up.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicHostname {
    /// The MCP endpoint's, `ingress.mcp_hostname`.
    Mcp,
    /// GitHub webhook deliveries', `ingress.webhook_hostname`.
    Webhooks,
}

impl PublicHostname {
    /// The configuration file's setting, which pins it.
    pub(super) const fn setting(self) -> &'static str {
        match self {
            Self::Mcp => "ingress.mcp_hostname",
            Self::Webhooks => "ingress.webhook_hostname",
        }
    }

    /// Its hostname and where that comes from, in `addresses`.
    pub(super) fn read(self, addresses: &Addresses) -> (&Option<Hostname>, SettingSource) {
        match self {
            Self::Mcp => (&addresses.mcp_hostname, addresses.mcp_hostname_source),
            Self::Webhooks => (
                &addresses.webhook_hostname,
                addresses.webhook_hostname_source,
            ),
        }
    }

    /// Sets it to `hostname` from `source` in `addresses`.
    fn write(self, addresses: &mut Addresses, hostname: Option<Hostname>, source: SettingSource) {
        let (field, field_source) = match self {
            Self::Mcp => (
                &mut addresses.mcp_hostname,
                &mut addresses.mcp_hostname_source,
            ),
            Self::Webhooks => (
                &mut addresses.webhook_hostname,
                &mut addresses.webhook_hostname_source,
            ),
        };
        *field = hostname;
        *field_source = source;
    }

    /// Its field in the stored addresses.
    pub(super) const fn stored(
        self,
        addresses: &mut piqueld_store::Addresses,
    ) -> &mut Option<Hostname> {
        match self {
            Self::Mcp => &mut addresses.mcp_hostname,
            Self::Webhooks => &mut addresses.webhook_hostname,
        }
    }

    /// Its field in the daemon's configuration.
    pub(super) const fn configured(self, config: &mut DaemonConfig) -> &mut Option<Hostname> {
        match self {
            Self::Mcp => &mut config.ingress.mcp_hostname,
            Self::Webhooks => &mut config.ingress.webhook_hostname,
        }
    }

    /// Checks it against the installation's other hostnames in `config`.
    ///
    /// # Errors
    /// Names the hostname it collides with.
    pub(super) fn check(self, config: &DaemonConfig) -> Result<(), ConfigError> {
        match self {
            Self::Mcp => config.check_mcp_hostname(),
            Self::Webhooks => config.check_webhook_hostname(),
        }
    }
}

/// Whether a hostname change is saved, or only checked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostnameChange {
    /// Saved, and applied by a restart.
    Save,
    /// Checked as saving it would be, writing nothing.
    Check,
}

impl ApplicationService {
    /// The addresses piqueld serves itself at, where each comes from, and
    /// how public traffic reaches piqueld now.
    #[must_use]
    pub fn addresses(&self) -> Addresses {
        Addresses {
            public_url: self.public_url.clone(),
            public_url_source: self.address_sources.public_url,
            mcp_hostname: self.mcp_hostname.clone(),
            mcp_hostname_source: self.address_sources.mcp_hostname,
            webhook_hostname: self.webhook_hostname.clone(),
            webhook_hostname_source: self.address_sources.webhook_hostname,
            public_traffic: self
                .ingress
                .as_ref()
                .map_or(PublicTraffic::Off, |ingress| ingress.public_traffic()),
            dashboard_move: None,
        }
    }

    /// [`Self::addresses`] with the pending dashboard move, if any.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn addresses_status(&self) -> Result<Addresses, ApplicationError> {
        Ok(Addresses {
            dashboard_move: self.pending_dashboard_move().await?,
            ..self.addresses()
        })
    }

    /// Stores `hostname` as the public MCP hostname, or removes it with
    /// `None`, as [`Self::change_hostname`] does.
    ///
    /// # Errors
    /// As [`Self::change_hostname`].
    pub async fn set_mcp_hostname(
        &self,
        author: impl Into<Author<'_>>,
        hostname: Option<Hostname>,
    ) -> Result<AddressesChange, ApplicationError> {
        self.change_hostname(author, PublicHostname::Mcp, hostname, HostnameChange::Save)
            .await
    }

    /// Stores `hostname` as `address`, or removes it with `None`, which the
    /// author needs `settings:manage` for, and requests a graceful restart to
    /// apply it; with [`HostnameChange::Check`], runs the same checks and writes
    /// nothing. Changes nothing when it is already the one piqueld serves and
    /// stores, or the configuration file sets. Says what a connected GitHub
    /// App needs once the webhook hostname changes.
    ///
    /// # Errors
    /// Returns restarting, pinned or hostname-conflict conflicts, for an
    /// installation hostname or an application route it overlaps, or the
    /// store's refusal.
    pub async fn change_hostname(
        &self,
        author: impl Into<Author<'_>>,
        address: PublicHostname,
        hostname: Option<Hostname>,
        change: HostnameChange,
    ) -> Result<AddressesChange, ApplicationError> {
        let author = author.into();
        let _applying = self.addresses_applying.lock().await;
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        let mut addresses = self.addresses_status().await?;
        let (current, source) = address.read(&addresses);
        let mut stored = self.store.addresses().await?;
        let unchanged =
            source == SettingSource::Configured || hostname == *address.stored(&mut stored);
        if hostname == *current && unchanged {
            return Ok(AddressesChange {
                addresses,
                restart: false,
                checked: change == HostnameChange::Check,
                github_app: GithubAppFollowUp::None,
            });
        }
        if source == SettingSource::Configured {
            return Err(ApplicationError::IntegrationPinned(address.setting()));
        }
        self.check_hostname(&addresses.public_url, address, hostname.clone())?;
        if let Some(moved) = &addresses.dashboard_move {
            self.check_hostname(&moved.from, address, hostname.clone())?;
        }
        let github_app = match address {
            PublicHostname::Mcp => GithubAppFollowUp::None,
            PublicHostname::Webhooks => match self.github().await?.app {
                Some(app) if self.github_app.is_pinned() && (app.webhook || hostname.is_some()) => {
                    GithubAppFollowUp::ConfiguredWebhook
                }
                Some(app) if app.webhook => GithubAppFollowUp::UpdateWebhookUrl,
                Some(_) if hostname.is_some() => GithubAppFollowUp::EnableWebhook,
                _ => GithubAppFollowUp::None,
            },
        };
        address.stored(&mut stored).clone_from(&hostname);
        match change {
            HostnameChange::Save => {
                self.store.set_addresses(author, &stored, None).await?;
            }
            HostnameChange::Check => self.store.check_addresses(author.actor, &stored).await?,
        }
        if change == HostnameChange::Save {
            self.request_restart();
        }
        let source = if hostname.is_some() {
            SettingSource::Changed
        } else {
            SettingSource::Default
        };
        address.write(&mut addresses, hostname, source);
        Ok(AddressesChange {
            addresses,
            restart: true,
            checked: change == HostnameChange::Check,
            github_app,
        })
    }

    /// Checks the dashboard at `origin` against the MCP and webhook
    /// hostnames.
    pub(super) fn check_dashboard_origin(&self, origin: &str) -> Result<(), ApplicationError> {
        let current = self.addresses();
        for address in [PublicHostname::Mcp, PublicHostname::Webhooks] {
            let (hostname, _) = address.read(&current);
            self.check_hostname(origin, address, hostname.clone())?;
        }
        Ok(())
    }

    /// Checks `hostname` as `address` against the installation's other
    /// hostnames, with the dashboard at `public_url`.
    fn check_hostname(
        &self,
        public_url: &str,
        address: PublicHostname,
        hostname: Option<Hostname>,
    ) -> Result<(), ApplicationError> {
        let mut candidate = self.configuration()?.daemon.clone();
        if public_url != self.public_url {
            candidate.ingress.private.dashboard_hostname = None;
        }
        candidate.auth.public_url = Some(public_url.to_owned());
        *address.configured(&mut candidate) = hostname;
        address
            .check(&candidate)
            .map_err(ApplicationError::HostnameConflict)
    }
}
