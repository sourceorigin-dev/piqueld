use super::*;
use crate::api::Actor::Daemon;
use crate::ingress::Ingress;
use piqueld_store::Store;
use std::{path::Path, sync::Arc};

/// A service with an ingress, turned on when `enabled`, over an empty store
/// in `directory` and a Docker socket nobody serves.
pub(in crate::api::service) async fn service(
    directory: &Path,
    enabled: bool,
) -> (ApplicationService, Arc<Ingress>) {
    let store =
        Arc::new((Store::open_unsynced(directory.join("db")).await).expect("the store opens"));
    let socket = directory.join("docker.sock");
    drop(tokio::net::UnixListener::bind(&socket).expect("the socket binds"));
    let ingress = Arc::new(
        Ingress::new(enabled, &socket, directory, Arc::clone(&store)).expect("the value is valid"),
    );
    let docker =
        Arc::new(piqueld_docker::BollardDocker::connect(&socket).expect("the client builds"));
    let sources = Arc::new(
        (crate::git::Sources::open(directory, Arc::clone(&store)).await).expect("the sources open"),
    );
    let controller =
        crate::reconcile::Controller::new(docker, Arc::clone(&store), Arc::clone(&sources));
    let service = ApplicationService::new(store, controller.runtime(Arc::default()), sources)
        .expect("the service starts")
        .with_ingress(Arc::clone(&ingress));
    (service, ingress)
}

/// Stored accounts reach the running ingress, unless the configuration
/// file pins the providers.
#[tokio::test]
async fn stored_accounts_reach_the_ingress_unless_pinned() {
    let name = DnsProviderName::parse("main").expect("the name parses");
    for pinned in [false, true] {
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let (mut service, ingress) = service(directory.path(), true).await;
        service.dns = service.dns.pinned_by(pinned.then_some(()));
        let request = DnsProviderRequest {
            credentials: Some(DnsCredentials::Cloudflare {
                api_token: "token".into(),
            }),
            manage_records: None,
        };
        (service.store.put_dns_provider(Daemon, &name, request).await)
            .expect("the account is stored");

        service.apply_dns_providers(None).await;

        let used: Vec<_> = (ingress.dns_status().await.providers.into_iter())
            .map(|provider| provider.name)
            .collect();
        let expected = if pinned {
            vec![]
        } else {
            vec![Some(name.clone())]
        };
        assert_eq!(used, expected, "pinned: {pinned}");
    }
}
