use super::{RequestOpts, RequestTelemetry, StrataBoxClient};
use crate::constants::{
    DEFAULT_CREATE_TIMEOUT, DEFAULT_EXEC_TIMEOUT, ROUTE_FNCALL_INVOKE, ROUTE_HEALTHZ,
    ROUTE_SANDBOXES,
};
use crate::encoding::encode_path_segment;
use crate::error::{Result, StrataBoxError};
use crate::models::{
    BatchStopSandboxesResponse, ContainerRunArgs, CreateSandboxRequest, FnCallArgs,
    FnCallInvokeResponse, ForkSandboxRequest, ForkSandboxResponse, HealthzResponse,
    IntoForkRequest, ListSandboxesFilter, ListSandboxesResponse, MicroVmRunArgs, SandboxInfo,
    SandboxRunArgs, StopSandboxResponse, VmRunArgs, WireForkSandboxResponse, WireSandboxInfo,
};
use crate::sandbox::pty::format_preview_url;
use crate::sandbox::{PtyConnectOptions, PtySession, Sandbox};
use reqwest::Method;
use std::time::Duration;

impl StrataBoxClient {
    /// Probe control-plane liveness (`GET /healthz`).
    pub async fn healthz(&self) -> Result<HealthzResponse> {
        self.request_no_body(Method::GET, ROUTE_HEALTHZ, None, RequestOpts::default())
            .await
    }

    pub(super) async fn create_sandbox_from_wire(
        &self,
        req: &CreateSandboxRequest,
        timeout: Duration,
    ) -> Result<Sandbox> {
        let (mut wire, meta): (WireSandboxInfo, RequestTelemetry) = self
            .request_json_with_meta(
                Method::POST,
                ROUTE_SANDBOXES,
                None,
                Some(req),
                RequestOpts {
                    timeout: Some(timeout),
                    add_timeout_grace: true,
                    ..RequestOpts::default()
                },
            )
            .await?;
        wire.apply_telemetry(meta.retry_count, meta.placement_retries);
        Sandbox::from_wire(self.clone(), wire)
    }

    /// Create and start a sandbox on any backend (`container`, `microvm`, `fullvm`).
    pub async fn run_sandbox(&self, args: impl Into<SandboxRunArgs>) -> Result<Sandbox> {
        self.run_sandbox_with_timeout(args, DEFAULT_CREATE_TIMEOUT)
            .await
    }

    /// Alias for [`StrataBoxClient::run_sandbox`] (`POST /v1/sandboxes`).
    pub async fn create_sandbox(&self, args: impl Into<SandboxRunArgs>) -> Result<Sandbox> {
        self.run_sandbox(args).await
    }

    /// Alias for [`StrataBoxClient::run_sandbox_with_timeout`] (`POST /v1/sandboxes`).
    pub async fn create_sandbox_with_timeout(
        &self,
        args: impl Into<SandboxRunArgs>,
        timeout: Duration,
    ) -> Result<Sandbox> {
        self.run_sandbox_with_timeout(args, timeout).await
    }

    /// Create and start a sandbox on any backend with an explicit creation timeout.
    pub async fn run_sandbox_with_timeout(
        &self,
        args: impl Into<SandboxRunArgs>,
        timeout: Duration,
    ) -> Result<Sandbox> {
        let unified: SandboxRunArgs = args.into();
        let wire = unified.to_wire(Some(timeout))?;
        self.create_sandbox_from_wire(&wire, timeout).await
    }

    /// Create and start a stateful Container sandbox (`POST /v1/sandboxes`).
    pub async fn run_container(&self, args: ContainerRunArgs) -> Result<Sandbox> {
        self.run_sandbox(args).await
    }

    /// Create and start a stateful Container sandbox with an explicit creation timeout.
    pub async fn run_container_with_timeout(
        &self,
        args: ContainerRunArgs,
        timeout: Duration,
    ) -> Result<Sandbox> {
        self.run_sandbox_with_timeout(args, timeout).await
    }

    /// Create and start a stateful MicroVM sandbox (`POST /v1/sandboxes`).
    pub async fn run_microvm(&self, args: MicroVmRunArgs) -> Result<Sandbox> {
        self.run_sandbox(args).await
    }

    /// Create and start a stateful MicroVM sandbox with an explicit creation timeout.
    pub async fn run_microvm_with_timeout(
        &self,
        args: MicroVmRunArgs,
        timeout: Duration,
    ) -> Result<Sandbox> {
        self.run_sandbox_with_timeout(args, timeout).await
    }

