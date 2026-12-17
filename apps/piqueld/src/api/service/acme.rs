//! The ACME account piqueld orders DNS-01 certificates with: showing it, and
//! changing its certificate authority or contact email, which opens the new
//! account before saving it.
use super::{ApplicationError, ApplicationService, Author};
use crate::ingress::Ingress;
use piqueld_core::api::{AcmeAccount, AcmeSettings, SettingSource};
use piqueld_store::{Store, StoreError};

/// What the configuration file calls the ACME settings, in a refusal.
const PINNED: &str = "The ACME account's directory and email";

impl ApplicationService {
    /// The fields the configuration file's `ingress.acme` sets, which pins
    /// them.
    fn pinned_acme(&self) -> AcmeSettings {
        self.configuration
            .as_ref()
            .map_or_else(AcmeSettings::default, |configuration| {
                configuration.daemon.ingress.acme.pinned()
            })
    }

    /// Applies the saved ACME settings, under those the configuration file
    /// pins, to `ingress` as the daemon starts.
    ///
    /// # Errors
    /// Returns storage errors.
    pub(super) async fn restore_acme(
        ingress: &Ingress,
        store: &Store,
        pinned: &AcmeSettings,
    ) -> Result<(), StoreError> {
        if let Some(saved) = store.acme_settings().await? {
            ingress.restore_acme(saved.under(pinned));
        }
        Ok(())
    }

    /// The ACME account in effect, where each field comes from, saved
    /// fields the configuration file overrides, and how many DNS-01
    /// certificates piqueld holds and how many fail.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn acme(&self) -> Result<AcmeAccount, ApplicationError> {
        let pinned = self.pinned_acme();
        let saved = self.store.acme_settings().await?.unwrap_or_default();
        let source = |pinned: bool, saved: bool| match (pinned, saved) {
            (true, _) => SettingSource::Configured,
            (false, true) => SettingSource::Changed,
            (false, false) => SettingSource::Default,
        };
        let directory_source = source(pinned.directory.is_some(), saved.directory.is_some());
        let email_source = source(pinned.email.is_some(), saved.email.is_some());
        let overridden = AcmeSettings {
            directory: pinned.directory.as_ref().and(saved.directory.clone()),
            email: pinned.email.as_ref().and(saved.email.clone()),
        };
        let effective = saved.under(&pinned);
        let (certificates, failing) = self
            .ingress
            .as_ref()
            .map_or((0, 0), |ingress| ingress.certificate_counts());
        Ok(AcmeAccount {
            directory: effective.directory().to_owned(),
            directory_source,
            email: effective.email().map(str::to_owned),
            email_source,
            overridden: (overridden != AcmeSettings::default()).then_some(overridden),
            certificates: u32::try_from(certificates).unwrap_or(u32::MAX),
            failing: u32::try_from(failing).unwrap_or(u32::MAX),
        })
    }

    /// Saves `settings` as the ACME account settings, or forgets the saved
    /// ones with `None` (`settings:manage`). A pinned field may be omitted
    /// or repeated, and keeps the value saved under it. A changed account
    /// is first opened with the CA ([`Ingress::prepare_acme`]), and nothing
    /// is saved unless that succeeds.
    ///
    /// # Errors
    /// Returns 400 `acme_settings_invalid`, 409 `integration_pinned` for
    /// another value of a field the configuration file sets, 422
    /// `acme_check_failed` when the CA refuses or can't be reached, or the
    /// store's refusal.
    pub async fn set_acme(
        &self,
        author: Author<'_>,
        settings: Option<AcmeSettings>,
    ) -> Result<AcmeAccount, ApplicationError> {
        let pinned = self.pinned_acme();
        if let Some(settings) = &settings {
            settings.check()?;
            if (pinned.directory.is_some()
                && settings.directory.is_some()
                && pinned.directory() != settings.directory())
                || (pinned.email.is_some()
                    && settings.email.is_some()
                    && pinned.email() != settings.email())
            {
                return Err(ApplicationError::IntegrationPinned(PINNED));
            }
        }
        let _applying = self.addresses_applying.lock().await;
        let stored = self.store.acme_settings().await?.unwrap_or_default();
        let settings = settings.map(|settings| AcmeSettings {
            directory: if pinned.directory.is_some() {
                stored.directory.clone()
            } else {
                settings.directory.clone()
            },
            email: if pinned.email.is_some() {
                stored.email.clone()
            } else {
                settings.email().map(str::to_owned)
            },
        });
        let effective = settings.clone().unwrap_or_default().under(&pinned);
        let change = match &self.ingress {
            Some(ingress) => ingress
                .prepare_acme(effective)
                .await
                .map_err(ApplicationError::AcmeCheck)?,
            None => None,
        };
        self.store
            .set_acme_settings(author, settings.as_ref())
            .await?;
        if let Some(change) = change {
            change.apply();
        }
        self.acme().await
    }
}
