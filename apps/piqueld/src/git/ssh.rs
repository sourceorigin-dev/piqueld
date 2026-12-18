//! Hosts Git reaches repositories on over SSH: the key it signs in with and
//! the host keys it trusts there, from the configuration file or saved
//! through the API. Repositories on other hosts use the daemon user's
//! `~/.ssh`.
use piqueld_config::SshHostConfig;
use piqueld_core::api::{SshHost, SshHostKey};
use piqueld_store::Store;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::Arc;
use zeroize::Zeroizing;

/// The SSH hosts Git signs in to: those the configuration file sets, which
/// take the place of any saved with the same host, then those saved
/// through the API.
pub(crate) struct SshHosts {
    /// Holds the saved hosts.
    store: Arc<Store>,
    /// The configuration file's `[[checkouts.ssh_hosts]]`.
    configured: Vec<SshHostConfig>,
}

impl SshHosts {
    /// The hosts saved in `store`, and none from the configuration file.
    pub(crate) const fn new(store: Arc<Store>) -> Self {
        Self {
            store,
            configured: Vec::new(),
        }
    }

    /// The same saved hosts, with the configuration file's `configured`
    /// first.
    #[must_use]
    pub(crate) fn configured(&self, configured: Vec<SshHostConfig>) -> Self {
        Self {
            store: Arc::clone(&self.store),
            configured,
        }
    }

    /// The configuration file's hosts.
    pub(crate) fn pinned(&self) -> &[SshHostConfig] {
        &self.configured
    }

    /// The configuration file's entry for `host`.
    pub(crate) fn pin(&self, host: &SshHost) -> Option<&SshHostConfig> {
        self.configured.iter().find(|pinned| pinned.host == *host)
    }

    /// What Git signs in to `url`'s host with, written to a new directory
    /// in `root`; `None` for a URL that isn't SSH, or a host neither the
    /// file nor the API sets. A failure to read or write the key is logged,
    /// and Git then uses the daemon user's `~/.ssh`.
    pub(crate) async fn identity(&self, root: &Path, url: &str) -> Option<SshIdentity> {
        let host = SshHost::of_repository(url)?;
        let identity = if let Some(pinned) = self.pin(&host) {
            SshIdentity::write(root, &host, &pinned.host_keys, pinned.private_key.expose())
        } else {
            match self.store.ssh_host_key(&host).await {
                Ok(Some((stored, key))) => {
                    SshIdentity::write(root, &host, &stored.host_keys, &key.private)
                }
                Ok(None) => return None,
                Err(error) => {
                    log_error!(WARN, error, %host, "the saved SSH host's key could not be read; using the daemon user's ~/.ssh");
                    return None;
                }
            }
        };
        match identity {
            Ok(identity) => Some(identity),
            Err(error) => {
                log_error!(WARN, error, %host, "the SSH host's key could not be written; using the daemon user's ~/.ssh");
                None
            }
        }
    }
}

/// An SSH host's key and trusted host keys, written for one Git command and
/// removed when dropped.
pub(crate) struct SshIdentity {
    /// Holds the key and `known_hosts` files.
    _directory: tempfile::TempDir,
    /// `GIT_SSH_COMMAND`: `ssh` with only this key, trusting only these
    /// host keys, without the user's configuration, agent or prompts.
    command: String,
}

