use super::{
    default_cpu_cores_limit, default_init_user, default_memory_limit_mb, default_ttl_max_lifetime,
    default_ttl_running_stop, BackendKind, GpuMode, LayerKind, QoSClass, SandboxState,
    SnapshotRestoreMode,
};
use crate::error::{Result, StrataBoxError};
use crate::id::{IdParseError, SandboxId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Metadata and live status snapshot of a StrataBox sandbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxInfo {
    pub sandbox_id: String,
    #[serde(default)]
    pub edge_id: String,
    #[serde(default)]
    pub backend: BackendKind,
    pub state: SandboxState,
    #[serde(default)]
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default)]
    pub qos_class: QoSClass,
    #[serde(default = "default_memory_limit_mb")]
    pub memory_limit_mb: u64,
    #[serde(default = "default_cpu_cores_limit")]
    pub cpu_cores_limit: u32,
    #[serde(default = "default_ttl_running_stop")]
    pub ttl_running_stop: u64,
    #[serde(default = "default_ttl_max_lifetime")]
    pub ttl_max_lifetime: u64,
    #[serde(default = "default_init_user")]
    pub init_user: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_layer: Option<String>,
    #[serde(default)]
    pub workspace_layers: Vec<String>,
    #[serde(default)]
    pub toolkit_layers: Vec<String>,
    #[serde(default)]
    pub network_rules: BTreeMap<String, bool>,
    #[serde(default)]
    pub custom_network_allowlist: Vec<String>,
    #[serde(default)]
    pub gpu_mode: GpuMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allocated_gpus: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knowledge_cutoff: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_repos: Vec<String>,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub last_active_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_auto_pause_ms: Option<u64>,
    #[serde(default)]
    pub pause_count: u64,
    #[serde(default)]
    pub auto_pause_count: u64,
    #[serde(default)]
    pub resume_count: u64,
    #[serde(default)]
    pub auto_resume_count: u64,
    #[serde(default)]
    pub reclaimed_bytes: u64,
    #[serde(default)]
    pub total_paused_ms: u64,
    /// Snapshot restoration backend (`"uffd"` vs `"file"`) used when cloned/forked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_mode: Option<String>,
    /// Number of client-side HTTP retries performed on the request that produced this snapshot.
    #[serde(default)]
    pub retry_count: u32,
    /// Number of server-side placement retries parsed from `X-StrataBox-Placement-Retries`.
    #[serde(default)]
    pub placement_retries: u32,
}

impl SandboxInfo {
    /// Parse `sandbox_id` into a validated [`SandboxId`].
    pub fn parsed_sandbox_id(&self) -> std::result::Result<SandboxId, IdParseError> {
        SandboxId::parse(&self.sandbox_id)
    }
}

/// Internal wire helper preserving whether `backend` was explicitly returned by the server.
#[derive(Debug, Clone, Deserialize)]
pub(crate) struct WireSandboxInfo {
    pub sandbox_id: String,
    #[serde(default)]
    pub edge_id: String,
    #[serde(default)]
    pub backend: Option<BackendKind>,
    pub state: SandboxState,
    #[serde(default)]
    pub project_id: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub qos_class: QoSClass,
    #[serde(default = "default_memory_limit_mb")]
    pub memory_limit_mb: u64,
    #[serde(default = "default_cpu_cores_limit")]
    pub cpu_cores_limit: u32,
    #[serde(default = "default_ttl_running_stop")]
    pub ttl_running_stop: u64,
    #[serde(default = "default_ttl_max_lifetime")]
    pub ttl_max_lifetime: u64,
    #[serde(default = "default_init_user")]
    pub init_user: String,
    #[serde(default)]
    pub base_layer: Option<String>,
    #[serde(default)]
    pub workspace_layers: Vec<String>,
    #[serde(default)]
    pub toolkit_layers: Vec<String>,
    #[serde(default)]
    pub network_rules: BTreeMap<String, bool>,
    #[serde(default)]
    pub custom_network_allowlist: Vec<String>,
    #[serde(default)]
    pub gpu_mode: GpuMode,
    #[serde(default)]
    pub allocated_gpus: Vec<String>,
    #[serde(default)]
    pub knowledge_cutoff: Option<String>,
    #[serde(default)]
    pub blocked_repos: Vec<String>,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub last_active_at_ms: u64,
    #[serde(default)]
    pub idle_auto_pause_ms: Option<u64>,
    #[serde(default)]
    pub pause_count: u64,
    #[serde(default)]
    pub auto_pause_count: u64,
    #[serde(default)]
    pub resume_count: u64,
    #[serde(default)]
    pub auto_resume_count: u64,
    #[serde(default)]
    pub reclaimed_bytes: u64,
    #[serde(default)]
    pub total_paused_ms: u64,
    #[serde(default)]
    pub restore_mode: Option<String>,
    #[serde(default)]
    pub retry_count: u32,
    #[serde(default)]
    pub placement_retries: u32,
}

