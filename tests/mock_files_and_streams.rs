mod common;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use common::{sample_sandbox_json, MockResponse, MockServer};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use stratabox_sdk::{
    pack_dir_to_tar_gz, ContainerRunArgs, FileChangeKind, FileReadRequest, MicroVmRunArgs,
    SandboxState, SnapshotRestoreMode, StrataBoxClient, StrataBoxError, StreamChannel,
    StreamPollRequest, StreamShellRequest, StreamStartRequest,
};

#[tokio::test]
async fn sandbox_filesystem_batch_write_and_streams() {
    let poll_calls = Arc::new(AtomicUsize::new(0));
    let poll_calls_srv = Arc::clone(&poll_calls);

    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => MockResponse::json(
            200,
            sample_sandbox_json(
                "stratabox-edge-01-ctr-fs1",
                "edge-01",
                "container",
                "RUNNING",
            ),
        ),
        ("POST", p) if p.ends_with("/files/read") => {
            let body = req.json();
            let path = body["path"].as_str().unwrap_or("");
            MockResponse::json(
                200,
                json!({
                    "path": path,
                    "content_b64": B64.encode(b"hello file"),
                    "size_bytes": 10,
                    "truncated": false
                }),
            )
        }
        ("POST", p) if p.ends_with("/files/write") => {
            let body = req.json();
            let raw = B64.decode(body["content_b64"].as_str().unwrap()).unwrap();
            MockResponse::json(
                200,
                json!({
                    "path": body["path"],
                    "bytes_written": raw.len()
                }),
            )
        }
        ("POST", p) if p.ends_with("/files/batch_write") => {
            let body = req.json();
            if let Some(tar_b64) = body.get("tar_b64").and_then(|v| v.as_str()) {
                let raw = B64.decode(tar_b64).unwrap();
                let mut count = 0usize;
                if raw.starts_with(&[0x1f, 0x8b]) {
                    let gz = GzDecoder::new(&raw[..]);
                    let mut ar = tar::Archive::new(gz);
                    for entry in ar.entries().unwrap() {
                        let _ = entry.unwrap();
                        count += 1;
                    }
                } else {
                    count = 1;
                }
                MockResponse::json(
                    200,
                    json!({"files_written": count, "bytes_written": raw.len()}),
                )
            } else {
                let files = body["files"].as_array().unwrap();
                MockResponse::json(200, json!({"files_written": files.len(), "bytes_written": 42}))
            }
        }
        ("POST", p) if p.ends_with("/files/list") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "path": body["path"],
                    "entries": [{
                        "name": "main.rs",
                        "path": "/workspace/main.rs",
                        "is_dir": false,
                        "is_symlink": false,
                        "size_bytes": 128,
                        "mode": 420,
                        "modified_at_ms": 1700000000000u64
                    }]
                }),
            )
        }
        ("POST", p) if p.ends_with("/files/stat") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "path": body["path"],
                    "exists": true,
                    "is_dir": false,
                    "is_file": true,
                    "is_symlink": false,
                    "size_bytes": 128,
                    "mode": 420,
                    "uid": 0,
                    "gid": 0,
                    "modified_at_ms": 1700000000000u64
                }),
            )
        }
        ("POST", p) if p.ends_with("/files/delete") => {
            let body = req.json();
            MockResponse::json(200, json!({"path": body["path"], "deleted": true}))
        }
        ("GET", p) if p.ends_with("/diff_files") => MockResponse::json(
            200,
            json!({
                "files": [
                    {"path": "/workspace/a.txt", "change": "added", "size_bytes": 5},
                    {"path": "/workspace/old.txt", "change": "deleted", "size_bytes": 0}
                ]
            }),
        ),
        ("POST", p) if p.ends_with("/stream/start") => {
            MockResponse::json(200, json!({"stream_id": "st-1", "session_id": "default"}))
        }
        ("POST", p) if p.ends_with("/stream/input") => {
            MockResponse::json(200, json!({"accepted": true}))
        }
        ("POST", p) if p.ends_with("/stream/poll") => {
            let n = poll_calls_srv.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                MockResponse::json(
                    200,
                    json!({
                        "stream_id": "st-1",
                        "frames": [
                            {"seq": 1, "channel": "stdout", "data_b64": B64.encode(b"chunk1\n"), "eof": false}
                        ],
                        "done": false,
                        "truncated": false
                    }),
                )
            } else {
                MockResponse::json(
                    200,
                    json!({
                        "stream_id": "st-1",
                        "frames": [
                            {"seq": 1, "channel": "stdout", "data_b64": B64.encode(b"dup"), "eof": false},
                            {"seq": 2, "channel": "stdout", "data_b64": B64.encode(b"chunk2\n"), "eof": false},
                            {"seq": 3, "channel": "exit", "exit_code": 0, "eof": true}
                        ],
                        "done": true,
                        "truncated": false
                    }),
                )
            }
        }
        ("POST", p) if p.ends_with("/close") => MockResponse::json(
            200,
            json!({"session_id": "sess-1", "closed": true, "killed_processes": 2}),
        ),
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let ctr = client.run_container(ContainerRunArgs::new()).await.unwrap();

    assert_eq!(ctr.read_file("/workspace/f").await.unwrap(), b"hello file");
    assert_eq!(ctr.read_text("/workspace/f").await.unwrap(), "hello file");
    let info = ctr
        .read_file_info(
            &FileReadRequest::new("/workspace/f")
                .with_offset(0)
                .with_max_bytes(64),
        )
        .await
        .unwrap();
    assert_eq!(info.size_bytes, 10);

    let wr = ctr.write_file("/workspace/out.txt", "abc").await.unwrap();
    assert_eq!(wr.bytes_written, 3);

    let bw = ctr
        .write_files([("/workspace/1.txt", "one"), ("/workspace/2.txt", "two")])
        .await
        .unwrap();
    assert_eq!(bw.files_written, 2);

    let tmp_upload = tempfile::tempdir().unwrap();
    std::fs::write(tmp_upload.path().join("x.txt"), b"x").unwrap();
    std::fs::write(tmp_upload.path().join("y.txt"), b"y").unwrap();
    let up_dir = ctr
        .upload_dir(tmp_upload.path(), "/workspace")
        .await
        .unwrap();
    assert_eq!(up_dir.files_written, 2);

    let up_tar = ctr.upload_tar_bytes(b"rawtar", "/workspace").await.unwrap();
    assert_eq!(up_tar.files_written, 1);

    let list_res = ctr.list_files("/workspace").await.unwrap();
    assert_eq!(list_res.entries[0].name, "main.rs");

    let stat_res = ctr.stat_file("/workspace/main.rs").await.unwrap();
    assert!(stat_res.exists && stat_res.is_file);

    let del_res = ctr.delete_file("/workspace/main.rs", false).await.unwrap();
    assert!(del_res.deleted);

    let diff = ctr.list_modified_files().await.unwrap();
    assert_eq!(diff.len(), 2);
    assert_eq!(diff[0].change, FileChangeKind::Added);
    assert_eq!(diff[0].kind(), FileChangeKind::Added);
    assert_eq!(diff[1].change, FileChangeKind::Deleted);
    assert_eq!(diff[1].kind(), FileChangeKind::Deleted);

    let started = ctr
        .stream_start(&StreamStartRequest::new("cat").with_pty(false))
        .await
        .unwrap();
    assert_eq!(started.stream_id, "st-1");
    let inp = ctr
        .stream_input(&started.stream_id, "hi\n", true)
        .await
        .unwrap();
    assert!(inp.accepted);
    let polled = ctr
        .stream_poll(&StreamPollRequest::new(&started.stream_id).with_wait_ms(100))
        .await
        .unwrap();
    assert_eq!(polled.frames.len(), 1);

    poll_calls.store(0, Ordering::SeqCst);
    let frames = ctr
        .stream_shell(
            StreamShellRequest::new("echo streaming")
                .with_stdin("in\n")
                .with_poll_interval(Duration::from_millis(1)),
        )
        .await
        .unwrap()
        .collect_all()
        .await
        .unwrap();
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0].text().unwrap(), "chunk1\n");
    assert_eq!(frames[1].text().unwrap(), "chunk2\n");
    assert_eq!(frames[2].channel, StreamChannel::Exit);
    assert_eq!(frames[2].exit_code, Some(0));

    let closed = ctr.close_session("sess-1").await.unwrap();
    assert!(closed.closed && closed.killed_processes == 2);
}

