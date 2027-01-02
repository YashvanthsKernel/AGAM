use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use agam_core::{AgamError, Result};
use tokio::sync::{broadcast, mpsc};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
    VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR,
    VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB,
    VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, MSG,
    PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_USER,
};

use crate::hotkey_parse::{
    DEFAULT_DOUBLE_TAP_WINDOW_MS, DEFAULT_HOLD_THRESHOLD_MS, HotkeyStateMachine, KeyCode, Modifiers,
};
use crate::os::windows::INJECTED_EXTRA_INFO;
use crate::{HotkeyBinding, HotkeyEvent, HotkeyService, KeyStateEvent};

/// Standard unassigned VK code used to suppress the Windows Start menu when `Win` is released
/// after participating in a chord.
const VK_START_SUPPRESS: u16 = 0xE8;

/// Internal message posted to the hook thread to ensure timely hold-threshold ticking.
const WM_AGAM_TICK: u32 = WM_USER + 42;

#[derive(Default)]
struct TickerWakeState {
    stop: bool,
    generation: u64,
}

struct HookSharedState {
    machine: Mutex<HotkeyStateMachine>,
    subscribers: Mutex<Vec<mpsc::Sender<HotkeyEvent>>>,
    key_state_tx: broadcast::Sender<KeyStateEvent>,
    ticker_lock: Mutex<TickerWakeState>,
    ticker_cv: Condvar,
    last_lctrl_down: Mutex<Option<(u32, Instant)>>,
}

impl HookSharedState {
    fn wake_ticker(&self) {
        let mut st = match self.ticker_lock.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        st.generation = st.generation.wrapping_add(1);
        self.ticker_cv.notify_all();
    }

    fn emit_key_state(&self, vk: VIRTUAL_KEY, pressed: bool) {
        // Zero allocation / zero work when nobody is observing physical keycaps (e.g. outside Step 4).
        if self.key_state_tx.receiver_count() == 0 {
            return;
        }
        if let Some(label) = vk_to_keycap_label(vk) {
            let _ = self.key_state_tx.send(KeyStateEvent {
                key_label: label,
                pressed,
                vk_code: Some(vk.0 as u32),
            });
        }
    }

    fn emit_all(&self, events: Vec<HotkeyEvent>) {
        if events.is_empty() {
            return;
        }
        let mut subs = match self.subscribers.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        for ev in events {
            subs.retain(|tx| match tx.try_send(ev) {
                Ok(()) => true,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    tracing::warn!("hotkey subscriber channel full; dropping event {:?}", ev);
                    true
                }
                Err(mpsc::error::TrySendError::Closed(_)) => false,
            });
        }
    }
}

static HOOK_STATE: OnceLock<Arc<HookSharedState>> = OnceLock::new();

struct HookThreadHandle {
    thread_id: u32,
    join: Option<JoinHandle<()>>,
}

/// Global Windows hotkey service using a `WH_KEYBOARD_LL` low-level keyboard hook on a
/// dedicated Win32 message-loop thread.
pub struct WindowsHotkeyService {
    shared: Arc<HookSharedState>,
    hook_thread: Mutex<Option<HookThreadHandle>>,
    ticker_join: Mutex<Option<JoinHandle<()>>>,
}

impl WindowsHotkeyService {
    pub fn new() -> Result<Self> {
        let shared = HOOK_STATE
            .get_or_init(|| {
                let (key_state_tx, _) = broadcast::channel(64);
                Arc::new(HookSharedState {
                    machine: Mutex::new(HotkeyStateMachine::new(
                        Duration::from_millis(DEFAULT_HOLD_THRESHOLD_MS),
                        Duration::from_millis(DEFAULT_DOUBLE_TAP_WINDOW_MS),
                    )),
                    subscribers: Mutex::new(Vec::new()),
                    key_state_tx,
                    ticker_lock: Mutex::new(TickerWakeState::default()),
                    ticker_cv: Condvar::new(),
                    last_lctrl_down: Mutex::new(None),
                })
            })
            .clone();

        Ok(Self {
            shared,
            hook_thread: Mutex::new(None),
            ticker_join: Mutex::new(None),
        })
    }

