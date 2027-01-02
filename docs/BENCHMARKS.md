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

| Artifact | Before (`9a133ecd`) | After (`e3ad857` pass) | Current `v1.3.2` (`GGML_NATIVE=OFF`, `/O2`) | Notes |
|---|---:|---:|---:|---|
| `target/release/agam.exe` | `33.41 MiB` (`35,031,552 B`) | `34.72 MiB` (`36,404,224 B`) | `37.53 MiB` (`39,354,880 B`) | `WINDOWS_GUI(2)`, embedded `agam.ico`, 8 static TTFs (`-270 KB` trimmed in `v1.1.0`), full local Whisper |
| `target/release/agam-cli.exe` | `11.18 MiB` (`11,719,168 B`) | `12.53 MiB` (`13,133,824 B`) | `13.95 MiB` (`14,626,816 B`) | `WINDOWS_CUI(3)`, includes local Whisper + `--models-dir` + bench |
| Combined binaries | `44.58 MiB` | `47.25 MiB` | `51.48 MiB` | CPU-only default (no CUDA/ONNX DLLs bundled) |
| NSIS installer | `unmeasured` (pre-packaging) | `unmeasured` (pre-packaging) | **`15.88 MiB` (`16,646,850 B`)** | `dist/v1.3.2/Agam-1.3.2-win64-setup.exe` (LZMA) |

Optional downloadable models (`crates/agam-models/src/catalog.toml`, **not** bundled in binaries):
- **Default verified (`experimental = false`, `sha256_verified = true`):** `silero-vad-v5` (`2.22 MiB`), `whisper-tiny-en` (`74.11 MiB`), `whisper-tiny` (`74.09 MiB`), `whisper-base-en` (`141.11 MiB`), `whisper-base` (`141.10 MiB`, recommended default), `whisper-small` (`465.01 MiB`), `whisper-turbo` (`547.45 MiB`).
- **Quarantined (`experimental = true`, `sha256_verified = false`, `recommended = false`):** `sherpa-moonshine-base` (`122.07 MiB`), `sherpa-parakeet` (`464.00 MiB`), `pyannote-segmentation-3.0` (`5.72 MiB`), `wespeaker-resnet34` (`25.37 MiB`).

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

## 8. `v1.3.2` Shipped Binary Benchmarks (`GGML_NATIVE=OFF`, `/O2`, `whisper-base`, `--vad-trim`)

Raw machine-readable results: [`docs/perf/v132_benchmarks.json`](perf/v132_benchmarks.json) (`18,883 B`, privacy-scanned, `<USERPROFILE>` redacted). Built from `v1.3.2` working tree (`GGML_NATIVE=OFF`, `/O2 /Ob2 /DNDEBUG`, default `threads = (logical/2).clamp(2,8) = 8`, `audio_ctx = 1500`, `no_timestamps = false`, `vad_trim = true`).

| Fixture / Stage | Reps | Cold Load | p50 | p95 | min–max / RTF | Raw WER | Peak WS / Priv |
|---|---:|---:|---:|---:|---:|---:|---:|
| `short_command.wav` (`2.78 s`) | `20` | `344 ms` | **`1,396 ms`** | **`1,530 ms`** | `1,358–1,744 ms` | `0.571` | `348.2 / 834.9 MiB` |
| `silence_2s.wav` (`2.00 s`) | `5` | — | **`0.0 ms`** | **`0.0 ms`** | VAD short-circuit | — | — |
| `immediate_speech.wav` (`2.51 s`) | `5` | — | `1,466 ms` | `1,521 ms` | `RTF 0.585` | `0.143` | — |
| `final_syllable.wav` (`2.40 s`) | `5` | — | `1,502 ms` | `1,616 ms` | `RTF 0.625` | `0.167` | — |
| `rapid_release.wav` (`0.10 s`) | `5` | — | `750 ms` | `825 ms` | returns `""` | `1.000` | — |
| `note_30s.wav` (`38.98 s`) | `3` | `215 ms` | **`2,892 ms`** | `3,075 ms` | **`RTF 0.074`** | **`0.092`** | `389.2 / 845.4 MiB` |
| `passage_5m.wav` (`299.95 s`) | `1` | `189 ms` | **`17,129 ms`** | — | **`RTF 0.057`** | **`0.048`** | `510.4 / 921.5 MiB` |
| `refine --llm rules` *(CLI spawn)* | `10` | — | `21.03 ms` | — | `19.36–33.07 ms` | — | `"Ship the single-writer SQLite patch."` |

