use crate::domain::AsrEngineMode;
use crate::infra::paths::resolve_workspace_or_exe_path;
use serde::{Deserialize, Serialize};
use sherpa_onnx::{
    OfflineQwen3ASRModelConfig, OfflineRecognizer, OfflineRecognizerConfig,
    OfflineSenseVoiceModelConfig, OnlineRecognizer, OnlineRecognizerConfig, OnlineStream,
    SileroVadModelConfig, VadModelConfig, VoiceActivityDetector,
};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const SAMPLE_RATE_HZ: i32 = 16_000;
const VAD_WINDOW_SAMPLES: usize = 512;
const QUICK_MAX_BUFFER_SAMPLES: usize = 16_000 * 180;
const SENSE_VOICE_DIRECT_MAX_SAMPLES: usize = 16_000 * 25;
const MAX_ONLINE_DECODE_STEPS: usize = 512;

fn drain_online_decode(recognizer: &OnlineRecognizer, stream: &OnlineStream) {
    for _ in 0..MAX_ONLINE_DECODE_STEPS {
        if !recognizer.is_ready(stream) {
            break;
        }
        recognizer.decode(stream);
    }
}

#[derive(Debug, Clone)]
pub struct WhisperPass2Config {
    pub base_url: String,
    pub language: String,
    pub initial_prompt: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsrModelStatus {
    pub model_dir: String,
    pub ready: bool,
    pub vad_present: bool,
    pub tokens_present: bool,
    pub encoder_present: bool,
    pub decoder_present: bool,
    pub sense_voice_present: bool,
    #[serde(default)]
    pub qwen3_06b_present: bool,
    #[serde(default)]
    pub qwen3_17b_present: bool,
    #[serde(default)]
    pub qwen3_06b_dir: String,
    #[serde(default)]
    pub qwen3_17b_dir: String,
    pub active_engine_label: String,
    pub found_files: Vec<String>,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct Qwen3AsrPaths {
    pub conv_frontend: PathBuf,
    pub encoder: PathBuf,
    pub decoder: PathBuf,
    pub tokenizer_dir: PathBuf,
    pub max_total_len: i32,
    pub max_new_tokens: i32,
}

fn non_empty_file(path: &Path) -> bool {
    path.is_file() && fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false)
}

fn pick_non_empty_file(dir: &Path, candidates: &[&str]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(|name| dir.join(name))
        .find(|p| non_empty_file(p))
}

pub fn resolve_qwen3_asr_files(asr_dir: &Path, variant: &str) -> Option<Qwen3AsrPaths> {
    let spec = crate::domain::qwen3_asr_spec(variant)?;
    let sub = asr_dir.join(spec.dir_name);
    let conv_frontend = sub.join("conv_frontend.onnx");
    if !non_empty_file(&conv_frontend) {
        return None;
    }
    let encoder = pick_non_empty_file(&sub, &["encoder.int8.onnx", "encoder.onnx"])?;
    let decoder = pick_non_empty_file(&sub, &["decoder.int8.onnx", "decoder.onnx"])?;

    if spec.variant == "1.7b" {
        let dec_len = fs::metadata(&decoder).map(|m| m.len()).unwrap_or(0);
        if dec_len < 50 * 1024 * 1024 {
            let dec_name = decoder.file_name()?.to_string_lossy();
            let ext_data = sub.join(format!("{dec_name}.data"));
            let data_len = fs::metadata(&ext_data).map(|m| m.len()).unwrap_or(0);
            if data_len < 100 * 1024 * 1024 {
                return None;
            }
        }
    }

    let tokenizer_dir = sub.join("tokenizer");
    if !non_empty_file(&tokenizer_dir.join("vocab.json"))
        || !non_empty_file(&tokenizer_dir.join("merges.txt"))
    {
        return None;
    }

    Some(Qwen3AsrPaths {
        conv_frontend,
        encoder,
        decoder,
        tokenizer_dir,
        max_total_len: spec.max_total_len,
        max_new_tokens: spec.max_new_tokens,
    })
}

/// Builds a concise CSV hotwords string (`<= 64` chars, max 8 terms) for Qwen3-ASR from
/// user-configured hotwords only, stripping `<=` alias rules so unmentioned terms never pollute decoding.
pub fn build_qwen3_hotwords_csv(hotwords: &[String]) -> String {
    let mut seen = HashSet::new();
    let mut terms = Vec::new();
    for term in crate::hotwords::extract_canonical_hotwords(hotwords) {
        let clean = term.replace(['\0', ',', '，'], " ").trim().to_string();
        if !clean.is_empty() && seen.insert(clean.to_ascii_lowercase()) {
            terms.push(clean);
            if terms.len() >= 8 {
                break;
            }
        }
    }

    let mut out = String::new();
    let mut chars_used = 0usize;
    for term in terms {
        let sep_len = usize::from(!out.is_empty());
        let tlen = term.chars().count();
        if chars_used + sep_len + tlen > 64 {
            break;
        }
        if !out.is_empty() {
            out.push(',');
        }
        out.push_str(&term);
        chars_used += sep_len + tlen;
    }
    out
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
    check_asr_models_for_mode(raw_dir, AsrEngineMode::SenseVoice)
}

pub fn check_asr_models_for_mode(raw_dir: &str, active_mode: AsrEngineMode) -> AsrModelStatus {
    let dir = resolve_workspace_or_exe_path(raw_dir);
    let dir_str = dir.to_string_lossy().to_string();
    let qwen3_06b_dir = dir.join("qwen3-asr-0.6b").to_string_lossy().to_string();
    let qwen3_17b_dir = dir.join("qwen3-asr-1.7b").to_string_lossy().to_string();
    if !dir.exists() {
        return AsrModelStatus {
            model_dir: dir_str,
            ready: false,
            vad_present: false,
            tokens_present: false,
            encoder_present: false,
            decoder_present: false,
            sense_voice_present: false,
            qwen3_06b_present: false,
            qwen3_17b_present: false,
            qwen3_06b_dir,
            qwen3_17b_dir,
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
    let qwen3_06b_present = crate::qwen3_asr_server::resolve_qwen3_asr_gguf_files(&dir, "0.6b").is_some()
        || (crate::qwen3_asr_server::resolve_sglang_omni_mlx_binary(&dir).is_some()
            && crate::qwen3_asr_server::resolve_qwen3_asr_mlx_dir(&dir, "0.6b").is_some())
        || resolve_qwen3_asr_files(&dir, "0.6b").is_some();
    let qwen3_17b_present = crate::qwen3_asr_server::resolve_qwen3_asr_gguf_files(&dir, "1.7b").is_some()
        || (crate::qwen3_asr_server::resolve_sglang_omni_mlx_binary(&dir).is_some()
            && crate::qwen3_asr_server::resolve_qwen3_asr_mlx_dir(&dir, "1.7b").is_some())
        || resolve_qwen3_asr_files(&dir, "1.7b").is_some();
    let paraformer_ready = tokens_present && encoder_present && decoder_present;
    let ready = sense_voice_present || paraformer_ready || qwen3_06b_present || qwen3_17b_present;

    let active_engine_label = match active_mode {
        AsrEngineMode::Qwen3Asr17B if qwen3_17b_present => {
            if paraformer_ready {
                "2-Pass 双引擎（Paraformer 实时草稿 + Qwen3-ASR 1.7B 旗舰精转）".to_string()
            } else {
                "Qwen3-ASR 1.7B (INT8 原生热词)".to_string()
            }
        }
        AsrEngineMode::Qwen3Asr06B if qwen3_06b_present => {
            if paraformer_ready {
                "2-Pass 双引擎（Paraformer 实时草稿 + Qwen3-ASR 0.6B 精转）".to_string()
            } else {
                "Qwen3-ASR 0.6B (INT8 原生热词)".to_string()
            }
        }
        AsrEngineMode::WhisperTurbo => {
            "2-Pass 双引擎（Paraformer 实时草稿 + Whisper-Large-v3-Turbo）".to_string()
        }
        _ if sense_voice_present && paraformer_ready => {
            "2-Pass 双引擎（Paraformer 实时草稿 + SenseVoice-Small 精转）".to_string()
        }
        _ if sense_voice_present => "Silero VAD + SenseVoice-Small (高精度双向)".to_string(),
        _ if paraformer_ready => "Streaming Paraformer (流式回退)".to_string(),
        _ if qwen3_17b_present => "Qwen3-ASR 1.7B (INT8)".to_string(),
        _ if qwen3_06b_present => "Qwen3-ASR 0.6B (INT8)".to_string(),
        _ => "未就绪".to_string(),
    };

    let message = match active_mode {
        AsrEngineMode::Qwen3Asr17B if qwen3_17b_present => {
            "Qwen3-ASR 1.7B (INT8) 已就绪，支持原生热词与长句上下文".to_string()
        }
        AsrEngineMode::Qwen3Asr06B if qwen3_06b_present => {
            "Qwen3-ASR 0.6B (INT8) 已就绪，支持原生热词与 22 种中文方言".to_string()
        }
        _ if sense_voice_present && paraformer_ready => {
            "2-Pass 双引擎就绪：说话实时出草稿，松手高精度覆盖".to_string()
        }
        _ if sense_voice_present => "高精度 SenseVoice-Small (INT8) 模型已就绪".to_string(),
        _ if paraformer_ready => "离线 Streaming Paraformer 模型文件齐全".to_string(),
        _ => "模型目录已存在，但尚缺少必需的识别模型文件".to_string(),
    };

    AsrModelStatus {
        model_dir: dir_str,
        ready,
        vad_present,
        tokens_present,
        encoder_present,
        decoder_present,
        sense_voice_present,
        qwen3_06b_present,
        qwen3_17b_present,
        qwen3_06b_dir,
        qwen3_17b_dir,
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
        "pl" => "pl",
        "ja" => "ja",
        "ko" => "ko",
        "de" => "de",
        "fr" => "fr",
        _ => "auto",
    }
}

pub fn preferred_asr_providers() -> Vec<&'static str> {
    #[cfg(target_os = "windows")]
    {
        vec!["directml", "cpu"]
    }
    #[cfg(target_os = "macos")]
    {
        vec!["cpu"]
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        vec!["cpu"]
    }
}

pub fn optimal_asr_threads() -> (i32, i32) {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let paraformer = (cores / 4).clamp(2, 4) as i32;
    let sense_voice = if cfg!(target_os = "macos") {
        ((cores * 3) / 4).clamp(4, 8) as i32
    } else {
        (cores / 2).clamp(4, 8) as i32
    };
    (paraformer, sense_voice)
}

fn qwen3_language_option(norm_lang: &str) -> Option<&'static str> {
    match norm_lang {
        "zh" => Some("Chinese"),
        "yue" => Some("Cantonese"),
        "en" => Some("English"),
        "pl" => Some("Polish"),
        "ja" => Some("Japanese"),
        "ko" => Some("Korean"),
        "de" => Some("German"),
        "fr" => Some("French"),
        _ => None,
    }
}

pub(crate) fn has_audible_speech(samples: &[f32], min_len: usize) -> bool {
    if samples.len() < min_len {
        return false;
    }
    let mut peak = 0.0_f32;
    let mut sq_sum = 0.0_f64;
    for &s in samples {
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        let d = s as f64;
        sq_sum += d * d;
    }
    let rms = (sq_sum / samples.len() as f64).sqrt() as f32;
    peak >= 0.014 && rms >= 0.0032
}

pub(crate) fn has_sustained_missed_speech(slice: &[f32], full_pcm: &[f32]) -> bool {
    if slice.len() < 2_400 {
        return false;
    }
    let mut slice_peak = 0.0_f32;
    let mut slice_sq = 0.0_f64;
    for &s in slice {
        let a = s.abs();
        if a > slice_peak {
            slice_peak = a;
        }
        let d = s as f64;
        slice_sq += d * d;
    }
    let slice_rms = (slice_sq / slice.len() as f64).sqrt() as f32;
    if slice_peak < 0.020 || slice_rms < 0.0042 {
        return false;
    }

    if !full_pcm.is_empty() {
        let full_sq: f64 = full_pcm.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let full_rms = (full_sq / full_pcm.len() as f64).sqrt() as f32;
        if slice_rms < full_rms * 0.35 {
            return false;
        }
    }

    const WIN: usize = 1_600; // 100ms
    let mut active_wins = 0_usize;
    for chunk in slice.chunks_exact(WIN) {
        let sq: f64 = chunk.iter().map(|&s| (s as f64) * (s as f64)).sum();
        let rms = (sq / WIN as f64).sqrt() as f32;
        if rms >= 0.0045 {
            active_wins += 1;
        }
    }
    let min_wins = if slice.len() >= WIN * 2 { 2 } else { 1 };
    active_wins >= min_wins
}

/// Splits long audio segments (> `max_chunk_samples`) along low-energy pause valleys
/// so autoregressive Qwen3-ASR never exceeds its token/KV budget, while guarding
/// against stub trailing chunks (`min_tail_s = 5s` when `max_chunk_samples >= 160_000`).
pub(crate) fn split_audio_at_energy_valleys(
    samples: &[f32],
    max_chunk_samples: usize,
) -> Vec<&[f32]> {
    if samples.len() <= max_chunk_samples || max_chunk_samples < 3_200 {
        return vec![samples];
    }

    const WIN: usize = 320;
    const STEP: usize = 160;
    const MIN_TAIL_SAMPLES: usize = 16_000 * 5;
    let min_tail_samples = if max_chunk_samples >= 160_000 {
        MIN_TAIL_SAMPLES
    } else {
        0
    };
    let tail_grace = if min_tail_samples > 0 {
        0
    } else {
        SAMPLE_RATE_HZ as usize
    };
    let mut chunks = Vec::new();
    let mut cursor = 0_usize;

    while cursor < samples.len() {
        let remaining = samples.len() - cursor;
        if remaining <= max_chunk_samples.saturating_add(tail_grace) {
            chunks.push(&samples[cursor..]);
            break;
        }

        let search_start = cursor + (max_chunk_samples * 7) / 10;
        let search_end = (cursor + max_chunk_samples).min(samples.len());
        let mut best_split = search_end;
        let mut best_energy = f64::INFINITY;

        if search_end >= search_start + WIN {
            let mut pos = search_start;
            while pos + WIN <= search_end {
                let energy: f64 = samples[pos..pos + WIN]
                    .iter()
                    .map(|&s| {
                        let d = s as f64;
                        d * d
                    })
                    .sum();
                if energy < best_energy {
                    best_energy = energy;
                    best_split = pos + WIN / 2;
                }
                pos += STEP;
            }
        }

        // sglang-omni RMSSplitter min_tail_s protection: avoid leaving a 1-2s stub tail.
        let tail_after = samples.len().saturating_sub(best_split);
        if min_tail_samples > 0 && tail_after > 0 && tail_after < min_tail_samples {
            let pull_start =
                (cursor + min_tail_samples).max(samples.len().saturating_sub(max_chunk_samples));
            let pull_end = samples
                .len()
                .saturating_sub(min_tail_samples)
                .min(cursor + max_chunk_samples);
            if pull_start <= pull_end {
                best_split = pull_end;
                best_energy = f64::INFINITY;
                if pull_end >= pull_start + WIN {
                    let mut pos = pull_start;
                    while pos + WIN <= pull_end {
                        let cand = pos + WIN / 2;
                        let energy: f64 = samples[pos..pos + WIN]
                            .iter()
                            .map(|&s| {
                                let d = s as f64;
                                d * d
                            })
                            .sum();
                        if energy + 1e-9 < best_energy
                            || ((energy - best_energy).abs() <= 1e-9 && cand > best_split)
                        {
                            best_energy = energy;
                            best_split = cand;
                        }
                        pos += STEP;
                    }
                }
                best_split = best_split.clamp(pull_start, pull_end);
            }
        }

        if best_split <= cursor {
            best_split = search_end;
        } else if best_split > search_end {
            best_split = search_end;
        }
        chunks.push(&samples[cursor..best_split]);
        cursor = best_split;
    }

    chunks
}

pub(crate) fn resolve_omni_keyterms(stored: &[String], hotwords_csv: &str) -> Vec<String> {
    if !stored.is_empty() {
        return stored.to_vec();
    }
    let raw_terms: Vec<String> = hotwords_csv
        .split([',', '，'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    crate::qwen3_asr_server::normalize_keyterms_for_omni(&raw_terms)
}

pub struct StreamingAsrEngine {
    online_draft: Option<OnlineRecognizer>,
    offline_precise: Option<OfflineRecognizer>,
    qwen3_omni: Option<crate::qwen3_asr_server::SglangOmniAsrClient>,
    qwen3_gguf: Option<crate::qwen3_asr_server::Qwen3GgufBackend>,
    offline_is_qwen3: bool,
    vad_path: Option<String>,
    omni_keyterms: std::sync::RwLock<Vec<String>>,
    pub language: String,
    pub engine_mode: AsrEngineMode,
    pub omni_base_url: String,
    pub omni_model: String,
    #[allow(dead_code)]
    pub engine_label: String,
}

impl StreamingAsrEngine {
    pub fn has_offline_precise(&self) -> bool {
        self.qwen3_omni.is_some() || self.qwen3_gguf.is_some() || self.offline_precise.is_some()
    }

    pub fn set_omni_keyterms(&self, hotwords: &[String]) {
        let normalized = crate::qwen3_asr_server::normalize_keyterms_for_omni(hotwords);
        if let Ok(mut guard) = self.omni_keyterms.write() {
            *guard = normalized;
        }
    }
    #[allow(dead_code)]
    pub fn load(raw_dir: &str, language: &str) -> Result<Self, String> {
        Self::load_for_mode(raw_dir, language, AsrEngineMode::SenseVoice, "")
    }

    pub fn load_for_mode(
        raw_dir: &str,
        language: &str,
        mode: AsrEngineMode,
        default_hotwords_csv: &str,
    ) -> Result<Self, String> {
        Self::load_for_mode_with_omni(raw_dir, language, mode, default_hotwords_csv, "", "")
    }

    pub fn load_for_mode_with_omni(
        raw_dir: &str,
        language: &str,
        mode: AsrEngineMode,
        default_hotwords_csv: &str,
        omni_base_url: &str,
        omni_model: &str,
    ) -> Result<Self, String> {
        let dir = resolve_workspace_or_exe_path(raw_dir);
        let norm_lang = normalize_asr_language(language).to_string();
        let trimmed_omni_url = omni_base_url.trim().to_string();
        let trimmed_omni_model = omni_model.trim().to_string();
        let (pf_threads, sv_threads) = optimal_asr_threads();
        let providers = preferred_asr_providers();

        let mut pf_provider_used = "cpu";
        let online_draft = if let Some((encoder, decoder, tokens)) = resolve_paraformer_files(&dir) {
            let mut created = None;
            for &prov in &providers {
                let mut cfg = OnlineRecognizerConfig::default();
                cfg.model_config.paraformer.encoder = Some(encoder.to_string_lossy().into_owned());
                cfg.model_config.paraformer.decoder = Some(decoder.to_string_lossy().into_owned());
                cfg.model_config.tokens = Some(tokens.to_string_lossy().into_owned());
                cfg.model_config.num_threads = if prov == "cpu" { pf_threads } else { 2 };
                cfg.model_config.provider = Some(prov.to_string());
                cfg.decoding_method = Some("greedy_search".to_string());
                cfg.enable_endpoint = true;
                cfg.rule1_min_trailing_silence = 2.4;
                cfg.rule2_min_trailing_silence = 1.2;
                cfg.rule3_min_utterance_length = 25.0;
                if let Some(rec) = OnlineRecognizer::create(&cfg) {
                    pf_provider_used = prov;
                    created = Some(rec);
                    break;
                }
            }
            created
        } else {
            None
        };

        let mut vad_path = if dir.join("silero_vad.onnx").is_file() {
            Some(dir.join("silero_vad.onnx").to_string_lossy().into_owned())
        } else {
            None
        };

        let mut offline_provider_used = "cpu";
        let mut offline_is_qwen3 = false;
        let mut loaded_qwen3_variant: Option<&'static str> = None;

        let qwen3_variant = match mode {
            AsrEngineMode::Qwen3Asr06B => Some("0.6b"),
            AsrEngineMode::Qwen3Asr17B => Some("1.7b"),
            AsrEngineMode::SenseVoice | AsrEngineMode::WhisperTurbo => None,
        };

        let mut qwen3_omni: Option<crate::qwen3_asr_server::SglangOmniAsrClient> = None;
        let mut qwen3_gguf: Option<crate::qwen3_asr_server::Qwen3GgufBackend> = None;
        let mut offline_precise = None;

        // Priority 1: explicitly configured reachable sglang-omni endpoint.
        if !trimmed_omni_url.is_empty() {
            match crate::qwen3_asr_server::SglangOmniAsrClient::connect_remote(
                &trimmed_omni_url,
                &trimmed_omni_model,
            ) {
                Ok(client) => {
                    offline_is_qwen3 = true;
                    loaded_qwen3_variant = qwen3_variant;
                    qwen3_omni = Some(client);
                }
                Err(err) => {
                    eprintln!("[asr] sglang-omni endpoint unavailable ({trimmed_omni_url}): {err}");
                }
            }
        }

        // Priority 2: local sglang-omni-mlx sidecar (with optional DFlash draft dir).
        if qwen3_omni.is_none() {
            if let Some(variant) = qwen3_variant {
                if let Ok(client) =
                    crate::qwen3_asr_server::SglangOmniAsrClient::try_spawn_mlx(&dir, variant)
                {
                    offline_is_qwen3 = true;
                    loaded_qwen3_variant = Some(variant);
                    qwen3_omni = Some(client);
                }
            }
        }

        // Priority 3: local Qwen3-ASR GGUF llama-server (with optional DFlash -md).
        // Priority 4: existing ONNX Qwen3-ASR fallback.
        if qwen3_omni.is_none() {
            if let Some(variant) = qwen3_variant {
                match crate::qwen3_asr_server::Qwen3GgufBackend::try_spawn(&dir, variant) {
                    Ok(backend) => {
                        offline_is_qwen3 = true;
                        loaded_qwen3_variant = Some(variant);
                        qwen3_gguf = Some(backend);
                    }
                    Err(_) => {
                        if let Some(qpaths) = resolve_qwen3_asr_files(&dir, variant) {
                            let clean_hw = default_hotwords_csv.replace('\0', "");
                            let qwen3_providers: Vec<&'static str> =
                                if cfg!(any(target_os = "windows", target_os = "macos")) {
                                    vec!["cpu"]
                                } else {
                                    providers.clone()
                                };
                            for &prov in &qwen3_providers {
                                let mut cfg = OfflineRecognizerConfig::default();
                                cfg.model_config.qwen3_asr = OfflineQwen3ASRModelConfig {
                                    conv_frontend: Some(
                                        qpaths.conv_frontend.to_string_lossy().into_owned(),
                                    ),
                                    encoder: Some(qpaths.encoder.to_string_lossy().into_owned()),
                                    decoder: Some(qpaths.decoder.to_string_lossy().into_owned()),
                                    tokenizer: Some(
                                        qpaths.tokenizer_dir.to_string_lossy().into_owned(),
                                    ),
                                    max_total_len: qpaths.max_total_len,
                                    max_new_tokens: qpaths.max_new_tokens,
                                    temperature: 1e-6,
                                    top_p: 0.8,
                                    seed: 42,
                                    hotwords: (!clean_hw.is_empty()).then(|| clean_hw.clone()),
                                };
                                cfg.model_config.tokens = None;
                                cfg.model_config.num_threads =
                                    if prov == "cpu" { sv_threads } else { 2 };
                                cfg.model_config.provider = Some(prov.to_string());
                                cfg.decoding_method = Some("greedy_search".to_string());
                                if let Some(rec) = OfflineRecognizer::create(&cfg) {
                                    offline_provider_used = prov;
                                    offline_is_qwen3 = true;
                                    loaded_qwen3_variant = Some(variant);
                                    offline_precise = Some(rec);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }

        if qwen3_omni.is_none() && qwen3_gguf.is_none() && offline_precise.is_none() {
            if let Some((model, tokens, vad_opt)) = resolve_sense_voice_files(&dir) {
                if vad_path.is_none() {
                    vad_path = vad_opt.map(|p| p.to_string_lossy().into_owned());
                }
                for &prov in &providers {
                    let mut cfg = OfflineRecognizerConfig::default();
                    cfg.model_config.sense_voice = OfflineSenseVoiceModelConfig {
                        model: Some(model.to_string_lossy().into_owned()),
                        language: Some(norm_lang.clone()),
                        use_itn: true,
                    };
                    cfg.model_config.tokens = Some(tokens.to_string_lossy().into_owned());
                    cfg.model_config.num_threads = if prov == "cpu" { sv_threads } else { 2 };
                    cfg.model_config.provider = Some(prov.to_string());
                    cfg.decoding_method = Some("greedy_search".to_string());
                    if let Some(rec) = OfflineRecognizer::create(&cfg) {
                        offline_provider_used = prov;
                        offline_precise = Some(rec);
                        break;
                    }
                }
            }
        }

        if online_draft.is_none()
            && qwen3_omni.is_none()
            && qwen3_gguf.is_none()
            && offline_precise.is_none()
        {
            return Err(format!(
                "在目录 {} 中未找到可用的 Paraformer、SenseVoice 或 Qwen3-ASR 模型文件",
                dir.display()
            ));
        }

        let accel_tag = if let Some(ref omni) = qwen3_omni {
            omni.accel_label.clone()
        } else if let Some(ref g) = qwen3_gguf {
            g.accel_label.clone()
        } else {
            match (offline_provider_used, pf_provider_used) {
                ("directml", _) | (_, "directml") => "DirectML GPU".to_string(),
                ("coreml", _) | (_, "coreml") => "CoreML".to_string(),
                _ => format!("CPU {sv_threads}T"),
            }
        };

        let offline_name = match (
            qwen3_omni.is_some(),
            qwen3_gguf.is_some(),
            loaded_qwen3_variant,
        ) {
            (true, _, Some("1.7b")) => "Qwen3-ASR 1.7B",
            (true, _, Some("0.6b")) => "Qwen3-ASR 0.6B",
            (true, _, None) => "Qwen3-ASR",
            (false, true, Some("1.7b")) => "Qwen3-ASR 1.7B GGUF",
            (false, true, Some("0.6b")) => "Qwen3-ASR 0.6B GGUF",
            (false, false, Some("1.7b")) => "Qwen3-ASR 1.7B INT8",
            (false, false, Some("0.6b")) => "Qwen3-ASR 0.6B INT8",
            _ => "SenseVoice-Small",
        };

        let has_any_offline =
            qwen3_omni.is_some() || qwen3_gguf.is_some() || offline_precise.is_some();
        let engine_label = match (&online_draft, has_any_offline) {
            (Some(_), true) => {
                format!("2-Pass 流水线双引擎（Paraformer + {offline_name} · {accel_tag}）")
            }
            (None, true) => format!("{offline_name}（{accel_tag}）"),
            (Some(_), false) => format!("Streaming Paraformer（流式 · {accel_tag}）"),
            (None, false) => unreachable!(),
        };

        let initial_omni_keyterms = resolve_omni_keyterms(&[], default_hotwords_csv);

        Ok(Self {
            online_draft,
            offline_precise,
            qwen3_omni,
            qwen3_gguf,
            offline_is_qwen3,
            vad_path,
            omni_keyterms: std::sync::RwLock::new(initial_omni_keyterms),
            language: norm_lang,
            engine_mode: mode,
            omni_base_url: trimmed_omni_url,
            omni_model: trimmed_omni_model,
            engine_label,
        })
    }

    pub fn vad_model_path(&self) -> Option<&str> {
        self.vad_path.as_deref()
    }

    pub fn transcribe_segment_16k(&self, samples_16k: &[f32]) -> String {
        if samples_16k.len() < 1600 {
            return String::new();
        }
        let peak = samples_16k
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0.0_f32, f32::max);
        if peak <= 0.006 {
            return String::new();
        }

        if self.has_offline_precise() {
            if samples_16k.len() <= SENSE_VOICE_DIRECT_MAX_SAMPLES {
                return self.decode_precise_segment("", samples_16k).unwrap_or_default();
            }
            if let Some(vad_path) = &self.vad_path {
                if let Some(text) = decode_long_via_vad(self, "", vad_path, samples_16k) {
                    return text;
                }
            }
            if let Some(text) = self.decode_precise_segment("", samples_16k) {
                return text;
            }
        }

        if let Some(recognizer) = &self.online_draft {
            return decode_online_buffer(recognizer, samples_16k).unwrap_or_default();
        }

        String::new()
    }

    pub(crate) fn decode_precise_segment(&self, hotwords_csv: &str, samples: &[f32]) -> Option<String> {
        if samples.len() < 1600 {
            return None;
        }
        let peak = samples
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0.0_f32, f32::max);
        if peak <= 0.006 {
            return None;
        }

        let max_chunk = if self.qwen3_omni.is_some() || self.qwen3_gguf.is_some() {
            SAMPLE_RATE_HZ as usize * 24
        } else if self.offline_is_qwen3 {
            SAMPLE_RATE_HZ as usize * 12
        } else {
            SAMPLE_RATE_HZ as usize * 20
        };
        let lang_opt = qwen3_language_option(&self.language);
        let omni_keyterms: Vec<String> = if self.qwen3_omni.is_some() {
            let stored = self
                .omni_keyterms
                .read()
                .map(|g| g.clone())
                .unwrap_or_default();
            resolve_omni_keyterms(&stored, hotwords_csv)
        } else {
            Vec::new()
        };
        let mut parts = Vec::new();

        for sub in split_audio_at_energy_valleys(samples, max_chunk) {
            let prepped = prepare_offline_audio(sub);
            let precise = if let Some(ref omni) = self.qwen3_omni {
                omni.transcribe_16k(&prepped, lang_opt, &omni_keyterms)
                    .ok()
                    .filter(|t| !t.trim().is_empty())
            } else if let Some(ref gguf) = self.qwen3_gguf {
                gguf.transcribe_16k(&prepped, lang_opt)
                    .ok()
                    .filter(|t| !t.trim().is_empty())
            } else {
                self.offline_precise.as_ref().and_then(|recognizer| {
                    decode_offline_precise(recognizer, self.offline_is_qwen3, lang_opt, hotwords_csv, &prepped)
                })
            };
            if let Some(text) = precise {
                parts.push(text);
                continue;
            }
            if has_audible_speech(sub, 4_800) {
                if let Some(ref pf) = self.online_draft {
                    if let Some(pf_text) = decode_online_buffer(pf, sub) {
                        if !crate::llm::is_pure_filler(&pf_text) {
                            parts.push(pf_text);
                        }
                    }
                }
            }
        }

        join_sentences(&parts)
    }

    pub(crate) fn offline_speech_max_duration_secs(&self) -> f32 {
        if self.qwen3_omni.is_some() || self.qwen3_gguf.is_some() {
            20.0
        } else if self.offline_is_qwen3 {
            12.0
        } else {
            14.0
        }
    }

    #[allow(dead_code)]
    pub fn create_quick_session(self: &Arc<Self>) -> QuickTwoPassSession {
        self.create_quick_session_with_whisper(None)
    }

    #[allow(dead_code)]
    pub fn create_quick_session_with_whisper(
        self: &Arc<Self>,
        whisper_cfg: Option<WhisperPass2Config>,
    ) -> QuickTwoPassSession {
        self.create_quick_session_with_options(whisper_cfg, String::new())
    }

    pub fn create_quick_session_with_options(
        self: &Arc<Self>,
        whisper_cfg: Option<WhisperPass2Config>,
        hotwords_csv: String,
    ) -> QuickTwoPassSession {
        self.create_quick_session_with_live_callback(whisper_cfg, hotwords_csv, None)
    }

    pub fn create_quick_session_with_live_callback(
        self: &Arc<Self>,
        whisper_cfg: Option<WhisperPass2Config>,
        hotwords_csv: String,
        live_seg_tx: Option<tokio::sync::mpsc::UnboundedSender<(usize, String)>>,
    ) -> QuickTwoPassSession {
        let stream = self.online_draft.as_ref().map(|r| r.create_stream());
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let (vad, pipelined_tx, pipelined_worker) =
            if whisper_cfg.is_none() && self.has_offline_precise() {
                if let Some(ref vp) = self.vad_path {
                    let mut vad_cfg = VadModelConfig::default();
                    vad_cfg.silero_vad = SileroVadModelConfig {
                        model: Some(vp.clone()),
                        threshold: 0.30,
                        min_silence_duration: 0.48,
                        min_speech_duration: 0.15,
                        window_size: VAD_WINDOW_SAMPLES as i32,
                        max_speech_duration: self.offline_speech_max_duration_secs(),
                    };
                    vad_cfg.sample_rate = SAMPLE_RATE_HZ;
                    vad_cfg.num_threads = 1;
                    vad_cfg.provider = Some("cpu".to_string());

                    if let Some(detector) = VoiceActivityDetector::create(&vad_cfg, 120.0) {
                        let (tx, rx) = std::sync::mpsc::channel::<Vec<f32>>();
                        let engine_bg = Arc::clone(self);
                        let hw_for_bg = hotwords_csv.clone();
                        let cancel_bg = Arc::clone(&cancel_flag);
                        let worker = std::thread::spawn(move || {
                            let mut parts = Vec::new();
                            if engine_bg.has_offline_precise() {
                                while let Ok(seg) = rx.recv() {
                                    if cancel_bg.load(Ordering::Acquire) {
                                        break;
                                    }
                                    if let Some(text) =
                                        engine_bg.decode_precise_segment(&hw_for_bg, &seg)
                                    {
                                        if cancel_bg.load(Ordering::Acquire) {
                                            break;
                                        }
                                        let idx = parts.len();
                                        parts.push(text.clone());
                                        if let Some(ref tx_live) = live_seg_tx {
                                            let _ = tx_live.send((idx, text));
                                        }
                                    }
                                }
                            }
                            parts
                        });
                        (Some(Mutex::new(detector)), Some(tx), Some(worker))
                    } else {
                        (None, None, None)
                    }
                } else {
                    (None, None, None)
                }
            } else {
                (None, None, None)
            };

        QuickTwoPassSession {
            engine: Arc::clone(self),
            stream,
            committed_drafts: Vec::new(),
            pcm_buf: Vec::with_capacity(SAMPLE_RATE_HZ as usize * 8),
            vad,
            pending_vad: Vec::with_capacity(VAD_WINDOW_SAMPLES * 2),
            vad_covered_start_samples: None,
            vad_covered_end_samples: 0,
            pipelined_tx,
            pipelined_worker,
            pipelined_segments_sent: 0,
            cancel_flag,
            whisper_cfg,
            hotwords_csv,
        }
    }

    #[allow(dead_code)]
    pub fn create_continuous_session(self: &Arc<Self>) -> ContinuousQuickSession {
        self.create_continuous_session_with_options(None, String::new())
    }

    #[allow(dead_code)]
    pub fn create_continuous_session_with_whisper(
        self: &Arc<Self>,
        whisper_cfg: Option<WhisperPass2Config>,
    ) -> ContinuousQuickSession {
        self.create_continuous_session_with_options(whisper_cfg, String::new())
    }

    pub fn create_continuous_session_with_options(
        self: &Arc<Self>,
        whisper_cfg: Option<WhisperPass2Config>,
        hotwords_csv: String,
    ) -> ContinuousQuickSession {
        let stream = self.online_draft.as_ref().map(|r| r.create_stream());
        let vad = if self.has_offline_precise() || whisper_cfg.is_some() {
            self.vad_path.as_ref().and_then(|vp| {
                let mut vad_cfg = VadModelConfig::default();
                vad_cfg.silero_vad = SileroVadModelConfig {
                    model: Some(vp.clone()),
                    threshold: 0.30,
                    min_silence_duration: 0.70,
                    min_speech_duration: 0.15,
                    window_size: VAD_WINDOW_SAMPLES as i32,
                    max_speech_duration: self.offline_speech_max_duration_secs(),
                };
                vad_cfg.sample_rate = SAMPLE_RATE_HZ;
                vad_cfg.num_threads = 1;
                vad_cfg.provider = Some("cpu".to_string());
                VoiceActivityDetector::create(&vad_cfg, 120.0).map(Mutex::new)
            })
        } else {
            None
        };

        ContinuousQuickSession {
            engine: Arc::clone(self),
            stream,
            vad,
            pending_vad: Vec::with_capacity(VAD_WINDOW_SAMPLES * 2),
            current_seg_fallback: Vec::with_capacity(SAMPLE_RATE_HZ as usize * 8),
            pending_online_drafts: Vec::new(),
            whisper_cfg,
            hotwords_csv,
        }
    }

    pub fn create_review_session(self: &Arc<Self>) -> ReviewSession {
        if self.has_offline_precise() {
            if let Some(ref vad_path) = self.vad_path {
                let mut vad_cfg = VadModelConfig::default();
                vad_cfg.silero_vad = SileroVadModelConfig {
                    model: Some(vad_path.clone()),
                    threshold: 0.30,
                    min_silence_duration: 0.55,
                    min_speech_duration: 0.18,
                    window_size: VAD_WINDOW_SAMPLES as i32,
                    max_speech_duration: self.offline_speech_max_duration_secs(),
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

    pub fn create_live_preview_session(self: &Arc<Self>) -> Option<LivePreviewSession> {
        let recognizer = self.online_draft.as_ref()?;
        let stream = recognizer.create_stream();
        Some(LivePreviewSession {
            engine: Arc::clone(self),
            stream,
            recent_tail: String::new(),
            samples_since_reset: 0,
        })
    }
}

pub struct LivePreviewSession {
    engine: Arc<StreamingAsrEngine>,
    stream: OnlineStream,
    recent_tail: String,
    samples_since_reset: usize,
}

impl LivePreviewSession {
    /// Feed 16kHz audio chunks during meeting recording and return a concise rolling preview string.
    pub fn accept_samples(&mut self, samples_16k: &[f32]) -> Option<String> {
        let recognizer = self.engine.online_draft.as_ref()?;
        if !samples_16k.is_empty() {
            self.stream.accept_waveform(SAMPLE_RATE_HZ, samples_16k);
            drain_online_decode(recognizer, &self.stream);
            self.samples_since_reset = self.samples_since_reset.saturating_add(samples_16k.len());
        }

        let current = recognizer
            .get_result(&self.stream)
            .map(|r| r.text.trim().to_string())
            .unwrap_or_default();

        if recognizer.is_endpoint(&self.stream) || self.samples_since_reset >= 320_000 {
            recognizer.reset(&self.stream);
            self.samples_since_reset = 0;
            if !current.is_empty() {
                self.recent_tail = current;
            }
        } else if !current.is_empty() {
            let combined = if self.recent_tail.is_empty() {
                current
            } else if current.starts_with(&self.recent_tail) {
                current
            } else {
                format!("{} {}", self.recent_tail, current)
            };
            let trimmed = combined.trim().to_string();
            let count = trimmed.chars().count();
            let clipped = if count > 28 {
                let tail: String = trimmed.chars().skip(count - 28).collect();
                format!("…{tail}")
            } else {
                trimmed
            };
            return Some(clipped);
        }

        if self.recent_tail.is_empty() {
            None
        } else {
            let count = self.recent_tail.chars().count();
            let clipped = if count > 28 {
                let tail: String = self.recent_tail.chars().skip(count - 28).collect();
                format!("…{tail}")
            } else {
                self.recent_tail.clone()
            };
            Some(clipped)
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct QuickPass2Finish {
    pub full_text: String,
    pub segments: Vec<String>,
    pub from_pipelined_vad: bool,
}

pub struct QuickTwoPassSession {
    engine: Arc<StreamingAsrEngine>,
    stream: Option<OnlineStream>,
    committed_drafts: Vec<String>,
    pcm_buf: Vec<f32>,
    vad: Option<Mutex<VoiceActivityDetector>>,
    pending_vad: Vec<f32>,
    vad_covered_start_samples: Option<usize>,
    vad_covered_end_samples: usize,
    pipelined_tx: Option<std::sync::mpsc::Sender<Vec<f32>>>,
    pipelined_worker: Option<std::thread::JoinHandle<Vec<String>>>,
    pipelined_segments_sent: usize,
    cancel_flag: Arc<AtomicBool>,
    whisper_cfg: Option<WhisperPass2Config>,
    hotwords_csv: String,
}

const VAD_SEGMENT_PAD_SAMPLES: usize = 3_520; // 220ms margin before & after Silero VAD boundaries

fn extract_padded_vad_slice(
    pcm: &[f32],
    seg_start: usize,
    seg_samples: &[f32],
    first_start: &mut Option<usize>,
    covered_end: &mut usize,
) -> Vec<f32> {
    let seg_end = seg_start.saturating_add(seg_samples.len());
    if seg_end <= pcm.len() {
        let pad_start = seg_start
            .saturating_sub(VAD_SEGMENT_PAD_SAMPLES)
            .max(*covered_end);
        let pad_end = seg_end.saturating_add(VAD_SEGMENT_PAD_SAMPLES).min(pcm.len());
        if pad_end > pad_start {
            *first_start = Some(first_start.map_or(pad_start, |prev| prev.min(pad_start)));
            *covered_end = (*covered_end).max(pad_end);
            return pcm[pad_start..pad_end].to_vec();
        }
        *first_start = Some(first_start.map_or(seg_start, |prev| prev.min(seg_start)));
        *covered_end = (*covered_end).max(seg_end.min(pcm.len()));
    } else {
        *covered_end = (*covered_end).max(seg_end.min(pcm.len()));
    }
    seg_samples.to_vec()
}

fn prepare_offline_audio(samples: &[f32]) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mut peak = 0.0_f32;
    let mut sq_sum = 0.0_f64;
    for &s in samples {
        let a = s.abs();
        if a > peak {
            peak = a;
        }
        let d = s as f64;
        sq_sum += d * d;
    }
    let rms = (sq_sum / samples.len() as f64).sqrt() as f32;
    let gain = if peak > 0.014 && peak < 0.14 && rms >= 0.0032 {
        (0.24 / peak).min(0.065 / rms.max(1e-4)).clamp(1.0, 4.2)
    } else {
        1.0
    };

    const SILENCE_PAD: usize = 2_560; // 160ms silence padding head & tail
    let mut padded = Vec::with_capacity(samples.len() + SILENCE_PAD * 2);
    padded.resize(SILENCE_PAD, 0.0);
    if (gain - 1.0).abs() < 1e-3 {
        padded.extend_from_slice(samples);
    } else {
        for &s in samples {
            padded.push((s * gain).clamp(-0.95, 0.95));
        }
    }
    padded.resize(padded.len() + SILENCE_PAD, 0.0);
    padded
}

impl Drop for QuickTwoPassSession {
    fn drop(&mut self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        self.pipelined_tx.take();
    }
}

fn is_pass2_truncated(pass1_full_text: &str, pass2_text: &str) -> bool {
    let pass1_units = crate::domain::count_content_units(pass1_full_text);
    let pass2_units = crate::domain::count_content_units(pass2_text);
    if pass1_units >= 10 && pass2_units == 0 {
        return true;
    }
    if pass1_units >= 16
        && pass1_units.saturating_sub(pass2_units) >= 8
        && pass2_units.saturating_mul(100) < pass1_units.saturating_mul(62)
    {
        return true;
    }
    pass1_units >= 36 && crate::domain::is_dictation_output_truncated(pass1_full_text, pass2_text)
}

impl QuickTwoPassSession {
    pub fn cancel(&mut self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
        self.pipelined_tx.take();
    }
    /// Feed 16kHz audio during key-hold, returning Pass-1 live draft while pipelining
    /// completed VAD segments to SenseVoice / Qwen3-ASR in the background.
    pub fn accept_samples(&mut self, samples_16k: &[f32]) -> String {
        if !samples_16k.is_empty() && self.pcm_buf.len() < QUICK_MAX_BUFFER_SAMPLES {
            let remaining = QUICK_MAX_BUFFER_SAMPLES - self.pcm_buf.len();
            let take = samples_16k.len().min(remaining);
            self.pcm_buf.extend_from_slice(&samples_16k[..take]);
        }

        if !samples_16k.is_empty() {
            if let (Some(vad_mutex), Some(tx)) = (&self.vad, &self.pipelined_tx) {
                self.pending_vad.extend_from_slice(samples_16k);
                if let Ok(vad_guard) = vad_mutex.lock() {
                    while self.pending_vad.len() >= VAD_WINDOW_SAMPLES {
                        let window: Vec<f32> = self.pending_vad.drain(..VAD_WINDOW_SAMPLES).collect();
                        vad_guard.accept_waveform(&window);
                        while !vad_guard.is_empty() {
                            if let Some(seg) = vad_guard.front() {
                                let seg_start = seg.start().max(0) as usize;
                                let chunk_vec = extract_padded_vad_slice(
                                    &self.pcm_buf,
                                    seg_start,
                                    seg.samples(),
                                    &mut self.vad_covered_start_samples,
                                    &mut self.vad_covered_end_samples,
                                );
                                if tx.send(chunk_vec).is_ok() {
                                    self.pipelined_segments_sent += 1;
                                }
                            }
                            vad_guard.pop();
                        }
                    }
                }
            }
        }

        if let (Some(recognizer), Some(stream)) = (&self.engine.online_draft, &self.stream) {
            if !samples_16k.is_empty() {
                stream.accept_waveform(SAMPLE_RATE_HZ, samples_16k);
                drain_online_decode(recognizer, stream);
            }

            let current = recognizer
                .get_result(stream)
                .map(|r| crate::domain::sanitize_asr_raw_output(&r.text))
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

    fn flush_pass1_full_text(&mut self) -> String {
        if let (Some(recognizer), Some(stream)) = (&self.engine.online_draft, &self.stream) {
            let tail_silence = vec![0.0_f32; 6400];
            stream.accept_waveform(SAMPLE_RATE_HZ, &tail_silence);
            stream.input_finished();
            drain_online_decode(recognizer, stream);
            let current = recognizer
                .get_result(stream)
                .map(|r| crate::domain::sanitize_asr_raw_output(&r.text))
                .unwrap_or_default();
            return crate::domain::sanitize_asr_raw_output(&join_draft_parts(
                &self.committed_drafts,
                &current,
            ));
        }
        crate::domain::sanitize_asr_raw_output(&self.committed_drafts.join(""))
    }

    /// On key release, flush remaining tail audio, join pipelined Pass-2 results, and align
    /// against complete flushed Pass-1 draft so tail sentences are never dropped.
    #[allow(dead_code)]
    pub fn finish_pass2(&mut self) -> String {
        self.finish_pass2_with_segments().full_text
    }

    pub fn finish_pass2_with_segments(&mut self) -> QuickPass2Finish {
        if self.cancel_flag.load(Ordering::Acquire) {
            self.vad.take();
            self.pipelined_tx.take();
            if let Some(worker) = self.pipelined_worker.take() {
                let _ = worker.join();
            }
            return QuickPass2Finish::default();
        }

        let pass1_full_text = self.flush_pass1_full_text();
        let has_pass1 = self.engine.online_draft.is_some();
        let mut fallback_truncated_pass2: Option<String> = None;

        if let Some(ref wcfg) = self.whisper_cfg {
            if let Some(text) =
                decode_via_whisper(wcfg, self.engine.vad_path.as_deref(), &self.pcm_buf)
            {
                let clean = crate::domain::sanitize_asr_raw_output(&text);
                if !clean.is_empty() {
                    if !has_pass1 || !is_pass2_truncated(&pass1_full_text, &clean) {
                        return QuickPass2Finish {
                            full_text: clean,
                            segments: Vec::new(),
                            from_pipelined_vad: false,
                        };
                    }
                    fallback_truncated_pass2 = Some(clean);
                }
            }
        }

        if let (Some(vad_mutex), Some(tx)) = (self.vad.take(), self.pipelined_tx.take()) {
            if let Ok(vad_guard) = vad_mutex.lock() {
                if !self.pending_vad.is_empty() {
                    while self.pending_vad.len() >= VAD_WINDOW_SAMPLES {
                        let window: Vec<f32> = self.pending_vad.drain(..VAD_WINDOW_SAMPLES).collect();
                        vad_guard.accept_waveform(&window);
                    }
                    if !self.pending_vad.is_empty() {
                        self.pending_vad.resize(VAD_WINDOW_SAMPLES, 0.0);
                        vad_guard.accept_waveform(&self.pending_vad);
                        self.pending_vad.clear();
                    }
                }
                vad_guard.flush();
                while !vad_guard.is_empty() {
                    if let Some(seg) = vad_guard.front() {
                        let seg_start = seg.start().max(0) as usize;
                        let chunk_vec = extract_padded_vad_slice(
                            &self.pcm_buf,
                            seg_start,
                            seg.samples(),
                            &mut self.vad_covered_start_samples,
                            &mut self.vad_covered_end_samples,
                        );
                        if tx.send(chunk_vec).is_ok() {
                            self.pipelined_segments_sent += 1;
                        }
                    }
                    vad_guard.pop();
                }
            }

            // If VAD dropped soft speech right before key release, queue the uncovered audio tail too.
            let tail_start = self.vad_covered_end_samples.min(self.pcm_buf.len());
            if self.pcm_buf.len().saturating_sub(tail_start) >= 2_400 {
                let tail_slice = &self.pcm_buf[tail_start..];
                if has_sustained_missed_speech(tail_slice, &self.pcm_buf)
                    && tx.send(tail_slice.to_vec()).is_ok()
                {
                    self.pipelined_segments_sent += 1;
                }
            }
            drop(tx);

            let uncovered_head_end = self.vad_covered_start_samples.unwrap_or(0).min(self.pcm_buf.len());
            let head_has_audible =
                has_sustained_missed_speech(&self.pcm_buf[..uncovered_head_end], &self.pcm_buf);
            let prefer_full_short_decode =
                head_has_audible && self.pcm_buf.len() <= SAMPLE_RATE_HZ as usize * 12;

            if let Some(worker) = self.pipelined_worker.take() {
                if let Ok(mut parts) = worker.join() {
                    if !prefer_full_short_decode {
                        if head_has_audible {
                            let head_end = (uncovered_head_end + 1_600).min(self.pcm_buf.len());
                            if let Some(head_text) = self
                                .engine
                                .decode_precise_segment(&self.hotwords_csv, &self.pcm_buf[..head_end])
                            {
                                parts.insert(0, head_text);
                            }
                        }
                        if let Some(text) = join_sentences(&parts) {
                            if !has_pass1 || !is_pass2_truncated(&pass1_full_text, &text) {
                                return QuickPass2Finish {
                                    full_text: text,
                                    segments: parts,
                                    from_pipelined_vad: true,
                                };
                            }
                            fallback_truncated_pass2 = Some(text);
                        }
                    }
                }
            }
        } else {
            self.pipelined_tx.take();
            if let Some(worker) = self.pipelined_worker.take() {
                let _ = worker.join();
            }
        }

        if self.engine.has_offline_precise() && self.pcm_buf.len() >= 2400 {
            let peak = self
                .pcm_buf
                .iter()
                .copied()
                .map(f32::abs)
                .fold(0.0_f32, f32::max);
            if peak > 0.008 {
                let pass2_opt = if self.pcm_buf.len() <= SENSE_VOICE_DIRECT_MAX_SAMPLES {
                    self.engine
                        .decode_precise_segment(&self.hotwords_csv, &self.pcm_buf)
                } else if let Some(vad_path) = &self.engine.vad_path {
                    decode_long_via_vad(&self.engine, &self.hotwords_csv, vad_path, &self.pcm_buf)
                } else {
                    self.engine
                        .decode_precise_segment(&self.hotwords_csv, &self.pcm_buf)
                };
                if let Some(text) = pass2_opt {
                    if !has_pass1 || !is_pass2_truncated(&pass1_full_text, &text) {
                        return QuickPass2Finish {
                            full_text: text,
                            segments: Vec::new(),
                            from_pipelined_vad: false,
                        };
                    }
                    fallback_truncated_pass2 = Some(text);
                }
            }
        }

        if !pass1_full_text.is_empty() {
            return QuickPass2Finish {
                full_text: pass1_full_text,
                segments: Vec::new(),
                from_pipelined_vad: false,
            };
        }

        QuickPass2Finish {
            full_text: fallback_truncated_pass2.unwrap_or_default(),
            segments: Vec::new(),
            from_pipelined_vad: false,
        }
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
    pending_online_drafts: Vec<String>,
    whisper_cfg: Option<WhisperPass2Config>,
    hotwords_csv: String,
}

impl ContinuousQuickSession {
    fn decode_vad_segment(&self, samples: &[f32]) -> Option<String> {
        if let Some(ref wcfg) = self.whisper_cfg {
            if let Some(text) =
                decode_via_whisper(wcfg, self.engine.vad_path.as_deref(), samples)
            {
                let clean = crate::domain::sanitize_asr_raw_output(&text);
                if !clean.is_empty() {
                    return Some(clean);
                }
            }
        }
        self.engine
            .decode_precise_segment(&self.hotwords_csv, samples)
    }

    pub fn accept_samples(&mut self, samples_16k: &[f32]) -> ContinuousStep {
        let mut committed_segments = Vec::new();
        let mut reset_online_after_vad = false;

        if !samples_16k.is_empty() && self.current_seg_fallback.len() < QUICK_MAX_BUFFER_SAMPLES {
            let remaining = QUICK_MAX_BUFFER_SAMPLES - self.current_seg_fallback.len();
            let take = samples_16k.len().min(remaining);
            self.current_seg_fallback.extend_from_slice(&samples_16k[..take]);
        }

        if let Some(vad_mutex) = &self.vad {
            if !samples_16k.is_empty() {
                self.pending_vad.extend_from_slice(samples_16k);
            }
            let mut segments_to_decode: Vec<Vec<f32>> = Vec::new();
            if let Ok(vad_guard) = vad_mutex.lock() {
                while self.pending_vad.len() >= VAD_WINDOW_SAMPLES {
                    let window: Vec<f32> = self.pending_vad.drain(..VAD_WINDOW_SAMPLES).collect();
                    vad_guard.accept_waveform(&window);
                }
                while !vad_guard.is_empty() {
                    if let Some(seg) = vad_guard.front() {
                        segments_to_decode.push(seg.samples().to_vec());
                    }
                    vad_guard.pop();
                }
            }
            let vad_emitted_segments = !segments_to_decode.is_empty();
            for seg in segments_to_decode {
                if let Some(text) = self.decode_vad_segment(&seg) {
                    committed_segments.push(text);
                    reset_online_after_vad = true;
                }
            }
            if reset_online_after_vad {
                self.current_seg_fallback.clear();
                self.pending_online_drafts.clear();
            } else if vad_emitted_segments && !self.pending_online_drafts.is_empty() {
                let rescued = crate::domain::sanitize_asr_raw_output(
                    &self.pending_online_drafts.join(""),
                );
                if !rescued.is_empty() {
                    committed_segments.push(rescued);
                }
                self.pending_online_drafts.clear();
                self.current_seg_fallback.clear();
                reset_online_after_vad = true;
            }
        }

        let mut live_draft = String::new();
        if let (Some(recognizer), Some(stream)) = (&self.engine.online_draft, &self.stream) {
            if reset_online_after_vad {
                recognizer.reset(stream);
            } else if !samples_16k.is_empty() {
                stream.accept_waveform(SAMPLE_RATE_HZ, samples_16k);
                drain_online_decode(recognizer, stream);
                let current = recognizer
                    .get_result(stream)
                    .map(|r| crate::domain::sanitize_asr_raw_output(&r.text))
                    .unwrap_or_default();

                if recognizer.is_endpoint(stream) {
                    recognizer.reset(stream);
                    if !current.is_empty() {
                        if self.vad.is_none() {
                            committed_segments.push(current);
                        } else {
                            self.pending_online_drafts.push(current);
                        }
                    }
                    live_draft = self.pending_online_drafts.join("");
                } else {
                    live_draft = join_draft_parts(&self.pending_online_drafts, &current);
                }
            }
        }

        ContinuousStep {
            live_draft,
            committed_segments,
        }
    }

    pub fn finish_tail(&mut self) -> Option<String> {
        let online_tail = if let (Some(recognizer), Some(stream)) =
            (&self.engine.online_draft, &self.stream)
        {
            let tail_silence = vec![0.0_f32; 6400];
            stream.accept_waveform(SAMPLE_RATE_HZ, &tail_silence);
            stream.input_finished();
            drain_online_decode(recognizer, stream);
            let current = recognizer
                .get_result(stream)
                .map(|r| crate::domain::sanitize_asr_raw_output(&r.text))
                .unwrap_or_default();
            let joined = crate::domain::sanitize_asr_raw_output(&join_draft_parts(
                &self.pending_online_drafts,
                &current,
            ));
            self.pending_online_drafts.clear();
            (!joined.is_empty()).then_some(joined)
        } else {
            let joined = crate::domain::sanitize_asr_raw_output(&self.pending_online_drafts.join(""));
            self.pending_online_drafts.clear();
            (!joined.is_empty()).then_some(joined)
        };

        if let Some(vad_mutex) = &self.vad {
            let mut segments_to_decode: Vec<Vec<f32>> = Vec::new();
            if let Ok(vad_guard) = vad_mutex.lock() {
                if !self.pending_vad.is_empty() {
                    self.pending_vad.resize(VAD_WINDOW_SAMPLES, 0.0);
                    vad_guard.accept_waveform(&self.pending_vad);
                    self.pending_vad.clear();
                }
                vad_guard.flush();
                while !vad_guard.is_empty() {
                    if let Some(seg) = vad_guard.front() {
                        segments_to_decode.push(seg.samples().to_vec());
                    }
                    vad_guard.pop();
                }
            }

            let mut parts = Vec::new();
            for seg in segments_to_decode {
                if let Some(text) = self.decode_vad_segment(&seg) {
                    parts.push(text);
                }
            }

            if let Some(text) = join_sentences(&parts) {
                if let Some(ref p1) = online_tail {
                    if is_pass2_truncated(p1, &text) {
                        return Some(p1.clone());
                    }
                }
                return Some(text);
            }

            if self.current_seg_fallback.len() >= 2400 {
                let peak = self
                    .current_seg_fallback
                    .iter()
                    .copied()
                    .map(f32::abs)
                    .fold(0.0_f32, f32::max);
                if peak > 0.008 {
                    if let Some(text) = self.decode_vad_segment(&self.current_seg_fallback) {
                        if let Some(ref p1) = online_tail {
                            if is_pass2_truncated(p1, &text) {
                                return Some(p1.clone());
                            }
                        }
                        return Some(text);
                    }
                }
            }
            return online_tail;
        }

        online_tail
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

fn decode_via_whisper(
    wcfg: &WhisperPass2Config,
    vad_path: Option<&str>,
    samples_16k: &[f32],
) -> Option<String> {
    if samples_16k.len() < 2400 {
        return None;
    }
    let peak = samples_16k
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0_f32, f32::max);
    if peak <= 0.008 {
        return None;
    }

    const WHISPER_DIRECT_MAX_SAMPLES: usize = 16_000 * 28;
    if samples_16k.len() <= WHISPER_DIRECT_MAX_SAMPLES {
        return crate::whisper_server::transcribe_samples_sync(
            &wcfg.base_url,
            samples_16k,
            &wcfg.language,
            &wcfg.initial_prompt,
        )
        .ok()
        .filter(|s| !s.is_empty());
    }

    if let Some(vp) = vad_path {
        let mut vad_cfg = VadModelConfig::default();
        vad_cfg.silero_vad = SileroVadModelConfig {
            model: Some(vp.to_string()),
            threshold: 0.45,
            min_silence_duration: 0.55,
            min_speech_duration: 0.20,
            window_size: VAD_WINDOW_SAMPLES as i32,
            max_speech_duration: 25.0,
        };
        vad_cfg.sample_rate = SAMPLE_RATE_HZ;
        vad_cfg.num_threads = 1;
        vad_cfg.provider = Some("cpu".to_string());

        if let Some(vad) = VoiceActivityDetector::create(&vad_cfg, 60.0) {
            let mut parts = Vec::new();
            for chunk in samples_16k.chunks(VAD_WINDOW_SAMPLES) {
                if chunk.len() == VAD_WINDOW_SAMPLES {
                    vad.accept_waveform(chunk);
                } else {
                    let mut padded = chunk.to_vec();
                    padded.resize(VAD_WINDOW_SAMPLES, 0.0);
                    vad.accept_waveform(&padded);
                }
                while !vad.is_empty() {
                    if let Some(seg) = vad.front() {
                        if let Ok(t) = crate::whisper_server::transcribe_samples_sync(
                            &wcfg.base_url,
                            seg.samples(),
                            &wcfg.language,
                            &wcfg.initial_prompt,
                        ) {
                            if !t.is_empty() {
                                parts.push(t);
                            }
                        }
                    }
                    vad.pop();
                }
            }
            vad.flush();
            while !vad.is_empty() {
                if let Some(seg) = vad.front() {
                    if let Ok(t) = crate::whisper_server::transcribe_samples_sync(
                        &wcfg.base_url,
                        seg.samples(),
                        &wcfg.language,
                        &wcfg.initial_prompt,
                    ) {
                        if !t.is_empty() {
                            parts.push(t);
                        }
                    }
                }
                vad.pop();
            }
            if !parts.is_empty() {
                return join_sentences(&parts);
            }
        }
    }

    let mut parts = Vec::new();
    for chunk in samples_16k.chunks(16_000 * 25) {
        if let Ok(t) = crate::whisper_server::transcribe_samples_sync(
            &wcfg.base_url,
            chunk,
            &wcfg.language,
            &wcfg.initial_prompt,
        ) {
            if !t.is_empty() {
                parts.push(t);
            }
        }
    }
    join_sentences(&parts)
}

fn decode_online_buffer(recognizer: &OnlineRecognizer, samples: &[f32]) -> Option<String> {
    if samples.len() < 1600 {
        return None;
    }
    let stream = recognizer.create_stream();
    stream.accept_waveform(SAMPLE_RATE_HZ, samples);
    let tail_silence = vec![0.0_f32; 6400];
    stream.accept_waveform(SAMPLE_RATE_HZ, &tail_silence);
    stream.input_finished();
    drain_online_decode(recognizer, &stream);
    let raw = recognizer
        .get_result(&stream)
        .map(|r| r.text)
        .unwrap_or_default();
    let cleaned = crate::domain::sanitize_asr_raw_output(&raw);
    (!cleaned.is_empty()).then_some(cleaned)
}

fn decode_offline_precise(
    recognizer: &OfflineRecognizer,
    is_qwen3: bool,
    language_opt: Option<&str>,
    hotwords_csv: &str,
    samples: &[f32],
) -> Option<String> {
    if samples.len() < 1600 {
        return None;
    }
    if is_qwen3 {
        let peak = samples
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0.0_f32, f32::max);
        if peak <= 0.006 {
            return None;
        }
    }
    let stream = recognizer.create_stream();
    if is_qwen3 {
        let clean_hw = hotwords_csv.replace('\0', "");
        if !clean_hw.is_empty() {
            stream.set_option("hotwords", &clean_hw);
        }
        if let Some(lang) = language_opt {
            if !lang.is_empty() && !lang.contains('\0') {
                stream.set_option("language", lang);
            }
        }
    }
    stream.accept_waveform(SAMPLE_RATE_HZ, samples);
    recognizer.decode(&stream);
    let raw = stream
        .get_result()
        .map(|r| r.text.trim().to_string())
        .unwrap_or_default();
    let text = crate::domain::sanitize_asr_raw_output(&raw);
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn decode_long_via_vad(
    engine: &StreamingAsrEngine,
    hotwords_csv: &str,
    vad_path: &str,
    samples: &[f32],
) -> Option<String> {
    let mut vad_cfg = VadModelConfig::default();
    vad_cfg.silero_vad = SileroVadModelConfig {
        model: Some(vad_path.to_string()),
        threshold: 0.30,
        min_silence_duration: 0.48,
        min_speech_duration: 0.15,
        window_size: VAD_WINDOW_SAMPLES as i32,
        max_speech_duration: engine.offline_speech_max_duration_secs(),
    };
    vad_cfg.sample_rate = SAMPLE_RATE_HZ;
    vad_cfg.num_threads = 1;
    vad_cfg.provider = Some("cpu".to_string());

    let vad = VoiceActivityDetector::create(&vad_cfg, 120.0)?;
    let mut parts = Vec::new();
    let mut first_start: Option<usize> = None;
    let mut covered_end = 0_usize;
    for chunk in samples.chunks(VAD_WINDOW_SAMPLES) {
        if chunk.len() == VAD_WINDOW_SAMPLES {
            vad.accept_waveform(chunk);
        } else {
            let mut padded = chunk.to_vec();
            padded.resize(VAD_WINDOW_SAMPLES, 0.0);
            vad.accept_waveform(&padded);
        }
        while !vad.is_empty() {
            if let Some(seg) = vad.front() {
                let seg_start = seg.start().max(0) as usize;
                let slice = extract_padded_vad_slice(
                    samples,
                    seg_start,
                    seg.samples(),
                    &mut first_start,
                    &mut covered_end,
                );
                if let Some(text) = engine.decode_precise_segment(hotwords_csv, &slice) {
                    parts.push(text);
                }
            }
            vad.pop();
        }
    }
    vad.flush();

    while !vad.is_empty() {
        if let Some(seg) = vad.front() {
            let seg_start = seg.start().max(0) as usize;
            let slice = extract_padded_vad_slice(
                samples,
                seg_start,
                seg.samples(),
                &mut first_start,
                &mut covered_end,
            );
            if let Some(text) = engine.decode_precise_segment(hotwords_csv, &slice) {
                parts.push(text);
            }
        }
        vad.pop();
    }

    if let Some(fs) = first_start.filter(|&s| s >= 2_400) {
        let head = &samples[..fs.min(samples.len())];
        if has_audible_speech(head, 2_400) {
            let head_end = (fs + 1_600).min(samples.len());
            if let Some(text) = engine.decode_precise_segment(hotwords_csv, &samples[..head_end]) {
                parts.insert(0, text);
            }
        }
    }

    if samples.len().saturating_sub(covered_end) >= 2_400 {
        let tail = &samples[covered_end..];
        if has_audible_speech(tail, 2_400) {
            if let Some(text) = engine.decode_precise_segment(hotwords_csv, tail) {
                parts.push(text);
            }
        }
    }

    join_sentences(&parts)
}

fn join_sentences(parts: &[String]) -> Option<String> {
    let joined = crate::domain::sanitize_asr_raw_output(&parts.join(""));
    let trimmed = joined.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

impl ReviewSession {
    pub fn accept_samples(&mut self, samples_16k: &[f32]) -> StreamingStep {
        match (
            &mut self.inner,
            self.engine.has_offline_precise(),
            &self.engine.online_draft,
        ) {
            (
                ReviewInner::SenseVoice {
                    vad,
                    pending_vad,
                    raw_fallback,
                    any_vad_emitted,
                },
                true,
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
                        if let Some(text) = self.engine.decode_precise_segment("", seg.samples()) {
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
                    drain_online_decode(recognizer, stream);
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
        match (
            &mut self.inner,
            self.engine.has_offline_precise(),
            &self.engine.online_draft,
        ) {
            (
                ReviewInner::SenseVoice {
                    vad,
                    pending_vad,
                    raw_fallback,
                    any_vad_emitted,
                },
                true,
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
                        if let Some(text) = self.engine.decode_precise_segment("", seg.samples()) {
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
                        if let Some(text) = self.engine.decode_precise_segment("", raw_fallback) {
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
                drain_online_decode(recognizer, stream);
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
        assert_eq!(normalize_asr_language("PL"), "pl");
        assert_eq!(normalize_asr_language("ja"), "ja");
        assert_eq!(normalize_asr_language("ko"), "ko");
        assert_eq!(normalize_asr_language("de"), "de");
        assert_eq!(normalize_asr_language("FR"), "fr");
        assert_eq!(normalize_asr_language("unknown"), "auto");
        assert_eq!(qwen3_language_option("pl"), Some("Polish"));
        assert_eq!(qwen3_language_option("de"), Some("German"));
        assert_eq!(qwen3_language_option("fr"), Some("French"));
        assert_eq!(qwen3_language_option("ja"), Some("Japanese"));
        assert_eq!(qwen3_language_option("ko"), Some("Korean"));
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

    #[test]
    fn optimal_asr_threads_and_provider_probe_are_sane() {
        let (pf, sv) = optimal_asr_threads();
        assert!((2..=4).contains(&pf));
        assert!((4..=8).contains(&sv));
        let provs = preferred_asr_providers();
        assert_eq!(provs.last().copied(), Some("cpu"));
    }

    #[test]
    fn build_qwen3_hotwords_csv_strips_aliases_and_caps_length() {
        assert!(build_qwen3_hotwords_csv(&[]).is_empty());
        let csv = build_qwen3_hotwords_csv(&[
            "Claude <= 克劳德, 可劳德".to_string(),
            "ShionType <= 时音".to_string(),
            "自定义热词".to_string(),
        ]);
        assert_eq!(csv, "Claude,ShionType,自定义热词");
        assert!(!csv.contains("ChatGPT"));
        assert!(!csv.contains("<="));

        let many: Vec<String> = (0..40).map(|i| format!("CustomTerm{i}")).collect();
        let capped = build_qwen3_hotwords_csv(&many);
        assert!(capped.chars().count() <= 64);
    }

    #[test]
    fn resolve_omni_keyterms_preserves_up_to_20_items_beyond_csv_cap() {
        let mut raw_hotwords = vec![
            "Claude <= 克劳德".to_string(),
            "claude".to_string(),
            "超长术语ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789".to_string(),
        ];
        for i in 0..25 {
            raw_hotwords.push(format!("OmniKeyterm{i:02}"));
        }

        let csv = build_qwen3_hotwords_csv(&raw_hotwords);
        assert!(csv.chars().count() <= 64);
        assert!(csv.split(',').count() <= 8);

        let stored = crate::qwen3_asr_server::normalize_keyterms_for_omni(&raw_hotwords);
        let resolved = resolve_omni_keyterms(&stored, &csv);
        assert_eq!(resolved.len(), 20);
        let total_chars: usize = resolved.iter().map(|s| s.chars().count()).sum();
        assert!(total_chars > 64);
        assert!(resolved.iter().all(|s| s.chars().count() <= 30));
        assert_eq!(resolved[0], "Claude");
        assert!(!resolved.iter().any(|s| s.contains("<=")));

        // When no stored slice is set, fallback still parses hotwords_csv.
        let fallback = resolve_omni_keyterms(&[], "Alpha,Beta");
        assert_eq!(fallback, vec!["Alpha".to_string(), "Beta".to_string()]);
    }

    #[test]
    fn resolve_qwen3_asr_files_detects_complete_and_rejects_missing_external_data() {
        let base = std::env::temp_dir().join(format!("shion_type_qwen3_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let dir06 = base.join("qwen3-asr-0.6b");
        fs::create_dir_all(dir06.join("tokenizer")).unwrap();
        fs::write(dir06.join("conv_frontend.onnx"), b"a").unwrap();
        fs::write(dir06.join("encoder.int8.onnx"), b"b").unwrap();
        fs::write(dir06.join("decoder.int8.onnx"), b"c").unwrap();
        fs::write(dir06.join("tokenizer").join("vocab.json"), b"{}").unwrap();
        fs::write(dir06.join("tokenizer").join("merges.txt"), b"m").unwrap();
        let r06 = resolve_qwen3_asr_files(&base, "0.6b").unwrap();
        assert_eq!(r06.max_total_len, 1024);
        assert_eq!(r06.max_new_tokens, 448);

        let dir17 = base.join("qwen3-asr-1.7b");
        fs::create_dir_all(dir17.join("tokenizer")).unwrap();
        fs::write(dir17.join("conv_frontend.onnx"), b"a").unwrap();
        fs::write(dir17.join("encoder.int8.onnx"), b"b").unwrap();
        fs::write(dir17.join("decoder.int8.onnx"), b"small_wrapper").unwrap();
        fs::write(dir17.join("tokenizer").join("vocab.json"), b"{}").unwrap();
        fs::write(dir17.join("tokenizer").join("merges.txt"), b"m").unwrap();
        // Missing decoder.int8.onnx.data for external-data 1.7B export -> must return None!
        assert!(resolve_qwen3_asr_files(&base, "1.7b").is_none());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn qwen3_asr_06b_loads_and_decodes_with_hotwords_without_exiting() {
        let mut candidate_dirs: Vec<String> = Vec::new();
        if let Ok(dir) = std::env::var("SHIONTYPE_ASR_MODEL_DIR") {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                candidate_dirs.push(trimmed.to_string());
            }
        }
        candidate_dirs.push("models/asr".to_string());
        let Some(model_dir) = candidate_dirs
            .iter()
            .map(String::as_str)
            .find(|d| {
                let p = resolve_workspace_or_exe_path(d);
                resolve_qwen3_asr_files(&p, "0.6b").is_some()
                    || crate::qwen3_asr_server::resolve_qwen3_asr_gguf_files(&p, "0.6b").is_some()
            })
        else {
            return;
        };

        let hw_csv = build_qwen3_hotwords_csv(&[
            "Claude <= 克劳德".to_string(),
            "ChatGPT".to_string(),
        ]);
        let engine = Arc::new(
            StreamingAsrEngine::load_for_mode(
                model_dir,
                "auto",
                AsrEngineMode::Qwen3Asr06B,
                &hw_csv,
            )
            .expect("load qwen3 0.6b"),
        );
        assert!(
            engine.offline_is_qwen3 && engine.has_offline_precise(),
            "expected Qwen3-ASR 0.6B recognizer to load cleanly from {}",
            model_dir
        );
        println!("loaded qwen3-asr-0.6b: {}", engine.engine_label);

        let wave: Vec<f32> = (0..24_000)
            .map(|i| 0.15_f32 * (2.0 * std::f32::consts::PI * 300.0 * (i as f32) / 16_000.0).sin())
            .collect();

        for cycle in 0..2 {
            let mut session = engine.create_quick_session_with_options(None, hw_csv.clone());
            let _ = session.accept_samples(&wave);
            let _ = session.finish_pass2();
            println!("qwen3-asr-0.6b quick session cycle {} finished", cycle + 1);
        }

        let _ = engine.decode_precise_segment(&hw_csv, &wave);
        println!("qwen3-asr-0.6b direct decode finished without process exit");
    }

    #[test]
    fn split_audio_at_energy_valleys_splits_quiet_pauses_without_losing_samples() {
        let max_chunk = 16_000 * 10;
        let total = 16_000 * 35;
        let mut audio = vec![0.25_f32; total];
        // Carve quiet pause valleys around 8.5s and 18.0s inside [70%, 100%] search windows.
        for s in (16_000 * 8)..(16_000 * 8 + 3200) {
            audio[s] = 0.0;
        }
        for s in (16_000 * 17)..(16_000 * 17 + 3200) {
            audio[s] = 0.0;
        }

        let chunks = split_audio_at_energy_valleys(&audio, max_chunk);
        assert!(chunks.len() >= 3);
        let sum_len: usize = chunks.iter().map(|c| c.len()).sum();
        assert_eq!(sum_len, total);
        for chunk in &chunks[..chunks.len() - 1] {
            assert!(chunk.len() <= max_chunk);
        }
        // First split should land right inside the 8.0s..8.2s silence valley.
        assert!((16_000 * 8..=16_000 * 8 + 3200).contains(&chunks[0].len()));
    }

    #[test]
    fn split_audio_at_energy_valleys_protects_min_tail_s() {
        let max_chunk = 16_000 * 24;
        let total = 16_000 * 25;
        let mut audio = vec![0.25_f32; total];
        // Valley near 23.5s would leave only ~1.5s stub without min_tail_s guard.
        for s in (16_000 * 23 + 8_000)..(16_000 * 23 + 12_000) {
            audio[s] = 0.0;
        }
        // Earlier valley at 18.0s should be chosen when pulling back.
        for s in (16_000 * 18)..(16_000 * 18 + 3_200) {
            audio[s] = 0.0;
        }

        let chunks = split_audio_at_energy_valleys(&audio, max_chunk);
        assert_eq!(chunks.len(), 2);
        let sum_len: usize = chunks.iter().map(|c| c.len()).sum();
        assert_eq!(sum_len, total);
        assert!(chunks.iter().all(|c| c.len() <= max_chunk));
        assert!(chunks.last().unwrap().len() >= 16_000 * 5);
        assert!((16_000 * 18..=16_000 * 18 + 3_200).contains(&chunks[0].len()));

        // Flat 25s audio with 24s max also pulls cut back so tail >= 5s.
        let flat = vec![0.25_f32; total];
        let flat_chunks = split_audio_at_energy_valleys(&flat, max_chunk);
        assert_eq!(flat_chunks.len(), 2);
        assert_eq!(flat_chunks[0].len() + flat_chunks[1].len(), total);
        assert!(flat_chunks[0].len() <= max_chunk);
        assert!(flat_chunks[1].len() >= 16_000 * 5);
    }

    #[test]
    fn is_pass2_truncated_detects_missing_tail_or_empty_pass2() {
        let pass1 = "今天我们在公司开会讨论新版本，第一点要先把语音识别的稳定性修好，第二点要补充自动化测试覆盖所有边界情况，第三点大家分头检查日志并准时发布。";
        assert!(is_pass2_truncated(pass1, ""));
        assert!(is_pass2_truncated(pass1, "今天我们在公司开会讨论新版本。"));
        assert!(!is_pass2_truncated(
            pass1,
            "今天我们在公司开会讨论新版本。第一点先把语音识别稳定性修好，第二点补充自动化测试覆盖边界情况，第三点分头检查日志准时发布。"
        ));
    }

    #[test]
    fn has_sustained_missed_speech_rejects_silence_click_and_keeps_quiet_speech() {
        // S02/S03 profile: 2.5s room hiss (~0.0008 rms) + single 0.016 click before loud speech.
        let mut full = vec![0.0008_f32; 16_000 * 6];
        full[5_000] = 0.016;
        for (idx, s) in full[40_000..].iter_mut().enumerate() {
            *s = 0.08 * (2.0 * std::f32::consts::PI * 220.0 * (idx as f32) / 16_000.0).sin();
        }
        assert!(!has_sustained_missed_speech(&full[..40_000], &full));

        // XS02 profile: quiet sustained speech (~0.036 peak, ~0.008 rms across utterance).
        let quiet: Vec<f32> = (0..16_000 * 3)
            .map(|i| 0.012 * (2.0 * std::f32::consts::PI * 260.0 * (i as f32) / 16_000.0).sin())
            .collect();
        let mut quiet_with_peak = quiet;
        quiet_with_peak[8_000] = 0.036;
        assert!(has_sustained_missed_speech(
            &quiet_with_peak[..16_000],
            &quiet_with_peak
        ));
    }
}
