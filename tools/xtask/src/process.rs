//! Child processes that xtask stops together with their descendants.

use piqueld_core::wait;
use std::io::Write;
use std::process::{ExitCode, ExitStatus, Output};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::signal::unix::{SignalKind, signal};

/// A child process leading its own process group. Terminal signals reach only
/// xtask, which stops the whole group, so no build script, test, or daemon
/// child outlives it. A job dropped without being waited for, such as on an
/// error, is killed.
pub(crate) struct Job {
    /// The program's name, for errors.
    name: String,
    /// The child process.
    child: Child,
    /// Its process group, which is its pid.
    group: Pid,
}

/// How long a job that timed out or was interrupted may take to stop before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(30);

impl Job {
    /// Starts `command` as the leader of a new process group.
    pub(crate) fn spawn(command: &mut Command) -> Result<Self> {
        let name = command
            .as_std()
            .get_program()
            .to_string_lossy()
            .into_owned();
        let child = command
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("start {name}"))?;
        let id = child.id().context("the child has no process ID")?;
        let group = Pid::from_raw(i32::try_from(id)?).context("invalid process ID")?;
        Ok(Self { name, child, group })
    }

    /// Waits for the job to exit and returns its status.
    pub(crate) async fn wait(&mut self) -> Result<ExitStatus> {
        self.child
            .wait()
            .await
            .with_context(|| format!("wait for {}", self.name))
    }

    /// Waits for the job to exit. When `limit` elapses or a shutdown signal
    /// arrives first, stops it, allowing 30 seconds to exit, and fails.
    pub(crate) async fn finish(
        mut self,
        limit: Option<Duration>,
        shutdown: &mut Shutdown,
    ) -> Result<ExitStatus> {
        let reason = tokio::select! {
            status = self.wait() => return status,
            () = async {
                match limit {
                    Some(limit) => wait::pause(limit).await,
                    None => std::future::pending().await,
                }
            } => "timed out",
            () = shutdown.requested() => "was interrupted",
        };
        let name = self.name.clone();
        self.stop(STOP_GRACE).await?;
        bail!("{name} {reason}")
    }

    /// Asks the group to terminate, kills it after `grace`, and returns the
    /// leader's status. Descendants outliving the leader are killed too.
    pub(crate) async fn stop(mut self, grace: Duration) -> Result<ExitStatus> {
        self.signal(Signal::TERM);
        let status = if let Ok(status) = tokio::time::timeout(grace, self.child.wait()).await {
            status?
        } else {
            self.signal(Signal::KILL);
            self.wait().await?
        };
        self.signal(Signal::KILL);
        Ok(status)
    }

    /// Signals the group, which may already be gone.
    fn signal(&self, signal: Signal) {
        match kill_process_group(self.group, signal) {
            Ok(()) | Err(Errno::SRCH) => {}
            Err(error) => eprintln!("[xtask] could not signal the process group: {error}"),
        }
    }

    /// Copies the job's piped stderr to ours and, without color codes, to
    /// `log`, until the job closes it.
    pub(crate) fn tee_stderr(&mut self, mut log: std::fs::File) -> Result<()> {
        let stderr = self.child.stderr.take().context("stderr is not piped")?;
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = Vec::new();
            while reader
                .read_until(b'\n', &mut line)
                .await
                .is_ok_and(|n| n > 0)
            {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a closed stderr has nowhere to report its own failure"
                )]
                std::io::stderr().write_all(&line).ok();
                if let Err(error) = log.write_all(&strip_color(&line)) {
                    eprintln!("[xtask] could not write the job's log: {error}");
                }
                line.clear();
            }
        });
        Ok(())
    }
}

/// Removes ANSI escape sequences such as colors, `ESC [ ... m`.
fn strip_color(line: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(line.len());
    let mut bytes = line.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte == 0x1b {
            bytes
                .by_ref()
                .skip(1)
                .find(|byte| (0x40..=0x7e).contains(byte));
        } else {
            plain.push(byte);
        }
    }
    plain
}

/// The exit code that reports `status` to our caller.
pub(crate) fn exit_code(status: ExitStatus) -> ExitCode {
    status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from)
}

/// Runs `command` and returns its trimmed standard output, or an error
/// naming `name` when it can't start or fails, as [`checked_stdout`] does.
pub(crate) fn stdout(name: &str, command: &mut std::process::Command) -> Result<String> {
    let output = command.output().with_context(|| format!("run {name}"))?;
    checked_stdout(name, output)
}

/// The trimmed standard output of `name`, a finished command, or an error
/// with its status and standard error when it failed.
pub(crate) fn checked_stdout(name: &str, output: Output) -> Result<String> {
    ensure!(
        output.status.success(),
        "{name} failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)
        .with_context(|| format!("{name} printed invalid UTF-8"))?
        .trim()
        .to_owned())
}

/// SIGINT, SIGTERM, and SIGHUP, each asking xtask to stop its jobs and clean
/// up before exiting.
pub(crate) struct Shutdown {
    /// SIGINT.
    interrupt: tokio::signal::unix::Signal,
    /// SIGTERM.
    terminate: tokio::signal::unix::Signal,
    /// SIGHUP.
    hangup: tokio::signal::unix::Signal,
}

impl Shutdown {
    /// Starts listening for the signals; fails when one can't be registered.
    pub(crate) fn listen() -> Result<Self> {
        let listen = |kind| signal(kind).context("listen for signals");
        Ok(Self {
            interrupt: listen(SignalKind::interrupt())?,
            terminate: listen(SignalKind::terminate())?,
            hangup: listen(SignalKind::hangup())?,
        })
    }

    /// Resolves when a shutdown signal arrives.
    pub(crate) async fn requested(&mut self) {
        tokio::select! {
            _ = self.interrupt.recv() => {}
            _ = self.terminate.recv() => {}
            _ = self.hangup.recv() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn strip_color_keeps_text() {
        assert_eq!(
            super::strip_color(b"\x1b[1m\x1b[92m   Compiling\x1b[0m piqueld\n"),
            b"   Compiling piqueld\n"
        );
    }
}