    /// Create and start a stateful FullVM sandbox (`POST /v1/sandboxes`).
    pub async fn run_vm(&self, args: VmRunArgs) -> Result<Sandbox> {
        self.run_sandbox(args).await
    }

    /// Create and start a stateful FullVM sandbox with an explicit creation timeout.
    pub async fn run_vm_with_timeout(&self, args: VmRunArgs, timeout: Duration) -> Result<Sandbox> {
        self.run_sandbox_with_timeout(args, timeout).await
    }

    /// Execute a stateless invocation on the warm `FnCall` pool (`POST /v1/fncall/invoke`).
    pub async fn run_fncall(&self, args: FnCallArgs) -> Result<FnCallInvokeResponse> {
        let timeout = args
            .timeout_ms
            .filter(|&ms| ms > 0)
            .map(Duration::from_millis)
            .unwrap_or(DEFAULT_EXEC_TIMEOUT);
        self.run_fncall_with_timeout(args, timeout).await
    }

    /// Execute a stateless `FnCall` invocation with an explicit timeout.
    pub async fn run_fncall_with_timeout(
        &self,
        args: FnCallArgs,
        timeout: Duration,
    ) -> Result<FnCallInvokeResponse> {
        let effective_timeout = if timeout.is_zero() {
            DEFAULT_EXEC_TIMEOUT
        } else {
            timeout
        };
        let wire = args.to_wire(effective_timeout);
        let http_timeout = Duration::from_millis(wire.timeout_ms);
        let (mut resp, meta): (FnCallInvokeResponse, RequestTelemetry) = self
            .request_json_with_meta(
                Method::POST,
                ROUTE_FNCALL_INVOKE,
                None,
                Some(&wire),
                RequestOpts {
                    timeout: Some(http_timeout),
                    add_timeout_grace: true,
                    ..RequestOpts::default()
                },
            )
            .await?;
        resp.retry_count = meta.retry_count;
        if let Some(placement_retries) = meta.placement_retries {
            resp.placement_retries = placement_retries;
        }
        Ok(resp)
    }

    /// Fetch an existing sandbox by ID (`GET /v1/sandboxes/{id}`) and return a [`Sandbox`] handle.
    pub async fn get_sandbox(&self, sandbox_id: &str) -> Result<Sandbox> {
        let path = format!("/v1/sandboxes/{}", encode_path_segment(sandbox_id));
        let (mut wire, meta): (WireSandboxInfo, RequestTelemetry) = self
            .request_no_body_with_meta(Method::GET, &path, None, RequestOpts::default())
            .await?;
        wire.apply_telemetry(meta.retry_count, meta.placement_retries);
        Sandbox::from_wire(self.clone(), wire)
    }

    /// Stop a sandbox directly by ID (`DELETE /v1/sandboxes/{id}`).
    pub async fn stop_sandbox(&self, sandbox_id: &str) -> Result<StopSandboxResponse> {
        let path = format!("/v1/sandboxes/{}", encode_path_segment(sandbox_id));
        self.request_no_body(Method::DELETE, &path, None, RequestOpts::default())
            .await
    }

    /// List sandboxes across the fleet (`GET /v1/sandboxes`).
    pub async fn list_sandboxes(&self, filter: &ListSandboxesFilter) -> Result<Vec<SandboxInfo>> {
        let mut query: Vec<(String, String)> = Vec::new();
        if let Some(ref pid) = filter.project_id {
            query.push(("project_id".to_string(), pid.clone()));
        }
        if let Some(state) = filter.state {
            query.push(("state".to_string(), state.as_str().to_string()));
        }
        if let Some(backend) = filter.backend {
            query.push(("backend".to_string(), backend.as_str().to_string()));
        }
        if let Some(ref tid) = filter.task_id {
            query.push(("task_id".to_string(), tid.clone()));
        }
        if filter.include_stopped {
            query.push(("include_stopped".to_string(), "true".to_string()));
        }

        let resp: ListSandboxesResponse = self
            .request_no_body(
                Method::GET,
                ROUTE_SANDBOXES,
                Some(&query),
                RequestOpts::default(),
            )
            .await?;
        Ok(resp.sandboxes)
    }

