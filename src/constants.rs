//! Protocol constants, client defaults, and HTTP route paths for StrataBox.

use std::time::Duration;

/// Offline OCI base-layer compaction size threshold: 3 GiB.
pub const COMPACTION_THRESHOLD_BYTES: u64 = 3 * 1024 * 1024 * 1024;

/// On-demand remote fetch and node-local L2 cache chunk size: 256 KiB.
pub const ON_DEMAND_CHUNK_BYTES: usize = 256 * 1024;

/// `virtio-balloon` Free-Page Reporting (FPR) default page order: order 9 = 2 MiB.
pub const BALLOON_FPR_ORDER: u32 = 9;

/// Byte size of an order-9 contiguous physical block (512 * 4 KiB = 2 MiB).
pub const BALLOON_FPR_BLOCK_BYTES: usize = (1usize << BALLOON_FPR_ORDER) * 4096;

/// `virtio-pmem` guest `struct page` metadata overhead ratio denominator (`1 / 64`).
pub const VIRTIO_PMEM_STRUCT_PAGE_RATIO_DENOM: u64 = 64;

/// Default per-command stdout/stderr capture limit in `chronus`: 16 MiB.
pub const DEFAULT_MAX_STDOUT_BYTES: usize = 16 * 1024 * 1024;

/// Default file write chunk size for large-file auto-chunking and `upload_file_path`: 16 MiB.
pub const DEFAULT_FILE_WRITE_CHUNK_BYTES: usize = 16 * 1024 * 1024;

/// Default file read chunk size for paginated `read_file` and `download_file_path`: 16 MiB.
pub const DEFAULT_FILE_READ_CHUNK_BYTES: usize = 16 * 1024 * 1024;

/// Maximum binary length-prefixed RPC frame size: 64 MiB.
pub const MAX_RPC_FRAME_BYTES: usize = 64 * 1024 * 1024;

/// On-premise cluster utilization threshold above which cloud bursting activates.
pub const CLOUD_BURST_UTIL_THRESHOLD: f64 = 0.80;

/// Linux XFS extent-swap ioctl command (`0x586d`) blocked by seccomp inside sandboxes.
pub const XFS_IOC_SWAPEXT_CMD: u64 = 0x586d;

/// Default sandbox memory limit (4096 MiB).
pub const DEFAULT_MEMORY_LIMIT_MB: u64 = 4096;

/// Default sandbox CPU cores limit (4 cores).
pub const DEFAULT_CPU_CORES_LIMIT: u32 = 4;

/// Default idle running TTL before automatic stop (300 seconds).
pub const DEFAULT_TTL_RUNNING_STOP_SECS: u64 = 300;

/// Default hard maximum sandbox lifetime cap (14,400 seconds = 4 hours).
pub const DEFAULT_TTL_MAX_LIFETIME_SECS: u64 = 14_400;

/// Default sandbox creation timeout (120,000 ms = 120 seconds).
pub const DEFAULT_CREATE_TIMEOUT_MS: u64 = 120_000;

/// Default shell execution timeout (60,000 ms = 60 seconds).
pub const DEFAULT_EXEC_TIMEOUT_MS: u64 = 60_000;

/// Default in-sandbox HTTP proxy request timeout (30,000 ms = 30 seconds).
pub const DEFAULT_HTTP_PROXY_TIMEOUT_MS: u64 = 30_000;

/// Default HTTP client request timeout (60 seconds).
pub const DEFAULT_CLIENT_TIMEOUT: Duration = Duration::from_secs(60);

/// Default sandbox creation timeout as a [`Duration`] (120 seconds).
pub const DEFAULT_CREATE_TIMEOUT: Duration = Duration::from_millis(DEFAULT_CREATE_TIMEOUT_MS);

/// Default shell execution timeout as a [`Duration`] (60 seconds).
pub const DEFAULT_EXEC_TIMEOUT: Duration = Duration::from_millis(DEFAULT_EXEC_TIMEOUT_MS);

/// Default in-sandbox HTTP proxy timeout as a [`Duration`] (30 seconds).
pub const DEFAULT_HTTP_PROXY_TIMEOUT: Duration =
    Duration::from_millis(DEFAULT_HTTP_PROXY_TIMEOUT_MS);

/// Extra HTTP timeout grace added on top of server-enforced operation timeouts (5 seconds).
pub const DEFAULT_TIMEOUT_GRACE: Duration = Duration::from_secs(5);

/// Default timeout for large OCI image imports and streaming layer uploads (600 seconds).
pub const DEFAULT_LAYER_UPLOAD_TIMEOUT: Duration = Duration::from_secs(600);

/// Default maximum retry attempts for transient `429`/`503` and retryable transport errors.
pub const DEFAULT_MAX_RETRIES: usize = 4;

