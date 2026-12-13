use crate::llm_server::resolve_workspace_or_exe_path;
use serde::{Deserialize, Serialize};
use sherpa_onnx::{
    OfflineRecognizer, OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, OnlineRecognizer,
    OnlineRecognizerConfig, OnlineStream, SileroVadModelConfig, VadModelConfig,
    VoiceActivityDetector,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const SAMPLE_RATE_HZ: i32 = 16_000;
const VAD_WINDOW_SAMPLES: usize = 512;
const QUICK_MAX_BUFFER_SAMPLES: usize = 16_000 * 60;
const SENSE_VOICE_DIRECT_MAX_SAMPLES: usize = 16_000 * 25;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsrModelStatus {
    pub model_dir: String,
    pub ready: bool,
    pub vad_present: bool,
    pub tokens_present: bool,
    pub encoder_present: bool,
    pub decoder_present: bool,
    pub sense_voice_present: bool,
    pub active_engine_label: String,
    pub found_files: Vec<String>,
    pub message: String,
}

pub fn resolve_sense_voice_files(dir: &Path) -> Option<(PathBuf, PathBuf, Option<PathBuf>)> {
    let vad = dir.join("silero_vad.onnx");
    let vad_opt = if vad.is_file() { Some(vad) } else { None };

    let sv_dir = dir.join("sense-voice");
    let candidates = [sv_dir.as_path(), dir];
    for base in candidates {
        let tokens = base.join("tokens.txt");
        let model = if base.join("model.int8.onnx").is_file() {
            base.join("model.int8.onnx")
        } else if base.join("model.onnx").is_file() {
            base.join("model.onnx")
        } else {
            continue;
        };

        if tokens.is_file() && model.is_file() {
            return Some((model, tokens, vad_opt));
        }
    }
    None
}

pub fn resolve_paraformer_files(dir: &Path) -> Option<(PathBuf, PathBuf, PathBuf)> {
    let tokens = dir.join("tokens.txt");
    if !tokens.is_file() {
        return None;
    }

    let encoder = if dir.join("encoder.int8.onnx").is_file() {
        dir.join("encoder.int8.onnx")
    } else if dir.join("encoder.onnx").is_file() {
        dir.join("encoder.onnx")
    } else {
        return None;
    };

    let decoder = if dir.join("decoder.int8.onnx").is_file() {
        dir.join("decoder.int8.onnx")
    } else if dir.join("decoder.onnx").is_file() {
        dir.join("decoder.onnx")
    } else {
        return None;
    };

    Some((encoder, decoder, tokens))
}

pub fn check_asr_models(raw_dir: &str) -> AsrModelStatus {
    let dir = resolve_workspace_or_exe_path(raw_dir);
    let dir_str = dir.to_string_lossy().to_string();
    if !dir.exists() {
        return AsrModelStatus {
            model_dir: dir_str,
            ready: false,
            vad_present: false,
            tokens_present: false,
            encoder_present: false,
            decoder_present: false,
            sense_voice_present: false,
            active_engine_label: "未就绪".to_string(),
            found_files: Vec::new(),
            message: "ASR 模型目录不存在，请先运行模型下载脚本或导入离线包".to_string(),
        };
    }

    let mut found_files = Vec::new();
    let mut vad_present = false;
    let mut tokens_present = false;
    let mut encoder_present = false;
    let mut decoder_present = false;

    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            if lower == "silero_vad.onnx" || (lower.contains("vad") && lower.ends_with(".onnx")) {
                vad_present = true;
            }
            if lower == "tokens.txt" {
                tokens_present = true;
            }
            if lower.contains("encoder") && lower.ends_with(".onnx") {
                encoder_present = true;
            }
            if lower.contains("decoder") && lower.ends_with(".onnx") {
                decoder_present = true;
            }
            found_files.push(name);
        }
    }
    found_files.sort();

    let sense_voice_present = resolve_sense_voice_files(&dir).is_some();
    let paraformer_ready = tokens_present && encoder_present && decoder_present;
    let ready = sense_voice_present || paraformer_ready;

    let active_engine_label = if sense_voice_present && paraformer_ready {
        "2-Pass 双引擎（Paraformer 实时草稿 + SenseVoice-Small 精转）".to_string()
    } else if sense_voice_present {
        "Silero VAD + SenseVoice-Small (高精度双向)".to_string()
    } else if paraformer_ready {
        "Streaming Paraformer (流式回退)".to_string()
    } else {
        "未就绪".to_string()
    };

    let message = if sense_voice_present && paraformer_ready {
        "2-Pass 双引擎就绪：说话实时出草稿，松手高精度覆盖".to_string()
    } else if sense_voice_present {
        "高精度 SenseVoice-Small (INT8) 模型已就绪".to_string()
    } else if paraformer_ready {
        "离线 Streaming Paraformer 模型文件齐全".to_string()
    } else {
        "模型目录已存在，但尚缺少必需的 SenseVoice / Paraformer 模型文件".to_string()
    };

    AsrModelStatus {
        model_dir: dir_str,
        ready,
        vad_present,
        tokens_present,
        encoder_present,
        decoder_present,
        sense_voice_present,
        active_engine_label,
        found_files,
        message,
    }
}

