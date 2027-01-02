//! Container output for one application or one of its services, followed
//! live.
use super::super::format::now_ms;
use super::super::logs::{LogKind, LogViewer, StreamFilter};
use super::super::stream::EventStream;
use super::super::ui::{Icon, Tone};
use super::super::{ClientErrorExt, document_hidden};
use super::editor;
use crate::log_output::LogLine;
use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use piqueld_client::{Client, LogRecord, LogStream, LogTime, StreamMessage, paths};
use std::collections::VecDeque;

/// The most lines the card keeps; older ones scroll away.
const MAX_LINES: usize = 1000;
/// How often lines that arrived are drawn, so a chatty service redraws the
/// list a few times a second rather than every frame.
const FLUSH: std::time::Duration = std::time::Duration::from_millis(250);
/// How far back the card's snapshot reads, in seconds.
const SNAPSHOT_SECONDS: u32 = 3600;
/// [`SNAPSHOT_SECONDS`] in nanoseconds, the unit of a stream's `after`.
const SNAPSHOT_NANOS: i64 = 3600 * 1_000_000_000;
/// Nanoseconds in a millisecond.
const NANOS_PER_MILLI: i64 = 1_000_000;

/// Where the card's live output stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Follow {
    /// Reading the latest output, then opening the stream.
    Connecting,
    /// New output appears as it is written.
    Live,
    /// The operator paused it; the shown output stays.
    Paused,
    /// The stream ended: it was refused, or the browser gave up on it.
    Stopped,
}

impl Follow {
    /// The badge saying where it stands.
    fn badge(self) -> AnyView {
        match self {
            Self::Connecting => Tone::Pending.badge("Connecting"),
            Self::Live => Tone::Info.badge("Live"),
            Self::Paused => Tone::Neutral.badge("Paused"),
            Self::Stopped => Tone::Bad.badge("Stopped"),
        }
    }

    /// Whether the button resumes it, rather than pausing it.
    fn resumes(self) -> bool {
        matches!(self, Self::Paused | Self::Stopped)
    }
}

/// The output of one environment, followed live, and the filters choosing
/// what is read. Following stops when the calling component unmounts.
#[derive(Clone, Copy)]
struct LogFollower {
    /// ID of the environment whose output is followed.
    environment: StoredValue<String>,
    /// Name of the service to read; empty for every service.
    service: RwSignal<String>,
    /// The output stream to read; `None` for both.
    output: RwSignal<Option<LogStream>>,
    /// The lines shown, oldest first.
    records: RwSignal<VecDeque<LogRecord>>,
    /// Lines received but not shown yet; shown within a [`FLUSH`].
    pending: StoredValue<VecDeque<LogRecord>, LocalStorage>,
    /// Whether the snapshot omitted some output.
    truncated: RwSignal<bool>,
    /// Why following failed; `None` otherwise.
    error: RwSignal<Option<String>>,
    /// Where following stands.
    follow: RwSignal<Follow>,
    /// The last opened stream. Dropping it closes the connection.
    live: StoredValue<Option<EventStream>, LocalStorage>,
    /// The current generation, raised by each start and disconnect. A snapshot
    /// read for an earlier one is dropped.
    generation: StoredValue<u64>,
    /// Whether to start again once the browser tab is shown.
    restart_when_shown: StoredValue<bool>,
}

impl LogFollower {
    /// Follows `environment`, starting with the output of `service`, or of
    /// every service when empty. A changed filter starts again.
    fn new(environment: String, service: String) -> Self {
        let logs = Self {
            environment: StoredValue::new(environment),
            service: RwSignal::new(service),
            output: RwSignal::new(None),
            records: RwSignal::new(VecDeque::new()),
            pending: StoredValue::new_local(VecDeque::new()),
            truncated: RwSignal::new(false),
            error: RwSignal::new(None),
            follow: RwSignal::new(Follow::Connecting),
            live: StoredValue::new_local(None),
            generation: StoredValue::new(0),
            restart_when_shown: StoredValue::new(false),
        };
        let visibility = window_event_listener(ev::visibilitychange, move |_| {
            logs.visibility_changed();
        });
        on_cleanup(move || visibility.remove());
        Effect::new(move |_| {
            logs.service.track();
            logs.output.track();
            logs.start();
        });
        logs
    }

