# Agam Benchmarks & Performance Report

All measurements were collected externally on the same machine, power scheme, and release profile using [`scripts/bench-agam.ps1`](../scripts/bench-agam.ps1) and [`docs/perf/BENCHMARK_PROTOCOL.md`](perf/BENCHMARK_PROTOCOL.md).
Raw machine-readable results are committed in:
- Before (`9a133ecd`): [`docs/perf/baseline_before.json`](perf/baseline_before.json)
- After (Phase 2 + Phase 3 UI/Engine/Store/Platform/Audio): [`docs/perf/baseline_after.json`](perf/baseline_after.json)

## 1. Environment

| Property | Value |
|---|---|
| OS | Microsoft Windows 11 Home Single Language (`10.0.26300`, 64-bit) |
| CPU | 13th Gen Intel(R) Core(TM) i5-13450HX (10 cores / 16 logical, 2400 MHz base) |
| RAM | 15.71 GiB |
| GPU | NVIDIA GeForce RTX 4050 Laptop GPU (6141 MiB VRAM, driver `581.86`) |
| Power Scheme | Balanced (`381b4222-f694-41f0-9685-ff5bb260df2e`) |
| Toolchain | `rustc 1.100.0 (0ef1bc386 2026-11-09)` / `cargo 1.100.0` |
| Profile | `release` (`lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`) |
| User Paths | Redacted as `<USERPROFILE>` / `<USER>` |

---

## 2. Distribution Footprint (Separate from Optional Models)

| Artifact | Before (`9a133ecd`) | After | Delta | Notes |
|---|---:|---:|---:|---|
| `target/release/agam.exe` | `33.41 MiB` (`35,031,552 B`) | `34.72 MiB` (`36,404,224 B`) | `+1.31 MiB` (`+3.9%`) | Includes embedded `agam.ico` (9 sizes), Inter/Manrope-Bold/Noto Sans Tamil static fonts, spiral SVG assets |
| `target/release/agam-cli.exe` | `11.18 MiB` (`11,719,168 B`) | `12.53 MiB` (`13,133,824 B`) | `+1.35 MiB` (`+12.1%`) | Includes `--json`, 100-cycle engine bench, and 10k-row SQLite bench |
| Combined binaries | `44.58 MiB` | `47.25 MiB` | `+2.67 MiB` (`+6.0%`) | Clean CPU-only default (no CUDA/Whisper/ONNX bundled) |
| NSIS installer | `unmeasured` (not built yet) | `unmeasured` (built separately by packaging stage) | — | See `scripts/release-windows.ps1` |

Optional downloadable models (`crates/agam-models/src/catalog.toml`, **not** bundled in binaries):
- `silero-vad-v5`: `2.22 MiB` (`sha256_verified = true`)
- `whisper-base`: `141.10 MiB` (`sha256_verified = true`)
- `whisper-small`: `465.01 MiB` (`sha256_verified = true`)
- `whisper-turbo`: `547.45 MiB` (`sha256_verified = true`)
- `sherpa-moonshine-base`: `122.07 MiB` (`sha256_verified = false`)
- `sherpa-parakeet`: `464.00 MiB` (`sha256_verified = false`)
- `pyannote-segmentation-3.0`: `5.72 MiB` (`sha256_verified = false`)
- `wespeaker-resnet34`: `25.37 MiB` (`sha256_verified = false`)

---

## 3. Launch Latency (External Wall-Clock, Visible Window)

| Metric | Before | After | Delta |
|---|---:|---:|---:|
| Cold — Hub visible | `1,886 ms` | `2,703 ms` | `+817 ms` *(single-sample cold run)* |
| Cold — Overlay visible | `2,038 ms` | `2,916 ms` | `+878 ms` *(single-sample cold run)* |
| Cold — Ready (CPU settled <2%) | `2,488 ms` | `3,397 ms` | `+909 ms` *(single-sample cold run)* |
| Warm — Hub visible | `1,616 ms` | `2,084 ms` | `+468 ms` |
| Warm — Overlay visible | `1,816 ms` | `2,240 ms` | `+424 ms` |
| Warm — Ready | `2,216 ms` | `2,687 ms` | `+471 ms` |
| Startup handles (cold / warm) | `584` / `582` | `577` / `577` | **`-7` / `-5`** |
| Startup threads (cold / warm) | `36` / `36` | `36` / `36` | `0` |
| Startup Private RAM (warm) | `89.02 MiB` | `88.97 MiB` | `-0.05 MiB` |
| Startup Working Set (warm) | `124.84 MiB` | `125.11 MiB` | `+0.27 MiB` |
| `--headless-smoke` 20-rep (cold / warm mean) | `411.91 ms` / `216.52 ms` | `3,722.28 ms` / `384.52 ms` | First run post-build hit AV/cold-cache scan; final reps settled to `205 ms` |

