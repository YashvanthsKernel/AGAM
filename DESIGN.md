---
name: Agam — Vellum Press
description: Calm daylight editorial voice studio on warm vellum paper with 1px hairline seams and tabular acoustic precision.
colors:
  bg-canvas: "#FAF8F3"
  bg-sidebar: "#F2EEE5"
  bg-surface: "#FFFFFF"
  bg-subtle: "#F5F1E8"
  bg-hover: "#F3EFE6"
  bg-nav-active: "#E7E1D4"
  border: "#E3DDD1"
  border-strong: "#D5CEBF"
  border-subtle: "#EDE8DE"
  ink-primary: "#161614"
  ink-secondary: "#4A463E"
  ink-muted: "#666156"
  accent: "#1C4E80"
  accent-hover: "#163E68"
  accent-soft: "#EAF1F8"
  live: "#C9422C"
  live-hover: "#B03622"
  live-soft: "#FCECE9"
  amber: "#B7791F"
  amber-soft: "#FBF3E4"
  success: "#2C6B4F"
  success-soft: "#E8F3ED"
  danger: "#B54231"
  danger-soft: "#FBECE9"
  pill-bg: "#161614"
  pill-fg: "#FAF8F3"
  pill-muted: "#C8C2B6"
  speaker-0: "#1C4E80"
  speaker-1: "#2C6B4F"
  speaker-2: "#8B4C70"
  speaker-3: "#B7791F"
typography:
  display:
    fontFamily: "Source Serif 4, Georgia, serif"
    fontSize: "26px"
    fontWeight: 600
    lineHeight: 1.2
    letterSpacing: "-0.3px"
  headline:
    fontFamily: "Source Serif 4, Georgia, serif"
    fontSize: "18px"
    fontWeight: 600
    lineHeight: 1.25
    letterSpacing: "-0.2px"
  body:
    fontFamily: "Manrope, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.45
  body-emphasis:
    fontFamily: "Manrope, system-ui, sans-serif"
    fontSize: "13.5px"
    fontWeight: 500
    lineHeight: 1.45
  label:
    fontFamily: "Manrope, system-ui, sans-serif"
    fontSize: "12px"
    fontWeight: 500
    lineHeight: 1.35
  mono:
    fontFamily: "JetBrains Mono, monospace"
    fontSize: "11px"
    fontWeight: 400
    lineHeight: 1.35
rounded:
  xs: "5px"
  sm: "7px"
  md: "10px"
  pill: "999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
  2xl: "32px"
components:
  action-btn-primary:
    backgroundColor: "{colors.accent}"
    textColor: "{colors.bg-canvas}"
    rounded: "{rounded.sm}"
    padding: "0px 14px"
    height: "32px"
  action-btn-primary-hover:
    backgroundColor: "{colors.accent-hover}"
  action-btn-live:
    backgroundColor: "{colors.live}"
    textColor: "{colors.bg-canvas}"
    rounded: "{rounded.sm}"
    padding: "0px 14px"
    height: "32px"
  action-btn-live-hover:
    backgroundColor: "{colors.live-hover}"
  action-btn-default:
    backgroundColor: "{colors.bg-surface}"
    textColor: "{colors.ink-primary}"
    rounded: "{rounded.sm}"
    padding: "0px 12px"
    height: "32px"
  destructive-btn:
    backgroundColor: "transparent"
    textColor: "{colors.danger}"
    rounded: "{rounded.sm}"
    padding: "0px 10px"
    height: "28px"
  destructive-btn-hover:
    backgroundColor: "{colors.danger-soft}"
  nav-rail-item:
    backgroundColor: "transparent"
    textColor: "{colors.ink-secondary}"
    rounded: "{rounded.sm}"
    padding: "0px 10px"
    height: "32px"
  nav-rail-item-active:
    backgroundColor: "{colors.bg-nav-active}"
    textColor: "{colors.ink-primary}"
  engine-chip:
    backgroundColor: "{colors.bg-surface}"
    textColor: "{colors.ink-primary}"
    typography: "{typography.mono}"
    rounded: "{rounded.pill}"
    padding: "0px 10px"
    height: "26px"
  keycap:
    backgroundColor: "{colors.bg-canvas}"
    textColor: "{colors.ink-primary}"
    typography: "{typography.mono}"
    rounded: "{rounded.xs}"
    padding: "0px 6px"
    height: "22px"
  vellum-input:
    backgroundColor: "{colors.bg-surface}"
    textColor: "{colors.ink-primary}"
    rounded: "{rounded.sm}"
    padding: "0px 10px"
    height: "32px"
  overlay-pill-idle:
    backgroundColor: "{colors.pill-bg}"
    textColor: "{colors.pill-fg}"
    rounded: "{rounded.pill}"
    width: "76px"
    height: "14px"
  overlay-pill-active:
    backgroundColor: "{colors.pill-bg}"
    textColor: "{colors.pill-fg}"
    rounded: "{rounded.pill}"
    width: "192px"
    height: "34px"
