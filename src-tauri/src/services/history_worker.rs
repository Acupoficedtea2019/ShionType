use crate::domain::{AppPhase, MeetingStatus, RecordScope, StoredLogEntry};
use crate::history_projects::{self, DailyProjectSummary, HistoryWorkerStatus};
use crate::{llm, vault};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

pub fn spawn_idle_history_worker(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_local_buf_fp: Option<String> = None;
        let mut last_cloud_buf_fp: Option<String> = None;
        let mut last_emitted_sig = String::new();
        let mut last_rollover_date = String::new();
        let mut retry_cooldowns: HashMap<(&'static str, String), (String, u32, Instant)> =
            HashMap::new();

        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let st = app.state::<super::AppState>();
            let today_rollover = chrono::Local::now().format("%Y-%m-%d").to_string();
            if today_rollover != last_rollover_date && st.repo.is_vault_unlocked_or_uninitialized() {
                let _ = st
                    .repo
                    .promote_expired_pending_rules(Some(&app), RecordScope::Local);
                let _ = st
                    .repo
                    .promote_expired_pending_rules(Some(&app), RecordScope::Cloud);
                last_rollover_date = today_rollover;
            }

            let Ok((phase_busy, meeting_busy, local_ep_opt, cloud_ep_opt, history_prompt, setup_req)) =
                st.bus.read_runtime(|rt| {
                    let phase_busy = rt.phase != AppPhase::Idle;
                    let meeting_busy = matches!(
                        rt.meeting.status,
                        MeetingStatus::Recording
                            | MeetingStatus::Paused
                            | MeetingStatus::DownloadingModels
                            | MeetingStatus::Diarizing
                            | MeetingStatus::Transcribing
                            | MeetingStatus::Summarizing
                    );
                    (
                        phase_busy,
                        meeting_busy,
                        rt.llm_ready.then(|| llm::resolve_local_endpoint(&rt.config)),
                        llm::resolve_cloud_only_endpoint(&rt.config),
                        rt.config.system_prompts.history_projects.clone(),
                        rt.setup_required,
                    )
                })
            else {
                continue;
            };

            let busy = phase_busy || meeting_busy || st.assets.is_setup_running();
            let idle_ms = st.bus.idle_elapsed_ms();

            if setup_req || (local_ep_opt.is_none() && cloud_ep_opt.is_none()) {
                continue;
            }
            if busy || idle_ms < 22_000 {
                if busy {
                    let s = HistoryWorkerStatus::paused_busy();
                    let sig = format!("{}|{}", s.state, s.message);
                    if last_emitted_sig != sig {
                        last_emitted_sig = sig;
                        st.repo.emit_history_worker_status(&app, s);
                    }
                } else {
                    let s = HistoryWorkerStatus::idle("等待空闲时段整理");
                    let sig = format!("{}|{}", s.state, s.message);
                    if !last_emitted_sig.starts_with("idle|") {
                        last_emitted_sig = sig;
                        st.repo.emit_history_worker_status(&app, s);
                    }
                }
                continue;
            }

            let today_str = chrono::Local::now().format("%Y-%m-%d").to_string();
            let now_inst = Instant::now();
            let scopes_to_check = [
                (RecordScope::Local, "local", local_ep_opt),
                (RecordScope::Cloud, "cloud", cloud_ep_opt),
            ];

            let mut any_in_cooldown = false;
            let mut chosen: Option<(
                RecordScope,
                &'static str,
                llm::LlmEndpoint,
                String,
                Vec<StoredLogEntry>,
                String,
                bool,
            )> = None;

            for (scope, scope_key, ep_opt) in scopes_to_check {
                let Some(ep) = ep_opt else {
                    continue;
                };
                let last_fp_ref = match scope {
                    RecordScope::Local => last_local_buf_fp.as_deref(),
                    RecordScope::Cloud => last_cloud_buf_fp.as_deref(),
                };
                let logs_dir = st.repo.logs_dir();
                enum BufferCheck {
                    Found(Option<(String, Vec<StoredLogEntry>, String, bool)>),
                    UseTodayBuffer,
                }
                let check_res = st
                    .repo
                    .with_vault(|vault| {
                        if vault.is_unlocked() || !vault::is_vault_initialized(logs_dir) {
                            let dates = vault
                                .list_log_dates_scoped(logs_dir, scope)
                                .unwrap_or_default();
                            let mut picked = None;
                            for date in dates.into_iter().take(14) {
                                let Ok(entries) =
                                    vault.read_day_entries_scoped(logs_dir, scope, &date)
                                else {
                                    continue;
                                };
                                if entries.is_empty() {
                                    continue;
                                }
                                let fp = history_projects::compute_entries_fingerprint(&entries);
                                let cached_fp = vault
                                    .load_summary_decrypted_scoped(logs_dir, scope, &date)
                                    .ok()
                                    .flatten()
                                    .and_then(|b| {
                                        serde_json::from_slice::<DailyProjectSummary>(&b).ok()
                                    })
                                    .map(|s| s.source_fingerprint);
                                if cached_fp.as_deref() != Some(fp.as_str()) {
                                    if let Some((prev_fp, _, retry_at)) =
                                        retry_cooldowns.get(&(scope_key, date.clone()))
                                    {
                                        if prev_fp == &fp && now_inst < *retry_at {
                                            any_in_cooldown = true;
                                            continue;
                                        }
                                    }
                                    picked = Some((date, entries, fp, false));
                                    break;
                                }
                            }
                            BufferCheck::Found(picked)
                        } else {
                            BufferCheck::UseTodayBuffer
                        }
                    })
                    .unwrap_or(BufferCheck::Found(None));

                let found_for_scope = match check_res {
                    BufferCheck::Found(v) => v,
                    BufferCheck::UseTodayBuffer => {
                        let buf_entries = st.repo.snapshot_today_buffer(scope, &today_str);
                        if buf_entries.is_empty() {
                            None
                        } else {
                            let fp = history_projects::compute_entries_fingerprint(&buf_entries);
                            if last_fp_ref != Some(fp.as_str()) {
                                if let Some((prev_fp, _, retry_at)) =
                                    retry_cooldowns.get(&(scope_key, today_str.clone()))
                                {
                                    if prev_fp == &fp && now_inst < *retry_at {
                                        any_in_cooldown = true;
                                        None
                                    } else {
                                        Some((today_str.clone(), buf_entries, fp, true))
                                    }
                                } else {
                                    Some((today_str.clone(), buf_entries, fp, true))
                                }
                            } else {
                                None
                            }
                        }
                    }
                };

                if let Some((d, e, fp, from_buf)) = found_for_scope {
                    chosen = Some((scope, scope_key, ep, d, e, fp, from_buf));
                    break;
                }
            }

            let Some((
                target_scope,
                target_scope_key,
                endpoint,
                target_date,
                entries,
                fp,
                from_today_buf,
            )) = chosen
            else {
                if !any_in_cooldown {
                    let s = HistoryWorkerStatus::idle("历史项目已同步整理");
                    let sig = format!("{}|{}", s.state, s.message);
                    if last_emitted_sig != sig {
                        last_emitted_sig = sig;
                        st.repo.emit_history_worker_status(&app, s);
                    }
                }
                continue;
            };

            let running_st = HistoryWorkerStatus::running(&target_date);
            st.repo.emit_history_worker_status(&app, running_st);

            let cancel_notify = st.bus.idle_cancel_notify();
            match history_projects::summarize_day_entries(
                &endpoint,
                &history_prompt,
                &target_date,
                &entries,
                Some(cancel_notify),
            )
            .await
            {
                Ok(summary) => {
                    retry_cooldowns.remove(&(target_scope_key, target_date.clone()));
                    if let Ok(json_bytes) = serde_json::to_vec(&summary) {
                        if vault::save_summary_encrypted_or_plain_scoped(
                            st.repo.logs_dir(),
                            target_scope,
                            &target_date,
                            &json_bytes,
                        )
                        .is_ok()
                        {
                            if from_today_buf {
                                match target_scope {
                                    RecordScope::Local => last_local_buf_fp = Some(fp),
                                    RecordScope::Cloud => last_cloud_buf_fp = Some(fp),
                                }
                            }
                            st.repo
                                .ingest_summary(&app, target_scope, Some(&summary), &entries);
                            let _ = app.emit("history-projects-updated", &target_date);
                        }
                    }
                    let done_st = HistoryWorkerStatus::idle("历史项目已同步整理");
                    last_emitted_sig = format!("{}|{}", done_st.state, done_st.message);
                    st.repo.emit_history_worker_status(&app, done_st);
                }
                Err(e) => {
                    if e.contains("让位") {
                        let paused = HistoryWorkerStatus::paused_busy();
                        last_emitted_sig = format!("{}|{}", paused.state, paused.message);
                        st.repo.emit_history_worker_status(&app, paused);
                    } else {
                        let prev_fails = retry_cooldowns
                            .get(&(target_scope_key, target_date.clone()))
                            .filter(|(prev_fp, _, _)| prev_fp == &fp)
                            .map(|(_, c, _)| *c)
                            .unwrap_or(0);
                        let fail_count = prev_fails.saturating_add(1);
                        let backoff_secs = match fail_count {
                            1 => 30,
                            2 => 120,
                            3 => 300,
                            _ => 900,
                        };
                        retry_cooldowns.insert(
                            (target_scope_key, target_date.clone()),
                            (
                                fp,
                                fail_count,
                                Instant::now() + Duration::from_secs(backoff_secs),
                            ),
                        );
                        st.bus.append_diag(&format!(
                            "[history-worker] scope={target_scope_key} date={target_date} err={e}"
                        ));
                        let err_st = HistoryWorkerStatus::idle(format!(
                            "等待重试（{}）",
                            crate::domain::short_history_status_tag(&e)
                        ));
                        last_emitted_sig = format!("{}|{}", err_st.state, err_st.message);
                        st.repo.emit_history_worker_status(&app, err_st);
                        tokio::time::sleep(Duration::from_secs(5)).await;
                    }
                }
            }
        }
    });
}
