use super::ErrorCode;
use crate::id::IdParseError;
use std::borrow::Cow;
use thiserror::Error;

fn format_api_error(code: ErrorCode, message: &str, edge_id: Option<&str>) -> String {
    if let Some(edge) = edge_id.filter(|e| !e.is_empty()) {
        format!("[{code} @ {edge}] {message}")
    } else {
        format!("[{code}] {message}")
    }
}

fn format_transport_error(message: &str, edge_id: Option<&str>) -> String {
    if let Some(edge) = edge_id.filter(|e| !e.is_empty()) {
        format!("[TRANSPORT @ {edge}] {message}")
    } else {
        format!("[TRANSPORT] {message}")
    }
}

fn format_transport_timeout_error(message: &str, edge_id: Option<&str>) -> String {
    if let Some(edge) = edge_id.filter(|e| !e.is_empty()) {
        format!("[TRANSPORT_TIMEOUT @ {edge}] {message}")
    } else {
        format!("[TRANSPORT_TIMEOUT] {message}")
    }
}

/// Error enum returned by [`crate::StrataBoxClient`] and [`crate::Sandbox`] methods.
#[derive(Debug, Error)]
pub enum StrataBoxError {
    /// `400 INVALID_ARGUMENT`: Malformed request, invalid argument, or unsupported backend.
    #[error("{}", format_api_error(ErrorCode::InvalidArgument, message, edge_id.as_deref()))]
    InvalidArgument {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// `401 UNAUTHORIZED`: Missing, invalid, or expired bearer token.
    #[error("{}", format_api_error(ErrorCode::Unauthorized, message, edge_id.as_deref()))]
    Unauthorized {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// `403 FORBIDDEN`: Authenticated principal lacks required permission or project scope.
    #[error("{}", format_api_error(ErrorCode::Forbidden, message, edge_id.as_deref()))]
    Forbidden {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// `404 NOT_FOUND`: Unknown sandbox, project, layer, session, or file path.
    #[error("{}", format_api_error(ErrorCode::NotFound, message, edge_id.as_deref()))]
    NotFound {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// `409 ALREADY_EXISTS`: Resource (such as an immutable layer or project) already exists.
    #[error("{}", format_api_error(ErrorCode::AlreadyExists, message, edge_id.as_deref()))]
    AlreadyExists {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// `429 QUOTA_EXCEEDED`: Tenant or ancestor IAM project quota limit exceeded.
    #[error("{}", format_api_error(ErrorCode::QuotaExceeded, message, edge_id.as_deref()))]
    QuotaExceeded {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// `500 INTERNAL`: Unexpected server or decoding failure.
    #[error("{}", format_api_error(ErrorCode::Internal, message, edge_id.as_deref()))]
    Internal {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// `502 SANDBOX_FAILED`: Sandbox crashed or its agent control channel disconnected.
    #[error("{}", format_api_error(ErrorCode::SandboxFailed, message, edge_id.as_deref()))]
    SandboxFailed {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// `503 RESOURCE_EXHAUSTED`: Node-local edge admission rejected (placement retryable).
    #[error("{}", format_api_error(ErrorCode::ResourceExhausted, message, edge_id.as_deref()))]
    ResourceExhausted {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// `504 TIMEOUT`: Command execution, HTTP proxy, stream poll, or sandbox boot timed out.
    #[error("{}", format_api_error(ErrorCode::Timeout, message, edge_id.as_deref()))]
    Timeout {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    },

    /// Client-side HTTP transport, DNS, TLS, or connection failure.
    #[error("{}", format_transport_error(message, edge_id.as_deref()))]
    Transport {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
        #[source]
        source: Option<Box<dyn std::error::Error + Send + Sync + 'static>>,
    },

    /// Client-side HTTP transport timeout before receiving a complete server response.
    ///
    /// Distinct from [`StrataBoxError::Timeout`] (`504 TIMEOUT` or stream deadline timeout)
    /// so callers can distinguish network timeouts from workload execution timeouts.
    #[error("{}", format_transport_timeout_error(message, edge_id.as_deref()))]
    TransportTimeout {
        message: String,
        status_code: u16,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
        #[source]
        source: Option<Box<dyn std::error::Error + Send + Sync + 'static>>,
    },

    /// Sandbox identifier failed `stratabox-<edge_id>-<backend_code>-<uid>` validation.
    #[error("[INVALID_ARGUMENT] invalid sandbox id: {0}")]
    InvalidSandboxId(#[from] IdParseError),
}

impl StrataBoxError {
    /// Construct a [`StrataBoxError`] from an [`ErrorCode`] and message.
    pub fn from_code(
        code: ErrorCode,
        message: impl Into<String>,
        status_code: Option<u16>,
        edge_id: Option<String>,
        details: Option<serde_json::Value>,
    ) -> Self {
        let message = message.into();
        let status_code = status_code.unwrap_or_else(|| code.http_status_u16());
        match code {
            ErrorCode::InvalidArgument => Self::InvalidArgument {
                message,
                status_code,
                edge_id,
                details,
            },
            ErrorCode::Unauthorized => Self::Unauthorized {
                message,
                status_code,
                edge_id,
                details,
            },
            ErrorCode::Forbidden => Self::Forbidden {
                message,
                status_code,
                edge_id,
                details,
            },
            ErrorCode::NotFound => Self::NotFound {
                message,
                status_code,
                edge_id,
                details,
            },
            ErrorCode::AlreadyExists => Self::AlreadyExists {
                message,
                status_code,
                edge_id,
                details,
            },
            ErrorCode::QuotaExceeded => Self::QuotaExceeded {
                message,
                status_code,
                edge_id,
                details,
            },
            ErrorCode::Internal => Self::Internal {
                message,
                status_code,
                edge_id,
                details,
            },
            ErrorCode::SandboxFailed => Self::SandboxFailed {
                message,
                status_code,
                edge_id,
                details,
            },
            ErrorCode::ResourceExhausted => Self::ResourceExhausted {
                message,
                status_code,
                edge_id,
                details,
            },
            ErrorCode::Timeout => Self::Timeout {
                message,
                status_code,
                edge_id,
                details,
            },
        }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::InvalidArgument, message, None, None, None)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::Unauthorized, message, None, None, None)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::Forbidden, message, None, None, None)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::NotFound, message, None, None, None)
    }

    pub fn already_exists(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::AlreadyExists, message, None, None, None)
    }

    pub fn quota_exceeded(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::QuotaExceeded, message, None, None, None)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::Internal, message, None, None, None)
    }

    pub fn sandbox_failed(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::SandboxFailed, message, None, None, None)
    }

    pub fn resource_exhausted(message: impl Into<String>) -> Self {
        Self::from_code(ErrorCode::ResourceExhausted, message, None, None, None)
    }

    pub fn timeout(message: impl Into<String>, edge_id: Option<String>) -> Self {
        Self::from_code(ErrorCode::Timeout, message, Some(504), edge_id, None)
    }

    pub fn transport(
        message: impl Into<String>,
        edge_id: Option<String>,
        source: Option<Box<dyn std::error::Error + Send + Sync + 'static>>,
    ) -> Self {
        Self::Transport {
            message: message.into(),
            status_code: 503,
            edge_id,
            details: None,
            source,
        }
    }

    pub fn transport_timeout(
        message: impl Into<String>,
        edge_id: Option<String>,
        source: Option<Box<dyn std::error::Error + Send + Sync + 'static>>,
    ) -> Self {
        Self::TransportTimeout {
            message: message.into(),
            status_code: 504,
            edge_id,
            details: None,
            source,
        }
    }

    /// Decode an HTTP error status and optional JSON body into a [`StrataBoxError`].
    pub fn from_wire(status_code: u16, body: &[u8], default_edge_id: Option<&str>) -> Self {
        let fallback_text = String::from_utf8_lossy(body);
        let trimmed = fallback_text.trim();

        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) {
            if let Some(obj) = value.as_object() {
                if let Some(raw_code) = obj.get("code").and_then(|v| v.as_str()) {
                    let code = raw_code
                        .parse::<ErrorCode>()
                        .unwrap_or_else(|_| ErrorCode::from_http_status(status_code));
                    let message = obj
                        .get("message")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .unwrap_or_else(|| {
                            if !trimmed.is_empty() {
                                trimmed.to_string()
                            } else {
                                format!("HTTP {status_code}")
                            }
                        });
                    let edge_id = obj
                        .get("edge_id")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .or_else(|| default_edge_id.map(str::to_string));
                    let details = obj.get("details").filter(|v| !v.is_null()).cloned();
                    return Self::from_code(code, message, Some(status_code), edge_id, details);
                }

                let inferred = ErrorCode::from_http_status(status_code);
                let message = obj
                    .get("message")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        if !trimmed.is_empty() {
                            trimmed.to_string()
                        } else {
                            format!("HTTP {status_code} ({inferred})")
                        }
                    });
                return Self::from_code(
                    inferred,
                    message,
                    Some(status_code),
                    default_edge_id.map(str::to_string),
                    Some(value),
                );
            }
        }

