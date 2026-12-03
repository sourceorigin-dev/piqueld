use super::*;

#[test]
fn an_endpoint_is_a_tcp_host_and_port() {
    for (endpoint, address) in [
        (
            "tcp://build.example.ts.net:1234",
            "build.example.ts.net:1234",
        ),
        ("tcp://100.64.0.1:1234/", "100.64.0.1:1234"),
        ("tcp://[fd7a::1]:1234", "[fd7a::1]:1234"),
    ] {
        let parsed = TcpEndpoint::try_from(endpoint.to_owned()).expect("the endpoint is valid");
        assert_eq!(parsed.address(), address);
    }
    for invalid in [
        "tcp://build.example.ts.net",
        "ssh://build.example.ts.net:22",
        "tcp://user@build.example:1234",
        "tcp://build.example:1234/buildkit",
        "tcp://fd7a::1:1234",
        "tcp://:1234",
    ] {
        assert!(
            TcpEndpoint::try_from(invalid.to_owned()).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn only_machines_other_than_the_host_take_an_endpoint() {
    let settings = |docker: Option<&str>| MachineSettings {
        docker: docker.map(|docker| TcpEndpoint::try_from(docker.to_owned()).expect("valid")),
        previews: None,
        priority: 0,
        state: MachineState::Active,
        alert: true,
    };
    let worker = MachineName::parse("nixosbtw").expect("valid");
    settings(None)
        .check(&MachineName::host())
        .expect("the host takes no endpoint");
    settings(Some("tcp://w:2375"))
        .check(&worker)
        .expect("a machine takes an endpoint");
    assert!(matches!(
        settings(Some("tcp://w:2375")).check(&MachineName::host()),
        Err(MachineError::HostEndpoint)
    ));
    assert!(matches!(
        settings(None).check(&worker),
        Err(MachineError::MissingEndpoint)
    ));
}

#[test]
fn new_machines_alert_and_are_active() {
    let settings: MachineSettings =
        serde_json::from_str(r#"{"docker":"tcp://w:2375"}"#).expect("valid");
    assert!(settings.alert);
    assert_eq!(settings.state, MachineState::Active);
    assert_eq!(
        MachineName::labelled(&BTreeMap::from([(NODE_LABEL.to_owned(), "w".to_owned())])),
        MachineName::parse("w").ok()
    );
}
