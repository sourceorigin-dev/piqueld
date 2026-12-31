//! Opt-in `SELinux` policy for Fedora script installations.

use super::{Layout, SERVICE, run};
use anyhow::{Context, Result, ensure};
use piqueld_config::DaemonConfig;
use std::fs;
use std::io::{self, IsTerminal as _, Write as _};
use std::path::Path;
use std::process::Command;

/// The override installed alongside the policy.
const OVERRIDE: &str = "/etc/systemd/system/piqueld.service.d/selinux.conf";

/// A host policy action, independent of the daemon's availability.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Ask before first startup, leaving the restart to the installer.
    Offer,
    /// Install or repair the module and labels.
    Install,
    /// Remove the installed module and restore distribution labels.
    Remove,
}

impl Policy {
    /// Takes the update lock and applies the policy change after confirmation
    /// unless `yes` skips the prompt. The installer handles its own restart.
    /// Other changes restart piqueld here.
    ///
    /// # Errors
    /// Fails if the lock is busy or the change cannot be approved or applied.
    /// First-time installation offers skip unsupported hosts.
    pub fn apply(self, config: &DaemonConfig, yes: bool) -> Result<()> {
        let mut out = io::stdout();
        let layout = Layout::script();
        let build = if self == Self::Offer {
            let binary = std::env::current_exe()?;
            let directory = binary.parent().context("missing release directory")?;
            ensure!(
                directory.parent() == Some(layout.builds.canonicalize()?.as_path()),
                "run the installer from a script release"
            );
            directory.to_owned()
        } else {
            layout.build("current")
        };
        let installed = Path::new(OVERRIDE);
        let managed = installed.try_exists()?;
        let offer = self == Self::Offer;
        if offer && !managed && !io::stdin().is_terminal() {
            writeln!(
                out,
                "SELinux policy unchanged. Review it later with sudo piqueld doctor --fix."
            )?;
            return Ok(());
        }
        ensure!(
            rustix::process::geteuid().is_root(),
            "policy changes require root. Run sudo piqueld doctor --fix or --remove"
        );
        let _lock = layout.lock()?;
        let check = self.supported(config, &build, managed);
        if offer
            && !managed
            && let Err(error) = &check
        {
            writeln!(
                out,
                "SELinux policy unchanged. {error:#}. See https://docs.piqueld.dev/user/getting-started/selinux.html"
            )?;
            return Ok(());
        }
        let loaded = check?;
        let drop_in = build.join("selinux.conf");
        let mut approved = false;
        if managed {
            let previous = fs::read_to_string(installed)?;
            let wanted = fs::read_to_string(&drop_in)?;
            approved = previous == wanted;
            ensure!(
                approved || Self::unit(&previous) == Self::unit(&wanted),
                "{OVERRIDE} differs from this release. Review the local override before changing it"
            );
            if !approved && self != Self::Remove {
                writeln!(
                    out,
                    "The policy rules have changed. Review the new permissions before continuing."
                )?;
            }
        }
        ensure!(
            managed || self != Self::Remove,
            "no piqueld SELinux override to remove"
        );
        if self == Self::Remove {
            writeln!(
                out,
                "Remove the piqueld SELinux policy, restore default labels and restart piqueld. Private routes and Docker access may stop working."
            )?;
        } else {
            writeln!(
                out,
                "Install the Fedora SELinux policy and reset labels on piqueld and its gateway and telemetry mounts. The daemon runs in its own unconfined domain. Containers in container_t can connect to piqueld's Unix sockets if file permissions and mounts allow it."
            )?;
            if !offer {
                writeln!(out, "This restarts piqueld.")?;
            }
        }
        if !(yes || offer && approved) {
            ensure!(
                io::stdin().is_terminal(),
                if offer {
                    "review the policy on a terminal. The installer cannot approve changed permissions with --yes"
                } else {
                    "review the policy on a terminal or confirm the change with --yes"
                }
            );
            write!(out, "Continue? [y/N] ")?;
            out.flush()?;
            let mut answer = String::new();
            io::stdin().read_line(&mut answer)?;
            if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                ensure!(
                    !(managed && offer),
                    "the new SELinux rules were declined. The previous policy remains installed"
                );
                writeln!(out, "SELinux policy unchanged.")?;
                return Ok(());
            }
        }
        if self == Self::Remove {
            layout.systemctl(&["stop", SERVICE])?;
            if loaded && let Err(error) = Self::unload() {
                layout
                    .systemctl(&["start", SERVICE])
                    .with_context(|| format!("restart after policy removal failed: {error:#}"))?;
                return Err(error);
            }
            Self::restore_labels(&layout, installed).context(
                "piqueld is stopped. Fix the error and retry sudo piqueld doctor --remove",
            )?;
        } else {
            let staged = installed.with_extension("new");
            run(Command::new("install")
                .arg("-Dm644")
                .arg(drop_in)
                .arg(&staged))?;
            Self::load(&build)?;
            if let Err(error) = fs::rename(staged, installed) {
                if !loaded {
                    Self::unload().with_context(|| format!("could not install {OVERRIDE}: {error}. Could not undo the module installation"))?;
                }
                return Err(error).context(
                    "could not activate the SELinux override. Retry sudo piqueld doctor --fix",
                );
            }
            Self::label_mounts()?;
        }
        layout.systemctl(&["daemon-reload"]).context(
            "reload the unit with sudo systemctl daemon-reload before restarting piqueld",
        )?;
        if !offer {
            layout.systemctl(&["restart", SERVICE]).context("check sudo systemctl status piqueld --no-pager -l before retrying sudo systemctl restart piqueld")?;
            if self == Self::Remove {
                writeln!(out, "Removed the SELinux policy and restarted piqueld.")?;
            } else {
                writeln!(
                    out,
                    "Run sudo piqueld doctor once the service starts. Restart any connector still waiting for its socket."
                )?;
            }
        }
        Ok(())
    }

    fn unload() -> Result<()> {
        run(Command::new("semodule").args(["-r", "piqueld"]))
    }

    fn restore_labels(layout: &Layout, installed: &Path) -> Result<()> {
        run(Command::new("restorecon").arg("-RFx").arg(&layout.builds))?;
        Self::label_mounts()?;
        fs::remove_file(installed).with_context(|| format!("remove {OVERRIDE}"))
    }

    fn label_mounts() -> Result<()> {
        run(Command::new("restorecon").args([
            "-RFxi",
            "/var/lib/piqueld/ingress",
            "/var/lib/piqueld/telemetry",
        ]))
    }

    /// Checks the host and release and reports whether the module is installed.
    fn supported(self, config: &DaemonConfig, build: &Path, managed: bool) -> Result<bool> {
        ensure!(
            Path::new("/sys/fs/selinux/enforce").try_exists()?,
            "SELinux is disabled"
        );
        if self != Self::Remove {
            ensure!(
                config.server.data_dir == Path::new("/var/lib/piqueld"),
                "the policy covers only /var/lib/piqueld"
            );
            ensure!(
                build.join("piqueld.pp").is_file() && build.join("selinux.conf").is_file(),
                "this build has no bundled SELinux policy. Install a release with install.sh"
            );
            if !managed {
                let os = fs::read_to_string("/etc/os-release")?;
                let value = |key: &str| {
                    os.lines()
                        .find_map(|line| line.strip_prefix(key))
                        .map(|v| v.trim_matches('"'))
                };
                ensure!(
                    matches!(value("ID="), Some("fedora" | "bazzite"))
                        && value("VERSION_ID=") == Some("45"),
                    "the bundled module targets Fedora 45 and Bazzite 45"
                );
            }
            ensure!(
                fs::read_to_string("/etc/selinux/config")?
                    .lines()
                    .any(|line| line.trim() == "SELINUXTYPE=targeted"),
                "the module requires targeted policy"
            );
        }
        let modules = Command::new("semodule")
            .arg("-l")
            .output()
            .context("install policycoreutils for semodule")?;
        ensure!(
            modules.status.success(),
            "semodule -l failed: {}",
            String::from_utf8_lossy(&modules.stderr).trim()
        );
        let modules = std::str::from_utf8(&modules.stdout)?;
        let has = |name| {
            modules
                .lines()
                .any(|line| line.split_whitespace().next() == Some(name))
        };
        ensure!(
            self == Self::Remove || has("container"),
            "install container-selinux first"
        );
        let loaded = has("piqueld");
        ensure!(
            !loaded || managed,
            "a separate piqueld module is installed. Review it before replacing it"
        );
        Ok(loaded)
    }

    /// Returns the systemd settings without the policy fingerprint.
    fn unit(contents: &str) -> &str {
        contents
            .strip_prefix("# Policy SHA256 ")
            .and_then(|line| line.split_once('\n'))
            .map_or(contents, |(_, unit)| unit)
    }

    /// Loads the `SELinux` module for `version` only on script installations
    /// with an installed override and a bundled module. Fails if the overrides
    /// differ, cannot be read, or the module cannot be loaded.
    pub(super) fn refresh(layout: &Layout, version: &str) -> Result<()> {
        let build = layout.build(version);
        if layout.is_managed()
            || !Path::new(OVERRIDE).try_exists()?
            || !build.join("piqueld.pp").try_exists()?
        {
            return Ok(());
        }
        ensure!(
            fs::read(OVERRIDE)? == fs::read(build.join("selinux.conf"))?,
            "the SELinux policy or systemd override has changed. Review the new release and run the interactive installer to approve it"
        );
        Self::load(&build)
            .context("could not prepare the new policy. The running service has not been restarted")
    }

    /// Loads the release's module into the targeted policy.
    fn load(build: &Path) -> Result<()> {
        run(Command::new("semodule")
            .arg("-i")
            .arg(build.join("piqueld.pp")))
        .context("install piqueld's SELinux module")
    }
}
