use crate::platform::{
    compute_overlay_anchor_pos, compute_overlay_bottom_center_pos, CaptureOutcome, HotkeyAction,
    HotkeyCaptureState, LogicalRect,
};
use crate::domain::{HotkeyBinding, HotkeyRuntimeConfig};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tauri::{LogicalPosition, Position};
use windows::core::{Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT,
    RECT, S_FALSE, S_OK, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Ole::{
    SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentThreadId, OpenEventW, OpenMutexW, OpenProcess,
    QueryFullProcessImageNameW, ResetEvent, SetEvent, TerminateProcess, WaitForSingleObject,
    EVENT_MODIFY_STATE, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    SYNCHRONIZATION_ACCESS_RIGHTS,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
    IUIAutomationValuePattern, UIA_ComboBoxControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_TextEditPatternId, UIA_TextPatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_BACK, VK_CONTROL,
    VK_LEFT, VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CallNextHookEx, CallWindowProcW, DefWindowProcW, FindWindowW,
    GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    PostThreadMessageW, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, GUITHREADINFO,
    GWLP_WNDPROC, GWL_EXSTYLE, GWL_STYLE, HWND_TOPMOST, KBDLLHOOKSTRUCT, MSG, SM_CXSCREEN,
    SM_CYSCREEN, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_SHOWWINDOW, SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, WH_KEYBOARD_LL, WH_MOUSE_LL,
    WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_NCACTIVATE, WM_NCCALCSIZE,
    WM_NCPAINT, WM_QUIT, WM_RBUTTONDOWN, WM_SETTEXT, WM_STYLECHANGING, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_TIMER, WNDPROC, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_APPWINDOW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME,
};

fn detect_win32_caret_anchor_physical() -> Option<LogicalRect> {
    unsafe {
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(0, &mut info).is_ok() && !info.hwndCaret.0.is_null() {
            let caret = info.rcCaret;
            let caret_h = (caret.bottom - caret.top) as f64;
            let caret_w = (caret.right - caret.left).max(2) as f64;
            if caret_h > 0.0 && caret_h < 220.0 {
                let mut pt = POINT {
                    x: caret.left,
                    y: caret.top,
                };
                if ClientToScreen(info.hwndCaret, &mut pt).as_bool() {
                    return Some(LogicalRect {
                        x: pt.x as f64,
                        y: pt.y as f64,
                        w: caret_w.min(18.0),
                        h: caret_h,
                    });
                }
            }
        }
    }
    None
}

fn detect_dialog_anchor_physical() -> Option<LogicalRect> {
    unsafe {
        let fg_hwnd = GetForegroundWindow();
        if !fg_hwnd.0.is_null() {
            let fg_class = foreground_window_class_name(fg_hwnd);
            if is_non_editable_shell_class(&fg_class) {
                return None;
            }
            let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            let should_uninit = com_hr == S_OK || com_hr == S_FALSE;
            let uia_anchor = (|| -> Option<LogicalRect> {
                let uia: IUIAutomation =
                    CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
                let elem = uia.GetFocusedElement().ok()?;
                if let Ok(enabled) = elem.CurrentIsEnabled() {
                    if !enabled.as_bool() {
                        return None;
                    }
                }
                let mut editable = false;
                if let Ok(unk) = elem.GetCurrentPattern(UIA_ValuePatternId) {
                    if let Ok(vp) = unk.cast::<IUIAutomationValuePattern>() {
                        if let Ok(ro) = vp.CurrentIsReadOnly() {
                            if !ro.as_bool() {
                                editable = true;
                            }
                        }
                    }
                }
                if !editable {
                    if let Ok(ctrl) = elem.CurrentControlType() {
                        if ctrl == UIA_EditControlTypeId
                            || ctrl == UIA_ComboBoxControlTypeId
                            || elem.GetCurrentPattern(UIA_TextEditPatternId).is_ok()
                            || (ctrl == UIA_DocumentControlTypeId
                                && is_terminal_window_class(&fg_class))
                        {
                            editable = true;
                        }
                    } else if elem.GetCurrentPattern(UIA_TextEditPatternId).is_ok() {
                        editable = true;
                    }
                }
                if !editable {
                    return None;
                }

                let rect = elem.CurrentBoundingRectangle().ok()?;
                let w = (rect.right - rect.left) as f64;
                let h = (rect.bottom - rect.top) as f64;
                if w <= 12.0 || h <= 12.0 {
                    return None;
                }
                // Compact dialog / chat input boxes anchor cleanly at their top-left start origin;
                // very tall multi-line editors try exact caret first, falling back to box origin.
                if h <= 320.0 {
                    return Some(LogicalRect {
                        x: rect.left as f64,
                        y: rect.top as f64,
                        w: 4.0,
                        h,
                    });
                }
                if let Some(caret_rect) = detect_win32_caret_anchor_physical() {
                    return Some(caret_rect);
                }
                Some(LogicalRect {
                    x: rect.left as f64,
                    y: rect.top as f64,
                    w: 4.0,
                    h: 24.0,
                })
            })();
            if should_uninit {
                CoUninitialize();
            }
            if uia_anchor.is_some() {
                return uia_anchor;
            }
        }
    }

    // Classic Win32 caret fallback only (never mouse cursor position).
    detect_win32_caret_anchor_physical()
}

pub fn position_overlay_near_cursor(window: &tauri::WebviewWindow) {
    let monitors = window.available_monitors().unwrap_or_default();
    let fallback_mon = window.primary_monitor().ok().flatten();

    let find_monitor_for_point = |px: f64, py: f64| {
        monitors
            .iter()
            .find(|m| {
                let p = m.position();
                let s = m.size();
                px >= p.x as f64
                    && px <= (p.x + s.width as i32) as f64
                    && py >= p.y as f64
                    && py <= (p.y + s.height as i32) as f64
            })
            .or_else(|| monitors.first())
            .or(fallback_mon.as_ref())
    };

    if let Some(anchor_phys) = detect_dialog_anchor_physical() {
        if let Some(m) = find_monitor_for_point(anchor_phys.x, anchor_phys.y) {
            let scale = m.scale_factor().max(0.5);
            let mp = m.position();
            let ms = m.size();
            let mon_logical = LogicalRect {
                x: mp.x as f64 / scale,
                y: mp.y as f64 / scale,
                w: ms.width as f64 / scale,
                h: ms.height as f64 / scale,
            };
            let anchor_logical = LogicalRect {
                x: anchor_phys.x / scale,
                y: anchor_phys.y / scale,
                w: anchor_phys.w / scale,
                h: anchor_phys.h / scale,
            };
            let (win_w, win_h) = window
                .outer_size()
                .map(|s| (s.width as f64 / scale, s.height as f64 / scale))
                .unwrap_or((340.0, 44.0));
            let (x, y) = compute_overlay_anchor_pos(
                anchor_logical,
                win_w,
                win_h,
                mon_logical,
                12.0,
                68.0,
                12.0,
            );
            let _ = window.set_position(Position::Logical(LogicalPosition::new(x, y)));
            return;
        }
    }

    // No active dialog / input focus: fix overlay at bottom-center of the active display.
    let fg_center = unsafe {
        let fg = GetForegroundWindow();
        if !fg.0.is_null() {
            let mut rect = RECT::default();
            if GetWindowRect(fg, &mut rect).is_ok()
                && rect.right > rect.left
                && rect.bottom > rect.top
            {
                Some((
                    (rect.left + rect.right) as f64 / 2.0,
                    (rect.top + rect.bottom) as f64 / 2.0,
                ))
            } else {
                None
            }
        } else {
            None
        }
    };
    let target_mon = fg_center
        .and_then(|(cx, cy)| find_monitor_for_point(cx, cy))
        .or_else(|| monitors.first())
        .or(fallback_mon.as_ref());

    if let Some(m) = target_mon {
        let scale = m.scale_factor().max(0.5);
        let mp = m.position();
        let ms = m.size();
        let mon_logical = LogicalRect {
            x: mp.x as f64 / scale,
            y: mp.y as f64 / scale,
            w: ms.width as f64 / scale,
            h: ms.height as f64 / scale,
        };
        let (win_w, win_h) = window
            .outer_size()
            .map(|s| (s.width as f64 / scale, s.height as f64 / scale))
            .unwrap_or((340.0, 44.0));
        let (x, y) = compute_overlay_bottom_center_pos(win_w, win_h, mon_logical, 12.0, 76.0);
        let _ = window.set_position(Position::Logical(LogicalPosition::new(x, y)));
        return;
    }

    unsafe {
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let scale = window.scale_factor().unwrap_or(1.0).max(0.5);
        let (win_w, win_h) = window
            .outer_size()
            .map(|s| (s.width as f64 / scale, s.height as f64 / scale))
            .unwrap_or((340.0, 44.0));
        let mon_logical = LogicalRect {
            x: 0.0,
            y: 0.0,
            w: screen_w as f64 / scale,
            h: screen_h as f64 / scale,
        };
        let (x, y) = compute_overlay_bottom_center_pos(win_w, win_h, mon_logical, 12.0, 76.0);
        let _ = window.set_position(Position::Logical(LogicalPosition::new(x, y)));
    }
}

const OVERLAY_STRIP_STYLE: isize = (WS_CAPTION.0
    | WS_THICKFRAME.0
    | WS_SYSMENU.0
    | WS_MINIMIZEBOX.0
    | WS_MAXIMIZEBOX.0
    | WS_BORDER.0
    | WS_DLGFRAME.0) as isize;

static OVERLAY_SUBCLASSED_HWND: AtomicIsize = AtomicIsize::new(0);
static OVERLAY_ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn overlay_wndproc_shield(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCALCSIZE => return LRESULT(0),
        WM_NCPAINT => return LRESULT(0),
        WM_NCACTIVATE => return LRESULT(1),
        WM_SETTEXT => return LRESULT(1),
        WM_STYLECHANGING => {
            if wparam.0 == GWL_STYLE.0 as usize && lparam.0 != 0 {
                let ss = &mut *(lparam.0 as *mut STYLESTRUCT);
                ss.styleNew = ((ss.styleNew as isize & !OVERLAY_STRIP_STYLE)
                    | (WS_POPUP.0 as isize)) as u32;
            }
        }
        _ => {}
    }
    let orig_raw = OVERLAY_ORIG_WNDPROC.load(Ordering::Acquire);
    if orig_raw != 0 {
        let orig: WNDPROC = std::mem::transmute::<isize, WNDPROC>(orig_raw);
        CallWindowProcW(orig, hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn install_overlay_wndproc_shield(hwnd: HWND) {
    let raw_hwnd = hwnd.0 as isize;
    if raw_hwnd == 0 || OVERLAY_SUBCLASSED_HWND.load(Ordering::Acquire) == raw_hwnd {
        return;
    }
    unsafe {
        let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, overlay_wndproc_shield as *const () as isize);
        if prev != 0 {
            OVERLAY_ORIG_WNDPROC.store(prev, Ordering::Release);
            OVERLAY_SUBCLASSED_HWND.store(raw_hwnd, Ordering::Release);
        }
    }
}

fn ensure_overlay_win32_styles(hwnd: HWND, force_frame_changed: bool) {
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR([0u16].as_ptr()));
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        let desired_style = (style & !OVERLAY_STRIP_STYLE) | (WS_POPUP.0 as isize);
        let mut style_changed = false;
        if desired_style != style {
            SetWindowLongPtrW(hwnd, GWL_STYLE, desired_style);
            style_changed = true;
        }

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let desired_ex = (ex_style & !(WS_EX_APPWINDOW.0 as isize))
            | (WS_EX_NOACTIVATE.0 as isize)
            | (WS_EX_TOOLWINDOW.0 as isize)
            | (WS_EX_TOPMOST.0 as isize);
        if desired_ex != ex_style {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, desired_ex);
            style_changed = true;
        }

        if force_frame_changed || style_changed {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            let corner = DWMWCP_DONOTROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const _,
                std::mem::size_of_val(&corner) as u32,
            );
            let border_none = DWMWA_COLOR_NONE;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_BORDER_COLOR,
                &border_none as *const _ as *const _,
                std::mem::size_of_val(&border_none) as u32,
            );
        }
    }
}

