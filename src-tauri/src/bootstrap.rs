use crate::domain::{AppConfig, TriggerMode};
use crate::services::bus::{self, AppEventBus, TrayMenuHandles};
use crate::services::history_worker;
use crate::services::supervisor::EngineSupervisor;
use crate::services::vault_repo::VaultRepositoryService;
use crate::services::AppState;
use crate::{installer, platform, storage};
#[cfg(any(target_os = "windows", target_os = "macos"))]
use crate::platform::HotkeyAction;
use std::path::PathBuf;
#[cfg(target_os = "windows")]
use std::sync::atomic::Ordering;
#[cfg(any(target_os = "windows", target_os = "macos"))]
use std::sync::mpsc;
#[cfg(target_os = "windows")]
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent};
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupTrigger {
    Hold,
    Toggle,
    Review,
    MeetingOffline,
    MeetingOnline,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupArgs {
    pub hotkey_daemon: bool,
    pub background: bool,
    pub software_webview: bool,
    pub initial_trigger: Option<StartupTrigger>,
}

impl StartupArgs {
    pub fn parse<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut parsed = Self::default();
        for arg in args {
            let s = arg.as_ref().trim();
            match s {
                "--hotkey-daemon" => parsed.hotkey_daemon = true,
                "--background" | "--autostart" => parsed.background = true,
                "--software-webview" => parsed.software_webview = true,
                _ if s.starts_with("--trigger=") => {
                    let val = s.trim_start_matches("--trigger=").trim().to_ascii_lowercase();
                    parsed.initial_trigger = match val.as_str() {
                        "hold" => Some(StartupTrigger::Hold),
                        "toggle" => Some(StartupTrigger::Toggle),
                        "review" => Some(StartupTrigger::Review),
                        "meeting_offline" => Some(StartupTrigger::MeetingOffline),
                        "meeting_online" => Some(StartupTrigger::MeetingOnline),
                        _ => parsed.initial_trigger,
                    };
                }
                _ => {}
            }
        }
        parsed
    }
}

pub fn preflight_startup() -> Option<StartupArgs> {
    let startup = StartupArgs::parse(std::env::args().skip(1));
    if startup.hotkey_daemon {
        platform::run_hotkey_wake_daemon();
        return None;
    }

    let focus_existing = !startup.background && startup.initial_trigger.is_none();
    let mut acquired = platform::ensure_single_instance_or_activate_existing(focus_existing);
    if !acquired && startup.software_webview {
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(150));
            if platform::ensure_single_instance_or_activate_existing(focus_existing) {
                acquired = true;
                break;
            }
        }
    }
    if !acquired {
        return None;
    }
    Some(startup)
}

pub fn compute_adaptive_main_window_size(logical_w: f64, logical_h: f64) -> (f64, f64) {
    let (base_w, base_h): (f64, f64) = if logical_w >= 2000.0 && logical_h >= 1100.0 {
        (1120.0, 760.0)
    } else if logical_w >= 1600.0 && logical_h >= 900.0 {
        (1060.0, 720.0)
    } else {
        (980.0, 660.0)
    };
    let max_w = (logical_w * 0.90).floor().max(860.0);
    let max_h = (logical_h * 0.86).floor().max(580.0);
    (base_w.min(max_w), base_h.min(max_h))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
pub fn attach_linux_shortcuts(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    builder.plugin(
        tauri_plugin_global_shortcut::Builder::new()
            .with_handler(|app, shortcut, event| {
                if event.state() != ShortcutState::Pressed {
                    return;
                }
                let quick_sc = Shortcut::new(Some(Modifiers::ALT), Code::Space);
                let review_sc =
                    Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::Space);
                let state = app.state::<AppState>();
                if shortcut == &quick_sc {
                    state.dictation.dispatch_quick_hotkey_toggle(app);
                } else if shortcut == &review_sc {
                    state.dictation.dispatch_review_hotkey(app);
                }
            })
            .build(),
    )
}

