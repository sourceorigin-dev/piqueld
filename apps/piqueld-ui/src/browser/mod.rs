//! Leptos client-side-rendered dashboard routes and shared data services.

mod access;
mod acme;
mod addresses;
mod agents;
mod auth;
mod build_machine;
mod builds;
mod dashboard;
mod dashboard_move;
mod dns;
mod format;
mod github;
mod logs;
mod management;
mod notifications;
mod observability;
mod onboarding;
mod ports;
mod public_dns;
mod runtime;
mod settings;
mod setup;
mod ssh_hosts;
mod stream;
mod tailnet;
mod telemetry;
mod tunnel;
mod ui;
mod updates;
mod volumes;

use dashboard::{ApplicationsPage, OverviewPage, Sidebar};
use ui::{Icon, STALE, Tone, confirm, confirm_if};
use updates::UpdateView;

use crate::overview::{ApplicationRow, EnvironmentRow};
use crate::state::{
    ConnectionState, DataState, MAX_PAGES, PAGE_LIMIT, PaginationState, PollController,
};
use gloo_timers::future::TimeoutFuture;
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_router::components::{A, Outlet, ParentRoute, Route, Router, Routes};
use leptos_router::hooks::use_params_map;
use leptos_router::path;
use piqueld_client::system::{ReadinessStatus, UpdateStatus};
use piqueld_client::{
    Client, ClientError, EnvironmentDetailView, ListApplicationsOptions, OperationKind, Overview,
    SystemStatus,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use web_sys::window as browser_window;

/// Everything one successful refresh loaded, applied to `DashboardSignals` at once.
#[derive(Clone, Debug)]
struct DashboardSnapshot {
    /// Daemon status.
    system: SystemStatus,
    /// Visible findings when the account can read applications.
    overview: Option<Overview>,
    /// Readiness checks, or why they could not be read.
    readiness: Result<ReadinessStatus, String>,
    /// Every application's row.
    applications: Vec<ApplicationRow>,
    /// Whether the application listing stopped before its last page.
    incomplete: bool,
}

/// A refresh failure, split by whether the daemon was reachable at all.
#[derive(Clone, Debug)]
struct LoadFailure {
    /// Whether the daemon could not be reached at all, rather than answering with an error.
    unreachable: bool,
    /// The failure, as shown to the user.
    message: String,
}

impl From<ClientError> for LoadFailure {
    fn from(error: ClientError) -> Self {
        Self {
            unreachable: error.transport(),
            message: error.user_message(),
        }
    }
}

/// Reactive state shared by every dashboard route, written by the refresh loop.
#[derive(Clone, Copy)]
struct DashboardSignals {
    /// Daemon status; `None` until the first refresh succeeds.
    system: RwSignal<Option<SystemStatus>>,
    /// Findings from the same refresh as the application list.
    overview: RwSignal<Option<Overview>>,
    /// Every application's row from the last successful refresh.
    applications: RwSignal<Vec<ApplicationRow>>,
    /// Whether the daemon was reachable at the last refresh.
    connection: RwSignal<ConnectionState>,
    /// Whether `applications` is loading, ready, empty or stale.
    data_state: RwSignal<DataState>,
    /// The last refresh's failure message; `None` after a success.
    refresh_error: RwSignal<Option<String>>,
    /// Whether a refresh is in flight.
    refreshing: RwSignal<bool>,
    /// Readiness checks; `None` until read, or when they could not be.
    readiness: RwSignal<Option<ReadinessStatus>>,
    /// Why the readiness checks could not be read; `None` when they were.
    readiness_error: RwSignal<Option<String>>,
    /// Whether the application listing stopped before its last page, so rows may be missing.
    pagination_incomplete: RwSignal<bool>,
    /// ID of the application whose detail is shown; `None` when none is.
    selected_id: RwSignal<Option<String>>,
    /// Environment page being shown, from the route; `None` on application pages.
    selected_environment: RwSignal<Option<String>>,
    /// The selected application's detail; `None` until it loads.
    detail: RwSignal<Option<EnvironmentDetailView>>,
    /// Whether the selected application's detail is loading.
    detail_loading: RwSignal<bool>,
    /// Counts detail loads, so a load that finished after a newer one began is dropped.
    detail_request: RwSignal<u64>,
    /// How many port grant changes are in flight; while any is, the detail
    /// has no port report (see `DashboardContext::change_ports`).
    ports_changing: RwSignal<u32>,
    /// Why the selected application's detail failed to load; `None` otherwise.
    detail_error: RwSignal<Option<String>>,
    /// The release channel and its newest build, once loaded (see
    /// `Self::load_updates`).
    updates: RwSignal<Option<UpdateStatus>>,
    /// Whether the full-screen updates dialog is open.
    updates_open: RwSignal<bool>,
    /// The updater run `updates::follow_updates` follows, if any.
    update: RwSignal<UpdateView>,
    /// Whether an update, rollback or restore is running or about to reload
    /// the page; see [`UpdateView::active`].
    updating: Memo<bool>,
}

impl DashboardSignals {
    /// Creates every signal in its initial loading state.
    fn new() -> Self {
        let update = RwSignal::new(UpdateView::Idle);
        Self {
            system: RwSignal::new(None),
            overview: RwSignal::new(None),
            applications: RwSignal::new(Vec::new()),
            connection: RwSignal::new(ConnectionState::Loading),
            data_state: RwSignal::new(DataState::Loading),
            refresh_error: RwSignal::new(None),
            refreshing: RwSignal::new(false),
            readiness: RwSignal::new(None),
            readiness_error: RwSignal::new(None),
            pagination_incomplete: RwSignal::new(false),
            selected_id: RwSignal::new(None),
            selected_environment: RwSignal::new(None),
            detail: RwSignal::new(None),
            detail_loading: RwSignal::new(false),
            detail_request: RwSignal::new(0),
            ports_changing: RwSignal::new(0),
            detail_error: RwSignal::new(None),
            updates: RwSignal::new(None),
            updates_open: RwSignal::new(false),
            update,
            updating: Memo::new(move |_| update.with(UpdateView::active)),
        }
    }

    /// Starts one dashboard refresh if `PollController` grants the single in-flight slot.
    /// `manual` refreshes are queued even while hidden or busy and rerun once the current
    /// request finishes; one also discards any detail response still in flight, and stops
    /// showing it as loading, so the next detail shown is loaded after the change that
    /// asked for it. On success all dashboard signals are replaced and the selected
    /// application's detail is reloaded, or cleared if it disappeared from a complete
    /// listing. On failure application data and readiness are kept (marked stale unless
    /// still loading), since the stale notice and connection state say they are old.
    fn start_refresh(self, client: Client, controller: StoredValue<PollController>, manual: bool) {
        if self.updating.get_untracked() {
            return;
        }
        if manual {
            controller.update_value(PollController::request_manual_refresh);
            self.detail_request
                .update(|request| *request = request.wrapping_add(1));
            self.detail_loading.set(false);
        }
        if !controller
            .try_update_value(PollController::begin_request)
            .unwrap_or(false)
        {
            return;
        }
        self.refreshing.set(true);
        spawn_local(async move {
            let result = DashboardSnapshot::fetch(&client).await;
            if self.system.try_get_untracked().is_none() {
                return;
            }
            if self.updating.get_untracked() {
                controller.update_value(PollController::cancel_in_flight);
                self.refreshing.set(false);
                return;
            }
            match result {
                Ok(snapshot) => {
                    controller.update_value(PollController::record_success);
                    self.apply(snapshot, &client);
                }
                Err(failure) => {
                    controller.update_value(PollController::record_failure);
                    self.connection.set(if failure.unreachable {
                        ConnectionState::Unreachable
                    } else {
                        ConnectionState::Failed
                    });
                    if self.data_state.get_untracked() != DataState::Loading {
                        self.data_state.set(DataState::Stale);
                    }
                    self.refresh_error.set(Some(failure.message));
                    self.refreshing.set(false);
                }
            }
            if controller.with_value(PollController::manual_pending) {
                self.start_refresh(client, controller, false);
            }
        });
    }

    /// Replaces every signal with a successful refresh, then reloads the
    /// selected application's detail, or clears it if it disappeared from a
    /// complete listing.
    fn apply(self, snapshot: DashboardSnapshot, client: &Client) {
        self.system.set(Some(snapshot.system));
        self.overview.set(snapshot.overview);
        let (readiness, readiness_error) = match snapshot.readiness {
            Ok(readiness) => (Some(readiness), None),
            Err(error) => (None, Some(error)),
        };
        self.readiness.set(readiness);
        self.readiness_error.set(readiness_error);
        let data_state = if snapshot.applications.is_empty() {
            DataState::Empty
        } else {
            DataState::Ready
        };
        self.applications.set(snapshot.applications);
        self.pagination_incomplete.set(snapshot.incomplete);
        self.connection.set(ConnectionState::Reachable);
        self.data_state.set(data_state);
        self.refresh_error.set(None);
        self.refreshing.set(false);
        if let Some(id) = self.selected_id.get_untracked() {
            if self
                .applications
                .with_untracked(|rows| rows.iter().any(|row| row.application.id.as_str() == id))
            {
                self.load_detail(client.clone(), id);
            } else if !snapshot.incomplete {
                self.selected_id.set(None);
                self.detail.set(None);
                self.detail_loading.set(false);
            }
        }
    }

    /// Background loop that triggers a refresh after each `PollController` delay
    /// until the layout unmounts.
    fn spawn_poll_loop(self, client: Client, controller: StoredValue<PollController>) {
        let active = Alive::new();
        spawn_local(async move {
            while active.get() {
                let delay = controller.with_value(PollController::delay);
                let milliseconds = u32::try_from(delay.as_millis()).unwrap_or(u32::MAX);
                TimeoutFuture::new(milliseconds).await;
                if !active.get() {
                    return;
                }
                self.start_refresh(client.clone(), controller, false);
            }
        });
    }

    /// Fetches detail for the shown environment of application `id`: the route's
    /// environment, or on application pages its only environment. Ignores the
    /// response if a newer request started or the selection changed meanwhile.
    fn load_detail(self, client: Client, id: String) {
        let request = self.detail_request.get_untracked().wrapping_add(1);
        self.detail_request.set(request);
        self.detail_loading.set(true);
        self.detail_error.set(None);
        let selected = self.selected_environment.get_untracked();
        spawn_local(async move {
            let result = environment_detail(&client, &id, selected.as_deref()).await;
            if self.detail_request.try_get_untracked() != Some(request)
                || self.selected_id.get_untracked().as_deref() != Some(id.as_str())
            {
                return;
            }
            match result {
                Ok(mut detail) => {
                    if self.ports_changing.get_untracked() > 0
                        && let Some(detail) = &mut detail
                    {
                        detail.ports = None;
                    }
                    self.detail.set(detail);
                }
                Err(error) => self.detail_error.set(Some(error)),
            }
            self.detail_loading.set(false);
        });
    }

    /// The listed row of an environment, for its health and status.
    fn environment_row(self, environment: &str) -> Option<EnvironmentRow> {
        self.applications.with(|rows| {
            rows.iter()
                .flat_map(|row| &row.environments)
                .find(|row| row.environment.id.as_str() == environment)
                .cloned()
        })
    }

    /// The application and dashboard address of an environment in the current
    /// listing, or `None` when it is not listed (for example after deletion).
    fn environment_link(self, environment: &str) -> Option<(String, String)> {
        self.applications.with(|rows| {
            rows.iter().find_map(|row| {
                row.environments
                    .iter()
                    .find(|listed| listed.environment.id.as_str() == environment)
                    .map(|listed| {
                        (
                            format!("{}/{}", row.application.name, listed.environment.name),
                            environment_href(row.application.id.as_str(), environment),
                        )
                    })
            })
        })
    }

    /// Dashboard address of deployment `operation` of an environment in the
    /// current listing; `None` when it is not listed, or when `operation` is
    /// its deletion, which is no deployment.
    fn deployment_link(self, environment: &str, operation: &str) -> Option<String> {
        let deletion = self.applications.with(|rows| {
            rows.iter()
                .flat_map(|row| &row.application.environments)
                .filter_map(|listed| listed.latest_operation.as_ref())
                .any(|latest| latest.id == operation && latest.kind == OperationKind::Delete)
        });
        self.environment_link(environment)
            .filter(|_| !deletion)
            .map(|(_, href)| deployment_href(&href, operation))
    }

    /// A link to an environment in the current listing, or its ID when it is
    /// not listed.
    fn environment_label(self, environment: &str) -> AnyView {
        self.environment_link(environment).map_or_else(
            || view! { <code>{environment.to_owned()}</code> }.into_any(),
            |(label, href)| view! { <A href={href}>{label}</A> }.into_any(),
        )
    }

    /// The refresh error and stale-data notices, hidden during updates.
    fn refresh_notices(self) -> impl IntoView {
        view! {
            <div
                class="stack-sm mb-md"
                hidden={move || self.updating.get() || self.refresh_error.get().is_none()}
            >
                {move || {
                    (!self.updating.get())
                        .then(|| self.refresh_error.get())
                        .flatten()
                        .map(|message| {
                            let title = if self.connection.get() == ConnectionState::Unreachable {
                                "Daemon unreachable"
                            } else {
                                "Refresh failed"
                            };
                            Tone::Bad.notice(view! {
                                    <strong>{title}</strong>
                                    {message}
                                })
                        })
                }}
            </div>
            <div
                class="stack-sm mb-md"
                hidden={move || self.updating.get() || self.data_state.get() != DataState::Stale}
            >
                {Tone::Warn.notice(STALE)}
            </div>
        }
    }
}

/// The current version of `initial` in `list`, matched by `key`, or
/// `initial` once the list dropped it. `For` keys its rows once, so rows
/// whose records change in place read them through this.
fn live_row<T, K>(list: RwSignal<Vec<T>>, initial: T, key: fn(&T) -> &K) -> Signal<T>
where
    T: Clone + Send + Sync + 'static,
    K: PartialEq + ?Sized + 'static,
{
    Signal::derive(move || {
        list.with(|items| {
            items
                .iter()
                .find(|item| key(item) == key(&initial))
                .cloned()
                .unwrap_or_else(|| initial.clone())
        })
    })
}

/// Liveness flag for async work spawned by a component: the component's
/// reactive owner clears it on cleanup, so polling loops and late responses
/// stop before touching its disposed signals.
#[derive(Clone)]
struct Alive(Arc<AtomicBool>);

impl Alive {
    /// Creates a flag that the current reactive owner clears on cleanup.
    fn new() -> Self {
        let flag = Arc::new(AtomicBool::new(true));
        let cleanup = Arc::clone(&flag);
        on_cleanup(move || cleanup.store(false, Ordering::Relaxed));
        Self(flag)
    }

    /// Whether the owning component is still mounted.
    fn get(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Context provided by `DashboardLayout` to all nested dashboard routes.
#[derive(Clone)]
struct DashboardContext {
    /// The shared dashboard state.
    signals: DashboardSignals,
    /// The client the dashboard's requests go through.
    client: Client,
    /// Requests an immediate (manual) dashboard refresh.
    refresh: Callback<()>,
}

impl DashboardContext {
    /// Wraps `request`, a change to an environment's port grants. Until it
    /// settles, however it ends and even if the page that sent it is gone,
    /// the detail has no port report; then the dashboard refreshes, so the
    /// next report shown is loaded after the change.
    fn change_ports<F: Future>(&self, request: F) -> impl Future<Output = F::Output> + use<F> {
        let (signals, refresh) = (self.signals, self.refresh);
        async move {
            signals.ports_changing.update(|changing| *changing += 1);
            signals.detail.maybe_update(|detail| {
                detail
                    .as_mut()
                    .and_then(|detail| detail.ports.take())
                    .is_some()
            });
            let result = request.await;
            if signals
                .ports_changing
                .try_update(|changing| *changing -= 1)
                .is_some()
            {
                refresh.run(());
            }
            result
        }
    }
}

/// Mounts the CSR application into the document body.
pub(super) fn mount() {
    mount_to_body(|| view! { <auth::Gate /> });
}

/// Root router. Dashboard pages live under `/dashboard` (the daemon redirects
/// `/` there), behind `auth::ProtectedDashboardLayout`; unknown dashboard paths
/// render `NotFoundPage` inside the layout. Also installs log preferences,
/// the unsaved-changes history guard and the confirmation dialog.
#[component]
fn App() -> impl IntoView {
    logs::LogPreferences::provide();
    management::HistoryGuard::install();
    ui::Confirmation::provide();
    view! {
        <Router>
            <ui::ConfirmationDialog />
            <Routes fallback={|| view! { <NotFoundPage /> }}>
                <Route path={path!("/dashboard/auth")} view={auth::AuthPage} />
                <ParentRoute path={path!("/dashboard")} view={auth::ProtectedDashboardLayout}>
                    <Route path={path!("")} view={OverviewPage} />
                    <Route path={path!("applications")} view={ApplicationsPage} />
                    <Route path={path!("settings")} view={settings::SettingsPage} />
                    <Route path={path!("accounts")} view={auth::AccountsPage} />
                    <Route path={path!("accounts/:id")} view={auth::AccountPage} />
                    <Route path={path!("oauth/authorize")} view={auth::OAuthConsentPage} />
                    <Route path={path!("agents")} view={agents::AgentsPage} />
                    <Route path={path!("agents/new")} view={agents::NewAgentPage} />
                    <Route path={path!("agents/:id")} view={agents::AgentPage} />
                    <Route path={path!("builds")} view={builds::BuildsPage} />
                    <Route path={path!("events")} view={observability::HistoryPage} />
                    <Route path={path!("errors")} view={observability::ErrorsPage} />
                    <Route path={path!("errors/:id")} view={observability::DiagnosticPage} />
                    <Route path={path!("system")} view={observability::SystemPage} />
                    <Route path={path!("analytics")} view={observability::AnalyticsPage} />
                    <Route path={path!("notifications")} view={notifications::NotificationsPage} />
                    <Route path={path!("audit")} view={observability::AuditPage} />
                    <Route path={path!("applications/:id")} view={ApplicationDetailPage} />
                    <Route
                        path={path!("applications/:id/services/:service")}
                        view={ApplicationDetailPage}
                    />
                    <Route
                        path={path!("applications/:id/environments/:environment")}
                        view={ApplicationDetailPage}
                    />
                    <Route
                        path={path!("applications/:id/previews/:preview")}
                        view={ApplicationDetailPage}
                    />
                    <Route
                        path={path!(
                            "applications/:id/environments/:environment/deployments/:deployment"
                        )}
                        view={ApplicationDetailPage}
                    />
                    <Route
                        path={path!("applications/:id/previews/:preview/deployments/:deployment")}
                        view={ApplicationDetailPage}
                    />
                    <Route path={path!("*any")} view={NotFoundPage} />
                </ParentRoute>
            </Routes>
        </Router>
    }
}

/// Shared shell for authenticated dashboard pages. Provides `DashboardContext`,
/// starts an immediate refresh plus a background poll loop (paused while the tab
/// is hidden), and renders the sidebar, refresh error, stale notice and the routed page.
#[component]
fn DashboardLayout() -> impl IntoView {
    let signals = DashboardSignals::new();
    let client = Client::browser();
    let mut poll = PollController::new();
    poll.set_hidden(document_hidden());
    let controller = StoredValue::new(poll);

    let refresh = {
        let client = client.clone();
        Callback::new(move |()| signals.start_refresh(client.clone(), controller, true))
    };
    provide_context(DashboardContext {
        signals,
        client: client.clone(),
        refresh,
    });

    let visibility_listener = window_event_listener(ev::visibilitychange, move |_| {
        controller.update_value(|controller| controller.set_hidden(document_hidden()));
    });
    on_cleanup(move || visibility_listener.remove());

    let update_client = client.clone();
    Effect::new(move |was_active: Option<bool>| {
        let active = signals.updating.get();
        if active {
            let restarting = signals
                .update
                .with_untracked(|view| matches!(view, UpdateView::Restarting(_)));
            signals.connection.set(if restarting {
                ConnectionState::Restarting
            } else {
                ConnectionState::Updating
            });
        } else if was_active == Some(true) {
            signals.start_refresh(update_client.clone(), controller, true);
        }
        active
    });
    updates::follow_updates();

    signals.start_refresh(client.clone(), controller, true);
    signals.spawn_poll_loop(client, controller);

    view! {
        <a class="skip-link" href="#dashboard-main">
            "Skip to main content"
        </a>
        <Sidebar />
        <updates::UpdatesDialog />

        <main id="dashboard-main" class="dashboard-main" tabindex="-1">
            {signals.refresh_notices()}
            <dashboard_move::PendingMove />

            <Outlet />
        </main>
    }
}

/// Returns the context provided by `DashboardLayout`.
///
/// Panics when called outside a dashboard route.
#[expect(
    clippy::expect_used,
    reason = "Dashboard routes always render inside `DashboardLayout`, which provides the context."
)]
fn dashboard_context() -> DashboardContext {
    use_context().expect("dashboard routes are descendants of DashboardLayout")
}

/// Route wrapper for
/// `/applications/:id[/services/:service|/environments/:environment|/previews/:preview]`,
/// and an environment's or preview's `/deployments/:deployment`.
/// Loads the shown environment's or preview's detail into the shared signals when the route
/// changes, and keys `management::ApplicationPage` on the route so it remounts
/// on navigation.
#[component]
fn ApplicationDetailPage() -> impl IntoView {
    let context = dashboard_context();
    let signals = context.signals;
    let params = use_params_map();
    let client = context.client.clone();

    Effect::new(move |_| {
        let (id, environment) = params.with(|params| {
            (
                params.get("id"),
                params.get("environment").or_else(|| params.get("preview")),
            )
        });
        let Some(id) = id else {
            return;
        };
        if signals.selected_id.get_untracked().as_deref() == Some(id.as_str())
            && signals.detail.get_untracked().is_some()
            && environment == signals.selected_environment.get_untracked()
        {
            return;
        }
        signals.selected_id.set(Some(id.clone()));
        signals.selected_environment.set(environment);
        signals.detail.set(None);
        signals.load_detail(client.clone(), id);
    });

    view! {
        <For
            each={move || {
                params
                    .with(|params| {
                        params.get("id").map(|id| (id, management::Page::from_params(params)))
                    })
                    .into_iter()
                    .collect::<Vec<_>>()
            }}
            key={|route| route.clone()}
            children={move |(id, page)| {
                view! { <management::ApplicationPage id={id} page={page} /> }
            }}
        />
    }
}

/// Static "page not found" panel with a link back to the overview.
#[component]
fn NotFoundPage() -> impl IntoView {
    view! {
        <section class="card" aria-labelledby="not-found-title">
            <h2 id="not-found-title">"Page not found"</h2>
            <p class="hint">"This dashboard address does not exist."</p>
            <div class="form-actions">
                <A attr:class="btn" href="/dashboard/">
                    {Icon::ArrowLeft.view()}
                    "Back to overview"
                </A>
            </div>
        </section>
    }
}

/// Loads the application, then the environment or preview with the selected
/// ID or, with no selection, its only environment. Applications with several environments
/// (or none) have no environment detail of their own.
async fn environment_detail(
    client: &Client,
    id: &str,
    selected: Option<&str>,
) -> Result<Option<EnvironmentDetailView>, String> {
    let application = client.application(id).await.user_error()?;
    let environment = match selected {
        Some(selected) => application
            .deployable(selected)
            .ok_or_else(|| "This environment no longer exists.".to_owned())?,
        None => match application.sole_environment() {
            Ok(environment) => environment,
            Err(_) => return Ok(None),
        },
    };
    client
        .environment_detail(environment.id.as_str())
        .await
        .map(Some)
        .user_error()
}

impl DashboardSnapshot {
    /// Loads system status, readiness and every application page (bounded by
    /// `MAX_PAGES`), which carry each environment's status and latest
    /// deployment. System status, overview and listing failures abort. A readiness
    /// error is recorded in the snapshot.
    async fn fetch(client: &Client) -> Result<Self, LoadFailure> {
        let system = client.system_status().await?;
        let readiness = client.system_readiness().await.user_error();
        let mut pagination = PaginationState::new();
        let mut cursor = None;
        let mut applications = Vec::new();
        loop {
            let page = client
                .applications_with(&ListApplicationsOptions {
                    cursor: cursor.clone(),
                    limit: Some(PAGE_LIMIT),
                    name: None,
                })
                .await?;
            let next_cursor = page.next_cursor.clone();
            let rows = page.items.into_iter().map(ApplicationRow::from);
            applications.extend(rows);
            pagination.record_page(next_cursor);
            cursor = pagination.next_cursor().map(str::to_owned);
            if cursor.is_none() || pagination.pages_loaded() >= MAX_PAGES {
                break;
            }
        }
        let overview = if applications.is_empty() {
            None
        } else {
            Some(client.overview().await?)
        };
        Ok(Self {
            system,
            overview,
            readiness,
            applications,
            incomplete: pagination.incomplete(),
        })
    }
}

/// How the dashboard reads a failed request.
trait ClientErrorExt {
    /// User-facing message.
    fn user_message(&self) -> String;
    /// Whether the request failed before a response was received, so the
    /// daemon may or may not have applied it.
    fn transport(&self) -> bool;
    /// Whether a read can succeed on retry after a transport or server error.
    fn retry_read(&self) -> bool;
    /// Whether the daemon refused the request for want of a valid session.
    fn unauthorized(&self) -> bool;
    /// The persisted diagnostic occurrence attached to an API failure.
    fn diagnostic_id(&self) -> Option<String>;
}

impl ClientErrorExt for ClientError {
    fn user_message(&self) -> String {
        match self {
            Self::Configuration { source } => {
                format!("Could not initialize the API client: {source}")
            }
            Self::Endpoint { message } => format!("The dashboard endpoint is invalid: {message}"),
            Self::Transport { message, .. } => format!(
                "Could not reach piqueld: {}",
                message.lines().next().unwrap_or_default()
            ),
            Self::Api { error, .. } => {
                let problems = error
                    .details
                    .get("errors")
                    .and_then(|errors| errors.as_array())
                    .map(|errors| {
                        errors
                            .iter()
                            .filter_map(|problem| {
                                let message = problem.get("message")?.as_str()?;
                                Some(
                                    match problem
                                        .get("path")
                                        .and_then(|path| path.as_str())
                                        .filter(|path| !path.is_empty())
                                    {
                                        Some(path) => format!("{path}: {message}"),
                                        None => message.to_owned(),
                                    },
                                )
                            })
                            .collect::<Vec<_>>()
                    })
                    .filter(|problems| !problems.is_empty());
                match problems {
                    Some(problems) => format!("{}: {}", error.message, problems.join("; ")),
                    None => error.message.clone(),
                }
            }
            Self::Decode { .. } | Self::TextDecode { .. } => {
                "The daemon returned an invalid public API response.".into()
            }
        }
    }

    fn transport(&self) -> bool {
        matches!(self, Self::Transport { .. })
    }

    fn retry_read(&self) -> bool {
        self.transport() || matches!(self, Self::Api { status, .. } if status.is_server_error())
    }

    fn unauthorized(&self) -> bool {
        matches!(self, Self::Api { status, .. } if status.as_u16() == 401)
    }

    fn diagnostic_id(&self) -> Option<String> {
        match self {
            Self::Api { error, .. } => error
                .details
                .get("diagnostic_id")
                .and_then(|id| id.as_str())
                .map(str::to_owned),
            Self::Configuration { .. }
            | Self::Endpoint { .. }
            | Self::Transport { .. }
            | Self::Decode { .. }
            | Self::TextDecode { .. } => None,
        }
    }
}

/// Request results whose failures are shown as user-facing messages.
trait UserError<T> {
    /// Replaces a failure with its user-facing message.
    fn user_error(self) -> Result<T, String>;
}

impl<T> UserError<T> for Result<T, ClientError> {
    fn user_error(self) -> Result<T, String> {
        self.map_err(|error| error.user_message())
    }
}

/// The value `localStorage` holds under `key`, if any and readable.
fn stored(key: &str) -> Option<String> {
    browser_window()?
        .local_storage()
        .ok()
        .flatten()?
        .get_item(key)
        .ok()
        .flatten()
}

/// Keeps `value` in `localStorage` under `key`. While storage is full or
/// blocked, the value lasts only as long as the page.
fn store(key: &str, value: &str) {
    if let Some(storage) = browser_window().and_then(|window| window.local_storage().ok().flatten())
    {
        #[expect(
            clippy::let_underscore_must_use,
            reason = "storage may be full or blocked, and the value then lasts only as long as the page"
        )]
        let _ = storage.set_item(key, value);
    }
}

