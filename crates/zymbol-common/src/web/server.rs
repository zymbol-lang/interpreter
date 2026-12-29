//! The server of `std/web`: HTTP/1.1 written here, over sockets that `mio`
//! watches. Where the protocol lets a
//! reader guess, this one refuses: two lengths, a length and `chunked`, a line
//! that ends in a bare `\n`, a folded header. A proxy in front that guessed
//! otherwise would see other requests in the same bytes.

use crate::native::{at_exit, bytes_of, text_of, Answer, Arg, Hard, Outcome};
use crate::net::{header_dictionary, headers_of, not_a_byte, text_or_soft, with_content_type};
use mio::net::{TcpListener, TcpStream};
use mio::{Events, Interest, Poll, Token, Waker};
use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HEAD_LIMIT: usize = 16 * 1024;
const BODY_LIMIT: usize = 16 * 1024 * 1024;
/// Open at once in one server, where the system gives descriptors for them
/// ([`make_room`]); the next one gets a 503.
const CONNECTIONS: usize = 100_000;
/// Descriptors left for the rest of the program.
#[cfg(unix)]
const SPARE: usize = 256;
/// The whole of the headers, from their first byte.
const HEAD_TIME: Duration = Duration::from_secs(10);
/// A silence in a body, or in who reads an answer.
const BODY_TIME: Duration = Duration::from_secs(30);
/// An open connection that asks for nothing.
const IDLE_TIME: Duration = Duration::from_secs(15);
/// What an answer already given has to go out when the server closes.
const CLOSING_TIME: Duration = Duration::from_secs(1);

/// One server: what the program and its workers share.
struct Shared {
    state: Mutex<State>,
    /// A request came and the program waited for one, or the server is closing.
    changed: Condvar,
    /// The program's own side, which no worker touches.
    program: Mutex<Program>,
    workers: Vec<Mailbox>,
    /// The connections that fit.
    limit: usize,
    /// Set with `state` locked.
    closing: AtomicBool,
}

#[derive(Default)]
struct State {
    /// Requests nobody has taken.
    waiting: VecDeque<Request>,
    /// The program is asleep until one comes.
    expected: bool,
    open: usize,
    listening: bool,
}

#[derive(Default)]
struct Program {
    /// Taken from `waiting` all at once, and given one by one.
    ready: VecDeque<Request>,
    /// Requests the program has and has not answered: the body, the worker and
    /// its connection.
    taken: HashMap<i64, (Vec<u8>, usize, usize)>,
}

/// What a worker is told. It is woken only if it sleeps: a busy one looks here
/// before it does, and waking costs the program more than its whole answer.
struct Mailbox {
    mail: Mutex<Vec<Mail>>,
    asleep: AtomicBool,
    waker: Waker,
}

enum Mail {
    Connection(TcpStream, String),
    Answer(usize, Reply),
}

struct Request {
    id: i64,
    head: Head,
    client: String,
    body: Vec<u8>,
    worker: usize,
    connection: usize,
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    /// Wait until `ready`, or until `deadline`; `None` is no deadline.
    fn wait_until(&self, deadline: Option<Instant>, ready: impl Fn(&State) -> bool) -> MutexGuard<'_, State> {
        let mut state = lock(&self.state);
        while !ready(&state) {
            state.expected = true;
            let Some(at) = deadline else {
                state = self.changed.wait(state).unwrap_or_else(|e| e.into_inner());
                continue;
            };
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            state = self.changed.wait_timeout(state, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        state.expected = false;
        state
    }
    fn tell(&self, worker: usize, mail: Option<Mail>) {
        let mailbox = &self.workers[worker];
        lock(&mailbox.mail).extend(mail);
        if mailbox.asleep.swap(false, Ordering::SeqCst) {
            let _ = mailbox.waker.wake();
        }
    }
}

static SERVERS: LazyLock<Mutex<HashMap<String, Arc<Shared>>>> = LazyLock::new(Mutex::default);
/// One count for every server, so that a request is never another's.
static NEXT_ID: AtomicI64 = AtomicI64::new(1);

fn table() -> MutexGuard<'static, HashMap<String, Arc<Shared>>> {
    lock(&SERVERS)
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
    table().get(name).cloned().ok_or_else(|| unknown(name))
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
    let limit = make_room(table.len() + 1);
    let listener = std::net::TcpListener::bind((address, number)).map_err(cannot)?;
    longer_queue(&listener);
    listener.set_nonblocking(true).map_err(cannot)?;
    let port = listener.local_addr().map_err(cannot)?.port();
    let mut listener = TcpListener::from_std(listener);

