//! Fixtures the store's tests share with the daemon's, through the `testing`
//! feature.
#![expect(
    clippy::expect_used,
    reason = "A test fixture fails the test by panicking."
)]
use super::{Actor, ApplicationId, EnvironmentId, EnvironmentName, NewGithubApp, Store};
use piqueld_core::{
    access::Grants,
    auth::User,
    github::GithubLogin,
    observability::{DestinationName, DestinationRequest, DestinationSettings},
};

/// The account `name`, its username too.
pub(super) fn user(name: &str) -> User {
    User {
        id: name.into(),
        username: name.into(),
        display_name: String::new(),
    }
}

impl NewGithubApp {
    /// The GitHub App `piqueld-test` of the account `example`, whose private
    /// key no request can be signed with, and whose webhook deliveries are
    /// signed with `webhook_secret`, if any.
    ///
    /// # Panics
    /// Never: the owner's login is valid.
    #[must_use]
    pub fn fixture(webhook_secret: Option<&str>) -> Self {
        Self {
            id: 7,
            slug: "piqueld-test".into(),
            name: "piqueld-test".into(),
            owner: GithubLogin::parse("example").expect("the login is valid"),
            organization: false,
            private_key: "not a key".to_owned().into(),
            webhook_secret: webhook_secret.map(|secret| secret.to_owned().into()),
        }
    }
}

impl Store {
    /// Opens a store in a new temporary directory, which must outlive it.
    ///
    /// # Panics
    /// If the directory can't be created, or the store doesn't open.
    pub async fn temporary() -> (tempfile::TempDir, Self) {
        let directory = tempfile::tempdir().expect("tempdir succeeds");
        let store = Self::open_unsynced(directory.path().join("db"))
            .await
            .expect("open unsynced succeeds");
        (directory, store)
    }

    /// Claims the installation for an administrator with no passkey, whose
    /// account ID and username are both `name`.
    ///
    /// # Panics
    /// If an account already has the ID or username `name`, or the store
    /// fails.
    pub async fn seed_admin(&self, name: &str) {
        self.seed_auth_user(&user(name), &Grants::admin()).await;
    }

    /// The ID of `application`'s `production` environment.
    ///
    /// # Panics
    /// If the application has none, or it can't be read.
    pub async fn production(&self, application: &ApplicationId) -> EnvironmentId {
        self.environments(application)
            .await
            .expect("environments succeeds")
            .into_iter()
            .find(|environment| environment.name == EnvironmentName::default_name())
            .expect("a production environment")
            .id
    }

    /// Waits until `ready` holds, checking it again after each write.
    ///
    /// # Panics
    /// Never: the store outlives its write notifications.
    pub async fn wait_until(&self, mut ready: impl AsyncFnMut() -> bool) {
        let mut written = self.written();
        while !ready().await {
            written.changed().await.expect("the store is alive");
        }
    }

    /// Creates the destination `name` with `settings`.
    ///
    /// # Panics
    /// If `name` is invalid, or the store refuses the destination.
    pub async fn add_destination(&self, name: &str, url: &str, settings: DestinationSettings) {
        let request = DestinationRequest {
            settings,
            url: Some(url.into()),
        };
        self.put_notification_destination(
            Actor::Daemon,
            &DestinationName::parse(name).expect("the destination name parses"),
            request,
        )
        .await
        .expect("put notification destination succeeds");
    }
}
