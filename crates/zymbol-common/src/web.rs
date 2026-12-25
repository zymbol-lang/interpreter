//! `std/web` — a web service: a program that is asked over HTTP and answers
//! (`zymbol-design/WEB_SERVICES.md`).
//!
//! **The program is one thread and asks for its next request**, with a limit of
//! time. One thread of the host listens, and one for each connection reads
//! what comes, hands it over whole and writes the answer. What is not a request
//! a program can answer never reaches it: the thread answers by itself
//! ([`Refusal`], D-22).
//!
//! HTTP/1.1 over the sockets of the standard library. Where the protocol lets a
//! reader guess, this one refuses: two lengths, a length and `chunked`, a line
//! that ends in a bare `\n`, a folded header. A proxy in front that guessed
//! otherwise would see other requests in the same bytes.

use crate::native::{at_exit, bytes_of, text_of, Answer, Arg, Hard, Outcome};
use crate::net::{header_dictionary, headers_of, not_a_byte, text_or_soft, with_content_type};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// `(name, arity)` of every function; a negative arity is variadic.
pub const FUNCTIONS: &[(&str, i8)] = &[
    ("listen", 3),
    ("next", 2),
    ("reply", -1),
    ("reply_json", -1),
    ("reply_bytes", -1),
    ("body_bytes", 2),
    ("close", 1),
];

const HEAD_LIMIT: usize = 16 * 1024;
const BODY_LIMIT: usize = 16 * 1024 * 1024;
const CONNECTIONS: usize = 256;
/// The whole of the headers, from their first byte.
const HEAD_TIME: Duration = Duration::from_secs(10);
/// A silence in a body, or in who reads an answer.
const BODY_TIME: Duration = Duration::from_secs(30);
/// An open connection that asks for nothing.
const IDLE_TIME: Duration = Duration::from_secs(15);
/// What an answer already given has to go out when the server closes.
const CLOSING_TIME: Duration = Duration::from_secs(1);

struct Server {
    shared: Arc<Shared>,
    address: SocketAddr,
    listening: std::thread::JoinHandle<()>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// A request came, an answer was given, one went out, or it is closing.
    changed: Condvar,
}

#[derive(Default)]
struct State {
    /// Requests nobody has taken.
    waiting: VecDeque<Request>,
    /// Requests the program has and has not answered, with their bodies.
    taken: HashMap<i64, Vec<u8>>,
    /// Answers whose connection has not picked them up.
    answers: HashMap<i64, Reply>,
    /// Every open connection, and whether a request of its own is on the way.
    connections: HashMap<u64, (TcpStream, bool)>,
    closing: bool,
}

struct Request {
    id: i64,
    head: Head,
    client: String,
    body: Vec<u8>,
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn wait<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(state).unwrap_or_else(|e| e.into_inner())
    }
    /// Wait until `ready`, or until `deadline`; `None` is no deadline.
    fn wait_until(&self, deadline: Option<Instant>, ready: impl Fn(&State) -> bool) -> MutexGuard<'_, State> {
        let mut state = self.lock();
        while !ready(&state) {
            let Some(at) = deadline else {
                state = self.wait(state);
                continue;
            };
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self.changed.wait_timeout(state, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        state
    }
}

static SERVERS: LazyLock<Mutex<HashMap<String, Server>>> = LazyLock::new(Mutex::default);
/// One count for every server, so that a request is never another's.
static NEXT_ID: AtomicI64 = AtomicI64::new(1);

fn table() -> MutexGuard<'static, HashMap<String, Server>> {
    SERVERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Why a call does not answer.
enum Failure {
    /// The program's own mistake: raised.
    Mistake(Hard),
    /// Something outside it: a soft `##Network`, a value.
    Network(String),
}

impl From<Hard> for Failure {
    fn from(h: Hard) -> Self {
        Failure::Mistake(h)
    }
}

