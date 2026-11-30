//! Stateless O(1) `SandboxId` codec (`stratabox-<edge_id>-<backend_code>-<uid>`).
//!
//! Mirrors `stratabox_proto::id::SandboxId` so clients can parse or validate sandbox IDs
//! and extract the owning `edge_id` with zero heap allocations.

use crate::constants::SANDBOX_ID_PREFIX;
use crate::models::BackendKind;
use rand::RngCore;
use serde::{de, Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use thiserror::Error;

/// Errors returned when parsing or constructing a canonical [`SandboxId`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum IdParseError {
    #[error("sandbox id must start with 'stratabox-'")]
    MissingPrefix,
    #[error("sandbox id must have format 'stratabox-<edge_id>-<backend_code>-<uid>'")]
    MalformedSegments,
    #[error("empty edge_id in sandbox id")]
    EmptyEdgeId,
    #[error("empty uid in sandbox id or invalid hyphen in uid")]
    InvalidUid,
    #[error("unknown backend code '{0}' in sandbox id")]
    UnknownBackendCode(String),
    #[error("invalid character in sandbox id component")]
    InvalidCharacters,
}

/// Zero-allocation borrowed view into a parsed `stratabox-<edge_id>-<backend_code>-<uid>` string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SandboxIdParts<'a> {
    pub edge_id: &'a str,
    pub backend: BackendKind,
    pub uid: &'a str,
}

impl SandboxIdParts<'_> {
    /// Canonical short backend code (`"fn"`, `"ctr"`, `"uvm"`, `"vm"`).
    #[inline]
    pub const fn backend_code(&self) -> &'static str {
        self.backend.short_code()
    }
}

/// Canonical StrataBox Sandbox ID (`stratabox-<edge_id>-<backend_code>-<uid>`).
///
/// Serializes and deserializes transparently as a single JSON string while providing
/// O(1) [`SandboxId::edge_id`], [`SandboxId::backend`], and [`SandboxId::uid`] accessors.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SandboxId {
    raw: String,
    edge_end: usize,
    uid_start: usize,
    backend: BackendKind,
}

impl SandboxId {
    /// Construct a validated [`SandboxId`] from explicit components.
    ///
    /// - `edge_id`: non-empty ASCII (`[A-Za-z0-9_.-]`); hyphens inside `edge_id` (e.g. `edge-01`)
    ///   are supported cleanly because `uid` is hyphen-free.
    /// - `uid`: non-empty ASCII (`[A-Za-z0-9_]`, no hyphens).
    pub fn new(
        edge_id: impl AsRef<str>,
        backend: BackendKind,
        uid: impl AsRef<str>,
    ) -> Result<Self, IdParseError> {
        let edge_id = edge_id.as_ref();
        let uid = uid.as_ref();
        validate_edge_id(edge_id)?;
        validate_uid(uid)?;

        let code = backend.short_code();
        let raw = format!("{SANDBOX_ID_PREFIX}{edge_id}-{code}-{uid}");
        let edge_end = SANDBOX_ID_PREFIX.len() + edge_id.len();
        let uid_start = edge_end + 1 + code.len() + 1;

        Ok(Self {
            raw,
            edge_end,
            uid_start,
            backend,
        })
    }

    /// Generate a fresh globally unique [`SandboxId`] using 16 random bytes (32 lowercase hex chars).
    pub fn generate(edge_id: impl AsRef<str>, backend: BackendKind) -> Result<Self, IdParseError> {
        let mut bytes = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut bytes);
        let mut uid = String::with_capacity(32);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for b in bytes {
            uid.push(HEX[(b >> 4) as usize] as char);
            uid.push(HEX[(b & 0x0f) as usize] as char);
        }
        Self::new(edge_id, backend, uid)
    }

    /// Parse a canonical `"stratabox-..."` string into an owned [`SandboxId`].
    pub fn parse(s: &str) -> Result<Self, IdParseError> {
        let parts = parse_sandbox_id(s)?;
        Self::new(parts.edge_id, parts.backend, parts.uid)
    }

    /// Zero-allocation O(1) parser returning borrowed `(edge_id, backend, uid)` slices.
    #[inline]
    pub fn parse_parts(s: &str) -> Result<SandboxIdParts<'_>, IdParseError> {
        parse_sandbox_id(s)
    }

    /// Stateless O(1) zero-allocation `edge_id` extraction directly from a sandbox ID string.
    #[inline]
    pub fn extract_edge_id(s: &str) -> Result<&str, IdParseError> {
        extract_edge_id(s)
    }

    /// Owning `edge_id` slice (O(1)).
    #[inline]
    pub fn edge_id(&self) -> &str {
        &self.raw[SANDBOX_ID_PREFIX.len()..self.edge_end]
    }

    /// Encoded [`BackendKind`] (O(1)).
    #[inline]
    pub const fn backend(&self) -> BackendKind {
        self.backend
    }

    /// Canonical short backend code (`"fn"`, `"ctr"`, `"uvm"`, `"vm"`).
    #[inline]
    pub const fn backend_code(&self) -> &'static str {
        self.backend.short_code()
    }

    /// Unique suffix component (O(1)).
    #[inline]
    pub fn uid(&self) -> &str {
        &self.raw[self.uid_start..]
    }

    /// Full canonical `stratabox-<edge_id>-<backend_code>-<uid>` string slice.
    #[inline]
    pub fn as_str(&self) -> &str {
        &self.raw
    }
}

