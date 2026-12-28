//! What a caller may do: grants, the audit trail and the permissions guarding each feature.

use super::*;

/// Hidden applications and their environments look absent; visible ones name
/// the missing permission. Environments are checked on their application.
/// Accounts without application grants list nothing rather than being refused.
#[tokio::test]
async fn grants_hide_applications_and_name_missing_permissions() {
    let f = GrantFixture::new().await;
    let none = serde_json::Value::Null;
    for uri in ["/api/v1/applications", "/api/v1/builds"] {
        let (status, body) = f.router.call(&f.lead, "GET", uri, none.clone()).await;
        assert_eq!(status, 200, "{uri}");
        assert_eq!(body["data"]["items"], serde_json::json!([]), "{uri}");
    }
    let (status, body) = f
        .router
        .call(&f.deployer, "GET", "/api/v1/applications", none.clone())
        .await;
    assert_eq!(status, 200);
    let listed: Vec<_> = body["data"]["items"]
        .as_array()
        .expect("the value is an array")
        .iter()
        .map(|item| item["id"].as_str().expect("the value is a string"))
        .collect();
    assert_eq!(listed, [f.blog.as_str()]);
    let (status, body) = f
        .router
        .call(
            &f.deployer,
            "GET",
            "/api/v1/applications?name=shop",
            none.clone(),
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["items"], serde_json::json!([]));
    for uri in [
        format!("/api/v1/applications/{}", f.shop),
        format!("/api/v1/environments/{}", f.shop_production),
        format!("/api/v1/environments/{}/exec", f.shop_production),
        "/api/v1/environments/env-unknown".to_owned(),
    ] {
        assert_eq!(
            f.router.status(&f.deployer, "GET", &uri).await,
            404,
            "{uri}"
        );
    }
    let deploy = format!(
        "/api/v1/environments/{}/deploy?force=true",
        f.blog_production
    );
    assert_eq!(f.router.status(&f.deployer, "POST", &deploy).await, 202);
    let staging = serde_json::json!({"name": "staging"});
    for (uri, method, body, permission) in [
        (
            format!("/api/v1/applications/{}?force=true", f.blog),
            "DELETE",
            none.clone(),
            "apps:delete",
        ),
        (
            format!("/api/v1/environments/{}?force=true", f.blog_production),
            "DELETE",
            none.clone(),
            "apps:delete",
        ),
        (
            format!("/api/v1/applications/{}/environments?force=true", f.blog),
            "POST",
            staging,
            "apps:write",
        ),
        (
            format!("/api/v1/environments/{}/exec", f.blog_production),
            "GET",
            none.clone(),
            "apps:exec",
        ),
        (
            "/api/v1/system/configuration".to_owned(),
            "GET",
            none.clone(),
            "system:read",
        ),
        (
            "/api/v1/system/checks".to_owned(),
            "GET",
            none.clone(),
            "system:read",
        ),
    ] {
        let (status, body) = f.router.call(&f.deployer, method, &uri, body).await;
        assert_eq!(status, 403, "{method} {uri}");
        assert_eq!(body["code"], "permission_denied");
        assert_eq!(body["details"]["permission"], permission);
    }
}

