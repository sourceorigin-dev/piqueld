//! Validated names and shared scaffolding for string-backed types.

/// Declares a `String` newtype plus a unit error type, with identical
/// construction, wire-format and standard-trait implementations. The validator
/// stays with the owning type: outside the declaring module the only way to
/// build the newtype is `parse` (also used by `Deserialize` and `FromStr`), so
/// every value has passed `$validate`. Doc attributes on the newtype feed the
/// generated `OpenAPI` schema.
///
/// ```text
/// validated_string!(
///     /// Docs for the newtype.
///     Name, NameError, "error message", |value: &str| !value.is_empty()
/// );
/// ```
macro_rules! validated_string {
    ($(#[$meta:meta])* $name:ident, $error:ident, $message:expr, $validate:expr) => {
        #[doc = concat!("Invalid `", stringify!($name), "` input.")]
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub struct $error;

        impl std::fmt::Display for $error {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str($message)
            }
        }

        impl std::error::Error for $error {}

        #[derive(Clone, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize, utoipa::ToSchema)]
        $(#[$meta])*
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Parses a value while enforcing this type's invariant.
            ///
            /// # Errors
            #[doc = concat!("Returns [`", stringify!($error), "`] for invalid input: ", $message, ".")]
            pub fn parse(value: impl Into<String>) -> Result<Self, $error> {
                let value = value.into();
                if ($validate)(&value) {
                    Ok(Self(value))
                } else {
                    Err($error)
                }
            }

            /// Returns the validated wire representation.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let value = <String as serde::Deserialize>::deserialize(deserializer)?;
                Self::parse(value).map_err(serde::de::Error::custom)
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(self.as_str())
            }
        }

        /// Formats as its quoted value, like a `str`, since messages quote
        /// values with `{:?}`.
        impl std::fmt::Debug for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                std::fmt::Debug::fmt(self.as_str(), formatter)
            }
        }

        impl std::str::FromStr for $name {
            type Err = $error;
            fn from_str(value: &str) -> Result<Self, Self::Err> {
                Self::parse(value)
            }
        }

        impl std::borrow::Borrow<str> for $name {
            fn borrow(&self) -> &str {
                self.as_str()
            }
        }

        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.0
            }
        }
    };
}
pub(crate) use validated_string;

