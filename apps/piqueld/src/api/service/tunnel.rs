//! Cloudflare Tunnel ownership, public transport selection and recovery.
use super::{ApplicationError, ApplicationService, Author};
use crate::ingress::{Ingress, NotRunning, Selected};
use piqueld_config::{
    TunnelConfig, TunnelCredentials,
    dns::provider::{Cloudflare, DnsProvider},
};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{
    DnsProviderName, PublicIngressStatus, PublicTraffic, SetupRouteSwitch, TunnelAccounts,
    TunnelChange, TunnelOwner, TunnelSource, TunnelState, TunnelStatus,
};
use piqueld_core::settings::INGRESS_PUBLIC;
use piqueld_store::{
    Store, StoreError,
    tunnel::{StoredTunnel, TunnelWrite},
};

/// Why a connector that key recovery removed can't be replaced yet.
const MISSING_AND_OFF: &str = "Key recovery removed the credentials, and the configuration file turns the tunnel off. Remove ingress.tunnel.enabled = false and restart piqueld before replacing the tunnel.";
/// Why the stored connector beneath a file pin isn't in use.
const OVERRIDDEN: &str = "Unused while the configuration file sets a tunnel.";

impl ApplicationService {
    /// Refuses using a tunnel while the configuration file turns it off.
    pub(super) const TUNNEL_OFF: ApplicationError = ApplicationError::IntegrationOff {
        integration: "the Cloudflare Tunnel",
        setting: "ingress.tunnel.enabled",
    };

    /// The configuration file's `[ingress.tunnel]`, which wins over a stored
    /// connector when it sets one or turns the tunnel off.
    pub(super) fn tunnel_config(&self) -> &TunnelConfig {
        static SAVED: TunnelConfig = TunnelConfig::Saved;
        self.configuration
            .as_ref()
            .map_or(&SAVED, |config| &config.daemon.ingress.tunnel)
    }

    /// Whether the configuration file turns the tunnel off.
    pub(super) fn tunnel_off(&self) -> bool {
        *self.tunnel_config() == TunnelConfig::Off
    }

    /// The tunnel's route mode, redacted metadata and latest gateway
    /// observation, `public`, while the public traffic switch is `enabled`.
    pub(super) async fn tunnel_status(
        &self,
        enabled: bool,
        public: &PublicIngressStatus,
    ) -> Result<Option<TunnelStatus>, ApplicationError> {
        let pinned = self.tunnel_config().credentials();
        let (id, owner, selected, source) = if let Some(file) = pinned {
            (file.id, None, true, TunnelSource::Configured)
        } else if let Some(saved) = self.store.tunnel().await? {
            let source = saved.source();
            (saved.id, saved.owner, saved.selected, source)
        } else {
            return Ok(None);
        };
        let id = id.to_string();
        let (connected, message) = if source == TunnelSource::Missing && self.tunnel_off() {
            (false, MISSING_AND_OFF.into())
        } else if selected && self.tunnel_off() {
            (false, NotRunning::Off.message().into())
        } else if source == TunnelSource::Missing {
            (false, "Key recovery removed the credentials. Import a backup or create a replacement tunnel.".into())
        } else if !selected {
            (false, "The gateway is set to use host ports.".into())
        } else if !enabled {
            (false, "Public traffic is off.".into())
        } else if let PublicIngressStatus::Tunnel {
            id: active,
            connected,
            message,
        } = public
            && *active == id
        {
            (*connected, message.clone())
        } else {
            (false, Ingress::TUNNEL_STARTING.into())
        };
        Ok(Some(TunnelStatus {
            id,
            owner,
            source,
            selected,
            connected,
            message,
        }))
    }

    /// The stored connector the file pin overrides, if both exist.
    async fn overridden_tunnel(&self) -> Result<Option<TunnelStatus>, StoreError> {
        if self.tunnel_config().credentials().is_none() {
            return Ok(None);
        }
        Ok(self.store.tunnel().await?.map(|saved| TunnelStatus {
            source: saved.source(),
            id: saved.id.to_string(),
            owner: saved.owner,
            selected: saved.selected,
            connected: false,
            message: OVERRIDDEN.into(),
        }))
    }

