use super::*;
use crate::api::Actor::Daemon;
use crate::telemetry::Sockets;
use piqueld_core::api::SettingSource;

#[tokio::test]
async fn a_saved_collector_is_exported_to_until_removed() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (service, _) = super::super::super::dns::tests::service(directory.path(), false).await;
    let telemetry = Telemetry::new(
        &piqueld_config::TelemetryConfig::default(),
        Sockets::new(directory.path()),
    )
    .expect("telemetry starts");
    let service = service.with_telemetry(telemetry);
    let endpoint = format!("unix://{}", directory.path().join("otlp.sock").display());
    let save = async |headers: Option<&str>| {
        let request = TelemetryExportRequest {
            endpoint: endpoint.clone(),
            headers: headers.map(str::to_owned),
        };
        let saved = service
            .store
            .telemetry_export_credentials()
            .await
            .expect("read saved collector");
        (service
            .store
            .put_telemetry_export(Daemon, &request, saved.as_ref())
            .await)
            .expect("the collector is saved");
        (service.store.telemetry_export().await)
            .expect("the collector reads")
            .map(|(_, headers)| headers)
    };
    assert_eq!(save(Some("authorization: Bearer token")).await, Some(true));
    assert_eq!(save(None).await, Some(true), "omitted headers are kept");
    let tested = service
        .store
        .telemetry_export_credentials()
        .await
        .expect("read tested collector");
    save(Some("authorization: Bearer rotated")).await;
    let keep = TelemetryExportRequest {
        endpoint: endpoint.clone(),
        headers: None,
    };
    assert!(matches!(
        service
            .store
            .put_telemetry_export(Daemon, &keep, tested.as_ref())
            .await,
        Err(StoreError::TelemetryHeadersChanged)
    ));
    assert_eq!(
        save(Some("")).await,
        Some(false),
        "empty headers are removed"
    );
    save(Some("authorization: Bearer token")).await;

    service.apply_telemetry_export(Unreadable::Discard).await;
    let collector = |service: &ApplicationService| {
        service
            .telemetry()
            .destinations()
            .into_iter()
            .map(|destination| (destination.endpoint, destination.headers))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        collector(&service),
        [(endpoint.clone(), Some("saved".to_owned()))]
    );

    let refused = TelemetryExportRequest {
        endpoint: format!("unix://{}", directory.path().join("absent.sock").display()),
        headers: None,
    };
    let error = service
        .put_telemetry_export(Daemon, refused.clone())
        .await
        .expect_err("saved headers cannot follow an endpoint change");
    assert!(
        matches!(error, ApplicationError::TelemetryExportInvalid(_)),
        "{error:?}"
    );
    let refused = TelemetryExportRequest {
        headers: Some(String::new()),
        ..refused
    };
    let error = (service.put_telemetry_export(Daemon, refused).await)
        .expect_err("nothing listens on the socket");
    assert!(
        matches!(error, ApplicationError::TelemetryExportCheck(_)),
        "{error:?}"
    );
    let export = service.telemetry_export().await.expect("the export reads");
    assert_eq!(
        (export.endpoint, export.headers, export.source),
        (Some(endpoint.clone()), true, SettingSource::Changed)
    );

    (service.delete_telemetry_export(Daemon).await).expect("the collector is removed");
    assert_eq!(collector(&service), Vec::<(String, Option<String>)>::new());
    save(Some("authorization: Bearer token")).await;
    std::fs::write(directory.path().join("secrets.key"), [42; 32]).expect("replace test key");
    let service = service.with_telemetry(
        Telemetry::new(
            &piqueld_config::TelemetryConfig::default(),
            Sockets::new(directory.path()),
        )
        .expect("restart telemetry"),
    );
    service.apply_telemetry_export(Unreadable::Discard).await;
    assert!(
        service
            .telemetry_export()
            .await
            .expect("read saved endpoint")
            .unavailable
    );
    assert_eq!(
        service.telemetry_check().await.state,
        Some(piqueld_core::api::CheckState::Degraded)
    );
}

#[tokio::test]
async fn the_configured_endpoint_refuses_changes_through_the_api() {
    let directory = tempfile::tempdir().expect("the temp dir is created");
    let (service, _) = super::super::super::dns::tests::service(directory.path(), false).await;
    let mut config = piqueld_config::DaemonConfig::default();
    config.telemetry.endpoint = Some(
        OtlpEndpoint::try_from("http://collector:4317".to_owned()).expect("the endpoint parses"),
    );
    let service = service.with_configuration(&config);
    let request = TelemetryExportRequest {
        endpoint: "http://other:4317".to_owned(),
        headers: None,
    };
    let error = (service.put_telemetry_export(Daemon, request.clone()).await)
        .expect_err("the file pins the collector");
    assert!(
        matches!(error, ApplicationError::IntegrationPinned(_)),
        "{error:?}"
    );
    (service
        .store
        .put_telemetry_export(Daemon, &request, None)
        .await)
        .expect("the collector is saved");
    let export = service.telemetry_export().await.expect("the export reads");
    assert_eq!(
        (export.endpoint.as_deref(), export.source, export.stored),
        (
            Some("http://collector:4317"),
            SettingSource::Configured,
            true
        )
    );
}
