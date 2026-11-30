mod common;

use common::{sample_sandbox_json, MockResponse, MockServer};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use stratabox_sdk::{
    BackendKind, ContainerRunArgs, FileChangeKind, FnCallArgs, ProjectQuotas, StrataBoxClient,
};

#[tokio::test]
async fn auto_pause_telemetry_headers_and_quota_helpers() {
    let create_attempts = Arc::new(AtomicUsize::new(0));
    let create_attempts_srv = Arc::clone(&create_attempts);
    let exec_attempts = Arc::new(AtomicUsize::new(0));
    let exec_attempts_srv = Arc::clone(&exec_attempts);
    let fncall_attempts = Arc::new(AtomicUsize::new(0));
    let fncall_attempts_srv = Arc::clone(&fncall_attempts);

    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => {
            let n = create_attempts_srv.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                MockResponse::json(
                    503,
                    json!({
                        "code": "RESOURCE_EXHAUSTED",
                        "message": "tight edge saturated",
                        "edge_id": "edge-tight"
                    }),
                )
            } else {
                let mut val = sample_sandbox_json(
                    "stratabox-edge-02-ctr-obs1",
                    "edge-02",
                    "container",
                    "RUNNING",
                );
                val["pause_count"] = json!(0);
                val["auto_pause_count"] = json!(0);
                val["resume_count"] = json!(0);
                val["auto_resume_count"] = json!(0);
                val["reclaimed_bytes"] = json!(0);
                val["total_paused_ms"] = json!(0);
                MockResponse::json(200, val).with_header("X-StrataBox-Placement-Retries", "2")
            }
        }

        ("GET", "/v1/sandboxes/stratabox-edge-02-ctr-obs1") => {
            let mut val = sample_sandbox_json(
                "stratabox-edge-02-ctr-obs1",
                "edge-02",
                "container",
                "RUNNING",
            );
            val["pause_count"] = json!(3);
            val["auto_pause_count"] = json!(2);
            val["resume_count"] = json!(3);
            val["auto_resume_count"] = json!(2);
            val["reclaimed_bytes"] = json!(134_217_728u64);
            val["total_paused_ms"] = json!(45_000u64);
            MockResponse::json(200, val)
        }

        ("POST", "/v1/sandboxes/stratabox-edge-02-ctr-obs1/exec") => {
            let body = req.json();
            let cmd = body["cmd"].as_str().unwrap_or("");
            if cmd == "body-telemetry" {
                let n = exec_attempts_srv.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    return MockResponse::json(
                        429,
                        json!({"code": "QUOTA_EXCEEDED", "message": "temporary throttle"}),
                    );
                }
                MockResponse::json(
                    200,
                    json!({
                        "exit_code": 0,
                        "stdout": "woke-body\n",
                        "stderr": "",
                        "truncated": false,
                        "duration_ms": 51,
                        "auto_resumed": true,
                        "auto_resume_ms": 34
                    }),
                )
                .with_header("X-StrataBox-Auto-Resumed", "true")
                .with_header("X-StrataBox-Auto-Resume-Ms", "34")
            } else if cmd == "header-fallback" {
                MockResponse::json(
                    200,
                    json!({
                        "exit_code": 0,
                        "stdout": "woke-header\n",
                        "stderr": "",
                        "truncated": false,
                        "duration_ms": 70
                    }),
                )
                .with_header("X-StrataBox-Auto-Resumed", "true")
                .with_header("X-StrataBox-Auto-Resume-Ms", "57")
            } else {
                MockResponse::json(
                    200,
                    json!({
                        "exit_code": 0,
                        "stdout": "steady\n",
                        "stderr": "",
                        "truncated": false,
                        "duration_ms": 3
                    }),
                )
                .with_header("X-StrataBox-Auto-Resumed", "false")
                .with_header("X-StrataBox-Auto-Resume-Ms", "0")
            }
        }

        ("POST", "/v1/fncall/invoke") => {
            let n = fncall_attempts_srv.fetch_add(1, Ordering::SeqCst);
            if n < 2 {
                return MockResponse::json(
                    503,
                    json!({"code": "RESOURCE_EXHAUSTED", "message": "retryable"}),
                );
            }
            MockResponse::json(
                200,
                json!({
                    "exit_code": 0,
                    "stdout": "ok\n",
                    "stderr": "",
                    "truncated": false,
                    "compile_duration_ms": 0,
                    "run_duration_ms": 2,
                    "warm_hit": true,
                    "edge_id": "edge-02"
                }),
            )
            .with_header("X-StrataBox-Placement-Retries", "3")
        }

        ("GET", "/v1/watcher/fleet") => MockResponse::json(
            200,
            json!({
                "version": 9,
                "timestamp_ms": 1700000010000u64,
                "on_prem_utilization": 0.42,
                "total_paused_sandboxes": 5,
                "total_auto_pause_count": 14,
                "total_auto_resume_count": 9,
                "total_reclaimed_bytes": 1_073_741_824u64,
                "total_paused_gib_hours_saved": 1.75,
                "edges": [
                    {
                        "edge_id": "edge-01",
                        "healthy": true,
                        "endpoint": "http://127.0.0.1:9001",
                        "is_cloud": false,
                        "supported_backends": ["container"],
                        "hardware_tags": [],
                        "cached_layers": ["base:default"],
                        "cpu_utilization": 0.2,
                        "cpu_cores_total": 16,
                        "memory_used_mb": 2048,
                        "memory_total_mb": 32768,
                        "active_sandboxes": 3,
                        "max_sandboxes": 64,
                        "counts_by_group": [],
                        "timestamp_ms": 1700000010000u64,
                        "paused_sandboxes": 2,
                        "auto_pause_count": 6,
                        "auto_resume_count": 4,
                        "reclaimed_bytes_total": 536_870_912u64,
                        "paused_gib_hours_saved": 0.75
                    },
                    {
                        "edge_id": "edge-02",
                        "healthy": true,
                        "endpoint": "http://127.0.0.1:9002",
                        "is_cloud": false,
                        "supported_backends": ["container"],
                        "hardware_tags": [],
                        "cached_layers": ["base:default"],
                        "cpu_utilization": 0.3,
                        "cpu_cores_total": 16,
                        "memory_used_mb": 4096,
                        "memory_total_mb": 32768,
                        "active_sandboxes": 4,
                        "max_sandboxes": 64,
                        "counts_by_group": [],
                        "timestamp_ms": 1700000010000u64,
                        "paused_sandboxes": 3,
                        "auto_pause_count": 8,
                        "auto_resume_count": 5,
                        "reclaimed_bytes_total": 536_870_912u64,
                        "paused_gib_hours_saved": 1.0
                    }
                ]
            }),
        ),

        ("GET", "/v1/sandboxes/stratabox-edge-02-ctr-obs1/diff_files") => MockResponse::json(
            200,
            json!({
                "files": [
                    {"path": "/workspace/new.txt", "change": "added", "size_bytes": 12},
                    {"path": "/workspace/mod.txt", "change": "modified", "size_bytes": 34},
                    {"path": "/workspace/del.txt", "change": "deleted", "size_bytes": 0},
                    {"path": "/workspace/dir", "change": "opaque_dir", "size_bytes": 0}
                ]
            }),
        ),

        ("DELETE", "/v1/sandboxes") => MockResponse::json(
            200,
            json!({
                "stopped_ids": ["stratabox-edge-02-ctr-obs1", "stratabox-edge-02-ctr-obs2"],
                "failed": {}
            }),
        ),

        ("PATCH", "/v1/iam/projects/proj-obs/quotas") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "project_id": "proj-obs",
                    "name": "obs",
                    "parent_project_id": "root",
                    "children_ids": [],
                    "permissions": ["create", "delete"],
                    "quotas": body["quotas"],
                    "self_usage": {},
                    "created_at_ms": 1700000000000u64
                }),
            )
        }

        (m, p) => MockResponse::json(
            404,
            json!({"code": "NOT_FOUND", "message": format!("unhandled {m} {p}")}),
        ),
    })
    .await;

    let client = StrataBoxClient::builder(&srv.endpoint)
        .max_retries(3)
        .retry_base_delay(Duration::from_millis(2))
        .retry_max_delay(Duration::from_millis(8))
        .build()
        .unwrap();

    let sbx = client
        .run_container(ContainerRunArgs::new().with_idle_auto_pause_ms(1_000))
        .await
        .unwrap();
    let created_info = sbx.info();
    assert_eq!(created_info.retry_count, 1);
    assert_eq!(created_info.placement_retries, 2);
    assert_eq!(client.last_retry_count(), 1);

    let refreshed = sbx.refresh().await.unwrap();
    assert_eq!(refreshed.pause_count, 3);
    assert_eq!(refreshed.auto_pause_count, 2);
    assert_eq!(refreshed.resume_count, 3);
    assert_eq!(refreshed.auto_resume_count, 2);
    assert_eq!(refreshed.reclaimed_bytes, 134_217_728);
    assert_eq!(refreshed.total_paused_ms, 45_000);
    assert_eq!(refreshed.retry_count, 0);
    assert_eq!(refreshed.placement_retries, 2);
    assert_eq!(sbx.info().placement_retries, 2);

    let exec_body = sbx.run_shell("body-telemetry").await.unwrap();
    assert!(exec_body.auto_resumed);
    assert_eq!(exec_body.auto_resume_ms, 34);
    assert_eq!(exec_body.retry_count, 1);

    let exec_hdr = sbx.run_shell("header-fallback").await.unwrap();
    assert!(exec_hdr.auto_resumed);
    assert_eq!(exec_hdr.auto_resume_ms, 57);
    assert_eq!(exec_hdr.retry_count, 0);

    let exec_steady = sbx.run_shell("steady").await.unwrap();
    assert!(!exec_steady.auto_resumed);
    assert_eq!(exec_steady.auto_resume_ms, 0);
    assert_eq!(exec_steady.retry_count, 0);

    let fn_res = client
        .run_fncall(FnCallArgs::python("print('ok')"))
        .await
        .unwrap();
    assert_eq!(fn_res.retry_count, 2);
    assert_eq!(fn_res.placement_retries, 3);

    let fleet = client.get_fleet().await.unwrap();
    assert_eq!(fleet.total_paused_sandboxes, 5);
    assert_eq!(fleet.total_auto_pause_count, 14);
    assert_eq!(fleet.total_auto_resume_count, 9);
    assert_eq!(fleet.total_reclaimed_bytes, 1_073_741_824);
    assert!((fleet.total_paused_gib_hours_saved - 1.75).abs() < 1e-9);
    assert_eq!(fleet.edges[0].paused_sandboxes, 2);
    assert_eq!(fleet.edges[0].auto_pause_count, 6);
    assert_eq!(fleet.edges[0].auto_resume_count, 4);
    assert_eq!(fleet.edges[0].reclaimed_bytes_total, 536_870_912);
    assert!((fleet.edges[0].paused_gib_hours_saved - 0.75).abs() < 1e-9);
    assert_eq!(fleet.edges[1].paused_sandboxes, 3);
    assert_eq!(fleet.edges[1].auto_pause_count, 8);
    assert_eq!(fleet.edges[1].auto_resume_count, 5);
    assert_eq!(fleet.edges[1].reclaimed_bytes_total, 536_870_912);
    assert!((fleet.edges[1].paused_gib_hours_saved - 1.0).abs() < 1e-9);

    let diff = sbx.list_modified_files().await.unwrap();
    assert_eq!(diff.len(), 4);
    assert_eq!(diff[0].kind(), FileChangeKind::Added);
    assert_eq!(diff[1].kind(), FileChangeKind::Modified);
    assert_eq!(diff[2].kind(), FileChangeKind::Deleted);
    assert_eq!(diff[3].kind(), FileChangeKind::OpaqueDir);
    assert!(diff.iter().all(|m| m.kind() == m.change));

    let stop_res = client.stop_project_sandboxes("proj-obs").await.unwrap();
    assert_eq!(stop_res.stopped_count(), 2);
    assert_eq!(stop_res.stopped_count(), stop_res.stopped_ids.len());

    let quotas = ProjectQuotas::default()
        .with_max_cpu_cores(12)
        .with_max_memory_mb(12_288)
        .with_max_sandboxes_total(6)
        .with_backend_limit(BackendKind::Container, 4);
    let updated = client
        .update_project_quotas("proj-obs", quotas.clone())
        .await
        .unwrap();
    assert_eq!(updated.quotas, quotas);
}