/// Call `web::name` with `args`.
pub fn call(name: &str, args: Vec<Arg>) -> Outcome {
    match run(name, args) {
        Ok(answer) => Ok(answer),
        Err(Failure::Network(message)) => Ok(Answer::Soft("Network", message)),
        Err(Failure::Mistake(mistake)) => Err(mistake),
    }
}

fn run(name: &str, args: Vec<Arg>) -> Result<Answer, Failure> {
    let wrong = |expected: &str| Err(Hard(format!("web::{name}: expected {expected}")).into());
    let mut args = args.into_iter();
    let first = args.next();
    let Some(Arg::Text(server)) = first else {
        return wrong(match name {
            "listen" => "(String name, String address, Int port)",
            "next" => "(String, Int)",
            "close" => "(String)",
            "body_bytes" => "(String, a request)",
            _ => "(String, a request, Int status, String [, headers])",
        });
    };
    match name {
        "listen" => match (args.next(), args.next()) {
            (Some(Arg::Text(address)), Some(Arg::Int(port))) => listen(server, &address, port),
            _ => wrong("(String name, String address, Int port)"),
        },
        "next" => match args.next() {
            Some(Arg::Int(ms)) => next(&server, ms),
            _ => wrong("(String, Int)"),
        },
        "body_bytes" => match args.next() {
            Some(Arg::Numbered(id)) => body_bytes(&server, id),
            _ => wrong("(String, a request)"),
        },
        "close" => close(&server),
        _ => match (args.next(), args.next(), args.next()) {
            (Some(Arg::Numbered(id)), Some(Arg::Int(status)), Some(Arg::Text(body))) => {
                let headers = headers_of(args.next(), &format!("web::{name}"))?;
                reply(name, &server, id, status, body, headers)
            }
            _ => wrong("(String, a request, Int status, String [, headers])"),
        },
    }
}

fn shared(name: &str) -> Result<Arc<Shared>, Failure> {
    table().get(name).map(|s| s.shared.clone()).ok_or_else(|| unknown(name))
}

fn unknown(name: &str) -> Failure {
    Failure::Network(format!("no server is named '{name}'"))
}

fn listen(name: String, address: &str, port: i64) -> Result<Answer, Failure> {
    let number = u16::try_from(port)
        .map_err(|_| Hard(format!("web::listen: port {port} is out of range: it goes from 0 to 65535")))?;
    let mut table = table();
    if table.contains_key(&name) {
        return Err(Failure::Network(format!("a server is already named '{name}'")));
    }
    let cannot = |e: std::io::Error| Failure::Network(format!("cannot listen at {address}, port {port}: {e}"));
    let listener = TcpListener::bind((address, number)).map_err(cannot)?;
    let bound = listener.local_addr().map_err(cannot)?;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| at_exit(finish_all));
    let shared = Arc::new(Shared::default());
    let theirs = shared.clone();
    let listening = std::thread::spawn(move || accept(&listener, &theirs));
    table.insert(name, Server { shared, address: bound, listening });
    Ok(Answer::Int(bound.port().into()))
}

fn next(name: &str, ms: i64) -> Result<Answer, Failure> {
    let ms = u64::try_from(ms)
        .map_err(|_| Hard(format!("web::next: a wait of {ms} ms is out of range: it goes from 0")))?;
    let shared = shared(name)?;
    let mut state = shared.wait_until(Instant::now().checked_add(Duration::from_millis(ms)), |s| !s.waiting.is_empty());
    let Some(request) = state.waiting.pop_front() else { return Ok(Answer::Unit) };
    let body = text_or_soft(request.body.clone(), "IO", "web::next");
    state.taken.insert(request.id, request.body);
    drop(state);
    let head = request.head;
    let text = Answer::Text;
    Ok(Answer::Dict(vec![
        ("id".into(), Answer::Int(request.id)),
        ("method".into(), text(head.method)),
        ("path".into(), text(head.path)),
        ("query".into(), Answer::Dict(head.query.into_iter().map(|(k, v)| (k, text(v))).collect())),
        ("headers".into(), header_dictionary(head.headers)),
        ("body".into(), body),
        ("target".into(), text(head.target)),
        ("client".into(), text(request.client)),
    ]))
}

