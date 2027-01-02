# Changelog

All notable changes to Agam are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [1.4.0] - 2027-01-02

### Added
- **Native Telegram TinyASR integration (`vendor/tinyasr`, commit `82df8aaa`, Apache-2.0):** Implemented `agam_asr::TinyAsrEngine` & `TinyAsrStreamSession` using the existing `SpeechEngine` / `StreamingSession` interfaces, supporting official INT4 `.tzf` models, real-time streaming partial transcripts (`committed + open + tail`) with full-context `beam=4` second-pass refinement on `finish()`, optional `tinypar` paragraphing, optional `tinylid` spoken-language detection, cooperative cancellation, and zero-contention lazy `unload()`.
- **8 verified TinyASR catalog models (`crates/agam-models/src/catalog.toml`):** Added `tinyasr-en`, `tinyasr-ta`, `tinyasr-hi`, `tinyasr-indic`, `tinyasr-eu-west`, `tinyasr-fr-de`, `tinyasr-lid`, and `tinyasr-par` (all pinned HuggingFace LFS SHA-256, `compression = "gzip"`, automatic `silero-vad-v5` dependency resolution via `requires`, plus additive `engine_kind` / `streaming` / `archive_size_bytes` fields).
- **Additive contract & CLI upgrades:** Added `ModelCatalog::{recommended_id, recommended_for_language}`, `recommended_asr_model_id()`, `DownloadPhase` on `DownloadProgress`, `EngineStatus::active_asr_streaming`, `AsrConfig::{threads, beam_size, low_cpu, streaming_partials}`, `agam-cli models verify` (full SHA-256 re-hash), `agam-cli bench` (`--tinyasr-model`, `--vad-model`, `--para-model`, `--lid-model`, `--lang`, `--beam`, `--low-cpu`, `--stream`, `agam_text::eval` WER/CER), and [`docs/TINYASR_UI_CONTRACT.md`](docs/TINYASR_UI_CONTRACT.md).
- **Warm Quiet Studio UI Redesign (`crates/agam-ui`):** Rebuilt the desktop UI with refined typography, 4 px spacing tokens, Light/Dark persistence (`Config::dark_mode`), `7`-step honest onboarding with real microphone RMS detection, physical keycap feedback, and external-app insertion verification, descriptor-driven Models catalog with TinyASR badges/download phases (`Downloading`/`Verifying`/`Unpacking`)/full SHA-256 `verify()`, streaming partial overlay pill gated to streaming backends, and `Reduce Motion` support (`SPI_GETCLIENTAREAANIMATION`).
- **Benchmarks (`docs/perf/tinyasr_vs_whisper.json`):** Measured `tinyasr-en` vs `whisper-base` (CPU `/O2`, `GGML_NATIVE=OFF`) plus 28 real human multilingual clips (`en_us`, `en_in` NPTEL, `ta` FLEURS/IndicVoices-R, `hi` FLEURS/IndicVoices-R, and `Tanglish` Xinclix).

### Fixed
- **REV-001 (Onboarding skip persistence):** Restarting after **Skip setup** with zero history items now lands on **Home** with the resume banner instead of forcibly reopening the full-window onboarding takeover.
- **REV-002 (`--config` path isolation):** Passing `--config <path>` now updates `AppPaths::{config_dir, config_file}` so runtime saves never leak into `%APPDATA%\agam\config.toml`.
- **TinyASR ↔ UI contract wiring:** Populated `ModelDescriptorExtras` directly from `ModelSpec`, synced `active_asr_streaming` to the overlay pill across startup/`refresh_engine_readiness`/`BackendSwitched`, cleared auto-downloaded dependency rows (`silero-vad-v5`) on completion/error, grouped `tinyasr-en` under `English`, and preferred streaming `tinyasr-ta` for Tanglish (`ta-en`).

### Verified (`v1.4.0` Release Gate)
- **Tests:** **`236/236` passed** (`234` unit/integration + `2` `tinyasr` doctests; `0` failed, `0` ignored); `cargo fmt --all -- --check` and 13-crate `cargo clippy --no-deps --all-targets --locked -- -D warnings` clean.

