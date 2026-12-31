//! Durable opaque sessions, host operator sessions, and short-lived,
//! explicitly approved device logins.
use super::{Auth, AuthError, CredentialKind, DAY, MAX_PENDING, Result, Secret, now_secs};
use piqueld_core::access::{Denied, Grants, Reauthenticate};
use piqueld_core::auth::{
    DeviceClient, DeviceConfirmation, DeviceLoginStatus, DeviceRequest, DeviceStart, DeviceToken,
    HostOperator, OperatorLink, Principal, SensitiveAction, Session, User,
};
use piqueld_store::{
    Actor, AuditRequest, Author, Caller, Cascade, NewCredential, Proof, StoreError,
};
use std::collections::{HashMap, hash_map::Entry};

/// Why the host operator can't do what only an account does.
const NOT_AN_ACCOUNT: &str =
    "the host operator is not an account; sign in with an account to do this";
/// Seconds an approval's passkey proof must stay recent beyond approving:
/// the CLI's poll issues the login seconds later and checks the proof again,
/// so a proof about to lapse asks to confirm now rather than failing then.
const APPROVAL_MARGIN_SECS: i64 = 30;
/// Seconds a host operator sign-in link stays redeemable.
const OPERATOR_LINK_LIFETIME: i64 = 600;
/// Seconds between refreshes of a credential's last-used time.
const TOUCH_INTERVAL: i64 = 60;
/// Seconds a host operator browser session lasts.
pub(crate) const OPERATOR_SESSION_LIFETIME: i64 = 12 * 3600;

/// The authenticated caller, what proved it, and what it may do.
#[derive(Clone)]
pub struct Identity {
    /// Who is acting and how it authenticated.
    pub credential: Credential,
    /// Effective grants, read when the request was authenticated.
    pub grants: Grants,
    /// Whether the credential is limited to its own grants, like an API
    /// token; such credentials cannot create credentials.
    pub scoped: bool,
    /// Tailnet user or tag the credential is bound to, if any.
    pub tailnet: Option<piqueld_core::tailnet::TailnetBinding>,
    /// The access token that authenticated this MCP request, if any.
    pub oauth: Option<OAuthAccess>,
}

/// An OAuth token's audience and lookup key, without the bearer secret.
#[derive(Clone)]
pub struct OAuthAccess {
    /// The token is valid only at this MCP endpoint and on its tool requests.
    pub(crate) resource: String,
    /// Rechecked during subscriptions, since the token can expire before its agent.
    pub(crate) hash: String,
}

/// A credential's secret resolved by [`Auth::identify`].
pub(crate) struct Identified {
    /// The caller.
    pub(crate) identity: Identity,
    /// Last recorded use, in Unix seconds; now for host operator sessions,
    /// which have no idle timeout.
    pub(crate) last_used_at: i64,
    /// Whether the credential is a paused agent, which
    /// [`Auth::authenticate`] refuses.
    pub(crate) paused: bool,
}

/// What authenticated a request.
#[derive(Clone)]
pub enum Credential {
    /// One of an account's credentials: a session, CLI login, or token.
    Account {
        /// The account.
        user: User,
        /// Credential ID.
        id: String,
        /// Class of that credential and its last passkey proof.
        proof: Proof,
    },
    /// The host operator: the kernel's peer credentials on a token-less Unix
    /// socket request, or a browser `session` opened with a sign-in link.
    Operator {
        /// Unix user acting.
        operator: HostOperator,
        /// Browser session ID, if any.
        session: Option<String>,
    },
}