/// Refusals (including unauthenticated ones), writes, and sensitive reads
/// enter the audit trail with their caller and outcome, routine reads do not,
/// and only `audit:read` reveals other accounts' trails.
#[tokio::test]
async fn audit_trail_records_callers_and_outcomes() {
    let f = GrantFixture::new().await;
    let none = serde_json::Value::Null;
    let blog = format!("/api/v1/applications/{}", f.blog);
    let shop = format!("/api/v1/applications/{}", f.shop);
    let staging = f.environment(&f.blog, "staging").await;
    for (method, uri, status) in [
        ("DELETE", format!("{blog}?force=true"), 403),
        ("GET", shop, 404),
        ("POST", format!("{staging}/deploy?force=true"), 202),
        ("GET", format!("{staging}/exec"), 403),
        ("GET", format!("{blog}/manifest"), 200),
        ("GET", "/api/v1/applications".to_owned(), 200),
    ] {
        assert_eq!(f.router.status(&f.deployer, method, &uri).await, status);
    }
    let body = f.audit(&f.deployer, "/api/v1/audit", 5).await;
    let trail: std::collections::BTreeSet<_> = body["data"]["items"]
        .as_array()
        .expect("the value is an array")
        .iter()
        .map(|event| {
            assert_eq!(event["user_id"], "deployer");
            assert_eq!(event["credential_kind"], "token");
            if !event["environment_id"].is_null() {
                assert_eq!(event["application_id"], f.blog.as_str());
            }
            let action = event["action"]
                .as_str()
                .expect("a string")
                .split(' ')
                .take(2);
            (
                event["outcome"].as_str().expect("a string").to_owned(),
                action.collect::<Vec<_>>().join(" "),
                event["permission"].as_str().map(str::to_owned),
            )
        })
        .collect();
    let (id, environment) = ("/api/v1/applications/{id}", "/api/v1/environments/{id}");
    assert_eq!(
        trail,
        [
            ("allowed".into(), format!("POST {environment}/deploy"), None),
            (
                "denied".into(),
                format!("GET {environment}/exec"),
                Some("apps:exec".into())
            ),
            ("allowed".into(), format!("GET {id}/manifest"), None),
            ("denied".into(), format!("GET {id}"), None),
            (
                "denied".into(),
                format!("DELETE {id}"),
                Some("apps:delete".into())
            ),
        ]
        .into()
    );
    let others = "/api/v1/audit?user_id=creator";
    assert_eq!(f.router.status(&f.deployer, "GET", others).await, 403);
    let foreign = Request::post("/api/v1/applications")
        .header("authorization", format!("Bearer {}", f.deployer))
        .header("origin", "https://attacker.example")
        .body(Body::empty())
        .expect("the body builds");
    assert_eq!(f.router.send(foreign).await.status, 403);
    let mut status = 0;
    for _ in 0..31 {
        let start = serde_json::json!({});
        status = f
            .router
            .call(&f.deployer, "POST", "/api/v1/auth/device/start", start)
            .await
            .0;
    }
    assert_eq!(status, 429);
    let unknown = "pqd_0000000000000000000000000000000000000000000";
    let (status, _) = f
        .router
        .call(unknown, "GET", "/api/v1/applications", none)
        .await;
    assert_eq!(status, 401);
    let body = f.audit(&f.auditor, "/api/v1/audit?outcome=denied", 7).await;
    let anonymous: Vec<_> = body["data"]["items"]
        .as_array()
        .expect("the value is an array")
        .iter()
        .filter(|event| event["user_id"].is_null())
        .map(|event| event["status"].as_u64().expect("the value is a number"))
        .collect();
    assert_eq!(anonymous, [401]);
    let deployer = "/api/v1/audit?user_id=deployer&outcome=denied";
    let body = f.audit(&f.auditor, deployer, 6).await;
    assert_eq!(
        body["data"]["items"]
            .as_array()
            .expect("the value is an array")
            .len(),
        6
    );
}

/// A change a request commits records itself in its own transaction, with
/// what it started, so the background trail adds no second record of its
/// success. Replaying it commits nothing, so the replay is recorded in the
/// background like any other request.
#[tokio::test]
async fn committed_changes_record_themselves_once() {
    let f = GrantFixture::new().await;
    let staging = f.environment(&f.blog, "staging").await;
    let deploy = || {
        Request::post(format!("{staging}/deploy?force=true"))
            .header("authorization", format!("Bearer {}", f.deployer))
            .header("idempotency-key", "deploy-once")
            .body(Body::empty())
            .expect("the request body builds")
    };
    for _ in 0..2 {
        assert_eq!(f.router.send(deploy()).await.status, 202);
        f.state.drain_audit(Duration::from_secs(5)).await;
    }
    let body = f.audit(&f.deployer, "/api/v1/audit", 2).await;
    let items = body["data"]["items"]
        .as_array()
        .expect("the value is an array");
    let route = "POST /api/v1/environments/{id}/deploy";
    let [replayed, committed] = items.as_slice() else {
        panic!("one record per request expected: {body}");
    };
    assert_eq!(replayed["action"], route);
    let action = committed["action"].as_str().expect("the value is a string");
    assert!(
        action.starts_with(&format!("{route} generation ")) && action.contains(" operation "),
        "{action}"
    );
    let environment = staging
        .strip_prefix("/api/v1/environments/")
        .expect("the prefix is present");
    for event in items {
        assert_eq!(event["outcome"], "allowed");
        assert_eq!(event["status"], 202);
        assert_eq!(event["credential_kind"], "token");
        assert_eq!(event["application_id"], f.blog.as_str());
        assert_eq!(event["environment_id"], environment);
        assert!(event["request_id"].is_string());
    }
    assert_ne!(replayed["request_id"], committed["request_id"]);
}

