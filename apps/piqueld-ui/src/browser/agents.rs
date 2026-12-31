//! The Agents panel: every agent the viewer may see, a multi-step flow
//! creating or connecting one to an MCP client, and each agent's page, where
//! its access changes and its audit trail shows.
use super::access::{GrantEditor, grants as session_grants, short_summary};
use super::auth::{Access, Feedback, account_session, directory, manage, own_account};
use super::format::now_ms;
use super::management::remember_tab;
use super::observability::{AuditTrail, outcome_filter};
use super::ui::{
    ChoiceCard, Icon, PageHeader, TabSet, Tone, breadcrumb, checkbox, confirm, copy_button,
    days_field, empty, focus, key_values, loaded, loading, text_field, when,
};
use super::{Alive, UserError, dashboard_context};
use crate::application::{Tab, named_tab, slug};
use crate::auth::{AgentClient, AgentStatus, McpSetup, TokenForm};
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::components::A;
use leptos_router::hooks::{use_location, use_navigate, use_params_map, use_query_map};
use piqueld_client::{
    Client,
    access::{AgentGrants, GrantError, Grants, Preset, Scope},
    audit::AuditFilter,
    auth::{CredentialKind, CredentialView, Directory, Manage},
};

/// Lifetime a new agent's form starts with, in days.
const DEFAULT_DAYS: &str = "30";

/// Tabs of an agent's page.
const AGENT_TABS: [Tab; 2] = [Tab::Access, Tab::Activity];

/// Current step of [`NewAgentPage`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WizardStep {
    /// Pick an OAuth client preset, or switch to manual token creation.
    Client,
    /// Connect the chosen OAuth client with its URL, command, or connector link.
    OAuth(AgentClient),
    /// Manual token step 1: choose the agent's scoped grants.
    Access,
    /// Manual token step 2: name, lifetime, and optional tailnet binding.
    Details,
    /// Manual token step 3: show the one-time token and generic MCP config.
    Token,
}

impl WizardStep {
    /// Zero-based index of the current step in its branch.
    const fn index(self) -> usize {
        match self {
            Self::Client | Self::Access => 0,
            Self::OAuth(_) | Self::Details => 1,
            Self::Token => 2,
        }
    }

    /// Labels shown in the step indicator for this step's branch.
    const fn labels(self) -> &'static [&'static str] {
        match self {
            Self::Client | Self::OAuth(_) => &["Client", "Connect"],
            Self::Access | Self::Details | Self::Token => &["Access", "Details", "Token"],
        }
    }

    /// Target step when clicking completed step `index`, or `None` when locked.
    const fn jump(self, index: usize) -> Option<Self> {
        match (self, index) {
            (Self::OAuth(_), 0) => Some(Self::Client),
            (Self::Details, 0) => Some(Self::Access),
            _ => None,
        }
    }
}

impl AgentStatus {
    /// The status as a badge.
    fn badge(self) -> AnyView {
        match self {
            Self::Active => Tone::Ok,
            Self::Paused => Tone::Warn,
            Self::Expired => Tone::Bad,
        }
        .badge(self.label())
    }

    /// `agent`'s status now.
    fn now(agent: &CredentialView) -> Self {
        Self::at(agent, now_ms() / 1000)
    }
}

/// What the directory says about agents.
trait AgentDirectory {
    /// Every agent listed, oldest first.
    fn agents(&self) -> impl Iterator<Item = &CredentialView>;
    /// The username of account `id`, or the ID when it isn't listed.
    fn username(&self, id: &str) -> String;
}

impl AgentDirectory for Directory {
    fn agents(&self) -> impl Iterator<Item = &CredentialView> {
        self.credentials
            .iter()
            .filter(|credential| credential.kind == CredentialKind::Agent)
    }

    fn username(&self, id: &str) -> String {
        self.users
            .iter()
            .find(|account| account.user.id == id)
            .map_or_else(|| id.to_owned(), |account| account.user.username.clone())
    }
}

