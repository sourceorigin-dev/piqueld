//! The stored secret API, secret key diagnostics and recovery.

use super::*;

/// Secret lifecycle history names secrets, never values. A stored secret no
/// environment deployed has no Docker secrets to clean up.
async fn assert_secret_history(client: &Client, application_id: &str) {
    let history = client
        .events(Some(application_id), None, None, false, None, 100)
        .await
        .expect("the events list")
        .items;
    let recorded = |kind: &str| {
        history
            .iter()
            .find(|event| event.kind == kind)
            .unwrap_or_else(|| panic!("{kind} recorded: {history:#?}"))
    };
    assert_eq!(recorded("secret_saved").resource.as_deref(), Some("token"));
    assert_eq!(
        recorded("secret_saved").message.as_deref(),
        Some("Stored secret version 1")
    );
    assert_eq!(
        recorded("secret_deleted").resource.as_deref(),
        Some("token")
    );
    assert!(
        !serde_json::to_string(&history)
            .expect("the value serialises")
            .contains("private-token-value")
    );
}

/// Rotating a stored secret with only `previews` is refused rather than
/// resetting its environments to every environment; `environments=all` sets
/// that explicitly.
#[tokio::test]
async fn stored_secret_access_queries_never_widen_environments_implicitly() {
    use piqueld_core::api::{EnvironmentAccess, SecretAccess};
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let api = AcceptanceApi::start(&temp).await;
    let client = &api.client;
    let app = api.deploy().await;
    let none = SecretAccess {
        environments: EnvironmentAccess::Only([].into()),
        previews: false,
    };
    client
        .put_stored_secret(
            app.application_id.as_str(),
            "token",
            0,
            b"one".to_vec(),
            Some(&none),
            None,
        )
        .await
        .expect("the secret is stored");
    let router = api.router();
    let put = |query: &str| {
        router.send(put_stored_token(
            app.application_id.as_str(),
            query,
            1,
            "two",
        ))
    };
    put("previews=true")
        .await
        .assert_error(StatusCode::BAD_REQUEST, "query_invalid");
    let stored = client
        .stored_secrets(app.application_id.as_str())
        .await
        .expect("the stored secrets list");
    assert_eq!(
        (stored[0].metadata.generation, &stored[0].access),
        (1, &none)
    );
    let response = put("environments=all&previews=true").await;
    assert_eq!(response.status, StatusCode::OK);
    let stored = client
        .stored_secrets(app.application_id.as_str())
        .await
        .expect("the stored secrets list");
    assert_eq!(
        stored[0].access,
        SecretAccess {
            environments: EnvironmentAccess::All,
            previews: true
        }
    );
}

/// A raw write of `value` to the stored secret `token` of `application`,
/// replacing version `generation`, with the query string `query`, if any.
fn put_stored_token(
    application: &str,
    query: &str,
    generation: u64,
    value: &'static str,
) -> Request<Body> {
    let mut uri = format!("/api/v1/applications/{application}/secrets/token");
    if !query.is_empty() {
        uri = format!("{uri}?{query}");
    }
    Request::builder()
        .method("PUT")
        .uri(uri)
        .header("host", "localhost")
        .header("content-type", "application/octet-stream")
        .header("x-expected-generation", generation.to_string())
        .body(Body::from(value))
        .expect("the request body builds")
}

/// Secret changes refuse an `X-Expected-Generation` that is missing,
/// negative, not a number or repeated, rather than trusting the first, and
/// uploads refuse the wrong content type before reading the body.
#[tokio::test]
async fn stored_secret_uploads_check_their_headers_first() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let api = AcceptanceApi::start(&temp).await;
    let app = api.deploy().await;
    let router = api.router();
    let mut repeated = put_stored_token(app.application_id.as_str(), "", 0, "value");
    let headers = repeated.headers_mut();
    headers.append(
        "x-expected-generation",
        "1".parse().expect("the value parses"),
    );
    let response = router.send(repeated).await;
    response.assert_error(StatusCode::BAD_REQUEST, "secret_generation_required");
    let uri = format!(
        "/api/v1/applications/{}/secrets/token",
        app.application_id.as_str()
    );
    for generation in [None, Some("-1"), Some("one")] {
        let mut delete = Request::builder()
            .method("DELETE")
            .uri(&uri)
            .header("host", "localhost");
        if let Some(generation) = generation {
            delete = delete.header("x-expected-generation", generation);
        }
        let delete = delete.body(Body::empty()).expect("the request builds");
        let response = router.send(delete).await;
        response.assert_error(StatusCode::BAD_REQUEST, "secret_generation_required");
    }
    let mut text = put_stored_token(app.application_id.as_str(), "", 0, "value");
    text.headers_mut().insert(
        "content-type",
        "text/plain".parse().expect("the value parses"),
    );
    let oversized = vec![b'x'; piqueld_core::api::MAX_REQUEST_BODY_BYTES + 1];
    *text.body_mut() = Body::from(oversized);
    let response = router.send(text).await;
    response.assert_error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "secret_content_type");
}