impl Identity {
    /// The host operator with `admin` on every application, through a
    /// browser `session` or (without one) the Unix socket.
    #[must_use]
    pub fn operator(operator: HostOperator, session: Option<String>) -> Self {
        Self {
            credential: Credential::Operator { operator, session },
            grants: Grants::admin(),
            scoped: false,
            tailnet: None,
            oauth: None,
        }
    }
    /// Who is acting, as clients see it.
    #[must_use]
    pub fn principal(&self) -> Principal {
        match &self.credential {
            Credential::Account { user, .. } => Principal::User(user.clone()),
            Credential::Operator { operator, .. } => Principal::Operator(*operator),
        }
    }
    /// Who is signed in and what it may do, as `GET /auth/me` reports it.
    #[must_use]
    pub fn session(&self) -> Session {
        Session {
            principal: self.principal(),
            grants: self.grants.clone(),
            scoped: self.scoped,
        }
    }
    /// The signed-in account; `None` for the host operator.
    #[must_use]
    pub const fn user(&self) -> Option<&User> {
        match &self.credential {
            Credential::Account { user, .. } => Some(user),
            Credential::Operator { .. } => None,
        }
    }
    /// The account and credential ID of a caller confirming its `kind` of
    /// credential with a passkey. The host operator needs no confirmation,
    /// API tokens and agents can never be confirmed, and the other kind fails with
    /// `elsewhere`, which says how it confirms.
    pub(super) fn confirmable(
        &self,
        kind: CredentialKind,
        elsewhere: &'static str,
    ) -> Result<(&User, &str)> {
        let Credential::Account { user, id, proof } = &self.credential else {
            return Err(AuthError::Invalid(
                "the host operator needs no passkey confirmation",
            ));
        };
        match proof.kind {
            CredentialKind::Token | CredentialKind::Agent => {
                Err(Denied::Reauthenticate(Reauthenticate::Token).into())
            }
            confirmed if confirmed == kind => Ok((user, id)),
            CredentialKind::Browser | CredentialKind::Cli => Err(AuthError::Invalid(elsewhere)),
        }
    }
    /// Who is acting, as history messages name it: the account's username
    /// or `host operator (uid N)`.
    #[must_use]
    pub fn who(&self) -> String {
        match &self.credential {
            Credential::Account { user, .. } => user.username.clone(),
            Credential::Operator { operator, .. } => operator.to_string(),
        }
    }
    /// The credential or host operator session that authenticated the
    /// request; `None` for the host operator over the Unix socket.
    #[must_use]
    pub fn credential_id(&self) -> Option<&str> {
        match &self.credential {
            Credential::Account { id, .. } => Some(id),
            Credential::Operator { session, .. } => session.as_deref(),
        }
    }
    /// The host operator acting over the Unix socket without any credential;
    /// `None` for accounts and operator browser sessions.
    #[must_use]
    pub const fn socket_operator(&self) -> Option<HostOperator> {
        match &self.credential {
            Credential::Operator {
                operator,
                session: None,
            } => Some(*operator),
            Credential::Account { .. } | Credential::Operator { .. } => None,
        }
    }
    /// Class of the credential: host operator sessions are browser sessions.
    #[must_use]
    pub const fn kind(&self) -> Option<CredentialKind> {
        match &self.credential {
            Credential::Account { proof, .. } => Some(proof.kind),
            Credential::Operator { session, .. } if session.is_some() => {
                Some(CredentialKind::Browser)
            }
            Credential::Operator { .. } => None,
        }
    }
    /// Refuses a sensitive action early unless the caller confirmed with a
    /// passkey recently (see [`Proof::require_fresh`]); the host operator is
    /// exempt. The store rechecks this when the action commits.
    ///
    /// # Errors
    /// Returns [`AuthError::Denied`] with [`Denied::Reauthenticate`].
    pub fn require_fresh(&self) -> Result<()> {
        match &self.credential {
            Credential::Account { .. } => self.fresh_proof(0).map(drop),
            Credential::Operator { .. } => Ok(()),
        }
    }
    /// When a passkey last proved this account caller present, which must
    /// stay recent for `margin` more seconds (see [`Proof::require_fresh`]).
    ///
    /// # Errors
    /// Returns [`AuthError::Denied`] with [`Denied::Reauthenticate`], or
    /// [`AuthError::Invalid`] for the host operator, which has no passkey.
    pub fn fresh_proof(&self, margin: i64) -> Result<i64> {
        match &self.credential {
            Credential::Account { proof, .. } => Ok(proof.require_fresh(now_secs() + margin)?),
            Credential::Operator { .. } => Err(AuthError::Invalid(NOT_AN_ACCOUNT)),
        }
    }
    /// This caller, for changes that re-read its grants in their transaction.
    #[must_use]
    pub fn actor(&self) -> Actor<'_> {
        match &self.credential {
            Credential::Account { user, id, .. } => Actor::Account(Caller {
                credential_id: id,
                user_id: &user.id,
            }),
            Credential::Operator { operator, session } => Actor::Operator {
                operator: *operator,
                session: session.as_deref(),
            },
        }
    }
    /// This caller as an account, for actions that create something owned
    /// by or issued from an account.
    /// # Errors
    /// Returns [`AuthError::Invalid`] for the host operator.
    pub fn caller(&self) -> Result<Caller<'_>> {
        match self.actor() {
            Actor::Account(caller) => Ok(caller),
            Actor::Daemon | Actor::Operator { .. } | Actor::System(_) | Actor::Setup => {
                Err(AuthError::Invalid(NOT_AN_ACCOUNT))
            }
        }
    }
    /// This caller as `account`, for requests that name the account they act
    /// for, so one a page sends after another account signed in changes
    /// nothing.
    /// # Errors
    /// Returns [`AuthError::Invalid`] for the host operator and any other
    /// account.
    pub fn caller_as(&self, account: &str) -> Result<Caller<'_>> {
        let caller = self.caller()?;
        if caller.user_id == account {
            Ok(caller)
        } else {
            Err(AuthError::Invalid(
                "the request is for another account than the one signed in; reload the page",
            ))
        }
    }
}
/// A pending device login, following the OAuth device authorization flow.
pub(super) struct Device {
    /// The client that started the login.
    client: DeviceClient,
    /// Short code the user types in the dashboard, e.g. `ABCD-EF23`.
    user_code: String,
    /// Peer address that started the login; `None` for the Unix socket.
    requester: Option<std::net::IpAddr>,
    /// When the login started, in Unix seconds.
    created: i64,
    /// When the login expires, in Unix seconds.
    expires: i64,
    /// Earliest time the CLI may poll again without receiving `slow_down`.
    pub(super) next_poll: i64,
    /// What the approver decided; `None` while pending.
    pub(super) decision: Option<Decision>,
    /// Grants the issued CLI session is limited to; `None` for the approver's
    /// full access.
    grants: Option<Grants>,
    /// The session to issue, prepared by the first poll after approval,
    /// which then tries to store it; set means that attempt began (see
    /// [`Auth::device_poll`]).
    pub(super) prepared: Option<Prepared>,
    /// Whether a poll is issuing the session (see [`Issuing`]).
    issuing: bool,
    /// Whether any poll began to issue the session or confirm the login, so
    /// that it may have, even if its answer was lost.
    collected: bool,
    /// Set when the request confirms an existing CLI login with a passkey
    /// instead of signing in a new one.
    confirms: Option<Confirmation>,
}

