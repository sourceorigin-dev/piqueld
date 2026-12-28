//! Durable audit: which requests record their changes in the changes' own
//! transaction, and that each converted family does so once.
use super::*;

/// Write routes that change no persistent state, such as a plan, a test
/// send or an in-memory sign-in step, so they are recorded in the
/// background.
const BACKGROUND: [(&str, &str); 28] = [
    ("POST", "/api/v1/applications/plan"),
    ("POST", "/api/v1/mcp"),
    ("POST", "/api/v1/environments/{id}/promote/plan"),
    ("POST", "/api/v1/auth/device/start"),
    ("POST", "/api/v1/auth/device/approve"),
    ("POST", "/api/v1/auth/oauth/client"),
    ("POST", "/api/v1/auth/device/confirm"),
    ("POST", "/api/v1/auth/device/inspect"),
    ("POST", "/api/v1/auth/login/start"),
    ("POST", "/api/v1/auth/register/start"),
    ("POST", "/api/v1/auth/reauthenticate/start"),
    ("POST", "/api/v1/setup/session"),
    ("POST", "/api/v1/setup/plan"),
    ("POST", "/api/v1/setup/dns/refresh"),
    ("POST", "/api/v1/notifications/destinations/{name}/test"),
    ("POST", "/api/v1/github/app/form"),
    ("POST", "/api/v1/system/builder/check"),
    ("POST", "/api/v1/system/addresses/webhook/check"),
    ("POST", "/api/v1/system/public-dns/addresses/check"),
    ("POST", "/api/v1/system/addresses/dashboard/check"),
    ("POST", "/api/v1/system/ssh-hosts/{host}/scan"),
    ("POST", "/api/v1/system/ssh-repositories/{repository}/check"),
    ("POST", "/api/v1/system/telemetry/export/test"),
    ("POST", "/api/v1/system/dns/refresh"),
    ("POST", "/api/v1/system/updates/check"),
    ("POST", "/api/v1/system/updates/apply"),
    ("POST", "/api/v1/system/updates/rollback"),
    ("POST", "/api/v1/system/updates/restore"),
];

