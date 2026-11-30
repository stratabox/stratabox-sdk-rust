//! Async [`StrataBoxClient`] and [`StrataBoxClientBuilder`] with automatic `429`/`503` backoff retries.

mod builder;
mod group;
mod iam;
mod layers;
mod sandboxes;
mod transport;

pub use builder::StrataBoxClientBuilder;
pub use group::{GroupArgs, GroupRunOptions};
pub(crate) use transport::{RequestOpts, RequestTelemetry};

use crate::error::Result;
use reqwest::header::HeaderValue;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug)]
pub(crate) struct ClientInner {
    pub(crate) endpoint: String,
    pub(crate) token: Option<String>,
    pub(crate) preview_domain: Option<String>,
    pub(crate) auth_header: Option<HeaderValue>,
    pub(crate) http: reqwest::Client,
    pub(crate) max_retries: usize,
    pub(crate) retry_base_delay: Duration,
    pub(crate) retry_max_delay: Duration,
    pub(crate) retry_statuses: Vec<u16>,
    pub(crate) last_retry_count: AtomicU32,
}

/// Cloneable, thread-safe async client for the StrataBox control plane and edge HTTP API.
#[derive(Debug, Clone)]
pub struct StrataBoxClient {
    pub(crate) inner: Arc<ClientInner>,
}

impl StrataBoxClient {
    /// Construct a client reading `STRATABOX_ENDPOINT` and `STRATABOX_TOKEN`
    /// with defaults `http://127.0.0.1:18080` and `stratabox-root-token`.
    pub fn from_env() -> Result<Self> {
        StrataBoxClientBuilder::from_env().build()
    }

    /// Create a [`StrataBoxClientBuilder`] initialized from environment variables and defaults.
    pub fn builder_from_env() -> StrataBoxClientBuilder {
        StrataBoxClientBuilder::from_env()
    }

    /// Create a [`StrataBoxClientBuilder`] for `endpoint`.
    pub fn builder(endpoint: impl Into<String>) -> StrataBoxClientBuilder {
        StrataBoxClientBuilder::new(endpoint)
    }

    /// Construct a client targeting `endpoint` using `STRATABOX_TOKEN` or the default root token.
    pub fn new(endpoint: impl Into<String>) -> Result<Self> {
        Self::builder(endpoint).build()
    }

    /// Construct a client targeting `endpoint` with an explicit bearer `token`.
    pub fn with_token(endpoint: impl Into<String>, token: impl Into<String>) -> Result<Self> {
        Self::builder(endpoint).token(token).build()
    }

    /// Base endpoint URL (without trailing slash).
    pub fn endpoint(&self) -> &str {
        &self.inner.endpoint
    }

    /// Resolved bearer token configured on this client, or `None` if authentication is disabled.
    pub fn token(&self) -> Option<&str> {
        self.inner.token.as_deref()
    }

    /// Configured wildcard base domain for stateless preview URLs, if set.
    pub fn preview_domain(&self) -> Option<&str> {
        self.inner.preview_domain.as_deref()
    }

    /// Number of client-side HTTP retries performed on the most recently completed request.
    pub fn last_retry_count(&self) -> u32 {
        self.inner.last_retry_count.load(Ordering::Relaxed)
    }
}
