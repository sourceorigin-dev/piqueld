//! Browser login gate and account management. The small JavaScript bridge only
//! translates `WebAuthn` binary fields; all network/state handling stays in Rust.
use super::access::{GrantEditor, can, short_summary, summary};
use super::management::remember_tab;
use super::ui::{
    FormModal, Icon, Modal, PageHeader, TabSet, Tone, breadcrumb, checkbox, days_field, empty,
    loading, logo, one_time_secret, row_actions, text_field, when,
};
use super::{BestEffort, ClientErrorExt, reload};
use crate::application::{Tab, named_tab};
use crate::auth::{DeviceDecision, DeviceRequestLabels, Invite, SignInPage, TokenForm};
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::NavigateOptions;
use leptos_router::components::A;
use leptos_router::hooks::{use_navigate, use_params_map, use_query_map};
use piqueld_client::{
    ApiErrorCode, Client, ClientError,
    access::{AgentGrants, GlobalPermission, Grants, Permission, Preset, Scope},
    auth::{
        Account, Ceremony, CeremonyFinish, CredentialView, DeviceClient, DeviceRequest, Directory,
        MAX_BEARER_NAME_BYTES, Manage, PasskeyView, Principal, RegistrationStart, Session, User,
        oauth::{AuthorizationParams, ClientRegistration, OAuthApproval, OAuthClientView},
    },
    setup::SetupStatus,
};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(inline_js = r#"
const decode = value => Uint8Array.from(atob(value.replace(/-/g, '+').replace(/_/g, '/')), c => c.charCodeAt(0));
const encode = value => btoa(String.fromCharCode(...new Uint8Array(value))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
export async function piqueldPasskey(optionsJSON, registration) {
    const options = JSON.parse(optionsJSON);
    const pk = options.publicKey;
    pk.challenge = decode(pk.challenge);
    if (registration) pk.user.id = decode(pk.user.id);
    for (const list of [pk.excludeCredentials, pk.allowCredentials]) {
        if (list) for (const credential of list) credential.id = decode(credential.id);
    }
    const credential = await navigator.credentials[registration ? 'create' : 'get'](options);
    if (!credential) throw new Error('Passkey operation was cancelled');
    const response = { clientDataJSON: encode(credential.response.clientDataJSON) };
    if (registration) {
        response.attestationObject = encode(credential.response.attestationObject);
        response.transports = credential.response.getTransports?.() ?? [];
    } else {
        response.authenticatorData = encode(credential.response.authenticatorData);
        response.signature = encode(credential.response.signature);
        response.userHandle = credential.response.userHandle ? encode(credential.response.userHandle) : null;
    }
    return JSON.stringify({ id: credential.id, rawId: encode(credential.rawId), type: credential.type,
        response, extensions: credential.getClientExtensionResults() });
}
"#)]
extern "C" {
    /// Runs a `WebAuthn` create (`registration`) or get ceremony from JSON options,
    /// resolving to the credential JSON with binary fields base64url-encoded.
    #[wasm_bindgen(catch, js_name = piqueldPasskey)]
    fn passkey(options: &str, registration: bool) -> Result<js_sys::Promise, JsValue>;
}

/// Why a sign-in or account action failed; its notice shows the message.
#[derive(Debug, thiserror::Error)]
pub(super) enum ActionError {
    /// The daemon refused the request, or could not be reached.
    #[error(transparent)]
    Client(#[from] ClientError),
    /// A passkey ceremony's options or credential did not convert to JSON.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// The browser's passkey ceremony failed, or the action has its own
    /// message for the person.
    #[error("{0}")]
    Message(String),
}

impl ActionError {
    /// What the dashboard shows for it: an API refusal by its message alone.
    pub(super) fn user_message(&self) -> String {
        match self {
            Self::Client(error) => error.user_message(),
            Self::Json(_) | Self::Message(_) => self.to_string(),
        }
    }
}

/// A value thrown by the browser's passkey ceremony, by its message.
impl From<JsValue> for ActionError {
    fn from(error: JsValue) -> Self {
        Self::Message(
            js_sys::Reflect::get(&error, &JsValue::from_str("message"))
                .ok()
                .and_then(|v| v.as_string())
                .or_else(|| error.as_string())
                .unwrap_or_else(|| "Passkey operation failed or was cancelled".into()),
        )
    }
}

/// Runs the browser half of a server-issued passkey ceremony and packages the
/// credential for the matching `finish` endpoint.
async fn complete(ceremony: Ceremony, registration: bool) -> Result<CeremonyFinish, ActionError> {
    let options = serde_json::to_string(&ceremony.options)?;
    let promise = passkey(&options, registration)?;
    let response = wasm_bindgen_futures::JsFuture::from(promise).await?;
    let response = response
        .as_string()
        .ok_or_else(|| ActionError::Message("Invalid passkey response".into()))?;
    Ok(CeremonyFinish {
        id: ceremony.id,
        credential: serde_json::from_str(&response)?,
    })
}

/// Registers a new passkey: start, browser ceremony, finish. Adding one to
/// the signed-in account may first ask to confirm with an existing passkey
/// (see [`confirmed`]): at its start, before any passkey is created, or at
/// its finish, if the confirmation lapsed while the authenticator was busy.
/// That finish consumed its challenge, so it is never sent again: once
/// confirmed, the whole ceremony runs again.
pub(super) async fn register(input: RegistrationStart) -> Result<(), ActionError> {
    let client = Client::browser();
    let (client, input) = (&client, &input);
    confirmed(|| async move {
        let challenge = client.auth_register_start(input).await?;
        client
            .auth_register_finish(&complete(challenge, true).await?)
            .await?;
        Ok::<_, ActionError>(())
    })
    .await
}

/// Signs in with a passkey, returning the new session and its grants.
async fn sign_in() -> Result<Session, ActionError> {
    let client = Client::browser();
    let ceremony = client.auth_login_start().await?;
    client
        .auth_login_finish(&complete(ceremony, false).await?)
        .await?;
    Ok(client.auth_me().await?)
}

/// Confirms the current browser session with one of its account's
/// passkeys, making it fresh for sensitive actions.
pub(super) async fn reauthenticate() -> Result<(), ActionError> {
    let client = Client::browser();
    let ceremony = client.auth_reauthenticate_start().await?;
    client
        .auth_reauthenticate_finish(&complete(ceremony, false).await?)
        .await?;
    Ok(())
}

/// Sends `request`, and when the daemon asks for a recent passkey sign-in
/// first, asks the user to confirm with a passkey (see [`StepUp`]) and sends
/// it once more. The refusal comes before the daemon changes anything, so
/// the retry is safe; other failures, like a lost connection or an expired
/// session, are never retried.
///
/// It runs in a task spawned by [`Feedback::run`], which keeps the reactive
/// owner, so it can reach the prompt `Gate` provides.
pub(super) async fn confirmed<T, E, F>(request: impl Fn() -> F) -> Result<T, ActionError>
where
    E: Into<ActionError>,
    F: Future<Output = Result<T, E>>,
{
    let step_up = use_context::<StepUp>();
    let state = use_context::<AuthState>();
    let signed_in = move || state.and_then(AuthState::identity_untracked);
    let started = signed_in();
    match (request().await.map_err(Into::into), step_up) {
        (Err(ActionError::Client(error)), Some(step_up)) if error.step_up() => {
            step_up.confirm().await?;
            if signed_in() != started {
                return Err(ActionError::Message(
                    "Signed in as someone else, so the action was not retried.".into(),
                ));
            }
            request().await.map_err(Into::into)
        }
        (result, _) => result,
    }
}

/// The open request to confirm the session with a passkey, shared through
/// context from `Gate`. Actions refused at the same time all wait on the one
/// prompt it shows.
#[derive(Clone, Copy)]
struct StepUp {
    /// Whether the prompt is showing.
    open: RwSignal<bool>,
    /// Actions waiting for the outcome: whether the session was confirmed.
    waiting: StoredValue<Vec<futures_channel::oneshot::Sender<bool>>>,
}

impl StepUp {
    /// Shows the prompt and waits for the user to confirm or cancel it.
    async fn confirm(self) -> Result<(), ActionError> {
        let (sender, outcome) = futures_channel::oneshot::channel();
        self.waiting.update_value(|waiting| waiting.push(sender));
        self.open.set(true);
        match outcome.await {
            Ok(true) => Ok(()),
            _ => Err(ActionError::Message(
                "Cancelled: this action needs you to confirm with your passkey.".into(),
            )),
        }
    }

    /// Closes the prompt, telling every waiting action whether it may retry.
    fn finish(self, confirmed: bool) {
        self.open.set(false);
        for sender in self
            .waiting
            .try_update_value(std::mem::take)
            .unwrap_or_default()
        {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "the receiver is gone once the prompt was dismissed"
            )]
            let _ = sender.send(confirmed);
        }
    }
}

/// Performs a full page navigation to `path`.
pub(super) fn navigate(path: &str) {
    if let Some(window) = web_sys::window() {
        window.location().set_href(path).best_effort();
    }
}

impl Invite {
    /// Reads an invitation, enrollment, or host operator sign-in secret once,
    /// and removes it from the address bar and session history.
    fn take() -> Option<Self> {
        let window = web_sys::window()?;
        let location = window.location();
        let invite = location.hash().ok().and_then(|hash| Self::parse(&hash));
        if invite.is_some()
            && let (Ok(history), Ok(path), Ok(search)) =
                (window.history(), location.pathname(), location.search())
        {
            history
                .replace_state_with_url(&JsValue::NULL, "", Some(&format!("{path}{search}")))
                .best_effort();
        }
        invite
    }
}

/// What a successful action shows: a message (empty to show none), and a
/// one-time secret to copy.
pub(super) type Shown = (String, Option<String>);

/// Outcome of the last asynchronous action: one busy flag, one error, one
/// success message, and an optional one-time secret to copy.
#[derive(Clone, Copy)]
pub(super) struct Feedback {
    /// Whether an action is running.
    pub(super) busy: RwSignal<bool>,
    /// The last action's error; empty when there is none.
    pub(super) error: RwSignal<String>,
    /// The last action's success message; empty when there is none.
    message: RwSignal<String>,
    /// The one-time secret the last action returned, to copy; `None` when there is none.
    pub(super) secret: RwSignal<Option<String>>,
    /// Counts successful actions, for views that reload when one finishes.
    revision: RwSignal<u32>,
}

impl Feedback {
    /// Creates idle feedback state.
    pub(super) fn new() -> Self {
        Self {
            busy: RwSignal::new(false),
            error: RwSignal::new(String::new()),
            message: RwSignal::new(String::new()),
            secret: RwSignal::new(None),
            revision: RwSignal::new(0),
        }
    }

    /// Runs `task` unless another action is in progress, showing its success
    /// message or error. `try_*` setters tolerate the owning view being
    /// unmounted. The task runs under the view's reactive owner, without being
    /// cancelled with it, so it can read context like [`StepUp`].
    pub(super) fn run(self, task: impl Future<Output = Result<Shown, ActionError>> + 'static) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.error.set(String::new());
        self.message.set(String::new());
        self.secret.set(None);
        leptos::task::spawn_local_scoped(async move {
            match task.await {
                Ok((message, secret)) => {
                    self.message.try_set(message);
                    self.secret.try_set(secret);
                    self.revision.try_update(|n| *n += 1);
                }
                Err(error) => {
                    self.error.try_set(error.user_message());
                }
            }
            self.busy.try_set(false);
        });
    }

    /// Sends an account management command and shows any one-time token or
    /// invitation link it returns.
    pub(super) fn manage(self, command: Manage) {
        self.run(manage(command));
    }

    /// Notice of the current error, if any.
    pub(super) fn error_view(self) -> impl IntoView {
        move || (!self.error.get().is_empty()).then(|| Tone::Bad.notice(self.error.get()))
    }

    /// The success message and one-time secret of the last action.
    fn outcome(self) -> impl IntoView {
        view! {
            {move || {
                (!self.message.get().is_empty()).then(|| Tone::Ok.notice(self.message.get()))
            }}
            {one_time_secret("Copy to clipboard", self.secret)}
        }
    }

    /// Renders the current error, success message, and one-time secret.
    pub(super) fn view(self) -> impl IntoView {
        view! {
            {self.error_view()}
            {self.outcome()}
        }
    }

    /// The error as the form dialogs show it.
    pub(super) fn error_signal(self) -> Signal<Option<String>> {
        Signal::derive(move || Some(self.error.get()).filter(|error| !error.is_empty()))
    }
}

/// Sends an account management command, returning what to show: any
/// one-time token or invitation link it returns.
pub(super) async fn manage(command: Manage) -> Result<Shown, ActionError> {
    let client = Client::browser();
    let result = confirmed(|| client.auth_manage(&command)).await?;
    Ok(if let Some(token) = result.token {
        (
            "Token created. Copy it now; it will not be shown again.".into(),
            Some(token),
        )
    } else if let Some(url) = result.invitation_url {
        ("Single-use link, valid for 24 hours.".into(), Some(url))
    } else {
        ("Saved.".into(), None)
    })
}

/// Who a session acts as, ignoring editable profile fields.
#[derive(Clone, PartialEq, Eq)]
enum Identity {
    /// An account, by its immutable ID.
    Account(String),
    /// The host operator, by its Unix user.
    Operator(u32),
}

impl From<&Principal> for Identity {
    fn from(principal: &Principal) -> Self {
        match principal {
            Principal::User(user) => Self::Account(user.id.clone()),
            Principal::Operator(operator) => Self::Operator(operator.uid),
        }
    }
}

/// Session state owned by `Gate` and shared through context.
#[derive(Clone, Copy)]
struct AuthState {
    /// Whether the first session check has finished.
    loaded: RwSignal<bool>,
    /// Whether the daemon has an account, as opposed to awaiting first-run setup.
    initialized: RwSignal<bool>,
    /// The signed-in session; `None` when signed out.
    current: RwSignal<Option<Session>>,
    /// Why the session check failed; empty when it did not.
    error: RwSignal<String>,
    /// Whether the session ended while the dashboard was open.
    expired: RwSignal<bool>,
    /// The invitation or enrollment link the page was opened with, if any.
    invitation: StoredValue<Option<Invite>>,
    /// Active first-run onboarding state when a setup session is open.
    setup: RwSignal<Option<SetupStatus>>,
}

impl AuthState {
    /// The state `Gate` provides. Panics when called outside it.
    fn get() -> Self {
        expect_context()
    }

    /// Whether a session is established, so the dashboard may show.
    fn signed_in(self) -> bool {
        self.loaded.get() && self.error.get().is_empty() && self.current.get().is_some()
    }

    /// Who is signed in now, without tracking it.
    fn identity_untracked(self) -> Option<Identity> {
        self.current.with_untracked(|session| {
            session
                .as_ref()
                .map(|session| Identity::from(&session.principal))
        })
    }

    /// Resumes `session` after it expired.
    fn resume(self, session: Session) {
        self.current.set(Some(session));
        self.expired.set(false);
    }

    /// View shown instead of the dashboard: connecting, a load error with retry,
    /// or the sign-in page.
    fn pending(self) -> AnyView {
        if !self.loaded.get() {
            return view! {
                <main class="auth-page">
                    <p class="hint" role="status">
                        "Connecting…"
                    </p>
                </main>
            }
            .into_any();
        }
        if !self.error.get().is_empty() {
            return view! {
                <main class="auth-page">
                    <section class="card auth-card">
                        {brand()} {Tone::Bad.notice(self.error.get())} <div class="form-actions">
                            <button type="button" class="btn" on:click={move |_| reload()}>
                                {Icon::Refresh.view()}
                                "Retry"
                            </button>
                        </div>
                    </section>
                </main>
            }
            .into_any();
        }
        if let Some(setup) = self.setup.get()
            && !self.initialized.get()
        {
            return view! {
                <super::onboarding::Onboarding
                    initial={setup}
                    fresh={self.invitation.with_value(Option::is_some)}
                />
            }
            .into_any();
        }
        view! {
            <SignIn
                initialized={self.initialized.get()}
                current={self.current.get()}
                invitation={self.invitation.get_value()}
            />
        }
        .into_any()
    }
}

/// The signed-in account and its grants.
pub(super) fn session() -> RwSignal<Option<Session>> {
    AuthState::get().current
}

/// Whether the sign-in prompt needs to take over the dashboard.
pub(super) fn expired() -> RwSignal<bool> {
    AuthState::get().expired
}

/// Who is signed in, for chrome that shows who is working.
pub(super) fn signed_in() -> Signal<Option<Principal>> {
    let session = session();
    Signal::derive(move || session.get().map(|session| session.principal))
}

/// Whether an account, rather than the host operator, is signed in. Only
/// accounts own passkeys and tokens or issue links.
pub(super) fn account_session() -> Signal<bool> {
    let session = session();
    Signal::derive(move || {
        session.with(|session| {
            session
                .as_ref()
                .is_some_and(|s| s.principal.user().is_some())
        })
    })
}

/// The piqueld logo heading authentication cards.
pub(super) fn brand() -> AnyView {
    view! { <div class="auth-brand">{logo()}</div> }.into_any()
}

/// Keep the router and route definitions mounted for the lifetime of the page.
/// Only the route view changes when a browser session is established.
#[component]
pub(super) fn Gate() -> impl IntoView {
    let invitation = Invite::take();
    let state = AuthState {
        loaded: RwSignal::new(false),
        initialized: RwSignal::new(false),
        current: RwSignal::new(None::<Session>),
        error: RwSignal::new(String::new()),
        expired: RwSignal::new(false),
        invitation: StoredValue::new(invitation),
        setup: RwSignal::new(None),
    };
    provide_context(state);
    let step_up = StepUp {
        open: RwSignal::new(false),
        waiting: StoredValue::new(Vec::new()),
    };
    provide_context(step_up);
    let listener = window_event_listener(
        ev::Custom::<web_sys::Event>::new(Client::AUTHENTICATION_REQUIRED_EVENT),
        move |_| {
            if state.current.get_untracked().is_some() {
                state.expired.set(true);
            }
        },
    );
    on_cleanup(move || listener.remove());
    spawn_local(async move {
        let client = Client::browser();
        match client.auth_status().await {
            Ok(status) => {
                state.initialized.set(status.initialized);
                if !status.initialized {
                    match state.invitation.get_value() {
                        Some(Invite::Account(secret)) => {
                            match client.setup_start_session(&secret).await {
                                Ok(setup) => state.setup.set(Some(setup)),
                                Err(error) => state.error.set(error.to_string()),
                            }
                        }
                        None => match client.setup_status().await {
                            Ok(setup) => state.setup.set(Some(setup)),
                            Err(error) if error.unauthorized() => {}
                            Err(error) => state.error.set(error.to_string()),
                        },
                        Some(Invite::Enrollment(_) | Invite::Operator(_)) => {}
                    }
                }
                if state.setup.get_untracked().is_none() && state.error.get_untracked().is_empty() {
                    match client.auth_me().await {
                        Ok(session) => state.current.set(Some(session)),
                        Err(error) if error.unauthorized() => {}
                        Err(e) => state.error.set(e.to_string()),
                    }
                }
            }
            Err(e) => state.error.set(e.to_string()),
        }
        state.loaded.set(true);
    });
    let identity = Memo::new(move |_| {
        state.current.with(|session| {
            session
                .as_ref()
                .map(|session| Identity::from(&session.principal))
        })
    });
    Effect::new(move |_| {
        if state.expired.get() {
            step_up.finish(false);
        }
    });
    Effect::new(move |previous: Option<Option<Identity>>| {
        let current = identity.get();
        if previous.is_some_and(|previous| previous != current) {
            step_up.finish(false);
        }
        current
    });
    view! {
        <div inert={move || {
            state.expired.get().then_some("")
        }}>
            {move || {
                identity.with(|_| ());
                view! { <super::App /> }
            }}
        </div>
        <Show when={move || state.expired.get() || step_up.open.get()}>
            {move || {
                if state.expired.get() {
                    view! { <SessionExpired state={state} /> }.into_any()
                } else {
                    view! { <ConfirmPasskey step_up={step_up} /> }.into_any()
                }
            }}
        </Show>
    }
}

/// Dialog asking to confirm the session with a passkey before a sensitive
/// action, which then retries by itself. As a native modal dialog opened
/// last, it shows above the form that asked, which keeps what was entered.
#[component]
fn ConfirmPasskey(
    /// The request this dialog answers.
    step_up: StepUp,
) -> impl IntoView {
    let feedback = Feedback::new();
    let cancel = Callback::new(move |()| step_up.finish(false));
    view! {
        <Modal
            title="Confirm with your passkey"
            opened={step_up.open}
            busy={feedback.busy}
            on_close={cancel}
        >
            <p class="hint">
                "This action needs a passkey sign-in within the last 2 minutes. Confirm, and it continues where it left off."
            </p>
            {feedback.view()}
            <div class="form-actions">
                <button
                    type="button"
                    class="btn btn-primary"
                    disabled={move || feedback.busy.get()}
                    on:click={move |_| {
                        feedback
                            .run(async move {
                                reauthenticate().await?;
                                step_up.finish(true);
                                Ok(Shown::default())
                            });
                    }}
                >
                    {Icon::Key.view()}
                    "Confirm with passkey"
                </button>
                <button
                    type="button"
                    class="btn"
                    disabled={move || feedback.busy.get()}
                    on:click={move |_| cancel.run(())}
                >
                    "Cancel"
                </button>
            </div>
        </Modal>
    }
}

/// Modal overlay shown when the session expires; signing in again clears
/// `expired` without remounting the dashboard, unless someone else signed
/// in. The host operator, which has no passkey, signs in with a new link in
/// another tab and then continues here, keeping unsaved edits.
#[component]
#[cfg_attr(
    dylint_lib = "standard_lints",
    expect(
        map_err_ignore,
        reason = "any failure to read the session means the page is still signed out"
    )
)]
fn SessionExpired(
    /// The auth state whose session ended.
    state: AuthState,
) -> impl IntoView {
    let feedback = Feedback::new();
    let operator = state.current.with_untracked(|session| {
        session
            .as_ref()
            .is_some_and(|session| matches!(session.principal, Principal::Operator(_)))
    });
    let resume = move |_| {
        feedback.run(async move {
            let session = Client::browser().auth_me().await.map_err(|_| {
                ActionError::Message("Still signed out; sign in first, then continue.".into())
            })?;
            state.resume(session);
            Ok(Shown::default())
        });
    };
    view! {
        <div
            class="auth-overlay"
            role="dialog"
            aria-modal="true"
            aria-labelledby="session-expired-title"
        >
            <section class="card auth-card">
                {brand()} <h2 id="session-expired-title">"Your session has expired"</h2>
                <p class="hint">
                    "Sign in to continue. Unsaved edits are still here; retry any action that failed after signing in. Signing in as someone else discards them."
                </p>
                {operator
                    .then(|| {
                        view! {
                            <p class="hint">
                                "As the host operator, open a new link from "
                                <code>"piquelctl sign-in-link"</code>
                                " in another tab, then continue here."
                            </p>
                        }
                    })} {feedback.view()} <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        autofocus
                        disabled={move || feedback.busy.get()}
                        on:click={move |_| {
                            feedback
                                .run(async move {
                                    state.resume(sign_in().await?);
                                    Ok(Shown::default())
                                });
                        }}
                    >
                        {Icon::Key.view()}
                        "Sign in with a passkey"
                    </button>
                    <button
                        type="button"
                        class="btn"
                        disabled={move || feedback.busy.get()}
                        on:click={resume}
                    >
                        "Continue"
                    </button>
                    <Logout />
                </div>
            </section>
        </div>
    }
}

