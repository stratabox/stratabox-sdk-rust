use super::{LocalCluster, DEFAULT_STARTUP_TIMEOUT};
use crate::constants::DEFAULT_STRATABOX_TOKEN;
use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::Duration;

/// Per-edge endpoint entry recorded in [`ClusterReadyManifest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeEndpointEntry {
    pub edge_id: String,
    pub endpoint: String,
    #[serde(default)]
    pub max_sandboxes: u32,
    #[serde(default)]
    pub memory_capacity_mb: u64,
}

/// Ready-file JSON schema written by `stratabox-daemon cluster --ready-file <path>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClusterReadyManifest {
    pub endpoint: String,
    #[serde(default)]
    pub listen_addr: String,
    #[serde(default)]
    pub root_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_3fs_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_erofs_path: Option<PathBuf>,
    #[serde(default)]
    pub edges: Vec<EdgeEndpointEntry>,
}

/// Configuration for launching a [`LocalCluster`].
#[derive(Debug, Clone)]
pub struct LocalClusterConfig {
    /// Number of local edge nodes to spawn (default: `2`).
    pub edges: usize,
    /// Control-plane bind address (default: `"127.0.0.1:0"` for ephemeral port).
    pub listen: String,
    /// Root IAM bearer token configured for the cluster (default: `"stratabox-root-token"`).
    pub root_token: String,
    /// Optional working directory passed via `--work-dir`.
    pub work_dir: Option<PathBuf>,
    /// Optional explicit path to the `stratabox-daemon` binary.
    pub daemon_bin: Option<PathBuf>,
    /// Optional explicit path to the static musl `stratabox-agent` binary.
    pub agent_bin: Option<PathBuf>,
    /// Maximum time to wait for `--ready-file` before aborting (default: `30s`).
    pub startup_timeout: Duration,
    /// Extra CLI arguments appended to `stratabox-daemon cluster ...`.
    pub extra_args: Vec<String>,
}

impl Default for LocalClusterConfig {
    fn default() -> Self {
        Self {
            edges: 2,
            listen: "127.0.0.1:0".to_string(),
            root_token: DEFAULT_STRATABOX_TOKEN.to_string(),
            work_dir: None,
            daemon_bin: None,
            agent_bin: None,
            startup_timeout: DEFAULT_STARTUP_TIMEOUT,
            extra_args: Vec::new(),
        }
    }
}

/// Builder for [`LocalCluster`].
#[derive(Debug, Clone, Default)]
pub struct LocalClusterBuilder {
    config: LocalClusterConfig,
}

impl LocalClusterBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn edges(mut self, edges: usize) -> Self {
        self.config.edges = edges;
        self
    }

    pub fn listen(mut self, listen: impl Into<String>) -> Self {
        self.config.listen = listen.into();
        self
    }

    pub fn root_token(mut self, token: impl Into<String>) -> Self {
        self.config.root_token = token.into();
        self
    }

    pub fn work_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.config.work_dir = Some(dir.into());
        self
    }

    pub fn daemon_bin(mut self, path: impl Into<PathBuf>) -> Self {
        self.config.daemon_bin = Some(path.into());
        self
    }

    pub fn agent_bin(mut self, path: impl Into<PathBuf>) -> Self {
        self.config.agent_bin = Some(path.into());
        self
    }

    pub fn startup_timeout(mut self, timeout: Duration) -> Self {
        self.config.startup_timeout = timeout;
        self
    }

    pub fn extra_arg(mut self, arg: impl Into<String>) -> Self {
        self.config.extra_args.push(arg.into());
        self
    }

    pub fn extra_args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.config
            .extra_args
            .extend(args.into_iter().map(Into::into));
        self
    }

    /// Spawn `stratabox-daemon cluster` and wait until its ready manifest is available.
    pub async fn start(self) -> Result<LocalCluster> {
        LocalCluster::start(self.config).await
    }
}

/// Return a [`LocalClusterBuilder`] with default settings.
pub fn local_cluster() -> LocalClusterBuilder {
    LocalClusterBuilder::new()
}
