//! Fixtures shared by the store's tests.
use super::{
    Actor, ApplicationId, Caller, MIGRATIONS, NewCredential, OperationState, Store, StoreError,
};
use crate::{Mutation, MutationResponse};
use parking_lot::Mutex;
use piqueld_core::{
    EnvironmentId, InstanceId, NormalizedApplication, ResolutionSet, ResolvedApplication,
    ResolvedSource, ServiceName,
    access::Grants,
    api::SavedApplication,
    auth::{CredentialKind, User},
    manifest::ValidatedTemplate,
};
use sqlx::{SqlitePool, sqlite::SqlitePoolOptions};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::oneshot;

/// The dashboard's origin, which test passkeys prove their holder at.
pub(super) const ORIGIN: &str = "https://piqueld.example";

/// Parses the application manifest named `name`, with `spec`, TOML following
/// its metadata.
pub(super) fn template(name: &str, spec: &str) -> ValidatedTemplate {
    piqueld_core::manifest::parse_template_toml(&format!(
        "api_version='piqueld.dev/v1alpha1'\nkind='Application'\n[metadata]\nname='{name}'\n{spec}"
    ))
    .expect("parse template toml succeeds")
}

/// The `notes` application of core's `prebuilt.toml` fixture, whose `web`
/// service pulls `ghcr.io/example/notes:1.4.0`, under `id`.
pub(super) fn prebuilt(id: &str) -> NormalizedApplication {
    piqueld_core::parse_toml(include_str!(
        "../../../crates/piqueld-core/tests/fixtures/manifests/prebuilt.toml"
    ))
    .expect("parse toml succeeds")
    .normalize(ApplicationId::parse(id).expect("the application id parses"))
}

/// The image `web` of the [`prebuilt`] application pulls.
const IMAGE: &str = "ghcr.io/example/notes:1.4.0";

/// `IMAGE` resolved to a digest of 64 `byte`s.
pub(super) fn pulled(byte: char) -> ResolvedSource {
    ResolvedSource::parse_image(
        IMAGE,
        format!(
            "ghcr.io/example/notes@sha256:{}",
            byte.to_string().repeat(64)
        ),
    )
    .expect("parse image succeeds")
}

/// `application` compiled for `environment`, with `web` pulled as `web`.
pub(super) fn target(
    application: &NormalizedApplication,
    environment: &EnvironmentId,
    instance: &str,
    web: ResolvedSource,
) -> ResolvedApplication {
    application
        .compile_application(
            environment,
            InstanceId::parse(instance).expect("the instance id parses"),
            &ResolutionSet {
                sources: BTreeMap::from([(
                    ServiceName::parse("web").expect("the service name parses"),
                    web,
                )]),
                secret_names: BTreeMap::new(),
            },
        )
        .expect("compile application succeeds")
}

/// Renames application `id` to `name` through the name edit, as the CLI and
/// the dashboard do.
pub(super) fn rename_application(id: &ApplicationId, name: &str) -> Mutation {
    Mutation::Edit {
        id: id.clone(),
        edit: Box::new(piqueld_core::edit::ApplicationEdit::Name(name.into())),
        deploy: false,
    }
}

/// The account `name`, its username too.
pub(super) fn user(name: &str) -> User {
    User {
        id: name.into(),
        username: name.into(),
        display_name: String::new(),
    }
}

/// A credential of `kind` with no expiry, limits or passkey proof, named and
/// hashed after its ID.
pub(super) fn credential(id: &str, kind: CredentialKind) -> NewCredential<'_> {
    NewCredential {
        id: id.into(),
        secret_hash: id.into(),
        kind,
        name: id,
        expires_at: None,
        grants: None,
        authenticated_at: None,
    }
}