    /// Reads the latest lines, then opens the stream; once the browser tab
    /// is shown, if it is hidden.
    fn start(self) {
        if document_hidden() {
            self.restart_when_shown.set_value(true);
            return;
        }
        let current = self.disconnect();
        self.follow.set(Follow::Connecting);
        let environment = self.environment.get_value();
        let service = self.service.get_untracked();
        let output = self.output.get_untracked();
        let window_start = LogTime(
            now_ms()
                .saturating_mul(NANOS_PER_MILLI)
                .saturating_sub(SNAPSHOT_NANOS),
        )
        .to_string();
        spawn_local(async move {
            let result = Client::browser()
                .filtered_environment_logs(
                    &environment,
                    (!service.is_empty()).then_some(service.as_str()),
                    200,
                    SNAPSHOT_SECONDS,
                    output,
                )
                .await;
            if self.generation.try_get_value() != Some(current) {
                return;
            }
            match result {
                Ok(logs) => {
                    let after = logs
                        .items
                        .last()
                        .map_or(window_start, |newest| newest.timestamp.clone());
                    self.truncated.set(logs.truncated);
                    self.pending.set_value(VecDeque::new());
                    self.records.set(logs.items.into());
                    self.error.set(None);
                    self.open(&after);
                }
                Err(error) => self.stop(error.user_message()),
            }
        });
    }

    /// Opens the stream of the lines written since `after`.
    fn open(self, after: &str) {
        let service = Some(self.service.get_untracked())
            .filter(|service| !service.is_empty())
            .map_or_default(|service| format!("service={service}&"));
        let output = self
            .output
            .get_untracked()
            .map_or_default(|output| format!("stream={}&", output.as_str()));
        let url = match self
            .environment
            .with_value(|environment| paths::stream_environment_logs(environment))
        {
            Ok(url) => url,
            Err(problem) => {
                self.stop(format!("The logs could not be opened: {problem}"));
                return;
            }
        };
        let opened = EventStream::open(
            &format!("{url}?{service}{output}after={after}"),
            &[
                StreamMessage::Log,
                StreamMessage::AccessEnded,
                StreamMessage::StreamError,
            ],
            move |name, data| self.receive(name, data),
            move || {
                self.stop(
                    "The log stream closed: the daemon may be busy or restarting. Resume to follow it again."
                        .into(),
                );
            },
        );
        self.follow.set(if opened.is_some() {
            Follow::Live
        } else {
            Follow::Stopped
        });
        self.live.set_value(opened);
    }

    /// Handles one stream message: a line to show, or why the stream ended.
    fn receive(self, name: StreamMessage, data: &str) {
        let ended = match name {
            StreamMessage::AccessEnded => Some("You can no longer read these logs."),
            StreamMessage::StreamError => Some(
                "The daemon can no longer read this output from Docker. Resume to follow it again.",
            ),
            StreamMessage::Event
            | StreamMessage::Timeline
            | StreamMessage::Log
            | StreamMessage::HistoryExpired => None,
        };
        if let Some(message) = ended {
            self.stop(message.into());
            self.live.set_value(None);
            return;
        }
        let Ok(record) = serde_json::from_str::<LogRecord>(data) else {
            return;
        };
        let first = self
            .pending
            .try_update_value(|pending| {
                if pending.len() == MAX_LINES {
                    pending.pop_front();
                }
                pending.push_back(record);
                pending.len() == 1
            })
            .unwrap_or(false);
        if first {
            set_timeout(move || self.flush(), FLUSH);
        }
    }

    /// Shows the pending lines, keeping the newest [`MAX_LINES`].
    fn flush(self) {
        let arrived = self
            .pending
            .try_update_value(std::mem::take)
            .unwrap_or_default();
        self.records.try_update(|records| {
            records.extend(arrived);
            let excess = records.len().saturating_sub(MAX_LINES);
            records.drain(..excess);
        });
    }

