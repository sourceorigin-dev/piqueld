//! DNS providers in Settings, their zones and the form for named accounts.
use super::observability::{Outcome, Refresh};
use super::ui::{Icon, Modal, Tone, checkbox, draft_form, loaded, text_field};
use super::{UserError, access::can, confirm, dashboard_context};
use crate::overview::DnsProviderDraft;
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{
        DnsProviderAccount, DnsProviderKind, DnsProviderName, DnsProviderStatus, FileDnsProvider,
        OvhEndpoint,
    },
};

/// Lists all providers and lets settings managers change named accounts.
#[component]
pub(super) fn DnsProviders() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().dns_providers().await.user_error() }
    });
    let manage = can(Permission::Global(GlobalPermission::SettingsManage));
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        form: DnsProviderForm::new(),
        opened: RwSignal::new(false),
        changeable: Signal::derive(move || manage.get() && matches!(data.get(), Some(Ok(_)))),
        names: Signal::derive(move || match data.get() {
            Some(Ok(providers)) => (providers.active_accounts())
                .map(|account| account.name.clone())
                .collect(),
            _ => Vec::new(),
        }),
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"DNS providers"</h3>
                    <p>"Verify domains and manage DNS records for routes."</p>
                    {super::ui::guide("networking/dns-records", "DNS guide")}
                </div>
                <Show when={move || card.changeable.get()}>
                    <button
                        type="button"
                        class="btn btn-sm"
                        on:click={move |_| card.edit(None)}
                    >
                        {Icon::Plus.view()}
                        "Add provider"
                    </button>
                </Show>
            </header>
            <div class="stack-sm">
                {move || {
                    (!card.opened.get())
                        .then(|| card.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(
                    data,
                    "Loading DNS providers…",
                    move |providers| {
                        if !providers.configured() {
                            return Tone::Neutral.badge("No providers");
                        }
                        let accounts = (providers.accounts.iter())
                            .map(|account| card.row(account.clone(), providers.pins(&account.name)))
                            .collect_view();
                        view! {
                            <div class="table-wrap">
                                <table class="table">
                                    <thead>
                                        <tr>
                                            <th>"Name"</th>
                                            <th>"Provider"</th>
                                            <th>"Zones"</th>
                                            <th>"Route records"</th>
                                            <th></th>
                                        </tr>
                                    </thead>
                                    <tbody>
                                        {providers.file.iter().enumerate()
                                            .map(|(index, provider)| file_row(index, provider)).collect_view()}
                                        {accounts}
                                    </tbody>
                                </table>
                            </div>
                        }
                            .into_any()
                    },
                )}
            </div>
            {card.dialog()}
        </section>
    }
}

/// The DNS providers card's state, shared by its rows and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the accounts.
    refresh: Refresh,
    /// The last change's result, and whether one is being sent.
    outcome: Outcome,
    /// The dialog's fields.
    form: DnsProviderForm,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Whether accounts have loaded and the viewer can manage them.
    changeable: Signal<bool>,
    /// The names of the stored accounts in use, so adding one can't silently
    /// replace an existing account.
    names: Signal<Vec<DnsProviderName>>,
}

