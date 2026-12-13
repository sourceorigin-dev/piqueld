//! DNS provider accounts stored in the database: listing and changing them,
//! checking their credentials first, and handing them to the running
//! ingress.
use super::{ApplicationError, ApplicationService, Author};
use piqueld_config::dns::{Checked, provider::DnsProviderConfig};
use piqueld_core::api::{
    DnsCredentials, DnsProviderAccount, DnsProviderName, DnsProviderRequest, DnsProviders,
};

#[cfg(test)]
mod tests;

impl ApplicationService {
    /// The stored accounts, without credentials, and whether the
    /// configuration file pins the providers instead.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn dns_providers(&self) -> Result<DnsProviders, ApplicationError> {
        Ok(DnsProviders {
            pinned: self.dns_pinned,
            accounts: self.store.dns_providers().await?,
        })
    }

    /// Creates or changes the account `name`, then applies the stored
    /// accounts at once. New credentials are checked first, by listing the
    /// zones they reach, which the account then uses. Dropping it between
    /// storing and applying leaves the change unapplied until the next
    /// change or restart, so a caller that may be dropped, such as a
    /// request handler, runs it in its own task.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// lists DNS providers, [`ApplicationError::DnsProviderCheck`] when the
    /// provider refuses the credentials, or the store's refusal.
    pub async fn put_dns_provider(
        &self,
        author: impl Into<Author<'_>>,
        name: &DnsProviderName,
        request: DnsProviderRequest,
    ) -> Result<DnsProviderAccount, ApplicationError> {
        self.require_unpinned_dns()?;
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
        self.apply_dns_providers(checked).await;
        Ok(account)
    }

    /// Deletes the account `name`, then applies the stored accounts at
    /// once. Records it created stay in its zones. While the configuration
    /// file pins the providers, it only deletes the stored account. A
    /// caller that may be dropped runs it in its own task, as
    /// [`Self::put_dns_provider`] says.
    ///
    /// # Errors
    /// The store's refusal or absence.
    pub async fn delete_dns_provider(
        &self,
        author: impl Into<Author<'_>>,
        name: &DnsProviderName,
    ) -> Result<(), ApplicationError> {
        let _applying = self.addresses_applying.lock().await;
        self.check_dashboard_dns(name, None).await?;
        self.store.delete_dns_provider(author, name).await?;
        self.apply_dns_providers(None).await;
        Ok(())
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
        if !self.dns_pinned
            && let Some(ingress) = &self.ingress
            && !ingress.preserves_dashboard_dns(name, checked).await
        {
            return Err(ApplicationError::DashboardInUse(
                "Keep exactly one DNS provider for the dashboard's zone so its certificate can renew. A parent zone alone won't work. To remove the current provider, move the dashboard to another address first.",
            ));
        }
        Ok(())
    }

    /// Hands the stored accounts to the running ingress, unless the
    /// configuration file pins the providers. The account `checked` names
    /// uses the zones its check listed; the certificate and records loops
    /// discover the zones of other new accounts. When the accounts can't be
    /// read, such as after the master key is lost, it logs why and keeps
    /// the providers in use.
    pub(crate) async fn apply_dns_providers(&self, checked: Option<Checked>) {
        let Some(ingress) = self.ingress.as_ref().filter(|_| !self.dns_pinned) else {
            return;
        };
        let _applying = self.dns_applying.lock().await;
        let stored = match self.store.dns_provider_credentials().await {
            Ok(stored) => stored,
            Err(error) => {
                log_error!(ERROR, error, "could not read the stored DNS providers");
                return;
            }
        };
        let providers = stored
            .into_iter()
            .map(|stored| DnsProviderConfig {
                provider: stored.credentials.into(),
                manage_records: stored.manage_records,
                name: Some(stored.name),
            })
            .collect();
        ingress.replace_dns(providers, checked).await;
    }

    /// Refuses a change while the configuration file lists DNS providers.
    fn require_unpinned_dns(&self) -> Result<(), ApplicationError> {
        if self.dns_pinned {
            return Err(ApplicationError::IntegrationPinned("DNS providers"));
        }
        Ok(())
    }
}
