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

/// Locate the current process's overlay window by `window_title`, make it non-activating
/// and tool-window styled (`WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`, clearing `WS_EX_APPWINDOW`),
/// promote it to topmost, and position it bottom-center inside the primary work area.
///
/// Returns `true` if the window was found and configured; `false` on non-Windows platforms
/// or if the window handle could not be resolved.
#[cfg(target_os = "windows")]
pub fn position_and_configure_overlay(
    window_title: &str,
    logical_w: f32,
    logical_h: f32,
    scale_factor: f32,
) -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SPI_GETWORKAREA, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOSIZE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetWindowLongPtrW,
        SetWindowPos, SystemParametersInfoW, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    let mut rect = RECT::default();
    let area = unsafe {
        if SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rect as *mut _ as *mut core::ffi::c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
        {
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

    let Some(hwnd) = find_window_by_title(window_title) else {
        return false;
    };

    let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let phys_w = (logical_w.max(0.0) * scale).round() as i32;
    let phys_h = (logical_h.max(0.0) * scale).round() as i32;
    let margin = (14.0 * scale).round() as i32;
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

/// Apply light-mode Vellum Press title-bar styling to the Hub window via DWM on Windows.
///
/// Sets `DWMWA_USE_IMMERSIVE_DARK_MODE = 0`, `DWMWA_CAPTION_COLOR = #FAF8F3`, and
/// `DWMWA_TEXT_COLOR = #161614` (caption/text attributes are best-effort for Windows 10).
/// Returns `true` if the window was found and DWM light mode succeeded.
#[cfg(target_os = "windows")]
pub fn style_hub_window(window_title: &str) -> bool {
    use windows::Win32::Graphics::Dwm::{
        DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };

    let Some(hwnd) = find_window_by_title(window_title) else {
        return false;
    };

    let dark_mode: i32 = 0;
    let caption_bgr: u32 = 0x00F3_F8FA; // #FAF8F3 in Win32 COLORREF (BGR)
    let text_bgr: u32 = 0x0014_1616; // #161614 in Win32 COLORREF (BGR)

    unsafe {
        let light_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark_mode as *const i32).cast(),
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
        light_ok
    }
}

/// Non-Windows stub returning `false` cleanly so cross-platform builds remain warning-free.
#[cfg(not(target_os = "windows"))]
pub fn position_and_configure_overlay(
    _window_title: &str,
    _logical_w: f32,
    _logical_h: f32,
    _scale_factor: f32,
) -> bool {
    false
}

/// Non-Windows stub returning `false` cleanly so cross-platform builds remain warning-free.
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
}
