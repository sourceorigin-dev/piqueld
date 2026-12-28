use crate::Actor::Daemon;
use crate::{Store, StoreError};
use piqueld_core::machines::{
    EngineEndpoint, Machine, MachineError, MachineName, MachineSettings, MachineState,
    PreviewCapacity,
};

fn worker(priority: u16) -> Machine {
    Machine {
        name: MachineName::parse("nixosbtw").expect("valid"),
        settings: MachineSettings {
            docker: Some(
                EngineEndpoint::try_from("tcp://nixosbtw:2375".to_owned()).expect("valid"),
            ),
            previews: Some(PreviewCapacity {
                cpu_millis: Some(4000),
                memory_bytes: None,
                previews: Some(5),
            }),
            priority,
            state: MachineState::Active,
            alert: false,
        },
    }
}

#[tokio::test]
async fn machines_round_trip_and_the_host_takes_no_endpoint() {
    let (_temp, store) = Store::temporary().await;
    assert_eq!(store.machines().await.expect("read"), []);

    store.put_machine(Daemon, &worker(10)).await.expect("added");
    store
        .put_machine(Daemon, &worker(20))
        .await
        .expect("changed");
    assert_eq!(store.machines().await.expect("read"), [worker(20)]);

    let mut host = worker(1);
    host.name = MachineName::host();
    assert!(matches!(
        store.put_machine(Daemon, &host).await,
        Err(StoreError::Machine(MachineError::HostEndpoint))
    ));

    let name = worker(0).name;
    store.delete_machine(Daemon, &name).await.expect("removed");
    assert!(matches!(
        store.delete_machine(Daemon, &name).await,
        Err(StoreError::NotFound)
    ));
}
