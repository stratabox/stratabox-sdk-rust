mod common;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use common::{sample_sandbox_json, MockResponse, MockServer};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use stratabox_sdk::{
    Client, ForkSandboxRequest, MicroVmRunArgs, PtyConnectOptions, PtyEvent, SandboxGroup,
    SandboxState, SnapshotRestoreMode, StrataBoxClient, StrataBoxError,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const WS_GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

fn sha1_for_test(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;
    let bit_len = (data.len() as u64) * 8;
    let mut padded = data.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());
    let mut w = [0u32; 80];
    for chunk in padded.as_chunks::<64>().0 {
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

fn ws_encode_server_frame(opcode: u8, payload: &[u8], fin: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(10 + payload.len());
    out.push((if fin { 0x80 } else { 0x00 }) | (opcode & 0x0F));
    if payload.len() < 126 {
        out.push(payload.len() as u8);
    } else if payload.len() <= 65_535 {
        out.push(126);
        out.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    out.extend_from_slice(payload);
    out
}

async fn ws_read_client_frame(stream: &mut TcpStream) -> std::io::Result<(u8, Vec<u8>)> {
    let mut hdr = [0u8; 2];
    stream.read_exact(&mut hdr).await?;
    let fin = (hdr[0] & 0x80) != 0;
    assert!(fin, "client frames should set FIN=1");
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    assert!(
        masked,
        "RFC 6455 requires all client->server WebSocket frames to be masked"
    );
    let mut len = (hdr[1] & 0x7F) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).await?;
        len = u16::from_be_bytes(ext) as usize;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext).await?;
        len = u64::from_be_bytes(ext) as usize;
    }
    let mut mask = [0u8; 4];
    stream.read_exact(&mut mask).await?;
    let mut payload = vec![0u8; len];
    if len > 0 {
        stream.read_exact(&mut payload).await?;
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask[i & 3];
        }
    }
    Ok((opcode, payload))
}