pub fn normalize_asr_language(lang: &str) -> &'static str {
    match lang.trim().to_ascii_lowercase().as_str() {
        "zh" => "zh",
        "yue" => "yue",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        _ => "auto",
    }
}

pub struct StreamingAsrEngine {
    online_draft: Option<OnlineRecognizer>,
    offline_precise: Option<OfflineRecognizer>,
    vad_path: Option<String>,
    pub language: String,
    #[allow(dead_code)]
    pub engine_label: String,
}

impl StreamingAsrEngine {
    pub fn load(raw_dir: &str, language: &str) -> Result<Self, String> {
        let dir = resolve_workspace_or_exe_path(raw_dir);
        let norm_lang = normalize_asr_language(language).to_string();

        let online_draft = if let Some((encoder, decoder, tokens)) = resolve_paraformer_files(&dir) {
            let mut cfg = OnlineRecognizerConfig::default();
            cfg.model_config.paraformer.encoder = Some(encoder.to_string_lossy().into_owned());
            cfg.model_config.paraformer.decoder = Some(decoder.to_string_lossy().into_owned());
            cfg.model_config.tokens = Some(tokens.to_string_lossy().into_owned());
            cfg.model_config.num_threads = 2;
            cfg.model_config.provider = Some("cpu".to_string());
            cfg.decoding_method = Some("greedy_search".to_string());
            cfg.enable_endpoint = true;
            cfg.rule1_min_trailing_silence = 2.4;
            cfg.rule2_min_trailing_silence = 1.2;
            cfg.rule3_min_utterance_length = 25.0;
            OnlineRecognizer::create(&cfg)
        } else {
            None
        };

        let mut vad_path = if dir.join("silero_vad.onnx").is_file() {
            Some(dir.join("silero_vad.onnx").to_string_lossy().into_owned())
        } else {
            None
        };

        let offline_precise = if let Some((model, tokens, vad_opt)) = resolve_sense_voice_files(&dir)
        {
            if vad_path.is_none() {
                vad_path = vad_opt.map(|p| p.to_string_lossy().into_owned());
            }
            let mut cfg = OfflineRecognizerConfig::default();
            cfg.model_config.sense_voice = OfflineSenseVoiceModelConfig {
                model: Some(model.to_string_lossy().into_owned()),
                language: Some(norm_lang.clone()),
                use_itn: true,
            };
            cfg.model_config.tokens = Some(tokens.to_string_lossy().into_owned());
            cfg.model_config.num_threads = 4;
            cfg.model_config.provider = Some("cpu".to_string());
            cfg.decoding_method = Some("greedy_search".to_string());
            OfflineRecognizer::create(&cfg)
        } else {
            None
        };

        if online_draft.is_none() && offline_precise.is_none() {
            return Err(format!(
                "在目录 {} 中未找到可用的 Paraformer 或 SenseVoice 模型文件",
                dir.display()
            ));
        }

        let engine_label = match (&online_draft, &offline_precise) {
            (Some(_), Some(_)) => "2-Pass 双引擎（Paraformer 实时草稿 + SenseVoice-Small 精转）",
            (None, Some(_)) => "Silero VAD + SenseVoice-Small (高精度双向)",
            (Some(_), None) => "Streaming Paraformer (流式回退)",
            (None, None) => unreachable!(),
        }
        .to_string();

        Ok(Self {
            online_draft,
            offline_precise,
            vad_path,
            language: norm_lang,
            engine_label,
        })
    }

