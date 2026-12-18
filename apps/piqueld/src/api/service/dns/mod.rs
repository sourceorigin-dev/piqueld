//! DNS provider accounts stored in the database: listing and changing them,
//! checking their credentials first, and handing them to the running
//! ingress.
use super::{ApplicationError, ApplicationService, Author};
use piqueld_config::dns::{Checked, provider::DnsProviderConfig};
use piqueld_core::api::{
    DnsCredentials, DnsProviderAccount, DnsProviderName, DnsProviderRequest, DnsProviders,
    FileDnsProvider,
};

#[cfg(test)]
pub(in crate::api::service) mod tests;

impl ApplicationService {
    /// Read-only providers in configuration file order.
    fn file_dns_providers(&self) -> &[DnsProviderConfig] {
        self.configuration
            .as_ref()
            .map_or(&[], |config| &config.daemon.dns.providers)
    }

    /// Lists file providers and named accounts without credentials.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn dns_providers(&self) -> Result<DnsProviders, ApplicationError> {
        Ok(DnsProviders {
            pinned: false,
            file: self
                .file_dns_providers()
                .iter()
                .map(|config| FileDnsProvider {
                    kind: config.provider.kind().to_owned(),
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
    /// Returns an error if the provider refuses the credentials, the change
    /// would break dashboard renewal, setup is restarting or storage fails.
    pub async fn put_dns_provider(
        &self,
        author: impl Into<Author<'_>>,
        name: &DnsProviderName,
        request: DnsProviderRequest,
    ) -> Result<DnsProviderAccount, ApplicationError> {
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
    /// Holds the address update lock while checking, deleting and applying
    /// the change. Cancellation has the same effect as for [`Self::put_dns_provider`].
    ///
    /// # Errors
    /// Returns an error if the dashboard needs the provider, setup is
    /// restarting, the account is missing or storage fails.
    pub async fn delete_dns_provider(
        &self,
        author: impl Into<Author<'_>>,
        name: &DnsProviderName,
    ) -> Result<(), ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        self.check_dashboard_dns(name, None).await?;
        self.store.delete_dns_provider(author, name).await?;
        self.apply_dns_providers(None).await
    }

    /// Protects the dashboard's certificate renewal across DNS account changes.
    async fn check_dashboard_dns(
        &self,
        name: &DnsProviderName,
        checked: Option<&Checked>,
    ) -> Result<(), ApplicationError> {
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        if let Some(ingress) = &self.ingress
            && !ingress.preserves_dashboard_dns(name, checked).await
        {
            return Err(ApplicationError::DashboardInUse(
                "Keep exactly one DNS provider for the dashboard's zone so its certificate can renew. A parent zone alone won't work. To remove the current provider, move the dashboard to another address first.",
            ));
        }
        Ok(())
    }

    /// Loads DNS providers at startup or after key recovery, logging read failures.
    pub(crate) async fn restore_dns_providers(&self) {
        if let Err(error) = self.apply_dns_providers(None).await {
            log_error!(ERROR, error, "could not restore DNS providers");
        }
    }

    /// Applies file providers followed by stored accounts, reusing the zones
    /// in `checked`. A read failure leaves the running providers in place.
    async fn apply_dns_providers(&self, checked: Option<Checked>) -> Result<(), ApplicationError> {
        let Some(ingress) = &self.ingress else {
            return Ok(());
        };
        let read = self.store.dns_provider_credentials();
        (self.dns)
            .try_apply(read, async |stored| {
                let mut providers = self.file_dns_providers().to_vec();
                providers.extend(stored.into_iter().map(|stored| DnsProviderConfig {
                    provider: stored.credentials.into(),
                    manage_records: stored.manage_records,
                    name: Some(stored.name),
                }));
                ingress.replace_dns(providers, checked).await;
            })
            .await
            .map_err(ApplicationError::DnsProviderApply)
    }
}
