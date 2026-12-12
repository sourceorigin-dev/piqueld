//! The release channel the daemon follows, and whether it has a newer build:
//! a sidebar link while one is available, and a panel on the daemon status
//! page to read it, check now, choose the channel, which sets the daemon
//! setting `updates.channel`, and update or roll back.

use super::format::{now_ms, timestamp};
use super::ui::confirm;
use super::ui::{Icon, Tone, when};
use super::{Alive, ClientErrorExt, access::can, dashboard_context};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::A;
use piqueld_client::access::{GlobalPermission, Permission};
use piqueld_client::system::{
    DatabaseBackup, InstallMethod, InstalledBuild, UpdateAction, UpdateRun, UpdateRunPhase,
    UpdateRunState, UpdateStatus,
};
use piqueld_client::version::Channel;
use piqueld_client::{Client, ClientError};

/// Loads the update status once the caller may read it, into the dashboard's
/// shared signal; the panel replaces it after each check.
pub(super) fn load_updates() {
    let updates = dashboard_context().signals.updates;
    let system = can(Permission::Global(GlobalPermission::SystemRead));
    Effect::new(move |loaded: Option<bool>| {
        if loaded == Some(true) || !system.get() {
            return loaded.unwrap_or(false);
        }
        spawn_local(async move {
            if let Ok(status) = Client::browser().update_status().await {
                updates.try_set(Some(status));
            }
        });
        true
    });
}

/// Sidebar link to the updates panel, shown while the daemon's channel has a
/// newer build and no update is already running.
#[component]
pub(super) fn UpdateLink() -> impl IntoView {
    let signals = dashboard_context().signals;
    move || {
        if signals.update_active() {
            return None;
        }
        signals
            .updates
            .get()
            .filter(|status| status.available)
            .and_then(|status| {
                status.latest.map(|latest| {
                    view! {
                        <A attr:class="update-link" href="/dashboard/system#updates">
                            {Icon::Download.view()}
                            <span>
                                "Update available"
                                <small>{latest.version.number}</small>
                            </span>
                        </A>
                    }
                })
            })
    }
}

/// Time between reads of the status while an update or rollback runs.
const RUN_POLL_MS: u32 = 1_000;
/// Pause after a run succeeds before reloading into the new dashboard bundle.
const RELOAD_DELAY_MS: u32 = 900;
/// Tick interval for the live elapsed counter in the update banner.
const ELAPSED_TICK_MS: u32 = 1_000;

/// Follows any in-progress update, rollback or restore from `DashboardLayout`
/// until it finishes, even across route navigation. Transient errors while the
/// daemon restarts mark the banner as reconnecting rather than failing; once
/// the run succeeds, the page reloads into the new dashboard bundle.
pub(super) fn follow_updates() {
    let signals = dashboard_context().signals;
    let following = RwSignal::new(false);
    let active = Alive::new();
    Effect::new(move |_| {
        let started_at = signals.updates.with(|status| {
            status
                .as_ref()
                .and_then(|status| status.run.as_ref())
                .filter(|run| run.in_progress())
                .map(|run| run.started_at_ms)
        });
        let Some(started_at) = started_at else {
            return;
        };
        signals.update_followed_run.set(Some(started_at));
        signals.update_legacy_notice.set(false);
        if following.get_untracked() {
            return;
        }
        following.set(true);
        let active = active.clone();
        spawn_local(async move {
            while active.get() {
                TimeoutFuture::new(RUN_POLL_MS).await;
                if !active.get() {
                    break;
                }
                let status = match Client::browser().update_status().await {
                    Ok(status) => {
                        signals.update_reconnecting.try_set(false);
                        status
                    }
                    Err(error) if error.is_not_found() => {
                        signals.update_reconnecting.try_set(false);
                        signals.update_legacy_notice.try_set(true);
                        break;
                    }
                    Err(_) => {
                        signals.update_reconnecting.try_set(true);
                        continue;
                    }
                };
                let finished = !status.run.as_ref().is_some_and(UpdateRun::in_progress);
                let completed = finished
                    .then(|| {
                        status
                            .run
                            .as_ref()
                            .filter(|run| run.state == UpdateRunState::Succeeded)
                            .map(|_| completion_title(&status))
                    })
                    .flatten();
                if signals.updates.try_set(Some(status)).is_some() || finished {
                    if let Some(title) = completed {
                        signals.update_reloading.try_set(Some(title));
                        TimeoutFuture::new(RELOAD_DELAY_MS).await;
                        if active.get() {
                            super::reload();
                        }
                    }
                    break;
                }
            }
            following.try_set(false);
        });
    });
}

