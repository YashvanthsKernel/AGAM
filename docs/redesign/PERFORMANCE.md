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
| `agam.exe` size | 37.55 MiB (`39,371,264 B`) | TBD | No major regression |
| `agam-cli.exe` size | 13.95 MiB (`14,630,912 B`) | TBD | No major regression |
| Total binaries | 51.50 MiB | TBD | — |
| **Headless Smoke (20 reps)** | | | |
| Cold `--headless-smoke` | 9.31 ms | TBD | — |
| Warm mean `--headless-smoke` | 3.75 ms (min 2.83, p95 5.45) | TBD | — |
| **Launch Latency (`--open-hub`)** | | | |
| Cold: time to visible Hub | 433.0 ms | TBD | — |
| Cold: time to visible Overlay | 571.0 ms | TBD | (Hidden when idle in v1.4) |
| Cold: time to ready | 1017.0 ms | TBD | — |
| Cold: startup Private / Working Set | 94.53 MiB / 132.19 MiB | TBD | — |
| Warm: time to visible Hub | 368.0 ms | TBD | — |
| Warm: time to visible Overlay | 565.0 ms | TBD | (Hidden when idle in v1.4) |
| Warm: time to ready | 1059.0 ms | TBD | — |
| Warm: startup Private / Working Set | 94.66 MiB / 131.71 MiB | TBD | — |
| **Hub-Open Idle (60 s)** | | | |
| Avg CPU % (total / single-core) | 0.023% / 0.364% (`0.219 s` CPU) | TBD | Target ~0% |
| Peak CPU % (total / single-core) | 0.195% / 3.112% | TBD | — |
| Private memory (mean / min / max) | 90.71 / 90.31 / 94.60 MiB (Δ −4.29) | TBD | No leak / regression |
| Working set (mean / min / max) | 128.35 / 127.63 / 131.73 MiB (Δ −3.64) | TBD | No regression |
| Handles (mean / delta) | 600.8 (+3) | TBD | Flat |
| Threads (mean / delta) | 39.7 (−3) | TBD | Flat |
| Disk write delta | 0 B | TBD | 0 B |
| **Tray-Only Idle (60 s, `--tray-only`)** | | | |
| Avg CPU % (total / single-core) | 0.068% / 1.093% (`0.656 s` CPU) | TBD | Target ~0% |
| Peak CPU % (total / single-core) | 0.393% / 6.292% | TBD | — |
| Private memory (mean / min / max) | 80.96 / 80.84 / 81.40 MiB (Δ −0.56) | TBD | No leak / regression |
| Working set (mean / min / max) | 116.22 / 115.83 / 116.33 MiB (Δ −0.16) | TBD | No regression |
| Handles (mean / delta) | 558.7 (+3) | TBD | Flat |
| Threads (mean / delta) | 38.7 (−2) | TBD | Flat |
| Disk write delta | 0 B | TBD | 0 B |

## Notes

- Zero disk writes during both 60 s idle windows (`1053 B` initial write total on Hub-open, `773 B` on Tray-only; delta `0 B`).
- `gpu_util_pct` (`19.2–22.5%`, `414 MB` VRAM) reflects system-wide background GPU activity measured via `nvidia-smi` (not Agam-specific).
- Tray-only idle shows slightly higher single-core CPU average (`1.093%` vs `0.364%`) with a `6.292%` spike at start of sampling; watch whether v1.4 redesign (hiding overlay when idle + zero idle timers) drops Tray-only idle closer to `0.00%`.