fn not_waiting(id: i64) -> Failure {
    Failure::Network(format!("request {id} is not waiting for an answer"))
}

fn body_bytes(name: &str, id: i64) -> Result<Answer, Failure> {
    let shared = shared(name)?;
    let state = shared.lock();
    state.taken.get(&id).map(|b| Answer::Text(text_of(b))).ok_or_else(|| not_waiting(id))
}

fn reply(
    function: &str,
    name: &str,
    id: i64,
    status: i64,
    body: String,
    headers: Vec<(String, String)>,
) -> Result<Answer, Failure> {
    let mistake = |m: String| Failure::Mistake(Hard(format!("web::{function}: {m}")));
    let status = match u16::try_from(status) {
        Ok(s @ 200..=599) => s,
        _ => return Err(mistake(format!("status {status} is out of range: it goes from 200 to 599"))),
    };
    let body = match function {
        "reply_bytes" => bytes_of(&body).map_err(|c| Hard(not_a_byte("web::reply_bytes", c)))?,
        _ => body.into_bytes(),
    };
    if matches!(status, 204 | 304) && !body.is_empty() {
        return Err(mistake(format!("a body is out of range for a {status}, which has none")));
    }
    for (header, value) in &headers {
        if header.is_empty() || !header.bytes().all(is_token) {
            return Err(mistake(format!("'{header}' has a Char out of range for the name of a header")));
        }
        if value.chars().any(|c| c.is_control() && c != '\t') {
            return Err(mistake(format!("the value of '{header}' has a Char out of range for a header")));
        }
        if ["content-length", "transfer-encoding", "connection"].iter().any(|h| header.eq_ignore_ascii_case(h)) {
            return Err(mistake(format!("the header '{header}' is written by the server")));
        }
    }
    let kind = match function {
        "reply_json" => "application/json",
        "reply_bytes" => "application/octet-stream",
        _ => "text/plain; charset=utf-8",
    };
    let shared = shared(name)?;
    let mut state = shared.lock();
    state.taken.remove(&id).ok_or_else(|| not_waiting(id))?;
    // What has no body has no type of it, unless the program gives one.
    let headers = if matches!(status, 204 | 304) { headers } else { with_content_type(headers, kind) };
    state.answers.insert(id, Reply { status, headers, body });
    drop(state);
    shared.changed.notify_all();
    Ok(Answer::Unit)
}

fn close(name: &str) -> Result<Answer, Failure> {
    let server = table().remove(name).ok_or_else(|| unknown(name))?;
    start_closing(&server.shared);
    // The listener is waiting for a connection: this is the last one.
    let mut here = server.address;
    if here.ip().is_unspecified() {
        here.set_ip(if here.is_ipv4() { [127, 0, 0, 1].into() } else { std::net::Ipv6Addr::LOCALHOST.into() });
    }
    if TcpStream::connect_timeout(&here, CLOSING_TIME).is_ok() {
        let _ = server.listening.join();
    }
    finish(&server.shared, Instant::now() + CLOSING_TIME);
    Ok(Answer::Unit)
}

/// No more requests: the connections that have none are cut, and the others
/// get what the program answered, or a 503.
fn start_closing(shared: &Shared) {
    let mut state = shared.lock();
    state.closing = true;
    state.waiting.clear();
    for (connection, busy) in state.connections.values() {
        if !busy {
            let _ = connection.shutdown(Shutdown::Both);
        }
    }
    drop(state);
    shared.changed.notify_all();
}

/// What was answered goes out, until `deadline`.
fn finish(shared: &Shared, deadline: Instant) {
    drop(shared.wait_until(Some(deadline), |s| s.connections.values().all(|(_, busy)| !busy)));
}