---

# Design System: Agam — Vellum Press

## Overview
**Creative North Star: "Vellum Press"**
Agam is a calm, daylight editorial voice studio crafted for daytime desktop dictation (`seed:67ba7b88b2f67445`). Instead of dark-navy neon-cyan AI dashboards or boxed card clutter, the workspace sits on warm vellum paper with a butter-ivory navigation rail, razor-thin 1px hairline seams, and tabular acoustic precision.

Every view keeps chrome to a minimum so the user's own spoken words take center stage. The Hub window pairs a quiet, light-mode Windows DWM title bar (`#FAF8F3`) with a compact `960×640` shell whose Home screen merges daily telemetry, shortcut affordances, and the live FTS5 transcript feed into one calm sheet. When the user dictates into another app, a non-focus-stealing carbon-ink overlay pill sits bottom-center as a subtle whisper bar (`76×14`) and morphs smoothly into a live acoustic waveform strip (`192×34` or `240×34` with partial captions).

**Key Characteristics:**
- Light-mode-only warm paper palette (`#FAF8F3` canvas, `#F2EEE5` sidebar, `#FFFFFF` inputs and hairline chips) with matching Win32 DWM light title bar.
- Single-source engine status pill in the top-right masthead rather than duplicated telemetry badges.
- Three bundled SIL OFL-1.1 static TrueType families: `Source Serif 4`, `Manrope`, and `JetBrains Mono`.
- 1px hairline dividers (`#E3DDD1` / `#EDE8DE`) and zero heavy drop shadows inside the Hub window.
- Non-activating, topmost, tool-window overlay pill (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, clearing `WS_EX_APPWINDOW`) floating `14px` above the bottom work-area edge.

## Colors
Warm archival neutrals frame focused ink-and-pigment accents with WCAG AA legibility across every daylight label.

### Primary
- **Prussian Blue** (`#1C4E80`): Primary call-to-action fills (Dictate), active input focus borders, active toggle tracks, active engine dot, and primary speaker chip.
- **Prussian Blue Hover** (`#163E68`): Hover and press deepening for primary actions.
- **Prussian Wash** (`#EAF1F8`): Soft tint backing for neutral informational tag chips.

### Secondary
- **Vermilion Live** (`#C9422C`): Active recording pulse dot, stop/live CTA fill, and the tallest acoustic bar inside the `AcousticMark` logo.
- **Vermilion Hover** (`#B03622`): Hover fill for live stop buttons.
- **Vermilion Wash** (`#FCECE9`): Subtle background wash for live recording badges.

### Tertiary
- **Ochre Amber** (`#B7791F` / `#FBF3E4`): Processing shimmer state and fourth speaker chip.
- **Forest Sage** (`#2C6B4F` / `#E8F3ED`): Installed/completed success states and second speaker chip.
- **Mulberry Ink** (`#8B4C70`): Third meeting speaker chip for distinct, high-contrast diarization on vellum.
- **Crimson Danger** (`#B54231` / `#FBECE9`): Quiet destructive text links (`Delete`) that reveal soft tint only on hover.

### Neutral
- **Warm Vellum** (`#FAF8F3`): Main Hub canvas and Win32 DWM caption color (`0x00F3F8FA` BGR).
- **Butter Ivory** (`#F2EEE5`): Slim 196px left navigation rail.
- **Pure Sheet** (`#FFFFFF`): Input fields, dropdown triggers, hairline default buttons, and engine chip.
- **Subtle Linen** (`#F5F1E8`): Quiet tinted surfaces and hover backings.
- **Nav Hover** (`#F3EFE6`) and **Nav Active** (`#E7E1D4`): Sidebar selection progression.
- **Hairline Seam** (`#E3DDD1`), **Keycap Rim** (`#D5CEBF`), and **Subtle Rule** (`#EDE8DE`): Structural dividers and sculpted 3D borders.
- **Carbon Ink** (`#161614`): Primary body ink, Win32 DWM caption text (`0x00141616` BGR), `AcousticMark` tile, and floating overlay pill fill.
- **Graphite Ink** (`#4A463E`): Secondary prose and inactive nav labels.
- **Warm Stone** (`#666156`): Muted labels, timestamps, placeholders, and helper captions (calibrated to ~5.7:1 contrast on `#FAF8F3`, passing WCAG AA at `11px–12px`).
- **Pill Foreground** (`#FAF8F3`) and **Pill Muted** (`#C8C2B6`): High-contrast ink on the carbon overlay pill.

