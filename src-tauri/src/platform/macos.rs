use crate::platform::{
    compute_overlay_anchor_pos, CaptureOutcome, HotkeyAction, HotkeyCaptureState, LogicalRect,
};
use crate::domain::{HotkeyBinding, HotkeyRuntimeConfig};
use std::ffi::{c_void, CStr};
use std::os::raw::{c_char, c_ulong};
use std::path::PathBuf;
use std::process::Command;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;
use tauri::{LogicalPosition, Position};

const K_CG_HID_EVENT_TAP: u32 = 0;
const K_CG_SESSION_EVENT_TAP: u32 = 1;
const K_CG_HEAD_INSERT_EVENT_TAP: u32 = 0;
const K_CG_EVENT_TAP_OPTION_DEFAULT: u32 = 0;
const K_CG_EVENT_TAP_OPTION_LISTEN_ONLY: u32 = 1;
const K_CG_EVENT_SOURCE_STATE_HID_SYSTEM: i32 = 1;
const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
const K_AX_VALUE_CGPOINT_TYPE: i32 = 1;
const K_AX_VALUE_CGSIZE_TYPE: i32 = 2;
const K_AX_VALUE_CGRECT_TYPE: i32 = 3;

const K_CG_EVENT_KEY_DOWN: u32 = 10;
const K_CG_EVENT_KEY_UP: u32 = 11;
const K_CG_EVENT_FLAGS_CHANGED: u32 = 12;
const K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
const K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

const K_CG_KEYBOARD_EVENT_KEYCODE: u32 = 9;
const K_CG_EVENT_SOURCE_USER_DATA: u32 = 42;
const SYNTHETIC_EVENT_TAG: i64 = 0x4F53_5449;

const K_CG_EVENT_FLAG_MASK_ALPHA_SHIFT: u64 = 0x0001_0000;
const K_CG_EVENT_FLAG_MASK_SHIFT: u64 = 0x0002_0000;
const K_CG_EVENT_FLAG_MASK_CONTROL: u64 = 0x0004_0000;
const K_CG_EVENT_FLAG_MASK_ALTERNATE: u64 = 0x0008_0000;
const K_CG_EVENT_FLAG_MASK_COMMAND: u64 = 0x0010_0000;

const NX_DEVICE_L_CTL: u64 = 0x0000_0001;
const NX_DEVICE_L_SHIFT: u64 = 0x0000_0002;
const NX_DEVICE_R_SHIFT: u64 = 0x0000_0004;
const NX_DEVICE_L_CMD: u64 = 0x0000_0008;
const NX_DEVICE_R_CMD: u64 = 0x0000_0010;
const NX_DEVICE_L_ALT: u64 = 0x0000_0020;
const NX_DEVICE_R_ALT: u64 = 0x0000_0040;
const NX_DEVICE_R_CTL: u64 = 0x0000_2000;

const K_VK_RETURN: u16 = 0x24;
const K_VK_ESCAPE: u16 = 0x35;
const K_VK_DELETE: u16 = 0x33;
const K_VK_ANSI_V: u16 = 0x09;
const K_VK_LEFT_ARROW: u16 = 0x7B;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGSize {
    width: f64,
    height: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CGRect {
    origin: CGPoint,
    size: CGSize,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventCreate(source: *mut c_void) -> *mut c_void;
    fn CGEventGetLocation(event: *mut c_void) -> CGPoint;
    fn CGEventSourceCreate(state_id: i32) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(
        source: *mut c_void,
        virtual_key: u16,
        key_down: bool,
    ) -> *mut c_void;
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventGetFlags(event: *mut c_void) -> u64;
    fn CGEventKeyboardSetUnicodeString(
        event: *mut c_void,
        string_length: c_ulong,
        unicode_string: *const u16,
    );
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
    fn CGEventTapCreate(
        tap: u32,
        place: u32,
        options: u32,
        events_of_interest: u64,
        callback: unsafe extern "C" fn(*mut c_void, u32, *mut c_void, *mut c_void) -> *mut c_void,
        user_info: *mut c_void,
    ) -> *mut c_void;
    fn CGEventTapEnable(tap: *mut c_void, enable: bool);
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFRunLoopCommonModes: *const c_void;
    static kCFBooleanTrue: *const c_void;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFDictionaryCreate(
        allocator: *const c_void,
        keys: *const *const c_void,
        values: *const *const c_void,
        num_values: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> *mut c_void;
    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external_representation: u8,
    ) -> *mut c_void;
    fn CFGetTypeID(cf: *const c_void) -> usize;
    fn CFHash(cf: *const c_void) -> c_ulong;
    fn CFStringGetTypeID() -> usize;
    fn CFStringGetLength(the_string: *const c_void) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetCString(
        the_string: *const c_void,
        buffer: *mut c_char,
        buffer_size: isize,
        encoding: u32,
    ) -> u8;
    fn CFRelease(cf: *mut c_void);
    fn CFMachPortCreateRunLoopSource(
        allocator: *mut c_void,
        port: *mut c_void,
        order: isize,
    ) -> *mut c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopAddSource(rl: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopRun();
    fn CFRunLoopStop(rl: *mut c_void);
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    static kAXTrustedCheckOptionPrompt: *const c_void;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
    fn AXUIElementCreateSystemWide() -> *mut c_void;
    fn AXUIElementGetPid(element: *mut c_void, pid: *mut i32) -> i32;
    fn AXUIElementIsAttributeSettable(
        element: *mut c_void,
        attribute: *mut c_void,
        settable: *mut u8,
    ) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: *mut c_void,
        attribute: *mut c_void,
        value: *mut *mut c_void,
    ) -> i32;
    fn AXUIElementCopyParameterizedAttributeValue(
        element: *mut c_void,
        parameterized_attribute: *mut c_void,
        parameter: *mut c_void,
        result: *mut *mut c_void,
    ) -> i32;
    fn AXValueGetValue(value: *mut c_void, value_type: i32, value_ptr: *mut c_void) -> u8;
}

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {
    static AVMediaTypeAudio: *const c_void;
}

#[link(name = "objc")]
extern "C" {
    static _NSConcreteGlobalBlock: u8;
    fn objc_getClass(name: *const c_char) -> *const c_void;
    fn sel_registerName(name: *const c_char) -> *const c_void;
    fn objc_msgSend();
}

const BLOCK_IS_GLOBAL: i32 = 1 << 28;

#[repr(C)]
struct ObjcBlockDescriptor {
    reserved: c_ulong,
    size: c_ulong,
}

#[repr(C)]
struct ObjcMicAccessBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*mut c_void, u8),
    descriptor: *const ObjcBlockDescriptor,
}