    let (mut polls, mut workers) = (Vec::new(), Vec::new());
    for _ in 0..workers_here() {
        let poll = Poll::new().map_err(cannot)?;
        let waker = Waker::new(poll.registry(), WAKER).map_err(cannot)?;
        workers.push(Mailbox { mail: Mutex::default(), asleep: AtomicBool::new(false), waker });
        polls.push(poll);
    }
    polls[0].registry().register(&mut listener, LISTENER, Interest::READABLE).map_err(cannot)?;
    let shared = Arc::new(Shared {
        state: Mutex::new(State { listening: true, ..State::default() }),
        changed: Condvar::new(),
        program: Mutex::default(),
        workers,
        limit,
        closing: AtomicBool::new(false),
    });
    static ONCE: Once = Once::new();
    ONCE.call_once(|| at_exit(finish_all));
    let mut listener = Some(listener);
    for (index, poll) in polls.into_iter().enumerate() {
        let mut worker = Worker::new(index, poll, shared.clone(), listener.take());
        if let Err(e) = std::thread::Builder::new().name("std/web".into()).spawn(move || worker.run()) {
            start_closing(&shared);
            return Err(cannot(e));
        }
    }
    table.insert(name, shared);
    Ok(Answer::Int(port.into()))
}

/// One processor is the program's. A worker spends some six times what the
/// program does on each request, nearly all of it in the system, and past eight
/// they bring it little more.
fn workers_here() -> usize {
    std::thread::available_parallelism().map_or(1, |n| (n.get() - 1).clamp(1, 8))
}

/// Descriptors for `servers` full of connections, and the connections that fit
/// in each. A process may open 1024 on most Linux and 256 on macOS, and may ask
/// for more by itself, up to what the administrator lets it.
#[cfg(unix)]
pub fn make_room(servers: usize) -> usize {
    let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    // SAFETY: the calls take a valid `rlimit` and keep nothing of it.
    let given = unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) != 0 {
            return 1024 - SPARE;
        }
        // macOS says there is no limit and refuses more than its `OPEN_MAX`.
        let most = if cfg!(target_vendor = "apple") { 10_240 } else { libc::rlim_t::MAX };
        let wanted = ((servers * CONNECTIONS + SPARE) as libc::rlim_t).min(limit.rlim_max).min(most);
        if limit.rlim_cur < wanted {
            let more = libc::rlimit { rlim_cur: wanted, ..limit };
            if libc::setrlimit(libc::RLIMIT_NOFILE, &more) == 0 {
                limit = more;
            }
        }
        usize::try_from(limit.rlim_cur).unwrap_or(usize::MAX)
    };
    (given.saturating_sub(SPARE) / servers).clamp(1, CONNECTIONS)
}

/// Who comes while the listener lets another in waits in a queue, which the
/// standard library makes of 128: a client past it is dropped, and asks again a
/// second later. Listening again only changes the length.
#[cfg(unix)]
fn longer_queue(listener: &std::net::TcpListener) {
    use std::os::fd::AsRawFd;
    // SAFETY: the descriptor is open, and still the listener's.
    unsafe {
        libc::listen(listener.as_raw_fd(), 4096);
    }
}

#[cfg(not(unix))]
fn longer_queue(_listener: &std::net::TcpListener) {}

/// A socket of Windows is not counted against a limit of the process.
#[cfg(not(unix))]
pub fn make_room(_servers: usize) -> usize {
    CONNECTIONS
}

