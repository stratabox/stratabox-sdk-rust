use super::*;
use crate::id::IdParseError;
use serde_json::json;

#[test]
fn error_code_status_and_retryability_mappings() {
    let cases = [
        (ErrorCode::InvalidArgument, 400, false),
        (ErrorCode::Unauthorized, 401, false),
        (ErrorCode::Forbidden, 403, false),
        (ErrorCode::NotFound, 404, false),
        (ErrorCode::AlreadyExists, 409, false),
        (ErrorCode::QuotaExceeded, 429, false),
        (ErrorCode::Internal, 500, false),
        (ErrorCode::SandboxFailed, 502, false),
        (ErrorCode::ResourceExhausted, 503, true),
        (ErrorCode::Timeout, 504, false),
    ];
    for (code, status, retryable) in cases {
        assert_eq!(code.http_status_u16(), status);
        assert_eq!(code.is_placement_retryable(), retryable);
        assert_eq!(ErrorCode::from_http_status(status), code);
    }
    assert_eq!(ErrorCode::from_http_status(422), ErrorCode::InvalidArgument);
    assert_eq!(ErrorCode::from_http_status(408), ErrorCode::Timeout);
    assert_eq!(ErrorCode::from_http_status(599), ErrorCode::Internal);
}

#[test]
fn from_wire_parses_structured_api_error_envelope() {
    let body = serde_json::to_vec(&json!({
        "code": "RESOURCE_EXHAUSTED",
        "message": "edge node full",
        "edge_id": "edge-07",
        "details": { "active": 128, "max": 128 }
    }))
    .unwrap();

    let err = StrataBoxError::from_wire(503, &body, Some("fallback-edge"));
    assert!(matches!(err, StrataBoxError::ResourceExhausted { .. }));
    assert_eq!(err.code(), ErrorCode::ResourceExhausted);
    assert_eq!(err.status_code(), 503);
    assert_eq!(err.edge_id(), Some("edge-07"));
    assert_eq!(err.details(), Some(&json!({ "active": 128, "max": 128 })));
    assert!(err.is_placement_retryable());
    assert_eq!(
        err.to_string(),
        "[RESOURCE_EXHAUSTED @ edge-07] edge node full"
    );
}

#[test]
fn from_wire_falls_back_for_plain_text_and_default_edge() {
    let err = StrataBoxError::from_wire(429, b"rate limited", Some("edge-02"));
    assert!(matches!(err, StrataBoxError::QuotaExceeded { .. }));
    assert_eq!(err.status_code(), 429);
    assert_eq!(err.edge_id(), Some("edge-02"));
    assert!(!err.is_placement_retryable());
    assert_eq!(err.message(), "rate limited");
}

#[test]
fn invalid_sandbox_id_converts_cleanly() {
    let err: StrataBoxError = IdParseError::MissingPrefix.into();
    assert!(matches!(
        err,
        StrataBoxError::InvalidSandboxId(IdParseError::MissingPrefix)
    ));
    assert_eq!(err.code(), ErrorCode::InvalidArgument);
    assert_eq!(err.status_code(), 400);
    assert_eq!(err.edge_id(), None);
    assert_eq!(err.details(), None);
    assert!(!err.is_placement_retryable());
}

#[test]
fn transport_timeout_is_distinct_from_server_timeout() {
    let tt = StrataBoxError::transport_timeout("read timed out", Some("edge-01".into()), None);
    assert!(matches!(tt, StrataBoxError::TransportTimeout { .. }));
    assert!(!matches!(tt, StrataBoxError::Timeout { .. }));
    assert_eq!(tt.code(), ErrorCode::Timeout);
    assert_eq!(tt.status_code(), 504);
    assert_eq!(tt.edge_id(), Some("edge-01"));
    assert!(tt.is_transport());
    assert!(tt.is_transport_timeout());
    assert!(tt.is_timeout());
    assert!(!tt.is_placement_retryable());
    assert_eq!(
        tt.to_string(),
        "[TRANSPORT_TIMEOUT @ edge-01] read timed out"
    );

    let srv_to = StrataBoxError::timeout("exec timed out", Some("edge-01".into()));
    assert!(matches!(srv_to, StrataBoxError::Timeout { .. }));
    assert!(!srv_to.is_transport());
    assert!(!srv_to.is_transport_timeout());
    assert!(srv_to.is_timeout());

    let tr = StrataBoxError::transport("connection refused", None, None);
    assert!(tr.is_transport());
    assert!(!tr.is_transport_timeout());
    assert!(!tr.is_timeout());
}
