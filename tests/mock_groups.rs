mod common;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use common::{sample_sandbox_json, MockResponse, MockServer};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use stratabox_sdk::{
    BackendKind, ContainerRunArgs, GroupExecRequest, GroupFileWriteRequest,
    GroupNetworkRulesRequest, GroupRunOptions, MicroVmRunArgs, SandboxRunArgs, SandboxState,
    StrataBoxClient, StrataBoxError, StreamShellRequest, UpdateNetworkRulesRequest, VmRunArgs,
};

#[tokio::test]
async fn sandbox_group_lifecycle_and_partial_failure_rollback() {
    let create_seq = Arc::new(AtomicUsize::new(0));
    let create_seq_srv = Arc::clone(&create_seq);
    let srv_ok = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => {
            let idx = create_seq_srv.fetch_add(1, Ordering::SeqCst);
            let body = req.json();
            let task = body["task_id"].as_str().unwrap_or("none");
            let id = format!("stratabox-edge-01-ctr-sbx{idx}");
            let mut val = sample_sandbox_json(&id, "edge-01", "container", "RUNNING");
            val["task_id"] = json!(task);
            MockResponse::json(200, val)
        }
        ("POST", p) if p.ends_with("/pause") => {
            let id = p.trim_start_matches("/v1/sandboxes/").trim_end_matches("/pause");
            MockResponse::json(
                200,
                json!({"sandbox_id": id, "state": "PAUSED", "reclaimed_bytes": 100}),
            )
        }
        ("POST", p) if p.ends_with("/resume") => {
            let id = p.trim_start_matches("/v1/sandboxes/").trim_end_matches("/resume");
            MockResponse::json(
                200,
                json!({"sandbox_id": id, "state": "RUNNING", "auto_resumed": false, "duration_ms": 5}),
            )
        }
        ("DELETE", p) if p.starts_with("/v1/sandboxes/") => {
            let id = p.trim_start_matches("/v1/sandboxes/");
            MockResponse::json(200, json!({"sandbox_id": id, "state": "STOPPED"}))
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv_ok.endpoint).unwrap();
    let group = client
        .run_container_group(
            vec![
                ContainerRunArgs::new().with_task_id("t0"),
                ContainerRunArgs::new().with_task_id("t1"),
                ContainerRunArgs::new().with_task_id("t2"),
            ],
            GroupRunOptions::new().with_concurrency(2),
        )
        .await
        .unwrap();
    assert_eq!(group.len(), 3);
    assert_eq!(group[0].info().task_id.as_deref(), Some("t0"));
    assert_eq!(group[1].info().task_id.as_deref(), Some("t1"));
    assert_eq!(group[2].info().task_id.as_deref(), Some("t2"));

    let paused = group.pause_all(2).await.unwrap();
    assert_eq!(paused.len(), 3);
    assert_eq!(paused[0].sandbox_id, group[0].id());
    assert_eq!(paused[2].sandbox_id, group[2].id());

    let resumed = group.resume_all(2).await.unwrap();
    assert_eq!(resumed.len(), 3);
    assert!(resumed.iter().all(|r| r.state == SandboxState::Running));

    let stopped = group.stop_all(2).await.unwrap();
    assert_eq!(stopped.len(), 3);
    assert!(group.iter().all(|s| s.is_stopped()));

    let seq_fail = Arc::new(AtomicUsize::new(0));
    let seq_fail_srv = Arc::clone(&seq_fail);
    let stopped_ids = Arc::new(Mutex::new(Vec::<String>::new()));
    let stopped_ids_srv = Arc::clone(&stopped_ids);

    let srv_fail = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => {
            let n = seq_fail_srv.fetch_add(1, Ordering::SeqCst);
            if n < 2 {
                let id = format!("stratabox-edge-01-ctr-surv{n}");
                MockResponse::json(
                    200,
                    sample_sandbox_json(&id, "edge-01", "container", "RUNNING"),
                )
            } else {
                MockResponse::json(
                    429,
                    json!({"code": "QUOTA_EXCEEDED", "message": "quota hit on 3rd sandbox"}),
                )
            }
        }
        ("DELETE", p) if p.starts_with("/v1/sandboxes/") => {
            let id = p.trim_start_matches("/v1/sandboxes/").to_string();
            stopped_ids_srv.lock().unwrap().push(id.clone());
            MockResponse::json(200, json!({"sandbox_id": id, "state": "STOPPED"}))
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let fail_client = StrataBoxClient::builder(&srv_fail.endpoint)
        .max_retries(0)
        .build()
        .unwrap();

    let err = fail_client
        .run_container_group(
            (ContainerRunArgs::new(), 3),
            GroupRunOptions::new()
                .with_concurrency(1)
                .with_cleanup_on_error(true),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, StrataBoxError::QuotaExceeded { .. }));

    let cleaned = stopped_ids.lock().unwrap().clone();
    assert_eq!(
        cleaned.len(),
        2,
        "both created survivors must be rolled back"
    );
    assert!(cleaned.contains(&"stratabox-edge-01-ctr-surv0".to_string()));
    assert!(cleaned.contains(&"stratabox-edge-01-ctr-surv1".to_string()));

    seq_fail.store(0, Ordering::SeqCst);
    stopped_ids.lock().unwrap().clear();

    let err2 = fail_client
        .run_container_group(
            (ContainerRunArgs::new(), 3),
            GroupRunOptions::new()
                .with_concurrency(1)
                .with_cleanup_on_error(false),
        )
        .await
        .unwrap_err();
    assert!(matches!(err2, StrataBoxError::QuotaExceeded { .. }));
    assert!(
        stopped_ids.lock().unwrap().is_empty(),
        "cleanup_on_error=false must not delete survivors"
    );
}

