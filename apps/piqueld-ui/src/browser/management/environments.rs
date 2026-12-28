//! Environment lifecycle controls and where an environment deploys from (the
//! branch it follows, or the environment it is promoted from) and whether
//! pushes to its branch deploy it; configuration continues to belong to the
//! application or its repository. The manifest decides whether environments
//! it declares exist, and their source and sync when their block sets them,
//! so those controls are then read-only.
use super::super::access::can;
use super::super::ui::{
    Icon, Modal, Tone, empty, operation_badge, telemetry_badge, text_field, text_input, when,
};
use super::super::{confirm, confirm_if, dashboard_context};
use super::deployments::EnvironmentAction;
use super::{Draft, EditorContext, editor};
use crate::environments::{BranchDraft, EnvironmentEdit, NAME_FORM, SOURCE_FORM, SourceDraft};
use futures_util::future::Either;
use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::components::A;
use leptos_router::hooks::use_navigate;
use piqueld_client::sync::short_commit;
use piqueld_client::{
    ApplicationManifest, Client, EnvironmentChange, EnvironmentName, EnvironmentView, PortBinding,
    PortState, RepositoryManifest, Rollback, Visibility,
    access::{AppPermission, GlobalPermission, Permission},
    edit::ApplicationEdit,
    sync::{SyncState, SyncedHead},
};
use std::collections::BTreeSet;
use std::num::NonZeroU16;

impl EditorContext {
    /// Sends `change` (see `mutate`, or `mutate_once` unless it is
    /// replayable) and updates only environment metadata, preserving
    /// application form drafts.
    fn change_environment(
        self,
        change: EnvironmentEdit,
        done: impl FnOnce(Option<EnvironmentView>) + 'static,
    ) {
        if self.change_blocked(change.form()) {
            return;
        }
        let (application, generation) = self
            .saved
            .with_untracked(|saved| (saved.application.id().to_string(), saved.generation));
        let replayable = change.replayable();
        let ports = matches!(change, EnvironmentEdit::Ports { .. });
        let dashboard = self.dashboard.get_value();
        let applied_change = change.clone();
        let send = move |client: Client| {
            let (change, application) = (change.clone(), application.clone());
            let request = async move { change.send(&client, &application, generation).await };
            if ports {
                Either::Left(dashboard.change_ports(request))
            } else {
                Either::Right(request)
            }
        };
        let applied = move |environment: Option<EnvironmentView>| {
            self.saved
                .update(|saved| applied_change.apply(saved, environment.clone()));
            self.notice.set(if environment.is_some() {
                "Environment saved.".into()
            } else {
                "Environment deletion accepted. Its volumes will be detached and kept.".into()
            });
            done(environment);
            if !ports {
                self.refresh_dashboard();
            }
        };
        if replayable {
            self.mutate(send, applied);
        } else {
            self.mutate_once(async move |client| send(client).await, applied);
        }
    }
}

/// The application's environments with their health and latest deployment,
/// which links to its page. Each whole row opens the environment's page; its
/// Deploy button deploys it,
/// or for a promoted environment its Promote button promotes into it. Also
/// creates new environments. Rows are keyed by environment and read it live,
/// so a refresh updates them without closing an open promotion preview.
#[component]
pub(super) fn EnvironmentList() -> impl IntoView {
    let context = editor();
    let ids = Memo::new(move |_| {
        context.saved.with(|saved| {
            saved
                .environments
                .iter()
                .map(|environment| environment.id.to_string())
                .collect::<Vec<_>>()
        })
    });
    view! {
        <div class="stack">
            <div class="section-header">
                <div>
                    <h2>"Environments"</h2>
                    <p>
                        "Every environment deploys the application's configuration with its own secrets, volumes, and history."
                    </p>
                </div>
                <NewEnvironment />
            </div>
            <Drift />
            <Show
                when={move || !ids.with(Vec::is_empty)}
                fallback={|| empty("No environments yet. Create one to deploy this application.")}
            >
                <ul class="list" aria-label="Environments">
                    <For
                        each={move || ids.get()}
                        key={String::clone}
                        children={|id| view! { <EnvironmentRow id={id} /> }}
                    />
                </ul>
            </Show>
        </div>
    }
}

