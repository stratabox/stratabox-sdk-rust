use super::pty::{format_preview_url, PtyConnectOptions, PtySession};
use crate::client::{RequestOpts, RequestTelemetry, StrataBoxClient};
use crate::constants::DEFAULT_CREATE_TIMEOUT;
use crate::encoding::encode_path_segment;
use crate::error::Result;
use crate::models::{
    BackendKind, CreateSnapshotRequest, CreateSnapshotResponse, ForkSandboxRequest,
    ForkSandboxResponse, IntoForkRequest, PackDiffRequest, PackDiffResponse, PauseResponse,
    ResumeResponse, SandboxInfo, SandboxState, StopSandboxResponse, TransferTicketResponse,
    UpdateNetworkRulesRequest, UpdateNetworkRulesResponse, WireSandboxInfo,
};
use reqwest::Method;
use std::sync::{Arc, RwLock};

#[derive(Debug)]
pub(super) struct SandboxStateCache {
    pub(super) info: SandboxInfo,
    pub(super) stopped: bool,
    pub(super) cached_ticket: Option<TransferTicketResponse>,
}

/// Stateful handle to a running StrataBox Container, MicroVM, or FullVM sandbox.
///
/// `Clone`able and `Send + Sync`: all methods take `&self`, allowing concurrent operations
/// against the same sandbox across async tasks.
#[derive(Debug, Clone)]
pub struct Sandbox {
    pub(super) client: StrataBoxClient,
    pub(super) id: String,
    pub(super) edge_id: String,
    pub(super) backend: BackendKind,
    pub(super) cache: Arc<RwLock<SandboxStateCache>>,
}

impl Sandbox {
    /// Build a [`Sandbox`] from raw wire metadata using server-first `edge_id` and `backend`
    /// resolution, falling back to [`crate::parse_sandbox_id`] when omitted by the server.
    pub(crate) fn from_wire(client: StrataBoxClient, wire: WireSandboxInfo) -> Result<Self> {
        let (edge_id, backend, info) = wire.into_resolved()?;
        let id = info.sandbox_id.clone();
        let stopped = info.state == SandboxState::Stopped;
        Ok(Self {
            client,
            id,
            edge_id,
            backend,
            cache: Arc::new(RwLock::new(SandboxStateCache {
                info,
                stopped,
                cached_ticket: None,
            })),
        })
    }

    /// Construct a [`Sandbox`] handle directly from a [`SandboxInfo`] snapshot.
    pub fn from_info(client: StrataBoxClient, mut info: SandboxInfo) -> Result<Self> {
        let server_edge_id = info.edge_id.trim().to_string();
        let edge_id = if !server_edge_id.is_empty() {
            server_edge_id
        } else {
            let parsed = crate::id::parse_sandbox_id(&info.sandbox_id)?;
            let eid = parsed.edge_id.to_string();
            info.edge_id = eid.clone();
            eid
        };
        let id = info.sandbox_id.clone();
        let backend = info.backend;
        let stopped = info.state == SandboxState::Stopped;
        Ok(Self {
            client,
            id,
            edge_id,
            backend,
            cache: Arc::new(RwLock::new(SandboxStateCache {
                info,
                stopped,
                cached_ticket: None,
            })),
        })
    }

    /// Sandbox identifier (`stratabox-<edge_id>-<backend_code>-<uid>`).
    #[inline]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Alias for [`Sandbox::id`].
    #[inline]
    pub fn sandbox_id(&self) -> &str {
        &self.id
    }

    /// Owning `edge_id`.
    #[inline]
    pub fn edge_id(&self) -> &str {
        &self.edge_id
    }

    /// Sandbox execution backend.
    #[inline]
    pub const fn backend(&self) -> BackendKind {
        self.backend
    }

    /// Last observed lifecycle state.
    pub fn state(&self) -> SandboxState {
        self.cache
            .read()
            .expect("sandbox cache lock poisoned")
            .info
            .state
    }

    /// Latest cached [`SandboxInfo`] metadata.
    pub fn info(&self) -> SandboxInfo {
        self.cache
            .read()
            .expect("sandbox cache lock poisoned")
            .info
            .clone()
    }