/// The end of the program. It may be another thread that ends it, with the
/// table in use: then there is nobody left to answer anyway.
extern "C" fn finish_all() {
    let Ok(table) = SERVERS.try_lock() else { return };
    let deadline = Instant::now() + CLOSING_TIME;
    table.values().for_each(|s| start_closing(&s.shared));
    table.values().for_each(|s| finish(&s.shared, deadline));
}

// ── The connections ──────────────────────────────────────────────────────────

fn accept(listener: &TcpListener, shared: &Arc<Shared>) {
    let mut number = 0u64;
    loop {
        let accepted = listener.accept();
        let mut state = shared.lock();
        if state.closing {
            return;
        }
        let Ok((mut stream, client)) = accepted else {
            // Out of descriptors, or a client that left while it came in.
            drop(state);
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let _ = stream.set_nodelay(true);
        let _ = stream.set_write_timeout(Some(BODY_TIME));
        let full = state.connections.len() >= CONNECTIONS;
        let copy = if full { None } else { stream.try_clone().ok() };
        let Some(copy) = copy else {
            drop(state);
            let _ = stream.write_all(&refusal(503));
            continue;
        };
        number += 1;
        state.connections.insert(number, (copy, false));
        drop(state);
        let (shared, id) = (shared.clone(), number);
        let theirs = shared.clone();
        let started = std::thread::Builder::new().stack_size(256 * 1024).spawn(move || {
            crate::memory::answers_for_itself();
            let mut connection = Connection { stream, read: Vec::new(), id, client: client.ip().to_string() };
            serve(&mut connection, &theirs);
            let _ = connection.stream.shutdown(Shutdown::Both);
            theirs.lock().connections.remove(&id);
            theirs.changed.notify_all();
        });
        if started.is_err() {
            shared.lock().connections.remove(&id);
        }
    }
}

struct Connection {
    stream: TcpStream,
    /// What came and has not been used.
    read: Vec<u8>,
    id: u64,
    client: String,
}

/// What the server answers by itself, by its status.
struct Refusal(u16);

/// Why a request did not come whole.
enum Broken {
    /// The client left, or never asked: there is nobody to answer.
    Gone,
    Refused(u16),
}

impl From<Refusal> for Broken {
    fn from(r: Refusal) -> Self {
        Broken::Refused(r.0)
    }
}

/// The requests of one connection, one after another.
fn serve(connection: &mut Connection, shared: &Shared) {
    loop {
        let (head, body) = match connection.request(shared) {
            Ok(r) => r,
            Err(Broken::Gone) => return,
            Err(Broken::Refused(status)) => {
                if connection.stream.write_all(&refusal(status)).is_ok() {
                    connection.linger();
                }
                return;
            }
        };
        let id = NEXT_ID.fetch_add(1, Relaxed);
        let (bodiless, mut last) = (head.method == "HEAD", !head.keep_alive);
        let mut state = shared.lock();
        if !state.closing {
            state.waiting.push_back(Request { id, head, client: connection.client.clone(), body });
            shared.changed.notify_all();
        }
        let answer = loop {
            if let Some(answer) = state.answers.remove(&id) {
                break Some(answer);
            }
            if state.closing {
                break None;
            }
            state = shared.wait(state);
        };
        last |= state.closing;
        drop(state);
        let bytes = answer.map_or_else(|| refusal(503), |a| response(a, bodiless, last));
        if connection.stream.write_all(&bytes).is_err() || last {
            return;
        }
        connection.busy(shared, false);
        if shared.lock().closing {
            return;
        }
    }
}

impl Connection {
    fn busy(&self, shared: &Shared, busy: bool) {
        if let Some(entry) = shared.lock().connections.get_mut(&self.id) {
            entry.1 = busy;
        }
        shared.changed.notify_all();
    }

    /// More bytes, before `deadline`. `Ok(false)` is the end of what comes.
    fn more(&mut self, deadline: Instant) -> Result<bool, Broken> {
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Broken::Refused(408));
            }
            let _ = self.stream.set_read_timeout(Some(left));
            return match self.stream.read(&mut chunk) {
                Ok(n) => {
                    self.read.extend_from_slice(&chunk[..n]);
                    Ok(n > 0)
                }
                Err(e) => match e.kind() {
                    std::io::ErrorKind::Interrupted => continue,
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => Err(Broken::Refused(408)),
                    _ => Err(Broken::Gone),
                },
            };
        }
    }

    /// The next request, whole.
    fn request(&mut self, shared: &Shared) -> Result<(Head, Vec<u8>), Broken> {
        // Nothing yet: a client may keep a connection it does not use, and
        // leaving it is no error of anybody's.
        while self.read.is_empty() {
            match self.more(Instant::now() + IDLE_TIME) {
                Ok(true) => {}
                Ok(false) | Err(_) => return Err(Broken::Gone),
            }
        }
        self.busy(shared, true);
        let deadline = Instant::now() + HEAD_TIME;
        let end = loop {
            // An empty line before a request is let through (RFC 9112 § 2.2).
            while self.read.starts_with(b"\r\n") {
                self.read.drain(..2);
            }
            if let Some(end) = find(&self.read, b"\r\n\r\n") {
                break end;
            }
            if self.read.len() > HEAD_LIMIT {
                return Err(Broken::Refused(431));
            }
            if !self.more(deadline)? {
                return Err(Broken::Gone);
            }
        };
        if end > HEAD_LIMIT {
            return Err(Broken::Refused(431));
        }
        let head = Head::parse(&self.read[..end])?;
        self.read.drain(..end + 4);
        if head.expects_continue && head.length != Length::Known(0) && self.read.is_empty() {
            self.stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n").map_err(|_| Broken::Gone)?;
        }
        let body = match head.length {
            Length::Known(n) => {
                let _promise = Promise::of(n)?;
                let mut body = Vec::with_capacity(n);
                self.take(n, &mut body)?;
                body
            }
            Length::Chunked => self.chunks()?,
        };
        Ok((head, body))
    }

    /// `n` more bytes of the body.
    fn take(&mut self, n: usize, body: &mut Vec<u8>) -> Result<(), Broken> {
        let mut left = n;
        loop {
            let now = left.min(self.read.len());
            body.extend(self.read.drain(..now));
            left -= now;
            if left == 0 {
                return Ok(());
            }
            if !self.more(Instant::now() + BODY_TIME)? {
                return Err(Broken::Gone);
            }
        }
    }

    /// One line of a chunked body, without its end.
    fn line(&mut self) -> Result<Vec<u8>, Broken> {
        loop {
            if let Some(end) = find(&self.read, b"\r\n") {
                let line = self.read[..end].to_vec();
                self.read.drain(..end + 2);
                return Ok(line);
            }
            if self.read.len() > 4096 {
                return Err(Broken::Refused(400));
            }
            if !self.more(Instant::now() + BODY_TIME)? {
                return Err(Broken::Gone);
            }
        }
    }

    /// A body in chunks (RFC 9112 § 7.1).
    fn chunks(&mut self) -> Result<Vec<u8>, Broken> {
        let mut body = Vec::new();
        let mut _promise = Promise::of(0)?;
        loop {
            let line = self.line()?;
            let digits = line.split(|&b| b == b';').next().unwrap_or(&[]).trim_ascii_end();
            if digits.is_empty() || digits.len() > 8 || !digits.iter().all(u8::is_ascii_hexdigit) {
                return Err(Broken::Refused(400));
            }
            let size = digits.iter().fold(0usize, |n, &d| n * 16 + (d as char).to_digit(16).unwrap_or(0) as usize);
            if size == 0 {
                break;
            }
            if body.len() + size > BODY_LIMIT {
                return Err(Broken::Refused(413));
            }
            if body.len() + size > body.capacity() {
                let room = (body.capacity() * 2).clamp(64 * 1024, BODY_LIMIT).max(body.len() + size);
                _promise = Promise::of(room)?;
                body.reserve_exact(room - body.len());
            }
            self.take(size, &mut body)?;
            if !self.line()?.is_empty() {
                return Err(Broken::Refused(400));
            }
        }
        // The trailer: headers after the body, which nobody asked for.
        let mut read = 0;
        loop {
            let line = self.line()?;
            if line.is_empty() {
                return Ok(body);
            }
            read += line.len();
            if read > HEAD_LIMIT {
                return Err(Broken::Refused(431));
            }
        }
    }

    /// A refused client may still be sending. Closing on it would throw the
    /// answer away with what it sent, so that is read and dropped, for a while.
    fn linger(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Write);
        let deadline = Instant::now() + CLOSING_TIME;
        while matches!(self.more(deadline), Ok(true)) {
            self.read.clear();
        }
    }
}

