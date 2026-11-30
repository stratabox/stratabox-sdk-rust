mod common;

use bytes::Bytes;
use common::{sample_sandbox_json, MockResponse, MockServer, VecChunkStream};
use serde_json::json;
use std::collections::{BTreeMap, VecDeque};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use stratabox_sdk::constants::{HEADER_AUTO_RESUMED, HEADER_TRANSFER_TICKET};
use stratabox_sdk::{
    pack_dir_to_tar_gz, safe_extract_tar_bytes, ContainerArgs, CreateSandboxRequest, FullVmArgs,
    GpuMode, MicroVmArgs, RawFileUploadOptions, SandboxRunArgs, SandboxState, StrataBoxClient,
    StrataBoxError, TransferTicketResponse,
};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[tokio::test]
async fn gpu_mig_and_time_machine_wire_contracts_across_all_args() {
    assert_eq!(GpuMode::from_str("none").unwrap(), GpuMode::None);
    assert_eq!(GpuMode::from_str("SHARED").unwrap(), GpuMode::Shared);
    assert_eq!(
        GpuMode::from_str("exclusive_mig").unwrap(),
        GpuMode::ExclusiveMig
    );
    assert!(matches!(
        GpuMode::from_str("bogus"),
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    let ctr_wire = ContainerArgs::new()
        .with_base_layer("base:cuda12")
        .with_gpu_mode(GpuMode::ExclusiveMig)
        .with_gpu_count(2)
        .with_knowledge_cutoff("2025-03-01")
        .with_blocked_repos(["django/django", "https://github.com/pallets/flask.git"]);
    let unified: SandboxRunArgs = ctr_wire.into();
    let req = unified.to_wire(None).unwrap();
    let serialized = serde_json::to_value(&req).unwrap();
    assert_eq!(serialized["gpu_mode"], "exclusive_mig");
    assert_eq!(serialized["gpu_count"], 2);
    assert_eq!(serialized["knowledge_cutoff"], "2025-03-01");
    assert_eq!(
        serialized["blocked_repos"],
        json!(["django/django", "https://github.com/pallets/flask.git"])
    );

    let default_req = SandboxRunArgs::default().to_wire(None).unwrap();
    let default_json = serde_json::to_value(&default_req).unwrap();
    assert_eq!(default_json["gpu_mode"], "none");
    assert!(default_json.get("gpu_count").is_none());
    assert!(default_json.get("knowledge_cutoff").is_none());
    assert!(default_json.get("blocked_repos").is_none());

    let uvm_req: SandboxRunArgs = MicroVmArgs::new()
        .with_knowledge_cutoff("2024-12-31T23:59:59Z")
        .with_blocked_repo("astropy/astropy")
        .into();
    let uvm_wire = uvm_req.to_wire(None).unwrap();
    assert_eq!(
        uvm_wire.knowledge_cutoff.as_deref(),
        Some("2024-12-31T23:59:59Z")
    );
    assert_eq!(uvm_wire.blocked_repos, vec!["astropy/astropy"]);

    let vm_req: SandboxRunArgs = FullVmArgs::new()
        .with_gpu_mode(GpuMode::Shared)
        .with_gpu_count(1)
        .into();
    let vm_wire = vm_req.to_wire(None).unwrap();
    assert_eq!(vm_wire.gpu_mode, GpuMode::Shared);
    assert_eq!(vm_wire.gpu_count, Some(1));

    // Validation checks
    let bad_gpu: SandboxRunArgs = ContainerArgs::new().with_gpu_count(0).into();
    assert!(matches!(
        bad_gpu.to_wire(None),
        Err(StrataBoxError::InvalidArgument { .. })
    ));
    let bad_cutoff: SandboxRunArgs = ContainerArgs::new().with_knowledge_cutoff("   ").into();
    assert!(matches!(
        bad_cutoff.to_wire(None),
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    // Roundtrip CreateSandboxRequest -> SandboxRunArgs -> client.create_sandbox(...)
    let srv = MockServer::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => {
            let body = req.json();
            let mut doc = sample_sandbox_json(
                "stratabox-edge-01-ctr-gpu001",
                "edge-01",
                "container",
                "RUNNING",
            );
            doc["gpu_mode"] = body["gpu_mode"].clone();
            doc["allocated_gpus"] = json!(["MIG-GPU-0/0/0", "MIG-GPU-0/1/0"]);
            doc["knowledge_cutoff"] = body["knowledge_cutoff"].clone();
            doc["blocked_repos"] = body["blocked_repos"].clone();
            MockResponse::json(200, doc)
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let raw_req = CreateSandboxRequest {
        gpu_mode: GpuMode::ExclusiveMig,
        gpu_count: Some(2),
        knowledge_cutoff: Some("2025-03-01".to_string()),
        blocked_repos: vec!["django/django".to_string()],
        ..CreateSandboxRequest::default()
    };
    let sbx = client.create_sandbox(raw_req).await.unwrap();
    let info = sbx.info();
    assert_eq!(info.gpu_mode, GpuMode::ExclusiveMig);
    assert_eq!(info.allocated_gpus, vec!["MIG-GPU-0/0/0", "MIG-GPU-0/1/0"]);
    assert_eq!(info.knowledge_cutoff.as_deref(), Some("2025-03-01"));
    assert_eq!(info.blocked_repos, vec!["django/django"]);
}

#[tokio::test]
async fn raw_binary_streams_direct_edge_ticket_and_zero_wake_frozen_io() {
    let store: Arc<Mutex<BTreeMap<String, Vec<u8>>>> = Arc::new(Mutex::new(BTreeMap::new()));
    let tickets: Arc<Mutex<BTreeMap<String, (String, u64)>>> =
        Arc::new(Mutex::new(BTreeMap::new()));
    let minted = Arc::new(AtomicUsize::new(0));

    let tmp_tar_src = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp_tar_src.path().join("sub")).unwrap();
    std::fs::write(tmp_tar_src.path().join("sub/patch.diff"), b"+fixed line\n").unwrap();
    let sample_tar_gz = pack_dir_to_tar_gz(tmp_tar_src.path()).unwrap();

    // 1. Direct-Edge Mock Server (`edge-01`)
    let store_edge = Arc::clone(&store);
    let tickets_edge = Arc::clone(&tickets);
    let tar_edge = sample_tar_gz.clone();
    let edge_srv = MockServer::start(move |req| {
        let ticket_hdr = req
            .headers
            .get(HEADER_TRANSFER_TICKET)
            .cloned()
            .unwrap_or_default();
        let valid = tickets_edge.lock().unwrap().get(&ticket_hdr).cloned();
        let sbx_id = "stratabox-edge-01-ctr-stream1";
        match valid {
            Some((ref tid_sbx, exp)) if tid_sbx == sbx_id && now_ms() <= exp => {}
            _ => {
                return MockResponse::json(
                    403,
                    json!({
                        "code": "FORBIDDEN",
                        "message": "invalid or expired transfer ticket",
                        "edge_id": "edge-01"
                    }),
                );
            }
        }

        match (req.method.as_str(), req.path.as_str()) {
            ("PUT", "/v1/edge/sandboxes/stratabox-edge-01-ctr-stream1/files/raw") => {
                let len = req.body.len() as u64;
                store_edge
                    .lock()
                    .unwrap()
                    .insert("edge_raw".to_string(), req.body);
                MockResponse::json(
                    200,
                    json!({"path": "/workspace/edge.bin", "bytes_written": len}),
                )
                .with_header(HEADER_AUTO_RESUMED, "false")
            }
            ("GET", "/v1/edge/sandboxes/stratabox-edge-01-ctr-stream1/files/raw") => {
                let data = store_edge
                    .lock()
                    .unwrap()
                    .get("edge_raw")
                    .cloned()
                    .unwrap_or_default();
                MockResponse {
                    status: 200,
                    headers: vec![
                        ("Content-Type".into(), "application/octet-stream".into()),
                        (HEADER_AUTO_RESUMED.into(), "false".into()),
                    ],
                    body: data,
                    delay: None,
                }
            }
            ("GET", "/v1/edge/sandboxes/stratabox-edge-01-ctr-stream1/files/tar_stream") => {
                MockResponse {
                    status: 200,
                    headers: vec![
                        ("Content-Type".into(), "application/gzip".into()),
                        (HEADER_AUTO_RESUMED.into(), "false".into()),
                    ],
                    body: tar_edge.clone(),
                    delay: None,
                }
            }
            _ => MockResponse::text(404, "edge route not found"),
        }
    })
    .await;

    // 2. Control-Plane Mock Server (`ApiServer`)
    let store_ctrl = Arc::clone(&store);
    let tickets_ctrl = Arc::clone(&tickets);
    let minted_ctrl = Arc::clone(&minted);
    let edge_endpoint = edge_srv.endpoint.clone();
    let tar_ctrl = sample_tar_gz.clone();
    let ctrl_srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => MockResponse::json(
            200,
            sample_sandbox_json(
                "stratabox-edge-01-ctr-stream1",
                "edge-01",
                "container",
                "PAUSED",
            ),
        ),
        ("POST", "/v1/sandboxes/stratabox-edge-01-ctr-stream1/transfer_ticket") => {
            let n = minted_ctrl.fetch_add(1, Ordering::SeqCst) + 1;
            let token = format!("hmac-ticket-{n}");
            let exp = now_ms() + 60_000;
            tickets_ctrl.lock().unwrap().insert(
                token.clone(),
                ("stratabox-edge-01-ctr-stream1".to_string(), exp),
            );
            MockResponse::json(
                200,
                json!({
                    "sandbox_id": "stratabox-edge-01-ctr-stream1",
                    "edge_endpoint": edge_endpoint,
                    "ticket": token,
                    "expires_at_ms": exp,
                }),
            )
        }
        ("PUT", "/v1/sandboxes/stratabox-edge-01-ctr-stream1/files/raw") => {
            assert!(req.query.contains("create_parents=true"));
            assert!(req.query.contains("mode=416"));
            let len = req.body.len() as u64;
            store_ctrl
                .lock()
                .unwrap()
                .insert("ctrl_raw".to_string(), req.body);
            MockResponse::json(
                200,
                json!({"path": "/workspace/ctrl.bin", "bytes_written": len}),
            )
            .with_header(HEADER_AUTO_RESUMED, "false")
        }
        ("GET", "/v1/sandboxes/stratabox-edge-01-ctr-stream1/files/raw") => {
            if req.query.contains("missing") {
                return MockResponse::json(
                    404,
                    json!({"code": "NOT_FOUND", "message": "missing file"}),
                );
            }
            let data = store_ctrl
                .lock()
                .unwrap()
                .get("ctrl_raw")
                .cloned()
                .unwrap_or_default();
            MockResponse {
                status: 200,
                headers: vec![
                    ("Content-Type".into(), "application/octet-stream".into()),
                    (HEADER_AUTO_RESUMED.into(), "false".into()),
                ],
                body: data,
                delay: None,
            }
        }
        ("GET", "/v1/sandboxes/stratabox-edge-01-ctr-stream1/files/tar_stream") => MockResponse {
            status: 200,
            headers: vec![
                ("Content-Type".into(), "application/gzip".into()),
                (HEADER_AUTO_RESUMED.into(), "false".into()),
            ],
            body: tar_ctrl.clone(),
            delay: None,
        },
        _ => MockResponse::text(404, "control route not found"),
    })
    .await;

    let client = StrataBoxClient::new(&ctrl_srv.endpoint).unwrap();
    let sbx = client.run_container(ContainerArgs::new()).await.unwrap();
    assert_eq!(sbx.state(), SandboxState::Paused);

    // Control-plane streaming upload + download (zero-wake: stays Paused)
    let payload: Vec<u8> = (0..=255u8).cycle().take(65_536).collect();
    let chunk_stream = VecChunkStream {
        chunks: VecDeque::from([
            Ok(Bytes::copy_from_slice(&payload[..30_000])),
            Ok(Bytes::copy_from_slice(&payload[30_000..])),
        ]),
    };
    let wr = sbx
        .upload_file_stream(
            "/workspace/ctrl.bin",
            chunk_stream,
            Some(0o640),
            true,
            false,
        )
        .await
        .unwrap();
    assert_eq!(wr.bytes_written, payload.len() as u64);
    assert_eq!(sbx.state(), SandboxState::Paused);

    let dl_bytes = sbx
        .download_file_stream("/workspace/ctrl.bin", false)
        .await
        .unwrap()
        .collect_bytes()
        .await
        .unwrap();
    assert_eq!(dl_bytes, payload);
    assert_eq!(sbx.state(), SandboxState::Paused);

    assert!(matches!(
        sbx.download_file_stream("/workspace/missing.bin", false)
            .await,
        Err(StrataBoxError::NotFound { .. })
    ));

    // Control-plane tar_stream
    let ctrl_tar = sbx
        .download_tar_stream("/workspace", false)
        .await
        .unwrap()
        .collect_bytes()
        .await
        .unwrap();
    assert_eq!(ctrl_tar, sample_tar_gz);

    // Direct-Edge HMAC ticket bypass (`direct_edge = true` hits `edge_srv` directly)
    let ctrl_count_before_direct = ctrl_srv.recorded().len();
    let edge_stream = VecChunkStream {
        chunks: VecDeque::from([
            Ok(Bytes::from_static(b"direct-edge-")),
            Ok(Bytes::from_static(b"zero-copy-payload")),
        ]),
    };
    let edge_wr = sbx
        .upload_file_stream("/workspace/edge.bin", edge_stream, None, true, true)
        .await
        .unwrap();
    assert_eq!(edge_wr.bytes_written, 29);
    assert_eq!(minted.load(Ordering::SeqCst), 1);
    // Only 1 control request (`POST .../transfer_ticket`); data went straight to `edge_srv`
    assert_eq!(ctrl_srv.recorded().len(), ctrl_count_before_direct + 1);
    assert_eq!(edge_srv.recorded().len(), 1);
    assert_eq!(sbx.state(), SandboxState::Paused);

    // Subsequent direct_edge download & tar_stream reuse cached ticket (0 new control requests)
    let tmp_dst = tempfile::tempdir().unwrap();
    let dst_file = tmp_dst.path().join("nested/edge.bin");
    let written = sbx
        .download_file_stream("/workspace/edge.bin", true)
        .await
        .unwrap()
        .write_to_path(&dst_file)
        .await
        .unwrap();
    assert_eq!(written, 29);
    assert_eq!(
        std::fs::read(&dst_file).unwrap(),
        b"direct-edge-zero-copy-payload"
    );
    assert_eq!(minted.load(Ordering::SeqCst), 1);
    assert_eq!(ctrl_srv.recorded().len(), ctrl_count_before_direct + 1);
    assert_eq!(edge_srv.recorded().len(), 2);

    let edge_tar = sbx
        .download_tar_stream("/workspace", true)
        .await
        .unwrap()
        .collect_bytes()
        .await
        .unwrap();
    let extract_dir = tempfile::tempdir().unwrap();
    safe_extract_tar_bytes(&edge_tar, extract_dir.path()).unwrap();
    assert_eq!(
        std::fs::read_to_string(extract_dir.path().join("sub/patch.diff")).unwrap(),
        "+fixed line\n"
    );
    assert_eq!(minted.load(Ordering::SeqCst), 1);
    assert_eq!(edge_srv.recorded().len(), 3);

    // Tampered explicit ticket returns 403 ForbiddenError
    let tampered = TransferTicketResponse {
        sandbox_id: sbx.id().to_string(),
        edge_endpoint: edge_srv.endpoint.clone(),
        ticket: "forged-hmac".to_string(),
        expires_at_ms: now_ms() + 60_000,
    };
    let bad_opts = RawFileUploadOptions::new().with_transfer_ticket(tampered.clone());
    let empty_stream = VecChunkStream {
        chunks: VecDeque::from([Ok(Bytes::from_static(b"nope"))]),
    };
    assert!(matches!(
        sbx.upload_file_stream_with_options("/workspace/nope", empty_stream, &bad_opts)
            .await,
        Err(StrataBoxError::Forbidden { .. })
    ));
    assert!(matches!(
        sbx.download_file_stream_with_ticket("/workspace/edge.bin", Some(&tampered), None)
            .await,
        Err(StrataBoxError::Forbidden { .. })
    ));
}