### Named Rules
**The One-Source Engine Rule.** Show the active ASR and LLM pairing in a single masthead pill (`parakeet · rules`); do not scatter redundant engine badges across cards or footers.

**The Quiet Destructive Rule.** Render delete actions as plain `#B54231` text at rest and reveal the `#FBECE9` wash only on hover—never put loud red boxes on calm list rows.

## Typography
**Display / Body / Mono Fonts:** `Source Serif 4` (bundled Regular 400, SemiBold 600), `Manrope` (bundled Regular 400, Medium 500, SemiBold 600), and `JetBrains Mono` (bundled Regular 400, Medium 500), embedded directly from `crates/agam-ui/ui/fonts/` under SIL OFL-1.1.

### Hierarchy
- **Display** (`Source Serif 4`, SemiBold 600, `26px`, tight `-0.3px` tracking): Greeting masthead and top-level section headers (`Good morning`, `Good afternoon`, `Good evening`, `Meetings`).
- **Headline** (`Source Serif 4`, SemiBold 600, `18px`, `-0.2px` tracking): Compact wordmark (`Agam`) and sub-section headings.
- **Body Emphasis** (`Manrope`, Medium 500, `13.5px`): Transcript excerpts and active list titles.
- **Body** (`Manrope`, Regular 400, `13px`): General UI copy, notes body, and empty-state guidance.
- **Label** (`Manrope`, Medium 500, `12px`): Navigation items, buttons, toggle labels, and compact controls.
- **Mono** (`JetBrains Mono`, Regular 400 / Medium 500, `11px`): Tabular `HH:MM` timestamps, inline stats (`0 words today · 0 avg WPM · 0s saved`), sculpted keycaps (`Ctrl`, `Win`), engine tags (`parakeet · 410ms`), and overlay status labels.

## Layout
- **Hub Shell (`960×640` default, `820×560` minimum):** Two-column horizontal split with a fixed `196px` butter-ivory left rail (`#F2EEE5`) separated by a `1px` `#E3DDD1` vertical seam.
- **Navigation Rail:** Top `AcousticMark` + `Agam` wordmark; 5 primary views (`Home`, `Dictionary`, `Snippets`, `Notes`, `Meetings`); bottom-anchored `Settings` and `Get Started` (`Onboarding`).
- **Merged Home + History Feed:** Single scrollable sheet containing the greeting masthead + engine chip, a single-line inline stats strip, the tactile shortcut bar (`Ctrl` + `Win` + primary `Dictate` CTA), FTS5 search + `Archived` toggle, and hairline-divided transcript rows (`time | transcript + app | engine/latency + Copy/Play ... Delete`). There is no separate History tab (`history.slint` was retired into `home.slint`).
- **Split-Pane Views:** `Notes` and `Meetings` use a clean `224px` left index separated by a `1px` hairline rule beside the focused editor/transcript detail pane.
- **4-Tab Settings:** Organized via `SegmentedTabs` into `General`, `Engines & Models`, `Audio & Hotkeys`, and `Privacy & Keys`.
- **Spacing Rhythm:** Strictly anchored to a `4px` scale (`4px`, `8px`, `12px`, `16px`, `24px`, `32px`).

## Elevation & Depth
The Hub workspace is intentionally **flat with tonal layering**—no drop shadows appear on panels, rows, or buttons inside `HubWindow`. Separation relies on warm-surface steps (`#F2EEE5` sidebar, `#FAF8F3` canvas, `#FFFFFF` inputs) and `1px` hairline borders (`#E3DDD1`, `#EDE8DE`).

Depth is reserved exclusively for the floating `OverlayWindow` pill so it lifts cleanly above arbitrary third-party windows:
- **Overlay Idle Whisper Shadow:** `blur: 6px`, `offset-y: 2px`, `color: #16161420`.
- **Overlay Active Pill Shadow:** `blur: 16px`, `offset-y: 4px`, `color: #16161433`.

**The Paper-Flat Hub Rule.** Never add drop shadows to Hub cards, rows, or toolbars; keep elevation strictly for the floating bottom-center overlay pill and the `2px` bottom keycap rim.

## Shapes
- **Keycaps (`5px` radius):** Tactile miniature keys with `1px` `#D5CEBF` border and `2px` bottom rim (`keycap-rim`).
- **Controls & Inputs (`7px` radius):** Buttons, nav-rail active highlights, inputs, dropdown triggers, and segmented tab tracks.
- **Panels & Marks (`10px` radius; `6px` on the `24×24` `AcousticMark`):** Subtle editorial rounding without inflated pill-box containers.
- **Pills (`999px` radius):** Engine status chip, compact state tags, toggle switches, and the morphing floating overlay pill.

