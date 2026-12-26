//! Shared process execution for Git and Docker, retaining only diagnostic tails.
use piqueld_core::ErrorChain as _;
use std::{
    collections::VecDeque,
    io,
    os::fd::{AsFd as _, OwnedFd},
    process::Stdio,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};

/// Each command owns a process group, so cancellation also stops helpers such
/// as Git transports and Docker build plugins before the caller releases its slot.
/// Dropping the guard kills the group, unless it was disarmed by clearing the
/// PID, and blocks until the processes holding its standard error have exited,
/// at most [`Self::EXIT`].
struct ProcessGroup {
    /// The group's PID, or `None` once the command exited.
    id: Option<rustix::process::Pid>,
    /// The read end of the group's standard error.
    stderr: OwnedFd,
}

impl ProcessGroup {
    /// Longest that dropping the guard waits for a killed group to exit.
    const EXIT: rustix::event::Timespec = rustix::event::Timespec {
        tv_sec: 5,
        tv_nsec: 0,
    };
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        use rustix::event::{PollFd, PollFlags, poll};

        let Some(id) = self.id else {
            return;
        };
        if let Err(error) = rustix::process::kill_process_group(id, rustix::process::Signal::KILL)
            && error != rustix::io::Errno::SRCH
        {
            tracing::warn!(error = %error.chain_line(), "failed to stop command process group");
            return;
        }
        let mut closed = [PollFd::new(&self.stderr, PollFlags::empty())];
        match rustix::io::retry_on_intr(|| poll(&mut closed, Some(&Self::EXIT))) {
            Ok(0) => tracing::warn!("a killed command process group is still running"),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(error = %error.chain_line(), "failed to await a killed command process group");
            }
        }
    }
}

/// Where a command streams its output as it runs, such as a build's
/// durable log.
#[async_trait::async_trait]
pub trait OutputLog: Send + Sync {
    /// Reports a change in what the image build is waiting for.
    ///
    /// # Errors
    /// The change could not be recorded.
    async fn waiting(&self, _reason: piqueld_core::timeline::WaitReason) -> Result<(), LogError> {
        Ok(())
    }

    /// Appends `bytes` the command wrote to `stream`. They end on a character
    /// boundary unless the command wrote invalid UTF-8.
    ///
    /// # Errors
    /// The output couldn't be recorded; the command then fails rather than
    /// silently losing it.
    async fn append(
        &self,
        bytes: &[u8],
        stream: piqueld_core::api::LogStream,
    ) -> Result<(), LogError>;
}

/// An [`OutputLog`] that could not record output.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct LogError(Box<dyn std::error::Error + Send + Sync>);

impl LogError {
    /// Wraps the failure `source` of a log's storage.
    pub fn new(source: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self(Box::new(source))
    }
}