/// Prominent progress banner shown at the top of the dashboard while an
/// update, rollback or restore is running, briefly while reloading into the
/// new version, or when a followed run fails.
#[component]
pub(super) fn UpdateProgressBanner() -> impl IntoView {
    let signals = dashboard_context().signals;
    let now = RwSignal::new(now_ms());
    let ticking = RwSignal::new(false);
    let active = Alive::new();
    Effect::new(move |_| {
        let running = signals.updates.with(|status| {
            status
                .as_ref()
                .and_then(|status| status.run.as_ref())
                .is_some_and(UpdateRun::in_progress)
        });
        if !running || ticking.get_untracked() {
            return;
        }
        now.set(now_ms());
        ticking.set(true);
        let active = active.clone();
        spawn_local(async move {
            while active.get() {
                TimeoutFuture::new(ELAPSED_TICK_MS).await;
                if !active.get() {
                    break;
                }
                let still_running = signals.updates.with_untracked(|status| {
                    status
                        .as_ref()
                        .and_then(|status| status.run.as_ref())
                        .is_some_and(UpdateRun::in_progress)
                });
                if !still_running {
                    break;
                }
                now.try_set(now_ms());
            }
            ticking.try_set(false);
        });
    });

    move || {
        if let Some(title) = signals.update_reloading.get() {
            return Some(reloading_banner(title));
        }
        if signals.update_legacy_notice.get() {
            return Some(legacy_banner());
        }
        let run = signals.updates.get().and_then(|status| status.run)?;
        if run.in_progress() {
            let elapsed = format_elapsed(now.get().saturating_sub(run.started_at_ms));
            return Some(in_progress_banner(
                &run,
                signals.update_reconnecting.get(),
                &elapsed,
            ));
        }
        let followed = signals.update_followed_run.get() == Some(run.started_at_ms);
        let dismissed = signals.update_failure_dismissed.get() == Some(run.started_at_ms);
        if followed && !dismissed && run.state == UpdateRunState::Failed {
            let started_at = run.started_at_ms;
            let dismiss = Callback::new(move |()| {
                signals.update_failure_dismissed.set(Some(started_at));
            });
            return Some(failed_banner(&run, dismiss));
        }
        None
    }
}

/// Banner shown while an update, rollback or restore is running, with elapsed
/// time, stepped phase progress, and a cue not to reload.
fn in_progress_banner(run: &UpdateRun, reconnecting: bool, elapsed: &str) -> AnyView {
    let phase = run.phase.as_deref().and_then(UpdateRunPhase::parse);
    let tone = if phase == Some(UpdateRunPhase::RollingBack) {
        Tone::Warn
    } else {
        Tone::Info
    };
    let (steps, active_index, detail) = run_progress(run, phase, reconnecting);
    let title = in_progress_title(run);
    view! {
        <section
            class="update-banner mb-md"
            data-tone={tone.attr()}
            role="status"
            aria-live="polite"
        >
            <div class="update-banner-head">
                <div class="update-banner-title">
                    <span class="update-banner-dot" aria-hidden="true"></span>
                    <strong>{title}</strong>
                </div>
                <span class="update-banner-elapsed">{elapsed.to_owned()}</span>
            </div>
            <ol class="update-steps" aria-label="Update progress">
                {steps
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| {
                        let state = match index.cmp(&active_index) {
                            std::cmp::Ordering::Less => "done",
                            std::cmp::Ordering::Equal => "active",
                            std::cmp::Ordering::Greater => "pending",
                        };
                        view! {
                            <li class="update-step" data-state={state}>
                                <span class="update-step-bar" aria-hidden="true"></span>
                                <span>{label}</span>
                            </li>
                        }
                    })
                    .collect_view()}
            </ol>
            <p class="update-banner-detail">{detail}</p>
            <p class="update-banner-cue">
                "Keep this page open — the dashboard reloads automatically once piqueld is back."
            </p>
        </section>
    }
    .into_any()
}