/// Write routes outside the typed application edits whose changes append
/// their record in the transaction committing them: acceptance, secrets,
/// notifications, daemon settings, DNS providers, the tailnet node, the
/// GitHub App, volumes, backup repositories, accounts and sign-ins.
const COMMITTED: [(&str, &str); 87] = [
    ("POST", "/api/v1/applications"),
    ("POST", "/api/v1/applications/apply"),
    ("DELETE", "/api/v1/applications/{id}"),
    ("POST", "/api/v1/applications/{id}/environments"),
    ("POST", "/api/v1/applications/{id}/previews"),
    ("POST", "/api/v1/applications/{id}/previews/local"),
    ("POST", "/api/v1/applications/{id}/previews/prune"),
    ("PUT", "/api/v1/applications/{id}/secrets/{name}"),
    ("DELETE", "/api/v1/applications/{id}/secrets/{name}"),
    ("PUT", "/api/v1/applications/{id}/secrets/{name}/access"),
    ("DELETE", "/api/v1/environments/{id}"),
    ("PUT", "/api/v1/environments/{id}/branch"),
    ("POST", "/api/v1/environments/{id}/deploy"),
    ("POST", "/api/v1/environments/{id}/promote"),
    ("POST", "/api/v1/environments/{id}/reconcile"),
    ("POST", "/api/v1/environments/{id}/rename"),
    ("POST", "/api/v1/environments/{id}/restore"),
    ("DELETE", "/api/v1/environments/{id}/secrets/{name}"),
    (
        "POST",
        "/api/v1/environments/{id}/secrets/{name}/regenerate",
    ),
    ("PUT", "/api/v1/environments/{id}/source"),
    ("POST", "/api/v1/environments/{id}/start"),
    ("POST", "/api/v1/environments/{id}/stop"),
    ("PUT", "/api/v1/environments/{id}/sync"),
    ("PUT", "/api/v1/environments/{id}/telemetry"),
    ("PUT", "/api/v1/environments/{id}/volumes/{name}"),
    ("DELETE", "/api/v1/previews/{id}"),
    ("POST", "/api/v1/previews/{id}/deploy"),
    ("POST", "/api/v1/previews/{id}/restore"),
    ("POST", "/api/v1/notifications/deliveries/{id}/retry"),
    ("PUT", "/api/v1/notifications/destinations/{name}"),
    ("DELETE", "/api/v1/notifications/destinations/{name}"),
    ("POST", "/api/v1/github/app"),
    ("DELETE", "/api/v1/github/app"),
    ("PUT", "/api/v1/github/app/webhook"),
    ("DELETE", "/api/v1/github/app/webhook"),
    ("POST", "/api/v1/backup/repositories/{name}"),
    ("DELETE", "/api/v1/backup/repositories/{name}"),
    ("POST", "/api/v1/backup/repositories/{name}/check"),
    ("POST", "/api/v1/system/secrets/recover-key"),
    ("PUT", "/api/v1/system/dns/providers/{name}"),
    ("DELETE", "/api/v1/system/dns/providers/{name}"),
    ("PUT", "/api/v1/system/tailnet"),
    ("DELETE", "/api/v1/system/tailnet"),
    ("PUT", "/api/v1/system/tailnet-services"),
    ("DELETE", "/api/v1/system/tailnet-services"),
    ("PUT", "/api/v1/system/ssh-repositories/{repository}"),
    ("DELETE", "/api/v1/system/ssh-repositories/{repository}"),
    ("PUT", "/api/v1/system/build-machine"),
    ("DELETE", "/api/v1/system/build-machine"),
    ("PUT", "/api/v1/system/telemetry/export"),
    ("DELETE", "/api/v1/system/telemetry/export"),
    ("PUT", "/api/v1/system/tailscale"),
    ("DELETE", "/api/v1/system/tailscale"),
    ("PUT", "/api/v1/system/settings/{key}"),
    ("DELETE", "/api/v1/system/settings/{key}"),
    ("DELETE", "/api/v1/volumes/{volume}"),
    ("POST", "/api/v1/auth/manage"),
    (
        "PUT",
        "/api/v1/auth/accounts/{account}/hidden-setup-items/{item}",
    ),
    ("POST", "/api/v1/auth/accounts/{account}/hidden-setup-items"),
    (
        "DELETE",
        "/api/v1/auth/accounts/{account}/hidden-setup-items",
    ),
    ("POST", "/api/v1/auth/logout"),
    ("POST", "/api/v1/auth/login/finish"),
    ("POST", "/api/v1/auth/login/operator"),
    ("POST", "/api/v1/auth/reauthenticate/finish"),
    ("POST", "/api/v1/auth/register/finish"),
    ("POST", "/api/v1/auth/device/poll"),
    ("POST", "/api/v1/auth/recovery"),
    ("POST", "/api/v1/auth/sign-in-link"),
    ("POST", "/api/v1/auth/oauth/approve"),
    ("PUT", "/api/v1/setup/tailnet"),
    ("DELETE", "/api/v1/setup/tailnet"),
    ("PUT", "/api/v1/setup/dns/providers/{name}"),
    ("DELETE", "/api/v1/setup/dns/providers/{name}"),
    ("PUT", "/api/v1/setup/routes"),
    ("POST", "/api/v1/setup/tunnel"),
    ("POST", "/api/v1/system/tunnel"),
    ("POST", "/api/v1/setup/advance"),
    ("PUT", "/api/v1/system/addresses/mcp"),
    ("DELETE", "/api/v1/system/addresses/mcp"),
    ("PUT", "/api/v1/system/addresses/webhook"),
    ("DELETE", "/api/v1/system/addresses/webhook"),
    ("PUT", "/api/v1/system/public-dns/addresses"),
    ("DELETE", "/api/v1/system/public-dns/addresses"),
    ("PUT", "/api/v1/system/acme"),
    ("DELETE", "/api/v1/system/acme"),
    ("PUT", "/api/v1/system/addresses/dashboard"),
    ("POST", "/api/v1/system/addresses/dashboard/rollback"),
];

