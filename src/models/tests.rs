use super::*;
use crate::constants::DEFAULT_EXEC_TIMEOUT_MS;
use crate::error::StrataBoxError;
use std::time::Duration;

#[test]
fn run_args_wire_serialization() {
    let ctr = ContainerRunArgs::new()
        .with_container_image("registry/sphinx:v1")
        .with_workspace_layer("ws/django:v1")
        .with_toolkit_layer("tk/harness:v2")
        .with_qos_class(QoSClass::LS)
        .with_idle_auto_pause_ms(15_000)
        .with_network_rule("pypi", true)
        .with_network_rule("npm", false);

    let wire = SandboxRunArgs::from(ctr)
        .to_wire(Some(Duration::from_secs(45)))
        .unwrap();
    assert_eq!(wire.backend, BackendKind::Container);
    assert_eq!(wire.base_layer.as_deref(), Some("registry/sphinx:v1"));
    assert_eq!(wire.container_image.as_deref(), Some("registry/sphinx:v1"));
    assert_eq!(wire.qos_class, QoSClass::LS);
    assert_eq!(wire.idle_auto_pause_ms, Some(15_000));
    assert_eq!(wire.create_timeout_ms, Some(45_000));
    assert_eq!(wire.network_rules.get("pypi"), Some(&true));
    assert_eq!(wire.network_rules.get("npm"), Some(&false));

    let uvm: SandboxRunArgs = MicroVmRunArgs::new()
        .with_enable_docker_disk(true)
        .with_idle_auto_pause_ms(5_000)
        .into();
    let uvm_wire = uvm.to_wire(None).unwrap();
    assert_eq!(uvm_wire.backend, BackendKind::MicroVm);
    assert_eq!(uvm_wire.base_layer.as_deref(), Some("base:microvm"));
    assert!(uvm_wire.enable_docker_disk);
    assert_eq!(uvm_wire.idle_auto_pause_ms, Some(5_000));

    let vm: SandboxRunArgs = VmRunArgs::new().with_vm_image("ubuntu-24.qcow2").into();
    let vm_wire = vm.to_wire(None).unwrap();
    assert_eq!(vm_wire.backend, BackendKind::FullVm);
    assert_eq!(vm_wire.base_layer.as_deref(), Some("ubuntu-24.qcow2"));
}

#[test]
fn wire_sandbox_info_prefers_server_edge_and_backend() {
    let json_str = r#"{
        "sandbox_id": "stratabox-id-edge-ctr-abc123",
        "edge_id": "server-edge-99",
        "backend": "microvm",
        "state": "RUNNING",
        "project_id": "root"
    }"#;
    let wire: WireSandboxInfo = serde_json::from_str(json_str).unwrap();
    let (edge_id, backend, info) = wire.into_resolved().unwrap();
    assert_eq!(edge_id, "server-edge-99");
    assert_eq!(backend, BackendKind::MicroVm);
    assert_eq!(info.edge_id, "server-edge-99");
    assert_eq!(info.backend, BackendKind::MicroVm);

    let fallback_json = r#"{
        "sandbox_id": "stratabox-edge-02-uvm-deadbeef",
        "state": "PAUSED",
        "project_id": "root"
    }"#;
    let wire2: WireSandboxInfo = serde_json::from_str(fallback_json).unwrap();
    let (edge_id2, backend2, info2) = wire2.into_resolved().unwrap();
    assert_eq!(edge_id2, "edge-02");
    assert_eq!(backend2, BackendKind::MicroVm);
    assert_eq!(info2.edge_id, "edge-02");
    assert_eq!(info2.backend, BackendKind::MicroVm);
}

#[test]
fn fncall_args_wire_conversion() {
    let args = FnCallArgs::python("print(1 + 1)")
        .with_file("helper.py", "X = 2")
        .with_binary_file("data.bin", &[0xde, 0xad])
        .with_warm_python(true)
        .with_gpu_mode(GpuMode::Shared);

    let wire = args.to_wire(Duration::from_secs(30));
    assert_eq!(wire.language, "python");
    assert_eq!(wire.timeout_ms, 30_000);
    assert!(wire.use_warm_python);
    assert_eq!(wire.gpu_mode, GpuMode::Shared);
    assert_eq!(
        wire.files.get("helper.py").map(String::as_str),
        Some("X = 2")
    );
    assert_eq!(
        wire.files_b64.get("data.bin").map(String::as_str),
        Some("3q0=")
    );
}

