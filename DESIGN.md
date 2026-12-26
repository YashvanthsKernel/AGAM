---
name: Agam — Spiral Brand System
description: Calm, crisp, on-device Windows dictation studio anchored by Agam Yellow (#FFEA58), Ink Black (#101010), Warm Ivory (#FAF9F5), and full light/dark polarity.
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
  dark-bg-canvas: "#101010"
  dark-bg-surface: "#1A1A1A"
  dark-bg-sidebar: "#151515"
  dark-bg-nav-active: "#2B2814"
  dark-bg-hover: "#242424"
  dark-ink-primary: "#F7F6F2"
  dark-ink-secondary: "#B5B5AD"
  dark-border: "#2C2C2C"
  dark-border-strong: "#3E3E3A"
  state-listening: "#FFEA58"
  state-processing: "#B9A7FF"
  state-success: "#49C98B"
  state-error: "#F46B65"
typography:
  heading:
    fontFamily: "Manrope, system-ui, sans-serif"
    fontSize: "26px"
    fontWeight: 700
    lineHeight: 1.2
    letterSpacing: "-0.6px"
  body:
    fontFamily: "Inter, system-ui, sans-serif"
    fontSize: "13px"
    fontWeight: 400
    lineHeight: 1.45
  tamil:
    fontFamily: "Noto Sans Tamil, sans-serif"
    fontSize: "14px"
    fontWeight: 400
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
---

# Design System: Agam — Spiral Brand System

Agam (அகம், *"From within"*) is an on-device Windows dictation and meeting assistant built in pure Rust and Slint 1.19. Its visual identity centers on the approved inward spiral mark representing a thought taking shape.

## 1. Identity & Usage Rules
- **Spiral tile (`icons/agam.svg`, `assets/icons/agam.ico`):** Equal-dimension `#FFEA58` Agam Yellow tile with the `#101010` inward spiral path. Embedded as the PE icon of `agam.exe` (`apps/agam/build.rs`, 9 DPI sizes: `16..256`).
- **Wordmark (`wordmark-ink.svg` / `wordmark-ivory.svg`):** Always lowercase `agam` in lockups; use capitalized `Agam` in prose.
- **Clear space:** Leave space around the lockup equal to at least **¼** of the tile width.
- **Contrast rule:** Always pair `#FFEA58` yellow fills with `#101010` ink text. Never use yellow alone for small text on ivory. `#888882` Stone is decorative only.
- **Motion discipline:** Reserve the spiral for identity and the animated `#FFEA58` waveform bars strictly for active listening (zero idle animation/polling).

## 2. Polarity & Tokens (`crates/agam-ui/ui/theme.slint`)
Default polarity is **Light** (`#FAF9F5` Warm Ivory), with a live **Dark Mode** toggle in `Settings → General` (`Theme.dark-mode`) that also updates the Windows DWM title bar via `overlay_pos::style_hub_window_themed`.

| Role | Light | Dark |
|---|---|---|
| Canvas | `#FAF9F5` | `#101010` |
| Surface | `#FFFFFF` | `#1A1A1A` |
| Sidebar rail | `#F3F2ED` | `#151515` |
| Active nav / Selection | `#FFF8CE` | `#2B2814` |
| Primary ink | `#101010` | `#F7F6F2` |
| Secondary / Muted ink | `#62625C` | `#B5B5AD` |
| Border / Divider | `#E5E4DE` | `#2C2C2C` |

## 3. State Colors (always paired with text or symbol)
- **Listening:** `#FFEA58` waveform bars + `"Listening"` + stop square
- **Processing:** `#B9A7FF` indicator + `"Transcribing…"`
- **Success:** `#49C98B` check + `"Inserted"`
- **Error:** `#F46B65` `!` badge + concise error message

## 4. Bundled Typography (`crates/agam-ui/ui/fonts/`, OFL-1.1 static TTFs)
- **Manrope** (`400`, `500`, `600`, `700`) — display headings, greetings, section titles
- **Inter** (`400`, `500`, `600`) — UI prose, controls, lists
- **Noto Sans Tamil** (`400`, `500`) — Tamil script (`அகம்`)
- **JetBrains Mono** (`400`, `500`) — keycaps, timestamps, WPM, engine & latency tags

## 5. Desktop Shell (`960×640`, min `820×560`)
- `196px` rail with `BrandLockup`, 5 primary SVG views (`Home`, `Dictionary`, `Snippets`, `Notes`, `Meetings`), and 2 bottom-anchored items (`Settings`, `Get Started`).
- **Home** merges stats strip + dynamic hotkey bar (parsed from `config.hotkeys.push_to_talk` into `Keycap` chips) + FTS5 transcript feed with `Archived` toggle and isolated `Delete`.
- **Settings** uses 4 `SegmentedTabs` (`General` incl. `Dark mode`, `Engines & Models`, `Audio & Hotkeys`, `Privacy & Keys`).
- **Overlay Pill** (`248×48` transparent non-activating `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` bottom-center): quiet `#101010` whisper capsule at rest (`72×12`), morphs only when active (`196×36` / `240×36`).

## 6. Performance Architecture (`agam-ui`)
- **Event-driven tray:** `MenuEvent::set_event_handler` + dirty-checked `TrayDirtyState` setters — zero 50 ms idle polling.
- **Recording-only animation:** `wave_timer` runs only while `DictationState::Recording` and stops immediately otherwise.
- **Lazy tab hydration:** Only Home hydrates on startup; secondary tabs hydrate on first open.
- **Tray-only launch:** `agam.exe --tray-only` starts without opening the Hub window.
