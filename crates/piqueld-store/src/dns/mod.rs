//! DNS provider accounts set through the API: their names and settings, and
//! their credentials, encrypted with the secret master key.
use crate::secrets::{Envelope, SecretCipher, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError, new_id, now_ms};
use piqueld_core::access::{GlobalPermission, Permission};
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
struct Credentials(DnsCredentials);

impl Credentials {
    /// The field the credentials are encrypted as.
    const FIELD: &str = "credentials";

    /// Trims every credential of `credentials`, refusing an empty one.
    fn parse(mut credentials: DnsCredentials) -> Result<Self, DnsProviderError> {
        let fields = match &mut credentials {
            DnsCredentials::Cloudflare { api_token } => vec![api_token],
            DnsCredentials::Ovh {
                application_key,
                application_secret,
                consumer_key,
                ..
            } => vec![application_key, application_secret, consumer_key],
        };
        for field in fields {
            let trimmed = field.trim();
            if trimmed.is_empty() {
                return Err(DnsProviderError::CredentialEmpty);
            }
            *field = trimmed.to_owned();
        }
        Ok(Self(credentials))
    }

    /// Encrypts them for the account `id`.
    fn encrypt(&self, cipher: &SecretCipher, id: &str) -> Result<Envelope, StoreError> {
        let json = Zeroizing::new(serde_json::to_vec(&self.0).map_err(StoreError::corrupt)?);
        cipher
            .encrypt(SecretOwner::DnsProvider(id), Self::FIELD, 1, &json)
            .map_err(StoreError::secret)
    }

    /// Decrypts the credentials of the account `id`.
    fn decrypt(store: &Store, id: &str, envelope: &Envelope) -> Result<DnsCredentials, StoreError> {
        let json = store.decrypt(SecretOwner::DnsProvider(id), Self::FIELD, 1, envelope)?;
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

/// The permission every account change needs.
const MANAGE: Permission = Permission::Global(GlobalPermission::SettingsManage);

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

    /// Every stored account with its credentials, by name, for the daemon
    /// to connect with.
    ///
    /// # Errors
    /// Returns secret storage errors, such as a lost master key, or
    /// storage errors.
    pub async fn dns_provider_credentials(&self) -> Result<Vec<StoredDnsProvider>, StoreError> {
        let rows = sqlx::query!(
            "SELECT id AS \"id!\",name,manage_records,nonce,ciphertext
            FROM dns_providers ORDER BY name"
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?;
        rows.into_iter()
            .map(|row| {
                let envelope = Envelope {
                    nonce: row.nonce,
                    ciphertext: row.ciphertext,
                };
                Ok(StoredDnsProvider {
                    name: DnsProviderName::parse(row.name).map_err(StoreError::corrupt)?,
                    credentials: Credentials::decrypt(self, &row.id, &envelope)?,
                    manage_records: row.manage_records != 0,
                })
            })
            .collect()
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
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let (id, change) = self
            .write_dns_provider_row(&mut tx, name, credentials, request.manage_records, now_ms())
            .await?;
        let account = sqlx::query_as!(
            AccountRow,
            "SELECT name,kind,ovh_endpoint,manage_records,created_at_ms,updated_at_ms
            FROM dns_providers WHERE id=?1",
            id,
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .decode()?;
        let message = format!("DNS provider {name} was {change}");
        let attribution = actor.attribution();
        let event = SecurityEvent::DnsProviderChanged;
        Self::security_event_on(&mut tx, event, None, &message, attribution).await?;
        let records = if account.manage_records { "yes" } else { "no" };
        let change = format!(
            "DNS provider {:?} {id} {change}: kind {}; manage records {records}",
            name.as_str(),
            account.kind,
        );
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(account)
    }

    /// Inserts or updates `name`'s row inside `tx`, returning its row ID and a
    /// short description of the change for the audit log.
    async fn write_dns_provider_row(
        &self,
        tx: &mut crate::WriteTransaction<'_>,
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
        .fetch_optional(&mut **tx)
        .await
        .map_err(StoreError::database)?;
        let manage_records = manage_records
            .or(existing.as_ref().map(|row| row.manage_records != 0))
            .unwrap_or_default();
        match (existing, credentials) {
            (None, None) => Err(DnsProviderError::CredentialsRequired.into()),
            (None, Some(credentials)) => {
                let id = new_id("dns");
                let envelope = credentials.encrypt(&self.verified_secret_cipher(tx).await?, &id)?;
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
                .execute(&mut **tx)
                .await
                .map_err(StoreError::database)?;
                Ok((id, "created"))
            }
            (Some(row), Some(credentials)) => {
                let envelope =
                    credentials.encrypt(&self.verified_secret_cipher(tx).await?, &row.id)?;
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
                .execute(&mut **tx)
                .await
                .map_err(StoreError::database)?;
                Ok((row.id, "changed with new credentials"))
            }
            (Some(row), None) => {
                sqlx::query!(
                    "UPDATE dns_providers SET manage_records=?1,updated_at_ms=?2 WHERE id=?3",
                    manage_records,
                    now,
                    row.id,
                )
                .execute(&mut **tx)
                .await
                .map_err(StoreError::database)?;
                Ok((row.id, "changed"))
            }
        }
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
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        actor.require_on(&mut tx, MANAGE, None).await?;
        let name_str = name.as_str();
        let id = sqlx::query_scalar!(
            "SELECT id AS \"id!\" FROM dns_providers WHERE name=?1",
            name_str,
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .ok_or(StoreError::NotFound)?;
        sqlx::query!("DELETE FROM dns_providers WHERE id=?1", id)
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let message = format!("DNS provider {name} was deleted");
        let attribution = actor.attribution();
        let event = SecurityEvent::DnsProviderChanged;
        Self::security_event_on(&mut tx, event, None, &message, attribution).await?;
        let change = format!("DNS provider {:?} {id} deleted", name.as_str());
        author
            .commit_recorded(tx, Some(&change), (None, None))
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
