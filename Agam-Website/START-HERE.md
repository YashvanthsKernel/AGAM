# Agam · From within.

An editable, single-page launch site for Windows dictation. The opening folds the keyboard shortcut into the product identity. The same wave that carries sound through the headline becomes the sea in Maya’s invitation.

## Open in Antigravity

Extract the whole zip. Open the **Agam-Website** folder so that Antigravity can see both the page and the hidden workspace skills folder. The site works without a build, package installation or external font service. If you have Python on Windows, run this from the extracted folder.

```powershell
py -m http.server 8080 --bind 127.0.0.1 --directory dist
```

Open [the local page](http://127.0.0.1:8080/). Stop the server with Ctrl+C. On macOS or Linux use python3 in place of py. Any static web server serving dist also works.

Two project skills are included in **.agents/skills**. Use **agam-web** to edit the identity, layout or motion. Use **agam-launch-check** for release review. If Antigravity does not discover them, ask it to read their SKILL.md files directly. Remote sessions need access to the same files. See [Antigravity’s documentation](https://antigravity.google/docs/skills/).

### Paste this brief into Antigravity

> Work in Agam-Website. Read START-HERE.md and the included agam-web and agam-launch-check instructions. Inspect the existing page in a browser before editing. Keep the spiral, wordmark, floating keycaps, warm paper, ink and yellow, and the two launch films. Run the checks and audit a new visitor’s path from the hero through the invitation demo to the Windows installer. Compare release claims with the current AGAM repo. Verify GitHub access while signed out and inspect the latest approved release assets and checksum. If public availability is unconfirmed, keep a private preview and propose a truthful launch CTA. Fix observed issues, preserve keyboard navigation, reduced motion, mobile fit and local media. Report exact changes, desktop and phone screenshots, performance evidence and unresolved launch blockers. Leave the Windows source and public visibility untouched.

## What to edit

| File or folder | Purpose |
| --- | --- |
| dist/index.html | Headline, navigation, sample, feature copy, FAQ, installation instructions and GitHub links |
| dist/style.css | Palette, typography, floating keys, focus styles, breakpoints and reduced motion |
| dist/site.js | Wave drawing, scroll response, sample audio levels, menu, accordions and media dialogs |
| dist/assets | Original Agam spiral and wordmark, 3 key renders, fonts and notices, social art, two films, English captions and sample audio |
| art | Editable Blender generator, source font and original transparent PNG keycaps. Keep outside the public web root. |
| check.mjs | Portable local file and fragment checks, using Node.js built-ins |

The page delivers a 3D look using original Blender renders and native browser transforms. The core files total 311,083 bytes (about 304 KiB) before transfer compression, excluding social art, captions, films and audio. This is a file count estimate of size, separate from network timings. The player selects the portrait or landscape film only after a click. The example is prerecorded and never requests microphone access.

To rerender the keys, run the following from **art** with Blender 4.3.2 available on PATH. It writes PNGs under keys. Export matching transparent WebPs at quality 94 to dist/assets using the existing filenames. Keep the ink path intact.

```powershell
blender -b --factory-startup -P keys/build.py
```

## Why one page

The main decision is whether to try dictation on Windows. Read, see, hear and install in one scroll. Keep source, issues, release assets and technical changelogs on GitHub. Add separate documentation when device setup, troubleshooting or multilingual guides need permanent URLs.

| Reference | Design choice for Agam |
| --- | --- |
| [Wispr Flow](https://wisprflow.ai/) | Demonstrate dictation with a specific sentence and a destination for it. |
| [Raycast](https://www.raycast.com/) | Use the keyboard shortcut as a memorable product image. |
| [Linear](https://linear.app/) | Explain a feature through a focused example of work being done. |

## Optional tools for future changes

The custom skills above are included. The following third-party packages are optional and have not been installed. Review each source and the CLI prompts. Select only the intended project and Antigravity. If the design tools are already present, reuse them.

| Tool | Appropriate use |
| --- | --- |
| [Impeccable](https://github.com/pbakaus/impeccable) | Review hierarchy, rhythm, spacing and visual consistency. |
| [Web Design Guidelines](https://github.com/vercel-labs/agent-skills) | Review navigation, keyboard access and interface details. |
| [GreenSock ScrollTrigger](https://github.com/greensock/gsap-skills) | Plan more elaborate synchronized scenes if a later design calls for GSAP. The current site uses no animation dependency. |

```powershell
npx impeccable install
npx skills add vercel-labs/agent-skills --skill web-design-guidelines --agent antigravity
npx skills add greensock/gsap-skills --skill gsap-scrolltrigger --agent antigravity
```

## Launch checklist

- Run **node --check dist/site.js** and **node check.mjs**. The supplied copy passed both. The browser preview was reviewed at 375, 390, 800, 1024, 1348 and 1440 CSS pixels. Both films played in their respective orientations. The example, feature switcher, mobile menu, privacy link, FAQ and installer dialog were exercised. No physical handset or Windows installation test was performed.
- Confirm [the repository](https://github.com/YashvanthsKernel/AGAM), [issues](https://github.com/YashvanthsKernel/AGAM/issues) and [release assets](https://github.com/YashvanthsKernel/AGAM/releases) are public. Public availability could not be verified during this build. Download buttons open instructions and route to Releases. No installer is bundled.
- Recheck the keyboard shortcut, hands-free mode, model, supported platforms and cloud settings on the approved Windows build. The installer information reflects the supplied 1.3.2 report, which marks it unsigned. Update the warning if a different build ships.
- Set the final canonical site URL and absolute social image URL for the approved public domain. Check preview cards. Retain the font notices and confirm public usage terms for the brand and film.
- For a separate static host, deploy only **dist**. Use HTTPS with MP4 range support and the correct video/mp4 and text/vtt media types. No server credentials or app code are required.
