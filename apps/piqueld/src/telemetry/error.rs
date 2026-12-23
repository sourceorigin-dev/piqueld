//! Why telemetry export or tracing could not be prepared.

use piqueld_config::HeadersError;
use thiserror::Error;

/// Why telemetry export could not be prepared.
#[derive(Debug, Error)]
pub enum TelemetryError {
    /// The endpoint is not a valid URI.
    #[error("invalid telemetry endpoint")]
    Endpoint(#[source] tonic::transport::Error),
    /// The TLS configuration for an `https` endpoint was rejected.
    #[error("invalid telemetry TLS configuration")]
    Tls(#[source] tonic::transport::Error),
    /// The headers file does not parse.
    #[error(transparent)]
    Headers(#[from] HeadersError),
    /// The collector refused a test export, or couldn't be reached.
    #[error("test export failed with gRPC status {0}")]
    Refused(tonic::Code),
    /// The collector reported a partial success that rejected the test record.
    #[error("the collector rejected the test log record")]
    Rejected,
}

/// Why tracing could not be installed.
#[derive(Debug, Error)]
pub enum TracingError {
    /// `RUST_LOG` holds a directive that doesn't parse.
    #[error("RUST_LOG={value:?} is not a valid log filter")]
    Filter {
        /// The variable's value.
        value: String,
        /// Why a directive doesn't parse.
        #[source]
        source: tracing_subscriber::filter::ParseError,
    },
    /// Another global subscriber is already installed.
    #[error("could not install the tracing subscriber")]
    Install(#[source] tracing_subscriber::util::TryInitError),
}
