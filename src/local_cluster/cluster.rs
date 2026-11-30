use super::{
    discover_agent_binary, discover_daemon_binary, ClusterReadyManifest, LocalClusterBuilder,
    LocalClusterConfig, DEFAULT_STOP_TIMEOUT, DROP_STOP_TIMEOUT, READY_POLL_INTERVAL,
    SHUTDOWN_POLL_INTERVAL,
};
use crate::client::{StrataBoxClient, StrataBoxClientBuilder};
use crate::constants::DEFAULT_STRATABOX_TOKEN;
use crate::error::{Result, StrataBoxError};
use crate::models::HealthzResponse;
use rand::RngCore;
use std::env;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn create_temp_cluster_dir() -> Result<PathBuf> {
    let base = env::temp_dir();
    let pid = std::process::id();
    for _ in 0..32 {
        let mut rand_bytes = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut rand_bytes);
        let mut hex = String::with_capacity(16);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for b in rand_bytes {
            hex.push(HEX[(b >> 4) as usize] as char);
            hex.push(HEX[(b & 0x0f) as usize] as char);
        }
        let dir = base.join(format!("stratabox-local-cluster-{pid}-{hex}"));
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(StrataBoxError::internal(format!(
                    "failed creating temporary directory '{}': {e}",
                    dir.display()
                )));
            }
        }
    }
    Err(StrataBoxError::internal(
        "failed allocating unique temporary directory for LocalCluster",
    ))
}

pub(super) fn parse_ready_manifest(
    ready_file: &Path,
    fallback_token: &str,
) -> Option<(ClusterReadyManifest, serde_json::Value, String, String)> {
    if !ready_file.is_file() {
        return None;
    }
    let raw = fs::read_to_string(ready_file).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let obj = val.as_object()?;

    let raw_endpoint = obj
        .get("endpoint")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(str::to_string)
        .or_else(|| {
            obj.get("control_url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
        })
        .or_else(|| {
            obj.get("listen_addr")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    if s.starts_with("http://") || s.starts_with("https://") {
                        s.to_string()
                    } else {
                        format!("http://{s}")
                    }
                })
        })?;

    let endpoint = raw_endpoint.trim().trim_end_matches('/').to_string();
    if endpoint.is_empty() {
        return None;
    }

    let token = obj
        .get("root_token")
        .or_else(|| obj.get("token"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_token)
        .to_string();

    let manifest = match serde_json::from_value::<ClusterReadyManifest>(val.clone()) {
        Ok(mut m) => {
            m.endpoint = endpoint.clone();
            if m.root_token.trim().is_empty() {
                m.root_token = token.clone();
            }
            m
        }
        Err(_) => ClusterReadyManifest {
            endpoint: endpoint.clone(),
            listen_addr: obj
                .get("listen_addr")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string(),
            root_token: token.clone(),
            shared_3fs_dir: obj
                .get("shared_3fs_dir")
                .and_then(|v| v.as_str())
                .map(PathBuf::from),
            base_erofs_path: obj
                .get("base_erofs_path")
                .and_then(|v| v.as_str())
                .map(PathBuf::from),
            edges: Vec::new(),
        },
    };

    Some((manifest, val, endpoint, token))
}

fn read_log_tail(log_file: &Path, max_chars: usize) -> String {
    let Ok(bytes) = fs::read(log_file) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let trimmed = text.trim();
    if trimmed.len() <= max_chars {
        return trimmed.to_string();
    }
    let mut start = trimmed.len().saturating_sub(max_chars);
    while start < trimmed.len() && !trimmed.is_char_boundary(start) {
        start += 1;
    }
    trimmed[start..].to_string()
}