/// One row of `EnvironmentList`: environment `id`'s name and source, how
/// its latest deployment stands and when that last changed, its health and
/// action, each read live.
#[component]
fn EnvironmentRow(
    /// ID of the environment.
    id: String,
) -> impl IntoView {
    let context = editor();
    let signals = context.signals();
    let href = context.environment_href(&id);
    let id = StoredValue::new(id);
    let environment = Memo::new(move |_| {
        context
            .saved
            .with(|saved| id.with_value(|id| saved.deployable(id).cloned()))
    });
    let name = move || {
        environment.with(|environment| {
            environment
                .as_ref()
                .map(|environment| environment.name.to_string())
        })
    };
    let source = move || {
        environment.with(|environment| {
            environment.as_ref().map(|environment| {
                format!(
                    "{} · {}",
                    id.get_value(),
                    context.describe_source(&environment.source)
                )
            })
        })
    };
    let latest = move || {
        signals.applications.with(|rows| {
            rows.iter()
                .flat_map(|row| &row.deployments)
                .find(|operation| id.with_value(|id| operation.environment_id.as_str() == id))
                .cloned()
        })
    };
    let status = move || {
        if id.with_value(|id| context.deleting(id)) {
            Tone::Warn.badge("Deleting")
        } else {
            id.with_value(|id| signals.environment_row(id))
                .map(|row| row.health().badge())
                .into_any()
        }
    };
    view! {
        <li class="list-row list-row-link">
            <span class="title">
                <A href={href}>{name}</A>
                <small>{source}</small>
            </span>
            <span class="meta">
                {move || {
                    latest()
                        .map_or_else(
                            || "Never deployed".into_any(),
                            |operation| {
                                view! {
                                    <A
                                        href={id.with_value(|id| context.deployment_href(id, &operation.id))}
                                        attr:class="btn-group latest-deployment"
                                    >
                                        "Deployment"
                                        {operation_badge(operation.state)}
                                        {when(operation.updated_at_ms)}
                                    </A>
                                }
                                    .into_any()
                            },
                        )
                }}
            </span>
            {status}
            <EnvironmentAction environment={id.get_value()} compact=true />
            <span class="chevron" aria-hidden="true">
                {Icon::ChevronRight.view()}
            </span>
        </li>
    }
}

/// How the environments differ from the ones the saved manifest declares:
/// changes waiting for its next save or fetch, and environments it no longer
/// declares, which stay until deleted. Hidden when they match.
#[component]
fn Drift() -> impl IntoView {
    let context = editor();
    move || {
        let drift = context.saved.with(|saved| saved.drift.clone());
        (!drift.is_empty()).then(|| {
            view! {
                <section class="card" aria-label="Differences from the manifest">
                    <header>
                        <div>
                            <h3>"Differs from the manifest"</h3>
                            <p>
                                "The manifest declares this application's environments. These differences apply at its next save or fetch, except environments it doesn't declare, which keep running until you delete them."
                            </p>
                        </div>
                    </header>
                    <ul class="list">
                        {drift
                            .into_iter()
                            .map(|change| {
                                let (tone, label) = match change {
                                    EnvironmentChange::Undeclared { .. }
                                    | EnvironmentChange::Delete { .. } => {
                                        (Tone::Warn, "Not declared")
                                    }
                                    EnvironmentChange::Create { .. }
                                    | EnvironmentChange::Source { .. }
                                    | EnvironmentChange::Sync { .. } => (Tone::Neutral, "Pending"),
                                };
                                view! {
                                    <li class="list-row">
                                        <span class="title">
                                            {change.environment().to_string()}
                                            <small>{change.summary()}</small>
                                        </span>
                                        {tone.badge(label)}
                                    </li>
                                }
                            })
                            .collect_view()}
                    </ul>
                </section>
            }
        })
    }
}

/// Explains that the manifest owns the environment's source and sync, so
/// the forms that would change them are read-only.
fn declared_notice(name: &str) -> AnyView {
    Tone::Neutral.notice(format!(
            "The manifest sets this environment's source in [spec.environments.{name}], so its source and deploy on push are changed there."
        ))
    .into_any()
}

/// Badge for whether pushes deploy an environment or preview, with why or why not.
pub(super) fn sync_badge(state: SyncState) -> (AnyView, &'static str) {
    let (tone, reason) = match state {
        SyncState::Following => (Tone::Ok, "Pushes to its branch deploy it."),
        SyncState::Off => (
            Tone::Neutral,
            "Its application does not deploy on push; enable it on the application's Settings tab.",
        ),
        SyncState::Pinned => (
            Tone::Neutral,
            "It is pinned to a commit, so pushes never move it.",
        ),
        SyncState::NotOptedIn => (
            Tone::Neutral,
            "It has not opted in: pushes to its branch do not deploy it.",
        ),
        SyncState::Stopped => (
            Tone::Neutral,
            "It is stopped: pushes deploy it again once it is started.",
        ),
        SyncState::AwaitingDeployment => (
            Tone::Warn,
            "It follows its branch from its next deployment, since it was never deployed or its branch or repository changed.",
        ),
    };
    (tone.badge(state.to_string()), reason)
}

/// The branch head as of the last deployment, with the full commit on hover;
/// "Not pushed" when a local snapshot was deployed before its branch existed.
pub(super) fn last_synced(synced: Option<SyncedHead>) -> AnyView {
    synced.map_or_else(
        || view! { <span class="muted">"Never"</span> }.into_any(),
        |head| {
            let head_view = match head.commit {
                Some(head) => {
                    view! { <code title={head.clone()}>{short_commit(&head).to_owned()}</code> }
                        .into_any()
                }
                None => view! { <span class="muted">"Not pushed"</span> }.into_any(),
            };
            view! {
                {head_view}
                " · "
                {when(head.at_ms)}
            }
            .into_any()
        },
    )
}

/// Branch and optional commit inputs of `branch`.
fn branch_fields(branch: RwSignal<BranchDraft>) -> impl IntoView {
    view! {
        {text_input("Branch", branch, |v| v.branch.clone(), |v, input| v.branch = input)}
        {text_input("Commit (optional)", branch, |v| v.commit.clone(), |v, input| v.commit = input)}
    }
}