/// Banner shown briefly once a followed run succeeds, before the browser
/// reloads into the new dashboard bundle.
fn reloading_banner(title: String) -> AnyView {
    view! {
        <section
            class="update-banner mb-md"
            data-tone={Tone::Ok.attr()}
            role="status"
            aria-live="polite"
        >
            <div class="update-banner-head">
                <div class="update-banner-title">
                    <span class="update-banner-dot" data-done="" aria-hidden="true"></span>
                    <strong>{title}</strong>
                </div>
            </div>
            <p class="update-banner-detail">
                "Reloading the dashboard to load the new version…"
            </p>
        </section>
    }
    .into_any()
}

/// Banner shown when a followed run failed, surfacing the updater's diagnostic
/// message from `update.json`.
fn failed_banner(run: &UpdateRun, dismiss: Callback<()>) -> AnyView {
    let mut subject = run.subject();
    if let Some(first) = subject.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let detail = run
        .message
        .clone()
        .unwrap_or_else(|| "See journalctl -u piqueld-update for details.".to_owned());
    view! {
        <section
            class="update-banner mb-md"
            data-tone={Tone::Bad.attr()}
            role="alert"
        >
            <div class="update-banner-head">
                <div class="update-banner-title">
                    <strong>{format!("{subject} failed")}</strong>
                </div>
                <button
                    type="button"
                    class="btn btn-sm btn-ghost"
                    on:click={move |_| dismiss.run(())}
                >
                    "Dismiss"
                </button>
            </div>
            <p class="update-banner-detail">{detail}</p>
        </section>
    }
    .into_any()
}

/// Banner shown when a rollback landed on a build that predates the updates API.
fn legacy_banner() -> AnyView {
    view! {
        <section
            class="update-banner mb-md"
            data-tone={Tone::Info.attr()}
            role="status"
            aria-live="polite"
        >
            <div class="update-banner-head">
                <div class="update-banner-title">
                    <strong>"piqueld restarted on an older build"</strong>
                </div>
                <button
                    type="button"
                    class="btn btn-sm"
                    on:click={move |_| super::reload()}
                >
                    {Icon::Refresh.view()}
                    "Reload page"
                </button>
            </div>
            <p class="update-banner-detail">
                "This version cannot report update status. Reload the page to load its dashboard."
            </p>
        </section>
    }
    .into_any()
}

/// Step labels, active step index and detail copy for an in-progress run.
fn run_progress(
    run: &UpdateRun,
    phase: Option<UpdateRunPhase>,
    reconnecting: bool,
) -> ([&'static str; 4], usize, &'static str) {
    match UpdateAction::parse(&run.action) {
        Some(UpdateAction::Rollback) => {
            let steps = ["Prepare", "Restart", "Reconnect", "Complete"];
            if reconnecting {
                return (
                    steps,
                    2,
                    "Waiting for piqueld to restart on the previous build…",
                );
            }
            match phase {
                Some(UpdateRunPhase::Restarting) => (
                    steps,
                    1,
                    "Switching to the previous build and restarting piqueld…",
                ),
                Some(UpdateRunPhase::RollingBack) => (
                    steps,
                    2,
                    "The previous build didn't start — recovering the prior version…",
                ),
                _ => (steps, 0, "Preparing rollback…"),
            }
        }
        Some(UpdateAction::Restore) => {
            let steps = ["Restore backup", "Restart", "Reconnect", "Complete"];
            if reconnecting {
                return (
                    steps,
                    2,
                    "Waiting for piqueld to restart on the restored database…",
                );
            }
            match phase {
                Some(UpdateRunPhase::Restarting) => {
                    (steps, 1, "Restarting piqueld on the restored database…")
                }
                _ => (steps, 0, "Restoring the pre-migration database backup…"),
            }
        }
        Some(UpdateAction::Update) | None => {
            let steps = ["Download", "Backup & restart", "Reconnect", "Complete"];
            if reconnecting {
                return (
                    steps,
                    2,
                    "Waiting for piqueld to finish migrating and come back online…",
                );
            }
            match phase {
                Some(UpdateRunPhase::Downloading) => {
                    (steps, 0, "Downloading and verifying the new build…")
                }
                Some(UpdateRunPhase::Restarting) => (
                    steps,
                    1,
                    "Backing up the database, migrating if needed, and restarting piqueld…",
                ),
                Some(UpdateRunPhase::RollingBack) => (
                    steps,
                    2,
                    "The new build didn't start — rolling back to the previous version…",
                ),
                Some(UpdateRunPhase::Restoring) => {
                    (steps, 1, "Restoring the pre-migration database backup…")
                }
                None => (steps, 0, "Starting the updater…"),
            }
        }
    }
}

/// Headline for an in-progress update, rollback or restore.
fn in_progress_title(run: &UpdateRun) -> String {
    let target = run
        .version
        .as_deref()
        .map(|version| InstalledBuild::from(version).describe());
    match UpdateAction::parse(&run.action) {
        Some(UpdateAction::Rollback) => match target {
            Some(build) => format!("Rolling back to {build}"),
            None => "Rolling back piqueld".to_owned(),
        },
        Some(UpdateAction::Restore) => match &run.backup {
            Some(backup) => format!("Restoring backup {backup}"),
            None => "Restoring database backup".to_owned(),
        },
        Some(UpdateAction::Update) | None => match target {
            Some(build) => format!("Updating to {build}"),
            None => "Updating piqueld".to_owned(),
        },
    }
}

/// Headline shown briefly once a followed run finishes cleanly.
fn completion_title(status: &UpdateStatus) -> String {
    let version = &status.current.number;
    match status
        .run
        .as_ref()
        .and_then(|run| UpdateAction::parse(&run.action))
    {
        Some(UpdateAction::Rollback) => format!("Rolled back to piqueld {version}"),
        Some(UpdateAction::Restore) => format!("Backup restored — running piqueld {version}"),
        Some(UpdateAction::Update) | None => format!("Updated to piqueld {version}"),
    }
}

/// Formats elapsed milliseconds as `12s` or `1m 05s`.
fn format_elapsed(milliseconds: i64) -> String {
    let seconds = u64::try_from(milliseconds.max(0)).unwrap_or(0) / 1_000;
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    }
}

