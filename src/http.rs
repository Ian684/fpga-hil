//! Minimal HTTP/1.1 client over `std::net::TcpStream` (zero dependencies).

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

pub fn request(
    host_port: &str,
    method: &str,
    path: &str,
    body: Option<&str>,
    timeout: Duration,
) -> Result<HttpResponse, String> {
    let addr = host_port
        .to_socket_addrs()
        .map_err(|e| format!("failed to resolve '{host_port}': {e}"))?
        .next()
        .ok_or_else(|| format!("no socket address found for '{host_port}'"))?;

    let mut stream = TcpStream::connect_timeout(&addr, timeout)
        .map_err(|e| format!("failed to connect to '{host_port}': {e}"))?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| format!("failed to set read timeout: {e}"))?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| format!("failed to set write timeout: {e}"))?;

    let payload = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
        payload.len()
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("write failed: {e}"))?;

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("read failed (possible board timeout/hang): {e}"))?;

    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, resp_body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response".to_string())?;
    let status_line = head.lines().next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("invalid HTTP status line: '{status_line}'"))?;

    Ok(HttpResponse {
        status,
        body: resp_body.to_string(),
    })
}

pub fn get_json(host_port: &str, path: &str, timeout: Duration) -> Result<(u16, String), String> {
    let r = request(host_port, "GET", path, None, timeout)?;
    Ok((r.status, r.body))
}

pub fn post_json(
    host_port: &str,
    path: &str,
    json_body: &str,
    timeout: Duration,
) -> Result<(u16, String), String> {
    let r = request(host_port, "POST", path, Some(json_body), timeout)?;
    Ok((r.status, r.body))
}