impl WireSandboxInfo {
    pub(crate) fn apply_telemetry(&mut self, retry_count: u32, placement_retries: Option<u32>) {
        self.retry_count = retry_count;
        if let Some(retries) = placement_retries {
            self.placement_retries = retries;
        }
    }

    /// Resolve `(edge_id, backend, SandboxInfo)` using server-first precedence,
    /// falling back to `parse_sandbox_id` only when omitted by the server.
    pub(crate) fn into_resolved(self) -> Result<(String, BackendKind, SandboxInfo)> {
        let server_edge_id = self.edge_id.trim().to_string();
        let server_backend = self.backend;

        let (resolved_edge_id, resolved_backend) = match (server_edge_id.is_empty(), server_backend)
        {
            (false, Some(b)) => (server_edge_id, b),
            _ => {
                let parsed = match crate::id::parse_sandbox_id(&self.sandbox_id) {
                    Ok(parts) => Some(parts),
                    Err(err) => {
                        if server_edge_id.is_empty() {
                            return Err(StrataBoxError::InvalidSandboxId(err));
                        }
                        None
                    }
                };
                let edge_id = if !server_edge_id.is_empty() {
                    server_edge_id
                } else {
                    parsed
                        .as_ref()
                        .map(|p| p.edge_id.to_string())
                        .unwrap_or_default()
                };
                let backend = server_backend
                    .or_else(|| parsed.as_ref().map(|p| p.backend))
                    .unwrap_or(BackendKind::Container);
                (edge_id, backend)
            }
        };

        let info = SandboxInfo {
            sandbox_id: self.sandbox_id,
            edge_id: resolved_edge_id.clone(),
            backend: resolved_backend,
            state: self.state,
            project_id: self.project_id,
            task_id: self.task_id,
            qos_class: self.qos_class,
            memory_limit_mb: self.memory_limit_mb,
            cpu_cores_limit: self.cpu_cores_limit,
            ttl_running_stop: self.ttl_running_stop,
            ttl_max_lifetime: self.ttl_max_lifetime,
            init_user: self.init_user,
            base_layer: self.base_layer,
            workspace_layers: self.workspace_layers,
            toolkit_layers: self.toolkit_layers,
            network_rules: self.network_rules,
            custom_network_allowlist: self.custom_network_allowlist,
            gpu_mode: self.gpu_mode,
            allocated_gpus: self.allocated_gpus,
            knowledge_cutoff: self.knowledge_cutoff,
            blocked_repos: self.blocked_repos,
            created_at_ms: self.created_at_ms,
            last_active_at_ms: self.last_active_at_ms,
            idle_auto_pause_ms: self.idle_auto_pause_ms,
            pause_count: self.pause_count,
            auto_pause_count: self.auto_pause_count,
            resume_count: self.resume_count,
            auto_resume_count: self.auto_resume_count,
            reclaimed_bytes: self.reclaimed_bytes,
            total_paused_ms: self.total_paused_ms,
            restore_mode: self.restore_mode,
            retry_count: self.retry_count,
            placement_retries: self.placement_retries,
        };

        Ok((resolved_edge_id, resolved_backend, info))
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// Query filter for `GET /v1/sandboxes`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSandboxesFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<SandboxState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<BackendKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub include_stopped: bool,
}

impl ListSandboxesFilter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_project_id(mut self, project_id: impl Into<String>) -> Self {
        self.project_id = Some(project_id.into());
        self
    }

