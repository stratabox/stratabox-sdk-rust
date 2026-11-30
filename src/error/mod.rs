//! Error types and wire error codes returned by StrataBox SDK operations.
//!
//! HTTP errors from `stratabox-control` or `stratabox-edge` decode into [`StrataBoxError`]
//! variants while preserving `status_code`, `edge_id`, structured `details`, and retryability.

mod types;

#[cfg(test)]
mod tests;

pub use types::StrataBoxError;

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Result alias for StrataBox SDK operations.
pub type Result<T> = std::result::Result<T, StrataBoxError>;

/// Wire error codes returned by StrataBox HTTP endpoints.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    #[serde(alias = "invalid_argument")]
    InvalidArgument,
    #[serde(alias = "unauthorized")]
    Unauthorized,
    #[serde(alias = "forbidden")]
    Forbidden,
    #[serde(alias = "not_found")]
    NotFound,
    #[serde(alias = "already_exists", alias = "conflict")]
    AlreadyExists,
    #[serde(alias = "quota_exceeded")]
    QuotaExceeded,
    #[serde(alias = "internal")]
    Internal,
    #[serde(alias = "sandbox_failed")]
    SandboxFailed,
    #[serde(alias = "resource_exhausted")]
    ResourceExhausted,
    #[serde(alias = "timeout")]
    Timeout,
}

impl ErrorCode {
    /// Default HTTP status code for this [`ErrorCode`].
    pub const fn http_status_u16(self) -> u16 {
        match self {
            Self::InvalidArgument => 400,
            Self::Unauthorized => 401,
            Self::Forbidden => 403,
            Self::NotFound => 404,
            Self::AlreadyExists => 409,
            Self::QuotaExceeded => 429,
            Self::Internal => 500,
            Self::SandboxFailed => 502,
            Self::ResourceExhausted => 503,
            Self::Timeout => 504,
        }
    }

    /// Returns `true` when the error indicates node-local admission exhaustion (`503 RESOURCE_EXHAUSTED`)
    /// that can be retried on another edge node.
    pub const fn is_placement_retryable(self) -> bool {
        matches!(self, Self::ResourceExhausted)
    }

    /// Fallback mapping from an HTTP status code when the response omits a JSON error envelope.
    pub const fn from_http_status(status: u16) -> Self {
        match status {
            400 | 422 => Self::InvalidArgument,
            401 => Self::Unauthorized,
            403 => Self::Forbidden,
            404 => Self::NotFound,
            409 => Self::AlreadyExists,
            429 => Self::QuotaExceeded,
            502 => Self::SandboxFailed,
            503 => Self::ResourceExhausted,
            408 | 504 => Self::Timeout,
            _ => Self::Internal,
        }
    }

    /// Wire representation in `SCREAMING_SNAKE_CASE`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::Unauthorized => "UNAUTHORIZED",
            Self::Forbidden => "FORBIDDEN",
            Self::NotFound => "NOT_FOUND",
            Self::AlreadyExists => "ALREADY_EXISTS",
            Self::QuotaExceeded => "QUOTA_EXCEEDED",
            Self::Internal => "INTERNAL",
            Self::SandboxFailed => "SANDBOX_FAILED",
            Self::ResourceExhausted => "RESOURCE_EXHAUSTED",
            Self::Timeout => "TIMEOUT",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ErrorCode {
    type Err = ();

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.trim().to_ascii_uppercase().as_str() {
            "INVALID_ARGUMENT" => Ok(Self::InvalidArgument),
            "UNAUTHORIZED" => Ok(Self::Unauthorized),
            "FORBIDDEN" => Ok(Self::Forbidden),
            "NOT_FOUND" => Ok(Self::NotFound),
            "ALREADY_EXISTS" | "CONFLICT" => Ok(Self::AlreadyExists),
            "QUOTA_EXCEEDED" => Ok(Self::QuotaExceeded),
            "INTERNAL" => Ok(Self::Internal),
            "SANDBOX_FAILED" => Ok(Self::SandboxFailed),
            "RESOURCE_EXHAUSTED" => Ok(Self::ResourceExhausted),
            "TIMEOUT" => Ok(Self::Timeout),
            _ => Err(()),
        }
    }
}
