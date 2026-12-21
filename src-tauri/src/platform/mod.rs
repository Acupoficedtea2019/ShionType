#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use crate::domain::{HotkeyBinding, HotkeyRuntimeConfig};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, RwLock};
use std::time::Duration;

static CLIPBOARD_OP_GEN: AtomicU64 = AtomicU64::new(0);
static DISPATCH_SUCCESS_COUNT: AtomicU64 = AtomicU64::new(0);
static DISPATCH_FAILURE_COUNT: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotkeyDiagnosticsSnapshot {
    pub accessibility_trusted: bool,
    pub input_monitoring_granted: bool,
    pub hotkey_hook_active: bool,
    pub hotkey_hook_mode: String,
    pub event_tap_enabled: bool,
    pub mach_port_valid: bool,
    pub received_keyboard_event: bool,
    pub keyboard_event_count: u64,
    pub last_keyboard_event_ms_ago: Option<u64>,
    pub hotkey_match_count: u64,
    pub dispatch_success_count: u64,
    pub dispatch_failure_count: u64,
    pub global_hotkeys_enabled: bool,
    pub hotkey_capture_mode: bool,
    pub last_rebuild_reason: String,
    pub rebuild_count: u64,
}

pub fn record_hotkey_dispatch_result(ok: bool) {
    if ok {
        DISPATCH_SUCCESS_COUNT.fetch_add(1, Ordering::Relaxed);
    } else {
        DISPATCH_FAILURE_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

pub(crate) fn hotkey_dispatch_counts() -> (u64, u64) {
    (
        DISPATCH_SUCCESS_COUNT.load(Ordering::Relaxed),
        DISPATCH_FAILURE_COUNT.load(Ordering::Relaxed),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyAction {
    HoldDown,
    HoldUp,
    ToggleTrigger,
    ToggleConfirmEnd,
    CancelListening,
    ReviewToggle,
    MeetingOfflineToggle,
    MeetingOnlineToggle,
    MeetingPauseToggle,
    Captured(HotkeyBinding),
    CapturePreview(Vec<String>),
    CaptureCancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureOutcome {
    None,
    Preview(Vec<String>),
    Captured(HotkeyBinding),
    Cancelled,
}

pub fn modifier_key_to_group(key: &str) -> Option<&'static str> {
    match key {
        "LeftCtrl" | "RightCtrl" => Some("Ctrl"),
        "LeftAlt" | "RightAlt" => Some("Alt"),
        "LeftShift" | "RightShift" => Some("Shift"),
        "LeftWin" | "RightWin" => Some("Win"),
        _ => None,
    }
}

fn canonical_modifier_groups(keys: &[String], exclude_group: Option<&str>) -> Vec<String> {
    const ORDER: [&str; 4] = ["Ctrl", "Alt", "Shift", "Win"];
    let mut out = Vec::new();
    for group in ORDER {
        if exclude_group == Some(group) {
            continue;
        }
        if keys
            .iter()
            .any(|k| modifier_key_to_group(k.as_str()) == Some(group))
        {
            out.push(group.to_string());
        }
    }
    out
}

#[derive(Debug, Default)]
pub struct HotkeyCaptureState {
    held_mod_keys: Vec<String>,
    peak_mod_keys: Vec<String>,
}

impl HotkeyCaptureState {
    pub fn reset(&mut self) {
        self.held_mod_keys.clear();
        self.peak_mod_keys.clear();
    }

    pub fn on_key_event(&mut self, key_name: &str, is_down: bool) -> CaptureOutcome {
        if is_down {
            if key_name == "Escape" {
                self.reset();
                return CaptureOutcome::Cancelled;
            }
            if modifier_key_to_group(key_name).is_some() {
                if !self.held_mod_keys.iter().any(|k| k == key_name) {
                    self.held_mod_keys.push(key_name.to_string());
                }
                if !self.peak_mod_keys.iter().any(|k| k == key_name) {
                    self.peak_mod_keys.push(key_name.to_string());
                }
                return CaptureOutcome::Preview(canonical_modifier_groups(
                    &self.held_mod_keys,
                    None,
                ));
            }
            let modifiers = canonical_modifier_groups(&self.held_mod_keys, None);
            self.reset();
            return CaptureOutcome::Captured(HotkeyBinding {
                modifiers,
                key: key_name.to_string(),
            });
        }

        if modifier_key_to_group(key_name).is_some() {
            self.held_mod_keys.retain(|k| k != key_name);
            if self.peak_mod_keys.len() >= 2 {
                if let Some(last_key) = self.peak_mod_keys.last().cloned() {
                    let exclude = modifier_key_to_group(&last_key);
                    let modifiers = canonical_modifier_groups(&self.peak_mod_keys, exclude);
                    self.reset();
                    return CaptureOutcome::Captured(HotkeyBinding {
                        modifiers,
                        key: last_key,
                    });
                }
            } else if self.peak_mod_keys.len() == 1 && self.held_mod_keys.is_empty() {
                let solo = self.peak_mod_keys[0].clone();
                self.reset();
                return CaptureOutcome::Captured(HotkeyBinding {
                    modifiers: Vec::new(),
                    key: solo,
                });
            }
        }
        CaptureOutcome::None
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[cfg_attr(not(any(target_os = "windows", target_os = "macos")), allow(dead_code))]
pub fn compute_overlay_bottom_center_pos(
    win_w: f64,
    win_h: f64,
    monitor: LogicalRect,
    top_margin: f64,
    bottom_margin: f64,
) -> (f64, f64) {
    let x = monitor.x + ((monitor.w - win_w) / 2.0).max(0.0);
    let y = monitor.y + (monitor.h - win_h - bottom_margin).max(top_margin);
    (x, y)
}

pub fn compute_overlay_anchor_pos(
    anchor: LogicalRect,
    win_w: f64,
    win_h: f64,
    monitor: LogicalRect,
    top_margin: f64,
    bottom_margin: f64,
    side_margin: f64,
) -> (f64, f64) {
    let min_x = monitor.x + side_margin;
    let max_x = (monitor.x + monitor.w - win_w - side_margin).max(min_x);
    let min_y = monitor.y + top_margin;
    let max_y = (monitor.y + monitor.h - bottom_margin - win_h).max(min_y);

    let x = (anchor.x + anchor.w + 10.0).clamp(min_x, max_x);
    let below_y = anchor.y + anchor.h + 8.0;
    let y = if below_y <= max_y {
        below_y.max(min_y)
    } else {
        (anchor.y - win_h - 6.0).clamp(min_y, max_y)
    };
    (x, y)
}

#[allow(dead_code)]
pub fn position_overlay_near_cursor(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "windows")]
    windows::position_overlay_near_cursor(window);

    #[cfg(target_os = "macos")]
    macos::position_overlay_near_cursor(window);

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = window;
    }
}

pub fn configure_overlay_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        windows::configure_overlay_window(window)?;
    }
    #[cfg(target_os = "macos")]
    {
        macos::configure_overlay_window(window)?;
    }
    Ok(())
}

pub fn show_overlay_window(window: &tauri::WebviewWindow, reposition: bool) {
    #[cfg(target_os = "windows")]
    windows::show_overlay_window(window, reposition);

    #[cfg(target_os = "macos")]
    macos::show_overlay_window(window, reposition);

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let already_visible = window.is_visible().unwrap_or(false);
        if reposition || !already_visible {
            position_overlay_near_cursor(window);
        }
        if !already_visible {
            let _ = window.show();
        }
    }
}

