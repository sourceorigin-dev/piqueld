//! `piquelctl setup`: following the steps to a dashboard address.

use super::*;
use crate::support::json_error;

/// A setup step as the API reports it.
fn step(id: &str, state: &str, automatic: bool) -> Value {
    json!({ "id": id, "state": state, "message": format!("{id} is {state}"), "automatic": automatic })
}

/// A plan toward the tailnet node with `steps`.
fn plan(steps: &[Value], restarting: bool) -> Value {
    json!({
        "goal": { "kind": "tailscale", "hostname": "home" },
        "url": "http://localhost:7845",
        "steps": steps,
        "restarting": restarting,
    })
}

/// `setup --tailscale` retries a node that failed, moves the dashboard,
/// waits through piqueld's restart while it answers it is restarting, then
/// prints the setup link at the new address.
#[test]
fn setup_retries_a_failed_node_and_waits_through_the_restart() {
    let account = || step("account", "pending", false);
    let polls = Arc::new(Mutex::new(0));
    let server = start_server(true, 6, move |request| {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        match request.path.as_str() {
            "/api/v1/setup/plan" if *polls.lock() == 0 => {
                assert_eq!(
                    body["goal"],
                    json!({ "kind": "tailscale", "hostname": "home" })
                );
                *polls.lock() += 1;
                Reply::json(plan(
                    &[
                        step("tailnet_node", "blocked", true),
                        step("address", "pending", true),
                        step("access", "pending", false),
                        account(),
                    ],
                    false,
                ))
            }
            "/api/v1/setup/advance" if *polls.lock() == 1 => {
                *polls.lock() += 1;
                Reply::json(json!({ "applied": "tailnet_node", "plan": plan(
                    &[
                        step("tailnet_node", "ready", false),
                        step("address", "pending", true),
                        step("access", "pending", false),
                        account(),
                    ],
                    false,
                ) }))
            }
            "/api/v1/setup/advance" => Reply::json(json!({ "applied": "address", "plan": plan(
                    &[
                        step("tailnet_node", "ready", false),
                        step("address", "pending", false),
                        step("access", "pending", false),
                        account(),
                    ],
                    true,
                ) })),
            "/api/v1/setup/plan" => {
                *polls.lock() += 1;
                let restarted = *polls.lock() > 3;
                let address = if restarted { "ready" } else { "pending" };
                Reply::json(plan(
                    &[
                        step("tailnet_node", "ready", false),
                        step("address", address, false),
                        step("access", address, false),
                        account(),
                    ],
                    !restarted,
                ))
            }
            "/api/v1/auth/setup-link" => Reply::bare(&json!({
                "url": "https://home.tail.ts.net/dashboard/auth#invite=secret",
                "access": { "kind": "origin" },
            })),
            path => panic!("unexpected request to {path}"),
        }
    });
    let output = run(&server, &["setup", "--tailscale", "home"]);
    let value = assert_json_success(&output);
    assert_eq!(
        value,
        json!({
            "state": "open",
            "url": "https://home.tail.ts.net/dashboard/auth#invite=secret",
            "access": { "kind": "origin" },
        })
    );
    let _ = server.finish();
}

/// `setup --no-wait` follows the move piqueld made, though the plan it read
/// named another step, and hands over the setup link that replaces the
/// earlier one, even with `--quiet`.
#[test]
fn setup_without_waiting_hands_over_the_link_of_a_move() {
    let address = json!({
        "url": "https://home.tail.ts.net",
        "onboarding_url": "https://home.tail.ts.net/dashboard/auth#invite=rotated",
        "setup_id": "id",
    });
    let restarting = plan(&[step("address", "pending", false)], true);
    let moved = json!({ "applied": "address", "address": address, "plan": restarting });
    let server = start_server(true, 4, move |request| match request.path.as_str() {
        "/api/v1/setup/plan" => {
            Reply::json(plan(&[step("private_routes", "pending", true)], false))
        }
        "/api/v1/setup/advance" => Reply::json(moved.clone()),
        path => panic!("unexpected request to {path}"),
    });
    let setup = ["setup", "--tailscale", "home", "--no-wait"];
    assert_eq!(
        assert_json_success(&run(&server, &setup)),
        json!({ "state": "waiting", "plan": restarting, "address": address })
    );
    let quiet = run_human(&server, &[&["--quiet"][..], &setup].concat());
    assert!(
        String::from_utf8_lossy(&quiet.stdout).contains("#invite=rotated"),
        "{quiet:?}"
    );
    let _ = server.finish();
}