    /// Control whether `Escape` is swallowed globally (enable only while dictation is active).
    pub fn set_cancel_active(&self, active: bool) {
        if let Ok(mut sm) = self.shared.machine.lock() {
            sm.set_cancel_swallow(active);
        }
    }

    /// Override hold threshold (in ms) used for modifier-only push-to-talk chords
    /// without wiping registered bindings or `cancel_swallow`.
    pub fn set_hold_threshold_ms(&self, hold_threshold_ms: u64) {
        if let Ok(mut sm) = self.shared.machine.lock() {
            sm.set_hold_threshold(Duration::from_millis(hold_threshold_ms.max(50)));
        }
        self.shared.wake_ticker();
    }

    /// Clear transient stuck modifier/hold/cancel state and cleanly rehook `WH_KEYBOARD_LL`
    /// if the hook thread is currently running (e.g., after sleep/resume or session unlock).
    pub fn reset_and_rearm(&self) -> Result<()> {
        let has_bindings = {
            let mut sm = match self.shared.machine.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            sm.reset_transient_state();
            // Always re-arm if a hook thread is already active.
            true
        };
        self.shared.wake_ticker();

        let was_running = self
            .hook_thread
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
        if was_running && has_bindings {
            self.stop_hook_thread();
            self.ensure_hook_running()?;
            tracing::info!("Windows WH_KEYBOARD_LL hook reset and re-armed");
        }
        Ok(())
    }

    fn ensure_hook_running(&self) -> Result<()> {
        let mut guard = self
            .hook_thread
            .lock()
            .map_err(|_| AgamError::Platform("hotkey lock poisoned".into()))?;
        if guard.is_some() {
            return Ok(());
        }

        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u32>>();
        let join = thread::Builder::new()
            .name("agam-win-hotkey".into())
            .spawn(move || run_hook_loop(ready_tx))
            .map_err(|e| AgamError::Platform(format!("failed to spawn hotkey thread: {e}")))?;

        match ready_rx.recv() {
            Ok(Ok(thread_id)) => {
                *guard = Some(HookThreadHandle {
                    thread_id,
                    join: Some(join),
                });
                drop(guard);
                self.start_ticker(thread_id);
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = join.join();
                Err(e)
            }
            Err(e) => {
                let _ = join.join();
                Err(AgamError::Platform(format!(
                    "hotkey thread exited before ready: {e}"
                )))
            }
        }
    }