/// Room for a body on its way, given back when it has come or will not.
///
/// The server answers for the memory: the program is not to be stopped by what
/// somebody sends it (D-22). What the others were promised is not in use yet and
/// no reading of the system shows it, so it is counted here; and a body is
/// asked for three times, because the program will hold it as it came and as
/// text when it takes the request.
struct Promise(usize);

static PROMISED: Mutex<usize> = Mutex::new(0);

impl Promise {
    fn of(bytes: usize) -> Result<Promise, Broken> {
        let mut promised = PROMISED.lock().unwrap_or_else(|e| e.into_inner());
        if bytes > 64 * 1024 {
            crate::memory::admit_any(*promised + 3 * bytes).map_err(|_| Broken::Refused(503))?;
        }
        *promised += bytes;
        Ok(Promise(bytes))
    }
}

impl Drop for Promise {
    fn drop(&mut self) {
        *PROMISED.lock().unwrap_or_else(|e| e.into_inner()) -= self.0;
    }
}

// ── The protocol ─────────────────────────────────────────────────────────────

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Length {
    Known(usize),
    Chunked,
}

/// Everything before the body.
#[derive(Debug)]
struct Head {
    method: String,
    target: String,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    length: Length,
    keep_alive: bool,
    expects_continue: bool,
}

