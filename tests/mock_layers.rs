mod common;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use bytes::Bytes;
use common::{MockResponse, MockServer, VecChunkStream};
use serde_json::json;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use stratabox_sdk::{
    ArchiveSource, ImportOciLayerRequest, LayerKind, LayerUploadFormat, StrataBoxClient,
    StrataBoxError,
};

#[tokio::test]
async fn layer_catalog_crud_and_archive_uploads() {
    let srv = MockServer::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/v1/layers") => MockResponse::json(
            200,
            json!({
                "layers": [{
                    "layer_id": "ws/demo:v1",
                    "kind": "workspace",
                    "size_bytes": 512,
                    "sha256": "deadbeef",
                    "edge_ids": ["edge-01"]
                }]
            }),
        ),
        ("POST", "/v1/layers") => {
            let body = req.json();
            let raw = B64.decode(body["archive_b64"].as_str().unwrap()).unwrap();
            MockResponse::json(
                200,
                json!({
                    "layer_id": body["layer_id"],
                    "kind": body["kind"],
                    "size_bytes": raw.len(),
                    "sha256": "cafebabe",
                    "edge_ids": ["edge-01"]
                }),
            )
        }
        ("HEAD", "/v1/layers/ws/demo:v1") => MockResponse::json(200, json!({})),
        ("HEAD", "/v1/layers/ws/missing:v1") => MockResponse::json(
            404,
            json!({"code": "NOT_FOUND", "message": "layer not found"}),
        ),
        ("GET", "/v1/layers/ws/demo:v1") => MockResponse::json(
            200,
            json!({
                "layer_id": "ws/demo:v1",
                "kind": "workspace",
                "size_bytes": 512,
                "sha256": "deadbeef",
                "edge_ids": ["edge-01"]
            }),
        ),
        ("DELETE", "/v1/layers/ws/demo:v1") => MockResponse::json(
            200,
            json!({
                "layer_id": "ws/demo:v1",
                "deleted": true,
                "deleted_edges": ["edge-01"]
            }),
        ),
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let tmp_upload = tempfile::tempdir().unwrap();
    std::fs::write(tmp_upload.path().join("x.txt"), b"x").unwrap();

    let layers = client
        .list_layers(Some(LayerKind::Workspace), Some("ws/"))
        .await
        .unwrap();
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].layer_id, "ws/demo:v1");

    let layer = client.get_layer("ws/demo:v1").await.unwrap();
    assert_eq!(layer.sha256, "deadbeef");

    assert!(client.layer_exists("ws/demo:v1").await.unwrap());
    assert!(!client.layer_exists("ws/missing:v1").await.unwrap());

    let up_layer_dir = client
        .upload_layer_dir(
            "ws/from-dir:v1",
            tmp_upload.path(),
            LayerKind::Workspace,
            true,
        )
        .await
        .unwrap();
    assert_eq!(up_layer_dir.layer_id, "ws/from-dir:v1");
    assert!(up_layer_dir.size_bytes > 0);

    let up_layer_bytes = client
        .upload_layer_archive(
            "tk/from-bytes:v1",
            ArchiveSource::bytes(b"tar-payload".to_vec()),
            LayerKind::Toolkit,
            false,
        )
        .await
        .unwrap();
    assert_eq!(up_layer_bytes.kind, LayerKind::Toolkit);
    assert_eq!(up_layer_bytes.size_bytes, 11);

    let del_layer = client.delete_layer("ws/demo:v1").await.unwrap();
    assert!(del_layer.deleted);
}

