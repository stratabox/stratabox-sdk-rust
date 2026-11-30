mod common;

use common::{MockResponse, MockServer};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use stratabox_sdk::{
    ErrorCode, StrataBoxClient, StrataBoxClientBuilder, StrataBoxError, DEFAULT_STRATABOX_ENDPOINT,
    DEFAULT_STRATABOX_TOKEN, ENV_STRATABOX_ENDPOINT, ENV_STRATABOX_TOKEN,
};

static ENV_LOCK: Mutex<()> = Mutex::new(());

#[tokio::test]
async fn retries_429_and_503_with_retry_after_and_backoff() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let attempts_srv = Arc::clone(&attempts);

    let srv = MockServer::start(move |_req| {
        let n = attempts_srv.fetch_add(1, Ordering::SeqCst);
        match n {
            0 => MockResponse::json(
                503,
                json!({"code": "RESOURCE_EXHAUSTED", "message": "edge busy", "edge_id": "edge-a"}),
            )
            .with_header("Retry-After", "0.06"),
            1 => MockResponse::json(
                429,
                json!({"code": "QUOTA_EXCEEDED", "message": "throttled"}),
            ),
            _ => MockResponse::json(200, json!({"status": "ok"})),
        }
    })
    .await;

    let client = StrataBoxClient::builder(&srv.endpoint)
        .max_retries(3)
        .retry_base_delay(Duration::from_millis(10))
        .retry_max_delay(Duration::from_millis(40))
        .build()
        .unwrap();

    let started = Instant::now();
    let health = client.healthz().await.unwrap();
    let elapsed = started.elapsed();

    assert_eq!(health.status, "ok");
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert!(
        elapsed >= Duration::from_millis(55),
        "Retry-After=0.06s should have delayed retry (elapsed={elapsed:?})"
    );
}

#[tokio::test]
async fn retry_exhaustion_returns_typed_error_with_metadata() {
    let srv = MockServer::start(|_req| {
        MockResponse::json(
            503,
            json!({
                "code": "RESOURCE_EXHAUSTED",
                "message": "all edges saturated",
                "edge_id": "edge-99",
                "details": {"queue_depth": 512}
            }),
        )
    })
    .await;

    let client = StrataBoxClient::builder(&srv.endpoint)
        .max_retries(2)
        .retry_base_delay(Duration::from_millis(5))
        .retry_max_delay(Duration::from_millis(10))
        .build()
        .unwrap();

    let err = client.healthz().await.unwrap_err();
    assert!(matches!(err, StrataBoxError::ResourceExhausted { .. }));
    assert_eq!(err.code(), ErrorCode::ResourceExhausted);
    assert_eq!(err.status_code(), 503);
    assert_eq!(err.edge_id(), Some("edge-99"));
    assert_eq!(err.details(), Some(&json!({"queue_depth": 512})));
    assert!(err.is_placement_retryable());
    assert_eq!(srv.recorded().len(), 3);
}

#[tokio::test]
async fn all_ten_wire_error_codes_map_to_typed_variants() {
    let cases = [
        (400, "INVALID_ARGUMENT", ErrorCode::InvalidArgument),
        (401, "UNAUTHORIZED", ErrorCode::Unauthorized),
        (403, "FORBIDDEN", ErrorCode::Forbidden),
        (404, "NOT_FOUND", ErrorCode::NotFound),
        (409, "ALREADY_EXISTS", ErrorCode::AlreadyExists),
        (429, "QUOTA_EXCEEDED", ErrorCode::QuotaExceeded),
        (500, "INTERNAL", ErrorCode::Internal),
        (502, "SANDBOX_FAILED", ErrorCode::SandboxFailed),
        (503, "RESOURCE_EXHAUSTED", ErrorCode::ResourceExhausted),
        (504, "TIMEOUT", ErrorCode::Timeout),
    ];

    for (status, code_str, expected_code) in cases {
        let srv = MockServer::start(move |_req| {
            MockResponse::json(
                status,
                json!({
                    "code": code_str,
                    "message": format!("boom {code_str}"),
                    "edge_id": "edge-err"
                }),
            )
        })
        .await;

        let client = StrataBoxClient::builder(&srv.endpoint)
            .max_retries(0)
            .build()
            .unwrap();
        let err = client.healthz().await.unwrap_err();
        assert_eq!(err.code(), expected_code);
        assert_eq!(err.status_code(), status);
        assert_eq!(err.edge_id(), Some("edge-err"));
        assert_eq!(
            err.is_placement_retryable(),
            expected_code == ErrorCode::ResourceExhausted
        );
    }
}

