//! Checks for newer piqueld builds on the release channel the installation
//! follows, as the daemon settings `updates.check` and `updates.channel`
//! say. piqueld only checks and notifies; the operator updates it, the way
//! it was installed.

use super::{ApplicationError, ApplicationService};
use piqueld_config::UpdatesConfig;
use piqueld_core::ErrorChain as _;
use piqueld_core::api::{InstallMethod, UpdateStatus};
use piqueld_core::version::{Channel, Feed, Version};
use piqueld_store::now_ms;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// Time between checks of the channel's feed.
const CHECK_INTERVAL: Duration = Duration::from_hours(6);
/// Time before checking again after a check failed, such as at boot before
/// the network is up; it doubles with each failure in a row, up to
/// [`CHECK_INTERVAL`].
const RETRY_INTERVAL: Duration = Duration::from_mins(10);
/// Time a check may take, redirects included.
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

/// The release channel's feed, and what its last check found.
pub(super) struct Updates {
    /// The daemon configuration's `[updates]`.
    config: UpdatesConfig,
    /// Fetches the feeds, within [`CHECK_TIMEOUT`].
    client: reqwest::Client,
    /// How this binary was installed.
    install: InstallMethod,
    /// What the last check found, which the status reports.
    last: Mutex<LastCheck>,
}

/// What the last check of a channel found.
#[derive(Clone, Default)]
struct LastCheck {
    /// The channel it checked; a check of another channel tells nothing.
    channel: Option<Channel>,
    /// The channel's newest build, from the last check that reached its feed.
    latest: Option<Feed>,
    /// When it last checked, in Unix milliseconds.
    checked_at_ms: Option<i64>,
    /// Why the last check couldn't read the feed, if it couldn't.
    error: Option<String>,
}

impl Updates {
    /// Reads the default feeds, until [`Self::configured`].
    pub(super) fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            config: UpdatesConfig::default(),
            client: reqwest::Client::builder()
                .timeout(CHECK_TIMEOUT)
                .user_agent(format!("piqueld/{}", piqueld_core::version::NUMBER))
                .build()?,
            install: Self::install_method(),
            last: Mutex::default(),
        })
    }

    /// Reads the feeds `config` names, with the same client.
    pub(super) fn configured(&self, config: UpdatesConfig) -> Self {
        Self {
            config,
            client: self.client.clone(),
            install: self.install,
            last: Mutex::default(),
        }
    }

    /// How this binary was installed, from where it runs: the Nix store, a
    /// build directory of the install script's (`crate::updater::Layout`), a
    /// binary an older script copied to `/usr/local/bin`, or elsewhere.
    fn install_method() -> InstallMethod {
        match std::env::current_exe() {
            Ok(path) if path.starts_with("/nix/store") => InstallMethod::Nix,
            Ok(path)
                if path.starts_with("/usr/local/lib/piqueld")
                    || path == Path::new("/usr/local/bin/piqueld") =>
            {
                InstallMethod::Script
            }
            _ => InstallMethod::Other,
        }
    }

    /// The last check, as of now.
    fn last(&self) -> LastCheck {
        self.last
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Fetches `channel`'s feed.
    async fn fetch(&self, channel: Channel) -> Result<Feed, FeedError> {
        let url = format!(
            "{}/{}",
            self.config.feed_url.trim_end_matches('/'),
            channel.feed_file()
        );
        let response = self
            .client
            .get(&url)
            .send()
            .await
            .map_err(|source| FeedError::Reach {
                url: url.clone(),
                source,
            })?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(FeedError::Missing { channel, url });
        }
        let response = response
            .error_for_status()
            .map_err(|source| FeedError::Status {
                url: url.clone(),
                source,
            })?;
        response
            .json()
            .await
            .map_err(|source| FeedError::Decode { url, source })
    }
}

/// Why a channel's feed couldn't be fetched, which the update status shows.
#[derive(Debug, thiserror::Error)]
enum FeedError {
    /// The request to `url` failed.
    #[error("couldn't reach {url}")]
    Reach {
        /// The feed's URL.
        url: String,
        /// The request's error.
        #[source]
        source: reqwest::Error,
    },
    /// `channel` publishes no feed at `url`.
    #[error("the {channel} channel has no published build at {url}")]
    Missing {
        /// The channel whose feed is missing.
        channel: Channel,
        /// Where its feed would be.
        url: String,
    },
    /// `url` answered with an error status.
    #[error("couldn't read {url}")]
    Status {
        /// The feed's URL.
        url: String,
        /// The request's error.
        #[source]
        source: reqwest::Error,
    },
    /// `url` answered with something other than a feed.
    #[error("{url} isn't a channel feed")]
    Decode {
        /// The feed's URL.
        url: String,
        /// The request's error.
        #[source]
        source: reqwest::Error,
    },
}

impl ApplicationService {
    /// The channel this installation follows and whether, as of the last
    /// check, it has a newer build than this daemon.
    #[must_use]
    pub fn update_status(&self) -> UpdateStatus {
        let settings = self.store.settings().updates;
        let current = Version::current();
        let last = self.updates.last();
        let last = if last.channel == Some(settings.channel) {
            last
        } else {
            LastCheck::default()
        };
        UpdateStatus {
            available: last
                .latest
                .as_ref()
                .is_some_and(|latest| latest.version.is_newer_than(&current)),
            current,
            channel: settings.channel.into(),
            checks: settings.check,
            install: self.updates.install.into(),
            latest: last.latest,
            checked_at_ms: last.checked_at_ms,
            error: last.error,
        }
    }

