# Agam Backend ↔ UI Contract (Telegram TinyASR Integration)

Branch: `feat/tinyasr-integration` (isolated from `D:\AGAM-redesign` / `redesign/experience`).  
`crates/agam-ui/` was **not** modified on this branch. All existing public types and enum variants remain 100% backward-compatible.

---

## 1. Centralized Recommendation & Defaults

- **Single source of truth:** `crates/agam-models/src/catalog.toml` marks **`tinyasr-en`** as `recommended = true` (and `whisper-base` as `recommended = false`).
- **Config default:** `AsrConfig::default()` is now:
  - `default: "tinyasr-en"`
  - `fallback: "whisper-base"`
  - Existing user `config.toml` files pointing to `"whisper-base"` (or any other Whisper/cloud ID) continue to load and operate unchanged.
- **Rust helpers in `agam-models`:**
  - `ModelCatalog::recommended(ModelKind::Asr) -> Option<&ModelSpec>`
  - `ModelCatalog::recommended_id(ModelKind::Asr) -> Option<&str>`
  - `ModelCatalog::recommended_for_language(ModelKind::Asr, lang: &str) -> Option<&ModelSpec>` (maps e.g. `"ta"` → `tinyasr-ta`, `"hi-Deva"` → `tinyasr-hi`)
  - `agam_models::recommended_asr_model_id() -> &'static str`

---

## 2. Additive Public Struct Fields

### `agam_models::ModelSpec`
All pre-existing fields are preserved. Added `#[serde(default)]` fields:
| Field | Type | Semantics |
|---|---|---|
| `compression` | `Option<String>` | `"gzip"` for official `.tzf.gz` / `.bin.gz` / `.tpar.gz` archives; `None` for raw files. |
| `requires` | `Vec<String>` | Prerequisite catalog IDs (e.g. `["silero-vad-v5"]` for all `tinyasr-*` ASR/LID packs). |
| `archive_size_bytes` | `u64` | Exact compressed `.gz` download size (`0` when uncompressed). `size_bytes` mirrors transfer size for display; `ModelStatus::Installed { size_bytes }` reports actual unpacked bytes on disk. |
| `engine_kind` | `String` | `"tinyasr"`, `"whisper"`, `"sherpa"`, `"vad"`, `"lid"`, `"punctuation"`, or `"diarization"`. |
| `streaming` | `bool` | `true` for backends supporting real-time partial transcripts. |

*(No new `ModelKind` variants were added, keeping exhaustive `match` statements in `agam-ui` intact.)*

### `agam_models::DownloadProgress` & `DownloadPhase`
- Added `#[serde(default)] pub phase: DownloadPhase` (`Downloading` | `Verifying` | `Unpacking`).
- `AgamEvent::ModelDownloadProgress` enum variant was intentionally left unchanged to avoid breaking exhaustive destructuring in `crates/agam-ui/src/lib.rs:2329`.

### `agam_engine::EngineStatus`
- Added `pub active_asr_streaming: bool` (true when the active ASR engine reports `capabilities().streaming == true`, letting the overlay pill decide whether to widen for live partial text).

### `agam_core::AsrConfig`
All pre-existing fields are preserved. Added `#[serde(default)]` fields:
- `threads: Option<usize>` (`None` = auto physical cores, clamped `2..=4` for TinyASR)
- `beam_size: Option<usize>` (`None` = engine default `4`)
- `low_cpu: bool` (default `false`)
- `streaming_partials: bool` (default `true`)

---

## 3. Model Manager Behavior

- **Fast O(1) `status()` / `list_statuses()`:** Uses a `.verified.json` sidecar stamp (`size_bytes`, `mtime`, `archive_sha256`, `unpacked_sha256`) instead of re-hashing hundreds of megabytes on every UI refresh or 100 ms progress tick.
- **Explicit `verify(model_id)`:** Performs full cryptographic SHA-256 re-hashing of the file on disk.
- **Automatic dependency resolution:** `ModelManager::download("tinyasr-en", ...)` automatically downloads `silero-vad-v5` first if missing (cycle-safe, zero redundant download if already installed).
- **Atomic gzip unpacking:** Verifies the downloaded `.part` file against the pinned HuggingFace LFS `.gz` SHA-256 **before** decompressing to `<final>.unpacking` and atomically replacing `<final>`. Corrupt downloads never clobber an existing valid model.
- **Catalog hygiene note (official `dkaraush/tinyasr/models.json`):**
  - `tinyasr-eu-west` (`en-es-it-pt.tzf`) omits `en` because `tinyasr-en` (`en-ru-uk.tzf`) is the canonical English pack.
  - `tinyasr-indic` (`gu-bn-pa-si-or-as.tzf`) omits `bn` because upstream ships a separate `bn.tzf` model.

