//! First-run onboarding: asks where the owner will open piqueld, guides
//! them through the steps piqueld's setup plan says remain to reach that
//! address (restarting there when it moves), creates the first
//! administrator account at it, then suggests what to do next.
mod choose;
mod dns;
mod plan;

use super::auth::{brand, navigate, register};
use super::card::Refresh;
use super::probe;
use super::ui::{Icon, Tone, copy_button, guide, text_field};
use super::{BestEffort, ClientErrorExt as _};
use crate::auth::OriginHost;
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use piqueld_client::{
    Client,
    auth::RegistrationStart,
    setup::{SetupGoal, SetupMove, SetupPlan, SetupStatus, SetupStepId},
    system::{CheckAction, CheckState, SettingSource},
};
use std::time::Duration;

/// How often the plan is read again while a step waits for a person or for
/// piqueld.
const PLAN_POLL: Duration = Duration::from_secs(2);

/// The `sessionStorage` key holding the chosen [`SetupGoal`], or `null`
/// while the owner chooses one, so a reload resumes where they were.
const GOAL_KEY: &str = "piqueld.setup.goal";

/// The query a setup link carries after onboarding moved the dashboard to
/// its origin, so onboarding there guides toward that address instead of
/// asking for one, or of resuming a goal an earlier visit left there.
const MOVED_QUERY: &str = "?moved";

/// What onboarding shows.
#[derive(Clone)]
enum Phase {
    /// Where the owner will open piqueld.
    Choose,
    /// The steps toward a goal, or toward the address piqueld infers when
    /// `None`, ending with account creation.
    Guide(Option<SetupGoal>),
    /// piqueld restarting at the dashboard's new address.
    Restarting(Restarting),
    /// The account exists; suggests what to do next.
    Finished,
}

/// Active restart transition after moving the dashboard.
#[derive(Clone)]
struct Restarting {
    /// Target origin piqueld is restarting at.
    url: String,
    /// Rotated onboarding link on the target origin, opened only once this
    /// installation answers there: whoever serves it can read its secret.
    redirect_url: String,
    /// The `setup_id` this installation answers there once it restarted.
    setup_id: String,
    /// Set once polling has waited long enough to say what to do.
    slow: RwSignal<bool>,
    /// Whether the last probe reached a piqueld with another `setup_id`:
    /// this one before it stops, or another installation.
    stranger: RwSignal<bool>,
}

impl Restarting {
    /// The restart moving the dashboard to `address`.
    fn new(address: SetupMove) -> Self {
        Self {
            url: address.url,
            redirect_url: (address.onboarding_url).replacen('#', &format!("{MOVED_QUERY}#"), 1),
            setup_id: address.setup_id,
            slow: RwSignal::new(false),
            stranger: RwSignal::new(false),
        }
    }

    /// Opens the rotated link once this installation, restarted, answers
    /// `/health` at the target origin, polling every second until then or
    /// until the page showing `phase` is gone.
    fn follow(self, phase: RwSignal<Phase>) {
        let slow = self.slow;
        spawn_local(async move {
            TimeoutFuture::new(15_000).await;
            slow.try_set(true);
        });
        spawn_local(async move {
            let health = format!("{}/health", self.url);
            loop {
                let answer = probe(&health).await;
                if phase.is_disposed() {
                    return;
                }
                if answer.as_ref() == Some(&self.setup_id) {
                    navigate(&self.redirect_url);
                    return;
                }
                self.stranger.maybe_update(|stranger| {
                    std::mem::replace(stranger, answer.is_some()) != answer.is_some()
                });
                TimeoutFuture::new(1000).await;
            }
        });
    }
}

/// Shared onboarding state.
#[derive(Clone, Copy)]
struct Wizard {
    /// Current onboarding status from the daemon.
    status: RwSignal<SetupStatus>,
    /// The steps toward the guided goal; `None` until loaded.
    plan: RwSignal<Option<SetupPlan>>,
    /// Whether an async action is running.
    busy: RwSignal<bool>,
    /// Invalidates plan requests started before the latest action.
    generation: StoredValue<u64>,
    /// Current error notice; empty when none.
    error: RwSignal<String>,
    /// What onboarding shows.
    phase: RwSignal<Phase>,
}

