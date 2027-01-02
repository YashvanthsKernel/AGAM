# Agam Open-Source, Security & Provenance Audit

> **Status:** Updated for **`v1.4.0`** (repository: `https://github.com/YashvanthsKernel/AGAM`).  
> **Policy:** No personal usernames, secrets, recordings, or private transcripts are printed in this document.

## Summary

| Check | Result | Notes |
| --- | --- | --- |
| Secrets / API keys / private keys (`git ls-files` + `git log --all`) | **PASS (0 hits)** | Scanned tracked text files and commit history for `sk-`, `AIza`, `gsk_`, `ghp_`, `xoxb-`, `AKIA`, and PEM keys. |
| Tracked `.db` / `.log` / `.env` / model weights / binaries | **PASS (0 unexpected)** | Only 4 procedural WAV cues (`assets/sounds/*.wav`) and synthetic WAV fixtures (`tests/fixtures/*.wav`). |
| Clean-room Wispr Flow audit (tracked files, history, release binaries) | **PASS (0 copied assets/URLs)** | Zero hits for `wisprflow`, `api.wispr`, or `wispr.ai`. Clean-room behavioural comparison relied strictly on static bundle inspection; runtime details not directly observed (e.g., native helper pre-roll/VAD thresholds and exact `pasteDelayMs` defaults) are treated as **hypotheses/unknowns**, never copied. |
| Personal paths in tracked docs | **FIXED** | `docs/TOOLCHAIN.md:17` updated to `%LOCALAPPDATA%\Programs\Ollama\ollama.exe`. `crates/agam-platform/src/app_classifier.rs:394` is a benign unit test (`C:\Users\me\...`). |
| Personal build paths in local release binaries | **MITIGATED (-87% to -95%)** | `scripts/release-windows.ps1` passes `--remap-path-prefix`, reducing Rust source path leaks by ~95% (`1,621 -> 82`). Remaining hits come from compiled C deps; clean CI runners eliminate them for public releases. |
| `Cargo.lock` supply-chain sources | **PASS** | crates.io + 1 pinned vendored Apache-2.0 source path dep (`vendor/tinyasr`, commit `82df8aaa`, 0 git deps in `Cargo.lock`). |
| `cargo-deny` & `cargo-cyclonedx` automated checks | **PENDING** | Neither tool is installed locally; run in CI before public release. |
| Repository URL | **FIXED** | `Cargo.toml` and `Packager.toml` now point to `https://github.com/YashvanthsKernel/AGAM`. |
| Local model SHA-256 verification | **VERIFIED** | All 15 default catalog models (`experimental = false`: `silero-vad-v5` + 8 `tinyasr-*` + 6 `whisper-*`) have `sha256_verified = true`. The 4 unverified non-Whisper entries remain quarantined (`experimental = true`, `sha256_verified = false`). |
| Bundled OFL-1.1 license text (`OFL.txt`) | **FIXED** | Root `OFL.txt` added and staged in NSIS installer alongside `LICENSE-MIT` and `LICENSE-APACHE`. |
| Brand kit terms & code signing | **ACTION NEEDED (before release)** | `Agam-Brand-Kit/` terms must stay separate from `MIT OR Apache-2.0`; Windows Authenticode signing is not configured yet. |

---

## Detailed Provenance Inventory

### 1. Source Code
- **License:** `MIT OR Apache-2.0` (`[workspace.package]` in root `Cargo.toml`; all 13 member crates inherit `license.workspace = true`).
- **Origin:** 100% original clean-room Rust implementation. No external git dependencies in `Cargo.lock`.

### 2. Bundled Typography (`crates/agam-ui/ui/fonts/` — SIL OFL-1.1)
Static TrueType (`.ttf`) faces embedded into `agam-ui` under **SIL Open Font License 1.1 (OFL-1.1)** (`OFL.txt` included at repo root and in the NSIS installer):
- **Inter** (The Inter Project Authors, OFL-1.1): `Inter-Regular.ttf` (324,820 B), `Inter-Medium.ttf` (325,304 B), `Inter-SemiBold.ttf` (326,048 B)
- **Manrope** (Mikhail Sharanda, OFL-1.1): `Manrope-SemiBold.ttf` (96,348 B), `Manrope-Bold.ttf` (96,188 B)
- **JetBrains Mono** (JetBrains s.r.o., OFL-1.1): `JetBrainsMono-Regular.ttf` (112,172 B), `JetBrainsMono-Medium.ttf` (112,204 B)
- **Noto Sans Tamil** (The Noto Project Authors, OFL-1.1): `NotoSansTamil-Regular.ttf` (77,724 B)

