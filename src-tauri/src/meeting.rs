use crate::asr::StreamingAsrEngine;
use crate::audio::mix_interleaved_f32_to_16k_mono;
use crate::domain::{DownloadMirror, MeetingMode, MeetingRecord, MeetingUtterance, RecordScope};
use crate::infra::paths::resolve_workspace_or_exe_path;
use crate::installer;
use crate::llm;
use chrono::Local;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use serde::{Deserialize, Serialize};
use sherpa_onnx::{
    OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig, SileroVadModelConfig,
    VadModelConfig, VoiceActivityDetector,
};
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

const SAMPLE_RATE_16K: u32 = 16_000;
const VAD_WINDOW_SAMPLES: usize = 512;

pub const DIAR_SEG_ARCHIVE_NAME: &str = "sherpa-onnx-pyannote-segmentation-3-0.tar.bz2";
pub const DIAR_SEG_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2";
pub const DIAR_SEG_MB: f64 = 6.6;

pub const DIAR_EMB_FILENAME: &str = "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";
pub const DIAR_EMB_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";
pub const DIAR_EMB_MB: f64 = 27.0;

pub struct StreamingWavWriter {
    writer: BufWriter<File>,
    data_bytes: u32,
    finalized: bool,
}

impl StreamingWavWriter {
    pub fn create(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建录音目录失败: {e}"))?;
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .read(true)
            .open(path)
            .map_err(|e| format!("创建 WAV 文件失败 ({}): {e}", path.display()))?;
        let mut writer = BufWriter::new(file);
        write_wav_header(&mut writer, 0).map_err(|e| format!("写入 WAV 头失败: {e}"))?;
        Ok(Self {
            writer,
            data_bytes: 0,
            finalized: false,
        })
    }

    pub fn write_f32_samples(&mut self, samples: &[f32]) -> Result<(), String> {
        if samples.is_empty() || self.finalized {
            return Ok(());
        }
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for &s in samples {
            let clamped = s.clamp(-1.0, 1.0);
            let pcm = (clamped * i16::MAX as f32).round() as i16;
            bytes.extend_from_slice(&pcm.to_le_bytes());
        }
        self.writer
            .write_all(&bytes)
            .map_err(|e| format!("写入 WAV 数据失败: {e}"))?;
        self.data_bytes = self.data_bytes.saturating_add(bytes.len() as u32);
        Ok(())
    }

    pub fn finalize(&mut self) -> Result<(), String> {
        if self.finalized {
            return Ok(());
        }
        self.writer.flush().map_err(|e| format!("刷新 WAV 缓冲失败: {e}"))?;
        let file = self.writer.get_mut();
        let riff_size = 36_u32.saturating_add(self.data_bytes);
        file.seek(SeekFrom::Start(4))
            .and_then(|_| file.write_all(&riff_size.to_le_bytes()))
            .and_then(|_| file.seek(SeekFrom::Start(40)))
            .and_then(|_| file.write_all(&self.data_bytes.to_le_bytes()))
            .and_then(|_| file.flush())
            .map_err(|e| format!("更新 WAV 长度头失败: {e}"))?;
        self.finalized = true;
        Ok(())
    }
}

impl Drop for StreamingWavWriter {
    fn drop(&mut self) {
        let _ = self.finalize();
    }
}

fn write_wav_header<W: Write>(w: &mut W, data_bytes: u32) -> std::io::Result<()> {
    let riff_size = 36_u32.saturating_add(data_bytes);
    let byte_rate = SAMPLE_RATE_16K * 2;
    w.write_all(b"RIFF")?;
    w.write_all(&riff_size.to_le_bytes())?;
    w.write_all(b"WAVE")?;
    w.write_all(b"fmt ")?;
    w.write_all(&16_u32.to_le_bytes())?; // PCM fmt chunk size
    w.write_all(&1_u16.to_le_bytes())?; // PCM format
    w.write_all(&1_u16.to_le_bytes())?; // Mono
    w.write_all(&SAMPLE_RATE_16K.to_le_bytes())?;
    w.write_all(&byte_rate.to_le_bytes())?;
    w.write_all(&2_u16.to_le_bytes())?; // Block align
    w.write_all(&16_u16.to_le_bytes())?; // Bits per sample
    w.write_all(b"data")?;
    w.write_all(&data_bytes.to_le_bytes())?;
    Ok(())
}

