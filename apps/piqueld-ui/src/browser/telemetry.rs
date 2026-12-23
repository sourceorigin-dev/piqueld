//! The telemetry collector card on `/settings`: where the daemon exports its
//! own traces, metrics and logs, and the dialog changing it.
use super::observability::{Outcome, Refresh};
use super::ui::{Modal, checkbox, loaded, text_field};
use super::{UserError, access::can, confirm};
use leptos::prelude::*;
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    system::{SettingSource, TelemetryExport, TelemetryExportRequest},
};

/// The collector in use and where it comes from, with buttons to change,
/// test and remove it for accounts with `settings:manage`.
#[component]
pub(super) fn TelemetryCollector() -> impl IntoView {
    let refresh = Refresh::new();
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().telemetry_export().await.user_error() }
    });
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        endpoint: RwSignal::new(String::new()),
        headers: RwSignal::new(String::new()),
        no_headers: RwSignal::new(false),
        saved_headers: RwSignal::new(false),
        opened: RwSignal::new(false),
        manage: can(Permission::Global(GlobalPermission::SettingsManage)),
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Telemetry collector"</h3>
                    <p>"Where piqueld sends its own traces, metrics and logs over OTLP."</p>
                    {super::ui::guide("operations/telemetry", "Telemetry guide")}
                </div>
            </header>
            <div class="stack-sm">
                {move || {
                    (!card.opened.get())
                        .then(|| card.outcome.message.get().map(|(tone, message)| tone.notice(message)))
                }}
                {loaded(data, "Loading the telemetry collector…", move |export| card.body(export))}
            </div>
            {card.dialog()}
        </section>
    }
}

/// The card's state, shared by its buttons and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the collector.
    refresh: Refresh,
    /// The last request's result, and whether one is being sent.
    outcome: Outcome,
    /// The dialog's endpoint, as typed.
    endpoint: RwSignal<String>,
    /// The dialog's new headers, as typed; empty keeps the saved ones.
    headers: RwSignal<String>,
    /// Whether the dialog removes the saved headers.
    no_headers: RwSignal<bool>,
    /// Whether headers are saved, from when the dialog last opened.
    saved_headers: RwSignal<bool>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// Whether the account may change the collector.
    manage: Signal<bool>,
}

impl Card {
    /// Opens the dialog on `export`.
    fn edit(self, export: &TelemetryExport) {
        self.endpoint
            .set(export.endpoint.clone().unwrap_or_default());
        self.headers.set(String::new());
        self.no_headers.set(false);
        self.saved_headers.set(export.headers);
        self.outcome.message.set(None);
        self.opened.set(true);
    }

    /// Saves the dialog's collector, closing it once the collector accepted
    /// the test export.
    fn save(self) {
        let headers = self.headers.get_untracked();
        let request = TelemetryExportRequest {
            endpoint: self.endpoint.get_untracked().trim().to_owned(),
            headers: if self.no_headers.get_untracked() {
                Some(String::new())
            } else {
                Some(headers).filter(|headers| !headers.trim().is_empty())
            },
        };
        self.outcome.run(
            async move { Client::browser().put_telemetry_export(&request).await },
            move |saved| {
                self.headers.set(String::new());
                self.opened.set(false);
                format!("Telemetry goes to {}.", saved.endpoint.unwrap_or_default())
            },
            self.refresh,
        );
    }

    /// Sends a test record to the collector in use.
    fn test(self) {
        self.outcome.run(
            async move { Client::browser().test_telemetry_export().await },
            |_| "The collector accepted a test log record.".to_owned(),
            self.refresh,
        );
    }

    /// Asks, then removes the saved collector.
    fn remove(self, pinned: bool) {
        let message = if pinned {
            "Remove the saved collector? The configuration file's endpoint stays in use."
        } else {
            "Remove the saved collector? piqueld stops exporting its own telemetry. Environments granted telemetry still receive it."
        };
        confirm("Remove", message, move || {
            self.outcome.run(
                async move { Client::browser().delete_telemetry_export().await },
                |_| "The saved collector was removed.".to_owned(),
                self.refresh,
            );
        });
    }

