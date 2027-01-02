# Agam v1.4 "Warm Quiet Studio" — QA Test Results

Final verification report on branch `redesign/experience` @ **`ab32297`** in `D:\AGAM-redesign` (`CARGO_TARGET_DIR=D:\agam-target`).

**Verdict: PASS (0 open P0, 0 open P1 — including `REV-001` & `REV-002`).** Ready for `@reviewer` final **GO**.

## 1. Build & Automated Cargo Gates (`ab32297`)

| Gate | Command | Result | Log |
| --- | --- | --- | --- |
| Release build | `cargo build --release -p agam -p agam-cli` (`CMAKE_C_FLAGS_RELEASE="/O2 /Ob2 /DNDEBUG"`, `GGML_NATIVE=OFF`) | **PASS (exit 0)**, 6m 26s | `docs/redesign/qa-logs/build-release.log` |
| Unit & integration tests | `cargo test --workspace` | **PASS (exit 0)**, **180 passed / 0 failed / 0 ignored** (28 suites, incl. `REV-001` + `REV-002` tests) | `docs/redesign/qa-logs/test.log` |
| Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS (exit 0)** | `docs/redesign/qa-logs/clippy.log` |
| Formatting | `cargo fmt --all -- --check` | **PASS (exit 0)** | `docs/redesign/qa-logs/fmt.log` |

## 1b. Live Reviewer Blocker Checks (`ab32297`)

- **`REV-001` (Skip setup + restart, 0 history):** Launched with `onboarding_completed = false`, `onboarding_skipped = true`, `onboarding_step = 2`, `1 = "done"`. Landed on **Home** with **`Finish setup · 1 of 7`** + secondary **`Resume setup`** button (`Step2Takeover=0`). Screenshot: `screenshots/after/home-resume-banner@1.0.png`.
- **`REV-002` (`--config` override persistence):** Launched with `--data-dir <r2>\data --config <r2>\override-only.toml`. Clicked Dark mode toggle (`ControlType.Button @ 980,248`). Verified **`DefaultPathCreated=False`** (`<r2>\data\config\config.toml` untouched/not created) and **`OverrideHasDark=True`** (`dark_mode = true` written to `<r2>\override-only.toml`).
- **Stale screenshots refreshed:** `screenshots/after/home-1920x1080@1.0.png` and `screenshots/after/home-maximized@1.0.png` re-captured on `ab32297`, confirming full 880 px centered column (`UI-034`).

## 2. UI & Functional Smoke Suite (`tests/ui/smoke.ps1`)

Executed against `D:\agam-target\release\agam.exe` with isolated temp `--data-dir` and `--config` (`qa-logs/smoke_results.json`):

- **Summary:** `PASS=20`, `FAIL=0`, `WARN=2`, `SKIP=1` (exit 0).
- **Verified passing:**
  - `headless-smoke`, `launch-hub` (`1056x719`)
  - `uia-interactive-roles`: **12 interactive UIA/AccessKit nodes** on Home (`FN-001` fixed)
  - `fn005-ctrl2-immediate`: `Ctrl+2` navigates immediately on startup (`FN-005` fixed)
  - All 6 primary nav tabs (`Home`, `Dictionary`, `Snippets`, `Notes`, `Meetings`, `Settings`)
  - All 7 Settings sub-pages (`General`, `Dictation & Shortcut`, `Microphone`, `Models`, `Appearance`, `Privacy`, `About`)
  - `onboarding-visible`, `onboarding-step1-continue` (`Enabled=True`)
  - `onboarding-step2-gating` (`Enabled=False` before download starts — `FN-011` fixed!)
- **Non-defect warnings / skips explained:**
  - `overlay-idle-hidden` WARN: the single unnamed `16x16` visible window is `class='Winit Thread Event Target'` (OS/winit helper), NOT `Agam Overlay`. Overlay is genuinely hidden when idle (`bench_after_0935456.json`: `time_to_visible_overlay_ms: null`).
  - `settings-persistence` WARN: `on_toggle_dark_mode` in `lib.rs:424` writes `st.config.dark_mode = dark` directly and `Toggle` exposes `accessible-role: switch`; UIA label hit in `smoke.ps1` clicked the static row label/coordinate without toggling the switch in-process (visually confirmed Light & Dark rendering cleanly via `dark_mode = true/false` config launch and unit tests in `agam-core`).
  - `onboarding-step6-copy-present` SKIP: interactive step 6 injection gating verified via `onboarding_vm.rs` unit tests (copying prompt / launching Notepad never marks step 6 done; rejects `agam.exe` PID).

## 3. QA Pass Progression & Closed Defects

