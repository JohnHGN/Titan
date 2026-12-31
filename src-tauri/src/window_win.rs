#![cfg(windows)]

use std::sync::Mutex;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE,
    HWND_TOPMOST, MA_NOACTIVATE, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_NOZORDER, WM_MOUSEACTIVATE, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY,
    WM_STYLECHANGING, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_APPWINDOW, WS_EX_CLIENTEDGE,
    WS_EX_DLGMODALFRAME, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_STATICEDGE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME,
};

const ORB_SUBCLASS_ID: usize = 0x5449_544E; // "TITN"
const FRAMELESS_SUBCLASS_ID: usize = 0x5449_5446; // "TITF"
const SINGLE_INSTANCE_MUTEX_NAME: &str = "TitanSingleInstanceMutex";

const FRAME_STYLE_MASK: isize = (WS_CAPTION.0
    | WS_THICKFRAME.0
    | WS_BORDER.0
    | WS_DLGFRAME.0
    | WS_SYSMENU.0
    | WS_MINIMIZEBOX.0
    | WS_MAXIMIZEBOX.0) as isize;

const FRAME_EXSTYLE_MASK: isize = (WS_EX_APPWINDOW.0
    | WS_EX_DLGMODALFRAME.0
    | WS_EX_WINDOWEDGE.0
    | WS_EX_CLIENTEDGE.0
    | WS_EX_STATICEDGE.0) as isize;

/// Holds the process-wide Win32 mutex so Inno Setup (`AppMutex=TitanSingleInstanceMutex`)
/// detects running instances cleanly and prevents duplicate orbs.
pub struct SingleInstanceGuard(HANDLE);

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub fn acquire_single_instance() -> Option<SingleInstanceGuard> {
    let wide: Vec<u16> = SINGLE_INSTANCE_MUTEX_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let handle = CreateMutexW(None, false, PCWSTR(wide.as_ptr())).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(SingleInstanceGuard(handle))
    }
}

#[derive(Clone, Copy)]
struct DragSnapshot {
    start_cursor_x: i32,
    start_cursor_y: i32,
    start_win_x: i32,
    start_win_y: i32,
    win_w: i32,
    win_h: i32,
}

static DRAG_STATE: Mutex<Option<DragSnapshot>> = Mutex::new(None);

/// Guards `STYLESTRUCT` inside `WM_STYLECHANGING` so tao/wry/Win32 `ShowWindow`/`set_size`
/// can NEVER re-enable `WS_CAPTION`, `WS_THICKFRAME`, `WS_BORDER`, or `WS_SYSMENU`.
unsafe fn clamp_frameless_style_changing(wparam: WPARAM, lparam: LPARAM, non_activating: bool) {
    let which = wparam.0 as i32;
    let ss = lparam.0 as *mut STYLESTRUCT;
    if ss.is_null() {
        return;
    }
    unsafe {
        if which == GWL_STYLE.0 {
            let mut st = (*ss).styleNew as isize;
            st &= !FRAME_STYLE_MASK;
            st |= WS_POPUP.0 as isize;
            (*ss).styleNew = st as u32;
        } else if which == GWL_EXSTYLE.0 {
            let mut ex = (*ss).styleNew as isize;
            ex &= !FRAME_EXSTYLE_MASK;
            ex |= (WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0) as isize;
            if non_activating {
                ex |= WS_EX_NOACTIVATE.0 as isize;
            }
            (*ss).styleNew = ex as u32;
        }
    }
}