static MIC_ACCESS_BLOCK_DESCRIPTOR: ObjcBlockDescriptor = ObjcBlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<ObjcMicAccessBlock>() as c_ulong,
};
static MIC_REQ_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
static MIC_ACCESS_BLOCK_PTR: OnceLock<usize> = OnceLock::new();

unsafe extern "C" fn mic_access_block_invoke(_block: *mut c_void, _granted: u8) {
    MIC_REQ_IN_FLIGHT.store(false, Ordering::SeqCst);
}

fn mic_access_block_ptr() -> *const c_void {
    let addr = *MIC_ACCESS_BLOCK_PTR.get_or_init(|| {
        let boxed = Box::new(ObjcMicAccessBlock {
            isa: unsafe { (&_NSConcreteGlobalBlock as *const u8).cast::<c_void>() },
            flags: BLOCK_IS_GLOBAL,
            reserved: 0,
            invoke: mic_access_block_invoke,
            descriptor: &MIC_ACCESS_BLOCK_DESCRIPTOR,
        });
        Box::into_raw(boxed) as usize
    });
    addr as *const c_void
}

unsafe fn ax_cf_str(s: &str) -> *mut c_void {
    CFStringCreateWithBytes(
        ptr::null(),
        s.as_ptr(),
        s.len() as isize,
        K_CF_STRING_ENCODING_UTF8,
        0,
    )
}

unsafe fn ax_copy_attr(element: *mut c_void, attr_name: &str) -> *mut c_void {
    let key = ax_cf_str(attr_name);
    if key.is_null() {
        return ptr::null_mut();
    }
    let mut out: *mut c_void = ptr::null_mut();
    let err = AXUIElementCopyAttributeValue(element, key, &mut out);
    CFRelease(key);
    if err == 0 {
        out
    } else {
        if !out.is_null() {
            CFRelease(out);
        }
        ptr::null_mut()
    }
}

fn detect_cursor_anchor_logical() -> Option<LogicalRect> {
    unsafe {
        if AXIsProcessTrusted() != 0 {
            let system = AXUIElementCreateSystemWide();
            if !system.is_null() {
                let focused = ax_copy_attr(system, "AXFocusedUIElement");
                CFRelease(system);

                if !focused.is_null() {
                    // Tier 1: Exact text caret bounds via AXSelectedTextRange + AXBoundsForRange.
                    let range = ax_copy_attr(focused, "AXSelectedTextRange");
                    if !range.is_null() {
                        let bounds_attr = ax_cf_str("AXBoundsForRange");
                        let mut bounds_val: *mut c_void = ptr::null_mut();
                        let ok = !bounds_attr.is_null()
                            && AXUIElementCopyParameterizedAttributeValue(
                                focused,
                                bounds_attr,
                                range,
                                &mut bounds_val,
                            ) == 0;
                        if !bounds_attr.is_null() {
                            CFRelease(bounds_attr);
                        }
                        CFRelease(range);

                        if ok && !bounds_val.is_null() {
                            let mut rect = CGRect::default();
                            let got = AXValueGetValue(
                                bounds_val,
                                K_AX_VALUE_CGRECT_TYPE,
                                (&mut rect as *mut CGRect).cast(),
                            ) != 0;
                            CFRelease(bounds_val);
                            if got
                                && rect.size.height > 1.0
                                && rect.size.height < 160.0
                                && (rect.origin.x.abs() > 0.5 || rect.origin.y.abs() > 0.5)
                            {
                                CFRelease(focused);
                                return Some(LogicalRect {
                                    x: rect.origin.x,
                                    y: rect.origin.y,
                                    w: rect.size.width.clamp(2.0, 16.0),
                                    h: rect.size.height,
                                });
                            }
                        } else if !bounds_val.is_null() {
                            CFRelease(bounds_val);
                        }
                    }

                    // Tier 2: Focused input field position & size fallback.
                    let pos_val = ax_copy_attr(focused, "AXPosition");
                    let size_val = ax_copy_attr(focused, "AXSize");
                    CFRelease(focused);

                    let mut pt = CGPoint::default();
                    let mut sz = CGSize::default();
                    let got_pt = !pos_val.is_null()
                        && AXValueGetValue(
                            pos_val,
                            K_AX_VALUE_CGPOINT_TYPE,
                            (&mut pt as *mut CGPoint).cast(),
                        ) != 0;
                    let got_sz = !size_val.is_null()
                        && AXValueGetValue(
                            size_val,
                            K_AX_VALUE_CGSIZE_TYPE,
                            (&mut sz as *mut CGSize).cast(),
                        ) != 0;
                    if !pos_val.is_null() {
                        CFRelease(pos_val);
                    }
                    if !size_val.is_null() {
                        CFRelease(size_val);
                    }

                    if got_pt && got_sz && sz.width > 12.0 && sz.height > 12.0 && sz.height <= 260.0
                    {
                        return Some(LogicalRect {
                            x: pt.x,
                            y: pt.y,
                            w: 4.0,
                            h: sz.height,
                        });
                    }
                }
            }
        }

        // Tier 3: Mouse pointer position (global CG logical coordinates).
        let ev = CGEventCreate(ptr::null_mut());
        if !ev.is_null() {
            let pt = CGEventGetLocation(ev);
            CFRelease(ev);
            return Some(LogicalRect {
                x: pt.x,
                y: pt.y,
                w: 6.0,
                h: 16.0,
            });
        }
    }
    None
}

pub fn position_overlay_near_cursor(window: &tauri::WebviewWindow) {
    let mut monitors: Vec<LogicalRect> = window
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(|m| {
            let scale = m.scale_factor().max(0.5);
            let p = m.position();
            let s = m.size();
            LogicalRect {
                x: p.x as f64 / scale,
                y: p.y as f64 / scale,
                w: s.width as f64 / scale,
                h: s.height as f64 / scale,
            }
        })
        .collect();

    if monitors.is_empty() {
        if let Ok(Some(m)) = window.primary_monitor() {
            let scale = m.scale_factor().max(0.5);
            let p = m.position();
            let s = m.size();
            monitors.push(LogicalRect {
                x: p.x as f64 / scale,
                y: p.y as f64 / scale,
                w: s.width as f64 / scale,
                h: s.height as f64 / scale,
            });
        }
    }

    let Some(&primary) = monitors.first() else {
        return;
    };

    let scale = window.scale_factor().unwrap_or(1.0).max(0.5);
    let (win_w, win_h) = window
        .outer_size()
        .map(|s| (s.width as f64 / scale, s.height as f64 / scale))
        .unwrap_or((340.0, 44.0));

    if let Some(anchor) = detect_cursor_anchor_logical() {
        let mon = monitors
            .iter()
            .copied()
            .find(|m| {
                anchor.x >= m.x
                    && anchor.x <= m.x + m.w
                    && anchor.y >= m.y
                    && anchor.y <= m.y + m.h
            })
            .unwrap_or(primary);

        let (x, y) = compute_overlay_anchor_pos(anchor, win_w, win_h, mon, 36.0, 108.0, 12.0);
        let _ = window.set_position(Position::Logical(LogicalPosition::new(x, y)));
    } else {
        let x = primary.x + ((primary.w - win_w) / 2.0).max(0.0);
        let y = primary.y + (primary.h - win_h - 128.0).max(36.0);
        let _ = window.set_position(Position::Logical(LogicalPosition::new(x, y)));
    }
}

