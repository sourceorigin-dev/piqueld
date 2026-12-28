//! Registry logins: the configuration file's, read-only, then those stored
//! in the database that it doesn't pin, checked with the registry first and
//! handed to the Docker boundary for the pulls and services that start next.
use super::{ApplicationError, ApplicationService, Author};
use piqueld_config::RegistryConfig;
use piqueld_core::RegistryLogin;
use piqueld_core::api::{RegistryHost, RegistryLoginRequest, RegistryLoginView};
use piqueld_store::StoreError;

/// What the configuration file pins, as a refused change names it.
const PINNED: &str = "Registry logins for this host";

impl ApplicationService {
    /// The configuration file's logins, in file order.
    fn file_registries(&self) -> &[RegistryConfig] {
        self.configuration
            .as_ref()
            .map_or(&[], |config| &config.daemon.registries)
    }

    /// Whether the configuration file sets the login of `host`.
    fn pins_registry(&self, host: &RegistryHost) -> bool {
        (self.file_registries().iter()).any(|registry| registry.host == *host)
    }

    /// Lists the configuration file's logins, then the stored logins it
    /// doesn't pin, never with their passwords.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn registry_logins(&self) -> Result<Vec<RegistryLoginView>, ApplicationError> {
        let stored = self.store.registry_logins().await?;
        let file = self
            .file_registries()
            .iter()
            .map(|registry| RegistryLoginView {
                host: registry.host.clone(),
                username: registry.username.clone(),
                pinned: true,
                overrides_stored: stored.iter().any(|login| login.host == registry.host),
            });
        let stored = (stored.iter())
            .filter(|login| !self.pins_registry(&login.host))
            .map(|login| RegistryLoginView {
                host: login.host.clone(),
                username: login.username.clone(),
                pinned: false,
                overrides_stored: false,
            });
        Ok(file.chain(stored).collect())
    }

    /// Creates or changes the stored login of `host` after checking it with
    /// the registry, then hands it to the pulls and services that start
    /// next. Without a password, an existing login keeps its own. A caller
    /// that may be dropped, such as a request handler, runs it in its own
    /// task.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while the configuration file
    /// sets `host`, [`ApplicationError::RegistryLoginCheck`] when the
    /// registry refuses the login, or the store's refusal.
    pub async fn put_registry_login(
        &self,
        author: impl Into<Author<'_>>,
        host: &RegistryHost,
        request: RegistryLoginRequest,
    ) -> Result<RegistryLoginView, ApplicationError> {
        if self.pins_registry(host) {
            return Err(ApplicationError::IntegrationPinned(PINNED));
        }
        let password = match &request.password {
            Some(password) => Some(password.clone()),
            None => (self
                .store
                .registry_login_credentials(|stored| stored == host)
                .await?)
                .into_iter()
                .next()
                .map(|(_, login)| login.password),
        };
        if let Some(password) = password {
            let login = RegistryLogin {
                username: request.username.clone(),
                password,
            };
            (self.runtime.check_registry_login(host, &login).await)
                .map_err(ApplicationError::RegistryLoginCheck)?;
        }
        let stored = self.store.put_registry_login(author, host, request).await?;
        self.apply_registry_logins().await;
        Ok(RegistryLoginView {
            host: stored.host,
            username: stored.username,
            pinned: false,
            overrides_stored: false,
        })
    }

    /// Deletes the stored login of `host`, so pulls from it send none, or
    /// the file's login if it sets one. Works while the configuration file
    /// pins `host`, to delete the one stored before.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] when only the file sets
    /// `host`, absence, or the store's refusal.
    pub async fn delete_registry_login(
        &self,
        author: impl Into<Author<'_>>,
        host: &RegistryHost,
    ) -> Result<(), ApplicationError> {
        match self.store.delete_registry_login(author, host).await {
            Err(StoreError::NotFound) if self.pins_registry(host) => {
                Err(ApplicationError::IntegrationPinned(PINNED))
            }
            deleted => {
                deleted?;
                self.apply_registry_logins().await;
                Ok(())
            }
        }
    }

    /// Hands the configuration file's logins, then the stored logins it
    /// doesn't pin, to the Docker boundary, at startup and after each
    /// change. A failed read, such as after the master key is lost, is
    /// logged and keeps the logins in use.
    pub(crate) async fn apply_registry_logins(&self) {
        let read = (self.store).registry_login_credentials(|host| !self.pins_registry(host));
        (self.registries)
            .apply(read, async |stored| {
                let file = self
                    .file_registries()
                    .iter()
                    .filter_map(|registry| Some((registry.host.clone(), registry.login()?)));
                self.registry_logins.replace(file.chain(stored));
            })
            .await;
    }
}
