use super::{BollardDocker, ServiceSpec, StatusCode, WireError};

struct EngineStub {
    docker: BollardDocker,
    task: tokio::task::JoinHandle<()>,
    _directory: tempfile::TempDir,
}

/// A client of the engine socket in a new directory, and the listener
/// behind it.
fn listen() -> (tempfile::TempDir, tokio::net::UnixListener, BollardDocker) {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let socket = directory.path().join("docker.sock");
    let listener = tokio::net::UnixListener::bind(&socket).expect("the listener binds");
    let docker = BollardDocker::connect(&socket).expect("the docker client connects");
    (directory, listener, docker)
}

impl EngineStub {
    /// Serves one raw 200 response whose declared length may disagree with the body.
    fn respond(body: &'static str, declared_length: usize) -> Self {
        Self::serve(vec![(
            None,
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {declared_length}\r\nConnection: close\r\n\r\n{body}"
            ),
        )])
    }

    /// Serves JSON responses in order, asserting each request line.
    fn sequence(responses: Vec<(String, u16, serde_json::Value)>) -> Self {
        Self::serve(
            responses
                .into_iter()
                .map(|(request, status, body)| {
                    let body = body.to_string();
                    (
                        Some(request),
                        format!(
                            "HTTP/1.1 {status} fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        ),
                    )
                })
                .collect(),
        )
    }

    /// Answers one connection per exchange with its raw response, checking
    /// the request line when one is expected.
    fn serve(exchanges: Vec<(Option<String>, String)>) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (directory, listener, docker) = listen();
        let task = tokio::spawn(async move {
            for (expected, response) in exchanges {
                let (mut stream, _) = listener.accept().await.expect("the connection is accepted");
                let mut headers = Vec::new();
                while !headers.ends_with(b"\r\n\r\n") {
                    headers.push(stream.read_u8().await.expect("the request is read"));
                }
                let headers = String::from_utf8(headers).expect("the bytes are utf-8");
                if let Some(expected) = expected {
                    assert_eq!(
                        headers.lines().next().expect("the iterator yields an item"),
                        format!("{expected} HTTP/1.1")
                    );
                }
                let length: usize = headers
                    .lines()
                    .find_map(|line| {
                        let (key, value) = line.split_once(':')?;
                        key.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse().expect("the content length parses"))
                    })
                    .unwrap_or_default();
                stream
                    .read_exact(&mut vec![0; length])
                    .await
                    .expect("the request body is read");
                stream
                    .write_all(response.as_bytes())
                    .await
                    .expect("the response is written");
                stream.shutdown().await.expect("the stream shuts down");
            }
        });
        Self {
            docker,
            task,
            _directory: directory,
        }
    }
}

#[tokio::test]
async fn service_update_retry_uses_id_and_rechecks_ownership() {
    use piqueld_core::resource::{
        APPLICATION_LABEL, INSTANCE_LABEL, MANAGED_LABEL, SERVICE_LABEL, SPEC_HASH_LABEL,
    };
    let app =
        piqueld_core::EnvironmentId::parse("app-update-race").expect("the environment id parses");
    let name = app.docker_resource_name(piqueld_core::ResourceKind::Service, Some("web"));
    let spec = ServiceSpec {
        name: Some(name.clone()),
        labels: Some(std::collections::HashMap::from([
            (MANAGED_LABEL.into(), "true".into()),
            (INSTANCE_LABEL.into(), "test-instance".into()),
            (APPLICATION_LABEL.into(), app.to_string()),
            (SERVICE_LABEL.into(), "web".into()),
            (SPEC_HASH_LABEL.into(), format!("sha256:{}", "a".repeat(64))),
        ])),
        ..Default::default()
    };
    for changed in ["none", "owner", "id", "name", "removed"] {
        let mut refreshed =
            serde_json::json!({"ID":"immutable-id", "Version":{"Index":42}, "Spec":spec});
        match changed {
            "owner" => refreshed["Spec"]["Labels"][INSTANCE_LABEL] = "another-instance".into(),
            "id" => refreshed["ID"] = "replacement-id".into(),
            "name" => refreshed["Spec"]["Name"] = "renamed-service".into(),
            _ => {}
        }
        let mut responses = vec![
            (
                "POST /services/immutable-id/update?version=1&registryAuthFrom=spec".into(),
                500,
                serde_json::json!({"message":"rpc error: code = Unknown desc = update out of sequence"}),
            ),
            (
                "GET /services/immutable-id".into(),
                if changed == "removed" { 404 } else { 200 },
                refreshed,
            ),
        ];
        if changed == "none" {
            responses.push((
                "POST /services/immutable-id/update?version=42&registryAuthFrom=spec".into(),
                200,
                serde_json::json!({}),
            ));
        }
        let stub = EngineStub::sequence(responses);
        let result = stub
            .docker
            .update_service_wire("immutable-id", 1, &spec)
            .await;
        if changed == "none" {
            result.expect("the request task finishes");
        } else {
            assert!(
                matches!(result, Err(super::DockerError::OwnershipConflict)),
                "{changed}: {result:?}"
            );
        }
        stub.task.await.expect("the stub task finishes");
    }
}