pub fn configure_overlay_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    let _ = window.set_shadow(false);
    let _ = window.set_background_color(None);
    let _ = window.set_always_on_top(true);
    let _ = window.set_visible_on_all_workspaces(true);
    let _ = window.set_focusable(false);
    let _ = window.set_ignore_cursor_events(true);
    Ok(())
}

pub fn show_overlay_window(window: &tauri::WebviewWindow, reposition: bool) {
    let already_visible = window.is_visible().unwrap_or(false);
    if reposition || !already_visible {
        position_overlay_near_cursor(window);
    }
    if !already_visible {
        let _ = window.show();
    }
}

pub fn hide_overlay_window(window: &tauri::WebviewWindow) {
    let _ = window.hide();
}

unsafe fn cfstring_to_rust(cf_obj: *mut c_void) -> Option<String> {
    if cf_obj.is_null() || CFGetTypeID(cf_obj) != CFStringGetTypeID() {
        return None;
    }
    let mut buf = [0u8; 1024];
    let ok = CFStringGetCString(
        cf_obj,
        buf.as_mut_ptr() as *mut c_char,
        buf.len() as isize,
        K_CF_STRING_ENCODING_UTF8,
    ) != 0;
    if !ok {
        return None;
    }
    let s = CStr::from_ptr(buf.as_ptr() as *const c_char)
        .to_string_lossy()
        .trim()
        .to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

pub fn get_foreground_hwnd() -> isize {
    0
}

pub fn get_foreground_window_context() -> Option<String> {
    unsafe {
        if AXIsProcessTrusted() == 0 {
            return None;
        }
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return None;
        }

        let focused_app = ax_copy_attr(system, "AXFocusedApplication");
        let app_name = if !focused_app.is_null() {
            let t = ax_copy_attr(focused_app, "AXTitle");
            let res = cfstring_to_rust(t);
            if !t.is_null() {
                CFRelease(t);
            }
            res
        } else {
            None
        };

        let focused_win = if !focused_app.is_null() {
            let w = ax_copy_attr(focused_app, "AXFocusedWindow");
            if !w.is_null() {
                w
            } else {
                ax_copy_attr(system, "AXFocusedWindow")
            }
        } else {
            ax_copy_attr(system, "AXFocusedWindow")
        };

        let win_title = if !focused_win.is_null() {
            let t = ax_copy_attr(focused_win, "AXTitle");
            let res = cfstring_to_rust(t).unwrap_or_default();
            if !t.is_null() {
                CFRelease(t);
            }
            CFRelease(focused_win);
            res
        } else {
            String::new()
        };

        if !focused_app.is_null() {
            CFRelease(focused_app);
        }
        CFRelease(system);

        crate::platform::format_window_context_label(app_name.as_deref(), &win_title)
    }
}

pub fn has_editable_focus() -> bool {
    unsafe {
        if AXIsProcessTrusted() == 0 {
            return false;
        }
        let system = AXUIElementCreateSystemWide();
        if system.is_null() {
            return true;
        }

        let focused_app = ax_copy_attr(system, "AXFocusedApplication");
        let app_name = if !focused_app.is_null() {
            let t = ax_copy_attr(focused_app, "AXTitle");
            let res = cfstring_to_rust(t);
            if !t.is_null() {
                CFRelease(t);
            }
            CFRelease(focused_app);
            res
        } else {
            None
        };

        let focused_el = ax_copy_attr(system, "AXFocusedUIElement");
        let role = if !focused_el.is_null() {
            let r = ax_copy_attr(focused_el, "AXRole");
            let res = cfstring_to_rust(r);
            if !r.is_null() {
                CFRelease(r);
            }
            CFRelease(focused_el);
            res
        } else {
            None
        };

        CFRelease(system);

        let is_self_app = app_name.as_deref().is_some_and(|n| {
            let lower = n.trim().to_ascii_lowercase();
            lower == "shiontype" || lower == "shion-type"
        });
        if is_self_app {
            return matches!(
                role.as_deref(),
                Some("AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox")
            );
        }

        if let Some(r) = role.as_deref() {
            if matches!(
                r,
                "AXButton"
                    | "AXMenuItem"
                    | "AXMenu"
                    | "AXToolbar"
                    | "AXCheckBox"
                    | "AXRadioButton"
                    | "AXPopUpButton"
                    | "AXTabGroup"
                    | "AXWindow"
            ) {
                return false;
            }
        }
        true
    }
}

struct CfOwned(*mut c_void);

impl CfOwned {
    unsafe fn new(ptr: *mut c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    fn as_ptr(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { CFRelease(self.0) };
        }
    }
}

unsafe fn ax_copy_attr_status(element: *mut c_void, attr_name: &str) -> (i32, Option<CfOwned>) {
    let key = ax_cf_str(attr_name);
    if key.is_null() {
        return (-25200, None);
    }
    let key_guard = CfOwned(key);
    let mut out: *mut c_void = ptr::null_mut();
    let err = AXUIElementCopyAttributeValue(element, key_guard.as_ptr(), &mut out);
    if err == 0 {
        (0, CfOwned::new(out))
    } else {
        if !out.is_null() {
            CFRelease(out);
        }
        (err, None)
    }
}

unsafe fn read_cf_string_full(cf_obj: *mut c_void) -> Option<String> {
    if cf_obj.is_null() || CFGetTypeID(cf_obj) != CFStringGetTypeID() {
        return None;
    }
    let char_len = CFStringGetLength(cf_obj).clamp(0, 65_536);
    let max_bytes = CFStringGetMaximumSizeForEncoding(char_len, K_CF_STRING_ENCODING_UTF8);
    if max_bytes <= 0 {
        return Some(String::new());
    }
    let mut buf = vec![0u8; (max_bytes as usize) + 1];
    let ok = CFStringGetCString(
        cf_obj,
        buf.as_mut_ptr() as *mut c_char,
        buf.len() as isize,
        K_CF_STRING_ENCODING_UTF8,
    ) != 0;
    if !ok {
        return None;
    }
    Some(
        CStr::from_ptr(buf.as_ptr() as *const c_char)
            .to_string_lossy()
            .into_owned(),
    )
}

