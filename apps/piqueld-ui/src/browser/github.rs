//! The GitHub card of the `/settings` page's Integrations tab: the connected
//! GitHub App, and connecting one through GitHub's app manifest flow. GitHub
//! sends the browser back to this page with `code` and `state` once it
//! created the app, and with `installation_id` once the app was installed.
use super::observability::{Outcome, Refresh};
use super::ui::{Icon, Modal, Tone, confirm, loaded, when};
use super::{ClientErrorExt, UserError, access::can};
use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_navigate, use_query_map};
use leptos_router::params::ParamsMap;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    github::{GithubApp, GithubAppCode, GithubAppForm, GithubAppStart, GithubLogin, GithubStatus},
};
use wasm_bindgen::JsCast;

/// How often the card reads the app again, for changes made elsewhere.
const REFRESH: std::time::Duration = std::time::Duration::from_secs(30);
/// The settings tab holding the integrations: GitHub, the addresses, DNS
/// providers, Cloudflare Tunnel and Tailscale.
pub(super) const SETTINGS: &str = "/dashboard/settings?tab=integrations";
/// Why GitHub's page couldn't be opened.
const UNOPENED: &str = "Couldn't open GitHub's page.";

/// GitHub sending the browser back to the settings page.
pub(super) enum Return {
    /// GitHub created the app: its `code` and `state` connect it.
    Created(GithubAppCode),
    /// GitHub installed the app, on the repositories chosen there.
    Installed,
}

impl Return {
    /// The return the settings page's `query` holds: `code` and `state`, or
    /// `installation_id`; `None` when GitHub didn't send the browser back.
    pub(super) fn parse(query: &ParamsMap) -> Option<Self> {
        match query.get("code").zip(query.get("state")) {
            Some((code, state)) => Some(Self::Created(GithubAppCode { code, state })),
            None => query.get("installation_id").map(|_| Self::Installed),
        }
    }
}

/// The GitHub integration card: shows the connected app with links to choose
/// repositories and open its settings on GitHub, or, for accounts with
/// `settings:manage`, a compact setup panel creating one on a personal account
/// or organization. Back from GitHub, it connects the app GitHub created, or
/// notes that it was installed, then drops GitHub's query.
#[component]
pub(super) fn GithubCard() -> impl IntoView {
    let refresh = Refresh::every(REFRESH);
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    let outcome = Outcome::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().github().await.user_error() }
    });
    let opened = RwSignal::new(false);
    let in_organization = RwSignal::new(false);
    let organization = RwSignal::new(String::new());
    let query = use_query_map().get_untracked();
    if let Some(returned) = Return::parse(&query) {
        use_navigate()(
            SETTINGS,
            NavigateOptions {
                replace: true,
                ..NavigateOptions::default()
            },
        );
        match returned {
            Return::Created(code) => outcome.run(
                async move { Client::browser().connect_github_app(&code).await },
                |app| {
                    format!(
                        "Connected {}. Choose the repositories it may read.",
                        app.slug
                    )
                },
                refresh,
            ),
            Return::Installed => outcome.message.set(Some((
                Tone::Ok,
                "Saved the repositories the GitHub App may read.".into(),
            ))),
        }
    }

    view! {
        <section class="card card-flush" id="github">
            <CardHeader data={data} manage={manage} connect={Callback::new(move |()| {
                outcome.message.set(None);
                opened.set(true);
            })} />
            <Modal title="Connect GitHub" opened={opened} busy={outcome.busy}
                on_close={Callback::new(move |()| {
                    in_organization.set(false);
                    organization.set(String::new());
                    outcome.message.set(None);
                })}
            >
                <Show when={move || opened.get()}>
                    <Create in_organization={in_organization} organization={organization} outcome={outcome} />
                    {move || outcome.message.get().map(|(tone, message)| tone.notice(message))}
                </Show>
            </Modal>
            {move || {
                if opened.get() { return None; }
                outcome
                    .message
                    .get()
                    .map(|(tone, message)| {
                        view! { <div class="integration-notice">{tone.notice(message)}</div> }
                    })
            }}
            {loaded(
                data,
                "Loading the GitHub App…",
                move |status| match status.app {
                    Some(app) => {
                        view! { <Connected app={app} manage={manage} outcome={outcome} refresh={refresh} /> }
                            .into_any()
                    }
                    None if manage.get() => ().into_any(),
                    None => {
                        view! {
                            <div class="integration-body">
                                <p class="muted">
                                    "No GitHub App is connected. An administrator with settings:manage can connect one."
                                </p>
                            </div>
                        }
                            .into_any()
                    }
                },
            )}
        </section>
    }
}

