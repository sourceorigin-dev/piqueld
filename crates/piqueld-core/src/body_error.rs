//! Why a size-limited HTTP response body could not be read.

use http_body_util::LengthLimitError;

/// Why a size-limited response body could not be read: what an
/// [`http_body_util::Limited`] body's error is, sorted by kind.
#[derive(Debug, thiserror::Error)]
pub enum BodyError {
    /// The connection failed while the body streamed.
    #[error("{0}")]
    Hyper(#[from] hyper::Error),
    /// The body is larger than the limit.
    #[error("{0}")]
    TooLarge(#[from] LengthLimitError),
    /// A failure of neither kind, as its text.
    #[error("{0}")]
    Other(String),
}

impl From<Box<dyn std::error::Error + Send + Sync>> for BodyError {
    /// Sorts what a `Limited` body returns into the failures it can have.
    fn from(error: Box<dyn std::error::Error + Send + Sync>) -> Self {
        match error.downcast::<hyper::Error>() {
            Ok(error) => Self::Hyper(*error),
            Err(error) => match error.downcast::<LengthLimitError>() {
                Ok(error) => Self::TooLarge(*error),
                Err(error) => Self::Other(error.to_string()),
            },
        }
    }
}