    /// Returns `true` if this handle has observed the sandbox transition to `STOPPED`.
    pub fn is_stopped(&self) -> bool {
        let guard = self.cache.read().expect("sandbox cache lock poisoned");
        guard.stopped || guard.info.state == SandboxState::Stopped
    }

    pub(super) fn sandbox_route(&self, suffix: &str) -> String {
        format!("/v1/sandboxes/{}{}", encode_path_segment(&self.id), suffix)
    }

    pub(super) fn note_active_data_op(&self) {
        let mut guard = self.cache.write().expect("sandbox cache lock poisoned");
        if guard.info.state == SandboxState::Paused {
            guard.info.state = SandboxState::Running;
        }
    }

    pub(super) fn note_data_op_telemetry(&self, meta: RequestTelemetry) {
        if meta.auto_resumed == Some(false) {
            return;
        }
        self.note_active_data_op();
    }

    pub(super) fn mark_stopped(&self) {
        let mut guard = self.cache.write().expect("sandbox cache lock poisoned");
        guard.stopped = true;
        guard.info.state = SandboxState::Stopped;
    }

    /// Fetch the latest [`SandboxInfo`] from `GET /v1/sandboxes/{id}`.
    pub async fn refresh(&self) -> Result<SandboxInfo> {
        let path = self.sandbox_route("");
        let (mut wire, meta) = self
            .client
            .request_no_body_with_meta::<WireSandboxInfo>(
                Method::GET,
                &path,
                None,
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        wire.apply_telemetry(meta.retry_count, meta.placement_retries);
        let (_edge_id, _backend, mut info) = wire.into_resolved()?;
        let mut guard = self.cache.write().expect("sandbox cache lock poisoned");
        if meta.placement_retries.is_none() && info.placement_retries == 0 {
            info.placement_retries = guard.info.placement_retries;
        }
        if info.state == SandboxState::Stopped {
            guard.stopped = true;
        }
        guard.info = info.clone();
        Ok(info)
    }

    /// Freeze sandbox processes and reclaim memory (`POST /v1/sandboxes/{id}/pause`).
    pub async fn pause(&self) -> Result<PauseResponse> {
        let route = self.sandbox_route("/pause");
        let empty = serde_json::json!({});
        let resp: PauseResponse = self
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
        self.cache
            .write()
            .expect("sandbox cache lock poisoned")
            .info
            .state = resp.state;
        Ok(resp)
    }

    /// Prefetch evicted pages and unfreeze sandbox (`POST /v1/sandboxes/{id}/resume`).
    pub async fn resume(&self) -> Result<ResumeResponse> {
        let route = self.sandbox_route("/resume");
        let empty = serde_json::json!({});
        let resp: ResumeResponse = self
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
        self.cache
            .write()
            .expect("sandbox cache lock poisoned")
            .info
            .state = resp.state;
        Ok(resp)
    }

    /// Scrub residual build artifacts and snapshot writable diff as a new immutable layer (`POST /v1/sandboxes/{id}/pack_diff`).
    pub async fn pack_diff(&self, req: &PackDiffRequest) -> Result<PackDiffResponse> {
        let route = self.sandbox_route("/pack_diff");
        self.client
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
            .await
    }

    /// Create a reusable VM memory snapshot template (`POST /v1/sandboxes/{id}/snapshots`).
    pub async fn create_snapshot(
        &self,
        req: &CreateSnapshotRequest,
    ) -> Result<CreateSnapshotResponse> {
        let route = self.sandbox_route("/snapshots");
        self.client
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
            .await
    }

    /// Fork `count` parallel clone sandboxes from this sandbox (`POST /v1/sandboxes/{id}/fork`).
    pub async fn fork(&self, count: usize) -> Result<Vec<Sandbox>> {
        self.fork_with(ForkSandboxRequest::new(count)).await
    }

    /// Fork parallel clone sandboxes with full [`ForkSandboxRequest`] options (`POST /v1/sandboxes/{id}/fork`).
    pub async fn fork_with(&self, req: impl IntoForkRequest) -> Result<Vec<Sandbox>> {
        let fork_req = req.into_fork_request();
        let clones = self
            .client
            .fork_sandbox_impl(
                &self.id,
                &fork_req,
                DEFAULT_CREATE_TIMEOUT,
                Some(&self.edge_id),
            )
            .await?
            .1;
        self.note_active_data_op();
        Ok(clones)
    }

    /// Fork parallel clone sandboxes and return the full [`ForkSandboxResponse`] wire metadata.
    pub async fn fork_raw(&self, req: impl IntoForkRequest) -> Result<ForkSandboxResponse> {
        let fork_req = req.into_fork_request();
        let (resp, _clones) = self
            .client
            .fork_sandbox_impl(
                &self.id,
                &fork_req,
                DEFAULT_CREATE_TIMEOUT,
                Some(&self.edge_id),
            )
            .await?;
        self.note_active_data_op();
        Ok(resp)
    }

    /// Open a full-duplex WebSocket PTY session (`GET /v1/sandboxes/{id}/pty`).
    pub async fn connect_pty(&self, opts: impl Into<PtyConnectOptions>) -> Result<PtySession> {
        let sess = PtySession::connect(
            self.client.endpoint(),
            self.client.token(),
            &self.id,
            opts.into(),
            Some(&self.edge_id),
        )
        .await?;
        self.note_active_data_op();
        Ok(sess)
    }

    /// Open a WebSocket PTY session with default options (`cmd = "/bin/sh"`, `80x24`).
    pub async fn connect_pty_default(&self) -> Result<PtySession> {
        self.connect_pty(PtyConnectOptions::default()).await
    }

    /// Build a stateless wildcard subdomain preview URL (`{scheme}://{port}-{sandbox_id}.{domain}`)
    /// using the client's configured `preview_domain` or `"sandbox.localhost"`.
    pub fn preview_url(&self, port: u16) -> String {
        format_preview_url(
            &self.id,
            port,
            self.client.endpoint(),
            self.client.preview_domain(),
            None,
            None,
        )
        .unwrap_or_else(|_| format!("http://{port}-{}.sandbox.localhost", self.id))
    }

    /// Build a stateless wildcard subdomain preview URL for an explicit `domain`
    /// (for example `"sandbox.yourdomain.com"` -> `"https://8000-<sandbox_id>.sandbox.yourdomain.com"`).
    pub fn preview_url_with_domain(&self, port: u16, domain: &str) -> String {
        format_preview_url(
            &self.id,
            port,
            self.client.endpoint(),
            self.client.preview_domain(),
            Some(domain),
            None,
        )
        .unwrap_or_else(|_| {
            format!(
                "https://{port}-{}.{}",
                self.id,
                domain.trim_start_matches('.')
            )
        })
    }

    /// Fallible preview URL builder validating `port >= 1` and optional `domain` / `scheme` overrides.
    pub fn preview_url_with(
        &self,
        port: u16,
        domain: Option<&str>,
        scheme: Option<&str>,
    ) -> Result<String> {
        format_preview_url(
            &self.id,
            port,
            self.client.endpoint(),
            self.client.preview_domain(),
            domain,
            scheme,
        )
    }

    /// Update per-sandbox egress firewall policy (`PATCH /v1/sandboxes/{id}/network_rules`).
    pub async fn update_network_rules(
        &self,
        req: &UpdateNetworkRulesRequest,
    ) -> Result<UpdateNetworkRulesResponse> {
        let route = self.sandbox_route("/network_rules");
        let resp: UpdateNetworkRulesResponse = self
            .client
            .request_json(
                Method::PATCH,
                &route,
                None,
                Some(req),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        let mut guard = self.cache.write().expect("sandbox cache lock poisoned");
        guard.info.network_rules = resp.network_rules.clone();
        guard.info.custom_network_allowlist = resp.custom_network_allowlist.clone();
        Ok(resp)
    }

    /// Terminate the sandbox and release IAM quota (`DELETE /v1/sandboxes/{id}`).
    pub async fn stop(&self) -> Result<StopSandboxResponse> {
        let route = self.sandbox_route("");
        let resp: StopSandboxResponse = self
            .client
            .request_no_body(
                Method::DELETE,
                &route,
                None,
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        let mut guard = self.cache.write().expect("sandbox cache lock poisoned");
        guard.info.state = resp.state;
        guard.stopped = true;
        Ok(resp)
    }
}