/// Why a command's output could not be read or recorded.
#[derive(Debug, thiserror::Error)]
pub enum OutputError {
    /// Reading the output failed.
    #[error(transparent)]
    Read(#[from] io::Error),
    /// The output exceeded its limit.
    #[error(transparent)]
    Limit(#[from] OutputLimit),
    /// The log could not record the output.
    #[error(transparent)]
    Log(#[from] LogError),
}

/// Why a command did not complete.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    /// The command could not start.
    #[error("{operation}")]
    Spawn {
        /// What the command was for.
        operation: &'static str,
        /// The failure to start.
        #[source]
        source: io::Error,
    },
    /// The started command's process group or output pipe was unavailable.
    #[error("capture command {0}")]
    Capture(&'static str),
    /// The command's output could not be read or recorded.
    #[error("{operation}")]
    Output {
        /// What the command was for.
        operation: &'static str,
        /// The failure.
        #[source]
        source: OutputError,
    },
    /// The command's exit could not be awaited.
    #[error("{operation}")]
    Wait {
        /// What the command was for.
        operation: &'static str,
        /// The failure.
        #[source]
        source: io::Error,
    },
    /// The command exited unsuccessfully.
    #[error(transparent)]
    Failed(#[from] CommandFailure),
}

impl CommandError {
    /// How the command failed, if it ran and exited unsuccessfully.
    #[must_use]
    pub fn failure(&self) -> Option<&CommandFailure> {
        match self {
            Self::Failed(failure) => Some(failure),
            CommandError::Spawn { .. }
            | CommandError::Capture(_)
            | CommandError::Output { .. }
            | CommandError::Wait { .. } => None,
        }
    }

    /// The limit [`LoggedCommand::output`] enforced, if the output exceeded it.
    #[must_use]
    pub fn limit(&self) -> Option<&OutputLimit> {
        match self {
            Self::Output {
                source: OutputError::Limit(limit),
                ..
            } => Some(limit),
            Self::Spawn { .. }
            | Self::Capture(_)
            | Self::Output { .. }
            | Self::Wait { .. }
            | Self::Failed(_) => None,
        }
    }
}

/// Namespace for running external commands with bounded output capture.
pub struct LoggedCommand;

/// Typed facts are safe to expose; output tails remain internal diagnostics.
#[derive(Debug, thiserror::Error)]
#[error("{operation} failed ({status}):\nstdout: {stdout}\nstderr: {stderr}")]
pub struct CommandFailure {
    /// What the command was for, such as `clone Git repository`.
    pub operation: &'static str,
    /// How the command exited.
    pub status: std::process::ExitStatus,
    /// The tail of what it printed on stdout.
    stdout: String,
    /// The tail of what it printed on stderr.
    stderr: String,
}

/// The output tails of a [`CommandFailure`], apart, as a log field records
/// them.
#[derive(Debug)]
pub struct Streams<'a> {
    /// The tail of what the command printed on stdout.
    pub stdout: &'a str,
    /// The tail of what it printed on stderr.
    pub stderr: &'a str,
}

impl CommandFailure {
    /// Its stdout and stderr tails, apart.
    #[must_use]
    pub fn streams(&self) -> Streams<'_> {
        Streams {
            stdout: &self.stdout,
            stderr: &self.stderr,
        }
    }
}

/// A command printed more than [`LoggedCommand::output`] reads.
#[derive(Debug, thiserror::Error)]
#[error("output exceeds {0} bytes")]
pub struct OutputLimit(pub usize);

impl LoggedCommand {
    /// Bytes of each output stream retained for failure diagnostics.
    const TAIL_BYTES: usize = 8192;

    /// Drain both streams concurrently with a fixed memory bound, streaming them
    /// into `log` when supplied. A non-zero exit returns a [`CommandFailure`] with
    /// the last `TAIL_BYTES` of each stream. The command runs in its own process
    /// group. Dropping this future before the command exits kills the group and
    /// blocks the thread until it has exited, for at most five seconds.
    /// Error tails stay in internal diagnostics, never the public API response.
    ///
    /// # Errors
    /// The command can't start, exits unsuccessfully ([`CommandFailure`]), or
    /// its output can't be read or recorded.
    pub async fn run_recorded(
        command: &mut Command,
        operation: &'static str,
        log: Option<&dyn OutputLog>,
    ) -> Result<(), CommandError> {
        let stdout =
            |stdout| Self::tail_recorded(stdout, log, piqueld_core::api::LogStream::Stdout);
        Self::run_in_group(command, operation, stdout, log)
            .await
            .map(drop)
    }

    /// Runs a command like [`Self::run_recorded`], without a log, and returns
    /// its whole standard output. More than `limit` bytes is an
    /// [`OutputLimit`] error.
    ///
    /// # Errors
    /// The errors of [`Self::run_recorded`], and [`OutputLimit`].
    pub async fn output(
        command: &mut Command,
        operation: &'static str,
        limit: usize,
    ) -> Result<Vec<u8>, CommandError> {
        let stdout = async |stdout: tokio::process::ChildStdout| -> Result<Vec<u8>, OutputError> {
            let mut output = Vec::new();
            stdout
                .take(u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1))
                .read_to_end(&mut output)
                .await?;
            if output.len() > limit {
                return Err(OutputLimit(limit).into());
            }
            Ok(output)
        };
        Self::run_in_group(command, operation, stdout, None).await
    }

    /// Runs a command in its own process group, reading its standard output
    /// with `read_stdout` and the last `TAIL_BYTES` of its standard error,
    /// streamed into `log` when supplied. Returns what `read_stdout` read.
    async fn run_in_group<F: Future<Output = Result<Vec<u8>, OutputError>>>(
        command: &mut Command,
        operation: &'static str,
        read_stdout: impl FnOnce(tokio::process::ChildStdout) -> F,
        log: Option<&dyn OutputLog>,
    ) -> Result<Vec<u8>, CommandError> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .process_group(0)
            .spawn()
            .map_err(|source| CommandError::Spawn { operation, source })?;
        let id = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(rustix::process::Pid::from_raw)
            .ok_or(CommandError::Capture("process group"))?;
        let stdout = child.stdout.take().ok_or(CommandError::Capture("stdout"))?;
        let stderr = child.stderr.take().ok_or(CommandError::Capture("stderr"))?;
        let mut group = ProcessGroup {
            id: Some(id),
            stderr: (stderr.as_fd().try_clone_to_owned()).map_err(|source| {
                CommandError::Output {
                    operation,
                    source: source.into(),
                }
            })?,
        };
        let (stdout, stderr) = tokio::try_join!(
            read_stdout(stdout),
            Self::tail_recorded(stderr, log, piqueld_core::api::LogStream::Stderr),
        )
        .map_err(|source| CommandError::Output { operation, source })?;
        let status = child
            .wait()
            .await
            .map_err(|source| CommandError::Wait { operation, source })?;
        group.id = None;
        if !status.success() {
            return Err(CommandFailure {
                operation,
                status,
                stdout: String::from_utf8_lossy(&stdout).into_owned(),
                stderr: String::from_utf8_lossy(&stderr).into_owned(),
            }
            .into());
        }
        Ok(stdout)
    }

