//! DNS provider accounts stored in the database: listing and changing them,
//! checking their credentials first, and handing them to the running
//! ingress.
use super::{ApplicationError, ApplicationService, Author, integration::Unreadable};
use crate::ingress::Ingress;
use piqueld_config::dns::{Checked, provider::DnsProviderConfig};
use piqueld_core::api::{
    DnsCredentials, DnsProviderAccount, DnsProviderName, DnsProviderRequest, DnsProviders,
    FileDnsProvider,
};
use piqueld_store::StoreError;

/// What the configuration file pins, as a refused change names it.
const PINNED: &str = "DNS providers of this name";

#[cfg(test)]
pub(in crate::api::service) mod tests;

impl ApplicationService {
    /// Read-only providers in configuration file order.
    pub(super) fn file_dns_providers(&self) -> &[DnsProviderConfig] {
        self.configuration
            .as_ref()
            .map_or(&[], |config| &config.daemon.dns.providers)
    }

    /// The file provider named `name`, used instead of the stored account of
    /// that name.
    fn pinned_dns_provider(&self, name: &DnsProviderName) -> Option<&DnsProviderConfig> {
        (self.file_dns_providers().iter()).find(|provider| provider.name.as_ref() == Some(name))
    }

    /// The stored accounts in use, with their credentials: those whose name
    /// the file doesn't pin.
    pub(super) async fn active_dns_accounts(&self) -> Result<Vec<DnsProviderConfig>, StoreError> {
        let used = |name: &DnsProviderName| self.pinned_dns_provider(name).is_none();
        let stored = self.store.dns_provider_credentials(used).await?;
        Ok((stored.into_iter())
            .map(|stored| DnsProviderConfig {
                provider: stored.credentials.into(),
                manage_records: stored.manage_records,
                name: Some(stored.name),
            })
            .collect())
    }

    /// The provider in use under `name`: the file's, else the stored
    /// account. Doesn't read the store for one the file pins.
    pub(super) async fn dns_provider(
        &self,
        name: &DnsProviderName,
    ) -> Result<Option<DnsProviderConfig>, StoreError> {
        if let Some(pinned) = self.pinned_dns_provider(name) {
            return Ok(Some(pinned.clone()));
        }
        let stored = self.active_dns_accounts().await?;
        Ok((stored.into_iter()).find(|provider| provider.name.as_ref() == Some(name)))
    }

