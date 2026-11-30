//! Async RFC 6455 WebSocket PTY client ([`PtySession`]) and stateless preview URL formatting.

mod preview;
mod ws_conn;

pub(crate) use preview::{format_preview_url, parse_ws_endpoint};
pub use ws_conn::PtySession;

use crate::constants::DEFAULT_EXEC_TIMEOUT;
use std::collections::BTreeMap;
use std::time::Duration;

/// Options for opening an interactive WebSocket PTY session (`GET /v1/sandboxes/{id}/pty`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtyConnectOptions {
    /// Command to execute inside the PTY (defaults to `Some("/bin/sh")`).
    pub cmd: Option<String>,
    /// Initial terminal width in character columns (default: `80`).
    pub cols: u16,
    /// Initial terminal height in character rows (default: `24`).
    pub rows: u16,
    /// Optional working directory inside the sandbox.
    pub cwd: Option<String>,
    /// Optional user identity inside the sandbox.
    pub user: Option<String>,
    /// Extra environment variables injected into the spawned PTY process (`env_b64`).
    pub env: BTreeMap<String, String>,
    /// Allocate a pseudo-terminal (`true`, default) or raw stdio pipes (`false`).
    pub pty: bool,
    /// Timeout applied to the TCP + HTTP `101 Switching Protocols` WebSocket handshake.
    pub connect_timeout: Duration,
}

/// Type alias for [`PtyConnectOptions`].
pub type PtyRequest = PtyConnectOptions;

impl Default for PtyConnectOptions {
    fn default() -> Self {
        Self {
            cmd: Some("/bin/sh".to_string()),
            cols: 80,
            rows: 24,
            cwd: None,
            user: None,
            env: BTreeMap::new(),
            pty: true,
            connect_timeout: DEFAULT_EXEC_TIMEOUT,
        }
    }
}

impl PtyConnectOptions {
    /// Create default PTY connection options (`cmd = "/bin/sh"`, `cols = 80`, `rows = 24`, `pty = true`).
    pub fn new() -> Self {
        Self::default()
    }

    /// Create PTY connection options running `cmd`.
    pub fn command(cmd: impl Into<String>) -> Self {
        Self {
            cmd: Some(cmd.into()),
            ..Self::default()
        }
    }

    /// Set the shell/command to launch inside the PTY.
    pub fn with_cmd(mut self, cmd: impl Into<String>) -> Self {
        self.cmd = Some(cmd.into());
        self
    }

    /// Omit `cmd` so the server selects its default login shell.
    pub fn without_cmd(mut self) -> Self {
        self.cmd = None;
        self
    }

    /// Set initial terminal column width (`1..=65535`).
    pub fn with_cols(mut self, cols: u16) -> Self {
        self.cols = cols;
        self
    }

    /// Set initial terminal row height (`1..=65535`).
    pub fn with_rows(mut self, rows: u16) -> Self {
        self.rows = rows;
        self
    }

    /// Set initial `(cols, rows)` terminal dimensions.
    pub fn with_size(mut self, cols: u16, rows: u16) -> Self {
        self.cols = cols;
        self.rows = rows;
        self
    }

    /// Set initial working directory inside the sandbox.
    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    /// Set execution user inside the sandbox.
    pub fn with_user(mut self, user: impl Into<String>) -> Self {
        self.user = Some(user.into());
        self
    }

    /// Insert a single environment variable override for the PTY process.
    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    /// Replace or extend environment variable overrides for the PTY process.
    pub fn with_envs<I, K, V>(mut self, vars: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        for (k, v) in vars {
            self.env.insert(k.into(), v.into());
        }
        self
    }

    /// Toggle PTY allocation (`pty=true` vs `pty=false`).
    pub fn with_pty(mut self, pty: bool) -> Self {
        self.pty = pty;
        self
    }

    /// Set the WebSocket connection & upgrade timeout.
    pub fn with_connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }
}

impl From<&str> for PtyConnectOptions {
    fn from(cmd: &str) -> Self {
        Self::command(cmd)
    }
}

impl From<String> for PtyConnectOptions {
    fn from(cmd: String) -> Self {
        Self::command(cmd)
    }
}

impl From<()> for PtyConnectOptions {
    fn from((): ()) -> Self {
        Self::default()
    }
}

impl From<&PtyConnectOptions> for PtyConnectOptions {
    fn from(opts: &PtyConnectOptions) -> Self {
        opts.clone()
    }
}

/// Frame event yielded by [`PtySession::next_event`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyEvent {
    /// Raw `stdout`/`stderr` bytes emitted by the sandbox PTY (WebSocket binary frame).
    Output(Vec<u8>),
    /// Process termination notification (`{"type":"exit","exit_code":...}`).
    Exit { exit_code: i32 },
}

impl PtyEvent {
    /// Borrow output bytes if this event is [`PtyEvent::Output`].
    pub fn as_output(&self) -> Option<&[u8]> {
        match self {
            Self::Output(bytes) => Some(bytes.as_slice()),
            Self::Exit { .. } => None,
        }
    }

    /// Consume the event and return output bytes if [`PtyEvent::Output`].
    pub fn into_output(self) -> Option<Vec<u8>> {
        match self {
            Self::Output(bytes) => Some(bytes),
            Self::Exit { .. } => None,
        }
    }

    /// Return `Some(exit_code)` if this event is [`PtyEvent::Exit`].
    pub const fn exit_code(&self) -> Option<i32> {
        match self {
            Self::Output(_) => None,
            Self::Exit { exit_code } => Some(*exit_code),
        }
    }
}