/// Agents page, `/agents`: every agent the viewer may see, their own or,
/// with `accounts:manage`, every account's, each opening its own page. An
/// account connects new agents via **New agent**.
#[component]
pub(super) fn AgentsPage() -> impl IntoView {
    let feedback = Feedback::new();
    let directory = directory(&[feedback]);
    let account = account_session();
    view! {
        <PageHeader
            title="Agents"
            description="Manage MCP connections, permissions and activity."
        >
            {super::ui::guide("accounts/agents", "Agent guide")}
            <Show when={move || account.get()}>
                <A href="/dashboard/agents/new" attr:class="btn btn-primary btn-sm">
                    {Icon::Plus.view()}
                    "New agent"
                </A>
            </Show>
        </PageHeader>
        <div class="stack">
            {feedback.error_view()}
            <section class="card card-flush" aria-labelledby="agents-heading">
                <header>
                    <div>
                        <h2 id="agents-heading">"Connections"</h2>
                    </div>
                </header>
                {move || match directory.get() {
                    None => {
                        feedback
                            .error
                            .with(String::is_empty)
                            .then(|| loading("Loading agents…"))
                            .into_any()
                    }
                    Some(data) if data.agents().next().is_none() => {
                        empty(
                            if account.get() {
                                "No agents yet. Select New agent to give an AI agent access."
                            } else {
                                "No agents yet."
                            },
                        )
                    }
                    Some(data) => {
                        view! {
                            <ul class="list" aria-label="Agents">
                                {data
                                    .agents()
                                    .map(|agent| agent_row(agent.clone(), data.username(&agent.user_id)))
                                    .collect_view()}
                            </ul>
                        }
                            .into_any()
                    }
                }}
            </section>
        </div>
    }
}

/// One agent in the list: its name and access in a few words, its owner,
/// status, and last use; the whole row opens its page.
fn agent_row(agent: CredentialView, owner: String) -> AnyView {
    let status = AgentStatus::now(&agent);
    let access = agent
        .grants
        .as_ref()
        .map_or_else(|| "no access".to_owned(), short_summary);
    let owner = if own_account(&agent.user_id) {
        "You".to_owned()
    } else {
        owner
    };
    view! {
        <li class="list-row list-row-link agent-row" data-status={status.label()}>
            <span class="title">
                <A href={format!("/dashboard/agents/{}", agent.id)}>{agent.name}</A>
                <small>{access}</small>
            </span>
            <span class="tag" title="Owner">
                {owner}
            </span>
            {status.badge()}
            <span class="meta">"Used " {when(agent.last_used_at * 1000)}</span>
            <span class="chevron" aria-hidden="true">
                {Icon::ChevronRight.view()}
            </span>
        </li>
    }
    .into_any()
}

/// Focuses the active wizard step's heading whenever `step` changes after the
/// initial mount.
fn focus_on_step_change(step: RwSignal<WizardStep>, card: NodeRef<leptos::html::Section>) {
    let alive = Alive::new();
    Effect::new(move |previous: Option<WizardStep>| {
        let current = step.get();
        if previous.is_some_and(|prev| prev != current) {
            alive.animation_frame(move || {
                if let Some(section) = card.get_untracked()
                    && let Ok(Some(heading)) = section.query_selector(".wizard-head h2")
                {
                    focus(&heading);
                }
            });
        }
        current
    });
}

