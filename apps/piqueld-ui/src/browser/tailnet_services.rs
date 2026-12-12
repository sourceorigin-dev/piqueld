//! The Tailscale Services card on `/settings`: connects a Tailscale OAuth
//! client so piqueld creates Tailscale Services, approves the apps node, and
//! logs it in automatically for private `ts.net` routes.
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, Tone, checkbox, empty, loaded, text_field};
use super::{UserError, access::can, confirm, dashboard_context};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{SettingSource, TailnetServicesIntegration, TailnetServicesRequest, TailnetTag},
};

/// Refresh the pending login link as often as the gateway checks the apps node.
const SERVICES_REFRESH: std::time::Duration = std::time::Duration::from_secs(10);

/// Direct link to Tailscale's OAuth client creation page.
const OAUTH_CLIENTS_URL: &str = "https://login.tailscale.com/admin/settings/oauth";

/// Default ACL tag suggested when connecting Tailscale Services for the first time.
const DEFAULT_TAG: &str = "tag:piqueld";

/// The Tailscale Services integration card: shows the active OAuth client ID,
/// tag and health check, and offers Connect / Edit / Disconnect dialogs for
/// accounts with `settings:manage`.
#[component]
pub(super) fn TailnetServices() -> impl IntoView {
    let refresh = Refresh::every(SERVICES_REFRESH);
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().tailnet_services().await.user_error() }
    });
    let integration = Signal::derive(move || match data.get() {
        Some(Ok(status)) => Some(status),
        _ => None,
    });
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        client_id: RwSignal::new(String::new()),
        client_secret: RwSignal::new(String::new()),
        tag: RwSignal::new(String::new()),
        existing: RwSignal::new(false),
        replace_secret: RwSignal::new(true),
        opened: RwSignal::new(false),
        changeable: Signal::derive(move || {
            manage.get()
                && integration
                    .with(|status| status.as_ref().map(|status| status.source))
                    .is_some_and(|source| source != SettingSource::Configured)
        }),
    };
    let configured =
        move || integration.with(|status| status.as_ref().is_some_and(|status| status.configured));
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Tailscale Services"</h3>
                    <p>
                        "Connect the apps node for private "
                        <code>"ts.net"</code>
                        " routes. Enable both switches under Ingress to serve them."
                    </p>
                </div>
                <Show when={move || card.changeable.get()}>
                    <span class="btn-group btn-group-end">
                        <Show
                            when={configured}
                            fallback={move || {
                                view! {
                                    <button
                                        type="button"
                                        class="btn btn-sm btn-primary"
                                        on:click={move |_| card.edit(integration.get())}
                                    >
                                        "Connect"
                                    </button>
                                }
                            }}
                        >
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={move || card.outcome.busy.get()}
                                on:click={move |_| card.edit(integration.get())}
                            >
                                "Edit"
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
                {move || integration.get().and_then(|status| status.login_url).map(|url| {
                    super::tailnet::login_notice(
                        url,
                        "Log in the apps node",
                        "For automatic login, connect an OAuth client with a tag. Otherwise, sign in to the apps node here.",
                    )
                })}
                {loaded(data, "Loading Tailscale Services…", move |status| body(&status))}
            </div>
            {card.dialog()}
        </section>
    }
}

/// The Tailscale Services card's state, shared by its body and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the integration status.
    refresh: Refresh,
    /// The last change's result, and whether one is being sent.
    outcome: Outcome,
    /// OAuth client ID input.
    client_id: RwSignal<String>,
    /// OAuth client secret input.
    client_secret: RwSignal<String>,
    /// Optional ACL tag input (such as `tag:piqueld`).
    tag: RwSignal<String>,
    /// Whether the dialog edits existing credentials rather than creating them.
    existing: RwSignal<bool>,
    /// Whether the dialog sends a new OAuth client secret.
    replace_secret: RwSignal<bool>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Whether the viewer may change credentials, and they are not file-pinned.
    changeable: Signal<bool>,
}

