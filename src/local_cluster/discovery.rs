use crate::constants::{ENV_STRATABOX_AGENT_BIN, ENV_STRATABOX_DAEMON_BIN};
use crate::error::{Result, StrataBoxError};
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn find_on_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if is_executable_file(&candidate) {
            return Some(fs::canonicalize(&candidate).unwrap_or(candidate));
        }
    }
    None
}

fn dedup_paths(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        if seen.insert(p.clone()) {
            out.push(p);
        }
    }
    out
}

fn candidate_repo_roots(daemon_path: Option<&Path>) -> Vec<PathBuf> {
    let mut roots = Vec::new();

    if let Some(dp) = daemon_path {
        let resolved = fs::canonicalize(dp).unwrap_or_else(|_| dp.to_path_buf());
        let ancestors: Vec<&Path> = resolved.ancestors().collect();
        if ancestors.len() >= 4 && ancestors[2].file_name().is_some_and(|n| n == "target") {
            roots.push(ancestors[3].to_path_buf());
        } else if ancestors.len() >= 5 && ancestors[3].file_name().is_some_and(|n| n == "target") {
            roots.push(ancestors[4].to_path_buf());
        }
    }

    if let Ok(cwd) = env::current_dir() {
        let cwd = fs::canonicalize(&cwd).unwrap_or(cwd);
        if let Some(parent) = cwd.parent() {
            roots.push(parent.join("stratabox"));
        }
        roots.push(cwd.clone());
        for parent in cwd.ancestors().skip(1).take(3) {
            roots.push(parent.to_path_buf());
            roots.push(parent.join("stratabox"));
        }
    }

    if let Some(manifest_dir) = option_env!("CARGO_MANIFEST_DIR") {
        let sdk_root = PathBuf::from(manifest_dir);
        if let Some(parent) = sdk_root.parent() {
            roots.push(parent.join("stratabox"));
        }
        roots.push(sdk_root);
    }

    dedup_paths(roots)
}

/// Resolve the `stratabox-daemon` binary path via explicit path, `STRATABOX_DAEMON_BIN`,
/// `PATH`, or sibling/cwd `target/{release,debug}/stratabox-daemon`.
pub fn discover_daemon_binary(daemon_bin: Option<&Path>) -> Result<PathBuf> {
    if let Some(explicit) = daemon_bin {
        if !explicit.is_file() {
            return Err(StrataBoxError::not_found(format!(
                "stratabox-daemon binary not found at explicit path: {}",
                explicit.display()
            )));
        }
        return Ok(fs::canonicalize(explicit).unwrap_or_else(|_| explicit.to_path_buf()));
    }

    if let Ok(env_val) = env::var(ENV_STRATABOX_DAEMON_BIN) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if !candidate.is_file() {
                return Err(StrataBoxError::not_found(format!(
                    "{ENV_STRATABOX_DAEMON_BIN} points to missing binary: {}",
                    candidate.display()
                )));
            }
            return Ok(fs::canonicalize(&candidate).unwrap_or(candidate));
        }
    }

    if let Some(on_path) = find_on_path("stratabox-daemon") {
        return Ok(on_path);
    }

    for root in candidate_repo_roots(None) {
        for rel in [
            "target/release/stratabox-daemon",
            "target/debug/stratabox-daemon",
        ] {
            let candidate = root.join(rel);
            if is_executable_file(&candidate) {
                return Ok(fs::canonicalize(&candidate).unwrap_or(candidate));
            }
        }
    }

    Err(StrataBoxError::not_found(
        "Could not locate 'stratabox-daemon' binary. Checked STRATABOX_DAEMON_BIN, PATH, \
         sibling '../stratabox/target/{release,debug}/stratabox-daemon', and cwd 'target/...'. \
         Build it with `make build` or configure `LocalClusterBuilder::daemon_bin(...)`.",
    ))
}

/// Resolve the static musl `stratabox-agent` binary path if available via explicit path,
/// `STRATABOX_AGENT_BIN`, candidate repo `target/` directories, or `PATH`.
///
/// Returns `Ok(None)` when not explicitly requested and not found automatically.
pub fn discover_agent_binary(
    agent_bin: Option<&Path>,
    daemon_path: Option<&Path>,
) -> Result<Option<PathBuf>> {
    if let Some(explicit) = agent_bin {
        if !explicit.is_file() {
            return Err(StrataBoxError::not_found(format!(
                "stratabox-agent binary not found at explicit path: {}",
                explicit.display()
            )));
        }
        return Ok(Some(
            fs::canonicalize(explicit).unwrap_or_else(|_| explicit.to_path_buf()),
        ));
    }

    if let Ok(env_val) = env::var(ENV_STRATABOX_AGENT_BIN) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if !candidate.is_file() {
                return Err(StrataBoxError::not_found(format!(
                    "{ENV_STRATABOX_AGENT_BIN} points to missing binary: {}",
                    candidate.display()
                )));
            }
            return Ok(Some(fs::canonicalize(&candidate).unwrap_or(candidate)));
        }
    }

    for root in candidate_repo_roots(daemon_path) {
        for rel in [
            "target/x86_64-unknown-linux-musl/release/stratabox-agent",
            "target/x86_64-unknown-linux-musl/debug/stratabox-agent",
            "target/aarch64-unknown-linux-musl/release/stratabox-agent",
            "target/aarch64-unknown-linux-musl/debug/stratabox-agent",
            "target/release/stratabox-agent",
            "target/debug/stratabox-agent",
        ] {
            let candidate = root.join(rel);
            if is_executable_file(&candidate) {
                return Ok(Some(fs::canonicalize(&candidate).unwrap_or(candidate)));
            }
        }
    }

    if let Some(on_path) = find_on_path("stratabox-agent") {
        return Ok(Some(on_path));
    }

    Ok(None)
}