/// Default exponential backoff base delay (50 ms).
pub const DEFAULT_RETRY_BASE_DELAY: Duration = Duration::from_millis(50);

/// Default exponential backoff maximum cap (2 s).
pub const DEFAULT_RETRY_MAX_DELAY: Duration = Duration::from_secs(2);

/// Default HTTP status codes that trigger client-side backoff retries (`429`, `503`).
pub const DEFAULT_RETRY_STATUSES: &[u16] = &[429, 503];

/// Default maximum idle keep-alive connections per host in the HTTP pool.
pub const DEFAULT_POOL_MAX_IDLE_PER_HOST: usize = 256;

/// Default bounded concurrency for `SandboxGroup` batch operations.
pub const DEFAULT_GROUP_CONCURRENCY: usize = 64;

/// Default initial user inside sandboxes (`"root"`).
pub const DEFAULT_INIT_USER: &str = "root";

/// Default stateful `chronus` session identifier (`"default"`).
pub const DEFAULT_SESSION_ID: &str = "default";

/// Default development root bearer token (`"stratabox-root-token"`).
pub const DEFAULT_ROOT_TOKEN: &str = "stratabox-root-token";

/// Default StrataBox control-plane endpoint URL (`"http://127.0.0.1:18080"`).
pub const DEFAULT_STRATABOX_ENDPOINT: &str = "http://127.0.0.1:18080";

/// Default StrataBox bearer token (alias for [`DEFAULT_ROOT_TOKEN`]).
pub const DEFAULT_STRATABOX_TOKEN: &str = DEFAULT_ROOT_TOKEN;

/// Environment variable overriding the default control-plane endpoint URL.
pub const ENV_STRATABOX_ENDPOINT: &str = "STRATABOX_ENDPOINT";

/// Environment variable overriding the default bearer token.
pub const ENV_STRATABOX_TOKEN: &str = "STRATABOX_TOKEN";

/// Default wildcard subdomain suffix for stateless sandbox port preview URLs (`"sandbox.localhost"`).
pub const DEFAULT_PREVIEW_DOMAIN: &str = "sandbox.localhost";

/// Environment variable overriding the default preview base domain.
pub const ENV_STRATABOX_PREVIEW_DOMAIN: &str = "STRATABOX_PREVIEW_DOMAIN";

/// Environment variable pointing to the `stratabox-daemon` binary for [`crate::LocalCluster`].
pub const ENV_STRATABOX_DAEMON_BIN: &str = "STRATABOX_DAEMON_BIN";

/// Environment variable pointing to the static musl `stratabox-agent` binary for [`crate::LocalCluster`].
pub const ENV_STRATABOX_AGENT_BIN: &str = "STRATABOX_AGENT_BIN";

/// Canonical `SandboxId` prefix (`"stratabox-"`).
pub const SANDBOX_ID_PREFIX: &str = "stratabox-";

pub const ROUTE_HEALTHZ: &str = "/healthz";
pub const ROUTE_METRICS: &str = "/metrics";

pub const ROUTE_IAM_PROJECTS: &str = "/v1/iam/projects";
pub const ROUTE_IAM_TOKENS: &str = "/v1/iam/tokens";
pub const ROUTE_IAM_AUTHORIZE: &str = "/v1/iam/authorize";

pub const ROUTE_WATCHER_FLEET: &str = "/v1/watcher/fleet";
pub const ROUTE_WATCHER_REGISTER_EDGE: &str = "/v1/watcher/edges/register";
pub const ROUTE_PLACEMENT_SELECT: &str = "/v1/placement/select";

pub const ROUTE_SANDBOXES: &str = "/v1/sandboxes";
pub const ROUTE_SNAPSHOTS: &str = "/v1/snapshots";
pub const ROUTE_LAYERS: &str = "/v1/layers";
pub const ROUTE_LAYERS_IMPORT_OCI: &str = "/v1/layers/import_oci";
pub const ROUTE_LAYERS_UPLOAD: &str = "/v1/layers/upload";
pub const ROUTE_FNCALL_INVOKE: &str = "/v1/fncall/invoke";

/// Response header reporting `503 RESOURCE_EXHAUSTED` placement retries performed by `stratabox-control`.
pub const HEADER_PLACEMENT_RETRIES: &str = "x-stratabox-placement-retries";

/// Response header indicating whether a paused sandbox was transparently auto-resumed.
pub const HEADER_AUTO_RESUMED: &str = "x-stratabox-auto-resumed";

/// Response header reporting transparent auto-resume duration in milliseconds.
pub const HEADER_AUTO_RESUME_MS: &str = "x-stratabox-auto-resume-ms";

/// Request header carrying an HMAC-SHA256 direct-edge data-plane transfer ticket.
pub const HEADER_TRANSFER_TICKET: &str = "x-stratabox-transfer-ticket";
