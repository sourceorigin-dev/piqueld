//! Reads what a Docker Engine error response says went wrong into a [`Refusal`].

/// What an Engine error response says went wrong, where piqueld acts on it.
/// Docker gives these only as message text, with no typed kind.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Refusal {
    /// 400 `… is in use by task …`: a task still uses the network.
    InUseByTask,
    /// 400 `… is in use by …`: something else still uses the resource, such
    /// as the service that mounts a secret.
    InUse,
    /// 500 `network … not found`: Swarm is still removing the network.
    NetworkNotFound,
    /// 500 `rpc error: code = Unknown desc = update out of sequence`: the
    /// service changed since its version was read.
    OutOfSequence,
    /// Any other failure.
    Other,
}

impl Refusal {
    /// Reads Docker's HTTP `status` and error `message`.
    pub(crate) fn parse(status: u16, message: &str) -> Self {
        match status {
            400 if message.contains("is in use by task") => Self::InUseByTask,
            400 if message.contains("is in use by") => Self::InUse,
            500 if message.starts_with("network ") && message.ends_with(" not found") => {
                Self::NetworkNotFound
            }
            500 if message == "rpc error: code = Unknown desc = update out of sequence" => {
                Self::OutOfSequence
            }
            _ => Self::Other,
        }
    }
}

impl From<&bollard::errors::Error> for Refusal {
    fn from(error: &bollard::errors::Error) -> Self {
        match error {
            bollard::errors::Error::DockerResponseServerError {
                status_code,
                message,
            } => Self::parse(*status_code, message),
            _ => Self::Other,
        }
    }
}

impl From<&crate::engine::WireError> for Refusal {
    /// Reads the JSON `message` of an Engine error response; anything else
    /// is [`Refusal::Other`].
    fn from(error: &crate::engine::WireError) -> Self {
        let crate::engine::WireError::Response { status, body, .. } = error else {
            return Self::Other;
        };
        serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|value| {
                Some(Self::parse(
                    status.as_u16(),
                    value.get("message")?.as_str()?,
                ))
            })
            .unwrap_or(Self::Other)
    }
}
