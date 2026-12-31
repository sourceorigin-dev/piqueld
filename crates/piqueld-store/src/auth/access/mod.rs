//! Grant storage. Each `auth_grants` row grants one permission on one
//! application, or on every application when `application_id` is NULL, to
//! exactly one account, credential, or invitation.
use crate::{Author, Store, StoreError, now_secs};
use piqueld_core::{
    ApplicationId, EnvironmentId,
    access::{AppPermission, Denied, GlobalPermission, Grants, Permission, Scope, Target},
    auth::HostOperator,
};
use sqlx::SqliteConnection;

/// Who a set of grants belongs to.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Holder<'a> {
    /// An account's own access.
    User(&'a str),
    /// The grants a scoped credential is limited to.
    Credential(&'a str),
    /// The access an invitation gives the account it creates.
    Invitation(&'a str),
}

/// Who submits a write. Account callers and host operator sessions are
/// re-read inside the writing transaction, so a concurrent demotion or
/// revocation always wins.
#[derive(Clone, Copy, Debug)]
pub enum Actor<'a> {
    /// The daemon itself or a trusted embedding, e.g. tests; never restricted.
    Daemon,
    /// The host operator, never restricted but recorded as itself, over the
    /// Unix socket or through a browser `session`.
    Operator {
        /// Unix user acting.
        operator: HostOperator,
        /// Browser session it acts through, if any.
        session: Option<&'a str>,
    },
    /// A signed-in caller.
    Account(Caller<'a>),
    /// An automated actor of the daemon, such as sync; never restricted
    /// but recorded as itself.
    System(piqueld_core::sync::SystemActor),
    /// A browser setup session before the first account exists; allowed only
    /// while `auth_setup.initialized` is zero, re-checked in each writing
    /// transaction.
    Setup,
}

/// Who caused a record: an account and the credential it used, or the host
/// operator and its browser session; all absent for the daemon itself.
#[derive(Clone, Copy, Debug, Default)]
pub struct Attribution<'a> {
    /// Account that acted.
    pub user_id: Option<&'a str>,
    /// Credential (or host operator session) it acted with.
    pub credential_id: Option<&'a str>,
    /// The host operator, when it acted instead of an account.
    pub operator: Option<HostOperator>,
    /// The automated actor, when one acted instead.
    pub system: Option<piqueld_core::sync::SystemActor>,
}

impl<'a> Actor<'a> {
    /// Who this actor records as.
    #[must_use]
    pub fn attribution(self) -> Attribution<'a> {
        match self {
            Self::Daemon | Self::Setup => Attribution::default(),
            Self::Operator { operator, session } => Attribution {
                credential_id: session,
                operator: Some(operator),
                ..Attribution::default()
            },
            Self::Account(caller) => Attribution {
                user_id: Some(caller.user_id),
                credential_id: Some(caller.credential_id),
                ..Attribution::default()
            },
            Self::System(system) => Attribution {
                system: Some(system),
                ..Attribution::default()
            },
        }
    }

    /// Re-reads an account caller's ID and grants; `None` for the daemon and
    /// the host operator, which are unrestricted. A host operator session
    /// that ended since authentication is `CredentialRevoked`.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn load(
        self,
        db: &mut SqliteConnection,
    ) -> Result<Option<Authority>, StoreError> {
        match self {
            Self::Daemon | Self::System(_) | Self::Operator { session: None, .. } => Ok(None),
            Self::Operator {
                session: Some(id), ..
            } => {
                let now = now_secs();
                sqlx::query_scalar!(
                    r#"SELECT EXISTS(SELECT 1 FROM auth_operator_sessions WHERE id=?1 AND redeemed=1 AND expires_at>?2) AS "live!: bool""#,
                    id,
                    now
                )
                .fetch_one(db)
                .await
                .map_err(StoreError::database)?
                .then_some(None)
                .ok_or(StoreError::CredentialRevoked)
            }
            Self::Account(caller) => caller.load(db).await.map(Some),
            Self::Setup => {
                let initialized = sqlx::query_scalar!(
                    r#"SELECT initialized AS "initialized: bool" FROM auth_setup WHERE singleton=1"#
                )
                .fetch_one(db)
                .await
                .map_err(StoreError::database)?;
                if initialized {
                    Err(StoreError::CredentialRevoked)
                } else {
                    Ok(None)
                }
            }
        }
    }

    /// Requires an account caller to have confirmed with a passkey recently
    /// (see [`Authority::require_fresh`]) before a sensitive action. The host
    /// operator, the daemon and its automated actors are exempt.
    ///
    /// # Errors
    /// Returns [`Denied::Reauthenticate`], a revoked credential or session,
    /// or storage errors.
    pub(crate) async fn require_fresh(self, db: &mut SqliteConnection) -> Result<(), StoreError> {
        match self.load(db).await? {
            Some(authority) => authority.require_fresh(),
            None => Ok(()),
        }
    }

    /// Checks `permission` against the caller's current grants, on
    /// `application` for application permissions.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn require_on(
        self,
        db: &mut SqliteConnection,
        permission: Permission,
        application: Option<&ApplicationId>,
    ) -> Result<(), StoreError> {
        let Some(authority) = self.load(db).await? else {
            return Ok(());
        };
        match (permission, application) {
            (Permission::App(permission), Some(id)) => authority.grants.require_app(permission, id),
            (permission, _) => authority.grants.require(permission),
        }
        .map_err(StoreError::Denied)
    }

    /// Checks an application permission on the application owning
    /// `environment`, where previews permissions also apply when it is a
    /// preview. An unknown environment is hidden unless the caller holds the
    /// permission on every application.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn require_on_environment(
        self,
        db: &mut SqliteConnection,
        permission: AppPermission,
        environment: &EnvironmentId,
    ) -> Result<(), StoreError> {
        let Some(authority) = self.load(db).await? else {
            return Ok(());
        };
        let owner = Store::environment_owner_on(db, environment).await?;
        authority
            .grants
            .require_change(&[permission], EnvironmentOwner::target(owner.as_ref()))
            .map_err(StoreError::Denied)
    }
}