#[tokio::test]
async fn download_tar_download_dir_and_zip_slip_protection() {
    let src_dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(src_dir.path().join("logs")).unwrap();
    std::fs::write(src_dir.path().join("logs/agent.log"), b"step 1 ok\n").unwrap();
    let good_tar_gz = pack_dir_to_tar_gz(src_dir.path()).unwrap();

    let evil_tar_gz = {
        let mut header = [0u8; 512];
        let name = b"../pwned.txt";
        header[..name.len()].copy_from_slice(name);
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(b"00000000004\0");
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].copy_from_slice(b"        ");
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let csum: u32 = header.iter().map(|&b| b as u32).sum();
        header[148..156].copy_from_slice(format!("{csum:06o}\0 ").as_bytes());
        let mut raw = Vec::new();
        raw.extend_from_slice(&header);
        raw.extend_from_slice(b"evil");
        raw.resize(raw.len() + (512 - 4) + 1024, 0);
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        std::io::Write::write_all(&mut gz, &raw).unwrap();
        gz.finish().unwrap()
    };

    let good_b64 = B64.encode(&good_tar_gz);
    let evil_b64 = B64.encode(&evil_tar_gz);

    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => MockResponse::json(
            200,
            sample_sandbox_json(
                "stratabox-edge-01-ctr-dl1",
                "edge-01",
                "container",
                "PAUSED",
            ),
        ),
        ("POST", "/v1/sandboxes/stratabox-edge-01-ctr-dl1/files/download_tar") => {
            let body = req.json();
            match body["source_dir"].as_str().unwrap_or("") {
                "/logs" => MockResponse::json(
                    200,
                    json!({"tar_b64": good_b64, "file_count": 1, "total_bytes": 10}),
                ),
                "/evil" => MockResponse::json(
                    200,
                    json!({"tar_b64": evil_b64, "file_count": 1, "total_bytes": 4}),
                ),
                _ => MockResponse::json(404, json!({"code": "NOT_FOUND", "message": "missing"})),
            }
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let sbx = client.run_container(ContainerRunArgs::new()).await.unwrap();
    assert_eq!(sbx.state(), SandboxState::Paused);

    assert!(matches!(
        sbx.download_tar("   ").await,
        Err(StrataBoxError::InvalidArgument { .. })
    ));

    let out_dir = tempfile::tempdir().unwrap();
    let downloaded = sbx.download_dir("/logs", out_dir.path()).await.unwrap();
    assert_eq!(downloaded, good_tar_gz);
    assert_eq!(sbx.state(), SandboxState::Running);
    assert_eq!(
        std::fs::read_to_string(out_dir.path().join("logs/agent.log")).unwrap(),
        "step 1 ok\n"
    );

    let safe_root = tempfile::tempdir().unwrap();
    let nested_dest = safe_root.path().join("extract_here");
    let err = sbx.download_dir("/evil", &nested_dest).await.unwrap_err();
    assert!(matches!(err, StrataBoxError::InvalidArgument { .. }));
    assert!(!safe_root.path().join("pwned.txt").exists());
}