#[tokio::test]
async fn sandbox_fork_parallel_universes_and_client_fork() {
    let parent_id = "stratabox-edge-01-uvm-parent0001";
    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => MockResponse::json(
            200,
            sample_sandbox_json(parent_id, "edge-01", "microvm", "RUNNING"),
        ),
        ("POST", "/v1/sandboxes/stratabox-edge-01-uvm-parent0001/fork") => {
            let body = req.json();
            let count = body["count"].as_u64().unwrap() as usize;
            let req_mode = body["restore_mode"].as_str().unwrap_or("auto");
            let mut clones = Vec::with_capacity(count);
            for idx in 0..count {
                let cid = format!("stratabox-edge-01-uvm-clone{idx:04}");
                let mut doc = sample_sandbox_json(&cid, "edge-01", "microvm", "RUNNING");
                let eff_mode = if req_mode == "auto" {
                    if idx == 0 {
                        "uffd"
                    } else {
                        "file"
                    }
                } else {
                    req_mode
                };
                doc["restore_mode"] = json!(eff_mode);
                if let Some(ttl) = body.get("ttl_secs").and_then(Value::as_u64) {
                    doc["ttl_running_stop"] = json!(ttl);
                }
                clones.push(doc);
            }
            MockResponse::json(
                200,
                json!({
                    "parent_id": parent_id,
                    "snapshot_id": "snap-fork-001",
                    "sandboxes": clones,
                    "duration_ms": 42
                }),
            )
        }
        ("POST", p) if p.ends_with("/exec") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "exit_code": 0,
                    "stdout": format!("ran:{}\n", body["cmd"].as_str().unwrap_or("")),
                    "stderr": "",
                    "truncated": false,
                    "duration_ms": 2
                }),
            )
        }
        ("DELETE", p) if p.starts_with("/v1/sandboxes/") => {
            let sid = p.trim_start_matches("/v1/sandboxes/");
            MockResponse::json(200, json!({"sandbox_id": sid, "state": "STOPPED"}))
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client: Client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let parent = client.run_microvm(MicroVmRunArgs::new()).await.unwrap();

    // 1. Default `sandbox.fork(8)` omits null optional fields
    let clones = parent.fork(8).await.unwrap();
    assert_eq!(clones.len(), 8);
    assert_eq!(clones[0].state(), SandboxState::Running);
    assert_eq!(clones[0].info().restore_mode.as_deref(), Some("uffd"));
    assert_eq!(clones[1].info().restore_mode.as_deref(), Some("file"));

    let recorded = srv.recorded();
    let fork_call = recorded
        .iter()
        .rfind(|r| r.path.ends_with("/fork"))
        .unwrap();
    assert_eq!(
        fork_call.json(),
        json!({"count": 8, "restore_mode": "auto"})
    );

    let group = SandboxGroup::new(clones);
    let exec_results = group.run_shell_all("echo universe", 8).await.unwrap();
    assert_eq!(exec_results.len(), 8);
    assert!(exec_results.iter().all(|r| r.is_ok()));
    group.stop_all(8).await.unwrap();

    // 2. Full `ForkSandboxRequest` via `fork_with` & `client.fork_sandbox_raw`
    let req = ForkSandboxRequest::new(3)
        .with_restore_mode(SnapshotRestoreMode::Uffd)
        .with_ttl_secs(120)
        .with_auto_pause_idle_secs(30)
        .with_label("exp", "tree-search");
    let custom_clones = parent.fork_with(&req).await.unwrap();
    assert_eq!(custom_clones.len(), 3);
    assert_eq!(custom_clones[0].info().ttl_running_stop, 120);
    assert!(custom_clones
        .iter()
        .all(|c| c.info().restore_mode.as_deref() == Some("uffd")));

    let recorded_after = srv.recorded();
    let custom_call = recorded_after
        .iter()
        .rfind(|r| r.path.ends_with("/fork"))
        .unwrap();
    assert_eq!(
        custom_call.json(),
        json!({
            "count": 3,
            "restore_mode": "uffd",
            "ttl_secs": 120,
            "auto_pause_idle_secs": 30,
            "labels": {"exp": "tree-search"}
        })
    );

    let raw_resp = client.fork_sandbox_raw(parent.id(), 2).await.unwrap();
    assert_eq!(raw_resp.parent_id, parent.id());
    assert_eq!(raw_resp.snapshot_id, "snap-fork-001");
    assert_eq!(raw_resp.duration_ms, 42);
    let handles = raw_resp.into_sandboxes(&client).unwrap();
    assert_eq!(handles.len(), 2);

    // 3. Client-side validation errors
    assert!(matches!(
        parent.fork(0).await,
        Err(StrataBoxError::InvalidArgument { .. })
    ));
    assert!(matches!(
        client.fork_sandbox(parent.id(), 129).await,
        Err(StrataBoxError::InvalidArgument { .. })
    ));
}

#[derive(Default)]
struct WsCapture {
    queries: Vec<String>,
    resizes: Vec<(u16, u16)>,
    signals: Vec<i32>,
    pongs: Vec<Vec<u8>>,
    stdin: Vec<u8>,
}

