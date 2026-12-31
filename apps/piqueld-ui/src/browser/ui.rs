//! Shared presentational primitives: icons, badges, notices, page chrome, dialogs, and inputs.
use super::format::{relative, timestamp};
use super::{Alive, BestEffort};
use crate::application::{Tab, slug};
use crate::state::ApplicationHealth;
use leptos::ev;
use leptos::prelude::*;
use leptos::wasm_bindgen::JsCast;
use leptos_router::components::A;
use piqueld_client::version::{Channel, Version};
use piqueld_client::{
    BuildState, OperationState, RouteName, TelemetryDestinationStatus, system::CheckState,
};
use std::collections::BTreeSet;

/// Inline stroke icons, drawn on a 24-unit grid.
#[derive(Clone, Copy)]
pub(super) enum Icon {
    /// Dashboard home.
    Home,
    /// Applications.
    Apps,
    /// Builds.
    Builds,
    /// Events.
    Events,
    /// Errors.
    Errors,
    /// The daemon's status.
    Daemon,
    /// Analytics.
    Analytics,
    /// Notifications.
    Notifications,
    /// Accounts.
    Accounts,
    /// AI agents.
    Agents,
    /// Settings.
    Settings,
    /// Signing out.
    LogOut,
    /// Adding something.
    Plus,
    /// A chevron pointing right, for a link into a page.
    ChevronRight,
    /// An arrow pointing left, for a link back.
    ArrowLeft,
    /// Searching a list.
    Search,
    /// Closing.
    Close,
    /// Editing.
    Pencil,
    /// Refreshing.
    Refresh,
    /// Downloading.
    Download,
    /// Previewing.
    Eye,
    /// Deploying.
    Rocket,
    /// An application.
    Package,
    /// Passkeys and signing in.
    Key,
    /// Copying to the clipboard.
    Copy,
    /// A branch, for previews.
    GitBranch,
    /// Restoring a deployment.
    Restore,
    /// Opening the navigation menu.
    Menu,
    /// GitHub's mark.
    GitHub,
    /// An article in the user guide.
    Book,
    /// A link opening on another site.
    ExternalLink,
}

impl Icon {
    /// The SVG children drawing the icon.
    const fn markup(self) -> &'static str {
        match self {
            Self::Home => {
                r#"<path d="m3 9 9-7 9 7v11a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/><path d="M9 22V12h6v10"/>"#
            }
            Self::Apps => {
                r#"<rect width="7" height="7" x="3" y="3" rx="1"/><rect width="7" height="7" x="14" y="3" rx="1"/><rect width="7" height="7" x="14" y="14" rx="1"/><rect width="7" height="7" x="3" y="14" rx="1"/>"#
            }
            Self::Builds => {
                r#"<path d="m15 12-8.5 8.5a2.12 2.12 0 1 1-3-3L12 9"/><path d="M17.64 15 22 10.64"/><path d="m20.91 11.7-1.25-1.25c-.6-.6-.93-1.4-.93-2.25v-.86L16.01 4.6a5.56 5.56 0 0 0-3.94-1.64H9l.92.82A6.18 6.18 0 0 1 12 8.4v1.56l2 2h2.47l2.26 1.91"/>"#
            }
            Self::Events => r#"<path d="M22 12h-4l-3 9L9 3l-3 9H2"/>"#,
            Self::Errors => {
                r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#
            }
            Self::Daemon => {
                r#"<rect width="20" height="8" x="2" y="2" rx="2"/><rect width="20" height="8" x="2" y="14" rx="2"/><path d="M6 6h.01"/><path d="M6 18h.01"/>"#
            }
            Self::Analytics => {
                r#"<path d="M3 3v18h18"/><path d="M18 17V9"/><path d="M13 17V5"/><path d="M8 17v-3"/>"#
            }
            Self::Notifications => {
                r#"<path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/>"#
            }
            Self::Accounts => {
                r#"<path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2"/><circle cx="9" cy="7" r="4"/><path d="M22 21v-2a4 4 0 0 0-3-3.87"/><path d="M16 3.13a4 4 0 0 1 0 7.75"/>"#
            }
            Self::Agents => {
                r#"<path d="M12 8V4H8"/><rect width="16" height="12" x="4" y="8" rx="2"/><path d="M2 14h2"/><path d="M20 14h2"/><path d="M15 13v2"/><path d="M9 13v2"/>"#
            }
            Self::Settings => {
                r#"<path d="M21 4h-7"/><path d="M10 4H3"/><path d="M21 12h-9"/><path d="M8 12H3"/><path d="M21 20h-5"/><path d="M12 20H3"/><path d="M14 2v4"/><path d="M8 10v4"/><path d="M16 18v4"/>"#
            }
            Self::LogOut => {
                r#"<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><path d="m16 17 5-5-5-5"/><path d="M21 12H9"/>"#
            }
            Self::Plus => r#"<path d="M5 12h14"/><path d="M12 5v14"/>"#,
            Self::ChevronRight => r#"<path d="m9 18 6-6-6-6"/>"#,
            Self::ArrowLeft => r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#,
            Self::Search => r#"<circle cx="10" cy="10" r="7"/><path d="m15 15 6 6"/>"#,
            Self::Close => r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#,
            Self::Pencil => {
                r#"<path d="M17 3a2.85 2.83 0 1 1 4 4L7.5 20.5 2 22l1.5-5.5Z"/><path d="m15 5 4 4"/>"#
            }
            Self::Refresh => {
                r#"<path d="M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16"/><path d="M8 16H3v5"/>"#
            }
            Self::Download => {
                r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="m7 10 5 5 5-5"/><path d="M12 15V3"/>"#
            }
            Self::Eye => {
                r#"<path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/>"#
            }
            Self::Rocket => {
                r#"<path d="M4.5 16.5c-1.5 1.26-2 5-2 5s3.74-.5 5-2c.71-.84.7-2.13-.09-2.91a2.18 2.18 0 0 0-2.91-.09z"/><path d="m12 15-3-3a22 22 0 0 1 2-3.95A12.88 12.88 0 0 1 22 2c0 2.72-.78 7.5-6 11a22.35 22.35 0 0 1-4 2z"/><path d="M9 12H4s.55-3.03 2-4c1.62-1.08 5 0 5 0"/><path d="M12 15v5s3.03-.55 4-2c1.08-1.62 0-5 0-5"/>"#
            }
            Self::Package => {
                r#"<path d="m7.5 4.27 9 5.15"/><path d="M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z"/><path d="m3.3 7 8.7 5 8.7-5"/><path d="M12 22V12"/>"#
            }
            Self::Key => {
                r#"<circle cx="7.5" cy="15.5" r="5.5"/><path d="m21 2-9.6 9.6"/><path d="m15.5 7.5 3 3L22 7l-3-3"/>"#
            }
            Self::Copy => {
                r#"<rect width="14" height="14" x="8" y="8" rx="2" ry="2"/><path d="M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2"/>"#
            }
            Self::GitBranch => {
                r#"<path d="M6 3v12"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"#
            }
            Self::Restore => {
                r#"<path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/>"#
            }
            Self::Menu => r#"<path d="M4 6h16"/><path d="M4 12h16"/><path d="M4 18h16"/>"#,
            Self::GitHub => {
                r#"<path fill="currentColor" stroke="none" d="M12 2C6.477 2 2 6.484 2 12.017c0 4.425 2.865 8.18 6.839 9.504.5.092.682-.217.682-.483 0-.237-.008-.868-.013-1.703-2.782.605-3.369-1.343-3.369-1.343-.454-1.158-1.11-1.466-1.11-1.466-.908-.62.069-.608.069-.608 1.003.07 1.53 1.032 1.53 1.032.892 1.53 2.341 1.088 2.91.832.092-.647.35-1.088.636-1.338-2.22-.253-4.555-1.113-4.555-4.951 0-1.093.39-1.988 1.029-2.688-.103-.253-.446-1.272.098-2.65 0 0 .84-.27 2.75 1.026A9.564 9.564 0 0 1 12 6.844a9.59 9.59 0 0 1 2.504.337c1.909-1.296 2.747-1.027 2.747-1.027.546 1.379.202 2.398.1 2.651.64.7 1.028 1.595 1.028 2.688 0 3.848-2.339 4.695-4.566 4.943.359.309.678.92.678 1.855 0 1.338-.012 2.419-.012 2.747 0 .268.18.58.688.482A10.02 10.02 0 0 0 22 12.017C22 6.484 17.522 2 12 2Z"/>"#
            }
            Self::Book => r#"<path d="M12 6Q7 3 2 5v14q5-2 10 1 5-3 10-1V5q-5-2-10 1v14"/>"#,
            Self::ExternalLink => {
                r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#
            }
        }
    }

    /// Inline SVG of the icon, sized by CSS and hidden from assistive technology.
    pub(super) fn view(self) -> AnyView {
        view! {
            <svg
                class="icon"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width="2"
                stroke-linecap="round"
                stroke-linejoin="round"
                aria-hidden="true"
                inner_html={self.markup()}
            ></svg>
        }
        .into_any()
    }
}