    /// The endpoint, where it comes from, whether headers are sent, and the
    /// buttons.
    fn body(self, export: TelemetryExport) -> AnyView {
        let pinned = export.source == SettingSource::Configured;
        let endpoint = match &export.endpoint {
            Some(endpoint) => view! { <code>{endpoint.clone()}</code> }.into_any(),
            None => view! { <span class="muted">"None"</span> }.into_any(),
        };
        let source =
            pinned.then(|| view! { <span class="muted">" (set by the configuration file)"</span> });
        let headers = export.endpoint.is_some().then(|| {
            view! {
                <dt>"Headers"</dt>
                <dd>{match (export.headers, export.unavailable) {
                    (false, _) => "None",
                    (true, true) => "Saved",
                    (true, false) => "Sent with every export",
                }}</dd>
            }
        });
        let unused = (pinned && export.stored).then(|| {
            view! {
                <dt>"Saved, unused"</dt>
                <dd class="muted">"A collector saved here waits until the file's endpoint is removed."</dd>
            }
        });
        let busy = move || self.outcome.busy.get();
        let has_endpoint = export.endpoint.is_some();
        let stored = export.stored;
        let label = if has_endpoint {
            "Change"
        } else {
            "Set collector"
        };
        view! {
            {export.unavailable.then(|| super::ui::Tone::Warn.notice(
                "The saved collector could not be loaded. Check the secret key and daemon logs.".to_owned()
            ))}
            <dl class="kv">
                <dt>"Collector"</dt>
                <dd>{endpoint} {source}</dd>
                {headers}
                {unused}
            </dl>
            <Show when={move || self.manage.get()}>
                <span class="btn-group">
                    {(!pinned)
                        .then(|| {
                            let export = export.clone();
                            view! {
                                <button
                                    type="button"
                                    class="btn btn-sm"
                                    disabled={busy}
                                    on:click={move |_| self.edit(&export)}
                                >
                                    {label}
                                </button>
                            }
                        })}
                    {has_endpoint
                        .then(|| {
                            view! {
                                <button
                                    type="button"
                                    class="btn btn-ghost btn-sm"
                                    disabled={busy}
                                    on:click={move |_| self.test()}
                                >
                                    "Send test"
                                </button>
                            }
                        })}
                    {stored
                        .then(|| {
                            view! {
                                <button
                                    type="button"
                                    class="btn btn-ghost btn-sm"
                                    disabled={busy}
                                    on:click={move |_| self.remove(pinned)}
                                >
                                    {if pinned { "Delete saved" } else { "Remove" }}
                                </button>
                            }
                        })}
                </span>
            </Show>
        }
        .into_any()
    }

    /// The dialog setting the endpoint and headers.
    fn dialog(self) -> impl IntoView {
        let busy = move || self.outcome.busy.get();
        let placeholder = move || {
            if self.saved_headers.get() {
                "Leave empty to keep headers for this endpoint"
            } else {
                "authorization: Bearer …"
            }
        };
        view! {
            <Modal title="Telemetry collector" opened={self.opened} busy={self.outcome.busy}
                on_close={move |()| {
                    self.outcome.message.set(None);
                    self.headers.set(String::new());
                }}>
                <fieldset class="stack-sm" disabled={busy}>
                    {text_field("Endpoint", self.endpoint)}
                    <p class="hint">
                        "https://host:port, http://host:port, or unix:///path for a socket on this machine."
                    </p>
                    <label class="field">
                        <span>"Headers"</span>
                        <textarea
                            autocomplete="off"
                            spellcheck="false"
                            rows="3"
                            placeholder={placeholder}
                            disabled={move || self.no_headers.get()}
                            prop:value={move || self.headers.get()}
                            on:input={move |e| self.headers.set(event_target_value(&e))}
                        ></textarea>
                    </label>
                    <p class="hint">
                        "One name: value per line, such as a collector token. They're stored encrypted and never shown again."
                    </p>
                    {move || {
                        self.saved_headers.get().then(|| view! {
                            <p class="hint">"Changing the endpoint requires new headers or removing the saved ones."</p>
                            {checkbox("Remove the saved headers", self.no_headers)}
                        })
                    }}
                </fieldset>
                <p class="hint">
                    "Saving sends the collector a test log record first. Nothing is saved if it's refused."
                </p>
                {move || self.outcome.message.get().map(|(tone, message)| tone.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={busy}
                        on:click={move |_| self.save()}
                    >
                        "Save"
                    </button>
                </div>
            </Modal>
        }
    }
}
