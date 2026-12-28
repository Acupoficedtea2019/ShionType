use super::bus::{AppEventBus, AppSnapshot};
use crate::asr::{self, AsrModelStatus, StreamingAsrEngine};
use crate::domain::{
    AsrEngineMode, CloudApiConfig, CloudApiFormat, CloudUsageSummary, EngineSource, LlmBackend,
};
use crate::infra::sidecar::{SidecarSupervisor, SidecarWaitOutcome};
use crate::{llm, llm_server, secrets, whisper_server};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Manager};

pub struct EngineSupervisor {
    llm_server: SidecarSupervisor,
    whisper_server: SidecarSupervisor,
    asr_engine: Mutex<Option<Arc<StreamingAsrEngine>>>,
    asr_load_lock: Mutex<()>,
}

impl Default for EngineSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl EngineSupervisor {
    pub fn new() -> Self {
        Self {
            llm_server: SidecarSupervisor::new(),
            whisper_server: SidecarSupervisor::new(),
            asr_engine: Mutex::new(None),
            asr_load_lock: Mutex::new(()),
        }
    }

    pub fn has_loaded_asr(&self) -> bool {
        self.asr_engine
            .lock()
            .ok()
            .is_some_and(|g| g.is_some())
    }

    pub fn invalidate_asr(&self) {
        if let Ok(mut guard) = self.asr_engine.lock() {
            *guard = None;
        }
    }

    pub fn shutdown_all(&self) {
        self.llm_server.stop();
        self.whisper_server.stop();
        self.invalidate_asr();
    }

    pub fn stop_llm_sidecar(&self) {
        self.llm_server.stop();
    }

    pub fn restart_llm_sidecar(
        &self,
        binary: &str,
        model: &str,
        base_url: &str,
        backend: LlmBackend,
    ) -> Result<(), String> {
        self.llm_server
            .restart_with(|| llm_server::spawn_llm_sidecar(binary, model, base_url, backend))
    }

    pub fn stop_whisper_sidecar(&self) {
        self.whisper_server.stop();
    }

    pub fn restart_whisper_sidecar(
        &self,
        bin_path: &Path,
        model_path: &Path,
        base_url: &str,
        use_cuda: bool,
    ) -> Result<(), String> {
        self.whisper_server.restart_with(|| {
            whisper_server::spawn_whisper_sidecar(bin_path, model_path, base_url, use_cuda)
        })
    }