impl Head {
    /// `raw` is what came before the empty line.
    fn parse(raw: &[u8]) -> Result<Head, Refusal> {
        const BAD: Refusal = Refusal(400);
        let mut lines = Vec::new();
        let mut rest = raw;
        while let Some(end) = find(rest, b"\r\n") {
            lines.push(&rest[..end]);
            rest = &rest[end + 2..];
        }
        lines.push(rest);
        // A bare `\r`, `\n` or `\0` in a line is somebody else's idea of a line.
        if lines.iter().any(|l| l.iter().any(|&b| (b < 0x20 && b != b'\t') || b == 0x7F)) {
            return Err(BAD);
        }
        let mut words = lines[0].split(|&b| b == b' ');
        let (Some(method), Some(target), Some(version), None) = (words.next(), words.next(), words.next(), words.next())
        else {
            return Err(BAD);
        };
        if method.is_empty() || !method.iter().copied().all(is_token) || !target.is_ascii() {
            return Err(BAD);
        }
        let old = match version {
            b"HTTP/1.1" => false,
            b"HTTP/1.0" => true,
            v if v.starts_with(b"HTTP/") => return Err(Refusal(505)),
            _ => return Err(BAD),
        };

        let mut headers = Vec::with_capacity(lines.len());
        for line in &lines[1..] {
            let colon = line.iter().position(|&b| b == b':').ok_or(BAD)?;
            let (name, value) = (&line[..colon], line[colon + 1..].trim_ascii());
            if name.is_empty() || !name.iter().copied().all(is_token) {
                return Err(BAD);
            }
            let value = std::str::from_utf8(value).map_or_else(|_| text_of(value), str::to_string);
            headers.push((text_of(name), value));
        }
        let all = |name: &str| -> Vec<&str> {
            headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).collect()
        };
        let hosts = all("host").len();
        if hosts > 1 || (hosts == 0 && !old) {
            return Err(BAD);
        }
        let length = match (all("content-length").as_slice(), all("transfer-encoding").as_slice()) {
            ([], []) => Length::Known(0),
            ([n], []) => {
                if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(BAD);
                }
                match n.parse::<usize>() {
                    Ok(n) if n <= BODY_LIMIT => Length::Known(n),
                    _ => return Err(Refusal(413)),
                }
            }
            ([], [coding]) if !old => {
                if !coding.eq_ignore_ascii_case("chunked") {
                    return Err(Refusal(501));
                }
                Length::Chunked
            }
            _ => return Err(BAD),
        };
        let asks = |name: &str, word: &str| {
            all(name).iter().any(|v| v.split(',').any(|w| w.trim().eq_ignore_ascii_case(word)))
        };
        let keep_alive = !old && !asks("connection", "close");
        let expects_continue = !old && asks("expect", "100-continue");

        let target = text_of(target);
        // A proxy may ask with the whole address: what is asked for is its path.
        let local = match target.strip_prefix("http://").or_else(|| target.strip_prefix("https://")) {
            Some(address) => address.find(['/', '?']).map_or("/", |at| &address[at..]),
            None => target.as_str(),
        };
        let (path, query) = local.split_once('?').unwrap_or((local, ""));
        let path = if path.is_empty() { "/" } else { path };
        if !(path.starts_with('/') || (path == "*" && method == b"OPTIONS")) || local.contains('#') {
            return Err(BAD);
        }
        let path = decode(path, false).ok_or(BAD)?;
        let mut pairs: Vec<(String, String)> = Vec::new();
        for part in query.split('&').filter(|p| !p.is_empty()) {
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            let (name, value) = (decode(name, true).ok_or(BAD)?, decode(value, true).ok_or(BAD)?);
            match pairs.iter_mut().find(|(n, _)| *n == name) {
                Some(pair) => pair.1 = value,
                None => pairs.push((name, value)),
            }
        }
        Ok(Head { method: text_of(method), path, query: pairs, target, headers, length, keep_alive, expects_continue })
    }
}