pub fn configure_overlay_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    let _ = window.set_decorations(false);
    let _ = window.set_shadow(false);
    let _ = window.set_skip_taskbar(true);
    let _ = window.set_focusable(false);
    let _ = window.set_always_on_top(true);
    let _ = window.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)));

    let raw_hwnd = window
        .hwnd()
        .map_err(|e| format!("failed to read overlay HWND: {e}"))?;
    let hwnd = HWND(raw_hwnd.0 as _);
    install_overlay_wndproc_shield(hwnd);
    ensure_overlay_win32_styles(hwnd, true);
    Ok(())
}

pub fn show_overlay_window(window: &tauri::WebviewWindow, reposition: bool) {
    let already_visible = window.is_visible().unwrap_or(false);
    if let Ok(raw_hwnd) = window.hwnd() {
        let hwnd = HWND(raw_hwnd.0 as _);
        install_overlay_wndproc_shield(hwnd);
        ensure_overlay_win32_styles(hwnd, false);
    }
    if reposition || !already_visible {
        position_overlay_near_cursor(window);
    }
    if let Ok(raw_hwnd) = window.hwnd() {
        let hwnd = HWND(raw_hwnd.0 as _);
        unsafe {
            if !already_visible {
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    } else if !already_visible {
        let _ = window.show();
    }
}

pub fn hide_overlay_window(window: &tauri::WebviewWindow) {
    let _ = window.hide();
    if let Ok(raw_hwnd) = window.hwnd() {
        unsafe {
            let _ = ShowWindow(HWND(raw_hwnd.0 as _), SW_HIDE);
        }
    }
}

fn key_input(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

pub fn send_ctrl_v() -> Result<(), String> {
    let ctrl_down = [key_input(VK_CONTROL, KEYBD_EVENT_FLAGS(0))];
    if unsafe { SendInput(&ctrl_down, std::mem::size_of::<INPUT>() as i32) } != 1 {
        return Err("SendInput Ctrl down failed".to_string());
    }
    std::thread::sleep(Duration::from_millis(10));

    let v_tap = [
        key_input(VK_V, KEYBD_EVENT_FLAGS(0)),
        key_input(VK_V, KEYEVENTF_KEYUP),
    ];
    let v_sent = unsafe { SendInput(&v_tap, std::mem::size_of::<INPUT>() as i32) };
    std::thread::sleep(Duration::from_millis(10));

    let ctrl_up = [key_input(VK_CONTROL, KEYEVENTF_KEYUP)];
    let _ = unsafe { SendInput(&ctrl_up, std::mem::size_of::<INPUT>() as i32) };

    if v_sent != 2 {
        return Err(format!("SendInput Ctrl+V key events sent {v_sent}/2"));
    }
    Ok(())
}

pub fn get_foreground_hwnd() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
}

fn is_non_editable_shell_class(class_name: &str) -> bool {
    matches!(
        class_name.trim(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
    )
}

fn is_terminal_window_class(class_name: &str) -> bool {
    matches!(
        class_name.trim(),
        "ConsoleWindowClass" | "CASCADIA_HOSTING_WINDOW_CLASS" | "VirtualConsoleClass" | "mintty"
    )
}

pub fn is_foreground_terminal() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return false;
    }
    let class_name = foreground_window_class_name(fg);
    is_terminal_window_class(&class_name)
}

fn foreground_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

fn foreground_process_stem(hwnd: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return None;
    }
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return None;
    };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok()
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    if !ok || len == 0 {
        return None;
    }
    let full_path = String::from_utf16_lossy(&buf[..len as usize]);
    std::path::Path::new(&full_path)
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
}

pub fn get_foreground_window_context() -> Option<String> {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return None;
    }
    let class_name = foreground_window_class_name(fg);
    if is_non_editable_shell_class(&class_name) {
        return None;
    }
    let mut title_buf = [0u16; 256];
    let title_len = unsafe { GetWindowTextW(fg, &mut title_buf) };
    let title = if title_len > 0 {
        String::from_utf16_lossy(&title_buf[..title_len as usize])
    } else {
        String::new()
    };
    let exe = foreground_process_stem(fg);
    crate::platform::format_window_context_label(exe.as_deref(), &title)
}

pub fn has_editable_focus() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let fg_class = foreground_window_class_name(fg);
        if is_non_editable_shell_class(&fg_class) {
            return false;
        }

        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(0, &mut info).is_ok()
            && !info.hwndCaret.0.is_null()
            && (info.rcCaret.bottom - info.rcCaret.top) > 0
        {
            return true;
        }

        let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = com_hr == S_OK || com_hr == S_FALSE;
        let result = (|| -> Option<bool> {
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let elem = uia.GetFocusedElement().ok()?;
            if let Ok(enabled) = elem.CurrentIsEnabled() {
                if !enabled.as_bool() {
                    return Some(false);
                }
            }
            if let Ok(unk) = elem.GetCurrentPattern(UIA_ValuePatternId) {
                if let Ok(vp) = unk.cast::<IUIAutomationValuePattern>() {
                    if let Ok(ro) = vp.CurrentIsReadOnly() {
                        return Some(!ro.as_bool());
                    }
                }
            }
            if let Ok(ctrl) = elem.CurrentControlType() {
                if ctrl == UIA_EditControlTypeId || ctrl == UIA_ComboBoxControlTypeId {
                    return Some(true);
                }
                if elem.GetCurrentPattern(UIA_TextEditPatternId).is_ok() {
                    return Some(true);
                }
                if ctrl == UIA_DocumentControlTypeId {
                    return Some(is_terminal_window_class(&fg_class));
                }
            } else if elem.GetCurrentPattern(UIA_TextEditPatternId).is_ok() {
                return Some(true);
            }
            Some(false)
        })();

        if should_uninit {
            CoUninitialize();
        }

        result.unwrap_or_else(|| is_terminal_window_class(&fg_class))
    }
}

fn fnv1a_extend(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    hash
}

unsafe fn compute_uia_element_identity_hash(elem: &IUIAutomationElement) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    if let Ok(rt_id) = elem.GetRuntimeId() {
        if !rt_id.is_null() {
            if let (Ok(lbound), Ok(ubound)) =
                (SafeArrayGetLBound(rt_id, 1), SafeArrayGetUBound(rt_id, 1))
            {
                let count = (ubound - lbound).saturating_add(1).min(64);
                for idx in 0..count {
                    let mut val: i32 = 0;
                    let elem_idx = lbound + idx;
                    if SafeArrayGetElement(rt_id, &elem_idx, (&mut val as *mut i32).cast()).is_ok()
                    {
                        hash = fnv1a_extend(hash, &val.to_ne_bytes());
                    }
                }
                let _ = SafeArrayDestroy(rt_id);
                if count > 0 {
                    return hash;
                }
            } else {
                let _ = SafeArrayDestroy(rt_id);
            }
        }
    }

    if let Ok(hwnd) = elem.CurrentNativeWindowHandle() {
        hash = fnv1a_extend(hash, &(hwnd.0 as usize).to_ne_bytes());
    }
    if let Ok(ctrl) = elem.CurrentControlType() {
        hash = fnv1a_extend(hash, &ctrl.0.to_ne_bytes());
    }
    if let Ok(auto_id) = elem.CurrentAutomationId() {
        hash = fnv1a_extend(hash, auto_id.to_string().as_bytes());
    }
    if let Ok(cls) = elem.CurrentClassName() {
        hash = fnv1a_extend(hash, cls.to_string().as_bytes());
    }
    hash
}

