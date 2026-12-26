//! Hidden top-level unowned Win32 broadcast & lifecycle listener window.
//!
//! IMPORTANT: Intentionally created as a **top-level unowned** window (`hwndParent = None`,
//! `WS_OVERLAPPED`, never shown) — NOT `HWND_MESSAGE` — so it receives system broadcast
//! messages (`WM_POWERBROADCAST`, `WM_WTSSESSION_CHANGE`, `WM_DISPLAYCHANGE`) as well as
//! explicit IPC messages (`Agam.ShowHub`, `Agam.ExplicitQuit`, and `WM_CLOSE` from NSIS).

use std::sync::{Mutex, OnceLock};
use std::thread::{self, JoinHandle};

use agam_core::{AgamError, Result};
use tokio::sync::broadcast;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, GetMessageW,
    MSG, PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, TranslateMessage, WINDOW_EX_STYLE,
    WM_CLOSE, WM_DESTROY, WM_DISPLAYCHANGE, WM_POWERBROADCAST, WM_USER, WM_WTSSESSION_CHANGE,
    WNDCLASSW, WS_OVERLAPPED, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
};
use windows::core::w;

use crate::LifecycleEvent;

/// Win32 class name for the hidden top-level lifecycle window (also targeted by NSIS).
pub const LIFECYCLE_CLASS_NAME: &str = "AgamLifecycleWindow";

/// Registered window message name to raise/focus the existing Hub window.
const MSG_SHOW_HUB_NAME: windows::core::PCWSTR = w!("Agam.ShowHub");

/// Registered window message name to request explicit application exit (bypassing hide-to-tray).
const MSG_EXPLICIT_QUIT_NAME: windows::core::PCWSTR = w!("Agam.ExplicitQuit");

/// Internal message asking the lifecycle thread to tear down cleanly without emitting ExplicitQuit.
const WM_AGAM_STOP_INTERNAL: u32 = WM_USER + 77;

struct LifecycleShared {
    tx: broadcast::Sender<LifecycleEvent>,
    msg_show_hub: u32,
    msg_explicit_quit: u32,
}

static LIFECYCLE_STATE: OnceLock<LifecycleShared> = OnceLock::new();

/// Owns the hidden top-level Win32 lifecycle listener thread.
pub struct LifecycleHandle {
    tx: broadcast::Sender<LifecycleEvent>,
    hwnd_raw: Mutex<Option<isize>>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl LifecycleHandle {
    pub fn subscribe(&self) -> broadcast::Receiver<LifecycleEvent> {
        self.tx.subscribe()
    }

    pub fn stop(&mut self) {
        let hwnd_opt = self.hwnd_raw.lock().ok().and_then(|mut g| g.take());
        if let Some(raw) = hwnd_opt {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut core::ffi::c_void)),
                    WM_AGAM_STOP_INTERNAL,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        if let Ok(mut guard) = self.join.lock()
            && let Some(join) = guard.take()
        {
            let _ = join.join();
        }
    }
}

impl Drop for LifecycleHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start the hidden top-level `AgamLifecycleWindow` listener thread on Windows.
pub fn start_lifecycle_listener() -> Result<LifecycleHandle> {
    let msg_show_hub = unsafe { RegisterWindowMessageW(MSG_SHOW_HUB_NAME) };
    let msg_explicit_quit = unsafe { RegisterWindowMessageW(MSG_EXPLICIT_QUIT_NAME) };

    let shared = LIFECYCLE_STATE.get_or_init(|| {
        let (tx, _) = broadcast::channel(64);
        LifecycleShared {
            tx,
            msg_show_hub,
            msg_explicit_quit,
        }
    });
    let tx = shared.tx.clone();

    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<isize>>();
    let join = thread::Builder::new()
        .name("agam-win-lifecycle".into())
        .spawn(move || run_lifecycle_loop(ready_tx))
        .map_err(|e| AgamError::Platform(format!("failed to spawn lifecycle thread: {e}")))?;

    match ready_rx.recv() {
        Ok(Ok(hwnd_raw)) => Ok(LifecycleHandle {
            tx,
            hwnd_raw: Mutex::new(Some(hwnd_raw)),
            join: Mutex::new(Some(join)),
        }),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(e) => {
            let _ = join.join();
            Err(AgamError::Platform(format!(
                "lifecycle thread exited before ready: {e}"
            )))
        }
    }
}