#[tokio::test]
async fn extended_create_sandbox_chunked_files_and_stream_kill() {
    let written_file = Arc::new(Mutex::new(Vec::<u8>::new()));
    let written_srv = Arc::clone(&written_file);
    let kill_signals = Arc::new(Mutex::new(Vec::<(String, i32)>::new()));
    let kill_srv = Arc::clone(&kill_signals);

    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => MockResponse::json(
            200,
            sample_sandbox_json("stratabox-edge-01-uvm-s1", "edge-01", "microvm", "RUNNING"),
        ),
        ("POST", "/v1/sandboxes/stratabox-edge-01-uvm-s1/files/write") => {
            let body = req.json();
            let data = B64.decode(body["content_b64"].as_str().unwrap()).unwrap();
            let append = body["append"].as_bool().unwrap_or(false);
            let mut buf = written_srv.lock().unwrap();
            if !append {
                buf.clear();
            }
            buf.extend_from_slice(&data);
            MockResponse::json(
                200,
                json!({"path": body["path"], "bytes_written": data.len()}),
            )
        }
        ("POST", "/v1/sandboxes/stratabox-edge-01-uvm-s1/files/read") => {
            let body = req.json();
            let buf = written_srv.lock().unwrap();
            let offset = body["offset"].as_u64().unwrap_or(0) as usize;
            let max_bytes = body["max_bytes"].as_u64().unwrap_or(buf.len() as u64) as usize;
            let end = (offset + max_bytes).min(buf.len());
            let slice = if offset < buf.len() {
                &buf[offset..end]
            } else {
                &[]
            };
            MockResponse::json(
                200,
                json!({
                    "path": body["path"],
                    "content_b64": B64.encode(slice),
                    "size_bytes": buf.len(),
                    "truncated": end < buf.len()
                }),
            )
        }
        ("POST", "/v1/sandboxes/stratabox-edge-01-uvm-s1/stream/start") => MockResponse::json(
            200,
            json!({"stream_id": "st-kill-1", "session_id": "default"}),
        ),
        ("POST", "/v1/sandboxes/stratabox-edge-01-uvm-s1/stream/kill") => {
            let body = req.json();
            let sid = body["stream_id"].as_str().unwrap_or("").to_string();
            let sig = body["signal"].as_i64().unwrap_or(9) as i32;
            kill_srv.lock().unwrap().push((sid.clone(), sig));
            MockResponse::json(200, json!({"stream_id": sid, "killed": true}))
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let sbx = client
        .run_microvm(
            MicroVmRunArgs::new()
                .with_cpu_millicores(1500)
                .with_scratch_quota_mb(4096)
                .with_dns_servers(["1.1.1.1"])
                .with_apply_oci_config(false)
                .with_init_dirs(["/logs/agent", "/logs/verifier"])
                .with_from_snapshot_id("snap-v0")
                .with_snapshot_restore_mode(SnapshotRestoreMode::Uffd),
        )
        .await
        .unwrap();

    let create_req = srv
        .recorded()
        .into_iter()
        .find(|r| r.method == "POST" && r.path == "/v1/sandboxes")
        .unwrap()
        .json();
    assert_eq!(create_req["cpu_millicores"], 1500);
    assert_eq!(create_req["cpu_cores_limit"], 2);
    assert_eq!(create_req["scratch_quota_mb"], 4096);
    assert_eq!(create_req["dns_servers"], json!(["1.1.1.1"]));
    assert_eq!(create_req["apply_oci_config"], false);
    assert_eq!(
        create_req["init_dirs"],
        json!(["/logs/agent", "/logs/verifier"])
    );
    assert_eq!(create_req["from_snapshot_id"], "snap-v0");
    assert_eq!(create_req["snapshot_restore_mode"], "uffd");

    let payload = b"0123456789abcdefghijKLMNOPQRST";
    let wr = sbx
        .write_file_with_options(
            "/workspace/chunked.bin",
            payload,
            Some(0o644),
            true,
            false,
            8,
            None,
        )
        .await
        .unwrap();
    assert_eq!(wr.bytes_written, 30);
    let read_back = sbx
        .read_file_chunked("/workspace/chunked.bin", None, None, 7)
        .await
        .unwrap();
    assert_eq!(read_back, payload);

    let tmp = tempfile::tempdir().unwrap();
    let src_file = tmp.path().join("up.bin");
    let dst_file = tmp.path().join("nested/down.bin");
    std::fs::write(&src_file, payload).unwrap();
    let up_res = sbx
        .upload_file_path(&src_file, "/workspace/streamed.bin", None, true, 9)
        .await
        .unwrap();
    assert_eq!(up_res.bytes_written, 30);
    let dl_bytes = sbx
        .download_file_path("/workspace/streamed.bin", &dst_file, 11)
        .await
        .unwrap();
    assert_eq!(dl_bytes, 30);
    assert_eq!(std::fs::read(&dst_file).unwrap(), payload);

    assert!(matches!(
        sbx.stream_kill("st-1", 0).await,
        Err(StrataBoxError::InvalidArgument { .. })
    ));
    let mut stream = sbx
        .stream_shell(StreamShellRequest::new("sleep 100"))
        .await
        .unwrap();
    let killed = stream.kill(15).await.unwrap();
    assert!(killed.killed);
    assert_eq!(
        kill_signals.lock().unwrap().as_slice(),
        &[("st-kill-1".to_string(), 15)]
    );
}