/// Card header: GitHub mark, connection badge, and quick links once an app is
/// connected.
#[component]
fn CardHeader(
    /// Opens the setup dialog.
    connect: Callback<()>,
    /// Whether this account can connect an app.
    manage: Signal<bool>,
    /// The loaded GitHub connection status.
    data: LocalResource<Result<GithubStatus, String>>,
) -> impl IntoView {
    let app = Memo::new(move |_| {
        data.get()
            .and_then(Result::ok)
            .and_then(|status| status.app)
    });
    let status_badge = move || match data.get() {
        Some(Ok(status)) if status.app.is_some() => Some(Tone::Ok.badge("Connected")),
        Some(Ok(_)) => Some(Tone::Neutral.badge("Not connected")),
        _ => None,
    };
    view! {
        <header class="integration-head">
            <div class="integration-brand">
                <span class="integration-mark" aria-hidden="true">
                    {Icon::GitHub.view()}
                </span>
                <div class="integration-title">
                    <div class="integration-heading">
                        <h3>"GitHub"</h3>
                        {status_badge}
                    </div>
                    <p>"Read private repositories and deploy on push."</p>
                    {super::ui::guide("applications/github", "GitHub setup")}
                </div>
            </div>
            <Show when={move || manage.get() && data.with(|status| matches!(status, Some(Ok(status)) if status.app.is_none()))}>
                <button type="button" class="btn btn-sm" aria-haspopup="dialog"
                    on:click={move |_| connect.run(())}>"Connect GitHub"</button>
            </Show>
            {move || {
                app.get().map(|app| {
                    view! {
                        <div class="btn-group">
                            <a class="btn btn-sm btn-primary" href={app.install_url()}>
                                "Choose repositories"
                            </a>
                            <a
                                class="btn btn-sm"
                                href={app.settings_url()}
                                target="_blank"
                                rel="noreferrer"
                            >
                                "App settings"
                                {Icon::ExternalLink.view()}
                            </a>
                        </div>
                    }
                })
            }}
        </header>
    }
}

/// The connected app's status rows and its footer with the disconnect action.
#[component]
fn Connected(
    /// The app.
    app: GithubApp,
    /// Whether the account may disconnect it.
    manage: Signal<bool>,
    /// Shows how disconnecting went.
    outcome: Outcome,
    /// Reloads the card once it is disconnected.
    refresh: Refresh,
) -> impl IntoView {
    let (webhook_tone, webhook_state, webhook_summary) = if app.webhook {
        (
            Tone::Ok,
            "Active",
            "GitHub delivers pushes to the daemon's webhook hostname.",
        )
    } else {
        (
            Tone::Warn,
            "Not configured",
            "The daemon had no webhook hostname when this app was created.",
        )
    };
    let owner = format!("@{}", app.owner);
    let owner_kind = if app.organization {
        "Organization"
    } else {
        "Personal"
    };
    let disconnect = StoredValue::new(app.clone());
    let disconnect = move |_| {
        let app = disconnect.get_value();
        let message = format!(
            "Disconnect {}? piqueld stops reading private repositories through it and receiving its pushes. The app stays on GitHub.",
            app.slug
        );
        confirm("Disconnect", message, move || {
            outcome.run(
                async move { Client::browser().disconnect_github_app().await },
                |app| {
                    format!(
                        "Disconnected {}. Delete it in its settings on GitHub: {}",
                        app.slug,
                        app.settings_url()
                    )
                },
                refresh,
            );
        });
    };
    view! {
        <ul class="status-list">
            <li class="status-row">
                <strong>"GitHub App"</strong>
                <a
                    class="integration-link"
                    href={app.page_url()}
                    target="_blank"
                    rel="noreferrer"
                >
                    <code>{app.name.clone()}</code>
                    {Icon::ExternalLink.view()}
                </a>
                <span class="status-summary integration-owner">
                    <span>{owner}</span>
                    <span class="tag">{owner_kind}</span>
                </span>
            </li>
            <li class="status-row" data-tone={webhook_tone.attr()}>
                <strong>"Push webhooks"</strong>
                {webhook_tone.badge(webhook_state)}
                <span class="status-summary">{webhook_summary}</span>
            </li>
        </ul>
        <footer class="integration-foot">
            <span class="muted">
                "Connected "
                {when(app.connected_at_ms)}
            </span>
            <Show when={move || manage.get()}>
                <button
                    type="button"
                    class="btn btn-sm btn-danger"
                    disabled={move || outcome.busy.get()}
                    on:click={disconnect}
                >
                    "Disconnect"
                </button>
            </Show>
        </footer>
    }
}

