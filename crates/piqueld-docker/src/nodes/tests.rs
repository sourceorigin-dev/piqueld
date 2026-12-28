use super::*;
use bollard::models::{ManagerStatus, NodeDescription, NodeSpec};

fn node(id: &str, role: NodeSpecRoleEnum, name: Option<&str>) -> Node {
    Node {
        id: Some(id.into()),
        spec: Some(NodeSpec {
            role: Some(role),
            availability: Some(NodeSpecAvailabilityEnum::ACTIVE),
            labels: name.map(|name| [(NODE_LABEL.to_owned(), name.to_owned())].into()),
            ..Default::default()
        }),
        description: Some(NodeDescription {
            hostname: Some(format!("host-{id}")),
            ..Default::default()
        }),
        status: Some(bollard::models::NodeStatus {
            state: Some(bollard::models::NodeState::READY),
            ..Default::default()
        }),
        manager_status: (role == NodeSpecRoleEnum::MANAGER).then(|| ManagerStatus {
            reachability: Some(Reachability::REACHABLE),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn endpoint() -> EngineEndpoint {
    EngineEndpoint::try_from("tcp://nixosbtw:2375".to_owned()).expect("valid")
}

#[test]
fn only_named_machines_join_this_manager() {
    let nodes = Nodes::new(Some("100.64.0.1".parse().expect("valid")));
    nodes.set_machines([(MachineName::parse("nixosbtw").expect("valid"), endpoint())]);
    let manager = node("own", NodeSpecRoleEnum::MANAGER, None);
    let worker = |id, name| node(id, NodeSpecRoleEnum::WORKER, name);
    nodes
        .check("own", std::slice::from_ref(&manager))
        .expect("the manager alone is supported");
    let mut down = worker("w1", Some("nixosbtw"));
    down.status.as_mut().expect("status").state = Some(bollard::models::NodeState::DOWN);
    nodes
        .check("own", &[manager.clone(), down])
        .expect("a machine that is down is supported");
    for (others, reason) in [
        (vec![worker("w1", None)], "no machine"),
        (vec![worker("w1", Some("other"))], "no machine"),
        (
            vec![
                worker("w1", Some("nixosbtw")),
                worker("w2", Some("nixosbtw")),
            ],
            "are both nixosbtw",
        ),
        (
            vec![node("m2", NodeSpecRoleEnum::MANAGER, None)],
            "another manager",
        ),
    ] {
        let all = [vec![manager.clone()], others].concat();
        assert!(
            nodes
                .check("own", &all)
                .expect_err("the topology is unsupported")
                .contains(reason),
            "{reason}"
        );
    }
    assert!(nodes.check("own", &[worker("own", None)]).is_err());
    assert!(nodes.check("own", &[]).is_err());
    nodes.set_machines([]);
    assert!(
        nodes
            .check("own", &[manager, worker("w1", Some("nixosbtw"))])
            .is_err()
    );
}

#[test]
fn a_machine_keeps_its_connection_while_its_endpoint_stays() {
    let nodes = Nodes::default();
    let name = MachineName::parse("nixosbtw").expect("valid");
    nodes.set_machines([(name.clone(), endpoint())]);
    let first = nodes.machines()[0].1.docker.clone();
    nodes.set_machines([(name.clone(), endpoint())]);
    assert!(std::sync::Arc::ptr_eq(
        &first,
        &nodes.machines()[0].1.docker
    ));
    let moved = EngineEndpoint::try_from("tcp://nixosbtw:2376".to_owned()).expect("valid");
    nodes.set_machines([(name, moved)]);
    assert!(!std::sync::Arc::ptr_eq(
        &first,
        &nodes.machines()[0].1.docker
    ));
}

#[test]
fn a_swarm_initializes_on_its_address_or_loopback() {
    let loopback = Nodes::default().init_request();
    assert_eq!(loopback.listen_addr.as_deref(), Some("127.0.0.1:2377"));
    assert_eq!(loopback.advertise_addr.as_deref(), Some("127.0.0.1"));
    assert_eq!(loopback.data_path_addr, None);
    let tailnet = Nodes::new(Some("100.64.0.1".parse().expect("valid"))).init_request();
    assert_eq!(tailnet.listen_addr.as_deref(), Some("100.64.0.1:2377"));
    assert_eq!(tailnet.advertise_addr.as_deref(), Some("100.64.0.1"));
    assert_eq!(tailnet.data_path_addr.as_deref(), Some("100.64.0.1"));
}
