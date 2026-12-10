//! The Agents panel: every agent the viewer may see, a dialog creating one
//! and connecting it to an MCP client, and each agent's page, where its
//! access changes and its audit trail shows.
use super::access::{GrantEditor, grants as session_grants, short_summary};
use super::auth::{Access, Feedback, account_session, directory, manage, own_account};
use super::format::now_ms;
use super::management::remember_tab;
use super::observability::AuditTrail;
use super::ui::{
    FormModal, Icon, Modal, PageHeader, TabSet, Tone, confirm, copy_button, empty, key_values,
    loading, text_field, when,
};
use crate::application::{Tab, named_tab};
use crate::auth::{AgentStatus, McpSetup, TokenForm};
use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::components::A;
use leptos_router::hooks::{use_navigate, use_params_map, use_query_map};
use piqueld_client::{
    access::{AgentGrants, GrantError, Grants, Preset, Scope},
    audit::AuditFilter,
    auth::{CredentialKind, CredentialView, Directory, Manage},
};

/// Lifetime a new agent's form starts with, in days.
const DEFAULT_DAYS: &str = "30";

/// Tabs of an agent's page.
const AGENT_TABS: [Tab; 2] = [Tab::Access, Tab::Activity];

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
/// account creates agents of its own with **New agent**.
#[component]
pub(super) fn AgentsPage() -> impl IntoView {
    let feedback = Feedback::new();
    let creating = Feedback::new();
    let directory = directory(&[feedback, creating]);
    let account = account_session();
    view! {
        <PageHeader
            title="Agents"
            description="AI agents that manage piqueld over MCP for an account. Each acts within its grants and its owner's access, and expires."
        >
            <Show when={move || account.get()}>
                <NewAgent creating={creating} />
            </Show>
        </PageHeader>
        <ConnectAgent token={creating.secret} />
        <div class="stack">
            {feedback.error_view()}
            <section class="card card-flush" aria-labelledby="agents-heading">
                <header>
                    <div>
                        <h2 id="agents-heading">"Agents"</h2>
                        <p>"Select an agent to change its access, pause it, or see what it did."</p>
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

/// **New agent** and its dialog, creating an agent of the signed-in account
/// limited to that account's access; new agents start read-only, for 30
/// days. The token it returns lands in `creating`'s secret.
#[component]
fn NewAgent(
    /// Reports the outcome of creating the agent.
    creating: Feedback,
) -> impl IntoView {
    let opened = RwSignal::new(false);
    let name = RwSignal::new(String::new());
    let days = RwSignal::new(DEFAULT_DAYS.to_owned());
    let tailnet = RwSignal::new(String::new());
    let grants = RwSignal::new(Grants::default());
    let limit = session_grants();
    let create = move |()| {
        let form = TokenForm {
            name: name.get_untracked(),
            days: days.get_untracked(),
            tailnet: tailnet.get_untracked(),
        };
        match form.agent_command(grants.get_untracked()) {
            Ok(command) => creating.run(async move {
                let shown = manage(command).await?;
                opened.set(false);
                Ok(shown)
            }),
            Err(problem) => creating.error.set(problem),
        }
    };
    view! {
        <button
            type="button"
            class="btn btn-primary btn-sm"
            on:click={move |_| {
                name.set(String::new());
                days.set(DEFAULT_DAYS.into());
                tailnet.set(String::new());
                creating.error.set(String::new());
                opened.set(true);
            }}
        >
            {Icon::Plus.view()}
            "New agent"
        </button>
        <FormModal
            title="New agent"
            opened={opened}
            busy={creating.busy}
            error={creating.error_signal()}
            submit="Create agent"
            on_submit={Callback::new(create)}
            wide=true
        >
            <p class="hint">
                "The agent acts with these grants, limited by your access. Agents never hold admin, secrets:write, apps:exec or installation-wide permissions other than apps:create and system:read."
            </p>
            {move || {
                opened
                    .get()
                    .then(|| {
                        let limit = limit.get_untracked();
                        view! {
                            <GrantEditor
                                initial={Preset::ReadOnly.grants(&Scope::All).intersection(&limit)}
                                value={grants}
                                limit={Some(limit)}
                                agent=true
                            />
                        }
                    })
            }}
            <div class="form-grid">
                {text_field("Agent name", name)} <label class="field">
                    <span>"Expires in days"</span>
                    <input
                        type="number"
                        min="1"
                        prop:value={days}
                        on:input={move |e| days.set(event_target_value(&e))}
                    />
                </label> {text_field("Tailnet user or tag (optional, e.g. tag:ci)", tailnet)}
            </div>
            <p class="hint">
                "The daemon's auth.max_agent_days setting caps the lifetime, 30 days by default."
            </p>
        </FormModal>
    }
}

/// Shows a new agent's `token` once, with the command connecting Claude
/// Code to piqueld's MCP server with it. **Done**, or closing the dialog,
/// clears `token`.
#[component]
fn ConnectAgent(
    /// The new agent's token; `None` closes the dialog.
    token: RwSignal<Option<String>>,
) -> impl IntoView {
    let opened = RwSignal::new(false);
    Effect::new(move |_| opened.set(token.with(Option::is_some)));
    let origin = window().location().origin().unwrap_or_default();
    view! {
        <Modal
            title="Connect your agent"
            opened={opened}
            on_close={Callback::new(move |()| token.set(None))}
            wide=true
        >
            {move || {
                token
                    .get()
                    .map(|secret| {
                        let command = McpSetup {
                            origin: &origin,
                            token: &secret,
                        }
                            .claude_code();
                        view! {
                            <div class="stack connect-agent">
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
                                    <h3>"Claude Code"</h3>
                                    <p class="hint">
                                        "Run this where Claude Code runs, to add piqueld as an MCP server."
                                    </p>
                                    <pre class="secret-box">{command.clone()}</pre>
                                    <div class="btn-group">{copy_button("Copy command", command)}</div>
                                </div>
                                <div class="form-actions">
                                    <button
                                        type="button"
                                        class="btn btn-primary"
                                        on:click={move |_| token.set(None)}
                                    >
                                        "Done"
                                    </button>
                                </div>
                            </div>
                        }
                    })
            }}
        </Modal>
    }
}

/// The breadcrumb of an agent's page, from the list to `agent`.
fn breadcrumb(agent: impl IntoView + 'static) -> AnyView {
    view! {
        <nav class="breadcrumb" aria-label="Breadcrumb">
            <A href="/dashboard/agents">"Agents"</A>
            {Icon::ChevronRight.view()}
            <span>{agent}</span>
        </nav>
    }
    .into_any()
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
                    {breadcrumb("Agent")}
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
                    {breadcrumb("Agent")}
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
                {breadcrumb(agent.name.clone())}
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
    let expires = agent
        .expires_at
        .map_or_else(|| "Never".into_any(), |at| when(at * 1000));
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
                            AgentStatus::Active => "Acting within its grants.",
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
            ])}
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
    let filter = AuditFilter {
        credential_id: Some(id),
        ..AuditFilter::default()
    };
    view! {
        <section class="stack-sm" aria-label="Activity">
            <p class="hint">"Every change the agent made or was refused, and what it read, newest first."</p>
            <AuditTrail filter={Signal::stored(filter)} cursor={cursor} />
        </section>
    }
}