/// Zero-allocation O(1) parser for `stratabox-<edge_id>-<backend_code>-<uid>`.
pub fn parse_sandbox_id(sandbox_id: &str) -> Result<SandboxIdParts<'_>, IdParseError> {
    let rest = sandbox_id
        .strip_prefix(SANDBOX_ID_PREFIX)
        .ok_or(IdParseError::MissingPrefix)?;
    let (before_uid, uid) = rest
        .rsplit_once('-')
        .ok_or(IdParseError::MalformedSegments)?;
    validate_uid(uid)?;

    let (edge_id, backend_code) = before_uid
        .rsplit_once('-')
        .ok_or(IdParseError::MalformedSegments)?;
    validate_edge_id(edge_id)?;

    let backend = BackendKind::from_code(backend_code)
        .ok_or_else(|| IdParseError::UnknownBackendCode(backend_code.to_string()))?;

    Ok(SandboxIdParts {
        edge_id,
        backend,
        uid,
    })
}

/// Stateless O(1) zero-allocation `edge_id` extraction from a canonical sandbox ID.
#[inline]
pub fn extract_edge_id(sandbox_id: &str) -> Result<&str, IdParseError> {
    Ok(parse_sandbox_id(sandbox_id)?.edge_id)
}

fn validate_edge_id(edge_id: &str) -> Result<(), IdParseError> {
    if edge_id.is_empty() {
        return Err(IdParseError::EmptyEdgeId);
    }
    if !edge_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
        return Err(IdParseError::InvalidCharacters);
    }
    Ok(())
}

fn validate_uid(uid: &str) -> Result<(), IdParseError> {
    if uid.is_empty() || uid.contains('-') {
        return Err(IdParseError::InvalidUid);
    }
    if !uid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return Err(IdParseError::InvalidCharacters);
    }
    Ok(())
}

impl fmt::Display for SandboxId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

impl AsRef<str> for SandboxId {
    fn as_ref(&self) -> &str {
        &self.raw
    }
}

impl FromStr for SandboxId {
    type Err = IdParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl Serialize for SandboxId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.raw)
    }
}

impl<'de> Deserialize<'de> for SandboxId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).map_err(de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_id_roundtrip_all_backends() {
        for (backend, expected_code) in [
            (BackendKind::FnCall, "fn"),
            (BackendKind::Container, "ctr"),
            (BackendKind::MicroVm, "uvm"),
            (BackendKind::FullVm, "vm"),
        ] {
            let id = SandboxId::generate("edge-node-01", backend).unwrap();
            assert_eq!(id.edge_id(), "edge-node-01");
            assert_eq!(id.backend(), backend);
            assert_eq!(id.backend_code(), expected_code);
            assert_eq!(id.uid().len(), 32);

            let wire = id.to_string();
            assert!(wire.starts_with(&format!("stratabox-edge-node-01-{expected_code}-")));
            assert_eq!(extract_edge_id(&wire).unwrap(), "edge-node-01");

            let parts = parse_sandbox_id(&wire).unwrap();
            assert_eq!(parts.edge_id, "edge-node-01");
            assert_eq!(parts.backend, backend);
            assert_eq!(parts.backend_code(), expected_code);

            let parsed = SandboxId::parse(&wire).unwrap();
            assert_eq!(parsed, id);

            let json = serde_json::to_string(&id).unwrap();
            let from_json: SandboxId = serde_json::from_str(&json).unwrap();
            assert_eq!(from_json, id);
        }
    }

    #[test]
    fn sandbox_id_parses_dotted_and_hyphenated_edges() {
        for (raw, edge, backend, uid) in [
            (
                "stratabox-edge-01-ctr-abc123",
                "edge-01",
                BackendKind::Container,
                "abc123",
            ),
            (
                "stratabox-gpu.node_9-uvm-99ff00",
                "gpu.node_9",
                BackendKind::MicroVm,
                "99ff00",
            ),
            (
                "stratabox-zone-a.vm-2-vm-77aa_1",
                "zone-a.vm-2",
                BackendKind::FullVm,
                "77aa_1",
            ),
        ] {
            let parts = parse_sandbox_id(raw).unwrap();
            assert_eq!(parts.edge_id, edge);
            assert_eq!(parts.backend, backend);
            assert_eq!(parts.uid, uid);
            assert_eq!(extract_edge_id(raw).unwrap(), edge);
        }
    }

    #[test]
    fn sandbox_id_rejects_malformed_inputs() {
        assert_eq!(
            parse_sandbox_id("sbx-edge1-ctr-123"),
            Err(IdParseError::MissingPrefix)
        );
        assert_eq!(
            parse_sandbox_id("stratabox-onlyone"),
            Err(IdParseError::MalformedSegments)
        );
        assert_eq!(
            parse_sandbox_id("stratabox--ctr-123"),
            Err(IdParseError::EmptyEdgeId)
        );
        assert_eq!(
            parse_sandbox_id("stratabox-edge1-unknown-123"),
            Err(IdParseError::UnknownBackendCode("unknown".into()))
        );
        assert_eq!(
            SandboxId::new("edge1", BackendKind::Container, "bad-hyphen"),
            Err(IdParseError::InvalidUid)
        );
        assert_eq!(
            SandboxId::new("edge/1", BackendKind::Container, "abc"),
            Err(IdParseError::InvalidCharacters)
        );
    }
}