    pub fn create_quick_session(self: &Arc<Self>) -> QuickTwoPassSession {
        let stream = self.online_draft.as_ref().map(|r| r.create_stream());
        QuickTwoPassSession {
            engine: Arc::clone(self),
            stream,
            committed_drafts: Vec::new(),
            pcm_buf: Vec::with_capacity(SAMPLE_RATE_HZ as usize * 8),
        }
    }

    pub fn create_continuous_session(self: &Arc<Self>) -> ContinuousQuickSession {
        let stream = self.online_draft.as_ref().map(|r| r.create_stream());
        let vad = if self.offline_precise.is_some() {
            self.vad_path.as_ref().and_then(|vp| {
                let mut vad_cfg = VadModelConfig::default();
                vad_cfg.silero_vad = SileroVadModelConfig {
                    model: Some(vp.clone()),
                    threshold: 0.45,
                    min_silence_duration: 1.2,
                    min_speech_duration: 0.25,
                    window_size: VAD_WINDOW_SAMPLES as i32,
                    max_speech_duration: 18.0,
                };
                vad_cfg.sample_rate = SAMPLE_RATE_HZ;
                vad_cfg.num_threads = 1;
                vad_cfg.provider = Some("cpu".to_string());
                VoiceActivityDetector::create(&vad_cfg, 30.0).map(Mutex::new)
            })
        } else {
            None
        };

        ContinuousQuickSession {
            engine: Arc::clone(self),
            stream,
            vad,
            pending_vad: Vec::with_capacity(VAD_WINDOW_SAMPLES * 2),
            current_seg_fallback: Vec::with_capacity(SAMPLE_RATE_HZ as usize * 6),
        }
    }

    pub fn create_review_session(self: &Arc<Self>) -> ReviewSession {
        if let (Some(_), Some(vad_path)) = (&self.offline_precise, &self.vad_path) {
            let mut vad_cfg = VadModelConfig::default();
            vad_cfg.silero_vad = SileroVadModelConfig {
                model: Some(vad_path.clone()),
                threshold: 0.45,
                min_silence_duration: 0.55,
                min_speech_duration: 0.20,
                window_size: VAD_WINDOW_SAMPLES as i32,
                max_speech_duration: 15.0,
            };
            vad_cfg.sample_rate = SAMPLE_RATE_HZ;
            vad_cfg.num_threads = 1;
            vad_cfg.provider = Some("cpu".to_string());

            if let Some(vad) = VoiceActivityDetector::create(&vad_cfg, 30.0) {
                return ReviewSession {
                    engine: Arc::clone(self),
                    inner: ReviewInner::SenseVoice {
                        vad: Mutex::new(vad),
                        pending_vad: Vec::with_capacity(VAD_WINDOW_SAMPLES * 2),
                        raw_fallback: Vec::new(),
                        any_vad_emitted: false,
                    },
                };
            }
        }

        let stream = self
            .online_draft
            .as_ref()
            .expect("either SenseVoice+VAD or Paraformer must be available")
            .create_stream();
        ReviewSession {
            engine: Arc::clone(self),
            inner: ReviewInner::Paraformer { stream },
        }
    }
}

pub struct QuickTwoPassSession {
    engine: Arc<StreamingAsrEngine>,
    stream: Option<OnlineStream>,
    committed_drafts: Vec<String>,
    pcm_buf: Vec<f32>,
}

