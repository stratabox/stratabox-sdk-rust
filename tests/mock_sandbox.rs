mod common;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use common::{sample_sandbox_json, MockResponse, MockServer};
use serde_json::{json, Value};
use std::time::Duration;
use stratabox_sdk::{
    BackendKind, ContainerRunArgs, ExecRequest, FnCallArgs, GpuMode, HttpProxyRequest, LayerKind,
    ListSandboxesFilter, MicroVmRunArgs, PackDiffRequest, QoSClass, SandboxRunArgs, SandboxState,
    StrataBoxClient, StrataBoxError, UpdateNetworkRulesRequest, VmRunArgs,
};

#[tokio::test]
async fn sandbox_backends_exec_lifecycle_and_auth_headers() {
    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/healthz") => MockResponse::json(200, json!({"status": "ok", "version": "0.1.0"})),

        ("POST", "/v1/sandboxes") => {
            let body = req.json();
            let backend = body["backend"].as_str().unwrap_or("container");
            let code = match backend {
                "microvm" => "uvm",
                "fullvm" => "vm",
                _ => "ctr",
            };
            let id = format!("stratabox-edge-01-{code}-abc123");
            MockResponse::json(200, sample_sandbox_json(&id, "edge-01", backend, "RUNNING"))
        }

        ("GET", "/v1/sandboxes") => MockResponse::json(
            200,
            json!({
                "sandboxes": [
                    sample_sandbox_json("stratabox-edge-01-ctr-abc123", "edge-01", "container", "RUNNING")
                ]
            }),
        ),

        ("DELETE", "/v1/sandboxes") => MockResponse::json(
            200,
            json!({
                "stopped_ids": ["stratabox-edge-01-ctr-abc123"],
                "failed": {}
            }),
        ),

        ("GET", p) if p.starts_with("/v1/sandboxes/") => {
            let id = p.trim_start_matches("/v1/sandboxes/");
            MockResponse::json(200, sample_sandbox_json(id, "edge-01", "container", "RUNNING"))
        }

        ("DELETE", p) if p.starts_with("/v1/sandboxes/") => {
            let id = p.trim_start_matches("/v1/sandboxes/");
            MockResponse::json(200, json!({"sandbox_id": id, "state": "STOPPED"}))
        }

        ("POST", p) if p.ends_with("/exec") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "exit_code": 0,
                    "stdout": format!("ran: {}", body["cmd"].as_str().unwrap_or("")),
                    "stderr": "",
                    "truncated": false,
                    "duration_ms": 7,
                    "replayed_from_log": body.get("idempotency_key").is_some(),
                    "background_pid": null
                }),
            )
        }

        ("POST", p) if p.ends_with("/http") => MockResponse::json(
            200,
            json!({
                "status": 200,
                "headers": {"content-type": "application/json"},
                "body_b64": B64.encode(br#"{"pong":true}"#)
            }),
        ),

        ("POST", p) if p.ends_with("/pause") => MockResponse::json(
            200,
            json!({
                "sandbox_id": "stratabox-edge-01-ctr-abc123",
                "state": "PAUSED",
                "reclaimed_bytes": 4096,
                "cgroup_reclaimed_bytes": 4096,
                "advised_vma_bytes": 2048
            }),
        ),

        ("POST", p) if p.ends_with("/resume") => MockResponse::json(
            200,
            json!({
                "sandbox_id": "stratabox-edge-01-ctr-abc123",
                "state": "RUNNING",
                "auto_resumed": false,
                "duration_ms": 12
            }),
        ),

        ("POST", p) if p.ends_with("/pack_diff") => MockResponse::json(
            200,
            json!({
                "layer_id": "ws/snap:v1",
                "layer_kind": "workspace",
                "size_bytes": 8192,
                "scrubbed_entries": 3
            }),
        ),

        ("PATCH", p) if p.ends_with("/network_rules") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "sandbox_id": "stratabox-edge-01-ctr-abc123",
                    "network_rules": body["network_rules"],
                    "custom_network_allowlist": body["custom_network_allowlist"]
                }),
            )
        }

        ("POST", "/v1/fncall/invoke") => MockResponse::json(
            200,
            json!({
                "exit_code": 0,
                "stdout": "42\n",
                "stderr": "",
                "truncated": false,
                "compile_duration_ms": 0,
                "run_duration_ms": 4,
                "warm_hit": true,
                "edge_id": "edge-01"
            }),
        ),

        (m, p) => MockResponse::json(
            404,
            json!({"code": "NOT_FOUND", "message": format!("unhandled {m} {p}")}),
        ),
    })
    .await;

    let client = StrataBoxClient::builder(&srv.endpoint)
        .token("test-bearer-token")
        .build()
        .unwrap();

    let health = client.healthz().await.unwrap();
    assert_eq!(health.status, "ok");

    let ctr = client
        .run_container(
            ContainerRunArgs::new()
                .with_base_layer("base:default")
                .with_qos_class(QoSClass::BE)
                .with_idle_auto_pause_ms(15_000),
        )
        .await
        .unwrap();
    assert_eq!(ctr.edge_id(), "edge-01");
    assert_eq!(ctr.backend(), BackendKind::Container);
    assert_eq!(ctr.state(), SandboxState::Running);

    let uvm = client.run_microvm(MicroVmRunArgs::new()).await.unwrap();
    assert_eq!(uvm.backend(), BackendKind::MicroVm);

    let vm = client.run_vm(VmRunArgs::new()).await.unwrap();
    assert_eq!(vm.backend(), BackendKind::FullVm);

    let unified = client
        .run_sandbox(SandboxRunArgs::new(BackendKind::Container).with_task_id("task-unified"))
        .await
        .unwrap();
    assert_eq!(unified.backend(), BackendKind::Container);

    let fn_out = client
        .run_fncall(
            FnCallArgs::python("print(42)")
                .with_warm_python(true)
                .with_gpu_mode(GpuMode::None),
        )
        .await
        .unwrap();
    assert!(fn_out.ok());
    assert!(fn_out.warm_hit);
    assert_eq!(fn_out.duration_ms(), 4);

    let fetched = client.get_sandbox(ctr.id()).await.unwrap();
    assert_eq!(fetched.id(), ctr.id());

    let listed = client
        .list_sandboxes(
            &ListSandboxesFilter::new()
                .with_project_id("root")
                .with_state(SandboxState::Running)
                .with_backend(BackendKind::Container)
                .with_task_id("task-1")
                .with_include_stopped(true),
        )
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);

    let batch_stop = client.stop_project_sandboxes("root").await.unwrap();
    assert_eq!(batch_stop.stopped_ids.len(), 1);
    assert_eq!(batch_stop.stopped_count(), 1);
    assert!(matches!(
        client.stop_project_sandboxes("   ").await,
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    let refreshed = ctr.refresh().await.unwrap();
    assert_eq!(refreshed.sandbox_id, ctr.id());

    let sh = ctr.run_shell("echo hi").await.unwrap();
    assert!(sh.ok());
    assert_eq!(sh.stdout, "ran: echo hi");

    let sh_idem = ctr
        .run_shell_with(&ExecRequest::new("ls").with_idempotency_key("k1"))
        .await
        .unwrap();
    assert!(sh_idem.replayed_from_log);

    let http_res = ctr
        .http_request(&HttpProxyRequest::new("GET", "http://127.0.0.1:8000/ping"))
        .await
        .unwrap();
    assert_eq!(http_res.status, 200);
    let parsed_json: Value = http_res.json().unwrap();
    assert_eq!(parsed_json["pong"], true);

    let paused = ctr.pause().await.unwrap();
    assert_eq!(paused.state, SandboxState::Paused);
    assert_eq!(ctr.state(), SandboxState::Paused);

    ctr.run_shell("echo wake").await.unwrap();
    assert_eq!(ctr.state(), SandboxState::Running);

    let resumed = ctr.resume().await.unwrap();
    assert_eq!(resumed.state, SandboxState::Running);

    let packed = ctr
        .pack_diff(
            &PackDiffRequest::new()
                .with_layer_id("ws/snap:v1")
                .with_layer_kind(LayerKind::Workspace)
                .with_scrub_paths(["/tmp/build.log"]),
        )
        .await
        .unwrap();
    assert_eq!(packed.layer_id, "ws/snap:v1");
    assert_eq!(packed.scrubbed_entries, 3);

    let net = ctr
        .update_network_rules(
            &UpdateNetworkRulesRequest::default()
                .with_rule("pypi", false)
                .with_custom_allowlist(["10.0.0.1:443"]),
        )
        .await
        .unwrap();
    assert_eq!(net.network_rules.get("pypi"), Some(&false));
    assert_eq!(ctr.info().custom_network_allowlist, vec!["10.0.0.1:443"]);

    let stopped = ctr.stop().await.unwrap();
    assert_eq!(stopped.state, SandboxState::Stopped);
    assert!(ctr.is_stopped());

    let direct_stop = client.stop_sandbox(uvm.id()).await.unwrap();
    assert_eq!(direct_stop.state, SandboxState::Stopped);

    let recorded = srv.recorded();
    assert!(recorded
        .iter()
        .all(|r| r.headers.get("authorization").map(String::as_str)
            == Some("Bearer test-bearer-token")));
    let list_req = recorded
        .iter()
        .find(|r| r.method == "GET" && r.path == "/v1/sandboxes")
        .unwrap();
    assert!(list_req.query.contains("project_id=root"));
    assert!(list_req.query.contains("state=RUNNING"));
    assert!(list_req.query.contains("backend=container"));
    assert!(list_req.query.contains("include_stopped=true"));
}

#[tokio::test]
async fn server_first_edge_id_and_backend_resolution() {
    let srv = MockServer::start(|req| match req.path.as_str() {
        "/v1/sandboxes/opaque-id" => MockResponse::json(
            200,
            json!({
                "sandbox_id": "opaque-nonstandard-id",
                "edge_id": "explicit-edge",
                "backend": "microvm",
                "state": "RUNNING",
                "project_id": "root"
            }),
        ),
        "/v1/sandboxes/fallback-id" => MockResponse::json(
            200,
            json!({
                "sandbox_id": "stratabox-edge-fallback-vm-deadbeef",
                "edge_id": "",
                "state": "RUNNING",
                "project_id": "root"
            }),
        ),
        "/v1/sandboxes/bad-id" => MockResponse::json(
            200,
            json!({
                "sandbox_id": "invalid-no-prefix",
                "edge_id": "",
                "state": "RUNNING",
                "project_id": "root"
            }),
        ),
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();

    let s1 = client.get_sandbox("opaque-id").await.unwrap();
    assert_eq!(s1.edge_id(), "explicit-edge");
    assert_eq!(s1.backend(), BackendKind::MicroVm);

    let s2 = client.get_sandbox("fallback-id").await.unwrap();
    assert_eq!(s2.edge_id(), "edge-fallback");
    assert_eq!(s2.backend(), BackendKind::FullVm);

    let err = client.get_sandbox("bad-id").await.unwrap_err();
    assert!(matches!(err, StrataBoxError::InvalidSandboxId(_)));
}

#[tokio::test]
async fn zero_timeout_ms_falls_back_to_default_exec_timeout_on_wire() {
    let srv = MockServer::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => MockResponse::json(
            200,
            sample_sandbox_json(
                "stratabox-edge-01-ctr-to0",
                "edge-01",
                "container",
                "RUNNING",
            ),
        ),
        ("POST", p) if p.ends_with("/exec") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "exit_code": 0,
                    "stdout": format!("timeout_ms={}", body["timeout_ms"].as_u64().unwrap_or(0)),
                    "stderr": "",
                    "truncated": false,
                    "duration_ms": 1
                }),
            )
        }
        ("POST", "/v1/fncall/invoke") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "exit_code": 0,
                    "stdout": format!("timeout_ms={}", body["timeout_ms"].as_u64().unwrap_or(0)),
                    "stderr": "",
                    "truncated": false,
                    "compile_duration_ms": 0,
                    "run_duration_ms": 1,
                    "warm_hit": true,
                    "edge_id": "edge-01"
                }),
            )
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let sbx = client.run_container(ContainerRunArgs::new()).await.unwrap();

    let exec_res = sbx
        .run_shell_with(&ExecRequest::new("echo ok").with_timeout_ms(0))
        .await
        .unwrap();
    assert_eq!(exec_res.stdout, "timeout_ms=60000");

    let fn_res = client
        .run_fncall(FnCallArgs::python("print(1)").with_timeout_ms(0))
        .await
        .unwrap();
    assert_eq!(fn_res.stdout, "timeout_ms=60000");

    let fn_res2 = client
        .run_fncall_with_timeout(FnCallArgs::python("print(1)"), Duration::ZERO)
        .await
        .unwrap();
    assert_eq!(fn_res2.stdout, "timeout_ms=60000");
}