/// The piqueld logo: its mark, the dashboard's favicon, and its name. The mark
/// is decorative; the name labels it.
pub(super) fn logo() -> AnyView {
    view! {
        <span
            class="brand-mark"
            aria-hidden="true"
            inner_html={include_str!("../../assets/favicon.svg")}
        ></span>
        "piqueld"
    }
    .into_any()
}

/// A small button copying `text` to the clipboard, labelled `label` for
/// assistive technology, that says "Copied" once it did. Browsers expose no
/// clipboard on plain HTTP origins, so there it renders nothing and the text
/// is only selectable.
pub(super) fn copy_button(label: &'static str, text: String) -> AnyView {
    if window().navigator().clipboard().is_undefined() {
        return ().into_any();
    }
    let copied = RwSignal::new(false);
    let copy = move |_| {
        let text = text.clone();
        leptos::task::spawn_local(async move {
            let written = window().navigator().clipboard().write_text(&text);
            if wasm_bindgen_futures::JsFuture::from(written).await.is_ok() {
                copied.set(true);
            }
        });
    };
    view! {
        <button type="button" class="btn btn-sm" aria-label={label} title={label} on:click={copy}>
            {Icon::Copy.view()}
            {move || if copied.get() { "Copied" } else { "Copy" }}
        </button>
    }
    .into_any()
}

/// A one-time secret to copy, kept outside live regions so assistive
/// technology announces only the notice about it, never the secret itself.
/// **Done** clears `secret`, removing it from the page.
pub(super) fn one_time_secret(
    label: &'static str,
    secret: RwSignal<Option<String>>,
) -> impl IntoView {
    move || {
        secret.get().map(|value| {
            view! {
                <div class="stack-sm">
                    <pre class="secret-box">{value.clone()}</pre>
                    <div class="btn-group">
                        {copy_button(label, value)}
                        <button
                            type="button"
                            class="btn btn-sm btn-ghost"
                            on:click={move |_| secret.set(None)}
                        >
                            "Done"
                        </button>
                    </div>
                </div>
            }
        })
    }
}

/// Semantic colour used by badges, notices, and status cards.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Tone {
    /// Success or health.
    Ok,
    /// A warning.
    Warn,
    /// A failure.
    Bad,
    /// Work in progress.
    Pending,
    /// Information.
    Info,
    /// No state to report.
    Neutral,
}

impl From<CheckState> for Tone {
    /// The tone a checked feature's state shows in.
    fn from(state: CheckState) -> Self {
        match state {
            CheckState::Ready => Self::Ok,
            CheckState::Pending => Self::Pending,
            CheckState::Degraded => Self::Warn,
            CheckState::Blocked => Self::Bad,
            CheckState::Disabled | CheckState::Unconfigured => Self::Neutral,
        }
    }
}

impl Tone {
    /// The `data-tone` attribute value CSS colours by.
    pub(super) const fn attr(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Bad => "bad",
            Self::Pending => "pending",
            Self::Info => "info",
            Self::Neutral => "neutral",
        }
    }
}

