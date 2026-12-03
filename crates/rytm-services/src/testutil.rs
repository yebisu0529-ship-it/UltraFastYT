//! Minimal local HTTP mock used by the service-client tests (test-only).

use std::io::{Read, Write};
use std::net::TcpListener;

/// Serve `responses` sequentially on a random free localhost port and return
/// the base URL to point a client at. Each connection receives exactly one
/// canned response, in order.
pub(crate) fn spawn(responses: Vec<(u16, String)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock http server");
    let port = listener
        .local_addr()
        .expect("mock http server local addr")
        .port();
    std::thread::spawn(move || {
        for (status, body) in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };

            // Drain the request head; the canned responses are order-keyed,
            // not path-keyed, so the contents only need to be consumed.
            let mut request = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        request.extend_from_slice(&buf[..n]);
                        if request.windows(4).any(|window| window == b"\r\n\r\n") {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }

            let reason = match status {
                200 => "OK",
                404 => "Not Found",
                500 => "Internal Server Error",
                _ => "OK",
            };
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body,
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });
    format!("http://127.0.0.1:{port}")
}
