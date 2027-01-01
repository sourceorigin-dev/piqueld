use super::*;
use parking_lot::Mutex;
use piqueld_config::tailscale::FakeLocalApi;
use piqueld_core::ErrorChain as _;
use std::sync::Arc;

#[tokio::test(start_paused = true)]
async fn noninteractive_commands_time_out_but_login_can_wait() {
    for operation in ["serve", "up"] {
        let mut command = Command::new("sh");
        command.args(["-c", "exec sleep 600"]);
        let result = tokio::time::timeout(
            COMMAND_TIMEOUT * 2,
            Tailscaled::run_command(&mut command, operation),
        )
        .await;
        if operation == "up" {
            assert!(result.is_err(), "interactive login must keep waiting");
        } else {
            let error = result
                .expect("the command runs")
                .expect_err("the command fails")
                .to_string();
            assert!(
                error.contains(&format!("tailscale {operation} timed out")),
                "{error}"
            );
        }
    }
}

/// Startup can retrieve the current link before the dashboard and API serve.
#[tokio::test]
async fn the_host_can_recover_a_pending_dedicated_login() {
    let fake = FakeLocalApi::serve(&[(
        "/localapi/v0/status?peers=false",
        200,
        r#"{"BackendState":"NeedsLogin","AuthURL":"https://login.tailscale.com/a/example"}"#,
    )])
    .expect("the node answers");
    let directory = tempfile::tempdir().expect("a private data directory");
    let mut config = piqueld_config::DaemonConfig::default();
    config.server.data_dir = directory.path().to_owned();
    let node = Tailscaled::dedicated(&config);
    std::fs::create_dir(config.server.tailscale_dir()).expect("state directory");
    std::os::unix::fs::symlink(fake.socket(), node.api.socket()).expect("socket link");
    let link = Node::login_url(&config).await.expect("pending login");
    assert_eq!(link, "https://login.tailscale.com/a/example");
    assert!(matches!(
        Diagnostic::from(format!("Login: {link}").as_str()),
        Diagnostic::Login
    ));
}

/// The node's certificate expiry comes from the `LocalAPI`'s PEM, and a
/// refused certificate explains how to enable them.
#[tokio::test]
async fn certificate_expiry_is_read_from_the_local_api() {
    let certificate = {
        use openssl::asn1::Asn1Time;
        let signed = crate::certificate::SelfSigned::new(
            &Asn1Time::from_unix(1_700_000_000).expect("from unix succeeds"),
            &Asn1Time::from_unix(1_800_000_000).expect("from unix succeeds"),
        );
        String::from_utf8(signed.certificate.to_pem().expect("to pem succeeds"))
            .expect("from utf8 succeeds")
    };
    let fake = FakeLocalApi::serve(&[
        (
            "/localapi/v0/cert/piqueld.tail1234.ts.net?type=cert",
            200,
            &certificate,
        ),
        (
            "/localapi/v0/cert/other.tail1234.ts.net?type=cert",
            500,
            "invalid domain \"other.tail1234.ts.net\"; must be one of [\"piqueld.tail1234.ts.net\"]\n",
        ),
    ]).expect("serve succeeds");
    let tailscaled = Tailscaled::at(fake.socket().to_owned());
    let expiry = tailscaled
        .certificate_expiry_ms("piqueld.tail1234.ts.net")
        .await
        .expect("certificate expiry ms succeeds");
    assert_eq!(expiry, 1_800_000_000_000);
    let refused = tailscaled
        .certificate_expiry_ms("other.tail1234.ts.net")
        .await
        .expect_err("certificate expiry ms fails");
    let refused = refused.chain();
    assert!(
        refused.starts_with("failed to obtain the tailnet HTTPS certificate"),
        "{refused}"
    );
    assert!(refused.contains("HTTP 500"), "{refused}");
    assert!(refused.contains("invalid domain"), "{refused}");
}

/// A certificate that doesn't read names the part that failed, then its
/// cause, once.
#[test]
fn an_invalid_certificate_names_its_failing_part() {
    let error = TailnetError::InvalidCertificate(
        crate::certificate::Validity::of_leaf(b"not PEM").expect_err("the chain is not PEM"),
    );
    assert_eq!(error.to_string(), "invalid certificate PEM");
    assert_eq!(
        error.chain(),
        "invalid certificate PEM: Parsing Error: MissingHeader"
    );
}

/// A dedicated node waiting for a login gets a key the OAuth client mints,
/// in a private file removed after the login; one with a login gets none.
#[tokio::test]
async fn enrollment_mints_a_key_only_for_a_node_without_a_login() {
    use axum::{Router, routing::post};
    let router = Router::new()
        .route(
            "/api/v2/oauth/token",
            post(async || r#"{"access_token":"token","expires_in":3600}"#),
        )
        .route(
            "/api/v2/tailnet/-/keys",
            post(async || r#"{"key":"tskey-auth-minted"}"#),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("the fake Tailscale API binds");
    let base = format!("http://{}", listener.local_addr().expect("an address"));
    tokio::spawn(async move { drop(axum::serve(listener, router).await) });
    let api = piqueld_config::tailscale::TailscaleApi::with_base_url(
        "client".into(),
        piqueld_config::Credential::from("secret"),
        base,
    )
    .expect("the client builds");
    let tag = piqueld_core::api::TailnetTag::parse("tag:piqueld").expect("the tag parses");
    let enrollment = Arc::new(Enrollment::with_api(api, tag));
    let slot = EnrollmentSlot::new(Mutex::new(Some(Arc::clone(&enrollment))));
    let dir = tempfile::tempdir().expect("a state directory");
    let node = |state: &str| {
        FakeLocalApi::serve(&[(
            "/localapi/v0/status?peers=false",
            200,
            &format!(r#"{{"BackendState":"{state}"}}"#),
        )])
        .expect("the node answers")
    };

    let logged_in = node("Running");
    assert_eq!(
        Enrollment::key_file(&slot, &logged_in.api(), dir.path(), std::future::pending()).await,
        None
    );

    let waiting = node("NeedsLogin");
    let file = (Enrollment::key_file(&slot, &waiting.api(), dir.path(), std::future::pending())
        .await)
        .expect("a key is minted");
    assert_eq!(
        std::fs::read_to_string(&file).expect("the key is readable"),
        "tskey-auth-minted"
    );
    Enrollment::forget(dir.path()).await;
    assert!(!file.exists());

    let socket = dir.path().join("removing.sock");
    let listener = tokio::net::UnixListener::bind(&socket).expect("the node binds");
    let removing = Router::new().fallback({
        let slot = Arc::clone(&slot);
        move || async move {
            slot.lock().take();
            r#"{"BackendState":"NeedsLogin"}"#
        }
    });
    tokio::spawn(async move { drop(axum::serve(listener, removing).await) });
    let api = LocalApi::new(socket, Duration::from_secs(5));
    assert_eq!(
        Enrollment::key_file(&slot, &api, dir.path(), std::future::pending()).await,
        None,
        "the OAuth client was removed while the node started"
    );
}