/// Over HTTP, an access change, or an upload that replaces the access, made
/// from an access read that is no longer current fails with 409
/// `secret_access_conflict`.
#[tokio::test]
async fn access_changes_from_an_outdated_read_conflict() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let api = AcceptanceApi::start(&temp).await;
    let client = &api.client;
    let app = api.deploy().await;
    client
        .put_stored_secret(
            app.application_id.as_str(),
            "token",
            0,
            b"one".to_vec(),
            None,
            None,
        )
        .await
        .expect("the secret is stored");
    let outdated = piqueld_client::SecretAccess {
        environments: piqueld_client::EnvironmentAccess::All,
        previews: true,
    };
    let refused = client
        .set_secret_access(
            app.application_id.as_str(),
            "token",
            &piqueld_client::SecretAccess::default(),
            Some(&outdated),
        )
        .await;
    assert_eq!(
        api_error(refused.expect_err("the outdated write is rejected")),
        ApiError::new(409, "secret_access_conflict")
    );
    let refused = client
        .put_stored_secret(
            app.application_id.as_str(),
            "token",
            1,
            b"two".to_vec(),
            Some(&piqueld_client::SecretAccess::default()),
            Some(&outdated),
        )
        .await;
    assert_eq!(
        api_error(refused.expect_err("the outdated write is rejected")),
        ApiError::new(409, "secret_access_conflict")
    );
}

#[tokio::test]
async fn stored_secret_api_is_write_only_versioned_and_access_listed() {
    use piqueld_client::edit::ServiceEdit;
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let api = AcceptanceApi::start(&temp).await;
    let client = &api.client;
    let app = api.deploy().await;
    let response = api
        .router()
        .send(put_stored_token(
            app.application_id.as_str(),
            "",
            0,
            "private-token-value",
        ))
        .await;
    assert_eq!(response.status, StatusCode::OK);
    assert!(!response.text().contains("private-token-value"));
    let body = response.json();
    assert_eq!(body["data"]["generation"], 1);
    assert_eq!(body["data"]["access"]["environments"], "all");
    assert_eq!(body["data"]["access"]["previews"], false);
    assert_eq!(
        client
            .stored_secrets(app.application_id.as_str())
            .await
            .expect("the stored secrets list")
            .len(),
        1
    );
    let id = &app.application_id;
    let reference = |secrets, generation| async move {
        let edit = edit_web(ServiceEdit::Secrets(secrets));
        client
            .edit_application(id.as_str(), &edit, &at_generation(generation))
            .await
            .expect("the edit applies")
    };
    let mount = piqueld_client::SecretMount {
        name: "token".into(),
        target: "/run/secrets/token".into(),
    };
    let saved = reference(vec![mount.clone()], app.generation).await;
    assert_eq!(
        client
            .application(app.application_id.as_str())
            .await
            .expect("the application loads")
            .application
            .to_manifest()
            .spec
            .services[0]
            .secrets,
        vec![mount]
    );
    let referenced = client.delete_stored_secret(app.application_id.as_str(), "token", 1);
    assert_eq!(
        api_error(
            referenced
                .await
                .expect_err("the referenced secret delete is rejected")
        )
        .status,
        409
    );
    reference(Vec::new(), saved.generation).await;
    let stale = client.put_stored_secret(
        app.application_id.as_str(),
        "token",
        0,
        b"stale".to_vec(),
        None,
        None,
    );
    assert_eq!(
        api_error(stale.await.expect_err("the stale write is rejected")).status,
        409
    );
    let absent = client.stored_secrets("app-absent").await;
    assert_eq!(
        api_error(absent.expect_err("the absent application is rejected")).status,
        404
    );
    client
        .delete_stored_secret(app.application_id.as_str(), "token", 1)
        .await
        .expect("the secret is deleted");
    assert!(
        client
            .stored_secrets(app.application_id.as_str())
            .await
            .expect("the stored secrets list")
            .is_empty()
    );
    assert_secret_history(client, app.application_id.as_str()).await;
}

