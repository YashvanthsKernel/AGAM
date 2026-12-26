# Agam Architecture Route Trace & Reliability Audit

- **Base commit**: `9a133ecd3411bfff1049bdeda0e2a704306520e4`
- **Scope**: Read-only trace of hot paths, cancellation, focus/tray/overlay lifecycle, idle timers, storage queries, thread counts, and shutdown.
- **Runtime evidence**: Cross-referenced with live Windows session warnings reported in board `#68`.

---

## 1. End-to-End Route A: Key Down -> Hook -> Arming -> First Captured Audio Sample

```text
OS Keyboard Event (WH_KEYBOARD_LL)
  -> agam-platform/src/os/windows/hotkey.rs::ll_keyboard_proc
     (skips dwExtraInfo == INJECTED_EXTRA_INFO)
  -> HookSharedState.machine (Mutex<HotkeyStateMachine>)
     -> hotkey_parse.rs::{on_modifier_down, on_key_down, tick}
     -> HookSharedState::emit_all (mpsc::Sender::try_send, cap=64)
  -> agam-platform/src/os/windows/hotkey.rs::start_ticker (agam-win-hotkey-tick)
     (40 ms idle poll loop; wakes every 5 ms during hold window -> emits Pressed(PushToTalk))
  -> agam-engine/src/actor.rs::AgamEngine::run (tokio::select! -> hotkey_rx.recv())
  -> AgamEngine::handle_hotkey(HotkeyEvent::Pressed(HotkeyKind::PushToTalk))
  -> AgamEngine::begin_capture(DictationMode::Dictation, false, hold_threshold_ms=150)
     1. platform.context().focused_textbox()  [blocks actor up to 250 ms UIA timeout!]
     2. platform.context().active_context()   [blocks actor AGAIN; spawns 2nd UIA thread for browsers!]
     3. state = Arming; arming.deadline = sleep(150 ms)
  -> (after 150 ms) AgamEngine::complete_arming()
     1. audio_capture.start(device, 16000, pre_roll_ms=300, frame_tx[cap=256])
        -> agam-audio/src/capture.rs::CpalCapture::start
        -> start_cpal_stream()
           - HeapRb::new(input_rate * 4)
           - device.build_input_stream(...) + stream.play()
           - spawns thread "agam-audio-mic"
           - AudioResampler::new(input_rate, 16000, 512)  [rubato sinc_len=128, oversampling=128]
           - PreRollBuffer::from_duration(16000, 300)
     2. maybe_start_stream() [checks caps.streaming && is_available()]
     3. state = Recording
  -> OS Audio Callback -> capture.rs::push_mono_interleaved -> prod.try_push (silent drop on full)
  -> Worker loop drains up to 4096 samples, resamples, pushes to pre_roll & recorded, sleeps 5 ms
  -> frame_tx.try_send(AudioFrame) (silent drop on full)
  -> AgamEngine::handle_audio_frame() -> appends to cap.samples, emits AudioLevel (~30 Hz), runs VAD
```

### Critical Findings on Route A
1. **Double hold-threshold latency (300 ms instead of 150 ms!)**:
   - `HotkeyStateMachine` (`hotkey_parse.rs::tick`) already waits `hold_threshold_ms` (150 ms) before emitting `HotkeyEvent::Pressed(PushToTalk)` for modifier-only chords (`Ctrl+Super`).
   - Then `AgamEngine::handle_hotkey` (`actor.rs`) passes `hold = Duration::from_millis(self.config.hotkeys.hold_threshold_ms)` as `arm_delay` into `begin_capture()`, waiting a **second** 150 ms before calling `complete_arming()`!
   - Net effect: **>= 300 ms** before `audio_capture.start()` is even called (plus WASAPI stream cold open + `rubato` init)!
2. **Pre-roll is dead code / cold open drops opening syllables**:
   - `CpalCapture::start()` opens the microphone *only after* arming completes.
   - `PreRollBuffer` is instantiated inside `start_cpal_stream()` and written on every chunk, **never drained or read anywhere** (`capture.rs`).
   - Speech starting immediately on key down (`immediate_speech.wav`) is clipped during the 300 ms+ arming + WASAPI open window.
3. **Synchronous double UIA call blocks engine actor before arming**:
   - `begin_capture()` calls `focused_textbox()`, which internally calls `query_active_context()` AND spawns a UIA thread (`agam-win-uia`, 250 ms timeout).
   - Immediately afterward, `begin_capture()` calls `active_context()` *a second time*, duplicating Win32 process/title lookup and spawning another UIA browser URL thread!
   - Total worst-case actor stall before arming starts: **500–750 ms**.
