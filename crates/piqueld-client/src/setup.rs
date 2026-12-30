//! First-run onboarding endpoints: exchanging the setup link for a setup
//! session, storing DNS providers, and taking the steps to the dashboard's
//! address before creating the first account. Also which items each account
//! hides from the dashboard's setup checklist.
pub use piqueld_core::api::{
    CloudflareAccount, HiddenSetupItems, PublicTraffic, SetupAdvance, SetupGoal, SetupItem,
    SetupMove, SetupPlan, SetupPlanRequest, SetupRoutes, SetupSessionRequest, SetupStatus,
    SetupStep, SetupStepId, TunnelAccounts, TunnelChange, TunnelOwner, TunnelSource, TunnelState,
    TunnelStatus,
};

use crate::{
    Client, ClientError,
    client::{EnvelopedCall, GeneratedCall},
    system::{DnsProviderAccount, DnsProviderRequest},
};

impl Client {
    /// Exchanges the `piquelctl setup` secret for a short-lived setup session
    /// cookie and returns the current onboarding status.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, credentials, or API response
    /// handling fails.
    pub async fn setup_start_session(&self, secret: &str) -> Result<SetupStatus, ClientError> {
        let request = SetupSessionRequest {
            secret: secret.to_owned(),
        };
        self.generated.setup_start_session(&request).data().await
    }

    /// Reads the current onboarding state while first-account setup is open.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API response
    /// handling fails.
    pub async fn setup_status(&self) -> Result<SetupStatus, ClientError> {
        self.generated.setup_status().data().await
    }

    /// Creates or changes a stored DNS provider account during onboarding.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API response
    /// handling fails.
    pub async fn setup_put_dns_provider(
        &self,
        name: &str,
        request: &DnsProviderRequest,
    ) -> Result<DnsProviderAccount, ClientError> {
        self.generated
            .setup_put_dns_provider(name, request)
            .data()
            .await
    }

    /// Deletes a stored DNS provider account during onboarding.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API response
    /// handling fails.
    pub async fn setup_delete_dns_provider(&self, name: &str) -> Result<(), ClientError> {
        self.generated
            .setup_delete_dns_provider(name)
            .payload()
            .await
            .map(|_| ())
    }

    /// Checks every DNS provider's credentials and zones now during
    /// onboarding, and returns the onboarding state afterwards.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API response
    /// handling fails.
    pub async fn setup_refresh_dns(&self) -> Result<SetupStatus, ClientError> {
        self.generated.setup_refresh_dns().data().await
    }

    /// The setup checklist items `account`, the signed-in account's ID, hides.
    ///
    /// # Errors
    /// Returns transport, authorization, decoding or API errors, such as a
    /// refusal of the host operator or while another account is signed in.
    pub async fn hidden_setup_items(&self, account: &str) -> Result<HiddenSetupItems, ClientError> {
        self.generated.hidden_setup_items(account).payload().await
    }

    /// Hides `item` from the setup checklist of `account`, the signed-in
    /// account's ID, returning every item it hides.
    ///
    /// # Errors
    /// Like [`Self::hidden_setup_items`], and refuses a limited credential.
    pub async fn hide_setup_item(
        &self,
        account: &str,
        item: SetupItem,
    ) -> Result<HiddenSetupItems, ClientError> {
        self.generated
            .hide_setup_item(account, item.as_str())
            .payload()
            .await
    }

    /// Hides the `items` a browser kept for `account`, the signed-in
    /// account's ID, returning every item it hides. Changes nothing once the
    /// account showed every item again.
    ///
    /// # Errors
    /// Like [`Self::hide_setup_item`].
    pub async fn import_setup_items(
        &self,
        account: &str,
        items: &HiddenSetupItems,
    ) -> Result<HiddenSetupItems, ClientError> {
        self.generated
            .import_setup_items(account, items)
            .payload()
            .await
    }

    /// Shows every item again on the setup checklist of `account`, the
    /// signed-in account's ID, returning the now empty list of hidden ones.
    ///
    /// # Errors
    /// Like [`Self::hide_setup_item`].
    pub async fn show_setup_items(&self, account: &str) -> Result<HiddenSetupItems, ClientError> {
        self.generated.show_setup_items(account).payload().await
    }

    /// The steps that remain to reach `goal`, or the goal piqueld infers
    /// when `None`.
    ///
    /// # Errors
    /// Returns transport, authorization, setup-completed or API errors.
    pub async fn setup_plan(&self, goal: Option<SetupGoal>) -> Result<SetupPlan, ClientError> {
        self.generated
            .setup_plan(&SetupPlanRequest { goal })
            .data()
            .await
    }

    /// Takes the first step toward `goal` that piqueld can take itself, and
    /// returns the steps afterwards.
    ///
    /// # Errors
    /// Returns transport, authorization, setup-completed, the step's
    /// refusal, or API errors.
    pub async fn setup_advance(
        &self,
        goal: Option<SetupGoal>,
    ) -> Result<SetupAdvance, ClientError> {
        self.generated
            .setup_advance(&SetupPlanRequest { goal })
            .data()
            .await
    }
}