/// Creates the app on GitHub: on the signed-in personal account, or on the
/// named organization.
#[component]
fn Create(
    /// Whether the app will be created on an organization, kept across refreshes.
    in_organization: RwSignal<bool>,
    /// The organization typed, kept across refreshes.
    organization: RwSignal<String>,
    /// Shows why GitHub's page couldn't be opened.
    outcome: Outcome,
) -> impl IntoView {
    let create = move |_| {
        let organization = if in_organization.get_untracked() {
            let name = organization.get_untracked();
            let name = name.trim();
            if name.is_empty() {
                outcome.message.set(Some((
                    Tone::Bad,
                    "Enter a GitHub organization name.".into(),
                )));
                return;
            }
            if let Ok(login) = GithubLogin::parse(name) {
                Some(login)
            } else {
                let message = format!("{name:?} isn't a GitHub organization name.");
                outcome.message.set(Some((Tone::Bad, message)));
                return;
            }
        } else {
            None
        };
        outcome.busy.set(true);
        outcome.message.set(None);
        leptos::task::spawn_local(async move {
            let started = Client::browser()
                .start_github_app(&GithubAppStart {
                    organization,
                    mode: None,
                    loopback_port: None,
                })
                .await
                .map_err(|error| error.user_message());
            if let Err(message) = started.and_then(|form| post(&form)) {
                outcome.message.set(Some((Tone::Bad, message)));
                outcome.busy.set(false);
            }
        });
    };
    view! {
        <div class="stack">
            <div class="integration-scope">
                <div class="field">
                    <span>"Account type"</span>
                    <div class="segmented" role="radiogroup" aria-label="Account type">
                        <label>
                            <input
                                type="radio"
                                name="github-account-type"
                                prop:checked={move || !in_organization.get()}
                                on:change={move |_| {
                                    in_organization.set(false);
                                    outcome.message.set(None);
                                }}
                            />
                            "Personal account"
                        </label>
                        <label>
                            <input
                                type="radio"
                                name="github-account-type"
                                prop:checked={move || in_organization.get()}
                                on:change={move |_| {
                                    in_organization.set(true);
                                    outcome.message.set(None);
                                }}
                            />
                            "Organization"
                        </label>
                    </div>
                </div>
                <Show when={move || in_organization.get()}>
                    <label class="field integration-org">
                        <span>"Organization name"</span>
                        <input
                            type="text"
                            placeholder="example"
                            autocomplete="off"
                            spellcheck="false"
                            prop:value={move || organization.get()}
                            on:input={move |event| organization.set(event_target_value(&event))}
                        />
                    </label>
                </Show>
            </div>
            <div class="integration-cta">
                <button
                    type="button"
                    class="btn btn-primary"
                    disabled={move || outcome.busy.get()}
                    on:click={create}
                >
                    {Icon::GitHub.view()}
                    "Create GitHub App"
                </button>
                <span class="hint">
                    "Creates a private app on GitHub, then lets you choose which repositories it can access."
                </span>
            </div>
        </div>
    }
}

/// Posts `form` to GitHub from this page, which leaves it for GitHub's.
fn post(form: &GithubAppForm) -> Result<(), String> {
    let failed = |_| UNOPENED.to_owned();
    let document = web_sys::window()
        .and_then(|window| window.document())
        .ok_or_else(|| UNOPENED.to_owned())?;
    let element = document.create_element("form").map_err(failed)?;
    element.set_attribute("method", "post").map_err(failed)?;
    element.set_attribute("action", &form.url).map_err(failed)?;
    element.set_attribute("hidden", "").map_err(failed)?;
    let input = document.create_element("input").map_err(failed)?;
    input.set_attribute("type", "hidden").map_err(failed)?;
    input.set_attribute("name", "manifest").map_err(failed)?;
    input
        .set_attribute("value", &form.manifest)
        .map_err(failed)?;
    element.append_child(&input).map_err(failed)?;
    let body = document.body().ok_or_else(|| UNOPENED.to_owned())?;
    body.append_child(&element).map_err(failed)?;
    element
        .unchecked_into::<web_sys::HtmlFormElement>()
        .submit()
        .map_err(failed)
}
