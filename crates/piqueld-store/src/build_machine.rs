//! The build machine connected through the API: its `BuildKit` daemon and
//! the image repository it pushes to, stored as a pair.
use crate::cause::CorruptCause;
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::build_machine::{BuildRepository, BuilderEndpoint, RemoteBuild};

impl Store {
    /// The build machine connected through the API, or `None` while there is
    /// none.
    ///
    /// # Errors
    /// Returns storage errors, or a corrupt row.
    pub async fn build_machine(&self) -> Result<Option<RemoteBuild>, StoreError> {
        let Some(row) = sqlx::query!("SELECT builder, repository FROM build_machine")
            .fetch_optional(&self.pool)
            .await
            .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        let builder = BuilderEndpoint::try_from(row.builder).map_err(StoreError::corrupt)?;
        let repository = BuildRepository::try_from(row.repository)
            .map_err(|error| StoreError::corrupt(CorruptCause::Described(error.to_owned())))?;
        Ok(Some(
            RemoteBuild::new(builder, repository).map_err(StoreError::corrupt)?,
        ))
    }

    /// Connects the build machine `remote`, or replaces the one connected,
    /// which the author's actor needs `settings:manage` for, checked in the
    /// same transaction. Records a `build_machine_changed` security event
    /// and the change in the audit trail.
    ///
    /// # Errors
    /// Returns refusal or database errors.
    pub async fn put_build_machine(
        &self,
        author: impl Into<Author<'_>>,
        remote: &RemoteBuild,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let (builder, repository) = (remote.builder.to_string(), remote.repository.to_string());
        let now = now_ms();
        let replaced = sqlx::query_scalar!(r#"SELECT 1 AS "one!: i64" FROM build_machine"#)
            .fetch_optional(&mut *change.tx)
            .await
            .map_err(StoreError::database)?
            .is_some();
        sqlx::query!(
            "INSERT INTO build_machine(id,builder,repository,created_at_ms,updated_at_ms) VALUES(1,?1,?2,?3,?3)
            ON CONFLICT(id) DO UPDATE SET builder=excluded.builder,repository=excluded.repository,updated_at_ms=excluded.updated_at_ms",
            builder,
            repository,
            now,
        )
        .execute(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        let verb = if replaced { "changed to" } else { "connected:" };
        let message = format!("The build machine was {verb} {remote}");
        let audit = format!("build machine {verb} {remote}");
        change
            .commit(SecurityEvent::BuildMachineChanged, &message, &audit)
            .await
    }

    /// Disconnects the build machine connected through the API, which the
    /// author's actor needs `settings:manage` for. Records a
    /// `build_machine_changed` security event and the change in the audit
    /// trail.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when none is connected, or refusal or
    /// database errors.
    pub async fn delete_build_machine(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let deleted = sqlx::query!("DELETE FROM build_machine")
            .execute(&mut *change.tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        change
            .commit(
                SecurityEvent::BuildMachineChanged,
                "The build machine was disconnected",
                "build machine disconnected",
            )
            .await
    }
}