pub fn read_focused_field_snapshot() -> Option<crate::platform::FocusedFieldSnapshot> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let fg_class = foreground_window_class_name(fg);
        if is_non_editable_shell_class(&fg_class) || is_terminal_window_class(&fg_class) {
            return None;
        }

        let com_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = com_hr == S_OK || com_hr == S_FALSE;
        let result = (|| -> Option<crate::platform::FocusedFieldSnapshot> {
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let elem = uia.GetFocusedElement().ok()?;
            let pid = elem.CurrentProcessId().ok()?;
            if pid <= 0 || pid == std::process::id() as i32 {
                return None;
            }

            let elem_hash = compute_uia_element_identity_hash(&elem);
            let is_password = elem
                .CurrentIsPassword()
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let is_enabled = elem
                .CurrentIsEnabled()
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let ctrl = elem.CurrentControlType().ok();
            let value_pattern = elem
                .GetCurrentPattern(UIA_ValuePatternId)
                .ok()
                .and_then(|u| u.cast::<IUIAutomationValuePattern>().ok());
            let is_read_only = value_pattern
                .as_ref()
                .and_then(|vp| vp.CurrentIsReadOnly().ok())
                .map(|b| b.as_bool())
                .unwrap_or(false);
            let has_text_edit = elem.GetCurrentPattern(UIA_TextEditPatternId).is_ok();
            let role_allowed = matches!(
                ctrl,
                Some(c)
                    if c == UIA_EditControlTypeId
                        || c == UIA_DocumentControlTypeId
                        || c == UIA_ComboBoxControlTypeId
            ) || has_text_edit;
            let editable = is_enabled && !is_read_only && role_allowed;

            crate::platform::snapshot_from_field_guard(
                (pid, elem_hash),
                role_allowed,
                is_password,
                editable,
                || {
                    if let Some(vp) = &value_pattern {
                        if let Ok(bstr) = vp.CurrentValue() {
                            let s = bstr.to_string();
                            if !s.is_empty() {
                                return Some(s);
                            }
                        }
                    }
                    if let Ok(unk) = elem.GetCurrentPattern(UIA_TextPatternId) {
                        if let Ok(tp) = unk.cast::<IUIAutomationTextPattern>() {
                            if let Ok(range) = tp.DocumentRange() {
                                if let Ok(bstr) = range.GetText(16_384) {
                                    return Some(bstr.to_string());
                                }
                            }
                        }
                    }
                    value_pattern
                        .and_then(|vp| vp.CurrentValue().ok())
                        .map(|b| b.to_string())
                },
            )
        })();

        if should_uninit {
            CoUninitialize();
        }
        result
    }
}

pub fn type_text_unicode(text: &str) -> Result<(), String> {
    type_text_unicode_paced(text, 4)
}

pub fn type_text_unicode_paced(text: &str, per_char_delay_ms: u64) -> Result<(), String> {
    let sanitized = text.replace('\r', " ").replace('\n', " ");
    let utf16: Vec<u16> = sanitized.encode_utf16().collect();
    if utf16.is_empty() {
        return Ok(());
    }

    for unit in utf16 {
        let down = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let up = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };

        let sent = unsafe { SendInput(&[down, up], std::mem::size_of::<INPUT>() as i32) };
        if sent != 2 {
            return Err(format!("SendInput unicode failed: sent {sent}/2 events"));
        }
        if per_char_delay_ms > 0 {
            std::thread::sleep(Duration::from_millis(per_char_delay_ms));
        }
    }
    Ok(())
}

pub fn send_backspaces(count: usize) -> Result<(), String> {
    if count == 0 {
        return Ok(());
    }

    let mut remaining = count;
    while remaining > 0 {
        let batch = remaining.min(16);
        let mut inputs = Vec::with_capacity(batch * 2);
        for _ in 0..batch {
            inputs.push(key_input(VK_BACK, KEYBD_EVENT_FLAGS(0)));
            inputs.push(key_input(VK_BACK, KEYEVENTF_KEYUP));
        }
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            return Err(format!("SendInput backspaces sent {sent}/{}", inputs.len()));
        }
        remaining -= batch;
        if remaining > 0 {
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    Ok(())
}

/// Selects `count` characters to the left of the caret via `Shift + Left`
/// so multi-line replacements can overwrite the draft atomically with one paste.
pub fn select_left_chars(count: usize) -> Result<(), String> {
    if count == 0 {
        return Ok(());
    }

    let shift_down = [key_input(VK_SHIFT, KEYBD_EVENT_FLAGS(0))];
    if unsafe { SendInput(&shift_down, std::mem::size_of::<INPUT>() as i32) } != 1 {
        return Err("SendInput Shift down failed".to_string());
    }

    let mut remaining = count;
    let mut err: Option<String> = None;
    while remaining > 0 {
        let batch = remaining.min(16);
        let mut inputs = Vec::with_capacity(batch * 2);
        for _ in 0..batch {
            inputs.push(key_input(VK_LEFT, KEYEVENTF_EXTENDEDKEY));
            inputs.push(key_input(VK_LEFT, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP));
        }
        let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            err = Some(format!(
                "SendInput Shift+Left sent {sent}/{}",
                inputs.len()
            ));
            break;
        }
        remaining -= batch;
        if remaining > 0 {
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    let shift_up = [key_input(VK_SHIFT, KEYEVENTF_KEYUP)];
    let _ = unsafe { SendInput(&shift_up, std::mem::size_of::<INPUT>() as i32) };
    std::thread::sleep(Duration::from_millis(12));

    match err {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

static CURSOR_DISTURBED: AtomicBool = AtomicBool::new(false);

pub fn reset_cursor_disturbed() {
    CURSOR_DISTURBED.store(false, Ordering::SeqCst);
}

pub fn is_cursor_disturbed() -> bool {
    CURSOR_DISTURBED.load(Ordering::SeqCst)
}

fn is_cursor_disturbing_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x08 // VK_BACK
            | 0x09 // VK_TAB
            | 0x0D // VK_RETURN
            | 0x21..=0x28 // VK_PRIOR..=VK_DOWN (PgUp, PgDn, End, Home, Left, Up, Right, Down)
            | 0x2E // VK_DELETE
    )
}

unsafe extern "system" fn ll_mouse_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        let msg = w_param.0 as u32;
        if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
            CURSOR_DISTURBED.store(true, Ordering::SeqCst);
        }
    }
    CallNextHookEx(None, n_code, w_param, l_param)
}

