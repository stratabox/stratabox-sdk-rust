use super::Sandbox;
use crate::client::RequestOpts;
use crate::constants::{
    DEFAULT_EXEC_TIMEOUT, DEFAULT_FILE_READ_CHUNK_BYTES, DEFAULT_FILE_WRITE_CHUNK_BYTES,
};
use crate::error::{Result, StrataBoxError};
use crate::models::{
    FileDeleteRequest, FileDeleteResponse, FileListRequest, FileListResponse, FileReadRequest,
    FileReadResponse, FileStatRequest, FileStatResponse, FileWriteRequest, FileWriteResponse,
    ListModifiedFilesResponse, ModifiedFileEntry,
};
use reqwest::Method;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

impl Sandbox {
    /// Read raw bytes from `path` inside the sandbox (`POST /v1/sandboxes/{id}/files/read`).
    ///
    /// Automatically paginates via `offset` when files exceed `DEFAULT_FILE_READ_CHUNK_BYTES`
    /// (16 MiB) or the server responds with `truncated = true`.
    pub async fn read_file(&self, path: impl Into<String>) -> Result<Vec<u8>> {
        self.read_file_chunked(path, None, None, DEFAULT_FILE_READ_CHUNK_BYTES)
            .await
    }

    /// Read raw bytes from `path` with optional `offset`, `max_bytes`, and pagination `chunk_size`.
    pub async fn read_file_chunked(
        &self,
        path: impl Into<String>,
        offset: Option<u64>,
        max_bytes: Option<usize>,
        chunk_size: usize,
    ) -> Result<Vec<u8>> {
        if chunk_size == 0 {
            return Err(StrataBoxError::invalid_argument(
                "chunk_size must be a positive integer",
            ));
        }
        if max_bytes == Some(0) {
            return Ok(Vec::new());
        }

        let path = path.into();
        let mut cursor = offset.unwrap_or(0);
        let mut out = Vec::new();

        loop {
            let req_max = match max_bytes {
                Some(limit) => {
                    let remaining = limit.saturating_sub(out.len());
                    if remaining == 0 {
                        break;
                    }
                    remaining.min(chunk_size)
                }
                None => chunk_size,
            };

            let mut req = FileReadRequest::new(&path).with_max_bytes(req_max);
            if cursor > 0 || offset.is_some() {
                req = req.with_offset(cursor);
            }

            let resp = self.read_file_info(&req).await?;
            let chunk = resp.decode_bytes()?;
            let chunk_len = chunk.len();
            if chunk_len > 0 {
                out.extend_from_slice(&chunk);
                cursor = cursor.saturating_add(chunk_len as u64);
            }

            if let Some(limit) = max_bytes {
                if out.len() >= limit {
                    out.truncate(limit);
                    break;
                }
            }
            if !resp.truncated || chunk_len == 0 {
                break;
            }
        }

        Ok(out)
    }

    /// Read a UTF-8 text file from `path` inside the sandbox.
    pub async fn read_text(&self, path: impl Into<String>) -> Result<String> {
        let path = path.into();
        let bytes = self.read_file(&path).await?;
        String::from_utf8(bytes)
            .map_err(|e| StrataBoxError::internal(format!("file '{path}' is not valid UTF-8: {e}")))
    }