## Components
15 custom Slint primitives live in `crates/agam-ui/ui/components.slint`, paired with 12 clean-room monochrome SVG icons in `crates/agam-ui/ui/icons/` (`home`, `book`, `code`, `note`, `clock`, `settings`, `check-circle`, `mic`, `search`, `copy`, `play`, `trash` — `16×16`, `viewBox="0 0 24 24"`, `stroke="#161614"`, `stroke-width="1.75"`, rendered with Slint `colorize`):

- **`AcousticMark`:** `24×24` `#161614` rounded square (`6px`) holding 4 vertical bars (`#FAF8F3`, tallest bar `#C9422C`).
- **`NavRailItem`:** `32px` row with `15×15` colorized icon, `7px` radius, `#F3EFE6` hover, `#E7E1D4` active fill.
- **`Keycap`:** Sculpted `22px`-tall `#FAF8F3` key with `1px` `#D5CEBF` border and `2px` bottom rim, `JetBrains Mono 11px`.
- **`EngineChip`:** `#FFFFFF` pill (`26px` height, `1px` `#DDD6C8` hairline) with a `6px` Prussian-blue status dot and compact mono engine label.
- **`TagChip`:** Compact mono tag (`20px` height) parameterized by `fg`/`bg` ink-on-vellum pairs.
- **`VellumInput` & `VellumSearch`:** `32px`-tall `#FFFFFF` `TextInput` container with `7px` radius, `1px` `#E3DDD1` border shifting to `#1C4E80` on focus; `VellumSearch` prefixes `search.svg`.
- **`VellumToggle`:** `34×19` pill switch (`#D5CEBF` off / `#1C4E80` on) with animated white thumb and clickable label.
- **`VellumDropdown`:** Hairline `#FFFFFF` trigger with chevron and Slint `PopupWindow` options menu.
- **`ActionBtn`:** `32px` control supporting `primary` (`#1C4E80`), `live` (`#C9422C`), default hairline (`#FFFFFF`), and `ghost` (borderless hover `#EFEAE0`) variants.
- **`DestructiveBtn`:** Borderless `#B54231` text button revealing `#FBECE9` wash on hover.
- **`SegmentedTabs`:** `#EFEAE0` track (`7px` radius) with `#FFFFFF` active tab pill (used across the 4 Settings sub-tabs).
- **`HairlineDivider`:** Full-width `1px` `#EDE8DE` rule.
- **`SectionHeader` & `EmptyState`:** Serif title with optional subtitle (no eyebrows/kickers) and calm centered empty copy.
- **Meeting Speaker Chips (`SpeakerChipItem`):** Clickable high-contrast speaker chips (`#1C4E80`, `#2C6B4F`, `#8B4C70`, `#B7791F`) that open inline rename controls inside `meetings.slint`.
- **Morphing `OverlayWindow`:** Frameless, transparent, always-on-top `248×48` host surface displaying a `76×14` translucent carbon-ink whisper bar at rest (`124×24` on hover showing `Ctrl + Win`), expanding over `150ms` to `192×34` (or `240×34` with partial captions) with live pulse dot, waveform bars, done checkmark, error badge, and vertically centered cancel button.

## Do's and Don'ts
### Do:
- **Do** keep `HubWindow` strictly light-mode vellum (`#FAF8F3` canvas, `#F2EEE5` sidebar) and call `overlay_pos::style_hub_window("Agam")` so the Windows DWM caption matches `#FAF8F3`.
- **Do** maintain `#666156` (or darker) for muted labels on `#FAF8F3` so `11px–12px` copy meets WCAG AA contrast (~5.7:1).
- **Do** use `JetBrains Mono` for all timestamps, numeric telemetry, keycaps, and compact engine identifiers so columns align cleanly.
- **Do** keep the overlay pill non-activating (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, clearing `WS_EX_APPWINDOW`) and bottom-centered `14px` above the OS work area.
- **Do** pass bare rounded numbers into unit-labeled stat slots (e.g., `0` beside `avg WPM`, never `0 WPM avg WPM`).

### Don't:
- **Don't** introduce dark-navy backgrounds, neon cyan glows, or heavy drop shadows inside `HubWindow`.
- **Don't** wrap every transcript row or setting group in nested bordered cards; use `1px` `#EDE8DE` hairlines instead.
- **Don't** add eyebrow/kicker labels above `SectionHeader` titles or duplicate engine status chips outside the masthead.
- **Don't** replace bundled `.ttf` fonts or clean-room SVGs with unbundled system/icon-font glyphs that could render as missing tofu boxes.