impl QuickTwoPassSession {
    /// Feed 16kHz audio during key-hold and return the cumulative Pass-1 live draft string.
    pub fn accept_samples(&mut self, samples_16k: &[f32]) -> String {
        if !samples_16k.is_empty() && self.pcm_buf.len() < QUICK_MAX_BUFFER_SAMPLES {
            let remaining = QUICK_MAX_BUFFER_SAMPLES - self.pcm_buf.len();
            let take = samples_16k.len().min(remaining);
            self.pcm_buf.extend_from_slice(&samples_16k[..take]);
        }

        if let (Some(recognizer), Some(stream)) = (&self.engine.online_draft, &self.stream) {
            if !samples_16k.is_empty() {
                stream.accept_waveform(SAMPLE_RATE_HZ, samples_16k);
                while recognizer.is_ready(stream) {
                    recognizer.decode(stream);
                }
            }

            let current = recognizer
                .get_result(stream)
                .map(|r| r.text.trim().to_string())
                .unwrap_or_default();

            if recognizer.is_endpoint(stream) {
                recognizer.reset(stream);
                if !current.is_empty() {
                    self.committed_drafts.push(current);
                }
                return self.committed_drafts.join("");
            }

            return join_draft_parts(&self.committed_drafts, &current);
        }

        String::new()
    }

    /// On key release, run Pass-2 high-accuracy SenseVoice-Small on the complete buffered audio.
    pub fn finish_pass2(&mut self) -> String {
        if let Some(recognizer) = &self.engine.offline_precise {
            if self.pcm_buf.len() >= 2400 {
                let peak = self
                    .pcm_buf
                    .iter()
                    .copied()
                    .map(f32::abs)
                    .fold(0.0_f32, f32::max);
                if peak > 0.008 {
                    if self.pcm_buf.len() <= SENSE_VOICE_DIRECT_MAX_SAMPLES {
                        if let Some(text) = decode_sense_voice(recognizer, &self.pcm_buf) {
                            return text;
                        }
                    } else if let Some(vad_path) = &self.engine.vad_path {
                        if let Some(text) = decode_long_via_vad(recognizer, vad_path, &self.pcm_buf)
                        {
                            return text;
                        }
                    } else if let Some(text) = decode_sense_voice(recognizer, &self.pcm_buf) {
                        return text;
                    }
                }
            }
        }

        // Fallback to flushed Pass-1 Paraformer text.
        if let (Some(recognizer), Some(stream)) = (&self.engine.online_draft, &self.stream) {
            let tail_silence = vec![0.0_f32; 6400];
            stream.accept_waveform(SAMPLE_RATE_HZ, &tail_silence);
            stream.input_finished();
            while recognizer.is_ready(stream) {
                recognizer.decode(stream);
            }
            let current = recognizer
                .get_result(stream)
                .map(|r| r.text.trim().to_string())
                .unwrap_or_default();
            return join_draft_parts(&self.committed_drafts, &current);
        }

        String::new()
    }
}

pub struct ContinuousStep {
    pub live_draft: String,
    pub committed_segments: Vec<String>,
}

pub struct ContinuousQuickSession {
    engine: Arc<StreamingAsrEngine>,
    stream: Option<OnlineStream>,
    vad: Option<Mutex<VoiceActivityDetector>>,
    pending_vad: Vec<f32>,
    current_seg_fallback: Vec<f32>,
}

