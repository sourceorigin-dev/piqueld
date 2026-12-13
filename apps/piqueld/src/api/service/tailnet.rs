//! piqueld's tailnet node, connected and disconnected through the API: the
//! connection stored in the database, handed to the running supervisor.
use super::{ApplicationError, ApplicationService, Author};
use crate::tailnet::{MissingProgram, TailnetControl};
use piqueld_config::{Credential, TailscaleApiConfig};
use piqueld_core::api::{
    SettingSource, TailnetNodeRequest, TailnetServicesIntegration, TailnetServicesRequest,
    TailnetStatus,
};
use piqueld_store::{StoreError, TailnetServicesError};

impl ApplicationService {
    /// The node's latest status, and whether the configuration file pins it.
    #[must_use]
    pub fn tailnet_status(&self) -> TailnetStatus {
        self.tailnet.as_ref().map_or_default(TailnetControl::status)
    }

    /// Connects the node using `connection`, or changes it, and starts it in the
    /// background. Its status then reports the login URL while it waits for
    /// one, and its address once it runs. Connecting again retries a node
    /// that failed. A caller that may be dropped, such as a request handler,
    /// runs it in its own task so a stored change is always applied.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// sets `[tailscale]`, [`ApplicationError::TailscaleMissing`] while a
    /// program the node runs isn't on the daemon's `PATH`, or the store's
    /// refusal.
    pub async fn connect_tailnet(
        &self,
        author: impl Into<Author<'_>>,
        connection: TailnetNodeRequest,
    ) -> Result<TailnetStatus, ApplicationError> {
        let shared = matches!(connection, TailnetNodeRequest::Shared { .. });
        if let Some(program) = self.connectable_tailnet()?.missing_program(shared) {
            return Err(ApplicationError::TailscaleMissing(MissingProgram(program)));
        }
        if let Some(config) = &self.configuration {
            connection.check_name(&config.apps_hostname)?;
        }
        let _applying = self.setup_address_applying.lock().await;
        self.check_tailnet_change(Some(&connection)).await?;
        self.store.put_tailnet_node(author, &connection).await?;
        self.apply_tailnet_node().await;
        Ok(self.tailnet_status())
    }

    /// Disconnects the node and stops it. Its login stays in the data
    /// directory, so connecting it again needs no new login. A caller that
    /// may be dropped runs it in its own task, as [`Self::connect_tailnet`]
    /// says.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// sets `[tailscale]`, or the store's refusal, or absence when it isn't
    /// connected.
    pub async fn disconnect_tailnet(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<TailnetStatus, ApplicationError> {
        let _ = self.connectable_tailnet()?;
        let _applying = self.setup_address_applying.lock().await;
        self.check_tailnet_change(None).await?;
        self.store.delete_tailnet_node(author).await?;
        self.apply_tailnet_node().await;
        Ok(self.tailnet_status())
    }

    /// Rejects removing or replacing the node serving the dashboard. Retrying
    /// its existing connection is safe even while the node is offline.
    async fn check_tailnet_change(
        &self,
        next: Option<&TailnetNodeRequest>,
    ) -> Result<(), ApplicationError> {
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        let stored = self.address_sources.public_url == SettingSource::Changed
            && self.store.addresses().await?.public_url.is_some();
        if (stored || self.tailnet_status().url.as_deref() == Some(self.public_url.as_str()))
            && (next.is_none() || self.store.tailnet_node().await?.as_ref() != next)
        {
            return Err(ApplicationError::DashboardInUse(
                "Move the dashboard to another address before changing or disconnecting its Tailscale node.",
            ));
        }
        Ok(())
    }

    /// Hands the stored node, if any, to the running supervisor, unless the
    /// configuration file pins it. When it can't be read, it logs why and
    /// leaves the node as it is.
    pub async fn apply_tailnet_node(&self) {
        let Ok(control) = self.connectable_tailnet() else {
            return;
        };
        let _applying = self.tailnet_applying.lock().await;
        match self.store.tailnet_node().await {
            Ok(connection) => control.connect(connection),
            Err(error) => log_error!(ERROR, error, "could not read the stored tailnet node"),
        }
    }

    /// The node the API connects, refused while the configuration file sets
    /// `[tailscale]`.
    fn connectable_tailnet(&self) -> Result<&TailnetControl, ApplicationError> {
        self.tailnet
            .as_ref()
            .filter(|control| !control.is_pinned())
            .ok_or(ApplicationError::IntegrationPinned(
                "the tailnet node's settings",
            ))
    }

    /// Reports the Tailscale Services API integration: whether it is
    /// configured, where it comes from, its client ID and tag, and its live
    /// health status.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn tailnet_services_integration(
        &self,
    ) -> Result<TailnetServicesIntegration, ApplicationError> {
        let stored = self.store.tailnet_services_api().await?;
        let status = self
            .ingress
            .as_ref()
            .and_then(|ingress| ingress.tailnet_services_status());
        let login_url = self
            .ingress
            .as_ref()
            .and_then(|ingress| ingress.apps_login_url());
        if let Some(pinned) = &self.tailnet_services_pinned {
            return Ok(TailnetServicesIntegration {
                login_url,
                configured: true,
                source: SettingSource::Configured,
                stored: stored.is_some(),
                oauth_client_id: Some(pinned.oauth_client_id.clone()),
                tag: pinned.tag.clone(),
                status,
            });
        }
        Ok(match stored {
            Some(meta) => TailnetServicesIntegration {
                login_url,
                configured: true,
                source: SettingSource::Changed,
                stored: true,
                oauth_client_id: Some(meta.oauth_client_id),
                tag: meta.tag,
                status,
            },
            None => TailnetServicesIntegration {
                login_url,
                ..Default::default()
            },
        })
    }

