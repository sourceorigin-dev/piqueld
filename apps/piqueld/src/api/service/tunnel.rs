//! Cloudflare Tunnel ownership, public transport selection and recovery.
use super::{ApplicationError, ApplicationService, Author, setup::PUBLIC};
use crate::ingress::Ingress;
use piqueld_config::{
    TunnelCredentials,
    dns::provider::{Cloudflare, DnsProvider},
};
use piqueld_core::access::GlobalPermission;
use piqueld_core::api::{
    DnsProviderName, PublicIngressStatus, PublicTraffic, SetupRouteSwitch, TunnelAccounts,
    TunnelChange, TunnelOwner, TunnelSource, TunnelState, TunnelStatus,
};
use piqueld_store::{
    Store, StoreError,
    tunnel::{StoredTunnel, TunnelWrite},
};

/// Why the stored connector beneath a file pin isn't in use.
const OVERRIDDEN: &str = "Unused while the configuration file sets a tunnel.";

impl ApplicationService {
    /// The file pin, if any, always wins over a stored connector.
    pub(super) fn pinned_tunnel(&self) -> Option<&TunnelCredentials> {
        self.configuration
            .as_ref()?
            .daemon
            .ingress
            .tunnel
            .credentials
            .as_ref()
    }

    /// The tunnel's route mode, redacted metadata and latest gateway
    /// observation, `public`, while the public traffic switch is `enabled`.
    pub(super) async fn tunnel_status(
        &self,
        enabled: bool,
        public: &PublicIngressStatus,
    ) -> Result<Option<TunnelStatus>, ApplicationError> {
        let pinned = self.pinned_tunnel();
        let (id, owner, selected, source) = if let Some(file) = pinned {
            (file.id, None, true, TunnelSource::Configured)
        } else if let Some(saved) = self.store.tunnel().await? {
            let source = Self::stored_source(&saved);
            (saved.id, saved.owner, saved.selected, source)
        } else {
            return Ok(None);
        };
        let id = id.to_string();
        let (connected, message) = if source == TunnelSource::Missing {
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

    /// Whether a stored connector still has its credentials.
    const fn stored_source(saved: &StoredTunnel) -> TunnelSource {
        if saved.credentials_missing {
            TunnelSource::Missing
        } else {
            TunnelSource::Stored
        }
    }

    /// The stored connector the file pin overrides, if both exist.
    async fn overridden_tunnel(&self) -> Result<Option<TunnelStatus>, StoreError> {
        if self.pinned_tunnel().is_none() {
            return Ok(None);
        }
        Ok(self.store.tunnel().await?.map(|saved| TunnelStatus {
            source: Self::stored_source(&saved),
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
        let public = self.ingress_status().await.public;
        let tunnel = self.tunnel_status(enabled, &public).await?;
        Ok(TunnelState {
            public: SetupRouteSwitch {
                enabled,
                pinned: self
                    .configuration
                    .as_ref()
                    .is_some_and(|c| c.daemon.settings.pins(PUBLIC)),
            },
            mode: PublicTraffic::of(enabled, tunnel.as_ref().is_some_and(|t| t.selected)),
            tunnel,
            overridden: self.overridden_tunnel().await?,
        })
    }

    /// Restores the selected connector before starting the gateway or after key recovery.
    pub(super) async fn restore_tunnel(ingress: &Ingress, store: &Store) -> Result<(), StoreError> {
        if let Some(saved) = store.tunnel().await?.filter(|t| t.selected) {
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
            ingress.select_tunnel(Some((saved.id, credentials))).await;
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
        let overridden = self.pinned_tunnel().is_some();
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
        if self.pinned_tunnel().is_some() && !matches!(change, TunnelChange::Forget { .. }) {
            return Err(ApplicationError::IntegrationPinned(
                "Cloudflare Tunnel credentials",
            ));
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
            ingress
                .select_tunnel(selected.map(|file| (file.id, Some(file))))
                .await;
        }
        if !public.enabled {
            self.apply_setting_locked(author, PUBLIC, Some(true.into()))
                .await?;
        }
        self.tunnel_state().await
    }
}
