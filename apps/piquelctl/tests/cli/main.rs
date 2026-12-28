//! Black-box command, transport, pagination, safety, and output tests.

#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "Integration tests and their helpers fail the test by panicking."
)]

#[path = "../support/mod.rs"]
mod support;

use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    any::Any,
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
        process::CommandExt,
    },
    panic::{self, AssertUnwindSafe},
    path::PathBuf,
    process::{Child, ChildStderr, Command, Output, Stdio},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};
use tempfile::{TempDir, tempdir};

const MANIFEST: &str = r#"api_version = "piqueld.dev/v1alpha1"
kind = "Application"

[metadata]
name = "notes"

[[spec.services]]
name = "web"

[spec.services.source]
type = "image"
image = "ghcr.io/example/notes:1.4.0"
"#;

#[derive(Clone, Debug)]
struct Request {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

#[derive(Clone, Debug)]
struct Reply {
    status: &'static str,
    content_type: &'static str,
    body: Vec<u8>,
    connection: Connection,
    /// Signalled once an upgraded exec session has read its exec request.
    exec_started: Option<mpsc::Sender<()>>,
}

impl Reply {
    /// Replies `status` with `body` as JSON, such as an API error.
    fn status(status: &'static str, body: &Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: serde_json::to_vec(body).expect("JSON response"),
            connection: Connection::Answer,
            exec_started: None,
        }
    }

    /// Replies `status` with `data` in the API's `data` envelope.
    fn enveloped(status: &'static str, data: Value) -> Self {
        let envelope = serde_json::Map::from_iter([("data".to_owned(), data)]);
        Self::status(status, &Value::Object(envelope))
    }

    fn json(data: Value) -> Self {
        Self::enveloped("200 OK", data)
    }

    /// Replies with `data` as the whole body, as authentication endpoints do.
    fn bare(data: &Value) -> Self {
        Self::status("200 OK", data)
    }

    fn accepted(data: Value) -> Self {
        Self::enveloped("202 Accepted", data)
    }

    /// Accepts an exec WebSocket; see [`echo_exec`].
    fn upgrade() -> Self {
        Self {
            status: "101 Switching Protocols",
            content_type: "",
            body: Vec::new(),
            connection: Connection::Answer,
            exec_started: None,
        }
    }

    /// Accepts an exec WebSocket like [`Reply::upgrade`], then signals
    /// `started` once the exec request was read, so a test can act during
    /// the session.
    fn upgrade_signalling(started: mpsc::Sender<()>) -> Self {
        Self {
            exec_started: Some(started),
            ..Self::upgrade()
        }
    }

    /// Streams each of `timelines` as a `timeline` server-sent event, then
    /// ends the stream, as the daemon's timeline stream does when it stops.
    fn timelines(timelines: &[Value]) -> Self {
        Self::stream("timeline", timelines)
    }

    /// Streams each of `messages` as a server-sent event named `name`, then
    /// ends the stream, as the daemon's streams do when it stops.
    fn stream(name: &str, messages: &[Value]) -> Self {
        let mut body = Vec::new();
        for message in messages {
            write!(body, "event: {name}\ndata: {message}\n\n").expect("writes to a Vec");
        }
        Self {
            status: "200 OK",
            content_type: "text/event-stream",
            body,
            connection: Connection::Answer,
            exec_started: None,
        }
    }

    /// Streams a timeline of `operation` alone; see [`timeline`].
    fn timeline(operation: &Value) -> Self {
        Self::timelines(&[timeline(operation, &json!([]))])
    }

    /// Replies `500` with `failure` as the error, which the CLI never
    /// retries, so a test whose server failed ends at once.
    fn failure(failure: &str) -> Self {
        Self::status(
            "500 Internal Server Error",
            &json!({"code": "test_server_failed", "message": failure}),
        )
    }

    fn dropped() -> Self {
        Self {
            status: "200 OK",
            content_type: "application/json",
            body: Vec::new(),
            connection: Connection::Close,
            exec_started: None,
        }
    }

