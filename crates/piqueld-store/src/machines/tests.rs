use crate::Actor::Daemon;
use crate::Store;
use piqueld_core::machines::{
    MachineError, MachineName, MachineSettings, MachineState, PreviewCapacity, TcpEndpoint,
};

fn worker(priority: u16) -> MachineSettings {
    MachineSettings {
        docker: Some(TcpEndpoint::try_from("tcp://nixosbtw:2375".to_owned()).expect("valid")),
        previews: Some(PreviewCapacity {
            cpu_millis: Some(4000),
            memory_bytes: None,
            previews: Some(5),
        }),
        priority,
        state: MachineState::Active,
        alert: false,
    }
}

#[tokio::test]
async fn machines_apply_at_once_and_survive_a_restart() {
    let (temp, store) = Store::temporary().await;
    let host = store.machines();
    assert_eq!(host.len(), 1);
    assert!(host[0].name.is_host() && host[0].settings.previews.is_some());

    let name = MachineName::parse("nixosbtw").expect("valid");
    let changes = store.machine_changes();
    let added = store
        .put_machine(Daemon, &name, worker(10))
        .await
        .expect("added");
    assert_eq!(added.settings, worker(10));
    assert!(changes.has_changed().expect("open"));
    store
        .put_machine(Daemon, &name, worker(20))
        .await
        .expect("changed");

    drop(store);
    let reopened = Store::open_unsynced(temp.path().join("db"))
        .await
        .expect("the store reopens");
    let machines = reopened.machines();
    assert_eq!(machines.len(), 2);
    assert_eq!(
        machines
            .iter()
            .find(|machine| machine.name == name)
            .map(|machine| machine.settings.priority),
        Some(20)
    );

    reopened
        .remove_machine(Daemon, &name)
        .await
        .expect("removed");
    assert_eq!(reopened.machines().len(), 1);
    assert!(matches!(
        reopened.remove_machine(Daemon, &MachineName::host()).await,
        Err(crate::StoreError::Machine(MachineError::RemoveHost))
    ));
    assert!(matches!(
        reopened
            .put_machine(Daemon, &MachineName::host(), worker(1))
            .await,
        Err(crate::StoreError::Machine(MachineError::HostEndpoint))
    ));
}