    /// Stores or updates the Tailscale Services OAuth credentials, checks
    /// them against Tailscale first, and applies them live without a restart.
    /// A caller that may be dropped runs this in its own task so a stored
    /// change is always applied.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// sets `[ingress.private.services]`,
    /// [`ApplicationError::TailnetServicesCheck`] when Tailscale refuses the
    /// credentials, or the store's refusal.
    pub async fn put_tailnet_services(
        &self,
        author: impl Into<Author<'_>>,
        request: TailnetServicesRequest,
    ) -> Result<TailnetServicesIntegration, ApplicationError> {
        if self.tailnet_services_pinned.is_some() {
            return Err(ApplicationError::IntegrationPinned(
                "Tailscale Services settings",
            ));
        }
        let client_id = request
            .client_id()
            .ok_or_else(|| StoreError::from(TailnetServicesError::CredentialEmpty))?;
        let secret = if let Some(secret) = &request.oauth_client_secret {
            let trimmed = secret.trim();
            if trimmed.is_empty() {
                return Err(StoreError::from(TailnetServicesError::CredentialEmpty).into());
            }
            Credential::from(trimmed)
        } else {
            let existing = self
                .store
                .tailnet_services_api_credentials()
                .await?
                .ok_or_else(|| StoreError::from(TailnetServicesError::SecretRequired))?;
            Credential::from(existing.oauth_client_secret.as_str())
        };
        if let Some(ingress) = &self.ingress {
            let candidate = TailscaleApiConfig {
                oauth_client_id: client_id.to_owned(),
                oauth_client_secret: secret,
                tag: request.tag.clone(),
            };
            ingress
                .check_tailnet_services(&candidate)
                .await
                .map_err(ApplicationError::TailnetServicesCheck)?;
        }
        self.store.put_tailnet_services_api(author, request).await?;
        self.apply_tailnet_services_inner(true).await;
        self.tailnet_services_integration().await
    }

    /// Removes the stored Tailscale Services OAuth credentials and applies
    /// the change live. Works while the configuration file pins
    /// `[ingress.private.services]`, to delete stored credentials left behind.
    ///
    /// # Errors
    /// Returns the store's refusal or absence.
    pub async fn delete_tailnet_services(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<TailnetServicesIntegration, ApplicationError> {
        self.store.delete_tailnet_services_api(author).await?;
        self.apply_tailnet_services_inner(false).await;
        self.tailnet_services_integration().await
    }

    /// Hands the stored Tailscale Services credentials to the running
    /// ingress, unless `[ingress.private.services]` pins them in the
    /// configuration file.
    pub(crate) async fn apply_tailnet_services(&self) {
        self.apply_tailnet_services_inner(false).await;
    }

    /// Reads stored Tailscale Services credentials under the apply lock and
    /// swaps them into the running ingress.
    async fn apply_tailnet_services_inner(&self, verified: bool) {
        let Some(ingress) = self
            .ingress
            .as_ref()
            .filter(|_| self.tailnet_services_pinned.is_none())
        else {
            return;
        };
        let _applying = self.tailnet_services_applying.lock().await;
        let stored = match self.store.tailnet_services_api_credentials().await {
            Ok(stored) => stored,
            Err(error) => {
                log_error!(
                    ERROR,
                    error,
                    "could not read the stored Tailscale Services credentials"
                );
                return;
            }
        };
        let config = stored.map(|stored| TailscaleApiConfig {
            oauth_client_id: stored.oauth_client_id,
            oauth_client_secret: Credential::from(stored.oauth_client_secret.as_str()),
            tag: stored.tag,
        });
        ingress.replace_tailnet_services(config, verified);
    }
}
