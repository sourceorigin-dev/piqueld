//! The release channel the daemon follows, and whether it has a newer build:
//! a sidebar link while one is available, and a panel on the daemon status
//! page to read it, check now, choose the channel, which sets the daemon
//! setting `updates.channel`, and update or roll back.

use super::format::{now_ms, timestamp};
use super::ui::confirm;
use super::ui::{Icon, Tone, when};
use super::{Alive, ClientErrorExt, DashboardSignals, access::can, dashboard_context};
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

/// Loads the update status into the dashboard's shared signal after each
/// refresh the caller may read it in, so a run started elsewhere pauses
/// polling too; the panel replaces it after each check.
pub(super) fn load_updates() {
    let signals = dashboard_context().signals;
    let system = can(Permission::Global(GlobalPermission::SystemRead));
    Effect::new(move |_| {
        signals.system.track();
        if !system.get() || signals.update.with_untracked(UpdateView::active) {
            return;
        }
        spawn_local(async move {
            if let Ok(status) = Client::browser().update_status().await {
                signals.updates.try_set(Some(status));
            }
        });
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
/// How long piqueld may stay silent during a run before the banner says so.
const STALLED_MS: i64 = 120_000;

/// What the dashboard shows of the updater's run, beside the status in
/// `updates`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum UpdateView {
    /// No run is followed.
    #[default]
    Idle,
    /// A run is in progress: polling pauses and the progress banner shows.
    Following(Progress),
    /// The run succeeded: the banner shows this headline until the page
    /// reloads into the new dashboard bundle.
    Reloading(String),
    /// The followed run failed: the banner shows it until dismissed.
    Failed(UpdateRun),
    /// piqueld now runs a build that can't report updates, so the page needs
    /// a reload.
    Legacy,
}

impl UpdateView {
    /// Whether a run is in progress or the page is about to reload, which
    /// pauses the dashboard's polling and hides its connection alarms.
    pub(super) const fn active(&self) -> bool {
        matches!(self, Self::Following(_) | Self::Reloading(_))
    }
}

/// A followed run, as the dashboard last saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Progress {
    /// When the browser last read the status, in ms since the epoch.
    now: i64,
    /// Whether piqueld answers.
    link: Link,
}

/// Whether piqueld answers while a run restarts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Link {
    /// piqueld has answered every read so far.
    Up,
    /// piqueld stopped answering at `since`, in ms since the epoch.
    Down {
        /// When it first didn't answer.
        since: i64,
    },
    /// piqueld answers again after a restart.
    Back,
}

impl Progress {
    /// The progress after a read at `now`, which piqueld `answered` or not.
    const fn read(self, now: i64, answered: bool) -> Self {
        let link = match (self.link, answered) {
            (Link::Up, true) => Link::Up,
            (Link::Down { .. } | Link::Back, true) => Link::Back,
            (Link::Down { since }, false) => Link::Down { since },
            (Link::Up | Link::Back, false) => Link::Down { since: now },
        };
        Self { now, link }
    }
}

/// Follows any update, rollback or restore in progress from
/// `DashboardLayout`, across route navigation, until it finishes. Reads that
/// fail while the daemon restarts mark it down rather than failing; once the
/// run succeeds, the page reloads into the new dashboard bundle.
pub(super) fn follow_updates() {
    let signals = dashboard_context().signals;
    let alive = Alive::new();
    Effect::new(move |_| {
        let running = signals
            .updates
            .with(|status| status.as_ref().and_then(UpdateStatus::running).is_some());
        if !running
            || signals
                .update
                .with_untracked(|view| matches!(view, UpdateView::Following(_)))
        {
            return;
        }
        let progress = Progress {
            now: now_ms(),
            link: Link::Up,
        };
        signals.update.set(UpdateView::Following(progress));
        spawn_local(follow(signals, alive.clone(), progress));
    });
}