*(Note: `SourceSerif4-*.ttf`, `Manrope-Regular.ttf`, `Manrope-Medium.ttf`, and `NotoSansTamil-Medium.ttf` were removed in earlier releases.)*

### 3. Procedural Audio Cues & Tray Icons (`assets/`)
Generated deterministically via `assets/generate_assets.py` (Python standard library only; original clean-room assets, safe under `MIT OR Apache-2.0`):
- **Sound cues (`assets/sounds/`):** `start.wav` (10,188 B), `stop.wav` (10,186 B), `paste.wav` (7,542 B), `error.wav` (15,038 B) — 16-bit mono 44.1 kHz PCM.
- **Tray & vector emblem (`assets/icons/`):** `agam.svg` (1,083 B), `agam-tray-idle.png`, `agam-tray-listening.png`, `agam-tray-processing.png` (4,196 B each, 32×32 RGBA).
- **UI monochrome SVG icons (`crates/agam-ui/ui/icons/`):** 12 original 16×16 stroke icons (`home`, `book`, `code`, `note`, `clock`, `settings`, `check-circle`, `mic`, `search`, `copy`, `play`, `trash`).

### 4. Brand Kit (`Agam-Brand-Kit/` — currently untracked)
Contains vector/raster identity marks (`identity/`), marketing/social artwork (`artwork/`), editable SVG layouts (`source/`), `tokens.json`, and `README.md`.
- **Licensing note:** `Agam-Brand-Kit/README.md` explicitly states: *"Decide brand usage terms separately from the code licence before public distribution."* Treat trademarks/logos separately from `MIT OR Apache-2.0` (e.g., all-rights-reserved or dedicated brand-usage policy).
- **Note on `source/*.svg`:** Reference Manrope Bold, Inter Regular/Bold, and Noto Sans Tamil (fonts are not bundled inside `Agam-Brand-Kit/`).
- **Binary verification of `Agam-Brand-Kit/identity/agam.ico` (`127,621` B, 9 entries, all 32 bpp RGBA):**

| Entry | Dimensions | Format | Size (bytes) |
| --- | --- | --- | --- |
| 0 | `256×256` | PNG | `16,959` |
| 1 | `128×128` | BMP/DIB | `67,624` |
| 2 | `64×64` | BMP/DIB | `16,936` |
| 3 | `48×48` | BMP/DIB | `9,640` |
| 4 | `40×40` | BMP/DIB | `6,760` |
| 5 | `32×32` | BMP/DIB | `4,264` |
| 6 | `24×24` | BMP/DIB | `2,440` |
| 7 | `20×20` | BMP/DIB | `1,720` |
| 8 | `16×16` | BMP/DIB | `1,128` |

### 5. Synthetic Test Fixtures (`tests/fixtures/`)
Clean-room synthetic 16 kHz mono PCM16 WAV files (`silence_1s.wav`, `tone_440hz_1s.wav`, `speech_envelope_2s.wav`) and `fixtures.toml` manifest. Zero personal recordings or transcripts.

### 6. Optional Local Models (`crates/agam-models/src/catalog.toml`)
Agam does **not** bundle model weights in the repository or installer. Optional user-initiated downloads have the following upstream licenses and verification status:

