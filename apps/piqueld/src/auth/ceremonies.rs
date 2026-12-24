//! Fixed `WebAuthn` policy: discoverable credentials, required user verification,
//! exact origin/RP binding, and server-side single-use ceremony state.
use super::{
    Auth, AuthError, BROWSER_SESSION_LIFETIME, CEREMONY_LIFETIME, CredentialKind, Identity,
    MAX_PENDING, Result, Secret, now_secs,
};
use base64::Engine;
use piqueld_core::access::Denied;
use piqueld_core::auth::{Ceremony, CeremonyFinish, RegistrationStart, User};
use piqueld_store::{AuditRequest, Author, Invitation, NewPasskey, PasskeyOwner};
use webauthn_rs_core::proto::{
    AuthenticationState, Credential, PublicKeyCredential, RegistrationState, UserVerificationPolicy,
};

/// Server-side state of one started ceremony, redeemable once before `expires`.
pub(super) struct Pending {
    /// When the ceremony expires, in Unix seconds.
    pub(super) expires: i64,
    /// Hash of the per-ceremony browser cookie secret, so only the browser that
    /// started the ceremony can finish it.
    binding: String,
    /// What the ceremony does once the browser answers.
    kind: Kind,
}
/// The ceremony-specific state needed to verify the browser's response.
enum Kind {
    /// Adds a passkey to the signed-in user, or redeems the setup secret or
    /// invitation whose hash `invitation` holds: creating `user`, or adding to
    /// it for enrollment links.
    Register {
        /// State of the registration, from its start.
        state: RegistrationState,
        /// User the passkey is registered for.
        user: User,
        /// Invitation being redeemed, if the registration redeems one.
        invitation: Option<String>,
        /// Display name for the new passkey.
        name: String,
    },
    /// Signs a user in with a passkey.
    Login(AuthenticationState),
    /// Confirms the browser session `credential_id` with one of its
    /// account's passkeys, making it fresh for sensitive actions.
    Reauthenticate {
        /// State of the authentication, from its start.
        state: AuthenticationState,
        /// ID of the CLI login being confirmed.
        credential_id: String,
    },
}

/// Why a passkey could not confirm the session: it isn't one of the
/// account's, or its assertion failed.
const NOT_CONFIRMED: &str =
    "this passkey could not confirm your session; use one of your account's passkeys";

/// Why a link cannot be redeemed.
const STALE_LINK: &str = "this link is invalid, expired, or already used";

