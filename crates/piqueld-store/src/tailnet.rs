//! piqueld's tailnet node, connected through the API: the name it joins the
//! tailnet as, while it is connected.
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::access::{GlobalPermission, Permission};
use piqueld_core::names::TailnetHostname;

/// The permission connecting and disconnecting the node needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);

impl Store {
    /// The name the node joins the tailnet as, or `None` while it is
    /// disconnected.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn tailnet_node(&self) -> Result<Option<TailnetHostname>, StoreError> {
        sqlx::query_scalar!("SELECT hostname FROM tailnet_node")
            .fetch_optional(&self.pool)
            .await
            .map_err(StoreError::database)?
            .map(|hostname| TailnetHostname::parse(hostname).map_err(StoreError::corrupt))
            .transpose()
    }

    /// Connects the node as `hostname`, or renames it, which the author's
    /// actor needs `settings:manage` for, checked in the same transaction.
    /// Records a `tailnet_node_changed` security event and the change in
    /// the audit trail.
    ///
    /// # Errors
    /// Returns refusal or database errors.
    pub async fn put_tailnet_node(
        &self,
        author: impl Into<Author<'_>>,
        hostname: &TailnetHostname,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let (name, now) = (hostname.as_str(), now_ms());
        let previous = sqlx::query_scalar!("SELECT hostname FROM tailnet_node")
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        sqlx::query!(
            "INSERT INTO tailnet_node(id,hostname,created_at_ms,updated_at_ms) VALUES(1,?1,?2,?2)
            ON CONFLICT(id) DO UPDATE SET hostname=excluded.hostname,updated_at_ms=excluded.updated_at_ms",
            name,
            now,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let (message, change) = match previous.as_deref() {
            Some(old) if old != name => (
                format!("The tailnet node was renamed to {hostname}"),
                format!("tailnet node renamed to {name:?}"),
            ),
            _ => (
                format!("The tailnet node was connected as {hostname}"),
                format!("tailnet node connected as {name:?}"),
            ),
        };
        Self::security_event_on(
            &mut tx,
            SecurityEvent::TailnetNodeChanged,
            None,
            &message,
            actor.attribution(),
        )
        .await?;
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(())
    }

    /// Disconnects the node, which the author's actor needs
    /// `settings:manage` for. Records a `tailnet_node_changed` security
    /// event and the change in the audit trail.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when it isn't connected, or refusal or
    /// database errors.
    pub async fn delete_tailnet_node(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let deleted = sqlx::query!("DELETE FROM tailnet_node")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        Self::security_event_on(
            &mut tx,
            SecurityEvent::TailnetNodeChanged,
            None,
            "The tailnet node was disconnected",
            actor.attribution(),
        )
        .await?;
        author
            .commit_recorded(tx, Some("tailnet node disconnected"), (None, None))
            .await?;
        Ok(())
    }
}
