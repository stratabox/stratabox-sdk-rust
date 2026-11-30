mod common;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use common::{sample_sandbox_json, MockResponse, MockServer};
use serde_json::json;
use stratabox_sdk::{
    BackendKind, CloneSnapshotRequest, CreateProjectRequest, CreateSnapshotRequest, FnCallArgs,
    IssueTokenRequest, MicroVmRunArgs, Permission, PlacementSelectRequest, ProjectQuotas, QoSClass,
    RegisterEdgeRequest, SnapshotKind, SnapshotRestoreMode, StrataBoxClient,
};

#[tokio::test]
async fn iam_projects_tokens_and_fleet_placement() {
    let srv = MockServer::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/iam/projects") => MockResponse::json(
            200,
            json!({
                "project": {
                    "project_id": "proj-child",
                    "name": "child",
                    "parent_project_id": "root",
                    "children_ids": [],
                    "permissions": ["create", "delete"],
                    "quotas": {"max_cpu_cores": 8, "max_memory_mb": 8192, "max_sandboxes_total": 4, "max_sandboxes_per_backend": {"container": 4}},
                    "self_usage": {},
                    "created_at_ms": 1700000000000u64
                },
                "initial_token": "tok-child-secret"
            }),
        ),
        ("GET", "/v1/iam/projects/proj-child") => MockResponse::json(
            200,
            json!({
                "project_id": "proj-child",
                "name": "child",
                "parent_project_id": "root",
                "children_ids": [],
                "permissions": ["create", "delete"],
                "quotas": {"max_cpu_cores": 8, "max_memory_mb": 8192, "max_sandboxes_total": 4, "max_sandboxes_per_backend": {"container": 4}},
                "self_usage": {},
                "created_at_ms": 1700000000000u64
            }),
        ),
        ("PATCH", "/v1/iam/projects/proj-child/quotas") => MockResponse::json(
            200,
            json!({
                "project_id": "proj-child",
                "name": "child",
                "parent_project_id": "root",
                "children_ids": [],
                "permissions": ["create", "delete"],
                "quotas": {"max_cpu_cores": 16, "max_memory_mb": 16384, "max_sandboxes_total": 8, "max_sandboxes_per_backend": {}},
                "self_usage": {},
                "created_at_ms": 1700000000000u64
            }),
        ),
        ("POST", "/v1/iam/tokens") => MockResponse::json(
            200,
            json!({
                "token": "tok-scoped-1",
                "token_id": "tid-1",
                "auth": {
                    "token_id": "tid-1",
                    "principal": "runner",
                    "project_id": "proj-child",
                    "permissions": ["create"],
                    "expires_at_ms": 1800000000000u64
                }
            }),
        ),
        ("GET", "/v1/watcher/fleet") => MockResponse::json(
            200,
            json!({
                "version": 5,
                "timestamp_ms": 1700000000000u64,
                "on_prem_utilization": 0.25,
                "edges": [{
                    "edge_id": "edge-01",
                    "healthy": true,
                    "endpoint": "http://127.0.0.1:9001",
                    "is_cloud": false,
                    "supported_backends": ["container", "microvm", "fncall"],
                    "hardware_tags": ["nvme"],
                    "cached_layers": ["base:default"],
                    "cpu_utilization": 0.1,
                    "cpu_cores_total": 32,
                    "memory_used_mb": 1024,
                    "memory_total_mb": 65536,
                    "active_sandboxes": 1,
                    "max_sandboxes": 64,
                    "counts_by_group": [],
                    "timestamp_ms": 1700000000000u64
                }]
            }),
        ),
        ("POST", "/v1/watcher/edges/register") => {
            MockResponse::json(200, json!({"registered": true, "fleet_size": 2}))
        }
        ("POST", "/v1/placement/select") => MockResponse::json(
            200,
            json!({
                "edge_id": "edge-01",
                "endpoint": "http://127.0.0.1:9001",
                "is_cloud": false,
                "effective_load": 0.12
            }),
        ),
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();

    let created_proj = client
        .create_project(
            &CreateProjectRequest::new("child", ProjectQuotas::new(8, 8192, 4))
                .with_parent_project_id("root")
                .with_permissions([Permission::Create, Permission::Delete])
                .with_issue_initial_token(true),
        )
        .await
        .unwrap();
    assert_eq!(created_proj.project.project_id, "proj-child");
    assert_eq!(
        created_proj.initial_token.as_deref(),
        Some("tok-child-secret")
    );

    let proj = client.get_project("proj-child").await.unwrap();
    assert_eq!(proj.name, "child");

    let updated_proj = client
        .update_project_quotas("proj-child", ProjectQuotas::new(16, 16384, 8))
        .await
        .unwrap();
    assert_eq!(updated_proj.quotas.max_cpu_cores, 16);

    let tok = client
        .issue_token(
            &IssueTokenRequest::new("proj-child", "runner")
                .with_permissions([Permission::Create])
                .with_ttl_secs(3600),
        )
        .await
        .unwrap();
    assert_eq!(tok.token, "tok-scoped-1");

    let fleet = client.get_fleet().await.unwrap();
    assert_eq!(fleet.edges.len(), 1);
    assert!(fleet.edges[0].load_ratio() > 0.0);

    let reg = client
        .register_edge(&RegisterEdgeRequest::new(
            "edge-02",
            "http://127.0.0.1:9002",
        ))
        .await
        .unwrap();
    assert!(reg.registered && reg.fleet_size == 2);

    let placed = client
        .select_placement(
            &PlacementSelectRequest::new(BackendKind::Container)
                .with_required_layers(["base:default"])
                .with_memory_limit_mb(2048)
                .with_cpu_cores_limit(2),
        )
        .await
        .unwrap();
    assert_eq!(placed.edge_id, "edge-01");
}