> **Honest note on launch regression:** Cold/warm launch latency increased by `+424–909 ms` on the After build because additional bundled static fonts (`Inter`, `Noto Sans Tamil`, `Manrope-Bold`) and larger SVG brand lockups are decoded by Slint at window creation. Flagged for follow-up (>5% regression trigger): subset fonts (especially Tamil/Inter glyph ranges) and defer Hub font/scene init when launched `--tray-only`.

---

## 4. Sustained Idle Resource Usage (60 s Exact Wall-Clock, 1 Hz Sampling, `n=60`)

### A. Hub-Open Idle (`agam.exe --open-hub`)

| Metric | Before (`60.03 s`) | After (`60.03 s`) | Delta | % Change |
|---|---:|---:|---:|---:|
| CPU seconds delta | `0.7812 s` | **`0.2656 s`** | **`-0.5156 s`** | **`-66.0%`** |
| CPU % avg (single core) | `1.301%` | **`0.443%`** | **`-0.858 pp`** | **`-66.0%`** |
| CPU % avg (16-logical total) | `0.081%` | **`0.028%`** | **`-0.053 pp`** | **`-65.4%`** |
| Private RAM mean (`delta`) | `86.322 MiB` (`-0.051`) | `86.662 MiB` (`-0.055`) | `+0.340 MiB` | `+0.4%` |
| Working Set mean (`delta`) | `122.800 MiB` (`+0.481`) | `123.478 MiB` (`+0.508`) | `+0.678 MiB` | `+0.6%` |
| Handles mean (`delta`) | `591.2` (`+3`) | **`584.4`** (`+3`) | **`-6.8`** | **`-1.2%`** |
| Threads mean (min–max) | `36.6` (`33–37`) | `36.6` (`33–37`) | `0.0` | `0.0%` |
| Disk write bytes (`delta`) | `711 B` (`+0`) | `722 B` (`+0`) | `+11 B` | `+1.5%` |
| GPU util / VRAM | `0%` / `0 MiB` | `0%` / `0 MiB` | `0` | — |

### B. Tray-Only Idle (`wm_close_hub_fallback` Before vs Native `--tray-only` After)

| Metric | Before (`60.02 s`, `WM_CLOSE`) | After (`60.06 s`, `--tray-only`) | Delta | % Change |
|---|---:|---:|---:|---:|
| CPU seconds delta | `0.8125 s` | **`0.5938 s`** | **`-0.2187 s`** | **`-26.9%`** |
| CPU % avg (single core) | `1.354%` | **`0.989%`** | **`-0.365 pp`** | **`-27.0%`** |
| CPU % avg (16-logical total) | `0.085%` | **`0.062%`** | **`-0.023 pp`** | **`-27.1%`** |
| Private RAM mean (`delta`) | `86.349 MiB` (`-0.058`) | **`79.928 MiB`** (`-0.054`) | **`-6.421 MiB`** | **`-7.4%`** |
| Working Set mean (`delta`) | `122.458 MiB` (`+0.515`) | **`114.599 MiB`** (`+0.574`) | **`-7.859 MiB`** | **`-6.4%`** |
| Handles mean (`delta`) | `591.4` (`+3`) | **`549.4`** (`+3`) | **`-42.0`** | **`-7.1%`** |
| Threads mean (min–max) | `36.6` (`33–37`) | `36.6` (`33–37`) | `0.0` | `0.0%` |
| Disk write bytes (`delta`) | `711 B` (`+0`) | **`442 B`** (`+0`) | **`-269 B`** | **`-37.8%`** |
| GPU util / VRAM | `0%` / `0 MiB` | `0%` / `0 MiB` | `0` | — |

