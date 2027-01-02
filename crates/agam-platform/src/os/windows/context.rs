use std::sync::{OnceLock, mpsc};
use std::thread;
use std::time::Duration;

use agam_core::{AgamError, AppContext, Result, TextBoxInfo};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationValuePattern, TreeScope_Descendants, UIA_ControlTypePropertyId,
    UIA_EditControlTypeId, UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetForegroundWindow, GetGUIThreadInfo, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId,
};
use windows::core::{BSTR, Interface, PWSTR};

use crate::ContextService;
use crate::app_classifier::{classify_app, infer_app_name};

/// Strict wall-clock budget for UI Automation queries so a hung target app never stalls dictation.
const UIA_TIMEOUT: Duration = Duration::from_millis(250);

/// Maximum characters captured before/after the caret for smart spacing/casing context.
const SURROUNDING_CHARS: usize = 200;

/// RAII COM initializer that balances `CoUninitialize` only when `CoInitializeEx` succeeded.
pub(crate) struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    pub(crate) fn init_mta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // S_OK (0) or S_FALSE (1) require a matching CoUninitialize.
        // RPC_E_CHANGED_MODE (0x80010106) means the thread already initialized COM in STA mode.
        Self {
            should_uninit: hr.is_ok(),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Windows `ContextService` combining Win32 foreground-window inspection with UI Automation.
pub struct WindowsContextService;

impl WindowsContextService {
    pub fn new() -> Self {
        Self
    }
}

impl Default for WindowsContextService {
    fn default() -> Self {
        Self::new()
    }
}

/// Combine top-level foreground `HWND` and focused child `HWND` into a single target token.
///
/// Falls back to `top_hwnd` when `focus_hwnd == 0`. Distinguishes both top-level window switches
/// (e.g., two windows of the same app) and child-control focus switches within one window.
pub fn combine_target_ids(top_hwnd: u64, focus_hwnd: u64) -> u64 {
    if focus_hwnd == 0 {
        return top_hwnd;
    }
    if top_hwnd <= u32::MAX as u64 && focus_hwnd <= u32::MAX as u64 {
        (top_hwnd << 32) | focus_hwnd
    } else {
        top_hwnd.rotate_left(17) ^ focus_hwnd.wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }
}

/// Return `(exe_filename, pid)` for the current foreground window (e.g. `("notepad.exe", 1234)`).
pub(crate) fn active_foreground_process() -> (Option<String>, Option<u32>) {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return (None, None);
    }
    let pid = window_pid(hwnd);
    let exe_name = pid.and_then(query_process_exe_path).and_then(|path| {
        std::path::Path::new(&path)
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
    });
    (exe_name, pid)
}

/// Return the current foreground window + focused child control handle as an opaque `u64`, if any.
pub(crate) fn active_foreground_window_id() -> Option<u64> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let top_id = hwnd.0 as usize as u64;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, None) };
    let focus_id = if thread_id != 0 {
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetGUIThreadInfo(thread_id, &mut info) }.is_ok() && !info.hwndFocus.0.is_null()
        {
            info.hwndFocus.0 as usize as u64
        } else {
            0
        }
    } else {
        0
    };
    Some(combine_target_ids(top_id, focus_id))
}

impl ContextService for WindowsContextService {
    fn active_context(&self) -> Result<AppContext> {
        query_active_context()
    }

    fn focused_textbox(&self) -> Result<TextBoxInfo> {
        query_focused_textbox()
    }

    fn active_window_id(&self) -> Option<u64> {
        active_foreground_window_id()
    }
}

/// Query foreground window executable, title, optional browser URL, and app category.
pub(crate) fn query_active_context() -> Result<AppContext> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return Ok(AppContext::default());
    }

    let window_title = read_window_title(hwnd);
    let pid = window_pid(hwnd);
    let exe_path = pid.and_then(query_process_exe_path);
    let app_name = infer_app_name(exe_path.as_deref(), window_title.as_deref());

    let url = if is_likely_browser(&app_name, exe_path.as_deref()) {
        let hwnd_raw = hwnd.0 as isize;
        run_with_timeout(UIA_TIMEOUT, move || {
            extract_browser_url(HWND(hwnd_raw as *mut core::ffi::c_void))
        })
        .ok()
        .flatten()
    } else {
        None
    };

    let category = classify_app(
        &app_name,
        exe_path.as_deref(),
        window_title.as_deref(),
        url.as_deref(),
    );

    Ok(AppContext {
        app_name,
        exe_path,
        window_title,
        url,
        category,
    })
}