impl Attribution<'_> {
    /// The host operator's Unix user ID, as stored in `actor_operator_uid`.
    #[must_use]
    pub(crate) fn operator_uid(self) -> Option<u32> {
        self.operator.map(|operator| operator.uid)
    }
}

/// The application owning an environment, and whether the environment is
/// one of its previews.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentOwner {
    /// Owning application.
    pub application: ApplicationId,
    /// Whether the environment is a preview.
    pub preview: bool,
}

impl EnvironmentOwner {
    /// What a request about the environment is checked on: a preview,
    /// where previews permissions also apply, or its application. An
    /// environment that does not exist is [`Target::Unknown`].
    #[must_use]
    pub fn target(owner: Option<&Self>) -> Target<'_> {
        match owner {
            Some(Self {
                application,
                preview: true,
            }) => Target::Preview(application),
            Some(Self { application, .. }) => Target::Id(application),
            None => Target::Unknown,
        }
    }
}

/// The history a caller may read: application events within `applications`,
/// and daemon events when `daemon` is set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visibility {
    /// Applications whose events are visible.
    pub applications: Scope,
    /// Whether daemon-scoped events are visible.
    pub daemon: bool,
}

impl Visibility {
    /// Every event, for the daemon itself.
    pub const ALL: Self = Self {
        applications: Scope::All,
        daemon: true,
    };

    /// The history a holder of `grants` may read: events of applications it
    /// holds `events:read` on, and daemon events with `system:read`.
    ///
    /// # Errors
    /// Returns [`Denied::Missing`] when it may read no history at all.
    pub fn of(grants: &Grants) -> Result<Self, Denied> {
        let visible = Self {
            applications: grants.app_scope(AppPermission::EventsRead),
            daemon: grants.has_global(GlobalPermission::SystemRead),
        };
        if visible.applications.is_empty() && !visible.daemon {
            return Err(Denied::Missing(Permission::App(AppPermission::EventsRead)));
        }
        Ok(visible)
    }
}

/// Binds a scope as a JSON array of application IDs for
/// `(?1 IS NULL OR application_id IN (SELECT value FROM json_each(?1)))`;
/// `None` covers every application.
#[expect(
    clippy::expect_used,
    reason = "A list of strings always serializes to JSON."
)]
pub(crate) fn scope_json(scope: &Scope) -> Option<String> {
    scope.applications().map(|ids| {
        serde_json::to_string(&ids.iter().map(ApplicationId::as_str).collect::<Vec<_>>())
            .expect("application IDs are serialized as a list of strings")
    })
}

/// The signed-in caller of a change, by the credential it authenticated with.
/// Its account and grants are re-read inside the changing transaction, so a
/// concurrent revocation or demotion always takes effect first.
#[derive(Clone, Copy, Debug)]
pub struct Caller<'a> {
    /// Credential that authenticated the request.
    pub credential_id: &'a str,
    /// Account the credential belonged to when the request was
    /// authenticated. Only records who acted; authorization re-reads it.
    pub user_id: &'a str,
}