    fn start_ticker(&self, hook_thread_id: u32) {
        let mut join_guard = match self.ticker_join.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if join_guard.is_some() {
            return;
        }
        {
            let mut st = match self.shared.ticker_lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            st.stop = false;
        }
        let shared = self.shared.clone();
        if let Ok(join) = thread::Builder::new()
            .name("agam-win-hotkey-tick".into())
            .spawn(move || {
                let mut seen_gen = 0u64;
                loop {
                    let deadline = {
                        let sm = match shared.machine.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        sm.next_deadline()
                    };

                    let mut st = match shared.ticker_lock.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    if st.stop {
                        break;
                    }
                    match deadline {
                        None => {
                            // Zero idle CPU wakeups: sleep until a modifier hold sets a deadline or stops.
                            while !st.stop && st.generation == seen_gen {
                                st = match shared.ticker_cv.wait(st) {
                                    Ok(g) => g,
                                    Err(p) => p.into_inner(),
                                };
                            }
                            seen_gen = st.generation;
                            if st.stop {
                                break;
                            }
                            continue;
                        }
                        Some(dl) => {
                            let wait = dl.saturating_duration_since(Instant::now());
                            if !wait.is_zero() {
                                let (next_st, _) = match shared.ticker_cv.wait_timeout(st, wait) {
                                    Ok(res) => res,
                                    Err(p) => p.into_inner(),
                                };
                                st = next_st;
                                seen_gen = st.generation;
                                if st.stop {
                                    break;
                                }
                            }
                            drop(st);
                        }
                    }

                    let events = {
                        let mut sm = match shared.machine.lock() {
                            Ok(g) => g,
                            Err(p) => p.into_inner(),
                        };
                        sm.tick(Instant::now())
                    };
                    if !events.is_empty() {
                        shared.emit_all(events);
                        unsafe {
                            let _ = PostThreadMessageW(
                                hook_thread_id,
                                WM_AGAM_TICK,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            })
        {
            *join_guard = Some(join);
        }
    }

    fn stop_hook_thread(&self) {
        {
            let mut st = match self.shared.ticker_lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            st.stop = true;
            st.generation = st.generation.wrapping_add(1);
            self.shared.ticker_cv.notify_all();
        }
        if let Ok(mut join_guard) = self.ticker_join.lock()
            && let Some(join) = join_guard.take()
        {
            let _ = join.join();
        }
        if let Ok(mut guard) = self.hook_thread.lock()
            && let Some(mut handle) = guard.take()
        {
            unsafe {
                let _ = PostThreadMessageW(handle.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            }
            if let Some(join) = handle.join.take() {
                let _ = join.join();
            }
        }
    }
}

impl Drop for WindowsHotkeyService {
    fn drop(&mut self) {
        self.stop_hook_thread();
    }
}

impl HotkeyService for WindowsHotkeyService {
    fn register(&self, bindings: &[HotkeyBinding]) -> Result<()> {
        {
            let mut sm = self
                .shared
                .machine
                .lock()
                .map_err(|_| AgamError::Platform("hotkey lock poisoned".into()))?;
            sm.set_bindings(bindings)?;
        }
        self.ensure_hook_running()
    }

    fn unregister_all(&self) -> Result<()> {
        {
            let mut sm = self
                .shared
                .machine
                .lock()
                .map_err(|_| AgamError::Platform("hotkey lock poisoned".into()))?;
            sm.clear_bindings();
        }
        self.stop_hook_thread();
        Ok(())
    }

    fn subscribe(&self) -> mpsc::Receiver<HotkeyEvent> {
        let (tx, rx) = mpsc::channel(64);
        let mut subs = match self.shared.subscribers.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        subs.push(tx);
        rx
    }

    fn set_cancel_active(&self, active: bool) {
        WindowsHotkeyService::set_cancel_active(self, active);
    }

    fn hold_already_enforced(&self) -> bool {
        true
    }

    fn set_hold_threshold_ms(&self, hold_threshold_ms: u64) {
        WindowsHotkeyService::set_hold_threshold_ms(self, hold_threshold_ms);
    }

    fn subscribe_key_states(&self) -> Option<broadcast::Receiver<KeyStateEvent>> {
        Some(self.shared.key_state_tx.subscribe())
    }
}

fn run_hook_loop(ready_tx: std::sync::mpsc::Sender<Result<u32>>) {
    unsafe {
        let tid = GetCurrentThreadId();
        let hmod = match GetModuleHandleW(None) {
            Ok(m) => m,
            Err(e) => {
                let _ = ready_tx.send(Err(AgamError::Platform(format!(
                    "GetModuleHandleW failed: {e}"
                ))));
                return;
            }
        };

        let hook: HHOOK =
            match SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), Some(hmod.into()), 0) {
                Ok(h) => h,
                Err(e) => {
                    let _ = ready_tx.send(Err(AgamError::Platform(format!(
                        "SetWindowsHookExW(WH_KEYBOARD_LL) failed: {e}"
                    ))));
                    return;
                }
            };

        let _ = ready_tx.send(Ok(tid));
        tracing::info!("Windows WH_KEYBOARD_LL hook active on thread {}", tid);

        let mut msg = MSG::default();
        loop {
            let ret = GetMessageW(&mut msg, Some(HWND::default()), 0, 0);
            if ret.0 <= 0 {
                break;
            }
            if msg.message == WM_AGAM_TICK {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnhookWindowsHookEx(hook);
        tracing::info!("Windows WH_KEYBOARD_LL hook removed");
    }
}

unsafe extern "system" fn ll_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 && l_param.0 != 0 {
        let kb = unsafe { &*(l_param.0 as *const KBDLLHOOKSTRUCT) };

        // Ignore synthetic keystrokes injected by Agam itself (paste, typing, dummy VK 0xE8).
        if kb.dwExtraInfo == INJECTED_EXTRA_INFO {
            return unsafe { CallNextHookEx(None, n_code, w_param, l_param) };
        }

        let msg = w_param.0 as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;

        if (is_down || is_up)
            && let Some(shared) = HOOK_STATE.get()
        {
            let now = Instant::now();
            let vk = VIRTUAL_KEY(kb.vkCode as u16);

            // Track VK_LCONTROL down timestamps so synthetic Ctrl injected right before VK_RMENU
            // (AltGr on Indian English / International layouts) can be stripped cleanly.
            if vk == VK_LCONTROL
                && is_down
                && let Ok(mut lc) = shared.last_lctrl_down.lock()
            {
                *lc = Some((kb.time, now));
            }
            let is_altgr = is_down
                && vk == VK_RMENU
                && (kb.flags.0 & LLKHF_EXTENDED.0 != 0)
                && shared
                    .last_lctrl_down
                    .lock()
                    .ok()
                    .and_then(|mut g| g.take())
                    .is_some_and(|(t_ms, inst)| {
                        kb.time.wrapping_sub(t_ms) <= 15
                            || now.duration_since(inst) <= Duration::from_millis(15)
                    });

            let (decision, has_pending) = {
                let mut sm = match shared.machine.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if is_altgr {
                    sm.strip_synthetic_ctrl_for_altgr();
                }
                let dec = if let Some(mod_flag) = vk_to_modifier(vk) {
                    if is_down {
                        sm.on_modifier_down(mod_flag, now)
                    } else {
                        sm.on_modifier_up(mod_flag, now)
                    }
                } else if let Some(key) = vk_to_keycode(vk) {
                    if is_down {
                        sm.on_key_down(key, now)
                    } else {
                        sm.on_key_up(key, now)
                    }
                } else {
                    Default::default()
                };
                let pending = sm.next_deadline().is_some();
                (dec, pending)
            };

            if !is_altgr || vk != VK_LCONTROL {
                shared.emit_key_state(vk, is_down);
            }

            if has_pending {
                shared.wake_ticker();
            }

            if decision.suppress_start_menu {
                inject_start_menu_suppress();
            }

            if !decision.events.is_empty() {
                shared.emit_all(decision.events);
            }

            if decision.swallow {
                return LRESULT(1);
            }
        }
    }

    unsafe { CallNextHookEx(None, n_code, w_param, l_param) }
}

/// Inject a dummy unassigned key-up (`VK 0xE8`) with our `INJECTED_EXTRA_INFO` marker so
/// Windows does not open the Start menu when `Win` is released after a hotkey chord.
fn inject_start_menu_suppress() {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(VK_START_SUPPRESS),
                wScan: 0,
                dwFlags: KEYEVENTF_KEYUP | KEYBD_EVENT_FLAGS(0),
                time: 0,
                dwExtraInfo: INJECTED_EXTRA_INFO,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

pub(crate) fn vk_to_modifier(vk: VIRTUAL_KEY) -> Option<Modifiers> {
    match vk {
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => Some(Modifiers::CTRL),
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => Some(Modifiers::SHIFT),
        VK_LMENU | VK_RMENU | VK_MENU => Some(Modifiers::ALT),
        VK_LWIN | VK_RWIN => Some(Modifiers::SUPER),
        _ => None,
    }
}

pub(crate) fn vk_to_keycode(vk: VIRTUAL_KEY) -> Option<KeyCode> {
    match vk {
        VK_ESCAPE => Some(KeyCode::Escape),
        VK_SPACE => Some(KeyCode::Space),
        VK_RETURN => Some(KeyCode::Enter),
        VK_TAB => Some(KeyCode::Tab),
        VK_BACK => Some(KeyCode::Backspace),
        VK_DELETE => Some(KeyCode::Delete),
        VK_INSERT => Some(KeyCode::Insert),
        VK_HOME => Some(KeyCode::Home),
        VK_END => Some(KeyCode::End),
        VK_PRIOR => Some(KeyCode::PageUp),
        VK_NEXT => Some(KeyCode::PageDown),
        VK_UP => Some(KeyCode::Up),
        VK_DOWN => Some(KeyCode::Down),
        VK_LEFT => Some(KeyCode::Left),
        VK_RIGHT => Some(KeyCode::Right),
        VK_CAPITAL => Some(KeyCode::CapsLock),
        v if (0x41..=0x5A).contains(&v.0) => Some(KeyCode::Char((v.0 as u8) as char)),
        v if (0x30..=0x39).contains(&v.0) => Some(KeyCode::Char((v.0 as u8) as char)),
        v if (0x70..=0x87).contains(&v.0) => Some(KeyCode::Function((v.0 - 0x70 + 1) as u8)),
        _ => None,
    }
}

/// Map a Win32 virtual key to the canonical display label used by Agam keycaps.
pub(crate) fn vk_to_keycap_label(vk: VIRTUAL_KEY) -> Option<String> {
    match vk {
        VK_LCONTROL | VK_RCONTROL | VK_CONTROL => Some("Ctrl".to_string()),
        VK_LSHIFT | VK_RSHIFT | VK_SHIFT => Some("Shift".to_string()),
        VK_LMENU | VK_RMENU | VK_MENU => Some("Alt".to_string()),
        VK_LWIN | VK_RWIN => Some("Win".to_string()),
        VK_CAPITAL => Some("Caps Lock".to_string()),
        VK_ESCAPE => Some("Esc".to_string()),
        VK_SPACE => Some("Space".to_string()),
        VK_RETURN => Some("Enter".to_string()),
        VK_TAB => Some("Tab".to_string()),
        VK_BACK => Some("Backspace".to_string()),
        VK_DELETE => Some("Delete".to_string()),
        VK_INSERT => Some("Insert".to_string()),
        VK_HOME => Some("Home".to_string()),
        VK_END => Some("End".to_string()),
        VK_PRIOR => Some("PageUp".to_string()),
        VK_NEXT => Some("PageDown".to_string()),
        VK_UP => Some("Up".to_string()),
        VK_DOWN => Some("Down".to_string()),
        VK_LEFT => Some("Left".to_string()),
        VK_RIGHT => Some("Right".to_string()),
        v if (0x41..=0x5A).contains(&v.0) || (0x30..=0x39).contains(&v.0) => {
            Some(((v.0 as u8) as char).to_string())
        }
        v if (0x70..=0x87).contains(&v.0) => Some(format!("F{}", v.0 - 0x70 + 1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keycap_labels_match_onboarding_canonical_names() {
        assert_eq!(vk_to_keycap_label(VK_LCONTROL).as_deref(), Some("Ctrl"));
        assert_eq!(vk_to_keycap_label(VK_RCONTROL).as_deref(), Some("Ctrl"));
        assert_eq!(vk_to_keycap_label(VK_LWIN).as_deref(), Some("Win"));
        assert_eq!(vk_to_keycap_label(VK_RWIN).as_deref(), Some("Win"));
        assert_eq!(vk_to_keycap_label(VK_LMENU).as_deref(), Some("Alt"));
        assert_eq!(vk_to_keycap_label(VK_RMENU).as_deref(), Some("Alt"));
        assert_eq!(vk_to_keycap_label(VK_LSHIFT).as_deref(), Some("Shift"));
        assert_eq!(vk_to_keycap_label(VK_CAPITAL).as_deref(), Some("Caps Lock"));
        assert_eq!(vk_to_keycap_label(VK_ESCAPE).as_deref(), Some("Esc"));
        assert_eq!(vk_to_keycap_label(VK_SPACE).as_deref(), Some("Space"));
        assert_eq!(
            vk_to_keycap_label(VIRTUAL_KEY(0x4E)).as_deref(),
            Some("N")
        );
        assert_eq!(
            vk_to_keycap_label(VIRTUAL_KEY(0x70)).as_deref(),
            Some("F1")
        );
        assert_eq!(
            vk_to_keycap_label(VIRTUAL_KEY(0x7B)).as_deref(),
            Some("F12")
        );
    }
}
