//! `std/net`: what a request is given and what it gives back, once for the
//! engines. The request itself is [`fetch`], through `ureq` (feature `http`);
//! the VM reaches it through its host.
//!
//! **The time limit** (ZethyCLI G1, decided by the author on 2026-10-24) is a
//! number of seconds, an Int or a Float, `0` or more; `0` is none.
//! A request takes the one it is given after its headers (`net::get(url, [], 5)`,
//! `net::head(url, 5)`), and otherwise the process's own, set with
//! `net::timeout(s)` — which returns the one it replaces, so that a module can
//! put it back. A request that has not finished by its limit is a soft
//! `##Network` error with [`timeout_message`]'s words, in the tree-walker, the
//! VM and zyjs alike.
//!
//! The process's limit is the process's, as `random::semilla` is: a module that
//! sets it sets it for whoever imports it too.
//!
//! **`request`** (D-05 and D-24 of v0.0.13, `zymbol-design/WEB_SERVICES.md`) gives any
//! answer with its status and its headers. `get`, `post`, `post_json` and `head`
//! take a 2xx or a failure.

use crate::native::{bytes_of, hard, text_of, Answer, Arg, Hard, Outcome};
use std::cell::Cell;

/// A request, ready to go.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// `None` for a request that carries no body at all.
    pub body: Option<Vec<u8>>,
    /// The seconds it may take, the body included; `None` is no limit.
    pub timeout: Option<f64>,
}

/// What a server answered, whatever it was.
#[derive(Debug, Clone, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// How a request failed to get an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpError {
    /// The network said no: a soft `##Network` error, a value.
    Network(String),
    /// This build has no network: a hard error.
    Unavailable(String),
}

/// A build without the `http` feature. Unreachable from a program: its
/// compiler refuses `<# std/net`.
pub const NET_UNAVAILABLE: &str = "std/net is not available in this build (compiled without HTTP support)";

/// `(name, arity)` of every function; a negative arity is variadic.
pub const FUNCTIONS: &[(&str, i8)] = &[
    ("get", -1),
    ("post", -1),
    ("post_json", -1),
    ("head", -1),
    ("timeout", 1),
    ("request", -1),
    ("request_bytes", -1),
];

