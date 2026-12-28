//! Backup repositories: creating one on disk and recording it, checking it,
//! and removing it from piqueld.
use super::{ApplicationError, ApplicationService, Author, admission::Expensive};
use crate::backup::{Creation, RepositoryAccess};
use piqueld_core::ErrorChain as _;
use piqueld_core::backup::{
    BackupRepository, BackupRepositoryName, RecoveryKit, RepositoryCheck, RepositoryRequest,
};

impl ApplicationService {
    /// Lists backup repositories by name.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn backup_repositories(&self) -> Result<Vec<BackupRepository>, ApplicationError> {
        Ok(self.store.backup_repositories().await?)
    }

    /// Creates the repository `name` with a daemon key and a recovery key,
    /// then records it with the daemon key; returns the recovery key, which
    /// nothing keeps. A repository the store refuses, or whose request is
    /// cancelled before it is recorded, is removed again.
    ///
    /// # Errors
    /// Returns busy, refusal, a taken name or location, a directory holding
    /// files, the repository's own failure, or storage failures.
    pub async fn create_backup_repository(
        &self,
        author: impl Into<Author<'_>>,
        name: &BackupRepositoryName,
        request: RepositoryRequest,
    ) -> Result<RecoveryKit, ApplicationError> {
        let admitted = self.admit(Expensive::Backups)?;
        let location = request.location;
        self.store
            .check_new_backup_repository(name, &location)
            .await?;
        let daemon_key = RepositoryAccess::generate_key()?;
        let recovery_key = RepositoryAccess::generate_key()?;
        let mut creation = Creation::start(
            location.clone(),
            daemon_key.clone(),
            recovery_key.clone(),
            admitted,
        );
        creation.created().await?;
        match self
            .store
            .add_backup_repository(author, name, &location, &daemon_key)
            .await
        {
            Ok(repository) => {
                creation.keep();
                Ok(RecoveryKit {
                    repository,
                    recovery_key: recovery_key.to_string(),
                })
            }
            Err(error) => {
                creation.discard().await;
                Err(error.into())
            }
        }
    }

    /// Checks the structure of the repository `name` and records the result,
    /// one check at a time until it is recorded;
    /// one that can't be opened, such as one whose directory was deleted, or
    /// whose check stops before finishing, fails the check.
    ///
    /// # Errors
    /// Returns busy, refusal, absence, secret storage or storage failures.
    pub async fn check_backup_repository(
        &self,
        author: impl Into<Author<'_>>,
        name: &BackupRepositoryName,
    ) -> Result<BackupRepository, ApplicationError> {
        let admitted = self.admit(Expensive::Backups)?;
        let keyed = self.store.backup_repository_key(name).await?;
        let (location, key) = (keyed.repository.location.clone(), keyed.key.clone());
        let checked = tokio::task::spawn_blocking(move || {
            (RepositoryAccess::new(&location, &key).check(), admitted)
        })
        .await
        .map_err(crate::backup::EngineError::from);
        let (checked, _admitted) = match checked {
            Ok((checked, admitted)) => (checked, Some(admitted)),
            Err(stopped) => (Err(stopped), None),
        };
        let problem = checked.unwrap_or_else(|error| Some(error.chain()));
        let check = RepositoryCheck {
            checked_at_ms: piqueld_store::now_ms(),
            problem,
        };
        self.store
            .record_backup_repository_check(author, &keyed, &check)
            .await?;
        Ok(BackupRepository {
            last_check: Some(check),
            ..keyed.repository
        })
    }

    /// Removes the repository `name` from piqueld, keeping its backups.
    ///
    /// # Errors
    /// Returns refusal, absence or storage failures.
    pub async fn delete_backup_repository(
        &self,
        author: impl Into<Author<'_>>,
        name: &BackupRepositoryName,
    ) -> Result<(), ApplicationError> {
        Ok(self.store.delete_backup_repository(author, name).await?)
    }
}
