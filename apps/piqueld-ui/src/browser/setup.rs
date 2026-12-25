//! The Overview's setup checklist, built from the installation checks
//! `piquelctl doctor` runs, and the Settings action that shows the items the
//! account hides again.
use super::auth::{ActionError, Feedback, Shown, account_session, signed_in};
use super::ui::{Icon, Tone, row_detail, sentence_case};
use super::{UserError, access::can, forget, stored};
use crate::overview::{SetupChecklist, SetupTask};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::A;
use leptos_router::{NavigateOptions, hooks::use_navigate};
use piqueld_client::{
    Client, ClientError,
    access::{GlobalPermission, Permission},
    setup::SetupItem,
};

/// The items the signed-in account hides from the checklist, as the daemon
/// keeps them. Reading and changing them take turns, so a late answer never
/// undoes a later change on screen.
#[derive(Clone, Copy)]
struct Hidden {
    /// The account's ID; `None` for the host operator, which hides nothing.
    account: StoredValue<Option<String>>,
    /// The hidden items; `None` until [`Self::load`] first finishes.
    items: RwSignal<Option<Vec<SetupItem>>>,
    /// Whether a read or change is running, and the last one's error.
    feedback: Feedback,
}

impl Hidden {
    /// The hidden items of whoever is signed in, being read, with their
    /// errors in `feedback`.
    fn new(feedback: Feedback) -> Self {
        let account =
            signed_in().with_untracked(|who| who.as_ref()?.user().map(|user| user.id.clone()));
        let hidden = Self {
            account: StoredValue::new(account),
            items: RwSignal::new(None),
            feedback,
        };
        hidden.load();
        hidden
    }

    /// Whether any item is hidden.
    fn any(self) -> bool {
        self.items
            .with(|items| items.as_ref().is_some_and(|items| !items.is_empty()))
    }

    /// Reads the hidden items again, after moving those this browser kept to
    /// the daemon. When that fails, those read before stay hidden.
    fn load(self) {
        let Some(account) = self.account.get_value() else {
            self.items.set(Some(Vec::new()));
            return;
        };
        self.feedback.run(async move {
            let read = async {
                Self::import(&account).await?;
                Client::browser().hidden_setup_items(&account).await
            };
            let read = read.await.user_error();
            self.items.try_update(|items| match &read {
                Ok(hidden) => *items = Some(hidden.items.clone()),
                Err(_) => {
                    items.get_or_insert_default();
                }
            });
            read.map(|_| Shown::default()).map_err(|error| {
                ActionError::Message(format!("Reading your hidden setup items failed: {error}"))
            })
        });
    }

    /// Moves the items an earlier dashboard kept in this browser for
    /// `account`, in `localStorage` under `piqueld.setup.dismissed.<account>`,
    /// to the daemon. Leaves them there when that fails, as it does while
    /// another account is signed in. Stops once another page moved them, as
    /// the account may show them again since.
    async fn import(account: &str) -> Result<(), ClientError> {
        let key = format!("piqueld.setup.dismissed.{account}");
        let Some(saved) = stored(&key) else {
            return Ok(());
        };
        for name in saved.split(',') {
            if stored(&key).is_none() {
                return Ok(());
            }
            if let Some(item) = SetupItem::parse(&name.replace('-', "_")) {
                Client::browser().hide_setup_item(account, item).await?;
            }
        }
        forget(&key);
        Ok(())
    }

    /// Hides `item`.
    fn hide(self, item: SetupItem) {
        self.change(async move |account| {
            let hidden = Client::browser().hide_setup_item(&account, item).await?;
            self.items.try_set(Some(hidden.items));
            Ok(())
        });
    }

    /// Shows every item again, then opens the Overview unless the page was
    /// left meanwhile.
    fn show(self, navigate: impl Fn(&str, NavigateOptions) + 'static) {
        self.change(async move |account| {
            Client::browser().show_setup_items(&account).await?;
            if !self.items.is_disposed() {
                navigate("/dashboard/", NavigateOptions::default());
            }
            Ok(())
        });
    }