impl Wizard {
    /// Clears the current error and runs `task` while marking the wizard busy.
    fn run(self, task: impl Future<Output = Result<(), String>> + 'static) {
        if self.busy.get_untracked() {
            return;
        }
        self.generation.update_value(|generation| *generation += 1);
        self.busy.set(true);
        self.error.set(String::new());
        spawn_local(async move {
            if let Err(error) = task.await {
                self.error.try_set(error);
            }
            self.busy.try_set(false);
        });
    }

    /// The goal being guided toward, `None` for the inferred one.
    fn goal(self) -> Option<SetupGoal> {
        self.phase.with_untracked(|phase| match phase {
            Phase::Guide(goal) => goal.clone(),
            _ => None,
        })
    }

    /// Reads the plan toward the guided goal, then the status, into
    /// `self.plan` and `self.status`, so the plan renders with a status at
    /// least as new.
    async fn reload(self) -> Result<(), String> {
        let client = Client::browser();
        let unread = |error: piqueld_client::ClientError| {
            format!("Could not read the setup steps: {}", error.user_message())
        };
        let plan = client.setup_plan(self.goal()).await.map_err(unread)?;
        let status = client.setup_status().await.map_err(unread)?;
        self.status.try_set(status);
        self.plan.try_set(Some(plan));
        Ok(())
    }

    /// Guides toward `goal`, remembering it for a reload of this origin.
    fn guide(self, goal: SetupGoal) {
        Self::remember(Some(&goal));
        self.plan.set(None);
        self.phase.set(Phase::Guide(Some(goal)));
        self.run(self.reload());
    }

    /// Goes back to choosing an address, remembering that for a reload.
    fn choose(self) {
        Self::remember(None);
        self.error.set(String::new());
        self.phase.set(Phase::Choose);
    }

    /// What a previous page load on this origin was doing: guiding toward
    /// the goal it chose, or choosing one.
    fn remembered() -> Option<Phase> {
        let storage = web_sys::window()?.session_storage().ok().flatten()?;
        let stored = storage.get_item(GOAL_KEY).ok().flatten()?;
        let goal: Option<SetupGoal> = serde_json::from_str(&stored).ok()?;
        Some(goal.map_or(Phase::Choose, |goal| Phase::Guide(Some(goal))))
    }

    /// Remembers `goal` for this tab and origin, or that the owner is
    /// choosing one when `None`; when storage is blocked, a reload starts
    /// over.
    fn remember(goal: Option<&SetupGoal>) {
        if let Some(storage) =
            web_sys::window().and_then(|window| window.session_storage().ok().flatten())
            && let Ok(stored) = serde_json::to_string(&goal)
        {
            storage.set_item(GOAL_KEY, &stored).best_effort();
        }
    }

    /// Forgets what this tab was doing on this origin, so the next load
    /// starts from the setup status.
    fn forget() {
        if let Some(storage) =
            web_sys::window().and_then(|window| window.session_storage().ok().flatten())
        {
            storage.remove_item(GOAL_KEY).best_effort();
        }
    }

    /// Takes the plan's next step toward the guided goal and shows the plan
    /// afterwards, with the status read after it. When piqueld moved the
    /// dashboard, whichever step was shown, follows its restart there
    /// instead. A refused step shows its error beside the refreshed plan.
    fn advance(self) {
        let goal = self.goal();
        self.run(async move {
            let client = Client::browser();
            let advance = match client.setup_advance(goal).await {
                Ok(advance) => advance,
                Err(error) => return self.reload().await.and(Err(error.user_message())),
            };
            if let Some(restarting) = advance.address.map(Restarting::new) {
                Self::forget();
                self.phase.set(Phase::Restarting(restarting.clone()));
                restarting.follow(self.phase);
                return Ok(());
            }
            let status = client.setup_status().await;
            if let Ok(status) = &status {
                self.status.try_set(status.clone());
            }
            self.plan.try_set(Some(advance.plan));
            status.map(drop).map_err(|error| error.user_message())
        });
    }

