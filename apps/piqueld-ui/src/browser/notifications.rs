//! `/notifications` page: destinations, what each receives, and the delivery
//! history.
use super::card::{Outcome, Refresh};
use super::observability::older_page;
use super::ui::{
    Icon, Modal, PageHeader, SecretField, Tone, checkbox, draft_form, empty, loaded,
    member_checkbox, text_field, when,
};
use super::{ClientErrorExt, UserError, access::can, confirm, dashboard_context};
use crate::overview::{ApplicationRow, DestinationDraft, Receives};
use leptos::prelude::*;
use leptos::task::spawn_local;
use piqueld_client::{
    ApplicationId, Client, DEFAULT_PAGE_SIZE,
    access::{GlobalPermission, Permission},
    observability::{
        DeliveryState, DestinationKind, NotificationCategory, NotificationDelivery,
        NotificationDestination,
    },
};
use std::collections::{BTreeMap, BTreeSet};

/// `/notifications` page: destinations, and paginated deliveries with a
/// retry button on failed ones.
#[component]
pub(super) fn NotificationsPage() -> impl IntoView {
    let refresh = Refresh::new();
    let cursor = RwSignal::new(None::<String>);
    view! {
        <PageHeader
            title="Notifications"
            description="Where notifications go, what each destination receives, and every delivery. A delivery may repeat after a lost acknowledgement."
        >
            <button
                type="button"
                class="btn"
                on:click={move |_| {
                    cursor.set(None);
                    refresh.request();
                }}
            >
                {Icon::Refresh.view()}
                "Refresh"
            </button>
        </PageHeader>
        <div class="stack">
            <Destinations refresh={refresh} />
            <Deliveries refresh={refresh} cursor={cursor} />
        </div>
    }
}