### Changed
- **Default recommended ASR switched to `tinyasr-en` (fallback `whisper-base`):** After head-to-head validation (`13.3×` faster short command, `6.1×` faster 30s note, `8.0×` less peak private RAM, `3.6×` smaller disk footprint, dramatically stronger Indian English / Tamil / Hindi / Tanglish accuracy). Existing user `config.toml` files pointing to `whisper-base` remain fully supported.
- **Speech pipeline optimizations:**
  - `agam-models`: O(1) `.verified.json` sidecar stamp in `status()`/`list_statuses()` (eliminates repeated full-file SHA-256 re-hashing on every UI tick) + atomic streaming gzip decompression (`flate2`).
  - `agam-audio`: Replaced `RmsMeter`'s O(N×W) `Vec::drain` with a circular ring buffer and zero-alloc `push_latest()`; added `VadFramer` (fixed 20 ms windows), shared `trim_silence_with_padding()`, and `SileroVad` buffer reuse (`TensorRef`).
  - `agam-asr`: Moved `WhisperEngine::ensure_loaded()` inside `spawn_blocking`, cached `(WhisperContext, WhisperState)`, offloaded `unload()`, and added TinyASR-first language routing in `BackendRegistry`.
  - `agam-engine`: Wired `StreamingSession::finish()` on stop instead of `session.cancel()`, fixed double `normalize_rms()` on `AudioLevel`, fixed meeting audio double-recording bug in `stop_meeting()`, offloaded `encode_wav()`, answered `GetStatus` during `wait_for_cancel()`, and prioritized `recommended_asr_model_id()` in `reconcile_asr_backend()`.

## [1.3.2] - 2026-12-27

### Fixed
- **AG-02 (NSIS uninstall while in tray):** Added graceful `AgamLifecycleWindow` `WM_CLOSE` shutdown loop (5 s wait + `taskkill` fallback) to `Section "Uninstall"` in `packaging/windows/agam.nsi` so uninstalling while parked in the tray cleanly closes Agam and removes `agam.exe`.
- **AG-03 (Isolated model CLI & safe downloads):** Added `--models-dir <PATH>` on `agam-cli models` subcommands and regression tests ensuring corrupt/mismatched downloads never overwrite valid installed models.
- **AG-04 (Focus-change & stale-completion guards):** Combined `GetForegroundWindow()` with `GetGUIThreadInfo` `hwndFocus` (`combine_target_ids`) to detect both window and child-control focus switches, and added monotonic `request_seq` fencing in `AgamEngine` to prevent stale async completions from mutating state or inserting delayed text.
- **AG-08 (Keyboard row reachability & recovery):** Added `FocusScope` keyboard reachability with visible focus rings on Home dictation row actions (`Play`/`Stop`, `Copy`, `Archive`, `Delete`), clean audio-absent states, mic-test stop on view leave, and actionable error recovery copy.
- **AG-09 (Crash-safe meeting recovery on startup):** Wired idempotent `ChunkedRecorder::recover()` at `AgamEngine::run()` startup with single-record persistence and crash-recovery metadata.

### Added
- **AG-07 (Multilingual evaluation scoring):** Added `agam_text::eval` (`normalize_english`, `word_error_rate`, Unicode-safe `character_error_rate`, `check_critical_tokens`) covering English, Tamil, Tanglish, numbers, negations, and identifiers.

### Changed
- **AG-05 & AG-10 (Docs, privacy honesty & public release workflow):** Clarified logical deletion vs forensic erasure in `PRIVACY.md` (`DELETE FROM history`, `history_ad` trigger clears FTS5, row WAV blob deleted without `PRAGMA secure_delete = ON` or `VACUUM`) and clarified opt-in cloud LLM usage; added missing `[1.3.1]` changelog entry; updated `README.md`, `docs/PROVENANCE.md`, `THIRD_PARTY_NOTICES.md`, `docs/RELEASE_RUNBOOK.md`, and `docs/SBOM.json` to `1.3.2`; updated `.github/workflows/release-windows.yml` to publish tagged releases publicly (`draft: false`, `prerelease: false`) with explicit `(Unsigned)` labeling and a `publish_public` toggle on `workflow_dispatch`.

