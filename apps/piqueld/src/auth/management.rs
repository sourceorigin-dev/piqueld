//! Account, passkey, credential, grant, and invitation administration.
//!
//! Every account may manage itself. Changing another account requires
//! `accounts:manage` and every grant that account holds, and grants can only
//! be handed out by someone holding them (see `Grants::may_change_account`).
//! The store re-reads both the caller's and the target's grants inside each
//! change's transaction.
use super::{Auth, AuthError, CredentialKind, DAY, Identity, Result, Secret, now_secs};
use piqueld_core::access::GlobalPermission;
use piqueld_core::access::Grants;
use piqueld_core::api::{HiddenSetupItems, SetupItem};
use piqueld_core::auth::{
    Directory, HostOperator, MAX_BEARER_NAME_BYTES, Manage, Managed, OperatorLink,
};
use piqueld_core::settings::AuthSettings;
use piqueld_core::tailnet::TailnetBinding;
use piqueld_store::{
    AgentState, AuditRequest, Author, Caller, DirectoryView, NewAuthorizationCode, NewInvitation,
};

/// An API token or agent to create, limited to `grants`.
pub(super) struct Bearer<'a> {
    /// `token` or `agent`.
    pub(super) kind: CredentialKind,
    /// Its label.
    pub(super) name: &'a str,
    /// Lifetime in days; `None` never expires.
    pub(super) days: Option<u32>,
    /// Grants it is limited to, which the caller must hold.
    pub(super) grants: &'a Grants,
    /// Tailnet user or tag it is bound to.
    pub(super) tailnet: Option<&'a TailnetBinding>,
}

impl Bearer<'_> {
    /// Why its lifetime exceeds what `settings` allow, if it does.
    fn exceeds(&self, settings: &AuthSettings) -> Option<&'static str> {
        match self.kind {
            CredentialKind::Agent => self
                .days
                .is_none_or(|days| days > settings.max_agent_days)
                .then_some("agent lifetime exceeds this installation's auth.max_agent_days"),
            CredentialKind::Token | CredentialKind::Browser | CredentialKind::Cli => settings
                .max_token_days
                .filter(|limit| self.days.is_none_or(|days| days > *limit))
                .map(|_| "token lifetime exceeds this installation's auth.max_token_days"),
        }
    }
}