/// An approver's decision on a device request.
pub(super) enum Decision {
    /// Approved by this session; the issued token belongs to its owner.
    Approved(Approval),
    /// Denied: the next poll answers `denied` and ends the request.
    Denied,
}

/// What the poll of an approved device request does.
enum Approved {
    /// Confirms this existing CLI login.
    Confirm(Confirmation),
    /// Issues a session limited to `grants`, from its `prepared` secret;
    /// `retry` when an earlier poll began storing it.
    Issue {
        /// Grants the issued session is limited to; `None` for the approver's full access.
        grants: Option<Grants>,
        /// The session to issue, with its secret.
        prepared: Prepared,
        /// Whether an earlier poll began storing the session.
        retry: bool,
    },
}

/// An existing CLI login a device request confirms, for one action.
#[derive(Clone)]
struct Confirmation {
    /// The CLI login, which only its own account may confirm.
    credential_id: String,
    /// Account whose login is confirmed.
    user: User,
    /// Sensitive action the confirmation allows.
    action: SensitiveAction,
}

impl Device {
    /// The requesting address, as logs name it, or `unix-socket`.
    fn requester_label(&self) -> String {
        self.requester
            .map_or_else(|| "unix-socket".to_owned(), |address| address.to_string())
    }
}

impl Confirmation {
    /// The login and action, as the CLI and the approval page show them.
    fn shown(&self) -> DeviceConfirmation {
        DeviceConfirmation {
            action: self.action,
            login: self.credential_id.clone(),
        }
    }
}

