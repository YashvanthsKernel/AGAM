# Agam

![Agam — On-device dictation for Windows](docs/assets/readme-banner.png)

**Website:** [yashvanthskernel.github.io/AGAM](https://yashvanthskernel.github.io/AGAM/) · **Latest Windows Release:** [Agam v1.4.0 (Unsigned)](https://github.com/YashvanthsKernel/AGAM/releases/latest)

Agam (அகம்) is a local-first, clean-room voice dictation, text-polish, and meeting-transcription desktop app built in pure Rust with a Slint UI. Your voice, transcripts, dictionary, notes, and meetings stay on your computer by default — with zero telemetry and zero account required.

## Highlights

- **Telegram TinyASR built in as recommended default:** Native pure-Rust `vendor/tinyasr` (Apache-2.0, zero external deps, INT4 Zipformer/Zapformer RNN-T/TDT) with **real-time streaming partials + full-context `beam=4` second-pass refinement**, optional `tinypar` paragraphing, optional `tinylid` language detection, and individual verified language packs (`tinyasr-en` `31.9 MiB` gz / `36.5 MiB` unpacked, plus `tinyasr-ta`, `tinyasr-hi`, `tinyasr-indic`, `tinyasr-eu-west`, `tinyasr-fr-de` — auto-pulling `silero-vad-v5` `2.2 MiB`).
- **Whisper preserved as selectable fallback:** Static `whisper.cpp` (CPU `/O2 /Ob2 /DNDEBUG`, portable `GGML_NATIVE=OFF`) remains built in (`whisper-base` fallback, plus `whisper-tiny-en`, `whisper-tiny`, `whisper-base-en`, `whisper-small`, `whisper-turbo`, and optional `--features gpu-cuda`).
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
| **TinyASR-EN (`short_command`, 2.8 s, CPU)** | **`86.6 ms`** (`13.3×` faster than Whisper) | RTF **`0.031`**, WER **`0.000`** (`106 MiB` peak priv RAM) |
| **TinyASR-EN (`note_30s`, 39 s, CPU)** | **`577.3 ms`** (`6.1×` faster than Whisper) | RTF **`0.015`**, WER **`0.092`** (`106 MiB` peak priv RAM) |
| **TinyASR-EN (`passage_5m`, 300 s, CPU)** | **`7.08 s`** (`3.3×` faster than Whisper) | RTF **`0.024`**, WER **`0.072`** (`200 MiB` peak priv RAM) |
| **TinyASR-EN Disk (`+ silero-vad-v5`)** | **`38.7 MiB`** (`3.6×` smaller) | `31.9 MiB` gz download vs `141.1 MiB` Whisper Base |
| **Tamil (`ta_fleurs` / `ta_indicvoices`)** | WER **`0.250` / `0.473`** (`tinyasr-ta`) | vs `0.991` / `0.992` Whisper Base (`CER 0.051` on FLEURS) |
| **Hindi (`hi_fleurs` / `hi_indicvoices`)** | WER **`0.137` / `0.096`** (`tinyasr-hi`) | Devanagari vs Whisper Base `1.024` / `1.017` (wrong script) |
| **Tanglish (`Xinclix` code-switched)** | WER **`0.431`**, CER **`0.167`** (`tinyasr-ta`) | vs `0.891` / `0.654` Whisper Base |
| CPU Whisper `whisper-base` (`short_command`, 2.8 s) | **`1,155 ms`** (`851 MiB` peak priv) | Selectable fallback (`WER 0.286` on this clip, `0.042` on 5m) |
| CPU Whisper `whisper-base` (`note_30s`, 39 s) | **`3,542 ms`** (RTF **`0.091`**, WER **`0.079`**) | `GGML_NATIVE=OFF`, `no_timestamps=false` |
| CPU Whisper `whisper-base` (`passage_5m`, 300 s) | **`23.03 s`** (RTF **`0.077`**, WER **`0.042`**) | `921 MiB` peak priv RAM |
| CPU Whisper `silence_2s` | **`0 ms`**, `""` | VAD silence short-circuit, zero hallucinations |
| Optional RTX 4050 CUDA (`--features gpu-cuda`) | **`128.4 ms`** p50 (`whisper-base`) | Separate opt-in GPU build (`495 MiB` VRAM) |

> **Snapshot note:** Git tags mark exact source commits (`v1.0.0`, `v1.3.1`, `v1.3.2`, `v1.4.0`). Published Windows installers are built from a clean commit and labeled `(Unsigned)` until Authenticode signing is configured.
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

# Build /O2, path-redacted release binaries + per-user NSIS installer (dist\v1.4.0\)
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
