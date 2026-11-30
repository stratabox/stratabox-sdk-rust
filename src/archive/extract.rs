use super::validate::{collect_tar_entries, ValidatedSymlinkEntry, ValidatedTarEntries};
use crate::error::{Result, StrataBoxError};
use flate2::read::GzDecoder;
use std::fs;
use std::path::{Component, Path, PathBuf};

const MAX_SYMLINK_HOPS: usize = 40;

fn reject_existing_symlink_ancestors(
    dest_root: &Path,
    parts: &[String],
    include_leaf: bool,
    leaf_must_be_dir: bool,
    label: &str,
) -> Result<()> {
    let check_len = if include_leaf {
        parts.len()
    } else {
        parts.len().saturating_sub(1)
    };
    let last_idx = parts.len().saturating_sub(1);
    let mut cur = dest_root.to_path_buf();
    for (idx, part) in parts.iter().take(check_len).enumerate() {
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "tar entry traverses pre-existing symlink component {part:?}: {label:?}"
                    )));
                }
                let is_leaf = idx == last_idx;
                if !meta.is_dir() && (!is_leaf || leaf_must_be_dir) {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "tar entry parent component {part:?} is not a directory: {label:?}"
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(err) => {
                return Err(StrataBoxError::internal(format!(
                    "failed inspecting destination path '{}': {err}",
                    cur.display()
                )));
            }
        }
    }
    Ok(())
}

fn ensure_safe_dir(dest_root: &Path, dir_parts: &[String], label: &str) -> Result<PathBuf> {
    let mut cur = dest_root.to_path_buf();
    for part in dir_parts {
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "tar entry traverses symlink component {part:?}: {label:?}"
                    )));
                }
                if !meta.is_dir() {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "tar entry parent component {part:?} is not a directory: {label:?}"
                    )));
                }
                let resolved = fs::canonicalize(&cur).map_err(|e| {
                    StrataBoxError::invalid_argument(format!(
                        "tar entry parent component cannot be resolved safely ({label:?}): {e}"
                    ))
                })?;
                if !resolved.starts_with(dest_root) {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "tar entry escapes destination directory: {label:?}"
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cur).map_err(|e| {
                    StrataBoxError::internal(format!(
                        "failed creating directory '{}': {e}",
                        cur.display()
                    ))
                })?;
            }
            Err(err) => {
                return Err(StrataBoxError::internal(format!(
                    "failed inspecting directory '{}': {err}",
                    cur.display()
                )));
            }
        }
    }
    Ok(cur)
}

fn prepare_target(dest_root: &Path, parts: &[String], label: &str) -> Result<PathBuf> {
    let parent = ensure_safe_dir(dest_root, &parts[..parts.len() - 1], label)?;
    let target = parent.join(&parts[parts.len() - 1]);
    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            fs::remove_file(&target).map_err(|e| {
                StrataBoxError::internal(format!(
                    "failed replacing existing symlink '{}': {e}",
                    target.display()
                ))
            })?;
        } else if meta.is_dir() {
            return Err(StrataBoxError::invalid_argument(format!(
                "tar entry collides with existing directory: {label:?}"
            )));
        }
    }
    Ok(target)
}