/// Inspect the currently focused UI Automation element (editability, selection, surrounding text).
pub(crate) fn query_focused_textbox() -> Result<TextBoxInfo> {
    let app_context = query_active_context()?;
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return Ok(TextBoxInfo {
            app_context,
            ..Default::default()
        });
    }

    let uia_info = run_with_timeout(UIA_TIMEOUT, query_focused_uia_fields)
        .ok()
        .flatten();

    Ok(match uia_info {
        Some(fields) => TextBoxInfo {
            is_editable: fields.is_editable,
            selected_text: fields.selected_text,
            text_before_caret: fields.text_before_caret,
            text_after_caret: fields.text_after_caret,
            app_context,
        },
        None => TextBoxInfo {
            is_editable: false,
            selected_text: None,
            text_before_caret: None,
            text_after_caret: None,
            app_context,
        },
    })
}

struct FocusedUiaFields {
    is_editable: bool,
    selected_text: Option<String>,
    text_before_caret: Option<String>,
    text_after_caret: Option<String>,
}

fn query_focused_uia_fields() -> Option<FocusedUiaFields> {
    let _com = ComGuard::init_mta();
    unsafe {
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let elem = uia.GetFocusedElement().ok()?;

        let mut is_editable = elem
            .CurrentIsKeyboardFocusable()
            .map(|b| b.as_bool())
            .unwrap_or(false);
        let mut selected_text = None;
        let mut text_before_caret = None;
        let mut text_after_caret = None;

        // Check ValuePattern for read-only status & fallback value text.
        if let Ok(unk) = elem.GetCurrentPattern(UIA_ValuePatternId)
            && let Ok(vp) = unk.cast::<IUIAutomationValuePattern>()
        {
            if let Ok(read_only) = vp.CurrentIsReadOnly() {
                is_editable = !read_only.as_bool();
            }
            if let Ok(val) = vp.CurrentValue() {
                let s = val.display().to_string();
                if !s.is_empty() {
                    text_before_caret = Some(tail_chars(&s, SURROUNDING_CHARS));
                }
            }
        }

        // Check TextPattern for exact selection & caret-relative context.
        if let Ok(unk) = elem.GetCurrentPattern(UIA_TextPatternId)
            && let Ok(tp) = unk.cast::<IUIAutomationTextPattern>()
        {
            if let Ok(ranges) = tp.GetSelection()
                && ranges.Length().unwrap_or(0) > 0
                && let Ok(sel) = ranges.GetElement(0)
            {
                if let Ok(txt) = sel.GetText(16_384) {
                    let s = txt.display().to_string();
                    if !s.is_empty() {
                        selected_text = Some(s);
                    }
                }

                // Best-effort text before/after caret using DocumentRange comparison.
                if let Ok(doc) = tp.DocumentRange()
                    && let Ok(full_txt) = doc.GetText(65_536)
                {
                    let full = full_txt.display().to_string();
                    if let Some(ref sel_str) = selected_text {
                        if let Some(idx) = full.find(sel_str) {
                            let before = &full[..idx];
                            let after = &full[idx + sel_str.len()..];
                            text_before_caret = non_empty(tail_chars(before, SURROUNDING_CHARS));
                            text_after_caret = non_empty(head_chars(after, SURROUNDING_CHARS));
                        }
                    } else if !full.is_empty() {
                        text_before_caret = Some(tail_chars(&full, SURROUNDING_CHARS));
                    }
                }
            }
            is_editable = true;
        }

        Some(FocusedUiaFields {
            is_editable,
            selected_text,
            text_before_caret,
            text_after_caret,
        })
    }
}

fn extract_browser_url(hwnd: HWND) -> Option<String> {
    let _com = ComGuard::init_mta();
    unsafe {
        let uia: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root: IUIAutomationElement = uia.ElementFromHandle(hwnd).ok()?;

        // Filter for Edit controls (address bar on Chrome, Edge, Brave, Firefox).
        let edit_variant = windows::Win32::System::Variant::VARIANT {
            Anonymous: windows::Win32::System::Variant::VARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(
                    windows::Win32::System::Variant::VARIANT_0_0 {
                        vt: windows::Win32::System::Variant::VT_I4,
                        wReserved1: 0,
                        wReserved2: 0,
                        wReserved3: 0,
                        Anonymous: windows::Win32::System::Variant::VARIANT_0_0_0 {
                            lVal: UIA_EditControlTypeId.0,
                        },
                    },
                ),
            },
        };
        let cond = uia
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &edit_variant)
            .ok()?;
        let found = root.FindAll(TreeScope_Descendants, &cond).ok()?;
        let count = found.Length().unwrap_or(0).min(64);

        for i in 0..count {
            let Ok(el) = found.GetElement(i) else {
                continue;
            };
            let name = el
                .CurrentName()
                .map(|b: BSTR| b.display().to_string().to_ascii_lowercase())
                .unwrap_or_default();
            let auto_id = el
                .CurrentAutomationId()
                .map(|b: BSTR| b.display().to_string().to_ascii_lowercase())
                .unwrap_or_default();

            let looks_like_address_bar = name.contains("address")
                || name.contains("search or enter")
                || name.contains("url")
                || auto_id == "addresseditbox"
                || auto_id == "urlbar-input";

            if !looks_like_address_bar {
                continue;
            }

            if let Ok(unk) = el.GetCurrentPattern(UIA_ValuePatternId)
                && let Ok(vp) = unk.cast::<IUIAutomationValuePattern>()
                && let Ok(val) = vp.CurrentValue()
            {
                let url = val.display().to_string().trim().to_string();
                if !url.is_empty() {
                    return Some(url);
                }
            }
        }
    }
    None
}