fn allows_macos_learning_role(role: Option<&str>, subrole: Option<&str>) -> (bool, bool) {
    if role == Some("AXSecureTextField") || subrole == Some("AXSecureTextField") {
        return (false, true);
    }
    let allowed = matches!(
        role,
        Some("AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField")
    );
    (allowed, false)
}

pub fn read_focused_field_snapshot() -> Option<crate::platform::FocusedFieldSnapshot> {
    unsafe {
        if AXIsProcessTrusted() == 0 {
            return None;
        }
        let system = CfOwned::new(AXUIElementCreateSystemWide())?;
        let (focus_err, focused_opt) = ax_copy_attr_status(system.as_ptr(), "AXFocusedUIElement");
        if focus_err != 0 {
            return None;
        }
        let focused = focused_opt?;

        let mut pid: i32 = 0;
        if AXUIElementGetPid(focused.as_ptr(), &mut pid) != 0
            || pid <= 0
            || pid == std::process::id() as i32
        {
            return None;
        }
        let elem_hash = CFHash(focused.as_ptr()) as u64;

        let (role_err, role_obj) = ax_copy_attr_status(focused.as_ptr(), "AXRole");
        if role_err != 0 && role_err != -25205 && role_err != -25212 {
            return None;
        }
        let role = role_obj.and_then(|o| read_cf_string_full(o.as_ptr()));

        let (subrole_err, subrole_obj) = ax_copy_attr_status(focused.as_ptr(), "AXSubrole");
        if subrole_err != 0 && subrole_err != -25205 && subrole_err != -25212 {
            return None;
        }
        let subrole = subrole_obj.and_then(|o| read_cf_string_full(o.as_ptr()));

        let (role_allowed, is_secure) =
            allows_macos_learning_role(role.as_deref(), subrole.as_deref());

        let editable = if !is_secure && role_allowed {
            let key = CfOwned::new(ax_cf_str("AXValue"))?;
            let mut settable: u8 = 0;
            AXUIElementIsAttributeSettable(focused.as_ptr(), key.as_ptr(), &mut settable) == 0
                && settable != 0
        } else {
            false
        };

        crate::platform::snapshot_from_field_guard(
            (pid, elem_hash),
            role_allowed,
            is_secure,
            editable,
            || {
                let (val_err, val_obj) = ax_copy_attr_status(focused.as_ptr(), "AXValue");
                if val_err != 0 {
                    return None;
                }
                val_obj.and_then(|o| read_cf_string_full(o.as_ptr()))
            },
        )
    }
}

fn macos_launch_agent_plist_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("LaunchAgents")
            .join("com.shiontype.desktop.plist"),
    )
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn sync_startup_and_wake_daemon(auto_start_on_login: bool, _wake_daemon_enabled: bool) {
    let Some(plist_path) = macos_launch_agent_plist_path() else {
        return;
    };
    if !auto_start_on_login {
        let _ = std::fs::remove_file(plist_path);
        return;
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if let Some(parent) = plist_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let exe_escaped = xml_escape(&exe.to_string_lossy());
    let plist_body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n\
<dict>\n\
  <key>Label</key>\n\
  <string>com.shiontype.desktop</string>\n\
  <key>ProgramArguments</key>\n\
  <array>\n\
    <string>{exe_escaped}</string>\n\
    <string>--background</string>\n\
  </array>\n\
  <key>RunAtLoad</key>\n\
  <true/>\n\
</dict>\n\
</plist>\n"
    );
    let _ = std::fs::write(plist_path, plist_body);
}

pub fn is_hotkey_binding_currently_pressed(binding: &HotkeyBinding) -> bool {
    if binding.key.trim().is_empty() {
        return false;
    }
    let Some(main_kc) = key_name_to_mac_keycode(&binding.key) else {
        return false;
    };
    unsafe {
        if !CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, main_kc) {
            return false;
        }
        for m in &binding.modifiers {
            let down = match m.as_str() {
                "Ctrl" | "Control" => {
                    CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, 0x3B)
                        || CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, 0x3E)
                }
                "Alt" | "Option" => {
                    CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, 0x3A)
                        || CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, 0x3D)
                }
                "Shift" => {
                    CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, 0x38)
                        || CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, 0x3C)
                }
                "Win" | "Super" | "Cmd" | "Command" => {
                    CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, 0x37)
                        || CGEventSourceKeyState(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM, 0x36)
                }
                _ => false,
            };
            if !down {
                return false;
            }
        }
        true
    }
}

pub fn is_accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() != 0 }
}

pub fn is_input_monitoring_granted() -> bool {
    unsafe { CGPreflightListenEventAccess() }
}

pub fn is_hotkey_hook_active() -> bool {
    HOTKEY_HOOK_ACTIVE.load(Ordering::Relaxed)
}

pub fn hotkey_hook_mode() -> &'static str {
    match HOTKEY_HOOK_MODE.load(Ordering::Relaxed) {
        1 => "active_session",
        2 => "active_hid",
        3 => "listen_only_session",
        4 => "listen_only_hid",
        _ => "inactive",
    }
}

pub fn microphone_permission_status() -> &'static str {
    unsafe {
        let cls = objc_getClass(b"AVCaptureDevice\0".as_ptr().cast());
        let sel = sel_registerName(b"authorizationStatusForMediaType:\0".as_ptr().cast());
        let media_type = AVMediaTypeAudio;
        if cls.is_null() || sel.is_null() || media_type.is_null() {
            return "unknown";
        }
        let msg_send: unsafe extern "C" fn(*const c_void, *const c_void, *const c_void) -> isize =
            std::mem::transmute(objc_msgSend as *const c_void);
        match msg_send(cls, sel, media_type) {
            0 => "not_determined",
            1 => "restricted",
            2 => "denied",
            3 => "authorized",
            _ => "unknown",
        }
    }
}

