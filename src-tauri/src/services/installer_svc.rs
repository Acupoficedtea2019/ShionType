use super::bus::AppEventBus;
use crate::domain::{
    AsrEngineMode, DownloadMirror, EngineSource, LlmBackend, LlmTier, SystemAudioCaptureStatus,
};
use crate::whisper_server::WhisperDownloadProgress;
use crate::{asr, infra, installer, llm, secrets, storage, whisper_server};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};

pub struct AssetInstallerService {
    setup_cancel: Arc<AtomicBool>,
    setup_running: Arc<AtomicBool>,
    whisper_download_cancel: Arc<AtomicBool>,
    whisper_download_running: Arc<AtomicBool>,
    qwen3_asr_download_cancel: Arc<AtomicBool>,
    qwen3_asr_download_running: Arc<AtomicBool>,
}

impl Default for AssetInstallerService {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetInstallerService {
    pub fn new() -> Self {
        Self {
            setup_cancel: Arc::new(AtomicBool::new(false)),
            setup_running: Arc::new(AtomicBool::new(false)),
            whisper_download_cancel: Arc::new(AtomicBool::new(false)),
            whisper_download_running: Arc::new(AtomicBool::new(false)),
            qwen3_asr_download_cancel: Arc::new(AtomicBool::new(false)),
            qwen3_asr_download_running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn is_setup_running(&self) -> bool {
        self.setup_running.load(Ordering::Relaxed)
    }

    pub fn setup_cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.setup_cancel)
    }

    pub async fn detect_system_hardware(
        &self,
        bus: &AppEventBus,
    ) -> Result<installer::SystemHardwareInfo, String> {
        let current_root = bus.read_runtime(|rt| rt.config.models_root_dir.clone())?;
        tauri::async_runtime::spawn_blocking(move || installer::detect_system_hardware(&current_root))
            .await
            .map_err(|e| format!("hardware probe task failed: {e}"))
    }

    pub fn cancel_setup_install(&self) {
        self.setup_cancel.store(true, Ordering::SeqCst);
    }

    pub fn cancel_whisper_install(&self) {
        self.whisper_download_cancel.store(true, Ordering::SeqCst);
    }

    pub fn cancel_qwen3_asr_install(&self) {
        self.qwen3_asr_download_cancel.store(true, Ordering::SeqCst);
    }

    pub async fn check_system_audio_status(&self) -> SystemAudioCaptureStatus {
        tauri::async_runtime::spawn_blocking(crate::infra::audio_capture::probe_system_audio_capture)
            .await
            .unwrap_or_else(|e| SystemAudioCaptureStatus {
                ready: false,
                platform_mode: "probe_error".to_string(),
                device_name: None,
                can_auto_install: cfg!(target_os = "macos"),
                guidance: format!("系统内录状态检测失败: {e}"),
            })
    }

    pub async fn install_virtual_audio_driver(
        &self,
        app: AppHandle,
    ) -> Result<SystemAudioCaptureStatus, String> {
        let initial = self.check_system_audio_status().await;
        if initial.ready || !cfg!(target_os = "macos") {
            return Ok(initial);
        }

        let mirror = app
            .state::<super::AppState>()
            .bus
            .read_runtime(|rt| rt.config.download_mirror)
            .unwrap_or(DownloadMirror::CnMirror);
        let cancel = Arc::clone(&self.setup_cancel);
        install_macos_blackhole_pkg(mirror, &cancel, |_, _| {}).await?;

        for _ in 0..10 {
            let st = self.check_system_audio_status().await;
            if st.ready {
                return Ok(st);
            }
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        }
        Ok(self.check_system_audio_status().await)
    }

    pub async fn start_setup_install(
        &self,
        app: AppHandle,
        request: installer::SetupRequest,
    ) -> Result<(), String> {
        if self
            .setup_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("安装任务正在进行中".to_string());
        }
        self.setup_cancel.store(false, Ordering::SeqCst);

        let cancel_flag = Arc::clone(&self.setup_cancel);
        let running_flag = Arc::clone(&self.setup_running);
        let app_clone = app.clone();
        let is_cloud_setup = request.engine_source == EngineSource::Cloud;
        let is_asr_only = request.asr_only && !is_cloud_setup;
        let include_qwen3_06b = !is_cloud_setup && request.include_qwen3_asr_06b;
        let include_virtual_audio = cfg!(target_os = "macos") && request.install_virtual_audio;

        tauri::async_runtime::spawn(async move {
            let mut steps = initial_setup_steps_for_options(
                is_cloud_setup,
                include_virtual_audio,
                request.tier,
                request.backend,
                is_asr_only,
                include_qwen3_06b,
                request.paraformer_only_asr,
            );
            if let Err((idx, msg)) =
                run_setup_pipeline(&app_clone, &request, &cancel_flag, &mut steps).await
            {
                fail_step(&app_clone, &mut steps, idx, msg);
            }
            running_flag.store(false, Ordering::SeqCst);
        });

        Ok(())
    }

    pub async fn install_whisper_turbo(&self, app: AppHandle, bus: &AppEventBus) -> Result<(), String> {
        if self
            .whisper_download_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("Whisper 模型包正在下载中，请稍候".to_string());
        }
        self.whisper_download_cancel.store(false, Ordering::SeqCst);

        let cfg = bus.read_runtime(|rt| rt.config.clone())?;
        let cancel_flag = Arc::clone(&self.whisper_download_cancel);
        let running_flag = Arc::clone(&self.whisper_download_running);
        let app_clone = app.clone();

