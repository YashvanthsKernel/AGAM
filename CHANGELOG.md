# Changelog

All notable changes to Agam are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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
