//! Browser navigation guards for pages that ask before they are left, such
//! as an editor with unsaved edits, and for piqueld updates.
use super::super::{BestEffort, confirm_leave};
use crate::application::{Tab, slug};
use leptos::ev;
use leptos::prelude::*;
use leptos::wasm_bindgen::closure::Closure;
use leptos::wasm_bindgen::{JsCast, JsValue};
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_location, use_navigate};

/// The page to restore after a blocked Back or Forward action.
#[derive(Clone)]
struct GuardedLocation {
    /// The full address, including the query and fragment.
    url: String,
    /// The router's browser history state.
    state: JsValue,
}

impl GuardedLocation {
    /// Saves `guarded` with the current page while `active`, again when the
    /// page's address changes, and clears it on unmount.
    fn track<T: 'static>(
        saved: StoredValue<Option<T>, LocalStorage>,
        active: impl Fn() -> bool + 'static,
        guarded: impl Fn(Self) -> T + 'static,
    ) {
        let location = use_location();
        Effect::new(move |_| {
            saved.set_value(active().then(|| {
                location.pathname.track();
                location.search.track();
                location.hash.track();
                guarded(Self {
                    url: window().location().href().unwrap_or_default(),
                    state: window()
                        .history()
                        .and_then(|h| h.state())
                        .unwrap_or_default(),
                })
            }));
        });
        on_cleanup(move || saved.set_value(None));
    }
}

/// A page that asks before it is left.
#[derive(Clone)]
struct GuardedPage {
    /// Where the page is.
    location: GuardedLocation,
    /// What leaving asks.
    message: &'static str,
    /// Whether leaving was already allowed, until the page starts or stops
    /// asking, or moves.
    released: bool,
}

/// Back and Forward stay on an active update or ask before leaving a page
/// that asks first.
#[derive(Clone, Copy)]
pub(in crate::browser) struct HistoryGuard {
    /// The page following an update, even when it also asks before leaving.
    update: StoredValue<Option<GuardedLocation>, LocalStorage>,
    /// The page that asks before it is left, such as an editor with unsaved
    /// changes.
    page: StoredValue<Option<GuardedPage>, LocalStorage>,
}

impl HistoryGuard {
    /// Installs the guard before the router so it sees history events first.
    pub(in crate::browser) fn install() {
        let guard = Self {
            update: StoredValue::new_local(None),
            page: StoredValue::new_local(None),
        };
        provide_context(guard);
        let listener = window_event_listener(ev::popstate, move |event| {
            let blocked = guard.update.get_value().or_else(|| {
                guard
                    .page
                    .get_value()
                    .filter(|page| !page.released && !confirm_leave(page.message))
                    .map(|page| page.location)
            });
            if let Some(location) = blocked {
                event.stop_immediate_propagation();
                if let Ok(history) = window().history() {
                    history
                        .push_state_with_url(&location.state, "", Some(&location.url))
                        .best_effort();
                }
            }
        });
        on_cleanup(move || listener.remove());
    }

    /// Keeps the updates dialog mounted while it cannot be dismissed.
    pub(in crate::browser) fn during_update(busy: Signal<bool>) {
        GuardedLocation::track(
            expect_context::<Self>().update,
            move || busy.get(),
            |location| location,
        );
    }

    /// Whether leaving the shown page asks first, unless leaving it was
    /// already allowed since it last started or stopped asking.
    fn blocked(self) -> bool {
        self.page
            .with_value(|page| page.as_ref().is_some_and(|page| !page.released))
    }

    /// Asks the guarded page's message, if leaving it asks first, before
    /// leaving it some other way than a link or the history, such as by
    /// signing out. Returns whether to leave.
    pub(in crate::browser) fn may_leave(self) -> bool {
        self.page
            .get_value()
            .is_none_or(|page| page.released || confirm_leave(page.message))
    }

    /// Stops asking, after [`Self::may_leave`] allowed leaving, until the
    /// page starts or stops asking again, such as for a new recovery key.
    pub(in crate::browser) fn release(self) {
        self.set_released(true);
    }

    /// Asks again, after leaving failed once [`Self::release`] stopped it.
    pub(in crate::browser) fn restore(self) {
        self.set_released(false);
    }

    /// Sets whether leaving was already allowed.
    fn set_released(self, released: bool) {
        self.page.update_value(|page| {
            if let Some(page) = page {
                page.released = released;
            }
        });
    }
}

/// Keeps the shown `tab` in the address as `?tab=<slug>`, so reloading, or
/// sharing the link, opens the same tab. The address is replaced, never
/// pushed, so Back still leaves the page, and only once the tab changes:
/// the initial one came from the address, which may name a record to open
/// on it, such as `?release=`.
pub(in crate::browser) fn remember_tab(tab: RwSignal<Tab>) {
    let navigate = use_navigate();
    let location = use_location();
    Effect::new(move |previous: Option<Tab>| {
        let shown = tab.get();
        if previous.is_some_and(|previous| previous != shown) {
            let path = location.pathname.get_untracked();
            navigate(
                &format!("{path}?tab={}", slug(shown.title())),
                NavigateOptions {
                    replace: true,
                    scroll: false,
                    ..NavigateOptions::default()
                },
            );
        }
        shown
    });
}

/// Asks `message` before leaving the page while `blocked`, covering page
/// unload (`beforeunload`, which shows the browser's own message),
/// back/forward (via `HistoryGuard`), and link clicks (except links with a
/// `download` attribute or `target="_blank"`). All listeners are removed
/// when the page unmounts.
pub(in crate::browser) fn guard_navigation(blocked: Signal<bool>, message: &'static str) {
    let guard = expect_context::<HistoryGuard>();
    let listener = window_event_listener(ev::beforeunload, move |event| {
        if guard.blocked() {
            event.prevent_default();
            event.set_return_value("");
        }
    });
    on_cleanup(move || listener.remove());
    GuardedLocation::track(
        guard.page,
        move || blocked.get(),
        move |location| GuardedPage {
            location,
            message,
            released: false,
        },
    );
    let callback = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        if !guard.blocked() {
            return;
        }
        let anchor = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .and_then(|element| element.closest("a[href]").ok().flatten())
            .filter(|anchor| {
                !anchor.has_attribute("download")
                    && anchor.get_attribute("target").as_deref() != Some("_blank")
            });
        if anchor.is_some() && !confirm_leave(message) {
            event.prevent_default();
            event.stop_propagation();
        }
    });
    let document = document();
    if document
        .add_event_listener_with_callback_and_bool("click", callback.as_ref().unchecked_ref(), true)
        .is_ok()
    {
        let listener = StoredValue::new_local((document, callback));
        on_cleanup(move || {
            listener.with_value(|(document, callback)| {
                document
                    .remove_event_listener_with_callback_and_bool(
                        "click",
                        callback.as_ref().unchecked_ref(),
                        true,
                    )
                    .best_effort();
            });
        });
    }
}
