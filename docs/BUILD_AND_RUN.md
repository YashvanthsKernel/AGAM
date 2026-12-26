# Building and Running Agam

Agam is a local-first, cross-platform (Windows, macOS, Linux) dictation, text-polish, and meeting-transcription desktop app written in pure Rust with a Slint UI.

## Prerequisites

- **Rust**: `1.100.0` (pinned via `rust-toolchain.toml`, includes `rustfmt` and `clippy`).
- **Windows**: Visual Studio 2022 Community (MSVC 14.44+) build tools. For optional native/CUDA features, also install CMake, LLVM (`libclang.dll`), and optionally CUDA Toolkit. See [TOOLCHAIN.md](TOOLCHAIN.md) for verified local paths.
- **macOS**: Xcode Command Line Tools (`xcode-select --install`). Install `cmake` and `llvm` via Homebrew only when enabling optional local inference features.
- **Linux**: `build-essential`, `pkg-config`, `libasound2-dev`, `libpulse-dev`, `libx11-dev`, `libxcb1-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libssl-dev` (plus `cmake` and `libclang-dev` for optional native inference crates).

## Default Build & Verification

Heavy C/C++/CUDA crates are feature-gated, so default builds stay fast and portable:

```powershell
cargo check --workspace --all-targets
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
```

## Running the Desktop App

```powershell
# Non-interactive smoke test (prints JSON diagnostics and exits 0)
cargo run -p agam -- --headless-smoke

# Launch desktop shell (system tray + overlay pill + Hub window)
cargo run -p agam -- --open-hub

# Override config.toml path
cargo run -p agam -- --config path\to\config.toml
```

Release build:

```powershell
cargo build --release -p agam -p agam-cli
```

## Optional Cargo Features

Enable heavy audio/inference backends selectively:

| Feature | Crate | Status on Windows MSVC (verified) | Notes |
| --- | --- | --- | --- |
| `asr-cloud` (default) | `agam-asr` | **PASS** | OpenAI-compatible HTTP multipart + Deepgram WebSocket |
| `asr-whisper` | `agam-asr` | **PASS** | Local Whisper via `whisper-rs 0.16` (needs CMake + `libclang`) |
| `asr-whisper-cuda` | `agam-asr` | Not built (CUDA 13.5 wired) | Enables `whisper-rs/cuda`; set `CUDA_PATH` and optionally `CMAKE_CUDA_ARCHITECTURES=89` |
| `asr-sherpa` | `agam-asr` | **FAIL** (feature-gated) | `sherpa-rs-sys v0.6.8` `build.rs` currently panics copying `cargs.dll` into `target/debug/deps/`; see caveat below |
| `opus` | `agam-audio` | **PASS** | Compressed Opus audio storage (`opus 0.4` + `opusic-sys 0.7.9`); pure-Rust `hound` WAV is always available by default |
| `silero-vad` | `agam-audio` | **PASS** | Silero VAD v5 ONNX via `ort 2.0.0-rc.15`; zero-dep `EnergyZcrVad` is always available by default |

> **PowerShell tip for native features**: If `cmake` or `libclang.dll` are not yet on `PATH` in your shell:
> ```powershell
> $env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
> $env:CMAKE = "C:\Program Files\CMake\bin\cmake.exe"
> cargo check -p agam-asr --features asr-whisper
> ```

> **Known `asr-sherpa` Windows caveat**: `sherpa-rs-sys v0.6.8` downloads `sherpa-onnx-v1.12.9-win-x64-shared`, then fails in `build.rs` when copying `cargs.dll` to `target\debug\deps\cargs.dll`. Keep `asr-sherpa` disabled by default until upstream `sherpa-rs-sys` fixes the Windows copy path or you vendor the DLL manually.

## Configuring Ollama (Local LLM Refinement)

1. Install and start Ollama (`ollama serve`).
2. Pull the default model configured in `Config::default()`:
   ```powershell
   ollama pull qwen3:4b-instruct-q4_K_M
   ```
3. Switch the refiner to `ollama` in Hub Settings, the tray **Switch LLM Refiner** submenu, or `config.toml`:
   ```toml
   [llm]
   default = "ollama"
   timeout_ms = 2500

   [llm.ollama]
   base_url = "http://127.0.0.1:11434"
   model = "qwen3:4b-instruct-q4_K_M"
   ```

## API Keys & OS Keychain

Agam never stores API keys in `config.toml`. Secrets are stored in the OS credential manager under service name `agam` (Windows Credential Manager, macOS Keychain, Linux Secret Service) via Hub Settings -> API Keys, or supplied via environment variables:

- Cloud ASR: `AGAM_CLOUD_ASR_API_KEY` or `OPENAI_API_KEY`
- OpenAI-compatible LLM: `OPENAI_API_KEY` (or keychain entry configured by provider)
- Google Gemini LLM: `GEMINI_API_KEY`

## Default Global Hotkeys

| Action | Default Binding |
| --- | --- |
| Push-to-talk (hold > 150 ms) | `Ctrl+Super` |
| Hands-free toggle | `Ctrl+Super double-tap` |
| Polish selected text | `Ctrl+Shift+Super` |
| Scratchpad note | `Alt+Super+N` |
| Cancel active capture | `Escape` |

## `agam-cli` Examples

```powershell
# Inspect effective config and OS-standard paths
cargo run -p agam-cli -- config show
cargo run -p agam-cli -- config path

# List, download, and verify local models
cargo run -p agam-cli -- models list
cargo run -p agam-cli -- models pull whisper-turbo
cargo run -p agam-cli -- models verify

# Test deterministic rules or LLM refinement
cargo run -p agam-cli -- refine "um so basically i think we should uh ship it period" --llm rules
cargo run -p agam-cli -- refine "can we move the meeting to friday" --llm ollama --tone email

# Transcribe a WAV file
cargo run -p agam-cli -- transcribe path\to\sample.wav --engine whisper-turbo

# Benchmark audio/VAD/ASR against synthetic fixtures
cargo run -p agam-cli -- bench --fixtures tests/fixtures

# Inspect dictation history and stats
cargo run -p agam-cli -- history list
cargo run -p agam-cli -- history search "deploy" --limit 20
cargo run -p agam-cli -- history stats
```

## Packaging

A cross-platform `Packager.toml` is provided for [`cargo-packager`](https://docs.rs/cargo-packager) (Windows NSIS/MSI, macOS `.dmg`, Linux `.deb`/AppImage):

```powershell
cargo install cargo-packager --locked
cargo packager --release
```