/// Human-readable label for a run's current phase, for the Updates panel row.
const fn phase_label(phase: UpdateRunPhase) -> &'static str {
    match phase {
        UpdateRunPhase::Downloading => "downloading",
        UpdateRunPhase::Restoring => "restoring backup",
        UpdateRunPhase::Restarting => "restarting",
        UpdateRunPhase::RollingBack => "rolling back",
    }
}

/// A request of the panel's that returns the update status.
type StatusRequest = std::pin::Pin<Box<dyn Future<Output = Result<UpdateStatus, ClientError>>>>;

/// The panel's state: the shared status, and the request it is making.
#[derive(Clone, Copy)]
struct Panel {
    /// The dashboard's update status, which every view of it shares.
    updates: RwSignal<Option<UpdateStatus>>,
    /// Whether an action, a check or a change, is waiting for the daemon.
    busy: RwSignal<bool>,
    /// Why the last request failed.
    error: RwSignal<Option<String>>,
}

impl Panel {
    /// Sends `request`, marking the panel busy when it is an `action`, then
    /// shows the status it returns, or why it failed. On failure it shows
    /// the last status again, which resets the channel picker to the channel
    /// the daemon follows.
    fn send(self, action: bool, request: StatusRequest) {
        self.busy.set(action);
        spawn_local(async move {
            match request.await {
                Ok(status) => {
                    self.updates.try_set(Some(status));
                    self.error.try_set(None);
                }
                Err(failure) => {
                    self.error.try_set(Some(failure.user_message()));
                    self.updates.try_update(|_| {});
                }
            }
            self.busy.try_set(false);
        });
    }

    /// What the Restore dialog asks about `backup`, naming the build it goes
    /// back to when that isn't the current one.
    fn restore_message(self, backup: &DatabaseBackup) -> String {
        let starts = match self.updates.get_untracked() {
            Some(status) if status.restores_to(&backup.name) != status.current.number => {
                format!(
                    "piqueld goes back to {} on it",
                    InstalledBuild::from(status.restores_to(&backup.name).as_str()).describe()
                )
            }
            _ => "piqueld restarts on it".to_owned(),
        };
        format!(
            "Restore the backup taken on {}? Every change since is discarded, and {starts}. The state it replaces is kept in the data directory.",
            timestamp(backup.created_at_ms)
        )
    }