/// A character of a method or of a header's name (RFC 9110 § 5.6.2).
fn is_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

fn find(text: &[u8], what: &[u8]) -> Option<usize> {
    text.windows(what.len()).position(|w| w == what)
}

/// `%C3%B1` is `ñ`; in a query, `+` is a space.
fn decode(text: &str, plus: bool) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut it = text.bytes();
    while let Some(b) = it.next() {
        bytes.push(match b {
            b'%' => {
                let mut digit = || it.next().and_then(|d| (d as char).to_digit(16));
                (digit()? * 16 + digit()?) as u8
            }
            b'+' if plus => b' ',
            b => b,
        });
    }
    String::from_utf8(bytes).ok()
}

fn response(reply: Reply, bodiless: bool, last: bool) -> Vec<u8> {
    let Reply { status, headers, body } = reply;
    let mut head = format!("HTTP/1.1 {status} {}\r\nDate: {}\r\n", reason(status), date(SystemTime::now()));
    let empty = matches!(status, 204 | 304);
    for (name, value) in headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if !empty {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    if last {
        head.push_str("Connection: close\r\n");
    }
    head.push_str("\r\n");
    let mut bytes = head.into_bytes();
    if !bodiless && !empty {
        bytes.extend_from_slice(&body);
    }
    bytes
}

/// What the server answers by itself: the status, and its reason as the body.
fn refusal(status: u16) -> Vec<u8> {
    let headers = vec![("Content-Type".to_string(), "text/plain; charset=utf-8".to_string())];
    response(Reply { status, headers, body: format!("{status} {}\n", reason(status)).into_bytes() }, false, true)
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "",
    }
}

