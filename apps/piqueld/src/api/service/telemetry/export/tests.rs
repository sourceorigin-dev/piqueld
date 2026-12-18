use super::*;
use crate::api::Actor::Daemon;
use crate::telemetry::Sockets;
use piqueld_core::api::SettingSource;

/// A saved collector is exported to with its headers, keeps them until
/// they are replaced or removed, survives a refused change, and stops
/// once removed.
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
        (service.store.put_telemetry_export(Daemon, &request).await)
            .expect("the collector is saved");
        (service.store.telemetry_export().await)
            .expect("the collector reads")
            .map(|(_, headers)| headers)
    };
    assert_eq!(save(Some("authorization: Bearer token")).await, Some(true));
    assert_eq!(save(None).await, Some(true), "omitted headers are kept");
    assert_eq!(
        save(Some("")).await,
        Some(false),
        "empty headers are removed"
    );
    save(Some("authorization: Bearer token")).await;

    service.apply_telemetry_export().await;
    let collector = |service: &ApplicationService| {
        (service.telemetry().status().destinations)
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
    let error = (service.put_telemetry_export(Daemon, refused).await)
        .expect_err("nothing listens on the socket");
    assert!(
        matches!(error, ApplicationError::TelemetryExportCheck(_)),
        "{error:?}"
    );
    let export = service.telemetry_export().await.expect("the export reads");
    assert_eq!(
        (export.endpoint, export.headers, export.source),
        (Some(endpoint), true, SettingSource::Changed)
    );

    (service.delete_telemetry_export(Daemon).await).expect("the collector is removed");
    assert_eq!(collector(&service), Vec::<(String, Option<String>)>::new());
}

/// `[telemetry] endpoint` pins the collector: changes through the API
/// are refused, and a saved one is left unused.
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
    (service.store.put_telemetry_export(Daemon, &request).await).expect("the collector is saved");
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