impl EditorContext {
    /// The branch and commit the application's new environments follow by
    /// default (see `BranchDraft::default_for`).
    fn default_branch(self) -> BranchDraft {
        self.saved
            .with(|saved| BranchDraft::default_for(saved.application.spec()))
    }

    /// IDs and names of the environments other than `exclude` that another
    /// can be promoted from: the application's live, non-preview ones.
    fn promotion_sources(self, exclude: &str) -> Vec<(String, String)> {
        self.saved.with(|saved| {
            saved
                .environments
                .iter()
                .filter(|env| env.id.as_str() != exclude && !env.delete_intent)
                .map(|env| (env.id.to_string(), env.name.to_string()))
                .collect()
        })
    }
}

/// A `label`led ("Promote from" by default) select over `sources`, each
/// option named after `prefix`; its value is the chosen environment's ID,
/// or empty for the `none` option.
#[component]
fn PromotionSource(
    /// The chosen source environment's ID, or empty for none.
    value: RwSignal<String>,
    /// The sources to offer, as (ID, name) pairs.
    sources: Signal<Vec<(String, String)>>,
    /// The label of the option choosing no source.
    none: &'static str,
    /// The select's label.
    #[prop(default = "Promote from")]
    label: &'static str,
    /// Text put before each source's name.
    #[prop(default = "")]
    prefix: &'static str,
) -> impl IntoView {
    view! {
        <label class="field">
            <span>{label}</span>
            <select on:change={move |event| value.set(event_target_value(&event))}>
                <option value="" prop:selected={move || value.with(String::is_empty)}>
                    {none}
                </option>
                {move || {
                    sources
                        .get()
                        .into_iter()
                        .map(|(id, name)| {
                            let selected = id.clone();
                            view! {
                                <option
                                    value={id}
                                    prop:selected={move || value.with(|value| *value == selected)}
                                >
                                    {format!("{prefix}{name}")}
                                </option>
                            }
                        })
                        .collect_view()
                }}
            </select>
        </label>
    }
}

/// "New environment" button and dialog; opens the created environment. It
/// builds its own source, choosing the branch to follow for a
/// repository-backed application, or is promoted from another environment.
/// The button is shown with `apps:write`. The header's Deploy button opens
/// the dialog too while the application has no environment. Each opening,
/// from either button, starts from an empty form.
#[component]
fn NewEnvironment() -> impl IntoView {
    let context = editor();
    let opened = context.creating_environment;
    let name = RwSignal::new(String::new());
    let branch = RwSignal::new(context.default_branch());
    let promote_from = RwSignal::new(String::new());
    Effect::new(move |_| {
        if opened.get() {
            name.set(String::new());
            branch.set(untrack(move || context.default_branch()));
            promote_from.set(String::new());
        }
    });
    let builds = move || promote_from.with(String::is_empty);
    let sources = Signal::derive(move || context.promotion_sources(""));
    let navigate = use_navigate();
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let value = name.get_untracked();
        if let Err(error) = EnvironmentName::parse(&value) {
            context.set_error(Some(error.to_string()));
            return;
        }
        let tracked = if context.repository_backed() && builds() {
            match branch.with_untracked(BranchDraft::tracked) {
                Ok(tracked) => Some(tracked),
                Err(error) => {
                    context.set_error(Some(error));
                    return;
                }
            }
        } else {
            None
        };
        let navigate = navigate.clone();
        let change = EnvironmentEdit::Create {
            name: value,
            branch: tracked,
            promote_from: Some(promote_from.get_untracked()).filter(|id| !id.is_empty()),
        };
        context.change_environment(change, move |environment| {
            opened.set(false);
            if let Some(environment) = environment {
                navigate(
                    &context.environment_href(environment.id.as_str()),
                    NavigateOptions::default(),
                );
            }
        });
    };
    view! {
        <button
            type="button"
            class="btn btn-primary"
            hidden={move || !context.can(AppPermission::Write)}
            disabled={move || context.action_blocked()}
            on:click={move |_| opened.set(true)}
        >
            {Icon::Plus.view()}
            "New environment"
        </button>
        <Modal title="Create environment" opened={opened} busy={context.busy}>
            <form class="stack-sm" on:submit={submit}>
                <fieldset class="stack-sm" disabled={move || context.action_blocked()}>
                    <p class="hint">
                        {move || {
                            if !builds() {
                                "The environment starts empty and only deploys releases promoted from the chosen environment, with its own secrets, volumes, and history."
                            } else if context.repository_backed() {
                                "The environment starts empty and deploys the manifest on its own branch of the application's repository, with its own secrets, volumes, and history."
                            } else {
                                "The environment starts empty and deploys the application's configuration with its own secrets, volumes, and history."
                            }
                        }}
                    </p>
                    <Show when={move || {
                        context
                            .saved
                            .with(|saved| !saved.application.spec().environments.is_empty())
                    }}>
                        {Tone::Neutral.notice(
                            "The manifest declares this application's environments. To add one it manages, add a [spec.environments.<name>] block to it; one created here is not declared, and shows as a difference from the manifest.",
                        )}
                    </Show>
                    {text_field("Environment name", name)}
                    <Show when={move || sources.with(|sources| !sources.is_empty())}>
                        <PromotionSource
                            value={promote_from}
                            sources={sources}
                            none="None: build its own source"
                        />
                    </Show>
                    <Show when={move || {
                        context.repository_backed() && builds()
                    }}>{branch_fields(branch)}</Show>
                </fieldset>
                {move || context.error.get().map(|error| Tone::Bad.notice(error))}
                <div class="form-actions">
                    <button
                        type="submit"
                        class="btn btn-primary"
                        disabled={move || context.action_blocked()}
                    >
                        "Create environment"
                    </button>
                </div>
            </form>
        </Modal>
    }
}