fn is_likely_browser(app_name: &str, exe_path: Option<&str>) -> bool {
    let name = app_name.to_ascii_lowercase();
    let exe = exe_path.unwrap_or("").to_ascii_lowercase();
    [
        "chrome",
        "msedge",
        "firefox",
        "brave",
        "vivaldi",
        "opera",
        "arc",
        "chromium",
        "zen",
        "waterfox",
        "librewolf",
        "thorium",
    ]
    .iter()
    .any(|b| name == *b || exe.contains(&format!("{b}.exe")))
}

fn read_window_title(hwnd: HWND) -> Option<String> {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return None;
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let written = GetWindowTextW(hwnd, &mut buf);
        if written <= 0 {
            return None;
        }
        let s = String::from_utf16_lossy(&buf[..written as usize]);
        non_empty(s.trim().to_string())
    }
}

fn window_pid(hwnd: HWND) -> Option<u32> {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 { None } else { Some(pid) }
}

pub(crate) fn query_process_exe_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        ok.ok()?;
        if len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

type UiaJob = Box<dyn FnOnce() + Send + 'static>;

/// Single bounded reusable UIA worker thread (initialized once, MTA COM apartment)
/// so hung target apps can never leak OS threads on repeated 250 ms timeouts.
fn uia_worker_tx() -> &'static mpsc::SyncSender<UiaJob> {
    static WORKER: OnceLock<mpsc::SyncSender<UiaJob>> = OnceLock::new();
    WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<UiaJob>(8);
        let _ = thread::Builder::new()
            .name("agam-win-uia".into())
            .spawn(move || {
                let _com = ComGuard::init_mta();
                while let Ok(job) = rx.recv() {
                    job();
                }
            });
        tx
    })
}

fn run_with_timeout<T, F>(timeout: Duration, f: F) -> Result<T>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel(1);
    let job: UiaJob = Box::new(move || {
        let _ = tx.send(f());
    });
    uia_worker_tx()
        .try_send(job)
        .map_err(|_| AgamError::Platform("UIA worker busy; skipping query".into()))?;

    rx.recv_timeout(timeout)
        .map_err(|_| AgamError::Timeout(timeout.as_millis() as u64))
}

fn tail_chars(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    s.chars().skip(count - max_chars).collect()
}

fn head_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn non_empty(s: String) -> Option<String> {
    if s.is_empty() { None } else { Some(s) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combine_target_ids_distinguishes_windows_and_child_focus() {
        assert_eq!(combine_target_ids(0x1234, 0), 0x1234);
        assert_eq!(
            combine_target_ids(0x1234, 0x5678),
            combine_target_ids(0x1234, 0x5678)
        );
        // Same top-level window, different child focus control -> distinct target token.
        assert_ne!(
            combine_target_ids(0x1234, 0x5678),
            combine_target_ids(0x1234, 0x5679)
        );
        // Different top-level window, same child focus value -> distinct target token.
        assert_ne!(
            combine_target_ids(0x1234, 0x5678),
            combine_target_ids(0x1235, 0x5678)
        );
        // Non-zero child focus never collides with zero-focus fallback.
        assert_ne!(
            combine_target_ids(0x1234, 0x5678),
            combine_target_ids(0x1234, 0)
        );
        // High-bit 64-bit synthetic handles still distinguish cleanly.
        assert_ne!(
            combine_target_ids(0x0001_0000_0000_1234, 0x0001_0000_0000_5678),
            combine_target_ids(0x0001_0000_0000_1234, 0x0001_0000_0000_5679)
        );
    }
}
