use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use agam_core::{AgamError, AsrConfig, Result};
use arc_swap::ArcSwap;
use whatlang::Lang;

use crate::{AsrOptions, BackendId, SpeechEngine, Transcript};

struct ActiveSlot {
    engine: Arc<dyn SpeechEngine>,
}

/// Thread-safe registry of ASR backends supporting lock-free hot-swap,
/// per-app routing, error/language fallback chains, hotword biasing passthrough,
/// and idle model unloading.
pub struct BackendRegistry {
    engines: RwLock<HashMap<BackendId, Arc<dyn SpeechEngine>>>,
    last_used: RwLock<HashMap<BackendId, Instant>>,
    active: ArcSwap<ActiveSlot>,
    fallback_id: RwLock<Option<BackendId>>,
}

impl BackendRegistry {
    /// Create a new registry seeded with `default_engine` as the active backend.
    pub fn new(default_engine: Arc<dyn SpeechEngine>) -> Self {
        let id = default_engine.id();
        let mut engines = HashMap::new();
        engines.insert(id.clone(), Arc::clone(&default_engine));
        let mut last_used = HashMap::new();
        last_used.insert(id, Instant::now());
        Self {
            engines: RwLock::new(engines),
            last_used: RwLock::new(last_used),
            active: ArcSwap::from_pointee(ActiveSlot {
                engine: default_engine,
            }),
            fallback_id: RwLock::new(None),
        }
    }

    /// Register (or replace) a backend by its `BackendId`.
    pub fn register(&self, engine: Arc<dyn SpeechEngine>) {
        let id = engine.id();
        self.engines
            .write()
            .expect("engines lock poisoned")
            .insert(id.clone(), Arc::clone(&engine));
        self.last_used
            .write()
            .expect("last_used lock poisoned")
            .insert(id.clone(), Instant::now());

        // If the replaced engine is currently active, hot-swap the active slot too.
        if self.active.load().engine.id() == id {
            self.active.store(Arc::new(ActiveSlot { engine }));
        }
    }

    /// Atomically hot-swap the active default backend.
    pub fn set_active(&self, id: &BackendId) -> Result<()> {
        let engine = self
            .get(id)
            .ok_or_else(|| AgamError::Asr(format!("backend '{id}' is not registered")))?;
        self.active.store(Arc::new(ActiveSlot { engine }));
        Ok(())
    }

    /// Configure the fallback backend ID used on errors or unsupported languages.
    pub fn set_fallback(&self, id: &BackendId) -> Result<()> {
        if self.get(id).is_none() {
            return Err(AgamError::Asr(format!(
                "fallback backend '{id}' is not registered"
            )));
        }
        *self.fallback_id.write().expect("fallback lock poisoned") = Some(id.clone());
        Ok(())
    }

    /// Current active default backend (lock-free read via `ArcSwap`).
    pub fn active(&self) -> Arc<dyn SpeechEngine> {
        Arc::clone(&self.active.load().engine)
    }

    /// Current fallback backend if configured and registered.
    pub fn fallback(&self) -> Option<Arc<dyn SpeechEngine>> {
        let id = self
            .fallback_id
            .read()
            .expect("fallback lock poisoned")
            .clone()?;
        self.get(&id)
    }

    /// Lookup a registered backend by ID.
    pub fn get(&self, id: &BackendId) -> Option<Arc<dyn SpeechEngine>> {
        self.engines
            .read()
            .expect("engines lock poisoned")
            .get(id)
            .cloned()
    }

    /// List all registered backend IDs.
    pub fn list_ids(&self) -> Vec<BackendId> {
        let mut ids: Vec<BackendId> = self
            .engines
            .read()
            .expect("engines lock poisoned")
            .keys()
            .cloned()
            .collect();
        ids.sort_by(|a, b| a.0.cmp(&b.0));
        ids
    }

    /// Resolve preferred backend for an application using `AsrConfig::per_app`.
    pub fn resolve_for_app(
        &self,
        cfg: &AsrConfig,
        app_name: Option<&str>,
    ) -> Arc<dyn SpeechEngine> {
        if let Some(app) = app_name {
            let wanted = BackendId::from(cfg.backend_for_app(app));
            if let Some(engine) = self.get(&wanted) {
                return engine;
            }
        }
        let default_id = BackendId::from(cfg.default.as_str());
        self.get(&default_id).unwrap_or_else(|| self.active())
    }