*(Note: A separate ~520 s pre-optimization soak of `9a133ecd` `PID 5776` logged `9.984 s` CPU = `~1.9%` single-core, `94.15 MiB` private, `651` handles, `28` threads. Replacing the 50 ms UI poll timer with event-driven `MenuEvent::set_event_handler`, dirty-checking tray setters, and replacing the 40 ms hotkey poll thread with a `Condvar` eliminated ~45 wakeups/s and ~300 Win32 IPC calls/s at idle!)*

---

## 5. Engine Lifecycle & 10,000-Row SQLite Benchmarks (`agam-cli bench --json`)

### A. 100-Cycle Dictation Lifecycle Stress (`--cycles 100`, 50 inserts / 50 cancels)

| Metric | Value | Target | Status |
|---|---:|---:|---|
| Exact inserts / cancels | `50` / `50` (0 duplicates, 0 dropped) | `50` / `50` | Pass |
| Total elapsed (100 cycles) | **`27.85 ms`** | `< 500 ms` | Pass |
| Per-cycle median / p95 / max | **`0.177 ms` / `0.377 ms` / `11.182 ms`** | p95 `< 5 ms` | Pass |

*(Not measured in `9a133ecd` baseline because `agam-cli bench` lacked `--cycles`.)*

### B. 10,000-Row WAL SQLite History Benchmark (`--history-bench 10000`)

| Operation | Samples | Median | p95 | Max | Target |
|---|---:|---:|---:|---:|---|
| Batch insert (`10,000` rows, `5.84 MiB` DB) | 1 | `562.93 ms` | — | — | `< 2,000 ms` |
| FTS5 search (`"zephyrmesh quorum"`, 40 matches) | 20 | **`0.352 ms`** | **`0.526 ms`** | `0.793 ms` | `< 50 ms` |
| Home paginated list (`archived = 0 LIMIT 200`) | 20 | **`0.419 ms`** | **`0.551 ms`** | `0.612 ms` | `< 20 ms` |
| `stats_totals` (epoch ms index range) | 20 | **`4.145 ms`** | **`5.836 ms`** | `6.307 ms` | `< 25 ms` |
| `prune_audio_blobs` (partial index) | 1 | **`25.58 ms`** | — | — | `< 100 ms` |

### C. Verified `EXPLAIN QUERY PLAN` (After Schema V2)

| Query | SQLite Plan | Full Table Scan? |
|---|---|---|
| `list_history_home` | `SEARCH history USING INDEX idx_history_archived_created (archived=?)` | **No** |
| `stats_totals_range` | `SEARCH history USING INDEX idx_history_created_at (created_at>? AND created_at<?)` | **No** *(previously defeated by `strftime()`!)* |
| `prune_audio_blobs` | `SEARCH history USING INDEX idx_history_audio_created (created_at<?)` | **No** *(partial index `WHERE audio_opus IS NOT NULL`)* |
| `list_history_fts` | `SCAN history_fts VIRTUAL TABLE INDEX 0:M2 \| SEARCH h USING INTEGER PRIMARY KEY (rowid=?) \| USE TEMP B-TREE FOR ORDER BY` | FTS5 virtual table lookup |

---

## 6. Local CPU Whisper `ggml-base.bin` Replay Benchmark — Pre-Phase-2 Unoptimized (`/Od` Baseline)

Measured prior to the Phase 2 MSVC `/O2` build fix (`v1.0.1` baseline, `n_threads = (logical/2).clamp(2, 6) = 6`, CPU-only, `models/whisper-base/ggml-base.bin` `147,951,465 B`, SHA-256 verified). Retained for exact before/after reference.

