use super::bus::AppEventBus;
use crate::domain::{
    EngineSource, MeetingLiveState, MeetingMode, MeetingRecord, MeetingStatus, MeetingUtterance,
    RecordScope,
};
use crate::meeting::{self, MeetingRecorderHandle, MeetingRecordSummary};
use crate::llm;
#[cfg(target_os = "macos")]
use crate::platform;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingHotkeyIntent {
    OfflineToggle,
    OnlineToggle,
    PauseToggle,
}

struct AtomicFlagResetGuard<'a>(&'a AtomicBool);
impl Drop for AtomicFlagResetGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub struct MeetingService {
    recorder: Mutex<Option<MeetingRecorderHandle>>,
    processing: AtomicBool,
    transitioning: AtomicBool,
}

impl Default for MeetingService {
    fn default() -> Self {
        Self::new()
    }
}

impl MeetingService {
    pub fn new() -> Self {
        Self {
            recorder: Mutex::new(None),
            processing: AtomicBool::new(false),
            transitioning: AtomicBool::new(false),
        }
    }

    pub fn has_active_recorder(&self) -> bool {
        self.recorder
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
    }

    pub fn shutdown_recorder(&self) {
        if let Ok(mut mr) = self.recorder.lock() {
            if let Some(rec) = mr.take() {
                let _ = rec.stop();
            }
        }
    }

    pub fn get_meeting_state(&self, bus: &AppEventBus) -> MeetingLiveState {
        bus.read_runtime(|rt| rt.meeting.clone())
            .unwrap_or_default()
    }

    pub fn start_meeting(
        &self,
        app: &AppHandle,
        mode: MeetingMode,
    ) -> Result<MeetingLiveState, String> {
        let st = app.state::<super::AppState>();
        st.bus.mark_user_activity();
        if self.processing.load(Ordering::SeqCst) {
            return Err("上一场会议正在做声纹分离或纪要整理，请稍候".to_string());
        }
        if self
            .recorder
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false)
        {
            return Err("会议正在录制中".to_string());
        }

        let (preferred_mic, start_scope, asr_dir, asr_lang, asr_mode, hotwords) =
            st.bus.read_runtime(|rt| {
                let ep = llm::resolve_active_endpoint(&rt.config);
                let scope = RecordScope::from_engine_source(if ep.is_cloud {
                    EngineSource::Cloud
                } else {
                    EngineSource::Local
                });
                (
                    rt.config.selected_mic.clone(),
                    scope,
                    rt.config.asr_model_dir.clone(),
                    rt.config.asr_language.clone(),
                    rt.config.asr_engine_mode,
                    rt.config.hotwords.clone(),
                )
            })?;

        #[cfg(target_os = "macos")]
        {
            match platform::microphone_permission_status() {
                "not_determined" => {
                    platform::request_microphone_permission();
                    return Err(
                        "已弹出 macOS 麦克风权限请求，请在系统弹窗中点击「允许」后再次尝试"
                            .to_string(),
                    );
                }
                "denied" | "restricted" => {
                    return Err(
                        "macOS 未授予 ShionType 麦克风权限，请在「系统设置 → 隐私与安全性 → 麦克风」中勾选 ShionType（覆盖更新后请先点「-」移除旧条目再重新添加）".to_string(),
                    );
                }
                _ => {}
            }
        }

        let preview_asr = st.engines.ensure_asr_loaded(
            app,
            &st.bus,
            &asr_dir,
            &asr_lang,
            asr_mode,
            &hotwords,
        );
        let session_id = meeting::new_meeting_session_id();
        let session_dir =
            meeting::scoped_meetings_dir(st.repo.meetings_dir(), start_scope).join(&session_id);
        let rec = MeetingRecorderHandle::start(
            app.clone(),
            mode,
            session_id.clone(),
            session_dir,
            preferred_mic,
            preview_asr,
        )?;

        {
            let mut guard = self
                .recorder
                .lock()
                .map_err(|_| "meeting recorder lock poisoned".to_string())?;
            *guard = Some(rec);
        }

        let live = st.bus.write_runtime(|rt| {
            rt.meeting = MeetingLiveState {
                status: MeetingStatus::Recording,
                mode: Some(mode),
                session_id: Some(session_id),
                elapsed_sec: 0,
                progress_percent: 0.0,
                progress_detail: match mode {
                    MeetingMode::OfflineMic => "正在录制线下会议（单麦克风）...".to_string(),
                    MeetingMode::OnlineDual => {
                        "正在录制线上会议（麦克风 + 系统内录）...".to_string()
                    }
                },
                live_preview: String::new(),
                current_record: rt.meeting.current_record.clone(),
                error_message: None,
            };
            rt.meeting.clone()
        })?;