/// Callers read their own trail, so it reveals nothing they could not see:
/// a hidden environment's application is not recorded, and an API token
/// reads only its own requests, not everything its account did.
#[tokio::test]
async fn own_audit_trails_reveal_nothing_hidden() {
    let f = GrantFixture::new().await;
    let hidden = format!("/api/v1/environments/{}", f.shop_production);
    assert_eq!(f.router.status(&f.deployer, "GET", &hidden).await, 404);
    let foreign = Request::delete(&hidden)
        .header("authorization", format!("Bearer {}", f.deployer))
        .header("origin", "https://attacker.example")
        .body(Body::empty())
        .expect("the request body builds");
    assert_eq!(f.router.send(foreign).await.status, 403);
    let body = f.audit(&f.deployer, "/api/v1/audit", 2).await;
    for event in body["data"]["items"]
        .as_array()
        .expect("the value is an array")
    {
        assert_eq!(event["environment_id"], f.shop_production.as_str());
        assert!(event["application_id"].is_null(), "{event}");
    }
    f.audit(&f.auditor, "/api/v1/audit?username=DEPLOYER", 2)
        .await;
    sign_in_with_passkey(&database(&f.temp), "deployer").await;
    let create = serde_json::json!({
        "action": "create_token",
        "grants": [{"permission": "apps:deploy", "applications": [f.blog]}],
        "name": "ci",
        "days": 1
    });
    let (status, created) = f
        .router
        .call(&f.deployer, "POST", "/api/v1/auth/manage", create)
        .await;
    assert_eq!(status, 200, "{created}");
    let body = f.audit(&f.deployer, "/api/v1/audit", 3).await;
    let deploy = format!("apps:deploy on {}", f.blog);
    let secret = created["token"].as_str().expect("the token is answered");
    let recorded = body["data"]["items"]
        .as_array()
        .expect("the trail lists records")
        .iter()
        .any(|event| {
            let action = event["action"].as_str().expect("records have an action");
            action.starts_with("POST /api/v1/auth/manage token ")
                && action.contains(" \"ci\" grants (")
                && action.contains(&deploy)
                && !action.contains(secret)
        });
    assert!(recorded, "{body}");
    let token = created["token"].as_str().expect("the value is a string");
    let manifest = format!("/api/v1/applications/{}/manifest", f.blog);
    assert_eq!(f.router.status(token, "GET", &manifest).await, 200);
    let body = f.audit(token, "/api/v1/audit", 1).await;
    let items = body["data"]["items"]
        .as_array()
        .expect("the value is an array");
    assert_eq!(items.len(), 1, "{body}");
    assert_eq!(items[0]["action"], "GET /api/v1/applications/{id}/manifest");
    let account = "/api/v1/audit?credential_id=deployer";
    assert_eq!(f.router.status(token, "GET", account).await, 403);
}

/// The trail's hash chain verifies intact, and checking it needs `audit:read`.
#[tokio::test]
async fn verifying_the_audit_chain_needs_audit_read() {
    let f = GrantFixture::new().await;
    let none = serde_json::Value::Null;
    let deploy = format!(
        "/api/v1/environments/{}/deploy?force=true",
        f.blog_production
    );
    assert_eq!(f.router.status(&f.deployer, "POST", &deploy).await, 202);
    f.audit(&f.auditor, "/api/v1/audit", 1).await;
    let verify = "/api/v1/audit/verify";
    let (status, body) = f.router.call(&f.auditor, "GET", verify, none.clone()).await;
    assert_eq!(
        (status, &body["data"]["broken_at"]),
        (200, &serde_json::Value::Null)
    );
    assert_eq!(body["data"]["checked"], 1);
    assert_eq!(f.router.status(&f.deployer, "GET", verify).await, 403);
}

/// Creating requires `apps:create` and grants the creator matching access;
/// saving an unreadable application by name is refused rather than absent.
#[tokio::test]
async fn creators_receive_matching_grants_on_new_applications() {
    let f = GrantFixture::new().await;
    let name = |value: &str| serde_json::json!({"value": value});
    let (status, body) = f
        .router
        .call(&f.creator, "POST", "/api/v1/applications", name("notes"))
        .await;
    assert_eq!(status, 200, "{body}");
    let created = format!(
        "/api/v1/applications/{}",
        body["data"]["application_id"]
            .as_str()
            .expect("the value is a string")
    );
    assert_eq!(f.router.status(&f.creator, "GET", &created).await, 200);
    let mut input = manifest();
    input.metadata.name = "shop".into();
    let apply = serde_json::json!({"manifest": input});
    let (status, body) = f
        .router
        .call(
            &f.creator,
            "POST",
            "/api/v1/applications/apply?force=true",
            apply,
        )
        .await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(body["details"]["permission"], "apps:write");
    let (status, _) = f
        .router
        .call(&f.deployer, "POST", "/api/v1/applications", name("other"))
        .await;
    assert_eq!(status, 403);
}

