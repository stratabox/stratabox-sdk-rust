use super::{default_cpu_cores_limit, BackendKind, GpuMode};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxGroupCount {
    pub backend: BackendKind,
    pub edge_id: String,
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default)]
    pub count: u32,
}

/// Host-level resource telemetry sampled from `/proc/stat`, `/proc/meminfo`, and `statvfs`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HostResourceMetrics {
    #[serde(default)]
    pub host_cpu_utilization: f64,
    #[serde(default)]
    pub mem_available_mb: u64,
    #[serde(default)]
    pub mem_total_mb: u64,
    #[serde(default)]
    pub swap_free_mb: u64,
    #[serde(default)]
    pub swap_total_mb: u64,
    #[serde(default)]
    pub disk_available_mb: u64,
    #[serde(default)]
    pub disk_total_mb: u64,
    #[serde(default)]
    pub inode_free_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdgeHeartbeatSnapshot {
    pub edge_id: String,
    #[serde(default)]
    pub healthy: bool,
    pub endpoint: String,
    #[serde(default)]
    pub is_cloud: bool,
    #[serde(default)]
    pub supported_backends: Vec<BackendKind>,
    #[serde(default)]
    pub hardware_tags: Vec<String>,
    #[serde(default)]
    pub cached_layers: Vec<String>,
    #[serde(default)]
    pub cached_snapshots: Vec<String>,
    #[serde(default)]
    pub cpu_utilization: f64,
    #[serde(default = "default_cpu_cores_limit")]
    pub cpu_cores_total: u32,
    #[serde(default)]
    pub memory_used_mb: u64,
    #[serde(default)]
    pub memory_total_mb: u64,
    #[serde(default)]
    pub active_sandboxes: u32,
    #[serde(default)]
    pub max_sandboxes: u32,
    #[serde(default)]
    pub counts_by_group: Vec<SandboxGroupCount>,
    #[serde(default)]
    pub timestamp_ms: u64,
    #[serde(default)]
    pub paused_sandboxes: u32,
    #[serde(default)]
    pub auto_pause_count: u64,
    #[serde(default)]
    pub auto_resume_count: u64,
    #[serde(default)]
    pub reclaimed_bytes_total: u64,
    #[serde(default)]
    pub paused_gib_hours_saved: f64,
    #[serde(default)]
    pub fncall_warm_pool: u64,
    #[serde(default)]
    pub fncall_warm_hits: u64,
    #[serde(default)]
    pub fncall_invocations: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_resources: Option<HostResourceMetrics>,
}

impl EdgeHeartbeatSnapshot {
    /// Normalized slot/resource load ratio across active sandboxes, memory, and CPU utilization.
    pub fn load_ratio(&self) -> f64 {
        let slot_ratio = if self.max_sandboxes > 0 {
            self.active_sandboxes as f64 / self.max_sandboxes as f64
        } else {
            1.0
        };
        let mem_ratio = if self.memory_total_mb > 0 {
            self.memory_used_mb as f64 / self.memory_total_mb as f64
        } else {
            0.0
        };
        slot_ratio
            .max(mem_ratio * 0.5)
            .max(self.cpu_utilization * 0.5)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FleetSnapshot {
    #[serde(default)]
    pub version: u64,
    #[serde(default)]
    pub timestamp_ms: u64,
    #[serde(default)]
    pub edges: Vec<EdgeHeartbeatSnapshot>,
    #[serde(default)]
    pub on_prem_utilization: f64,
    #[serde(default)]
    pub total_paused_sandboxes: u32,
    #[serde(default)]
    pub total_auto_pause_count: u64,
    #[serde(default)]
    pub total_auto_resume_count: u64,
    #[serde(default)]
    pub total_reclaimed_bytes: u64,
    #[serde(default)]
    pub total_paused_gib_hours_saved: f64,
    #[serde(default)]
    pub total_fncall_warm_hits: u64,
    #[serde(default)]
    pub total_fncall_invocations: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterEdgeRequest {
    pub edge_id: String,
    pub endpoint: String,
    #[serde(default)]
    pub is_cloud: bool,
}

impl RegisterEdgeRequest {
    pub fn new(edge_id: impl Into<String>, endpoint: impl Into<String>) -> Self {
        Self {
            edge_id: edge_id.into(),
            endpoint: endpoint.into(),
            is_cloud: false,
        }
    }

    pub fn with_is_cloud(mut self, is_cloud: bool) -> Self {
        self.is_cloud = is_cloud;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterEdgeResponse {
    #[serde(default)]
    pub registered: bool,
    #[serde(default)]
    pub fleet_size: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PlacementSelectRequest {
    #[serde(default)]
    pub backend: BackendKind,
    #[serde(default)]
    pub gpu_mode: GpuMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_count: Option<u32>,
    #[serde(default)]
    pub hardware_tags: Vec<String>,
    #[serde(default)]
    pub required_layers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_snapshot_id: Option<String>,
    #[serde(default)]
    pub memory_limit_mb: u64,
    #[serde(default)]
    pub cpu_cores_limit: u32,
    #[serde(default)]
    pub exclude_edges: Vec<String>,
}

impl PlacementSelectRequest {
    pub fn new(backend: BackendKind) -> Self {
        Self {
            backend,
            ..Self::default()
        }
    }

    pub fn with_hardware_tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.hardware_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_required_layers<I, S>(mut self, layers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.required_layers = layers.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_memory_limit_mb(mut self, mb: u64) -> Self {
        self.memory_limit_mb = mb;
        self
    }

    pub fn with_cpu_cores_limit(mut self, cores: u32) -> Self {
        self.cpu_cores_limit = cores;
        self
    }

    pub fn with_exclude_edges<I, S>(mut self, edges: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.exclude_edges = edges.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_gpu_mode(mut self, gpu_mode: GpuMode) -> Self {
        self.gpu_mode = gpu_mode;
        self
    }

    pub fn with_gpu_count(mut self, count: u32) -> Self {
        self.gpu_count = Some(count);
        self
    }

    pub fn with_required_snapshot_id(mut self, snapshot_id: impl Into<String>) -> Self {
        self.required_snapshot_id = Some(snapshot_id.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlacementSelectResponse {
    pub edge_id: String,
    pub endpoint: String,
    #[serde(default)]
    pub is_cloud: bool,
    #[serde(default)]
    pub effective_load: f64,
}