/// Renders `DashboardLayout` once a user is signed in, otherwise the pending/sign-in view.
#[component]
pub(super) fn ProtectedDashboardLayout() -> impl IntoView {
    let state = AuthState::get();
    view! {
        <Show when={move || state.signed_in()} fallback={move || state.pending()}>
            <super::DashboardLayout />
        </Show>
    }
}

/// Standalone `/dashboard/auth` page (sign-in, registration, device approval).
#[component]
pub(super) fn AuthPage() -> impl IntoView {
    let state = AuthState::get();
    move || state.pending()
}

/// Authentication page body. Chooses between host operator sign-in,
/// invitation registration, passkey enrollment, first-run setup instructions,
/// passkey sign-in, device approval for piquelctl or the mobile app
/// (`#device` fragment, or `#device=CODE` with the client's code filled in)
/// and a signed-in landing view.
#[component]
fn SignIn(
    /// Whether the daemon has an account, as opposed to awaiting first-run setup.
    initialized: bool,
    /// The signed-in session, if any.
    current: Option<Session>,
    /// The invitation or enrollment link the page was opened with, if any.
    invitation: Option<Invite>,
) -> impl IntoView {
    let feedback = Feedback::new();
    let fragment = web_sys::window()
        .and_then(|w| w.location().hash().ok())
        .unwrap_or_default();
    let content = match SignInPage::new(invitation, initialized, current.as_ref(), &fragment) {
        SignInPage::Redeem(Invite::Operator(secret)) => feedback.operator_sign_in(secret),
        SignInPage::Redeem(Invite::Enrollment(secret)) => feedback.enrollment(secret),
        SignInPage::Redeem(Invite::Account(secret)) => feedback.registration(secret),
        SignInPage::Setup => setup(),
        SignInPage::SignIn => feedback.passkey_sign_in(),
        SignInPage::OperatorCannotApprove => view! {
            <h2>"Approve a sign-in"</h2>
            {Tone::Warn.notice(
                "The host operator cannot approve device sign-ins, which let a client act as an account. Sign in with an account instead, or run piquelctl on the daemon host as root or the daemon's user, which needs no login.",
            )}
            <div class="form-actions">
                <Logout />
            </div>
        }
        .into_any(),
        SignInPage::DeviceApproval { who, code } => {
            view! { <DeviceApproval who={who} code={code} /> }.into_any()
        }
        SignInPage::SignedIn { who } => view! {
            <h2>{format!("Signed in as {who}")}</h2>
            <div class="form-actions">
                <a class="btn btn-primary" href="/dashboard/">
                    "Open dashboard"
                </a>
                <Logout />
            </div>
        }
        .into_any(),
    };
    view! {
        <main class="auth-page">
            <section class="card auth-card">
                {brand()} {feedback.view()}
                <fieldset disabled={move || feedback.busy.get()}>{content}</fieldset>
            </section>
        </main>
    }
}