/// Granting telemetry takes `telemetry:grant`, which `apps:write` does not
/// include, and reading the application, which stays hidden otherwise.
#[tokio::test]
async fn telemetry_grants_need_the_telemetry_grant_permission() {
    use piqueld::api::{Actor, ApplicationError, Mutation, MutationResponse};
    use piqueld_core::access::Denied;
    use piqueld_store::{Caller, StoreError};
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let state = state(&temp).await;
    let database = database(&temp);
    let saved = save(&state, manifest()).await;
    let id = production(&state, saved.application_id.as_str()).await;
    let account = |name| {
        Actor::Account(Caller {
            credential_id: name,
            user_id: name,
        })
    };
    seed_account(&database, "writer", &[("apps:write", None)]).await;
    seed_account(&database, "blind", &[("telemetry:grant", None)]).await;
    let grants = [("telemetry:grant", None), ("apps:read", None)];
    seed_account(&database, "granter", &grants).await;
    let grant = |actor| {
        let mutation = Mutation::SetTelemetry {
            id: id.clone(),
            granted: true,
        };
        state.accept(actor, mutation, None, false, None)
    };
    assert!(matches!(
        grant(account("writer")).await,
        Err(ApplicationError::Store(StoreError::Denied(
            Denied::Missing(_)
        )))
    ));
    assert!(matches!(
        grant(account("blind")).await,
        Err(ApplicationError::Store(StoreError::Denied(Denied::Hidden)))
    ));
    let Ok(MutationResponse::Environment(environment)) = grant(account("granter")).await else {
        panic!("granted");
    };
    assert!(environment.telemetry);
}

/// Granting host ports takes `ports:publish`, which `apps:write` does not
/// include, and reading the application, which stays hidden otherwise.
#[tokio::test]
async fn port_grants_need_the_ports_publish_permission() {
    use piqueld::api::{Actor, ApplicationError, Mutation, MutationResponse};
    use piqueld_core::access::Denied;
    use piqueld_store::{Caller, StoreError};
    use std::num::NonZeroU16;
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let state = state(&temp).await;
    let database = database(&temp);
    let saved = save(&state, manifest()).await;
    let id = production(&state, saved.application_id.as_str()).await;
    let account = |name| {
        Actor::Account(Caller {
            credential_id: name,
            user_id: name,
        })
    };
    seed_account(&database, "writer", &[("apps:write", None)]).await;
    seed_account(&database, "blind", &[("ports:publish", None)]).await;
    let grants = [("ports:publish", None), ("apps:read", None)];
    seed_account(&database, "publisher", &grants).await;
    let grant = |actor| {
        let mutation = Mutation::SetPorts {
            id: id.clone(),
            ports: NonZeroU16::new(25).into_iter().collect(),
        };
        state.accept(actor, mutation, None, false, None)
    };
    assert!(matches!(
        grant(account("writer")).await,
        Err(ApplicationError::Store(StoreError::Denied(
            Denied::Missing(_)
        )))
    ));
    assert!(matches!(
        grant(account("blind")).await,
        Err(ApplicationError::Store(StoreError::Denied(Denied::Hidden)))
    ));
    assert!(matches!(
        grant(account("publisher")).await,
        Ok(MutationResponse::Environment(_))
    ));
}