    /// Checks the channel's feed now. The first time it finds a newer build
    /// than this daemon, it records an `update_available` event, which
    /// notifies. A feed it can't read is the status's `error`. A check the
    /// channel changed during tells nothing, so it returns the status
    /// without recording it.
    /// # Errors
    /// Returns storage errors.
    pub async fn check_for_updates(&self) -> Result<UpdateStatus, ApplicationError> {
        let channel = self.store.settings().updates.channel;
        let fetched = self.updates.fetch(channel).await;
        {
            let mut last = self
                .updates
                .last
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.store.settings().updates.channel != channel {
                drop(last);
                return Ok(self.update_status());
            }
            if last.channel != Some(channel) {
                *last = LastCheck::default();
            }
            last.channel = Some(channel);
            last.checked_at_ms = Some(now_ms());
            match &fetched {
                Ok(feed) => {
                    last.latest = Some(feed.clone());
                    last.error = None;
                }
                Err(error) => last.error = Some(error.chain()),
            }
        }
        if let Ok(feed) = fetched
            && feed.version.is_newer_than(&Version::current())
        {
            let number = &feed.version.number;
            let message = format!(
                "piqueld {number} is available on the {channel} channel (running {})",
                piqueld_core::version::NUMBER
            );
            self.store.record_update_available(number, &message).await?;
        }
        Ok(self.update_status())
    }

    /// While `updates.check` is on, checks the channel at once, then every
    /// [`CHECK_INTERVAL`], or sooner after a failed check (see
    /// [`RETRY_INTERVAL`]), until cancelled. A change to `updates.check` or
    /// `updates.channel` applies at once, and checks the channel then.
    pub(super) async fn watch_updates(&self, cancellation: CancellationToken) {
        let mut settings = self.store.settings_changes();
        let mut watched = settings.borrow_and_update().effective().updates.clone();
        let mut next = Instant::now();
        let mut retry = RETRY_INTERVAL;
        loop {
            tokio::select! {
                () = cancellation.cancelled() => return,
                Ok(()) = settings.changed() => {
                    let updates = settings.borrow_and_update().effective().updates.clone();
                    if updates != watched {
                        (watched, next, retry) = (updates, Instant::now(), RETRY_INTERVAL);
                    }
                    continue;
                }
                () = piqueld_core::wait::pause(next), if watched.check => {}
            }
            let checked = tokio::select! {
                () = cancellation.cancelled() => return,
                checked = self.check_for_updates() => checked,
            };
            let failed = match checked {
                Ok(UpdateStatus {
                    error: Some(error), ..
                }) => {
                    tracing::warn!(%error, "couldn't check for updates");
                    true
                }
                Ok(_) => false,
                Err(error) => {
                    log_error!(ERROR, error, "couldn't record an update check");
                    true
                }
            };
            next = Instant::now()
                + if failed {
                    let wait = retry;
                    retry = (retry * 2).min(CHECK_INTERVAL);
                    wait
                } else {
                    retry = RETRY_INTERVAL;
                    CHECK_INTERVAL
                };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_store::Store;
    use std::future::IntoFuture;
    use std::sync::Arc;

    /// A check finds the channel's newer build, and records it as available
    /// once, however often it checks.
    #[tokio::test]
    async fn a_newer_build_on_the_channel_is_available_and_recorded_once() {
        let feed = Feed {
            version: Version {
                number: "9.0.0-nightly.20991231".into(),
                commit: Some("f".repeat(40)),
                committed_at_ms: Some(i64::MAX),
                channel: Some("nightly".into()),
            },
            notes_url: "https://example.com/notes".into(),
            archive_url: "https://example.com/archive.tar.gz".into(),
            archive_sha256: "0".repeat(64),
        };
        let published = feed.clone();
        let feeds = axum::Router::new().route(
            "/nightly.json",
            axum::routing::get(move || std::future::ready(axum::Json(published.clone()))),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("the feed server binds");
        let address = listener
            .local_addr()
            .expect("the feed server has an address");
        let server = tokio::spawn(axum::serve(listener, feeds).into_future());
        let temp = tempfile::tempdir().expect("a temporary directory");
        let store = Arc::new(
            Store::open_unsynced(temp.path().join("db"))
                .await
                .expect("the store opens"),
        );
        let mut config = piqueld_config::DaemonConfig::default();
        config.updates.feed_url = format!("http://{address}");
        let service = ApplicationService::unconnected(store.clone(), temp.path())
            .await
            .with_configuration(&config);
        store
            .set_setting(
                piqueld_store::Actor::Daemon,
                "updates.channel",
                Some(serde_json::json!("nightly")),
            )
            .await
            .expect("the channel is set");

        let status = service
            .check_for_updates()
            .await
            .expect("the first check succeeds");
        service
            .check_for_updates()
            .await
            .expect("the second check succeeds");
        server.abort();

        assert!(status.available, "{status:?}");
        assert_eq!(status.channel, Channel::Nightly);
        assert_eq!(status.latest, Some(feed));
        assert_eq!(status.error, None);
        let again = store
            .record_update_available("9.0.0-nightly.20991231", "again")
            .await
            .expect("the update is recorded");
        assert!(!again, "both checks recorded the update once");
    }
}