    /// Never answers: the connection stays open until the client gives up.
    fn stalled() -> Self {
        Self {
            connection: Connection::Stall,
            ..Self::dropped()
        }
    }

    /// Writes this reply to `stream`, whose request sent `websocket_key`,
    /// as its [`Connection`] says.
    fn write(self, mut stream: Box<dyn Stream>, websocket_key: Option<String>) {
        match self.connection {
            Connection::Answer => {}
            Connection::Close => return,
            Connection::Stall => {
                thread::spawn(move || {
                    let mut buffer = [0_u8; 64];
                    while stream.read(&mut buffer).is_ok_and(|read| read > 0) {}
                });
                return;
            }
        }
        if self.status == Self::upgrade().status {
            let accept = tokio_tungstenite::tungstenite::handshake::derive_accept_key(
                websocket_key.expect("WebSocket key").as_bytes(),
            );
            write!(
                stream,
                "HTTP/1.1 101 Switching Protocols\r\nconnection: upgrade\r\nupgrade: websocket\r\nsec-websocket-accept: {accept}\r\n\r\n"
            )
            .expect("upgrade response");
            echo_exec(stream, self.exec_started);
            return;
        }
        let header = format!(
            "HTTP/1.1 {}\r\ncontent-type: {}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            self.status,
            self.content_type,
            self.body.len()
        );
        if let Err(error) = stream
            .write_all(header.as_bytes())
            .and_then(|()| stream.write_all(&self.body))
        {
            assert!(
                matches!(
                    error.kind(),
                    std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
                ),
                "HTTP response: {error}"
            );
        }
    }
}

/// What the test server does with a connection once it read its request.
#[derive(Clone, Copy, Debug)]
enum Connection {
    /// Writes the reply, then closes the connection.
    Answer,
    /// Closes the connection without replying.
    Close,
    /// Holds the connection open without replying until the client closes
    /// it, so only the client's own timeout ends the request.
    Stall,
}

enum Endpoint {
    Tcp(SocketAddr),
    Unix(PathBuf),
}

struct TestServer {
    endpoint: Endpoint,
    served: Arc<Mutex<Served>>,
    directory: TempDir,
    join: Option<thread::JoinHandle<()>>,
}

/// The method of the request [`TestServer::finish`] sends to end the server,
/// for the server's own directory as its target. A TCP port freed by one
/// server can be another's by then, so a server ignores other targets.
const FINISH: &str = "FINISH";

impl TestServer {
    /// Ends the server once the client exited, and returns the requests it
    /// served. The server answers the connections the client left queued,
    /// then reaches this one's [`FINISH`] request and stops. Panics with the
    /// server's failure, if it failed: see [`start_server`].
    fn finish(mut self) -> Vec<Request> {
        let request = format!(
            "{FINISH} {} HTTP/1.1\r\n\r\n",
            self.directory.path().display()
        );
        #[expect(
            clippy::let_underscore_must_use,
            reason = "the server may already have finished"
        )]
        let _ = match &self.endpoint {
            Endpoint::Tcp(address) => TcpStream::connect(address)
                .and_then(|mut stream| stream.write_all(request.as_bytes())),
            Endpoint::Unix(path) => UnixStream::connect(path)
                .and_then(|mut stream| stream.write_all(request.as_bytes())),
        };
        self.join
            .take()
            .expect("server join handle")
            .join()
            .expect("server thread");
        let served = std::mem::take(&mut *self.served.lock());
        if let Some(failure) = served.failure {
            panic!("the test server failed: {failure}");
        }
        served.requests
    }

    /// A `piquelctl` command connected to this server.
    fn command(&self) -> Command {
        let mut command = support::command();
        match &self.endpoint {
            Endpoint::Tcp(address) => command.args(["--url", &format!("http://{address}/")]),
            Endpoint::Unix(path) => command.args(["--socket", path.to_str().expect("socket path")]),
        };
        command
    }
}