/// Attaching a volume needs `apps:write` on the environment and
/// `system:operate`, since a detached volume may hold any application's
/// data: either alone is refused, and both reach the volume checks.
#[tokio::test]
async fn attaching_a_volume_needs_apps_write_and_system_operate() {
    use piqueld::api::{Actor, ApplicationError};
    use piqueld_core::access::Denied;
    use piqueld_core::{VolumeId, VolumeName};
    use piqueld_store::{Caller, StoreError, VolumeError};
    let temp = tempfile::tempdir().expect("a temporary directory");
    let state = state(&temp).await;
    let database = database(&temp);
    let saved = save(&state, manifest()).await;
    let id = production(&state, saved.application_id.as_str()).await;
    let account = |name| {
        Actor::Account(Caller {
            credential_id: name,
            user_id: name,
        })
    };
    seed_account(&database, "writer", &[("apps:write", None)]).await;
    seed_account(&database, "operator", &[("system:operate", None)]).await;
    let grants = [("apps:write", None), ("system:operate", None)];
    seed_account(&database, "both", &grants).await;
    let (name, volume) = (
        VolumeName::parse("data").expect("the value parses"),
        VolumeId::parse("volume-missing").expect("the value parses"),
    );
    let attach = |actor| state.attach_volume(actor, &id, &name, &volume);
    assert!(matches!(
        attach(account("writer")).await,
        Err(ApplicationError::Store(StoreError::Denied(
            Denied::Missing(_)
        )))
    ));
    assert!(matches!(
        attach(account("operator")).await,
        Err(ApplicationError::Store(StoreError::Denied(_)))
    ));
    assert!(matches!(
        attach(account("both")).await,
        Err(ApplicationError::Store(StoreError::Volume(
            VolumeError::NameUndeclared { .. }
        )))
    ));
}

/// Destinations need `notifications:manage` to change, and it or
/// `system:read` to list; they require HTTPS URLs and never return them.
#[tokio::test]
async fn notification_destinations_need_their_permissions_and_hide_urls() {
    let f = GrantFixture::new().await;
    let database = database(&f.temp);
    let manager = [("notifications:manage", None)];
    let manager = seed_account(&database, "notifier", &manager).await;
    let reader = seed_account(&database, "reader", &[("system:read", None)]).await;
    let uri = "/api/v1/notifications/destinations/ops";
    let request = |url: &str| {
        serde_json::json!({
            "settings": {
                "kind": "discord",
                "enabled": true,
                "categories": {"deployment_failures": {"message": "<@&1234>"}},
                "applications": {"only": [f.blog]},
                "previews": false,
            },
            "url": url,
        })
    };
    let url = "https://discord.example/api/webhooks/private-token";
    assert_eq!(
        f.router.call(&reader, "PUT", uri, request(url)).await.0,
        403
    );
    let (status, error) = f
        .router
        .call(&manager, "PUT", uri, request("http://discord.example/hook"))
        .await;
    assert_eq!(
        (status, &error["code"]),
        (400, &"destination_url_invalid".into())
    );
    assert_eq!(
        f.router.call(&manager, "PUT", uri, request(url)).await.0,
        200
    );
    let list = "/api/v1/notifications/destinations";
    let (status, listed) = f
        .router
        .call(&reader, "GET", list, serde_json::Value::Null)
        .await;
    assert_eq!(status, 200);
    let settings = &listed["data"][0]["settings"];
    assert_eq!(settings["applications"]["only"][0], f.blog.as_str());
    assert_eq!(
        settings["categories"]["deployment_failures"]["message"],
        "<@&1234>"
    );
    assert!(!listed.to_string().contains("private-token"), "{listed}");
    let (status, _) = f
        .router
        .call(&manager, "GET", list, serde_json::Value::Null)
        .await;
    assert_eq!(status, 200);
    assert_eq!(f.router.status(&manager, "DELETE", uri).await, 200);
    assert_eq!(f.router.status(&manager, "DELETE", uri).await, 404);
}

/// Stored DNS providers are listed with `settings:manage`, which changes
/// them, or `system:read`.
#[tokio::test]
async fn dns_providers_are_listed_by_their_managers_and_readers() {
    let f = GrantFixture::new().await;
    let database = database(&f.temp);
    let manager = seed_account(&database, "manager", &[("settings:manage", None)]).await;
    let reader = seed_account(&database, "reader", &[("system:read", None)]).await;
    let notifier = seed_account(&database, "notifier", &[("notifications:manage", None)]).await;
    for path in [
        "/api/v1/system/addresses",
        "/api/v1/system/tunnel",
        "/api/v1/system/dns/providers",
        "/api/v1/system/tailnet-services",
        "/api/v1/github",
    ] {
        for (token, status) in [(&manager, 200), (&reader, 200), (&notifier, 403)] {
            assert_eq!(f.router.status(token, "GET", path).await, status, "{path}");
        }
    }
}

