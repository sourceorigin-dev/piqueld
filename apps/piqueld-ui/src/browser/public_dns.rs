//! The public addresses card on `/settings`: where direct public routes'
//! A and AAAA records point, a check of the records in place, and the
//! dialog that previews new addresses before saving them.
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, Tone, loaded, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{
        AddressCandidate, HostnameRecords, PublicAddressesRequest, PublicDns, PublicDnsPreview,
        PublicTraffic, RecordChange, SettingSource,
    },
};

/// The public addresses, where they come from and how public traffic
/// reaches piqueld, with buttons to check the records, and to change and
/// reset the addresses for accounts with `settings:manage` while the
/// configuration file doesn't set them.
#[component]
pub(super) fn PublicAddresses() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().public_dns().await.user_error() }
    });
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        input: RwSignal::new(String::new()),
        opened: RwSignal::new(false),
        previewed: RwSignal::new(None),
        checked: RwSignal::new(None),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Public addresses"</h3>
                    <p>"Point direct public routes' DNS records at this server."</p>
                    {super::ui::guide("networking/dns-records", "DNS records guide")}
                </div>
            </header>
            <div class="stack-sm">
                {move || {
                    (!card.opened.get())
                        .then(|| card.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(data, "Loading the public addresses…", move |dns| card.body(dns))}
                {move || card.checked.get().map(preview)}
            </div>
            {card.dialog(data)}
        </section>
    }
}

/// The public addresses card's state, shared by its buttons and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the addresses.
    refresh: Refresh,
    /// The last request's result, and whether one is being sent.
    outcome: Outcome,
    /// The dialog's addresses, as typed.
    input: RwSignal<String>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// The dialog's last preview, with the text it previewed: saving needs
    /// one of exactly what is typed.
    previewed: RwSignal<Option<(String, PublicDnsPreview)>>,
    /// The card's last check of the records in place.
    checked: RwSignal<Option<PublicDnsPreview>>,
    /// Whether the account may change the addresses.
    manage: Signal<bool>,
}