4. **Detached UIA thread leak on hung foreground apps**:
   - `context.rs::run_with_timeout()` spawns a fresh OS thread per call and detaches it if `rx.recv_timeout(250 ms)` expires. Repeated presses while an app is hung leak OS threads and COM apartments indefinitely.
5. **Callback & drop-tail risk in `agam-audio/src/capture.rs`**:
   - **Runtime bug confirmed (`#68`)**: `err_fn` treats *every* `cpal::Error` (including transient buffer underrun/overrun xruns) as a fatal disconnect and sets `disconnected = true`, **permanently aborting the capture loop mid-utterance**.
   - `push_mono_interleaved()` calls `prod.try_push()` and silently discards samples on ringbuf overflow with no counter or warning.
   - Worker calls `frame_tx.try_send()` and silently discards frames if the 256-slot channel fills.
6. **40 ms idle polling thread (`agam-win-hotkey-tick`)**:
   - `hotkey.rs::start_ticker()` wakes every **40 ms forever** (25 wakeups/sec) even when `next_deadline()` is `None` (no modifier held). Its `JoinHandle` is also discarded (`let _ = thread::Builder::new()...spawn(...)`).
7. **`set_hold_threshold_ms` wipes state**:
   - `hotkey.rs::set_hold_threshold_ms()` constructs a brand-new `HotkeyStateMachine` and swaps it in, silently dropping all registered bindings and `cancel_swallow`.
8. **Hotkey callback channel drop risk**:
   - `HookSharedState::emit_all()` uses `try_send` on cap-64 channel; logs warning and drops event if full (safe against blocking the Windows LL hook, though `Mutex` lock on `machine` and `subscribers` runs inside `ll_keyboard_proc`).

---

## 2. End-to-End Route B: Key Release -> Drain -> Resample -> ASR -> Text -> LLM -> Focus/Clipboard/Paste -> History

```text
Key Release (WH_KEYBOARD_LL)
  -> hotkey_parse.rs::on_modifier_up / on_key_up -> HotkeyEvent::Released(PushToTalk)
  -> actor.rs::handle_hotkey -> finalize_capture()
     1. state = Finalizing
     2. Drain remaining cap.frame_rx via try_recv()
     3. stream.stop()
        -> sets stop_flag=true, drops cpal::Stream, joins "agam-audio-mic"
        -> worker loops 4x drain_and_process (max 16,384 samples) + resampler.flush()
        -> returns `recorded: Vec<f32>`
     4. Replaces cap.samples with stream_samples (duplicates RAM for whole utterance!)
     5. Cancels active streaming session (if any)
     6. Loads dictionary from Store:
        - list_dictionary(false)   [returns BOTH dictionary AND snippets]
        - list_dictionary(true)    [returns snippets AGAIN -> duplicated!]
     7. state = Transcribing
        -> asr_registry.transcribe_with_routing(...)
           - If primary fails or unavailable -> fallback (both UnavailableSpeechEngine by default -> #68!)
     8. state = PostProcessing
        -> agam-text/src/lib.rs::DefaultTextProcessor::process(...)
        -> sequentially calls store.increment_dictionary_used(phrase) for each hit
     9. complete_dictation():
        - state = Refining
        - run_refine_with_guardrail() [timeout config.llm.timeout_ms = 2500 ms; ±40% length check]
        - state = Inserting
        - if !textbox.is_editable -> inserter.insert(ClipboardOnly)
        - else -> inserter.insert(Auto)
          -> agam-platform/src/os/windows/inserter.rs::WindowsInserter::insert_via_clipboard()
             - detect_terminal_active() -> calls query_active_context() (spawns UIA thread if browser!)
             - clipboard::snapshot_clipboard() [reads up to 64 MiB PER format, no total cap!]
             - clipboard::set_unicode_text(text) [OpenClipboard retry: 10x12 ms = up to 120 ms]
             - SendInput(Ctrl+V or Shift+Insert) with INJECTED_EXTRA_INFO
             - thread::sleep(150 ms) [blocks Tokio worker thread!]
             - clipboard::restore_snapshot(&snap) [blindly overwrites newer clipboard content!]
             - On error -> fallback to insert_via_unicode_typing() (chunks of 64 events)
        - if retention.should_persist():
          - encode_wav(&samples, sample_rate) [UNCOMPRESSED PCM16 WAV stored in `audio_opus` column!]
          - store.insert_history(record) [transaction: INSERT history + FTS5 trigger + UPSERT stats_daily]
        - Optional PendingEditCheck scheduled (post_insert_check_delay = 2 s in apps/agam/src/main.rs)
        - emit Final, Inserted, state = Saved -> Idle
```

