//! Hosts Git reaches repositories on over SSH: the key it signs in with and
//! the host keys it trusts there, from the configuration file or saved
//! through the API. Repositories on other hosts use the daemon user's
//! `~/.ssh`.
use piqueld_config::{CheckoutsConfig, SshHostConfig, SshRepositoryConfig};
use piqueld_core::api::{SshHost, SshHostKey, SshRepository};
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
    trust: Vec<SshHostConfig>,
    /// Configured repository credentials and their public keys.
    configured: Vec<(SshRepositoryConfig, String)>,
}

impl SshHosts {
    /// The hosts saved in `store`, with configured hosts taking precedence.
    pub(crate) async fn new(
        store: Arc<Store>,
        config: &CheckoutsConfig,
    ) -> Result<Self, super::SourcesError> {
        let mut configured = Vec::new();
        for entry in &config.ssh_repositories {
            let public = OpenSsh::public_key(entry.private_key.expose())
                .await
                .map_err(|error| {
                    super::SourcesError::SshKey(Box::new(entry.repository.clone()), error)
                })?;
            configured.push((entry.clone(), public));
        }
        Ok(Self {
            store,
            configured,
            trust: config.ssh_hosts.clone(),
        })
    }

    /// The configuration file's hosts with their public keys.
    pub(crate) fn pinned(&self) -> &[(SshRepositoryConfig, String)] {
        &self.configured
    }

    /// The configuration file's entry for `host`.
    pub(crate) fn trust(&self, host: &SshHost) -> Option<&[SshHostKey]> {
        self.trust
            .iter()
            .find(|pin| pin.host == *host)
            .map(|pin| pin.host_keys.as_slice())
    }

    /// The deploy key pinned for this repository.
    pub(crate) fn pin(&self, repo: &SshRepository) -> Option<&SshRepositoryConfig> {
        let id = repo.key();
        self.configured
            .iter()
            .map(|(pin, _)| pin)
            .find(|pin| pin.repository.key() == id)
    }

    /// What Git signs in to `url`'s host with, written to a new directory
    /// in `root`. Only unmanaged repositories use the daemon user's SSH settings.
    pub(crate) async fn identity(
        &self,
        root: &Path,
        url: &str,
        mut command: tokio::process::Command,
    ) -> Result<Option<SshIdentity>, super::GitError> {
        command.args(["ls-remote", "--get-url", "--", url]);
        let resolve: futures_util::future::BoxFuture<'_, _> =
            Box::pin(piqueld_docker::command::LoggedCommand::output(
                &mut command,
                "resolve Git repository URL",
                64 * 1024,
            ));
        let output = resolve.await?;
        let resolved = std::str::from_utf8(&output)
            .ok()
            .and_then(|line| line.strip_suffix('\n'))
            .ok_or(super::GitError::ResolveUrl)?;
        let target = SshRepository::parse(resolved).ok();
        if let Ok(original) = SshRepository::parse(url)
            && target.as_ref().map(SshRepository::key) != Some(original.key())
            && (self.pin(&original).is_some()
                || self
                    .store
                    .ssh_repository_key(&original)
                    .await
                    .map_err(|error| super::GitError::SshKey(Box::new(error)))?
                    .is_some())
        {
            return Err(super::GitError::SshRewrite);
        }
        let Some(repo) = target else {
            return Ok(None);
        };
        let host = repo.host();
        let trust = self.trust(host);
        let identity = if let Some(pinned) = self.pin(&repo) {
            SshIdentity::write(
                root,
                host,
                trust.ok_or(super::GitError::MissingTrust)?,
                pinned.private_key.expose(),
            )
        } else {
            let Some((keys, private)) = self
                .store
                .ssh_repository_key(&repo)
                .await
                .map_err(|error| super::GitError::SshKey(Box::new(error)))?
            else {
                return Ok(None);
            };
            let keys = trust.unwrap_or(&keys);
            if keys.is_empty() {
                return Err(super::GitError::MissingTrust);
            }
            SshIdentity::write(root, host, keys, &private)
        };
        identity.map(Some).map_err(super::GitError::SshIdentity)
    }
}

