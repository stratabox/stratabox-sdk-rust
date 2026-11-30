//! Local multi-edge StrataBox cluster manager ([`LocalCluster`]).
//!
//! Discovers `stratabox-daemon` and `stratabox-agent`, spawns `stratabox-daemon cluster` in an
//! isolated process group, waits for the `--ready-file` JSON manifest, exposes a pre-configured
//! [`crate::StrataBoxClient`], and tears down the process group and temporary directory on
//! [`LocalCluster::shutdown`] or [`Drop`].

mod cluster;
mod config;
mod discovery;

#[cfg(test)]
mod tests;

pub use cluster::LocalCluster;
pub use config::{
    local_cluster, ClusterReadyManifest, EdgeEndpointEntry, LocalClusterBuilder, LocalClusterConfig,
};
pub use discovery::{discover_agent_binary, discover_daemon_binary};

use std::time::Duration;

pub(super) const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const DEFAULT_STOP_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const DROP_STOP_TIMEOUT: Duration = Duration::from_secs(1);
pub(super) const READY_POLL_INTERVAL: Duration = Duration::from_millis(25);
pub(super) const SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(20);