/// Where the environment page's environment deploys from, as one choice:
/// building its own source (the saved manifest, or a branch and optional
/// commit of the application's repository) or receiving releases promoted
/// from another environment. Saving changes only where later deployments
/// come from; nothing is redeployed. An environment following a branch also
/// shows whether pushes to it deploy it, with a button to opt in or out.
/// Changing either needs `apps:write`, and opting in while the repository
/// syncs `apps:deploy` too.
#[component]
fn SourceSettings() -> impl IntoView {
    let context = editor();
    let id = StoredValue::new(context.environment_id());
    let source = Memo::new(move |_| {
        context
            .selected_environment()
            .map(|environment| environment.source)
    });
    let current =
        move || source.with(|source| source.as_ref().and_then(|source| source.branch().cloned()));
    let promoted = move || {
        source.with(|source| {
            source
                .as_ref()
                .and_then(|source| source.promoted_from())
                .map(ToString::to_string)
        })
    };
    let repository = move || context.repository_backed();
    let saved = Memo::new(move |_| {
        source.with(|source| SourceDraft::saved(source.as_ref(), context.default_branch()))
    });
    let initial = saved.get_untracked();
    let branch = RwSignal::new(initial.branch);
    let promote_from = RwSignal::new(initial.promote_from);
    let shown = move || SourceDraft {
        branch: branch.get(),
        promote_from: promote_from.get(),
    };
    let builds = move || promote_from.with(String::is_empty);
    let sources = Signal::derive(move || context.promotion_sources(&id.get_value()));
    let name = move || context.selected_name();
    let declared = move || context.source_declared(&name());
    let writable = move || context.can(AppPermission::Write);
    let blocked = move || {
        context.change_blocked(Some(SOURCE_FORM))
            || context.selected_deleting()
            || declared()
            || !writable()
    };
    let sync_blocked =
        move || context.action_blocked() || context.selected_deleting() || declared();
    let change =
        move || source.with(|source| shown().change(id.get_value(), source.as_ref(), repository()));
    context.guard(SOURCE_FORM.into(), move || change().is_some());
    Effect::new(move |previous: Option<SourceDraft>| {
        let saved = saved.get();
        if previous.is_none_or(|previous| previous == untrack(shown)) {
            branch.set(saved.branch.clone());
            promote_from.set(saved.promote_from.clone());
        }
        saved
    });
    let save = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        match change() {
            Some(Ok(change)) => context.change_environment(change, |_| {}),
            Some(Err(error)) => context.set_error(Some(error)),
            None => {}
        }
    };
    let sync = move || {
        current()?;
        let environment = context.selected_environment()?;
        let state = context
            .saved
            .with(|saved| environment.sync_state(saved.application.spec().manifest.as_ref()));
        Some((environment, state))
    };
    let toggle_sync = move |_| {
        if let Some((environment, _)) = sync() {
            let change = EnvironmentEdit::Sync {
                id: id.get_value(),
                enabled: !environment.sync,
            };
            context.change_environment(change, |_| {});
        }
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Source"</h3>
                    <p>
                        {move || match (promoted(), current()) {
                            (Some(from), _) => {
                                view! {
                                    "Receives releases promoted from "
                                    <A href={context
                                        .environment_href(
                                            &from,
                                        )}>{context.environment_name(&from)}</A>
                                    ", and never builds or fetches."
                                }
                                    .into_any()
                            }
                            (None, Some(branch)) => {
                                format!(
                                    "Builds the manifest on branch {branch} of the application's repository.",
                                )
                                    .into_any()
                            }
                            (None, None) => "Builds the application's saved manifest.".into_any(),
                        }}
                    </p>
                </div>
            </header>
            {move || declared().then(|| declared_notice(&name()))}
            <form class="stack-sm" on:submit={save}>
                <fieldset class="stack-sm" disabled={blocked}>
                    <PromotionSource
                        value={promote_from}
                        sources={sources}
                        none="Builds its own source"
                        label="Deploys"
                        prefix="Releases promoted from "
                    />
                    <Show when={move || builds() && repository()}>
                        <div class="form-grid">{branch_fields(branch)}</div>
                    </Show>
                </fieldset>
                <p class="hint">
                    {move || {
                        match (builds(), repository()) {
                            (false, _) => {
                                "Promoted: never builds or fetches. Deploy it with Promote, which takes the release its source runs."
                            }
                            (true, true) => {
                                "Builds: each deployment fetches the manifest from this branch, or the pinned commit, and builds it."
                            }
                            (true, false) => {
                                "Builds: each deployment builds the application's saved manifest."
                            }
                        }
                    }}
                    " Saving redeploys nothing; the change applies from the next deployment or promotion."
                </p>
                <div class="form-actions">
                    <button
                        type="submit"
                        class="btn"
                        disabled={move || blocked() || change().is_none()}
                    >
                        "Save source"
                    </button>
                </div>
            </form>
            {move || {
                sync()
                    .map(|(environment, state)| {
                        let (badge, reason) = sync_badge(state);
                        let opting_in = !environment.sync;
                        let allowed = move || {
                            writable()
                                && (!opting_in || context.can(AppPermission::Deploy)
                                    || !context
                                        .saved
                                        .with(|saved| {
                                            saved
                                                .application
                                                .spec()
                                                .manifest
                                                .as_ref()
                                                .is_some_and(RepositoryManifest::syncs)
                                        }))
                        };
                        view! {
                            <dl class="kv">
                                <dt>"Deploy on push"</dt>
                                <dd>{badge} <div class="muted">{reason}</div></dd>
                                <dt>"Last synced"</dt>
                                <dd>{last_synced(environment.synced)}</dd>
                            </dl>
                            <div class="form-actions" hidden={move || !allowed()}>
                                <button
                                    type="button"
                                    class="btn"
                                    disabled={sync_blocked}
                                    on:click={toggle_sync}
                                >
                                    {if environment.sync {
                                        "Stop deploying on push"
                                    } else {
                                        "Deploy on push"
                                    }}
                                </button>
                            </div>
                        }
                    })
            }}
        </section>
    }
}

