use crate::error::{Result, StrataBoxError};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use tar::EntryType;

pub(super) struct ValidatedDirEntry {
    pub(super) raw_name: String,
    pub(super) parts: Vec<String>,
}

pub(super) struct ValidatedFileEntry {
    pub(super) raw_name: String,
    pub(super) parts: Vec<String>,
    pub(super) mode: u32,
    pub(super) data: Vec<u8>,
}

pub(super) struct ValidatedHardlinkEntry {
    pub(super) raw_name: String,
    pub(super) parts: Vec<String>,
    pub(super) raw_target: String,
    pub(super) target_parts: Vec<String>,
}

pub(super) struct ValidatedSymlinkEntry {
    pub(super) raw_name: String,
    pub(super) parts: Vec<String>,
    pub(super) target: String,
}

pub(super) struct ValidatedTarEntries {
    pub(super) dirs: Vec<ValidatedDirEntry>,
    pub(super) files: Vec<ValidatedFileEntry>,
    pub(super) hardlinks: Vec<ValidatedHardlinkEntry>,
    pub(super) symlinks: Vec<ValidatedSymlinkEntry>,
}

pub(super) fn normalize_tar_member_parts(
    raw_bytes: &[u8],
    kind_label: &str,
) -> Result<Vec<String>> {
    if raw_bytes.contains(&0) {
        return Err(StrataBoxError::invalid_argument(format!(
            "unsafe NUL byte in tar {kind_label}: {:?}",
            String::from_utf8_lossy(raw_bytes)
        )));
    }
    let name = std::str::from_utf8(raw_bytes).map_err(|_| {
        StrataBoxError::invalid_argument(format!(
            "non-UTF-8 tar {kind_label}: {:?}",
            String::from_utf8_lossy(raw_bytes)
        ))
    })?;

    if name.starts_with('/') || name.starts_with('\\') || name.contains('\\') {
        return Err(StrataBoxError::invalid_argument(format!(
            "unsafe absolute or backslash tar {kind_label}: {name:?}"
        )));
    }

    // Reject Windows drive prefixes (e.g. `C:foo`) even on Unix hosts.
    let bytes = name.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(StrataBoxError::invalid_argument(format!(
            "unsafe drive-prefixed tar {kind_label}: {name:?}"
        )));
    }

    if Path::new(name).is_absolute() {
        return Err(StrataBoxError::invalid_argument(format!(
            "unsafe absolute tar {kind_label}: {name:?}"
        )));
    }

    let mut parts = Vec::new();
    for seg in name.split('/') {
        match seg {
            "" | "." => continue,
            ".." => {
                return Err(StrataBoxError::invalid_argument(format!(
                    "unsafe path traversal in tar {kind_label}: {name:?}"
                )));
            }
            other => parts.push(other.to_string()),
        }
    }
    Ok(parts)
}

fn validate_symlink_lexical_target(
    member_name: &str,
    member_parts: &[String],
    raw_link_bytes: &[u8],
) -> Result<String> {
    if raw_link_bytes.contains(&0) {
        return Err(StrataBoxError::invalid_argument(format!(
            "unsafe NUL byte in tar symlink target: {member_name:?}"
        )));
    }
    let linkname = std::str::from_utf8(raw_link_bytes).map_err(|_| {
        StrataBoxError::invalid_argument(format!(
            "non-UTF-8 tar symlink target for {member_name:?}"
        ))
    })?;
    if linkname.is_empty() || linkname.contains('\\') {
        return Err(StrataBoxError::invalid_argument(format!(
            "unsafe symlink target in tar archive: {member_name:?} -> {linkname:?}"
        )));
    }
    let bytes = linkname.as_bytes();
    if linkname.starts_with('/')
        || Path::new(linkname).is_absolute()
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
    {
        return Err(StrataBoxError::invalid_argument(format!(
            "unsafe absolute symlink target in tar archive: {member_name:?} -> {linkname:?}"
        )));
    }

    let mut depth: isize = member_parts.len().saturating_sub(1) as isize;
    for seg in linkname.split('/') {
        match seg {
            "" | "." => continue,
            ".." => {
                depth -= 1;
                if depth < 0 {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "unsafe symlink escape in tar archive: {member_name:?} -> {linkname:?}"
                    )));
                }
            }
            _ => depth += 1,
        }
    }

    Ok(linkname.to_string())
}

