# Agam v1.4 ("Warm Quiet Studio") — Independent Release Readiness Review

- **Branch / Commit Reviewed:** `redesign/experience` @ `41b3575` (code at `9098d79`) in `D:\AGAM-redesign`
- **Binary Tested:** `D:\agam-target\release\agam.exe` (`43.51 MiB`, `45,622,784 B`)
- **Review Mode:** Independent, read-only code/diff/design/perf audit + live fresh-eyes walkthrough (no edits to Rust/Slint source code; `D:\AGAM` untouched)
- **Date:** 2027-01-02

## Verdict: **NO-GO (Conditional GO after 2 small P1 fixes)**

The v1.4 redesign is visually cohesive, faithful to `DESIGN_DIRECTION.md`, cleanly scoped, well-tested (`177 passed / 0 failed`), and free of idle CPU/memory regressions. However, independent fresh-eyes testing uncovered **two real P1 defects** in onboarding-skip restart behavior and `--config` save-path isolation that should be fixed and re-verified before merging to `main` or tagging v1.4:

| ID | Severity | Owner | File / Line | Summary |
| --- | --- | --- | --- | --- |
| **REV-001** | **P1** | `@onboarding` | `crates/agam-ui/src/lib.rs:2428` | Restarting after **Skip setup** (with 0 history items) forcibly re-opens the full-window Onboarding takeover instead of landing on **Home** with the `"Finish setup · 1 of 7"` resume banner. |
| **REV-002** | **P1** | `@shell` | `apps/agam/src/main.rs:62-70` | Passing `--config <path>` loads from `<path>` but never updates `paths.config_file`, so runtime saves write to `paths.config_file` (`<data_dir>\config\config.toml` or real `%APPDATA%\agam\config.toml` if `--data-dir` is omitted) instead of `<path>`. |

Once **REV-001** and **REV-002** are patched (each is a 1-line fix + regression test) and spot-checked, this branch is **GO** for merge to `main` (subject to the non-blocking items and version bump listed in §6).

---

## 1. Blocker Details & Exact Repro

### REV-001 (P1, `@onboarding`) — Skipped onboarding re-opens full-window takeover on restart
- **Location:** `crates/agam-ui/src/lib.rs:2428`
  ```rust
  total_history == 0 && !st.config.onboarding_completed
  ```
- **Repro:**
  1. Launch `D:\agam-target\release\agam.exe --open-hub --data-dir <fresh_temp_dir>`.
  2. Confirm Step 1 of 7 appears; click **Continue** (advances to Step 2 of 7; `Continue` disabled).
  3. Click **Skip setup**. App lands on **Home** showing `"Finish setup · 1 of 7"` banner.
  4. Verify `<fresh_temp_dir>\config\config.toml` persisted:
     - `onboarding_completed = false`
     - `onboarding_skipped = true`
     - `onboarding_step = 2`
     - `[onboarding_steps] 1 = "done", 2..7 = "pending"`
  5. Close and relaunch `agam.exe --open-hub --data-dir <fresh_temp_dir>`.
- **Expected:** Lands on **Home** with the `"Finish setup · 1 of 7"` resume banner (clicking **Resume setup** jumps to Step 2 of 7).
- **Actual:** Forcibly re-opens full-window Onboarding takeover at Step 2 of 7.
- **Suggested fix:** Change `lib.rs:2428` to:
  ```rust
  total_history == 0 && !st.config.onboarding_completed && !st.config.onboarding_skipped
  ```
  and add a unit test covering skip → restart landing on Home (not tab 6) while keeping `should_show_resume_banner() == true`.

### REV-002 (P1, `@shell`) — `--config <path>` loads override but saves to `paths.config_file`
- **Location:** `apps/agam/src/main.rs:62-70`
  ```rust
  let paths = match &cli.data_dir {
      Some(root) => AppPaths::from_data_dir(root),
      None => AppPaths::discover()?,
  };
  let config_path = cli
      .config
      .clone()
      .unwrap_or_else(|| paths.config_path().to_path_buf());
  let config = Config::load(&config_path)?;
  ```