#[tokio::test]
async fn zero_arg_env_resolution_and_explicit_token_precedence() {
    let srv = MockServer::start(|_req| MockResponse::json(200, json!({"status": "ok"}))).await;

    let (c_default, c_env, c_explicit, c_empty_tok, c_no_auth) = {
        let _guard = ENV_LOCK.lock().unwrap();
        let prev_ep = std::env::var(ENV_STRATABOX_ENDPOINT).ok();
        let prev_tok = std::env::var(ENV_STRATABOX_TOKEN).ok();

        std::env::remove_var(ENV_STRATABOX_ENDPOINT);
        std::env::remove_var(ENV_STRATABOX_TOKEN);
        let c_default = StrataBoxClient::from_env().unwrap();

        std::env::set_var(ENV_STRATABOX_ENDPOINT, format!(" {}/ ", srv.endpoint));
        std::env::set_var(ENV_STRATABOX_TOKEN, "  env-secret-token  ");
        let c_env = StrataBoxClient::from_env().unwrap();
        let c_explicit = StrataBoxClientBuilder::from_env()
            .endpoint(format!("{}/", srv.endpoint))
            .token("explicit-token")
            .build()
            .unwrap();
        let c_empty_tok = StrataBoxClientBuilder::default().token("").build().unwrap();
        let c_no_auth = StrataBoxClientBuilder::from_env()
            .without_auth()
            .build()
            .unwrap();

        match prev_ep {
            Some(v) => std::env::set_var(ENV_STRATABOX_ENDPOINT, v),
            None => std::env::remove_var(ENV_STRATABOX_ENDPOINT),
        }
        match prev_tok {
            Some(v) => std::env::set_var(ENV_STRATABOX_TOKEN, v),
            None => std::env::remove_var(ENV_STRATABOX_TOKEN),
        }
        (c_default, c_env, c_explicit, c_empty_tok, c_no_auth)
    };

    assert_eq!(c_default.endpoint(), DEFAULT_STRATABOX_ENDPOINT);
    assert_eq!(c_default.token(), Some(DEFAULT_STRATABOX_TOKEN));

    assert_eq!(c_env.endpoint(), srv.endpoint);
    assert_eq!(c_env.token(), Some("env-secret-token"));
    assert_eq!(c_explicit.token(), Some("explicit-token"));
    assert_eq!(c_empty_tok.token(), None);
    assert_eq!(c_no_auth.token(), None);

    c_env.healthz().await.unwrap();
    c_explicit.healthz().await.unwrap();
    c_empty_tok.healthz().await.unwrap();
    c_no_auth.healthz().await.unwrap();

    let recorded = srv.recorded();
    assert_eq!(recorded.len(), 4);
    assert_eq!(
        recorded[0].headers.get("authorization").map(String::as_str),
        Some("Bearer env-secret-token")
    );
    assert_eq!(
        recorded[1].headers.get("authorization").map(String::as_str),
        Some("Bearer explicit-token")
    );
    assert!(!recorded[2].headers.contains_key("authorization"));
    assert!(!recorded[3].headers.contains_key("authorization"));
}

#[tokio::test]
async fn transport_timeout_is_distinct_from_server_504_timeout() {
    let srv = MockServer::start(|req| match req.path.as_str() {
        "/healthz" => {
            MockResponse::json(200, json!({"status": "ok"})).with_delay(Duration::from_millis(250))
        }
        "/v1/watcher/fleet" => MockResponse::json(
            504,
            json!({"code": "TIMEOUT", "message": "server execution timed out", "edge_id": "edge-09"}),
        ),
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::builder(&srv.endpoint)
        .timeout(Duration::from_millis(60))
        .max_retries(0)
        .build()
        .unwrap();

    let transport_err = client.healthz().await.unwrap_err();
    assert!(matches!(
        transport_err,
        StrataBoxError::TransportTimeout { .. }
    ));
    assert!(!matches!(transport_err, StrataBoxError::Timeout { .. }));
    assert_eq!(transport_err.code(), ErrorCode::Timeout);
    assert_eq!(transport_err.status_code(), 504);
    assert!(transport_err.is_transport());
    assert!(transport_err.is_transport_timeout());
    assert!(transport_err.is_timeout());

    let server_err = client.get_fleet().await.unwrap_err();
    assert!(matches!(server_err, StrataBoxError::Timeout { .. }));
    assert!(!server_err.is_transport());
    assert!(!server_err.is_transport_timeout());
    assert!(server_err.is_timeout());
    assert_eq!(server_err.edge_id(), Some("edge-09"));
}