pub fn key_name_to_vk(name: &str) -> Option<u32> {
    match name.trim() {
        "RightAlt" | "AltRight" => Some(0xA5),
        "LeftAlt" | "AltLeft" => Some(0xA4),
        "RightCtrl" | "ControlRight" => Some(0xA3),
        "LeftCtrl" | "ControlLeft" => Some(0xA2),
        "RightShift" | "ShiftRight" => Some(0xA1),
        "LeftShift" | "ShiftLeft" => Some(0xA0),
        "LeftWin" | "MetaLeft" => Some(0x5B),
        "RightWin" | "MetaRight" => Some(0x5C),
        "CapsLock" => Some(0x14),
        "Space" => Some(0x20),
        "Tab" => Some(0x09),
        "Backquote" => Some(0xC0),
        "Minus" => Some(0xBD),
        "Equal" => Some(0xBB),
        "BracketLeft" => Some(0xDB),
        "BracketRight" => Some(0xDD),
        "Backslash" => Some(0xDC),
        "Semicolon" => Some(0xBA),
        "Quote" => Some(0xDE),
        "Comma" => Some(0xBC),
        "Period" => Some(0xBE),
        "Slash" => Some(0xBF),
        "Insert" => Some(0x2D),
        "Delete" => Some(0x2E),
        "Home" => Some(0x24),
        "End" => Some(0x23),
        "PageUp" => Some(0x21),
        "PageDown" => Some(0x22),
        "ArrowLeft" => Some(0x25),
        "ArrowUp" => Some(0x26),
        "ArrowRight" => Some(0x27),
        "ArrowDown" => Some(0x28),
        "Pause" => Some(0x13),
        "ScrollLock" => Some(0x91),
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        s if s.starts_with("Numpad") && s.len() == 7 => {
            let ch = s.as_bytes()[6];
            if ch.is_ascii_digit() {
                Some(0x60 + (ch - b'0') as u32)
            } else {
                None
            }
        }
        s if s.starts_with("Key") && s.len() == 4 => {
            let ch = s.as_bytes()[3];
            if ch.is_ascii_uppercase() {
                Some(ch as u32)
            } else if ch.is_ascii_lowercase() {
                Some((ch - 32) as u32)
            } else {
                None
            }
        }
        s if s.starts_with("Digit") && s.len() == 6 => {
            let ch = s.as_bytes()[5];
            if ch.is_ascii_digit() {
                Some(ch as u32)
            } else {
                None
            }
        }
        s if s.len() == 1 => {
            let ch = s.as_bytes()[0].to_ascii_uppercase();
            if ch.is_ascii_alphanumeric() {
                Some(ch as u32)
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn vk_to_key_name(vk: u32) -> Option<String> {
    match vk {
        0xA5 => Some("RightAlt".to_string()),
        0xA4 | 0x12 => Some("LeftAlt".to_string()),
        0xA3 => Some("RightCtrl".to_string()),
        0xA2 | 0x11 => Some("LeftCtrl".to_string()),
        0xA1 => Some("RightShift".to_string()),
        0xA0 | 0x10 => Some("LeftShift".to_string()),
        0x5B => Some("LeftWin".to_string()),
        0x5C => Some("RightWin".to_string()),
        0x1B => Some("Escape".to_string()),
        0x14 => Some("CapsLock".to_string()),
        0x20 => Some("Space".to_string()),
        0x09 => Some("Tab".to_string()),
        0xC0 => Some("Backquote".to_string()),
        0xBD => Some("Minus".to_string()),
        0xBB => Some("Equal".to_string()),
        0xDB => Some("BracketLeft".to_string()),
        0xDD => Some("BracketRight".to_string()),
        0xDC => Some("Backslash".to_string()),
        0xBA => Some("Semicolon".to_string()),
        0xDE => Some("Quote".to_string()),
        0xBC => Some("Comma".to_string()),
        0xBE => Some("Period".to_string()),
        0xBF => Some("Slash".to_string()),
        0x2D => Some("Insert".to_string()),
        0x2E => Some("Delete".to_string()),
        0x24 => Some("Home".to_string()),
        0x23 => Some("End".to_string()),
        0x21 => Some("PageUp".to_string()),
        0x22 => Some("PageDown".to_string()),
        0x25 => Some("ArrowLeft".to_string()),
        0x26 => Some("ArrowUp".to_string()),
        0x27 => Some("ArrowRight".to_string()),
        0x28 => Some("ArrowDown".to_string()),
        0x13 => Some("Pause".to_string()),
        0x91 => Some("ScrollLock".to_string()),
        0x70..=0x7B => Some(format!("F{}", vk - 0x70 + 1)),
        0x41..=0x5A => Some(format!("Key{}", (vk as u8) as char)),
        0x30..=0x39 => Some(format!("Digit{}", (vk as u8) as char)),
        0x60..=0x69 => Some(format!("Numpad{}", vk - 0x60)),
        _ => None,
    }
}

const MOD_BIT_LALT: u8 = 1 << 0;
const MOD_BIT_RALT: u8 = 1 << 1;
const MOD_BIT_LCTRL: u8 = 1 << 2;
const MOD_BIT_RCTRL: u8 = 1 << 3;
const MOD_BIT_LSHIFT: u8 = 1 << 4;
const MOD_BIT_RSHIFT: u8 = 1 << 5;
const MOD_BIT_LWIN: u8 = 1 << 6;
const MOD_BIT_RWIN: u8 = 1 << 7;

fn vk_to_mod_bits(vk: u32) -> u8 {
    match vk {
        0xA4 => MOD_BIT_LALT,
        0xA5 => MOD_BIT_RALT,
        0x12 => MOD_BIT_LALT | MOD_BIT_RALT,
        0xA2 => MOD_BIT_LCTRL,
        0xA3 => MOD_BIT_RCTRL,
        0x11 => MOD_BIT_LCTRL | MOD_BIT_RCTRL,
        0xA0 => MOD_BIT_LSHIFT,
        0xA1 => MOD_BIT_RSHIFT,
        0x10 => MOD_BIT_LSHIFT | MOD_BIT_RSHIFT,
        0x5B => MOD_BIT_LWIN,
        0x5C => MOD_BIT_RWIN,
        _ => 0,
    }
}

fn canonical_modifier_group(modifier: &str) -> Option<&'static str> {
    match modifier.trim() {
        "Alt" | "Option" => Some("Alt"),
        "Ctrl" | "Control" => Some("Ctrl"),
        "Shift" => Some("Shift"),
        "Win" | "Super" | "Cmd" | "Command" | "Meta" => Some("Win"),
        _ => None,
    }
}

fn modifier_bits_for_group(group: &str) -> u8 {
    match canonical_modifier_group(group) {
        Some("Alt") => MOD_BIT_LALT | MOD_BIT_RALT,
        Some("Ctrl") => MOD_BIT_LCTRL | MOD_BIT_RCTRL,
        Some("Shift") => MOD_BIT_LSHIFT | MOD_BIT_RSHIFT,
        Some("Win") => MOD_BIT_LWIN | MOD_BIT_RWIN,
        _ => 0,
    }
}

fn vk_intrinsic_modifier_group(vk: u32) -> Option<&'static str> {
    match vk {
        0x12 | 0xA4 | 0xA5 => Some("Alt"),
        0x11 | 0xA2 | 0xA3 => Some("Ctrl"),
        0x10 | 0xA0 | 0xA1 => Some("Shift"),
        0x5B | 0x5C => Some("Win"),
        _ => None,
    }
}

fn digits_match_vk(vk: u32, target_vk: u32) -> bool {
    if vk == target_vk {
        return true;
    }
    (0x30..=0x39).contains(&target_vk) && vk == (0x60 + (target_vk - 0x30))
}

fn is_modifier_pressed(modifier: &str) -> bool {
    unsafe {
        match canonical_modifier_group(modifier) {
            Some("Alt") => {
                (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(0xA4) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(0xA5) as u16 & 0x8000) != 0
            }
            Some("Ctrl") => {
                (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(0xA2) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(0xA3) as u16 & 0x8000) != 0
            }
            Some("Shift") => {
                (GetAsyncKeyState(0x10) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(0xA0) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(0xA1) as u16 & 0x8000) != 0
            }
            Some("Win") => {
                (GetAsyncKeyState(0x5B) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(0x5C) as u16 & 0x8000) != 0
            }
            _ => false,
        }
    }
}

fn is_modifier_pressed_with_swallowed(swallowed_mods: u8, modifier: &str) -> bool {
    (swallowed_mods & modifier_bits_for_group(modifier)) != 0 || is_modifier_pressed(modifier)
}

fn vk_matches_modifier(vk: u32, modifier: &str) -> bool {
    match canonical_modifier_group(modifier) {
        Some("Alt") => vk == 0x12 || vk == 0xA4 || vk == 0xA5,
        Some("Ctrl") => vk == 0x11 || vk == 0xA2 || vk == 0xA3,
        Some("Shift") => vk == 0x10 || vk == 0xA0 || vk == 0xA1,
        Some("Win") => vk == 0x5B || vk == 0x5C,
        _ => false,
    }
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0xA4 | 0xA5 | 0x5B | 0x5C
    )
}

fn is_menu_or_win_modifier_vk(vk: u32) -> bool {
    matches!(vk, 0x12 | 0xA4 | 0xA5 | 0x5B | 0x5C)
}

fn should_swallow_hold_keyup(vk: u32) -> bool {
    !is_modifier_vk(vk)
}

fn send_menu_mask_key() {
    const VK_MENU_MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);
    let inputs = [
        key_input(VK_MENU_MASK, KEYBD_EVENT_FLAGS(0)),
        key_input(VK_MENU_MASK, KEYEVENTF_KEYUP),
    ];
    let _ = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

fn vk_matches_binding_with_state<F, G>(
    vk: u32,
    binding: &HotkeyBinding,
    swallowed_mods: u8,
    async_group_pressed: F,
    async_vk_pressed: G,
) -> bool
where
    F: Fn(&str) -> bool,
    G: Fn(u32) -> bool,
{
    if binding.key.trim().is_empty() {
        return false;
    }
    let Some(target_vk) = key_name_to_vk(&binding.key) else {
        return false;
    };
    let group_down = |g: &str| -> bool {
        (swallowed_mods & modifier_bits_for_group(g)) != 0 || async_group_pressed(g)
    };
    let no_extra_modifiers = |allowed_intrinsic: Option<&str>| -> bool {
        const GROUPS: [&str; 4] = ["Ctrl", "Alt", "Shift", "Win"];
        for g in GROUPS {
            if allowed_intrinsic == Some(g) {
                continue;
            }
            if binding
                .modifiers
                .iter()
                .any(|m| canonical_modifier_group(m.as_str()) == Some(g))
            {
                continue;
            }
            if group_down(g) {
                return false;
            }
        }
        true
    };

    if digits_match_vk(vk, target_vk) {
        return binding.modifiers.iter().all(|m| group_down(m.as_str()))
            && no_extra_modifiers(vk_intrinsic_modifier_group(target_vk));
    }
    if is_modifier_vk(target_vk)
        && !binding.modifiers.is_empty()
        && binding
            .modifiers
            .iter()
            .any(|m| vk_matches_modifier(vk, m.as_str()))
    {
        let target_held =
            (swallowed_mods & vk_to_mod_bits(target_vk)) != 0 || async_vk_pressed(target_vk);
        return target_held
            && binding
                .modifiers
                .iter()
                .all(|m| vk_matches_modifier(vk, m.as_str()) || group_down(m.as_str()))
            && no_extra_modifiers(vk_intrinsic_modifier_group(target_vk));
    }
    false
}

fn matches_binding(vk: u32, binding: &HotkeyBinding, swallowed_mods: u8) -> bool {
    vk_matches_binding_with_state(
        vk,
        binding,
        swallowed_mods,
        is_modifier_pressed,
        |target_vk| unsafe { (GetAsyncKeyState(target_vk as i32) as u16 & 0x8000) != 0 },
    )
}

static HOOK_EPOCH: OnceLock<Instant> = OnceLock::new();

fn hook_now_ms() -> u64 {
    let origin = HOOK_EPOCH.get_or_init(Instant::now);
    (origin.elapsed().as_millis().min((u64::MAX - 1) as u128) as u64).saturating_add(1)
}

fn try_latch_meeting_press(slot_ms: &AtomicU64, now_ms: u64) -> bool {
    const REPEAT_DEBOUNCE_MS: u64 = 650;
    loop {
        let prev = slot_ms.load(Ordering::Acquire);
        if prev != 0 && now_ms.saturating_sub(prev) < REPEAT_DEBOUNCE_MS {
            return false;
        }
        if slot_ms
            .compare_exchange_weak(prev, now_ms, Ordering::SeqCst, Ordering::Relaxed)
            .is_ok()
        {
            return true;
        }
    }
}

struct HookSharedState {
    config: Arc<RwLock<HotkeyRuntimeConfig>>,
    capture_mode: Arc<AtomicBool>,
    capture_state: Mutex<HotkeyCaptureState>,
    suppress_vk_until_up: AtomicU32,
    swallowed_modifiers: AtomicU8,
    toggle_active: Arc<AtomicBool>,
    event_tx: mpsc::Sender<HotkeyAction>,
    hold_held: AtomicBool,
    hold_menu_mask_pending: AtomicBool,
    toggle_key_held: AtomicBool,
    review_held: AtomicBool,
    meeting_offline_held_ms: AtomicU64,
    meeting_online_held_ms: AtomicU64,
    meeting_pause_held_ms: AtomicU64,
}

impl HookSharedState {
    fn clear_key_up_latches(&self, cfg: &HotkeyRuntimeConfig, vk: u32) {
        if let Some(ref tb) = cfg.toggle_binding {
            if key_name_to_vk(&tb.key) == Some(vk) {
                self.toggle_key_held.store(false, Ordering::SeqCst);
            }
        }
        if let Some(ref rb) = cfg.review_binding {
            if key_name_to_vk(&rb.key) == Some(vk) {
                self.review_held.store(false, Ordering::SeqCst);
            }
        }
        if let Some(ref mb1) = cfg.meeting_offline_binding {
            if key_name_to_vk(&mb1.key).is_some_and(|tv| digits_match_vk(vk, tv)) {
                self.meeting_offline_held_ms.store(0, Ordering::SeqCst);
            }
        }
        if let Some(ref mb2) = cfg.meeting_online_binding {
            if key_name_to_vk(&mb2.key).is_some_and(|tv| digits_match_vk(vk, tv)) {
                self.meeting_online_held_ms.store(0, Ordering::SeqCst);
            }
        }
        if let Some(ref mb3) = cfg.meeting_pause_binding {
            if key_name_to_vk(&mb3.key).is_some_and(|tv| digits_match_vk(vk, tv)) {
                self.meeting_pause_held_ms.store(0, Ordering::SeqCst);
            }
        }
    }
}

static HOOK_STATE: OnceLock<HookSharedState> = OnceLock::new();

pub fn reset_hotkey_capture_state() {
    if let Some(shared) = HOOK_STATE.get() {
        if let Ok(mut st) = shared.capture_state.lock() {
            st.reset();
        }
        shared.suppress_vk_until_up.store(0, Ordering::SeqCst);
        shared.swallowed_modifiers.store(0, Ordering::SeqCst);
        shared.hold_held.store(false, Ordering::SeqCst);
        shared.hold_menu_mask_pending.store(false, Ordering::SeqCst);
        shared.toggle_key_held.store(false, Ordering::SeqCst);
        shared.review_held.store(false, Ordering::SeqCst);
        shared.meeting_offline_held_ms.store(0, Ordering::SeqCst);
        shared.meeting_online_held_ms.store(0, Ordering::SeqCst);
        shared.meeting_pause_held_ms.store(0, Ordering::SeqCst);
    }
}

unsafe extern "system" fn ll_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code < 0 {
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    let kb = &*(l_param.0 as *const KBDLLHOOKSTRUCT);
    // Ignore synthetic SendInput events (LLKHF_INJECTED = 0x10) to avoid feedback loops.
    if (kb.flags.0 & 0x10) != 0 {
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    let Some(shared) = HOOK_STATE.get() else {
        return CallNextHookEx(None, n_code, w_param, l_param);
    };

    let msg = w_param.0 as u32;
    let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    let vk = kb.vkCode;

    if is_up {
        let mod_bits = vk_to_mod_bits(vk);
        if mod_bits != 0 {
            shared.swallowed_modifiers.fetch_and(!mod_bits, Ordering::SeqCst);
        }
    }

    if shared.capture_mode.load(Ordering::Relaxed) {
        if let Some(key_name) = vk_to_key_name(vk) {
            if let Ok(mut st) = shared.capture_state.try_lock() {
                match st.on_key_event(&key_name, is_down) {
                    CaptureOutcome::Captured(binding) => {
                        shared.capture_mode.store(false, Ordering::SeqCst);
                        if !is_modifier_vk(vk) {
                            shared.suppress_vk_until_up.store(vk, Ordering::SeqCst);
                        }
                        let _ = shared.event_tx.send(HotkeyAction::Captured(binding));
                    }
                    CaptureOutcome::Cancelled => {
                        shared.capture_mode.store(false, Ordering::SeqCst);
                        shared.suppress_vk_until_up.store(vk, Ordering::SeqCst);
                        let _ = shared.event_tx.send(HotkeyAction::CaptureCancelled);
                    }
                    CaptureOutcome::Preview(mods) => {
                        let _ = shared.event_tx.send(HotkeyAction::CapturePreview(mods));
                    }
                    CaptureOutcome::None => {}
                }
            }
        }
        if is_down {
            return LRESULT(1);
        }
        if is_up {
            if is_modifier_vk(vk) {
                if is_menu_or_win_modifier_vk(vk)
                    && (msg == WM_SYSKEYUP
                        || (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0)
                {
                    send_menu_mask_key();
                }
                return CallNextHookEx(None, n_code, w_param, l_param);
            }
            return LRESULT(1);
        }
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    if is_up {
        if let Ok(cfg_guard) = shared.config.try_read() {
            shared.clear_key_up_latches(&cfg_guard, vk);
        }
    }

    let suppressed_vk = shared.suppress_vk_until_up.load(Ordering::Relaxed);
    if suppressed_vk != 0 && vk == suppressed_vk {
        if is_down {
            return LRESULT(1);
        }
        if is_up {
            shared.suppress_vk_until_up.store(0, Ordering::SeqCst);
            if !is_modifier_vk(vk) {
                return LRESULT(1);
            }
        }
    }

    let Ok(cfg) = shared.config.try_read() else {
        return CallNextHookEx(None, n_code, w_param, l_param);
    };

    // Always release hold menu mask and key latches on key-up.
    if is_up {
        if !shared.hold_held.load(Ordering::Relaxed)
            && cfg
                .hold_binding
                .as_ref()
                .and_then(|b| key_name_to_vk(&b.key))
                == Some(vk)
            && shared.hold_menu_mask_pending.swap(false, Ordering::SeqCst)
            && is_menu_or_win_modifier_vk(vk)
            && (msg == WM_SYSKEYUP || (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0)
        {
            send_menu_mask_key();
        }
        shared.clear_key_up_latches(&cfg, vk);
    }

    let swallowed_mods = shared.swallowed_modifiers.load(Ordering::Relaxed);

    // Meeting Mode hotkeys (default Alt+1 / Alt+2 / Alt+3) take precedence even if RightAlt started Hold-to-Talk.
    if cfg.global_enabled && cfg.meeting_enabled && is_down {
        let matched_meeting = if cfg
            .meeting_offline_binding
            .as_ref()
            .is_some_and(|b| matches_binding(vk, b, swallowed_mods))
        {
            Some((
                &shared.meeting_offline_held_ms,
                HotkeyAction::MeetingOfflineToggle,
            ))
        } else if cfg
            .meeting_online_binding
            .as_ref()
            .is_some_and(|b| matches_binding(vk, b, swallowed_mods))
        {
            Some((
                &shared.meeting_online_held_ms,
                HotkeyAction::MeetingOnlineToggle,
            ))
        } else if cfg
            .meeting_pause_binding
            .as_ref()
            .is_some_and(|b| matches_binding(vk, b, swallowed_mods))
        {
            Some((
                &shared.meeting_pause_held_ms,
                HotkeyAction::MeetingPauseToggle,
            ))
        } else {
            None
        };

        if let Some((held_slot, action)) = matched_meeting {
            shared.hold_menu_mask_pending.store(false, Ordering::SeqCst);
            if shared.hold_held.swap(false, Ordering::SeqCst)
                || shared.toggle_active.load(Ordering::Relaxed)
            {
                let _ = shared.event_tx.send(HotkeyAction::CancelListening);
            }
            if is_modifier_pressed_with_swallowed(swallowed_mods, "Alt")
                || is_modifier_pressed_with_swallowed(swallowed_mods, "Win")
            {
                send_menu_mask_key();
            }
            if !is_modifier_vk(vk) {
                shared.suppress_vk_until_up.store(vk, Ordering::SeqCst);
            }
            if try_latch_meeting_press(held_slot, hook_now_ms()) {
                let _ = shared.event_tx.send(action);
            }
            return LRESULT(1);
        }
    }

    // Active Hold-to-Talk session handling.
    if shared.hold_held.load(Ordering::Relaxed) {
        if is_down && vk == 0x1B {
            shared.hold_held.store(false, Ordering::SeqCst);
            let _ = shared.event_tx.send(HotkeyAction::CancelListening);
            return LRESULT(1);
        }

        if let Some(ref hold_hk) = cfg.hold_binding {
            let trigger_match = key_name_to_vk(&hold_hk.key) == Some(vk);
            let modifier_released = hold_hk
                .modifiers
                .iter()
                .any(|m| vk_matches_modifier(vk, m.as_str()));

            if is_up && (trigger_match || modifier_released) {
                shared.hold_held.store(false, Ordering::SeqCst);
                let _ = shared.hold_menu_mask_pending.swap(false, Ordering::SeqCst);
                let _ = shared.event_tx.send(HotkeyAction::HoldUp);
                if trigger_match && should_swallow_hold_keyup(vk) {
                    return LRESULT(1);
                }
                if trigger_match
                    && is_menu_or_win_modifier_vk(vk)
                    && (msg == WM_SYSKEYUP
                        || (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0)
                {
                    send_menu_mask_key();
                }
                return CallNextHookEx(None, n_code, w_param, l_param);
            }

            if is_down && trigger_match {
                return LRESULT(1);
            }

            if is_down && !trigger_match && is_cursor_disturbing_vk(vk) {
                CURSOR_DISTURBED.store(true, Ordering::SeqCst);
            }
        } else {
            shared.hold_held.store(false, Ordering::SeqCst);
        }
    } else if is_down && is_cursor_disturbing_vk(vk) {
        CURSOR_DISTURBED.store(true, Ordering::SeqCst);
    }

    // Active Toggle (continuous hands-free) session handling.
    if shared.toggle_active.load(Ordering::Relaxed) {
        if is_down && vk == 0x0D {
            let _ = shared.event_tx.send(HotkeyAction::ToggleConfirmEnd);
            return LRESULT(1);
        }
        if is_down && vk == 0x1B {
            let _ = shared.event_tx.send(HotkeyAction::CancelListening);
            return LRESULT(1);
        }
        if let Some(ref toggle_hk) = cfg.toggle_binding {
            if is_down && matches_binding(vk, toggle_hk, swallowed_mods) {
                if !shared.toggle_key_held.swap(true, Ordering::SeqCst) {
                    let _ = shared.event_tx.send(HotkeyAction::ToggleTrigger);
                }
                return LRESULT(1);
            }
        }
    }

    if !cfg.global_enabled {
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    // Check Toggle hotkey BEFORE Hold hotkey so combos (e.g. Ctrl+Shift+Space) take precedence over LeftCtrl.
    if cfg.toggle_enabled {
        if let Some(ref toggle_hk) = cfg.toggle_binding {
            if is_down && matches_binding(vk, toggle_hk, swallowed_mods) {
                if !shared.toggle_key_held.swap(true, Ordering::SeqCst) {
                    let _ = shared.event_tx.send(HotkeyAction::ToggleTrigger);
                }
                return LRESULT(1);
            }
        }
    }

    if cfg.hold_enabled {
        if let Some(ref hold_hk) = cfg.hold_binding {
            if is_down && matches_binding(vk, hold_hk, swallowed_mods) {
                let mod_bits = vk_to_mod_bits(vk);
                if mod_bits != 0 {
                    shared.swallowed_modifiers.fetch_or(mod_bits, Ordering::SeqCst);
                }
                if !shared.hold_held.swap(true, Ordering::SeqCst) {
                    if is_menu_or_win_modifier_vk(vk) {
                        shared.hold_menu_mask_pending.store(true, Ordering::SeqCst);
                    }
                    let _ = shared.event_tx.send(HotkeyAction::HoldDown);
                }
                return LRESULT(1);
            }
        }
    }

    if let Some(ref review_hk) = cfg.review_binding {
        if is_down && matches_binding(vk, review_hk, swallowed_mods) {
            if !shared.review_held.swap(true, Ordering::SeqCst) {
                let _ = shared.event_tx.send(HotkeyAction::ReviewToggle);
            }
            return LRESULT(1);
        }
    }

    CallNextHookEx(None, n_code, w_param, l_param)
}

pub fn start_hotkey_hook(
    config: Arc<RwLock<HotkeyRuntimeConfig>>,
    capture_mode: Arc<AtomicBool>,
    toggle_active: Arc<AtomicBool>,
    event_tx: mpsc::Sender<HotkeyAction>,
) {
    let _ = HOOK_STATE.set(HookSharedState {
        config,
        capture_mode,
        capture_state: Mutex::new(HotkeyCaptureState::default()),
        suppress_vk_until_up: AtomicU32::new(0),
        swallowed_modifiers: AtomicU8::new(0),
        toggle_active,
        event_tx,
        hold_held: AtomicBool::new(false),
        hold_menu_mask_pending: AtomicBool::new(false),
        toggle_key_held: AtomicBool::new(false),
        review_held: AtomicBool::new(false),
        meeting_offline_held_ms: AtomicU64::new(0),
        meeting_online_held_ms: AtomicU64::new(0),
        meeting_pause_held_ms: AtomicU64::new(0),
    });

    std::thread::spawn(|| unsafe {
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0) else {
            eprintln!("warning: failed to install WH_KEYBOARD_LL hotkey hook");
            return;
        };
        let mouse_hook = SetWindowsHookExW(WH_MOUSE_LL, Some(ll_mouse_proc), None, 0).ok();
        if mouse_hook.is_none() {
            eprintln!("warning: failed to install WH_MOUSE_LL cursor guard hook");
        }
        // Periodic 15s watchdog reconciles stale swallowed modifiers / keyup latches after UAC or sleep.
        let _ = SetTimer(None, 0, 15_000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            if msg.message == WM_TIMER {
                if let Some(shared) = HOOK_STATE.get() {
                    if !is_modifier_pressed("Alt")
                        && !is_modifier_pressed("Ctrl")
                        && !is_modifier_pressed("Shift")
                        && !is_modifier_pressed("Win")
                    {
                        shared.swallowed_modifiers.store(0, Ordering::SeqCst);
                    }
                    let svk = shared.suppress_vk_until_up.load(Ordering::Relaxed);
                    if svk != 0 && (GetAsyncKeyState(svk as i32) as u16 & 0x8000) == 0 {
                        shared.suppress_vk_until_up.store(0, Ordering::SeqCst);
                    }
                    let now = hook_now_ms();
                    for slot in [
                        &shared.meeting_offline_held_ms,
                        &shared.meeting_online_held_ms,
                        &shared.meeting_pause_held_ms,
                    ] {
                        let prev = slot.load(Ordering::Relaxed);
                        if prev != 0 && now.saturating_sub(prev) >= 650 {
                            slot.store(0, Ordering::SeqCst);
                        }
                    }
                }
            }
        }
        if let Some(mh) = mouse_hook {
            let _ = UnhookWindowsHookEx(mh);
        }
        let _ = UnhookWindowsHookEx(hook);
    });
}

static SINGLE_INSTANCE_MUTEX: OnceLock<isize> = OnceLock::new();

fn normalize_win_exe_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    let without_verbatim = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    without_verbatim.replace('/', "\\").to_ascii_lowercase()
}

fn is_different_shion_install_path(existing: &str, current: &str) -> bool {
    let a = normalize_win_exe_path(existing);
    let b = normalize_win_exe_path(current);
    let ends_exe = |p: &str| p == "shion-type.exe" || p.ends_with("\\shion-type.exe");
    ends_exe(&a) && ends_exe(&b) && a != b
}

fn build_exe_stamp(exe: &std::path::Path) -> String {
    let norm = normalize_win_exe_path(&exe.to_string_lossy());
    let (size, mtime_secs) = std::fs::metadata(exe)
        .map(|m| {
            let secs = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            (m.len(), secs)
        })
        .unwrap_or((0, 0));
    format!("{norm}|{size}|{mtime_secs}")
}

fn daemon_stamp_path() -> std::path::PathBuf {
    resolve_desktop_config_dir().join("hotkey_daemon.stamp")
}

unsafe fn query_hwnd_pid_and_exe(hwnd: HWND) -> (u32, Option<String>) {
    let mut pid: u32 = 0;
    let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return (0, None);
    }
    let Ok(proc_h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return (pid, None);
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(proc_h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
        .is_ok();
    let _ = CloseHandle(proc_h);
    let exe = (ok && len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]));
    (pid, exe)
}

unsafe fn terminate_stale_pid(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let Ok(proc_h) = OpenProcess(PROCESS_TERMINATE, false, pid) else {
        return false;
    };
    let ok = TerminateProcess(proc_h, 0).is_ok();
    let _ = CloseHandle(proc_h);
    ok
}

fn signal_wake_daemon_quit() {
    let quit_event_name = to_wide_z("Local\\ShionType_HotkeyDaemonQuit_v1");
    unsafe {
        if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(quit_event_name.as_ptr())) {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
    }
}

pub fn acquire_single_instance_or_focus_existing(focus_existing: bool) -> bool {
    let mutex_name: Vec<u16> = "Local\\ShionType_SingleInstance_v1\0"
        .encode_utf16()
        .collect();
    unsafe {
        let Ok(handle) = CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) else {
            return true;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let mut handed_off = false;
            if focus_existing {
                let title: Vec<u16> = "ShionType\0".encode_utf16().collect();
                if let Ok(hwnd) = FindWindowW(None, PCWSTR(title.as_ptr())) {
                    if !hwnd.0.is_null() {
                        let (pid, existing_exe_opt) = query_hwnd_pid_and_exe(hwnd);
                        let should_replace = existing_exe_opt
                            .zip(std::env::current_exe().ok())
                            .is_some_and(|(existing_exe, cur_exe)| {
                                is_different_shion_install_path(
                                    &existing_exe,
                                    &cur_exe.to_string_lossy(),
                                )
                            });
                        if should_replace && terminate_stale_pid(pid) {
                            signal_wake_daemon_quit();
                            handed_off = true;
                        } else {
                            let _ = ShowWindow(hwnd, SW_SHOW);
                            let _ = ShowWindow(hwnd, SW_RESTORE);
                            let _ = BringWindowToTop(hwnd);
                            let _ = SetForegroundWindow(hwnd);
                        }
                    }
                }
            }
            let _ = CloseHandle(handle);
            if handed_off {
                for _ in 0..15 {
                    std::thread::sleep(Duration::from_millis(100));
                    if let Ok(retry_h) = CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) {
                        if GetLastError() != ERROR_ALREADY_EXISTS {
                            let _ = SINGLE_INSTANCE_MUTEX.set(retry_h.0 as isize);
                            return true;
                        }
                        let _ = CloseHandle(retry_h);
                    }
                }
            }
            return false;
        }
        let _ = SINGLE_INSTANCE_MUTEX.set(handle.0 as isize);
        true
    }
}

pub fn is_hotkey_binding_currently_pressed(binding: &HotkeyBinding) -> bool {
    if binding.key.trim().is_empty() {
        return false;
    }
    let Some(vk) = key_name_to_vk(&binding.key) else {
        return false;
    };
    let key_down = unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 };
    key_down
        && binding
            .modifiers
            .iter()
            .all(|m| is_modifier_pressed(m.as_str()))
}

pub fn arm_hold_hotkey_latched() {
    if let Some(shared) = HOOK_STATE.get() {
        shared.hold_held.store(true, Ordering::SeqCst);
    }
}

fn is_named_mutex_running(wide_z_name: &[u16]) -> bool {
    unsafe {
        // SYNCHRONIZE = 0x0010_0000
        if let Ok(h) = OpenMutexW(
            SYNCHRONIZATION_ACCESS_RIGHTS(0x0010_0000),
            false,
            PCWSTR(wide_z_name.as_ptr()),
        ) {
            let _ = CloseHandle(h);
            true
        } else {
            false
        }
    }
}

fn is_main_instance_running() -> bool {
    let mutex_name = to_wide_z("Local\\ShionType_SingleInstance_v1");
    is_named_mutex_running(&mutex_name)
}

fn is_wake_daemon_running() -> bool {
    let mutex_name = to_wide_z("Local\\ShionType_HotkeyDaemon_v1");
    is_named_mutex_running(&mutex_name)
}

fn to_wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn sync_startup_and_wake_daemon(auto_start_on_login: bool, wake_daemon_enabled: bool) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe_str = exe.to_string_lossy();
    let run_subkey = to_wide_z("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let main_val_name = to_wide_z("ShionType");
    let daemon_val_name = to_wide_z("ShionTypeHotkeyDaemon");
    let quit_event_name = to_wide_z("Local\\ShionType_HotkeyDaemonQuit_v1");

    unsafe {
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(run_subkey.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        ) == ERROR_SUCCESS
        {
            if auto_start_on_login {
                let cmd_wide = to_wide_z(&format!("\"{exe_str}\" --background"));
                let byte_len = cmd_wide.len() * std::mem::size_of::<u16>();
                let bytes = std::slice::from_raw_parts(cmd_wide.as_ptr() as *const u8, byte_len);
                let _ = RegSetValueExW(
                    hkey,
                    PCWSTR(main_val_name.as_ptr()),
                    0,
                    REG_SZ,
                    Some(bytes),
                );
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(main_val_name.as_ptr()));
            }

            if wake_daemon_enabled {
                let cmd_wide = to_wide_z(&format!("\"{exe_str}\" --hotkey-daemon"));
                let byte_len = cmd_wide.len() * std::mem::size_of::<u16>();
                let bytes = std::slice::from_raw_parts(cmd_wide.as_ptr() as *const u8, byte_len);
                let _ = RegSetValueExW(
                    hkey,
                    PCWSTR(daemon_val_name.as_ptr()),
                    0,
                    REG_SZ,
                    Some(bytes),
                );
            } else {
                let _ = RegDeleteValueW(hkey, PCWSTR(daemon_val_name.as_ptr()));
            }
            let _ = RegCloseKey(hkey);
        }

        if wake_daemon_enabled {
            let my_stamp = build_exe_stamp(&exe);
            let stamp_path = daemon_stamp_path();
            if is_wake_daemon_running() {
                let active_stamp = std::fs::read_to_string(&stamp_path)
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                if active_stamp == my_stamp {
                    if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(quit_event_name.as_ptr())) {
                        let _ = ResetEvent(ev);
                        let _ = CloseHandle(ev);
                    }
                    return;
                }
                // An older build or another install directory owns the wake daemon; replace it cleanly.
                if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(quit_event_name.as_ptr())) {
                    let _ = SetEvent(ev);
                    let _ = CloseHandle(ev);
                }
                for _ in 0..22 {
                    std::thread::sleep(Duration::from_millis(100));
                    if !is_wake_daemon_running() {
                        break;
                    }
                }
            }
            if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(quit_event_name.as_ptr())) {
                let _ = ResetEvent(ev);
                let _ = CloseHandle(ev);
            }
        } else if let Ok(ev) =
            OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR(quit_event_name.as_ptr()))
        {
            let _ = SetEvent(ev);
            let _ = CloseHandle(ev);
        }
    }

    if wake_daemon_enabled {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new(&exe)
            .arg("--hotkey-daemon")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
}

