//! The GitHub App: connecting it through GitHub's app manifest flow, for
//! repository access alone or with push delivery, checking it on GitHub,
//! turning its push delivery on or off, and disconnecting it.
use super::{ApplicationError, ApplicationService, Author, checks::CHECK_TIMEOUT};
use piqueld_core::ErrorChain as _;
use piqueld_core::access::GlobalPermission;
use piqueld_core::github::{
    GithubApp, GithubAppCode, GithubAppForm, GithubAppMode, GithubAppStart, GithubCheck,
    GithubStatus, GithubWebhookChange,
};
use piqueld_store::{GithubAppKey, StoreError};
use std::sync::atomic::Ordering;

/// How long the installation checks reuse GitHub's answer, in milliseconds.
const ANSWER_LIFETIME_MS: i64 = 60_000;

/// What GitHub last answered about the connected app.
pub(super) struct GithubObservation {
    /// When piqueld asked, in Unix milliseconds.
    pub(super) at_ms: i64,
    /// Its answer.
    pub(super) answer: GithubAnswer,
}

impl GithubObservation {
    /// The answer for the installation checks. When piqueld accepted a
    /// delivery since it asked, at `accepted_ms` in Unix milliseconds, it
    /// leaves out one GitHub made before that.
    fn answer(&self, accepted_ms: i64) -> GithubAnswer {
        let mut answer = self.answer.clone();
        if let GithubAnswer::Checked(check) = &mut answer
            && accepted_ms >= self.at_ms
        {
            check.forget_delivery_until(accepted_ms);
        }
        answer
    }
}

/// Whether GitHub confirmed the connected app.
#[derive(Clone)]
pub(super) enum GithubAnswer {
    /// GitHub described the app.
    Checked(GithubCheck),
    /// The app's credentials don't work, for this reason.
    Refused(String),
    /// piqueld couldn't read the app's saved credentials, for this reason.
    Unreadable(String),
    /// GitHub couldn't be asked, for this reason, which says nothing about
    /// the app.
    Unverified(String),
}

impl From<&Result<GithubCheck, ApplicationError>> for GithubAnswer {
    fn from(result: &Result<GithubCheck, ApplicationError>) -> Self {
        match result {
            Ok(check) => Self::Checked(check.clone()),
            Err(ApplicationError::Github(error)) if error.refused() => Self::Refused(error.chain()),
            Err(ApplicationError::Github(error)) => Self::Unverified(error.chain()),
            Err(error) => Self::Unreadable(error.chain()),
        }
    }
}

