use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct Recorded {
    bytes: Vec<u8>,
    flushes: usize,
}
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Recorded>>);
impl Capture {
    fn text(&self) -> String {
        String::from_utf8(self.0.lock().bytes.clone()).expect("the bytes are utf-8")
    }
    fn flushes(&self) -> usize {
        self.0.lock().flushes
    }
    fn writer(&self) -> Writer {
        Box::new(anstream::StripStream::new(Box::new(self.clone()) as Writer))
    }
    /// A plain human console whose results this captures.
    fn human_console(&self) -> Console {
        Console::with_writers(false, false, false, self.writer(), Box::new(io::sink()))
    }
}
impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().flushes += 1;
        Ok(())
    }
}

struct Sample;
impl Report for Sample {
    type Json = str;
    fn json(&self) -> &'static str {
        "result"
    }
    fn render_human(&self, out: &mut HumanWriter<'_>) -> io::Result<()> {
        out.label("Result", "result")
    }
}
impl DiagnosticReport for Sample {
    fn render(&self, out: &mut HumanWriter<'_>) -> io::Result<()> {
        out.label("Error", "failure")?;
        out.label("Hint", "retry")
    }
    fn event(&self) -> Event<'_> {
        Event::Warning {
            message: "failure".into(),
        }
    }
}

#[test]
fn roles_route_and_flush_before_returning_in_every_mode() {
    for json in [false, true] {
        for quiet in [false, true] {
            let stdout = Capture::default();
            let stderr = Capture::default();
            let mut console =
                Console::with_writers(json, quiet, false, stdout.writer(), stderr.writer());
            console.emit(&Sample).expect("the output is written");
            assert_eq!(
                stdout.text(),
                if json {
                    "\"result\"\n"
                } else if quiet {
                    ""
                } else {
                    "Result: result\n"
                }
            );
            assert_eq!(stdout.flushes(), usize::from(json || !quiet));
            console.info("routine").expect("the output is written");
            assert_eq!(stderr.text().contains("routine"), !quiet);
            console
                .warning("incomplete")
                .expect("the output is written");
            assert!(stderr.text().contains(if json {
                "{\"warning\":{\"message\":\"incomplete\"}}\n"
            } else {
                "Warning: incomplete\n"
            }));
            let before = stderr.flushes();
            console
                .warning_report(&Sample)
                .expect("the output is written");
            assert_eq!(stderr.flushes(), before + 1, "context is one flushed event");
            console.prompt("Continue? ").expect("the output is written");
            assert!(stderr.text().ends_with(if json {
                "{\"prompt\":{\"message\":\"Continue?\"}}\n"
            } else {
                "Continue? "
            }));
            console.error(&Sample);
            let task = console.start_task("task");
            task.update("running");
            task.finish(TaskOutcome::Succeeded, "done");
            assert_eq!(
                stderr.text().contains(if json {
                    "{\"progress\":{\"task\":\"task\",\"message\":\"done [0s]\",\"outcome\":\"succeeded\"}}"
                } else {
                    "task: succeeded · done"
                }),
                !quiet
            );
            assert!(!stdout.text().contains("task"));
            if json {
                for line in stderr.text().lines() {
                    serde_json::from_str::<serde_json::Value>(line).expect("the line is json");
                }
            }
        }
    }
}

#[test]
fn dynamic_controls_are_escaped_and_log_whitespace_is_preserved() {
    let output = Capture::default();
    let mut writer = output.writer();
    let mut human = HumanWriter::new(writer.as_mut());
    human
        .label("Value", "café\n\t\r\x1b[31m\u{85}")
        .expect("the output is written");
    human
        .change('+', "name\x1b[2J", "value\nnext")
        .expect("the output is written");
    human
        .log_text("one\n\ttwo\r\x1b[2J")
        .expect("the output is written");
    assert_eq!(
        output.text(),
        "Value: café\\n\\t\\r\\u{1b}[31m\\u{85}\n  + name\\u{1b}[2J   value\\nnext\none\n\ttwo\\r\\u{1b}[2J"
    );
}

