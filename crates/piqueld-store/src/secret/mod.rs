//! Encrypted secret values and durable deployment version pins.
//!
//! Generated secrets belong to one environment. Manually set secrets live in
//! their application's store (see `stored`), and each environment that mounts
//! one gets its own Docker secret per version.
mod deletion;
pub use deletion::SecretDeletion;
mod collection;
mod key;
pub use key::CommittedRecovery;
mod stored;
pub use stored::SecretPrecondition;

use super::{
    Attribution, EnvironmentId, NormalizedApplication, Operation, Store, StoreError, new_id, now_ms,
};
use crate::secrets::{Envelope, Generate, SecretCipher, SecretError, SecretOwner};
use piqueld_core::EventKind;
use piqueld_core::{
    ApplicationId,
    api::SecretMetadata,
    manifest::{SecretDeclaration, SecretSource},
};
use sqlx::SqliteConnection;
use std::collections::BTreeMap;
use zeroize::Zeroizing;

/// Why a secret could not be stored, read or mounted.
#[derive(Debug, thiserror::Error)]
pub enum SecretFailure {
    /// Secret ciphertext or its master key could not be used.
    #[error("secret storage is unavailable")]
    Source(#[source] SecretError),
    /// Required values were discarded during lost-key recovery.
    #[error(
        "secret values unavailable: {names}; supply replacement values and start a new deployment"
    )]
    Unavailable {
        /// Logical names only, never values.
        names: String,
    },
    /// Mounted secrets have no value: neither stored in the application's
    /// store nor generated.
    #[error(
        "secret values missing: {names}; store them with `piquelctl app secret` or declare them in spec.secrets, then deploy again"
    )]
    Missing {
        /// Logical names only, never values.
        names: String,
    },
    /// An environment mounts a stored secret whose access list excludes it.
    #[error("environment {environment} may not mount secret {secret}: its access list excludes it")]
    AccessDenied {
        /// Environment being deployed or planned.
        environment: piqueld_core::EnvironmentName,
        /// Logical secret name.
        secret: String,
    },
    /// Lost-key recovery was requested, but the current key still works.
    #[error("the secret master key still works; recovery would discard values needlessly")]
    KeyUsable,
    /// Saved configuration or a retained deployment still refers to the secret.
    #[error("secret is still referenced by application configuration or deployment")]
    Referenced,
    /// Runtime cleanup is pending and may already have removed some versions.
    #[error("secret deletion is in progress; retry deletion to finish cleanup")]
    Deleting,
    /// The secret's access changed since the caller read it.
    #[error("the secret's access changed since it was read")]
    AccessConflict,
    /// A store holds a bounded number of secrets and retained ciphertext,
    /// without evicting deployment pins.
    #[error(
        "secret storage quota exceeded ({MAX_SECRETS} secrets, {MAX_SECRET_VERSIONS} versions or {mib} MiB per environment or application store); delete unused secrets to free space",
        mib = MAX_SECRET_BYTES / (1024 * 1024)
    )]
    Quota,
    /// A secret changed after the caller inspected its metadata.
    #[error("secret generation changed: expected {expected}, actual {actual}")]
    VersionConflict {
        /// Version supplied by the caller.
        expected: i64,
        /// Current logical secret version.
        actual: i64,
    },
}

/// The most secrets one store holds.
const MAX_SECRETS: i64 = 100;
/// The most available versions one store retains.
const MAX_SECRET_VERSIONS: i64 = 1000;
/// The most ciphertext bytes one store retains.
const MAX_SECRET_BYTES: i64 = 100 * 1024 * 1024;

/// What a secret check or event concerns: an application, whose store all
/// its environments share, or one environment.
#[derive(Clone, Copy)]
pub(crate) enum SecretScope<'a> {
    /// An application and every environment of it.
    Application(&'a ApplicationId),
    /// One environment.
    Environment(&'a EnvironmentId),
}

/// A value generated for a declared secret, not stored yet, and the
/// generation it replaces (zero for none).
#[derive(Clone)]
pub struct GeneratedSecret {
    /// Secret name.
    name: String,
    /// Generation of the value it replaces; zero for none.
    expected: i64,
    /// The generated value.
    value: Zeroizing<Vec<u8>>,
}

/// Names the secret, never its value.
impl std::fmt::Debug for GeneratedSecret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GeneratedSecret")
            .field("name", &self.name)
            .field("expected", &self.expected)
            .finish_non_exhaustive()
    }
}

