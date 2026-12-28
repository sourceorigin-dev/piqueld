//! Authenticate the database's key before accepting any new ciphertext.
use super::{Envelope, SecretCipher, SecretOwner, Store, StoreError};
use crate::SecretFailure;
use crate::secrets::{KeyFailure, SecretError};
use futures_util::TryStreamExt;
use piqueld_core::api::{CheckState, SecretKeyRecovery, SystemCheck, SystemCheckId};
use piqueld_core::{ErrorChain as _, EventKind};
use sqlx::SqliteConnection;

/// How a master key file relates to the database it should decrypt.
pub(crate) enum KeyBinding {
    /// Nothing stored needs a key yet; `present` says whether one exists.
    Unbound {
        /// Whether the key file exists.
        present: bool,
    },
    /// The key decrypts the verifier or, without one, a stored value.
    Matches,
}

/// What a master key makes of the stored secrets.
enum Ciphertext {
    /// Nothing is stored.
    None,
    /// It decrypts one of them.
    Decrypts,
    /// It decrypts none of them.
    Undecryptable,
}

impl Store {
    /// Checks without side effects that `secrets.key` exists while values
    /// need it, is private, and matches the stored verifier or, without one,
    /// the stored values. Unlike [`Self::verified_secret_cipher`], it never
    /// generates a key or stores a verifier.
    pub async fn secret_key_check(&self) -> SystemCheck {
        self.inspect_secret_key().await.unwrap_or_else(|error| {
            SystemCheck::new(
                SystemCheckId::SecretKey,
                CheckState::Blocked,
                format!("could not read the stored secrets: {}", error.chain()),
            )
            .next_step("Check that the database is readable and its schema is intact.")
        })
    }