pub fn request_microphone_permission() {
    if microphone_permission_status() != "not_determined" {
        return;
    }
    if MIC_REQ_IN_FLIGHT
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    unsafe {
        let cls = objc_getClass(b"AVCaptureDevice\0".as_ptr().cast());
        let sel = sel_registerName(b"requestAccessForMediaType:completionHandler:\0".as_ptr().cast());
        let media_type = AVMediaTypeAudio;
        if cls.is_null() || sel.is_null() || media_type.is_null() {
            MIC_REQ_IN_FLIGHT.store(false, Ordering::SeqCst);
            return;
        }
        let msg_send: unsafe extern "C" fn(
            *const c_void,
            *const c_void,
            *const c_void,
            *const c_void,
        ) = std::mem::transmute(objc_msgSend as *const c_void);
        msg_send(cls, sel, media_type, mic_access_block_ptr());
    }
}

fn prompt_accessibility_permission() -> bool {
    unsafe {
        let keys = [kAXTrustedCheckOptionPrompt];
        let values = [kCFBooleanTrue];
        let dict = CFDictionaryCreate(
            ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            (&kCFTypeDictionaryKeyCallBacks as *const u8).cast(),
            (&kCFTypeDictionaryValueCallBacks as *const u8).cast(),
        );
        if dict.is_null() {
            return AXIsProcessTrusted() != 0;
        }
        let trusted = AXIsProcessTrustedWithOptions(dict) != 0;
        CFRelease(dict);
        trusted
    }
}

pub fn open_privacy_settings(kind: &str) -> Result<(), String> {
    let target = match kind {
        "input" => {
            unsafe {
                let _ = CGRequestListenEventAccess();
            }
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
        }
        "mic" => {
            if microphone_permission_status() == "not_determined" {
                request_microphone_permission();
                return Ok(());
            }
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone"
        }
        _ => {
            let _ = prompt_accessibility_permission();
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        }
    };
    Command::new("open")
        .arg(target)
        .spawn()
        .map_err(|e| format!("打开系统设置失败: {e}"))?;
    Ok(())
}

unsafe fn post_tagged_key(keycode: u16, key_down: bool, flags: Option<u64>) -> Result<(), String> {
    let src = CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM);
    let ev = CGEventCreateKeyboardEvent(src, keycode, key_down);
    if !src.is_null() {
        CFRelease(src);
    }
    if ev.is_null() {
        return Err("CGEventCreateKeyboardEvent returned null".to_string());
    }
    CGEventSetIntegerValueField(ev, K_CG_EVENT_SOURCE_USER_DATA, SYNTHETIC_EVENT_TAG);
    if let Some(f) = flags {
        CGEventSetFlags(ev, f);
    }
    CGEventPost(K_CG_HID_EVENT_TAP, ev);
    CFRelease(ev);
    Ok(())
}

pub fn send_cmd_v() -> Result<(), String> {
    unsafe {
        post_tagged_key(K_VK_ANSI_V, true, Some(K_CG_EVENT_FLAG_MASK_COMMAND))?;
        post_tagged_key(K_VK_ANSI_V, false, Some(K_CG_EVENT_FLAG_MASK_COMMAND))?;
    }
    Ok(())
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

    unsafe {
        let src = CGEventSourceCreate(K_CG_EVENT_SOURCE_STATE_HID_SYSTEM);
        for unit in utf16 {
            let down = CGEventCreateKeyboardEvent(src, 0, true);
            let up = CGEventCreateKeyboardEvent(src, 0, false);
            if down.is_null() || up.is_null() {
                if !down.is_null() {
                    CFRelease(down);
                }
                if !up.is_null() {
                    CFRelease(up);
                }
                if !src.is_null() {
                    CFRelease(src);
                }
                return Err("CGEventCreateKeyboardEvent failed for Unicode input".to_string());
            }
            CGEventSetIntegerValueField(down, K_CG_EVENT_SOURCE_USER_DATA, SYNTHETIC_EVENT_TAG);
            CGEventSetIntegerValueField(up, K_CG_EVENT_SOURCE_USER_DATA, SYNTHETIC_EVENT_TAG);
            CGEventKeyboardSetUnicodeString(down, 1, &unit);
            CGEventKeyboardSetUnicodeString(up, 1, &unit);
            CGEventPost(K_CG_HID_EVENT_TAP, down);
            CGEventPost(K_CG_HID_EVENT_TAP, up);
            CFRelease(down);
            CFRelease(up);
            if per_char_delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(per_char_delay_ms));
            }
        }
        if !src.is_null() {
            CFRelease(src);
        }
    }
    Ok(())
}