#[tokio::test]
async fn missing_secret_key_is_a_persisted_daemon_diagnostic() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let api = AcceptanceApi::start(&temp).await;
    let client = &api.client;
    let app = api.deploy().await;
    client
        .put_stored_secret(
            app.application_id.as_str(),
            "token",
            0,
            b"value".to_vec(),
            None,
            None,
        )
        .await
        .expect("the secret is stored");
    std::fs::remove_file(temp.path().join("secrets.key")).expect("the file is removed");
    let error = client
        .put_stored_secret(
            app.application_id.as_str(),
            "token",
            1,
            b"replacement".to_vec(),
            None,
            None,
        )
        .await
        .expect_err("the store is rejected");
    let ClientError::Api { status, error, .. } = error else {
        panic!("API error");
    };
    assert_eq!(status.as_u16(), 503);
    assert_eq!(error.code, "secret_storage_unavailable");
    let event = client
        .diagnostic(
            error.details["diagnostic_id"]
                .as_str()
                .expect("the value is a string"),
        )
        .await
        .expect("the diagnostic is present");
    let diagnostic = event.diagnostic.expect("the diagnostic is present");
    assert_eq!(diagnostic.code, "secret_storage_unavailable");
    assert_eq!(
        diagnostic.scope,
        piqueld_core::observability::EventScope::Daemon
    );
    assert!(!diagnostic.retryable);
    assert_eq!(diagnostic.causes, ["Secret master key: missing"]);
    assert_eq!(event.request_id.as_deref(), Some(error.request_id.as_str()));
}

/// The contract daemon's store in `temp`, holding the contract manifest
/// saved, without a target, as application `id`.
async fn saved_store(temp: &TempDir, id: &str) -> (Arc<Store>, ApplicationTemplate) {
    let store = open_store(temp).await;
    let application = manifest()
        .validate_template()
        .expect("the template validates")
        .normalize(piqueld_core::ApplicationId::parse(id).expect("the application id parses"));
    store
        .save_application(&application, None, None)
        .await
        .expect("the application saves");
    (store, application)
}

#[tokio::test]
async fn secret_cleanup_releases_writers_and_remains_reserved_after_runtime_failure() {
    use piqueld::api::{ApplicationError, Mutation};
    use piqueld_core::edit::{ApplicationEdit, ServiceEdit};
    use piqueld_store::{SecretFailure, StoreError};
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let (store, app) = saved_store(&temp, "app-cleanup").await;
    let gate = Arc::new(Gate::default());
    let runtime = Arc::new(FakeRuntime {
        cleanup_gate: Some(gate.clone()),
        ..FakeRuntime::new(&store)
    });
    runtime.set_unavailable(true);
    let service = api_state(&temp, store.clone(), runtime.clone()).await;
    let environment = production(&service, app.id().as_str()).await;
    store
        .put_secret(Daemon, &environment, "token", 0, b"value".to_vec())
        .await
        .expect("the secret is stored");
    let cleanup = {
        let service = service.clone();
        let id = environment.clone();
        tokio::spawn(async move { service.delete_secret(Daemon, &id, "token", 1).await })
    };
    tokio::time::timeout(Duration::from_secs(2), gate.started.notified())
        .await
        .expect("the call finishes in time");
    tokio::time::timeout(
        Duration::from_secs(2),
        store.put_secret(Daemon, &environment, "other", 0, b"unrelated".to_vec()),
    )
    .await
    .expect("the call finishes in time")
    .expect("the secret is stored");
    let edit = Mutation::Edit {
        id: app.id().clone(),
        edit: Box::new(ApplicationEdit::Service {
            name: "web".into(),
            edit: ServiceEdit::Secrets(vec![piqueld_core::manifest::SecretMount {
                name: "token".into(),
                target: "/run/secrets/token".into(),
            }]),
        }),
        deploy: false,
    };
    assert!(matches!(
        service.accept(Daemon, edit, Some(1), false, None).await,
        Err(ApplicationError::Store(StoreError::Secret(
            SecretFailure::Deleting
        )))
    ));
    gate.release.notify_one();
    assert!(matches!(
        cleanup.await.expect("the cleanup result is present"),
        Err(ApplicationError::Runtime(_))
    ));
    let filter = piqueld_core::observability::EventFilter {
        kind: Some("action_failed".into()),
        ..Default::default()
    };
    let failed = store
        .filtered_events(&filter, &piqueld_store::Visibility::ALL, None, 100)
        .await
        .expect("the filtered events list")
        .items;
    assert!(
        failed
            .iter()
            .any(
                |event| event.phase.map(piqueld_core::Phase::as_str) == Some("remove_secrets")
                    && event.resource.as_deref() == Some("token")
                    && event.environment_id.as_ref() == Some(&environment)
                    && event.diagnostic.is_some()
            ),
        "{failed:#?}"
    );
    assert!(
        service
            .secrets(&environment)
            .await
            .expect("the secrets list")
            .iter()
            .find(|s| s.name == "token")
            .expect("the token secret is listed")
            .deleting
    );
    runtime.set_unavailable(false);
    gate.release.notify_one();
    service
        .delete_secret(Daemon, &environment, "token", 1)
        .await
        .expect("the secret is deleted");
    assert_eq!(
        service
            .secrets(&environment)
            .await
            .expect("the secrets list")
            .len(),
        1
    );
}

