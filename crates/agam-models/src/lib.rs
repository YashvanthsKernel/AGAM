use serde::{Deserialize, Serialize};

/// Category of downloadable local model asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    Asr,
    Vad,
    Llm,
    Diarization,
    Punctuation,
}

/// Static specification describing a model in the Agam registry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSpec {
    pub id: String,
    pub display_name: String,
    pub kind: ModelKind,
    pub version: String,
    pub download_url: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub license: String,
    pub languages: Vec<String>,
    pub recommended: bool,
}

/// Lifecycle state of a model on local disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ModelStatus {
    NotInstalled,
    Downloading { downloaded: u64, total: Option<u64> },
    Installed { path: String, size_bytes: u64 },
    Corrupt { reason: String },
}

/// Incremental progress update emitted while fetching a model artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub model_id: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub bytes_per_sec: u64,
}
