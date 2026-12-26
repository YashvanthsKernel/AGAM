# Agam Assets

All icons, UI glyphs, and sound cues in this repository are **original, clean-room assets**, paired with open-source **SIL Open Font License 1.1 (OFL-1.1)** typography bundled for consistent cross-platform desktop rendering. No proprietary icons, fonts, audio, or images are used.

## Tray & App Icons (`assets/icons/`)
Generated procedurally by `assets/generate_assets.py` using only the Python standard library:
- `agam.svg` — Vector acoustic-wave emblem.
- `agam-tray-idle.png` — 32×32 RGBA tray icon (idle state).
- `agam-tray-listening.png` — 32×32 RGBA tray icon (active listening state).
- `agam-tray-processing.png` — 32×32 RGBA tray icon (processing/refining state).

PNG icons use standard RGBA encoding with filter type `0` (None) and zlib level `0` (stored DEFLATE), so they open in any image viewer while remaining decodable by Agam's zero-dependency loader (`crates/agam-ui/src/icons.rs`).

## Sound Cues (`assets/sounds/`)
Short 16-bit mono 44.1 kHz PCM chimes with smooth sinusoidal envelopes:
- `start.wav` — soft rising chime (~115 ms)
- `stop.wav` — soft falling chime (~115 ms)
- `paste.wav` — subtle crisp confirmation tick (~85 ms)
- `error.wav` — gentle low muted double pulse (~170 ms)

## Bundled UI Fonts (`crates/agam-ui/ui/fonts/`) — SIL OFL-1.1
Static TrueType (`.ttf`) faces fetched from official Google Fonts releases and embedded directly into the Slint UI (`crates/agam-ui/ui/theme.slint`):
- **Source Serif 4** (OFL-1.1, Adobe) — Display titles and wordmark:
  - `SourceSerif4-Regular.ttf` (weight 400)
  - `SourceSerif4-SemiBold.ttf` (weight 600)
- **Manrope** (OFL-1.1, Mikhail Sharanda) — UI copy, navigation, and transcripts:
  - `Manrope-Regular.ttf` (weight 400)
  - `Manrope-Medium.ttf` (weight 500)
  - `Manrope-SemiBold.ttf` (weight 600)
- **JetBrains Mono** (OFL-1.1, JetBrains) — Tabular timestamps, metrics, engine tags, and keycaps:
  - `JetBrainsMono-Regular.ttf` (weight 400)
  - `JetBrainsMono-Medium.ttf` (weight 500)

## Clean-Room Monochrome UI Icons (`crates/agam-ui/ui/icons/`)
12 minimal monochrome 16×16 (`viewBox="0 0 24 24"`, `stroke="#161614"`, `stroke-width="1.75"`, round caps/joins) SVG icons rendered natively by Slint with `colorize`:
- Navigation: `home.svg`, `book.svg`, `code.svg`, `note.svg`, `clock.svg`, `settings.svg`, `check-circle.svg`
- Actions & controls: `mic.svg`, `search.svg`, `copy.svg`, `play.svg`, `trash.svg`

## Regenerate Procedural Tray Icons & Sounds
```powershell
python assets/generate_assets.py
```