/// Call `net::name` with `args`, asking `fetch` for the request.
pub fn call(name: &str, args: Vec<Arg>, fetch: &mut dyn FnMut(Request) -> Result<Response, HttpError>) -> Outcome {
    let mut args = args.into_iter();
    let f = format!("net::{name}");
    let bytes = name == "request_bytes";
    let request = match name {
        "timeout" => {
            let limit = args.next().map_or_else(|| hard(bad_limit_message(&f)), |v| limit_of(v, &f))?;
            return Ok(match set_default(limit) {
                Limit::Int(n) => Answer::Int(n),
                Limit::Float(s) => Answer::Float(s),
            });
        }
        "get" | "head" => {
            let wrong = if name == "get" { "net::get: expected String url" } else { "net::head: expected String url" };
            let Some(Arg::Text(url)) = args.next() else { return hard(wrong) };
            let headers = if name == "get" { headers_of(args.next(), &f)? } else { Vec::new() };
            let method = if name == "get" { "GET" } else { "HEAD" };
            Request { method: method.into(), url, headers, body: None, timeout: seconds(args.next(), &f)? }
        }
        "post" | "post_json" => {
            let (Some(Arg::Text(url)), Some(Arg::Text(body))) = (args.next(), args.next()) else {
                return hard(format!("{f}: expected (String, String)"));
            };
            let kind = if name == "post" { "text/plain" } else { "application/json" };
            let headers = with_content_type(headers_of(args.next(), &f)?, kind);
            Request { method: "POST".into(), url, headers, body: Some(body.into_bytes()), timeout: seconds(args.next(), &f)? }
        }
        _ => {
            let (Some(Arg::Text(method)), Some(Arg::Text(url))) = (args.next(), args.next()) else {
                return hard(format!("{f}: expected (String method, String url [, headers [, body [, seconds]]])"));
            };
            if method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) {
                return hard(format!("{f}: '{method}' is not a method: they are written in capitals, as GET"));
            }
            let headers = headers_of(args.next(), &f)?;
            let body = match args.next() {
                None => Vec::new(),
                Some(Arg::Text(t)) if bytes => bytes_of(&t).or_else(|c| hard(not_a_byte(&f, c)))?,
                Some(Arg::Text(t)) => t.into_bytes(),
                Some(_) => return hard(format!("{f}: expected a String as the body")),
            };
            let timeout = seconds(args.next(), &f)?;
            let bodiless = method == "GET" || method == "HEAD";
            if bodiless && !body.is_empty() {
                return hard(format!("{f}: a {method} has no body"));
            }
            let kind = if bytes { "application/octet-stream" } else { "text/plain" };
            let headers = if body.is_empty() { headers } else { with_content_type(headers, kind) };
            Request { method, url, headers, body: (!bodiless).then_some(body), timeout }
        }
    };
    let answer = match fetch(request) {
        Ok(r) => r,
        Err(HttpError::Unavailable(e)) => return hard(e),
        Err(HttpError::Network(_)) if name == "head" => return Ok(Answer::Bool(false)),
        Err(HttpError::Network(e)) => return Ok(Answer::Soft("Network", e)),
    };
    if name.starts_with("request") {
        let body = if bytes { Answer::Text(text_of(&answer.body)) } else { text_or_soft(answer.body, "IO", &f) };
        return Ok(Answer::Dict(vec![
            ("status".into(), Answer::Int(answer.status.into())),
            ("headers".into(), header_dictionary(answer.headers)),
            ("body".into(), body),
        ]));
    }
    if name == "head" {
        return Ok(Answer::Bool(answer.status < 400));
    }
    if answer.status >= 400 {
        return Ok(Answer::Soft("Network", format!("http status: {}", answer.status)));
    }
    Ok(text_or_soft(answer.body, "Network", &f))
}

/// A body as text, or the soft error that stands in its place.
pub fn text_or_soft(body: Vec<u8>, kind: &'static str, function: &str) -> Answer {
    match String::from_utf8(body) {
        Ok(text) => Answer::Text(text),
        Err(e) => {
            let valid = e.utf8_error().valid_up_to();
            Answer::Soft(kind, format!("{function}: the body is not UTF-8 after {valid} valid bytes"))
        }
    }
}

/// Headers as a dictionary: the names in lower case and in order, one that
/// came twice joined with `, ` (RFC 9110 § 5.3).
pub fn header_dictionary(headers: Vec<(String, String)>) -> Answer {
    let mut all = std::collections::BTreeMap::<String, String>::new();
    for (name, value) in headers {
        all.entry(name.to_ascii_lowercase()).and_modify(|v| *v = format!("{v}, {value}")).or_insert(value);
    }
    Answer::Dict(all.into_iter().map(|(k, v)| (k, Answer::Text(v))).collect())
}

/// `[(name, value), …]`, or nothing.
pub fn headers_of(arg: Option<Arg>, function: &str) -> Result<Vec<(String, String)>, Hard> {
    match arg {
        None => Ok(Vec::new()),
        Some(Arg::Pairs(p)) => Ok(p),
        Some(Arg::Texts(t)) if t.is_empty() => Ok(Vec::new()),
        Some(_) => hard(format!("{function}: headers must be an Array of (String, String) tuples")),
    }
}

/// The headers with this content type, unless they name one.
pub fn with_content_type(mut headers: Vec<(String, String)>, kind: &str) -> Vec<(String, String)> {
    if !headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("content-type")) {
        headers.insert(0, ("Content-Type".into(), kind.into()));
    }
    headers
}

/// A Char that is no byte, given to a function that sends bytes.
pub fn not_a_byte(function: &str, c: char) -> String {
    format!(
        "{}: '{}' is U+{:04X}, out of range for a byte: a byte is a Char from 0x00 to 0xFF",
        function, c, c as u32
    )
}