/// Whether the environment page's environment is granted the daemon's
/// telemetry, which deployed service receives it and whether the daemon
/// exports to it (from the runtime detail, once loaded), with a button
/// granting or revoking it for holders of `telemetry:grant`.
#[component]
fn EnvironmentTelemetry() -> impl IntoView {
    let context = editor();
    let detail = dashboard_context().signals.detail;
    let id = StoredValue::new(context.environment_id());
    let allowed = can(Permission::Global(GlobalPermission::TelemetryGrant));
    let granted = move || {
        context
            .selected_environment()
            .is_some_and(|environment| environment.telemetry)
    };
    let report = move || detail.get().and_then(|detail| detail.telemetry);
    let receiver = move || {
        report().map(|report| {
            report.receiver.as_ref().map_or_else(
                || "No deployed service receives it.".to_owned(),
                |service| format!("{service} receives it on /run/piqueld/telemetry/otlp.sock."),
            )
        })
    };
    let export = move || {
        report().map(|report| match (&report.destination, granted()) {
            (Some(destination), _) => telemetry_badge(destination),
            (None, true) if report.receiver.is_some() => Tone::Pending.badge("not connected yet"),
            (None, _) => Tone::Neutral.badge("not exported"),
        })
    };
    let toggle = move |_| {
        let granted = !granted();
        let message = format!(
            "Grant environment {} the daemon's telemetry? Its receiving service will get the traces, metrics and logs of every application.",
            context.selected_name()
        );
        let change = EnvironmentEdit::Telemetry {
            id: id.get_value(),
            granted,
        };
        confirm_if(granted, "Grant telemetry", message, move || {
            context.change_environment(change, |_| {});
        });
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Telemetry"</h3>
                    <p>
                        "A granted environment's receiving service, the one that sets receives_telemetry, gets the daemon's traces, metrics and logs from every application over a socket mounted at /run/piqueld/telemetry. Revoking stops export at once; either way the socket is mounted or unmounted within seconds, which restarts the service."
                    </p>
                </div>
            </header>
            <dl class="kv">
                <dt>"Grant"</dt>
                <dd>
                    {move || {
                        if granted() {
                            Tone::Ok.badge("granted")
                        } else {
                            Tone::Neutral.badge("not granted")
                        }
                    }}
                </dd>
                {move || {
                    receiver()
                        .map(|receiver| {
                            view! {
                                <dt>"Receiver"</dt>
                                <dd>{receiver}</dd>
                            }
                        })
                }}
                {move || {
                    export()
                        .map(|export| {
                            view! {
                                <dt>"Export"</dt>
                                <dd>{export}</dd>
                            }
                        })
                }}
            </dl>
            <div class="form-actions">
                <button
                    type="button"
                    class="btn"
                    disabled={move || {
                        !allowed.get() || context.action_blocked() || context.selected_deleting()
                    }}
                    title={move || {
                        (!allowed.get()).then_some("Requires the telemetry:grant permission.")
                    }}
                    on:click={toggle}
                >
                    {move || if granted() { "Revoke telemetry" } else { "Grant telemetry" }}
                </button>
            </div>
        </section>
    }
}

/// The tone and words of what a host port does now.
pub(in crate::browser) const fn port_state(state: PortState) -> (Tone, &'static str) {
    match state {
        PortState::Serving => (Tone::Ok, "serving"),
        PortState::Down => (Tone::Bad, "down"),
        PortState::Pending => (Tone::Pending, "not published yet"),
        PortState::NotGranted => (Tone::Warn, "not granted"),
        PortState::Unused => (Tone::Neutral, "unused"),
    }
}