fn next(name: &str, ms: i64) -> Result<Answer, Failure> {
    let ms = u64::try_from(ms)
        .map_err(|_| Hard(format!("web::next: a wait of {ms} ms is out of range: it goes from 0")))?;
    let shared = shared(name)?;
    let mut program = lock(&shared.program);
    if program.ready.is_empty() {
        let until = Instant::now().checked_add(Duration::from_millis(ms));
        std::mem::swap(&mut program.ready, &mut shared.wait_until(until, |s| !s.waiting.is_empty()).waiting);
    }
    let Some(request) = program.ready.pop_front() else { return Ok(Answer::Unit) };
    let body = text_or_soft(request.body.clone(), "IO", "web::next");
    program.taken.insert(request.id, (request.body, request.worker, request.connection));
    drop(program);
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
    let program = lock(&shared.program);
    program.taken.get(&id).map(|(b, ..)| Answer::Text(text_of(b))).ok_or_else(|| not_waiting(id))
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
    let (_, worker, connection) = lock(&shared.program).taken.remove(&id).ok_or_else(|| not_waiting(id))?;
    // What has no body has no type of it, unless the program gives one.
    let headers = if matches!(status, 204 | 304) { headers } else { with_content_type(headers, kind) };
    shared.tell(worker, Some(Mail::Answer(connection, Reply { status, headers, body })));
    Ok(Answer::Unit)
}

fn close(name: &str) -> Result<Answer, Failure> {
    let shared = table().remove(name).ok_or_else(|| unknown(name))?;
    start_closing(&shared);
    finish(&shared, Instant::now() + CLOSING_TIME);
    Ok(Answer::Unit)
}

/// No more requests: the connections that have none are cut, and the others
/// get what the program answered, or a 503.
fn start_closing(shared: &Shared) {
    let state = lock(&shared.state);
    shared.closing.store(true, Ordering::SeqCst);
    drop(state);
    (0..shared.workers.len()).for_each(|w| shared.tell(w, None));
}

/// The port is free and what was answered goes out, until `deadline`.
fn finish(shared: &Shared, deadline: Instant) {
    drop(shared.wait_until(Some(deadline), |s| s.open == 0 && !s.listening));
}

/// The end of the program. It may be another thread that ends it, with the
/// table in use: then there is nobody left to answer anyway.
extern "C" fn finish_all() {
    let Ok(table) = SERVERS.try_lock() else { return };
    let deadline = Instant::now() + CLOSING_TIME;
    table.values().for_each(|s| start_closing(s));
    table.values().for_each(|s| finish(s, deadline));
}

// ── The connections ──────────────────────────────────────────────────────────

const WAKER: Token = Token(0);
const LISTENER: Token = Token(1);
/// What a worker reads for one connection before it looks at the others.
const TURN: usize = 16;

/// A thread with its share of the connections. It sleeps until one of them has
/// something, the program answers, or somebody's time is over.
struct Worker {
    index: usize,
    poll: Poll,
    shared: Arc<Shared>,
    /// The first worker lets everybody in, and gives each to the next one.
    listener: Option<TcpListener>,
    connections: HashMap<usize, Connection, foldhash::fast::RandomState>,
    /// The number of the next connection; none is used twice.
    next: usize,
    io: Io,
    /// Connections with more to read than their turn.
    again: Vec<usize>,
    /// Connections that ended and `State::open` still counts.
    gone: usize,
    /// When to look at the deadlines: never later than the first of them.
    check: Option<Instant>,
}

/// What a worker lends to the connection it is with.
struct Io {
    buffer: Vec<u8>,
    now: Instant,
    closing: bool,
    /// Requests that came whole, not handed over yet.
    requests: Vec<Request>,
}

fn sooner(a: Option<Instant>, b: Option<Instant>) -> Option<Instant> {
    a.into_iter().chain(b).min()
}

impl Worker {
    fn new(index: usize, poll: Poll, shared: Arc<Shared>, listener: Option<TcpListener>) -> Worker {
        let io = Io { buffer: vec![0; 64 * 1024], now: Instant::now(), closing: false, requests: Vec::new() };
        Worker {
            index,
            poll,
            shared,
            listener,
            connections: HashMap::default(),
            next: LISTENER.0 + 1,
            io,
            again: Vec::new(),
            gone: 0,
            check: None,
        }
    }

