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

    service.restore_dns_providers(Unreadable::Keep).await;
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

/// A named file provider replaces the stored account of its name for DNS and
/// tunnel management alike, even once the store can't be decrypted, and
/// deleting the account leaves the file's in use. An unnamed one never
/// answers a lookup.
#[tokio::test]
async fn a_named_file_provider_overrides_the_stored_account() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (service, ingress) = service(directory.path(), true).await;
    let name = |name| DnsProviderName::parse(name).expect("the name parses");
    let credentials = |token: &str| DnsCredentials::Cloudflare {
        api_token: token.into(),
    };
    let file = |token: &str, name| DnsProviderConfig {
        provider: credentials(token).into(),
        manage_records: false,
        name,
    };
    let mut config = piqueld_config::DaemonConfig::default();
    config.dns.providers = vec![file("unnamed", None), file("file", Some(name("main")))];
    let service = service.with_configuration(&config);
    for (account, token) in [("main", "stored"), ("other", "other")] {
        let request = DnsProviderRequest {
            credentials: Some(credentials(token)),
            manage_records: Some(true),
        };
        (service
            .store
            .put_dns_provider(Daemon, &name(account), request)
            .await)
            .expect("the account is stored");
    }

    service.restore_dns_providers(Unreadable::Keep).await;
    let used = ingress.dns_status().await.providers;
    assert_eq!(
        (used.iter())
            .map(|provider| (provider.name.clone(), provider.manage_records))
            .collect::<Vec<_>>(),
        [
            (None, false),
            (Some(name("main")), false),
            (Some(name("other")), true)
        ]
    );
    let lookup = async |account| {
        let found = service.dns_provider(&name(account)).await;
        found.map(|found| found.map(|config| config.provider))
    };
    let main = Some(credentials("file").into());
    assert_eq!(lookup("main").await.expect("it resolves"), main);
    assert_eq!(
        lookup("other").await.expect("it resolves"),
        Some(credentials("other").into())
    );

    let request = DnsProviderRequest {
        credentials: Some(credentials("new")),
        manage_records: None,
    };
    let refused = service
        .put_dns_provider(Daemon, &name("main"), request)
        .await;
    assert!(matches!(
        refused,
        Err(ApplicationError::IntegrationPinned(_))
    ));
    std::fs::write(directory.path().join("secrets.key"), [42; 32]).expect("lose the key");
    (service.delete_dns_provider(Daemon, &name("main")).await)
        .expect("the overridden account is deleted");
    assert_eq!(ingress.dns_status().await.providers, used);
    assert!(matches!(
        service.delete_dns_provider(Daemon, &name("main")).await,
        Err(ApplicationError::IntegrationPinned(_))
    ));

    assert_eq!(lookup("main").await.expect("it needs no key"), main);
    (lookup("other").await).expect_err("the stored account needs the lost key");
}

/// A key recovery that can't move the lost key aside says so, and still
/// takes the stored accounts it discarded out of use.
#[tokio::test]
async fn a_recovery_that_cannot_move_the_key_drops_stored_accounts() {
    use std::os::unix::fs::PermissionsExt as _;
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (service, ingress) = service(directory.path(), true).await;
    let name = DnsProviderName::parse("main").expect("the name parses");
    let request = DnsProviderRequest {
        credentials: Some(DnsCredentials::Cloudflare {
            api_token: "stored".into(),
        }),
        manage_records: None,
    };
    (service.store.put_dns_provider(Daemon, &name, request).await).expect("the account is stored");
    service.restore_dns_providers(Unreadable::Keep).await;
    assert_eq!(ingress.dns_status().await.providers.len(), 1);

    std::fs::write(directory.path().join("secrets.key"), [42; 32]).expect("the key is lost");
    let set_mode = |mode| {
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(mode))
            .expect("the directory's mode is set");
    };
    set_mode(0o500);
    let recovery = service.recover_secret_key(Daemon).await;
    set_mode(0o700);
    recovery.expect_err("the key can't be moved aside");
    assert_eq!(ingress.dns_status().await.providers, []);
}