/// Reads the update status every [`RUN_POLL_MS`] until the followed run
/// finishes, then reloads the page if it succeeded.
async fn follow(signals: DashboardSignals, alive: Alive, mut progress: Progress) {
    while alive.get() {
        TimeoutFuture::new(RUN_POLL_MS).await;
        if !alive.get() {
            return;
        }
        let status = match Client::browser().update_status().await {
            Ok(status) => status,
            Err(error) if error.is_not_found() => {
                signals.update.try_set(UpdateView::Legacy);
                return;
            }
            Err(_) => {
                progress = progress.read(now_ms(), false);
                signals.update.try_set(UpdateView::Following(progress));
                continue;
            }
        };
        progress = progress.read(now_ms(), true);
        let view = match &status.run {
            Some(run) if run.in_progress() => UpdateView::Following(progress),
            Some(run) if run.state == UpdateRunState::Succeeded => {
                UpdateView::Reloading(completion_title(&status))
            }
            Some(run) if run.state == UpdateRunState::Failed => UpdateView::Failed(run.clone()),
            _ => UpdateView::Idle,
        };
        let following = matches!(view, UpdateView::Following(_));
        let reload = matches!(view, UpdateView::Reloading(_));
        signals.updates.try_set(Some(status));
        signals.update.try_set(view);
        if reload {
            TimeoutFuture::new(RELOAD_DELAY_MS).await;
            if alive.get() {
                super::reload();
            }
        }
        if !following {
            return;
        }
    }
}

/// Banner at the top of the dashboard while an update, rollback or restore
/// runs, briefly while reloading into the new version, and when a followed
/// run fails.
#[component]
pub(super) fn UpdateProgressBanner() -> impl IntoView {
    let signals = dashboard_context().signals;
    move || match signals.update.get() {
        UpdateView::Idle => None,
        UpdateView::Following(progress) => signals
            .updates
            .with(|status| status.as_ref().and_then(UpdateStatus::running).cloned())
            .map(|run| in_progress_banner(&run, progress)),
        UpdateView::Reloading(title) => Some(reloading_banner(title)),
        UpdateView::Failed(run) => Some(failed_banner(&run, move || {
            signals.update.set(UpdateView::Idle);
        })),
        UpdateView::Legacy => Some(legacy_banner()),
    }
}

/// Banner shown while a run is in progress, with elapsed time, stepped
/// progress, and a cue not to reload.
fn in_progress_banner(run: &UpdateRun, progress: Progress) -> AnyView {
    let phase = run.phase.as_deref().and_then(UpdateRunPhase::parse);
    let stalled = match progress.link {
        Link::Down { since } => progress.now.saturating_sub(since) >= STALLED_MS,
        Link::Up | Link::Back => false,
    };
    let tone = if stalled {
        Tone::Bad
    } else if phase == Some(UpdateRunPhase::RollingBack) {
        Tone::Warn
    } else {
        Tone::Info
    };
    let (steps, active_index, detail) = run_progress(run, phase, progress.link);
    let detail = if stalled {
        format!(
            "piqueld hasn't answered for {}. See journalctl -u piqueld-update on the host.",
            format_elapsed(progress.now.saturating_sub(run.started_at_ms))
        )
    } else {
        detail.to_owned()
    };
    let elapsed = format_elapsed(progress.now.saturating_sub(run.started_at_ms));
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
                    <strong>{in_progress_title(run)}</strong>
                </div>
                <span class="update-banner-elapsed">{elapsed}</span>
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
                <button type="button" class="btn btn-sm" on:click={move |_| super::reload()}>
                    {Icon::Refresh.view()}
                    "Reload now"
                </button>
            </div>
            <p class="update-banner-detail">
                "Reloading the dashboard to load the new version…"
            </p>
        </section>
    }
    .into_any()
}

