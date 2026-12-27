# Privacy Policy

Agam is built local-first. Your voice, transcripts, notes, dictionary, and meeting records stay on your computer by default.

## Data Collected / Telemetry

- **Telemetry:** **None.** Agam has no analytics SDK, no advertising ID, no crash-reporting uploader, and `telemetry_enabled = false` by default.
- **Accounts:** **None required.** Agam does not require sign-in or a hosted backend.

## Where Agam Stores Data Locally

### Windows
- **Configuration (`config.toml`):** `%APPDATA%\agam\Agam\config\config.toml`
- **SQLite database (history, dictionary, snippets, notes, polish logs, meetings, speakers, stats):** `%LOCALAPPDATA%\agam\Agam\data\agam.db` (plus `-wal` / `-shm` while running)
- **Downloaded local models:** `%LOCALAPPDATA%\agam\Agam\data\models\`
- **Chunked meeting recordings:** `%LOCALAPPDATA%\agam\Agam\data\meetings\`
- **Rolling log files:** `%LOCALAPPDATA%\agam\Agam\data\logs\`
- **Cache:** `%LOCALAPPDATA%\agam\Agam\cache\`
- **Application install (per-user NSIS):** `%LOCALAPPDATA%\Programs\Agam\`

### macOS / Linux
Paths follow standard OS conventions via `directories::ProjectDirs::from("app", "agam", "Agam")`:
- **macOS:** `~/Library/Application Support/app.agam.Agam/` and `~/Library/Caches/app.agam.Agam/`
- **Linux:** `~/.config/agam/`, `~/.local/share/agam/`, and `~/.cache/agam/`

## API Keys & Credentials

API keys (for optional cloud ASR, OpenAI-compatible endpoints, or Google Gemini) are **never** written to `config.toml`, SQLite, or log files. They are stored in your OS credential vault under service name `agam`:
- **Windows:** Windows Credential Manager (`control /name Microsoft.CredentialManager`)
- **macOS:** Keychain Access
- **Linux:** Secret Service (GNOME Keyring / KWallet)

## Network Access

When using built-in rules refinement and local models, Agam makes **zero** outbound network requests during dictation. Network requests occur only when you explicitly:
1. Download a local model from GitHub Releases or Hugging Face (`agam-cli models pull` or Hub Settings -> Engines & Models).
2. Enable a cloud ASR provider (`cloud-openai` / `cloud-deepgram`).
3. Select a remote/local HTTP LLM refiner (`ollama` at `127.0.0.1:11434`, `openai_compat`, or `gemini`).

Audio sent to a third-party cloud provider (including optional `gemini` or `openai_compat` LLM refinement) is sent **only** when you explicitly select that provider and supply an API key; it is governed by that provider's privacy policy.

### Model Download Integrity Policy
- **Default catalog models (`experimental = false`):** All 7 default entries (`silero-vad-v5`, `whisper-tiny-en`, `whisper-tiny`, `whisper-base-en`, `whisper-base`, `whisper-small`, `whisper-turbo`) carry verified upstream SHA-256 digests (`sha256_verified = true`) and are strictly verified before atomic promotion from `.part` to final path.
- **Experimental models (`experimental = true`):** `sherpa-parakeet`, `sherpa-moonshine-base`, `pyannote-segmentation-3.0`, and `wespeaker-resnet34` are quarantined as experimental (`sha256_verified = false`) because immutable upstream digests are not yet pinned.

## Retention Controls, Deletion & Local Audio Format

Audio stored with dictation history respects `[retention]` in `config.toml` (`Forever`, `Days(N)` — default `30` days, or `Never`). You can also delete individual history entries, archive rows, or delete the database directly.

> **Deletion behavior (logical vs. forensic erasure):** Deleting a history row runs `DELETE FROM history WHERE id = ?1`, which triggers `history_ad` to remove the entry from `history_fts` and drops the row's `audio_opus` blob from active tables. SQLite is **not** currently configured with `PRAGMA secure_delete = ON` and Agam does **not** automatically run `VACUUM`, so freed database pages (or SSD flash blocks) may retain old bytes on disk until overwritten. For full removal, delete `agam.db` (and `-wal`/`-shm`) directly.
>
> **Storage note:** The SQLite `history.audio_opus` column currently stores **uncompressed 16-bit mono PCM WAV bytes** (not Opus-compressed audio). Compressed Opus storage remains optional behind the `opus` feature flag.

## Complete Removal (Windows PowerShell)

To remove all Agam application files, local data, and models:

```powershell
# Uninstall via Windows Settings -> Apps -> Installed apps -> Agam (preserves user data by default),
# then optionally delete local configuration, database, models, meetings, cache, and logs:
Remove-Item -Recurse -Force "$env:APPDATA\agam" -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force "$env:LOCALAPPDATA\agam" -ErrorAction SilentlyContinue
Remove-Item -Recurse -Force "$env:LOCALAPPDATA\Programs\Agam" -ErrorAction SilentlyContinue
```

To remove saved API keys, open **Windows Credential Manager -> Windows Credentials -> Generic Credentials** and delete entries associated with service `agam`.
