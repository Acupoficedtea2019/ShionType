use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

const TARGET_SAMPLE_RATE: u32 = 16_000;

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

pub fn list_input_devices() -> Result<Vec<AudioDeviceInfo>, String> {
    let host = cpal::default_host();
    let default_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());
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

pub struct AudioRecorder {
    stop_tx: Sender<()>,
    join_handle: Option<JoinHandle<(usize, f32)>>,
    started_at: Instant,
}

/// Decouples the CoreAudio / CPAL callback lifetime from `Sender<Vec<f32>>`.
/// Upstream `cpal 0.15.3` has an `Arc` reference cycle on non-default macOS input devices
/// that keeps `StreamInner` (and the callback closure) alive even after `drop(stream)`.
/// Clearing `tx` explicitly in `close()` guarantees the ASR worker `rx.recv()` always sees EOF.
struct SharedCaptureChannel {
    stopped: AtomicBool,
    tx: Mutex<Option<Sender<Vec<f32>>>>,
}

impl SharedCaptureChannel {
    fn new(tx: Option<Sender<Vec<f32>>>) -> Self {
        Self {
            stopped: AtomicBool::new(false),
            tx: Mutex::new(tx),
        }
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn send_chunk(&self, chunk: Vec<f32>) {
        if self.is_stopped() {
            return;
        }
        if let Ok(guard) = self.tx.try_lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(chunk);
            }
        }
    }

    fn mark_stopped(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    fn close(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.tx.lock() {
            *guard = None;
        }
    }
}

fn build_and_play_stream(
    device: &cpal::Device,
    total_samples: &Arc<Mutex<usize>>,
    level_peak: &Arc<Mutex<f32>>,
    session_max_peak: &Arc<Mutex<f32>>,
    capture_chan: &Arc<SharedCaptureChannel>,
) -> Result<cpal::Stream, String> {
    let supported = device
        .default_input_config()
        .map_err(|e| format!("获取默认麦克风配置失败: {e}"))?;

    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels.max(1) as usize;
    let src_rate = config.sample_rate.0.max(1);

    let count_clone = Arc::clone(total_samples);
    let peak_clone = Arc::clone(level_peak);
    let session_peak_clone = Arc::clone(session_max_peak);
    let chan_clone = Arc::clone(capture_chan);

    let stream = match sample_format {
        SampleFormat::F32 => {
            let chan = Arc::clone(&chan_clone);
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
                        &chan,
                    );
                },
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
        }
        SampleFormat::I16 => {
            let chan = Arc::clone(&chan_clone);
            device.build_input_stream(
                &config,
                move |data: &[i16], _| {
                    if chan.is_stopped() {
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
                        &chan,
                    );
                },
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
        }
        SampleFormat::I32 => {
            let chan = Arc::clone(&chan_clone);
            device.build_input_stream(
                &config,
                move |data: &[i32], _| {
                    if chan.is_stopped() {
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
                        &chan,
                    );
                },
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
        }
        SampleFormat::U16 => {
            let chan = Arc::clone(&chan_clone);
            device.build_input_stream(
                &config,
                move |data: &[u16], _| {
                    if chan.is_stopped() {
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
                        &chan,
                    );
                },
                |err| eprintln!("audio stream error: {err}"),
                None,
            )
        }
        other => return Err(format!("暂不支持的音频采样格式: {other:?}")),
    }
    .map_err(|e| format!("打开麦克风流失败: {e}"))?;

    stream
        .play()
        .map_err(|e| format!("启动麦克风采集失败: {e}"))?;

    Ok(stream)
}

