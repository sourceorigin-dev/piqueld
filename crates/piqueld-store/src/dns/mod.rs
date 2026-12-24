//! DNS provider accounts set through the API: their names and settings, and
//! their credentials, encrypted with the secret master key.
use crate::integration::{IntegrationChange, Replacement, Sealed};
use crate::secrets::{Envelope, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError, new_id, now_ms};
use piqueld_core::api::{
    DnsCredentials, DnsProviderAccount, DnsProviderKind, DnsProviderName, DnsProviderRequest,
    OvhEndpoint,
};
use zeroize::Zeroizing;

/// A DNS provider change refused before anything is stored.
#[derive(Debug, thiserror::Error)]
pub enum DnsProviderError {
    /// Creating an account needs its credentials.
    #[error("a new DNS provider account needs its credentials")]
    CredentialsRequired,
    /// A credential was empty, or only whitespace.
    #[error("DNS provider credentials can't be empty")]
    CredentialEmpty,
}

/// A stored account with its credentials, which the daemon connects with.
pub struct StoredDnsProvider {
    /// Its unique name.
    pub name: DnsProviderName,
    /// Its credentials.
    pub credentials: DnsCredentials,
    /// piqueld manages routes' DNS records in its zones.
    pub manage_records: bool,
}

/// An account's credentials, without surrounding whitespace, and never
/// empty.
pub(crate) struct Credentials(DnsCredentials);

impl Credentials {
    /// Trims every credential of `credentials`, refusing an empty one.
    fn parse(credentials: DnsCredentials) -> Result<Self, DnsProviderError> {
        (credentials.trimmed())
            .map(Self)
            .ok_or(DnsProviderError::CredentialEmpty)
    }

    /// Where the credentials of the account `id` are encrypted.
    pub(crate) const fn sealed(id: &str) -> Sealed<'_> {
        Sealed {
            owner: SecretOwner::DnsProvider(id),
            field: "credentials",
        }
    }

    /// Encrypts them for the account `id` inside `change`.
    async fn encrypt(
        &self,
        store: &Store,
        change: &mut IntegrationChange<'_, '_>,
        id: &str,
    ) -> Result<Envelope, StoreError> {
        let json = Zeroizing::new(serde_json::to_vec(&self.0).map_err(StoreError::corrupt)?);
        Self::sealed(id).seal(store, &mut change.tx, &json).await
    }

    /// Decrypts the credentials of the account `id`.
    fn decrypt(store: &Store, id: &str, envelope: &Envelope) -> Result<DnsCredentials, StoreError> {
        let json = Self::sealed(id).open(store, envelope)?;
        serde_json::from_slice(&json).map_err(StoreError::corrupt)
    }
}

/// A stored account's row, without its credentials.
struct AccountRow {
    /// Its unique name.
    name: String,
    /// The API it speaks.
    kind: String,
    /// The API region of an OVH account.
    ovh_endpoint: Option<String>,
    /// 1 when piqueld manages routes' DNS records in its zones.
    manage_records: i64,
    /// When it was created, in Unix milliseconds.
    created_at_ms: i64,
    /// When it last changed, in Unix milliseconds.
    updated_at_ms: i64,
}

impl AccountRow {
    /// The account the row stores.
    fn decode(self) -> Result<DnsProviderAccount, StoreError> {
        let endpoint = (self.ovh_endpoint)
            .map(|endpoint| OvhEndpoint::parse(&endpoint).ok_or(StoreError::Corrupt))
            .transpose()?;
        Ok(DnsProviderAccount {
            name: DnsProviderName::parse(self.name).map_err(StoreError::corrupt)?,
            kind: DnsProviderKind::parse(&self.kind).ok_or(StoreError::Corrupt)?,
            endpoint,
            manage_records: self.manage_records != 0,
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
        })
    }
}

impl Store {
    /// Lists the stored accounts by name, without their credentials.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn dns_providers(&self) -> Result<Vec<DnsProviderAccount>, StoreError> {
        let rows = sqlx::query_as!(
            AccountRow,
            "SELECT name,kind,ovh_endpoint,manage_records,created_at_ms,updated_at_ms
            FROM dns_providers ORDER BY name"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?;
        rows.into_iter().map(AccountRow::decode).collect()
    }