/// Subclass for non-activating floating windows (`orb` and `pill`):
/// - Never activates foreground focus (`WM_MOUSEACTIVATE` -> `MA_NOACTIVATE`)
/// - Strictly zero non-client frame/titlebar (`WM_NCCALCSIZE` -> `0`)
/// - Never repaints classic caption frame (`WM_NCACTIVATE` -> `1`)
/// - Blocks any framework attempt to re-add caption/border (`WM_STYLECHANGING`)
unsafe extern "system" fn orb_no_activate_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id_subclass: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_NCCALCSIZE if wparam.0 != 0 => return LRESULT(0),
        WM_NCACTIVATE => return LRESULT(1),
        WM_STYLECHANGING => unsafe {
            clamp_frameless_style_changing(wparam, lparam, true);
        },
        WM_NCDESTROY => {
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(orb_no_activate_proc), id_subclass);
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Subclass for focusable frameless glass windows (`settings` and `about`):
/// - Strictly zero non-client frame/titlebar (`WM_NCCALCSIZE` -> `0`)
/// - Suppresses classic white Windows caption/border flash on focus/blur (`WM_NCACTIVATE` -> `1`)
/// - Blocks any framework attempt to re-add caption/border (`WM_STYLECHANGING`)
unsafe extern "system" fn frameless_glass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id_subclass: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE if wparam.0 != 0 => return LRESULT(0),
        WM_NCACTIVATE => return LRESULT(1),
        WM_STYLECHANGING => unsafe {
            clamp_frameless_style_changing(wparam, lparam, false);
        },
        WM_NCDESTROY => {
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(frameless_glass_proc), id_subclass);
            }
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Enforces pure frameless `WS_POPUP` style (zero caption, border, thickframe, sysmenu)
/// with DWM full-client alpha transparency and zero Windows 11 border bleed.
/// IMPORTANT: Never sets `DWMWA_NCRENDERING_POLICY = DWMNCRP_DISABLED` (which forces the
/// classic white Win32 titlebar!) and never sets `DWMWA_WINDOW_CORNER_PREFERENCE`.
unsafe fn enforce_frameless_transparent(hwnd: HWND, extra_ex_style: u32, non_activating: bool) {
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWA_BORDER_COLOR,
    };
    use windows::Win32::UI::Controls::MARGINS;

    // 1. Install subclass FIRST so WM_STYLECHANGING + WM_NCCALCSIZE are guarded immediately.
    unsafe {
        if non_activating {
            let _ = SetWindowSubclass(hwnd, Some(orb_no_activate_proc), ORB_SUBCLASS_ID, 0);
        } else {
            let _ = SetWindowSubclass(hwnd, Some(frameless_glass_proc), FRAMELESS_SUBCLASS_ID, 0);
        }
    }

    // 2. Force pure WS_POPUP style with ALL caption/border/frame bits stripped.
    let mut style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) };
    style &= !FRAME_STYLE_MASK;
    style |= WS_POPUP.0 as isize;
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_STYLE, style);
    }

    // 3. Strip frame/taskbar ex-styles and apply requested floating flags.
    let mut ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
    ex &= !FRAME_EXSTYLE_MASK;
    ex |= extra_ex_style as isize;
    unsafe {
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
    }

    // 4. Extend DWM alpha glass across the entire client area (keeps DWM enabled!).
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);

        // Suppress Windows 11 1px frame border (`DWMWA_COLOR_NONE`).
        let color_none: u32 = 0xFFFFFFFE;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR,
            &color_none as *const _ as *const core::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );

        // Apply style changes once during initial hidden setup (never toggled on resize/focus).
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

pub fn apply_no_activate_orb(raw_hwnd: isize) {
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    unsafe {
        enforce_frameless_transparent(
            hwnd,
            WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0,
            true,
        );
    }
}

pub fn apply_click_through_pill(raw_hwnd: isize) {
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    unsafe {
        enforce_frameless_transparent(
            hwnd,
            WS_EX_NOACTIVATE.0
                | WS_EX_TOOLWINDOW.0
                | WS_EX_TOPMOST.0
                | WS_EX_LAYERED.0
                | WS_EX_TRANSPARENT.0,
            true,
        );
    }
}

pub fn apply_tool_window(raw_hwnd: isize) {
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    unsafe {
        enforce_frameless_transparent(hwnd, WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0, false);
    }
}

pub fn keep_topmost_no_activate(raw_hwnd: isize) {
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn move_no_activate(raw_hwnd: isize, x: i32, y: i32) {
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

pub fn get_window_rect(raw_hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rect).ok()?;
    }
    Some((rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top))
}

pub fn begin_drag(raw_hwnd: isize) {
    let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
    let mut pt = POINT::default();
    let mut rect = RECT::default();
    unsafe {
        if GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut rect).is_ok() {
            if let Ok(mut guard) = DRAG_STATE.lock() {
                *guard = Some(DragSnapshot {
                    start_cursor_x: pt.x,
                    start_cursor_y: pt.y,
                    start_win_x: rect.left,
                    start_win_y: rect.top,
                    win_w: rect.right - rect.left,
                    win_h: rect.bottom - rect.top,
                });
            }
        }
    }
}

pub fn update_drag(raw_hwnd: isize) -> Option<(i32, i32)> {
    let snap = {
        let guard = DRAG_STATE.lock().ok()?;
        (*guard)?
    };
    let mut pt = POINT::default();
    unsafe {
        GetCursorPos(&mut pt).ok()?;
    }
    let nx = snap.start_win_x + (pt.x - snap.start_cursor_x);
    let ny = snap.start_win_y + (pt.y - snap.start_cursor_y);
    let (cx, cy) = clamp_to_monitor(nx, ny, snap.win_w, snap.win_h);
    move_no_activate(raw_hwnd, cx, cy);
    Some((cx, cy))
}

