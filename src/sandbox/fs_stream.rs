use super::Sandbox;
use crate::client::{RequestOpts, RequestTelemetry};
use crate::constants::{DEFAULT_TIMEOUT_GRACE, HEADER_TRANSFER_TICKET};
use crate::encoding::encode_path_segment;
use crate::error::{Result, StrataBoxError};
use crate::models::{
    FileWriteResponse, RawFileDownloadOptions, RawFileUploadOptions, TransferTicketResponse,
    TransferTicketScope,
};
use bytes::Bytes;
use futures_core::Stream;
use reqwest::header;
use reqwest::Method;
use std::fmt;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncWriteExt;

const TICKET_REFRESH_SKEW_MS: u64 = 5_000;

struct ReqwestByteStream<S> {
    stream: Pin<Box<S>>,
    edge_id: Option<String>,
    label: String,
}

impl<S> Stream for ReqwestByteStream<S>
where
    S: Stream<Item = reqwest::Result<Bytes>> + Send + 'static,
{
    type Item = Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.stream.as_mut().poll_next(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Ready(Some(Ok(chunk))) => Poll::Ready(Some(Ok(chunk))),
            Poll::Ready(Some(Err(err))) => {
                let mapped = if err.is_timeout() {
                    StrataBoxError::transport_timeout(
                        format!("{} timed out while streaming body: {err}", self.label),
                        self.edge_id.clone(),
                        Some(Box::new(err)),
                    )
                } else {
                    StrataBoxError::transport(
                        format!("{} transport error while streaming body: {err}", self.label),
                        self.edge_id.clone(),
                        Some(Box::new(err)),
                    )
                };
                Poll::Ready(Some(Err(mapped)))
            }
        }
    }
}

/// Zero-copy async byte stream returned by [`Sandbox::download_file_stream`] and
/// [`Sandbox::download_tar_stream`].
///
/// Implements [`futures_core::Stream`] (`Item = Result<Bytes>`) and provides inherent
/// [`ByteStream::next_chunk`], [`ByteStream::collect_bytes`], and [`ByteStream::write_to_path`]
/// helpers so callers do not need to depend on `futures-util`.
pub struct ByteStream {
    inner: Pin<Box<dyn Stream<Item = Result<Bytes>> + Send>>,
}

impl fmt::Debug for ByteStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ByteStream").finish_non_exhaustive()
    }
}

impl Stream for ByteStream {
    type Item = Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}

impl ByteStream {
    pub(crate) fn new<S>(stream: S) -> Self
    where
        S: Stream<Item = Result<Bytes>> + Send + 'static,
    {
        Self {
            inner: Box::pin(stream),
        }
    }

    /// Read the next non-empty [`Bytes`] chunk from the stream, returning `Ok(None)` at EOF.
    pub async fn next_chunk(&mut self) -> Result<Option<Bytes>> {
        loop {
            let next = std::future::poll_fn(|cx| self.inner.as_mut().poll_next(cx)).await;
            match next {
                Some(Ok(chunk)) if chunk.is_empty() => continue,
                other => return other.transpose(),
            }
        }
    }

    /// Drain the entire stream into a contiguous `Vec<u8>`.
    pub async fn collect_bytes(mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        while let Some(chunk) = self.next_chunk().await? {
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    /// Stream all chunks directly into `local_path` on disk in O(1) memory, returning total bytes written.
    pub async fn write_to_path(mut self, local_path: impl AsRef<Path>) -> Result<u64> {
        let dst = local_path.as_ref();
        if let Some(parent) = dst.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await.map_err(|e| {
                    StrataBoxError::internal(format!(
                        "failed creating destination directory '{}': {e}",
                        parent.display()
                    ))
                })?;
            }
        }
        let mut file = tokio::fs::File::create(dst).await.map_err(|e| {
            StrataBoxError::internal(format!("failed creating '{}': {e}", dst.display()))
        })?;

        let mut total: u64 = 0;
        while let Some(chunk) = self.next_chunk().await? {
            file.write_all(&chunk).await.map_err(|e| {
                StrataBoxError::internal(format!("failed writing '{}': {e}", dst.display()))
            })?;
            total = total.saturating_add(chunk.len() as u64);
        }
        file.flush().await.map_err(|e| {
            StrataBoxError::internal(format!("failed flushing '{}': {e}", dst.display()))
        })?;
        Ok(total)
    }
}

fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

impl Sandbox {
    /// Mint a short-lived HMAC-SHA256 direct-edge transfer ticket (`POST /v1/sandboxes/{id}/transfer_ticket`).
    pub async fn create_transfer_ticket(&self) -> Result<TransferTicketResponse> {
        self.create_transfer_ticket_with_ttl(None).await
    }

