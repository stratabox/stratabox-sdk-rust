use super::{parse_ws_endpoint, PtyConnectOptions, PtyEvent};
use crate::constants::{DEFAULT_EXEC_TIMEOUT, MAX_RPC_FRAME_BYTES};
use crate::encoding::{
    encode_b64, encode_path_segment, encode_query_param, encode_url_safe_b64_no_pad, ws_accept_key,
};
use crate::error::{ErrorCode, Result, StrataBoxError};
use rand::RngCore;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;
use tokio::sync::Mutex;

const MAX_HANDSHAKE_BYTES: usize = 65_536;
const OP_CONTINUATION: u8 = 0x0;
const OP_TEXT: u8 = 0x1;
const OP_BINARY: u8 = 0x2;
const OP_CLOSE: u8 = 0x8;
const OP_PING: u8 = 0x9;
const OP_PONG: u8 = 0xA;

#[derive(Debug)]
struct WsWriter {
    stream: OwnedWriteHalf,
    close_sent: bool,
}

impl WsWriter {
    async fn send_frame(
        &mut self,
        opcode: u8,
        payload: &[u8],
        edge_id: Option<&str>,
    ) -> Result<()> {
        let len = payload.len();
        let mut frame = Vec::with_capacity(14 + len);
        frame.push(0x80 | (opcode & 0x0F));
        if len < 126 {
            frame.push(0x80 | (len as u8));
        } else if len <= 65_535 {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(len as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(len as u64).to_be_bytes());
        }

        let mut mask = [0u8; 4];
        rand::thread_rng().fill_bytes(&mut mask);
        frame.extend_from_slice(&mask);
        for (i, &b) in payload.iter().enumerate() {
            frame.push(b ^ mask[i & 3]);
        }

        self.stream.write_all(&frame).await.map_err(|e| {
            StrataBoxError::transport(
                format!("WebSocket PTY write failed: {e}"),
                edge_id.map(str::to_string),
                Some(Box::new(e)),
            )
        })?;
        self.stream.flush().await.map_err(|e| {
            StrataBoxError::transport(
                format!("WebSocket PTY flush failed: {e}"),
                edge_id.map(str::to_string),
                Some(Box::new(e)),
            )
        })
    }
}

/// Live full-duplex WebSocket PTY session (`GET /v1/sandboxes/{id}/pty`).
#[derive(Debug)]
pub struct PtySession {
    sandbox_id: String,
    edge_id: Option<String>,
    reader: OwnedReadHalf,
    writer: Mutex<WsWriter>,
    rx_buf: Vec<u8>,
    rx_pos: usize,
    frag_opcode: Option<u8>,
    frag_buf: Vec<u8>,
    exit_code: Option<i32>,
    done: bool,
}

