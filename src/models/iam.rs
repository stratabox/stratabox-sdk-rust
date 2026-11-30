use super::{BackendKind, Permission};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectQuotas {
    #[serde(default)]
    pub max_cpu_cores: u32,
    #[serde(default)]
    pub max_memory_mb: u64,
    #[serde(default)]
    pub max_sandboxes_total: u32,
    #[serde(default)]
    pub max_sandboxes_per_backend: BTreeMap<BackendKind, u32>,
}

impl ProjectQuotas {
    pub fn new(max_cpu_cores: u32, max_memory_mb: u64, max_sandboxes_total: u32) -> Self {
        Self {
            max_cpu_cores,
            max_memory_mb,
            max_sandboxes_total,
            max_sandboxes_per_backend: BTreeMap::new(),
        }
    }

    /// Construct a zeroed quota envelope.
    pub fn zero() -> Self {
        Self::default()
    }

    /// Construct an effectively unlimited quota envelope.
    pub fn unlimited() -> Self {
        let mut per_backend = BTreeMap::new();
        for b in BackendKind::ALL {
            per_backend.insert(b, u32::MAX / 2);
        }
        Self {
            max_cpu_cores: u32::MAX / 2,
            max_memory_mb: u64::MAX / 2,
            max_sandboxes_total: u32::MAX / 2,
            max_sandboxes_per_backend: per_backend,
        }
    }

    /// Set the maximum CPU cores quota.
    pub fn with_max_cpu_cores(mut self, max_cpu_cores: u32) -> Self {
        self.max_cpu_cores = max_cpu_cores;
        self
    }

    /// Set the maximum memory quota in MiB.
    pub fn with_max_memory_mb(mut self, max_memory_mb: u64) -> Self {
        self.max_memory_mb = max_memory_mb;
        self
    }

    /// Set the maximum total concurrent sandboxes quota.
    pub fn with_max_sandboxes_total(mut self, max_sandboxes_total: u32) -> Self {
        self.max_sandboxes_total = max_sandboxes_total;
        self
    }

    pub fn with_backend_limit(mut self, backend: BackendKind, limit: u32) -> Self {
        self.max_sandboxes_per_backend.insert(backend, limit);
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectUsage {
    #[serde(default)]
    pub cpu_cores_used: u32,
    #[serde(default)]
    pub memory_mb_used: u64,
    #[serde(default)]
    pub sandboxes_total: u32,
    #[serde(default)]
    pub sandboxes_per_backend: BTreeMap<BackendKind, u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub project_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_project_id: Option<String>,
    #[serde(default)]
    pub children_ids: Vec<String>,
    #[serde(default)]
    pub permissions: BTreeSet<Permission>,
    #[serde(default)]
    pub quotas: ProjectQuotas,
    #[serde(default)]
    pub self_usage: ProjectUsage,
    #[serde(default)]
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthContext {
    pub token_id: String,
    pub principal: String,
    pub project_id: String,
    #[serde(default)]
    pub permissions: BTreeSet<Permission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateProjectRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_project_id: Option<String>,
    pub quotas: ProjectQuotas,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<BTreeSet<Permission>>,
    #[serde(default)]
    pub issue_initial_token: bool,
}

impl CreateProjectRequest {
    pub fn new(name: impl Into<String>, quotas: ProjectQuotas) -> Self {
        Self {
            project_id: None,
            name: name.into(),
            parent_project_id: None,
            quotas,
            permissions: None,
            issue_initial_token: false,
        }
    }

    pub fn with_project_id(mut self, project_id: impl Into<String>) -> Self {
        self.project_id = Some(project_id.into());
        self
    }

    pub fn with_parent_project_id(mut self, parent_project_id: impl Into<String>) -> Self {
        self.parent_project_id = Some(parent_project_id.into());
        self
    }

    pub fn with_permissions<I>(mut self, permissions: I) -> Self
    where
        I: IntoIterator<Item = Permission>,
    {
        self.permissions = Some(permissions.into_iter().collect());
        self
    }

    pub fn with_issue_initial_token(mut self, issue: bool) -> Self {
        self.issue_initial_token = issue;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateProjectResponse {
    pub project: Project,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initial_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProjectQuotasRequest {
    pub quotas: ProjectQuotas,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IssueTokenRequest {
    pub project_id: String,
    pub principal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<BTreeSet<Permission>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_secs: Option<u64>,
}

impl IssueTokenRequest {
    pub fn new(project_id: impl Into<String>, principal: impl Into<String>) -> Self {
        Self {
            project_id: project_id.into(),
            principal: principal.into(),
            permissions: None,
            ttl_secs: None,
        }
    }

    pub fn with_permissions<I>(mut self, permissions: I) -> Self
    where
        I: IntoIterator<Item = Permission>,
    {
        self.permissions = Some(permissions.into_iter().collect());
        self
    }

    pub fn with_ttl_secs(mut self, ttl_secs: u64) -> Self {
        self.ttl_secs = Some(ttl_secs);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueTokenResponse {
    pub token: String,
    pub token_id: String,
    pub auth: AuthContext,
}
