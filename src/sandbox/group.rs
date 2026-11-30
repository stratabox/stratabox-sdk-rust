use super::{GroupExecRequest, GroupFileWriteRequest, GroupNetworkRulesRequest, Sandbox};
use crate::error::{Result, StrataBoxError};
use crate::models::{
    ExecResponse, FileWriteResponse, ModifiedFileEntry, PauseResponse, ResumeResponse, SandboxInfo,
    SandboxState, StopSandboxResponse, UpdateNetworkRulesResponse,
};
use std::ops::{Deref, Index};
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

/// Batch collection of [`Sandbox`] handles with semaphore-bounded lifecycle and data-plane operations.
#[derive(Debug, Clone, Default)]
pub struct SandboxGroup {
    sandboxes: Vec<Sandbox>,
}

impl SandboxGroup {
    pub fn new(sandboxes: Vec<Sandbox>) -> Self {
        Self { sandboxes }
    }

    pub fn len(&self) -> usize {
        self.sandboxes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sandboxes.is_empty()
    }

    pub fn as_slice(&self) -> &[Sandbox] {
        &self.sandboxes
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Sandbox> {
        self.sandboxes.iter()
    }

    pub fn into_inner(self) -> Vec<Sandbox> {
        self.sandboxes
    }

    /// Concurrently pause all sandboxes in the group, preserving group order.
    pub async fn pause_all(&self, concurrency: usize) -> Result<Vec<PauseResponse>> {
        if self.sandboxes.is_empty() {
            return Ok(Vec::new());
        }
        let sem = Arc::new(Semaphore::new(concurrency.max(1)));
        let mut join_set: JoinSet<Result<(usize, PauseResponse)>> = JoinSet::new();

        for (idx, sbx) in self.sandboxes.iter().cloned().enumerate() {
            let sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let _permit = sem
                    .acquire_owned()
                    .await
                    .map_err(|_| StrataBoxError::internal("pause_all semaphore closed"))?;
                let res = sbx.pause().await?;
                Ok((idx, res))
            });
        }

