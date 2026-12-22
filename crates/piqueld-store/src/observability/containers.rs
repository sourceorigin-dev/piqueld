//! Where container log export stopped reading, kept across restarts.
use crate::{Store, StoreError, decode_optional_json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Where log export stopped reading each container, saved so that it resumes
/// there after a restart.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ContainerCursors {
    /// When the discovery these cursors cover started, in Unix nanoseconds:
    /// a container without a cursor was created after it. `None` before the
    /// first save, when export starts from the present.
    pub watermark: Option<i64>,
    /// By container ID, Docker's timestamp of the last line sent or dropped,
    /// or where reading started, in Unix nanoseconds. Resuming skips lines
    /// before it but not at it, so a line may be sent twice and none is
    /// missed.
    pub containers: BTreeMap<String, i64>,
}

impl Store {
    /// The cursors container log export last saved; empty before the first
    /// save or after [`Self::clear_container_cursors`].
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn container_cursors(&self) -> Result<ContainerCursors, StoreError> {
        let state =
            sqlx::query_scalar!("SELECT state_json FROM container_log_cursors WHERE singleton=1")
                .fetch_optional(&self.pool)
                .await
                .map_err(StoreError::database)?;
        decode_optional_json(state.as_deref()).map(Option::unwrap_or_default)
    }

    /// Replaces the saved cursors if export is still enabled and the number
    /// of disables still matches `session` from the start of discovery.
    /// A cancelled save cannot restore cursors after a subsequent
    /// [`Self::clear_container_cursors`].
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn save_container_cursors(
        &self,
        session: u64,
        cursors: &ContainerCursors,
    ) -> Result<(), StoreError> {
        let state = serde_json::to_string(cursors).map_err(StoreError::invalid_input)?;
        let mut tx = self.begin_immediate().await?;
        {
            let state = self.settings.borrow();
            if !state.effective().telemetry.containers || state.container_stops() != session {
                return Ok(());
            }
        }
        sqlx::query!(
            "INSERT INTO container_log_cursors(singleton,state_json) VALUES(1,?1)
            ON CONFLICT(singleton) DO UPDATE SET state_json=excluded.state_json",
            state,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Forgets the saved cursors, so export enabled again later starts from
    /// the present rather than replaying what ran while it was off.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn clear_container_cursors(&self) -> Result<(), StoreError> {
        let mut tx = self.begin_immediate().await?;
        Self::clear_container_cursors_on(&mut tx).await?;
        tx.commit().await.map_err(StoreError::database)
    }

    /// Deletes saved cursors within the caller’s transaction.
    pub(crate) async fn clear_container_cursors_on(
        connection: &mut sqlx::SqliteConnection,
    ) -> Result<(), StoreError> {
        sqlx::query!("DELETE FROM container_log_cursors")
            .execute(connection)
            .await
            .map_err(StoreError::database)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn container_cursors_are_replaced_and_cleared() {
        let (_directory, store) = Store::temporary().await;
        assert_eq!(
            store
                .container_cursors()
                .await
                .expect("the store can container cursors"),
            ContainerCursors::default()
        );
        for at in [1, 2] {
            let cursors = ContainerCursors {
                watermark: Some(at),
                containers: [("container".to_owned(), at)].into(),
            };
            store
                .save_container_cursors(0, &cursors)
                .await
                .expect("the store can save container cursors");
            assert_eq!(
                store
                    .container_cursors()
                    .await
                    .expect("the store can container cursors"),
                cursors
            );
        }
        store
            .clear_container_cursors()
            .await
            .expect("the store can clear container cursors");
        assert_eq!(
            store
                .container_cursors()
                .await
                .expect("the store can container cursors"),
            ContainerCursors::default()
        );
    }
}