#[tokio::test]
async fn a_recovery_drops_what_it_discarded_when_the_store_is_unreadable() {
    use crate::telemetry::{Sockets, Telemetry};
    use piqueld_core::api::{TailnetServicesRequest, TelemetryExportRequest};
    use piqueld_store::tunnel::TunnelWrite;
    use sqlx::Connection as _;
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (service, ingress) = service(directory.path(), true).await;
    let telemetry = Telemetry::new(
        &piqueld_config::TelemetryConfig::default(),
        Sockets::new(directory.path()),
    );
    let mut config = piqueld_config::DaemonConfig::default();
    config.dns.providers.push(DnsProviderConfig {
        provider: DnsCredentials::Cloudflare {
            api_token: "file".into(),
        }
        .into(),
        manage_records: true,
        name: None,
    });
    let service = service
        .with_telemetry(telemetry.expect("telemetry starts"))
        .with_configuration(&config);
    let name = DnsProviderName::parse("main").expect("the name parses");
    let account = DnsProviderRequest {
        credentials: Some(DnsCredentials::Cloudflare {
            api_token: "stored".into(),
        }),
        manage_records: None,
    };
    let collector = TelemetryExportRequest {
        endpoint: format!("unix://{}", directory.path().join("otlp").display()),
        headers: Some("authorization: Bearer token".into()),
    };
    let client = TailnetServicesRequest {
        oauth_client_id: "client".into(),
        oauth_client_secret: Some("secret".into()),
        tag: None,
    };
    let id = uuid::Uuid::now_v7();
    let tunnel = TunnelWrite::Save {
        id,
        owner: None,
        credentials: "{}",
    };
    let store = &service.store;
    (store.put_dns_provider(Daemon, &name, account).await).expect("the account is stored");
    (store.put_telemetry_export(Daemon, &collector, None).await).expect("the collector is stored");
    (store.put_tailnet_services_api(Daemon, client).await).expect("the client is stored");
    (store.write_tunnel(Daemon.into(), tunnel).await).expect("the tunnel is stored");
    let running = piqueld_config::TunnelCredentials {
        id,
        file: "{}".to_owned().into(),
    };
    ingress.select_tunnel(Some(running.into())).await;
    service.restore_dns_providers(Unreadable::Keep).await;
    service.apply_telemetry_export(Unreadable::Keep).await;
    service
        .apply_tailnet_services(Unreadable::Keep, false)
        .await;
    let in_use = async || {
        (
            (ingress.dns_status().await.providers.into_iter())
                .map(|provider| provider.name)
                .collect::<Vec<_>>(),
            service.telemetry().destinations().len(),
            ingress.tailnet_services_status().is_some(),
            ingress
                .tunnel()
                .map(|tunnel| tunnel.credentials().is_some()),
        )
    };
    assert_eq!(
        in_use().await,
        (vec![None, Some(name)], 1, true, Some(true))
    );

    let url = format!("sqlite://{}", directory.path().join("db").display());
    let mut db = (sqlx::SqliteConnection::connect(&url).await).expect("the database opens");
    let damage = "CREATE TRIGGER a AFTER DELETE ON dns_providers BEGIN INSERT INTO dns_providers VALUES('a','a','cloudflare',NULL,0,x'',x'',0,0); END;
        CREATE TRIGGER b AFTER DELETE ON telemetry_export BEGIN INSERT INTO telemetry_export VALUES(1,'a',NULL,NULL,0,0); END;
        CREATE TRIGGER c AFTER DELETE ON tailnet_services_api BEGIN INSERT INTO tailnet_services_api VALUES(1,'a',NULL,x'',x'',0,0); END;
        CREATE TRIGGER d AFTER UPDATE ON cloudflare_tunnel BEGIN UPDATE cloudflare_tunnel SET tunnel_id='a'; END;";
    (sqlx::raw_sql(damage).execute(&mut db).await).expect("the triggers are created");
    std::fs::write(directory.path().join("secrets.key"), [42; 32]).expect("the key is lost");
    (service.recover_secret_key(Daemon).await).expect("the key is recovered");
    assert_eq!(in_use().await, (vec![None], 0, false, Some(false)));
}