pub fn hide_overlay_window(window: &tauri::WebviewWindow) {
    #[cfg(target_os = "windows")]
    windows::hide_overlay_window(window);

    #[cfg(target_os = "macos")]
    macos::hide_overlay_window(window);

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = window.hide();
    }
}

pub fn get_foreground_hwnd() -> isize {
    #[cfg(target_os = "windows")]
    {
        return windows::get_foreground_hwnd();
    }
    #[cfg(target_os = "macos")]
    {
        return macos::get_foreground_hwnd();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        0
    }
}

fn sanitize_window_context_part(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if matches!(c, '\r' | '\n' | '\t' | '<' | '>') || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Formats a concise, privacy-safe active window label (<= 48 chars), stripping control/tag chars
/// and ignoring our own workbench window so it never biases dictation.
pub fn format_window_context_label(exe_name: Option<&str>, window_title: &str) -> Option<String> {
    let exe_clean = exe_name
        .map(sanitize_window_context_part)
        .map(|s| {
            let trimmed = s.trim();
            if trimmed.len() >= 4
                && trimmed.as_bytes()[trimmed.len() - 4..].eq_ignore_ascii_case(b".exe")
            {
                trimmed[..trimmed.len() - 4].trim().to_string()
            } else {
                trimmed.to_string()
            }
        })
        .filter(|s| !s.is_empty());

    if exe_clean.as_deref().is_some_and(|e| {
        e.eq_ignore_ascii_case("shion-type") || e.eq_ignore_ascii_case("shiontype")
    }) {
        return None;
    }

    let title_clean = sanitize_window_context_part(window_title);
    let combined = match (exe_clean.as_deref(), title_clean.as_str()) {
        (Some(exe), "") => exe.to_string(),
        (Some(exe), title) => {
            if title.to_ascii_lowercase().contains(&exe.to_ascii_lowercase()) {
                title.to_string()
            } else {
                format!("{exe} · {title}")
            }
        }
        (None, "") => return None,
        (None, title) => title.to_string(),
    };

    let truncated: String = combined.chars().take(48).collect();
    let final_str = truncated.trim().to_string();
    if final_str.is_empty() {
        None
    } else {
        Some(final_str)
    }
}

pub fn get_foreground_window_context() -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        return windows::get_foreground_window_context();
    }
    #[cfg(target_os = "macos")]
    {
        return macos::get_foreground_window_context();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

pub fn has_editable_focus() -> bool {
    #[cfg(target_os = "windows")]
    {
        return windows::has_editable_focus();
    }
    #[cfg(target_os = "macos")]
    {
        return macos::has_editable_focus();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        true
    }
}

fn set_clipboard_text_with_retry(
    clipboard: &mut arboard::Clipboard,
    text: &str,
) -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 0..5 {
        match clipboard.set_text(text.to_string()) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 4 {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }
    Err(format!("write clipboard failed: {last_err}"))
}

pub fn copy_text_to_clipboard(text: &str) -> Result<(), String> {
    CLIPBOARD_OP_GEN.fetch_add(1, Ordering::SeqCst);
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("open clipboard failed: {e}"))?;
    set_clipboard_text_with_retry(&mut clipboard, text)?;
    Ok(())
}

pub fn hotkey_diagnostics(
    global_hotkeys_enabled: bool,
    hotkey_capture_mode: bool,
) -> HotkeyDiagnosticsSnapshot {
    #[cfg(target_os = "macos")]
    {
        return macos::hotkey_diagnostics(global_hotkeys_enabled, hotkey_capture_mode);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let (dispatch_success_count, dispatch_failure_count) = hotkey_dispatch_counts();
        HotkeyDiagnosticsSnapshot {
            accessibility_trusted: true,
            input_monitoring_granted: true,
            hotkey_hook_active: true,
            hotkey_hook_mode: "active".to_string(),
            event_tap_enabled: true,
            mach_port_valid: true,
            received_keyboard_event: false,
            keyboard_event_count: 0,
            last_keyboard_event_ms_ago: None,
            hotkey_match_count: 0,
            dispatch_success_count,
            dispatch_failure_count,
            global_hotkeys_enabled,
            hotkey_capture_mode,
            last_rebuild_reason: "none".to_string(),
            rebuild_count: 0,
        }
    }
}

