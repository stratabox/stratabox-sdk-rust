use super::{default_exec_timeout_ms, default_max_stdout_bytes, duration_to_ms, GpuMode};
use crate::constants::{DEFAULT_EXEC_TIMEOUT_MS, DEFAULT_MAX_STDOUT_BYTES};
use crate::encoding::{decode_b64, encode_b64};
use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

/// Stateless `FnCall` invocation arguments (`POST /v1/fncall/invoke`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnCallArgs {
    pub language: String,
    pub code: String,
    pub files: BTreeMap<String, String>,
    pub files_b64: BTreeMap<String, String>,
    pub compile_cmd: Option<String>,
    pub run_cmd: Option<String>,
    pub stdin: Option<String>,
    pub use_warm_python: bool,
    pub gpu_mode: GpuMode,
    pub timeout_ms: Option<u64>,
    pub max_output_bytes: usize,
    pub project_id: Option<String>,
    pub task_id: Option<String>,
    pub env: BTreeMap<String, String>,
    pub return_workspace_files: bool,
}

impl Default for FnCallArgs {
    fn default() -> Self {
        Self {
            language: "python".to_string(),
            code: String::new(),
            files: BTreeMap::new(),
            files_b64: BTreeMap::new(),
            compile_cmd: None,
            run_cmd: None,
            stdin: None,
            use_warm_python: false,
            gpu_mode: GpuMode::None,
            timeout_ms: None,
            max_output_bytes: DEFAULT_MAX_STDOUT_BYTES,
            project_id: None,
            task_id: None,
            env: BTreeMap::new(),
            return_workspace_files: false,
        }
    }
}

impl FnCallArgs {
    pub fn new(language: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            language: language.into(),
            code: code.into(),
            ..Self::default()
        }
    }

    pub fn python(code: impl Into<String>) -> Self {
        Self::new("python", code)
    }

    pub fn with_file(mut self, rel_path: impl Into<String>, content: impl Into<String>) -> Self {
        self.files.insert(rel_path.into(), content.into());
        self
    }

    pub fn with_binary_file(mut self, rel_path: impl Into<String>, bytes: &[u8]) -> Self {
        self.files_b64.insert(rel_path.into(), encode_b64(bytes));
        self
    }

    pub fn with_compile_cmd(mut self, cmd: impl Into<String>) -> Self {
        self.compile_cmd = Some(cmd.into());
        self
    }

    pub fn with_run_cmd(mut self, cmd: impl Into<String>) -> Self {
        self.run_cmd = Some(cmd.into());
        self
    }

    pub fn with_stdin(mut self, stdin: impl Into<String>) -> Self {
        self.stdin = Some(stdin.into());
        self
    }

    pub fn with_warm_python(mut self, enabled: bool) -> Self {
        self.use_warm_python = enabled;
        self
    }

    pub fn with_gpu_mode(mut self, gpu_mode: GpuMode) -> Self {
        self.gpu_mode = gpu_mode;
        self
    }

    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.timeout_ms = Some(timeout_ms);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout_ms = Some(duration_to_ms(timeout));
        self
    }

    pub fn with_max_output_bytes(mut self, max_output_bytes: usize) -> Self {
        self.max_output_bytes = max_output_bytes;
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

    pub fn with_return_workspace_files(mut self, enabled: bool) -> Self {
        self.return_workspace_files = enabled;
        self
    }

    pub(crate) fn to_wire(&self, default_timeout: Duration) -> FnCallInvokeRequest {
        let resolved_timeout_ms = match self.timeout_ms {
            Some(ms) if ms > 0 => ms,
            Some(_) => DEFAULT_EXEC_TIMEOUT_MS,
            None => {
                let ms = duration_to_ms(default_timeout);
                if ms == 0 {
                    DEFAULT_EXEC_TIMEOUT_MS
                } else {
                    ms
                }
            }
        };
        FnCallInvokeRequest {
            language: self.language.clone(),
            code: self.code.clone(),
            files: self.files.clone(),
            files_b64: self.files_b64.clone(),
            compile_cmd: self.compile_cmd.clone(),
            run_cmd: self.run_cmd.clone(),
            stdin: self.stdin.clone(),
            use_warm_python: self.use_warm_python,
            gpu_mode: self.gpu_mode,
            timeout_ms: resolved_timeout_ms,
            max_output_bytes: self.max_output_bytes,
            project_id: self.project_id.clone(),
            task_id: self.task_id.clone(),
            env: self.env.clone(),
            return_workspace_files: self.return_workspace_files,
        }
    }
}

/// Wire request body for `POST /v1/fncall/invoke`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FnCallInvokeRequest {
    pub language: String,
    pub code: String,
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub files_b64: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compile_cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    #[serde(default)]
    pub use_warm_python: bool,
    #[serde(default)]
    pub gpu_mode: GpuMode,
    #[serde(default = "default_exec_timeout_ms")]
    pub timeout_ms: u64,
    #[serde(default = "default_max_stdout_bytes")]
    pub max_output_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub return_workspace_files: bool,
}

/// Wire response body for `POST /v1/fncall/invoke`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FnCallInvokeResponse {
    pub exit_code: i32,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub compile_duration_ms: u64,
    #[serde(default)]
    pub run_duration_ms: u64,
    #[serde(default)]
    pub warm_hit: bool,
    #[serde(default)]
    pub edge_id: String,
    /// Number of client-side HTTP retries performed before this invocation succeeded.
    #[serde(default)]
    pub retry_count: u32,
    /// Number of server-side placement retries parsed from `X-StrataBox-Placement-Retries`.
    #[serde(default)]
    pub placement_retries: u32,
    /// Workspace output files returned when `return_workspace_files=true` (`rel_path -> base64`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub output_files_b64: BTreeMap<String, String>,
}

/// Type alias for [`FnCallInvokeResponse`].
pub type FnCallResult = FnCallInvokeResponse;

impl FnCallInvokeResponse {
    /// Returns `true` when `exit_code == 0`.
    pub const fn ok(&self) -> bool {
        self.exit_code == 0
    }

    /// Total invocation duration (`compile_duration_ms + run_duration_ms`).
    pub const fn duration_ms(&self) -> u64 {
        self.compile_duration_ms
            .saturating_add(self.run_duration_ms)
    }

    /// Decode all Base64 entries in `output_files_b64` into raw byte buffers.
    pub fn decode_output_files(&self) -> Result<BTreeMap<String, Vec<u8>>> {
        let mut out = BTreeMap::new();
        for (path, b64) in &self.output_files_b64 {
            out.insert(path.clone(), decode_b64(b64)?);
        }
        Ok(out)
    }
}