/// Bounds how long a connected client can stall a read, so a stalled request
/// fails the test instead of blocking `finish()`.
const READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Checks the result of applying [`READ_TIMEOUT`] to an accepted
/// connection. macOS refuses it with `InvalidInput` once the peer closed,
/// which leaves nothing to stall on, so that connection is served as is.
fn bound_reads(applied: std::io::Result<()>) {
    if let Err(error) = applied {
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::InvalidInput,
            "read timeout applies: {error}"
        );
    }
}

/// Serves connections over a Unix socket or TCP until
/// [`TestServer::finish`], each with one request answered by `handler`.
/// A request beyond the first `expected_requests`, or a panic while serving
/// one, fails the server: it answers that request and every later one with
/// [`Reply::failure`] naming it, so the CLI stops instead of retrying, and
/// `finish` panics with it. A test that doesn't count its requests serves
/// `usize::MAX`.
fn start_server<F>(unix: bool, expected_requests: usize, mut handler: F) -> TestServer
where
    F: FnMut(Request) -> Reply + Send + 'static,
{
    let directory = tempdir().expect("temporary server directory");
    let served = Arc::new(Mutex::new(Served::default()));
    let mut serve = {
        let served = Arc::clone(&served);
        let finish = directory.path().display().to_string();
        move |mut accept: Accept| {
            while let Ok(mut stream) = accept() {
                let finished =
                    panic::catch_unwind(AssertUnwindSafe(|| match read_request(&mut stream) {
                        Some(request) if request.method == FINISH => request.path == finish,
                        Some(request) => {
                            serve_request(
                                stream,
                                request,
                                &served,
                                expected_requests,
                                &mut handler,
                            );
                            false
                        }
                        None => false,
                    }));
                match finished {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(panic) => served.lock().fail("reading a request", &*panic),
                }
            }
        }
    };
    let (endpoint, accept): (_, Accept) = if unix {
        let path = directory.path().join("piqueld.sock");
        let listener = UnixListener::bind(&path).expect("Unix listener");
        let accept = move || {
            let (stream, _) = listener.accept()?;
            bound_reads(stream.set_read_timeout(Some(READ_TIMEOUT)));
            Ok(Box::new(stream) as Box<dyn Stream>)
        };
        (Endpoint::Unix(path), Box::new(accept))
    } else {
        let listener = TcpListener::bind("127.0.0.1:0").expect("TCP listener");
        let address = listener.local_addr().expect("TCP address");
        let accept = move || {
            let (stream, _) = listener.accept()?;
            bound_reads(stream.set_read_timeout(Some(READ_TIMEOUT)));
            Ok(Box::new(stream) as Box<dyn Stream>)
        };
        (Endpoint::Tcp(address), Box::new(accept))
    };
    TestServer {
        endpoint,
        served,
        directory,
        join: Some(thread::spawn(move || serve(accept))),
    }
}

/// A connection the test server reads a request from and answers.
trait Stream: Read + Write + Send {}
impl<S: Read + Write + Send> Stream for S {}

/// Accepts the listener's next connection.
type Accept = Box<dyn FnMut() -> std::io::Result<Box<dyn Stream>> + Send>;

/// What a [`TestServer`] served, shared between its thread and the test.
#[derive(Default)]
struct Served {
    /// Every request read, in order.
    requests: Vec<Request>,
    /// What went wrong first: a request beyond the expected ones, or a panic
    /// while serving one.
    failure: Option<String>,
}

impl Served {
    /// Records `request` and returns `handler`'s reply to it, or
    /// [`Reply::failure`] once the server failed: this request is beyond the
    /// first `expected`, `handler` panics on it, or an earlier one failed.
    fn reply(
        &mut self,
        request: Request,
        expected: usize,
        handler: &mut impl FnMut(Request) -> Reply,
    ) -> Reply {
        self.requests.push(request.clone());
        let number = self.requests.len();
        let target = format!("request {number}, {} {}", request.method, request.path);
        if self.failure.is_none() && number <= expected {
            match panic::catch_unwind(AssertUnwindSafe(|| handler(request))) {
                Ok(reply) => return reply,
                Err(panic) => self.fail(&target, &*panic),
            }
        }
        Reply::failure(
            self.failure
                .get_or_insert_with(|| format!("{target}, is beyond the {expected} expected")),
        )
    }

