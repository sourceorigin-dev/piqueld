//! Service directory and individual service configuration pages.
use super::super::confirm;
use super::super::ui::{Icon, TabSet, Tone, empty};
use super::{
    Draft, EditorFeedback, back_link, editor, logs::ApplicationLogs, navigation::remember_tab,
    settings::ServiceGroup,
};
use crate::application::{ApplicationViewExt, Tab, named_tab};
use crate::editor::{Section, SectionTab, ServiceForm};
use crate::state::ApplicationHealth;
use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::components::A;
use leptos_router::hooks::use_navigate;
use piqueld_client::{
    Source,
    access::AppPermission,
    edit::{ApplicationEdit, ServiceEdit},
};

/// Every `SectionTab`, in order, then the service's logs.
const SERVICE_TABS: [Tab; SectionTab::ALL.len() + 1] = {
    let mut tabs = [Tab::Logs; SectionTab::ALL.len() + 1];
    let mut index = 0;
    while index < SectionTab::ALL.len() {
        tabs[index] = Tab::Section(SectionTab::ALL[index]);
        index += 1;
    }
    tabs
};

/// Saved services of the application, each linking to its service editor page.
#[component]
pub(super) fn ServiceList() -> impl IntoView {
    let context = editor();
    let signals = context.signals();
    let observed = move |name: &str| {
        signals.detail.with(|detail| {
            detail.as_ref().and_then(|detail| {
                detail
                    .observed
                    .services
                    .iter()
                    .find(|service| service.name == name)
                    .map(|service| {
                        (
                            ApplicationHealth::from_convergence(&service.convergence),
                            service.healthy_replicas,
                            service.desired_replicas,
                        )
                    })
            })
        })
    };
    view! {
        <div class="list" aria-label="Services">
            {move || {
                let manifest = context.manifest();
                if manifest.spec.services.is_empty() {
                    return empty(
                        "No services yet. Add one to describe what this application runs.",
                    );
                }
                let id = context.id();
                manifest
                    .spec
                    .services
                    .into_iter()
                    .map(|service| {
                        let source = match &service.source {
                            Source::Image { image } => image.to_string(),
                            Source::Git { repository, .. } => format!("Git · {repository}"),
                        };
                        let runtime = observed(&service.name);
                        let replicas = context.saved.with(|saved| saved.replica_summary(&service));
                        view! {
                            <A
                                attr:class="list-row"
                                href={format!(
                                    "/dashboard/applications/{id}/services/{}",
                                    service.name,
                                )}
                            >
                                <span class="app-icon" aria-hidden="true">
                                    {Icon::Package.view()}
                                </span>
                                <span class="title">
                                    {service.name.clone()}
                                    <small title={source.clone()}>{source.clone()}</small>
                                </span>
                                <span class="meta">
                                    {runtime
                                        .map_or_else(
                                            || replicas,
                                            |(_, healthy, desired)| {
                                                format!("{healthy} / {desired} healthy")
                                            },
                                        )}
                                </span>
                                {runtime.map(|(health, ..)| health.badge())}
                                <span class="chevron" aria-hidden="true">
                                    {Icon::ChevronRight.view()}
                                </span>
                            </A>
                        }
                    })
                    .collect_view()
                    .into_any()
            }}
        </div>
    }
}

/// Dirty group of the service page's rename form.
const NAME_FORM: &str = "service-name";

