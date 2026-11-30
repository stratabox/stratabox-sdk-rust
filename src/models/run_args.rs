use super::{
    default_cpu_cores_limit, default_init_user, default_memory_limit_mb, default_true,
    default_ttl_max_lifetime, default_ttl_running_stop, duration_to_ms, BackendKind, GpuMode,
    QoSClass, SnapshotRestoreMode,
};
use crate::constants::{
    DEFAULT_CPU_CORES_LIMIT, DEFAULT_INIT_USER, DEFAULT_MEMORY_LIMIT_MB,
    DEFAULT_TTL_MAX_LIFETIME_SECS, DEFAULT_TTL_RUNNING_STOP_SECS,
};
use crate::error::{Result, StrataBoxError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// Wire request body for `POST /v1/sandboxes`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateSandboxRequest {
    #[serde(default)]
    pub backend: BackendKind,
    #[serde(default, alias = "image", skip_serializing_if = "Option::is_none")]
    pub container_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_layer: Option<String>,
    #[serde(default)]
    pub workspace_layers: Vec<String>,
    #[serde(default)]
    pub toolkit_layers: Vec<String>,
    #[serde(default = "default_memory_limit_mb")]
    pub memory_limit_mb: u64,
    #[serde(default = "default_cpu_cores_limit")]
    pub cpu_cores_limit: u32,
    #[serde(default)]
    pub qos_class: QoSClass,
    #[serde(default)]
    pub gpu_mode: GpuMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_count: Option<u32>,
    #[serde(default = "default_ttl_running_stop")]
    pub ttl_running_stop: u64,
    #[serde(default = "default_ttl_max_lifetime")]
    pub ttl_max_lifetime: u64,
    #[serde(default)]
    pub network_rules: BTreeMap<String, bool>,
    #[serde(default)]
    pub custom_network_allowlist: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knowledge_cutoff: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_repos: Vec<String>,
    #[serde(default = "default_init_user")]
    pub init_user: String,
    #[serde(default)]
    pub hardware_tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub enable_docker_disk: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub create_timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_auto_pause_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scratch_quota_mb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_millicores: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dns_servers: Vec<String>,
    #[serde(default = "default_true")]
    pub apply_oci_config: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_snapshot_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_restore_mode: Option<SnapshotRestoreMode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub init_dirs: Vec<String>,
}

impl Default for CreateSandboxRequest {
    fn default() -> Self {
        Self {
            backend: BackendKind::Container,
            container_image: None,
            base_layer: None,
            workspace_layers: Vec::new(),
            toolkit_layers: Vec::new(),
            memory_limit_mb: DEFAULT_MEMORY_LIMIT_MB,
            cpu_cores_limit: DEFAULT_CPU_CORES_LIMIT,
            qos_class: QoSClass::BE,
            gpu_mode: GpuMode::None,
            gpu_count: None,
            ttl_running_stop: DEFAULT_TTL_RUNNING_STOP_SECS,
            ttl_max_lifetime: DEFAULT_TTL_MAX_LIFETIME_SECS,
            network_rules: BTreeMap::new(),
            custom_network_allowlist: Vec::new(),
            knowledge_cutoff: None,
            blocked_repos: Vec::new(),
            init_user: DEFAULT_INIT_USER.to_string(),
            hardware_tags: Vec::new(),
            project_id: None,
            task_id: None,
            env: BTreeMap::new(),
            enable_docker_disk: false,
            create_timeout_ms: None,
            idle_auto_pause_ms: None,
            scratch_quota_mb: None,
            cpu_millicores: None,
            dns_servers: Vec::new(),
            apply_oci_config: true,
            from_snapshot_id: None,
            snapshot_restore_mode: None,
            init_dirs: Vec::new(),
        }
    }
}

impl CreateSandboxRequest {
    /// Returns `base_layer` if set, falling back to `container_image`.
    pub fn effective_base_layer(&self) -> Option<&str> {
        self.base_layer
            .as_deref()
            .or(self.container_image.as_deref())
    }

    /// All immutable layers requested by this sandbox (base + workspaces + toolkits).
    pub fn all_requested_layers(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(base) = self.effective_base_layer() {
            out.push(base.to_string());
        }
        out.extend(self.workspace_layers.iter().cloned());
        out.extend(self.toolkit_layers.iter().cloned());
        out
    }

    /// Effective CPU limit in millicores (`1000 == 1 vCPU`).
    pub fn effective_cpu_millicores(&self) -> u32 {
        self.cpu_millicores
            .filter(|&m| m > 0)
            .unwrap_or_else(|| self.cpu_cores_limit.max(1).saturating_mul(1000))
    }

