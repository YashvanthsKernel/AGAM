# Agam v1.4 — ASR ↔ UI Contract

This contract defines the data and event boundary between Agam's model/engine crates (`agam-models`, `agam-asr`, `agam-engine`, `agam-core`) and the Slint UI layer (`agam-ui`).

**Sources inspected (read-only):**
- Clean baseline worktree `D:\AGAM-redesign`: `crates/agam-models/src/{lib,catalog,manager}.rs`, `crates/agam-models/src/catalog.toml`, `crates/agam-core/src/types.rs`, `crates/agam-asr/src/lib.rs`, `crates/agam-engine/src/{lib,builder,actor}.rs`, `crates/agam-ui/src/{lib,models_vm}.rs`, `crates/agam-ui/ui/{types,overlay}.slint`.
- In-progress TinyASR branch diff in `D:\AGAM` (`feat/tinyasr-integration`, read-only via `git diff`): adds `tinyasr-*` catalog entries, `compression` / `requires` / `archive_size_bytes` on `ModelSpec`, `recommended_for_language` on `ModelCatalog`, and `TinyAsrEngine` (`crates/agam-asr/src/tinyasr.rs`).

> **Boundary rule:** `agam-ui` never hard-codes model lists, sizes, engine kinds, or streaming flags. Every row in the Models screen and Onboarding Step 2 derives from `ModelCatalog` + runtime engine capabilities.

---

## 1. Model Descriptor Consumed by UI

### 1.1 Existing `agam-models::ModelSpec`

| Field | Baseline (`redesign/experience`) | TinyASR branch (`feat/tinyasr-integration`) | UI use |
|---|---|---|---|
| `id: String` | ✅ | ✅ | Stable key, action dispatch (`download`, `activate`, `delete`) |
| `display_name: String` | ✅ | ✅ | Primary model row label |
| `kind: ModelKind` | ✅ (`Asr`, `Vad`, `Llm`, `Diarization`, `Punctuation`) | ✅ | Filter/group helper & badge fallback |
| `version: String` | ✅ | ✅ | Optional meta tooltip/detail |
| `download_url: String` | ✅ | ✅ | Unused by UI |
| `sha256: String` / `sha256_verified: bool` | ✅ | ✅ | Honest verification indicator |
| `size_bytes: u64` | ✅ | ✅ | Formatted via `format_bytes` (note: on TinyASR entries currently equals compressed size — see §5) |
| `archive_size_bytes: u64` | ❌ | ✅ (`0` when uncompressed) | Show download transfer size when `> 0` |
| `compression: Option<String>` | ❌ | ✅ (`Some("gzip")` for TinyASR) | Show `"unpacking"` phase after download |
| `requires: Vec<String>` | ❌ | ✅ (e.g. `["silero-vad-v5"]`) | Show dependency note (e.g. `"Includes Silero VAD v5, 2.2 MB"`) |
| `min_vram_mb: u32` | ✅ | ✅ | Optional hardware hint |
| `license: String` | ✅ | ✅ | Metadata / About |
| `languages: Vec<String>` | ✅ | ✅ | Grouping on Models screen & language picker in Onboarding Step 2 |
| `recommended: bool` | ✅ | ✅ | Highlight recommended card |
| `experimental: bool` | ✅ | ✅ | Quarantine badge; exclude from default recommendations |
| `filename: String` / `files: Vec<String>` | ✅ | ✅ | Unused by UI |

**TinyASR catalog helpers added on `feat/tinyasr-integration`:**
- `ModelCatalog::recommended_id(kind: ModelKind) -> Option<&str>`
- `ModelCatalog::recommended_for_language(kind: ModelKind, lang: &str) -> Option<&ModelSpec>` (exact match → base subtag match → `"mul"` fallback, skipping `experimental`)
- `recommended_asr_model_id() -> &'static str`

**TinyASR v10 models on `feat/tinyasr-integration` (`compression = "gzip"`, `sha256_verified = true`, `requires = ["silero-vad-v5"]`, `Apache-2.0`):**

| ID | Display name | Kind | Transfer size | Languages | Streaming |
|---|---|---|---|---|---|
| `tinyasr-en` | TinyASR English / RU / UK (INT4) | `asr` | 33.4 MB | `en`, `ru`, `uk` | ✅ (`TinyAsrEngine::capabilities().streaming == true`) |
| `tinyasr-ta` | TinyASR Tamil / TE / KN / ML (INT4) | `asr` | 38.7 MB | `ta`, `te`, `kn`, `ml` | ✅ |
| `tinyasr-hi` | TinyASR Hindi / MR / UR (INT4) | `asr` | 31.8 MB | `hi`, `hi-Deva`, `mr`, `mr-Deva`, `ur` | ✅ |
| `tinyasr-indic` | TinyASR Indic GU / PA / SI / OR / AS (INT4) | `asr` | 38.3 MB | `gu`, `pa`, `si`, `or`, `as` | ✅ |
| `tinyasr-eu-west` | TinyASR ES / IT / PT (INT4) | `asr` | 32.2 MB | `es`, `it`, `pt` | ✅ |
| `tinyasr-fr-de` | TinyASR FR / DE (INT4) | `asr` | 32.3 MB | `fr`, `de` | ✅ |
| `tinyasr-lid` | TinyLID Spoken Language Detector (INT4) | `vad` | 3.9 MB | `mul` | — |
| `tinyasr-par` | TinyPar Paragraph Formatter | `punctuation` | 0.7 MB | `mul` | — |

