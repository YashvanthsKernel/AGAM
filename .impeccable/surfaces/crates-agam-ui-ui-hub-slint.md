---
version: 1
slug: "crates-agam-ui-ui-hub-slint"
primary_target: "crates/agam-ui/ui/hub.slint"
related_targets: ["crates/agam-ui/ui/overlay.slint","crates/agam-ui/ui/theme.slint","crates/agam-ui/ui/components.slint","crates/agam-ui/ui/home.slint","crates/agam-ui/ui/dictionary.slint","crates/agam-ui/ui/notes.slint","crates/agam-ui/ui/meetings.slint","crates/agam-ui/ui/settings.slint","crates/agam-ui/ui/onboarding.slint"]
---

# Surface Brief — Agam Desktop Shell (Hub & Overlay)

- **Scope:** `crates/agam-ui/ui/hub.slint`, `crates/agam-ui/ui/overlay.slint`, `crates/agam-ui/ui/theme.slint`, `crates/agam-ui/ui/components.slint`, and all Hub views (`home`, `dictionary`, `notes`, `meetings`, `settings`, `onboarding`).
- **Mode:** `operate`
- **Audience & Job:** Single owner on a Windows laptop in daytime/room light dictating into code editors, email, chat, and docs via `Ctrl+Win`, then glancing at a compact Hub window to scan/copy recent transcripts, teach vocabulary, review meetings, or switch local ASR/LLM engines live.
- **Constraints:** Pure Rust + Slint (`crates/agam-ui`); **light mode only** (bright, calm paper-like workspace); compact desktop footprint (`960x640` default, `820x560` min); clean-room assets/fonts/tokens (no Wispr Flow files copied); chosen sketch at `.impeccable/mocks/decision/assigned.html`.

## Direction contract

- **THESIS:** Agam owns **Vellum Press** — a calm, daylight editorial voice studio built on warm vellum paper, 1px hairline seams, and tabular acoustic precision — refusing both the generic dark-navy neon-cyan AI dashboard and heavy boxed card clutter.
- **OWN-WORLD:** Warm vellum canvas (`#FAF8F3`), butter-ivory slim rail (`#F2EEE5`), carbon ink (`#161614`), Prussian-blue selection/focus (`#1C4E80`), vermilion live recording pulse (`#C9422C`), and isolated crimson destructive actions (`#B54231`); `Source Serif 4` display headings paired with `Manrope` UI copy and `JetBrains Mono` tabular figures and sculpted 3D keycaps; 1px hairline dividers (`#E3DDD1`/`#EDE8DE`) with zero heavy drop shadows except the floating carbon-ink bottom-center pill.
- **STORY:** The owner immediately sees today's word count/WPM/time-saved in one calm line, knows the active local engine from a single top-right pill, triggers dictation with `Ctrl` + `Win` (or the primary Dictate button), and scans, plays, or copies recent transcripts directly on Home without switching tabs or fighting visual noise.
- **FIRST VIEWPORT:** Compact `960x640` window with a 196px butter-ivory left rail (5 primary views: Home, Dictionary, Snippets, Notes, Meetings; bottom-anchored Settings & Get Started), top masthead with `Source Serif 4` greeting + single-source engine chip, 1-line inline stats strip, tactile `Ctrl` + `Win` shortcut bar with primary Prussian-blue Dictate CTA, inline FTS5 search over hairline-divided transcript rows (`time | transcript + app | engine/latency + Copy/Play ... isolated Delete`), and an unobtrusive bottom-center carbon-ink floating overlay pill (`68x12` whisper bar at rest morphing to `184x34` with 2px acoustic bars while listening).
- **FORM:** Vellum Press — candidate 4 of 7 (`seed:67ba7b88b2f67445`), raised by tabular monospace density & 2px acoustic bars (`ikeda-datamatics`), zero wasted card chrome (`pop-culture-shelf-vertical-video-feed-surface`), single-source engine status (`brand-identity-canon-saville-catalog-sleeve`), 1px hairline seams + isolated destructive actions (`digital-design-canon-dark-first-developer-console`), and vivid pill state feedback (`aww2-zoo-gardens-guide-map`).
- **FINISH:** "unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance"