/// Declares a logical name: a `validated_string!` checked by
/// `valid_logical_name`, whose error message starts with `$subject`, such as
/// "service names".
macro_rules! logical_name {
    ($(#[$meta:meta])* $name:ident, $error:ident, $subject:literal) => {
        $crate::names::validated_string!(
            $(#[$meta])*
            $name, $error,
            concat!(
                $subject,
                " must be 1-63 lowercase letters, digits, or hyphens, start with a letter, and end with a letter or digit"
            ),
            $crate::resource::valid_logical_name
        );
    };
}

/// Declares a fieldless enum whose variants each have one stable string form,
/// from a single `Variant => "form"` table, with `ALL`, `as_str`, `parse` and
/// `Display`. A leading `#[serde]` also derives `Deserialize`, `Serialize` and
/// `ToSchema`, renaming each variant to its form. Forms are matched as `tt`,
/// not `literal`: `ToSchema` ignores a rename whose value arrives as a
/// `literal` fragment.
///
/// ```text
/// string_enum! {
///     #[serde]
///     /// Docs for the enum.
///     pub enum Outcome {
///         /// Docs for the variant.
///         Allowed => "allowed",
///     }
/// }
/// ```
macro_rules! string_enum {
    (
        #[serde]
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $($(#[$variant_meta:meta])* $variant:ident => $value:tt),+ $(,)?
        }
    ) => {
        $crate::names::string_enum! {
            $(#[$meta])*
            #[derive(serde::Deserialize, serde::Serialize, utoipa::ToSchema)]
            $vis enum $name {
                $($(#[$variant_meta])* #[serde(rename = $value)] $variant => $value),+
            }
        }
    };
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident {
            $($(#[$variant_meta:meta])* $variant:ident => $value:tt),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        $vis enum $name {
            $($(#[$variant_meta])* $variant),+
        }

        impl $name {
            /// Every value, in declaration order.
            pub const ALL: [Self; [$($value),+].len()] = [$(Self::$variant),+];

            /// Stable string form, as stored, sent, and shown.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $value),+
                }
            }

            /// Parses a stable string form, rejecting unknown ones.
            #[must_use]
            pub fn parse(value: &str) -> Option<Self> {
                match value {
                    $($value => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(self.as_str())
            }
        }
    };
}
pub(crate) use string_enum;

/// Lets a wire field that stays a `String` be built from and compared with a
/// `string_enum!`'s values: `event.kind == EventKind::OperationFailed`.
macro_rules! compared_as_string {
    ($name:ident) => {
        impl From<$name> for String {
            fn from(value: $name) -> Self {
                value.as_str().to_owned()
            }
        }

        impl PartialEq<$name> for String {
            fn eq(&self, value: &$name) -> bool {
                self == value.as_str()
            }
        }

        impl PartialEq<$name> for str {
            fn eq(&self, value: &$name) -> bool {
                self == value.as_str()
            }
        }
    };
}
pub(crate) use compared_as_string;

use std::ops::RangeInclusive;

/// Byte lengths of one DNS label.
pub const DNS_LABEL: RangeInclusive<usize> = 1..=63;

/// Whether `value` has `lengths` bytes of ASCII letters, digits, or hyphens,
/// and starts and ends with a letter or digit; with [`DNS_LABEL`] lengths, it
/// is one DNS label.
///
/// ```text
/// "web", "Api-2"     -> label
/// "-web", "web-", "" -> not a label
/// ```
#[must_use]
pub fn is_label(value: &str, lengths: RangeInclusive<usize>) -> bool {
    lengths.contains(&value.len())
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

/// Whether `value` can be a request ID, the `Idempotency-Key` of a
/// mutation: 1 to 128 ASCII letters, digits, `-`, `_`, `.` or `:`.
#[must_use]
pub fn is_request_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
}

/// [`is_label`] without uppercase letters: the form of piqueld's IDs, names,
/// and hostnames.
pub(crate) fn is_lowercase_label(value: &str, lengths: RangeInclusive<usize>) -> bool {
    is_label(value, lengths) && !value.bytes().any(|byte| byte.is_ascii_uppercase())
}

logical_name!(
    /// User-facing logical application name.
    ApplicationName,
    ApplicationNameError,
    "application names"
);
logical_name!(
    /// User-facing environment name, unique within its application.
    EnvironmentName,
    EnvironmentNameError,
    "environment names"
);
validated_string!(
    /// A valid Git branch name, such as the branch a preview deploys.
    GitBranch,
    GitBranchError,
    "branch must be a valid Git branch name",
    crate::manifest::valid_git_branch
);
validated_string!(
    /// A full Git object hash: 40 (SHA-1) or 64 (SHA-256) lowercase
    /// hexadecimal digits, such as the commit a Git source was built from.
    GitCommit,
    GitCommitError,
    "commit must be a full lowercase hexadecimal Git hash",
    crate::manifest::valid_git_commit
);
logical_name!(
    /// Distinguishes several previews of one branch, e.g. one per agent.
    PreviewSlot,
    PreviewSlotError,
    "preview slots"
);
validated_string!(
    /// DNS-safe identifier of a preview, derived once by
    /// [`PreviewSlug::derive`] and persisted. It is also the preview's name,
    /// so no environment of its application can share it.
    PreviewSlug,
    PreviewSlugError,
    "preview slugs must be 1-40 lowercase letters, digits, or hyphens, start with a letter, and end with a letter or digit",
    |value: &str| value.len() <= PreviewSlug::MAX_LEN && crate::resource::valid_logical_name(value)
);

/// A slug is a valid name, and previews are named by their slug.
impl From<PreviewSlug> for EnvironmentName {
    fn from(slug: PreviewSlug) -> Self {
        Self(slug.0)
    }
}

logical_name!(
    /// Logical service name, distinct from an application or volume name.
    ///
    /// ```compile_fail
    /// use piqueld_core::{ServiceName, VolumeName};
    /// let volume: VolumeName = ServiceName::parse("data").unwrap();
    /// ```
    ServiceName,
    ServiceNameError,
    "service names"
);
logical_name!(
    /// Logical volume name, including references from service mounts.
    VolumeName,
    VolumeNameError,
    "volume names"
);
logical_name!(
    /// The name of a machine of the Swarm, such as `nixosbtw`. `host` names
    /// the host.
    MachineName,
    MachineNameError,
    "machine names"
);

impl MachineName {
    /// The name of the host, which is always a machine.
    const HOST: &str = "host";

    /// The host's name.
    #[must_use]
    pub fn host() -> Self {
        Self(Self::HOST.to_owned())
    }

    /// Whether this names the host.
    #[must_use]
    pub fn is_host(&self) -> bool {
        self.0 == Self::HOST
    }
}

logical_name!(
    /// Optional stable name of a route, unique within its application. Every
    /// environment and preview renders the same routes, so a name selects the
    /// same route in each, whatever hostname it renders.
    RouteName,
    RouteNameError,
    "route names"
);
logical_name!(
    /// Logical one-shot job name.
    JobName,
    JobNameError,
    "job names"
);
logical_name!(
    /// Unique name of a notification destination, such as `ops`.
    DestinationName,
    DestinationNameError,
    "destination names"
);
logical_name!(
    /// Unique name of a DNS provider, stored in the database or set in the
    /// configuration file, such as `cloudflare`.
    DnsProviderName,
    DnsProviderNameError,
    "DNS provider names"
);
logical_name!(
    /// The name piqueld's tailnet node takes, such as `piqueld`, which
    /// becomes `<name>.<tailnet>.ts.net`.
    TailnetHostname,
    TailnetHostnameError,
    "tailnet node names"
);

impl TailnetHostname {
    /// `piqueld`, the name piqueld's own node takes unless told otherwise.
    #[must_use]
    pub fn piqueld() -> Self {
        Self("piqueld".to_owned())
    }
}
validated_string!(
    /// The name the apps tailnet node takes, such as `piqueld-apps`, which
    /// becomes `<name>.<tailnet>.ts.net`.
    AppsHostname,
    AppsHostnameError,
    "apps node names must be a single DNS label: 1-63 letters, digits, or hyphens, starting and ending with a letter or digit",
    |value: &str| is_label(value, DNS_LABEL)
);

impl Default for AppsHostname {
    /// `piqueld-apps`.
    fn default() -> Self {
        Self("piqueld-apps".to_owned())
    }
}

impl AppsHostname {
    /// Whether `name` is this name to `MagicDNS`, which ignores ASCII case.
    #[must_use]
    pub fn matches(&self, name: &str) -> bool {
        self.0.eq_ignore_ascii_case(name)
    }
}
validated_string!(
    /// A Tailscale ACL tag such as `tag:piqueld`, attached to Tailscale
    /// Services piqueld creates and auth keys it mints for the apps node.
    TailnetTag,
    TailnetTagError,
    "Tailscale tags must start with `tag:` followed by an ASCII letter and letters, digits, or hyphens",
    valid_tailnet_tag
);

/// Whether `value` is a valid Tailscale ACL tag (`tag:<name>`).
fn valid_tailnet_tag(value: &str) -> bool {
    let Some(name) = value.strip_prefix("tag:") else {
        return false;
    };
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

validated_string!(
    /// A host Git reaches repositories on over SSH, such as `github.com`, or
    /// `git.example.com:2222` on another port than 22: a lowercase DNS name
    /// or IPv4 address.
    SshHost,
    SshHostError,
    "SSH hosts must be a lowercase host name, followed by `:port` for another port than 22",
    valid_ssh_host
);

/// A Git SSH URL with its validated server and deploy key identifier.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize)]
#[serde(try_from = "String")]
pub struct SshRepository {
    /// Original Git URL.
    url: String,
    /// Host and port shared by repositories.
    host: SshHost,
    /// Lookup key preserving the login and path.
    key: String,
}

/// Invalid Git SSH repository URL.
#[derive(Debug, Clone, Copy, Eq, PartialEq, thiserror::Error)]
#[error("expected an SSH repository URL such as git@example.com:owner/project.git")]
pub struct SshRepositoryError;

impl std::fmt::Display for SshRepository {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for SshRepository {
    type Err = SshRepositoryError;
    fn from_str(url: &str) -> Result<Self, Self::Err> {
        Self::parse(url)
    }
}

impl TryFrom<String> for SshRepository {
    type Error = SshRepositoryError;
    fn try_from(url: String) -> Result<Self, Self::Error> {
        let (host, key) = Self::parts(&url).ok_or(SshRepositoryError)?;
        let mut errors = Vec::new();
        crate::manifest::GitRepository {
            url: url.clone(),
            branch: "main".to_owned(),
            commit: None,
        }
        .validate("repository", &mut errors);
        if !errors.is_empty() {
            return Err(SshRepositoryError);
        }
        Ok(Self { url, host, key })
    }
}

impl serde::Serialize for SshRepository {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl SshRepository {
    /// Parses an SSH repository.
    ///
    /// # Errors
    /// Returns an error for an invalid SSH URL.
    pub fn parse(url: impl Into<String>) -> Result<Self, SshRepositoryError> {
        Self::try_from(url.into())
    }

    /// The Git URL as supplied.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.url
    }

    /// The server and canonical credential identifier, preserving the SSH
    /// login and the distinction between absolute and relative paths.
    fn parts(url: &str) -> Option<(SshHost, String)> {
        let host = SshHost::of_repository(url)?;
        let decoded;
        let (authority, path) = if let Some(rest) = url.strip_prefix("ssh://") {
            decoded = percent_encoding::percent_decode_str(rest)
                .decode_utf8()
                .ok()?;
            let end = decoded.find('/')?;
            decoded.split_at(end)
        } else {
            let end = if url.starts_with('[') || url.split_once(':')?.0.contains("@[") {
                url.find("]:")? + 1
            } else {
                url.find(':')?
            };
            (&url[..end], &url[end + 1..])
        };
        let login = authority
            .rsplit_once('@')
            .map_or("", |(user, _)| user.trim_start_matches('['));
        if login.contains([':', '@', '/', '\\'])
            || path.trim_matches('/').is_empty()
            || login.chars().chain(path.chars()).any(char::is_control)
            || login.contains(char::is_whitespace)
        {
            return None;
        }
        let path = if path.starts_with("/~") {
            &path[1..]
        } else if host.as_str() == "github.com" {
            path.trim_start_matches('/')
        } else {
            path
        };
        let key = format!("{login}@{host}/{path}");
        Some((host, key))
    }

    /// The host and port whose server keys authenticate this repository.
    #[must_use]
    pub const fn host(&self) -> &SshHost {
        &self.host
    }

    /// The identity used to look up this repository's deploy key.
    #[must_use]
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl SshHost {
    /// The host an SSH repository URL reaches, `ssh://[user@]host[:port]/path`
    /// or `[user@]host:path`, without port 22; `None` for any other URL, or
    /// a host this type doesn't take, such as an IPv6 address.
    #[must_use]
    pub fn of_repository(url: &str) -> Option<Self> {
        let decoded;
        let authority = match url.strip_prefix("ssh://") {
            Some(rest) => {
                decoded = percent_encoding::percent_decode_str(rest)
                    .take_while(|byte| *byte != b'/')
                    .collect::<Vec<_>>();
                std::str::from_utf8(&decoded).ok()?
            }
            None if crate::manifest::GitTransport::of(url)
                == Ok(crate::manifest::GitTransport::Ssh) =>
            {
                let (prefix, _) = url.split_once(':')?;
                if prefix.starts_with('[') || prefix.contains("@[") {
                    url.split_once("]:")?.0
                } else {
                    prefix
                }
            }
            None => return None,
        };
        let host = authority
            .rsplit('@')
            .next()?
            .trim_start_matches('[')
            .trim_end_matches(']');
        let (name, port) = host.split_once(':').unwrap_or((host, ""));
        let name = name.trim_end_matches(']');
        let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
        match port {
            "" => Self::parse(name).ok(),
            port => match port.parse::<u16>().ok()? {
                22 => Self::parse(name).ok(),
                port => Self::parse(format!("{name}:{port}")).ok(),
            },
        }
    }

    /// The host name, without the port.
    #[must_use]
    pub fn name(&self) -> &str {
        self.0
            .split_once(':')
            .map_or(self.as_str(), |(name, _)| name)
    }

    /// The port, when it isn't 22.
    #[must_use]
    pub fn port(&self) -> Option<&str> {
        self.0.split_once(':').map(|(_, port)| port)
    }

    /// How a `known_hosts` file names it: `host`, or `[host]:port`.
    #[must_use]
    pub fn known_hosts_name(&self) -> String {
        match self.port() {
            Some(port) => format!("[{}]:{port}", self.name()),
            None => self.0.clone(),
        }
    }
}

/// Whether `value` is a lowercase DNS name or IPv4 address, optionally with
/// a `:port` from 1 to 65535 other than 22, written without leading zeros.
fn valid_ssh_host(value: &str) -> bool {
    let (name, port) = match value.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (value, None),
    };
    let port_valid = port.is_none_or(|port| {
        !port.starts_with('0')
            && port.bytes().all(|byte| byte.is_ascii_digit())
            && port.parse::<u16>().is_ok_and(|port| port > 0 && port != 22)
    });
    port_valid
        && (1..=253).contains(&name.len())
        && name
            .split('.')
            .all(|label| is_lowercase_label(label, DNS_LABEL))
}

validated_string!(
    /// A public SSH host key as a `known_hosts` file holds it after the host
    /// names, `<type> <base64>`, such as `ssh-ed25519 AAAAC3Nza…`, without a
    /// comment.
    SshHostKey,
    SshHostKeyError,
    "SSH host keys must be `<type> <base64>`, such as `ssh-ed25519 AAAAC3Nza…`",
    valid_ssh_host_key
);

impl SshHostKey {
    /// The SHA-256 fingerprint as `ssh-keygen -l` shows it:
    /// `SHA256:<base64 without padding>`.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        ssh_key::PublicKey::from_openssh(self.as_str()).map_or_else(
            |_| String::new(),
            |key| key.fingerprint(ssh_key::HashAlg::Sha256).to_string(),
        )
    }

    /// The key's type, such as `ssh-ed25519`.
    #[must_use]
    pub fn kind(&self) -> &str {
        self.0
            .split_once(' ')
            .map_or(self.0.as_str(), |(kind, _)| kind)
    }
}

impl SshHost {
    /// Reads bare keys or `ssh-keyscan` lines naming this host.
    /// Blank lines and comments are skipped.
    ///
    /// # Errors
    /// Rejects invalid keys and lines naming another host.
    pub fn host_keys(&self, text: &str) -> Result<Vec<SshHostKey>, SshHostKeyError> {
        let expected = self.known_hosts_name();
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let mut fields = line.split_whitespace();
                let first = fields.next().ok_or(SshHostKeyError)?;
                let kind = if first
                    .split(',')
                    .any(|name| name.eq_ignore_ascii_case(&expected))
                {
                    fields.next().ok_or(SshHostKeyError)?
                } else {
                    first
                };
                let key = fields.next().ok_or(SshHostKeyError)?;
                SshHostKey::parse(format!("{kind} {key}"))
            })
            .collect()
    }
}

/// Whether `value` is a known key type, one space and a base64 key.
fn valid_ssh_host_key(value: &str) -> bool {
    use ssh_key::Algorithm;
    value
        .split_once(' ')
        .is_some_and(|(_, key)| !key.contains(char::is_whitespace))
        && ssh_key::PublicKey::from_openssh(value).is_ok_and(|key| {
            matches!(
                key.algorithm(),
                Algorithm::Ed25519
                    | Algorithm::Ecdsa { .. }
                    | Algorithm::Rsa { .. }
                    | Algorithm::SkEd25519
                    | Algorithm::SkEcdsaSha2NistP256
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{ApplicationName, ServiceName, SshHost, SshHostKey, VolumeName};

    #[test]
    fn deploy_keys_match_the_login_server_and_repository_path() {
        let repo = |url| super::SshRepository::parse(url).expect("SSH URL");
        let github = repo("git@GitHub.com:org/a.git");
        assert_eq!(
            github.key(),
            repo("ssh://git@github.com.:22/org/%61.git").key()
        );
        for other in [
            "git@github.com:org/b.git",
            "git@github.com:org/A.git",
            "bot@github.com:org/a.git",
            "ssh://git@github.com:2222/org/a.git",
        ] {
            assert_ne!(github.key(), repo(other).key());
        }
        assert_eq!(
            repo("git@server:~/repo").key(),
            repo("ssh://git@server/~/repo").key()
        );
        assert_eq!(
            repo("git@server:~alice/repo").key(),
            repo("ssh://git@server/%7Ealice/repo").key()
        );
        assert_ne!(
            repo("git@server:repo").key(),
            repo("ssh://git@server/repo").key()
        );
        super::SshRepository::parse("ssh://git:password@server/repo")
            .expect_err("repository URLs cannot contain passwords");
    }

    #[test]
    fn ssh_hosts_come_from_ssh_urls_and_keys_from_keyscan_lines() {
        let host = |url| SshHost::of_repository(url).map(|host| host.to_string());
        assert_eq!(
            host("git@GitHub.com:example/notes.git").as_deref(),
            Some("github.com")
        );
        for url in [
            "ssh://git@git.example.com:2222/notes.git",
            "ssh://git@[git.example.com]:2222/notes.git",
            "ssh://git@[git.example.com:2222]/notes.git",
            "git@[git.example.com:2222]:notes.git",
            "[git@git.example.com:2222]:notes.git",
        ] {
            assert_eq!(host(url).as_deref(), Some("git.example.com:2222"));
        }
        assert_eq!(
            host("ssh://git.example.com:22/notes.git").as_deref(),
            Some("git.example.com")
        );
        for url in [
            "ssh://git@github.com:/notes",
            "ssh://github.com:022/notes",
            "git@github.com.:notes",
            "ssh://git@[github.com]/notes",
            "[git@github.com]:notes",
            "git@[github.com]:notes",
            "ssh://git@%67ithub.com/notes",
            "ssh://git@github.com%2Fowner/notes",
            "ssh://git%3Areader@github.com/notes",
        ] {
            assert_eq!(host(url).as_deref(), Some("github.com"));
        }
        assert_eq!(host("https://github.com/example/notes"), None);
        assert_eq!(host("/srv/notes"), None);
        assert_eq!(
            SshHost::parse("git.example.com:0"),
            Err(super::SshHostError)
        );
        assert_eq!(
            SshHost::parse("git.example.com:22"),
            Err(super::SshHostError)
        );

        let github = SshHost::parse("github.com").expect("the host parses");
        let keys = github.host_keys(
            "# github.com:22 SSH-2.0-babeld\n\
             github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n\
             \n\
             ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg= comment\n",
        )
        .expect("the lines hold keys");
        assert_eq!(
            keys.iter().map(SshHostKey::kind).collect::<Vec<_>>(),
            ["ssh-ed25519", "ecdsa-sha2-nistp256"]
        );
        assert_eq!(
            github.host_keys(&format!("other.example {}", keys[0])),
            Err(super::SshHostKeyError)
        );
        assert_eq!(
            SshHostKey::parse("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAA"),
            Err(super::SshHostKeyError)
        );
    }

    #[test]
    fn logical_names_enforce_boundaries_during_parsing_and_decoding() {
        for value in ["a".into(), "a-1".into(), "a".repeat(63)] {
            let wire = serde_json::to_string(&value).expect("the value serializes");
            assert_eq!(
                serde_json::from_str::<ApplicationName>(&wire)
                    .expect("the application name deserializes")
                    .as_str(),
                value
            );
            assert_eq!(
                serde_json::from_str::<ServiceName>(&wire)
                    .expect("the service name deserializes")
                    .as_str(),
                value
            );
            assert_eq!(
                serde_json::from_str::<VolumeName>(&wire)
                    .expect("the volume name deserializes")
                    .as_str(),
                value
            );
        }
        for value in [
            String::new(),
            "1a".into(),
            "a-".into(),
            "A".into(),
            "é".into(),
            "a".repeat(64),
        ] {
            let wire = serde_json::to_string(&value).expect("the value serializes");
            ApplicationName::parse(&value)
                .expect_err("`ApplicationName::parse` should be rejected");
            ServiceName::parse(&value).expect_err("`ServiceName::parse` should be rejected");
            VolumeName::parse(&value).expect_err("`VolumeName::parse` should be rejected");
            serde_json::from_str::<ApplicationName>(&wire)
                .expect_err("`serde_json::from_str` should be rejected");
            serde_json::from_str::<ServiceName>(&wire)
                .expect_err("`serde_json::from_str` should be rejected");
            serde_json::from_str::<VolumeName>(&wire)
                .expect_err("`serde_json::from_str` should be rejected");
        }
    }

    #[test]
    fn names_debug_as_their_quoted_value() {
        let name = ApplicationName::parse("notes").expect("the application name is valid");
        assert_eq!(format!("application {name:?}"), r#"application "notes""#);
    }
}
