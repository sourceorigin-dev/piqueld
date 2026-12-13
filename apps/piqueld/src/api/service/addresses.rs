//! The addresses piqueld serves itself at, and changing the stored MCP
//! hostname, which applies when piqueld restarts.
use super::{ApplicationError, ApplicationService, Author};
use piqueld_core::api::{Addresses, AddressesChange, SettingSource};
use piqueld_core::manifest::Hostname;

impl ApplicationService {
    /// The addresses piqueld serves itself at, and where each comes from.
    #[must_use]
    pub fn addresses(&self) -> Addresses {
        Addresses {
            public_url: self.public_url.clone(),
            public_url_source: self.address_sources.public_url,
            mcp_hostname: self.mcp_hostname.clone(),
            mcp_hostname_source: self.address_sources.mcp_hostname,
        }
    }

    /// Stores `hostname` as the public MCP hostname, or removes it with
    /// `None`, which the author needs `settings:manage` for, and requests a
    /// graceful restart to apply it. Changes nothing when it is already the
    /// one piqueld serves.
    ///
    /// # Errors
    /// Returns restarting, pinned or hostname-conflict conflicts, or the
    /// store's refusal.
    pub async fn set_mcp_hostname(
        &self,
        author: impl Into<Author<'_>>,
        hostname: Option<Hostname>,
    ) -> Result<AddressesChange, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        let current = self.addresses();
        if hostname == current.mcp_hostname {
            return Ok(AddressesChange {
                addresses: current,
                restart: false,
            });
        }
        if current.mcp_hostname_pinned() {
            return Err(ApplicationError::IntegrationPinned("ingress.mcp_hostname"));
        }
        self.check_mcp_hostname(&current.public_url, hostname.clone())?;
        let mut stored = self.store.addresses().await?;
        stored.mcp_hostname.clone_from(&hostname);
        self.store.set_addresses(author, &stored, None).await?;
        self.request_restart();
        Ok(AddressesChange {
            addresses: Addresses {
                mcp_hostname_source: if hostname.is_some() {
                    SettingSource::Changed
                } else {
                    SettingSource::Default
                },
                mcp_hostname: hostname,
                ..current
            },
            restart: true,
        })
    }

    /// Checks `mcp_hostname` against the installation's other hostnames, with
    /// the dashboard at `public_url`.
    pub(super) fn check_mcp_hostname(
        &self,
        public_url: &str,
        mcp_hostname: Option<Hostname>,
    ) -> Result<(), ApplicationError> {
        let mut candidate = self.configuration()?.daemon.clone();
        if public_url != self.public_url {
            candidate.ingress.private.dashboard_hostname = None;
        }
        candidate.auth.public_url = Some(public_url.to_owned());
        candidate.ingress.mcp_hostname = mcp_hostname;
        candidate
            .check_mcp_hostname()
            .map_err(ApplicationError::HostnameConflict)
    }
}