    /// Reads the plan again while it is missing, after a failed first read,
    /// or while a nonautomatic step other than account registration is pending
    /// or degraded. Also polls while piqueld retries private routes. A successful
    /// read replaces the shown status and plan where they changed and clears
    /// the error, unless an action or another poll committed since.
    /// An ended setup session shows an error; other failures retry quietly.
    fn poll(self) {
        let waiting = !self.busy.get_untracked()
            && self
                .phase
                .with_untracked(|phase| matches!(phase, Phase::Guide(_)))
            && self.plan.with_untracked(|plan| {
                plan.as_ref().is_none_or(|plan| {
                    plan.next().is_some_and(|step| match step.state {
                        CheckState::Pending | CheckState::Degraded => {
                            !step.automatic && step.id != SetupStepId::Account
                        }
                        CheckState::Blocked => {
                            step.id == SetupStepId::PrivateRoutes
                                && !matches!(step.action, Some(CheckAction::Configure { .. }))
                        }
                        _ => false,
                    })
                })
            });
        if !waiting {
            return;
        }
        let generation = self.generation.get_value();
        let goal = self.goal();
        spawn_local(async move {
            let client = Client::browser();
            let current = move || {
                self.busy.try_get_untracked() == Some(false)
                    && self.generation.try_get_value() == Some(generation)
            };
            let (latest, status) = match (
                client.setup_plan(goal).await,
                client.setup_status().await,
            ) {
                (Ok(latest), Ok(status)) => (latest, status),
                (Err(error), _) | (_, Err(error)) => {
                    if current() && error.unauthorized() {
                        self.error.try_set(
                            "The setup session ended. Run piquelctl setup on the host and open its new link.".to_owned(),
                        );
                    }
                    return;
                }
            };
            if !current() {
                return;
            }
            self.generation.update_value(|generation| *generation += 1);
            if self.error.try_with_untracked(String::is_empty) == Some(false) {
                self.error.try_set(String::new());
            }
            if self.status.try_with_untracked(|shown| shown != &status) == Some(true) {
                self.status.try_set(status);
            }
            if self
                .plan
                .try_with_untracked(|plan| plan.as_ref() != Some(&latest))
                == Some(true)
            {
                self.plan.try_set(Some(latest));
            }
        });
    }
}

/// First-run onboarding opened by a `piquelctl setup` link.
#[component]
pub(super) fn Onboarding(
    /// Initial onboarding status returned when the setup session started.
    initial: SetupStatus,
    /// Whether the page was opened with the setup link, rather than reloaded.
    fresh: bool,
) -> impl IntoView {
    let moved = web_sys::window()
        .and_then(|window| window.location().search().ok())
        .is_some_and(|search| search == MOVED_QUERY);
    let phase = if (fresh && moved) || initial.addresses.public_url_pinned() {
        Wizard::forget();
        Phase::Guide(None)
    } else {
        match Wizard::remembered() {
            Some(phase) => phase,
            None if moved || initial.addresses.public_url_source != SettingSource::Default => {
                Phase::Guide(None)
            }
            None => Phase::Choose,
        }
    };
    let guiding = matches!(phase, Phase::Guide(_));
    let wizard = Wizard {
        status: RwSignal::new(initial),
        plan: RwSignal::new(None),
        busy: RwSignal::new(false),
        generation: StoredValue::new(0),
        error: RwSignal::new(String::new()),
        phase: RwSignal::new(phase),
    };
    if guiding {
        wizard.run(wizard.reload());
    }
    let poll = Refresh::every(PLAN_POLL);
    Effect::new(move |_| {
        poll.track();
        wizard.poll();
    });
    view! {
        <main class="auth-page">
            <section class="card auth-card onboarding-card">
                {brand()}
                {move || match wizard.phase.get() {
                    Phase::Restarting(state) => view! { <RestartingView state={state} /> }.into_any(),
                    Phase::Finished => view! { <NextSteps wizard={wizard} /> }.into_any(),
                    Phase::Choose => view! {
                        {wizard.error_notice()}
                        {wizard.choose_view()}
                    }
                    .into_any(),
                    Phase::Guide(goal) => view! {
                        {wizard.error_notice()}
                        {wizard.guide_view(goal.as_ref())}
                    }
                    .into_any(),
                }}
            </section>
        </main>
    }
}