/// The address as it travels, by the URL standard a browser follows (the `url` crate), so
/// that the same address asks for the same thing in every engine: a program writes
/// `http://españa.example/a b` and `http://xn--espaa-rta.example/a%20b` is asked for
/// (GLB-170, GLB-171). What is already `%C3%A9` stays; what follows `#` is never sent.
/// What the standard refuses is left as it is, for the request to be refused, and so is
/// a control character, which the standard would drop without a word.
#[cfg(feature = "http")]
pub fn address(url: &str) -> String {
    if url.chars().any(|c| c.is_ascii_control()) {
        return url.to_string();
    }
    match url::Url::parse(&url.replace(' ', "%20")) {
        Ok(mut sent) if sent.has_host() => {
            sent.set_fragment(None);
            // In the standard since 2023, and not in the crate.
            if sent.path().contains('^') {
                sent.set_path(&sent.path().replace('^', "%5E"));
            }
            sent.into()
        }
        _ => url.to_string(),
    }
}

/// How many redirections are followed: the Fetch standard's number.
#[cfg(feature = "http")]
const REDIRECTIONS: usize = 20;

/// The request a redirection asks for, by the rules of the Fetch standard (GLB-172); `None`
/// is no redirection but an answer. A `POST` that is moved becomes a `GET`, as it always has
/// on the web; any other method stays what it is, and goes with its body.
#[cfg(feature = "http")]
fn redirected(asked: &Request, status: u16, location: Option<&[u8]>) -> Result<Option<Request>, HttpError> {
    let (301 | 302 | 303 | 307 | 308, Some(location)) = (status, location) else { return Ok(None) };
    // In UTF-8, or byte by byte.
    let location = std::str::from_utf8(location).map_or_else(
        |_| location.iter().map(|&b| if b < 0x80 { (b as char).to_string() } else { format!("%{b:02X}") }).collect(),
        str::to_string,
    );
    let malformed = |_| HttpError::Network(format!("the redirection's address is malformed: {location}"));
    let from = url::Url::parse(&address(&asked.url)).map_err(malformed)?;
    let to = from.join(&location).map_err(malformed)?;
    let mut next = Request { url: to.to_string(), ..asked.clone() };
    let method = asked.method.as_str();
    if (status <= 302 && method == "POST") || (status == 303 && method != "GET" && method != "HEAD") {
        next.method = "GET".into();
        next.body = None;
        drop_headers(&mut next, &["content-encoding", "content-language", "content-length", "content-location", "content-type"]);
    }
    // What says who is asking is for the machine it was given for.
    if from.origin() != to.origin() {
        drop_headers(&mut next, &["authorization", "cookie", "host", "proxy-authorization"]);
    }
    Ok(Some(next))
}

#[cfg(feature = "http")]
fn drop_headers(request: &mut Request, names: &[&str]) {
    request.headers.retain(|(name, _)| !names.iter().any(|n| name.eq_ignore_ascii_case(n)));
}

/// The request, made, and the ones its redirections ask for. The time limit is of them all.
#[cfg(feature = "http")]
pub fn fetch(mut request: Request) -> Result<Response, HttpError> {
    let begun = std::time::Instant::now();
    // More seconds than a `Duration` holds is no limit.
    let limit = request.timeout.and_then(|s| std::time::Duration::try_from_secs_f64(s).ok());
    for _ in 0..=REDIRECTIONS {
        let left = match limit.map(|l| l.checked_sub(begun.elapsed()).filter(|d| !d.is_zero())) {
            Some(None) => return Err(HttpError::Network(timeout_message(request.timeout.unwrap_or(0.0)))),
            Some(left) => left,
            None => None,
        };
        let answer = fetch_one(&request, left)?;
        let location = answer.headers().get("location").map(|v| v.as_bytes());
        match redirected(&request, answer.status().as_u16(), location)? {
            Some(next) => request = next,
            None => return read(answer, request.timeout),
        }
    }
    Err(HttpError::Network(ureq::Error::TooManyRedirects.to_string()))
}

/// A failure of `ureq`, or out of time in the words every engine uses (ZethyCLI G1).
#[cfg(feature = "http")]
fn said(e: ureq::Error, timeout: Option<f64>) -> HttpError {
    HttpError::Network(match (e, timeout) {
        (ureq::Error::Timeout(_), Some(s)) => timeout_message(s),
        (e, _) => e.to_string(),
    })
}