/// The host TCP ports of the environment page's environment, from the
/// runtime detail once loaded: each one it is granted or its services
/// declare, where it forwards and what it does now. Holders of
/// `ports:publish` grant a port, after confirming its exposure, and revoke
/// one. The controls stay disabled while the report loads, which it does
/// again after each change, so the next change starts from current grants.
#[component]
fn EnvironmentPorts() -> impl IntoView {
    let card = NodeRef::<leptos::html::Section>::new();
    let hash = leptos_router::hooks::use_location().hash;
    card.on_load(move |section| {
        if hash.get_untracked() == "#host-ports" {
            section.scroll_into_view();
        }
    });
    let context = editor();
    let detail = dashboard_context().signals.detail;
    let id = StoredValue::new(context.environment_id());
    let allowed = can(Permission::Global(GlobalPermission::PortsPublish));
    let port = RwSignal::new(String::new());
    let report = move || detail.get().and_then(|detail| detail.ports);
    let disabled = move || {
        !allowed.get()
            || report().is_none()
            || context.action_blocked()
            || context.selected_deleting()
    };
    let title = move || (!allowed.get()).then_some("Requires the ports:publish permission.");
    let granted = move || {
        report()
            .into_iter()
            .flat_map(|report| report.granted)
            .filter_map(NonZeroU16::new)
            .collect::<BTreeSet<_>>()
    };
    let send = move |ports: BTreeSet<NonZeroU16>, granting: bool| {
        let change = EnvironmentEdit::Ports {
            id: id.get_value(),
            ports,
        };
        context.change_environment(change, move |_| {
            if granting {
                port.set(String::new());
            }
        });
    };
    let grant = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let Some(added) = port.get_untracked().trim().parse::<NonZeroU16>().ok() else {
            context.set_error(Some(
                "A port must be an integer between 1 and 65535.".into(),
            ));
            return;
        };
        let message = format!(
            "Grant environment {} host port {added}? Its services can then accept connections on it from the internet, on every address of this host.",
            context.selected_name()
        );
        confirm("Grant port", message, move || {
            let mut ports = granted();
            ports.insert(added);
            send(ports, true);
        });
    };
    let row = move |binding: PortBinding| {
        let (tone, state) = port_state(binding.state);
        let published = binding.published;
        let revocable = granted().iter().any(|port| port.get() == published);
        view! {
            <tr>
                <td>
                    <strong>{published}</strong>
                </td>
                <td>
                    {match (binding.service, binding.target) {
                        (Some(service), Some(target)) => {
                            view! { <code>{format!("{service}:{target}{}",if binding.proxy_protocol {" · PROXY v2"}else{""})}</code> }.into_any()
                        }
                        _ => view! { <span class="muted">"No service"</span> }.into_any(),
                    }}
                </td>
                <td>{tone.badge(state)}</td>
                <td>
                    {revocable
                        .then(|| {
                            view! {
                                <button
                                    type="button"
                                    class="btn btn-sm"
                                    disabled={disabled}
                                    title={title}
                                    aria-label={format!("Revoke port {published}")}
                                    on:click={move |_| {
                                        let mut ports = granted();
                                        ports.retain(|port| port.get() != published);
                                        send(ports, false);
                                    }}
                                >
                                    "Revoke"
                                </button>
                            }
                        })}
                </td>
            </tr>
        }
    };
    view! {
        <section class="card" id="host-ports" node_ref=card>
            <header>
                <div>
                    <h3>"Host ports"</h3>
                    <p>
                        "HAProxy forwards granted ports to the services that declare them. Changing listeners briefly interrupts other gateway routes. A port belongs to one environment at a time. Previews never get host ports."
                    </p>
                </div>
            </header>
            {Tone::Warn.notice(
                "With public ingress on the host, granted ports can be reached from the internet on every address unless a firewall blocks them. With a tunnel or public ingress off, they stay closed.",
            )}
            {move || match report() {
                None => empty("Loading the environment's ports."),
                Some(report) if report.bindings.is_empty() => {
                    empty(
                        "No port is granted, and no service declares one. Declare ports on a service's Security tab.",
                    )
                }
                Some(report) => {
                    view! {
                        <table class="table">
                            <thead>
                                <tr>
                                    <th>"Port"</th>
                                    <th>"Forwards to"</th>
                                    <th>"State"</th>
                                    <th aria-label="Actions"></th>
                                </tr>
                            </thead>
                            <tbody>{report.bindings.into_iter().map(row).collect_view()}</tbody>
                        </table>
                    }
                        .into_any()
                }
            }}
            <form class="form-actions" on:submit={grant}>
                <fieldset class="form-row" disabled={disabled} title={title}>
                    {text_field("Port to grant", port)}
                    <button type="submit" class="btn">
                        "Grant port"
                    </button>
                </fieldset>
            </form>
        </section>
    }
}

impl EditorContext {
    /// The visibility ceiling `[spec.environments.<name>]` gives the shown
    /// environment in the `saved` manifest its form saves to.
    fn visibility(self, saved: &ApplicationManifest) -> Visibility {
        saved
            .spec
            .environments
            .get(&self.selected_name())
            .map_or(Visibility::Public, |config| config.visibility)
    }

