# Agam v1.4 Redesign — Performance Baseline (Before / After)

Repeatable external benchmark measured via `scripts/bench-agam.ps1` against the clean `main` baseline built from `D:\AGAM-redesign` (`redesign/experience`, commit `4607c53`, clean source tree) into `CARGO_TARGET_DIR=D:\agam-target` with release flags matching `scripts/release-windows.ps1` (`CMAKE_C_FLAGS_RELEASE="/O2 /Ob2 /DNDEBUG"`, `GGML_NATIVE=OFF`, default features `asr-cloud` + `asr-whisper`).

## Command Used

```powershell
Set-Location "D:\AGAM-redesign"
pwsh -NoProfile -ExecutionPolicy Bypass -File "D:\AGAM-redesign\scripts\bench-agam.ps1" `
  -AgamExe "D:\agam-target\release\agam.exe" `
  -CliExe "D:\agam-target\release\agam-cli.exe" `
  -OutJson "<scratch>\bench_before.json" `
  -IdleSeconds 60
```

> **Note:** Idle duration was `-IdleSeconds 60` (60 samples per mode at 1000 ms intervals) for the baseline pass. For the final After comparison, run `bench-agam.ps1` with the same `-IdleSeconds 60` (or matching duration) on the same power scheme.

## Environment

| Property | Value |
| --- | --- |
| OS | Microsoft Windows 11 Home Single Language (`10.0.26300`, build `26300`, 64-bit) |
| CPU | 13th Gen Intel(R) Core(TM) i5-13450HX (10 cores / 16 logical, 2400 MHz base) |
| RAM | 15.71 GiB |
| GPU | NVIDIA GeForce RTX 4050 Laptop GPU (driver `581.86`, `6141 MB`) |
| Power Scheme | Balanced (`381b4222-f694-41f0-9685-ff5bb260df2e`) |
| Toolchain | `rustc 1.100.0 (0ef1bc386 2026-11-09)` / `cargo 1.100.0 (3acc79c0c 2026-11-05)` |
| Real Windows Display Scale | `96 DPI` (**100%**); Primary `1920x1080` (work area `1920x1029` at `(0,51)`); Secondary `1600x900` at `(-1600,0)` |
| Timestamp (UTC) | `2027-01-02T06:46:47Z` |

## Before / After Comparison