/// Bidirectional overrides, direction marks, zero-width characters and line
/// separators are escaped like controls, so they can't reorder or hide what
/// is printed. Log text keeps the zero-width joiners that emoji need.
#[test]
fn invisible_format_characters_are_escaped() {
    let output = Capture::default();
    let mut writer = output.writer();
    let mut human = HumanWriter::new(writer.as_mut());
    human
        .label(
            "Name",
            "evil\u{202e}gnp.exe\u{2066}\u{200b}\u{200f}\u{61c}\u{2028}\u{200d}",
        )
        .expect("the output is written");
    human
        .log_text("log\u{202d}\u{feff}\u{2029} 👩\u{200d}💻\n")
        .expect("the output is written");
    assert_eq!(
        output.text(),
        "Name: evil\\u{202e}gnp.exe\\u{2066}\\u{200b}\\u{200f}\\u{61c}\\u{2028}\\u{200d}\n\
         log\\u{202d}\\u{feff}\\u{2029} 👩\u{200d}💻\n"
    );
}

#[test]
fn tables_align_columns_by_escaped_display_width() {
    let output = Capture::default();
    let mut writer = output.writer();
    let mut human = HumanWriter::new(writer.as_mut());
    let rows = [
        ["web", "日本", "x"],
        ["a\x1b", "b", ""],
        ["db", "c", "long last"],
    ];
    human
        .table(&rows, "No rows.", ["NAME", "VALUE", "LAST"], |row| {
            row.map(str::to_owned)
        })
        .expect("the output is written");
    human
        .table(&[] as &[[&str; 1]], "No rows.", ["NAME"], |row| {
            row.map(str::to_owned)
        })
        .expect("the output is written");
    assert_eq!(
        output.text(),
        "NAME     VALUE  LAST\n\
         web      日本   x\n\
         a\\u{1b}  b\n\
         db       c      long last\n\
         No rows.\n"
    );
}

#[test]
fn json_keeps_original_log_values_without_human_escaping() {
    let stdout = Capture::default();
    let mut console =
        Console::with_writers(true, false, false, stdout.writer(), Box::new(io::sink()));
    let page = piqueld_client::BuildLogPage {
        items: vec![piqueld_client::BuildLogChunk {
            offset: 42,
            timestamp_ms: 1000,
            stream: piqueld_client::LogStream::Stdout,
            text: "café\n\t\r\x1b[31m".into(),
        }],
        previous_offset: Some(42),
        truncated: true,
        expired: false,
    };
    console.emit(&page).expect("the output is written");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&stdout.text()).expect("the output is json"),
        serde_json::to_value(&page).expect("the page serializes")
    );
    assert_eq!(stdout.flushes(), 1);
}

#[test]
fn task_clones_share_completion_and_plain_updates_are_deduplicated() {
    let stderr = Capture::default();
    let mut console =
        Console::with_writers(false, false, false, Box::new(io::sink()), stderr.writer());
    let a = console.start_task("a\x1b[2J");
    let b = console.start_task("b");
    let child = a.clone();
    std::thread::spawn(move || {
        child.update("first");
        child.update("first");
    })
    .join()
    .expect("the task finishes");
    assert!(
        stderr.text().contains("first"),
        "updates are visible before completion"
    );
    console
        .warning("between tasks")
        .expect("the output is written");
    b.finish(TaskOutcome::Skipped, "already done");
    a.finish(TaskOutcome::Succeeded, "done");
    a.finish(TaskOutcome::Failed, "must not appear");
    a.update("must not appear");
    drop(a);
    drop(b);
    let abandoned = console.start_task("abandoned");
    abandoned.update("working");
    drop(abandoned);
    let text = stderr.text();
    assert_eq!(text.matches("first").count(), 1);
    assert_eq!(text.matches("succeeded").count(), 1);
    assert_eq!(text.matches("skipped").count(), 1);
    assert!(!text.contains("must not appear"));
    assert!(!text.contains("cancelled"));
    assert!(!text.contains('\x1b'));
    assert!(text.contains("a\\u{1b}[2J"));
}