        let mut ordered: Vec<Option<PauseResponse>> = vec![None; self.sandboxes.len()];
        while let Some(joined) = join_set.join_next().await {
            let (idx, res) = joined
                .map_err(|e| StrataBoxError::internal(format!("pause_all task failed: {e}")))??;
            ordered[idx] = Some(res);
        }
        Ok(ordered.into_iter().map(Option::unwrap).collect())
    }

    /// Concurrently resume all sandboxes in the group, preserving group order.
    pub async fn resume_all(&self, concurrency: usize) -> Result<Vec<ResumeResponse>> {
        if self.sandboxes.is_empty() {
            return Ok(Vec::new());
        }
        let sem = Arc::new(Semaphore::new(concurrency.max(1)));
        let mut join_set: JoinSet<Result<(usize, ResumeResponse)>> = JoinSet::new();

        for (idx, sbx) in self.sandboxes.iter().cloned().enumerate() {
            let sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let _permit = sem
                    .acquire_owned()
                    .await
                    .map_err(|_| StrataBoxError::internal("resume_all semaphore closed"))?;
                let res = sbx.resume().await?;
                Ok((idx, res))
            });
        }

        let mut ordered: Vec<Option<ResumeResponse>> = vec![None; self.sandboxes.len()];
        while let Some(joined) = join_set.join_next().await {
            let (idx, res) = joined
                .map_err(|e| StrataBoxError::internal(format!("resume_all task failed: {e}")))??;
            ordered[idx] = Some(res);
        }
        Ok(ordered.into_iter().map(Option::unwrap).collect())
    }

    /// Concurrently stop all non-stopped sandboxes in the group, ignoring `404 NOT_FOUND`
    /// and preserving group order.
    pub async fn stop_all(&self, concurrency: usize) -> Result<Vec<StopSandboxResponse>> {
        if self.sandboxes.is_empty() {
            return Ok(Vec::new());
        }
        let sem = Arc::new(Semaphore::new(concurrency.max(1)));
        let mut join_set: JoinSet<Result<(usize, StopSandboxResponse)>> = JoinSet::new();

        for (idx, sbx) in self.sandboxes.iter().cloned().enumerate() {
            let sem = Arc::clone(&sem);
            join_set.spawn(async move {
                if sbx.is_stopped() {
                    return Ok((
                        idx,
                        StopSandboxResponse {
                            sandbox_id: sbx.id().to_string(),
                            state: SandboxState::Stopped,
                        },
                    ));
                }
                let _permit = sem
                    .acquire_owned()
                    .await
                    .map_err(|_| StrataBoxError::internal("stop_all semaphore closed"))?;
                if sbx.is_stopped() {
                    return Ok((
                        idx,
                        StopSandboxResponse {
                            sandbox_id: sbx.id().to_string(),
                            state: SandboxState::Stopped,
                        },
                    ));
                }
                match sbx.stop().await {
                    Ok(res) => Ok((idx, res)),
                    Err(StrataBoxError::NotFound { .. }) => {
                        sbx.mark_stopped();
                        Ok((
                            idx,
                            StopSandboxResponse {
                                sandbox_id: sbx.id().to_string(),
                                state: SandboxState::Stopped,
                            },
                        ))
                    }
                    Err(err) => Err(err),
                }
            });
        }

        let mut ordered: Vec<Option<StopSandboxResponse>> = vec![None; self.sandboxes.len()];
        let mut first_err: Option<StrataBoxError> = None;
        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok(Ok((idx, res))) => ordered[idx] = Some(res),
                Ok(Err(err)) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(StrataBoxError::internal(format!(
                            "stop_all task failed: {e}"
                        )));
                    }
                }
            }
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(ordered.into_iter().map(Option::unwrap).collect())
    }

    /// Concurrently execute a broadcast command or per-sandbox commands across all sandboxes in
    /// the group with bounded concurrency, preserving group order and isolating per-sandbox errors.
    pub async fn run_shell_all(
        &self,
        req: impl Into<GroupExecRequest>,
        concurrency: usize,
    ) -> Result<Vec<Result<ExecResponse>>> {
        let resolved = req.into().resolve(self.sandboxes.len())?;
        if self.sandboxes.is_empty() {
            return Ok(Vec::new());
        }

        let sem = Arc::new(Semaphore::new(concurrency.max(1)));
        let mut join_set: JoinSet<(usize, Result<ExecResponse>)> = JoinSet::new();

        for (idx, (sbx, exec_req)) in self.sandboxes.iter().cloned().zip(resolved).enumerate() {
            let sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let res = match sem.acquire_owned().await {
                    Ok(_permit) => sbx.run_shell_with(&exec_req).await,
                    Err(_) => Err(StrataBoxError::internal("run_shell_all semaphore closed")),
                };
                (idx, res)
            });
        }

        let mut ordered: Vec<Option<Result<ExecResponse>>> =
            (0..self.sandboxes.len()).map(|_| None).collect();
        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok((idx, res)) => ordered[idx] = Some(res),
                Err(e) => {
                    return Err(StrataBoxError::internal(format!(
                        "run_shell_all task panicked: {e}"
                    )));
                }
            }
        }
        Ok(ordered.into_iter().map(Option::unwrap).collect())
    }

    /// Concurrently write files across all sandboxes in the group with bounded concurrency,
    /// preserving group order and isolating per-sandbox errors.
    pub async fn write_file_all(
        &self,
        req: GroupFileWriteRequest,
        concurrency: usize,
    ) -> Result<Vec<Result<FileWriteResponse>>> {
        let mode = req.mode;
        let create_dirs = req.create_dirs;
        let append = req.append;
        let chunk_size = req.chunk_size;
        let timeout = req.timeout;
        let resolved = req.resolve(self.sandboxes.len())?;
        if self.sandboxes.is_empty() {
            return Ok(Vec::new());
        }

        let sem = Arc::new(Semaphore::new(concurrency.max(1)));
        let mut join_set: JoinSet<(usize, Result<FileWriteResponse>)> = JoinSet::new();

        for (idx, (sbx, (path, content))) in
            self.sandboxes.iter().cloned().zip(resolved).enumerate()
        {
            let sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let res = match sem.acquire_owned().await {
                    Ok(_permit) => {
                        sbx.write_file_with_options(
                            path,
                            content,
                            mode,
                            create_dirs,
                            append,
                            chunk_size,
                            timeout,
                        )
                        .await
                    }
                    Err(_) => Err(StrataBoxError::internal("write_file_all semaphore closed")),
                };
                (idx, res)
            });
        }

        let mut ordered: Vec<Option<Result<FileWriteResponse>>> =
            (0..self.sandboxes.len()).map(|_| None).collect();
        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok((idx, res)) => ordered[idx] = Some(res),
                Err(e) => {
                    return Err(StrataBoxError::internal(format!(
                        "write_file_all task panicked: {e}"
                    )));
                }
            }
        }
        Ok(ordered.into_iter().map(Option::unwrap).collect())
    }

    /// Concurrently refresh metadata for all sandboxes in the group with bounded concurrency,
    /// preserving group order and isolating per-sandbox errors.
    pub async fn refresh_all(&self, concurrency: usize) -> Vec<Result<SandboxInfo>> {
        if self.sandboxes.is_empty() {
            return Vec::new();
        }
        let sem = Arc::new(Semaphore::new(concurrency.max(1)));
        let mut join_set: JoinSet<(usize, Result<SandboxInfo>)> = JoinSet::new();

        for (idx, sbx) in self.sandboxes.iter().cloned().enumerate() {
            let sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let res = match sem.acquire_owned().await {
                    Ok(_permit) => sbx.refresh().await,
                    Err(_) => Err(StrataBoxError::internal("refresh_all semaphore closed")),
                };
                (idx, res)
            });
        }

        let mut ordered: Vec<Option<Result<SandboxInfo>>> =
            (0..self.sandboxes.len()).map(|_| None).collect();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((idx, res)) = joined {
                ordered[idx] = Some(res);
            }
        }
        ordered
            .into_iter()
            .map(|slot| {
                slot.unwrap_or_else(|| Err(StrataBoxError::internal("refresh_all task failed")))
            })
            .collect()
    }

    /// Concurrently update network rules across all sandboxes in the group with bounded
    /// concurrency, preserving group order and isolating per-sandbox errors.
    pub async fn update_network_rules_all(
        &self,
        req: impl Into<GroupNetworkRulesRequest>,
        concurrency: usize,
    ) -> Result<Vec<Result<UpdateNetworkRulesResponse>>> {
        let resolved = req.into().resolve(self.sandboxes.len())?;
        if self.sandboxes.is_empty() {
            return Ok(Vec::new());
        }

        let sem = Arc::new(Semaphore::new(concurrency.max(1)));
        let mut join_set: JoinSet<(usize, Result<UpdateNetworkRulesResponse>)> = JoinSet::new();

        for (idx, (sbx, rules_req)) in self.sandboxes.iter().cloned().zip(resolved).enumerate() {
            let sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let res = match sem.acquire_owned().await {
                    Ok(_permit) => sbx.update_network_rules(&rules_req).await,
                    Err(_) => Err(StrataBoxError::internal(
                        "update_network_rules_all semaphore closed",
                    )),
                };
                (idx, res)
            });
        }

        let mut ordered: Vec<Option<Result<UpdateNetworkRulesResponse>>> =
            (0..self.sandboxes.len()).map(|_| None).collect();
        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok((idx, res)) => ordered[idx] = Some(res),
                Err(e) => {
                    return Err(StrataBoxError::internal(format!(
                        "update_network_rules_all task panicked: {e}"
                    )));
                }
            }
        }
        Ok(ordered.into_iter().map(Option::unwrap).collect())
    }

    /// Concurrently list modified upperdir files across all sandboxes in the group with bounded
    /// concurrency, preserving group order and isolating per-sandbox errors.
    pub async fn list_modified_files_all(
        &self,
        concurrency: usize,
    ) -> Vec<Result<Vec<ModifiedFileEntry>>> {
        if self.sandboxes.is_empty() {
            return Vec::new();
        }
        let sem = Arc::new(Semaphore::new(concurrency.max(1)));
        let mut join_set: JoinSet<(usize, Result<Vec<ModifiedFileEntry>>)> = JoinSet::new();

        for (idx, sbx) in self.sandboxes.iter().cloned().enumerate() {
            let sem = Arc::clone(&sem);
            join_set.spawn(async move {
                let res = match sem.acquire_owned().await {
                    Ok(_permit) => sbx.list_modified_files().await,
                    Err(_) => Err(StrataBoxError::internal(
                        "list_modified_files_all semaphore closed",
                    )),
                };
                (idx, res)
            });
        }

        let mut ordered: Vec<Option<Result<Vec<ModifiedFileEntry>>>> =
            (0..self.sandboxes.len()).map(|_| None).collect();
        while let Some(joined) = join_set.join_next().await {
            if let Ok((idx, res)) = joined {
                ordered[idx] = Some(res);
            }
        }
        ordered
            .into_iter()
            .map(|slot| {
                slot.unwrap_or_else(|| {
                    Err(StrataBoxError::internal(
                        "list_modified_files_all task failed",
                    ))
                })
            })
            .collect()
    }
}

impl Deref for SandboxGroup {
    type Target = [Sandbox];

    fn deref(&self) -> &Self::Target {
        &self.sandboxes
    }
}

impl Index<usize> for SandboxGroup {
    type Output = Sandbox;

    fn index(&self, index: usize) -> &Self::Output {
        &self.sandboxes[index]
    }
}

impl IntoIterator for SandboxGroup {
    type Item = Sandbox;
    type IntoIter = std::vec::IntoIter<Sandbox>;

    fn into_iter(self) -> Self::IntoIter {
        self.sandboxes.into_iter()
    }
}

impl<'a> IntoIterator for &'a SandboxGroup {
    type Item = &'a Sandbox;
    type IntoIter = std::slice::Iter<'a, Sandbox>;

    fn into_iter(self) -> Self::IntoIter {
        self.sandboxes.iter()
    }
}