impl ApplicationHealth {
    /// Tone of the health's badge.
    pub(super) const fn tone(self) -> Tone {
        match self {
            Self::Converged => Tone::Ok,
            Self::Degraded => Tone::Warn,
            Self::Failed => Tone::Bad,
            Self::Pending => Tone::Pending,
            Self::NotDeployed | Self::Stopped => Tone::Neutral,
        }
    }
}

impl Tone {
    /// Small pill in this tone with a status `label`, shown in sentence case:
    /// its first letter in upper case, the rest as written.
    pub(super) fn badge(self, label: impl Into<String>) -> AnyView {
        let label = sentence_case(&label.into());
        view! {
            <span class="badge" data-tone={self.attr()}>
                {label}
            </span>
        }
        .into_any()
    }

    /// Small pill in this tone with a machine-readable `code`, such as an error
    /// code, kept as written.
    pub(super) fn code_badge(self, code: impl Into<String>) -> AnyView {
        view! {
            <span class="badge badge-code" data-tone={self.attr()}>
                {code.into()}
            </span>
        }
        .into_any()
    }
}

/// The tone of how export to a telemetry collector is going.
pub(super) const fn telemetry_tone(destination: &TelemetryDestinationStatus) -> Tone {
    match (
        destination.failing,
        destination.connected,
        destination.last_success_ms,
    ) {
        (true, _, _) => Tone::Bad,
        (false, true, _) => Tone::Ok,
        (false, false, Some(_)) => Tone::Warn,
        (false, false, None) => Tone::Pending,
    }
}

/// Badge of how export to a telemetry collector is going.
pub(super) fn telemetry_badge(destination: &TelemetryDestinationStatus) -> AnyView {
    telemetry_tone(destination).badge(destination.state())
}

impl ApplicationHealth {
    /// Badge of an application's or environment's health.
    pub(super) fn badge(self) -> AnyView {
        self.tone().badge(self.label())
    }
}

/// Badge of an operation's state; running ones pulse.
pub(super) fn operation_badge(state: OperationState) -> AnyView {
    let tone = match state {
        OperationState::Requested => Tone::Pending,
        OperationState::Running => Tone::Info,
        OperationState::Succeeded => Tone::Ok,
        OperationState::Failed => Tone::Bad,
        OperationState::Cancelled | OperationState::Superseded => Tone::Neutral,
    };
    tone.badge(state.as_str())
}

/// Badge of a build's state; running ones pulse.
pub(super) fn build_badge(state: BuildState) -> AnyView {
    let (tone, label) = match state {
        BuildState::Running => (Tone::Info, "running"),
        BuildState::Succeeded => (Tone::Ok, "succeeded"),
        BuildState::Failed => (Tone::Bad, "failed"),
        BuildState::Interrupted => (Tone::Neutral, "interrupted"),
    };
    tone.badge(label)
}

/// A route's name, or a dash when it has none.
pub(super) fn route_name(name: Option<RouteName>) -> AnyView {
    code_or(name.map(|name| name.to_string()), "—")
}

/// `value` as code, or the muted `missing` text without one.
pub(super) fn code_or(value: Option<String>, missing: &'static str) -> AnyView {
    value.map_or_else(
        || view! { <span class="muted">{missing}</span> }.into_any(),
        |value| view! { <code>{value}</code> }.into_any(),
    )
}

impl Tone {
    /// Inline message box. Failures are announced assertively; everything else politely.
    pub(super) fn notice(self, content: impl IntoView) -> AnyView {
        let role = if self == Tone::Bad { "alert" } else { "status" };
        view! {
            <div class="notice" data-tone={self.attr()} role={role}>
                {content}
            </div>
        }
        .into_any()
    }
}

/// Stat tile with a label, a large value, and an optional footnote.
pub(super) fn metric(
    label: &'static str,
    value: impl IntoView,
    detail: Option<impl IntoView>,
) -> AnyView {
    view! {
        <div class="metric">
            <span>{label}</span>
            <strong>{value}</strong>
            {detail.map(|detail| view! { <small>{detail}</small> })}
        </div>
    }
    .into_any()
}

/// Ghost "Remove" button for one row of an editable list.
pub(super) fn remove_button(remove: impl Fn() + 'static) -> AnyView {
    view! {
        <button type="button" class="btn btn-ghost" on:click={move |_| remove()}>
            "Remove"
        </button>
    }
    .into_any()
}

/// Labelled checkbox bound to `value`.
pub(super) fn checkbox(label: impl IntoView + 'static, value: RwSignal<bool>) -> AnyView {
    view! {
        <label class="checkbox">
            <input
                type="checkbox"
                prop:checked={move || value.get()}
                on:change={move |e| value.set(event_target_checked(&e))}
            />
            {label}
        </label>
    }
    .into_any()
}

/// Checkbox input showing whether `set` holds `item`, adding or removing it
/// when toggled; callers label it.
pub(super) fn member_checkbox<T: Ord + Clone + Send + Sync + 'static>(
    set: RwSignal<BTreeSet<T>>,
    item: T,
) -> AnyView {
    let checked = item.clone();
    view! {
        <input
            type="checkbox"
            prop:checked={move || set.with(|set| set.contains(&checked))}
            on:change={move |event| {
                let item = item.clone();
                if event_target_checked(&event) {
                    set.update(|set| {
                        set.insert(item);
                    });
                } else {
                    set.update(|set| {
                        set.remove(&item);
                    });
                }
            }}
        />
    }
    .into_any()
}

/// Small `label`led button adding a row to an editable list.
pub(super) fn add_button(label: &'static str, add: impl Fn() + 'static) -> AnyView {
    limited_add_button(label, || false, add)
}

/// `add_button` for a list of bounded length, disabled once `full`.
pub(super) fn limited_add_button(
    label: &'static str,
    full: impl Fn() -> bool + Send + Sync + 'static,
    add: impl Fn() + 'static,
) -> AnyView {
    view! {
        <button type="button" class="btn btn-sm" disabled={full} on:click={move |_| add()}>
            {Icon::Plus.view()}
            {label}
        </button>
    }
    .into_any()
}

