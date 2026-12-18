//! Moving the dashboard to another address after accounts exist.
use super::{Addresses, MANAGE};
use crate::{Actor, Author, Caller, NewInvitation, Store, StoreError};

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

    /// Saves `addresses`, with the dashboard's new address, and stores
    /// `enrollment`, a link adding a passkey to the caller's account there,
    /// in one transaction. The caller needs `settings:manage` and an
    /// unscoped credential with a recent passkey proof. Raises an
    /// `addresses_changed` security event.
    ///
    /// # Errors
    /// Returns refusal, hostname-conflict or database errors.
    pub async fn move_dashboard(
        &self,
        author: impl Into<Author<'_, Caller<'_>>>,
        addresses: &Addresses,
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
        let change = Self::write_addresses_on(&mut tx, actor, addresses, &previous).await?;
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
}