impl Card {
    /// Opens the dialog on `addresses`.
    fn edit(self, addresses: &PublicDns) {
        self.input.set(
            addresses
                .addresses
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", "),
        );
        self.outcome.message.set(None);
        self.previewed.set(None);
        self.opened.set(true);
    }

    /// The dialog's addresses, or why they don't parse, which it shows.
    fn parsed(self) -> Option<PublicAddressesRequest> {
        self.input
            .get_untracked()
            .parse()
            .map_err(|error| {
                let message = format!(
                    "Enter IPv4 and IPv6 addresses separated by spaces or commas: {error}."
                );
                self.outcome.message.set(Some((Tone::Bad, message)));
            })
            .ok()
    }

    /// Previews what the dialog's addresses change, keeping it open with
    /// the result.
    fn preview(self) {
        let Some(request) = self.parsed() else { return };
        let text = self.input.get_untracked();
        self.outcome.run(
            async move { Client::browser().check_public_addresses(&request).await },
            move |preview| {
                let summary = preview.summary();
                self.previewed.set(Some((text, preview)));
                summary
            },
            self.refresh,
        );
    }

    /// Saves the previewed addresses, closing the dialog once saved.
    fn save(self) {
        let Some(request) = self.parsed() else { return };
        self.outcome.run(
            async move { Client::browser().set_public_addresses(&request).await },
            move |saved| {
                self.opened.set(false);
                self.checked.set(None);
                saved_message(&saved)
            },
            self.refresh,
        );
    }

    /// Checks the records in place against the current addresses.
    fn check(self, addresses: Vec<std::net::IpAddr>) {
        self.outcome.run(
            async move {
                Client::browser()
                    .check_public_addresses(&PublicAddressesRequest { addresses })
                    .await
            },
            move |preview| {
                let message = match preview.writes() {
                    0 => "The records match the public addresses.".to_owned(),
                    writes => format!("{writes} hostnames' records don't match yet: piqueld updates them on its next DNS pass."),
                };
                self.checked.set(Some(preview));
                message
            },
            self.refresh,
        );
    }

    /// Asks, then forgets the saved addresses.
    fn reset(self) {
        let message = "Forget the saved public addresses? piqueld stops keeping direct public routes' DNS records current and leaves them as they are.";
        confirm("Reset", message, move || {
            self.outcome.run(
                async move { Client::browser().reset_public_addresses().await },
                move |saved| {
                    self.checked.set(None);
                    saved_message(&saved)
                },
                self.refresh,
            );
        });
    }

    /// The addresses, where they come from, the saved ones the configuration
    /// file overrides, and how public traffic reaches piqueld.
    fn body(self, dns: PublicDns) -> AnyView {
        let addresses = if dns.addresses.is_empty() {
            view! { <span class="muted">"None: you keep the records yourself"</span> }.into_any()
        } else {
            view! { <code>{joined(&dns.addresses)}</code> }.into_any()
        };
        let pinned = dns.pinned();
        let source =
            pinned.then(|| view! { <span class="muted">" (set by the configuration file)"</span> });
        let overridden = dns.overridden.as_ref().map(|saved| {
            view! {
                <dt>"Saved, unused"</dt>
                <dd>{if saved.is_empty() { "none".to_owned() } else { joined(saved) }}</dd>
            }
        });
        let traffic = match dns.public_traffic {
            PublicTraffic::Direct => "Ports 80 and 443: the addresses are published.",
            PublicTraffic::Tunnel => {
                "Cloudflare Tunnel: its CNAME record is published instead of the addresses."
            }
            PublicTraffic::Off => "Off: no public record is published.",
        };
        let busy = move || self.outcome.busy.get();
        let changeable = move || self.manage.get() && !pinned;
        let reset = dns.source == SettingSource::Changed;
        let current = dns.addresses.clone();
        view! {
            <dl class="kv">
                <dt>"Addresses"</dt>
                <dd>
                    <span class="btn-group">
                        {addresses}
                        {source}
                        <Show when={changeable}>
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={busy}
                                on:click={
                                    let dns = dns.clone();
                                    move |_| self.edit(&dns)
                                }
                            >
                                "Change"
                            </button>
                            {reset
                                .then(|| {
                                    view! {
                                        <button
                                            type="button"
                                            class="btn btn-ghost btn-sm"
                                            disabled={busy}
                                            on:click={move |_| self.reset()}
                                        >
                                            "Reset"
                                        </button>
                                    }
                                })}
                        </Show>
                    </span>
                </dd>
                {overridden}
                <dt>"Public traffic"</dt>
                <dd>{traffic}</dd>
            </dl>
            <Show when={move || self.manage.get()}>
                <span class="btn-group">
                    <button
                        type="button"
                        class="btn btn-sm"
                        disabled={busy}
                        on:click={
                            let current = current.clone();
                            move |_| self.check(current.clone())
                        }
                    >
                        "Check records"
                    </button>
                </span>
            </Show>
        }
        .into_any()
    }

    /// The dialog changing the addresses: suggestions, drawn only while it is
    /// open, the field, and a preview that saving needs. Changing the text
    /// drops the preview.
    fn dialog(self, data: LocalResource<Result<PublicDns, String>>) -> impl IntoView {
        Effect::new(move |_| {
            self.input.track();
            self.outcome.message.set(None);
        });
        let previewed = move || {
            self.previewed
                .get()
                .filter(|(text, _)| *text == self.input.get())
                .map(|(_, preview)| preview)
        };
        let candidates = move || match data.get() {
            Some(Ok(dns)) if self.opened.get() => dns.candidates,
            _ => Vec::new(),
        };
        let busy = move || self.outcome.busy.get();
        view! {
            <Modal title="Public addresses" opened={self.opened} busy={self.outcome.busy} wide=true>
                <fieldset class="stack-sm" disabled={busy}>
                    {text_field("Addresses", self.input)}
                </fieldset>
                <p class="hint">
                    "IPv4 and IPv6 addresses, separated by spaces or commas. Leave it empty to keep the records yourself."
                </p>
                {move || {
                    candidates()
                        .into_iter()
                        .map(|candidate| self.suggestion(&candidate))
                        .collect_view()
                }}
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                {move || previewed().map(preview)}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn"
                        disabled={busy}
                        on:click={move |_| self.preview()}
                    >
                        "Preview changes"
                    </button>
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || busy() || previewed().is_none()}
                        title="Preview the changes first"
                        on:click={move |_| self.save()}
                    >
                        "Save addresses"
                    </button>
                </div>
            </Modal>
        }
    }

    /// A suggested address, with how far to trust it and a button adding
    /// it to the field.
    fn suggestion(self, candidate: &AddressCandidate) -> AnyView {
        let address = candidate.address.to_string();
        view! {
            <p class="hint">
                <button
                    type="button"
                    class="btn btn-ghost btn-sm"
                    on:click={
                        let address = address.clone();
                        move |_| {
                            self.input.update(|input| {
                                if !input.split([',', ' ']).any(|typed| typed.trim() == address) {
                                    let separator = if input.trim().is_empty() { "" } else { ", " };
                                    *input = format!("{}{separator}{address}", input.trim());
                                }
                            });
                        }
                    }
                >
                    {format!("Use {address}")}
                </button>
                " "
                {candidate.scope.advice()}
            </p>
        }
        .into_any()
    }
}