pub fn request_hotkey_tap_rebuild(reason: &'static str) {
    #[cfg(target_os = "macos")]
    {
        macos::request_hotkey_tap_rebuild(reason);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = reason;
    }
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const K_CG_EVENT_FLAG_MASK_ALPHA_SHIFT: u64 = 0x0001_0000;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const K_CG_EVENT_FLAG_MASK_SHIFT: u64 = 0x0002_0000;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const K_CG_EVENT_FLAG_MASK_CONTROL: u64 = 0x0004_0000;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const K_CG_EVENT_FLAG_MASK_ALTERNATE: u64 = 0x0008_0000;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const NX_DEVICE_L_CTL: u64 = 0x0000_0001;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const NX_DEVICE_L_SHIFT: u64 = 0x0000_0002;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const NX_DEVICE_R_SHIFT: u64 = 0x0000_0004;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const NX_DEVICE_L_CMD: u64 = 0x0000_0008;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const NX_DEVICE_R_CMD: u64 = 0x0000_0010;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const NX_DEVICE_L_ALT: u64 = 0x0000_0020;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const NX_DEVICE_R_ALT: u64 = 0x0000_0040;
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const NX_DEVICE_R_CTL: u64 = 0x0000_2000;

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn macos_key_name_to_keycode(name: &str) -> Option<u16> {
    match name.trim() {
        "RightAlt" | "AltRight" | "RightOption" | "OptionRight" => Some(0x3D),
        "LeftAlt" | "AltLeft" | "LeftOption" | "OptionLeft" => Some(0x3A),
        "RightCtrl" | "ControlRight" => Some(0x3E),
        "LeftCtrl" | "ControlLeft" => Some(0x3B),
        "RightShift" | "ShiftRight" => Some(0x3C),
        "LeftShift" | "ShiftLeft" => Some(0x38),
        "LeftWin" | "MetaLeft" | "LeftCommand" | "CommandLeft" => Some(0x37),
        "RightWin" | "MetaRight" | "RightCommand" | "CommandRight" => Some(0x36),
        "CapsLock" => Some(0x39),
        "Space" => Some(0x31),
        "Tab" => Some(0x30),
        "Backquote" => Some(0x32),
        "Minus" => Some(0x1B),
        "Equal" => Some(0x18),
        "BracketLeft" => Some(0x21),
        "BracketRight" => Some(0x1E),
        "Backslash" => Some(0x2A),
        "Semicolon" => Some(0x29),
        "Quote" => Some(0x27),
        "Comma" => Some(0x2B),
        "Period" => Some(0x2F),
        "Slash" => Some(0x2C),
        "Insert" => Some(0x72),
        "Delete" => Some(0x75),
        "Home" => Some(0x73),
        "End" => Some(0x77),
        "PageUp" => Some(0x74),
        "PageDown" => Some(0x79),
        "F1" => Some(0x7A),
        "F2" => Some(0x78),
        "F3" => Some(0x63),
        "F4" => Some(0x76),
        "F5" => Some(0x60),
        "F6" => Some(0x61),
        "F7" => Some(0x62),
        "F8" => Some(0x64),
        "F9" => Some(0x65),
        "F10" => Some(0x6D),
        "F11" => Some(0x67),
        "F12" => Some(0x6F),
        "KeyA" | "A" => Some(0x00),
        "KeyB" | "B" => Some(0x0B),
        "KeyC" | "C" => Some(0x08),
        "KeyD" | "D" => Some(0x02),
        "KeyE" | "E" => Some(0x0E),
        "KeyF" | "F" => Some(0x03),
        "KeyG" | "G" => Some(0x05),
        "KeyH" | "H" => Some(0x04),
        "KeyI" | "I" => Some(0x22),
        "KeyJ" | "J" => Some(0x26),
        "KeyK" | "K" => Some(0x28),
        "KeyL" | "L" => Some(0x25),
        "KeyM" | "M" => Some(0x2E),
        "KeyN" | "N" => Some(0x2D),
        "KeyO" | "O" => Some(0x1F),
        "KeyP" | "P" => Some(0x23),
        "KeyQ" | "Q" => Some(0x0C),
        "KeyR" | "R" => Some(0x0F),
        "KeyS" | "S" => Some(0x01),
        "KeyT" | "T" => Some(0x11),
        "KeyU" | "U" => Some(0x20),
        "KeyV" | "V" => Some(0x09),
        "KeyW" | "W" => Some(0x0D),
        "KeyX" | "X" => Some(0x07),
        "KeyY" | "Y" => Some(0x10),
        "KeyZ" | "Z" => Some(0x06),
        "Digit0" | "0" => Some(0x1D),
        "Digit1" | "1" => Some(0x12),
        "Digit2" | "2" => Some(0x13),
        "Digit3" | "3" => Some(0x14),
        "Digit4" | "4" => Some(0x15),
        "Digit5" | "5" => Some(0x17),
        "Digit6" | "6" => Some(0x16),
        "Digit7" | "7" => Some(0x1A),
        "Digit8" | "8" => Some(0x1C),
        "Digit9" | "9" => Some(0x19),
        "ArrowLeft" => Some(0x7B),
        "ArrowRight" => Some(0x7C),
        "ArrowDown" => Some(0x7D),
        "ArrowUp" => Some(0x7E),
        "Numpad0" => Some(0x52),
        "Numpad1" => Some(0x53),
        "Numpad2" => Some(0x54),
        "Numpad3" => Some(0x55),
        "Numpad4" => Some(0x56),
        "Numpad5" => Some(0x57),
        "Numpad6" => Some(0x58),
        "Numpad7" => Some(0x59),
        "Numpad8" => Some(0x5B),
        "Numpad9" => Some(0x5C),
        _ => None,
    }
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn macos_modifier_flag_mask(modifier: &str) -> u64 {
    match modifier.trim() {
        "Alt" | "Option" => K_CG_EVENT_FLAG_MASK_ALTERNATE,
        "Ctrl" | "Control" => K_CG_EVENT_FLAG_MASK_CONTROL,
        "Shift" => K_CG_EVENT_FLAG_MASK_SHIFT,
        "Win" | "Super" | "Cmd" | "Command" | "Meta" => K_CG_EVENT_FLAG_MASK_COMMAND,
        _ => 0,
    }
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn macos_intrinsic_modifier_mask(keycode: u16) -> u64 {
    match keycode {
        0x3D | 0x3A => K_CG_EVENT_FLAG_MASK_ALTERNATE,
        0x3E | 0x3B => K_CG_EVENT_FLAG_MASK_CONTROL,
        0x3C | 0x38 => K_CG_EVENT_FLAG_MASK_SHIFT,
        0x37 | 0x36 => K_CG_EVENT_FLAG_MASK_COMMAND,
        _ => 0,
    }
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn macos_modifier_keycode_is_down(keycode: u16, flags: u64) -> Option<bool> {
    let check_pair = |dev_bit: u64, pair_mask: u64, generic_mask: u64| -> bool {
        if (flags & pair_mask) != 0 {
            (flags & dev_bit) != 0
        } else {
            (flags & generic_mask) != 0
        }
    };
    match keycode {
        0x3D => Some(check_pair(
            NX_DEVICE_R_ALT,
            NX_DEVICE_L_ALT | NX_DEVICE_R_ALT,
            K_CG_EVENT_FLAG_MASK_ALTERNATE,
        )),
        0x3A => Some(check_pair(
            NX_DEVICE_L_ALT,
            NX_DEVICE_L_ALT | NX_DEVICE_R_ALT,
            K_CG_EVENT_FLAG_MASK_ALTERNATE,
        )),
        0x3E => Some(check_pair(
            NX_DEVICE_R_CTL,
            NX_DEVICE_L_CTL | NX_DEVICE_R_CTL,
            K_CG_EVENT_FLAG_MASK_CONTROL,
        )),
        0x3B => Some(check_pair(
            NX_DEVICE_L_CTL,
            NX_DEVICE_L_CTL | NX_DEVICE_R_CTL,
            K_CG_EVENT_FLAG_MASK_CONTROL,
        )),
        0x3C => Some(check_pair(
            NX_DEVICE_R_SHIFT,
            NX_DEVICE_L_SHIFT | NX_DEVICE_R_SHIFT,
            K_CG_EVENT_FLAG_MASK_SHIFT,
        )),
        0x38 => Some(check_pair(
            NX_DEVICE_L_SHIFT,
            NX_DEVICE_L_SHIFT | NX_DEVICE_R_SHIFT,
            K_CG_EVENT_FLAG_MASK_SHIFT,
        )),
        0x37 => Some(check_pair(
            NX_DEVICE_L_CMD,
            NX_DEVICE_L_CMD | NX_DEVICE_R_CMD,
            K_CG_EVENT_FLAG_MASK_COMMAND,
        )),
        0x36 => Some(check_pair(
            NX_DEVICE_R_CMD,
            NX_DEVICE_L_CMD | NX_DEVICE_R_CMD,
            K_CG_EVENT_FLAG_MASK_COMMAND,
        )),
        0x39 => Some((flags & K_CG_EVENT_FLAG_MASK_ALPHA_SHIFT) != 0),
        _ => None,
    }
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn macos_top_digit_to_numpad_keycode(target_keycode: u16) -> Option<u16> {
    match target_keycode {
        0x1D => Some(0x52), // Digit0 <-> Numpad0
        0x12 => Some(0x53), // Digit1 <-> Numpad1
        0x13 => Some(0x54), // Digit2 <-> Numpad2
        0x14 => Some(0x55), // Digit3 <-> Numpad3
        0x15 => Some(0x56), // Digit4 <-> Numpad4
        0x17 => Some(0x57), // Digit5 <-> Numpad5
        0x16 => Some(0x58), // Digit6 <-> Numpad6
        0x1A => Some(0x59), // Digit7 <-> Numpad7
        0x1C => Some(0x5B), // Digit8 <-> Numpad8
        0x19 => Some(0x5C), // Digit9 <-> Numpad9
        _ => None,
    }
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn macos_matches_binding(keycode: u16, flags: u64, binding: &HotkeyBinding) -> bool {
    if binding.key.trim().is_empty() {
        return false;
    }
    let Some(target) = macos_key_name_to_keycode(&binding.key) else {
        return false;
    };
    let key_matched = keycode == target
        || macos_top_digit_to_numpad_keycode(target) == Some(keycode);
    if !key_matched {
        return false;
    }
    let mut required_mask = 0u64;
    for m in &binding.modifiers {
        let mask = macos_modifier_flag_mask(m.as_str());
        if mask == 0 {
            return false;
        }
        required_mask |= mask;
    }
    if (flags & required_mask) != required_mask {
        return false;
    }
    const TRACKED_MODS: u64 = K_CG_EVENT_FLAG_MASK_SHIFT
        | K_CG_EVENT_FLAG_MASK_CONTROL
        | K_CG_EVENT_FLAG_MASK_ALTERNATE
        | K_CG_EVENT_FLAG_MASK_COMMAND;
    let allowed_mask = required_mask | macos_intrinsic_modifier_mask(keycode);
    (flags & TRACKED_MODS & !allowed_mask) == 0
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TapHealthAction {
    Keep,
    ReenableInPlace,
    ProbeUpgrade(&'static str),
    Rebuild(&'static str),
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) struct TapHealthTracker {
    prev_ax_trusted: bool,
    prev_input_granted: bool,
    consecutive_disabled: u32,
    probe_elapsed_ms: u64,
    probe_backoff_secs: u64,
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
impl TapHealthTracker {
    pub(crate) fn new(ax_trusted: bool, input_granted: bool) -> Self {
        Self {
            prev_ax_trusted: ax_trusted,
            prev_input_granted: input_granted,
            consecutive_disabled: 0,
            probe_elapsed_ms: 0,
            probe_backoff_secs: 30,
        }
    }

    pub(crate) fn reset_probe_backoff(&mut self) {
        self.probe_elapsed_ms = 0;
        self.probe_backoff_secs = 30;
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn on_tick(
        &mut self,
        elapsed_since_last_tick_ms: u64,
        ax_trusted: bool,
        input_granted: bool,
        port_valid: bool,
        tap_enabled: bool,
        is_listen_only: bool,
        manual_rebuild: bool,
        disabled_hits: u32,
    ) -> TapHealthAction {
        let ax_newly_granted = !self.prev_ax_trusted && ax_trusted;
        let input_newly_granted = !self.prev_input_granted && input_granted;
        self.prev_ax_trusted = ax_trusted;
        self.prev_input_granted = input_granted;

        let slept = elapsed_since_last_tick_ms > 6_000;
        if is_listen_only {
            self.probe_elapsed_ms = self
                .probe_elapsed_ms
                .saturating_add(elapsed_since_last_tick_ms.min(600_000));
        }

        if manual_rebuild {
            self.reset_probe_backoff();
            return TapHealthAction::Rebuild("manual_recheck");
        }
        if !port_valid {
            return TapHealthAction::Rebuild("mach_port_invalid");
        }
        if slept && (!tap_enabled || disabled_hits > 0) {
            return TapHealthAction::Rebuild("sleep_wake_recover");
        }
        if !tap_enabled {
            self.consecutive_disabled = self.consecutive_disabled.saturating_add(1);
            if self.consecutive_disabled == 1 {
                return TapHealthAction::ReenableInPlace;
            }
            return TapHealthAction::Rebuild("tap_disabled_recover_failed");
        }
        self.consecutive_disabled = 0;

        if slept {
            return TapHealthAction::ReenableInPlace;
        }
        if is_listen_only && ax_trusted {
            if ax_newly_granted || input_newly_granted {
                self.reset_probe_backoff();
                return TapHealthAction::ProbeUpgrade("permission_granted");
            }
            if self.probe_elapsed_ms >= self.probe_backoff_secs * 1000 {
                self.probe_elapsed_ms = 0;
                self.probe_backoff_secs = (self.probe_backoff_secs * 2).min(300);
                return TapHealthAction::ProbeUpgrade("active_upgrade_probe_ok");
            }
        }

        TapHealthAction::Keep
    }
}

pub fn microphone_permission_status() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        return macos::microphone_permission_status();
    }
    #[cfg(not(target_os = "macos"))]
    {
        "authorized"
    }
}

#[allow(dead_code)]
pub fn request_microphone_permission() {
    #[cfg(target_os = "macos")]
    {
        macos::request_microphone_permission();
    }
}

pub fn open_privacy_settings(kind: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        return macos::open_privacy_settings(kind);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        Ok(())
    }
}

pub fn match_supported_locale(raw: &str) -> &'static str {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.starts_with("zh") {
        "zh"
    } else if normalized.starts_with("pl") {
        "pl"
    } else if normalized.starts_with("ja") {
        "ja"
    } else if normalized.starts_with("ko") {
        "ko"
    } else if normalized.starts_with("de") {
        "de"
    } else if normalized.starts_with("fr") {
        "fr"
    } else {
        "en"
    }
}

pub fn detect_system_language() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        return windows::detect_system_language();
    }
    #[cfg(target_os = "macos")]
    {
        return macos::detect_system_language();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(var) {
                let normalized = val.trim().to_ascii_lowercase();
                if !normalized.is_empty() {
                    return match_supported_locale(&normalized);
                }
            }
        }
        "en"
    }
}

pub fn resolve_ui_language(pref: &str) -> &'static str {
    let norm = pref.trim().to_ascii_lowercase();
    if norm.is_empty() || norm == "auto" {
        return detect_system_language();
    }
    if norm == "en" || norm.starts_with("en-") || norm.starts_with("en_") {
        return "en";
    }
    let matched = match_supported_locale(&norm);
    if matched == "en" {
        detect_system_language()
    } else {
        matched
    }
}

pub fn ensure_single_instance_or_activate_existing(focus_existing: bool) -> bool {
    #[cfg(target_os = "windows")]
    {
        return windows::acquire_single_instance_or_focus_existing(focus_existing);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = focus_existing;
        true
    }
}

pub fn is_hotkey_binding_currently_pressed(binding: &crate::domain::HotkeyBinding) -> bool {
    #[cfg(target_os = "windows")]
    {
        return windows::is_hotkey_binding_currently_pressed(binding);
    }
    #[cfg(target_os = "macos")]
    {
        return macos::is_hotkey_binding_currently_pressed(binding);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = binding;
        false
    }
}

pub fn arm_hold_hotkey_latched() {
    #[cfg(target_os = "windows")]
    windows::arm_hold_hotkey_latched();
}

pub fn reset_hotkey_capture_state() {
    #[cfg(target_os = "windows")]
    windows::reset_hotkey_capture_state();
    #[cfg(target_os = "macos")]
    macos::reset_hotkey_capture_state();
}

pub fn sync_startup_and_wake_daemon(auto_start_on_login: bool, wake_daemon_enabled: bool) {
    #[cfg(target_os = "windows")]
    windows::sync_startup_and_wake_daemon(auto_start_on_login, wake_daemon_enabled);

    #[cfg(target_os = "macos")]
    macos::sync_startup_and_wake_daemon(auto_start_on_login, wake_daemon_enabled);

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (auto_start_on_login, wake_daemon_enabled);
    }
}

pub fn run_hotkey_wake_daemon() {
    #[cfg(target_os = "windows")]
    windows::run_hotkey_wake_daemon();
}

pub fn start_hotkey_hook(
    config: Arc<RwLock<HotkeyRuntimeConfig>>,
    capture_mode: Arc<AtomicBool>,
    toggle_active: Arc<AtomicBool>,
    event_tx: mpsc::Sender<HotkeyAction>,
) {
    #[cfg(target_os = "windows")]
    windows::start_hotkey_hook(config, capture_mode, toggle_active, event_tx);

    #[cfg(target_os = "macos")]
    macos::start_hotkey_hook(config, capture_mode, toggle_active, event_tx);

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (config, capture_mode, toggle_active, event_tx);
    }
}