impl Auth {
    /// Lists the accounts `viewer` may see: every account, invitation, and
    /// host operator session with `accounts:manage`, otherwise only its own
    /// account. A credential limited to its own grants sees only itself
    /// there, and its account with those grants, not the account's passkeys,
    /// other credentials, or wider grants.
    pub(crate) async fn directory(&self, viewer: &Identity) -> Result<Directory> {
        let view = if viewer.grants.has_global(GlobalPermission::AccountsManage) {
            DirectoryView::All
        } else if viewer.scoped {
            DirectoryView::Credential(viewer.caller()?)
        } else {
            DirectoryView::Account(viewer.caller()?.user_id)
        };
        let mut directory = self.0.store.auth_directory(view).await?;
        if let DirectoryView::Credential(_) = view {
            for account in &mut directory.users {
                account.grants.clone_from(&viewer.grants);
            }
        }
        Ok(directory)
    }
    /// Applies one account change on behalf of `actor` and logs it; the store
    /// records what it changed in the change's transaction, as made through
    /// `request` (see [`AuditRequest`]). The store refuses changes that would
    /// leave no administrator able to sign in.
    ///
    /// Invitation and enrollment links expire after a day and return their
    /// dashboard URL; API tokens return their secret once. Both secrets are
    /// only stored hashed. The host operator may make every change except
    /// those creating links or tokens, which need an issuing account.
    pub(crate) async fn manage(
        &self,
        actor: &Identity,
        request: Option<&AuditRequest>,
        command: Manage,
    ) -> Result<Managed> {
        let action = format!("{command:?}");
        let result = self.apply(actor, request, command).await?;
        tracing::info!(
            actor = ?actor.principal(),
            action,
            "account management action applied"
        );
        Ok(result)
    }
    /// Applies `command` as [`Self::manage`] describes, returning its
    /// result.
    async fn apply(
        &self,
        actor: &Identity,
        request: Option<&AuditRequest>,
        command: Manage,
    ) -> Result<Managed> {
        let store = &self.0.store;
        let by = Author {
            actor: actor.actor(),
            request,
        };
        let caller = || {
            Ok::<_, AuthError>(Author {
                actor: actor.caller()?,
                request,
            })
        };
        let mut result = Managed::default();
        match command {
            Manage::UpdateUser {
                user_id,
                username,
                display_name,
            } => {
                Self::validate_profile(&username, &display_name)?;
                store
                    .update_user(by, &user_id, &username, &display_name)
                    .await?;
            }
            Manage::DeleteUser { user_id, cascade } => {
                store.delete_user(by, &user_id, cascade.into()).await?;
            }
            Manage::RemovePasskey { id, cascade } => {
                store.remove_passkey(by, &id, cascade.into()).await?;
            }
            Manage::RenamePasskey { id, name } => {
                Self::validate_passkey_name(&name)?;
                store.rename_passkey(by, &id, &name).await?;
            }
            Manage::RevokeCredential { id, cascade } => {
                store.revoke_credential(by, &id, cascade.into()).await?;
            }
            Manage::RevokeAll { user_id, cascade } => {
                store
                    .revoke_credentials(by, &user_id, cascade.into())
                    .await?;
            }
            Manage::SetGrants { user_id, grants } => {
                store.set_user_grants(by, &user_id, &grants).await?;
            }
            Manage::SetAgentGrants { id, grants } => {
                store.set_agent_grants(by, &id, &grants).await?;
            }
            Manage::PauseAgent { id } => store.set_agent_state(by, &id, AgentState::Paused).await?,
            Manage::ResumeAgent { id } => {
                store.set_agent_state(by, &id, AgentState::Active).await?;
            }
            Manage::CreateInvitation { grants } => {
                let (secret, invitation) = Self::new_invitation()?;
                store
                    .create_invitation(caller()?, &invitation, &grants)
                    .await?;
                result.invitation_url = Some(self.link("invite", secret.as_str()));
            }
            Manage::CreateEnrollment { user_id } => {
                let (secret, invitation) = Self::new_invitation()?;
                store
                    .create_enrollment(caller()?, &invitation, &user_id)
                    .await?;
                result.invitation_url = Some(self.link("enroll", secret.as_str()));
            }
            Manage::RevokeInvitation { id } => store.revoke_invitation(by, &id).await?,
            Manage::CreateToken {
                grants,
                name,
                days,
                tailnet,
            } => {
                let bearer = Bearer {
                    kind: CredentialKind::Token,
                    name: &name,
                    days,
                    grants: &grants,
                    tailnet: tailnet.as_ref(),
                };
                result.token = Some(self.create_bearer(caller()?, bearer, None).await?);
            }
            Manage::CreateAgent {
                grants,
                name,
                days,
                tailnet,
            } => {
                let bearer = Bearer {
                    kind: CredentialKind::Agent,
                    name: &name,
                    days: Some(days),
                    grants: grants.grants(),
                    tailnet: tailnet.as_ref(),
                };
                result.token = Some(self.create_bearer(caller()?, bearer, None).await?);
            }
        }
        Ok(result)
    }
    /// The setup checklist items `account` hides. Refuses a `viewer` signed
    /// in as anyone else.
    pub(crate) async fn hidden_setup_items(
        &self,
        viewer: &Identity,
        account: &str,
    ) -> Result<HiddenSetupItems> {
        viewer.caller_as(account)?;
        Ok(self.0.store.hidden_setup_items(account).await?)
    }
    /// Hides `item` from the setup checklist of `account`, returning every
    /// item it hides. Refuses an `actor` signed in as anyone else.
    pub(crate) async fn hide_setup_item(
        &self,
        actor: &Identity,
        request: Option<&AuditRequest>,
        account: &str,
        item: SetupItem,
    ) -> Result<HiddenSetupItems> {
        let actor = actor.caller_as(account)?;
        let author = Author { actor, request };
        Ok(self.0.store.hide_setup_item(author, item).await?)
    }
    /// Hides the `items` a browser kept for `account` from before, returning
    /// every item it hides; changes nothing once the account showed every
    /// item again. Refuses an `actor` signed in as anyone else.
    pub(crate) async fn import_setup_items(
        &self,
        actor: &Identity,
        request: Option<&AuditRequest>,
        account: &str,
        items: &HiddenSetupItems,
    ) -> Result<HiddenSetupItems> {
        let actor = actor.caller_as(account)?;
        let author = Author { actor, request };
        Ok(self
            .0
            .store
            .import_setup_items(author, &items.items)
            .await?)
    }
    /// Shows every item on the setup checklist of `account` again. Refuses an
    /// `actor` signed in as anyone else.
    pub(crate) async fn show_setup_items(
        &self,
        actor: &Identity,
        request: Option<&AuditRequest>,
        account: &str,
    ) -> Result<()> {
        let actor = actor.caller_as(account)?;
        let author = Author { actor, request };
        Ok(self.0.store.show_setup_items(author).await?)
    }
    /// Creates an API token or agent for `author`'s own account, returning
    /// its secret. It needs a name of at most 200 bytes and a positive
    /// lifetime, if any, within the installation's `auth.max_token_days` or
    /// `auth.max_agent_days`, and a tailnet binding needs a way to check it.
    /// An agent approved through OAuth is stored with its authorization
    /// `code`, in the same transaction.
    pub(super) async fn create_bearer(
        &self,
        author: Author<'_, Caller<'_>>,
        bearer: Bearer<'_>,
        code: Option<&NewAuthorizationCode<'_>>,
    ) -> Result<String> {
        if bearer.name.is_empty()
            || bearer.name.len() > MAX_BEARER_NAME_BYTES
            || bearer.days == Some(0)
        {
            return Err(AuthError::Invalid(
                "a token or agent requires a name and a positive lifetime",
            ));
        }
        if let Some(exceeded) = bearer.exceeds(&self.0.store.settings().auth) {
            return Err(AuthError::Invalid(exceeded));
        }
        if bearer.tailnet.is_some() && !self.0.tokens.tailnet() {
            return Err(AuthError::Invalid(
                "tailnet bindings need a running Tailscale dashboard node (Settings → Connections → Tailscale, piquelctl tailnet connect, or [tailscale]) or a dashboard hostname (ingress.private.dashboard_hostname)",
            ));
        }
        let expires = bearer.days.map(|days| now_secs() + i64::from(days) * DAY);
        let (secret, credential) =
            Self::new_credential(bearer.kind, bearer.name, expires, Some(bearer.grants))?;
        self.0
            .store
            .create_token(author, &credential, bearer.tailnet, code)
            .await?;
        Ok(secret.as_str().to_owned())
    }
    /// Issues the one-time admin recovery link for `operator`. It is valid
    /// for a day, replaces any earlier link, and registers a new account with
    /// `admin` on every application.
    pub(crate) async fn recover_admin(
        &self,
        operator: HostOperator,
        request: Option<&AuditRequest>,
    ) -> Result<OperatorLink> {
        if !self.0.store.auth_initialized().await? {
            return Err(AuthError::SetupPending);
        }
        let secret = Secret::generate()?;
        let expires_at = now_secs() + DAY;
        self.0
            .store
            .create_recovery(request, &Self::hash(secret.as_str()), expires_at, operator)
            .await?;
        tracing::warn!(uid = operator.uid, "issued an admin recovery link");
        Ok(OperatorLink {
            url: self.link("invite", secret.as_str()),
            expires_at,
        })
    }
    /// Generates a day-long invitation, returning its secret.
    fn new_invitation() -> Result<(Secret, NewInvitation)> {
        let secret = Secret::generate()?;
        let invitation = NewInvitation {
            id: Self::id(),
            secret_hash: Self::hash(secret.as_str()),
            expires_at: now_secs() + DAY,
        };
        Ok((secret, invitation))
    }
    /// A day-long enrollment invitation, and its link at `origin`, which
    /// adds a passkey to an existing account there.
    ///
    /// # Errors
    /// Returns [`AuthError::Random`] without entropy.
    pub(crate) fn enrollment_at(origin: &str) -> Result<(NewInvitation, String)> {
        let (secret, invitation) = Self::new_invitation()?;
        Ok((invitation, Self::link_at(origin, "enroll", secret.as_str())))
    }
    /// Builds a dashboard link carrying `secret` in the `kind` fragment, e.g.
    /// `https://piqueld.example.com/dashboard/auth#invite=<secret>`.
    pub(super) fn link(&self, kind: &str, secret: &str) -> String {
        Self::link_at(self.origin(), kind, secret)
    }
    /// [`Self::link`] for the dashboard at `origin`.
    pub(super) fn link_at(origin: &str, kind: &str, secret: &str) -> String {
        format!("{origin}/dashboard/auth#{kind}={secret}")
    }
}
