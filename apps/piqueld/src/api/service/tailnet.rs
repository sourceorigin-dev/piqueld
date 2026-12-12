//! piqueld's tailnet node, connected and disconnected through the API: the
//! name stored in the database, handed to the running supervisor.
use super::{ApplicationError, ApplicationService, Author};
use crate::tailnet::{ProgramError, TailnetControl};
use piqueld_core::api::TailnetStatus;
use piqueld_core::names::TailnetHostname;

impl ApplicationService {
    /// The node's latest status, and whether the configuration file pins it.
    #[must_use]
    pub fn tailnet_status(&self) -> TailnetStatus {
        self.tailnet.as_ref().map_or_default(TailnetControl::status)
    }

    /// Connects the node as `hostname`, or renames it, and starts it in the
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
        hostname: TailnetHostname,
    ) -> Result<TailnetStatus, ApplicationError> {
        if let Some(program) = self.connectable_tailnet()?.missing_program() {
            return Err(ApplicationError::TailscaleMissing(
                ProgramError::NotInstalled(program.to_string()),
            ));
        }
        self.store.put_tailnet_node(author, &hostname).await?;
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
        self.store.delete_tailnet_node(author).await?;
        self.apply_tailnet_node().await;
        Ok(self.tailnet_status())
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
            Ok(hostname) => control.connect(hostname),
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
}