pub fn end_drag(raw_hwnd: isize) -> Option<(i32, i32)> {
    let snap = DRAG_STATE.lock().ok()?.take()?;
    let mut pt = POINT::default();
    unsafe {
        GetCursorPos(&mut pt).ok()?;
    }
    let nx = snap.start_win_x + (pt.x - snap.start_cursor_x);
    let ny = snap.start_win_y + (pt.y - snap.start_cursor_y);
    let (cx, cy) = clamp_to_monitor(nx, ny, snap.win_w, snap.win_h);
    move_no_activate(raw_hwnd, cx, cy);
    Some((cx, cy))
}

pub fn clamp_to_monitor(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let center = POINT {
        x: x + w / 2,
        y: y + h / 2,
    };
    unsafe {
        let mon = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut info).as_bool() {
            let work = info.rcWork;
            let cx = x.clamp(work.left, (work.right - w).max(work.left));
            let cy = y.clamp(work.top, (work.bottom - h).max(work.top));
            return (cx, cy);
        }
    }
    (x, y)
}

pub fn monitor_work_area_for(x: i32, y: i32) -> Option<(i32, i32, i32, i32)> {
    let pt = POINT { x, y };
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut info).as_bool() {
            let w = info.rcWork;
            return Some((w.left, w.top, w.right, w.bottom));
        }
    }
    None
}

pub fn default_orb_position(win_size: i32) -> (i32, i32) {
    if let Some((_left, _top, right, bottom)) = monitor_work_area_for(0, 0) {
        return (right - win_size - 32, bottom - win_size - 36);
    }
    (1200, 680)
}

pub fn is_foreground_our_process() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        pid == std::process::id()
    }
}

/// Detects Windows 11 Notepad / WordPad / WinUI RichEdit targets where `SendInput`
/// `KEYEVENTF_UNICODE` can produce garbled characters (`"؟؟؟"`) and atomic
/// clipboard-preserving `Ctrl+V` paste must be used.
pub fn is_foreground_notepad_or_richedit() -> bool {
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;

    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }

        let mut cls = [0u16; 128];
        let cls_len = GetClassNameW(fg, &mut cls);
        if cls_len > 0 {
            let cls_name = String::from_utf16_lossy(&cls[..cls_len as usize]).to_lowercase();
            if cls_name.contains("richedit") || cls_name.contains("notepad") {
                return true;
            }
        }

        let mut pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 {
            return false;
        }
        if let Ok(proc_h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = [0u16; 512];
            let mut size = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                proc_h,
                PROCESS_NAME_FORMAT(0),
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut size,
            )
            .is_ok();
            let _ = CloseHandle(proc_h);
            if ok && size > 0 {
                let path = String::from_utf16_lossy(&buf[..size as usize]).to_lowercase();
                if path.ends_with("\\notepad.exe") || path.ends_with("\\wordpad.exe") {
                    return true;
                }
            }
        }
    }
    false
}

/// Centers a window cleanly on the work area of the monitor containing `(ref_x, ref_y)`.
pub fn center_on_monitor_for(raw_hwnd: isize, ref_x: i32, ref_y: i32) {
    if let (Some((_, _, w, h)), Some((left, top, right, bottom))) = (
        get_window_rect(raw_hwnd),
        monitor_work_area_for(ref_x, ref_y),
    ) {
        let cx = left + ((right - left) - w) / 2;
        let cy = top + ((bottom - top) - h) / 2;
        let hwnd = HWND(raw_hwnd as *mut core::ffi::c_void);
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                cx,
                cy,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

/// Opens an allowlisted external URL via Win32 `ShellExecuteW`.
pub fn open_external_url(url: &str) -> Result<(), String> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let op: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let res = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(op.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if res.0 as isize <= 32 {
        return Err(format!("ShellExecuteW failed ({})", res.0 as isize));
    }
    Ok(())
}

/// Reads human-readable Windows build info.
pub fn os_version_string() -> String {
    let ver = std::process::Command::new("cmd")
        .args(["/C", "ver"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    match ver {
        Some(v) => format!("{v} ({})", std::env::consts::ARCH),
        None => format!("Windows ({})", std::env::consts::ARCH),
    }
}