    /// Records `panic`, raised while serving `target`, unless the server
    /// already failed.
    fn fail(&mut self, target: &str, panic: &(dyn Any + Send)) {
        let message = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied())
            .unwrap_or("panicked");
        self.failure
            .get_or_insert_with(|| format!("{target}: {message}"));
    }
}

/// Answers `request` with the reply [`Served::reply`] gives it. A panic
/// while answering fails the server, naming the request.
fn serve_request(
    stream: Box<dyn Stream>,
    request: Request,
    served: &Mutex<Served>,
    expected: usize,
    handler: &mut impl FnMut(Request) -> Reply,
) {
    let websocket_key = request.headers.get("sec-websocket-key").cloned();
    let target = format!("{} {}", request.method, request.path);
    let reply = served.lock().reply(request, expected, handler);
    if let Err(panic) = panic::catch_unwind(AssertUnwindSafe(|| reply.write(stream, websocket_key)))
    {
        let mut served = served.lock();
        let number = served.requests.len();
        served.fail(&format!("answering request {number}, {target}"), &*panic);
    }
}

/// Checks the exec request for `cat -`, signals `started` if given, echoes
/// standard input until it closes, then reports stderr and exit code 3. A
/// client that disconnects first gets nothing.
fn echo_exec<S: Read + Write>(stream: S, started: Option<mpsc::Sender<()>>) {
    use piqueld_client::exec::{ExecFrame, ExecInput, ExecOutput};
    use tokio_tungstenite::tungstenite::{Message, WebSocket, protocol::Role};
    let mut socket = WebSocket::from_raw_socket(stream, Role::Server, None);
    let Ok(Message::Text(request)) = socket.read() else {
        panic!("exec request")
    };
    assert_eq!(
        serde_json::from_str::<Value>(request.as_str()).expect("exec request"),
        json!({"service": "web", "command": ["cat", "-"], "stdin": true, "tty": null})
    );
    if let Some(started) = started {
        started.send(()).expect("test is waiting");
    }
    let mut stdin = Vec::new();
    loop {
        match socket.read() {
            Ok(Message::Binary(data)) => match ExecInput::decode(&data).expect("exec input") {
                ExecInput::Stdin(data) => stdin.extend(data),
                ExecInput::CloseStdin => break,
                frame @ ExecInput::Resize(_) => panic!("unexpected exec input {frame:?}"),
            },
            Ok(message) => panic!("unexpected exec message {message:?}"),
            Err(_) => return,
        }
    }
    for frame in [
        ExecOutput::Stdout(stdin),
        ExecOutput::Stderr(b"closed".to_vec()),
        ExecOutput::Exit(3),
    ] {
        socket
            .send(Message::binary(frame.encode()))
            .expect("exec output");
    }
    #[expect(
        clippy::let_underscore_must_use,
        reason = "the client may have closed first"
    )]
    let _ = socket.close(None);
}

fn read_request<S: Read>(stream: &mut S) -> Option<Request> {
    let mut bytes = Vec::new();
    let header_end;
    loop {
        let mut buffer = [0_u8; 4096];
        let read = stream.read(&mut buffer).expect("HTTP request");
        if read == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..read]);
        if let Some(position) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
            header_end = position + 4;
            break;
        }
    }

    let body_start = header_end;
    let header_text = String::from_utf8_lossy(&bytes[..body_start - 4]);
    let mut lines = header_text.lines();
    let request_line = lines.next().expect("request line");
    let mut request_parts = request_line.split_whitespace();
    let method = request_parts.next().expect("HTTP method").to_owned();
    let path = normalize_target(request_parts.next().expect("HTTP path"));
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    while bytes.len() < body_start + content_length {
        let mut buffer = [0_u8; 4096];
        let read = stream.read(&mut buffer).expect("HTTP request body");
        assert_ne!(read, 0, "request ended before Content-Length");
        bytes.extend_from_slice(&buffer[..read]);
    }

    Some(Request {
        method,
        path,
        headers,
        body: bytes[body_start..body_start + content_length].to_vec(),
    })
}