impl Wizard {
    /// The last action's error, when there is one.
    fn error_notice(self) -> impl IntoView {
        move || {
            let error = self.error.get();
            (!error.is_empty()).then(|| Tone::Bad.notice(error))
        }
    }
}

/// Transition view shown while piqueld restarts at the dashboard's new
/// address.
#[component]
fn RestartingView(
    /// The restart to follow.
    state: Restarting,
) -> impl IntoView {
    let url = state.url;
    let (slow, stranger) = (state.slow, state.stranger);
    let loopback = OriginHost::from(url.as_str()) == OriginHost::Loopback;
    let slow_hint = if loopback {
        " yet. Make sure piqueld is running and any SSH port forward to this address is open."
    } else {
        " yet. Make sure this device is on your tailnet."
    };
    view! {
        <h2>"Restarting…"</h2>
        <p class="hint" role="status">
            "piqueld is restarting at "
            <code>{url.clone()}</code>
            ". This page opens it as soon as piqueld answers there."
        </p>
        <Show when={move || slow.get()}>
            {
                let url = url.clone();
                move || {
                    let (problem, hint) = if stranger.get() {
                        (
                            "A piqueld answers at ",
                            ", but it isn't this one restarted.",
                        )
                    } else {
                        ("Your browser hasn't reached ", slow_hint)
                    };
                    Tone::Warn.notice(view! {
                        <p>
                            {problem}
                            <code>{url.clone()}</code>
                            {hint}
                            " This page keeps your setup link to itself until this piqueld answers there."
                            {(!loopback).then(|| view! {
                                " If it never comes up, run "
                                <code>"sudo piquelctl setup --localhost"</code>
                                " on the host to move the dashboard back."
                            })}
                        </p>
                        {(!stranger.get()).then(|| view! {
                            <p>
                                "If piqueld opens in a new tab but this page keeps waiting, run "
                                <code>"sudo piquelctl setup"</code>
                                " on the host and open the link it prints."
                            </p>
                            <a class="btn btn-sm" href={url.clone()} target="_blank" rel="noopener noreferrer">
                                "Open the address in a new tab"
                            </a>
                        })}
                    })
                }
            }
        </Show>
    }
}

/// Creates the first administrator account and registers its passkey at
/// the dashboard's final address.
#[component]
fn AccountForm(
    /// Shared onboarding state.
    wizard: Wizard,
) -> impl IntoView {
    let username = RwSignal::new(String::new());
    let display_name = RwSignal::new(String::new());
    let passkey_name = RwSignal::new("My passkey".to_owned());
    let create = move |_| {
        let input = RegistrationStart {
            invitation: None,
            user_id: None,
            username: username.get_untracked(),
            display_name: display_name.get_untracked(),
            passkey_name: passkey_name.get_untracked(),
        };
        wizard.run(async move {
            register(input).await.map_err(|error| error.to_string())?;
            Wizard::forget();
            wizard.phase.try_set(Phase::Finished);
            Ok(())
        });
    };
    view! {
        <section class="onboarding-subsection" aria-labelledby="account-heading">
            <h3 id="account-heading">"Create your account"</h3>
            <p class="hint">
                "The first account administers piqueld. Its passkey works at this address only."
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
                {text_field("Passkey name", passkey_name)}
            </div>
            <div class="form-actions">
                <button type="button" class="btn btn-primary" on:click={create}>
                    {Icon::Key.view()}
                    "Create account with a passkey"
                </button>
            </div>
        </section>
    }
}