    /// Reads a stream to the end, returning its last `TAIL_BYTES`.
    ///
    /// When `log` is supplied, output is appended in [`Batch`]es as it
    /// arrives, holding back an incomplete trailing UTF-8 character until the
    /// next read or end of stream.
    async fn tail_recorded(
        mut stream: impl AsyncRead + Unpin,
        log: Option<&dyn OutputLog>,
        source: piqueld_core::api::LogStream,
    ) -> Result<Vec<u8>, OutputError> {
        let mut tail = VecDeque::with_capacity(Self::TAIL_BYTES);
        let mut buffer = [0; 4096];
        let mut batch = log.map(|log| Batch::new(log, source));
        loop {
            let due = batch.as_ref().and_then(|batch| batch.due);
            let read = match due {
                Some(due) => match tokio::time::timeout_at(due, stream.read(&mut buffer)).await {
                    Ok(read) => read?,
                    Err(_elapsed) => {
                        if let Some(batch) = &mut batch {
                            batch.append(false).await?;
                        }
                        continue;
                    }
                },
                None => stream.read(&mut buffer).await?,
            };
            if read == 0 {
                if let Some(batch) = &mut batch {
                    batch.append(true).await?;
                }
                return Ok(tail.into());
            }
            if let Some(batch) = &mut batch {
                batch.add(&buffer[..read]).await?;
            }
            let discard = (tail.len() + read).saturating_sub(Self::TAIL_BYTES);
            tail.drain(..discard);
            tail.extend(&buffer[..read]);
        }
    }
}

/// Output of one stream read but not yet appended to its log. Appending in
/// batches takes a durable log's writer once per batch instead of once per
/// read, while output still shows within [`Batch::DELAY`].
struct Batch<'a> {
    /// The log the output is appended to.
    log: &'a dyn OutputLog,
    /// The stream the output came from.
    stream: piqueld_core::api::LogStream,
    /// The bytes read, not yet appended.
    pending: Vec<u8>,
    /// When pending output is appended even if no more arrives.
    due: Option<tokio::time::Instant>,
}

impl<'a> Batch<'a> {
    /// Pending bytes that are appended at once.
    const BYTES: usize = 64 * 1024;
    /// How long output may wait for more before it is appended.
    const DELAY: std::time::Duration = std::time::Duration::from_millis(500);

    /// An empty batch of `stream` output for `log`.
    fn new(log: &'a dyn OutputLog, stream: piqueld_core::api::LogStream) -> Self {
        Self {
            log,
            stream,
            pending: Vec::new(),
            due: None,
        }
    }

    /// Adds output read from the stream, appending the batch once it holds
    /// [`Self::BYTES`].
    async fn add(&mut self, bytes: &[u8]) -> Result<(), LogError> {
        self.pending.extend_from_slice(bytes);
        if self.pending.len() >= Self::BYTES {
            return self.append(false).await;
        }
        self.due
            .get_or_insert_with(|| tokio::time::Instant::now() + Self::DELAY);
        Ok(())
    }

    /// Appends the pending output. Unless the stream `ended`, an incomplete
    /// trailing character waits for the rest of its bytes.
    async fn append(&mut self, ended: bool) -> Result<(), LogError> {
        self.due = None;
        let end = if ended {
            self.pending.len()
        } else {
            piqueld_core::api::BuildLogChunk::complete_prefix(&self.pending)
        };
        if end > 0 {
            self.log.append(&self.pending[..end], self.stream).await?;
            self.pending.drain(..end);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