    pub fn with_state(mut self, state: SandboxState) -> Self {
        self.state = Some(state);
        self
    }

    pub fn with_backend(mut self, backend: BackendKind) -> Self {
        self.backend = Some(backend);
        self
    }

    pub fn with_task_id(mut self, task_id: impl Into<String>) -> Self {
        self.task_id = Some(task_id.into());
        self
    }

    pub fn with_include_stopped(mut self, include_stopped: bool) -> Self {
        self.include_stopped = include_stopped;
        self
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ListSandboxesResponse {
    #[serde(default)]
    pub sandboxes: Vec<SandboxInfo>,
}

/// Response from `DELETE /v1/sandboxes?project_id=...`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchStopSandboxesResponse {
    #[serde(default)]
    pub stopped_ids: Vec<String>,
    #[serde(default)]
    pub failed: BTreeMap<String, String>,
}

impl BatchStopSandboxesResponse {
    /// Total number of stopped sandboxes (`self.stopped_ids.len()`).
    pub fn stopped_count(&self) -> usize {
        self.stopped_ids.len()
    }
}

/// Type alias for [`BatchStopSandboxesResponse`].
pub type BatchStopResult = BatchStopSandboxesResponse;

/// Response from `DELETE /v1/sandboxes/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopSandboxResponse {
    pub sandbox_id: String,
    pub state: SandboxState,
}

/// Response from `POST /v1/sandboxes/{id}/pause`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PauseResponse {
    pub sandbox_id: String,
    pub state: SandboxState,
    #[serde(default)]
    pub reclaimed_bytes: u64,
    #[serde(default)]
    pub cgroup_reclaimed_bytes: u64,
    #[serde(default)]
    pub advised_vma_bytes: u64,
}

/// Response from `POST /v1/sandboxes/{id}/resume`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeResponse {
    pub sandbox_id: String,
    pub state: SandboxState,
    #[serde(default)]
    pub auto_resumed: bool,
    #[serde(default)]
    pub duration_ms: u64,
}

/// Request body for `POST /v1/sandboxes/{id}/pack_diff`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PackDiffRequest {
    #[serde(default)]
    pub layer_kind: LayerKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_id: Option<String>,
    #[serde(default)]
    pub scrub_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrub_builder_uid: Option<u32>,
}

impl PackDiffRequest {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_layer_id(mut self, layer_id: impl Into<String>) -> Self {
        self.layer_id = Some(layer_id.into());
        self
    }

    pub fn with_layer_kind(mut self, layer_kind: LayerKind) -> Self {
        self.layer_kind = layer_kind;
        self
    }

    pub fn with_scrub_paths<I, S>(mut self, paths: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.scrub_paths = paths.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_scrub_builder_uid(mut self, uid: u32) -> Self {
        self.scrub_builder_uid = Some(uid);
        self
    }
}

/// Response from `POST /v1/sandboxes/{id}/pack_diff`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackDiffResponse {
    pub layer_id: String,
    #[serde(default)]
    pub layer_kind: LayerKind,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub scrubbed_entries: usize,
}

/// Request body for `PATCH /v1/sandboxes/{id}/network_rules`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateNetworkRulesRequest {
    #[serde(default)]
    pub network_rules: BTreeMap<String, bool>,
    #[serde(default)]
    pub custom_network_allowlist: Vec<String>,
}

impl UpdateNetworkRulesRequest {
    pub fn new(network_rules: BTreeMap<String, bool>) -> Self {
        Self {
            network_rules,
            custom_network_allowlist: Vec::new(),
        }
    }

    pub fn with_rule(mut self, target: impl Into<String>, allowed: bool) -> Self {
        self.network_rules.insert(target.into(), allowed);
        self
    }