/// `credential`, which a passkey proved just now, as a passkey sign-in or a
/// device approval records it, so it may take sensitive actions.
pub(super) fn proved(credential: NewCredential<'_>) -> NewCredential<'_> {
    NewCredential {
        authenticated_at: Some(crate::now_secs()),
        ..credential
    }
}

/// A refused request from `peer`, as the audit middleware records it.
pub(super) fn refused(peer: &str) -> crate::NewAuditEvent {
    crate::NewAuditEvent {
        action: "GET /api/v1/applications/{id}".into(),
        outcome: piqueld_core::audit::AuditOutcome::Denied,
        status: 404,
        origin: crate::AuditOrigin {
            peer: Some(peer.into()),
            ..crate::AuditOrigin::default()
        },
        application_id: None,
        environment_id: None,
        permission: None,
    }
}

/// An API request by `alice` on `route`, whose changes record themselves.
pub(super) fn audit_request(route: &str) -> crate::AuditRequest {
    crate::AuditRequest {
        route: route.into(),
        origin: crate::AuditOrigin {
            user_id: Some("alice".into()),
            ..crate::AuditOrigin::default()
        },
        status: None,
        recorded: crate::Recorded::default(),
    }
}

/// A statement paused inside SQLite once it has begun reading, from
/// [`Store::pause_next_statement`]. Dropping it resumes the statement.
pub(super) struct PausedStatement {
    /// Fires once the statement pauses.
    paused: oneshot::Receiver<()>,
    /// Held while the statement stays paused.
    _resume: oneshot::Sender<()>,
}

impl PausedStatement {
    /// Waits until the statement pauses.
    ///
    /// # Panics
    /// If the pool closed every connection first, which it doesn't while
    /// the test holds the store.
    pub(super) async fn reached(&mut self) {
        (&mut self.paused).await.expect("a statement pauses");
    }
}

impl Store {
    /// Makes every audit append fail while `refused`, as a full disk would:
    /// a record at the highest possible ID leaves none for the next one.
    pub(super) async fn refuse_audit(&self, refused: bool) {
        let change = if refused {
            "INSERT INTO audit_events(id,created_at_ms,action,outcome,status) \
            VALUES(9223372036854775807,0,'refused','failed',503)"
        } else {
            "DELETE FROM audit_events WHERE id=9223372036854775807"
        };
        sqlx::query(change)
            .execute(&self.pool)
            .await
            .expect("execute succeeds");
    }

    /// The audit trail's actions, oldest first.
    pub(super) async fn audit_actions(&self) -> Vec<String> {
        sqlx::query_scalar("SELECT action FROM audit_events ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .expect("fetch all succeeds")
    }

    /// Pauses the first statement on any pooled connection to reach SQLite's
    /// progress check after eight instructions, counted across a cached
    /// statement's runs, until the returned [`PausedStatement`] drops, so a
    /// test can commit a write between two reads. A `BEGIN`, which sqlx
    /// prepares fresh each time, never pauses.
    ///
    /// # Panics
    /// If a connection can't be acquired or its schema read.
    pub(super) async fn pause_next_statement(&self) -> PausedStatement {
        let (reaching, paused) = oneshot::channel();
        let (resume, resumed) = oneshot::channel::<()>();
        let next = Arc::new(Mutex::new(Some((reaching, resumed))));
        let mut connections = Vec::new();
        for _ in 0..self.pool.options().get_max_connections() {
            let mut connection = self.pool.acquire().await.expect("acquire succeeds");
            sqlx::query("SELECT COUNT(*) FROM sqlite_schema")
                .execute(&mut *connection)
                .await
                .expect("the schema is read before the pause, not inside it");
            connections.push(connection);
        }
        for connection in &mut connections {
            let next = Arc::clone(&next);
            let mut handle = connection
                .lock_handle()
                .await
                .expect("lock handle succeeds");
            handle.set_progress_handler(8, move || {
                let pause = next.lock().take();
                if let Some((reaching, resumed)) = pause
                    && reaching.send(()).is_ok()
                {
                    resumed
                        .blocking_recv()
                        .expect_err("the pause ends when it drops");
                }
                true
            });
        }
        PausedStatement {
            paused,
            _resume: resume,
        }
    }

    /// Opens a store in a new temporary directory, which must outlive it.
    pub(super) async fn temporary() -> (tempfile::TempDir, Self) {
        let directory = tempfile::tempdir().expect("tempdir succeeds");
        let store = Self::open_unsynced(directory.path().join("db"))
            .await
            .expect("open unsynced succeeds");
        (directory, store)
    }

    /// Opens the database at `path` migrated to schema `version`, as an
    /// older daemon left it.
    pub(super) async fn migrated(path: &Path, version: usize) -> SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(Self::connect_options(path, super::Durability::Unsynced))
            .await
            .expect("connect with succeeds");
        for (index, migration) in MIGRATIONS.iter().take(version).enumerate() {
            Self::apply_migration(&pool, index + 1, migration)
                .await
                .expect("apply migration succeeds");
        }
        pool
    }

    /// Accepts `mutation` as the daemon, forced past revision checks.
    pub(super) async fn force(&self, mutation: Mutation) -> Result<MutationResponse, StoreError> {
        let (response, _) = self
            .accept(Actor::Daemon, mutation, None, true, None)
            .await?;
        Ok(response)
    }

    /// Adds the environment `name`, never deployed, to `application`, as
    /// the daemon.
    pub(super) async fn add_environment(
        &self,
        application: &ApplicationId,
        name: &str,
    ) -> EnvironmentId {
        let create = Mutation::CreateEnvironment {
            application: application.clone(),
            name: piqueld_core::EnvironmentName::parse(name).expect("the environment name parses"),
            source: None,
        };
        let Ok(MutationResponse::Environment(created)) = self.force(create).await else {
            panic!("{name} is created")
        };
        created.id
    }

    /// Creates the application `template` as the daemon, deploying it when
    /// `deploy`; it must not exist yet.
    pub(super) async fn save_template(
        &self,
        template: ValidatedTemplate,
        deploy: bool,
    ) -> SavedApplication {
        self.saved(template, deploy, (Some(0), false)).await
    }

    /// Saves `template` as the daemon, deploying it when `deploy`, over the
    /// application of that name if any, forced past revision checks.
    pub(super) async fn save_template_forced(
        &self,
        template: ValidatedTemplate,
        deploy: bool,
    ) -> SavedApplication {
        self.saved(template, deploy, (None, true)).await
    }

    /// Saves `template` with the `expected` revision and `force` of
    /// [`Store::accept`].
    async fn saved(
        &self,
        template: ValidatedTemplate,
        deploy: bool,
        (expected, force): (Option<u64>, bool),
    ) -> SavedApplication {
        let save = Mutation::save(template, None, deploy);
        let (MutationResponse::Saved(saved), _) = self
            .accept(Actor::Daemon, save, expected, force, None)
            .await
            .expect("accept succeeds")
        else {
            panic!("saved response expected")
        };
        saved
    }

    /// Marks requested operation `id` running, as the controller does when
    /// it starts executing it.
    pub(super) async fn mark_running(&self, id: &str) {
        self.transition_operation(id, OperationState::Requested, OperationState::Running, None)
            .await
            .expect("transition operation succeeds");
    }

    /// Seeds the administrator `user`, signed in with the login `user`,
    /// which adds the passkey `<user>-key`, so it may take changes that
    /// must leave an administrator able to sign in. Returns that login.
    pub(super) async fn admin_with_passkey(&self, user: &'static str) -> Caller<'static> {
        let Actor::Account(caller) = self.seed_caller(user, &Grants::admin()).await else {
            panic!("seeded an account caller")
        };
        let key = format!("{user}-key");
        let passkey = crate::NewPasskey {
            id: &key,
            name: &key,
            credential: "{}",
        };
        let own = crate::PasskeyOwner::Existing(caller, user);
        let added = self.add_passkey(None, own, passkey).await;
        assert!(added.expect("an account adds its own passkey"));
        caller
    }

    /// Seeds the account `name` holding `grants`, with an unscoped CLI
    /// session also named `name` that a passkey just proved, and returns the
    /// caller acting with it.
    pub(super) async fn seed_caller(&self, name: &'static str, grants: &Grants) -> Actor<'static> {
        self.seed_auth_user(&user(name), grants).await;
        self.insert_credential(name, &proved(credential(name, CredentialKind::Cli)))
            .await
            .expect("insert credential succeeds");
        Actor::Account(Caller {
            credential_id: name,
            user_id: name,
        })
    }
}
