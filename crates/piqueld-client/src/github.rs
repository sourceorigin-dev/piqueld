//! The GitHub App: what is connected, and connecting it through GitHub's
//! app manifest flow.
pub use piqueld_core::github::{
    GITHUB_URL, GithubApp, GithubAppCode, GithubAppForm, GithubAppMode, GithubAppStart,
    GithubCheck, GithubDelivery, GithubInstallation, GithubLogin, GithubPush, GithubRepository,
    GithubStatus, GithubWebhookChange, WEBHOOK_PATH,
};

use crate::{Client, ClientError, client::EnvelopedCall};

impl Client {
    /// Reads the daemon's GitHub connection.
    ///
    /// # Errors
    /// Returns transport, API, or decoding errors.
    pub async fn github(&self) -> Result<GithubStatus, ClientError> {
        self.generated.github().data().await
    }

    /// Starts connecting a GitHub App: the form a browser posts to GitHub,
    /// which then returns to the dashboard's settings page with a
    /// [`GithubAppCode`] for [`Self::connect_github_app`].
    ///
    /// # Errors
    /// Returns transport, API, or decoding errors.
    pub async fn start_github_app(
        &self,
        start: &GithubAppStart,
    ) -> Result<GithubAppForm, ClientError> {
        self.generated.start_github_app(start).data().await
    }

    /// Connects the GitHub App GitHub created, with the code it returned.
    ///
    /// # Errors
    /// Returns transport, API, or decoding errors.
    pub async fn connect_github_app(&self, code: &GithubAppCode) -> Result<GithubApp, ClientError> {
        self.generated.connect_github_app(code).data().await
    }

    /// Checks the connected GitHub App on GitHub: its installations, its
    /// webhook's URL, and its latest delivery.
    ///
    /// # Errors
    /// Returns transport, API, or decoding errors.
    pub async fn check_github_app(&self) -> Result<GithubCheck, ClientError> {
        self.generated.check_github_app().data().await
    }

    /// Turns the GitHub App's push delivery on, pointing its webhook at the
    /// webhook hostname.
    ///
    /// # Errors
    /// Returns transport, API, or decoding errors.
    pub async fn enable_github_webhook(&self) -> Result<GithubWebhookChange, ClientError> {
        self.generated.enable_github_webhook().data().await
    }

    /// Turns the GitHub App's push delivery off, and returns the app.
    ///
    /// # Errors
    /// Returns transport, API, or decoding errors.
    pub async fn disable_github_webhook(&self) -> Result<GithubApp, ClientError> {
        self.generated.disable_github_webhook().data().await
    }

    /// Disconnects the GitHub App, which stays on GitHub, and returns it.
    ///
    /// # Errors
    /// Returns transport, API, or decoding errors.
    pub async fn disconnect_github_app(&self) -> Result<GithubApp, ClientError> {
        self.generated.disconnect_github_app().data().await
    }
}