/// Resolve a symlink chain (including dangling intra-root targets) within `dest_root`,
/// rejecting escapes above `dest_root` and cycles (`> MAX_SYMLINK_HOPS`).
fn verify_symlink_stays_within(
    dest_root: &Path,
    symlink_parts: &[String],
    label: &str,
    linkname: &str,
) -> Result<()> {
    let mut stack: Vec<String> = Vec::new();
    let mut pending: Vec<String> = symlink_parts.iter().rev().cloned().collect();
    let mut hops: usize = 0;

    while let Some(component) = pending.pop() {
        match component.as_str() {
            "" | "." => continue,
            ".." => {
                if stack.pop().is_none() {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "unsafe chained symlink escape in tar archive: {label:?} -> {linkname:?}"
                    )));
                }
                continue;
            }
            _ => {}
        }

        stack.push(component);
        let mut candidate = dest_root.to_path_buf();
        for seg in &stack {
            candidate.push(seg);
        }

        match fs::symlink_metadata(&candidate) {
            Ok(meta) if meta.file_type().is_symlink() => {
                hops += 1;
                if hops > MAX_SYMLINK_HOPS {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "unsafe symlink cycle in tar archive: {label:?} -> {linkname:?}"
                    )));
                }
                let raw_target = fs::read_link(&candidate).map_err(|e| {
                    StrataBoxError::invalid_argument(format!(
                        "unreadable symlink target for {label:?}: {e}"
                    ))
                })?;
                if raw_target.is_absolute() {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "unsafe absolute symlink target during resolution: {label:?} -> {}",
                        raw_target.display()
                    )));
                }
                stack.pop();
                let mut target_segs = Vec::new();
                for comp in raw_target.components() {
                    match comp {
                        Component::CurDir => {}
                        Component::ParentDir => target_segs.push("..".to_string()),
                        Component::Normal(os) => {
                            let s = os.to_str().ok_or_else(|| {
                                StrataBoxError::invalid_argument(format!(
                                    "non-UTF-8 symlink component in {label:?}"
                                ))
                            })?;
                            target_segs.push(s.to_string());
                        }
                        Component::RootDir | Component::Prefix(_) => {
                            return Err(StrataBoxError::invalid_argument(format!(
                                "unsafe absolute symlink target during resolution: {label:?}"
                            )));
                        }
                    }
                }
                for seg in target_segs.into_iter().rev() {
                    pending.push(seg);
                }
            }
            Ok(_) => {
                let resolved = fs::canonicalize(&candidate).map_err(|e| {
                    StrataBoxError::invalid_argument(format!(
                        "unresolvable symlink target in tar archive ({label:?} -> {linkname:?}): {e}"
                    ))
                })?;
                if !resolved.starts_with(dest_root) {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "unsafe chained symlink escape in tar archive: {label:?} -> {linkname:?}"
                    )));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err(StrataBoxError::invalid_argument(format!(
                    "unresolvable symlink target in tar archive ({label:?} -> {linkname:?}): {err}"
                )));
            }
        }
    }

    Ok(())
}