/// Multi-step agent setup page, `/agents/new`: OAuth-first 2-step flow
/// (`Client` -> `Connect`), with a secondary 3-step manual token flow
/// (`Access` -> `Details` -> `Token`) for headless or non-OAuth clients.
#[component]
pub(super) fn NewAgentPage() -> impl IntoView {
    let account = account_session();
    let limit = session_grants();
    let initial_grants = Preset::ReadOnly
        .grants(&Scope::All)
        .intersection(&limit.get_untracked());
    let location = use_location();
    let navigate = use_navigate();
    let setup_path = location.pathname.get_untracked();
    let resume = location
        .query
        .with_untracked(|query| query.get("public"))
        .and_then(|name| {
            AgentClient::WEB
                .into_iter()
                .chain(AgentClient::OTHER)
                .find(|client| slug(client.label()) == name)
        });
    let step = RwSignal::new(resume.map_or(WizardStep::Client, WizardStep::OAuth));
    let dashboard = RwSignal::new(false);
    Effect::new(move |_| {
        let public = match step.get() {
            WizardStep::OAuth(client) if !dashboard.get() => Some(slug(client.label())),
            _ => None,
        };
        let path = location.pathname.get_untracked();
        let mut query = location.query.get_untracked();
        if path != setup_path || query.get("public") == public {
            return;
        }
        if let Some(client) = public {
            query.replace("public", client);
        } else {
            query.remove("public");
        }
        let search = query.to_query_string();
        let hash = location.hash.get_untracked();
        navigate(
            &format!("{path}{search}{hash}"),
            NavigateOptions {
                replace: true,
                scroll: false,
                ..NavigateOptions::default()
            },
        );
    });
    let grants = RwSignal::new(initial_grants);
    let name = RwSignal::new(String::new());
    let days = RwSignal::new(DEFAULT_DAYS.to_owned());
    let tailnet = RwSignal::new(String::new());
    let creating = Feedback::new();
    let card = NodeRef::<leptos::html::Section>::new();
    focus_on_step_change(step, card);
    let select_client = Callback::new(move |client: AgentClient| {
        creating.error.set(String::new());
        dashboard.set(!client.needs_public_url());
        step.set(WizardStep::OAuth(client));
    });
    let start_manual = Callback::new(move |()| {
        name.set(String::new());
        days.set(DEFAULT_DAYS.to_owned());
        tailnet.set(String::new());
        creating.error.set(String::new());
        step.set(WizardStep::Access);
    });
    let to_client = Callback::new(move |()| step.set(WizardStep::Client));
    let to_access = Callback::new(move |()| step.set(WizardStep::Access));
    let to_details = Callback::new(move |()| {
        creating.error.set(String::new());
        step.set(WizardStep::Details);
    });
    view! {
        {breadcrumb("/dashboard/agents", "Agents", "New agent")}
        <PageHeader
            title="New agent"
            description="Connect an AI client to piqueld over MCP with scoped access."
        />
        {move || {
            if !account.get() {
                return Tone::Warn
                    .notice(
                        "The host operator cannot create agents: each agent belongs to an account. Sign in with an account instead.",
                    );
            }
            view! {
                <div class="wizard-shell stack">
                    <WizardSteps step={step} disabled={creating.busy} />
                    <section class="card wizard-card" node_ref={card}>
                        {move || match step.get() {
                            WizardStep::Client => {
                                view! { <ChooseClient on_select={select_client} on_manual={start_manual} /> }
                                    .into_any()
                            }
                            WizardStep::OAuth(client) => {
                                view! { <OAuthSetupStep client={client} dashboard={dashboard} on_back={to_client} /> }.into_any()
                            }
                            WizardStep::Access => {
                                view! {
                                    <AccessStep
                                        initial={grants.get_untracked()}
                                        limit={limit.get_untracked()}
                                        grants={grants}
                                        on_back={to_client}
                                        on_continue={to_details}
                                    />
                                }
                                    .into_any()
                            }
                            WizardStep::Details => {
                                view! {
                                    <DetailsStep
                                        step={step}
                                        grants={grants}
                                        name={name}
                                        days={days}
                                        tailnet={tailnet}
                                        creating={creating}
                                        on_back={to_access}
                                    />
                                }
                                    .into_any()
                            }
                            WizardStep::Token => {
                                view! { <TokenStep token={creating.secret} /> }.into_any()
                            }
                        }}
                    </section>
                </div>
            }
                .into_any()
        }}
    }
}