fn normalize_target(target: &str) -> String {
    let Some(authority_and_path) = target.split_once("://").map(|(_, value)| value) else {
        return target.to_owned();
    };
    authority_and_path.find('/').map_or_else(
        || "/".to_owned(),
        |index| authority_and_path[index..].to_owned(),
    )
}

/// The `--timeout` of tests about what the CLI does rather than when: long
/// enough that a loaded machine never trips it, so a slow reply never makes
/// the CLI send a request again.
const TIMEOUT: &str = "30s";

fn run(server: &TestServer, arguments: &[&str]) -> Output {
    run_with_timeout(server, arguments, TIMEOUT)
}

fn run_with_timeout(server: &TestServer, arguments: &[&str], timeout: &str) -> Output {
    run_with_format(server, arguments, timeout, true)
}

fn run_human(server: &TestServer, arguments: &[&str]) -> Output {
    run_with_format(server, arguments, TIMEOUT, false)
}

fn run_with_format(server: &TestServer, arguments: &[&str], timeout: &str, json: bool) -> Output {
    let mut command = server.command();
    if json {
        command.arg("--json");
    }
    command
        .args(["--timeout", timeout])
        .args(arguments)
        .output()
        .expect("piquelctl process")
}

/// Sends `child` the signal Ctrl-C does, once it had time to wait for one.
fn interrupt(child: &Child) {
    // wall-clock: nothing outside piquelctl shows that it blocks on a read or
    // listens for the signal, so give it time to.
    #[expect(
        clippy::disallowed_methods,
        reason = "The tests are synchronous, so they cannot await `wait::pause`."
    )]
    thread::sleep(Duration::from_millis(200));
    Command::new("kill")
        .args(["-INT", &child.id().to_string()])
        .status()
        .expect("send SIGINT");
}

/// A `piquelctl` process in its own process group, which is killed with the
/// opener it started when a test fails before it exited.
struct Running {
    /// The process, until it exited.
    child: Option<Child>,
    /// Its standard error, which a read holds meanwhile.
    stderr: Option<BufReader<ChildStderr>>,
}

impl Running {
    /// The first line on standard error.
    fn first_line(&mut self) -> String {
        let mut stderr = self.stderr.take().expect("child stderr");
        let (line, stderr) = bounded("piquelctl prints a line", move || {
            let mut line = String::new();
            stderr.read_line(&mut line).map(|_| (line, stderr))
        });
        self.stderr = Some(stderr);
        line
    }

    /// Waits for the process to exit, which closes its output, and returns
    /// what it printed after [`Running::first_line`].
    fn finish(mut self) -> Output {
        let child = self.child.as_mut().expect("a running child");
        let mut stdout = child.stdout.take().expect("child stdout");
        let mut stderr = self.stderr.take().expect("child stderr");
        let (stdout, stderr) = bounded("piquelctl exits", move || {
            let (mut output, mut errors) = (Vec::new(), Vec::new());
            stdout.read_to_end(&mut output)?;
            stderr.read_to_end(&mut errors)?;
            Ok((output, errors))
        });
        let status = child.wait().expect("the exited child is reaped");
        self.child = None;
        Output {
            status,
            stdout,
            stderr,
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            Command::new("kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .status()
                .expect("send SIGKILL");
            child.wait().expect("the killed child is reaped");
        }
    }
}

/// What the blocking `read` returns, failing the test when `what` hasn't
/// happened within [`READ_TIMEOUT`].
fn bounded<T: Send + 'static>(
    what: &str,
    read: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> T {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(read()));
    receiver
        .recv_timeout(READ_TIMEOUT)
        .expect(what)
        .expect("the read succeeds")
}

/// Stands in for the default browser's opener, reporting its arguments.
struct Opener {
    /// The home directory of the commands it opens pages for, with the
    /// opener in `bin`.
    home: TempDir,
}