### Verified (`v1.3.2` Release Gate)
- **Tests:** **`161/161` passed** (`cargo test --workspace --locked`, 0 failed, 0 ignored); `fmt` & `clippy -D warnings` clean.
- **5-minute tray-only idle soak (`--tray-only`, `whisper-base`):** **`0.357%`** 1-core (`0.0223%` 16T), `80.94 MiB` private RAM, `0 B` idle disk writes, `0%` GPU, zero leaks (`docs/perf/v132_benchmarks.json`).
- **Whisper `short_command.wav` & Win32 `EDIT` paste-readback:** `1,396 ms` p50 (`~1,405 ms` total release-to-visible-text), `5/5` exact matches, `7.40 ms` median `Ctrl+V` → `WM_GETTEXT`, clipboard sentinel restored.
- **Graceful tray uninstall:** `uninstall.exe /S` while parked in tray closed `AgamLifecycleWindow` cleanly (`EXE_REMOVED=True`, `OFL_REMOVED=True`, `DB_PRESERVED=True`, `STRAY_PROCS=0`).

## [1.3.1] - 2026-12-27

### Fixed
- **Global hotkey registration (`04d23bc`):** Wired `AgamEngine::register_hotkeys()` at startup and on `ReloadConfig` (previously `platform.hotkeys().register()` had zero call sites, preventing `WH_KEYBOARD_LL` from starting).
- **Windows `Alt` / `AltGr` / modifier release:** Added dummy `VK 0xE8` menu suppression for `Alt` and `Super`, stopped swallowing modifier `KEYUP` events, stripped synthetic `VK_LCONTROL` before `VK_RMENU` (`AltGr`), and added `HotkeyService::set_hold_threshold_ms`.
- **Model downloads & `silero-vad-v5` SHA-256:** Updated `silero-vad-v5` to verified upstream `v5.1.2` SHA-256 (`2623a2953f6ff3d2c1e61740c6cdb7168133479b267dfef114a4a3cc5bdd788f`), verified all 6 Whisper HF LFS digests, added RAII per-model in-flight download dedup + contextual file `io::Error` messages, instant UI `Downloading…` state, recommended-first model sorting, danger-colored error text, and 3 s overlay error feedback.

## [1.3.0] - 2026-12-27

### Added
- Root `OFL.txt` (SIL Open Font License 1.1) bundled in the Windows NSIS installer and `scripts/release-windows.ps1` staging allowlist.
- Quarantined the 4 unverified non-Whisper catalog entries (`sherpa-parakeet`, `sherpa-moonshine-base`, `pyannote-segmentation-3.0`, `wespeaker-resnet34`) behind `experimental = true` with a unit test enforcing verified SHA-256 digests on all 7 default models.

### Changed
- Updated `THIRD_PARTY_NOTICES.md`, `PRIVACY.md`, `docs/PROVENANCE.md`, `docs/SBOM.json`, `docs/RELEASE_RUNBOOK.md`, and `README.md` to accurately reflect bundled fonts (`Inter`, `Manrope`, `JetBrains Mono`, `Noto Sans Tamil`), dynamic VC++ Redistributable runtime requirements, uncompressed PCM16 WAV storage in `history.audio_opus`, separate Agam Brand Kit terms, and `https://github.com/YashvanthsKernel/AGAM`.
- Hardened `.github/workflows/release-windows.yml` by splitting `contents: write` into a dedicated `publish-draft` job so the build job runs strictly with `contents: read`.

## [1.2.0] - 2026-12-27

