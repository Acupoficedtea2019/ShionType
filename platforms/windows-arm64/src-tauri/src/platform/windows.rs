use crate::platform::{compute_overlay_anchor_pos, HotkeyAction, LogicalRect};
use crate::state::{HotkeyBinding, HotkeyRuntimeConfig};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, OnceLock, RwLock};
use std::time::Duration;
use tauri::{LogicalPosition, Position};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CallNextHookEx, FindWindowW, GetCursorPos, GetForegroundWindow,
    GetGUIThreadInfo, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, GUITHREADINFO,
    GWL_EXSTYLE, KBDLLHOOKSTRUCT, MSG, SM_CXSCREEN, SM_CYSCREEN, SW_RESTORE, SW_SHOW,
    WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

fn detect_cursor_anchor_physical() -> Option<LogicalRect> {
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

        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            return Some(LogicalRect {
                x: pt.x as f64,
                y: pt.y as f64,
                w: 6.0,
                h: 18.0,
            });
        }
    }
    None
}

pub fn position_overlay_near_cursor(window: &tauri::WebviewWindow) {
    let monitors = window.available_monitors().unwrap_or_default();
    let fallback_mon = window.primary_monitor().ok().flatten();

    if let Some(anchor_phys) = detect_cursor_anchor_physical() {
        let matched = monitors
            .iter()
            .find(|m| {
                let p = m.position();
                let s = m.size();
                anchor_phys.x >= p.x as f64
                    && anchor_phys.x <= (p.x + s.width as i32) as f64
                    && anchor_phys.y >= p.y as f64
                    && anchor_phys.y <= (p.y + s.height as i32) as f64
            })
            .or_else(|| monitors.first())
            .or(fallback_mon.as_ref());

        if let Some(m) = matched {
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
                64.0,
                12.0,
            );
            let _ = window.set_position(Position::Logical(LogicalPosition::new(x, y)));
            return;
        }
    }

    unsafe {
        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let scale = window.scale_factor().unwrap_or(1.0).max(0.5);
        let (win_w, win_h) = window
            .outer_size()
            .map(|s| (s.width as f64, s.height as f64))
            .unwrap_or((340.0 * scale, 44.0 * scale));
        let x = ((screen_w as f64 - win_w) / 2.0).max(0.0) / scale;
        let y = (screen_h as f64 - win_h - 88.0 * scale).max(0.0) / scale;
        let _ = window.set_position(Position::Logical(LogicalPosition::new(x, y)));
    }
}

pub fn configure_overlay_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    let _ = window.set_shadow(false);
    let _ = window.set_background_color(Some(tauri::window::Color(0, 0, 0, 0)));

    let raw_hwnd = window
        .hwnd()
        .map_err(|e| format!("failed to read overlay HWND: {e}"))?;
    let hwnd = HWND(raw_hwnd.0 as _);

    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let updated = ex_style | WS_EX_NOACTIVATE.0 as isize | WS_EX_TOOLWINDOW.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, updated);
    }
    Ok(())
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
    let inputs = [
        key_input(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
        key_input(VK_V, KEYBD_EVENT_FLAGS(0)),
        key_input(VK_V, KEYEVENTF_KEYUP),
        key_input(VK_CONTROL, KEYEVENTF_KEYUP),
    ];

    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err(format!("SendInput sent {sent}/{} events", inputs.len()));
    }
    Ok(())
}