impl Opener {
    /// An opener in a new home directory, which exits with `code`.
    fn new(code: u8) -> Self {
        let home = tempdir().expect("temporary home directory");
        let made = Command::new("mkfifo")
            .arg(home.path().join("opened"))
            .status()
            .expect("mkfifo runs");
        assert!(made.success());
        let bin = home.path().join("bin");
        fs::create_dir(&bin).expect("the opener's directory is created");
        for name in ["xdg-open", "open"] {
            let program = bin.join(name);
            fs::write(
                &program,
                format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$HOME/opened\"\nexit {code}\n"),
            )
            .expect("the opener is written");
            fs::set_permissions(&program, fs::Permissions::from_mode(0o700))
                .expect("the opener is executable");
        }
        Self { home }
    }

    /// Removes the opener, so that opening a page fails the command.
    fn uninstall(&self) {
        fs::remove_dir_all(self.home.path().join("bin")).expect("the opener is removed");
    }

    /// Starts `command` with this opener as its only program.
    fn spawn(&self, command: &mut Command) -> Running {
        let mut child = command
            .env("HOME", self.home.path())
            .env("PATH", self.home.path().join("bin"))
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("piquelctl process");
        Running {
            stderr: child.stderr.take().map(BufReader::new),
            child: Some(child),
        }
    }

    /// The arguments piquelctl started the opener with, once it did.
    fn arguments(&self) -> String {
        let opened = self.home.path().join("opened");
        bounded("piquelctl opens a page", move || fs::read_to_string(opened))
    }

    /// Waits for piquelctl to open a page, checks that the opener got only
    /// the path of a file private to the user, and returns the URL that page
    /// leads the browser to.
    fn opened(&self) -> String {
        let arguments = self.arguments();
        let path = PathBuf::from(arguments.trim_end());
        assert_eq!(vec![path.clone()], self.pages(), "{arguments}");
        let mode = fs::metadata(&path).expect("the page exists").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
        let page = fs::read_to_string(&path).expect("the page is read");
        let (_, url) = page.split_once("0;url=").expect("the page redirects");
        let (url, _) = url.split_once('"').expect("the URL ends");
        let response = browse(url);
        let (_, target) = response
            .split_once("location: ")
            .expect("the page's address redirects");
        let (target, _) = target.split_once("\r\n").expect("the header ends");
        target.to_owned()
    }

    /// The pages in the home directory.
    fn pages(&self) -> Vec<PathBuf> {
        fs::read_dir(self.home.path())
            .expect("the home directory is listed")
            .map(|entry| entry.expect("an entry").path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "html")
            })
            .collect()
    }
}

/// Gets `url`, a page piquelctl serves on a loopback port, as a browser
/// does, returning the whole response.
fn browse(url: &str) -> String {
    let (address, path) = url
        .strip_prefix("http://")
        .and_then(|url| url.split_once('/'))
        .expect("a loopback URL");
    let mut stream = TcpStream::connect(address).expect("the page is served");
    bound_reads(stream.set_read_timeout(Some(READ_TIMEOUT)));
    write!(
        stream,
        "GET /{path} HTTP/1.1\r\nhost: {address}\r\nconnection: close\r\n\r\n"
    )
    .expect("the request is sent");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .expect("the response is read");
    response
}

fn write_manifest(directory: &TempDir) -> PathBuf {
    let path = directory.path().join("application.toml");
    fs::write(&path, MANIFEST).expect("manifest");
    path
}

fn app_view(id: &str, name: &str) -> Value {
    json!({
        "application": {
            "id": id,
            "api_version": "piqueld.dev/v1alpha1",
            "kind": "Application",
            "metadata": {"name": name},
            "spec": {
                "services": [{
                    "name": "web",
                    "source": {"type": "image", "image": "ghcr.io/example/notes:1.4.0"},
                    "replicas": 2,
                    "environment": {},
                    "command": [],
                    "arguments": [],
                    "mounts": [],
                    "healthcheck": null,
                    "resources": null
                }],
                "volumes": [{"name": "data"}]
            }
        },
        "generation": 1, "spec_hash": "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "delete_intent": false,
        "created_at_ms": 1,
        "updated_at_ms": 1,
        "environments": [environment(id, id, "production")]
    })
}