impl ApplicationService {
    /// The daemon's GitHub connection: the app, where GitHub delivers its
    /// pushes, and when piqueld last accepted one for it, unless GitHub last
    /// said the app delivers to another URL.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn github(&self) -> Result<GithubStatus, ApplicationError> {
        let addresses = self.addresses();
        let last_delivery_ms = self.github_delivery_ms.load(Ordering::Relaxed);
        let changed_ms = self.github_changed_ms.load(Ordering::Relaxed);
        let saved = self.store.github_app().await?;
        let stored = saved.is_some();
        let app = self.sources.github().configured_app().or(saved);
        let receives = app.as_ref().is_some_and(|app| app.webhook)
            && !self.github_elsewhere.load(Ordering::Relaxed);
        Ok(GithubStatus {
            app,
            webhook_url: addresses.webhook_url(),
            public_traffic: Some(addresses.public_traffic),
            last_delivery_ms: (receives && last_delivery_ms > changed_ms)
                .then_some(last_delivery_ms),
            source: self.github_app.source(stored),
            overrides_stored: self.github_app.is_pinned() && stored,
        })
    }

    /// Notes that piqueld accepted the signed delivery received at `at_ms`,
    /// in Unix milliseconds, for `host`. It counts unless the app changed
    /// since, or GitHub last said that the app delivers to another URL and
    /// `host` isn't the webhook hostname.
    pub(super) fn note_github_delivery(&self, at_ms: i64, host: Option<&str>) {
        self.github_delivery_ms.fetch_max(at_ms, Ordering::Relaxed);
        if let (Some(host), Some(hostname)) = (host, &self.webhook_hostname)
            && (host.strip_suffix(":443").unwrap_or(host)).eq_ignore_ascii_case(hostname.as_str())
        {
            self.note_github_target(true, at_ms - 1);
        }
    }

    /// Notes whether the app delivers to the webhook hostname (`here`). When
    /// it does again after delivering to another URL, deliveries and answers
    /// up to `until_ms`, in Unix milliseconds, no longer count.
    fn note_github_target(&self, here: bool, until_ms: i64) {
        if self.github_elsewhere.swap(!here, Ordering::Relaxed) && here {
            self.github_changed_ms
                .fetch_max(until_ms, Ordering::Relaxed);
        }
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
    /// is disconnected. Dropping this midway can lose the app's private key,
    /// as GitHub exchanges a code once: a caller that may be dropped, such as
    /// a request handler, runs it in its own task.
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
        self.note_github_change();
        Ok(app)
    }

    /// What GitHub says about the connected app: its installations, its
    /// webhook's URL, and its latest delivery since piqueld last changed the
    /// webhook.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] without an app, GitHub's failure, or
    /// storage errors.
    pub async fn check_github_app(&self) -> Result<GithubCheck, ApplicationError> {
        let at_ms = piqueld_store::now_ms();
        let result = self.ask_github().await;
        let mut observed = self.github_observed.lock().await;
        if observed.as_ref().is_none_or(|last| last.at_ms <= at_ms) {
            *observed = Some(GithubObservation {
                at_ms,
                answer: GithubAnswer::from(&result),
            });
        }
        result
    }

    /// GitHub's answer about the app in `status`, for the installation
    /// checks: the last one if piqueld asked under a minute ago and since the
    /// app last changed, else a new one, without its delivery once piqueld
    /// accepted a newer one. Concurrent callers share it. Returns within
    /// [`CHECK_TIMEOUT`]. `None` without an app.
    pub(super) async fn github_answer(&self, status: &GithubStatus) -> Option<GithubAnswer> {
        status.app.as_ref()?;
        let late = || GithubAnswer::Unverified("GitHub did not answer in time".to_owned());
        let deadline = tokio::time::Instant::now() + CHECK_TIMEOUT;
        let Ok(mut observed) = tokio::time::timeout_at(deadline, self.github_observed.lock()).await
        else {
            return Some(late());
        };
        let at_ms = piqueld_store::now_ms();
        let accepted_ms = || self.github_delivery_ms.load(Ordering::Relaxed);
        if let Some(last) = observed.as_ref()
            && (last.at_ms..last.at_ms + ANSWER_LIFETIME_MS).contains(&at_ms)
            && last.at_ms > self.github_changed_ms.load(Ordering::Relaxed)
        {
            return Some(last.answer(accepted_ms()));
        }
        let answer = tokio::time::timeout_at(deadline, self.ask_github())
            .await
            .map_or_else(|_| late(), |result| GithubAnswer::from(&result));
        let asked = observed.insert(GithubObservation { at_ms, answer });
        Some(asked.answer(accepted_ms()))
    }

    /// Asks GitHub about the connected app, leaving out a delivery it made
    /// before the app or its webhook last changed, or in the same second
    /// when GitHub gives no finer time. Notes where the app delivers, unless
    /// that changed meanwhile.
    async fn ask_github(&self) -> Result<GithubCheck, ApplicationError> {
        let changed_ms = self.github_changed_ms.load(Ordering::Relaxed);
        let key = self.github_app_key().await?;
        let mut check = self.sources.github().check(&key).await?;
        if self.github_changed_ms.load(Ordering::Relaxed) == changed_ms {
            self.note_github_target(
                check.webhook_url == self.addresses().webhook_url(),
                piqueld_store::now_ms(),
            );
        }
        check.forget_delivery_until(self.github_changed_ms.load(Ordering::Relaxed));
        Ok(check)
    }

    /// Notes that the app or its webhook changed now, which outdates the
    /// last delivery and GitHub's last answer.
    pub(super) fn note_github_change(&self) {
        self.github_changed_ms
            .store(piqueld_store::now_ms(), Ordering::Relaxed);
        self.github_elsewhere.store(false, Ordering::Relaxed);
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
        self.note_github_change();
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
        self.note_github_change();
        Ok(app)
    }

    /// Deletes the saved credentials and returns the saved app. A configured
    /// app stays active. Nothing changes on GitHub.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when no app is saved, refusal, or storage errors.
    pub async fn disconnect_github_app(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<GithubApp, ApplicationError> {
        let _changing = self.github_changing.lock().await;
        let app = self.store.disconnect_github_app(author).await?;
        if !self.github_app.is_pinned() {
            self.note_github_change();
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::http::UnixPeer;
    use axum::{Json, Router, body::Body, extract::ConnectInfo, routing::post};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::Notify;
    use tower::ServiceExt as _;

    /// The app is connected even when the client disconnects before GitHub
    /// answers.
    #[tokio::test]
    async fn an_app_connects_after_its_client_disconnects() {
        let (asked, answer) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let conversion = {
            let (asked, answer) = (Arc::clone(&asked), Arc::clone(&answer));
            async move || {
                asked.notify_one();
                answer.notified().await;
                Json(serde_json::json!({
                    "id": 7,
                    "slug": "piqueld-test",
                    "name": "piqueld-test",
                    "owner": { "login": "example", "type": "User" },
                    "pem": "private key",
                    "webhook_secret": null,
                }))
            }
        };
        let api = Router::new().route("/app-manifests/abc123/conversions", post(conversion));
        let listener = (tokio::net::TcpListener::bind("127.0.0.1:0").await).expect("the API binds");
        let url = format!("http://{}", listener.local_addr().expect("the address"));
        tokio::spawn(axum::serve(listener, api).into_future());

        let directory = tempfile::tempdir().expect("the temp dir is created");
        let (mut service, _) = super::super::dns::tests::service(directory.path(), false).await;
        let store = Arc::clone(&service.store);
        let github = crate::github::Github::with_api(reqwest::Client::new(), url, store.clone());
        let sources = (crate::git::Sources::open(directory.path(), store.clone()).await)
            .expect("the sources open");
        service.sources = Arc::new(sources.with_github(Arc::new(github)));
        let form =
            (service.start_github_app(&GithubAppStart::default()).await).expect("the flow starts");
        let (_, state) = form.url.split_once("?state=").expect("the URL has a state");
        let auth = crate::auth::Auth::new(&store, "http://localhost:7845").expect("auth builds");
        let request = http::Request::post("/api/v1/github/app")
            .header("content-type", "application/json")
            .extension(ConnectInfo(UnixPeer { uid: Some(0) }))
            .body(Body::from(
                serde_json::json!({ "code": "abc123", "state": state }).to_string(),
            ))
            .expect("the request builds");

        tokio::select! {
            response = service.api_router(auth).oneshot(request) => {
                panic!("answered before GitHub did: {response:?}")
            }
            () = asked.notified() => {}
        }
        answer.notify_one();
        let app = piqueld_core::wait::poll_until(
            Duration::from_mins(1),
            Duration::from_millis(10),
            async || store.github_app().await.expect("the store reads"),
        )
        .await
        .expect("the app is connected");
        assert_eq!(app.id, 7);
    }
}