    /// Runs `change` with the account's ID; does nothing for the host
    /// operator.
    fn change(self, change: impl AsyncFnOnce(String) -> Result<(), ClientError> + 'static) {
        if let Some(account) = self.account.get_value() {
            self.feedback.run(async move {
                change(account).await?;
                Ok(Shown::default())
            });
        }
    }
}

/// The checklist on the Overview, for accounts with `system:read`: items
/// not set up yet and on their way, which an account may hide, and items set
/// up but not working, each linking to where to act on it. The checks probe
/// the network, so they run when the page opens and on demand.
/// Nothing shows until a run succeeds, or once nothing is left; a later
/// run that fails says so over the previous result.
#[component]
pub(super) fn SetupChecklistCard() -> impl IntoView {
    let readable = can(Permission::Global(GlobalPermission::SystemRead));
    view! {
        <Show when={move || readable.get()}>
            <Checklist />
        </Show>
    }
}

/// [`SetupChecklistCard`] once the account may read the checks.
#[component]
fn Checklist() -> impl IntoView {
    let account = account_session();
    let hidden = Hidden::new(Feedback::new());
    let report = RwSignal::new(None);
    let failure = RwSignal::new(None::<String>);
    let running = RwSignal::new(false);
    let run = move || {
        running.set(true);
        spawn_local(async move {
            match Client::browser().system_checks().await.user_error() {
                Ok(checks) => {
                    report.try_set(Some(checks));
                    failure.try_set(None);
                }
                Err(error) => {
                    failure.try_set(Some(error));
                }
            }
            running.try_set(false);
        });
    };
    run();
    let list = Memo::new(move |_| {
        report.with(|report| {
            hidden
                .items
                .with(|items| Some(SetupChecklist::new(report.as_ref()?, items.as_ref()?)))
        })
    });
    move || {
        let list = list.get().filter(|list| !list.is_empty())?;
        let (done, total) = (list.done, list.total());
        let in_progress = done + list.in_progress.len();
        let progress = list.progress();
        let hideable = list.hideable();
        let group =
            |heading: &'static str, tasks: &[SetupTask], row: fn(&SetupTask, Hidden) -> AnyView| {
                (!tasks.is_empty()).then(|| {
                    let rows = tasks.iter().map(|task| row(task, hidden)).collect_view();
                    view! {
                        <h4 class="setup-group">{heading}</h4>
                        <ul class="setup-items">{rows}</ul>
                    }
                })
            };
        let set_up = group("Not set up", &list.to_set_up, set_up_row);
        let wait = group("In progress", &list.in_progress, in_progress_row);
        let repair = group("Set up, not working", &list.to_repair, repair_row);
        Some(view! {
            <section class="card card-flush setup-checklist" aria-labelledby="setup-checklist-heading">
                <header>
                    <div>
                        <h3 id="setup-checklist-heading">"Finish setting up"</h3>
                        <p>
                            {format!("{progress}.")}
                            {move || {
                                (hideable && account.get())
                                    .then_some(" Hide what you don't need; Settings shows it again.")
                            }}
                        </p>
                    </div>
                    <button
                        type="button"
                        class="btn btn-sm"
                        disabled={move || running.get()}
                        on:click={move |_| {
                            hidden.load();
                            run();
                        }}
                    >
                        {Icon::Refresh.view()}
                        {move || if running.get() { "Checking…" } else { "Check again" }}
                    </button>
                </header>
                <div
                    class="setup-progress"
                    role="progressbar"
                    aria-label="Setup progress"
                    aria-valuemin="0"
                    aria-valuemax={total.to_string()}
                    aria-valuenow={done.to_string()}
                    aria-valuetext={progress}
                >
                    {(0..total)
                        .map(|segment| {
                            let state = if segment < done {
                                "done"
                            } else if segment < in_progress {
                                "in-progress"
                            } else {
                                "left"
                            };
                            view! { <span data-segment={state}></span> }
                        })
                        .collect_view()}
                </div>
                {move || failure.get().map(|error| Tone::Bad.notice(format!("Checking again failed, so this is the previous result: {error}")))}
                {hidden.feedback.error_view()}
                {set_up}
                {wait}
                {repair}
            </section>
        })
    }
}

