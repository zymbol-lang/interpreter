//! `std/web` over real sockets (`zymbol-design/WEB_SERVICES.md`): what a client
//! gets from a service written in Zymbol, in each engine, and what the server
//! answers by itself without the program knowing (D-22). The client writes its
//! bytes by hand, because half of what is asked here no client would send.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const SERVICE: &str = r#"<# std/web => w
port = w::listen("api", "127.0.0.1", 0)
>> port ¶
going = #1
@ going {
    r = w::next("api", 30000)
    ? r == ##_ { @! }
    ? r.path == "/echo" { w::reply("api", r, 200, (r.method " " r.query " " r.body), [("X-One", "1")]) }
    _? r.path == "/bytes" { w::reply_bytes("api", r, 200, w::body_bytes("api", r)) }
    _? r.path == "/json" { w::reply_json("api", r, 201, "[1]") }
    _? r.path == "/empty" { w::reply("api", r, 204, "") }
    _? r.path == "/headers" { w::reply("api", r, 200, r.headers["x-a"]) }
    _? r.path == "/never" { >> "taken" ¶ }
    _? r.path == "/close" {
        w::reply("api", r, 200, "last")
        w::close("api")
        >> w::next("api", 0) ¶
        >> (w::listen("api", "127.0.0.1", port) == port) ¶
    }
    _? r.path == "/end" {
        w::reply("api", r, 200, 'x' $* 3000000)
        going = #0
    }
    _ { w::reply("api", r, 404, ("no " r.path)) }
}
"#;

struct Service {
    child: Child,
    out: BufReader<std::process::ChildStdout>,
    port: u16,
    _dir: tempfile::TempDir,
}