impl GeneratedSecret {
    /// The outcome of storing a generated value: a value set concurrently
    /// wins over it, so losing that race is no error.
    fn stored(result: Result<SecretMetadata, StoreError>) -> Result<(), StoreError> {
        match result {
            Ok(_) | Err(StoreError::Secret(SecretFailure::VersionConflict { .. })) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Store {
    /// Permission for storing and deleting secret values.
    const SECRETS_WRITE: piqueld_core::access::AppPermission =
        piqueld_core::access::AppPermission::SecretsWrite;

    /// Message of the `secret_deleted` event either store records.
    const SECRET_DELETED: &str = "Deleted secret and its runtime versions";

    /// Lists an environment's generated secrets without accessing the master
    /// key or decrypting values.
    /// # Errors
    /// Returns environment absence or database errors.
    pub async fn secrets(
        &self,
        environment: &EnvironmentId,
    ) -> Result<Vec<SecretMetadata>, StoreError> {
        self.get(environment).await?;
        let id = environment.as_str();
        let rows=sqlx::query!("SELECT s.name,s.generation,s.updated_at_ms,s.deletion_id,v.available FROM environment_secrets s JOIN secret_versions v USING(environment_id,name,generation) WHERE s.environment_id=?1 ORDER BY s.name",id).fetch_all(&self.pool).await.map_err(StoreError::database)?;
        Ok(rows
            .into_iter()
            .map(|r| SecretMetadata {
                name: r.name,
                generation: r.generation,
                updated_at_ms: r.updated_at_ms,
                deleting: r.deletion_id.is_some(),
                unavailable: r.available == 0,
            })
            .collect())
    }

    /// Stores a value for an environment's secret, like
    /// [`Self::regenerate_secret`], but takes the value and needs no
    /// declaration. For tests.
    ///
    /// # Errors
    /// Returns invalid input, refusal, version conflict, key or database errors.
    #[cfg(any(test, feature = "testing"))]
    pub async fn put_secret(
        &self,
        author: impl Into<super::Author<'_>>,
        environment: &EnvironmentId,
        name: &str,
        expected: i64,
        value: Vec<u8>,
    ) -> Result<SecretMetadata, StoreError> {
        self.write_secret(author.into(), environment, name, expected, value)
            .await
    }

    /// Stores a value for an environment's generated secret. `expected` is the
    /// current generation (zero to create). The value is encrypted into a new
    /// immutable version with its own Swarm secret name (`piqueld-secret-<uuid>`),
    /// subject to per-environment quotas. Rejected while the environment or the
    /// secret is being deleted. The author's actor needs `secrets:write` on the
    /// environment's application, checked in the transaction, which records the
    /// change (never the value).
    ///
    /// # Errors
    /// Returns invalid input, refusal, version conflict, key or database errors.
    async fn write_secret(
        &self,
        author: super::Author<'_>,
        environment: &EnvironmentId,
        name: &str,
        expected: i64,
        value: Vec<u8>,
    ) -> Result<SecretMetadata, StoreError> {
        let value = Zeroizing::new(value);
        let mut tx = self.begin_immediate().await?;
        let metadata = self
            .put_secret_on(&mut tx, author.actor, environment, name, expected, &value)
            .await?;
        let change = format!("secret {name:?} generation {}", metadata.generation);
        let target = (None, Some(environment.as_str()));
        author.commit_recorded(tx, Some(&change), target).await?;
        Ok(metadata)
    }

    /// [`Self::write_secret`] in an existing write transaction.
    pub(super) async fn put_secret_on(
        &self,
        tx: &mut SqliteConnection,
        actor: super::Actor<'_>,
        environment: &EnvironmentId,
        name: &str,
        expected: i64,
        value: &[u8],
    ) -> Result<SecretMetadata, StoreError> {
        Self::check_secret_write(name, value, expected)?;
        let current = Self::existing_environment_on(tx, environment).await?;
        if current.delete_intent() {
            return Err(StoreError::Busy);
        }
        let id = environment.as_str();
        actor
            .require_on_environment(tx, Self::SECRETS_WRITE, environment)
            .await?;
        let existing = sqlx::query!(
            "SELECT generation,deletion_id FROM environment_secrets WHERE environment_id=?1 AND name=?2", id, name
        ).fetch_optional(&mut *tx).await.map_err(StoreError::database)?;
        let generation = Self::next_secret_generation(
            existing.map(|row| (row.generation, row.deletion_id.is_some())),
            expected,
        )?;
        if generation == 1 {
            let count = sqlx::query_scalar!(
                "SELECT COUNT(*) FROM environment_secrets WHERE environment_id=?1",
                id
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(StoreError::database)?;
            if count >= MAX_SECRETS {
                return Err(StoreError::Secret(SecretFailure::Quota));
            }
        }
        let usage = sqlx::query!("SELECT COUNT(*) AS versions, COALESCE(SUM(length(ciphertext)),0) AS bytes FROM secret_versions WHERE environment_id=?1 AND available=1",id)
            .fetch_one(&mut *tx).await.map_err(StoreError::database)?;
        Self::check_secret_quota(usage.versions, usage.bytes, value.len())?;
        let cipher = self.verified_secret_cipher(tx).await?;
        let envelope = cipher
            .encrypt(
                SecretOwner::Environment(environment),
                name,
                generation,
                value,
            )
            .map_err(StoreError::secret)?;
        let now = now_ms();
        let swarm_name = new_id("piqueld-secret");
        sqlx::query!("INSERT INTO environment_secrets(environment_id,name,generation,updated_at_ms) VALUES(?1,?2,?3,?4) ON CONFLICT(environment_id,name) DO UPDATE SET generation=excluded.generation,updated_at_ms=excluded.updated_at_ms",id,name,generation,now).execute(&mut *tx).await.map_err(StoreError::database)?;
        sqlx::query!("INSERT INTO secret_versions(environment_id,name,generation,swarm_name,nonce,ciphertext) VALUES(?1,?2,?3,?4,?5,?6)",id,name,generation,swarm_name,envelope.nonce,envelope.ciphertext).execute(&mut *tx).await.map_err(StoreError::database)?;
        let (scope, by) = (SecretScope::Environment(environment), actor.attribution());
        let message = format!("Stored secret version {generation}");
        Self::secret_event_on(tx, scope, (EventKind::SecretSaved, &message, name), by, now).await?;
        Ok(SecretMetadata {
            name: name.into(),
            generation,
            updated_at_ms: now,
            deleting: false,
            unavailable: false,
        })
    }
    /// Records a `kind` event about secret `name` of `scope`, caused by `by`.
    /// History records the logical name and version, never the value.
    pub(super) async fn secret_event_on(
        connection: &mut SqliteConnection,
        scope: SecretScope<'_>,
        (kind, message, name): (EventKind, &str, &str),
        by: Attribution<'_>,
        now: i64,
    ) -> Result<(), StoreError> {
        let operator = by.operator_uid();
        let kind = kind.as_str();
        match scope {
            SecretScope::Application(id) => {
                let id = id.as_str();
                sqlx::query!("INSERT INTO events(application_id,kind,message,resource,created_at_ms,actor_user_id,actor_credential_id,actor_operator_uid) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",id,kind,message,name,now,by.user_id,by.credential_id,operator)
                    .execute(connection).await
            }
            SecretScope::Environment(id) => {
                let id = id.as_str();
                sqlx::query!("INSERT INTO events(application_id,environment_id,kind,message,resource,created_at_ms,actor_user_id,actor_credential_id,actor_operator_uid) VALUES((SELECT application_id FROM environments WHERE id=?1),?1,?2,?3,?4,?5,?6,?7,?8)",id,kind,message,name,now,by.user_id,by.credential_id,operator)
                    .execute(connection).await
            }
        }
        .map_err(StoreError::database)?;
        Ok(())
    }

    /// Validates a value written to either store, and the caller's expected generation.
    fn check_secret_write(name: &str, value: &[u8], expected: i64) -> Result<(), StoreError> {
        if !piqueld_core::resource::valid_logical_name(name)
            || value.is_empty()
            || value.len() > piqueld_core::api::MAX_SECRET_VALUE_BYTES
            || expected < 0
        {
            return Err(StoreError::InvalidInput);
        }
        Ok(())
    }
    /// Optimistic concurrency check against the secret's current generation.
    fn secret_version_matches(expected: i64, actual: i64) -> Result<(), StoreError> {
        if expected == actual {
            Ok(())
        } else {
            Err(StoreError::Secret(SecretFailure::VersionConflict {
                expected,
                actual,
            }))
        }
    }

    /// The generation a write to a secret creates, given its `existing`
    /// generation and whether it is being deleted (none for a new secret,
    /// generation 1), after checking the caller's `expected` generation.
    fn next_secret_generation(
        existing: Option<(i64, bool)>,
        expected: i64,
    ) -> Result<i64, StoreError> {
        let (current, deleting) = existing.unwrap_or_default();
        if deleting {
            return Err(StoreError::Secret(SecretFailure::Deleting));
        }
        Self::secret_version_matches(expected, current)?;
        current.checked_add(1).ok_or(StoreError::InvalidInput)
    }

    /// Generates, without storing them, values for declared secrets that a
    /// service mounts and that have none in the environment, or only one key
    /// recovery discarded (which has no value left to keep); unmounted
    /// declarations wait until a service needs them. A generated value that
    /// still exists is never replaced, so deploys never rotate it, and
    /// neither is one being deleted. Runs outside the writer lock: RSA
    /// generation takes time.
    ///
    /// # Errors
    /// Returns `SecretFailure::Source` when generation fails, or database errors.
    pub async fn generated_secrets(
        &self,
        id: &EnvironmentId,
        app: &NormalizedApplication,
    ) -> Result<Vec<GeneratedSecret>, StoreError> {
        let id_str = id.as_str();
        let existing = sqlx::query!(
            r#"SELECT s.name,s.generation,v.available OR s.deletion_id IS NOT NULL AS "kept!: bool" FROM environment_secrets s JOIN secret_versions v USING(environment_id,name,generation) WHERE s.environment_id=?1"#,
            id_str
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)?
        .into_iter()
        .map(|row| (row.name, (row.generation, row.kept)))
        .collect::<BTreeMap<_, _>>();
        let mounted = app.spec().mounted_secret_names();
        let mut generated = Vec::new();
        for secret in &app.spec().secrets {
            if !mounted.contains(secret.name.as_str()) {
                continue;
            }
            let expected = match existing.get(&secret.name) {
                Some((_, true)) => continue,
                Some((generation, false)) => *generation,
                None => 0,
            };
            generated.push(GeneratedSecret {
                name: secret.name.clone(),
                expected,
                value: Zeroizing::new(Self::generate_value(secret).await?),
            });
        }
        Ok(generated)
    }

    /// Generates a value for `secret` off the async runtime: RSA generation
    /// takes time.
    async fn generate_value(secret: &SecretDeclaration) -> Result<Vec<u8>, StoreError> {
        let generator = secret.generate.clone();
        let mut value = tokio::task::spawn_blocking(move || generator.generate())
            .await
            .map_err(SecretError::Task)
            .and_then(|value| value)
            .map_err(|source| SecretError::Generating {
                name: secret.name.clone(),
                source: Box::new(source),
            })
            .map_err(StoreError::secret)?;
        Ok(std::mem::take(&mut *value))
    }

    /// Generates a new version of an environment's generated secret from its
    /// declaration in the manifest the environment deploys, to rotate it or to replace a value
    /// discarded by key recovery. Running deployments keep their pinned
    /// versions; the next deployment uses the new one. `expected` is the
    /// current generation. The author's actor needs `secrets:write` on the
    /// environment's application.
    ///
    /// # Errors
    /// Returns `NotFound` when the environment's manifest declares no such secret, and
    /// refusal, version conflict, quota, key or database errors.
    pub async fn regenerate_secret(
        &self,
        author: impl Into<super::Author<'_>>,
        id: &EnvironmentId,
        name: &str,
        expected: i64,
    ) -> Result<SecretMetadata, StoreError> {
        let environment = self.get(id).await?;
        let secret = environment
            .manifest()
            .and_then(|manifest| {
                manifest
                    .spec()
                    .secrets
                    .iter()
                    .find(|secret| secret.name == name)
            })
            .ok_or(StoreError::NotFound)?;
        let value = Self::generate_value(secret).await?;
        self.write_secret(author.into(), id, name, expected, value)
            .await
    }

    /// Generates values for mounted declared secrets that have none (see
    /// `generated_secrets`), then stores them and pins the secret versions a
    /// deployment uses in one transaction; see `pin_secrets_on`.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn pin_secrets(
        &self,
        operation: &Operation,
        app: &NormalizedApplication,
    ) -> Result<BTreeMap<String, String>, StoreError> {
        let generated = self
            .generated_secrets(&operation.environment_id, app)
            .await?;
        let mut tx = self.begin_immediate().await?;
        let pins = self
            .pin_secrets_on(&mut tx, operation, app, &generated)
            .await?;
        tx.commit().await.map_err(StoreError::database)?;
        Ok(pins)
    }
    /// Returns the logical-to-Swarm secret names a deployment operation uses,
    /// first storing the `generated` values it needs (see `generated_secrets`);
    /// a value set concurrently wins. The first call checks the environment may
    /// mount every stored secret (see `check_secret_access_on`), then pins the
    /// current generation of every referenced secret, so retries deploy the
    /// same versions; later calls reuse the pins. Fails if referenced secrets
    /// have no value (`SecretFailure::Missing`, naming them), are being
    /// deleted, or had their value discarded by key recovery.
    pub(super) async fn pin_secrets_on(
        &self,
        tx: &mut SqliteConnection,
        operation: &Operation,
        app: &NormalizedApplication,
        generated: &[GeneratedSecret],
    ) -> Result<BTreeMap<String, String>, StoreError> {
        for secret in generated {
            let daemon = super::Actor::Daemon;
            let stored = self
                .put_secret_on(
                    tx,
                    daemon,
                    &operation.environment_id,
                    &secret.name,
                    secret.expected,
                    &secret.value,
                )
                .await;
            GeneratedSecret::stored(stored)?;
        }
        Self::check_secret_references(
            tx,
            &app.spec().mounted_secret_names(),
            SecretScope::Environment(&operation.environment_id),
        )
        .await?;
        let environment_id = &operation.environment_id;
        let (operation, id) = (operation.id.as_str(), environment_id.as_str());
        let prepared = sqlx::query_scalar!(
            "SELECT operation_id FROM deployment_secrets_prepared WHERE operation_id=?1",
            operation
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .is_some();
        if !prepared {
            let environment = Self::existing_environment_on(tx, environment_id).await?;
            Self::check_secret_access_on(tx, &environment.environment, app).await?;
            let application = environment.environment.application_id.as_str();
            let mut missing = Vec::new();
            for (name, source) in app.spec().mounted_secrets() {
                let changed = match source {
                    SecretSource::Generated => sqlx::query!("INSERT INTO deployment_secret_pins(operation_id,environment_id,name,generation) SELECT ?1,environment_id,name,generation FROM environment_secrets WHERE environment_id=?2 AND name=?3",operation,id,name).execute(&mut *tx).await,
                    SecretSource::Stored => {
                        let swarm_name = new_id("piqueld-secret");
                        sqlx::query!("INSERT OR IGNORE INTO application_secret_copies(environment_id,application_id,name,generation,swarm_name) SELECT ?1,application_id,name,generation,?4 FROM application_secrets WHERE application_id=?2 AND name=?3",id,application,name,swarm_name).execute(&mut *tx).await.map_err(StoreError::database)?;
                        sqlx::query!("INSERT INTO deployment_stored_secret_pins(operation_id,environment_id,name,generation) SELECT ?1,?2,name,generation FROM application_secrets WHERE application_id=?3 AND name=?4",operation,id,application,name).execute(&mut *tx).await
                    }
                }
                .map_err(StoreError::database)?
                .rows_affected();
                if changed != 1 {
                    missing.push(name);
                }
            }
            if !missing.is_empty() {
                return Err(StoreError::Secret(SecretFailure::Missing {
                    names: missing.join(", "),
                }));
            }
            sqlx::query!(
                "INSERT INTO deployment_secrets_prepared(operation_id) VALUES(?1)",
                operation
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        }
        let pinned = Self::pinned_secrets_on(tx, operation).await?;
        let unavailable = pinned
            .iter()
            .filter(|(_, (_, available))| !available)
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>();
        if !unavailable.is_empty() {
            return Err(StoreError::Secret(SecretFailure::Unavailable {
                names: unavailable.join(", "),
            }));
        }
        Ok(pinned
            .into_iter()
            .map(|(name, (swarm_name, _))| (name, swarm_name))
            .collect())
    }

    /// The secret versions deployment `operation` pinned, by logical name:
    /// each one's Swarm secret name, and whether its value is still available.
    async fn pinned_secrets_on(
        tx: &mut SqliteConnection,
        operation: &str,
    ) -> Result<BTreeMap<String, (String, bool)>, StoreError> {
        let rows=sqlx::query!(r#"SELECT p.name AS "name!",v.swarm_name AS "swarm_name!",v.available AS "available!" FROM deployment_secret_pins p JOIN secret_versions v USING(environment_id,name,generation) WHERE p.operation_id=?1
            UNION ALL SELECT p.name,c.swarm_name,v.available FROM deployment_stored_secret_pins p JOIN application_secret_copies c USING(environment_id,name,generation) JOIN application_secret_versions v ON v.application_id=c.application_id AND v.name=c.name AND v.generation=c.generation WHERE p.operation_id=?1"#,operation).fetch_all(&mut *tx).await.map_err(StoreError::database)?;
        Ok(rows
            .into_iter()
            .map(|r| (r.name, (r.swarm_name, r.available != 0)))
            .collect())
    }

    /// Pins for `operation`, restoring deployment `restored`, the secret
    /// versions `restored` pinned, which its target mounts as `names`
    /// (logical to Swarm secret names). Never pins a newer version: fails
    /// with `restore_secrets_unavailable`, naming them, when versions were
    /// deleted since or their values discarded by key recovery, and with
    /// `secret_deleting` while one is being deleted.
    pub(super) async fn restore_secret_pins_on(
        tx: &mut SqliteConnection,
        operation: &Operation,
        restored: &str,
        names: &BTreeMap<String, String>,
    ) -> Result<(), StoreError> {
        Self::check_secret_references(
            tx,
            &names.keys().map(String::as_str).collect(),
            SecretScope::Environment(&operation.environment_id),
        )
        .await?;
        let id = operation.id.as_str();
        sqlx::query!("INSERT INTO deployment_secret_pins(operation_id,environment_id,name,generation) SELECT ?1,environment_id,name,generation FROM deployment_secret_pins WHERE operation_id=?2",id,restored)
            .execute(&mut *tx).await.map_err(StoreError::database)?;
        sqlx::query!("INSERT INTO deployment_stored_secret_pins(operation_id,environment_id,name,generation) SELECT ?1,environment_id,name,generation FROM deployment_stored_secret_pins WHERE operation_id=?2",id,restored)
            .execute(&mut *tx).await.map_err(StoreError::database)?;
        sqlx::query!(
            "INSERT INTO deployment_secrets_prepared(operation_id) VALUES(?1)",
            id
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let pinned = Self::pinned_secrets_on(tx, id).await?;
        let gone = names
            .iter()
            .filter(|(name, swarm_name)| {
                !matches!(pinned.get(*name), Some((pinned, true)) if pinned == *swarm_name)
            })
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        if !gone.is_empty() {
            return Err(super::RestoreError::SecretsGone {
                deployment: restored.to_owned(),
                secrets: gone,
            }
            .into());
        }
        Ok(())
    }
    /// Decrypts one version by the Swarm secret name `environment` created it
    /// under, for creating the runtime secret.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn secret_plaintext(
        &self,
        environment: &EnvironmentId,
        swarm_name: &str,
    ) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        let id = environment.as_str();
        let row=sqlx::query!(r#"SELECT NULL AS "application_id?: String",name AS "name!",generation AS "generation!",nonce AS "nonce!",ciphertext AS "ciphertext!",available AS "available!" FROM secret_versions WHERE environment_id=?1 AND swarm_name=?2
            UNION ALL SELECT v.application_id,v.name,v.generation,v.nonce,v.ciphertext,v.available FROM application_secret_copies c JOIN application_secret_versions v ON v.application_id=c.application_id AND v.name=c.name AND v.generation=c.generation WHERE c.environment_id=?1 AND c.swarm_name=?2"#,id,swarm_name).fetch_optional(&self.pool).await.map_err(StoreError::database)?.ok_or(StoreError::NotFound)?;
        if row.available == 0 {
            return Err(StoreError::Secret(SecretFailure::Unavailable {
                names: row.name,
            }));
        }
        let application = row
            .application_id
            .map(ApplicationId::parse)
            .transpose()
            .map_err(StoreError::corrupt)?;
        let owner = application.as_ref().map_or(
            SecretOwner::Environment(environment),
            SecretOwner::Application,
        );
        let envelope = Envelope {
            nonce: row.nonce,
            ciphertext: row.ciphertext,
        };
        self.decrypt(owner, &row.name, row.generation, &envelope)
    }

    /// Loads the master key and decrypts `envelope`, which holds `generation`
    /// of `owner`'s secret `name`. The plaintext is zeroed when dropped.
    ///
    /// # Errors
    /// Returns a secret error when the key doesn't load or the envelope
    /// doesn't decrypt.
    pub(crate) fn decrypt(
        &self,
        owner: SecretOwner<'_>,
        name: &str,
        generation: i64,
        envelope: &Envelope,
    ) -> Result<Zeroizing<Vec<u8>>, StoreError> {
        SecretCipher::load(&self.secret_key_path, true)
            .and_then(|cipher| cipher.decrypt(owner, name, generation, envelope))
            .map_err(StoreError::secret)
    }

    /// Swarm secret names of every version the environment created, generated
    /// or stored, used to clean up after environment deletion.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn secret_names(
        &self,
        environment: &EnvironmentId,
    ) -> Result<Vec<String>, StoreError> {
        let id = environment.as_str();
        sqlx::query_scalar!(
            r#"SELECT swarm_name AS "swarm_name!" FROM secret_versions WHERE environment_id=?1 UNION ALL SELECT swarm_name FROM application_secret_copies WHERE environment_id=?1"#,
            id
        )
        .fetch_all(&self.pool)
        .await
        .map_err(StoreError::database)
    }
    /// Enforces the per-store limits of [`MAX_SECRET_VERSIONS`] available
    /// versions and [`MAX_SECRET_BYTES`] of ciphertext, given a store's
    /// current usage and the incoming value.
    fn check_secret_quota(versions: i64, bytes: i64, incoming: usize) -> Result<(), StoreError> {
        if versions >= MAX_SECRET_VERSIONS
            || bytes + i64::try_from(incoming + 16).map_err(StoreError::invalid_input)?
                > MAX_SECRET_BYTES
        {
            return Err(StoreError::Secret(SecretFailure::Quota));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
