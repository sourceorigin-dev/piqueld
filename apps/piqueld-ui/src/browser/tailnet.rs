//! The Tailscale card on `/settings`: how ready each capability Tailscale
//! gives piqueld is, the logins it waits for, and one dialog connecting or
//! editing the dashboard node and the OAuth client together.
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, Tone, checkbox, loaded, text_field, when};
use super::{UserError, access::can, confirm, dashboard_context};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{
        BackendState, SettingSource, TailnetHostname, TailnetNodeRequest, TailnetServicesRequest,
        TailnetStatus, TailnetTag, TailscaleCapability, TailscaleOverview, TailscaleProgram,
        TailscaleRequest,
    },
};
use std::time::Duration;

/// How often the card reads the overview, so a login shows promptly.
const TAILSCALE_REFRESH: Duration = Duration::from_secs(2);

/// The name the dialog suggests for a node that never connected.
const DEFAULT_HOSTNAME: &str = "piqueld";

/// The tag the dialog suggests for a new OAuth client.
const DEFAULT_TAG: &str = "tag:piqueld";

/// Tailscale's page for creating OAuth clients.
const OAUTH_CLIENTS_URL: &str = "https://login.tailscale.com/admin/settings/oauth";

/// Each capability's readiness, with buttons to connect, edit and disconnect
/// for accounts with `settings:manage`. What the configuration file sets is
/// shown, and left out of the dialog.
#[component]
pub(super) fn Tailscale() -> impl IntoView {
    let refresh = Refresh::every(TAILSCALE_REFRESH);
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().tailscale().await.user_error() }
    });
    let overview = Signal::derive(move || match data.get() {
        Some(Ok(overview)) => Some(overview),
        _ => None,
    });
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        overview: RwSignal::new(None),
        hostname: RwSignal::new(String::new()),
        oauth: RwSignal::new(false),
        client_id: RwSignal::new(String::new()),
        client_secret: RwSignal::new(String::new()),
        replace_secret: RwSignal::new(true),
        tag: RwSignal::new(String::new()),
        opened: RwSignal::new(false),
    };
    let changeable = move || {
        manage.get()
            && overview.with(|overview| {
                overview.as_ref().is_some_and(|overview| {
                    overview.dashboard.source != SettingSource::Configured
                        || overview.services.source != SettingSource::Configured
                })
            })
    };
    let connected = move || {
        overview.with(|overview| {
            overview.as_ref().is_some_and(|overview| {
                overview.dashboard.source == SettingSource::Changed || overview.services.stored
            })
        })
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Tailscale"</h3>
                    <p>"Reach the dashboard, private apps and tailnet-bound tokens on your tailnet."</p>
                    {super::ui::guide("networking/tailscale", "Tailscale guide")}
                </div>
                <Show when={changeable}>
                    <span class="btn-group btn-group-end">
                        <button
                            type="button"
                            class="btn btn-sm"
                            disabled={move || card.outcome.busy.get()}
                            on:click={move |_| card.edit(overview.get())}
                        >
                            {move || if connected() { "Edit" } else { "Connect" }}
                        </button>
                        <Show when={connected}>
                            <button
                                type="button"
                                class="btn btn-ghost btn-sm"
                                disabled={move || card.outcome.busy.get()}
                                on:click={move |_| {
                                    let (node, client) = overview.with_untracked(|overview| {
                                        overview.as_ref().map_or((false, false), |overview| {
                                            (
                                                overview.dashboard.source == SettingSource::Changed,
                                                overview.services.stored
                                                    && overview.services.source != SettingSource::Configured,
                                            )
                                        })
                                    });
                                    card.disconnect(node, client);
                                }}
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
                {loaded(data, "Loading Tailscale…", move |overview| card.body(overview, manage))}
            </div>
            {card.dialog()}
        </section>
    }
}

/// The Tailscale card's state, shared by its body and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the overview.
    refresh: Refresh,
    /// The last change's result, and whether one is being sent.
    outcome: Outcome,
    /// The overview the dialog opened on.
    overview: RwSignal<Option<TailscaleOverview>>,
    /// The dashboard node's name.
    hostname: RwSignal<String>,
    /// Whether the dialog sends an OAuth client.
    oauth: RwSignal<bool>,
    /// The OAuth client ID.
    client_id: RwSignal<String>,
    /// The OAuth client secret.
    client_secret: RwSignal<String>,
    /// Whether the dialog sends a new secret for a stored client.
    replace_secret: RwSignal<bool>,
    /// The OAuth client's tag.
    tag: RwSignal<String>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
}

