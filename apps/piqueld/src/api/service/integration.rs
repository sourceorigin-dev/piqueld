//! What every stored integration shares in the service: the configuration
//! file's pin, which refuses changes through the API, and applying saved
//! changes to the running daemon in the order they were stored.
use super::ApplicationError;
use piqueld_core::api::SettingSource;
use piqueld_store::StoreError;
use std::sync::Arc;
use tokio::sync::Mutex;

/// What the running daemon uses when a stored integration can't be read.
#[derive(Clone, Copy)]
pub(crate) enum Unreadable {
    /// What it already uses.
    Keep,
    /// Nothing stored.
    Discard,
}

/// A stored integration the configuration file can pin. `P` is what the
/// service keeps of the file's section that pins it. Build it with
/// [`Self::new`], pin it with [`Self::pinned_by`] at startup, refuse changes
/// with [`Self::require_unpinned`], and hand the stored integration to the
/// running daemon with [`Self::apply`].
#[derive(Clone)]
pub(crate) struct Integration<P = ()> {
    /// What it is, for people, in the plural: `DNS providers`.
    name: &'static str,
    /// The file's section, when it pins the integration.
    pin: Option<P>,
    /// Held from reading the stored integration until the running daemon
    /// uses it, so concurrent changes apply in the order they were stored.
    applying: Arc<Mutex<()>>,
}

impl<P> Integration<P> {
    /// The integration `name`, unpinned.
    pub(crate) fn new(name: &'static str) -> Self {
        Self {
            name,
            pin: None,
            applying: Arc::default(),
        }
    }

    /// Pins it with the file's section `pin`, or unpins it with `None`.
    #[must_use]
    pub(crate) fn pinned_by(self, pin: Option<P>) -> Self {
        Self { pin, ..self }
    }

    /// Whether the configuration file pins it.
    pub(crate) const fn is_pinned(&self) -> bool {
        self.pin.is_some()
    }

    /// The file's section, while it pins the integration.
    pub(crate) const fn pin(&self) -> Option<&P> {
        self.pin.as_ref()
    }

    /// Where the integration in use comes from: `Configured` while the file
    /// pins it, else `Changed` when one is `stored`, else `Default`.
    pub(crate) const fn source(&self, stored: bool) -> SettingSource {
        match (self.is_pinned(), stored) {
            (true, _) => SettingSource::Configured,
            (false, true) => SettingSource::Changed,
            (false, false) => SettingSource::Default,
        }
    }

    /// Refuses a change while the configuration file pins it.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while pinned.
    pub(crate) const fn require_unpinned(&self) -> Result<(), ApplicationError> {
        if self.is_pinned() {
            return Err(ApplicationError::IntegrationPinned(self.name));
        }
        Ok(())
    }

    /// Reads the stored integration with `read`, then hands it to `apply`,
    /// which gives it to the running daemon. Holds the lock that orders
    /// changes from the read until `apply` finishes, so concurrent changes
    /// apply in the order they were stored. Does nothing while the
    /// configuration file pins it. When `read` fails, such as after the
    /// master key is lost, it logs the failure, and `unreadable` says whether
    /// it skips `apply` or hands it nothing stored.
    pub(crate) async fn apply<T: Default>(
        &self,
        read: impl Future<Output = Result<T, StoreError>>,
        unreadable: Unreadable,
        apply: impl AsyncFnOnce(T),
    ) {
        let read = async {
            read.await.or_else(|error| {
                log_error!(
                    ERROR,
                    error,
                    integration = self.name,
                    "could not read a stored integration"
                );
                match unreadable {
                    Unreadable::Keep => Err(error),
                    Unreadable::Discard => Ok(T::default()),
                }
            })
        };
        drop(self.try_apply(read, apply).await);
    }

    /// Like [`Self::apply`], with the caller handling read failures.
    ///
    /// # Errors
    /// Returns the error from `read` and skips `apply` if the read fails.
    pub(crate) async fn try_apply<T>(
        &self,
        read: impl Future<Output = Result<T, StoreError>>,
        apply: impl AsyncFnOnce(T),
    ) -> Result<(), StoreError> {
        if !self.is_pinned() {
            let _applying = self.applying.lock().await;
            apply(read.await?).await;
        }
        Ok(())
    }
}