### Added
- Responsive 2-column elevated-sheet Home view (`980×660` default, `1080px` max width, clean 1-col collapse at `840×580`), dynamic-height dictation rows with hover/focus monochrome action buttons + 6s Undo delete toast, and clean-room `spiral-empty.svg`.
- 4-step interactive onboarding (speech model, real `cpal` mic check with 20-bar meter, guided first dictation, try-in-another-app) with persistent `onboarding_completed` flag.
- Real `rodio` WAV playback toggle on history rows, personalized `Config::user_name` greeting, local calendar-day `stats_streak_days()` / `stats_totals()` / `count_notes()`, non-empty transcript persistence guard, shortcut presets (`Ctrl+Win`, `Hold Caps Lock`, `Right Alt`, `Custom`), Hub keyboard shortcuts (`Ctrl+F`, `Ctrl+1..6`, `Esc`), and keychain `Saved`/`Remove` indicator.

### Fixed
- Eliminated redundant double trailing period after spoken punctuation voice commands (`agam-text`).
- Fixed right-edge horizontal clipping on narrow (`840px`) and default (`980px`) Home layouts and aligned `stats_totals` day boundary to local time.

## [1.1.0] - 2026-12-27

### Fixed
- **8.9× faster CPU Whisper:** Fixed `whisper-rs-sys 0.15.0` Windows Release builds defaulting to `/Od` by setting `CMAKE_C_FLAGS_RELEASE` / `CMAKE_CXX_FLAGS_RELEASE` to `"/O2 /Ob2 /DNDEBUG"` in `scripts/release-windows.ps1` and CI workflows (plus `CL.command.1.tlog` verification).
- Enabled portable `GGML_NATIVE="OFF"` for non-AVX2 x64 compatibility and preserved `no_timestamps = false` so multi-window (`>30s`) decoding remains intact (`note_30s` `0.092` WER in `2.96s`, `passage_5m` `0.048` WER in `17.6s`).
- Removed 3 unused static TTF fonts (`-270 KB`, `-15.5%` font payload) and enabled VAD silence short-circuit (`silence_2s` in `0 ms`, zero hallucinations) plus `(logical/2).clamp(2, 8)` thread scaling.

## [1.0.1] - 2026-12-26

### Added
- Windows GUI subsystem (`WINDOWS_GUI(2)`) with conditional `AttachConsole` for CLI flags, `--data-dir` profile isolation, and stderr ANSI gating.
- Hidden top-level unowned `AgamLifecycleWindow` handling sleep/resume, session lock/unlock, display change, second-instance Hub restore (`Agam.ShowHub`), and graceful NSIS upgrade quit (`WM_CLOSE` -> `ExplicitQuit`).
- Default local Whisper registration (`whisper-base` + `whisper-tiny-en`/`whisper-tiny`/`whisper-base-en` with verified HF SHA-256s), legacy config auto-fallback, blocked dictation when unavailable, actionable Home download banner, focus guards on all 5 insertion paths, abortable Whisper cancellation, live `WM_SETICON` title-bar icon, close-to-tray persistence, `--tray-only` autostart, and real `cpal` mic testing.

## [1.0.0] - 2026-12-26

### Changed
- Bumped workspace, PE `VERSIONINFO`, and Windows installer metadata to `1.0.0` (`apps/agam/build.rs` now reads `CARGO_PKG_VERSION*` dynamically).
- Updated repository and homepage URLs to `https://github.com/YashvanthsKernel/AGAM`.
- Hardened `release-windows.yml` NSIS discovery by adding `C:\Program Files (x86)\NSIS` to `GITHUB_PATH` after Chocolatey install.