struct DaemonHookState {
    config: Arc<RwLock<HotkeyRuntimeConfig>>,
    last_spawn_epoch_ms: std::sync::atomic::AtomicU64,
    exe_path: std::path::PathBuf,
}

static DAEMON_STATE: OnceLock<DaemonHookState> = OnceLock::new();

unsafe extern "system" fn daemon_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code < 0 {
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    let kb = &*(l_param.0 as *const KBDLLHOOKSTRUCT);
    if (kb.flags.0 & 0x10) != 0 {
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    let msg = w_param.0 as u32;
    if msg != WM_KEYDOWN && msg != WM_SYSKEYDOWN {
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    // Completely passive while main ShionType instance owns hotkeys.
    if is_main_instance_running() {
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    let Some(shared) = DAEMON_STATE.get() else {
        return CallNextHookEx(None, n_code, w_param, l_param);
    };

    let Ok(cfg) = shared.config.try_read() else {
        return CallNextHookEx(None, n_code, w_param, l_param);
    };
    if !cfg.global_enabled {
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    let vk = kb.vkCode;
    let trigger: Option<&'static str> = if cfg.meeting_enabled
        && cfg
            .meeting_offline_binding
            .as_ref()
            .is_some_and(|b| matches_binding(vk, b, 0))
    {
        Some("meeting_offline")
    } else if cfg.meeting_enabled
        && cfg
            .meeting_online_binding
            .as_ref()
            .is_some_and(|b| matches_binding(vk, b, 0))
    {
        Some("meeting_online")
    } else if cfg.toggle_enabled
        && cfg
            .toggle_binding
            .as_ref()
            .is_some_and(|b| matches_binding(vk, b, 0))
    {
        Some("toggle")
    } else if cfg.hold_enabled
        && cfg
            .hold_binding
            .as_ref()
            .is_some_and(|b| matches_binding(vk, b, 0))
    {
        Some("hold")
    } else if cfg
        .review_binding
        .as_ref()
        .is_some_and(|b| matches_binding(vk, b, 0))
    {
        Some("review")
    } else {
        None
    };

    if let Some(trig) = trigger {
        let now = crate::domain::epoch_ms_now();
        let prev = shared.last_spawn_epoch_ms.load(Ordering::Relaxed);
        if now.saturating_sub(prev) >= 2500
            && shared
                .last_spawn_epoch_ms
                .compare_exchange(prev, now, Ordering::SeqCst, Ordering::Relaxed)
                .is_ok()
        {
            let exe = shared.exe_path.clone();
            std::thread::spawn(move || {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                let _ = std::process::Command::new(&exe)
                    .arg("--background")
                    .arg(format!("--trigger={trig}"))
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn();
            });
        }
        return LRESULT(1);
    }

    CallNextHookEx(None, n_code, w_param, l_param)
}

fn resolve_desktop_config_dir() -> std::path::PathBuf {
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let primary = std::path::PathBuf::from(appdata).join("com.shiontype.desktop");
        if primary.exists() {
            return primary;
        }
        return primary;
    }
    std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."))
}

pub fn run_hotkey_wake_daemon() {
    let mutex_name = to_wide_z("Local\\ShionType_HotkeyDaemon_v1");
    let daemon_mutex = unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) };
    let Ok(mutex_handle) = daemon_mutex else {
        return;
    };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe {
            let _ = CloseHandle(mutex_handle);
        }
        return;
    }

    let quit_event_name = to_wide_z("Local\\ShionType_HotkeyDaemonQuit_v1");
    let quit_event = unsafe {
        CreateEventW(
            None,
            true,
            false,
            PCWSTR(quit_event_name.as_ptr()),
        )
    };
    if let Ok(ev) = quit_event {
        unsafe {
            let _ = ResetEvent(ev);
        }
    }

    let cfg_dir = resolve_desktop_config_dir();
    let cfg_path = crate::storage::config_path(&cfg_dir);
    let initial_cfg = crate::storage::load_config(&cfg_dir);
    if !initial_cfg.hotkey_wake_daemon_enabled {
        unsafe {
            if let Ok(ev) = quit_event {
                let _ = CloseHandle(ev);
            }
            let _ = CloseHandle(mutex_handle);
        }
        return;
    }

    let Ok(exe_path) = std::env::current_exe() else {
        unsafe {
            if let Ok(ev) = quit_event {
                let _ = CloseHandle(ev);
            }
            let _ = CloseHandle(mutex_handle);
        }
        return;
    };

    let my_stamp = build_exe_stamp(&exe_path);
    let stamp_path = daemon_stamp_path();
    if let Some(parent) = stamp_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&stamp_path, &my_stamp);

    let cfg_arc = Arc::new(RwLock::new(initial_cfg.to_hotkey_runtime_config()));
    let _ = DAEMON_STATE.set(DaemonHookState {
        config: Arc::clone(&cfg_arc),
        last_spawn_epoch_ms: std::sync::atomic::AtomicU64::new(0),
        exe_path: exe_path.clone(),
    });

    let hook_tid = unsafe { GetCurrentThreadId() };
    let watcher_cfg = Arc::clone(&cfg_arc);
    let quit_ev_raw = quit_event.as_ref().map(|h| h.0 as isize).ok();
    std::thread::spawn(move || {
        let mut last_mtime = std::fs::metadata(&cfg_path)
            .and_then(|m| m.modified())
            .ok();
        loop {
            if let Some(raw) = quit_ev_raw {
                let wait_res = unsafe { WaitForSingleObject(windows::Win32::Foundation::HANDLE(raw as _), 1500) };
                if wait_res == WAIT_OBJECT_0 {
                    unsafe {
                        let _ = PostThreadMessageW(hook_tid, WM_QUIT, WPARAM(0), LPARAM(0));
                    }
                    break;
                }
            } else {
                std::thread::sleep(Duration::from_millis(1500));
            }

            let superseded = !exe_path.is_file()
                || std::fs::read_to_string(&stamp_path)
                    .map(|s| s.trim() != my_stamp)
                    .unwrap_or(false);
            if superseded {
                unsafe {
                    let _ = PostThreadMessageW(hook_tid, WM_QUIT, WPARAM(0), LPARAM(0));
                }
                break;
            }

            let cur_mtime = std::fs::metadata(&cfg_path)
                .and_then(|m| m.modified())
                .ok();
            if cur_mtime != last_mtime {
                last_mtime = cur_mtime;
                let latest = crate::storage::load_config(&cfg_dir);
                if !latest.hotkey_wake_daemon_enabled {
                    unsafe {
                        let _ = PostThreadMessageW(hook_tid, WM_QUIT, WPARAM(0), LPARAM(0));
                    }
                    break;
                }
                if let Ok(mut guard) = watcher_cfg.write() {
                    *guard = latest.to_hotkey_runtime_config();
                }
            }
        }
    });

    unsafe {
        if let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(daemon_keyboard_proc), None, 0) {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).into() {}
            let _ = UnhookWindowsHookEx(hook);
        }
        if let Ok(ev) = quit_event {
            let _ = CloseHandle(ev);
        }
        let _ = CloseHandle(mutex_handle);
    }
}

