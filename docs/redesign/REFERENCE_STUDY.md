# Agam v1.4 — Reference Study

Study of four desktop utility benchmarks conducted via public product documentation, official changelogs, CSS design tokens, and published UX teardowns. **Study only** — no assets, code, or copy text were copied.

---

## 1. Vowen (`vowen.ai` + `docs.vowen.ai`, v0.6.1–0.6.5)

**Primary sources studied:** `docs.vowen.ai/get-started/onboarding.md`, `interface-tour.md`, `settings.md`, `features/recording-indicator.md`, `features/home.md`, `features/command-palette.md`, `features/recording-behavior.md`, `features/app-shortcuts.md`, `transcription/models.md`, `transcription/model-download.md`, `transcription/voice-log.md`, `platforms/windows.md`, `reference/shortcuts.md`, `reference/settings.md`, `changelog.md`, and `vowen.ai` public CSS tokens.

### Measured / Documented Observations

| Dimension | Vowen observation | Mapped Agam decision |
|---|---|---|
| **Typography stack** | Marketing/app CSS uses `Inter` (sans), `Onest` (wordmark), `Geist Mono` (mono); Windows native fallback `Segoe UI Variable Text, Segoe UI, Inter` | Agam keeps `Inter` (body/meta), `Manrope` (titles/display), `JetBrains Mono` (captions/mono), plus `Noto Sans Tamil` at 14 px for Tamil |
| **Radii tokens** | `--radius-chip: 6px`, `--radius-window: 12px`, `--radius-card: 20px`, `--radius-panel: 20px`, `--radius-md: 6px`, `--radius-lg: 8px`, `--radius-xl: 12px`, `--radius-2xl: 16px` | Agam tightens to a quieter, Linear-dense radius scale: **5 / 7 / 10 / 14** (14 reserved for onboarding and overlay only) |
| **Motion / easing tokens** | `--ease-out: cubic-bezier(0,0,.2,1)`, `--ease-expo: cubic-bezier(.16,1,.3,1)`, `--ease-soft: cubic-bezier(.22,1,.36,1)`, `--ease-glide: cubic-bezier(.21,.06,.18,1)`; base transition `150ms`, opacity fades `180ms`, glide/panel `250ms`–`300ms` | Agam uses **120 ms ease-out** for hover/press and **180–240 ms fade + 8 px slide** for page/step transitions; **zero idle animation**; honour `SPI_GETCLIENTAREAANIMATION` |
| **Onboarding step count** | **11 steps** in a centered floating card (`Welcome`, `Personalize`, `Private by design`, `Grant permissions`, `Your local AI`, `Try your voice`, `Try a voice shortcut`, `Try an expansion`, `Try threads`, `Try a command` [demo], `Capture notes`). **3 mandatory gates** (name ≥2 chars, OS permissions, model ready); remaining steps are demos. Reopens on the last step if quit mid-flow. | Agam condenses to **7 honest steps** with zero fake demos: every gate checks real state (download started → SHA verified/ready, mic RMS ≥300 ms, real hotkey press, real transcription ≥1 word, real injection to process ≠ `agam.exe`). Full-window takeover (no modal card), persisting `onboarding_step` + per-step status (`pending`/`done`/`skipped`). |
| **Onboarding post-setup checklist** | Floating bottom-right `Get started` pill opening a 6-step checklist that auto-ticks from real events; dismissible with 8 s Undo bar | Agam skips a floating corner pill (less clutter) and uses a single inline **unfinished-setup banner** on Home (`"Finish setup · 4 of 7"`) only when onboarding was skipped. |
| **Onboarding shortcut hint** | Step 6 says *"If the keys on screen don't light up when you press them, click Restart app"* — proving real per-key visual feedback is essential for user confidence | Agam Step 4 lights up keycaps **per physical key** from real key-down events in the global hook, plus preset switching (`Ctrl + Win`, `Caps Lock`, `Alt`, `Custom`). |
| **Model download UX** | Local models grouped under **English Only** and **Multilingual**. Clicking an uninstalled card starts download immediately (no confirmation — warns that Whisper Large v3 is 2.9 GB!). Shows **Active** tag, progress bar + %, stop button, **Incomplete download** warning state. Note: macOS hides a separate 198 MB `parakeet-eou-streaming` download. | Agam never hides background downloads and uses explicit Download buttons + size + speed/accuracy + engine badge (`Whisper` / `TinyASR` / `Cloud`) + `Streaming` badge + state (`available` / `downloading x%` / `verifying` / `installed` / `active` / `failed with retry`) + delete. For TinyASR, `requires = ["silero-vad-v5"]` is resolved transparently. |
| **Recording pill / indicator** | States: `Starting` (3 dots), `Recording` (live waveform), `Paused` (frozen wave), `Processing` (brand mark), `Resuming`. Optional **real-time transcription preview** appears only when active model supports streaming (on Windows, Vowen's local models *cannot* stream!). Optional idle pill (off by default). Hold stop 500 ms to cancel; Esc cancels with Undo notice. | Agam's pill is **200×40, radius 14**, bottom-centre above taskbar, hidden when idle (no idle pill clutter): `Listening` = 7 yellow bars driven by real RMS; `Processing` = pulsing lavender `#B9A7FF` dot trio; `Done` = green check 600 ms then fade; `Error` = red icon + ≤40-char message (click opens Hub); **Streaming partial** widens to `≤520 px` with single-line tail — and Agam's **TinyASR** brings real local streaming to Windows! |
| **Main window shell** | Collapsible left sidebar (`width: 236px` noted in CSS), top toolbar with page tabs/actions + active Speech/AI model chips + theme toggle + account menu | Agam uses a slightly tighter **216 px** sidebar collapsing to a **64 px** icon rail below `900 px` width, centered `max 880 px` content column, `64 px` page header, lemon active nav + 2 px ink bar (yellow in dark mode). |
| **Settings structure** | Modal overlay with 10 sections (`Account`, `General`, `Audio`, `Language`, `Recording`, `Shortcuts`, `Sync`, `Developer`, `Experimental`, `Permissions`) and `Ctrl+F` search | Agam uses a dedicated Settings page with **7 left sub-nav sections** (`General`, `Dictation & Shortcut`, `Microphone`, `Models`, `Appearance`, `Privacy`, `About`), 48 px min-height hairline rows, immediate save + subtle `"Saved"` feedback. |
| **Home screen** | Greeting by name, 4 stat cards with 9-week bars, 1-year heatmap, shortcut card with live mic icon, `Overview` / `History` tabs. History keeps last 100 entries with search (`Ctrl+F` or `/`), hover copy, replay, retry, delete. | Agam removes card grids: greeting + real shortcut hint, **one inline stats strip** with hairline dividers (`words today · avg WPM · streak · time saved`), dense **Recent** list with hover actions (`copy` / `replay` / `delete`). |
| **Windows tray** | Left-click opens main window. Right-click has meeting controls, General Settings, Speech Models / Language / Microphone submenus, feature links, Copy Last Transcription, Quit. | Agam keeps a focused tray: `Open Agam · Start dictation (Ctrl+Win) · Model: <name> ▸ · Pause/Resume Agam · Microphone ▸ · Settings · Quit` with spiral + paused variant icon. |
| **In-app keyboard shortcuts** | `Ctrl+K` command palette, `Ctrl+F` / `/` list search, `Alt+←/→` back/forward, `Esc` close dialog/clear, `Ctrl+1/2/3` note tabs | Agam adopts `Enter` = Continue, `Alt+Left` = Back in onboarding, and reserves `Ctrl+K` command palette as a later feature (not the shell). |
| **Honest Windows notes** | On Windows, no OS permission prompts are needed; Vowen warns users that silent recordings usually mean the Windows Privacy → Microphone switch is off. Direct insertion is labeled Beta for non-standard layouts. | Agam avoids fake Windows permission gates and validates the mic with **real RMS ≥300 ms** in Step 3. |

---

## 2. Wispr Flow (`wisprflow.ai` + Built for Mars & GrowthDives teardowns)

### Measured / Documented Observations

| Dimension | Wispr Flow observation | Mapped Agam decision |
|---|---|---|
| **Onboarding length & intent** | **16–21 micro-steps** across recent versions (deliberate "friction-by-design" rather than skippable slides). Uses early problem selection to tailor demos and sets a **500 spoken words** milestone ("super stats"). | Agam rejects 16–21-step bloat and marketing personalization quizzes. Keeps **7 functional steps** where every step proves hardware/software readiness. |
| **Just-in-time permissions & demos** | Requests permissions right before the first live dictation instead of upfront in a dump; teaches the core mental model inside a sandbox box before asking users to switch apps. | Agam orders steps causally: `Welcome` → `Language + Model` → `Mic RMS` → `Shortcut keycaps` → `Practice (in-app)` → `Another app (Notepad)` → `Done`. |
| **In-flow guidance** | Uses persistent floating guidance/PiP cues when the user must visit another app or OS window so instructions remain visible. | Step 6 provides an `"Open Notepad"` button + concise instructions while the app stays listening for a real injection-success event whose target process ≠ `agam.exe`. |
| **Floating pill / bubble** | Minimal floating pill/bubble near the keyboard or bottom edge with live listening state animation; stays unobtrusive over any app. | Agam places its `200×40` pill bottom-centre above the taskbar, DPI-aware, never steals focus, hidden when idle. |
| **Spacing & typography** | Editorial sans-serif with tight heading tracking (`tracking-tight`), generous line height on body copy, 8 pt grid (`24–32 px` card padding), narrow 45–60 char prose columns. | Agam adopts `520 px` centered onboarding column (ideal ~60 ch line width), `Manrope Bold 32 / −0.8` onboarding display, `Inter 13 / 1.45` body, strict `4 px` base spacing (`4/8/12/16/20/24/32/48`). |

---

## 3. Raycast (`raycast.com` + public design system analyses)

### Measured / Documented Observations

| Dimension | Raycast observation | Mapped Agam decision |
|---|---|---|
| **Layout density & grid** | Strict **4 px / 8 px** scale (`4 / 8 / 10 / 12 / 16 / 24`), tight `8–12 px` list row rhythm designed to scan dozens of rows without scrolling. | Agam uses strict `4 px` steps (`4/8/12/16/20/24/32/48` — no `10 px` odd step), dense list rows for History/Dictionary/Snippets/Notes/Meetings. |
| **Surface ladder & borders** | Layered monochrome surfaces separated by **1 px hairline borders** (`6–10%` opacity) instead of drop shadows; shadow reserved for floating window. | Agam uses hairline borders everywhere and reserves a single soft shadow strictly for overlay, popovers, and menus. |
| **Typography & weight ceiling** | `Inter` + `Geist Mono`/`JetBrains Mono`; restrained weight ceiling (mostly ≤600), hierarchy via size and contrast rather than heavy bold everywhere. | Agam pairs `Inter` (12/13/14) + `Manrope` (16/22/32) + `JetBrains Mono` (11), reserving Bold strictly for page/display titles. |
| **Accent discipline** | Single high-signal accent ("Raycast Red") reserved for key moments, badges, and active highlights — never painted across every card. | Agam enforces strict yellow discipline: yellow is **only** for primary CTA fill (ink text), listening state, dark-mode active nav bar, and dark-mode focus ring. |
| **Command-first shell & keycaps** | Fixed ~`750×475` floating palette (`18 px` radius); realistic physical keycap badges; inline bottom-left toast feedback instead of intrusive banners. | Agam defers the `Ctrl+K` palette to a later feature, adopts **live physical keycap badges** in onboarding Step 4 & Home shortcut hint, and uses inline `"Saved"` feedback in Settings. |

---

## 4. Linear (`linear.app` + UI refresh notes)

### Measured / Documented Observations

| Dimension | Linear observation | Mapped Agam decision |
|---|---|---|
| **Sidebar width & recession** | Typical app shell sidebar `220–240 px` (`240 px` common token), slightly dimmer surface than the main canvas so primary content commands focus; `~200 ms ease` collapse transition. | Agam uses **216 px** sidebar collapsing to **64 px** rail below `900 px` width, dimmer rail surface separated by a hairline border, `180–240 ms` transition. |
| **Hairline calmness** | Ultra-thin hairline dividers and reduced padding across headers, view controls, and rows create *higher density with greater calm*. | Agam eliminates card grids across Home and list pages; sections use `24–32 px` vertical rhythm + hairline rules. |
| **Typography precision** | `Inter` variable with tight negative tracking on large display headings and refined medium weights (`510`) for crisp UI labels; `12 px` metadata tags. | Agam mirrors the restrained hierarchy: `Manrope Bold 22 / −0.4` page titles, `Manrope SemiBold 16` section titles, `Inter SemiBold 14` list titles, `Inter 13` body, `Inter 12` meta, `JetBrains Mono 11` captions. |
| **Cross-view header unity** | Identical header height, tab placement, and action slot across every list/detail view so switching pages never jolts the eye. | Agam standardizes a **64 px page header** (22 px title + 13 px secondary subtitle, primary action top-right) and shared list-page pattern across Dictionary, Snippets, Notes, and Meetings. |
| **Icon consistency** | Systematically redrawn icons sized proportionally to tight text density. | Single consistent `1.5 px`-stroke icon family in `icons.rs`: `16 px` in nav, `14 px` inline. |

---

## Synthesis: Why "Warm Quiet Studio" Wins

- **Structure from Linear + Raycast:** 4 px grid, 216 px collapsible sidebar, 64 px unified headers, hairline elevation, no card grids, disciplined yellow accent, crisp Inter + JetBrains Mono density.
- **Voice-utility patterns from Vowen + Wispr Flow:** Causal hardware-verified onboarding (real mic RMS, real hotkey keycaps, real transcription, real external-app injection), grouped local/cloud models with transparent size/streaming badges, and a non-focus-stealing bottom-centre overlay pill that widens to `≤520 px` for live streaming partials.
- **Agam differentiators over all four:** Warm ivory canvas (`B`'s warmth), **7 honest steps** (no Vowen demo padding, no Wispr 16–21-step quiz), **local streaming on Windows via TinyASR**, explicit **Tamil** typographic support (`Noto Sans Tamil` at 14 px), and **zero idle animation** respecting Windows `SPI_GETCLIENTAREAANIMATION`.