    /// Current connector, public traffic switch and mode, without credentials.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn tunnel_state(&self) -> Result<TunnelState, ApplicationError> {
        let enabled = self.store.settings().ingress.public;
        let public = self.ingress_status().await.status.public;
        let tunnel = self.tunnel_status(enabled, &public).await?;
        Ok(TunnelState {
            public: SetupRouteSwitch {
                enabled,
                pinned: self
                    .configuration
                    .as_ref()
                    .is_some_and(|c| c.daemon.settings.pins(INGRESS_PUBLIC)),
            },
            mode: PublicTraffic::of(enabled, tunnel.as_ref().is_some_and(|t| t.selected)),
            tunnel,
            overridden: self.overridden_tunnel().await?,
            off: self.tunnel_off(),
        })
    }

    /// Stops the running connector after a key recovery discarded its stored
    /// credentials, unless the configuration file sets it. It stays selected,
    /// which keeps the host's ports closed.
    pub(super) async fn stop_discarded_tunnel(&self, ingress: &Ingress) {
        if self.tunnel_config().credentials().is_some() {
            return;
        }
        let running = ingress.tunnel();
        if let Some(discarded) = running.as_ref().and_then(|running| running.credentials()) {
            let stopped = Selected::stopped(discarded.id, NotRunning::CredentialsLost);
            ingress.select_tunnel(Some(stopped)).await;
        }
    }

    /// Restores the selected connector before starting the gateway, unless
    /// `config` sets another. A connector `config` turns off stays selected
    /// without running, which keeps the host's ports closed.
    pub(super) async fn restore_tunnel(
        ingress: &Ingress,
        store: &Store,
        config: &TunnelConfig,
    ) -> Result<(), StoreError> {
        if config.credentials().is_some() {
            return Ok(());
        }
        if let Some(saved) = store.tunnel().await?.filter(|t| t.selected) {
            if *config == TunnelConfig::Off {
                let off = Selected::stopped(saved.id, NotRunning::Off);
                ingress.select_tunnel(Some(off)).await;
                return Ok(());
            }
            let credentials = match store.tunnel_credentials(saved.id).await {
                Ok(file) => file.map(|file| TunnelCredentials {
                    id: saved.id,
                    file: file.to_string().into(),
                }),
                Err(error @ StoreError::Secret(_)) => {
                    log_error!(
                        ERROR,
                        error,
                        "stored Cloudflare Tunnel credentials unavailable"
                    );
                    None
                }
                Err(error) => return Err(error),
            };
            let selected = credentials.map_or_else(
                || Selected::stopped(saved.id, NotRunning::CredentialsLost),
                Selected::from,
            );
            ingress.select_tunnel(Some(selected)).await;
        }
        Ok(())
    }

    /// Resolves the DNS provider in use under `name`, the file's or a stored
    /// account, for a Cloudflare management request.
    async fn cloudflare(
        &self,
        name: &DnsProviderName,
    ) -> Result<(Cloudflare, &reqwest::Client), ApplicationError> {
        let http = self
            .ingress
            .as_ref()
            .ok_or(ApplicationError::ConfigurationUnavailable)?
            .cloudflare_http();
        let provider = self.dns_provider(name).await?;
        let Some(DnsProvider::Cloudflare(cloudflare)) = provider.map(|config| config.provider)
        else {
            return Err(ApplicationError::TunnelConflict(
                "Choose a named Cloudflare DNS provider. To use one from the configuration file, set its `name` there.",
            ));
        };
        Ok((cloudflare, http))
    }

    /// Lists the Cloudflare accounts owning the DNS provider's zones.
    ///
    /// # Errors
    /// Returns missing provider, credential or Cloudflare API errors.
    pub async fn tunnel_accounts(
        &self,
        provider: &DnsProviderName,
    ) -> Result<TunnelAccounts, ApplicationError> {
        let (cf, http) = self.cloudflare(provider).await?;
        Ok(TunnelAccounts {
            accounts: cf.tunnel_accounts(http).await?,
        })
    }

    /// Stores and selects the connector for public routes.
    async fn save_and_select_tunnel(
        &self,
        author: Author<'_>,
        credentials: &TunnelCredentials,
        owner: Option<&TunnelOwner>,
    ) -> Result<(), StoreError> {
        self.store
            .write_tunnel(
                author,
                TunnelWrite::Save {
                    id: credentials.id,
                    owner,
                    credentials: credentials.file.expose(),
                },
            )
            .await
    }

    /// Creates and saves a tunnel. If saving fails, tries to delete the tunnel at
    /// Cloudflare and returns the storage error.
    async fn create_tunnel(
        &self,
        author: Author<'_>,
        mut owner: TunnelOwner,
    ) -> Result<TunnelCredentials, ApplicationError> {
        let (cf, http) = self.cloudflare(&owner.provider).await?;
        owner.name = owner.name.trim().to_owned();
        let credentials = cf
            .create_tunnel(http, &owner.account_id, &owner.name)
            .await?;
        if let Err(error) = self
            .save_and_select_tunnel(author, &credentials, Some(&owner))
            .await
        {
            if let Err(cleanup) = cf
                .delete_tunnel(http, &owner.account_id, credentials.id)
                .await
            {
                log_error!(
                    ERROR,
                    cleanup,
                    "could not remove unsaved Cloudflare Tunnel {}",
                    credentials.id
                );
            }
            return Err(error.into());
        }
        Ok(credentials)
    }

    /// Removes only a stopped connector, optionally deleting a tunnel piqueld
    /// owns. One the file pin overrides never runs, so it is removed without
    /// touching the gateway.
    async fn remove_tunnel(
        &self,
        author: Author<'_>,
        saved: StoredTunnel,
        remote: bool,
    ) -> Result<(), ApplicationError> {
        let overridden = self.tunnel_config().credentials().is_some();
        if !overridden && saved.selected && self.store.settings().ingress.public {
            return Err(ApplicationError::TunnelConflict(
                "Turn public traffic off or switch to ports before removing this tunnel.",
            ));
        }
        if remote {
            let owner = saved.owner.ok_or(ApplicationError::TunnelConflict(
                "Imported tunnels can only be removed locally.",
            ))?;
            let (cf, http) = self.cloudflare(&owner.provider).await?;
            cf.delete_tunnel(http, &owner.account_id, saved.id).await?;
        }
        self.store.write_tunnel(author, TunnelWrite::Forget).await?;
        if let Some(ingress) = &self.ingress
            && !overridden
        {
            ingress.select_tunnel(None).await;
        }
        Ok(())
    }

    /// Changes how the gateway serves public routes and returns its updated
    /// state. While the configuration file pins the tunnel, only forgetting
    /// the stored connector is allowed, which leaves the pinned one running.
    /// While the file turns the tunnel off, only switching to the ports and
    /// removing a saved tunnel work.
    ///
    /// # Errors
    /// Returns an error for a pending restart, a pinned or stale selection,
    /// or a permission, connector, Cloudflare or storage failure.
    pub async fn change_tunnel(
        &self,
        author: Author<'_>,
        change: TunnelChange,
    ) -> Result<TunnelState, ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        self.store
            .require_global(author.actor, GlobalPermission::SettingsManage)
            .await?;
        let saved = self.store.tunnel().await?;
        let matches = |id: &str| {
            saved
                .as_ref()
                .is_some_and(|s| s.id.to_string().eq_ignore_ascii_case(id))
        };
        match self.tunnel_config() {
            TunnelConfig::Configured(_) if !matches!(&change, TunnelChange::Forget { id } if matches(id)) =>
            {
                return Err(ApplicationError::IntegrationPinned(
                    "Cloudflare Tunnel credentials",
                ));
            }
            TunnelConfig::Off if change.starts_tunnel() => return Err(Self::TUNNEL_OFF),
            TunnelConfig::Configured(_) | TunnelConfig::Off | TunnelConfig::Saved => {}
        }
        let remove = matches!(change, TunnelChange::Delete { .. });
        if let TunnelChange::Delete { id } | TunnelChange::Forget { id } = &change
            && matches(id)
            && let Some(saved) = saved
        {
            self.remove_tunnel(author, saved, remove).await?;
            return self.tunnel_state().await;
        }
        let public = self.tunnel_state().await?.public;
        if public.pinned && !public.enabled {
            return Err(ApplicationError::IntegrationPinned("Public traffic"));
        }
        let can_save = saved.as_ref().is_none_or(|t| t.credentials_missing);
        let selected = match change {
            TunnelChange::Create { owner } if can_save => {
                Some(self.create_tunnel(author, owner).await?)
            }
            TunnelChange::Import { credentials } if can_save => {
                let file = TunnelCredentials::import(&credentials)?;
                self.save_and_select_tunnel(author, &file, None).await?;
                Some(file)
            }
            TunnelChange::Create { .. } | TunnelChange::Import { .. } => {
                return Err(ApplicationError::TunnelConflict(
                    "A tunnel is already saved. Forget it before creating or importing another.",
                ));
            }
            TunnelChange::Connect { id } if matches(&id) => {
                let saved = saved.ok_or(ApplicationError::TunnelConflict("No saved tunnel."))?;
                let file = self.store.tunnel_credentials(saved.id).await?.ok_or(
                    ApplicationError::TunnelConflict(
                        "Replace the tunnel credentials lost during key recovery.",
                    ),
                )?;
                self.store
                    .write_tunnel(author, TunnelWrite::Select(true))
                    .await?;
                Some(TunnelCredentials {
                    id: saved.id,
                    file: file.to_string().into(),
                })
            }
            TunnelChange::Ports { id } if matches(&id) => {
                self.store
                    .write_tunnel(author, TunnelWrite::Select(false))
                    .await?;
                None
            }
            _ => {
                return Err(ApplicationError::TunnelConflict(
                    "The saved tunnel changed. Refresh its status before trying again.",
                ));
            }
        };
        if let Some(ingress) = &self.ingress {
            ingress.select_tunnel(selected.map(Selected::from)).await;
        }
        if !public.enabled {
            self.apply_setting_locked(author, INGRESS_PUBLIC, Some(true.into()))
                .await?;
        }
        self.tunnel_state().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Actor::Daemon;
    use piqueld_config::DaemonConfig;

    /// A saved tunnel stopped by the file never opens the host's ports,
    /// only an explicit switch does, and it runs again once unpinned.
    #[tokio::test]
    async fn a_file_turning_the_tunnel_off_keeps_it_saved_and_the_ports_closed() {
        const ID: &str = "49351d5a-055d-4c8f-bcb0-fc619a822341";
        const FILE_ID: &str = "6ff42ae2-765d-4adf-8112-31c55c1551ef";
        let credentials = |id| {
            format!(r#"{{"AccountTag":"account","TunnelSecret":"c2VjcmV0","TunnelID":"{id}"}}"#)
        };
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let file = directory.path().join("tunnel.json");
        std::fs::write(&file, credentials(FILE_ID)).expect("the file is written");
        let (service, ingress) = super::super::dns::tests::service(directory.path(), true).await;
        let saved = TunnelWrite::Save {
            id: ID.parse().expect("the ID parses"),
            owner: None,
            credentials: &credentials(ID),
        };
        (service.store.write_tunnel(Daemon.into(), saved).await).expect("the tunnel is saved");

        let id = || ID.to_owned();
        let enabled = format!("enabled = true\ncredentials_file = '{}'", file.display());
        for (pin, running, off) in [
            ("", Some(ID), false),
            ("enabled = false", None, true),
            (enabled.as_str(), Some(FILE_ID), false),
            ("", Some(ID), false),
        ] {
            let config = DaemonConfig::from_toml(&format!("[ingress.tunnel]\n{pin}"))
                .expect("the configuration parses");
            let ingress_config = &config.ingress.tunnel;
            if let Some(file) = ingress_config.credentials() {
                ingress
                    .select_tunnel(Some(Selected::from(file.clone())))
                    .await;
            }
            ApplicationService::restore_tunnel(&ingress, &service.store, ingress_config)
                .await
                .expect("the tunnel is restored");
            let service = service.clone().with_configuration(&config);
            let selected = ingress.tunnel().expect("a tunnel stays selected");
            assert_eq!(
                selected
                    .credentials()
                    .map(|file| file.id.to_string())
                    .as_deref(),
                running,
                "{pin}"
            );
            assert_eq!(ingress.public_traffic(), PublicTraffic::Tunnel, "{pin}");
            let state = service.tunnel_state().await.expect("the state reads");
            assert_eq!(state.off, off, "{pin}");
            if off {
                let status = state.tunnel.expect("the saved tunnel shows");
                assert_eq!(
                    (status.id.as_str(), status.selected, status.message.as_str()),
                    (ID, true, NotRunning::Off.message())
                );
                let connect =
                    service.change_tunnel(Daemon.into(), TunnelChange::Connect { id: id() });
                assert!(matches!(
                    connect.await,
                    Err(ApplicationError::IntegrationOff { .. })
                ));
            }
        }

        let off = DaemonConfig::from_toml("[ingress.tunnel]\nenabled = false")
            .expect("the configuration parses");
        ApplicationService::restore_tunnel(&ingress, &service.store, &off.ingress.tunnel)
            .await
            .expect("the tunnel is restored");
        let service = service.with_configuration(&off);
        let state = (service
            .change_tunnel(Daemon.into(), TunnelChange::Ports { id: id() })
            .await)
            .expect("switching to the ports is allowed");
        assert_eq!(state.mode, PublicTraffic::Direct);
        assert!(ingress.tunnel().is_none());
        assert!(state.tunnel.is_some_and(|tunnel| !tunnel.selected));
    }
}
