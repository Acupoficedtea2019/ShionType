#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
fn enable_per_monitor_v2_dpi() {
    #[link(name = "user32")]
    extern "system" {
        fn SetProcessDpiAwarenessContext(value: isize) -> i32;
    }
    // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 = -4
    unsafe {
        let _ = SetProcessDpiAwarenessContext(-4isize);
    }
}

#[cfg(target_os = "windows")]
fn configure_windows_webview2_env() {
    let software_webview = std::env::args().any(|arg| arg.trim() == "--software-webview");

    if std::env::var_os("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").is_none() {
        let args = if software_webview {
            "--no-proxy-server --disable-gpu --disable-gpu-compositing --disable-gpu-shader-disk-cache"
        } else {
            "--no-proxy-server --disable-gpu-shader-disk-cache"
        };
        std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", args);
    }

    if software_webview && std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let safe_dir = std::path::PathBuf::from(local)
                .join("com.shiontype.desktop")
                .join("EBWebView_safe");
            let _ = std::fs::create_dir_all(&safe_dir);
            std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", safe_dir);
        }
    }
}

fn main() {
    #[cfg(target_os = "windows")]
    enable_per_monitor_v2_dpi();

    #[cfg(target_os = "windows")]
    configure_windows_webview2_env();

    shion_type_lib::run()
}