    /// The stored accounts whose name `used` accepts, with their
    /// credentials, by name, for the daemon to connect with. The others
    /// aren't decrypted.
    ///
    /// # Errors
    /// Returns secret storage errors, such as a lost master key, or
    /// storage errors.
    pub async fn dns_provider_credentials(
        &self,
        used: impl Fn(&DnsProviderName) -> bool,
    ) -> Result<Vec<StoredDnsProvider>, StoreError> {
        let rows = sqlx::query!(
            "SELECT id AS \"id!\",name,manage_records,nonce,ciphertext
            FROM dns_providers ORDER BY name"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?;
        let mut accounts = Vec::new();
        for row in rows {
            let name = DnsProviderName::parse(row.name).map_err(StoreError::corrupt)?;
            if used(&name) {
                let envelope = Envelope {
                    nonce: row.nonce,
                    ciphertext: row.ciphertext,
                };
                accounts.push(StoredDnsProvider {
                    name,
                    credentials: Credentials::decrypt(self, &row.id, &envelope)?,
                    manage_records: row.manage_records != 0,
                });
            }
        }
        Ok(accounts)
    }

    /// Creates or changes the account `name`, which the author's actor
    /// needs `settings:manage` for, checked in the same transaction. A new
    /// account needs `request.credentials`; without them, an existing one
    /// keeps its own. Without `request.manage_records`, an existing account
    /// keeps its setting and a new one is off. Records a
    /// `dns_provider_changed` security event and the change in the audit
    /// trail, never the credentials.
    ///
    /// # Errors
    /// Returns refusal, [`DnsProviderError`], secret storage or database
    /// errors.
    pub async fn put_dns_provider(
        &self,
        author: impl Into<Author<'_>>,
        name: &DnsProviderName,
        request: DnsProviderRequest,
    ) -> Result<DnsProviderAccount, StoreError> {
        let credentials = request.credentials.map(Credentials::parse).transpose()?;
        let mut change = self.begin_integration_change(author).await?;
        let (id, verb) = self
            .write_dns_provider_row(
                &mut change,
                name,
                credentials,
                request.manage_records,
                now_ms(),
            )
            .await?;
        let account = sqlx::query_as!(
            AccountRow,
            "SELECT name,kind,ovh_endpoint,manage_records,created_at_ms,updated_at_ms
            FROM dns_providers WHERE id=?1",
            id,
        )
        .fetch_one(&mut *change.tx)
        .await
        .map_err(StoreError::database)?
        .decode()?;
        let message = format!("DNS provider {name} was {verb}");
        let records = if account.manage_records { "yes" } else { "no" };
        let audit = format!(
            "DNS provider {:?} {id} {verb}: kind {}; manage records {records}",
            name.as_str(),
            account.kind,
        );
        let event = SecurityEvent::DnsProviderChanged;
        change.commit(event, &message, &audit).await?;
        Ok(account)
    }

    /// Inserts or updates `name`'s row inside `change`, returning its row ID
    /// and the audit trail's word for the change.
    async fn write_dns_provider_row(
        &self,
        change: &mut IntegrationChange<'_, '_>,
        name: &DnsProviderName,
        credentials: Option<Credentials>,
        manage_records: Option<bool>,
        now: i64,
    ) -> Result<(String, &'static str), StoreError> {
        let name_str = name.as_str();
        let existing = sqlx::query!(
            "SELECT id AS \"id!\",manage_records FROM dns_providers WHERE name=?1",
            name_str,
        )
        .fetch_optional(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        let manage_records = manage_records
            .or(existing.as_ref().map(|row| row.manage_records != 0))
            .unwrap_or_default();
        let replacement =
            Replacement::decide(existing, credentials, DnsProviderError::CredentialsRequired)?;
        let verb = replacement.verb();
        let id = match replacement {
            Replacement::Create(credentials) => {
                let id = new_id("dns");
                let envelope = credentials.encrypt(self, change, &id).await?;
                let kind = credentials.0.kind().as_str();
                let endpoint = credentials.0.endpoint().map(OvhEndpoint::as_str);
                sqlx::query!(
                    "INSERT INTO dns_providers(id,name,kind,ovh_endpoint,manage_records,nonce,ciphertext,created_at_ms,updated_at_ms)
                    VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?8)",
                    id,
                    name_str,
                    kind,
                    endpoint,
                    manage_records,
                    envelope.nonce,
                    envelope.ciphertext,
                    now,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
                id
            }
            Replacement::Replace(row, credentials) => {
                let envelope = credentials.encrypt(self, change, &row.id).await?;
                let kind = credentials.0.kind().as_str();
                let endpoint = credentials.0.endpoint().map(OvhEndpoint::as_str);
                sqlx::query!(
                    "UPDATE dns_providers
                    SET kind=?1,ovh_endpoint=?2,manage_records=?3,nonce=?4,ciphertext=?5,updated_at_ms=?6
                    WHERE id=?7",
                    kind,
                    endpoint,
                    manage_records,
                    envelope.nonce,
                    envelope.ciphertext,
                    now,
                    row.id,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
                row.id
            }
            Replacement::Keep(row) => {
                sqlx::query!(
                    "UPDATE dns_providers SET manage_records=?1,updated_at_ms=?2 WHERE id=?3",
                    manage_records,
                    now,
                    row.id,
                )
                .execute(&mut *change.tx)
                .await
                .map_err(StoreError::database)?;
                row.id
            }
        };
        Ok((id, verb))
    }

    /// Deletes the account `name`, which the author's actor needs
    /// `settings:manage` for. Records a `dns_provider_changed` security
    /// event and the deletion in the audit trail.
    ///
    /// # Errors
    /// Returns refusal, absence or database errors.
    pub async fn delete_dns_provider(
        &self,
        author: impl Into<Author<'_>>,
        name: &DnsProviderName,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let name_str = name.as_str();
        let id = sqlx::query_scalar!(
            "SELECT id AS \"id!\" FROM dns_providers WHERE name=?1",
            name_str,
        )
        .fetch_optional(&mut *change.tx)
        .await
        .map_err(StoreError::database)?
        .ok_or(StoreError::NotFound)?;
        sqlx::query!("DELETE FROM dns_providers WHERE id=?1", id)
            .execute(&mut *change.tx)
            .await
            .map_err(StoreError::database)?;
        let message = format!("DNS provider {name} was deleted");
        let audit = format!("DNS provider {:?} {id} deleted", name.as_str());
        let event = SecurityEvent::DnsProviderChanged;
        change.commit(event, &message, &audit).await
    }
}

#[cfg(test)]
mod tests;