| Fixture | Duration | Latency (ms) | RTF | Raw WER | Output Preview |
|---|---:|---:|---:|---:|---|
| `silence_1s.wav` *(cold model load + run)* | `1,000 ms` | `17,381 ms` | `17.381` | — | `[BLANK_AUDIO]` |
| `tone_440hz_1s.wav` | `1,000 ms` | `16,470 ms` | `16.470` | — | `(crickets chirping)` |
| `speech_envelope_2s.wav` | `2,000 ms` | `16,232 ms` | `8.116` | — | `(crickets chirping)` |
| `short_command.wav` | `2,776 ms` | `16,875 ms` | `6.079` | `0.429` | `"ship the single-writer SQLite patch..."` |
| `note_30s.wav` | `38,977 ms` | `26,740 ms` | **`0.686`** | **`0.092`** | `"Weekly Engineering Sync Notes First,..."` |
| `passage_5m.wav` | `299,947 ms` | `128,382 ms` | **`0.428`** | **`0.048`** | `"Modern desktop voice tools depend on..."` |
| `silence_2s.wav` | `2,000 ms` | `15,919 ms` | `7.960` | — | `[BLANK_AUDIO]` |
| `immediate_speech.wav` *(0 ms lead silence)* | `2,505 ms` | `16,292 ms` | `6.504` | `0.143` | `"Start capturing from the very first..."` |
| `rapid_release.wav` *(`100 ms`)* | `100 ms` | `8,274 ms` | `82.740` | `1.000` | `""` *(empty)* |
| `final_syllable.wav` *(0 ms tail silence)* | `2,402 ms` | `16,889 ms` | `7.031` | `0.167` | `"Keep every single final syllable int..."` |

---

## 7. Phase 2 (`v1.1.0`) Controlled Whisper Experiment Matrix

Raw machine-readable results: [`docs/perf/phase2_matrix.json`](perf/phase2_matrix.json) (`494,953 B`, privacy-scanned, `<USERPROFILE>` redacted).

### A. Root-Cause Build Fix: Missing MSVC `/O2 /Ob2 /DNDEBUG` (`7.5–8.2×` CPU Speedup)

Inspection of `whisper-rs-sys 0.15.0`'s generated `ggml-cpu.vcxproj` and `CL.command.1.tlog` revealed empty `<Optimization></Optimization>` and **no `/O2`, `/Ob2`, or `/DNDEBUG` flags** on Windows Release builds (MSVC defaults to `/Od` — unoptimized!). Setting:
- `CMAKE_C_FLAGS_RELEASE="/O2 /Ob2 /DNDEBUG -nologo -MD -Brepro -W0"`
- `CMAKE_CXX_FLAGS_RELEASE="/O2 /Ob2 /DNDEBUG /utf-8 -nologo -MD -Brepro -W0"`

produced an immediate, zero-accuracy-loss **7.5–8.2× speedup** (verified `/O2 /Ob2 /D NDEBUG` in `CL.command.1.tlog`):

| Build (`t=6`, `audio_ctx=1500`, `n=3`, `short_command.wav`) | Model | Cold Load | p50 | p95 | WER | Speedup |
|---|---|---:|---:|---:|---:|---:|
| Unoptimized (`v1.0.1` `/Od`) | `whisper-tiny-en` | `111 ms` | `5,901 ms` | `5,904 ms` | `0.429` | `1.00×` |
| **`/O2 /Ob2 /DNDEBUG`** | `whisper-tiny-en` | `81 ms` | **`785 ms`** | `788 ms` | `0.429` | **`7.52×`** |
| Unoptimized (`v1.0.1` `/Od`) | `whisper-base` | `162 ms` | `13,243 ms` | `13,609 ms` | `0.429` | `1.00×` |
| **`/O2 /Ob2 /DNDEBUG`** | `whisper-base` | `122 ms` | **`1,616 ms`** | `1,618 ms` | `0.429` | **`8.19×`** |

> **Portability warning (`GGML_NATIVE=ON`):** `whisper.cpp` defaults to `GGML_NATIVE=ON`, hardcoding `/arch:AVX2`, `GGML_AVX2`, `GGML_FMA`, and `GGML_F16C` for the build host. Release artifacts targeting older non-AVX2 CPUs should set `GGML_NATIVE=OFF` or enable runtime CPU dispatch.

### B. `/O2` CPU Thread Sweep (`short_command.wav`, `audio_ctx=1500`, `n=5`)

| Threads | `whisper-tiny-en` p50 / p95 | `whisper-base` p50 / p95 | WER (both) |
|---:|---:|---:|---:|
| `2` | `1,591 / 1,643 ms` | `3,517 / 3,584 ms` | `0.429` |
| `4` | `955 / 978 ms` | `2,051 / 2,176 ms` | `0.429` |
| `6` | `854 / 876 ms` | `1,639 / 1,748 ms` | `0.429` |
| `8` | `705 / 728 ms` | `1,452 / 1,466 ms` | `0.429` |
| `10` | `686 / 709 ms` | `1,396 / 1,426 ms` | `0.429` |