    /// Shows that following stopped, and why.
    fn stop(self, message: String) {
        self.error.set(Some(message));
        self.follow.set(Follow::Stopped);
    }

    /// Closes the stream and drops a snapshot still being read. Returns the
    /// generation the next snapshot belongs to.
    fn disconnect(self) -> u64 {
        self.live.set_value(None);
        self.generation.update_value(|generation| *generation += 1);
        self.generation.get_value()
    }

    /// Closes the stream while the browser tab is hidden, unless it is
    /// paused or stopped, and starts again once the tab is shown.
    fn visibility_changed(self) {
        if document_hidden() {
            if matches!(
                self.follow.get_untracked(),
                Follow::Connecting | Follow::Live
            ) {
                self.disconnect();
                self.restart_when_shown.set_value(true);
            }
        } else if self.restart_when_shown.get_value() {
            self.restart_when_shown.set_value(false);
            self.start();
        }
    }

    /// Pauses following, or starts it again.
    fn toggle(self) {
        if self.follow.get_untracked().resumes() {
            self.start();
        } else {
            self.live.set_value(None);
            self.flush();
            self.follow.set(Follow::Paused);
        }
    }
}

/// Runtime log card for the editor's application: the latest 200 lines from
/// the last hour, then new output as Docker writes it, including that of
/// tasks a deployment starts, keeping the newest [`MAX_LINES`]. Changing the
/// service or stream filter, or resuming, reads the latest lines again. The
/// service selector lists the services of the manifest the shown environment
/// deploys; `fixed_service` scopes it to one service and hides the selector.
/// Lines arriving within a [`FLUSH`] are drawn together. A hidden tab holds
/// one of the daemon's few log streams, so hiding it closes the stream and
/// showing it reads the latest lines again; a paused stream stays paused.
#[component]
pub(super) fn ApplicationLogs(
    /// A service to show the logs of, hiding the service selector.
    #[prop(optional)]
    fixed_service: Option<String>,
) -> impl IntoView {
    let context = editor();
    let scoped = fixed_service.is_some();
    let logs = LogFollower::new(context.environment_id(), fixed_service.unwrap_or_default());
    let lines = Memo::new(move |_| {
        logs.records
            .with(|records| LogLine::runtime(records.iter().cloned().collect()))
    });
    view! {
        <section class="card">
            <header>
                <div>
                    <h3>{if scoped { "Service logs" } else { "Application logs" }}</h3>
                    <p>
                        "The latest 200 lines from the last hour, then new output as Docker writes it, including that of tasks a deployment starts."
                    </p>
                </div>
                <div class="btn-group">
                    {move || logs.follow.get().badge()}
                    <button
                        type="button"
                        class="btn btn-sm"
                        disabled={move || logs.follow.get() == Follow::Connecting}
                        on:click={move |_| logs.toggle()}
                    >
                        {move || if logs.follow.get().resumes() {
                            view! { {Icon::Refresh.view()} "Resume" }.into_any()
                        } else {
                            "Pause".into_any()
                        }}
                    </button>
                </div>
            </header>
            <div class="toolbar">
                <Show when={move || !scoped}>
                    <label class="field">
                        <span>"Service"</span>
                        <select
                            prop:value={move || logs.service.get()}
                            on:change={move |e| logs.service.set(event_target_value(&e))}
                        >
                            <option value="">"All services"</option>
                            {context.environment_service_options()}
                        </select>
                    </label>
                </Show>
                <StreamFilter stream={logs.output} />
            </div>
            <div class="stack-sm">
                <Show when={move || logs.output.get().is_some()}>
                    <p class="hint">
                        "Merged terminal output is only included when both streams are selected."
                    </p>
                </Show>
                {move || logs.error.get().map(|e| Tone::Bad.notice(e))}
                <Show when={move || logs.truncated.get()}>
                    {Tone::Warn.notice(
                        "The latest output was truncated. Filter by service or stream to narrow it.",
                    )}
                </Show>
            </div>
            <LogViewer
                lines={lines}
                label="Application log output"
                empty="No output in the last hour yet. New output appears here as it is written."
                kind={if scoped { LogKind::Service } else { LogKind::Application }}
            />
        </section>
    }
}
