//! Host checks for `piqueld doctor`, including when the daemon cannot start.

use anyhow::{Context, Result, ensure};
use piqueld_client::{ClientError, TransportFailure};
use piqueld_config::{DaemonConfig, runtime_dir::SOCKET_NAME};
use piqueld_core::api::{
    CheckState, CheckStatus, DependencyStatus, ReadinessStatus, SystemCheck, SystemCheckId,
};
use std::fs;
use std::io::{self, Write as _};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// Time allowed for the daemon's installation checks.
pub(crate) const CHECK_TIMEOUT: Duration = Duration::from_secs(20);

/// Prints the host and daemon checks for `config`.
///
/// # Errors
/// Fails if a check fails, the dashboard HTTPS probe warns, or the local
/// daemon cannot answer.
pub async fn check(config: &DaemonConfig) -> Result<()> {
    let mut out = io::stdout();
    let mut failed = false;
    if Path::new("/sys/fs/selinux/enforce").try_exists()? {
        let mode = fs::read_to_string("/sys/fs/selinux/enforce")?;
        writeln!(
            out,
            "SELinux is {}",
            if mode.trim() == "1" {
                "enforcing"
            } else {
                "permissive"
            }
        )?;
        let issues = labels(&config.server.data_dir);
        for issue in &issues {
            writeln!(out, "  failed  {issue}")?;
        }
        if issues.is_empty() {
            writeln!(out, "  ok  No unexpected SELinux labels found.")?;
        } else {
            writeln!(
                out,
                "On a standard Fedora 45 or Bazzite 45 script installation, review the policy with sudo piqueld doctor --fix. See https://docs.piqueld.dev/user/getting-started/selinux.html"
            )?;
            failed = true;
        }
        match check_service() {
            Ok(()) => writeln!(out, "  ok  SELinux allows Caddy to connect to piqueld.")?,
            Err(error) => {
                writeln!(out, "  failed  {error:#}")?;
                failed = true;
            }
        }
    }
    let socket = config.server.runtime_dir.join(SOCKET_NAME);
    writeln!(out, "Checking the local daemon at {}", socket.display())?;
    let client = piqueld_client::Client::unix(&socket)?.with_timeout(CHECK_TIMEOUT);
    let (checks, readiness) = tokio::join!(client.system_checks(), client.system_readiness());
    if let Err(ClientError::Transport {
        kind: TransportFailure::Connect(_),
        ..
    }) = &checks
        && readiness.is_err()
    {
        writeln!(
            out,
            "Run sudo systemctl status piqueld --no-pager -l on the host. If the service is missing, rerun the installer."
        )?;
    }
    match checks {
        Ok(checks) => {
            for check in checks
                .all()
                .filter(|check| check.status != CheckStatus::Skip)
            {
                writeln!(
                    out,
                    "  {}  {} — {}",
                    check.state_label(),
                    check.id.label(),
                    check.message
                )?;
                if let Some(step) = &check.next_step {
                    writeln!(out, "    {step}")?;
                }
            }
            failed |= checks.failed() || checks.all().any(is_dashboard_probe_warning);
        }
        Err(error) => {
            writeln!(out, "  failed  Installation checks — {error}")?;
            failed = true;
        }
    }
    match readiness {
        Ok(ready) => {
            for (name, status) in dependencies(&ready) {
                if let DependencyStatus::Failed { message } = status {
                    writeln!(out, "  failed  {name} — {message}")?;
                    failed = true;
                }
            }
        }
        Err(error) => {
            writeln!(out, "  failed  Deployment readiness — {error}")?;
            failed = true;
        }
    }
    ensure!(
        !failed,
        "one or more checks failed. Follow the steps above and rerun sudo piqueld doctor"
    );
    Ok(())
}