        st.bus.emit_meeting_state(app);
        st.bus.show_overlay(app, true);
        Ok(live)
    }

    pub fn stop_meeting(&self, app: &AppHandle) -> Result<MeetingLiveState, String> {
        let st = app.state::<super::AppState>();
        let recorder = {
            let mut guard = self
                .recorder
                .lock()
                .map_err(|_| "meeting recorder lock poisoned".to_string())?;
            guard.take()
        };

        let Some(rec) = recorder else {
            return Err("当前没有正在录制的会议".to_string());
        };

        let stop_info = rec.stop();
        st.bus.mark_user_activity();
        self.processing.store(true, Ordering::SeqCst);

        let cancel_flag = st.assets.setup_cancel_flag();
        let logs_dir = st.repo.logs_dir().to_path_buf();
        let meetings_dir = st.repo.meetings_dir().to_path_buf();

        let (
            asr_dir,
            asr_lang,
            asr_mode,
            mirror,
            custom_mirror,
            endpoint,
            custom_meeting_prompt,
            asr_hotwords,
            llm_hotwords,
            meeting_scope,
            live_snap,
        ) = st.bus.write_runtime(|rt| {
            rt.meeting.status = MeetingStatus::DownloadingModels;
            rt.meeting.elapsed_sec = stop_info.duration_sec;
            rt.meeting.progress_percent = 5.0;
            rt.meeting.progress_detail = "正在检查声纹分离模型...".to_string();
            rt.meeting.error_message = None;
            let ep = llm::resolve_active_endpoint(&rt.config);
            let llm_hw = llm::scoped_hotwords(&rt.config, ep.is_cloud).to_vec();
            let scope = RecordScope::from_engine_source(if ep.is_cloud {
                EngineSource::Cloud
            } else {
                EngineSource::Local
            });
            (
                rt.config.asr_model_dir.clone(),
                rt.config.asr_language.clone(),
                rt.config.asr_engine_mode,
                rt.config.download_mirror,
                rt.config.custom_mirror_base.clone(),
                ep,
                rt.config.system_prompts.meeting_minutes.clone(),
                rt.config.hotwords.clone(),
                llm_hw,
                scope,
                rt.meeting.clone(),
            )
        })?;
        st.bus.emit_meeting_state(app);

        let app_clone = app.clone();
        let final_meeting_dir =
            meeting::scoped_meetings_dir(&meetings_dir, meeting_scope).join(&stop_info.session_id);
        tauri::async_runtime::spawn(async move {
            let st_proc = app_clone.state::<super::AppState>();
            let _proc_guard = AtomicFlagResetGuard(&st_proc.meeting.processing);

            // Checkpoint 1: Persist a recoverable draft record IMMEDIATELY before diarization/ASR/LLM,
            // keeping raw WAVs intact on disk so long meetings (10-30+ min) can never vanish.
            let created_at = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
            let title_prefix = match stop_info.mode {
                MeetingMode::OfflineMic => "线下会议",
                MeetingMode::OnlineDual => "线上会议",
            };
            let fallback_title = format!("{title_prefix} {created_at}");
            let mut draft_record = meeting::build_recoverable_draft_record(
                &stop_info.session_id,
                stop_info.mode,
                &created_at,
                stop_info.duration_sec,
                "> 会议录音已安全保存，正在后台声纹分离与转写...",
            );
            if let Err(e) = meeting::save_meeting_record_vault(
                &meetings_dir,
                meeting_scope,
                &logs_dir,
                &mut draft_record,
            ) {
                st_proc
                    .bus
                    .append_diag(&format!("[meeting] checkpoint-1 draft save warning: {e}"));
            }

            let diar_dir = meeting::resolve_diarization_dir(&asr_dir);
            let app_dl = app_clone.clone();
            let diar_models = meeting::ensure_diarization_models(
                &diar_dir,
                mirror,
                &custom_mirror,
                &cancel_flag,
                |pct, msg| {
                    app_dl
                        .state::<super::AppState>()
                        .bus
                        .update_meeting_progress(
                            &app_dl,
                            MeetingStatus::DownloadingModels,
                            5.0 + pct * 0.20,
                            msg,
                        );
                },
            )
            .await;
            if let Err(ref e) = diar_models {
                app_clone.state::<super::AppState>().bus.append_diag(&format!(
                    "[meeting] diarization models unavailable ({e}), falling back to VAD turn segmentation"
                ));
            }

            app_clone
                .state::<super::AppState>()
                .bus
                .update_meeting_progress(
                    &app_clone,
                    MeetingStatus::Diarizing,
                    28.0,
                    "正在加载语音识别引擎与音频轨道...".to_string(),
                );

            let app_asr = app_clone.clone();
            let asr_dir_clone = asr_dir.clone();
            let asr_lang_clone = asr_lang.clone();
            let hw_for_meeting = asr_hotwords.clone();
            let asr_opt = tokio::task::spawn_blocking(move || {
                let st_a = app_asr.state::<super::AppState>();
                st_a.engines.ensure_asr_loaded(
                    &app_asr,
                    &st_a.bus,
                    &asr_dir_clone,
                    &asr_lang_clone,
                    asr_mode,
                    &hw_for_meeting,
                )
            })
            .await
            .ok()
            .flatten();

            let Some(asr_engine) = asr_opt else {
                let _ = meeting::encrypt_meeting_audio_files_if_vault(
                    &logs_dir,
                    &final_meeting_dir,
                    &stop_info.mic_wav,
                    stop_info.sys_wav.as_deref(),
                );
                fail_meeting_pipeline(
                    &app_clone,
                    "语音识别引擎未就绪，请先在向导或引擎设置中下载 ASR 模型".to_string(),
                );
                return;
            };

            let mode = stop_info.mode;
            let mic_wav = stop_info.mic_wav.clone();
            let sys_wav = stop_info.sys_wav.clone();
            let app_diar = app_clone.clone();
            let asr_for_diar = Arc::clone(&asr_engine);
            let diar_models_ok = diar_models.ok();

            let diar_res = tokio::task::spawn_blocking(
                move || -> Result<(Vec<meeting::RawSpeakerTurn>, Vec<f32>, Option<Vec<f32>>), String> {
                    let mic_samples = meeting::read_wav_16k_f32(&mic_wav)?;
                    let sys_samples = sys_wav.as_ref().and_then(|sp| {
                        match meeting::read_wav_16k_f32(sp) {
                            Ok(s) => Some(s),
                            Err(err) => {
                                app_diar.state::<super::AppState>().bus.append_diag(&format!(
                                    "[meeting] sys.wav read fallback to mic-only ({err})"
                                ));
                                None
                            }
                        }
                    });
                    let vad_path = asr_for_diar.vad_model_path();

                    let turns = match (mode, diar_models_ok) {
                        (MeetingMode::OfflineMic, Some((seg_model, emb_model))) => {
                            let app_cb = app_diar.clone();
                            match meeting::diarize_samples(
                                &mic_samples,
                                &seg_model,
                                &emb_model,
                                "spk",
                                "说话人",
                                true,
                                move |ratio| {
                                    app_cb
                                        .state::<super::AppState>()
                                        .bus
                                        .update_meeting_progress(
                                            &app_cb,
                                            MeetingStatus::Diarizing,
                                            30.0 + ratio * 22.0,
                                            format!("正在做离线声纹分离 ({:.0}%)...", ratio * 100.0),
                                        );
                                },
                            ) {
                                Ok(raw) => meeting::merge_and_sort_turns(raw, 1.2, 22.0),
                                Err(err) => {
                                    app_diar.state::<super::AppState>().bus.append_diag(&format!(
                                        "[meeting] offline diarization fallback to VAD ({err})"
                                    ));
                                    meeting::merge_and_sort_turns(
                                        meeting::segment_fallback_turns(
                                            &mic_samples,
                                            vad_path,
                                            "spk",
                                            "说话人 1",
                                        ),
                                        1.2,
                                        22.0,
                                    )
                                }
                            }
                        }
                        (MeetingMode::OfflineMic, None) => meeting::merge_and_sort_turns(
                            meeting::segment_fallback_turns(
                                &mic_samples,
                                vad_path,
                                "spk",
                                "说话人 1",
                            ),
                            1.2,
                            22.0,
                        ),
                        (MeetingMode::OnlineDual, Some((seg_model, emb_model))) => {
                            let sys_ref = sys_samples.as_deref().unwrap_or(&[]);
                            let app_cb = app_diar.clone();
                            let mut remote_turns = match meeting::diarize_samples(
                                sys_ref,
                                &seg_model,
                                &emb_model,
                                "remote",
                                "参会人",
                                false,
                                move |ratio| {
                                    app_cb
                                        .state::<super::AppState>()
                                        .bus
                                        .update_meeting_progress(
                                            &app_cb,
                                            MeetingStatus::Diarizing,
                                            30.0 + ratio * 20.0,
                                            format!(
                                                "正在分离线上参会人声纹 ({:.0}%)...",
                                                ratio * 100.0
                                            ),
                                        );
                                },
                            ) {
                                Ok(t) => t,
                                Err(err) => {
                                    app_diar.state::<super::AppState>().bus.append_diag(&format!(
                                        "[meeting] online remote diarization fallback ({err})"
                                    ));
                                    meeting::segment_fallback_turns(
                                        sys_ref,
                                        vad_path,
                                        "remote",
                                        "参会人 1",
                                    )
                                }
                            };
                            let mut mic_turns = meeting::segment_mic_turns(&mic_samples, vad_path);
                            remote_turns.append(&mut mic_turns);
                            meeting::merge_and_sort_turns(remote_turns, 1.2, 22.0)
                        }
                        (MeetingMode::OnlineDual, None) => {
                            let sys_ref = sys_samples.as_deref().unwrap_or(&[]);
                            let mut remote_turns = meeting::segment_fallback_turns(
                                sys_ref,
                                vad_path,
                                "remote",
                                "参会人 1",
                            );
                            let mut mic_turns = meeting::segment_mic_turns(&mic_samples, vad_path);
                            remote_turns.append(&mut mic_turns);
                            meeting::merge_and_sort_turns(remote_turns, 1.2, 22.0)
                        }
                    };

                    Ok((turns, mic_samples, sys_samples))
                },
            )
            .await;

            let (turns, mic_samples, sys_samples) = match diar_res {
                Ok(Ok(v)) => v,
                Ok(Err(e)) => {
                    let _ = meeting::encrypt_meeting_audio_files_if_vault(
                        &logs_dir,
                        &final_meeting_dir,
                        &stop_info.mic_wav,
                        stop_info.sys_wav.as_deref(),
                    );
                    fail_meeting_pipeline(&app_clone, e);
                    return;
                }
                Err(e) => {
                    let _ = meeting::encrypt_meeting_audio_files_if_vault(
                        &logs_dir,
                        &final_meeting_dir,
                        &stop_info.mic_wav,
                        stop_info.sys_wav.as_deref(),
                    );
                    fail_meeting_pipeline(&app_clone, format!("声纹分离任务异常: {e}"));
                    return;
                }
            };

            app_clone
                .state::<super::AppState>()
                .bus
                .update_meeting_progress(
                    &app_clone,
                    MeetingStatus::Transcribing,
                    55.0,
                    format!("正在转写 {} 段语音片段...", turns.len()),
                );

            let app_tr = app_clone.clone();
            let asr_for_tr = Arc::clone(&asr_engine);
            let utterances = tokio::task::spawn_blocking(move || {
                meeting::transcribe_merged_turns(
                    &turns,
                    &mic_samples,
                    sys_samples.as_deref(),
                    &asr_for_tr,
                    |done, total| {
                        let ratio = done as f64 / total.max(1) as f64;
                        app_tr
                            .state::<super::AppState>()
                            .bus
                            .update_meeting_progress(
                                &app_tr,
                                MeetingStatus::Transcribing,
                                55.0 + ratio * 25.0,
                                format!("正在按声纹转写第 {done}/{total} 段..."),
                            );
                    },
                )
            })
            .await
            .unwrap_or_default();

            let speaker_count = meeting::count_distinct_speakers(&utterances);
            let mut transcript_record = MeetingRecord {
                id: stop_info.session_id.clone(),
                title: fallback_title.clone(),
                mode,
                created_at: created_at.clone(),
                duration_sec: stop_info.duration_sec,
                speaker_count,
                utterances,
                summary_markdown: "> 完整逐字稿已保存，正在生成 AI 会议纪要...".to_string(),
                markdown_path: String::new(),
            };

            // Checkpoint 2: Persist full transcript BEFORE calling LLM or encrypting WAVs.
            if let Err(e) = meeting::save_meeting_record_vault(
                &meetings_dir,
                meeting_scope,
                &logs_dir,
                &mut transcript_record,
            ) {
                let _ = meeting::encrypt_meeting_audio_files_if_vault(
                    &logs_dir,
                    &final_meeting_dir,
                    &stop_info.mic_wav,
                    stop_info.sys_wav.as_deref(),
                );
                fail_meeting_pipeline(&app_clone, e);
                return;
            }

            app_clone
                .state::<super::AppState>()
                .bus
                .update_meeting_progress(
                    &app_clone,
                    MeetingStatus::Summarizing,
                    82.0,
                    format!("正在用 {} 分段整理会议纪要...", endpoint.model),
                );

            let is_local_endpoint = !endpoint.is_cloud;
            let app_sum = app_clone.clone();
            let (summary_markdown, summary_stats) = meeting::generate_meeting_summary_with_stats(
                &endpoint,
                &custom_meeting_prompt,
                &llm_hotwords,
                &fallback_title,
                mode,
                &transcript_record.utterances,
                |done, total| {
                    let ratio = done as f64 / total.max(1) as f64;
                    let detail = if is_local_endpoint {
                        if done == total && total > 1 {
                            "正在生成顶部会议总览与待办清单...".to_string()
                        } else {
                            format!("正在高保真分段整理第 {done}/{total} 段...")
                        }
                    } else {
                        format!("正在汇总第 {done}/{total} 段纪要...")
                    };
                    app_sum
                        .state::<super::AppState>()
                        .bus
                        .update_meeting_progress(
                            &app_sum,
                            MeetingStatus::Summarizing,
                            82.0 + ratio * 12.0,
                            detail,
                        );
                },
            )
            .await;
            app_clone.state::<super::AppState>().bus.append_diag(&format!(
                "[meeting] summary_done trigger=finish pipeline={} model={} utterances={} raw_chars={} chunks={} fallbacks={} overview_fallback={} out_chars={} elapsed_ms={}",
                summary_stats.pipeline,
                endpoint.model,
                transcript_record.utterances.len(),
                summary_stats.raw_chars,
                summary_stats.chunk_count,
                summary_stats.fallback_chunks,
                summary_stats.overview_fallback,
                summary_stats.out_chars,
                summary_stats.elapsed_ms,
            ));

            app_clone
                .state::<super::AppState>()
                .bus
                .update_meeting_progress(
                    &app_clone,
                    MeetingStatus::Summarizing,
                    96.0,
                    "正在自动提炼会议标题...".to_string(),
                );
            let transcript_preview = build_meeting_transcript_preview(&transcript_record.utterances);
            let title = llm::generate_meeting_title_via_endpoint(
                &endpoint,
                &summary_markdown,
                &transcript_preview,
            )
            .await
            .unwrap_or(fallback_title);

            transcript_record.title = title;
            transcript_record.summary_markdown = summary_markdown;

            // Checkpoint 3: Save final summary + title, then seal plaintext WAV files.
            if let Err(e) = meeting::save_meeting_record_vault(
                &meetings_dir,
                meeting_scope,
                &logs_dir,
                &mut transcript_record,
            ) {
                let _ = meeting::encrypt_meeting_audio_files_if_vault(
                    &logs_dir,
                    &final_meeting_dir,
                    &stop_info.mic_wav,
                    stop_info.sys_wav.as_deref(),
                );
                fail_meeting_pipeline(&app_clone, e);
                return;
            }
            let _ = meeting::encrypt_meeting_audio_files_if_vault(
                &logs_dir,
                &final_meeting_dir,
                &stop_info.mic_wav,
                stop_info.sys_wav.as_deref(),
            );

            let st_done = app_clone.state::<super::AppState>();
            let vault_allows_view = st_done.repo.is_vault_view_allowed();
            let _ = st_done.bus.write_runtime(|rt| {
                rt.meeting.status = MeetingStatus::Completed;
                rt.meeting.progress_percent = 100.0;
                if vault_allows_view {
                    rt.meeting.progress_detail = "会议整理完成".to_string();
                    rt.meeting.current_record = Some(transcript_record);
                } else {
                    rt.meeting.progress_detail =
                        "会议已加密归档，请解锁隐私锁后查看".to_string();
                    rt.meeting.current_record = None;
                }
                rt.meeting.error_message = None;
            });
            st_done.bus.emit_meeting_state(&app_clone);
            st_done.bus.hide_overlay(&app_clone);
        });

        Ok(live_snap)
    }

    pub fn toggle_pause_meeting(&self, app: &AppHandle) -> Result<MeetingLiveState, String> {
        let st = app.state::<super::AppState>();
        let (now_paused, elapsed_sec) = {
            let guard = self
                .recorder
                .lock()
                .map_err(|_| "meeting recorder lock poisoned".to_string())?;
            let Some(rec) = guard.as_ref() else {
                return Err("当前没有正在录制的会议".to_string());
            };
            let next_paused = !rec.is_paused();
            rec.set_paused(next_paused);
            (next_paused, rec.active_elapsed_sec())
        };

        st.bus.mark_user_activity();
        let live = st.bus.write_runtime(|rt| {
            rt.meeting.status = if now_paused {
                MeetingStatus::Paused
            } else {
                MeetingStatus::Recording
            };
            rt.meeting.elapsed_sec = elapsed_sec;
            rt.meeting.progress_detail = if now_paused {
                "会议录制已暂停".to_string()
            } else {
                "正在录制会议...".to_string()
            };
            rt.meeting.error_message = None;
            rt.meeting.clone()
        })?;
        st.bus.emit_meeting_state(app);
        let msg = if now_paused {
            "会议录制已暂停"
        } else {
            "会议录制已继续"
        };
        st.bus.schedule_overlay_toast_hide(
            app,
            serde_json::json!({ "kind": "preview", "message": msg }),
            1400,
        );
        Ok(live)
    }

    pub fn handle_meeting_hotkey(&self, app: &AppHandle, intent: MeetingHotkeyIntent) -> bool {
        let st = app.state::<super::AppState>();
        let proc_busy = self.processing.load(Ordering::SeqCst);
        if proc_busy {
            st.bus.schedule_overlay_toast_hide(
                app,
                serde_json::json!({ "kind": "error", "message": "上一场会议正在整理纪要，请稍候" }),
                1800,
            );
            return false;
        }

        let active_rec = self.has_active_recorder();

        match intent {
            MeetingHotkeyIntent::PauseToggle => {
                if !active_rec {
                    st.bus.schedule_overlay_toast_hide(
                        app,
                        serde_json::json!({ "kind": "error", "message": "当前没有正在录制的会议" }),
                        1500,
                    );
                    return false;
                }
                match self.toggle_pause_meeting(app) {
                    Ok(_) => true,
                    Err(e) => {
                        let friendly = crate::domain::summarize_user_error(&e);
                        st.bus.append_diag(&format!("[meeting] pause toggle failed: {e}"));
                        st.bus.schedule_overlay_toast_hide(
                            app,
                            serde_json::json!({ "kind": "error", "message": friendly }),
                            1800,
                        );
                        false
                    }
                }
            }
            MeetingHotkeyIntent::OfflineToggle | MeetingHotkeyIntent::OnlineToggle => {
                if self.transitioning.swap(true, Ordering::SeqCst) {
                    st.bus.schedule_overlay_toast_hide(
                        app,
                        serde_json::json!({ "kind": "preview", "message": "会议状态切换中，请稍候" }),
                        1200,
                    );
                    return true;
                }

                let app_clone = app.clone();
                if active_rec {
                    st.bus.schedule_overlay_toast_hide(
                        app,
                        serde_json::json!({ "kind": "preview", "message": "正在结束会议并生成纪要..." }),
                        1800,
                    );
                    tauri::async_runtime::spawn(async move {
                        let st_bg = app_clone.state::<super::AppState>();
                        let _guard = AtomicFlagResetGuard(&st_bg.meeting.transitioning);
                        let app_stop = app_clone.clone();
                        let res = tauri::async_runtime::spawn_blocking(move || {
                            app_stop.state::<super::AppState>().meeting.stop_meeting(&app_stop)
                        })
                        .await;
                        match res {
                            Ok(Ok(_)) => {}
                            Ok(Err(e)) => report_meeting_hotkey_error(&app_clone, &e),
                            Err(e) => {
                                report_meeting_hotkey_error(&app_clone, &format!("结束会议任务异常: {e}"))
                            }
                        }
                    });
                } else {
                    let target_mode = match intent {
                        MeetingHotkeyIntent::OfflineToggle => MeetingMode::OfflineMic,
                        MeetingHotkeyIntent::OnlineToggle => MeetingMode::OnlineDual,
                        MeetingHotkeyIntent::PauseToggle => unreachable!(),
                    };
                    st.bus.schedule_overlay_toast_hide(
                        app,
                        serde_json::json!({ "kind": "preview", "message": "正在启动会议录制..." }),
                        1600,
                    );
                    tauri::async_runtime::spawn(async move {
                        let st_bg = app_clone.state::<super::AppState>();
                        let _guard = AtomicFlagResetGuard(&st_bg.meeting.transitioning);
                        // Give any concurrently cancelled dictation recorder a brief moment to close.
                        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                        let app_start = app_clone.clone();
                        let res = tauri::async_runtime::spawn_blocking(move || {
                            app_start
                                .state::<super::AppState>()
                                .meeting
                                .start_meeting(&app_start, target_mode)
                        })
                        .await;
                        match res {
                            Ok(Ok(_)) => {}
                            Ok(Err(e)) => report_meeting_hotkey_error(&app_clone, &e),
                            Err(e) => report_meeting_hotkey_error(
                                &app_clone,
                                &format!("启动会议任务异常: {e}"),
                            ),
                        }
                    });
                }
                true
            }
        }
    }

    pub fn list_meeting_records(
        &self,
        repo: &super::vault_repo::VaultRepositoryService,
        scope: Option<RecordScope>,
    ) -> Result<Vec<MeetingRecordSummary>, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        repo.with_vault(|vault| {
            meeting::list_meeting_records_vault(repo.meetings_dir(), scope, repo.logs_dir(), vault)
        })?
    }

    pub fn load_meeting_record(
        &self,
        bus: &AppEventBus,
        repo: &super::vault_repo::VaultRepositoryService,
        id: String,
        scope: Option<RecordScope>,
    ) -> Result<MeetingRecord, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        let rec = repo.with_vault(|vault| {
            meeting::load_meeting_record_vault(
                repo.meetings_dir(),
                scope,
                repo.logs_dir(),
                vault,
                &id,
            )
        })??;
        let is_recording = self.recorder.lock().map(|g| g.is_some()).unwrap_or(false);
        if !is_recording && !self.processing.load(Ordering::SeqCst) {
            let _ = bus.write_runtime(|rt| {
                rt.meeting.current_record = Some(rec.clone());
            });
        }
        Ok(rec)
    }

    pub fn rename_meeting_speaker(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        repo: &super::vault_repo::VaultRepositoryService,
        id: String,
        speaker_id: String,
        new_label: String,
        scope: Option<RecordScope>,
    ) -> Result<MeetingRecord, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        let updated = repo.with_vault(|vault| {
            meeting::rename_speaker_in_record_vault(
                repo.meetings_dir(),
                scope,
                repo.logs_dir(),
                vault,
                &id,
                &speaker_id,
                &new_label,
            )
        })??;
        let is_busy =
            self.recorder.lock().map(|g| g.is_some()).unwrap_or(false)
                || self.processing.load(Ordering::SeqCst);
        let _ = bus.write_runtime(|rt| {
            let matches_open =
                rt.meeting.current_record.as_ref().map(|r| r.id.as_str()) == Some(id.as_str());
            if matches_open || (!is_busy && rt.meeting.current_record.is_none()) {
                rt.meeting.current_record = Some(updated.clone());
            }
        });
        bus.emit_meeting_state(app);
        Ok(updated)
    }

    pub async fn resummarize_meeting(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        repo: &super::vault_repo::VaultRepositoryService,
        id: String,
        scope: Option<RecordScope>,
    ) -> Result<MeetingRecord, String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        let mut rec = repo.with_vault(|vault| {
            meeting::load_meeting_record_vault(
                repo.meetings_dir(),
                scope,
                repo.logs_dir(),
                vault,
                &id,
            )
        })??;

        // Recover utterances from saved .shionwav / .wav audio if a draft/orphan meeting has no transcript yet.
        if rec.utterances.is_empty() {
            let mic_opt = repo.with_vault(|vault| {
                meeting::read_meeting_audio_samples(
                    repo.meetings_dir(),
                    scope,
                    repo.logs_dir(),
                    vault,
                    &id,
                    "mic",
                )
            })??;
            let sys_opt = if rec.mode == MeetingMode::OnlineDual {
                repo.with_vault(|vault| {
                    meeting::read_meeting_audio_samples(
                        repo.meetings_dir(),
                        scope,
                        repo.logs_dir(),
                        vault,
                        &id,
                        "sys",
                    )
                })
                .ok()
                .and_then(|r| r.ok())
                .flatten()
            } else {
                None
            };
            if let Some(mic_samples) = mic_opt {
                let (asr_dir, asr_lang, asr_mode, asr_hw) = bus.read_runtime(|rt| {
                    (
                        rt.config.asr_model_dir.clone(),
                        rt.config.asr_language.clone(),
                        rt.config.asr_engine_mode,
                        rt.config.hotwords.clone(),
                    )
                })?;
                let app_asr = app.clone();
                if let Some(asr_engine) = tokio::task::spawn_blocking(move || {
                    let st_a = app_asr.state::<super::AppState>();
                    st_a.engines.ensure_asr_loaded(
                        &app_asr,
                        &st_a.bus,
                        &asr_dir,
                        &asr_lang,
                        asr_mode,
                        &asr_hw,
                    )
                })
                .await
                .ok()
                .flatten()
                {
                    let recovered_utts = tokio::task::spawn_blocking(move || {
                        let vad_path = asr_engine.vad_model_path();
                        let mut turns = match rec.mode {
                            MeetingMode::OfflineMic => meeting::segment_fallback_turns(
                                &mic_samples,
                                vad_path,
                                "spk",
                                "说话人 1",
                            ),
                            MeetingMode::OnlineDual => {
                                let sys_ref = sys_opt.as_deref().unwrap_or(&[]);
                                let mut rt_turns = meeting::segment_fallback_turns(
                                    sys_ref,
                                    vad_path,
                                    "remote",
                                    "参会人 1",
                                );
                                rt_turns.extend(meeting::segment_mic_turns(&mic_samples, vad_path));
                                rt_turns
                            }
                        };
                        turns = meeting::merge_and_sort_turns(turns, 1.2, 22.0);
                        meeting::transcribe_merged_turns(
                            &turns,
                            &mic_samples,
                            sys_opt.as_deref(),
                            &asr_engine,
                            |_, _| {},
                        )
                    })
                    .await
                    .unwrap_or_default();
                    if !recovered_utts.is_empty() {
                        rec.speaker_count = meeting::count_distinct_speakers(&recovered_utts);
                        rec.utterances = recovered_utts;
                        let _ = meeting::save_meeting_record_vault(
                            repo.meetings_dir(),
                            scope,
                            repo.logs_dir(),
                            &mut rec,
                        );
                    }
                }
            }
        }

        let (endpoint, custom_meeting_prompt, hotwords) = bus.read_runtime(|rt| {
            let ep = match scope {
                RecordScope::Local => {
                    if !rt.llm_ready {
                        return Err(
                            "本地大模型未就绪：为严格隔离隐私，本地会议纪要仅允许由本地模型重新整理"
                                .to_string(),
                        );
                    }
                    llm::resolve_local_endpoint(&rt.config)
                }
                RecordScope::Cloud => {
                    llm::resolve_cloud_only_endpoint(&rt.config).ok_or_else(|| {
                        "云端引擎尚未就绪或未完成隐私确认，无法重新生成云端会议纪要".to_string()
                    })?
                }
            };
            let llm_hw = llm::scoped_hotwords(&rt.config, ep.is_cloud).to_vec();
            Ok((ep, rt.config.system_prompts.meeting_minutes.clone(), llm_hw))
        })??;

        let (summary_md, summary_stats) = meeting::generate_meeting_summary_with_stats(
            &endpoint,
            &custom_meeting_prompt,
            &hotwords,
            &rec.title,
            rec.mode,
            &rec.utterances,
            |_, _| {},
        )
        .await;
        bus.append_diag(&format!(
            "[meeting] summary_done trigger=resummarize pipeline={} model={} utterances={} raw_chars={} chunks={} fallbacks={} overview_fallback={} out_chars={} elapsed_ms={}",
            summary_stats.pipeline,
            endpoint.model,
            rec.utterances.len(),
            summary_stats.raw_chars,
            summary_stats.chunk_count,
            summary_stats.fallback_chunks,
            summary_stats.overview_fallback,
            summary_stats.out_chars,
            summary_stats.elapsed_ms,
        ));
        rec.summary_markdown = summary_md;
        let transcript_preview = build_meeting_transcript_preview(&rec.utterances);
        if let Ok(ai_title) = llm::generate_meeting_title_via_endpoint(
            &endpoint,
            &rec.summary_markdown,
            &transcript_preview,
        )
        .await
        {
            rec.title = ai_title;
        }
        meeting::save_meeting_record_vault(
            repo.meetings_dir(),
            scope,
            repo.logs_dir(),
            &mut rec,
        )?;
        let is_busy =
            self.recorder.lock().map(|g| g.is_some()).unwrap_or(false)
                || self.processing.load(Ordering::SeqCst);
        let _ = bus.write_runtime(|rt| {
            let matches_open =
                rt.meeting.current_record.as_ref().map(|r| r.id.as_str()) == Some(id.as_str());
            if matches_open || (!is_busy && rt.meeting.current_record.is_none()) {
                rt.meeting.current_record = Some(rec.clone());
            }
        });
        bus.emit_meeting_state(app);
        Ok(rec)
    }

    pub fn delete_meeting_record(
        &self,
        app: &AppHandle,
        bus: &AppEventBus,
        repo: &super::vault_repo::VaultRepositoryService,
        id: String,
        scope: Option<RecordScope>,
    ) -> Result<(), String> {
        let scope = scope.unwrap_or(RecordScope::Local);
        repo.with_vault(|vault| {
            meeting::delete_meeting_record_scoped(
                repo.meetings_dir(),
                scope,
                repo.logs_dir(),
                vault,
                &id,
            )
        })??;
        let _ = bus.write_runtime(|rt| {
            if rt.meeting.current_record.as_ref().map(|r| r.id.as_str()) == Some(id.as_str()) {
                rt.meeting.current_record = None;
                if rt.meeting.status == MeetingStatus::Completed {
                    rt.meeting.status = MeetingStatus::Idle;
                }
            }
        });
        bus.emit_meeting_state(app);
        Ok(())
    }
}

