//! `net::request` and `net::request_bytes` (D-05 and D-24 of v0.0.13,
//! `zymbol-design/WEB_SERVICES.md` § 4), and the three things `net::get` said
//! differently in the browser: a body of more than 10 MiB, one that is not
//! UTF-8, and a status that is a failure (GLB-166). `web/tests/test_net.mjs` asks
//! the browser's engines the same and expects the same words.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::process::Command;

/// Answers each request with what came, or with what its path says.
fn server() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            std::thread::spawn(move || answer(c));
        }
    });
    port
}

fn answer(mut c: TcpStream) {
    let mut came = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head, body) = loop {
        let n = c.read(&mut chunk).unwrap_or(0);
        came.extend_from_slice(&chunk[..n]);
        if let Some(at) = came.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&came[..at]).into_owned();
            let field = |name: &str| {
                head.lines().find_map(|l| l.to_lowercase().strip_prefix(name).map(|v| v.trim().to_string()))
            };
            let length = field("content-length:").and_then(|n| n.parse().ok()).unwrap_or(0usize);
            if came.len() >= at + 4 + length {
                let kind = field("content-type:").unwrap_or_else(|| "none".into());
                let line = head.lines().next().unwrap().rsplit_once(' ').unwrap().0.to_string();
                break ((line, kind), came[at + 4..].to_vec());
            }
        }
        if n == 0 {
            return;
        }
    };
    let (line, kind) = head;
    let (status, more, out) = match line.split(' ').nth(1).unwrap() {
        "/bin" => ("200 OK", "", (0..=255).collect()),
        "/big" => ("200 OK", "", vec![b'a'; 12_000_000]),
        "/no" => ("404 Not Found", "", "no está".as_bytes().to_vec()),
        "/go" => ("302 Found", "Location: /no\r\n", Vec::new()),
        "/302" => ("302 Found", "Location: /dónde está\r\n", Vec::new()),
        "/307" => ("307 Temporary Redirect", "Location: /dónde está\r\n", Vec::new()),
        _ => ("200 OK", "", [format!("{line} {kind} ").as_bytes(), &body].concat()),
    };
    let head = format!("HTTP/1.1 {status}\r\n{more}X-Two: a\r\nX-Two: b\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len());
    let _ = c.write_all(head.as_bytes());
    if !line.starts_with("HEAD") {
        let _ = c.write_all(&out);
    }
    let _ = c.shutdown(Shutdown::Write);
}