#[tokio::test]
async fn vm_snapshots_clone_fncall_outputs_and_fleet_metrics() {
    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => MockResponse::json(
            200,
            sample_sandbox_json("stratabox-edge-01-uvm-s1", "edge-01", "microvm", "RUNNING"),
        ),
        ("POST", "/v1/sandboxes/stratabox-edge-01-uvm-s1/snapshots") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "snapshot": {
                        "snapshot_id": body["snapshot_id"].as_str().unwrap_or("snap-auto"),
                        "source_sandbox_id": "stratabox-edge-01-uvm-s1",
                        "edge_id": "edge-01",
                        "backend": "microvm",
                        "snapshot_kind": body["snapshot_kind"],
                        "mem_size_bytes": 536_870_912u64,
                        "dirty_bytes": 4096u64,
                        "memory_limit_mb": 512u64,
                        "cpu_cores_limit": 2u32,
                        "created_at_ms": 1700000000000u64,
                        "labels": body["labels"]
                    },
                    "duration_ms": 18
                }),
            )
        }
        ("GET", "/v1/snapshots") => MockResponse::json(
            200,
            json!({
                "snapshots": [{
                    "snapshot_id": "snap-v1",
                    "source_sandbox_id": "stratabox-edge-01-uvm-s1",
                    "edge_id": "edge-01",
                    "backend": "microvm",
                    "snapshot_kind": "full",
                    "mem_size_bytes": 536_870_912u64,
                    "memory_limit_mb": 512u64,
                    "cpu_cores_limit": 2u32,
                    "created_at_ms": 1700000000000u64
                }]
            }),
        ),
        ("GET", "/v1/snapshots/snap-v1") => MockResponse::json(
            200,
            json!({
                "snapshot_id": "snap-v1",
                "source_sandbox_id": "stratabox-edge-01-uvm-s1",
                "edge_id": "edge-01",
                "backend": "microvm",
                "snapshot_kind": "full",
                "mem_size_bytes": 536_870_912u64,
                "memory_limit_mb": 512u64,
                "cpu_cores_limit": 2u32,
                "created_at_ms": 1700000000000u64
            }),
        ),
        ("POST", "/v1/snapshots/snap-v1/clone") => MockResponse::json(
            200,
            sample_sandbox_json(
                "stratabox-edge-01-uvm-clone1",
                "edge-01",
                "microvm",
                "RUNNING",
            ),
        ),
        ("DELETE", "/v1/snapshots/snap-v1") => {
            MockResponse::json(200, json!({"snapshot_id": "snap-v1", "deleted": true}))
        }
        ("POST", "/v1/fncall/invoke") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "exit_code": 0,
                    "stdout": body["env"]["GREETING"].as_str().unwrap_or(""),
                    "stderr": "",
                    "truncated": false,
                    "compile_duration_ms": 0,
                    "run_duration_ms": 3,
                    "warm_hit": true,
                    "edge_id": "edge-01",
                    "output_files_b64": {"out.txt": B64.encode(b"artifact-data")}
                }),
            )
        }
        ("GET", "/v1/watcher/fleet") => MockResponse::json(
            200,
            json!({
                "version": 12,
                "timestamp_ms": 1700000020000u64,
                "on_prem_utilization": 0.35,
                "total_fncall_warm_hits": 420,
                "total_fncall_invocations": 500,
                "edges": [{
                    "edge_id": "edge-01",
                    "healthy": true,
                    "endpoint": "http://127.0.0.1:9001",
                    "fncall_warm_pool": 8,
                    "fncall_warm_hits": 420,
                    "fncall_invocations": 500,
                    "host_resources": {
                        "host_cpu_utilization": 0.15,
                        "mem_available_mb": 48000,
                        "mem_total_mb": 65536,
                        "swap_free_mb": 4096,
                        "swap_total_mb": 4096,
                        "disk_available_mb": 200000,
                        "disk_total_mb": 500000,
                        "inode_free_pct": 98.5
                    }
                }]
            }),
        ),
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let sbx = client.run_microvm(MicroVmRunArgs::new()).await.unwrap();

    let snap = sbx
        .create_snapshot(
            &CreateSnapshotRequest::new()
                .with_snapshot_id("snap-v1")
                .with_snapshot_kind(SnapshotKind::Full)
                .with_label("env", "rl"),
        )
        .await
        .unwrap();
    assert_eq!(snap.snapshot.snapshot_id, "snap-v1");
    assert_eq!(client.list_snapshots().await.unwrap().len(), 1);
    assert_eq!(
        client.get_snapshot("snap-v1").await.unwrap().snapshot_id,
        "snap-v1"
    );
    let cloned = client
        .clone_snapshot(
            "snap-v1",
            &CloneSnapshotRequest::new()
                .with_restore_mode(SnapshotRestoreMode::Uffd)
                .with_qos_class(QoSClass::LS),
        )
        .await
        .unwrap();
    assert_eq!(cloned.id(), "stratabox-edge-01-uvm-clone1");
    assert!(client.delete_snapshot("snap-v1").await.unwrap().deleted);

    let fn_res = client
        .run_fncall(
            FnCallArgs::python("import os; print(os.environ['GREETING'])")
                .with_env("GREETING", "hello-env")
                .with_return_workspace_files(true),
        )
        .await
        .unwrap();
    assert_eq!(fn_res.stdout, "hello-env");
    let files = fn_res.decode_output_files().unwrap();
    assert_eq!(
        files.get("out.txt").map(Vec::as_slice),
        Some(&b"artifact-data"[..])
    );

    let fleet = client.get_fleet().await.unwrap();
    assert_eq!(fleet.total_fncall_warm_hits, 420);
    assert_eq!(fleet.total_fncall_invocations, 500);
    assert_eq!(fleet.edges[0].fncall_warm_pool, 8);
    assert_eq!(fleet.edges[0].fncall_warm_hits, 420);
    assert_eq!(fleet.edges[0].fncall_invocations, 500);
    let hr = fleet.edges[0].host_resources.as_ref().unwrap();
    assert_eq!(hr.mem_available_mb, 48000);
    assert!((hr.inode_free_pct - 98.5).abs() < 1e-9);
}
