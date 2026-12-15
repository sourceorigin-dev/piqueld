//! Durable attempt lifecycle and output sink, independent of the executor.
use piqueld_core::{
    EnvironmentId,
    api::{BuildState, LogStream},
    manifest::ValidatedSource as Source,
};
use piqueld_store::{BuildOutcome, LogAppend, LogEnding, Store, StoreError};
use std::{collections::VecDeque, sync::Arc};

/// A bounded persistent output sink usable by any build executor.
///
/// Output fills the first half of the build's byte cap as it arrives. Past
/// that, the rest is kept in memory until [`BuildLog::finish`] writes it.
/// Output that fits the cap is stored whole; of longer output only the newest
/// is kept, written after a note of how many bytes were omitted: a long log
/// keeps its start and its failure, and stops taking the store's writer once
/// its first half is full.
#[derive(Clone)]
pub struct BuildLog {
    /// Database the output is stored in.
    store: Arc<Store>,
    /// Action that records the build's progress.
    action: piqueld_store::JournalAction,
    /// ID of the build the output belongs to.
    id: i64,
    /// `build_history.log_max_bytes` as the build started, which it keeps
    /// whatever the setting becomes.
    cap: u32,
    /// Held across store writes, so output is stored in the order it arrived.
    output: Arc<tokio::sync::Mutex<Kept>>,
}
impl BuildLog {
    /// Creates the log of build `id`, capped at the store's configured size.
    fn new(store: Arc<Store>, id: i64, action: piqueld_store::JournalAction) -> Self {
        let cap = store.build_log_max_bytes();
        let kept = Kept::new(usize::try_from(cap).unwrap_or(usize::MAX));
        Self {
            store,
            action,
            id,
            cap,
            output: Arc::new(tokio::sync::Mutex::new(kept)),
        }
    }
    /// Appends output, keeping the start and the end of it within the
    /// configured cap.
    /// # Errors
    /// Returns a persistence error rather than silently losing output.
    pub async fn append(&self, bytes: &[u8], stream: LogStream) -> Result<(), StoreError> {
        let mut output = self.output.lock().await;
        if output.closed || output.dropped {
            return Ok(());
        }
        let head = output.head(bytes);
        if !head.is_empty()
            && self
                .store
                .append_build_log(self.id, head, stream, self.cap)
                .await?
                == LogAppend::Closed
        {
            output.closed = true;
            return Ok(());
        }
        output.keep(&bytes[head.len()..], stream);
        Ok(())
    }
    /// Finishes the build with `outcome` and, in the same transaction, writes
    /// the output kept past the first half of the cap, after a note of how
    /// many bytes were omitted, and marks the log truncated if any output was
    /// dropped. The kept output is let go only once that commits, so a failed
    /// or cancelled finish can be retried. Later output is not accepted.
    async fn finish(&self, outcome: &BuildOutcome) -> Result<(), StoreError> {
        let mut output = self.output.lock().await;
        self.store
            .finish_build(self.id, outcome, &output.ending(), self.cap)
            .await?;
        output.finished();
        Ok(())
    }
    /// Records the resolved Git commit on the build.
    pub(crate) async fn commit(&self, commit: &str) -> Result<(), StoreError> {
        self.store.build_commit(self.id, commit).await
    }
    /// Records a finished job run's exit code.
    pub(crate) async fn exit_code(&self, code: i64) -> Result<(), StoreError> {
        self.store.build_exit_code(self.id, code).await
    }
    /// Records that output was dropped before reaching this log, which marks
    /// it truncated as the build finishes. Later output is not accepted.
    pub(crate) async fn truncated(&self) {
        self.output.lock().await.dropped = true;
    }
}

/// What a [`BuildLog`] keeps of output that is not stored yet.
struct Kept {
    /// The build's byte cap.
    cap: usize,
    /// Bytes still written as they arrive.
    head: usize,
    /// Bytes written as they arrived.
    written: usize,
    /// The newest output past the head, oldest first, merged per stream.
    tail: VecDeque<(LogStream, Vec<u8>)>,
    /// Total bytes in `tail`.
    tail_bytes: usize,
    /// The bytes of the cap the omission note takes from the tail once output
    /// is omitted; the note is left out when longer.
    note_max: usize,
    /// Bytes dropped between the head and the tail.
    omitted: usize,
    /// Output was dropped before reaching the log, which accepts no more.
    dropped: bool,
    /// The log takes no more output: the store refused it, or the build
    /// finished.
    closed: bool,
}
impl Kept {
    /// Bytes of a build's cap set aside for the omission note, which fit any
    /// count of omitted bytes.
    const NOTE_BYTES: usize = 64;