fn says(src: &str, expected: &str) {
    let port = server();
    let src = src.replace("PORT", &port.to_string());
    let src = format!("<# std/net => net\nu = \"http://127.0.0.1:{port}\"\n{src}");
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("p.zy"), src).unwrap();
    for engine in ["--vm", "--tw"] {
        let out = Command::new(env!("CARGO_BIN_EXE_zymbol"))
            .current_dir(d.path())
            .args(["run", engine, "--timeout", "30", "p.zy"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), expected, "{engine}: {}", String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn any_answer_is_an_answer() {
    says(
        r#"show(r) { >> r.status " " r.headers["x-two"] " [" r.body "]" ¶ }
show(net::request("GET", "{u}/a"))
show(net::request("PUT", "{u}/a", [], "ñ"))
show(net::request("PATCH", "{u}/a", [("content-type", "application/json")], "1", 5))
show(net::request("DELETE", "{u}/a"))
show(net::request("HEAD", "{u}/a"))
show(net::request("GET", "{u}/no"))
show(net::request("GET", "{u}/go"))
show(net::request("GET", "{u}/bin"))
"#,
        "200 a, b [GET /a none ]\n\
         200 a, b [PUT /a text/plain ñ]\n\
         200 a, b [PATCH /a application/json 1]\n\
         200 a, b [DELETE /a none ]\n\
         200 a, b []\n\
         404 a, b [no está]\n\
         404 a, b [no está]\n\
         200 a, b [##IO(net::request: the body is not UTF-8 after 128 valid bytes)]\n",
    );
}

/// GLB-170: an address in any script. It went out as it was written, in bytes a
/// request line does not hold, and one with a space was refused.
#[test]
fn an_address_in_any_script_arrives() {
    says(
        r#"@ path:["/नमस्ते", "/a b", "/x?q=ñ&r=1", "/%C3%A9", "/x#é"] { >> net::get((u path)) ¶ }
>> net::request("PUT", "{u}/café", [], "1").body ¶
>> net::head("{u}/a b") ¶
>> net::get("{u}/a\nb")$! ¶
"#,
        "GET /%E0%A4%A8%E0%A4%AE%E0%A4%B8%E0%A5%8D%E0%A4%A4%E0%A5%87 none \n\
         GET /a%20b none \n\
         GET /x?q=%C3%B1&r=1 none \n\
         GET /%C3%A9 none \n\
         GET /x none \n\
         PUT /caf%C3%A9 text/plain 1\n\
         #1\n\
         #1\n",
    );
}

/// GLB-171: the name of a machine in any script. This one is `127.0.0.1` in the
/// digits and the dots of Japanese, which no resolver has to know. The second is
/// refused by the standard: `／` would be a `/` inside a name.
#[test]
fn a_machine_named_in_any_script_is_reached() {
    says(
        r#">> net::get("http://１２７。０。０。１:PORT/名") ¶
>> net::request("PUT", "http://１２７.０.０.１:PORT/a", [], "1").body ¶
>> net::head("http://１２７。０。０。１:PORT/a") ¶
>> net::get("http://a／b.example/")$! ¶
"#,
        "GET /%E5%90%8D none \n\
         PUT /a text/plain 1\n\
         #1\n\
         #1\n",
    );
}

/// GLB-172: a redirected `DELETE` was made as a `GET`, a `POST` met by a 307 failed, and so
/// did an address that is not ASCII in the redirection.
#[test]
fn a_redirection_is_followed_as_a_browser_does() {
    says(
        r#">> net::request("DELETE", "{u}/302", [], "x").body ¶
>> net::request("POST", "{u}/302", [], "x").body ¶
>> net::post("{u}/307", "x") ¶
"#,
        "DELETE /d%C3%B3nde%20est%C3%A1 text/plain x\n\
         GET /d%C3%B3nde%20est%C3%A1 none \n\
         POST /d%C3%B3nde%20est%C3%A1 text/plain x\n",
    );
}

#[test]
fn bytes_go_and_come_as_they_are() {
    says(
        r#"all = net::request_bytes("GET", "{u}/bin").body
>> all$# " " (all[1] == '\0') " " (all[256] == 'ÿ') ¶
r = net::request_bytes("POST", "{u}/b", [], "Aÿ")
>> r.body ¶
"#,
        "256 #1 #1\nPOST /b application/octet-stream Aÿ\n",
    );
}

#[test]
fn get_gives_a_body_or_a_failure() {
    says(
        r#">> net::get("{u}/no") ¶
>> net::get("{u}/bin") ¶
>> net::get("{u}/big")$# ¶
>> net::head("{u}/no") net::head("{u}/a") ¶
>> net::post("{u}/p", "ñ") ¶
>> net::post_json("{u}/p", "1") ¶
>> net::request("GET", "http://127.0.0.1:1/")$! ¶
"#,
        "##Network(http status: 404)\n\
         ##Network(net::get: the body is not UTF-8 after 128 valid bytes)\n\
         12000000\n\
         #0#1\n\
         POST /p text/plain ñ\n\
         POST /p application/json 1\n\
         #1\n",
    );
}

/// GLB-167: a server that closes behind a redirection. `ureq` kept that
/// connection for the next request, and it failed when the close came first.
#[test]
fn a_redirection_does_not_use_a_connection_that_is_closing() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            let mut came = [0u8; 4096];
            let n = c.read(&mut came).unwrap_or(0);
            let answer: &[u8] = if came[..n].starts_with(b"GET /go") {
                b"HTTP/1.0 302 Found\r\nLocation: /b\r\nContent-Length: 0\r\n\r\n"
            } else {
                b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok"
            };
            let _ = c.write_all(answer);
        }
    });
    says(
        &format!("bad = 0\n@ _i:1..200 {{\n    ? net::get(\"http://127.0.0.1:{port}/go\") <> \"ok\" {{ bad++ }}\n}}\n>> bad ¶\n"),
        "0\n",
    );
}

#[test]
fn a_mistake_is_an_error() {
    says(
        r#"!? { net::request("get", u) } :! { >> _err ¶ }
!? { net::request("GET", u, [], "x") } :! { >> _err ¶ }
!? { net::request("PUT", u, [], 1) } :! ##Type { >> _err ¶ }
!? { net::request("PUT") } :! ##Type { >> _err ¶ }
!? { net::request_bytes("PUT", u, [], "€") } :! ##Range { >> _err ¶ }
"#,
        "##_(net::request: 'get' is not a method: they are written in capitals, as GET)\n\
         ##_(net::request: a GET has no body)\n\
         ##Type(net::request: expected a String as the body)\n\
         ##Type(net::request: expected (String method, String url [, headers [, body [, seconds]]]))\n\
         ##Range(net::request_bytes: '€' is U+20AC, out of range for a byte: a byte is a Char from 0x00 to 0xFF)\n",
    );
}
