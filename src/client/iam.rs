use super::{RequestOpts, RequestTelemetry, StrataBoxClient};
use crate::constants::{
    DEFAULT_CREATE_TIMEOUT, ROUTE_IAM_PROJECTS, ROUTE_IAM_TOKENS, ROUTE_PLACEMENT_SELECT,
    ROUTE_SNAPSHOTS, ROUTE_WATCHER_FLEET, ROUTE_WATCHER_REGISTER_EDGE,
};
use crate::encoding::encode_path_segment;
use crate::error::{Result, StrataBoxError};
use crate::models::{
    CloneSnapshotRequest, CreateProjectRequest, CreateProjectResponse, CreateSnapshotRequest,
    CreateSnapshotResponse, DeleteSnapshotResponse, FleetSnapshot, IssueTokenRequest,
    IssueTokenResponse, ListSnapshotsResponse, PlacementSelectRequest, PlacementSelectResponse,
    Project, ProjectQuotas, RegisterEdgeRequest, RegisterEdgeResponse, SnapshotInfo,
    UpdateProjectQuotasRequest, WireSandboxInfo,
};
use crate::sandbox::Sandbox;
use reqwest::Method;
use std::time::Duration;

impl StrataBoxClient {
    /// Capture a reusable VM snapshot template from `sandbox_id` (`POST /v1/sandboxes/{id}/snapshots`).
    pub async fn create_snapshot(
        &self,
        sandbox_id: &str,
        req: &CreateSnapshotRequest,
    ) -> Result<CreateSnapshotResponse> {
        self.create_snapshot_with_timeout(sandbox_id, req, DEFAULT_CREATE_TIMEOUT)
            .await
    }