/// Service page: the service's renamable title, one tab per `SectionTab`
/// stacking its `Section` settings groups, a scoped log tab, and a remove
/// button that saves the service's removal and returns to the service list.
/// Editing is disabled without `apps:write`, which also hides the rename and
/// remove buttons.
#[component]
pub(super) fn ServiceEditor(
    /// Name of the service.
    name: String,
) -> impl IntoView {
    let context = editor();
    let app_href = move || format!("/dashboard/applications/{}?tab=services", context.id());
    let Some(shown) = context
        .manifest()
        .spec
        .services
        .iter()
        .find(|service| service.name == name)
        .map(ServiceForm::from)
    else {
        return view! {
            <div class="stack-sm">
                {Tone::Bad.notice(
                    format!("Service {name} is not part of the saved configuration."),
                )} {back_link(app_href, "Back to services")}
            </div>
        }
        .into_any();
    };
    let navigate = use_navigate();
    let remove_name = name.clone();
    let remove = move |_| {
        let navigate = navigate.clone();
        let href = app_href();
        let name = remove_name.clone();
        confirm(
            "Remove service",
            "Remove this service and its routes from saved configuration? Its running containers remain until Deploy.",
            move || {
                context.save(ApplicationEdit::RemoveService(name), move |_| {
                    navigate(&href, NavigateOptions::default());
                });
            },
        );
    };
    let requested = leptos_router::hooks::use_query_map().with_untracked(|query| query.get("tab"));
    let selected = RwSignal::new(named_tab(&SERVICE_TABS, requested.as_deref()));
    let tabs = TabSet::new("Service sections", selected);
    remember_tab(selected);
    let log_service = name.clone();
    let groups = SectionTab::ALL
        .into_iter()
        .map(|tab| {
            let sections = Section::ALL
                .into_iter()
                .filter(|section| section.tab() == tab)
                .map(|section| {
                    view! { <ServiceGroup name={name.clone()} section={section} shown={shown.clone()} /> }
                })
                .collect_view();
            tabs.panel(
                Tab::Section(tab),
                view! { <div class="stack">{sections}</div> },
            )
        })
        .collect_view();
    view! {
        <nav class="breadcrumb" aria-label="Breadcrumb">
            <A href="/dashboard/applications">"Applications"</A>
            {Icon::ChevronRight.view()}
            <A href={app_href}>{move || context.name()}</A>
            {Icon::ChevronRight.view()}
            <span>{log_service.clone()}</span>
        </nav>
        <header class="detail-head">
            <div class="detail-title">
                <ServiceTitle name={name} />
            </div>
            <div class="page-actions">
                {super::super::ui::guide("applications/services", "Service guide")}
                <button
                    type="button"
                    class="btn btn-danger"
                    hidden={move || !context.can(AppPermission::Write)}
                    disabled={move || context.action_blocked()}
                    on:click={remove}
                >
                    "Remove service"
                </button>
            </div>
        </header>
        <EditorFeedback />
        {tabs.bar(&SERVICE_TABS, Some(Callback::new(move |tab| context.tab_hidden(tab))))}
        <div class="stack">
            {move || { if selected.get() == Tab::Logs { None } else { context.read_only_notice() } }}
            {tabs
                .panel(
                    Tab::Logs,
                    view! {
                        <Show when={move || selected.get() == Tab::Logs}>
                            <ServiceLogs name={log_service.clone()} />
                        </Show>
                    },
                )} {groups}
        </div>
    }
    .into_any()
}

/// Service title with an inline rename form behind the pencil button. Saving
/// the new name also repoints the routes, jobs, exports, and dependencies naming
/// the service, then replaces the page with the renamed service's. Unsaved
/// edits to other forms block renaming, as the page remounts.
#[component]
fn ServiceTitle(
    /// Name of the service.
    name: String,
) -> impl IntoView {
    let context = editor();
    let navigate = use_navigate();
    let editing = RwSignal::new(false);
    let draft = Draft::new(NAME_FORM.into(), name);
    let save = move || {
        let renamed = draft.value.get_untracked();
        let href = format!(
            "/dashboard/applications/{}/services/{renamed}",
            context.id()
        );
        let navigate = navigate.clone();
        context.save(
            ApplicationEdit::Service {
                name: draft.baseline.get_untracked(),
                edit: ServiceEdit::Name(renamed),
            },
            move |_| {
                let replace = NavigateOptions {
                    replace: true,
                    ..NavigateOptions::default()
                };
                navigate(&href, replace);
            },
        );
    };
    draft.rename_title(
        "Rename service",
        "Service name",
        editing,
        move || context.change_blocked(Some(NAME_FORM)),
        save,
    )
}

/// Logs of one service in the application's only environment. With several
/// environments, links to each environment's logs instead. Remounts when the
/// target environment changes, so polling never keeps a stale target.
#[component]
fn ServiceLogs(
    /// Name of the service.
    name: String,
) -> impl IntoView {
    let context = editor();
    move || {
        if context.environment.get().is_some() {
            return view! { <ApplicationLogs fixed_service={name.clone()} /> }.into_any();
        }
        view! {
            <div class="stack-sm">
                {Tone::Info.notice(
                    "Logs are read per environment. Choose one to read this service's logs.",
                )}
                <div class="btn-group">
                    {move || {
                        context
                            .saved
                            .get()
                            .environments
                            .into_iter()
                            .map(|environment| {
                                view! {
                                    <A
                                        attr:class="btn"
                                        href={format!(
                                            "{}?tab=logs",
                                            context.environment_href(environment.id.as_str()),
                                        )}
                                    >
                                        {environment.name.to_string()}
                                    </A>
                                }
                            })
                            .collect_view()
                    }}
                </div>
            </div>
        }
        .into_any()
    }
}