impl AudioRecorder {
    pub fn start(
        app: AppHandle,
        preferred_mic: Option<String>,
        chunk_tx: Option<Sender<Vec<f32>>>,
    ) -> Result<Self, String> {
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let started_at = Instant::now();

        let join_handle = thread::spawn(move || {
            let host = cpal::default_host();
            let total_samples = Arc::new(Mutex::new(0_usize));
            let level_peak = Arc::new(Mutex::new(0.0_f32));
            let session_max_peak = Arc::new(Mutex::new(0.0_f32));
            let capture_chan = Arc::new(SharedCaptureChannel::new(chunk_tx));

            let default_device = host.default_input_device();
            let default_name = default_device.as_ref().and_then(|d| d.name().ok());
            let wants_default = match preferred_mic.as_deref().map(str::trim) {
                None | Some("") => true,
                Some(wanted) => default_name.as_deref() == Some(wanted),
            };

            let stream_res = if !wants_default {
                let preferred_device = preferred_mic.as_ref().and_then(|wanted| {
                    host.input_devices()
                        .ok()
                        .and_then(|mut list| {
                            list.find(|d| d.name().ok().as_deref() == Some(wanted.as_str()))
                        })
                });
                if let Some(dev) = preferred_device {
                    match build_and_play_stream(
                        &dev,
                        &total_samples,
                        &level_peak,
                        &session_max_peak,
                        &capture_chan,
                    ) {
                        Ok(s) => Ok(s),
                        Err(preferred_err) => {
                            if let Some(default_dev) = default_device {
                                build_and_play_stream(
                                    &default_dev,
                                    &total_samples,
                                    &level_peak,
                                    &session_max_peak,
                                    &capture_chan,
                                )
                            } else {
                                Err(preferred_err)
                            }
                        }
                    }
                } else if let Some(default_dev) = default_device {
                    build_and_play_stream(
                        &default_dev,
                        &total_samples,
                        &level_peak,
                        &session_max_peak,
                        &capture_chan,
                    )
                } else {
                    Err("未检测到可用麦克风输入设备".to_string())
                }
            } else if let Some(default_dev) = default_device {
                build_and_play_stream(
                    &default_dev,
                    &total_samples,
                    &level_peak,
                    &session_max_peak,
                    &capture_chan,
                )
            } else {
                Err("未检测到可用麦克风输入设备".to_string())
            };

            let stream = match stream_res {
                Ok(s) => s,
                Err(e) => {
                    capture_chan.close();
                    let _ = ready_tx.send(Err(e));
                    return (0, 0.0);
                }
            };

            let _ = ready_tx.send(Ok(()));

            loop {
                match stop_rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        let lvl = {
                            let mut guard = level_peak.lock().unwrap();
                            let val = *guard;
                            *guard = 0.0;
                            val
                        };
                        let _ = app.emit("audio-level", lvl);
                    }
                }
            }

            capture_chan.mark_stopped();
            let _ = stream.pause();
            capture_chan.close();
            drop(stream);
            let _ = app.emit("audio-level", 0.0_f32);
            let count = *total_samples.lock().unwrap();
            let max_peak = *session_max_peak.lock().unwrap();
            (count, max_peak)
        });

        match ready_rx.recv_timeout(Duration::from_secs(6)) {
            Ok(Ok(())) => Ok(Self {
                stop_tx,
                join_handle: Some(join_handle),
                started_at,
            }),
            Ok(Err(e)) => {
                let _ = join_handle.join();
                Err(e)
            }
            Err(_) => Err("等待麦克风初始化超时".to_string()),
        }
    }

    pub fn stop(mut self) -> AudioStopResult {
        let _ = self.stop_tx.send(());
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

pub(crate) fn mix_interleaved_f32_to_16k_mono(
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
    total_samples: &Arc<Mutex<usize>>,
    peak_out: &Arc<Mutex<f32>>,
    session_max_peak: &Arc<Mutex<f32>>,
    capture_chan: &Arc<SharedCaptureChannel>,
) {
    if data.is_empty() || capture_chan.is_stopped() {
        return;
    }
    let (resampled, rms) = mix_interleaved_f32_to_16k_mono(data, channels, src_rate);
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

    if let Ok(mut guard) = total_samples.lock() {
        *guard += resampled.len();
    }
    capture_chan.send_chunk(resampled);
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
    fn shared_capture_channel_disconnects_receiver_even_when_callback_clone_leaks() {
        let (tx, rx) = mpsc::channel::<Vec<f32>>();
        let capture_chan = Arc::new(SharedCaptureChannel::new(Some(tx)));
        let leaked_callback_clone = Arc::clone(&capture_chan);

        leaked_callback_clone.send_chunk(vec![0.1, 0.2]);
        assert_eq!(rx.recv_timeout(Duration::from_millis(100)).unwrap(), vec![0.1, 0.2]);

        capture_chan.close();
        leaked_callback_clone.send_chunk(vec![0.3, 0.4]);

        assert_eq!(
            rx.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