impl Card {
    /// Opens the dialog on `account`, or on a new one.
    fn edit(self, account: Option<&DnsProviderAccount>) {
        self.form.load(account);
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// Forgets what the closed dialog showed and was typed in it, so a
    /// refusal doesn't stay on the card.
    fn close(self) {
        self.form.load(None);
        self.outcome.message.set(None);
    }

    /// Sends the dialog's account, closing it once the daemon saved it. An
    /// invalid name is refused before sending.
    fn save(self) {
        let (name, request) = match self.form.draft().request() {
            Ok(request) => request,
            Err(error) => {
                self.outcome
                    .message
                    .set(Some((Tone::Bad, error.to_string())));
                return;
            }
        };
        if !self.form.existing.get_untracked()
            && self.names.with_untracked(|names| names.contains(&name))
        {
            self.outcome.message.set(Some((
                Tone::Bad,
                format!("An account named {name} already exists; edit it instead."),
            )));
            return;
        }
        let context = dashboard_context();
        self.outcome.run(
            async move {
                Client::browser()
                    .put_dns_provider(name.as_str(), &request)
                    .await
            },
            move |account| {
                self.opened.set(false);
                self.form.load(None);
                context.refresh.run(());
                format!("Saved {}. piqueld uses it now.", account.name)
            },
            self.refresh,
        );
    }

    /// Asks, then deletes the stored account `name`, which the configuration
    /// file's provider of that name replaces when `overridden`.
    fn delete(self, name: String, overridden: bool) {
        confirm_delete(name, overridden, move |name| {
            let context = dashboard_context();
            self.outcome.run(
                async move { Client::browser().delete_dns_provider(&name).await },
                move |()| {
                    context.refresh.run(());
                    "Provider deleted.".into()
                },
                self.refresh,
            );
        });
    }

    /// A stored account with its latest zones and available actions. One the
    /// configuration file has `overridden` can only be deleted.
    fn row(self, account: DnsProviderAccount, overridden: bool) -> AnyView {
        let system = dashboard_context().signals.system;
        let name = account.name.to_string();
        let status = {
            let name = name.clone();
            move || {
                system.with(|system| {
                    system.as_ref().and_then(|system| {
                        system
                            .dns
                            .providers
                            .iter()
                            .find(|provider| {
                                provider.name.as_ref().is_some_and(|n| n.as_str() == name)
                            })
                            .cloned()
                    })
                })
            }
        };
        view! {
            <tr>
                <td>
                    <strong>{name.clone()}</strong>
                </td>
                <td>{provider_kind(account.kind.label(), account.endpoint)}</td>
                <td>
                    {move || {
                        if overridden {
                            view! { <span class="muted">{UNUSED}</span> }
                                .into_any()
                        } else {
                            zones(status())
                        }
                    }}
                </td>
                <td>{(!overridden).then(|| records(account.manage_records))}</td>
                <td class="actions">
                    <Show when={move || self.changeable.get()}>
                        <span class="btn-group btn-group-end">
                            {(!overridden).then(|| {
                                let account = account.clone();
                                view! {
                                    <button
                                        type="button"
                                        class="btn btn-sm"
                                        disabled={move || self.outcome.busy.get()}
                                        on:click={move |_| self.edit(Some(&account))}
                                    >
                                        "Edit"
                                    </button>
                                }
                            })}
                            <button
                                type="button"
                                class="btn btn-ghost btn-sm"
                                disabled={move || self.outcome.busy.get()}
                                on:click={
                                    let name = name.clone();
                                    move |_| self.delete(name.clone(), overridden)
                                }
                            >
                                "Delete"
                            </button>
                        </span>
                    </Show>
                </td>
            </tr>
        }
        .into_any()
    }

    /// The dialog adding or changing an account. It stays open on a refusal,
    /// showing why, so nothing typed is lost until it is closed.
    fn dialog(self) -> impl IntoView {
        view! {
            <Modal
                title={Signal::derive(move || {
                    if self.form.existing.get() { "Edit DNS provider" } else { "Add DNS provider" }
                })}
                opened={self.opened}
                busy={self.outcome.busy}
                on_close={Callback::new(move |()| self.close())}
            >
                {move || self.opened.get().then(|| self.form.view())}
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || self.outcome.busy.get()}
                        on:click={move |_| self.save()}
                    >
                        {move || {
                            match (self.outcome.busy.get(), self.form.replace_credentials.get()) {
                                (false, _) => "Save provider",
                                (true, true) => "Checking with the provider…",
                                (true, false) => "Saving…",
                            }
                        }}
                    </button>
                </div>
            </Modal>
        }
    }
}

/// What an account shows instead of its zones while the configuration file's
/// provider of the same name is used.
pub(super) const UNUSED: &str = "Unused: set in the configuration file";

/// Asks whether to delete the stored account `name`, which the configuration
/// file's provider of that name replaces when `overridden`, and runs `then`
/// with `name` once the user confirms.
pub(super) fn confirm_delete(name: String, overridden: bool, then: impl FnOnce(String) + 'static) {
    let message = if overridden {
        format!(
            "Delete the saved account {name}? The provider in the configuration file stays in use."
        )
    } else {
        format!("Delete {name}? piqueld stops using it at once. The DNS records it created stay.")
    };
    confirm("Delete provider", message, move || then(name));
}

/// A read-only provider and its zones at the same position in DNS status.
fn file_row(index: usize, provider: &FileDnsProvider) -> impl IntoView + use<> {
    let system = dashboard_context().signals.system;
    let name = provider.name.clone();
    let status = move || {
        system.with(|system| {
            system
                .as_ref()?
                .dns
                .providers
                .get(index)
                .filter(|status| status.name == name)
                .cloned()
        })
    };
    view! {
        <tr>
            <td><strong>{file_label(index, provider)}</strong></td>
            <td>{kind_label(provider)}</td>
            <td>{move || zones(status())}</td>
            <td>{records(provider.manage_records)}</td>
            <td class="actions">{Tone::Neutral.badge("Read-only")}</td>
        </tr>
    }
}

/// The name of the provider at `index` in the configuration file, or its
/// position when the file doesn't name it.
pub(super) fn file_label(index: usize, provider: &FileDnsProvider) -> String {
    match &provider.name {
        Some(name) => name.to_string(),
        None => format!("Configuration #{}", index + 1),
    }
}

/// The display name of a configured provider's kind, such as `Cloudflare`.
pub(super) fn kind_label(provider: &FileDnsProvider) -> String {
    let kind = DnsProviderKind::parse(&provider.kind);
    provider_kind(
        kind.map_or(provider.kind.as_str(), |kind| kind.label()),
        provider.endpoint,
    )
}

/// A provider's kind, with the region of an OVH account: `OVH (Canada)`.
pub(super) fn provider_kind(kind: &str, endpoint: Option<OvhEndpoint>) -> String {
    match endpoint {
        Some(endpoint) => format!("{kind} ({})", endpoint.label()),
        None => kind.to_owned(),
    }
}