fn send_sigterm(child: &Child) {
    #[cfg(unix)]
    {
        let pid = child.id() as libc::pid_t;
        if pid > 0 {
            // SAFETY: sending SIGTERM to the child process spawned by this LocalCluster.
            unsafe {
                libc::kill(pid, libc::SIGTERM);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child;
    }
}

fn kill_process_group(child: &mut Child) {
    let _ = child.kill();
    #[cfg(unix)]
    {
        let pid = child.id() as libc::pid_t;
        if pid > 0 {
            // SAFETY: child was spawned with process_group(0), so -pid targets its process group.
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
    }
}

/// Managed local `stratabox-daemon cluster` subprocess with teardown on [`LocalCluster::shutdown`]
/// and [`Drop`].
#[derive(Debug)]
pub struct LocalCluster {
    child: Option<Child>,
    pub(super) temp_dir: Option<PathBuf>,
    ready_file: Option<PathBuf>,
    log_file: Option<PathBuf>,
    endpoint: String,
    token: String,
    ready_manifest: ClusterReadyManifest,
    raw_manifest: serde_json::Value,
}

impl LocalCluster {
    /// Create a [`LocalClusterBuilder`] with defaults (`edges = 2`, `listen = "127.0.0.1:0"`).
    pub fn builder() -> LocalClusterBuilder {
        LocalClusterBuilder::new()
    }

    /// Start a local cluster with default settings (`2` edges, ephemeral port).
    pub async fn start_default() -> Result<Self> {
        Self::start(LocalClusterConfig::default()).await
    }

    /// Start a local `stratabox-daemon cluster` subprocess and wait for its ready manifest.
    pub async fn start(config: LocalClusterConfig) -> Result<Self> {
        if config.edges < 1 {
            return Err(StrataBoxError::invalid_argument(format!(
                "edges must be >= 1, got {}",
                config.edges
            )));
        }
        if config.startup_timeout.is_zero() {
            return Err(StrataBoxError::invalid_argument(
                "startup_timeout must be > 0",
            ));
        }

        let listen = {
            let s = config.listen.trim();
            if s.is_empty() {
                "127.0.0.1:0".to_string()
            } else {
                s.to_string()
            }
        };
        let root_token = {
            let s = config.root_token.trim();
            if s.is_empty() {
                DEFAULT_STRATABOX_TOKEN.to_string()
            } else {
                s.to_string()
            }
        };

        let daemon_path = discover_daemon_binary(config.daemon_bin.as_deref())?;
        let agent_path = discover_agent_binary(config.agent_bin.as_deref(), Some(&daemon_path))?;

        let temp_dir = create_temp_cluster_dir()?;
        let ready_file = temp_dir.join("ready.json");
        let log_file = temp_dir.join("daemon.log");

        let mut cmd = Command::new(&daemon_path);
        cmd.arg("cluster")
            .arg("--listen")
            .arg(&listen)
            .arg("--edges")
            .arg(config.edges.to_string())
            .arg("--root-token")
            .arg(&root_token)
            .arg("--ready-file")
            .arg(&ready_file);
        if let Some(ref wd) = config.work_dir {
            cmd.arg("--work-dir").arg(wd);
        }
        if let Some(ref ap) = agent_path {
            cmd.arg("--agent-bin").arg(ap);
        }
        if !config.extra_args.is_empty() {
            cmd.args(&config.extra_args);
        }

        let log_out = File::create(&log_file).map_err(|e| {
            let _ = fs::remove_dir_all(&temp_dir);
            StrataBoxError::internal(format!(
                "failed creating daemon log file '{}': {e}",
                log_file.display()
            ))
        })?;
        let log_err = log_out.try_clone().map_err(|e| {
            let _ = fs::remove_dir_all(&temp_dir);
            StrataBoxError::internal(format!("failed cloning daemon log file handle: {e}"))
        })?;

        cmd.stdin(Stdio::null())
            .stdout(Stdio::from(log_out))
            .stderr(Stdio::from(log_err));

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = fs::remove_dir_all(&temp_dir);
                return Err(StrataBoxError::internal(format!(
                    "failed spawning '{}': {e}",
                    daemon_path.display()
                )));
            }
        };

        let mut cluster = Self {
            child: Some(child),
            temp_dir: Some(temp_dir),
            ready_file: Some(ready_file.clone()),
            log_file: Some(log_file.clone()),
            endpoint: String::new(),
            token: root_token.clone(),
            ready_manifest: ClusterReadyManifest {
                endpoint: String::new(),
                listen_addr: String::new(),
                root_token: root_token.clone(),
                shared_3fs_dir: None,
                base_erofs_path: None,
                edges: Vec::new(),
            },
            raw_manifest: serde_json::Value::Null,
        };

        let deadline = Instant::now() + config.startup_timeout;
        loop {
            if let Some((manifest, raw_val, endpoint, token)) =
                parse_ready_manifest(&ready_file, &root_token)
            {
                cluster.ready_manifest = manifest;
                cluster.raw_manifest = raw_val;
                cluster.endpoint = endpoint;
                cluster.token = token;
                return Ok(cluster);
            }

            if let Some(ref mut ch) = cluster.child {
                match ch.try_wait() {
                    Ok(Some(status)) => {
                        let tail = read_log_tail(&log_file, 4000);
                        cluster.shutdown_with_timeout(DROP_STOP_TIMEOUT).await?;
                        let msg = if tail.is_empty() {
                            format!(
                                "stratabox-daemon cluster exited prematurely with status {status}"
                            )
                        } else {
                            format!(
                                "stratabox-daemon cluster exited prematurely with status {status}:\n{tail}"
                            )
                        };
                        return Err(StrataBoxError::internal(msg));
                    }
                    Ok(None) => {}
                    Err(e) => {
                        cluster.shutdown_with_timeout(DROP_STOP_TIMEOUT).await?;
                        return Err(StrataBoxError::internal(format!(
                            "failed polling stratabox-daemon process status: {e}"
                        )));
                    }
                }
            }

            if Instant::now() >= deadline {
                let tail = read_log_tail(&log_file, 4000);
                cluster.shutdown_with_timeout(DROP_STOP_TIMEOUT).await?;
                let secs = config.startup_timeout.as_secs_f64();
                let msg = if tail.is_empty() {
                    format!("stratabox-daemon cluster did not become ready within {secs:.1}s")
                } else {
                    format!(
                        "stratabox-daemon cluster did not become ready within {secs:.1}s:\n{tail}"
                    )
                };
                return Err(StrataBoxError::timeout(msg, None));
            }

            tokio::time::sleep(READY_POLL_INTERVAL).await;
        }
    }

    /// Bound HTTP control-plane endpoint URL (e.g. `"http://127.0.0.1:41235"`).
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Root bearer token configured for this local cluster.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Parsed JSON manifest written by `stratabox-daemon cluster --ready-file`.
    pub fn ready_manifest(&self) -> &ClusterReadyManifest {
        &self.ready_manifest
    }

    /// Raw JSON value of the ready manifest.
    pub fn raw_ready_manifest(&self) -> &serde_json::Value {
        &self.raw_manifest
    }

    /// PID of the running `stratabox-daemon` process, or `None` once stopped.
    pub fn pid(&self) -> Option<u32> {
        self.child.as_ref().map(Child::id)
    }

    /// Returns `true` if the managed daemon process is currently alive.
    pub fn is_running(&mut self) -> bool {
        match self.child.as_mut() {
            Some(ch) => matches!(ch.try_wait(), Ok(None)),
            None => false,
        }
    }

    /// Create a [`StrataBoxClientBuilder`] bound to this cluster's endpoint and root token.
    pub fn client_builder(&self) -> StrataBoxClientBuilder {
        StrataBoxClient::builder(&self.endpoint).token(&self.token)
    }

    /// Create a [`StrataBoxClient`] bound to this cluster's endpoint and root token.
    pub fn client(&self) -> Result<StrataBoxClient> {
        self.client_builder().build()
    }

    /// Poll `GET /healthz` on the local cluster until healthy or `timeout` elapses.
    pub async fn wait_healthz(&self, timeout: Duration) -> Result<HealthzResponse> {
        let client = self
            .client_builder()
            .max_retries(0)
            .timeout(Duration::from_secs(2))
            .build()?;
        let deadline = Instant::now() + timeout;
        loop {
            match client.healthz().await {
                Ok(resp) => return Ok(resp),
                Err(err) => {
                    if Instant::now() >= deadline {
                        return Err(err);
                    }
                    tokio::time::sleep(READY_POLL_INTERVAL).await;
                }
            }
        }
    }

    fn cleanup_temp_files(&mut self) {
        if let Some(rf) = self.ready_file.take() {
            let _ = fs::remove_file(rf);
        }
        if let Some(dir) = self.temp_dir.take() {
            let _ = fs::remove_dir_all(dir);
        }
        self.log_file = None;
    }

    /// Stop the local cluster (`SIGTERM` -> 5s grace -> `SIGKILL` process group)
    /// and remove temporary files. Idempotent.
    pub async fn shutdown(&mut self) -> Result<()> {
        self.shutdown_with_timeout(DEFAULT_STOP_TIMEOUT).await
    }

    /// Stop the local cluster asynchronously with an explicit graceful shutdown timeout.
    pub async fn shutdown_with_timeout(&mut self, timeout: Duration) -> Result<()> {
        if let Some(mut child) = self.child.take() {
            if matches!(child.try_wait(), Ok(None)) {
                send_sigterm(&child);
                let deadline = Instant::now() + timeout;
                while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    tokio::time::sleep(SHUTDOWN_POLL_INTERVAL.min(remaining)).await;
                }
                if matches!(child.try_wait(), Ok(None)) {
                    kill_process_group(&mut child);
                    let _ = child.wait();
                }
            } else {
                let _ = child.wait();
            }
        }
        self.cleanup_temp_files();
        Ok(())
    }

    /// Synchronously stop the local cluster (used by [`Drop`]).
    pub fn shutdown_sync(&mut self, timeout: Duration) {
        if let Some(mut child) = self.child.take() {
            if matches!(child.try_wait(), Ok(None)) {
                send_sigterm(&child);
                let deadline = Instant::now() + timeout;
                while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
                    std::thread::sleep(SHUTDOWN_POLL_INTERVAL);
                }
                if matches!(child.try_wait(), Ok(None)) {
                    kill_process_group(&mut child);
                    let _ = child.wait();
                }
            } else {
                let _ = child.wait();
            }
        }
        self.cleanup_temp_files();
    }
}

impl Drop for LocalCluster {
    fn drop(&mut self) {
        if self.child.is_some() || self.temp_dir.is_some() {
            self.shutdown_sync(DROP_STOP_TIMEOUT);
        }
    }
}