/// "Load older …" button of a paginated list, shown while `cursor` names a
/// next page and disabled while `loading`.
pub(super) fn load_older(
    label: &'static str,
    cursor: RwSignal<Option<String>>,
    loading: RwSignal<bool>,
    load: impl Fn() + Clone + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        <Show when={move || cursor.get().is_some()}>
            <div class="btn-group">
                <button
                    type="button"
                    class="btn"
                    disabled={move || loading.get()}
                    on:click={
                        let load = load.clone();
                        move |_| load()
                    }
                >
                    {label}
                </button>
            </div>
        </Show>
    }
}

/// The toggle of an expandable record (`.expander`): a chevron, then
/// `summary`, opening and closing `opened`.
pub(super) fn expander_summary(
    opened: RwSignal<bool>,
    summary: impl IntoView + 'static,
) -> AnyView {
    view! {
        <button
            type="button"
            class="expander-summary"
            aria-expanded={move || opened.get().to_string()}
            on:click={move |_| opened.update(|value| *value = !*value)}
        >
            <span class="chevron" aria-hidden="true">
                {Icon::ChevronRight.view()}
            </span>
            {summary}
        </button>
    }
    .into_any()
}

/// Placeholder for a list or section without content.
pub(super) fn empty(message: impl Into<String>) -> AnyView {
    view! { <p class="empty">{message.into()}</p> }.into_any()
}

/// Prose whose `` `code` `` spans show as code, such as a setting's
/// description.
pub(super) fn prose(text: &str) -> AnyView {
    text.split('`')
        .enumerate()
        .map(|(index, part)| {
            if index % 2 == 1 {
                view! { <code>{part.to_owned()}</code> }.into_any()
            } else {
                part.to_owned().into_any()
            }
        })
        .collect_view()
        .into_any()
}

/// Placeholder for a list or section whose content is still being read,
/// announced politely to assistive technology.
pub(super) fn loading(message: impl Into<String>) -> AnyView {
    view! {
        <p class="empty loading" role="status" aria-live="polite">
            <span class="spinner" aria-hidden="true"></span>
            {message.into()}
        </p>
    }
    .into_any()
}

/// A loaded resource: `pending` until it loads, then `show` of its value. A
/// failed load shows its error, and a failed refetch keeps showing the last
/// value under its error, marked stale. A failed load that finishes while an
/// update or restart stops the daemon shows the last value, or `pending`
/// before there is one, until the next load finishes.
pub(super) fn loaded<T: Clone + Send + Sync + 'static>(
    data: LocalResource<Result<T, String>>,
    pending: &'static str,
    show: impl Fn(T) -> AnyView + Send + Sync + 'static,
) -> impl Fn() -> AnyView + Send + Sync + 'static {
    let last = StoredValue::new(None::<T>);
    let updating = use_context::<super::DashboardContext>().map(|context| context.signals.updating);
    let stopped = move || updating.is_some_and(|updating| updating.get());
    let masked = RwSignal::new(false);
    Effect::new(move |_| {
        data.track();
        masked.set(updating.is_some_and(|updating| updating.get_untracked()));
    });
    move || match data.get() {
        None => loading(pending),
        Some(Ok(value)) => {
            last.set_value(Some(value.clone()));
            show(value)
        }
        Some(Err(error)) => match (last.get_value(), stopped() || masked.get()) {
            (None, true) => loading(pending),
            (None, false) => Tone::Bad.notice(error),
            (Some(value), true) => show(value),
            (Some(value), false) => view! {
                <div class="stack-sm mb-md">
                    {Tone::Bad.notice(view! {
                            <strong>"Refresh failed"</strong>
                            {error}
                        })} {Tone::Warn.notice(STALE)}
                </div>
                {show(value)}
            }
            .into_any(),
        },
    }
}

/// Says that the shown data is from an earlier load.
pub(super) const STALE: &str = "Showing the last successful view; the latest refresh failed.";

/// Definition list of `(term, description)` pairs.
pub(super) fn key_values<K: IntoView + 'static, V: IntoView + 'static>(
    pairs: impl IntoIterator<Item = (K, V)>,
) -> AnyView {
    view! {
        <dl class="kv">
            {pairs
                .into_iter()
                .map(|(key, value)| {
                    view! {
                        <dt>{key}</dt>
                        <dd>{value}</dd>
                    }
                })
                .collect_view()}
        </dl>
    }
    .into_any()
}

/// The breadcrumb of a page, from its list at `href`, named `list`, to
/// `page`.
pub(super) fn breadcrumb(
    href: &'static str,
    list: &'static str,
    page: impl IntoView + 'static,
) -> AnyView {
    view! {
        <nav class="breadcrumb" aria-label="Breadcrumb">
            <A href={href}>{list}</A>
            {Icon::ChevronRight.view()}
            <span>{page}</span>
        </nav>
    }
    .into_any()
}

/// Relative age with the full local timestamp on hover.
pub(super) fn when(milliseconds: i64) -> AnyView {
    view! { <time title={timestamp(milliseconds)}>{relative(milliseconds)}</time> }.into_any()
}

/// `text` with its first letter in upper case, the rest as written.
pub(super) fn sentence_case(text: &str) -> String {
    let mut rest = text.chars();
    rest.next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(rest)
        .collect()
}

/// The address of `page` of the user guide, such as `operations/settings`.
fn guide_url(page: &str, version: Option<&Version>) -> String {
    let edition = version
        .and_then(|version| {
            let channel = Channel::parse(version.channel.as_deref()?)?;
            Some(match channel {
                Channel::Stable => format!("v{}/", version.number),
                Channel::Nightly => "nightly/".to_owned(),
            })
        })
        .unwrap_or_default();
    format!("https://docs.piqueld.dev/{edition}user/{page}.html")
}

/// Opens a page of the user guide in a new tab.
pub(super) fn guide(page: &'static str, label: &'static str) -> AnyView {
    let system = use_context::<super::DashboardContext>().map(|context| context.signals.system);
    let href = move || {
        system.map_or_else(
            || guide_url(page, None),
            |system| {
                system.with(|status| {
                    guide_url(page, status.as_ref().and_then(|s| s.version.as_ref()))
                })
            },
        )
    };
    view! {
        <a class="guide" href=href target="_blank" rel="noreferrer">
            {Icon::Book.view()} {label}
        </a>
    }
    .into_any()
}