---

## 4. Streaming & Audio Events

- **`AgamEvent::Partial(String)`:** Emitted live while speaking from `TinyAsrEngine::start_stream()` (`committed + open + tail` formatted cleanly with `join` spacing handled).
- **Full-context second pass on release:** `AgamEngine::finalize_capture()` now calls `StreamingSession::finish()` (instead of `session.cancel()`), racing against `Cancel`/`Escape`/`Shutdown`. Batch routing runs only if streaming was disabled, unavailable, or errored.
- **`AgamEvent::AudioLevel(f32)`:** Fixed double `normalize_rms()` in `actor.rs`; values are now true normalized `0.0..=1.0` dBFS from `RmsMeter::push_latest()`.
- **Registered engine IDs (`available_asr_engines()`):** `tinyasr-en`, `tinyasr-ta`, `tinyasr-hi`, `tinyasr-indic`, `tinyasr-eu-west`, `tinyasr-fr-de`, plus existing `whisper-*`, `sherpa-*`, `cloud-*`.
- **Smart language routing:** When `opts.language` is explicitly set (e.g. `"ta"` or `"hi"`) and the active engine doesn't support it, `BackendRegistry` prefers an installed `tinyasr-*` language pack before falling back to `whisper-base`.

---

## 5. Remaining Hardcoded `"whisper-base"` Sites in `crates/agam-ui/` (For UI Redesign Agent)

These were intentionally left untouched on `feat/tinyasr-integration`:
1. `crates/agam-ui/src/lib.rs:385,414,416,472` — `on_download_recommended_model` hardcodes `"whisper-base"` and copy `"Whisper Base"`. Migrate to `catalog.recommended(ModelKind::Asr)`.
2. `crates/agam-ui/src/lib.rs:1401,1426,1460` — `on_download_model` mirrors progress only when `model_id == "whisper-base"`. Match `recommended_asr_model_id()` instead.
3. `crates/agam-ui/src/lib.rs:2665-2680` — `model_sort_key()` ranks `"whisper-base"` first. Sort by `spec.recommended`, then `spec.engine_kind == "tinyasr"`, then `size_bytes`.
4. `crates/agam-ui/src/models_vm.rs:11-20` — `DEFAULT_ASR_BACKENDS` starts with `"whisper-base"` (already overridden at runtime by `apps/agam/src/main.rs` via `available_asr_engines()`).
5. `crates/agam-ui/ui/hub.slint:45,86`, `settings.slint:23,30`, `home.slint:226`, `onboarding.slint:158` — update default strings & `"Download Whisper Base (141 MB)"` copy to reflect TinyASR (~32 MB compressed / ~39 MB with Silero VAD).

---

## 6. Headline Measured Numbers (Windows x64 Release, CPU-Only)

Full raw JSON: [`docs/perf/tinyasr_vs_whisper.json`](perf/tinyasr_vs_whisper.json).
- `short_command` (2.8 s): **`86.6 ms`** (TinyASR, WER `0.000`) vs `1,155.4 ms` (Whisper Base, WER `0.286`) — **`13.3× faster`**
- `note_30s` (39.0 s): **`577.3 ms`** (TinyASR, WER `0.092`) vs `3,541.6 ms` (Whisper Base, WER `0.079`) — **`6.1× faster`**
- `passage_5m` (300 s): **`7.08 s`** (TinyASR, WER `0.072`) vs `23.03 s` (Whisper Base, WER `0.042`) — **`3.3× faster`**
- Peak Private RAM (short/30s): **`106.0 MiB`** vs **`851.1 MiB`** — **`8.0× less RAM`**
- Disk Footprint (`tinyasr-en + silero-vad-v5` vs `whisper-base`): **`38.7 MiB`** (`31.9 MiB` gz download) vs **`141.1 MiB`** — **`3.6× smaller`**
- Tamil (`ta_fleurs` / `ta_indicvoices`): WER **`0.250` / `0.473`** (TinyASR-TA) vs `0.991` / `0.992` (Whisper Base)
- Hindi (`hi_fleurs` / `hi_indicvoices`): WER **`0.137` / `0.096`** (TinyASR-HI, Devanagari) vs `1.024` / `1.017` (Whisper Base, wrong Urdu/Arabic script)
- Tanglish (`Xinclix`): WER **`0.431` / CER `0.167`** (TinyASR-TA) vs `0.891` / `0.654` (Whisper Base)
