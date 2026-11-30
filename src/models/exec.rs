use super::{
    default_exec_timeout_ms, default_http_proxy_timeout_ms, default_max_stdout_bytes,
    default_session_id, default_sigkill, duration_to_ms, StreamChannel,
};
use crate::constants::{
    DEFAULT_EXEC_TIMEOUT_MS, DEFAULT_HTTP_PROXY_TIMEOUT_MS, DEFAULT_MAX_STDOUT_BYTES,
    DEFAULT_SESSION_ID,
};
use crate::encoding::{decode_b64, encode_b64};
use crate::error::{Result, StrataBoxError};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// Stateful shell execution request (`POST /v1/sandboxes/{id}/exec`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecRequest {
    #[serde(default = "default_session_id")]
    pub session_id: String,
    pub cmd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default = "default_exec_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_max_stdout_bytes")]
    pub max_output_bytes: usize,
    #[serde(default)]
    pub background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollout_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<String>,
}

impl Default for ExecRequest {
    fn default() -> Self {
        Self {
            session_id: DEFAULT_SESSION_ID.to_string(),
            cmd: String::new(),
            cwd: None,
            env: BTreeMap::new(),
            user: None,
            timeout_ms: DEFAULT_EXEC_TIMEOUT_MS,
            max_output_bytes: DEFAULT_MAX_STDOUT_BYTES,
            background: false,
            stdin: None,
            rollout_id: None,
            step_seq: None,
            idempotency_key: None,
        }
    }
}

impl ExecRequest {
    pub fn new(cmd: impl Into<String>) -> Self {
        Self {
            cmd: cmd.into(),
            ..Self::default()
        }
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = session_id.into();
        self
    }

    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    pub fn with_envs(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    pub fn with_user(mut self, user: impl Into<String>) -> Self {
        self.user = Some(user.into());
        self
    }

    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout_ms = duration_to_ms(timeout);
        self
    }

    pub fn with_max_output_bytes(mut self, max_output_bytes: usize) -> Self {
        self.max_output_bytes = max_output_bytes;
        self
    }

    pub fn with_background(mut self, background: bool) -> Self {
        self.background = background;
        self
    }

    pub fn with_stdin(mut self, stdin: impl Into<String>) -> Self {
        self.stdin = Some(stdin.into());
        self
    }

    pub fn with_rollout_id(mut self, rollout_id: impl Into<String>) -> Self {
        self.rollout_id = Some(rollout_id.into());
        self
    }

    pub fn with_step_seq(mut self, step_seq: u64) -> Self {
        self.step_seq = Some(step_seq);
        self
    }

    pub fn with_idempotency_key(mut self, key: impl Into<String>) -> Self {
        self.idempotency_key = Some(key.into());
        self
    }
}

impl From<&str> for ExecRequest {
    fn from(cmd: &str) -> Self {
        Self::new(cmd)
    }
}

impl From<String> for ExecRequest {
    fn from(cmd: String) -> Self {
        Self::new(cmd)
    }
}

/// Shell command execution response (`POST /v1/sandboxes/{id}/exec`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecResponse {
    pub exit_code: i32,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub duration_ms: u64,
    #[serde(default)]
    pub replayed_from_log: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_pid: Option<u32>,
    /// `true` when a paused sandbox was auto-resumed for this command.
    #[serde(default)]
    pub auto_resumed: bool,
    /// Duration in milliseconds spent auto-resuming the sandbox.
    #[serde(default)]
    pub auto_resume_ms: u64,
    /// Number of client-side HTTP retries performed before this command succeeded.
    #[serde(default)]
    pub retry_count: u32,
}

/// Type alias for [`ExecResponse`].
pub type ExecResult = ExecResponse;

impl ExecResponse {
    /// Returns `true` when `exit_code == 0`.
    pub const fn ok(&self) -> bool {
        self.exit_code == 0
    }
}

/// Request body for `POST /v1/sandboxes/{id}/http`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpProxyRequest {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_b64: Option<String>,
    #[serde(default = "default_http_proxy_timeout_ms")]
    pub timeout_ms: u64,
}

impl HttpProxyRequest {
    pub fn new(method: impl Into<String>, url: impl Into<String>) -> Self {
        Self {
            method: method.into().to_ascii_uppercase(),
            url: url.into(),
            headers: BTreeMap::new(),
            body_b64: None,
            timeout_ms: DEFAULT_HTTP_PROXY_TIMEOUT_MS,
        }
    }

    pub fn with_header(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(key.into(), value.into());
        self
    }

    pub fn with_headers(mut self, headers: BTreeMap<String, String>) -> Self {
        self.headers = headers;
        self
    }

    pub fn with_body(mut self, body: impl AsRef<[u8]>) -> Self {
        self.body_b64 = Some(encode_b64(body.as_ref()));
        self
    }

    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = timeout_ms;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout_ms = duration_to_ms(timeout);
        self
    }
}

/// Response body for `POST /v1/sandboxes/{id}/http`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HttpProxyResponse {
    pub status: u16,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub body_b64: String,
}

impl HttpProxyResponse {
    /// Decode the Base64 response body into raw bytes.
    pub fn decode_body(&self) -> Result<Vec<u8>> {
        decode_b64(&self.body_b64)
    }

    /// Decode the response body as lossy UTF-8 text.
    pub fn text(&self) -> Result<String> {
        let bytes = self.decode_body()?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// Decode the response body as JSON into `T`.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        let bytes = self.decode_body()?;
        serde_json::from_slice(&bytes)
            .map_err(|e| StrataBoxError::internal(format!("failed to decode proxy JSON body: {e}")))
    }
}

/// Single output/status frame emitted by an interactive command stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamFrame {
    pub seq: u64,
    pub channel: StreamChannel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub eof: bool,
}