#[tokio::test]
async fn layer_exists_propagates_non_404_errors_and_archive_path_upload_works() {
    let srv = MockServer::start(|req| match (req.method.as_str(), req.path.as_str()) {
        ("HEAD", "/v1/layers/ws/secret:v1") => MockResponse::json(
            401,
            json!({"code": "UNAUTHORIZED", "message": "invalid token"}),
        ),
        ("POST", "/v1/layers") => {
            let body = req.json();
            let decoded = B64.decode(body["archive_b64"].as_str().unwrap()).unwrap();
            MockResponse::json(
                200,
                json!({
                    "layer_id": body["layer_id"],
                    "kind": body["kind"],
                    "size_bytes": decoded.len(),
                    "sha256": "abc",
                    "edge_ids": ["edge-01"]
                }),
            )
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::new(&srv.endpoint).unwrap();
    let err = client.layer_exists("ws/secret:v1").await.unwrap_err();
    assert!(matches!(err, StrataBoxError::Unauthorized { .. }));

    let tmp = tempfile::tempdir().unwrap();
    let file_path = tmp.path().join("layer.tar.gz");
    std::fs::write(&file_path, b"pretend-tar-gz-bytes").unwrap();
    let info = client
        .upload_layer_archive(
            "ws/from-file:v1",
            file_path.as_path(),
            LayerKind::Workspace,
            true,
        )
        .await
        .unwrap();
    assert_eq!(info.size_bytes, 20);
}

#[tokio::test]
async fn streaming_layer_upload_file_retry_and_import_oci_layer() {
    let file_attempts = Arc::new(AtomicUsize::new(0));
    let file_attempts_srv = Arc::clone(&file_attempts);
    let received_bodies = Arc::new(Mutex::new(Vec::<(String, String, Vec<u8>)>::new()));
    let received_srv = Arc::clone(&received_bodies);

    let srv = MockServer::start(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/v1/layers/upload") => {
            let ct = req.headers.get("content-type").cloned().unwrap_or_default();
            if req.query.contains("format=oci_tar") {
                let n = file_attempts_srv.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    return MockResponse::json(
                        503,
                        json!({"code": "RESOURCE_EXHAUSTED", "message": "busy edge"}),
                    );
                }
            }
            received_srv
                .lock()
                .unwrap()
                .push((req.query.clone(), ct, req.body.clone()));
            MockResponse::json(
                200,
                json!({
                    "layer_id": "base/streamed:v1",
                    "kind": "base",
                    "size_bytes": req.body.len(),
                    "sha256": "abc123",
                    "edge_ids": ["edge-01"],
                    "oci_config": {
                        "env": {"PATH": "/usr/local/bin:/usr/bin"},
                        "working_dir": "/app",
                        "user": "appuser",
                        "entrypoint": ["/bin/sh"],
                        "cmd": ["-c", "echo ok"],
                        "labels": {"org.opencontainers.image.title": "demo"},
                        "architecture": "amd64",
                        "os": "linux"
                    }
                }),
            )
        }
        ("POST", "/v1/layers/import_oci") => {
            let body = req.json();
            MockResponse::json(
                200,
                json!({
                    "layer_id": body["layer_id"],
                    "kind": "base",
                    "size_bytes": 1024,
                    "sha256": "oci999",
                    "edge_ids": ["edge-01"],
                    "oci_config": {
                        "env": {"PYTHONUNBUFFERED": "1"},
                        "working_dir": "/workspace",
                        "architecture": "amd64",
                        "os": "linux"
                    }
                }),
            )
        }
        _ => MockResponse::text(404, "not found"),
    })
    .await;

    let client = StrataBoxClient::builder(&srv.endpoint)
        .max_retries(2)
        .retry_base_delay(Duration::from_millis(5))
        .retry_max_delay(Duration::from_millis(10))
        .build()
        .unwrap();

    let live_stream = VecChunkStream {
        chunks: VecDeque::from([
            Ok(Bytes::from_static(b"chunk-one-")),
            Ok(Bytes::from_static(b"chunk-two-")),
            Ok(Bytes::from_static(b"chunk-three")),
        ]),
    };
    let info = client
        .upload_layer_stream(
            "base/streamed:v1",
            live_stream,
            LayerKind::Base,
            LayerUploadFormat::RootfsTar,
            true,
        )
        .await
        .unwrap();
    assert_eq!(
        info.size_bytes,
        b"chunk-one-chunk-two-chunk-three".len() as u64
    );
    let oci = info.oci_config.expect("oci_config deserialized");
    assert_eq!(oci.working_dir.as_deref(), Some("/app"));
    assert_eq!(oci.user.as_deref(), Some("appuser"));
    assert_eq!(oci.architecture.as_deref(), Some("amd64"));

    let tmp = tempfile::tempdir().unwrap();
    let archive_file = tmp.path().join("image.tar");
    let payload = vec![0x5au8; 128 * 1024 + 17];
    std::fs::write(&archive_file, &payload).unwrap();

    let file_info = client
        .upload_layer_file(
            "base/from-disk:v1",
            &archive_file,
            LayerKind::Base,
            LayerUploadFormat::OciTar,
            false,
        )
        .await
        .unwrap();
    assert_eq!(file_info.size_bytes, payload.len() as u64);
    assert_eq!(file_attempts.load(Ordering::SeqCst), 2);

    {
        let recorded = received_bodies.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert!(
            recorded[0].0.contains("layer_id=base%2Fstreamed%3Av1")
                || recorded[0].0.contains("layer_id=base/streamed:v1")
        );
        assert!(recorded[0].0.contains("kind=base"));
        assert!(recorded[0].0.contains("format=rootfs_tar"));
        assert!(recorded[0].0.contains("overwrite=true"));
        assert_eq!(recorded[0].1, "application/octet-stream");
        assert_eq!(recorded[0].2, b"chunk-one-chunk-two-chunk-three");
        assert!(recorded[1].0.contains("format=oci_tar"));
        assert!(recorded[1].0.contains("overwrite=false"));
        assert_eq!(recorded[1].2, payload);
    }

    let imported = client
        .import_oci_layer(
            &ImportOciLayerRequest::new("base/alpine:3.19", "docker:alpine:3.19")
                .with_image_ref("alpine:3.19")
                .with_multi_device(true)
                .with_overwrite(true)
                .with_pull_if_missing(false),
        )
        .await
        .unwrap();
    assert_eq!(imported.layer_id, "base/alpine:3.19");
    assert_eq!(
        imported
            .oci_config
            .as_ref()
            .and_then(|c| c.env.get("PYTHONUNBUFFERED"))
            .map(String::as_str),
        Some("1")
    );
}
