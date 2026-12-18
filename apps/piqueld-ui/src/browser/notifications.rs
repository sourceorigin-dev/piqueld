//! `/notifications` page: destinations, what each receives, and the delivery
//! history.
use super::observability::{Outcome, Refresh, older_page};
use super::ui::{
    Icon, Modal, PageHeader, Tone, checkbox, draft_form, empty, loaded, member_checkbox,
    text_field, when,
};
use super::{ClientErrorExt, UserError, access::can, confirm, dashboard_context};
use crate::overview::{DestinationDraft, Receives};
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
    let manage = can(Permission::Global(GlobalPermission::NotificationsManage));
    let applications = dashboard_context().signals.applications;
    let outcome = Outcome::new();
    let form = DestinationForm::new();
    let opened = RwSignal::new(false);
    let data = LocalResource::new(move || {
        refresh.track();
        async move {
            Client::browser()
                .notification_destinations()
                .await
                .user_error()
        }
    });
    let invalid = RwSignal::new(None::<String>);
    let edit = move |destination: Option<NotificationDestination>| {
        form.load(destination.as_ref());
        invalid.set(None);
        opened.set(true);
    };
    let save = move || match form.draft().request() {
        Ok((name, request)) => {
            opened.set(false);
            outcome.run(
                async move {
                    Client::browser()
                        .put_notification_destination(&name, &request)
                        .await
                },
                |destination| format!("Saved {}.", destination.name),
                refresh,
            );
        }
        Err(message) => invalid.set(Some(message)),
    };
    let row = move |destination: NotificationDestination| {
        let name = destination.name.to_string();
        let (test, remove) = (name.clone(), name.clone());
        let settings = destination.settings.clone();
        let (configured, stored) = (destination.configured, destination.overrides_stored);
        let source = match (configured, stored) {
            (false, _) => None,
            (true, false) => Some("Set in the configuration file"),
            (true, true) => Some("Set in the configuration file, over a saved destination"),
        };
        view! {
            <tr>
                <td>
                    <strong>{name.clone()}</strong>
                    {source.map(|source| view! { <div class="muted">{source}</div> })}
                </td>
                <td>{settings.kind.to_string()}</td>
                <td>
                    {applications
                        .with_untracked(|applications| {
                            Receives {
                                settings: &settings,
                                applications,
                            }
                                .to_string()
                        })}
                </td>
                <td>
                    {if settings.enabled {
                        Tone::Ok.badge("enabled")
                    } else {
                        Tone::Neutral.badge("disabled")
                    }}
                </td>
                <td class="actions">
                    <Show when={move || manage.get()}>
                        <span class="btn-group btn-group-end">
                            <button
                                type="button"
                                class="btn btn-sm"
                                disabled={move || outcome.busy.get()}
                                on:click={
                                    let name = test.clone();
                                    move |_| {
                                        let name = name.clone();
                                        outcome.run(
                                            async move {
                                                Client::browser()
                                                    .test_notification_destination(&name)
                                                    .await
                                            },
                                            |test| match test.error {
                                                None => "The test notification was acknowledged.".into(),
                                                Some(error) => format!("The test notification failed: {error}"),
                                            },
                                            refresh,
                                        );
                                    }
                                }
                            >
                                "Test"
                            </button>
                            {(!configured)
                                .then(|| {
                                    view! {
                                <button
                                    type="button"
                                    class="btn btn-sm"
                                    disabled={move || outcome.busy.get()}
                                    on:click={
                                        let destination = destination.clone();
                                        move |_| edit(Some(destination.clone()))
                                    }
                                >
                                    "Edit"
                                </button>
                                    }
                                })}
                            {(!configured || stored)
                                .then(|| {
                                    view! {
                            <button
                                type="button"
                                class="btn btn-ghost btn-sm"
                                disabled={move || outcome.busy.get()}
                                on:click={
                                    let name = remove.clone();
                                    move |_| {
                                        let message = if configured {
                                            format!(
                                                "Delete the destination saved as {name}? The configuration file's stays in use.",
                                            )
                                        } else {
                                            format!(
                                                "Delete {name}? Its pending deliveries are cancelled.",
                                            )
                                        };
                                        let name = name.clone();
                                        confirm("Delete destination", message, move || {
                                            outcome.run(
                                                async move {
                                                    Client::browser()
                                                        .delete_notification_destination(&name)
                                                        .await
                                                },
                                                |()| "Destination deleted.".into(),
                                                refresh,
                                            );
                                        });
                                    }
                                }
                            >
                                {if configured { "Delete saved" } else { "Delete" }}
                            </button>
                                    }
                                })}
                        </span>
                    </Show>
                </td>
            </tr>
        }
    };
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>"Destinations"</h3>
                    <p>
                        "Webhooks receiving notifications. Each chooses its categories, applications and previews; daemon notifications reach it whatever its applications."
                    </p>
                </div>
                <Show when={move || manage.get()}>
                    <button
                        type="button"
                        class="btn btn-sm btn-primary"
                        on:click={move |_| edit(None)}
                    >
                        {Icon::Plus.view()}
                        "Add destination"
                    </button>
                </Show>
            </header>
            <div class="stack-sm">
                {move || outcome.message.get().map(|(tone, message)| tone.notice(message))}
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
                                        {destinations.into_iter().map(row).collect_view()}
                                    </tbody>
                                </table>
                            </div>
                        }
                            .into_any()
                    },
                )}
            </div>
            <Modal title="Notification destination" opened={opened} wide=true>
                {form.view()}
                {move || invalid.get().map(|message| Tone::Bad.notice(message))}
                <div class="form-actions">
                    <button
                        type="button"
                        class="btn btn-primary"
                        disabled={move || outcome.busy.get()}
                        on:click={move |_| save()}
                    >
                        "Save destination"
                    </button>
                </div>
            </Modal>
        </section>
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
                <label class="field">
                    <span>"Webhook URL"</span>
                    <input
                        type="password"
                        autocomplete="off"
                        placeholder={move || {
                            if self.existing.get() { "Unchanged" } else { "https://…" }
                        }}
                        prop:value={move || self.url.get()}
                        on:input={move |event| self.url.set(event_target_value(&event))}
                    />
                </label>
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
