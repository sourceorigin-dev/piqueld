//! The GitHub card of the `/settings` page's Connections tab: the connected
//! GitHub App, with its repository access, push delivery and deliveries, and
//! connecting one through GitHub's app manifest flow, for repository access
//! alone or with push delivery. GitHub sends the browser back to this page
//! with `code` and `state` once it created the app, and with
//! `installation_id` once the app was installed. `piquelctl github connect
//! --dashboard` opens it with `github=connect`, and its `mode` and
//! `organization`.
use super::observability::{Outcome, Refresh};
use super::ui::{Icon, Modal, Tone, confirm, loaded, when};
use super::{ClientErrorExt, UserError, access::can};
use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_navigate, use_query_map};
use leptos_router::params::ParamsMap;
use piqueld_client::{
    ApiErrorCode, Client, ClientError,
    access::{GlobalPermission, Permission},
    github::{
        GithubApp, GithubAppCode, GithubAppForm, GithubAppMode, GithubAppStart, GithubCheck,
        GithubLogin, GithubPush, GithubStatus,
    },
    system::{CheckState, SettingSource},
};
use wasm_bindgen::JsCast;

/// How often the card reads the app again, for changes made elsewhere.
const REFRESH: std::time::Duration = std::time::Duration::from_secs(30);
/// The settings tab holding the connections: GitHub, DNS providers,
/// Cloudflare Tunnel and Tailscale.
pub(super) const SETTINGS: &str = "/dashboard/settings?tab=connections";
/// Why GitHub's page couldn't be opened.
const UNOPENED: &str = "Couldn't open GitHub's page.";

/// GitHub sending the browser back to the settings page, or `piquelctl`
/// sending it there to connect an app.
pub(super) enum Return {
    /// GitHub created the app: its `code` and `state` connect it.
    Created(GithubAppCode),
    /// GitHub installed the app, on the repositories chosen there.
    Installed,
    /// `piquelctl github connect --dashboard` asks to connect an app, with
    /// these choices.
    Connect {
        /// What the app does, when chosen.
        mode: Option<GithubAppMode>,
        /// The organization to create it in, when chosen.
        organization: Option<String>,
    },
}

impl Return {
    /// The return the settings page's `query` holds: `code` and `state`,
    /// `installation_id`, or `github=connect` with `mode` and
    /// `organization`; `None` for none of them.
    pub(super) fn parse(query: &ParamsMap) -> Option<Self> {
        if let Some((code, state)) = query.get("code").zip(query.get("state")) {
            return Some(Self::Created(GithubAppCode { code, state }));
        }
        if query.get("installation_id").is_some() {
            return Some(Self::Installed);
        }
        (query.get("github").as_deref() == Some("connect")).then(|| Self::Connect {
            mode: match query.get("mode").as_deref() {
                Some("repositories") => Some(GithubAppMode::Repositories),
                Some("push") => Some(GithubAppMode::Push),
                _ => None,
            },
            organization: query.get("organization"),
        })
    }
}