    /// Effective integer vCPU count (rounded up from `effective_cpu_millicores`, min 1).
    pub fn effective_cpu_cores_ceil(&self) -> u32 {
        self.effective_cpu_millicores().div_ceil(1000).max(1)
    }
}

/// Unified backend-agnostic sandbox creation arguments with builder methods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRunArgs {
    pub backend: BackendKind,
    pub base_layer: Option<String>,
    pub container_image: Option<String>,
    pub vm_image: Option<String>,
    pub workspace_layers: Vec<String>,
    pub toolkit_layers: Vec<String>,
    pub memory_limit_mb: u64,
    pub cpu_cores_limit: u32,
    pub cpu_millicores: Option<u32>,
    pub qos_class: QoSClass,
    pub ttl_running_stop: u64,
    pub ttl_max_lifetime: u64,
    pub idle_auto_pause_ms: Option<u64>,
    pub scratch_quota_mb: Option<u64>,
    pub network_rules: BTreeMap<String, bool>,
    pub custom_network_allowlist: Vec<String>,
    pub dns_servers: Vec<String>,
    pub init_user: String,
    pub hardware_tags: Vec<String>,
    pub project_id: Option<String>,
    pub task_id: Option<String>,
    pub env: BTreeMap<String, String>,
    pub enable_docker_disk: bool,
    pub apply_oci_config: bool,
    pub from_snapshot_id: Option<String>,
    pub snapshot_restore_mode: Option<SnapshotRestoreMode>,
    pub init_dirs: Vec<String>,
    pub create_timeout_ms: Option<u64>,
    pub gpu_mode: GpuMode,
    pub gpu_count: Option<u32>,
    pub knowledge_cutoff: Option<String>,
    pub blocked_repos: Vec<String>,
}

impl Default for SandboxRunArgs {
    fn default() -> Self {
        Self::new(BackendKind::Container)
    }
}

impl SandboxRunArgs {
    /// Create run arguments targeting `backend`.
    pub fn new(backend: BackendKind) -> Self {
        Self {
            backend,
            base_layer: None,
            container_image: None,
            vm_image: None,
            workspace_layers: Vec::new(),
            toolkit_layers: Vec::new(),
            memory_limit_mb: DEFAULT_MEMORY_LIMIT_MB,
            cpu_cores_limit: DEFAULT_CPU_CORES_LIMIT,
            cpu_millicores: None,
            qos_class: QoSClass::BE,
            ttl_running_stop: DEFAULT_TTL_RUNNING_STOP_SECS,
            ttl_max_lifetime: DEFAULT_TTL_MAX_LIFETIME_SECS,
            idle_auto_pause_ms: None,
            scratch_quota_mb: None,
            network_rules: BTreeMap::new(),
            custom_network_allowlist: Vec::new(),
            dns_servers: Vec::new(),
            init_user: DEFAULT_INIT_USER.to_string(),
            hardware_tags: Vec::new(),
            project_id: None,
            task_id: None,
            env: BTreeMap::new(),
            enable_docker_disk: false,
            apply_oci_config: true,
            from_snapshot_id: None,
            snapshot_restore_mode: None,
            init_dirs: Vec::new(),
            create_timeout_ms: None,
            gpu_mode: GpuMode::None,
            gpu_count: None,
            knowledge_cutoff: None,
            blocked_repos: Vec::new(),
        }
    }

    pub fn with_backend(mut self, backend: BackendKind) -> Self {
        self.backend = backend;
        self
    }

    pub fn with_base_layer(mut self, base_layer: impl Into<String>) -> Self {
        self.base_layer = Some(base_layer.into());
        self
    }

    pub fn with_container_image(mut self, image: impl Into<String>) -> Self {
        self.container_image = Some(image.into());
        self
    }

    pub fn with_vm_image(mut self, image: impl Into<String>) -> Self {
        self.vm_image = Some(image.into());
        self
    }

    pub fn with_workspace_layer(mut self, layer: impl Into<String>) -> Self {
        self.workspace_layers.push(layer.into());
        self
    }

