use crate::asr::StreamingAsrEngine;
use crate::domain::{DownloadMirror, MeetingMode, MeetingRecord, MeetingUtterance, RecordScope};
use crate::infra::audio_capture::{
    parse_wav_bytes_16k_f32, AudioCapture, CaptureSource, TARGET_SAMPLE_RATE as SAMPLE_RATE_16K,
};
pub use crate::infra::audio_capture::{read_wav_16k_f32, StreamingWavWriter};
use crate::infra::assets::{AssetManager, MirrorConfig};
use crate::infra::paths::resolve_workspace_or_exe_path;
use crate::llm;
use chrono::Local;
use serde::{Deserialize, Serialize};
use sherpa_onnx::{
    OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig, SileroVadModelConfig,
    VadModelConfig, VoiceActivityDetector,
};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

const VAD_WINDOW_SAMPLES: usize = 512;

pub struct MeetingStopInfo {
    pub mode: MeetingMode,
    pub session_id: String,
    pub duration_sec: u64,
    pub mic_wav: PathBuf,
    pub sys_wav: Option<PathBuf>,
}

pub struct MeetingRecorderHandle {
    mode: MeetingMode,
    session_id: String,
    mic_wav: PathBuf,
    sys_wav: Option<PathBuf>,
    paused: Arc<AtomicBool>,
    active_elapsed_ms: Arc<AtomicU64>,
    mic_capture: Option<AudioCapture>,
    mic_writer: Arc<Mutex<StreamingWavWriter>>,
    sys_capture: Option<AudioCapture>,
    sys_writer: Option<Arc<Mutex<StreamingWavWriter>>>,
    preview_tx: Arc<Mutex<Option<mpsc::SyncSender<Vec<f32>>>>>,
    preview_join: Option<JoinHandle<()>>,
}

#[derive(Clone, Serialize)]
struct MeetingTickPayload {
    elapsed_sec: u64,
}

#[derive(Clone, Serialize)]
struct MeetingPreviewPayload {
    preview: String,
}

fn spawn_wav_capture(
    app: Option<AppHandle>,
    wav_path: &Path,
    source: CaptureSource,
    preview_tx: Option<Arc<Mutex<Option<mpsc::SyncSender<Vec<f32>>>>>>,
    paused: Arc<AtomicBool>,
    active_elapsed_ms: Arc<AtomicU64>,
) -> Result<(AudioCapture, Arc<Mutex<StreamingWavWriter>>), String> {
    let wav_writer = Arc::new(Mutex::new(StreamingWavWriter::create(wav_path)?));
    let writer_ref = Arc::clone(&wav_writer);
    let is_loopback = matches!(source, CaptureSource::SystemLoopback);
    let paused_for_samples = Arc::clone(&paused);
    let last_loopback_state: Arc<Mutex<(Option<Instant>, bool)>> =
        Arc::new(Mutex::new((None, false)));
    let poll_state: Arc<Mutex<(Instant, u64)>> =
        Arc::new(Mutex::new((Instant::now(), u64::MAX)));
    let poll_interval = if app.is_some() {
        Duration::from_millis(20)
    } else {
        Duration::from_millis(120)
    };
    let mut main_tick: u32 = 0;

    let capture = AudioCapture::spawn(
        source,
        poll_interval,
        Duration::from_secs(4),
        move |mono_16k| {
            let is_paused = paused_for_samples.load(Ordering::Relaxed);
            if is_paused {
                if is_loopback {
                    if let Ok(mut guard) = last_loopback_state.lock() {
                        *guard = (None, true);
                    }
                }
                return;
            }
            if let Ok(mut w) = writer_ref.lock() {
                if is_loopback {
                    if let Ok(mut guard) = last_loopback_state.lock() {
                        let now = Instant::now();
                        let (prev_at, was_paused) = *guard;
                        if !was_paused {
                            if let Some(prev) = prev_at {
                                let gap = now.saturating_duration_since(prev);
                                // WASAPI loopback delivers zero callbacks during output silence;
                                // pad silence gaps > 160ms in bounded chunks up to 600s so sys.wav
                                // stays time-aligned with mic.wav across 10-30 min meetings.
                                if gap > Duration::from_millis(160) {
                                    let expected_samples =
                                        ((gap.as_secs_f64().min(600.0)) * SAMPLE_RATE_16K as f64)
                                            .round() as usize;
                                    let mut remaining_pad =
                                        expected_samples.saturating_sub(mono_16k.len());
                                    if remaining_pad > 0 {
                                        let chunk_cap = (SAMPLE_RATE_16K as usize * 10).min(remaining_pad);
                                        let zeros = vec![0.0_f32; chunk_cap];
                                        while remaining_pad > 0 {
                                            let take = remaining_pad.min(zeros.len());
                                            if w.write_f32_samples(&zeros[..take]).is_err() {
                                                break;
                                            }
                                            remaining_pad -= take;
                                        }
                                    }
                                }
                            }
                        }
                        *guard = (Some(now), false);
                    }
                }
                let _ = w.write_f32_samples(&mono_16k);
            }
            if let Some(ref preview_shared) = preview_tx {
                if let Ok(guard) = preview_shared.try_lock() {
                    if let Some(ref ptx) = *guard {
                        let _ = ptx.try_send(mono_16k);
                    }
                }
            }
        },
        move |level, _elapsed_dur| {
            let Some(ref app_handle) = app else {
                return;
            };
            let now = Instant::now();
            let is_paused = paused.load(Ordering::Relaxed);
            if let Ok(mut st) = poll_state.lock() {
                let dt_ms = now.saturating_duration_since(st.0).as_millis() as u64;
                st.0 = now;
                let total_ms = if !is_paused {
                    active_elapsed_ms.fetch_add(dt_ms, Ordering::Relaxed) + dt_ms
                } else {
                    active_elapsed_ms.load(Ordering::Relaxed)
                };
                let out_level = if is_paused { 0.0_f32 } else { level };
                let _ = app_handle.emit_to("overlay", "audio-level", out_level);
                main_tick = main_tick.wrapping_add(1);
                if main_tick % 4 == 0
                    && app_handle
                        .get_webview_window("main")
                        .is_some_and(|w| w.is_visible().unwrap_or(false))
                {
                    let _ = app_handle.emit_to("main", "audio-level", out_level);
                }
                let elapsed = total_ms / 1000;
                if elapsed != st.1 {
                    st.1 = elapsed;
                    let _ = app_handle
                        .emit("meeting-tick", MeetingTickPayload { elapsed_sec: elapsed });
                }
            }
        },
    )?;

    Ok((capture, wav_writer))
}

impl MeetingRecorderHandle {
    pub fn start(
        app: AppHandle,
        mode: MeetingMode,
        session_id: String,
        session_dir: PathBuf,
        preferred_mic: Option<String>,
        preview_asr: Option<Arc<StreamingAsrEngine>>,
    ) -> Result<Self, String> {
        fs::create_dir_all(&session_dir)
            .map_err(|e| format!("创建会议目录失败 ({}): {e}", session_dir.display()))?;

        let (preview_tx, preview_join) = if let Some(engine) = preview_asr {
            let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(16);
            let app_preview = app.clone();
            let jh = thread::spawn(move || {
                let Some(mut session) = engine.create_live_preview_session() else {
                    return;
                };
                let mut last_emitted = String::new();
                let mut last_emit_at = Instant::now() - Duration::from_secs(1);
                while let Ok(chunk) = rx.recv() {
                    let mut latest = session.accept_samples(&chunk);
                    while let Ok(more) = rx.try_recv() {
                        if let Some(next_txt) = session.accept_samples(&more) {
                            latest = Some(next_txt);
                        }
                    }
                    if let Some(txt) = latest {
                        if !txt.is_empty()
                            && txt != last_emitted
                            && last_emit_at.elapsed() >= Duration::from_millis(220)
                        {
                            last_emit_at = Instant::now();
                            last_emitted = txt.clone();
                            let _ = app_preview.emit(
                                "meeting-preview",
                                MeetingPreviewPayload { preview: txt },
                            );
                        }
                    }
                }
            });
            (Some(tx), Some(jh))
        } else {
            (None, None)
        };
        let preview_tx_shared = Arc::new(Mutex::new(preview_tx));
        let paused = Arc::new(AtomicBool::new(false));
        let active_elapsed_ms = Arc::new(AtomicU64::new(0));

        let mic_wav = session_dir.join("mic.wav");
        let (mic_capture, mic_writer) = spawn_wav_capture(
            Some(app),
            &mic_wav,
            CaptureSource::Microphone {
                preferred: preferred_mic,
                echo_cancel: false,
            },
            Some(Arc::clone(&preview_tx_shared)),
            Arc::clone(&paused),
            Arc::clone(&active_elapsed_ms),
        )?;

        let (sys_wav, sys_capture, sys_writer) = if mode == MeetingMode::OnlineDual {
            let sys_path = session_dir.join("sys.wav");
            match spawn_wav_capture(
                None,
                &sys_path,
                CaptureSource::SystemLoopback,
                None,
                Arc::clone(&paused),
                Arc::clone(&active_elapsed_ms),
            ) {
                Ok((cap, writer)) => (Some(sys_path), Some(cap), Some(writer)),
                Err(e) => {
                    if let Ok(mut guard) = preview_tx_shared.lock() {
                        *guard = None;
                    }
                    mic_capture.stop();
                    if let Ok(mut w) = mic_writer.lock() {
                        let _ = w.finalize();
                    }
                    if let Some(pjh) = preview_join {
                        let _ = pjh.join();
                    }
                    return Err(e);
                }
            }
        } else {
            (None, None, None)
        };

        Ok(Self {
            mode,
            session_id,
            mic_wav,
            sys_wav,
            paused,
            active_elapsed_ms,
            mic_capture: Some(mic_capture),
            mic_writer,
            sys_capture,
            sys_writer,
            preview_tx: preview_tx_shared,
            preview_join,
        })
    }

    pub fn set_paused(&self, paused: bool) -> bool {
        self.paused.swap(paused, Ordering::SeqCst);
        paused
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn active_elapsed_sec(&self) -> u64 {
        (self.active_elapsed_ms.load(Ordering::Relaxed) / 1000).max(1)
    }

    pub fn stop(mut self) -> MeetingStopInfo {
        if let Ok(mut guard) = self.preview_tx.lock() {
            *guard = None;
        }
        if let Some(cap) = self.mic_capture.take() {
            cap.stop();
        }
        if let Some(cap) = self.sys_capture.take() {
            cap.stop();
        }
        if let Ok(mut w) = self.mic_writer.lock() {
            let _ = w.finalize();
        }
        if let Some(ref sw) = self.sys_writer {
            if let Ok(mut w) = sw.lock() {
                let _ = w.finalize();
            }
        }
        if let Some(pjh) = self.preview_join.take() {
            let _ = pjh.join();
        }
        let duration_sec = self.active_elapsed_sec();
        MeetingStopInfo {
            mode: self.mode,
            session_id: self.session_id,
            duration_sec,
            mic_wav: self.mic_wav,
            sys_wav: self.sys_wav,
        }
    }
}

pub fn resolve_diarization_dir(asr_model_dir: &str) -> PathBuf {
    let asr_path = resolve_workspace_or_exe_path(asr_model_dir);
    if asr_path.file_name().and_then(|s| s.to_str()) == Some("asr") {
        if let Some(parent) = asr_path.parent() {
            return parent.join("diarization");
        }
    }
    resolve_workspace_or_exe_path("models/diarization")
}

pub async fn ensure_diarization_models<F>(
    diar_dir: &Path,
    mirror: DownloadMirror,
    custom_base: &str,
    cancel_flag: &AtomicBool,
    on_progress: F,
) -> Result<(PathBuf, PathBuf), String>
where
    F: FnMut(f64, String),
{
    let mirror_cfg = MirrorConfig::new(mirror, custom_base);
    AssetManager::ensure_diarization_bundle(diar_dir, &mirror_cfg, cancel_flag, on_progress).await
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawSpeakerTurn {
    pub start_sec: f64,
    pub end_sec: f64,
    pub speaker_id: String,
    pub speaker_label: String,
}

fn format_default_speaker_label(speaker_idx: usize, use_letters: bool, label_prefix: &str) -> String {
    if use_letters {
        let suffix = if speaker_idx < 26 {
            ((b'A' + speaker_idx as u8) as char).to_string()
        } else {
            (speaker_idx + 1).to_string()
        };
        format!("{label_prefix} {suffix}")
    } else {
        format!("{label_prefix} {}", speaker_idx + 1)
    }
}

pub fn diarize_samples<F>(
    samples: &[f32],
    seg_model: &Path,
    emb_model: &Path,
    id_prefix: &str,
    label_prefix: &str,
    use_letters: bool,
    mut on_progress: F,
) -> Result<Vec<RawSpeakerTurn>, String>
where
    F: FnMut(f64),
{
    if samples.len() < SAMPLE_RATE_16K as usize {
        return Ok(Vec::new());
    }
    let peak = samples.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
    if peak <= 0.005 {
        return Ok(Vec::new());
    }

    // Long meetings (10-30+ minutes) can stall or OOM single-pass pyannote clustering;
    // process in 240s windows with panic containment so every window completes reliably.
    const DIAR_WINDOW_SAMPLES: usize = SAMPLE_RATE_16K as usize * 240;
    const DIAR_LONG_THRESHOLD: usize = SAMPLE_RATE_16K as usize * 300;
    let window_ranges: Vec<(usize, usize)> = if samples.len() > DIAR_LONG_THRESHOLD {
        let mut ranges = Vec::new();
        let mut start = 0_usize;
        while start < samples.len() {
            let mut end = (start + DIAR_WINDOW_SAMPLES).min(samples.len());
            if samples.len().saturating_sub(end) < SAMPLE_RATE_16K as usize * 30 {
                end = samples.len();
            }
            ranges.push((start, end));
            start = end;
        }
        ranges
    } else {
        vec![(0, samples.len())]
    };

    let mut cfg = OfflineSpeakerDiarizationConfig::default();
    cfg.segmentation.pyannote.model = Some(seg_model.to_string_lossy().into_owned());
    cfg.segmentation.num_threads = 2;
    cfg.embedding.model = Some(emb_model.to_string_lossy().into_owned());
    cfg.embedding.num_threads = 4;
    cfg.clustering.num_clusters = -1;
    cfg.clustering.threshold = 0.55;
    cfg.min_duration_on = 0.35;
    cfg.min_duration_off = 0.5;

    let diar = OfflineSpeakerDiarization::create(&cfg)
        .ok_or_else(|| "初始化离线声纹聚类引擎失败，请检查模型文件".to_string())?;

    let mut all_turns = Vec::new();
    let total_samples = samples.len().max(1) as f64;
    for (win_start, win_end) in window_ranges {
        let slice = &samples[win_start..win_end];
        let win_peak = slice.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
        if slice.len() < SAMPLE_RATE_16K as usize || win_peak <= 0.005 {
            on_progress((win_end as f64 / total_samples).clamp(0.0, 1.0));
            continue;
        }

        let offset_sec = win_start as f64 / SAMPLE_RATE_16K as f64;
        let win_span = (win_end - win_start) as f64;
        let diar_ref = &diar;
        let progress_cell = std::cell::RefCell::new(&mut on_progress);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            diar_ref.process_with_callback(slice, |done, total| {
                if total > 0 {
                    let frac = (win_start as f64 + (done as f64 / total as f64) * win_span)
                        / total_samples;
                    if let Ok(mut cb) = progress_cell.try_borrow_mut() {
                        cb(frac.clamp(0.0, 1.0));
                    }
                }
            })
        }))
        .map_err(|_| "声纹分离推理异常中断，将切换为安全分段转写".to_string())?;