/// An environment of application `application`. The fixtures' `production`
/// environments share their application's ID, for brevity.
fn environment(application: &str, id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "application_id": application,
        "name": name,
        "source": {"type": "saved"},
        "resolved_generation": 1,
        "delete_intent": false,
        "created_at_ms": 1,
        "updated_at_ms": 1
    })
}

fn app_summary(id: &str, name: &str) -> Value {
    json!({
        "id": id,
        "name": name,
        "generation": 1,
        "delete_intent": false,
        "created_at_ms": 1,
        "updated_at_ms": 1,
        "environments": [environment(id, id, "production")]
    })
}

fn page(items: Vec<Value>, next_cursor: Option<&str>) -> Value {
    let items = items.into_iter().collect::<Vec<_>>();
    json!({"items": items, "next_cursor": next_cursor})
}

fn status(id: &str, state: &str) -> Value {
    json!({
        "environment_id": id,
        "state": state,
        "message": null,
        "updated_at_ms": 1
    })
}

fn plan(id: &str) -> Value {
    json!({
        "application_id": id,
        "generation": u64::from(!id.starts_with("preview-")),
        "identical": false, "operation": null, "changes": [],
        "plan": {
            "actions": [],
            "diagnostics": []
        },
        "rollouts": []
    })
}

fn accepted(id: &str) -> Value {
    json!({
        "generation": 1, "operation_id": "operation-01",
        "environment_id": id
    })
}

/// A saved configuration without a deployment, as returned by edits.
fn saved() -> Value {
    json!({"application_id": "app-notes-01", "generation": 2, "operation_id": null})
}

/// An accepted application deletion with one environment.
fn deleted(id: &str) -> Value {
    json!({"application_id": id, "generation": 2, "operations": [accepted(id)]})
}

fn operation(state: &str) -> Value {
    let failed = state == "failed";
    json!({
        "id": "operation-01",
        "environment_id": "app-notes-01",
        "kind": "apply", "generation": 1, "attempt": 1,
        "state": state,
        "error_code": if failed { json!("runtime_failed") } else { Value::Null },
        "error_message": if failed { json!("runtime reconciliation failed") } else { Value::Null },
        "created_at_ms": 1,
        "updated_at_ms": 2,
        "started_at_ms": 1,
        "finished_at_ms": if state == "succeeded" { json!(2) } else { Value::Null }
    })
}

/// The timeline of `operation`, with `steps`.
fn timeline(operation: &Value, steps: &Value) -> Value {
    json!({"operation": operation, "steps": steps, "cursor": 1})
}

/// The path of `operation-01`'s timeline stream.
const TIMELINE_STREAM: &str = "/api/v1/operations/operation-01/timeline/stream";

/// Serves `piquelctl status`: the daemon's status, `instance-test`, after
/// `delay`, then a `404` for the ingress readiness it reads next, which it
/// shows only when the daemon reports it.
fn status_server(unix: bool, delay: Duration) -> TestServer {
    let mut reads = 0;
    start_server(unix, 2, move |request| {
        reads += 1;
        assert_eq!(request.method, "GET");
        match (reads, request.path.as_str()) {
            (1, "/api/v1/system/status") => {
                // wall-clock: piquelctl is a real process, whose clock the
                // test can't pause.
                #[expect(
                    clippy::disallowed_methods,
                    reason = "The mock server's handler is a synchronous closure, so it cannot await `wait::pause`."
                )]
                thread::sleep(delay);
                Reply::json(json!({
                    "status": "running", "api_version": "v1",
                    "daemon_version": "0.1.0", "instance_id": "instance-test"
                }))
            }
            (2, "/api/v1/system/readiness") => Reply::status(
                "404 Not Found",
                &json!({"code": "not_found", "message": "no readiness"}),
            ),
            (read, path) => panic!("unexpected read {read} of {path}"),
        }
    })
}