#[tokio::test]
async fn stream_shell_enforces_deadline_and_heterogeneous_group_works() {
    let srv = MockServer::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => {
            let body = req.json();
            let backend = body["backend"].as_str().unwrap_or("container");
            let code = match backend {
                "microvm" => "uvm",
                "fullvm" => "vm",
                _ => "ctr",
            };
            let id = format!("stratabox-edge-01-{code}-het1");
            MockResponse::json(200, sample_sandbox_json(&id, "edge-01", backend, "RUNNING"))
        }
        ("POST", p) if p.ends_with("/stream/start") => MockResponse::json(
            200,
            json!({"stream_id": "st-slow", "session_id": "default"}),
        ),
        ("POST", p) if p.ends_with("/stream/poll") => MockResponse::json(
            200,
            json!({
                "stream_id": "st-slow",
                "frames": [],
                "done": false,
                "truncated": false
            }),
        ),
        ("DELETE", p) if p.starts_with("/v1/sandboxes/") => {
            let id = p.trim_start_matches("/v1/sandboxes/");
            MockResponse::json(200, json!({"sandbox_id": id, "state": "STOPPED"}))
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let group = client
        .run_sandbox_group(
            vec![
                SandboxRunArgs::from(ContainerRunArgs::new()),
                SandboxRunArgs::from(MicroVmRunArgs::new()),
                SandboxRunArgs::from(VmRunArgs::new()),
            ],
            GroupRunOptions::new().with_concurrency(3),
        )
        .await
        .unwrap();
    assert_eq!(group.len(), 3);
    assert_eq!(group[0].backend(), BackendKind::Container);
    assert_eq!(group[1].backend(), BackendKind::MicroVm);
    assert_eq!(group[2].backend(), BackendKind::FullVm);

    let mut stream = group[0]
        .stream_shell(
            StreamShellRequest::new("sleep 10")
                .with_wait_ms(10)
                .with_poll_interval(Duration::from_millis(10))
                .with_timeout(Some(Duration::from_millis(35))),
        )
        .await
        .unwrap();
    let err = stream.next_frame().await.unwrap_err();
    assert!(matches!(err, StrataBoxError::Timeout { .. }));
    assert_eq!(err.edge_id(), Some("edge-01"));

    group.stop_all(3).await.unwrap();
}

#[tokio::test]
async fn sandbox_group_batch_ops_metadata_forwarding_and_error_isolation() {
    let next_id = Arc::new(AtomicUsize::new(0));
    let next_id_srv = Arc::clone(&next_id);

    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => {
            let idx = next_id_srv.fetch_add(1, Ordering::SeqCst);
            let id = format!("stratabox-edge-01-ctr-grp{idx}");
            MockResponse::json(200, sample_sandbox_json(&id, "edge-01", "container", "RUNNING"))
        }
        ("POST", p) if p.ends_with("/exec") => {
            let body = req.json();
            if p.contains("grp1") && body["cmd"].as_str() == Some("fail-on-1") {
                return MockResponse::json(
                    502,
                    json!({"code": "SANDBOX_FAILED", "message": "worker 1 crashed", "edge_id": "edge-01"}),
                );
            }
            MockResponse::json(
                200,
                json!({
                    "exit_code": 0,
                    "stdout": format!(
                        "cmd={};rollout={};step={};idem={};stdin={};max={};bg={};cwd={};user={};sess={}",
                        body["cmd"].as_str().unwrap_or(""),
                        body["rollout_id"].as_str().unwrap_or(""),
                        body["step_seq"].as_u64().unwrap_or(0),
                        body["idempotency_key"].as_str().unwrap_or(""),
                        body["stdin"].as_str().unwrap_or(""),
                        body["max_output_bytes"].as_u64().unwrap_or(0),
                        body["background"].as_bool().unwrap_or(false),
                        body["cwd"].as_str().unwrap_or(""),
                        body["user"].as_str().unwrap_or(""),
                        body["session_id"].as_str().unwrap_or(""),
                    ),
                    "stderr": "",
                    "truncated": false,
                    "duration_ms": 2
                }),
            )
        }
        ("POST", p) if p.ends_with("/files/write") => {
            let body = req.json();
            if p.contains("grp2") && body["path"].as_str() == Some("/fail") {
                return MockResponse::json(
                    403,
                    json!({"code": "FORBIDDEN", "message": "read-only path"}),
                );
            }
            let raw = B64.decode(body["content_b64"].as_str().unwrap()).unwrap();
            MockResponse::json(
                200,
                json!({"path": body["path"], "bytes_written": raw.len()}),
            )
        }
        ("GET", p) if p.starts_with("/v1/sandboxes/") && !p.ends_with("/diff_files") => {
            let id = p.trim_start_matches("/v1/sandboxes/");
            if id.contains("grp1") {
                return MockResponse::json(
                    404,
                    json!({"code": "NOT_FOUND", "message": "gone"}),
                );
            }
            MockResponse::json(200, sample_sandbox_json(id, "edge-01", "container", "RUNNING"))
        }
        ("PATCH", p) if p.ends_with("/network_rules") => {
            let id = p
                .trim_start_matches("/v1/sandboxes/")
                .trim_end_matches("/network_rules");
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "sandbox_id": id,
                    "network_rules": body["network_rules"],
                    "custom_network_allowlist": body["custom_network_allowlist"]
                }),
            )
        }
        ("GET", p) if p.ends_with("/diff_files") => {
            if p.contains("grp0") {
                MockResponse::json(
                    200,
                    json!({"files": [{"path": "/workspace/g0.txt", "change": "added", "size_bytes": 1}]}),
                )
            } else if p.contains("grp1") {
                MockResponse::json(
                    500,
                    json!({"code": "INTERNAL", "message": "diff error"}),
                )
            } else {
                MockResponse::json(200, json!({"files": []}))
            }
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::builder(&srv.endpoint)
        .max_retries(0)
        .build()
        .unwrap();
    let group = client
        .run_container_group(
            (ContainerRunArgs::new(), 3),
            GroupRunOptions::new().with_concurrency(2),
        )
        .await
        .unwrap();
    assert_eq!(group.len(), 3);

    let exec_results = group
        .run_shell_all(
            GroupExecRequest::broadcast("echo test")
                .with_session_id("s-rl")
                .with_cwd("/workspace")
                .with_env("RANK", "1")
                .with_user("runner")
                .with_timeout_ms(12_345)
                .with_max_output_bytes(4096)
                .with_background(true)
                .with_rollout_ids([Some("r0"), Some("r1"), Some("r2")])
                .with_step_seqs([Some(10), Some(11), Some(12)])
                .with_idempotency_keys([Some("k0"), Some("k1"), Some("k2")])
                .with_stdins([Some("in0"), Some("in1"), Some("in2")]),
            2,
        )
        .await
        .unwrap();
    assert_eq!(exec_results.len(), 3);
    for (idx, res) in exec_results.iter().enumerate() {
        let out = res.as_ref().unwrap();
        assert_eq!(
            out.stdout,
            format!(
                "cmd=echo test;rollout=r{idx};step={};idem=k{idx};stdin=in{idx};max=4096;bg=true;cwd=/workspace;user=runner;sess=s-rl",
                10 + idx
            )
        );
    }

    let isolated = group
        .run_shell_all(vec!["ok-0", "fail-on-1", "ok-2"], 3)
        .await
        .unwrap();
    assert!(isolated[0].is_ok());
    assert!(matches!(
        isolated[1],
        Err(StrataBoxError::SandboxFailed { .. })
    ));
    assert!(isolated[2].is_ok());

    assert!(matches!(
        group.run_shell_all(vec!["only-one"], 2).await,
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    let wr_shared = group
        .write_file_all(
            GroupFileWriteRequest::shared_path("/workspace/id.txt", ["a", "bb", "ccc"])
                .with_mode(0o640)
                .with_append(true),
            2,
        )
        .await
        .unwrap();
    assert_eq!(wr_shared[0].as_ref().unwrap().bytes_written, 1);
    assert_eq!(wr_shared[1].as_ref().unwrap().bytes_written, 2);
    assert_eq!(wr_shared[2].as_ref().unwrap().bytes_written, 3);

    let wr_iso = group
        .write_file_all(
            GroupFileWriteRequest::per_sandbox([("/ok0", "1"), ("/ok1", "2"), ("/fail", "3")]),
            3,
        )
        .await
        .unwrap();
    assert!(wr_iso[0].is_ok());
    assert!(wr_iso[1].is_ok());
    assert!(matches!(wr_iso[2], Err(StrataBoxError::Forbidden { .. })));

    assert!(matches!(
        group
            .write_file_all(GroupFileWriteRequest::shared_path("/a", ["only-one"]), 2)
            .await,
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    let refreshed = group.refresh_all(2).await;
    assert!(refreshed[0].is_ok());
    assert!(matches!(refreshed[1], Err(StrataBoxError::NotFound { .. })));
    assert!(refreshed[2].is_ok());

    let net_res = group
        .update_network_rules_all(
            GroupNetworkRulesRequest::broadcast(
                UpdateNetworkRulesRequest::default().with_rule("pypi", false),
            )
            .with_custom_allowlists([
                vec!["10.0.0.1:443"],
                vec!["10.0.0.2:443"],
                vec!["10.0.0.3:443"],
            ]),
            2,
        )
        .await
        .unwrap();
    assert_eq!(
        net_res[0].as_ref().unwrap().custom_network_allowlist,
        vec!["10.0.0.1:443"]
    );
    assert_eq!(
        net_res[2].as_ref().unwrap().custom_network_allowlist,
        vec!["10.0.0.3:443"]
    );

    let diffs = group.list_modified_files_all(2).await;
    assert_eq!(diffs[0].as_ref().unwrap().len(), 1);
    assert!(matches!(diffs[1], Err(StrataBoxError::Internal { .. })));
    assert!(diffs[2].as_ref().unwrap().is_empty());
}