/// Who approved a device login, and when their passkey last proved them
/// present, which the issued CLI session inherits.
#[derive(Clone)]
pub(super) struct Approval {
    /// ID of the browser session that approved.
    credential_id: String,
    /// ID of the account that approved.
    user_id: String,
    /// When the approver's passkey last proved them present, in Unix seconds.
    pub(super) authenticated_at: i64,
}

/// The CLI session an approved device login issues, with its secret.
#[derive(Clone)]
pub(super) struct Prepared {
    /// Bearer secret answered to the client.
    pub(super) token: String,
    /// Credential ID the session is stored under.
    id: String,
    /// Session name, naming the client that signed in.
    name: &'static str,
    /// Absolute expiry in Unix seconds.
    expires_at: i64,
}

impl Prepared {
    /// The credential to store for the session, limited to `grants`, proved
    /// when the approval was.
    pub(super) fn credential<'a>(
        &self,
        grants: Option<&'a Grants>,
        approval: &Approval,
    ) -> NewCredential<'a> {
        NewCredential {
            id: self.id.clone(),
            secret_hash: Auth::hash(&self.token),
            kind: CredentialKind::Cli,
            name: self.name,
            expires_at: Some(self.expires_at),
            grants,
            authenticated_at: Some(approval.authenticated_at),
        }
    }
}

/// An approved device login whose session a poll is issuing, marked so no
/// concurrent poll issues or answers it too. Dropped unfinished, when the
/// poll fails or is cancelled, it makes the login pollable again.
struct Issuing<'a> {
    /// All pending device logins, by the hash of their device code.
    devices: &'a parking_lot::Mutex<HashMap<String, Device>>,
    /// The login's key; `None` once finished.
    key: Option<String>,
}

impl Issuing<'_> {
    /// Removes the login once its session was answered, so it is answered
    /// once, or refused.
    fn finish(mut self) {
        if let Some(key) = self.key.take() {
            self.devices.lock().remove(&key);
        }
    }
}

impl Drop for Issuing<'_> {
    fn drop(&mut self) {
        let Some(key) = &self.key else {
            return;
        };
        if let Some(device) = self.devices.lock().get_mut(key) {
            device.issuing = false;
        }
    }
}