    /// What the rows may do, for a caller who may `operate` this host and
    /// `manage` its settings. Choosing a channel sets it, then checks it
    /// when the caller may `operate`, or else reads the status.
    fn controls(self, status: &UpdateStatus, operate: bool, manage: bool) -> Controls {
        let choose = Callback::new(move |value: String| {
            if let Some(channel) = Channel::parse(&value) {
                self.send(
                    true,
                    Box::pin(async move {
                        let client = Client::browser();
                        client
                            .put_setting("updates.channel", channel.as_str().into())
                            .await?;
                        if operate {
                            client.check_for_updates().await
                        } else {
                            client.update_status().await
                        }
                    }),
                );
            }
        });
        let install = Callback::new(move |()| {
            let target = self
                .updates
                .get_untracked()
                .and_then(|status| status.latest)
                .map_or_else(String::new, |latest| latest.version.number);
            let message = format!(
                "Update piqueld to {target}? It restarts on it, and goes back to this version if it doesn't start."
            );
            confirm("Update piqueld", message, move || {
                self.send(
                    true,
                    Box::pin(async { Client::browser().apply_update().await }),
                );
            });
        });
        let roll_back = Callback::new(move |()| {
            let Some(status) = self.updates.get_untracked() else {
                return;
            };
            let target =
                InstalledBuild::from(status.previous.as_deref().unwrap_or_default()).describe();
            let restores = status.rollback_restores.as_ref().and_then(|name| {
                let backup = status.backups.iter().find(|backup| &backup.name == name)?;
                Some((name.clone(), backup.created_at_ms))
            });
            match restores {
                Some((backup, taken)) => {
                    let message = format!(
                        "Go back to {target}? piqueld {} updated the database, which {target} can't read, so this restores the backup taken on {}, before that update, and discards every change since. The state it replaces is kept in the data directory.",
                        status.current.number,
                        timestamp(taken)
                    );
                    confirm("Restore and roll back", message, move || {
                        self.send(
                            true,
                            Box::pin(
                                async move { Client::browser().restore_backup(&backup).await },
                            ),
                        );
                    });
                }
                None => confirm(
                    "Roll back piqueld",
                    format!("Go back to {target}? It restarts on it."),
                    move || {
                        self.send(
                            true,
                            Box::pin(async { Client::browser().rollback_update().await }),
                        );
                    },
                ),
            }
        });
        let restore = Callback::new(move |backup: DatabaseBackup| {
            confirm("Restore backup", self.restore_message(&backup), move || {
                self.send(
                    true,
                    Box::pin(async move { Client::browser().restore_backup(&backup.name).await }),
                );
            });
        });
        Controls {
            editable: manage,
            act: operate && status.install == InstallMethod::Script,
            busy: self.busy,
            choose,
            install,
            roll_back,
            restore,
        }
    }
}

/// What the panel's rows may do: choose the channel, and update or roll
/// back, each only when the caller may and the host can.
#[derive(Clone, Copy)]
struct Controls {
    /// Whether the channel picker shows: `settings:manage`.
    editable: bool,
    /// Whether the update and rollback buttons show: a host the install
    /// script set up, and `system:operate`.
    act: bool,
    /// Whether a request is waiting, which disables the controls.
    busy: RwSignal<bool>,
    /// Follows the channel picked.
    choose: Callback<String>,
    /// Installs the newest build, once confirmed.
    install: Callback<()>,
    /// Goes back to the previous build, once confirmed, restoring the backup
    /// the running build took when it updated the database.
    roll_back: Callback<()>,
    /// Restores a backup of the database, once confirmed.
    restore: Callback<DatabaseBackup>,
}