/// Whether `operation` is a typed edit, which submits through acceptance
/// (`edit_endpoint!`): only those take every one of its query options,
/// `deploy`, `expected_generation` and `force`.
fn typed_edit(operation: &serde_json::Value) -> bool {
    let query: Vec<_> = operation["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|parameter| parameter["in"] == "query")
        .filter_map(|parameter| parameter["name"].as_str())
        .collect();
    ["deploy", "expected_generation", "force"]
        .iter()
        .all(|option| query.contains(option))
}

/// Every write route of the API is classified: its successful changes
/// record themselves in their own transaction, or it changes no persistent
/// state and is recorded in the background. A new route fails here until
/// it is classified, so none silently falls back to background records.
/// Routes outside the API's `OpenAPI` router are not listed: today only the
/// incoming push webhook receiver, which only hints the sync worker.
#[test]
fn every_write_route_records_its_changes_or_changes_nothing() {
    let document = piqueld::api::http::openapi_document();
    let paths = document["paths"]
        .as_object()
        .expect("the document lists its paths");
    let mut unclassified = Vec::new();
    for (path, item) in paths {
        let item = item.as_object().expect("each path lists its operations");
        for (method, operation) in item
            .iter()
            .filter(|(method, _)| !["get", "parameters"].contains(&method.as_str()))
        {
            let method = method.to_uppercase();
            let mut listed = BACKGROUND.iter().chain(&COMMITTED);
            if !typed_edit(operation)
                && !listed.any(|route| *route == (method.as_str(), path.as_str()))
            {
                unclassified.push(format!("{method} {path}"));
            }
        }
    }
    assert_eq!(unclassified, Vec::<String>::new());
    let listed = BACKGROUND.iter().chain(&COMMITTED);
    let missing: Vec<_> = listed
        .filter(|(method, path)| paths[*path].get(method.to_lowercase()).is_none())
        .collect();
    assert_eq!(missing, Vec::<&(&str, &str)>::new());
}

/// One route of each family that records its own changes does so once,
/// through the HTTP layer: the request's record names what it committed,
/// and the background adds no second record of its success. Deleting a
/// secret commits, and records, its reservation and its deletion.
#[tokio::test]
async fn each_family_records_its_committed_changes_once() {
    let f = GrantFixture::new().await;
    let database = database(&f.temp);
    let root = seed_account(&database, "root", &[("admin", None)]).await;
    sign_in_with_passkey(&database, "root").await;
    let leaver = seed_account(&database, "leaver", &[]).await;
    let secret = format!("/api/v1/applications/{}/secrets/stripe", f.blog);
    let upload = |generation: &str| {
        Request::put(&secret)
            .header("authorization", format!("Bearer {root}"))
            .header("content-type", "application/octet-stream")
            .header("x-expected-generation", generation)
            .body(Body::from("value"))
            .expect("the upload is a valid request")
    };
    assert_eq!(f.router.send(upload("0")).await.status, 200);
    let delete = Request::delete(&secret)
        .header("authorization", format!("Bearer {root}"))
        .header("x-expected-generation", "1")
        .body(Body::empty())
        .expect("the deletion is a valid request");
    assert_eq!(f.router.send(delete).await.status, 200);
    let destination = serde_json::json!({
        "settings": {"kind": "json", "enabled": true, "categories": {},
            "applications": "all", "previews": false},
        "url": "https://example.com/private-hook",
    });
    let token = serde_json::json!({"action": "create_token", "grants": [], "name": "ci"});
    for (token, method, uri, body) in [
        (
            &root,
            "PUT",
            "/api/v1/notifications/destinations/ops",
            destination,
        ),
        (&root, "POST", "/api/v1/auth/manage", token),
        (
            &leaver,
            "PUT",
            "/api/v1/auth/accounts/leaver/hidden-setup-items/dns",
            serde_json::Value::Null,
        ),
        (
            &leaver,
            "POST",
            "/api/v1/auth/logout",
            serde_json::Value::Null,
        ),
    ] {
        let (status, body) = f.router.call(token, method, uri, body).await;
        assert_eq!(status, 200, "{method} {uri}: {body}");
    }
    f.state.drain_audit(Duration::from_secs(5)).await;
    let body = f.audit(&f.auditor, "/api/v1/audit", 7).await;
    let actions: Vec<_> = body["data"]["items"]
        .as_array()
        .expect("the trail lists records")
        .iter()
        .rev()
        .map(|event| event["action"].as_str().expect("records have an action"))
        .collect();
    let starts = [
        "PUT /api/v1/applications/{id}/secrets/{name} secret \"stripe\" generation 1",
        "DELETE /api/v1/applications/{id}/secrets/{name} secret \"stripe\" deletion ",
        "DELETE /api/v1/applications/{id}/secrets/{name} secret \"stripe\" deletion ",
        "PUT /api/v1/notifications/destinations/{name} destination \"ops\" ",
        "POST /api/v1/auth/manage token ",
        "PUT /api/v1/auth/accounts/{account}/hidden-setup-items/{item} account \"leaver\" hid setup items dns",
        "POST /api/v1/auth/logout credential \"leaver\" of account \"leaver\" revoked alone",
    ];
    assert_eq!(actions.len(), starts.len(), "{actions:#?}");
    for (action, start) in actions.iter().zip(starts) {
        assert!(
            action.starts_with(start),
            "{action} should start with {start}"
        );
        assert!(!action.contains("private-hook"), "{action}");
    }
}
