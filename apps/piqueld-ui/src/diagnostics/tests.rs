use super::*;

/// Attempt 3 of an operation in `state`, stopped in `phase` at `resource`.
fn operation(state: OperationState, phase: Option<Phase>, resource: Option<&str>) -> Operation {
    Operation {
        id: "operation-1".into(),
        environment_id: "env-0123456789abcdef0123456789abcdef"
            .parse()
            .expect("the environment id parses"),
        kind: piqueld_client::OperationKind::Refresh,
        generation: 1,
        attempt: 3,
        consecutive_failures: 1,
        state,
        phase,
        resource: resource.map(str::to_owned),
        error_code: Some("service_update_failed".into()),
        error_message: Some("service web failed to roll out".into()),
        created_at_ms: 0,
        updated_at_ms: 0,
        started_at_ms: None,
        finished_at_ms: None,
    }
}

#[test]
fn a_failure_says_where_its_attempt_stopped() {
    let title = |phase, resource| {
        Failure::of(&operation(OperationState::Failed, phase, resource))
            .expect("the operation failed")
            .title()
    };
    assert_eq!(
        title(Some(Phase::WaitForService), Some("web")),
        "Attempt 3 failed at Wait for service web"
    );
    assert_eq!(
        title(Some(Phase::Planning), Some("piqueld-env-1-servi-2")),
        "Attempt 3 failed while planning"
    );
    assert_eq!(title(None, None), "Attempt 3 failed");
}

#[test]
fn only_a_failed_operation_has_a_failure() {
    let succeeded = operation(OperationState::Succeeded, Some(Phase::Planning), None);
    assert_eq!(Failure::of(&succeeded), None);
}