/// What to do once the first account exists, each with its user guide page:
/// find public routes in Settings, connect an AI agent, deploy a first
/// application, sign `piquelctl` in, or open the dashboard.
#[component]
fn NextSteps(
    /// Shared onboarding state.
    wizard: Wizard,
) -> impl IntoView {
    let login = wizard
        .status
        .with_untracked(|status| format!("piquelctl login --url {}", status.addresses.public_url));
    view! {
        <h2 tabindex="-1">"You're all set"</h2>
        <p class="hint" role="status">
            "Your account is ready and signed in. Here is what you can do next, now or later."
        </p>
        <ul class="onboarding-next">
            <li>
                <span class="onboarding-next-icon" aria-hidden="true">
                    {Icon::Settings.view()}
                </span>
                <div class="stack-sm">
                    <h3>"Serve apps on the internet"</h3>
                    <p class="hint">
                        "Turn public traffic on or off in Settings, under Networking → Ingress for ports 80 and 443. Networking also gives hosted AI agents such as claude.ai a public MCP hostname, and Connections links a Cloudflare Tunnel."
                    </p>
                    <div class="btn-group">
                        <a class="btn btn-sm" href={super::settings::NETWORKING} rel="external">
                            "Open Settings"
                        </a>
                        {guide("networking/routes", "Routes guide")}
                    </div>
                </div>
            </li>
            <li>
                <span class="onboarding-next-icon" aria-hidden="true">
                    {Icon::Agents.view()}
                </span>
                <div class="stack-sm">
                    <h3>"Connect an AI agent"</h3>
                    <p class="hint">
                        "Let Claude, ChatGPT, Codex or another MCP client work with piqueld. You choose what it may do."
                    </p>
                    <div class="btn-group">
                        <a class="btn btn-sm" href="/dashboard/agents/new" rel="external">
                            "Connect an agent"
                        </a>
                        {guide("accounts/agents", "Agent guide")}
                    </div>
                </div>
            </li>
            <li>
                <span class="onboarding-next-icon" aria-hidden="true">
                    {Icon::Rocket.view()}
                </span>
                <div class="stack-sm">
                    <h3>"Deploy your first application"</h3>
                    <p class="hint">
                        "Describe it in a manifest and apply it with piquelctl, or connect GitHub to deploy on every push."
                    </p>
                    <div class="btn-group">
                        <a class="btn btn-sm" href="/dashboard/applications" rel="external">
                            "Open applications"
                        </a>
                        {guide("getting-started/first-app", "First application guide")}
                    </div>
                </div>
            </li>
            <li>
                <span class="onboarding-next-icon" aria-hidden="true">
                    {Icon::Key.view()}
                </span>
                <div class="stack-sm">
                    <h3>"Sign in from your terminal"</h3>
                    <p class="hint">
                        "piquelctl comes with piqueld on this server. On another machine, install it from a "
                        <a
                            href="https://github.com/sourceorigin-dev/piqueld/releases"
                            target="_blank"
                            rel="noopener noreferrer"
                        >
                            "GitHub release"
                        </a>
                        " first. Then run:"
                    </p>
                    <pre class="secret-box">{login.clone()}</pre>
                    <div class="btn-group">
                        {copy_button("Copy command", login)}
                        {guide("accounts/cli-and-tokens", "CLI sign-in guide")}
                        {guide("reference/cli", "CLI reference")}
                    </div>
                </div>
            </li>
        </ul>
        <div class="onboarding-actions">
            <div class="onboarding-actions-end">
                <a class="btn btn-primary" href="/dashboard/" rel="external">
                    "Go to the dashboard"
                </a>
            </div>
        </div>
    }
}