pub fn detect_system_language() -> &'static str {
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    let primary_lang = lang_id & 0x03FF;
    match primary_lang {
        0x04 => return "zh",
        0x15 => return "pl",
        0x11 => return "ja",
        0x12 => return "ko",
        0x07 => return "de",
        0x0C => return "fr",
        _ => {}
    }
    if let Ok(env_lang) = std::env::var("LANG").or_else(|_| std::env::var("LC_ALL")) {
        return super::match_supported_locale(&env_lang);
    }
    "en"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_mapping_covers_common_keys() {
        assert_eq!(key_name_to_vk("RightAlt"), Some(0xA5));
        assert_eq!(key_name_to_vk("CapsLock"), Some(0x14));
        assert_eq!(key_name_to_vk("Space"), Some(0x20));
        assert_eq!(key_name_to_vk("F2"), Some(0x71));
        assert_eq!(key_name_to_vk("KeyV"), Some(b'V' as u32));

        for (name, vk) in [
            ("RightAlt", 0xA5),
            ("LeftAlt", 0xA4),
            ("LeftCtrl", 0xA2),
            ("RightCtrl", 0xA3),
            ("LeftShift", 0xA0),
            ("RightShift", 0xA1),
            ("LeftWin", 0x5B),
            ("RightWin", 0x5C),
            ("Space", 0x20),
            ("KeyA", b'A' as u32),
            ("Digit1", b'1' as u32),
            ("F12", 0x7B),
            ("BracketLeft", 0xDB),
            ("Slash", 0xBF),
            ("ArrowUp", 0x26),
            ("Numpad5", 0x65),
        ] {
            assert_eq!(key_name_to_vk(name), Some(vk));
            assert_eq!(vk_to_key_name(vk).as_deref(), Some(name));
        }
        assert_eq!(vk_to_key_name(0x1B).as_deref(), Some("Escape"));
    }

    #[test]
    fn shell_and_terminal_class_classifiers_work() {
        assert!(is_non_editable_shell_class("Progman"));
        assert!(is_non_editable_shell_class("Shell_TrayWnd"));
        assert!(!is_non_editable_shell_class("Notepad"));

        assert!(is_terminal_window_class("CASCADIA_HOSTING_WINDOW_CLASS"));
        assert!(is_terminal_window_class("ConsoleWindowClass"));
        assert!(!is_terminal_window_class("Chrome_WidgetWin_1"));
    }

    #[test]
    fn cursor_disturbing_vk_guard_covers_nav_and_edit_keys() {
        assert!(is_cursor_disturbing_vk(0x25)); // VK_LEFT
        assert!(is_cursor_disturbing_vk(0x26)); // VK_UP
        assert!(is_cursor_disturbing_vk(0x27)); // VK_RIGHT
        assert!(is_cursor_disturbing_vk(0x28)); // VK_DOWN
        assert!(is_cursor_disturbing_vk(0x24)); // VK_HOME
        assert!(is_cursor_disturbing_vk(0x23)); // VK_END
        assert!(is_cursor_disturbing_vk(0x08)); // VK_BACK
        assert!(is_cursor_disturbing_vk(0x0D)); // VK_RETURN
        assert!(!is_cursor_disturbing_vk(0xA5)); // VK_RMENU (RightAlt)
        assert!(!is_cursor_disturbing_vk(0xA2)); // VK_LCONTROL (LeftCtrl)
    }

    #[test]
    fn modifier_keyup_never_swallowed_to_prevent_stuck_keys() {
        for vk in [0xA5, 0xA4, 0xA2, 0xA3, 0xA0, 0xA1, 0x5B, 0x5C] {
            assert!(is_modifier_vk(vk));
            assert!(!should_swallow_hold_keyup(vk));
        }

        for vk in [0x12, 0xA4, 0xA5, 0x5B, 0x5C] {
            assert!(is_menu_or_win_modifier_vk(vk));
        }
        for vk in [0xA2, 0xA0, 0x20] {
            assert!(!is_menu_or_win_modifier_vk(vk));
        }

        for vk in [0x20, 0x77, 0x14] {
            assert!(should_swallow_hold_keyup(vk));
        }
    }

    #[test]
    fn windows_meeting_hotkeys_work_with_swallowed_right_alt_numpad_and_reject_extra_mods() {
        let meeting_off = HotkeyBinding {
            modifiers: vec!["Alt".to_string()],
            key: "Digit1".to_string(),
        };
        let meeting_pause = HotkeyBinding {
            modifiers: vec!["Alt".to_string()],
            key: "Digit3".to_string(),
        };

        // Even when GetAsyncKeyState returns false (RightAlt swallowed by Hold-to-Talk),
        // tracked swallowed_mods allows Alt+1 and Alt+Numpad3 to match!
        assert!(vk_matches_binding_with_state(
            0x31,
            &meeting_off,
            MOD_BIT_RALT,
            |_| false,
            |_| false
        ));
        assert!(vk_matches_binding_with_state(
            0x63, // Numpad3
            &meeting_pause,
            MOD_BIT_RALT,
            |_| false,
            |_| false
        ));

        // Extra modifier (Ctrl+Alt+1) must be rejected so editor/browser shortcuts don't collide.
        assert!(!vk_matches_binding_with_state(
            0x31,
            &meeting_off,
            MOD_BIT_RALT,
            |g| g == "Ctrl",
            |_| false
        ));

        // Meeting hotkey latch debounces rapid key-repeat within 650ms and auto-recovers even if KEYUP is missed.
        let slot = AtomicU64::new(0);
        assert!(try_latch_meeting_press(&slot, 1000));
        assert!(!try_latch_meeting_press(&slot, 1120));
        assert!(try_latch_meeting_press(&slot, 1650));
    }

    #[test]
    fn install_path_comparison_and_exe_stamp_work() {
        assert!(!is_different_shion_install_path(
            r#"\\?\D:\ShionType\shion-type.exe"#,
            r#"d:\ShionType\shion-type.exe"#,
        ));
        assert!(is_different_shion_install_path(
            r#"F:\ShionType\shion-type.exe"#,
            r#"D:\ShionType\shion-type.exe"#,
        ));
        assert!(!is_different_shion_install_path(
            r#"F:\OtherApp\other.exe"#,
            r#"D:\ShionType\shion-type.exe"#,
        ));

        let cur = std::env::current_exe().unwrap();
        let stamp = build_exe_stamp(&cur);
        assert!(stamp.contains('|'));
    }
}
