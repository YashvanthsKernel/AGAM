//! Cross-platform overlay pill positioning and focus-safe window configuration.

/// Usable screen work area in physical pixels (excluding taskbar/dock).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkArea {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// Compute the bottom-centered physical `(x, y)` origin for an overlay window,
/// clamped cleanly inside `area`.
pub fn compute_bottom_center(
    area: WorkArea,
    window_w: i32,
    window_h: i32,
    margin_bottom: i32,
) -> (i32, i32) {
    let w = window_w.max(0);
    let h = window_h.max(0);
    let margin = margin_bottom.max(0);
    let max_x = area.left + (area.width - w).max(0);
    let max_y = area.top + (area.height - h).max(0);

    let centered_x = area.left + (area.width - w) / 2;
    let bottom_y = area.top + area.height - h - margin;

    (
        centered_x.clamp(area.left, max_x),
        bottom_y.clamp(area.top, max_y),
    )
}

/// Return `(immersive_dark_flag, caption_bgr, text_bgr)` for the Hub OS title bar.
///
/// Light mode matches `#FAF9F5` Warm Ivory + `#101010` Ink Black;
/// Dark mode matches `#101010` Ink Black + `#F7F6F2` Ivory.
pub fn hub_title_bar_colors(dark_mode: bool) -> (i32, u32, u32) {
    if dark_mode {
        (1, 0x0010_1010, 0x00F2_F6F7)
    } else {
        (0, 0x00F5_F9FA, 0x0010_1010)
    }
}

#[cfg(target_os = "windows")]
fn find_window_by_title(window_title: &str) -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    };
    use windows::core::BOOL;

    struct SearchCtx<'a> {
        target_pid: u32,
        target_title: &'a str,
        found: Option<HWND>,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut SearchCtx<'_>) };
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid != ctx.target_pid {
            return BOOL(1);
        }

        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len <= 0 {
            return BOOL(1);
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = unsafe { GetWindowTextW(hwnd, &mut buf) };
        if copied <= 0 {
            return BOOL(1);
        }
        let title = String::from_utf16_lossy(&buf[..copied as usize]);
        if title == ctx.target_title {
            ctx.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut ctx = SearchCtx {
        target_pid: std::process::id(),
        target_title: window_title,
        found: None,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.found
}

/// Query whether OS client-area animations are enabled (Windows `SPI_GETCLIENTAREAANIMATION`).
/// Returns `true` when animations should run, `false` when reduced motion is preferred.
#[cfg(target_os = "windows")]
pub fn system_animations_enabled() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };

    let mut enabled: i32 = 1;
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&mut enabled as *mut i32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
    };
    if ok { enabled != 0 } else { true }
}

/// Locate the current process's overlay window by `window_title`, make it non-activating
/// and tool-window styled (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, clearing `WS_EX_APPWINDOW`),
/// promote it to topmost, and position it bottom-center inside the monitor work area using
/// real monitor DPI (`GetDpiForWindow`).
#[cfg(target_os = "windows")]
pub fn position_and_configure_overlay(
    window_title: &str,
    logical_w: f32,
    logical_h: f32,
    fallback_scale_factor: f32,
) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SPI_GETWORKAREA, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOSIZE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowLongPtrW,
        SetWindowPos, SystemParametersInfoW, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    let Some(hwnd) = find_window_by_title(window_title) else {
        return false;
    };

    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
    let mut mi = MONITORINFO {
        cbSize: core::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let area = if !monitor.0.is_null() && unsafe { GetMonitorInfoW(monitor, &mut mi).as_bool() } {
        let r = mi.rcWork;
        WorkArea {
            left: r.left,
            top: r.top,
            width: (r.right - r.left).max(0),
            height: (r.bottom - r.top).max(0),
        }
    } else {
        let mut rect = RECT::default();
        if unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut rect as *mut _ as *mut core::ffi::c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok()
        } {
            WorkArea {
                left: rect.left,
                top: rect.top,
                width: (rect.right - rect.left).max(0),
                height: (rect.bottom - rect.top).max(0),
            }
        } else {
            return false;
        }
    };

    // Prefer real per-monitor DPI from GetDpiForWindow (96 DPI = 1.0x).
    let win_dpi = unsafe { GetDpiForWindow(hwnd) };
    let scale = if win_dpi >= 48 {
        (win_dpi as f32) / 96.0
    } else if fallback_scale_factor.is_finite() && fallback_scale_factor > 0.0 {
        fallback_scale_factor
    } else {
        1.0
    };
    let phys_w = (logical_w.max(0.0) * scale).round() as i32;
    let phys_h = (logical_h.max(0.0) * scale).round() as i32;
    let margin = (16.0 * scale).round() as i32;
    let (x, y) = compute_bottom_center(area, phys_w, phys_h, margin);

    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_ex = (ex | WS_EX_NOACTIVATE.0 as isize | WS_EX_TOOLWINDOW.0 as isize)
            & !(WS_EX_APPWINDOW.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_ex);
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        )
        .is_ok()
    }
}

