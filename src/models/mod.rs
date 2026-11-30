//! Wire DTOs, enums, and builder-style run arguments for the StrataBox HTTP API.

mod cluster;
mod container_args;
mod enums;
mod exec;
mod fncall;
mod fs;
mod iam;
mod layers;
mod microvm_args;
mod run_args;
mod sandbox;
mod vm_args;

#[cfg(test)]
mod tests;

pub use cluster::{
    EdgeHeartbeatSnapshot, FleetSnapshot, HostResourceMetrics, PlacementSelectRequest,
    PlacementSelectResponse, RegisterEdgeRequest, RegisterEdgeResponse, SandboxGroupCount,
};
pub use container_args::ContainerRunArgs;
/// Type alias for [`ContainerRunArgs`].
pub type ContainerArgs = ContainerRunArgs;
pub use enums::{
    BackendKind, FileChangeKind, GpuMode, LayerKind, LayerUploadFormat, Permission, QoSClass,
    SandboxState, SnapshotKind, SnapshotRestoreMode, StreamChannel, TransferTicketScope,
};
pub use exec::{
    CloseSessionResponse, ExecRequest, ExecResponse, ExecResult, HttpProxyRequest,
    HttpProxyResponse, StreamFrame, StreamInputRequest, StreamInputResponse, StreamKillRequest,
    StreamKillResponse, StreamPollRequest, StreamPollResponse, StreamShellRequest,
    StreamStartRequest, StreamStartResponse,
};
pub use fncall::{FnCallArgs, FnCallInvokeRequest, FnCallInvokeResponse, FnCallResult};
pub use fs::{
    BatchFileWriteRequest, BatchFileWriteResponse, DownloadTarRequest, DownloadTarResponse,
    DownloadTarResult, FileDeleteRequest, FileDeleteResponse, FileEntry, FileListRequest,
    FileListResponse, FileReadRequest, FileReadResponse, FileStatRequest, FileStatResponse,
    FileWriteRequest, FileWriteResponse, ListModifiedFilesResponse, ModifiedFileEntry,
    RawFileDownloadOptions, RawFileUploadOptions, TransferTicket, TransferTicketResponse,
};
pub use iam::{
    AuthContext, CreateProjectRequest, CreateProjectResponse, IssueTokenRequest,
    IssueTokenResponse, Project, ProjectQuotas, ProjectUsage, UpdateProjectQuotasRequest,
};
pub use layers::{
    CloneSnapshotRequest, CreateSnapshotRequest, CreateSnapshotResponse, DeleteLayerResponse,
    DeleteSnapshotResponse, ImportOciLayerRequest, LayerInfo, ListLayersResponse,
    ListSnapshotsResponse, OciRuntimeConfig, SnapshotInfo, UploadLayerRequest,
};
pub use microvm_args::MicroVmRunArgs;
/// Type alias for [`MicroVmRunArgs`].
pub type MicroVmArgs = MicroVmRunArgs;
pub use run_args::{CreateSandboxRequest, SandboxRunArgs};
pub use sandbox::{
    BatchStopResult, BatchStopSandboxesResponse, ForkSandboxRequest, ForkSandboxResponse,
    IntoForkRequest, ListSandboxesFilter, ListSandboxesResponse, PackDiffRequest, PackDiffResponse,
    PauseResponse, ResumeResponse, SandboxInfo, StopSandboxResponse, UpdateNetworkRulesRequest,
    UpdateNetworkRulesResponse,
};
pub(crate) use sandbox::{WireForkSandboxResponse, WireSandboxInfo};
pub use vm_args::VmRunArgs;
/// Type alias for [`VmRunArgs`].
pub type FullVmArgs = VmRunArgs;

use crate::constants::{
    DEFAULT_CPU_CORES_LIMIT, DEFAULT_EXEC_TIMEOUT_MS, DEFAULT_HTTP_PROXY_TIMEOUT_MS,
    DEFAULT_INIT_USER, DEFAULT_MAX_STDOUT_BYTES, DEFAULT_MEMORY_LIMIT_MB, DEFAULT_SESSION_ID,
    DEFAULT_TTL_MAX_LIFETIME_SECS, DEFAULT_TTL_RUNNING_STOP_SECS,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

pub(super) fn default_memory_limit_mb() -> u64 {
    DEFAULT_MEMORY_LIMIT_MB
}
pub(super) fn default_cpu_cores_limit() -> u32 {
    DEFAULT_CPU_CORES_LIMIT
}
pub(super) fn default_ttl_running_stop() -> u64 {
    DEFAULT_TTL_RUNNING_STOP_SECS
}
pub(super) fn default_ttl_max_lifetime() -> u64 {
    DEFAULT_TTL_MAX_LIFETIME_SECS
}
pub(super) fn default_init_user() -> String {
    DEFAULT_INIT_USER.to_string()
}
pub(super) fn default_session_id() -> String {
    DEFAULT_SESSION_ID.to_string()
}
pub(super) fn default_exec_timeout_ms() -> u64 {
    DEFAULT_EXEC_TIMEOUT_MS
}
pub(super) fn default_http_proxy_timeout_ms() -> u64 {
    DEFAULT_HTTP_PROXY_TIMEOUT_MS
}
pub(super) fn default_max_stdout_bytes() -> usize {
    DEFAULT_MAX_STDOUT_BYTES
}
pub(super) fn default_true() -> bool {
    true
}
pub(super) fn default_sigkill() -> i32 {
    9
}

pub(crate) fn duration_to_ms(d: Duration) -> u64 {
    if d.is_zero() {
        return 0;
    }
    let ms = d.as_millis();
    if ms == 0 {
        1
    } else {
        ms.min(u64::MAX as u128) as u64
    }
}

fn default_ok_status() -> String {
    "ok".to_string()
}

/// Control-plane liveness response (`GET /healthz`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HealthzResponse {
    #[serde(default = "default_ok_status")]
    pub status: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}
