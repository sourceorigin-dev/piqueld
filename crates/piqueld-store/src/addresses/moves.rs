//! A move of the dashboard to another address after accounts exist: staged
//! with the new stored address, confirmed from it, or rolled back to the
//! prior one, by an account, the host operator, or the daemon once its
//! deadline passes.
use super::{Addresses, MANAGE};
use crate::{Actor, Author, Caller, NewInvitation, SecurityEvent, Store, StoreError, now_secs};
use piqueld_core::api::DashboardMoveAccount;
use piqueld_core::manifest::Hostname;
use sqlx::SqliteConnection;

/// A dashboard move as stored: pending until confirmed, then restorable
/// until `rollback_until`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DashboardMove {
    /// The stored dashboard address before the move, which rolling back
    /// restores; MCP and webhook hostnames are left as they are.
    pub prior: Addresses,
    /// The origin served before the move.
    pub prior_origin: String,
    /// The origin moved to.
    pub origin: String,
    /// The account that started it; `None` once deleted.
    pub initiator: Option<String>,
    /// When it started, in Unix seconds.
    pub staged_at: i64,
    /// When the daemon moves back unless confirmed, in Unix seconds.
    pub confirm_by: i64,
    /// When it was confirmed, in Unix seconds.
    pub confirmed_at: Option<i64>,
    /// When the prior address stops being restorable, in Unix seconds.
    pub rollback_until: i64,
}

/// A dashboard move to stage, with the timing that bounds it.
pub struct NewDashboardMove<'a> {
    /// The stored addresses with the new dashboard address.
    pub addresses: &'a Addresses,
    /// The origin served now.
    pub prior_origin: &'a str,
    /// The origin to move to.
    pub origin: &'a str,
    /// The enrollment link that adds a passkey to the caller's account at
    /// the new address.
    pub enrollment: &'a NewInvitation,
    /// Seconds to confirm the move in.
    pub confirm_within: i64,
    /// Seconds the prior address stays restorable once confirmed.
    pub rollback_within: i64,
}

impl DashboardMove {
    /// Whether it still waits for confirmation.
    #[must_use]
    pub const fn pending(&self) -> bool {
        self.confirmed_at.is_none()
    }

    /// The prior origin's hostname, which stays reserved for the
    /// installation while the move is live; none for an IP address.
    #[must_use]
    pub fn prior_hostname(&self) -> Option<Hostname> {
        url::Url::parse(&self.prior_origin)
            .ok()
            .and_then(|url| Hostname::parse_canonical(url.domain()?).ok())
    }
}

impl Store {
    /// The live dashboard move: pending, or confirmed and still restorable.
    ///
    /// # Errors
    /// Returns storage errors, or a corruption error for an unparsable
    /// stored hostname.
    pub async fn dashboard_move(&self) -> Result<Option<DashboardMove>, StoreError> {
        let mut connection = self.pool.acquire().await.map_err(StoreError::database)?;
        Self::load_dashboard_move(&mut connection).await
    }

