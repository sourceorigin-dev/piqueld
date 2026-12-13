//! Browser navigation guards for unsaved edits and piqueld updates.
use super::super::{BestEffort, confirm_leave};
use crate::application::{Tab, slug};
use leptos::ev;
use leptos::prelude::*;
use leptos::wasm_bindgen::closure::Closure;
use leptos::wasm_bindgen::{JsCast, JsValue};
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_location, use_navigate};
use std::collections::BTreeSet;

/// The page to restore after a blocked Back or Forward action.
#[derive(Clone)]
struct GuardedLocation {
    /// The full address, including the query and fragment.
    url: String,
    /// The router's browser history state.
    state: JsValue,
}

impl GuardedLocation {
    /// Saves the current page while `active`, clearing it on unmount.
    fn track(saved: StoredValue<Option<Self>, LocalStorage>, active: impl Fn() -> bool + 'static) {
        let location = use_location();
        Effect::new(move |_| {
            saved.set_value(active().then(|| {
                location.pathname.track();
                location.search.track();
                location.hash.track();
                Self {
                    url: window().location().href().unwrap_or_default(),
                    state: window()
                        .history()
                        .and_then(|h| h.state())
                        .unwrap_or_default(),
                }
            }));
        });
        on_cleanup(move || saved.set_value(None));
    }
}

/// Back and Forward stay on an active update or ask before discarding edits.
#[derive(Clone, Copy)]
pub(in crate::browser) struct HistoryGuard {
    /// The page following an update, even when it also has unsaved edits.
    update: StoredValue<Option<GuardedLocation>, LocalStorage>,
    /// The editor with unsaved changes.
    editor: StoredValue<Option<GuardedLocation>, LocalStorage>,
}

impl HistoryGuard {
    /// Installs the guard before the router so it sees history events first.
    pub(in crate::browser) fn install() {
        let guard = Self {
            update: StoredValue::new_local(None),
            editor: StoredValue::new_local(None),
        };
        provide_context(guard);
        let listener = window_event_listener(ev::popstate, move |event| {
            let blocked = guard.update.get_value().or_else(|| {
                guard.editor.get_value().filter(|_| {
                    !confirm_leave("Leave this application and discard unsaved form edits?")
                })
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
        GuardedLocation::track(expect_context::<Self>().update, move || busy.get());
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

/// Asks for confirmation before leaving an editor with unsaved edits, covering
/// page unload (`beforeunload`), back/forward (via `HistoryGuard`), and link clicks
/// (except links with a `download` attribute or `target="_blank"`).
/// All listeners are removed when the editor unmounts.
pub(super) fn guard_navigation(dirty: RwSignal<BTreeSet<String>>) {
    let listener = window_event_listener(ev::beforeunload, move |event| {
        if !dirty.get_untracked().is_empty() {
            event.prevent_default();
            event.set_return_value("");
        }
    });
    on_cleanup(move || listener.remove());
    GuardedLocation::track(expect_context::<HistoryGuard>().editor, move || {
        dirty.with(|groups| !groups.is_empty())
    });
    let callback = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        if dirty.get_untracked().is_empty() {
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
        if anchor.is_some()
            && !confirm_leave(
                "Leave this application and discard unsaved form edits? Saved configuration is already stored.",
            )
        {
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