struct Broken;
impl Write for Broken {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
}
struct FlushFailure;
impl Write for FlushFailure {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
}

struct MustNotRender;
impl Report for MustNotRender {
    type Json = str;
    fn json(&self) -> &str {
        panic!("hidden")
    }
    fn render_human(&self, _: &mut HumanWriter<'_>) -> io::Result<()> {
        panic!("hidden")
    }
}

#[test]
fn writes_and_flushes_fail_without_panicking_and_hidden_results_do_not_render() {
    for json in [false, true] {
        for stdout in [Box::new(Broken) as Writer, Box::new(FlushFailure) as Writer] {
            let mut console = Console::with_writers(json, false, false, stdout, Box::new(Broken));
            assert!(
                console
                    .emit(&Sample)
                    .expect_err("the output fails")
                    .to_string()
                    .contains("could not write output")
            );
            assert!(console.info("info").is_err());
            assert!(console.warning("warning").is_err());
            assert!(console.warning_report(&Sample).is_err());
            assert!(console.prompt("prompt").is_err());
            console.error(&Sample);
            let task = console.start_task("task");
            task.update("running");
            task.finish(TaskOutcome::Failed, "failed");
        }
    }
    let mut quiet = Console::with_writers(false, true, false, Box::new(Broken), Box::new(Broken));
    quiet.emit(&MustNotRender).expect("the output is written");
    quiet.info("hidden").expect("the output is written");
}

/// A secret the daemon shows once, such as a new token.
struct OneTime;
impl Report for OneTime {
    type Json = str;
    const ONE_TIME: bool = true;
    fn json(&self) -> &'static str {
        "pqd_secret"
    }
    fn render_human(&self, out: &mut HumanWriter<'_>) -> io::Result<()> {
        out.line("pqd_secret")
    }
}

#[test]
fn quiet_still_shows_one_time_secrets() {
    let stdout = Capture::default();
    let mut quiet = Console::with_writers(false, true, false, stdout.writer(), Box::new(Broken));
    quiet.emit(&MustNotRender).expect("the output is written");
    quiet.emit(&OneTime).expect("the output is written");
    assert_eq!(stdout.text(), "pqd_secret\n");
}

#[test]
fn manifests_print_as_toml_with_their_newlines() {
    let stdout = Capture::default();
    let manifest = "[metadata]\nname = \"notes\"\n\n[spec]\n";
    stdout
        .human_console()
        .emit(&reports::ManifestReport(manifest.into()))
        .expect("the output is written");
    assert_eq!(stdout.text(), "[metadata]\nname = \"notes\"\n\n[spec]\n");
}

/// Tracks whether a transient row occupies the terminal, without depending on
/// spinner frames, elapsed time, or platform-specific cursor escape sequences.
#[derive(Clone, Debug, Default)]
struct FakeTerminal(Arc<AtomicBool>);
impl indicatif::TermLike for FakeTerminal {
    fn width(&self) -> u16 {
        120
    }
    fn move_cursor_up(&self, _: usize) -> io::Result<()> {
        Ok(())
    }
    fn move_cursor_down(&self, _: usize) -> io::Result<()> {
        Ok(())
    }
    fn move_cursor_left(&self, _: usize) -> io::Result<()> {
        Ok(())
    }
    fn move_cursor_right(&self, _: usize) -> io::Result<()> {
        Ok(())
    }
    fn write_line(&self, text: &str) -> io::Result<()> {
        self.write_str(text)
    }
    fn write_str(&self, text: &str) -> io::Result<()> {
        if !text.trim().is_empty() {
            self.0.store(true, Ordering::SeqCst);
        }
        Ok(())
    }
    fn clear_line(&self) -> io::Result<()> {
        self.0.store(false, Ordering::SeqCst);
        Ok(())
    }
    fn flush(&self) -> io::Result<()> {
        Ok(())
    }
}
struct SuspendedWriter {
    terminal: FakeTerminal,
    capture: Capture,
}
impl Write for SuspendedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        assert!(
            !self.terminal.0.load(Ordering::SeqCst),
            "progress must be cleared before ordinary output"
        );
        self.capture.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        assert!(
            !self.terminal.0.load(Ordering::SeqCst),
            "progress must remain suspended through flush"
        );
        self.capture.flush()
    }
}

