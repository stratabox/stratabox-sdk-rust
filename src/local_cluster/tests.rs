use super::cluster::parse_ready_manifest;
use super::*;
use crate::constants::ENV_STRATABOX_AGENT_BIN;
use crate::error::StrataBoxError;
use std::env;
use std::fs;
use std::time::Duration;

#[test]
fn discover_explicit_binary_and_missing_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let fake_daemon = tmp.path().join("stratabox-daemon");
    fs::write(&fake_daemon, b"#!/bin/sh\nexit 0\n").unwrap();

    let found = discover_daemon_binary(Some(&fake_daemon)).unwrap();
    assert_eq!(found, fs::canonicalize(&fake_daemon).unwrap());

    let missing = tmp.path().join("does-not-exist");
    let err = discover_daemon_binary(Some(&missing)).unwrap_err();
    assert!(matches!(err, StrataBoxError::NotFound { .. }));

    let fake_agent = tmp.path().join("stratabox-agent");
    fs::write(&fake_agent, b"#!/bin/sh\nexit 0\n").unwrap();
    let found_agent = discover_agent_binary(Some(&fake_agent), None).unwrap();
    assert_eq!(found_agent, Some(fs::canonicalize(&fake_agent).unwrap()));

    let agent_err = discover_agent_binary(Some(&missing), None).unwrap_err();
    assert!(matches!(agent_err, StrataBoxError::NotFound { .. }));
}

#[test]
fn discover_agent_from_daemon_repo_root() {
    let tmp = tempfile::tempdir().unwrap();
    let daemon_dir = tmp.path().join("target/release");
    let musl_dir = tmp.path().join("target/x86_64-unknown-linux-musl/release");
    fs::create_dir_all(&daemon_dir).unwrap();
    fs::create_dir_all(&musl_dir).unwrap();

    let daemon = daemon_dir.join("stratabox-daemon");
    let agent = musl_dir.join("stratabox-agent");
    fs::write(&daemon, b"#!/bin/sh\n").unwrap();
    fs::write(&agent, b"#!/bin/sh\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&daemon, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&agent, fs::Permissions::from_mode(0o755)).unwrap();
    }

    if env::var(ENV_STRATABOX_AGENT_BIN)
        .unwrap_or_default()
        .trim()
        .is_empty()
    {
        let found = discover_agent_binary(None, Some(&daemon)).unwrap();
        assert_eq!(found, Some(fs::canonicalize(&agent).unwrap()));
    }
}

#[test]
fn parse_ready_manifest_variants() {
    let tmp = tempfile::tempdir().unwrap();
    let ready = tmp.path().join("ready.json");
    fs::write(
        &ready,
        r#"{
            "endpoint": "http://127.0.0.1:41235/",
            "listen_addr": "127.0.0.1:41235",
            "root_token": "tok-custom",
            "edges": [{"edge_id": "edge-01", "endpoint": "http://127.0.0.1:41236", "max_sandboxes": 64, "memory_capacity_mb": 65536}]
        }"#,
    )
    .unwrap();

    let (manifest, _raw, ep, tok) = parse_ready_manifest(&ready, "fallback").unwrap();
    assert_eq!(ep, "http://127.0.0.1:41235");
    assert_eq!(tok, "tok-custom");
    assert_eq!(manifest.edges.len(), 1);
    assert_eq!(manifest.edges[0].edge_id, "edge-01");

    fs::write(&ready, r#"{"listen_addr": "127.0.0.1:18080"}"#).unwrap();
    let (_m2, _r2, ep2, tok2) = parse_ready_manifest(&ready, "fallback-tok").unwrap();
    assert_eq!(ep2, "http://127.0.0.1:18080");
    assert_eq!(tok2, "fallback-tok");
}

#[tokio::test]
async fn local_cluster_spawns_mock_daemon_and_cleans_up_on_shutdown() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let fake_daemon = tmp.path().join("mock-stratabox-daemon");
        let script = r#"#!/bin/sh
ready=""
token=""
while [ $# -gt 0 ]; do
  case "$1" in
    --ready-file) ready="$2"; shift 2 ;;
    --root-token) token="$2"; shift 2 ;;
    *) shift ;;
  esac
done
printf '{"endpoint":"http://127.0.0.1:19999","listen_addr":"127.0.0.1:19999","root_token":"%s","edges":[]}\n' "$token" > "$ready"
trap 'exit 0' TERM INT
while true; do sleep 0.1; done
"#;
        fs::write(&fake_daemon, script).unwrap();
        fs::set_permissions(&fake_daemon, fs::Permissions::from_mode(0o755)).unwrap();

        let mut cluster = local_cluster()
            .edges(1)
            .root_token("mock-root-tok")
            .daemon_bin(&fake_daemon)
            .startup_timeout(Duration::from_secs(5))
            .start()
            .await
            .unwrap();

        assert_eq!(cluster.endpoint(), "http://127.0.0.1:19999");
        assert_eq!(cluster.token(), "mock-root-tok");
        assert!(cluster.pid().is_some());
        assert!(cluster.is_running());

        let client = cluster.client().unwrap();
        assert_eq!(client.endpoint(), "http://127.0.0.1:19999");

        let temp_dir_copy = cluster.temp_dir.clone().unwrap();
        assert!(temp_dir_copy.exists());

        cluster.shutdown().await.unwrap();
        assert!(!cluster.is_running());
        assert!(cluster.pid().is_none());
        assert!(!temp_dir_copy.exists());
    }
}
