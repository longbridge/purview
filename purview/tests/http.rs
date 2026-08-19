//! The HTTP transport's connection surface: the address a client is supposed to
//! reach, and the token that decides whether it may.
//!
//! These drive the server the way a GUI app does — bind on a thread with no
//! runtime of its own, then `spawn` — and speak raw HTTP, since what is under
//! test is the layer in front of MCP, not MCP itself.

use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    time::Duration,
};

use purview::{GuiBridge, RunningBridge};

/// Bind on an OS-chosen port, keep the address, start serving. The two-step
/// shape every caller that cares about the address uses.
fn serve_on_a_free_port(bridge: GuiBridge) -> (RunningBridge, SocketAddr) {
    let bound = bridge.http().bind("127.0.0.1:0").expect("bind");
    let addr = bound.local_addr();
    (bound.spawn(), addr)
}

/// Send one request and return its status line. `auth` becomes the
/// `Authorization` header when present.
fn status_line(addr: SocketAddr, auth: Option<&str>) -> String {
    let stream = TcpStream::connect(addr).expect("connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .expect("read timeout");

    let mut req = format!("GET / HTTP/1.1\r\nHost: {addr}\r\n");
    if let Some(auth) = auth {
        req.push_str(&format!("Authorization: {auth}\r\n"));
    }
    req.push_str("Connection: close\r\n\r\n");

    let mut stream = stream;
    stream.write_all(req.as_bytes()).expect("write request");
    stream.flush().expect("flush");

    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .expect("read status line");
    line.trim_end().to_string()
}

fn status_code(line: &str) -> &str {
    line.split_whitespace().nth(1).unwrap_or("")
}

#[test]
fn port_zero_reports_the_port_the_os_picked() {
    let (bridge, _app) = GuiBridge::headless().build();
    let (_running, addr) = serve_on_a_free_port(bridge);

    assert_ne!(addr.port(), 0, "the resolved port, not the requested one");
    // And it is the port actually being served.
    TcpStream::connect(addr).expect("connect to the reported address");
}

#[test]
fn binding_without_serving_is_inert() {
    let (bridge, _app) = GuiBridge::headless().build();
    let bound = bridge.http().bind("127.0.0.1:0").expect("bind");
    assert_ne!(bound.local_addr().port(), 0);
    // Dropping it un-served must not panic: nothing has been spawned onto a
    // runtime yet, and there is no runtime here to spawn onto.
    drop(bound);
}

#[test]
fn an_unavailable_port_is_an_error_not_a_dead_server() {
    let (first, _app) = GuiBridge::headless().build();
    let (_running, taken) = serve_on_a_free_port(first);

    let (second, _app2) = GuiBridge::headless().build();
    assert!(
        second.http().bind(taken).is_err(),
        "binding a taken port must surface, not leave an unreachable server"
    );
}

#[test]
fn without_a_token_requests_are_not_challenged() {
    let (bridge, _app) = GuiBridge::headless().build();
    let (_running, addr) = serve_on_a_free_port(bridge);

    // Whatever MCP makes of a bare GET, it is not an authorization failure.
    assert_ne!(status_code(&status_line(addr, None)), "401");
}

#[test]
fn a_token_gates_every_request() {
    let (bridge, _app) = GuiBridge::headless().build();
    let bound = bridge
        .http()
        .token("s3cret")
        .bind("127.0.0.1:0")
        .expect("bind");
    let addr = bound.local_addr();
    let _running = bound.spawn();

    assert_eq!(status_code(&status_line(addr, None)), "401", "no header");
    assert_eq!(
        status_code(&status_line(addr, Some("Bearer wrong"))),
        "401",
        "wrong token"
    );
    assert_eq!(
        status_code(&status_line(addr, Some("s3cret"))),
        "401",
        "no scheme"
    );
    assert_ne!(
        status_code(&status_line(addr, Some("Bearer s3cret"))),
        "401",
        "the right token passes through to MCP"
    );
    // RFC 7235: the scheme is case-insensitive.
    assert_ne!(
        status_code(&status_line(addr, Some("bearer s3cret"))),
        "401",
        "lowercase scheme"
    );
}