    pub fn update_loaded_asr_keyterms(&self, hotwords: &[String]) {
        let engine_opt = self
            .asr_engine
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(Arc::clone));
        if let Some(engine) = engine_opt {
            engine.set_omni_keyterms(hotwords);
        }
    }

    pub fn ensure_asr_loaded(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        asr_dir: &str,
        asr_language: &str,
        engine_mode: AsrEngineMode,
        hotwords: &[String],
    ) -> Option<Arc<StreamingAsrEngine>> {
        let (omni_base_url, omni_model) = bus
            .read_runtime(|rt| {
                (
                    rt.config.asr_omni_base_url.clone(),
                    rt.config.asr_omni_model.clone(),
                )
            })
            .unwrap_or_default();
        self.ensure_asr_loaded_with_omni(
            app,
            bus,
            asr_dir,
            asr_language,
            engine_mode,
            hotwords,
            &omni_base_url,
            &omni_model,
        )
    }

    pub fn ensure_asr_loaded_with_omni(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        asr_dir: &str,
        asr_language: &str,
        engine_mode: AsrEngineMode,
        hotwords: &[String],
        omni_base_url: &str,
        omni_model: &str,
    ) -> Option<Arc<StreamingAsrEngine>> {
        let norm_lang = asr::normalize_asr_language(asr_language);
        let norm_omni_url = omni_base_url.trim();
        let norm_omni_model = omni_model.trim();
        let cached = self.asr_engine.lock().ok().and_then(|guard| {
            guard.as_ref().and_then(|existing| {
                (existing.language == norm_lang
                    && existing.engine_mode == engine_mode
                    && existing.omni_base_url == norm_omni_url
                    && existing.omni_model == norm_omni_model)
                    .then(|| Arc::clone(existing))
            })
        });
        if let Some(existing) = cached {
            existing.set_omni_keyterms(hotwords);
            return Some(existing);
        }

        let _load_guard = self.asr_load_lock.lock().ok()?;
        let cached_after_lock = self.asr_engine.lock().ok().and_then(|guard| {
            guard.as_ref().and_then(|existing| {
                (existing.language == norm_lang
                    && existing.engine_mode == engine_mode
                    && existing.omni_base_url == norm_omni_url
                    && existing.omni_model == norm_omni_model)
                    .then(|| Arc::clone(existing))
            })
        });
        if let Some(existing) = cached_after_lock {
            existing.set_omni_keyterms(hotwords);
            return Some(existing);
        }

        if norm_omni_url.is_empty() && !asr::check_asr_models_for_mode(asr_dir, engine_mode).ready {
            return None;
        }

        let hw_csv = asr::build_qwen3_hotwords_csv(hotwords);
        match StreamingAsrEngine::load_for_mode_with_omni(
            asr_dir,
            norm_lang,
            engine_mode,
            &hw_csv,
            norm_omni_url,
            norm_omni_model,
        ) {
            Ok(engine) => {
                engine.set_omni_keyterms(hotwords);
                let arc = Arc::new(engine);
                if let Ok(mut guard) = self.asr_engine.lock() {
                    *guard = Some(Arc::clone(&arc));
                }
                let _ = bus.write_runtime(|rt| {
                    rt.asr_loaded = true;
                });
                bus.emit_snapshot(app);
                Some(arc)
            }
            Err(err) => {
                let _ = bus.write_runtime(|rt| {
                    rt.last_error = Some(err);
                });
                bus.emit_snapshot(app);
                None
            }
        }
    }

    pub fn reload_asr_engine(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Result<AppSnapshot, String> {
        let (asr_dir, asr_lang, asr_mode, hotwords, omni_url, omni_model) =
            bus.read_runtime(|rt| {
                (
                    rt.config.asr_model_dir.clone(),
                    rt.config.asr_language.clone(),
                    rt.config.asr_engine_mode,
                    rt.config.hotwords.clone(),
                    rt.config.asr_omni_base_url.clone(),
                    rt.config.asr_omni_model.clone(),
                )
            })?;
        self.invalidate_asr();
        let loaded = self
            .ensure_asr_loaded_with_omni(
                app,
                bus,
                &asr_dir,
                &asr_lang,
                asr_mode,
                &hotwords,
                &omni_url,
                &omni_model,
            )
            .is_some();
        let snap = bus.write_runtime(|rt| {
            rt.asr_loaded = loaded;
            rt.snapshot()
        })?;
        bus.emit_snapshot(app);
        Ok(snap)
    }

    pub fn check_asr_status(&self, bus: &AppEventBus) -> Result<AsrModelStatus, String> {
        let (dir, mode) =
            bus.read_runtime(|rt| (rt.config.asr_model_dir.clone(), rt.config.asr_engine_mode))?;
        Ok(asr::check_asr_models_for_mode(&dir, mode))
    }

    pub fn spawn_llm_readiness_watcher(app: AppHandle, base_url: String, model: String) {
        tauri::async_runtime::spawn(async move {
            let st = app.state::<super::AppState>();
            let outcome = st
                .engines
                .llm_server
                .wait_until_healthy(60, Duration::from_millis(500), || {
                    let base = base_url.clone();
                    let mdl = model.clone();
                    async move { llm::check_health(&base, &mdl).await.reachable }
                })
                .await;
            match outcome {
                SidecarWaitOutcome::Ready => {
                    let _ = st.bus.write_runtime(|rt| {
                        rt.llm_server_running = true;
                        rt.llm_ready = true;
                    });
                    st.bus.emit_snapshot(&app);
                }
                SidecarWaitOutcome::ProcessExited => {
                    let _ = st.bus.write_runtime(|rt| {
                        rt.llm_server_running = false;
                        rt.llm_ready = false;
                    });
                    st.bus.emit_snapshot(&app);
                }
                SidecarWaitOutcome::TimedOut => {}
            }
        });
    }

    pub fn spawn_whisper_readiness_watcher(app: AppHandle, base_url: String) {
        tauri::async_runtime::spawn(async move {
            let st = app.state::<super::AppState>();
            let outcome = st
                .engines
                .whisper_server
                .wait_until_healthy(75, Duration::from_millis(400), || {
                    let base = base_url.clone();
                    async move { whisper_server::check_whisper_health(&base).await }
                })
                .await;
            match outcome {
                SidecarWaitOutcome::Ready => {
                    let _ = st.bus.write_runtime(|rt| {
                        rt.whisper_server_running = true;
                        rt.whisper_ready = true;
                        rt.last_error = None;
                    });
                    st.bus.emit_snapshot(&app);
                }
                SidecarWaitOutcome::ProcessExited => {
                    let _ = st.bus.write_runtime(|rt| {
                        rt.whisper_server_running = false;
                        rt.whisper_ready = false;
                        rt.last_error = Some(
                            "whisper-server 启动后异常退出，请查看 whisper-server.log"
                                .to_string(),
                        );
                    });
                    st.bus.emit_snapshot(&app);
                }
                SidecarWaitOutcome::TimedOut => {}
            }
        });
    }

    pub fn start_llm_server(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Result<AppSnapshot, String> {
        let (bin, model, url, backend) = bus.read_runtime(|rt| {
            (
                rt.config.llm_binary_path.clone(),
                rt.config.llm_model_path.clone(),
                rt.config.llm_base_url.clone(),
                rt.config.llm_backend,
            )
        })?;

        let spawned = self
            .llm_server
            .ensure_running_with(|| llm_server::spawn_llm_sidecar(&bin, &model, &url, backend))?;
        if !spawned {
            let snap = bus.write_runtime(|rt| {
                rt.llm_server_running = true;
                rt.snapshot()
            })?;
            bus.emit_snapshot(app);
            return Ok(snap);
        }

        let snap = bus.write_runtime(|rt| {
            rt.llm_server_running = true;
            rt.llm_ready = false;
            rt.last_error = None;
            rt.snapshot()
        })?;
        bus.emit_snapshot(app);
        Self::spawn_llm_readiness_watcher(app.clone(), url, model);
        Ok(snap)
    }

    pub fn stop_llm_server(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Result<AppSnapshot, String> {
        self.llm_server.stop();
        let snap = bus.write_runtime(|rt| {
            rt.llm_server_running = false;
            rt.llm_ready = false;
            rt.snapshot()
        })?;
        bus.emit_snapshot(app);
        Ok(snap)
    }

    pub async fn check_llm_health(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Result<llm::LlmHealthStatus, String> {
        let (engine_source, cloud_api, base_url, model) = bus.read_runtime(|rt| {
            (
                rt.config.engine_source,
                rt.config.cloud_api.clone(),
                rt.config.llm_base_url.clone(),
                rt.config.llm_model.clone(),
            )
        })?;

        if engine_source == EngineSource::PureCode {
            let status = llm::LlmHealthStatus {
                reachable: true,
                status_code: Some(200),
                message: "内置纯代码极速引擎已就绪（<1ms · 0 显存 · 16 场景启发式纠偏）".to_string(),
                base_url: "builtin://shion-hl-pure-code".to_string(),
                model: "Shion-HL-PureCode".to_string(),
            };
            let changed = bus.write_runtime(|rt| {
                let prev = rt.llm_ready;
                rt.llm_ready = true;
                rt.llm_server_running = false;
                prev != rt.llm_ready
            })?;
            if changed {
                bus.emit_snapshot(app);
            }
            return Ok(status);
        }

        if engine_source == EngineSource::Cloud {
            let detected = llm::detect_cloud_api(
                &cloud_api.api_key,
                &cloud_api.base_url,
                cloud_api.api_format,
                &cloud_api.model,
            );
            let has_key = !cloud_api.api_key.trim().is_empty();
            let format_label = match detected.resolved_format {
                CloudApiFormat::Anthropic => "Anthropic",
                CloudApiFormat::Openai | CloudApiFormat::Auto => "OpenAI",
            };
            let status = llm::LlmHealthStatus {
                reachable: has_key,
                status_code: has_key.then_some(200),
                message: if has_key {
                    format!(
                        "云端引擎已就绪：{} ({} · {})",
                        detected.provider_name, format_label, detected.model
                    )
                } else {
                    "云端引擎已选中，请填入 API Key".to_string()
                },
                base_url: detected.base_url,
                model: detected.model,
            };
            let changed = bus.write_runtime(|rt| {
                let prev = rt.llm_ready;
                rt.llm_ready = has_key;
                prev != rt.llm_ready
            })?;
            if changed {
                bus.emit_snapshot(app);
            }
            return Ok(status);
        }

        let status = llm::check_health(&base_url, &model).await;
        let changed = bus.write_runtime(|rt| {
            let prev = rt.llm_ready;
            rt.llm_ready = status.reachable;
            if status.reachable {
                rt.llm_server_running = true;
            }
            prev != rt.llm_ready
        })?;
        if changed {
            bus.emit_snapshot(app);
        }
        Ok(status)
    }

    pub fn get_cloud_usage_summary(&self, bus: &AppEventBus) -> Result<CloudUsageSummary, String> {
        let (provider, model) = bus.read_runtime(|rt| {
            let det = llm::detect_cloud_api(
                &rt.config.cloud_api.api_key,
                &rt.config.cloud_api.base_url,
                rt.config.cloud_api.api_format,
                &rt.config.cloud_api.model,
            );
            (det.provider_name, det.model)
        })?;
        Ok(crate::cloud_usage::get_summary(&provider, &model))
    }

    pub fn reset_cloud_usage(&self, bus: &AppEventBus) -> Result<CloudUsageSummary, String> {
        let (provider, model) = bus.read_runtime(|rt| {
            let det = llm::detect_cloud_api(
                &rt.config.cloud_api.api_key,
                &rt.config.cloud_api.base_url,
                rt.config.cloud_api.api_format,
                &rt.config.cloud_api.model,
            );
            (det.provider_name, det.model)
        })?;
        Ok(crate::cloud_usage::reset_usage(&provider, &model))
    }

    pub fn set_cloud_usage_rates(
        &self,
        bus: &AppEventBus,
        input_per_m: Option<f64>,
        output_per_m: Option<f64>,
        currency: String,
    ) -> Result<CloudUsageSummary, String> {
        let (provider, model) = bus.read_runtime(|rt| {
            let det = llm::detect_cloud_api(
                &rt.config.cloud_api.api_key,
                &rt.config.cloud_api.base_url,
                rt.config.cloud_api.api_format,
                &rt.config.cloud_api.model,
            );
            (det.provider_name, det.model)
        })?;
        Ok(crate::cloud_usage::set_custom_rates(
            input_per_m,
            output_per_m,
            currency,
            &provider,
            &model,
        ))
    }

    pub fn detect_cloud_api_config(
        &self,
        bus: &AppEventBus,
        mut api_key: String,
        base_url: String,
        api_format: CloudApiFormat,
        model: String,
    ) -> llm::DetectedCloudEndpoint {
        if api_key.trim() == secrets::MASKED_KEY_SENTINEL {
            if let Ok(saved) = bus.read_runtime(|rt| rt.config.cloud_api.api_key.clone()) {
                api_key = saved;
            }
        }
        llm::detect_cloud_api(&api_key, &base_url, api_format, &model)
    }

    pub async fn test_cloud_api_connection(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        mut cloud_api: CloudApiConfig,
    ) -> Result<llm::LlmHealthStatus, String> {
        if cloud_api.api_key.trim() == secrets::MASKED_KEY_SENTINEL {
            if let Ok(saved) = bus.read_runtime(|rt| rt.config.cloud_api.api_key.clone()) {
                cloud_api.api_key = saved;
            }
        }
        let status = llm::test_cloud_connection(&cloud_api).await;
        let is_cloud = bus
            .read_runtime(|rt| rt.config.engine_source == EngineSource::Cloud)
            .unwrap_or(false);
        if is_cloud {
            let _ = bus.write_runtime(|rt| {
                rt.llm_ready = status.reachable;
            });
            bus.emit_snapshot(app);
        }
        Ok(status)
    }

    pub async fn check_whisper_status(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Result<whisper_server::WhisperStatus, String> {
        let cfg = bus.read_runtime(|rt| rt.config.clone())?;
        let (bin_path, model_path) = whisper_server::resolve_whisper_paths(&cfg);
        let binary_present = bin_path.is_file();
        let model_present = model_path.is_file();
        let installed = binary_present && model_present;
        let cuda_ready = if cfg!(target_os = "macos") {
            std::env::consts::ARCH == "aarch64"
        } else {
            bin_path
                .parent()
                .map(|p| p.join("ggml-cuda.dll").is_file())
                .unwrap_or(false)
        };
        let alive = self.whisper_server.is_alive();
        let reachable = if installed {
            whisper_server::check_whisper_health(&cfg.whisper_server_url).await
        } else {
            false
        };

        let changed = bus.write_runtime(|rt| {
            let prev_run = rt.whisper_server_running;
            let prev_ready = rt.whisper_ready;
            rt.whisper_server_running = alive || reachable;
            rt.whisper_ready = reachable;
            prev_run != rt.whisper_server_running || prev_ready != rt.whisper_ready
        })?;
        if changed {
            bus.emit_snapshot(app);
        }

        let message = if reachable {
            if cuda_ready {
                "Whisper-Large-v3-Turbo 在线（GPU CUDA / Metal 加速 + 原生热词）".to_string()
            } else {
                "Whisper-Large-v3-Turbo 在线（CPU 推理 + 原生热词）".to_string()
            }
        } else if alive {
            "正在加载 Whisper-Large-v3-Turbo 权重...".to_string()
        } else if installed {
            "Whisper-Large-v3-Turbo 已安装，服务未启动".to_string()
        } else {
            "尚未安装 Whisper-Large-v3-Turbo 可选高精度识别包".to_string()
        };

        Ok(whisper_server::WhisperStatus {
            installed,
            binary_present,
            model_present,
            binary_path: bin_path.to_string_lossy().to_string(),
            model_path: model_path.to_string_lossy().to_string(),
            cuda_ready,
            server_running: alive || reachable,
            server_reachable: reachable,
            message,
        })
    }

    pub fn start_whisper_server(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Result<AppSnapshot, String> {
        let cfg = bus.read_runtime(|rt| rt.config.clone())?;
        let (bin_path, model_path) = whisper_server::resolve_whisper_paths(&cfg);
        let has_cuda_dll = bin_path
            .parent()
            .is_some_and(|d| d.join("ggml-cuda.dll").is_file());
        let use_gpu = cfg!(target_os = "macos")
            || (cfg!(target_os = "windows")
                && std::env::consts::ARCH == "x86_64"
                && (cfg.llm_backend == LlmBackend::Cuda || has_cuda_dll));

        let spawned = self.whisper_server.ensure_running_with(|| {
            whisper_server::spawn_whisper_sidecar(
                &bin_path,
                &model_path,
                &cfg.whisper_server_url,
                use_gpu,
            )
        })?;
        if !spawned {
            let snap = bus.write_runtime(|rt| {
                rt.whisper_server_running = true;
                rt.snapshot()
            })?;
            bus.emit_snapshot(app);
            return Ok(snap);
        }

        let snap = bus.write_runtime(|rt| {
            rt.whisper_server_running = true;
            rt.whisper_ready = false;
            rt.last_error = None;
            rt.snapshot()
        })?;
        bus.emit_snapshot(app);
        Self::spawn_whisper_readiness_watcher(app.clone(), cfg.whisper_server_url);
        Ok(snap)
    }

    pub fn stop_whisper_server(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
    ) -> Result<AppSnapshot, String> {
        self.whisper_server.stop();
        let snap = bus.write_runtime(|rt| {
            rt.whisper_server_running = false;
            rt.whisper_ready = false;
            rt.snapshot()
        })?;
        bus.emit_snapshot(app);
        Ok(snap)
    }

    pub fn handle_asr_mode_switch(
        &self,
        app: AppHandle,
        bus: &AppEventBus,
        new_asr_mode: AsrEngineMode,
        cfg_snapshot: crate::domain::AppConfig,
    ) {
        match new_asr_mode {
            AsrEngineMode::WhisperTurbo => {
                std::thread::spawn(move || {
                    let (bin_path, model_path) = whisper_server::resolve_whisper_paths(&cfg_snapshot);
                    if bin_path.is_file() && model_path.is_file() {
                        let use_gpu = cfg_snapshot.llm_backend == LlmBackend::Cuda
                            || cfg!(target_os = "macos");
                        let st = app.state::<super::AppState>();
                        if let Ok(true) = st.engines.whisper_server.ensure_running_with(|| {
                            whisper_server::spawn_whisper_sidecar(
                                &bin_path,
                                &model_path,
                                &cfg_snapshot.whisper_server_url,
                                use_gpu,
                            )
                        }) {
                            let _ = st.bus.write_runtime(|rt| {
                                rt.whisper_server_running = true;
                                rt.whisper_ready = false;
                            });
                            st.bus.emit_snapshot(&app);
                            Self::spawn_whisper_readiness_watcher(
                                app.clone(),
                                cfg_snapshot.whisper_server_url.clone(),
                            );
                        }
                    }
                });
            }
            AsrEngineMode::SenseVoice
            | AsrEngineMode::Qwen3Asr06B
            | AsrEngineMode::Qwen3Asr17B => {
                self.whisper_server.stop();
                let _ = bus.write_runtime(|rt| {
                    rt.whisper_server_running = false;
                    rt.whisper_ready = false;
                });
                bus.emit_snapshot(&app);
            }
        }
    }

    pub fn spawn_boot_warmup(app: AppHandle, warmup_cfg: crate::domain::AppConfig) {
        std::thread::spawn(move || {
            let st = app.state::<super::AppState>();
            let _ = st.engines.ensure_asr_loaded_with_omni(
                &app,
                &st.bus,
                &warmup_cfg.asr_model_dir,
                &warmup_cfg.asr_language,
                warmup_cfg.asr_engine_mode,
                &warmup_cfg.hotwords,
                &warmup_cfg.asr_omni_base_url,
                &warmup_cfg.asr_omni_model,
            );

            if warmup_cfg.asr_engine_mode == AsrEngineMode::WhisperTurbo {
                let (w_bin, w_model) = whisper_server::resolve_whisper_paths(&warmup_cfg);
                if w_bin.is_file() && w_model.is_file() {
                    let w_up = tauri::async_runtime::block_on(
                        whisper_server::check_whisper_health(&warmup_cfg.whisper_server_url),
                    );
                    if w_up {
                        let _ = st.bus.write_runtime(|rt| {
                            rt.whisper_server_running = true;
                            rt.whisper_ready = true;
                        });
                        st.bus.emit_snapshot(&app);
                    } else {
                        let has_cuda_dll = w_bin
                            .parent()
                            .is_some_and(|d| d.join("ggml-cuda.dll").is_file());
                        let use_gpu = cfg!(target_os = "macos")
                            || (cfg!(target_os = "windows")
                                && std::env::consts::ARCH == "x86_64"
                                && (warmup_cfg.llm_backend == LlmBackend::Cuda || has_cuda_dll));
                        if let Ok(true) = st.engines.whisper_server.ensure_running_with(|| {
                            whisper_server::spawn_whisper_sidecar(
                                &w_bin,
                                &w_model,
                                &warmup_cfg.whisper_server_url,
                                use_gpu,
                            )
                        }) {
                            let _ = st.bus.write_runtime(|rt| {
                                rt.whisper_server_running = true;
                                rt.whisper_ready = false;
                            });
                            st.bus.emit_snapshot(&app);
                            Self::spawn_whisper_readiness_watcher(
                                app.clone(),
                                warmup_cfg.whisper_server_url.clone(),
                            );
                        }
                    }
                }
            }

            if warmup_cfg.engine_source == EngineSource::PureCode {
                let _ = st.bus.write_runtime(|rt| {
                    rt.llm_ready = true;
                    rt.llm_server_running = false;
                });
                st.bus.emit_snapshot(&app);
            } else if warmup_cfg.engine_source == EngineSource::Cloud {
                let cloud_ready = !warmup_cfg.cloud_api.api_key.trim().is_empty();
                let _ = st.bus.write_runtime(|rt| {
                    rt.llm_ready = cloud_ready;
                    rt.llm_server_running = false;
                });
                st.bus.emit_snapshot(&app);
            } else if warmup_cfg.auto_start_llm {
                let already_up = tauri::async_runtime::block_on(llm::check_health(
                    &warmup_cfg.llm_base_url,
                    &warmup_cfg.llm_model,
                ))
                .reachable;

                if already_up {
                    let _ = st.bus.write_runtime(|rt| {
                        rt.llm_server_running = true;
                        rt.llm_ready = true;
                    });
                    st.bus.emit_snapshot(&app);
                } else if let Ok(true) = st.engines.llm_server.ensure_running_with(|| {
                    llm_server::spawn_llm_sidecar(
                        &warmup_cfg.llm_binary_path,
                        &warmup_cfg.llm_model_path,
                        &warmup_cfg.llm_base_url,
                        warmup_cfg.llm_backend,
                    )
                }) {
                    let _ = st.bus.write_runtime(|rt| {
                        rt.llm_server_running = true;
                        rt.llm_ready = false;
                    });
                    st.bus.emit_snapshot(&app);
                    Self::spawn_llm_readiness_watcher(
                        app.clone(),
                        warmup_cfg.llm_base_url.clone(),
                        warmup_cfg.llm_model.clone(),
                    );
                }
            }
        });
    }
}

#[tauri::command]
pub async fn test_omni_asr_connection(
    base_url: String,
    model: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        crate::qwen3_asr_server::probe_sglang_omni_endpoint(&base_url, &model)
    })
    .await
    .map_err(|e| format!("测试 sglang-omni 连接任务失败: {e}"))?
}
