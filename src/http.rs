//! Minimal HTTP/1.1 client over `std::net::TcpStream` (zero dependencies).
//! Supports JSON requests, raw binary chunk uploads, and optional Bearer auth.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::thread;
use std::time::Duration;

#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

pub fn request_raw(
    host_port: &str,
    method: &str,
    path: &str,
    content_type: &str,
    body: &[u8],
    token: Option<&str>,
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

    let auth_header = match token {
        Some(t) if !t.is_empty() => format!("Authorization: Bearer {t}\r\n"),
        _ => String::new(),
    };
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n{auth_header}Content-Type: {content_type}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .map_err(|e| format!("write header failed: {e}"))?;
    if !body.is_empty() {
        stream
            .write_all(body)
            .map_err(|e| format!("write body failed: {e}"))?;
    }

    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|e| format!("read failed (possible timeout): {e}"))?;

    let text = String::from_utf8_lossy(&raw).into_owned();
    let (resp_head, resp_body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response".to_string())?;
    let status_line = resp_head.lines().next().unwrap_or("");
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

pub fn get_json(
    host_port: &str,
    path: &str,
    token: Option<&str>,
    timeout: Duration,
) -> Result<(u16, String), String> {
    let r = request_raw(host_port, "GET", path, "application/json", &[], token, timeout)?;
    Ok((r.status, r.body))
}

pub fn post_json(
    host_port: &str,
    path: &str,
    json_body: &str,
    token: Option<&str>,
    timeout: Duration,
) -> Result<(u16, String), String> {
    let r = request_raw(
        host_port,
        "POST",
        path,
        "application/json",
        json_body.as_bytes(),
        token,
        timeout,
    )?;
    Ok((r.status, r.body))
}

pub fn request_raw_retry(
    host_port: &str,
    method: &str,
    path: &str,
    content_type: &str,
    body: &[u8],
    token: Option<&str>,
    timeout: Duration,
    retries: u32,
) -> Result<HttpResponse, String> {
    let mut attempt = 0u32;
    loop {
        match request_raw(host_port, method, path, content_type, body, token, timeout) {
            Ok(resp) => return Ok(resp),
            Err(e) if attempt < retries => {
                attempt += 1;
                let backoff_ms = 50u64.saturating_mul(1u64 << (attempt - 1).min(5));
                thread::sleep(Duration::from_millis(backoff_ms));
                let _ = e;
            }
            Err(e) => return Err(e),
        }
    }
}

/// Upload an arbitrary byte slice in fixed-size binary chunks (default 1 MiB) with optional retries.
pub fn upload_chunked(
    host_port: &str,
    name: &str,
    data: &[u8],
    expected_sha256: &str,
    chunk_size: usize,
    token: Option<&str>,
    timeout: Duration,
) -> Result<(), String> {
    upload_chunked_retry(host_port, name, data, expected_sha256, chunk_size, token, timeout, 0)
}

pub fn upload_chunked_retry(
    host_port: &str,
    name: &str,
    data: &[u8],
    expected_sha256: &str,
    chunk_size: usize,
    token: Option<&str>,
    timeout: Duration,
    retries: u32,
) -> Result<(), String> {
    let step = chunk_size.max(1024);
    let total = data.len();
    if total == 0 {
        let path = format!("/upload?name={name}&offset=0&final=1&sha256={expected_sha256}");
        let r = request_raw_retry(host_port, "POST", &path, "application/octet-stream", &[], token, timeout, retries)?;
        if r.status != 200 {
            return Err(format!("upload '{name}' failed (HTTP {}): {}", r.status, r.body));
        }
        return Ok(());
    }

    let mut offset = 0usize;
    while offset < total {
        let end = (offset + step).min(total);
        let is_final = if end == total { 1 } else { 0 };
        let path = if is_final == 1 {
            format!("/upload?name={name}&offset={offset}&final=1&sha256={expected_sha256}")
        } else {
            format!("/upload?name={name}&offset={offset}&final=0")
        };
        let r = request_raw_retry(
            host_port,
            "POST",
            &path,
            "application/octet-stream",
            &data[offset..end],
            token,
            timeout,
            retries,
        )?;
        if r.status != 200 {
            return Err(format!(
                "upload '{name}' chunk offset={offset} failed (HTTP {}): {}",
                r.status, r.body
            ));
        }
        offset = end;
    }
    Ok(())
}