/// Ordered progress indicator for [`NewAgentPage`]; completed steps can be
/// clicked to jump back before a token is issued.
#[component]
fn WizardSteps(
    /// Current step signal, updated when jumping back to a completed step.
    step: RwSignal<WizardStep>,
    /// Disables jumping between steps while a request is in flight.
    disabled: RwSignal<bool>,
) -> impl IntoView {
    view! {
        <nav aria-label="Setup steps">
            <ol class="wizard-steps">
                {move || {
                    let current = step.get();
                    let active = current.index();
                    current
                        .labels()
                        .iter()
                        .enumerate()
                        .map(|(index, label)| {
                            let state = match index.cmp(&active) {
                                std::cmp::Ordering::Less => "done",
                                std::cmp::Ordering::Equal => "current",
                                std::cmp::Ordering::Greater => "upcoming",
                            };
                            let target = current.jump(index);
                            let number = index + 1;
                            view! {
                                <li
                                    class="wizard-step"
                                    data-state={state}
                                    aria-current={(index == active).then_some("step")}
                                >
                                    {match target {
                                        Some(destination) => {
                                            view! {
                                                <button
                                                    type="button"
                                                    class="wizard-step-btn"
                                                    disabled={move || disabled.get()}
                                                    on:click={move |_| step.set(destination)}
                                                >
                                                    <span class="wizard-step-num">{number}</span>
                                                    <span>{*label}</span>
                                                </button>
                                            }
                                                .into_any()
                                        }
                                        None => {
                                            view! {
                                                <span class="wizard-step-label">
                                                    <span class="wizard-step-num">{number}</span>
                                                    <span>{*label}</span>
                                                </span>
                                            }
                                                .into_any()
                                        }
                                    }}
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ol>
        </nav>
    }
}

/// Step 1: pick where to connect over OAuth, with a secondary option to create
/// a static token manually.
#[component]
fn ChooseClient(
    /// Called when the user selects an OAuth client preset.
    on_select: Callback<AgentClient>,
    /// Called when the user switches to manual token creation.
    on_manual: Callback<()>,
) -> impl IntoView {
    let option = move |client: AgentClient, wide: bool| {
        view! {
            <button
                type="button"
                class="client-option"
                class:client-option-wide={wide}
                on:click={move |_| on_select.run(client)}
            >
                <span class="client-option-body">
                    <strong>{client.label()}</strong>
                    <span class="muted">{client.summary()}</span>
                </span>
                <span class="chevron" aria-hidden="true">
                    {Icon::ChevronRight.view()}
                </span>
            </button>
        }
    };
    view! {
        <div class="stack">
            <header class="wizard-head">
                <h2 tabindex="-1">"Where do you want to connect?"</h2>
                <p class="hint">
                    "Pick your client to start OAuth sign-in. You'll choose the agent's access on piqueld's consent page."
                </p>
            </header>
            <div class="client-group">
                <h3>"Web apps"</h3>
                <div class="client-grid">
                    {AgentClient::WEB
                        .into_iter()
                        .map(|client| option(client, false))
                        .collect_view()}
                </div>
            </div>
            <div class="client-group">
                <h3>"CLI and other clients"</h3>
                <div class="client-grid">
                    {AgentClient::OTHER
                        .into_iter()
                        .map(|client| option(client, client == AgentClient::SomewhereElse))
                        .collect_view()}
                </div>
            </div>
            <div class="wizard-fallback">
                <div>
                    <strong>"Need a static token instead?"</strong>
                    <p class="hint">
                        "For CI and clients without OAuth. Manual tokens work only at the dashboard address."
                    </p>
                </div>
                <button
                    type="button"
                    class="btn btn-sm"
                    on:click={move |_| on_manual.run(())}
                >
                    "Create a token manually"
                </button>
            </div>
        </div>
    }
}

/// Step 2 (OAuth flow): show the copyable URL or CLI command, short setup
/// steps, and optional link to a web app's connector settings.
#[component]
fn OAuthSetupStep(
    /// Chosen OAuth client preset.
    client: AgentClient,
    /// Use the dashboard address instead of the dedicated public endpoint.
    dashboard: RwSignal<bool>,
    /// Returns to Step 1.
    on_back: Callback<()>,
) -> impl IntoView {
    let origin = window().location().origin().unwrap_or_default();
    let signals = dashboard_context().signals;
    let system = signals.system;
    let ready = Memo::new(move |_| system.with(Option::is_some));
    let local = format!("{origin}/api/v1/mcp");
    let info = client.connect(&local);
    let endpoint = Memo::new(move |_| {
        if dashboard.get() {
            Some(local.clone())
        } else {
            system.with(|status| status.as_ref().and_then(|status| status.mcp_url.clone()))
        }
    });
    let manage = super::access::can(piqueld_client::access::Permission::Global(
        piqueld_client::access::GlobalPermission::SettingsManage,
    ));
    view! {
        <div class="stack">
            <header class="wizard-head">
                <h2 tabindex="-1">{info.heading}</h2>
                {if client == AgentClient::ChatGpt {
                    view! {
                        <p class="hint">"Your ChatGPT workspace must allow custom MCP servers."</p>
                        {super::ui::guide("accounts/chatgpt", "ChatGPT setup and troubleshooting")}
                    }.into_any()
                } else {
                    view! { <p class="hint">"Choose access when piqueld asks you to approve the connection."</p> }.into_any()
                }}
            </header>
            {if client.needs_public_url() {
                view! {
                    <div class="stack-sm">
                        <h3>"Public MCP connection"</h3>
                        <p class="hint">
                            {client.label()}" connects over the internet. The dedicated hostname serves only MCP and OAuth. Your dashboard can stay private."
                        </p>
                        <p class="hint">
                            "Keep your browser connected to the dashboard to choose what the agent can do and approve access."
                        </p>
                        {origin.starts_with("https://").then(|| view! {
                            <details>
                                <summary>{move || if dashboard.get() {
                                    "Advanced · Using the dashboard address"
                                } else {
                                    "Advanced connection settings"
                                }}</summary>
                                <p class="hint">"Only use this address if the dashboard is already reachable over public HTTPS."</p>
                                {checkbox("Use the dashboard address", dashboard)}
                            </details>
                        })}
                    </div>
                }.into_any()
            } else {
                view! {
                    <div class="address-choices agent-network" role="radiogroup" aria-label="MCP connection">
                        {[(true, "Private network", "Use the dashboard URL from your tailnet or local network."),
                          (false, "Public URL", "Use the public MCP hostname with OAuth.")].into_iter().map(|(value, label, note)| view! {
                            <ChoiceCard
                                name="agent-network"
                                title={label}
                                checked={Signal::derive(move || dashboard.get() == value)}
                                choose={move || dashboard.set(value)}
                            >
                                {note}
                            </ChoiceCard>
                        }).collect_view()}
                    </div>
                }.into_any()
            }}
            {move || match endpoint.get() {
                Some(endpoint) => {
                    let info = client.connect(&endpoint);
                    view! {
                        <div class="stack-sm">
                            <h3>{info.box_label}</h3>
                            <pre class="secret-box">{info.snippet.clone()}</pre>
                            <div class="btn-group">{copy_button(info.copy_label, info.snippet)}</div>
                        </div>
                        <ol class="wizard-guide">
                            {info.steps.iter().map(|instruction| view! { <li>{*instruction}</li> }).collect_view()}
                        </ol>
                        {(client == AgentClient::ChatGpt).then(|| {
                            let prompt = "Call get_effective_grants and tell me who I’m signed in as and what I can do. Use list_applications to show the applications I can see. Don’t change anything.";
                            view! {
                                <div class="stack-sm">
                                    <h3>"Check the connection"</h3>
                                    <p class="hint">"After installation, select the plugin in a new chat and send this prompt."</p>
                                    <p>{prompt}</p>
                                    <div class="btn-group">{copy_button("Copy verification prompt", prompt.to_owned())}</div>
                                    <p class="hint">
                                        "Open the agent’s Activity tab and look for a new Allowed entry for "
                                        <code>"get_effective_grants"</code>". That confirms a tool call even if no applications are visible."
                                    </p>
                                </div>
                            }
                        })}
                    }.into_any()
                }
                None if !ready.get() => match signals.refresh_error.get() {
                    Some(message) => Tone::Bad.notice(message),
                    None => loading("Checking the public MCP address…"),
                },
                None => view! {
                    <div class="stack-sm">
                        <Show when={move || manage.get()} fallback={move || view! {
                            {Tone::Info.notice("Ask an administrator to set the public MCP hostname under Settings, Networking, Addresses.")}
                            {super::ui::guide("networking/mcp", "Public MCP setup")}
                        }}>
                            <super::addresses::Addresses mcp_only=true />
                        </Show>
                    </div>
                }.into_any(),
            }}
            <div class="wizard-actions">
                <button type="button" class="btn" on:click={move |_| on_back.run(())}>
                    {Icon::ArrowLeft.view()}
                    "Back"
                </button>
                <div class="btn-group">
                    <A href="/dashboard/agents" attr:class="btn">"View agents"</A>
                    {move || info.external.filter(|_| endpoint.with(Option::is_some)).map(|action| {
                        view! {
                            <a
                                class="btn btn-primary"
                                href={action.url}
                                target="_blank"
                                rel="noopener noreferrer"
                            >
                                {action.label}
                                {Icon::ExternalLink.view()}
                            </a>
                        }
                    })}
                </div>
            </div>
        </div>
    }
}

/// Manual token step 1: choose the agent's scoped permissions.
#[component]
fn AccessStep(
    /// Starting grants (defaults to read-only, or preserves previous edits).
    initial: Grants,
    /// Upper bound from the signed-in account's own grants.
    limit: Grants,
    /// Updated as the user edits grants.
    grants: RwSignal<Grants>,
    /// Returns to the client picker.
    on_back: Callback<()>,
    /// Proceeds to the agent details step.
    on_continue: Callback<()>,
) -> impl IntoView {
    view! {
        <div class="stack">
            <header class="wizard-head">
                <h2 tabindex="-1">"Choose access"</h2>
                <p class="hint">
                    "Pick what this token may read or change. Agents never hold admin, secrets:write, apps:exec, or installation-wide permissions other than apps:create and system:read."
                </p>
            </header>
            <GrantEditor initial={initial} value={grants} limit={Some(limit)} agent=true />
            <div class="wizard-actions">
                <button type="button" class="btn" on:click={move |_| on_back.run(())}>
                    {Icon::ArrowLeft.view()}
                    "Back"
                </button>
                <button
                    type="button"
                    class="btn btn-primary"
                    on:click={move |_| on_continue.run(())}
                >
                    "Continue"
                </button>
            </div>
        </div>
    }
}

/// Manual token step 2: name the agent, set its expiry and optional tailnet
/// binding, and create the credential.
#[component]
fn DetailsStep(
    /// Wizard step signal, moved to [`WizardStep::Token`] once creation succeeds.
    step: RwSignal<WizardStep>,
    /// Grants selected in Step 1.
    grants: RwSignal<Grants>,
    /// Agent name input.
    name: RwSignal<String>,
    /// Lifetime in days input.
    days: RwSignal<String>,
    /// Optional tailnet user or tag input.
    tailnet: RwSignal<String>,
    /// Tracks submission busy state, errors, and the created token.
    creating: Feedback,
    /// Returns to the access step.
    on_back: Callback<()>,
) -> impl IntoView {
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        let form = TokenForm {
            name: name.get_untracked(),
            days: days.get_untracked(),
            tailnet: tailnet.get_untracked(),
        };
        match form.agent_command(grants.get_untracked()) {
            Ok(command) => creating.run(async move {
                let shown = manage(command).await?;
                step.try_set(WizardStep::Token);
                Ok(shown)
            }),
            Err(problem) => creating.error.set(problem),
        }
    };
    view! {
        <form class="stack" on:submit={submit}>
            <header class="wizard-head">
                <h2 tabindex="-1">"Agent details"</h2>
                <p class="hint">
                    "Name the agent and choose how long its token stays valid."
                </p>
            </header>
            <div class="wizard-summary">
                <div>
                    <span class="muted">"Access"</span>
                    <span>{move || short_summary(&grants.get())}</span>
                </div>
                <button
                    type="button"
                    class="btn btn-ghost btn-sm"
                    disabled={move || creating.busy.get()}
                    on:click={move |_| on_back.run(())}
                >
                    "Edit access"
                </button>
            </div>
            {creating.error_view()}
            <fieldset class="stack-sm" disabled={move || creating.busy.get()}>
                <div class="form-grid">
                    {text_field("Agent name", name)}
                    {days_field("Expires in days", days, None)}
                    {text_field("Tailnet user or tag (optional, e.g. tag:ci)", tailnet)}
                </div>
                <p class="hint">
                    "The daemon's auth.max_agent_days setting caps the lifetime, 30 days by default."
                </p>
            </fieldset>
            <div class="wizard-actions">
                <button
                    type="button"
                    class="btn"
                    disabled={move || creating.busy.get()}
                    on:click={move |_| on_back.run(())}
                >
                    {Icon::ArrowLeft.view()}
                    "Back"
                </button>
                <button
                    type="submit"
                    class="btn btn-primary"
                    disabled={move || creating.busy.get()}
                >
                    "Create agent"
                </button>
            </div>
        </form>
    }
}

/// Manual token step 3: show the one-time token with the MCP endpoint URL and
/// standard Streamable HTTP JSON configuration.
#[component]
fn TokenStep(
    /// Created token; cleared when leaving the page.
    token: RwSignal<Option<String>>,
) -> impl IntoView {
    let origin = window().location().origin().unwrap_or_default();
    let navigate = use_navigate();
    let finish = move |_| {
        token.set(None);
        navigate("/dashboard/agents", NavigateOptions::default());
    };
    view! {
        {move || {
            token
                .get()
                .map(|secret| {
                    let setup = McpSetup {
                        origin: &origin,
                        token: &secret,
                    };
                    let endpoint = setup.endpoint();
                    let json = setup.generic_json();
                    view! {
                        <div class="stack connect-agent">
                            <header class="wizard-head">
                                <h2 tabindex="-1">"Agent token created"</h2>
                                <p class="hint">
                                    "Send this token in an Authorization Bearer header to the MCP endpoint below."
                                </p>
                            </header>
                            {Tone::Warn
                                .notice(
                                    "Copy the token now. It is shown only once: lose it and you need a new agent.",
                                )}
                            <div class="stack-sm">
                                <h3>"Token"</h3>
                                <pre class="secret-box">{secret.clone()}</pre>
                                <div class="btn-group">{copy_button("Copy token", secret)}</div>
                            </div>
                            <div class="stack-sm">
                                <h3>"MCP endpoint URL"</h3>
                                <pre class="secret-box">{endpoint.clone()}</pre>
                                <div class="btn-group">{copy_button("Copy URL", endpoint)}</div>
                            </div>
                            <details>
                                <summary>"MCP client configuration"</summary>
                                <pre class="secret-box">{json.clone()}</pre>
                                <div class="btn-group">{copy_button("Copy JSON", json)}</div>
                            </details>
                            <div class="wizard-actions wizard-actions-end">
                                <button
                                    type="button"
                                    class="btn btn-primary"
                                    on:click={finish.clone()}
                                >
                                    "Done"
                                </button>
                            </div>
                        </div>
                    }
                })
        }}
    }
}

/// One agent's page, `/agents/:id`: its details and grants on the
/// **Access** tab, with **Pause**, **Resume** and **Revoke** above, and its
/// audit trail on the **Activity** tab.
#[component]
pub(super) fn AgentPage() -> impl IntoView {
    let params = use_params_map();
    let id = Memo::new(move |_| params.with(|params| params.get("id").unwrap_or_default()));
    let feedback = Feedback::new();
    let directory = directory(&[feedback]);
    let agent = Memo::new(move |_| {
        directory.with(|data| {
            data.as_ref()
                .map(|data| id.with(|id| data.agents().find(|agent| &agent.id == id).cloned()))
        })
    });
    let shown = Memo::new(move |_| {
        agent.with(|agent| {
            agent
                .as_ref()
                .map(|agent| agent.as_ref().map(|agent| agent.id.clone()))
        })
    });
    let requested = use_query_map().with_untracked(|query| query.get("tab"));
    let tabs = TabSet::new(
        "Agent sections",
        RwSignal::new(named_tab(&AGENT_TABS, requested.as_deref())),
    );
    remember_tab(tabs.selected);
    view! {
        {move || match shown.get() {
            None => {
                view! {
                    {breadcrumb("/dashboard/agents", "Agents", "Agent")}
                    {feedback.error_view()}
                    {move || {
                        feedback
                            .error
                            .with(String::is_empty)
                            .then(|| loading("Loading the agent…"))
                    }}
                }
                    .into_any()
            }
            Some(None) => {
                view! {
                    {breadcrumb("/dashboard/agents", "Agents", "Agent")}
                    <div class="stack-sm">
                        {Tone::Bad.notice("This agent no longer exists, or you may not see it.")}
                        <div class="btn-group">
                            <A attr:class="btn" href="/dashboard/agents">
                                {Icon::ArrowLeft.view()}
                                "Back to agents"
                            </A>
                        </div>
                    </div>
                }
                    .into_any()
            }
            Some(Some(id)) => {
                let agent = Signal::derive(move || agent.get().flatten());
                view! {
                    <AgentHead agent={agent} feedback={feedback} />
                    <div class="stack-sm mb-md">{feedback.view()}</div>
                    {tabs.bar(&AGENT_TABS, None)}
                    {tabs
                        .panel(
                            Tab::Access,
                            view! { <AgentAccess agent={agent} directory={directory} feedback={feedback} /> },
                        )}
                    {tabs
                        .panel(
                            Tab::Activity,
                            move || {
                                (tabs.selected.get() == Tab::Activity)
                                    .then(|| view! { <AgentActivity id={id.clone()} /> })
                            },
                        )}
                }
                    .into_any()
            }
        }}
    }
}

/// An agent's breadcrumb and title with its status, and **Pause** or
/// **Resume** and **Revoke**. Revoking returns to the list.
#[component]
fn AgentHead(
    /// The agent shown; `None` once the directory no longer lists it.
    agent: Signal<Option<CredentialView>>,
    /// Reports the outcome of each action.
    feedback: Feedback,
) -> impl IntoView {
    let navigate = use_navigate();
    move || {
        let navigate = navigate.clone();
        agent.get().map(|agent| {
            let status = AgentStatus::now(&agent);
            let id = agent.id.clone();
            let toggle = match status {
                AgentStatus::Active => Some(("Pause", Manage::PauseAgent { id: id.clone() })),
                AgentStatus::Paused => Some(("Resume", Manage::ResumeAgent { id: id.clone() })),
                AgentStatus::Expired => None,
            };
            let name = agent.name.clone();
            let revoke = move |_| {
                let (id, navigate) = (id.clone(), navigate.clone());
                confirm(
                    "Revoke agent",
                    format!("{name} stops working at once, and its token can never be used again."),
                    move || {
                        feedback.run(async move {
                            let shown =
                                manage(Manage::RevokeCredential { id, cascade: false }).await?;
                            navigate("/dashboard/agents", NavigateOptions::default());
                            Ok(shown)
                        });
                    },
                );
            };
            view! {
                {breadcrumb("/dashboard/agents", "Agents", agent.name.clone())}
                <header class="detail-head">
                    <div class="detail-title">
                        <h1>{agent.name.clone()}</h1>
                        {status.badge()}
                    </div>
                    <div class="page-actions">
                        {toggle
                            .map(|(label, command)| {
                                view! {
                                    <button
                                        type="button"
                                        class="btn"
                                        disabled={move || feedback.busy.get()}
                                        on:click={move |_| feedback.manage(command.clone())}
                                    >
                                        {label}
                                    </button>
                                }
                            })}
                        <button
                            type="button"
                            class="btn btn-danger"
                            disabled={move || feedback.busy.get()}
                            on:click={revoke}
                        >
                            "Revoke"
                        </button>
                    </div>
                </header>
            }
        })
    }
}

/// The **Access** tab: who owns the agent, when it expires and was last
/// used, and its grants, edited within its owner's access.
#[component]
fn AgentAccess(
    /// The agent shown.
    agent: Signal<Option<CredentialView>>,
    /// The account directory, which holds the agent's owner.
    directory: RwSignal<Option<Directory>>,
    /// Reports the outcome of saving its grants.
    feedback: Feedback,
) -> impl IntoView {
    let owner = Memo::new(move |_| {
        let agent = agent.get()?;
        directory.with(|data| {
            data.as_ref()?
                .users
                .iter()
                .find(|account| account.user.id == agent.user_id)
                .cloned()
        })
    });
    let grants = Memo::new(move |_| agent.with(|agent| agent.as_ref().map(|a| a.grants.clone())));
    let id = Memo::new(move |_| agent.with(|agent| agent.as_ref().map(|a| a.id.clone())));
    view! {
        <fieldset class="stack" disabled={move || feedback.busy.get()}>
            {move || agent.get().map(|agent| agent_details(&agent, owner.get().map(|o| o.user.username)))}
            {move || {
                let (grants, id) = (grants.get()?, id.get()?);
                let limit = owner.get_untracked().map(|owner| owner.grants);
                Some(view! {
                    <Access
                        description="What the agent may do, within its owner's access."
                        grants={grants.unwrap_or_default()}
                        editable=true
                        limit={limit}
                        agent=true
                        save={Callback::new(move |grants| {
                            Ok(Manage::SetAgentGrants {
                                id: id.clone(),
                                grants: AgentGrants::try_from(grants)
                                    .map_err(|error: GrantError| error.to_string())?,
                            })
                        })}
                        feedback={feedback}
                    />
                })
            }}
        </fieldset>
    }
}

/// The **Details** card of an agent owned by `owner`.
fn agent_details(agent: &CredentialView, owner: Option<String>) -> AnyView {
    let status = AgentStatus::now(agent);
    let owner = if own_account(&agent.user_id) {
        "You".to_owned()
    } else {
        owner.unwrap_or_else(|| agent.user_id.clone())
    };
    let client = agent
        .mcp_client_label()
        .map(|label| ("Last MCP client", label.into_any()));
    let expires = agent
        .expires_at
        .map_or_else(|| "Never".into_any(), |at| when(at * 1000));
    let refresh = agent
        .last_refreshed_at
        .map(|at| ("Last OAuth refresh", when(at * 1000)));
    let tailnet = agent.tailnet.as_ref().map_or_else(
        || "Anywhere".to_owned(),
        |binding| format!("Only from tailnet {binding}"),
    );
    view! {
        <section class="card" aria-labelledby="agent-details-heading">
            <header>
                <div>
                    <h3 id="agent-details-heading">"Details"</h3>
                    <p>
                        {match status {
                            AgentStatus::Active => "This agent can act within its grants.",
                            AgentStatus::Paused => {
                                "Paused: every request it makes is refused until you resume it."
                            }
                            AgentStatus::Expired => {
                                "Expired: it can no longer act. Create a new agent to replace it."
                            }
                        }}
                    </p>
                </div>
            </header>
            {key_values([
                ("Owner", owner.into_any()),
                ("Expires", expires),
                ("Last used", when(agent.last_used_at * 1000)),
                ("Connects from", tailnet.into_any()),
            ].into_iter().chain(client).chain(refresh))}
        </section>
    }
    .into_any()
}

/// The **Activity** tab: agent `id`'s audit trail, read when it mounts.
#[component]
fn AgentActivity(
    /// The agent's credential ID.
    id: String,
) -> impl IntoView {
    let cursor = RwSignal::new(None::<String>);
    let outcome = RwSignal::new(None);
    let agent = id.clone();
    let summary = LocalResource::new(move || {
        let agent = agent.clone();
        async move {
            Client::browser()
                .agent_activity_summary(&agent)
                .await
                .user_error()
        }
    });
    let filter = Signal::derive(move || AuditFilter {
        credential_id: Some(id.clone()),
        outcome: outcome.get(),
        ..AuditFilter::default()
    });
    view! {
        <section class="stack-sm" aria-label="Activity">
            {loaded(summary, "Loading recent activity…", |history| {
                key_values([("Last success", history.last_success), ("Last failure", history.last_failure)]
                    .map(|(label, request)| (label, request.map_or_else(
                        || "None visible".into_any(),
                        |request| view! { {when(request.created_at_ms)}" · "{request.to_string()} }.into_any(),
                    ))))
            })}
            <div class="toolbar">
                {outcome_filter(outcome, cursor)}
                <p class="hint">"Changes, refused requests, MCP grant checks and sensitive reads, newest first."</p>
            </div>
            <AuditTrail filter={filter} cursor={cursor} />
        </section>
    }
}