#[tokio::test]
async fn cancelling_service_request_closes_connection_driver() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (_directory, listener, docker) = listen();
    let request = tokio::spawn(async move { docker.inspect_service_wire("test").await });
    let (mut stream, _) = listener.accept().await.expect("the connection is accepted");
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        headers.push(stream.read_u8().await.expect("the request is read"));
    }
    stream
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n{")
        .await
        .expect("the response is written");
    tokio::task::yield_now().await;
    request.abort();
    assert!(
        request
            .await
            .expect_err("the cancelled request fails")
            .is_cancelled()
    );
    let mut byte = [0];
    let read =
        tokio::time::timeout(std::time::Duration::from_secs(1), stream.read(&mut byte)).await;
    assert_eq!(
        read.expect("cancelled connection must close")
            .expect("the read ends cleanly"),
        0
    );
}

#[tokio::test]
async fn missing_engine_retains_io_cause_and_public_classification() {
    use std::error::Error;
    let (directory, listener, docker) = listen();
    drop(listener);
    std::fs::remove_file(directory.path().join("docker.sock")).expect("the file is removed");
    let error = docker
        .inspect_service_wire("test")
        .await
        .expect_err("the inspection fails");
    let source = error
        .source()
        .expect("the error has a source")
        .source()
        .expect("the cause has a source")
        .downcast_ref::<std::io::Error>()
        .expect("the source is a bollard error");
    assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
    assert!(
        matches!(error, super::DockerError::UnavailableSource { .. }),
        "{error:?}"
    );
}

/// A malformed or truncated response fails the request with its decode
/// or transport cause.
#[tokio::test]
async fn bad_service_responses_retain_their_cause() {
    use std::error::Error;
    for (body, declared_length, decoding) in [("not JSON", 8, true), ("{", 20, false)] {
        let engine = EngineStub::respond(body, declared_length);
        let error = engine
            .docker
            .inspect_service_wire("test")
            .await
            .expect_err("the inspection fails");
        engine.task.await.expect("the engine task finishes");
        let source = error
            .source()
            .and_then(Error::source)
            .expect("the error has a cause with a source");
        if decoding {
            assert!(source.is::<serde_json::Error>(), "{error:?}");
            assert_eq!(
                error.to_string(),
                "Docker request failed while decode service response"
            );
        } else {
            assert!(
                std::iter::successors(Some(source), |cause| (*cause).source())
                    .any(<dyn Error>::is::<hyper::Error>),
                "{error:?}"
            );
        }
        assert!(
            matches!(error, super::DockerError::RequestSource { .. }),
            "{error:?}"
        );
    }
}