/// `settings:manage` alone lists, changes and resets the daemon settings but
/// never reads the host's configuration, `system:read` alone reads both and
/// changes neither, and both together do everything. A manager's changes and
/// refused reads are audited.
#[tokio::test]
async fn daemon_settings_are_managed_without_reading_the_host() {
    let f = GrantFixture::new().await;
    let database = database(&f.temp);
    let manage = ("settings:manage", None);
    let read = ("system:read", None);
    let manager = seed_account(&database, "manager", &[manage]).await;
    let reader = seed_account(&database, "reader", &[read]).await;
    let both = seed_account(&database, "both", &[manage, read]).await;
    let notifier = seed_account(&database, "notifier", &[("notifications:manage", None)]).await;
    let config = DaemonConfig::default();
    let data_dir = config.server.data_dir.display().to_string();
    let router = f
        .state
        .clone()
        .with_configuration(&config)
        .api_router(f.auth.clone());
    let list = "/api/v1/system/settings";
    let host = "/api/v1/system/configuration";
    let setting = "/api/v1/system/settings/retention.event_days";
    let none = serde_json::Value::Null;
    for (token, listed, configuration, changed) in [
        (&manager, 200, 403, 200),
        (&reader, 200, 200, 403),
        (&both, 200, 200, 200),
        (&notifier, 403, 403, 403),
    ] {
        let (status, settings) = router.call(token, "GET", list, none.clone()).await;
        assert_eq!(status, listed);
        assert!(!settings.to_string().contains(&data_dir), "{settings}");
        let (status, body) = router.call(token, "GET", host, none.clone()).await;
        assert_eq!(status, configuration);
        if status == 200 {
            assert_eq!(body["data"]["settings"], settings["data"]);
            assert_eq!(body["data"]["groups"]["Server"]["Data directory"], data_dir);
        } else {
            assert_eq!(body["details"]["permission"], "system:read");
        }
        let value = serde_json::json!({"value": 30});
        assert_eq!(router.call(token, "PUT", setting, value).await.0, changed);
        assert_eq!(router.status(token, "DELETE", setting).await, changed);
    }
    let trail = f
        .audit(&f.auditor, "/api/v1/audit?user_id=manager", 3)
        .await;
    let outcomes: std::collections::BTreeSet<_> = trail["data"]["items"]
        .as_array()
        .expect("the value is an array")
        .iter()
        .map(|event| {
            let action = event["action"].as_str().expect("a string");
            (
                event["outcome"].as_str().expect("a string"),
                action.split(' ').next().expect("the action has a method"),
            )
        })
        .collect();
    assert_eq!(
        outcomes,
        [("allowed", "DELETE"), ("allowed", "PUT"), ("denied", "GET")].into()
    );
}

/// Deliveries are listed with `system:read` and retried with
/// `system:operate`; a delivery that has not failed is refused with 409,
/// naming why.
#[tokio::test]
async fn delivery_retries_need_system_operate_and_name_refusals() {
    let f = GrantFixture::new().await;
    let database = database(&f.temp);
    let reader = seed_account(&database, "reader", &[("system:read", None)]).await;
    let operator = seed_account(&database, "operator", &[("system:operate", None)]).await;
    let mut connection = sqlite::connect(&database).await;
    sqlx::query(
        "INSERT INTO notification_deliveries(id,event_id,destination,category,subject_json,state,
            created_at_ms,retry_started_at_ms,next_attempt_ms,updated_at_ms)
        SELECT 'delivery-01',MIN(id),'ops','deployment_failures','{}','pending',1,1,1,1 FROM events",
    )
    .execute(&mut connection)
    .await
    .expect("the statement executes");
    let (status, listed) = f
        .router
        .call(
            &reader,
            "GET",
            "/api/v1/notifications/deliveries?limit=1",
            serde_json::Value::Null,
        )
        .await;
    assert_eq!(
        (status, &listed["data"]["items"][0]["id"]),
        (200, &"delivery-01".into())
    );
    let retry = "/api/v1/notifications/deliveries/delivery-01/retry";
    assert_eq!(f.router.status(&reader, "POST", retry).await, 403);
    let (status, error) = f
        .router
        .call(&operator, "POST", retry, serde_json::Value::Null)
        .await;
    assert_eq!(
        (status, &error["code"]),
        (409, &"delivery_not_retryable".into())
    );
    assert!(
        error["message"]
            .as_str()
            .expect("the value is a string")
            .contains("pending"),
        "{error}"
    );
    let missing = "/api/v1/notifications/deliveries/missing/retry";
    assert_eq!(f.router.status(&operator, "POST", missing).await, 404);
}