### 1.2 Target UI Descriptor (`ModelItem` in `types.slint` / `models_vm.rs`)

Current `types.slint` `ModelItem` has: `id`, `display-name`, `kind-label`, `size-label`, `status-label`, `installed`, `downloading`, `corrupt`, `recommended`, `progress`.

Target v1.4 UI view model fields (derived from `ModelSpec` + `ModelStatus` + runtime active/streaming state — **no hard-coded model IDs**):

| UI Field | Type | Source |
|---|---|---|
| `id` | `string` | `ModelSpec::id` |
| `display_name` | `string` | `ModelSpec::display_name` |
| `languages` | `[string]` / grouped header | `ModelSpec::languages` |
| `size_bytes` / `size_label` | `u64` / `string` | Download size: `archive_size_bytes` if `> 0`, else `size_bytes`; installed disk size: `ModelStatus::Installed { size_bytes }` |
| `engine_kind` | `"tinyasr" \| "whisper" \| "sherpa" \| "vad" \| "lid" \| "punctuation" \| "diarization" \| "cloud"` | Confirmed `ModelSpec::engine_kind: String` (see §4); temporary fallback: prefix match (`whisper-`, `tinyasr-`, `sherpa-`, `cloud-`) inside `models_vm.rs` only |
| `streaming` | `bool` | Confirmed `ModelSpec::streaming: bool` (see §4) + runtime `EngineStatus::active_asr_streaming` |
| `recommended_for` | `[string]` / `bool` | `ModelSpec::recommended` + `ModelCatalog::recommended_for_language` |
| `state` | `"available" \| "downloading" \| "verifying" \| "installed" \| "active" \| "failed"` | `ModelStatus` + active ASR ID + download/verify phase |
| `progress` | `float` (`0.0..=1.0`) | `downloaded / total` |
| `speed_label` / `accuracy_label` | `string` (optional) | Proposed additive descriptor metadata (omit badge if empty) |
| `error_message` | `string` | On `"failed"` / `Corrupt`, shown inline with **Retry** |

**Important UI state distinction:**
- `available` = `ModelStatus::NotInstalled`
- `downloading x%` = `ModelStatus::Downloading { downloaded, total }` (with `archive_size_bytes` fallback)
- `verifying` = SHA-256 check and/or gzip unpack phase before atomic rename
- `installed` = `ModelStatus::Installed { path, size_bytes }` (and not currently active)
- `active` = installed **and** `id == EngineStatus::active_asr`
- `failed` = download/verify error or `ModelStatus::Corrupt { reason }` (enables **Retry** and **Delete**)

Note: `DEFAULT_ASR_BACKENDS` in `crates/agam-ui/src/models_vm.rs` currently hard-codes 8 IDs (`whisper-*`, `cloud-*`) and omits `tinyasr-*`. Replace it with descriptor-driven enumeration from `ModelCatalog` + registered cloud backends during Phase 2.

---

## 2. Events Consumed by `handle_engine_event`

Existing enum: `agam_core::AgamEvent` (there is no separate `EngineEvent` type — `EngineHandle::subscribe()` yields `AgamEvent`).

### 2.1 Existing Events & UI Mapping