/// Whether piqueld manages the provider's route records.
fn records(managed: bool) -> AnyView {
    if managed {
        Tone::Ok.badge("managed")
    } else {
        Tone::Neutral.badge("manual")
    }
}

/// An account's zones as of the last check, or why the check failed.
fn zones(status: Option<DnsProviderStatus>) -> AnyView {
    match status {
        None => view! { <span class="muted">"Not checked yet"</span> }.into_any(),
        Some(status) if !status.healthy => view! {
            <span title={status.message.clone()}>{Tone::Bad.badge("check failed")}</span>
        }
        .into_any(),
        Some(status) if status.zones.is_empty() => {
            view! { <span class="muted">"No zones"</span> }.into_any()
        }
        Some(status) => status.zones.join(", ").into_any(),
    }
}

draft_form! {
    pub(super) DnsProviderForm(DnsProviderDraft from DnsProviderAccount) {
        name: String,
        existing: bool,
        replace_credentials: bool,
        kind: DnsProviderKind,
        api_token: String,
        endpoint: OvhEndpoint,
        application_key: String,
        application_secret: String,
        consumer_key: String,
        manage_records: bool,
    }
}

impl DnsProviderForm {
    /// The link to the provider's page creating credentials, following the
    /// provider, region and records choice.
    fn link(self, tunnel: RwSignal<bool>) -> impl IntoView {
        let label = move || match self.kind.get() {
            DnsProviderKind::Cloudflare => "Create a token at Cloudflare",
            DnsProviderKind::Ovh => "Create keys at OVH",
        };
        let href = move || {
            DnsProviderDraft {
                kind: self.kind.get(),
                endpoint: self.endpoint.get(),
                manage_records: self.manage_records.get(),
                ..self.draft()
            }
            .credentials_link(tunnel.get())
        };
        view! {
            <a href={href} target="_blank" rel="noopener noreferrer">
                {label}
            </a>
        }
    }

    /// Renders the form's fields: whether piqueld manages records, then the
    /// credentials of the chosen provider, behind a checkbox when the
    /// account already has some.
    pub(super) fn view(self) -> impl IntoView {
        let secret = move |label: &'static str, value: RwSignal<String>| {
            view! {
                <label class="field">
                    <span>{label}</span>
                    <input
                        type="password"
                        autocomplete="off"
                        prop:value={move || value.get()}
                        on:input={move |event| value.set(event_target_value(&event))}
                    />
                </label>
            }
        };
        let tunnel = RwSignal::new(false);
        let credentials = move || {
            match self.kind.get() {
            DnsProviderKind::Cloudflare => view! {
                {checkbox("Include Cloudflare Tunnel Edit in the token link", tunnel)}
                <p class="hint">
                    {self.link(tunnel)}
                    " with Zone Read and DNS Edit"
                    {move || if tunnel.get() { ", plus Cloudflare Tunnel Edit for the account that owns your zones" } else { "" }}
                    ". Paste it here."
                </p>
                {secret("API token", self.api_token)}
            }
                .into_any(),
            DnsProviderKind::Ovh => view! {
                <label class="field">
                    <span>"Account region"</span>
                    <select
                        prop:value={move || self.endpoint.get().to_string()}
                        on:change={move |event| {
                            if let Some(endpoint) = OvhEndpoint::parse(&event_target_value(&event)) {
                                self.endpoint.set(endpoint);
                            }
                        }}
                    >
                        {OvhEndpoint::ALL
                            .map(|endpoint| {
                                view! { <option value={endpoint.as_str()}>{endpoint.label()}</option> }
                            })
                            .collect_view()}
                    </select>
                </label>
                <p class="hint">
                    {self.link(tunnel)}
                    ": its form asks for the rights piqueld needs and gives all three keys."
                </p>
                {secret("Application key", self.application_key)}
                {secret("Application secret", self.application_secret)}
                {secret("Consumer key", self.consumer_key)}
            }
                .into_any(),
        }
        };
        view! {
            <div class="stack-sm">
                <fieldset class="stack-sm" disabled={move || self.existing.get()}>
                    {text_field("Name", self.name)}
                </fieldset>
                {checkbox("Create, update and delete routes' DNS records in its zones", self.manage_records)}
                <Show when={move || self.existing.get()}>
                    {checkbox("Replace its credentials", self.replace_credentials)}
                </Show>
                <div class="stack-sm" hidden={move || !self.replace_credentials.get()}>
                    <label class="field">
                        <span>"Provider"</span>
                        <select
                            prop:value={move || self.kind.get().to_string()}
                            on:change={move |event| {
                                if let Some(kind) = DnsProviderKind::parse(&event_target_value(&event)) {
                                    self.kind.set(kind);
                                }
                            }}
                        >
                            {DnsProviderKind::ALL
                                .map(|kind| view! { <option value={kind.as_str()}>{kind.label()}</option> })
                                .collect_view()}
                        </select>
                    </label>
                    {credentials}
                    <p class="hint">
                        "piqueld lists the zones they reach before saving them, stores them encrypted and never shows them again."
                    </p>
                </div>
            </div>
        }
    }
}
