use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use agam_core::{AgamError, Result};
use futures::StreamExt;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_LENGTH, RANGE};
use sha2::{Digest, Sha256};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::{DownloadProgress, ModelCatalog, ModelSpec, ModelStatus};

/// Cooperative cancellation handle for in-flight model downloads.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

/// Manages local model files, integrity checks, and resumable atomic downloads.
#[derive(Clone)]
pub struct ModelManager {
    models_dir: PathBuf,
    catalog: ModelCatalog,
    client: reqwest::Client,
}

impl ModelManager {
    pub fn new(models_dir: PathBuf, catalog: ModelCatalog) -> Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(15))
            .user_agent("agam-models/0.1")
            .build()
            .map_err(|e| AgamError::Model(format!("failed to build HTTP client: {e}")))?;
        Ok(Self {
            models_dir,
            catalog,
            client,
        })
    }

    pub fn with_client(
        models_dir: PathBuf,
        catalog: ModelCatalog,
        client: reqwest::Client,
    ) -> Self {
        Self {
            models_dir,
            catalog,
            client,
        }
    }

    pub fn models_dir(&self) -> &Path {
        &self.models_dir
    }

    pub fn catalog(&self) -> &ModelCatalog {
        &self.catalog
    }

    /// Final filesystem path for a model artifact.
    pub fn model_path(&self, spec: &ModelSpec) -> PathBuf {
        let name = if !spec.filename.is_empty() {
            spec.filename.as_str()
        } else {
            spec.download_url
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or(&spec.id)
        };
        self.models_dir.join(&spec.id).join(name)
    }

    /// Partial download path used prior to atomic rename.
    pub fn part_path(&self, spec: &ModelSpec) -> PathBuf {
        let final_path = self.model_path(spec);
        let mut os = final_path.into_os_string();
        os.push(".part");
        PathBuf::from(os)
    }

    /// Check local installation status for a model ID.
    pub async fn status(&self, model_id: &str) -> Result<ModelStatus> {
        let spec = self.lookup(model_id)?;
        self.status_for_spec(spec).await
    }

    /// Check status for every model in the catalog.
    pub async fn list_statuses(&self) -> Result<Vec<(ModelSpec, ModelStatus)>> {
        let mut out = Vec::with_capacity(self.catalog.all().len());
        for spec in self.catalog.all() {
            let st = self.status_for_spec(spec).await?;
            out.push((spec.clone(), st));
        }
        Ok(out)
    }

    async fn status_for_spec(&self, spec: &ModelSpec) -> Result<ModelStatus> {
        let final_path = self.model_path(spec);
        let part_path = self.part_path(spec);

        if final_path.exists() {
            let meta = fs::metadata(&final_path).await?;
            if meta.is_file() {
                if !spec.sha256.trim().is_empty() {
                    let actual = compute_sha256(&final_path).await?;
                    let expected = spec.sha256.trim().to_ascii_lowercase();
                    if actual != expected {
                        return Ok(ModelStatus::Corrupt {
                            reason: format!("sha256 mismatch: expected {expected}, got {actual}"),
                        });
                    }
                }
                return Ok(ModelStatus::Installed {
                    path: final_path.display().to_string(),
                    size_bytes: meta.len(),
                });
            }
        }

        if part_path.exists() {
            let meta = fs::metadata(&part_path).await?;
            return Ok(ModelStatus::Downloading {
                downloaded: meta.len(),
                total: (spec.size_bytes > 0).then_some(spec.size_bytes),
            });
        }

        Ok(ModelStatus::NotInstalled)
    }

    /// Download a model using HTTP range resume, SHA-256 verification, and atomic rename.
    pub async fn download(
        &self,
        model_id: &str,
        progress_tx: Option<mpsc::Sender<DownloadProgress>>,
        cancel: Option<CancelToken>,
    ) -> Result<PathBuf> {
        let spec = self.lookup(model_id)?;
        let final_path = self.model_path(spec);
        let part_path = self.part_path(spec);

        if let Some(parent) = final_path.parent() {
            fs::create_dir_all(parent).await?;
        }

        // Fast path: already installed and valid.
        if let ModelStatus::Installed { path, .. } = self.status_for_spec(spec).await? {
            return Ok(PathBuf::from(path));
        }

        // Determine existing partial size for Range resume.
        let mut resume_from = match fs::metadata(&part_path).await {
            Ok(meta) if meta.is_file() => meta.len(),
            _ => 0,
        };

        let mut req = self.client.get(&spec.download_url);
        if resume_from > 0 {
            req = req.header(RANGE, format!("bytes={resume_from}-"));
        }

        let resp = req.send().await.map_err(|e| {
            AgamError::Model(format!("download request failed for '{model_id}': {e}"))
        })?;

        let status = resp.status();
        let (mut file, total_bytes) = if status == StatusCode::PARTIAL_CONTENT && resume_from > 0 {
            let remaining = resp
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());
            let total = remaining
                .map(|r| r + resume_from)
                .or((spec.size_bytes > 0).then_some(spec.size_bytes));
            let f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part_path)
                .await?;
            (f, total)
        } else if status.is_success() {
            // Server ignored Range or starting fresh: truncate and write from byte 0.
            resume_from = 0;
            let total = resp
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .or((spec.size_bytes > 0).then_some(spec.size_bytes));
            let f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)
                .await?;
            (f, total)
        } else if status == StatusCode::RANGE_NOT_SATISFIABLE && resume_from > 0 {
            // Partial file may already be complete; verify below without re-downloading.
            let f = OpenOptions::new().read(true).open(&part_path).await?;
            drop(f);
            return self.finalize_part(spec, &part_path, &final_path).await;
        } else {
            return Err(AgamError::Model(format!(
                "download failed for '{model_id}': HTTP {status}"
            )));
        };

        let mut downloaded = resume_from;
        let started = Instant::now();
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut stream = resp.bytes_stream();

        while let Some(chunk_res) = stream.next().await {
            if cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
                file.flush().await?;
                return Err(AgamError::Cancelled);
            }
            let chunk = chunk_res
                .map_err(|e| AgamError::Model(format!("stream error for '{model_id}': {e}")))?;
            file.write_all(&chunk).await?;
            downloaded += chunk.len() as u64;

            if let Some(tx) = &progress_tx {
                let now = Instant::now();
                if now.duration_since(last_emit) >= Duration::from_millis(100) {
                    let elapsed = now.duration_since(started).as_secs_f64().max(0.001);
                    let bps = ((downloaded - resume_from) as f64 / elapsed) as u64;
                    let _ = tx.try_send(DownloadProgress {
                        model_id: spec.id.clone(),
                        downloaded,
                        total: total_bytes,
                        bytes_per_sec: bps,
                    });
                    last_emit = now;
                }
            }
        }

        file.flush().await?;
        drop(file);

        // Emit final progress event.
        if let Some(tx) = &progress_tx {
            let elapsed = started.elapsed().as_secs_f64().max(0.001);
            let bps = ((downloaded - resume_from) as f64 / elapsed) as u64;
            let _ = tx
                .send(DownloadProgress {
                    model_id: spec.id.clone(),
                    downloaded,
                    total: total_bytes.or(Some(downloaded)),
                    bytes_per_sec: bps,
                })
                .await;
        }

        self.finalize_part(spec, &part_path, &final_path).await
    }

    async fn finalize_part(
        &self,
        spec: &ModelSpec,
        part_path: &Path,
        final_path: &Path,
    ) -> Result<PathBuf> {
        let expected = spec.sha256.trim().to_ascii_lowercase();
        if !expected.is_empty() {
            let actual = compute_sha256(part_path).await?;
            if actual != expected {
                // Remove corrupt partial artifact so retry starts clean.
                let _ = fs::remove_file(part_path).await;
                return Err(AgamError::Model(format!(
                    "sha256 mismatch for '{}': expected {expected}, got {actual}",
                    spec.id
                )));
            }
        } else if !spec.sha256_verified {
            tracing::warn!(
                model_id = %spec.id,
                "catalog entry has no pinned sha256; accepting downloaded file without digest verification"
            );
        }

        // Atomic rename (on Windows, replace existing file if present).
        if final_path.exists() {
            let _ = fs::remove_file(final_path).await;
        }
        fs::rename(part_path, final_path).await?;
        Ok(final_path.to_path_buf())
    }

    /// Delete installed and partial files for a model.
    pub async fn remove(&self, model_id: &str) -> Result<()> {
        let spec = self.lookup(model_id)?;
        let dir = self.models_dir.join(&spec.id);
        if dir.exists() {
            fs::remove_dir_all(&dir).await?;
        }
        Ok(())
    }

    fn lookup(&self, model_id: &str) -> Result<&ModelSpec> {
        self.catalog
            .by_id(model_id)
            .ok_or_else(|| AgamError::Model(format!("unknown model id '{model_id}'")))
    }
}

/// Compute lowercase hex SHA-256 digest of a file on disk.
pub async fn compute_sha256(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Compute lowercase hex SHA-256 digest of an in-memory byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}
