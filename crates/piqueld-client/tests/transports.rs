//! Transport integration tests for the typed client.

#![cfg(not(target_arch = "wasm32"))]
#![expect(
    clippy::expect_used,
    reason = "Integration tests and their helpers fail the test by panicking."
)]

use axum::{Json, Router, http::HeaderMap, routing::get};
use piqueld_client::{
    ApplyOptions, Client, ClientError, Envelope, ListApplicationsOptions, SystemStatus,
    TransportFailure,
};
use piqueld_core::wait;
use std::time::Duration;
use tempfile::TempDir;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream, UnixListener},
    sync::mpsc,
    time::timeout,
};

async fn status() -> Json<Envelope<SystemStatus>> {
    Json(Envelope {
        data: SystemStatus {
            status: "running".into(),
            api_version: "v1".into(),
            daemon_version: "0.1.0".into(),
            version: None,
            instance_id: "instance-test".into(),
            tailscale: piqueld_core::api::TailnetStatus::default(),
            dns: piqueld_core::api::DnsStatus::default(),
            previews: None,
            images: piqueld_core::api::ImageStatus::default(),
            snapshots: None,
            telemetry: piqueld_core::api::TelemetryStatus::default(),
            builder: None,
            mcp_url: None,
        },
    })
}

/// Binds a free IPv4 loopback port and returns it with a client for it.
async fn listen() -> (TcpListener, Client) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let client = Client::tcp(&format!(
        "http://{}/",
        listener.local_addr().expect("the listener has an address")
    ))
    .expect("the tcp client builds");
    (listener, client)
}

/// Answers one connection with a hand-written HTTP response.
async fn serve_raw(listener: TcpListener, response: Vec<u8>) {
    let (mut socket, _) = listener.accept().await.expect("the connection is accepted");
    let mut buffer = [0u8; 2048];
    let read = socket.read(&mut buffer).await.expect("the request is read");
    assert_ne!(read, 0, "the client sent no request");
    socket
        .write_all(&response)
        .await
        .expect("the response is written");
}