- **Repro:**
  1. Create empty `<tmp>\config\config.toml` (`2 B`) and `<tmp>\data\`.
  2. Launch `agam.exe --open-hub --config <tmp>\config\config.toml --data-dir <tmp>\data`.
  3. Click **Continue** → **Skip setup**.
- **Expected:** `<tmp>\config\config.toml` is updated with `onboarding_step = 2`, `onboarding_skipped = true`.
- **Actual:** `<tmp>\config\config.toml` remained untouched (`2 B`), while `<tmp>\data\config\config.toml` was written (`966 B`). On restart with the same `--config` + `--data-dir` flags, Agam reloaded the empty `<tmp>\config\config.toml` and reset to Step 1 of 7.
- **Risk:** Launching with `--config <temp>` **without** `--data-dir` reads `<temp>` while runtime saves silently overwrite the user's real `%APPDATA%\agam\config.toml`. This also explains the `smoke.ps1` `settings-persistence` warning (`darkInConfig=False`) when checking the `--config` file.
- **Suggested fix:** Make `paths` mutable and, when `cli.config` is `Some(ref p)`, set `paths.config_file = p.clone()` (and update `paths.config_dir` to `p.parent()` if present) before passing `paths` into `UiContext`.

---

## 2. Fresh-Eyes First-Run Walkthrough

Executed live against `D:\agam-target\release\agam.exe --open-hub` with isolated temp directories:
- **Window & overlay hygiene:** Visible windows were only `Agam` (`1056x719`) and OS/winit helper `'' class='Winit Thread Event Target' 16x16`. `Agam Overlay` remained genuinely hidden when idle. Zero stray `agam.exe` processes remained after cleanup.
- **7-step takeover & honest gating:**
  - Step 1 launched full-window with no sidebar; `Continue` exposed `Enabled=True` in UIA.
  - Clicking `Continue` moved to Step 2 (`Choose your language`, `Whisper Tiny EN (FP16, GGML)`). Step 2 `Continue` exposed `Enabled=False` with helper text `"Start downloading a speech model to continue."`.
  - Clicking `Skip setup` navigated to Home showing the `"Finish setup · 1 of 7"` yellow resume banner (`Resume setup` uses secondary style so only one primary yellow CTA competes per section).
  - Step 6 (`Try in another app`) explicitly states `"Copying the prompt does not complete this step."` and `on_copy_sample_prompt` (`lib.rs:2106-2118`) only sets `prompt_copied = true`, never `Done`.
  - Restarting with `--data-dir` alone resumed at **Step 2 of 7** (`Continue` disabled), proving `OnboardingVm::from_config` + `sync_onboarding_full` work accurately — only the auto-reopen guard (`REV-001`) is missing `!onboarding_skipped`.
- **UI-034 live verification:** Although QA's committed `docs/redesign/screenshots/after/home-maximized@1.0.png` and `home-1920x1080@1.0.png` were stale captures from Pass 1 (`1:06 PM`, `7eac742`), live maximizing of `9098d79` at `1936x1045` confirmed **UI-034 IS FIXED**: Home spans the full centered `880 px` column cleanly with crisp alignment.
- **Visual spot-check (`docs/redesign/screenshots/after/*.png`):** Reviewed `home@1.0.png`, `home@1.0-dark.png`, `home-row-hover@1.0.png`, `home-820x560@1.0.png`, `models@1.0.png`, `models@1.0-dark.png`, `settings-dictation@1.0.png`, `settings-privacy@1.0.png`, `settings-about@1.0.png`, `meetings-detail-1366x768@1.0.png`, and `onboarding-step1..7@1.0.png`. All look clean, balanced, and consistent across Light (`#FAF9F5`) and Dark (`#101010`), with crisp `Noto Sans Tamil` glyphs, collapsed `64 px` icon rail at `820x560`, full-height Settings `ScrollView` + model catalog + all 3 API keys + About paths, and auto-sizing Meetings split view.

---

## 3. Diff, Scope Hygiene & Design-System Audit

- **Diff scope (`main...redesign/experience`):**
  - **Zero edits** to `crates/agam-asr`, `crates/agam-models`, `crates/agam-engine`, `Agam-Website/`, root `Cargo.toml`, or `Cargo.lock`.
  - `crates/agam-ui/Cargo.toml`: **no new runtime dependencies** (only added `Win32_Graphics_Gdi` and `Win32_UI_HiDpi` features to the existing `windows = "0.101"` crate).
  - Hardcoded `"whisper-base"` refs in `crates/agam-ui/`: **zero runtime references** (only 2 test fixtures at `crates/agam-ui/src/onboarding_vm.rs:929` and `:956`). Baseline `crates/agam-core/src/config.rs:77` retains untouched `default: "whisper-base"`.
- **Design-system compliance (`docs/redesign/DESIGN_DIRECTION.md`, `DESIGN.md`):**
  - 4 px spacing tokens (`4 / 8 / 12 / 16 / 20 / 24 / 32 / 48`), radii (`5 / 7 / 10 / 14` with `14` reserved for onboarding & overlay), type scale (Manrope / Inter / JetBrains Mono / `Noto Sans Tamil 14 px`), `216 px → 64 px` sidebar rail, `64 px` page headers, `880 px` content column, no card grids, strict yellow usage, `2 px` focus rings (`ink` light / `yellow` dark).
  - `Theme.reduce-motion` wired to Windows `SPI_GETCLIENTAREAANIMATION` via `overlay_pos::system_animations_enabled()` (`crates/agam-ui/src/lib.rs:172`, `overlay_pos.rs:101-116`).
  - Zero idle animations or looping `.slint` animations; `wave_timer` (50 ms) runs strictly while `recording`, `dot_timer` (240 ms) strictly while `processing && !reduce_motion` (`lib.rs:2718-2770`).

---

## 4. Honest-Onboarding & TinyASR Contract Check

- **Honest onboarding (`crates/agam-ui/src/onboarding_vm.rs`):** Unit tests match implementation across every real gate:
  - Steps 2–6 reject `continue_step()` until preconditions pass.
  - Step 2 unlocks `Continue` on download start, marks `Done` only when `file_exists && sha_verified && asr_ready`, and re-locks on failure.
  - Step 3 enforces `≥300 ms` cumulative speech above `MIC_RMS_THRESHOLD` (capped at `120 ms` per frame), gated strictly to `current_step == 3`; device change resets verification.
  - Step 4 tracks left/right physical keys independently and requires a real `HotkeyEvent::Pressed(HotkeyKind::PushToTalk)` from the global hook; preset change clears confirmation.
  - Step 5 requires `asr_ready && word_count >= 1` (read-only output area).
  - Step 6 rejects prompt copy, Notepad launch, `ClipboardOnly`, `Failed`, `agam.exe` (name or PID), and unknown target process; skip records `Skipped` and preserves the resume banner.
  - Config roundtrip preserves `current_step`, `skipped_setup`, `completed`, and per-step statuses.
- **TinyASR contract (`docs/redesign/ASR_UI_CONTRACT.md`):** **Ready for clean merge.**
  - `crates/agam-ui/src/models_vm.rs` isolates `EngineKind`, `ModelUiState`, `UiDownloadPhase`, `ModelDescriptorExtras`, `infer_engine_kind`, `infer_streaming` (honoring `active_asr_streaming: Option<bool>`), and `default_asr_backends()` (catalog-driven).
  - `crates/agam-ui/ui/overlay.slint` gates pill widening (≤520 px single-line tail) strictly on `streaming-enabled`.
  - `crates/agam-ui/src/lib.rs:2985-2988` truncates error pill text to `OVERLAY_ERROR_MAX_CHARS`.
  - `lib.rs:178` initializes `active_asr_streaming: false` until `EngineStatus::active_asr_streaming` lands from `feat/tinyasr-integration`.

---

## 5. Performance Delta Assessment (`docs/redesign/PERFORMANCE.md`)

- **Hub-open idle CPU (`0.023%` → `0.062%` total / `0.364%` → `0.989%` 1c):** **Normal run-to-run jitter — NOT a lingering timer or animation loop.**
  - Code audit confirmed only two `TimerMode::Repeated` timers exist (`wave_timer`, `dot_timer`), both stopped when idle; zero infinite `.slint` animations; overlay hidden when idle.
  - In `qa-logs/bench_after_0935456.json` (`60 s`), `cpu_pct_total` had `min = 0.0%`, `end = 0.0%`, `p95 = 0.211%`, `max = 0.357%`, disk write delta **`0 B`**, private memory **`−2.90 MiB`** drift (`89.68 MiB` mean, **`−1.03 MiB`** vs baseline), and handles flat (`605 → 608`).
  - Independent live checks confirmed near-zero idle CPU: `0.039%` total / `0.625%` 1c (5 s) and `0.037%` total / `0.586%` 1c (8 s).
  - Note: baseline `tray_only` (`0.068%` / `0.656 s`) was already higher than baseline `hub_open` (`0.023%` / `0.219 s`), showing the `0.2–0.7 s` per 60 s band is OS/winit/AccessKit scheduling noise.
  - Note: `qa-logs/bench_after.json` (`7eac742`) recorded an outlier `9.58 s` Hub-open idle burst (`0.997%` total) under host contention that disappeared in `0935456` (`0.594 s`).
- **Binary size (`agam.exe` `37.55` → `43.52 MiB`, `+5.97 MiB`):** **Expected UI expansion, not asset bloat or regression.**
  - Bundled fonts were **unchanged** vs `main` (`total fonts + icons = 1.57 MiB`).
  - `agam-cli.exe` (which does not link `agam-ui`) grew by only **`+0.05 MiB`** (`13.95` → `14.00 MiB`).
  - The `+5.97 MiB` increase in `agam.exe` reflects expanded Slint generated UI code, 39 compiled SVG icons, and ~9.5k net lines added in `crates/agam-ui` (plus QA builds omitting `--remap-path-prefix`). Idle private memory actually **decreased** in both Hub-open (`−1.03 MiB`) and Tray-only (`−0.10 MiB`) modes.

---

## 6. Remaining Limitations, Deferred Items & Risks

- **Release version bump (pre-tag):** `Cargo.toml:19` is still `1.3.2` (reflected in Settings → About and `agam.log`). Bump to `1.4.0` before tagging/releasing v1.4.
- **Deferred tracked defects (non-blocking):**
  - `UI-042` (P3, `@screens`): `2×` `Keycap` stretches vertically in `settings.slint:363` (wrap in `VerticalLayout { alignment: center; }`).
  - `UI-043` (P3, `@screens`): `"Ctrl+Super double-tap"` slightly clips trailing `p` in `settings.slint:370` (`160 px` mono `TextField`).
  - `UI-021` (P2, `@shell` / `agam-store`): Add lightweight SQL `audio_opus IS NOT NULL` boolean query so Home Replay button activates without loading 200 blobs into RAM.
  - `UI-016` (P2, OS/env): Under simulated `SLINT_SCALE_FACTOR=1.5/2.0`, OS min-track size does not update, shrinking logical viewport below `820x560`.
- **Minor review observations (P3, non-blocking):**
  - `components.slint:105` `Button` omits `accessible-action-default => { root.clicked(); }`, so UIA `InvokePattern` throws `Unsupported Pattern` (mouse and keyboard Enter/Space work properly).
  - `settings-dictation@1.0.png`: `Polish selection` text field sits slightly above its keycap baseline vertically.
  - QA's committed `home-maximized@1.0.png` and `home-1920x1080@1.0.png` are Pass 1 captures (live `9098d79` confirmed fixed).
- **Unverified environments / manual checks recommended pre-release:**
  - **Real Windows 125–200% DPI scaling** (current host is `96 DPI` / `100%`; only simulated `SLINT_SCALE_FACTOR` was tested).
  - **Windows system tray menu** unattended capture (verified by code audit of `crates/agam-ui/src/tray.rs` and `icons.rs`; recommend one manual right-click check on the taskbar overflow icon).
  - **End-to-end live mic/hotkey/Notepad dictation** through Steps 3–6 with a downloaded model (verified via `onboarding_vm.rs` unit tests; run once interactively with real hardware before shipping).