| `AgamEvent` variant | Current fields | Current UI behavior | v1.4 UI behavior |
|---|---|---|---|
| `StateChanged` | `{ state: DictationState, mode: DictationMode }` | Updates `pill_state`, `status_text`, `show_cancel`, `is_active`, `state_label`, `step3_done` | Same + drives zero-idle-animation rule (overlay hidden when `Idle`) and `Done` green check for **600 ms** then fade |
| `AudioLevel` | `(f32)` | Clamps `0..=1`, updates overlay waveform & Hub `mic_level` | Drives **7 yellow bars** in overlay pill and **Onboarding Step 3** live RMS visualiser (**gated to Step 3 only**). Note: `feat/tinyasr-integration` fixes double `normalize_rms` on `AudioLevel`, so UI must consume it as-is without re-normalizing. |
| `Partial` | `(String)` | Sets `overlay.partial_text` unconditionally | Driven live from `TinyAsrEngine` streaming sessions (`committed + open + tail`), while `finalize_capture()` calls `session.finish()` (full-context second pass). **Only widen overlay pill (to ≤520 px, single-line tail)** when active engine reports `streaming == true` |
| `Final` | `{ id, asr_text, cleaned_text, final_text, engine, llm_engine, lat_total_ms }` | Refreshes Home + History; sets pill `"done"` and `partial_text = final_text` | Refresh Home + History; trigger `Done` 600 ms check + fade; **Onboarding Step 5** completes iff `final_text.split_whitespace().count() >= 1` while on Step 5 |
| `Inserted` | `{ outcome: PasteOutcome }` | Plays `SoundCue::Paste` for `Pasted`/`Typed` | **Onboarding Step 6** needs target process name (see §4) to verify `target_process != "agam.exe"` |
| `Error` | `{ stage, message }` | Shows red pill (3 s timer), sets `asr_ready = false` when `stage == "asr_unavailable"` | Truncate pill message to **≤40 chars** (currently 44 in `lib.rs:2249`); clicking pill opens Hub |
| `BackendSwitched` | `{ kind: BackendKind, id }` | Updates `active_asr` / `active_llm` | Also updates `active_asr_streaming` flag & Models screen `active` badge |
| `ModelDownloadProgress` | `{ model_id, downloaded, total }` | Inserts `ModelStatus::Downloading` into `state.model_progress` **but never pushes an immediate UI refresh!** | Push throttled progress updates directly to `HubWindow` (Models list + persistent **Onboarding top-bar download indicator**) |
| `DictionarySuggestion` | `{ phrase, replacement }` | Appends suggestion, refreshes Dictionary | Same |
| `MeetingDetected` | `{ app }` | Sets `meeting_feedback` text | Same |

### 2.2 Streaming Partial-Transcript Contract (Overlay Pill)

- **Gate:** `overlay.streaming-enabled` (or `overlay.supports-streaming`) must be driven by the active engine's `AsrCaps::streaming` (`true` for `TinyAsrEngine`, `DeepgramStreamEngine`, `MockSpeechEngine`; `false` for `WhisperEngine`, `OpenAiCompatCloudEngine`, `SherpaParakeetEngine`, `SherpaMoonshineEngine`).
- **Behavior when `streaming == true`:** On non-empty `AgamEvent::Partial(text)`, pill widens smoothly from `200×40` up to **`≤520×40`** (radius `14`), displaying a single-line trailing tail of `text` (ellipsis on left / clip start so newest spoken words stay visible).
- **Behavior when `streaming == false`:** Pill remains fixed at `200×40` showing the 7-bar RMS waveform during `Listening` and lavender dot trio during `Processing`.
- **Reset:** Clear `partial_text` and collapse back to `200×40` whenever `!dstate.is_active()` (after the 600 ms `Done` check completes or on cancel/error).

### 2.3 Download / Verify / Unpack Flow (Onboarding Step 2 & Models)

1. User clicks **Download** on a model card.
2. `ModelManager::download(id, progress_tx, cancel)` resolves any `spec.requires` dependencies first (e.g., `silero-vad-v5` before `tinyasr-*`).
3. Integrity & fast status on `feat/tinyasr-integration`: `ModelManager::status(id)` is **O(1)** via a `.verified.json` sidecar stamp; call explicit `ModelManager::verify(model_id)` for a full SHA-256 re-hash (e.g. from a "Verify" action or before trusting an already-present model on Onboarding Step 2). Atomic gzip verify + unpack runs before final rename.
4. **Onboarding Step 2 `Continue` unlocks** as soon as the download **starts** (honest async transition — user can continue to Mic & Shortcut while downloading).
5. **Top-bar download progress** persists across Steps 3–6 until completion or failure.
6. **Step 2 status becomes `done`** *only* when: model file exists on disk, SHA-256 is verified (including archive decompression for `compression = Some("gzip")`), and the engine reports `asr_available == true` (ready).
7. If download or verification fails, emit failure reason, show inline error + **Retry**, and send an OS tray notification (notifications are reserved strictly for model download complete/failed and blocking errors).

### 2.4 Additive `AsrConfig` Fields on `feat/tinyasr-integration`

All `#[serde(default)]`:
- `threads: Option<usize>` — override TinyASR worker thread count (`None` auto-selects physical-core-friendly `2..=4`)
- `beam_size: Option<usize>` — full-context second-pass beam width (`1` = greedy, default `4`)
- `low_cpu: bool` — enable low-CPU live streaming schedule for low-power laptops
- `streaming_partials: bool` — default `true`; Settings/UI toggle to enable or disable live streaming partial text on the overlay pill

### 2.5 Hardcoded `"whisper-base"` / Backend List Spots to Replace in `agam-ui`