impl Caller<'_> {
    /// Reads what the caller may do now. A credential revoked, expired or
    /// paused since authentication is `CredentialRevoked`.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(crate) async fn load(self, db: &mut SqliteConnection) -> Result<Authority, StoreError> {
        let now = now_secs();
        let idle = now - super::SESSION_IDLE_SECS;
        let row = sqlx::query!(
            r#"SELECT user_id,kind,authenticated_at,scoped AS "scoped: bool" FROM auth_credentials WHERE id=?1 AND paused_at IS NULL AND (expires_at IS NULL OR expires_at>?2) AND (kind!='browser' OR last_used_at>?3)"#,
            self.credential_id,
            now,
            idle
        )
        .fetch_optional(&mut *db)
        .await
        .map_err(StoreError::database)?
        .ok_or(StoreError::CredentialRevoked)?;
        let proof = super::Proof {
            kind: super::CredentialKind::parse(&row.kind).ok_or(StoreError::Corrupt)?,
            authenticated_at: row.authenticated_at,
        };
        Authority::read(db, row.user_id, self.credential_id, row.scoped, proof).await
    }
}

/// What a credential may do: its account's grants, limited by the
/// credential's own grants when it is scoped, like an API token.
#[derive(Clone, Debug)]
pub(crate) struct Authority {
    /// Account the credential belongs to.
    pub(crate) user_id: String,
    /// Effective grants.
    pub(crate) grants: Grants,
    /// Whether the credential is limited to its own grants.
    pub(crate) scoped: bool,
    /// The credential's class and its last passkey proof.
    pub(super) proof: super::Proof,
}

impl Authority {
    /// Reads the effective grants of `credential_id`, belonging to `user_id`.
    pub(super) async fn read(
        db: &mut SqliteConnection,
        user_id: String,
        credential_id: &str,
        scoped: bool,
        proof: super::Proof,
    ) -> Result<Self, StoreError> {
        let mut grants = Holder::User(&user_id).grants(&mut *db).await?;
        if scoped {
            grants = grants.intersection(&Holder::Credential(credential_id).grants(db).await?);
        }
        Ok(Self {
            user_id,
            grants,
            scoped,
            proof,
        })
    }

    /// Requires a passkey sign-in or step-up on this credential within the
    /// last two minutes (see [`super::Proof::require_fresh`]). Checked inside
    /// the writing transaction, this is the authoritative freshness check.
    ///
    /// # Errors
    /// Returns [`Denied::Reauthenticate`].
    pub(crate) fn require_fresh(&self) -> Result<(), StoreError> {
        self.proof
            .require_fresh(now_secs())
            .map(drop)
            .map_err(StoreError::Denied)
    }

    /// Requires a credential with the account's full access: scoped
    /// credentials cannot create credentials or change their own account, so
    /// they cannot outlive or exceed their own limits.
    pub(crate) fn require_unscoped(&self) -> Result<(), StoreError> {
        if self.scoped {
            Err(StoreError::Denied(Denied::Scoped))
        } else {
            Ok(())
        }
    }

    /// Requires an unscoped credential (see [`Self::require_unscoped`])
    /// holding every grant in `grants`, if any: access it hands out to an
    /// account or a new credential outlives the credential handing it out.
    pub(super) fn may_hand_out(&self, grants: Option<&Grants>) -> Result<(), StoreError> {
        self.require_unscoped()?;
        match grants {
            Some(grants) => self.grants.may_grant(grants).map_err(StoreError::Denied),
            None => Ok(()),
        }
    }
}

impl<'a> Holder<'a> {
    /// The `(user_id, credential_id, invitation_id)` values selecting this
    /// holder: its ID in its own column, `NULL` in the others.
    const fn ids(self) -> (Option<&'a str>, Option<&'a str>, Option<&'a str>) {
        match self {
            Self::User(id) => (Some(id), None, None),
            Self::Credential(id) => (None, Some(id), None),
            Self::Invitation(id) => (None, None, Some(id)),
        }
    }

