pub mod asr;
mod audio;
mod bootstrap;
mod cloud_usage;
mod commands;
pub mod correction;
pub mod domain;
mod extensions;
pub mod fact_guard;
mod history_projects;
mod hotwords;
pub mod infra;
mod installer;
pub mod llm;
pub mod llm_server;
pub mod meeting;
pub mod personal_memory;
pub mod pipeline;
mod platform;
pub mod qwen3_asr_server;
mod secrets;
mod services;
mod storage;
mod vault;
mod whisper_server;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let Some(startup) = bootstrap::preflight_startup() else {
        return;
    };

    let builder = tauri::Builder::default();

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let builder = bootstrap::attach_linux_shortcuts(builder);

    let app = builder
        .setup(move |app| bootstrap::setup_app(app, startup))
        .invoke_handler(tauri::generate_handler![
            commands::system::mark_ui_ready,
            commands::system::report_frontend_error,
            commands::system::get_recent_startup_log,
            commands::system::get_snapshot,
            commands::system::set_mode,
            commands::system::update_config,
            commands::system::clear_cloud_api_key,
            commands::system::hide_main_window,
            commands::system::minimize_main_window,
            commands::system::toggle_maximize_main_window,
            commands::system::set_hotkey_capture_mode,
            commands::history::get_today_log,
            commands::dictation::clear_context,
            commands::dictation::list_audio_devices,
            commands::dictation::start_listening,
            commands::dictation::stop_listening,
            commands::dictation::toggle_manual_listening,
            commands::dictation::cancel_listening,
            commands::dictation::append_draft_segment,
            commands::dictation::polish_raw_text,
            commands::dictation::paste_to_active_window,
            commands::engine::check_llm_health,
            commands::engine::detect_cloud_api_config,
            commands::engine::test_cloud_api_connection,
            commands::engine::get_cloud_usage_summary,
            commands::engine::reset_cloud_usage,
            commands::engine::set_cloud_usage_rates,
            commands::system::get_default_system_prompts,
            commands::system::open_external_url,
            commands::engine::check_asr_status,
            commands::engine::check_whisper_status,
            commands::engine::start_whisper_server,
            commands::engine::stop_whisper_server,
            commands::installer::install_whisper_turbo,
            commands::installer::cancel_whisper_install,
            commands::installer::install_qwen3_asr,
            commands::installer::cancel_qwen3_asr_install,
            commands::engine::start_llm_server,
            commands::engine::stop_llm_server,
            commands::engine::reload_asr_engine,
            services::supervisor::test_omni_asr_connection,
            commands::system::toggle_overlay,
            commands::system::hide_overlay,
            commands::system::import_glossary_text,
            commands::system::export_glossary_markdown,
            commands::system::refresh_weather_cache,
            commands::installer::detect_system_hardware,
            commands::installer::check_system_audio_status,
            commands::installer::install_virtual_audio_driver,
            commands::installer::start_setup_install,
            commands::installer::cancel_setup_install,
            commands::system::check_macos_permissions,
            commands::system::open_macos_privacy_settings,
            commands::system::get_system_language,
            commands::meeting::start_meeting,
            commands::meeting::stop_meeting,
            commands::meeting::toggle_pause_meeting,
            commands::meeting::get_meeting_state,
            commands::meeting::list_meeting_records,
            commands::meeting::load_meeting_record,
            commands::meeting::rename_meeting_speaker,
            commands::meeting::resummarize_meeting,
            commands::meeting::delete_meeting_record,
            commands::vault::get_vault_status,
            commands::vault::setup_vault_pin,
            commands::vault::unlock_vault,
            commands::vault::lock_vault,
            commands::vault::change_vault_pin,
            commands::vault::reset_vault_and_wipe,
            commands::history::get_history_timeline,
            commands::history::get_day_review_detail,
            commands::history::summarize_history_day_now,
            commands::history::export_day_log_markdown,
            commands::history::get_history_worker_status,
            commands::history::edit_history_entry_and_learn,
            commands::memory::get_personal_memory,
            commands::memory::analyze_history_for_memory,
            commands::memory::update_memory_rule_status,
            commands::memory::upsert_memory_correction_rule,
            commands::memory::update_discovered_term_status,
            commands::memory::upsert_app_style_profile,
            commands::memory::delete_app_style_profile,
            commands::memory::upsert_project_memory,
            commands::memory::delete_project_memory,
            commands::memory::set_active_focus_project,
            commands::memory::update_personal_style_profile,
            commands::memory::clear_personal_memory,
            commands::system::get_hl_pack_status,
            commands::system::inspect_hl_pack_u14,
            commands::system::apply_personal_hl_pack,
            commands::system::clear_personal_hl_pack,
            commands::system::export_active_hl_pack_u14,
        ])
        .build(tauri::generate_context!())
        .expect("error while building ShionType");

    app.run(bootstrap::on_run_event);
}
