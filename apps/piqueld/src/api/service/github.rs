//! The GitHub App: connecting it through GitHub's app manifest flow, and
//! disconnecting it.
use super::{ApplicationError, ApplicationService, Author};
use crate::github::WEBHOOK_PATH;
use piqueld_core::github::{GithubApp, GithubAppCode, GithubAppForm, GithubAppStart, GithubStatus};
use piqueld_store::StoreError;

impl ApplicationService {
    /// The daemon's GitHub connection.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn github(&self) -> Result<GithubStatus, ApplicationError> {
        Ok(GithubStatus {
            app: self.store.github_app().await?,
        })
    }

    /// Starts creating the GitHub App `start` asks for: the form a browser
    /// posts to GitHub. The app reports pushes to the webhook hostname, when
    /// the daemon has one, and GitHub returns to the dashboard's settings.
    ///
    /// # Errors
    /// [`StoreError::GithubAppConnected`] while an app is connected, or
    /// storage or random generation errors.
    pub async fn start_github_app(
        &self,
        start: &GithubAppStart,
    ) -> Result<GithubAppForm, ApplicationError> {
        if self.store.github_app().await?.is_some() {
            return Err(StoreError::GithubAppConnected.into());
        }
        let webhook = self
            .webhook_hostname
            .as_ref()
            .map(|hostname| format!("https://{hostname}{WEBHOOK_PATH}"));
        Ok(self
            .github
            .start(start, &self.public_url, webhook.as_deref())?)
    }

    /// Connects the app GitHub created in the flow `code` returns from.
    ///
    /// # Errors
    /// [`StoreError::GithubAppConnected`] while an app is connected, an
    /// unknown flow, GitHub's failure, refusal, or storage errors.
    pub async fn connect_github_app(
        &self,
        author: impl Into<Author<'_>>,
        code: &GithubAppCode,
    ) -> Result<GithubApp, ApplicationError> {
        let app = self.github.finish(code).await?;
        Ok(self.store.connect_github_app(author, app).await?)
    }

    /// Disconnects the GitHub App, which stays on GitHub.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when none is connected, refusal, or storage
    /// errors.
    pub async fn disconnect_github_app(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<(), ApplicationError> {
        Ok(self.store.disconnect_github_app(author).await?)
    }
}