        let inferred = ErrorCode::from_http_status(status_code);
        let message = if !trimmed.is_empty() {
            trimmed.to_string()
        } else {
            format!("HTTP {status_code} ({inferred})")
        };
        Self::from_code(
            inferred,
            message,
            Some(status_code),
            default_edge_id.map(str::to_string),
            None,
        )
    }

    /// Associated [`ErrorCode`] for this error.
    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::InvalidArgument { .. } | Self::InvalidSandboxId(_) => ErrorCode::InvalidArgument,
            Self::Unauthorized { .. } => ErrorCode::Unauthorized,
            Self::Forbidden { .. } => ErrorCode::Forbidden,
            Self::NotFound { .. } => ErrorCode::NotFound,
            Self::AlreadyExists { .. } => ErrorCode::AlreadyExists,
            Self::QuotaExceeded { .. } => ErrorCode::QuotaExceeded,
            Self::Internal { .. } | Self::Transport { .. } => ErrorCode::Internal,
            Self::SandboxFailed { .. } => ErrorCode::SandboxFailed,
            Self::ResourceExhausted { .. } => ErrorCode::ResourceExhausted,
            Self::Timeout { .. } | Self::TransportTimeout { .. } => ErrorCode::Timeout,
        }
    }

    /// HTTP status code associated with this error.
    pub const fn status_code(&self) -> u16 {
        match self {
            Self::InvalidArgument { status_code, .. }
            | Self::Unauthorized { status_code, .. }
            | Self::Forbidden { status_code, .. }
            | Self::NotFound { status_code, .. }
            | Self::AlreadyExists { status_code, .. }
            | Self::QuotaExceeded { status_code, .. }
            | Self::Internal { status_code, .. }
            | Self::SandboxFailed { status_code, .. }
            | Self::ResourceExhausted { status_code, .. }
            | Self::Timeout { status_code, .. }
            | Self::Transport { status_code, .. }
            | Self::TransportTimeout { status_code, .. } => *status_code,
            Self::InvalidSandboxId(_) => 400,
        }
    }

    /// Owning `edge_id` attached to this error, if present.
    pub fn edge_id(&self) -> Option<&str> {
        match self {
            Self::InvalidArgument { edge_id, .. }
            | Self::Unauthorized { edge_id, .. }
            | Self::Forbidden { edge_id, .. }
            | Self::NotFound { edge_id, .. }
            | Self::AlreadyExists { edge_id, .. }
            | Self::QuotaExceeded { edge_id, .. }
            | Self::Internal { edge_id, .. }
            | Self::SandboxFailed { edge_id, .. }
            | Self::ResourceExhausted { edge_id, .. }
            | Self::Timeout { edge_id, .. }
            | Self::Transport { edge_id, .. }
            | Self::TransportTimeout { edge_id, .. } => edge_id.as_deref(),
            Self::InvalidSandboxId(_) => None,
        }
    }

    /// Structured JSON error details returned by the server, if present.
    pub fn details(&self) -> Option<&serde_json::Value> {
        match self {
            Self::InvalidArgument { details, .. }
            | Self::Unauthorized { details, .. }
            | Self::Forbidden { details, .. }
            | Self::NotFound { details, .. }
            | Self::AlreadyExists { details, .. }
            | Self::QuotaExceeded { details, .. }
            | Self::Internal { details, .. }
            | Self::SandboxFailed { details, .. }
            | Self::ResourceExhausted { details, .. }
            | Self::Timeout { details, .. }
            | Self::Transport { details, .. }
            | Self::TransportTimeout { details, .. } => details.as_ref(),
            Self::InvalidSandboxId(_) => None,
        }
    }

    /// Raw error message without the `[CODE]` prefix.
    pub fn message(&self) -> Cow<'_, str> {
        match self {
            Self::InvalidArgument { message, .. }
            | Self::Unauthorized { message, .. }
            | Self::Forbidden { message, .. }
            | Self::NotFound { message, .. }
            | Self::AlreadyExists { message, .. }
            | Self::QuotaExceeded { message, .. }
            | Self::Internal { message, .. }
            | Self::SandboxFailed { message, .. }
            | Self::ResourceExhausted { message, .. }
            | Self::Timeout { message, .. }
            | Self::Transport { message, .. }
            | Self::TransportTimeout { message, .. } => Cow::Borrowed(message.as_str()),
            Self::InvalidSandboxId(err) => Cow::Owned(err.to_string()),
        }
    }

    /// Returns `true` when this error is a placement-retryable `RESOURCE_EXHAUSTED` rejection.
    pub const fn is_placement_retryable(&self) -> bool {
        matches!(self, Self::ResourceExhausted { .. })
    }

    /// Returns `true` when this error originated from the client HTTP transport layer.
    pub const fn is_transport(&self) -> bool {
        matches!(self, Self::Transport { .. } | Self::TransportTimeout { .. })
    }

    /// Returns `true` when this error is a client-side HTTP transport timeout.
    pub const fn is_transport_timeout(&self) -> bool {
        matches!(self, Self::TransportTimeout { .. })
    }

    /// Returns `true` when this error is either a server timeout or client transport timeout.
    pub const fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout { .. } | Self::TransportTimeout { .. })
    }
}