pub(super) fn collect_tar_entries<R: Read>(reader: R) -> Result<ValidatedTarEntries> {
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|e| {
        StrataBoxError::invalid_argument(format!("invalid tar archive stream: {e}"))
    })?;

    let mut dir_entries = Vec::new();
    let mut file_entries = Vec::new();
    let mut link_entries = Vec::new();
    let mut sym_entries = Vec::new();

    for entry_res in entries {
        let mut entry = entry_res.map_err(|e| {
            StrataBoxError::invalid_argument(format!("corrupt tar archive entry: {e}"))
        })?;
        let entry_type = entry.header().entry_type();
        if matches!(
            entry_type,
            EntryType::XGlobalHeader
                | EntryType::XHeader
                | EntryType::GNULongName
                | EntryType::GNULongLink
        ) {
            continue;
        }

        let raw_path_bytes = entry.path_bytes().into_owned();
        let raw_name = String::from_utf8_lossy(&raw_path_bytes).into_owned();

        if matches!(
            entry_type,
            EntryType::Char | EntryType::Block | EntryType::Fifo
        ) {
            return Err(StrataBoxError::invalid_argument(format!(
                "unsafe special file type in tar archive: {raw_name:?}"
            )));
        }

        let parts = normalize_tar_member_parts(&raw_path_bytes, "member path")?;
        if parts.is_empty() {
            if entry_type.is_dir() {
                continue;
            }
            return Err(StrataBoxError::invalid_argument(format!(
                "invalid root tar member: {raw_name:?}"
            )));
        }

        if entry_type.is_dir() {
            dir_entries.push(ValidatedDirEntry { raw_name, parts });
        } else if entry_type.is_file() {
            let mode = entry.header().mode().unwrap_or(0) & 0o777;
            let mut data = Vec::new();
            entry.read_to_end(&mut data).map_err(|e| {
                StrataBoxError::invalid_argument(format!(
                    "failed reading tar member {raw_name:?}: {e}"
                ))
            })?;
            file_entries.push(ValidatedFileEntry {
                raw_name,
                parts,
                mode,
                data,
            });
        } else if entry_type.is_hard_link() {
            let raw_link_bytes = entry
                .link_name_bytes()
                .ok_or_else(|| {
                    StrataBoxError::invalid_argument(format!(
                        "missing hardlink target in tar archive: {raw_name:?}"
                    ))
                })?
                .into_owned();
            let raw_target = String::from_utf8_lossy(&raw_link_bytes).into_owned();
            let target_parts = normalize_tar_member_parts(&raw_link_bytes, "hardlink target")?;
            if target_parts.is_empty() {
                return Err(StrataBoxError::invalid_argument(format!(
                    "unsafe empty hardlink target in tar archive: {raw_name:?}"
                )));
            }
            link_entries.push(ValidatedHardlinkEntry {
                raw_name,
                parts,
                raw_target,
                target_parts,
            });
        } else if entry_type.is_symlink() {
            let raw_link_bytes = entry
                .link_name_bytes()
                .ok_or_else(|| {
                    StrataBoxError::invalid_argument(format!(
                        "missing symlink target in tar archive: {raw_name:?}"
                    ))
                })?
                .into_owned();
            let target = validate_symlink_lexical_target(&raw_name, &parts, &raw_link_bytes)?;
            sym_entries.push(ValidatedSymlinkEntry {
                raw_name,
                parts,
                target,
            });
        } else {
            return Err(StrataBoxError::invalid_argument(format!(
                "unsupported tar member type ({entry_type:?}) for {raw_name:?}"
            )));
        }
    }

    if !sym_entries.is_empty() {
        let sym_paths: HashSet<&[String]> =
            sym_entries.iter().map(|s| s.parts.as_slice()).collect();
        let check_ancestors = |parts: &[String], label: &str| -> Result<()> {
            for prefix_len in 1..parts.len() {
                if sym_paths.contains(&parts[..prefix_len]) {
                    return Err(StrataBoxError::invalid_argument(format!(
                        "tar entry traverses archive symlink ancestor: {label:?}"
                    )));
                }
            }
            Ok(())
        };
        for d in &dir_entries {
            check_ancestors(&d.parts, &d.raw_name)?;
        }
        for f in &file_entries {
            check_ancestors(&f.parts, &f.raw_name)?;
        }
        for l in &link_entries {
            check_ancestors(&l.parts, &l.raw_name)?;
        }
        for s in &sym_entries {
            check_ancestors(&s.parts, &s.raw_name)?;
        }
    }

    Ok(ValidatedTarEntries {
        dirs: dir_entries,
        files: file_entries,
        hardlinks: link_entries,
        symlinks: sym_entries,
    })
}
