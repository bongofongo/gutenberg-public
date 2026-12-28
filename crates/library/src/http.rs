//! A small HTTP/1.1 server for `library serve`: one thread per connection, so no request ever
//! waits behind another connection. Enough for a browser and reading apps on a home network.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

pub struct Request {
    pub method: String,
    /// Path and query, as sent.
    pub url: String,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub remote: SocketAddr,
}
impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub enum Body {
    Bytes(Vec<u8>),
    /// A file to send and then delete.
    Temp(PathBuf),
}
pub struct Response {
    pub code: u16,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}
impl Response {
    pub fn new(code: u16, kind: &str, body: impl Into<Vec<u8>>) -> Self {
        Response { code, headers: vec![("Content-Type".into(), kind.into())], body: Body::Bytes(body.into()) }
    }
    pub fn with(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        self.headers.push((name.into(), value.into()));
        self
    }
}

/// The largest request body accepted (the page only ever posts a little JSON).
const MAX_BODY: usize = 1 << 20;
const MAX_LINE: u64 = 16 << 10;

fn reason(code: u16) -> &'static str {
    match code { 200 => "OK", 400 => "Bad Request", 403 => "Forbidden", 404 => "Not Found", 405 => "Method Not Allowed", 413 => "Payload Too Large", _ => "Error" }
}

fn line(r: &mut BufReader<TcpStream>) -> Option<String> {
    let mut s = String::new();
    match r.by_ref().take(MAX_LINE).read_line(&mut s) {
        Ok(n) if n > 0 && s.ends_with('\n') => Some(s.trim_end_matches(['\r', '\n']).to_string()),
        _ => None,
    }
}

/// One request off the connection; None when the client is done or sent something unusable.
fn read(r: &mut BufReader<TcpStream>, remote: SocketAddr) -> Option<(Request, bool)> {
    let first = line(r)?;
    let mut parts = first.split(' ');
    let (method, url, version) = (parts.next()?.to_string(), parts.next()?.to_string(), parts.next().unwrap_or(""));
    if !url.starts_with('/') { return None; }
    let mut headers = Vec::new();
    loop {
        let l = line(r)?;
        if l.is_empty() { break; }
        if headers.len() >= 100 { return None; }
        let (k, v) = l.split_once(':')?;
        headers.push((k.trim().to_string(), v.trim().to_string()));
    }
    let mut rq = Request { method, url, headers, body: Vec::new(), remote };
    let length: usize = rq.header("Content-Length").map(|v| v.parse().ok()).unwrap_or(Some(0))?;
    if length > MAX_BODY || rq.header("Transfer-Encoding").is_some() { return None; }
    if length > 0 {
        rq.body = vec![0; length];
        r.read_exact(&mut rq.body).ok()?;
    }
    let close = version != "HTTP/1.1" || rq.header("Connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
    Some((rq, close))
}

fn write(out: &mut TcpStream, rs: Response, head_only: bool, close: bool) -> std::io::Result<()> {
    let (mut file, length) = match &rs.body {
        Body::Bytes(b) => (None, b.len() as u64),
        Body::Temp(p) => { let f = std::fs::File::open(p)?; let n = f.metadata()?.len(); (Some(f), n) }
    };
    let mut head = format!("HTTP/1.1 {} {}\r\n", rs.code, reason(rs.code));
    for (k, v) in &rs.headers {
        // a header is one line, whatever a value was made from
        head.push_str(&format!("{k}: {}\r\n", v.replace(['\r', '\n'], " ")));
    }
    head.push_str(&format!("Content-Length: {length}\r\nConnection: {}\r\n\r\n", if close { "close" } else { "keep-alive" }));
    out.write_all(head.as_bytes())?;
    if !head_only {
        match (&rs.body, file.as_mut()) {
            (Body::Bytes(b), _) => out.write_all(b)?,
            (_, Some(f)) => { std::io::copy(f, out)?; }
            _ => {}
        }
    }
    out.flush()
}

fn connection<F: Fn(Request) -> Response>(stream: TcpStream, handler: &F) {
    let Ok(remote) = stream.peer_addr() else { return };
    // an idle connection gives its thread back after a while
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(120)));
    let _ = stream.set_nodelay(true);
    let Ok(mut out) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    while let Some((rq, close)) = read(&mut reader, remote) {
        let head_only = rq.method == "HEAD";
        let rs = handler(rq);
        let temp = match &rs.body { Body::Temp(p) => Some(p.clone()), _ => None };
        let sent = write(&mut out, rs, head_only, close);
        if let Some(p) = temp { let _ = std::fs::remove_file(p); }
        if sent.is_err() || close { break; }
    }
}

/// Answer requests until the process is stopped.
pub fn serve<F: Fn(Request) -> Response + Sync>(listener: TcpListener, handler: F) {
    std::thread::scope(|s| {
        for stream in listener.incoming().flatten() {
            let handler = &handler;
            s.spawn(move || connection(stream, handler));
        }
    });
}
