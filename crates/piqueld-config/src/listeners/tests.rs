use super::*;
use crate::tailscale::FakeLocalApi;
use piqueld_core::testing::Logs;

#[test]
fn modes_select_only_the_requested_interfaces() {
    let tailscale = vec![
        "100.100.1.2".parse().expect("the address parses"),
        "fd7a:115c:a1e0::2".parse().expect("the address parses"),
    ];
    for (mode, expected) in [
        (ListenMode::Off, vec![]),
        (ListenMode::Localhost, vec!["127.0.0.1:7845", "[::1]:7845"]),
        (
            ListenMode::Tailscale,
            vec!["100.100.1.2:7845", "[fd7a:115c:a1e0::2]:7845"],
        ),
        (
            ListenMode::Both,
            vec![
                "127.0.0.1:7845",
                "[::1]:7845",
                "100.100.1.2:7845",
                "[fd7a:115c:a1e0::2]:7845",
            ],
        ),
    ] {
        let config = ServerConfig {
            listen_mode: mode,
            ..ServerConfig::default()
        };
        assert_eq!(
            config.listen_addresses(tailscale.clone()),
            expected
                .iter()
                .map(|s| s.parse::<SocketAddr>().expect("the socket address parses"))
                .collect::<Vec<_>>()
        );
        let unavailable = config.listen_addresses(Vec::new());
        assert!(unavailable.iter().all(|address| address.ip().is_loopback()));
    }
}

/// The host's status, as `tailscaled` 1.104 reports it with these
/// addresses, trimmed.
fn status(state: &str, addresses: &str) -> String {
    format!(
        r#"{{"BackendState":"{state}","TailscaleIPs":{addresses},
        "Self":{{"DNSName":"host.tail1234.ts.net.","TailscaleIPs":{addresses}}}}}"#
    )
}

#[test]
fn discovery_requires_running_state_and_valid_addresses() {
    let parse = |json: &str| {
        serde_json::from_str::<Status>(json)
            .map_err(anyhow::Error::from)
            .and_then(|status| Ok(status.listen_addresses()?))
    };
    let valid = status(
        "Running",
        r#"["100.100.1.2","fd7a:115c:a1e0::2","100.100.1.2"]"#,
    );
    assert_eq!(parse(&valid).expect("the listeners parse").len(), 2);
    for output in [
        status("Stopped", r#"["100.100.1.2"]"#),
        r#"{"BackendState":"NeedsLogin","Self":null}"#.to_owned(),
        status("NeedsLogin", "null"),
        status("Running", "[]"),
        status("Running", r#"["0.0.0.0"]"#),
        status("Running", r#"["::"]"#),
        status("Running", r#"["bad"]"#),
        "not JSON".to_owned(),
    ] {
        assert!(parse(&output).is_err(), "accepted {output}");
    }
}

/// Discovery reads `tailscaled`'s status, and reports a stopped
/// `tailscaled` or a missing socket.
#[tokio::test]
async fn discovery_reads_the_local_api_and_reports_failures() {
    let running = status("Running", r#"["100.100.1.2","fd7a:115c:a1e0::2"]"#);
    let fake = FakeLocalApi::serve(&[("/localapi/v0/status?peers=false", 200, &running)])
        .expect("the fake local api starts");
    assert_eq!(
        Status::discover(&fake.api())
            .await
            .expect("the status is discovered"),
        vec![
            "100.100.1.2".parse::<IpAddr>().expect("the address parses"),
            "fd7a:115c:a1e0::2".parse().expect("the address parses")
        ]
    );
    let stopped = status("Stopped", "[]");
    let fake = FakeLocalApi::serve(&[("/localapi/v0/status?peers=false", 200, &stopped)])
        .expect("the fake local api starts");
    let error = Status::discover(&fake.api())
        .await
        .expect_err("the status request fails");
    assert_eq!(error.to_string(), "Tailscale is Stopped");
    let api = LocalApi::new("/nonexistent/tailscaled.sock".into(), DISCOVERY_TIMEOUT);
    let error = format!(
        "{:#}",
        anyhow::Error::from(
            Status::discover(&api)
                .await
                .expect_err("the status request fails")
        )
    );
    assert!(error.contains("/nonexistent/tailscaled.sock"), "{error}");
}

/// A `tailscaled` that accepts but never answers is given up on.
#[tokio::test(start_paused = true)]
async fn discovery_timeout_stops_waiting_for_tailscaled() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let socket = directory.path().join("tailscaled.sock");
    let _stuck = tokio::net::UnixListener::bind(&socket).expect("the listener binds");
    let api = LocalApi::new(socket, DISCOVERY_TIMEOUT);
    let error = format!(
        "{:#}",
        anyhow::Error::from(
            Status::discover(&api)
                .await
                .expect_err("the status request fails")
        )
    );
    assert!(error.contains("timed out after 5s"), "{error}");
}

#[tokio::test]
async fn bind_conflict_is_fatal_and_releases_previous_listeners() {
    let occupied = TcpListener::bind("[::1]:0")
        .await
        .expect("the listener binds");
    let port = occupied
        .local_addr()
        .expect("the listener has an address")
        .port();
    let config = ServerConfig {
        listen_mode: ListenMode::Localhost,
        port,
        ..ServerConfig::default()
    };
    let error = config.bind_tcp().await.expect_err("the tcp bind fails");
    assert!(error.to_string().contains(&format!("[::1]:{port}")));
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("the listener binds");
}

/// Unavailable Tailscale leaves no Tailscale address, with a warning that
/// says why.
#[tokio::test]
async fn unavailable_tailscale_is_logged_with_its_causes() {
    let api = LocalApi::new("/nonexistent/tailscaled.sock".into(), DISCOVERY_TIMEOUT);
    let logs = Logs::default();
    let addresses = {
        let _capture = logs.capture();
        Status::discover_or_warn(&api).await
    };
    assert!(addresses.is_empty(), "{addresses:?}");
    assert_eq!(
        logs.text(),
        "Tailscale listening is enabled but unavailable; restart piqueld to retry error=failed to read the host's Tailscale status: failed to ask tailscaled at /nonexistent/tailscaled.sock: connect to /nonexistent/tailscaled.sock: No such file or directory (os error 2)\n"
    );
}
