---
name: agam-launch-check
description: Check Agam's landing page before a Windows release. Use for browser QA, performance, installer handoff, privacy copy, keyboard access, and prelaunch sign-off.
---

# Check an Agam launch candidate

Start in the extracted Agam-Website folder. Read START-HERE.md. Keep a distinction between a tested local page and a public download.

1. Run node --check dist/site.js and node check.mjs. Resolve broken file references, fragment targets and media paths. The estimate is uncompressed file size. Verify cold network requests separately if reporting network performance.
2. Serve dist locally over HTTP. Inspect 320, 375, 390, 800, 1024 and 1440 CSS pixels. Check enlarged text, 200% zoom and an OS reduced-motion preference. Confirm all key artwork and buttons fit, the demo releases as you scroll, and the FAQ does not cause sideways overflow.
3. Navigate from the keyboard. Test the skip link, menu, fragment links, feature disclosures, FAQ and privacy jump. Test Escape and focus return from both dialogs. Check accents, icon labels, readable text contrast and focus outlines.
4. Confirm both 24-second videos play with controls and English captions. Test portrait and landscape. Observe the loading waterfall before and after playback. Check the sample, stop, replay, completed sentence and mutual exclusion with the film. Deny audio or disconnect media to inspect the fallback.
5. Check the actual release tag, model size, default Windows hotkey, supported Windows versions, optional cloud behavior, signing state and installer filename with the current release owner or release notes. Check that the repository, issues and release links work for a signed-out visitor. Verify the installer digest against the published release before adding any direct file link. If no public release exists, prepare a preview-only or coming-soon state. Keep dates, prices and testimonials evidence based.
6. Before public launch set canonical and Open Graph metadata to the confirmed public URL, test sharing cards, and verify the site has no credentials or private reports in its document root. Only dist belongs on a web server.
7. Report passed, failed and untested items separately. Include the exact release checked, evidence and any blocker. Do not publish, push to the app repository or change access solely as part of an audit.
