# Agam v1.4 — "Warm Quiet Studio" Design Direction

**Directions considered:**
- **A, "Quiet Studio"** (Linear-dense, hairlines, monochrome with a yellow accent).
- **B, "Warm Paper"** (editorial, big type, generous whitespace).
- **C, "Command-first"** (Raycast palette-centric).

**Chosen: A, with B's warmth, named "Warm Quiet Studio".** The reasoning: A fits a utility that lives in the tray, and B's ivory warmth carries Agam's personality. C's palette becomes a later feature, not the shell.

## Grid and type
- **Spacing:** 4 px base. Allowed steps are 4 / 8 / 12 / 16 / 20 / 24 / 32 / 48 and nothing else.
- **Type scale:**

  | Use | Font | Size / weight | Extra |
  |---|---|---|---|
  | Caption, mono | JetBrains Mono | 11 | |
  | Meta | Inter | 12 | |
  | Body | Inter | 13 | line height 1.45 |
  | List title / strong body | Inter SemiBold | 14 | |
  | Section title | Manrope SemiBold | 16 | |
  | Page title | Manrope Bold | 22 | letter spacing −0.4 |
  | Onboarding display | Manrope Bold | 32 | letter spacing −0.8 |
- **Tamil** text always uses Noto Sans Tamil at 14.

## Components and surfaces
- **Radii:** 5 / 7 / 10 / 14 (14 is for onboarding and overlay surfaces only).
- **Control heights:** button sm 28 / md 32 (default) / lg 40 (onboarding primary only); input 32; nav item 32. Icons are 16 in nav, 14 inline, 1.5 px stroke, one consistent family in `icons.rs`.
- **Shell:** the sidebar is 216 px and collapses to a 64 px icon rail below 900 px window width.
  - Active nav item: lemon background plus a 2 px ink bar (yellow bar in dark mode).
  - Content column: max 880 px, centred, 32 px gutters (20 px below 900 px width).
  - Page header: 64 px tall; title 22 with a 13 px secondary subtitle.
- **No card grids.** Sections are separated by 24–32 px of space and hairline borders. Use cards only for actionable objects: model cards, the current-model panel, and onboarding panels.
- **Elevation:** hairline borders only. A single soft shadow is reserved for the overlay, popovers, and menus.
- **Yellow** is used only for:
  - the primary CTA fill (with ink text)
  - the listening state
  - the active nav bar in dark mode
  - the dark-mode focus ring

  Focus rings are 2 px (ink in light mode, yellow in dark mode) and appear on every focusable control.
- **Motion:**

  | Use | Duration / easing |
  |---|---|
  | Hover and press | 120 ms ease-out |
  | Page and step transitions | 180–240 ms fade plus 8 px slide |
  | Progress changes | animated |

  There must be **zero idle animation**: no animation may run while the window is hidden or the state is idle. Honour the Windows "animation effects" setting (SPI_GETCLIENTAREAANIMATION): when it is off, durations are 0.

## Screens
- **Home:** greeting plus the real shortcut hint. Then one inline stats strip (words today · avg WPM · streak · time saved) with dividers, not four cards. Then "Recent" dictations as a dense list (app name, relative time, 2-line preview, hover actions copy / replay / delete). An unfinished-setup banner ("Finish setup · 4 of 7") appears if onboarding was skipped. Empty states are a one-line explanation plus a single action.
- **Dictionary / Snippets / Notes / Meetings:** shared list-page pattern: header with a primary action at the top right, search field, dense rows, inline edit, and consistent empty, loading, and error states. Meetings get a detail pane that opens as a split view at ≥1100 px and as a push view below that.
- **Settings:** left sub-nav (General, Dictation & Shortcut, Microphone, Models, Appearance, Privacy, About). Rows are label + description on the left and the control on the right, 48 px min height, hairline separated. Changes save immediately with a subtle "Saved" confirmation, and failures are shown inline.
- **Models:** a current-model panel, then a list grouped by language. Each row shows size, speed/accuracy, engine badge (Whisper / TinyASR / Cloud), streaming badge, state (available / downloading x% / verifying / installed / active / failed with retry), and delete. The data comes from `agam-models` descriptors and is never hard-coded.
- **Overlay pill:** bottom-centre, above the taskbar, DPI-aware, never steals focus. 200×40, radius 14.

  | State | Look |
  |---|---|
  | Listening | 7 yellow bars driven by real mic level |
  | Processing | pulsing lavender `#B9A7FF` dot trio |
  | Done | green check for 600 ms, then fade |
  | Error | red icon plus a ≤40-char message; click opens Hub |
  | Streaming partial text (when the contract reports `streaming`) | the pill widens to ≤520 px and shows a single-line tail of partial text |

  Hidden when idle.