/// Locate an existing running instance's `AgamLifecycleWindow` and post `Agam.ShowHub`.
pub fn signal_existing_instance_show_hub() -> bool {
    let msg_show_hub = unsafe { RegisterWindowMessageW(MSG_SHOW_HUB_NAME) };
    if msg_show_hub == 0 {
        return false;
    }
    let Ok(hwnd) = (unsafe { FindWindowW(w!("AgamLifecycleWindow"), None) }) else {
        return false;
    };
    unsafe { PostMessageW(Some(hwnd), msg_show_hub, WPARAM(0), LPARAM(0)).is_ok() }
}

/// Attach to the parent console when a Windows GUI-subsystem build is invoked with CLI flags
/// such as `--headless-smoke`, `--help`, or `--version`.
pub fn attach_parent_console() -> bool {
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS).is_ok() }
}

fn run_lifecycle_loop(ready_tx: std::sync::mpsc::Sender<Result<isize>>) {
    unsafe {
        let hmod = match GetModuleHandleW(None) {
            Ok(m) => m,
            Err(e) => {
                let _ = ready_tx.send(Err(AgamError::Platform(format!(
                    "GetModuleHandleW failed: {e}"
                ))));
                return;
            }
        };
        let hinst = HINSTANCE(hmod.0);
        let class_name = w!("AgamLifecycleWindow");

        let wc = WNDCLASSW {
            lpfnWndProc: Some(lifecycle_wnd_proc),
            hInstance: hinst,
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        // Top-level unowned hidden window (hwndParent = None, NOT HWND_MESSAGE) so OS broadcasts arrive.
        let hwnd = match CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("AgamLifecycleWindow"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst),
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                let _ = ready_tx.send(Err(AgamError::Platform(format!(
                    "CreateWindowExW(AgamLifecycleWindow) failed: {e}"
                ))));
                return;
            }
        };

        if let Err(e) = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) {
            tracing::warn!(error = %e, "WTSRegisterSessionNotification failed");
        }

        let _ = ready_tx.send(Ok(hwnd.0 as isize));
        tracing::info!("Windows AgamLifecycleWindow active");

        let mut msg = MSG::default();
        loop {
            let ret = GetMessageW(&mut msg, Some(HWND::default()), 0, 0);
            if ret.0 <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = WTSUnRegisterSessionNotification(hwnd);
        tracing::info!("Windows AgamLifecycleWindow exited");
    }
}

unsafe extern "system" fn lifecycle_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if let Some(state) = LIFECYCLE_STATE.get() {
        if msg == state.msg_show_hub && state.msg_show_hub != 0 {
            let _ = state.tx.send(LifecycleEvent::ShowHub);
            return LRESULT(0);
        }
        if msg == state.msg_explicit_quit && state.msg_explicit_quit != 0 {
            let _ = state.tx.send(LifecycleEvent::ExplicitQuit);
            return LRESULT(0);
        }
        match msg {
            WM_CLOSE => {
                // Separate from the Slint Hub window's close button: WM_CLOSE on
                // AgamLifecycleWindow means explicit quit (e.g., NSIS installer upgrade).
                let _ = state.tx.send(LifecycleEvent::ExplicitQuit);
                return LRESULT(0);
            }
            WM_AGAM_STOP_INTERNAL => {
                let _ = unsafe { DestroyWindow(hwnd) };
                return LRESULT(0);
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            WM_POWERBROADCAST => {
                match w_param.0 as u32 {
                    PBT_APMSUSPEND => {
                        let _ = state.tx.send(LifecycleEvent::PowerSuspend);
                    }
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
                        let _ = state.tx.send(LifecycleEvent::PowerResume);
                    }
                    _ => {}
                }
                return LRESULT(1);
            }
            WM_WTSSESSION_CHANGE => {
                match w_param.0 as u32 {
                    WTS_SESSION_LOCK => {
                        let _ = state.tx.send(LifecycleEvent::SessionLock);
                    }
                    WTS_SESSION_UNLOCK => {
                        let _ = state.tx.send(LifecycleEvent::SessionUnlock);
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_DISPLAYCHANGE => {
                let _ = state.tx.send(LifecycleEvent::DisplayChanged);
                return LRESULT(0);
            }
            _ => {}
        }
    }

    unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
}