/// The tailnet node's login URL enrolls piqueld in whoever opens it's tailnet,
/// so only `settings:manage` receives it; `system:read` and unprivileged
/// callers never see it in `/system/tailnet`, `/system/status`, or `/system/checks`.
#[tokio::test]
async fn tailnet_login_url_is_only_returned_with_settings_manage() {
    let f = GrantFixture::new().await;
    let database = database(&f.temp);
    let manager = seed_account(&database, "manager", &[("settings:manage", None)]).await;
    let reader = seed_account(&database, "reader", &[("system:read", None)]).await;
    let notifier = seed_account(&database, "notifier", &[("notifications:manage", None)]).await;
    let login_url = "https://login.tailscale.com/a/secret-auth-token";
    let (_tx, rx) = tokio::sync::watch::channel(piqueld_core::api::TailnetStatus {
        enabled: true,
        state: piqueld_core::tailnet::BackendState::NeedsLogin,
        login_url: Some(login_url.into()),
        message: "Waiting for a Tailscale login".into(),
        ..Default::default()
    });
    let router = f
        .state
        .with_configuration(&DaemonConfig::default())
        .with_tailnet(piqueld::tailnet::TailnetControl::pinned(rx))
        .api_router(f.auth);

    assert_eq!(
        router
            .status(&notifier, "GET", "/api/v1/system/tailnet")
            .await,
        403
    );
    let (status, body) = router
        .call(
            &notifier,
            "GET",
            "/api/v1/system/status",
            serde_json::Value::Null,
        )
        .await;
    assert_eq!(status, 200);
    assert!(body["data"]["tailscale"]["login_url"].is_null(), "{body}");
    assert!(!body.to_string().contains(login_url), "{body}");

    for uri in [
        "/api/v1/system/tailnet",
        "/api/v1/system/status",
        "/api/v1/system/checks",
    ] {
        let (status, body) = router
            .call(&reader, "GET", uri, serde_json::Value::Null)
            .await;
        assert_eq!(status, 200, "{uri}");
        assert!(!body.to_string().contains(login_url), "{uri}: {body}");
    }

    let (status, body) = router
        .call(
            &manager,
            "GET",
            "/api/v1/system/tailnet",
            serde_json::Value::Null,
        )
        .await;
    assert_eq!(status, 200);
    assert_eq!(body["data"]["login_url"], login_url);
}

/// Each account reads and hides setup checklist items only of its own
/// checklist, a limited credential can't hide any, and the host operator,
/// who has no account, neither sees nor changes anyone's.
#[tokio::test]
async fn hidden_setup_items_belong_to_one_account() {
    let f = GrantFixture::new().await;
    let database = database(&f.temp);
    let items = |account: &str| format!("/api/v1/auth/accounts/{account}/hidden-setup-items");
    let hidden = async |token: &str, account: &str| {
        let none = serde_json::Value::Null;
        let (status, body) = f.router.call(token, "GET", &items(account), none).await;
        assert_eq!(status, 200, "{body}");
        body["items"].clone()
    };
    for (account, item, status) in [
        ("lead", "telemetry", 200),
        ("lead", "github_app", 200),
        ("lead", "github_app", 200),
        ("lead", "docker", 400),
        ("auditor", "dns", 400),
    ] {
        let uri = format!("{}/{item}", items(account));
        assert_eq!(f.router.status(&f.lead, "PUT", &uri).await, status, "{uri}");
    }
    let dns = format!("{}/dns", items("auditor"));
    assert_eq!(f.router.status(&f.auditor, "PUT", &dns).await, 200);
    let lead = serde_json::json!(["github_app", "telemetry"]);
    assert_eq!(hidden(&f.lead, "lead").await, lead);

    let (operator, _) = authentication::unix_peers();
    let unix = f.state.clone().api_router(f.auth.clone());
    for (method, uri) in [
        ("GET", items("auditor")),
        ("POST", items("auditor")),
        ("PUT", format!("{}/builder", items("auditor"))),
        ("DELETE", items("auditor")),
    ] {
        let import = (method == "POST").then(|| serde_json::json!({"items": ["builder"]}));
        let sent = import.clone().unwrap_or_default();
        assert_eq!(f.router.call(&f.lead, method, &uri, sent).await.0, 400);
        let request = Request::builder().method(method).uri(&uri);
        let (status, body, _) =
            authentication::as_peer(&unix, request, Some(operator), import).await;
        assert_eq!(status, 400, "{method} {uri}: {body}");
    }

    execute(
        &database,
        "UPDATE auth_credentials SET scoped=1 WHERE id='auditor'",
    )
    .await;
    let builder = serde_json::json!({"items": ["builder"]});
    for (method, uri) in [
        ("POST", items("auditor")),
        ("PUT", format!("{}/builder", items("auditor"))),
        ("DELETE", items("auditor")),
    ] {
        let sent = f.router.call(&f.auditor, method, &uri, builder.clone());
        assert_eq!(sent.await.0, 403);
    }

    assert_eq!(
        f.router.status(&f.lead, "DELETE", &items("lead")).await,
        200
    );
    assert_eq!(hidden(&f.lead, "lead").await, serde_json::json!([]));
    assert_eq!(
        hidden(&f.auditor, "auditor").await,
        serde_json::json!(["dns"])
    );
}

