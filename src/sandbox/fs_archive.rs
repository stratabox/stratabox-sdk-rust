use super::Sandbox;
use crate::archive::{pack_dir_to_tar_gz, safe_extract_tar_bytes};
use crate::client::RequestOpts;
use crate::constants::DEFAULT_EXEC_TIMEOUT;
use crate::encoding::encode_b64;
use crate::error::{Result, StrataBoxError};
use crate::models::{
    BatchFileWriteRequest, BatchFileWriteResponse, DownloadTarRequest, DownloadTarResponse,
    FileWriteRequest,
};
use reqwest::Method;
use std::path::Path;
use std::time::Duration;

impl Sandbox {
    /// Write multiple files in a single HTTP request (`POST /v1/sandboxes/{id}/files/batch_write`).
    pub async fn write_files<I, P, D>(&self, files: I) -> Result<BatchFileWriteResponse>
    where
        I: IntoIterator<Item = (P, D)>,
        P: Into<String>,
        D: AsRef<[u8]>,
    {
        self.write_files_with(files, None, true, DEFAULT_EXEC_TIMEOUT)
            .await
    }

    /// Batch-write multiple files with explicit Unix `mode`, `create_dirs`, and `timeout`.
    pub async fn write_files_with<I, P, D>(
        &self,
        files: I,
        mode: Option<u32>,
        create_dirs: bool,
        timeout: Duration,
    ) -> Result<BatchFileWriteResponse>
    where
        I: IntoIterator<Item = (P, D)>,
        P: Into<String>,
        D: AsRef<[u8]>,
    {
        let entries: Vec<FileWriteRequest> = files
            .into_iter()
            .map(|(p, d)| {
                let mut entry =
                    FileWriteRequest::from_bytes(p, d.as_ref()).with_create_dirs(create_dirs);
                if let Some(m) = mode {
                    entry = entry.with_mode(m);
                }
                entry
            })
            .collect();
        let req = BatchFileWriteRequest {
            files: entries,
            tar_b64: None,
            dest_dir: None,
        };
        let route = self.sandbox_route("/files/batch_write");
        let (resp, meta): (BatchFileWriteResponse, _) = self
            .client
            .request_json_with_meta(
                Method::POST,
                &route,
                None,
                Some(&req),
                RequestOpts {
                    timeout: Some(timeout),
                    add_timeout_grace: true,
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_data_op_telemetry(meta);
        Ok(resp)
    }

    /// Upload raw `.tar` / `.tar.gz` bytes and unpack them into `dest_dir` inside the sandbox.
    pub async fn upload_tar_bytes(
        &self,
        tar_bytes: &[u8],
        dest_dir: impl Into<String>,
    ) -> Result<BatchFileWriteResponse> {
        self.upload_tar_bytes_with_timeout(tar_bytes, dest_dir, DEFAULT_EXEC_TIMEOUT)
            .await
    }

    /// Upload raw `.tar` / `.tar.gz` bytes into `dest_dir` with an explicit timeout.
    pub async fn upload_tar_bytes_with_timeout(
        &self,
        tar_bytes: &[u8],
        dest_dir: impl Into<String>,
        timeout: Duration,
    ) -> Result<BatchFileWriteResponse> {
        let req = BatchFileWriteRequest {
            files: Vec::new(),
            tar_b64: Some(encode_b64(tar_bytes)),
            dest_dir: Some(dest_dir.into()),
        };
        let route = self.sandbox_route("/files/batch_write");
        let (resp, meta): (BatchFileWriteResponse, _) = self
            .client
            .request_json_with_meta(
                Method::POST,
                &route,
                None,
                Some(&req),
                RequestOpts {
                    timeout: Some(timeout),
                    add_timeout_grace: true,
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_data_op_telemetry(meta);
        Ok(resp)
    }

    /// Pack a local directory as `.tar.gz` and unpack it into `dest_dir` inside the sandbox.
    pub async fn upload_dir(
        &self,
        local_dir: impl AsRef<Path>,
        dest_dir: impl Into<String>,
    ) -> Result<BatchFileWriteResponse> {
        let dir_path = local_dir.as_ref().to_path_buf();
        let archive = tokio::task::spawn_blocking(move || pack_dir_to_tar_gz(&dir_path))
            .await
            .map_err(|e| {
                StrataBoxError::internal(format!("failed packing upload directory: {e}"))
            })??;
        self.upload_tar_bytes(&archive, dest_dir).await
    }

    /// Download `source_dir` from the sandbox returning [`DownloadTarResponse`]
    /// (`POST /v1/sandboxes/{id}/files/download_tar`).
    pub async fn download_tar_info(
        &self,
        source_dir: impl Into<String>,
        timeout: Duration,
    ) -> Result<DownloadTarResponse> {
        let source_dir = source_dir.into();
        if source_dir.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "source_dir must not be empty",
            ));
        }
        let route = self.sandbox_route("/files/download_tar");
        let req = DownloadTarRequest { source_dir };
        let (resp, meta): (DownloadTarResponse, _) = self
            .client
            .request_json_with_meta(
                Method::POST,
                &route,
                None,
                Some(&req),
                RequestOpts {
                    timeout: Some(timeout),
                    add_timeout_grace: true,
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_data_op_telemetry(meta);
        Ok(resp)
    }

    /// Download `source_dir` from the sandbox as raw `.tar.gz` archive bytes.
    pub async fn download_tar(&self, source_dir: impl Into<String>) -> Result<Vec<u8>> {
        self.download_tar_with_timeout(source_dir, DEFAULT_EXEC_TIMEOUT)
            .await
    }

    /// Download `source_dir` from the sandbox as raw `.tar.gz` archive bytes with an explicit timeout.
    pub async fn download_tar_with_timeout(
        &self,
        source_dir: impl Into<String>,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let resp = self.download_tar_info(source_dir, timeout).await?;
        resp.decode_tar()
    }

    /// Download `source_dir` from the sandbox and safely extract it into `dest_dir`,
    /// rejecting path traversal, symlink/hardlink escapes, and special device entries.
    pub async fn download_dir(
        &self,
        source_dir: impl Into<String>,
        dest_dir: impl AsRef<Path>,
    ) -> Result<Vec<u8>> {
        self.download_dir_with_timeout(source_dir, dest_dir, DEFAULT_EXEC_TIMEOUT)
            .await
    }

    /// Download `source_dir` and safely extract it into `dest_dir` with an explicit timeout.
    pub async fn download_dir_with_timeout(
        &self,
        source_dir: impl Into<String>,
        dest_dir: impl AsRef<Path>,
        timeout: Duration,
    ) -> Result<Vec<u8>> {
        let raw = self.download_tar_with_timeout(source_dir, timeout).await?;
        let dest = dest_dir.as_ref().to_path_buf();
        let raw_for_extract = raw.clone();
        tokio::task::spawn_blocking(move || safe_extract_tar_bytes(&raw_for_extract, &dest))
            .await
            .map_err(|e| {
                StrataBoxError::internal(format!("failed extracting downloaded archive: {e}"))
            })??;
        Ok(raw)
    }
}
