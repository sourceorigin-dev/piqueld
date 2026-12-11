//! Pausing, resuming and changing the grants of agents. Whoever may revoke
//! an agent may change it, except a scoped credential, so no agent changes
//! itself or another agent.
use super::access::{Authority, Holder};
use crate::{Actor, Author, Store, StoreError, now_secs};
use piqueld_core::access::AgentGrants;
use sqlx::SqliteConnection;

/// Whether an agent may act.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentState {
    /// It acts within its grants.
    Active,
    /// Every request it makes is refused until it is resumed.
    Paused,
}

impl Store {
    /// Pauses or resumes agent `id`, as `state` says, if `actor` may change
    /// it (see [`Self::check_agent_on`]). A paused agent is refused at
    /// authentication and inside every write, and the change notifies
    /// [`Self::access_changes`], so its open streams end. Setting the state
    /// it already has records nothing.
    ///
    /// # Errors
    /// Returns a refusal, `NotFound`, or a storage error.
    pub async fn set_agent_state(
        &self,
        author: impl Into<Author<'_>>,
        id: &str,
        state: AgentState,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        let (owner, _) = Self::check_agent_on(&mut tx, author.actor, id).await?;
        let (paused_at, verb) = match state {
            AgentState::Paused => (Some(now_secs()), "paused"),
            AgentState::Active => (None, "resumed"),
        };
        let changed = sqlx::query!(
            "UPDATE auth_credentials SET paused_at=?1 WHERE id=?2 AND (paused_at IS NULL) != (?1 IS NULL)",
            paused_at,
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .rows_affected();
        let change = (changed == 1).then(|| format!("agent {id:?} of account {owner:?} {verb}"));
        self.commit_access_change(tx, author, change.as_deref())
            .await
    }

    /// Replaces agent `id`'s grants, if `actor` may change it (see
    /// [`Self::check_agent_on`]) and holds every new grant. Granting
    /// anything the agent did not hold needs a recent passkey sign-in (see
    /// [`Authority::require_fresh`]); narrowing never does.
    ///
    /// # Errors
    /// Returns a refusal, `NotFound`, or a storage error.
    pub async fn set_agent_grants(
        &self,
        author: impl Into<Author<'_>>,
        id: &str,
        grants: &AgentGrants,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let grants = grants.grants();
        let mut tx = self.begin_immediate().await?;
        let (owner, caller) = Self::check_agent_on(&mut tx, author.actor, id).await?;
        let holder = Holder::Credential(id);
        let current = holder.grants(&mut tx).await?;
        if let Some(caller) = caller {
            caller.may_hand_out(Some(grants))?;
            if !current.covers(grants) {
                caller.require_fresh()?;
            }
        }
        holder.replace(&mut tx, grants).await?;
        let change = (current != *grants)
            .then(|| format!("agent {id:?} of account {owner:?} grants ({grants})"));
        self.commit_access_change(tx, author, change.as_deref())
            .await
    }

    /// The account owning agent `id`, and an account caller's authority,
    /// once `actor` may change it: as it may revoke it (see
    /// [`Self::check_account_on`]), and never through a scoped credential.
    /// An ID that names no agent is refused like an unknown one (see
    /// [`Self::unknown_on`]).
    async fn check_agent_on(
        db: &mut SqliteConnection,
        actor: Actor<'_>,
        id: &str,
    ) -> Result<(String, Option<Authority>), StoreError> {
        let owner = sqlx::query_scalar!(
            "SELECT user_id FROM auth_credentials WHERE id=?1 AND kind='agent'",
            id
        )
        .fetch_optional(&mut *db)
        .await
        .map_err(StoreError::database)?;
        let Some(owner) = owner else {
            return Self::unknown_on(db, actor).await;
        };
        let caller = Self::check_account_on(db, actor, &owner).await?;
        if let Some(caller) = &caller {
            caller.require_unscoped()?;
        }
        Ok((owner, caller))
    }
}
