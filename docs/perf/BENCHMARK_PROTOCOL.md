# Agam Benchmark Protocol

Repeatable, outside-the-app-first performance and reliability benchmark protocol for Agam on Windows.

## 1. Safety & Privacy Rules
- Never record personal data, real transcripts, API keys, or local username paths in saved JSON or Markdown outputs.
- All user-profile paths in reports MUST be redacted as `<USERPROFILE>`.
- Benchmarks use only non-private deterministic/SAPI synthetic WAV fixtures from `tests/fixtures/`.
- History/store benchmarks run inside a temporary isolated SQLite database (`%TEMP%\agam-bench-*`) that is deleted after completion.
- Do not modify user config (`%APPDATA%\agam\config.toml`) or user history (`%LOCALAPPDATA%\agam\agam.db`).

## 2. Environment Header (Recorded Every Run)
`scripts/bench-agam.ps1` captures:
- Timestamp (UTC ISO-8601)
- Git commit SHA & dirty flag (`git status --porcelain`)
- OS product name, build, and architecture
- CPU model, core/logical count, max clock
- Total RAM (GiB)
- GPU name & driver version (via `nvidia-smi` when available)
- Active Windows power scheme (`powercfg /getactivescheme`)
- Rust / Cargo versions (`rustc --version`, `cargo --version`)

## 3. Metrics Collected

### A. Launch Latency (External Wall Clock)
- **Cold launch**: Fresh process start of `target\release\agam.exe --open-hub` (first run after launch prep), measuring:
  - `time_to_visible_hub_ms`: Time until top-level window titled `"Agam"` has a valid visible HWND.
  - `time_to_ready_ms`: Time until startup settles (process CPU drops near steady state / overlay + hub windows exist).
- **Warm launch**: Second launch after clean stop (OS file cache warm), measuring the same two timings.
- Both runs terminate cleanly via `CloseMainWindow()` with timeout fallback to `Stop-Process`.

### B. Sustained Idle Resource Usage (Default 300 s; `-IdleSeconds <N>` for quick checks)
Measured externally at 1 Hz intervals across two modes:
1. **Hub-open idle**: `agam.exe --open-hub` running with Hub + Overlay visible, zero user input.
2. **Tray-only idle**: Hub window closed/hidden (if `--open-hub` omitted or Hub closed via window close), Overlay + Tray active, zero user input.

Per-sample metrics (summarized as `mean`, `p95`, `max`, and `delta` start→end):
- CPU % (process delta CPU seconds / wall seconds / logical cores × 100, and single-core %)
- Private bytes (MiB)
- Working set (MiB)
- Handle count
- Thread count
- Disk write bytes (from `Win32_Process.WriteTransferCount`)
- GPU utilization % & GPU memory MiB (via `nvidia-smi` if present)

### C. Distribution Footprint (Reported Separately!)
- `agam.exe` size (bytes / MiB)
- `agam-cli.exe` size (bytes / MiB)
- Installer size (if present in `dist/` or `target/bundle/`)
- Optional model download sizes from `crates/agam-models/src/catalog.toml` (NOT bundled in binary)
- Total installed disk footprint (binary + optional selected model)

### D. Engine, Replay & Storage Microbenchmarks (`agam-cli bench`)
Called by `scripts/bench-agam.ps1` against `tests/fixtures/` (with JSON output in Phase 2):
- **Signal / VAD pass**: `EnergyZcrVad` latency, RTF, and speech-detection accuracy on every fixture (`silence_1s`, `silence_2s`, `tone_440hz_1s`, `speech_envelope_2s`, `short_command`, `note_30s`, `immediate_speech`, `rapid_release`, `final_syllable`, `passage_5m`).
- **ASR Replay** (when a local/cloud engine is available): Latency (ms), RTF (`latency_ms / duration_ms`), WER against `reference_text`.
- **100-cycle lifecycle/leak harness** (Phase 2): 100 simulated arm → capture → stop/cancel → reset cycles measuring elapsed time (p50/p95/p99) and memory/handle drift.
- **10k-history SQLite benchmark** (Phase 2): Insert 10,000 synthetic rows into temp WAL DB; measure FTS5 search latency, paginated `list_history` latency, `stats_totals` latency, `prune_audio_blobs` latency, and `EXPLAIN QUERY PLAN` scan type.

## 4. Synthetic Fixture Suite (`tests/fixtures/`)
| Fixture | Duration | Purpose |
|---|---|---|
| `silence_1s.wav` | 1.0 s | Digital silence baseline (legacy) |
| `tone_440hz_1s.wav` | 1.0 s | Pure harmonic energy check (legacy) |
| `speech_envelope_2s.wav` | 2.0 s | Modulated harmonic burst (legacy) |
| `silence_2s.wav` | 2.0 s | Pure digital silence / zero false triggers |
| `short_command.wav` | ~2–3 s | Typical command with punctuation keyword & technical term |
| `note_30s.wav` | ~30 s | Multi-sentence dictation note / RTF baseline |
| `passage_5m.wav` | ~300 s | Sustained long-form throughput & memory growth |
| `immediate_speech.wav` | ~2–3 s | 0 ms leading silence (tests arming/pre-roll clipping) |
| `rapid_release.wav` | < 0.3 s | Short tap/release edge case |
| `final_syllable.wav` | ~2–3 s | 0 ms trailing silence (tests final ringbuf drain & resampler flush) |

All fixtures are 16 kHz, 16-bit signed PCM, mono WAV. SHA-256 hashes and exact durations are pinned in `tests/fixtures/fixtures.toml`.

## 5. Execution & Comparison
```powershell
# Full baseline (300 s idle per mode)
.\scripts\bench-agam.ps1 -OutJson docs\perf\baseline_before.json -IdleSeconds 300

# Quick smoke check (10 s idle per mode)
.\scripts\bench-agam.ps1 -OutJson docs\perf\smoke.json -IdleSeconds 10

# Post-optimization comparison
.\scripts\bench-agam.ps1 -OutJson docs\perf\baseline_after.json -IdleSeconds 300
```

Acceptance rules for Phase 3 comparison:
- Compare same machine, same power scheme, same `-IdleSeconds`, and release binaries.
- Report exact raw numbers (`before`, `after`, `delta`, `% change`) with zero fabricated estimates.
- Flag any missing local ASR model or unavailable hardware metric explicitly as `unavailable` / `null`.
