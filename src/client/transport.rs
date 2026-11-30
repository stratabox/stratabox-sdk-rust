use super::StrataBoxClient;
use crate::constants::{
    DEFAULT_TIMEOUT_GRACE, HEADER_AUTO_RESUMED, HEADER_AUTO_RESUME_MS, HEADER_PLACEMENT_RETRIES,
    ROUTE_FNCALL_INVOKE, ROUTE_SANDBOXES,
};
use crate::error::{Result, StrataBoxError};
use rand::Rng;
use reqwest::header::{self, HeaderMap};
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::sync::atomic::Ordering;
use std::time::Duration;

/// Per-request client retry count and server diagnostic headers captured on an HTTP response.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RequestTelemetry {
    pub retry_count: u32,
    pub placement_retries: Option<u32>,
    pub auto_resumed: Option<bool>,
    pub auto_resume_ms: Option<u64>,
}

impl RequestTelemetry {
    pub(crate) fn from_headers(headers: &HeaderMap, retry_count: u32) -> Self {
        let placement_retries = headers
            .get(HEADER_PLACEMENT_RETRIES)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .and_then(|s| s.parse::<u32>().ok());
        let auto_resumed = headers
            .get(HEADER_AUTO_RESUMED)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .and_then(|s| match s.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Some(true),
                "false" | "0" | "no" => Some(false),
                _ => None,
            });
        let auto_resume_ms = headers
            .get(HEADER_AUTO_RESUME_MS)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .and_then(|s| s.parse::<u64>().ok());
        Self {
            retry_count,
            placement_retries,
            auto_resumed,
            auto_resume_ms,
        }
    }
}

/// Request options passed internally to the retryable HTTP transport layer.
#[derive(Debug, Default)]
pub(crate) struct RequestOpts<'a> {
    pub timeout: Option<Duration>,
    pub add_timeout_grace: bool,
    pub default_edge_id: Option<&'a str>,
    pub idempotent_hint: bool,
}

