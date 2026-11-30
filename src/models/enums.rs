use crate::error::{Result, StrataBoxError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

/// Sandbox execution backend (`fncall`, `container`, `microvm`, `fullvm`).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    #[serde(alias = "fn_call", alias = "FnCall", alias = "fn", alias = "FNCALL")]
    FnCall,
    #[default]
    #[serde(alias = "Container", alias = "ctr", alias = "CONTAINER")]
    Container,
    #[serde(
        alias = "micro_vm",
        alias = "MicroVm",
        alias = "uvm",
        alias = "MICROVM"
    )]
    MicroVm,
    #[serde(alias = "full_vm", alias = "FullVm", alias = "vm", alias = "FULLVM")]
    FullVm,
}

impl BackendKind {
    /// All four execution backends.
    pub const ALL: [Self; 4] = [Self::FnCall, Self::Container, Self::MicroVm, Self::FullVm];

    /// Short code embedded inside `SandboxId` (`stratabox-<edge_id>-<backend_code>-<uid>`).
    pub const fn short_code(self) -> &'static str {
        match self {
            Self::FnCall => "fn",
            Self::Container => "ctr",
            Self::MicroVm => "uvm",
            Self::FullVm => "vm",
        }
    }

    /// Lowercase wire name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FnCall => "fncall",
            Self::Container => "container",
            Self::MicroVm => "microvm",
            Self::FullVm => "fullvm",
        }
    }

    /// Parse either short code (`fn`, `ctr`, `uvm`, `vm`) or full name (`fncall`, `container`, ...).
    pub fn from_code(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().as_str() {
            "fn" | "fncall" | "fn_call" => Some(Self::FnCall),
            "ctr" | "container" => Some(Self::Container),
            "uvm" | "microvm" | "micro_vm" => Some(Self::MicroVm),
            "vm" | "fullvm" | "full_vm" => Some(Self::FullVm),
            _ => None,
        }
    }

    pub(crate) const fn default_base_layer(self) -> &'static str {
        match self {
            Self::Container | Self::FnCall => "base:default",
            Self::MicroVm => "base:microvm",
            Self::FullVm => "base:fullvm",
        }
    }
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for BackendKind {
    type Err = StrataBoxError;

    fn from_str(s: &str) -> Result<Self> {
        Self::from_code(s)
            .ok_or_else(|| StrataBoxError::invalid_argument(format!("unknown backend '{s}'")))
    }
}

/// CPU Quality-of-Service class (`LS` Latency-Sensitive vs `BE` Best-Effort).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum QoSClass {
    #[serde(alias = "ls", alias = "Ls")]
    LS,
    #[default]
    #[serde(alias = "be", alias = "Be")]
    BE,
}

impl QoSClass {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LS => "LS",
            Self::BE => "BE",
        }
    }
}

impl fmt::Display for QoSClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for QoSClass {
    type Err = StrataBoxError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "LS" => Ok(Self::LS),
            "BE" => Ok(Self::BE),
            _ => Err(StrataBoxError::invalid_argument(format!(
                "qos_class must be 'LS' or 'BE', got '{s}'"
            ))),
        }
    }
}

/// Stateful sandbox lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SandboxState {
    #[serde(alias = "creating", alias = "Creating")]
    Creating,
    #[serde(alias = "running", alias = "Running")]
    Running,
    #[serde(alias = "paused", alias = "Paused")]
    Paused,
    #[serde(alias = "stopping", alias = "Stopping")]
    Stopping,
    #[serde(alias = "stopped", alias = "Stopped")]
    Stopped,
    #[serde(alias = "failed", alias = "Failed")]
    Failed,
}

impl SandboxState {
    /// Returns `true` when the sandbox is in a terminal state (`STOPPED` or `FAILED`).
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Stopped | Self::Failed)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Creating => "CREATING",
            Self::Running => "RUNNING",
            Self::Paused => "PAUSED",
            Self::Stopping => "STOPPING",
            Self::Stopped => "STOPPED",
            Self::Failed => "FAILED",
        }
    }
}

impl fmt::Display for SandboxState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SandboxState {
    type Err = StrataBoxError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "CREATING" => Ok(Self::Creating),
            "RUNNING" => Ok(Self::Running),
            "PAUSED" => Ok(Self::Paused),
            "STOPPING" => Ok(Self::Stopping),
            "STOPPED" => Ok(Self::Stopped),
            "FAILED" => Ok(Self::Failed),
            _ => Err(StrataBoxError::invalid_argument(format!(
                "unknown sandbox state '{s}'"
            ))),
        }
    }
}

/// Immutable EROFS layer classification (`base`, `workspace`, `toolkit`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerKind {
    #[serde(alias = "BASE", alias = "Base")]
    Base,
    #[default]
    #[serde(alias = "WORKSPACE", alias = "Workspace")]
    Workspace,
    #[serde(alias = "TOOLKIT", alias = "Toolkit")]
    Toolkit,
}

impl LayerKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Base => "base",
            Self::Workspace => "workspace",
            Self::Toolkit => "toolkit",
        }
    }
}

impl fmt::Display for LayerKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LayerKind {
    type Err = StrataBoxError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "base" => Ok(Self::Base),
            "workspace" => Ok(Self::Workspace),
            "toolkit" => Ok(Self::Toolkit),
            _ => Err(StrataBoxError::invalid_argument(format!(
                "layer_kind must be 'base', 'workspace', or 'toolkit', got '{s}'"
            ))),
        }
    }
}