/// One request and its answer, whatever it is.
#[cfg(feature = "http")]
fn fetch_one(
    request: &Request,
    left: Option<std::time::Duration>,
) -> Result<ureq::http::Response<ureq::Body>, HttpError> {
    let config = ureq::Agent::config_builder()
        .timeout_global(left)
        .http_status_as_error(false)
        .allow_non_standard_methods(true)
        // `redirected` follows them: `ureq` made a `GET` of a `DELETE` (GLB-172).
        .max_redirects(0)
        .build();
    let mut builder = ureq::http::Request::builder().method(request.method.as_str()).uri(address(&request.url));
    for (name, value) in &request.headers {
        builder = builder.header(name, value);
    }
    let agent = ureq::Agent::new_with_config(config);
    match &request.body {
        Some(body) => builder.body(&body[..]).map_err(ureq::Error::from).and_then(|r| agent.run(r)),
        None => builder.body(()).map_err(ureq::Error::from).and_then(|r| agent.run(r)),
    }
    .map_err(|e| said(e, request.timeout))
}

/// The answer a program is given.
#[cfg(feature = "http")]
fn read(mut answer: ureq::http::Response<ureq::Body>, timeout: Option<f64>) -> Result<Response, HttpError> {
    let headers = answer
        .headers()
        .iter()
        .map(|(name, value)| {
            let bytes = value.as_bytes();
            let value = std::str::from_utf8(bytes).map_or_else(|_| text_of(bytes), str::to_string);
            (name.as_str().to_string(), value)
        })
        .collect();
    // The memory guard is the limit of a body, and `ureq`'s own 10 MiB are not
    // (GLB-166): the browser never had them.
    let body = answer.body_mut().with_config().limit(u64::MAX).read_to_vec().map_err(|e| said(e, timeout))?;
    Ok(Response { status: answer.status().as_u16(), headers, body })
}

#[cfg(not(feature = "http"))]
pub fn fetch(_request: Request) -> Result<Response, HttpError> {
    Err(HttpError::Unavailable(NET_UNAVAILABLE.into()))
}

/// A limit as the program wrote it: Int seconds or Float seconds. `timeout`
/// gives back the one it replaces, and an Int has to come back an Int.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Limit {
    Int(i64),
    Float(f64),
}

impl Limit {
    fn seconds(self) -> f64 {
        match self {
            Limit::Int(n) => n as f64,
            Limit::Float(f) => f,
        }
    }
    fn is_none(self) -> bool {
        self.seconds() == 0.0
    }
}

thread_local! {
    static DEFAULT: Cell<Option<Limit>> = const { Cell::new(None) };
}

fn limit_of(arg: Arg, function: &str) -> Result<Limit, Hard> {
    match arg {
        Arg::Int(n) if n >= 0 => Ok(Limit::Int(n)),
        Arg::Float(f) if f >= 0.0 && f.is_finite() => Ok(Limit::Float(f)),
        _ => hard(bad_limit_message(function)),
    }
}

fn seconds(arg: Option<Arg>, function: &str) -> Result<Option<f64>, Hard> {
    Ok(effective(arg.map(|v| limit_of(v, function)).transpose()?))
}

/// `net::timeout(s)`: the process's limit from now on; `0` removes it. The one
/// it replaces comes back, `Int(0)` when there was none.
pub fn set_default(limit: Limit) -> Limit {
    let new = if limit.is_none() { None } else { Some(limit) };
    DEFAULT.with(|d| d.replace(new)).unwrap_or(Limit::Int(0))
}

/// The seconds a request waits: its own limit when it gave one (`0` is none,
/// whatever the process's), the process's otherwise, and `None` for no limit.
pub fn effective(own: Option<Limit>) -> Option<f64> {
    match own {
        Some(l) if l.is_none() => None,
        Some(l) => Some(l.seconds()),
        None => DEFAULT.with(|d| d.get()).map(Limit::seconds),
    }
}