### Critical Findings on Route B
1. **Drop-tail risk in final ringbuf drain (`capture.rs`)**:
   - At stop, `for _ in 0..4 { drain_and_process(...); }` caps drain at `4 × 4096 = 16,384` samples (~341 ms at 48 kHz). If the worker stalled longer (up to the 4 s ringbuf capacity), trailing speech (`final_syllable.wav`) is silently truncated.
   - `resampler.flush()` output is appended to `recorded` (good for batch path) but never emitted on `frame_tx`.
   - `AudioResampler::flush()` truncates output to `ceil(orig_len * out_rate / in_rate)` (`resample.rs`), which is clean, though `rubato` group delay samples from the sinc filter can still remain inside filter history after zero-padding only up to `input_frames_next()` (requires verification with `final_syllable.wav`!).
2. **Duplicate utterance RAM buffer (`actor.rs` + `capture.rs`)**:
   - `cap.samples` collects every frame from `frame_rx`, *and* `CpalCaptureStream`'s worker collects every frame into `recorded`. On a 5-minute passage (`passage_5m.wav`), that holds ~38 MB of duplicate f32 PCM before WAV encoding adds another ~9.6 MB.
3. **Duplicate snippet entries loaded on every dictation (`actor.rs`)**:
   - `list_dictionary(false)` (`worker.rs`) has **no** `WHERE is_snippet = 0` filter, so it returns all dictionary entries AND all snippets. `finalize_capture()` then calls `list_dictionary(true)` and appends snippets a second time.
4. **Wrong-window paste race (`inserter.rs` + `actor.rs`)**:
   - `actor.rs` records `AppContext` at key-down (`begin_capture`), never records the foreground `HWND`, and never verifies before `SendInput` that the foreground window is still the original target!
   - If the user clicks another window while ASR/LLM runs, Agam pastes dictated text into the wrong window.
5. **Clipboard overwrite race & unbounded snapshot (`clipboard.rs` + `inserter.rs`)**:
   - `restore_snapshot()` blindly calls `EmptyClipboard()` + restores old bytes after a fixed `150 ms` sleep, without checking `GetClipboardSequenceNumber()`. If the user copies something during that 150 ms window, Agam destroys it.
   - `snapshot_clipboard()` caps each format at 64 MiB with no total cap across formats.
   - `PASTE_RESTORE_DELAY` (150 ms) is executed via blocking `thread::sleep()` inside the Tokio engine actor task (stalls the actor and potentially a Tokio worker).
   - `OpenClipboard(Some(HWND::default()))` uses NULL owner HWND; best practice is a valid message-only HWND or careful sequence check.
   - Slow target apps (Electron, Word) may read the clipboard *after* 150 ms and paste the restored stale content instead of the dictation.
6. **Default ASR backend unavailable (`#68`)**:
   - `apps/agam/src/main.rs` and `apps/agam-cli/src/main.rs` call `default_asr_registry()`, which only registers `UnavailableSpeechEngine` placeholders unless `cloud.enabled` is true.
   - Neither `asr-sherpa` nor `asr-whisper` feature is enabled in `apps/agam/Cargo.toml` or `apps/agam-cli/Cargo.toml`.
   - `config.asr.default` defaults to `"sherpa-parakeet"` and `fallback` to `"whisper-turbo"`, so out-of-the-box dictation logs a fallback warning and fails unless cloud credentials are configured.
7. **Uncompressed WAV stored in `history.audio_opus` column**:
   - `complete_dictation()` and `complete_scratchpad()` call `agam_audio::encode_wav()` (16-bit PCM = 32 KB/s). A 30 s note stores ~960 KB in SQLite; a 5 min passage stores ~9.6 MB BLOB. (`opus` feature is disabled by default.)
8. **Sequential N+1 dictionary updates**:
   - `finalize_capture()` awaits `increment_dictionary_used()` one row at a time over the store channel.
9. **LLM blocking / fallback**:
   - `run_refine_with_guardrail()` wraps `refiner.refine()` in `tokio::time::timeout(config.llm.timeout_ms)` (2500 ms default) and enforces ±40% length deviation. Wait: `complete_polish` and `complete_command` also timeout at `llm.timeout_ms`.