During Phase 2 (when wiring `agam_models::recommended_asr_model_id()` and descriptor-driven model lists), replace every hardcoded reference below:
- `crates/agam-ui/src/lib.rs`: lines `376`, `385`, `1401`, `1426`, `1460` (recommended model download/progress checks), `2667` (`model_sort_key`), `2673` (`whisper-base-en` sort rank).
- `crates/agam-ui/src/models_vm.rs`: lines `12`, `15` (`DEFAULT_ASR_BACKENDS`), `208`, `211` (`format_engine_tag`).
- `crates/agam-ui/ui/hub.slint`: lines `45` (`active-asr`), `86` (`asr-backends` default array).
- `crates/agam-ui/ui/settings.slint`: lines `23` (`asr-backends` default array), `30` (`active-asr`).

---

## 3. Existing `EngineStatus` Snapshot

`EngineHandle::status() -> EngineStatus`:
```rust
pub struct EngineStatus {
    pub state: DictationState,
    pub mode: DictationMode,
    pub active_asr: String,
    pub active_llm: String,
    pub recording_meeting: bool,
    pub asr_available: bool,
}
```
Notice `active_asr_streaming: bool` is **not** currently in `EngineStatus` — the UI cannot know at startup whether the active engine supports streaming partials without an additive field.

---

## 4. Confirmed Additive Changes (TinyASR Coordination)

### 4.1 Confirmed in `agam-models` / `agam-engine` (`feat/tinyasr-integration`, do NOT modify from UI branches)

All 3 additive proposals are **confirmed non-breaking** by the TinyASR agent:

1. **`ModelSpec` (`crates/agam-models/src/lib.rs`, `#[serde(default)]`):**
   - `pub engine_kind: String` — one of `"tinyasr"` | `"whisper"` | `"sherpa"` | `"vad"` | `"lid"` | `"punctuation"` | `"diarization"` (default empty string for legacy configs; UI never guesses from `id` prefixes once populated).
   - `pub streaming: bool` — default `false`, `true` for `tinyasr-*` (and any streaming model) so uninstalled models honestly display the **Streaming** badge.
   - *(Optional future)* `speed_tier` / `accuracy_tier` for descriptor-driven badges.
2. **`EngineStatus` (`crates/agam-engine/src/lib.rs`):**
   - `pub active_asr_streaming: bool` — populated from `asr_registry.active().capabilities().streaming`.
3. **`AgamEvent::ModelDownloadProgress` vs `agam_models::DownloadProgress`:**
   - `AgamEvent::ModelDownloadProgress` stays **unchanged** for backward compatibility.
   - `agam_models::DownloadProgress` adds `#[serde(default)] pub phase: DownloadPhase` (`Downloading` | `Verifying` | `Unpacking`) alongside `bytes_per_sec: u64`.
4. **Confirmed catalog semantics (intentional upstream):**
   - `tinyasr-eu-west` (`en-es-it-pt.tzf`) intentionally omits `en` (canonical English model is `tinyasr-en`).
   - `tinyasr-indic` (`gu-bn-pa-si-or-as.tzf`) intentionally omits `bn` (a separate `bn.tzf` exists upstream).
   - `archive_size_bytes` = compressed `.gz` download size; `size_bytes` = download size; `ModelStatus::Installed { size_bytes }` = unpacked disk size.
   - `tinyasr-ta` supports `ta` and unlocks **Tamil** and **Tamil + English** in Onboarding Step 2 with native local streaming.

> **Worktree compilation rule:** While working on `redesign/shell` and `redesign/screens`, continue compiling against clean `main`'s `agam-models` (no edits to `agam-models` / `agam-asr` / `agam-engine`). Keep adapter helpers in `models_vm.rs` / overlay state isolated so switching to `engine_kind`, `streaming`, `active_asr_streaming`, and `DownloadPhase` at merge time is a tiny drop-in.

### 4.2 For Onboarding Backend Signals (`agam-platform` / `agam-ui` only)

Per `DESIGN_DIRECTION.md`, these signals are owned by the onboarding worker (not TinyASR):
1. **Per-key modifier state events** from the global hotkey hook → drives real physical keycap illumination in Step 4.
2. **Injection result carrying `target_process: Option<String>`** (alongside `PasteOutcome`) → Step 6 checks `matches!(outcome, PasteOutcome::Pasted | PasteOutcome::Typed)` AND `target_process` is non-empty and ≠ `agam.exe`.
3. **Mic RMS stream gated to Step 3 visibility** → opens capture only while Step 3 is visible, closes immediately on navigate/hide, completes when RMS exceeds threshold for ≥300 ms of speech.
4. **Immediate UI push for `ModelDownloadProgress`** → `handle_engine_event` currently inserts into `UiState::model_progress` without notifying `HubWindow`; wire throttled push (`~100 ms`) to both Models and Onboarding top bar.
