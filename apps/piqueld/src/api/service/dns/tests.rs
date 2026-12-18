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

/// Reloading and removing stored accounts keeps the file provider in use.
#[tokio::test]
async fn stored_accounts_join_file_providers_at_the_ingress() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (service, ingress) = service(directory.path(), true).await;
    let mut config = piqueld_config::DaemonConfig::default();
    config.dns.providers.push(DnsProviderConfig {
        provider: DnsCredentials::Cloudflare {
            api_token: "file".into(),
        }
        .into(),
        manage_records: true,
        name: None,
    });
    let service = service.with_configuration(&config);
    let name = DnsProviderName::parse("main").expect("the name parses");
    let request = DnsProviderRequest {
        credentials: Some(DnsCredentials::Cloudflare {
            api_token: "stored".into(),
        }),
        manage_records: None,
    };
    (service.store.put_dns_provider(Daemon, &name, request).await).expect("the account is stored");

    service.apply_dns_providers(None).await;
    let providers = ingress.dns_status().await.providers;
    let [file, stored] = providers.as_slice() else {
        panic!("expected both providers, got {providers:?}");
    };
    assert!(file.name.is_none() && file.manage_records);
    assert_eq!(stored.name.as_ref(), Some(&name));

    service
        .delete_dns_provider(Daemon, &name)
        .await
        .expect("the account is deleted");
    assert_eq!(
        ingress.dns_status().await.providers,
        std::slice::from_ref(file)
    );
}