        let Some(segs) = res else {
            continue;
        };
        let mut speaker_remap: HashMap<i32, usize> = HashMap::new();
        for seg in segs.sort_by_start_time() {
            let next_idx = speaker_remap.len();
            let mapped_idx = *speaker_remap.entry(seg.speaker).or_insert(next_idx);
            let s_abs = offset_sec + (seg.start as f64).max(0.0);
            let e_abs = offset_sec + (seg.end as f64).max(seg.start as f64);
            all_turns.push(RawSpeakerTurn {
                start_sec: s_abs,
                end_sec: e_abs,
                speaker_id: format!("{id_prefix}_{mapped_idx}"),
                speaker_label: format_default_speaker_label(mapped_idx, use_letters, label_prefix),
            });
        }
        on_progress((win_end as f64 / total_samples).clamp(0.0, 1.0));
    }

    if all_turns.is_empty() {
        all_turns.push(RawSpeakerTurn {
            start_sec: 0.0,
            end_sec: samples.len() as f64 / SAMPLE_RATE_16K as f64,
            speaker_id: format!("{id_prefix}_0"),
            speaker_label: format_default_speaker_label(0, use_letters, label_prefix),
        });
    }

    Ok(all_turns)
}

pub fn segment_fallback_turns(
    samples: &[f32],
    vad_path: Option<&str>,
    id_prefix: &str,
    label: &str,
) -> Vec<RawSpeakerTurn> {
    let mut turns = segment_mic_turns(samples, vad_path);
    for t in &mut turns {
        t.speaker_id = format!("{id_prefix}_0");
        t.speaker_label = label.to_string();
    }
    turns
}

pub fn build_recoverable_draft_record(
    id: &str,
    mode: MeetingMode,
    created_at: &str,
    duration_sec: u64,
    summary_markdown: &str,
) -> MeetingRecord {
    let prefix = match mode {
        MeetingMode::OfflineMic => "线下会议",
        MeetingMode::OnlineDual => "线上会议",
    };
    MeetingRecord {
        id: id.to_string(),
        title: format!("{prefix} {created_at}（整理中）"),
        mode,
        created_at: created_at.to_string(),
        duration_sec: duration_sec.max(1),
        speaker_count: 0,
        utterances: Vec::new(),
        summary_markdown: summary_markdown.to_string(),
        markdown_path: String::new(),
    }
}

pub fn read_meeting_audio_samples(
    meetings_dir: &Path,
    scope: RecordScope,
    logs_dir: &Path,
    vault: &crate::vault::VaultManager,
    id: &str,
    stem: &str,
) -> Result<Option<Vec<f32>>, String> {
    let id = validate_meeting_id(id)?;
    vault.require_unlocked(logs_dir)?;
    let Some(dir) = resolve_existing_meeting_dir(meetings_dir, scope, id) else {
        return Ok(None);
    };
    let enc_path = dir.join(format!("{stem}.shionwav"));
    if enc_path.is_file() {
        let wav_bytes = vault.decrypt_audio_file(logs_dir, &enc_path)?;
        return Ok(Some(parse_wav_bytes_16k_f32(&wav_bytes, &enc_path.display().to_string())?));
    }
    let plain_path = dir.join(format!("{stem}.wav"));
    if plain_path.is_file() {
        return Ok(Some(read_wav_16k_f32(&plain_path)?));
    }
    Ok(None)
}

pub fn segment_mic_turns(samples: &[f32], vad_path: Option<&str>) -> Vec<RawSpeakerTurn> {
    if samples.len() < SAMPLE_RATE_16K as usize / 2 {
        return Vec::new();
    }
    let peak = samples.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
    if peak <= 0.006 {
        return Vec::new();
    }

    if let Some(vp) = vad_path {
        let mut vad_cfg = VadModelConfig::default();
        vad_cfg.silero_vad = SileroVadModelConfig {
            model: Some(vp.to_string()),
            threshold: 0.30,
            min_silence_duration: 0.55,
            min_speech_duration: 0.18,
            window_size: VAD_WINDOW_SAMPLES as i32,
            max_speech_duration: 18.0,
        };
        vad_cfg.sample_rate = SAMPLE_RATE_16K as i32;
        vad_cfg.num_threads = 1;
        vad_cfg.provider = Some("cpu".to_string());

        if let Some(vad) = VoiceActivityDetector::create(&vad_cfg, 30.0) {
            for chunk in samples.chunks(VAD_WINDOW_SAMPLES) {
                if chunk.len() == VAD_WINDOW_SAMPLES {
                    vad.accept_waveform(chunk);
                } else {
                    let mut padded = chunk.to_vec();
                    padded.resize(VAD_WINDOW_SAMPLES, 0.0);
                    vad.accept_waveform(&padded);
                }
            }
            vad.flush();

            let mut turns = Vec::new();
            while !vad.is_empty() {
                if let Some(seg) = vad.front() {
                    let start_sec = (seg.start().max(0) as f64) / SAMPLE_RATE_16K as f64;
                    let end_sec = start_sec + (seg.samples().len() as f64 / SAMPLE_RATE_16K as f64);
                    turns.push(RawSpeakerTurn {
                        start_sec,
                        end_sec,
                        speaker_id: "me".to_string(),
                        speaker_label: "我".to_string(),
                    });
                }
                vad.pop();
            }
            if !turns.is_empty() {
                return turns;
            }
        }
    }

    // Fallback: fixed 15s chunks for active speech if VAD is missing.
    let chunk_samples = SAMPLE_RATE_16K as usize * 15;
    let mut turns = Vec::new();
    for (idx, chunk) in samples.chunks(chunk_samples).enumerate() {
        let c_peak = chunk.iter().copied().map(f32::abs).fold(0.0_f32, f32::max);
        if c_peak > 0.008 {
            let start_sec = (idx * chunk_samples) as f64 / SAMPLE_RATE_16K as f64;
            let end_sec = start_sec + (chunk.len() as f64 / SAMPLE_RATE_16K as f64);
            turns.push(RawSpeakerTurn {
                start_sec,
                end_sec,
                speaker_id: "me".to_string(),
                speaker_label: "我".to_string(),
            });
        }
    }
    turns
}

pub fn merge_and_sort_turns(
    mut turns: Vec<RawSpeakerTurn>,
    max_gap_sec: f64,
    max_turn_sec: f64,
) -> Vec<RawSpeakerTurn> {
    turns.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let mut merged: Vec<RawSpeakerTurn> = Vec::new();
    for t in turns {
        if t.end_sec <= t.start_sec {
            continue;
        }
        if let Some(last) = merged.last_mut() {
            let gap = t.start_sec - last.end_sec;
            let combined_dur = t.end_sec.max(last.end_sec) - last.start_sec;
            if last.speaker_id == t.speaker_id && gap <= max_gap_sec && combined_dur <= max_turn_sec {
                last.end_sec = last.end_sec.max(t.end_sec);
                continue;
            }
        }
        merged.push(t);
    }
    merged
}

pub fn transcribe_merged_turns(
    turns: &[RawSpeakerTurn],
    mic_samples: &[f32],
    sys_samples: Option<&[f32]>,
    asr_engine: &StreamingAsrEngine,
    mut on_progress: impl FnMut(usize, usize),
) -> Vec<MeetingUtterance> {
    let total = turns.len().max(1);
    let mut out = Vec::new();
    const TURN_PAD_SAMPLES: usize = 3_200; // 200ms margin on each side prevents consonant onset clipping
    for (idx, turn) in turns.iter().enumerate() {
        let is_remote = turn.speaker_id.starts_with("remote_");
        let src = if is_remote {
            sys_samples.unwrap_or(mic_samples)
        } else {
            mic_samples
        };
        let prev_end_idx = turns[..idx]
            .iter()
            .rev()
            .find(|t| t.speaker_id.starts_with("remote_") == is_remote)
            .map(|t| ((t.end_sec * SAMPLE_RATE_16K as f64).ceil() as usize).min(src.len()))
            .unwrap_or(0);
        let next_start_idx = turns[idx + 1..]
            .iter()
            .find(|t| t.speaker_id.starts_with("remote_") == is_remote)
            .map(|t| ((t.start_sec * SAMPLE_RATE_16K as f64).floor() as usize).min(src.len()))
            .unwrap_or(src.len());

        let raw_start = ((turn.start_sec * SAMPLE_RATE_16K as f64).floor() as usize).min(src.len());
        let raw_end = ((turn.end_sec * SAMPLE_RATE_16K as f64).ceil() as usize).min(src.len());
        let start_idx = raw_start.saturating_sub(TURN_PAD_SAMPLES).max(prev_end_idx);
        let end_idx = raw_end
            .saturating_add(TURN_PAD_SAMPLES)
            .min(next_start_idx)
            .min(src.len());
        if end_idx > start_idx + 800 {
            let text = asr_engine.transcribe_segment_16k(&src[start_idx..end_idx]);
            let clean = text.trim();
            if !clean.is_empty() {
                out.push(MeetingUtterance {
                    id: out.len() + 1,
                    start_sec: (turn.start_sec * 10.0).round() / 10.0,
                    end_sec: (turn.end_sec * 10.0).round() / 10.0,
                    speaker_id: turn.speaker_id.clone(),
                    speaker_label: turn.speaker_label.clone(),
                    text: clean.to_string(),
                });
            }
        }
        on_progress(idx + 1, total);
    }
    out
}