    /// Capture a reusable VM snapshot template from `sandbox_id` with an explicit timeout.
    pub async fn create_snapshot_with_timeout(
        &self,
        sandbox_id: &str,
        req: &CreateSnapshotRequest,
        timeout: Duration,
    ) -> Result<CreateSnapshotResponse> {
        let trimmed = sandbox_id.trim();
        if trimmed.is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "sandbox_id must not be empty",
            ));
        }
        let path = format!("/v1/sandboxes/{}/snapshots", encode_path_segment(trimmed));
        self.request_json(
            Method::POST,
            &path,
            None,
            Some(req),
            RequestOpts {
                timeout: Some(timeout),
                add_timeout_grace: true,
                ..RequestOpts::default()
            },
        )
        .await
    }

    /// List reusable VM snapshots across healthy edges (`GET /v1/snapshots`).
    pub async fn list_snapshots(&self) -> Result<Vec<SnapshotInfo>> {
        let resp: ListSnapshotsResponse = self
            .request_no_body(Method::GET, ROUTE_SNAPSHOTS, None, RequestOpts::default())
            .await?;
        Ok(resp.snapshots)
    }

    /// Fetch metadata for a single VM snapshot (`GET /v1/snapshots/{snapshot_id}`).
    pub async fn get_snapshot(&self, snapshot_id: &str) -> Result<SnapshotInfo> {
        let trimmed = snapshot_id.trim();
        if trimmed.is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "snapshot_id must not be empty",
            ));
        }
        let path = format!("/v1/snapshots/{}", encode_path_segment(trimmed));
        self.request_no_body(Method::GET, &path, None, RequestOpts::default())
            .await
    }

    /// Delete a VM snapshot template (`DELETE /v1/snapshots/{snapshot_id}`).
    pub async fn delete_snapshot(&self, snapshot_id: &str) -> Result<DeleteSnapshotResponse> {
        let trimmed = snapshot_id.trim();
        if trimmed.is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "snapshot_id must not be empty",
            ));
        }
        let path = format!("/v1/snapshots/{}", encode_path_segment(trimmed));
        self.request_no_body(Method::DELETE, &path, None, RequestOpts::default())
            .await
    }

    /// Clone a running [`Sandbox`] from a VM snapshot (`POST /v1/snapshots/{snapshot_id}/clone`).
    pub async fn clone_snapshot(
        &self,
        snapshot_id: &str,
        req: &CloneSnapshotRequest,
    ) -> Result<Sandbox> {
        self.clone_snapshot_with_timeout(snapshot_id, req, DEFAULT_CREATE_TIMEOUT)
            .await
    }

    /// Clone a running [`Sandbox`] from a VM snapshot with an explicit timeout.
    pub async fn clone_snapshot_with_timeout(
        &self,
        snapshot_id: &str,
        req: &CloneSnapshotRequest,
        timeout: Duration,
    ) -> Result<Sandbox> {
        let trimmed = snapshot_id.trim();
        if trimmed.is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "snapshot_id must not be empty",
            ));
        }
        let path = format!("/v1/snapshots/{}/clone", encode_path_segment(trimmed));
        let (mut wire, meta): (WireSandboxInfo, RequestTelemetry) = self
            .request_json_with_meta(
                Method::POST,
                &path,
                None,
                Some(req),
                RequestOpts {
                    timeout: Some(timeout),
                    add_timeout_grace: true,
                    ..RequestOpts::default()
                },
            )
            .await?;
        wire.apply_telemetry(meta.retry_count, meta.placement_retries);
        Sandbox::from_wire(self.clone(), wire)
    }

    /// Create a root or nested child IAM project (`POST /v1/iam/projects`).
    pub async fn create_project(
        &self,
        req: &CreateProjectRequest,
    ) -> Result<CreateProjectResponse> {
        self.request_json(
            Method::POST,
            ROUTE_IAM_PROJECTS,
            None,
            Some(req),
            RequestOpts::default(),
        )
        .await
    }

    /// Inspect an IAM project and its live usage (`GET /v1/iam/projects/{project_id}`).
    pub async fn get_project(&self, project_id: &str) -> Result<Project> {
        let path = format!("/v1/iam/projects/{}", encode_path_segment(project_id));
        self.request_no_body(Method::GET, &path, None, RequestOpts::default())
            .await
    }

    /// Update quotas on an IAM project (`PATCH /v1/iam/projects/{project_id}/quotas`).
    pub async fn update_project_quotas(
        &self,
        project_id: &str,
        quotas: ProjectQuotas,
    ) -> Result<Project> {
        let path = format!(
            "/v1/iam/projects/{}/quotas",
            encode_path_segment(project_id)
        );
        let req = UpdateProjectQuotasRequest { quotas };
        self.request_json(
            Method::PATCH,
            &path,
            None,
            Some(&req),
            RequestOpts::default(),
        )
        .await
    }

    /// Issue a scoped bearer token for a project (`POST /v1/iam/tokens`).
    pub async fn issue_token(&self, req: &IssueTokenRequest) -> Result<IssueTokenResponse> {
        self.request_json(
            Method::POST,
            ROUTE_IAM_TOKENS,
            None,
            Some(req),
            RequestOpts::default(),
        )
        .await
    }

    /// Fetch the current Watcher fleet snapshot (`GET /v1/watcher/fleet`).
    pub async fn get_fleet(&self) -> Result<FleetSnapshot> {
        self.request_no_body(
            Method::GET,
            ROUTE_WATCHER_FLEET,
            None,
            RequestOpts::default(),
        )
        .await
    }

    /// Register an edge node with Watcher (`POST /v1/watcher/edges/register`).
    pub async fn register_edge(&self, req: &RegisterEdgeRequest) -> Result<RegisterEdgeResponse> {
        self.request_json(
            Method::POST,
            ROUTE_WATCHER_REGISTER_EDGE,
            None,
            Some(req),
            RequestOpts::default(),
        )
        .await
    }

    /// Query the Placement Engine directly (`POST /v1/placement/select`).
    pub async fn select_placement(
        &self,
        req: &PlacementSelectRequest,
    ) -> Result<PlacementSelectResponse> {
        self.request_json(
            Method::POST,
            ROUTE_PLACEMENT_SELECT,
            None,
            Some(req),
            RequestOpts::default(),
        )
        .await
    }
}
