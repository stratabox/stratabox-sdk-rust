use crate::error::{Result, StrataBoxError};
use flate2::write::GzEncoder;
use flate2::Compression;
use std::fs;
use std::path::{Path, PathBuf};

/// Pack a local directory into an in-memory `.tar.gz` archive with sorted entries.
///
/// Entries are sorted lexicographically by name at each directory level, using relative POSIX
/// paths while preserving file permissions, symlinks (not dereferenced), and empty subdirectories.
pub fn pack_dir_to_tar_gz(dir: impl AsRef<Path>) -> Result<Vec<u8>> {
    let root = dir.as_ref();
    if !root.exists() {
        return Err(StrataBoxError::not_found(format!(
            "directory does not exist: {}",
            root.display()
        )));
    }
    if !root.is_dir() {
        return Err(StrataBoxError::invalid_argument(format!(
            "expected a directory to pack, got: {}",
            root.display()
        )));
    }

    let gz = GzEncoder::new(Vec::new(), Compression::default());
    let mut builder = tar::Builder::new(gz);
    builder.follow_symlinks(false);

    append_dir_sorted(&mut builder, root, root)?;

    let gz = builder.into_inner().map_err(|e| {
        StrataBoxError::internal(format!(
            "failed finalizing tar archive for '{}': {e}",
            root.display()
        ))
    })?;
    gz.finish().map_err(|e| {
        StrataBoxError::internal(format!(
            "failed finalizing gzip stream for '{}': {e}",
            root.display()
        ))
    })
}

fn append_dir_sorted<W: std::io::Write>(
    builder: &mut tar::Builder<W>,
    root: &Path,
    current: &Path,
) -> Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(current)
        .map_err(|e| {
            StrataBoxError::internal(format!(
                "failed reading directory '{}': {e}",
                current.display()
            ))
        })?
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| {
            StrataBoxError::internal(format!(
                "failed iterating directory '{}': {e}",
                current.display()
            ))
        })?
        .into_iter()
        .map(|entry| entry.path())
        .collect();

    entries.sort_by(|a, b| a.file_name().cmp(&b.file_name()));

    for child in entries {
        let rel = child.strip_prefix(root).map_err(|e| {
            StrataBoxError::internal(format!("failed computing relative path: {e}"))
        })?;
        let rel_posix = path_to_posix(rel);
        let meta = fs::symlink_metadata(&child).map_err(|e| {
            StrataBoxError::internal(format!("failed stating '{}': {e}", child.display()))
        })?;

        if meta.file_type().is_symlink() {
            builder
                .append_path_with_name(&child, &rel_posix)
                .map_err(|e| {
                    StrataBoxError::internal(format!(
                        "failed adding symlink '{}' to tar: {e}",
                        child.display()
                    ))
                })?;
        } else if meta.is_dir() {
            builder.append_dir(&rel_posix, &child).map_err(|e| {
                StrataBoxError::internal(format!(
                    "failed adding directory '{}' to tar: {e}",
                    child.display()
                ))
            })?;
            append_dir_sorted(builder, root, &child)?;
        } else {
            builder
                .append_path_with_name(&child, &rel_posix)
                .map_err(|e| {
                    StrataBoxError::internal(format!(
                        "failed adding file '{}' to tar: {e}",
                        child.display()
                    ))
                })?;
        }
    }

    Ok(())
}

fn path_to_posix(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}
