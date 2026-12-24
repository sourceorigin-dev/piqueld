//! The setup checklist items each account hides, which only the account
//! itself changes.
use super::access::Caller;
use crate::{Author, Store, StoreError};
use piqueld_core::api::{HiddenSetupItems, SetupItem};
use sqlx::SqliteExecutor;

impl Store {
    /// The setup checklist items account `user_id` hides.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn hidden_setup_items(&self, user_id: &str) -> Result<HiddenSetupItems, StoreError> {
        Self::hidden_setup_items_on(&self.pool, user_id).await
    }

    /// Hides `item` from the setup checklist of the caller's account,
    /// returning every item it hides. Hiding a hidden item records nothing.
    ///
    /// # Errors
    /// Returns a refusal, such as of a scoped credential, or a storage error.
    pub async fn hide_setup_item(
        &self,
        author: impl Into<Author<'_, Caller<'_>>>,
        item: SetupItem,
    ) -> Result<HiddenSetupItems, StoreError> {
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        let caller = author.actor.load(&mut tx).await?;
        caller.require_unscoped()?;
        let (user_id, name) = (&caller.user_id, item.as_str());
        let changed = sqlx::query!(
            "INSERT INTO auth_hidden_setup_items(user_id,item) VALUES(?1,?2) ON CONFLICT DO NOTHING",
            user_id,
            name
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .rows_affected()
            > 0;
        let hidden = Self::hidden_setup_items_on(&mut *tx, user_id).await?;
        let change = changed.then(|| format!("account {user_id:?} hid setup item {name:?}"));
        author
            .commit_recorded(tx, change.as_deref(), (None, None))
            .await?;
        Ok(hidden)
    }

    /// Shows every item on the setup checklist of the caller's account
    /// again. Without a hidden item it records nothing.
    ///
    /// # Errors
    /// Returns a refusal, such as of a scoped credential, or a storage error.
    pub async fn show_setup_items(
        &self,
        author: impl Into<Author<'_, Caller<'_>>>,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        let caller = author.actor.load(&mut tx).await?;
        caller.require_unscoped()?;
        let user_id = &caller.user_id;
        let changed = sqlx::query!(
            "DELETE FROM auth_hidden_setup_items WHERE user_id=?1",
            user_id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .rows_affected()
            > 0;
        let change = changed.then(|| format!("account {user_id:?} showed every setup item"));
        author
            .commit_recorded(tx, change.as_deref(), (None, None))
            .await
    }

    /// The items account `user_id` hides, read through `db`, leaving out
    /// names no item has.
    async fn hidden_setup_items_on(
        db: impl SqliteExecutor<'_>,
        user_id: &str,
    ) -> Result<HiddenSetupItems, StoreError> {
        let names = sqlx::query_scalar!(
            "SELECT item FROM auth_hidden_setup_items WHERE user_id=?1 ORDER BY item",
            user_id
        )
        .fetch_all(db)
        .await
        .map_err(StoreError::database)?;
        Ok(HiddenSetupItems {
            items: names
                .iter()
                .filter_map(|name| SetupItem::parse(name))
                .collect(),
        })
    }
}