### Added
- **Agam Brand Kit Identity & Theme:** Approved black inward spiral on `#FFEA58` yellow, multi-resolution `agam.ico` embedded into `agam.exe` (9 sizes), OFL-1.1 static fonts (`Manrope`, `Inter`, `Noto Sans Tamil`, `JetBrains Mono`), light/dark theme toggle synced with Win32 DWM title bar, dynamic push-to-talk keycaps, and quiet `#101010` floating pill with yellow real-input listening bars.
- **Performance & Reliability:** Event-driven `MenuEvent::set_event_handler` (zero idle tray polling), recording-only waveform timer, dirty-checked tray setters, lazy tab hydration, `Condvar`-parked hotkey ticker, `-66.0%` Hub-open idle CPU, audio xrun vs disconnect separation + full ring-buffer tail drain, `GetClipboardSequenceNumber()` & foreground-`HWND` insertion guards, reusable MTA UIA worker thread, indexed `stats_totals()` + SQLite V2 migration (`0.352 ms` FTS5 on 10k rows), and 130 passing unit/integration tests.
- **Packaging & OSS Release Readiness:** Per-user Windows NSIS installer script (`packaging/windows/agam.nsi`), release builder (`scripts/release-windows.ps1`) with `--remap-path-prefix` path redaction and SHA-256 manifest generation, GitHub Actions CI/draft-release workflows, `THIRD_PARTY_NOTICES.md`, CycloneDX-style `docs/SBOM.json`, `docs/PROVENANCE.md`, `docs/RELEASE_RUNBOOK.md`, `LICENSE-MIT`, `LICENSE-APACHE`, `CONTRIBUTING.md`, `SECURITY.md`, `PRIVACY.md`, and issue templates.

## [0.1.0] - 2026-12-26

### Added
- **Workspace & Core (`agam-core`):** 11-crate Rust workspace + desktop (`agam`) and headless CLI (`agam-cli`) apps, validated TOML config, OS-standard paths, structured rolling tracing logs.
- **Audio & Models (`agam-audio`, `agam-models`):** `cpal` mic capture, `rubato` resampling, lock-free `ringbuf` pipeline, RMS level meter, zero-dep `EnergyZcrVad`, optional `silero-vad` ONNX & `opus` codec, system loopback capture modules, 8-model embedded catalog, resumable SHA-256-verified downloader.
- **ASR (`agam-asr`):** Hot-swappable `BackendRegistry` with per-app routing, fallback chain, `whatlang` check, idle unload, OpenAI-compatible & Deepgram streaming cloud backends, feature-gated `asr-whisper` / `asr-whisper-cuda` / `asr-sherpa` integrations.
- **Text & LLM (`agam-text`, `agam-llm`):** Deterministic fillers/repeats/dictionary/snippets/voice-commands/ITN/casing/edit-diff pipeline; `RefinerRegistry` with `rules`, `off`, `ollama`, `openai_compat`, `gemini`, strict `minijinja` templates, timeout & ±40% length guardrails.
- **Storage & Meetings (`agam-store`, `agam-meeting`):** Single-writer WAL SQLite store with FTS5 sync triggers (<1 ms 10k-row search), retention pruning, stats/WPM; meeting detection, crash-safe chunked dual-stream recorder, acoustic diarization, summarization, and Markdown export.
- **Platform (`agam-platform`):** Windows `WH_KEYBOARD_LL` hotkey hook (tap/hold/double-tap/Start-menu suppression), UI Automation context, multi-format clipboard snapshot/restore, `SendInput` inserter, WASAPI mic activity monitor, OS `keyring`, autostart, single-instance guard, plus structured macOS/Linux modules.
- **Engine & CLI (`agam-engine`, `apps/agam-cli`):** Complete Tokio state-machine actor supporting Dictation, Polish (+ undo), Command, Scratchpad, hands-free VAD auto-stop, hot-swap, and meeting hooks; CLI commands for `transcribe`, `bench`, `refine`, `models`, `history`, and `config`.
- **Desktop UI (`agam-ui`, `apps/agam`):** Light-mode **Vellum Press** Slint 1.19 interface with bundled OFL-1.1 fonts (`Source Serif 4`, `Manrope`, `JetBrains Mono`), 12 clean-room SVG icons, 15 custom components, merged Home+History feed, 4-tab Settings, clickable Meeting speaker chips, Win32 DWM light title bar (`#FAF8F3`), non-activating morphing overlay pill, system tray (`tray-icon`), and procedural sound cues (`rodio`).