pub fn type_live_draft_delta(delta: &str) -> Result<(), String> {
    if delta.is_empty() {
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        return windows::type_text_unicode_paced(delta, 1);
    }
    #[cfg(target_os = "macos")]
    {
        return macos::type_text_unicode_paced(delta, 1);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = delta;
        Err("live draft typing unsupported on this OS".to_string())
    }
}

pub fn send_backspaces(count: usize) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        return windows::send_backspaces(count);
    }
    #[cfg(target_os = "macos")]
    {
        return macos::send_backspaces(count);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = count;
        Err("backspace injection unsupported on this OS".to_string())
    }
}

pub fn reset_cursor_disturbed() {
    #[cfg(target_os = "windows")]
    windows::reset_cursor_disturbed();
}

pub fn is_cursor_disturbed() -> bool {
    #[cfg(target_os = "windows")]
    {
        return windows::is_cursor_disturbed();
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn is_foreground_terminal() -> bool {
    #[cfg(target_os = "windows")]
    {
        return windows::is_foreground_terminal();
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn select_left_chars(count: usize) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        return windows::select_left_chars(count);
    }
    #[cfg(target_os = "macos")]
    {
        return macos::select_left_chars(count);
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = count;
        Err("Shift+Left selection unsupported on this OS".to_string())
    }
}

pub fn compute_selection_settle_ms(replace_chars: usize) -> u64 {
    45u64
        .saturating_add((replace_chars as u64 / 8).saturating_mul(5))
        .clamp(45, 320)
}

/// Returns `(common_prefix_char_count, common_prefix_byte_len_in_target)` across Unicode scalars.
pub fn compute_lcp_unicode(a: &str, b: &str) -> (usize, usize) {
    let mut char_count = 0usize;
    let mut byte_len_b = 0usize;
    for (ca, cb) in a.chars().zip(b.chars()) {
        if ca == cb {
            char_count += 1;
            byte_len_b += cb.len_utf8();
        } else {
            break;
        }
    }
    (char_count, byte_len_b)
}

pub fn replace_inline_draft_with_final(
    typed_draft: &str,
    final_text: &str,
    initial_hwnd: isize,
    use_unicode: bool,
    restore_delay_ms: u64,
) -> Result<&'static str, String> {
    if initial_hwnd != 0 && get_foreground_hwnd() != initial_hwnd {
        return Err("前台窗口已切换，已熔断防误删".to_string());
    }
    if is_cursor_disturbed() {
        return Err("检测到光标位置变动，已熔断防误删".to_string());
    }

    let typed_chars = typed_draft.chars().count();
    let (lcp_chars, lcp_bytes) = if final_text.contains('\n') {
        (0, 0)
    } else {
        compute_lcp_unicode(typed_draft, final_text)
    };
    let replace_chars = typed_chars.saturating_sub(lcp_chars);
    let suffix = &final_text[lcp_bytes..];

    if replace_chars == 0 && suffix.is_empty() {
        return Ok("对话框内原地一致");
    }

    if replace_chars > 0 && !is_foreground_terminal() && select_left_chars(replace_chars).is_ok() {
        std::thread::sleep(Duration::from_millis(compute_selection_settle_ms(
            replace_chars,
        )));
        if suffix.is_empty() {
            send_backspaces(1)?;
            return Ok("对话框内选区覆盖");
        }
        paste_text_preserving_clipboard(suffix, restore_delay_ms)?;
        return Ok(if final_text.contains('\n') {
            "对话框内多行选区覆盖"
        } else {
            "对话框内选区覆盖"
        });
    }

    if replace_chars > 0 {
        send_backspaces(replace_chars)?;
        std::thread::sleep(Duration::from_millis(35));
    }

    if suffix.is_empty() {
        return Ok("对话框内原地覆盖");
    }

    let method = inject_text_streaming(suffix, use_unicode, restore_delay_ms)?;
    Ok(if method == "结构化多行保护粘贴" {
        "对话框内多行原地覆盖"
    } else {
        "对话框内原地覆盖"
    })
}

pub fn inject_text_streaming(
    text: &str,
    use_unicode: bool,
    restore_delay_ms: u64,
) -> Result<&'static str, String> {
    if text.trim().is_empty() {
        return Ok("空文本跳过");
    }

    // Multi-line or long (>36 chars) single-line output uses fast clipboard paste
    // instead of ~4ms/char keystrokes (which adds ~1.5s for a 400-char utterance).
    if text.contains('\n') || text.chars().count() > 36 {
        paste_text_preserving_clipboard(text, restore_delay_ms)?;
        return Ok(if text.contains('\n') {
            "结构化多行保护粘贴"
        } else {
            "保护剪贴板粘贴"
        });
    }

    if use_unicode {
        #[cfg(target_os = "windows")]
        if windows::type_text_unicode(text).is_ok() {
            return Ok("Unicode 流式直打");
        }
        #[cfg(target_os = "macos")]
        if macos::type_text_unicode(text).is_ok() {
            return Ok("Unicode 流式直打");
        }
    }

    paste_text_preserving_clipboard(text, restore_delay_ms)?;
    Ok("保护剪贴板粘贴")
}