- **Tray:** Open Agam · Start dictation (Ctrl+Win) · Model: <name> ▸ · Pause/Resume Agam · Microphone ▸ · Settings · Quit. Use the spiral icon with a paused variant. Send notifications only for model download complete/failed and for blocking errors.

## Onboarding ("Get Started"), full-window takeover with no sidebar
- **Layout:**
  - Top bar: spiral + wordmark on the left, a 7-segment progress bar with "Step n of 7" in the centre, "Skip setup" on the right.
  - Centre column: 520 px, with an interactive stage area, then a 32 px title, then ≤2 lines of 14 px secondary body.
  - Footer: Back (ghost) on the left; "Skip this step" (optional steps only) plus a primary Continue (lg, yellow) on the right.
  - Continue stays disabled until the real condition is met, with a helper line explaining why.
- **Keys and persistence:** Enter = Continue, Alt+Left = Back. Persist `onboarding_step` and per-step status (pending / done / skipped) in config, so the app resumes at the same step after a restart or skip. Home shows the resume banner.

| # | Step | Completion condition (must be real) |
|---|---|---|
| 1 | Welcome: spiral scale/fade-in once, one line of brand copy ("Speak. Agam writes. On your device.") | Continue is always enabled |
| 2 | Language (English, Tamil, Tamil+English, plus whatever languages the registry offers) → recommended model card (size, on-device, speed) with Download | Continue is allowed once the download **started**. The step is *done* only when the model file exists, its SHA is verified, and the engine reports ready. Download progress persists in the top bar across later steps. |
| 3 | Microphone: device picker plus a live level visualiser (real RMS). The mic is open only while this step is visible. | Level above threshold for ≥300 ms of speech |
| 4 | Shortcut: keycaps that light up **per physical key** from real key-down events; presets to change the shortcut | A real hotkey-pressed event from the global hook |
| 5 | Practice: a practice text area and suggested phrases; hold the shortcut and speak | A real transcription result with ≥1 word inserted into the practice area. Needs asr-ready; if the model is still downloading, show its progress. |
| 6 | Another app: "Open Notepad" button (launches notepad.exe) plus instructions | A real injection-success event whose foreground target process ≠ agam.exe. Copying the sample prompt does **not** count. Skippable, and a skip is recorded as *skipped*. |
| 7 | Done: summary of real per-step status (✓ / skipped with "finish later"), shortcut reminder, "Go to Home" with a fade transition | — |

Backend signals this needs (built by the onboarding worker in `agam-platform` / `agam-ui` only):
- per-key modifier state events from the hotkey hook
- injection result carrying the target process name
- mic RMS stream gated to the step
- engine ready / download progress (which already exist)

---

## Reference Findings

Summary of [REFERENCE_STUDY.md](REFERENCE_STUDY.md) (Vowen v0.6.1–0.6.5, Wispr Flow, Raycast, Linear — study only, zero copied assets/code/copy):

- **Vowen (`vowen.ai` / `docs.vowen.ai`):** 11-step modal-card onboarding with 3 hard gates (name, permissions, model ready) and 8 demo steps; bottom-right 6-step checklist pill; collapsible 236 px sidebar; `Inter` / `Onest` / `Geist Mono` (`--radius-chip: 6px`, `--radius-window: 12px`, `--radius-card: 20px`); `150–300 ms` ease-out/expo transitions. Key insight: Vowen explicitly warns Windows users that local models cannot drive live streaming preview, and tells users to check if keys light up on screen during onboarding. **Agam improves on this** with 7 honest hardware-verified steps (zero demos), no idle pill clutter, single Home resume banner, explicit Download buttons (no accidental 2.9 GB card-click downloads), and **real local streaming on Windows via TinyASR**.
- **Wispr Flow:** 16–21 micro-steps with deliberate friction, 500-word milestone, contextual permission timing, floating mic pill, 8 pt grid (`24–32 px` card padding) and tight display tracking. **Agam adopts** the causal ordering (in-app practice before external-app injection) and ~520 px narrow reading column, while rejecting multi-step marketing quizzes.
- **Raycast:** Strict 4 px grid, hairline-bordered layered surfaces, restrained accent discipline, dense rows, realistic physical keycaps, inline feedback. **Agam adopts** all of these, keeping `Ctrl+K` command palette as a later feature.
- **Linear:** Slightly dimmer 220–240 px sidebar (`~200 ms` transition), unified page headers, hairline separation for calm density, crisp Inter weights. **Agam adopts** the 216 px → 64 px collapsible sidebar, 64 px unified page headers, and card-grid-free layout, blended with warm ivory personality.
