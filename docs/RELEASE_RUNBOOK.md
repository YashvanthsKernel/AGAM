# Agam Release Runbook

This runbook covers building, verifying, drafting, rolling back, and hotfixing public Agam releases for Windows.

## Release Checklist (Pre-Flight)

1. Confirm `Cargo.toml` `[workspace.package].version` matches the target tag (`vX.Y.Z`) and `CHANGELOG.md` has an entry for `X.Y.Z`.
2. Ensure clean working tree (`git status`) and passing CI checks:
   ```powershell
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   ```
3. Confirm unresolved items in [PROVENANCE.md](PROVENANCE.md) are acceptable for this release (repo URL, model SHA-256 digests, OFL-1.1 notices, brand-kit terms, signing status).
4. Run `cargo deny check` in CI (`advisories`, `licenses`, `bans`, `sources`).

## Building a Local Windows Release Bundle

```powershell
powershell -ExecutionPolicy Bypass -File scripts/release-windows.ps1 -Version 1.4.0
```
(Also compatible with `pwsh`. Outputs staged under `dist/v<version>/`.)

Outputs staged under `dist/v<version>/`:
- `Agam-Setup.exe` (canonical unversioned alias)
- `Agam-<version>-win64-setup.exe` (per-user NSIS installer targeting `$LOCALAPPDATA\Programs\Agam`, bundles `OFL.txt`, `LICENSE-MIT`, `LICENSE-APACHE`, `THIRD_PARTY_NOTICES.md`, `PRIVACY.md`)
- `SHA256SUMS.txt`
- `RELEASE_NOTES.md`
- `THIRD_PARTY_NOTICES.md`
- `release-manifest.json` (version, git commit, dirty flag, signing status, SHA-256 digests, byte sizes)

> **Build optimization note:** `scripts/release-windows.ps1` sets `CMAKE_C_FLAGS_RELEASE="/O2 /Ob2 /DNDEBUG"`, `CMAKE_CXX_FLAGS_RELEASE="/O2 /Ob2 /DNDEBUG"`, and `GGML_NATIVE="OFF"`, and verifies `/O2` inside `CL.command.1.tlog`.
> **Runtime prerequisite:** End-user Windows VMs without dev tools need the **Microsoft Visual C++ 2015–2022 Redistributable (x64)** (`MSVCP140.dll`, `VCRUNTIME140.dll`, `VCRUNTIME140_1.dll`).

### Path Redaction
`scripts/release-windows.ps1` sets `RUSTFLAGS` with `--remap-path-prefix` for the repo root, `$env:CARGO_HOME`, and `$env:USERPROFILE` so published binaries do not leak local builder paths.

### Code Signing Status
- Until an Authenticode certificate is provisioned in an **isolated signing environment**, label every release prominently as **Unsigned**.
- **Isolated signing flow (when certificate is available):**
  1. Build unsigned binaries and installer in CI (`release-windows.yml`, `draft: true`).
  2. Download artifact into an isolated signing runner/machine holding the hardware token or cloud KMS key (never store PFX secrets on PR workflows).
  3. Sign `agam.exe`, `agam-cli.exe` BEFORE running `makensis.exe`, then sign `Agam-<version>-win64-setup.exe` with RFC 3161 timestamping.
  4. Verify with `signtool verify /pa /all`.
  5. Regenerate `SHA256SUMS.txt` and `release-manifest.json` (`"signed": true`), then upload to the draft GitHub release.

## Publishing a Release

1. Push the release tag `vX.Y.Z` (never force-push an existing tag).
2. `release-windows.yml` validates `tag == Cargo.toml version`, builds with `--locked`, `/O2 /Ob2 /DNDEBUG`, `GGML_NATIVE=OFF`, and `--remap-path-prefix`, runs tests, packages the installer, and publishes the release publicly on tag push (`draft: false`, `prerelease: false`, labeled **`(Unsigned)`**). Manual `workflow_dispatch` defaults to `publish_public: false` (draft).
3. Smoke-test the downloaded installer on a clean Windows user account:
   - Install to `%LOCALAPPDATA%\Programs\Agam` (zero UAC prompt).
   - Launch from Start Menu shortcut; verify `agam.exe --headless-smoke`.
   - Upgrade over previous version and verify `%LOCALAPPDATA%\agam\Agam\data\agam.db` is preserved.
   - Uninstall via Windows Settings -> Apps; verify binaries/shortcuts are removed and user data is preserved.
4. Manually promote the draft release to published with signing status clearly stated.

## Rollback

If a released build exhibits a severe regression:
1. Mark the GitHub Release as **Pre-release** or prepend a deprecation warning linking to the last known-good version.
2. Do **not** delete tags or silently overwrite binaries (preserves SHA-256 auditability).
3. Publish a new patch version (`X.Y.(Z+1)`) via the hotfix procedure below.

## Hotfix Procedure

1. Branch from the affected tag (`git checkout -b hotfix/X.Y.(Z+1) vX.Y.Z`).
2. Apply the minimal targeted fix + regression test.
3. Bump `[workspace.package].version` in `Cargo.toml` and update `CHANGELOG.md`.
4. Run full verification + `scripts/release-windows.ps1`.
5. Tag `vX.Y.(Z+1)`, publish draft release, verify, promote, and cherry-pick the fix back to `main`.