    /// Mint a short-lived HMAC-SHA256 direct-edge transfer ticket with an optional TTL override.
    pub async fn create_transfer_ticket_with_ttl(
        &self,
        ttl_secs: Option<u64>,
    ) -> Result<TransferTicketResponse> {
        self.create_transfer_ticket_with_options(ttl_secs, TransferTicketScope::ReadWrite)
            .await
    }

    /// Mint a short-lived HMAC-SHA256 direct-edge transfer ticket with an explicit TTL and access scope.
    pub async fn create_transfer_ticket_with_options(
        &self,
        ttl_secs: Option<u64>,
        scope: TransferTicketScope,
    ) -> Result<TransferTicketResponse> {
        if ttl_secs == Some(0) {
            return Err(StrataBoxError::invalid_argument("ttl_secs must be >= 1"));
        }
        let route = self.sandbox_route("/transfer_ticket");
        let payload = match ttl_secs {
            Some(secs) => serde_json::json!({ "ttl_secs": secs, "scope": scope }),
            None => serde_json::json!({ "scope": scope }),
        };
        let ticket: TransferTicketResponse = self
            .client
            .request_json(
                Method::POST,
                &route,
                None,
                Some(&payload),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        if scope == TransferTicketScope::ReadWrite {
            self.cache
                .write()
                .expect("sandbox cache lock poisoned")
                .cached_ticket = Some(ticket.clone());
        }
        Ok(ticket)
    }

    async fn resolve_stream_endpoint(
        &self,
        control_suffix: &str,
        edge_suffix: &str,
        direct_edge: bool,
        explicit_ticket: Option<&TransferTicketResponse>,
    ) -> Result<(String, Option<String>)> {
        if let Some(t) = explicit_ticket {
            let base = t.edge_endpoint.trim_end_matches('/');
            let url = format!(
                "{base}/v1/edge/sandboxes/{}{edge_suffix}",
                encode_path_segment(&self.id)
            );
            return Ok((url, Some(t.ticket.clone())));
        }

        if direct_edge {
            let cached = {
                let guard = self.cache.read().expect("sandbox cache lock poisoned");
                guard.cached_ticket.clone()
            };
            let now_ms = current_epoch_ms();
            let ticket = match cached {
                Some(t) if !t.is_expired_at(now_ms, TICKET_REFRESH_SKEW_MS) => t,
                _ => self.create_transfer_ticket().await?,
            };
            let base = ticket.edge_endpoint.trim_end_matches('/');
            let url = format!(
                "{base}/v1/edge/sandboxes/{}{edge_suffix}",
                encode_path_segment(&self.id)
            );
            return Ok((url, Some(ticket.ticket)));
        }

        let control_path = self.sandbox_route(control_suffix);
        Ok((self.client.url(&control_path), None))
    }

    /// Stream raw binary file bytes directly into `path` (`PUT /v1/sandboxes/{id}/files/raw`).
    ///
    /// When `direct_edge` is `true`, obtains/reuses an HMAC transfer ticket and streams directly
    /// to `{edge_endpoint}/v1/edge/sandboxes/{id}/files/raw` with `x-stratabox-transfer-ticket`.
    pub async fn upload_file_stream<S, B, E>(
        &self,
        path: impl Into<String>,
        stream: S,
        mode: Option<u32>,
        create_parents: bool,
        direct_edge: bool,
    ) -> Result<FileWriteResponse>
    where
        S: Stream<Item = std::result::Result<B, E>> + Send + 'static,
        Bytes: From<B>,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let mut opts = RawFileUploadOptions::new()
            .with_create_parents(create_parents)
            .with_direct_edge(direct_edge);
        if let Some(m) = mode {
            opts = opts.with_mode(m);
        }
        self.upload_file_stream_with_options(path, stream, &opts)
            .await
    }