/// Banner shown when a followed run failed, with the updater's message,
/// which says why and what runs now; `dismiss` hides it.
fn failed_banner(run: &UpdateRun, dismiss: impl Fn() + 'static) -> AnyView {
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
                    <strong>{format!("{} failed", headline(run))}</strong>
                </div>
                <button type="button" class="btn btn-sm btn-ghost" on:click={move |_| dismiss()}>
                    "Dismiss"
                </button>
            </div>
            <p class="update-banner-detail">{detail}</p>
        </section>
    }
    .into_any()
}

/// Banner shown when piqueld restarted on a build that predates the updates
/// API.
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
                <button type="button" class="btn btn-sm" on:click={move |_| super::reload()}>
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

/// Step labels, the active step's index and the detail for a run in
/// progress. Once piqueld stops answering, the run is on its last step,
/// reconnecting, until it finishes.
fn run_progress(
    run: &UpdateRun,
    phase: Option<UpdateRunPhase>,
    link: Link,
) -> ([&'static str; 3], usize, &'static str) {
    let action = UpdateAction::parse(&run.action);
    let steps = match action {
        Some(UpdateAction::Rollback) => ["Prepare", "Restart", "Reconnect"],
        Some(UpdateAction::Restore) => ["Restore backup", "Restart", "Reconnect"],
        Some(UpdateAction::Update) | None => ["Download", "Back up & restart", "Reconnect"],
    };
    let (index, detail) = match (link, phase, action) {
        (_, Some(UpdateRunPhase::RollingBack), _) => (
            2,
            "The new build didn't start — going back to the previous one…",
        ),
        (Link::Down { .. }, _, _) => (2, "Waiting for piqueld to restart…"),
        (Link::Back, _, _) => (2, "piqueld is back; the updater is checking its health…"),
        (Link::Up, Some(UpdateRunPhase::Downloading), _) => {
            (0, "Downloading and verifying the new build…")
        }
        (Link::Up, Some(UpdateRunPhase::Restoring), _) => {
            (0, "Restoring the pre-migration database backup…")
        }
        (Link::Up, Some(UpdateRunPhase::Restarting), Some(UpdateAction::Rollback)) => {
            (1, "Switching to the previous build and restarting piqueld…")
        }
        (Link::Up, Some(UpdateRunPhase::Restarting), _) => (
            1,
            "Backing up the database, migrating if needed, and restarting piqueld…",
        ),
        (Link::Up, None, _) => (0, "Starting the updater…"),
    };
    (steps, index, detail)
}

/// Headline for a run in progress.
fn in_progress_title(run: &UpdateRun) -> String {
    let target = run
        .version
        .as_deref()
        .map(|version| InstalledBuild::from(version).describe());
    match (UpdateAction::parse(&run.action), &run.backup, target) {
        (Some(UpdateAction::Restore), Some(backup), _) => format!("Restoring backup {backup}"),
        (Some(UpdateAction::Restore), None, _) => "Restoring a database backup".to_owned(),
        (Some(UpdateAction::Rollback), _, Some(build)) => format!("Rolling back to {build}"),
        (Some(UpdateAction::Rollback), _, None) => "Rolling back piqueld".to_owned(),
        (Some(UpdateAction::Update) | None, _, Some(build)) => format!("Updating to {build}"),
        (Some(UpdateAction::Update) | None, _, None) => "Updating piqueld".to_owned(),
    }
}

/// Headline shown briefly once a followed run succeeds.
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

/// The run's subject, capitalized, such as `Update to 1.2.0`.
fn headline(run: &UpdateRun) -> String {
    let mut subject = run.subject();
    if let Some(first) = subject.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    subject
}

/// Formats elapsed milliseconds as `12s` or `1m 05s`.
fn format_elapsed(milliseconds: i64) -> String {
    let seconds = milliseconds.max(0) / 1_000;
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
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
    if !signals.update.with_untracked(UpdateView::active) {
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
    let subject = headline(&run);
    let phase = run
        .in_progress()
        .then(|| run.phase.as_deref().and_then(UpdateRunPhase::parse))
        .flatten()
        .map(|phase| format!(" ({})", phase.label()));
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
