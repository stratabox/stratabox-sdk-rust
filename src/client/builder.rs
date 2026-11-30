use super::{ClientInner, StrataBoxClient};
use crate::constants::{
    DEFAULT_CLIENT_TIMEOUT, DEFAULT_MAX_RETRIES, DEFAULT_POOL_MAX_IDLE_PER_HOST,
    DEFAULT_RETRY_BASE_DELAY, DEFAULT_RETRY_MAX_DELAY, DEFAULT_RETRY_STATUSES,
    DEFAULT_STRATABOX_ENDPOINT, DEFAULT_STRATABOX_TOKEN, ENV_STRATABOX_ENDPOINT,
    ENV_STRATABOX_PREVIEW_DOMAIN, ENV_STRATABOX_TOKEN,
};
use crate::error::{Result, StrataBoxError};
use reqwest::header::{self, HeaderMap, HeaderValue};
use std::sync::atomic::AtomicU32;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone)]
enum TokenOption {
    Auto,
    Explicit(String),
    Disabled,
}

fn resolve_endpoint(explicit: Option<&str>) -> String {
    if let Some(raw) = explicit {
        let cleaned = raw.trim().trim_end_matches('/');
        if !cleaned.is_empty() {
            return cleaned.to_string();
        }
    }
    if let Ok(env_val) = std::env::var(ENV_STRATABOX_ENDPOINT) {
        let cleaned = env_val.trim().trim_end_matches('/');
        if !cleaned.is_empty() {
            return cleaned.to_string();
        }
    }
    DEFAULT_STRATABOX_ENDPOINT.to_string()
}

fn resolve_token(opt: &TokenOption) -> Option<String> {
    match opt {
        TokenOption::Disabled => None,
        TokenOption::Explicit(raw) => {
            let cleaned = raw.trim();
            if cleaned.is_empty() {
                None
            } else {
                Some(cleaned.to_string())
            }
        }
        TokenOption::Auto => {
            if let Ok(env_val) = std::env::var(ENV_STRATABOX_TOKEN) {
                let cleaned = env_val.trim();
                if !cleaned.is_empty() {
                    return Some(cleaned.to_string());
                }
            }
            Some(DEFAULT_STRATABOX_TOKEN.to_string())
        }
    }
}

fn resolve_preview_domain(explicit: Option<&str>) -> Option<String> {
    if let Some(raw) = explicit {
        let cleaned = raw.trim();
        return if cleaned.is_empty() {
            None
        } else {
            Some(cleaned.to_string())
        };
    }
    if let Ok(env_val) = std::env::var(ENV_STRATABOX_PREVIEW_DOMAIN) {
        let cleaned = env_val.trim();
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }
    None
}

/// Builder for [`StrataBoxClient`].
///
/// Default settings:
/// - `endpoint`: explicit > `STRATABOX_ENDPOINT` > `"http://127.0.0.1:18080"`
/// - `token`: explicit > `STRATABOX_TOKEN` > `"stratabox-root-token"` (`.token("")` or `.without_auth()` disables `Authorization`)
/// - `timeout`: `60s`
/// - `max_retries`: `4`
/// - `retry_base_delay`: `50ms`, `retry_max_delay`: `2s` (equal-jitter exponential backoff + `Retry-After`)
/// - `retry_statuses`: `[429, 503]`
/// - `pool_max_idle_per_host`: `256`
/// - `no_proxy()` enabled by default so cluster-local traffic bypasses host `HTTP_PROXY` settings.
#[derive(Debug, Clone)]
pub struct StrataBoxClientBuilder {
    endpoint: Option<String>,
    token: TokenOption,
    preview_domain: Option<String>,
    timeout: Duration,
    max_retries: usize,
    retry_base_delay: Duration,
    retry_max_delay: Duration,
    retry_statuses: Vec<u16>,
    pool_max_idle_per_host: usize,
    use_system_proxy: bool,
    custom_http: Option<reqwest::Client>,
}

impl Default for StrataBoxClientBuilder {
    fn default() -> Self {
        Self::from_env()
    }
}

impl StrataBoxClientBuilder {
    /// Initialize builder using `STRATABOX_ENDPOINT` and `STRATABOX_TOKEN` with local defaults.
    pub fn from_env() -> Self {
        Self {
            endpoint: None,
            token: TokenOption::Auto,
            preview_domain: None,
            timeout: DEFAULT_CLIENT_TIMEOUT,
            max_retries: DEFAULT_MAX_RETRIES,
            retry_base_delay: DEFAULT_RETRY_BASE_DELAY,
            retry_max_delay: DEFAULT_RETRY_MAX_DELAY,
            retry_statuses: DEFAULT_RETRY_STATUSES.to_vec(),
            pool_max_idle_per_host: DEFAULT_POOL_MAX_IDLE_PER_HOST,
            use_system_proxy: false,
            custom_http: None,
        }
    }