    fn run(&mut self) {
        crate::memory::answers_for_itself();
        let mut events = Events::with_capacity(1024);
        loop {
            let mailbox = &self.shared.workers[self.index];
            let mut mail = lock(&mailbox.mail);
            let letters = std::mem::take(&mut *mail);
            // With the mail locked: what was sent before the closing is here.
            let closing = self.shared.closing.load(Ordering::SeqCst);
            let sleep = letters.is_empty() && self.again.is_empty() && closing == self.io.closing;
            mailbox.asleep.store(sleep, Ordering::SeqCst);
            drop(mail);

            for letter in letters {
                match letter {
                    Mail::Connection(stream, client) => self.welcome(stream, client),
                    Mail::Answer(id, reply) => {
                        if let Some(connection) = self.connections.get_mut(&id) {
                            connection.answer(Some(reply), &self.io);
                            self.advance(id);
                        }
                    }
                }
            }
            for id in std::mem::take(&mut self.again) {
                self.advance(id);
            }
            if closing && !self.io.closing {
                self.io.closing = true;
                self.close_all();
            }
            self.hand_over();
            if closing && self.connections.is_empty() {
                return;
            }

            let wait = if sleep && self.again.is_empty() {
                self.check.map(|at| at.saturating_duration_since(Instant::now()))
            } else {
                Some(Duration::ZERO)
            };
            let polled = self.poll.poll(&mut events, wait);
            self.shared.workers[self.index].asleep.store(false, Ordering::SeqCst);
            self.io.now = Instant::now();
            if polled.is_err() {
                continue; // A signal.
            }
            for event in &events {
                match event.token() {
                    WAKER => {}
                    LISTENER => self.let_in(),
                    Token(id) => {
                        if let Some(connection) = self.connections.get_mut(&id) {
                            connection.readable |= event.is_readable() || event.is_error();
                            connection.ended |= event.is_read_closed() || event.is_error();
                            self.advance(id);
                        }
                    }
                }
            }
            if self.check.is_some_and(|at| at <= self.io.now) {
                self.look_at_deadlines();
            }
            self.hand_over();
        }
    }

    /// Everybody at the door.
    fn let_in(&mut self) {
        while let Some(listener) = &self.listener {
            let (stream, client) = match listener.accept() {
                Ok(accepted) => accepted,
                Err(e) if e.kind() == ErrorKind::WouldBlock => return,
                Err(e) if matches!(e.kind(), ErrorKind::Interrupted | ErrorKind::ConnectionAborted) => continue,
                Err(_) => {
                    // Out of descriptors: the rest of the program has them.
                    self.check = sooner(self.check, Some(self.io.now + Duration::from_millis(50)));
                    return;
                }
            };
            let _ = stream.set_nodelay(true);
            let mut state = lock(&self.shared.state);
            if self.shared.closing.load(Ordering::SeqCst) {
                return;
            }
            if state.open >= self.shared.limit {
                drop(state);
                let _ = (&stream).write(&refusal(503));
                continue;
            }
            state.open += 1;
            self.next += 1;
            // With the state locked: a worker that sees the closing sees this.
            let worker = self.next % self.shared.workers.len();
            self.shared.tell(worker, Some(Mail::Connection(stream, client.ip().to_string())));
        }
    }

    fn welcome(&mut self, mut stream: TcpStream, client: String) {
        self.next += 1;
        let id = self.next;
        if self.poll.registry().register(&mut stream, Token(id), Interest::READABLE | Interest::WRITABLE).is_err() {
            self.gone += 1;
            return;
        }
        self.connections.insert(id, Connection::new(stream, client, &self.io));
        self.advance(id);
    }

    fn advance(&mut self, id: usize) {
        let Some(connection) = self.connections.get_mut(&id) else { return };
        let before = self.io.requests.len();
        match connection.advance(&mut self.io) {
            Step::Rest => self.check = sooner(self.check, connection.deadline),
            Step::More => self.again.push(id),
            Step::End => {
                self.connections.remove(&id);
                self.gone += 1;
            }
        }
        for request in &mut self.io.requests[before..] {
            (request.worker, request.connection) = (self.index, id);
        }
    }

    fn look_at_deadlines(&mut self) {
        let now = self.io.now;
        let late: Vec<usize> =
            self.connections.iter().filter(|(_, c)| c.deadline.is_some_and(|at| at <= now)).map(|(id, _)| *id).collect();
        self.check = None;
        for id in late {
            if self.connections.get_mut(&id).is_some_and(|c| c.too_late(&self.io)) {
                self.advance(id);
            } else {
                self.connections.remove(&id);
                self.gone += 1;
            }
        }
        // Not at every one of many that end one after another.
        let first = self.connections.values().filter_map(|c| c.deadline).min();
        self.check = sooner(self.check, first).map(|at| at.max(now + Duration::from_millis(20)));
        self.let_in();
    }