/// Items a browser kept are hidden until the account shows every item again,
/// even with none hidden; from then on only a choice made since hides one.
#[tokio::test]
async fn showing_setup_items_ends_imports_but_not_hiding() {
    let f = GrantFixture::new().await;
    let kept = serde_json::json!({"items": ["builder", "telemetry"]});
    let none = serde_json::json!({"items": []});
    for (token, account, hidden) in [(&f.lead, "lead", &kept), (&f.auditor, "auditor", &none)] {
        let items = format!("/api/v1/auth/accounts/{account}/hidden-setup-items");
        let sent = async |method: &str, uri: &str, body: &serde_json::Value| {
            let (status, body) = f.router.call(token, method, uri, body.clone()).await;
            assert_eq!(status, 200, "{method} {uri}: {body}");
            body
        };
        assert_eq!(&sent("POST", &items, hidden).await, hidden);
        assert_eq!(sent("DELETE", &items, &serde_json::Value::Null).await, none);
        assert_eq!(sent("POST", &items, &kept).await, none);
        let telemetry = serde_json::json!({"items": ["telemetry"]});
        let chosen = format!("{items}/telemetry");
        assert_eq!(
            sent("PUT", &chosen, &serde_json::Value::Null).await,
            telemetry
        );
        assert_eq!(sent("POST", &items, &kept).await, telemetry);
    }
}

#[tokio::test]
async fn host_ports_require_system_read_and_hide_other_environments() {
    let f = GrantFixture::new().await;
    let uri = "/api/v1/ports";
    let mut table = BTreeMap::new();
    for (name, id) in [("blog", &f.blog_production), ("shop", &f.shop_production)] {
        let id = piqueld_core::EnvironmentId::parse(id.clone()).expect("environment");
        let routes = piqueld_core::parse_toml(&format!(
            "api_version='piqueld.dev/v1alpha1'
kind='Application'
[metadata]
name='{name}'
[[spec.services]]
name='mail'
[spec.services.source]
type='image'
image='nginx:alpine'
[[spec.routes]]
hostname='{name}.tail1234.ts.net'
service='mail'
tcp_ports=[{{port=993,target=1993,proxy_protocol=true}}]
"
        ))
        .expect("manifest")
        .spec()
        .routes
        .clone();
        f.store
            .stage_routes(&id, &routes, true, None)
            .await
            .expect("stage");
        table.insert(id, routes);
    }
    f.store.acknowledge_routes(&table).await.expect("apply");
    assert_eq!(f.router.status(&f.deployer, "GET", uri).await, 403);
    let grants = [
        ("system:read", None),
        ("apps:read", Some(f.blog.as_str())),
        ("ports:publish", None),
    ];
    let reader = seed_account(&database(&f.temp), "reader", &grants).await;
    let grant = format!("/api/v1/environments/{}/ports", f.blog_production);
    assert_eq!(
        f.router
            .call(&reader, "PUT", &grant, serde_json::json!({"ports":[2525]}))
            .await
            .0,
        200
    );
    let (status, body) = f
        .router
        .call(&reader, "GET", uri, serde_json::Value::Null)
        .await;
    assert_eq!(status, 200);
    let data = &body["data"];
    let endpoints = data["private"].as_array().expect("private routes");
    assert_eq!(endpoints.len(), 1);
    assert_eq!(endpoints[0]["hostname"], "blog.tail1234.ts.net");
    assert_eq!(endpoints[0]["target"], 1993);
    assert_eq!(endpoints[0]["proxy_protocol"], true);
    assert_eq!(data["reserved"], serde_json::json!([80, 443, 2377, 7946]));
    let environments = data["environments"].as_array().expect("environments");
    assert_eq!(environments.len(), 1);
    assert_eq!(environments[0]["id"], f.blog_production);
    assert_eq!(
        environments[0]["ports"]["granted"],
        serde_json::json!([2525])
    );
}