        tauri::async_runtime::spawn(async move {
            let hw = installer::detect_system_hardware(&cfg.models_root_dir);
            let download_cuda_archive = cfg!(target_os = "windows")
                && std::env::consts::ARCH == "x86_64"
                && (cfg.llm_backend == LlmBackend::Cuda || hw.has_nvidia);
            let launch_use_gpu = download_cuda_archive || cfg!(target_os = "macos");

            let root = whisper_server::resolve_whisper_root(&cfg);
            let bin_dir = root.join("bin").join("whisper-server");
            let bin_path = bin_dir.join(installer::whisper_binary_name());
            let model_dir = root.join("asr").join("whisper");
            let model_path = model_dir.join(installer::WHISPER_TURBO_MODEL_FILENAME);

            let tmp_dir = root.join("tmp");
            let mirror_cfg = crate::infra::assets::MirrorConfig::new(
                cfg.download_mirror,
                cfg.custom_mirror_base.clone(),
            );
            if let Err(e) = crate::infra::assets::AssetManager::ensure_whisper_turbo_bundle(
                &mirror_cfg,
                download_cuda_archive,
                &bin_path,
                &bin_dir,
                &model_path,
                &tmp_dir,
                &cancel_flag,
                |stage, pct, dl, tot, speed, detail| {
                    emit_whisper_download_progress(
                        &app_clone, stage, pct, dl, tot, speed, detail, false, false, None,
                    );
                },
            )
            .await
            {
                emit_whisper_download_progress(
                    &app_clone,
                    "error",
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    &e,
                    false,
                    true,
                    Some(e.clone()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }

            emit_whisper_download_progress(
                &app_clone,
                "starting",
                96.0,
                installer::WHISPER_TURBO_MODEL_MB,
                installer::WHISPER_TURBO_MODEL_MB,
                0.0,
                "正在启动 Whisper-Large-v3-Turbo 识别服务...",
                false,
                false,
                None,
            );

            let st = app_clone.state::<super::AppState>();
            let bin_str = bin_path.to_string_lossy().to_string();
            let model_str = model_path.to_string_lossy().to_string();
            let whisper_url = st
                .bus
                .write_runtime(|rt| {
                    rt.config.whisper_binary_path = bin_str;
                    rt.config.whisper_model_path = model_str;
                    rt.config.asr_engine_mode = AsrEngineMode::WhisperTurbo;
                    let _ = storage::save_config(st.bus.data_dir(), &rt.config);
                    rt.config.whisper_server_url.clone()
                })
                .unwrap_or_else(|_| cfg.whisper_server_url.clone());

            match st
                .engines
                .restart_whisper_sidecar(&bin_path, &model_path, &whisper_url, launch_use_gpu)
            {
                Ok(()) => {
                    let _ = st.bus.write_runtime(|rt| {
                        rt.whisper_server_running = true;
                        rt.whisper_ready = false;
                    });
                    st.bus.emit_snapshot(&app_clone);
                    super::supervisor::EngineSupervisor::spawn_whisper_readiness_watcher(
                        app_clone.clone(),
                        whisper_url,
                    );
                    emit_whisper_download_progress(
                        &app_clone,
                        "done",
                        100.0,
                        installer::WHISPER_TURBO_MODEL_MB,
                        installer::WHISPER_TURBO_MODEL_MB,
                        0.0,
                        "Whisper-Large-v3-Turbo 安装并启动成功",
                        true,
                        false,
                        None,
                    );
                }
                Err(e) => {
                    emit_whisper_download_progress(
                        &app_clone,
                        "error",
                        96.0,
                        0.0,
                        0.0,
                        0.0,
                        &e,
                        false,
                        true,
                        Some(e.clone()),
                    );
                }
            }
            running_flag.store(false, Ordering::SeqCst);
        });

        Ok(())
    }

    pub async fn install_qwen3_asr(
        &self,
        app: AppHandle,
        bus: &AppEventBus,
        variant: String,
    ) -> Result<(), String> {
        let (asr_dir_raw, mirror, custom_mirror_base) = bus.read_runtime(|rt| {
            (
                rt.config.asr_model_dir.clone(),
                rt.config.download_mirror,
                rt.config.custom_mirror_base.clone(),
            )
        })?;
        let asr_dir_probe = infra::paths::resolve_workspace_or_exe_path(&asr_dir_raw);
        let spec_opt = if crate::qwen3_asr_server::resolve_llama_server_for_asr(&asr_dir_probe).is_some()
        {
            installer::qwen3_asr_gguf_spec(&variant).or_else(|| installer::qwen3_asr_spec(&variant))
        } else {
            installer::qwen3_asr_spec(&variant)
        };
        let Some(spec) = spec_opt else {
            return Err(format!("不支持的 Qwen3-ASR 规格: {variant}"));
        };

        if self
            .qwen3_asr_download_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("Qwen3-ASR 模型正在下载中，请稍候".to_string());
        }
        self.qwen3_asr_download_cancel.store(false, Ordering::SeqCst);

        let cancel_flag = Arc::clone(&self.qwen3_asr_download_cancel);
        let running_flag = Arc::clone(&self.qwen3_asr_download_running);
        let app_clone = app.clone();

        tauri::async_runtime::spawn(async move {
            let asr_dir = infra::paths::resolve_workspace_or_exe_path(&asr_dir_raw);
            let dest_dir = asr_dir.join(spec.dir_name);
            let needs_tokenizer = spec.files.iter().any(|f| f.rel_path.starts_with("tokenizer/"));
            let dir_to_create = if needs_tokenizer {
                dest_dir.join("tokenizer")
            } else {
                dest_dir.clone()
            };
            if let Err(e) = std::fs::create_dir_all(&dir_to_create) {
                let msg = format!("创建 Qwen3-ASR 目录失败: {e}");
                emit_qwen3_download_progress(
                    &app_clone,
                    spec.variant,
                    0.0,
                    0.0,
                    spec.total_mb,
                    0.0,
                    &msg,
                    false,
                    true,
                    Some(msg.clone()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }

            let mirror_cfg = crate::infra::assets::MirrorConfig::new(mirror, custom_mirror_base);
            if let Err(e) = crate::infra::assets::AssetManager::ensure_qwen3_asr_bundle(
                &mirror_cfg,
                &spec,
                &dest_dir,
                &cancel_flag,
                |pct, dl, tot, speed, detail| {
                    emit_qwen3_download_progress(
                        &app_clone, spec.variant, pct, dl, tot, speed, detail, false, false, None,
                    );
                },
            )
            .await
            {
                emit_qwen3_download_progress(
                    &app_clone,
                    spec.variant,
                    0.0,
                    0.0,
                    spec.total_mb,
                    0.0,
                    &e,
                    false,
                    true,
                    Some(e.clone()),
                );
                running_flag.store(false, Ordering::SeqCst);
                return;
            }

            emit_qwen3_download_progress(
                &app_clone,
                spec.variant,
                97.0,
                spec.total_mb,
                spec.total_mb,
                0.0,
                format!("正在加载 {} 识别引擎...", spec.display_name),
                false,
                false,
                None,
            );

            let target_mode = if spec.variant == "1.7b" {
                AsrEngineMode::Qwen3Asr17B
            } else {
                AsrEngineMode::Qwen3Asr06B
            };

            let st = app_clone.state::<super::AppState>();
            st.engines.stop_whisper_sidecar();
            let (asr_lang, hotwords) = st
                .bus
                .write_runtime(|rt| {
                    rt.config.asr_engine_mode = target_mode;
                    rt.asr_loaded = false;
                    rt.whisper_server_running = false;
                    rt.whisper_ready = false;
                    let _ = storage::save_config(st.bus.data_dir(), &rt.config);
                    (rt.config.asr_language.clone(), rt.config.hotwords.clone())
                })
                .unwrap_or_default();
            st.engines.invalidate_asr();
            st.bus.emit_snapshot(&app_clone);

            let app_load = app_clone.clone();
            let dir_for_load = asr_dir_raw.clone();
            let loaded = tokio::task::spawn_blocking(move || {
                let st_l = app_load.state::<super::AppState>();
                st_l.engines
                    .ensure_asr_loaded(&app_load, &st_l.bus, &dir_for_load, &asr_lang, target_mode, &hotwords)
                    .is_some()
            })
            .await
            .unwrap_or(false);

            if loaded {
                emit_qwen3_download_progress(
                    &app_clone,
                    spec.variant,
                    100.0,
                    spec.total_mb,
                    spec.total_mb,
                    0.0,
                    format!("{} 已安装并激活使用", spec.display_name),
                    true,
                    false,
                    None,
                );
            } else {
                let err = format!(
                    "{} 权重已下载到 {}，但加载识别器失败，请点击重载或检查内存空间",
                    spec.display_name,
                    dest_dir.display()
                );
                emit_qwen3_download_progress(
                    &app_clone,
                    spec.variant,
                    97.0,
                    spec.total_mb,
                    spec.total_mb,
                    0.0,
                    &err,
                    false,
                    true,
                    Some(err.clone()),
                );
            }

            running_flag.store(false, Ordering::SeqCst);
        });

        Ok(())
    }
}

fn setup_step_weight(id: &str) -> f64 {
    match id {
        "env" => 3.0,
        "llama" => 12.0,
        "asr" => 15.0,
        "qwen3_06b" => 28.0,
        "llm" => 34.0,
        "virtual_audio" => 5.0,
        "verify" => 8.0,
        _ => 10.0,
    }
}

fn compute_weighted_overall_percent(
    steps: &[installer::SetupStepProgress],
    finished: bool,
    failed: bool,
) -> f64 {
    if finished && !failed {
        return 100.0;
    }
    let total_weight: f64 = steps.iter().map(|s| setup_step_weight(&s.id)).sum();
    if total_weight <= 0.0 {
        return 0.0;
    }
    let done_weight: f64 = steps
        .iter()
        .map(|s| setup_step_weight(&s.id) * (s.percent.clamp(0.0, 100.0) / 100.0))
        .sum();
    ((done_weight / total_weight) * 100.0).clamp(0.0, 100.0)
}

fn emit_setup_state(
    app: &AppHandle,
    steps: &[installer::SetupStepProgress],
    current_step_id: &str,
    finished: bool,
    failed: bool,
    error_message: Option<String>,
) {
    let overall_percent = compute_weighted_overall_percent(steps, finished, failed);
    let _ = app.emit(
        "setup-progress",
        installer::SetupProgressEvent {
            overall_percent,
            current_step_id: current_step_id.to_string(),
            steps: steps.to_vec(),
            finished,
            failed,
            error_message,
        },
    );
}

fn fail_step(
    app: &AppHandle,
    steps: &mut [installer::SetupStepProgress],
    idx: usize,
    err: String,
) {
    steps[idx].status = "error".to_string();
    steps[idx].detail = err.clone();
    emit_setup_state(app, steps, &steps[idx].id.clone(), true, true, Some(err));
}

fn emit_whisper_download_progress(
    app: &AppHandle,
    stage: &str,
    percent: f64,
    downloaded_mb: f64,
    total_mb: f64,
    speed_mb_s: f64,
    detail: impl Into<String>,
    finished: bool,
    failed: bool,
    error_message: Option<String>,
) {
    let _ = app.emit(
        "whisper-download-progress",
        WhisperDownloadProgress {
            stage: stage.to_string(),
            percent: percent.clamp(0.0, 100.0),
            downloaded_mb,
            total_mb,
            speed_mb_s,
            detail: detail.into(),
            finished,
            failed,
            error_message,
        },
    );
}

fn emit_qwen3_download_progress(
    app: &AppHandle,
    variant: &str,
    percent: f64,
    downloaded_mb: f64,
    total_mb: f64,
    speed_mb_s: f64,
    detail: impl Into<String>,
    finished: bool,
    failed: bool,
    error_message: Option<String>,
) {
    let _ = app.emit(
        "qwen3-asr-download-progress",
        installer::Qwen3AsrDownloadProgress {
            variant: variant.to_string(),
            percent: percent.clamp(0.0, 100.0),
            downloaded_mb,
            total_mb,
            speed_mb_s,
            detail: detail.into(),
            finished,
            failed,
            error_message,
        },
    );
}

fn format_llm_step_title(tier: LlmTier, backend: LlmBackend) -> String {
    if backend == LlmBackend::QnnNpu {
        return "骁龙 NPU 模型 (Qwen3-4B-Instruct-2507 · QNN W4A16)".to_string();
    }
    let spec = installer::tier_spec(tier);
    match tier {
        LlmTier::Low2B => format!("大语言模型 ({} · Q6_K)", spec.model_label),
        LlmTier::Standard4B | LlmTier::High9B => {
            format!("大语言模型 ({} · Q4_K_M)", spec.model_label)
        }
    }
}

fn find_step_idx(steps: &[installer::SetupStepProgress], id: &str) -> usize {
    steps.iter().position(|s| s.id == id).unwrap_or(0)
}

#[cfg_attr(not(test), allow(dead_code))]
fn initial_setup_steps(
    is_cloud_setup: bool,
    include_virtual_audio: bool,
    tier: LlmTier,
    backend: LlmBackend,
) -> Vec<installer::SetupStepProgress> {
    initial_setup_steps_for_options(
        is_cloud_setup,
        include_virtual_audio,
        tier,
        backend,
        false,
        false,
        false,
    )
}

fn initial_setup_steps_for_options(
    is_cloud_setup: bool,
    include_virtual_audio: bool,
    tier: LlmTier,
    backend: LlmBackend,
    asr_only: bool,
    include_qwen3_asr_06b: bool,
    paraformer_only_asr: bool,
) -> Vec<installer::SetupStepProgress> {
    let is_asr_only = asr_only && !is_cloud_setup;
    let want_qwen3 = !is_cloud_setup && include_qwen3_asr_06b;
    let need_runtime = !is_asr_only || want_qwen3;

    let mut steps = vec![installer::SetupStepProgress {
        id: "env".to_string(),
        title: "环境与目录初始化".to_string(),
        status: "active".to_string(),
        detail: "正在检查系统架构与磁盘目录...".to_string(),
        percent: 0.0,
        downloaded_mb: 0.0,
        total_mb: 0.0,
        speed_mb_s: 0.0,
    }];

    if need_runtime {
        steps.push(installer::SetupStepProgress {
            id: "llama".to_string(),
            title: if is_cloud_setup {
                "本地推理引擎 (按需免下载)".to_string()
            } else if is_asr_only && want_qwen3 {
                "llama.cpp 推理运行时".to_string()
            } else if backend == LlmBackend::QnnNpu {
                "高通 GenieX NPU 推理运行时".to_string()
            } else {
                "llama.cpp 推理引擎".to_string()
            },
            status: "pending".to_string(),
            detail: if is_cloud_setup {
                "云端引擎模式默认跳过"
            } else {
                "等待开始"
            }
            .to_string(),
            percent: 0.0,
            downloaded_mb: 0.0,
            total_mb: 0.0,
            speed_mb_s: 0.0,
        });
    }

    steps.push(installer::SetupStepProgress {
        id: "asr".to_string(),
        title: if paraformer_only_asr {
            "离线语音识别 (Paraformer 轻量版)".to_string()
        } else {
            "前置语音识别双引擎 (必装)".to_string()
        },
        status: "pending".to_string(),
        detail: "等待开始".to_string(),
        percent: 0.0,
        downloaded_mb: 0.0,
        total_mb: 0.0,
        speed_mb_s: 0.0,
    });

    if want_qwen3 {
        steps.push(installer::SetupStepProgress {
            id: "qwen3_06b".to_string(),
            title: "高精度语音识别 (Qwen3-ASR 0.6B)".to_string(),
            status: "pending".to_string(),
            detail: "等待开始".to_string(),
            percent: 0.0,
            downloaded_mb: 0.0,
            total_mb: 0.0,
            speed_mb_s: 0.0,
        });
    }

    if !is_asr_only {
        steps.push(installer::SetupStepProgress {
            id: "llm".to_string(),
            title: if is_cloud_setup {
                "云端大模型 API 配置".to_string()
            } else {
                format_llm_step_title(tier, backend)
            },
            status: "pending".to_string(),
            detail: "等待开始".to_string(),
            percent: 0.0,
            downloaded_mb: 0.0,
            total_mb: 0.0,
            speed_mb_s: 0.0,
        });
    }

    if include_virtual_audio {
        steps.push(installer::SetupStepProgress {
            id: "virtual_audio".to_string(),
            title: "线上会议内录组件 (BlackHole 2ch)".to_string(),
            status: "pending".to_string(),
            detail: "等待开始".to_string(),
            percent: 0.0,
            downloaded_mb: 0.0,
            total_mb: 0.0,
            speed_mb_s: 0.0,
        });
    }

    steps.push(installer::SetupStepProgress {
        id: "verify".to_string(),
        title: if is_asr_only && want_qwen3 {
            "语音双引擎预热与自检".to_string()
        } else if is_asr_only {
            "识别引擎加载与自检".to_string()
        } else {
            "自动部署与全链路预热".to_string()
        },
        status: "pending".to_string(),
        detail: "等待开始".to_string(),
        percent: 0.0,
        downloaded_mb: 0.0,
        total_mb: 0.0,
        speed_mb_s: 0.0,
    });

    steps
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn is_valid_xar_pkg_header(bytes: &[u8]) -> bool {
    bytes.len() >= 4 && &bytes[..4] == b"xar!"
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn blackhole_fallback_urls(mirror: DownloadMirror) -> Vec<String> {
    let raw_urls = [
        "https://existential.audio/downloads/BlackHole2ch-0.7.1.pkg",
        "https://existential.audio/downloads/BlackHole2ch-0.6.1.pkg",
        "https://existential.audio/downloads/BlackHole2ch-0.6.0.pkg",
    ];
    let mut out = Vec::new();
    for url in raw_urls {
        if mirror == DownloadMirror::CnMirror {
            out.push(url.to_string());
        } else {
            out.push(url.to_string());
        }
    }
    out
}

#[cfg(target_os = "macos")]
async fn resolve_blackhole_pkg_urls(mirror: DownloadMirror) -> Vec<String> {
    let mut urls = Vec::new();
    if let Ok(client) = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
    {
        if let Ok(resp) = client
            .get("https://formulae.brew.sh/api/cask/blackhole-2ch.json")
            .send()
            .await
        {
            if let Ok(json) = resp.json::<serde_json::Value>().await {
                if let Some(cask_url) = json.get("url").and_then(|v| v.as_str()) {
                    if cask_url.starts_with("https://") && cask_url.ends_with(".pkg") {
                        urls.push(cask_url.to_string());
                    }
                }
            }
        }
    }
    for u in blackhole_fallback_urls(mirror) {
        if !urls.contains(&u) {
            urls.push(u);
        }
    }
    urls
}

#[cfg(target_os = "macos")]
async fn install_macos_blackhole_pkg<F>(
    mirror: DownloadMirror,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(f64, &str),
{
    let urls = resolve_blackhole_pkg_urls(mirror).await;
    let tmp_pkg = std::env::temp_dir().join("ShionType-BlackHole2ch.pkg");
    let _ = std::fs::remove_file(&tmp_pkg);
    on_progress(10.0, "正在下载 BlackHole 2ch 虚拟声卡安装包...");
    installer::download_file_resumable(&urls, &tmp_pkg, 2.0, cancel_flag, |pct, dl, tot, _| {
        on_progress(
            10.0 + pct * 0.65,
            &format!("正在下载 BlackHole 2ch ({dl:.1}/{tot:.1} MB)..."),
        );
    })
    .await?;

    let header = std::fs::read(&tmp_pkg).unwrap_or_default();
    if !is_valid_xar_pkg_header(&header) {
        let _ = std::fs::remove_file(&tmp_pkg);
        return Err("下载到的虚拟声卡安装包格式异常，请稍后在「会议模式」手动安装".to_string());
    }

    on_progress(82.0, "请在系统授权弹窗中输入密码或 Touch ID 完成安装...");
    let pkg_str = tmp_pkg.to_string_lossy().replace('"', "\\\"");
    let script = format!(
        "do shell script \"installer -pkg \\\"{pkg_str}\\\" -target /\" with administrator privileges"
    );
    let pkg_for_open = tmp_pkg.clone();
    let status = tokio::task::spawn_blocking(move || {
        let osa = std::process::Command::new("osascript")
            .args(["-e", &script])
            .status();
        match osa {
            Ok(st) if st.success() => Ok(()),
            _ => {
                let _ = std::process::Command::new("open").arg(&pkg_for_open).spawn();
                Err("请在弹出的 macOS 安装器中完成虚拟声卡安装".to_string())
            }
        }
    })
    .await
    .map_err(|e| format!("虚拟声卡安装任务异常: {e}"))?;

    if status.is_ok() {
        let _ = std::fs::remove_file(&tmp_pkg);
    }
    status
}

#[cfg(not(target_os = "macos"))]
#[allow(dead_code)]
async fn install_macos_blackhole_pkg<F>(
    _mirror: DownloadMirror,
    _cancel_flag: &AtomicBool,
    _on_progress: F,
) -> Result<(), String>
where
    F: FnMut(f64, &str),
{
    Ok(())
}

async fn run_setup_pipeline(
    app: &AppHandle,
    request: &installer::SetupRequest,
    cancel_flag: &AtomicBool,
    steps: &mut [installer::SetupStepProgress],
) -> Result<(), (usize, String)> {
    let is_cloud_setup = request.engine_source == EngineSource::Cloud;
    let is_asr_only = request.asr_only && !is_cloud_setup;
    let include_qwen3_06b = !is_cloud_setup && request.include_qwen3_asr_06b;
    let need_runtime = !is_asr_only || include_qwen3_06b;
    let is_qnn = !is_cloud_setup && !is_asr_only && request.backend == LlmBackend::QnnNpu;
    let env_idx = find_step_idx(steps, "env");

    // Step 1: Environment & directory check
    emit_setup_state(app, steps, "env", false, false, None);
    let arch_supported = if cfg!(target_os = "macos") || cfg!(target_os = "windows") {
        matches!(std::env::consts::ARCH, "aarch64" | "x86_64")
    } else {
        std::env::consts::ARCH == "x86_64"
    };
    if !arch_supported {
        return Err((
            env_idx,
            format!("当前版本暂不支持 {} 架构", std::env::consts::ARCH),
        ));
    }
    let models_dir = PathBuf::from(request.models_dir.trim());
    if request.models_dir.trim().is_empty() {
        return Err((env_idx, "请先选择有效的模型存放目录".to_string()));
    }

    let llama_dir = models_dir.join("bin").join("llama-server");
    let asr_dir = models_dir.join("asr");
    let sv_dir = asr_dir.join("sense-voice");
    let llm_dir = models_dir.join("llm");
    let tmp_dir = models_dir.join("_tmp");

    let mut mkdir_res = std::fs::create_dir_all(&asr_dir).and_then(|_| std::fs::create_dir_all(&tmp_dir));
    if !request.paraformer_only_asr {
        mkdir_res = mkdir_res.and_then(|_| std::fs::create_dir_all(&sv_dir));
    }
    if need_runtime {
        mkdir_res = mkdir_res.and_then(|_| std::fs::create_dir_all(&llama_dir));
    }
    if !is_asr_only {
        mkdir_res = mkdir_res.and_then(|_| std::fs::create_dir_all(&llm_dir));
    }
    mkdir_res.map_err(|e| (env_idx, format!("创建安装目录失败: {e}")))?;

    steps[env_idx].status = "done".to_string();
    steps[env_idx].percent = 100.0;
    steps[env_idx].detail = format!("目录已就绪：{}", models_dir.display());
    emit_setup_state(
        app,
        steps,
        if need_runtime { "llama" } else { "asr" },
        false,
        false,
        None,
    );

    // Step 2: Runtime installation (skipped only for Paraformer-only starter)
    let llama_bin_name = installer::llama_binary_name();
    let llama_exe = llama_dir.join(llama_bin_name);
    let resolved_geniex_exe = if !need_runtime {
        None
    } else {
        let exe = install_setup_runtime(
            app,
            request,
            is_cloud_setup,
            is_qnn,
            &models_dir,
            &llama_dir,
            &llama_exe,
            llama_bin_name,
            &tmp_dir,
            cancel_flag,
            steps,
        )
        .await?;
        emit_setup_state(app, steps, "asr", false, false, None);
        exe
    };

    // Step 3: Mandatory ASR bundles
    install_setup_asr(app, request, &asr_dir, &sv_dir, cancel_flag, steps).await?;

    // Optional Step: Qwen3-ASR 0.6B bundle when requested in full local mode
    if include_qwen3_06b {
        emit_setup_state(app, steps, "qwen3_06b", false, false, None);
        install_setup_qwen3_06b(app, request, &asr_dir, &llama_dir, cancel_flag, steps).await?;
    }

    // Step 4: LLM / QNN / Cloud setup (skipped for ASR-only starter)
    let spec = installer::tier_spec(request.tier);
    let (active_model_label, active_model_path) = if is_asr_only {
        (String::new(), String::new())
    } else {
        emit_setup_state(app, steps, "llm", false, false, None);
        install_setup_llm_model(
            app,
            request,
            is_cloud_setup,
            is_qnn,
            &models_dir,
            &llm_dir,
            &tmp_dir,
            resolved_geniex_exe.as_ref(),
            &spec,
            cancel_flag,
            steps,
        )
        .await?
    };

    let _ = std::fs::remove_dir_all(&tmp_dir);

    if let Some(va_idx) = steps.iter().position(|s| s.id == "virtual_audio") {
        steps[va_idx].status = "active".to_string();
        emit_setup_state(app, steps, "virtual_audio", false, false, None);
        let probe = crate::infra::audio_capture::probe_system_audio_capture();
        if probe.ready {
            steps[va_idx].status = "done".to_string();
            steps[va_idx].percent = 100.0;
            steps[va_idx].detail = probe.guidance;
        } else {
            let mut va_err: Option<String> = None;
            let res = install_macos_blackhole_pkg(request.mirror, cancel_flag, |pct, msg| {
                steps[va_idx].percent = pct;
                steps[va_idx].detail = msg.to_string();
                emit_setup_state(app, steps, "virtual_audio", false, false, None);
            })
            .await;
            if let Err(e) = res {
                va_err = Some(e);
            }
            if cancel_flag.load(Ordering::Relaxed) {
                return Err((va_idx, "用户已取消安装".to_string()));
            }
            let after = crate::infra::audio_capture::probe_system_audio_capture();
            steps[va_idx].status = "done".to_string();
            steps[va_idx].percent = 100.0;
            steps[va_idx].detail = if after.ready {
                after.guidance
            } else {
                va_err.unwrap_or_else(|| {
                    "虚拟声卡未完成自动授权，可在「会议模式」随时一键补装".to_string()
                })
            };
        }
        emit_setup_state(app, steps, "verify", false, false, None);
    } else {
        emit_setup_state(app, steps, "verify", false, false, None);
    }

    // Step 5: Persist config + reload ASR + start & verify LLM (unless ASR-only)
    verify_setup_and_persist(
        app,
        request,
        is_cloud_setup,
        is_asr_only,
        include_qwen3_06b,
        is_qnn,
        &models_dir,
        &asr_dir,
        &llama_exe,
        resolved_geniex_exe,
        active_model_label,
        active_model_path,
        spec.model_label,
        cancel_flag,
        steps,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn install_setup_runtime(
    app: &AppHandle,
    request: &installer::SetupRequest,
    is_cloud_setup: bool,
    is_qnn: bool,
    models_dir: &Path,
    llama_dir: &Path,
    llama_exe: &Path,
    llama_bin_name: &str,
    tmp_dir: &Path,
    cancel_flag: &AtomicBool,
    steps: &mut [installer::SetupStepProgress],
) -> Result<Option<PathBuf>, (usize, String)> {
    let llama_idx = find_step_idx(steps, "llama");
    steps[llama_idx].status = "active".to_string();
    let mut resolved_geniex_exe: Option<PathBuf> = None;

    if is_cloud_setup {
        steps[llama_idx].status = "done".to_string();
        steps[llama_idx].percent = 100.0;
        steps[llama_idx].detail = "云端模式已跳过本地推理引擎下载".to_string();
        return Ok(None);
    }

    if is_qnn {
        steps[llama_idx].title = "骁龙 NPU 推理引擎 (GenieX / QNN)".to_string();
        emit_setup_state(app, steps, "llama", false, false, None);

        if let Some(found) = installer::find_geniex_binary() {
            resolved_geniex_exe = Some(found);
            steps[llama_idx].status = "done".to_string();
            steps[llama_idx].percent = 100.0;
            steps[llama_idx].detail = "检测到已安装的 GenieX QNN 运行时，跳过安装".to_string();
            return Ok(resolved_geniex_exe);
        }

        let offline_candidates = [
            models_dir
                .join("bin")
                .join("geniex")
                .join(installer::GENIEX_INSTALLER_FILENAME),
            models_dir.join(installer::GENIEX_INSTALLER_FILENAME),
        ];
        let existing_installer = offline_candidates.into_iter().find(|p| p.is_file());
        let (installer_exe, remove_after_install) = if let Some(path) = existing_installer {
            (path, false)
        } else if request.mirror == DownloadMirror::LocalOffline {
            return Err((
                llama_idx,
                format!(
                    "未检测到 GenieX，请先安装 {} 或在终端执行: winget install --id Qualcomm.GenieX.CLI",
                    installer::GENIEX_INSTALLER_FILENAME
                ),
            ));
        } else {
            let dl_dest = tmp_dir.join(installer::GENIEX_INSTALLER_FILENAME);
            let urls = installer::build_github_urls(
                request.mirror,
                &request.custom_mirror_base,
                installer::GENIEX_INSTALLER_URL,
                installer::GENIEX_INSTALLER_FILENAME,
            );
            steps[llama_idx].detail = format!("正在下载 {}...", installer::GENIEX_INSTALLER_FILENAME);
            emit_setup_state(app, steps, "llama", false, false, None);

            installer::download_file_resumable(
                &urls,
                &dl_dest,
                installer::GENIEX_INSTALLER_MB,
                cancel_flag,
                |pct, dl_mb, tot_mb, speed| {
                    steps[llama_idx].percent = pct * 0.85;
                    steps[llama_idx].downloaded_mb = dl_mb;
                    steps[llama_idx].total_mb = tot_mb;
                    steps[llama_idx].speed_mb_s = speed;
                    steps[llama_idx].detail = format!(
                        "正在下载 {} ({:.1}/{:.1} MB)",
                        installer::GENIEX_INSTALLER_FILENAME, dl_mb, tot_mb
                    );
                    emit_setup_state(app, steps, "llama", false, false, None);
                },
            )
            .await
            .map_err(|e| (llama_idx, e))?;
            (dl_dest, true)
        };

        steps[llama_idx].percent = 90.0;
        steps[llama_idx].speed_mb_s = 0.0;
        steps[llama_idx].detail = "正在运行高通 GenieX 安装程序，请在弹出的窗口中完成安装...".to_string();
        emit_setup_state(app, steps, "llama", false, false, None);

        let installer_clone = installer_exe.clone();
        let install_res = tokio::task::spawn_blocking(move || {
            std::process::Command::new(&installer_clone).status()
        })
        .await;

        match install_res {
            Ok(Ok(status)) if status.success() => {}
            Ok(Ok(status)) => {
                return Err((
                    llama_idx,
                    format!(
                        "GenieX 安装程序未完成（退出码 {status}）。如遇 SmartScreen 拦截请点“更多信息 → 仍要运行”，或执行 winget install --id Qualcomm.GenieX.CLI"
                    ),
                ));
            }
            Ok(Err(e)) => return Err((llama_idx, format!("无法启动 GenieX 安装程序: {e}"))),
            Err(e) => return Err((llama_idx, format!("等待 GenieX 安装任务失败: {e}"))),
        }

        if remove_after_install {
            let _ = std::fs::remove_file(&installer_exe);
        }

        let Some(found) = installer::find_geniex_binary() else {
            return Err((
                llama_idx,
                "安装程序已退出，但未找到 geniex.exe。请确认安装完成或手动运行 winget install --id Qualcomm.GenieX.CLI 后重试".to_string(),
            ));
        };
        resolved_geniex_exe = Some(found);
        steps[llama_idx].status = "done".to_string();
        steps[llama_idx].percent = 100.0;
        steps[llama_idx].detail = "GenieX 骁龙 NPU 引擎安装完成".to_string();
        return Ok(resolved_geniex_exe);
    }

    installer::ensure_macos_dylib_symlinks(llama_dir);
    let dir_has_cudart_dll = |dir: &Path| -> bool {
        std::fs::read_dir(dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                name.starts_with("cudart64_") && name.ends_with(".dll")
            })
    };
    let llama_backend_ready = if cfg!(target_os = "macos") {
        llama_exe.is_file()
            && (llama_dir.join("libllama-common.1.dylib").exists()
                || llama_dir.join("libllama.1.dylib").exists())
    } else {
        match request.backend {
            LlmBackend::Cuda => {
                llama_exe.is_file()
                    && llama_dir.join("ggml-cuda.dll").is_file()
                    && dir_has_cudart_dll(llama_dir)
            }
            LlmBackend::OpenCl => llama_exe.is_file() && llama_dir.join("ggml-opencl.dll").is_file(),
            LlmBackend::Vulkan => llama_exe.is_file() && llama_dir.join("ggml-vulkan.dll").is_file(),
            LlmBackend::Metal | LlmBackend::Cpu | LlmBackend::QnnNpu => llama_exe.is_file(),
        }
    };

    if llama_backend_ready {
        installer::ensure_executable_bit(llama_exe);
        steps[llama_idx].status = "done".to_string();
        steps[llama_idx].percent = 100.0;
        steps[llama_idx].detail = "检测到已适配的 llama-server，跳过下载".to_string();
    } else if request.mirror == DownloadMirror::LocalOffline {
        if !llama_exe.is_file() {
            return Err((llama_idx, format!("离线目录中未找到 {}", llama_exe.display())));
        }
        installer::ensure_executable_bit(llama_exe);
        steps[llama_idx].status = "done".to_string();
        steps[llama_idx].percent = 100.0;
        steps[llama_idx].detail = "已复用本地 llama-server".to_string();
    } else if cfg!(target_os = "macos") {
        let (fname, gh_url, mb_hint) = installer::macos_llama_archive(std::env::consts::ARCH);
        let tar_dest = tmp_dir.join(fname);
        let urls = installer::build_github_urls(
            request.mirror,
            &request.custom_mirror_base,
            gh_url,
            fname,
        );
        steps[llama_idx].detail = format!("正在下载 {fname}...");
        emit_setup_state(app, steps, "llama", false, false, None);

        installer::download_file_resumable(&urls, &tar_dest, mb_hint, cancel_flag, |pct, dl_mb, tot_mb, speed| {
            steps[llama_idx].percent = pct * 0.90;
            steps[llama_idx].downloaded_mb = dl_mb;
            steps[llama_idx].total_mb = tot_mb;
            steps[llama_idx].speed_mb_s = speed;
            steps[llama_idx].detail = format!("正在下载 {fname} ({:.1}/{:.1} MB)", dl_mb, tot_mb);
            emit_setup_state(app, steps, "llama", false, false, None);
        })
        .await
        .map_err(|e| (llama_idx, e))?;

        steps[llama_idx].detail = format!("正在解压 {fname}...");
        emit_setup_state(app, steps, "llama", false, false, None);
        let llama_extract = tmp_dir.join("llama_extract");
        installer::run_tar_extract_fmt(&tar_dest, &llama_extract, installer::ArchiveFormat::TarGz)
            .and_then(|_| installer::flatten_llama_dir(&llama_extract, llama_dir))
            .map_err(|e| (llama_idx, e))?;
        let _ = std::fs::remove_file(&tar_dest);
        let _ = std::fs::remove_dir_all(&llama_extract);

        if !llama_exe.is_file() {
            return Err((llama_idx, format!("解压后未找到 {llama_bin_name}")));
        }
        installer::ensure_executable_bit(llama_exe);
        steps[llama_idx].status = "done".to_string();
        steps[llama_idx].percent = 100.0;
        steps[llama_idx].speed_mb_s = 0.0;
        steps[llama_idx].detail = "llama.cpp (Apple Silicon / Metal) 就绪".to_string();
    } else {
        for stale_dll in ["ggml-cuda.dll", "ggml-vulkan.dll", "ggml-opencl.dll"] {
            let _ = std::fs::remove_file(llama_dir.join(stale_dll));
        }
        let archives = installer::windows_llama_archives(std::env::consts::ARCH, request.backend);
        let total_archives = archives.len() as f64;
        for (idx, (fname, gh_url, mb_hint)) in archives.iter().enumerate() {
            let zip_dest = tmp_dir.join(fname);
            let urls = installer::build_github_urls(
                request.mirror,
                &request.custom_mirror_base,
                gh_url,
                fname,
            );
            steps[llama_idx].detail = format!("正在下载 {fname}...");
            emit_setup_state(app, steps, "llama", false, false, None);

            installer::download_file_resumable(
                &urls,
                &zip_dest,
                *mb_hint,
                cancel_flag,
                |pct, dl_mb, tot_mb, speed| {
                    steps[llama_idx].percent = ((idx as f64 + pct / 100.0) / total_archives) * 90.0;
                    steps[llama_idx].downloaded_mb = dl_mb;
                    steps[llama_idx].total_mb = tot_mb;
                    steps[llama_idx].speed_mb_s = speed;
                    steps[llama_idx].detail = format!("正在下载 {fname} ({:.1}/{:.1} MB)", dl_mb, tot_mb);
                    emit_setup_state(app, steps, "llama", false, false, None);
                },
            )
            .await
            .map_err(|e| (llama_idx, e))?;

            steps[llama_idx].detail = format!("正在解压 {fname}...");
            emit_setup_state(app, steps, "llama", false, false, None);
            installer::run_tar_extract_fmt(&zip_dest, llama_dir, installer::ArchiveFormat::Zip)
                .map_err(|e| (llama_idx, e))?;
            let _ = std::fs::remove_file(&zip_dest);
        }

        if !llama_exe.is_file() {
            return Err((llama_idx, format!("解压后未找到 {llama_bin_name}")));
        }
        steps[llama_idx].status = "done".to_string();
        steps[llama_idx].percent = 100.0;
        steps[llama_idx].speed_mb_s = 0.0;
        steps[llama_idx].detail = "llama.cpp 推理引擎就绪".to_string();
    }

    Ok(resolved_geniex_exe)
}

async fn install_setup_asr(
    app: &AppHandle,
    request: &installer::SetupRequest,
    asr_dir: &Path,
    sv_dir: &Path,
    cancel_flag: &AtomicBool,
    steps: &mut [installer::SetupStepProgress],
) -> Result<(), (usize, String)> {
    let asr_idx = find_step_idx(steps, "asr");
    steps[asr_idx].status = "active".to_string();
    let asr_status_cur = asr::check_asr_models(&asr_dir.to_string_lossy());
    let pf_all_ready = asr_status_cur.vad_present
        && asr_status_cur.encoder_present
        && asr_status_cur.decoder_present
        && asr_status_cur.tokens_present;
    let both_asr_ready = pf_all_ready && asr_status_cur.sense_voice_present;

    if request.paraformer_only_asr && pf_all_ready {
        steps[asr_idx].status = "done".to_string();
        steps[asr_idx].percent = 100.0;
        steps[asr_idx].detail = "离线语音识别 (Paraformer) 已完整存在，跳过下载".to_string();
        return Ok(());
    }
    if !request.paraformer_only_asr && both_asr_ready {
        steps[asr_idx].status = "done".to_string();
        steps[asr_idx].percent = 100.0;
        steps[asr_idx].detail = "语音识别双引擎已完整存在，跳过下载".to_string();
        return Ok(());
    }
    if request.mirror == DownloadMirror::LocalOffline {
        if !asr_status_cur.ready {
            return Err((
                asr_idx,
                format!("离线 ASR 目录缺少必需模型文件：{}", asr_dir.display()),
            ));
        }
        steps[asr_idx].status = "done".to_string();
        steps[asr_idx].percent = 100.0;
        steps[asr_idx].detail = "已复用本地离线 ASR 模型".to_string();
        return Ok(());
    }

    let vad_path = asr_dir.join("silero_vad.onnx");
    if !vad_path.is_file() {
        let urls = installer::build_github_urls(
            request.mirror,
            &request.custom_mirror_base,
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
            "silero_vad.onnx",
        );
        installer::download_file_resumable(&urls, &vad_path, 0.6, cancel_flag, |pct, dl, tot, speed| {
            steps[asr_idx].percent = pct * 0.02;
            steps[asr_idx].downloaded_mb = dl;
            steps[asr_idx].total_mb = tot;
            steps[asr_idx].speed_mb_s = speed;
            steps[asr_idx].detail = "正在下载 Silero VAD 语音检测...".to_string();
            emit_setup_state(app, steps, "asr", false, false, None);
        })
        .await
        .map_err(|e| (asr_idx, e))?;
    }

    struct AsrHfItem<'a> {
        needed: bool,
        repo: &'a str,
        remote_file: &'a str,
        dest: PathBuf,
        size_mb: f64,
        pct_base: f64,
        pct_weight: f64,
        label: &'a str,
    }

    let sv_needed = !request.paraformer_only_asr && !asr_status_cur.sense_voice_present;
    let pf_needed = !(asr_status_cur.encoder_present
        && asr_status_cur.decoder_present
        && asr_status_cur.tokens_present);

    let (tok_base, tok_w, enc_base, enc_w, dec_base, dec_w) = if request.paraformer_only_asr {
        (2.0, 0.01, 3.0, 0.68, 71.0, 0.29)
    } else {
        (52.0, 0.01, 53.0, 0.33, 86.0, 0.14)
    };

    let items = [
        AsrHfItem {
            needed: sv_needed,
            repo: "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17",
            remote_file: "tokens.txt",
            dest: sv_dir.join("tokens.txt"),
            size_mb: 0.3,
            pct_base: 2.0,
            pct_weight: 0.02,
            label: "SenseVoice 词表",
        },
        AsrHfItem {
            needed: sv_needed,
            repo: "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17",
            remote_file: "model.int8.onnx",
            dest: sv_dir.join("model.int8.onnx"),
            size_mb: 228.2,
            pct_base: 4.0,
            pct_weight: 0.48,
            label: "SenseVoice-Small INT8",
        },
        AsrHfItem {
            needed: pf_needed,
            repo: "csukuangfj/sherpa-onnx-streaming-paraformer-bilingual-zh-en",
            remote_file: "tokens.txt",
            dest: asr_dir.join("tokens.txt"),
            size_mb: 0.08,
            pct_base: tok_base,
            pct_weight: tok_w,
            label: "Paraformer 词表",
        },
        AsrHfItem {
            needed: pf_needed,
            repo: "csukuangfj/sherpa-onnx-streaming-paraformer-bilingual-zh-en",
            remote_file: "encoder.int8.onnx",
            dest: asr_dir.join("encoder.int8.onnx"),
            size_mb: 157.8,
            pct_base: enc_base,
            pct_weight: enc_w,
            label: "Streaming Paraformer Encoder INT8",
        },
        AsrHfItem {
            needed: pf_needed,
            repo: "csukuangfj/sherpa-onnx-streaming-paraformer-bilingual-zh-en",
            remote_file: "decoder.int8.onnx",
            dest: asr_dir.join("decoder.int8.onnx"),
            size_mb: 68.3,
            pct_base: dec_base,
            pct_weight: dec_w,
            label: "Streaming Paraformer Decoder INT8",
        },
    ];

    for item in items {
        if !item.needed {
            continue;
        }
        let urls = installer::build_hf_urls(
            request.mirror,
            &request.custom_mirror_base,
            item.repo,
            item.remote_file,
        );
        installer::download_file_resumable(
            &urls,
            &item.dest,
            item.size_mb,
            cancel_flag,
            |pct, dl, tot, speed| {
                steps[asr_idx].percent = item.pct_base + pct * item.pct_weight;
                steps[asr_idx].downloaded_mb = dl;
                steps[asr_idx].total_mb = tot;
                steps[asr_idx].speed_mb_s = speed;
                steps[asr_idx].detail = format!("正在下载 {} ({:.1}/{:.1} MB)", item.label, dl, tot);
                emit_setup_state(app, steps, "asr", false, false, None);
            },
        )
        .await
        .map_err(|e| (asr_idx, e))?;
    }

    steps[asr_idx].status = "done".to_string();
    steps[asr_idx].percent = 100.0;
    steps[asr_idx].speed_mb_s = 0.0;
    steps[asr_idx].detail = if request.paraformer_only_asr {
        "Paraformer 离线语音识别安装完成".to_string()
    } else {
        "语音识别双引擎安装完成".to_string()
    };
    Ok(())
}

async fn install_setup_qwen3_06b(
    app: &AppHandle,
    request: &installer::SetupRequest,
    asr_dir: &Path,
    llama_dir: &Path,
    cancel_flag: &AtomicBool,
    steps: &mut [installer::SetupStepProgress],
) -> Result<(), (usize, String)> {
    let qwen_idx = find_step_idx(steps, "qwen3_06b");
    steps[qwen_idx].status = "active".to_string();

    let status_cur = asr::check_asr_models_for_mode(
        &asr_dir.to_string_lossy(),
        AsrEngineMode::Qwen3Asr06B,
    );
    if status_cur.qwen3_06b_present {
        steps[qwen_idx].status = "done".to_string();
        steps[qwen_idx].percent = 100.0;
        steps[qwen_idx].detail = "Qwen3-ASR 0.6B 已就绪，跳过下载".to_string();
        return Ok(());
    }
    if request.mirror == DownloadMirror::LocalOffline {
        return Err((
            qwen_idx,
            format!("离线目录中未找到 Qwen3-ASR 0.6B 模型文件：{}", asr_dir.display()),
        ));
    }

    let has_llama_bin = llama_dir.join(installer::llama_binary_name()).is_file()
        || crate::qwen3_asr_server::resolve_llama_server_for_asr(asr_dir).is_some();
    let spec = if has_llama_bin {
        installer::qwen3_asr_gguf_spec("0.6b").or_else(|| installer::qwen3_asr_spec("0.6b"))
    } else {
        installer::qwen3_asr_spec("0.6b")
    }
    .ok_or_else(|| (qwen_idx, "不支持的 Qwen3-ASR 0.6B 规格".to_string()))?;

    let dest_dir = asr_dir.join(spec.dir_name);
    let needs_tokenizer = spec.files.iter().any(|f| f.rel_path.starts_with("tokenizer/"));
    let dir_to_create = if needs_tokenizer {
        dest_dir.join("tokenizer")
    } else {
        dest_dir.clone()
    };
    std::fs::create_dir_all(&dir_to_create)
        .map_err(|e| (qwen_idx, format!("创建 Qwen3-ASR 目录失败: {e}")))?;

    let mirror_cfg =
        crate::infra::assets::MirrorConfig::new(request.mirror, request.custom_mirror_base.clone());
    crate::infra::assets::AssetManager::ensure_qwen3_asr_bundle(
        &mirror_cfg,
        &spec,
        &dest_dir,
        cancel_flag,
        |pct, dl, tot, speed, detail| {
            steps[qwen_idx].percent = pct;
            steps[qwen_idx].downloaded_mb = dl;
            steps[qwen_idx].total_mb = tot;
            steps[qwen_idx].speed_mb_s = speed;
            steps[qwen_idx].detail = detail;
            emit_setup_state(app, steps, "qwen3_06b", false, false, None);
        },
    )
    .await
    .map_err(|e| (qwen_idx, e))?;

    steps[qwen_idx].status = "done".to_string();
    steps[qwen_idx].percent = 100.0;
    steps[qwen_idx].speed_mb_s = 0.0;
    steps[qwen_idx].detail = format!("{} 安装完成", spec.display_name);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn install_setup_llm_model(
    app: &AppHandle,
    request: &installer::SetupRequest,
    is_cloud_setup: bool,
    is_qnn: bool,
    models_dir: &Path,
    llm_dir: &Path,
    tmp_dir: &Path,
    resolved_geniex_exe: Option<&PathBuf>,
    spec: &installer::TierModelSpec,
    cancel_flag: &AtomicBool,
    steps: &mut [installer::SetupStepProgress],
) -> Result<(String, String), (usize, String)> {
    let llm_idx = find_step_idx(steps, "llm");
    let gguf_dest = llm_dir.join(spec.filename);
    let mut active_model_label = spec.model_label.to_string();
    let mut active_model_path = gguf_dest.to_string_lossy().to_string();
    steps[llm_idx].status = "active".to_string();

    if is_cloud_setup {
        let mut cloud_cfg = request.cloud_api.clone().unwrap_or_default();
        if cloud_cfg.api_key.trim() == secrets::MASKED_KEY_SENTINEL {
            if let Ok(saved_key) = app
                .state::<super::AppState>()
                .bus
                .read_runtime(|rt| rt.config.cloud_api.api_key.clone())
            {
                cloud_cfg.api_key = saved_key;
            }
        }
        if cloud_cfg.api_key.trim().is_empty() {
            return Err((
                llm_idx,
                "云端引擎需要先填入有效的 API Key（DeepSeek / OpenAI / Anthropic）".to_string(),
            ));
        }
        let detected = llm::detect_cloud_api(
            &cloud_cfg.api_key,
            &cloud_cfg.base_url,
            cloud_cfg.api_format,
            &cloud_cfg.model,
        );
        active_model_label = detected.model.clone();
        steps[llm_idx].status = "done".to_string();
        steps[llm_idx].percent = 100.0;
        steps[llm_idx].detail = format!(
            "已绑定云端引擎：{} ({})",
            detected.provider_name, detected.model
        );
    } else if is_qnn {
        let chipset = installer::detect_system_hardware(&models_dir.to_string_lossy())
            .snapdragon_chipset;
        let qnn_spec = installer::snapdragon_qnn_qwen3_4b_archive(chipset.as_deref());
        steps[llm_idx].title = format!("骁龙 NPU 模型 ({} QNN W4A16)", qnn_spec.model_label);
        let qnn_marker = llm_dir.join("qwen3-4b-instruct-2507.qnn.json");
        active_model_label = qnn_spec.model_id.to_string();
        active_model_path = qnn_marker.to_string_lossy().to_string();

        if qnn_marker.is_file() {
            steps[llm_idx].status = "done".to_string();
            steps[llm_idx].percent = 100.0;
            steps[llm_idx].detail = format!("{} QNN 模型已就绪，跳过下载", qnn_spec.model_label);
        } else {
            let offline_zip = llm_dir.join(qnn_spec.filename);
            let (zip_to_import, remove_zip_after) = if offline_zip.is_file() {
                (offline_zip, false)
            } else if request.mirror == DownloadMirror::LocalOffline {
                return Err((
                    llm_idx,
                    format!(
                        "离线目录中未找到 {}，请从 {} 下载并放入 {}",
                        qnn_spec.filename,
                        qnn_spec.download_url,
                        llm_dir.display()
                    ),
                ));
            } else {
                let zip_dest = tmp_dir.join(qnn_spec.filename);
                let urls = installer::build_qnn_urls(
                    request.mirror,
                    &request.custom_mirror_base,
                    qnn_spec.download_url,
                    qnn_spec.filename,
                );
                steps[llm_idx].detail = format!("正在下载 {}...", qnn_spec.filename);
                emit_setup_state(app, steps, "llm", false, false, None);

                installer::download_file_resumable(
                    &urls,
                    &zip_dest,
                    qnn_spec.size_mb,
                    cancel_flag,
                    |pct, dl, tot, speed| {
                        steps[llm_idx].percent = pct * 0.90;
                        steps[llm_idx].downloaded_mb = dl;
                        steps[llm_idx].total_mb = tot;
                        steps[llm_idx].speed_mb_s = speed;
                        steps[llm_idx].detail =
                            format!("正在下载 {} ({:.1}/{:.1} MB)", qnn_spec.filename, dl, tot);
                        emit_setup_state(app, steps, "llm", false, false, None);
                    },
                )
                .await
                .map_err(|e| (llm_idx, e))?;
                (zip_dest, true)
            };

            steps[llm_idx].percent = 92.0;
            steps[llm_idx].speed_mb_s = 0.0;
            steps[llm_idx].detail = "正在通过 GenieX 导入 QNN 模型包...".to_string();
            emit_setup_state(app, steps, "llm", false, false, None);

            let geniex_bin = resolved_geniex_exe
                .cloned()
                .or_else(installer::find_geniex_binary)
                .unwrap_or_else(|| PathBuf::from("geniex"));
            let zip_arg = zip_to_import.clone();
            let model_id_arg = qnn_spec.model_id.to_string();
            let pull_res = tokio::task::spawn_blocking(move || {
                let mut cmd = std::process::Command::new(&geniex_bin);
                cmd.args(["pull", &model_id_arg, "--local-path"])
                    .arg(&zip_arg);
                #[cfg(target_os = "windows")]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x0800_0000);
                }
                cmd.output()
            })
            .await;

            match pull_res {
                Ok(Ok(out)) if out.status.success() => {}
                Ok(Ok(out)) => {
                    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    let msg = if !stderr.is_empty() { stderr } else { stdout };
                    return Err((
                        llm_idx,
                        format!("GenieX 导入 QNN 模型失败 ({}): {}", out.status, msg),
                    ));
                }
                Ok(Err(e)) => return Err((llm_idx, format!("执行 geniex pull 失败: {e}"))),
                Err(e) => return Err((llm_idx, format!("等待 GenieX 导入任务失败: {e}"))),
            }

            let marker_json = serde_json::json!({
                "model_id": qnn_spec.model_id,
                "chipset": chipset,
                "archive": qnn_spec.filename,
            })
            .to_string();
            std::fs::write(&qnn_marker, marker_json)
                .map_err(|e| (llm_idx, format!("写入 QNN 模型标记失败: {e}")))?;
            if remove_zip_after {
                let _ = std::fs::remove_file(&zip_to_import);
            }

            steps[llm_idx].status = "done".to_string();
            steps[llm_idx].percent = 100.0;
            steps[llm_idx].detail = format!("{} QNN 模型导入完成", qnn_spec.model_label);
        }
    } else {
        steps[llm_idx].title = format_llm_step_title(request.tier, request.backend);
        if gguf_dest.is_file()
            && std::fs::metadata(&gguf_dest)
                .map(|m| m.len() > 1_000_000)
                .unwrap_or(false)
        {
            steps[llm_idx].status = "done".to_string();
            steps[llm_idx].percent = 100.0;
            steps[llm_idx].detail = format!("{} 已就绪，跳过下载", spec.filename);
        } else if request.mirror == DownloadMirror::LocalOffline {
            return Err((llm_idx, format!("离线目录中未找到 {}", gguf_dest.display())));
        } else {
            let urls = installer::build_hf_urls(
                request.mirror,
                &request.custom_mirror_base,
                spec.hf_repo,
                spec.filename,
            );
            steps[llm_idx].detail = format!("正在下载 {}...", spec.filename);
            emit_setup_state(app, steps, "llm", false, false, None);

            installer::download_file_resumable(
                &urls,
                &gguf_dest,
                spec.size_mb as f64,
                cancel_flag,
                |pct, dl, tot, speed| {
                    steps[llm_idx].percent = pct;
                    steps[llm_idx].downloaded_mb = dl;
                    steps[llm_idx].total_mb = tot;
                    steps[llm_idx].speed_mb_s = speed;
                    steps[llm_idx].detail = format!("正在下载 {} ({:.1}/{:.1} MB)", spec.filename, dl, tot);
                    emit_setup_state(app, steps, "llm", false, false, None);
                },
            )
            .await
            .map_err(|e| (llm_idx, e))?;

            steps[llm_idx].status = "done".to_string();
            steps[llm_idx].percent = 100.0;
            steps[llm_idx].speed_mb_s = 0.0;
            steps[llm_idx].detail = format!("{} 下载完成", spec.model_label);
        }
    }

    Ok((active_model_label, active_model_path))
}

#[allow(clippy::too_many_arguments)]
async fn verify_setup_and_persist(
    app: &AppHandle,
    request: &installer::SetupRequest,
    is_cloud_setup: bool,
    is_asr_only: bool,
    include_qwen3_06b: bool,
    is_qnn: bool,
    models_dir: &Path,
    asr_dir: &Path,
    llama_exe: &Path,
    resolved_geniex_exe: Option<PathBuf>,
    active_model_label: String,
    active_model_path: String,
    spec_model_label: &str,
    cancel_flag: &AtomicBool,
    steps: &mut [installer::SetupStepProgress],
) -> Result<(), (usize, String)> {
    let verify_idx = steps
        .iter()
        .position(|s| s.id == "verify")
        .unwrap_or_else(|| steps.len().saturating_sub(1));
    steps[verify_idx].status = "active".to_string();
    steps[verify_idx].percent = 20.0;
    steps[verify_idx].detail = "正在写入引擎配置并停止旧服务...".to_string();
    emit_setup_state(app, steps, "verify", false, false, None);

    let st = app.state::<super::AppState>();
    st.engines.stop_llm_sidecar();
    st.engines.invalidate_asr();

    let active_bin_str = if is_asr_only && !include_qwen3_06b {
        String::new()
    } else if is_qnn {
        resolved_geniex_exe
            .or_else(installer::find_geniex_binary)
            .unwrap_or_else(|| PathBuf::from("geniex"))
            .to_string_lossy()
            .to_string()
    } else {
        llama_exe.to_string_lossy().to_string()
    };
    let asr_dir_str = asr_dir.to_string_lossy().to_string();
    let models_root_str = models_dir.to_string_lossy().to_string();

    let (base_url, asr_lang, effective_cloud_cfg) = st
        .bus
        .write_runtime(|rt| {
            rt.config.models_root_dir = models_root_str;
            rt.config.asr_model_dir = asr_dir_str.clone();
            rt.config.download_mirror = request.mirror;
            rt.config.custom_mirror_base = request.custom_mirror_base.clone();
            if is_asr_only {
                let keep_existing_llm = rt.config.llm_model.trim().starts_with("ai-hub-models/")
                    || (!rt.config.llm_model_path.trim().is_empty()
                        && infra::paths::resolve_workspace_or_exe_path(&rt.config.llm_model_path)
                            .is_file());
                rt.config.engine_source =
                    if request.engine_source == EngineSource::PureCode || !keep_existing_llm {
                        EngineSource::PureCode
                    } else {
                        EngineSource::Local
                    };
                rt.config.asr_engine_mode = if include_qwen3_06b {
                    AsrEngineMode::Qwen3Asr06B
                } else {
                    AsrEngineMode::SenseVoice
                };
                if include_qwen3_06b && !active_bin_str.is_empty() {
                    rt.config.llm_binary_path = active_bin_str.clone();
                }
                if !keep_existing_llm {
                    rt.config.llm_model_path = String::new();
                    rt.config.llm_model = String::new();
                    rt.config.auto_start_llm = false;
                }
                rt.config.setup_completed = true;
                rt.asr_loaded = false;
                rt.llm_ready = rt.config.engine_source == EngineSource::PureCode;
                rt.llm_server_running = false;
                storage::save_config(st.bus.data_dir(), &rt.config)
                    .map_err(|e| format!("保存配置失败: {e}"))?;
                Ok((
                    rt.config.llm_base_url.clone(),
                    rt.config.asr_language.clone(),
                    None,
                ))
            } else if is_cloud_setup {
                let mut cloud_cfg = request
                    .cloud_api
                    .clone()
                    .unwrap_or_else(|| rt.config.cloud_api.clone());
                if cloud_cfg.api_key.trim() == secrets::MASKED_KEY_SENTINEL {
                    cloud_cfg.api_key = rt.config.cloud_api.api_key.clone();
                }
                let detected = llm::detect_cloud_api(
                    &cloud_cfg.api_key,
                    &cloud_cfg.base_url,
                    cloud_cfg.api_format,
                    &cloud_cfg.model,
                );
                cloud_cfg.provider_name = detected.provider_name;
                cloud_cfg.base_url = detected.base_url;
                cloud_cfg.model = detected.model;
                rt.config.engine_source = EngineSource::Cloud;
                rt.config.cloud_privacy_acknowledged = true;
                rt.config.cloud_api = cloud_cfg.clone();
                rt.config.setup_completed = true;
                rt.asr_loaded = false;
                rt.llm_ready = false;
                rt.llm_server_running = false;
                storage::save_config(st.bus.data_dir(), &rt.config)
                    .map_err(|e| format!("保存配置失败: {e}"))?;
                Ok((
                    rt.config.llm_base_url.clone(),
                    rt.config.asr_language.clone(),
                    Some(cloud_cfg),
                ))
            } else {
                rt.config.engine_source = EngineSource::Local;
                rt.config.llm_binary_path = active_bin_str.clone();
                rt.config.llm_model_path = active_model_path.clone();
                rt.config.llm_model = active_model_label.clone();
                rt.config.auto_start_llm = true;
                if include_qwen3_06b {
                    rt.config.asr_engine_mode = AsrEngineMode::Qwen3Asr06B;
                }
                if is_qnn {
                    rt.config.llm_base_url = installer::GENIEX_DEFAULT_BASE_URL.to_string();
                } else if rt.config.llm_base_url == installer::GENIEX_DEFAULT_BASE_URL {
                    rt.config.llm_base_url = "http://127.0.0.1:18080".to_string();
                }
                rt.config.llm_tier = request.tier;
                rt.config.llm_backend = request.backend;
                rt.config.setup_completed = true;
                rt.asr_loaded = false;
                rt.llm_ready = false;
                rt.llm_server_running = false;
                storage::save_config(st.bus.data_dir(), &rt.config)
                    .map_err(|e| format!("保存配置失败: {e}"))?;
                Ok((
                    rt.config.llm_base_url.clone(),
                    rt.config.asr_language.clone(),
                    None,
                ))
            }
        })
        .map_err(|_| (verify_idx, "内部状态锁异常".to_string()))?
        .map_err(|e: String| (verify_idx, e))?;

    steps[verify_idx].percent = 45.0;
    steps[verify_idx].detail = if include_qwen3_06b {
        "正在预热 Paraformer 与 Qwen3-ASR 0.6B 语音引擎...".to_string()
    } else {
        "正在预加载语音识别引擎...".to_string()
    };
    emit_setup_state(app, steps, "verify", false, false, None);

    let (setup_asr_mode, setup_hw) = st
        .bus
        .read_runtime(|rt| (rt.config.asr_engine_mode, rt.config.hotwords.clone()))
        .map_err(|e| (verify_idx, e))?;
    if st
        .engines
        .ensure_asr_loaded(app, &st.bus, &asr_dir_str, &asr_lang, setup_asr_mode, &setup_hw)
        .is_none()
    {
        return Err((verify_idx, "语音识别模型加载失败，请检查 ASR 文件完整性".to_string()));
    }

    if is_asr_only {
        let _ = st.bus.write_runtime(|rt| {
            rt.llm_server_running = false;
            rt.llm_ready = false;
            rt.asr_loaded = true;
            rt.setup_required = false;
            rt.last_error = None;
        });
        st.bus.emit_snapshot(app);

        steps[verify_idx].status = "done".to_string();
        steps[verify_idx].percent = 100.0;
        steps[verify_idx].detail = if include_qwen3_06b {
            "Paraformer + Qwen3-ASR 0.6B 离线语音引擎已预热就绪（直出模式）".to_string()
        } else if request.paraformer_only_asr {
            "Paraformer 离线语音识别已就绪（直出模式，可随时补充云端或本地大模型）".to_string()
        } else {
            "离线语音识别已就绪（直出模式，可随时补充云端或本地大模型）".to_string()
        };
        emit_setup_state(app, steps, "verify", true, false, None);
        return Ok(());
    }

    if let Some(cloud_cfg) = effective_cloud_cfg {
        steps[verify_idx].percent = 72.0;
        steps[verify_idx].detail = format!("正在验证云端 API 连通性 ({})...", active_model_label);
        emit_setup_state(app, steps, "verify", false, false, None);

        let cloud_status = llm::test_cloud_connection(&cloud_cfg).await;
        if !cloud_status.reachable {
            return Err((verify_idx, cloud_status.message));
        }

        let _ = st.bus.write_runtime(|rt| {
            rt.llm_server_running = false;
            rt.llm_ready = true;
            rt.asr_loaded = true;
            rt.setup_required = false;
            rt.last_error = None;
        });
        st.bus.emit_snapshot(app);

        steps[verify_idx].status = "done".to_string();
        steps[verify_idx].percent = 100.0;
        steps[verify_idx].detail = cloud_status.message;
        emit_setup_state(app, steps, "verify", true, false, None);
        return Ok(());
    }

    steps[verify_idx].percent = 65.0;
    steps[verify_idx].detail = "正在拉起本地大模型推理服务...".to_string();
    emit_setup_state(app, steps, "verify", false, false, None);

    st.engines
        .restart_llm_sidecar(&active_bin_str, &active_model_path, &base_url, request.backend)
        .map_err(|e| (verify_idx, e))?;
    let _ = st.bus.write_runtime(|rt| {
        rt.llm_server_running = true;
    });

    let mut llm_ok = false;
    for attempt in 0..90 {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err((verify_idx, "用户已取消适配检查".to_string()));
        }
        let status = llm::check_health(&base_url, &active_model_label).await;
        if status.reachable {
            llm_ok = true;
            break;
        }
        steps[verify_idx].percent = 65.0 + ((attempt as f64 / 90.0) * 32.0);
        steps[verify_idx].detail = "正在加载权重至加速设备并验证 /health ...".to_string();
        emit_setup_state(app, steps, "verify", false, false, None);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }

    if !llm_ok {
        return Err((
            verify_idx,
            "大模型服务在 45 秒内未完成就绪检查（可尝试切换较轻模型或 Vulkan/CPU 后端）".to_string(),
        ));
    }

    let _ = st.bus.write_runtime(|rt| {
        rt.llm_server_running = true;
        rt.llm_ready = true;
        rt.asr_loaded = true;
        rt.setup_required = false;
        rt.last_error = None;
    });
    st.bus.emit_snapshot(app);

    steps[verify_idx].status = "done".to_string();
    steps[verify_idx].percent = 100.0;
    steps[verify_idx].detail = if include_qwen3_06b {
        format!(
            "基础组件 + Qwen3-ASR 0.6B + {} 已全部部署预热就绪",
            spec_model_label
        )
    } else {
        format!("全部组件已适配就绪（{}）", spec_model_label)
    };
    emit_setup_state(app, steps, "verify", true, false, None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blackhole_pkg_magic_and_urls_validate_cleanly() {
        assert!(is_valid_xar_pkg_header(b"xar!\x00\x1c\x00\x01"));
        assert!(!is_valid_xar_pkg_header(b"<!DOCTYPE html>"));
        let urls = blackhole_fallback_urls(DownloadMirror::CnMirror);
        assert!(urls.iter().any(|u| u.contains("BlackHole2ch") && u.ends_with(".pkg")));
    }

    #[test]
    fn initial_setup_steps_reflects_selected_tier_backend_and_cloud() {
        let s_2b = initial_setup_steps(false, false, LlmTier::Low2B, LlmBackend::Cuda);
        assert!(s_2b[3].title.contains("Qwen3-1.7B-Dictation-Polish"));
        assert!(s_2b[3].title.contains("Q6_K"));

        let s_4b = initial_setup_steps(false, false, LlmTier::Standard4B, LlmBackend::Metal);
        assert!(s_4b[3].title.contains("Qwen3.5-4B"));
        assert!(s_4b[3].title.contains("Q4_K_M"));

        let s_9b = initial_setup_steps(false, false, LlmTier::High9B, LlmBackend::Vulkan);
        assert!(s_9b[3].title.contains("Qwen3.5-9B"));
        assert!(s_9b[3].title.contains("Q4_K_M"));

        let s_npu = initial_setup_steps(false, false, LlmTier::Standard4B, LlmBackend::QnnNpu);
        assert!(s_npu[1].title.contains("GenieX"));
        assert!(s_npu[3].title.contains("Qwen3-4B-Instruct-2507"));

        let s_cloud = initial_setup_steps(true, false, LlmTier::Low2B, LlmBackend::Cuda);
        assert!(s_cloud[3].title.contains("云端大模型"));
    }

    #[test]
    fn initial_setup_steps_for_options_supports_asr_only_and_qwen3_06b() {
        let s_asr_only = initial_setup_steps_for_options(
            false,
            false,
            LlmTier::Low2B,
            LlmBackend::Cpu,
            true,
            false,
            true,
        );
        let ids: Vec<&str> = s_asr_only.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["env", "asr", "verify"]);
        assert!(s_asr_only[1].title.contains("Paraformer"));

        let s_base_06b = initial_setup_steps_for_options(
            false,
            false,
            LlmTier::Low2B,
            LlmBackend::QnnNpu,
            true,
            true,
            true,
        );
        let b06_ids: Vec<&str> = s_base_06b.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(b06_ids, vec!["env", "llama", "asr", "qwen3_06b", "verify"]);
        assert!(s_base_06b[1].title.contains("llama.cpp"));
        assert!(s_base_06b[4].title.contains("预热"));

        let s_base_17b = initial_setup_steps_for_options(
            false,
            false,
            LlmTier::Low2B,
            LlmBackend::Cuda,
            false,
            false,
            true,
        );
        let b17_ids: Vec<&str> = s_base_17b.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(b17_ids, vec!["env", "llama", "asr", "llm", "verify"]);

        let s_qwen3 = initial_setup_steps_for_options(
            false,
            true,
            LlmTier::Low2B,
            LlmBackend::Cuda,
            false,
            true,
            false,
        );
        let q_ids: Vec<&str> = s_qwen3.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(q_ids, vec!["env", "llama", "asr", "qwen3_06b", "llm", "virtual_audio", "verify"]);
        assert_eq!(find_step_idx(&s_qwen3, "qwen3_06b"), 3);
        assert_eq!(find_step_idx(&s_qwen3, "llm"), 4);
        assert_eq!(find_step_idx(&s_qwen3, "verify"), 6);

        let s_cloud_qwen = initial_setup_steps_for_options(
            true,
            false,
            LlmTier::Low2B,
            LlmBackend::Cuda,
            false,
            true,
            false,
        );
        assert!(!s_cloud_qwen.iter().any(|s| s.id == "qwen3_06b"));
    }

    #[test]
    fn weighted_overall_percent_prioritizes_large_model_steps() {
        let mut steps = initial_setup_steps_for_options(
            false,
            false,
            LlmTier::Low2B,
            LlmBackend::Cuda,
            false,
            true,
            true,
        );
        // Total weight = 3 + 12 + 15 + 28 + 34 + 8 = 100
        let env_i = find_step_idx(&steps, "env");
        let llama_i = find_step_idx(&steps, "llama");
        let asr_i = find_step_idx(&steps, "asr");
        let qwen_i = find_step_idx(&steps, "qwen3_06b");
        steps[env_i].percent = 100.0;
        let after_env = compute_weighted_overall_percent(&steps, false, false);
        assert!(after_env < 10.0, "expected env step < 10%, got {after_env}");

        steps[llama_i].percent = 100.0;
        steps[asr_i].percent = 100.0;
        steps[qwen_i].percent = 50.0;
        let mid = compute_weighted_overall_percent(&steps, false, false);
        assert!((mid - 44.0).abs() < 0.01, "expected 44.0%, got {mid}");

        let done = compute_weighted_overall_percent(&steps, true, false);
        assert_eq!(done, 100.0);
    }
}
