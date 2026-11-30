//! Live cluster end-to-end integration test (`#[ignore]` by default).
//!
//! Run against a live StrataBox cluster (defaults to `http://127.0.0.1:18080` and
//! `stratabox-root-token`, or reads `STRATABOX_ENDPOINT` and `STRATABOX_TOKEN`):
//! ```bash
//! STRATABOX_ENDPOINT=http://127.0.0.1:18080 STRATABOX_TOKEN=stratabox-root-token \
//!     cargo test --test live_cluster -- --ignored --nocapture
//! ```

use std::time::{SystemTime, UNIX_EPOCH};
use stratabox_sdk::{
    local_cluster, pack_dir_to_tar_gz, BackendKind, ContainerRunArgs, CreateProjectRequest,
    FnCallArgs, GroupExecRequest, GroupFileWriteRequest, GroupRunOptions, LayerKind,
    LayerUploadFormat, ListSandboxesFilter, Permission, ProjectQuotas, QoSClass, SandboxState,
    StrataBoxClient,
};

fn unique_suffix() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

#[tokio::test]
#[ignore = "requires a live StrataBox cluster (uses STRATABOX_ENDPOINT / http://127.0.0.1:18080)"]
async fn live_cluster_full_e2e_flow() {
    let client = StrataBoxClient::from_env().expect("build StrataBoxClient from env/defaults");
    let endpoint = client.endpoint().to_string();

    // 1. Health & Fleet check (including FnCall & auto-pause telemetry fields)
    let health = client.healthz().await.expect("GET /healthz");
    assert_eq!(health.status, "ok");
    let fleet = client.get_fleet().await.expect("GET /v1/watcher/fleet");
    assert!(
        !fleet.edges.is_empty(),
        "expected at least one registered edge"
    );

    let run_id = unique_suffix();

    // 2. Layer upload (JSON + streaming file) / exists / get / list / delete lifecycle
    let layer_id = format!("ws/rust-sdk-e2e-{run_id}:v1");
    assert!(!client
        .layer_exists(&layer_id)
        .await
        .expect("HEAD missing layer"));

    let tmp_dir = tempfile::tempdir().expect("create tempdir");
    std::fs::write(
        tmp_dir.path().join("hello.txt"),
        b"hello layer from rust sdk\n",
    )
    .expect("write layer file");

    let uploaded = client
        .upload_layer_dir(&layer_id, tmp_dir.path(), LayerKind::Workspace, true)
        .await
        .expect("POST /v1/layers");
    assert_eq!(uploaded.layer_id, layer_id);
    assert!(uploaded.size_bytes > 0);
    assert!(client
        .layer_exists(&layer_id)
        .await
        .expect("HEAD existing layer"));

    let stream_layer_id = format!("ws/rust-sdk-stream-{run_id}:v1");
    let tar_bytes = pack_dir_to_tar_gz(tmp_dir.path()).expect("pack tar.gz");
    let archive_path = tmp_dir.path().join("layer.tar.gz");
    std::fs::write(&archive_path, &tar_bytes).expect("write layer tar.gz");
    let streamed = client
        .upload_layer_file(
            &stream_layer_id,
            &archive_path,
            LayerKind::Workspace,
            LayerUploadFormat::RootfsTar,
            true,
        )
        .await
        .expect("POST /v1/layers/upload");
    assert_eq!(streamed.layer_id, stream_layer_id);

    let fetched_layer = client
        .get_layer(&layer_id)
        .await
        .expect("GET /v1/layers/{id}");
    assert_eq!(fetched_layer.layer_id, layer_id);

    let listed_layers = client
        .list_layers(Some(LayerKind::Workspace), Some("ws/rust-sdk-e2e-"))
        .await
        .expect("GET /v1/layers");
    assert!(listed_layers.iter().any(|l| l.layer_id == layer_id));

    // 3. Stateless FnCall fast path with env & workspace file return
    let fn_res = client
        .run_fncall(
            FnCallArgs::python(
                "import os; open('out.txt', 'w').write('ok:' + os.environ['SDK_TAG']); print('rust-sdk-fncall-ok')",
            )
            .with_warm_python(true)
            .with_env("SDK_TAG", "rust")
            .with_return_workspace_files(true),
        )
        .await
        .expect("POST /v1/fncall/invoke");
    assert!(fn_res.ok(), "fncall failed: stderr={}", fn_res.stderr);
    assert!(fn_res.stdout.contains("rust-sdk-fncall-ok"));
    let fn_files = fn_res.decode_output_files().expect("decode output_files");
    assert_eq!(
        fn_files.get("out.txt").map(Vec::as_slice),
        Some(&b"ok:rust"[..])
    );

    // 4. Container lifecycle: init_dirs, write_files, download_dir, list_modified_files, pause + auto-resume
    let sbx = client
        .run_container(
            ContainerRunArgs::new()
                .with_base_layer("base:default")
                .with_workspace_layer(&layer_id)
                .with_qos_class(QoSClass::BE)
                .with_init_dirs(["/logs/agent", "/logs/verifier"])
                .with_task_id(format!("rust-sdk-task-{run_id}")),
        )
        .await
        .expect("POST /v1/sandboxes");
    assert_eq!(sbx.backend(), BackendKind::Container);
    assert_eq!(sbx.state(), SandboxState::Running);

    let batch = sbx
        .write_files([
            ("/workspace/a.txt", "alpha\n"),
            ("/workspace/sub/b.txt", "beta\n"),
            ("/logs/agent/step.log", "step-1-ok\n"),
        ])
        .await
        .expect("batch write_files");
    assert_eq!(batch.files_written, 3);

    let download_dest = tempfile::tempdir().expect("create download tempdir");
    let raw_tar = sbx
        .download_dir("/logs", download_dest.path())
        .await
        .expect("POST /files/download_tar");
    assert!(!raw_tar.is_empty());
    assert_eq!(
        std::fs::read_to_string(download_dest.path().join("agent/step.log"))
            .expect("read downloaded log"),
        "step-1-ok\n"
    );

    let modified = sbx.list_modified_files().await.expect("GET /diff_files");
    assert!(
        modified.iter().any(|m| m.path.ends_with("a.txt")),
        "expected a.txt in modified files: {modified:?}"
    );
    assert!(modified.iter().all(|m| m.kind() == m.change));

    let paused = sbx.pause().await.expect("POST /pause");
    assert_eq!(paused.state, SandboxState::Paused);

    // Transparent auto-resume on next shell command
    let resumed_exec = sbx
        .run_shell("cat /workspace/a.txt")
        .await
        .expect("auto-resume run_shell");
    assert!(resumed_exec.ok());
    assert_eq!(resumed_exec.stdout.trim(), "alpha");
    assert!(
        resumed_exec.auto_resumed,
        "expected auto_resumed=true after pause"
    );
    assert_eq!(resumed_exec.retry_count, 0);
    assert_eq!(sbx.state(), SandboxState::Running);

    let refreshed = sbx.refresh().await.expect("GET /v1/sandboxes/{id}");
    assert!(refreshed.pause_count >= 1);
    assert!(refreshed.auto_resume_count >= 1);

    sbx.stop().await.expect("DELETE /v1/sandboxes/{id}");

    // 5. Batch container group (`run_container_group` + batch ops)
    let group = client
        .run_container_group(
            (
                ContainerRunArgs::new()
                    .with_base_layer("base:default")
                    .with_task_id(format!("rust-sdk-group-{run_id}")),
                2,
            ),
            GroupRunOptions::new().with_concurrency(2),
        )
        .await
        .expect("run_container_group");
    assert_eq!(group.len(), 2);

    let wr_all = group
        .write_file_all(
            GroupFileWriteRequest::shared_path("/workspace/worker.txt", ["w0", "w1"]),
            2,
        )
        .await
        .expect("write_file_all");
    assert!(wr_all.iter().all(|r| r.is_ok()));

    let sh_all = group
        .run_shell_all(
            GroupExecRequest::broadcast("cat /workspace/worker.txt")
                .with_rollout_ids([Some("r0"), Some("r1")])
                .with_step_seqs([Some(1), Some(1)]),
            2,
        )
        .await
        .expect("run_shell_all");
    assert_eq!(sh_all[0].as_ref().unwrap().stdout.trim(), "w0");
    assert_eq!(sh_all[1].as_ref().unwrap().stdout.trim(), "w1");

    let diff_all = group.list_modified_files_all(2).await;
    assert!(diff_all.iter().all(|r| r.is_ok()));
    let refresh_all = group.refresh_all(2).await;
    assert!(refresh_all.iter().all(|r| r.is_ok()));

    group.pause_all(2).await.expect("pause_all");
    group.resume_all(2).await.expect("resume_all");
    group.stop_all(2).await.expect("stop_all");

    // 6. Isolated child project + list_sandboxes + stop_project_sandboxes
    let proj_id = format!("rust-sdk-e2e-{run_id}");
    let created = client
        .create_project(
            &CreateProjectRequest::new(
                format!("rust-sdk-e2e-{run_id}"),
                ProjectQuotas::new(8, 8192, 4).with_backend_limit(BackendKind::Container, 4),
            )
            .with_project_id(&proj_id)
            .with_parent_project_id("root")
            .with_permissions([Permission::Create, Permission::Delete, Permission::Pause])
            .with_issue_initial_token(true),
        )
        .await
        .expect("POST /v1/iam/projects");
    let child_token = created
        .initial_token
        .expect("initial_token returned for child project");
    let child_client = StrataBoxClient::builder(&endpoint)
        .token(&child_token)
        .build()
        .expect("build child StrataBoxClient");

    let child_sbx = child_client
        .run_container(
            ContainerRunArgs::new()
                .with_base_layer("base:default")
                .with_project_id(&proj_id)
                .with_memory_limit_mb(512)
                .with_cpu_cores_limit(1),
        )
        .await
        .expect("create sandbox in child project");

    let listed = child_client
        .list_sandboxes(
            &ListSandboxesFilter::new()
                .with_project_id(&proj_id)
                .with_state(SandboxState::Running),
        )
        .await
        .expect("GET /v1/sandboxes");
    assert!(listed.iter().any(|s| s.sandbox_id == child_sbx.id()));

    let stopped = child_client
        .stop_project_sandboxes(&proj_id)
        .await
        .expect("DELETE /v1/sandboxes?project_id=...");
    assert_eq!(stopped.stopped_count(), stopped.stopped_ids.len());
    assert!(stopped.stopped_ids.iter().any(|id| id == child_sbx.id()));

    // Cleanup uploaded test layers
    let del_layer = client
        .delete_layer(&layer_id)
        .await
        .expect("DELETE /v1/layers/{id}");
    assert!(del_layer.deleted);
    assert!(!client
        .layer_exists(&layer_id)
        .await
        .expect("HEAD deleted layer"));

    let del_stream_layer = client
        .delete_layer(&stream_layer_id)
        .await
        .expect("DELETE streamed layer");
    assert!(del_stream_layer.deleted);
}

#[tokio::test]
#[ignore = "requires built stratabox-daemon and stratabox-agent binaries"]
async fn local_cluster_live_e2e_flow() {
    let mut cluster = local_cluster()
        .edges(1)
        .start()
        .await
        .expect("start LocalCluster");
    assert!(cluster.is_running());

    let client = cluster.client().expect("build client from LocalCluster");
    let health = client.healthz().await.expect("GET /healthz");
    assert_eq!(health.status, "ok");

    let sbx = client
        .run_container(ContainerRunArgs::new().with_base_layer("base:default"))
        .await
        .expect("run_container on LocalCluster");
    let out = sbx
        .run_shell("echo local-cluster-ok")
        .await
        .expect("run_shell on LocalCluster");
    assert!(out.ok());
    assert_eq!(out.stdout.trim(), "local-cluster-ok");
    sbx.stop().await.expect("stop sandbox");

    cluster.shutdown().await.expect("shutdown LocalCluster");
    assert!(!cluster.is_running());
}
