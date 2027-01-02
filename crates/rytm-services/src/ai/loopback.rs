//! Test-only loopback HTTP server for the provider tests.
//!
//! It records every request it receives and replays scripted responses in
//! order, one connection per response, so tests drive the real `reqwest`
//! client over a real socket without leaving the machine.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

/// How the body of a scripted response is delimited on the wire.
#[derive(Clone, Copy)]
enum Framing {
    /// `Content-Length` equals the body length.
    Sized,
    /// `Content-Length` announces this many bytes whatever the body holds.
    Announced(u64),
    /// No `Content-Length`; the body ends when the connection closes.
    UntilClose,
    /// The connection is closed without any response.
    NoReply,
}

/// One scripted HTTP response.
pub(super) struct Reply {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
    framing: Framing,
}

impl Reply {
    pub(super) fn json(status: u16, body: &Value) -> Self {
        Self::text(status, "application/json", body.to_string())
    }

    pub(super) fn text(status: u16, content_type: &'static str, body: impl Into<String>) -> Self {
        Self {
            status,
            content_type,
            body: body.into().into_bytes(),
            framing: Framing::Sized,
        }
    }

    /// Reads the request, then closes the connection without answering.
    pub(super) fn hang_up() -> Self {
        Self {
            status: 0,
            content_type: "",
            body: Vec::new(),
            framing: Framing::NoReply,
        }
    }

    /// Announces `len` bytes in `Content-Length` regardless of the real body.
    pub(super) fn announcing(mut self, len: u64) -> Self {
        self.framing = Framing::Announced(len);
        self
    }

    /// Drops `Content-Length` so the client can only count bytes as they stream in.
    pub(super) fn until_close(mut self) -> Self {
        self.framing = Framing::UntilClose;
        self
    }
}

/// A request as the server saw it.
#[derive(Clone)]
pub(super) struct Recorded {
    pub(super) method: String,
    pub(super) path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Recorded {
    pub(super) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub(super) fn json(&self) -> Value {
        serde_json::from_str(&self.body).expect("request body is JSON")
    }
}

pub(super) struct MockServer {
    base_url: String,
    seen: Arc<Mutex<Vec<Recorded>>>,
}

impl MockServer {
    /// Serves `replies` in order, one per accepted connection, then stops
    /// listening so any further connection is refused.
    pub(super) fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
        let port = listener.local_addr().expect("listener address").port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for reply in replies {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                let request = read_request(&mut stream);
                log.lock().expect("request log").push(request);
                write_reply(&mut stream, &reply);
            }
        });
        Self {
            base_url: format!("http://127.0.0.1:{port}"),
            seen,
        }
    }

    pub(super) fn base_url(&self) -> &str {
        &self.base_url
    }

    pub(super) fn requests(&self) -> Vec<Recorded> {
        self.seen.lock().expect("request log").clone()
    }
}

fn read_request(stream: &mut TcpStream) -> Recorded {
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    let head_end = loop {
        if let Some(pos) = raw.windows(4).position(|window| window == b"\r\n\r\n") {
            break pos + 4;
        }
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break raw.len(),
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
    };

    let head = String::from_utf8_lossy(&raw[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next().unwrap_or_default().split_whitespace();
    let method = request_line.next().unwrap_or_default().to_string();
    let path = request_line.next().unwrap_or_default().to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_string(), value.trim().to_string()))
        .collect();

    let content_length = headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .unwrap_or(0);
    while raw.len() < head_end + content_length {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => raw.extend_from_slice(&buf[..n]),
        }
    }

    Recorded {
        method,
        path,
        headers,
        body: String::from_utf8_lossy(&raw[head_end..]).into_owned(),
    }
}

fn write_reply(stream: &mut TcpStream, reply: &Reply) {
    let length = match reply.framing {
        Framing::Sized => format!("Content-Length: {}\r\n", reply.body.len()),
        Framing::Announced(len) => format!("Content-Length: {len}\r\n"),
        Framing::UntilClose => String::new(),
        Framing::NoReply => return,
    };
    let head = format!(
        "HTTP/1.1 {} Scripted\r\nContent-Type: {}\r\n{length}Connection: close\r\n\r\n",
        reply.status, reply.content_type
    );
    // The client may hang up early on purpose (size limits), so write errors
    // are expected and not failures of the script.
    if stream.write_all(head.as_bytes()).is_ok() {
        let _ = stream.write_all(&reply.body);
        let _ = stream.flush();
    }
}
