//! Authenticate the database's key before accepting any new ciphertext.
use super::{Envelope, SecretCipher, SecretOwner, Store, StoreError};
use crate::SecretFailure;
use crate::integration::Sealed;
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

/// A lost key recovery that discarded the stored secrets, from
/// [`Store::recover_secret_key`].
#[derive(Debug)]
pub struct CommittedRecovery {
    /// What it discarded.
    pub report: SecretKeyRecovery,
    /// The error from moving the lost key's file aside afterwards, if any. A
    /// missing file is not an error.
    pub key_retired: Result<(), StoreError>,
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

/// A table holding an integration's encrypted credentials.
#[derive(Clone, Copy)]
enum CredentialTable {
    /// DNS provider accounts' credentials.
    DnsProviders,
    /// The GitHub App's private key and webhook secret.
    GithubApp,
    /// The Tailscale Services OAuth client secret.
    TailnetServicesApi,
    /// SSH repositories' private keys.
    SshRepositories,
    /// The telemetry collector's headers.
    TelemetryExport,
    /// The Cloudflare Tunnel's connector credentials.
    CloudflareTunnel,
    /// The push relay registration's secret.
    PushInstallation,
    /// The secrets of the push relay registrations awaiting removal.
    PushRetiredInstallations,
}

/// One encrypted value of a [`CredentialTable`].
struct CredentialRow {
    /// The ID its encryption binds, or empty when it binds none.
    id: String,
    /// The value's nonce.
    nonce: Vec<u8>,
    /// The encrypted value.
    ciphertext: Vec<u8>,
}

impl CredentialTable {
    /// Every table.
    const ALL: [Self; 8] = [
        Self::DnsProviders,
        Self::GithubApp,
        Self::TailnetServicesApi,
        Self::SshRepositories,
        Self::TelemetryExport,
        Self::CloudflareTunnel,
        Self::PushInstallation,
        Self::PushRetiredInstallations,
    ];

    /// The table's name.
    const fn name(self) -> &'static str {
        match self {
            Self::DnsProviders => "dns_providers",
            Self::GithubApp => "github_app",
            Self::TailnetServicesApi => "tailnet_services_api",
            Self::SshRepositories => "ssh_repositories",
            Self::TelemetryExport => "telemetry_export",
            Self::CloudflareTunnel => "cloudflare_tunnel",
            Self::PushInstallation => "push_installation",
            Self::PushRetiredInstallations => "push_retired_installations",
        }
    }

