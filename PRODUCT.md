# Product

<!-- impeccable:product-schema 1 -->

## Platform

adaptive

## Users

Personal everyday voice tool for one primary user (the owner) working on a Windows laptop (with cross-platform architecture targeting Windows, macOS, and Linux).

## Product Purpose

Agam replaces cloud-dependent voice dictation apps with a fast, private, local-first desktop app. Hold a hotkey, speak, and clean formatted text appears directly in whichever app has focus — alongside searchable history, personal dictionary, snippets, voice-driven rewrite ("polish"), scratchpad notes, and meeting recording with speaker separation and summaries. Success means low-latency, accurate dictation and meeting notes that stay private on-device while letting the user switch engines anytime.

## Positioning

Unlike cloud-only dictation tools wrapped in Electron, Agam runs as a single pure-Rust desktop process (Slint UI, no browser runtime) with local-first speech-to-text and optional local/cloud AI cleanup that can be switched live without restarting.

## Operating Context

- Runs in the background on a desktop/laptop alongside everyday work apps (code editors, email, chat, browsers, docs, terminals, and meeting apps such as Zoom, Teams, Google Meet, Discord, Slack).
- Driven primarily through global hotkeys (push-to-talk `Ctrl+Super`, hands-free double-tap `Ctrl+Super`, polish `Ctrl+Shift+Super`, scratchpad `Alt+Super+N`, cancel `Escape`), a floating overlay pill, a system tray menu, and a desktop Hub window.
- Hardware baseline: Windows laptop with an NVIDIA RTX 4050 (6 GB VRAM) and local Ollama available.

## Capabilities and Constraints

- **Offline & private by default:** speech recognition, rule-based text cleanup, history, dictionary, snippets, notes, and meeting storage work locally on-device; cloud APIs are opt-in with keys stored in the OS keychain (`keyring`), never in config files.
- **Fast push-to-talk dictation:** global hotkey capture with pre-roll buffer, live level indicator, clipboard snapshot/restore paste (with typing/clipboard-only fallbacks for non-editable apps), and hands-free VAD auto-stop.
- **Switchable engines:** live hot-swap between speech backends (Parakeet/Moonshine via sherpa-onnx, whisper.cpp, cloud OpenAI-compatible/Deepgram) and AI cleanup backends (rules, off, Ollama, OpenAI-compatible/llama.cpp, Gemini), plus per-app routing and fallback chains.
- **Meeting notetaker:** dual-stream recording (mic + system loopback), meeting-app detection, crash-safe chunked storage, speaker diarization and persistent voiceprints, summarization, and Markdown export.
- **Compact footprint:** keep the interface, windows, and resource usage compact and uncluttered (user constraint).
- **Pure Rust stack:** Slint desktop UI with `tray-icon` and `rodio`; no Electron or embedded browser runtime.
- **Clean-room rule:** no code, prompts, assets, sounds, or models copied from Wispr Flow.

## Brand Commitments

- Name: **Agam**
- Existing original assets in `assets/` (generated via `assets/generate_assets.py`): minimalist acoustic-wave emblem (`assets/icons/agam.svg`, 3 tray PNGs) and soft synthesized chime cues (`assets/sounds/{start,stop,paste,error}.wav`).

## Evidence on Hand

- Implemented Rust workspace at `d:\AGAM` (`crates/agam-core`, `agam-audio`, `agam-asr`, `agam-llm`, `agam-text`, `agam-platform`, `agam-store`, `agam-models`, `agam-meeting`, `agam-engine`, `agam-ui`, plus `apps/agam` and `apps/agam-cli`).
- Existing Slint UI views in `crates/agam-ui/ui/`: `overlay.slint`, `hub.slint`, `home.slint`, `history.slint`, `dictionary.slint`, `notes.slint`, `meetings.slint`, `settings.slint`, `onboarding.slint`.
- Docs: `docs/ARCHITECTURE.md`, `docs/TOOLCHAIN.md`, `docs/BUILD_AND_RUN.md`.
- Real user transcripts, recorded meetings, and downloaded speech/LLM model weights are not yet present in the repo and must not be fabricated.

## Product Principles

1. **Private and local first** — voice, history, and notes stay on the machine unless the user explicitly enables a cloud backend.
2. **Fast and unobtrusive** — stay out of the way until triggered, insert text cleanly without losing clipboard state, and fall back gracefully on errors or timeouts.
3. **Always switchable** — swap speech and AI cleanup engines from the tray or settings without restarting.
4. **Compact and calm** — keep every surface focused, readable, and lightweight for everyday laptop use.