impl Card {
    /// Opens the dialog on what is connected, or the suggested defaults
    /// when nothing is. A shared node keeps its port unless a name is
    /// entered.
    fn edit(self, overview: Option<TailscaleOverview>) {
        let Some(overview) = overview else {
            return;
        };
        let dashboard = &overview.dashboard;
        let hostname = match (&dashboard.hostname, dashboard.shared_port) {
            _ if dashboard.source == SettingSource::Configured => String::new(),
            (Some(name), _) => name.to_string(),
            (None, Some(_)) => String::new(),
            (None, None) if overview.services.stored => String::new(),
            (None, None) => DEFAULT_HOSTNAME.to_owned(),
        };
        self.hostname.set(hostname);
        let services = &overview.services;
        self.oauth.set(false);
        self.client_id
            .set(services.oauth_client_id.clone().unwrap_or_default());
        self.client_secret.set(String::new());
        self.replace_secret.set(!services.stored);
        let tag = match &services.tag {
            Some(tag) => tag.to_string(),
            None if services.stored => String::new(),
            None => DEFAULT_TAG.to_owned(),
        };
        self.tag.set(tag);
        self.overview.set(Some(overview));
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// Clears the secret and the dialog's notice.
    fn close(self) {
        self.client_secret.set(String::new());
        self.outcome.message.set(None);
    }

    /// The node name the dialog sends, if any.
    fn node(self) -> Result<Option<TailnetHostname>, String> {
        let name = self.hostname.get_untracked();
        let name = name.trim();
        if name.is_empty() {
            return Ok(None);
        }
        TailnetHostname::parse(name)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// The OAuth client the dialog sends, if any.
    fn client(self) -> Result<Option<TailnetServicesRequest>, String> {
        if !self.oauth.get_untracked() {
            return Ok(None);
        }
        let client_id = self.client_id.get_untracked().trim().to_owned();
        if client_id.is_empty() {
            return Err("Enter the OAuth client ID.".into());
        }
        let oauth_client_secret = if self.replace_secret.get_untracked() {
            let secret = self.client_secret.get_untracked().trim().to_owned();
            if secret.is_empty() {
                return Err("Enter the OAuth client secret.".into());
            }
            Some(secret)
        } else {
            None
        };
        let tag = self.tag.get_untracked();
        let tag = match tag.trim() {
            "" => None,
            tag => Some(TailnetTag::parse(tag).map_err(|error| error.to_string())?),
        };
        Ok(Some(TailnetServicesRequest {
            oauth_client_id: client_id,
            oauth_client_secret,
            tag,
        }))
    }

    /// Checks the dialog and connects what it names, keeping it open with
    /// the reason when the input or the daemon refuses.
    fn save(self) {
        let request = self.node().and_then(|hostname| {
            Ok(TailscaleRequest {
                hostname,
                oauth: self.client()?,
            })
        });
        match request {
            Ok(TailscaleRequest {
                hostname: None,
                oauth: None,
            }) => self.outcome.message.set(Some((
                Tone::Bad,
                "Enter a node name or an OAuth client.".into(),
            ))),
            Ok(request) => self.connect(request),
            Err(error) => self.outcome.message.set(Some((Tone::Bad, error))),
        }
    }

    /// Connects `request`.
    fn connect(self, request: TailscaleRequest) {
        let context = dashboard_context();
        self.outcome.run(
            async move { Client::browser().connect_tailscale(&request).await },
            move |_| {
                self.opened.set(false);
                self.client_secret.set(String::new());
                context.refresh.run(());
                "Saved. piqueld is connecting to Tailscale.".into()
            },
            self.refresh,
        );
    }

    /// Connects the dashboard node again with its failed `request`.
    fn retry(self, request: TailnetNodeRequest) {
        self.outcome.run(
            async move { Client::browser().connect_tailnet(&request).await },
            |_| "piqueld is connecting the dashboard node again.".into(),
            self.refresh,
        );
    }

    /// Asks, then stops the dashboard node when `node` says the API
    /// connected it, and removes the OAuth client when `client` says one is
    /// stored.
    fn disconnect(self, node: bool, client: bool) {
        const SERVICES: &str = " Existing Tailscale Services stay in Tailscale, but new private ts.net routes get none.";
        let (question, done) = match (node, client) {
            (true, true) => (
                format!(
                    "Stop the dashboard node and remove the stored OAuth client? A dedicated node keeps its login.{SERVICES}"
                ),
                "Disconnected from Tailscale.",
            ),
            (true, false) => (
                "Stop the dashboard node? A dedicated node keeps its login.".to_owned(),
                "Stopped the dashboard node.",
            ),
            (false, _) => (
                format!(
                    "Remove the stored OAuth client? Nodes log in with a link again.{SERVICES}"
                ),
                "Removed the OAuth client.",
            ),
        };
        confirm("Disconnect", question, move || {
            let context = dashboard_context();
            self.outcome.run(
                async move { Client::browser().disconnect_tailscale().await },
                move |_| {
                    context.refresh.run(());
                    done.into()
                },
                self.refresh,
            );
        });
    }

    /// What the configuration file sets, the logins waiting, each
    /// capability's readiness, and the dashboard node's address.
    fn body(self, overview: TailscaleOverview, manage: Signal<bool>) -> AnyView {
        let TailscaleOverview {
            capabilities,
            dashboard,
            services,
        } = overview;
        let pinned = [
            (dashboard.source == SettingSource::Configured)
                .then_some("The configuration file's [tailscale] sets the dashboard node."),
            (services.source == SettingSource::Configured).then_some(
                "The configuration file's [ingress.private.services] sets the OAuth client.",
            ),
        ]
        .into_iter()
        .flatten()
        .map(|message| Tone::Neutral.notice(message))
        .collect_view();
        let missing = dashboard
            .missing_program
            .filter(|_| !dashboard.enabled || dashboard.state == BackendState::Failed)
            .map(missing);
        let failed = (dashboard.enabled && dashboard.state == BackendState::Failed)
            .then(|| self.failed(&dashboard, manage));
        let logins = [
            dashboard.login_url.clone().map(|url| {
                login_notice(
                    url,
                    "Log in the dashboard node",
                    "Sign in to Tailscale to connect the dashboard node, or connect an OAuth client with a tag so piqueld logs it in.",
                )
            }),
            services.login_url.clone().map(|url| {
                login_notice(
                    url,
                    "Log in the apps node",
                    "Sign in to Tailscale to connect the apps node for private routes.",
                )
            }),
        ]
        .into_iter()
        .flatten()
        .collect_view();
        let address = dashboard
            .dns_name
            .clone()
            .map(|name| running(&name, &dashboard, true));
        let client = services.oauth_client_id.clone().map(|id| {
            view! {
                <dl class="kv">
                    <dt>"OAuth client"</dt>
                    <dd>
                        <code>{id}</code>
                        {services.tag.as_ref().map(|tag| view! { " " <code>{tag.to_string()}</code> })}
                    </dd>
                </dl>
            }
        });
        view! {
            {pinned}
            {missing}
            {failed}
            {logins}
            <ul class="status-list">
                {capabilities.into_iter().map(capability_row).collect_view()}
            </ul>
            {address}
            {client}
        }
        .into_any()
    }

    /// A dashboard node that failed: why, and a button connecting it again.
    fn failed(self, status: &TailnetStatus, manage: Signal<bool>) -> AnyView {
        let request = (status.hostname.clone())
            .map(|hostname| TailnetNodeRequest::Dedicated { hostname })
            .or_else(|| {
                (status.shared_port).map(|shared_port| TailnetNodeRequest::Shared { shared_port })
            });
        let retry = request.map(|request| {
            view! {
                <Show when={move || manage.get()}>
                    <button
                        type="button"
                        class="btn btn-sm"
                        disabled={move || self.outcome.busy.get()}
                        on:click={
                            let request = request.clone();
                            move |_| self.retry(request.clone())
                        }
                    >
                        "Connect again"
                    </button>
                </Show>
            }
        });
        Tone::Bad.notice(view! {
            <p>{status.message.clone()}</p>
            {retry}
        })
    }

    /// The dialog connecting or editing the dashboard node and the OAuth
    /// client, leaving out what the configuration file sets. It stays open
    /// on a refusal, showing why.
    fn dialog(self) -> impl IntoView {
        let read = move |pick: fn(&TailscaleOverview) -> bool| {
            self.overview
                .with(|overview| overview.as_ref().is_some_and(pick))
        };
        let node_pinned = move || read(|o| o.dashboard.source == SettingSource::Configured);
        let client_pinned = move || read(|o| o.services.source == SettingSource::Configured);
        let stored = move || read(|o| o.services.stored);
        let connected =
            move || read(|o| o.dashboard.source == SettingSource::Changed || o.services.stored);
        let shared = move || {
            self.overview
                .with(|overview| overview.as_ref().and_then(|o| o.dashboard.shared_port))
        };
        let unavailable = move || {
            let missing = self
                .overview
                .with(|overview| overview.as_ref().and_then(|o| o.dashboard.missing_program));
            missing.filter(|_| !self.hostname.with(|name| name.trim().is_empty()))
        };
        view! {
            <Modal
                title={Signal::derive(move || if connected() { "Edit Tailscale" } else { "Connect Tailscale" })}
                opened={self.opened}
                busy={self.outcome.busy}
                on_close={Callback::new(move |()| self.close())}
            >
                <Show when={move || !node_pinned()}>
                    {text_field("Dashboard node name", self.hostname)}
                    <p class="hint">
                        {move || {
                            let name = self.hostname.with(|name| name.trim().to_owned());
                            match (name.is_empty(), shared()) {
                                (true, Some(port)) => view! {
                                    {format!("The dashboard is shared on port {port} of the host's node. Enter a name to start a dedicated node instead.")}
                                }
                                .into_any(),
                                (true, None) => view! {
                                    "Enter a name to run a dashboard node. An empty name starts none."
                                }
                                .into_any(),
                                (false, _) => view! {
                                    "piqueld runs its own node for the dashboard and API. Its address will be "
                                    <code>{format!("https://{name}.<tailnet>.ts.net")}</code>
                                    ". Sign-in stays at its current address."
                                }
                                .into_any(),
                            }
                        }}
                    </p>
                </Show>
                <Show when={move || !client_pinned()}>
                    {move || checkbox(
                        if stored() { "Change the OAuth client" } else { "Log nodes in with an OAuth client" },
                        self.oauth,
                    )}
                    <div class="stack-sm" hidden={move || !self.oauth.get()}>
                        <p class="hint">
                            <a href={OAUTH_CLIENTS_URL} target="_blank" rel="noopener noreferrer">
                                "Create an OAuth client"
                            </a>
                            " with write access to "
                            <strong>"Services"</strong>", "
                            <strong>"Devices Core"</strong>" and "
                            <strong>"Auth Keys"</strong>
                            ", and give it a tag. piqueld then logs new nodes in without a link and manages Tailscale Services for private ts.net routes."
                        </p>
                        {text_field("OAuth client ID", self.client_id)}
                        <Show when={stored}>
                            {checkbox("Replace the OAuth client secret", self.replace_secret)}
                        </Show>
                        <label class="field" hidden={move || !self.replace_secret.get()}>
                            <span>"OAuth client secret"</span>
                            <input
                                type="password"
                                autocomplete="off"
                                prop:value={move || self.client_secret.get()}
                                on:input={move |event| self.client_secret.set(event_target_value(&event))}
                            />
                        </label>
                        {text_field("Tag", self.tag)}
                        <p class="hint">"Leave the tag empty to log nodes in yourself."</p>
                    </div>
                </Show>
                {move || unavailable().map(missing)}
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || self.outcome.busy.get() || unavailable().is_some()}
                        on:click={move |_| self.save()}
                    >
                        {move || match (self.outcome.busy.get(), connected()) {
                            (true, _) => "Connecting…",
                            (false, true) => "Save",
                            (false, false) => "Connect",
                        }}
                    </button>
                </div>
            </Modal>
        }
    }
}

/// One capability: its state, what was found, and what to do next.
fn capability_row(capability: TailscaleCapability) -> AnyView {
    let tone = Tone::from(capability.state);
    let next = capability
        .next_step
        .map(|step| view! { <br /> "Next step: " {step} });
    view! {
        <li class="status-row" data-tone={tone.attr()}>
            <strong>{capability.id.label()}</strong>
            {tone.badge(capability.state.as_str())}
            <span class="status-summary">{capability.message} {next}</span>
        </li>
    }
    .into_any()
}

/// Why the dashboard node can't connect while `program` isn't on the
/// daemon's `PATH`, and how to install it.
fn missing(program: TailscaleProgram) -> AnyView {
    Tone::Warn.notice(view! {
        <p>
            "piqueld can't run " <code>{program.as_str()}</code>
            ". " {TailscaleProgram::INSTALL}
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