/// Removes the `localStorage` value under `key`, if any.
fn forget(key: &str) {
    if let Some(storage) = browser_window().and_then(|window| window.local_storage().ok().flatten())
    {
        storage.remove_item(key).best_effort();
    }
}

/// Returns whether the browser tab is currently hidden.
fn document_hidden() -> bool {
    browser_window()
        .and_then(|window| window.document())
        .is_some_and(|document| document.hidden())
}

/// Asks the user to confirm leaving the page, `message`, in a native dialog;
/// `false` when dismissed or unavailable. Only navigation guards use it,
/// since they must decide within the event; everything else asks with
/// [`ui::confirm`].
fn confirm_leave(message: &str) -> bool {
    browser_window().is_some_and(|window| window.confirm_with_message(message).unwrap_or(false))
}

#[wasm_bindgen::prelude::wasm_bindgen(inline_js = r#"
export async function piqueldProbeOrigin(url) {
    try {
        const response = await fetch(url, {
            mode: 'cors', cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout(3000),
        });
        const health = response.ok ? await response.json() : null;
        return health?.status === 'ok' ? String(health.setup_id ?? '') : null;
    } catch (_) {
        return null;
    }
}
"#)]
extern "C" {
    /// Resolves to the `setup_id`, or an empty string without one, when `url`
    /// answers a CORS `GET` itself with a 2xx status and piqueld's
    /// `{"status":"ok"}`, and to `null` otherwise.
    #[wasm_bindgen(catch, js_name = piqueldProbeOrigin)]
    fn probe_origin(url: &str) -> Result<js_sys::Promise, wasm_bindgen::JsValue>;
}