| Model ID | Upstream License | Catalog Tier | SHA-256 Status |
| --- | --- | --- | --- |
| `tinyasr-en` (`en-ru-uk.tzf.gz`) | Apache-2.0 (YODAS v3 CC-BY-3.0) | Default (**recommended**) | **Verified** (`5215d4e6...f2f53`) |
| `tinyasr-ta` (`ta-te-kn-ml.tzf.gz`) | Apache-2.0 (YODAS v3 CC-BY-3.0) | Default | **Verified** (`650a602c...4853`) |
| `tinyasr-hi` (`hi-mr-ur.tzf.gz`) | Apache-2.0 (YODAS v3 CC-BY-3.0) | Default | **Verified** (`e3e961db...94ed`) |
| `tinyasr-indic` (`gu-bn-pa-si-or-as.tzf.gz`) | Apache-2.0 (YODAS v3 CC-BY-3.0) | Default | **Verified** (`5199fb89...c83d`) |
| `tinyasr-eu-west` (`en-es-it-pt.tzf.gz`) | Apache-2.0 (YODAS v3 CC-BY-3.0) | Default | **Verified** (`7f2dcfcf...2e20`) |
| `tinyasr-fr-de` (`fr-de.tzf.gz`) | Apache-2.0 (YODAS v3 CC-BY-3.0) | Default | **Verified** (`bad82450...b226`) |
| `tinyasr-lid` (`tinylid.bin.gz`) | Apache-2.0 | Default | **Verified** (`40237963...9876`) |
| `tinyasr-par` (`tinypar.tpar.gz`) | Apache-2.0 | Default | **Verified** (`cc84c450...4d50`) |
| `silero-vad-v5` | MIT | Default | **Verified** (`2623a295...788f`) |
| `whisper-tiny-en` | MIT | Default | **Verified** (`921e4cf8...920b1f`) |
| `whisper-tiny` | MIT | Default | **Verified** (`be07e048...6e1b21`) |
| `whisper-base-en` | MIT | Default | **Verified** (`a03779c8...6d002`) |
| `whisper-base` | MIT | Default (fallback) | **Verified** (`60ed5bc3...ba2efe`) |
| `whisper-small` | MIT | Default | **Verified** (`1be3a9b2...fea987b`) |
| `whisper-turbo` | MIT | Default | **Verified** (`39422170...ffa7e2`) |
| `sherpa-parakeet` | CC-BY-4.0 | Experimental | **Unverified** (`experimental = true`, `sha256_verified = false`) |
| `sherpa-moonshine-base` | MIT | Experimental | **Unverified** (`experimental = true`, `sha256_verified = false`) |
| `pyannote-segmentation-3.0` | MIT | Experimental | **Unverified** (`experimental = true`, `sha256_verified = false`) |
| `wespeaker-resnet34` | CC-BY-4.0 | Experimental | **Unverified** (`experimental = true`, `sha256_verified = false`) |

> **Attribution:** Users/distributors referencing CC-BY-4.0 models (`sherpa-parakeet`, `wespeaker-resnet34`) should preserve upstream attribution notices.

### 7. Dependency Licensing (`Cargo.lock` & `deny.toml`)
- `deny.toml` allows permissive licenses (`MIT`, `Apache-2.0`, `Apache-2.0 WITH LLVM-exception`, `BSD-2-Clause`, `BSD-3-Clause`, `Zlib`, `ISC`, `MPL-2.0`, `Unicode-3.0`, `Unicode-DFS-2016`, `BSL-1.0`, `CC0-1.0`, `OpenSSL`, `CDLA-Permissive-2.0`) plus **Slint Royalty-free License 2.0** (`LicenseRef-Slint-Royalty-free-2.0`, `LicenseRef-Slint-Software-3.0`).
- **Verify Slint license obligation:** Confirm desktop distribution complies with Slint Royalty-free License 2.0 (attribution / terms) or GPLv3.
- **Total packages:** `895` in `Cargo.lock`, `0` git dependencies.

---

## Pre-Release Action Items (Unresolved)
1. Replace `https://github.com/example/agam` in `Cargo.toml:24` and `Packager.toml:16` with the real public repository URL.
2. Replace the local username path in `docs/TOOLCHAIN.md:17` with `%LOCALAPPDATA%\Programs\Ollama\ollama.exe` (and decide whether to leave/squash local dev history before publishing publicly; note local commits currently use `Agam Bootstrap <bootstrap@agam.local>`).
3. Configure `--remap-path-prefix` (or clean CI runners) in release packaging builds so published `agam.exe` / `agam-cli.exe` do not embed `C:\Users\<USER>\...` source paths.
4. Pin verified upstream SHA-256 digests for `sherpa-parakeet`, `sherpa-moonshine-base`, `pyannote-segmentation-3.0`, and `wespeaker-resnet34` in `crates/agam-models/src/catalog.toml`.
5. Include bundled SIL OFL-1.1 license texts (`OFL.txt`) and Slint attribution notice in release archives/installers.
6. Publish explicit brand/trademark usage terms for `Agam-Brand-Kit/` separately from the `MIT OR Apache-2.0` code license.
7. Run `cargo deny check` in CI (`advisories`, `licenses`, `bans`, `sources`) once `cargo-deny` is available.
8. Configure Windows Authenticode code signing (and macOS Developer ID signing/notarization) prior to public binary releases.
9. Remove or gitignore untracked local `.gemini/` tooling directory before creating a public repository mirror.