pub fn setup_app(
    app: &mut tauri::App,
    startup: StartupArgs,
) -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = app
        .path()
        .app_data_dir()
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    let logs_dir = storage::resolve_logs_dir(&data_dir);
    let meetings_dir = storage::resolve_meetings_dir(&data_dir);
    let today_log_path = storage::today_log_file_path(&logs_dir)
        .to_string_lossy()
        .to_string();
    let config = storage::load_config(&data_dir);
    let setup_required = !installer::are_configured_assets_ready(&config);
    let warmup_cfg = config.clone();
    let startup_ui_lang = platform::resolve_ui_language(&config.ui_language);

    let state = AppState::new(
        config,
        data_dir.clone(),
        logs_dir,
        meetings_dir,
        today_log_path,
        setup_required,
    );
    crate::cloud_usage::init_cloud_usage_store(data_dir.clone());
    let hl_pack_status = crate::correction::unicode_pack::init_runtime_packs(&data_dir);
    if let Some(warn) = hl_pack_status.last_warning.as_deref() {
        state
            .bus
            .append_diag(&format!("hl_pack_warning: {warn}"));
    }
    state.repo.hydrate_memories_if_unsealed();
    state.repo.spawn_boot_meeting_migration();

    let (hk_cfg_arc, capture_arc) = state.bus.hotkey_handles();
    let toggle_active_arc = state.dictation.toggle_active_flag();
    #[cfg(target_os = "windows")]
    let ui_ready_arc = state.bus.ui_ready_flag();
    app.manage(state);
    app.state::<AppState>()
        .dictation
        .init_coordinator(app.handle().clone());

    let mut main_shown_at_boot = false;
    if let Some(main_win) = app.get_webview_window("main") {
        let win_for_close = main_win.clone();
        let app_for_close = app.handle().clone();
        main_win.on_window_event(move |event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let st = app_for_close.state::<AppState>();
                st.bus.set_hotkey_capture_mode(false);
                let _ = st
                    .repo
                    .lock_vault_and_clear_sensitive_runtime(&app_for_close, &st.bus, false);
                let _ = win_for_close.hide();
            }
        });
        let should_show_main = setup_required
            || startup.software_webview
            || (!startup.background
                && !matches!(
                    startup.initial_trigger,
                    Some(StartupTrigger::Hold | StartupTrigger::Toggle)
                ));
        main_shown_at_boot = should_show_main;
        if let Some(mon) = main_win
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| main_win.primary_monitor().ok().flatten())
        {
            let scale = mon.scale_factor().max(0.5);
            let logical_w = mon.size().width as f64 / scale;
            let logical_h = mon.size().height as f64 / scale;
            let (target_w, target_h) = compute_adaptive_main_window_size(logical_w, logical_h);
            let _ = main_win.set_resizable(true);
            let _ = main_win.set_size(tauri::LogicalSize::new(target_w, target_h));
            let _ = main_win.set_resizable(false);
            let _ = main_win.set_maximizable(false);
            let _ = main_win.center();
        }
        if should_show_main {
            let _ = main_win.show();
            let _ = main_win.set_focus();
        }
    }

    bus::append_startup_diag(
        &data_dir,
        &format!(
            "setup start: version={} setup_required={setup_required} software_webview={} should_show_main={main_shown_at_boot}",
            env!("CARGO_PKG_VERSION"),
            startup.software_webview
        ),
    );

    #[cfg(target_os = "windows")]
    if main_shown_at_boot && !startup.software_webview {
        let watchdog_app = app.handle().clone();
        let watchdog_ui_ready = Arc::clone(&ui_ready_arc);
        let watchdog_dir = data_dir.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(6));
            if !watchdog_ui_ready.load(Ordering::SeqCst) {
                bus::append_startup_diag(
                    &watchdog_dir,
                    "WebView2 UI did not signal ready within 6s; relaunching with --software-webview",
                );
                let st = watchdog_app.state::<AppState>();
                st.meeting.shutdown_recorder();
                st.engines.shutdown_all();
                if let Ok(exe) = std::env::current_exe() {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    let _ = std::process::Command::new(exe)
                        .arg("--software-webview")
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn();
                }
                watchdog_app.exit(0);
            }
        });
    }

    if let Some(overlay) = app.get_webview_window("overlay") {
        if let Err(err) = platform::configure_overlay_window(&overlay) {
            eprintln!("overlay window setup warning: {err}");
        }
    }

    setup_tray(app, startup_ui_lang)?;
    start_hotkey_listeners(app, hk_cfg_arc, capture_arc, toggle_active_arc);

    let sync_auto_start = warmup_cfg.auto_start_on_login;
    let sync_wake_daemon = warmup_cfg.hotkey_wake_daemon_enabled;
    std::thread::spawn(move || {
        platform::sync_startup_and_wake_daemon(sync_auto_start, sync_wake_daemon);
    });

    if !setup_required {
        if let Some(trigger) = startup.initial_trigger {
            spawn_initial_trigger(app.handle().clone(), warmup_cfg.clone(), trigger);
        }
        EngineSupervisor::spawn_boot_warmup(app.handle().clone(), warmup_cfg);
    }

    VaultRepositoryService::spawn_weather_worker(app.handle().clone());
    history_worker::spawn_idle_history_worker(app.handle().clone());

    Ok(())
}