    /// Stream raw binary file bytes into `path` with full [`RawFileUploadOptions`].
    pub async fn upload_file_stream_with_options<S, B, E>(
        &self,
        path: impl Into<String>,
        stream: S,
        opts: &RawFileUploadOptions,
    ) -> Result<FileWriteResponse>
    where
        S: Stream<Item = std::result::Result<B, E>> + Send + 'static,
        Bytes: From<B>,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        let path = path.into();
        if path.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument("path must not be empty"));
        }

        let mut query = vec![
            ("path".to_string(), path),
            (
                "create_parents".to_string(),
                if opts.create_parents { "true" } else { "false" }.to_string(),
            ),
        ];
        if opts.append {
            query.push(("append".to_string(), "true".to_string()));
        }
        if let Some(m) = opts.mode {
            query.push(("mode".to_string(), m.to_string()));
        }

        let (url, ticket_hdr) = self
            .resolve_stream_endpoint(
                "/files/raw",
                "/files/raw",
                opts.direct_edge,
                opts.transfer_ticket.as_ref(),
            )
            .await?;

        let mut req = self
            .client
            .inner
            .http
            .put(&url)
            .query(&query)
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .body(reqwest::Body::wrap_stream(stream));
        if let Some(ref auth) = self.client.inner.auth_header {
            req = req.header(header::AUTHORIZATION, auth.clone());
        }
        if let Some(ref t) = ticket_hdr {
            req = req.header(HEADER_TRANSFER_TICKET, t);
        }
        if let Some(timeout) = opts.timeout {
            req = req.timeout(timeout.saturating_add(DEFAULT_TIMEOUT_GRACE));
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(err) => {
                self.client
                    .inner
                    .last_retry_count
                    .store(0, Ordering::Relaxed);
                if err.is_timeout() {
                    return Err(StrataBoxError::transport_timeout(
                        format!("PUT {url} timed out: {err}"),
                        Some(self.edge_id.clone()),
                        Some(Box::new(err)),
                    ));
                }
                return Err(StrataBoxError::transport(
                    format!("PUT {url} transport error: {err}"),
                    Some(self.edge_id.clone()),
                    Some(Box::new(err)),
                ));
            }
        };

        let status = resp.status().as_u16();
        let meta = RequestTelemetry::from_headers(resp.headers(), 0);
        self.client
            .inner
            .last_retry_count
            .store(0, Ordering::Relaxed);

        let bytes = match resp.bytes().await {
            Ok(b) => b.to_vec(),
            Err(err) => {
                if err.is_timeout() {
                    return Err(StrataBoxError::transport_timeout(
                        format!("PUT {url} timed out reading response body: {err}"),
                        Some(self.edge_id.clone()),
                        Some(Box::new(err)),
                    ));
                }
                return Err(StrataBoxError::transport(
                    format!("PUT {url} error reading response body: {err}"),
                    Some(self.edge_id.clone()),
                    Some(Box::new(err)),
                ));
            }
        };

        if status >= 400 {
            if status == 401 && opts.direct_edge && opts.transfer_ticket.is_none() {
                self.cache
                    .write()
                    .expect("sandbox cache lock poisoned")
                    .cached_ticket = None;
            }
            return Err(StrataBoxError::from_wire(
                status,
                &bytes,
                Some(&self.edge_id),
            ));
        }

        self.note_data_op_telemetry(meta);
        serde_json::from_slice(&bytes).map_err(|e| {
            StrataBoxError::internal(format!("failed decoding JSON response from {url}: {e}"))
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn open_binary_download_stream(
        &self,
        route_suffix: &str,
        path: String,
        offset: Option<u64>,
        max_bytes: Option<usize>,
        accept: &'static str,
        direct_edge: bool,
        explicit_ticket: Option<&TransferTicketResponse>,
        timeout: Option<Duration>,
    ) -> Result<ByteStream> {
        if path.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument("path must not be empty"));
        }

        let (url, ticket_hdr) = self
            .resolve_stream_endpoint(route_suffix, route_suffix, direct_edge, explicit_ticket)
            .await?;
        let mut query = vec![("path".to_string(), path)];
        if let Some(off) = offset {
            query.push(("offset".to_string(), off.to_string()));
        }
        if let Some(cap) = max_bytes {
            query.push(("max_bytes".to_string(), cap.to_string()));
        }
        let max_retries = self.client.inner.max_retries;

        for attempt in 0..=max_retries {
            let mut req = self
                .client
                .inner
                .http
                .get(&url)
                .query(&query)
                .header(header::ACCEPT, accept)
                .header(header::ACCEPT_ENCODING, "identity");
            if let Some(ref auth) = self.client.inner.auth_header {
                req = req.header(header::AUTHORIZATION, auth.clone());
            }
            if let Some(ref t) = ticket_hdr {
                req = req.header(HEADER_TRANSFER_TICKET, t);
            }
            if let Some(d) = timeout {
                req = req.timeout(d.saturating_add(DEFAULT_TIMEOUT_GRACE));
            }

            let retry_count = attempt.min(u32::MAX as usize) as u32;
            let resp = match req.send().await {
                Ok(r) => r,
                Err(err) => {
                    if err.is_timeout() {
                        self.client
                            .inner
                            .last_retry_count
                            .store(retry_count, Ordering::Relaxed);
                        return Err(StrataBoxError::transport_timeout(
                            format!("GET {url} timed out: {err}"),
                            Some(self.edge_id.clone()),
                            Some(Box::new(err)),
                        ));
                    }
                    if err.is_connect() && attempt < max_retries {
                        let delay = self.client.compute_backoff_delay(attempt, None);
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    self.client
                        .inner
                        .last_retry_count
                        .store(retry_count, Ordering::Relaxed);
                    return Err(StrataBoxError::transport(
                        format!("GET {url} transport error: {err}"),
                        Some(self.edge_id.clone()),
                        Some(Box::new(err)),
                    ));
                }
            };

            let status = resp.status().as_u16();
            let retry_after = resp
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);

            if self.client.inner.retry_statuses.contains(&status) && attempt < max_retries {
                let delay = self
                    .client
                    .compute_backoff_delay(attempt, retry_after.as_deref());
                drop(resp);
                tokio::time::sleep(delay).await;
                continue;
            }

            let meta = RequestTelemetry::from_headers(resp.headers(), retry_count);
            self.client
                .inner
                .last_retry_count
                .store(retry_count, Ordering::Relaxed);

            if status >= 400 {
                if status == 401 && direct_edge && explicit_ticket.is_none() {
                    self.cache
                        .write()
                        .expect("sandbox cache lock poisoned")
                        .cached_ticket = None;
                }
                let err_bytes = resp.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
                return Err(StrataBoxError::from_wire(
                    status,
                    &err_bytes,
                    Some(&self.edge_id),
                ));
            }

            self.note_data_op_telemetry(meta);
            let label = format!("GET {url}");
            return Ok(ByteStream::new(ReqwestByteStream {
                stream: Box::pin(resp.bytes_stream()),
                edge_id: Some(self.edge_id.clone()),
                label,
            }));
        }

        Err(StrataBoxError::internal(format!(
            "GET {url} exhausted retry loop unexpectedly"
        )))
    }

    /// Stream raw binary file bytes from `path` in O(1) memory (`GET /v1/sandboxes/{id}/files/raw`).
    ///
    /// When `direct_edge` is `true`, obtains/reuses an HMAC transfer ticket and streams directly
    /// from `{edge_endpoint}/v1/edge/sandboxes/{id}/files/raw` with `x-stratabox-transfer-ticket`.
    pub async fn download_file_stream(
        &self,
        path: impl Into<String>,
        direct_edge: bool,
    ) -> Result<ByteStream> {
        self.open_binary_download_stream(
            "/files/raw",
            path.into(),
            None,
            None,
            "application/octet-stream",
            direct_edge,
            None,
            None,
        )
        .await
    }

    /// Stream raw binary file bytes from `path` with full [`RawFileDownloadOptions`] (`offset`, `max_bytes`, `direct_edge`, `transfer_ticket`, `timeout`).
    pub async fn download_file_stream_with_options(
        &self,
        path: impl Into<String>,
        opts: &RawFileDownloadOptions,
    ) -> Result<ByteStream> {
        self.open_binary_download_stream(
            "/files/raw",
            path.into(),
            opts.offset,
            opts.max_bytes,
            "application/octet-stream",
            opts.direct_edge || opts.transfer_ticket.is_some(),
            opts.transfer_ticket.as_ref(),
            opts.timeout,
        )
        .await
    }

    /// Stream raw binary file bytes from `path` using an optional explicit [`TransferTicketResponse`] and timeout.
    pub async fn download_file_stream_with_ticket(
        &self,
        path: impl Into<String>,
        ticket: Option<&TransferTicketResponse>,
        timeout: Option<Duration>,
    ) -> Result<ByteStream> {
        self.open_binary_download_stream(
            "/files/raw",
            path.into(),
            None,
            None,
            "application/octet-stream",
            ticket.is_some(),
            ticket,
            timeout,
        )
        .await
    }

    /// Stream `path` directory as raw `.tar.gz` bytes in O(1) memory (`GET /v1/sandboxes/{id}/files/tar_stream`).
    ///
    /// When `direct_edge` is `true`, obtains/reuses an HMAC transfer ticket and streams directly
    /// from `{edge_endpoint}/v1/edge/sandboxes/{id}/files/tar_stream` with `x-stratabox-transfer-ticket`.
    pub async fn download_tar_stream(
        &self,
        path: impl Into<String>,
        direct_edge: bool,
    ) -> Result<ByteStream> {
        self.open_binary_download_stream(
            "/files/tar_stream",
            path.into(),
            None,
            None,
            "application/gzip",
            direct_edge,
            None,
            None,
        )
        .await
    }

    /// Stream `path` directory as raw `.tar.gz` bytes using an optional explicit [`TransferTicketResponse`] and timeout.
    pub async fn download_tar_stream_with_ticket(
        &self,
        path: impl Into<String>,
        ticket: Option<&TransferTicketResponse>,
        timeout: Option<Duration>,
    ) -> Result<ByteStream> {
        self.open_binary_download_stream(
            "/files/tar_stream",
            path.into(),
            None,
            None,
            "application/gzip",
            ticket.is_some(),
            ticket,
            timeout,
        )
        .await
    }
}
