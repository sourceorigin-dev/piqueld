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

/// The items of `tasks`.
fn items(tasks: &[SetupTask]) -> Vec<SetupItem> {
    tasks.iter().map(|task| task.item).collect()
}

/// Missing setup, features on their way and failing ones are listed apart,
/// and only working ones are done. Features turned off, and checks that are
/// no item, such as backups, are left out.
#[test]
fn only_working_features_are_done() {
    let report = checks(&[
        ("ingress", "ready"),
        ("dns", "disabled"),
        ("github_app", "pending"),
        ("webhook_hostname", "unconfigured"),
        ("builder", "degraded"),
        ("telemetry", "blocked"),
        ("backups", "unconfigured"),
    ]);
    let list = SetupChecklist::new(&report, &[]);
    assert_eq!(items(&list.to_set_up), [SetupItem::WebhookHostname]);
    assert_eq!(items(&list.in_progress), [SetupItem::GithubApp]);
    assert_eq!(
        items(&list.to_repair),
        [SetupItem::Builder, SetupItem::Telemetry]
    );
    assert_eq!(list.progress(), "1 of 5 done, 1 in progress");
}

/// As a feature is set up, works and fails, a hidden item stays off the
/// checklist until it fails, while a shown one keeps the checklist open
/// until it works.
#[test]
fn hidden_items_come_back_only_when_they_fail() {
    for (state, shown, while_hidden, done) in [
        ("unconfigured", true, false, 0),
        ("pending", true, false, 0),
        ("ready", false, false, 1),
        ("degraded", true, true, 0),
        ("blocked", true, true, 0),
    ] {
        let report = checks(&[("telemetry", state)]);
        let list = SetupChecklist::new(&report, &[]);
        assert_eq!((!list.is_empty(), list.done), (shown, done), "{state}");
        let hidden = SetupChecklist::new(&report, &[SetupItem::Telemetry]);
        assert_eq!(!hidden.is_empty(), while_hidden, "{state} while hidden");
        assert!(!hidden.hideable(), "{state} while hidden");
    }
}