**`v1.3.2` Engine Lifecycle & 10,000-Row SQLite Regression Check (`6.12 MiB` DB):**
- **100-cycle engine stress:** `50` inserts / `50` cancels, median **`0.306 ms`**, p95 **`0.570 ms`**, max `13.702 ms`, total `39.34 ms`.
- **10k-row SQLite WAL:** FTS5 median **`0.580 ms`** / p95 **`0.871 ms`**, Home list median **`0.739 ms`** / p95 **`0.960 ms`**, `stats_totals` median **`7.240 ms`** / p95 `7.847 ms`, `prune_audio` `41.94 ms`, all 3 hot queries hit indexes (`EXPLAIN QUERY PLAN` verified).

**`v1.3.2` 5-Minute Sustained Idle Soaks (`1 Hz`, `n=301`, isolated `--data-dir`, `STRAY_PROCS=0`):**

| Mode | Duration | CPU delta | CPU % (1-core / 16-logical) | Private RAM (`delta`) | Working Set (`delta`) | Handles (`delta`) | Threads | Disk Write delta | GPU / VRAM |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Hub-open (`--open-hub`, no model) | `301.62 s` | `3.750 s` | `1.243%` / `0.0777%` | `94.35 MiB` (`-2.94`) | `133.71 MiB` (`-0.96`) | `596.1` (`-7`) | `31–40` | **`0 B`** | `0%` / `0 MiB` |
| **Tray-only (`--tray-only`, `whisper-base` present)** | `301.58 s` | **`1.078 s`** | **`0.357%`** / **`0.0223%`** | **`80.94 MiB`** (`-0.22`) | **`116.94 MiB`** (`+0.32`) | **`554.4`** (`-13`) | `31–42` | **`0 B`** | `0%` / `0 MiB` |

**`v1.3.2` Disposable Win32 `EDIT` Paste-Readback Timing (`n=5`, `WM_GETTEXT` after `Ctrl+V`):**
- Exact readback matches: **`5/5`**, `sentinel_restored = True`.
- Clipboard set: median **`0.88 ms`** (`0.12–4.62 ms`).
- `Ctrl+V` → visible text readback: median **`7.40 ms`** (`6.54–8.63 ms`).
- Combined release-to-visible-text (`short_command.wav` `v1.3.2` CPU `/O2` + rules + clip + paste): **`~1,405 ms`**.

---

## 9. Telegram TinyASR vs Whisper Base Head-to-Head (`feat/tinyasr-integration`)

Raw machine-readable results: [`docs/perf/tinyasr_vs_whisper.json`](perf/tinyasr_vs_whisper.json). Measured sequentially on the same Windows 11 x64 host (`i5-13450HX`, `15.71 GiB` RAM, CPU-only release binaries `/O2 /Ob2 /DNDEBUG`, `GGML_NATIVE=OFF`, `threads=4` unless noted). Note: concurrent builds from the parallel UI worktree introduced transient CPU contention during the `t=2` / `b=1` sweep runs (called out honestly below).

### A. Footprints & Startup