---

## 3. Cancellation Paths

| Stage | Trigger | Code Path | Risk / Finding |
|---|---|---|---|
| **Mid-Arming** | `Escape`, `StopCapture`, `Cancel`, PTT release before hold | `actor.rs::handle_hotkey` / `handle_command` -> `cancel_active_capture()` -> `arming = None` -> `Cancelled` -> `Idle` | Clean; no audio stream opened yet. |
| **Mid-Recording** | `Escape`, `Cancel`, `Pause` | `cancel_active_capture()` -> `stream.stop()` (joins audio thread) + `session.cancel()` | **Slow join risk**: `stream.stop()` runs synchronously on actor task, waits for worker's 4x drain + `resampler.flush()` + up to 5 ms sleep, discarding all returned samples! |
| **Mid-Transcribe** | `Escape` / `Cancel` | `actor.rs::finalize_capture()` awaits `transcribe_with_routing()` **inline** on the actor loop! | **Uninterruptible**: `Cancel` command sits queued in `cmd_rx` until ASR finishes (could be many seconds on CPU Whisper/Parakeet or up to 60 s HTTP timeout on cloud ASR!). |
| **Mid-Refine** | `Escape` / `Cancel` | `actor.rs::complete_dictation()` awaits `run_refine_with_guardrail()` **inline** on the actor loop! | **Uninterruptible**: `Cancel` cannot abort an in-flight LLM request; waits up to `llm.timeout_ms` (2500 ms), and still runs `inserter.insert()` afterwards! |
| **Escape swallow** | Global `Escape` while active | `hotkey.rs::set_cancel_active(bool)` | Method exists on `WindowsHotkeyService`, **never called by `AgamEngine` or `UiApp`**! (`cancel_swallow` stays `false` forever.) |

---

## 4. Focus, Tray, Overlay, Idle Timers & Shutdown

### Idle Wakeups & Polling Timers Inventory (Pure Idle!)
| Component | File & Symbol | Period | Wakeups / sec | Work Performed at Idle |
|---|---|---|---|---|
| **UI Poll Timer** | `crates/agam-ui/src/lib.rs::UiApp::run` (`poll_timer`) | `50 ms` | **20 Hz** | Calls `tray.set_dictating()`, `tray.set_paused()`, `tray.set_active_asr()` (7 items), `tray.set_active_llm()` (5 items), `tray.set_visual_state()` (`set_tooltip` -> `Shell_NotifyIcon(NIM_MODIFY)`) **UNCONDITIONALLY even when unchanged!** (~300 Win32 IPC calls/sec at pure idle!) |
| **Hotkey Ticker Thread** | `crates/agam-platform/src/os/windows/hotkey.rs::start_ticker` | `40 ms` | **25 Hz** | Locks `Mutex<HotkeyStateMachine>`, sees `next_deadline() == None`, sleeps 40 ms again. |
| **Meeting Poll Tick** | `crates/agam-engine/src/actor.rs::AgamEngine::run` (`meeting_tick`) | `10 s` | `0.1 Hz` | Calls `active_mic_apps()` (COM `MMDeviceEnumerator` + `IAudioSessionManager2` + session enum + `OpenProcess`). |
| **Maintenance Tick** | `crates/agam-engine/src/actor.rs::AgamEngine::run` (`maintenance_tick`) | `60 s` | `0.017 Hz` | Runs `UPDATE history SET audio_opus = NULL WHERE audio_opus IS NOT NULL AND created_at < ?1` (no partial index!) + `unload_idle()`. |
| **Audio Worker (active only)** | `crates/agam-audio/src/capture.rs::start_cpal_stream` | `5 ms` | `200 Hz` (recording) | Polls `ringbuf` with `thread::sleep(5 ms)` instead of event/condvar notification. |

> **Combined pure-idle wakeups**: **~45 timer wakeups/sec** plus **~300 Win32 Shell/Menu IPC calls/sec** with zero user activity!