pub fn format_timestamp_sec(sec: f64) -> String {
    let total = sec.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn chunk_meeting_utterances(utterances: &[MeetingUtterance], max_chars: usize) -> Vec<String> {
    if utterances.is_empty() {
        return Vec::new();
    }
    let cap = max_chars.max(400);
    let mut chunks = Vec::new();
    let mut current = String::new();
    for u in utterances {
        let line = format!(
            "[{}] [{}] {}",
            format_timestamp_sec(u.start_sec),
            u.speaker_label,
            u.text.trim()
        );
        if !current.is_empty() && current.chars().count() + line.chars().count() + 1 > cap {
            chunks.push(current);
            current = String::new();
        }
        if !current.is_empty() {
            current.push('\n');
        }
        current.push_str(&line);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

pub fn render_meeting_markdown(record: &MeetingRecord) -> String {
    let mode_text = match record.mode {
        MeetingMode::OfflineMic => "线下会议室（单麦克风声纹区分）",
        MeetingMode::OnlineDual => "线上会议（麦克风 + 系统内录双轨）",
    };
    let mut out = format!(
        "# {}\n\n- 记录时间：{}\n- 录制模式：{}\n- 会议时长：{}\n- 识别人数：{}\n\n{}\n\n---\n\n## 带声纹逐字稿\n\n",
        record.title,
        record.created_at,
        mode_text,
        format_timestamp_sec(record.duration_sec as f64),
        record.speaker_count,
        record.summary_markdown.trim()
    );
    for u in &record.utterances {
        out.push_str(&format!(
            "- `[{} - {}]` **{}**：{}\n",
            format_timestamp_sec(u.start_sec),
            format_timestamp_sec(u.end_sec),
            u.speaker_label,
            u.text
        ));
    }
    out
}

pub fn count_distinct_speakers(utterances: &[MeetingUtterance]) -> usize {
    utterances
        .iter()
        .map(|u| u.speaker_id.as_str())
        .collect::<BTreeSet<_>>()
        .len()
}

#[derive(Debug, Clone)]
pub struct MeetingMicroChunk {
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub context_prefix: Option<String>,
    pub utterances: Vec<MeetingUtterance>,
    pub raw_transcript: String,
    pub raw_plain_text: String,
}

#[derive(Debug, Clone)]
pub struct LocalStitchedSection {
    pub index: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    pub title: String,
    pub body: String,
    pub todos: Vec<String>,
    pub used_fallback: bool,
}

#[derive(Debug, Clone, Default)]
pub struct MeetingSummaryStats {
    pub pipeline: &'static str,
    pub chunk_count: usize,
    pub fallback_chunks: usize,
    pub overview_fallback: bool,
    pub raw_chars: usize,
    pub out_chars: usize,
    pub elapsed_ms: u64,
}

pub fn local_micro_chunk_budget(model_name: &str) -> (usize, f64) {
    let lower = model_name.trim().to_ascii_lowercase();
    if llm::is_dictation_polish_specialized_model(model_name)
        || lower.contains("1.7b")
        || lower.contains("2b")
        || lower.contains("0.8b")
        || lower.contains("1.5b")
    {
        (420, 90.0)
    } else {
        (650, 120.0)
    }
}

fn split_text_by_sentence_budget(text: &str, max_chars: usize) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let cap = max_chars.max(80);
    let total_chars = trimmed.chars().count();
    if total_chars <= cap {
        return vec![trimmed.to_string()];
    }

    let chars: Vec<char> = trimmed.chars().collect();
    let mut parts = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        let hard_end = (start + cap).min(chars.len());
        if hard_end == chars.len() {
            let s: String = chars[start..hard_end].iter().collect();
            let t = s.trim();
            if !t.is_empty() {
                parts.push(t.to_string());
            }
            break;
        }
        let min_break = start + (cap / 3).max(16);
        let mut split_at = None;
        for idx in (min_break..hard_end).rev() {
            if matches!(chars[idx], '。' | '！' | '？' | '.' | '!' | '?' | '\n') {
                split_at = Some(idx + 1);
                break;
            }
        }
        if split_at.is_none() {
            for idx in (min_break..hard_end).rev() {
                if matches!(chars[idx], '，' | ',' | '；' | ';' | ' ') {
                    split_at = Some(idx + 1);
                    break;
                }
            }
        }
        let end = split_at.unwrap_or(hard_end);
        let s: String = chars[start..end].iter().collect();
        let t = s.trim();
        if !t.is_empty() {
            parts.push(t.to_string());
        }
        start = end;
    }
    parts
}

fn split_oversized_utterance(u: &MeetingUtterance, max_chars: usize) -> Vec<MeetingUtterance> {
    let pieces = split_text_by_sentence_budget(&u.text, max_chars);
    if pieces.len() <= 1 {
        return vec![u.clone()];
    }
    let total_chars = pieces
        .iter()
        .map(|p| p.chars().count())
        .sum::<usize>()
        .max(1);
    let dur = (u.end_sec - u.start_sec).max(0.0);
    let mut consumed = 0usize;
    pieces
        .into_iter()
        .map(|p| {
            let len = p.chars().count();
            let s_sec = u.start_sec + dur * (consumed as f64 / total_chars as f64);
            consumed += len;
            let e_sec = u.start_sec + dur * (consumed as f64 / total_chars as f64);
            MeetingUtterance {
                id: u.id,
                start_sec: s_sec,
                end_sec: e_sec.max(s_sec),
                speaker_id: u.speaker_id.clone(),
                speaker_label: u.speaker_label.clone(),
                text: p,
            }
        })
        .collect()
}

fn chunk_plain_chars(utts: &[MeetingUtterance]) -> usize {
    utts.iter().map(|u| u.text.trim().chars().count()).sum()
}

fn trailing_chars_str(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    trimmed.chars().skip(count - max_chars).collect()
}

pub fn chunk_meeting_utterances_micro(
    utterances: &[MeetingUtterance],
    max_chars: usize,
    max_duration_sec: f64,
) -> Vec<MeetingMicroChunk> {
    let cap = max_chars.max(160);
    let dur_cap = max_duration_sec.max(15.0);
    let mut expanded: Vec<MeetingUtterance> = Vec::new();
    for u in utterances {
        let t = u.text.trim();
        if t.is_empty() {
            continue;
        }
        let cleaned_u = MeetingUtterance {
            text: t.to_string(),
            ..u.clone()
        };
        expanded.extend(split_oversized_utterance(&cleaned_u, cap));
    }
    if expanded.is_empty() {
        return Vec::new();
    }

    let mut groups: Vec<Vec<MeetingUtterance>> = Vec::new();
    let mut cur: Vec<MeetingUtterance> = Vec::new();
    let mut cur_chars = 0usize;
    let mut cur_start = 0.0f64;

    for u in expanded {
        let u_chars = u.text.chars().count();
        let exceeds_chars = !cur.is_empty() && cur_chars + u_chars > cap;
        let exceeds_dur =
            !cur.is_empty() && cur_chars >= 120 && (u.end_sec - cur_start) > dur_cap;
        if exceeds_chars || exceeds_dur {
            groups.push(cur);
            cur = Vec::new();
            cur_chars = 0;
        }
        if cur.is_empty() {
            cur_start = u.start_sec;
        }
        cur_chars += u_chars;
        cur.push(u);
    }
    if !cur.is_empty() {
        groups.push(cur);
    }

    // Merge tiny trailing orphan chunk if it fits reasonably into the previous chunk.
    if groups.len() >= 2 {
        let last_chars = chunk_plain_chars(groups.last().unwrap());
        let prev_chars = chunk_plain_chars(&groups[groups.len() - 2]);
        if last_chars < 100 && prev_chars + last_chars <= cap + 160 {
            let tail = groups.pop().unwrap();
            groups.last_mut().unwrap().extend(tail);
        }
    }

    let mut out = Vec::with_capacity(groups.len());
    let mut prev_tail: Option<String> = None;
    for (idx, utts) in groups.into_iter().enumerate() {
        let start_sec = utts.first().map(|u| u.start_sec).unwrap_or(0.0);
        let end_sec = utts.last().map(|u| u.end_sec).unwrap_or(start_sec);
        let raw_transcript = utts
            .iter()
            .map(|u| {
                format!(
                    "[{}] [{}] {}",
                    format_timestamp_sec(u.start_sec),
                    u.speaker_label,
                    u.text.trim()
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        let raw_plain_text = utts
            .iter()
            .map(|u| u.text.trim())
            .collect::<Vec<_>>()
            .join("\n");
        let next_tail = utts.last().map(|u| {
            format!("[{}] {}", u.speaker_label, trailing_chars_str(&u.text, 90))
        });
        out.push(MeetingMicroChunk {
            index: idx + 1,
            start_sec,
            end_sec,
            context_prefix: prev_tail.take(),
            utterances: utts,
            raw_transcript,
            raw_plain_text,
        });
        prev_tail = next_tail;
    }
    out
}

pub fn group_utterances_by_speaker(utterances: &[MeetingUtterance]) -> Vec<(String, String)> {
    let mut grouped: Vec<(String, String)> = Vec::new();
    for u in utterances {
        let text = u.text.trim();
        if text.is_empty() {
            continue;
        }
        if let Some((last_label, last_text)) = grouped.last_mut() {
            if *last_label == u.speaker_label {
                if !last_text.ends_with(['。', '！', '？', '.', '!', '?', '，', ',']) {
                    last_text.push('，');
                }
                last_text.push_str(text);
                continue;
            }
        }
        grouped.push((u.speaker_label.clone(), text.to_string()));
    }
    grouped
}

fn render_deterministic_cleaned_chunk_body(utterances: &[MeetingUtterance]) -> String {
    let grouped = group_utterances_by_speaker(utterances);
    grouped
        .into_iter()
        .filter_map(|(speaker, text)| {
            let cleaned = crate::domain::deterministic_clean_dictation(&text);
            let t = cleaned.trim();
            if t.is_empty() {
                None
            } else {
                Some(format!("- **[{speaker}]** {t}"))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn strip_speaker_and_bullet_prefix(line: &str) -> &str {
    let mut s = line
        .trim()
        .trim_start_matches(|c: char| matches!(c, '-' | '*' | '•' | '·' | ' ' | '\t'))
        .trim();
    if let Some(rest) = s.strip_prefix("**[") {
        if let Some(end) = rest.find("]**") {
            s = rest[end + 3..].trim();
        }
    } else if let Some(rest) = s.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            s = rest[end + 1..].trim();
        }
    }
    s.trim_start_matches(['：', ':', ' ']).trim()
}

fn derive_fallback_chunk_title(body: &str, chunk_index: usize) -> String {
    let first_line = body
        .lines()
        .map(strip_speaker_and_bullet_prefix)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if first_line.is_empty() {
        return format!("第 {chunk_index} 时段讨论");
    }
    let clause = first_line
        .split(['。', '！', '？', '；', ';', '\n'])
        .next()
        .unwrap_or(first_line)
        .trim();
    let trimmed = clause
        .trim_matches(|c: char| matches!(c, '，' | ',' | '。' | '.' | '"' | '\'' | '“' | '”'))
        .trim();
    if trimmed.is_empty() {
        return format!("第 {chunk_index} 时段讨论");
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 16 {
        trimmed.to_string()
    } else {
        chars.into_iter().take(16).collect::<String>().trim().to_string()
    }
}

pub fn validate_local_chunk_fidelity(raw_plain_text: &str, body: &str) -> bool {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return false;
    }
    let collapsed = crate::domain::collapse_repetition_loops(trimmed);
    let orig_len = trimmed.chars().count().max(1);
    let collapsed_len = collapsed.chars().count();
    if orig_len >= 40 && collapsed_len * 100 < orig_len * 65 {
        return false;
    }

    let body_no_tags = trimmed
        .lines()
        .map(strip_speaker_and_bullet_prefix)
        .collect::<Vec<_>>()
        .join("\n");
    let raw_units = crate::domain::count_content_units(raw_plain_text);
    let out_units = crate::domain::count_content_units(&body_no_tags);
    if out_units == 0 {
        return false;
    }
    if raw_units >= 40 && out_units * 100 < raw_units * 42 {
        return false;
    }
    if (15..40).contains(&raw_units) && out_units < 8 {
        return false;
    }
    true
}

fn normalize_todo_for_dedup(item: &str) -> String {
    crate::domain::strip_all_punctuation(item)
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

pub fn clean_and_dedup_todos(sections: &[LocalStitchedSection]) -> Vec<String> {
    let mut accepted: Vec<String> = Vec::new();
    let mut norm_keys: Vec<String> = Vec::new();

    for sec in sections {
        let mut per_sec = 0usize;
        for raw in &sec.todos {
            if per_sec >= 4 || accepted.len() >= 30 {
                break;
            }
            let mut item = raw.trim();
            for prefix in ["- [ ]", "- [x]", "- [X]", "* [ ]", "[ ]"] {
                if let Some(rest) = item.strip_prefix(prefix) {
                    item = rest.trim();
                    break;
                }
            }
            item = item
                .trim_start_matches(|c: char| matches!(c, '-' | '*' | '•' | '·' | ' ' | '\t'))
                .trim();
            let bytes = item.as_bytes();
            let mut digit_end = 0;
            while digit_end < bytes.len() && bytes[digit_end].is_ascii_digit() {
                digit_end += 1;
            }
            if digit_end > 0 {
                let rest = &item[digit_end..];
                if let Some(after) = rest
                    .strip_prefix('.')
                    .or_else(|| rest.strip_prefix('、'))
                    .or_else(|| rest.strip_prefix(')'))
                    .or_else(|| rest.strip_prefix('）'))
                {
                    item = after.trim();
                }
            }
            let lower = item
                .trim_matches(|c: char| matches!(c, '。' | '.' | '！' | '!' | '，' | ','))
                .trim()
                .to_ascii_lowercase();
            if lower.chars().count() < 3
                || matches!(
                    lower.as_str(),
                    "无" | "暂无" | "没有" | "无明确待办" | "暂无明确待办" | "无待办" | "暂无待办" | "none" | "n/a"
                )
            {
                continue;
            }

            let key = normalize_todo_for_dedup(item);
            if key.is_empty() {
                continue;
            }
            let is_dup = norm_keys.iter().any(|existing| {
                if existing == &key {
                    return true;
                }
                let a = existing.chars().count();
                let b = key.chars().count();
                let (min_len, max_len) = (a.min(b), a.max(b));
                if min_len >= 6 && max_len * 100 <= min_len * 120 {
                    return existing.contains(&key) || key.contains(existing);
                }
                false
            });
            if is_dup {
                continue;
            }
            norm_keys.push(key);
            accepted.push(item.to_string());
            per_sec += 1;
        }
    }
    accepted
}

pub fn build_local_overview_digest(
    sections: &[LocalStitchedSection],
    max_total_chars: usize,
) -> String {
    if sections.is_empty() {
        return String::new();
    }
    let per_excerpt = (max_total_chars / sections.len().max(1)).clamp(24, 110);
    sections
        .iter()
        .map(|sec| {
            let plain_body = sec
                .body
                .lines()
                .map(strip_speaker_and_bullet_prefix)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let excerpt: String = plain_body.chars().take(per_excerpt).collect();
            format!(
                "[{} - {}] {}：{}",
                format_timestamp_sec(sec.start_sec),
                format_timestamp_sec(sec.end_sec),
                sec.title,
                excerpt.trim()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn build_deterministic_overview(sections: &[LocalStitchedSection]) -> String {
    if sections.is_empty() {
        return "- 暂无有效发言。".to_string();
    }
    let n = sections.len();
    let indices: Vec<usize> = if n <= 10 {
        (0..n).collect()
    } else {
        (0..10)
            .map(|i| (i * (n - 1)) / 9)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    indices
        .into_iter()
        .map(|idx| {
            let sec = &sections[idx];
            format!(
                "- [{} - {}] {}",
                format_timestamp_sec(sec.start_sec),
                format_timestamp_sec(sec.end_sec),
                sec.title
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn assemble_local_high_fidelity_minutes(
    overview_bullets: &str,
    deduped_todos: &[String],
    sections: &[LocalStitchedSection],
) -> String {
    let mut out = String::new();
    out.push_str("## 会议概览\n");
    let ov = overview_bullets.trim();
    if ov.is_empty() {
        out.push_str("- 暂无有效概览。");
    } else {
        out.push_str(ov);
    }

    out.push_str("\n\n## 决议与待办事项\n");
    if deduped_todos.is_empty() {
        out.push_str("- 暂无明确待办");
    } else {
        for todo in deduped_todos {
            out.push_str(&format!("- [ ] {todo}\n"));
        }
        if out.ends_with('\n') {
            out.pop();
        }
    }

    out.push_str("\n\n## 分时段详版整理\n");
    for sec in sections {
        out.push_str(&format!(
            "\n### {}. [{} - {}] {}\n{}\n",
            sec.index,
            format_timestamp_sec(sec.start_sec),
            format_timestamp_sec(sec.end_sec),
            sec.title,
            sec.body.trim()
        ));
    }
    out.trim().to_string()
}

async fn rescue_speaker_blocks_body(
    endpoint: &llm::LlmEndpoint,
    hotwords: &[String],
    prev_context: Option<&str>,
    utterances: &[MeetingUtterance],
) -> String {
    let grouped = group_utterances_by_speaker(utterances);
    let mut lines = Vec::with_capacity(grouped.len());
    let mut rolling_prev = prev_context.map(ToString::to_string);
    for (speaker, raw_text) in grouped {
        let polished = match llm::polish_meeting_speaker_block_via_endpoint(
            endpoint,
            hotwords,
            rolling_prev.as_deref(),
            &raw_text,
        )
        .await
        {
            Ok((text, _)) if !text.trim().is_empty() => text.trim().to_string(),
            _ => crate::domain::deterministic_clean_dictation(&raw_text)
                .trim()
                .to_string(),
        };
        if !polished.is_empty() {
            let tail = trailing_chars_str(&polished, 60);
            rolling_prev = Some(format!("[{speaker}] {tail}"));
            lines.push(format!("- **[{speaker}]** {polished}"));
        }
    }
    if lines.is_empty() {
        render_deterministic_cleaned_chunk_body(utterances)
    } else {
        lines.join("\n")
    }
}

pub async fn generate_meeting_summary_with_stats<F>(
    endpoint: &llm::LlmEndpoint,
    custom_meeting_prompt: &str,
    hotwords: &[String],
    title: &str,
    mode: MeetingMode,
    utterances: &[MeetingUtterance],
    mut on_chunk_progress: F,
) -> (String, MeetingSummaryStats)
where
    F: FnMut(usize, usize),
{
    let started = Instant::now();
    let raw_chars: usize = utterances
        .iter()
        .map(|u| u.text.trim().chars().count())
        .sum();
    if utterances.is_empty() {
        let empty = "## 会议概览\n未检测到有效语音片段。\n\n## 核心议题与各方观点\n暂无有效发言。\n\n## 决议与待办事项\n暂无明确待办。".to_string();
        let stats = MeetingSummaryStats {
            pipeline: if endpoint.is_cloud {
                "cloud_standard"
            } else {
                "local_empty"
            },
            out_chars: empty.chars().count(),
            elapsed_ms: started.elapsed().as_millis() as u64,
            ..Default::default()
        };
        return (empty, stats);
    }

    let mode_label = match mode {
        MeetingMode::OfflineMic => "线下会议室（单麦声纹分离）",
        MeetingMode::OnlineDual => "线上会议（双轨内录 + 声纹分离）",
    };

    if endpoint.is_cloud {
        let chunks = chunk_meeting_utterances(utterances, 2400);
        let chunk_count = chunks.len().max(1);
        let md = if chunks.len() <= 1 {
            on_chunk_progress(1, 1);
            let single_text = chunks.into_iter().next().unwrap_or_default();
            match llm::synthesize_meeting_minutes_via_endpoint(
                endpoint,
                hotwords,
                title,
                mode_label,
                &single_text,
                true,
                custom_meeting_prompt,
            )
            .await
            {
                Ok(md) if !md.trim().is_empty() => md.trim().to_string(),
                Ok(_) => "大模型返回空纪要，请查看下方完整逐字稿或点击「重新生成纪要」。".to_string(),
                Err(e) => {
                    let short_err = crate::domain::summarize_user_error(&e);
                    format!(
                        "> {short_err}，已完整保留带声纹逐字稿；模型就绪后可点击「重新生成纪要」。"
                    )
                }
            }
        } else {
            let mut partials = Vec::with_capacity(chunks.len());
            let total = chunks.len();
            let mut early_err: Option<String> = None;
            for (idx, chunk) in chunks.iter().enumerate() {
                on_chunk_progress(idx + 1, total);
                match llm::summarize_meeting_chunk_via_endpoint(
                    endpoint,
                    hotwords,
                    idx + 1,
                    total,
                    chunk,
                    custom_meeting_prompt,
                )
                .await
                {
                    Ok(part) if !part.trim().is_empty() => {
                        partials.push(format!("### 第 {} 段要点\n{}", idx + 1, part.trim()));
                    }
                    Ok(_) => {}
                    Err(e) => {
                        let short_err = crate::domain::summarize_user_error(&e);
                        early_err = Some(format!(
                            "> 分块提炼失败（{short_err}），已完整保留带声纹逐字稿；模型就绪后可点击「重新生成纪要」。"
                        ));
                        break;
                    }
                }
            }
            if let Some(msg) = early_err {
                msg
            } else {
                let combined_partials = partials.join("\n\n");
                match llm::synthesize_meeting_minutes_via_endpoint(
                    endpoint,
                    hotwords,
                    title,
                    mode_label,
                    &combined_partials,
                    false,
                    custom_meeting_prompt,
                )
                .await
                {
                    Ok(md) if !md.trim().is_empty() => md.trim().to_string(),
                    Ok(_) => combined_partials,
                    Err(e) => {
                        let short_err = crate::domain::summarize_user_error(&e);
                        format!(
                            "> 分段要点已生成，但最终汇总失败（{short_err}）。\n\n{combined_partials}"
                        )
                    }
                }
            }
        };
        let stats = MeetingSummaryStats {
            pipeline: "cloud_standard",
            chunk_count,
            fallback_chunks: 0,
            overview_fallback: false,
            raw_chars,
            out_chars: md.chars().count(),
            elapsed_ms: started.elapsed().as_millis() as u64,
        };
        return (md, stats);
    }

    // Local model path (1.7B / 2B / 4B / 9B / any local GGUF):
    // Micro-chunk high-fidelity polishing + lossless chronological stitching + lightweight top overview.
    let (max_chars, max_duration_sec) = local_micro_chunk_budget(&endpoint.model);
    let micro_chunks = chunk_meeting_utterances_micro(utterances, max_chars, max_duration_sec);
    let total_chunks = micro_chunks.len();
    let total_steps = total_chunks + 1;
    let use_specialized = llm::is_dictation_polish_specialized_model(&endpoint.model);
    let pipeline = if use_specialized {
        "local_micro_stitch_specialized"
    } else {
        "local_micro_stitch_general"
    };

    let mut sections: Vec<LocalStitchedSection> = Vec::with_capacity(total_chunks);
    let mut fallback_chunks = 0usize;

    for (idx, chunk) in micro_chunks.iter().enumerate() {
        on_chunk_progress(idx + 1, total_steps);
        let time_range = format!(
            "{} - {}",
            format_timestamp_sec(chunk.start_sec),
            format_timestamp_sec(chunk.end_sec)
        );

        let sec = if use_specialized {
            let grouped = group_utterances_by_speaker(&chunk.utterances);
            let mut body_lines = Vec::with_capacity(grouped.len());
            let mut rolling_prev = chunk.context_prefix.clone();
            let mut chunk_used_fallback = false;
            let mut produced_any_block = false;
            for (speaker, raw_text) in grouped {
                match llm::polish_meeting_speaker_block_via_endpoint(
                    endpoint,
                    hotwords,
                    rolling_prev.as_deref(),
                    &raw_text,
                )
                .await
                {
                    Ok((polished, fb)) => {
                        produced_any_block = true;
                        chunk_used_fallback |= fb;
                        let line_text = if polished.trim().is_empty() {
                            chunk_used_fallback = true;
                            crate::domain::deterministic_clean_dictation(&raw_text)
                        } else {
                            polished
                        };
                        let trimmed_text = line_text.trim();
                        if !trimmed_text.is_empty() {
                            rolling_prev = Some(format!(
                                "[{speaker}] {}",
                                trailing_chars_str(trimmed_text, 60)
                            ));
                            body_lines.push(format!("- **[{speaker}]** {trimmed_text}"));
                        }
                    }
                    Err(e) => {
                        if idx == 0 && !produced_any_block {
                            let short_err = crate::domain::summarize_user_error(&e);
                            let msg = format!(
                                "> {short_err}，已完整保留带声纹逐字稿；模型就绪后可点击「重新生成纪要」。"
                            );
                            let stats = MeetingSummaryStats {
                                pipeline,
                                chunk_count: total_chunks,
                                fallback_chunks,
                                overview_fallback: true,
                                raw_chars,
                                out_chars: msg.chars().count(),
                                elapsed_ms: started.elapsed().as_millis() as u64,
                            };
                            return (msg, stats);
                        }
                        chunk_used_fallback = true;
                        let safe = crate::domain::deterministic_clean_dictation(&raw_text);
                        let trimmed_safe = safe.trim();
                        if !trimmed_safe.is_empty() {
                            body_lines.push(format!("- **[{speaker}]** {trimmed_safe}"));
                        }
                    }
                }
            }
            let body = if body_lines.is_empty() {
                render_deterministic_cleaned_chunk_body(&chunk.utterances)
            } else {
                body_lines.join("\n")
            };
            let meta = llm::extract_local_chunk_metadata_via_endpoint(endpoint, &body)
                .await
                .ok();
            let title_text = meta
                .as_ref()
                .and_then(|m| m.title.clone())
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| derive_fallback_chunk_title(&body, chunk.index));
            let todos = meta.map(|m| m.todos).unwrap_or_default();
            LocalStitchedSection {
                index: chunk.index,
                start_sec: chunk.start_sec,
                end_sec: chunk.end_sec,
                title: title_text,
                body,
                todos,
                used_fallback: chunk_used_fallback,
            }
        } else {
            match llm::polish_local_meeting_micro_chunk_via_endpoint(
                endpoint,
                hotwords,
                chunk.index,
                total_chunks,
                &time_range,
                chunk.context_prefix.as_deref(),
                &chunk.raw_transcript,
                custom_meeting_prompt,
            )
            .await
            {
                Ok(res) if validate_local_chunk_fidelity(&chunk.raw_plain_text, &res.body) => {
                    let sec_title = if res.title.trim().is_empty() {
                        derive_fallback_chunk_title(&res.body, chunk.index)
                    } else {
                        res.title
                    };
                    LocalStitchedSection {
                        index: chunk.index,
                        start_sec: chunk.start_sec,
                        end_sec: chunk.end_sec,
                        title: sec_title,
                        body: res.body,
                        todos: res.todos,
                        used_fallback: false,
                    }
                }
                Ok(res) => {
                    let rescued_body = rescue_speaker_blocks_body(
                        endpoint,
                        hotwords,
                        chunk.context_prefix.as_deref(),
                        &chunk.utterances,
                    )
                    .await;
                    let sec_title = if res.title.trim().is_empty() {
                        derive_fallback_chunk_title(&rescued_body, chunk.index)
                    } else {
                        res.title
                    };
                    LocalStitchedSection {
                        index: chunk.index,
                        start_sec: chunk.start_sec,
                        end_sec: chunk.end_sec,
                        title: sec_title,
                        body: rescued_body,
                        todos: res.todos,
                        used_fallback: true,
                    }
                }
                Err(e) => {
                    if idx == 0 {
                        let short_err = crate::domain::summarize_user_error(&e);
                        let msg = format!(
                            "> {short_err}，已完整保留带声纹逐字稿；模型就绪后可点击「重新生成纪要」。"
                        );
                        let stats = MeetingSummaryStats {
                            pipeline,
                            chunk_count: total_chunks,
                            fallback_chunks,
                            overview_fallback: true,
                            raw_chars,
                            out_chars: msg.chars().count(),
                            elapsed_ms: started.elapsed().as_millis() as u64,
                        };
                        return (msg, stats);
                    }
                    let rescued_body = rescue_speaker_blocks_body(
                        endpoint,
                        hotwords,
                        chunk.context_prefix.as_deref(),
                        &chunk.utterances,
                    )
                    .await;
                    LocalStitchedSection {
                        index: chunk.index,
                        start_sec: chunk.start_sec,
                        end_sec: chunk.end_sec,
                        title: derive_fallback_chunk_title(&rescued_body, chunk.index),
                        body: rescued_body,
                        todos: Vec::new(),
                        used_fallback: true,
                    }
                }
            }
        };

        if sec.used_fallback {
            fallback_chunks += 1;
        }
        sections.push(sec);
    }

    on_chunk_progress(total_steps, total_steps);
    let deduped_todos = clean_and_dedup_todos(&sections);
    let digest = build_local_overview_digest(&sections, 1200);
    let (overview_bullets, overview_fallback) = match llm::synthesize_local_meeting_overview_via_endpoint(
        endpoint,
        title,
        mode_label,
        &digest,
        custom_meeting_prompt,
    )
    .await
    {
        Ok(Some(bullets)) => (bullets, false),
        _ => (build_deterministic_overview(&sections), true),
    };
    let markdown = assemble_local_high_fidelity_minutes(&overview_bullets, &deduped_todos, &sections);
    let stats = MeetingSummaryStats {
        pipeline,
        chunk_count: total_chunks,
        fallback_chunks,
        overview_fallback,
        raw_chars,
        out_chars: markdown.chars().count(),
        elapsed_ms: started.elapsed().as_millis() as u64,
    };
    (markdown, stats)
}

#[allow(dead_code)]
pub async fn generate_meeting_summary_with_fallback<F>(
    endpoint: &llm::LlmEndpoint,
    custom_meeting_prompt: &str,
    hotwords: &[String],
    title: &str,
    mode: MeetingMode,
    utterances: &[MeetingUtterance],
    on_chunk_progress: F,
) -> String
where
    F: FnMut(usize, usize),
{
    generate_meeting_summary_with_stats(
        endpoint,
        custom_meeting_prompt,
        hotwords,
        title,
        mode,
        utterances,
        on_chunk_progress,
    )
    .await
    .0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeetingRecordSummary {
    pub id: String,
    pub title: String,
    pub mode: MeetingMode,
    pub created_at: String,
    pub duration_sec: u64,
    pub speaker_count: usize,
    pub markdown_path: String,
}

pub fn scoped_meetings_dir(meetings_dir: &Path, scope: RecordScope) -> PathBuf {
    match scope {
        RecordScope::Local => meetings_dir.join("local"),
        RecordScope::Cloud => meetings_dir.join("cloud"),
    }
}

fn validate_meeting_id(id: &str) -> Result<&str, String> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed == "local"
        || trimmed == "cloud"
        || trimmed.contains("..")
        || trimmed.contains('/')
        || trimmed.contains('\\')
    {
        return Err("无效的会议记录 ID".to_string());
    }
    Ok(trimmed)
}

fn has_meeting_audio_file(dir: &Path) -> bool {
    dir.join("mic.wav").is_file() || dir.join("mic.shionwav").is_file()
}

fn build_orphan_recovery_record(dir: &Path) -> Option<MeetingRecord> {
    if !has_meeting_audio_file(dir) {
        return None;
    }
    let id = dir.file_name().and_then(|s| s.to_str())?.to_string();
    let has_sys = dir.join("sys.wav").is_file() || dir.join("sys.shionwav").is_file();
    let mode = if has_sys {
        MeetingMode::OnlineDual
    } else {
        MeetingMode::OfflineMic
    };
    let mic_bytes = fs::metadata(dir.join("mic.shionwav"))
        .or_else(|_| fs::metadata(dir.join("mic.wav")))
        .map(|m| m.len())
        .unwrap_or(0);
    let est_sec = (mic_bytes / (SAMPLE_RATE_16K as u64 * 2)).max(1);
    Some(MeetingRecord {
        id: id.clone(),
        title: format!("待恢复转写会议 {id}"),
        mode,
        created_at: id,
        duration_sec: est_sec,
        speaker_count: 0,
        utterances: Vec::new(),
        summary_markdown: "> 检测到已保存的会议录音文件，尚未完成整理。点击右上角「重新生成纪要」即可从本地录音恢复完整逐字稿与纪要。".to_string(),
        markdown_path: String::new(),
    })
}

fn resolve_existing_meeting_dir(
    meetings_dir: &Path,
    scope: RecordScope,
    id: &str,
) -> Option<PathBuf> {
    let scoped = scoped_meetings_dir(meetings_dir, scope).join(id);
    if scoped.is_dir() {
        return Some(scoped);
    }
    if scope == RecordScope::Local {
        let legacy = meetings_dir.join(id);
        if legacy.is_dir()
            && (legacy.join("record.shionmeet").is_file()
                || legacy.join("record.json").is_file()
                || has_meeting_audio_file(&legacy))
        {
            return Some(legacy);
        }
    }
    None
}

fn save_meeting_to_dir(
    dir: &Path,
    logs_dir: &Path,
    record: &mut MeetingRecord,
) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("创建会议归档目录失败: {e}"))?;
    let repo = crate::infra::sealed_repo::SealedRepository::new(logs_dir);

    if repo.is_sealed() {
        let shionmeet_path = dir.join("record.shionmeet");
        let json_path = dir.join("record.json");
        record.markdown_path = shionmeet_path.to_string_lossy().to_string();
        let pt = serde_json::to_vec(record)
            .map_err(|e| format!("序列化加密会议记录失败: {e}"))?;
        repo.save_blob(&shionmeet_path, &json_path, &pt)?;
        let _ = fs::remove_file(dir.join("meeting_minutes.md"));
        return Ok(());
    }

    let md_path = dir.join("meeting_minutes.md");
    record.markdown_path = md_path.to_string_lossy().to_string();
    let md_content = render_meeting_markdown(record);
    fs::write(&md_path, md_content).map_err(|e| format!("写入会议 Markdown 失败: {e}"))?;

    let json_path = dir.join("record.json");
    let json = serde_json::to_string_pretty(record)
        .map_err(|e| format!("序列化会议记录失败: {e}"))?;
    fs::write(&json_path, json).map_err(|e| format!("写入 record.json 失败: {e}"))?;
    Ok(())
}

fn encrypt_all_wavs_in_dir(
    src_dir: &Path,
    dst_dir: &Path,
    public_key: &[u8; 32],
) -> Result<(), String> {
    crate::infra::sealed_repo::SealedRepository::seal_wavs_in_dir(public_key, src_dir, dst_dir)
}

fn move_file_across_dirs(src: &Path, dst: &Path) -> Result<(), String> {
    if src == dst || !src.is_file() {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建会议目录失败: {e}"))?;
    }
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    fs::copy(src, dst).map_err(|e| format!("复制会议音频失败 ({}): {e}", src.display()))?;
    fs::remove_file(src).map_err(|e| format!("清理原会议音频失败 ({}): {e}", src.display()))?;
    Ok(())
}

pub fn encrypt_meeting_audio_files_if_vault(
    logs_dir: &Path,
    dest_dir: &Path,
    mic_wav: &Path,
    sys_wav: Option<&Path>,
) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建会议归档目录失败: {e}"))?;
    let pk_opt = crate::infra::sealed_repo::SealedRepository::new(logs_dir).public_key()?;

    let mut orig_parents: Vec<PathBuf> = Vec::new();
    for wav_opt in [Some(mic_wav), sys_wav] {
        let Some(wav_path) = wav_opt else {
            continue;
        };
        if !wav_path.is_file() {
            continue;
        }
        if let Some(parent) = wav_path.parent() {
            if parent != dest_dir && !orig_parents.iter().any(|p| p == parent) {
                orig_parents.push(parent.to_path_buf());
            }
        }
        if let Some(ref pk) = pk_opt {
            let stem = wav_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("audio");
            let dst_enc = dest_dir.join(format!("{stem}.shionwav"));
            crate::infra::sealed_repo::encrypt_and_remove_wav(pk, wav_path, &dst_enc)?;
        } else if wav_path.parent() != Some(dest_dir) {
            if let Some(fname) = wav_path.file_name() {
                move_file_across_dirs(wav_path, &dest_dir.join(fname))?;
            }
        }
    }

    for parent in orig_parents {
        if fs::read_dir(&parent)
            .map(|mut rd| rd.next().is_none())
            .unwrap_or(false)
        {
            let _ = fs::remove_dir(&parent);
        }
    }
    Ok(())
}

fn migrate_json_in_meeting_dir(
    src_dir: &Path,
    dst_dir: &Path,
    public_key: &[u8; 32],
) -> Result<(), String> {
    let json_path = src_dir.join("record.json");
    let shionmeet_path = dst_dir.join("record.shionmeet");
    if json_path.is_file() {
        if let Ok(raw) = fs::read(&json_path) {
            if let Ok(mut rec) = serde_json::from_slice::<MeetingRecord>(&raw) {
                fs::create_dir_all(dst_dir)
                    .map_err(|e| format!("创建加密会议目录失败: {e}"))?;
                rec.markdown_path = shionmeet_path.to_string_lossy().to_string();
                let pt = serde_json::to_vec(&rec)
                    .map_err(|e| format!("序列化迁移会议失败: {e}"))?;
                let env = crate::infra::sealed_repo::encrypt_envelope(public_key, &pt)?;
                fs::write(&shionmeet_path, env)
                    .map_err(|e| format!("写入加密迁移会议失败: {e}"))?;
                let _ = fs::remove_file(&json_path);
                let _ = fs::remove_file(src_dir.join("meeting_minutes.md"));
            }
        }
    } else if shionmeet_path.is_file() {
        let _ = fs::remove_file(src_dir.join("meeting_minutes.md"));
    }
    Ok(())
}

pub fn migrate_plaintext_meetings_to_vault(
    meetings_dir: &Path,
    public_key: &[u8; 32],
) -> Result<(), String> {
    let local_root = scoped_meetings_dir(meetings_dir, RecordScope::Local);
    let cloud_root = scoped_meetings_dir(meetings_dir, RecordScope::Cloud);

    // 1. Migrate scoped local/ and cloud/ meeting folders (records + WAV audio).
    for dir in [&local_root, &cloud_root] {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            migrate_json_in_meeting_dir(&p, &p, public_key)?;
            encrypt_all_wavs_in_dir(&p, &p, public_key)?;
        }
    }

    // 2. Migrate root meetings_dir/ folders, folding orphan WAV folders into matching scoped folders.
    if let Ok(entries) = fs::read_dir(meetings_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name == "local" || name == "cloud" {
                continue;
            }

            let scoped_local = local_root.join(name);
            let scoped_cloud = cloud_root.join(name);
            let matching_scoped = if scoped_local.is_dir() {
                Some(scoped_local)
            } else if scoped_cloud.is_dir() {
                Some(scoped_cloud)
            } else {
                None
            };

            if let Some(dest) = matching_scoped {
                if !dest.join("record.shionmeet").is_file() {
                    migrate_json_in_meeting_dir(&p, &dest, public_key)?;
                } else {
                    let _ = fs::remove_file(p.join("record.json"));
                    let _ = fs::remove_file(p.join("meeting_minutes.md"));
                }
                encrypt_all_wavs_in_dir(&p, &dest, public_key)?;
                if fs::read_dir(&p)
                    .map(|mut rd| rd.next().is_none())
                    .unwrap_or(false)
                {
                    let _ = fs::remove_dir(&p);
                }
            } else {
                migrate_json_in_meeting_dir(&p, &p, public_key)?;
                encrypt_all_wavs_in_dir(&p, &p, public_key)?;
            }
        }
    }
    Ok(())
}

pub fn save_meeting_record_vault(
    meetings_dir: &Path,
    scope: RecordScope,
    logs_dir: &Path,
    record: &mut MeetingRecord,
) -> Result<(), String> {
    let id = validate_meeting_id(&record.id)?.to_string();
    let dir = resolve_existing_meeting_dir(meetings_dir, scope, &id)
        .unwrap_or_else(|| scoped_meetings_dir(meetings_dir, scope).join(&id));
    save_meeting_to_dir(&dir, logs_dir, record)
}

fn load_meeting_from_dir(
    dir: &Path,
    logs_dir: &Path,
    vault: &crate::vault::VaultManager,
) -> Result<MeetingRecord, String> {
    vault.require_unlocked(logs_dir)?;
    let shionmeet_path = dir.join("record.shionmeet");
    if shionmeet_path.is_file() {
        let env = fs::read_to_string(&shionmeet_path)
            .map_err(|e| format!("读取加密会议记录失败 ({}): {e}", shionmeet_path.display()))?;
        let pt = vault.decrypt_for_vault(logs_dir, &env)?;
        return serde_json::from_slice::<MeetingRecord>(&pt)
            .map_err(|e| format!("解析加密会议记录失败: {e}"));
    }
    let json_path = dir.join("record.json");
    if json_path.is_file() {
        let content = fs::read_to_string(&json_path)
            .map_err(|e| format!("读取会议记录失败 ({}): {e}", json_path.display()))?;
        return serde_json::from_str(&content).map_err(|e| format!("解析会议记录失败: {e}"));
    }
    build_orphan_recovery_record(dir)
        .ok_or_else(|| format!("读取会议记录失败 ({}): 缺少记录与音频", json_path.display()))
}

pub fn load_meeting_record_vault(
    meetings_dir: &Path,
    scope: RecordScope,
    logs_dir: &Path,
    vault: &crate::vault::VaultManager,
    id: &str,
) -> Result<MeetingRecord, String> {
    let id = validate_meeting_id(id)?;
    vault.require_unlocked(logs_dir)?;
    let dir = resolve_existing_meeting_dir(meetings_dir, scope, id)
        .ok_or_else(|| format!("未找到对应作用域的会议记录 ({id})"))?;
    load_meeting_from_dir(&dir, logs_dir, vault)
}

fn collect_meeting_summaries_from_dir(
    search_dir: &Path,
    logs_dir: &Path,
    vault: &crate::vault::VaultManager,
    seen_ids: &mut std::collections::HashSet<String>,
    items: &mut Vec<MeetingRecordSummary>,
) {
    let Ok(entries) = fs::read_dir(search_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_dir() {
            continue;
        }
        if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
            if name == "local" || name == "cloud" {
                continue;
            }
        }
        if !p.join("record.shionmeet").is_file()
            && !p.join("record.json").is_file()
            && !has_meeting_audio_file(&p)
        {
            continue;
        }
        if let Ok(rec) = load_meeting_from_dir(&p, logs_dir, vault) {
            if seen_ids.insert(rec.id.clone()) {
                items.push(MeetingRecordSummary {
                    id: rec.id,
                    title: rec.title,
                    mode: rec.mode,
                    created_at: rec.created_at,
                    duration_sec: rec.duration_sec,
                    speaker_count: rec.speaker_count,
                    markdown_path: rec.markdown_path,
                });
            }
        }
    }
}

pub fn list_meeting_records_vault(
    meetings_dir: &Path,
    scope: RecordScope,
    logs_dir: &Path,
    vault: &crate::vault::VaultManager,
) -> Result<Vec<MeetingRecordSummary>, String> {
    vault.require_unlocked(logs_dir)?;
    let mut seen_ids = std::collections::HashSet::new();
    let mut items = Vec::new();
    let scoped = scoped_meetings_dir(meetings_dir, scope);
    collect_meeting_summaries_from_dir(&scoped, logs_dir, vault, &mut seen_ids, &mut items);
    if scope == RecordScope::Local {
        collect_meeting_summaries_from_dir(meetings_dir, logs_dir, vault, &mut seen_ids, &mut items);
    }
    items.sort_by(|a, b| b.id.cmp(&a.id));
    Ok(items)
}

pub fn rename_speaker_in_record_vault(
    meetings_dir: &Path,
    scope: RecordScope,
    logs_dir: &Path,
    vault: &crate::vault::VaultManager,
    id: &str,
    speaker_id: &str,
    new_label: &str,
) -> Result<MeetingRecord, String> {
    let clean_label = new_label.trim();
    if clean_label.is_empty() {
        return Err("发言人名称不能为空".to_string());
    }
    let mut rec = load_meeting_record_vault(meetings_dir, scope, logs_dir, vault, id)?;
    let mut changed = false;
    for u in &mut rec.utterances {
        if u.speaker_id == speaker_id {
            u.speaker_label = clean_label.to_string();
            changed = true;
        }
    }
    if !changed {
        return Err(format!("未找到说话人 {speaker_id}"));
    }
    save_meeting_record_vault(meetings_dir, scope, logs_dir, &mut rec)?;
    Ok(rec)
}

pub fn delete_meeting_record_scoped(
    meetings_dir: &Path,
    scope: RecordScope,
    logs_dir: &Path,
    vault: &crate::vault::VaultManager,
    id: &str,
) -> Result<(), String> {
    let id = validate_meeting_id(id)?;
    vault.require_unlocked(logs_dir)?;
    if let Some(dir) = resolve_existing_meeting_dir(meetings_dir, scope, id) {
        fs::remove_dir_all(&dir).map_err(|e| format!("删除会议记录失败: {e}"))?;
    }
    let orphan_root = meetings_dir.join(id);
    if orphan_root.is_dir()
        && !orphan_root.join("record.shionmeet").is_file()
        && !orphan_root.join("record.json").is_file()
    {
        let _ = fs::remove_dir_all(&orphan_root);
    }
    Ok(())
}

pub fn new_meeting_session_id() -> String {
    Local::now().format("%Y%m%d_%H%M%S").to_string()
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn save_meeting_record(meetings_dir: &Path, record: &mut MeetingRecord) -> Result<(), String> {
    let dir = meetings_dir.join(&record.id);
    fs::create_dir_all(&dir).map_err(|e| format!("创建会议归档目录失败: {e}"))?;

    let md_path = dir.join("meeting_minutes.md");
    record.markdown_path = md_path.to_string_lossy().to_string();
    let md_content = render_meeting_markdown(record);
    fs::write(&md_path, md_content).map_err(|e| format!("写入会议 Markdown 失败: {e}"))?;

    let json_path = dir.join("record.json");
    let json = serde_json::to_string_pretty(record)
        .map_err(|e| format!("序列化会议记录失败: {e}"))?;
    fs::write(&json_path, json).map_err(|e| format!("写入 record.json 失败: {e}"))?;
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn load_meeting_record(meetings_dir: &Path, id: &str) -> Result<MeetingRecord, String> {
    let json_path = meetings_dir.join(id).join("record.json");
    let content = fs::read_to_string(&json_path)
        .map_err(|e| format!("读取会议记录失败 ({}): {e}", json_path.display()))?;
    serde_json::from_str(&content).map_err(|e| format!("解析会议记录失败: {e}"))
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn list_meeting_records(meetings_dir: &Path) -> Vec<MeetingRecordSummary> {
    let Ok(entries) = fs::read_dir(meetings_dir) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() && p.join("record.json").is_file() {
            if let Ok(content) = fs::read_to_string(p.join("record.json")) {
                if let Ok(rec) = serde_json::from_str::<MeetingRecord>(&content) {
                    items.push(MeetingRecordSummary {
                        id: rec.id,
                        title: rec.title,
                        mode: rec.mode,
                        created_at: rec.created_at,
                        duration_sec: rec.duration_sec,
                        speaker_count: rec.speaker_count,
                        markdown_path: rec.markdown_path,
                    });
                }
            }
        }
    }
    items.sort_by(|a, b| b.id.cmp(&a.id));
    items
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn rename_speaker_in_record(
    meetings_dir: &Path,
    id: &str,
    speaker_id: &str,
    new_label: &str,
) -> Result<MeetingRecord, String> {
    let clean_label = new_label.trim();
    if clean_label.is_empty() {
        return Err("发言人名称不能为空".to_string());
    }
    let mut rec = load_meeting_record(meetings_dir, id)?;
    let mut changed = false;
    for u in &mut rec.utterances {
        if u.speaker_id == speaker_id {
            u.speaker_label = clean_label.to_string();
            changed = true;
        }
    }
    if !changed {
        return Err(format!("未找到说话人 {speaker_id}"));
    }
    save_meeting_record(meetings_dir, &mut rec)?;
    Ok(rec)
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn delete_meeting_record(meetings_dir: &Path, id: &str) -> Result<(), String> {
    let dir = meetings_dir.join(id);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("删除会议记录失败: {e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "shion_type_meeting_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ))
    }

    #[test]
    fn wav_writer_and_reader_round_trip() {
        let dir = temp_dir("wav");
        let wav = dir.join("test.wav");
        {
            let mut w = StreamingWavWriter::create(&wav).unwrap();
            w.write_f32_samples(&[0.0, 0.5, -0.5, 0.25]).unwrap();
            w.finalize().unwrap();
        }
        let read_back = read_wav_16k_f32(&wav).unwrap();
        assert_eq!(read_back.len(), 4);
        assert!((read_back[1] - 0.5).abs() < 0.001);
        assert!((read_back[2] + 0.5).abs() < 0.001);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn merge_and_sort_turns_combines_adjacent_same_speaker() {
        let turns = vec![
            RawSpeakerTurn {
                start_sec: 5.0,
                end_sec: 8.0,
                speaker_id: "remote_0".into(),
                speaker_label: "参会人 1".into(),
            },
            RawSpeakerTurn {
                start_sec: 0.5,
                end_sec: 2.0,
                speaker_id: "me".into(),
                speaker_label: "我".into(),
            },
            RawSpeakerTurn {
                start_sec: 2.6,
                end_sec: 4.5,
                speaker_id: "me".into(),
                speaker_label: "我".into(),
            },
            RawSpeakerTurn {
                start_sec: 9.0,
                end_sec: 12.0,
                speaker_id: "remote_0".into(),
                speaker_label: "参会人 1".into(),
            },
        ];
        let merged = merge_and_sort_turns(turns, 1.2, 22.0);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].speaker_id, "me");
        assert!((merged[0].start_sec - 0.5).abs() < 1e-6);
        assert!((merged[0].end_sec - 4.5).abs() < 1e-6);
        assert_eq!(merged[1].speaker_id, "remote_0");
        assert!((merged[1].end_sec - 12.0).abs() < 1e-6);
    }

    #[test]
    fn chunk_utterances_and_rename_speaker_persist_cleanly() {
        let dir = temp_dir("persist");
        let utterances: Vec<MeetingUtterance> = (0..10)
            .map(|i| MeetingUtterance {
                id: i + 1,
                start_sec: (i * 15) as f64,
                end_sec: ((i + 1) * 15) as f64,
                speaker_id: if i % 2 == 0 { "me".into() } else { "remote_0".into() },
                speaker_label: if i % 2 == 0 { "我".into() } else { "参会人 1".into() },
                text: "这是一段包含发货仓和拣备仓补货波次说明的测试文本内容。".repeat(4),
            })
            .collect();

        let chunks = chunk_meeting_utterances(&utterances, 450);
        assert!(chunks.len() >= 3);
        assert!(chunks[0].contains("[00:00] [我]"));

        let mut rec = MeetingRecord {
            id: "20261213_010000".into(),
            title: "仓储周会".into(),
            mode: MeetingMode::OnlineDual,
            created_at: "2026-12-13 01:00".into(),
            duration_sec: 150,
            speaker_count: count_distinct_speakers(&utterances),
            utterances,
            summary_markdown: "## 会议概览\n讨论补货流程".into(),
            markdown_path: String::new(),
        };
        save_meeting_record(&dir, &mut rec).unwrap();
        let renamed = rename_speaker_in_record(&dir, "20261213_010000", "remote_0", "王总监").unwrap();
        assert!(renamed.utterances[1].speaker_label == "王总监");
        let md = fs::read_to_string(&renamed.markdown_path).unwrap();
        assert!(md.contains("**王总监**"));
        assert_eq!(list_meeting_records(&dir).len(), 1);
        delete_meeting_record(&dir, "20261213_010000").unwrap();
        assert_eq!(list_meeting_records(&dir).len(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn vaulted_meetings_encrypt_migrate_and_isolate_local_vs_cloud() {
        let base = temp_dir("vault_meetings");
        let logs_dir = base.join("logs");
        let meetings_dir = base.join("meetings");
        fs::create_dir_all(&logs_dir).unwrap();
        fs::create_dir_all(&meetings_dir).unwrap();

        // Pre-existing legacy plaintext meeting before PIN setup.
        let mut legacy = MeetingRecord {
            id: "20261212_100000".into(),
            title: "旧版遗留会议".into(),
            mode: MeetingMode::OnlineDual,
            created_at: "2026-12-12 10:00".into(),
            duration_sec: 90,
            speaker_count: 1,
            utterances: vec![MeetingUtterance {
                id: 1,
                start_sec: 0.0,
                end_sec: 10.0,
                speaker_id: "me".into(),
                speaker_label: "我".into(),
                text: "讨论核心仓储机密方案".into(),
            }],
            summary_markdown: "## 会议概览\n遗留核心讨论".into(),
            markdown_path: String::new(),
        };
        save_meeting_record(&meetings_dir, &mut legacy).unwrap();
        assert!(meetings_dir.join("20261212_100000").join("record.json").is_file());

        let mut mgr = crate::vault::VaultManager::new();
        mgr.setup_pin_with_hook(&logs_dir, "AA1122", "AA1122", |pk| {
            migrate_plaintext_meetings_to_vault(&meetings_dir, pk)
        })
            .unwrap();
        assert!(!meetings_dir.join("20261212_100000").join("record.json").exists());
        assert!(meetings_dir.join("20261212_100000").join("record.shionmeet").is_file());

        // Lock vault and save new cloud & local meetings (must encrypt with public key while locked).
        mgr.lock();
        let mut cloud_rec = MeetingRecord {
            id: "20261213_140000".into(),
            title: "云端模型纪要会议".into(),
            mode: MeetingMode::OnlineDual,
            created_at: "2026-12-13 14:00".into(),
            duration_sec: 120,
            speaker_count: 1,
            utterances: vec![],
            summary_markdown: "## 会议概览\n云端内容".into(),
            markdown_path: String::new(),
        };
        save_meeting_record_vault(
            &meetings_dir,
            RecordScope::Cloud,
            &logs_dir,
            &mut cloud_rec,
        )
        .unwrap();
        let disk_cipher = fs::read_to_string(
            meetings_dir.join("cloud").join("20261213_140000").join("record.shionmeet"),
        )
        .unwrap();
        assert!(!disk_cipher.contains("云端模型纪要会议"));

        // Must deny listing while locked.
        assert!(list_meeting_records_vault(
            &meetings_dir,
            RecordScope::Local,
            &logs_dir,
            &mgr,
        )
        .is_err());

        mgr.unlock(&logs_dir, "AA1122").unwrap();
        let local_list = list_meeting_records_vault(
            &meetings_dir,
            RecordScope::Local,
            &logs_dir,
            &mgr,
        )
        .unwrap();
        let cloud_list = list_meeting_records_vault(
            &meetings_dir,
            RecordScope::Cloud,
            &logs_dir,
            &mgr,
        )
        .unwrap();
        assert_eq!(local_list.len(), 1);
        assert_eq!(local_list[0].id, "20261212_100000");
        assert_eq!(cloud_list.len(), 1);
        assert_eq!(cloud_list[0].id, "20261213_140000");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn vaulted_meetings_encrypt_and_migrate_wav_audio_including_orphan_root() {
        fn write_demo_wav(path: &Path, samples: &[f32]) {
            let mut w = StreamingWavWriter::create(path).unwrap();
            w.write_f32_samples(samples).unwrap();
            w.finalize().unwrap();
        }

        let base = temp_dir("vault_meeting_wavs");
        let logs_dir = base.join("logs");
        let meetings_dir = base.join("meetings");
        fs::create_dir_all(&logs_dir).unwrap();
        fs::create_dir_all(&meetings_dir).unwrap();

        // 1. Legacy meeting with plaintext record.json + mic.wav + sys.wav
        let legacy_dir = meetings_dir.join("20261212_090000");
        fs::create_dir_all(&legacy_dir).unwrap();
        let legacy_samples: Vec<f32> = vec![0.1, -0.2, 0.35, -0.4];
        write_demo_wav(&legacy_dir.join("mic.wav"), &legacy_samples);
        write_demo_wav(&legacy_dir.join("sys.wav"), &legacy_samples);
        let legacy_mic_bytes = fs::read(legacy_dir.join("mic.wav")).unwrap();
        let mut legacy = MeetingRecord {
            id: "20261212_090000".into(),
            title: "旧版遗留录音".into(),
            mode: MeetingMode::OnlineDual,
            created_at: "2026-12-12 09:00".into(),
            duration_sec: 12,
            speaker_count: 1,
            utterances: vec![],
            summary_markdown: "ok".into(),
            markdown_path: String::new(),
        };
        save_meeting_record(&meetings_dir, &mut legacy).unwrap();

        // 2. Orphan root audio folder whose encrypted record lives under meetings/local/<id>/
        let orphan_root_dir = meetings_dir.join("20261213_100000");
        let orphan_scoped_dir = scoped_meetings_dir(&meetings_dir, RecordScope::Local)
            .join("20261213_100000");
        fs::create_dir_all(&orphan_root_dir).unwrap();
        fs::create_dir_all(&orphan_scoped_dir).unwrap();
        write_demo_wav(&orphan_root_dir.join("mic.wav"), &legacy_samples);

        let mut mgr = crate::vault::VaultManager::new();
        mgr.setup_pin_with_hook(&logs_dir, "AA1122", "AA1122", |pk| {
            migrate_plaintext_meetings_to_vault(&meetings_dir, pk)
        })
            .unwrap();

        let mut orphan_rec = MeetingRecord {
            id: "20261213_100000".into(),
            title: "跨目录录音迁移".into(),
            mode: MeetingMode::OfflineMic,
            created_at: "2026-12-13 10:00".into(),
            duration_sec: 5,
            speaker_count: 1,
            utterances: vec![],
            summary_markdown: "ok".into(),
            markdown_path: String::new(),
        };
        save_meeting_record_vault(
            &meetings_dir,
            RecordScope::Local,
            &logs_dir,
            &mut orphan_rec,
        )
        .unwrap();
        write_demo_wav(&orphan_root_dir.join("mic.wav"), &legacy_samples);
        let pk = crate::vault::load_public_key_if_initialized(&logs_dir)
            .unwrap()
            .unwrap();
        migrate_plaintext_meetings_to_vault(&meetings_dir, &pk).unwrap();

        // Plaintext WAVs must be gone everywhere and encrypted .shionwav must decrypt cleanly.
        assert!(!legacy_dir.join("mic.wav").exists());
        assert!(!legacy_dir.join("sys.wav").exists());
        assert!(legacy_dir.join("mic.shionwav").is_file());
        assert!(legacy_dir.join("sys.shionwav").is_file());
        assert!(!orphan_root_dir.exists());
        assert!(orphan_scoped_dir.join("mic.shionwav").is_file());

        let dec_legacy = mgr
            .decrypt_audio_file(&logs_dir, &legacy_dir.join("mic.shionwav"))
            .unwrap();
        assert_eq!(dec_legacy, legacy_mic_bytes);

        // 3. New meeting recording while vault is locked must encrypt directly into scoped dest_dir
        mgr.lock();
        let new_dest = scoped_meetings_dir(&meetings_dir, RecordScope::Cloud)
            .join("20261214_010000");
        fs::create_dir_all(&new_dest).unwrap();
        let mic_tmp = new_dest.join("mic.wav");
        write_demo_wav(&mic_tmp, &legacy_samples);
        encrypt_meeting_audio_files_if_vault(&logs_dir, &new_dest, &mic_tmp, None).unwrap();
        assert!(!mic_tmp.exists());
        assert!(new_dest.join("mic.shionwav").is_file());

        mgr.unlock(&logs_dir, "AA1122").unwrap();
        assert_eq!(
            mgr.decrypt_audio_file(&logs_dir, &new_dest.join("mic.shionwav"))
                .unwrap(),
            legacy_mic_bytes
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn recoverable_draft_and_orphan_fallback_prevent_meeting_loss() {
        let base = temp_dir("orphan_recovery");
        let logs_dir = base.join("logs");
        let meetings_dir = base.join("meetings");
        fs::create_dir_all(&logs_dir).unwrap();
        fs::create_dir_all(&meetings_dir).unwrap();

        let id = "20261216_030000";
        let orphan_dir = scoped_meetings_dir(&meetings_dir, RecordScope::Local).join(id);
        fs::create_dir_all(&orphan_dir).unwrap();
        let samples = vec![0.15_f32; SAMPLE_RATE_16K as usize * 2];
        let mut w = StreamingWavWriter::create(&orphan_dir.join("mic.wav")).unwrap();
        w.write_f32_samples(&samples).unwrap();
        w.finalize().unwrap();

        let mgr = crate::vault::VaultManager::new();
        let listed =
            list_meeting_records_vault(&meetings_dir, RecordScope::Local, &logs_dir, &mgr).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, id);

        let loaded =
            load_meeting_record_vault(&meetings_dir, RecordScope::Local, &logs_dir, &mgr, id)
                .unwrap();
        assert!(loaded.utterances.is_empty());

        let audio = read_meeting_audio_samples(
            &meetings_dir,
            RecordScope::Local,
            &logs_dir,
            &mgr,
            id,
            "mic",
        )
        .unwrap()
        .expect("recoverable audio bytes");
        assert_eq!(audio.len(), samples.len());

        let mut draft = build_recoverable_draft_record(
            id,
            MeetingMode::OfflineMic,
            "2026-12-16 03:00",
            120,
            "> stage 1",
        );
        save_meeting_record_vault(&meetings_dir, RecordScope::Local, &logs_dir, &mut draft)
            .unwrap();
        let loaded_draft =
            load_meeting_record_vault(&meetings_dir, RecordScope::Local, &logs_dir, &mgr, id)
                .unwrap();
        assert_eq!(loaded_draft.duration_sec, 120);

        let _ = fs::remove_dir_all(&base);
    }

    fn make_synthetic_five_min_meeting() -> Vec<MeetingUtterance> {
        let topics = [
            ("me", "我", "嗯今天我们复盘一下这个本地语音输入法的性能优化进展，目前延迟已经从 3.2 秒压到了 0.4 秒左右，主要靠边说边整理和 KV 缓存复用。"),
            ("remote_0", "参会人 1", "对，而且那个长会议总结以前只有一两段，用户反馈丢了非常多细节，所以我们决定改成分时段高保真整理再无损拼合。"),
            ("me", "我", "具体来说第一点是切成 400 到 650 字的小段，第二点是每段保留上一段结尾的语境，第三点是给每段加防删减字数守护栏。"),
            ("remote_0", "参会人 1", "关于数字转换和口水词清理，这个 1.7B 的听写微调模型在短段上其实特别稳，我们不用替换它，只要扬长避短就行。"),
            ("me", "我", "同意，不过 4B 和 9B 这些本地通用模型也要统一走微块高保真管线，避免中间失忆把关键结论漏掉。"),
            ("remote_0", "参会人 1", "另外云端模型像 DeepSeek 上下文足够长，切换到云端模型的时候保持原有云端纪要链路不变就可以了。"),
            ("me", "我", "待办方面，我负责今天完成后端管道重构并补充单元测试，参会人 1 下周二前用真实的 5 分钟和 30 分钟会议录音做回归验证。"),
            ("remote_0", "参会人 1", "好，那压测门槛我们定为信息保留率不低于 42%，并且顶部概览必须覆盖前中后三个阶段，不能只总结最后一段。"),
            ("me", "我", "还有一个细节，遇到重复循环或者模型异常输出时，自动回退到确定性清洗稿，这样用户至少不会丢任何一句话。"),
            ("remote_0", "参会人 1", "行，那今天先按这个方案落地，周五下午 3 点我们再对一遍打包和用户体验数据，有问题随时在群里同步。"),
            ("me", "我", "补充一下成本和显存限制，macOS Metal 环境默认上下文控制在 4096，Windows CUDA 保持 8192，完全够微块管线高速运行。"),
            ("remote_0", "参会人 1", "没问题，另外会议日志里只记录耗时、分段数、回退次数和字符数，严禁写入用户的会议原文内容，确保隐私安全。"),
        ];
        let mut out = Vec::new();
        let mut id = 1usize;
        let mut t = 0.0f64;
        for round in 0..2 {
            for (spk_id, spk_label, text) in &topics {
                let extra = if round == 1 {
                    "补充核对第二轮细节确认无遗漏，相关指标均以最终实测日志为准。"
                } else {
                    ""
                };
                out.push(MeetingUtterance {
                    id,
                    start_sec: t,
                    end_sec: t + 12.0,
                    speaker_id: (*spk_id).to_string(),
                    speaker_label: (*spk_label).to_string(),
                    text: format!("{text}{extra}"),
                });
                id += 1;
                t += 12.5;
            }
        }
        out
    }

    async fn spawn_mock_openai_server<F>(handler: F) -> (String, tokio::task::JoinHandle<()>)
    where
        F: Fn(String, String) -> String + Send + Sync + 'static,
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = Vec::with_capacity(4096);
                    let mut tmp = [0u8; 2048];
                    let header_end = loop {
                        let Ok(n) = stream.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let header_str = String::from_utf8_lossy(&buf[..header_end]);
                    let content_length: usize = header_str
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            k.trim()
                                .eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse().ok())?
                        })
                        .unwrap_or(0);
                    while buf.len() < header_end + content_length {
                        let Ok(n) = stream.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                    }
                    let body = &buf[header_end..buf.len().min(header_end + content_length)];
                    let parsed: serde_json::Value =
                        serde_json::from_slice(body).unwrap_or_default();
                    let sys = parsed["messages"][0]["content"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    let usr = parsed["messages"][1]["content"]
                        .as_str()
                        .unwrap_or("")
                        .to_string();
                    let reply_content = handler(sys, usr);
                    let resp_json = serde_json::json!({
                        "choices": [{
                            "message": { "role": "assistant", "content": reply_content }
                        }]
                    })
                    .to_string();
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp_json.len(),
                        resp_json
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        (format!("http://{addr}/v1"), handle)
    }

    #[test]
    fn micro_chunker_fidelity_guard_todos_and_digest_behave_accurately() {
        let utts = make_synthetic_five_min_meeting();
        let small_chunks = chunk_meeting_utterances_micro(&utts, 420, 90.0);
        let mid_chunks = chunk_meeting_utterances_micro(&utts, 650, 120.0);
        assert!(small_chunks.len() >= 4, "expected >=4 chunks at 420 chars, got {}", small_chunks.len());
        assert!(mid_chunks.len() >= 3, "expected >=3 chunks at 650 chars, got {}", mid_chunks.len());
        assert!(small_chunks[0].context_prefix.is_none());
        let prev = small_chunks[1].context_prefix.as_deref().unwrap();
        assert!(prev.chars().count() <= 110);

        // Oversized single utterance split with interpolated timestamps.
        let giant = vec![MeetingUtterance {
            id: 1,
            start_sec: 10.0,
            end_sec: 110.0,
            speaker_id: "me".into(),
            speaker_label: "我".into(),
            text: "这一段讨论性能优化和缓存命中率提升的具体数据指标。".repeat(28),
        }];
        let giant_chunks = chunk_meeting_utterances_micro(&giant, 420, 90.0);
        assert!(giant_chunks.len() >= 2);
        assert!(giant_chunks[1].start_sec > giant_chunks[0].start_sec);

        // Fidelity guard rejects over-compressed summary even with speaker tags, rejects repetition loops, accepts faithful cleanup.
        let raw = "今天我们讨论了本地模型性能优化进展，目前延迟已经从3.2秒降到了0.4秒左右，而且长会议总结需要改成分时段高保真整理避免漏掉关键数字、结论和待办事项，另外4B和9B模型也要走相同管线确保一致体验。";
        let collapsed = "- **[我]** 讨论了性能优化。";
        assert!(!validate_local_chunk_fidelity(raw, collapsed));
        let loop_body = "- **[我]** 今天讨论性能优化今天讨论性能优化今天讨论性能优化今天讨论性能优化今天讨论性能优化今天讨论性能优化。";
        assert!(!validate_local_chunk_fidelity(raw, loop_body));
        let faithful = "- **[我]** 今天讨论本地模型性能优化，延迟从 3.2 秒降到 0.4 秒；长会议总结改成分时段高保真整理以保留数字、结论与待办，4B 和 9B 模型统一走该管线。";
        assert!(validate_local_chunk_fidelity(raw, faithful));

        // Todo deduplication filters placeholders and near-duplicates.
        let sec = |idx, todos: Vec<&str>| LocalStitchedSection {
            index: idx,
            start_sec: (idx * 60) as f64,
            end_sec: ((idx + 1) * 60) as f64,
            title: format!("议题 {idx}"),
            body: format!("讨论核心技术方案与验证细节 {idx}"),
            todos: todos.into_iter().map(String::from).collect(),
            used_fallback: false,
        };
        let deduped = clean_and_dedup_todos(&[
            sec(1, vec!["- [ ] 下周二完成压测验证", "暂无明确待办", "无"]),
            sec(2, vec!["1. 下周二完成压测验证。", "周五前补齐单元测试"]),
        ]);
        assert_eq!(deduped, vec!["下周二完成压测验证", "周五前补齐单元测试"]);

        // Balanced overview digest includes start, middle, and end within 1200 chars across 20 chunks.
        let many: Vec<LocalStitchedSection> = (1..=20).map(|i| sec(i, vec![])).collect();
        let digest = build_local_overview_digest(&many, 1200);
        assert!(digest.contains("议题 1："));
        assert!(digest.contains("议题 10："));
        assert!(digest.contains("议题 20："));
        assert!(digest.chars().count() <= 1300);
    }

    #[tokio::test]
    async fn local_specialized_dictation_model_uses_micro_stitch_pipeline() {
        let (base_url, server) = spawn_mock_openai_server(|sys, usr| {
            if sys == llm::DEFAULT_LOCAL_MEETING_METADATA_PROMPT {
                return "主题：分段整理与性能复盘\n待办：下周二完成压测验证；周五下午 3 点核对日志".to_string();
            }
            if sys == llm::DEFAULT_LOCAL_MEETING_OVERVIEW_PROMPT {
                return "- 复盘本地输入法延迟从 3.2 秒压至 0.4 秒。\n- 明确本地模型统一改用分时段高保真整理管线。\n- 安排下周二压测与周五下午 3 点复核。".to_string();
            }
            if sys.contains("最小改动的语音听写清理器") {
                if let Some(after) = usr.split("<input>").nth(1) {
                    let inner = after.split("</input>").next().unwrap_or("").trim();
                    return inner.replace('嗯', "").replace("那个", "");
                }
            }
            "未预期请求".to_string()
        })
        .await;

        let endpoint = llm::LlmEndpoint {
            is_cloud: false,
            provider_label: "本地引擎".into(),
            api_format: crate::domain::CloudApiFormat::Openai,
            base_url,
            model: "Qwen3-1.7B-Dictation-Polish".into(),
            api_key: None,
            fallback_local: None,
        };
        let utts = make_synthetic_five_min_meeting();
        let (md, stats) = generate_meeting_summary_with_stats(
            &endpoint,
            "",
            &[],
            "5 分钟复盘",
            MeetingMode::OnlineDual,
            &utts,
            |_, _| {},
        )
        .await;
        server.abort();

        assert_eq!(stats.pipeline, "local_micro_stitch_specialized");
        assert!(stats.chunk_count >= 4);
        assert!(!stats.overview_fallback);
        assert!(md.contains("## 会议概览"));
        assert!(md.contains("## 决议与待办事项"));
        assert!(md.contains("## 分时段详版整理"));
        assert!(md.contains("- [ ] 下周二完成压测验证"));
        assert!(stats.out_chars * 100 >= stats.raw_chars * 80);
    }

    #[tokio::test]
    async fn local_general_4b_model_catches_collapsed_chunk_and_rescues_details() {
        let (base_url, server) = spawn_mock_openai_server(|sys, usr| {
            if sys == llm::DEFAULT_LOCAL_MEETING_OVERVIEW_PROMPT {
                return "- 覆盖前中后各段讨论。\n- 保留第 2 段完整细节。".to_string();
            }
            if sys.contains("本地会议分时段高保真整理助手") {
                if usr.contains("第 2/") {
                    return "主题：第二段要点\n整理内容：\n- [我] 讨论了方案。\n待办：\n- [ ] 完成压测".to_string();
                }
                let body = usr
                    .split("<transcript>")
                    .nth(1)
                    .and_then(|s| s.split("</transcript>").next())
                    .unwrap_or("")
                    .lines()
                    .map(|l| format!("- {l}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                return format!("主题：高保真时段记录\n整理内容：\n{body}\n待办：\n- [ ] 无");
            }
            if let Some(after) = usr.split("<input>").nth(1) {
                return after.split("</input>").next().unwrap_or("").trim().to_string();
            }
            "ok".to_string()
        })
        .await;

        let endpoint = llm::LlmEndpoint {
            is_cloud: false,
            provider_label: "本地引擎".into(),
            api_format: crate::domain::CloudApiFormat::Openai,
            base_url,
            model: "Qwen3.5-4B".into(),
            api_key: None,
            fallback_local: None,
        };
        let utts = make_synthetic_five_min_meeting();
        let (md, stats) = generate_meeting_summary_with_stats(
            &endpoint,
            "",
            &[],
            "4B 测试会",
            MeetingMode::OfflineMic,
            &utts,
            |_, _| {},
        )
        .await;
        server.abort();

        assert_eq!(stats.pipeline, "local_micro_stitch_general");
        assert!(stats.chunk_count >= 3);
        assert_eq!(stats.fallback_chunks, 1);
        assert!(!stats.overview_fallback);
        assert!(md.contains("完成压测"));
        assert!(md.contains("DeepSeek"));
        assert!(stats.out_chars * 100 >= stats.raw_chars * 75);
    }

    #[tokio::test]
    async fn cloud_endpoint_keeps_existing_standard_pipeline_untouched() {
        let (base_url, server) = spawn_mock_openai_server(|sys, _usr| {
            if sys == llm::DEFAULT_MEETING_MINUTES_PROMPT {
                return "## 会议概览\n云端单次合成结果。\n\n## 核心议题与各方观点\n保留云端流程。\n\n## 决议与待办事项\n- [ ] 暂无明确待办".to_string();
            }
            "unexpected".to_string()
        })
        .await;

        let endpoint = llm::LlmEndpoint {
            is_cloud: true,
            provider_label: "DeepSeek".into(),
            api_format: crate::domain::CloudApiFormat::Openai,
            base_url,
            model: "deepseek-chat".into(),
            api_key: Some("test-key".into()),
            fallback_local: None,
        };
        let utts = make_synthetic_five_min_meeting();
        let (md, stats) = generate_meeting_summary_with_stats(
            &endpoint,
            "",
            &[],
            "云端测试会",
            MeetingMode::OnlineDual,
            &utts,
            |_, _| {},
        )
        .await;
        server.abort();

        assert_eq!(stats.pipeline, "cloud_standard");
        assert_eq!(stats.chunk_count, 1);
        assert_eq!(stats.fallback_chunks, 0);
        assert!(md.contains("云端单次合成结果"));
    }

    #[tokio::test]
    #[ignore = "requires live local llama-server at http://127.0.0.1:18080/v1"]
    async fn live_smoke_check_local_18080_five_min_meeting() {
        let endpoint = llm::LlmEndpoint {
            is_cloud: false,
            provider_label: "本地引擎".into(),
            api_format: crate::domain::CloudApiFormat::Openai,
            base_url: "http://127.0.0.1:18080/v1".into(),
            model: "Qwen3-1.7B-Dictation-Polish".into(),
            api_key: None,
            fallback_local: None,
        };
        let utts = make_synthetic_five_min_meeting();
        let (md, stats) = generate_meeting_summary_with_stats(
            &endpoint,
            "",
            &["ShionType".into(), "DeepSeek".into()],
            "5 分钟合成复盘会议",
            MeetingMode::OnlineDual,
            &utts,
            |done, total| eprintln!("[progress] {done}/{total}"),
        )
        .await;
        println!(
            "STATS pipeline={} chunks={} fallbacks={} overview_fallback={} raw_chars={} out_chars={} elapsed_ms={}",
            stats.pipeline,
            stats.chunk_count,
            stats.fallback_chunks,
            stats.overview_fallback,
            stats.raw_chars,
            stats.out_chars,
            stats.elapsed_ms,
        );
        println!("--- OUTPUT ---\n{md}\n--- END ---");
    }
}
