use super::{default_true, BackendKind, LayerKind, QoSClass, SnapshotKind, SnapshotRestoreMode};
use crate::encoding::encode_b64;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

fn deserialize_oci_env<'de, D>(
    deserializer: D,
) -> std::result::Result<BTreeMap<String, String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum RawEnv {
        Map(BTreeMap<String, String>),
        List(Vec<String>),
    }

    match Option::<RawEnv>::deserialize(deserializer)? {
        None => Ok(BTreeMap::new()),
        Some(RawEnv::Map(map)) => Ok(map),
        Some(RawEnv::List(entries)) => {
            let mut map = BTreeMap::new();
            for entry in entries {
                if let Some((k, v)) = entry.split_once('=') {
                    if !k.is_empty() {
                        map.insert(k.to_string(), v.to_string());
                    }
                } else if !entry.is_empty() {
                    map.insert(entry, String::new());
                }
            }
            Ok(map)
        }
    }
}

/// Extracted runtime metadata (`Env`, `WorkingDir`, `User`, `Entrypoint`, `Cmd`, `Labels`,
/// `Architecture`, `Os`) from an OCI image config JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OciRuntimeConfig {
    #[serde(default, deserialize_with = "deserialize_oci_env")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default)]
    pub entrypoint: Vec<String>,
    #[serde(default)]
    pub cmd: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<String>,
}

/// Immutable layer metadata (`GET /v1/layers`, `GET /v1/layers/{*id}`, `POST /v1/layers`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerInfo {
    pub layer_id: String,
    #[serde(default)]
    pub kind: LayerKind,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub edge_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oci_config: Option<OciRuntimeConfig>,
}

/// Wire request body for `POST /v1/layers/import_oci`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportOciLayerRequest {
    pub layer_id: String,
    /// `"docker:<ref>"`, local OCI layout dir, or local `docker save` tarball on edge host.
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_ref: Option<String>,
    #[serde(default)]
    pub multi_device: bool,
    #[serde(default = "default_true")]
    pub overwrite: bool,
    #[serde(default = "default_true")]
    pub pull_if_missing: bool,
}

impl ImportOciLayerRequest {
    pub fn new(layer_id: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            layer_id: layer_id.into(),
            source: source.into(),
            image_ref: None,
            multi_device: false,
            overwrite: true,
            pull_if_missing: true,
        }
    }

    pub fn with_image_ref(mut self, image_ref: impl Into<String>) -> Self {
        self.image_ref = Some(image_ref.into());
        self
    }

    pub fn with_multi_device(mut self, enabled: bool) -> Self {
        self.multi_device = enabled;
        self
    }

    pub fn with_overwrite(mut self, overwrite: bool) -> Self {
        self.overwrite = overwrite;
        self
    }

    pub fn with_pull_if_missing(mut self, pull_if_missing: bool) -> Self {
        self.pull_if_missing = pull_if_missing;
        self
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ListLayersResponse {
    #[serde(default)]
    pub layers: Vec<LayerInfo>,
}

/// Wire request body for `POST /v1/layers`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UploadLayerRequest {
    pub layer_id: String,
    #[serde(default)]
    pub kind: LayerKind,
    pub archive_b64: String,
    #[serde(default = "default_true")]
    pub overwrite: bool,
}

impl UploadLayerRequest {
    pub fn from_bytes(
        layer_id: impl Into<String>,
        kind: LayerKind,
        archive_bytes: &[u8],
        overwrite: bool,
    ) -> Self {
        Self {
            layer_id: layer_id.into(),
            kind,
            archive_b64: encode_b64(archive_bytes),
            overwrite,
        }
    }
}

/// Response from `DELETE /v1/layers/{*id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteLayerResponse {
    pub layer_id: String,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub deleted_edges: Vec<String>,
}

/// Metadata for a reusable VM snapshot template stored on an edge node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotInfo {
    pub snapshot_id: String,
    pub source_sandbox_id: String,
    #[serde(default)]
    pub edge_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default)]
    pub backend: BackendKind,
    #[serde(default)]
    pub snapshot_kind: SnapshotKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_snapshot_id: Option<String>,
    #[serde(default)]
    pub mem_size_bytes: u64,
    #[serde(default)]
    pub dirty_bytes: u64,
    #[serde(default)]
    pub memory_limit_mb: u64,
    #[serde(default)]
    pub cpu_cores_limit: u32,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

/// Request body for `POST /v1/sandboxes/{id}/snapshots`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSnapshotRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<String>,
    #[serde(default)]
    pub snapshot_kind: SnapshotKind,
    #[serde(default = "default_true")]
    pub keep_running: bool,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

impl Default for CreateSnapshotRequest {
    fn default() -> Self {
        Self {
            snapshot_id: None,
            snapshot_kind: SnapshotKind::Full,
            keep_running: true,
            labels: BTreeMap::new(),
        }
    }
}

impl CreateSnapshotRequest {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_snapshot_id(mut self, snapshot_id: impl Into<String>) -> Self {
        self.snapshot_id = Some(snapshot_id.into());
        self
    }

    pub fn with_snapshot_kind(mut self, snapshot_kind: SnapshotKind) -> Self {
        self.snapshot_kind = snapshot_kind;
        self
    }

    pub fn with_keep_running(mut self, keep_running: bool) -> Self {
        self.keep_running = keep_running;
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
}

/// Response body for `POST /v1/sandboxes/{id}/snapshots`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSnapshotResponse {
    pub snapshot: SnapshotInfo,
    #[serde(default)]
    pub duration_ms: u64,
}

/// Response body for `GET /v1/snapshots`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSnapshotsResponse {
    #[serde(default)]
    pub snapshots: Vec<SnapshotInfo>,
}

/// Response body for `DELETE /v1/snapshots/{snapshot_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteSnapshotResponse {
    pub snapshot_id: String,
    #[serde(default)]
    pub deleted: bool,
}

/// Request body for `POST /v1/snapshots/{snapshot_id}/clone`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneSnapshotRequest {
    #[serde(default)]
    pub restore_mode: SnapshotRestoreMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_running_stop: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_max_lifetime: Option<u64>,
    #[serde(default)]
    pub network_rules: BTreeMap<String, bool>,
    #[serde(default)]
    pub custom_network_allowlist: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qos_class: Option<QoSClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_auto_pause_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knowledge_cutoff: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked_repos: Vec<String>,
}

impl CloneSnapshotRequest {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_restore_mode(mut self, mode: SnapshotRestoreMode) -> Self {
        self.restore_mode = mode;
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

    pub fn with_ttl_running_stop(mut self, secs: u64) -> Self {
        self.ttl_running_stop = Some(secs);
        self
    }

    pub fn with_ttl_max_lifetime(mut self, secs: u64) -> Self {
        self.ttl_max_lifetime = Some(secs);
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

    pub fn with_qos_class(mut self, qos_class: QoSClass) -> Self {
        self.qos_class = Some(qos_class);
        self
    }

    pub fn with_idle_auto_pause_ms(mut self, ms: u64) -> Self {
        self.idle_auto_pause_ms = Some(ms);
        self
    }

    pub fn with_knowledge_cutoff(mut self, cutoff: impl Into<String>) -> Self {
        self.knowledge_cutoff = Some(cutoff.into());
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
}