impl ContinuousQuickSession {
    pub fn accept_samples(&mut self, samples_16k: &[f32]) -> ContinuousStep {
        let mut committed_segments = Vec::new();
        let mut reset_online_after_vad = false;

        if !samples_16k.is_empty() && self.current_seg_fallback.len() < SAMPLE_RATE_HZ as usize * 20
        {
            self.current_seg_fallback.extend_from_slice(samples_16k);
        }

        if let (Some(vad_mutex), Some(recognizer)) = (&self.vad, &self.engine.offline_precise) {
            if !samples_16k.is_empty() {
                self.pending_vad.extend_from_slice(samples_16k);
            }
            if let Ok(vad_guard) = vad_mutex.lock() {
                while self.pending_vad.len() >= VAD_WINDOW_SAMPLES {
                    let window: Vec<f32> = self.pending_vad.drain(..VAD_WINDOW_SAMPLES).collect();
                    vad_guard.accept_waveform(&window);
                }
                while !vad_guard.is_empty() {
                    if let Some(seg) = vad_guard.front() {
                        if let Some(text) = decode_sense_voice(recognizer, seg.samples()) {
                            committed_segments.push(text);
                            reset_online_after_vad = true;
                        }
                    }
                    vad_guard.pop();
                }
            }
            if reset_online_after_vad {
                self.current_seg_fallback.clear();
            }
        }

        let mut live_draft = String::new();
        if let (Some(recognizer), Some(stream)) = (&self.engine.online_draft, &self.stream) {
            if reset_online_after_vad {
                recognizer.reset(stream);
            } else if !samples_16k.is_empty() {
                stream.accept_waveform(SAMPLE_RATE_HZ, samples_16k);
                while recognizer.is_ready(stream) {
                    recognizer.decode(stream);
                }
                let current = recognizer
                    .get_result(stream)
                    .map(|r| r.text.trim().to_string())
                    .unwrap_or_default();

                if recognizer.is_endpoint(stream) {
                    recognizer.reset(stream);
                    if self.vad.is_none() && !current.is_empty() {
                        committed_segments.push(current);
                    }
                } else {
                    live_draft = current;
                }
            }
        }

        ContinuousStep {
            live_draft,
            committed_segments,
        }
    }

    pub fn finish_tail(&mut self) -> Option<String> {
        if let (Some(vad_mutex), Some(recognizer)) = (&self.vad, &self.engine.offline_precise) {
            let mut parts = Vec::new();
            if let Ok(vad_guard) = vad_mutex.lock() {
                if !self.pending_vad.is_empty() {
                    self.pending_vad.resize(VAD_WINDOW_SAMPLES, 0.0);
                    vad_guard.accept_waveform(&self.pending_vad);
                    self.pending_vad.clear();
                }
                vad_guard.flush();
                while !vad_guard.is_empty() {
                    if let Some(seg) = vad_guard.front() {
                        if let Some(text) = decode_sense_voice(recognizer, seg.samples()) {
                            parts.push(text);
                        }
                    }
                    vad_guard.pop();
                }
            }

            if !parts.is_empty() {
                return join_sentences(&parts);
            }

            if self.current_seg_fallback.len() >= 2400 {
                let peak = self
                    .current_seg_fallback
                    .iter()
                    .copied()
                    .map(f32::abs)
                    .fold(0.0_f32, f32::max);
                if peak > 0.008 {
                    if let Some(text) = decode_sense_voice(recognizer, &self.current_seg_fallback) {
                        return Some(text);
                    }
                }
            }
            return None;
        }

        if let (Some(recognizer), Some(stream)) = (&self.engine.online_draft, &self.stream) {
            let tail_silence = vec![0.0_f32; 6400];
            stream.accept_waveform(SAMPLE_RATE_HZ, &tail_silence);
            stream.input_finished();
            while recognizer.is_ready(stream) {
                recognizer.decode(stream);
            }
            let text = recognizer
                .get_result(stream)
                .map(|r| r.text.trim().to_string())
                .unwrap_or_default();
            if !text.is_empty() {
                return Some(text);
            }
        }

        None
    }
}

pub struct StreamingStep {
    pub partial: String,
    pub committed: Option<String>,
}

enum ReviewInner {
    SenseVoice {
        vad: Mutex<VoiceActivityDetector>,
        pending_vad: Vec<f32>,
        raw_fallback: Vec<f32>,
        any_vad_emitted: bool,
    },
    Paraformer {
        stream: OnlineStream,
    },
}