pub fn get_foreground_hwnd() -> isize {
    unsafe { GetForegroundWindow().0 as isize }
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
        "Insert" => Some(0x2D),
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

fn is_modifier_pressed(modifier: &str) -> bool {
    unsafe {
        match modifier {
            "Alt" => (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0,
            "Ctrl" => (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0,
            "Shift" => (GetAsyncKeyState(0x10) as u16 & 0x8000) != 0,
            "Win" | "Super" => {
                (GetAsyncKeyState(0x5B) as u16 & 0x8000) != 0
                    || (GetAsyncKeyState(0x5C) as u16 & 0x8000) != 0
            }
            _ => false,
        }
    }
}

fn vk_matches_modifier(vk: u32, modifier: &str) -> bool {
    match modifier {
        "Alt" => vk == 0x12 || vk == 0xA4 || vk == 0xA5,
        "Ctrl" => vk == 0x11 || vk == 0xA2 || vk == 0xA3,
        "Shift" => vk == 0x10 || vk == 0xA0 || vk == 0xA1,
        "Win" | "Super" => vk == 0x5B || vk == 0x5C,
        _ => false,
    }
}

fn matches_binding(vk: u32, binding: &HotkeyBinding) -> bool {
    if binding.key.trim().is_empty() {
        return false;
    }
    let Some(target_vk) = key_name_to_vk(&binding.key) else {
        return false;
    };
    if vk != target_vk {
        return false;
    }
    binding
        .modifiers
        .iter()
        .all(|m| is_modifier_pressed(m.as_str()))
}

struct HookSharedState {
    config: Arc<RwLock<HotkeyRuntimeConfig>>,
    capture_mode: Arc<AtomicBool>,
    toggle_active: Arc<AtomicBool>,
    event_tx: mpsc::Sender<HotkeyAction>,
    hold_held: AtomicBool,
    toggle_key_held: AtomicBool,
    review_held: AtomicBool,
}

static HOOK_STATE: OnceLock<HookSharedState> = OnceLock::new();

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

    if shared.capture_mode.load(Ordering::Relaxed) {
        return CallNextHookEx(None, n_code, w_param, l_param);
    }

    let msg = w_param.0 as u32;
    let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
    let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
    let vk = kb.vkCode;

    let Ok(cfg) = shared.config.try_read() else {
        return CallNextHookEx(None, n_code, w_param, l_param);
    };

    // Always release debounce latches on key-up so keys never stick if disabled mid-press.
    if is_up {
        if let Some(ref tb) = cfg.toggle_binding {
            if key_name_to_vk(&tb.key) == Some(vk) {
                shared.toggle_key_held.store(false, Ordering::SeqCst);
            }
        }
        if let Some(ref rb) = cfg.review_binding {
            if key_name_to_vk(&rb.key) == Some(vk) {
                shared.review_held.store(false, Ordering::SeqCst);
            }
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
                let _ = shared.event_tx.send(HotkeyAction::HoldUp);
                if trigger_match {
                    return LRESULT(1);
                }
                return CallNextHookEx(None, n_code, w_param, l_param);
            }

            if is_down && trigger_match {
                return LRESULT(1);
            }
        } else {
            shared.hold_held.store(false, Ordering::SeqCst);
        }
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
            if is_down && matches_binding(vk, toggle_hk) {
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
            if is_down && matches_binding(vk, toggle_hk) {
                if !shared.toggle_key_held.swap(true, Ordering::SeqCst) {
                    let _ = shared.event_tx.send(HotkeyAction::ToggleTrigger);
                }
                return LRESULT(1);
            }
        }
    }

    if cfg.hold_enabled {
        if let Some(ref hold_hk) = cfg.hold_binding {
            if is_down && matches_binding(vk, hold_hk) {
                if !shared.hold_held.swap(true, Ordering::SeqCst) {
                    let _ = shared.event_tx.send(HotkeyAction::HoldDown);
                }
                return LRESULT(1);
            }
        }
    }

    if let Some(ref review_hk) = cfg.review_binding {
        if is_down && matches_binding(vk, review_hk) {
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
        toggle_active,
        event_tx,
        hold_held: AtomicBool::new(false),
        toggle_key_held: AtomicBool::new(false),
        review_held: AtomicBool::new(false),
    });

    std::thread::spawn(|| unsafe {
        let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), None, 0) else {
            eprintln!("warning: failed to install WH_KEYBOARD_LL hotkey hook");
            return;
        };

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {}
        let _ = UnhookWindowsHookEx(hook);
    });
}

static SINGLE_INSTANCE_MUTEX: OnceLock<isize> = OnceLock::new();

pub fn acquire_single_instance_or_focus_existing() -> bool {
    let mutex_name: Vec<u16> = "Local\\ShionType_SingleInstance_v1\0"
        .encode_utf16()
        .collect();
    unsafe {
        let Ok(handle) = CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) else {
            return true;
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let title: Vec<u16> = "ShionType\0".encode_utf16().collect();
            if let Ok(hwnd) = FindWindowW(None, PCWSTR(title.as_ptr())) {
                if !hwnd.0.is_null() {
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                    let _ = BringWindowToTop(hwnd);
                    let _ = SetForegroundWindow(hwnd);
                }
            }
            let _ = CloseHandle(handle);
            return false;
        }
        let _ = SINGLE_INSTANCE_MUTEX.set(handle.0 as isize);
        true
    }
}

pub fn detect_system_language() -> &'static str {
    let lang_id = unsafe { GetUserDefaultUILanguage() };
    let primary_lang = lang_id & 0x03FF;
    if primary_lang == 0x04 {
        return "zh";
    }
    if let Ok(env_lang) = std::env::var("LANG").or_else(|_| std::env::var("LC_ALL")) {
        if env_lang.trim().to_ascii_lowercase().starts_with("zh") {
            return "zh";
        }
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
    }
}