    /// Checks without side effects, as [`Self::secret_key_check`] does, that a
    /// secret write would find a usable master key.
    ///
    /// # Errors
    /// [`StoreError::Secret`] with the key's failure, such as
    /// [`KeyFailure::Missing`], or a storage error.
    pub async fn require_secret_key(&self) -> Result<(), StoreError> {
        let key = match std::fs::symlink_metadata(&self.secret_key_path) {
            Ok(_) => Some(self.secret_key_path.as_path()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(source) => {
                return Err(StoreError::secret(SecretError::Io {
                    action: "inspect the secret key",
                    source,
                }));
            }
        };
        let mut tx = self.snapshot().await?;
        Self::key_binding_on(&mut tx, key)
            .await?
            .map(|_| ())
            .map_err(StoreError::secret)
    }

    /// [`Self::secret_key_check`]'s verdict, short of database errors.
    async fn inspect_secret_key(&self) -> Result<SystemCheck, StoreError> {
        let check =
            |state, message: String| SystemCheck::new(SystemCheckId::SecretKey, state, message);
        let path = self.secret_key_path.display();
        let key = match std::fs::symlink_metadata(&self.secret_key_path) {
            Ok(_) => Some(self.secret_key_path.as_path()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Ok(check(
                    CheckState::Blocked,
                    format!("could not inspect {path}: {error}"),
                )
                .next_step("Check the data directory's permissions."));
            }
        };
        let mut tx = self.snapshot().await?;
        Ok(match Self::key_binding_on(&mut tx, key).await? {
            Ok(KeyBinding::Unbound { present: false }) => check(
                CheckState::Ready,
                format!("no secret is stored yet; {path} is created by the first secret write"),
            ),
            Ok(KeyBinding::Unbound { present: true }) => check(
                CheckState::Ready,
                format!("{path} is private; the first secret write binds it to the database"),
            ),
            Ok(KeyBinding::Matches) => check(
                CheckState::Ready,
                format!("{path} is private and matches the database"),
            ),
            Err(error) => {
                let step = match error.key_failure() {
                    Some(KeyFailure::NotPrivate) => format!(
                        "Make {path} a regular file owned by the daemon user with mode 0600."
                    ),
                    Some(KeyFailure::Missing) => format!(
                        "Restore {path} from backup, or discard every stored value with `piquelctl secrets recover-key`."
                    ),
                    _ => format!(
                        "Restore the original {path} from backup, or discard every stored value with `piquelctl secrets recover-key`."
                    ),
                };
                check(CheckState::Blocked, error.chain()).next_step(step)
            }
        })
    }

    /// Compares the master key at `key`, or no key file (`None`), with the
    /// database `tx` reads, without changing either. The key must exist
    /// while the database has a verifier or encrypted values, be private,
    /// and decrypt the verifier or, without one, a stored value. The inner
    /// error is the key's failure, such as [`KeyFailure::Missing`].
    ///
    /// # Errors
    /// Returns a storage error when the database can't be read.
    pub(crate) async fn key_binding_on(
        tx: &mut SqliteConnection,
        key: Option<&std::path::Path>,
    ) -> Result<Result<KeyBinding, SecretError>, StoreError> {
        let verifier = Self::secret_key_verifier_on(&mut *tx).await?;
        let bound = verifier.is_some()
            || !matches!(Self::probe_ciphertext_on(tx, None).await?, Ciphertext::None);
        let Some(key) = key else {
            return Ok(if bound {
                Err(KeyFailure::Missing.into())
            } else {
                Ok(KeyBinding::Unbound { present: false })
            });
        };
        let cipher = match SecretCipher::open(key) {
            Ok(cipher) => cipher,
            Err(error) => return Ok(Err(error)),
        };
        Ok(match &verifier {
            Some(verifier) => cipher.verify(verifier).map(|()| KeyBinding::Matches),
            None if bound => match Self::probe_ciphertext_on(tx, Some(&cipher)).await? {
                Ciphertext::Decrypts => Ok(KeyBinding::Matches),
                Ciphertext::None | Ciphertext::Undecryptable => {
                    Err(KeyFailure::AuthenticationFailed.into())
                }
            },
            None => Ok(KeyBinding::Unbound { present: true }),
        })
    }

    /// Loads the master key and proves it matches the database by decrypting the
    /// stored verifier. The first write binds the key by storing a new verifier
    /// in `tx`, so it only persists if the caller commits. Without a verifier,
    /// a key is only generated while nothing is encrypted, and only an
    /// existing key that decrypts a stored value is bound otherwise.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn verified_secret_cipher(
        &self,
        tx: &mut SqliteConnection,
    ) -> Result<SecretCipher, StoreError> {
        let Some(verifier) = Self::secret_key_verifier_on(&mut *tx).await? else {
            let encrypted = !matches!(Self::probe_ciphertext_on(tx, None).await?, Ciphertext::None);
            let cipher =
                SecretCipher::load(&self.secret_key_path, encrypted).map_err(StoreError::secret)?;
            if encrypted
                && !matches!(
                    Self::probe_ciphertext_on(tx, Some(&cipher)).await?,
                    Ciphertext::Decrypts
                )
            {
                return Err(StoreError::Secret(SecretFailure::Source(
                    KeyFailure::AuthenticationFailed.into(),
                )));
            }
            let envelope = cipher
                .encrypt(
                    SecretOwner::KeyVerifier,
                    "key-verification",
                    1,
                    b"piqueld-secret-key-v1",
                )
                .map_err(StoreError::secret)?;
            sqlx::query!(
                "INSERT INTO secret_key_verification(singleton,nonce,ciphertext) VALUES(1,?1,?2)",
                envelope.nonce,
                envelope.ciphertext
            )
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
            return Ok(cipher);
        };
        let cipher = SecretCipher::load(&self.secret_key_path, true).map_err(StoreError::secret)?;
        cipher.verify(&verifier).map_err(StoreError::secret)?;
        Ok(cipher)
    }