fn raw_response(status_line: &str, content_type: &str, body: &str) -> Vec<u8> {
    format!(
        "{status_line}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Reads a request head, through its terminating blank line.
async fn read_head(socket: &mut (impl AsyncRead + Unpin)) -> String {
    let mut buffer = Vec::new();
    loop {
        let mut chunk = [0u8; 1024];
        let read = socket.read(&mut chunk).await.expect("the request is read");
        assert_ne!(read, 0, "client closed before sending request headers");
        buffer.extend_from_slice(&chunk[..read]);
        if buffer.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&buffer).into_owned()
}

/// Accepts one connection and returns it with its request head.
async fn accept_head(listener: TcpListener) -> (TcpStream, String) {
    let (mut socket, _) = listener.accept().await.expect("the connection is accepted");
    let head = read_head(&mut socket).await;
    (socket, head)
}

/// Reads the request head, sends a response head promising more body than
/// follows, then stalls. Reading first matters: the client rejects a response
/// that arrives before its request is written.
async fn stall_body(mut socket: impl AsyncRead + AsyncWrite + Unpin) {
    read_head(&mut socket).await;
    socket
        .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 64\r\n\r\nshort")
        .await
        .expect("the response is written");
    std::future::pending::<()>().await;
}

fn assert_timed_out<T: std::fmt::Debug>(result: &Result<T, ClientError>) {
    assert!(
        matches!(
            result,
            Err(ClientError::Transport { message, kind: TransportFailure::Timeout })
                if message == "request timed out"
        ),
        "{result:?}"
    );
}

/// Each kind of TCP host reaches the server and is named in the `Host`
/// header: names resolved through DNS (the trailing dot avoids the special
/// bare-localhost path), `*.localhost` pinned to loopback rather than trusting
/// the system resolver, which is what makes plain HTTP credentials safe there,
/// and IPv6 literals.
#[tokio::test]
async fn tcp_hosts_reach_the_server_and_name_it_in_the_host_header() {
    for (bind, host, bearer) in [
        ("127.0.0.1:0", "localhost.", None),
        ("127.0.0.1:0", "dev.localhost", Some("secret")),
        ("[::1]:0", "[::1]", None),
    ] {
        let listener = TcpListener::bind(bind).await.expect("the listener binds");
        let authority = format!(
            "{host}:{}",
            listener
                .local_addr()
                .expect("the listener has an address")
                .port()
        );
        let expected = authority.clone();
        let server = tokio::spawn(async move {
            let route = get(move |headers: HeaderMap| async move {
                assert_eq!(headers["host"], expected);
                assert_eq!(
                    headers
                        .get("authorization")
                        .map(|value| value.to_str().expect("the header is text")),
                    bearer.map(|token| format!("Bearer {token}")).as_deref()
                );
                status().await
            });
            let app = Router::new().route("/api/v1/system/status", route);
            axum::serve(listener, app).await.expect("the server runs");
        });
        let mut client = Client::tcp(&format!("http://{authority}")).expect("the client builds");
        if let Some(token) = bearer {
            client = client
                .with_bearer(token)
                .expect("the bearer token is valid");
        }
        let response = client.system_status().await.expect("the status is read");
        assert_eq!(response.status, "running", "{host}");
        server.abort();
    }
}

/// HTTPS clients offer the hybrid post-quantum key exchange `X25519MLKEM768`
/// first. A first connection sends key shares for the hybrid and for X25519;
/// a server that prefers another group asks for it with a retry. After a TLS
/// 1.3 handshake, the client's next connection to that server sends the share
/// of the group the server picked.
#[tokio::test]
async fn https_clients_offer_the_hybrid_key_exchange_first() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let address = listener.local_addr().expect("the listener has an address");
    let client = Client::tcp(&format!("https://{address}")).expect("the client builds");
    let request = tokio::spawn(async move { client.system_status().await });
    let (mut socket, _) = listener.accept().await.expect("the connection is accepted");
    let mut acceptor = rustls::server::Acceptor::default();
    let accepted = loop {
        let mut buffer = [0u8; 4096];
        let read = socket.read(&mut buffer).await.expect("the hello is read");
        assert_ne!(read, 0, "the client sent no hello");
        acceptor
            .read_tls(&mut &buffer[..read])
            .expect("the hello is buffered");
        if let Some(accepted) = acceptor
            .accept()
            .map_err(|(error, _)| error)
            .expect("the hello parses")
        {
            break accepted;
        }
    };
    assert_eq!(
        accepted
            .client_hello()
            .named_groups()
            .and_then(<[_]>::first),
        Some(&rustls::NamedGroup::X25519MLKEM768)
    );
    request.abort();
}

#[tokio::test]
async fn dns_and_connect_failures_include_the_endpoint() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let port = listener
        .local_addr()
        .expect("the listener has an address")
        .port();
    drop(listener);
    for endpoint in [
        format!("localhost.:{port}"),
        "invalid..hostname:7845".into(),
    ] {
        let error = Client::tcp(&format!("http://{endpoint}"))
            .expect("the client builds")
            .with_timeout(Duration::from_secs(5))
            .system_status()
            .await
            .expect_err("the status request fails");
        assert!(
            matches!(&error, ClientError::Transport { message, .. } if message.contains(&endpoint)),
            "{error}"
        );
    }
}

#[tokio::test]
async fn typed_client_uses_unix_socket() {
    let temp = TempDir::new().expect("the temp dir is created");
    let path = temp.path().join("piqueld.sock");
    let listener = UnixListener::bind(&path).expect("the listener binds");
    let app = Router::new().route("/api/v1/system/status", get(status));
    let server =
        tokio::spawn(async move { axum::serve(listener, app).await.expect("the server runs") });
    let response = Client::unix(&path)
        .expect("the unix client builds")
        .system_status()
        .await
        .expect("the status is read");
    assert_eq!(response.instance_id, "instance-test");
    assert_eq!(response.status, "running");
    assert_eq!(response.api_version, "v1");
    assert_eq!(response.daemon_version, "0.1.0");
    server.abort();
}