fn assert_json_success(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.stdout.is_empty(), "JSON stdout must not be empty");
    serde_json::from_slice(&output.stdout).expect("clean JSON stdout")
}

/// `notes`, with its `production` environment and one preview,
/// `env-preview-01`.
fn notes_with_a_preview() -> Value {
    let mut view = app_view("app-notes-01", "notes");
    view["previews"] = json!([environment(
        "app-notes-01",
        "env-preview-01",
        "notes-feat-login-0a1b2c"
    )]);
    view
}

/// Runs `arguments` against a server that serves `view` as `app-notes-01`,
/// asserting they save only `expected` with one `method` request to the
/// application's `path`, conditioned on the inspected revision.
fn assert_saves(
    view: Value,
    arguments: &[&str],
    method: &'static str,
    path: &str,
    expected: &Value,
) -> Output {
    let path =
        format!("/api/v1/applications/app-notes-01/{path}?deploy=false&expected_generation=1");
    let expected = expected.clone();
    let server = start_server(false, 2, move |request| {
        if request.method == "GET" {
            assert_eq!(request.path, "/api/v1/applications/app-notes-01");
            return Reply::json(view.clone());
        }
        assert_eq!(request.method, method);
        assert_eq!(request.path, path);
        assert_eq!(
            serde_json::from_slice::<Value>(&request.body).expect("the json decodes"),
            expected
        );
        assert!(request.headers.contains_key("idempotency-key"));
        Reply::json(saved())
    });
    let output = run(&server, arguments);
    assert_eq!(assert_json_success(&output)["generation"], 2);
    assert_eq!(server.finish().len(), 2);
    output
}

/// An application with `production` and `staging` environments.
fn two_environment_view() -> Value {
    let mut view = app_view("app-notes-01", "notes");
    view["environments"]
        .as_array_mut()
        .expect("environments")
        .push(environment("app-notes-01", "env-staging-01", "staging"));
    view
}

/// Serves `view` as `app-notes-01` and answers one `method` request to
/// `path`, which must carry the JSON `body`, with `reply`.
fn request_server(
    view: Value,
    method: &'static str,
    path: &'static str,
    body: Value,
    reply: Reply,
) -> TestServer {
    start_server(false, 2, move |request| {
        if request.path == "/api/v1/applications/app-notes-01" {
            return Reply::json(view.clone());
        }
        assert_eq!(
            (request.method.as_str(), request.path.as_str()),
            (method, path)
        );
        let sent: Value = serde_json::from_slice(&request.body).expect("JSON body");
        assert_eq!(sent, body);
        reply.clone()
    })
}

/// The environment's detail after `latest` was accepted, with its `web`
/// service healthy or not and one named URL in `url_state`.
fn detail(latest: &str, healthy: bool, url_state: &str) -> Value {
    let mut latest_operation = operation("succeeded");
    latest_operation["id"] = json!(latest);
    let pending = if url_state == "ready" {
        json!([])
    } else {
        json!([{"condition": "https", "message": "Public HTTPS is not verified yet"}])
    };
    json!({
        "environment": environment("app-notes-01", "app-notes-01", "production"),
        "application": app_view("app-notes-01", "notes"),
        "manifest": null,
        "status": status("app-notes-01", "ready"),
        "observed": {
            "services": [{
                "name": "web", "image": null, "desired_replicas": 2, "observed_replicas": 2,
                "healthy_replicas": if healthy { 2 } else { 1 },
                "convergence": if healthy { "converged" } else { "degraded" },
                "diagnostics": []
            }],
            "network_count": 1, "volume_count": 0
        },
        "latest_operation": latest_operation,
        "diagnostics": [],
        "urls": [{
            "name": "web", "url": "https://notes.example.com", "visibility": "public",
            "service": "web", "port": 3000, "state": url_state, "pending": pending
        }]
    })
}

mod accounts;
mod applications;
mod builds;
mod editing;
mod environments;
mod exec;
mod notifications;
mod operations;
mod output;
mod secrets;
mod setup;
mod system;
