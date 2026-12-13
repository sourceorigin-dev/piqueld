//! First-run onboarding service logic: inspecting onboarding state and
//! choosing the dashboard's and the MCP endpoint's addresses (saving them and
//! restarting when they change).
use super::{ApplicationError, ApplicationService, Author};
use crate::auth::{Auth, AuthError};
use piqueld_core::api::{
    Addresses, BackendState, SettingSource, SetupAddress, SetupAddressResult, SetupStatus,
};
use piqueld_core::manifest::Hostname;

impl ApplicationService {
    /// Whether the first account exists, latched in memory once `true` so
    /// steady-state `/health` and dashboard asset requests touch no database.
    ///
    /// # Errors
    /// Returns storage errors while setup is still open.
    pub async fn auth_initialized(&self) -> Result<bool, piqueld_store::StoreError> {
        if self
            .auth_initialized
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(true);
        }
        let initialized = self.store.auth_initialized().await?;
        if initialized {
            self.auth_initialized
                .store(true, std::sync::atomic::Ordering::Release);
        }
        Ok(initialized)
    }

    /// Current onboarding state: the addresses and where each comes from,
    /// unredacted tailnet status, and stored DNS providers.
    ///
    /// # Errors
    /// Returns storage errors when listing stored DNS providers fails.
    pub async fn setup_status(&self, auth: &Auth) -> Result<SetupStatus, ApplicationError> {
        Ok(SetupStatus {
            addresses: self.addresses(auth),
            tailnet: self.tailnet_status(),
            dns_providers: self.dns_providers().await?,
        })
    }

    /// The addresses piqueld serves itself at, and where each comes from.
    #[must_use]
    pub fn addresses(&self, auth: &Auth) -> Addresses {
        Addresses {
            public_url: auth.origin().to_owned(),
            public_url_source: self.address_sources.public_url,
            mcp_hostname: self.mcp_hostname.clone(),
            mcp_hostname_source: self.address_sources.mcp_hostname,
        }
    }

    /// Applies the chosen onboarding `address` and `mcp_hostname`. When
    /// either differs from what piqueld serves, stores them, rotates the
    /// setup secret and `setup-link`, clears setup sessions, and requests a
    /// graceful restart.
    ///
    /// # Errors
    /// Returns setup-completed, restarting, pinned, hostname-conflict or
    /// address-not-ready conflicts, or storage and setup-link I/O errors.
    pub async fn apply_setup_address(
        &self,
        author: impl Into<Author<'_>>,
        auth: &Auth,
        address: SetupAddress,
        mcp_hostname: Option<Hostname>,
    ) -> Result<SetupAddressResult, ApplicationError> {
        let _applying = self.setup_address_applying.lock().await;
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        if self.store.auth_initialized().await? {
            return Err(AuthError::SetupCompleted.into());
        }
        let current = self.addresses(auth);
        let mut stored = self.store.addresses().await?;
        if address != SetupAddress::Current {
            if current.public_url_pinned() {
                return Err(ApplicationError::IntegrationPinned("auth.public_url"));
            }
            stored.public_url = self.chosen_public_url(address)?;
        }
        if mcp_hostname != current.mcp_hostname {
            if current.mcp_hostname_pinned() {
                return Err(ApplicationError::IntegrationPinned("ingress.mcp_hostname"));
            }
            stored.mcp_hostname = mcp_hostname.clone();
        }
        let url = match (current.public_url_source, &stored.public_url) {
            (SettingSource::Configured, _) => current.public_url.clone(),
            (_, Some(url)) => url.clone(),
            (_, None) => piqueld_core::DEFAULT_PUBLIC_URL.to_owned(),
        };
        if url == current.public_url && mcp_hostname == current.mcp_hostname {
            return Ok(SetupAddressResult {
                url,
                restart: false,
                onboarding_url: None,
            });
        }
        self.check_mcp_hostname(&url, mcp_hostname)?;
        self.switch_addresses(author.into(), auth, &stored, url)
            .await
    }

    /// The stored dashboard address `address` chooses: the running tailnet
    /// node's HTTPS origin, or none for localhost.
    fn chosen_public_url(&self, address: SetupAddress) -> Result<Option<String>, ApplicationError> {
        if address != SetupAddress::Tailnet {
            return Ok(None);
        }
        let tailnet = self.tailnet_status();
        let Some(url) = tailnet.url.filter(|_| {
            tailnet.enabled && tailnet.healthy && tailnet.state == BackendState::Running
        }) else {
            return Err(ApplicationError::SetupAddressNotReady(
                "the tailnet node must be running with HTTPS before using its address",
            ));
        };
        let origin = piqueld_config::AuthConfig::validate_origin(&url).map_err(AuthError::from)?;
        Ok(Some(origin.origin().ascii_serialization()))
    }

    /// Checks `mcp_hostname` against the installation's other hostnames, with
    /// the dashboard at `public_url`.
    fn check_mcp_hostname(
        &self,
        public_url: &str,
        mcp_hostname: Option<Hostname>,
    ) -> Result<(), ApplicationError> {
        let mut candidate = self.configuration()?.daemon.clone();
        candidate.auth.public_url = Some(public_url.to_owned());
        candidate.ingress.mcp_hostname = mcp_hostname;
        candidate
            .check_mcp_hostname()
            .map_err(ApplicationError::McpHostnameConflict)
    }

    /// Stages the rotated `setup-link` file for the dashboard at `url` before
    /// committing the stored `addresses`, rolling back the file if the
    /// database rejects the write, then clears setup sessions and requests a
    /// restart.
    async fn switch_addresses(
        &self,
        author: Author<'_>,
        auth: &Auth,
        addresses: &piqueld_store::Addresses,
        url: String,
    ) -> Result<SetupAddressResult, ApplicationError> {
        let (secret_hash, onboarding_url) = Auth::prepare_rotated_setup_link(&url)?;
        let staged = auth.stage_setup_link(onboarding_url.clone()).await?;
        let committed = self
            .store
            .set_addresses(author, addresses, Some(&secret_hash))
            .await;
        match committed {
            Ok(true) => {
                staged.commit().await;
                auth.clear_setup_sessions();
                self.request_restart();
                Ok(SetupAddressResult {
                    url,
                    restart: true,
                    onboarding_url: Some(onboarding_url),
                })
            }
            Ok(false) => {
                staged.rollback().await;
                Err(AuthError::SetupCompleted.into())
            }
            Err(error) => {
                staged.rollback().await;
                Err(error.into())
            }
        }
    }
}