#[tokio::test]
async fn requests_use_origin_form_with_an_explicit_host_header() {
    let (listener, client) = listen().await;
    let address = listener.local_addr().expect("the listener has an address");
    let (wire_tx, mut wire_rx) = mpsc::channel(1);
    let server = tokio::spawn(async move {
        let (mut socket, head) = accept_head(listener).await;
        wire_tx.send(head).await.expect("the message is sent");
        let body = r#"{"data":{"status":"running","api_version":"v1","daemon_version":"0.1.0","instance_id":"i"}}"#;
        socket
            .write_all(&raw_response("HTTP/1.1 200 OK", "application/json", body))
            .await
            .expect("the response is written");
    });
    let response = client.system_status().await.expect("the status is read");
    server.await.expect("the server task finishes");
    let wire = wire_rx.recv().await.expect("a message is received");
    assert!(wire.starts_with("GET /api/v1/system/status HTTP/1.1\r\n"));
    let host = wire
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find_map(|(name, value)| name.eq_ignore_ascii_case("host").then(|| value.trim()));
    let expected_host = address.to_string();
    assert_eq!(host, Some(expected_host.as_str()));
    assert!(!wire.contains("http://"), "absolute-form leaked: {wire}");
    assert_eq!(response.daemon_version, "0.1.0");
}

#[tokio::test]
async fn request_timeout_is_reported_by_the_client() {
    let (_listener, client) = listen().await;
    let client = client.with_timeout(Duration::from_millis(1));
    assert_timed_out(&client.system_status().await);
}

/// A timeline stream outlives the client's request timeout, and ends with
/// the daemon's reason once access ended.
#[tokio::test]
async fn timeline_streams_outlive_the_request_timeout() {
    let (listener, client) = listen().await;
    let operation: piqueld_client::Operation = serde_json::from_value(serde_json::json!({
        "id": "operation-01", "environment_id": "app-notes-01", "kind": "apply",
        "generation": 1, "attempt": 1, "state": "running", "error_code": null,
        "error_message": null, "created_at_ms": 1, "updated_at_ms": 1,
        "started_at_ms": 1, "finished_at_ms": null
    }))
    .expect("the operation parses");
    let timeline = serde_json::to_string(&piqueld_client::timeline::Timeline::new(
        operation,
        Vec::new(),
        Vec::new(),
    ))
    .expect("the timeline serializes");
    let server = tokio::spawn(async move {
        let (mut socket, _) = accept_head(listener).await;
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
        let first = format!("{head}event: timeline\ndata: {timeline}\n\n");
        socket
            .write_all(first.as_bytes())
            .await
            .expect("the response is written");
        // wall-clock: the pause must outlast the client's 50ms timeout, which
        // `.streaming()` drops. Paused time would jump to the 30s connect
        // timeout while the loopback connect is still in flight (seen on
        // macOS), failing the request before the stream opens.
        wait::pause(Duration::from_millis(150)).await;
        let ended =
            r#"{"code":"forbidden","message":"access ended","details":null,"request_id":"r1"}"#;
        let last = format!(":\n\nevent: access_ended\ndata: {ended}\n\n");
        socket
            .write_all(last.as_bytes())
            .await
            .expect("the response is written");
    });
    let mut stream = client
        .with_timeout(Duration::from_millis(50))
        .operation_timeline_stream("operation-01")
        .await
        .expect("the timeline stream opens");
    let timeline = stream
        .next()
        .await
        .expect("the stream yields an item")
        .expect("the event decodes")
        .expect("the event is a timeline");
    assert_eq!(timeline.operation.id, "operation-01");
    assert!(matches!(stream.next().await, Some(Ok(None))));
    let ended = stream
        .next()
        .await
        .expect("the stream yields an item")
        .expect_err("the stream ends with an error");
    assert!(
        matches!(&ended, ClientError::Api { status, error } if status.as_u16() == 403 && error.code == "forbidden"),
        "{ended:?}"
    );
    assert!(stream.next().await.is_none());
    server.await.expect("the server task finishes");
}

#[tokio::test]
async fn stalled_response_bodies_time_out_over_tcp_and_unix_sockets() {
    let (listener, tcp) = listen().await;
    let tcp_server = tokio::spawn(async move {
        stall_body(
            listener
                .accept()
                .await
                .expect("the connection is accepted")
                .0,
        )
        .await;
    });
    let temp = TempDir::new().expect("the temp dir is created");
    let path = temp.path().join("stalled.sock");
    let listener = UnixListener::bind(&path).expect("the listener binds");
    let unix_server = tokio::spawn(async move {
        stall_body(
            listener
                .accept()
                .await
                .expect("the connection is accepted")
                .0,
        )
        .await;
    });
    for client in [tcp, Client::unix(&path).expect("the unix client builds")] {
        let result = client
            .with_timeout(Duration::from_millis(50))
            .system_status()
            .await;
        assert_timed_out(&result);
    }
    tcp_server.abort();
    unix_server.abort();
}

