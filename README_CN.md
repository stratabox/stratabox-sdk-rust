# StrataBox Rust SDK (`stratabox-sdk`)

**[StrataBox](https://github.com/stratabox/stratabox) 官方独立异步 Rust SDK —— 面向智能体强化学习（Agentic RL）、代码执行与大规模评测的高密度可组合弹性沙箱客户端。**

[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE-MIT)
[![Rust Edition](https://img.shields.io/badge/Rust-2021%20Edition-orange.svg)](Cargo.toml)
[![CI](https://github.com/stratabox/stratabox-sdk-rust/actions/workflows/ci.yml/badge.svg)](.github/workflows/ci.yml)

[English](README.md) | [简体中文](README_CN.md)

---

## 功能概览

- **纯 Rust 依赖**：基于 `reqwest`（`rustls-tls`、`stream`）、`tokio`、`serde`、`thiserror`、`tar` 与 `flate2` 构建，无 OpenSSL/C 依赖及外部路径依赖。
- **环境配置与本地集群（`LocalCluster`）**：
  - `StrataBoxClient::from_env()` / `StrataBoxClientBuilder::from_env()` 按 `显式参数 > 环境变量 (STRATABOX_ENDPOINT / STRATABOX_TOKEN) > 默认值 (http://127.0.0.1:18080 / stratabox-root-token)` 解析连接参数。
  - `LocalCluster`（`stratabox_sdk::local_cluster()`）自动查找 `stratabox-daemon` 与静态 musl `stratabox-agent`，启动本地多 Edge 集群、等待 Ready Manifest、提供 `.client()`，并在 `.shutdown().await` 或 `Drop` 时清理进程组与临时目录。
- **四大执行后端支持**：
  - `Container`（`run_container`）：Linux 命名空间沙箱，支持 `EROFS + OverlayFS` 镜像层、有状态 GPU/`ExclusiveMig` 租借（`with_gpu_mode`、`with_gpu_count`）、L7 时光机防污染网关（`with_knowledge_cutoff`、`with_blocked_repos`）、`init_dirs`、`cpu_millicores`、`scratch_quota_mb`、`dns_servers` 以及基于 `openat2` 的休眠容器零唤醒文件 I/O
  - `MicroVm`（`run_microvm`）：Firecracker KVM 微虚拟机，支持跨节点 256 KiB 稀疏 VM 快照/克隆（`create_snapshot` / `clone_snapshot`，支持 `SnapshotRestoreMode::{Auto, File, Uffd}`）、并行宇宙分叉 `fork(1..128)` 与 `pause()` 客户机内存回收
  - `FullVm`（`run_vm`）：QEMU/KVM 硬件虚拟化（`x86_64` 与 `aarch64`），支持 `qcow2`/分层根文件系统与 GPU DRM 设备
  - `FnCall`（`run_fncall`）：无状态预热池执行，支持节点级共享编译缓存（`CompilerCachePool`）、`env`、二进制 `files_b64`、`return_workspace_files` / `decode_output_files()` 及 GPU/MIG 分配
  - 统一入口 `run_sandbox`，支持传入 `SandboxRunArgs`、`ContainerRunArgs`、`MicroVmRunArgs` 或 `VmRunArgs`
- **HTTP 传输层**：
  - 内置 `429` / `503` 自动退避重试（支持 `Retry-After` 与等幅抖动指数退避）、Keep-Alive 连接池（`256`）及默认 `.no_proxy()`
  - 区分客户端传输超时 `StrataBoxError::TransportTimeout` 与服务端执行超时 `StrataBoxError::Timeout`（`504 TIMEOUT`）
- **批量编排（`SandboxGroup`）**：支持同构与异构沙箱组并发创建与部分失败自动回滚（`cleanup_on_error`），提供 Semaphore 限流、单沙箱错误隔离的 `run_shell_all`、`write_file_all`、`refresh_all`、`update_network_rules_all`、`list_modified_files_all`，以及保序的 `pause_all` / `resume_all` / `stop_all`。
- **数据面与控制面接口**：
  - 有状态 Shell 执行（`run_shell`、`run_shell_with`）、全双工 RFC 6455 **WebSocket PTY**（`connect_pty`、`PtySession`，支持二进制 `stdin`/`stdout`、窗口 `resize`、`send_signal`、`send_eof`）、无状态 **$O(1)$ 通配符子域名预览地址**（`preview_url`、`preview_url_with_domain`）及交互式流式 I/O（`stream_start`、`stream_input`、`stream_poll`、`stream_kill`、`stream_shell`）
  - 零拷贝 $O(1)$ 内存原始二进制文件与 `.tar.gz` 流式传输（`upload_file_stream`、`download_file_stream`、`download_tar_stream`、`ByteStream::write_to_path`），支持 **Direct-Edge HMAC-SHA256 传输票据直连旁路**（`create_transfer_ticket`、`direct_edge = true`），以及 `read_file`、`write_file`、`upload_file_path` / `download_file_path`、批量写入 `write_files`、`upload_dir`、安全解压 `download_tar` / `download_dir` 与 `list_modified_files`
  - 不可变镜像层管理、OCI 导入与流式上传（`list_layers`、`get_layer`、`layer_exists`、`delete_layer`、`upload_layer_dir`、`upload_layer_archive`、`upload_layer_stream`、`upload_layer_file`、`import_oci_layer`）
  - 并行宇宙分叉（`fork`、`fork_with`、`fork_raw` $\rightarrow$ `POST /v1/sandboxes/{id}/fork`）、VM 快照管理（`create_snapshot`、`list_snapshots`、`get_snapshot`、`clone_snapshot`、`delete_snapshot`）、HTTP 代理、防火墙规则更新、多级 IAM 及 Watcher/Placement 集群状态查询（`get_fleet`）。

---

## 安装

在 `Cargo.toml` 中添加依赖：

```toml
[dependencies]
stratabox-sdk = "0.1"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

---

## 快速开始

### 1. 零参初始化客户端并运行有状态容器沙箱

```rust
use stratabox_sdk::{ContainerRunArgs, ExecRequest, QoSClass, StrataBoxClient};

#[tokio::main]
async fn main() -> stratabox_sdk::Result<()> {
    // 自动读取 STRATABOX_ENDPOINT（默认 http://127.0.0.1:18080）与 STRATABOX_TOKEN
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

    // 单次 HTTP 请求批量写入多个文件
    sbx.write_files([
        ("/workspace/hello.py", "print('hello from stratabox')\n"),
        ("/logs/agent/step.log", "step 1 ok\n"),
    ])
    .await?;

    // 执行有状态 Shell 命令（支持幂等重放键）
    let res = sbx
        .run_shell_with(
            &ExecRequest::new("python3 /workspace/hello.py")
                .with_cwd("/workspace")
                .with_idempotency_key("rollout-1-step-1"),
        )
        .await?;
    assert!(res.ok());
    println!("stdout: {}", res.stdout.trim());

    // 安全下载并解压沙箱目录（两阶段防 Zip-Slip / 符号链接逃逸校验）
    sbx.download_dir("/logs", "./downloaded-logs").await?;

    // 暂停回收内存；后续数据面调用会自动透明唤醒
    sbx.pause().await?;
    let awake = sbx.run_shell("echo awake").await?;
    assert_eq!(awake.stdout.trim(), "awake");

    sbx.stop().await?;
    Ok(())
}
```

### 2. 一键拉起本地集群（`LocalCluster`）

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

### 3. 无状态 `FnCall` 极速快路径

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

### 4. 使用 `SandboxGroup` 批量编排与错误隔离

```rust
use stratabox_sdk::{
    ContainerRunArgs, GroupExecRequest, GroupFileWriteRequest, GroupRunOptions, StrataBoxClient,
    UpdateNetworkRulesRequest,
};

async fn run_batch(client: &StrataBoxClient) -> stratabox_sdk::Result<()> {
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

### 5. 流式分层上传、OCI 导入与交互式流式 Shell

```rust
use stratabox_sdk::{
    ImportOciLayerRequest, LayerKind, LayerUploadFormat, Sandbox, StrataBoxClient, StreamChannel,
    StreamShellRequest,
};

async fn layers_and_streams(client: &StrataBoxClient, sbx: &Sandbox) -> stratabox_sdk::Result<()> {
    // O(1) 内存流式上传本地归档文件到 POST /v1/layers/upload
    client
        .upload_layer_file(
            "ws/large-repo:v1",
            "./repo.tar.gz",
            LayerKind::Workspace,
            LayerUploadFormat::RootfsTar,
            true,
        )
        .await?;

    // 直接导入 OCI 镜像为不可变基础层
    let base = client
        .import_oci_layer(&ImportOciLayerRequest::new("base/alpine:3.19", "docker:alpine:3.19"))
        .await?;
    println!("imported base {} (oci_config={:?})", base.layer_id, base.oci_config);

    // 增量流式读取命令输出（支持显式 stream.kill(signal)）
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

### 6. 并行宇宙分叉 `fork(n)`、WebSocket PTY、预览地址、L7 时光机与 Direct-Edge 直连流式传输

```rust
use stratabox_sdk::{
    ContainerRunArgs, ForkSandboxRequest, GpuMode, PtyConnectOptions, PtyEvent,
    SnapshotRestoreMode, StrataBoxClient,
};

async fn advanced_workflows(client: &StrataBoxClient) -> stratabox_sdk::Result<()> {
    // 1. 零污染 SWE / CUDA 有状态容器（知识截止时间、仓库黑名单与 GPU 租借）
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

    // 2. 全双工 RFC 6455 WebSocket PTY（`GET /v1/sandboxes/{id}/pty`）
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

    // 3. Direct-Edge 零拷贝原始二进制流（`x-stratabox-transfer-ticket` 旁路 ApiServer）
    sbx.write_file("/workspace/src.bin", b"checkpoint-bytes").await?;
    let src_stream = sbx.download_file_stream("/workspace/src.bin", true).await?;
    sbx.upload_file_stream(
        "/workspace/ckpt.bin",
        src_stream,
        None,
        true,
        true, // direct_edge = true -> 自动签发/复用 HMAC 传输票据直连 EdgeDaemon
    )
    .await?;
    let downloaded = sbx
        .download_file_stream("/workspace/ckpt.bin", true)
        .await?
        .collect_bytes()
        .await?;
    assert_eq!(downloaded, b"checkpoint-bytes");

    // 4. 并行宇宙分叉（`POST /v1/sandboxes/{id}/fork`，count = 1..128）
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

## 错误处理

所有接口统一返回 `stratabox_sdk::Result<T>`（即 `Result<T, StrataBoxError>`），完整映射 StrataBox 全部线缆错误码，并将客户端网络超时与服务端执行超时明确隔离：

| `StrataBoxError` 变体 | 线缆 `ErrorCode` | 默认 HTTP 状态码 | 是否可换节点重调度 |
| :--- | :--- | :---: | :---: |
| `InvalidArgument` / `InvalidSandboxId` | `INVALID_ARGUMENT` | `400` | 否 |
| `Unauthorized` | `UNAUTHORIZED` | `401` | 否 |
| `Forbidden` | `FORBIDDEN` | `403` | 否 |
| `NotFound` | `NOT_FOUND` | `404` | 否 |
| `AlreadyExists` | `ALREADY_EXISTS` | `409` | 否 |
| `QuotaExceeded` | `QUOTA_EXCEEDED` | `429` | 否 |
| `Internal` / `Transport` | `INTERNAL` | `500` / `503` | 否 |
| `SandboxFailed` | `SANDBOX_FAILED` | `502` | 否 |
| `ResourceExhausted` | `RESOURCE_EXHAUSTED` | `503` | **是** |
| `Timeout` | `TIMEOUT` | `504` | 否 |
| `TransportTimeout` | `TIMEOUT` | `504` | 否 |

---

## 测试与验证

运行格式检查、Clippy 静态分析、单元测试及本地 Mock HTTP 集成测试：

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

针对真实 StrataBox 集群运行端到端集成测试（默认标记为 `#[ignore]`）：

```bash
STRATABOX_ENDPOINT=http://127.0.0.1:18080 STRATABOX_TOKEN=stratabox-root-token \
    cargo test --test live_cluster -- --ignored --nocapture
```

---

## 开源许可

本项目采用双许可协议，您可以任选其一使用：

- **MIT License**（[LICENSE-MIT](LICENSE-MIT)）
- **Apache License, Version 2.0**（[LICENSE-APACHE](LICENSE-APACHE)）
