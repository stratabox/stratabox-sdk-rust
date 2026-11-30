use super::{default_true, FileChangeKind};
use crate::encoding::{decode_b64, encode_b64};
use crate::error::{Result, StrataBoxError};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileReadRequest {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes: Option<usize>,
}

impl FileReadRequest {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            offset: None,
            max_bytes: None,
        }
    }

    pub fn with_offset(mut self, offset: u64) -> Self {
        self.offset = Some(offset);
        self
    }

    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = Some(max_bytes);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReadResponse {
    pub path: String,
    pub content_b64: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub truncated: bool,
}

impl FileReadResponse {
    /// Decode the Base64 file contents into raw bytes.
    pub fn decode_bytes(&self) -> Result<Vec<u8>> {
        decode_b64(&self.content_b64)
    }

    /// Decode the Base64 file contents as UTF-8 text.
    pub fn decode_utf8(&self) -> Result<String> {
        let bytes = self.decode_bytes()?;
        String::from_utf8(bytes).map_err(|e| {
            StrataBoxError::internal(format!("file '{}' is not valid UTF-8: {e}", self.path))
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileWriteRequest {
    pub path: String,
    pub content_b64: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<u32>,
    #[serde(default = "default_true")]
    pub create_dirs: bool,
    #[serde(default)]
    pub append: bool,
}

impl FileWriteRequest {
    pub fn from_bytes(path: impl Into<String>, bytes: &[u8]) -> Self {
        Self {
            path: path.into(),
            content_b64: encode_b64(bytes),
            mode: None,
            create_dirs: true,
            append: false,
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileWriteResponse {
    pub path: String,
    pub bytes_written: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileListRequest {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub is_dir: bool,
    #[serde(default)]
    pub is_symlink: bool,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub mode: u32,
    #[serde(default)]
    pub modified_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileListResponse {
    pub path: String,
    #[serde(default)]
    pub entries: Vec<FileEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileStatRequest {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStatResponse {
    pub path: String,
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub is_dir: bool,
    #[serde(default)]
    pub is_file: bool,
    #[serde(default)]
    pub is_symlink: bool,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub mode: u32,
    #[serde(default)]
    pub uid: u32,
    #[serde(default)]
    pub gid: u32,
    #[serde(default)]
    pub modified_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileDeleteRequest {
    pub path: String,
    #[serde(default)]
    pub recursive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDeleteResponse {
    pub path: String,
    #[serde(default)]
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BatchFileWriteRequest {
    #[serde(default)]
    pub files: Vec<FileWriteRequest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tar_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dest_dir: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchFileWriteResponse {
    #[serde(default)]
    pub files_written: usize,
    #[serde(default)]
    pub bytes_written: u64,
}

/// Request body for `POST /v1/sandboxes/{id}/files/download_tar`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadTarRequest {
    pub source_dir: String,
}

impl DownloadTarRequest {
    pub fn new(source_dir: impl Into<String>) -> Self {
        Self {
            source_dir: source_dir.into(),
        }
    }
}

/// Response body for `POST /v1/sandboxes/{id}/files/download_tar`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadTarResponse {
    #[serde(default)]
    pub tar_b64: String,
    #[serde(default)]
    pub file_count: u64,
    #[serde(default)]
    pub total_bytes: u64,
}

/// Type alias for [`DownloadTarResponse`].
pub type DownloadTarResult = DownloadTarResponse;

impl DownloadTarResponse {
    pub fn from_tar_bytes(tar_bytes: &[u8], file_count: u64, total_bytes: u64) -> Self {
        Self {
            tar_b64: encode_b64(tar_bytes),
            file_count,
            total_bytes,
        }
    }

    /// Decode `tar_b64` into raw `.tar` / `.tar.gz` bytes.
    pub fn decode_tar(&self) -> Result<Vec<u8>> {
        decode_b64(&self.tar_b64)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModifiedFileEntry {
    pub path: String,
    pub change: FileChangeKind,
    #[serde(default)]
    pub size_bytes: u64,
}

impl ModifiedFileEntry {
    /// Alias for [`ModifiedFileEntry::change`].
    pub const fn kind(&self) -> FileChangeKind {
        self.change
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListModifiedFilesResponse {
    #[serde(default)]
    pub files: Vec<ModifiedFileEntry>,
}

/// Short-lived HMAC-SHA256 direct-edge data-plane ticket (`POST /v1/sandboxes/{id}/transfer_ticket`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferTicketResponse {
    pub sandbox_id: String,
    pub edge_endpoint: String,
    pub ticket: String,
    #[serde(default)]
    pub expires_at_ms: u64,
}

/// Type alias for [`TransferTicketResponse`].
pub type TransferTicket = TransferTicketResponse;

impl TransferTicketResponse {
    /// Returns `true` if `expires_at_ms > 0` and `now_ms + skew_ms >= expires_at_ms`.
    pub fn is_expired_at(&self, now_ms: u64, skew_ms: u64) -> bool {
        if self.expires_at_ms == 0 {
            return false;
        }
        now_ms.saturating_add(skew_ms) >= self.expires_at_ms
    }

    /// Returns `true` if the ticket is expired relative to current wall-clock time.
    pub fn is_expired(&self) -> bool {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
            .unwrap_or(0);
        self.is_expired_at(now_ms, 0)
    }
}

/// Options for [`crate::Sandbox::upload_file_stream_with_options`] (`PUT .../files/raw`).
#[derive(Debug, Clone)]
pub struct RawFileUploadOptions {
    pub mode: Option<u32>,
    pub create_parents: bool,
    pub append: bool,
    pub direct_edge: bool,
    pub transfer_ticket: Option<TransferTicketResponse>,
    pub timeout: Option<std::time::Duration>,
}

impl Default for RawFileUploadOptions {
    fn default() -> Self {
        Self {
            mode: None,
            create_parents: true,
            append: false,
            direct_edge: false,
            transfer_ticket: None,
            timeout: None,
        }
    }
}

impl RawFileUploadOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_mode(mut self, mode: u32) -> Self {
        self.mode = Some(mode);
        self
    }

    pub fn with_create_parents(mut self, create_parents: bool) -> Self {
        self.create_parents = create_parents;
        self
    }

    pub fn with_append(mut self, append: bool) -> Self {
        self.append = append;
        self
    }

    pub fn with_direct_edge(mut self, direct_edge: bool) -> Self {
        self.direct_edge = direct_edge;
        self
    }

    pub fn with_transfer_ticket(mut self, ticket: TransferTicketResponse) -> Self {
        self.transfer_ticket = Some(ticket);
        self
    }

    pub fn with_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

/// Options for [`crate::Sandbox::download_file_stream_with_options`] (`GET .../files/raw`).
#[derive(Debug, Clone, Default)]
pub struct RawFileDownloadOptions {
    pub offset: Option<u64>,
    pub max_bytes: Option<usize>,
    pub direct_edge: bool,
    pub transfer_ticket: Option<TransferTicketResponse>,
    pub timeout: Option<std::time::Duration>,
}

impl RawFileDownloadOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_offset(mut self, offset: u64) -> Self {
        self.offset = Some(offset);
        self
    }

    pub fn with_max_bytes(mut self, max_bytes: usize) -> Self {
        self.max_bytes = Some(max_bytes);
        self
    }

    pub fn with_direct_edge(mut self, direct_edge: bool) -> Self {
        self.direct_edge = direct_edge;
        self
    }

    pub fn with_transfer_ticket(mut self, ticket: TransferTicketResponse) -> Self {
        self.transfer_ticket = Some(ticket);
        self
    }

    pub fn with_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}