/// OverlayFS upperdir file modification kind (`added`, `modified`, `deleted`, `opaque_dir`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileChangeKind {
    Added,
    Modified,
    Deleted,
    OpaqueDir,
}

impl FileChangeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::OpaqueDir => "opaque_dir",
        }
    }
}

impl fmt::Display for FileChangeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// GPU execution mode for stateful `Container` sandboxes and stateless `FnCall` workers (`none`, `shared`, `exclusive_mig`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuMode {
    #[default]
    #[serde(alias = "NONE", alias = "None")]
    None,
    #[serde(alias = "SHARED", alias = "Shared")]
    Shared,
    #[serde(alias = "EXCLUSIVE_MIG", alias = "ExclusiveMig", alias = "mig")]
    ExclusiveMig,
}

impl GpuMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Shared => "shared",
            Self::ExclusiveMig => "exclusive_mig",
        }
    }
}

impl fmt::Display for GpuMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for GpuMode {
    type Err = StrataBoxError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "shared" => Ok(Self::Shared),
            "exclusive_mig" | "mig" => Ok(Self::ExclusiveMig),
            _ => Err(StrataBoxError::invalid_argument(format!(
                "gpu_mode must be 'none', 'shared', or 'exclusive_mig', got '{s}'"
            ))),
        }
    }
}

/// Interactive streaming frame channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamChannel {
    Stdin,
    Stdout,
    Stderr,
    Exit,
    Error,
}

/// Multi-level IAM permissions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Create,
    Delete,
    Pause,
    PackDiff,
    ManageSubproject,
    UpdateNetwork,
    #[serde(alias = "fncall")]
    FnCall,
}

impl Permission {
    /// Complete set of IAM permissions.
    pub fn all() -> BTreeSet<Self> {
        BTreeSet::from([
            Self::Create,
            Self::Delete,
            Self::Pause,
            Self::PackDiff,
            Self::ManageSubproject,
            Self::UpdateNetwork,
            Self::FnCall,
        ])
    }
}

/// VM snapshot granularity (`full` base memory image vs incremental `diff` dirty pages).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SnapshotKind {
    #[default]
    #[serde(alias = "Full", alias = "FULL")]
    Full,
    #[serde(alias = "Diff", alias = "DIFF")]
    Diff,
}

impl SnapshotKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Diff => "diff",
        }
    }
}

impl fmt::Display for SnapshotKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SnapshotKind {
    type Err = StrataBoxError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "full" => Ok(Self::Full),
            "diff" => Ok(Self::Diff),
            _ => Err(StrataBoxError::invalid_argument(format!(
                "snapshot_kind must be 'full' or 'diff', got '{s}'"
            ))),
        }
    }
}

/// Memory restoration backend for VM snapshot resume and cross-sandbox cloning.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SnapshotRestoreMode {
    #[default]
    #[serde(alias = "Auto", alias = "AUTO")]
    Auto,
    #[serde(alias = "File", alias = "FILE")]
    File,
    #[serde(alias = "Uffd", alias = "UFFD")]
    Uffd,
}

impl SnapshotRestoreMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::File => "file",
            Self::Uffd => "uffd",
        }
    }
}

impl fmt::Display for SnapshotRestoreMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SnapshotRestoreMode {
    type Err = StrataBoxError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "file" => Ok(Self::File),
            "uffd" => Ok(Self::Uffd),
            _ => Err(StrataBoxError::invalid_argument(format!(
                "snapshot_restore_mode must be 'auto', 'file', or 'uffd', got '{s}'"
            ))),
        }
    }
}

/// Archive format accepted by `POST /v1/layers/upload`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayerUploadFormat {
    #[default]
    RootfsTar,
    OciTar,
}

impl LayerUploadFormat {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RootfsTar => "rootfs_tar",
            Self::OciTar => "oci_tar",
        }
    }
}

impl fmt::Display for LayerUploadFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LayerUploadFormat {
    type Err = StrataBoxError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "rootfs_tar" => Ok(Self::RootfsTar),
            "oci_tar" => Ok(Self::OciTar),
            _ => Err(StrataBoxError::invalid_argument(format!(
                "format must be 'rootfs_tar' or 'oci_tar', got '{s}'"
            ))),
        }
    }
}

/// Access scope granted to an HMAC-SHA256 direct-edge transfer ticket.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferTicketScope {
    #[serde(alias = "download", alias = "READ")]
    Read,
    #[serde(alias = "upload", alias = "WRITE")]
    Write,
    #[default]
    #[serde(alias = "READ_WRITE")]
    ReadWrite,
}

impl TransferTicketScope {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::ReadWrite => "read_write",
        }
    }
}

impl fmt::Display for TransferTicketScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for TransferTicketScope {
    type Err = StrataBoxError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "read" | "download" => Ok(Self::Read),
            "write" | "upload" => Ok(Self::Write),
            "read_write" => Ok(Self::ReadWrite),
            _ => Err(StrataBoxError::invalid_argument(format!(
                "scope must be 'read', 'write', or 'read_write', got '{s}'"
            ))),
        }
    }
}
