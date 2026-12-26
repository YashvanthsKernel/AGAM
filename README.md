# Agam

![Agam — On-device dictation for Windows](docs/assets/readme-banner.png)

Agam (அகம்) is a local-first, clean-room voice dictation, text-polish, and meeting-transcription desktop app built in pure Rust with a Slint UI. Your voice, transcripts, dictionary, notes, and meetings stay on your computer by default — with zero telemetry and zero account required.

## Highlights

- **Global push-to-talk & hands-free dictation:** Low-level Windows hotkey hook (`Ctrl+Win` hold to dictate, double-tap for hands-free, `Ctrl+Shift+Win` for Polish, `Alt+Win+N` for Scratchpad, `Escape` to cancel) with Start-menu suppression, focus-safe paste, and multi-format clipboard snapshot/restore.
- **Pluggable ASR backends:** Hot-swappable `BackendRegistry` supporting per-app routing, hotwords, fallback chains, idle unload, OpenAI-compatible & Deepgram streaming cloud backends, and optional feature-gated local inference (`asr-whisper`, `asr-whisper-cuda`, `asr-sherpa`).
- **Deterministic cleanup + optional LLM refinement:** Filler/repeat removal, personal dictionary, snippets, voice commands, inverse text normalization (ITN), casing, and post-insert edit diff suggestions; optional refinement via built-in `rules`, `off`, local `ollama`, `openai_compat`, or `gemini` with timeout and ±40% length guardrails.
- **Fast local SQLite store & meeting assistant:** Single-writer WAL SQLite with FTS5 full-text search, retention pruning, WPM/time-saved tracking, meeting detection, crash-safe dual-stream chunked recording, offline acoustic diarization, summarization, and Markdown export.
- **Calm daylight/dark Slint UI:** Embedded typography (`Inter`, `Manrope`, `Noto Sans Tamil`, `JetBrains Mono`), clean-room SVG icons, embedded 9-size `agam.ico`, zero-idle event-driven system tray, and a non-activating bottom-center morphing overlay pill.

## Measured Performance (Windows 11 x64 Release)

Externally measured on Intel Core i5-13450HX, 15.71 GiB RAM, RTX 4050 Laptop GPU (CPU-only default build unless noted). Full methodology and raw JSON: [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

| Metric | Measured Result | Notes |
| --- | --- | --- |
| Automated test suite | **130 passed, 0 failed** | 28 suites (`cargo test --workspace`) |
| Hub-open idle CPU (60 s) | **`0.443%`** (1 core, **`-66.0%`** vs baseline) | Event-driven tray + `Condvar` hotkey thread |
| Tray-only idle RAM (60 s, `--tray-only`) | **`79.93 MiB`** private (**`-6.42 MiB`**) | `549.4` handles (`-42.0`), `0%` GPU |
| 100-cycle engine stress | **`50/50`** exact inserts/cancels | `0.177 ms` median (`0.377 ms` p95) |
| 10k-row SQLite FTS5 search | **`0.352 ms`** median (`0.526 ms` p95) | `0` full table scans (`EXPLAIN QUERY PLAN`) |
| 10k-row Home list / stats | **`0.419 ms`** / **`4.145 ms`** median | WAL mode, `5.84 MiB` DB |
| CPU Whisper `ggml-base.bin` (`passage_5m`, 300 s) | RTF **`0.428`**, raw WER **`0.048`** | `n_threads=6` (`128.38 s` wall time) |
| CPU Whisper `ggml-base.bin` (`note_30s`, 39 s) | RTF **`0.686`**, raw WER **`0.092`** | `26.74 s` wall time |

> **Honest CPU Whisper note:** Short clips (2–3 s) hit a ~16 s fixed 30 s mel-window CPU floor under `whisper.cpp` `ggml-base.bin` on CPU. Enable optional GPU/CUDA (`--features agam-asr/asr-whisper-cuda`) or a fast streaming/cloud backend for sub-second short-command latency. Full cold/warm launch numbers (including a font-decode launch regression flagged for subsetting) are reported transparently in [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

## Requirements

- **Windows 10/11 (x86_64)** (macOS and Linux platform modules are structured and feature-gated for cross-platform compilation).
- **Microphone** input device for dictation.
- **Build toolchain:** Rust `1.100.0` (pinned via `rust-toolchain.toml`), VS 2022 MSVC Build Tools. Optional native/CUDA features additionally require CMake, LLVM (`libclang.dll`), and optionally CUDA Toolkit. See [docs/TOOLCHAIN.md](docs/TOOLCHAIN.md).

## Privacy & Offline Behavior

- **Zero telemetry, zero accounts:** `telemetry_enabled = false` by default.
- **Local storage:**
  - Config: `%APPDATA%\agam\Agam\config\config.toml`
  - Database, models, meetings, logs: `%LOCALAPPDATA%\agam\Agam\data\`
  - API keys (optional): OS credential vault (`keyring`, service `agam`) — never stored in `config.toml`.
- **Outbound network:** Only when you explicitly download a model, enable cloud ASR, or select a remote/local LLM endpoint. Full details and removal commands: [PRIVACY.md](PRIVACY.md).

## Build & Package (Windows)

```powershell
# Verify formatting, lints, and full test suite
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Run non-interactive diagnostics
cargo run -p agam -- --headless-smoke

# Launch desktop Hub (or --tray-only)
cargo run -p agam -- --open-hub

# Build redacted release binaries + per-user NSIS installer (dist\v0.1.0\)
.\scripts\release-windows.ps1
```

See [docs/BUILD_AND_RUN.md](docs/BUILD_AND_RUN.md) for optional feature flags (`asr-whisper`, `asr-whisper-cuda`, `opus`, `silero-vad`, and the documented `asr-sherpa` Windows caveat) and [docs/RELEASE_RUNBOOK.md](docs/RELEASE_RUNBOOK.md) for signing and release procedures.

## CLI Quickstart (`agam-cli`)

```powershell
cargo run -p agam-cli -- config show
cargo run -p agam-cli -- models list
cargo run -p agam-cli -- models pull whisper-base
cargo run -p agam-cli -- refine "um so basically i think we should uh ship it period" --llm rules
cargo run -p agam-cli -- transcribe path\to\audio.wav --engine whisper-base
cargo run -p agam-cli -- bench --fixtures tests/fixtures --json
cargo run -p agam-cli -- history search "deploy" --limit 20
```

## Licensing & Brand Terms

- **Code License:** Dual-licensed under [MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE).
- **Bundled Fonts:** SIL Open Font License 1.1 (`crates/agam-ui/ui/fonts/`; see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
- **Brand Terms:** The Agam name, inward spiral mark, wordmark, and lockup artwork are **not** licensed under `MIT OR Apache-2.0`; brand usage terms are governed separately prior to public redistribution (see [docs/PROVENANCE.md](docs/PROVENANCE.md)).
- **Security & Contributing:** See [SECURITY.md](SECURITY.md) and [CONTRIBUTING.md](CONTRIBUTING.md).