pub fn read_wav_16k_f32(path: &Path) -> Result<Vec<f32>, String> {
    let mut file = File::open(path).map_err(|e| format!("读取 WAV 失败 ({}): {e}", path.display()))?;
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)
        .map_err(|e| format!("读取 WAV 内容失败: {e}"))?;
    if raw.len() < 44 || &raw[0..4] != b"RIFF" || &raw[8..12] != b"WAVE" {
        return Err(format!("无效的 WAV 文件格式: {}", path.display()));
    }

    let mut pos = 12_usize;
    while pos + 8 <= raw.len() {
        let chunk_id = &raw[pos..pos + 4];
        let chunk_len =
            u32::from_le_bytes([raw[pos + 4], raw[pos + 5], raw[pos + 6], raw[pos + 7]]) as usize;
        let data_start = pos + 8;
        if chunk_id == b"data" {
            let data_end = data_start.saturating_add(chunk_len).min(raw.len());
            let slice = &raw[data_start..data_end];
            let mut out = Vec::with_capacity(slice.len() / 2);
            for pair in slice.chunks_exact(2) {
                let pcm = i16::from_le_bytes([pair[0], pair[1]]);
                out.push(pcm as f32 / i16::MAX as f32);
            }
            return Ok(out);
        }
        pos = data_start.saturating_add(chunk_len + (chunk_len % 2));
    }

    Err(format!("WAV 中缺少 data 块: {}", path.display()))
}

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
    started_at: Instant,
    mic_stop_tx: Sender<()>,
    mic_join: Option<JoinHandle<usize>>,
    sys_stop_tx: Option<Sender<()>>,
    sys_join: Option<JoinHandle<usize>>,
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