impl Service {
    fn start(engine: &str) -> Service {
        Service::with(engine, "ulimit -S -n 256")
    }
    /// With the descriptors that `limits` leaves it.
    fn with(engine: &str, limits: &str) -> Service {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("s.zy"), SERVICE).unwrap();
        // `start` gives it the fewest a system does (macOS): the server makes room
        // for its connections by itself.
        let mut command = if cfg!(unix) {
            let mut sh = Command::new("sh");
            sh.args(["-c", &format!("{limits} && exec \"$0\" \"$@\""), env!("CARGO_BIN_EXE_zymbol")]);
            sh
        } else {
            Command::new(env!("CARGO_BIN_EXE_zymbol"))
        };
        let mut child = command
            .current_dir(dir.path())
            .args(["run", engine, "--timeout", "60", "s.zy"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let port = line.trim().parse().unwrap_or_else(|_| panic!("{engine}: no port in {line:?}"));
        Service { child, out, port, _dir: dir }
    }
    fn connect(&self) -> TcpStream {
        let s = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        s
    }
    /// Send `bytes` and read all that comes until the server closes.
    fn ask(&self, bytes: impl AsRef<[u8]>) -> String {
        let mut s = self.connect();
        let _ = s.write_all(bytes.as_ref());
        everything(&mut s)
    }
    fn line(&mut self) -> String {
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        line.trim().to_string()
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn everything(s: &mut TcpStream) -> String {
    let mut all = Vec::new();
    let _ = s.read_to_end(&mut all);
    String::from_utf8_lossy(&all).into_owned()
}

fn request(method: &str, target: &str, more: &str) -> String {
    format!("{method} {target} HTTP/1.1\r\nHost: a\r\nConnection: close\r\n{more}")
}

fn status(answer: &str) -> &str {
    answer.get(9..12).unwrap_or("none")
}

fn body(answer: &str) -> &str {
    answer.split_once("\r\n\r\n").map_or("", |(_, b)| b)
}

fn each(test: fn(Service)) {
    std::thread::scope(|s| {
        for engine in ["--vm", "--tw"] {
            s.spawn(move || test(Service::start(engine)));
        }
    });
}

#[test]
fn a_request_comes_whole_and_its_answer_goes_out() {
    each(|s| {
        let a = s.ask(request("PUT", "/echo?a=1&b=dos+tres&a=%C3%B1", "Content-Length: 5\r\n\r\nañb!"));
        assert!(a.starts_with("HTTP/1.1 200 OK\r\nDate: "), "{a}");
        assert!(a.contains("\r\nX-One: 1\r\n") && a.contains("\r\nContent-Type: text/plain; charset=utf-8\r\n"), "{a}");
        assert_eq!(body(&a), "PUT #(a: ñ, b: dos tres) añb!");

        let a = s.ask(request("GET", "/caf%C3%A9", "\r\n"));
        assert_eq!((status(&a), body(&a)), ("404", "no /café"));

        let a = s.ask(request("GET", "/json", "\r\n"));
        assert!(status(&a) == "201" && a.contains("\r\nContent-Type: application/json\r\n") && body(&a) == "[1]", "{a}");

        let a = s.ask(request("GET", "/empty", "\r\n"));
        assert!(status(&a) == "204" && !a.contains("Content-") && body(&a).is_empty(), "{a}");

        let a = s.ask(request("HEAD", "/echo", "\r\n"));
        assert!(a.contains("\r\nContent-Length: 9\r\n") && body(&a).is_empty(), "{a}");

        let a = s.ask(request("GET", "/headers", "X-A: 1\r\nx-a:  2 \r\n\r\n"));
        assert_eq!(body(&a), "1, 2");
    });
}

#[test]
fn a_body_in_bytes_and_in_pieces() {
    each(|s| {
        let mut asked = request("POST", "/bytes", "Content-Length: 256\r\n\r\n").into_bytes();
        let all: Vec<u8> = (0..=255).collect();
        asked.extend(&all);
        let mut c = s.connect();
        c.write_all(&asked).unwrap();
        let mut got = Vec::new();
        c.read_to_end(&mut got).unwrap();
        assert!(got.ends_with(&all), "the bytes changed");

        // Not UTF-8: the program is told where its text would be.
        let mut asked = request("POST", "/echo", "Content-Length: 3\r\n\r\n").into_bytes();
        asked.extend(b"ab\xff");
        assert_eq!(body(&s.ask(asked)), "POST #() ##IO(web::next: the body is not UTF-8 after 2 valid bytes)");

        // In chunks, arriving a few bytes at a time.
        let asked = request("POST", "/echo", "Transfer-Encoding: chunked\r\n\r\n3;x=1\r\nabc\r\nA\r\n0123456789\r\n0\r\nT: 1\r\n\r\n");
        let mut c = s.connect();
        c.set_nodelay(true).unwrap();
        for piece in asked.as_bytes().chunks(7) {
            c.write_all(piece).unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(body(&everything(&mut c)), "POST #() abc0123456789");

        // A client that asks whether to send its body is told to.
        let mut c = s.connect();
        c.write_all(request("POST", "/echo", "Expect: 100-continue\r\nContent-Length: 2\r\n\r\n").as_bytes()).unwrap();
        let mut first = [0u8; 25];
        c.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"HTTP/1.1 100 Continue\r\n\r\n");
        c.write_all(b"ok").unwrap();
        assert_eq!(body(&everything(&mut c)), "POST #() ok");
    });
}

#[test]
fn a_connection_asks_more_than_once() {
    each(|s| {
        // Two at once, the second one the last.
        let two = format!("GET /echo?n=1 HTTP/1.1\r\nHost: a\r\n\r\n{}", request("GET", "/echo?n=2", "\r\n"));
        let a = s.ask(two);
        assert!(a.contains("GET #(n: 1) HTTP/1.1 200 OK") && a.ends_with("GET #(n: 2) "), "{a}");
        // HTTP/1.0 closes by itself.
        let a = s.ask("GET /echo HTTP/1.0\r\n\r\n");
        assert!(status(&a) == "200" && a.contains("\r\nConnection: close\r\n"), "{a}");
    });
}

#[test]
fn what_is_not_a_request_never_reaches_the_program() {
    each(|s| {
        let long = "x".repeat(17 * 1024);
        let bad = |more: &str| request("POST", "/echo", more);
        for (asked, expected) in [
            ("hello\r\n\r\n".to_string(), "400"),
            ("GET / HTTP/1.1\r\n\r\n".to_string(), "400"),
            ("GET / HTTP/3.0\r\nHost: a\r\n\r\n".to_string(), "505"),
            (request("GET", "/%ff", "\r\n"), "400"),
            (bad("Content-Length: 1\r\nContent-Length: 2\r\n\r\nab"), "400"),
            (bad("Content-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"), "400"),
            (bad("Transfer-Encoding: gzip\r\n\r\n"), "501"),
            (bad("Transfer-Encoding: chunked\r\n\r\nzz\r\n"), "400"),
            (bad("Transfer-Encoding: chunked\r\n\r\n2\r\nabc\r\n0\r\n\r\n"), "400"),
            (bad("Transfer-Encoding: chunked\r\n\r\n1000001\r\n"), "413"),
            (bad("Content-Length: 16777217\r\n\r\n"), "413"),
            (bad(&format!("X: {long}\r\n\r\n")), "431"),
        ] {
            let a = s.ask(&asked);
            assert_eq!(status(&a), expected, "{:?}: {a}", &asked[..asked.len().min(90)]);
            assert!(a.contains("\r\nConnection: close\r\n"), "{a}");
        }
        // And what came behind a refused one is not another request.
        let a = s.ask("GET /x HTTP/1.1\r\n\r\nGET /echo HTTP/1.1\r\nHost: a\r\n\r\n");
        assert_eq!(a.matches("HTTP/1.1 ").count(), 1, "{a}");
        // It goes on answering.
        assert_eq!(status(&s.ask(request("GET", "/echo", "\r\n"))), "200");
    });
}

/// Thousands of connections that ask for nothing, and each is answered when it does.
#[test]
fn two_thousand_connections_at_once() {
    // This client holds as many as the server.
    zymbol_common::web::make_room(1);
    each(|s| {
        let mut held: Vec<_> = (0..2000).map(|_| s.connect()).collect();
        for c in &mut held {
            c.write_all(request("GET", "/echo", "\r\n").as_bytes()).unwrap();
        }
        assert!(held.iter_mut().all(|c| status(&everything(c)) == "200"));
    });
}

/// With 512 descriptors and no way to more, 256 are for connections.
#[cfg(unix)]
#[test]
fn a_full_house_is_told_so() {
    for engine in ["--vm", "--tw"] {
        let s = Service::with(engine, "ulimit -n 512");
        let mut held: Vec<_> = (0..256).map(|_| s.connect()).collect();
        let a = s.ask(request("GET", "/echo", "\r\n"));
        assert_eq!(status(&a), "503", "{engine}: {a}");
        // The last that came in is answered as any other.
        let last = held.last_mut().unwrap();
        last.write_all(request("GET", "/echo", "\r\n").as_bytes()).unwrap();
        assert_eq!(status(&everything(last)), "200");
        drop(held);
        // They leave in their own time.
        let start = std::time::Instant::now();
        while status(&s.ask(request("GET", "/echo", "\r\n"))) != "200" {
            assert!(start.elapsed() < Duration::from_secs(10), "the connections were not given back");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

#[test]
fn a_client_that_leaves_is_no_error() {
    each(|s| {
        s.connect().write_all(request("GET", "/echo", "\r\n").as_bytes()).unwrap();
        assert_eq!(status(&s.ask(request("GET", "/echo", "\r\n"))), "200");
    });
}

/// A request that comes byte by byte, two in one go, and an answer that is waited
/// for with `Expect`.
#[test]
fn a_request_comes_in_any_pieces() {
    each(|s| {
        let mut c = s.connect();
        c.set_nodelay(true).unwrap();
        let stays = |r: String| r.replace("Connection: close\r\n", "");
        let pieces = "Transfer-Encoding: chunked\r\n\r\n2;x=1\r\nab\r\n1\r\nc\r\n0\r\nT: 1\r\n\r\n";
        for b in stays(request("POST", "/echo", pieces)).bytes() {
            c.write_all(&[b]).unwrap();
        }
        let two = stays(request("GET", "/echo", "\r\n"));
        c.write_all(format!("{two}{}", request("GET", "/json", "\r\n")).as_bytes()).unwrap();
        let a = everything(&mut c);
        assert_eq!(a.matches("HTTP/1.1 20").count(), 3, "{a}");
        assert!(a.contains("abc") && a.ends_with("[1]"), "{a}");

        let mut c = s.connect();
        c.write_all(request("POST", "/echo", "Expect: 100-continue\r\nContent-Length: 2\r\n\r\n").as_bytes())
            .unwrap();
        let mut first = [0u8; 25];
        c.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"HTTP/1.1 100 Continue\r\n\r\n");
        c.write_all(b"ab").unwrap();
        assert_eq!(status(&everything(&mut c)), "200");
    });
}

#[test]
fn closing_sends_what_was_answered_and_refuses_the_rest() {
    each(|mut s| {
        let mut never = s.connect();
        never.write_all(request("GET", "/never", "\r\n").as_bytes()).unwrap();
        assert_eq!(s.line(), "taken");
        assert_eq!(body(&s.ask(request("GET", "/close", "\r\n"))), "last");
        assert_eq!(status(&everything(&mut never)), "503");
        // The name and the port are free, and used again.
        assert_eq!(s.line(), "##Network(no server is named 'api')");
        assert_eq!(s.line(), "#1");
        assert_eq!(status(&s.ask(request("GET", "/echo", "\r\n"))), "200");
    });
}

#[test]
fn the_last_answer_goes_out_though_the_program_ended() {
    each(|mut s| {
        let a = s.ask(request("GET", "/end", "\r\n"));
        assert_eq!((status(&a), body(&a).len()), ("200", 3_000_000));
        assert!(s.child.wait().unwrap().success());
    });
}

#[test]
fn a_program_that_denies_the_network_does_not_listen() {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("s.zy"), SERVICE).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_zymbol"))
        .current_dir(d.path())
        .args(["run", "--deny", "net", "s.zy"])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.code() == Some(1) && out.stdout.is_empty() && said.contains("<# std/web"), "{said}");
}

/// D-12: what a client sends never stops the program. Twenty bodies of 15 MB that
/// nobody has taken, under a limit of 200 MiB: some come in, the rest get a 503,
/// and the program answers the ones it has and goes on to its last line.
#[cfg(target_os = "linux")]
#[test]
fn bodies_that_do_not_fit_are_refused_and_the_program_goes_on() {
    let src = "<# std/web => w\n>> w::listen(\"api\", \"127.0.0.1\", 0) ¶\n@~ 1500\n@ {\n    r = w::next(\"api\", 500)\n    \
               ? r == ##_ { @! }\n    w::reply(\"api\", r, 200, \"\")\n}\n>> \"end\" ¶\n";
    for engine in ["--vm", "--tw"] {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("s.zy"), src).unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_zymbol"))
            .current_dir(d.path())
            .args(["run", engine, "--max-memory", "200MiB", "--timeout", "60", "s.zy"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut out = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        out.read_line(&mut line).unwrap();
        let port: u16 = line.trim().parse().unwrap();
        let clients: Vec<_> = (0..20)
            .map(|_| {
                std::thread::spawn(move || {
                    let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
                    let _ = c.write_all(request("POST", "/", "Content-Length: 15000000\r\n\r\n").as_bytes());
                    let _ = c.write_all(&vec![b'a'; 15_000_000]);
                    status(&everything(&mut c)).to_string()
                })
            })
            .collect();
        let got: Vec<String> = clients.into_iter().map(|c| c.join().unwrap()).collect();
        assert!(got.iter().any(|s| s == "200") && got.iter().any(|s| s == "503"), "{engine}: {got:?}");
        let mut rest = String::new();
        out.read_to_string(&mut rest).unwrap();
        assert_eq!((child.wait().unwrap().code(), rest.as_str()), (Some(0), "end\n"), "{engine}");
    }
}