impl PtySession {
    pub(crate) async fn connect(
        endpoint: &str,
        token: Option<&str>,
        sandbox_id: &str,
        opts: PtyConnectOptions,
        default_edge_id: Option<&str>,
    ) -> Result<Self> {
        let clean_id = sandbox_id.trim();
        if clean_id.is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "sandbox_id must not be empty",
            ));
        }
        if opts.cols == 0 {
            return Err(StrataBoxError::invalid_argument(
                "cols must be in 1..=65535, got 0",
            ));
        }
        if opts.rows == 0 {
            return Err(StrataBoxError::invalid_argument(
                "rows must be in 1..=65535, got 0",
            ));
        }

        let (host, port, host_header, base_path) = parse_ws_endpoint(endpoint)?;
        let ws_path = format!(
            "{base_path}/v1/sandboxes/{}/pty",
            encode_path_segment(clean_id)
        );

        let mut query_parts = Vec::with_capacity(6);
        if let Some(ref cmd) = opts.cmd {
            query_parts.push(format!("cmd={}", encode_query_param(cmd)));
        }
        query_parts.push(format!("cols={}", opts.cols));
        query_parts.push(format!("rows={}", opts.rows));
        if let Some(ref cwd) = opts.cwd {
            query_parts.push(format!("cwd={}", encode_query_param(cwd)));
        }
        query_parts.push(format!("pty={}", if opts.pty { "true" } else { "false" }));
        if let Some(ref user) = opts.user {
            query_parts.push(format!("user={}", encode_query_param(user)));
        }
        if !opts.env.is_empty() {
            let raw_env = serde_json::to_vec(&opts.env).map_err(|e| {
                StrataBoxError::internal(format!("failed serializing PTY env map: {e}"))
            })?;
            query_parts.push(format!(
                "env_b64={}",
                encode_query_param(&encode_url_safe_b64_no_pad(&raw_env))
            ));
        }
        let target = format!("{ws_path}?{}", query_parts.join("&"));

        let mut nonce = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut nonce);
        let sec_key = encode_b64(&nonce);
        let expected_accept = ws_accept_key(&sec_key);

        let timeout_dur = if opts.connect_timeout.is_zero() {
            DEFAULT_EXEC_TIMEOUT
        } else {
            opts.connect_timeout
        };

        let mut stream = match tokio::time::timeout(
            timeout_dur,
            TcpStream::connect((host.as_str(), port)),
        )
        .await
        {
            Ok(Ok(s)) => s,
            Ok(Err(err)) => {
                return Err(StrataBoxError::transport(
                    format!("GET {ws_path} connection failed: {err}"),
                    default_edge_id.map(str::to_string),
                    Some(Box::new(err)),
                ));
            }
            Err(_) => {
                return Err(StrataBoxError::transport_timeout(
                    format!("GET {ws_path} timed out connecting to {host}:{port}"),
                    default_edge_id.map(str::to_string),
                    None,
                ));
            }
        };
        let _ = stream.set_nodelay(true);

        let mut req_head = format!(
            "GET {target} HTTP/1.1\r\n\
             Host: {host_header}\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Key: {sec_key}\r\n\
             Sec-WebSocket-Version: 13\r\n"
        );
        if let Some(tok) = token.filter(|t| !t.is_empty()) {
            req_head.push_str(&format!("Authorization: Bearer {tok}\r\n"));
        }
        req_head.push_str("\r\n");

        match tokio::time::timeout(timeout_dur, async {
            stream.write_all(req_head.as_bytes()).await?;
            stream.flush().await
        })
        .await
        {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                return Err(StrataBoxError::transport(
                    format!("GET {ws_path} failed sending upgrade request: {err}"),
                    default_edge_id.map(str::to_string),
                    Some(Box::new(err)),
                ));
            }
            Err(_) => {
                return Err(StrataBoxError::transport_timeout(
                    format!("GET {ws_path} timed out sending upgrade request"),
                    default_edge_id.map(str::to_string),
                    None,
                ));
            }
        }

        let mut buf = Vec::with_capacity(1024);
        let mut tmp = [0u8; 2048];
        let header_end = loop {
            if buf.len() > MAX_HANDSHAKE_BYTES {
                return Err(StrataBoxError::transport(
                    "WebSocket upgrade response headers exceeded 64 KiB",
                    default_edge_id.map(str::to_string),
                    None,
                ));
            }
            let n = match tokio::time::timeout(timeout_dur, stream.read(&mut tmp)).await {
                Ok(Ok(0)) => {
                    return Err(StrataBoxError::transport(
                        "connection closed before completing WebSocket upgrade",
                        default_edge_id.map(str::to_string),
                        None,
                    ));
                }
                Ok(Ok(n)) => n,
                Ok(Err(err)) => {
                    return Err(StrataBoxError::transport(
                        format!("GET {ws_path} read failed during upgrade: {err}"),
                        default_edge_id.map(str::to_string),
                        Some(Box::new(err)),
                    ));
                }
                Err(_) => {
                    return Err(StrataBoxError::transport_timeout(
                        format!("GET {ws_path} timed out awaiting HTTP 101 upgrade"),
                        default_edge_id.map(str::to_string),
                        None,
                    ));
                }
            };
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };

        let header_str = String::from_utf8_lossy(&buf[..header_end - 4]);
        let mut lines = header_str.split("\r\n");
        let status_line = lines.next().unwrap_or("");
        let mut status_parts = status_line.split_whitespace();
        let http_ver = status_parts.next().unwrap_or("");
        let status_code = status_parts
            .next()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|_| http_ver.starts_with("HTTP/"))
            .ok_or_else(|| {
                StrataBoxError::transport(
                    format!("malformed HTTP upgrade status line: '{status_line}'"),
                    default_edge_id.map(str::to_string),
                    None,
                )
            })?;

        let mut headers = BTreeMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }

        let leftover = buf[header_end..].to_vec();
        if status_code != 101 {
            let mut body = leftover;
            if let Some(cl) = headers
                .get("content-length")
                .and_then(|v| v.parse::<usize>().ok())
            {
                if body.len() < cl {
                    let need = cl - body.len();
                    let mut tail = vec![0u8; need];
                    let _ =
                        tokio::time::timeout(Duration::from_secs(2), stream.read_exact(&mut tail))
                            .await;
                    body.extend_from_slice(&tail);
                }
            } else {
                let mut tail = [0u8; 4096];
                if let Ok(Ok(n)) =
                    tokio::time::timeout(Duration::from_millis(500), stream.read(&mut tail)).await
                {
                    body.extend_from_slice(&tail[..n]);
                }
            }
            if status_code >= 400 {
                return Err(StrataBoxError::from_wire(
                    status_code,
                    &body,
                    default_edge_id,
                ));
            }
            return Err(StrataBoxError::transport(
                format!("expected HTTP 101 Switching Protocols, got {status_code}"),
                default_edge_id.map(str::to_string),
                None,
            ));
        }

        let accept_hdr = headers
            .get("sec-websocket-accept")
            .map(String::as_str)
            .unwrap_or("");
        if accept_hdr != expected_accept {
            return Err(StrataBoxError::transport(
                "invalid Sec-WebSocket-Accept header in WebSocket upgrade",
                default_edge_id.map(str::to_string),
                None,
            ));
        }

        let (reader, writer) = stream.into_split();
        Ok(Self {
            sandbox_id: clean_id.to_string(),
            edge_id: default_edge_id.map(str::to_string),
            reader,
            writer: Mutex::new(WsWriter {
                stream: writer,
                close_sent: false,
            }),
            rx_buf: leftover,
            rx_pos: 0,
            frag_opcode: None,
            frag_buf: Vec::new(),
            exit_code: None,
            done: false,
        })
    }

    #[inline]
    pub fn sandbox_id(&self) -> &str {
        &self.sandbox_id
    }

    #[inline]
    pub const fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    pub async fn send_stdin(&self, data: impl AsRef<[u8]>) -> Result<()> {
        let mut guard = self.writer.lock().await;
        guard
            .send_frame(OP_BINARY, data.as_ref(), self.edge_id.as_deref())
            .await
    }

    pub async fn send(&self, data: impl AsRef<[u8]>) -> Result<()> {
        self.send_stdin(data).await
    }

    pub async fn resize(&self, cols: u16, rows: u16) -> Result<()> {
        if cols == 0 || rows == 0 {
            return Err(StrataBoxError::invalid_argument(format!(
                "cols and rows must be >= 1, got {cols}x{rows}"
            )));
        }
        let payload = serde_json::to_vec(&json!({
            "type": "resize",
            "cols": cols,
            "rows": rows,
        }))
        .map_err(|e| StrataBoxError::internal(format!("failed serializing resize frame: {e}")))?;
        let mut guard = self.writer.lock().await;
        guard
            .send_frame(OP_TEXT, &payload, self.edge_id.as_deref())
            .await
    }

    pub async fn send_signal(&self, signal: i32) -> Result<()> {
        if signal <= 0 {
            return Err(StrataBoxError::invalid_argument(format!(
                "signal must be > 0, got {signal}"
            )));
        }
        let payload = serde_json::to_vec(&json!({
            "type": "signal",
            "signal": signal,
        }))
        .map_err(|e| StrataBoxError::internal(format!("failed serializing signal frame: {e}")))?;
        let mut guard = self.writer.lock().await;
        guard
            .send_frame(OP_TEXT, &payload, self.edge_id.as_deref())
            .await
    }

    pub async fn send_eof(&self) -> Result<()> {
        let mut guard = self.writer.lock().await;
        guard
            .send_frame(OP_TEXT, br#"{"type":"eof"}"#, self.edge_id.as_deref())
            .await
    }

    pub async fn close(&mut self) -> Result<()> {
        self.done = true;
        let mut guard = self.writer.lock().await;
        if !guard.close_sent {
            guard.close_sent = true;
            let _ = guard
                .send_frame(OP_CLOSE, &[], self.edge_id.as_deref())
                .await;
        }
        let _ = guard.stream.shutdown().await;
        Ok(())
    }

    /// Buffer at least `need` unread bytes starting at `self.rx_pos` without advancing `self.rx_pos`.
    /// Because `self.rx_pos` only advances once a complete frame is buffered in memory, cancelling
    /// [`PtySession::next_event`] (for example via `tokio::time::timeout`) never corrupts framing.
    async fn ensure_buffered(&mut self, need: usize) -> std::io::Result<()> {
        while self.rx_buf.len().saturating_sub(self.rx_pos) < need {
            if self.rx_pos >= 4096 {
                self.rx_buf.drain(..self.rx_pos);
                self.rx_pos = 0;
            }
            let mut tmp = [0u8; 4096];
            let read_n = self.reader.read(&mut tmp).await?;
            if read_n == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "WebSocket stream closed",
                ));
            }
            self.rx_buf.extend_from_slice(&tmp[..read_n]);
        }
        Ok(())
    }

    fn consume_buffered_frame(
        &mut self,
        hdr_len: usize,
        payload_len: usize,
        mask: Option<[u8; 4]>,
    ) -> Vec<u8> {
        let payload_start = self.rx_pos + hdr_len;
        let frame_end = payload_start + payload_len;
        let mut payload = self.rx_buf[payload_start..frame_end].to_vec();
        if let Some(m) = mask {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= m[i & 3];
            }
        }
        self.rx_pos = frame_end;
        if self.rx_pos == self.rx_buf.len() {
            self.rx_buf.clear();
            self.rx_pos = 0;
        }
        payload
    }

    /// Receive the next [`PtyEvent`], returning `Ok(None)` once the PTY closes.
    pub async fn next_event(&mut self) -> Result<Option<PtyEvent>> {
        if self.done {
            return Ok(None);
        }

        loop {
            if let Err(err) = self.ensure_buffered(2).await {
                self.done = true;
                if err.kind() == std::io::ErrorKind::UnexpectedEof
                    && self.rx_buf.len() == self.rx_pos
                    && self.frag_opcode.is_none()
                {
                    return Ok(None);
                }
                return Err(StrataBoxError::transport(
                    format!("WebSocket PTY read error: {err}"),
                    self.edge_id.clone(),
                    Some(Box::new(err)),
                ));
            }

            let b0 = self.rx_buf[self.rx_pos];
            let b1 = self.rx_buf[self.rx_pos + 1];
            let fin = (b0 & 0x80) != 0;
            let opcode = b0 & 0x0F;
            let masked = (b1 & 0x80) != 0;
            let len_code = (b1 & 0x7F) as usize;
            let ext_bytes = match len_code {
                126 => 2,
                127 => 8,
                _ => 0,
            };
            let mask_bytes = if masked { 4 } else { 0 };
            let hdr_total = 2 + ext_bytes + mask_bytes;

            self.ensure_buffered(hdr_total).await.map_err(|e| {
                self.done = true;
                StrataBoxError::transport(
                    format!("WebSocket PTY header read error: {e}"),
                    self.edge_id.clone(),
                    Some(Box::new(e)),
                )
            })?;

            let raw_len: u64 = match len_code {
                126 => {
                    let p = self.rx_pos + 2;
                    u16::from_be_bytes([self.rx_buf[p], self.rx_buf[p + 1]]) as u64
                }
                127 => {
                    let p = self.rx_pos + 2;
                    u64::from_be_bytes([
                        self.rx_buf[p],
                        self.rx_buf[p + 1],
                        self.rx_buf[p + 2],
                        self.rx_buf[p + 3],
                        self.rx_buf[p + 4],
                        self.rx_buf[p + 5],
                        self.rx_buf[p + 6],
                        self.rx_buf[p + 7],
                    ])
                }
                n => n as u64,
            };

            if raw_len > MAX_RPC_FRAME_BYTES as u64 {
                self.done = true;
                return Err(StrataBoxError::transport(
                    format!(
                        "WebSocket PTY frame length {raw_len} exceeds {MAX_RPC_FRAME_BYTES} byte limit"
                    ),
                    self.edge_id.clone(),
                    None,
                ));
            }
            let payload_len = raw_len as usize;
            let mask = if masked {
                let mp = self.rx_pos + 2 + ext_bytes;
                Some([
                    self.rx_buf[mp],
                    self.rx_buf[mp + 1],
                    self.rx_buf[mp + 2],
                    self.rx_buf[mp + 3],
                ])
            } else {
                None
            };

            self.ensure_buffered(hdr_total + payload_len)
                .await
                .map_err(|e| {
                    self.done = true;
                    StrataBoxError::transport(
                        format!("WebSocket PTY payload read error: {e}"),
                        self.edge_id.clone(),
                        Some(Box::new(e)),
                    )
                })?;

            let payload = self.consume_buffered_frame(hdr_total, payload_len, mask);

            match opcode {
                OP_PING => {
                    let mut guard = self.writer.lock().await;
                    let _ = guard
                        .send_frame(OP_PONG, &payload, self.edge_id.as_deref())
                        .await;
                    continue;
                }
                OP_PONG => continue,
                OP_CLOSE => {
                    self.done = true;
                    let mut guard = self.writer.lock().await;
                    if !guard.close_sent {
                        guard.close_sent = true;
                        let _ = guard
                            .send_frame(OP_CLOSE, &[], self.edge_id.as_deref())
                            .await;
                    }
                    return Ok(None);
                }
                _ => {}
            }

            let (msg_opcode, msg_bytes) = if opcode == OP_BINARY || opcode == OP_TEXT {
                if self.frag_opcode.is_some() {
                    self.done = true;
                    return Err(StrataBoxError::transport(
                        "interleaved WebSocket data frame before fragmented message completed",
                        self.edge_id.clone(),
                        None,
                    ));
                }
                if fin {
                    (opcode, payload)
                } else {
                    self.frag_opcode = Some(opcode);
                    self.frag_buf = payload;
                    continue;
                }
            } else if opcode == OP_CONTINUATION {
                let Some(init_op) = self.frag_opcode else {
                    self.done = true;
                    return Err(StrataBoxError::transport(
                        "unexpected WebSocket continuation frame without initial frame",
                        self.edge_id.clone(),
                        None,
                    ));
                };
                if self.frag_buf.len().saturating_add(payload.len()) > MAX_RPC_FRAME_BYTES {
                    self.done = true;
                    return Err(StrataBoxError::transport(
                        format!(
                            "fragmented WebSocket PTY message exceeds {MAX_RPC_FRAME_BYTES} byte limit"
                        ),
                        self.edge_id.clone(),
                        None,
                    ));
                }
                self.frag_buf.extend_from_slice(&payload);
                if !fin {
                    continue;
                }
                self.frag_opcode = None;
                (init_op, std::mem::take(&mut self.frag_buf))
            } else {
                continue;
            };

            if msg_opcode == OP_BINARY {
                if !msg_bytes.is_empty() {
                    return Ok(Some(PtyEvent::Output(msg_bytes)));
                }
            } else if msg_opcode == OP_TEXT {
                if let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&msg_bytes) {
                    match doc.get("type").and_then(|v| v.as_str()) {
                        Some("exit") => {
                            let code =
                                doc.get("exit_code").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                            self.exit_code = Some(code);
                            self.done = true;
                            let mut guard = self.writer.lock().await;
                            if !guard.close_sent {
                                guard.close_sent = true;
                                let _ = guard
                                    .send_frame(OP_CLOSE, &[], self.edge_id.as_deref())
                                    .await;
                            }
                            return Ok(Some(PtyEvent::Exit { exit_code: code }));
                        }
                        Some("error") => {
                            self.done = true;
                            let msg = doc
                                .get("message")
                                .and_then(|v| v.as_str())
                                .unwrap_or("remote PTY error");
                            return Err(StrataBoxError::from_code(
                                ErrorCode::SandboxFailed,
                                msg,
                                Some(502),
                                self.edge_id.clone(),
                                None,
                            ));
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}