pub fn paste_text_preserving_clipboard(text: &str, restore_delay_ms: u64) -> Result<(), String> {
    let my_gen = CLIPBOARD_OP_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("open clipboard failed: {e}"))?;
    let previous = clipboard.get_text().ok();

    set_clipboard_text_with_retry(&mut clipboard, text)?;
    drop(clipboard);

    // Give clipboard owners time to settle before sending Ctrl+V / Cmd+V.
    std::thread::sleep(Duration::from_millis(50));

    send_paste_shortcut()?;

    // Let the foreground app process the paste shortcut before returning control.
    std::thread::sleep(Duration::from_millis(80));

    if let Some(prev) = previous {
        if prev != text {
            let expected_text = text.to_string();
            let wait_ms = restore_delay_ms.max(800);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(wait_ms));
                if CLIPBOARD_OP_GEN.load(Ordering::SeqCst) != my_gen {
                    return;
                }
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    if cb.get_text().ok().as_deref() == Some(expected_text.as_str()) {
                        let _ = set_clipboard_text_with_retry(&mut cb, &prev);
                    }
                }
            });
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusedFieldSnapshot {
    pub identity: (i32, u64),
    pub value: String,
    pub editable: bool,
    pub secure: bool,
}

const MAX_FIELD_SNAPSHOT_CHARS: usize = 16_384;