/// Safely extract `.tar` or `.tar.gz` bytes into `dest_dir` using two-pass validation.
///
/// Validates all members before writing to disk:
/// - Auto-detects gzip-compressed (`.tar.gz`, magic `0x1f 0x8b`) vs uncompressed `.tar`.
/// - Rejects NUL bytes, backslashes, drive prefixes, absolute paths, and `..` traversal.
/// - Rejects special device entries (`Char`, `Block`, `Fifo`) and unsupported entry types.
/// - Rejects pre-existing symlink ancestors in `dest_dir`.
/// - Confines hardlinks and resolved symlink chains within `dest_dir`, unlinking created
///   symlinks if any chain escapes `dest_dir` or forms a cycle.
/// - Masks extracted file permissions to `mode & 0o777`.
pub fn safe_extract_tar_bytes(archive_bytes: &[u8], dest_dir: impl AsRef<Path>) -> Result<()> {
    let is_gzip = archive_bytes.len() >= 2 && archive_bytes[0] == 0x1f && archive_bytes[1] == 0x8b;

    let ValidatedTarEntries {
        dirs: dir_entries,
        files: file_entries,
        hardlinks: link_entries,
        symlinks: sym_entries,
    } = if is_gzip {
        collect_tar_entries(GzDecoder::new(archive_bytes))?
    } else {
        collect_tar_entries(archive_bytes)?
    };

    let dest = dest_dir.as_ref();
    fs::create_dir_all(dest).map_err(|e| {
        StrataBoxError::internal(format!(
            "failed creating extraction destination '{}': {e}",
            dest.display()
        ))
    })?;
    let dest_root = fs::canonicalize(dest).map_err(|e| {
        StrataBoxError::internal(format!(
            "failed canonicalizing extraction destination '{}': {e}",
            dest.display()
        ))
    })?;

    for d in &dir_entries {
        reject_existing_symlink_ancestors(&dest_root, &d.parts, true, true, &d.raw_name)?;
    }
    for f in &file_entries {
        reject_existing_symlink_ancestors(&dest_root, &f.parts, false, true, &f.raw_name)?;
    }
    for l in &link_entries {
        reject_existing_symlink_ancestors(&dest_root, &l.parts, false, true, &l.raw_name)?;
        reject_existing_symlink_ancestors(&dest_root, &l.target_parts, true, false, &l.raw_target)?;
    }
    for s in &sym_entries {
        reject_existing_symlink_ancestors(&dest_root, &s.parts, false, true, &s.raw_name)?;
    }

    for d in &dir_entries {
        ensure_safe_dir(&dest_root, &d.parts, &d.raw_name)?;
    }

    for f in &file_entries {
        let target = prepare_target(&dest_root, &f.parts, &f.raw_name)?;
        fs::write(&target, &f.data).map_err(|e| {
            StrataBoxError::internal(format!(
                "failed writing extracted file '{}': {e}",
                target.display()
            ))
        })?;
        #[cfg(unix)]
        if f.mode != 0 {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(f.mode & 0o777));
        }
    }

    for l in &link_entries {
        let target = prepare_target(&dest_root, &l.parts, &l.raw_name)?;
        reject_existing_symlink_ancestors(&dest_root, &l.target_parts, true, false, &l.raw_target)?;
        let mut src_target = dest_root.clone();
        for seg in &l.target_parts {
            src_target.push(seg);
        }
        let src_meta = fs::symlink_metadata(&src_target).map_err(|e| {
            StrataBoxError::invalid_argument(format!(
                "unsafe or missing hardlink target in tar archive ({:?} -> {:?}): {e}",
                l.raw_name, l.raw_target
            ))
        })?;
        if src_meta.file_type().is_symlink() || src_meta.is_dir() {
            return Err(StrataBoxError::invalid_argument(format!(
                "unsafe hardlink target in tar archive: {:?} -> {:?}",
                l.raw_name, l.raw_target
            )));
        }
        let resolved_src = fs::canonicalize(&src_target).map_err(|e| {
            StrataBoxError::invalid_argument(format!(
                "unsafe hardlink target in tar archive ({:?} -> {:?}): {e}",
                l.raw_name, l.raw_target
            ))
        })?;
        if !resolved_src.starts_with(&dest_root) {
            return Err(StrataBoxError::invalid_argument(format!(
                "unsafe hardlink escape in tar archive: {:?} -> {:?}",
                l.raw_name, l.raw_target
            )));
        }
        if fs::symlink_metadata(&target).is_ok() {
            fs::remove_file(&target).map_err(|e| {
                StrataBoxError::internal(format!(
                    "failed replacing target before hardlink '{}': {e}",
                    target.display()
                ))
            })?;
        }
        fs::hard_link(&src_target, &target).map_err(|e| {
            StrataBoxError::internal(format!(
                "failed creating hardlink '{}' -> '{}': {e}",
                target.display(),
                src_target.display()
            ))
        })?;
    }

    #[cfg(unix)]
    {
        let mut created_symlinks: Vec<(&ValidatedSymlinkEntry, PathBuf)> = Vec::new();
        for s in &sym_entries {
            let target = match prepare_target(&dest_root, &s.parts, &s.raw_name) {
                Ok(t) => t,
                Err(err) => {
                    for (_, p) in &created_symlinks {
                        let _ = fs::remove_file(p);
                    }
                    return Err(err);
                }
            };
            if fs::symlink_metadata(&target).is_ok() {
                if let Err(e) = fs::remove_file(&target) {
                    for (_, p) in &created_symlinks {
                        let _ = fs::remove_file(p);
                    }
                    return Err(StrataBoxError::internal(format!(
                        "failed replacing target before symlink '{}': {e}",
                        target.display()
                    )));
                }
            }
            if let Err(e) = std::os::unix::fs::symlink(&s.target, &target) {
                for (_, p) in &created_symlinks {
                    let _ = fs::remove_file(p);
                }
                return Err(StrataBoxError::internal(format!(
                    "failed creating symlink '{}' -> '{}': {e}",
                    target.display(),
                    s.target
                )));
            }
            created_symlinks.push((s, target));
        }

        for (s, _) in &created_symlinks {
            if let Err(err) =
                verify_symlink_stays_within(&dest_root, &s.parts, &s.raw_name, &s.target)
            {
                for (_, p) in &created_symlinks {
                    let _ = fs::remove_file(p);
                }
                return Err(err);
            }
        }
    }

    #[cfg(not(unix))]
    if !sym_entries.is_empty() {
        return Err(StrataBoxError::invalid_argument(
            "symlink extraction in tar archives is only supported on Unix platforms",
        ));
    }

    Ok(())
}