fn setup_tray(app: &mut tauri::App, lang: &str) -> Result<(), Box<dyn std::error::Error>> {
    let handle = app.handle();
    let (lbl_dictation, lbl_hotkeys, lbl_overlay, lbl_main, lbl_quit) = bus::tray_labels(lang);
    let item_dictation =
        MenuItem::with_id(handle, "toggle_dictation", lbl_dictation, true, None::<&str>)?;
    let item_hotkeys =
        MenuItem::with_id(handle, "toggle_hotkeys", lbl_hotkeys, true, None::<&str>)?;
    let item_overlay =
        MenuItem::with_id(handle, "toggle_overlay", lbl_overlay, true, None::<&str>)?;
    let item_main = MenuItem::with_id(handle, "show_main", lbl_main, true, None::<&str>)?;
    let item_quit = MenuItem::with_id(handle, "quit", lbl_quit, true, None::<&str>)?;
    let tray_menu = Menu::with_items(
        handle,
        &[
            &item_dictation,
            &item_hotkeys,
            &item_overlay,
            &item_main,
            &item_quit,
        ],
    )?;
    app.manage(TrayMenuHandles {
        dictation: item_dictation,
        hotkeys: item_hotkeys,
        overlay: item_overlay,
        main: item_main,
        quit: item_quit,
    });

    let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray-color.png"))
        .ok()
        .or_else(|| app.default_window_icon().cloned());
    if let Some(icon) = tray_icon {
        let _tray = TrayIconBuilder::new()
            .icon(icon)
            .menu(&tray_menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, event| match event.id.as_ref() {
                "toggle_dictation" => {
                    app.state::<AppState>().dictation.dispatch_tray_toggle(app);
                }
                "toggle_hotkeys" => {
                    let state = app.state::<AppState>();
                    if let Ok(Some(updated_cfg)) = state.bus.write_runtime(|guard| {
                        guard.config.hotkeys_enabled = !guard.config.hotkeys_enabled;
                        let _ = storage::save_config(state.bus.data_dir(), &guard.config);
                        Some(guard.config.clone())
                    }) {
                        state.bus.sync_hotkey_config(&updated_cfg);
                    }
                    state.bus.emit_snapshot(app);
                }
                "toggle_overlay" => {
                    app.state::<AppState>().bus.toggle_overlay(app);
                }
                "show_main" => {
                    AppEventBus::show_main_window(app);
                }
                "quit" => {
                    app.exit(0);
                }
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    AppEventBus::show_main_window(tray.app_handle());
                }
            })
            .build(app)?;
    }
    Ok(())
}

fn start_hotkey_listeners(
    app: &tauri::App,
    hk_cfg_arc: std::sync::Arc<std::sync::RwLock<crate::domain::HotkeyRuntimeConfig>>,
    capture_arc: std::sync::Arc<std::sync::atomic::AtomicBool>,
    toggle_active_arc: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    {
        let (hk_tx, hk_rx) = mpsc::channel::<HotkeyAction>();
        platform::start_hotkey_hook(hk_cfg_arc, capture_arc, toggle_active_arc, hk_tx);
        let hk_app = app.handle().clone();
        std::thread::spawn(move || {
            while let Ok(action) = hk_rx.recv() {
                let ok = hk_app
                    .state::<AppState>()
                    .dictation
                    .dispatch_hotkey_action(&hk_app, action);
                platform::record_hotkey_dispatch_result(ok);
            }
        });
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (hk_cfg_arc, capture_arc, toggle_active_arc);
        let quick_sc = Shortcut::new(Some(Modifiers::ALT), Code::Space);
        let _ = app.global_shortcut().register(quick_sc);
        let review_sc = Shortcut::new(Some(Modifiers::ALT | Modifiers::SHIFT), Code::Space);
        let _ = app.global_shortcut().register(review_sc);
    }
}