/// Deleting a volume, a generated secret or a stored one finishes when the
/// client disconnects while Docker removes it.
#[tokio::test]
async fn deletions_finish_after_the_client_disconnects() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let (store, app) = saved_store(&temp, "app-disconnect").await;
    seed_account(&database(&temp), "contract-admin", &[("admin", None)]).await;
    let gate = Arc::new(Gate::default());
    let runtime = Arc::new(FakeRuntime {
        cleanup_gate: Some(gate.clone()),
        ..FakeRuntime::new(&store)
    });
    let service = api_state(&temp, store.clone(), runtime).await;
    let application = app.id().as_str();
    let environment = production(&service, application).await;
    let volume = piqueld_core::resource::ManagedVolume {
        name: piqueld_core::DockerVolumeName::parse("orphan").expect("the name parses"),
        owner: environment.clone(),
    };
    store
        .record_volume_survey(&[volume], i64::MAX)
        .await
        .expect("the volume is adopted");
    let volumes = store.volumes(true).await.expect("the volumes list");
    store
        .put_secret(Daemon, &environment, "generated", 0, b"value".to_vec())
        .await
        .expect("the secret is stored");
    store
        .put_stored_secret(Daemon, app.id(), "stored", 0, b"value".to_vec(), None)
        .await
        .expect("the secret is stored");
    let copy = format!(
        "INSERT INTO application_secret_copies VALUES('{environment}','{application}','stored',1,'stored-copy')"
    );
    execute(&database(&temp), &copy).await;
    let router = service.router(FakeAuth);
    let deleted = async || {
        sqlx::query_scalar::<_, i64>(
            "SELECT (SELECT COUNT(*) FROM volumes)+(SELECT COUNT(*) FROM environment_secrets)+(SELECT COUNT(*) FROM application_secrets)",
        )
        .fetch_one(&mut sqlite::connect(&database(&temp)).await)
        .await
        .expect("the rows are counted")
            == 0
    };
    let deletions = async {
        for path in [
            format!("/api/v1/volumes/{}", volumes[0].id),
            format!("/api/v1/environments/{environment}/secrets/generated"),
            format!("/api/v1/applications/{application}/secrets/stored"),
        ] {
            let delete = Request::builder()
                .method(Method::DELETE)
                .uri(&path)
                .header("host", "localhost")
                .header("x-expected-generation", "1")
                .body(Body::empty())
                .expect("the request builds");
            tokio::select! {
                () = gate.started.notified() => {}
                response = router.send(delete) => panic!("{path} answered {}", response.status),
            }
            gate.release.notify_waiters();
        }
        store.wait_until(deleted).await;
    };
    tokio::time::timeout(Duration::from_secs(30), deletions)
        .await
        .expect("every deletion finishes");
}

