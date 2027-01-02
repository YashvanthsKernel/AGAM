---
name: Agam v1.4 — Warm Quiet Studio
description: Quiet, warm, hairline-separated on-device Windows dictation studio anchored by Warm Ivory (#FAF9F5), Ink Black (#101010), and restrained Agam Yellow (#FFEA58), with full light/dark polarity.
colors:
  brand-yellow: "#FFEA58"
  brand-yellow-hover: "#F5DE3E"
  brand-ink: "#101010"
  brand-ivory: "#FAF9F5"
  brand-lemon: "#FFF8CE"
  brand-stone-decorative: "#888882"
  light-bg-canvas: "#FAF9F5"
  light-bg-surface: "#FFFFFF"
  light-bg-sidebar: "#F3F2ED"
  light-bg-nav-active: "#FFF8CE"
  light-bg-hover: "#ECEBE5"
  light-ink-primary: "#101010"
  light-ink-secondary: "#62625C"
  light-border: "#E5E4DE"
  light-border-strong: "#D0CFC8"
  light-focus-ring: "#101010"
  dark-bg-canvas: "#101010"
  dark-bg-surface: "#1A1A1A"
  dark-bg-sidebar: "#151515"
  dark-bg-nav-active: "#2B2814"
  dark-bg-hover: "#242424"
  dark-ink-primary: "#F7F6F2"
  dark-ink-secondary: "#B5B5AD"
  dark-border: "#2C2C2C"
  dark-border-strong: "#3E3E3A"
  dark-focus-ring: "#FFEA58"
  state-listening: "#FFEA58"
  state-processing: "#B9A7FF"
  state-success: "#49C98B"
  state-error: "#F46B65"
typography:
  mono: "JetBrains Mono 11px"
  meta: "Inter 12px"
  body: "Inter 13px / 1.45"
  strong: "Inter SemiBold 14px"
  section: "Manrope SemiBold 16px"
  title: "Manrope Bold 22px / -0.4px"
  display: "Manrope Bold 32px / -0.8px"
  tamil: "Noto Sans Tamil 14px"
radii:
  xs: "5px"
  sm: "7px"
  md: "10px"
  lg: "14px (onboarding & overlay only)"
spacing: "4 / 8 / 12 / 16 / 20 / 24 / 32 / 48 px"
controls:
  button-sm: "28px"
  button-md: "32px (default)"
  button-lg: "40px (onboarding primary only)"
  input: "32px"
  nav-item: "32px"
  page-header: "64px"
  icon-nav: "16px (1.5px stroke)"
  icon-inline: "14px (1.5px stroke)"
  focus-ring: "2px"
---

# Agam v1.4 Design System — "Warm Quiet Studio"

Agam (அகம், *"From within"*) is an on-device Windows dictation and meeting assistant built in Rust + Slint 1.19. **Warm Quiet Studio** blends Linear-dense hairline structure with warm ivory editorial calm. Source of truth: [DESIGN_DIRECTION.md](docs/redesign/DESIGN_DIRECTION.md).

## 1. Strict Yellow & Elevation Rules

**Yellow (`#FFEA58`) is allowed ONLY for:**
1. Primary CTA button fill (always paired with `#101010` ink text).
2. Active **listening** state (overlay waveform bars, live indicator).
3. Active sidebar nav bar in **dark mode**.
4. **Focus rings** in **dark mode** (2 px `#FFEA58`).

**Focus rings:** 2 px (`#101010` in light mode, `#FFEA58` in dark mode) on every focusable control.

**Elevation:** Hairline borders (`1px`) everywhere. A single soft shadow (`Theme.shadow-soft`) is reserved strictly for floating popovers, menus, toasts, and the overlay pill. **No card grids.** Sections are separated by 24–32 px spacing and hairlines; cards are only for actionable objects (model cards, current-model panel, onboarding panels).

## 2. Spacing, Radii & Type Scale (`crates/agam-ui/ui/theme.slint`)

- **Spacing (4 px base):** Only `4 / 8 / 12 / 16 / 20 / 24 / 32 / 48 px` (`Theme.space-4` … `Theme.space-48`).
- **Radii:** `5` (`radius-xs`), `7` (`radius-sm`), `10` (`radius-md`), `14` (`radius-lg` — onboarding & overlay only).
- **Fonts (bundled OFL-1.1 static TTFs in `crates/agam-ui/ui/fonts/`):**

| Role | Token | Font | Size / Weight | Extra |
|---|---|---|---|---|
| Caption / Mono | `text-mono` | JetBrains Mono | 11 px | timestamps, keycaps, badges |
| Meta | `text-meta` | Inter | 12 px | labels, hints |
| Body | `text-body` | Inter | 13 px | line height 1.45 |
| List title / strong | `text-strong` | Inter SemiBold | 14 px | row titles, stats values |
| Section title | `text-section` | Manrope SemiBold | 16 px | section headers |
| Page title | `text-title` | Manrope Bold | 22 px | letter-spacing −0.4 px |
| Onboarding display | `text-display` | Manrope Bold | 32 px | letter-spacing −0.8 px |
| Tamil | `text-tamil` | Noto Sans Tamil | 14 px | always used for Tamil text |

- **Icons (`crates/agam-ui/ui/icons/`, `crates/agam-ui/src/icons.rs`):** One consistent `1.5 px` stroke family (`24×24` viewBox, round caps/joins). `16 px` in navigation rail, `14 px` inline.

## 3. Component Library (`crates/agam-ui/ui/components.slint`)

- `Button`: `size` `"sm" | "md" | "lg"`, `variant` `"primary" | "secondary" | "ghost" | "danger"`, optional icon, 2 px focus ring.
- `TextField` / `SearchField`: `32 px` tall, inline clear button on search, `mono`/`tamil`/`error` modes, 2 px focus ring.
- `Toggle`: monochrome accent track (`#101010` light / `#FFEA58` dark), keyboard Space/Enter + 2 px focus ring.
- `Select`: `32 px` dropdown trigger, soft-shadow popover menu, keyboard arrow/Enter support.
- `SegmentedControl`: `32 px` track with arrow-key switching and 2 px focus ring.
- `ListRow`: hairline-separated dense row container supporting click, selection, and keyboard activation.
- `PageHeader`: unified `64 px` tall header (22 px Manrope Bold title, 13 px subtitle, right-aligned `@children` action slot).
- `SectionHeader`: Manrope SemiBold 16 px heading + optional subtitle and trailing action slot.
- `EmptyState`: calm 1-line explanation + optional single action button.
- `Banner`: inline status strip (`neutral | info | warning | error | success`) with optional animated `ProgressBar` and actions.
- `ProgressBar`: animated progress bar (`Theme.motion-progress`, 0 ms with `reduce-motion`).
- `Keycap`: JetBrains Mono 11 px physical keycap badge with `lit: bool` state for real key-down verification.
- `Badge`: compact status/engine/streaming pill (`neutral | accent | success | processing | danger | outline`).
- `Toast`: floating transient feedback bar with single soft shadow and optional action button.
- `FocusRing`: reusable 2 px focus indicator (`Theme.focus-ring`).
- `NavRailItem`: `32 px` tall sidebar item with lemon active bg + 2 px active bar and `collapsed` icon-rail mode.

## 4. Shell, Home, Overlay & Tray

- **Shell (`hub.slint`):** `216 px` sidebar collapsing to `64 px` icon rail below `900 px` width; hidden during Onboarding full-window takeover. Active nav item uses lemon bg + 2 px bar (ink light / yellow dark). Content column max `880 px` centered with `32 px` gutters (`20 px` < `900 px`).
- **Home (`home.slint`):** Greeting + real shortcut keycaps in a 64 px header, unfinished-setup `Banner` (`"Finish setup · X of 7"`) when onboarding was skipped, ONE inline stats strip with hairline dividers (`words today · avg WPM · streak · time saved`), dense Recent dictations list (app name · relative time, 2-line preview, hover/focus actions copy/replay/archive/delete), 1-line empty state + single action.
- **Overlay (`overlay.slint`, `overlay_pos.rs`):** Bottom-centre above taskbar using real monitor DPI (`GetDpiForWindow` + `MonitorFromWindow`/`GetMonitorInfoW`), non-activating (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`), `200×40`, radius `14`. **Hidden when idle.**
  - Listening: 7 yellow bars driven by real mic RMS level.
  - Processing: pulsing lavender `#B9A7FF` dot trio (timer runs strictly while processing).
  - Done: green check held 600 ms, then hidden.
  - Error: red icon + ≤40-char message; click opens Hub.
  - Streaming partial text (when `streaming-enabled`): widens smoothly to ≤520 px showing single-line tail.
- **Tray (`tray.rs`, `icons.rs`):** `Open Agam · Start dictation (<shortcut>) · Model: <name> ▸ · Pause/Resume Agam · Microphone ▸ · Settings · Quit`. Spiral icon with paused variant (`agam-tray-paused.png`). Event-driven menu dispatch + dirty-checked setters. OS notifications are reserved **only** for model download complete/failed and blocking errors.

## 5. Motion Discipline

| Use | Token | Duration |
|---|---|---|
| Hover / press | `Theme.motion-fast` | `120 ms` ease-out |
| Page / step transitions | `Theme.motion-panel` | `200 ms` fade + `8 px` slide |
| Progress changes | `Theme.motion-progress` | `180 ms` ease-out |
| Overlay Done hold | `Theme.motion-done` | `600 ms` |

- **Zero idle animation:** No timers or animations run while idle or hidden. Overlay window is hidden when idle. Waveform timer runs strictly while recording; processing-dot timer runs strictly while processing.
- **OS accessibility:** `Theme.reduce-motion` is initialized from Windows `SPI_GETCLIENTAREAANIMATION` (`overlay_pos::system_animations_enabled()`). When animations are off, all durations collapse to `0 ms`.

## 6. Do / Don't

- **Do** use only `4 / 8 / 12 / 16 / 20 / 24 / 32 / 48` px spacing and `5 / 7 / 10 / 14` px radii.
- **Do** keep `14 px` radius strictly for onboarding and overlay surfaces.
- **Do** keep `40 px` `lg` buttons strictly for onboarding primary CTAs.
- **Do** pair yellow fills with `#101010` ink text and provide a 2 px focus ring on every focusable control.
- **Do** use `Noto Sans Tamil` at `14 px` for Tamil script.
- **Don't** build 4-card stat grids or wrap list views in nested elevated cards.
- **Don't** use yellow for text on ivory, decorative fills, or idle animations.
- **Don't** hard-code model IDs, sizes, engine kinds, or `"whisper-base"` in UI code.
- **Don't** mark onboarding steps complete from button clicks or clipboard copies.
