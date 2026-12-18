//! First-run onboarding: asks where the owner will open piqueld, guides
//! them through the steps piqueld's setup plan says remain to reach that
//! address (restarting there when it moves), creates the first
//! administrator account at it, then suggests what to do next.
mod choose;
mod plan;

use super::auth::{brand, navigate, register};
use super::observability::Refresh;
use super::reachable;
use super::ui::{Icon, Tone, copy_button, guide, text_field};
use super::{BestEffort, ClientErrorExt as _};
use crate::auth::OriginHost;
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use piqueld_client::{
    Client,
    auth::RegistrationStart,
    setup::{SetupAddressRequest, SetupGoal, SetupPlan, SetupStatus, SetupStepId},
    system::{CheckState, SettingSource},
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
    /// Rotated onboarding link on the target origin.
    redirect_url: String,
    /// Set once polling has waited long enough to offer a manual link.
    slow: RwSignal<bool>,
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
        let plan = client
            .setup_plan(self.goal())
            .await
            .map_err(|error| error.to_string())?;
        let status = client
            .setup_status()
            .await
            .map_err(|error| error.to_string())?;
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

    /// Takes the plan's next step, `shown`, through `setup/advance`, then
    /// shows the plan it returns with the status read after it. When the
    /// next step changed since, such as to the address step, which
    /// `move_dashboard` takes, it shows the new plan instead.
    fn advance(self, shown: SetupStepId) {
        let goal = self.goal();
        self.run(async move {
            let client = Client::browser();
            let latest = client
                .setup_plan(goal.clone())
                .await
                .map_err(|error| error.to_string())?;
            if latest.next().map(|step| step.id) != Some(shown) {
                return self.reload().await;
            }
            let advance = client
                .setup_advance(goal)
                .await
                .map_err(|error| error.to_string())?;
            let status = client.setup_status().await;
            if let Ok(status) = &status {
                self.status.try_set(status.clone());
            }
            self.plan.try_set(Some(advance.plan));
            status.map(drop).map_err(|error| error.to_string())
        });
    }

    /// Moves the dashboard to `goal`'s address, keeping the MCP
    /// hostname, then follows piqueld's restart to the rotated setup link
    /// `setup/address` returns. A refused move shows its error beside the
    /// refreshed plan.
    fn move_dashboard(self, goal: &SetupGoal) {
        let (old, mcp_hostname) = self.status.with_untracked(|status| {
            let addresses = &status.addresses;
            (addresses.public_url.clone(), addresses.mcp_hostname.clone())
        });
        let request = SetupAddressRequest {
            address: goal.address(),
            mcp_hostname,
        };
        self.run(async move {
            let result = match Client::browser().setup_set_address(&request).await {
                Ok(result) => result,
                Err(error) => return self.reload().await.and(Err(error.to_string())),
            };
            match result.onboarding_url.filter(|_| result.restart) {
                Some(link) => {
                    Self::forget();
                    let link = match link.split_once('#') {
                        Some((base, fragment)) => format!("{base}{MOVED_QUERY}#{fragment}"),
                        None => format!("{link}{MOVED_QUERY}"),
                    };
                    self.begin_restart(old, result.url, link);
                    Ok(())
                }
                None => self.reload().await,
            }
        });
    }

    /// Enters the restarting state, waits for the old daemon (on both origins)
    /// to stop and the new origin's `/health` to answer `{"status":"ok"}`, then
    /// redirects to `redirect_url`.
    fn begin_restart(self, old_origin: String, url: String, redirect_url: String) {
        let slow = RwSignal::new(false);
        self.phase.set(Phase::Restarting(Restarting {
            url: url.clone(),
            redirect_url: redirect_url.clone(),
            slow,
        }));
        spawn_local(async move {
            TimeoutFuture::new(15_000).await;
            slow.try_set(true);
        });
        spawn_local(async move {
            let old_health = format!("{old_origin}/health");
            let new_health = format!("{url}/health");
            for _ in 0..48 {
                if slow.try_get_untracked().is_none() {
                    return;
                }
                let old_up = reachable(&old_health).await;
                let new_up = if new_health == old_health {
                    old_up
                } else {
                    reachable(&new_health).await
                };
                if !old_up && !new_up {
                    break;
                }
                TimeoutFuture::new(250).await;
            }
            loop {
                if slow.try_get_untracked().is_none() {
                    return;
                }
                if reachable(&new_health).await {
                    navigate(&redirect_url);
                    return;
                }
                TimeoutFuture::new(1000).await;
            }
        });
    }

    /// Reads the plan again while it is missing, after a failed first read,
    /// or while its next step waits for a person or for piqueld. A successful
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
                    plan.next().is_some_and(|step| {
                        step.state == CheckState::Pending
                            && !step.automatic
                            && step.id != SetupStepId::Account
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
    /// Target origin and rotated onboarding link.
    state: Restarting,
) -> impl IntoView {
    let url = state.url;
    let redirect_url = state.redirect_url;
    let slow = state.slow;
    let loopback = OriginHost::from(url.as_str()) == OriginHost::Loopback;
    let slow_hint = if loopback {
        " yet. Make sure piqueld is running and any SSH port forward to this address is open, then open the new address or keep waiting."
    } else {
        " yet. Make sure this device is on your tailnet, then open the new address or keep waiting."
    };
    view! {
        <h2>"Restarting…"</h2>
        <p class="hint" role="status">
            "piqueld is restarting at "
            <code>{url.clone()}</code>
            ". This page will redirect as soon as the new address responds."
        </p>
        <Show when={move || slow.get()}>
            {Tone::Warn.notice(view! {
                <p>
                    "Your browser hasn't reached "
                    <code>{url.clone()}</code>
                    {slow_hint}
                    {(!loopback).then(|| view! {
                        " If it never comes up, run "
                        <code>"sudo piquelctl setup --localhost"</code>
                        " on the host to move the dashboard back."
                    })}
                </p>
                <a class="btn btn-sm btn-primary" href={redirect_url.clone()}>
                    {format!("Open {url}")}
                </a>
            })}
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