/// Deployment dependencies, in the order the operator can fix them.
fn dependencies(ready: &ReadinessStatus) -> [(&'static str, &DependencyStatus); 3] {
    [
        ("Database", &ready.database),
        ("Docker Engine", &ready.docker),
        ("Swarm", &ready.swarm),
    ]
}

/// Whether the dashboard HTTPS probe returned a warning.
fn is_dashboard_probe_warning(check: &SystemCheck) -> bool {
    check.id == SystemCheckId::PublicUrl
        && check.status == CheckStatus::Warn
        && check.action.is_none()
}

/// Summarises the local checks that still need attention after a restart.
pub(crate) async fn after_restart(client: &piqueld_client::Client) -> Option<String> {
    let (checks, readiness) = tokio::join!(client.system_checks(), client.system_readiness());
    let mut problems = Vec::new();
    match readiness {
        Ok(ready) => {
            for (name, status) in dependencies(&ready) {
                if matches!(status, DependencyStatus::Failed { .. }) {
                    problems.push(name);
                }
            }
        }
        Err(error) => {
            log_error!(
                WARN,
                error,
                "could not read deployment readiness after restart"
            );
            problems.push("deployment readiness unavailable");
        }
    }
    let advice = if problems.is_empty() {
        "Run piquelctl doctor for details and next steps."
    } else {
        "Run sudo piqueld doctor on the host for deployment readiness and installation checks."
    };
    match checks {
        Ok(checks) => {
            for check in checks.all() {
                let failed = check.status == CheckStatus::Fail
                    || is_dashboard_probe_warning(check)
                    || (check.status == CheckStatus::Warn
                        && check.state != Some(CheckState::Pending)
                        && check.id != SystemCheckId::PublicUrl);
                if failed && !problems.contains(&check.id.label()) {
                    problems.push(check.id.label());
                }
            }
        }
        Err(error) => {
            log_error!(
                WARN,
                error,
                "could not run installation checks after restart"
            );
            problems.push("installation checks unavailable");
        }
    }
    if problems.is_empty() {
        return None;
    }
    Some(format!(
        "piqueld started, but these checks need attention: {}. {advice}",
        problems.join(", ")
    ))
}

/// Reports unexpected labels on the service and existing container mounts.
fn labels(data: &Path) -> Vec<String> {
    let mut issues = Vec::new();
    let mut check = |path: &Path, expected: &str| {
        if let Err(error) = check_label(path, expected) {
            issues.push(format!("{} — {error:#}", path.display()));
        }
    };
    let binary = Path::new("/usr/local/lib/piqueld/current/piqueld");
    check(binary, "piqueld_exec_t");
    let ingress = data.join("ingress");
    for name in [
        "config",
        "tailscale/run/tailscaled.sock",
        "config/caddy/autosave.json",
        "data",
        "control",
        "control/dashboard.sock",
        "control/traffic.sock",
        "tailscale/state",
        "tailscale/run",
        "tailscale/config",
        "tailscale/config/serve.json",
    ] {
        check(&ingress.join(name), "container_file_t");
    }
    for name in ["tunnel", "tunnel/config.json", "tunnel/credentials.json"] {
        check(&ingress.join(name), "container_ro_file_t");
    }
    if let Err(error) = crate::telemetry::Sockets::new(data)
        .visit_receiver_paths(|path| check(path, "container_file_t"))
    {
        issues.push(format!(
            "Could not inspect telemetry receivers under {}: {error}",
            data.display()
        ));
    }
    issues
}

/// Tests the gateway's socket permission against the running service's context.
fn check_service() -> Result<()> {
    let output = Command::new("systemctl")
        .args(["show", "piqueld", "--property=MainPID", "--value"])
        .output()
        .context("run systemctl show piqueld")?;
    ensure!(
        output.status.success(),
        "systemctl show piqueld failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    let pid = std::str::from_utf8(&output.stdout)?
        .trim()
        .parse::<u32>()
        .context("read MainPID from systemctl show piqueld")?;
    ensure!(
        pid != 0,
        "piqueld has no main process. Run sudo systemctl status piqueld"
    );
    let context = fs::read_to_string(format!("/proc/{pid}/attr/current"))?;
    let context = context.trim_end_matches(['\0', '\n']);
    let domain = context
        .split(':')
        .nth(2)
        .context("missing SELinux domain")?;
    ensure!(
        domain != "init_t",
        "piqueld runs as init_t. SELinux can block Docker and outbound HTTPS even when curl works in your shell."
    );
    let access = Command::new("selinux_check_access")
        .args([
            "system_u:system_r:container_t:s0",
            context,
            "unix_stream_socket",
            "connectto",
        ])
        .output()
        .context("run selinux_check_access from libselinux-utils to check Caddy socket access")?;
    ensure!(
        access.status.success(),
        "Caddy socket access (container_t to {domain}) failed. Relabelling dashboard.sock alone cannot grant connectto. {}",
        String::from_utf8_lossy(&access.stderr).trim()
    );
    Ok(())
}

/// Checks the `SELinux` type at `path` without following a final symlink.
/// Skips missing paths and fails on unreadable labels or a type other than `expected`.
fn check_label(path: &Path, expected: &str) -> Result<()> {
    let mut buffer = [0_u8; 1024];
    let len = match rustix::fs::lgetxattr(path, "security.selinux", &mut buffer[..]) {
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        result => result.context("read SELinux label")?,
    };
    let label = std::str::from_utf8(&buffer[..len])?
        .split(':')
        .nth(2)
        .context("missing SELinux type")?;
    ensure!(label == expected, "found {label}, expected {expected}");
    Ok(())
}