/// A task's title, what its check found and what to do next: `otherwise`
/// when the check doesn't say.
fn title(task: &SetupTask, otherwise: Option<&str>) -> impl IntoView + use<> {
    let found = sentence(&task.check.message);
    let detail = match task.check.next_step.as_deref().or(otherwise) {
        Some(step) => format!("{found} {step}"),
        None => found,
    };
    view! {
        <span class="title">
            {task.item.title()}
            {row_detail(detail)}
        </span>
    }
}

/// `message` as a sentence, ending with a full stop and starting with an
/// upper-case letter unless it starts with an address, such as `tls://…`,
/// or a name, such as `cloudflare-main:`.
fn sentence(message: &str) -> String {
    let starts_with_name = message
        .split_whitespace()
        .next()
        .is_some_and(|word| word.contains("://") || word.ends_with(':'));
    let mut sentence = if starts_with_name {
        message.to_owned()
    } else {
        sentence_case(message)
    };
    if !sentence.ends_with('.') {
        sentence.push('.');
    }
    sentence
}

/// A button labelled `label` that hides `item`; nothing for the host
/// operator, which has no account to hide it for.
fn hide_button(label: &'static str, item: SetupItem, hidden: Hidden) -> impl IntoView {
    let account = account_session();
    view! {
        <Show when={move || account.get()}>
            <button
                type="button"
                class="btn btn-sm btn-ghost"
                aria-label={format!("{label}: {}", item.title())}
                disabled={move || hidden.feedback.busy.get()}
                on:click={move |_| hidden.hide(item)}
            >
                {label}
            </button>
        </Show>
    }
}

/// An item not set up, with where to set it up and a button hiding it.
fn set_up_row(task: &SetupTask, hidden: Hidden) -> AnyView {
    view! {
        <li class="list-row setup-item">
            <span class="setup-mark" aria-hidden="true"></span>
            {title(task, None)}
            <span class="btn-group">
                <A href={task.place()} attr:class="btn btn-sm">"Set up"</A>
                {hide_button("Not needed", task.item, hidden)}
            </span>
        </li>
    }
    .into_any()
}

/// An item set up and on its way, with its state, where to follow it and a
/// button hiding it.
fn in_progress_row(task: &SetupTask, hidden: Hidden) -> AnyView {
    view! {
        <li class="list-row setup-item">
            {state_badge(task)}
            {title(task, Some("Nothing to do yet: check again in a moment."))}
            <span class="btn-group">
                <A href={task.status()} attr:class="btn btn-sm">"View"</A>
                {hide_button("Hide", task.item, hidden)}
            </span>
        </li>
    }
    .into_any()
}

/// An item set up but not working, with its state and where to repair it.
/// It can't be hidden.
fn repair_row(task: &SetupTask, _: Hidden) -> AnyView {
    view! {
        <li class="list-row setup-item">
            {state_badge(task)}
            {title(task, None)}
            <A href={task.status()} attr:class="btn btn-sm">"Repair"</A>
        </li>
    }
    .into_any()
}

/// The state of a task's check, as a badge.
fn state_badge(task: &SetupTask) -> impl IntoView + use<> {
    task.check
        .state
        .map(|state| Tone::from(state).badge(state.as_str()))
}

/// The Settings header's button showing the items the account hides from
/// the checklist again, then opening the Overview; nothing while none is
/// hidden, or for accounts that can't see the checklist.
#[component]
pub(super) fn ShowHiddenSetup(
    /// Holds its errors, for the page to show below its header.
    feedback: Feedback,
) -> impl IntoView {
    let readable = can(Permission::Global(GlobalPermission::SystemRead));
    view! {
        <Show when={move || readable.get()}>
            <ShowHidden feedback={feedback} />
        </Show>
    }
}

/// [`ShowHiddenSetup`] once the account may read the checks.
#[component]
fn ShowHidden(
    /// Holds its errors.
    feedback: Feedback,
) -> impl IntoView {
    let hidden = Hidden::new(feedback);
    let navigate = use_navigate();
    view! {
        <Show when={move || hidden.any()}>
            <button
                type="button"
                class="btn"
                disabled={move || hidden.feedback.busy.get()}
                on:click={
                    let navigate = navigate.clone();
                    move |_| hidden.show(navigate.clone())
                }
            >
                "Show hidden setup items"
            </button>
        </Show>
    }
}