/// Explains a nearby control on hover, focus or tap. Escape dismisses the tip.
pub(super) fn help(label: &str, description: impl IntoView + 'static) -> AnyView {
    let id = format!("help-{}", next_id());
    let visible = RwSignal::new(false);
    let pinned = RwSignal::new(false);
    let button = NodeRef::<leptos::html::Button>::new();
    let above = RwSignal::new(false);
    let dismiss = move || {
        visible.set(false);
        pinned.set(false);
    };
    Effect::new(move |_| {
        if visible.get() {
            if let (Some(button), Some(root)) = (button.get(), document().document_element()) {
                above.set(
                    button.get_bounding_client_rect().top() > f64::from(root.client_height()) / 2.0,
                );
            }
            let listener = window_event_listener(ev::keydown, move |event| {
                if event.key() == "Escape" {
                    event.prevent_default();
                    dismiss();
                }
            });
            on_cleanup(move || listener.remove());
        }
    });
    view! {
        <span class="help"
            on:mouseenter={move |_| visible.set(true)}
            on:mouseleave={move |_| dismiss()}
        >
            <button type="button" node_ref={button} aria-label={format!("About {label}")} aria-describedby={id.clone()}
                on:focus={move |_| visible.set(true)}
                on:blur={move |_| dismiss()}
                on:click={move |_| {
                    if pinned.get_untracked() {
                        dismiss();
                    } else {
                        pinned.set(true);
                        visible.set(true);
                    }
                }}
            >"?"</button>
            <span class="help-body" class:above={above} role="tooltip" id={id} hidden={move || !visible.get()}>
                {description}
            </span>
        </span>
    }.into_any()
}

/// Opens a case-insensitive filter and clears it when dismissed.
#[component]
pub(super) fn Search(
    /// Name of the search button and field.
    label: &'static str,
    /// What can be searched.
    hint: &'static str,
    /// Normalized text used to filter the list.
    query: RwSignal<String>,
) -> impl IntoView {
    let opened = RwSignal::new(false);
    let button = NodeRef::<leptos::html::Button>::new();
    let input = NodeRef::<leptos::html::Input>::new();
    let alive = StoredValue::new(Alive::new());
    Effect::new(move |_| {
        if let Some(field) = input.get() {
            focus(&field);
        }
    });
    let close = move || {
        query.set(String::new());
        opened.set(false);
        alive.with_value(|alive| {
            alive.animation_frame(move || {
                if let Some(button) = button.get_untracked() {
                    focus(&button);
                }
            });
        });
    };
    view! {
        <button type="button" class="btn" node_ref={button}
            hidden={move || opened.get()} on:click={move |_| opened.set(true)}
        >
            {Icon::Search.view()} {label}
        </button>
        <Show when={move || opened.get()}>
            <div class="list-search field">
                <input type="search" aria-label={label} placeholder={hint} node_ref={input}
                    on:input={move |ev| query.set(event_target_value(&ev).trim().to_lowercase())}
                    on:keydown={move |event| {
                        if event.key() == "Escape" {
                            event.prevent_default();
                            close();
                        }
                    }}
                />
                <button type="button" class="btn btn-icon btn-ghost" aria-label="Close search"
                    on:click={move |_| close()}>{Icon::Close.view()}</button>
            </div>
        </Show>
    }
}

/// Page title with an optional description and right-aligned actions.
#[component]
pub(super) fn PageHeader(
    /// The page's title.
    #[prop(into)]
    title: String,
    /// A line below the title saying what the page is for.
    #[prop(optional, into)]
    description: Option<String>,
    /// Actions shown to the right of the title.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView {
    view! {
        <header class="page-header">
            <div>
                <h1>{title}</h1>
                {description.map(|text| view! { <p>{text}</p> })}
            </div>
            {children.map(|children| view! { <div class="page-actions">{children()}</div> })}
        </header>
    }
}

/// Labelled text input bound to the part of `state` that `read` and `write`
/// select.
pub(super) fn text_input<T: Send + Sync + 'static>(
    label: &'static str,
    state: RwSignal<T>,
    read: impl Fn(&T) -> String + Copy + Send + Sync + 'static,
    write: impl Fn(&mut T, String) + Copy + 'static,
) -> AnyView {
    view! {
        <label class="field">
            <span>{label}</span>
            <input
                type="text"
                prop:value={move || state.with(read)}
                on:input={move |event| state.update(|v| write(v, event_target_value(&event)))}
            />
        </label>
    }
    .into_any()
}

/// A `.status-list` row for one component: its `name`, a `tone`d `label` and
/// a `summary`. With `details`, the row opens to show them.
pub(super) fn status_row(
    name: impl Into<String>,
    tone: impl Into<Tone>,
    label: impl Into<String>,
    summary: impl IntoView + 'static,
    details: Option<AnyView>,
) -> AnyView {
    let (name, tone) = (name.into(), tone.into());
    let head = view! {
        <strong>{name}</strong>
        {tone.badge(label)}
        <span class="status-summary">{summary}</span>
    };
    match details {
        Some(details) => view! {
            <li>
                <details class="status-more">
                    <summary>
                        <span class="status-row" data-tone={tone.attr()}>
                            {head}
                            <span class="chevron" aria-hidden="true">
                                {Icon::ChevronRight.view()}
                            </span>
                        </span>
                    </summary>
                    <div class="status-details">{details}</div>
                </details>
            </li>
        }
        .into_any(),
        None => view! {
            <li class="status-row" data-tone={tone.attr()}>
                {head}
            </li>
        }
        .into_any(),
    }
}

/// Labelled text input bound to a whole string signal.
pub(super) fn text_field(label: &'static str, value: RwSignal<String>) -> AnyView {
    text_input(label, value, String::clone, |value, input| *value = input)
}