#[tokio::test]
async fn connect_pty_websocket_binary_io_resize_and_exit_code() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let endpoint = format!("http://{addr}");
    let capture = Arc::new(Mutex::new(WsCapture::default()));
    let cap_bg = Arc::clone(&capture);

    let sbx_id = "stratabox-edge-01-uvm-pty0001";
    let srv_handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let cap = Arc::clone(&cap_bg);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 2048];
                let header_end = loop {
                    let Ok(n) = stream.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        break pos + 4;
                    }
                };
                let head_str = String::from_utf8_lossy(&buf[..header_end - 4]);
                let mut lines = head_str.split("\r\n");
                let req_line = lines.next().unwrap_or("");
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let target = parts.next().unwrap_or("");
                let (path, query) = target.split_once('?').unwrap_or((target, ""));

                let mut headers = BTreeMap::new();
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }

                if headers.get("authorization").map(String::as_str)
                    != Some("Bearer stratabox-root-token")
                {
                    let err = br#"{"code":"UNAUTHORIZED","message":"bad token"}"#;
                    let resp = format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                        err.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.write_all(err).await;
                    return;
                }

                if method == "POST" && path == "/v1/sandboxes" {
                    let body = serde_json::to_vec(&sample_sandbox_json(
                        sbx_id, "edge-01", "microvm", "RUNNING",
                    ))
                    .unwrap();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.write_all(&body).await;
                    return;
                }

                if method == "GET" && path.ends_with("/pty") {
                    if path != format!("/v1/sandboxes/{sbx_id}/pty") {
                        let err = br#"{"code":"NOT_FOUND","message":"unknown sandbox","edge_id":"edge-01"}"#;
                        let resp = format!(
                            "HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
                            err.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.write_all(err).await;
                        return;
                    }

                    cap.lock().unwrap().queries.push(query.to_string());
                    let sec_key = headers.get("sec-websocket-key").cloned().unwrap();
                    let mut accept_in = sec_key.into_bytes();
                    accept_in.extend_from_slice(WS_GUID);
                    let accept = B64.encode(sha1_for_test(&accept_in));

                    // Coalesce an initial binary banner frame in the exact same write as 101 headers
                    let mut upgrade = format!(
                        "HTTP/1.1 101 Switching Protocols\r\n\
                         Upgrade: websocket\r\n\
                         Connection: Upgrade\r\n\
                         Sec-WebSocket-Accept: {accept}\r\n\r\n"
                    )
                    .into_bytes();
                    upgrade.extend_from_slice(&ws_encode_server_frame(0x2, b"banner\n", true));
                    let _ = stream.write_all(&upgrade).await;

                    // Send Ping frame to verify automatic Pong response
                    let _ = stream
                        .write_all(&ws_encode_server_frame(0x9, b"ping-42", true))
                        .await;

                    while let Ok((opcode, payload)) = ws_read_client_frame(&mut stream).await {
                        match opcode {
                            0x8 => break,
                            0xA => {
                                cap.lock().unwrap().pongs.push(payload);
                            }
                            0x2 => {
                                cap.lock().unwrap().stdin.extend_from_slice(&payload);
                                if payload.windows(7).any(|w| w == b"echo hi") {
                                    // Fragmented binary output: 0x2 (FIN=0) + 0x0 (FIN=1)
                                    let _ = stream
                                        .write_all(&ws_encode_server_frame(0x2, b"hi", false))
                                        .await;
                                    let _ = stream
                                        .write_all(&ws_encode_server_frame(0x0, b"\r\n", true))
                                        .await;
                                }
                                if payload.windows(4).any(|w| w == b"exit") {
                                    let exit_json = br#"{"type":"exit","exit_code":0}"#;
                                    let _ = stream
                                        .write_all(&ws_encode_server_frame(0x1, exit_json, true))
                                        .await;
                                    let _ = stream
                                        .write_all(&ws_encode_server_frame(0x8, &[], true))
                                        .await;
                                    break;
                                }
                            }
                            0x1 => {
                                let doc: Value = serde_json::from_slice(&payload).unwrap();
                                match doc["type"].as_str() {
                                    Some("resize") => {
                                        let cols = doc["cols"].as_u64().unwrap() as u16;
                                        let rows = doc["rows"].as_u64().unwrap() as u16;
                                        cap.lock().unwrap().resizes.push((cols, rows));
                                        let ack = format!("resized:{cols}x{rows}\n");
                                        let _ = stream
                                            .write_all(&ws_encode_server_frame(
                                                0x2,
                                                ack.as_bytes(),
                                                true,
                                            ))
                                            .await;
                                    }
                                    Some("signal") => {
                                        let sig = doc["signal"].as_i64().unwrap() as i32;
                                        cap.lock().unwrap().signals.push(sig);
                                    }
                                    _ => {}
                                }
                            }
                            _ => {}
                        }
                    }
                }
            });
        }
    });

    let client = StrataBoxClient::new(&endpoint).unwrap();
    let sbx = client.run_microvm(MicroVmRunArgs::new()).await.unwrap();

    let mut pty = sbx
        .connect_pty(
            PtyConnectOptions::command("/bin/sh")
                .with_size(80, 24)
                .with_cwd("/workspace")
                .with_env("FOO", "bar"),
        )
        .await
        .unwrap();

    // 1. Coalesced banner frame right after HTTP 101 headers
    assert_eq!(
        pty.next_event().await.unwrap(),
        Some(PtyEvent::Output(b"banner\n".to_vec()))
    );

    // 2. Binary stdin -> fragmented binary stdout
    pty.send_stdin(b"echo hi\n").await.unwrap();
    assert_eq!(
        pty.next_event().await.unwrap(),
        Some(PtyEvent::Output(b"hi\r\n".to_vec()))
    );

    // 3. Resize + signal
    pty.resize(120, 40).await.unwrap();
    assert_eq!(
        pty.next_event().await.unwrap(),
        Some(PtyEvent::Output(b"resized:120x40\n".to_vec()))
    );
    pty.send_signal(2).await.unwrap();

    // 4. Exit frame + clean stream termination
    pty.send_stdin(b"exit 0\n").await.unwrap();
    assert_eq!(
        pty.next_event().await.unwrap(),
        Some(PtyEvent::Exit { exit_code: 0 })
    );
    assert_eq!(pty.exit_code(), Some(0));
    assert_eq!(pty.next_event().await.unwrap(), None);

    {
        let cap = capture.lock().unwrap();
        assert_eq!(
            cap.queries,
            vec!["cmd=%2Fbin%2Fsh&cols=80&rows=24&cwd=%2Fworkspace&pty=true&env_b64=eyJGT08iOiJiYXIifQ"]
        );
        assert_eq!(cap.resizes, vec![(120, 40)]);
        assert_eq!(cap.signals, vec![2]);
        assert_eq!(cap.pongs, vec![b"ping-42".to_vec()]);
    }

    // 5. 404 & 401 upgrade error mapping
    assert!(matches!(
        client
            .connect_pty("stratabox-edge-01-uvm-missing", "/bin/sh")
            .await,
        Err(StrataBoxError::NotFound { .. })
    ));

    let bad_client = StrataBoxClient::with_token(&endpoint, "wrong-token").unwrap();
    assert!(matches!(
        bad_client.connect_pty(sbx.id(), "/bin/sh").await,
        Err(StrataBoxError::Unauthorized { .. })
    ));

    srv_handle.abort();
}