    /// The rollback `[spec.environments.<name>]` sets for the shown
    /// environment in the `saved` manifest, `None` for the default.
    fn rollback(self, saved: &ApplicationManifest) -> Option<Rollback> {
        saved
            .spec
            .environments
            .get(&self.selected_name())
            .and_then(|config| config.rollback)
    }

    /// Whether the shown environment receives promoted releases.
    fn selected_promoted(self) -> bool {
        self.selected_environment()
            .is_some_and(|environment| environment.source.promoted_from().is_some())
    }
}

/// The text of a card editing one `[spec.environments.<name>]` setting of
/// the environment page's environment. `view` renders it.
struct SettingCard {
    /// The card's title.
    title: &'static str,
    /// What the setting does.
    about: &'static str,
    /// The word naming the setting in the note shown for a promoted
    /// environment: "uses the `{promoted_noun}` recorded in the release".
    promoted_noun: &'static str,
    /// The submit button's label.
    button: &'static str,
}

impl SettingCard {
    /// The card editing `draft` in `field`, which `edit` saves in
    /// `[spec.environments.<name>]` of the shown environment. Read-only
    /// without `apps:write`.
    fn view<T: Clone + PartialEq + Send + Sync + 'static>(
        self,
        draft: Draft<T>,
        edit: fn(String, T) -> ApplicationEdit,
        field: impl IntoView + 'static,
    ) -> impl IntoView {
        let context = editor();
        let disabled = move || context.blocked() || !context.can(AppPermission::Write);
        let save = move |event: leptos::ev::SubmitEvent| {
            event.prevent_default();
            context.save(
                edit(context.selected_name(), draft.value.get_untracked()),
                move |_| draft.discard(),
            );
        };
        let promoted = format!(
            " A promoted environment uses the {} recorded in the release it receives, so a saved change applies once its source records a new release and it is promoted.",
            self.promoted_noun
        );
        view! {
            <section class="card">
                <header>
                    <div>
                        <h3>{self.title}</h3>
                        <p>
                            {self.about}
                            {move || context.selected_promoted().then(|| promoted.clone())}
                        </p>
                    </div>
                </header>
                <form class="stack-sm" on:submit={save}>
                    <fieldset class="stack-sm" disabled={disabled}>
                        {field}
                    </fieldset>
                    <div class="form-actions">
                        <button
                            type="submit"
                            class="btn"
                            disabled={move || disabled() || !draft.changed()}
                        >
                            {self.button}
                        </button>
                    </div>
                </form>
            </section>
        }
    }
}

/// The visibility ceiling of the environment page's environment, saved in
/// `[spec.environments.<name>]`. Read-only without `apps:write`.
#[component]
fn EnvironmentVisibility() -> impl IntoView {
    let context = editor();
    let draft = Draft::synced("environment-visibility", move |saved| {
        context.visibility(saved)
    });
    SettingCard {
        title: "Visibility",
        about: "The strictest visibility this environment's routes get. Private keeps every route on the tailnet, whatever the route itself says; public leaves each route's own visibility. Save, then deploy to apply it.",
        promoted_noun: "visibility",
        button: "Save visibility",
    }
    .view(
        draft,
        |environment, visibility| ApplicationEdit::EnvironmentVisibility {
            environment,
            visibility,
        },
        view! {
            <label class="field">
                <span>"Route visibility"</span>
                <select
                    prop:value={move || draft.value.get().to_string()}
                    on:change={move |event| {
                        if let Ok(visibility) = event_target_value(&event).parse() {
                            draft.value.set(visibility);
                        }
                    }}
                >
                    <option value="public">"Public: routes keep their own visibility"</option>
                    <option value="private">"Private: every route is tailnet-only"</option>
                </select>
            </label>
        },
    )
}

/// What happens when the environment page's environment fails a rollout,
/// saved in `[spec.environments.<name>]`. Read-only without `apps:write`.
#[component]
fn EnvironmentRollback() -> impl IntoView {
    let context = editor();
    let draft = Draft::synced("environment-rollback", move |saved| context.rollback(saved));
    let default = move || {
        if context.selected_promoted() {
            "Default: automatic, as for every promoted environment"
        } else {
            "Default: manual, as for every environment that isn't promoted"
        }
    };
    SettingCard {
        title: "Rollback",
        about: "A rollout fails when Docker pauses a service update because a new container failed within its monitor window or a service does not become ready within the convergence timeout. Automatic rollback then restores the last successful deployment at once; manual leaves the environment degraded until you deploy or restore. Volumes and migrations are never reverted.",
        promoted_noun: "setting",
        button: "Save rollback",
    }
    .view(
        draft,
        |environment, rollback| ApplicationEdit::EnvironmentRollback {
            environment,
            rollback,
        },
        view! {
            <label class="field">
                <span>"When a rollout fails"</span>
                <select
                    prop:value={move || draft.value.get().map_or("default", Rollback::as_str)}
                    on:change={move |event| {
                        draft.value.set(Rollback::parse(&event_target_value(&event)));
                    }}
                >
                    <option value="default">{default}</option>
                    <option value="automatic">
                        "Automatic: restore the last successful deployment"
                    </option>
                    <option value="manual">"Manual: stay degraded until someone acts"</option>
                </select>
            </label>
        },
    )
}