#[test]
fn terminal_progress_is_suspended_for_every_role_and_cleared_on_final_drop() {
    let terminal = FakeTerminal::default();
    let capture = Capture::default();
    let writer = || {
        Box::new(SuspendedWriter {
            terminal: terminal.clone(),
            capture: capture.clone(),
        }) as Writer
    };
    let mut console = Console::with_writers(false, false, true, writer(), writer());
    console
        .progress
        .set_draw_target(indicatif::ProgressDrawTarget::term_like(Box::new(
            terminal.clone(),
        )));
    let first = console.start_task("first");
    let second = console.start_task("second");
    first.stop_ticking();
    second.stop_ticking();
    first.update("working");
    second.update("waiting");
    console.emit(&Sample).expect("the output is written");
    assert!(
        terminal.0.load(Ordering::SeqCst),
        "active progress is redrawn after a result"
    );
    console.info("information").expect("the output is written");
    console.warning("warning").expect("the output is written");
    console
        .warning_report(&Sample)
        .expect("the output is written");
    console.prompt("Continue? ").expect("the output is written");
    console.error(&Sample);
    first.finish(TaskOutcome::Succeeded, "done");
    drop(first);
    let clone = second.clone();
    drop(second);
    assert!(terminal.0.load(Ordering::SeqCst));
    drop(clone);
    assert!(
        !terminal.0.load(Ordering::SeqCst),
        "final drop clears the abandoned row"
    );
    console
        .warning("after tasks")
        .expect("the output is written");
    assert_eq!(capture.text().matches("first: succeeded").count(), 1);
    assert!(
        !capture.text().contains("second:"),
        "abandoning a task does not invent an outcome"
    );
}