    /// Stop all active sandboxes belonging to `project_id` (`DELETE /v1/sandboxes?project_id=...`).
    pub async fn stop_project_sandboxes(
        &self,
        project_id: &str,
    ) -> Result<BatchStopSandboxesResponse> {
        if project_id.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "project_id must not be empty",
            ));
        }
        let query = vec![("project_id".to_string(), project_id.to_string())];
        self.request_no_body(
            Method::DELETE,
            ROUTE_SANDBOXES,
            Some(&query),
            RequestOpts::default(),
        )
        .await
    }

    pub(crate) async fn fork_sandbox_impl(
        &self,
        sandbox_id: &str,
        req: &ForkSandboxRequest,
        timeout: Duration,
        default_edge_id: Option<&str>,
    ) -> Result<(ForkSandboxResponse, Vec<Sandbox>)> {
        let trimmed = sandbox_id.trim();
        if trimmed.is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "sandbox_id must not be empty",
            ));
        }
        req.validate()?;
        let path = format!("/v1/sandboxes/{}/fork", encode_path_segment(trimmed));
        let (wire_resp, meta): (WireForkSandboxResponse, RequestTelemetry) = self
            .request_json_with_meta(
                Method::POST,
                &path,
                None,
                Some(req),
                RequestOpts {
                    timeout: Some(timeout),
                    add_timeout_grace: true,
                    default_edge_id,
                    ..RequestOpts::default()
                },
            )
            .await?;

        let mut infos = Vec::with_capacity(wire_resp.sandboxes.len());
        let mut handles = Vec::with_capacity(wire_resp.sandboxes.len());
        for mut wire_sbx in wire_resp.sandboxes {
            wire_sbx.apply_telemetry(meta.retry_count, meta.placement_retries);
            let sbx = Sandbox::from_wire(self.clone(), wire_sbx)?;
            infos.push(sbx.info());
            handles.push(sbx);
        }

        let parent_id = if wire_resp.parent_id.is_empty() {
            trimmed.to_string()
        } else {
            wire_resp.parent_id
        };
        let resp = ForkSandboxResponse {
            parent_id,
            snapshot_id: wire_resp.snapshot_id,
            sandboxes: infos,
            duration_ms: wire_resp.duration_ms,
        };
        Ok((resp, handles))
    }

    /// Fork parallel clone sandboxes from `sandbox_id` (`POST /v1/sandboxes/{id}/fork`).
    pub async fn fork_sandbox(
        &self,
        sandbox_id: &str,
        req: impl IntoForkRequest,
    ) -> Result<Vec<Sandbox>> {
        self.fork_sandbox_with_timeout(sandbox_id, req, DEFAULT_CREATE_TIMEOUT)
            .await
    }

    /// Fork parallel clone sandboxes from `sandbox_id` with an explicit creation timeout.
    pub async fn fork_sandbox_with_timeout(
        &self,
        sandbox_id: &str,
        req: impl IntoForkRequest,
        timeout: Duration,
    ) -> Result<Vec<Sandbox>> {
        let fork_req = req.into_fork_request();
        let (_resp, handles) = self
            .fork_sandbox_impl(sandbox_id, &fork_req, timeout, None)
            .await?;
        Ok(handles)
    }

    /// Fork parallel clone sandboxes and return the full [`ForkSandboxResponse`] wire metadata.
    pub async fn fork_sandbox_raw(
        &self,
        sandbox_id: &str,
        req: impl IntoForkRequest,
    ) -> Result<ForkSandboxResponse> {
        let fork_req = req.into_fork_request();
        let (resp, _handles) = self
            .fork_sandbox_impl(sandbox_id, &fork_req, DEFAULT_CREATE_TIMEOUT, None)
            .await?;
        Ok(resp)
    }

    /// Open a full-duplex WebSocket PTY session to `sandbox_id` (`GET /v1/sandboxes/{id}/pty`).
    pub async fn connect_pty(
        &self,
        sandbox_id: &str,
        opts: impl Into<PtyConnectOptions>,
    ) -> Result<PtySession> {
        PtySession::connect(self.endpoint(), self.token(), sandbox_id, opts.into(), None).await
    }

    /// Build a stateless wildcard subdomain preview URL for `port` inside `sandbox_id`.
    pub fn preview_url(&self, sandbox_id: &str, port: u16) -> String {
        format_preview_url(
            sandbox_id,
            port,
            self.endpoint(),
            self.preview_domain(),
            None,
            None,
        )
        .unwrap_or_else(|_| format!("http://{port}-{}.sandbox.localhost", sandbox_id.trim()))
    }

    /// Build a stateless wildcard subdomain preview URL for `port` inside `sandbox_id`
    /// with an explicit `domain`.
    pub fn preview_url_with_domain(&self, sandbox_id: &str, port: u16, domain: &str) -> String {
        format_preview_url(
            sandbox_id,
            port,
            self.endpoint(),
            self.preview_domain(),
            Some(domain),
            None,
        )
        .unwrap_or_else(|_| {
            format!(
                "https://{port}-{}.{}",
                sandbox_id.trim(),
                domain.trim_start_matches('.')
            )
        })
    }
}
