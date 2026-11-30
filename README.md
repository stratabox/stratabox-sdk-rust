# StrataBox Rust SDK (`stratabox-sdk`)

**Official standalone async Rust SDK for [StrataBox](https://github.com/stratabox/stratabox) — high-density, composable elastic sandbox infrastructure for agentic RL, code execution, and large-scale evaluation.**

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust Edition](https://img.shields.io/badge/Rust-2021%20Edition-orange.svg)](Cargo.toml)
[![CI](https://github.com/stratabox/stratabox-sdk-rust/actions/workflows/ci.yml/badge.svg)](.github/workflows/ci.yml)

[English](README.md) | [简体中文](README_CN.md)

---

## Overview

- **Pure-Rust Dependencies**: Built on `reqwest` (`rustls-tls`, `stream`), `tokio`, `serde`, `thiserror`, `tar`, and `flate2`, without C/OpenSSL or workspace path dependencies.
- **Configuration & Local Cluster**:
  - `StrataBoxClient::from_env()` / `StrataBoxClientBuilder::from_env()` read `STRATABOX_ENDPOINT` (default `http://127.0.0.1:18080`) and `STRATABOX_TOKEN` (default `stratabox-root-token`) with `explicit > env > default` precedence.
  - `LocalCluster` (`stratabox_sdk::local_cluster()`) locates `stratabox-daemon` and `stratabox-agent`, starts a local multi-edge cluster, waits for its ready manifest, exposes `.client()`, and cleans up the process group and temporary directory on `.shutdown().await` or `Drop`.
- **Execution Backends**:
  - `Container` (`run_container`) — Linux namespace sandboxes with EROFS + OverlayFS layers, stateful GPU/`ExclusiveMig` leasing (`with_gpu_mode`, `with_gpu_count`), L7 Time-Machine (`with_knowledge_cutoff`, `with_blocked_repos`), `init_dirs`, `cpu_millicores`, `scratch_quota_mb`, `dns_servers`, and zero-wake `openat2` frozen container file I/O
  - `MicroVm` (`run_microvm`) — Firecracker KVM microVMs with cross-node 256 KiB sparse VM snapshots (`create_snapshot` / `clone_snapshot` with `SnapshotRestoreMode::{Auto, File, Uffd}`), `fork(1..128)`, and full guest memory reclamation on `pause()`
  - `FullVm` (`run_vm`) — QEMU/KVM full hardware virtualization (`x86_64` & `aarch64`) with `qcow2`/layer rootfs and GPU DRM support
  - `FnCall` (`run_fncall`) — stateless warm-pool execution with node-shared `CompilerCachePool`, `env`, binary `files_b64`, `return_workspace_files` / `decode_output_files()`, and optional GPU/MIG allocation
  - Unified `run_sandbox` accepting `SandboxRunArgs`, `ContainerRunArgs`, `MicroVmRunArgs`, or `VmRunArgs`
- **HTTP Transport**:
  - Automatic retries on `429` & `503` (configurable) honoring `Retry-After` headers with equal-jitter exponential backoff (`50ms` base, `2s` cap, `4` retries by default)
  - Keep-alive connection pool (`pool_max_idle_per_host = 256`) and `.no_proxy()` enabled by default
  - Separate client-side `StrataBoxError::TransportTimeout` and server-side `StrataBoxError::Timeout` (`504 TIMEOUT`)
- **Batch Fleet Orchestration (`SandboxGroup`)**: Provision homogeneous or heterogeneous groups with semaphore-bounded concurrency, optional partial-failure rollback (`cleanup_on_error`), per-sandbox error-isolated `run_shell_all`, `write_file_all`, `refresh_all`, `update_network_rules_all`, `list_modified_files_all`, and ordered `pause_all` / `resume_all` / `stop_all`.
- **Data-Plane & Control-Plane APIs**:
  - Stateful shell execution (`run_shell`, `run_shell_with`), full-duplex RFC 6455 **WebSocket PTY** (`connect_pty`, `PtySession` with binary `stdin`/`stdout`, `resize`, `send_signal`, `send_eof`), stateless **$O(1)$ Preview URLs** (`preview_url`, `preview_url_with_domain`), and interactive pipe streaming (`stream_start`, `stream_input`, `stream_poll`, `stream_kill`, `stream_shell`)
  - Zero-copy $O(1)$-RAM binary file & tar streaming (`upload_file_stream`, `download_file_stream`, `download_tar_stream`, `ByteStream::write_to_path`) with automatic **Direct-Edge HMAC-SHA256 Transfer Tickets** (`create_transfer_ticket`, `direct_edge = true`), alongside `read_file`, `write_file`, `upload_file_path`, `download_file_path`, `write_files`, `upload_dir`, `download_dir`, `list_files`, `stat_file`, `delete_file`, and `list_modified_files`
  - Immutable layer catalog, OCI import, and streaming uploads (`list_layers`, `get_layer`, `layer_exists`, `delete_layer`, `upload_layer_dir`, `upload_layer_archive`, `upload_layer_stream`, `upload_layer_file`, `import_oci_layer`)
  - Parallel universe fork (`fork`, `fork_with`, `fork_raw` -> `POST /v1/sandboxes/{id}/fork`), VM snapshots (`create_snapshot`, `list_snapshots`, `get_snapshot`, `clone_snapshot`, `delete_snapshot`), in-sandbox HTTP proxy (`http_request`), `pause` / `resume`, `pack_diff`, firewall updates (`update_network_rules`), nested IAM, and Watcher/Placement telemetry (`get_fleet`).

---

## Installation

Add `stratabox-sdk` to your `Cargo.toml`:

```toml
[dependencies]
stratabox-sdk = "0.1"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

---

## Quick Start

### 1. Zero-Arg Env Client & Stateful Container

```rust
use stratabox_sdk::{ContainerRunArgs, ExecRequest, QoSClass, StrataBoxClient};

#[tokio::main]
async fn main() -> stratabox_sdk::Result<()> {
    // Auto-reads STRATABOX_ENDPOINT (default http://127.0.0.1:18080) & STRATABOX_TOKEN
    let client = StrataBoxClient::from_env()?;

    let sbx = client
        .run_container(
            ContainerRunArgs::new()
                .with_base_layer("base:default")
                .with_workspace_layer("ws/my-repo:v1")
                .with_qos_class(QoSClass::BE)
                .with_memory_limit_mb(2048)
                .with_cpu_millicores(1500)
                .with_scratch_quota_mb(4096)
                .with_idle_auto_pause_ms(30_000)
                .with_init_dirs(["/logs/agent", "/artifacts"])
                .with_network_rule("pypi", true),
        )
        .await?;

    println!("id={} edge={} backend={}", sbx.id(), sbx.edge_id(), sbx.backend());

    // Batch-write files in a single HTTP request
    sbx.write_files([
        ("/workspace/hello.py", "print('hello from stratabox')\n"),
        ("/logs/agent/step.log", "step 1 ok\n"),
    ])
    .await?;

    // Execute stateful shell commands
    let res = sbx
        .run_shell_with(
            &ExecRequest::new("python3 /workspace/hello.py")
                .with_cwd("/workspace")
                .with_idempotency_key("rollout-1-step-1"),
        )
        .await?;
    assert!(res.ok());
    println!("stdout: {}", res.stdout.trim());

    // Download & safely extract a directory (2-pass Zip-Slip / symlink-escape protected)
    sbx.download_dir("/logs", "./downloaded-logs").await?;

    // Pause to reclaim RAM; subsequent commands auto-resume transparently
    sbx.pause().await?;
    let awake = sbx.run_shell("echo awake").await?;
    assert_eq!(awake.stdout.trim(), "awake");

    sbx.stop().await?;
    Ok(())
}
```

### 2. Managed Local Cluster (`LocalCluster`)

```rust
use stratabox_sdk::{local_cluster, ContainerRunArgs};

async fn run_locally() -> stratabox_sdk::Result<()> {
    let mut cluster = local_cluster().edges(2).start().await?;
    let client = cluster.client()?;

    let sbx = client.run_container(ContainerRunArgs::new()).await?;
    let out = sbx.run_shell("echo hello from local cluster").await?;
    println!("{}", out.stdout.trim());
    sbx.stop().await?;

    cluster.shutdown().await?;
    Ok(())
}
```

### 3. Stateless `FnCall` Fast Path

```rust
use stratabox_sdk::{FnCallArgs, GpuMode, StrataBoxClient};

async fn run_fast(client: &StrataBoxClient) -> stratabox_sdk::Result<()> {
    let out = client
        .run_fncall(
            FnCallArgs::python("import math; open('ans.txt', 'w').write(str(math.factorial(10)))")
                .with_warm_python(true)
                .with_env("MODE", "eval")
                .with_return_workspace_files(true)
                .with_gpu_mode(GpuMode::None),
        )
        .await?;

    let files = out.decode_output_files()?;
    println!("exit={} warm={} ans={:?}", out.exit_code, out.warm_hit, files.get("ans.txt"));
    Ok(())
}
```

### 4. Batch Rollouts with `SandboxGroup` & Per-Sandbox Error Isolation

```rust
use stratabox_sdk::{
    ContainerRunArgs, GroupExecRequest, GroupFileWriteRequest, GroupRunOptions, StrataBoxClient,
    UpdateNetworkRulesRequest,
};

async fn run_batch(client: &StrataBoxClient) -> stratabox_sdk::Result<()> {
    // Launch 8 containers concurrently (bounded to 4 in-flight creations).
    // If any container fails, already-created survivors are automatically stopped.
    let group = client
        .run_container_group(
            (ContainerRunArgs::new().with_base_layer("base:default"), 8),
            GroupRunOptions::new()
                .with_concurrency(4)
                .with_cleanup_on_error(true),
        )
        .await?;

    group
        .write_file_all(GroupFileWriteRequest::broadcast("/workspace/task.txt", "eval"), 8)
        .await?;

    let exec_results = group
        .run_shell_all(
            GroupExecRequest::broadcast("pytest -q")
                .with_cwd("/workspace")
                .with_max_output_bytes(1024 * 1024),
            8,
        )
        .await?;
    println!("completed {} rollouts", exec_results.len());

    group
        .update_network_rules_all(
            UpdateNetworkRulesRequest::default().with_rule("pypi", false),
            8,
        )
        .await?;

    let _diffs = group.list_modified_files_all(8).await;
    group.pause_all(8).await?;
    group.resume_all(8).await?;
    group.stop_all(8).await?;
    Ok(())
}
```

### 5. Streaming Layer Upload, OCI Import & Interactive Streaming Shell

```rust
use stratabox_sdk::{
    ImportOciLayerRequest, LayerKind, LayerUploadFormat, Sandbox, StrataBoxClient, StreamChannel,
    StreamShellRequest,
};

async fn layers_and_streams(client: &StrataBoxClient, sbx: &Sandbox) -> stratabox_sdk::Result<()> {
    // O(1) RAM streaming file upload to POST /v1/layers/upload
    client
        .upload_layer_file(
            "ws/large-repo:v1",
            "./repo.tar.gz",
            LayerKind::Workspace,
            LayerUploadFormat::RootfsTar,
            true,
        )
        .await?;

    // Import an OCI image directly as an immutable base layer
    let base = client
        .import_oci_layer(&ImportOciLayerRequest::new("base/alpine:3.19", "docker:alpine:3.19"))
        .await?;
    println!("imported base {} (oci_config={:?})", base.layer_id, base.oci_config);

    // Interactive incremental streaming shell with explicit kill support
    let mut stream = sbx
        .stream_shell(StreamShellRequest::new("cat").with_stdin("line 1\nline 2\n"))
        .await?;
    while let Some(frame) = stream.next_frame().await? {
        if frame.channel == StreamChannel::Stdout {
            print!("{}", frame.text()?);
        }
    }
    Ok(())
}
```

### 6. Parallel Universe `fork(n)`, WebSocket PTY, Preview URLs, L7 Time-Machine & Direct-Edge Streaming

```rust
use stratabox_sdk::{
    ContainerRunArgs, ForkSandboxRequest, GpuMode, PtyConnectOptions, PtyEvent,
    SnapshotRestoreMode, StrataBoxClient,
};

async fn advanced_workflows(client: &StrataBoxClient) -> stratabox_sdk::Result<()> {
    // 1. Contamination-free SWE / CUDA container with temporal cutoff, blocked repos & GPU leasing
    let sbx = client
        .run_container(
            ContainerRunArgs::new()
                .with_base_layer("base:default")
                .with_gpu_mode(GpuMode::Shared)
                .with_gpu_count(1)
                .with_knowledge_cutoff("2025-03-01")
                .with_blocked_repos(["django/django"]),
        )
        .await?;
    println!("preview={}", sbx.preview_url_with_domain(8000, "sandbox.example.com"));

    // 2. Full-duplex RFC 6455 WebSocket PTY (`GET /v1/sandboxes/{id}/pty`)
    let mut pty = sbx
        .connect_pty(PtyConnectOptions::command("/bin/sh").with_size(120, 40))
        .await?;
    pty.resize(160, 50).await?;
    pty.send("echo hello-pty && exit\n").await?;
    while let Some(ev) = pty.next_event().await? {
        if let PtyEvent::Output(bytes) = ev {
            print!("{}", String::from_utf8_lossy(&bytes));
        }
    }

    // 3. Direct-Edge O(1)-RAM raw binary streaming (`x-stratabox-transfer-ticket`)
    sbx.write_file("/workspace/src.bin", b"checkpoint-bytes").await?;
    let src_stream = sbx.download_file_stream("/workspace/src.bin", true).await?;
    sbx.upload_file_stream(
        "/workspace/ckpt.bin",
        src_stream,
        None,
        true,
        true, // direct_edge = true -> bypasses ApiServer via HMAC transfer ticket
    )
    .await?;
    let downloaded = sbx
        .download_file_stream("/workspace/ckpt.bin", true)
        .await?
        .collect_bytes()
        .await?;
    assert_eq!(downloaded, b"checkpoint-bytes");

    // 4. Parallel Universe Fork (`POST /v1/sandboxes/{id}/fork`, count = 1..128)
    let branches = sbx
        .fork_with(ForkSandboxRequest::new(4).with_restore_mode(SnapshotRestoreMode::Auto))
        .await?;
    for b in branches {
        b.stop().await?;
    }
    sbx.stop().await?;
    Ok(())
}
```

---

## Error Handling

All API calls return `stratabox_sdk::Result<T>` (`Result<T, StrataBoxError>`). Every StrataBox wire `ErrorCode` decodes to a strongly typed variant, with client-side transport timeouts separated from server-side execution timeouts:

| `StrataBoxError` Variant | Wire `ErrorCode` | Default HTTP Status | Placement Retryable |
| :--- | :--- | :---: | :---: |
| `InvalidArgument` / `InvalidSandboxId` | `INVALID_ARGUMENT` | `400` | No |
| `Unauthorized` | `UNAUTHORIZED` | `401` | No |
| `Forbidden` | `FORBIDDEN` | `403` | No |
| `NotFound` | `NOT_FOUND` | `404` | No |
| `AlreadyExists` | `ALREADY_EXISTS` | `409` | No |
| `QuotaExceeded` | `QUOTA_EXCEEDED` | `429` | No |
| `Internal` / `Transport` | `INTERNAL` | `500` / `503` | No |
| `SandboxFailed` | `SANDBOX_FAILED` | `502` | No |
| `ResourceExhausted` | `RESOURCE_EXHAUSTED` | `503` | **Yes** |
| `Timeout` | `TIMEOUT` | `504` | No |
| `TransportTimeout` | `TIMEOUT` | `504` | No |

```rust
use stratabox_sdk::StrataBoxError;

match err {
    StrataBoxError::TransportTimeout { message, .. } => eprintln!("HTTP transport timed out: {message}"),
    StrataBoxError::Timeout { message, .. } => eprintln!("server command timed out: {message}"),
    StrataBoxError::ResourceExhausted { edge_id, .. } => {
        eprintln!("edge {edge_id:?} full; retryable={}", err.is_placement_retryable());
    }
    other => eprintln!("status={} code={} msg={other}", other.status_code(), other.code()),
}
```

---

## Testing

Run formatting, Clippy, unit tests, and mock-HTTP integration tests:

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Run the live cluster end-to-end integration test (`#[ignore]` by default):

```bash
STRATABOX_ENDPOINT=http://127.0.0.1:18080 STRATABOX_TOKEN=stratabox-root-token \
    cargo test --test live_cluster -- --ignored --nocapture
```

---

## License

Dual-licensed under either:

- **MIT License** ([LICENSE-MIT](LICENSE-MIT))
- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE))

at your option.
