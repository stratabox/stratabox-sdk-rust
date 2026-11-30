use super::pack_dir_to_tar_gz;
use crate::error::{Result, StrataBoxError};
use std::fs;
use std::path::{Path, PathBuf};

/// Input source for layer uploads (`upload_layer_archive`) and batch uploads.
#[derive(Debug, Clone)]
pub enum ArchiveSource {
    /// Raw `.tar`, `.tar.gz`, or `.tar.zst` archive bytes in memory.
    Bytes(Vec<u8>),
    /// Local path pointing to either a directory (packed in-memory as `.tar.gz`) or an archive file.
    Path(PathBuf),
}

impl ArchiveSource {
    pub fn bytes(bytes: impl Into<Vec<u8>>) -> Self {
        Self::Bytes(bytes.into())
    }

    pub fn path(path: impl Into<PathBuf>) -> Self {
        Self::Path(path.into())
    }
}

impl From<Vec<u8>> for ArchiveSource {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Bytes(bytes)
    }
}

impl From<&[u8]> for ArchiveSource {
    fn from(bytes: &[u8]) -> Self {
        Self::Bytes(bytes.to_vec())
    }
}

impl From<PathBuf> for ArchiveSource {
    fn from(path: PathBuf) -> Self {
        Self::Path(path)
    }
}

impl From<&Path> for ArchiveSource {
    fn from(path: &Path) -> Self {
        Self::Path(path.to_path_buf())
    }
}

/// Resolve an [`ArchiveSource`] into raw archive bytes, packing local directories as `.tar.gz`.
pub fn resolve_archive_source(source: ArchiveSource) -> Result<Vec<u8>> {
    match source {
        ArchiveSource::Bytes(bytes) => Ok(bytes),
        ArchiveSource::Path(path) => {
            if !path.exists() {
                return Err(StrataBoxError::not_found(format!(
                    "archive source does not exist: {}",
                    path.display()
                )));
            }
            if path.is_dir() {
                pack_dir_to_tar_gz(&path)
            } else if path.is_file() {
                fs::read(&path).map_err(|e| {
                    StrataBoxError::internal(format!(
                        "failed reading archive file '{}': {e}",
                        path.display()
                    ))
                })
            } else {
                Err(StrataBoxError::invalid_argument(format!(
                    "unsupported archive source path: {}",
                    path.display()
                )))
            }
        }
    }
}