/// The updates panel: the running build, the channel and its newest build,
/// how to install it, and the latest update or rollback, which it follows
/// while it runs. It reloads the status when it opens, so it shows the
/// daemon's latest check.
#[component]
pub(super) fn UpdatesPanel() -> impl IntoView {
    let signals = dashboard_context().signals;
    let operate = can(Permission::Global(GlobalPermission::SystemOperate));
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    let panel = Panel {
        updates: signals.updates,
        busy: RwSignal::new(false),
        error: RwSignal::new(None),
    };
    if !signals.update_active_untracked() {
        panel.send(
            false,
            Box::pin(async { Client::browser().update_status().await }),
        );
    }
    let check = move |_| {
        panel.send(
            true,
            Box::pin(async { Client::browser().check_for_updates().await }),
        );
    };
    view! {
        <section class="card card-flush" id="updates" aria-labelledby="updates-heading">
            <header>
                <div>
                    <h3 id="updates-heading">"Updates"</h3>
                    <p>
                        {move || {
                            if panel.updates.get().is_some_and(|status| !status.checks) {
                                "piqueld checks its release channel only when you ask: the setting updates.check is off. It never updates itself."
                            } else {
                                "piqueld checks its release channel for newer builds every six hours. It never updates itself."
                            }
                        }}
                    </p>
                </div>
                <Show when={move || operate.get()}>
                    <button
                        type="button"
                        class="btn btn-sm"
                        disabled={move || panel.busy.get()}
                        on:click={check}
                    >
                        {Icon::Refresh.view()}
                        "Check now"
                    </button>
                </Show>
            </header>
            <div class="updates-notice" hidden={move || panel.error.get().is_none()}>
                {move || panel.error.get().map(|message| Tone::Bad.notice(message))}
            </div>
            {move || {
                panel
                    .updates
                    .get()
                    .map(|status| {
                        panel
                            .controls(&status, operate.get(), manage.get())
                            .rows(&status)
                    })
            }}
        </section>
    }
}

impl Controls {
    /// The panel's rows for `status`, and how to update when no button
    /// here installs the update: the caller can't, or the daemon won't, as
    /// its version number isn't newer.
    fn rows(self, status: &UpdateStatus) -> AnyView {
        let commit = status
            .current
            .short_commit()
            .map(|commit| format!("commit {commit}"));
        let how = (!self.act || !status.installable())
            .then(|| status.how_to_update())
            .flatten()
            .map(|how| {
                Tone::Info.notice(view! {
                    <strong>"To update"</strong>
                    <span class="update-how">{how}</span>
                })
            });
        let has_how = how.is_some();
        view! {
            <ul class="status-list">
                <li class="status-row">
                    <strong>"Running"</strong>
                    <code>{status.current.number.clone()}</code>
                    <span class="status-summary">{commit}</span>
                </li>
                {self.channel(status)}
                {self.newest(status)}
                {checked(status)}
                {self.previous(status)}
                {self.backups(status)}
                {status.run.clone().map(last_run)}
            </ul>
            <div class="updates-notice" hidden={!has_how}>
                {how}
            </div>
        }
        .into_any()
    }

    /// Whether the buttons wait: for a request, or a run of the updater.
    fn waiting(self, status: &UpdateStatus) -> impl Fn() -> bool + Copy + 'static {
        let running = status.run.as_ref().is_some_and(UpdateRun::in_progress);
        let busy = self.busy;
        move || busy.get() || running
    }

    /// The channel, with a picker when the caller may change it.
    fn channel(self, status: &UpdateStatus) -> AnyView {
        let value = if self.editable {
            let (busy, choose) = (self.busy, self.choose);
            view! {
                <select
                    class="inline-select"
                    aria-label="Release channel"
                    prop:value={status.channel.clone()}
                    disabled={move || busy.get()}
                    on:change={move |event| choose.run(event_target_value(&event))}
                >
                    <option value="stable">"Stable: maintainers' releases"</option>
                    <option value="nightly">"Nightly: main, every night"</option>
                </select>
            }
            .into_any()
        } else {
            view! { <strong class="channel-name">{status.channel.clone()}</strong> }.into_any()
        };
        view! {
            <li class="status-row">
                <strong>"Channel"</strong>
                {value}
            </li>
        }
        .into_any()
    }

    /// The channel's newest build, with its release notes, and the button
    /// that installs it.
    fn newest(self, status: &UpdateStatus) -> AnyView {
        let (tone, state) = match (&status.latest, status.available) {
            (Some(_), true) => (Tone::Info, "Update available"),
            (Some(_), false) => (Tone::Ok, "Up to date"),
            (None, _) => (Tone::Neutral, "Not checked"),
        };
        let newest = status.latest.as_ref().map(|latest| {
            view! {
                <code>{latest.version.number.clone()}</code>
                " "
                <a href={latest.notes_url.clone()} target="_blank" rel="noreferrer">
                    "Release notes"
                </a>
            }
        });
        let (waiting, install) = (self.waiting(status), self.install);
        let button = (self.act && status.installable()).then(|| {
            view! {
                <button
                    type="button"
                    class="btn btn-sm btn-primary"
                    disabled={waiting}
                    on:click={move |_| install.run(())}
                >
                    {Icon::Download.view()}
                    "Update"
                </button>
            }
        });
        view! {
            <li class="status-row" data-tone={tone.attr()}>
                <strong>"Newest build"</strong>
                {tone.badge(state)}
                <span class="status-summary">{newest}</span>
                {button}
            </li>
        }
        .into_any()
    }

    /// The build a rollback returns to, with the button that does.
    fn previous(self, status: &UpdateStatus) -> Option<AnyView> {
        let previous = status.previous.clone()?;
        let (waiting, roll_back) = (self.waiting(status), self.roll_back);
        let button = self.act.then(|| {
            view! {
                <button
                    type="button"
                    class="btn btn-sm"
                    disabled={waiting}
                    on:click={move |_| roll_back.run(())}
                >
                    {Icon::Restore.view()}
                    "Roll back"
                </button>
            }
        });
        Some(
            view! {
                <li class="status-row">
                    <strong>"Previous build"</strong>
                    <span>{InstalledBuild::from(previous.as_str()).describe()}</span>
                    <span class="status-summary"></span>
                    {button}
                </li>
            }
            .into_any(),
        )
    }
}

