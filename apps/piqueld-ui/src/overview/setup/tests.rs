use super::*;
use serde_json::json;

/// Checks with `states`, one per check ID, as the daemon reports them.
fn checks(states: &[(&str, &str)]) -> SystemChecks {
    let features = states
        .iter()
        .map(|(id, state)| json!({"id": id, "status": "skip", "state": state, "message": "", "next_step": null}))
        .collect::<Vec<_>>();
    serde_json::from_value(json!({"checks": [], "features": features})).expect("the checks parse")
}

/// Missing setup and failing connections are listed apart; goals working
/// or on their way, turned off, or not goals at all, such as backups, are
/// left out, and a dismissed goal only while it is not set up.
#[test]
fn only_dismissed_setup_hides_and_failures_stay() {
    let report = checks(&[
        ("ingress", "ready"),
        ("dns", "disabled"),
        ("github_app", "unconfigured"),
        ("webhook_hostname", "unconfigured"),
        ("certificates", "pending"),
        ("builder", "degraded"),
        ("telemetry", "unconfigured"),
        ("backups", "unconfigured"),
    ]);
    let dismissed = SetupGoal::parse_list("telemetry,builder,unknown");
    let list = SetupChecklist::new(&report, &dismissed);
    let goals = |items: &[SetupItem]| items.iter().map(|item| item.goal).collect::<Vec<_>>();
    assert_eq!(
        goals(&list.to_set_up),
        [SetupGoal::GithubApp, SetupGoal::WebhookHostname]
    );
    assert_eq!(goals(&list.to_repair), [SetupGoal::Builder]);
    assert_eq!((list.done, list.total()), (2, 5));
    assert_eq!(SetupGoal::list(&dismissed), "builder,telemetry");
}

/// Once every goal is set up or dismissed, nothing is left to show.
#[test]
fn the_checklist_empties_once_nothing_remains() {
    let report = checks(&[("github_app", "ready"), ("telemetry", "unconfigured")]);
    let list = SetupChecklist::new(&report, &BTreeSet::from([SetupGoal::Telemetry]));
    assert!(list.is_empty());
}