    fn close_all(&mut self) {
        if self.listener.take().is_some() {
            lock(&self.shared.state).listening = false;
            self.shared.changed.notify_all();
        }
        let all: Vec<usize> = self.connections.keys().copied().collect();
        for id in all {
            let Some(connection) = self.connections.get_mut(&id) else { continue };
            match connection.stage {
                Stage::Quiet => {
                    self.connections.remove(&id);
                    self.gone += 1;
                }
                Stage::Asked => {
                    connection.answer(None, &self.io);
                    self.advance(id);
                }
                _ => {}
            }
        }
    }

    /// The requests that came, to the program: all at once.
    fn hand_over(&mut self) {
        if self.io.requests.is_empty() && self.gone == 0 {
            return;
        }
        let mut state = lock(&self.shared.state);
        state.open -= std::mem::take(&mut self.gone);
        state.waiting.extend(self.io.requests.drain(..));
        let tell = state.expected && (self.io.closing || !state.waiting.is_empty());
        drop(state);
        if tell {
            self.shared.changed.notify_all();
        }
    }
}

struct Connection {
    stream: TcpStream,
    client: String,
    stage: Stage,
    /// What came and has not been used.
    read: Vec<u8>,
    /// How much of `read` has no end of the headers in it.
    seen: usize,
    promise: Promise,
    /// What goes out, and how much of it went.
    out: Vec<u8>,
    sent: usize,
    /// There may be something to read, and the client says there is no more.
    readable: bool,
    ended: bool,
    /// The answer is the last one, and the one to a `HEAD`.
    last: bool,
    bodiless: bool,
    deadline: Option<Instant>,
}

enum Stage {
    /// Nothing of a request yet.
    Quiet,
    Head,
    Body { head: Head, body: Vec<u8>, left: usize },
    Chunks { head: Head, body: Vec<u8>, part: Part },
    /// The program has it.
    Asked,
    Answering,
    Refused,
    /// Refused, and told so. It may still be sending: closing on it would throw
    /// the answer away with what it sent, so that is read and dropped, a while.
    Lingering,
}

/// Where a body in chunks is (RFC 9112 § 7.1).
enum Part {
    Size,
    Data(usize),
    End,
    /// Headers after the body, which nobody asked for: how much of them.
    Trailer(usize),
}

enum Step {
    /// Nothing to do until something happens.
    Rest,
    /// Its turn is over and it has more to read.
    More,
    End,
}

impl Connection {
    fn new(stream: TcpStream, client: String, io: &Io) -> Connection {
        Connection {
            stream,
            client,
            stage: Stage::Quiet,
            read: Vec::new(),
            seen: 0,
            promise: Promise(0),
            out: Vec::new(),
            sent: 0,
            readable: true,
            ended: false,
            last: false,
            bodiless: false,
            deadline: Some(io.now + IDLE_TIME),
        }
    }

    /// What the program answered, or a 503 when it will not.
    fn answer(&mut self, reply: Option<Reply>, io: &Io) {
        self.last |= io.closing || reply.is_none();
        self.out = reply.map_or_else(|| refusal(503), |r| response(r, self.bodiless, self.last));
        self.sent = 0;
        self.stage = Stage::Answering;
        self.deadline = Some(io.now + BODY_TIME);
    }

    fn refuse(&mut self, status: u16, io: &Io) {
        self.out.extend(refusal(status));
        self.promise = Promise(0);
        self.stage = Stage::Refused;
        self.deadline = Some(io.now + BODY_TIME);
    }

    /// Its time is over; `false` ends it. A client may keep a connection it does
    /// not use, and leaving it is no error of anybody's.
    fn too_late(&mut self, io: &Io) -> bool {
        let halfway = matches!(self.stage, Stage::Head | Stage::Body { .. } | Stage::Chunks { .. });
        if halfway {
            self.refuse(408, io);
        }
        halfway
    }