impl StrataBoxClient {
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{}", self.inner.endpoint, path)
    }

    pub(crate) fn compute_backoff_delay(
        &self,
        attempt: usize,
        retry_after_header: Option<&str>,
    ) -> Duration {
        if let Some(raw) = retry_after_header.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(secs) = raw.parse::<f64>() {
                if secs.is_finite() && secs >= 0.0 {
                    return Duration::from_secs_f64(secs);
                }
            }
        }
        let shift = attempt.min(30) as u32;
        let factor = 1u32 << shift;
        let exp = self.inner.retry_base_delay.saturating_mul(factor);
        let cap = exp.min(self.inner.retry_max_delay);
        let jitter: f64 = 0.5 + 0.5 * rand::thread_rng().gen::<f64>();
        Duration::from_secs_f64(cap.as_secs_f64() * jitter)
    }

    fn is_transport_retryable(method: &Method, path: &str, idempotent_hint: bool) -> bool {
        if matches!(
            *method,
            Method::GET | Method::HEAD | Method::OPTIONS | Method::PUT | Method::DELETE
        ) {
            return true;
        }
        if path == ROUTE_SANDBOXES || path == ROUTE_FNCALL_INVOKE {
            return true;
        }
        if path.ends_with("/pause") || path.ends_with("/resume") {
            return true;
        }
        idempotent_hint
    }

    pub(super) async fn send_raw(
        &self,
        method: Method,
        path: &str,
        query: Option<&[(String, String)]>,
        json_bytes: Option<Vec<u8>>,
        opts: RequestOpts<'_>,
    ) -> Result<(u16, Vec<u8>, RequestTelemetry)> {
        let url = self.url(path);
        let effective_timeout = opts.timeout.map(|t| {
            if opts.add_timeout_grace {
                t.saturating_add(DEFAULT_TIMEOUT_GRACE)
            } else {
                t
            }
        });
        let can_retry_transport = Self::is_transport_retryable(&method, path, opts.idempotent_hint);
        let max_retries = self.inner.max_retries;

        for attempt in 0..=max_retries {
            let mut req = self.inner.http.request(method.clone(), &url);
            if let Some(ref auth) = self.inner.auth_header {
                req = req.header(header::AUTHORIZATION, auth.clone());
            }
            req = req.header(header::ACCEPT, "application/json");
            if let Some(q) = query {
                if !q.is_empty() {
                    req = req.query(q);
                }
            }
            if let Some(ref body) = json_bytes {
                req = req
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(body.clone());
            }
            if let Some(t) = effective_timeout {
                req = req.timeout(t);
            }

            let retry_count = attempt.min(u32::MAX as usize) as u32;
            let resp = match req.send().await {
                Ok(r) => r,
                Err(err) => {
                    if err.is_timeout() {
                        self.inner
                            .last_retry_count
                            .store(retry_count, Ordering::Relaxed);
                        return Err(StrataBoxError::transport_timeout(
                            format!("{method} {path} timed out: {err}"),
                            opts.default_edge_id.map(str::to_string),
                            Some(Box::new(err)),
                        ));
                    }
                    if err.is_connect() && can_retry_transport && attempt < max_retries {
                        let delay = self.compute_backoff_delay(attempt, None);
                        tokio::time::sleep(delay).await;
                        continue;
                    }
                    self.inner
                        .last_retry_count
                        .store(retry_count, Ordering::Relaxed);
                    return Err(StrataBoxError::transport(
                        format!("{method} {path} transport error: {err}"),
                        opts.default_edge_id.map(str::to_string),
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

            if self.inner.retry_statuses.contains(&status) && attempt < max_retries {
                let delay = self.compute_backoff_delay(attempt, retry_after.as_deref());
                drop(resp);
                tokio::time::sleep(delay).await;
                continue;
            }

            let telemetry = RequestTelemetry::from_headers(resp.headers(), retry_count);
            self.inner
                .last_retry_count
                .store(retry_count, Ordering::Relaxed);

            let bytes = match resp.bytes().await {
                Ok(b) => b.to_vec(),
                Err(err) => {
                    if err.is_timeout() {
                        return Err(StrataBoxError::transport_timeout(
                            format!("{method} {path} timed out reading body: {err}"),
                            opts.default_edge_id.map(str::to_string),
                            Some(Box::new(err)),
                        ));
                    }
                    return Err(StrataBoxError::transport(
                        format!("{method} {path} error reading response body: {err}"),
                        opts.default_edge_id.map(str::to_string),
                        Some(Box::new(err)),
                    ));
                }
            };

            if status >= 400 {
                return Err(StrataBoxError::from_wire(
                    status,
                    &bytes,
                    opts.default_edge_id,
                ));
            }

            return Ok((status, bytes, telemetry));
        }

        Err(StrataBoxError::internal(format!(
            "{method} {path} exhausted retry loop unexpectedly"
        )))
    }

    pub(crate) async fn request_json_with_meta<Req, Resp>(
        &self,
        method: Method,
        path: &str,
        query: Option<&[(String, String)]>,
        body: Option<&Req>,
        opts: RequestOpts<'_>,
    ) -> Result<(Resp, RequestTelemetry)>
    where
        Req: Serialize + ?Sized,
        Resp: DeserializeOwned,
    {
        let json_bytes = match body {
            Some(payload) => Some(serde_json::to_vec(payload).map_err(|e| {
                StrataBoxError::invalid_argument(format!("failed serializing request JSON: {e}"))
            })?),
            None => None,
        };
        let default_edge = opts.default_edge_id.map(str::to_string);
        let (_status, bytes, meta) = self.send_raw(method, path, query, json_bytes, opts).await?;
        let slice = if bytes.is_empty() {
            b"{}".as_slice()
        } else {
            bytes.as_slice()
        };
        let decoded = serde_json::from_slice(slice).map_err(|e| {
            StrataBoxError::from_code(
                crate::error::ErrorCode::Internal,
                format!("failed decoding JSON response from {path}: {e}"),
                Some(500),
                default_edge,
                None,
            )
        })?;
        Ok((decoded, meta))
    }

    pub(crate) async fn request_no_body_with_meta<Resp>(
        &self,
        method: Method,
        path: &str,
        query: Option<&[(String, String)]>,
        opts: RequestOpts<'_>,
    ) -> Result<(Resp, RequestTelemetry)>
    where
        Resp: DeserializeOwned,
    {
        self.request_json_with_meta::<serde_json::Value, Resp>(method, path, query, None, opts)
            .await
    }

    pub(crate) async fn request_json<Req, Resp>(
        &self,
        method: Method,
        path: &str,
        query: Option<&[(String, String)]>,
        body: Option<&Req>,
        opts: RequestOpts<'_>,
    ) -> Result<Resp>
    where
        Req: Serialize + ?Sized,
        Resp: DeserializeOwned,
    {
        let (resp, _meta) = self
            .request_json_with_meta(method, path, query, body, opts)
            .await?;
        Ok(resp)
    }

    pub(crate) async fn request_no_body<Resp>(
        &self,
        method: Method,
        path: &str,
        query: Option<&[(String, String)]>,
        opts: RequestOpts<'_>,
    ) -> Result<Resp>
    where
        Resp: DeserializeOwned,
    {
        let (resp, _meta) = self
            .request_no_body_with_meta(method, path, query, opts)
            .await?;
        Ok(resp)
    }
}