#[cfg_attr(not(any(target_os = "windows", target_os = "macos", test)), allow(dead_code))]
pub(crate) fn snapshot_from_field_guard(
    identity: (i32, u64),
    role_allowed: bool,
    secure: bool,
    editable: bool,
    read_value: impl FnOnce() -> Option<String>,
) -> Option<FocusedFieldSnapshot> {
    if secure {
        return Some(FocusedFieldSnapshot {
            identity,
            value: String::new(),
            editable: false,
            secure: true,
        });
    }
    if !role_allowed || !editable {
        return Some(FocusedFieldSnapshot {
            identity,
            value: String::new(),
            editable: false,
            secure: false,
        });
    }
    let raw = read_value()?;
    let value: String = raw.chars().take(MAX_FIELD_SNAPSHOT_CHARS).collect();
    Some(FocusedFieldSnapshot {
        identity,
        value,
        editable: true,
        secure: false,
    })
}

pub fn read_focused_field_snapshot() -> Option<FocusedFieldSnapshot> {
    #[cfg(target_os = "windows")]
    {
        return windows::read_focused_field_snapshot();
    }
    #[cfg(target_os = "macos")]
    {
        return macos::read_focused_field_snapshot();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

fn send_paste_shortcut() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        return windows::send_ctrl_v();
    }
    #[cfg(target_os = "macos")]
    {
        return macos::send_cmd_v();
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        Err("paste shortcut is not implemented on this OS".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_lcp_unicode_handles_chinese_and_ascii() {
        let draft = "帮我看看目前 GT 六的进展";
        let final_t = "帮我看看目前 GT6 的进展";
        let (chars, bytes) = compute_lcp_unicode(draft, final_t);
        assert_eq!(chars, 9); // "帮我看看目前 GT"
        assert_eq!(&final_t[..bytes], "帮我看看目前 GT");
        assert_eq!(&final_t[bytes..], "6 的进展");
    }

    #[test]
    fn detect_and_resolve_ui_language_returns_zh_or_en() {
        let detected = detect_system_language();
        assert!(matches!(detected, "zh" | "en" | "pl" | "ja" | "ko" | "de" | "fr"));
        assert_eq!(resolve_ui_language("zh"), "zh");
        assert_eq!(resolve_ui_language("en"), "en");
        assert_eq!(resolve_ui_language("pl-PL"), "pl");
        assert_eq!(resolve_ui_language("ja"), "ja");
        assert_eq!(resolve_ui_language("ko_KR"), "ko");
        assert_eq!(resolve_ui_language("de-DE"), "de");
        assert_eq!(resolve_ui_language("fr"), "fr");
        assert_eq!(resolve_ui_language("auto"), detected);
    }

    #[test]
    fn compute_overlay_anchor_pos_handles_normal_dock_flip_and_right_edge() {
        let mon = LogicalRect {
            x: 0.0,
            y: 0.0,
            w: 1470.0,
            h: 956.0,
        };
        let win_w = 440.0;
        let win_h = 88.0;

        // 1. Mid-screen caret: sits slightly right & below caret.
        let (x1, y1) = compute_overlay_anchor_pos(
            LogicalRect { x: 300.0, y: 400.0, w: 2.0, h: 20.0 },
            win_w,
            win_h,
            mon,
            36.0,
            108.0,
            12.0,
        );
        assert_eq!(x1, 312.0);
        assert_eq!(y1, 428.0);

        // 2. Caret near bottom macOS Dock: flips above caret and clears 108pt Dock zone.
        let (x2, y2) = compute_overlay_anchor_pos(
            LogicalRect { x: 400.0, y: 820.0, w: 2.0, h: 20.0 },
            win_w,
            win_h,
            mon,
            36.0,
            108.0,
            12.0,
        );
        assert_eq!(x2, 412.0);
        assert!(y2 < 820.0);
        assert!(y2 + win_h <= 956.0 - 108.0);

        // 3. Caret near right edge: clamps cleanly inside monitor.
        let (x3, _) = compute_overlay_anchor_pos(
            LogicalRect { x: 1410.0, y: 300.0, w: 2.0, h: 20.0 },
            win_w,
            win_h,
            mon,
            36.0,
            108.0,
            12.0,
        );
        assert_eq!(x3, 1470.0 - 440.0 - 12.0);

        // 4. Caret near top menu bar / notch: respects 36pt top margin.
        let (_, y4) = compute_overlay_anchor_pos(
            LogicalRect { x: 200.0, y: 10.0, w: 2.0, h: 12.0 },
            win_w,
            win_h,
            mon,
            36.0,
            108.0,
            12.0,
        );
        assert!(y4 >= 36.0);

        // 5. Fixed bottom-center fallback (multi-monitor aware).
        let second_mon = LogicalRect {
            x: 1920.0,
            y: 0.0,
            w: 1440.0,
            h: 900.0,
        };
        let (bx, by) = compute_overlay_bottom_center_pos(win_w, win_h, second_mon, 12.0, 76.0);
        assert_eq!(bx, 1920.0 + (1440.0 - 440.0) / 2.0);
        assert_eq!(by, 900.0 - 88.0 - 76.0);
    }

    #[test]
    fn compute_selection_settle_ms_scales_and_clamps() {
        assert_eq!(compute_selection_settle_ms(0), 45);
        assert_eq!(compute_selection_settle_ms(7), 45);
        assert_eq!(compute_selection_settle_ms(8), 50);
        assert_eq!(compute_selection_settle_ms(200), 170);
        assert_eq!(compute_selection_settle_ms(500), 320);
        assert_eq!(compute_selection_settle_ms(2000), 320);
    }

    #[test]
    fn format_window_context_label_sanitizes_dedupes_and_truncates() {
        assert_eq!(
            format_window_context_label(Some("shion-type.exe"), "ShionType"),
            None
        );
        assert_eq!(
            format_window_context_label(Some("Code.exe"), "llm.rs - Visual Studio Code"),
            Some("llm.rs - Visual Studio Code".to_string())
        );
        assert_eq!(
            format_window_context_label(Some("Cursor.exe"), "<script>\nmain.rs\t工作区"),
            Some("Cursor · script main.rs 工作区".to_string())
        );
        let long_title = "这是一个非常长的窗口标题用来测试四十八个字符的安全截断逻辑不会在多字节字符边界上崩溃并且保持输出简洁";
        let formatted = format_window_context_label(Some("WeChat.exe"), long_title).unwrap();
        assert!(formatted.chars().count() <= 48);
    }

    #[test]
    fn hotkey_capture_state_handles_combos_multi_modifiers_and_solo_keys() {
        let mut st = HotkeyCaptureState::default();

        // 1. Ctrl + Shift + Space (with auto-repeat on modifiers)
        assert_eq!(
            st.on_key_event("LeftCtrl", true),
            CaptureOutcome::Preview(vec!["Ctrl".to_string()])
        );
        assert_eq!(
            st.on_key_event("LeftShift", true),
            CaptureOutcome::Preview(vec!["Ctrl".to_string(), "Shift".to_string()])
        );
        assert_eq!(
            st.on_key_event("LeftShift", true),
            CaptureOutcome::Preview(vec!["Ctrl".to_string(), "Shift".to_string()])
        );
        assert_eq!(
            st.on_key_event("Space", true),
            CaptureOutcome::Captured(HotkeyBinding {
                modifiers: vec!["Ctrl".to_string(), "Shift".to_string()],
                key: "Space".to_string(),
            })
        );

        // 2. Ctrl + Space & Alt + Digit1
        st.on_key_event("LeftCtrl", true);
        assert_eq!(
            st.on_key_event("Space", true),
            CaptureOutcome::Captured(HotkeyBinding {
                modifiers: vec!["Ctrl".to_string()],
                key: "Space".to_string(),
            })
        );

        st.on_key_event("LeftAlt", true);
        assert_eq!(
            st.on_key_event("Digit1", true),
            CaptureOutcome::Captured(HotkeyBinding {
                modifiers: vec!["Alt".to_string()],
                key: "Digit1".to_string(),
            })
        );

        // 3. Multi-modifier combos: Ctrl+Alt, Ctrl+Win, Alt+Shift
        st.on_key_event("LeftCtrl", true);
        st.on_key_event("LeftAlt", true);
        assert_eq!(
            st.on_key_event("LeftAlt", false),
            CaptureOutcome::Captured(HotkeyBinding {
                modifiers: vec!["Ctrl".to_string()],
                key: "LeftAlt".to_string(),
            })
        );
        // Releasing remaining modifier afterwards emits None
        assert_eq!(st.on_key_event("LeftCtrl", false), CaptureOutcome::None);

        st.on_key_event("LeftCtrl", true);
        st.on_key_event("LeftWin", true);
        assert_eq!(
            st.on_key_event("LeftCtrl", false),
            CaptureOutcome::Captured(HotkeyBinding {
                modifiers: vec!["Ctrl".to_string()],
                key: "LeftWin".to_string(),
            })
        );
        assert_eq!(st.on_key_event("LeftWin", false), CaptureOutcome::None);

        // 4. Solo RightAlt
        assert_eq!(
            st.on_key_event("RightAlt", true),
            CaptureOutcome::Preview(vec!["Alt".to_string()])
        );
        assert_eq!(
            st.on_key_event("RightAlt", false),
            CaptureOutcome::Captured(HotkeyBinding {
                modifiers: vec![],
                key: "RightAlt".to_string(),
            })
        );

        // 5. Solo non-modifier F8
        assert_eq!(
            st.on_key_event("F8", true),
            CaptureOutcome::Captured(HotkeyBinding {
                modifiers: vec![],
                key: "F8".to_string(),
            })
        );

        // 6. Escape cancels cleanly and resets held modifiers
        st.on_key_event("LeftCtrl", true);
        assert_eq!(st.on_key_event("Escape", true), CaptureOutcome::Cancelled);
        assert_eq!(
            st.on_key_event("KeyA", true),
            CaptureOutcome::Captured(HotkeyBinding {
                modifiers: vec![],
                key: "KeyA".to_string(),
            })
        );
    }

    #[test]
    fn field_snapshot_guard_never_reads_secure_readonly_or_unknown_fields() {
        for (role_allowed, secure, editable) in [
            (true, true, true),
            (false, true, true),
            (false, false, true),
            (true, false, false),
        ] {
            let called = std::cell::Cell::new(false);
            let snap = snapshot_from_field_guard((100, 99), role_allowed, secure, editable, || {
                called.set(true);
                Some("sensitive secret".to_string())
            })
            .unwrap();
            assert!(!called.get());
            assert!(snap.value.is_empty());
            assert!(!snap.editable);
            assert_eq!(snap.secure, secure);
        }

        let snap = snapshot_from_field_guard((100, 99), true, false, true, || {
            Some("hello world".to_string())
        })
        .unwrap();
        assert!(snap.editable);
        assert!(!snap.secure);
        assert_eq!(snap.value, "hello world");
    }

    #[test]
    fn macos_modifier_keys_and_bindings_handle_solo_right_option_and_combos() {
        assert_eq!(
            macos_modifier_keycode_is_down(0x3D, NX_DEVICE_R_ALT | K_CG_EVENT_FLAG_MASK_ALTERNATE),
            Some(true)
        );
        assert_eq!(
            macos_modifier_keycode_is_down(0x3D, NX_DEVICE_L_ALT | K_CG_EVENT_FLAG_MASK_ALTERNATE),
            Some(false)
        );
        assert_eq!(
            macos_modifier_keycode_is_down(0x3D, K_CG_EVENT_FLAG_MASK_ALTERNATE),
            Some(true)
        );
        assert_eq!(macos_modifier_keycode_is_down(0x3D, 0), Some(false));

        let hold_right_alt = HotkeyBinding {
            modifiers: vec![],
            key: "RightAlt".to_string(),
        };
        assert!(macos_matches_binding(
            0x3D,
            NX_DEVICE_R_ALT | K_CG_EVENT_FLAG_MASK_ALTERNATE,
            &hold_right_alt
        ));
        assert!(!macos_matches_binding(
            0x3D,
            NX_DEVICE_R_ALT | K_CG_EVENT_FLAG_MASK_ALTERNATE | K_CG_EVENT_FLAG_MASK_COMMAND,
            &hold_right_alt
        ));

        let toggle = HotkeyBinding {
            modifiers: vec!["Ctrl".to_string(), "Shift".to_string()],
            key: "Space".to_string(),
        };
        assert!(macos_matches_binding(
            0x31,
            K_CG_EVENT_FLAG_MASK_CONTROL | K_CG_EVENT_FLAG_MASK_SHIFT,
            &toggle
        ));
        assert!(!macos_matches_binding(
            0x31,
            K_CG_EVENT_FLAG_MASK_CONTROL,
            &toggle
        ));

        let review = HotkeyBinding {
            modifiers: vec!["Alt".to_string(), "Shift".to_string()],
            key: "Space".to_string(),
        };
        assert!(macos_matches_binding(
            0x31,
            K_CG_EVENT_FLAG_MASK_ALTERNATE | K_CG_EVENT_FLAG_MASK_SHIFT,
            &review
        ));

        let meeting_off = HotkeyBinding {
            modifiers: vec!["Alt".to_string()],
            key: "Digit1".to_string(),
        };
        assert!(macos_matches_binding(
            0x12,
            K_CG_EVENT_FLAG_MASK_ALTERNATE | NX_DEVICE_L_ALT,
            &meeting_off
        ));

        let meeting_on = HotkeyBinding {
            modifiers: vec!["Alt".to_string()],
            key: "Digit2".to_string(),
        };
        assert!(macos_matches_binding(
            0x13,
            K_CG_EVENT_FLAG_MASK_ALTERNATE,
            &meeting_on
        ));
        assert!(macos_matches_binding(
            0x54, // Numpad2
            K_CG_EVENT_FLAG_MASK_ALTERNATE,
            &meeting_on
        ));
        assert!(!macos_matches_binding(
            0x13,
            K_CG_EVENT_FLAG_MASK_ALTERNATE | K_CG_EVENT_FLAG_MASK_CONTROL,
            &meeting_on
        ));

        let meeting_pause = HotkeyBinding {
            modifiers: vec!["Alt".to_string()],
            key: "Digit3".to_string(),
        };
        assert!(macos_matches_binding(
            0x14,
            K_CG_EVENT_FLAG_MASK_ALTERNATE | NX_DEVICE_R_ALT,
            &meeting_pause
        ));
        assert!(macos_matches_binding(
            0x55, // Numpad3
            K_CG_EVENT_FLAG_MASK_ALTERNATE,
            &meeting_pause
        ));
    }

    #[test]
    fn macos_tap_health_tracker_avoids_thrashing_and_handles_recovery() {
        let mut tracker = TapHealthTracker::new(true, true);
        for _ in 0..10 {
            assert_eq!(
                tracker.on_tick(2_000, true, true, true, true, true, false, 0),
                TapHealthAction::Keep
            );
        }
        for _ in 0..4 {
            assert_eq!(
                tracker.on_tick(2_000, true, true, true, true, true, false, 0),
                TapHealthAction::Keep
            );
        }
        assert_eq!(
            tracker.on_tick(2_000, true, true, true, true, true, false, 0),
            TapHealthAction::ProbeUpgrade("active_upgrade_probe_ok")
        );
        for _ in 0..15 {
            assert_eq!(
                tracker.on_tick(2_000, true, true, true, true, true, false, 0),
                TapHealthAction::Keep
            );
        }

        let mut perm_tracker = TapHealthTracker::new(false, false);
        assert_eq!(
            perm_tracker.on_tick(2_000, false, false, true, true, true, false, 0),
            TapHealthAction::Keep
        );
        assert_eq!(
            perm_tracker.on_tick(2_000, true, false, true, true, true, false, 0),
            TapHealthAction::ProbeUpgrade("permission_granted")
        );

        assert_eq!(
            perm_tracker.on_tick(2_000, true, true, true, false, false, false, 0),
            TapHealthAction::ReenableInPlace
        );
        assert_eq!(
            perm_tracker.on_tick(2_000, true, true, true, false, false, false, 0),
            TapHealthAction::Rebuild("tap_disabled_recover_failed")
        );

        assert_eq!(
            perm_tracker.on_tick(2_000, true, true, false, true, false, false, 0),
            TapHealthAction::Rebuild("mach_port_invalid")
        );
        assert_eq!(
            perm_tracker.on_tick(15_000, true, true, true, false, false, false, 1),
            TapHealthAction::Rebuild("sleep_wake_recover")
        );
        assert_eq!(
            perm_tracker.on_tick(2_000, true, true, true, true, true, true, 0),
            TapHealthAction::Rebuild("manual_recheck")
        );
    }

    #[test]
    fn format_window_context_handles_multibyte_macos_app_names_without_panic() {
        assert_eq!(
            format_window_context_label(Some("访达"), "桌面"),
            Some("访达 · 桌面".to_string())
        );
        assert_eq!(
            format_window_context_label(Some("微信"), ""),
            Some("微信".to_string())
        );
        assert_eq!(
            format_window_context_label(Some("备忘录"), "会议纪要"),
            Some("备忘录 · 会议纪要".to_string())
        );
        assert_eq!(
            format_window_context_label(Some("系统设置"), "隐私与安全性"),
            Some("系统设置 · 隐私与安全性".to_string())
        );
        assert_eq!(
            format_window_context_label(Some("Safari浏览器"), "GitHub"),
            Some("Safari浏览器 · GitHub".to_string())
        );
        assert_eq!(format_window_context_label(Some("ShionType"), "语音输入"), None);
        assert_eq!(format_window_context_label(Some("shion-type.exe"), "Voice"), None);
        assert_eq!(
            format_window_context_label(Some("Cursor.exe"), "main.rs"),
            Some("Cursor · main.rs".to_string())
        );
        assert_eq!(
            format_window_context_label(Some("CODE.EXE"), "README.md"),
            Some("CODE · README.md".to_string())
        );
    }
}
