//! Shared in-process HTTP/1.1 mock server and fixtures for integration tests.

#![allow(dead_code)]

use bytes::Bytes;
use futures_core::Stream;
use serde_json::{json, Value};
use std::collections::{BTreeMap, VecDeque};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
pub struct MockRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

impl MockRequest {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
}

#[derive(Debug, Clone)]
pub struct MockResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub delay: Option<Duration>,
}

impl MockResponse {
    pub fn json(status: u16, value: Value) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "application/json".into())],
            body: serde_json::to_vec(&value).unwrap(),
            delay: None,
        }
    }

    pub fn text(status: u16, text: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".into(), "text/plain".into())],
            body: text.into().into_bytes(),
            delay: None,
        }
    }

    pub fn with_header(mut self, k: impl Into<String>, v: impl Into<String>) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }

    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = Some(delay);
        self
    }
}

pub struct MockServer {
    pub endpoint: String,
    requests: Arc<Mutex<Vec<MockRequest>>>,
    _handle: tokio::task::JoinHandle<()>,
}

impl MockServer {
    pub async fn start<F>(handler: F) -> Self
    where
        F: Fn(MockRequest) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let endpoint = format!("http://{addr}");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let req_log = Arc::clone(&requests);
        let handler = Arc::new(handler);

        let handle = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let handler = Arc::clone(&handler);
                let req_log = Arc::clone(&req_log);
                tokio::spawn(async move {
                    if let Some(req) = read_http_request(&mut stream).await {
                        req_log.lock().unwrap().push(req.clone());
                        let is_head = req.method == "HEAD";
                        let resp = handler(req);
                        if let Some(d) = resp.delay {
                            tokio::time::sleep(d).await;
                        }
                        let _ = write_http_response(&mut stream, resp, is_head).await;
                    }
                });
            }
        });

        Self {
            endpoint,
            requests,
            _handle: handle,
        }
    }

    pub fn recorded(&self) -> Vec<MockRequest> {
        self.requests.lock().unwrap().clone()
    }
}

async fn read_chunked_body(stream: &mut tokio::net::TcpStream, initial: &[u8]) -> Option<Vec<u8>> {
    let mut raw = initial.to_vec();
    let mut decoded = Vec::new();
    let mut pos = 0usize;
    let mut tmp = [0u8; 4096];

    loop {
        let crlf_pos = loop {
            if let Some(rel) = raw[pos..].windows(2).position(|w| w == b"\r\n") {
                break pos + rel;
            }
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                return Some(decoded);
            }
            raw.extend_from_slice(&tmp[..n]);
        };

        let size_line = String::from_utf8_lossy(&raw[pos..crlf_pos]);
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let chunk_size = usize::from_str_radix(size_hex, 16).ok()?;
        pos = crlf_pos + 2;

        if chunk_size == 0 {
            return Some(decoded);
        }

        let needed = pos + chunk_size + 2;
        while raw.len() < needed {
            let n = stream.read(&mut tmp).await.ok()?;
            if n == 0 {
                break;
            }
            raw.extend_from_slice(&tmp[..n]);
        }
        let end = (pos + chunk_size).min(raw.len());
        decoded.extend_from_slice(&raw[pos..end]);
        pos = (end + 2).min(raw.len());
    }
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Option<MockRequest> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        let n = stream.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };

    let header_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header_str.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?;
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };

    let mut headers = BTreeMap::new();
    let mut content_length: usize = 0;
    let mut is_chunked = false;
    for line in lines {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            } else if key == "transfer-encoding" && val.to_ascii_lowercase().contains("chunked") {
                is_chunked = true;
            }
            headers.insert(key, val);
        }
    }

    let body = if is_chunked {
        read_chunked_body(stream, &buf[header_end..]).await?
    } else {
        let mut body = buf[header_end..].to_vec();
        while body.len() < content_length {
            let remaining = content_length - body.len();
            let mut chunk = vec![0u8; remaining.min(65536)];
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(content_length);
        body
    };

    Some(MockRequest {
        method,
        path,
        query,
        headers,
        body,
    })
}

async fn write_http_response(
    stream: &mut tokio::net::TcpStream,
    resp: MockResponse,
    is_head: bool,
) -> std::io::Result<()> {
    let reason = match resp.status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Unknown",
    };

    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n",
        resp.status,
        reason,
        resp.body.len()
    );
    for (k, v) in resp.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");

    stream.write_all(head.as_bytes()).await?;
    if !is_head && !resp.body.is_empty() {
        stream.write_all(&resp.body).await?;
    }
    stream.flush().await
}

pub fn sample_sandbox_json(id: &str, edge_id: &str, backend: &str, state: &str) -> Value {
    json!({
        "sandbox_id": id,
        "edge_id": edge_id,
        "backend": backend,
        "state": state,
        "project_id": "root",
        "task_id": "task-1",
        "qos_class": "BE",
        "memory_limit_mb": 4096,
        "cpu_cores_limit": 4,
        "ttl_running_stop": 300,
        "ttl_max_lifetime": 14400,
        "init_user": "root",
        "base_layer": "base:default",
        "workspace_layers": [],
        "toolkit_layers": [],
        "network_rules": {"pypi": true},
        "custom_network_allowlist": [],
        "created_at_ms": 1700000000000u64,
        "last_active_at_ms": 1700000001000u64,
        "idle_auto_pause_ms": 15000
    })
}

pub struct VecChunkStream {
    pub chunks: VecDeque<std::io::Result<Bytes>>,
}

impl Stream for VecChunkStream {
    type Item = std::io::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.chunks.pop_front())
    }
}