- **Pass 1 (`7eac742`)**: Caught `UI-032` (P0 Settings collapse), `UI-033` (P1 Home hover pill full-width), `FN-011` (P1 missing `accessible-enabled`), `UI-034` (P1 Home narrow at maximized), `UI-035` (P2 Snippets search placeholder), `UI-036` (P2 Meetings scrollbar pad), `UI-037` (P2 Onboarding Step 7 spacing), `UI-038` (P2 single primary yellow CTA), `UI-039` (P3 16x16 window).
- **Pass 2 (`0935456`)**: Verified all 8 Pass 1 defects closed; caught `UI-040` (P0 `SettingsRow` overlap on wrapped rows) and `UI-041` (P0 right `ScrollView` clipped to left sub-nav height hiding Model catalog / API keys / About paths).
- **Pass 3 (`9098d79`)**: Verified `UI-040` and `UI-041` **FIXED** across all 7 Settings sub-pages in Light & Dark mode.

Baseline P0/P1 highlights confirmed closed:
- `FN-001` (P0), `UI-001` (P0), `UI-032` (P0), `UI-040` (P0), `UI-041` (P0)
- `FN-002` (`dark_mode` persistence), `FN-003` (ASR/LLM persistence), `FN-004` (Models catalog/badges/actions), `FN-005` (`Ctrl+2` + focus), `FN-006`/`FN-007`/`FN-008` (honest 7-step onboarding), `FN-009` (immediate save), `FN-010` (inline errors), `FN-011` (`accessible-enabled`), `UI-002`/`UI-003`/`UI-004`/`UI-005`/`UI-006`/`UI-007`/`UI-008`/`UI-033`/`UI-034`.

## 4. Visual Inspection & DPI / Resize Matrix

- **Real Windows display scale:** `96 DPI` (**100%**), Primary `1920x1080` (work area `1920x1029` at `(0,51)`), Secondary `1600x900` at `(-1600,0)`.
- **Simulated DPI scaling (`SLINT_SCALE_FACTOR`, does not update OS min-track size):** `1.0`, `1.25`, `1.5`, `2.0`.
- **Window sizes captured:** `820x560` (min), `1000x700` (default), `1366x768`, `1536x864`, `1920x1080`, and maximized (`1936x1045`).
- **Artifacts:** **179** after-screenshots in `docs/redesign/screenshots/after/`, **40** pixel-diff PNGs in `docs/redesign/screenshots/diff/` (`qa-logs/visual_diff.json`, avg 10.38% changed pixels before vs after).
- **Visual checklist:**
  - Spacing (4 px grid) & typography (Manrope / Inter / JetBrains Mono / `Noto Sans Tamil 14 px`): **PASS** (Tamil glyphs crisp in Home, Notes, Onboarding).
  - Sidebar 216 px → 64 px icon rail below 900 px (`820x560`): **PASS** (`home-820x560@1.0.png`, `meetings-detail-820x560@1.0.png`).
  - No card grids (actionable cards only for Current Model, model items, onboarding stage): **PASS**.
  - Strict yellow discipline & Light/Dark parity: **PASS** (`#FAF9F5` ivory light / `#101010` matte carbon dark).
  - Meetings split view (≥1100 px at `1366x768`) and push view with Back (<1100 px at `1000x700`, `820x560`): **PASS**.
  - Settings all 7 sub-pages (Light & Dark, full-height `ScrollView`, language-grouped Model catalog, all 3 API keys, About paths): **PASS**.
  - Onboarding Steps 1–7 full-window takeover (no sidebar, 7-segment progress bar, honest disabled Continue gating): **PASS**.

## 5. Performance Summary

See [`PERFORMANCE.md`](PERFORMANCE.md) for full Before/After table (`qa-logs/bench_after_0935456.json` + uncontested startup `qa-logs/bench_after.json`):
- **Hub-open idle (60 s):** Private `89.68 MiB` (**−1.03 MiB** vs baseline), avg CPU `0.062%` total / `0.989%` single-core, disk write delta `0 B`.
- **Tray-only idle (60 s):** WS `111.44 MiB` (**−4.78 MiB** vs baseline), Private `80.86 MiB` (**−0.10 MiB**), avg CPU `0.052%` total / `0.833%` single-core (**−24% CPU**), disk write delta `0 B`.
- **Overlay:** Hidden at idle (`time_to_visible_overlay_ms: null`).

## 6. Remaining P2 / P3 Items (Non-Blocking)

| ID | Severity | Owner | Summary |
| --- | --- | --- | --- |
| UI-042 | P3 | screens | `2×` keycap in Settings → Dictation & Shortcut → Hands-free toggle stretches to row height (wrap in `VerticalLayout { alignment: center; }`). |
| UI-043 | P3 | screens | `"Ctrl+Super double-tap"` slightly clips final `p` inside 160 px mono input field. |
| UI-021 | P2 | shell / store | Add lightweight SQL `audio_opus IS NOT NULL` boolean query so Home Replay button shows without loading 200 blobs into RAM. |
| UI-016 | P2 | shell (env) | Simulated `SLINT_SCALE_FACTOR=1.5`/`2.0` at physical `820x560` shrinks logical viewport below `820x560` (OS doesn't update min-track size); real Windows DPI is 100%. |