    /// Gives the head half of a build's byte cap, and the tail the rest. Once
    /// output is omitted, the omission note takes up to [`Self::NOTE_BYTES`]
    /// of the tail's share, and at most half of it, so a small cap still keeps
    /// a tail.
    fn new(cap: usize) -> Self {
        let head = cap / 2;
        Self {
            cap,
            head,
            written: 0,
            tail: VecDeque::new(),
            tail_bytes: 0,
            note_max: Self::NOTE_BYTES.min((cap - head) / 2),
            omitted: 0,
            dropped: false,
            closed: false,
        }
    }
    /// The start of `bytes` that still fits in the head, cut on a character
    /// boundary. Once some output doesn't fit, the head takes no more.
    fn head<'a>(&mut self, bytes: &'a [u8]) -> &'a [u8] {
        let end = if bytes.len() <= self.head {
            self.head -= bytes.len();
            bytes.len()
        } else {
            let end = piqueld_core::api::BuildLogChunk::complete_prefix(&bytes[..self.head]);
            self.head = 0;
            end
        };
        self.written += end;
        &bytes[..end]
    }
    /// Keeps `bytes` in the tail. While all output fits the cap, it is kept
    /// whole; past it, the oldest is dropped so the tail and the omission note
    /// fit, cut so the tail starts on a character boundary.
    fn keep(&mut self, bytes: &[u8], stream: LogStream) {
        if bytes.is_empty() {
            return;
        }
        match self.tail.back_mut() {
            Some((last, kept)) if *last == stream => kept.extend_from_slice(bytes),
            _ => self.tail.push_back((stream, bytes.to_vec())),
        }
        self.tail_bytes += bytes.len();
        let room = self.cap - self.written;
        if self.omitted == 0 && self.tail_bytes <= room {
            return;
        }
        let tail_max = room - self.note_max;
        while self.tail_bytes > tail_max
            && let Some((_, oldest)) = self.tail.front_mut()
        {
            let excess = self.tail_bytes - tail_max;
            let cut = oldest
                .iter()
                .skip(excess)
                .position(|byte| byte & 0xC0 != 0x80)
                .map_or(oldest.len(), |start| excess + start);
            if cut == oldest.len() {
                self.tail.pop_front();
            } else {
                oldest.drain(..cut);
            }
            self.tail_bytes -= cut;
            self.omitted += cut;
        }
    }
    /// What finishing the build writes: the tail, preceded by a note when
    /// output was omitted and the note fits, and whether any output was
    /// dropped. Nothing once the log is closed.
    fn ending(&self) -> LogEnding {
        if self.closed {
            return LogEnding::default();
        }
        let note = (self.omitted > 0)
            .then(|| format!("\npiqueld: … {} bytes omitted …\n", self.omitted))
            .filter(|note| note.len() <= self.note_max)
            .map(|note| (LogStream::Stderr, note.into_bytes()));
        LogEnding {
            output: note.into_iter().chain(self.tail.iter().cloned()).collect(),
            truncated: self.omitted > 0 || self.dropped,
        }
    }
    /// Lets go of the tail once the build finished: the log takes no more
    /// output.
    fn finished(&mut self) {
        self.tail.clear();
        self.tail_bytes = 0;
        self.omitted = 0;
        self.closed = true;
    }
}

#[async_trait::async_trait]
impl piqueld_docker::command::OutputLog for BuildLog {
    async fn waiting(
        &self,
        reason: piqueld_core::timeline::WaitReason,
    ) -> Result<(), piqueld_docker::command::LogError> {
        self.store
            .action_wait(&self.action, reason, None)
            .await
            .map_err(piqueld_docker::command::LogError::new)
    }

    async fn append(
        &self,
        bytes: &[u8],
        stream: LogStream,
    ) -> Result<(), piqueld_docker::command::LogError> {
        BuildLog::append(self, bytes, stream)
            .await
            .map_err(piqueld_docker::command::LogError::new)
    }
}