    /// Reads the holder's grants.
    pub(crate) async fn grants(self, db: &mut SqliteConnection) -> Result<Grants, StoreError> {
        let (user, credential, invitation) = self.ids();
        let rows = sqlx::query!(
            "SELECT permission,application_id FROM auth_grants WHERE user_id IS ?1 AND credential_id IS ?2 AND invitation_id IS ?3",
            user,
            credential,
            invitation
        )
        .fetch_all(db)
        .await
        .map_err(StoreError::database)?;
        let mut grants = Grants::default();
        for row in rows {
            let permission = Permission::parse(&row.permission).ok_or(StoreError::Corrupt)?;
            let scope = match row.application_id {
                None => Scope::All,
                Some(id) => Scope::one(ApplicationId::parse(id).map_err(StoreError::corrupt)?),
            };
            grants
                .grant(permission, &scope)
                .map_err(StoreError::corrupt)?;
        }
        Ok(grants)
    }

    /// Replaces the holder's grants. A grant on an unknown application fails
    /// with `NotFound`.
    pub(crate) async fn replace(
        self,
        db: &mut SqliteConnection,
        grants: &Grants,
    ) -> Result<(), StoreError> {
        let (user, credential, invitation) = self.ids();
        sqlx::query!(
            "DELETE FROM auth_grants WHERE user_id IS ?1 AND credential_id IS ?2 AND invitation_id IS ?3",
            user,
            credential,
            invitation
        )
        .execute(&mut *db)
        .await
        .map_err(StoreError::database)?;
        for grant in grants.to_list() {
            let permission = grant.permission.as_str();
            let applications = grant
                .applications
                .map_or_else(|| vec![None], |ids| ids.into_iter().map(Some).collect());
            for application in applications {
                let application = application.as_ref().map(ApplicationId::as_str);
                sqlx::query!(
                    "INSERT INTO auth_grants(user_id,credential_id,invitation_id,permission,application_id) VALUES(?1,?2,?3,?4,?5)",
                    user,
                    credential,
                    invitation,
                    permission,
                    application
                )
                .execute(&mut *db)
                .await
                .map_err(StoreError::constraint)?;
            }
        }
        Ok(())
    }

    /// Adds `grants` to the holder's existing grants.
    pub(crate) async fn extend(
        self,
        db: &mut SqliteConnection,
        grants: &Grants,
    ) -> Result<(), StoreError> {
        let mut current = self.grants(&mut *db).await?;
        current.extend(grants);
        self.replace(db, &current).await
    }
}

impl Store {
    /// Checks `actor`'s current grants for `permission` on the application
    /// owning `environment`, for requests that write nothing themselves, like
    /// starting a command long after its connection was authorized.
    ///
    /// # Errors
    /// Returns a refusal, a revoked credential, or storage errors.
    pub async fn require_on_environment(
        &self,
        actor: Actor<'_>,
        permission: AppPermission,
        environment: &EnvironmentId,
    ) -> Result<(), StoreError> {
        let mut db = self.connection().await?;
        actor
            .require_on_environment(&mut db, permission, environment)
            .await
    }

    /// Checks `actor`'s current grants for `permission` across the
    /// installation, before a change made elsewhere first, like on GitHub or
    /// Cloudflare, that its store write checks again.
    ///
    /// # Errors
    /// Returns a refusal, a revoked credential, or storage errors.
    pub async fn require_global(
        &self,
        actor: Actor<'_>,
        permission: GlobalPermission,
    ) -> Result<(), StoreError> {
        let mut db = self.connection().await?;
        actor
            .require_on(&mut db, Permission::Global(permission), None)
            .await
    }

    /// `actor`'s current grants: `admin` for unrestricted actors like the
    /// host operator.
    ///
    /// # Errors
    /// Returns a revoked credential or storage errors.
    pub async fn grants(&self, actor: Actor<'_>) -> Result<Grants, StoreError> {
        let mut db = self.connection().await?;
        Ok(actor
            .load(&mut db)
            .await?
            .map_or_else(Grants::admin, |authority| authority.grants))
    }