#[tokio::test]
async fn preview_url_formatting_and_client_config() {
    let sbx_id = "stratabox-edge-01-uvm-prev0001";
    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/sandboxes") => MockResponse::json(
            200,
            sample_sandbox_json(sbx_id, "edge-01", "microvm", "RUNNING"),
        ),
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let port_part = srv.endpoint.rsplit_once(':').unwrap().1;
    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let sbx = client.run_microvm(MicroVmRunArgs::new()).await.unwrap();

    // Explicit domain -> exact https://{port}-{sandbox_id}.{domain}
    assert_eq!(
        sbx.preview_url_with_domain(8000, "sandbox.yourdomain.com"),
        format!("https://8000-{sbx_id}.sandbox.yourdomain.com")
    );
    assert_eq!(
        sbx.preview_url_with(8000, Some("sandbox.yourdomain.com"), None)
            .unwrap(),
        format!("https://8000-{sbx_id}.sandbox.yourdomain.com")
    );

    // Default local endpoint -> preserves scheme & port with sandbox.localhost
    assert_eq!(
        sbx.preview_url(8000),
        format!("http://8000-{sbx_id}.sandbox.localhost:{port_part}")
    );

    // Configured `preview_domain` on HTTPS endpoint
    let prod_client = StrataBoxClient::builder("https://api.yourdomain.com")
        .preview_domain("sandbox.yourdomain.com")
        .build()
        .unwrap();
    assert_eq!(
        prod_client.preview_url(sbx_id, 8080),
        format!("https://8080-{sbx_id}.sandbox.yourdomain.com")
    );

    // Port 0 validation in `preview_url_with`
    assert!(matches!(
        sbx.preview_url_with(0, Some("sandbox.yourdomain.com"), None),
        Err(StrataBoxError::InvalidArgument { .. })
    ));
}

