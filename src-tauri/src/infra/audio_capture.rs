use crate::domain::SystemAudioCaptureStatus;
use crate::infra::aec::{self, LoopbackRefBuffer, SystemReferenceAec};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const TARGET_SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioStopResult {
    pub sample_count: usize,
    pub duration_ms: u64,
    #[serde(default)]
    pub max_peak: f32,
}

#[derive(Debug, Clone)]
pub enum CaptureSource {
    Microphone {
        preferred: Option<String>,
        echo_cancel: bool,
    },
    SystemLoopback,
}

pub fn list_input_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok());
    let devices = host
        .input_devices()
        .map_err(|e| format!("enumerate input devices failed: {e}"))?;

    let mut out = Vec::new();
    for dev in devices {
        if let Ok(name) = dev.name() {
            let is_default = default_name.as_deref() == Some(name.as_str());
            out.push(AudioDeviceInfo { name, is_default });
        }
    }
    Ok(out)
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn is_virtual_loopback_device_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("blackhole")
        || lower.contains("loopback")
        || lower.contains("soundflower")
        || (lower.contains("aggregate") && lower.contains("shion"))
}

pub fn probe_system_audio_capture() -> SystemAudioCaptureStatus {
    let host = cpal::default_host();
    #[cfg(target_os = "macos")]
    {
        let virtual_dev = host
            .input_devices()
            .ok()
            .and_then(|list| {
                list.filter_map(|d| d.name().ok())
                    .find(|n| is_virtual_loopback_device_name(n))
            });
        if let Some(dev_name) = virtual_dev {
            return SystemAudioCaptureStatus {
                ready: true,
                platform_mode: "virtual_driver".to_string(),
                device_name: Some(dev_name.clone()),
                can_auto_install: false,
                guidance: format!("已检测到虚拟声卡 {dev_name}，可用于线上双轨内录"),
            };
        }
        return SystemAudioCaptureStatus {
            ready: false,
            platform_mode: "missing_virtual_driver".to_string(),
            device_name: None,
            can_auto_install: true,
            guidance: "尚未检测到虚拟声卡（BlackHole 2ch），安装后即可开启线上会议双轨内录".to_string(),
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        let out_dev = host.default_output_device().and_then(|d| d.name().ok());
        if let Some(dev_name) = out_dev {
            return SystemAudioCaptureStatus {
                ready: true,
                platform_mode: "wasapi_native".to_string(),
                device_name: Some(dev_name),
                can_auto_install: false,
                guidance: "Windows 原生 WASAPI 系统内录已就绪，无需额外安装虚拟声卡".to_string(),
            };
        }
        SystemAudioCaptureStatus {
            ready: false,
            platform_mode: "no_output_device".to_string(),
            device_name: None,
            can_auto_install: false,
            guidance: "未检测到默认音频输出设备，无法开启系统声音内录".to_string(),
        }
    }
}

/// Decouples the CoreAudio / CPAL callback lifetime from captured sinks/channels.
/// Upstream `cpal 0.15.3` has an `Arc` reference cycle on non-default macOS input devices
/// that keeps `StreamInner` (and the callback closure) alive even after `drop(stream)`.
/// Clearing the inner callback explicitly in `close()` guarantees downstream receivers always see EOF.
pub struct SharedCaptureSink {
    stopped: AtomicBool,
    handler: Mutex<Option<Box<dyn FnMut(Vec<f32>) + Send>>>,
}

impl SharedCaptureSink {
    pub fn new<F>(handler: F) -> Self
    where
        F: FnMut(Vec<f32>) + Send + 'static,
    {
        Self {
            stopped: AtomicBool::new(false),
            handler: Mutex::new(Some(Box::new(handler))),
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub fn push_samples(&self, chunk: Vec<f32>) {
        if self.is_stopped() || chunk.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.handler.try_lock() {
            if let Some(ref mut cb) = *guard {
                cb(chunk);
            }
        }
    }

    pub fn mark_stopped(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    pub fn close(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.handler.lock() {
            *guard = None;
        }
    }
}

pub struct AudioCapture {
    stop_tx: Option<Sender<bool>>,
    join_handle: Option<JoinHandle<(usize, f32)>>,
    started_at: Instant,
}

impl AudioCapture {
    pub fn spawn<S, P>(
        source: CaptureSource,
        poll_interval: Duration,
        ready_timeout: Duration,
        on_samples: S,
        mut on_poll: P,
    ) -> Result<Self, String>
    where
        S: FnMut(Vec<f32>) + Send + 'static,
        P: FnMut(f32, Duration) + Send + 'static,
    {
        let (stop_tx, stop_rx) = mpsc::channel::<bool>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let started_at = Instant::now();

        let join_handle = thread::spawn(move || {
            let host = cpal::default_host();
            let total_samples = Arc::new(AtomicUsize::new(0));
            let level_peak = Arc::new(Mutex::new(0.0_f32));
            let session_max_peak = Arc::new(Mutex::new(0.0_f32));
            let capture_sink = Arc::new(SharedCaptureSink::new(on_samples));
            let echo_cancel_active = matches!(
                source,
                CaptureSource::Microphone {
                    echo_cancel: true,
                    ..
                }
            );
            let ref_handle = if echo_cancel_active {
                let ref_buf = Arc::new(LoopbackRefBuffer::new());
                let handle = spawn_optional_loopback_ref_capture(Arc::clone(&ref_buf));
                handle.map(|h| (h, Arc::new(Mutex::new(SystemReferenceAec::new(ref_buf)))))
            } else {
                None
            };
            let (ref_stream_handle, aec_state) = match ref_handle {
                Some((h, st)) => (Some(h), Some(st)),
                None => (None, None),
            };

            let stream_res = open_and_play_source_stream(
                &host,
                source,
                &total_samples,
                &level_peak,
                &session_max_peak,
                &capture_sink,
                aec_state.as_ref(),
            );

            let stream = match stream_res {
                Ok(s) => s,
                Err(e) => {
                    capture_sink.close();
                    drop(ref_stream_handle);
                    let _ = ready_tx.send(Err(e));
                    return (0, 0.0);
                }
            };

            let _ = ready_tx.send(Ok(()));

            let drain_tail = loop {
                match stop_rx.recv_timeout(poll_interval) {
                    Ok(drain) => break drain,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break false,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let lvl = level_peak
                            .lock()
                            .map(|mut guard| {
                                let val = *guard;
                                *guard = 0.0;
                                val
                            })
                            .unwrap_or(0.0);
                        on_poll(lvl, started_at.elapsed());
                    }
                }
            };

            if drain_tail {
                thread::sleep(Duration::from_millis(65));
                if let Some(ref aec_mutex) = aec_state {
                    if let Ok(mut guard) = aec_mutex.try_lock() {
                        let tail = guard.flush();
                        if !tail.is_empty() {
                            total_samples.fetch_add(tail.len(), Ordering::Relaxed);
                            capture_sink.push_samples(tail);
                        }
                    }
                }
            }
            capture_sink.mark_stopped();
            let _ = stream.pause();
            capture_sink.close();
            drop(stream);
            drop(ref_stream_handle);

            let count = total_samples.load(Ordering::Relaxed);
            let max_peak = session_max_peak.lock().map(|g| *g).unwrap_or(0.0);
            (count, max_peak)
        });

        match ready_rx.recv_timeout(ready_timeout) {
            Ok(Ok(())) => Ok(Self {
                stop_tx: Some(stop_tx),
                join_handle: Some(join_handle),
                started_at,
            }),
            Ok(Err(e)) => {
                let _ = join_handle.join();
                Err(e)
            }
            Err(_) => {
                drop(stop_tx);
                Err("等待麦克风初始化超时".to_string())
            }
        }
    }

    pub fn stop(mut self) -> AudioStopResult {
        self.stop_with_mode(true)
    }

    pub fn abort(mut self) -> AudioStopResult {
        self.stop_with_mode(false)
    }

    fn stop_with_mode(&mut self, drain_tail: bool) -> AudioStopResult {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(drain_tail);
        }
        let (sample_count, max_peak) = self
            .join_handle
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or((0, 0.0));
        let duration_ms = self.started_at.elapsed().as_millis() as u64;
        AudioStopResult {
            sample_count,
            duration_ms,
            max_peak,
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        if self.join_handle.is_some() {
            let _ = self.stop_with_mode(false);
        }
    }
}

struct LoopbackRefHandle {
    stop_tx: Option<Sender<()>>,
    join: Option<JoinHandle<()>>,
}

impl Drop for LoopbackRefHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
    }
}

fn spawn_optional_loopback_ref_capture(ref_buf: Arc<LoopbackRefBuffer>) -> Option<LoopbackRefHandle> {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel::<bool>();

    let join = thread::spawn(move || {
        let host = cpal::default_host();
        let ref_sink = Arc::new(SharedCaptureSink::new(move |chunk| {
            ref_buf.push_chunk(&chunk);
        }));
        let dummy_count = Arc::new(AtomicUsize::new(0));
        let dummy_peak = Arc::new(Mutex::new(0.0_f32));
        let dummy_max = Arc::new(Mutex::new(0.0_f32));

        let stream_res = open_and_play_source_stream(
            &host,
            CaptureSource::SystemLoopback,
            &dummy_count,
            &dummy_peak,
            &dummy_max,
            &ref_sink,
            None,
        );
        let Ok(stream) = stream_res else {
            ref_sink.close();
            let _ = ready_tx.send(false);
            return;
        };
        let _ = ready_tx.send(true);
        let _ = stop_rx.recv();
        ref_sink.mark_stopped();
        let _ = stream.pause();
        ref_sink.close();
        drop(stream);
    });

    match ready_rx.recv_timeout(Duration::from_millis(800)) {
        Ok(true) => Some(LoopbackRefHandle {
            stop_tx: Some(stop_tx),
            join: Some(join),
        }),
        _ => {
            let _ = stop_tx.send(());
            let _ = join.join();
            None
        }
    }
}

fn open_and_play_source_stream(
    host: &cpal::Host,
    source: CaptureSource,
    total_samples: &Arc<AtomicUsize>,
    level_peak: &Arc<Mutex<f32>>,
    session_max_peak: &Arc<Mutex<f32>>,
    capture_sink: &Arc<SharedCaptureSink>,
    aec_state: Option<&Arc<Mutex<SystemReferenceAec>>>,
) -> Result<cpal::Stream, String> {
    match source {
        CaptureSource::SystemLoopback => {
            #[cfg(target_os = "macos")]
            {
                let virtual_loopback = host.input_devices().ok().and_then(|mut list| {
                    list.find(|d| {
                        d.name()
                            .ok()
                            .is_some_and(|n| is_virtual_loopback_device_name(&n))
                    })
                });
                let lb_dev = virtual_loopback.ok_or_else(|| {
                    "macOS 线上双轨内录需先安装虚拟声卡（如 BlackHole 2ch）并设为多输出设备，或改用「线下单麦」模式。".to_string()
                })?;
                let supported = lb_dev
                    .default_input_config()
                    .map_err(|e| format!("读取 macOS 虚拟内录设备配置失败: {e}"))?;
                build_and_play_stream(
                    &lb_dev,
                    supported,
                    "打开系统声音内录流失败",
                    total_samples,
                    level_peak,
                    session_max_peak,
                    capture_sink,
                    None,
                )
            }
            #[cfg(not(target_os = "macos"))]
            {
                let out_dev = host.default_output_device().ok_or_else(|| {
                    "未检测到系统默认音频输出设备（无法开启内录）".to_string()
                })?;
                let supported = out_dev
                    .default_output_config()
                    .map_err(|e| format!("读取系统音频输出配置失败: {e}"))?;
                build_and_play_stream(
                    &out_dev,
                    supported,
                    "打开系统声音内录流失败",
                    total_samples,
                    level_peak,
                    session_max_peak,
                    capture_sink,
                    None,
                )
            }
        }
        CaptureSource::Microphone { preferred, .. } => {
            let default_device = host.default_input_device();
            let default_name = default_device.as_ref().and_then(|d| d.name().ok());
            let default_output_name = host.default_output_device().and_then(|d| d.name().ok());
            let explicit_choice = preferred
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            if let Some(wanted) = explicit_choice {
                if default_name.as_deref() != Some(wanted) {
                    let preferred_device = host.input_devices().ok().and_then(|mut list| {
                        list.find(|d| d.name().ok().as_deref() == Some(wanted))
                    });
                    if let Some(dev) = preferred_device {
                        let supported = dev
                            .default_input_config()
                            .map_err(|e| format!("获取默认麦克风配置失败: {e}"));
                        match supported.and_then(|cfg| {
                            build_and_play_stream(
                                &dev,
                                cfg,
                                "打开麦克风流失败",
                                total_samples,
                                level_peak,
                                session_max_peak,
                                capture_sink,
                                aec_state,
                            )
                        }) {
                            Ok(s) => return Ok(s),
                            Err(preferred_err) => {
                                if let Some(default_dev) = default_device {
                                    let cfg = default_dev
                                        .default_input_config()
                                        .map_err(|e| format!("获取默认麦克风配置失败: {e}"))?;
                                    return build_and_play_stream(
                                        &default_dev,
                                        cfg,
                                        "打开麦克风流失败",
                                        total_samples,
                                        level_peak,
                                        session_max_peak,
                                        capture_sink,
                                        aec_state,
                                    );
                                }
                                return Err(preferred_err);
                            }
                        }
                    }
                }
            } else if let Ok(dev_iter) = host.input_devices() {
                let mut devices_vec: Vec<(String, cpal::Device)> = Vec::new();
                for dev in dev_iter {
                    if let Ok(name) = dev.name() {
                        devices_vec.push((name, dev));
                    }
                }
                let names: Vec<String> = devices_vec.iter().map(|(n, _)| n.clone()).collect();
                if let Some(chosen_idx) = aec::choose_auto_microphone_index(
                    &names,
                    default_name.as_deref(),
                    default_output_name.as_deref(),
                ) {
                    let (_, chosen_dev) = &devices_vec[chosen_idx];
                    if let Ok(cfg) = chosen_dev.default_input_config() {
                        if let Ok(s) = build_and_play_stream(
                            chosen_dev,
                            cfg,
                            "打开麦克风流失败",
                            total_samples,
                            level_peak,
                            session_max_peak,
                            capture_sink,
                            aec_state,
                        ) {
                            return Ok(s);
                        }
                    }
                }
            }

            let default_dev =
                default_device.ok_or_else(|| "未检测到可用麦克风输入设备".to_string())?;
            let cfg = default_dev
                .default_input_config()
                .map_err(|e| format!("获取默认麦克风配置失败: {e}"))?;
            build_and_play_stream(
                &default_dev,
                cfg,
                "打开麦克风流失败",
                total_samples,
                level_peak,
                session_max_peak,
                capture_sink,
                aec_state,
            )
        }
    }
}

fn build_and_play_stream(
    device: &cpal::Device,
    supported: cpal::SupportedStreamConfig,
    open_err_prefix: &str,
    total_samples: &Arc<AtomicUsize>,
    level_peak: &Arc<Mutex<f32>>,
    session_max_peak: &Arc<Mutex<f32>>,
    capture_sink: &Arc<SharedCaptureSink>,
    aec_state: Option<&Arc<Mutex<SystemReferenceAec>>>,
) -> Result<cpal::Stream, String> {
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let src_rate = config.sample_rate.0.max(1);

    let count_clone = Arc::clone(total_samples);
    let peak_clone = Arc::clone(level_peak);
    let session_peak_clone = Arc::clone(session_max_peak);
    let sink_clone = Arc::clone(capture_sink);
    let aec_clone = aec_state.map(Arc::clone);

    let stream = match sample_format {
        SampleFormat::F32 => {
            let sink = Arc::clone(&sink_clone);
            let aec_cb = aec_clone.clone();
            device.build_input_stream(
                &config,
                move |data: &[f32], _| {
                    push_interleaved_f32(
                        data,
                        channels,
                        src_rate,
                        &count_clone,
                        &peak_clone,
                        &session_peak_clone,
                        &sink,
                        aec_cb.as_ref(),
                    );
                },
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
        }
        SampleFormat::I16 => {
            let sink = Arc::clone(&sink_clone);
            let aec_cb = aec_clone.clone();
            device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    if sink.is_stopped() {
                        return;
                    }
                    let converted: Vec<f32> =
                        data.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
                    push_interleaved_f32(
                        &converted,
                        channels,
                        src_rate,
                        &count_clone,
                        &peak_clone,
                        &session_peak_clone,
                        &sink,
                        aec_cb.as_ref(),
                    );
                },
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
        }
        SampleFormat::I32 => {
            let sink = Arc::clone(&sink_clone);
            let aec_cb = aec_clone.clone();
            device.build_input_stream(
                &config,
                move |data: &[i32], _| {
                    if sink.is_stopped() {
                        return;
                    }
                    let converted: Vec<f32> =
                        data.iter().map(|&s| s as f32 / i32::MAX as f32).collect();
                    push_interleaved_f32(
                        &converted,
                        channels,
                        src_rate,
                        &count_clone,
                        &peak_clone,
                        &session_peak_clone,
                        &sink,
                        aec_cb.as_ref(),
                    );
                },
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
        }
        SampleFormat::U16 => {
            let sink = Arc::clone(&sink_clone);
            let aec_cb = aec_clone.clone();
            device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    if sink.is_stopped() {
                        return;
                    }
                    let converted: Vec<f32> = data
                        .iter()
                        .map(|&s| (s as f32 - 32768.0) / 32768.0)
                        .collect();
                    push_interleaved_f32(
                        &converted,
                        channels,
                        src_rate,
                        &count_clone,
                        &peak_clone,
                        &session_peak_clone,
                        &sink,
                        aec_cb.as_ref(),
                    );
                },
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
        }
        other => return Err(format!("暂不支持的音频采样格式: {other:?}")),
    }
    .map_err(|e| format!("{open_err_prefix}: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("启动麦克风采集失败: {e}"))?;

    Ok(stream)
}

pub fn mix_interleaved_f32_to_16k_mono(
    data: &[f32],
    channels: usize,
    src_rate: u32,
) -> (Vec<f32>, f32) {
    if data.is_empty() {
        return (Vec::new(), 0.0);
    }
    let ch = channels.max(1);
    let mut mono = Vec::with_capacity(data.len() / ch + 1);
    let mut sq_sum = 0.0_f32;
    for frame in data.chunks(ch) {
        let sum: f32 = frame.iter().copied().sum();
        let val = sum / frame.len() as f32;
        sq_sum += val * val;
        mono.push(val);
    }
    let rms = (sq_sum / mono.len().max(1) as f32).sqrt().clamp(0.0, 1.0);
    let resampled = downsample_antialiased(&mono, src_rate.max(1), TARGET_SAMPLE_RATE);
    (resampled, rms)
}

fn push_interleaved_f32(
    data: &[f32],
    channels: usize,
    src_rate: u32,
    total_samples: &Arc<AtomicUsize>,
    peak_out: &Arc<Mutex<f32>>,
    session_max_peak: &Arc<Mutex<f32>>,
    capture_sink: &Arc<SharedCaptureSink>,
    aec_state: Option<&Arc<Mutex<SystemReferenceAec>>>,
) {
    if data.is_empty() || capture_sink.is_stopped() {
        return;
    }
    let (resampled, raw_rms) = mix_interleaved_f32_to_16k_mono(data, channels, src_rate);
    let (output, rms) = if let Some(aec_mutex) = aec_state {
        if let Ok(mut guard) = aec_mutex.try_lock() {
            let cleaned = guard.process_chunk(&resampled);
            if cleaned.is_empty() {
                return;
            }
            let sq: f32 = cleaned.iter().map(|s| s * s).sum();
            let clean_rms = (sq / cleaned.len() as f32).sqrt().clamp(0.0, 1.0);
            (cleaned, clean_rms)
        } else {
            (resampled, raw_rms)
        }
    } else {
        (resampled, raw_rms)
    };
    if let Ok(mut peak) = peak_out.lock() {
        if rms > *peak {
            *peak = rms;
        }
    }
    if let Ok(mut max_peak) = session_max_peak.lock() {
        if rms > *max_peak {
            *max_peak = rms;
        }
    }

    total_samples.fetch_add(output.len(), Ordering::Relaxed);
    capture_sink.push_samples(output);
}

/// Anti-aliased box-averaging decimation (averages all source samples inside each target 16kHz window).
pub fn downsample_antialiased(input: &[f32], src_rate: u32, dst_rate: u32) -> Vec<f32> {
    if input.is_empty() || src_rate == dst_rate {
        return input.to_vec();
    }
    if src_rate < dst_rate {
        let ratio = src_rate as f64 / dst_rate as f64;
        let out_len = ((input.len() as f64) / ratio).floor().max(1.0) as usize;
        let mut out = Vec::with_capacity(out_len);
        for i in 0..out_len {
            let pos = i as f64 * ratio;
            let idx = pos.floor() as usize;
            let frac = (pos - idx as f64) as f32;
            let a = input[idx.min(input.len() - 1)];
            let b = input[(idx + 1).min(input.len() - 1)];
            out.push(a + (b - a) * frac);
        }
        return out;
    }

    let step = src_rate as f64 / dst_rate as f64;
    let out_len = ((input.len() as f64) / step).floor().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);

    for i in 0..out_len {
        let start_f = i as f64 * step;
        let end_f = ((i + 1) as f64 * step).min(input.len() as f64);
        let start_idx = (start_f.floor() as usize).min(input.len() - 1);
        let end_idx = (end_f.ceil() as usize).min(input.len()).max(start_idx + 1);
        let slice = &input[start_idx..end_idx];
        let avg = slice.iter().copied().sum::<f32>() / slice.len() as f32;
        out.push(avg);
    }
    out
}

/// Encodes normalized mono 16kHz f32 audio into a standard 44-byte RIFF/WAVE PCM16 buffer.
pub fn encode_wav_16k_mono_pcm16(samples: &[f32]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    let _ = write_wav_header(&mut out, data_bytes);
    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let q = (clamped * 32767.0).round() as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }
    out
}

pub fn write_wav_header<W: Write>(w: &mut W, data_bytes: u32) -> std::io::Result<()> {
    let riff_size = 36_u32.saturating_add(data_bytes);
    let byte_rate = TARGET_SAMPLE_RATE * 2;
    w.write_all(b"RIFF")?;
    w.write_all(&riff_size.to_le_bytes())?;
    w.write_all(b"WAVE")?;
    w.write_all(b"fmt ")?;
    w.write_all(&16_u32.to_le_bytes())?; // PCM fmt chunk size
    w.write_all(&1_u16.to_le_bytes())?; // AudioFormat = 1 (PCM)
    w.write_all(&1_u16.to_le_bytes())?; // NumChannels = 1 (mono)
    w.write_all(&TARGET_SAMPLE_RATE.to_le_bytes())?;
    w.write_all(&byte_rate.to_le_bytes())?;
    w.write_all(&2_u16.to_le_bytes())?; // BlockAlign = 2
    w.write_all(&16_u16.to_le_bytes())?; // BitsPerSample = 16
    w.write_all(b"data")?;
    w.write_all(&data_bytes.to_le_bytes())?;
    Ok(())
}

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

pub fn parse_wav_bytes_16k_f32(raw: &[u8], label: &str) -> Result<Vec<f32>, String> {
    if raw.len() < 44 || &raw[0..4] != b"RIFF" || &raw[8..12] != b"WAVE" {
        return Err(format!("无效的 WAV 文件格式: {label}"));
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

    Err(format!("WAV 中缺少 data 块: {label}"))
}

pub fn read_wav_16k_f32(path: &Path) -> Result<Vec<f32>, String> {
    let mut file =
        File::open(path).map_err(|e| format!("读取 WAV 失败 ({}): {e}", path.display()))?;
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)
        .map_err(|e| format!("读取 WAV 内容失败: {e}"))?;
    parse_wav_bytes_16k_f32(&raw, &path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downsample_antialiased_preserves_dc_and_ratio() {
        let input = vec![0.42_f32; 4800];
        let out = downsample_antialiased(&input, 48_000, 16_000);
        assert_eq!(out.len(), 1600);
        assert!((out[0] - 0.42).abs() < 1e-5);
        assert!((out[1599] - 0.42).abs() < 1e-5);
    }

    #[test]
    fn shared_capture_sink_drops_captured_sender_even_when_arc_leaks() {
        let (tx, rx) = mpsc::channel::<Vec<f32>>();
        let sink = Arc::new(SharedCaptureSink::new(move |chunk| {
            let _ = tx.send(chunk);
        }));
        let leaked_callback_clone = Arc::clone(&sink);

        leaked_callback_clone.push_samples(vec![0.1, 0.2]);
        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)).unwrap(),
            vec![0.1, 0.2]
        );

        sink.close();
        leaked_callback_clone.push_samples(vec![0.3, 0.4]);

        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn wav_encode_stream_and_read_round_trip() {
        let samples = [0.0_f32, 0.5, -0.5, 0.25];
        let wav = encode_wav_16k_mono_pcm16(&samples);
        assert_eq!(wav.len(), 44 + 8);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");

        let tmp = std::env::temp_dir().join(format!(
            "shion_type_audio_capture_wav_{}.wav",
            std::process::id()
        ));
        {
            let mut writer = StreamingWavWriter::create(&tmp).unwrap();
            writer.write_f32_samples(&samples).unwrap();
            writer.finalize().unwrap();
        }
        let read_back = read_wav_16k_f32(&tmp).unwrap();
        assert_eq!(read_back.len(), 4);
        assert!((read_back[1] - 0.5).abs() < 0.001);
        assert!((read_back[2] + 0.5).abs() < 0.001);
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn virtual_loopback_device_name_ignores_generic_aggregate() {
        assert!(is_virtual_loopback_device_name("BlackHole 2ch"));
        assert!(is_virtual_loopback_device_name("Soundflower (2ch)"));
        assert!(!is_virtual_loopback_device_name("MacBook Air Aggregate Mic"));
    }
}