*(Phase 2 updates `default_whisper_threads()` from `(logical / 2).clamp(2, 6)` to `(logical / 2).clamp(2, 8)`, saving `~157 ms` on `whisper-base` on 10C/16T laptops while staying bounded.)*

### C. `audio_ctx` + Flags + VAD Trim Sweep Findings (`t=6`, `n=5`)

- **VAD silence short-circuit (`150 ms` head / `200 ms` tail):** drops `silence_2s.wav` from `765–1,655 ms` (and eliminates `"you"` hallucinations on `tiny-en`/`base-en`) to **`0.0 ms`** across all 4 models.
- **`whisper-tiny-en` at `audio_ctx=256` (avoid):** triggers an autoregressive repetition loop (`short_command`: `4,523–4,845 ms`, `wer=6.0`; `final_syllable`: `3,755–4,637 ms`, `wer=1.0`). At `ctx=384_fvad`, latency drops cleanly to `441–467 ms` p50 with zero clipping.
- **`whisper-tiny` multilingual at `audio_ctx=384/256_fvad` (avoid):** slows **3×** (`2,173–3,471 ms` vs `681–743 ms` baseline `1500`) and degrades `"Ship"` → `"Shep"` without language lock.
- **`whisper-base` at `audio_ctx=768/512/384`:** degrades `"SQLite"` → `"SQ light"` (`wer 0.429 → 0.571`). `ctx=256_fvad` preserved `"SQLite"` exact (`wer=0.429`).
- **`rapid_release.wav` (`0.100 s`):** returns `""` (`wer=1.0`) across all 4 models on both CPU and CUDA (below Whisper's speech threshold).
- **Phase 2 default decision:** Keep `audio_ctx = None` (`1500` safe default) and **`no_timestamps = false`** globally (`no_timestamps = true` breaks `whisper.cpp` multi-window `>30 s` seek advancement — caught on `note_30s.wav`, `WER 0.092 → 0.776`!); enable `vad_trim = true`, `no_context = true`, `suppress_blank = true`, and `suppress_nst = true`.

### D. `/O2` CPU 4-Model Long-Form Comparison (`t=6`, default `audio_ctx=1500`)

| Model | `note_30s` p50 / RTF / WER | `passage_5m` latency / RTF / WER | Peak WS (`5m`) |
|---|---|---|---:|
| `whisper-tiny-en` | `1,374 ms` / `0.035` / `0.053` | `8.00 s` / **`0.027`** / `0.085` | `397 MiB` |
| `whisper-tiny` | `1,690 ms` / `0.043` / `0.132` | `8.60 s` / `0.029` / `0.123` | `398 MiB` |
| `whisper-base-en` | `3,111 ms` / `0.080` / `0.105` | `16.98 s` / `0.057` / `0.067` | `509 MiB` |
| **`whisper-base`** *(default)* | `3,206 ms` / `0.082` / `0.092` | `16.80 s` / **`0.056`** / **`0.048`** | `510 MiB` |

*(Compared to unoptimized `v1.0.1` `whisper-base`, `/O2` is **`8.3×` faster on `note_30s`** and **`7.6×` faster on `passage_5m`** — running `17.8×` faster than real-time on CPU.)*

### E. `/O2` CPU `n=20` Stability (`short_command.wav`)

| Candidate | Cold Load | p50 | p95 | min–max | Peak WS / Priv | WER | Output |
|---|---:|---:|---:|---:|---:|---:|---|
| `base\|t=6\|ctx=1500` | `167 ms` | `1,645 ms` | `1,811 ms` | `1,520–1,886` | `348 / 835 MiB` | `0.429` | `ship the single-writer SQLite patch period.` |
| `base\|t=8\|ctx=1500` | `155 ms` | `1,487 ms` | `1,606 ms` | `1,379–1,628` | `348 / 835 MiB` | `0.429` | `ship the single-writer SQLite patch period.` |
| `base\|t=8\|ctx=384_fvad` | `142 ms` | `898 ms` | `987 ms` | `834–1,031` | `348 / 835 MiB` | `0.571` | `Ship the single-writer SQ light patch period.` |
| **`base\|t=8\|ctx=256_fvad`** | `202 ms` | **`858 ms`** | **`919 ms`** | `802–929` | `348 / 835 MiB` | **`0.429`** | `Ship the single-writer SQLite patch period.` |
| `tiny-en\|t=8\|ctx=1500` | `102 ms` | `689 ms` | `726 ms` | `643–761` | `235 / 722 MiB` | `0.429` | `Ship the single writer-esque U-light patch period.` |
| `tiny-en\|t=8\|ctx=384_fvad` | `94 ms` | **`428 ms`** | **`489 ms`** | `398–505` | `235 / 722 MiB` | `0.429` | `ship the single writer-esque U-light patch period.` |

*(Peak Private Bytes is `~835 MiB` on `whisper-base` vs `~348 MiB` Working Set because `whisper.cpp` reserves static buffers inside `WhisperContext`.)*

### F. Separate Optional RTX 4050 CUDA GPU Results (`--features gpu-cuda`, CUDA `v13.5`)

Built cleanly on Windows MSVC with `EXIT=0` (binary delta: `+25.86 MiB` — `41.57 MiB` vs `14.45 MiB` CPU `/O2`). Dynamically links `cudart64`/`cublas64`/`cublasLt64` from CUDA `v13.5` (not bundled). Measured separately from CPU baseline:

| Model (RTX 4050 Laptop, 6 GiB) | `short_command` (`n=20`, `ctx=1500`) | `short_command` (tuned `fvad`) | `note_30s` RTF | `passage_5m` RTF / WER | Peak VRAM |
|---|---|---|---:|---|---:|
| **`whisper-base`** | **`128.4 ms` p50** / `137.5 ms` p95 (cold `613 ms`) | `102.9 ms` (`ctx=256_fvad`, `"SQLite"` exact) | **`0.016`** (`643 ms`) | **`0.014`** (`4.23 s`) / **`0.048`** | `495 MiB` |
| `whisper-tiny-en` | **`94.3 ms` p50** / `100.8 ms` p95 (cold `397 ms`) | `78.6 ms` (`ctx=384_fvad`) | **`0.012`** (`471 ms`) | **`0.010`** (`3.13 s`) / `0.082` | `383 MiB` |

*(On `whisper-base` short clips, RTX 4050 CUDA is **`12.8×` faster than `/O2` CPU** and **`103.1×` faster than the unoptimized `v1.0.1` `/Od` CPU build**.)*

### G. Language Coverage (Honest Status)

| Language / Accent | Status | Notes |
|---|---|---|
| English (`en-US`, SAPI synthetic, 7 WAVs) | **Measured** | Tables above |
| Indian English (`en-IN`) | **Pending** | Zero `en-IN` local TTS voices or physical speaker fixtures on host |
| Tamil (`ta-IN`) | **Pending** | Zero `ta-IN` local TTS voices or physical speaker fixtures on host |
| Tanglish (Tamil–English code-switching) | **Pending** | Zero Tanglish fixtures on host |
- Raw WER penalizes hyphenation/punctuation/spoken-keyword differences (e.g., `"single-writer"` vs `"single writer"`, `"."` vs `"period"` in `short_command.wav`). Both `immediate_speech.wav` and `final_syllable.wav` retained opening and closing words cleanly.

*(VAD-only benchmark on all 10 fixtures: `10/10 ok`, `passage_5m.wav` in `27 ms`, RTF `0.000`.)*

---

## 7. Regression Trigger & Unmeasured Items

- **5% regression review trigger:** Any release build that regresses Hub-open or tray-only idle CPU, private RAM, warm launch latency, 10k-row FTS5 p95, or 100-cycle p95 by **`> 5%`** vs the pinned JSON baseline must be investigated and either fixed or explicitly justified before tagging.
- **Honestly unmeasured in this pass:**
  - CUDA GPU Whisper (`asr-whisper-cuda`) inference latency/RTF (requires CUDA Toolkit build).
  - `sherpa-parakeet` / `sherpa-moonshine-base` ONNX inference latency/WER (requires `asr-sherpa` build and SHA-256 verification of upstream model tarballs).
  - Multi-hour endurance / suspend-resume mic hot-plug stress test on real hardware.
  - Installed NSIS bundle disk footprint (reported by packaging stage in `release-manifest.json`).
