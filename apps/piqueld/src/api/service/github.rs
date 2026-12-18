//! The GitHub App: connecting it through GitHub's app manifest flow, for
//! repository access alone or with push delivery, checking it on GitHub,
//! turning its push delivery on or off, and disconnecting it.
use super::{ApplicationError, ApplicationService, Author};
use piqueld_core::access::GlobalPermission;
use piqueld_core::github::{
    GithubApp, GithubAppCode, GithubAppForm, GithubAppMode, GithubAppStart, GithubCheck,
    GithubStatus, GithubWebhookChange,
};
use piqueld_store::{GithubAppKey, StoreError};
use std::sync::atomic::Ordering;

impl ApplicationService {
    /// The daemon's GitHub connection: the app, where GitHub delivers its
    /// pushes, and when piqueld last accepted one.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn github(&self) -> Result<GithubStatus, ApplicationError> {
        let addresses = self.addresses();
        let last_delivery_ms = self.github_delivery_ms.load(Ordering::Relaxed);
        let github = self.sources.github();
        let stored = self.store.github_app().await?.is_some();
        Ok(GithubStatus {
            app: github.app().await?,
            webhook_url: addresses.webhook_url(),
            public_traffic: Some(addresses.public_traffic),
            last_delivery_ms: (last_delivery_ms > 0).then_some(last_delivery_ms),
            source: self.github_app.source(stored),
            overrides_stored: github.is_configured() && stored,
        })
    }

    /// Notes that piqueld accepted a signed delivery now.
    pub(super) fn note_github_delivery(&self) {
        self.github_delivery_ms
            .store(piqueld_store::now_ms(), Ordering::Relaxed);
    }

    /// Starts creating the GitHub App `start` asks for: the form a browser
    /// posts to GitHub. The app reports pushes to the webhook hostname when
    /// `start` asks for `push`, or, asking for neither mode, when the daemon
    /// has one. GitHub returns to the dashboard's settings.
    ///
    /// # Errors
    /// [`StoreError::GithubAppConnected`] while an app is connected,
    /// [`ApplicationError::WebhookHostnameMissing`] for `push` without a
    /// webhook hostname, the secret master key's failure, since connecting
    /// stores the app's credentials with it, or storage or random
    /// generation errors.
    pub async fn start_github_app(
        &self,
        start: &GithubAppStart,
    ) -> Result<GithubAppForm, ApplicationError> {
        self.github_app.require_unpinned()?;
        self.require_no_github_app().await?;
        let webhook = self.addresses().webhook_url();
        let webhook = match start.mode {
            None => webhook,
            Some(GithubAppMode::Repositories) => None,
            Some(GithubAppMode::Push) => {
                Some(webhook.ok_or(ApplicationError::WebhookHostnameMissing)?)
            }
        };
        self.store.require_secret_key().await?;
        Ok(self
            .sources
            .github()
            .start(start, &self.public_url, webhook.as_deref())?)
    }

    /// Connects the app GitHub created in the flow `code` returns from. While
    /// an app is connected, the flow and its code are left to finish once it
    /// is disconnected.
    ///
    /// # Errors
    /// [`StoreError::GithubAppConnected`] while an app is connected, an
    /// unusable secret master key, an unknown flow, GitHub's failure, refusal,
    /// or storage errors.
    pub async fn connect_github_app(
        &self,
        author: impl Into<Author<'_>>,
        code: &GithubAppCode,
    ) -> Result<GithubApp, ApplicationError> {
        self.github_app.require_unpinned()?;
        let _changing = self.github_changing.lock().await;
        self.require_no_github_app().await?;
        self.store.require_secret_key().await?;
        let app = self.sources.github().finish(code).await?;
        let app = self.store.connect_github_app(author, app).await?;
        self.github_delivery_ms.store(0, Ordering::Relaxed);
        Ok(app)
    }

    /// What GitHub says about the connected app: its installations, its
    /// webhook's URL, and its latest delivery.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] without an app, GitHub's failure, or
    /// storage errors.
    pub async fn check_github_app(&self) -> Result<GithubCheck, ApplicationError> {
        let key = self.github_app_key().await?;
        Ok(self.sources.github().check(&key).await?)
    }

    /// Turns the connected app's push delivery on, or follows a changed
    /// hostname: points its webhook at the webhook hostname with a new secret,
    /// keeping the app. Says whether the webhook may still need turning on.
    /// Run it again after a failure: GitHub may hold an unstored secret.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] without an app,
    /// [`ApplicationError::WebhookHostnameMissing`],
    /// [`ApplicationError::SetupRestarting`] during a hostname restart, an
    /// unusable secret master key, GitHub's failure, refusal, or storage
    /// errors.
    pub async fn enable_github_webhook(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<GithubWebhookChange, ApplicationError> {
        self.github_app.require_unpinned()?;
        let author = author.into();
        let _changing = self.github_changing.lock().await;
        self.store
            .require_global(author.actor, GlobalPermission::SettingsManage)
            .await?;
        let before = self.store.github_app().await?.ok_or(StoreError::NotFound)?;
        if self.restart_requested() {
            return Err(ApplicationError::SetupRestarting);
        }
        let url = self
            .addresses()
            .webhook_url()
            .ok_or(ApplicationError::WebhookHostnameMissing)?;
        self.store.require_secret_key().await?;
        let key = self.github_app_key().await?;
        let github = self.sources.github();
        let secret = github.point_webhook(&key, &url).await?;
        let app = self
            .store
            .set_github_webhook(author, before.id, Some(&secret))
            .await?;
        self.github_delivery_ms.store(0, Ordering::Relaxed);
        let delivered = before.webhook
            && github.check(&key).await.is_ok_and(|check| {
                check
                    .installations
                    .iter()
                    .all(|installation| installation.push)
                    && check
                        .latest_delivery
                        .is_some_and(|delivery| delivery.event == "push" && delivery.succeeded())
            });
        Ok(GithubWebhookChange {
            app,
            activate: !delivered,
        })
    }

    /// Turns the connected app's push delivery off: piqueld forgets its
    /// webhook secret, so it refuses the app's deliveries. The webhook stays
    /// active on GitHub until its owner turns it off there.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] without an app, refusal, or storage errors.
    pub async fn disable_github_webhook(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<GithubApp, ApplicationError> {
        self.github_app.require_unpinned()?;
        let _changing = self.github_changing.lock().await;
        let app = self.store.github_app().await?.ok_or(StoreError::NotFound)?;
        let app = self.store.set_github_webhook(author, app.id, None).await?;
        self.github_delivery_ms.store(0, Ordering::Relaxed);
        Ok(app)
    }

    /// Disconnects the GitHub App, which stays on GitHub, and returns it.
    /// While the configuration file sets an app, this deletes only the one
    /// connected through the API before.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when none is connected, refusal, or storage
    /// errors.
    pub async fn disconnect_github_app(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<GithubApp, ApplicationError> {
        let _changing = self.github_changing.lock().await;
        let app = self.store.disconnect_github_app(author).await?;
        if !self.github_app.is_pinned() {
            self.github_delivery_ms.store(0, Ordering::Relaxed);
        }
        Ok(app)
    }

    /// The connected app's private key.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] without an app, or storage errors.
    async fn github_app_key(&self) -> Result<GithubAppKey, ApplicationError> {
        Ok(self
            .sources
            .github()
            .key()
            .await?
            .ok_or(StoreError::NotFound)?)
    }

    /// Fails while a GitHub App is connected.
    ///
    /// # Errors
    /// [`StoreError::GithubAppConnected`], or a storage error.
    async fn require_no_github_app(&self) -> Result<(), ApplicationError> {
        match self.store.github_app().await? {
            Some(_) => Err(StoreError::GithubAppConnected.into()),
            None => Ok(()),
        }
    }
}
