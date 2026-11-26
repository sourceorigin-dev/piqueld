use super::*;
use piqueld_client::timeline::PlanCoverage;

/// An event of `kind` with `message`, in `phase`, about `resource`.
fn event(
    kind: EventKind,
    message: Option<&str>,
    phase: Option<Phase>,
    resource: Option<&str>,
) -> Event {
    Event {
        kind: kind.as_str().to_owned(),
        message: message.map(str::to_owned),
        phase,
        resource: resource.map(str::to_owned),
        ..Event::default()
    }
}

#[test]
fn a_change_of_state_says_what_changed_and_to_what() {
    let status = event(EventKind::StatusChanged, Some("not_deployed"), None, None);
    assert_eq!(status.headline(), "Environment is not deployed");
    let health = event(EventKind::HealthChanged, Some("degraded"), None, None);
    assert_eq!(health.headline(), "Runtime health is degraded");
}

#[test]
fn an_action_names_its_step_unless_it_has_a_message() {
    let phase = Some(Phase::WaitForService);
    let started = event(EventKind::ActionStarted, None, phase, Some("web"));
    assert_eq!(started.headline(), "Wait for service web");
    let failed = event(
        EventKind::ActionFailed,
        Some("service web failed to roll out"),
        phase,
        Some("web"),
    );
    assert_eq!(failed.headline(), "service web failed to roll out");
}

#[test]
fn a_plan_says_how_many_steps_it_lists_or_what_blocks_it() {
    let planning = Some(Phase::Planning);
    let plan = |steps: usize| Event {
        detail: Some(EventDetail::Planned {
            steps: vec![
                StepKey {
                    phase: Phase::EnsureService,
                    resource: Some("web".into()),
                };
                steps
            ],
            coverage: PlanCoverage::Runtime,
        }),
        ..event(EventKind::PlanRecorded, None, planning, None)
    };
    assert_eq!(plan(2).headline(), "Planned 2 steps");
    assert_eq!(plan(0).headline(), "Planned no further steps");
    let blocked = event(EventKind::PlanRecorded, None, planning, Some("service-1"));
    assert_eq!(blocked.headline(), "Plan blocked by service-1");
}

#[test]
fn other_events_read_as_their_message_resource_or_kind() {
    let created = event(
        EventKind::EnvironmentCreated,
        Some("created environment production"),
        None,
        None,
    );
    assert_eq!(created.headline(), "created environment production");
    let started = event(EventKind::DaemonStarted, None, None, Some("0.1.0"));
    assert_eq!(started.headline(), "0.1.0");
    let operation = event(
        EventKind::OperationStarted,
        Some("operation started"),
        None,
        None,
    );
    assert_eq!(operation.headline(), "operation started");
}

#[test]
fn planning_and_preparing_name_no_resource() {
    assert_eq!(
        Phase::WaitForService.step(Some("web")),
        "Wait for service web"
    );
    assert_eq!(Phase::Planning.step(Some("service-1")), "Plan");
    assert_eq!(Phase::Preparing.step(None), "Prepare");
}