#[test]
fn model_helpers_and_telemetry_defaults() {
    let entry = ModifiedFileEntry {
        path: "/workspace/a.txt".to_string(),
        change: FileChangeKind::Modified,
        size_bytes: 64,
    };
    assert_eq!(entry.kind(), FileChangeKind::Modified);
    assert_eq!(entry.kind(), entry.change);

    let batch: BatchStopResult = serde_json::from_str(
        r#"{"stopped_ids":["stratabox-e1-ctr-a","stratabox-e1-ctr-b"],"failed":{}}"#,
    )
    .unwrap();
    assert_eq!(batch.stopped_count(), 2);

    let quotas = ProjectQuotas::unlimited()
        .with_max_cpu_cores(16)
        .with_max_memory_mb(32768)
        .with_max_sandboxes_total(12)
        .with_backend_limit(BackendKind::Container, 8);
    assert_eq!(quotas.max_cpu_cores, 16);
    assert_eq!(quotas.max_memory_mb, 32768);
    assert_eq!(quotas.max_sandboxes_total, 12);
    assert_eq!(
        quotas
            .max_sandboxes_per_backend
            .get(&BackendKind::Container),
        Some(&8)
    );

    let exec: ExecResult = serde_json::from_str(r#"{"exit_code":0}"#).unwrap();
    assert!(!exec.auto_resumed);
    assert_eq!(exec.auto_resume_ms, 0);
    assert_eq!(exec.retry_count, 0);

    let fn_res: FnCallResult = serde_json::from_str(r#"{"exit_code":0}"#).unwrap();
    assert_eq!(fn_res.retry_count, 0);
    assert_eq!(fn_res.placement_retries, 0);

    let fleet: FleetSnapshot = serde_json::from_str(
        r#"{
            "version": 1,
            "edges": [{
                "edge_id": "edge-01",
                "endpoint": "http://127.0.0.1:9001"
            }]
        }"#,
    )
    .unwrap();
    assert_eq!(fleet.total_paused_sandboxes, 0);
    assert_eq!(fleet.total_auto_pause_count, 0);
    assert_eq!(fleet.total_auto_resume_count, 0);
    assert_eq!(fleet.total_reclaimed_bytes, 0);
    assert_eq!(fleet.total_paused_gib_hours_saved, 0.0);
    assert_eq!(fleet.edges[0].paused_sandboxes, 0);
    assert_eq!(fleet.edges[0].auto_pause_count, 0);
    assert_eq!(fleet.edges[0].auto_resume_count, 0);
    assert_eq!(fleet.edges[0].reclaimed_bytes_total, 0);
    assert_eq!(fleet.edges[0].paused_gib_hours_saved, 0.0);
    assert_eq!(fleet.edges[0].fncall_warm_pool, 0);
    assert_eq!(fleet.edges[0].fncall_warm_hits, 0);
    assert_eq!(fleet.edges[0].fncall_invocations, 0);
    assert!(fleet.edges[0].host_resources.is_none());
    assert_eq!(fleet.total_fncall_warm_hits, 0);
    assert_eq!(fleet.total_fncall_invocations, 0);
}

#[test]
fn extended_create_sandbox_oci_fncall_and_snapshot_models() {
    let req = SandboxRunArgs::from(
        ContainerRunArgs::new()
            .with_base_layer("base:py312")
            .with_cpu_millicores(1500)
            .with_scratch_quota_mb(2048)
            .with_dns_servers(["1.1.1.1", " 8.8.8.8 ", ""])
            .with_apply_oci_config(false)
            .with_from_snapshot_id("snap-base-1")
            .with_snapshot_restore_mode(SnapshotRestoreMode::Uffd)
            .with_init_dirs(["/logs/agent", "  ", "/artifacts"]),
    )
    .to_wire(None)
    .unwrap();

    assert_eq!(req.cpu_millicores, Some(1500));
    assert_eq!(req.cpu_cores_limit, 2);
    assert_eq!(req.effective_cpu_millicores(), 1500);
    assert_eq!(req.effective_cpu_cores_ceil(), 2);
    assert_eq!(req.scratch_quota_mb, Some(2048));
    assert_eq!(req.dns_servers, vec!["1.1.1.1", "8.8.8.8"]);
    assert!(!req.apply_oci_config);
    assert_eq!(req.from_snapshot_id.as_deref(), Some("snap-base-1"));
    assert_eq!(req.snapshot_restore_mode, Some(SnapshotRestoreMode::Uffd));
    assert_eq!(req.init_dirs, vec!["/logs/agent", "/artifacts"]);

    let bad = SandboxRunArgs::new(BackendKind::Container)
        .with_cpu_millicores(0)
        .to_wire(None);
    assert!(matches!(bad, Err(StrataBoxError::InvalidArgument { .. })));

    let legacy: CreateSandboxRequest = serde_json::from_str("{}").unwrap();
    assert!(legacy.apply_oci_config);
    assert!(legacy.init_dirs.is_empty());
    assert!(legacy.dns_servers.is_empty());
    assert_eq!(legacy.cpu_millicores, None);
    assert_eq!(legacy.scratch_quota_mb, None);

    let oci_list: OciRuntimeConfig = serde_json::from_str(
        r#"{"env":["PATH=/usr/bin","FOO=bar=baz"],"working_dir":"/app","user":"1000"}"#,
    )
    .unwrap();
    assert_eq!(
        oci_list.env.get("PATH").map(String::as_str),
        Some("/usr/bin")
    );
    assert_eq!(oci_list.env.get("FOO").map(String::as_str), Some("bar=baz"));
    assert_eq!(oci_list.working_dir.as_deref(), Some("/app"));
    assert_eq!(oci_list.user.as_deref(), Some("1000"));

    let fn_wire = FnCallArgs::python("print('ok')")
        .with_env("MODE", "eval")
        .with_return_workspace_files(true)
        .to_wire(Duration::from_secs(10));
    assert_eq!(fn_wire.env.get("MODE").map(String::as_str), Some("eval"));
    assert!(fn_wire.return_workspace_files);

    let fn_wire_zero = FnCallArgs::python("print('zero')")
        .with_timeout_ms(0)
        .to_wire(Duration::from_secs(0));
    assert_eq!(fn_wire_zero.timeout_ms, DEFAULT_EXEC_TIMEOUT_MS);

    let fn_wire_default_zero = FnCallArgs::python("print('zero')").to_wire(Duration::from_secs(0));
    assert_eq!(fn_wire_default_zero.timeout_ms, DEFAULT_EXEC_TIMEOUT_MS);

    let fn_resp: FnCallResult =
        serde_json::from_str(r#"{"exit_code":0,"output_files_b64":{"result.bin":"AQID"}}"#)
            .unwrap();
    let decoded = fn_resp.decode_output_files().unwrap();
    assert_eq!(
        decoded.get("result.bin").map(Vec::as_slice),
        Some(&[1u8, 2, 3][..])
    );

    let dl = DownloadTarResponse::from_tar_bytes(b"tarbytes", 2, 8);
    assert_eq!(dl.decode_tar().unwrap(), b"tarbytes");
    let kill = StreamKillRequest::new("st-1").with_signal(15);
    assert_eq!(kill.signal, 15);
    let snap = CreateSnapshotRequest::new()
        .with_snapshot_id("snap-1")
        .with_snapshot_kind(SnapshotKind::Diff)
        .with_keep_running(false)
        .with_label("step", "5");
    assert_eq!(snap.snapshot_kind, SnapshotKind::Diff);
    assert!(!snap.keep_running);

    let unlimited = ProjectQuotas::unlimited();
    assert!(unlimited.max_cpu_cores > 1_000_000);
    assert_eq!(ProjectQuotas::zero().max_cpu_cores, 0);
}