/// What saving or resetting left, for the card's notice.
fn saved_message(saved: &PublicDns) -> String {
    match saved.addresses.as_slice() {
        [] => "Saved. piqueld leaves direct public routes' records to you.".to_owned(),
        addresses => format!(
            "Saved. Managed records point at {} within seconds.",
            joined(addresses)
        ),
    }
}

/// `addresses`, separated by commas.
fn joined(addresses: &[std::net::IpAddr]) -> String {
    addresses
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// A preview's hostnames, each with what happens to its records, and its
/// warnings.
fn preview(preview: PublicDnsPreview) -> AnyView {
    let hidden = (preview.hidden > 0).then(|| {
        view! {
            <p class="muted">
                {format!(
                    "{} more public routes of applications you can't read change too.",
                    preview.hidden,
                )}
            </p>
        }
    });
    let rows = if preview.hostnames.is_empty() {
        view! { <p class="muted">"No public hostname is served."</p> }.into_any()
    } else {
        view! {
            <div class="table-wrap">
                <table class="table">
                    <thead>
                        <tr>
                            <th>"Hostname"</th>
                            <th>"Records"</th>
                            <th>"Change"</th>
                        </tr>
                    </thead>
                    <tbody>{preview.hostnames.into_iter().map(row).collect_view()}</tbody>
                </table>
            </div>
        }
        .into_any()
    };
    view! {
        <div class="stack-sm">
            {preview
                .warnings
                .into_iter()
                .map(|warning| Tone::Warn.notice(warning))
                .collect_view()}
            {rows}
            {hidden}
        </div>
    }
    .into_any()
}

/// One hostname's row: its records now and after, and what happens to them.
fn row(hostname: HostnameRecords) -> impl IntoView {
    let tone = match hostname.change {
        RecordChange::Create | RecordChange::Update => Tone::Info,
        RecordChange::Unchanged => Tone::Ok,
        RecordChange::Conflict | RecordChange::Unavailable => Tone::Bad,
        RecordChange::Release | RecordChange::Manual => Tone::Warn,
        RecordChange::Unpublished => Tone::Neutral,
    };
    let (current, desired) = (hostname.current.join(", "), hostname.desired.join(", "));
    let records = match hostname.change {
        RecordChange::Conflict | RecordChange::Release => current,
        _ if current.is_empty() || current == desired => desired,
        _ if desired.is_empty() => current,
        _ => format!("{current} to {desired}"),
    };
    view! {
        <tr>
            <td>
                <strong>{hostname.hostname}</strong>
                <div class="muted">{hostname.serves.label()}</div>
            </td>
            <td>{(!records.is_empty()).then(|| view! { <code>{records}</code> })}</td>
            <td>
                {tone.badge(hostname.change.as_str())}
                <div class="muted">{hostname.message}</div>
            </td>
        </tr>
    }
}