/// Source, visibility, rollback, rename and deletion of the environment page's
/// environment. Renaming, after confirmation, deletes it and opens the page
/// of the environment created in its place; deletion returns to the
/// application's overview once accepted. Renaming needs `apps:write` and
/// `apps:delete`, deleting `apps:delete`, and retrying a deletion, which
/// reconciles, `apps:deploy`.
#[component]
pub(super) fn EnvironmentSettings() -> impl IntoView {
    let context = editor();
    let navigate = use_navigate();
    let id = StoredValue::new(context.environment_id());
    let current = move || context.selected_name();
    let draft = Draft::new(NAME_FORM.into(), current());
    Effect::new(move |_| draft.follow(current()));
    let name = draft.value;
    let deleting = move || context.selected_deleting();
    let renaming_blocked = move || {
        context.change_blocked(Some(NAME_FORM))
            || deleting()
            || context.renamed_in_repository(&current())
            || !context.can(AppPermission::Write)
            || !context.can(AppPermission::Delete)
    };
    let navigate_renamed = navigate.clone();
    let rename = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        let value = name.get_untracked();
        if let Err(error) = EnvironmentName::parse(&value) {
            context.set_error(Some(error.to_string()));
            return;
        }
        let message = format!(
            "Delete environment {old} and create {value} in its place? {old}'s services, secrets, including generated ones, and deployment history are deleted, and its volumes are detached and kept with their data. {value} starts without a deployment: deploy it next.",
            old = current(),
        );
        let navigate = navigate_renamed.clone();
        confirm("Rename environment", message, move || {
            context.change_environment(
                EnvironmentEdit::Rename {
                    id: id.get_value(),
                    name: value,
                },
                move |created| {
                    if let Some(created) = created {
                        let href = format!(
                            "{}?tab=settings",
                            context.environment_href(created.id.as_str())
                        );
                        navigate(&href, NavigateOptions::default());
                    }
                },
            );
        });
    };
    let delete = move |_| {
        if deleting() {
            context.change_environment(EnvironmentEdit::RetryDeletion(id.get_value()), |_| {});
            return;
        }
        let message = format!(
            "Delete environment {}, its services, secrets and deployment history? The application and other environments remain. Its volumes will be detached and kept with their data.",
            current()
        );
        let navigate = navigate.clone();
        let href = format!("/dashboard/applications/{}", context.id());
        confirm("Delete environment", message, move || {
            context.change_environment(EnvironmentEdit::Delete(id.get_value()), move |_| {
                navigate(&href, NavigateOptions::default());
            });
        });
    };
    view! {
        <SourceSettings />
        <EnvironmentVisibility />
        <EnvironmentRollback />
        <EnvironmentTelemetry />
        <EnvironmentPorts />
        <section class="card">
            <header>
                <div>
                    <h3>"Environment"</h3>
                    <p>
                        "Renaming deletes this environment, with its secrets and deployment history, and creates it again under the new name, without a deployment. Its volumes are detached and kept with their data."
                    </p>
                </div>
            </header>
            <form class="stack-sm" on:submit={rename}>
                <fieldset class="stack-sm" disabled={renaming_blocked}>
                    {text_field("Environment name", name)}
                    <dl class="kv">
                        <dt>"Environment ID"</dt>
                        <dd>
                            <code>{id.get_value()}</code>
                        </dd>
                    </dl>
                </fieldset>
                <div class="form-actions">
                    <button
                        type="submit"
                        class="btn"
                        disabled={move || renaming_blocked() || !draft.changed()}
                        title={move || {
                            let name = current();
                            if context.renamed_in_repository(&name) {
                                Some(
                                    format!(
                                        "The repository's manifest declares [spec.environments.{name}]. Rename that block there, then delete {name} before you deploy the new environment.",
                                    ),
                                )
                            } else if !context.can(AppPermission::Delete) {
                                Some(
                                    "Renaming deletes this environment, which needs the apps:delete permission."
                                        .to_owned(),
                                )
                            } else {
                                None
                            }
                        }}
                    >
                        "Rename environment"
                    </button>
                </div>
            </form>
        </section>
        <section
            class="card card-danger"
            hidden={move || {
                !context.can(if deleting() { AppPermission::Deploy } else { AppPermission::Delete })
            }}
        >
            <header>
                <div>
                    <h3>"Delete environment"</h3>
                    <p>
                        "Removes this environment's running services, secrets, and deployment history. Its events stay in the application's history. Its volumes are detached and kept with their data, listed on the daemon status page."
                    </p>
                </div>
                <button
                    type="button"
                    class="btn btn-danger"
                    disabled={move || context.action_blocked() || context.declared(&current())}
                    title={move || {
                        context
                            .declared(&current())
                            .then(|| {
                                format!(
                                    "Remove [spec.environments.{}] from the manifest first.",
                                    current(),
                                )
                            })
                    }}
                    on:click={delete}
                >
                    {move || if deleting() { "Retry deletion" } else { "Delete environment" }}
                </button>
            </header>
        </section>
    }
}
