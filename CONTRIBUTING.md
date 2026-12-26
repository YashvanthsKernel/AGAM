# Contributing to Agam

Thank you for helping build Agam, a local-first, clean-room voice dictation and meeting assistant written in pure Rust and Slint.

## Clean-Room Policy

Agam is strictly a clean-room project. Do **not** submit code, prompts, assets, audio cues, icons, or model weights copied from proprietary dictation apps. Every submitted asset must be original or explicitly compatible with `MIT OR Apache-2.0` (with bundled open fonts retaining their SIL OFL-1.1 license).

## Local Development Setup

1. Install the Rust toolchain pinned in `rust-toolchain.toml` (`1.100.0`, includes `rustfmt` and `clippy`).
2. See [docs/TOOLCHAIN.md](docs/TOOLCHAIN.md) and [docs/BUILD_AND_RUN.md](docs/BUILD_AND_RUN.md) for OS-specific build notes and optional native/CUDA features.
3. Run the standard verification suite before opening a pull request:
   ```powershell
   cargo fmt --all -- --check
   cargo clippy --workspace --all-targets --locked -- -D warnings
   cargo test --workspace --locked
   ```

## Privacy & Fixtures Rules

- Never commit personal recordings, transcripts, `.db`/`.log` files, API keys, or machine-specific usernames (`C:\Users\<name>\...`).
- Test fixtures in `tests/fixtures/` must be synthetic or explicitly licensed public-domain audio with recorded SHA-256 digests in `tests/fixtures/fixtures.toml`.
- Keep secrets out of `config.toml`; use OS credential stores (`keyring`) or environment variables.

## Pull Request Checklist

- Changes are focused and scoped to the crates/docs involved.
- Unit or integration tests cover new behavior and bug fixes.
- `cargo fmt`, `cargo clippy -- -D warnings`, and `cargo test` pass with default features.
- Optional heavy C/C++/CUDA dependencies remain feature-gated (`asr-whisper`, `asr-whisper-cuda`, `asr-sherpa`, `opus`, `silero-vad`).
- Any new dependency is added cleanly to `[workspace.dependencies]` and compatible with `deny.toml`.

## Licensing

By contributing, you agree that your contributions are dual-licensed under `MIT OR Apache-2.0` (see `LICENSE-MIT` and `LICENSE-APACHE`), matching `[workspace.package]` in `Cargo.toml`.
