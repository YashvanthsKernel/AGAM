# Agam v1.4 — Agent Skills Evaluation & Install Log

All skills were evaluated against trustworthiness (GitHub stars, official org reputation, `SKILL.md` and file inspection), non-duplication with already-installed skills, and direct relevance to Agam's **Rust + Slint 1.19 Windows desktop** overhaul.

Installed project-scope location: `D:\AGAM-redesign\.gemini\skills\` (committed on branch `redesign/experience`).

---

## Installed Skills

| Skill | Source | Metrics | Why installed | Files & hygiene |
|---|---|---|---|---|
| **`slint`** | [`slint-ui/ai-plugins`](https://github.com/slint-ui/ai-plugins) (`skills/slint/`) | Official Slint team repo (auto-synced from `slint-ui/slint`); 780 installs on skills.sh | Directly targets **Slint ≥ 1.17** (Agam uses 1.19). Covers layout/fill rules, compile gotchas, events & overlays, icons & theming, Rust interop, visual polish, and `slint-viewer --check / --screenshot` + MCP runtime verification. | 12 pure Markdown files (`SKILL.md` + `guidance/`). No executable scripts. |
| **`design-system-patterns`** | [`wshobson/agents`](https://github.com/wshobson/agents) (`plugins/ui-design/skills/design-system-patterns/`) | 44.3K GitHub stars; 18.3K installs | Guides primitive → semantic → component token hierarchies, light/dark theming infrastructure, and reduced-motion token design — directly maps to `theme.slint`. | 5 pure Markdown files. No scripts. |
| **`interaction-design`** | [`wshobson/agents`](https://github.com/wshobson/agents) (`plugins/ui-design/skills/interaction-design/`) | 44.3K GitHub stars; 19.2K installs | Covers purposeful microinteraction timing (`100–150 ms` hover/press, `200–300 ms` transitions), loading/empty/error states, and feedback patterns. | 4 pure Markdown files. No scripts. |
| **`wcag-audit-patterns`** | [`wshobson/agents`](https://github.com/wshobson/agents) (`plugins/accessibility-compliance/skills/wcag-audit-patterns/`) | 44.3K GitHub stars; 14.2K installs | WCAG 2.2 AA audit checklist covering contrast, keyboard operability, focus indicators, target sizes (24×24 floor), and assistive semantics. | 2 pure Markdown files. No scripts. |
| **`desktop-principles`** | [`AThevon/genjutsu`](https://github.com/athevon/genjutsu) (`skills/_jutsu/desktop-principles/`) | 1,094 GitHub stars; 1K installs | Purpose-built for native desktop UX: mandatory hover states (`120 ms ease-out`), pointer precision / Fitts's Law, canonical Windows shortcuts (`Ctrl+K`, `Ctrl+F`, `Alt+←`), and multi-window lifecycle (directly relevant to Hub + Overlay + Tray). | 3 pure Markdown files (`SKILL.md` + `references/keyboard-patterns.md`, `multi-window.md`). No scripts. |
| **`systematic-debugging`** | [`obra/superpowers`](https://github.com/obra/superpowers) (`skills/systematic-debugging/`) | 347K GitHub stars; 397.1K installs | Enforces root-cause-first debugging ("no fixes without root cause investigation"), condition-based waiting, and defense-in-depth — valuable for fixing UI/DPI/focus/async bugs cleanly. | 4 pure Markdown files only (`SKILL.md`, `condition-based-waiting.md`, `defense-in-depth.md`, `root-cause-tracing.md`). Excluded unused `find-polluter.sh` and `.ts` example for minimal hygiene. |

---

## Already Installed (Checked, Not Reinstalled)

| Skill | Location | Status | Finding |
|---|---|---|---|
| **`impeccable`** | `D:\AGAM-redesign\.gemini\skills\impeccable` | **Kept as-is** | Installed version is **4.13.21** (engine `0.1.56`). Latest GitHub release is beta **`skill-v4.13.24`** (engine `0.1.59`). Per instructions, skipped unnecessary reinstall for a beta patch bump. |
| **`humanizer`** | Global user skill (`C:\Users\YASH-LOQ\.gemini\config\skills\humanizer`) | **Kept global** | Already available globally; not duplicated at project scope. |

---

## Evaluated & Rejected

| Candidate | Source | Metrics | Reason rejected |
|---|---|---|---|
| **`vercel-labs/agent-skills`** (`web-design-guidelines`, `composition-patterns`, `writing-guidelines`, `react-best-practices`, `react-native-skills`, `react-view-transitions`, `deploy-to-vercel`, `vercel-optimize`, `vercel-cli-with-tokens`) | `vercel-labs/agent-skills` | 36.6K GitHub stars | Almost entirely React / Next.js / Vercel web-platform focused. `web-design-guidelines` rules are HTML/ARIA-specific and duplicate `impeccable` + `wcag-audit-patterns` without adding Slint/desktop value. |
| **`windows-ui-automation`** | `martinholovsky/claude-skills-generator` | 48 GitHub stars (<100 threshold) | Low star count and flagged `risk_level: HIGH` (input injection / process manipulation guidance). Not needed for Slint UI implementation. |
| **`microsoft/vscode@accessibility`** | `microsoft/vscode` | 3.2K installs | Tailored tightly to VS Code workbench internals (Accessibility Help Dialog, Accessible View, verbosity settings) rather than general desktop/Slint apps. |
| **Community Slint skills** (`lib-slint-expert`, `rust-slint-skills`, `slint-kit`, `slint-rust-app-dev`, `rust-desktop-gui`) | Various small repos | 1–31 installs | Superseded by the official `slint-ui/ai-plugins@slint` skill (780 installs, synced from `slint-ui/slint`). |
| **Web visual regression skills** (`ui-visual-validator`, Playwright/Storybook testers) | Various small repos | 57–138 installs | Browser/DOM focused; Slint visual regression uses `slint-viewer --screenshot` / `--check` (documented in the official `slint` skill) and `tests/ui/capture.ps1`. |
