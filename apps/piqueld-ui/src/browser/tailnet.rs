//! The tailnet card on `/settings`: piqueld's own tailnet node, its login
//! while it connects, its address once it runs, and the dialog connecting or
//! editing it.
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
        shared: RwSignal::new(false),
        port: RwSignal::new(String::new()),
        editing: RwSignal::new(false),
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
                        "Serve the dashboard and API over HTTPS on a dedicated device or a shared tailnet node."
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
                                        disabled={move || card.missing.get() == Some(TailscaleProgram::Tailscale)}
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
                                disabled={move || card.outcome.busy.get() || card.missing.get() == Some(TailscaleProgram::Tailscale)}
                                on:click={move |_| card.edit(status.get())}
                            >
                                {move || {
                                    let failed = status.with(|status| {
                                        status
                                            .as_ref()
                                            .is_some_and(|status| status.state == BackendState::Failed)
                                    });
                                    if failed { "Connect" } else { "Edit" }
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
    /// Whether to serve on an existing node.
    shared: RwSignal<bool>,
    /// HTTPS port on that node.
    port: RwSignal<String>,
    /// Whether a node is already connected.
    editing: RwSignal<bool>,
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
        self.editing.set(
            status
                .as_ref()
                .is_some_and(|status| status.enabled && status.state != BackendState::Failed),
        );
        let port = status.as_ref().and_then(|status| status.shared_port);
        self.shared.set(port.is_some());
        self.port
            .set(port.map_or_else(|| "7846".to_owned(), |value| value.to_string()));
        let hostname = status
            .and_then(|status| status.hostname)
            .map_or_else(|| DEFAULT_HOSTNAME.to_owned(), |name| name.to_string());
        self.hostname.set(hostname);
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// Checks the selected connection and shows invalid input in the dialog.
    fn save(self) {
        let request = if self.shared.get_untracked() {
            self.port
                .get_untracked()
                .trim()
                .parse()
                .map(|shared_port| TailnetNodeRequest::Shared { shared_port })
                .map_err(|error| format!("Enter a port from 1 to 65535 ({error})."))
        } else {
            TailnetHostname::parse(self.hostname.get_untracked().trim())
                .map(|hostname| TailnetNodeRequest::Dedicated { hostname })
                .map_err(|error| error.to_string())
        };
        match request {
            Ok(request) => self.connect(request),
            Err(error) => self.outcome.message.set(Some((Tone::Bad, error))),
        }
    }

    /// Applies the chosen connection or retries a failed one.
    fn connect(self, request: TailnetNodeRequest) {
        let context = dashboard_context();
        self.outcome.run(
            async move { Client::browser().connect_tailnet(&request).await },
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
            "Stop serving this dashboard address? A dedicated node keeps its login. A shared node releases only this HTTPS port.",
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
            empty("No tailnet address connected.")
        } else if status.state == BackendState::Failed {
            self.failed(status)
        } else if let Some(url) = status.login_url.clone() {
            login_notice(
                url,
                "Log in to Tailscale",
                "Sign in to connect the dashboard. If your tailnet requires device approval, approve the new device in Tailscale.",
            )
        } else if let Some(name) = status.dns_name.clone() {
            running(&name, &status, true)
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
        let request = status
            .hostname
            .map(|hostname| TailnetNodeRequest::Dedicated { hostname })
            .or_else(|| {
                status
                    .shared_port
                    .map(|shared_port| TailnetNodeRequest::Shared { shared_port })
            });
        let retry = request.map(|request| {
            view! {
                <Show when={move || self.changeable.get()}>
                    <button
                        type="button"
                        class="btn btn-sm"
                        disabled={move || self.outcome.busy.get()}
                        on:click={
                            let request = request.clone();
                            move |_| self.connect(request.clone())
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

    /// The dialog connecting or editing the node. It stays open on a
    /// refusal, showing why.
    fn dialog(self) -> impl IntoView {
        let unavailable = move || {
            self.missing
                .get()
                .filter(|program| program.required_for(self.shared.get()))
        };
        view! {
            <Modal
                title={Signal::derive(move || {
                    if self.editing.get() { "Edit tailnet connection" } else { "Connect to your tailnet" }
                })}
                opened={self.opened}
                busy={self.outcome.busy}
                on_close={move |()| self.outcome.message.set(None)}
            >
                <div class="field">
                    <span>"Node"</span>
                    <div class="segmented" role="radiogroup" aria-label="Node">
                        {[(false, "Dedicated"), (true, "Shared")].into_iter().map(|(shared, label)| view! {
                            <label>
                                <input
                                    type="radio"
                                    name="tailnet-node"
                                    prop:checked={move || self.shared.get() == shared}
                                    on:change={move |_| {
                                        self.shared.set(shared);
                                        self.outcome.message.set(None);
                                    }}
                                />
                                {label}
                            </label>
                        }).collect_view()}
                    </div>
                </div>
                <Show when={move || self.shared.get()} fallback={move || view! {
                    {text_field("Name", self.hostname)}
                    <p class="hint">
                        "After connecting, follow the login link on the Tailnet card. Your dashboard address will be "
                        <code>{move || self.hostname.with(|name| {
                            let name = name.trim();
                            let name = if name.is_empty() { DEFAULT_HOSTNAME } else { name };
                            format!("{name}.<tailnet>.ts.net")
                        })}</code>"."
                    </p>
                }}>
                    {text_field("HTTPS port", self.port)}
                    <p class="hint">
                        "Use a free Serve port on the host’s signed-in Tailscale node. The node keeps its name and other ports."
                    </p>
                </Show>
                <p class="hint">"Connecting leaves the passkey sign-in address unchanged."</p>
                {move || unavailable().map(missing)}
                {move || {
                    self.outcome.message.get()
                        .filter(|_| unavailable().is_none())
                        .map(|(tone, message)| tone.notice(message))
                }}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || self.outcome.busy.get() || unavailable().is_some()}
                        on:click={move |_| self.save()}
                    >
                        {move || {
                            match (self.outcome.busy.get(), self.editing.get()) {
                                (true, true) => "Saving…",
                                (true, false) => "Connecting…",
                                (false, true) => "Save",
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
            {(program == TailscaleProgram::Tailscaled)
                .then_some(" Shared can still use a running Tailscale node.")}
        </p>
    })
}

/// The pending login for a dashboard or apps node.
pub(super) fn login_notice(url: String, label: &'static str, message: &'static str) -> AnyView {
    Tone::Info.notice(view! {
        <p>{message}</p>
        <div class="btn-group">
            <a class="btn btn-sm" href={url} target="_blank" rel="noopener noreferrer">{label}</a>
        </div>
    })
}

/// A running node: its address, state and certificate, and what is wrong
/// with it, if anything. When `show_url_warning` is `false` (during
/// onboarding, before choosing the dashboard address), an `auth.public_url`
/// mismatch notice is omitted.
pub(super) fn running(name: &str, status: &TailnetStatus, show_url_warning: bool) -> AnyView {
    let address = status
        .url
        .clone()
        .unwrap_or_else(|| format!("https://{}", name.trim_end_matches('.')));
    let tone = if status.healthy { Tone::Ok } else { Tone::Warn };
    let problem = (!status.healthy || (show_url_warning && !status.public_url_matches))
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