/// A connection reset while the body is read is a connection failure, like
/// one before the response, not a failed exchange.
#[tokio::test]
async fn a_reset_while_reading_the_body_is_a_connection_failure() {
    let (listener, client) = listen().await;
    let server = tokio::spawn(async move {
        let (mut socket, head) = accept_head(listener).await;
        assert!(head.starts_with("GET "), "{head}");
        socket
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 64\r\n\r\nshort")
            .await
            .expect("the response is written");
        socket.set_zero_linger().expect("linger is set");
    });
    let result = client.system_status().await;
    server.await.expect("the server finishes");
    assert!(
        matches!(
            result,
            Err(ClientError::Transport {
                kind: TransportFailure::Connect(std::io::ErrorKind::ConnectionReset),
                ..
            })
        ),
        "{result:?}"
    );
}

#[tokio::test]
async fn oversized_response_bodies_are_rejected() {
    let (listener, client) = listen().await;
    let total = 16 * 1024 * 1024 + 1;
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("the connection is accepted");
        let mut buffer = [0u8; 2048];
        let read = socket.read(&mut buffer).await.expect("the request is read");
        assert_ne!(read, 0, "the client sent no request");
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {total}\r\n\r\n"
        );
        if socket.write_all(head.as_bytes()).await.is_err() {
            return;
        }
        let chunk = vec![0u8; 64 * 1024];
        for _ in 0..=total / chunk.len() {
            if socket.write_all(&chunk).await.is_err() {
                return;
            }
        }
        std::future::pending::<()>().await;
    });
    let result = client
        .with_timeout(Duration::from_secs(15))
        .system_status()
        .await;
    server.abort();
    match result {
        Err(ClientError::Transport { message, .. }) => {
            assert!(message.contains("exceeded"), "unexpected error: {message}");
        }
        other => panic!("expected a body-size transport error, got {other:?}"),
    }
}

#[tokio::test]
async fn malformed_success_envelopes_decode_as_errors() {
    let (listener, client) = listen().await;
    let server = tokio::spawn(serve_raw(
        listener,
        raw_response(
            "HTTP/1.1 200 OK",
            "application/json",
            r#"{"unexpected":true}"#,
        ),
    ));
    let result = client.system_status().await;
    server.await.expect("the server task finishes");
    let Err(ClientError::Decode { source }) = result else {
        panic!("malformed success envelope must preserve its decoder error");
    };
    assert!(source.line() > 0);
    assert!(source.column() > 0);
}