impl SshIdentity {
    /// Writes `private_key` and `host_keys`, trusted on `host`, to a new
    /// directory only the daemon's user can read in `root`.
    ///
    /// # Errors
    /// Returns the file system error.
    pub(crate) fn write(
        root: &Path,
        host: &SshHost,
        host_keys: &[SshHostKey],
        private_key: &str,
    ) -> std::io::Result<Self> {
        let directory = tempfile::Builder::new().prefix(".ssh-").tempdir_in(root)?;
        let key = directory.path().join("key");
        let known_hosts = directory.path().join("known_hosts");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&key)?;
        let mut contents = Zeroizing::new(private_key.trim().to_owned());
        contents.push('\n');
        file.write_all(contents.as_bytes())?;
        let name = host.known_hosts_name();
        let mut trusted = (host_keys.iter())
            .map(|host_key| format!("{name} {host_key}"))
            .collect::<Vec<_>>()
            .join("\n");
        trusted.push('\n');
        std::fs::write(&known_hosts, trusted)?;
        let command = format!(
            "ssh -F /dev/null -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes -o StrictHostKeyChecking=yes -o GlobalKnownHostsFile=/dev/null -o UserKnownHostsFile={} -i {}",
            quoted(&known_hosts),
            quoted(&key)
        );
        Ok(Self {
            _directory: directory,
            command,
        })
    }

    /// Has `command`, a Git command, use this key and these host keys.
    pub(crate) fn apply(&self, command: &mut tokio::process::Command) {
        command.env("GIT_SSH_COMMAND", &self.command);
    }
}

/// `path` quoted for the shell Git runs `GIT_SSH_COMMAND` with.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

/// Why an OpenSSH program couldn't make, read or find a key.
#[derive(Debug, thiserror::Error)]
pub enum OpenSshError {
    /// The program couldn't run, or its files couldn't be written or read.
    #[error("could not run {program}")]
    Run {
        /// The program, such as `ssh-keygen`.
        program: &'static str,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// The program didn't answer within [`OpenSsh::TIMEOUT`].
    #[error("{program} didn't finish in time")]
    TimedOut {
        /// The program.
        program: &'static str,
    },
    /// The program refused, with what it printed.
    #[error("{program} failed: {stderr}")]
    Failed {
        /// The program.
        program: &'static str,
        /// What it printed on standard error, trimmed.
        stderr: String,
    },
    /// The host presented no key piqueld can trust.
    #[error("the host presented no SSH host key")]
    NoHostKeys,
}

/// The OpenSSH programs on the daemon's `PATH`, which make keys and read
/// hosts' keys.
pub(crate) struct OpenSsh;

impl OpenSsh {
    /// The longest one program may take.
    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

