//! Grant display and editing for accounts and invitations.
//!
//! The editor selects permissions and one scope (every application, or chosen
//! ones) shared by all application permissions; installation-wide permissions
//! always apply everywhere. Presets only fill in the selection.
use super::ui::{Tone, checkbox, member_checkbox};
use crate::auth::GrantSelection;
use leptos::prelude::*;
use piqueld_client::{
    ApplicationId,
    access::{AppPermission, GlobalPermission, Grants, Permission, Preset},
};
use std::collections::{BTreeMap, BTreeSet};

/// The signed-in credential's grants.
pub(super) fn grants() -> Signal<Grants> {
    let session = super::auth::session();
    Signal::derive(move || session.get().map_or_default(|session| session.grants))
}

/// Whether the signed-in credential holds `permission` on some application.
pub(super) fn can(permission: Permission) -> Signal<bool> {
    let grants = grants();
    Signal::derive(move || grants.with(|grants| grants.require(permission).is_ok()))
}

/// Application name for an ID from the dashboard's application list, or the
/// ID outside the dashboard (e.g. on the CLI approval page) and until the
/// list loads. Tracks the list, so views calling it fill in the names later.
fn application_name(id: &ApplicationId) -> String {
    use_context::<super::DashboardContext>()
        .and_then(|context| {
            context.signals.applications.with(|rows| {
                rows.iter()
                    .find(|row| row.application.id == *id)
                    .map(|row| row.application.name.clone())
            })
        })
        .unwrap_or_else(|| id.to_string())
}

/// A compact list of grants, or "No access", naming applications once the
/// dashboard's application list loads.
pub(super) fn summary(grants: &Grants) -> AnyView {
    let grants = grants.clone();
    (move || {
        let lines = grants.describe(application_name);
        if lines.is_empty() {
            return view! { <span class="muted">"No access"</span> }.into_any();
        }
        view! {
            <ul class="grant-list">
                {lines.into_iter().map(|line| view! { <li>{line}</li> }).collect_view()}
            </ul>
        }
        .into_any()
    })
    .into_any()
}

/// `grants` in a few words: the one grant, or how many there are.
pub(super) fn short_summary(grants: &Grants) -> String {
    let lines = grants.describe(application_name);
    match lines.len() {
        0 => "no access".to_owned(),
        1 => lines.into_iter().next().unwrap_or_default(),
        count => format!("{count} grants"),
    }
}

/// Describes the actions the app can take with the grants the consent
/// page will submit. Each action can have a different application scope.
pub(super) fn approval_summary(grants: &Grants) -> AnyView {
    use AppPermission::{
        Delete, Deploy, EventsRead, LogsRead, PreviewsDelete, PreviewsDeploy, Read, Write,
    };
    let actions = [
        (Read, "Read configuration, status and secret names"),
        (EventsRead, "Read history and diagnostics"),
        (LogsRead, "Read runtime, build and job logs"),
        (Write, "Edit configuration that can reach production"),
        (
            Deploy,
            "Deploy, start and stop environments, including production",
        ),
        (
            Delete,
            "Remove environments, including production, by editing the manifest",
        ),
        (PreviewsDeploy, "Deploy previews and read their logs"),
        (PreviewsDelete, "Delete previews and their volumes"),
    ];
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for (permission, action) in actions {
        let mut scope = grants.app_scope(permission);
        if permission == Delete {
            scope = scope.intersection(&grants.app_scope(Write));
        }
        if !scope.is_empty() {
            groups
                .entry(scope.applications().cloned())
                .or_default()
                .push(action);
        }
    }
    let scopes = groups.into_iter().map(|(ids, actions)| {
        let target = ids.map_or_else(
            || "All current and future applications".to_owned(),
            |ids| ids.iter().map(application_name).collect::<Vec<_>>().join(", "),
        );
        view! {
            <div>
                <strong>{target}</strong>
                <ul class="grant-list">
                    {actions.into_iter().map(|action| view! { <li>{action}</li> }).collect_view()}
                </ul>
            </div>
        }
    }).collect_view();
    let logs =
        !grants.app_scope(LogsRead).is_empty() || !grants.app_scope(PreviewsDeploy).is_empty();
    let code = !grants
        .app_scope(Write)
        .intersection(&grants.app_scope(Deploy))
        .is_empty();
    view! {
        <section class="stack-sm" aria-label="What this app can do">
            <h3>"What this app can do"</h3>
            {scopes}
            <div>
                <strong>"Installation"</strong>
                <ul class="grant-list">
                    {grants.has_global(GlobalPermission::SystemRead).then(|| view! { <li>"Read installation checks, daemon events and integration status"</li> })}
                    <li>{if grants.has_global(GlobalPermission::AppsCreate) {
                        "Can create applications. Creation grants no extra access. Only permissions covering future applications apply afterward."
                    } else {
                        "Cannot create applications."
                    }}</li>
                </ul>
            </div>
            {logs.then(|| Tone::Warn.notice(if code {
                "Logs can contain sensitive data. Where the app can both edit and deploy, it can run code that reads the application’s secrets."
            } else {
                "Logs can contain sensitive data."
            }))}
            <p class="hint">
                "Agents cannot administer piqueld, run commands in containers or set secret values. "
                "To change access later, open Agents, select this agent and choose Edit grants on the Access tab."
            </p>
        </section>
    }.into_any()
}

