use super::StrataBoxClient;
use crate::constants::{DEFAULT_CREATE_TIMEOUT, DEFAULT_GROUP_CONCURRENCY};
use crate::error::{Result, StrataBoxError};
use crate::models::{ContainerRunArgs, MicroVmRunArgs, SandboxRunArgs, VmRunArgs};
use crate::sandbox::{Sandbox, SandboxGroup};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

/// Specification for homogeneous (`(args, count)`) or heterogeneous (`Vec<args>`) group launches.
#[derive(Debug, Clone)]
pub enum GroupArgs<T> {
    /// Spawn `count` identical copies of `args`.
    Homogeneous { args: T, count: usize },
    /// Spawn one sandbox per element in `items` (preserving order).
    Heterogeneous(Vec<T>),
}

impl<T> GroupArgs<T> {
    pub fn homogeneous(args: T, count: usize) -> Self {
        Self::Homogeneous { args, count }
    }

    pub fn heterogeneous(items: impl IntoIterator<Item = T>) -> Self {
        Self::Heterogeneous(items.into_iter().collect())
    }

    pub(super) fn into_vec(self) -> Vec<T>
    where
        T: Clone,
    {
        match self {
            Self::Homogeneous { args, count } => vec![args; count],
            Self::Heterogeneous(items) => items,
        }
    }
}

impl<T> From<(T, usize)> for GroupArgs<T> {
    fn from((args, count): (T, usize)) -> Self {
        Self::Homogeneous { args, count }
    }
}

impl<T> From<Vec<T>> for GroupArgs<T> {
    fn from(items: Vec<T>) -> Self {
        Self::Heterogeneous(items)
    }
}

impl<T, const N: usize> From<[T; N]> for GroupArgs<T> {
    fn from(items: [T; N]) -> Self {
        Self::Heterogeneous(items.into_iter().collect())
    }
}

/// Execution options for batch `run_*_group` calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupRunOptions {
    /// Maximum concurrent `POST /v1/sandboxes` calls (default `64`).
    pub concurrency: usize,
    /// Per-sandbox creation timeout (default `120s`).
    pub timeout: Duration,
    /// When `true` (default), stop any already-created sandboxes if any member of the group fails.
    pub cleanup_on_error: bool,
}

impl Default for GroupRunOptions {
    fn default() -> Self {
        Self {
            concurrency: DEFAULT_GROUP_CONCURRENCY,
            timeout: DEFAULT_CREATE_TIMEOUT,
            cleanup_on_error: true,
        }
    }
}

impl GroupRunOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_concurrency(mut self, concurrency: usize) -> Self {
        self.concurrency = concurrency;
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn with_cleanup_on_error(mut self, cleanup_on_error: bool) -> Self {
        self.cleanup_on_error = cleanup_on_error;
        self
    }
}

impl StrataBoxClient {
    /// Create a homogeneous or heterogeneous [`SandboxGroup`] across any backend with
    /// semaphore-bounded concurrency and optional rollback (`cleanup_on_error`).
    pub async fn run_sandbox_group(
        &self,
        args: impl Into<GroupArgs<SandboxRunArgs>>,
        opts: GroupRunOptions,
    ) -> Result<SandboxGroup> {
        let items = args.into().into_vec();
        let mut wire_reqs = Vec::with_capacity(items.len());
        for item in &items {
            wire_reqs.push(item.to_wire(Some(opts.timeout))?);
        }

        let total = wire_reqs.len();
        if total == 0 {
            return Ok(SandboxGroup::new(Vec::new()));
        }

        let concurrency = opts.concurrency.max(1);
        let sem = Arc::new(Semaphore::new(concurrency));
        let created_survivors = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut join_set: JoinSet<Result<(usize, Sandbox)>> = JoinSet::new();

        for (idx, wire_req) in wire_reqs.into_iter().enumerate() {
            let client = self.clone();
            let sem = Arc::clone(&sem);
            let survivors = Arc::clone(&created_survivors);
            let timeout = opts.timeout;
            join_set.spawn(async move {
                let _permit = sem.acquire_owned().await.map_err(|_| {
                    StrataBoxError::internal("sandbox group concurrency semaphore closed")
                })?;
                let sbx = client.create_sandbox_from_wire(&wire_req, timeout).await?;
                survivors
                    .lock()
                    .expect("sandbox group survivors lock poisoned")
                    .push(sbx.clone());
                Ok((idx, sbx))
            });
        }

        let mut ordered: Vec<Option<Sandbox>> = vec![None; total];
        let mut first_err: Option<StrataBoxError> = None;

        while let Some(joined) = join_set.join_next().await {
            match joined {
                Ok(Ok((idx, sbx))) => {
                    ordered[idx] = Some(sbx);
                }
                Ok(Err(err)) => {
                    first_err = Some(err);
                    break;
                }
                Err(join_err) => {
                    first_err = Some(StrataBoxError::internal(format!(
                        "sandbox group creation task panicked or was cancelled: {join_err}"
                    )));
                    break;
                }
            }
        }

        if let Some(err) = first_err {
            join_set.abort_all();
            while let Some(joined) = join_set.join_next().await {
                if let Ok(Ok((idx, sbx))) = joined {
                    ordered[idx] = Some(sbx);
                }
            }
            if opts.cleanup_on_error {
                let survivors: Vec<Sandbox> = created_survivors
                    .lock()
                    .expect("sandbox group survivors lock poisoned")
                    .drain(..)
                    .collect();
                if !survivors.is_empty() {
                    let _ = SandboxGroup::new(survivors).stop_all(concurrency).await;
                }
            }
            return Err(err);
        }

        let sandboxes = ordered
            .into_iter()
            .map(|slot| slot.expect("every group task produced a sandbox"))
            .collect();
        Ok(SandboxGroup::new(sandboxes))
    }

    /// Create a homogeneous or heterogeneous group of Container sandboxes.
    pub async fn run_container_group(
        &self,
        args: impl Into<GroupArgs<ContainerRunArgs>>,
        opts: GroupRunOptions,
    ) -> Result<SandboxGroup> {
        let unified: Vec<SandboxRunArgs> =
            args.into().into_vec().into_iter().map(Into::into).collect();
        self.run_sandbox_group(unified, opts).await
    }

    /// Create a homogeneous or heterogeneous group of MicroVM sandboxes.
    pub async fn run_microvm_group(
        &self,
        args: impl Into<GroupArgs<MicroVmRunArgs>>,
        opts: GroupRunOptions,
    ) -> Result<SandboxGroup> {
        let unified: Vec<SandboxRunArgs> =
            args.into().into_vec().into_iter().map(Into::into).collect();
        self.run_sandbox_group(unified, opts).await
    }

    /// Create a homogeneous or heterogeneous group of FullVM sandboxes.
    pub async fn run_vm_group(
        &self,
        args: impl Into<GroupArgs<VmRunArgs>>,
        opts: GroupRunOptions,
    ) -> Result<SandboxGroup> {
        let unified: Vec<SandboxRunArgs> =
            args.into().into_vec().into_iter().map(Into::into).collect();
        self.run_sandbox_group(unified, opts).await
    }
}
