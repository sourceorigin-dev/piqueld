use super::{
    ApplicationService,
    sync::tests::{Fixture, OLD},
};
use futures_util::FutureExt as _;
use piqueld_store::{Actor, Mutation};
use std::{sync::Arc, time::Duration};
use tokio::{net::UnixListener, sync::Notify};

/// Stopping an environment wakes the reconciler even when the client
/// disconnects while the gateway is withdrawing its routes.
#[tokio::test]
async fn a_stop_wakes_the_reconciler_after_its_client_disconnects() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (mut service, _) = super::dns::tests::service(directory.path(), false).await;
    let application = Fixture::save(&service, "notes", "{mode='webhook'}").await;
    let environments = service.store.environments(&application).await;
    let id = environments.expect("the environments load")[0].id.clone();
    service.store.deployed_at(&id, OLD).await;

    let socket = directory.path().join("docker.sock");
    std::fs::remove_file(&socket).expect("the unserved socket is removed");
    let engine = UnixListener::bind(&socket).expect("the socket binds");
    let wake = Arc::new(Notify::new());
    let docker =
        Arc::new(piqueld_docker::BollardDocker::connect(&socket).expect("the client builds"));
    service.runtime = crate::reconcile::Controller::new(
        docker,
        Arc::clone(&service.store),
        Arc::clone(&service.sources),
    )
    .runtime(Arc::clone(&wake));

    let gateway = tokio::select! {
        response = service.accept(Actor::Daemon, Mutation::Stop { id }, None, true, None) => {
            panic!("answered before the gateway did: {response:?}")
        }
        connection = engine.accept() => connection.expect("the gateway is asked"),
    };
    drop((gateway, engine));
    tokio::time::timeout(Duration::from_secs(60), wake.notified())
        .await
        .expect("the reconciler is woken");
}

#[tokio::test]
async fn shutdown_waits_for_a_change_whose_client_disconnected() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let store = piqueld_store::Store::open_unsynced(directory.path().join("db")).await;
    let store = Arc::new(store.expect("the store opens"));
    let service = ApplicationService::unconnected(store, directory.path()).await;
    let answer = Arc::new(Notify::new());
    let change = {
        let answer = Arc::clone(&answer);
        |_| async move { answer.notified().await }
    };
    let started = service.clone().finish("test change", change);
    assert!(started.now_or_never().is_none());

    let finished = service.close_changes();
    tokio::pin!(finished);
    assert!(finished.as_mut().now_or_never().is_none());
    let late = service.clone().finish("late change", async |_| ());
    assert_eq!(late.await, None);
    answer.notify_one();
    finished.await;
}