fn spawn_initial_trigger(app: AppHandle, cfg: AppConfig, trigger: StartupTrigger) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(60));
        let st = app.state::<AppState>();
        match trigger {
            StartupTrigger::Hold => {
                let still_pressed = cfg
                    .quick_hotkey
                    .as_ref()
                    .is_some_and(platform::is_hotkey_binding_currently_pressed);
                if still_pressed {
                    platform::arm_hold_hotkey_latched();
                    st.dictation
                        .dispatch_startup_trigger(&app, TriggerMode::Hold, true);
                } else {
                    st.dictation
                        .dispatch_startup_trigger(&app, TriggerMode::Toggle, false);
                }
            }
            StartupTrigger::Toggle => {
                st.dictation
                    .dispatch_startup_trigger(&app, TriggerMode::Toggle, false);
            }
            StartupTrigger::Review => {
                AppEventBus::show_main_window(&app);
                st.dictation.dispatch_review_hotkey(&app);
            }
            StartupTrigger::MeetingOffline => {
                st.meeting.handle_meeting_hotkey(
                    &app,
                    crate::services::meeting_svc::MeetingHotkeyIntent::OfflineToggle,
                );
            }
            StartupTrigger::MeetingOnline => {
                st.meeting.handle_meeting_hotkey(
                    &app,
                    crate::services::meeting_svc::MeetingHotkeyIntent::OnlineToggle,
                );
            }
        }
    });
}

pub fn on_run_event(app_handle: &AppHandle, event: RunEvent) {
    if let RunEvent::Exit = event {
        let state = app_handle.state::<AppState>();
        state.meeting.shutdown_recorder();
        state.engines.shutdown_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_args_parse_handles_daemon_background_and_triggers() {
        assert_eq!(
            StartupArgs::parse(["--hotkey-daemon"]),
            StartupArgs {
                hotkey_daemon: true,
                background: false,
                software_webview: false,
                initial_trigger: None,
            }
        );
        assert_eq!(
            StartupArgs::parse(["--background", "--trigger=hold"]),
            StartupArgs {
                hotkey_daemon: false,
                background: true,
                software_webview: false,
                initial_trigger: Some(StartupTrigger::Hold),
            }
        );
        assert_eq!(
            StartupArgs::parse(["--autostart", "--trigger=meeting_online"]),
            StartupArgs {
                hotkey_daemon: false,
                background: true,
                software_webview: false,
                initial_trigger: Some(StartupTrigger::MeetingOnline),
            }
        );
        assert_eq!(
            StartupArgs::parse(["--software-webview"]),
            StartupArgs {
                hotkey_daemon: false,
                background: false,
                software_webview: true,
                initial_trigger: None,
            }
        );
        assert_eq!(
            StartupArgs::parse(["--trigger=toggle"]).initial_trigger,
            Some(StartupTrigger::Toggle)
        );
        assert_eq!(
            StartupArgs::parse(["--trigger=review"]).initial_trigger,
            Some(StartupTrigger::Review)
        );
        assert_eq!(
            StartupArgs::parse(["--trigger=meeting_offline"]).initial_trigger,
            Some(StartupTrigger::MeetingOffline)
        );
    }

    #[test]
    fn default_config_enables_autostart_and_wake_daemon() {
        let cfg = AppConfig::default();
        assert!(cfg.auto_start_on_login);
        assert!(cfg.hotkey_wake_daemon_enabled);
    }

    #[test]
    fn adaptive_main_window_size_fits_1080p_2k_4k_and_small_laptops() {
        assert_eq!(compute_adaptive_main_window_size(1280.0, 720.0), (980.0, 619.0));
        assert_eq!(compute_adaptive_main_window_size(1536.0, 864.0), (980.0, 660.0));
        assert_eq!(compute_adaptive_main_window_size(1920.0, 1080.0), (1060.0, 720.0));
        assert_eq!(compute_adaptive_main_window_size(2560.0, 1440.0), (1120.0, 760.0));
    }
}