    /// A new Ed25519 key, commented `piqueld`.
    ///
    /// # Errors
    /// Returns [`OpenSshError`] when `ssh-keygen` fails.
    pub(crate) async fn generate() -> Result<piqueld_store::SshKeyPair, OpenSshError> {
        let program = "ssh-keygen";
        let run = |source| OpenSshError::Run { program, source };
        let directory = tempfile::tempdir().map_err(run)?;
        let key = directory.path().join("key");
        let mut command = tokio::process::Command::new(program);
        command
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "piqueld", "-f"])
            .arg(&key);
        Self::output(program, &mut command).await?;
        let private = Zeroizing::new(std::fs::read_to_string(&key).map_err(run)?);
        let public = std::fs::read_to_string(key.with_extension("pub")).map_err(run)?;
        Ok(piqueld_store::SshKeyPair {
            public: public.trim().to_owned(),
            private,
        })
    }

    /// `private`'s public half, checking it is an OpenSSH private key
    /// without a passphrase.
    ///
    /// # Errors
    /// Returns [`OpenSshError::Failed`] for another key, or when
    /// `ssh-keygen` can't run.
    pub(crate) async fn public_key(private: &str) -> Result<String, OpenSshError> {
        let program = "ssh-keygen";
        let run = |source| OpenSshError::Run { program, source };
        let directory = tempfile::tempdir().map_err(run)?;
        let key = directory.path().join("key");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&key)
            .map_err(run)?;
        let mut contents = Zeroizing::new(private.trim().to_owned());
        contents.push('\n');
        file.write_all(contents.as_bytes()).map_err(run)?;
        let mut command = tokio::process::Command::new(program);
        command.args(["-y", "-P", "", "-f"]).arg(&key);
        let public = Self::output(program, &mut command).await?;
        Ok(format!("{} piqueld", public.trim()))
    }

    /// The keys `host` presents now, read with `ssh-keyscan`: to check
    /// against the ones its owner publishes before trusting them.
    ///
    /// # Errors
    /// Returns [`OpenSshError`] when `ssh-keyscan` fails or finds none.
    pub(crate) async fn scan(host: &SshHost) -> Result<Vec<SshHostKey>, OpenSshError> {
        let program = "ssh-keyscan";
        let mut command = tokio::process::Command::new(program);
        command.args(["-T", "5"]);
        if let Some(port) = host.port() {
            command.args(["-p", port]);
        }
        command.arg("--").arg(host.name());
        let output = Self::output(program, &mut command).await?;
        let mut keys: Vec<_> = output
            .lines()
            .filter(|line| !line.starts_with('#'))
            .filter_map(|line| {
                let mut fields = line.split_whitespace().skip(1);
                let (kind, key) = (fields.next()?, fields.next()?);
                SshHostKey::parse(format!("{kind} {key}")).ok()
            })
            .collect();
        keys.sort();
        keys.dedup();
        if keys.is_empty() {
            return Err(OpenSshError::NoHostKeys);
        }
        Ok(keys)
    }

    /// `key`'s SHA-256 fingerprint as `ssh-keygen -l` shows it:
    /// `SHA256:<base64 without padding>`.
    pub(crate) fn fingerprint(key: &SshHostKey) -> String {
        use base64::Engine as _;
        use sha2::Digest as _;
        let blob = key.as_str().split_once(' ').map_or("", |(_, blob)| blob);
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(blob)
            .unwrap_or_default();
        let digest = sha2::Sha256::digest(decoded);
        format!(
            "SHA256:{}",
            base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
        )
    }

    /// Runs `command`, `program`, within [`Self::TIMEOUT`], returning its
    /// standard output.
    ///
    /// # Errors
    /// Returns [`OpenSshError`] when it can't run, times out or fails.
    async fn output(
        program: &'static str,
        command: &mut tokio::process::Command,
    ) -> Result<String, OpenSshError> {
        command
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(Self::TIMEOUT, command.output())
            .await
            .map_err(|_| OpenSshError::TimedOut { program })?
            .map_err(|source| OpenSshError::Run { program, source })?;
        if !output.status.success() {
            return Err(OpenSshError::Failed {
                program,
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use piqueld_store::Actor::Daemon;

    /// A saved host gets its own key and only its trusted host keys; other
    /// hosts and HTTPS URLs get nothing, leaving Git the user's `~/.ssh`.
    #[tokio::test]
    async fn a_saved_host_signs_in_with_its_key_and_trusts_only_its_host_keys() {
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let store = Arc::new(
            (Store::open_unsynced(directory.path().join("db")).await).expect("the store opens"),
        );
        let host = SshHost::parse("git.example.com:2222").expect("the host parses");
        let host_key = SshHostKey::parse(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl",
        )
        .expect("the host key parses");
        let key = OpenSsh::generate().await.expect("ssh-keygen makes a key");
        (store.put_ssh_host(Daemon, &host, &[host_key], &key).await).expect("the host is saved");
        let hosts = SshHosts::new(store);

        let identity = (hosts.identity(directory.path(), "ssh://git@git.example.com:2222/a.git"))
            .await
            .expect("the saved host has an identity");
        let files = std::fs::read_dir(directory.path())
            .expect("the root lists")
            .filter_map(Result::ok)
            .find(|entry| entry.file_name().to_string_lossy().starts_with(".ssh-"))
            .expect("the identity's directory exists")
            .path();
        assert_eq!(
            std::fs::read_to_string(files.join("known_hosts")).expect("known_hosts reads"),
            "[git.example.com]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n"
        );
        let mode = std::fs::metadata(files.join("key")).expect("the key exists");
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&mode.permissions()) & 0o777,
            0o600
        );
        assert!(identity.command.contains("StrictHostKeyChecking=yes"));
        drop(identity);
        assert!(!files.exists(), "the key is removed once Git ran");

        for other in ["git@git.example.com:a.git", "https://git.example.com/a.git"] {
            assert!(
                hosts.identity(directory.path(), other).await.is_none(),
                "{other}"
            );
        }
    }
}
