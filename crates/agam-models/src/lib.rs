pub mod catalog;
pub mod manager;

pub use catalog::ModelCatalog;
pub use manager::{CancelToken, ModelManager, compute_sha256, sha256_hex};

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
    #[serde(default)]
    pub sha256_verified: bool,
    pub size_bytes: u64,
    #[serde(default)]
    pub min_vram_mb: u32,
    pub license: String,
    pub languages: Vec<String>,
    pub recommended: bool,
    /// Quarantined experimental models (e.g. unverified SHA-256 or non-default runtimes).
    #[serde(default)]
    pub experimental: bool,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub files: Vec<String>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::fs;
    use tokio::sync::mpsc;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn test_spec(url: String, sha256: String, verified: bool, size: u64) -> ModelSpec {
        ModelSpec {
            id: "test-model".into(),
            display_name: "Test Model".into(),
            kind: ModelKind::Asr,
            version: "1.0".into(),
            download_url: url,
            sha256,
            sha256_verified: verified,
            size_bytes: size,
            min_vram_mb: 0,
            license: "MIT".into(),
            languages: vec!["en".into()],
            recommended: true,
            experimental: false,
            filename: "model.bin".into(),
            files: vec!["model.bin".into()],
        }
    }

    #[test]
    fn embedded_catalog_parses_and_contains_expected_models() {
        let catalog = ModelCatalog::embedded().expect("embedded catalog should parse");
        assert!(catalog.all().len() >= 8);

        let silero = catalog.by_id("silero-vad-v5").expect("silero");
        assert_eq!(silero.kind, ModelKind::Vad);
        assert!(silero.sha256_verified);
        assert_eq!(silero.sha256.len(), 64);

        let parakeet = catalog.by_id("sherpa-parakeet").expect("parakeet");
        assert_eq!(parakeet.kind, ModelKind::Asr);
        assert!(parakeet.experimental);
        assert!(!parakeet.recommended);

        assert!(
            catalog
                .by_id("sherpa-moonshine-base")
                .expect("moonshine")
                .experimental
        );
        assert!(
            catalog
                .by_id("whisper-turbo")
                .expect("turbo")
                .sha256_verified
        );
        assert!(
            catalog
                .by_id("whisper-small")
                .expect("small")
                .sha256_verified
        );
        assert!(catalog.by_id("whisper-base").expect("base").sha256_verified);
        assert!(
            catalog
                .by_id("pyannote-segmentation-3.0")
                .expect("pyannote")
                .experimental
        );

        let wespeaker = catalog.by_id("wespeaker-resnet34").expect("wespeaker");
        assert_eq!(wespeaker.license, "CC-BY-4.0");
        assert!(wespeaker.experimental);
        assert!(wespeaker.download_url.contains("huggingface.co/Wespeaker/"));

        assert_eq!(
            catalog.recommended(ModelKind::Asr).unwrap().id,
            "whisper-base"
        );
        assert_eq!(
            catalog.recommended(ModelKind::Vad).unwrap().id,
            "silero-vad-v5"
        );
        assert!(!catalog.by_kind(ModelKind::Diarization).is_empty());
    }

    #[test]
    fn default_catalog_models_are_all_sha256_verified() {
        let catalog = ModelCatalog::embedded().expect("embedded catalog should parse");
        let defaults: Vec<_> = catalog.all().iter().filter(|m| !m.experimental).collect();
        assert_eq!(
            defaults.len(),
            7,
            "expected 7 non-experimental default catalog models (silero + 6 whisper)"
        );
        for spec in defaults {
            assert!(
                spec.sha256_verified && !spec.sha256.trim().is_empty(),
                "non-experimental model '{}' must have sha256_verified=true and non-empty sha256",
                spec.id
            );
            assert_eq!(
                spec.sha256.trim().len(),
                64,
                "model '{}' sha256 must be 64 hex chars",
                spec.id
            );
        }

        let experimental: Vec<_> = catalog.all().iter().filter(|m| m.experimental).collect();
        assert_eq!(
            experimental.len(),
            4,
            "expected 4 experimental unverified non-whisper models"
        );
        for spec in experimental {
            assert!(
                !spec.sha256_verified,
                "experimental model '{}' should remain sha256_verified=false until pinned",
                spec.id
            );
            assert!(
                !spec.recommended,
                "experimental model '{}' must not be marked recommended",
                spec.id
            );
        }
    }

    #[test]
    fn catalog_rejects_bad_verified_digest_and_duplicates() {
        let bad_digest = r#"
[[models]]
id = "bad"
display_name = "Bad"
kind = "asr"
version = "1"
download_url = "https://example.com/a.bin"
sha256 = "not-a-sha256"
sha256_verified = true
size_bytes = 10
license = "MIT"
languages = ["en"]
recommended = false
"#;
        assert!(ModelCatalog::from_toml(bad_digest).is_err());

        let dup = r#"
[[models]]
id = "dup"
display_name = "A"
kind = "asr"
version = "1"
download_url = "https://example.com/a.bin"
sha256 = ""
size_bytes = 10
license = "MIT"
languages = ["en"]
recommended = false

[[models]]
id = "dup"
display_name = "B"
kind = "vad"
version = "1"
download_url = "https://example.com/b.bin"
sha256 = ""
size_bytes = 10
license = "MIT"
languages = ["en"]
recommended = false
"#;
        assert!(ModelCatalog::from_toml(dup).is_err());
    }

    #[tokio::test]
    async fn download_atomic_completion_and_status() {
        let server = MockServer::start().await;
        let payload = b"hello agam model weights v1";
        let digest = sha256_hex(payload);

        Mock::given(method("GET"))
            .and(path("/model.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(payload.to_vec()))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().expect("tempdir");
        let spec = test_spec(
            format!("{}/model.bin", server.uri()),
            digest,
            true,
            payload.len() as u64,
        );
        let mgr = ModelManager::new(
            dir.path().to_path_buf(),
            ModelCatalog::from_specs(vec![spec.clone()]),
        )
        .expect("manager");

        assert_eq!(
            mgr.status("test-model").await.unwrap(),
            ModelStatus::NotInstalled
        );

        let (tx, mut rx) = mpsc::channel(16);
        let out_path = mgr.download("test-model", Some(tx), None).await.unwrap();
        assert!(out_path.exists());
        assert!(!mgr.part_path(&spec).exists());
        assert_eq!(fs::read(&out_path).await.unwrap(), payload);

        let progress = rx.recv().await.expect("progress event");
        assert_eq!(progress.downloaded, payload.len() as u64);

        match mgr.status("test-model").await.unwrap() {
            ModelStatus::Installed { size_bytes, .. } => {
                assert_eq!(size_bytes, payload.len() as u64);
            }
            other => panic!("expected Installed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn download_resumes_partial_with_range_header() {
        let server = MockServer::start().await;
        let full = b"0123456789ABCDEF";
        let digest = sha256_hex(full);

        Mock::given(method("GET"))
            .and(path("/resume.bin"))
            .and(header("range", "bytes=6-"))
            .respond_with(
                ResponseTemplate::new(206)
                    .insert_header("content-range", "bytes 6-15/16")
                    .set_body_bytes(full[6..].to_vec()),
            )
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().expect("tempdir");
        let spec = test_spec(
            format!("{}/resume.bin", server.uri()),
            digest,
            true,
            full.len() as u64,
        );
        let mgr = ModelManager::new(
            dir.path().to_path_buf(),
            ModelCatalog::from_specs(vec![spec.clone()]),
        )
        .expect("manager");

        let part = mgr.part_path(&spec);
        fs::create_dir_all(part.parent().unwrap()).await.unwrap();
        fs::write(&part, &full[..6]).await.unwrap();

        match mgr.status("test-model").await.unwrap() {
            ModelStatus::Downloading { downloaded, total } => {
                assert_eq!(downloaded, 6);
                assert_eq!(total, Some(16));
            }
            other => panic!("expected Downloading, got {other:?}"),
        }

        let out = mgr.download("test-model", None, None).await.unwrap();
        assert_eq!(fs::read(&out).await.unwrap(), full);
        assert!(!part.exists());
    }

    #[tokio::test]
    async fn download_rejects_sha256_mismatch_even_if_unverified_flag_false() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/bad.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"tampered".to_vec()))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().expect("tempdir");
        let spec = test_spec(
            format!("{}/bad.bin", server.uri()),
            sha256_hex(b"expected-good"),
            false,
            8,
        );
        let mgr = ModelManager::new(
            dir.path().to_path_buf(),
            ModelCatalog::from_specs(vec![spec.clone()]),
        )
        .expect("manager");

        let err = mgr.download("test-model", None, None).await.unwrap_err();
        assert!(err.to_string().contains("sha256 mismatch"), "got: {err}");
        assert!(!mgr.model_path(&spec).exists());
        assert!(!mgr.part_path(&spec).exists());
    }

    #[tokio::test]
    async fn concurrent_duplicate_download_is_rejected_without_corrupting_part() {
        let server = MockServer::start().await;
        let payload = b"concurrent-safe model payload bytes v1.3.1";
        let digest = sha256_hex(payload);

        Mock::given(method("GET"))
            .and(path("/slow.bin"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_delay(std::time::Duration::from_millis(250))
                    .set_body_bytes(payload.to_vec()),
            )
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().expect("tempdir");
        let spec = test_spec(
            format!("{}/slow.bin", server.uri()),
            digest,
            true,
            payload.len() as u64,
        );
        let mgr = ModelManager::new(
            dir.path().to_path_buf(),
            ModelCatalog::from_specs(vec![spec.clone()]),
        )
        .expect("manager");

        let mgr1 = mgr.clone();
        let mgr2 = mgr.clone();
        let t1 = tokio::spawn(async move { mgr1.download("test-model", None, None).await });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        let t2 = tokio::spawn(async move { mgr2.download("test-model", None, None).await });

        let (r1, r2) = tokio::join!(t1, t2);
        let res1 = r1.expect("task 1 join");
        let res2 = r2.expect("task 2 join");

        let out = res1.expect("first download should succeed");
        let err = res2.expect_err("second concurrent download must be rejected");
        assert!(
            err.to_string().contains("download already in progress"),
            "unexpected error: {err}"
        );
        assert!(out.exists());
        assert!(!mgr.part_path(&spec).exists());
        assert_eq!(fs::read(&out).await.unwrap(), payload);
    }

    #[tokio::test]
    async fn sha256_mismatch_never_overwrites_valid_installed_model() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/bad-overwrite.bin"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"corrupt-bytes".to_vec()))
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().expect("tempdir");
        let valid_payload = b"known-good-installed-weights";
        let spec = test_spec(
            format!("{}/bad-overwrite.bin", server.uri()),
            sha256_hex(valid_payload),
            true,
            valid_payload.len() as u64,
        );
        let mgr = ModelManager::new(
            dir.path().to_path_buf(),
            ModelCatalog::from_specs(vec![spec.clone()]),
        )
        .expect("manager");

        let final_path = mgr.model_path(&spec);
        fs::create_dir_all(final_path.parent().unwrap())
            .await
            .unwrap();
        fs::write(&final_path, valid_payload).await.unwrap();

        // Installed valid model must be returned untouched (fast path, never clobbered).
        let got = mgr.download("test-model", None, None).await.unwrap();
        assert_eq!(got, final_path);
        assert_eq!(fs::read(&final_path).await.unwrap(), valid_payload);

        // Even with a stale corrupt .part lying around, status stays Installed and final stays intact.
        let part_path = mgr.part_path(&spec);
        fs::write(&part_path, b"stale-corrupt").await.unwrap();
        match mgr.status("test-model").await.unwrap() {
            ModelStatus::Installed { size_bytes, .. } => {
                assert_eq!(size_bytes, valid_payload.len() as u64);
            }
            other => panic!("expected Installed, got {other:?}"),
        }
        assert_eq!(fs::read(&final_path).await.unwrap(), valid_payload);
    }

    #[tokio::test]
    async fn offline_status_succeeds_without_network() {
        let dir = tempfile::tempdir().expect("tempdir");
        let spec = test_spec(
            "http://127.0.0.1:1/unreachable.bin".into(),
            sha256_hex(b"offline-payload"),
            true,
            15,
        );
        let mgr = ModelManager::new(
            dir.path().to_path_buf(),
            ModelCatalog::from_specs(vec![spec.clone()]),
        )
        .expect("manager");

        assert_eq!(
            mgr.status("test-model").await.unwrap(),
            ModelStatus::NotInstalled
        );
        let p = mgr.model_path(&spec);
        fs::create_dir_all(p.parent().unwrap()).await.unwrap();
        fs::write(&p, b"offline-payload").await.unwrap();
        match mgr.status("test-model").await.unwrap() {
            ModelStatus::Installed { size_bytes, .. } => assert_eq!(size_bytes, 15),
            other => panic!("expected Installed offline, got {other:?}"),
        }
    }
}
