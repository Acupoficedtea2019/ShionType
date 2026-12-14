#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use crate::domain::{HotkeyBinding, HotkeyRuntimeConfig};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, RwLock};
use std::time::Duration;

static CLIPBOARD_OP_GEN: AtomicU64 = AtomicU64::new(0);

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
            if trimmed.len() >= 4 && trimmed[trimmed.len() - 4..].eq_ignore_ascii_case(".exe") {
                trimmed[..trimmed.len() - 4].trim().to_string()
            } else {
                trimmed.to_string()
            }
        })
        .filter(|s| !s.is_empty());

    if exe_clean
        .as_deref()
        .is_some_and(|e| e.eq_ignore_ascii_case("shion-type"))
    {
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

pub fn is_accessibility_trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        return macos::is_accessibility_trusted();
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

pub fn is_input_monitoring_granted() -> bool {
    #[cfg(target_os = "macos")]
    {
        return macos::is_input_monitoring_granted();
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

pub fn is_hotkey_hook_active() -> bool {
    #[cfg(target_os = "macos")]
    {
        return macos::is_hotkey_hook_active();
    }
    #[cfg(not(target_os = "macos"))]
    {
        true
    }
}

pub fn hotkey_hook_mode() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        return macos::hotkey_hook_mode();
    }
    #[cfg(not(target_os = "macos"))]
    {
        "active"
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
                    if normalized.starts_with("zh") {
                        return "zh";
                    }
                    return "en";
                }
            }
        }
        "en"
    }
}

pub fn resolve_ui_language(pref: &str) -> &'static str {
    match pref.trim().to_ascii_lowercase().as_str() {
        "zh" | "zh-cn" | "zh_cn" | "zh-hans" => "zh",
        "en" | "en-us" | "en_us" | "en-gb" => "en",
        _ => detect_system_language(),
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

    // Multi-line structured output uses clipboard paste so newlines are preserved safely
    // without triggering Enter/Send in chat applications.
    if text.contains('\n') {
        paste_text_preserving_clipboard(text, restore_delay_ms)?;
        return Ok("结构化多行保护粘贴");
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
        assert!(detected == "zh" || detected == "en");
        assert_eq!(resolve_ui_language("zh"), "zh");
        assert_eq!(resolve_ui_language("en"), "en");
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
}
