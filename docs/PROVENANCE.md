# Agam Open-Source, Security & Provenance Audit

> **Status:** Draft (read-only audit against `HEAD` `9a133ecd3411bfff1049bdeda0e2a704306520e4`).  
> **Policy:** No personal usernames, secrets, recordings, or private transcripts are printed in this document.

## Summary

| Check | Result | Notes |
| --- | --- | --- |
| Secrets / API keys / private keys (`git ls-files` + `git log --all`) | **PASS (0 hits)** | Scanned 186 tracked text files and all 5 commits for `sk-`, `AIza`, `gsk_`, `ghp_`, `xoxb-`, `AKIA`, and PEM keys. |
| Tracked `.db` / `.log` / `.env` / model weights / binaries | **PASS (0 unexpected)** | Only 4 procedural WAV cues (`assets/sounds/*.wav`) and 3 synthetic WAV fixtures (`tests/fixtures/*.wav`). |
| Clean-room Wispr Flow audit (tracked files, history, release binaries) | **PASS (0 copied assets/URLs)** | Zero hits for `wisprflow`, `api.wispr`, or `wispr.ai`. Only 2 policy-statement mentions exist (`PRODUCT.md:35`, `.impeccable/surfaces/crates-agam-ui-ui-hub-slint.md:13`). |
| Personal paths in tracked files & git history | **ACTION NEEDED** | `docs/TOOLCHAIN.md:17` contains `C:\Users\<USER>\AppData\Local\Programs\Ollama\ollama.exe` (also present in initial commit `93c83a5`). `crates/agam-platform/src/app_classifier.rs:394` is a benign unit test (`C:\Users\me\...`). |
| Personal build paths in local release binaries | **ACTION NEEDED (before release)** | Local `target\release\agam.exe` embeds `1,621` occurrences and `agam-cli.exe` embeds `633` occurrences of `C:\Users\<USER>\...` (Cargo registry/rustup paths in panic/location strings). Use `--remap-path-prefix` or clean CI builders for published binaries. |
| `Cargo.lock` supply-chain sources | **PASS** | `895` resolved packages, `0` git sources (100% crates.io). `deny.toml` enforces allowlist and denies wildcards/unknown registries. |
| `cargo-deny` automated license/advisory check | **PENDING** | `cargo-deny` is not installed locally; run in CI before public release. |
| Placeholder repo URLs & commit identity | **ACTION NEEDED (before release)** | `Cargo.toml:24` and `Packager.toml:16` use `https://github.com/example/agam`. Local commits use `Agam Bootstrap <bootstrap@agam.local>`. |
| Local model SHA-256 verification | **ACTION NEEDED** | 4 of 8 entries in `crates/agam-models/src/catalog.toml` have `sha256_verified = false` (`sha256 = ""`). |
| Brand kit terms & code signing | **ACTION NEEDED (before release)** | `Agam-Brand-Kit/README.md` notes brand usage terms must be decided separately from the code license; Windows Authenticode signing is not configured yet. |

---

## Detailed Provenance Inventory

### 1. Source Code
- **License:** `MIT OR Apache-2.0` (`[workspace.package]` in root `Cargo.toml`; all 13 member crates inherit `license.workspace = true`).
- **Origin:** 100% original clean-room Rust implementation. No external git dependencies in `Cargo.lock`.

### 2. Bundled Typography (`crates/agam-ui/ui/fonts/`)
Static TrueType (`.ttf`) faces embedded into `agam-ui` under **SIL Open Font License 1.1 (OFL-1.1)** (see `assets/README.md`):
- **Source Serif 4** (Adobe, OFL-1.1): `SourceSerif4-Regular.ttf` (194,464 B), `SourceSerif4-SemiBold.ttf` (194,800 B)
- **Manrope** (Mikhail Sharanda, OFL-1.1): `Manrope-Regular.ttf` (96,200 B), `Manrope-Medium.ttf` (96,300 B), `Manrope-SemiBold.ttf` (96,348 B)
- **JetBrains Mono** (JetBrains, OFL-1.1): `JetBrainsMono-Regular.ttf` (112,172 B), `JetBrainsMono-Medium.ttf` (112,204 B)

> **OFL-1.1 compliance reminder:** Include the full OFL-1.1 license text (`OFL.txt`) alongside distributed source/packages if required by downstream packagers.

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

| Model ID | Upstream License | SHA-256 Status |
| --- | --- | --- |
| `silero-vad-v5` | MIT | **Verified** (`1a153a22...8788e3`) |
| `whisper-turbo` | MIT | **Verified** (`39422170...ffa7e2`) |
| `whisper-small` | MIT | **Verified** (`1be3a9b2...fea987b`) |
| `whisper-base` | MIT | **Verified** (`60ed5bc3...ba2efe`) |
| `sherpa-parakeet` | CC-BY-4.0 | **Unverified** (`sha256_verified = false`, `sha256 = ""`) |
| `sherpa-moonshine-base` | MIT | **Unverified** (`sha256_verified = false`, `sha256 = ""`) |
| `pyannote-segmentation-3.0` | MIT | **Unverified** (`sha256_verified = false`, `sha256 = ""`) |
| `wespeaker-resnet34` | CC-BY-4.0 | **Unverified** (`sha256_verified = false`, `sha256 = ""`) |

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