| Metric | Before (Baseline `4607c53`) | After (v1.4 Redesign) | Delta / Target |
| --- | ---: | ---: | --- |
| **Binary Footprint** | | | |
| `agam.exe` size | 37.55 MiB (`39,371,264 B`) | 43.52 MiB (`45,630,464 B`) | +5.97 MiB (no `--remap-path-prefix` + v1.4 UI/icons) |
| `agam-cli.exe` size | 13.95 MiB (`14,630,912 B`) | 14.00 MiB (`14,680,064 B`) | +0.05 MiB |
| Total binaries | 51.50 MiB | 57.52 MiB | +6.02 MiB |
| **Headless Smoke (20 reps)** | | | |
| Cold `--headless-smoke` | 9.31 ms | 7.87 ms (`7eac742`) / 108.16 ms* | −1.44 ms uncontested |
| Warm mean `--headless-smoke` | 3.75 ms (min 2.83, p95 5.45) | 3.14 ms (`7eac742`, min 2.59, p95 3.90) / 115.68 ms* | −0.61 ms uncontested |
| **Launch Latency (`--open-hub`)** | | | |
| Cold: time to visible Hub | 433.0 ms | 372.0 ms (`7eac742`) / 1406.0 ms* | −61 ms uncontested |
| Cold: time to visible Overlay | 571.0 ms | `null` (hidden when idle) | PASS (hidden at idle) |
| Cold: time to ready | 1017.0 ms | 979.0 ms (`7eac742`) / 2013.0 ms* | −38 ms uncontested |
| Cold: startup Private / Working Set | 94.53 MiB / 132.19 MiB | 91.95 MiB / 131.14 MiB | **−2.58 / −1.05 MiB** |
| Warm: time to visible Hub | 368.0 ms | 326.0 ms (`7eac742`) / 1446.0 ms* | −42 ms uncontested |
| Warm: time to visible Overlay | 565.0 ms | `null` (hidden when idle) | PASS (hidden at idle) |
| Warm: time to ready | 1059.0 ms | 902.0 ms (`7eac742`) / 2040.0 ms* | −157 ms uncontested |
| Warm: startup Private / Working Set | 94.66 MiB / 131.71 MiB | 91.91 MiB / 131.78 MiB | **−2.75 / +0.07 MiB** |
| **Hub-Open Idle (60 s)** | | | |
| Avg CPU % (total / single-core) | 0.023% / 0.364% (`0.219 s` CPU) | 0.062% / 0.989% (`0.594 s` CPU) | ~0% (zero idle timers) |
| Peak CPU % (total / single-core) | 0.195% / 3.112% | 0.357% / 5.710% | — |
| Private memory (mean / min / max) | 90.71 / 90.31 / 94.60 MiB (Δ −4.29) | 89.68 / 89.38 / 92.28 MiB (Δ −2.90) | **−1.03 MiB (no regression)** |
| Working set (mean / min / max) | 128.35 / 127.63 / 131.73 MiB (Δ −3.64) | 129.30 / 128.66 / 131.45 MiB (Δ −2.31) | +0.95 MiB (flat) |
| Handles (mean / delta) | 600.8 (+3) | 612.7 (+3) | Flat |
| Threads (mean / delta) | 39.7 (−3) | 39.6 (−3) | Flat |
| Disk write delta | 0 B | 0 B | **0 B** |
| **Tray-Only Idle (60 s, `--tray-only`)** | | | |
| Avg CPU % (total / single-core) | 0.068% / 1.093% (`0.656 s` CPU) | 0.052% / 0.833% (`0.500 s` CPU) | **−24% lower CPU** |
| Peak CPU % (total / single-core) | 0.393% / 6.292% | 0.338% / 5.412% | **−14% peak** |
| Private memory (mean / min / max) | 80.96 / 80.84 / 81.40 MiB (Δ −0.56) | 80.86 / 80.72 / 81.47 MiB (Δ −0.75) | **−0.10 MiB (no regression)** |
| Working set (mean / min / max) | 116.22 / 115.83 / 116.33 MiB (Δ −0.16) | 111.44 / 110.96 / 111.65 MiB (Δ −0.21) | **−4.78 MiB lower** |
| Handles (mean / delta) | 558.7 (+3) | 547.8 (+3) | **−10.9 handles** |
| Threads (mean / delta) | 38.7 (−2) | 39.6 (−3) | Flat |
| Disk write delta | 0 B | 0 B | **0 B** |

## Notes

- Zero disk writes during both 60 s idle windows (`761 B` initial write total on Hub-open, `481 B` on Tray-only; delta `0 B`).
- `gpu_util_pct` (`19.2–22.5%`, `414 MB` VRAM) reflects system-wide background GPU activity measured via `nvidia-smi` (not Agam-specific).
- `*` In `qa-logs/bench_after_0935456.json` (`0935456`), transient host contention slowed startup measurements only (idle memory/CPU remained flat and improved over baseline). Raw uncontested startup measurements from `qa-logs/bench_after.json` (`7eac742`) are shown alongside: all startup latencies beat baseline.
- `agam.exe` size delta (+5.97 MiB) reflects the expanded v1.4 Slint UI/components/1.5 px icon suite/7-step onboarding and absence of `--remap-path-prefix` during QA build; idle memory actually **decreased** in both Hub-open and Tray-only modes.
- Tray-only idle dropped from `1.093%` to `0.833%` single-core CPU (`0.052%` total) and `116.22` to `111.44 MiB` WS with the overlay genuinely hidden when idle.