| Artifact | TinyASR (`tinyasr-en` + `silero-vad-v5`) | Whisper Base | Delta |
|---|---:|---:|---:|
| Compressed download | **`31.85 MiB`** (`+2.22 MiB` VAD) | `141.10 MiB` | **`4.1× smaller`** |
| Unpacked on disk | **`38.71 MiB`** (`36.49 + 2.22 MiB`) | `141.10 MiB` | **`3.6× smaller`** |
| `agam.exe` / `agam-cli.exe` | `39.34 MiB` / `15.89 MiB` | `37.53 MiB` / `13.95 MiB` (`v1.3.2`) | `+1.81 / +1.94 MiB` |
| Cold model load (short run) | **`183 ms`** | `256 ms` | **`-29%`** |
| Peak Working Set / Private RAM (short/30s) | **`110.15 / 105.98 MiB`** | `451.66 / 851.09 MiB` | **`8.0× less private RAM`** |
| Peak Working Set / Private RAM (5-min passage) | **`191.18 / 200.36 MiB`** | `510.23 / 921.26 MiB` | **`4.6× less private RAM`** |
| `--headless-smoke` 20× startup | **`222.17 ms`** p50 (`417.72 ms` p95) | `216.52 ms` (mean, prior) | Parity |
| 100-cycle engine stress | **`1.454 ms`** p50 (`2.988 ms` p95, `50/50`) | `0.306 ms` (`v1.3.2` quiet host) | `50/50` exact, `0` leaks |

### B. English Fixtures (`tests/fixtures/`, Normalized WER / CER via `agam_text::eval`)

| Fixture | Duration | TinyASR-EN (`beam=4, t=4`) | Whisper Base (`t=4`) | Speedup |
|---|---:|---|---|---:|
| `short_command.wav` (`n=5` / `n=3`) | `2.78 s` | **`86.6 ms`** (RTF `0.031`, WER **`0.000`**, CER `0.024`) | `1,155.4 ms` (RTF `0.416`, WER `0.286`, CER `0.048`) | **`13.3×`** |
| `note_30s.wav` (`n=5` / `n=3`) | `38.98 s` | **`577.3 ms`** (RTF `0.015`, WER `0.092`, CER `0.036`) | `3,541.6 ms` (RTF `0.091`, WER **`0.079`**, CER `0.036`) | **`6.1×`** |
| `passage_5m.wav` (`n=2` / `n=1`) | `299.95 s` | **`7,081.5 ms`** (RTF `0.024`, WER `0.072`, CER `0.016`) | `23,033.9 ms` (RTF `0.077`, WER **`0.042`**, CER `0.015`) | **`3.3×`** |
| `immediate_speech.wav` | `2.51 s` | **`74.1 ms`** (RTF `0.030`, WER **`0.000`**) | `1,377.5 ms` (RTF `0.550`, WER `0.000`) | **`18.6×`** |
| `final_syllable.wav` | `2.40 s` | **`69.1 ms`** (RTF `0.029`, WER **`0.000`**) | `1,515.5 ms` (RTF `0.631`, WER `0.000`) | **`21.9×`** |
| `silence_2s.wav` | `2.00 s` | **`1.9 ms`** (`""`) | **`0.02 ms`** (`""`, VAD short-circuit) | Both empty |
| `rapid_release.wav` | `0.10 s` | `35.0 ms` (`"Government."`, WER `1.0`) | `1.7 ms` (`""`, WER `1.0`) | Both fail 100 ms clip |

**Live Streaming (`tinyasr-en --stream`, `beam=4, t=4`):**
- `short_command.wav`: **`8` partials**, `finish()` **`451.0 ms`**, WER **`0.000`**.
- `note_30s.wav`: **`108` partials**, **TTFT `23.4 ms`**, `finish()` `3,634.7 ms`, WER `0.105` (CLI fed all chunks immediately without real-time pacing, so the worker ran streaming frames concurrently with `finish()`).
- `immediate_speech.wav` / `final_syllable.wav`: `7` partials each, `finish()` `360.2 ms` / `336.2 ms`, WER **`0.000`**.
- **Thread/beam sweep caveat:** Single-threaded `tinyasr-en` (`t=1, beam=4`) completed `short_command` in `122.9 ms` / `note_30s` in `1,073.1 ms` (WER **`0.066`**, `92.9 MiB` priv RAM!). `t=2, beam=4` and `t=4, beam=1` overlapped heavy concurrent UI compilation on the host and showed CPU contention spikes (`12.0 s` / `5.7 s`); re-measure on a quiet host for clean tuning curves.