    /// Lists file providers and named accounts without credentials.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn dns_providers(&self) -> Result<DnsProviders, ApplicationError> {
        Ok(DnsProviders {
            file: self
                .file_dns_providers()
                .iter()
                .map(|config| FileDnsProvider {
                    name: config.name.clone(),
                    kind: config.provider.api(),
                    endpoint: config.provider.ovh_endpoint(),
                    manage_records: config.manage_records,
                })
                .collect(),
            accounts: self.store.dns_providers().await?,
        })
    }

    /// Creates or changes the account `name` after checking any new credentials.
    /// Holds the address update lock while checking dashboard renewal, storing
    /// the change and applying it. Cancellation after storage can leave the
    /// change unapplied until the next change or restart.
    ///
    /// # Errors
    /// Returns an error if the configuration file pins `name`, the provider
    /// refuses the credentials, the change would break dashboard renewal,
    /// setup is restarting or storage fails.
    pub async fn put_dns_provider(
        &self,
        author: impl Into<Author<'_>>,
        name: &DnsProviderName,
        request: DnsProviderRequest,
    ) -> Result<DnsProviderAccount, ApplicationError> {
        if self.pinned_dns_provider(name).is_some() {
            return Err(ApplicationError::IntegrationPinned(PINNED));
        }
        let credentials = (request.credentials.clone()).and_then(DnsCredentials::trimmed);
        let checked = match (credentials, &self.ingress) {
            (Some(credentials), Some(ingress)) => Some(
                (ingress.check_dns(credentials.into()).await)
                    .map_err(ApplicationError::DnsProviderCheck)?,
            ),
            _ => None,
        };
        let _applying = self.addresses_applying.lock().await;
        if let Some(replacement) = &checked {
            self.check_dashboard_dns(name, Some(replacement)).await?;
        }
        let account = self.store.put_dns_provider(author, name, request).await?;
        self.apply_dns_providers(checked).await?;
        Ok(account)
    }

    /// Deletes the account `name`, leaving the records it created in its zones.
    /// One the configuration file overrides is deleted without changing the
    /// provider in use.
    /// Holds the address update lock while checking, deleting and applying
    /// the change. Cancellation has the same effect as for [`Self::put_dns_provider`].
    ///
    /// # Errors
    /// Returns an error if the dashboard needs the provider, setup is
    /// restarting, only the configuration file has the provider, the account
    /// is missing or storage fails.
    pub async fn delete_dns_provider(
        &self,
        author: impl Into<Author<'_>>,
        name: &DnsProviderName,
    ) -> Result<(), ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        self.check_dashboard_dns(name, None).await?;
        let deleted = self.store.delete_dns_provider(author, name).await;
        if self.pinned_dns_provider(name).is_some() {
            return match deleted {
                Err(StoreError::NotFound) => Err(ApplicationError::IntegrationPinned(PINNED)),
                deleted => Ok(deleted?),
            };
        }
        deleted?;
        self.apply_dns_providers(None).await
    }

    /// Protects the dashboard's certificate renewal across DNS account
    /// changes. A stored account the file overrides serves no zone.
    async fn check_dashboard_dns(
        &self,
        name: &DnsProviderName,
        checked: Option<&Checked>,
    ) -> Result<(), ApplicationError> {
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        let Some(ingress) = &self.ingress else {
            return Ok(());
        };
        if self.pinned_dns_provider(name).is_some() {
            return Ok(());
        }
        let previous = (self.rollback_address().await?).and_then(|kept| kept.dashboard_hostname);
        if !ingress
            .preserves_dns(previous.as_ref(), name, checked)
            .await
        {
            return Err(ApplicationError::DashboardMovePending);
        }
        if !ingress
            .preserves_dns(ingress.dashboard_hostname(), name, checked)
            .await
        {
            return Err(ApplicationError::DashboardInUse(
                "Keep exactly one DNS provider for the dashboard's zone so its certificate can renew. A parent zone alone won't work. To remove the current provider, move the dashboard to another address first.",
            ));
        }
        Ok(())
    }

    /// Applies file providers followed by stored accounts at startup or after
    /// key recovery. When the accounts can't be read, logs why and applies what
    /// `unreadable` says.
    pub(crate) async fn restore_dns_providers(&self, unreadable: Unreadable) {
        let Some(ingress) = &self.ingress else {
            return;
        };
        let read = self.active_dns_accounts();
        (self.dns)
            .apply(read, unreadable, async |stored| {
                self.use_dns_accounts(ingress, stored, None).await;
            })
            .await;
    }

    /// Applies file providers followed by the stored accounts they don't pin,
    /// reusing the zones in `checked`. A read failure leaves the running providers in place.
    async fn apply_dns_providers(&self, checked: Option<Checked>) -> Result<(), ApplicationError> {
        let Some(ingress) = &self.ingress else {
            return Ok(());
        };
        let read = self.active_dns_accounts();
        (self.dns)
            .try_apply(read, async |stored| {
                self.use_dns_accounts(ingress, stored, checked).await;
            })
            .await
            .map_err(ApplicationError::DnsProviderApply)
    }

    /// Hands `ingress` the file's providers followed by the `stored` accounts,
    /// reusing the zones in `checked`.
    async fn use_dns_accounts(
        &self,
        ingress: &Ingress,
        stored: Vec<DnsProviderConfig>,
        checked: Option<Checked>,
    ) {
        let mut providers = self.file_dns_providers().to_vec();
        providers.extend(stored);
        ingress.replace_dns(providers, checked).await;
    }
}