    /// The verifier binding the master key to the database, stored with the
    /// first value it encrypted.
    async fn secret_key_verifier_on<'e>(
        executor: impl sqlx::SqliteExecutor<'e>,
    ) -> Result<Option<Envelope>, StoreError> {
        Ok(
            sqlx::query!("SELECT nonce,ciphertext FROM secret_key_verification WHERE singleton=1")
                .fetch_optional(executor)
                .await
                .map_err(StoreError::database)?
                .map(|row| Envelope {
                    nonce: row.nonce,
                    ciphertext: row.ciphertext,
                }),
        )
    }

    /// What `cipher`, or a key that can't be loaded (`None`), makes of the
    /// stored secrets, stopping at the first it decrypts.
    async fn probe_ciphertext_on(
        tx: &mut SqliteConnection,
        cipher: Option<&SecretCipher>,
    ) -> Result<Ciphertext, StoreError> {
        use piqueld_core::{ApplicationId, EnvironmentId};
        let mut rows = sqlx::query!(
            r#"SELECT 'environment' AS "kind!: String",environment_id AS "owner!",name AS "name!",generation AS "generation!",nonce AS "nonce!",ciphertext AS "ciphertext!" FROM secret_versions WHERE available=1
            UNION ALL SELECT 'application',application_id,name,generation,nonce,ciphertext FROM application_secret_versions WHERE available=1
            UNION ALL SELECT 'destination',id,'url',1,nonce,ciphertext FROM notification_destinations"#
        )
        .fetch(&mut *tx);
        let mut probed = Ciphertext::None;
        while let Some(row) = rows.try_next().await.map_err(StoreError::database)? {
            let Some(cipher) = cipher else {
                return Ok(Ciphertext::Undecryptable);
            };
            let envelope = Envelope {
                nonce: row.nonce,
                ciphertext: row.ciphertext,
            };
            let decrypt = |owner| cipher.decrypt(owner, &row.name, row.generation, &envelope);
            let decrypted = match row.kind.as_str() {
                "environment" => {
                    let id = EnvironmentId::parse(row.owner).map_err(StoreError::corrupt)?;
                    decrypt(SecretOwner::Environment(&id)).is_ok()
                }
                "destination" => decrypt(SecretOwner::NotificationDestination(&row.owner)).is_ok(),
                "application" => {
                    let id = ApplicationId::parse(row.owner).map_err(StoreError::corrupt)?;
                    decrypt(SecretOwner::Application(&id)).is_ok()
                }
                _ => return Err(StoreError::Corrupt),
            };
            if decrypted {
                return Ok(Ciphertext::Decrypts);
            }
            probed = Ciphertext::Undecryptable;
        }
        drop(rows);
        for extra in [
            Self::probe_dns_providers_on(tx, cipher).await?,
            Self::probe_registry_logins_on(tx, cipher).await?,
            Self::probe_github_app_on(tx, cipher).await?,
            Self::probe_tailnet_services_api_on(tx, cipher).await?,
            Self::probe_ssh_hosts_on(tx, cipher).await?,
            Self::probe_telemetry_export_on(tx, cipher).await?,
            Self::probe_tunnel_on(tx, cipher).await?,
        ] {
            match extra {
                Ciphertext::Decrypts => return Ok(Ciphertext::Decrypts),
                Ciphertext::Undecryptable => probed = Ciphertext::Undecryptable,
                Ciphertext::None => {}
            }
        }
        Ok(probed)
    }

    /// Checks the connector when the backup contains a stored tunnel.
    async fn probe_tunnel_on(
        tx: &mut SqliteConnection,
        cipher: Option<&SecretCipher>,
    ) -> Result<Ciphertext, StoreError> {
        let exists = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='cloudflare_tunnel')")
            .fetch_one(&mut *tx).await.map_err(StoreError::database)?;
        if exists == 0 {
            return Ok(Ciphertext::None);
        }
        let Some(row) = sqlx::query!(r#"SELECT tunnel_id,nonce AS "nonce!",ciphertext AS "ciphertext!" FROM cloudflare_tunnel WHERE nonce IS NOT NULL"#)
            .fetch_optional(&mut *tx).await.map_err(StoreError::database)? else {return Ok(Ciphertext::None)};
        let envelope = Envelope {
            nonce: row.nonce,
            ciphertext: row.ciphertext,
        };
        let owner = SecretOwner::CloudflareTunnel(&row.tunnel_id);
        Ok(
            if cipher.is_some_and(|cipher| {
                cipher
                    .decrypt(owner, crate::tunnel::FIELD, 1, &envelope)
                    .is_ok()
            }) {
                Ciphertext::Decrypts
            } else {
                Ciphertext::Undecryptable
            },
        )
    }

    /// Probes `tailnet_services_api` when the table exists, so pre-migration
    /// backups and older snapshots that predate migration 0022 still verify
    /// their key.
    async fn probe_tailnet_services_api_on(
        tx: &mut SqliteConnection,
        cipher: Option<&SecretCipher>,
    ) -> Result<Ciphertext, StoreError> {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='tailnet_services_api')"
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if exists == 0 {
            return Ok(Ciphertext::None);
        }
        let Some(row) = sqlx::query!("SELECT nonce,ciphertext FROM tailnet_services_api")
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?
        else {
            return Ok(Ciphertext::None);
        };
        let Some(cipher) = cipher else {
            return Ok(Ciphertext::Undecryptable);
        };
        let envelope = Envelope {
            nonce: row.nonce,
            ciphertext: row.ciphertext,
        };
        if crate::tailnet::SERVICES_SECRET.opens(cipher, &envelope) {
            Ok(Ciphertext::Decrypts)
        } else {
            Ok(Ciphertext::Undecryptable)
        }
    }

    /// Checks whether the key decrypts the saved collector's headers.
    /// Returns `Ciphertext::None` if the table or encrypted headers are absent.
    async fn probe_telemetry_export_on(
        tx: &mut SqliteConnection,
        cipher: Option<&SecretCipher>,
    ) -> Result<Ciphertext, StoreError> {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='telemetry_export')"
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if exists == 0 {
            return Ok(Ciphertext::None);
        }
        let Some(row) = sqlx::query!(
            r#"SELECT nonce AS "nonce!",ciphertext AS "ciphertext!" FROM telemetry_export WHERE nonce IS NOT NULL"#
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(StoreError::database)?
        else {
            return Ok(Ciphertext::None);
        };
        let envelope = Envelope {
            nonce: row.nonce,
            ciphertext: row.ciphertext,
        };
        if cipher.is_some_and(|cipher| crate::telemetry_export::HEADERS.opens(cipher, &envelope)) {
            Ok(Ciphertext::Decrypts)
        } else {
            Ok(Ciphertext::Undecryptable)
        }
    }

    /// Probes a saved SSH repository's key when the table exists, so backups that
    /// predate migration 0037 still verify their key.
    async fn probe_ssh_hosts_on(
        tx: &mut SqliteConnection,
        cipher: Option<&SecretCipher>,
    ) -> Result<Ciphertext, StoreError> {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='ssh_repositories')"
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if exists == 0 {
            return Ok(Ciphertext::None);
        }
        let mut rows =
            sqlx::query!("SELECT id,nonce,ciphertext FROM ssh_repositories").fetch(&mut *tx);
        let mut probed = Ciphertext::None;
        while let Some(row) = rows.try_next().await.map_err(StoreError::database)? {
            let Some(cipher) = cipher else {
                return Ok(Ciphertext::Undecryptable);
            };
            let envelope = Envelope {
                nonce: row.nonce,
                ciphertext: row.ciphertext,
            };
            if Store::ssh_host_opens(cipher, &row.id, &envelope) {
                return Ok(Ciphertext::Decrypts);
            }
            probed = Ciphertext::Undecryptable;
        }
        Ok(probed)
    }

    /// Probes `github_app` when the table exists, so pre-migration backups
    /// and older snapshots that predate migration 0016 still verify their key.
    async fn probe_github_app_on(
        tx: &mut SqliteConnection,
        cipher: Option<&SecretCipher>,
    ) -> Result<Ciphertext, StoreError> {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='github_app')"
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if exists == 0 {
            return Ok(Ciphertext::None);
        }
        let Some(row) = sqlx::query!("SELECT key_nonce,key_ciphertext FROM github_app")
            .fetch_optional(&mut *tx)
            .await
            .map_err(StoreError::database)?
        else {
            return Ok(Ciphertext::None);
        };
        let Some(cipher) = cipher else {
            return Ok(Ciphertext::Undecryptable);
        };
        let envelope = Envelope {
            nonce: row.key_nonce,
            ciphertext: row.key_ciphertext,
        };
        if cipher
            .decrypt(SecretOwner::GithubApp, "private_key", 1, &envelope)
            .is_ok()
        {
            Ok(Ciphertext::Decrypts)
        } else {
            Ok(Ciphertext::Undecryptable)
        }
    }

    /// Probes `dns_providers` when the table exists, so pre-migration backups
    /// and older snapshots that predate migration 0014 still verify their key.
    async fn probe_dns_providers_on(
        tx: &mut SqliteConnection,
        cipher: Option<&SecretCipher>,
    ) -> Result<Ciphertext, StoreError> {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='dns_providers')"
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if exists == 0 {
            return Ok(Ciphertext::None);
        }
        let rows = sqlx::query!("SELECT id,nonce,ciphertext FROM dns_providers")
            .fetch_all(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let rows = rows
            .into_iter()
            .map(|row| (row.id, row.nonce, row.ciphertext));
        Ok(Self::probe_rows(
            cipher,
            rows,
            crate::dns::Credentials::sealed,
        ))
    }

    /// Probes `registry_logins` when the table exists, so backups that
    /// predate migration 0042 still verify their key.
    async fn probe_registry_logins_on(
        tx: &mut SqliteConnection,
        cipher: Option<&SecretCipher>,
    ) -> Result<Ciphertext, StoreError> {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='registry_logins')"
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if exists == 0 {
            return Ok(Ciphertext::None);
        }
        let rows = sqlx::query!("SELECT id AS \"id!\",nonce,ciphertext FROM registry_logins")
            .fetch_all(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let rows = rows
            .into_iter()
            .map(|row| (row.id, row.nonce, row.ciphertext));
        Ok(Self::probe_rows(cipher, rows, crate::registry::sealed))
    }

    /// Whether `cipher` opens any of `rows`, each a row ID with its nonce and
    /// ciphertext, encrypted where `sealed` says for that ID.
    fn probe_rows(
        cipher: Option<&SecretCipher>,
        rows: impl IntoIterator<Item = (String, Vec<u8>, Vec<u8>)>,
        sealed: for<'a> fn(&'a str) -> crate::integration::Sealed<'a>,
    ) -> Ciphertext {
        let mut probed = Ciphertext::None;
        for (id, nonce, ciphertext) in rows {
            let Some(cipher) = cipher else {
                return Ciphertext::Undecryptable;
            };
            if sealed(&id).opens(cipher, &Envelope { nonce, ciphertext }) {
                return Ciphertext::Decrypts;
            }
            probed = Ciphertext::Undecryptable;
        }
        probed
    }

    /// Recovers from a lost master key: discards stored secrets, notification
    /// destinations (cancelling pending deliveries), stored DNS providers and
    /// the GitHub App, moving the old key aside. Needs `system:operate` and a
    /// recent passkey sign-in ([`crate::Actor::require_fresh`]).
    ///
    /// # Errors
    /// [`SecretFailure::KeyUsable`] for a usable key, [`KeyFailure::VerifierCorrupt`]
    /// for a broken verifier, a non-lost key load error, permission/freshness refusal,
    /// or storage errors.
    pub async fn recover_secret_key(
        &self,
        author: impl Into<crate::Author<'_>>,
    ) -> Result<SecretKeyRecovery, StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        let operate = piqueld_core::access::Permission::Global(
            piqueld_core::access::GlobalPermission::SystemOperate,
        );
        actor.require_on(&mut tx, operate, None).await?;
        actor.require_fresh(&mut tx).await?;
        let verifier = Self::secret_key_verifier_on(&mut *tx).await?;
        let key = match SecretCipher::load(&self.secret_key_path, true) {
            Ok(cipher) => Ok(cipher),
            Err(error) => match error.key_failure() {
                Some(failure) if failure.lost() => Err(failure),
                _ => return Err(StoreError::secret(error)),
            },
        };
        let cipher = key.as_ref().ok();
        if let (Some(cipher), Some(verifier)) = (cipher, &verifier)
            && cipher.verify(verifier).is_ok()
        {
            return Err(StoreError::Secret(SecretFailure::KeyUsable));
        }
        match (
            Self::probe_ciphertext_on(&mut tx, cipher).await?,
            verifier.is_some(),
            key,
        ) {
            (Ciphertext::Decrypts, true, _) => Err(StoreError::Secret(SecretFailure::Source(
                KeyFailure::VerifierCorrupt.into(),
            ))),
            (Ciphertext::Decrypts, false, _)
            | (Ciphertext::None, false, Ok(_) | Err(KeyFailure::Missing)) => {
                Err(StoreError::Secret(SecretFailure::KeyUsable))
            }
            _ => self.discard_secret_values(tx, author).await,
        }
    }

    /// Cancels pending notifications and removes destinations whose URLs were lost.
    async fn discard_destinations(db: &mut SqliteConnection, now: i64) -> Result<i64, StoreError> {
        let destinations = sqlx::query_scalar!("SELECT COUNT(*) FROM notification_destinations")
            .fetch_one(&mut *db)
            .await
            .map_err(StoreError::database)?;
        let deleted = crate::DESTINATION_CHANGED;
        sqlx::query!(
            "UPDATE notification_deliveries
            SET state='cancelled',last_error=?2,updated_at_ms=?1
            WHERE state='pending' AND destination_id IS NOT NULL",
            now,
            deleted,
        )
        .execute(&mut *db)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM notification_destinations")
            .execute(&mut *db)
            .await
            .map_err(StoreError::database)?;
        Ok(destinations)
    }

    /// Discards every stored secret in `tx`, the key
    /// recovery `author` requested, and moves the lost key aside once
    /// committed, still holding the writer's turn, so no other writer loads
    /// the lost key in between and encrypts with it.
    async fn discard_secret_values(
        &self,
        mut tx: crate::WriteTransaction<'_>,
        author: crate::Author<'_>,
    ) -> Result<SecretKeyRecovery, StoreError> {
        let usage = sqlx::query!("SELECT COUNT(*) AS versions, COUNT(DISTINCT environment_id) AS environments, COUNT(DISTINCT environment_id||char(0)||name) AS secrets FROM secret_versions WHERE available=1")
            .fetch_one(&mut *tx).await.map_err(StoreError::database)?;
        let stored = sqlx::query!("SELECT COUNT(*) AS versions, COUNT(DISTINCT application_id) AS applications, COUNT(DISTINCT application_id||char(0)||name) AS secrets FROM application_secret_versions WHERE available=1")
            .fetch_one(&mut *tx).await.map_err(StoreError::database)?;
        let now = super::now_ms();
        let by = author.actor.attribution();
        let operator = by.operator_uid();
        let discarded = EventKind::SecretValuesDiscarded.as_str();
        sqlx::query!("INSERT INTO events(application_id,environment_id,kind,message,created_at_ms,actor_user_id,actor_credential_id,actor_operator_uid) SELECT (SELECT application_id FROM environments WHERE id=secret_versions.environment_id),environment_id,?5,'Secret key recovery discarded '||COUNT(*)||' stored values; store replacements, then deploy',?1,?2,?3,?4 FROM secret_versions WHERE available=1 GROUP BY environment_id",now,by.user_id,by.credential_id,operator,discarded)
            .execute(&mut *tx).await.map_err(StoreError::database)?;
        sqlx::query!("INSERT INTO events(application_id,kind,message,created_at_ms,actor_user_id,actor_credential_id,actor_operator_uid) SELECT application_id,?5,'Secret key recovery discarded '||COUNT(*)||' stored values; store replacements, then deploy',?1,?2,?3,?4 FROM application_secret_versions WHERE available=1 GROUP BY application_id",now,by.user_id,by.credential_id,operator,discarded)
            .execute(&mut *tx).await.map_err(StoreError::database)?;
        sqlx::query!(
            "UPDATE secret_versions SET available=0,nonce=X'',ciphertext=X'' WHERE available=1"
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        sqlx::query!(
            "UPDATE application_secret_versions SET available=0,nonce=X'',ciphertext=X'' WHERE available=1"
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        let destinations = Self::discard_destinations(&mut tx, now).await?;
        let dns_providers = sqlx::query!("DELETE FROM dns_providers")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        let registry_logins = sqlx::query!("DELETE FROM registry_logins")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        let github_apps = sqlx::query!("DELETE FROM github_app")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        let tailnet_services_api = sqlx::query!("DELETE FROM tailnet_services_api")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        let telemetry_export = sqlx::query!("DELETE FROM telemetry_export WHERE nonce IS NOT NULL")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        let ssh_hosts = sqlx::query!("DELETE FROM ssh_repositories")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        sqlx::query!("DELETE FROM ssh_hosts")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let disconnected_tunnel = sqlx::query!(
            "UPDATE cloudflare_tunnel SET nonce=NULL,ciphertext=NULL WHERE nonce IS NOT NULL"
        )
        .execute(&mut *tx)
        .await
        .map_err(StoreError::database)?
        .rows_affected()
            > 0;
        sqlx::query!("DELETE FROM secret_key_verification")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let discarded = usage.versions + stored.versions;
        let counts = format!(
            "{discarded} values across {} environments and {} applications, {destinations} notification destinations, {dns_providers} DNS provider accounts, {registry_logins} registry logins, {github_apps} GitHub Apps, {tailnet_services_api} Tailscale Services credentials, {ssh_hosts} SSH repositories, {telemetry_export} telemetry collectors, and {} Cloudflare Tunnel credentials",
            usage.environments,
            stored.applications,
            u8::from(disconnected_tunnel)
        );
        let message = format!("Recovered the secret master key; discarded {counts}");
        let recovered = crate::SecurityEvent::SecretKeyRecovered;
        Self::security_event_on(&mut tx, recovered, None, &message, by).await?;
        let change = format!("secret key recovery discarded {counts}");
        let appended = author
            .record_on(&mut tx, 200, Some(&change), (None, None))
            .await?;
        let writer = tx.commit_holding().await.map_err(StoreError::database)?;
        appended.committed();
        SecretCipher::retire(&self.secret_key_path, now).map_err(StoreError::secret)?;
        drop(writer);
        Ok(SecretKeyRecovery {
            affected_environments: usage.environments,
            affected_applications: stored.applications,
            affected_secrets: usage.secrets + stored.secrets,
            discarded_versions: discarded,
            deleted_destinations: destinations,
            deleted_ssh_repositories: i64::try_from(ssh_hosts).map_err(StoreError::corrupt)?,
            deleted_dns_providers: i64::try_from(dns_providers).map_err(StoreError::corrupt)?,
            deleted_registry_logins: i64::try_from(registry_logins).map_err(StoreError::corrupt)?,
            deleted_telemetry_collectors: i64::try_from(telemetry_export)
                .map_err(StoreError::corrupt)?,
            disconnected_github_app: github_apps > 0,
            disconnected_tailnet_services: tailnet_services_api > 0,
            disconnected_tunnel,
        })
    }
}
