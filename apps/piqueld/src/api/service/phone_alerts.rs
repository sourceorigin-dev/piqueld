//! Alerts on the phones of signed-in sessions, for the HTTP API.
use super::{ApplicationError, ApplicationService};
use piqueld_core::push::{AllowPhoneAlerts, PhoneAlerts};
use piqueld_store::{Author, Caller};

impl ApplicationService {
    /// Whether `caller`'s session alerts its phone.
    ///
    /// # Errors
    /// See [`crate::push::Push::phone`].
    pub(crate) async fn phone_alerts(
        &self,
        caller: Caller<'_>,
    ) -> Result<PhoneAlerts, ApplicationError> {
        Ok(self.push.phone(&self.store, caller).await?)
    }

    /// Alerts `phone` for the caller's session.
    ///
    /// # Errors
    /// See [`crate::push::Push::allow_phone`].
    pub(crate) async fn allow_phone_alerts(
        &self,
        author: Author<'_, Caller<'_>>,
        phone: AllowPhoneAlerts,
    ) -> Result<PhoneAlerts, ApplicationError> {
        Ok(self.push.allow_phone(&self.store, author, phone).await?)
    }

    /// Ends the alerts of the caller's session.
    ///
    /// # Errors
    /// See [`crate::push::Push::stop_phone`].
    pub(crate) async fn stop_phone_alerts(
        &self,
        author: Author<'_, Caller<'_>>,
    ) -> Result<PhoneAlerts, ApplicationError> {
        Ok(self.push.stop_phone(&self.store, author).await?)
    }

    /// Sends a test alert to the phone of `caller`'s session.
    ///
    /// # Errors
    /// See [`crate::push::Push::test_phone`].
    pub(crate) async fn test_phone_alerts(
        &self,
        caller: Caller<'_>,
    ) -> Result<PhoneAlerts, ApplicationError> {
        Ok(self.push.test_phone(&self.store, caller).await?)
    }
}