impl Card {
    /// Opens the dialog loaded with the current integration or sensible defaults.
    fn edit(self, status: Option<TailnetServicesIntegration>) {
        let existing = status.as_ref().is_some_and(|status| status.stored);
        self.existing.set(existing);
        self.replace_secret.set(!existing);
        self.client_id.set(
            status
                .as_ref()
                .and_then(|status| status.oauth_client_id.clone())
                .unwrap_or_default(),
        );
        self.client_secret.set(String::new());
        self.tag
            .set(status.and_then(|status| status.tag).map_or_else(
                || {
                    if existing {
                        String::new()
                    } else {
                        DEFAULT_TAG.to_owned()
                    }
                },
                |tag| tag.to_string(),
            ));
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// Clears secret input and dialog notices on close.
    fn close(self) {
        self.client_secret.set(String::new());
        self.outcome.message.set(None);
    }

    /// Validates and saves the OAuth credentials, closing the dialog once
    /// Tailscale accepts them.
    fn save(self) {
        let client_id = self.client_id.get_untracked().trim().to_owned();
        if client_id.is_empty() {
            self.outcome
                .message
                .set(Some((Tone::Bad, "Enter the OAuth client ID.".into())));
            return;
        }
        let oauth_client_secret = if self.replace_secret.get_untracked() {
            let secret = self.client_secret.get_untracked().trim().to_owned();
            if secret.is_empty() {
                self.outcome
                    .message
                    .set(Some((Tone::Bad, "Enter the OAuth client secret.".into())));
                return;
            }
            Some(secret)
        } else {
            None
        };
        let raw_tag = self.tag.get_untracked();
        let trimmed_tag = raw_tag.trim();
        let tag = if trimmed_tag.is_empty() {
            None
        } else {
            match TailnetTag::parse(trimmed_tag) {
                Ok(tag) => Some(tag),
                Err(error) => {
                    self.outcome
                        .message
                        .set(Some((Tone::Bad, error.to_string())));
                    return;
                }
            }
        };
        let request = TailnetServicesRequest {
            oauth_client_id: client_id,
            oauth_client_secret,
            tag,
        };
        let context = dashboard_context();
        self.outcome.run(
            async move { Client::browser().put_tailnet_services(&request).await },
            move |_| {
                self.opened.set(false);
                self.client_secret.set(String::new());
                context.refresh.run(());
                "Saved. piqueld uses these Tailscale OAuth credentials now.".into()
            },
            self.refresh,
        );
    }

    /// Asks, then removes the stored OAuth credentials.
    fn disconnect(self) {
        confirm(
            "Disconnect",
            "Remove the stored Tailscale Services OAuth credentials? Existing Services stay in Tailscale. piqueld will stop creating Services for new ts.net routes.",
            move || {
                let context = dashboard_context();
                self.outcome.run(
                    async move { Client::browser().delete_tailnet_services().await },
                    move |_| {
                        context.refresh.run(());
                        "Removed Tailscale Services credentials.".into()
                    },
                    self.refresh,
                );
            },
        );
    }

    /// The modal dialog collecting the OAuth client ID, secret, and tag.
    fn dialog(self) -> impl IntoView {
        view! {
            <Modal
                title={Signal::derive(move || {
                    if self.existing.get() {
                        "Edit Tailscale Services"
                    } else {
                        "Connect Tailscale Services"
                    }
                })}
                opened={self.opened}
                busy={self.outcome.busy}
                on_close={Callback::new(move |()| self.close())}
            >
                <div class="stack-sm">
                    <p class="hint">
                        <a href={OAUTH_CLIENTS_URL} target="_blank" rel="noopener noreferrer">
                            "Create an OAuth client at Tailscale"
                        </a>
                        " with write access to "
                        <strong>"Services"</strong>
                        ", "
                        <strong>"Devices Core"</strong>
                        " (devices:core) and "
                        <strong>"Auth Keys"</strong>
                        " under one tag (such as "
                        <code>"tag:piqueld"</code>
                        "), then paste the client ID and secret here."
                    </p>
                    {text_field("OAuth client ID", self.client_id)}
                    <Show when={move || self.existing.get()}>
                        {checkbox("Replace the OAuth client secret", self.replace_secret)}
                    </Show>
                    <div hidden={move || !self.replace_secret.get()}>
                        <label class="field">
                            <span>"OAuth client secret"</span>
                            <input
                                type="password"
                                autocomplete="off"
                                prop:value={move || self.client_secret.get()}
                                on:input={move |event| self.client_secret.set(event_target_value(&event))}
                            />
                        </label>
                    </div>
                    {text_field("Tag (optional)", self.tag)}
                    <p class="hint">
                        "Use the same tag as the OAuth client. piqueld applies it to new Services and to the apps node at first login. It leaves signed-in devices unchanged."
                    </p>
                    <p class="hint">
                        "Leave the tag blank to manage node login yourself. The client secret is stored encrypted."
                    </p>
                </div>
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || self.outcome.busy.get()}
                        on:click={move |_| self.save()}
                    >
                        {move || {
                            if self.outcome.busy.get() {
                                "Checking with Tailscale…"
                            } else if self.existing.get() {
                                "Save"
                            } else {
                                "Connect"
                            }
                        }}
                    </button>
                </div>
            </Modal>
        }
    }
}

/// Renders the integration's current state: pinned notice, empty prompt, or
/// key/value summary with health badge.
fn body(status: &TailnetServicesIntegration) -> AnyView {
    let pinned = (status.source == SettingSource::Configured).then(|| {
        Tone::Neutral.notice(
            "The configuration file's [ingress.private.services] sets this integration, so it can't be changed here.",
        )
    });
    let content = if status.configured {
        summary(status)
    } else {
        empty(
            "Not connected. Connect a Tailscale OAuth client to create, approve and clean up Tailscale Services automatically.",
        )
    };
    view! {
        {pinned}
        {content}
    }
    .into_any()
}

/// Key/value summary of a connected Tailscale Services integration.
fn summary(status: &TailnetServicesIntegration) -> AnyView {
    let problem = status
        .status
        .as_ref()
        .filter(|api| !api.healthy)
        .map(|api| Tone::Warn.notice(api.message.clone()));
    let badge = match &status.status {
        Some(api) if api.healthy => Tone::Ok.badge("healthy"),
        Some(_) => Tone::Bad.badge("failing"),
        None => Tone::Pending.badge("configured"),
    };
    view! {
        <dl class="kv">
            {status.oauth_client_id.clone().map(|id| {
                view! {
                    <dt>"Client ID"</dt>
                    <dd><code>{id}</code></dd>
                }
            })}
            {status.tag.as_ref().map(|tag| {
                view! {
                    <dt>"Tag"</dt>
                    <dd><code>{tag.to_string()}</code></dd>
                }
            })}
            <dt>"Status"</dt>
            <dd>{badge}</dd>
        </dl>
        {problem}
    }
    .into_any()
}
