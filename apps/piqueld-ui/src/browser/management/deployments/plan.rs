//! What deploying or promoting would change, as planned before confirming.
use super::variable_values;
use crate::browser::management::editor;
use crate::browser::management::releases::ReleaseCard;
use crate::browser::management::timeline::PlannedSteps;
use crate::browser::ui::{Icon, Modal, Tone, guide, help};
use crate::changes::ChangeDisplay;
use leptos::prelude::*;
use piqueld_client::access::AppPermission;
use piqueld_client::{ManifestChange, PlanView, RuntimeCoverage, SecretProblem};

/// A promotion plan: the release and where it comes from, the volumes it
/// adds, every secret the environment lacks for it, and what deploying it
/// changes.
#[component]
pub(super) fn PromotionPlan(
    /// The promotion plan to show.
    plan: PlanView,
) -> impl IntoView {
    let context = editor();
    let release = plan.release.clone().map(|release| {
        let volumes = if release.new_volumes.is_empty() {
            "None".to_owned()
        } else {
            release.new_volumes.join(", ")
        };
        let secrets = (!release.secrets.is_empty()).then(|| {
            view! {
                <div class="stack-sm">
                    {release
                        .secrets
                        .iter()
                        .map(|problem| {
                            Tone::Bad.notice(match problem {
                                    SecretProblem::Missing { secret } => {
                                        format!(
                                            "Secret {secret} is missing from the application's store.",
                                        )
                                    }
                                    SecretProblem::AccessDenied { secret } => {
                                        format!("Secret {secret} does not allow this environment.")
                                    }
                                    SecretProblem::Unavailable { secret } => {
                                        format!(
                                            "Secret {secret} lost its value in key recovery; store a new version.",
                                        )
                                    }
                                    SecretProblem::Deleting { secret } => {
                                        format!(
                                            "Secret {secret} is being deleted; finish or abandon the deletion.",
                                        )
                                    }
                                })
                        })
                        .collect_view()}
                    <p class="hint">
                        "Resolve each secret problem on the environment's Settings tab before promoting."
                    </p>
                </div>
            }
        });
        view! {
            <section class="stack-sm">
                <div class="section-header">
                    <h3>"Release"</h3>
                </div>
                <dl class="kv">
                    <dt>"Origin"</dt>
                    <dd>{context.describe_origin(&release.origin)}</dd>
                    <dt>"New volumes"</dt>
                    <dd>{volumes}</dd>
                </dl>
                {secrets}
                {view! { <ReleaseCard release={Signal::stored(release.release)} planned=true /> }.into_any()}
            </section>
        }
    });
    view! {
        {release}
        <PlanDetails plan={plan} />
    }
}

/// Panel showing a deployment plan: configuration changes, planned runtime
/// actions and plan diagnostics.
#[component]
pub(super) fn DeploymentPreview(
    /// The plan to show; the panel closes while it is `None`.
    preview: RwSignal<Option<PlanView>>,
    /// Deploys the reviewed generation to the selected environment.
    deploy: Callback<()>,
) -> impl IntoView {
    let context = editor();
    let opened = RwSignal::new(false);
    let branch = Memo::new(move |_| {
        context
            .selected_environment()
            .and_then(|environment| environment.source.branch().map(ToString::to_string))
    });
    Effect::new(move |_| opened.set(preview.with(Option::is_some)));
    view! {
        <Modal
            title="Deployment preview"
            opened={opened}
            wide=true
            on_close={Callback::new(move |()| preview.set(None))}
        >
            {move || {
                preview
                    .get()
                    .map(|plan| {
                        view! {
                            <div class="plan-target">
                                <strong>{format!("{} / {}", context.name(), context.selected_name())}</strong>
                                <span>{format!("Revision #{}", plan.generation)}</span>
                            </div>
                            {match branch.get() {
                                Some(source) => Some(Tone::Warn.notice(format!(
                                    "This preview uses the last known configuration for {source}. Deploy fetches the repository again and may pick up newer changes. Close this preview and use Deploy revision to choose a specific commit."
                                ))),
                                None if plan.identical => Some(Tone::Info.notice(
                                    "Saved configuration matches the latest deployment snapshot. Deploying refreshes image resolution only.",
                                )),
                                None => None,
                            }}
                            <PlanDetails plan={plan} />
                        }
                    })
            }}
            <div class="form-actions plan-actions">
                {guide("dashboard", "Deployment guide")}
                <button type="button" class="btn" on:click={move |_| preview.set(None)}>"Close"</button>
                <button type="button" class="btn btn-primary"
                    hidden={move || branch.with(Option::is_some) || !context.can(AppPermission::Deploy)}
                    disabled={move || context.environment_action_blocked() || preview.with(Option::is_none)}
                    on:click={move |_| {
                        preview.set(None);
                        deploy.run(());
                    }}
                >
                    {Icon::Rocket.view()}
                    {move || format!("Deploy to {}", context.selected_name())}
                </button>
            </div>
        </Modal>
    }
}

/// A service field in a plan, including the daemon's placeholders for
/// settings with no visible value.
struct ServiceField<'a> {
    /// Service name as declared in the manifest.
    name: &'a str,
    /// The setting, or a path within it.
    key: &'a str,
    /// A short description for an empty or redacted addition.
    placeholder: Option<&'static str>,
}

