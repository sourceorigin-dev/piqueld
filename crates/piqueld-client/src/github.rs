//! The GitHub App: what is connected, and connecting it through GitHub's
//! app manifest flow.
pub use piqueld_core::github::{
    GITHUB_URL, GithubApp, GithubAppCode, GithubAppForm, GithubAppStart, GithubLogin, GithubStatus,
};

use crate::{
    Client, ClientError,
    client::{EnvelopedCall, GeneratedCall},
};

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

    /// Disconnects the GitHub App, which stays on GitHub.
    ///
    /// # Errors
    /// Returns transport, API, or decoding errors.
    pub async fn disconnect_github_app(&self) -> Result<(), ClientError> {
        self.generated
            .disconnect_github_app()
            .payload()
            .await
            .map(|_| ())
    }
}