/// A persisted build record that is always given a terminal state.
///
/// Call [`BuildAttempt::finish`] on completion. If the attempt is dropped first
/// (e.g. the preparation future is cancelled) or finishing fails, `Drop` records
/// the outcome in the background.
pub(crate) struct BuildAttempt {
    /// Where the attempt's output is stored.
    pub(crate) log: BuildLog,
    /// How far its terminal state has been persisted.
    completion: Completion,
}

/// How far a build's terminal state has been persisted.
enum Completion {
    /// The build has not finished; dropping it records `Interrupted`.
    Running,
    /// A terminal state was chosen but its write has not succeeded yet.
    Pending(BuildOutcome),
    /// The terminal state is stored; nothing is left to record.
    Persisted,
}
impl Completion {
    /// Returns the outcome `Drop` still needs to persist, if any.
    fn retry(self) -> Option<BuildOutcome> {
        match self {
            Self::Running => Some(BuildOutcome::without_image(BuildState::Interrupted)),
            Self::Pending(outcome) => Some(outcome),
            Self::Persisted => None,
        }
    }
}
impl BuildAttempt {
    /// Creates a running build record for one service of an operation, or a
    /// job run record when `job` is set.
    pub(crate) async fn start(
        store: Arc<Store>,
        application: &EnvironmentId,
        operation: &str,
        service: &str,
        source: &Source,
        job: Option<&str>,
        action: &piqueld_store::JournalAction,
    ) -> Result<Self, StoreError> {
        let id = store
            .start_build(application, operation, service, source, job, Some(action))
            .await?;
        Ok(Self {
            log: BuildLog::new(store, id, action.clone()),
            completion: Completion::Running,
        })
    }
    /// Persists the terminal state and, on success, the image ID: of a job
    /// run, the image that ran.
    pub(crate) async fn finish(
        self,
        state: BuildState,
        image: Option<&str>,
    ) -> Result<(), StoreError> {
        self.complete(BuildOutcome {
            state,
            image: image.map(str::to_owned),
            reused_build: None,
            provenance: None,
        })
        .await
    }
    /// Finishes the build as succeeded with the image it built, and how.
    pub(crate) async fn built(self, built: &piqueld_docker::Built) -> Result<(), StoreError> {
        self.complete(BuildOutcome {
            state: BuildState::Succeeded,
            image: Some(built.image.to_string()),
            reused_build: None,
            provenance: Some(built.provenance.clone()),
        })
        .await
    }
    /// Finishes the build as succeeded with the image `earlier` produced,
    /// and says so in its output: nothing was built.
    pub(crate) async fn reuse(
        self,
        earlier: &piqueld_store::ReusableBuild,
    ) -> Result<(), StoreError> {
        self.log
            .append(
                format!(
                    "Reusing the image of build #{}: the commit and build settings are the same. \
                     Deploy with a rebuild to build it again.\n",
                    earlier.id
                )
                .as_bytes(),
                LogStream::Stdout,
            )
            .await?;
        self.complete(BuildOutcome {
            state: BuildState::Succeeded,
            image: Some(earlier.image.to_string()),
            reused_build: Some(earlier.id),
            provenance: None,
        })
        .await
    }
    /// Persists `outcome` with the rest of the output, which `Drop` retries
    /// if the write fails or is cancelled.
    async fn complete(mut self, outcome: BuildOutcome) -> Result<(), StoreError> {
        self.completion = Completion::Pending(outcome.clone());
        self.log.finish(&outcome).await?;
        self.completion = Completion::Persisted;
        Ok(())
    }
}
impl Drop for BuildAttempt {
    /// Spawns a best-effort write of any unpersisted terminal state, with the
    /// rest of the output. If that also fails, startup recovery marks the
    /// build interrupted.
    fn drop(&mut self) {
        let Some(outcome) = std::mem::replace(&mut self.completion, Completion::Persisted).retry()
        else {
            return;
        };
        let log = self.log.clone();
        tokio::spawn(async move {
            if let Err(error) = log.finish(&outcome).await {
                log_error!(
                    ERROR,
                    error,
                    build_id = log.id,
                    "failed to record build completion; startup recovery will mark it interrupted",
                );
            }
        });
    }
}

#[cfg(test)]
mod tests;