#[tokio::test]
async fn unreadable_error_bodies_fall_back_to_invalid_error_response() {
    let (listener, client) = listen().await;
    let server = tokio::spawn(serve_raw(
        listener,
        raw_response(
            "HTTP/1.1 500 Internal Server Error",
            "text/html",
            "<html>boom</html>",
        ),
    ));
    let result = client.system_status().await;
    server.await.expect("the server task finishes");
    match result {
        Err(ClientError::Api { status, error }) => {
            assert_eq!(status, http::StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(error.code, "invalid_error_response");
            assert!(error.message.contains("line 1 column"), "{}", error.message);
        }
        other => panic!("expected an API error, got {other:?}"),
    }
}

/// An undocumented status with a structured body still decodes as an API
/// error: `system_status` documents no 409.
#[tokio::test]
async fn structured_api_errors_expose_status_code_and_message() {
    let (listener, client) = listen().await;
    let body = r#"{"code":"application_deleting","message":"the application is being deleted","details":{"application_id":"app-notes-01"},"request_id":"req-1"}"#;
    let server = tokio::spawn(serve_raw(
        listener,
        raw_response("HTTP/1.1 409 Conflict", "application/json", body),
    ));
    let result = client.system_status().await;
    server.await.expect("the server task finishes");
    match result {
        Err(ClientError::Api { status, error }) => {
            assert_eq!(status, http::StatusCode::CONFLICT);
            assert_eq!(error.code, "application_deleting");
            assert_eq!(error.message, "the application is being deleted");
            assert_eq!(error.request_id, "req-1");
        }
        other => panic!("expected an API error, got {other:?}"),
    }
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let (listener, client) = listen().await;
    let decoy = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the listener binds");
    let redirect = format!(
        "HTTP/1.1 302 Found\r\nlocation: http://{}/api/v1/system/status\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
        decoy.local_addr().expect("the listener has an address")
    )
    .into_bytes();
    let server = tokio::spawn(serve_raw(listener, redirect));
    let result = client.system_status().await;
    server.await.expect("the server task finishes");
    assert!(matches!(
        result,
        Err(ClientError::Api { status, .. }) if status == http::StatusCode::FOUND
    ));
    assert!(
        timeout(Duration::from_millis(100), decoy.accept())
            .await
            .is_err(),
        "the redirect target must never be contacted"
    );
}

#[tokio::test]
async fn application_queries_are_percent_encoded() {
    let (listener, client) = listen().await;
    let (target_tx, mut target_rx) = mpsc::channel(1);
    let server = tokio::spawn(async move {
        let (mut socket, request) = accept_head(listener).await;
        let target = request
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or_default()
            .to_owned();
        target_tx.send(target).await.expect("the message is sent");
        socket
            .write_all(&raw_response(
                "HTTP/1.1 200 OK",
                "application/json",
                r#"{"data":{"items":[],"next_cursor":null}}"#,
            ))
            .await
            .expect("the response is written");
    });
    let page = client
        .applications_with(&ListApplicationsOptions {
            cursor: Some("a&b c".into()),
            limit: Some(3),
            name: None,
        })
        .await
        .expect("the applications list");
    server.await.expect("the server task finishes");
    assert_eq!(
        target_rx.recv().await.expect("a message is received"),
        "/api/v1/applications?cursor=a%26b+c&limit=3"
    );
    assert!(page.items.is_empty());
    assert!(page.next_cursor.is_none());
}

#[tokio::test]
async fn application_limits_outside_server_range_are_rejected_before_transport() {
    let client = Client::tcp("http://127.0.0.1:1/").expect("the client builds");
    for limit in [0, 101, u16::MAX] {
        let error = client
            .applications_with(&ListApplicationsOptions {
                cursor: None,
                limit: Some(limit),
                name: None,
            })
            .await
            .expect_err("invalid application limit should fail locally");
        assert!(
            matches!(&error, ClientError::Endpoint { message } if message == "application list limit must be between 1 and 100"),
            "unexpected error for limit {limit}: {error}"
        );
    }
}

#[test]
fn tcp_transport_accepts_remote_hosts_but_requires_an_http_origin() {
    for rejected in [
        "http://user@localhost/",
        "http://:secret@localhost/",
        "http://:@localhost/",
        "http://localhost/app",
        "http://localhost/?x=1",
    ] {
        assert!(
            matches!(Client::tcp(rejected), Err(ClientError::Endpoint { .. })),
            "expected {rejected} to be rejected"
        );
    }
    for accepted in [
        "http://example.com:8080/",
        "http://192.168.1.10:8080/",
        "http://10.0.0.1/",
        "http://0.0.0.0/",
        "http://[::ffff:127.0.0.1]:8080/",
        "http://daemon.tail123.ts.net:7845/",
        "http://[fd7a:115c:a1e0::2]:7845/",
        "http://localhost:8080/",
        "http://LOCALHOST/",
        "http://127.0.0.1/",
        "http://127.1/",
        "http://[::1]:8080/",
    ] {
        assert!(
            Client::tcp(accepted).is_ok(),
            "expected {accepted} to be accepted"
        );
    }
}

#[tokio::test]
async fn remote_http_rejects_credentials_before_sending() {
    let anonymous = Client::tcp("http://192.0.2.1:7845").expect("the client builds");
    let authenticated = anonymous
        .clone()
        .with_bearer("secret")
        .expect("the bearer token is valid");
    let errors = [
        authenticated
            .system_status()
            .await
            .expect_err("the authenticated request fails"),
        authenticated
            .apply_application_toml_with_preconditions(
                "name = 'test'",
                None,
                None,
                &ApplyOptions::default(),
            )
            .await
            .expect_err("the apply request fails"),
        anonymous
            .auth_device_start(None, piqueld_client::auth::DeviceClient::Cli)
            .await
            .expect_err("the device start request fails"),
        anonymous
            .auth_device_poll("device-secret")
            .await
            .expect_err("the device poll request fails"),
    ];
    for error in errors {
        assert!(
            matches!(error, ClientError::Endpoint { message } if message.contains("remote HTTP authentication"))
        );
    }
}
