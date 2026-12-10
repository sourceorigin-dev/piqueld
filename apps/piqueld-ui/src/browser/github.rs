//! The GitHub card of the `/settings` page: the connected GitHub App, and
//! connecting one through GitHub's app manifest flow. GitHub sends the
//! browser back to this page with `code` and `state` once it created the
//! app, and with `installation_id` once the app was installed.
use super::observability::{Outcome, Refresh};
use super::ui::{Tone, confirm, key_values, loaded, when};
use super::{ClientErrorExt, UserError, access::can};
use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_navigate, use_query_map};
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    github::{GithubApp, GithubAppCode, GithubAppForm, GithubAppStart, GithubLogin},
};
use wasm_bindgen::JsCast;

/// How often the card reads the app again, for changes made elsewhere.
const REFRESH: std::time::Duration = std::time::Duration::from_secs(30);
/// This page's path, which GitHub returns to.
const SETTINGS: &str = "/dashboard/settings";
/// Why GitHub's page couldn't be opened.
const UNOPENED: &str = "Couldn't open GitHub's page.";

/// The GitHub card: the connected app with links to install it and to its
/// settings on GitHub, or, for accounts with `settings:manage`, a form
/// creating one. Back from GitHub, it connects the app GitHub created, or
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
    let organization = RwSignal::new(String::new());
    let query = use_query_map().get_untracked();
    let code = query.get("code").zip(query.get("state"));
    if code.is_some() || query.get("installation_id").is_some() {
        use_navigate()(
            SETTINGS,
            NavigateOptions {
                replace: true,
                ..NavigateOptions::default()
            },
        );
        match code {
            Some((code, state)) => outcome.run(
                async move {
                    Client::browser()
                        .connect_github_app(&GithubAppCode { code, state })
                        .await
                },
                |app| {
                    format!(
                        "Connected {}. Choose the repositories it may read.",
                        app.slug
                    )
                },
                refresh,
            ),
            None => outcome.message.set(Some((
                Tone::Ok,
                "Saved the repositories the GitHub App may read.".into(),
            ))),
        }
    }
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"GitHub"</h3>
                    <p>
                        "Read private repositories, and deploy on push, through a GitHub App instead of SSH keys and webhooks."
                    </p>
                </div>
            </header>
            <div class="stack-sm">
                {move || outcome.message.get().map(|(tone, message)| tone.notice(message))}
                {loaded(
                    data,
                    "Loading the GitHub App…",
                    move |status| match status.app {
                        Some(app) => {
                            view! { <Connected app={app} manage={manage} outcome={outcome} refresh={refresh} /> }
                                .into_any()
                        }
                        None if manage.get() => {
                            view! { <Create organization={organization} outcome={outcome} /> }
                                .into_any()
                        }
                        None => view! { <p class="empty">"No GitHub App is connected."</p> }.into_any(),
                    },
                )}
            </div>
        </section>
    }
}

/// The connected app, with links to install it and to its settings on
/// GitHub, and a button disconnecting it.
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
    let pushes = if app.webhook {
        "Reported to the webhook hostname"
    } else {
        "Not reported: the daemon had no webhook hostname when the app was created"
    };
    let owner = format!(
        "{} ({})",
        app.owner,
        if app.organization {
            "organization"
        } else {
            "account"
        }
    );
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
        {key_values([
            (
                "App",
                view! {
                    <a href={app.page_url()} target="_blank" rel="noreferrer">
                        {app.name.clone()}
                    </a>
                }
                    .into_any(),
            ),
            ("Owner", owner.into_any()),
            ("Pushes", pushes.into_any()),
            ("Connected", when(app.connected_at_ms)),
        ])}
        <div class="form-actions">
            <a class="btn btn-primary" href={app.install_url()}>
                "Choose repositories"
            </a>
            <a class="btn" href={app.settings_url()} target="_blank" rel="noreferrer">
                "App settings on GitHub"
            </a>
            <Show when={move || manage.get()}>
                <button
                    type="button"
                    class="btn btn-ghost"
                    disabled={move || outcome.busy.get()}
                    on:click={disconnect}
                >
                    "Disconnect"
                </button>
            </Show>
        </div>
    }
}

/// Creates the app on GitHub: on the account signed in to GitHub, or on the
/// organization named.
#[component]
fn Create(
    /// The organization typed, kept by the card across its refreshes.
    organization: RwSignal<String>,
    /// Shows why GitHub's page couldn't be opened.
    outcome: Outcome,
) -> impl IntoView {
    let create = move |_| {
        let name = organization.get_untracked();
        let name = name.trim();
        let organization = if name.is_empty() {
            None
        } else if let Ok(login) = GithubLogin::parse(name) {
            Some(login)
        } else {
            let message = format!("{name:?} isn't a GitHub organization name.");
            outcome.message.set(Some((Tone::Bad, message)));
            return;
        };
        outcome.busy.set(true);
        outcome.message.set(None);
        leptos::task::spawn_local(async move {
            let started = Client::browser()
                .start_github_app(&GithubAppStart {
                    organization,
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
        <p class="hint">
            "GitHub creates an app for piqueld, then you choose the repositories it may read. Leave the organization empty to create it on your own account."
        </p>
        <label class="field">
            <span>"Organization (optional)"</span>
            <input
                type="text"
                autocomplete="off"
                spellcheck="false"
                prop:value={move || organization.get()}
                on:input={move |event| organization.set(event_target_value(&event))}
            />
        </label>
        <div class="form-actions">
            <button
                type="button"
                class="btn btn-primary"
                disabled={move || outcome.busy.get()}
                on:click={create}
            >
                "Create GitHub App"
            </button>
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
