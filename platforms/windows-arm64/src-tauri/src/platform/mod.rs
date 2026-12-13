#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

use crate::state::HotkeyRuntimeConfig;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, RwLock};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    HoldDown,
    HoldUp,
    ToggleTrigger,
    ToggleConfirmEnd,
    CancelListening,
    ReviewToggle,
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
    position_overlay_near_cursor(window);
    Ok(())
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

pub fn ensure_single_instance_or_activate_existing() -> bool {
    #[cfg(target_os = "windows")]
    {
        return windows::acquire_single_instance_or_focus_existing();
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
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

    let typed_chars = typed_draft.chars().count();
    let (lcp_chars, lcp_bytes) = if final_text.contains('\n') {
        (0, 0)
    } else {
        compute_lcp_unicode(typed_draft, final_text)
    };

    let bs_count = typed_chars.saturating_sub(lcp_chars);
    if bs_count > 0 {
        send_backspaces(bs_count)?;
        std::thread::sleep(Duration::from_millis(35));
    }

    let suffix = &final_text[lcp_bytes..];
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
    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("open clipboard failed: {e}"))?;
    let previous = clipboard.get_text().ok();

    clipboard
        .set_text(text.to_string())
        .map_err(|e| format!("write clipboard failed: {e}"))?;

    // Give clipboard owners a brief moment to settle before sending Ctrl+V / Cmd+V.
    std::thread::sleep(Duration::from_millis(35));

    send_paste_shortcut()?;

    std::thread::sleep(Duration::from_millis(restore_delay_ms.max(40)));
    if let Some(prev) = previous {
        let _ = clipboard.set_text(prev);
    }
    Ok(())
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
}
