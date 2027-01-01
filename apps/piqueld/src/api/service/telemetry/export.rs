//! The collector the daemon exports its own telemetry to: the
//! `[telemetry]` endpoint, or one saved through the API.
use super::super::{ApplicationError, ApplicationService, Author, integration::Unreadable};
use crate::telemetry::Telemetry;
use piqueld_config::{Credential, Headers, OtlpEndpoint};
use piqueld_core::api::{TelemetryExport, TelemetryExportRequest};
use piqueld_store::{StoreError, StoredTelemetryExport};

impl ApplicationService {
    /// The selected collector, where it comes from and whether it loaded.
    ///
    /// # Errors
    /// Returns storage failures.
    pub async fn telemetry_export(&self) -> Result<TelemetryExport, ApplicationError> {
        let stored = self.store.telemetry_export().await?;
        let in_use = match self.telemetry_export.pin() {
            Some(config) => (config.endpoint.as_ref())
                .map(|endpoint| (endpoint.to_string(), config.headers.is_some())),
            None => stored.clone(),
        };
        Ok(TelemetryExport {
            unavailable: !self.telemetry_export.is_pinned()
                && stored.is_some()
                && self.telemetry.collector().is_none(),
            headers: in_use.as_ref().is_some_and(|(_, headers)| *headers),
            endpoint: in_use.map(|(endpoint, _)| endpoint),
            source: self.telemetry_export.source(stored.is_some()),
            stored: stored.is_some(),
        })
    }

    /// Saves the collector `request` names after a test export to it
    /// succeeds, then exports there at once. Omitted headers keep the saved
    /// ones for the same endpoint. Blank headers remove them.
    ///
    /// # Errors
    /// [`ApplicationError::IntegrationPinned`] while `[telemetry] endpoint`
    /// is set, [`ApplicationError::TelemetryExportInvalid`] when the endpoint
    /// or headers don't parse, [`ApplicationError::TelemetryExportCheck`]
    /// when the collector refuses the test, or the store's refusal.
    pub async fn put_telemetry_export(
        &self,
        author: impl Into<Author<'_>>,
        request: TelemetryExportRequest,
    ) -> Result<TelemetryExport, ApplicationError> {
        self.telemetry_export.require_unpinned()?;
        let endpoint = OtlpEndpoint::try_from(request.endpoint.trim().to_owned())
            .map_err(ApplicationError::TelemetryExportInvalid)?;
        let saved = if request.headers.is_none() {
            self.store.telemetry_export_credentials().await?
        } else {
            None
        };
        let headers = match request.headers.as_deref().map(str::trim) {
            None => {
                if saved.as_ref().is_some_and(|row| {
                    row.headers.is_some() && row.endpoint != endpoint.to_string()
                }) {
                    return Err(ApplicationError::TelemetryExportInvalid(
                        "replace or remove the saved headers when changing the collector endpoint"
                            .into(),
                    ));
                }
                saved
                    .as_ref()
                    .and_then(|row| row.headers.as_deref())
                    .map(|value| Credential::from(value.as_str()))
            }
            Some("") => None,
            Some(headers) => {
                Headers::parse(headers)
                    .map_err(|error| ApplicationError::TelemetryExportInvalid(error.to_string()))?;
                Some(Credential::from(headers))
            }
        };
        Telemetry::test(&endpoint, headers.as_ref())
            .await
            .map_err(ApplicationError::TelemetryExportCheck)?;
        let request = TelemetryExportRequest {
            endpoint: endpoint.to_string(),
            headers: request.headers,
        };
        self.store
            .put_telemetry_export(author, &request, saved.as_ref())
            .await?;
        self.apply_telemetry_export(Unreadable::Keep).await;
        Ok(self.tested_collector(&endpoint, headers.is_some(), true))
    }

    /// The collector that accepted a test record.
    fn tested_collector(
        &self,
        endpoint: &OtlpEndpoint,
        headers: bool,
        stored: bool,
    ) -> TelemetryExport {
        TelemetryExport {
            endpoint: Some(endpoint.to_string()),
            headers,
            source: self.telemetry_export.source(stored),
            stored,
            unavailable: false,
        }
    }

    /// Removes the saved collector and stops exporting to it. Works while
    /// `[telemetry] endpoint` is set, to delete one left behind.
    ///
    /// # Errors
    /// Returns the store's refusal or absence.
    pub async fn delete_telemetry_export(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<TelemetryExport, ApplicationError> {
        self.store.delete_telemetry_export(author).await?;
        self.apply_telemetry_export(Unreadable::Discard).await;
        self.telemetry_export().await
    }

    /// Sends one test record to the collector in use.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when there is none,
    /// [`ApplicationError::TelemetryExportCheck`] when it refuses the record
    /// or can't be reached, or storage failures.
    pub async fn test_telemetry_export(&self) -> Result<TelemetryExport, ApplicationError> {
        let pinned = (self.telemetry_export.pin())
            .and_then(|config| Some((config.endpoint.clone()?, config.headers.clone())));
        let ((endpoint, headers), stored) = if let Some(collector) = pinned {
            (collector, self.store.telemetry_export().await?.is_some())
        } else {
            let stored =
                (self.store.telemetry_export_credentials().await?).ok_or(StoreError::NotFound)?;
            (Self::collector(stored)?, true)
        };
        Telemetry::test(&endpoint, headers.as_ref())
            .await
            .map_err(ApplicationError::TelemetryExportCheck)?;
        Ok(self.tested_collector(&endpoint, headers.is_some(), stored))
    }

    /// Applies the saved collector, unless the file pins one, holding the
    /// integration lock from the read until it is in use. When the store can't
    /// read it, applies what `unreadable` says; when its endpoint doesn't
    /// parse, keeps the collector in use. Logs failures.
    pub(crate) async fn apply_telemetry_export(&self, unreadable: Unreadable) {
        let read = self.store.telemetry_export_credentials();
        (self.telemetry_export)
            .apply(read, unreadable, async |stored| {
                let collector = match stored.map(Self::collector).transpose() {
                    Ok(collector) => collector,
                    Err(error) => {
                        log_error!(
                            ERROR,
                            error,
                            "the saved telemetry collector could not be read"
                        );
                        return;
                    }
                };
                let collector =
                    (collector.as_ref()).map(|(endpoint, headers)| (endpoint, headers.as_ref()));
                if let Err(error) = self.telemetry.export_to(collector) {
                    log_error!(
                        ERROR,
                        error,
                        "the saved telemetry collector could not be used"
                    );
                }
            })
            .await;
    }

    /// The endpoint and headers of a `stored` collector.
    ///
    /// # Errors
    /// [`ApplicationError::TelemetryExportInvalid`] when its endpoint no
    /// longer parses.
    fn collector(
        stored: StoredTelemetryExport,
    ) -> Result<(OtlpEndpoint, Option<Credential>), ApplicationError> {
        let endpoint = OtlpEndpoint::try_from(stored.endpoint)
            .map_err(ApplicationError::TelemetryExportInvalid)?;
        let headers = stored
            .headers
            .map(|headers| Credential::from(headers.as_str()));
        Ok((endpoint, headers))
    }
}

#[cfg(test)]
mod tests;
