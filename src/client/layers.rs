use super::{RequestOpts, StrataBoxClient};
use crate::archive::{pack_dir_to_tar_gz, resolve_archive_source, ArchiveSource};
use crate::constants::{
    DEFAULT_CREATE_TIMEOUT, DEFAULT_LAYER_UPLOAD_TIMEOUT, DEFAULT_TIMEOUT_GRACE, ROUTE_LAYERS,
    ROUTE_LAYERS_IMPORT_OCI, ROUTE_LAYERS_UPLOAD,
};
use crate::encoding::encode_layer_id_path;
use crate::error::{Result, StrataBoxError};
use crate::models::{
    DeleteLayerResponse, ImportOciLayerRequest, LayerInfo, LayerKind, LayerUploadFormat,
    ListLayersResponse, UploadLayerRequest,
};
use bytes::Bytes;
use futures_core::Stream;
use reqwest::header;
use reqwest::Method;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl StrataBoxClient {
    /// List immutable layers across healthy edges (`GET /v1/layers`).
    pub async fn list_layers(
        &self,
        kind: Option<LayerKind>,
        prefix: Option<&str>,
    ) -> Result<Vec<LayerInfo>> {
        let mut query: Vec<(String, String)> = Vec::new();
        if let Some(k) = kind {
            query.push(("kind".to_string(), k.as_str().to_string()));
        }
        if let Some(p) = prefix {
            query.push(("prefix".to_string(), p.to_string()));
        }
        let resp: ListLayersResponse = self
            .request_no_body(
                Method::GET,
                ROUTE_LAYERS,
                Some(&query),
                RequestOpts::default(),
            )
            .await?;
        Ok(resp.layers)
    }

    /// Fetch metadata for a single immutable layer (`GET /v1/layers/{*id}`).
    pub async fn get_layer(&self, layer_id: &str) -> Result<LayerInfo> {
        let path = format!("/v1/layers/{}", encode_layer_id_path(layer_id)?);
        self.request_no_body(Method::GET, &path, None, RequestOpts::default())
            .await
    }

    /// Check whether an immutable layer exists (`HEAD /v1/layers/{*id}`).
    ///
    /// Returns `Ok(true)` on `2xx`, `Ok(false)` on `404 NOT_FOUND`, and propagates other errors.
    pub async fn layer_exists(&self, layer_id: &str) -> Result<bool> {
        let path = format!("/v1/layers/{}", encode_layer_id_path(layer_id)?);
        match self
            .send_raw(Method::HEAD, &path, None, None, RequestOpts::default())
            .await
        {
            Ok(_) => Ok(true),
            Err(StrataBoxError::NotFound { .. }) => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Delete an immutable layer across healthy edges (`DELETE /v1/layers/{*id}`).
    pub async fn delete_layer(&self, layer_id: &str) -> Result<DeleteLayerResponse> {
        let path = format!("/v1/layers/{}", encode_layer_id_path(layer_id)?);
        self.request_no_body(Method::DELETE, &path, None, RequestOpts::default())
            .await
    }

    /// Pack a local directory as `.tar.gz` and upload it as an immutable layer (`POST /v1/layers`).
    pub async fn upload_layer_dir(
        &self,
        layer_id: &str,
        dir: impl AsRef<Path>,
        kind: LayerKind,
        overwrite: bool,
    ) -> Result<LayerInfo> {
        if layer_id.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "layer_id must not be empty",
            ));
        }
        let dir_path = dir.as_ref().to_path_buf();
        let archive_bytes = tokio::task::spawn_blocking(move || pack_dir_to_tar_gz(&dir_path))
            .await
            .map_err(|e| {
                StrataBoxError::internal(format!("failed packing layer directory: {e}"))
            })??;
        self.upload_layer_bytes(
            layer_id,
            &archive_bytes,
            kind,
            overwrite,
            DEFAULT_CREATE_TIMEOUT,
        )
        .await
    }

    /// Upload archive bytes or a local archive/directory path as an immutable layer (`POST /v1/layers`).
    pub async fn upload_layer_archive(
        &self,
        layer_id: &str,
        source: impl Into<ArchiveSource>,
        kind: LayerKind,
        overwrite: bool,
    ) -> Result<LayerInfo> {
        self.upload_layer_archive_with_timeout(
            layer_id,
            source,
            kind,
            overwrite,
            DEFAULT_CREATE_TIMEOUT,
        )
        .await
    }

    /// Upload archive bytes or a local path as an immutable layer with an explicit timeout.
    pub async fn upload_layer_archive_with_timeout(
        &self,
        layer_id: &str,
        source: impl Into<ArchiveSource>,
        kind: LayerKind,
        overwrite: bool,
        timeout: Duration,
    ) -> Result<LayerInfo> {
        if layer_id.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "layer_id must not be empty",
            ));
        }
        let source = source.into();
        let archive_bytes = tokio::task::spawn_blocking(move || resolve_archive_source(source))
            .await
            .map_err(|e| {
                StrataBoxError::internal(format!("failed loading layer archive: {e}"))
            })??;
        self.upload_layer_bytes(layer_id, &archive_bytes, kind, overwrite, timeout)
            .await
    }

    async fn upload_layer_bytes(
        &self,
        layer_id: &str,
        archive_bytes: &[u8],
        kind: LayerKind,
        overwrite: bool,
        timeout: Duration,
    ) -> Result<LayerInfo> {
        let req = UploadLayerRequest::from_bytes(layer_id, kind, archive_bytes, overwrite);
        self.request_json(
            Method::POST,
            ROUTE_LAYERS,
            None,
            Some(&req),
            RequestOpts {
                timeout: Some(timeout),
                add_timeout_grace: true,
                ..RequestOpts::default()
            },
        )
        .await
    }

    /// Import an OCI image (`docker:<ref>`, local OCI layout dir, or tarball on edge host)
    /// as an immutable base layer (`POST /v1/layers/import_oci`).
    pub async fn import_oci_layer(&self, req: &ImportOciLayerRequest) -> Result<LayerInfo> {
        self.import_oci_layer_with_timeout(req, DEFAULT_LAYER_UPLOAD_TIMEOUT)
            .await
    }

    /// Import an OCI image as an immutable base layer with an explicit timeout.
    pub async fn import_oci_layer_with_timeout(
        &self,
        req: &ImportOciLayerRequest,
        timeout: Duration,
    ) -> Result<LayerInfo> {
        if req.layer_id.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "layer_id must not be empty",
            ));
        }
        if req.source.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument("source must not be empty"));
        }
        self.request_json(
            Method::POST,
            ROUTE_LAYERS_IMPORT_OCI,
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

    /// Stream an async byte stream directly to `POST /v1/layers/upload` without buffering in RAM.
    ///
    /// Live streams cannot be replayed, so client-side retries are disabled (`max_retries = 0`).
    /// For local files on disk, prefer [`StrataBoxClient::upload_layer_file`], which reopens the
    /// file on transient `429`/`503` retries.
    pub async fn upload_layer_stream<S, B, E>(
        &self,
        layer_id: &str,
        stream: S,
        kind: LayerKind,
        format: LayerUploadFormat,
        overwrite: bool,
    ) -> Result<LayerInfo>
    where
        S: Stream<Item = std::result::Result<B, E>> + Send + 'static,
        Bytes: From<B>,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        self.upload_layer_stream_with_timeout(
            layer_id,
            stream,
            kind,
            format,
            overwrite,
            DEFAULT_LAYER_UPLOAD_TIMEOUT,
        )
        .await
    }

    /// Stream an async byte stream directly to `POST /v1/layers/upload` with an explicit timeout.
    pub async fn upload_layer_stream_with_timeout<S, B, E>(
        &self,
        layer_id: &str,
        stream: S,
        kind: LayerKind,
        format: LayerUploadFormat,
        overwrite: bool,
        timeout: Duration,
    ) -> Result<LayerInfo>
    where
        S: Stream<Item = std::result::Result<B, E>> + Send + 'static,
        Bytes: From<B>,
        E: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        if layer_id.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "layer_id must not be empty",
            ));
        }
        let query = vec![
            ("layer_id".to_string(), layer_id.to_string()),
            ("kind".to_string(), kind.as_str().to_string()),
            ("format".to_string(), format.as_str().to_string()),
            (
                "overwrite".to_string(),
                if overwrite { "true" } else { "false" }.to_string(),
            ),
        ];
        let body = reqwest::Body::wrap_stream(stream);
        self.send_streaming_upload(ROUTE_LAYERS_UPLOAD, &query, body, timeout, 0)
            .await
    }

    /// Stream a local `.tar`/`.tar.gz` archive file from disk to `POST /v1/layers/upload`,
    /// reopening the file on transient `429`/`503` retries.
    pub async fn upload_layer_file(
        &self,
        layer_id: &str,
        source_path: impl AsRef<Path>,
        kind: LayerKind,
        format: LayerUploadFormat,
        overwrite: bool,
    ) -> Result<LayerInfo> {
        self.upload_layer_file_with_timeout(
            layer_id,
            source_path,
            kind,
            format,
            overwrite,
            DEFAULT_LAYER_UPLOAD_TIMEOUT,
        )
        .await
    }

    /// Stream a local archive file from disk to `POST /v1/layers/upload` with an explicit timeout.
    pub async fn upload_layer_file_with_timeout(
        &self,
        layer_id: &str,
        source_path: impl AsRef<Path>,
        kind: LayerKind,
        format: LayerUploadFormat,
        overwrite: bool,
        timeout: Duration,
    ) -> Result<LayerInfo> {
        if layer_id.trim().is_empty() {
            return Err(StrataBoxError::invalid_argument(
                "layer_id must not be empty",
            ));
        }
        let src = source_path.as_ref();
        let meta = tokio::fs::metadata(src).await.map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                StrataBoxError::not_found(format!(
                    "layer archive does not exist: {}",
                    src.display()
                ))
            } else {
                StrataBoxError::internal(format!(
                    "failed inspecting layer archive '{}': {e}",
                    src.display()
                ))
            }
        })?;
        if !meta.is_file() {
            return Err(StrataBoxError::invalid_argument(format!(
                "source_path must be a file, got {}",
                src.display()
            )));
        }

        let query = vec![
            ("layer_id".to_string(), layer_id.to_string()),
            ("kind".to_string(), kind.as_str().to_string()),
            ("format".to_string(), format.as_str().to_string()),
            (
                "overwrite".to_string(),
                if overwrite { "true" } else { "false" }.to_string(),
            ),
        ];

        let max_retries = self.inner.max_retries;
        let url = self.url(ROUTE_LAYERS_UPLOAD);
        let effective_timeout = timeout.saturating_add(DEFAULT_TIMEOUT_GRACE);

        for attempt in 0..=max_retries {
            let file = tokio::fs::File::open(src).await.map_err(|e| {
                StrataBoxError::internal(format!(
                    "failed opening layer archive '{}': {e}",
                    src.display()
                ))
            })?;
            let retry_count = attempt.min(u32::MAX as usize) as u32;
            let mut req = self
                .inner
                .http
                .post(&url)
                .query(&query)
                .header(header::ACCEPT, "application/json")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .timeout(effective_timeout)
                .body(reqwest::Body::from(file));
            if let Some(ref auth) = self.inner.auth_header {
                req = req.header(header::AUTHORIZATION, auth.clone());
            }

            let resp = match req.send().await {
                Ok(r) => r,
                Err(err) => {
                    self.inner
                        .last_retry_count
                        .store(retry_count, Ordering::Relaxed);
                    if err.is_timeout() {
                        return Err(StrataBoxError::transport_timeout(
                            format!("POST {ROUTE_LAYERS_UPLOAD} timed out: {err}"),
                            None,
                            Some(Box::new(err)),
                        ));
                    }
                    return Err(StrataBoxError::transport(
                        format!("POST {ROUTE_LAYERS_UPLOAD} transport error: {err}"),
                        None,
                        Some(Box::new(err)),
                    ));
                }
            };

            let status = resp.status().as_u16();
            let retry_after = resp
                .headers()
                .get(header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);

            if self.inner.retry_statuses.contains(&status) && attempt < max_retries {
                let delay = self.compute_backoff_delay(attempt, retry_after.as_deref());
                drop(resp);
                tokio::time::sleep(delay).await;
                continue;
            }

            self.inner
                .last_retry_count
                .store(retry_count, Ordering::Relaxed);

            let bytes = match resp.bytes().await {
                Ok(b) => b.to_vec(),
                Err(err) => {
                    if err.is_timeout() {
                        return Err(StrataBoxError::transport_timeout(
                            format!("POST {ROUTE_LAYERS_UPLOAD} timed out reading body: {err}"),
                            None,
                            Some(Box::new(err)),
                        ));
                    }
                    return Err(StrataBoxError::transport(
                        format!("POST {ROUTE_LAYERS_UPLOAD} error reading response body: {err}"),
                        None,
                        Some(Box::new(err)),
                    ));
                }
            };

            if status >= 400 {
                return Err(StrataBoxError::from_wire(status, &bytes, None));
            }
            return serde_json::from_slice(&bytes).map_err(|e| {
                StrataBoxError::internal(format!(
                    "failed decoding JSON response from {ROUTE_LAYERS_UPLOAD}: {e}"
                ))
            });
        }

        Err(StrataBoxError::internal(format!(
            "POST {ROUTE_LAYERS_UPLOAD} exhausted retry loop unexpectedly"
        )))
    }

    async fn send_streaming_upload(
        &self,
        path: &str,
        query: &[(String, String)],
        body: reqwest::Body,
        timeout: Duration,
        retry_count: u32,
    ) -> Result<LayerInfo> {
        let url = self.url(path);
        let effective_timeout = timeout.saturating_add(DEFAULT_TIMEOUT_GRACE);
        let mut req = self
            .inner
            .http
            .post(&url)
            .query(query)
            .header(header::ACCEPT, "application/json")
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .timeout(effective_timeout)
            .body(body);
        if let Some(ref auth) = self.inner.auth_header {
            req = req.header(header::AUTHORIZATION, auth.clone());
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(err) => {
                self.inner
                    .last_retry_count
                    .store(retry_count, Ordering::Relaxed);
                if err.is_timeout() {
                    return Err(StrataBoxError::transport_timeout(
                        format!("POST {path} timed out: {err}"),
                        None,
                        Some(Box::new(err)),
                    ));
                }
                return Err(StrataBoxError::transport(
                    format!("POST {path} transport error: {err}"),
                    None,
                    Some(Box::new(err)),
                ));
            }
        };

        let status = resp.status().as_u16();
        self.inner
            .last_retry_count
            .store(retry_count, Ordering::Relaxed);

        let bytes = match resp.bytes().await {
            Ok(b) => b.to_vec(),
            Err(err) => {
                if err.is_timeout() {
                    return Err(StrataBoxError::transport_timeout(
                        format!("POST {path} timed out reading body: {err}"),
                        None,
                        Some(Box::new(err)),
                    ));
                }
                return Err(StrataBoxError::transport(
                    format!("POST {path} error reading response body: {err}"),
                    None,
                    Some(Box::new(err)),
                ));
            }
        };

        if status >= 400 {
            return Err(StrataBoxError::from_wire(status, &bytes, None));
        }

        serde_json::from_slice(&bytes).map_err(|e| {
            StrataBoxError::internal(format!("failed decoding JSON response from {path}: {e}"))
        })
    }
}