fn spawn_wav_capture_thread(
    app: Option<AppHandle>,
    wav_path: PathBuf,
    preferred_mic: Option<String>,
    is_loopback: bool,
    preview_tx: Option<mpsc::SyncSender<Vec<f32>>>,
) -> Result<(Sender<()>, JoinHandle<usize>), String> {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let started_at = Instant::now();

    let join = thread::spawn(move || {
        let host = cpal::default_host();
        let (device, supported) = if is_loopback {
            #[cfg(target_os = "macos")]
            {
                let virtual_loopback = host.input_devices().ok().and_then(|mut list| {
                    list.find(|d| {
                        d.name().ok().is_some_and(|n| {
                            let lower = n.to_ascii_lowercase();
                            lower.contains("blackhole")
                                || lower.contains("loopback")
                                || lower.contains("soundflower")
                                || lower.contains("aggregate")
                        })
                    })
                });
                let Some(lb_dev) = virtual_loopback else {
                    let _ = ready_tx.send(Err(
                        "macOS 线上双轨内录需先安装虚拟声卡（如 BlackHole 2ch）并设为多输出设备，或改用「线下单麦」模式。".to_string(),
                    ));
                    return 0;
                };
                let cfg = match lb_dev.default_input_config() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("读取 macOS 虚拟内录设备配置失败: {e}")));
                        return 0;
                    }
                };
                (lb_dev, cfg)
            }
            #[cfg(not(target_os = "macos"))]
            {
                let Some(out_dev) = host.default_output_device() else {
                    let _ = ready_tx.send(Err("未检测到系统默认音频输出设备（无法开启内录）".to_string()));
                    return 0;
                };
                let cfg = match out_dev.default_output_config() {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("读取系统音频输出配置失败: {e}")));
                        return 0;
                    }
                };
                (out_dev, cfg)
            }
        } else {
            let default_dev = host.default_input_device();
            let default_name = default_dev.as_ref().and_then(|d| d.name().ok());
            let wants_default = match preferred_mic.as_deref().map(str::trim) {
                None | Some("") => true,
                Some(wanted) => default_name.as_deref() == Some(wanted),
            };
            let preferred = if !wants_default {
                preferred_mic.as_ref().and_then(|wanted| {
                    host.input_devices()
                        .ok()
                        .and_then(|mut list| list.find(|d| d.name().ok().as_deref() == Some(wanted.as_str())))
                })
            } else {
                None
            };
            let Some(in_dev) = preferred.or(default_dev) else {
                let _ = ready_tx.send(Err("未检测到可用麦克风输入设备".to_string()));
                return 0;
            };
            let cfg = match in_dev.default_input_config() {
                Ok(c) => c,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("获取默认麦克风配置失败: {e}")));
                    return 0;
                }
            };
            (in_dev, cfg)
        };

        let wav_writer = match StreamingWavWriter::create(&wav_path) {
            Ok(w) => Arc::new(Mutex::new(w)),
            Err(e) => {
                let _ = ready_tx.send(Err(e));
                return 0;
            }
        };

        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let channels = config.channels.max(1) as usize;
        let src_rate = config.sample_rate.0.max(1);
        let written_samples = Arc::new(AtomicUsize::new(0));
        let peak_meter = Arc::new(Mutex::new(0.0_f32));
        let stopped = Arc::new(AtomicBool::new(false));
        let preview_tx_shared = Arc::new(Mutex::new(preview_tx));

        let writer_ref = Arc::clone(&wav_writer);
        let written_ref = Arc::clone(&written_samples);
        let peak_ref = Arc::clone(&peak_meter);
        let stopped_ref = Arc::clone(&stopped);
        let preview_tx_ref = Arc::clone(&preview_tx_shared);

        let handle_chunk = move |samples: &[f32]| {
            if stopped_ref.load(Ordering::Acquire) {
                return;
            }
            let (mono_16k, rms) = mix_interleaved_f32_to_16k_mono(samples, channels, src_rate);
            if !mono_16k.is_empty() {
                if let Ok(mut w) = writer_ref.lock() {
                    let _ = w.write_f32_samples(&mono_16k);
                }
                written_ref.fetch_add(mono_16k.len(), Ordering::Relaxed);
                if let Ok(guard) = preview_tx_ref.try_lock() {
                    if let Some(ref ptx) = *guard {
                        let _ = ptx.try_send(mono_16k);
                    }
                }
            }
            if let Ok(mut p) = peak_ref.lock() {
                if rms > *p {
                    *p = rms;
                }
            }
        };

        let stream_res = match sample_format {
            SampleFormat::F32 => {
                let cb = handle_chunk;
                device.build_input_stream(
                    &config,
                    move |data: &[f32], _| cb(data),
                    |err| eprintln!("meeting audio stream error: {err}"),
                    None,
                )
            }
            SampleFormat::I16 => {
                let cb = handle_chunk;
                device.build_input_stream(
                    &config,
                    move |data: &[i16], _| {
                        let buf: Vec<f32> =
                            data.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                        cb(&buf);
                    },
                    |err| eprintln!("meeting audio stream error: {err}"),
                    None,
                )
            }
            SampleFormat::I32 => {
                let cb = handle_chunk;
                device.build_input_stream(
                    &config,
                    move |data: &[i32], _| {
                        let buf: Vec<f32> =
                            data.iter().map(|&s| s as f32 / i32::MAX as f32).collect();
                        cb(&buf);
                    },
                    |err| eprintln!("meeting audio stream error: {err}"),
                    None,
                )
            }
            SampleFormat::U16 => {
                let cb = handle_chunk;
                device.build_input_stream(
                    &config,
                    move |data: &[u16], _| {
                        let buf: Vec<f32> = data
                            .iter()
                            .map(|&s| (s as f32 - 32768.0) / 32768.0)
                            .collect();
                        cb(&buf);
                    },
                    |err| eprintln!("meeting audio stream error: {err}"),
                    None,
                )
            }
            _other => Err(cpal::BuildStreamError::StreamConfigNotSupported),
        };

        let stream = match stream_res {
            Ok(s) => s,
            Err(e) => {
                stopped.store(true, Ordering::SeqCst);
                if let Ok(mut guard) = preview_tx_shared.lock() {
                    *guard = None;
                }
                let label = if is_loopback {
                    "打开系统声音内录流失败"
                } else {
                    "打开会议麦克风流失败"
                };
                let _ = ready_tx.send(Err(format!("{label}: {e}")));
                return 0;
            }
        };

        if let Err(e) = stream.play() {
            stopped.store(true, Ordering::SeqCst);
            if let Ok(mut guard) = preview_tx_shared.lock() {
                *guard = None;
            }
            let _ = ready_tx.send(Err(format!("启动会议录音流失败: {e}")));
            return 0;
        }

        let _ = ready_tx.send(Ok(()));

        let mut last_tick_sec = 0_u64;
        loop {
            match stop_rx.recv_timeout(Duration::from_millis(120)) {
                Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(ref app_handle) = app {
                        let level = peak_meter
                            .lock()
                            .map(|mut p| {
                                let v = *p;
                                *p = 0.0;
                                v
                            })
                            .unwrap_or(0.0);
                        let _ = app_handle.emit("audio-level", level);

                        let elapsed = started_at.elapsed().as_secs();
                        if elapsed != last_tick_sec {
                            last_tick_sec = elapsed;
                            let _ = app_handle
                                .emit("meeting-tick", MeetingTickPayload { elapsed_sec: elapsed });
                        }
                    }
                }
            }
        }

        stopped.store(true, Ordering::SeqCst);
        let _ = stream.pause();
        if let Ok(mut guard) = preview_tx_shared.lock() {
            *guard = None;
        }
        drop(stream);
        if let Ok(mut w) = wav_writer.lock() {
            let _ = w.finalize();
        }
        written_samples.load(Ordering::Relaxed)
    });

    match ready_rx.recv_timeout(Duration::from_secs(4)) {
        Ok(Ok(())) => Ok((stop_tx, join)),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => Err("等待会议音频流初始化超时".to_string()),
    }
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
                            last_emitted = txt.clone();
                            last_emit_at = Instant::now();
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

        let mic_wav = session_dir.join("mic.wav");
        let (mic_stop_tx, mic_join) =
            spawn_wav_capture_thread(Some(app), mic_wav.clone(), preferred_mic, false, preview_tx)?;

        let (sys_wav, sys_stop_tx, sys_join) = if mode == MeetingMode::OnlineDual {
            let sys_path = session_dir.join("sys.wav");
            match spawn_wav_capture_thread(None, sys_path.clone(), None, true, None) {
                Ok((tx, jh)) => (Some(sys_path), Some(tx), Some(jh)),
                Err(e) => {
                    let _ = mic_stop_tx.send(());
                    let _ = mic_join.join();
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
            started_at: Instant::now(),
            mic_stop_tx,
            mic_join: Some(mic_join),
            sys_stop_tx,
            sys_join,
            preview_join,
        })
    }

    pub fn stop(mut self) -> MeetingStopInfo {
        let _ = self.mic_stop_tx.send(());
        if let Some(ref tx) = self.sys_stop_tx {
            let _ = tx.send(());
        }
        if let Some(jh) = self.mic_join.take() {
            let _ = jh.join();
        }
        if let Some(jh) = self.sys_join.take() {
            let _ = jh.join();
        }
        if let Some(pjh) = self.preview_join.take() {
            let _ = pjh.join();
        }
        let duration_sec = self.started_at.elapsed().as_secs().max(1);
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

fn find_file_recursive(dir: &Path, target_name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file_recursive(&path, target_name) {
                return Some(found);
            }
        } else if path.file_name().and_then(|s| s.to_str()) == Some(target_name) {
            return Some(path);
        }
    }
    None
}

