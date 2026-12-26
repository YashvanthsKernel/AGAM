# Security Policy

## Supported Versions

Agam is currently in pre-1.0 development (`0.1.0`). Security fixes target the latest commit on `main` and the most recent pre-release/release build.

## Reporting a Vulnerability

Please do **not** open a public GitHub issue for security vulnerabilities, credential leaks, or local privilege-escalation bugs.

Report vulnerabilities privately via GitHub Security Advisories (once the public repository URL is finalized in `Cargo.toml` / `Packager.toml`), or directly to the project maintainers. Include:
- Affected version or commit SHA and OS version.
- Steps to reproduce or a minimal proof of concept.
- Potential impact (e.g., clipboard leakage, unintended paste into elevated window, credential exposure, unsafe model download).

We aim to acknowledge reports within 72 hours and coordinate a fix before public disclosure.

## Security Design Principles

- **Zero hardcoded secrets:** API keys for optional cloud ASR or LLM providers live exclusively in the OS credential store (`keyring`, service name `"agam"`) or environment variables — never in `config.toml`, SQLite, or logs.
- **No telemetry:** Agam sends zero usage analytics or crash reports.
- **Opt-in network access:** Outbound requests happen only when you explicitly download a model, select a cloud ASR provider, or configure a remote/local LLM endpoint.
- **Checksum verification:** Model downloads with `sha256_verified = true` in `crates/agam-models/src/catalog.toml` are strictly SHA-256 verified before atomic promotion from `.part` to final path.
- **Local DB safety:** SQLite FTS5 queries are escaped prior to `MATCH` evaluation; WAL mode and foreign keys are enabled.
- **Clipboard & focus hygiene:** Clipboard snapshots are restored after paste operations; UIPI/elevation boundaries fall back to clipboard-only instead of bypassing OS security controls.
- **Release path redaction:** Release packaging scripts pass `--remap-path-prefix` so published binaries do not embed builder user paths.
