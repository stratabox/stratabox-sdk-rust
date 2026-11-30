//! # StrataBox Rust SDK (`stratabox-sdk`)
//!
//! Async Rust client library for StrataBox elastic sandboxes (`Container`, `MicroVm`, `FullVm`,
//! and stateless `FnCall`).
//!
//! ## Overview
//! - **Multi-backend client**: Manage `Container`, `MicroVm`, `FullVm`, and `FnCall` workloads
//!   through [`StrataBoxClient`].
//! - **HTTP transport**: Automatic `429`/`503` retries with `Retry-After` handling and
//!   equal-jitter exponential backoff, keep-alive connection pooling (`256`), and `.no_proxy()`
//!   enabled by default.
//! - **Batch orchestration**: [`SandboxGroup`] provisions homogeneous or heterogeneous groups with
//!   semaphore-bounded concurrency and optional rollback on partial failure.
//! - **Data and control planes**: Stateful shell execution, interactive streaming I/O, sandbox
//!   filesystem operations and upperdir diffs, `.tar.gz` directory and layer uploads, VM snapshots,
//!   in-sandbox HTTP proxy, pause/resume, `pack_diff`, firewall rules, IAM, and fleet routing.
//!
//! ## Quick Example
//! ```no_run
//! use stratabox_sdk::{ContainerRunArgs, QoSClass, StrataBoxClient};
//!
//! # async fn example() -> stratabox_sdk::Result<()> {
//! // Auto-reads STRATABOX_ENDPOINT (default http://127.0.0.1:18080) & STRATABOX_TOKEN
//! let client = StrataBoxClient::from_env()?;
//!
//! let sbx = client
//!     .run_container(
//!         ContainerRunArgs::new()
//!             .with_base_layer("base:default")
//!             .with_qos_class(QoSClass::BE)
//!             .with_idle_auto_pause_ms(30_000)
//!             .with_init_dirs(["/logs/agent", "/artifacts"]),
//!     )
//!     .await?;
//!
//! let out = sbx.run_shell("echo 'hello from stratabox'").await?;
//! println!("exit={} stdout={}", out.exit_code, out.stdout.trim());
//!
//! sbx.stop().await?;
//! # Ok(())
//! # }
//! ```

pub mod archive;
pub mod client;
pub mod constants;
mod encoding;
pub mod error;
pub mod id;
pub mod local_cluster;
pub mod models;
pub mod sandbox;

pub use archive::{
    pack_dir_to_tar_gz, resolve_archive_source, safe_extract_tar_bytes, ArchiveSource,
};
pub use client::{GroupArgs, GroupRunOptions, StrataBoxClient, StrataBoxClientBuilder};

/// Type alias for [`StrataBoxClient`].
pub type Client = StrataBoxClient;

pub use constants::{
    DEFAULT_FILE_READ_CHUNK_BYTES, DEFAULT_FILE_WRITE_CHUNK_BYTES, DEFAULT_PREVIEW_DOMAIN,
    DEFAULT_STRATABOX_ENDPOINT, DEFAULT_STRATABOX_TOKEN, ENV_STRATABOX_AGENT_BIN,
    ENV_STRATABOX_DAEMON_BIN, ENV_STRATABOX_ENDPOINT, ENV_STRATABOX_PREVIEW_DOMAIN,
    ENV_STRATABOX_TOKEN, HEADER_TRANSFER_TICKET,
};
pub use error::{ErrorCode, Result, StrataBoxError};
pub use id::{extract_edge_id, parse_sandbox_id, IdParseError, SandboxId, SandboxIdParts};
pub use local_cluster::{
    discover_agent_binary, discover_daemon_binary, local_cluster, ClusterReadyManifest,
    EdgeEndpointEntry, LocalCluster, LocalClusterBuilder, LocalClusterConfig,
};
pub use models::{
    AuthContext, BackendKind, BatchFileWriteRequest, BatchFileWriteResponse, BatchStopResult,
    BatchStopSandboxesResponse, CloneSnapshotRequest, CloseSessionResponse, ContainerArgs,
    ContainerRunArgs, CreateProjectRequest, CreateProjectResponse, CreateSandboxRequest,
    CreateSnapshotRequest, CreateSnapshotResponse, DeleteLayerResponse, DeleteSnapshotResponse,
    DownloadTarRequest, DownloadTarResponse, DownloadTarResult, EdgeHeartbeatSnapshot, ExecRequest,
    ExecResponse, ExecResult, FileChangeKind, FileDeleteRequest, FileDeleteResponse, FileEntry,
    FileListRequest, FileListResponse, FileReadRequest, FileReadResponse, FileStatRequest,
    FileStatResponse, FileWriteRequest, FileWriteResponse, FleetSnapshot, FnCallArgs,
    FnCallInvokeRequest, FnCallInvokeResponse, FnCallResult, ForkSandboxRequest,
    ForkSandboxResponse, FullVmArgs, GpuMode, HealthzResponse, HostResourceMetrics,
    HttpProxyRequest, HttpProxyResponse, ImportOciLayerRequest, IntoForkRequest, IssueTokenRequest,
    IssueTokenResponse, LayerInfo, LayerKind, LayerUploadFormat, ListLayersResponse,
    ListModifiedFilesResponse, ListSandboxesFilter, ListSandboxesResponse, ListSnapshotsResponse,
    MicroVmArgs, MicroVmRunArgs, ModifiedFileEntry, OciRuntimeConfig, PackDiffRequest,
    PackDiffResponse, PauseResponse, Permission, PlacementSelectRequest, PlacementSelectResponse,
    Project, ProjectQuotas, ProjectUsage, QoSClass, RawFileDownloadOptions, RawFileUploadOptions,
    RegisterEdgeRequest, RegisterEdgeResponse, ResumeResponse, SandboxGroupCount, SandboxInfo,
    SandboxRunArgs, SandboxState, SnapshotInfo, SnapshotKind, SnapshotRestoreMode,
    StopSandboxResponse, StreamChannel, StreamFrame, StreamInputRequest, StreamInputResponse,
    StreamKillRequest, StreamKillResponse, StreamPollRequest, StreamPollResponse,
    StreamShellRequest, StreamStartRequest, StreamStartResponse, TransferTicket,
    TransferTicketResponse, TransferTicketScope, UpdateNetworkRulesRequest,
    UpdateNetworkRulesResponse, UpdateProjectQuotasRequest, UploadLayerRequest, VmRunArgs,
};
pub use sandbox::{
    ByteStream, GroupExecRequest, GroupFileWriteRequest, GroupNetworkRulesRequest,
    PtyConnectOptions, PtyEvent, PtyRequest, PtySession, Sandbox, SandboxGroup, ShellStream,
};
