//! The build machine card in Settings: where images build, and connecting,
//! changing or disconnecting the build machine.
use super::builds::MachineCheck;
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, Tone, guide, key_values, loaded, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{BuildMachine, BuildRepository, BuilderEndpoint, RemoteBuild, SettingSource},
};

/// What happens to images when piqueld stops using their repository.
const OLD_REPOSITORY: &str = "piqueld stops cleaning up the previous repository. Keep it available for restores and rollbacks until no deployment needs its images.";

/// The build machine, with its connection dialog.
#[component]
pub(super) fn BuildMachineCard(
    /// Refreshes the Resources tab when the availability policy becomes editable or unavailable.
    settings: Option<Refresh>,
) -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().build_machine().await.user_error() }
    });
    let outcome = Outcome::new();
    let card = Card {
        refresh,
        dashboard: super::dashboard_context().refresh,
        settings,
        outcome,
        check: MachineCheck::new(outcome),
        opened: RwSignal::new(false),
        builder: RwSignal::new(String::new()),
        repository: RwSignal::new(String::new()),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
        operate: can(Permission::Global(GlobalPermission::SystemOperate)),
    };
    view! {
        <section class="card">
            <header><div>
                <h3>"Build machine"</h3>
                <p>"Build images on another machine's BuildKit, which pushes them to a registry this host pulls from."</p>
            </div></header>
            <div class="stack-sm">
                {move || (!card.opened.get()).then(|| card.notice())}
                {loaded(data, "Loading the build machine…", move |machine| card.body(&machine))}
            </div>
            <Modal title="Connect a build machine" opened={card.opened} busy={card.outcome.busy}
                on_close={move |()| card.outcome.message.set(None)}>
                <Show when={move || card.opened.get()}>
                    <fieldset disabled={move || card.outcome.busy.get()}>
                        {card.form(data.get_untracked().and_then(Result::ok))}
                    </fieldset>
                    {move || card.notice()}
                </Show>
            </Modal>
        </section>
    }
}

/// The card's state and actions.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the build machine after a change.
    refresh: Refresh,
    /// Reloads the shared status used on Builds and Overview.
    dashboard: Callback<()>,
    /// Reloads the settings when the connection may have changed.
    settings: Option<Refresh>,
    /// The last action's result, and whether one runs.
    outcome: Outcome,
    /// The manual check, as on the Builds page.
    check: MachineCheck,
    /// Whether the connection dialog is open.
    opened: RwSignal<bool>,
    /// The dialog's `BuildKit` address.
    builder: RwSignal<String>,
    /// The dialog's image repository.
    repository: RwSignal<String>,
    /// Whether the account may connect and disconnect it.
    manage: Signal<bool>,
    /// Whether the account may check it now.
    operate: Signal<bool>,
}

impl Card {
    /// Reloads the shared status and availability policy.
    fn refresh_settings(self) {
        self.dashboard.run(());
        if let Some(settings) = self.settings {
            settings.request();
        }
    }

    /// The last action's result.
    fn notice(self) -> Option<AnyView> {
        (self.outcome.message.get()).map(|(tone, message)| tone.notice(message))
    }

    /// Where images build, its latest check and the actions the account may
    /// take.
    fn body(self, machine: &BuildMachine) -> AnyView {
        let pinned = machine.source == SettingSource::Configured;
        let state = match (&machine.status, machine.source) {
            (Some(status), _) => self.check.notice(status),
            (None, SettingSource::Default) => {
                Tone::Neutral.notice("Images build on this host's Docker Engine.")
            }
            (None, _) => Tone::Bad.notice(
                "Buildx couldn't register the saved build machine. Builds fail unless local fallback is enabled. Check the daemon log, fix the problem and reconnect.",
            ),
        };
        let source = match machine.source {
            SettingSource::Configured => "The configuration file's [build]",
            SettingSource::Changed => "Settings or piquelctl",
            SettingSource::Default => "Nothing: images build on this host",
        };
        let editable = self.manage.get() && !pinned;
        let connected = machine.source == SettingSource::Changed;
        let current = machine.status.clone();
        let show_policy = machine.source != SettingSource::Default && self.settings.is_some();
        view! {
            {state}
            {key_values([("Set by", source)])}
            {show_policy.then(|| view! {
                <p class="hint">"If the build machine is unavailable, Settings → Resources → Builds controls whether builds fail or run locally."</p>
            })}
            {pinned.then(|| Tone::Neutral.notice(
                "Set in the configuration file, so it can't be changed here. Remove builder and repository from [build] to manage it here.",
            ))}
            <div class="btn-group">
                {editable.then(|| view! {
                    <button class="btn btn-sm btn-primary" type="button"
                        disabled={move || self.check.busy()}
                        on:click={move |_| self.open(current.as_ref().map(|status| (status.endpoint.clone(), status.repository.clone())))}>
                        {if connected { "Change" } else { "Connect" }}
                    </button>
                })}
                {machine.status.clone().filter(|_| self.operate.get()).map(|status| {
                    self.check.button(status, move || {
                        self.refresh_settings();
                        self.refresh.request();
                    })
                })}
                {(self.manage.get() && machine.stored).then(|| view! {
                    <button class="btn btn-sm" type="button"
                        disabled={move || self.check.busy()}
                        on:click={move |_| self.disconnect(pinned)}>
                        {if pinned { "Remove saved build machine" } else { "Disconnect" }}
                    </button>
                })}
            </div>
        }
        .into_any()
    }

