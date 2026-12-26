use std::fs;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

use crate::error::{AgamError, Result};

/// Standard cross-platform filesystem paths for Agam.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub models_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub config_file: PathBuf,
    pub database_file: PathBuf,
}

impl AppPaths {
    /// Discover OS-standard directories using `directories::ProjectDirs`.
    pub fn discover() -> Result<Self> {
        let proj = ProjectDirs::from("app", "agam", "Agam")
            .ok_or_else(|| AgamError::Config("unable to determine OS user directories".into()))?;
        let config_dir = proj.config_dir().to_path_buf();
        let data_dir = proj.data_local_dir().to_path_buf();
        let cache_dir = proj.cache_dir().to_path_buf();
        Ok(Self::from_roots(config_dir, data_dir, cache_dir))
    }

    /// Construct isolated paths rooted under a single `--data-dir` directory.
    pub fn from_data_dir(root: &Path) -> Self {
        Self::from_roots(root.join("config"), root.join("data"), root.join("cache"))
    }

    /// Construct paths from explicit root directories (useful for tests and portable mode).
    pub fn from_roots(config_dir: PathBuf, data_dir: PathBuf, cache_dir: PathBuf) -> Self {
        let models_dir = data_dir.join("models");
        let logs_dir = data_dir.join("logs");
        let config_file = config_dir.join("config.toml");
        let database_file = data_dir.join("agam.db");
        Self {
            config_dir,
            data_dir,
            cache_dir,
            models_dir,
            logs_dir,
            config_file,
            database_file,
        }
    }

    /// Ensure all required directories exist on disk.
    pub fn ensure_dirs(&self) -> Result<()> {
        for dir in [
            &self.config_dir,
            &self.data_dir,
            &self.cache_dir,
            &self.models_dir,
            &self.logs_dir,
        ] {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    /// Path to a specific model subdirectory under `models_dir`.
    pub fn model_dir(&self, model_id: &str) -> PathBuf {
        self.models_dir.join(model_id)
    }

    pub fn config_path(&self) -> &Path {
        &self.config_file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_roots_and_ensure_dirs() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let paths =
            AppPaths::from_roots(root.join("config"), root.join("data"), root.join("cache"));
        paths.ensure_dirs().expect("ensure_dirs");
        assert!(paths.config_dir.is_dir());
        assert!(paths.data_dir.is_dir());
        assert!(paths.cache_dir.is_dir());
        assert!(paths.models_dir.is_dir());
        assert!(paths.logs_dir.is_dir());
        assert_eq!(paths.config_file, root.join("config").join("config.toml"));
        assert_eq!(paths.database_file, root.join("data").join("agam.db"));
        assert_eq!(
            paths.model_dir("parakeet-tdt"),
            root.join("data").join("models").join("parakeet-tdt")
        );
    }

    #[test]
    fn discover_returns_non_empty_paths() {
        let paths = AppPaths::discover().expect("discover");
        assert!(!paths.config_dir.as_os_str().is_empty());
        assert!(!paths.data_dir.as_os_str().is_empty());
        assert!(paths.config_file.ends_with("config.toml"));
    }
}