impl<'a> ServiceField<'a> {
    /// Parses a service path without splitting dots in a mounted file's path.
    fn parse(change: &'a ManifestChange) -> Option<Self> {
        let (name, key) = change.field.strip_prefix("services.")?.split_once('.')?;
        let placeholder = match (change.before.as_deref(), change.after.as_deref()) {
            (None, Some("<redacted>")) => Some("Value hidden"),
            (None, Some("null")) => Some("Unset"),
            (None, Some("[]" | "{}")) => Some("None"),
            _ => None,
        };
        Some(Self {
            name,
            key,
            placeholder,
        })
    }
}

/// A manifest field with its changed values, including additions and removals.
pub(in crate::browser::management) fn change_row(change: ManifestChange) -> impl IntoView {
    let (tone, action) = match (&change.before, &change.after) {
        (None, _) => (Tone::Ok, "Added"),
        (_, None) => (Tone::Bad, "Removed"),
        _ => (Tone::Info, "Changed"),
    };
    let field = ServiceField::parse(&change);
    let values = if let Some(value) = field.as_ref().and_then(|field| field.placeholder) {
        view! { <span class="hint">{value}</span> }.into_any()
    } else {
        ChangeDisplay::of(&change).into_iter().map(|row| view! {
            <div class="diff-value">
                {(!row.label.is_empty()).then(|| view! { <span class="diff-key">{row.label}</span> })}
                {row.before.map(|value| view! { <del>{value}</del> })}
                {row.after.map(|value| view! { <ins>{value}</ins> })}
            </div>
        }).collect_view().into_any()
    };
    let label = if let Some(field) = field {
        let (name, key) = (field.name.to_owned(), field.key.to_owned());
        view! { <span title={change.field}><strong>{name}</strong>" · "{key}</span> }.into_any()
    } else {
        view! { <code>{change.field}</code> }.into_any()
    };
    view! {
        <div class="diff-row">
            <div class="diff-field">{tone.badge(action)}{label}</div>
            <div class="stack-sm">{values}</div>
        </div>
    }
}

/// Groups newly added service settings with hidden values, unset values or empty collections.
fn configuration(changes: Vec<ManifestChange>) -> AnyView {
    if changes.is_empty() {
        return view! { <p class="hint">"No configuration changes since the last deployment."</p> }
            .into_any();
    }
    let count = changes.len();
    let (additional, visible): (Vec<_>, Vec<_>) = changes.into_iter().partition(|change| {
        ServiceField::parse(change).is_some_and(|field| field.placeholder.is_some())
    });
    view! {
        <section>
            <div class="section-header">
                <h3>"Configuration changes" <span class="tag">{count}</span></h3>
            </div>
            <div class="plan-diff">
                {visible.into_iter().map(change_row).collect_view()}
                {(!additional.is_empty()).then(|| view! {
                    <details>
                        <summary>{format!("Hidden or empty service settings ({})", additional.len())}</summary>
                        {additional.into_iter().map(change_row).collect_view()}
                    </details>
                })}
            </div>
        </section>
    }.into_any()
}

/// What deploying a plan changes: configuration changes, variable values,
/// planned runtime actions, rollouts, and plan diagnostics.
#[component]
fn PlanDetails(
    /// The plan to show.
    plan: PlanView,
) -> impl IntoView {
    let steps = plan.plan.steps();
    view! {
        {(!plan.plan.diagnostics.is_empty())
            .then(|| {
                view! {
                    <div class="stack-sm">
                        {plan
                            .plan
                            .diagnostics
                            .into_iter()
                            .map(|d| Tone::Warn.notice(format!("{}: {}", d.resource, d.message)))
                            .collect_view()}
                    </div>
                }
            })}
        {configuration(plan.changes)}
        <section>
            <div class="section-header">
                <h3>"Planned actions" <span class="tag">{steps.len()}</span>
                    {help("planned actions", "Image tags and runtime state may change before the deployment runs.")}
                </h3>
            </div>
            {plan.runtime_coverage.note().map(|note| view! { <p class="hint">{note}</p> })}
            {
                if steps.is_empty() {
                    (plan.runtime_coverage == RuntimeCoverage::Complete)
                        .then(|| view! { <p class="hint">"No runtime actions are required."</p> })
                        .into_any()
                } else {
                    view! { <PlannedSteps steps={steps} /> }.into_any()
                }
            }
        </section>
        <section>
            <div class="section-header">
                <h3>"Rollout" {help("rollout", "Start-first starts the replacement before stopping the old task. Stop-first can interrupt traffic. The monitor window is how long Docker checks each new task for failure.")}</h3>
            </div>
            <ul class="stack-sm">
                {plan
                    .rollouts
                    .into_iter()
                    .map(|rollout| {
                        view! {
                            <li class="btn-group">
                                <code>{rollout.service}</code>
                                {Tone::Neutral.badge(rollout.order.as_str())}
                                <span class="hint">
                                    {format!(
                                        "{} · monitor {}s",
                                        rollout.order_source.as_str(),
                                        rollout.monitor_seconds,
                                    )}
                                </span>
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        </section>
        {(!plan.variables.is_empty()).then(|| view! {
            <details class="plan-variables">
                <summary>{format!("Variable values ({})", plan.variables.len())}</summary>
                {variable_values(&plan.variables)}
            </details>
        })}
    }
}
