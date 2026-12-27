# Agam

![Agam — On-device dictation for Windows](docs/assets/readme-banner.png)

**Website:** [yashvanthskernel.github.io/AGAM](https://yashvanthskernel.github.io/AGAM/) · **Latest Windows Release:** [Agam v1.3.2 (Unsigned)](https://github.com/YashvanthsKernel/AGAM/releases/latest)

Agam (அகம்) is a local-first, clean-room voice dictation, text-polish, and meeting-transcription desktop app built in pure Rust with a Slint UI. Your voice, transcripts, dictionary, notes, and meetings stay on your computer by default — with zero telemetry and zero account required.

## Highlights

- **Local Whisper built in by default:** Ships with static `whisper.cpp` (CPU, `/O2 /Ob2 /DNDEBUG`, portable `GGML_NATIVE=OFF`) and a guided 1-click model downloader (`whisper-base` recommended, plus `whisper-tiny-en`, `whisper-tiny`, `whisper-base-en`, `whisper-small`, and `whisper-turbo` — all SHA-256 verified). Optional CUDA GPU acceleration is available via `--features gpu-cuda`.
- **Global push-to-talk & hands-free dictation:** Low-level Windows hotkey hook with customizable presets (`Ctrl+Win` default, `Hold Caps Lock`, `Right Alt`, `Custom`), Start-menu suppression, focus-guarded paste across all 5 insertion paths, multi-format clipboard snapshot/restore, and abortable mid-transcribe/mid-refine `Escape` cancellation.
- **Deterministic cleanup + optional LLM refinement:** Filler/repeat removal, personal dictionary, snippets, voice commands, ITN, casing, and post-insert edit diffs; optional refinement via built-in `rules`, `off`, local `ollama`, `openai_compat`, or `gemini` with timeout and ±40% length guardrails.
- **Consumer-first Slint desktop UX:** Light/dark Brand Kit theme with bundled OFL-1.1 typography (`Inter`, `Manrope`, `JetBrains Mono`, `Noto Sans Tamil`), embedded 9-size `agam.ico` (`WINDOWS_GUI(2)` — zero console popup), responsive 2-column Home + FTS5 transcript sheet, 4-step interactive onboarding (real `cpal` mic check), real `rodio` WAV playback, event-driven zero-idle system tray, close-to-tray persistence, and a non-activating bottom-center overlay pill.
- **Fast local SQLite store & meeting assistant:** Single-writer WAL SQLite with FTS5 full-text search, local calendar-day streaks, retention pruning, crash-safe dual-stream chunked meeting recording, offline acoustic diarization, summarization, and Markdown export.

## Measured Performance (Windows 11 x64 Release)

Externally measured on Intel Core i5-13450HX, 15.71 GiB RAM, RTX 4050 Laptop GPU (CPU-only default build unless noted). Full controlled matrix and raw JSON: [docs/BENCHMARKS.md](docs/BENCHMARKS.md) & `docs/perf/phase2_matrix.json`.

| Metric | Measured Result | Notes |
| --- | --- | --- |
| Automated test suite | **161 passed, 0 failed** | `cargo test --workspace --locked` |
| Hub-open idle CPU (300 s soak) | **`1.243%`** (1 core, `0.0777%` 16T) | `0 B` idle disk write, `0%` GPU |
| Tray-only idle (300 s soak, `whisper-base`) | **`0.357%`** (1 core, **`80.94 MiB`** priv) | `554.4` handles, `0 B` disk write, `0%` GPU |
| Win32 `EDIT` paste-readback (`n=5`) | **`5/5` exact**, **`7.40 ms`** median | `Ctrl+V` → `WM_GETTEXT`, clipboard restored |
| 100-cycle engine stress | **`50/50`** exact inserts/cancels | `0.226 ms` median (`0.454 ms` p95) |
| 10k-row SQLite FTS5 search | **`0.550 ms`** median (`0.791 ms` p95) | `0` full table scans (`EXPLAIN QUERY PLAN`) |
| CPU Whisper `whisper-base` (`short_command`, 2.8 s) | **`1,483 ms`** (`8.9×` faster) | Fixed MSVC `/O2` vs `13.2 s` `/Od` in `v1.0.1` |
| CPU Whisper `whisper-base` (`note_30s`, 39 s) | **`2,960 ms`** (RTF **`0.076`**, WER **`0.092`**) | `GGML_NATIVE=OFF`, `no_timestamps=false` |
| CPU Whisper `whisper-base` (`passage_5m`, 300 s) | **`17.63 s`** (RTF **`0.059`**, WER **`0.048`**) | `7.3×` faster than `128.4 s` `/Od` |
| CPU Whisper `silence_2s` | **`0 ms`**, `""` | VAD silence short-circuit, zero hallucinations |
| Optional RTX 4050 CUDA (`--features gpu-cuda`) | **`128.4 ms`** p50 (`whisper-base`) | Separate opt-in GPU build (`495 MiB` VRAM) |

> **Snapshot note:** Git tags mark exact source commits (`v1.0.0`, `v1.3.1`, `v1.3.2`). Published Windows installers are built from a clean commit and labeled `(Unsigned)` until Authenticode signing is configured.
>
> **Honest language coverage status:** English (`en-US` synthetic SAPI fixtures) is measured above. **Indian English (`en-IN`), Tamil (`ta-IN`), and Tanglish** benchmarks remain **Pending** (no local `en-IN`/`ta-IN` TTS voices or physical speaker fixtures on the build host).

## Requirements

- **Windows 10/11 (x86_64)** (macOS and Linux platform modules are structured and feature-gated).
- **Microsoft Visual C++ 2015–2022 Redistributable (x64)** — required on bare Windows machines without developer tools (`agam.exe` / `agam-cli.exe` dynamically link `MSVCP140.dll`, `VCRUNTIME140.dll`, and `VCRUNTIME140_1.dll`).
- **Microphone** input device for dictation.
- **Build toolchain:** Rust `1.100.0` (pinned via `rust-toolchain.toml`), VS 2022 MSVC Build Tools, CMake, LLVM (`libclang.dll`). Optional CUDA builds additionally require the CUDA Toolkit. See [docs/TOOLCHAIN.md](docs/TOOLCHAIN.md).

## Privacy & Offline Behavior

- **Zero telemetry, zero accounts:** `telemetry_enabled = false` by default.
- **Local storage:**
  - Config: `%APPDATA%\agam\Agam\config\config.toml`
  - Database (note: `history.audio_opus` currently stores uncompressed PCM16 WAV), models, meetings, logs: `%LOCALAPPDATA%\agam\Agam\data\`
  - API keys (optional): OS credential vault (`keyring`, service `agam`) — never stored in `config.toml`.
- **Network integrity:** Zero outbound traffic during offline dictation. The 7 default catalog models all have `sha256_verified = true`; 4 unverified non-Whisper entries are quarantined behind `experimental = true`. Full details and complete removal commands: [PRIVACY.md](PRIVACY.md).

## Build & Package (Windows)

```powershell
# Verify formatting, lints, and full test suite
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked

# Run non-interactive diagnostics (isolated profile supported via --data-dir)
cargo run -p agam -- --headless-smoke

# Launch desktop Hub (or --tray-only)
cargo run -p agam -- --open-hub

# Build /O2, path-redacted release binaries + per-user NSIS installer (dist\v1.3.2\)
.\scripts\release-windows.ps1
```

See [docs/BUILD_AND_RUN.md](docs/BUILD_AND_RUN.md) for optional feature flags (`gpu-cuda`, `opus`, `silero-vad`, and the documented `asr-sherpa` Windows caveat) and [docs/RELEASE_RUNBOOK.md](docs/RELEASE_RUNBOOK.md) for signing and release procedures.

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
- **Bundled Fonts:** SIL Open Font License 1.1 ([OFL.txt](OFL.txt), [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
- **Brand Terms:** The Agam name, inward spiral mark, wordmark, and lockup artwork (`Agam-Brand-Kit/`) are **not** licensed under `MIT OR Apache-2.0`; brand usage terms are governed separately prior to public redistribution (see [docs/PROVENANCE.md](docs/PROVENANCE.md)).
- **Security & Contributing:** See [SECURITY.md](SECURITY.md) and [CONTRIBUTING.md](CONTRIBUTING.md).