impl Auth {
    /// Resolves a bearer or cookie secret to its live credential and owner,
    /// or to a host operator session.
    ///
    /// Secrets that are neither 43 characters (issued before the prefix) nor
    /// `pqd_` followed by 43 are rejected without a database lookup.
    /// An account credential's last-used time is refreshed at most once per
    /// minute.
    pub(crate) async fn authenticate(&self, secret: &str) -> Result<Identity> {
        let Identified {
            identity,
            last_used_at,
            paused,
        } = self.identify(secret).await?;
        if paused {
            return Err(AuthError::AgentPaused);
        }
        if let Credential::Account { id, .. } = &identity.credential
            && last_used_at <= now_secs() - TOUCH_INTERVAL
            && self.claim_touch(id)
            && !self.0.store.touch_credential(id).await?
        {
            return Err(AuthError::Unauthorized);
        }
        Ok(identity)
    }
    /// Claims the refresh of credential `id`'s last-used time for the next
    /// [`TOUCH_INTERVAL`]. Concurrent requests that all read a stale time
    /// then leave the write to the first, rather than each queueing for the
    /// writer; `identify` has checked their credential either way. A claim
    /// whose refresh failed or was cancelled still holds for the interval,
    /// which is harmless: the next request after it refreshes, long before
    /// the 24-hour idle limit could end a browser session.
    fn claim_touch(&self, id: &str) -> bool {
        let now = now_secs();
        let mut touched = self.0.touched.lock();
        touched.retain(|_, at| *at > now - TOUCH_INTERVAL);
        if touched.contains_key(id) {
            return false;
        }
        touched.insert(id.to_owned(), now);
        true
    }
    /// Resolves a live credential's secret to its caller, without refreshing
    /// it or refusing a paused agent. Refused requests use this directly, so
    /// they are attributed without keeping a session alive.
    pub(crate) async fn identify(&self, secret: &str) -> Result<Identified> {
        let prefixed = secret.starts_with(super::CREDENTIAL_PREFIX)
            && secret.len() == super::CREDENTIAL_PREFIX.len() + 43;
        if secret.len() != 43 && !prefixed {
            return Err(AuthError::Unauthorized);
        }
        let hash = Self::hash(secret);
        let Some(owner) = self.0.store.credential_owner(&hash).await? else {
            let (session, operator) = self
                .0
                .store
                .operator_session(&hash)
                .await?
                .ok_or(AuthError::Unauthorized)?;
            return Ok(Identified {
                identity: Identity::operator(operator, Some(session)),
                last_used_at: now_secs(),
                paused: false,
            });
        };
        let identity = Identity {
            credential: Credential::Account {
                user: owner.user,
                id: owner.credential_id,
                proof: owner.proof,
            },
            grants: owner.grants,
            scoped: owner.scoped,
            tailnet: owner.tailnet,
            oauth: owner
                .resource
                .map(|resource| OAuthAccess { resource, hash }),
        };
        Ok(Identified {
            identity,
            last_used_at: owner.last_used_at,
            paused: owner.paused,
        })
    }
    /// Revokes the credential or host operator session used for the current
    /// request; the host operator over the Unix socket has none. One revoked
    /// since the request authenticated counts as signed out. Logging out
    /// never revokes what the credential issued.
    pub(crate) async fn logout(
        &self,
        identity: &Identity,
        request: Option<&AuditRequest>,
    ) -> Result<()> {
        if let Some(id) = identity.credential_id() {
            let author = Author {
                actor: identity.actor(),
                request,
            };
            let revoke = self.0.store.revoke_credential(author, id, Cascade::No);
            match revoke.await {
                Ok(()) | Err(StoreError::NotFound) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
    /// Issues a one-time link that signs a browser in as `operator`, valid
    /// for ten minutes, and raises a security event. Only its secret's hash
    /// is stored.
    pub(crate) async fn sign_in_link(
        &self,
        operator: HostOperator,
        request: Option<&AuditRequest>,
    ) -> Result<OperatorLink> {
        let secret = Secret::generate()?;
        let expires_at = now_secs() + OPERATOR_LINK_LIFETIME;
        self.0
            .store
            .create_operator_link(
                request,
                &Self::id(),
                &Self::hash(secret.as_str()),
                expires_at,
                operator,
            )
            .await?;
        tracing::warn!(uid = operator.uid, "issued a host operator sign-in link");
        Ok(OperatorLink {
            url: self.link("operator", secret.as_str()),
            expires_at,
        })
    }
    /// Redeems a host operator sign-in link, returning the operator and the
    /// secret of its new browser session. Used, expired, and unknown links
    /// are unauthorized.
    pub(crate) async fn operator_sign_in(
        &self,
        secret: &str,
        request: Option<&AuditRequest>,
    ) -> Result<(HostOperator, Secret)> {
        let token = Secret::credential()?;
        let expires_at = now_secs() + OPERATOR_SESSION_LIFETIME;
        let (_, operator) = self
            .0
            .store
            .redeem_operator_link(
                request,
                &Self::hash(secret),
                &Self::hash(token.as_str()),
                expires_at,
            )
            .await?
            .ok_or(AuthError::Unauthorized)?;
        tracing::info!(
            uid = operator.uid,
            "host operator signed in to the dashboard"
        );
        Ok((operator, token))
    }
    /// Starts a device login for `client`, valid for ten minutes.
    ///
    /// Returns a secret device code for the client to poll with and a unique,
    /// unambiguous user code (no `I`, `O`, `0`, or `1`) for the user to approve in
    /// the dashboard. Only the device code's hash is kept. With `grants`, the
    /// issued session is limited to them.
    pub(crate) fn device_start(
        &self,
        requester: Option<std::net::IpAddr>,
        grants: Option<Grants>,
        client: DeviceClient,
    ) -> Result<DeviceStart> {
        self.start_device(requester, grants, None, client)
    }
    /// Starts a device request that confirms the caller's own CLI login with
    /// a passkey before `action`, through the same code and dashboard page as
    /// signing in. Approving it marks that login as signed in when the
    /// approver's passkey last proved them present; it issues no session.
    /// API tokens can never be confirmed; browser sessions confirm directly.
    pub(crate) fn device_confirm(
        &self,
        identity: &Identity,
        requester: Option<std::net::IpAddr>,
        action: SensitiveAction,
        client: DeviceClient,
    ) -> Result<DeviceStart> {
        let (user, id) = identity.confirmable(
            CredentialKind::Cli,
            "browser sessions confirm with a passkey through /auth/reauthenticate",
        )?;
        let confirms = Confirmation {
            credential_id: id.to_owned(),
            user: user.clone(),
            action,
        };
        self.start_device(requester, None, Some(confirms), client)
    }
    /// Stores a pending device request from `client`, signing in a new
    /// login limited to `grants`, or confirming an existing one.
    fn start_device(
        &self,
        requester: Option<std::net::IpAddr>,
        grants: Option<Grants>,
        confirms: Option<Confirmation>,
        client: DeviceClient,
    ) -> Result<DeviceStart> {
        let shown = confirms.as_ref().map(Confirmation::shown);
        let mut devices = self.0.devices.lock();
        devices.retain(|_, device| device.expires > now_secs());
        if devices.len() >= MAX_PENDING {
            return Err(AuthError::Busy);
        }
        let device_code = Secret::generate()?.as_str().to_owned();
        let user_code = loop {
            let bytes = Self::random::<8>()?;
            let alphabet = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
            let mut code: String = bytes
                .iter()
                .map(|byte| char::from(alphabet[usize::from(*byte) % alphabet.len()]))
                .collect();
            code.insert(4, '-');
            if !devices.values().any(|device| device.user_code == code) {
                break code;
            }
        };
        let now = now_secs();
        devices.insert(
            Self::hash(&device_code),
            Device {
                client,
                user_code: user_code.clone(),
                requester,
                created: now,
                expires: now + 600,
                next_poll: 0,
                decision: None,
                grants: grants.clone(),
                prepared: None,
                issuing: false,
                collected: false,
                confirms,
            },
        );
        let verification_uri = format!("{}/dashboard/auth#device", self.origin());
        Ok(DeviceStart {
            device_code,
            verification_uri_complete: Some(format!("{verification_uri}={user_code}")),
            verification_uri,
            user_code,
            expires_in: 600,
            interval: 5,
            requester: requester.map(|address| address.to_string()),
            grants,
            confirms: shown,
            client: Some(client),
        })
    }
    /// Finds a live, undecided request by the code the user typed. Requests
    /// confirming another account's CLI login look like no request at all.
    fn pending_device<'a>(
        devices: &'a mut HashMap<String, Device>,
        code: &str,
        identity: &Identity,
    ) -> Result<&'a mut Device> {
        let normalized = code.trim().to_ascii_uppercase();
        let viewer = identity.user().map(|user| user.id.as_str());
        let device = devices
            .values_mut()
            .find(|device| device.user_code == normalized && device.expires > now_secs())
            .filter(|device| {
                device
                    .confirms
                    .as_ref()
                    .is_none_or(|confirms| Some(confirms.user.id.as_str()) == viewer)
            })
            .ok_or(AuthError::Invalid("device code is invalid or expired"))?;
        match device.decision {
            None => {}
            Some(Decision::Approved(_)) => {
                return Err(AuthError::Invalid("device code has already been approved"));
            }
            Some(Decision::Denied) => {
                return Err(AuthError::Invalid("device code has already been denied"));
            }
        }
        Ok(device)
    }
    /// Describes a pending request so the approver can check where it came
    /// from. A request confirming a CLI login is only shown to that login's
    /// account.
    pub(crate) fn device_inspect(&self, code: &str, identity: &Identity) -> Result<DeviceRequest> {
        let mut devices = self.0.devices.lock();
        let device = Self::pending_device(&mut devices, code, identity)?;
        let now = now_secs();
        Ok(DeviceRequest {
            user_code: device.user_code.clone(),
            requester: device.requester.map(|address| address.to_string()),
            age: u32::try_from(now - device.created).unwrap_or(0),
            expires_in: u32::try_from(device.expires - now).unwrap_or(0),
            grants: device.grants.clone(),
            confirms: device.confirms.as_ref().map(Confirmation::shown),
            client: device.client,
        })
    }
    /// Marks a pending device login as approved by the caller's credential,
    /// which must belong to an account, have its full access, hold any
    /// requested grants, and have recently signed in with a passkey. All are
    /// checked again when the session is issued, against the passkey proof
    /// recorded here. Returns the client the request is for.
    pub(crate) fn device_approve(&self, code: &str, identity: &Identity) -> Result<DeviceClient> {
        let caller = identity.caller()?;
        if identity.scoped {
            return Err(Denied::Scoped.into());
        }
        let authenticated_at = identity.fresh_proof(APPROVAL_MARGIN_SECS)?;
        let mut devices = self.0.devices.lock();
        let device = Self::pending_device(&mut devices, code, identity)?;
        if let Some(grants) = &device.grants {
            identity.grants.may_grant(grants)?;
        }
        device.decision = Some(Decision::Approved(Approval {
            credential_id: caller.credential_id.to_owned(),
            user_id: caller.user_id.to_owned(),
            authenticated_at,
        }));
        tracing::info!(
            user_id = %caller.user_id,
            client = %device.client,
            requester = %device.requester_label(),
            "approved device login"
        );
        Ok(device.client)
    }
    /// Denies a pending device request the caller can see: its next poll
    /// answers `denied` and ends it. Needs no recent passkey sign-in, and the
    /// host operator may deny too; credentials limited to their own grants are
    /// refused. Returns the client the request is for.
    pub(crate) fn device_deny(&self, code: &str, identity: &Identity) -> Result<DeviceClient> {
        if identity.scoped {
            return Err(Denied::Scoped.into());
        }
        let mut devices = self.0.devices.lock();
        let device = Self::pending_device(&mut devices, code, identity)?;
        device.decision = Some(Decision::Denied);
        tracing::info!(
            by = %identity.who(),
            client = %device.client,
            requester = %device.requester_label(),
            "denied device login"
        );
        Ok(device.client)
    }
    /// Cancels the device request started with secret `code`: it can no longer
    /// be approved, and an approval not yet polled issues nothing. Refused once
    /// a poll may have issued its session or confirmed its login. Unknown or
    /// expired codes are unauthorized. Returns the client the request was for.
    pub(crate) fn device_cancel(&self, code: &str) -> Result<DeviceClient> {
        let mut devices = self.0.devices.lock();
        let Entry::Occupied(entry) = devices.entry(Self::hash(code)) else {
            return Err(AuthError::Unauthorized);
        };
        if entry.get().expires <= now_secs() {
            entry.remove();
            return Err(AuthError::Unauthorized);
        }
        if entry.get().collected {
            return Err(AuthError::Invalid(
                "the approved login may already have been issued or confirmed",
            ));
        }
        let device = entry.remove();
        tracing::info!(
            client = %device.client,
            requester = %device.requester_label(),
            "cancelled device login"
        );
        Ok(device.client)
    }
    /// Polls a device login by its secret device code.
    ///
    /// Returns `slow_down` when polled faster than every five seconds,
    /// `authorization_pending` until a decision, `complete` with a 30-day CLI
    /// token once approved, and `denied` once denied. The last two remove the
    /// request so it cannot be reused; expired or unknown codes are unauthorized.
    ///
    /// The first poll after approval prepares the session (see [`Prepared`]) and
    /// stores it, while concurrent polls answer `authorization_pending`. After a
    /// failed or cancelled poll, the next answers the prepared session if it is
    /// stored and live, else refuses the login (401) and the CLI signs in again.
    pub(crate) async fn device_poll(
        &self,
        code: &str,
        request: Option<&AuditRequest>,
    ) -> Result<DeviceToken> {
        let pending = |status: DeviceLoginStatus| DeviceToken {
            status: status.into(),
            token: None,
            user: None,
        };
        let key = Self::hash(code);
        let (approver, next) = {
            let mut devices = self.0.devices.lock();
            let Entry::Occupied(mut entry) = devices.entry(key.clone()) else {
                return Err(AuthError::Unauthorized);
            };
            let now = now_secs();
            let device = entry.get_mut();
            if device.expires <= now {
                entry.remove();
                return Err(AuthError::Unauthorized);
            }
            if device.next_poll > now {
                return Ok(pending(DeviceLoginStatus::SlowDown));
            }
            device.next_poll = now + 5;
            let approver = match &device.decision {
                Some(Decision::Approved(approver)) if !device.issuing => approver.clone(),
                Some(Decision::Denied) => {
                    entry.remove();
                    return Ok(pending(DeviceLoginStatus::Denied));
                }
                Some(Decision::Approved(_)) | None => {
                    return Ok(pending(DeviceLoginStatus::AuthorizationPending));
                }
            };
            let next = match &device.confirms {
                Some(confirms) => Approved::Confirm(confirms.clone()),
                None => Approved::Issue {
                    retry: device.prepared.is_some(),
                    prepared: match &device.prepared {
                        Some(prepared) => prepared.clone(),
                        None => device
                            .prepared
                            .insert(Self::prepare(device.client)?)
                            .clone(),
                    },
                    grants: device.grants.clone(),
                },
            };
            device.issuing = true;
            device.collected = true;
            (approver, next)
        };
        let issuing = Issuing {
            devices: &self.0.devices,
            key: Some(key),
        };
        let (grants, prepared, retry) = match next {
            Approved::Confirm(confirms) => {
                return self
                    .confirm_login(&approver, confirms, issuing, request)
                    .await;
            }
            Approved::Issue {
                grants,
                prepared,
                retry,
            } => (grants, prepared, retry),
        };
        let user = if retry {
            let hash = Self::hash(&prepared.token);
            match self.0.store.credential_owner(&hash).await? {
                Some(owner) if owner.credential_id == prepared.id => owner.user,
                _ => {
                    issuing.finish();
                    return Err(AuthError::Unauthorized);
                }
            }
        } else {
            let caller = Caller {
                credential_id: &approver.credential_id,
                user_id: &approver.user_id,
            };
            let credential = prepared.credential(grants.as_ref(), &approver);
            let author = Author {
                actor: caller,
                request,
            };
            let issued = self.0.store.issue_for_credential_owner(author, &credential);
            match issued.await {
                Ok(user) => user.ok_or(AuthError::Unauthorized)?,
                Err(error @ StoreError::Denied(_)) => {
                    issuing.finish();
                    return Err(error.into());
                }
                Err(error) => return Err(error.into()),
            }
        };
        issuing.finish();
        Ok(DeviceToken {
            status: DeviceLoginStatus::Complete.into(),
            token: Some(prepared.token),
            user: Some(user),
        })
    }
    /// Marks the CLI login an approved request confirms as signed in when its
    /// approval's passkey proof was, completing the request without a token.
    /// A login revoked meanwhile is unauthorized, and an approval whose proof
    /// is no longer recent is refused, as when issuing a session; both end
    /// the request. Any other failure, such as a busy store, leaves it to the
    /// next poll, as `issuing` does when dropped.
    async fn confirm_login(
        &self,
        approval: &Approval,
        confirms: Confirmation,
        issuing: Issuing<'_>,
        request: Option<&AuditRequest>,
    ) -> Result<DeviceToken> {
        let approver = Author {
            actor: Caller {
                credential_id: &approval.credential_id,
                user_id: &approval.user_id,
            },
            request,
        };
        let confirmed = self.0.store.confirm_login(
            approver,
            &confirms.credential_id,
            approval.authenticated_at,
        );
        match confirmed.await {
            Ok(true) => issuing.finish(),
            Ok(false) => {
                issuing.finish();
                return Err(AuthError::Unauthorized);
            }
            Err(error @ StoreError::Denied(_)) => {
                issuing.finish();
                return Err(error.into());
            }
            Err(error) => return Err(error.into()),
        }
        tracing::info!(
            user_id = %confirms.user.id,
            action = confirms.action.description(),
            "confirmed CLI login with passkey"
        );
        Ok(DeviceToken {
            status: DeviceLoginStatus::Complete.into(),
            token: None,
            user: Some(confirms.user),
        })
    }
    /// Prepares the 30-day CLI session a device login from `client` issues,
    /// named after it.
    fn prepare(client: DeviceClient) -> Result<Prepared> {
        let expires_at = now_secs() + 30 * DAY;
        let name = client.session_name();
        let (token, credential) =
            Self::new_credential(CredentialKind::Cli, name, Some(expires_at), None)?;
        Ok(Prepared {
            token: token.as_str().to_owned(),
            id: credential.id,
            name,
            expires_at,
        })
    }
}
