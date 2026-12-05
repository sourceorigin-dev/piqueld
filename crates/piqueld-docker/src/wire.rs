//! The strings the Docker Engine, Swarm and Docker's tools report, read once
//! into types where the adapter receives them.

/// A task's runtime, as Swarm names them.
#[derive(Eq, PartialEq)]
pub(crate) enum TaskRuntime {
    /// `container`, Swarm's default, also when left empty.
    Container,
    /// `plugin`: a managed plugin.
    Plugin,
    /// `attachment`: a network attachment.
    Attachment,
    /// A runtime a later Swarm added.
    Unknown,
}

impl From<&str> for TaskRuntime {
    fn from(runtime: &str) -> Self {
        match runtime {
            "" | "container" => Self::Container,
            "plugin" => Self::Plugin,
            "attachment" => Self::Attachment,
            _ => Self::Unknown,
        }
    }
}

/// A health check URL on the container's loopback, `http://127.0.0.1:<port><path>`.
pub(crate) struct LoopbackUrl {
    /// The port.
    pub(crate) port: u16,
    /// The path, `/` when absent.
    pub(crate) path: String,
}

impl std::str::FromStr for LoopbackUrl {
    type Err = ();

    fn from_str(url: &str) -> Result<Self, ()> {
        let url = url.strip_prefix("http://127.0.0.1:").ok_or(())?;
        let (port, path) = url
            .split_once('/')
            .map_or((url, "/"), |(port, _)| (port, &url[port.len()..]));
        Ok(Self {
            port: port.parse().map_err(|_error| ())?,
            path: path.into(),
        })
    }
}
