# Agam Architecture

Agam is a local-first, cross-platform (Windows, macOS, Linux) dictation, text-polish, and meeting-transcription desktop app written in pure Rust with a Slint UI. It is a clean-room implementation.

## Crate Graph

```text
apps/agam (desktop binary: Slint UI + tray + engine)
apps/agam-cli (CLI binary: headless transcribe / config / models / diagnostics)
  └── agam-ui (Slint views, view-models, bridge to engine/store/models)
        └── agam-engine (orchestrator state machine, pipelines, event bus)
              ├── agam-audio (cpal mic capture, ringbuf pre-roll, rubato resample, VAD, loopback)
              ├── agam-asr (SpeechEngine trait + cloud/sherpa/whisper feature-gated backends)
              ├── agam-text (filler removal, dictionary, snippets, voice commands, diff/suggestions)
              ├── agam-llm (Refiner trait + rules/ollama/openai-compat/gemini backends)
              ├── agam-platform (hotkeys, active app/caret context, text insertion, keychain, tray/autostart)
              ├── agam-store (SQLite history, notes, polish, meetings, speakers, stats)
              ├── agam-models (model registry, checksum-verified downloads, cache layout)
              └── agam-meeting (meeting detection, dual-stream capture coordination, diarization, summary)
                    └── agam-core (shared config, state enums, events, errors, paths, tracing)
```

All leaf crates depend only on `agam-core` (plus narrow peer DTO dependencies where necessary, such as `agam-meeting` referencing `agam-audio`/`agam-asr`/`agam-llm`/`agam-store`).

## Dictation State Machine

```text
Idle
  └─(hotkey press)──> Arming
                        ├─(cancel / release < tap?)──> Cancelled / Idle
                        └─(mic ready)──> Recording (pre-roll + live frames + optional partials)
                                           ├─(cancel)──> Cancelled ──> Idle
                                           └─(stop / VAD end)──> Finalizing
                                                                   └─> Transcribing
                                                                         └─> PostProcessing
                                                                               └─> Refining (optional LLM)
                                                                                     └─> Inserting
                                                                                           └─> Saved ──> Idle
Any active state ──(unrecoverable fault)──> Error(String) ──> Idle
```

Modes (`DictationMode`):
- `Dictation`: capture speech, clean/refine, insert at caret (or clipboard fallback).
- `Polish`: capture selected text + spoken instruction, run LLM polish, replace selection.
- `Command`: match spoken instruction against registered voice commands.
- `Scratchpad`: capture speech directly into a saved note without pasting into another app.

## Core Traits by Crate

- `agam-audio`: `AudioCapture`, `Vad`, `LoopbackCapture`
- `agam-asr`: `SpeechEngine`, `StreamingSession`
- `agam-llm`: `Refiner` (refine, polish, summarize)
- `agam-text`: `TextProcessor`
- `agam-platform`: `Platform`, `HotkeyService`, `ContextService`, `Inserter`, `Permissions`, `MicActivityMonitor`, `KeychainStore`, `AutostartService`, `SingleInstanceGuard`
- `agam-store`: `Store`

## Feature Flags (Optional Heavy Dependencies)

Heavy C/C++/CUDA dependencies are kept behind optional features so `cargo check --workspace` and `cargo test --workspace` stay fast and portable:

- `agam-asr`:
  - `asr-cloud` (default): HTTP/WebSocket cloud ASR backends (OpenAI-compatible / Deepgram / etc.)
  - `asr-sherpa`: local ONNX/Parakeet/SenseVoice via `sherpa-rs`
  - `asr-whisper`: local Whisper via `whisper-rs`
  - `asr-whisper-cuda`: enables `whisper-rs/cuda` (requires CUDA Toolkit + CMake + libclang)
- Opus encoding support can be added behind an optional `opus` feature in `agam-audio`.

## Cross-Platform Notes

- Avoid hardcoding machine-specific toolchain paths in `.cargo/config.toml`; see `docs/TOOLCHAIN.md` for Windows setup tips.
- Platform-specific dependencies belong under `[target.'cfg(target_os = "...")'.dependencies]` in `agam-platform` (and `agam-audio` where needed).
- Secrets (API keys) belong in the OS credential store via `KeychainStore` (`keyring`), never in `config.toml`.