/// Labelled password input for a secret, bound to a whole string signal.
#[component]
pub(super) fn SecretField(
    /// The field's label.
    label: &'static str,
    /// The secret, as typed.
    value: RwSignal<String>,
    /// What the empty field shows.
    #[prop(optional, into)]
    placeholder: Option<Signal<&'static str>>,
) -> impl IntoView {
    view! {
        <label class="field">
            <span>{label}</span>
            <input
                type="password"
                autocomplete="off"
                placeholder={placeholder}
                prop:value={move || value.get()}
                on:input={move |event| value.set(event_target_value(&event))}
            />
        </label>
    }
}

/// Text area for keys or headers, one a line, bound to a whole string
/// signal. The caller labels it.
#[component]
pub(super) fn LinesInput(
    /// The lines, as typed.
    value: RwSignal<String>,
    /// What the empty field shows.
    #[prop(into)]
    placeholder: Signal<&'static str>,
    /// Whether it can't be edited.
    #[prop(optional, into)]
    disabled: Signal<bool>,
) -> impl IntoView {
    view! {
        <textarea
            autocomplete="off"
            spellcheck="false"
            rows="3"
            placeholder={move || placeholder.get()}
            disabled={move || disabled.get()}
            prop:value={move || value.get()}
            on:input={move |event| value.set(event_target_value(&event))}
        ></textarea>
    }
}

/// A button of a `.segmented` radio group, choosing `choice` as `value`.
/// Every button of a group shares its `name`.
pub(super) fn segment<T: Copy + PartialEq + Send + Sync + 'static>(
    name: &'static str,
    label: &'static str,
    value: RwSignal<T>,
    choice: T,
) -> impl IntoView {
    view! {
        <label>
            <input
                type="radio"
                name={name}
                prop:checked={move || value.get() == choice}
                on:change={move |_| value.set(choice)}
            />
            {label}
        </label>
    }
}

/// A card of an `.address-choices` radio group: `title`, with a note below
/// saying what choosing it means. Every card of a group shares its `name`.
#[component]
pub(super) fn ChoiceCard(
    /// The radio group's name.
    name: &'static str,
    /// What the card chooses.
    title: &'static str,
    /// Whether it is chosen.
    #[prop(into)]
    checked: Signal<bool>,
    /// Chooses it.
    choose: impl Fn() + 'static,
    /// Whether it can't be chosen.
    #[prop(optional, into)]
    disabled: Signal<bool>,
    /// The note.
    children: Children,
) -> impl IntoView {
    view! {
        <label class="address-choice">
            <span class="address-choice-head">
                <input
                    type="radio"
                    name={name}
                    disabled={move || disabled.get()}
                    prop:checked={move || checked.get()}
                    on:change={move |_| choose()}
                />
                {title}
            </span>
            <span class="address-choice-note">{children()}</span>
        </label>
    }
}

/// Labelled input for a number of days from 1, to `max` if any, bound to
/// its text.
pub(super) fn days_field(
    label: impl Into<String>,
    days: RwSignal<String>,
    max: Option<u32>,
) -> impl IntoView {
    view! {
        <label class="field">
            <span>{label.into()}</span>
            <input
                type="number"
                min="1"
                max={max}
                prop:value={days}
                on:input={move |event| days.set(event_target_value(&event))}
            />
        </label>
    }
}

/// Says the configuration file sets the value before it, when `pinned`.
pub(super) fn set_by_file(pinned: bool) -> impl IntoView {
    pinned.then(|| view! { <span class="muted">" (set by the configuration file)"</span> })
}

/// Moves the focus to `element`, when it is one that takes it.
pub(super) fn focus(element: &web_sys::Element) {
    if let Some(element) = element.dyn_ref::<web_sys::HtmlElement>() {
        element.focus().best_effort();
    }
}

/// Native dialogs contain focus and restore it on close. Opening focuses the first
/// input, select or text area, skipping checkboxes, radio buttons and inline selects. If none
/// matches, the browser chooses the focus. Busy dialogs stay open on Escape.
/// Session recovery suspends the dialog without discarding its contents.
#[component]
pub(super) fn Modal(
    /// The dialog's title.
    #[prop(into)]
    title: Signal<&'static str>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Whether a request is in flight, which keeps the dialog from closing.
    #[prop(default = Signal::derive(|| false), into)]
    busy: Signal<bool>,
    /// Called when the dialog closes.
    #[prop(optional, into)]
    on_close: Option<Callback<()>>,
    /// Whether to show the dialog wider.
    #[prop(optional)]
    wide: bool,
    /// Makes it an `alertdialog`, described by the element with this ID: a
    /// question that interrupts what the user was doing.
    #[prop(optional)]
    alert: Option<&'static str>,
    /// The dialog's content.
    children: Children,
) -> impl IntoView {
    let dialog = NodeRef::<leptos::html::Dialog>::new();
    let expired = super::auth::expired();
    let heading = format!("dialog-{}-{}", next_id(), slug(title.get_untracked()));
    let labelled_by = heading.clone();
    Effect::new(move |_| {
        if let Some(dialog) = dialog.get() {
            if opened.get() && !expired.get() {
                if let Err(error) = dialog.show_modal() {
                    leptos::logging::error!("Could not open dialog: {error:?}");
                }
                if let Ok(Some(field)) = dialog.query_selector(
                    ".modal-body input:not([type=checkbox]):not([type=radio]), .modal-body select:not(.inline-select), .modal-body textarea",
                ) {
                    focus(&field);
                }
            } else {
                dialog.close();
            }
        }
    });
    let close = move || {
        if !busy.get_untracked() {
            opened.set(false);
            if let Some(on_close) = on_close {
                on_close.run(());
            }
        }
    };
    view! {
        <dialog
            class="modal"
            class:modal-wide={wide}
            closedby={move || busy.get().then_some("none")}
            on:keydown={move |event| {
                if busy.get_untracked() && event.key() == "Escape" {
                    event.prevent_default();
                }
            }}
            node_ref={dialog}
            role={alert.map(|_| "alertdialog")}
            aria-labelledby={labelled_by}
            aria-describedby={alert}
            on:cancel={move |event: web_sys::Event| {
                event.prevent_default();
                close();
            }}
        >
            <header>
                <h2 id={heading}>{move || title.get()}</h2>
                <button
                    type="button"
                    class="btn btn-ghost btn-icon"
                    aria-label="Close dialog"
                    disabled={move || busy.get()}
                    on:click={move |_| close()}
                >
                    {Icon::Close.view()}
                </button>
            </header>
            <div class="modal-body">{children()}</div>
        </dialog>
    }
}