### Overlay & Focus Safety
- `crates/agam-ui/src/overlay_pos.rs::position_and_configure_overlay`:
  - Applies `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, clears `WS_EX_APPWINDOW`, sets `HWND_TOPMOST` with `SWP_NOACTIVATE`.
  - Uses `EnumWindows` matching `pid` + window title `"Agam Overlay"`.
  - Retried once via `Timer::single_shot(150 ms)` in `agam-ui/src/lib.rs` (works around winit secondary window mapping quirk).
- `crates/agam-ui/ui/overlay.slint`:
  - Idle state renders minimal whisper bar (`76x14px`); no continuous animations running while idle (`animate height` only triggers when `wave-bars` updates during `is-listening`).
  - However, `poll_timer` continues firing at 50 ms even when overlay is idle and Hub is closed (tray-only!).
- `crates/agam-ui/src/tray.rs`:
  - `set_visual_state()` checks `state != self.current_visual` before replacing the icon, **but calls `self.tray.set_tooltip(Some(tooltip))` unconditionally every call**.
  - `set_dictating()`, `set_paused()`, `set_active_asr()`, `set_active_llm()` call Win32 `set_text` / `set_checked` unconditionally on every tick.

### Sound Player
- `crates/agam-ui/src/sounds.rs::SoundPlayer::new`:
  - Spawns thread `agam-sound-cues` and eagerly opens the default audio output sink (`rodio::DeviceSinkBuilder::open_default_sink()`) at startup even when `sound_cues = false` or idle. Keeps an active WASAPI render session alive.

### Shutdown Sequence
- `apps/agam/src/main.rs`:
  1. Tray `Quit` sends `EngineCommand::Shutdown` asynchronously and calls `slint::quit_event_loop()`.
  2. `main()` calls `engine_handle.send(Shutdown)` again and waits up to 3 s for `engine_task`.
  3. `AgamEngine::run` cancels active capture, stops active meeting (calls `finalize_meeting`, which could exceed 3 s if transcribing!), and exits.
  4. `Store` worker drains remaining commands and calls `conn.close()`.
  5. **Gap**: `WindowsHotkeyService::stop_hook_thread()` sends to `ticker_stop` but cannot join `agam-win-hotkey-tick` (handle discarded). `SoundPlayer` sender drops when `UiApp` drops, terminating `agam-sound-cues` (also unjoined).

---

## 5. SQLite Query Plan & Storage Hotspots (`crates/agam-store`)

Schema (`migrations/V1__init.sql`):
- Indexes present: `idx_history_created_at(created_at DESC)`, `idx_history_archived(archived)`, `idx_polish_created_at(created_at DESC)`, `idx_meeting_segments_meeting_start(meeting_id, start_ms)`.
- **Hotspot 1 (`worker.rs::stats_totals`)**:
  ```sql
  WHERE strftime('%Y-%m-%d', created_at / 1000, 'unixepoch') >= ?1
    AND strftime('%Y-%m-%d', created_at / 1000, 'unixepoch') <= ?2
  ```
  Wrapping `created_at` in `strftime()` defeats `idx_history_created_at`, forcing a **full table scan** on every Home refresh! Should convert `from_day`/`to_day` to UTC epoch millisecond bounds (`created_at >= ?1 AND created_at < ?2`).
- **Hotspot 2 (`worker.rs::prune_audio_blobs`)**:
  ```sql
  UPDATE history SET audio_opus = NULL WHERE audio_opus IS NOT NULL AND created_at < ?1
  ```
  No partial index (`CREATE INDEX idx_history_audio_created ON history(created_at) WHERE audio_opus IS NOT NULL`), causing a full scan every 60 s maintenance tick.
- **Hotspot 3 (`worker.rs::list_history`)**:
  - Executes two queries (`SELECT COUNT(*)` + `SELECT ... LIMIT ? OFFSET ?`) on every refresh/search.
  - Default Home query filters `WHERE archived = 0 ORDER BY created_at DESC LIMIT 200`, which would benefit from composite index `idx_history_archived_created(archived, created_at DESC)` instead of single-column `idx_history_archived`.
- **Hotspot 4 (`worker.rs::list_dictionary`)**:
  - `list_dictionary(false)` returns both dictionary entries and snippets (missing `WHERE is_snippet = 0` or distinct enum/flag).
- **Hotspot 5 (BLOb bloat)**:
  - Stores uncompressed PCM16 WAV bytes inside `audio_opus`.

---

## 6. Thread Count Defaults Summary

| Source | Thread(s) Spawned | Notes |
|---|---|---|
| `apps/agam/src/main.rs` | Tokio `multi_thread()` = **all logical CPU cores** | Oversized for I/O-light desktop shell; consider `.worker_threads(2)` or `4` (or `current_thread` + blocking pool). |
| `agam-platform/.../hotkey.rs` | 2 (`agam-win-hotkey`, `agam-win-hotkey-tick`) | Ticker polls every 40 ms continuously even when idle. |
| `agam-platform/.../context.rs` | 1+ ephemeral (`agam-win-uia`) per call | Detached on 250 ms timeout -> potential unbounded leak. |
| `agam-store/src/lib.rs` | 1 (`agam-store-writer`) | Clean single-writer actor. |
| `agam-ui/src/sounds.rs` | 1 (`agam-sound-cues`) | Holds default audio output device open eagerly. |
| `agam-audio/src/capture.rs` | 1 (`agam-audio-mic`) while recording | 5 ms sleep loop; spawns on demand. |
| `agam-asr/src/{whisper,sherpa}.rs` | Backend defaults (not pinned) | No `n_threads` / `num_threads` cap configured. |

---

## 7. Prioritized Phase 2 Fix Plan (Within `profiler` Ownership)

1. **`crates/agam-audio/src/capture.rs`**:
   - Separate transient buffer underrun/overrun xruns (`err_fn`) from hard disconnects (`#68`); add atomic `xrun_count` and `dropped_samples` counters.
   - Replace hardcoded `for _ in 0..4` final drain loop with full ringbuf drain + drain-empty guarantee so trailing syllables (`final_syllable.wav`) are never truncated.
   - Avoid polling if practical (reduce wasted wakeups / clean exit) and eliminate unused `PreRollBuffer` waste or expose ringbuf pre-roll cleanly.
