use super::*;
use serde_json::json;

/// Editing an account without replacing its credentials sends none, so the
/// daemon keeps them, and keeps its other settings, OVH region included.
#[test]
fn an_edited_account_keeps_its_credentials_unless_replaced() {
    let account: DnsProviderAccount = serde_json::from_value(json!({
        "name": "main", "kind": "ovh", "endpoint": "ovh-ca", "manage_records": true,
        "created_at_ms": 0, "updated_at_ms": 0,
    }))
    .expect("account");
    let mut draft = DnsProviderDraft::new(Some(&account));
    assert_eq!(
        draft.request(),
        Ok((
            DnsProviderName::parse("main").expect("the name parses"),
            DnsProviderRequest {
                credentials: None,
                manage_records: Some(true),
            }
        ))
    );
    draft.replace_credentials = true;
    draft.consumer_key = "consumer".into();
    assert_eq!(
        draft.request().map(|(_, request)| request.credentials),
        Ok(Some(DnsCredentials::Ovh {
            endpoint: OvhEndpoint::OvhCa,
            application_key: String::new(),
            application_secret: String::new(),
            consumer_key: "consumer".into(),
        }))
    );
}