    /// Read a file with optional byte `offset` / `max_bytes`, returning the raw [`FileReadResponse`].
    pub async fn read_file_info(&self, req: &FileReadRequest) -> Result<FileReadResponse> {
        let route = self.sandbox_route("/files/read");
        let (resp, meta): (FileReadResponse, _) = self
            .client
            .request_json_with_meta(
                Method::POST,
                &route,
                None,
                Some(req),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_data_op_telemetry(meta);
        Ok(resp)
    }

    /// Write raw bytes or UTF-8 text to `path` inside the sandbox (`POST /v1/sandboxes/{id}/files/write`).
    ///
    /// Payloads larger than `DEFAULT_FILE_WRITE_CHUNK_BYTES` (16 MiB) are split into sequential
    /// chunks using `append = true` on subsequent chunks.
    pub async fn write_file(
        &self,
        path: impl Into<String>,
        data: impl AsRef<[u8]>,
    ) -> Result<FileWriteResponse> {
        self.write_file_with(path, data, None, true).await
    }

    /// Write a file inside the sandbox with explicit Unix `mode` and `create_dirs` control.
    pub async fn write_file_with(
        &self,
        path: impl Into<String>,
        data: impl AsRef<[u8]>,
        mode: Option<u32>,
        create_dirs: bool,
    ) -> Result<FileWriteResponse> {
        self.write_file_with_options(
            path,
            data,
            mode,
            create_dirs,
            false,
            DEFAULT_FILE_WRITE_CHUNK_BYTES,
            None,
        )
        .await
    }

    /// Write a file with explicit `mode`, `create_dirs`, `append`, `chunk_size`, and `timeout`.
    #[allow(clippy::too_many_arguments)]
    pub async fn write_file_with_options(
        &self,
        path: impl Into<String>,
        data: impl AsRef<[u8]>,
        mode: Option<u32>,
        create_dirs: bool,
        append: bool,
        chunk_size: usize,
        timeout: Option<Duration>,
    ) -> Result<FileWriteResponse> {
        if chunk_size == 0 {
            return Err(StrataBoxError::invalid_argument(
                "chunk_size must be a positive integer",
            ));
        }
        let path = path.into();
        let raw = data.as_ref();
        let route = self.sandbox_route("/files/write");

        if raw.len() <= chunk_size {
            let mut req = FileWriteRequest::from_bytes(&path, raw)
                .with_create_dirs(create_dirs)
                .with_append(append);
            if let Some(m) = mode {
                req = req.with_mode(m);
            }
            let (resp, meta): (FileWriteResponse, _) = self
                .client
                .request_json_with_meta(
                    Method::POST,
                    &route,
                    None,
                    Some(&req),
                    RequestOpts {
                        timeout,
                        add_timeout_grace: timeout.is_some(),
                        default_edge_id: Some(&self.edge_id),
                        ..RequestOpts::default()
                    },
                )
                .await?;
            self.note_data_op_telemetry(meta);
            return Ok(resp);
        }

        let mut total_written: u64 = 0;
        let mut last_path = path.clone();
        for (idx, chunk) in raw.chunks(chunk_size).enumerate() {
            let mut req = FileWriteRequest::from_bytes(&path, chunk)
                .with_create_dirs(create_dirs)
                .with_append(if idx == 0 { append } else { true });
            if let Some(m) = mode {
                req = req.with_mode(m);
            }
            let (resp, meta): (FileWriteResponse, _) = self
                .client
                .request_json_with_meta(
                    Method::POST,
                    &route,
                    None,
                    Some(&req),
                    RequestOpts {
                        timeout,
                        add_timeout_grace: timeout.is_some(),
                        default_edge_id: Some(&self.edge_id),
                        ..RequestOpts::default()
                    },
                )
                .await?;
            self.note_data_op_telemetry(meta);
            last_path = resp.path;
            total_written = total_written.saturating_add(resp.bytes_written);
        }

        Ok(FileWriteResponse {
            path: last_path,
            bytes_written: total_written,
        })
    }

    /// Stream a local file from disk into `remote_path` inside the sandbox in `chunk_size` slices.
    pub async fn upload_file_path(
        &self,
        local_path: impl AsRef<Path>,
        remote_path: impl Into<String>,
        mode: Option<u32>,
        create_dirs: bool,
        chunk_size: usize,
    ) -> Result<FileWriteResponse> {
        if chunk_size == 0 {
            return Err(StrataBoxError::invalid_argument(
                "chunk_size must be a positive integer",
            ));
        }
        let src = local_path.as_ref();
        let mut file = tokio::fs::File::open(src).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                StrataBoxError::not_found(format!("local file does not exist: {}", src.display()))
            } else {
                StrataBoxError::internal(format!("failed opening '{}': {e}", src.display()))
            }
        })?;

        let remote_path = remote_path.into();
        let mut buf = vec![0u8; chunk_size];
        let mut total_written: u64 = 0;
        let mut last_path = remote_path.clone();
        let mut chunk_index: usize = 0;

        loop {
            let mut filled = 0usize;
            while filled < chunk_size {
                let n = file.read(&mut buf[filled..]).await.map_err(|e| {
                    StrataBoxError::internal(format!("failed reading '{}': {e}", src.display()))
                })?;
                if n == 0 {
                    break;
                }
                filled += n;
            }

            if filled == 0 {
                if chunk_index == 0 {
                    let res = self
                        .write_file_with_options(
                            &remote_path,
                            &[],
                            mode,
                            create_dirs,
                            false,
                            chunk_size,
                            None,
                        )
                        .await?;
                    last_path = res.path;
                    total_written = total_written.saturating_add(res.bytes_written);
                }
                break;
            }

            let res = self
                .write_file_with_options(
                    &remote_path,
                    &buf[..filled],
                    mode,
                    create_dirs,
                    chunk_index > 0,
                    chunk_size,
                    None,
                )
                .await?;
            last_path = res.path;
            total_written = total_written.saturating_add(res.bytes_written);
            chunk_index += 1;
        }

        Ok(FileWriteResponse {
            path: last_path,
            bytes_written: total_written,
        })
    }

    /// Stream `remote_path` from the sandbox directly to `local_path` in `chunk_size` slices.
    pub async fn download_file_path(
        &self,
        remote_path: impl Into<String>,
        local_path: impl AsRef<Path>,
        chunk_size: usize,
    ) -> Result<u64> {
        if chunk_size == 0 {
            return Err(StrataBoxError::invalid_argument(
                "chunk_size must be a positive integer",
            ));
        }
        let remote_path = remote_path.into();
        let first = self
            .read_file_info(&FileReadRequest::new(&remote_path).with_max_bytes(chunk_size))
            .await?;

        let dst = local_path.as_ref();
        if let Some(parent) = dst.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await.map_err(|e| {
                    StrataBoxError::internal(format!(
                        "failed creating destination directory '{}': {e}",
                        parent.display()
                    ))
                })?;
            }
        }
        let mut file = tokio::fs::File::create(dst).await.map_err(|e| {
            StrataBoxError::internal(format!("failed creating '{}': {e}", dst.display()))
        })?;

        let mut total_bytes: u64 = 0;
        let mut cursor: u64 = 0;
        let mut resp = first;

        loop {
            let chunk = resp.decode_bytes()?;
            let chunk_len = chunk.len();
            if chunk_len > 0 {
                file.write_all(&chunk).await.map_err(|e| {
                    StrataBoxError::internal(format!("failed writing '{}': {e}", dst.display()))
                })?;
                total_bytes = total_bytes.saturating_add(chunk_len as u64);
                cursor = cursor.saturating_add(chunk_len as u64);
            }
            if !resp.truncated || chunk_len == 0 {
                break;
            }
            resp = self
                .read_file_info(
                    &FileReadRequest::new(&remote_path)
                        .with_offset(cursor)
                        .with_max_bytes(chunk_size),
                )
                .await?;
        }

        file.flush().await.map_err(|e| {
            StrataBoxError::internal(format!("failed flushing '{}': {e}", dst.display()))
        })?;

        Ok(total_bytes)
    }

    /// List directory entries at `path` inside the sandbox (`POST /v1/sandboxes/{id}/files/list`).
    pub async fn list_files(&self, path: impl Into<String>) -> Result<FileListResponse> {
        let route = self.sandbox_route("/files/list");
        let req = FileListRequest { path: path.into() };
        let (resp, meta): (FileListResponse, _) = self
            .client
            .request_json_with_meta(
                Method::POST,
                &route,
                None,
                Some(&req),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_data_op_telemetry(meta);
        Ok(resp)
    }

    /// Stat `path` inside the sandbox (`POST /v1/sandboxes/{id}/files/stat`).
    pub async fn stat_file(&self, path: impl Into<String>) -> Result<FileStatResponse> {
        let route = self.sandbox_route("/files/stat");
        let req = FileStatRequest { path: path.into() };
        let (resp, meta): (FileStatResponse, _) = self
            .client
            .request_json_with_meta(
                Method::POST,
                &route,
                None,
                Some(&req),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_data_op_telemetry(meta);
        Ok(resp)
    }

    /// Delete a file or directory inside the sandbox (`POST /v1/sandboxes/{id}/files/delete`).
    pub async fn delete_file(
        &self,
        path: impl Into<String>,
        recursive: bool,
    ) -> Result<FileDeleteResponse> {
        let route = self.sandbox_route("/files/delete");
        let req = FileDeleteRequest {
            path: path.into(),
            recursive,
        };
        let (resp, meta): (FileDeleteResponse, _) = self
            .client
            .request_json_with_meta(
                Method::POST,
                &route,
                None,
                Some(&req),
                RequestOpts {
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_data_op_telemetry(meta);
        Ok(resp)
    }

    /// List files added, modified, or deleted in the sandbox upperdir (`GET /v1/sandboxes/{id}/diff_files`).
    pub async fn list_modified_files(&self) -> Result<Vec<ModifiedFileEntry>> {
        let route = self.sandbox_route("/diff_files");
        let (resp, meta): (ListModifiedFilesResponse, _) = self
            .client
            .request_no_body_with_meta(
                Method::GET,
                &route,
                None,
                RequestOpts {
                    timeout: Some(DEFAULT_EXEC_TIMEOUT),
                    add_timeout_grace: true,
                    default_edge_id: Some(&self.edge_id),
                    ..RequestOpts::default()
                },
            )
            .await?;
        self.note_data_op_telemetry(meta);
        Ok(resp.files)
    }
}