/// The destinations, with buttons to test, edit and delete them for
/// accounts with `notifications:manage`.
#[component]
fn Destinations(
    /// Reloads the list when requested.
    refresh: Refresh,
) -> impl IntoView {
    let card = Card {
        refresh,
        outcome: Outcome::new(),
        form: DestinationForm::new(),
        invalid: RwSignal::new(None),
        opened: RwSignal::new(false),
        applications: dashboard_context().signals.applications,
        manage: can(Permission::Global(GlobalPermission::NotificationsManage)),
    };
    let data = LocalResource::new(move || {
        refresh.track();
        async move {
            Client::browser()
                .notification_destinations()
                .await
                .user_error()
        }
    });
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Destinations"</h3>
                    <p>
                        "Webhooks receiving notifications. Each chooses its categories, applications and previews; daemon notifications reach it whatever its applications."
                    </p>
                </div>
                <Show when={move || card.manage.get()}>
                    <button
                        type="button"
                        class="btn btn-sm btn-primary"
                        on:click={move |_| card.edit(None)}
                    >
                        {Icon::Plus.view()}
                        "Add destination"
                    </button>
                </Show>
            </header>
            <div class="stack-sm">
                {move || card.outcome.notice()}
                {loaded(
                    data,
                    "Loading destinations…",
                    move |destinations| {
                        if destinations.is_empty() {
                            return empty("No destinations. Nothing is notified.");
                        }
                        view! {
                            <div class="table-wrap">
                                <table class="table">
                                    <thead>
                                        <tr>
                                            <th>"Name"</th>
                                            <th>"Kind"</th>
                                            <th>"Receives"</th>
                                            <th>"Status"</th>
                                            <th></th>
                                        </tr>
                                    </thead>
                                    <tbody>
                                        {destinations
                                            .into_iter()
                                            .map(|destination| card.row(destination))
                                            .collect_view()}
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

/// The destinations card's state, shared by its rows and dialog.
#[derive(Clone, Copy)]
struct Card {
    /// Reloads the destinations and their deliveries.
    refresh: Refresh,
    /// The last request's result, and whether one is being sent.
    outcome: Outcome,
    /// The dialog's fields.
    form: DestinationForm,
    /// Why the dialog's destination can't be saved.
    invalid: RwSignal<Option<String>>,
    /// Whether the dialog is open.
    opened: RwSignal<bool>,
    /// The dashboard's applications, which name those a destination receives.
    applications: RwSignal<Vec<ApplicationRow>>,
    /// Whether the account may change destinations.
    manage: Signal<bool>,
}

impl Card {
    /// Opens the dialog on `destination`, or on a new one.
    fn edit(self, destination: Option<&NotificationDestination>) {
        self.form.load(destination);
        self.invalid.set(None);
        self.opened.set(true);
    }

    /// Closes the dialog and sends its destination. One that isn't valid
    /// isn't sent: the dialog stays open and shows why.
    fn save(self) {
        let (name, request) = match self.form.draft().request() {
            Ok(request) => request,
            Err(message) => return self.invalid.set(Some(message)),
        };
        self.opened.set(false);
        self.outcome.run(
            async move {
                Client::browser()
                    .put_notification_destination(&name, &request)
                    .await
            },
            |destination| format!("Saved {}.", destination.name),
            self.refresh,
        );
    }

    /// Sends a test notification to the destination `name`.
    fn test(self, name: String) {
        self.outcome.run(
            async move { Client::browser().test_notification_destination(&name).await },
            |test| match test.error {
                None => "The test notification was acknowledged.".into(),
                Some(error) => format!("The test notification failed: {error}"),
            },
            self.refresh,
        );
    }

    /// Asks, then deletes the destination `name`.
    fn delete(self, name: String) {
        let message = format!("Delete {name}? Its pending deliveries are cancelled.");
        confirm("Delete destination", message, move || {
            self.outcome.run(
                async move {
                    Client::browser()
                        .delete_notification_destination(&name)
                        .await
                },
                |()| "Destination deleted.".into(),
                self.refresh,
            );
        });
    }

    /// A destination's row, with its actions when the account may change
    /// destinations and the configuration file doesn't set this one.
    fn row(self, destination: NotificationDestination) -> AnyView {
        let busy = move || self.outcome.busy.get();
        let name = destination.name.to_string();
        let settings = &destination.settings;
        let configured = destination.configured;
        let source = if destination.overrides_stored {
            "Configuration file overrides a saved destination"
        } else {
            "Configuration file"
        };
        let kind = settings.kind.to_string();
        let receives = self.applications.with_untracked(|applications| {
            Receives {
                settings,
                applications,
            }
            .to_string()
        });
        let status = if settings.enabled {
            Tone::Ok.badge("enabled")
        } else {
            Tone::Neutral.badge("disabled")
        };
        view! {
            <tr>
                <td>
                    <strong>{name.clone()}</strong>
                    {configured.then(|| view! { <div class="muted">{source}</div> })}
                </td>
                <td>{kind}</td>
                <td>{receives}</td>
                <td>{status}</td>
                <td class="actions">
                    {configured.then(|| Tone::Neutral.badge("Read-only"))}
                    <Show when={move || !configured && self.manage.get()}>
                        <span class="btn-group btn-group-end">
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={busy}
                                on:click={
                                    let name = name.clone();
                                    move |_| self.test(name.clone())
                                }
                            >
                                "Test"
                            </button>
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={busy}
                                on:click={
                                    let destination = destination.clone();
                                    move |_| self.edit(Some(&destination))
                                }
                            >
                                "Edit"
                            </button>
                            <button
                                type="button"
                                class="btn btn-ghost btn-sm"
                                disabled={busy}
                                on:click={
                                    let name = name.clone();
                                    move |_| self.delete(name.clone())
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

    /// The dialog adding or changing a destination.
    fn dialog(self) -> impl IntoView {
        view! {
            <Modal title="Notification destination" opened={self.opened} wide=true>
                {self.form.view()}
                {move || self.invalid.get().map(|message| Tone::Bad.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || self.outcome.busy.get()}
                        on:click={move |_| self.save()}
                    >
                        "Save destination"
                    </button>
                </div>
            </Modal>
        }
    }
}

draft_form! {
    DestinationForm(DestinationDraft from NotificationDestination) {
        name: String,
        existing: bool,
        kind: DestinationKind,
        url: String,
        enabled: bool,
        categories: BTreeSet<NotificationCategory>,
        messages: BTreeMap<NotificationCategory, String>,
        all_applications: bool,
        applications: BTreeSet<ApplicationId>,
        previews: bool,
    }
}

impl DestinationForm {
    /// Renders the form's fields.
    fn view(self) -> impl IntoView {
        let applications = dashboard_context().signals.applications;
        let slack = move || self.kind.get() == DestinationKind::Slack;
        let category = move |category: NotificationCategory| {
            let checked = move || self.categories.with(|set| set.contains(&category));
            view! {
                <div class="category-rule">
                    <label class="checkbox">
                        {member_checkbox(self.categories, category)}
                        {category.label()}
                    </label>
                    <div class="field" hidden=slack>
                        <input
                            type="text"
                            aria-label={format!("{} message", category.label())}
                            placeholder="Optional message, such as <@&ROLE_ID>"
                            disabled={move || !checked()}
                            prop:value={move || {
                                self.messages
                                    .with(|messages| messages.get(&category).cloned())
                                    .unwrap_or_default()
                            }}
                            on:input={move |event| {
                                let message = event_target_value(&event);
                                self.messages
                                    .update(|messages| {
                                        messages.insert(category, message);
                                    });
                            }}
                        />
                    </div>
                </div>
            }
        };
        view! {
            <div class="stack-sm">
                <fieldset class="stack-sm" disabled={move || self.existing.get()}>
                    {text_field("Name", self.name)}
                </fieldset>
                <label class="field">
                    <span>"Kind"</span>
                    <select
                        prop:value={move || self.kind.get().to_string()}
                        on:change={move |event| {
                            if let Some(kind) = DestinationKind::parse(&event_target_value(&event)) {
                                self.kind.set(kind);
                            }
                        }}
                    >
                        <option value="discord">"Discord webhook"</option>
                        <option value="slack">"Slack webhook"</option>
                        <option value="json">"JSON webhook"</option>
                    </select>
                </label>
                <SecretField
                    label="Webhook URL"
                    value={self.url}
                    placeholder={Signal::derive(move || {
                        if self.existing.get() { "Unchanged" } else { "https://…" }
                    })}
                />
                <p class="hint">
                    "Stored encrypted and never shown again. A new URL or kind makes it a new receiver: pending deliveries are cancelled."
                </p>
                {checkbox("Enabled", self.enabled)}
                <h4>"Categories"</h4>
                <p class="hint">
                    {move || if slack() {
                        "Slack receives the alert title, application, environment and dashboard link when available. It omits custom messages."
                    } else {
                        "A category's message is sent with each of its notifications. On Discord it is the message text, so mentions in it notify."
                    }}
                </p>
                {NotificationCategory::ALL.into_iter().map(category).collect_view()}
                <h4>"Applications"</h4>
                {checkbox("Every application, including ones created later", self.all_applications)}
                <div hidden={move || self.all_applications.get()} class="stack-sm">
                    <For
                        each={move || applications.get()}
                        key={|row| row.application.id.clone()}
                        children={move |row| {
                            view! {
                                <label class="checkbox">
                                    {member_checkbox(self.applications, row.application.id)}
                                    {row.application.name}
                                </label>
                            }
                        }}
                    />
                </div>
                {checkbox("Previews", self.previews)}
            </div>
        }
    }
}

/// Retrying failed notification deliveries: `allowed` with `system:operate`,
/// and one at a time, `busy` while one is sent.
#[derive(Clone, Copy)]
struct Retry {
    /// Whether the caller may retry deliveries.
    allowed: Signal<bool>,
    /// Whether a retry is being sent.
    busy: RwSignal<bool>,
    /// Retries the delivery with this ID.
    run: Callback<String>,
}

/// A page of deliveries, newest first, from `cursor`.
#[component]
fn Deliveries(
    /// Reloads the page when requested.
    refresh: Refresh,
    /// Where the page starts; `None` for the newest.
    cursor: RwSignal<Option<String>>,
) -> impl IntoView {
    let error = RwSignal::new(None::<String>);
    let data = LocalResource::new(move || {
        refresh.track();
        let cursor = cursor.get();
        async move {
            Client::browser()
                .notification_deliveries(cursor.as_deref(), DEFAULT_PAGE_SIZE)
                .await
                .user_error()
        }
    });
    let retrying = RwSignal::new(false);
    let retry = Retry {
        allowed: can(Permission::Global(GlobalPermission::SystemOperate)),
        busy: retrying,
        run: Callback::new(move |id: String| {
            if retrying.get_untracked() {
                return;
            }
            retrying.set(true);
            spawn_local(async move {
                match Client::browser().retry_notification(&id).await {
                    Ok(()) => {
                        error.set(None);
                        refresh.request();
                    }
                    Err(e) => error.set(Some(e.user_message())),
                }
                retrying.set(false);
            });
        }),
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Deliveries"</h3>
                </div>
            </header>
            <div class="stack-sm">
                {move || error.get().map(|e| Tone::Bad.notice(e))}
                {loaded(
                    data,
                    "Loading deliveries…",
                    move |page| {
                        view! {
                            <div class="table-wrap">
                                {if page.items.is_empty() {
                                    empty("No notification deliveries.")
                                } else {
                                    view! {
                                        <table class="table">
                                            <thead>
                                                <tr>
                                                    <th>"Destination"</th>
                                                    <th>"Category"</th>
                                                    <th>"About"</th>
                                                    <th>"State"</th>
                                                    <th class="num">"Attempts"</th>
                                                    <th>"Updated"</th>
                                                    <th>"Last error"</th>
                                                    <th></th>
                                                </tr>
                                            </thead>
                                            <tbody>
                                                {page
                                                    .items
                                                    .into_iter()
                                                    .map(|delivery| delivery_row(delivery, retry))
                                                    .collect_view()}
                                            </tbody>
                                        </table>
                                    }
                                        .into_any()
                                }}
                            </div>
                            {older_page(cursor, page.next_cursor, "Older deliveries")}
                        }
                            .into_any()
                    },
                )}
            </div>
        </section>
    }
}

/// Table row for one delivery, with a button that runs `retry` on a failed
/// one when allowed.
fn delivery_row(delivery: NotificationDelivery, retry: Retry) -> AnyView {
    let id = delivery.id.clone();
    let tone = match delivery.state {
        DeliveryState::Delivered => Tone::Ok,
        DeliveryState::Failed => Tone::Bad,
        DeliveryState::Pending => Tone::Pending,
        DeliveryState::Cancelled => Tone::Neutral,
    };
    view! {
        <tr>
            <td title={delivery.id.clone()}>{delivery.destination}</td>
            <td>{delivery.category.label()}</td>
            <td>{delivery.subject.describe().unwrap_or_else(|| "daemon".into())}</td>
            <td>{tone.badge(delivery.state.to_string())}</td>
            <td class="num">{delivery.attempts}</td>
            <td class="muted">{when(delivery.updated_at_ms)}</td>
            <td class="muted">{delivery.last_error.unwrap_or_default()}</td>
            <td class="actions">
                {(delivery.state == DeliveryState::Failed && retry.allowed.get())
                    .then(|| {
                        view! {
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={move || retry.busy.get()}
                                on:click={move |_| retry.run.run(id.clone())}
                            >
                                "Retry"
                            </button>
                        }
                    })}
            </td>
        </tr>
    }
    .into_any()
}