    pub fn with_custom_allowlist<I, S>(mut self, allowlist: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.custom_network_allowlist = allowlist.into_iter().map(Into::into).collect();
        self
    }
}

/// Response from `PATCH /v1/sandboxes/{id}/network_rules`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateNetworkRulesResponse {
    pub sandbox_id: String,
    #[serde(default)]
    pub network_rules: BTreeMap<String, bool>,
    #[serde(default)]
    pub custom_network_allowlist: Vec<String>,
}

fn default_fork_count() -> usize {
    1
}

/// Request body for `POST /v1/sandboxes/{id}/fork`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkSandboxRequest {
    #[serde(default = "default_fork_count")]
    pub count: usize,
    #[serde(default)]
    pub restore_mode: SnapshotRestoreMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_pause_idle_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
}

impl Default for ForkSandboxRequest {
    fn default() -> Self {
        Self {
            count: default_fork_count(),
            restore_mode: SnapshotRestoreMode::Auto,
            ttl_secs: None,
            auto_pause_idle_secs: None,
            labels: BTreeMap::new(),
        }
    }
}

impl ForkSandboxRequest {
    /// Construct a fork request spawning `count` parallel clone sandboxes (`1..=128`).
    pub fn new(count: usize) -> Self {
        Self {
            count,
            ..Self::default()
        }
    }

    pub fn with_count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    pub fn with_restore_mode(mut self, mode: SnapshotRestoreMode) -> Self {
        self.restore_mode = mode;
        self
    }

    pub fn with_ttl_secs(mut self, ttl_secs: u64) -> Self {
        self.ttl_secs = Some(ttl_secs);
        self
    }

    pub fn with_auto_pause_idle_secs(mut self, secs: u64) -> Self {
        self.auto_pause_idle_secs = Some(secs);
        self
    }

    pub fn with_label(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.labels.insert(key.into(), value.into());
        self
    }

    pub fn with_labels(mut self, labels: BTreeMap<String, String>) -> Self {
        self.labels = labels;
        self
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.count == 0 || self.count > 128 {
            return Err(StrataBoxError::invalid_argument(format!(
                "fork count must be in 1..=128, got {}",
                self.count
            )));
        }
        Ok(())
    }
}

/// Conversion trait allowing [`crate::StrataBoxClient::fork_sandbox`] and
/// [`crate::Sandbox::fork_with`] to accept a `usize` count, an owned [`ForkSandboxRequest`],
/// or `&ForkSandboxRequest`.
pub trait IntoForkRequest {
    fn into_fork_request(self) -> ForkSandboxRequest;
}

impl IntoForkRequest for usize {
    fn into_fork_request(self) -> ForkSandboxRequest {
        ForkSandboxRequest::new(self)
    }
}

impl IntoForkRequest for ForkSandboxRequest {
    fn into_fork_request(self) -> ForkSandboxRequest {
        self
    }
}

impl IntoForkRequest for &ForkSandboxRequest {
    fn into_fork_request(self) -> ForkSandboxRequest {
        self.clone()
    }
}

/// Response body for `POST /v1/sandboxes/{id}/fork`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForkSandboxResponse {
    pub parent_id: String,
    pub snapshot_id: String,
    #[serde(default)]
    pub sandboxes: Vec<SandboxInfo>,
    #[serde(default)]
    pub duration_ms: u64,
}

impl ForkSandboxResponse {
    /// Convert the forked [`SandboxInfo`] entries into live [`crate::Sandbox`] handles.
    pub fn into_sandboxes(self, client: &crate::StrataBoxClient) -> Result<Vec<crate::Sandbox>> {
        self.sandboxes
            .into_iter()
            .map(|info| crate::Sandbox::from_info(client.clone(), info))
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub(crate) struct WireForkSandboxResponse {
    #[serde(default)]
    pub parent_id: String,
    #[serde(default)]
    pub snapshot_id: String,
    #[serde(default)]
    pub sandboxes: Vec<WireSandboxInfo>,
    #[serde(default)]
    pub duration_ms: u64,
}