    /// Notifies after every committed change to accounts, credentials, or
    /// grants, so long-lived connections can recheck their access.
    #[must_use]
    pub fn access_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.access_changes.subscribe()
    }

    /// Commits a change to accounts, credentials, or grants with the record
    /// of its request's `change` (see [`Author::commit_recorded`]), and
    /// notifies [`Self::access_changes`].
    ///
    /// # Errors
    /// Returns a storage error.
    pub(super) async fn commit_access_change(
        &self,
        tx: crate::WriteTransaction<'_>,
        author: impl Into<Author<'_>>,
        change: Option<&str>,
    ) -> Result<(), StoreError> {
        let target = (None, None);
        author.into().commit_recorded(tx, change, target).await?;
        self.access_changes.send_replace(());
        Ok(())
    }

    /// Replaces an account's grants, if `actor` may change that account, holds
    /// every new grant, and is not scoped: access handed to another account
    /// outlives the credential handing it out. Adding `admin`,
    /// `accounts:manage`, `system:operate` or `settings:manage` also needs a
    /// recent passkey sign-in (see [`Grants::escalates`]). Refuses to leave no administrator
    /// able to sign in.
    ///
    /// # Errors
    /// Returns a storage error.
    pub async fn set_user_grants(
        &self,
        author: impl Into<Author<'_>>,
        user_id: &str,
        grants: &Grants,
    ) -> Result<(), StoreError> {
        let author = author.into();
        let actor = author.actor;
        let mut tx = self.begin_immediate().await?;
        let caller = Self::check_account_on(&mut tx, actor, user_id).await?;
        let current = Holder::User(user_id).grants(&mut tx).await?;
        if let Some(caller) = caller {
            caller.may_hand_out(Some(grants))?;
            if grants.escalates(&current) {
                caller.require_fresh()?;
            }
        }
        let how = "by an account change";
        Self::replace_user_grants_on(&mut tx, user_id, grants, actor.attribution(), how).await?;
        Self::require_an_admin(&mut tx).await?;
        let change = (current != *grants).then(|| format!("account {user_id:?} grants ({grants})"));
        self.commit_access_change(tx, author, change.as_deref())
            .await
    }

    /// Checks that `actor` may change the account `user_id`, against both
    /// sides' current grants, and returns an account caller's authority (see
    /// [`Actor::load`]). Scoped callers cannot change their own account, which
    /// needs no permission and would exceed their grants. Unknown accounts are
    /// checked as holding nothing, then reported `NotFound`, so only callers
    /// allowed to manage accounts learn whether one exists.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(super) async fn check_account_on(
        db: &mut SqliteConnection,
        actor: Actor<'_>,
        user_id: &str,
    ) -> Result<Option<Authority>, StoreError> {
        let caller = actor.load(&mut *db).await?;
        if let Some(caller) = caller.as_ref().filter(|caller| caller.user_id == user_id) {
            caller.require_unscoped()?;
        }
        let exists = sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM auth_users WHERE id=?1) AS "exists!: bool""#,
            user_id
        )
        .fetch_one(&mut *db)
        .await
        .map_err(StoreError::database)?;
        if let Some(caller) = &caller {
            let target = Holder::User(user_id).grants(db).await?;
            caller
                .grants
                .may_change_account(caller.user_id == user_id, &target)
                .map_err(StoreError::Denied)?;
        }
        if exists {
            Ok(caller)
        } else {
            Err(StoreError::NotFound)
        }
    }

    /// Refuses `actor` changing an unknown credential, passkey or invitation
    /// as if it belonged to another account holding nothing, like
    /// [`Self::check_account_on`] an unknown account, then reports
    /// `NotFound`: only callers allowed to manage accounts learn whether an
    /// ID exists. A caller whose own credential or session ended since it
    /// authenticated gets `CredentialRevoked`.
    ///
    /// # Errors
    /// Always returns the refusal, `NotFound`, or a storage error.
    pub(super) async fn unknown_on<T>(
        db: &mut SqliteConnection,
        actor: Actor<'_>,
    ) -> Result<T, StoreError> {
        if let Some(caller) = actor.load(db).await? {
            caller
                .grants
                .may_change_account(false, &Grants::default())
                .map_err(StoreError::Denied)?;
        }
        Err(StoreError::NotFound)
    }

    /// Refuses a pending change that would leave no account holding `admin` on
    /// every application together with a passkey to sign in with. The caller
    /// holds the writer lock, so concurrent changes cannot both pass.
    ///
    /// # Errors
    /// Returns a storage error.
    pub(super) async fn require_an_admin(db: &mut SqliteConnection) -> Result<(), StoreError> {
        let exists = sqlx::query_scalar!(
            r#"SELECT EXISTS(SELECT 1 FROM auth_grants g JOIN auth_passkeys p ON p.user_id=g.user_id WHERE g.permission='admin' AND g.application_id IS NULL) AS "exists!: bool""#
        )
        .fetch_one(db)
        .await
        .map_err(StoreError::database)?;
        if exists {
            Ok(())
        } else {
            Err(super::Lockout::LastAdmin.into())
        }
    }
}

#[cfg(test)]
mod tests;
