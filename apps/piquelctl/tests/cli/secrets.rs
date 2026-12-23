//! Stored secrets: values read from stdin, access, and key recovery.

use super::*;

#[test]
fn ctrl_c_ends_a_pending_secret_read_from_stdin() {
    let (listed, secrets_listed) = mpsc::channel();
    let server = start_server(false, usize::MAX, move |request| {
        match request.path.as_str() {
            "/api/v1/applications/app-notes-01" => Reply::json(app_view("app-notes-01", "notes")),
            "/api/v1/applications/app-notes-01/secrets" => {
                listed.send(()).expect("test is waiting");
                Reply::json(json!([]))
            }
            path => panic!("unexpected path {path}"),
        }
    });
    let mut child = server
        .command()
        .args(["app", "secret", "app-notes-01"])
        .args(["set", "database-password", "--stdin", "--yes"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("piquelctl child");
    let stdin = child.stdin.take().expect("child stdin");
    secrets_listed
        .recv_timeout(Duration::from_secs(10))
        .expect("secret metadata requested");
    // wall-clock: nothing outside piquelctl shows its stdin read started, so
    // give it time to block in that read before the Ctrl-C.
    #[expect(
        clippy::disallowed_methods,
        reason = "The test is synchronous, so it cannot await `wait::pause`."
    )]
    thread::sleep(Duration::from_millis(200));
    interrupt(&child);
    let (exited, exit) = mpsc::channel();
    thread::spawn(move || exited.send(child.wait_with_output()));
    let output = exit
        .recv_timeout(Duration::from_secs(5))
        .expect("Ctrl-C ends the stdin read")
        .expect("interrupted child");
    drop(stdin);
    assert_eq!(output.status.code(), Some(130));
    assert_eq!(output.stdout, b"");
    assert_eq!(server.finish().len(), 2, "no secret value was sent");
}