pub fn send_backspaces(count: usize) -> Result<(), String> {
    for _ in 0..count {
        unsafe {
            post_tagged_key(K_VK_DELETE, true, None)?;
            post_tagged_key(K_VK_DELETE, false, None)?;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

pub fn select_left_chars(count: usize) -> Result<(), String> {
    for _ in 0..count {
        unsafe {
            post_tagged_key(K_VK_LEFT_ARROW, true, Some(K_CG_EVENT_FLAG_MASK_SHIFT))?;
            post_tagged_key(K_VK_LEFT_ARROW, false, Some(K_CG_EVENT_FLAG_MASK_SHIFT))?;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

pub fn key_name_to_mac_keycode(name: &str) -> Option<u16> {
    match name.trim() {
        "RightAlt" | "AltRight" => Some(0x3D),
        "LeftAlt" | "AltLeft" => Some(0x3A),
        "RightCtrl" | "ControlRight" => Some(0x3E),
        "LeftCtrl" | "ControlLeft" => Some(0x3B),
        "RightShift" | "ShiftRight" => Some(0x3C),
        "LeftShift" | "ShiftLeft" => Some(0x38),
        "LeftWin" | "MetaLeft" => Some(0x37),
        "RightWin" | "MetaRight" => Some(0x36),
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

pub fn mac_keycode_to_key_name(keycode: u16) -> Option<String> {
    let name = match keycode {
        0x3D => "RightAlt",
        0x3A => "LeftAlt",
        0x3E => "RightCtrl",
        0x3B => "LeftCtrl",
        0x3C => "RightShift",
        0x38 => "LeftShift",
        0x37 => "LeftWin",
        0x36 => "RightWin",
        0x35 => "Escape",
        0x39 => "CapsLock",
        0x31 => "Space",
        0x30 => "Tab",
        0x32 => "Backquote",
        0x1B => "Minus",
        0x18 => "Equal",
        0x21 => "BracketLeft",
        0x1E => "BracketRight",
        0x2A => "Backslash",
        0x29 => "Semicolon",
        0x27 => "Quote",
        0x2B => "Comma",
        0x2F => "Period",
        0x2C => "Slash",
        0x72 => "Insert",
        0x75 => "Delete",
        0x73 => "Home",
        0x77 => "End",
        0x74 => "PageUp",
        0x79 => "PageDown",
        0x7A => "F1",
        0x78 => "F2",
        0x63 => "F3",
        0x76 => "F4",
        0x60 => "F5",
        0x61 => "F6",
        0x62 => "F7",
        0x64 => "F8",
        0x65 => "F9",
        0x6D => "F10",
        0x67 => "F11",
        0x6F => "F12",
        0x00 => "KeyA",
        0x0B => "KeyB",
        0x08 => "KeyC",
        0x02 => "KeyD",
        0x0E => "KeyE",
        0x03 => "KeyF",
        0x05 => "KeyG",
        0x04 => "KeyH",
        0x22 => "KeyI",
        0x26 => "KeyJ",
        0x28 => "KeyK",
        0x25 => "KeyL",
        0x2E => "KeyM",
        0x2D => "KeyN",
        0x1F => "KeyO",
        0x23 => "KeyP",
        0x0C => "KeyQ",
        0x0F => "KeyR",
        0x01 => "KeyS",
        0x11 => "KeyT",
        0x20 => "KeyU",
        0x09 => "KeyV",
        0x0D => "KeyW",
        0x07 => "KeyX",
        0x10 => "KeyY",
        0x06 => "KeyZ",
        0x1D => "Digit0",
        0x12 => "Digit1",
        0x13 => "Digit2",
        0x14 => "Digit3",
        0x15 => "Digit4",
        0x17 => "Digit5",
        0x16 => "Digit6",
        0x1A => "Digit7",
        0x1C => "Digit8",
        0x19 => "Digit9",
        0x7B => "ArrowLeft",
        0x7C => "ArrowRight",
        0x7D => "ArrowDown",
        0x7E => "ArrowUp",
        0x52 => "Numpad0",
        0x53 => "Numpad1",
        0x54 => "Numpad2",
        0x55 => "Numpad3",
        0x56 => "Numpad4",
        0x57 => "Numpad5",
        0x58 => "Numpad6",
        0x59 => "Numpad7",
        0x5B => "Numpad8",
        0x5C => "Numpad9",
        _ => return None,
    };
    Some(name.to_string())
}

fn modifier_flag_mask(modifier: &str) -> u64 {
    match modifier {
        "Alt" => K_CG_EVENT_FLAG_MASK_ALTERNATE,
        "Ctrl" => K_CG_EVENT_FLAG_MASK_CONTROL,
        "Shift" => K_CG_EVENT_FLAG_MASK_SHIFT,
        "Win" | "Super" => K_CG_EVENT_FLAG_MASK_COMMAND,
        _ => 0,
    }
}

fn modifier_keycode_is_down(keycode: u16, flags: u64) -> Option<bool> {
    match keycode {
        0x3D => Some((flags & NX_DEVICE_R_ALT) != 0 || (flags & K_CG_EVENT_FLAG_MASK_ALTERNATE) != 0),
        0x3A => Some((flags & NX_DEVICE_L_ALT) != 0 || (flags & K_CG_EVENT_FLAG_MASK_ALTERNATE) != 0),
        0x3E => Some((flags & NX_DEVICE_R_CTL) != 0 || (flags & K_CG_EVENT_FLAG_MASK_CONTROL) != 0),
        0x3B => Some((flags & NX_DEVICE_L_CTL) != 0 || (flags & K_CG_EVENT_FLAG_MASK_CONTROL) != 0),
        0x3C => Some((flags & NX_DEVICE_R_SHIFT) != 0 || (flags & K_CG_EVENT_FLAG_MASK_SHIFT) != 0),
        0x38 => Some((flags & NX_DEVICE_L_SHIFT) != 0 || (flags & K_CG_EVENT_FLAG_MASK_SHIFT) != 0),
        0x37 => Some((flags & NX_DEVICE_L_CMD) != 0 || (flags & K_CG_EVENT_FLAG_MASK_COMMAND) != 0),
        0x36 => Some((flags & NX_DEVICE_R_CMD) != 0 || (flags & K_CG_EVENT_FLAG_MASK_COMMAND) != 0),
        0x39 => Some((flags & K_CG_EVENT_FLAG_MASK_ALPHA_SHIFT) != 0),
        _ => None,
    }
}

fn is_modifier_keycode(keycode: u16) -> bool {
    matches!(
        keycode,
        0x36 | 0x37 | 0x38 | 0x39 | 0x3A | 0x3B | 0x3C | 0x3D | 0x3E
    )
}

fn matches_binding(keycode: u16, flags: u64, binding: &HotkeyBinding) -> bool {
    if binding.key.trim().is_empty() {
        return false;
    }
    let Some(target) = key_name_to_mac_keycode(&binding.key) else {
        return false;
    };
    if keycode != target {
        return false;
    }
    binding.modifiers.iter().all(|m| {
        let mask = modifier_flag_mask(m.as_str());
        mask != 0 && (flags & mask) != 0
    })
}

struct HookSharedState {
    config: Arc<RwLock<HotkeyRuntimeConfig>>,
    capture_mode: Arc<AtomicBool>,
    capture_state: Mutex<HotkeyCaptureState>,
    suppress_keycode_until_up: AtomicU32,
    toggle_active: Arc<AtomicBool>,
    event_tx: mpsc::Sender<HotkeyAction>,
    hold_held: AtomicBool,
    toggle_key_held: AtomicBool,
    review_held: AtomicBool,
    meeting_offline_held: AtomicBool,
    meeting_online_held: AtomicBool,
    tap_port: AtomicPtr<c_void>,
}

static HOOK_STATE: OnceLock<HookSharedState> = OnceLock::new();
static HOTKEY_HOOK_ACTIVE: AtomicBool = AtomicBool::new(false);
static HOTKEY_HOOK_MODE: AtomicU8 = AtomicU8::new(0);
#[allow(dead_code)]
static HOTKEY_HOOK_LISTEN_ONLY: AtomicBool = AtomicBool::new(false);

pub fn reset_hotkey_capture_state() {
    if let Some(shared) = HOOK_STATE.get() {
        if let Ok(mut st) = shared.capture_state.lock() {
            st.reset();
        }
        shared.suppress_keycode_until_up.store(0, Ordering::SeqCst);
        shared.hold_held.store(false, Ordering::SeqCst);
        shared.toggle_key_held.store(false, Ordering::SeqCst);
    }
}

unsafe extern "C" fn cg_event_callback(
    _proxy: *mut c_void,
    event_type: u32,
    event: *mut c_void,
    _user_info: *mut c_void,
) -> *mut c_void {
    let Some(shared) = HOOK_STATE.get() else {
        return event;
    };

    if event_type == K_CG_EVENT_TAP_DISABLED_BY_TIMEOUT
        || event_type == K_CG_EVENT_TAP_DISABLED_BY_USER_INPUT
    {
        let tap = shared.tap_port.load(Ordering::Relaxed);
        if !tap.is_null() {
            CGEventTapEnable(tap, true);
        }
        return event;
    }

    if CGEventGetIntegerValueField(event, K_CG_EVENT_SOURCE_USER_DATA) == SYNTHETIC_EVENT_TAG {
        return event;
    }

    let keycode = CGEventGetIntegerValueField(event, K_CG_KEYBOARD_EVENT_KEYCODE) as u16;
    let flags = CGEventGetFlags(event);

    let (is_down, is_up) = match event_type {
        K_CG_EVENT_KEY_DOWN => (true, false),
        K_CG_EVENT_KEY_UP => (false, true),
        K_CG_EVENT_FLAGS_CHANGED => match modifier_keycode_is_down(keycode, flags) {
            Some(true) => (true, false),
            Some(false) => (false, true),
            None => return event,
        },
        _ => return event,
    };

    if shared.capture_mode.load(Ordering::Relaxed) {
        if let Some(key_name) = mac_keycode_to_key_name(keycode) {
            if let Ok(mut st) = shared.capture_state.try_lock() {
                match st.on_key_event(&key_name, is_down) {
                    CaptureOutcome::Captured(binding) => {
                        shared.capture_mode.store(false, Ordering::SeqCst);
                        if !is_modifier_keycode(keycode) {
                            shared
                                .suppress_keycode_until_up
                                .store(keycode as u32 + 1, Ordering::SeqCst);
                        }
                        let _ = shared.event_tx.send(HotkeyAction::Captured(binding));
                    }
                    CaptureOutcome::Cancelled => {
                        shared.capture_mode.store(false, Ordering::SeqCst);
                        shared
                            .suppress_keycode_until_up
                            .store(keycode as u32 + 1, Ordering::SeqCst);
                        let _ = shared.event_tx.send(HotkeyAction::CaptureCancelled);
                    }
                    CaptureOutcome::Preview(mods) => {
                        let _ = shared.event_tx.send(HotkeyAction::CapturePreview(mods));
                    }
                    CaptureOutcome::None => {}
                }
            }
        }
        if is_modifier_keycode(keycode) {
            return event;
        }
        return ptr::null_mut();
    }

    let suppressed = shared.suppress_keycode_until_up.load(Ordering::Relaxed);
    if suppressed != 0 && suppressed == (keycode as u32 + 1) {
        if is_down {
            return ptr::null_mut();
        }
        if is_up {
            shared.suppress_keycode_until_up.store(0, Ordering::SeqCst);
            if !is_modifier_keycode(keycode) {
                return ptr::null_mut();
            }
        }
    }

    let Ok(cfg) = shared.config.try_read() else {
        return event;
    };

    if is_up {
        if let Some(ref tb) = cfg.toggle_binding {
            if key_name_to_mac_keycode(&tb.key) == Some(keycode) {
                shared.toggle_key_held.store(false, Ordering::SeqCst);
            }
        }
        if let Some(ref rb) = cfg.review_binding {
            if key_name_to_mac_keycode(&rb.key) == Some(keycode) {
                shared.review_held.store(false, Ordering::SeqCst);
            }
        }
        if let Some(ref mo) = cfg.meeting_offline_binding {
            if key_name_to_mac_keycode(&mo.key) == Some(keycode) {
                shared.meeting_offline_held.store(false, Ordering::SeqCst);
            }
        }
        if let Some(ref mon) = cfg.meeting_online_binding {
            if key_name_to_mac_keycode(&mon.key) == Some(keycode) {
                shared.meeting_online_held.store(false, Ordering::SeqCst);
            }
        }
    }

    if shared.hold_held.load(Ordering::Relaxed) {
        if is_down && keycode == K_VK_ESCAPE {
            shared.hold_held.store(false, Ordering::SeqCst);
            let _ = shared.event_tx.send(HotkeyAction::CancelListening);
            return ptr::null_mut();
        }

        if let Some(ref hold_hk) = cfg.hold_binding {
            let trigger_match = key_name_to_mac_keycode(&hold_hk.key) == Some(keycode);
            let mod_released = hold_hk.modifiers.iter().any(|m| {
                let mask = modifier_flag_mask(m.as_str());
                mask != 0 && (flags & mask) == 0
            });

            if (is_up && trigger_match) || mod_released {
                shared.hold_held.store(false, Ordering::SeqCst);
                let _ = shared.event_tx.send(HotkeyAction::HoldUp);
                if trigger_match && !is_modifier_keycode(keycode) {
                    return ptr::null_mut();
                }
                return event;
            }

            if is_down && trigger_match && !is_modifier_keycode(keycode) {
                return ptr::null_mut();
            }
        } else {
            shared.hold_held.store(false, Ordering::SeqCst);
        }
    }

    if shared.toggle_active.load(Ordering::Relaxed) {
        if is_down && keycode == K_VK_RETURN {
            let _ = shared.event_tx.send(HotkeyAction::ToggleConfirmEnd);
            return ptr::null_mut();
        }
        if is_down && keycode == K_VK_ESCAPE {
            let _ = shared.event_tx.send(HotkeyAction::CancelListening);
            return ptr::null_mut();
        }
        if is_down {
            if let Some(ref toggle_hk) = cfg.toggle_binding {
                if matches_binding(keycode, flags, toggle_hk) {
                    if !shared.toggle_key_held.swap(true, Ordering::SeqCst) {
                        let _ = shared.event_tx.send(HotkeyAction::ToggleTrigger);
                    }
                    return ptr::null_mut();
                }
            }
        }
    }

    if !cfg.global_enabled {
        return event;
    }

    if cfg.toggle_enabled && is_down {
        if let Some(ref toggle_hk) = cfg.toggle_binding {
            if matches_binding(keycode, flags, toggle_hk) {
                if !shared.toggle_key_held.swap(true, Ordering::SeqCst) {
                    let _ = shared.event_tx.send(HotkeyAction::ToggleTrigger);
                }
                if !is_modifier_keycode(keycode) {
                    return ptr::null_mut();
                }
                return event;
            }
        }
    }

    if cfg.hold_enabled && is_down {
        if let Some(ref hold_hk) = cfg.hold_binding {
            if matches_binding(keycode, flags, hold_hk) {
                if !shared.hold_held.swap(true, Ordering::SeqCst) {
                    let _ = shared.event_tx.send(HotkeyAction::HoldDown);
                }
                if !is_modifier_keycode(keycode) {
                    return ptr::null_mut();
                }
                return event;
            }
        }
    }

    if is_down {
        if let Some(ref review_hk) = cfg.review_binding {
            if matches_binding(keycode, flags, review_hk) {
                if !shared.review_held.swap(true, Ordering::SeqCst) {
                    let _ = shared.event_tx.send(HotkeyAction::ReviewToggle);
                }
                if !is_modifier_keycode(keycode) {
                    return ptr::null_mut();
                }
            }
        }
    }

    if cfg.meeting_enabled && is_down {
        if let Some(ref mo) = cfg.meeting_offline_binding {
            if matches_binding(keycode, flags, mo) {
                if !shared.meeting_offline_held.swap(true, Ordering::SeqCst) {
                    let _ = shared.event_tx.send(HotkeyAction::MeetingOfflineToggle);
                }
                if !is_modifier_keycode(keycode) {
                    return ptr::null_mut();
                }
            }
        }
        if let Some(ref mon) = cfg.meeting_online_binding {
            if matches_binding(keycode, flags, mon) {
                if !shared.meeting_online_held.swap(true, Ordering::SeqCst) {
                    let _ = shared.event_tx.send(HotkeyAction::MeetingOnlineToggle);
                }
                if !is_modifier_keycode(keycode) {
                    return ptr::null_mut();
                }
            }
        }
    }

    event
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
        suppress_keycode_until_up: AtomicU32::new(0),
        toggle_active,
        event_tx,
        hold_held: AtomicBool::new(false),
        toggle_key_held: AtomicBool::new(false),
        review_held: AtomicBool::new(false),
        meeting_offline_held: AtomicBool::new(false),
        meeting_online_held: AtomicBool::new(false),
        tap_port: AtomicPtr::new(ptr::null_mut()),
    });

    std::thread::spawn(|| unsafe {
        let mask = (1_u64 << K_CG_EVENT_KEY_DOWN)
            | (1_u64 << K_CG_EVENT_KEY_UP)
            | (1_u64 << K_CG_EVENT_FLAGS_CHANGED);
        let mut warned_missing_perm = false;

        loop {
            let candidates = [
                (K_CG_SESSION_EVENT_TAP, K_CG_EVENT_TAP_OPTION_DEFAULT, 1_u8, false),
                (K_CG_HID_EVENT_TAP, K_CG_EVENT_TAP_OPTION_DEFAULT, 2_u8, false),
                (K_CG_SESSION_EVENT_TAP, K_CG_EVENT_TAP_OPTION_LISTEN_ONLY, 3_u8, true),
                (K_CG_HID_EVENT_TAP, K_CG_EVENT_TAP_OPTION_LISTEN_ONLY, 4_u8, true),
            ];
            let mut tap: *mut c_void = ptr::null_mut();
            let mut hook_mode = 0_u8;
            let mut is_listen_only = false;
            for (tap_loc, opt, mode_code, listen_only) in candidates {
                let candidate = CGEventTapCreate(
                    tap_loc,
                    K_CG_HEAD_INSERT_EVENT_TAP,
                    opt,
                    mask,
                    cg_event_callback,
                    ptr::null_mut(),
                );
                if !candidate.is_null() {
                    tap = candidate;
                    hook_mode = mode_code;
                    is_listen_only = listen_only;
                    break;
                }
            }

            if tap.is_null() {
                HOTKEY_HOOK_ACTIVE.store(false, Ordering::SeqCst);
                HOTKEY_HOOK_MODE.store(0, Ordering::SeqCst);
                HOTKEY_HOOK_LISTEN_ONLY.store(false, Ordering::SeqCst);
                if !warned_missing_perm {
                    warned_missing_perm = true;
                    eprintln!("warning: CGEventTapCreate failed; waiting for Accessibility / Input Monitoring permission and retrying every 2s.");
                }
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }

            warned_missing_perm = false;
            if let Some(shared) = HOOK_STATE.get() {
                shared.tap_port.store(tap, Ordering::SeqCst);
            }
            let source = CFMachPortCreateRunLoopSource(ptr::null_mut(), tap, 0);
            if source.is_null() {
                HOTKEY_HOOK_MODE.store(0, Ordering::SeqCst);
                if let Some(shared) = HOOK_STATE.get() {
                    shared.tap_port.store(ptr::null_mut(), Ordering::SeqCst);
                }
                CFRelease(tap);
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }

            let run_loop = CFRunLoopGetCurrent();
            CFRunLoopAddSource(run_loop, source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            HOTKEY_HOOK_ACTIVE.store(true, Ordering::SeqCst);
            HOTKEY_HOOK_MODE.store(hook_mode, Ordering::SeqCst);
            HOTKEY_HOOK_LISTEN_ONLY.store(is_listen_only, Ordering::SeqCst);

            let stop_watcher = Arc::new(AtomicBool::new(false));
            let watcher_handle = if is_listen_only {
                let stop_flag = Arc::clone(&stop_watcher);
                let rl_addr = run_loop as usize;
                Some(std::thread::spawn(move || {
                    while !stop_flag.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_secs(2));
                        if stop_flag.load(Ordering::Relaxed) {
                            break;
                        }
                        unsafe {
                            if AXIsProcessTrusted() != 0 {
                                CFRunLoopStop(rl_addr as *mut c_void);
                                break;
                            }
                        }
                    }
                }))
            } else {
                None
            };

            CFRunLoopRun();

            stop_watcher.store(true, Ordering::SeqCst);
            if let Some(handle) = watcher_handle {
                let _ = handle.join();
            }
            HOTKEY_HOOK_ACTIVE.store(false, Ordering::SeqCst);
            HOTKEY_HOOK_MODE.store(0, Ordering::SeqCst);
            HOTKEY_HOOK_LISTEN_ONLY.store(false, Ordering::SeqCst);
            if let Some(shared) = HOOK_STATE.get() {
                shared.tap_port.store(ptr::null_mut(), Ordering::SeqCst);
            }
            CFRelease(source);
            CFRelease(tap);
            std::thread::sleep(Duration::from_millis(250));
        }
    });
}

pub fn detect_system_language() -> &'static str {
    if let Ok(output) = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
    {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            for line in stdout.lines() {
                let cleaned = line
                    .trim()
                    .trim_matches(|c: char| matches!(c, '(' | ')' | ',' | '"' | '\''))
                    .trim()
                    .to_ascii_lowercase();
                if cleaned.is_empty() {
                    continue;
                }
                if cleaned.starts_with("zh") {
                    return "zh";
                }
                return "en";
            }
        }
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avfoundation_microphone_status_probe_succeeds() {
        assert!(matches!(
            microphone_permission_status(),
            "not_determined" | "restricted" | "denied" | "authorized" | "unknown"
        ));
    }
}