    pub fn with_workspace_layers<I, S>(mut self, layers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.workspace_layers = layers.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_toolkit_layer(mut self, layer: impl Into<String>) -> Self {
        self.toolkit_layers.push(layer.into());
        self
    }

    pub fn with_toolkit_layers<I, S>(mut self, layers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.toolkit_layers = layers.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_memory_limit_mb(mut self, memory_limit_mb: u64) -> Self {
        self.memory_limit_mb = memory_limit_mb;
        self
    }

    pub fn with_cpu_cores_limit(mut self, cpu_cores_limit: u32) -> Self {
        self.cpu_cores_limit = cpu_cores_limit;
        self
    }

    pub fn with_qos_class(mut self, qos_class: QoSClass) -> Self {
        self.qos_class = qos_class;
        self
    }

    pub fn with_ttl_running_stop(mut self, secs: u64) -> Self {
        self.ttl_running_stop = secs;
        self
    }

    pub fn with_ttl_max_lifetime(mut self, secs: u64) -> Self {
        self.ttl_max_lifetime = secs;
        self
    }

    pub fn with_idle_auto_pause_ms(mut self, ms: u64) -> Self {
        self.idle_auto_pause_ms = Some(ms);
        self
    }

    pub fn with_network_rule(mut self, target: impl Into<String>, allowed: bool) -> Self {
        self.network_rules.insert(target.into(), allowed);
        self
    }

    pub fn with_network_rules(mut self, rules: BTreeMap<String, bool>) -> Self {
        self.network_rules = rules;
        self
    }

    pub fn with_custom_network_allowlist<I, S>(mut self, allowlist: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.custom_network_allowlist = allowlist.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_init_user(mut self, user: impl Into<String>) -> Self {
        self.init_user = user.into();
        self
    }

    pub fn with_hardware_tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.hardware_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_project_id(mut self, project_id: impl Into<String>) -> Self {
        self.project_id = Some(project_id.into());
        self
    }

    pub fn with_task_id(mut self, task_id: impl Into<String>) -> Self {
        self.task_id = Some(task_id.into());
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    pub fn with_envs(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = env;
        self
    }

    pub fn with_enable_docker_disk(mut self, enabled: bool) -> Self {
        self.enable_docker_disk = enabled;
        self
    }

    pub fn with_cpu_millicores(mut self, millicores: u32) -> Self {
        self.cpu_millicores = Some(millicores);
        self
    }

    pub fn with_scratch_quota_mb(mut self, mb: u64) -> Self {
        self.scratch_quota_mb = Some(mb);
        self
    }

    pub fn with_dns_server(mut self, server: impl Into<String>) -> Self {
        self.dns_servers.push(server.into());
        self
    }

    pub fn with_dns_servers<I, S>(mut self, servers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.dns_servers = servers.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_apply_oci_config(mut self, enabled: bool) -> Self {
        self.apply_oci_config = enabled;
        self
    }

    pub fn with_from_snapshot_id(mut self, snapshot_id: impl Into<String>) -> Self {
        self.from_snapshot_id = Some(snapshot_id.into());
        self
    }

    pub fn with_snapshot_restore_mode(mut self, mode: SnapshotRestoreMode) -> Self {
        self.snapshot_restore_mode = Some(mode);
        self
    }

    pub fn with_init_dir(mut self, dir: impl Into<String>) -> Self {
        self.init_dirs.push(dir.into());
        self
    }

    pub fn with_init_dirs<I, S>(mut self, dirs: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.init_dirs = dirs.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_create_timeout_ms(mut self, ms: u64) -> Self {
        self.create_timeout_ms = Some(ms);
        self
    }

    pub fn with_gpu_mode(mut self, gpu_mode: GpuMode) -> Self {
        self.gpu_mode = gpu_mode;
        self
    }

    pub fn with_gpu_count(mut self, gpu_count: u32) -> Self {
        self.gpu_count = Some(gpu_count);
        self
    }

    pub fn with_knowledge_cutoff(mut self, cutoff: impl Into<String>) -> Self {
        self.knowledge_cutoff = Some(cutoff.into());
        self
    }

    pub fn with_blocked_repo(mut self, repo: impl Into<String>) -> Self {
        self.blocked_repos.push(repo.into());
        self
    }

    pub fn with_blocked_repos<I, S>(mut self, repos: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.blocked_repos = repos.into_iter().map(Into::into).collect();
        self
    }

    /// Convert into the wire [`CreateSandboxRequest`].
    pub fn to_wire(&self, timeout_override: Option<Duration>) -> Result<CreateSandboxRequest> {
        let (wire_cpu_cores, wire_cpu_millicores) = match self.cpu_millicores {
            Some(0) => {
                return Err(StrataBoxError::invalid_argument(
                    "cpu_millicores must be >= 1",
                ));
            }
            Some(m) => (m.div_ceil(1000).max(1), Some(m)),
            None => {
                if self.cpu_cores_limit == 0 {
                    return Err(StrataBoxError::invalid_argument(
                        "cpu_cores_limit must be >= 1",
                    ));
                }
                (
                    self.cpu_cores_limit,
                    Some(self.cpu_cores_limit.saturating_mul(1000)),
                )
            }
        };

        if self.gpu_count == Some(0) {
            return Err(StrataBoxError::invalid_argument("gpu_count must be >= 1"));
        }

        let knowledge_cutoff = match self.knowledge_cutoff {
            Some(ref raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(StrataBoxError::invalid_argument(
                        "knowledge_cutoff must not be empty",
                    ));
                }
                Some(trimmed.to_string())
            }
            None => None,
        };

        let blocked_repos: Vec<String> = self
            .blocked_repos
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        let effective_base = self
            .vm_image
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.base_layer.as_deref().filter(|s| !s.is_empty()))
            .or_else(|| self.container_image.as_deref().filter(|s| !s.is_empty()))
            .unwrap_or_else(|| self.backend.default_base_layer())
            .to_string();

        let container_image = self.container_image.clone().or_else(|| {
            if self.backend == BackendKind::Container {
                Some(effective_base.clone())
            } else {
                None
            }
        });

        let create_timeout_ms = timeout_override
            .map(duration_to_ms)
            .or(self.create_timeout_ms);

        let dns_servers: Vec<String> = self
            .dns_servers
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        let init_dirs: Vec<String> = self
            .init_dirs
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        Ok(CreateSandboxRequest {
            backend: self.backend,
            container_image,
            base_layer: Some(effective_base),
            workspace_layers: self.workspace_layers.clone(),
            toolkit_layers: self.toolkit_layers.clone(),
            memory_limit_mb: self.memory_limit_mb,
            cpu_cores_limit: wire_cpu_cores,
            qos_class: self.qos_class,
            gpu_mode: self.gpu_mode,
            gpu_count: self.gpu_count,
            ttl_running_stop: self.ttl_running_stop,
            ttl_max_lifetime: self.ttl_max_lifetime,
            network_rules: self.network_rules.clone(),
            custom_network_allowlist: self.custom_network_allowlist.clone(),
            knowledge_cutoff,
            blocked_repos,
            init_user: self.init_user.clone(),
            hardware_tags: self.hardware_tags.clone(),
            project_id: self.project_id.clone(),
            task_id: self.task_id.clone(),
            env: self.env.clone(),
            enable_docker_disk: self.enable_docker_disk,
            create_timeout_ms,
            idle_auto_pause_ms: self.idle_auto_pause_ms,
            scratch_quota_mb: self.scratch_quota_mb,
            cpu_millicores: wire_cpu_millicores,
            dns_servers,
            apply_oci_config: self.apply_oci_config,
            from_snapshot_id: self.from_snapshot_id.clone(),
            snapshot_restore_mode: self.snapshot_restore_mode,
            init_dirs,
        })
    }
}

impl From<CreateSandboxRequest> for SandboxRunArgs {
    fn from(req: CreateSandboxRequest) -> Self {
        Self {
            backend: req.backend,
            base_layer: req.base_layer,
            container_image: req.container_image,
            vm_image: None,
            workspace_layers: req.workspace_layers,
            toolkit_layers: req.toolkit_layers,
            memory_limit_mb: req.memory_limit_mb,
            cpu_cores_limit: req.cpu_cores_limit,
            cpu_millicores: req.cpu_millicores,
            qos_class: req.qos_class,
            ttl_running_stop: req.ttl_running_stop,
            ttl_max_lifetime: req.ttl_max_lifetime,
            idle_auto_pause_ms: req.idle_auto_pause_ms,
            scratch_quota_mb: req.scratch_quota_mb,
            network_rules: req.network_rules,
            custom_network_allowlist: req.custom_network_allowlist,
            dns_servers: req.dns_servers,
            init_user: req.init_user,
            hardware_tags: req.hardware_tags,
            project_id: req.project_id,
            task_id: req.task_id,
            env: req.env,
            enable_docker_disk: req.enable_docker_disk,
            apply_oci_config: req.apply_oci_config,
            from_snapshot_id: req.from_snapshot_id,
            snapshot_restore_mode: req.snapshot_restore_mode,
            init_dirs: req.init_dirs,
            create_timeout_ms: req.create_timeout_ms,
            gpu_mode: req.gpu_mode,
            gpu_count: req.gpu_count,
            knowledge_cutoff: req.knowledge_cutoff,
            blocked_repos: req.blocked_repos,
        }
    }
}