/// Forgetting the stored connector beneath a file pin leaves the pinned one
/// selected, and is the only change allowed.
#[tokio::test]
async fn an_overridden_tunnel_is_forgotten_beneath_the_pin() {
    use piqueld_core::api::{PublicIngressStatus, TunnelChange, TunnelOwner};
    use piqueld_store::tunnel::TunnelWrite;
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (service, ingress) = service(directory.path(), true).await;
    let pinned = piqueld_config::TunnelCredentials {
        id: uuid::Uuid::now_v7(),
        file: "{}".to_owned().into(),
    };
    ingress.select_tunnel(Some(pinned.clone().into())).await;
    let selected = service.ingress_status().await.status.public;
    assert!(matches!(
        &selected,
        PublicIngressStatus::Tunnel { id, .. } if *id == pinned.id.to_string()
    ));
    let mut config = piqueld_config::DaemonConfig::default();
    config.ingress.tunnel = piqueld_config::TunnelConfig::Configured(pinned.clone());
    let service = service.with_configuration(&config);
    let id = uuid::Uuid::now_v7();
    let owner = TunnelOwner {
        provider: DnsProviderName::parse("main").expect("the name parses"),
        account_id: "a".repeat(32),
        name: "piqueld".into(),
    };
    let saved = TunnelWrite::Save {
        id,
        owner: Some(&owner),
        credentials: "{}",
    };
    (service.store.write_tunnel(Daemon.into(), saved).await).expect("the tunnel is stored");

    let id = id.to_string();
    let state = service.tunnel_state().await.expect("the state reads");
    assert_eq!(
        (
            state.tunnel.map(|tunnel| tunnel.id),
            state.overridden.map(|tunnel| tunnel.id)
        ),
        (Some(pinned.id.to_string()), Some(id.clone()))
    );
    for change in [
        TunnelChange::Delete { id: id.clone() },
        TunnelChange::Connect { id: id.clone() },
        TunnelChange::Ports { id: id.clone() },
        TunnelChange::Forget {
            id: pinned.id.to_string(),
        },
    ] {
        assert!(matches!(
            service.change_tunnel(Daemon.into(), change).await,
            Err(ApplicationError::IntegrationPinned(_))
        ));
    }
    let state = (service
        .change_tunnel(Daemon.into(), TunnelChange::Forget { id })
        .await)
        .expect("the saved tunnel is forgotten");
    assert_eq!(state.overridden, None);
    assert_eq!(
        state.tunnel.map(|tunnel| tunnel.id),
        Some(pinned.id.to_string())
    );
    assert!(service.store.tunnel().await.expect("it reads").is_none());
    assert_eq!(service.ingress_status().await.public, selected);
}

/// A stored account claiming a file provider's zone blocks the dashboard's
/// zone step until setup deletes it, which leaves the file provider in use.
#[tokio::test]
async fn setup_repairs_a_zone_two_providers_claim() {
    use piqueld_config::dns::provider::{DnsProvider, test_provider::TestProvider};
    use piqueld_core::api::{CheckState, SetupGoal, SetupStepId};

    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (service, ingress) = service(directory.path(), true).await;
    let provider =
        || DnsProviderConfig::from(DnsProvider::Test(TestProvider::new(&["example.com"])));
    let mut config = piqueld_config::DaemonConfig::default();
    config.dns.providers.push(provider());
    let service = service.with_configuration(&config);
    let name = DnsProviderName::parse("main").expect("the name parses");
    let request = DnsProviderRequest {
        credentials: Some(DnsCredentials::Cloudflare {
            api_token: "stored".into(),
        }),
        manage_records: None,
    };
    (service.store.put_dns_provider(Daemon, &name, request).await).expect("the account is stored");
    let duplicate = DnsProviderConfig {
        name: Some(name.clone()),
        ..provider()
    };
    ingress.replace_dns(vec![provider(), duplicate], None).await;
    service.refresh_dns().await;
    let zone_step = async || {
        let goal = SetupGoal::Domain {
            hostname: "dashboard.example.com"
                .parse()
                .expect("the hostname parses"),
        };
        let plan = service.setup_plan(Some(goal)).await.expect("the plan");
        (plan.steps.into_iter())
            .find(|step| step.id == SetupStepId::DnsZone)
            .expect("the zone step")
            .state
    };

    assert_eq!(zone_step().await, CheckState::Blocked);
    let status = service.setup_status().await.expect("the status");
    let [file, stored] = status.dns_checks.as_slice() else {
        panic!("expected both checks, got {:?}", status.dns_checks);
    };
    assert_eq!((&file.name, &stored.name), (&None, &Some(name.clone())));
    assert!(!stored.healthy, "{}", stored.message);

    (service
        .delete_dns_provider(crate::api::Actor::Setup, &name)
        .await)
        .expect("the account is deleted");
    service.refresh_dns().await;
    assert_eq!(zone_step().await, CheckState::Ready);
}

