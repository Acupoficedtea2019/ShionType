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

pub struct MeetingService {
    recorder: Mutex<Option<MeetingRecorderHandle>>,
    processing: AtomicBool,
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
        }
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
            let diar_dir = meeting::resolve_diarization_dir(&asr_dir);
            let app_dl = app_clone.clone();
            let (seg_model, emb_model) = match meeting::ensure_diarization_models(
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
            .await
            {
                Ok(paths) => paths,
                Err(e) => {
                    let _ = meeting::encrypt_meeting_audio_files_if_vault(
                        &logs_dir,
                        &final_meeting_dir,
                        &stop_info.mic_wav,
                        stop_info.sys_wav.as_deref(),
                    );
                    fail_meeting_pipeline(&app_clone, e);
                    return;
                }
            };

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
            let logs_dir_for_enc = logs_dir.clone();
            let final_dir_for_enc = final_meeting_dir.clone();

            let diar_res = tokio::task::spawn_blocking(
                move || -> Result<(Vec<meeting::RawSpeakerTurn>, Vec<f32>, Option<Vec<f32>>), String> {
                    let mic_res = meeting::read_wav_16k_f32(&mic_wav);
                    let sys_res = sys_wav.as_ref().map(|sp| meeting::read_wav_16k_f32(sp));
                    let _ = meeting::encrypt_meeting_audio_files_if_vault(
                        &logs_dir_for_enc,
                        &final_dir_for_enc,
                        &mic_wav,
                        sys_wav.as_deref(),
                    );
                    let mic_samples = mic_res?;
                    let sys_samples = match sys_res {
                        Some(res) => Some(res?),
                        None => None,
                    };

                    let turns = match mode {
                        MeetingMode::OfflineMic => {
                            let app_cb = app_diar.clone();
                            let raw = meeting::diarize_samples(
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
                            )?;
                            meeting::merge_and_sort_turns(raw, 1.2, 22.0)
                        }
                        MeetingMode::OnlineDual => {
                            let sys_ref = sys_samples.as_deref().unwrap_or(&[]);
                            let app_cb = app_diar.clone();
                            let mut remote_turns = meeting::diarize_samples(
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
                            )?;
                            let mut mic_turns = meeting::segment_mic_turns(
                                &mic_samples,
                                asr_for_diar.vad_model_path(),
                            );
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
                    fail_meeting_pipeline(&app_clone, e);
                    return;
                }
                Err(e) => {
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

            let created_at = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
            let title_prefix = match mode {
                MeetingMode::OfflineMic => "线下会议",
                MeetingMode::OnlineDual => "线上会议",
            };
            let fallback_title = format!("{title_prefix} {}", &created_at);

            app_clone
                .state::<super::AppState>()
                .bus
                .update_meeting_progress(
                    &app_clone,
                    MeetingStatus::Summarizing,
                    82.0,
                    format!("正在用 {} 分段整理会议纪要...", endpoint.model),
                );

            let app_sum = app_clone.clone();
            let summary_markdown = meeting::generate_meeting_summary_with_fallback(
                &endpoint,
                &custom_meeting_prompt,
                &llm_hotwords,
                &fallback_title,
                mode,
                &utterances,
                |done, total| {
                    let ratio = done as f64 / total.max(1) as f64;
                    app_sum
                        .state::<super::AppState>()
                        .bus
                        .update_meeting_progress(
                            &app_sum,
                            MeetingStatus::Summarizing,
                            82.0 + ratio * 12.0,
                            format!("正在汇总第 {done}/{total} 段纪要..."),
                        );
                },
            )
            .await;

            app_clone
                .state::<super::AppState>()
                .bus
                .update_meeting_progress(
                    &app_clone,
                    MeetingStatus::Summarizing,
                    96.0,
                    "正在自动提炼会议标题...".to_string(),
                );
            let transcript_preview = build_meeting_transcript_preview(&utterances);
            let title = llm::generate_meeting_title_via_endpoint(
                &endpoint,
                &summary_markdown,
                &transcript_preview,
            )
            .await
            .unwrap_or(fallback_title);

            let mut record = MeetingRecord {
                id: stop_info.session_id.clone(),
                title,
                mode,
                created_at,
                duration_sec: stop_info.duration_sec,
                speaker_count: meeting::count_distinct_speakers(&utterances),
                utterances,
                summary_markdown,
                markdown_path: String::new(),
            };

            if let Err(e) =
                meeting::save_meeting_record_vault(&meetings_dir, meeting_scope, &logs_dir, &mut record)
            {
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
            st_done.meeting.processing.store(false, Ordering::SeqCst);
            let _ = st_done.bus.write_runtime(|rt| {
                rt.meeting.status = MeetingStatus::Completed;
                rt.meeting.progress_percent = 100.0;
                if vault_allows_view {
                    rt.meeting.progress_detail = "会议整理完成".to_string();
                    rt.meeting.current_record = Some(record);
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

    pub fn handle_meeting_hotkey(&self, app: &AppHandle, target_mode: MeetingMode) {
        let st = app.state::<super::AppState>();
        let active_rec = self
            .recorder
            .lock()
            .map(|g| g.is_some())
            .unwrap_or(false);
        let cur_mode = st.bus.read_runtime(|rt| rt.meeting.mode).ok().flatten();
        let proc_busy = self.processing.load(Ordering::SeqCst);

        if proc_busy {
            return;
        }

        if active_rec {
            if cur_mode == Some(target_mode) {
                let _ = self.stop_meeting(app);
            } else {
                let _ = st.bus.write_runtime(|rt| {
                    rt.meeting.progress_detail =
                        "已有另一场会议正在录制，请先按原快捷键结束".to_string();
                });
                st.bus.emit_meeting_state(app);
            }
        } else {
            let _ = self.start_meeting(app, target_mode);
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

        rec.summary_markdown = meeting::generate_meeting_summary_with_fallback(
            &endpoint,
            &custom_meeting_prompt,
            &hotwords,
            &rec.title,
            rec.mode,
            &rec.utterances,
            |_, _| {},
        )
        .await;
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