impl Auth {
    /// Stores a pending ceremony under a fresh random ID and returns the options
    /// the browser passes to `WebAuthn`. Expired entries are pruned first; fails
    /// with [`AuthError::Busy`] when capacity is still exhausted.
    async fn remember(
        &self,
        binding: &str,
        kind: Kind,
        options: serde_json::Value,
    ) -> Result<Ceremony> {
        let mut pending = self.0.ceremonies.lock().await;
        pending.retain(|_, item| item.expires > now_secs());
        if pending.len() >= MAX_PENDING {
            return Err(AuthError::Busy);
        }
        let id = Secret::generate()?.as_str().to_owned();
        pending.insert(
            id.clone(),
            Pending {
                expires: now_secs() + CEREMONY_LIFETIME,
                binding: Self::hash(binding),
                kind,
            },
        );
        Ok(Ceremony { id, options })
    }
    /// Decodes the passkey response a ceremony's finish request carries,
    /// failing as invalid when it does not decode.
    #[cfg_attr(
        dylint_lib = "standard_lints",
        expect(
            map_err_ignore,
            reason = "a decode error can quote the passkey response"
        )
    )]
    fn passkey_response<T: serde::de::DeserializeOwned>(
        credential: serde_json::Value,
    ) -> Result<T> {
        serde_json::from_value(credential)
            .map_err(|_| AuthError::Invalid("invalid passkey response"))
    }
    /// Removes and returns a pending ceremony if it is unexpired and bound to the
    /// caller's cookie. Mismatched or expired attempts leave the entry in place.
    async fn consume(&self, id: &str, binding: &str) -> Result<Kind> {
        let mut pending = self.0.ceremonies.lock().await;
        let stale = AuthError::stale_ceremony;
        let item = pending.get(id).ok_or_else(stale)?;
        if item.expires <= now_secs() || item.binding != Self::hash(binding) {
            return Err(stale());
        }
        Ok(pending.remove(id).ok_or_else(stale)?.kind)
    }
    /// Starts passkey registration for one of:
    ///
    /// - the signed-in `caller` adding a passkey to its own account (`user_id`);
    /// - a new account redeeming the setup secret or an invitation;
    /// - an existing account redeeming an enrollment link.
    ///
    /// Existing passkeys of the user are excluded so an authenticator cannot be
    /// registered twice. Resident keys and user verification are required.
    /// Scoped or stale callers cannot add passkeys, and a new account's username
    /// must be free, so none fails only after the passkey was created.
    pub(crate) async fn registration_start(
        &self,
        input: RegistrationStart,
        binding: &str,
        caller: Option<&Identity>,
        setup_session: bool,
    ) -> Result<Ceremony> {
        Self::validate_passkey_name(&input.passkey_name)?;
        let (user, invitation) = match (input.user_id, input.invitation) {
            (Some(_), Some(_)) => {
                return Err(AuthError::Invalid(
                    "registration takes either a link or a signed-in account, not both",
                ));
            }
            (None, None) if setup_session => {
                let Some(hash) = self.0.store.setup_secret_hash().await? else {
                    return Err(AuthError::SetupCompleted);
                };
                Self::validate_profile(&input.username, &input.display_name)?;
                if self.0.store.username_taken(&input.username).await? {
                    return Err(piqueld_store::StoreError::AlreadyExists.into());
                }
                (
                    User {
                        id: Self::id(),
                        username: input.username,
                        display_name: input.display_name,
                    },
                    Some(hash),
                )
            }
            (None, None) => {
                return Err(AuthError::Invalid(
                    "registration needs an invitation, setup, or enrollment link, or a signed-in account",
                ));
            }
            (Some(id), None) => {
                let caller = caller.ok_or(AuthError::Unauthorized)?;
                if caller.scoped {
                    return Err(Denied::Scoped.into());
                }
                let own = caller
                    .user()
                    .filter(|user| user.id == id)
                    .ok_or(AuthError::Invalid(
                        "passkeys can only be added to your own account; create an enrollment link for others",
                    ))?;
                caller.require_fresh()?;
                (own.clone(), None)
            }
            (None, Some(secret)) => {
                let user = match self.invitation(&secret).await? {
                    None => return Err(AuthError::Invalid(STALE_LINK)),
                    Some(Invitation::Enrollment(user)) => user,
                    Some(Invitation::Account) => {
                        Self::validate_profile(&input.username, &input.display_name)?;
                        if self.0.store.username_taken(&input.username).await? {
                            return Err(piqueld_store::StoreError::AlreadyExists.into());
                        }
                        User {
                            id: Self::id(),
                            username: input.username,
                            display_name: input.display_name,
                        }
                    }
                };
                (user, Some(Self::hash(&secret)))
            }
        };
        let excluded = self
            .0
            .store
            .passkey_credentials(&user.id)
            .await?
            .iter()
            .map(|value| serde_json::from_str::<Credential>(value).map(|c| c.cred_id))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let display = if user.display_name.is_empty() {
            &user.username
        } else {
            &user.display_name
        };
        let builder = self
            .0
            .webauthn
            .new_challenge_register_builder(user.id.as_bytes(), &user.username, display)?
            .require_resident_key(true)
            .user_verification_policy(UserVerificationPolicy::Required)
            .exclude_credentials(Some(excluded));
        let (options, state) = self.0.webauthn.generate_challenge_register(builder)?;
        self.remember(
            binding,
            Kind::Register {
                state,
                user,
                invitation,
                name: input.passkey_name,
            },
            serde_json::to_value(options)?,
        )
        .await
    }
    /// Verifies the registration response and stores the passkey.
    ///
    /// Redeeming a secret consumes it atomically with storing the passkey (and
    /// creating the account), and returns a browser session token. A signed-in
    /// account adding a passkey to itself gets no token. A link that can no
    /// longer be redeemed, e.g. used concurrently, is invalid; a caller signed
    /// out since the start is unauthorized.
    pub(crate) async fn registration_finish(
        &self,
        input: CeremonyFinish,
        binding: &str,
        caller: Option<&Identity>,
        request: Option<&AuditRequest>,
    ) -> Result<(User, Option<Secret>)> {
        let Kind::Register {
            state,
            user,
            invitation,
            name,
        } = self.consume(&input.id, binding).await?
        else {
            return Err(AuthError::stale_ceremony());
        };
        let own = caller.and_then(Identity::user);
        if invitation.is_none() && own.is_none_or(|own| own.id != user.id) {
            return Err(AuthError::Unauthorized);
        }
        let response = Self::passkey_response(input.credential)?;
        let credential = self
            .0
            .webauthn
            .register_credential(&response, &state, None)?;
        let passkey = NewPasskey {
            id: &super::URL_SAFE_NO_PAD.encode(&credential.cred_id),
            name: &name,
            credential: &serde_json::to_string(&credential)?,
        };
        let redeemed = invitation.is_some();
        let (owner, token) = if let Some(invitation_hash) = &invitation {
            let (token, session) = Self::browser_session(None)?;
            let owner = PasskeyOwner::Redeem {
                user: &user,
                invitation_hash,
                session,
            };
            (owner, Some(token))
        } else {
            let caller = caller.ok_or(AuthError::Unauthorized)?.caller()?;
            (PasskeyOwner::Existing(caller, &user.id), None)
        };
        if !self.0.store.add_passkey(request, owner, passkey).await? {
            return Err(if redeemed {
                AuthError::Invalid(STALE_LINK)
            } else {
                AuthError::Unauthorized
            });
        }
        if redeemed && self.0.store.auth_initialized().await? {
            self.clear_setup_sessions();
            *self.0.setup_link.lock().await = None;
        }
        tracing::info!(
            user_id = %user.id,
            username = %user.username,
            redeemed,
            "registered passkey"
        );
        Ok((user, token))
    }
    /// A week-long browser session, which also ends after a day without use.
    /// `authenticated_at` is when a passkey sign-in proved its holder
    /// present, if one did.
    pub(super) fn browser_session(
        authenticated_at: Option<i64>,
    ) -> Result<(Secret, piqueld_store::NewCredential<'static>)> {
        let (token, mut session) = Self::new_credential(
            CredentialKind::Browser,
            "Browser",
            Some(now_secs() + BROWSER_SESSION_LIFETIME),
            None,
        )?;
        session.authenticated_at = authenticated_at;
        Ok((token, session))
    }
    /// Starts a usernameless login: no allowed credentials are listed, so the
    /// authenticator offers any discoverable passkey for this relying party.
    pub(crate) async fn login_start(&self, binding: &str) -> Result<Ceremony> {
        let builder = self.0.webauthn.new_challenge_authenticate_builder(
            Vec::new(),
            Some(UserVerificationPolicy::Required),
        )?;
        let (options, state) = self.0.webauthn.generate_challenge_authenticate(builder)?;
        self.remember(binding, Kind::Login(state), serde_json::to_value(options)?)
            .await
    }
    /// Verifies a login assertion against the stored passkey identified by the
    /// response's user handle and credential ID, then opens a browser session.
    pub(crate) async fn login_finish(
        &self,
        input: CeremonyFinish,
        binding: &str,
        request: Option<&AuditRequest>,
    ) -> Result<(User, Secret)> {
        let Kind::Login(mut state) = self.consume(&input.id, binding).await? else {
            return Err(AuthError::stale_ceremony());
        };
        let response: PublicKeyCredential = Self::passkey_response(input.credential)?;
        let handle = response
            .get_user_unique_id()
            .ok_or(AuthError::Unauthorized)?;
        #[cfg_attr(
            dylint_lib = "standard_lints",
            expect(
                map_err_ignore,
                reason = "the answer to a bad assertion is deliberately uniform"
            )
        )]
        let user_id = std::str::from_utf8(handle).map_err(|_| AuthError::Unauthorized)?;
        let credential_id = super::URL_SAFE_NO_PAD.encode(response.get_credential_id());
        let (token, session) = Self::browser_session(Some(now_secs()))?;
        let verify = self.assertion(&mut state, &response);
        let user = self
            .0
            .store
            .sign_in_with_passkey(
                request,
                self.origin(),
                &credential_id,
                user_id,
                verify,
                &session,
            )
            .await?
            .ok_or(AuthError::Unauthorized)?;
        tracing::info!(user_id = %user.id, username = %user.username, "signed in with passkey");
        Ok((user, token))
    }
    /// Verifies `response` against a stored passkey, passed to the closure
    /// serialized, returning the passkey's updated state to store: its
    /// signature counter and backup flags.
    fn assertion<'a>(
        &'a self,
        state: &'a mut AuthenticationState,
        response: &'a PublicKeyCredential,
    ) -> impl FnOnce(&str) -> Result<String> + 'a {
        move |stored| {
            let mut credential: Credential = serde_json::from_str(stored)?;
            state.set_allowed_credentials(vec![credential.clone()]);
            let result = self.0.webauthn.authenticate_credential(response, state)?;
            credential.counter = result.counter();
            credential.backup_state = result.backup_state();
            credential.backup_eligible = result.backup_eligible();
            Ok(serde_json::to_string(&credential)?)
        }
    }
    /// Starts confirming the caller's browser session with one of its
    /// account's passkeys, for a sensitive action that needs a recent
    /// passkey sign-in. Only browser sessions confirm this way: API tokens
    /// never can, and the host operator needs no confirmation.
    pub(crate) async fn reauthenticate_start(
        &self,
        caller: &Identity,
        binding: &str,
    ) -> Result<Ceremony> {
        let (user, id) = caller.confirmable(
            CredentialKind::Browser,
            "CLI logins confirm with a passkey through piquelctl, not this endpoint",
        )?;
        let passkeys = self
            .0
            .store
            .passkey_credentials(&user.id)
            .await?
            .iter()
            .map(|value| serde_json::from_str::<Credential>(value))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if passkeys.is_empty() {
            return Err(AuthError::Invalid(
                "this account has no passkey to confirm with",
            ));
        }
        self.remember_reauthentication(binding, id, passkeys).await
    }
    /// Stores a ceremony confirming the session `credential_id` with one of
    /// `passkeys`, returning the options the browser passes to `WebAuthn`.
    pub(super) async fn remember_reauthentication(
        &self,
        binding: &str,
        credential_id: &str,
        passkeys: Vec<Credential>,
    ) -> Result<Ceremony> {
        let builder = self
            .0
            .webauthn
            .new_challenge_authenticate_builder(passkeys, Some(UserVerificationPolicy::Required))?;
        let (options, state) = self.0.webauthn.generate_challenge_authenticate(builder)?;
        let kind = Kind::Reauthenticate {
            state,
            credential_id: credential_id.to_owned(),
        };
        self.remember(binding, kind, serde_json::to_value(options)?)
            .await
    }
    /// Verifies the assertion started by [`Self::reauthenticate_start`] and
    /// marks the same browser session fresh. It issues no new session.
    pub(crate) async fn reauthenticate_finish(
        &self,
        input: CeremonyFinish,
        binding: &str,
        caller: &Identity,
        request: Option<&AuditRequest>,
    ) -> Result<()> {
        let Kind::Reauthenticate {
            mut state,
            credential_id,
        } = self.consume(&input.id, binding).await?
        else {
            return Err(AuthError::stale_ceremony());
        };
        let caller = caller.caller()?;
        if caller.credential_id != credential_id {
            return Err(AuthError::stale_ceremony());
        }
        let response: PublicKeyCredential = Self::passkey_response(input.credential)?;
        let passkey_id = super::URL_SAFE_NO_PAD.encode(response.get_credential_id());
        let verify = self.assertion(&mut state, &response);
        let store = &self.0.store;
        let author = Author {
            actor: caller,
            request,
        };
        match store
            .confirm_with_passkey(author, self.origin(), &passkey_id, verify, now_secs())
            .await
        {
            Ok(true) => {}
            Ok(false) => return Err(AuthError::Invalid(NOT_CONFIRMED)),
            Err(AuthError::Webauthn(source)) => {
                log_error!(WARN, source, "passkey confirmation failed");
                return Err(AuthError::Invalid(NOT_CONFIRMED));
            }
            Err(error) => return Err(error),
        }
        tracing::info!(user_id = %caller.user_id, "confirmed session with passkey");
        Ok(())
    }
}
