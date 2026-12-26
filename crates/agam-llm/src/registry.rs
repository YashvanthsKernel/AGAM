use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use agam_core::{AgamError, LlmConfig, Result};
use arc_swap::ArcSwap;

use crate::Refiner;
use crate::gemini::GeminiRefiner;
use crate::off::OffRefiner;
use crate::ollama::OllamaRefiner;
use crate::openai_compat::OpenAiCompatRefiner;
use crate::rules::RulesRefiner;
use crate::secrets::ApiKeyProvider;

/// Registry of available [`Refiner`] backends with lock-free hot-swap of the active backend.
pub struct RefinerRegistry {
    backends: RwLock<BTreeMap<String, Arc<dyn Refiner>>>,
    active: ArcSwap<Arc<dyn Refiner>>,
}

impl RefinerRegistry {
    /// Creates a registry seeded with `default` as the initial active refiner.
    pub fn new(default: Arc<dyn Refiner>) -> Self {
        let mut map = BTreeMap::new();
        map.insert(default.id().to_string(), Arc::clone(&default));
        Self {
            backends: RwLock::new(map),
            active: ArcSwap::from_pointee(default),
        }
    }

    /// Builds a registry containing all compiled-in backends configured from [`LlmConfig`].
    pub fn from_config(cfg: &LlmConfig, key_provider: Option<ApiKeyProvider>) -> Self {
        let rules: Arc<dyn Refiner> = Arc::new(RulesRefiner::new());
        let off: Arc<dyn Refiner> = Arc::new(OffRefiner::new());
        let ollama: Arc<dyn Refiner> = Arc::new(OllamaRefiner::new(&cfg.ollama));
        let openai: Arc<dyn Refiner> = Arc::new(OpenAiCompatRefiner::new(
            &cfg.openai_compat,
            key_provider.clone(),
        ));
        let gemini: Arc<dyn Refiner> = Arc::new(GeminiRefiner::new(&cfg.gemini, key_provider));

        let registry = Self::new(rules);
        registry.register(off);
        registry.register(ollama);
        registry.register(openai);
        registry.register(gemini);

        if registry.switch(&cfg.default).is_err() {
            tracing::warn!(
                requested = %cfg.default,
                "configured default LLM refiner not found; keeping 'rules'"
            );
        }
        registry
    }

    /// Registers (or replaces) a refiner backend under its `id()`.
    pub fn register(&self, refiner: Arc<dyn Refiner>) {
        let mut guard = self
            .backends
            .write()
            .expect("refiner registry lock poisoned");
        guard.insert(refiner.id().to_string(), refiner);
    }

    /// Returns the currently active refiner without blocking.
    pub fn active(&self) -> Arc<dyn Refiner> {
        Arc::clone(&self.active.load_full())
    }

    /// Returns the ID of the currently active refiner.
    pub fn active_id(&self) -> String {
        self.active().id().to_string()
    }

    /// Looks up a registered refiner by ID.
    pub fn get(&self, id: &str) -> Option<Arc<dyn Refiner>> {
        let guard = self
            .backends
            .read()
            .expect("refiner registry lock poisoned");
        guard.get(id).cloned()
    }

    /// Returns the sorted list of registered refiner IDs.
    pub fn list(&self) -> Vec<String> {
        let guard = self
            .backends
            .read()
            .expect("refiner registry lock poisoned");
        guard.keys().cloned().collect()
    }

    /// Atomically switches the active refiner to the backend with `id`.
    pub fn switch(&self, id: &str) -> Result<Arc<dyn Refiner>> {
        let next = self
            .get(id)
            .ok_or_else(|| AgamError::Llm(format!("unknown refiner backend '{id}'")))?;
        self.active.store(Arc::new(Arc::clone(&next)));
        Ok(next)
    }
}
