use crate::constants::{DEFAULT_EXEC_TIMEOUT, DEFAULT_FILE_WRITE_CHUNK_BYTES};
use crate::error::{Result, StrataBoxError};
use crate::models::{ExecRequest, UpdateNetworkRulesRequest};
use std::collections::BTreeMap;
use std::time::Duration;

/// Broadcast or per-sandbox shell execution specification for [`super::SandboxGroup::run_shell_all`].
#[derive(Debug, Clone)]
pub struct GroupExecRequest {
    base: GroupExecBase,
    rollout_ids: Option<Vec<Option<String>>>,
    step_seqs: Option<Vec<Option<u64>>>,
    idempotency_keys: Option<Vec<Option<String>>>,
    stdins: Option<Vec<Option<String>>>,
}

#[derive(Debug, Clone)]
enum GroupExecBase {
    Broadcast(ExecRequest),
    Commands {
        cmds: Vec<String>,
        template: ExecRequest,
    },
    PerSandbox(Vec<ExecRequest>),
}

impl GroupExecRequest {
    /// Broadcast a single command or [`ExecRequest`] to every sandbox in the group.
    pub fn broadcast(req: impl Into<ExecRequest>) -> Self {
        Self {
            base: GroupExecBase::Broadcast(req.into()),
            rollout_ids: None,
            step_seqs: None,
            idempotency_keys: None,
            stdins: None,
        }
    }

