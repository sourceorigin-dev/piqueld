//! The Overview's setup checklist, built from the installation checks
//! `piquelctl doctor` runs, and the Settings action that shows the goals it
//! hides again.
use super::ui::{Icon, Tone, guide_url, row_detail, sentence_case};
use super::{UserError, access::can, auth::signed_in, store, stored};
use crate::overview::{SetupChecklist, SetupGoal, SetupItem, SetupPlace};
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::A;
use leptos_router::{NavigateOptions, hooks::use_navigate};
use piqueld_client::{
    Client,
    access::{GlobalPermission, Permission},
    auth::Principal,
};
use std::collections::BTreeSet;

/// The goals the signed-in account hid from the checklist, kept in
/// `localStorage` under `piqueld.setup.dismissed.<account>`: a preference of
/// the account in this browser, never a setting of the installation.
#[derive(Clone, Copy)]
struct Dismissed {
    /// The hidden goals.
    goals: RwSignal<BTreeSet<SetupGoal>>,
    /// Who is signed in, whose goals these are.
    who: Signal<Option<Principal>>,
}

impl Dismissed {
    /// Reads the signed-in account's hidden goals, again whenever another
    /// signs in.
    fn new() -> Self {
        let who = signed_in();
        let goals = RwSignal::new(BTreeSet::new());
        Effect::new(move |_| {
            let saved = who
                .with(|who| Self::key(who.as_ref()))
                .and_then(|key| stored(&key));
            goals.set(saved.map_or_else(BTreeSet::new, |keys| SetupGoal::parse_list(&keys)));
        });
        Self { goals, who }
    }

    /// The `localStorage` key of `principal`'s hidden goals.
    fn key(principal: Option<&Principal>) -> Option<String> {
        let who = match principal? {
            Principal::User(user) => user.id.clone(),
            Principal::Operator(operator) => format!("operator-{}", operator.uid),
        };
        Some(format!("piqueld.setup.dismissed.{who}"))
    }

    /// Changes the hidden goals with `change`, and stores them.
    fn update(self, change: impl FnOnce(&mut BTreeSet<SetupGoal>)) {
        self.goals.update(change);
        let key = self.who.with_untracked(|who| Self::key(who.as_ref()));
        if let Some(key) = key {
            store(&key, &self.goals.with_untracked(SetupGoal::list));
        }
    }
}

/// The checklist on the Overview, for accounts with `system:read`: goals
/// not set up yet, each linking to where to set it up and dismissable, and
/// goals set up but not working, each linking to where to repair it. The
/// checks probe the network, so they run when the page opens and on demand.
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
    let dismissed = Dismissed::new();
    let report = RwSignal::new(None);
    let failure = RwSignal::new(None::<String>);
    let running = RwSignal::new(false);
    let run = move || {
        running.set(true);
        spawn_local(async move {
            match Client::browser().system_checks().await.user_error() {
                Ok(checks) => {
                    report.set(Some(checks));
                    failure.set(None);
                }
                Err(error) => failure.set(Some(error)),
            }
            running.set(false);
        });
    };
    run();
    let list = Memo::new(move |_| {
        report.with(|report| {
            report.as_ref().map(|report| {
                dismissed
                    .goals
                    .with(|goals| SetupChecklist::new(report, goals))
            })
        })
    });
    move || {
        let list = list.get().filter(|list| !list.is_empty())?;
        let done = list.done;
        let total = list.total();
        let hideable = !list.to_set_up.is_empty();
        let set_up = (!list.to_set_up.is_empty()).then(|| {
            let rows = list
                .to_set_up
                .iter()
                .map(|item| set_up_row(item, dismissed))
                .collect_view();
            view! {
                <h4 class="setup-group">"Not set up"</h4>
                <ul class="setup-items">{rows}</ul>
            }
        });
        let repair = (!list.to_repair.is_empty()).then(|| {
            let rows = list.to_repair.iter().map(repair_row).collect_view();
            view! {
                <h4 class="setup-group">"Set up, not working"</h4>
                <ul class="setup-items">{rows}</ul>
            }
        });
        Some(view! {
            <section class="card card-flush setup-checklist" aria-labelledby="setup-checklist-heading">
                <header>
                    <div>
                        <h3 id="setup-checklist-heading">"Finish setting up"</h3>
                        <p>
                            {format!("{done} of {total} done.")}
                            {hideable.then_some(" Hide what you don't need; Settings shows it again.")}
                        </p>
                    </div>
                    <button
                        type="button"
                        class="btn btn-sm"
                        disabled={move || running.get()}
                        on:click={move |_| run()}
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
                >
                    {(0..total).map(|goal| view! { <span data-done={(goal < done).then_some("")}></span> }).collect_view()}
                </div>
                {move || failure.get().map(|error| Tone::Bad.notice(format!("Checking again failed, so this is the previous result: {error}")))}
                {set_up}
                {repair}
            </section>
        })
    }
}

/// A goal's title and what its check found.
fn title(item: &SetupItem) -> impl IntoView + use<> {
    let detail = match &item.check.next_step {
        Some(step) => format!("{} {step}", sentence(&item.check.message)),
        None => sentence(&item.check.message),
    };
    view! {
        <span class="title">
            {item.goal.title()}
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

/// A goal not set up, with where to set it up and a button hiding it.
fn set_up_row(item: &SetupItem, dismissed: Dismissed) -> impl IntoView + use<> {
    let goal = item.goal;
    let link = match goal.place() {
        SetupPlace::Dashboard(href) => view! {
            <A href={href} attr:class="btn btn-sm">"Set up"</A>
        }
        .into_any(),
        SetupPlace::Guide(page) => view! {
            <a
                class="btn btn-sm"
                href={guide_url(page)}
                target="_blank"
                rel="noreferrer"
            >
                {Icon::Book.view()}
                "How to set up"
            </a>
        }
        .into_any(),
    };
    view! {
        <li class="list-row setup-item">
            <span class="setup-mark" aria-hidden="true"></span>
            {title(item)}
            <span class="btn-group">
                {link}
                <button
                    type="button"
                    class="btn btn-sm btn-ghost"
                    aria-label={format!("Not needed: {}", goal.title())}
                    on:click={move |_| dismissed.update(|goals| {
                        goals.insert(goal);
                    })}
                >
                    "Not needed"
                </button>
            </span>
        </li>
    }
}

/// A goal set up but not working, with its state and where to repair it.
fn repair_row(item: &SetupItem) -> impl IntoView + use<> {
    let state = item.check.state;
    view! {
        <li class="list-row setup-item">
            {state.map(|state| Tone::from(state).badge(state.as_str()))}
            {title(item)}
            <A href={item.goal.repair()} attr:class="btn btn-sm">"Repair"</A>
        </li>
    }
}

/// The Settings header's button showing the goals the account hid from the
/// checklist again, then opening the Overview; nothing while none is
/// hidden, or for accounts that can't see the checklist.
#[component]
pub(super) fn ShowHiddenSetup() -> impl IntoView {
    let readable = can(Permission::Global(GlobalPermission::SystemRead));
    let dismissed = Dismissed::new();
    let navigate = use_navigate();
    move || {
        let hidden = dismissed.goals.with(|goals| !goals.is_empty());
        (readable.get() && hidden).then(|| {
            let navigate = navigate.clone();
            view! {
                <button
                    type="button"
                    class="btn"
                    on:click={move |_| {
                        dismissed.update(BTreeSet::clear);
                        navigate("/dashboard/", NavigateOptions::default());
                    }}
                >
                    "Show hidden setup items"
                </button>
            }
        })
    }
}