### C. Real Human Multilingual Evaluation (28 Clips, 16 kHz Mono PCM16)

| Dataset / Language | Clips | TinyASR Pack | TinyASR WER / CER / RTF | Whisper Base WER / CER / RTF | Peak Priv RAM (TinyASR vs Whisper) |
|---|---:|---|---|---|---|
| `google/fleurs` `en_us` | `4` | `tinyasr-en` | **`0.225 / 0.115`** / `0.153` | `0.762 / 0.757` / `0.047` *(Whisper EnergyZcrVad dropped 2 low-volume clips)* | **`93.4`** vs `835.5 MiB` |
| `skbose/indian-english-nptel-v0` (`en-IN`) | `4` | `tinyasr-en` | **`0.337 / 0.267`** / `0.301` | `0.423 / 0.272` / `0.210` | **`80.6`** vs `840.1 MiB` |
| `google/fleurs` `ta_in` | `4` | `tinyasr-ta` | **`0.250 / 0.051`** / `0.405` | `0.991 / 0.376` / `0.281` | **`105.4`** vs `840.1 MiB` |
| `SPRINGLab/IndicVoices-R_Tamil` | `4` | `tinyasr-ta` | **`0.473 / 0.261`** / `0.447` | `0.992 / 0.512` / `0.989` | **`93.0`** vs `838.1 MiB` |
| `google/fleurs` `hi_in` | `4` | `tinyasr-hi` | **`0.137 / 0.088`** / `0.301` *(Devanagari)* | `1.024 / 0.895` / `0.102` *(wrong Urdu script)* | **`124.6`** vs `844.9 MiB` |
| `SPRINGLab/IndicVoices-R_Hindi` | `4` | `tinyasr-hi` | **`0.096 / 0.060`** / `0.282` *(Devanagari)* | `1.017 / 0.902` / `0.206` *(wrong Urdu script)* | **`107.4`** vs `842.8 MiB` |
| `Xinclix/tamil-tanglish-speech-sample` | `4` | `tinyasr-ta` | **`0.431 / 0.167`** / `0.426` *(keeps English words!)* | `0.891 / 0.654` / `0.315` (`auto` same) | **`114.0`** vs `844.0 MiB` |

*(Note: `tinyasr-en` on Tanglish scored `0.962` WER / `0.799` CER — expected, since `tinyasr-en` lacks Tamil script. Use `tinyasr-ta` for Tamil and Tanglish!)*

---

## 10. Regression Trigger & Unmeasured Items

- **5% regression review trigger:** Any release build that regresses Hub-open or tray-only idle CPU, private RAM, warm launch latency, 10k-row FTS5 p95, or 100-cycle p95 by **`> 5%`** vs the pinned JSON baseline must be investigated and either fixed or explicitly justified before tagging.
- **Honestly unmeasured / pending items:**
  - `tinyasr-en` 300-second sustained tray-only idle soak in full desktop `agam.exe` (CLI soak/100-cycle measured above).
  - Real-time paced streaming (`1×` wall-clock microphone input) TTFT and release-to-visible-text end-to-end paste test for `tinyasr-en` inside `agam.exe`.
  - `sherpa-parakeet` / `sherpa-moonshine-base` ONNX inference latency/WER (quarantined `experimental = true`, `sha256_verified = false`).
  - Multi-hour endurance / suspend-resume mic hot-plug stress test on real hardware.