    /// Execute distinct shell command strings across sandboxes, sharing any chained options.
    pub fn commands<I, S>(cmds: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            base: GroupExecBase::Commands {
                cmds: cmds.into_iter().map(Into::into).collect(),
                template: ExecRequest::default(),
            },
            rollout_ids: None,
            step_seqs: None,
            idempotency_keys: None,
            stdins: None,
        }
    }

    /// Execute distinct [`ExecRequest`] payloads across sandboxes in group order.
    pub fn per_sandbox(reqs: impl IntoIterator<Item = ExecRequest>) -> Self {
        Self {
            base: GroupExecBase::PerSandbox(reqs.into_iter().collect()),
            rollout_ids: None,
            step_seqs: None,
            idempotency_keys: None,
            stdins: None,
        }
    }

    fn apply_all<F>(&mut self, mut f: F)
    where
        F: FnMut(&mut ExecRequest),
    {
        match &mut self.base {
            GroupExecBase::Broadcast(req) => f(req),
            GroupExecBase::Commands { template, .. } => f(template),
            GroupExecBase::PerSandbox(reqs) => {
                for r in reqs {
                    f(r);
                }
            }
        }
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        let s = session_id.into();
        self.apply_all(|r| r.session_id = s.clone());
        self
    }

    pub fn with_cwd(mut self, cwd: impl Into<String>) -> Self {
        let c = cwd.into();
        self.apply_all(|r| r.cwd = Some(c.clone()));
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        let k = key.into();
        let v = value.into();
        self.apply_all(|r| {
            r.env.insert(k.clone(), v.clone());
        });
        self
    }

    pub fn with_envs(mut self, env: BTreeMap<String, String>) -> Self {
        self.apply_all(|r| r.env = env.clone());
        self
    }

    pub fn with_user(mut self, user: impl Into<String>) -> Self {
        let u = user.into();
        self.apply_all(|r| r.user = Some(u.clone()));
        self
    }

    pub fn with_timeout_ms(mut self, timeout_ms: u64) -> Self {
        self.apply_all(|r| r.timeout_ms = timeout_ms);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        let ms = crate::models::duration_to_ms(timeout);
        self.apply_all(|r| r.timeout_ms = ms);
        self
    }

    pub fn with_max_output_bytes(mut self, max_output_bytes: usize) -> Self {
        self.apply_all(|r| r.max_output_bytes = max_output_bytes);
        self
    }

    pub fn with_background(mut self, background: bool) -> Self {
        self.apply_all(|r| r.background = background);
        self
    }

    pub fn with_stdin(mut self, stdin: impl Into<String>) -> Self {
        let s = stdin.into();
        self.stdins = None;
        self.apply_all(|r| r.stdin = Some(s.clone()));
        self
    }

    pub fn with_stdins<I, S>(mut self, stdins: I) -> Self
    where
        I: IntoIterator<Item = Option<S>>,
        S: Into<String>,
    {
        self.stdins = Some(stdins.into_iter().map(|v| v.map(Into::into)).collect());
        self
    }

    pub fn with_rollout_id(mut self, rollout_id: impl Into<String>) -> Self {
        let s = rollout_id.into();
        self.rollout_ids = None;
        self.apply_all(|r| r.rollout_id = Some(s.clone()));
        self
    }

    pub fn with_rollout_ids<I, S>(mut self, rollout_ids: I) -> Self
    where
        I: IntoIterator<Item = Option<S>>,
        S: Into<String>,
    {
        self.rollout_ids = Some(rollout_ids.into_iter().map(|v| v.map(Into::into)).collect());
        self
    }

    pub fn with_step_seq(mut self, step_seq: u64) -> Self {
        self.step_seqs = None;
        self.apply_all(|r| r.step_seq = Some(step_seq));
        self
    }

    pub fn with_step_seqs<I>(mut self, step_seqs: I) -> Self
    where
        I: IntoIterator<Item = Option<u64>>,
    {
        self.step_seqs = Some(step_seqs.into_iter().collect());
        self
    }

    pub fn with_idempotency_key(mut self, key: impl Into<String>) -> Self {
        let s = key.into();
        self.idempotency_keys = None;
        self.apply_all(|r| r.idempotency_key = Some(s.clone()));
        self
    }

    pub fn with_idempotency_keys<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = Option<S>>,
        S: Into<String>,
    {
        self.idempotency_keys = Some(keys.into_iter().map(|v| v.map(Into::into)).collect());
        self
    }

    pub(super) fn resolve(self, group_len: usize) -> Result<Vec<ExecRequest>> {
        let mut resolved = match self.base {
            GroupExecBase::Broadcast(req) => vec![req; group_len],
            GroupExecBase::Commands { cmds, template } => {
                if cmds.len() != group_len {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "cmds length ({}) must match sandbox group size ({group_len})",
                        cmds.len()
                    )));
                }
                cmds.into_iter()
                    .map(|cmd| {
                        let mut r = template.clone();
                        r.cmd = cmd;
                        r
                    })
                    .collect()
            }
            GroupExecBase::PerSandbox(reqs) => {
                if reqs.len() != group_len {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "requests length ({}) must match sandbox group size ({group_len})",
                        reqs.len()
                    )));
                }
                reqs
            }
        };

        if let Some(rollout_ids) = self.rollout_ids {
            if rollout_ids.len() != group_len {
                return Err(StrataBoxError::invalid_argument(format!(
                    "rollout_id length ({}) must match sandbox group size ({group_len})",
                    rollout_ids.len()
                )));
            }
            for (req, val) in resolved.iter_mut().zip(rollout_ids) {
                req.rollout_id = val;
            }
        }
        if let Some(step_seqs) = self.step_seqs {
            if step_seqs.len() != group_len {
                return Err(StrataBoxError::invalid_argument(format!(
                    "step_seq length ({}) must match sandbox group size ({group_len})",
                    step_seqs.len()
                )));
            }
            for (req, val) in resolved.iter_mut().zip(step_seqs) {
                req.step_seq = val;
            }
        }
        if let Some(keys) = self.idempotency_keys {
            if keys.len() != group_len {
                return Err(StrataBoxError::invalid_argument(format!(
                    "idempotency_key length ({}) must match sandbox group size ({group_len})",
                    keys.len()
                )));
            }
            for (req, val) in resolved.iter_mut().zip(keys) {
                req.idempotency_key = val;
            }
        }
        if let Some(stdins) = self.stdins {
            if stdins.len() != group_len {
                return Err(StrataBoxError::invalid_argument(format!(
                    "stdin length ({}) must match sandbox group size ({group_len})",
                    stdins.len()
                )));
            }
            for (req, val) in resolved.iter_mut().zip(stdins) {
                req.stdin = val;
            }
        }

        Ok(resolved)
    }
}

impl From<&str> for GroupExecRequest {
    fn from(cmd: &str) -> Self {
        Self::broadcast(ExecRequest::new(cmd))
    }
}

impl From<String> for GroupExecRequest {
    fn from(cmd: String) -> Self {
        Self::broadcast(ExecRequest::new(cmd))
    }
}

