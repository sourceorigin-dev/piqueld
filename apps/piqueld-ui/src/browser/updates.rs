//! The release channel the daemon follows, and whether it has a newer build:
//! a sidebar link while one is available, and a panel on the daemon status
//! page to read it, check now, choose the channel, which sets the daemon
//! setting `updates.channel`, and update or roll back.

use super::format::timestamp;
use super::ui::confirm;
use super::ui::{Icon, Tone, when};
use super::{ClientErrorExt, access::can, dashboard_context};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::A;
use piqueld_client::access::{GlobalPermission, Permission};
use piqueld_client::system::{
    DatabaseBackup, InstallMethod, InstalledBuild, UpdateRun, UpdateRunState, UpdateStatus,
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
/// newer build.
#[component]
pub(super) fn UpdateLink() -> impl IntoView {
    let updates = dashboard_context().signals.updates;
    move || {
        updates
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
const RUN_POLL_MS: u32 = 3_000;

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
    /// Whether it is following a running update or rollback.
    following: RwSignal<bool>,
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

    /// Follows a running update or rollback until it finishes, or the panel
    /// closes. The daemon doesn't answer while it restarts, so failed reads
    /// are retried; a build from before piqueld updated itself answers that
    /// it has no update status, which ends it.
    fn follow_runs(self) {
        Effect::new(move |_| {
            let running = self.updates.with(|status| {
                status
                    .as_ref()
                    .and_then(|status| status.run.as_ref())
                    .is_some_and(UpdateRun::in_progress)
            });
            if !running || self.following.get_untracked() {
                return;
            }
            self.following.set(true);
            spawn_local(async move {
                loop {
                    TimeoutFuture::new(RUN_POLL_MS).await;
                    if self.following.try_get_untracked().is_none() {
                        break;
                    }
                    let status = match Client::browser().update_status().await {
                        Ok(status) => status,
                        Err(error) if error.is_not_found() => {
                            self.error.try_set(Some(
                                "piqueld now runs a version that can't report updates; reload the page"
                                    .into(),
                            ));
                            break;
                        }
                        Err(_) => continue,
                    };
                    let finished = !status.run.as_ref().is_some_and(UpdateRun::in_progress);
                    if self.updates.try_set(Some(status)).is_some() || finished {
                        break;
                    }
                }
                self.following.try_set(false);
            });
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
    let operate = can(Permission::Global(GlobalPermission::SystemOperate));
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    let panel = Panel {
        updates: dashboard_context().signals.updates,
        busy: RwSignal::new(false),
        error: RwSignal::new(None),
        following: RwSignal::new(false),
    };
    panel.send(
        false,
        Box::pin(async { Client::browser().update_status().await }),
    );
    panel.follow_runs();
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
    view! {
        <li class="status-row" data-tone={tone.attr()}>
            <strong>"Last update"</strong>
            {tone.badge(label)}
            <span class="status-summary">
                {format!("{subject}, ")}
                {when(run.finished_at_ms.unwrap_or(run.started_at_ms))}
                {run.message.map(|message| format!(": {message}"))}
            </span>
        </li>
    }
    .into_any()
}