impl Feedback {
    /// Signs in as the host operator with a `piquelctl sign-in-link` secret.
    fn operator_sign_in(self, secret: String) -> AnyView {
        view! {
            <h2>"Sign in as the host operator"</h2>
            <p class="hint">
                "This one-time link from " <code>"piquelctl sign-in-link"</code>
                " signs this browser in as the daemon host's operator, with full access, for 12 hours. It is not an account and has no passkeys."
            </p>
            <div class="form-actions">
                <button
                    type="button"
                    class="btn btn-primary"
                    on:click={move |_| {
                        let secret = secret.clone();
                        self
                            .run(async move {
                                Client::browser().auth_operator_sign_in(&secret).await?;
                                navigate("/dashboard/");
                                Ok(Shown::default())
                            });
                    }}
                >
                    "Sign in as host operator"
                </button>
            </div>
        }
        .into_any()
    }

    /// Registers a passkey as `input` asks, then opens the dashboard.
    fn register_and_open(self, input: RegistrationStart) {
        self.run(async move {
            register(input).await?;
            navigate("/dashboard/");
            Ok(Shown::default())
        });
    }

    /// Adds a passkey to an existing account through an enrollment link.
    fn enrollment(self, secret: String) -> AnyView {
        let name = RwSignal::new("My passkey".to_owned());
        view! {
            <h2>"Add a passkey"</h2>
            <p class="hint">
                "This link adds a passkey to an existing piqueld account. Name the passkey and register it to sign in."
            </p>
            <div class="stack-sm">{text_field("Passkey name", name)}</div>
            <div class="form-actions">
                <button
                    type="button"
                    class="btn btn-primary"
                    on:click={move |_| {
                        self.register_and_open(RegistrationStart {
                                invitation: Some(secret.clone()),
                                user_id: None,
                                username: String::new(),
                                display_name: String::new(),
                                passkey_name: name.get_untracked(),
                            });
                    }}
                >
                    {Icon::Key.view()}
                    "Register passkey"
                </button>
            </div>
        }
        .into_any()
    }

    /// Creates an account through an invitation link.
    fn registration(self, secret: String) -> AnyView {
        let username = RwSignal::new(String::new());
        let display_name = RwSignal::new(String::new());
        let name = RwSignal::new("My passkey".to_owned());
        view! {
            <h2>"Create your account"</h2>
            <p class="hint">
                "You have been invited to this piqueld host. Choose a username and register a passkey to finish."
            </p>
            <div class="stack-sm">
                <label class="field">
                    <span>"Username"</span>
                    <input
                        type="text"
                        autocomplete="username"
                        prop:value={move || username.get()}
                        on:input={move |event| username.set(event_target_value(&event))}
                    />
                </label>
                {text_field("Display name (optional)", display_name)}
                {text_field("Passkey name", name)}
            </div>
            <div class="form-actions">
                <button
                    type="button"
                    class="btn btn-primary"
                    on:click={move |_| {
                        self.register_and_open(RegistrationStart {
                                invitation: Some(secret.clone()),
                                user_id: None,
                                username: username.get_untracked(),
                                display_name: display_name.get_untracked(),
                                passkey_name: name.get_untracked(),
                            });
                    }}
                >
                    {Icon::Key.view()}
                    "Create account with a passkey"
                </button>
            </div>
        }
        .into_any()
    }
}

