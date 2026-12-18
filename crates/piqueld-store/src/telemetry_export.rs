//! The telemetry collector saved through the API, with the headers sent to
//! it encrypted.
use crate::integration::Sealed;
use crate::secrets::{Envelope, SecretOwner};
use crate::{Author, SecurityEvent, Store, StoreError, now_ms};
use piqueld_core::api::TelemetryExportRequest;
use zeroize::Zeroizing;

/// The saved telemetry collector, with its decrypted headers.
pub struct StoredTelemetryExport {
    /// The OTLP/gRPC endpoint, as saved.
    pub endpoint: String,
    /// The headers file's contents, one `name: value` per line.
    pub headers: Option<Zeroizing<String>>,
    /// Identifies the encrypted headers used by the test export.
    nonce: Option<Vec<u8>>,
}

/// Where the headers are encrypted.
pub(crate) const HEADERS: Sealed<'static> = Sealed {
    owner: SecretOwner::TelemetryExport,
    field: "headers",
};

impl Store {
    /// The saved collector's endpoint and whether it has headers, without
    /// decrypting them.
    ///
    /// # Errors
    /// Returns storage errors.
    pub async fn telemetry_export(&self) -> Result<Option<(String, bool)>, StoreError> {
        let row = sqlx::query!(
            r#"SELECT endpoint, nonce IS NOT NULL AS "headers!: bool" FROM telemetry_export"#
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(StoreError::database)?;
        Ok(row.map(|row| (row.endpoint, row.headers)))
    }

    /// The saved collector with its decrypted headers, for the daemon to
    /// export with.
    ///
    /// # Errors
    /// Returns secret storage errors, such as a lost master key, or storage
    /// errors.
    pub async fn telemetry_export_credentials(
        &self,
    ) -> Result<Option<StoredTelemetryExport>, StoreError> {
        let Some(row) = sqlx::query!("SELECT endpoint, nonce, ciphertext FROM telemetry_export")
            .fetch_optional(&self.pool)
            .await
            .map_err(StoreError::database)?
        else {
            return Ok(None);
        };
        let headers = match (row.nonce.clone(), row.ciphertext) {
            (Some(nonce), Some(ciphertext)) => {
                let bytes = HEADERS.open(self, &Envelope { nonce, ciphertext })?;
                Some(Zeroizing::new(
                    String::from_utf8(bytes.to_vec()).map_err(StoreError::corrupt)?,
                ))
            }
            _ => None,
        };
        Ok(Some(StoredTelemetryExport {
            endpoint: row.endpoint,
            nonce: row.nonce,
            headers,
        }))
    }

    /// Saves the collector `request` names, which the author's actor needs
    /// `settings:manage` for. Omitted headers keep the headers in
    /// `tested` for the same endpoint. Blank headers remove them. The caller checks the endpoint and headers
    /// parse. Records a `telemetry_export_changed` security event and audit
    /// entry, without the headers.
    ///
    /// # Errors
    /// Returns refusal, secret storage, or database errors.
    pub async fn put_telemetry_export(
        &self,
        author: impl Into<Author<'_>>,
        request: &TelemetryExportRequest,
        tested: Option<&StoredTelemetryExport>,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let now = now_ms();
        let endpoint = request.endpoint.trim();
        let saved = sqlx::query!("SELECT endpoint, nonce FROM telemetry_export")
            .fetch_optional(&mut *change.tx)
            .await
            .map_err(StoreError::database)?;
        if request.headers.is_none() {
            let current = saved.as_ref().and_then(|row| {
                row.nonce
                    .as_ref()
                    .map(|nonce| (row.endpoint.as_str(), nonce))
            });
            let expected = tested.and_then(|row| row.nonce.as_ref().map(|nonce| (endpoint, nonce)));
            if current != expected {
                return Err(StoreError::TelemetryHeadersChanged);
            }
        }
        sqlx::query!(
            "INSERT INTO telemetry_export(id,endpoint,created_at_ms,updated_at_ms) VALUES(1,?1,?2,?2)
            ON CONFLICT(id) DO UPDATE SET endpoint=excluded.endpoint,updated_at_ms=excluded.updated_at_ms",
            endpoint,
            now,
        )
        .execute(&mut *change.tx)
        .await
        .map_err(StoreError::database)?;
        let headers = request.headers.as_deref().map(str::trim);
        let sealed = match headers {
            None => None,
            Some("") => Some(None),
            Some(headers) => Some(Some(
                HEADERS
                    .seal(self, &mut change.tx, headers.as_bytes())
                    .await?,
            )),
        };
        if let Some(envelope) = sealed {
            let (nonce, ciphertext) = envelope
                .map(|envelope| (envelope.nonce, envelope.ciphertext))
                .unzip();
            sqlx::query!(
                "UPDATE telemetry_export SET nonce=?1,ciphertext=?2 WHERE id=1",
                nonce,
                ciphertext,
            )
            .execute(&mut *change.tx)
            .await
            .map_err(StoreError::database)?;
        }
        let verb = match (saved.is_some(), headers) {
            (false, _) => "saved",
            (true, None) => "changed",
            (true, Some("")) => "changed without headers",
            (true, Some(_)) => "changed with new headers",
        };
        let message = format!("The telemetry collector was {verb}: {endpoint}");
        let audit = format!("telemetry collector {verb}");
        change
            .commit(SecurityEvent::TelemetryExportChanged, &message, &audit)
            .await
    }

    /// Removes the saved collector, which the author's actor needs
    /// `settings:manage` for. Records a `telemetry_export_changed` security
    /// event and audit entry.
    ///
    /// # Errors
    /// [`StoreError::NotFound`] when none is saved, or refusal or database
    /// errors.
    pub async fn delete_telemetry_export(
        &self,
        author: impl Into<Author<'_>>,
    ) -> Result<(), StoreError> {
        let mut change = self.begin_integration_change(author).await?;
        let deleted = sqlx::query!("DELETE FROM telemetry_export")
            .execute(&mut *change.tx)
            .await
            .map_err(StoreError::database)?
            .rows_affected();
        if deleted == 0 {
            return Err(StoreError::NotFound);
        }
        let message = "The telemetry collector was removed";
        let event = SecurityEvent::TelemetryExportChanged;
        change
            .commit(event, message, "telemetry collector removed")
            .await
    }
}