/// The message of the `##Network` error a request that ran out of time gives.
pub fn timeout_message(seconds: f64) -> String {
    format!("timeout: no answer within {} s", seconds)
}

/// The hard error for a limit that is not a number of seconds, `0` or more.
pub fn bad_limit_message(fname: &str) -> String {
    format!("{}: the time limit must be a number of seconds, 0 or more", fname)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_call_wins_and_zero_is_none() {
        assert_eq!(set_default(Limit::Int(0)), Limit::Int(0));
        assert_eq!(effective(None), None);
        assert_eq!(set_default(Limit::Int(10)), Limit::Int(0));
        assert_eq!(effective(None), Some(10.0));
        assert_eq!(effective(Some(Limit::Float(0.5))), Some(0.5));
        assert_eq!(effective(Some(Limit::Int(0))), None);
        assert_eq!(set_default(Limit::Float(2.5)), Limit::Int(10));
        assert_eq!(set_default(Limit::Int(0)), Limit::Float(2.5));
        assert_eq!(effective(None), None);
    }

    fn text(t: &str) -> Arg {
        Arg::Text(t.into())
    }

    #[cfg(feature = "http")]
    #[test]
    fn a_redirection_asks_for_what_a_browser_would() {
        let go = |method: &str, status, location: &[u8]| {
            let headers = [("Content-Type", "a/b"), ("Authorization", "k"), ("X-A", "1")];
            let asked = Request {
                method: method.into(),
                url: "http://h/d/f?q".into(),
                headers: headers.map(|(n, v)| (n.to_string(), v.to_string())).to_vec(),
                body: Some(b"hi".to_vec()),
                timeout: None,
            };
            redirected(&asked, status, Some(location)).map(|next| {
                next.map(|n| {
                    let names = n.headers.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(" ");
                    format!("{} {} [{names}]{}", n.method, n.url, if n.body.is_some() { " body" } else { "" })
                })
            })
        };
        let said = |r: Result<Option<String>, HttpError>| r.unwrap().unwrap_or_default();
        for status in [301, 302] {
            assert_eq!(said(go("POST", status, b"/e")), "GET http://h/e [Authorization X-A]");
            assert_eq!(said(go("DELETE", status, b"/e")), "DELETE http://h/e [Content-Type Authorization X-A] body");
        }
        assert_eq!(said(go("PUT", 303, b"/e")), "GET http://h/e [Authorization X-A]");
        assert_eq!(said(go("HEAD", 303, b"g")), "HEAD http://h/d/g [Content-Type Authorization X-A] body");
        for status in [307, 308] {
            assert_eq!(said(go("POST", status, b"/e")), "POST http://h/e [Content-Type Authorization X-A] body");
        }
        // Another machine, and the same one by another door.
        for other in ["//o/z", "https://h/z", "http://h:81/z"] {
            assert!(said(go("PUT", 307, other.as_bytes())).ends_with("/z [Content-Type X-A] body"), "{other}");
        }
        assert_eq!(said(go("GET", 302, "/café".as_bytes())), "GET http://h/caf%C3%A9 [Content-Type Authorization X-A] body");
        assert_eq!(said(go("GET", 302, b"/caf\xe9")), "GET http://h/caf%E9 [Content-Type Authorization X-A] body");
        for status in [200, 300, 304] {
            assert_eq!(go("GET", status, b"/e"), Ok(None));
        }
        assert!(go("GET", 302, b"http://[z").is_err());
    }

    /// What `new URL` answers for each: the browser's engines leave it to `fetch`.
    #[cfg(feature = "http")]
    #[test]
    fn a_machine_has_its_name_in_ascii() {
        for (written, sent) in [
            ("españa.example", "xn--espaa-rta.example"),
            ("ESPAÑA.example:8080", "xn--espaa-rta.example:8080"),
            ("espan\u{303}a.example", "xn--espaa-rta.example"),
            ("esp%C3%A1.example", "xn--esp-gla.example"),
            ("例え.テスト", "xn--r8jz45g.xn--zckzah"),
            ("例え。テスト", "xn--r8jz45g.xn--zckzah"),
            ("faß.example", "xn--fa-hia.example"),
            ("উদাহরণ.বাংলা", "xn--d5b6ci4b4b3a.xn--54b7fta0cc"),
            ("１２７。０。０。１:81", "127.0.0.1:81"),
            ("127.1", "127.0.0.1"),
            ("me:pw@españa.example:1", "me:pw@xn--espaa-rta.example:1"),
            ("a_b.example", "a_b.example"),
            ("[::1]:81", "[::1]:81"),
            // Refused by the standard, so left for the request to be refused.
            ("a／b.example", "a／b.example"),
            ("ñ b.example", "ñ b.example"),
            ("xn--ñ.example", "xn--ñ.example"),
        ] {
            assert_eq!(address(&format!("http://{written}/x")), format!("http://{sent}/x"), "{written}");
        }
    }

    /// The same pairs `web/tests/test_net.mjs` asks the browser's engines for.
    #[cfg(feature = "http")]
    #[test]
    fn an_address_travels_in_ascii() {
        for (written, sent) in [
            ("/café", "/caf%C3%A9"),
            ("/a b", "/a%20b"),
            ("/x?q=ñ&r=1", "/x?q=%C3%B1&r=1"),
            ("/%C3%A9", "/%C3%A9"),
            ("/a%zz", "/a%zz"),
            ("/a|b[1]", "/a|b[1]"),
            ("/a\"b<c>", "/a%22b%3Cc%3E"),
            ("/`{x}^", "/%60%7Bx%7D%5E"),
            ("/x?`{x}^", "/x?`{x}^"),
            ("/it's?q='a'", "/it's?q=%27a%27"),
            ("/a\\b?c\\d", "/a/b?c\\d"),
            ("/x#é", "/x"),
            ("?é", "/?%C3%A9"),
            ("", "/"),
            ("/a/../b", "/b"),
            ("/a/%2e%2e/b", "/b"),
            ("/a\nb", "/a\nb"),
        ] {
            assert_eq!(address(&format!("http://h:81{written}")), format!("http://h:81{sent}"));
        }
    }

    #[test]
    fn an_answer_is_an_answer_whatever_its_status() {
        let mut server = |r: Request| {
            assert_eq!((r.method.as_str(), r.body.as_deref()), ("PUT", Some(&b"x"[..])));
            assert_eq!(r.headers, [("Content-Type".to_string(), "text/plain".to_string())]);
            let headers = vec![("X-B".into(), "1".into()), ("A".into(), "0".into()), ("x-b".into(), "2".into())];
            Ok(Response { status: 404, headers, body: b"no\xff".to_vec() })
        };
        let args = vec![text("PUT"), text("http://a/"), Arg::Texts(vec![]), text("x")];
        let soft = Answer::Soft("IO", "net::request: the body is not UTF-8 after 2 valid bytes".into());
        let headers = vec![("a".into(), Answer::Text("0".into())), ("x-b".into(), Answer::Text("1, 2".into()))];
        assert_eq!(
            call("request", args, &mut server),
            Ok(Answer::Dict(vec![
                ("status".into(), Answer::Int(404)),
                ("headers".into(), Answer::Dict(headers)),
                ("body".into(), soft),
            ]))
        );
    }

    #[test]
    fn get_takes_a_success_or_a_failure() {
        let mut answers = |r: Request| {
            Ok(Response { status: if r.url.ends_with('x') { 404 } else { 200 }, headers: vec![], body: b"ok".to_vec() })
        };
        assert_eq!(call("get", vec![text("http://a/")], &mut answers), Ok(Answer::Text("ok".into())));
        assert_eq!(
            call("get", vec![text("http://a/x")], &mut answers),
            Ok(Answer::Soft("Network", "http status: 404".into()))
        );
        assert_eq!(call("head", vec![text("http://a/x")], &mut answers), Ok(Answer::Bool(false)));
        assert!(call("request", vec![text("get"), text("http://a/")], &mut answers).is_err());
        assert!(call("request", vec![text("GET"), text("http://a/"), Arg::Texts(vec![]), text("b")], &mut answers).is_err());
    }
}