/// The GitHub integration card: shows the connected app with links to choose
/// repositories and open its settings on GitHub, what GitHub reports about
/// it, and, for accounts with `settings:manage`, turning its push delivery on
/// or off; or a setup dialog creating one on a personal account or
/// organization. Back from GitHub, it connects the app GitHub created, or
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
    let app = move || data.get()?.ok()?.app;
    let checked = LocalResource::new(move || {
        let status = data.get().and_then(Result::ok);
        async move {
            let status = status?;
            let app = status.app.clone()?;
            let answer = Client::browser().check_github_app().await;
            let unusable = matches!(&answer, Err(ClientError::Api { error, .. })
                if error.code == ApiErrorCode::GithubRefused
                    || error.code == ApiErrorCode::SecretStorageUnavailable);
            let result = answer
                .user_error()
                .and_then(|check| check.for_status(&status).map_err(str::to_owned));
            Some((app, result, unusable))
        }
    });
    let check = Signal::derive(move || {
        let (checked_app, result, _) = checked.get().flatten()?;
        (app()? == checked_app).then_some(result)
    });
    let unusable = Signal::derive(move || matches!(checked.get().flatten(), Some((.., true))));
    let opened = RwSignal::new(false);
    let in_organization = RwSignal::new(false);
    let organization = RwSignal::new(String::new());
    let mode = RwSignal::new(None::<GithubAppMode>);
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
            Return::Connect {
                mode: chosen,
                organization: named,
            } => {
                mode.set(chosen);
                if let Some(named) = named {
                    in_organization.set(true);
                    organization.set(named);
                }
                opened.set(true);
            }
        }
    }

    view! {
        <section class="card card-flush" id="github">
            <CardHeader data={data} check={check} unusable={unusable} manage={manage} connect={Callback::new(move |()| {
                outcome.message.set(None);
                opened.set(true);
            })} />
            <Modal title="Connect GitHub" opened={opened} busy={outcome.busy}
                on_close={Callback::new(move |()| {
                    in_organization.set(false);
                    organization.set(String::new());
                    mode.set(None);
                    outcome.message.set(None);
                })}
            >
                <Show when={move || opened.get()}>
                    <Create in_organization={in_organization} organization={organization} mode={mode}
                        webhook_url={Signal::derive(move || {
                            data.get().and_then(Result::ok).and_then(|status| status.webhook_url)
                        })}
                        outcome={outcome} />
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
                move |status| match status.app.clone() {
                    Some(app) => {
                        view! { <Connected app={app} status={status} check={check} manage={manage} outcome={outcome} refresh={refresh} /> }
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

/// Card header: GitHub mark, the badge of [`GithubStatus::readiness`] over the
/// card's own check, and quick links once an app is connected.
#[component]
fn CardHeader(
    /// Opens the setup dialog.
    connect: Callback<()>,
    /// Whether this account can connect an app.
    manage: Signal<bool>,
    /// The loaded GitHub connection status.
    data: LocalResource<Result<GithubStatus, String>>,
    /// The live check verifies the configured app before showing its links.
    check: Signal<Option<Result<GithubCheck, String>>>,
    /// Whether the live check found that the app's credentials don't work or
    /// can't be read.
    unusable: Signal<bool>,
) -> impl IntoView {
    let app = Memo::new(move |_| {
        data.get()
            .and_then(Result::ok)
            .filter(|status| {
                status.source != SettingSource::Configured || matches!(check.get(), Some(Ok(_)))
            })
            .and_then(|status| status.app)
    });
    let status_badge = move || match data.get() {
        Some(Ok(status)) if status.app.is_some() => Some(match check.get() {
            None => Tone::Pending.badge("Checking"),
            Some(Err(_))
                if unusable.get() || status.readiness(None).state == Some(CheckState::Degraded) =>
            {
                Tone::Warn.badge("Needs attention")
            }
            Some(Err(_)) => Tone::Warn.badge("Unconfirmed"),
            Some(Ok(check)) => match status.readiness(Some(&check)).state {
                Some(CheckState::Ready) => Tone::Ok.badge("Connected"),
                Some(CheckState::Pending) => Tone::Pending.badge("Waiting for a push"),
                _ => Tone::Warn.badge("Needs attention"),
            },
        }),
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

/// The connected app's status rows: the app, the repositories it reads, its
/// push delivery and its latest delivery, from piqueld and, read live, from
/// GitHub; and its footer turning push delivery on or off and disconnecting
/// it.
#[component]
fn Connected(
    /// The app.
    app: GithubApp,
    /// The daemon's GitHub connection the app is part of.
    status: GithubStatus,
    /// What GitHub reports about the app; `None` until asked.
    check: Signal<Option<Result<GithubCheck, String>>>,
    /// Whether the account may change it.
    manage: Signal<bool>,
    /// Shows how a change went.
    outcome: Outcome,
    /// Reloads the card once it changed.
    refresh: Refresh,
) -> impl IntoView {
    let check = move || check.get();
    let push = status.push().unwrap_or(GithubPush::Off);
    let (push_tone, push_state) = match push {
        GithubPush::Off => (Tone::Neutral, "Off"),
        GithubPush::NoHostname => (Tone::Warn, "Not received"),
        GithubPush::Waiting => (Tone::Pending, "Waiting"),
        GithubPush::Receiving(_) => (Tone::Ok, "Receiving"),
    };
    let configured = status.source == SettingSource::Configured;
    let saved = status.overrides_stored;
    let push_next = match (push, &status.webhook_url) {
        (GithubPush::Off, None) if configured => {
            "To enable pushes, set a webhook hostname on the Networking tab, then set the URL and secret in the app's settings on GitHub and github.app.webhook_secret_file in the configuration file. Restart piqueld."
        }
        (GithubPush::Off, None) => {
            "To deploy pushes within seconds, set a webhook hostname on the Networking tab's Addresses card, then turn push delivery on."
        }
        (GithubPush::Off, Some(_)) => "",
        (GithubPush::NoHostname, _) if configured => {
            "Set a webhook hostname on the Networking tab, then enter the webhook URL in the app's settings on GitHub."
        }
        (GithubPush::NoHostname, _) => {
            "Set a webhook hostname on the Networking tab's Addresses card, then update the webhook, or turn push delivery off."
        }
        (GithubPush::Waiting | GithubPush::Receiving(_), _) => {
            status.webhook_readiness().unwrap_or_default()
        }
    };
    let page_url = app.page_url();
    let owner = format!("@{}", app.owner);
    let owner_kind = if app.organization {
        "Organization"
    } else {
        "Personal"
    };
    let stored = StoredValue::new((app.clone(), status.clone()));
    let action = if configured {
        "Delete saved app"
    } else {
        "Disconnect"
    };
    let disconnect = move |_| {
        let (app, _) = stored.get_value();
        let message = if configured {
            "Delete the saved GitHub App credentials? The configured app stays in use.".to_owned()
        } else {
            format!(
                "Disconnect {}? piqueld stops reading private repositories through it and receiving its pushes. The app stays on GitHub.",
                app.slug
            )
        };
        confirm(action, message, move || {
            outcome.run(
                async move { Client::browser().disconnect_github_app().await },
                move |app| {
                    if configured {
                        format!("Deleted the saved GitHub App {}.", app.slug)
                    } else {
                        format!(
                            "Disconnected {}. Delete it in its settings on GitHub: {}",
                            app.slug,
                            app.settings_url()
                        )
                    }
                },
                refresh,
            );
        });
    };
    let enable = move |_| {
        outcome.run(
            async move { Client::browser().enable_github_webhook().await },
            |change| {
                if change.activate {
                    format!(
                        "Pointed {}'s webhook at piqueld. Unless the webhook is already Active and subscribed to Push, turn both on, which GitHub's API can't: open App settings, select Active under Webhook and Push under Subscribe to events, then Save changes.",
                        change.app.slug
                    )
                } else {
                    format!("Pointed {}'s webhook at piqueld's webhook URL.", change.app.slug)
                }
            },
            refresh,
        );
    };
    let disable = move |_| {
        let (app, _) = stored.get_value();
        let message = format!(
            "Turn off push delivery of {}? piqueld refuses its deliveries, and applications that deploy on push with the webhook stop following pushes. It keeps reading repositories.",
            app.slug
        );
        confirm("Turn off push delivery", message, move || {
            outcome.run(
                async move { Client::browser().disable_github_webhook().await },
                |app| {
                    format!(
                        "Turned off push delivery of {}. Clear Active under Webhook in its App settings on GitHub, so it stops sending them.",
                        app.slug
                    )
                },
                refresh,
            );
        });
    };
    let mismatch = move || {
        let (app, status) = stored.get_value();
        app.webhook
            && status.webhook_url.is_some()
            && matches!(check(), Some(Ok(check)) if !check.webhook_matches(&status))
    };
    let refused = move || {
        let (app, status) = stored.get_value();
        app.webhook
            && status.webhook_url.is_some()
            && matches!(check(), Some(Ok(check))
                if check.latest_delivery.as_ref().is_some_and(|delivery| delivery.status_code == 401))
    };
    let has_hostname = status.webhook_url.is_some();
    let webhook = app.webhook;
    let last_delivery = match push {
        GithubPush::Receiving(at_ms) => Some(at_ms),
        _ => None,
    };
    view! {
        <ul class="status-list">
            <li class="status-row">
                <strong>"GitHub App"</strong>
                {move || {
                    let name = view! { <code>{app.name.clone()}</code> };
                    if configured && !matches!(check(), Some(Ok(_))) {
                        return name.into_any();
                    }
                    view! {
                        <a class="integration-link" href={page_url.clone()} target="_blank" rel="noreferrer">
                            {name} {Icon::ExternalLink.view()}
                        </a>
                    }.into_any()
                }}
                <span class="status-summary integration-owner">
                    <span>{owner}</span>
                    <span class="tag">{owner_kind}</span>
                </span>
            </li>
            {move || {
                let (tone, state, summary) = match check() {
                    None => (Tone::Pending, "Checking", "Asking GitHub where the app is installed…".to_owned()),
                    Some(Err(message)) => (Tone::Warn, "Unknown", format!("Couldn't ask GitHub: {message}")),
                    Some(Ok(check)) => repository_access(&check),
                };
                view! {
                    <li class="status-row" data-tone={tone.attr()}>
                        <strong>"Repository access"</strong>
                        {tone.badge(state)}
                        <span class="status-summary">{summary}</span>
                    </li>
                }
            }}
            <li class="status-row" data-tone={push_tone.attr()}>
                <strong>"Push delivery"</strong>
                {push_tone.badge(push_state)}
                <span class="status-summary">
                    {push.summary()}
                    {(!push_next.is_empty()).then(|| format!(" {push_next}"))}
                    {move || {
                        let expected = status.webhook_url.as_ref()?;
                        if configured && !webhook {
                            return Some(format!(" To enable pushes, use {expected} in the app's settings on GitHub, set the same secret there and in github.app.webhook_secret_file, then restart piqueld."));
                        }
                        let current = check()?.ok()?.webhook_url;
                        if configured && current.as_ref() != Some(expected) {
                            let actual = current.map_or_else(
                                || "GitHub has no webhook URL.".to_owned(),
                                |url| format!("GitHub delivers to {url}."),
                            );
                            return Some(format!(" {actual} Use {expected} in the app's settings on GitHub."));
                        }
                        mismatch().then(|| current.map_or_else(
                            || " GitHub has no webhook URL for it: update the webhook.".to_owned(),
                            |url| format!(" GitHub delivers to {url}: update the webhook."),
                        ))
                    }}
                    {move || {
                        let unsubscribed: Vec<_> = check()
                            .and_then(Result::ok)
                            .map_or_else(Vec::new, |check| check.installations)
                            .into_iter()
                            .filter(|installation| !installation.push)
                            .map(|installation| installation.account)
                            .collect();
                        (webhook && !unsubscribed.is_empty()).then(|| format!(
                            " GitHub sends no push events to {}: in App settings, select Active under Webhook and Push under Subscribe to events.",
                            unsubscribed.join(", ")
                        ))
                    }}
                </span>
            </li>
            {move || {
                let latest = check();
                let listed = matches!(&latest, Some(Ok(check)) if check.latest_delivery.is_some());
                (webhook || listed).then(|| {
                    let (tone, state, summary) = match latest {
                        None => (Tone::Pending, "Checking", "Asking GitHub for its latest delivery…".to_owned()),
                        Some(Err(message)) => (Tone::Warn, "Unknown", format!("Couldn't ask GitHub: {message}")),
                        Some(Ok(GithubCheck { latest_delivery: None, .. })) => (Tone::Neutral, "None", "GitHub lists no delivery yet. Push to a repository the app is installed on.".to_owned()),
                        Some(Ok(GithubCheck { latest_delivery: Some(delivery), .. })) => match delivery.hint(status.source) {
                            None => (
                                Tone::Ok,
                                "Delivered",
                                format!("GitHub delivered {} at {}: {} {}.", delivery.event, delivery.delivered_at, delivery.status_code, delivery.status),
                            ),
                            Some(hint) => (
                                Tone::Bad,
                                "Failed",
                                format!("{}. {hint}.", delivery.failure()),
                            ),
                        },
                    };
                    view! {
                        <li class="status-row" data-tone={tone.attr()}>
                            <strong>"Latest delivery"</strong>
                            {tone.badge(state)}
                            <span class="status-summary">
                                {summary}
                                {last_delivery.map(|at_ms| view! { " piqueld last accepted one " {when(at_ms)} "." })}
                            </span>
                        </li>
                    }
                })
            }}
        </ul>
        <footer class="integration-foot">
            <span class="muted">
                {match (configured, saved) {
                    (false, _) => view! { "Connected " {when(app.connected_at_ms)} }.into_any(),
                    (true, false) => "Set in the configuration file".into_any(),
                    (true, true) => "Set in the configuration file, over a saved app".into_any(),
                }}
            </span>
            <Show when={move || manage.get() && (!configured || saved)}>
                <div class="btn-group">
                    {(!configured && !webhook && has_hostname).then(|| view! {
                        <button type="button" class="btn btn-sm btn-primary"
                            disabled={move || outcome.busy.get()} on:click={enable}>
                            "Turn on push delivery"
                        </button>
                    })}
                    <Show when={move || !configured && (mismatch() || refused())}>
                        <button type="button" class="btn btn-sm btn-primary"
                            disabled={move || outcome.busy.get()} on:click={enable}>
                            "Update webhook"
                        </button>
                    </Show>
                    {(!configured && webhook).then(|| view! {
                        <button type="button" class="btn btn-sm"
                            disabled={move || outcome.busy.get()} on:click={disable}>
                            "Turn off push delivery"
                        </button>
                    })}
                    <button
                        type="button"
                        class="btn btn-sm btn-danger"
                        disabled={move || outcome.busy.get()}
                        on:click={disconnect}
                    >
                        {action}
                    </button>
                </div>
            </Show>
        </footer>
    }
}

/// The repository access `check` reports: its tone, state and summary.
fn repository_access(check: &GithubCheck) -> (Tone, &'static str, String) {
    if check.installations.is_empty() {
        return (
            Tone::Warn,
            "Not installed",
            "Choose repositories to install the app on an account.".to_owned(),
        );
    }
    let accounts: Vec<_> = check
        .installations
        .iter()
        .map(|installation| {
            format!(
                "{} ({}{})",
                installation.account,
                if installation.all_repositories {
                    "all repositories"
                } else {
                    "selected repositories"
                },
                if installation.suspended {
                    ", suspended"
                } else {
                    ""
                }
            )
        })
        .collect();
    let suspended = check
        .installations
        .iter()
        .all(|installation| installation.suspended);
    (
        if suspended { Tone::Warn } else { Tone::Ok },
        if suspended { "Suspended" } else { "Installed" },
        format!("Reads repositories of {}.", accounts.join(", ")),
    )
}

/// Creates the app on GitHub: on the signed-in personal account, or on the
/// named organization, for repository access alone or with push delivery,
/// which needs `webhook_url`.
#[component]
fn Create(
    /// Whether the app will be created on an organization, kept across refreshes.
    in_organization: RwSignal<bool>,
    /// The organization typed, kept across refreshes.
    organization: RwSignal<String>,
    /// What the app does, once chosen; push delivery while piqueld has a
    /// webhook URL, else repository access, until then.
    mode: RwSignal<Option<GithubAppMode>>,
    /// The URL GitHub would deliver pushes to; none without a webhook
    /// hostname.
    webhook_url: Signal<Option<String>>,
    /// Shows why GitHub's page couldn't be opened.
    outcome: Outcome,
) -> impl IntoView {
    let chosen = move || {
        mode.get().unwrap_or(if webhook_url.get().is_some() {
            GithubAppMode::Push
        } else {
            GithubAppMode::Repositories
        })
    };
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
        let mode = mode.get_untracked();
        outcome.busy.set(true);
        outcome.message.set(None);
        leptos::task::spawn_local(async move {
            let started = Client::browser()
                .start_github_app(&GithubAppStart {
                    organization,
                    mode,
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
            <div class="field">
                <span>"What it does"</span>
                <div class="address-choices" role="radiogroup" aria-label="What it does">
                    <label class="address-choice">
                        <span class="address-choice-head">
                            <input type="radio" name="github-mode"
                                prop:checked={move || chosen() == GithubAppMode::Repositories}
                                on:change={move |_| mode.set(Some(GithubAppMode::Repositories))} />
                            "Repository access"
                        </span>
                        <span class="address-choice-note">
                            "piqueld reads the repositories you choose. To follow pushes, applications that deploy on push must poll."
                        </span>
                    </label>
                    <label class="address-choice">
                        <span class="address-choice-head">
                            <input type="radio" name="github-mode"
                                disabled={move || webhook_url.get().is_none()}
                                prop:checked={move || chosen() == GithubAppMode::Push}
                                on:change={move |_| mode.set(Some(GithubAppMode::Push))} />
                            "Repository access and push delivery"
                        </span>
                        <span class="address-choice-note">
                            {move || match webhook_url.get() {
                                Some(url) => format!("GitHub also reports each push to {url}, so applications deploy it within seconds."),
                                None => "Needs a webhook hostname that GitHub can reach: set one on the Networking tab's Addresses card first. You can turn push delivery on later without a new app.".to_owned(),
                            }}
                        </span>
                    </label>
                </div>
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