    /// Resolve an available engine supporting `lang`, preferring dedicated language packs
    /// (e.g. `tinyasr-ta`, `tinyasr-hi`) over generic multilingual fallbacks.
    pub async fn find_available_for_language(
        &self,
        lang: &str,
        exclude: &BackendId,
    ) -> Option<Arc<dyn SpeechEngine>> {
        let candidates: Vec<(BackendId, Arc<dyn SpeechEngine>)> = {
            let engines = self.engines.read().expect("engines lock poisoned");
            engines
                .iter()
                .filter(|(id, _)| *id != exclude)
                .map(|(id, e)| (id.clone(), Arc::clone(e)))
                .collect()
        };
        let mut specific_match: Option<Arc<dyn SpeechEngine>> = None;
        let mut mul_match: Option<Arc<dyn SpeechEngine>> = None;
        for (id, eng) in candidates {
            let caps = eng.capabilities();
            if !supports_language(&caps.supported_languages, lang) {
                continue;
            }
            if !eng.is_available().await {
                continue;
            }
            let is_wildcard = caps.supported_languages.is_empty()
                || caps
                    .supported_languages
                    .iter()
                    .any(|l| l == "*" || l.eq_ignore_ascii_case("mul"));
            if !is_wildcard {
                // Prefer TinyASR language pack when multiple specific engines exist.
                if id.as_str().starts_with("tinyasr-") {
                    return Some(eng);
                }
                if specific_match.is_none() {
                    specific_match = Some(eng);
                }
            } else if mul_match.is_none() {
                mul_match = Some(eng);
            }
        }
        specific_match.or(mul_match)
    }

    /// Resolve the best engine for starting a streaming session (honoring per-app routing
    /// and language-specific pack selection).
    pub async fn resolve_for_stream(
        &self,
        cfg: &AsrConfig,
        app_name: Option<&str>,
        language: Option<&str>,
    ) -> Arc<dyn SpeechEngine> {
        let primary = self.resolve_for_app(cfg, app_name);
        if let Some(req_lang) = language.or(cfg.language.as_deref())
            && !supports_language(&primary.capabilities().supported_languages, req_lang)
            && let Some(alt) = self
                .find_available_for_language(req_lang, &primary.id())
                .await
        {
            return alt;
        }
        primary
    }

    /// Pre-route if caller explicitly requests a language the primary engine does not support.
    async fn reroute_for_language(
        &self,
        cfg: &AsrConfig,
        primary: Arc<dyn SpeechEngine>,
        req_lang: &str,
    ) -> Arc<dyn SpeechEngine> {
        let primary_caps = primary.capabilities();
        if supports_language(&primary_caps.supported_languages, req_lang) {
            return primary;
        }
        if let Some(alt) = self
            .find_available_for_language(req_lang, &primary.id())
            .await
        {
            tracing::info!(
                primary = %primary.id(),
                selected = %alt.id(),
                language = req_lang,
                "pre-routing ASR request to language-capable engine"
            );
            return alt;
        }
        if let Some(fb) = self.resolve_fallback(cfg, &primary.id()) {
            tracing::info!(
                primary = %primary.id(),
                fallback = %fb.id(),
                language = req_lang,
                "pre-routing ASR request to fallback for unsupported language"
            );
            return fb;
        }
        primary
    }

    /// Resolve fallback backend from either `AsrConfig::fallback` or the registry fallback.
    fn resolve_fallback(
        &self,
        cfg: &AsrConfig,
        exclude: &BackendId,
    ) -> Option<Arc<dyn SpeechEngine>> {
        let cfg_fb = BackendId::from(cfg.fallback.as_str());
        if cfg_fb != *exclude
            && let Some(engine) = self.get(&cfg_fb)
        {
            return Some(engine);
        }
        if let Some(reg_fb) = self.fallback()
            && reg_fb.id() != *exclude
        {
            return Some(reg_fb);
        }
        None
    }

    fn touch(&self, id: &BackendId) {
        self.last_used
            .write()
            .expect("last_used lock poisoned")
            .insert(id.clone(), Instant::now());
    }

    /// Transcribe audio using per-app routing, hotword biasing passthrough,
    /// and automatic fallback on error or unsupported language.
    pub async fn transcribe_with_routing(
        &self,
        cfg: &AsrConfig,
        app_name: Option<&str>,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
    ) -> Result<Transcript> {
        self.transcribe_with_routing_cancellable(
            cfg,
            app_name,
            samples,
            sample_rate,
            opts,
            Arc::new(std::sync::atomic::AtomicBool::new(false)),
        )
        .await
    }

    /// Same as [`transcribe_with_routing`](Self::transcribe_with_routing) with a cooperative
    /// cancellation flag passed down into engines supporting mid-inference abort.
    pub async fn transcribe_with_routing_cancellable(
        &self,
        cfg: &AsrConfig,
        app_name: Option<&str>,
        samples: &[f32],
        sample_rate: u32,
        opts: &AsrOptions,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<Transcript> {
        let mut effective_opts = opts.clone();
        if effective_opts.language.is_none() {
            effective_opts.language.clone_from(&cfg.language);
        }
        // Build initial_prompt with hotwords when caller supplied hotwords but no prompt.
        if effective_opts.initial_prompt.is_none() && !effective_opts.hotwords.is_empty() {
            effective_opts.initial_prompt = Some(effective_opts.hotwords.join(", "));
        }

        let mut primary = self.resolve_for_app(cfg, app_name);

        // Pre-route if caller explicitly requests a language the primary engine does not support.
        if let Some(req_lang) = effective_opts.language.as_deref() {
            primary = self.reroute_for_language(cfg, primary, req_lang).await;
        }

        let primary_id = primary.id();
        self.touch(&primary_id);

        let primary_result = if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(AgamError::Cancelled);
        } else if primary.is_available().await {
            primary
                .transcribe_cancellable(samples, sample_rate, &effective_opts, Arc::clone(&cancel))
                .await
        } else {
            Err(AgamError::Asr(format!(
                "backend '{primary_id}' is unavailable"
            )))
        };

        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return Err(AgamError::Cancelled);
        }

