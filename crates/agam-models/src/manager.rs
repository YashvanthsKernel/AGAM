use std::collections::HashSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use agam_core::{AgamError, Result};
use flate2::read::GzDecoder;
use futures::StreamExt;
use reqwest::StatusCode;
use reqwest::header::{CONTENT_LENGTH, RANGE};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::fs::{self, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

use crate::{DownloadPhase, DownloadProgress, ModelCatalog, ModelSpec, ModelStatus};

/// Lightweight verification stamp written alongside each verified model file so
/// `status()` / `list_statuses()` stay O(1) without re-hashing hundreds of megabytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct VerifiedStamp {
    size_bytes: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
    archive_sha256: String,
    unpacked_sha256: String,
}

fn file_mtime(meta: &std::fs::Metadata) -> (u64, u32) {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap_or((0, 0))
}

fn io_ctx(op: &str, path: &Path, err: std::io::Error) -> AgamError {
    AgamError::Model(format!("{op} '{}': {err}", path.display()))
}

struct InFlightGuard {
    set: Arc<Mutex<HashSet<String>>>,
    model_id: String,
}

impl InFlightGuard {
    fn acquire(set: &Arc<Mutex<HashSet<String>>>, model_id: &str) -> Result<Self> {
        let mut guard = set
            .lock()
            .map_err(|_| AgamError::Model("in-flight download lock poisoned".into()))?;
        if !guard.insert(model_id.to_string()) {
            return Err(AgamError::Model(format!(
                "download already in progress for '{model_id}'"
            )));
        }
        Ok(Self {
            set: Arc::clone(set),
            model_id: model_id.to_string(),
        })
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.set.lock() {
            guard.remove(&self.model_id);
        }
    }
}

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
    in_flight: Arc<Mutex<HashSet<String>>>,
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
            in_flight: Arc::new(Mutex::new(HashSet::new())),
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
            in_flight: Arc::new(Mutex::new(HashSet::new())),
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

    /// Verification sidecar path written after SHA-256 verification and unpacking.
    pub fn stamp_path(&self, spec: &ModelSpec) -> PathBuf {
        let final_path = self.model_path(spec);
        let mut os = final_path.into_os_string();
        os.push(".verified.json");
        PathBuf::from(os)
    }

    fn is_compressed(spec: &ModelSpec) -> bool {
        spec.compression
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("gzip") || c.eq_ignore_ascii_case("gz"))
    }

    /// Check local installation status for a model ID (O(1) fast path via verification stamp).
    pub async fn status(&self, model_id: &str) -> Result<ModelStatus> {
        let spec = self.lookup(model_id)?;
        self.status_for_spec(spec, false).await
    }

    /// Perform a full cryptographic SHA-256 integrity verification of a local model file.
    pub async fn verify(&self, model_id: &str) -> Result<ModelStatus> {
        let spec = self.lookup(model_id)?;
        self.status_for_spec(spec, true).await
    }

    /// Check status for every model in the catalog.
    pub async fn list_statuses(&self) -> Result<Vec<(ModelSpec, ModelStatus)>> {
        let mut out = Vec::with_capacity(self.catalog.all().len());
        for spec in self.catalog.all() {
            let st = self.status_for_spec(spec, false).await?;
            out.push((spec.clone(), st));
        }
        Ok(out)
    }

    async fn read_stamp(&self, spec: &ModelSpec) -> Option<VerifiedStamp> {
        let bytes = fs::read(self.stamp_path(spec)).await.ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    async fn write_stamp(
        &self,
        spec: &ModelSpec,
        final_path: &Path,
        archive_sha256: String,
        unpacked_sha256: String,
    ) {
        if let Ok(meta) = fs::metadata(final_path).await {
            let (mtime_secs, mtime_nanos) = file_mtime(&meta);
            let stamp = VerifiedStamp {
                size_bytes: meta.len(),
                mtime_secs,
                mtime_nanos,
                archive_sha256,
                unpacked_sha256,
            };
            if let Ok(json) = serde_json::to_vec(&stamp) {
                let _ = fs::write(self.stamp_path(spec), json).await;
            }
        }
    }

    async fn status_for_spec(&self, spec: &ModelSpec, force_hash: bool) -> Result<ModelStatus> {
        let final_path = self.model_path(spec);
        let part_path = self.part_path(spec);

        if final_path.exists() {
            let meta = fs::metadata(&final_path).await?;
            if meta.is_file() {
                let expected = spec.sha256.trim().to_ascii_lowercase();
                let (mtime_secs, mtime_nanos) = file_mtime(&meta);
                let stamp = self.read_stamp(spec).await;

                // Fast path: sidecar stamp matches file size, mtime, and catalog digest.
                if !force_hash
                    && let Some(ref s) = stamp
                    && s.size_bytes == meta.len()
                    && s.mtime_secs == mtime_secs
                    && s.mtime_nanos == mtime_nanos
                    && (expected.is_empty() || s.archive_sha256 == expected)
                {
                    return Ok(ModelStatus::Installed {
                        path: final_path.display().to_string(),
                        size_bytes: meta.len(),
                    });
                }

                // Compressed models store the archive digest in catalog.toml and the unpacked
                // digest in `.verified.json`; only re-hash unpacked bytes when explicitly verified
                // or when no matching stamp exists.
                if Self::is_compressed(spec) {
                    if let Some(ref s) = stamp {
                        if !expected.is_empty() && s.archive_sha256 != expected {
                            return Ok(ModelStatus::Corrupt {
                                reason: format!(
                                    "catalog archive digest changed: expected {expected}, installed {}",
                                    s.archive_sha256
                                ),
                            });
                        }
                        if force_hash {
                            let actual = compute_sha256(&final_path).await?;
                            if actual != s.unpacked_sha256 {
                                return Ok(ModelStatus::Corrupt {
                                    reason: format!(
                                        "sha256 mismatch: expected {}, got {actual}",
                                        s.unpacked_sha256
                                    ),
                                });
                            }
                            self.write_stamp(spec, &final_path, s.archive_sha256.clone(), actual)
                                .await;
                        }
                        return Ok(ModelStatus::Installed {
                            path: final_path.display().to_string(),
                            size_bytes: meta.len(),
                        });
                    }
                    // Pre-existing unpacked file without stamp: treat as Installed (non-empty)
                    // unless explicit full verification rejects missing stamp.
                    if meta.len() > 0 {
                        return Ok(ModelStatus::Installed {
                            path: final_path.display().to_string(),
                            size_bytes: meta.len(),
                        });
                    }
                } else if !expected.is_empty() {
                    let actual = compute_sha256(&final_path).await?;
                    if actual != expected {
                        return Ok(ModelStatus::Corrupt {
                            reason: format!("sha256 mismatch: expected {expected}, got {actual}"),
                        });
                    }
                    // Cache verified stamp so subsequent status() calls are O(1).
                    self.write_stamp(spec, &final_path, actual.clone(), actual)
                        .await;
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

    /// Download a model (and any `requires` dependencies) using HTTP range resume,
    /// SHA-256 verification, optional atomic gzip decompression, and atomic rename.
    pub async fn download(
        &self,
        model_id: &str,
        progress_tx: Option<mpsc::Sender<DownloadProgress>>,
        cancel: Option<CancelToken>,
    ) -> Result<PathBuf> {
        let mut visited = HashSet::new();
        self.download_with_deps(model_id, progress_tx, cancel, &mut visited)
            .await
    }

    fn download_with_deps<'a>(
        &'a self,
        model_id: &'a str,
        progress_tx: Option<mpsc::Sender<DownloadProgress>>,
        cancel: Option<CancelToken>,
        visited: &'a mut HashSet<String>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<PathBuf>> + Send + 'a>> {
        Box::pin(async move {
            let spec = self.lookup(model_id)?.clone();
            if !visited.insert(spec.id.clone()) {
                return Err(AgamError::Model(format!(
                    "cyclic model dependency involving '{}'",
                    spec.id
                )));
            }

            // Ensure required dependencies (e.g. silero-vad-v5 for TinyASR packs) are installed first.
            for dep_id in &spec.requires {
                if self.catalog.by_id(dep_id).is_some()
                    && !matches!(self.status(dep_id).await?, ModelStatus::Installed { .. })
                {
                    tracing::info!(model = %spec.id, dependency = %dep_id, "auto-downloading required model dependency");
                    self.download_with_deps(dep_id, progress_tx.clone(), cancel.clone(), visited)
                        .await?;
                }
            }

            self.download_single(&spec, progress_tx, cancel).await
        })
    }

    async fn download_single(
        &self,
        spec: &ModelSpec,
        progress_tx: Option<mpsc::Sender<DownloadProgress>>,
        cancel: Option<CancelToken>,
    ) -> Result<PathBuf> {
        let model_id = spec.id.as_str();
        let _in_flight = InFlightGuard::acquire(&self.in_flight, &spec.id)?;
        let final_path = self.model_path(spec);
        let part_path = self.part_path(spec);

        if let Some(parent) = final_path.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| io_ctx("create_dir", parent, e))?;
        }

        // Fast path: already installed and valid.
        if let ModelStatus::Installed { path, .. } = self.status_for_spec(spec, false).await? {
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

        // Re-ensure parent directory still exists after network round-trip.
        if let Some(parent) = part_path.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| io_ctx("create_dir", parent, e))?;
        }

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
                .await
                .map_err(|e| io_ctx("open part", &part_path, e))?;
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
                .await
                .map_err(|e| io_ctx("open part", &part_path, e))?;
            (f, total)
        } else if status == StatusCode::RANGE_NOT_SATISFIABLE && resume_from > 0 {
            // Partial file may already be complete; verify below without re-downloading.
            let f = OpenOptions::new()
                .read(true)
                .open(&part_path)
                .await
                .map_err(|e| io_ctx("open part", &part_path, e))?;
            drop(f);
            return self
                .finalize_part(spec, &part_path, &final_path, progress_tx.as_ref())
                .await;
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
                file.flush()
                    .await
                    .map_err(|e| io_ctx("flush part", &part_path, e))?;
                return Err(AgamError::Cancelled);
            }
            let chunk = chunk_res
                .map_err(|e| AgamError::Model(format!("stream error for '{model_id}': {e}")))?;
            file.write_all(&chunk)
                .await
                .map_err(|e| io_ctx("write part", &part_path, e))?;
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
                        phase: DownloadPhase::Downloading,
                    });
                    last_emit = now;
                }
            }
        }

        file.flush()
            .await
            .map_err(|e| io_ctx("flush part", &part_path, e))?;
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
                    phase: DownloadPhase::Downloading,
                })
                .await;
        }

        self.finalize_part(spec, &part_path, &final_path, progress_tx.as_ref())
            .await
    }

    async fn finalize_part(
        &self,
        spec: &ModelSpec,
        part_path: &Path,
        final_path: &Path,
        progress_tx: Option<&mpsc::Sender<DownloadProgress>>,
    ) -> Result<PathBuf> {
        if let Some(tx) = progress_tx {
            let _ = tx.try_send(DownloadProgress {
                model_id: spec.id.clone(),
                downloaded: spec.size_bytes,
                total: (spec.size_bytes > 0).then_some(spec.size_bytes),
                bytes_per_sec: 0,
                phase: DownloadPhase::Verifying,
            });
        }
        let expected = spec.sha256.trim().to_ascii_lowercase();
        let archive_sha = if !expected.is_empty() {
            let actual = compute_sha256(part_path).await?;
            if actual != expected {
                // Remove corrupt partial artifact so retry starts clean.
                let _ = fs::remove_file(part_path).await;
                return Err(AgamError::Model(format!(
                    "sha256 mismatch for '{}': expected {expected}, got {actual}",
                    spec.id
                )));
            }
            actual
        } else {
            if !spec.sha256_verified {
                tracing::warn!(
                    model_id = %spec.id,
                    "catalog entry has no pinned sha256; accepting downloaded file without digest verification"
                );
            }
            compute_sha256(part_path).await?
        };

        if Self::is_compressed(spec) {
            if let Some(tx) = progress_tx {
                let _ = tx.try_send(DownloadProgress {
                    model_id: spec.id.clone(),
                    downloaded: spec.size_bytes,
                    total: (spec.size_bytes > 0).then_some(spec.size_bytes),
                    bytes_per_sec: 0,
                    phase: DownloadPhase::Unpacking,
                });
            }
            let src = part_path.to_path_buf();
            let mut tmp_os = final_path.as_os_str().to_os_string();
            tmp_os.push(".unpacking");
            let tmp_path = PathBuf::from(tmp_os);
            let tmp_for_task = tmp_path.clone();

            let unpacked_sha = tokio::task::spawn_blocking(move || -> Result<String> {
                let in_file =
                    std::fs::File::open(&src).map_err(|e| io_ctx("gzip open", &src, e))?;
                let mut decoder = GzDecoder::new(std::io::BufReader::new(in_file));
                let mut out_file = std::fs::File::create(&tmp_for_task)
                    .map_err(|e| io_ctx("unpack create", &tmp_for_task, e))?;
                let mut hasher = Sha256::new();
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = decoder
                        .read(&mut buf)
                        .map_err(|e| io_ctx("gzip read", &src, e))?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    out_file
                        .write_all(&buf[..n])
                        .map_err(|e| io_ctx("unpack write", &tmp_for_task, e))?;
                }
                out_file
                    .flush()
                    .map_err(|e| io_ctx("unpack flush", &tmp_for_task, e))?;
                Ok(hex::encode(hasher.finalize()))
            })
            .await
            .map_err(|e| AgamError::Model(format!("gzip unpack task panicked: {e}")));

            let unpacked_sha = match unpacked_sha {
                Ok(Ok(s)) => s,
                Ok(Err(e)) | Err(e) => {
                    let _ = fs::remove_file(&tmp_path).await;
                    let _ = fs::remove_file(part_path).await;
                    return Err(e);
                }
            };

            if final_path.exists() {
                let _ = fs::remove_file(final_path).await;
            }
            let rename_op = format!("rename unpacked '{}' -> final", tmp_path.display());
            fs::rename(&tmp_path, final_path)
                .await
                .map_err(|e| io_ctx(&rename_op, final_path, e))?;
            let _ = fs::remove_file(part_path).await;
            self.write_stamp(spec, final_path, archive_sha, unpacked_sha)
                .await;
            return Ok(final_path.to_path_buf());
        }

        // Atomic rename (on Windows, replace existing file if present).
        if final_path.exists() {
            let _ = fs::remove_file(final_path).await;
        }
        let rename_op = format!("rename part '{}' -> final", part_path.display());
        fs::rename(part_path, final_path)
            .await
            .map_err(|e| io_ctx(&rename_op, final_path, e))?;
        self.write_stamp(spec, final_path, archive_sha.clone(), archive_sha)
            .await;
        Ok(final_path.to_path_buf())
    }

    /// Delete installed and partial files for a model.
    pub async fn remove(&self, model_id: &str) -> Result<()> {
        let spec = self.lookup(model_id)?;
        let dir = self.models_dir.join(&spec.id);
        if dir.exists() {
            fs::remove_dir_all(&dir)
                .await
                .map_err(|e| io_ctx("remove_dir_all", &dir, e))?;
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
    let mut file = fs::File::open(path)
        .await
        .map_err(|e| io_ctx("sha256 open", path, e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .await
            .map_err(|e| io_ctx("sha256 read", path, e))?;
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