/// First-run instructions, before any account exists.
fn setup() -> AnyView {
    view! {
        <h2>"Set up piqueld"</h2>
        <p class="hint">
            "No account exists yet. Run " <code>"piquelctl setup"</code>
            " on the daemon host and open the link it prints to create the first account, or to continue setup after piqueld restarted or your session expired. It is also saved in the "
            <code>"setup-link"</code> " file in the daemon’s data directory."
        </p>
        <div class="form-actions">
            <button type="button" class="btn" on:click={move |_| reload()}>
                {Icon::Refresh.view()}
                "Check again"
            </button>
        </div>
    }
    .into_any()
}

impl Feedback {
    /// Signs in with a registered passkey.
    fn passkey_sign_in(self) -> AnyView {
        view! {
            <h2>"Sign in"</h2>
            <p class="hint">"Use a passkey registered for this piqueld host."</p>
            <div class="form-actions">
                <button
                    type="button"
                    class="btn btn-primary"
                    on:click={move |_| {
                        self
                            .run(async move {
                                sign_in().await?;
                                reload();
                                Ok(Shown::default())
                            });
                    }}
                >
                    {Icon::Key.view()}
                    "Sign in with a passkey"
                </button>
            </div>
        }
        .into_any()
    }
}

/// Device approval for piquelctl or the mobile app: shows which client asks
/// and from where, then approves or denies the request. A `code` from the
/// client's link is reviewed straight away. The app opens the page itself
/// and shows no code, so the page leaves it out of a mobile request. Once one
/// is decided, the page opens the app's return address.
#[component]
fn DeviceApproval(
    /// Name of the signed-in account, shown with the request.
    who: String,
    /// The user code from the client's link, or empty to have it typed in.
    code: String,
) -> impl IntoView {
    let feedback = Feedback::new();
    let prefilled = !code.is_empty();
    let code = RwSignal::new(code);
    let request = RwSignal::new(None::<DeviceRequest>);
    let returning = RwSignal::new(None::<&'static str>);
    let review = move || {
        feedback.run(async move {
            let found = Client::browser()
                .auth_device_inspect(&code.get_untracked())
                .await?;
            request.set(Some(found));
            Ok(Shown::default())
        });
    };
    if prefilled {
        review();
    }
    let decide = move |decision: DeviceDecision| {
        let Some(pending) = request.get_untracked() else {
            return;
        };
        feedback.run(async move {
            let client = Client::browser();
            match decision {
                DeviceDecision::Approve => {
                    confirmed(|| client.auth_device_approve(&pending.user_code)).await?;
                }
                DeviceDecision::Deny => {
                    client.auth_device_deny(&pending.user_code).await?;
                }
            }
            request.set(None);
            code.set(String::new());
            if let Some(uri) = pending.client.return_uri() {
                returning.set(Some(uri));
                navigate(uri);
            }
            Ok((pending.decided(decision).into(), None))
        });
    };
    let decided = move || returning.get().is_some();
    let client = move || request.with(|pending| pending.as_ref().map(|pending| pending.client));
    let heading = move || match client() {
        Some(DeviceClient::Mobile) => "Sign in to the mobile app",
        Some(DeviceClient::Cli) => "Connect piquelctl",
        None if decided() => "Sign in to the mobile app",
        None => "Approve a sign-in",
    };
    let opening = move || prefilled && feedback.busy.get() && client().is_none();
    let warning = move || {
        let only = match client() {
            Some(DeviceClient::Mobile) => {
                "Only approve if the piqueld app on your own phone just opened this page."
            }
            Some(DeviceClient::Cli) => {
                "Only approve a code shown in a terminal you started yourself in the last ten minutes."
            }
            None => "Only approve a sign-in you started yourself in the last ten minutes.",
        };
        (!decided()).then(|| Tone::Warn.notice(view! {
            <strong>{only}</strong>
            "Approval lets that client act as your account with the access shown below. Never approve a request someone else sent you."
        }))
    };
    view! {
        <h2>{heading}</h2>
        <p class="hint">
            "Signed in as " <strong>{who}</strong> "."
            {move || {
                (!decided() && !opening() && client() != Some(DeviceClient::Mobile))
                    .then_some(" Check or enter the code shown by the client you are connecting.")
            }}
        </p>
        {warning}
        {feedback.view()}
        <fieldset class="mt-sm" disabled={move || {
            feedback.busy.get()
        }}>
            {move || match (request.get(), returning.get()) {
                (None, Some(uri)) => {
                    view! {
                        <div class="form-actions">
                            <a class="btn btn-primary" href={uri}>
                                "Return to the app"
                            </a>
                        </div>
                    }
                        .into_any()
                }
                (None, None) if opening() => ().into_any(),
                (None, None) => {
                    view! {
                        <div class="stack-sm">
                            <label class="field">
                                <span>"Code"</span>
                                <input
                                    autocomplete="off"
                                    placeholder="ABCD-EFGH"
                                    prop:value={code}
                                    on:input={move |e| code.set(event_target_value(&e))}
                                />
                            </label>
                        </div>
                        <div class="form-actions">
                            <button
                                type="button"
                                class="btn btn-primary"
                                on:click={move |_| review()}
                            >
                                "Review request"
                            </button>
                        </div>
                    }
                        .into_any()
                }
                (Some(pending), _) => {
                    let mobile = pending.client == DeviceClient::Mobile;
                    let (what, printed) = match &pending.confirms {
                        Some(confirms) => {
                            (
                                view! {
                                    <dt>"Login to confirm"</dt>
                                    <dd>
                                        <code>{confirms.login.clone()}</code>
                                    </dd>
                                    <dt>"About to"</dt>
                                    <dd>{confirms.action.description()}</dd>
                                }
                                    .into_any(),
                                "The client showed this code, the address it connected from and the login. Approve only if all three match this request.",
                            )
                        }
                        None => {
                            (
                                view! {
                                    <dt>"Access"</dt>
                                    <dd>
                                        {pending
                                            .grants
                                            .as_ref()
                                            .map_or_else(
                                                || "Your account's full access".into_any(),
                                                summary,
                                            )}
                                    </dd>
                                }
                                    .into_any(),
                                "The client showed this code and the address it connected from. Approve only if both match this request.",
                            )
                        }
                    };
                    view! {
                        <dl class="kv device-request">
                            <dt>"Client"</dt>
                            <dd>{pending.client_label()}</dd>
                            {(!mobile)
                                .then(|| {
                                    view! {
                                        <dt>"Code"</dt>
                                        <dd class="device-code">{pending.user_code.clone()}</dd>
                                    }
                                })}
                            <dt>"Requested from"</dt>
                            <dd>{pending.requester_label()}</dd>
                            <dt>"Started"</dt>
                            <dd>{pending.age_label()}</dd>
                            {what}
                        </dl>
                        {(!mobile).then(|| view! { <p class="hint mt-sm">{printed}</p> })}
                        <div class="form-actions">
                            <button
                                type="button"
                                class="btn btn-primary"
                                on:click={move |_| decide(DeviceDecision::Approve)}
                            >
                                {pending.approve_label()}
                            </button>
                            <button
                                type="button"
                                class="btn btn-danger"
                                on:click={move |_| decide(DeviceDecision::Deny)}
                            >
                                "Deny"
                            </button>
                            {(!mobile)
                                .then(|| {
                                    view! {
                                        <button
                                            type="button"
                                            class="btn btn-ghost"
                                            on:click={move |_| request.set(None)}
                                        >
                                            "Enter another code"
                                        </button>
                                    }
                                })}
                        </div>
                    }
                        .into_any()
                }
            }}
        </fieldset>
        <div class="form-actions">
            <Logout />
        </div>
    }
}

/// Sign-out button; an already-invalid session (401) still counts as signed
/// out. `compact` shows only its icon.
#[component]
pub(super) fn Logout(
    /// Whether to show only the icon.
    #[prop(optional)]
    compact: bool,
) -> impl IntoView {
    let feedback = Feedback::new();
    let sign_out = move |_| {
        feedback.run(async move {
            match Client::browser().auth_logout().await {
                Ok(_) => {}
                Err(error) if error.unauthorized() => {}
                Err(error) => return Err(error.into()),
            }
            navigate("/dashboard/");
            Ok(Shown::default())
        });
    };
    let label = compact.then_some("Sign out");
    view! {
        <button
            type="button"
            class={if compact { "btn btn-ghost btn-icon" } else { "btn" }}
            title={label}
            aria-label={label}
            disabled={move || feedback.busy.get()}
            on:click={sign_out}
        >
            {Icon::LogOut.view()}
            {(!compact).then_some("Sign out")}
        </button>
        {feedback.error_view()}
    }
}

/// The directory, read when the page opens and again after each action
/// `feedbacks` report, with the error of a failed read on the first.
pub(super) fn directory(feedbacks: &[Feedback]) -> RwSignal<Option<Directory>> {
    let directory = RwSignal::new(None::<Directory>);
    let feedbacks = feedbacks.to_vec();
    Effect::new(move |_| {
        for feedback in &feedbacks {
            feedback.revision.track();
        }
        let first = feedbacks[0];
        spawn_local(async move {
            match Client::browser().auth_directory().await {
                Ok(value) => directory.set(Some(value)),
                Err(error) => first.error.set(error.to_string()),
            }
        });
    });
    directory
}

/// Whether the signed-in principal is the account `id`.
pub(super) fn own_account(id: &str) -> bool {
    session().get_untracked().is_some_and(|session| {
        session
            .principal
            .user()
            .is_some_and(|signed_in| signed_in.id == id)
    })
}

/// Accounts page: every account the caller may see, each opening its own
/// page, with the pending invitation and enrollment links and the host
/// operator sessions below. Without `accounts:manage`, only the caller's own
/// account is listed.
#[component]
pub(super) fn AccountsPage() -> impl IntoView {
    let feedback = Feedback::new();
    let directory = directory(&[feedback]);
    let manage = can(Permission::Global(GlobalPermission::AccountsManage));
    let account = account_session();
    let inviting = RwSignal::new(false);
    view! {
        <PageHeader
            title="Accounts"
            description="Who can sign in, and what each account and its tokens may do. Managing another account needs accounts:manage and every grant that account holds."
        />
        <InvitationDialog opened={inviting} feedback={feedback} />
        <div class="stack">
            {feedback.view()} <section class="card card-flush" aria-labelledby="accounts-heading">
                <header>
                    <div>
                        <h2 id="accounts-heading">"Accounts"</h2>
                        <p>"Select an account to see its profile, access, passkeys and tokens."</p>
                    </div>
                    <Show when={move || manage.get() && account.get()}>
                        <button
                            type="button"
                            class="btn btn-primary btn-sm"
                            disabled={move || feedback.busy.get()}
                            on:click={move |_| inviting.set(true)}
                        >
                            {Icon::Plus.view()}
                            "Invite"
                        </button>
                    </Show>
                </header>
                {move || match directory.get() {
                    None => {
                        feedback
                            .error
                            .with(String::is_empty)
                            .then(|| loading("Loading accounts…"))
                            .into_any()
                    }
                    Some(data) if data.users.is_empty() => {
                        empty("No accounts yet. Run piquelctl setup on the host and open its link to create the first one.")
                    }
                    Some(data) => {
                        view! {
                            <ul class="list" aria-label="Accounts">
                                {data
                                    .users
                                    .iter()
                                    .map(|account| {
                                        let passkeys = data
                                            .passkeys
                                            .iter()
                                            .filter(|p| p.user_id == account.user.id)
                                            .count();
                                        account_row(account.clone(), passkeys)
                                    })
                                    .collect_view()}
                            </ul>
                        }
                            .into_any()
                    }
                }}
            </section>
            {move || {
                directory
                    .get()
                    .filter(|_| manage.get())
                    .map(|data| {
                        view! {
                            <OperatorSessions directory={data.clone()} feedback={feedback} />
                            <Invitations directory={data} feedback={feedback} />
                        }
                    })
            }}
        </div>
    }
}

/// One account in the directory: its name, access in a few words, and how
/// many passkeys it has; the whole row opens its page.
fn account_row(account: Account, passkeys: usize) -> AnyView {
    let user = account.user;
    let initial = user
        .username
        .chars()
        .next()
        .map_or_else(|| "?".to_owned(), |first| first.to_string());
    let subtitle = if user.display_name.is_empty() {
        short_summary(&account.grants)
    } else {
        format!("{} · {}", user.display_name, short_summary(&account.grants))
    };
    let own = own_account(&user.id);
    view! {
        <li class="list-row list-row-link">
            <span class="avatar" aria-hidden="true">
                {initial}
            </span>
            <span class="title">
                <A href={format!("/dashboard/accounts/{}", user.id)}>{user.username.clone()}</A>
                <small>{subtitle}</small>
            </span>
            {own.then(|| view! { <span class="tag">"You"</span> })}
            <span class="meta">
                {format!("{passkeys} passkey{}", if passkeys == 1 { "" } else { "s" })}
            </span>
            <span class="chevron" aria-hidden="true">
                {Icon::ChevronRight.view()}
            </span>
        </li>
    }
    .into_any()
}

/// Dialog choosing the grants of a new invitation.
#[component]
fn InvitationDialog(
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Reports the outcome of creating the invitation.
    feedback: Feedback,
) -> impl IntoView {
    let grants = RwSignal::new(Grants::default());
    view! {
        <Modal title="Create invitation" opened={opened} wide=true>
            <p class="hint">
                "The account created with this link receives these grants. You can only hand out access you hold."
            </p>
            {move || {
                opened
                    .get()
                    .then(|| {
                        view! { <GrantEditor initial={Grants::default()} value={grants} /> }
                    })
            }}
            <div class="form-actions">
                <button
                    type="button"
                    class="btn btn-primary"
                    on:click={move |_| {
                        opened.set(false);
                        feedback
                            .manage(Manage::CreateInvitation {
                                grants: grants.get_untracked(),
                            });
                    }}
                >
                    "Create link"
                </button>
            </div>
        </Modal>
    }
}

/// Ghost "Activity" link to the audit trail of credential `id`.
fn activity_link(id: &str) -> AnyView {
    view! {
        <a class="btn btn-ghost btn-sm" href={format!("/dashboard/audit?credential={id}")}>
            "Activity"
        </a>
    }
    .into_any()
}

impl Feedback {
    /// Ghost "Revoke" button sending `command`.
    fn revoke_button(self, command: impl Fn() -> Manage + 'static) -> AnyView {
        view! {
            <button
                type="button"
                class="btn btn-ghost btn-sm"
                on:click={move |_| self.manage(command())}
            >
                "Revoke"
            </button>
        }
        .into_any()
    }
}

/// What a credential issued, for a [`CascadeDialog`]'s hint.
const ISSUED: &str = "API tokens, piquelctl logins, links and passkeys created with it, and the sessions those passkeys signed in, in any account.";

/// How far every [`CascadeDialog`] reaches, after its own hint.
const REACH: &str = "It reaches them even when credentials in between have ended.";

/// Confirms a revocation in a dialog with a checked "Also revoke what it
/// issued" box, checked again each time it opens, and `hint` saying what
/// that covers. Confirming runs `on_confirm(cascade)`.
#[component]
fn CascadeDialog(
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// The dialog's title.
    title: &'static str,
    /// What happens, e.g. "piquelctl stops working at once."
    #[prop(into)]
    message: Signal<String>,
    /// What the cascade covers, shown before the shared reach note.
    #[prop(default = ISSUED)]
    hint: &'static str,
    /// The confirming button's label, e.g. "Revoke".
    confirm: &'static str,
    /// Called with whether the box was checked when the user confirms.
    on_confirm: Callback<bool>,
) -> impl IntoView {
    let cascade = RwSignal::new(true);
    Effect::new(move |_| {
        if opened.get() {
            cascade.set(true);
        }
    });
    view! {
        <Modal title={title} opened={opened}>
            <p>{message}</p>
            <div class="stack-sm">
                {checkbox("Also revoke what it issued", cascade)}
                <p class="hint">{hint} " " {REACH}</p>
            </div>
            <div class="form-actions">
                <button type="button" class="btn btn-ghost" on:click={move |_| opened.set(false)}>
                    "Cancel"
                </button>
                <button
                    type="button"
                    class="btn btn-danger"
                    on:click={move |_| {
                        opened.set(false);
                        on_confirm.run(cascade.get_untracked());
                    }}
                >
                    {confirm}
                </button>
            </div>
        </Modal>
    }
}

impl Feedback {
    /// Ghost "Revoke" button for credential `id`, called `name`, confirming in a
    /// [`CascadeDialog`].
    fn revoke_credential(self, id: String, name: &str) -> AnyView {
        let opened = RwSignal::new(false);
        let message = format!("{name} stops working at once.");
        let revoke = Callback::new(move |cascade| {
            self.manage(Manage::RevokeCredential {
                id: id.clone(),
                cascade,
            });
        });
        view! {
            <button type="button" class="btn btn-ghost btn-sm" on:click={move |_| opened.set(true)}>
                "Revoke"
            </button>
            <CascadeDialog
                opened={opened}
                title="Revoke credential"
                message={message}
                confirm="Revoke"
                on_confirm={revoke}
            />
        }
        .into_any()
    }
}

/// Live host operator browser sessions, opened with `piquelctl sign-in-link`.
/// Renders nothing when there are none. A session acts with `admin` on
/// everything, so only callers holding that may revoke one.
#[component]
fn OperatorSessions(
    /// The account directory to list the sessions of.
    directory: Directory,
    /// Reports the outcome of revoking a session.
    feedback: Feedback,
) -> impl IntoView {
    let revoke = can(Permission::Admin);
    let sessions = directory.operator_sessions;
    (!sessions.is_empty()).then(|| {
        let rows = sessions
            .into_iter()
            .map(|session| {
                let id = session.id;
                view! {
                    <tr>
                        <td>{session.operator.to_string()}</td>
                        <td class="muted">{when(session.expires_at * 1000)}</td>
                        <td class="actions">
                            {activity_link(&id)}
                            <Show when={move || {
                                revoke.get()
                            }}>
                                {
                                    let id = id.clone();
                                    feedback.revoke_button(move || Manage::RevokeCredential {
                                            id: id.clone(),
                                            cascade: true,
                                        })
                                }
                            </Show>
                        </td>
                    </tr>
                }
            })
            .collect_view();
        view! {
            <section class="card card-flush">
                <header>
                    <div>
                        <h2>"Host operator sessions"</h2>
                        <p>
                            "Browsers signed in with piquelctl sign-in-link act as the daemon host's operator, with admin on everything, for 12 hours."
                        </p>
                    </div>
                </header>
                <table class="table">
                    <thead>
                        <tr>
                            <th>"Operator"</th>
                            <th>"Expires"</th>
                            <th></th>
                        </tr>
                    </thead>
                    <tbody>{rows}</tbody>
                </table>
            </section>
        }
    })
}

/// Pending invitation and enrollment links, each revocable.
#[component]
fn Invitations(
    /// The account directory to list the links of.
    directory: Directory,
    /// Reports the outcome of revoking a link.
    feedback: Feedback,
) -> impl IntoView {
    let users = directory.users;
    let username = move |id: &str| {
        users
            .iter()
            .find(|account| account.user.id == id)
            .map_or_else(|| id.to_owned(), |account| account.user.username.clone())
    };
    let pending = directory.invitations.is_empty();
    let rows = directory
        .invitations
        .into_iter()
        .map(|invite| {
            let id = invite.id;
            let purpose = invite.user_id.as_deref().map_or_else(
                || summary(&invite.grants),
                |user| format!("Add a passkey to {}", username(user)).into_any(),
            );
            view! {
                <tr>
                    <td>{username(&invite.issuer_id)}</td>
                    <td>{purpose}</td>
                    <td class="muted">{when(invite.expires_at * 1000)}</td>
                    <td class="actions">
                        {feedback.revoke_button(move || Manage::RevokeInvitation {
                                id: id.clone(),
                            })}
                    </td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <section class="card card-flush">
            <header>
                <div>
                    <h2>"Pending links"</h2>
                    <p>
                        "Invitation and enrollment links expire after 24 hours. Whoever completes an invitation first chooses the account details."
                    </p>
                </div>
            </header>
            {if pending {
                empty("No pending links.")
            } else {
                view! {
                    <table class="table">
                        <thead>
                            <tr>
                                <th>"Issued by"</th>
                                <th>"Grants"</th>
                                <th>"Expires"</th>
                                <th></th>
                            </tr>
                        </thead>
                        <tbody>{rows}</tbody>
                    </table>
                }
                    .into_any()
            }}
        </section>
    }
}

/// Tabs of an account's page.
const ACCOUNT_TABS: [Tab; 2] = [Tab::Profile, Tab::Access];

/// One account's page, `/accounts/:id`: its profile and grants on one tab,
/// its passkeys, sessions and tokens on the other, and deletion. Passkeys
/// and tokens are only created for the signed-in account itself; others
/// receive an enrollment link instead, which the host operator, not being an
/// account, cannot issue. Each card reads its own part of the directory, so
/// the refetch after an action remounts only the cards whose data changed,
/// keeping an edit open in another.
#[component]
pub(super) fn AccountPage() -> impl IntoView {
    let params = use_params_map();
    let id = Memo::new(move |_| params.with(|params| params.get("id").unwrap_or_default()));
    let feedback = Feedback::new();
    let adding = Feedback::new();
    let creating = Feedback::new();
    let directory = directory(&[feedback, adding, creating]);
    let manage = can(Permission::Global(GlobalPermission::AccountsManage));
    let account = Memo::new(move |_| {
        directory.with(|data| {
            data.as_ref().map(|data| {
                id.with(|id| {
                    data.users
                        .iter()
                        .find(|account| &account.user.id == id)
                        .cloned()
                })
            })
        })
    });
    let shown = Memo::new(move |_| {
        account.with(|account| {
            account
                .as_ref()
                .map(|account| account.as_ref().map(|account| account.user.id.clone()))
        })
    });
    let user =
        Memo::new(move |_| account.with(|account| account.clone().flatten().map(|a| a.user)));
    let grants =
        Memo::new(move |_| account.with(|account| account.clone().flatten().map(|a| a.grants)));
    let passkeys = Memo::new(move |_| {
        directory.with(|data| {
            data.as_ref().map_or_default(|data| {
                id.with(|id| {
                    data.passkeys
                        .iter()
                        .filter(|p| &p.user_id == id)
                        .cloned()
                        .collect::<Vec<_>>()
                })
            })
        })
    });
    let credentials = Memo::new(move |_| {
        directory.with(|data| {
            data.as_ref().map_or_default(|data| {
                id.with(|id| {
                    data.credentials
                        .iter()
                        .filter(|c| &c.user_id == id)
                        .cloned()
                        .collect::<Vec<_>>()
                })
            })
        })
    });
    let requested = use_query_map().with_untracked(|query| query.get("tab"));
    let tabs = TabSet::new(
        "Account sections",
        RwSignal::new(named_tab(&ACCOUNT_TABS, requested.as_deref())),
    );
    remember_tab(tabs.selected);
    view! {
        {move || match shown.get() {
            None => {
                view! {
                    {breadcrumb("/dashboard/accounts", "Accounts", "Account")}
                    {feedback.error_view()}
                    {move || {
                        feedback
                            .error
                            .with(String::is_empty)
                            .then(|| loading("Loading the account…"))
                    }}
                }
                    .into_any()
            }
            Some(None) => {
                view! {
                    {breadcrumb("/dashboard/accounts", "Accounts", "Account")}
                    <div class="stack-sm">
                        {Tone::Bad.notice("This account no longer exists, or you may not see it.")}
                        <div class="btn-group">
                            <A attr:class="btn" href="/dashboard/accounts">
                                {Icon::ArrowLeft.view()}
                                "Back to accounts"
                            </A>
                        </div>
                    </div>
                }
                    .into_any()
            }
            Some(Some(user_id)) => {
                let own = own_account(&user_id);
                let user_id = StoredValue::new(user_id);
                view! {
                    {move || {
                        user.get()
                            .map(|user| {
                                view! {
                                    {breadcrumb("/dashboard/accounts", "Accounts", user.username.clone())}
                                    <header class="detail-head">
                                        <div class="detail-title">
                                            <h1>{user.username.clone()}</h1>
                                            {own.then(|| view! { <span class="tag">"You"</span> })}
                                        </div>
                                        <div class="page-actions">
                                            <DeleteAccount user={user} feedback={feedback} />
                                        </div>
                                    </header>
                                }
                            })
                    }}
                    <div class="stack-sm mb-md">
                        {feedback.view()} {adding.outcome()} {creating.outcome()}
                    </div>
                    {tabs.bar(&ACCOUNT_TABS, None)}
                    {tabs
                        .panel(
                            Tab::Profile,
                            view! {
                                <fieldset class="stack" disabled={move || feedback.busy.get()}>
                                    {move || {
                                        user.get()
                                            .map(|user| {
                                                view! { <Profile user={user} feedback={feedback} /> }
                                            })
                                    }}
                                    {move || {
                                        grants
                                            .get()
                                            .map(|grants| {
                                                view! {
                                                    <Access
                                                        description="What the account, and every token it creates, may do."
                                                        grants={grants}
                                                        editable={manage}
                                                        save={Callback::new(move |grants| {
                                                            Ok(Manage::SetGrants {
                                                                user_id: user_id.get_value(),
                                                                grants,
                                                            })
                                                        })}
                                                        feedback={feedback}
                                                    />
                                                }
                                            })
                                    }}
                                </fieldset>
                            },
                        )}
                    {tabs
                        .panel(
                            Tab::Access,
                            view! {
                                <fieldset class="stack" disabled={move || feedback.busy.get()}>
                                    {move || {
                                        view! {
                                            <Passkeys
                                                passkeys={passkeys.get()}
                                                user={user_id.get_value()}
                                                own={own}
                                                feedback={feedback}
                                                adding={adding}
                                            />
                                        }
                                    }}
                                    {move || {
                                        grants
                                            .get()
                                            .map(|grants| {
                                                view! {
                                                    <Credentials
                                                        credentials={credentials.get()}
                                                        user={user_id.get_value()}
                                                        grants={grants}
                                                        own={own}
                                                        feedback={feedback}
                                                        creating={creating}
                                                    />
                                                }
                                            })
                                    }}
                                </fieldset>
                            },
                        )}
                }
                    .into_any()
            }
        }}
    }
}

/// "Delete account", which confirms, then deletes `user` with its passkeys,
/// sessions and tokens and returns to the directory.
#[component]
fn DeleteAccount(
    /// The account to delete.
    user: User,
    /// Reports the outcome of deleting it.
    feedback: Feedback,
) -> impl IntoView {
    let navigate = use_navigate();
    let opened = RwSignal::new(false);
    let message = format!(
        "Delete account '{}' and all its passkeys, sessions, and tokens? This cannot be undone.",
        user.username
    );
    let delete = Callback::new(move |cascade| {
        let (user_id, navigate) = (user.id.clone(), navigate.clone());
        feedback.run(async move {
            let shown = manage(Manage::DeleteUser { user_id, cascade }).await?;
            navigate("/dashboard/accounts", NavigateOptions::default());
            Ok(shown)
        });
    });
    view! {
        <button
            type="button"
            class="btn btn-danger"
            disabled={move || feedback.busy.get()}
            on:click={move |_| opened.set(true)}
        >
            "Delete account"
        </button>
        <CascadeDialog
            opened={opened}
            title="Delete account"
            message={message}
            hint="What its sessions, tokens and passkeys issued in other accounts: API tokens, piquelctl logins, links and passkeys, and the sessions those passkeys signed in."
            confirm="Delete account"
            on_confirm={delete}
        />
    }
}

/// The account's username and display name, saved together.
#[component]
fn Profile(
    /// The account to edit.
    user: User,
    /// Reports the outcome of saving it.
    feedback: Feedback,
) -> impl IntoView {
    let id = StoredValue::new(user.id);
    let saved = StoredValue::new((user.username.clone(), user.display_name.clone()));
    let username = RwSignal::new(user.username);
    let display_name = RwSignal::new(user.display_name);
    let changed = move || {
        saved.with_value(|(name, display)| {
            username.with(|value| value != name) || display_name.with(|value| value != display)
        })
    };
    view! {
        <section class="card" aria-labelledby="profile-heading">
            <header>
                <div>
                    <h3 id="profile-heading">"Profile"</h3>
                    <p>
                        "The username signs in and names the account everywhere; the display name is for people."
                    </p>
                </div>
            </header>
            <form
                class="stack-sm"
                on:submit={move |event| {
                    event.prevent_default();
                    feedback
                        .manage(Manage::UpdateUser {
                            user_id: id.get_value(),
                            username: username.get_untracked(),
                            display_name: display_name.get_untracked(),
                        });
                }}
            >
                <div class="form-grid">
                    {text_field("Username", username)} {text_field("Display name", display_name)}
                </div>
                <div class="form-actions">
                    <button type="submit" class="btn btn-primary" disabled={move || !changed()}>
                        "Save profile"
                    </button>
                </div>
            </form>
        </section>
    }
}

/// The **Access** card: `grants`, edited in place when `editable`, then
/// saved with the command `save` makes of the new grants, or the message
/// of why they cannot be saved.
#[component]
pub(super) fn Access(
    /// What the grants cover, under the card's heading.
    description: &'static str,
    /// The current grants.
    grants: Grants,
    /// Whether the viewer may change them.
    #[prop(into)]
    editable: Signal<bool>,
    /// The most the grants may hold, shown as the effective access while
    /// editing; `None` for no limit.
    #[prop(optional_no_strip)]
    limit: Option<Grants>,
    /// Whether the grants are an agent's, which offers only the permissions
    /// agents may hold.
    #[prop(optional)]
    agent: bool,
    /// The command saving the new grants.
    save: Callback<Grants, Result<Manage, String>>,
    /// Reports the outcome of saving them.
    feedback: Feedback,
) -> impl IntoView {
    let editing = RwSignal::new(false);
    let initial = StoredValue::new(grants.clone());
    let limit = StoredValue::new(limit);
    let grants = RwSignal::new(grants);
    view! {
        <section class="card" aria-labelledby="access-heading">
            <header>
                <div>
                    <h3 id="access-heading">"Access"</h3>
                    <p>{description}</p>
                </div>
                <Show when={move || editable.get() && !editing.get()}>
                    <button type="button" class="btn btn-sm" on:click={move |_| editing.set(true)}>
                        {Icon::Pencil.view()}
                        "Edit grants"
                    </button>
                </Show>
            </header>
            <Show when={move || editing.get()} fallback={move || summary(&initial.get_value())}>
                <GrantEditor
                    initial={initial.get_value()}
                    value={grants}
                    limit={limit.get_value()}
                    agent={agent}
                />
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        on:click={move |_| {
                            match save.run(grants.get_untracked()) {
                                Ok(command) => {
                                    editing.set(false);
                                    feedback.manage(command);
                                }
                                Err(problem) => feedback.error.set(problem),
                            }
                        }}
                    >
                        "Save grants"
                    </button>
                    <button type="button" class="btn" on:click={move |_| editing.set(false)}>
                        "Cancel"
                    </button>
                </div>
            </Show>
        </section>
    }
}

/// An account's passkeys, each a row renamed in place or removed. The
/// account itself registers new ones (`own`) through the **Add passkey**
/// dialog, whose outcome `adding` reports; others receive an enrollment link.
#[component]
fn Passkeys(
    /// The account's passkeys.
    passkeys: Vec<PasskeyView>,
    /// ID of the account.
    user: String,
    /// Whether the signed-in account is this one.
    own: bool,
    /// Reports the outcome of renaming or removing a passkey.
    feedback: Feedback,
    /// Reports the outcome of adding a passkey.
    adding: Feedback,
) -> impl IntoView {
    let issuer = account_session().get_untracked();
    let user = StoredValue::new(user);
    let opened = RwSignal::new(false);
    let passkey_name = RwSignal::new(String::new());
    let add = move |()| {
        adding.run(async move {
            register(RegistrationStart {
                invitation: None,
                user_id: Some(user.get_value()),
                username: String::new(),
                display_name: String::new(),
                passkey_name: passkey_name.get_untracked(),
            })
            .await?;
            opened.set(false);
            Ok(("Passkey added.".into(), None))
        });
    };
    let action = if own {
        view! {
            <button
                type="button"
                class="btn btn-sm"
                on:click={move |_| {
                    passkey_name.set("New passkey".into());
                    adding.error.set(String::new());
                    opened.set(true);
                }}
            >
                {Icon::Key.view()}
                "Add passkey"
            </button>
        }
        .into_any()
    } else if issuer {
        view! {
            <button
                type="button"
                class="btn btn-sm"
                on:click={move |_| {
                    feedback
                        .manage(Manage::CreateEnrollment {
                            user_id: user.get_value(),
                        });
                }}
            >
                {Icon::Key.view()}
                "Create enrollment link"
            </button>
        }
        .into_any()
    } else {
        ().into_any()
    };
    let hint = if own {
        "Each passkey signs in to this account from one device or password manager; a second one means losing a device doesn't lock you out."
    } else if issuer {
        "Only the account owner can add passkeys. Send them a single-use enrollment link."
    } else {
        "Only the account owner can add passkeys. An account with accounts:manage can send them a single-use enrollment link."
    };
    view! {
        <section class="card" aria-labelledby="passkeys-heading">
            <header>
                <div>
                    <h3 id="passkeys-heading">"Passkeys"</h3>
                    <p>{hint}</p>
                </div>
                {action}
            </header>
            {if passkeys.is_empty() {
                empty(
                    "No passkeys. This account cannot sign in to the dashboard until one is added.",
                )
            } else {
                view! {
                    <ul class="list" aria-label="Passkeys">
                        {passkeys
                            .into_iter()
                            .map(|key| view! { <PasskeyRow passkey={key} feedback={feedback} /> })
                            .collect_view()}
                    </ul>
                }
                    .into_any()
            }}
            <FormModal
                title="Add passkey"
                opened={opened}
                busy={adding.busy}
                error={adding.error_signal()}
                submit="Add passkey"
                on_submit={Callback::new(add)}
            >
                <p class="hint">
                    "Name the passkey after where it lives, such as Phone or Laptop. Your browser then asks you to save it."
                </p>
                {text_field("Passkey name", passkey_name)}
            </FormModal>
        </section>
    }
}

/// One passkey: its name, **Edit** turning the row into a rename form, and
/// **Remove**.
#[component]
fn PasskeyRow(
    /// The passkey to show.
    passkey: PasskeyView,
    /// Reports the outcome of renaming or removing it.
    feedback: Feedback,
) -> impl IntoView {
    let id = StoredValue::new(passkey.id);
    let saved = StoredValue::new(passkey.name.clone());
    let label = RwSignal::new(passkey.name.clone());
    let editing = RwSignal::new(false);
    let removing = RwSignal::new(false);
    let remove = Callback::new(move |cascade| {
        feedback.manage(Manage::RemovePasskey {
            id: id.get_value(),
            cascade,
        });
    });
    let rename = move |event: ev::SubmitEvent| {
        event.prevent_default();
        editing.set(false);
        feedback.manage(Manage::RenamePasskey {
            id: id.get_value(),
            name: label.get_untracked(),
        });
    };
    view! {
        <li class="list-row">
            <Show
                when={move || editing.get()}
                fallback={move || {
                    view! {
                        <span class="title">{Icon::Key.view()} " " {saved.get_value()}</span>
                        {row_actions(
                            || false,
                            move || {
                                label.set(saved.get_value());
                                editing.set(true);
                            },
                            move || removing.set(true),
                        )}
                    }
                }}
            >
                <form class="form-row" on:submit={rename}>
                    {text_field("Passkey name", label)}
                    <button type="submit" class="btn btn-primary btn-sm">
                        "Save"
                    </button>
                    <button
                        type="button"
                        class="btn btn-ghost btn-sm"
                        on:click={move |_| editing.set(false)}
                    >
                        "Cancel"
                    </button>
                </form>
            </Show>
            <CascadeDialog
                opened={removing}
                title="Remove passkey"
                message={Signal::derive(move || {
                    format!(
                        "{} can no longer sign in. If it's the account's first passkey, its other passkeys were usually added through it and are removed too: to keep them, clear the box below.",
                        saved.get_value(),
                    )
                })}
                hint="The sessions it signed in, and the API tokens, piquelctl logins, links and passkeys those created, in any account."
                confirm="Remove"
                on_confirm={remove}
            />
        </li>
    }
}

/// An account's sessions and API tokens, with what each may do within the
/// account's `grants`, a button revoking them all, and for the account
/// itself (`own`) the **New token** dialog, whose outcome `creating` reports.
#[component]
fn Credentials(
    /// The account's sessions and API tokens.
    credentials: Vec<CredentialView>,
    /// ID of the account.
    user: String,
    /// The account's grants, which bound what each credential may do.
    grants: Grants,
    /// Whether the signed-in account is this one.
    own: bool,
    /// Reports the outcome of revoking credentials.
    feedback: Feedback,
    /// Reports the outcome of creating a token.
    creating: Feedback,
) -> impl IntoView {
    let user = StoredValue::new(user);
    let revoking_all = RwSignal::new(false);
    let revoke_all = Callback::new(move |cascade| {
        feedback.manage(Manage::RevokeAll {
            user_id: user.get_value(),
            cascade,
        });
    });
    let rows = credentials
        .into_iter()
        .map(|credential| {
            let revoke = feedback.revoke_credential(credential.id.clone(), &credential.name);
            let access = credential
                .grants
                .as_ref()
                .map(|limit| limit.intersection(&grants))
                .map_or_else(
                    || "Full account access".into_any(),
                    |grants| summary(&grants),
                );
            view! {
                <tr>
                    <td>
                        {credential.name}
                        {credential
                            .oauth_client
                            .map(|client| {
                                let client = ClientRegistration::describe(&client).into_owned();
                                view! { <div class="muted">{format!("Connected by {client}")}</div> }
                            })}
                        {credential
                            .phone_alerts
                            .then(|| view! { <div class="muted">"Alerts its phone"</div> })}
                    </td>
                    <td>{Tone::Neutral.badge(credential.kind)}</td>
                    <td>
                        {access}
                        {credential
                            .tailnet
                            .map(|binding| {
                                view! {
                                    <div class="muted">
                                        {format!("Only from tailnet {binding}")}
                                    </div>
                                }
                            })}
                    </td>
                    <td class="muted">{when(credential.last_used_at * 1000)}</td>
                    <td class="muted">
                        {credential
                            .expires_at
                            .map_or_else(|| "Never".into_any(), |t| when(t * 1000))}
                    </td>
                    <td class="actions">
                        {activity_link(&credential.id)}
                        {revoke}
                    </td>
                </tr>
            }
        })
        .collect::<Vec<_>>();
    view! {
        <section class="card card-flush" aria-labelledby="credentials-heading">
            <header>
                <div>
                    <h3 id="credentials-heading">"Sessions and API tokens"</h3>
                    <p>
                        "Everything acting as this account: browser sessions, mobile app and piquelctl logins, and API tokens."
                    </p>
                </div>
                <span class="btn-group">
                    {own
                        .then(|| {
                            view! { <NewToken grants={grants.clone()} creating={creating} /> }
                        })}
                    <button
                        type="button"
                        class="btn btn-danger btn-sm"
                        on:click={move |_| revoking_all.set(true)}
                    >
                        "Revoke all"
                    </button>
                </span>
                <CascadeDialog
                    opened={revoking_all}
                    title="Revoke all sessions and tokens"
                    message="Every session, piquelctl login and API token of this account stops working at once, including the session you're using if it's yours. This also removes the passkeys the account added while signed in, usually all but its first: to keep them, clear the box below."
                    hint="API tokens, piquelctl logins, links and passkeys they created, and the sessions those passkeys signed in, in any account."
                    confirm="Revoke all"
                    on_confirm={revoke_all}
                />
            </header>
            {if rows.is_empty() {
                empty("No active sessions or tokens.")
            } else {
                view! {
                    <table class="table">
                        <thead>
                            <tr>
                                <th>"Name"</th>
                                <th>"Kind"</th>
                                <th>"Access"</th>
                                <th>"Last used"</th>
                                <th>"Expires"</th>
                                <th></th>
                            </tr>
                        </thead>
                        <tbody>{rows}</tbody>
                    </table>
                }
                    .into_any()
            }}
        </section>
    }
}

/// **New token** and its dialog, creating an API token of the signed-in
/// account, limited to its `grants`; new tokens start read-only.
#[component]
fn NewToken(
    /// The signed-in account's grants, which limit the new token.
    grants: Grants,
    /// Reports the outcome of creating the token.
    creating: Feedback,
) -> impl IntoView {
    let opened = RwSignal::new(false);
    let token_name = RwSignal::new(String::new());
    let days = RwSignal::new("90".to_owned());
    let tailnet = RwSignal::new(String::new());
    let token_grants = RwSignal::new(Grants::default());
    let initial = StoredValue::new(Preset::ReadOnly.grants(&Scope::All).intersection(&grants));
    let limit = StoredValue::new(grants);
    let create = move |()| {
        let form = TokenForm {
            name: token_name.get_untracked(),
            days: days.get_untracked(),
            tailnet: tailnet.get_untracked(),
        };
        match form.command(token_grants.get_untracked()) {
            Ok(command) => {
                creating.run(async move {
                    let shown = manage(command).await?;
                    opened.set(false);
                    Ok(shown)
                });
            }
            Err(problem) => creating.error.set(problem.into()),
        }
    };
    view! {
        <button
            type="button"
            class="btn btn-sm"
            on:click={move |_| {
                token_name.set(String::new());
                days.set("90".into());
                tailnet.set(String::new());
                creating.error.set(String::new());
                opened.set(true);
            }}
        >
            {Icon::Plus.view()}
            "New token"
        </button>
        <FormModal
            title="New API token"
            opened={opened}
            busy={creating.busy}
            error={creating.error_signal()}
            submit="Create token"
            on_submit={Callback::new(create)}
            wide=true
        >
            <p class="hint">
                "The token acts with these grants, limited by this account's access, and cannot create credentials."
            </p>
            {move || {
                opened
                    .get()
                    .then(|| {
                        view! {
                            <GrantEditor
                                initial={initial.get_value()}
                                value={token_grants}
                                limit={Some(limit.get_value())}
                            />
                        }
                    })
            }}
            <div class="form-grid">
                {text_field("New token name", token_name)} {days_field("Expires in days (blank: never)", days, None)}
                {text_field("Tailnet user or tag (optional, e.g. tag:ci)", tailnet)}
            </div>
        </FormModal>
    }
}

/// `/dashboard/oauth/authorize`: where an MCP client's OAuth authorization
/// request lands, its parameters in the query. Checks the client, then lets
/// an account approve it (see [`OAuthConsent`]); the host operator, who owns
/// no agents, is told to sign in with an account.
#[component]
pub(super) fn OAuthConsentPage() -> impl IntoView {
    let params = StoredValue::new(use_query_map().with_untracked(|query| {
        let get = |key| query.get(key).unwrap_or_default();
        AuthorizationParams {
            response_type: get("response_type"),
            client_id: get("client_id"),
            redirect_uri: get("redirect_uri"),
            code_challenge: get("code_challenge"),
            code_challenge_method: get("code_challenge_method"),
            state: query.get("state"),
            resource: query.get("resource"),
            scope: query.get("scope"),
        }
    }));
    let client = LocalResource::new(move || {
        let params = params.get_value();
        async move {
            Client::browser()
                .auth_oauth_client(&params)
                .await
                .map_err(|error| {
                    let step = "piqueld MCP sign-in: checking the client before consent";
                    let details = if let ClientError::Api { status, error } = &error {
                        let summary = format!("{step}\nHTTP {} ({})", status.as_u16(), error.code);
                        if error.request_id.is_empty() {
                            summary
                        } else {
                            format!("{summary}\nRequest ID: {}", error.request_id)
                        }
                    } else {
                        step.to_owned()
                    };
                    let retry = error.retry_read();
                    let next = if retry {
                        "No access was granted. Check again to retry the lookup without approving the app."
                    } else if error.unauthorized() {
                        "No access was granted. Sign in to the dashboard again, then reconnect from your MCP client."
                    } else if matches!(&error, ClientError::Api { error, .. } if error.code == ApiErrorCode::CredentialScoped) {
                        "No access was granted. Sign in with your full account, then reconnect from your MCP client."
                    } else {
                        "No access was granted. After correcting the settings, start sign-in again from your MCP client."
                    };
                    (error.user_message(), retry, details, next)
                })
        }
    });
    let shown = move || match client.get() {
        None => loading("Checking the app…"),
        Some(Ok(client)) => {
            view! { <OAuthConsent client={client} request={params.get_value()} /> }.into_any()
        }
        Some(Err((message, retry, details, next))) => view! {
            <section class="card stack-sm">
                <h2>"Couldn't verify the app"</h2>
                {Tone::Bad.notice(message)}
                <p>{next}</p>
                <pre class="secret-box">{details.clone()}</pre>
                <div class="btn-group">
                    {retry.then(|| view! {
                        <button type="button" class="btn btn-sm" on:click={move |_| {
                            client.set(None);
                            client.refetch();
                        }}>"Check again"</button>
                    })}
                    {super::ui::copy_button("Copy error details", details)}
                    {super::ui::guide("networking/mcp", "MCP sign-in help")}
                </div>
            </section>
        }
        .into_any(),
    };
    let account = account_session();
    view! {
        <PageHeader
            title="Connect an app"
            description="An app asks to use piqueld on your behalf, as an agent with the access you choose."
        />
        {move || {
            if account.get() {
                shown()
            } else {
                Tone::Warn
                    .notice(
                        "The host operator cannot connect apps: each app acts as an agent of an account. Sign in with an account instead.",
                    )
            }
        }}
    }
}

/// Reviews one checked authorization request: who asks, where approving
/// sends the browser, and the agent to create. **Approve** creates the agent,
/// asking for a passkey first when the sign-in is not recent, and follows the
/// client's redirect with the code; **Deny** follows it with `access_denied`.
#[component]
fn OAuthConsent(
    /// The client described by its metadata document or registration.
    client: OAuthClientView,
    /// The request's parameters, sent back with the approval.
    request: AuthorizationParams,
) -> impl IntoView {
    let feedback = Feedback::new();
    let mut name = client.client_name.clone();
    name.truncate(name.floor_char_boundary(MAX_BEARER_NAME_BYTES));
    let name = RwSignal::new(name);
    let days = RwSignal::new(client.max_days.min(30).to_string());
    let grants = RwSignal::new(Grants::default());
    let limit = super::access::grants().get_untracked();
    let initial = Preset::ReadOnly.grants(&Scope::All).intersection(&limit);
    let max_days = client.max_days;
    let request = StoredValue::new(request);
    let approve = move |_| {
        feedback.run(async move {
            let grants = AgentGrants::try_from(grants.get_untracked())
                .map_err(|error| ActionError::Message(error.to_string()))?;
            let days = days
                .get_untracked()
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|days| (1..=max_days).contains(days))
                .ok_or_else(|| {
                    ActionError::Message(format!("Choose a lifetime from 1 to {max_days} days."))
                })?;
            let approval = OAuthApproval {
                request: request.get_value(),
                name: name.get_untracked().trim().to_owned(),
                days,
                grants,
            };
            let client = Client::browser();
            let approved = confirmed(|| client.auth_oauth_approve(&approval)).await?;
            navigate(&approved.redirect_url);
            Ok(("Approved. Returning you to the app…".into(), None))
        });
    };
    view! {
        <section class="card oauth-consent">
            <div class="oauth-client">
                <h2>{client.client_name.clone()}</h2>
                <p>
                    "Approving returns you to " <strong class="oauth-host">{client.redirect_host.clone()}</strong>
                </p>
                <dl class="kv">
                    <dt>"App"</dt>
                    <dd>
                        {if client.registered {
                            "Registered itself, so piqueld can't confirm its name".into_any()
                        } else {
                            view! { <code>{client.client_id.clone()}</code> }.into_any()
                        }}
                    </dd>
                    <dt>"Returns to"</dt>
                    <dd>
                        <code>{client.redirect_uri.clone()}</code>
                    </dd>
                    <dt>"Endpoint"</dt>
                    <dd>
                        <code>{client.resource.clone()}</code>
                    </dd>
                </dl>
            </div>
            {Tone::Warn
                .notice(
                    if client.registered {
                        "Approve only a request you started yourself, from an app that returns you to the address above: any app can register under any name. The app acts as you, within the access below, until the agent expires or you revoke it."
                    } else {
                        "Approve only a request you started yourself, from the app named above. The app acts as you, within the access below, until the agent expires or you revoke it."
                    },
                )}
            {feedback.error_view()}
            <fieldset class="stack-sm" disabled={move || feedback.busy.get()}>
                <div class="form-grid">
                    {text_field("Agent name", name)}
                    {days_field(format!("Expires in days (at most {max_days})"), days, Some(max_days))}
                </div>
                <p class="hint">"Access starts with the read-only preset, limited to your permissions. Choose a preset or adjust individual permissions below."</p>
                <GrantEditor initial={initial} value={grants} limit={Some(limit)} agent=true />
                {move || grants.with(super::access::approval_summary)}
                <div class="form-actions">
                    <button type="button" class="btn btn-primary" on:click={approve}>
                        "Approve"
                    </button>
                    <a class="btn" href={client.deny_url.clone()}>
                        "Deny"
                    </a>
                </div>
            </fieldset>
        </section>
    }
}