impl From<ExecRequest> for GroupExecRequest {
    fn from(req: ExecRequest) -> Self {
        Self::broadcast(req)
    }
}

impl From<Vec<ExecRequest>> for GroupExecRequest {
    fn from(reqs: Vec<ExecRequest>) -> Self {
        Self::per_sandbox(reqs)
    }
}

impl From<Vec<String>> for GroupExecRequest {
    fn from(cmds: Vec<String>) -> Self {
        Self::commands(cmds)
    }
}

impl From<Vec<&str>> for GroupExecRequest {
    fn from(cmds: Vec<&str>) -> Self {
        Self::commands(cmds)
    }
}

/// Broadcast or per-sandbox file write specification for [`super::SandboxGroup::write_file_all`].
#[derive(Debug, Clone)]
pub struct GroupFileWriteRequest {
    paths: GroupFilePaths,
    contents: GroupFileContents,
    pub(super) mode: Option<u32>,
    pub(super) create_dirs: bool,
    pub(super) append: bool,
    pub(super) chunk_size: usize,
    pub(super) timeout: Option<Duration>,
}

#[derive(Debug, Clone)]
enum GroupFilePaths {
    Shared(String),
    PerSandbox(Vec<String>),
}

#[derive(Debug, Clone)]
enum GroupFileContents {
    Shared(Vec<u8>),
    PerSandbox(Vec<Vec<u8>>),
}

impl GroupFileWriteRequest {
    /// Broadcast the same `(path, content)` to every sandbox in the group.
    pub fn broadcast(path: impl Into<String>, content: impl AsRef<[u8]>) -> Self {
        Self {
            paths: GroupFilePaths::Shared(path.into()),
            contents: GroupFileContents::Shared(content.as_ref().to_vec()),
            mode: None,
            create_dirs: true,
            append: false,
            chunk_size: DEFAULT_FILE_WRITE_CHUNK_BYTES,
            timeout: Some(DEFAULT_EXEC_TIMEOUT),
        }
    }

    /// Write per-sandbox `contents` to a shared `path` across all sandboxes in group order.
    pub fn shared_path<I, D>(path: impl Into<String>, contents: I) -> Self
    where
        I: IntoIterator<Item = D>,
        D: AsRef<[u8]>,
    {
        Self {
            paths: GroupFilePaths::Shared(path.into()),
            contents: GroupFileContents::PerSandbox(
                contents.into_iter().map(|d| d.as_ref().to_vec()).collect(),
            ),
            mode: None,
            create_dirs: true,
            append: false,
            chunk_size: DEFAULT_FILE_WRITE_CHUNK_BYTES,
            timeout: Some(DEFAULT_EXEC_TIMEOUT),
        }
    }

    /// Write a shared `content` to per-sandbox `paths` in group order.
    pub fn shared_content<I, P>(paths: I, content: impl AsRef<[u8]>) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<String>,
    {
        Self {
            paths: GroupFilePaths::PerSandbox(paths.into_iter().map(Into::into).collect()),
            contents: GroupFileContents::Shared(content.as_ref().to_vec()),
            mode: None,
            create_dirs: true,
            append: false,
            chunk_size: DEFAULT_FILE_WRITE_CHUNK_BYTES,
            timeout: Some(DEFAULT_EXEC_TIMEOUT),
        }
    }

    /// Write 1-to-1 `(path, content)` pairs across sandboxes in group order.
    pub fn per_sandbox<I, P, D>(items: I) -> Self
    where
        I: IntoIterator<Item = (P, D)>,
        P: Into<String>,
        D: AsRef<[u8]>,
    {
        let mut paths = Vec::new();
        let mut contents = Vec::new();
        for (p, d) in items {
            paths.push(p.into());
            contents.push(d.as_ref().to_vec());
        }
        Self {
            paths: GroupFilePaths::PerSandbox(paths),
            contents: GroupFileContents::PerSandbox(contents),
            mode: None,
            create_dirs: true,
            append: false,
            chunk_size: DEFAULT_FILE_WRITE_CHUNK_BYTES,
            timeout: Some(DEFAULT_EXEC_TIMEOUT),
        }
    }

    pub fn with_mode(mut self, mode: u32) -> Self {
        self.mode = Some(mode);
        self
    }