pub struct ReviewSession {
    engine: Arc<StreamingAsrEngine>,
    inner: ReviewInner,
}

fn join_draft_parts(committed: &[String], partial: &str) -> String {
    let mut combined = committed.join("");
    if !partial.is_empty() {
        if !combined.is_empty()
            && combined.chars().last().is_some_and(|c| c.is_ascii_alphanumeric())
            && partial.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        {
            combined.push(' ');
        }
        combined.push_str(partial);
    }
    combined
}

fn decode_sense_voice(recognizer: &OfflineRecognizer, samples: &[f32]) -> Option<String> {
    if samples.len() < 1600 {
        return None;
    }
    let stream = recognizer.create_stream();
    stream.accept_waveform(SAMPLE_RATE_HZ, samples);
    recognizer.decode(&stream);
    let text = stream
        .get_result()
        .map(|r| r.text.trim().to_string())
        .unwrap_or_default();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn decode_long_via_vad(
    recognizer: &OfflineRecognizer,
    vad_path: &str,
    samples: &[f32],
) -> Option<String> {
    let mut vad_cfg = VadModelConfig::default();
    vad_cfg.silero_vad = SileroVadModelConfig {
        model: Some(vad_path.to_string()),
        threshold: 0.45,
        min_silence_duration: 0.55,
        min_speech_duration: 0.20,
        window_size: VAD_WINDOW_SAMPLES as i32,
        max_speech_duration: 18.0,
    };
    vad_cfg.sample_rate = SAMPLE_RATE_HZ;
    vad_cfg.num_threads = 1;
    vad_cfg.provider = Some("cpu".to_string());

    let vad = VoiceActivityDetector::create(&vad_cfg, 30.0)?;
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

    let mut parts = Vec::new();
    while !vad.is_empty() {
        if let Some(seg) = vad.front() {
            if let Some(text) = decode_sense_voice(recognizer, seg.samples()) {
                parts.push(text);
            }
        }
        vad.pop();
    }
    join_sentences(&parts)
}

fn join_sentences(parts: &[String]) -> Option<String> {
    let joined = parts.join("");
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

impl ReviewSession {
    pub fn accept_samples(&mut self, samples_16k: &[f32]) -> StreamingStep {
        match (&mut self.inner, &self.engine.offline_precise, &self.engine.online_draft) {
            (
                ReviewInner::SenseVoice {
                    vad,
                    pending_vad,
                    raw_fallback,
                    any_vad_emitted,
                },
                Some(recognizer),
                _,
            ) => {
                if !samples_16k.is_empty() {
                    pending_vad.extend_from_slice(samples_16k);
                    if raw_fallback.len() < SAMPLE_RATE_HZ as usize * 12 {
                        raw_fallback.extend_from_slice(samples_16k);
                    }
                }

                let vad_guard = vad.lock().unwrap();
                while pending_vad.len() >= VAD_WINDOW_SAMPLES {
                    let window: Vec<f32> = pending_vad.drain(..VAD_WINDOW_SAMPLES).collect();
                    vad_guard.accept_waveform(&window);
                }

                let mut committed_parts = Vec::new();
                while !vad_guard.is_empty() {
                    if let Some(seg) = vad_guard.front() {
                        if let Some(text) = decode_sense_voice(recognizer, seg.samples()) {
                            committed_parts.push(text);
                            *any_vad_emitted = true;
                        }
                    }
                    vad_guard.pop();
                }

                let committed = join_sentences(&committed_parts);
                let partial = if vad_guard.detected() {
                    "正在聆听...".to_string()
                } else {
                    String::new()
                };

                StreamingStep { partial, committed }
            }
            (ReviewInner::Paraformer { stream }, _, Some(recognizer)) => {
                if !samples_16k.is_empty() {
                    stream.accept_waveform(SAMPLE_RATE_HZ, samples_16k);
                    while recognizer.is_ready(stream) {
                        recognizer.decode(stream);
                    }
                }

                let current = recognizer
                    .get_result(stream)
                    .map(|r| r.text.trim().to_string())
                    .unwrap_or_default();

                if recognizer.is_endpoint(stream) {
                    recognizer.reset(stream);
                    let committed = if current.is_empty() {
                        None
                    } else {
                        Some(current)
                    };
                    return StreamingStep {
                        partial: String::new(),
                        committed,
                    };
                }

                StreamingStep {
                    partial: current,
                    committed: None,
                }
            }
            _ => unreachable!("mismatched review session and engine"),
        }
    }

    pub fn finish(&mut self) -> Option<String> {
        match (&mut self.inner, &self.engine.offline_precise, &self.engine.online_draft) {
            (
                ReviewInner::SenseVoice {
                    vad,
                    pending_vad,
                    raw_fallback,
                    any_vad_emitted,
                },
                Some(recognizer),
                _,
            ) => {
                let vad_guard = vad.lock().unwrap();
                if !pending_vad.is_empty() {
                    pending_vad.resize(VAD_WINDOW_SAMPLES, 0.0);
                    vad_guard.accept_waveform(pending_vad);
                    pending_vad.clear();
                }
                vad_guard.flush();

                let mut parts = Vec::new();
                while !vad_guard.is_empty() {
                    if let Some(seg) = vad_guard.front() {
                        if let Some(text) = decode_sense_voice(recognizer, seg.samples()) {
                            parts.push(text);
                            *any_vad_emitted = true;
                        }
                    }
                    vad_guard.pop();
                }

                if parts.is_empty() && !*any_vad_emitted && raw_fallback.len() >= 4800 {
                    let peak = raw_fallback
                        .iter()
                        .copied()
                        .map(f32::abs)
                        .fold(0.0_f32, f32::max);
                    if peak > 0.01 {
                        if let Some(text) = decode_sense_voice(recognizer, raw_fallback) {
                            parts.push(text);
                        }
                    }
                }

                join_sentences(&parts)
            }
            (ReviewInner::Paraformer { stream }, _, Some(recognizer)) => {
                let tail_silence = vec![0.0_f32; 6400];
                stream.accept_waveform(SAMPLE_RATE_HZ, &tail_silence);
                stream.input_finished();
                while recognizer.is_ready(stream) {
                    recognizer.decode(stream);
                }
                let text = recognizer
                    .get_result(stream)
                    .map(|r| r.text.trim().to_string())
                    .unwrap_or_default();
                if text.is_empty() {
                    None
                } else {
                    Some(text)
                }
            }
            _ => unreachable!("mismatched review session and engine"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_normalization_falls_back_to_auto() {
        assert_eq!(normalize_asr_language("zh"), "zh");
        assert_eq!(normalize_asr_language("YUE"), "yue");
        assert_eq!(normalize_asr_language("en"), "en");
        assert_eq!(normalize_asr_language("unknown"), "auto");
    }

    #[test]
    fn asr_loads_and_decodes_silence_when_models_present() {
        let status = check_asr_models("models/asr");
        if !status.ready {
            return;
        }
        let engine = Arc::new(
            StreamingAsrEngine::load("models/asr", "auto")
                .expect("StreamingAsrEngine::load should succeed"),
        );
        if status.sense_voice_present && status.encoder_present && status.decoder_present {
            assert!(engine.engine_label.contains("2-Pass"));
        }

        let mut quick = engine.create_quick_session();
        let draft = quick.accept_samples(&vec![0.0_f32; 3200]);
        assert!(draft.is_empty());
        let final_text = quick.finish_pass2();
        assert!(final_text.is_empty());

        let mut continuous = engine.create_continuous_session();
        let cont_step = continuous.accept_samples(&vec![0.0_f32; 3200]);
        assert!(cont_step.committed_segments.is_empty());
        assert!(continuous.finish_tail().is_none());

        let mut review = engine.create_review_session();
        let step = review.accept_samples(&vec![0.0_f32; 3200]);
        assert!(step.committed.is_none());
        assert!(review.finish().is_none());
    }
}
