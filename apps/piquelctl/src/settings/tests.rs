use super::parse_value;
use serde_json::json;

#[test]
fn values_are_numbers_none_switches_or_strings() {
    const KEY: &str = "retention.event_days";
    assert_eq!(parse_value(KEY, "30"), json!(30));
    assert_eq!(parse_value(KEY, "none"), json!(null));
    assert_eq!(parse_value(KEY, "false"), json!(false));
    assert_eq!(parse_value(KEY, "local"), json!("local"));
    assert_eq!(parse_value(KEY, "-1"), json!("-1"));
    assert_eq!(parse_value("ingress.apps_hostname", "30"), json!("30"));
}