/// The `setup_id` `url` answered beside piqueld's `{"status":"ok"}` on a CORS
/// fetch within 3 seconds: a daemon's `/health` endpoint rather than a
/// proxy's page or a dying listener. Empty for a piqueld that is set up, and
/// `None` when no piqueld answered.
async fn probe(url: &str) -> Option<String> {
    let promise = probe_origin(url).ok()?;
    let answer = wasm_bindgen_futures::JsFuture::from(promise).await.ok()?;
    answer.as_string()
}

/// Reloads the current page.
fn reload() {
    if let Some(window) = browser_window() {
        window.location().reload().best_effort();
    }
}

/// Browser calls made on a best-effort basis.
trait BestEffort {
    /// Drops the call's result: a failure leaves the page as it is.
    fn best_effort(self);
}

impl BestEffort for Result<(), wasm_bindgen::JsValue> {
    #[expect(
        clippy::let_underscore_must_use,
        reason = "best effort: a failing browser call leaves the page as it is"
    )]
    fn best_effort(self) {
        let _ = self;
    }
}

/// Dashboard address of one of `application`'s environments.
fn environment_href(application: &str, environment: &str) -> String {
    format!("/dashboard/applications/{application}/environments/{environment}")
}

/// Dashboard address of one of `application`'s previews.
fn preview_href(application: &str, preview: &str) -> String {
    format!("/dashboard/applications/{application}/previews/{preview}")
}

/// Dashboard address of deployment `operation`, under `page`, the address
/// of its environment's or preview's page.
fn deployment_href(page: &str, operation: &str) -> String {
    format!("{page}/deployments/{operation}")
}

/// Address of the events of operation `id`.
fn operation_events(id: &str) -> String {
    format!("/dashboard/events?operation={id}")
}

/// Link to `release` on `application`'s Releases tab.
fn release_link(application: &str, release: &str) -> AnyView {
    let href = format!("/dashboard/applications/{application}?release={release}");
    let release = release.to_owned();
    view! {
        <A href={href}>
            <code>{release}</code>
        </A>
    }
    .into_any()
}