/// The question [`ConfirmationDialog`] shows: the action, which titles it and
/// names its button, why it needs confirming, and what runs once confirmed.
/// [`Confirmation::provide`] makes it the context [`confirm`] asks through.
#[derive(Clone, Copy)]
pub(super) struct Confirmation {
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// The action asked about, such as "Delete preview".
    action: RwSignal<&'static str>,
    /// Why the action needs confirming.
    message: RwSignal<String>,
    /// What runs once confirmed; `None` once answered.
    then: StoredValue<Option<Box<dyn FnOnce()>>, LocalStorage>,
}

impl Confirmation {
    /// Provides the dashboard's confirmation as context; mount one
    /// [`ConfirmationDialog`] under it.
    pub(super) fn provide() {
        provide_context(Self {
            opened: RwSignal::new(false),
            action: RwSignal::new(""),
            message: RwSignal::new(String::new()),
            then: StoredValue::new_local(None),
        });
    }

    /// Opens the dialog asking whether to `action`. `then` runs in the
    /// asking owner, so it reads the same context, even if a re-render
    /// cleaned that owner up meanwhile: cleanup keeps an owner's parents
    /// and their context. [`ConfirmationDialog`] drops the question when
    /// the route changes.
    fn ask(self, action: &'static str, message: String, then: impl FnOnce() + 'static) {
        let owner = Owner::current();
        self.action.set(action);
        self.message.set(message);
        self.then.set_value(Some(Box::new(move || match owner {
            Some(owner) => owner.with(then),
            None => then(),
        })));
        self.opened.set(true);
    }

    /// Whether a question is open, waiting for an answer.
    pub(super) fn is_open(self) -> bool {
        self.opened.get_untracked()
    }

    /// Closes the dialog without running the pending action.
    fn cancel(self) {
        self.opened.set(false);
        self.then.set_value(None);
    }

    /// Closes the dialog and runs the pending action.
    fn accept(self) {
        self.opened.set(false);
        if let Some(then) = self.then.try_update_value(Option::take).flatten() {
            then();
        }
    }
}

/// Asks the user, in the [`ConfirmationDialog`], whether to `action`, such
/// as "Delete preview", explaining what happens in `message`. Runs `then`
/// once they confirm, and nothing when they cancel or the route changes.
pub(super) fn confirm(
    action: &'static str,
    message: impl Into<String>,
    then: impl FnOnce() + 'static,
) {
    expect_context::<Confirmation>().ask(action, message.into(), then);
}

/// [`confirm`] when `ask`, else runs `then` at once.
pub(super) fn confirm_if(
    ask: bool,
    action: &'static str,
    message: impl Into<String>,
    then: impl FnOnce() + 'static,
) {
    if ask {
        confirm(action, message, then);
    } else {
        then();
    }
}

/// The dashboard's one confirmation dialog, which [`confirm`] opens. Mount
/// it once, inside the router and under [`Confirmation::provide`]: a
/// question is dropped when the path changes, as its page is gone. Its
/// confirm button is never focused first, so Enter alone doesn't confirm.
#[component]
pub(super) fn ConfirmationDialog() -> impl IntoView {
    const MESSAGE: &str = "confirmation-message";
    let confirmation = expect_context::<Confirmation>();
    let path = leptos_router::hooks::use_location().pathname;
    Effect::new(move |previous: Option<String>| {
        let path = path.get();
        if previous.is_some_and(|previous| previous != path) {
            confirmation.cancel();
        }
        path
    });
    view! {
        <Modal
            title={confirmation.action}
            opened={confirmation.opened}
            on_close={Callback::new(move |()| confirmation.cancel())}
            alert={MESSAGE}
        >
            <p id={MESSAGE}>{move || confirmation.message.get()}</p>
            <div class="form-actions">
                <button type="button" class="btn btn-ghost" on:click={move |_| confirmation.cancel()}>
                    "Cancel"
                </button>
                <button
                    type="button"
                    class="btn btn-danger"
                    on:click={move |_| confirmation.accept()}
                >
                    {move || confirmation.action.get()}
                </button>
            </div>
        </Modal>
    }
}

/// A dialog holding one form: its fields, the `error` of the last attempt,
/// and a `submit` button. Submitting runs `on_submit`; the fields are
/// disabled while `busy`, and closing is left to the caller once the
/// submission went through.
#[component]
pub(super) fn FormModal(
    /// The dialog's title.
    #[prop(into)]
    title: Signal<&'static str>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Whether a submission is in flight, which disables the fields.
    #[prop(into)]
    busy: Signal<bool>,
    /// The last submission's error; `None` when there is none.
    #[prop(into)]
    error: Signal<Option<String>>,
    /// The submit button's label.
    #[prop(into)]
    submit: Signal<&'static str>,
    /// Called when the form is submitted.
    on_submit: Callback<()>,
    /// Whether to show the dialog wider.
    #[prop(optional)]
    wide: bool,
    /// The form's fields.
    children: Children,
) -> impl IntoView {
    view! {
        <Modal title={title} opened={opened} busy={busy} wide={wide}>
            <form
                class="stack-sm"
                novalidate
                on:submit={move |event| {
                    event.prevent_default();
                    on_submit.run(());
                }}
            >
                <fieldset class="stack-sm" disabled={move || busy.get()}>
                    {children()}
                </fieldset>
                {move || error.get().map(|error| Tone::Bad.notice(error))}
                <div class="form-actions">
                    <button type="submit" class="btn btn-primary" disabled={move || busy.get()}>
                        {move || submit.get()}
                    </button>
                </div>
            </form>
        </Modal>
    }
}