#[tokio::test]
async fn pty_next_event_is_cancel_safe_across_timeout_mid_frame_and_mid_fragment() {
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());

    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut req_buf = Vec::new();
        let mut tmp = [0u8; 1024];
        loop {
            let n = sock.read(&mut tmp).await.unwrap();
            req_buf.extend_from_slice(&tmp[..n]);
            if req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        let req_str = String::from_utf8_lossy(&req_buf);
        let sec_key = req_str
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                    Some(v.trim().to_string())
                } else {
                    None
                }
            })
            .unwrap();
        let mut key_concat = sec_key.into_bytes();
        key_concat.extend_from_slice(WS_GUID);
        let accept = B64.encode(sha1_for_test(&key_concat));
        let resp = format!(
            "HTTP/1.1 101 Switching Protocols\r\n\
             Upgrade: websocket\r\n\
             Connection: Upgrade\r\n\
             Sec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        sock.write_all(resp.as_bytes()).await.unwrap();
        sock.flush().await.unwrap();

        // Drip-feed a 16-bit-length binary frame (`126`, len=6, "abcdef") in partial segments
        let mut frame1 = vec![0x82, 126, 0x00, 0x06];
        frame1.extend_from_slice(b"abcdef");
        sock.write_all(&frame1[..3]).await.unwrap();
        sock.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        sock.write_all(&frame1[3..7]).await.unwrap();
        sock.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
        sock.write_all(&frame1[7..]).await.unwrap();
        sock.flush().await.unwrap();

        // Drip-feed a 2-part fragmented binary frame ("hello-" + "world") across idle gap
        let frag1 = ws_encode_server_frame(0x2, b"hello-", false);
        let frag2 = ws_encode_server_frame(0x0, b"world", true);
        sock.write_all(&frag1).await.unwrap();
        sock.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(45)).await;
        sock.write_all(&frag2).await.unwrap();
        let exit_frame = ws_encode_server_frame(0x1, br#"{"type":"exit","exit_code":0}"#, true);
        sock.write_all(&exit_frame).await.unwrap();
        sock.flush().await.unwrap();
    });

    let client = StrataBoxClient::new(&endpoint).unwrap();
    let mut pty = client
        .connect_pty("stratabox-edge-01-uvm-cancel01", "/bin/sh")
        .await
        .unwrap();

    // Repeated short timeouts cancel `next_event()` mid-header and mid-payload without losing sync.
    let mut got_first = None;
    for _ in 0..20 {
        if let Ok(res) = tokio::time::timeout(Duration::from_millis(12), pty.next_event()).await {
            got_first = res.unwrap();
            break;
        }
    }
    assert_eq!(got_first, Some(PtyEvent::Output(b"abcdef".to_vec())));

    // Timeout between fragment 1 and fragment 2 preserves `frag_opcode` and `frag_buf` on `PtySession`.
    let mut got_second = None;
    for _ in 0..20 {
        if let Ok(res) = tokio::time::timeout(Duration::from_millis(12), pty.next_event()).await {
            got_second = res.unwrap();
            break;
        }
    }
    assert_eq!(got_second, Some(PtyEvent::Output(b"hello-world".to_vec())));
    assert_eq!(
        pty.next_event().await.unwrap(),
        Some(PtyEvent::Exit { exit_code: 0 })
    );

    srv.await.unwrap();
}
