//! What every stored integration shares: a change needs `settings:manage`
//! and records a security event and an audit entry, and its credentials are
//! write-only, encrypted with the secret master key.
use crate::secrets::{Envelope, SecretCipher, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError, WriteTransaction};
use piqueld_core::access::{GlobalPermission, Permission};
use sqlx::{Sqlite, query::Query, sqlite::SqliteArguments};
use zeroize::Zeroizing;

/// The permission every integration change needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);

/// An integration change in progress: a write transaction in which the
/// author's actor holds `settings:manage`. Start one with
/// [`Store::begin_integration_change`], write through `tx` or
/// [`Self::delete`], and end it with [`Self::commit`]; dropping it rolls the
/// change back.
pub(crate) struct IntegrationChange<'s, 'a> {
    /// The transaction the change writes in.
    pub(crate) tx: WriteTransaction<'s>,
    /// Who changes it.
    author: Author<'a>,
}

impl IntegrationChange<'_, '_> {
    /// Runs `query`, a `DELETE` statement, in the change's transaction.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when it deletes none, or database errors.
    pub(crate) async fn delete<'q>(
        &mut self,
        query: Query<'q, Sqlite, SqliteArguments<'q>>,
    ) -> Result<(), StoreError> {
        let deleted = (query.execute(&mut *self.tx).await)
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    /// Records `event` with `message`, and `change` in the audit trail, then
    /// commits. `message` and `change` must not hold a credential.
    ///
    /// # Errors
    /// Returns database errors.
    pub(crate) async fn commit(
        mut self,
        event: SecurityEvent,
        message: &str,
        change: &str,
    ) -> Result<(), StoreError> {
        let attribution = self.author.actor.attribution();
        Store::security_event_on(&mut self.tx, event, None, message, attribution).await?;
        (self.author)
            .commit_recorded(self.tx, Some(change), (None, None))
            .await
    }
}

/// How a change treats an integration row's write-only credentials, given
/// the row `R` it finds, if any, and the credentials `C` the request
/// carries, if any.
pub(crate) enum Replacement<R, C> {
    /// No row yet: create one with these credentials.
    Create(C),
    /// Replace the row's credentials with these.
    Replace(R, C),
    /// Keep the row's credentials, changing only its other settings.
    Keep(R),
}

impl<R, C> Replacement<R, C> {
    /// Decides from the `existing` row and the request's `credentials`.
    ///
    /// # Errors
    /// `required` when there is no row and no credentials to create one.
    pub(crate) fn decide(
        existing: Option<R>,
        credentials: Option<C>,
        required: impl Into<StoreError>,
    ) -> Result<Self, StoreError> {
        match (existing, credentials) {
            (None, None) => Err(required.into()),
            (None, Some(credentials)) => Ok(Self::Create(credentials)),
            (Some(row), Some(credentials)) => Ok(Self::Replace(row, credentials)),
            (Some(row), None) => Ok(Self::Keep(row)),
        }
    }

    /// The audit trail's word for the change.
    pub(crate) const fn verb(&self) -> &'static str {
        match self {
            Self::Create(_) => "created",
            Self::Replace(..) => "changed with new credentials",
            Self::Keep(_) => "changed",
        }
    }
}

/// Where a stored credential is encrypted: its owner and field.
/// The encryption context binds both, so a ciphertext can't move to another
/// row or field.
pub(crate) struct Sealed<'a> {
    /// The row it belongs to.
    pub(crate) owner: SecretOwner<'a>,
    /// The field it is encrypted as.
    pub(crate) field: &'static str,
}

impl Sealed<'_> {
    /// Encrypts `plaintext` inside `tx`, with the master key the database
    /// was encrypted with.
    ///
    /// # Errors
    /// Returns secret storage errors, such as a lost master key.
    pub(crate) async fn seal(
        &self,
        store: &Store,
        tx: &mut WriteTransaction<'_>,
        plaintext: &[u8],
    ) -> Result<Envelope, StoreError> {
        (store.verified_secret_cipher(tx).await?)
            .encrypt(self.owner, self.field, 1, plaintext)
            .map_err(StoreError::secret)
    }

    /// Whether `cipher` decrypts `envelope`, for checking a master key.
    pub(crate) fn opens(&self, cipher: &SecretCipher, envelope: &Envelope) -> bool {
        cipher.decrypt(self.owner, self.field, 1, envelope).is_ok()
    }

    /// Decrypts `envelope`.
    ///
    /// # Errors
    /// Returns secret storage errors, such as a lost master key.
    pub(crate) fn open(
        &self,
        store: &Store,
        envelope: &Envelope,
    ) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        store.decrypt(self.owner, self.field, 1, envelope)
    }

    /// Decrypts `envelope`, which holds text.
    ///
    /// # Errors
    /// Returns the errors of [`Self::open`], or [`StoreError::CorruptSource`]
    /// when the plaintext isn't UTF-8.
    pub(crate) fn open_text(
        &self,
        store: &Store,
        envelope: &Envelope,
    ) -> Result<Zeroizing<String>, StoreError> {
        let bytes = self.open(store, envelope)?;
        let text = std::str::from_utf8(&bytes).map_err(StoreError::corrupt)?;
        Ok(Zeroizing::new(text.to_owned()))
    }
}

impl Store {
    /// Starts a change to an integration in an immediate transaction, which
    /// holds the database's write lock until the change commits or drops.
    /// Refused unless the author's actor holds `settings:manage`, checked in
    /// that transaction.
    ///
    /// # Errors
    /// Returns refusal or database errors.
    pub(crate) async fn begin_integration_change<'a>(
        &self,
        author: impl Into<Author<'a>>,
    ) -> Result<IntegrationChange<'_, 'a>, StoreError> {
        let author = author.into();
        let mut tx = self.begin_immediate().await?;
        author.actor.require_on(&mut tx, MANAGE, None).await?;
        Ok(IntegrationChange { tx, author })
    }
}
