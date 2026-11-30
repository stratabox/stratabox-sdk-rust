//! Quickstart example demonstrating Container, FnCall, batch groups, and filesystem APIs.
//!
//! Run against a live StrataBox cluster (auto-reads `STRATABOX_ENDPOINT` defaulting to
//! `http://127.0.0.1:18080`, and `STRATABOX_TOKEN` defaulting to `stratabox-root-token`):
//! ```bash
//! STRATABOX_ENDPOINT=http://127.0.0.1:18080 STRATABOX_TOKEN=stratabox-root-token \
//!     cargo run --example quickstart
//! ```

use stratabox_sdk::{
    ContainerRunArgs, ExecRequest, FnCallArgs, GroupExecRequest, GroupFileWriteRequest,
    GroupRunOptions, QoSClass, StrataBoxClient,
};

#[tokio::main]
async fn main() -> stratabox_sdk::Result<()> {
    // Zero-arg initialization: explicit > env (STRATABOX_ENDPOINT / STRATABOX_TOKEN) > defaults
    let client = StrataBoxClient::from_env()?;

    let health = client.healthz().await?;
    println!("cluster health: {}", health.status);

    // 1. Stateless FnCall fast path with environment variables & returned workspace files
    let fn_res = client
        .run_fncall(
            FnCallArgs::python("import os; print('fn result:', os.environ['LABEL'], 6 * 7)")
                .with_warm_python(true)
                .with_env("LABEL", "rust-sdk")
                .with_return_workspace_files(true),
        )
        .await?;
    println!(
        "fncall exit={} warm={} stdout={}",
        fn_res.exit_code,
        fn_res.warm_hit,
        fn_res.stdout.trim()
    );

    // 2. Stateful Container sandbox with init_dirs & idle auto-pause
    let sbx = client
        .run_container(
            ContainerRunArgs::new()
                .with_base_layer("base:default")
                .with_qos_class(QoSClass::BE)
                .with_idle_auto_pause_ms(60_000)
                .with_init_dirs(["/logs/agent", "/artifacts"]),
        )
        .await?;
    println!(
        "started sandbox id={} edge={} backend={}",
        sbx.id(),
        sbx.edge_id(),
        sbx.backend()
    );

    sbx.write_files([
        ("/workspace/hello.txt", "hello from stratabox-sdk\n"),
        ("/workspace/meta.json", r#"{"sdk":"rust"}"#),
        ("/logs/agent/run.log", "agent step 1 complete\n"),
    ])
    .await?;

    let exec = sbx
        .run_shell_with(&ExecRequest::new("cat /workspace/hello.txt").with_cwd("/workspace"))
        .await?;
    println!("shell stdout: {}", exec.stdout.trim());

    let modified = sbx.list_modified_files().await?;
    println!("modified files count: {}", modified.len());

    // Download a sandbox directory safely as `.tar.gz` bytes
    let tar_bytes = sbx.download_tar("/logs").await?;
    println!("downloaded /logs archive: {} bytes", tar_bytes.len());

    sbx.pause().await?;
    let after_auto_resume = sbx.run_shell("echo resumed").await?;
    println!("auto-resumed stdout: {}", after_auto_resume.stdout.trim());

    sbx.stop().await?;

    // 3. Batch container group with concurrent write_file_all & run_shell_all
    let group = client
        .run_container_group(
            (ContainerRunArgs::new().with_base_layer("base:default"), 2),
            GroupRunOptions::new().with_concurrency(2),
        )
        .await?;
    println!("provisioned group of {} sandboxes", group.len());

    group
        .write_file_all(
            GroupFileWriteRequest::shared_path("/workspace/id.txt", ["worker-0", "worker-1"]),
            2,
        )
        .await?;
    let results = group
        .run_shell_all(
            GroupExecRequest::broadcast("cat /workspace/id.txt")
                .with_rollout_ids([Some("r0"), Some("r1")])
                .with_step_seqs([Some(1), Some(1)]),
            2,
        )
        .await?;
    for (idx, res) in results.into_iter().enumerate() {
        println!("worker[{idx}] stdout={}", res?.stdout.trim());
    }

    group.stop_all(2).await?;

    Ok(())
}