/// Load embedded PE icon resource `1` (`agam.ico`) and apply both `ICON_SMALL` and `ICON_BIG`
/// via `WM_SETICON` so the live Hub title bar and Alt-Tab icon match Explorer.
#[cfg(target_os = "windows")]
pub fn apply_hub_window_icon(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::Foundation::{HINSTANCE, LPARAM, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SM_CXICON,
        SM_CXSMICON, SM_CYICON, SM_CYSMICON, SendMessageW, WM_SETICON,
    };
    use windows::core::PCWSTR;

    unsafe {
        let Ok(hmod) = GetModuleHandleW(None) else {
            return false;
        };
        let hinst = Some(HINSTANCE(hmod.0));
        // Equivalent to Win32 MAKEINTRESOURCEW(1); must be exact address 1 (not align_of::<u16>() == 2).
        let res_id = PCWSTR(core::ptr::without_provenance::<u16>(1));

        let sm_w = GetSystemMetrics(SM_CXSMICON).max(16);
        let sm_h = GetSystemMetrics(SM_CYSMICON).max(16);
        let bg_w = GetSystemMetrics(SM_CXICON).max(32);
        let bg_h = GetSystemMetrics(SM_CYICON).max(32);

        let sm_ok = match LoadImageW(hinst, res_id, IMAGE_ICON, sm_w, sm_h, LR_DEFAULTCOLOR) {
            Ok(handle) if !handle.0.is_null() => {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_SMALL as usize)),
                    Some(LPARAM(handle.0 as isize)),
                );
                true
            }
            _ => false,
        };
        let bg_ok = match LoadImageW(hinst, res_id, IMAGE_ICON, bg_w, bg_h, LR_DEFAULTCOLOR) {
            Ok(handle) if !handle.0.is_null() => {
                SendMessageW(
                    hwnd,
                    WM_SETICON,
                    Some(WPARAM(ICON_BIG as usize)),
                    Some(LPARAM(handle.0 as isize)),
                );
                true
            }
            _ => false,
        };
        sm_ok || bg_ok
    }
}

/// Apply light or dark Agam Brand Kit title-bar styling + embedded PE icon to the Hub window.
#[cfg(target_os = "windows")]
pub fn style_hub_window_themed(window_title: &str, dark_mode: bool) -> bool {
    use windows::Win32::Graphics::Dwm::{
        DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };

    let Some(hwnd) = find_window_by_title(window_title) else {
        return false;
    };

    let _ = apply_hub_window_icon(hwnd);
    let (immersive_dark, caption_bgr, text_bgr) = hub_title_bar_colors(dark_mode);

    unsafe {
        let mode_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&immersive_dark as *const i32).cast(),
            core::mem::size_of::<i32>() as u32,
        )
        .is_ok();
        // Best-effort on Windows 10 where attributes 35/36 are unsupported.
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&caption_bgr as *const u32).cast(),
            core::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&text_bgr as *const u32).cast(),
            core::mem::size_of::<u32>() as u32,
        );
        mode_ok
    }
}

/// Restore (if minimized/hidden), focus, and refresh the icon & DWM caption of the Hub window.
#[cfg(target_os = "windows")]
pub fn restore_and_focus_hub(window_title: &str, dark_mode: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{SW_RESTORE, SetForegroundWindow, ShowWindow};

    let Some(hwnd) = find_window_by_title(window_title) else {
        return false;
    };
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
    style_hub_window_themed(window_title, dark_mode)
}

/// Convenience helper applying the default light-mode Warm Ivory title bar.
#[cfg(target_os = "windows")]
pub fn style_hub_window(window_title: &str) -> bool {
    style_hub_window_themed(window_title, false)
}

#[cfg(not(target_os = "windows"))]
pub fn system_animations_enabled() -> bool {
    true
}

#[cfg(not(target_os = "windows"))]
pub fn position_and_configure_overlay(
    _window_title: &str,
    _logical_w: f32,
    _logical_h: f32,
    _scale_factor: f32,
) -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn style_hub_window_themed(_window_title: &str, _dark_mode: bool) -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn restore_and_focus_hub(_window_title: &str, _dark_mode: bool) -> bool {
    false
}

#[cfg(not(target_os = "windows"))]
pub fn style_hub_window(_window_title: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bottom_center_1080p_with_taskbar() {
        let area = WorkArea {
            left: 0,
            top: 0,
            width: 1920,
            height: 1040,
        };
        assert_eq!(compute_bottom_center(area, 260, 44, 14), (830, 982));
    }

    #[test]
    fn bottom_center_150_percent_dpi_2880x1800() {
        let area = WorkArea {
            left: 0,
            top: 0,
            width: 2880,
            height: 1740,
        };
        assert_eq!(compute_bottom_center(area, 390, 66, 21), (1245, 1653));
    }

    #[test]
    fn bottom_center_respects_multi_monitor_offset() {
        let area = WorkArea {
            left: 1920,
            top: -120,
            width: 1440,
            height: 900,
        };
        assert_eq!(compute_bottom_center(area, 240, 40, 16), (2520, 724));
    }

    #[test]
    fn bottom_center_clamps_on_tiny_screen() {
        let area = WorkArea {
            left: 10,
            top: 20,
            width: 100,
            height: 30,
        };
        assert_eq!(compute_bottom_center(area, 260, 50, 20), (10, 20));
    }

    #[test]
    fn hub_title_bar_colors_match_brand_kit() {
        assert_eq!(hub_title_bar_colors(false), (0, 0x00F5_F9FA, 0x0010_1010));
        assert_eq!(hub_title_bar_colors(true), (1, 0x0010_1010, 0x00F2_F6F7));
    }
}