    /// Opens the dialog, filled with the build machine in use, if any.
    fn open(self, current: Option<(String, String)>) {
        let (builder, repository) = current.unwrap_or_default();
        self.builder.set(builder);
        self.repository.set(repository);
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// The pair the dialog names, or why it isn't one.
    fn pair(self) -> Result<RemoteBuild, String> {
        let builder = BuilderEndpoint::try_from(self.builder.get().trim().to_owned())
            .map_err(|error| error.to_string())?;
        let repository = BuildRepository::try_from(self.repository.get().trim().to_owned())
            .map_err(str::to_owned)?;
        RemoteBuild::new(builder, repository).map_err(|error| error.to_string())
    }

    /// The dialog's fields, what is wrong with them, and its button.
    fn form(self, current: Option<BuildMachine>) -> impl IntoView {
        let changes_repository = move || {
            current.as_ref().is_some_and(|machine| {
                machine.stored
                    && machine.status.as_ref().is_none_or(|status| {
                        self.repository
                            .with(|value| value.trim() != status.repository)
                    })
            })
        };
        let filled = move || {
            !self.builder.with(|value| value.trim().is_empty())
                && !self.repository.with(|value| value.trim().is_empty())
        };
        let problem = move || filled().then(|| self.pair().err()).flatten();
        view! {
            <div class="stack-sm">
                {text_field("BuildKit daemon", self.builder)}
                <p class="hint">"tls://host:port, with a certificate for that host, such as tls://build.example.ts.net:1234."</p>
                {text_field("Image repository", self.repository)}
                <p class="hint">"registry-host[:port]/path without a tag, such as registry.example.ts.net:5000/piqueld, over HTTPS and without credentials."</p>
                {move || problem().map(|problem| Tone::Warn.notice(problem))}
                {move || changes_repository().then(|| Tone::Warn.notice(OLD_REPOSITORY))}
                <p class="hint">"piqueld checks for a running BuildKit node and anonymous access to the registry API. This creates no images. "
                    {guide("applications/build-machine", "Set up a build machine")}</p>
                <div class="btn-group">
                    <button type="button" class="btn btn-primary btn-sm"
                        disabled={move || !filled() || problem().is_some()}
                        on:click={move |_| self.connect()}>
                        {move || if self.outcome.busy.get() { "Checking…" } else { "Check and connect" }}
                    </button>
                </div>
            </div>
        }
    }

    /// Connects the dialog's pair, closing the dialog once it answered.
    fn connect(self) {
        let Ok(pair) = self.pair() else {
            return;
        };
        self.outcome.run(
            async move { Client::browser().put_build_machine(&pair).await },
            move |_| {
                self.opened.set(false);
                self.refresh_settings();
                "Connected. Builds that start now run on the build machine.".into()
            },
            self.refresh,
        );
    }

    /// Confirms disconnecting it, or removing the saved one while `pinned`.
    fn disconnect(self, pinned: bool) {
        let (title, question) = if pinned {
            (
                "Remove saved build machine",
                "Remove the build machine saved in Settings? The configuration file's stays in use.".to_owned(),
            )
        } else {
            (
                "Disconnect build machine",
                format!(
                    "Build images on this host again? Running builds finish where they started. {OLD_REPOSITORY}"
                ),
            )
        };
        confirm(title, question, move || {
            self.outcome.run(
                async move { Client::browser().delete_build_machine().await },
                move |_| {
                    self.refresh_settings();
                    if pinned {
                        "Removed the saved build machine.".into()
                    } else {
                        "Disconnected. Builds that start now run on this host.".into()
                    }
                },
                self.refresh,
            );
        });
    }
}
