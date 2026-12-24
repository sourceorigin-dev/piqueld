//! Moving the dashboard to another address after accounts exist, and the
//! move's previous address until an administrator signs in at the new one.
use super::{Addresses, MANAGE};
use crate::{Actor, Author, Caller, NewInvitation, Store, StoreError, now_ms};
use piqueld_core::manifest::Hostname;
use sqlx::SqliteConnection;

/// A dashboard move no administrator has finished yet by signing in at its
/// destination.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DashboardMove {
    /// The origin the dashboard moved to.
    pub destination: String,
    /// The dashboard address a rollback restores. The MCP and webhook
    /// hostnames are unset: a move leaves them alone.
    pub previous: Addresses,
    /// When it moved, in Unix milliseconds.
    pub started_at_ms: i64,
}

impl Store {
    /// The usernames of every account, which each need a passkey at the
    /// dashboard's new address after a move.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn usernames(&self) -> Result<Vec<String>, StoreError> {
        sqlx::query_scalar!("SELECT username FROM auth_users ORDER BY username")
            .fetch_all(&self.pool)
            .await
            .map_err(StoreError::database)
    }

    /// Saves `addresses`, with the dashboard's new address, whose origin is
    /// `destination`, and stores `enrollment`, a link adding a passkey to the
    /// caller's account there, in one transaction. The move stays pending,
    /// with the address it replaced, until an administrator proves a passkey
    /// at `destination` or [`Self::roll_back_dashboard_move`]. The caller
    /// needs `settings:manage` and an unscoped credential with a recent
    /// passkey proof. Raises an `addresses_changed` security event.
    ///
    /// # Errors
    /// Returns refusal, hostname-conflict or database errors, or
    /// [`StoreError::AlreadyExists`] while another move is pending.
    pub async fn move_dashboard(
        &self,
        author: impl Into<Author<'_, Caller<'_>>>,
        addresses: &Addresses,
        destination: &str,
        enrollment: &NewInvitation,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let caller = author.actor;
        let actor = Actor::Account(caller);
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let authority = caller.load(&mut tx).await?;
        authority.require_unscoped()?;
        authority.require_fresh()?;
        let previous = Self::load_addresses(&mut *tx).await?;
        let change = addresses.changes(&previous);
        Self::write_addresses_on(&mut tx, actor, addresses, &previous, change.as_deref()).await?;
        let previous_hostname = previous.dashboard_hostname.as_ref().map(Hostname::as_str);
        let now = now_ms();
        sqlx::query!(
            "INSERT INTO dashboard_moves(id,destination,previous_dashboard_hostname,previous_public_url,enrollment_id,started_at_ms) VALUES(1,?1,?2,?3,?4,?5)",
            destination,
            previous_hostname,
            previous.public_url,
            enrollment.id,
            now
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::constraint)?;
        Self::insert_invitation_on(
            &mut tx,
            enrollment,
            caller.user_id,
            caller.credential_id,
            Some(caller.user_id),
        )
        .await?;
        author
            .commit_recorded(tx, change.as_deref(), (None, None))
            .await
    }

    /// The pending dashboard move, if any.
    ///
    /// # Errors
    /// Returns storage errors, or a corruption error for an unparsable
    /// stored hostname.
    pub async fn dashboard_move(&self) -> Result<Option<DashboardMove>, StoreError> {
        Self::load_dashboard_move(&self.pool).await
    }

    /// Restores the dashboard address the pending move replaced, revokes the
    /// move's enrollment link, and ends the move, leaving the other addresses
    /// alone. The author's actor needs `settings:manage`. Raises an
    /// `addresses_changed` security event, which gives `reason`. Returns the
    /// move, or `None` when none is pending.
    ///
    /// # Errors
    /// Returns refusal or database errors.
    pub async fn roll_back_dashboard_move(
        &self,
        author: impl Into<Author<'_>>,
        reason: &str,
    ) -> Result<Option<DashboardMove>, StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let Some(moved) = Self::load_dashboard_move(&mut *tx).await? else {
            return Ok(None);
        };
        let current = Self::load_addresses(&mut *tx).await?;
        let restored = Addresses {
            mcp_hostname: current.mcp_hostname.clone(),
            webhook_hostname: current.webhook_hostname.clone(),
            ..moved.previous.clone()
        };
        let change = format!(
            "The dashboard move to {} was rolled back to {}: {reason}.",
            moved.destination,
            restored.origin().as_deref().unwrap_or("localhost"),
        );
        Self::write_addresses_on(&mut tx, actor, &restored, &current, Some(&change)).await?;
        sqlx::query!(
            "DELETE FROM auth_invitations WHERE id=(SELECT enrollment_id FROM dashboard_moves)"
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM dashboard_moves")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        if let Some(website) = restored.website() {
            Self::reserve_installation_hostname_on(&mut tx, &website).await?;
        }
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(Some(moved))
    }

    /// Ends the pending move to `origin`, if any, once `user_id` proved a
    /// passkey there, when that account holds `admin` on every application.
    /// Returns what to add to the audit record of the proof: nothing when no
    /// move ended.
    pub(crate) async fn finish_dashboard_move_on(
        db: &mut SqliteConnection,
        origin: &str,
        user_id: &str,
    ) -> Result<String, StoreError> {
        let finished = sqlx::query!(
            "DELETE FROM dashboard_moves WHERE destination=?1 AND EXISTS(SELECT 1 FROM auth_grants WHERE user_id=?2 AND permission='admin' AND application_id IS NULL)",
            origin,
            user_id
        )
        .execute(db)
        .await
        .map_err(StoreError::database)?
        .rows_affected();
        Ok(if finished == 0 {
            String::new()
        } else {
            format!(", finishing the dashboard move to {origin}")
        })
    }

    /// Reads the pending dashboard move through `db`.
    pub(crate) async fn load_dashboard_move<'e>(
        db: impl sqlx::SqliteExecutor<'e>,
    ) -> Result<Option<DashboardMove>, StoreError> {
        let Some(row) = sqlx::query!(
            "SELECT destination, previous_dashboard_hostname, previous_public_url, started_at_ms FROM dashboard_moves"
        )
        .fetch_optional(db)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        Ok(Some(DashboardMove {
            destination: row.destination,
            previous: Addresses {
                dashboard_hostname: Self::stored_hostname(row.previous_dashboard_hostname)?,
                public_url: row.previous_public_url,
                ..Addresses::default()
            },
            started_at_ms: row.started_at_ms,
        }))
    }
}
