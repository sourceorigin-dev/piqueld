//! The tailnet card on `/settings`: piqueld's own tailnet node, its login
//! while it connects, its address once it runs, and the dialog connecting or
//! renaming it.
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, Tone, empty, loaded, text_field, when};
use super::{UserError, access::can, confirm, dashboard_context};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{
        BackendState, SettingSource, TailnetHostname, TailnetNodeRequest, TailnetStatus,
        TailscaleProgram,
    },
};
use std::time::Duration;

/// How often the card reads the node's status, so a login shows promptly.
const TAILNET_REFRESH: Duration = Duration::from_secs(2);

/// The name the dialog suggests for a node that never connected.
const DEFAULT_HOSTNAME: &str = "piqueld";

/// The node's status, with buttons to connect, rename and disconnect it for
/// accounts with `settings:manage`. While the configuration file sets the
/// node, it says so and offers no changes.
#[component]
pub(super) fn Tailnet() -> impl IntoView {
    let refresh = Refresh::every(TAILNET_REFRESH);
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().tailnet().await.user_error() }
    });
    let status = Signal::derive(move || match data.get() {
        Some(Ok(status)) => Some(status),
        _ => None,
    });
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        hostname: RwSignal::new(String::new()),
        renaming: RwSignal::new(false),
        opened: RwSignal::new(false),
        changeable: Signal::derive(move || {
            manage.get()
                && status
                    .with(|status| status.as_ref().map(|status| status.source))
                    .is_some_and(|source| source != SettingSource::Configured)
        }),
        missing: Signal::derive(move || status.get().and_then(|status| status.missing_program)),
    };
    let enabled =
        move || status.with(|status| status.as_ref().is_some_and(|status| status.enabled));
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Tailnet"</h3>
                    <p>
                        "piqueld joins your tailnet as a device of its own, which serves the dashboard at its tailnet address, only to your tailnet."
                    </p>
                </div>
                <Show when={move || card.changeable.get()}>
                    <span class="btn-group btn-group-end">
                        <Show
                            when={enabled}
                            fallback={move || {
                                view! {
                                    <button
                                        type="button"
                                        class="btn btn-sm btn-primary"
                                        disabled={move || card.missing.get().is_some()}
                                        on:click={move |_| card.edit(status.get())}
                                    >
                                        "Connect"
                                    </button>
                                }
                            }}
                        >
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={move || card.outcome.busy.get() || card.missing.get().is_some()}
                                on:click={move |_| card.edit(status.get())}
                            >
                                {move || {
                                    let failed = status.with(|status| {
                                        status
                                            .as_ref()
                                            .is_some_and(|status| status.state == BackendState::Failed)
                                    });
                                    if failed { "Connect" } else { "Rename" }
                                }}
                            </button>
                            <button
                                type="button"
                                class="btn btn-ghost btn-sm"
                                disabled={move || card.outcome.busy.get()}
                                on:click={move |_| card.disconnect()}
                            >
                                "Disconnect"
                            </button>
                        </Show>
                    </span>
                </Show>
            </header>
            <div class="stack-sm">
                {move || {
                    (!card.opened.get())
                        .then(|| card.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(data, "Loading the tailnet node…", move |status| card.body(status))}
            </div>
            {card.dialog()}
        </section>
    }
}

/// The tailnet card's state, shared by its body and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the status.
    refresh: Refresh,
    /// The last change's result, and whether one is being sent.
    outcome: Outcome,
    /// The dialog's name field.
    hostname: RwSignal<String>,
    /// Whether the dialog is renaming a connected node rather than connecting one.
    renaming: RwSignal<bool>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Whether the viewer may change the node, and it has loaded without the
    /// configuration file setting it.
    changeable: Signal<bool>,
    /// The program preventing a connection, if any.
    missing: Signal<Option<TailscaleProgram>>,
}

