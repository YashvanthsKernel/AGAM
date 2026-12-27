use agam_core::{AgamError, Result};
use serde::Deserialize;

use crate::{ModelKind, ModelSpec};

const EMBEDDED_CATALOG_TOML: &str = include_str!("catalog.toml");

#[derive(Debug, Deserialize)]
struct RawCatalog {
    models: Vec<ModelSpec>,
}

/// In-memory catalog of known downloadable models.
#[derive(Debug, Clone)]
pub struct ModelCatalog {
    models: Vec<ModelSpec>,
}

impl ModelCatalog {
    /// Load the built-in catalog embedded at compile time.
    pub fn embedded() -> Result<Self> {
        Self::from_toml(EMBEDDED_CATALOG_TOML)
    }

    /// Parse a catalog from TOML text and validate basic invariants.
    pub fn from_toml(toml_str: &str) -> Result<Self> {
        let raw: RawCatalog = toml::from_str(toml_str)?;
        for spec in &raw.models {
            if spec.id.trim().is_empty() {
                return Err(AgamError::Model("catalog entry has empty id".into()));
            }
            if spec.download_url.trim().is_empty() {
                return Err(AgamError::Model(format!(
                    "catalog entry '{}' has empty download_url",
                    spec.id
                )));
            }
            if spec.sha256_verified && spec.sha256.trim().len() != 64 {
                return Err(AgamError::Model(format!(
                    "catalog entry '{}' marked sha256_verified=true but digest length is {}",
                    spec.id,
                    spec.sha256.trim().len()
                )));
            }
        }
        // Reject duplicate IDs.
        let mut seen = std::collections::HashSet::new();
        for spec in &raw.models {
            if !seen.insert(&spec.id) {
                return Err(AgamError::Model(format!(
                    "duplicate model id '{}' in catalog",
                    spec.id
                )));
            }
        }
        Ok(Self { models: raw.models })
    }

    /// Build a catalog directly from a list of model specs (useful in tests).
    pub fn from_specs(models: Vec<ModelSpec>) -> Self {
        Self { models }
    }

    /// All catalog entries in declared order.
    pub fn all(&self) -> &[ModelSpec] {
        &self.models
    }

    /// Lookup a model by its unique identifier.
    pub fn by_id(&self, id: &str) -> Option<&ModelSpec> {
        self.models.iter().find(|m| m.id == id)
    }

    /// List all models of a given category.
    pub fn by_kind(&self, kind: ModelKind) -> Vec<&ModelSpec> {
        self.models.iter().filter(|m| m.kind == kind).collect()
    }

    /// Return the default recommended non-experimental model for a category,
    /// falling back to the first non-experimental entry, then the first entry overall.
    pub fn recommended(&self, kind: ModelKind) -> Option<&ModelSpec> {
        self.models
            .iter()
            .find(|m| m.kind == kind && !m.experimental && m.recommended)
            .or_else(|| {
                self.models
                    .iter()
                    .find(|m| m.kind == kind && !m.experimental)
            })
            .or_else(|| self.models.iter().find(|m| m.kind == kind))
    }
}