    /// Where the value [`Self::rows_on`] returns for the row `id` is encrypted.
    const fn sealed(self, id: &str) -> Sealed<'_> {
        match self {
            Self::DnsProviders => crate::dns::Credentials::sealed(id),
            Self::GithubApp => crate::github::PRIVATE_KEY,
            Self::TailnetServicesApi => crate::tailnet::SERVICES_SECRET,
            Self::SshRepositories => crate::ssh_hosts::sealed(id),
            Self::TelemetryExport => crate::telemetry_export::HEADERS,
            Self::CloudflareTunnel => crate::tunnel::StoredTunnel::sealed(id),
            Self::PushInstallation | Self::PushRetiredInstallations => crate::push::sealed(id),
        }
    }

    /// One encrypted value from each row that has any, the private key for the
    /// GitHub App; none when the database, such as an older backup, lacks the
    /// table.
    async fn rows_on(self, tx: &mut SqliteConnection) -> Result<Vec<CredentialRow>, StoreError> {
        let name = self.name();
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            name
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(StoreError::database)?;
        if exists == 0 {
            return Ok(Vec::new());
        }
        match self {
            Self::DnsProviders => {
                sqlx::query_as!(
                    CredentialRow,
                    "SELECT id,nonce,ciphertext FROM dns_providers"
                )
                .fetch_all(tx)
                .await
            }
            Self::GithubApp => {
                sqlx::query_as!(
                    CredentialRow,
                    r#"SELECT '' AS "id!: String",key_nonce AS nonce,key_ciphertext AS ciphertext FROM github_app"#
                )
                .fetch_all(tx)
                .await
            }
            Self::TailnetServicesApi => {
                sqlx::query_as!(
                    CredentialRow,
                    r#"SELECT '' AS "id!: String",nonce,ciphertext FROM tailnet_services_api"#
                )
                .fetch_all(tx)
                .await
            }
            Self::SshRepositories => {
                sqlx::query_as!(
                    CredentialRow,
                    "SELECT id,nonce,ciphertext FROM ssh_repositories"
                )
                .fetch_all(tx)
                .await
            }
            Self::TelemetryExport => {
                sqlx::query_as!(
                    CredentialRow,
                    r#"SELECT '' AS "id!: String",nonce AS "nonce!",ciphertext AS "ciphertext!" FROM telemetry_export WHERE nonce IS NOT NULL"#
                )
                .fetch_all(tx)
                .await
            }
            Self::CloudflareTunnel => {
                sqlx::query_as!(
                    CredentialRow,
                    r#"SELECT tunnel_id AS id,nonce AS "nonce!",ciphertext AS "ciphertext!" FROM cloudflare_tunnel WHERE nonce IS NOT NULL"#
                )
                .fetch_all(tx)
                .await
            }
            Self::PushInstallation => {
                sqlx::query_as!(
                    CredentialRow,
                    "SELECT installation_id AS id,nonce,ciphertext FROM push_installation"
                )
                .fetch_all(tx)
                .await
            }
            Self::PushRetiredInstallations => {
                sqlx::query_as!(
                    CredentialRow,
                    "SELECT installation_id AS id,nonce,ciphertext FROM push_retired_installations"
                )
                .fetch_all(tx)
                .await
            }
        }
        .map_err(StoreError::database)
    }

    /// Discards every table's encrypted values, with the rows holding them
    /// except the Cloudflare Tunnel's, which keeps its route mode. Returns
    /// how many rows of each table held values, in the order of [`Self::ALL`].
    async fn discard_on(tx: &mut SqliteConnection) -> Result<[u64; Self::ALL.len()], StoreError> {
        let mut discarded = [0; Self::ALL.len()];
        for (count, table) in discarded.iter_mut().zip(Self::ALL) {
            let query = match table {
                Self::DnsProviders => sqlx::query!("DELETE FROM dns_providers"),
                Self::GithubApp => sqlx::query!("DELETE FROM github_app"),
                Self::TailnetServicesApi => sqlx::query!("DELETE FROM tailnet_services_api"),
                Self::SshRepositories => sqlx::query!("DELETE FROM ssh_repositories"),
                Self::TelemetryExport => {
                    sqlx::query!("DELETE FROM telemetry_export WHERE nonce IS NOT NULL")
                }
                Self::CloudflareTunnel => sqlx::query!(
                    "UPDATE cloudflare_tunnel SET nonce=NULL,ciphertext=NULL WHERE nonce IS NOT NULL"
                ),
                Self::PushInstallation => sqlx::query!("DELETE FROM push_installation"),
                Self::PushRetiredInstallations => {
                    sqlx::query!("DELETE FROM push_retired_installations")
                }
            };
            *count = (query.execute(&mut *tx).await)
                .map_err(StoreError::database)?
                .rows_affected();
        }
        Ok(discarded)
    }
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
    /// stored secrets, after reading every row that holds one.
    ///
    /// # Errors
    /// Returns a storage error when any of those rows can't be read, even if
    /// `cipher` decrypts another.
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
        let (mut stored, mut decrypts) = (false, false);
        while let Some(row) = rows.try_next().await.map_err(StoreError::database)? {
            let envelope = Envelope {
                nonce: row.nonce,
                ciphertext: row.ciphertext,
            };
            let opens = |owner| {
                cipher.is_some_and(|cipher| {
                    (cipher.decrypt(owner, &row.name, row.generation, &envelope)).is_ok()
                })
            };
            stored = true;
            decrypts |= match row.kind.as_str() {
                "environment" => {
                    let id = EnvironmentId::parse(row.owner).map_err(StoreError::corrupt)?;
                    opens(SecretOwner::Environment(&id))
                }
                "destination" => opens(SecretOwner::NotificationDestination(&row.owner)),
                "application" => {
                    let id = ApplicationId::parse(row.owner).map_err(StoreError::corrupt)?;
                    opens(SecretOwner::Application(&id))
                }
                _ => return Err(StoreError::Corrupt),
            };
        }
        drop(rows);
        for table in CredentialTable::ALL {
            for row in table.rows_on(tx).await? {
                let envelope = Envelope {
                    nonce: row.nonce,
                    ciphertext: row.ciphertext,
                };
                let sealed = table.sealed(&row.id);
                stored = true;
                decrypts |= cipher.is_some_and(|cipher| sealed.opens(cipher, &envelope));
            }
        }
        Ok(match (stored, decrypts) {
            (false, _) => Ciphertext::None,
            (true, true) => Ciphertext::Decrypts,
            (true, false) => Ciphertext::Undecryptable,
        })
    }

    /// Recovers from a lost master key: discards stored secrets, notification
    /// destinations (cancelling pending deliveries) and every integration's
    /// credentials, moving the old key aside. Needs `system:operate` and a
    /// recent passkey sign-in ([`crate::Actor::require_fresh`]).
    ///
    /// # Errors
    /// [`SecretFailure::KeyUsable`] for a usable key, [`KeyFailure::VerifierCorrupt`]
    /// for a broken verifier, a non-lost key load error, permission/freshness refusal,
    /// or storage errors, including a stored secret that can't be read. Nothing
    /// is discarded when it returns an error. Failing to move the old key aside,
    /// once the secrets are discarded, is in [`CommittedRecovery::key_retired`].
    pub async fn recover_secret_key(
        &self,
        author: impl Into<crate::Author<'_>>,
    ) -> Result<CommittedRecovery, StoreError> {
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
    ) -> Result<CommittedRecovery, StoreError> {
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
        let [
            dns_providers,
            github_apps,
            tailnet_services_api,
            ssh_repositories,
            telemetry_export,
            tunnels,
            push_registration,
            retired_push_registrations,
        ] = CredentialTable::discard_on(&mut tx).await?;
        sqlx::query!("DELETE FROM ssh_hosts")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        sqlx::query!("DELETE FROM secret_key_verification")
            .execute(&mut *tx)
            .await
            .map_err(StoreError::database)?;
        let push_registrations = push_registration + retired_push_registrations;
        let discarded = usage.versions + stored.versions;
        let counts = format!(
            "{discarded} values across {} environments and {} applications, {destinations} notification destinations, {dns_providers} DNS provider accounts, {github_apps} GitHub Apps, {tailnet_services_api} Tailscale Services credentials, {ssh_repositories} SSH repositories, {telemetry_export} telemetry collectors, {tunnels} Cloudflare Tunnel credentials, and {push_registrations} push relay registrations",
            usage.environments, stored.applications
        );
        let message = format!("Recovered the secret master key; discarded {counts}");
        let recovered = crate::SecurityEvent::SecretKeyRecovered;
        Self::security_event_on(&mut tx, recovered, None, &message, by).await?;
        let change = format!("secret key recovery discarded {counts}");
        let appended = author
            .record_on(&mut tx, 200, Some(&change), (None, None))
            .await?;
        let report = SecretKeyRecovery {
            affected_environments: usage.environments,
            affected_applications: stored.applications,
            affected_secrets: usage.secrets + stored.secrets,
            discarded_versions: discarded,
            deleted_destinations: destinations,
            deleted_ssh_repositories: i64::try_from(ssh_repositories)
                .map_err(StoreError::corrupt)?,
            deleted_dns_providers: i64::try_from(dns_providers).map_err(StoreError::corrupt)?,
            deleted_push_registrations: i64::try_from(push_registrations)
                .map_err(StoreError::corrupt)?,
            deleted_telemetry_collectors: i64::try_from(telemetry_export)
                .map_err(StoreError::corrupt)?,
            disconnected_github_app: github_apps > 0,
            disconnected_tailnet_services: tailnet_services_api > 0,
            disconnected_tunnel: tunnels > 0,
        };
        let writer = tx.commit_holding().await.map_err(StoreError::database)?;
        appended.committed();
        let key_retired =
            SecretCipher::retire(&self.secret_key_path, now).map_err(StoreError::secret);
        drop(writer);
        Ok(CommittedRecovery {
            report,
            key_retired,
        })
    }
}
