use super::{Sandbox, ShellStream};
use crate::client::RequestOpts;
use crate::constants::{DEFAULT_EXEC_TIMEOUT_MS, DEFAULT_HTTP_PROXY_TIMEOUT};
use crate::encoding::encode_path_segment;
use crate::error::{Result, StrataBoxError};
use crate::models::{
    CloseSessionResponse, ExecRequest, ExecResponse, HttpProxyRequest, HttpProxyResponse,
    StreamInputRequest, StreamInputResponse, StreamKillRequest, StreamKillResponse,
    StreamPollRequest, StreamPollResponse, StreamShellRequest, StreamStartRequest,
    StreamStartResponse,
};
use reqwest::Method;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

impl Sandbox {
    /// Execute a stateful shell command in the default session (`POST /v1/sandboxes/{id}/exec`).
    pub async fn run_shell(&self, cmd: impl Into<String>) -> Result<ExecResponse> {
        self.run_shell_with(&ExecRequest::new(cmd)).await
    }

    /// Execute a stateful shell command with full [`ExecRequest`] options.
    pub async fn run_shell_with(&self, req: &ExecRequest) -> Result<ExecResponse> {
        let path = self.sandbox_route("/exec");
        let mut owned_req;
        let wire_req = if req.timeout_ms == 0 {
            owned_req = req.clone();
            owned_req.timeout_ms = DEFAULT_EXEC_TIMEOUT_MS;
            &owned_req
        } else {
            req
        };
        let timeout = Duration::from_millis(wire_req.timeout_ms);
        let (mut resp, meta) = self
            .client
            .request_json_with_meta::<ExecRequest, ExecResponse>(
                Method::POST,
                &path,
                None,
                Some(wire_req),
                RequestOpts {
                    timeout: Some(timeout),
                    add_timeout_grace: true,
                    default_edge_id: Some(&self.edge_id),
                    idempotent_hint: wire_req.idempotency_key.is_some(),
                },
            )
            .await?;
        resp.retry_count = meta.retry_count;
        if !resp.auto_resumed && meta.auto_resumed == Some(true) {
            resp.auto_resumed = true;
        }
        if resp.auto_resume_ms == 0 {
            if let Some(ms) = meta.auto_resume_ms {
                resp.auto_resume_ms = ms;
            }
        }
        self.note_active_data_op();
        Ok(resp)
    }

    /// Issue an HTTP request inside the sandbox's network namespace (`POST /v1/sandboxes/{id}/http`).
    pub async fn http_request(&self, req: &HttpProxyRequest) -> Result<HttpProxyResponse> {
        let route = self.sandbox_route("/http");
        let timeout = if req.timeout_ms > 0 {
            Duration::from_millis(req.timeout_ms)
        } else {
            DEFAULT_HTTP_PROXY_TIMEOUT
        };
        let resp: HttpProxyResponse = self
            .client
            .request_json(
                Method::POST,
                &route,
                None,
                Some(req),
                RequestOpts {
                    timeout: Some(timeout),
                    add_timeout_grace: true,
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_active_data_op();
        Ok(resp)
    }

    /// Start an interactive command stream (`POST /v1/sandboxes/{id}/stream/start`).
    pub async fn stream_start(&self, req: &StreamStartRequest) -> Result<StreamStartResponse> {
        let route = self.sandbox_route("/stream/start");
        let resp: StreamStartResponse = self
            .client
            .request_json(
                Method::POST,
                &route,
                None,
                Some(req),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_active_data_op();
        Ok(resp)
    }

    /// Write stdin bytes (and/or EOF) to an active stream (`POST /v1/sandboxes/{id}/stream/input`).
    pub async fn stream_input(
        &self,
        stream_id: impl Into<String>,
        data: impl AsRef<[u8]>,
        eof: bool,
    ) -> Result<StreamInputResponse> {
        let route = self.sandbox_route("/stream/input");
        let req = StreamInputRequest::from_bytes(stream_id, data.as_ref(), eof);
        let resp: StreamInputResponse = self
            .client
            .request_json(
                Method::POST,
                &route,
                None,
                Some(&req),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_active_data_op();
        Ok(resp)
    }

    /// Poll output/exit frames from an active stream (`POST /v1/sandboxes/{id}/stream/poll`).
    pub async fn stream_poll(&self, req: &StreamPollRequest) -> Result<StreamPollResponse> {
        let route = self.sandbox_route("/stream/poll");
        let timeout = req.wait_ms.map(Duration::from_millis);
        let resp: StreamPollResponse = self
            .client
            .request_json(
                Method::POST,
                &route,
                None,
                Some(req),
                RequestOpts {
                    timeout,
                    add_timeout_grace: timeout.is_some(),
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_active_data_op();
        Ok(resp)
    }

    /// Terminate an active stream and its process group (`POST /v1/sandboxes/{id}/stream/kill`).
    pub async fn stream_kill(
        &self,
        stream_id: impl Into<String>,
        signal: i32,
    ) -> Result<StreamKillResponse> {
        let stream_id = stream_id.into();
        if stream_id.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "stream_id must not be empty",
            ));
        }
        if signal <= 0 {
            return Err(StrataBoxError::invalid_argument(format!(
                "signal must be a positive integer, got {signal}"
            )));
        }
        let route = self.sandbox_route("/stream/kill");
        let req = StreamKillRequest { stream_id, signal };
        let resp: StreamKillResponse = self
            .client
            .request_json(
                Method::POST,
                &route,
                None,
                Some(&req),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_active_data_op();
        Ok(resp)
    }

    /// Alias for [`Sandbox::stream_kill`].
    pub async fn kill_stream(
        &self,
        stream_id: impl Into<String>,
        signal: i32,
    ) -> Result<StreamKillResponse> {
        self.stream_kill(stream_id, signal).await
    }

    /// Start a streaming shell command, optionally write initial stdin, and return a [`ShellStream`].
    pub async fn stream_shell(&self, req: StreamShellRequest) -> Result<ShellStream> {
        let started = self.stream_start(&req.start).await?;
        if let Some(stdin_bytes) = req.stdin {
            if let Err(err) = self
                .stream_input(&started.stream_id, stdin_bytes, req.stdin_eof)
                .await
            {
                if req.kill_on_cancel {
                    let _ = self.stream_kill(&started.stream_id, 9).await;
                }
                return Err(err);
            }
        }
        let deadline = req.timeout.map(|t| Instant::now() + t);
        Ok(ShellStream {
            sandbox: self.clone(),
            stream_id: started.stream_id,
            session_id: started.session_id,
            wait_ms: req.wait_ms,
            poll_interval: req.poll_interval,
            deadline,
            kill_on_cancel: req.kill_on_cancel,
            last_seq: None,
            done: false,
            buffered: VecDeque::new(),
        })
    }

    /// Close a session and terminate its process group (`POST /v1/sandboxes/{id}/sessions/{session_id}/close`).
    pub async fn close_session(
        &self,
        session_id: impl Into<String>,
    ) -> Result<CloseSessionResponse> {
        let session_id = session_id.into();
        let route = self.sandbox_route(&format!(
            "/sessions/{}/close",
            encode_path_segment(&session_id)
        ));
        let empty = serde_json::json!({});
        let resp: CloseSessionResponse = self
            .client
            .request_json(
                Method::POST,
                &route,
                None,
                Some(&empty),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_active_data_op();
        Ok(resp)
    }
}