/// An SSH host's key and trusted host keys, written for one Git command and
/// removed when dropped.
pub(crate) struct SshIdentity {
    /// Holds the key and `known_hosts` files.
    directory: tempfile::TempDir,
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
        let directory = tempfile::Builder::new()
            .prefix(".ssh-")
            .permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .tempdir_in(root)?;
        let key = directory.path().join("key");
        let known_hosts = directory.path().join("known_hosts");
        OpenSsh::write_key(&key, private_key)?;
        let dotted = match host.port() {
            Some(port) => format!("[{}.]:{port}", host.name()),
            None => format!("{}.", host.name()),
        };
        let name = format!("{},{dotted}", host.known_hosts_name());
        let mut trusted = (host_keys.iter())
            .map(|host_key| format!("{name} {host_key}"))
            .collect::<Vec<_>>()
            .join("\n");
        trusted.push('\n');
        std::fs::write(&known_hosts, trusted)?;
        Ok(Self { directory })
    }

    /// The SSH command using only this key and these trusted host keys.
    fn command(&self) -> String {
        let path = |file: &str| {
            let path = self.directory.path().join(file);
            let escaped = path
                .display()
                .to_string()
                .replace('%', "%%")
                .replace('\\', r"\\")
                .replace('"', r#"\""#)
                .replace('\'', r"'\''");
            format!(r#"'"{escaped}"'"#)
        };
        format!(
            "ssh -F /dev/null -o IdentitiesOnly=yes -o IdentityAgent=none -o BatchMode=yes -o StrictHostKeyChecking=yes -o GlobalKnownHostsFile=/dev/null -o UserKnownHostsFile={} -o IdentityFile={}",
            path("known_hosts"),
            path("key")
        )
    }

    /// Has `command`, a Git command, use this key and these host keys.
    pub(crate) fn apply(&self, command: &mut tokio::process::Command) {
        command
            .env("GIT_ALLOW_PROTOCOL", super::GitTransport::Ssh.as_str())
            .env("GIT_SSH_COMMAND", self.command());
    }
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

    /// Writes a private key with the final newline OpenSSH expects.
    fn write_key(path: &Path, private: &str) -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        for line in private.trim().lines() {
            writeln!(file, "{line}")?;
        }
        Ok(())
    }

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
        Self::write_key(&key, private).map_err(run)?;
        let mut command = tokio::process::Command::new(program);
        command.args(["-y", "-P", "", "-f"]).arg(&key);
        let public = Self::output(program, &mut command).await?;
        Ok(public
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" "))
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
            .filter_map(|line| host.host_keys(line).ok())
            .flatten()
            .collect();
        keys.sort();
        keys.dedup();
        if keys.is_empty() {
            return Err(OpenSshError::NoHostKeys);
        }
        Ok(keys)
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
    use crate::git::Checkout;
    use piqueld_store::Actor::Daemon;

    /// Only the saved repository receives its deploy key.
    #[tokio::test]
    async fn deploy_keys_are_scoped_to_one_repository_on_the_host() {
        let directory = tempfile::tempdir().expect("the temp dir is created");
        let store = Arc::new(
            (Store::open_unsynced(directory.path().join("db")).await).expect("the store opens"),
        );
        let repo = SshRepository::parse("ssh://git@git.example.com:2222/a.git")
            .expect("the repository parses");
        let host_key = SshHostKey::parse(
            "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl",
        )
        .expect("the host key parses");
        let key = OpenSsh::generate().await.expect("ssh-keygen makes a key");
        (store
            .put_ssh_repository(
                Daemon,
                &repo,
                Some(&[host_key]),
                piqueld_store::SshKeyChange::Create(key),
            )
            .await)
            .expect("the repository is saved");
        let hosts = SshHosts::new(store, &CheckoutsConfig::default())
            .await
            .expect("the hosts load");

        let identity = (hosts.identity(directory.path(), repo.as_str(), Checkout::command()))
            .await
            .expect("prepare the key")
            .expect("the saved repository has an identity");
        let files = identity.directory.path().to_owned();
        assert_eq!(
            std::fs::read_to_string(files.join("known_hosts")).expect("known_hosts reads"),
            "[git.example.com]:2222,[git.example.com.]:2222 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl\n"
        );
        let mode = std::fs::metadata(files.join("key")).expect("the key exists");
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&mode.permissions()) & 0o777,
            0o600
        );
        assert!(identity.command().contains("StrictHostKeyChecking=yes"));
        drop(identity);
        assert!(!files.exists(), "the key is removed once Git ran");

        let root = directory.path().join("repository");
        std::fs::create_dir(&root).expect("the empty clone destination exists");
        let config = directory.path().join("config");
        std::fs::write(
            directory.path().join("redirect"),
            format!(
                "[url \"ssh://git@git.example.com:2222/b.git\"]\n    insteadOf = {}\n",
                repo.as_str()
            ),
        )
        .expect("write conditional rewrite");
        for condition in [
            "gitdir:**/repository/.git".to_owned(),
            format!("hasconfig:remote.*.url:{}", repo.as_str()),
        ] {
            std::fs::write(
                &config,
                format!("[includeIf \"{condition}\"]\n    path = ./redirect\n"),
            )
            .expect("write conditional config");
            let mut context = Checkout::clone_context(&root, repo.as_str());
            context.env("GIT_CONFIG_GLOBAL", &config);
            assert!(
                matches!(
                    hosts
                        .identity(directory.path(), repo.as_str(), context)
                        .await,
                    Err(crate::git::GitError::SshRewrite)
                ),
                "{condition}"
            );
        }

        for other in [
            "ssh://git@git.example.com:2222/b.git",
            "ssh://other@git.example.com:2222/a.git",
            "git@git.example.com:a.git",
            "https://git.example.com/a.git",
        ] {
            assert!(
                hosts
                    .identity(directory.path(), other, Checkout::command())
                    .await
                    .expect("unmanaged")
                    .is_none(),
                "{other}"
            );
        }
    }
}