    pub fn with_create_dirs(mut self, create_dirs: bool) -> Self {
        self.create_dirs = create_dirs;
        self
    }

    pub fn with_append(mut self, append: bool) -> Self {
        self.append = append;
        self
    }

    pub fn with_chunk_size(mut self, chunk_size: usize) -> Self {
        self.chunk_size = chunk_size;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub(super) fn resolve(self, group_len: usize) -> Result<Vec<(String, Vec<u8>)>> {
        if self.chunk_size == 0 {
            return Err(StrataBoxError::invalid_argument(
                "chunk_size must be a positive integer",
            ));
        }
        let resolved_paths = match self.paths {
            GroupFilePaths::Shared(p) => vec![p; group_len],
            GroupFilePaths::PerSandbox(ps) => {
                if ps.len() != group_len {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "paths length ({}) must match sandbox group size ({group_len})",
                        ps.len()
                    )));
                }
                ps
            }
        };
        let resolved_contents = match self.contents {
            GroupFileContents::Shared(c) => vec![c; group_len],
            GroupFileContents::PerSandbox(cs) => {
                if cs.len() != group_len {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "contents length ({}) must match sandbox group size ({group_len})",
                        cs.len()
                    )));
                }
                cs
            }
        };
        Ok(resolved_paths.into_iter().zip(resolved_contents).collect())
    }
}

/// Broadcast or per-sandbox network firewall specification for [`super::SandboxGroup::update_network_rules_all`].
#[derive(Debug, Clone)]
pub struct GroupNetworkRulesRequest {
    base: GroupNetworkRulesBase,
    custom_allowlists: Option<Vec<Vec<String>>>,
}

#[derive(Debug, Clone)]
enum GroupNetworkRulesBase {
    Broadcast(UpdateNetworkRulesRequest),
    PerSandbox(Vec<UpdateNetworkRulesRequest>),
}

impl GroupNetworkRulesRequest {
    /// Broadcast a single network rules policy to every sandbox in the group.
    pub fn broadcast(req: UpdateNetworkRulesRequest) -> Self {
        Self {
            base: GroupNetworkRulesBase::Broadcast(req),
            custom_allowlists: None,
        }
    }

    /// Apply distinct [`UpdateNetworkRulesRequest`] policies per sandbox in group order.
    pub fn per_sandbox(reqs: impl IntoIterator<Item = UpdateNetworkRulesRequest>) -> Self {
        Self {
            base: GroupNetworkRulesBase::PerSandbox(reqs.into_iter().collect()),
            custom_allowlists: None,
        }
    }

    /// Override `custom_network_allowlist` with per-sandbox lists matching group size.
    pub fn with_custom_allowlists<I, J, S>(mut self, allowlists: I) -> Self
    where
        I: IntoIterator<Item = J>,
        J: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.custom_allowlists = Some(
            allowlists
                .into_iter()
                .map(|sub| sub.into_iter().map(Into::into).collect())
                .collect(),
        );
        self
    }

    pub(super) fn resolve(self, group_len: usize) -> Result<Vec<UpdateNetworkRulesRequest>> {
        let mut resolved = match self.base {
            GroupNetworkRulesBase::Broadcast(req) => vec![req; group_len],
            GroupNetworkRulesBase::PerSandbox(reqs) => {
                if reqs.len() != group_len {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "network_rules length ({}) must match sandbox group size ({group_len})",
                        reqs.len()
                    )));
                }
                reqs
            }
        };

        if let Some(allowlists) = self.custom_allowlists {
            if allowlists.len() != group_len {
                return Err(StrataBoxError::invalid_argument(format!(
                    "custom_allowlist length ({}) must match sandbox group size ({group_len})",
                    allowlists.len()
                )));
            }
            for (req, allow) in resolved.iter_mut().zip(allowlists) {
                req.custom_network_allowlist = allow;
            }
        }
        Ok(resolved)
    }
}

impl From<UpdateNetworkRulesRequest> for GroupNetworkRulesRequest {
    fn from(req: UpdateNetworkRulesRequest) -> Self {
        Self::broadcast(req)
    }
}

impl From<Vec<UpdateNetworkRulesRequest>> for GroupNetworkRulesRequest {
    fn from(reqs: Vec<UpdateNetworkRulesRequest>) -> Self {
        Self::per_sandbox(reqs)
    }
}