    /// Initialize builder targeting `endpoint` (e.g. `"http://127.0.0.1:18080"`).
    ///
    /// If `endpoint` is empty or whitespace-only, falls back to `STRATABOX_ENDPOINT` and then
    /// [`DEFAULT_STRATABOX_ENDPOINT`].
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self::from_env().endpoint(endpoint)
    }

    /// Override the control-plane endpoint URL.
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// Set the `Authorization: Bearer <token>` credential.
    ///
    /// Passing an empty string disables sending an `Authorization` header.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = TokenOption::Explicit(token.into());
        self
    }

    /// Disable sending an `Authorization` header.
    pub fn without_auth(mut self) -> Self {
        self.token = TokenOption::Disabled;
        self
    }

    /// Set the default wildcard base domain used by [`crate::Sandbox::preview_url`]
    /// (for example `"sandbox.yourdomain.com"`).
    pub fn preview_domain(mut self, domain: impl Into<String>) -> Self {
        self.preview_domain = Some(domain.into());
        self
    }

    /// Set the default per-request HTTP timeout (default: `60s`).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Set the maximum retry count on transient statuses/connect failures (default: `4`).
    pub fn max_retries(mut self, max_retries: usize) -> Self {
        self.max_retries = max_retries;
        self
    }

    /// Set the exponential backoff base delay (default: `50ms`).
    pub fn retry_base_delay(mut self, delay: Duration) -> Self {
        self.retry_base_delay = delay;
        self
    }

    /// Set the exponential backoff maximum cap (default: `2s`).
    pub fn retry_max_delay(mut self, delay: Duration) -> Self {
        self.retry_max_delay = delay;
        self
    }

    /// Override the HTTP status codes retried with backoff (default: `[429, 503]`).
    pub fn retry_statuses<I>(mut self, statuses: I) -> Self
    where
        I: IntoIterator<Item = u16>,
    {
        self.retry_statuses = statuses.into_iter().collect();
        self
    }

    /// Set the maximum idle keep-alive connections kept per host (default: `256`).
    pub fn pool_max_idle_per_host(mut self, max_idle: usize) -> Self {
        self.pool_max_idle_per_host = max_idle;
        self
    }

    /// Enable reading system proxy environment variables (`HTTP_PROXY` / `HTTPS_PROXY`).
    pub fn use_system_proxy(mut self, enabled: bool) -> Self {
        self.use_system_proxy = enabled;
        self
    }

    /// Supply a pre-configured `reqwest::Client`.
    pub fn http_client(mut self, client: reqwest::Client) -> Self {
        self.custom_http = Some(client);
        self
    }

    /// Validate configuration and construct a [`StrataBoxClient`].
    pub fn build(self) -> Result<StrataBoxClient> {
        let endpoint = resolve_endpoint(self.endpoint.as_deref());
        let resolved_token = resolve_token(&self.token);
        let preview_domain = resolve_preview_domain(self.preview_domain.as_deref());

        let mut default_headers = HeaderMap::new();
        default_headers.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        let auth_header = match resolved_token {
            Some(ref tok) => {
                let val = HeaderValue::from_str(&format!("Bearer {tok}")).map_err(|e| {
                    StrataBoxError::invalid_argument(format!(
                        "invalid bearer token header value: {e}"
                    ))
                })?;
                default_headers.insert(header::AUTHORIZATION, val.clone());
                Some(val)
            }
            None => None,
        };

        let http = match self.custom_http {
            Some(c) => c,
            None => {
                let mut builder = reqwest::Client::builder()
                    .timeout(self.timeout)
                    .pool_max_idle_per_host(self.pool_max_idle_per_host)
                    .default_headers(default_headers);
                if !self.use_system_proxy {
                    builder = builder.no_proxy();
                }
                builder.build().map_err(|e| {
                    StrataBoxError::internal(format!("failed constructing HTTP client: {e}"))
                })?
            }
        };

        Ok(StrataBoxClient {
            inner: Arc::new(ClientInner {
                endpoint,
                token: resolved_token,
                preview_domain,
                auth_header,
                http,
                max_retries: self.max_retries,
                retry_base_delay: self.retry_base_delay,
                retry_max_delay: self.retry_max_delay,
                retry_statuses: self.retry_statuses,
                last_retry_count: AtomicU32::new(0),
            }),
        })
    }
}
