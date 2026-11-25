//! Guards that ask before browser navigation leaves a page, such as an
//! editor with unsaved edits.
use super::super::confirm_leave;
use crate::application::slug;
use leptos::ev;
use leptos::prelude::*;
use leptos::wasm_bindgen::closure::Closure;
use leptos::wasm_bindgen::{JsCast, JsValue};
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_location, use_navigate};

/// The guarded page's location to restore if the user cancels a
/// back/forward navigation.
#[derive(Clone)]
struct GuardedLocation {
    /// Whether leaving asks first.
    blocked: Signal<bool>,
    /// Whether leaving was already allowed, until `blocked` changes.
    released: bool,
    /// What leaving asks.
    message: &'static str,
    /// The page's address as the router shows it, with its query and hash.
    url: String,
    /// The page's browser history state.
    state: JsValue,
}

/// App-wide `popstate` guard; holds the guarded page's location while one is mounted.
#[derive(Clone, Copy)]
pub(in crate::browser) struct HistoryGuard(RwSignal<Option<GuardedLocation>, LocalStorage>);
impl HistoryGuard {
    /// Installs the guard as context; must run before the router mounts because
    /// window-targeted history events must be intercepted before the router's listener.
    /// A cancelled `popstate` re-pushes the saved editor URL and history state.
    pub(in crate::browser) fn install() {
        let guard = Self(RwSignal::new_local(None::<GuardedLocation>));
        provide_context(guard);
        let listener = window_event_listener(ev::popstate, move |event| {
            let Some(location) = guard.0.get_untracked() else {
                return;
            };
            if guard.blocked() && !confirm_leave(location.message) {
                event.stop_immediate_propagation();
                if let Ok(history) = window().history() {
                    #[expect(
                        clippy::let_underscore_must_use,
                        reason = "best effort: a failing browser call leaves the page as it is"
                    )]
                    let _ = history.push_state_with_url(&location.state, "", Some(&location.url));
                }
            }
        });
        on_cleanup(move || listener.remove());
    }

    /// Whether leaving the shown page asks first, unless leaving it was
    /// already allowed since it last started or stopped asking.
    fn blocked(self) -> bool {
        self.0.with_untracked(|location| {
            location
                .as_ref()
                .is_some_and(|location| !location.released && location.blocked.get_untracked())
        })
    }

    /// Asks the guarded page's message, if leaving it asks first, before
    /// leaving it some other way than a link or the history, such as by
    /// signing out. Returns whether to leave.
    pub(in crate::browser) fn may_leave(self) -> bool {
        !self.blocked()
            || self.0.with_untracked(|location| {
                location
                    .as_ref()
                    .is_none_or(|location| confirm_leave(location.message))
            })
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
        self.0.update(|location| {
            if let Some(location) = location {
                location.released = released;
            }
        });
    }
}

/// Keeps the shown `tab` in the address as `?tab=<slug>`, so reloading, or
/// sharing the link, opens the same tab. The address is replaced, never
/// pushed, so Back still leaves the page, and only once the tab changes:
/// the initial one came from the address, which may name a record to open
/// on it, such as `?release=`.
pub(in crate::browser) fn remember_tab(tab: RwSignal<&'static str>) {
    let navigate = use_navigate();
    let location = use_location();
    Effect::new(move |previous: Option<&'static str>| {
        let shown = tab.get();
        if previous.is_some_and(|previous| previous != shown) {
            let path = location.pathname.get_untracked();
            navigate(
                &format!("{path}?tab={}", slug(shown)),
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
/// back/forward (via `HistoryGuard`), and link clicks (a capturing document
/// `click` listener; `download` links are exempt). All listeners are
/// removed when the page unmounts.
pub(in crate::browser) fn guard_navigation(blocked: Signal<bool>, message: &'static str) {
    #[expect(
        clippy::expect_used,
        reason = "The history guard is installed before the router renders."
    )]
    let guard = use_context::<HistoryGuard>().expect("history guard installed before router");
    let listener = window_event_listener(ev::beforeunload, move |event| {
        if guard.blocked() {
            event.prevent_default();
            event.set_return_value("");
        }
    });
    on_cleanup(move || listener.remove());
    let location = use_location();
    Effect::new(move |_| {
        blocked.track();
        let mut url = location.pathname.get();
        let search = location.search.get();
        if !search.is_empty() {
            url.push('?');
            url.push_str(&search);
        }
        let hash = location.hash.get();
        if !hash.is_empty() && !hash.starts_with('#') {
            url.push('#');
        }
        url.push_str(&hash);
        guard.0.set(Some(GuardedLocation {
            blocked,
            released: false,
            message,
            url,
            state: location.state.get_untracked().to_js_value(),
        }));
    });
    on_cleanup(move || guard.0.set(None));
    let callback = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        if !blocked.get_untracked() {
            return;
        }
        let anchor = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            .and_then(|element| element.closest("a[href]").ok().flatten())
            .filter(|anchor| !anchor.has_attribute("download"));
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
                #[expect(
                    clippy::let_underscore_must_use,
                    reason = "best effort: a failing browser call leaves the page as it is"
                )]
                let _ = document.remove_event_listener_with_callback_and_bool(
                    "click",
                    callback.as_ref().unchecked_ref(),
                    true,
                );
            });
        });
    }
}