#[tokio::test]
async fn secret_key_recovery_api_discards_values_only_for_an_unusable_key() {
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let (store, application) = saved_store(&temp, "app-key-api").await;
    seed_account(&database(&temp), "contract-admin", &[("admin", None)]).await;
    store
        .put_stored_secret(
            Daemon,
            application.id(),
            "token",
            0,
            b"private-value".to_vec(),
            None,
        )
        .await
        .expect("the secret is stored");
    let runtime = Arc::new(FakeRuntime::new(&store));
    let server = Server::tcp(api_state(&temp, store, runtime).await.router(FakeAuth)).await;
    let client = server.client();
    let database = database(&temp);
    for (kind, step_up) in [("token", false), ("cli", true)] {
        let sql = format!("UPDATE auth_credentials SET kind='{kind}'");
        execute(&database, &sql).await;
        let ClientError::Api { status, error } = client
            .recover_secret_key()
            .await
            .expect_err("the recovery is rejected")
        else {
            panic!("API error expected");
        };
        assert_eq!(status.as_u16(), 403);
        assert_eq!(error.code, "reauthentication_required");
        assert_eq!(error.details["step_up"], step_up);
    }
    let signed_in =
        "UPDATE auth_credentials SET authenticated_at=CAST(strftime('%s','now') AS INTEGER)";
    execute(&database, signed_in).await;
    assert_eq!(
        api_error(
            client
                .recover_secret_key()
                .await
                .expect_err("the recovery is rejected")
        )
        .status,
        409
    );
    let unavailable = || async {
        client
            .stored_secrets(application.id().as_str())
            .await
            .expect("the stored secrets list")[0]
            .metadata
            .unavailable
    };
    assert!(!unavailable().await);

    std::fs::remove_file(temp.path().join("secrets.key")).expect("the file is removed");
    let recovery = client
        .recover_secret_key()
        .await
        .expect("the secret key recovers");
    assert_eq!(recovery.discarded_versions, 1);
    assert_eq!(recovery.affected_applications, 1);
    assert!(unavailable().await);
    client
        .put_stored_secret(
            application.id().as_str(),
            "token",
            1,
            b"new-value".to_vec(),
            None,
            None,
        )
        .await
        .expect("the secret is stored");
    assert!(!unavailable().await);
}

#[tokio::test]
async fn deploys_and_previews_fail_when_an_environment_may_not_mount_a_stored_secret() {
    use piqueld_core::api::{EnvironmentAccess, SecretAccess};
    let temp = tempfile::tempdir().expect("the temporary directory is created");
    let service = state(&temp).await;
    let (saved, staging) = two_environments(&service).await;
    let production = production(&service, saved.application_id.as_str()).await;
    let server = Server::tcp(service.router(FakeAuth)).await;
    let client = server.client();
    let production_only = SecretAccess {
        environments: EnvironmentAccess::Only([production.clone()].into()),
        previews: false,
    };
    let stored = client
        .put_stored_secret(
            saved.application_id.as_str(),
            "stripe-prod",
            0,
            b"live".to_vec(),
            Some(&production_only),
            None,
        )
        .await
        .expect("the secret is stored");
    assert_eq!(stored.access, production_only);
    let mut manifest = manifest();
    manifest.spec.services[0]
        .secrets
        .push(piqueld_core::manifest::SecretMount {
            name: "stripe-prod".into(),
            target: "/run/secrets/stripe".into(),
        });
    let request = ApplyApplicationRequest {
        manifest,
        expected_generation: Some(saved.generation),
        expected_application_id: Some(saved.application_id.clone()),
    };
    let saved = client
        .apply_application(&request)
        .await
        .expect("the application applies");
    let request = ApplyApplicationRequest {
        expected_generation: None,
        ..request
    };
    let denied = |error: ClientError| {
        let ClientError::Api { status, error, .. } = error else {
            panic!("API error expected")
        };
        assert_eq!(status.as_u16(), 409);
        assert_eq!(error.code, "secret_access_denied");
        assert_eq!(
            error.details,
            serde_json::json!({"environment": "staging", "secret": "stripe-prod"})
        );
    };
    denied(
        client
            .plan_application(&request, Some(staging.id.as_str()))
            .await
            .expect_err("the plan is rejected"),
    );
    denied(
        client
            .deploy_environment(staging.id.as_str(), saved.generation, None, false)
            .await
            .expect_err("the deploy is rejected"),
    );
    client
        .plan_application(&request, Some(production.as_str()))
        .await
        .expect("the application plans");
    client
        .deploy_environment(production.as_str(), saved.generation, None, false)
        .await
        .expect("the environment deploys");
}