pub fn resolve_diarization_models(diar_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let seg = find_file_recursive(diar_dir, "model.onnx")
        .or_else(|| find_file_recursive(diar_dir, "model.int8.onnx"))?;
    let emb = diar_dir.join(DIAR_EMB_FILENAME);
    if seg.is_file() && emb.is_file() {
        Some((seg, emb))
    } else {
        None
    }
}

pub async fn ensure_diarization_models<F>(
    diar_dir: &Path,
    mirror: DownloadMirror,
    custom_base: &str,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<(PathBuf, PathBuf), String>
where
    F: FnMut(f64, String),
{
    if let Some((seg, emb)) = resolve_diarization_models(diar_dir) {
        return Ok((seg, emb));
    }

    fs::create_dir_all(diar_dir).map_err(|e| format!("创建声纹模型目录失败: {e}"))?;

    if find_file_recursive(diar_dir, "model.onnx").is_none() {
        let seg_archive = diar_dir.join(DIAR_SEG_ARCHIVE_NAME);
        let urls = installer::build_github_urls(mirror, custom_base, DIAR_SEG_URL, DIAR_SEG_ARCHIVE_NAME);
        on_progress(5.0, "正在下载声纹说话人切分模型 (Pyannote 6.6 MB)...".to_string());
        installer::download_file_resumable(&urls, &seg_archive, DIAR_SEG_MB, cancel_flag, |pct, dl, tot, _| {
            on_progress(
                pct * 0.25,
                format!("正在下载说话人切分模型 ({dl:.1}/{tot:.1} MB)"),
            );
        })
        .await?;
        installer::run_tar_extract_fmt(&seg_archive, diar_dir, installer::ArchiveFormat::TarBz2)?;
        let _ = fs::remove_file(&seg_archive);
    }

    let emb_dest = diar_dir.join(DIAR_EMB_FILENAME);
    if !emb_dest.is_file() {
        let urls = installer::build_github_urls(mirror, custom_base, DIAR_EMB_URL, DIAR_EMB_FILENAME);
        on_progress(30.0, "正在下载中文声纹识别模型 (3D-Speaker 27 MB)...".to_string());
        installer::download_file_resumable(&urls, &emb_dest, DIAR_EMB_MB, cancel_flag, |pct, dl, tot, _| {
            on_progress(
                25.0 + pct * 0.75,
                format!("正在下载 3D-Speaker 声纹模型 ({dl:.1}/{tot:.1} MB)"),
            );
        })
        .await?;
    }

    resolve_diarization_models(diar_dir)
        .ok_or_else(|| "声纹模型下载完成但未找到预期的 ONNX 文件".to_string())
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
    let res = diar
        .process_with_callback(samples, |done, total| {
            if total > 0 {
                on_progress((done as f64 / total as f64).clamp(0.0, 1.0));
            }
        })
        .ok_or_else(|| "离线声纹分离计算返回空结果".to_string())?;

    let mut speaker_remap: HashMap<i32, usize> = HashMap::new();
    let mut turns = Vec::new();
    for seg in res.sort_by_start_time() {
        let next_idx = speaker_remap.len();
        let mapped_idx = *speaker_remap.entry(seg.speaker).or_insert(next_idx);
        turns.push(RawSpeakerTurn {
            start_sec: (seg.start as f64).max(0.0),
            end_sec: (seg.end as f64).max(seg.start as f64),
            speaker_id: format!("{id_prefix}_{mapped_idx}"),
            speaker_label: format_default_speaker_label(mapped_idx, use_letters, label_prefix),
        });
    }

    if turns.is_empty() {
        turns.push(RawSpeakerTurn {
            start_sec: 0.0,
            end_sec: samples.len() as f64 / SAMPLE_RATE_16K as f64,
            speaker_id: format!("{id_prefix}_0"),
            speaker_label: format_default_speaker_label(0, use_letters, label_prefix),
        });
    }

    Ok(turns)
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
            threshold: 0.45,
            min_silence_duration: 0.55,
            min_speech_duration: 0.25,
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
    for (idx, turn) in turns.iter().enumerate() {
        let src = if turn.speaker_id.starts_with("remote_") {
            sys_samples.unwrap_or(mic_samples)
        } else {
            mic_samples
        };
        let start_idx = ((turn.start_sec * SAMPLE_RATE_16K as f64).floor() as usize).min(src.len());
        let end_idx = ((turn.end_sec * SAMPLE_RATE_16K as f64).ceil() as usize).min(src.len());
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

pub async fn generate_meeting_summary_with_fallback<F>(
    endpoint: &llm::LlmEndpoint,
    custom_meeting_prompt: &str,
    hotwords: &[String],
    title: &str,
    mode: MeetingMode,
    utterances: &[MeetingUtterance],
    mut on_chunk_progress: F,
) -> String
where
    F: FnMut(usize, usize),
{
    if utterances.is_empty() {
        return "## 会议概览\n未检测到有效语音片段。\n\n## 核心议题与各方观点\n暂无有效发言。\n\n## 决议与待办事项\n暂无明确待办。".to_string();
    }

    let mode_label = match mode {
        MeetingMode::OfflineMic => "线下会议室（单麦声纹分离）",
        MeetingMode::OnlineDual => "线上会议（双轨内录 + 声纹分离）",
    };
    let chunks = chunk_meeting_utterances(utterances, 2400);
    if chunks.len() <= 1 {
        on_chunk_progress(1, 1);
        let single_text = chunks.into_iter().next().unwrap_or_default();
        return match llm::synthesize_meeting_minutes_via_endpoint(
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
            Err(e) => format!(
                "> 大模型未就绪或调用失败（{e}），已完整保留带声纹逐字稿；模型就绪后可点击「重新生成纪要」。"
            ),
        };
    }

    let mut partials = Vec::with_capacity(chunks.len());
    let total = chunks.len();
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
                return format!(
                    "> 大模型分块提炼失败（{e}），已完整保留带声纹逐字稿；模型就绪后可点击「重新生成纪要」。"
                );
            }
        }
    }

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
        Err(e) => format!(
            "> 分段要点已生成，但最终汇总失败（{e}）。\n\n{combined_partials}"
        ),
    }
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
        if legacy.is_dir() && (legacy.join("record.shionmeet").is_file() || legacy.join("record.json").is_file()) {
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

    if let Some(pk) = crate::vault::load_public_key_if_initialized(logs_dir)? {
        let shionmeet_path = dir.join("record.shionmeet");
        record.markdown_path = shionmeet_path.to_string_lossy().to_string();
        let pt = serde_json::to_vec(record)
            .map_err(|e| format!("序列化加密会议记录失败: {e}"))?;
        let env = crate::vault::encrypt_envelope(&pk, &pt)?;
        fs::write(&shionmeet_path, env).map_err(|e| format!("写入加密会议记录失败: {e}"))?;
        let _ = fs::remove_file(dir.join("record.json"));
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
    let Ok(entries) = fs::read_dir(src_dir) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let is_wav = p
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
        if !is_wav {
            continue;
        }
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let dst = dst_dir.join(format!("{stem}.shionwav"));
        crate::vault::encrypt_and_remove_wav(public_key, &p, &dst)?;
    }
    Ok(())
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
    let pk_opt = crate::vault::load_public_key_if_initialized(logs_dir)?;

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
            crate::vault::encrypt_and_remove_wav(pk, wav_path, &dst_enc)?;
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
                let env = crate::vault::encrypt_envelope(public_key, &pt)?;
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
    let content = fs::read_to_string(&json_path)
        .map_err(|e| format!("读取会议记录失败 ({}): {e}", json_path.display()))?;
    serde_json::from_str(&content).map_err(|e| format!("解析会议记录失败: {e}"))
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
        if !p.join("record.shionmeet").is_file() && !p.join("record.json").is_file() {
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
}
