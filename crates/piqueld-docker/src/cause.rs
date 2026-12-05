//! The failures behind [`DockerError`](crate::DockerError)'s and
//! [`RegistryError`](crate::RegistryError)'s source variants.

use piqueld_core::BodyError;

/// What kept Docker from being reached.
#[derive(Debug, thiserror::Error)]
pub enum UnavailableCause {
    /// The operation's deadline elapsed.
    #[error("{0}")]
    Elapsed(#[from] tokio::time::error::Elapsed),
    /// The engine's socket could not be used.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// Bollard could not reach the engine.
    #[error("{0}")]
    Bollard(#[from] bollard::errors::Error),
}

/// What a Docker request failed on.
#[derive(Debug, thiserror::Error)]
pub enum RequestCause {
    /// A request or response body is not the expected JSON.
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    /// A background task did not finish.
    #[error("{0}")]
    Task(#[from] tokio::task::JoinError),
    /// The HTTP exchange with the engine failed.
    #[error("{0}")]
    Hyper(#[from] hyper::Error),
    /// The request could not be built.
    #[error("{0}")]
    Http(#[from] hyper::http::Error),
    /// A response body could not be read.
    #[error("{0}")]
    Body(#[from] BodyError),
    /// Bollard failed the request.
    #[error("{0}")]
    Bollard(#[from] bollard::errors::Error),
    /// The engine answered with an error.
    #[error("{0}")]
    Response(#[from] crate::ErrorResponse),
    /// An image build failed.
    #[error("{0}")]
    Build(#[source] Box<crate::BuildError>),
    /// A built image's digest is invalid.
    #[error("{0}")]
    Digest(#[from] piqueld_core::Sha256DigestError),
    /// A resolved image is invalid.
    #[error("{0}")]
    ResolvedImage(#[from] piqueld_core::resource::ResolvedImageError),
    /// A repository digest is invalid.
    #[error("{0}")]
    RepositoryDigest(#[from] piqueld_core::RepositoryDigestError),
    /// A build machine endpoint is invalid.
    #[error("{0}")]
    BuilderEndpoint(#[from] piqueld_core::build_machine::InvalidBuilderEndpoint),
    /// A status code is invalid.
    #[error("{0}")]
    Status(#[from] hyper::http::status::InvalidStatusCode),
    /// A file could not be read.
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

impl From<crate::BuildError> for RequestCause {
    fn from(error: crate::BuildError) -> Self {
        Self::Build(Box::new(error))
    }
}

/// What kept a registry from being reached.
#[derive(Debug, thiserror::Error)]
pub enum ReachCause {
    /// The HTTP request failed.
    #[error("{0}")]
    Request(#[from] reqwest::Error),
    /// The fake registry refused the connection.
    #[error("{0}")]
    Fake(#[from] std::io::Error),
}