/// The buttons of a row edited in a dialog: **Edit**, opening it, and
/// **Remove**, both off while `disabled`.
pub(super) fn row_actions(
    disabled: impl Fn() -> bool + Copy + Send + Sync + 'static,
    edit: impl Fn() + 'static,
    remove: impl Fn() + 'static,
) -> AnyView {
    view! {
        <span class="btn-group">
            <button type="button" class="btn btn-sm" disabled={disabled} on:click={move |_| edit()}>
                {Icon::Pencil.view()}
                "Edit"
            </button>
            <button
                type="button"
                class="btn btn-sm btn-ghost"
                disabled={disabled}
                on:click={move |_| remove()}
            >
                "Remove"
            </button>
        </span>
    }
    .into_any()
}

/// A row's detail line. The row cuts a long line short, so its title holds
/// `text` whole.
pub(super) fn row_detail(text: String) -> AnyView {
    let whole = text.clone();
    view! { <small title={whole}>{text}</small> }.into_any()
}

/// A row of tabs and the panels they show, keyed so each tab labels its
/// panel for assistive technology. `selected` holds the shown tab, so pages
/// can switch tabs themselves. Panels stay in the document while another tab
/// is shown, so their forms keep their edits.
#[derive(Clone, Copy)]
pub(super) struct TabSet {
    /// Names the tab set for assistive technology.
    label: &'static str,
    /// Tells this set's element IDs from another set's with the same label,
    /// such as one per deployment.
    id: u32,
    /// The shown tab.
    pub(super) selected: RwSignal<Tab>,
}

impl TabSet {
    /// A tab set named `label`, whose shown tab is `selected`.
    pub(super) fn new(label: &'static str, selected: RwSignal<Tab>) -> Self {
        Self {
            label,
            id: next_id(),
            selected,
        }
    }

    /// Element ID of `tab`'s button.
    fn tab_id(self, tab: Tab) -> String {
        format!("tab-{}-{}-{}", self.id, slug(self.label), slug(tab.title()))
    }

    /// Element ID of `tab`'s panel.
    fn panel_id(self, tab: Tab) -> String {
        format!(
            "panel-{}-{}-{}",
            self.id,
            slug(self.label),
            slug(tab.title())
        )
    }

    /// The tab list offering `options`; the shown tab is marked selected.
    /// Tabs `hidden` holds for are not offered, and the first tab replaces
    /// one selected anyway, e.g. by a link. Left and Right move between the
    /// offered tabs from the keyboard.
    pub(super) fn bar(
        self,
        options: &'static [Tab],
        hidden: Option<Callback<Tab, bool>>,
    ) -> AnyView {
        let selected = self.selected;
        let is_hidden = move |tab: Tab| hidden.is_some_and(|hidden| hidden.run(tab));
        let reveal = move || {
            if is_hidden(selected.get()) {
                selected.set(options[0]);
            }
        };
        untrack(reveal);
        Effect::new(move |_| reveal());
        let step = move |forward: bool| {
            let offered = options
                .iter()
                .copied()
                .filter(|tab| !is_hidden(*tab))
                .collect::<Vec<_>>();
            let Some(index) = offered
                .iter()
                .position(|tab| *tab == selected.get_untracked())
            else {
                return;
            };
            let next = if forward {
                (index + 1) % offered.len()
            } else {
                (index + offered.len() - 1) % offered.len()
            };
            selected.set(offered[next]);
            if let Some(button) = document().get_element_by_id(&self.tab_id(offered[next])) {
                focus(&button);
            }
        };
        view! {
            <div
                class="tabs"
                role="tablist"
                aria-label={self.label}
                on:keydown={move |event: web_sys::KeyboardEvent| {
                    let forward = match event.key().as_str() {
                        "ArrowRight" => true,
                        "ArrowLeft" => false,
                        _ => return,
                    };
                    event.prevent_default();
                    step(forward);
                }}
            >
                {options
                    .iter()
                    .copied()
                    .map(|tab| {
                        view! {
                            <button
                                type="button"
                                role="tab"
                                id={self.tab_id(tab)}
                                aria-controls={self.panel_id(tab)}
                                hidden={move || is_hidden(tab)}
                                class:active={move || selected.get() == tab}
                                aria-selected={move || {
                                    if selected.get() == tab { "true" } else { "false" }
                                }}
                                tabindex={move || if selected.get() == tab { "0" } else { "-1" }}
                                on:click={move |_| selected.set(tab)}
                            >
                                {tab.title()}
                            </button>
                        }
                    })
                    .collect_view()}
            </div>
        }
        .into_any()
    }

    /// The panel `tab` shows, hidden while another tab is selected.
    pub(super) fn panel(self, tab: Tab, children: impl IntoView + 'static) -> AnyView {
        let selected = self.selected;
        view! {
            <div
                role="tabpanel"
                id={self.panel_id(tab)}
                aria-labelledby={self.tab_id(tab)}
                hidden={move || selected.get() != tab}
            >
                {children}
            </div>
        }
        .into_any()
    }
}

/// A page-unique number for element IDs that several instances of a
/// component would otherwise share.
fn next_id() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Declares `$form`, one signal per field of `$draft` for a dialog's inputs
/// to bind to. `$draft::new(Option<&$source>)` gives the fields: `new`
/// starts a new item's form, `load` shows an item or a new one's defaults,
/// and `draft` returns the fields as currently edited.
macro_rules! draft_form {
    ($vis:vis $form:ident($draft:ident from $source:ty) { $($field:ident: $type:ty),* $(,)? }) => {
        #[doc = concat!("The fields of the `", stringify!($draft), "` a dialog edits.")]
        #[derive(Clone, Copy)]
        $vis struct $form {
            $($vis $field: RwSignal<$type>,)*
        }

        impl $form {
            /// The form of a new item.
            $vis fn new() -> Self {
                let draft = $draft::new(None);
                Self { $($field: RwSignal::new(draft.$field),)* }
            }

            /// Shows `item`, or a new item's defaults.
            $vis fn load(self, item: Option<&$source>) {
                let draft = $draft::new(item);
                $(self.$field.set(draft.$field);)*
            }

            /// The draft as currently edited.
            $vis fn draft(self) -> $draft {
                $draft { $($field: self.$field.get_untracked(),)* }
            }
        }
    };
}
pub(super) use draft_form;