impl Controls {
    /// A row for each pre-migration backup of the database, newest first,
    /// with the button that restores it.
    fn backups(self, status: &UpdateStatus) -> Vec<AnyView> {
        let waiting = self.waiting(status);
        status
            .backups
            .iter()
            .map(|backup| {
                let chosen = backup.clone();
                let taken = backup.created_at_ms;
                let summary = format!(
                    "Taken by piqueld {} before it updated the database",
                    backup.taken_by
                );
                let restore = self.restore;
                let button = self.act.then(|| {
                    view! {
                        <button
                            type="button"
                            class="btn btn-sm"
                            disabled={waiting}
                            on:click={move |_| restore.run(chosen.clone())}
                        >
                            {Icon::Restore.view()}
                            "Restore"
                        </button>
                    }
                });
                view! {
                    <li class="status-row">
                        <strong>"Backup"</strong>
                        {when(taken)}
                        <span class="status-summary">{summary}</span>
                        {button}
                    </li>
                }
                .into_any()
            })
            .collect()
    }
}

/// When the channel was last checked, or why that failed.
fn checked(status: &UpdateStatus) -> AnyView {
    let checked = match (status.checked_at_ms, &status.error) {
        (_, Some(error)) => view! {
            {Tone::Bad.badge("Failed")}
            <span class="status-summary">{error.clone()}</span>
        }
        .into_any(),
        (Some(at), None) => view! { <span class="status-summary">{when(at)}</span> }.into_any(),
        (None, None) => {
            let never = if status.checks {
                "Not yet"
            } else {
                "Never: the setting updates.check is off"
            };
            view! { <span class="status-summary">{never}</span> }.into_any()
        }
    };
    view! {
        <li class="status-row">
            <strong>"Last checked"</strong>
            {checked}
        </li>
    }
    .into_any()
}

/// The latest update or rollback: where it is, and what happened.
fn last_run(run: UpdateRun) -> AnyView {
    let (tone, label) = match UpdateRunState::parse(&run.state) {
        Some(UpdateRunState::Requested | UpdateRunState::Running) => (Tone::Pending, "Running"),
        Some(UpdateRunState::Succeeded) => (Tone::Ok, "Succeeded"),
        Some(UpdateRunState::Failed) => (Tone::Bad, "Failed"),
        None => (Tone::Neutral, "Unknown"),
    };
    let mut subject = run.subject();
    if let Some(first) = subject.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let phase = run
        .in_progress()
        .then(|| {
            run.phase
                .as_deref()
                .and_then(UpdateRunPhase::parse)
                .map(|phase| format!(" ({})", phase_label(phase)))
        })
        .flatten();
    view! {
        <li class="status-row" data-tone={tone.attr()}>
            <strong>"Last update"</strong>
            {tone.badge(label)}
            <span class="status-summary">
                {format!("{subject}, ")}
                {when(run.finished_at_ms.unwrap_or(run.started_at_ms))}
                {phase}
                {run.message.map(|message| format!(": {message}"))}
            </span>
        </li>
    }
    .into_any()
}
