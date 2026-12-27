---
name: agam-web
description: Maintain or extend the Agam Windows dictation launch page, its visual identity, animation, demo and responsive film. Use for design changes, new sections, layout review and motion refinement in this project.
---

# Agam website direction

Read START-HERE.md and the three files at the top of dist before editing. Serve dist as a static web root. Keep the Windows app and packaging independent of the site.

## Make the voice visible

- Speak to a first-time user. Put what happens, where it works and how to try it in the first screen. Use a short sentence a person might really dictate.
- The three physical keys are the hero. Keep the yellow brand key dominant, with smaller Ctrl and Windows keys below. Let the ink lines at the foot of the page carry the viewer into the shoreline in the example. Preserve the spiral path in assets/spiral.svg and the proportions of the lowercase wordmark.
- Use the source tokens in style.css. Background #FAF9F5, text #101010 and voice accent #FFEA58. Manrope bold for display, Inter regular for reading. Keep the contrast of dark text on yellow. Honour both font licences in dist/assets.
- One clear action per scene. Use the hand-drawn accents sparingly. Avoid unverified endorsements, made-up counters, stock device cutouts, autoplay audio and generic rows of cards.
- Explain the hotkey with a message to Maya. Keep the invitation, captions and film in sync. The example is a recording and never asks for a microphone. Keep the label that explains it is a sample.

## Implement changes

1. Identify the visitor task and the smallest change that improves it. Prefer direct edits in index.html, style.css and site.js. Preserve the existing static deployment unless a requested change requires a service.
2. Use transforms for key drift. Read layout before writing a single frame, preserve native scrolling, limit canvas resolution and skip work outside the viewport. Keep the demo readable when the browser requests reduced motion. Playback starts only on a deliberate click. Close any playing media when its dialog closes.
3. At phone widths stack the story. Let calls to action stack on very narrow screens. Verify the smallest two-column width. Watch for text under the keycaps and the window edges of the film dialog.
4. Use agam-launch-check for review. Return changed files, actual viewport and playback evidence, any unverified claims and a short rationale. Leave public launch to the owner.