2. **`crates/agam-platform/src/os/windows/`**:
   - `hotkey.rs`: Replace 40 ms continuous idle poll with condvar/channel wake triggered only when a pending modifier hold exists (0 wakeups/sec at idle!); fix `set_hold_threshold_ms` to preserve bindings & `cancel_swallow`; store & join ticker thread handle.
   - `context.rs`: Replace per-call detached OS thread (`run_with_timeout`) with a single reusable bounded UIA worker thread (eliminates thread leak!).
   - `inserter.rs` + `clipboard.rs`: Verify target foreground `HWND` before pasting (prevent wrong-window paste!); compare `GetClipboardSequenceNumber()` before restoring clipboard (prevent clipboard overwrite race!); cap total snapshot memory across formats (e.g. 16 MiB total, skip huge non-text blobs).
3. **`crates/agam-engine/src/actor.rs`**:
   - Fix double `hold_threshold_ms` wait for modifier-only push-to-talk (pass `Duration::ZERO` arm delay when hotkey machine already enforced hold).
   - Eliminate redundant second `active_context()` call in `begin_capture()`; record foreground `HWND`.
   - Avoid duplicating full utterance samples in `cap.samples` when `stream_samples` is authoritative.
   - Fix duplicate snippet loading (`list_dictionary(false)` already returns all rows).
   - Enable `cancel_swallow` while active (via trait or method) and make in-flight transcribe/refine cancellable (`tokio::select!` with `cmd_rx` Cancel/Shutdown).
   - Clear user-facing error/recovery when no ASR model/cloud key is installed (`#68`).
4. **`crates/agam-store/`**:
   - Rewrite `stats_totals()` WHERE clause to use integer epoch ms range instead of `strftime()` so `idx_history_created_at` is used!
   - Add migration V2 (or safe `CREATE INDEX IF NOT EXISTS`) for `idx_history_archived_created(archived, created_at DESC)` and partial `idx_history_audio_created(created_at) WHERE audio_opus IS NOT NULL`.
   - Add `list_history_count` fast path / verify 10k-row `EXPLAIN QUERY PLAN`.
5. **`apps/agam-cli/src/main.rs`**:
   - Enhance `agam-cli bench` with `--json` output, replay latency (p50/p95/p99), WER (`reference_text` alias), 100-cycle lifecycle/leak harness, and 10k-history SQLite FTS/stats query benchmark so `scripts/bench-agam.ps1` produces complete `baseline_before.json` and `baseline_after.json`!
6. **Flagged for `ui-shell` / `apps/agam` owner (outside `profiler` ownership)**:
   - `crates/agam-ui/src/lib.rs` + `tray.rs`: Stop calling `set_text`/`set_checked`/`set_tooltip` every 50 ms when unchanged; only animate/tick at 50 ms while `is_active`, and use an event-driven tray menu wake (or slow 250–500 ms check) when idle.
   - `crates/agam-ui/src/sounds.rs`: Lazy-open `rodio` sink on first play (or when `sound_cues` is enabled).
   - `apps/agam/src/main.rs`: Bound Tokio `worker_threads` (e.g. 2–4 instead of all cores).