#[test]
fn status_and_dns_refresh_list_images_dns_providers_certificate_failures_and_preview_overage() {
    use piqueld_client::{
        ApplicationPreviews, CertificateStatus, DnsProviderStatus, DnsStatus, PreviewLimits,
        PreviewUsage, SystemStatus,
    };
    let status = SystemStatus {
        status: "running".into(),
        api_version: "v1".into(),
        daemon_version: "0.1.0".into(),
        instance_id: "instance".into(),
        dns: DnsStatus {
            providers: vec![DnsProviderStatus {
                kind: "ovh".into(),
                manage_records: true,
                zones: vec!["piquel.fr".into()],
                healthy: true,
                message: "Zones discovered".into(),
            }],
            certificates: vec![CertificateStatus {
                name: "*.piquel.fr".into(),
                hostnames: vec!["admin.piquel.fr".into()],
                expires_at_ms: Some(1),
                error: Some("ovh create TXT record in zone piquel.fr: HTTP 403".into()),
            }],
        },
        previews: Some(PreviewUsage {
            limits: PreviewLimits {
                max_total: 2,
                ..PreviewLimits::default()
            },
            total: 3,
            applications: vec![ApplicationPreviews {
                id: piqueld_client::ApplicationId::parse("app-notes")
                    .expect("the application id parses"),
                name: "notes".into(),
                previews: 3,
            }],
            cpu_millis: 1500,
            memory_bytes: 1_610_612_736,
            unlimited_replicas: 2,
        }),
        images: piqueld_client::ImageStatus {
            images: 4,
            reclaimed_bytes: 2048,
            cleaned_at_ms: Some(7),
            registry: None,
        },
        ..SystemStatus::default()
    };
    let stdout = Capture::default();
    let mut console = stdout.human_console();
    let ingress = piqueld_client::system::IngressStatus {
        enabled: true,
        healthy: true,
        gateway: true,
        message: "Caddy is running".into(),
        public: piqueld_client::system::PublicIngressStatus::Tunnel {
            id: "6ff42ae2-765d-4adf-8112-31c55c1551ef".into(),
            connected: false,
            message: "cloudflared is not connected to Cloudflare".into(),
        },
        private: piqueld_client::system::PrivateIngressStatus {
            enabled: true,
            healthy: false,
            state: "NeedsLogin".into(),
            message: "The apps node needs login".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    console
        .emit(&reports::StatusReport {
            status: &status,
            transport: "unix",
            ingress: Some(&ingress),
        })
        .expect("the output is written");
    console.emit(&status.dns).expect("the output is written");
    let text = stdout.text();
    assert_eq!(
        text.matches("ovh (healthy, manages route records): piquel.fr")
            .count(),
        2,
        "{text}"
    );
    for expected in [
        "*.piquel.fr for admin.piquel.fr (expires at 1970-01-01 00:00:00Z)",
        "ovh create TXT record in zone piquel.fr: HTTP 403",
        "Public listener: healthy: Caddy is running",
        "Public ingress: Cloudflare Tunnel 6ff42ae2-765d-4adf-8112-31c55c1551ef (not connected)",
        "Tunnel problem: cloudflared is not connected to Cloudflare",
        "Private listener: apps node not joined (NeedsLogin, no tailnet addresses)",
        "Private listener problem: The apps node needs login",
        "Previews: 3 of 2 (over the limit: existing previews keep running, new ones are refused)",
        "Preview usage: 1500 millicores and 1610612736 bytes of limits across preview replicas",
        "Previews of notes: 3 of 10",
        "Unlimited replicas: 2 preview replicas deployed before the limits applied",
        "Built images: 4 kept; cleanup removed 2048 bytes of images since the daemon started (last run at 1970-01-01 00:00:00Z)",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

/// A release build's status names the commit it was built from.
#[test]
fn status_names_the_commit_a_release_build_was_made_from() {
    let status = piqueld_client::SystemStatus {
        version: Some(piqueld_client::version::Version {
            number: "0.1.0".into(),
            commit: Some("0123456789abcdef".into()),
            committed_at_ms: Some(1000),
            channel: Some(piqueld_client::version::Channel::Stable.into()),
        }),
        ..piqueld_client::SystemStatus::default()
    };
    let stdout = Capture::default();
    stdout
        .human_console()
        .emit(&reports::StatusReport {
            status: &status,
            transport: "unix",
            ingress: None,
        })
        .expect("the output is written");
    let text = stdout.text();
    assert!(
        text.contains("Built from: commit 0123456789ab of 1970-01-01 00:00:01Z, stable channel"),
        "{text}"
    );
}

/// Each destination shows its state, and its headers only by their file;
/// a receiver is named by its environment.
#[test]
fn telemetry_status_lists_destinations() {
    let status = piqueld_client::TelemetryStatus {
        destinations: vec![
            piqueld_client::TelemetryDestinationStatus {
                endpoint: "unix:///run/otel/otlp.sock".into(),
                headers: Some("from /run/credentials/piqueld.service/otlp-headers".into()),
                receiver: None,
                last_success_ms: Some(9),
                dropped: 3,
                connected: false,
                failing: true,
            },
            piqueld_client::TelemetryDestinationStatus {
                endpoint: "unix:///var/lib/piqueld/telemetry/app-otel/collector/otlp.sock".into(),
                headers: None,
                receiver: Some(piqueld_client::TelemetryReceiver {
                    environment_id: piqueld_client::EnvironmentId::parse("app-otel")
                        .expect("the environment id parses"),
                    application: Some(
                        piqueld_client::ApplicationName::parse("otel")
                            .expect("the application name parses"),
                    ),
                    environment: Some(
                        piqueld_client::EnvironmentName::parse("production")
                            .expect("the environment name parses"),
                    ),
                }),
                last_success_ms: Some(10),
                dropped: 0,
                connected: true,
                failing: false,
            },
        ],
        containers: true,
    };
    let stdout = Capture::default();
    let mut console = stdout.human_console();
    console.emit(&status).expect("the output is written");
    assert_eq!(
        stdout.text(),
        "Telemetry: unix:///run/otel/otlp.sock (failing, last export at 1970-01-01 00:00:00Z, 3 records dropped, headers from /run/credentials/piqueld.service/otlp-headers)\nTelemetry: otel production at unix:///var/lib/piqueld/telemetry/app-otel/collector/otlp.sock (connected, last export at 1970-01-01 00:00:00Z, 0 records dropped)\nTelemetry exports: daemon traces, metrics and logs; container logs and resource usage\n"
    );
}

#[test]
fn route_list_shows_visibility_dns_records_and_unready_causes() {
    use crate::output::reports::RouteRow;
    use piqueld_client::{
        RouteTarget, Visibility,
        system::{DnsRecordState, DnsRecords, RouteStatus},
    };
    let route = |hostname: &str, visibility, dns, dns_state, state: &str| RouteRow {
        environment: "staging".into(),
        route: RouteStatus {
            name: None,
            environment_id: piqueld_client::EnvironmentId::parse("env-00000001")
                .expect("the environment id parses"),
            hostname: hostname.into(),
            visibility,
            dns,
            dns_state,
            target: serde_json::from_value::<RouteTarget>(
                serde_json::json!({"service":"web","port":3000}),
            )
            .expect("the json decodes"),
            state: state.into(),
            message: "Waiting for the gateway configuration to be applied".into(),
        },
    };
    let mut rows = vec![
        route(
            "admin.example.com",
            Visibility::Private,
            DnsRecords::TailnetAddresses {
                addresses: vec!["100.64.0.1".into(), "fd7a:115c:a1e0::1".into()],
            },
            DnsRecordState::Managed,
            "pending",
        ),
        route(
            "example.com",
            Visibility::Public,
            DnsRecords::ServerAddresses {
                addresses: Vec::new(),
            },
            DnsRecordState::Manual,
            "ready",
        ),
        route(
            "www.example.com",
            Visibility::Public,
            DnsRecords::TunnelCname {
                target: "6ff42ae2-765d-4adf-8112-31c55c1551ef.cfargotunnel.com".into(),
            },
            DnsRecordState::DnsConflict,
            "ready",
        ),
    ];
    rows[1].route.name =
        Some(piqueld_client::RouteName::parse("web").expect("the route name parses"));
    let stdout = Capture::default();
    let mut console = stdout.human_console();
    console.emit(&rows).expect("the output is written");
    let text = stdout.text();
    for expected in [
        "admin.example.com  -     staging      private     pending  web:3000     managed       A/AAAA -> 100.64.0.1, fd7a:115c:a1e0::1\n\
         \x20 Waiting for the gateway configuration to be applied\n\
         example.com        web   staging      public      ready    web:3000     manual        A/AAAA -> this server's public addresses\n",
        "www.example.com    -     staging      public      ready    web:3000     dns_conflict  CNAME (proxied) -> 6ff42ae2-765d-4adf-8112-31c55c1551ef.cfargotunnel.com",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    assert_eq!(text.matches("Waiting for").count(), 1, "{text}");
}

#[test]
fn urls_print_one_line_each_with_name_state_and_what_they_wait_for() {
    let urls: Vec<piqueld_client::RouteUrl> = serde_json::from_value(serde_json::json!([
        {"name": "web", "url": "https://notes.example.com", "visibility": "public",
         "service": "web", "port": 3000, "state": "ready", "pending": []},
        {"name": null, "url": "https://admin.notes.example.com", "visibility": "private",
         "service": "web", "port": 3000, "state": "pending", "pending": [
            {"condition": "https", "message": "Ingress is disabled in daemon configuration"},
            {"condition": "service", "service": "web"}
        ]}
    ]))
    .expect("the json decodes");
    let stdout = Capture::default();
    let mut console = stdout.human_console();
    console.emit(&urls).expect("the output is written");
    assert_eq!(
        stdout.text(),
        "URL: https://notes.example.com (web) ready\n\
         URL: https://admin.notes.example.com pending: HTTPS (Ingress is disabled in daemon configuration), service web\n"
    );
}

#[test]
fn status_shows_what_registry_cleanup_deleted_and_what_it_couldnt() {
    let status = |images, failure: Option<&str>| piqueld_client::RegistryImageStatus {
        repository: "registry.example.ts.net:5000/piqueld".into(),
        images,
        deleted_images: 3,
        failure: failure.map(str::to_owned),
    };
    let deleted = "Registry images: 12 in registry.example.ts.net:5000/piqueld; cleanup deleted 3 since the daemon started";
    for (registry, expected) in [
        (status(Some(12), None), format!("{deleted}\n")),
        (
            status(Some(12), Some("connection refused")),
            format!("{deleted}; the last cleanup couldn't delete them all: connection refused"),
        ),
        (
            status(None, Some("connection refused")),
            "Registry images: registry.example.ts.net:5000/piqueld not listed yet; cleanup deleted 3".to_owned(),
        ),
    ] {
        let stdout = Capture::default();
        stdout.human_console().emit(&registry).expect("the output is written");
        let text = stdout.text();
        assert!(text.contains(&expected), "{text}");
    }
}

#[test]
fn status_shows_the_build_machine_and_its_latest_check() {
    use piqueld_client::system::{BuilderCheck, BuilderStatus};
    let status = |last_check| BuilderStatus {
        endpoint: "tcp://build.example.ts.net:1234".into(),
        repository: "build.example.ts.net:5000/piqueld".into(),
        last_check,
    };
    let unreachable = BuilderCheck {
        reachable: false,
        checked_at_ms: 1_792_839_646_134,
        message: Some("connection refused".into()),
    };
    for (builder, expected) in [
        (status(None), "(not checked yet)"),
        (
            status(Some(unreachable)),
            "(unreachable at 2026-10-24 11:00:46Z: connection refused)",
        ),
    ] {
        let stdout = Capture::default();
        stdout
            .human_console()
            .emit(&builder)
            .expect("the output is written");
        let text = stdout.text();
        assert!(
            text.contains(&format!(
                "Build machine: tcp://build.example.ts.net:1234 pushing to build.example.ts.net:5000/piqueld {expected}"
            )),
            "{text}"
        );
    }
}

#[test]
fn build_list_shows_where_and_for_which_platform_a_build_ran_and_its_base_images() {
    let base = format!("alpine:3.20@sha256:{}", "a".repeat(64));
    let page: piqueld_client::Page<piqueld_client::BuildRecord> = serde_json::from_value(serde_json::json!({
        "items": [{
            "id": 7,
            "environment_id": "env-01a16d91fb2c7b93bfe138a7d95dc560",
            "operation_id": "op-1",
            "service": "web",
            "source": {"type": "image", "image": "docker.io/library/nginx:1.27"},
            "state": "succeeded",
            "started_at_ms": 1_792_839_646_134_i64,
            "finished_at_ms": null,
            "commit": null,
            "image_id": "build.example.ts.net:5000/piqueld@sha256:".to_owned() + &"b".repeat(64),
            "built_on": "build_machine",
            "provenance": {
                "platform": "linux/arm64",
                "builder": "tcp://build.example.ts.net:1234",
                "base_images": [base],
            },
            "log_bytes": 0,
            "log_truncated": false,
            "log_expired": false,
        }],
        "next_cursor": null,
    }))
    .expect("the page decodes");
    let stdout = Capture::default();
    stdout
        .human_console()
        .emit(&page)
        .expect("the output is written");
    let text = stdout.text();
    assert!(
        text.contains("on the build machine tcp://build.example.ts.net:1234 (linux/arm64)\n"),
        "{text}"
    );
    assert!(text.contains(&format!("\n    from {base}\n")), "{text}");
}
