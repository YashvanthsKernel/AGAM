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

    /// Return the ID of the default recommended model for `kind`.
    pub fn recommended_id(&self, kind: ModelKind) -> Option<&str> {
        self.recommended(kind).map(|m| m.id.as_str())
    }

    /// Return the best non-experimental model for `kind` supporting `lang`
    /// (case-insensitive, matching base subtag e.g. `hi-Deva` → `hi`, preferring `recommended`).
    pub fn recommended_for_language(&self, kind: ModelKind, lang: &str) -> Option<&ModelSpec> {
        let req = lang.trim().to_ascii_lowercase();
        let req_base = req.split(['-', '_']).next().unwrap_or(&req);
        let matches = |m: &ModelSpec| {
            m.languages.iter().any(|l| {
                let ll = l.trim().to_ascii_lowercase();
                let lbase = ll.split(['-', '_']).next().unwrap_or(&ll);
                ll == req || lbase == req_base
            })
        };
        self.models
            .iter()
            .find(|m| m.kind == kind && !m.experimental && m.recommended && matches(m))
            .or_else(|| {
                self.models
                    .iter()
                    .find(|m| m.kind == kind && !m.experimental && matches(m))
            })
            .or_else(|| {
                self.models.iter().find(|m| {
                    m.kind == kind
                        && !m.experimental
                        && m.languages
                            .iter()
                            .any(|l| l.eq_ignore_ascii_case("mul") || l == "*")
                })
            })
    }
}

/// Centralized fallback-free lookup for the default recommended ASR model ID
/// derived from the embedded catalog (with `"whisper-base"` as a compile-time safety net).
pub fn recommended_asr_model_id() -> &'static str {
    use std::sync::OnceLock;
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| {
        ModelCatalog::embedded()
            .ok()
            .and_then(|c| c.recommended_id(ModelKind::Asr).map(str::to_string))
            .unwrap_or_else(|| "whisper-base".to_string())
    })
    .as_str()
}