/// `Sun, 06 Nov 1994 08:49:37 GMT`, the one form HTTP writes a date in.
fn date(now: SystemTime) -> String {
    let seconds = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Years that begin in March: the leap day is the last one.
    let from = days + 719_468;
    let era = from / 146_097;
    let of_era = from % 146_097;
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let year = year + era * 400 + u64::from(month >= 10);
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = ["Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec", "Jan", "Feb"];
    format!(
        "{}, {day:02} {} {year:04} {:02}:{:02}:{:02} GMT",
        DAYS[(days % 7) as usize],
        MONTHS[month as usize],
        rest / 3_600,
        rest / 60 % 60,
        rest % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(text: &str) -> Result<Head, u16> {
        Head::parse(text.as_bytes()).map_err(|r| r.0)
    }

    #[test]
    fn a_request_is_read() {
        let h = head("GET /caf%C3%A9/a%2Fb?q=a+b&x=1&q=%C3%B1&solo HTTP/1.1\r\nHost: a\r\nX-A:  1 \r\nx-a:2").unwrap();
        assert_eq!((h.method.as_str(), h.path.as_str()), ("GET", "/café/a/b"));
        assert_eq!(h.target, "/caf%C3%A9/a%2Fb?q=a+b&x=1&q=%C3%B1&solo");
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(h.query, [pair("q", "ñ"), pair("x", "1"), pair("solo", "")]);
        assert_eq!(h.headers[1..], [pair("X-A", "1"), pair("x-a", "2")]);
        assert!(h.keep_alive && h.length == Length::Known(0));
        assert_eq!(head("GET http://a.b?x=1 HTTP/1.1\r\nHost: a").unwrap().path, "/");
        assert!(!head("GET / HTTP/1.0").unwrap().keep_alive);
        assert_eq!(head("OPTIONS * HTTP/1.1\r\nHost: a").unwrap().path, "*");
    }

    #[test]
    fn what_could_be_read_two_ways_is_refused() {
        for (text, status) in [
            ("GET / HTTP/1.1", 400),
            ("GET / HTTP/1.1\r\nHost: a\r\nHost: b", 400),
            ("GET  / HTTP/1.1\r\nHost: a", 400),
            ("GET /", 400),
            ("GET / HTTP/2.0\r\nHost: a", 505),
            ("GET relative HTTP/1.1\r\nHost: a", 400),
            ("GET /# HTTP/1.1\r\nHost: a", 400),
            ("GET /%zz HTTP/1.1\r\nHost: a", 400),
            ("GET /%+1 HTTP/1.1\r\nHost: a", 400),
            ("GET /%ff HTTP/1.1\r\nHost: a", 400),
            ("GET / HTTP/1.1\r\nHost: a\r\n folded", 400),
            ("GET / HTTP/1.1\r\nHost: a\r\nX : 1", 400),
            ("GET / HTTP/1.1\r\nHost: a\r\nX: 1\nY: 2", 400),
            ("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nContent-Length: 1", 400),
            ("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: +1", 400),
            ("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nTransfer-Encoding: chunked", 400),
            ("POST / HTTP/1.0\r\nTransfer-Encoding: chunked", 400),
            ("POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: gzip, chunked", 501),
            ("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 16777217", 413),
            ("POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 99999999999999999999999", 413),
        ] {
            assert_eq!(head(text).err(), Some(status), "{text:?}");
        }
    }

    #[test]
    fn a_date_is_the_one_http_writes() {
        let at = |s| date(UNIX_EPOCH + Duration::from_secs(s));
        assert_eq!(at(784_111_777), "Sun, 06 Nov 1994 08:49:37 GMT");
        assert_eq!(at(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(at(1_709_164_800), "Thu, 29 Feb 2024 00:00:00 GMT");
        assert_eq!(at(1_735_689_599), "Tue, 31 Dec 2024 23:59:59 GMT");
    }
}