        match primary_result {
            Ok(mut transcript) => {
                // If engine didn't populate language, run `whatlang` text detection.
                if transcript.language.is_none() && transcript.text.trim().len() >= 12 {
                    transcript.language = detect_iso639_1(&transcript.text);
                }
                // Post-check: if detected language is unsupported by primary, re-run on fallback.
                if let Some(det_lang) = transcript.language.as_deref()
                    && !supports_language(&primary.capabilities().supported_languages, det_lang)
                    && let Some(fb) = self.resolve_fallback(cfg, &primary_id)
                    && fb.is_available().await
                {
                    tracing::info!(
                        primary = %primary_id,
                        fallback = %fb.id(),
                        detected_lang = det_lang,
                        "re-routing ASR request to fallback after language detection"
                    );
                    self.touch(&fb.id());
                    if let Ok(fb_tx) = fb
                        .transcribe_cancellable(
                            samples,
                            sample_rate,
                            &effective_opts,
                            Arc::clone(&cancel),
                        )
                        .await
                    {
                        return Ok(fb_tx);
                    }
                }
                Ok(transcript)
            }
            Err(AgamError::Cancelled) => Err(AgamError::Cancelled),
            Err(err) => {
                tracing::warn!(
                    primary = %primary_id,
                    error = %err,
                    "primary ASR backend failed; attempting fallback"
                );
                let Some(fb) = self.resolve_fallback(cfg, &primary_id) else {
                    return Err(err);
                };
                if !fb.is_available().await {
                    return Err(err);
                }
                self.touch(&fb.id());
                fb.transcribe_cancellable(samples, sample_rate, &effective_opts, cancel)
                    .await
            }
        }
    }

    /// Unload any registered backends that have been idle for at least `idle_after`.
    /// Returns the IDs of backends for which `unload()` succeeded.
    pub async fn unload_idle(&self, idle_after: Duration) -> Vec<BackendId> {
        let now = Instant::now();
        let candidates: Vec<(BackendId, Arc<dyn SpeechEngine>)> = {
            let last_used = self.last_used.read().expect("last_used lock poisoned");
            let engines = self.engines.read().expect("engines lock poisoned");
            engines
                .iter()
                .filter_map(|(id, engine)| {
                    let ts = last_used.get(id).copied()?;
                    if now.duration_since(ts) >= idle_after {
                        Some((id.clone(), Arc::clone(engine)))
                    } else {
                        None
                    }
                })
                .collect()
        };

        let mut unloaded = Vec::new();
        for (id, engine) in candidates {
            match engine.unload().await {
                Ok(()) => unloaded.push(id),
                Err(e) => tracing::warn!(backend = %id, error = %e, "idle unload failed"),
            }
        }
        unloaded
    }
}

/// Check whether `supported` includes `lang` (empty list or `"*"` / `"mul"` means any language).
pub fn supports_language(supported: &[String], lang: &str) -> bool {
    if supported.is_empty() {
        return true;
    }
    let req = lang.trim().to_ascii_lowercase();
    let req_short = req.split(['-', '_']).next().unwrap_or(&req);
    supported.iter().any(|s| {
        let sl = s.trim().to_ascii_lowercase();
        sl == "*" || sl == "mul" || sl == req || sl == req_short
    })
}

/// Detect approximate ISO 639-1 two-letter language code from text using `whatlang`.
pub fn detect_iso639_1(text: &str) -> Option<String> {
    let info = whatlang::detect(text)?;
    if !info.is_reliable() {
        return None;
    }
    let code = match info.lang() {
        Lang::Eng => "en",
        Lang::Spa => "es",
        Lang::Fra => "fr",
        Lang::Deu => "de",
        Lang::Por => "pt",
        Lang::Ita => "it",
        Lang::Rus => "ru",
        Lang::Cmn => "zh",
        Lang::Jpn => "ja",
        Lang::Kor => "ko",
        Lang::Hin => "hi",
        Lang::Ara => "ar",
        Lang::Nld => "nl",
        Lang::Pol => "pl",
        Lang::Swe => "sv",
        Lang::Tur => "tr",
        Lang::Ukr => "uk",
        Lang::Vie => "vi",
        _ => info.lang().code(),
    };
    Some(code.to_string())
}