/// `secret set` that changes the access sends the access it read, so the
/// daemon refuses the upload if someone changed it meanwhile.
#[test]
fn secret_set_guards_the_access_it_replaces() {
    let secret = json!({
        "name": "database-password", "generation": 1, "updated_at_ms": 1,
        "access": {"environments": "all", "previews": false}
    });
    let stored = secret.clone();
    let server = start_server(false, 3, move |request| {
        match request
            .path
            .split('?')
            .next()
            .expect("the iterator yields an item")
        {
            "/api/v1/applications/app-notes-01" => Reply::json(app_view("app-notes-01", "notes")),
            "/api/v1/applications/app-notes-01/secrets" => Reply::json(json!([secret.clone()])),
            "/api/v1/applications/app-notes-01/secrets/database-password" => {
                Reply::json(stored.clone())
            }
            path => panic!("unexpected path {path}"),
        }
    });
    let mut child = server
        .command()
        .args(["--json", "app", "secret", "app-notes-01"])
        .args(["set", "database-password", "--previews", "--stdin", "--yes"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("piquelctl child");
    child
        .stdin
        .take()
        .expect("child stdin")
        .write_all(b"value")
        .expect("value is written");
    assert_json_success(&child.wait_with_output().expect("piquelctl output"));
    let requests = server.finish();
    assert_eq!(
        requests[2].path,
        "/api/v1/applications/app-notes-01/secrets/database-password\
         ?environments=all&expected_environments=all&expected_previews=false&previews=true"
    );
}

/// A value piped to `--stdin` loses one trailing newline, like `echo` adds,
/// and what remains must still fit: input is never cut short to fit.
#[test]
fn secret_values_from_stdin_drop_one_trailing_newline() {
    const MAX: usize = 512_000;
    let longest = vec![b'a'; MAX];
    let cases: [(Vec<u8>, Option<&[u8]>); 3] = [
        (b"line\nvalue\r\n\n".to_vec(), Some(b"line\nvalue\r\n")),
        ([&longest[..], b"\r\n"].concat(), Some(&longest)),
        ([&longest[..], b"\nTAIL"].concat(), None),
    ];
    for (input, stored) in cases {
        let refusal =
            json!({"code": "conflict", "message": "stop here", "request_id": "request-01"});
        let server = start_server(false, usize::MAX, move |request| {
            match request
                .path
                .split('?')
                .next()
                .expect("the iterator yields an item")
            {
                "/api/v1/applications/app-notes-01" => {
                    Reply::json(app_view("app-notes-01", "notes"))
                }
                "/api/v1/applications/app-notes-01/secrets" => Reply::json(json!([])),
                "/api/v1/applications/app-notes-01/secrets/database-password" => {
                    Reply::status("409 Conflict", &refusal)
                }
                path => panic!("unexpected path {path}"),
            }
        });
        let mut child = server
            .command()
            .args(["app", "secret", "app-notes-01"])
            .args(["set", "database-password", "--stdin", "--yes"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("piquelctl child");
        let mut stdin = child.stdin.take().expect("child stdin");
        #[expect(
            clippy::let_underscore_must_use,
            reason = "the CLI may refuse before reading everything"
        )]
        let _ = stdin.write_all(&input);
        drop(stdin);
        let output = child.wait_with_output().expect("piquelctl output");
        let requests = server.finish();
        if let Some(stored) = stored {
            assert_eq!(requests.len(), 3);
            assert_eq!(requests[2].body, stored);
        } else {
            assert_eq!(output.status.code(), Some(2));
            assert_eq!(requests.len(), 2, "no secret value was sent");
        }
    }
}

/// `app secret access` changes access from the access it listed, sent as
/// `expected`, so a change made meanwhile conflicts (exit 3) instead of
/// being overwritten.
#[test]
fn secret_access_changes_send_the_listed_access_as_expected() {
    let listed = json!({"environments": "all", "previews": false});
    let secret = json!({
        "name": "database-password", "generation": 2, "updated_at_ms": 1, "access": listed
    });
    let refusal = json!({
        "code": "secret_access_conflict",
        "message": "the access changed since it was read",
        "request_id": "request-01"
    });
    let server = start_server(false, 3, move |request| {
        match request
            .path
            .split('?')
            .next()
            .expect("the iterator yields an item")
        {
            "/api/v1/applications/app-notes-01" => Reply::json(app_view("app-notes-01", "notes")),
            "/api/v1/applications/app-notes-01/secrets" => Reply::json(json!([secret])),
            "/api/v1/applications/app-notes-01/secrets/database-password/access" => {
                Reply::status("409 Conflict", &refusal)
            }
            path => panic!("unexpected path {path}"),
        }
    });
    let output = run(
        &server,
        &[
            "app",
            "secret",
            "app-notes-01",
            "access",
            "database-password",
            "--previews",
        ],
    );
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let requests = server.finish();
    assert_eq!(requests[2].method, "PUT");
    let body: Value = serde_json::from_slice(&requests[2].body).expect("the json decodes");
    assert_eq!(
        body,
        json!({"environments": "all", "previews": true, "expected": listed})
    );
}

#[test]
fn ctrl_c_cancels_a_pending_confirmation_on_the_daemon() {
    let server = start_server(false, 3, |request| match request.path.as_str() {
        "/api/v1/system/secrets/recover-key" => {
            let refusal = json!({
                "code": "reauthentication_required",
                "message": "This action needs a passkey sign-in within the last 2 minutes",
                "details": {"step_up": true}
            });
            Reply::status("403 Forbidden", &refusal)
        }
        "/api/v1/auth/device/confirm" => Reply::bare(&json!({
            "device_code": "device",
            "user_code": "ABCD-EFGH",
            "verification_uri": "http://localhost:7845/dashboard/auth#device",
            "expires_in": 600,
            "interval": 600,
            "requester": null
        })),
        "/api/v1/auth/device/cancel" => {
            Reply::bare(&json!({"token": null, "invitation_url": null}))
        }
        path => panic!("unexpected path {path}"),
    });
    let mut child = server
        .command()
        .args(["secrets", "recover-key", "--yes"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("piquelctl child");
    let mut stderr = BufReader::new(child.stderr.take().expect("child stderr"));
    let mut printed = String::new();
    while !printed.contains("Waiting for you") {
        assert_ne!(
            stderr.read_line(&mut printed).expect("child stderr"),
            0,
            "{printed}"
        );
    }
    // wall-clock: the wait installs its signal handler just after this line,
    // which nothing outside piquelctl shows.
    #[expect(
        clippy::disallowed_methods,
        reason = "The test is synchronous, so it cannot await `wait::pause`."
    )]
    thread::sleep(Duration::from_millis(200));
    interrupt(&child);
    stderr.read_to_string(&mut printed).expect("child stderr");
    assert_eq!(
        child.wait().expect("interrupted child").code(),
        Some(130),
        "{printed}"
    );
    assert!(
        printed.contains("passkey confirmation cancelled; nothing was changed"),
        "{printed}"
    );
    let requests = server.finish();
    assert_eq!(
        requests.last().map(|request| request.path.as_str()),
        Some("/api/v1/auth/device/cancel")
    );
}

/// A CLI login asked for a recent passkey sign-in confirms itself through
/// the browser, waiting beyond `--timeout`, then sends the refused request
/// once more; with `--noninteractive` it reports the refusal instead.
#[test]
fn refused_sensitive_actions_confirm_the_login_then_retry_once() {
    let mut recoveries = 0;
    let server = start_server(false, 5, move |request| {
        match (request.method.as_str(), request.path.as_str()) {
            ("POST", "/api/v1/system/secrets/recover-key") => {
                recoveries += 1;
                if recoveries < 3 {
                    let refusal = json!({
                        "code": "reauthentication_required",
                        "message": "This action needs a passkey sign-in within the last 2 minutes",
                        "details": {"step_up": true}
                    });
                    return Reply::status("403 Forbidden", &refusal);
                }
                Reply::json(json!({
                    "affected_environments": 0,
                    "affected_applications": 0,
                    "affected_secrets": 0,
                    "discarded_versions": 0,
                }))
            }
            ("POST", "/api/v1/auth/device/confirm") => {
                let body: Value =
                    serde_json::from_slice(&request.body).expect("the CLI sends a JSON body");
                assert_eq!(
                    body,
                    json!({"action": "recover_secret_key", "client": "cli"})
                );
                Reply::bare(&json!({
                    "device_code": "device",
                    "user_code": "ABCD-EFGH",
                    "verification_uri": "http://localhost:7845/dashboard/auth#device",
                    "verification_uri_complete": "http://localhost:7845/dashboard/auth#device=ABCD-EFGH",
                    "expires_in": 600,
                    "interval": 3,
                    "requester": null,
                    "confirms": {"action": "recover_secret_key", "login": "login-01"}
                }))
            }
            ("POST", "/api/v1/auth/device/poll") => Reply::bare(&json!({
                "status": "complete",
                "token": null,
                "user": {"id": "alice", "username": "alice", "display_name": ""}
            })),
            other => panic!("unexpected request {other:?}"),
        }
    });
    let refused = run(
        &server,
        &["--noninteractive", "secrets", "recover-key", "--yes"],
    );
    assert!(!refused.status.success());
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("reauthentication_required"), "{stderr}");
    let recovered = run_human(&server, &["secrets", "recover-key", "--yes"]);
    let stderr = String::from_utf8_lossy(&recovered.stderr);
    assert!(recovered.status.success(), "{stderr}");
    assert!(stderr.contains("Open http://localhost:7845/dashboard/auth#device=ABCD-EFGH"));
    assert!(stderr.contains("to recover the secret key"), "{stderr}");
    assert!(
        stderr.contains("The page names this login: login-01"),
        "{stderr}"
    );
    let paths: Vec<_> = server
        .finish()
        .into_iter()
        .map(|request| request.path)
        .collect();
    assert_eq!(
        paths,
        [
            "/api/v1/system/secrets/recover-key",
            "/api/v1/system/secrets/recover-key",
            "/api/v1/auth/device/confirm",
            "/api/v1/auth/device/poll",
            "/api/v1/system/secrets/recover-key",
        ]
    );
}

#[test]
fn secret_key_recovery_requires_confirmation() {
    let server = start_server(false, 1, |request| {
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/api/v1/system/secrets/recover-key");
        Reply::json(json!({
            "affected_environments": 2,
            "affected_applications": 1,
            "affected_secrets": 3,
            "discarded_versions": 4,
        }))
    });
    let rejected = run(&server, &["--noninteractive", "secrets", "recover-key"]);
    assert!(!rejected.status.success());
    let recovery = run_human(&server, &["secrets", "recover-key", "--yes"]);
    assert!(
        recovery.status.success(),
        "{}",
        String::from_utf8_lossy(&recovery.stderr)
    );
    assert!(
        String::from_utf8_lossy(&recovery.stdout)
            .contains("4 values discarded across 3 secrets in 2 environments and 1 applications")
    );
    assert!(
        String::from_utf8_lossy(&recovery.stderr).contains("ALL applications and environments")
    );
    assert_eq!(
        server.finish().len(),
        1,
        "unconfirmed recovery must not reach the server"
    );
}
