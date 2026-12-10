//! Tailnet identities: who a connection through the daemon's tailnet node came
//! from, and the identity an API token can be bound to.
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// The tailnet user or tag an API token is bound to: a login name such as
/// `alice@example.com`, or a tag such as `tag:ci`. A bound token is accepted
/// only through the daemon's tailnet node, from a node signed in as that user
/// or carrying that tag.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(try_from = "String", into = "String")]
#[schema(value_type = String, example = "tag:ci")]
pub struct TailnetBinding(Binding);

/// What a [`TailnetBinding`] names, each as written.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Binding {
    /// `tag:…`: every node with the tag.
    Tag(String),
    /// A login name: the nodes signed in as that user.
    Login(String),
}

impl TailnetBinding {
    /// Parses a login name (containing `@`) or a `tag:` followed by letters,
    /// digits, and dashes.
    ///
    /// # Errors
    /// Describes why `value` is neither.
    pub fn parse(value: &str) -> Result<Self, &'static str> {
        let binding = match value.strip_prefix("tag:") {
            Some(tag) => (!tag.is_empty()
                && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
            .then(|| Binding::Tag(value.to_owned())),
            None => (value.contains('@')
                && value.len() <= 256
                && !value.chars().any(|c| c.is_whitespace() || c.is_control()))
            .then(|| Binding::Login(value.to_owned())),
        };
        binding
            .map(Self)
            .ok_or("a tailnet binding is a login name like alice@example.com or a tag like tag:ci")
    }

    /// Whether a connection from `peer` satisfies this binding.
    #[must_use]
    pub fn matches(&self, peer: &TailnetPeer) -> bool {
        match &self.0 {
            Binding::Tag(tag) => peer.tags.contains(tag),
            Binding::Login(login) => peer.login.as_ref() == Some(login),
        }
    }

    /// The binding as written.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            Binding::Tag(binding) | Binding::Login(binding) => binding,
        }
    }
}

impl TryFrom<String> for TailnetBinding {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<TailnetBinding> for String {
    fn from(binding: TailnetBinding) -> Self {
        match binding.0 {
            Binding::Tag(binding) | Binding::Login(binding) => binding,
        }
    }
}

impl std::fmt::Display for TailnetBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Who a connection through the daemon's tailnet node came from, as its
/// `tailscaled` reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TailnetPeer {
    /// Login name of the node's user; absent for tagged nodes, which belong
    /// to no user.
    pub login: Option<String>,
    /// The node's name.
    pub node: String,
    /// The node's tags, such as `tag:ci`.
    pub tags: Vec<String>,
}

impl TailnetPeer {
    /// One-line description for the audit trail, e.g.
    /// `alice@example.com on laptop` or `tag:ci on runner-1`.
    #[must_use]
    pub fn describe(&self) -> String {
        let who = self.login.clone().unwrap_or_else(|| self.tags.join(","));
        format!("{who} on {}", self.node)
    }
}

/// A tailnet node's state: `tailscaled`'s `BackendState`, from
/// `ipn/backend.go`, or [`Self::Failed`] when piqueld couldn't run the node.
/// It reads from a string and writes and displays as `tailscaled` spells it,
/// the variant's name.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(from = "String", into = "String")]
pub enum BackendState {
    /// The backend has not started yet.
    #[default]
    NoState,
    /// Another user of the machine runs the node.
    InUseOtherUser,
    /// Waiting for a login.
    NeedsLogin,
    /// Logged in, waiting for an admin to approve the node.
    NeedsMachineAuth,
    /// Logged in and disconnected.
    Stopped,
    /// Logged in and connecting.
    Starting,
    /// Logged in and connected.
    Running,
    /// piqueld couldn't start the node; the status's message says why.
    Failed,
    /// A state a later `tailscaled` added, as it spelled it.
    Unknown(String),
}

impl From<String> for BackendState {
    fn from(state: String) -> Self {
        match state.as_str() {
            "NoState" => Self::NoState,
            "InUseOtherUser" => Self::InUseOtherUser,
            "NeedsLogin" => Self::NeedsLogin,
            "NeedsMachineAuth" => Self::NeedsMachineAuth,
            "Stopped" => Self::Stopped,
            "Starting" => Self::Starting,
            "Running" => Self::Running,
            "Failed" => Self::Failed,
            _ => Self::Unknown(state),
        }
    }
}

impl From<BackendState> for String {
    fn from(state: BackendState) -> Self {
        state.to_string()
    }
}

impl std::fmt::Display for BackendState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoState
            | Self::InUseOtherUser
            | Self::NeedsLogin
            | Self::NeedsMachineAuth
            | Self::Stopped
            | Self::Starting
            | Self::Running
            | Self::Failed => write!(formatter, "{self:?}"),
            Self::Unknown(state) => formatter.write_str(state),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_match_users_or_tags() {
        let laptop = TailnetPeer {
            login: Some("alice@example.com".into()),
            node: "laptop".into(),
            tags: Vec::new(),
        };
        let runner = TailnetPeer {
            login: None,
            node: "runner".into(),
            tags: vec!["tag:ci".into(), "tag:prod".into()],
        };
        let alice =
            TailnetBinding::parse("alice@example.com").expect("the tailnet binding is valid");
        let ci = TailnetBinding::parse("tag:ci").expect("the tailnet binding is valid");
        assert!(alice.matches(&laptop) && !alice.matches(&runner));
        assert!(ci.matches(&runner) && !ci.matches(&laptop));
        assert_eq!(runner.describe(), "tag:ci,tag:prod on runner");
        for invalid in ["alice", "tag:", "tag:c i", "a b@example.com", ""] {
            assert!(TailnetBinding::parse(invalid).is_err(), "{invalid}");
        }
    }

    /// A state `tailscaled` names reads as its variant, and one a later
    /// `tailscaled` adds keeps its spelling; each writes and displays as sent.
    #[test]
    fn backend_states_read_and_display_as_tailscaled_spells_them() {
        for (sent, state) in [
            ("NeedsMachineAuth", BackendState::NeedsMachineAuth),
            ("Running", BackendState::Running),
            ("Failed", BackendState::Failed),
            ("Hibernating", BackendState::Unknown("Hibernating".into())),
        ] {
            let read: BackendState =
                serde_json::from_value(serde_json::Value::from(sent)).expect("the state reads");
            assert_eq!(read, state);
            assert_eq!(read.to_string(), sent);
            assert_eq!(serde_json::to_value(&read).expect("the state writes"), sent);
        }
    }
}