/// Edits grants into `value`, starting from `initial`. `value` keeps
/// `initial` until the selection changes. With `limit`, the result is
/// clamped to it, e.g. a token to its owner's access, and the effective
/// selection is shown. For an `agent`, only the permissions and presets
/// agents may hold are offered.
#[component]
pub(super) fn GrantEditor(
    /// The grants to start from.
    initial: Grants,
    /// The edited grants, written as the selection changes.
    value: RwSignal<Grants>,
    /// The most the result may grant; `None` for no limit.
    #[prop(optional_no_strip)]
    limit: Option<Grants>,
    /// Whether the grants are an agent's.
    #[prop(optional)]
    agent: bool,
) -> impl IntoView {
    let offered = move |permission: &Permission| !agent || permission.for_agents();
    let GrantSelection {
        permissions,
        everywhere,
        applications,
        mixed,
    } = GrantSelection::from(&initial);
    let permissions = RwSignal::new(permissions.into_iter().filter(offered).collect());
    let everywhere = RwSignal::new(everywhere);
    let applications = RwSignal::new(applications);
    let clamped = limit.is_some();
    let clamp = move |grants: Grants| match &limit {
        Some(limit) => grants.intersection(limit),
        None => grants,
    };
    value.set(clamp(initial));
    Effect::new(move |previous: Option<()>| {
        let selected = GrantSelection {
            permissions: permissions.get(),
            everywhere: everywhere.get(),
            applications: applications.get(),
            mixed,
        }
        .grants();
        if previous.is_some() {
            value.set(clamp(selected));
        }
    });
    let rows = super::dashboard_context().signals.applications;
    let apply_preset = move |name: String| {
        if let Some(preset) = Preset::parse(&name) {
            permissions.set(
                preset
                    .permissions(everywhere.get_untracked())
                    .filter(offered)
                    .collect(),
            );
        }
    };
    view! {
        <div class="stack-sm">
            {clamped
                .then(|| {
                    view! {
                        <div class="field">
                            <span>"Effective access"</span>
                            {move || summary(&value.get())}
                        </div>
                    }
                })}
            {mixed
                .then(|| {
                    Tone::Warn.notice(
                        "These grants cover different applications per permission. Changing the selection below applies it to every application permission.",
                    )
                })} <label class="field">
                <span>"Preset"</span>
                <select on:change={move |event| apply_preset(event_target_value(&event))}>
                    <option value="">"Choose a preset…"</option>
                    {Preset::ALL
                        .iter()
                        .filter(|preset| preset.permissions(true).any(|p| offered(&p)))
                        .map(|preset| {
                            view! { <option value={preset.as_str()}>{preset.as_str()}</option> }
                        })
                        .collect_view()}
                </select>
            </label>
            <div class="grant-permissions">
                {Permission::all()
                    .filter(offered)
                    .map(|permission| {
                        view! {
                            <label class="checkbox" title={permission.description()}>
                                {member_checkbox(permissions, permission)}
                                <code>{permission.as_str()}</code>
                                <span class="muted">{permission.description()}</span>
                            </label>
                        }
                    })
                    .collect_view()}
            </div>
            {checkbox(
                "Application permissions apply to every application, including future ones",
                everywhere,
            )} <Show when={move || !everywhere.get()}>
                <div class="grant-applications">
                    {move || {
                        rows.get()
                            .into_iter()
                            .map(|row| {
                                view! {
                                    <label class="checkbox">
                                        {member_checkbox(applications, row.application.id)}
                                        {row.application.name}
                                    </label>
                                }
                            })
                            .collect_view()
                    }}
                    {move || {
                        applications
                            .with(BTreeSet::is_empty)
                            .then(|| {
                                Tone::Warn.notice(
                                    "Select at least one application, or application permissions grant nothing.",
                                )
                            })
                    }}
                </div>
            </Show>
        </div>
    }
}
