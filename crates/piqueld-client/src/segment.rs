//! Path parameters as path segments.

use crate::ClientError;

/// A path parameter that is empty, `.` or `..`, which no URL can carry as
/// one path segment. Displays as `"<parameter>" can't be a path parameter`.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} can't be a path parameter")]
pub struct PathError(String);

/// `segment` percent-encoded as one path segment, as Progenitor's
/// `encode_path` does, and `\` and `^` as `%5C` and `%5E`, as URL parsers
/// would.
///
/// # Errors
/// `PathError` if `segment` is empty, `.` or `..`.
pub(crate) fn encode_path(segment: &str) -> Result<String, PathError> {
    if matches!(segment, "" | "." | "..") {
        return Err(PathError(segment.to_owned()));
    }
    Ok(progenitor_client::encode_path(segment)
        .replace('\\', "%5C")
        .replace('^', "%5E"))
}

impl<E> From<PathError> for progenitor_client::Error<E> {
    fn from(error: PathError) -> Self {
        Self::InvalidRequest(error.to_string())
    }
}

impl From<PathError> for ClientError {
    fn from(error: PathError) -> Self {
        Self::invalid_request(error)
    }
}
