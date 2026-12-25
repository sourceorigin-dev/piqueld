//! First-run onboarding endpoints: exchanging the setup link for a setup
//! session, configuring Tailscale and DNS providers, and choosing the
//! dashboard's and the MCP endpoint's addresses before creating the first
//! account. Also which items each account hides from the dashboard's setup
//! checklist.
pub use piqueld_core::api::{
    CloudflareAccount, HiddenSetupItems, PublicTraffic, SetupAddress, SetupAddressRequest,
    SetupAddressResult, SetupAdvance, SetupGoal, SetupItem, SetupPlan, SetupPlanRequest,
    SetupRouteChange, SetupRoutes, SetupSessionRequest, SetupStatus, SetupStep, SetupStepId,
    TunnelAccounts, TunnelChange, TunnelOwner, TunnelSource, TunnelState, TunnelStatus,
};

use crate::{
    Client, ClientError,
    client::{EnvelopedCall, GeneratedCall},
    system::{DnsProviderAccount, DnsProviderRequest, TailnetNodeRequest, TailnetStatus},
};

impl Client {
    /// Lists the accounts owning zones visible to this Cloudflare provider.
    ///
    /// # Errors
    /// Returns transport, authorization, decoding or API errors.
    pub async fn setup_tunnel_accounts(
        &self,
        provider: &str,
    ) -> Result<TunnelAccounts, ClientError> {
        self.generated.setup_tunnel_accounts(provider).data().await
    }

    /// Changes the public transport and returns the resulting gateway state.
    ///
    /// # Errors
    /// Returns transport, authorization, decoding or API errors.
    pub async fn setup_change_tunnel(
        &self,
        change: &TunnelChange,
    ) -> Result<TunnelState, ClientError> {
        self.generated.setup_change_tunnel(change).data().await
    }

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

    /// Connects or renames piqueld's tailnet node during onboarding.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API response
    /// handling fails.
    pub async fn setup_connect_tailnet(
        &self,
        request: &TailnetNodeRequest,
    ) -> Result<TailnetStatus, ClientError> {
        self.generated.setup_connect_tailnet(request).data().await
    }

    /// Disconnects piqueld's tailnet node during onboarding.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, or API response
    /// handling fails.
    pub async fn setup_disconnect_tailnet(&self) -> Result<TailnetStatus, ClientError> {
        self.generated.setup_disconnect_tailnet().data().await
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

    /// Changes the gateway or apps node during onboarding.
    ///
    /// # Errors
    /// Returns transport, authorization, configuration or API errors.
    pub async fn setup_set_routes(
        &self,
        change: &SetupRouteChange,
    ) -> Result<SetupRoutes, ClientError> {
        self.generated.setup_set_routes(change).data().await
    }

    /// Chooses the dashboard's address, and the MCP hostname, during
    /// onboarding.
    ///
    /// # Errors
    /// Returns [`ClientError`] when transport, authorization, readiness, or API
    /// response handling fails.
    pub async fn setup_set_address(
        &self,
        request: &SetupAddressRequest,
    ) -> Result<SetupAddressResult, ClientError> {
        self.generated.setup_set_address(request).data().await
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
