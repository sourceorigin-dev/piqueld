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

/// `setup mcp` answers an agent with the plan and what to do next, keeping
/// the approval link out and sending the person to the CLI for it, and says
/// setup is done once the first account exists.
#[test]
fn setup_mcp_hands_approvals_to_the_person_and_closes_with_setup() {
    let login = "https://login.tailscale.com/a/secret";
    let mut approval = step("tailnet_node", "pending", false);
    approval["url"] = json!(login);
    let waiting = plan(&[approval, step("account", "pending", false)], false);
    let replies = Arc::new(Mutex::new(vec![
        Reply::status(
            "409 Conflict",
            &json!({ "code": "setup_completed", "message": "setup is done", "request_id": "r" }),
        ),
        Reply::json(waiting.clone()),
        Reply::json(waiting),
    ]));
    let server = start_server(true, 3, move |_| replies.lock().pop().expect("a reply"));
    let mut child = server
        .command()
        .args(["setup", "mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("piquelctl process");
    let mut stdin = child.stdin.take().expect("child stdin");
    let mut stdout = BufReader::new(child.stdout.take().expect("child stdout"));
    let mut exchange = |message: Value| {
        writeln!(stdin, "{message}").expect("the request is sent");
        if message.get("id").is_none() {
            return Value::Null;
        }
        let mut line = String::new();
        stdout.read_line(&mut line).expect("a response line");
        assert!(!line.contains(login), "{line}");
        serde_json::from_str::<Value>(&line).expect("a JSON-RPC response")["result"].clone()
    };
    exchange(
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        }}),
    );
    exchange(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let call = |id, name: &str| {
        json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {
            "name": name, "arguments": {"goal": {"kind": "tailscale", "hostname": "home"}},
        }})
    };
    let open = exchange(call(2, "setup_plan"))["structuredContent"].clone();
    assert_eq!(open["state"], "open");
    assert_eq!(
        open["action"],
        json!({"kind": "wait", "step": "tailnet_node"})
    );
    let guidance = open["guidance"].as_str().unwrap_or_default();
    assert!(
        guidance.contains("sudo piquelctl setup status --tailscale home"),
        "{guidance}"
    );
    let done = exchange(call(3, "setup_advance"))["structuredContent"].clone();
    assert_eq!(done["state"], "done");
    drop(stdin);
    let output = child.wait_with_output().expect("piquelctl exits");
    assert!(output.status.success(), "{output:?}");
    let _ = server.finish();

    let server = start_server(true, 1, |_| {
        Reply::status(
            "409 Conflict",
            &json!({ "code": "setup_completed", "message": "setup is done", "request_id": "r" }),
        )
    });
    let error = json_error(&run(&server, &["setup", "mcp"]));
    assert_eq!(error["code"], "conflict");
    let _ = server.finish();
}