impl StreamFrame {
    /// Decode optional Base64 frame payload bytes.
    pub fn decode_data(&self) -> Result<Option<Vec<u8>>> {
        self.data_b64.as_deref().map(decode_b64).transpose()
    }

    /// Decode frame payload bytes as lossy UTF-8 text (empty string if no data).
    pub fn text(&self) -> Result<String> {
        match self.decode_data()? {
            Some(bytes) => Ok(String::from_utf8_lossy(&bytes).into_owned()),
            None => Ok(String::new()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamStartRequest {
    #[serde(default = "default_session_id")]
    pub session_id: String,
    pub cmd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default)]
    pub pty: bool,
    #[serde(default = "default_max_stdout_bytes")]
    pub max_output_bytes: usize,
}

impl Default for StreamStartRequest {
    fn default() -> Self {
        Self {
            session_id: DEFAULT_SESSION_ID.to_string(),
            cmd: String::new(),
            cwd: None,
            env: BTreeMap::new(),
            user: None,
            pty: false,
            max_output_bytes: DEFAULT_MAX_STDOUT_BYTES,
        }
    }
}

impl StreamStartRequest {
    pub fn new(cmd: impl Into<String>) -> Self {
        Self {
            cmd: cmd.into(),
            ..Self::default()
        }
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.session_id = session_id.into();
        self
    }

    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    pub fn with_user(mut self, user: impl Into<String>) -> Self {
        self.user = Some(user.into());
        self
    }

    pub fn with_pty(mut self, pty: bool) -> Self {
        self.pty = pty;
        self
    }

    pub fn with_max_output_bytes(mut self, max_output_bytes: usize) -> Self {
        self.max_output_bytes = max_output_bytes;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamStartResponse {
    pub stream_id: String,
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamInputRequest {
    pub stream_id: String,
    pub data_b64: String,
    #[serde(default)]
    pub eof: bool,
}

impl StreamInputRequest {
    pub fn from_bytes(stream_id: impl Into<String>, bytes: &[u8], eof: bool) -> Self {
        Self {
            stream_id: stream_id.into(),
            data_b64: encode_b64(bytes),
            eof,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamInputResponse {
    #[serde(default)]
    pub accepted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamPollRequest {
    pub stream_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_seq: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_ms: Option<u64>,
}

impl StreamPollRequest {
    pub fn new(stream_id: impl Into<String>) -> Self {
        Self {
            stream_id: stream_id.into(),
            after_seq: None,
            wait_ms: None,
        }
    }

    pub fn with_after_seq(mut self, after_seq: u64) -> Self {
        self.after_seq = Some(after_seq);
        self
    }

    pub fn with_wait_ms(mut self, wait_ms: u64) -> Self {
        self.wait_ms = Some(wait_ms);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamPollResponse {
    pub stream_id: String,
    #[serde(default)]
    pub frames: Vec<StreamFrame>,
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub truncated: bool,
}

/// Request body for `POST /v1/sandboxes/{id}/stream/kill`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamKillRequest {
    pub stream_id: String,
    #[serde(default = "default_sigkill")]
    pub signal: i32,
}

impl StreamKillRequest {
    pub fn new(stream_id: impl Into<String>) -> Self {
        Self {
            stream_id: stream_id.into(),
            signal: default_sigkill(),
        }
    }

    pub fn with_signal(mut self, signal: i32) -> Self {
        self.signal = signal;
        self
    }
}

/// Response body for `POST /v1/sandboxes/{id}/stream/kill`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamKillResponse {
    pub stream_id: String,
    #[serde(default)]
    pub killed: bool,
}

/// Options for [`crate::Sandbox::stream_shell`].
#[derive(Debug, Clone)]
pub struct StreamShellRequest {
    pub start: StreamStartRequest,
    pub stdin: Option<Vec<u8>>,
    pub stdin_eof: bool,
    pub wait_ms: u64,
    pub poll_interval: Duration,
    pub timeout: Option<Duration>,
    pub kill_on_cancel: bool,
}

impl StreamShellRequest {
    pub fn new(cmd: impl Into<String>) -> Self {
        Self {
            start: StreamStartRequest::new(cmd),
            stdin: None,
            stdin_eof: true,
            wait_ms: 500,
            poll_interval: Duration::from_millis(10),
            timeout: Some(Duration::from_millis(DEFAULT_EXEC_TIMEOUT_MS)),
            kill_on_cancel: true,
        }
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        self.start.session_id = session_id.into();
        self
    }

    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.start.cwd = Some(cwd.into());
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.start.env.insert(key.into(), value.into());
        self
    }

    pub fn with_user(mut self, user: impl Into<String>) -> Self {
        self.start.user = Some(user.into());
        self
    }

    pub fn with_pty(mut self, pty: bool) -> Self {
        self.start.pty = pty;
        self
    }

    pub fn with_max_output_bytes(mut self, max_output_bytes: usize) -> Self {
        self.start.max_output_bytes = max_output_bytes;
        self
    }

    pub fn with_stdin(mut self, stdin: impl AsRef<[u8]>) -> Self {
        self.stdin = Some(stdin.as_ref().to_vec());
        self
    }

    pub fn with_stdin_eof(mut self, eof: bool) -> Self {
        self.stdin_eof = eof;
        self
    }

    pub fn with_wait_ms(mut self, wait_ms: u64) -> Self {
        self.wait_ms = wait_ms;
        self
    }

    pub fn with_poll_interval(mut self, poll_interval: Duration) -> Self {
        self.poll_interval = poll_interval;
        self
    }

    pub fn with_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_kill_on_cancel(mut self, kill_on_cancel: bool) -> Self {
        self.kill_on_cancel = kill_on_cancel;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloseSessionResponse {
    pub session_id: String,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub killed_processes: usize,
}