/// `setup resume --no-wait` shows the plan at a step a person approves,
/// with the page to approve it at; a blocked step fails with the plan;
/// `setup status` shows the plan, and says setup is done once it is.
#[test]
fn setup_stops_at_approvals_and_blocked_steps() {
    let mut approval = step("tailnet_node", "pending", false);
    approval["url"] = json!("https://login.tailscale.com/a/1");
    let waiting = plan(&[approval, step("account", "pending", false)], false);
    let reply = waiting.clone();
    let server = start_server(true, 1, move |request| {
        assert_eq!(request.path, "/api/v1/setup/plan");
        assert_eq!(request.body, b"{}");
        Reply::json(reply.clone())
    });
    let output = run(&server, &["setup", "resume", "--no-wait"]);
    let value = assert_json_success(&output);
    assert_eq!(value, json!({ "state": "waiting", "plan": waiting }));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("open https://login.tailscale.com/a/1"),
        "{output:?}"
    );
    let _ = server.finish();

    let mut zone = step("dns_zone", "blocked", false);
    zone["next_step"] = json!("Store a DNS provider.");
    let blocked = plan(&[zone, step("account", "pending", false)], false);
    let reply = blocked.clone();
    let server = start_server(true, 1, move |_| Reply::json(reply.clone()));
    let output = run(&server, &["setup", "--domain", "dashboard.example.com"]);
    let error = json_error(&output);
    assert_eq!(error["code"], "conflict");
    assert_eq!(
        error["message"],
        "DNS zone: dns_zone is blocked Store a DNS provider."
    );
    assert_eq!(error["details"]["plan"], blocked);
    let _ = server.finish();

    let replies = Arc::new(Mutex::new(vec![
        Reply::status(
            "409 Conflict",
            &json!({ "code": "setup_completed", "message": "setup is done", "request_id": "r" }),
        ),
        Reply::json(blocked.clone()),
    ]));
    let server = start_server(true, 2, move |_| replies.lock().pop().expect("a reply"));
    assert_eq!(
        assert_json_success(&run(&server, &["setup", "status"])),
        blocked
    );
    assert_eq!(
        assert_json_success(&run(&server, &["setup", "status"])),
        json!({ "state": "done" })
    );
    let _ = server.finish();
}

/// `setup --open` leads the browser to the one-time link through a private
/// page, without the opener getting the link, and deletes the page once the
/// browser loaded it.
#[test]
fn setup_opens_the_link_without_passing_it_to_the_opener() {
    let link = "http://localhost:7845/dashboard/auth#invite=secret";
    let server = start_server(true, 1, move |request| {
        assert_eq!(request.path, "/api/v1/auth/setup-link");
        Reply::bare(&json!({ "url": link, "access": { "kind": "origin" } }))
    });
    let opener = Opener::new(0);
    let child = opener.spawn(server.command().args(["setup", "--open"]));
    assert_eq!(opener.opened(), link);
    let output = child.finish();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, format!("{link}\n").as_bytes());
    assert_eq!(opener.pages(), Vec::<PathBuf>::new());
    let _ = server.finish();
}

/// `setup --open` stops waiting for the browser when the opener fails, with
/// a warning, as the link it printed still works.
#[test]
fn setup_warns_when_the_opener_fails() {
    let link = "http://localhost:7845/dashboard/auth#invite=secret";
    let server = start_server(true, 1, move |_| {
        Reply::bare(&json!({ "url": link, "access": { "kind": "origin" } }))
    });
    let opener = Opener::new(3);
    let child = opener.spawn(server.command().args(["setup", "--open"]));
    let _ = opener.arguments();
    let output = child.finish();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, format!("{link}\n").as_bytes());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("failed (exit status: 3)"), "{stderr}");
    assert_eq!(opener.pages(), Vec::<PathBuf>::new());
    let _ = server.finish();
}