/// A secret that another request created, then removed before the
/// recheck, fails the request: Docker answered, so it is no outage.
#[tokio::test]
async fn a_secret_removed_during_creation_is_a_request_failure() {
    let response = |status: u16| {
        let body = r#"{"message":"fixture"}"#;
        (
            None,
            format!(
                "HTTP/1.1 {status} fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            ),
        )
    };
    let stub = EngineStub::serve(vec![response(404), response(409), response(404)]);
    let error = stub
        .docker
        .provision_secret("secret", b"value", &std::collections::BTreeMap::new())
        .await
        .expect_err("the secret provisioning fails");
    stub.task.await.expect("the stub task finishes");
    assert!(
        matches!(
            error,
            super::DockerError::Request(_) | super::DockerError::RequestSource { .. }
        ),
        "{error:?}"
    );
}

/// Typed requests name no API version, so every Engine answers at its own.
#[tokio::test]
async fn typed_requests_are_unversioned() {
    let stub = EngineStub::sequence(vec![(
        "GET /_ping".to_owned(),
        200,
        serde_json::json!("OK"),
    )]);
    stub.docker
        .client()
        .expect("the client connects")
        .ping()
        .await
        .expect("the ping succeeds");
    stub.task.await.expect("the stub task finishes");
}

/// Both of Docker's answers to a start over a taken host port are
/// recognized; other failures are not.
#[test]
fn a_taken_host_port_is_recognized_in_either_wording() {
    let response = |message: &str| WireError::Response {
        path: "/containers/gateway/start".into(),
        status: StatusCode::INTERNAL_SERVER_ERROR,
        body: serde_json::json!({ "message": message })
            .to_string()
            .into_bytes(),
    };
    assert!(response("driver failed programming external connectivity on endpoint gateway: Bind for 0.0.0.0:80 failed: port is already allocated").port_in_use());
    assert!(
        response(
            "failed to listen on TCP socket: listen tcp4 0.0.0.0:443: bind: address already in use"
        )
        .port_in_use()
    );
    assert!(!response("container gateway is not running").port_in_use());
    assert!(!WireError::Public(super::DockerError::Request("start container")).port_in_use());
}

#[test]
fn update_retry_requires_the_exact_transient_daemon_response() {
    let transient = WireError::Response {
        path: "/services/web/update".into(),
        status: StatusCode::INTERNAL_SERVER_ERROR,
        body: br#"{"message":"rpc error: code = Unknown desc = update out of sequence"}"#.to_vec(),
    };
    let different_message = WireError::Response {
        path: "/services/web/update".into(),
        status: StatusCode::INTERNAL_SERVER_ERROR,
        body: br#"{"message":"rpc error: code = Unknown desc = update out of sequence: other"}"#
            .to_vec(),
    };
    let different_status = WireError::Response {
        path: "/services/web/update".into(),
        status: StatusCode::CONFLICT,
        body: br#"{"message":"rpc error: code = Unknown desc = update out of sequence"}"#.to_vec(),
    };

    assert!(BollardDocker::update_out_of_sequence(&transient));
    assert!(!BollardDocker::update_out_of_sequence(&different_message));
    assert!(!BollardDocker::update_out_of_sequence(&different_status));
}

#[test]
fn service_health_check_uses_the_swarm_api_key() {
    let value = serde_json::json!({
        "TaskTemplate": {"ContainerSpec": {"Healthcheck": {"Test": ["CMD", "true"]}}}
    });
    let spec: ServiceSpec = serde_json::from_value(value.clone()).expect("decode spec");

    assert!(
        spec.task_template
            .as_ref()
            .and_then(|task| task.container_spec.as_ref())
            .is_some_and(|container| container.healthcheck.is_some())
    );
    assert_eq!(serde_json::to_value(&spec).expect("encode spec"), value);
}

#[tokio::test]
async fn failed_registration_requires_explicit_local_fallback_until_disconnected() {
    use piqueld_core::build_machine::WhenUnavailable;
    let (_directory, _listener, docker) = listen();
    let machine = docker.build_machine();
    machine.registration_failed(crate::RegisterError::CertificateAuthorities);
    assert!(matches!(
        docker.reachable_builder(WhenUnavailable::Fail, None).await,
        Err(super::ReachError::Unavailable(
            crate::BuilderUnavailable::Registration(_)
        ))
    ));
    assert!(matches!(
        docker.reachable_builder(WhenUnavailable::Local, None).await,
        Ok(None)
    ));
    machine.replace(None);
    assert!(matches!(
        docker.reachable_builder(WhenUnavailable::Fail, None).await,
        Ok(None)
    ));
}