impl Card {
    /// Opens the dialog on the node's current name, or the default one.
    fn edit(self, status: Option<TailnetStatus>) {
        self.renaming.set(
            status
                .as_ref()
                .is_some_and(|status| status.enabled && status.state != BackendState::Failed),
        );
        let hostname = status
            .and_then(|status| status.hostname)
            .map_or_else(|| DEFAULT_HOSTNAME.to_owned(), |name| name.to_string());
        self.hostname.set(hostname);
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// Connects the node as the dialog's name, closing it once the daemon
    /// accepted it. An invalid name is refused before sending.
    fn save(self) {
        match TailnetHostname::parse(self.hostname.get_untracked().trim()) {
            Ok(hostname) => self.connect(hostname),
            Err(error) => self
                .outcome
                .message
                .set(Some((Tone::Bad, error.to_string()))),
        }
    }

    /// Connects the node as `hostname`, or connects a failed one again.
    fn connect(self, hostname: TailnetHostname) {
        let context = dashboard_context();
        self.outcome.run(
            async move {
                Client::browser()
                    .connect_tailnet(&TailnetNodeRequest { hostname })
                    .await
            },
            move |_| {
                self.opened.set(false);
                context.refresh.run(());
                "Saved. piqueld is connecting the tailnet node.".into()
            },
            self.refresh,
        );
    }

    /// Asks, then disconnects the node.
    fn disconnect(self) {
        confirm(
            "Disconnect",
            "Disconnect piqueld from the tailnet? Its tailnet address stops answering. Its login stays, so connecting it again needs none.",
            move || {
                let context = dashboard_context();
                self.outcome.run(
                    async move { Client::browser().disconnect_tailnet().await },
                    move |_| {
                        context.refresh.run(());
                        "Disconnected from the tailnet.".into()
                    },
                    self.refresh,
                );
            },
        );
    }

    /// What the node is doing: not connected, failed, waiting for a login,
    /// starting, or running at its address. A missing Tailscale program
    /// replaces the invitation to connect.
    fn body(self, status: TailnetStatus) -> AnyView {
        let configured = (status.source == SettingSource::Configured).then(|| {
            Tone::Neutral.notice(
                "The configuration file's [tailscale] sets this node, so it can't be changed here.",
            )
        });
        let warning = status.missing_program.map(missing);
        if (!status.enabled || status.state == BackendState::Failed)
            && let Some(warning) = warning
        {
            return warning;
        }
        let state = if !status.enabled {
            empty("Not connected. Connect piqueld to join your tailnet as its own HTTPS device.")
        } else if status.state == BackendState::Failed {
            self.failed(status)
        } else if let Some(url) = status.login_url.clone() {
            Tone::Info
                .notice(view! {
                    <p>
                        "Log the node in to finish connecting. If your tailnet approves new devices, approve it there too."
                    </p>
                    <a class="btn btn-sm btn-primary" href={url} target="_blank" rel="noopener noreferrer">
                        "Log in to Tailscale"
                    </a>
                })
        } else if let Some(name) = status.dns_name.clone() {
            running(&name, &status)
        } else {
            Tone::Pending.notice(status.message)
        };
        view! {
            {configured}
            {warning}
            {state}
        }
        .into_any()
    }

    /// A node that failed: why, and a button connecting it again.
    fn failed(self, status: TailnetStatus) -> AnyView {
        let retry = status.hostname.map(|hostname| {
            view! {
                <Show when={move || self.changeable.get()}>
                    <button
                        type="button"
                        class="btn btn-sm"
                        disabled={move || self.outcome.busy.get()}
                        on:click={
                            let hostname = hostname.clone();
                            move |_| self.connect(hostname.clone())
                        }
                    >
                        "Connect again"
                    </button>
                </Show>
            }
        });
        Tone::Bad.notice(view! {
            <p>{status.message}</p>
            {retry}
        })
    }

    /// The dialog connecting or renaming the node. It stays open on a
    /// refusal, showing why.
    fn dialog(self) -> impl IntoView {
        view! {
            <Modal
                title={Signal::derive(move || {
                    if self.renaming.get() { "Rename tailnet node" } else { "Connect to your tailnet" }
                })}
                opened={self.opened}
                busy={self.outcome.busy}
                on_close={move |()| self.outcome.message.set(None)}
            >
                {move || self.missing.get().map(missing)}
                {text_field("Name", self.hostname)}
                <p class="muted">
                    "The node shows up on your tailnet as "
                    <code>
                        {move || {
                            let name = self.hostname.get();
                            let trimmed = name.trim();
                            let preview = if trimmed.is_empty() { DEFAULT_HOSTNAME } else { trimmed };
                            format!("{preview}.<tailnet>.ts.net")
                        }}
                    </code>
                    "."
                </p>
                {move || {
                    self.outcome.message.get()
                        .filter(|_| self.missing.get().is_none())
                        .map(|(tone, message)| tone.notice(message))
                }}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || self.outcome.busy.get() || self.missing.get().is_some()}
                        on:click={move |_| self.save()}
                    >
                        {move || {
                            match (self.outcome.busy.get(), self.renaming.get()) {
                                (true, true) => "Renaming…",
                                (true, false) => "Connecting…",
                                (false, true) => "Rename",
                                (false, false) => "Connect",
                            }
                        }}
                    </button>
                </div>
            </Modal>
        }
    }
}

/// Why the node can't connect while `program` isn't on the daemon's `PATH`,
/// and how to install it.
fn missing(program: TailscaleProgram) -> AnyView {
    Tone::Warn.notice(view! {
        <p>
            "piqueld can't run " <code>{program.as_str()}</code>
            ". " {TailscaleProgram::INSTALL}
        </p>
    })
}

/// A running node: its address, state and certificate, and what is wrong
/// with it, if anything.
fn running(name: &str, status: &TailnetStatus) -> AnyView {
    let address = status
        .url
        .clone()
        .unwrap_or_else(|| format!("https://{}", name.trim_end_matches('.')));
    let tone = if status.healthy { Tone::Ok } else { Tone::Warn };
    let problem = (!status.healthy || !status.public_url_matches)
        .then(|| Tone::Warn.notice(status.message.clone()));
    view! {
        <dl class="kv">
            <dt>"Address"</dt>
            <dd>
                <a href={address.clone()} target="_blank" rel="noopener noreferrer">
                    {address.clone()}
                </a>
            </dd>
            <dt>"State"</dt>
            <dd>{tone.badge(status.state.to_string())}</dd>
            {status.certificate_expires_at_ms.map(|at| {
                view! {
                    <dt>"Certificate"</dt>
                    <dd>"expires " {when(at)}</dd>
                }
            })}
        </dl>
        {problem}
    }
    .into_any()
}