fn report_meeting_hotkey_error(app: &AppHandle, raw_err: &str) {
    let st = app.state::<super::AppState>();
    st.bus.append_diag(&format!("[meeting] hotkey error: {raw_err}"));
    let friendly = crate::domain::summarize_user_error(raw_err);
    let _ = st.bus.write_runtime(|rt| {
        if !matches!(rt.meeting.status, MeetingStatus::Recording | MeetingStatus::Paused) {
            rt.meeting.status = MeetingStatus::Error;
            rt.meeting.progress_detail = friendly.clone();
            rt.meeting.error_message = Some(friendly.clone());
        }
    });
    st.bus.emit_meeting_state(app);
    st.bus.schedule_overlay_toast_hide(
        app,
        serde_json::json!({ "kind": "error", "message": friendly }),
        2400,
    );
}

fn fail_meeting_pipeline(app: &AppHandle, err: String) {
    let st = app.state::<super::AppState>();
    st.meeting.processing.store(false, Ordering::SeqCst);
    let _ = st.bus.write_runtime(|rt| {
        rt.meeting.status = MeetingStatus::Error;
        rt.meeting.progress_detail = err.clone();
        rt.meeting.error_message = Some(err);
    });
    st.bus.emit_meeting_state(app);
    st.bus.hide_overlay(app);
}

fn build_meeting_transcript_preview(utterances: &[MeetingUtterance]) -> String {
    utterances
        .iter()
        .filter(|u| !u.text.trim().is_empty())
        .take(14)
        .map(|u| format!("[{}] {}", u.speaker_label, u.text.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}