    /// Everything that can be done now.
    fn advance(&mut self, io: &mut Io) -> Step {
        let mut turn = 0;
        loop {
            while self.sent < self.out.len() {
                match self.stream.write(&self.out[self.sent..]) {
                    Ok(0) => return Step::End,
                    Ok(n) => {
                        self.sent += n;
                        if matches!(self.stage, Stage::Answering | Stage::Refused) {
                            self.deadline = Some(io.now + BODY_TIME);
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => return Step::End,
                }
            }
            let all_out = self.sent == self.out.len();
            match self.stage {
                Stage::Asked => return Step::Rest,
                Stage::Answering | Stage::Refused if !all_out => return Step::Rest,
                Stage::Answering => {
                    if self.last || io.closing {
                        return Step::End;
                    }
                    self.out = Vec::new();
                    self.sent = 0;
                    self.stage = Stage::Quiet;
                    self.deadline = Some(io.now + IDLE_TIME);
                    continue;
                }
                Stage::Refused => {
                    let _ = self.stream.shutdown(Shutdown::Write);
                    self.read = Vec::new();
                    self.stage = Stage::Lingering;
                    self.deadline = Some(io.now + CLOSING_TIME);
                }
                Stage::Lingering => {}
                _ => match self.request(io.now) {
                    // A `100 Continue` goes out now: the client waits for it.
                    Ok(None) if all_out && self.sent < self.out.len() => continue,
                    Ok(None) => {}
                    Ok(Some((head, body))) => {
                        self.promise = Promise(0);
                        self.stage = Stage::Asked;
                        self.deadline = None;
                        (self.bodiless, self.last) = (head.method == "HEAD", !head.keep_alive);
                        if io.closing {
                            self.answer(None, io);
                            continue;
                        }
                        let (id, client) = (NEXT_ID.fetch_add(1, Ordering::Relaxed), self.client.clone());
                        io.requests.push(Request { id, head, client, body, worker: 0, connection: 0 });
                        return Step::Rest;
                    }
                    Err(Refusal(status)) => {
                        self.refuse(status, io);
                        continue;
                    }
                },
            }

            if !self.readable {
                return Step::Rest;
            }
            if turn == TURN {
                return Step::More;
            }
            turn += 1;
            match self.stream.read(&mut io.buffer) {
                Ok(0) => return Step::End,
                Ok(n) => {
                    // Less than there was room for is all there is, and the
                    // system will tell of more; Windows, only if asked again.
                    if cfg!(unix) && n < io.buffer.len() && !self.ended {
                        self.readable = false;
                    }
                    match self.stage {
                        Stage::Lingering => continue,
                        Stage::Body { .. } | Stage::Chunks { .. } => self.deadline = Some(io.now + BODY_TIME),
                        _ => {}
                    }
                    self.read.extend_from_slice(&io.buffer[..n]);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    self.readable = false;
                    return Step::Rest;
                }
                Err(_) => return Step::End,
            }
        }
    }

    /// The next request, once it is whole in what has come.
    fn request(&mut self, now: Instant) -> Result<Option<(Head, Vec<u8>)>, Refusal> {
        loop {
            match std::mem::replace(&mut self.stage, Stage::Head) {
                Stage::Quiet => {
                    if self.read.is_empty() {
                        self.stage = Stage::Quiet;
                        return Ok(None);
                    }
                    self.seen = 0;
                    self.deadline = Some(now + HEAD_TIME);
                }
                Stage::Head => {
                    // An empty line before a request is let through (RFC 9112 § 2.2).
                    while self.read.starts_with(b"\r\n") {
                        self.read.drain(..2);
                        self.seen = 0;
                    }
                    let from = self.seen.saturating_sub(3);
                    let Some(end) = find(&self.read[from..], b"\r\n\r\n").map(|at| from + at) else {
                        if self.read.len() > HEAD_LIMIT {
                            return Err(Refusal(431));
                        }
                        self.seen = self.read.len();
                        self.promise = Promise::of(self.seen)?;
                        return Ok(None);
                    };
                    if end > HEAD_LIMIT {
                        return Err(Refusal(431));
                    }
                    let head = Head::parse(&self.read[..end])?;
                    self.read.drain(..end + 4);
                    let body = match head.length {
                        Length::Known(0) => return Ok(Some((head, Vec::new()))),
                        Length::Known(n) => {
                            self.promise = Promise::of(n)?;
                            Vec::with_capacity(n)
                        }
                        Length::Chunked => Vec::new(),
                    };
                    if head.expects_continue && self.read.is_empty() {
                        self.out = b"HTTP/1.1 100 Continue\r\n\r\n".to_vec();
                        self.sent = 0;
                    }
                    self.deadline = Some(now + BODY_TIME);
                    self.stage = match head.length {
                        Length::Known(left) => Stage::Body { head, body, left },
                        Length::Chunked => Stage::Chunks { head, body, part: Part::Size },
                    };
                }
                Stage::Body { head, mut body, left } => {
                    let left = left - self.take(left, &mut body);
                    if left == 0 {
                        return Ok(Some((head, body)));
                    }
                    self.stage = Stage::Body { head, body, left };
                    return Ok(None);
                }
                Stage::Chunks { head, mut body, part } => match self.chunk(&mut body, part)? {
                    (Some(part), more) => {
                        self.stage = Stage::Chunks { head, body, part };
                        if !more {
                            return Ok(None);
                        }
                    }
                    (None, _) => return Ok(Some((head, body))),
                },
                other => {
                    self.stage = other;
                    return Ok(None);
                }
            }
        }
    }

    /// Up to `n` bytes for the body; how many there were.
    fn take(&mut self, n: usize, body: &mut Vec<u8>) -> usize {
        let now = n.min(self.read.len());
        body.extend(self.read.drain(..now));
        now
    }

    /// One line of a body in chunks, without its end, if it has come.
    fn line(&mut self) -> Result<Option<Vec<u8>>, Refusal> {
        let Some(end) = find(&self.read, b"\r\n") else {
            return if self.read.len() > 4096 { Err(Refusal(400)) } else { Ok(None) };
        };
        let line = self.read[..end].to_vec();
        self.read.drain(..end + 2);
        Ok(Some(line))
    }

    /// One step of a body in chunks: the next part, or `None` at the end of it;
    /// and whether something was done.
    fn chunk(&mut self, body: &mut Vec<u8>, part: Part) -> Result<(Option<Part>, bool), Refusal> {
        if let Part::Data(left) = part {
            let taken = self.take(left, body);
            return Ok((Some(if taken == left { Part::End } else { Part::Data(left - taken) }), taken == left));
        }
        let Some(line) = self.line()? else { return Ok((Some(part), false)) };
        let next = match part {
            Part::Size => {
                let digits = line.split(|&b| b == b';').next().unwrap_or(&[]).trim_ascii_end();
                if digits.is_empty() || digits.len() > 8 || !digits.iter().all(u8::is_ascii_hexdigit) {
                    return Err(Refusal(400));
                }
                let size = digits.iter().fold(0usize, |n, &d| n * 16 + (d as char).to_digit(16).unwrap_or(0) as usize);
                if body.len() + size > BODY_LIMIT {
                    return Err(Refusal(413));
                }
                if body.len() + size > body.capacity() {
                    let room = (body.capacity() * 2).clamp(64 * 1024, BODY_LIMIT).max(body.len() + size);
                    self.promise = Promise::of(room)?;
                    body.reserve_exact(room - body.len());
                }
                if size == 0 { Part::Trailer(0) } else { Part::Data(size) }
            }
            Part::End if line.is_empty() => Part::Size,
            Part::Trailer(_) if line.is_empty() => return Ok((None, true)),
            Part::Trailer(read) if read + line.len() <= HEAD_LIMIT => Part::Trailer(read + line.len()),
            Part::Trailer(_) => return Err(Refusal(431)),
            _ => return Err(Refusal(400)),
        };
        Ok((Some(next), true))
    }
}

/// What the server answers by itself, by its status.
struct Refusal(u16);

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
    fn of(bytes: usize) -> Result<Promise, Refusal> {
        let mut promised = lock(&PROMISED);
        // A small one is let in without asking, while they are few.
        if bytes > 64 * 1024 || *promised > 16 * 1024 * 1024 {
            crate::memory::admit_any(*promised + 3 * bytes).map_err(|_| Refusal(503))?;
        }
        *promised += bytes;
        Ok(Promise(bytes))
    }
}

impl Drop for Promise {
    fn drop(&mut self) {
        if self.0 > 0 {
            *lock(&PROMISED) -= self.0;
        }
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