    /// Every account with how many passkeys it added at or after `since`, in
    /// Unix seconds; none counted without it.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn dashboard_move_accounts(
        &self,
        since: Option<i64>,
    ) -> Result<Vec<DashboardMoveAccount>, StoreError> {
        let since = since.unwrap_or(i64::MAX);
        let rows = sqlx::query!(
            r#"SELECT u.id AS "id!", u.username,
            (SELECT COUNT(*) FROM auth_passkeys p WHERE p.user_id=u.id AND p.created_at>=?1) AS "passkeys!: i64"
            FROM auth_users u ORDER BY u.username"#,
            since
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?;
        Ok(rows
            .into_iter()
            .map(|row| DashboardMoveAccount {
                id: row.id,
                username: row.username,
                passkeys: u32::try_from(row.passkeys).unwrap_or(u32::MAX),
            })
            .collect())
    }

    /// Saves `staged.addresses`, records the move and stores the caller's
    /// enrollment link, in one transaction. The caller needs
    /// `settings:manage` and an unscoped credential with a recent passkey
    /// proof. The address change raises an `addresses_changed` security
    /// event. Returns when the daemon moves back unless confirmed, in Unix
    /// seconds.
    ///
    /// # Errors
    /// Returns `AlreadyExists` while another move is pending, or refusal,
    /// hostname-conflict or database errors.
    pub async fn stage_dashboard_move(
        &self,
        author: impl Into<Author<'_, Caller<'_>>>,
        staged: NewDashboardMove<'_>,
    ) -> Result<i64, StoreError> {
        let author = author.into();
        let caller = author.actor;
        let actor = Actor::Account(caller);
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let authority = caller.load(&mut tx).await?;
        authority.require_unscoped()?;
        authority.require_fresh()?;
        let live = Self::load_dashboard_move(&mut tx).await?;
        if live.as_ref().is_some_and(DashboardMove::pending) {
            return Err(StoreError::AlreadyExists);
        }
        let previous = Self::load_addresses(&mut *tx).await?;
        Self::write_addresses_on(&mut tx, actor, staged.addresses, &previous).await?;
        Self::insert_invitation_on(
            &mut tx,
            staged.enrollment,
            caller.user_id,
            caller.credential_id,
            Some(caller.user_id),
        )
        .await?;
        let now = now_secs();
        let confirm_by = now + staged.confirm_within;
        let rollback_until = confirm_by + staged.rollback_within;
        let prior_hostname = previous.dashboard_hostname.as_ref().map(Hostname::as_str);
        sqlx::query!(
            "INSERT OR REPLACE INTO dashboard_move(singleton,prior_public_url,prior_dashboard_hostname,prior_origin,origin,initiator_id,enrollment_id,staged_at,confirm_by,confirmed_at,confirmed_by,rollback_until)
            VALUES(1,?1,?2,?3,?4,?5,?6,?7,?8,NULL,NULL,?9)",
            previous.public_url,
            prior_hostname,
            staged.prior_origin,
            staged.origin,
            caller.user_id,
            staged.enrollment.id,
            now,
            confirm_by,
            rollback_until,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let message = format!(
            "The dashboard is moving from {} to {}; it moves back unless confirmed from the new address.",
            staged.prior_origin, staged.origin
        );
        author
            .commit_recorded(tx, Some(&message), (None, None))
            .await?;
        Ok(confirm_by)
    }

    /// Confirms the pending dashboard move, which the caller needs
    /// `settings:manage` for, and a passkey proof still fresh and made at or
    /// after `since`, in Unix seconds: the daemon's start at the new address.
    /// The prior address stays restorable for the rollback window from now.
    ///
    /// # Errors
    /// Returns `NotFound` without a pending move, or refusal or database
    /// errors.
    pub async fn confirm_dashboard_move(
        &self,
        author: impl Into<Author<'_, Caller<'_>>>,
        since: i64,
    ) -> Result<DashboardMove, StoreError> {
        let author = author.into();
        let caller = author.actor;
        let actor = Actor::Account(caller);
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        caller.load(&mut tx).await?.require_fresh_since(since)?;
        let mut live = Self::load_dashboard_move(&mut tx)
            .await?
            .filter(DashboardMove::pending)
            .ok_or(StoreError::NotFound)?;
        let now = now_secs();
        let rollback_until = now + (live.rollback_until - live.confirm_by);
        sqlx::query!(
            "UPDATE dashboard_move SET confirmed_at=?1,confirmed_by=?2,rollback_until=?3 WHERE singleton=1",
            now,
            caller.user_id,
            rollback_until,
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        live.confirmed_at = Some(now);
        live.rollback_until = rollback_until;
        let message = format!(
            "The dashboard's move to {} was confirmed; {} stays restorable for now.",
            live.origin, live.prior_origin
        );
        Self::security_event_on(
            &mut tx,
            SecurityEvent::AddressesChanged,
            None,
            &message,
            actor.attribution(),
        )
        .await?;
        author
            .commit_recorded(tx, Some(&message), (None, None))
            .await?;
        Ok(live)
    }

    /// Restores the live dashboard move's prior address, which the author
    /// needs `settings:manage` for, revokes the enrollment link it issued,
    /// and ends the move, raising an `addresses_changed` security event.
    /// MCP and webhook hostnames stay as they are.
    ///
    /// # Errors
    /// Returns `NotFound` without a live move, or refusal, hostname-conflict
    /// or database errors.
    pub async fn roll_back_dashboard_move(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<DashboardMove, StoreError> {
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        let live = Self::load_dashboard_move(&mut tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        let message = Self::roll_back_on(&mut tx, author.actor, &live).await?;
        author
            .commit_recorded(tx, Some(&message), (None, None))
            .await?;
        Ok(live)
    }

    /// Rolls back a pending dashboard move whose deadline passed, as the
    /// daemon, and forgets a confirmed one past its rollback window.
    /// Returns the rolled back move.
    ///
    /// # Errors
    /// Returns hostname-conflict or database errors.
    pub async fn expire_dashboard_move(&self) -> Result<Option<DashboardMove>, StoreError> {
        let mut tx = self.begin_immediate().await?;
        let now = now_secs();
        sqlx::query!(
            "DELETE FROM dashboard_move WHERE confirmed_at IS NOT NULL AND rollback_until<=?1",
            now
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let Some(due) = Self::load_dashboard_move(&mut tx)
            .await?
            .filter(|live| live.pending() && live.confirm_by <= now)
        else {
            tx.commit().await.map_err(StoreError::database)?;
            return Ok(None);
        };
        let message = Self::roll_back_on(&mut tx, Actor::Daemon, &due).await?;
        Author::from(Actor::Daemon)
            .commit_recorded(tx, Some(&message), (None, None))
            .await?;
        Ok(Some(due))
    }

    /// Restores `live`'s prior dashboard address, revokes its unused
    /// enrollment link and deletes it. Returns the change's description.
    async fn roll_back_on(
        tx: &mut SqliteConnection,
        actor: Actor<'_>,
        live: &DashboardMove,
    ) -> Result<String, StoreError> {
        let current = Self::load_addresses(&mut *tx).await?;
        let restored = Addresses {
            dashboard_hostname: live.prior.dashboard_hostname.clone(),
            public_url: live.prior.public_url.clone(),
            ..current.clone()
        };
        Self::write_addresses_on(tx, actor, &restored, &current).await?;
        sqlx::query!(
            "DELETE FROM auth_invitations WHERE id=(SELECT enrollment_id FROM dashboard_move WHERE singleton=1)"
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM dashboard_move")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let message = format!(
            "The dashboard's move to {} was rolled back to {}.",
            live.origin, live.prior_origin
        );
        Ok(message)
    }

    /// Reads the live dashboard move through `db`.
    async fn load_dashboard_move(
        db: &mut SqliteConnection,
    ) -> Result<Option<DashboardMove>, StoreError> {
        let now = now_secs();
        let Some(row) = sqlx::query!(
            "SELECT prior_public_url,prior_dashboard_hostname,prior_origin,origin,initiator_id,staged_at,confirm_by,confirmed_at,rollback_until
            FROM dashboard_move WHERE confirmed_at IS NULL OR rollback_until>?1",
            now
        )
        .fetch_optional(&mut *db)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        let dashboard_hostname = row
            .prior_dashboard_hostname
            .map(|hostname| Hostname::parse(hostname).map_err(StoreError::corrupt))
            .transpose()?;
        Ok(Some(DashboardMove {
            prior: Addresses {
                dashboard_hostname,
                public_url: row.prior_public_url,
                ..Addresses::default()
            },
            prior_origin: row.prior_origin,
            origin: row.origin,
            initiator: row.initiator_id,
            staged_at: row.staged_at,
            confirm_by: row.confirm_by,
            confirmed_at: row.confirmed_at,
            rollback_until: row.rollback_until,
        }))
    }
}