/// Setup turns private routes on without opening public ones. A failed check
/// of the zone's provider, whose old zones stay in use, then keeps setup from
/// moving the dashboard until a check succeeds, but blocks nothing once the
/// dashboard is there.
#[tokio::test]
async fn setup_moves_to_a_domain_only_after_its_provider_passes_a_check() {
    use piqueld_config::dns::{
        ZoneError,
        provider::{
            DnsProvider,
            test_provider::{Outage, TestProvider},
        },
    };
    use piqueld_core::api::{
        CheckState, DashboardAddress, PublicTraffic, SetupGoal, SetupStep, SetupStepId,
    };

    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (service, ingress) = service(directory.path(), false).await;
    let test = TestProvider::new(&["example.com"]);
    let provider = DnsProviderConfig::from(DnsProvider::Test(test.clone()));
    let mut config = piqueld_config::DaemonConfig::default();
    config.dns.providers.push(provider.clone());
    let service = service
        .with_configuration(&config)
        .with_public_url("http://localhost:7845");
    let auth =
        crate::auth::Auth::new(&service.store, "http://localhost:7845").expect("auth builds");
    (auth
        .prepare_setup(&directory.path().join("setup-link"))
        .await)
        .expect("setup opens");
    ingress.replace_dns(vec![provider], None).await;
    service.refresh_dns().await;

    let hostname = piqueld_core::manifest::Hostname::parse("dashboard.example.com")
        .expect("the hostname parses");
    let goal = SetupGoal::Domain {
        hostname: hostname.clone(),
    };
    let advanced = service
        .advance_setup(Daemon.into(), &auth, Some(goal.clone()))
        .await
        .expect("private routes turn on");
    assert_eq!(advanced.applied, Some(SetupStepId::PrivateRoutes));
    let routes = service.setup_routes().await.expect("the routes read");
    assert!(routes.private.enabled && !routes.public.enabled);
    assert_eq!(routes.mode, PublicTraffic::Off);
    ingress.serve_private().await;
    test.fail(Some(Outage::All));
    service.refresh_dns().await;

    let zone_step = async |service: &ApplicationService| -> SetupStep {
        let plan = (service.setup_plan(Some(goal.clone())).await).expect("the plan");
        (plan.steps.into_iter())
            .find(|step| step.id == SetupStepId::DnsZone)
            .expect("the zone step")
    };
    let step = zone_step(&service).await;
    assert_eq!(step.state, CheckState::Blocked);
    assert!(
        step.message.contains("provider unavailable"),
        "{}",
        step.message
    );
    let advanced = service
        .advance_setup(Daemon.into(), &auth, Some(goal.clone()))
        .await
        .expect("nothing to take");
    assert_eq!(advanced.applied, None);
    let apply = async || {
        let address = DashboardAddress::Custom {
            hostname: hostname.clone(),
        };
        service
            .apply_setup_address(Daemon.into(), &auth, address)
            .await
    };
    assert!(matches!(
        apply().await,
        Err(ApplicationError::DashboardZone(
            ZoneError::CheckFailed { .. }
        ))
    ));
    assert!(!service.restart_requested());

    config.ingress.private.dashboard_hostname = Some(hostname.clone());
    let moved = (service.clone())
        .with_configuration(&config)
        .with_public_url("https://dashboard.example.com");
    assert_eq!(zone_step(&moved).await.state, CheckState::Ready);

    test.fail(None);
    service.refresh_dns().await;
    assert_eq!(zone_step(&service).await.state, CheckState::Ready);
    let moved = apply().await.expect("the dashboard moves");
    assert_eq!(moved.url, format!("https://{hostname}"));
}
