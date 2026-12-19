use crate::metrics::{evaluate_sample, SampleScore};
use chrono::Local;
use serde::{Deserialize, Serialize};
use shion_type_lib::asr::{check_asr_models_for_mode, StreamingAsrEngine};
use shion_type_lib::domain::{
    AsrEngineMode, CloudApiFormat, LlmBackend, PolishTemplate, PunctuationStyle, SystemPromptConfig,
};
use shion_type_lib::infra::paths::resolve_workspace_or_exe_path;
use shion_type_lib::infra::sidecar::SidecarProcess;
use shion_type_lib::llm::{self, LlmEndpoint};
use shion_type_lib::llm_server::spawn_llm_sidecar;
use shion_type_lib::meeting;
use shion_type_lib::personal_memory::PersonalMemoryStore;
use shion_type_lib::pipeline::{PipelineMode, PipelineOutcome, TextPipeline, UtteranceCtx};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatasetManifest {
    pub version: String,
    pub generated_at: String,
    pub total_samples: usize,
    pub total_duration_sec: f64,
    pub samples: Vec<DatasetSample>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatasetSample {
    pub id: String,
    pub title: String,
    pub bucket: String,
    pub category: String,
    pub language: String,
    pub source: String,
    pub source_url: String,
    #[serde(default)]
    pub license_note: String,
    #[serde(default)]
    pub expected_pipeline: String,
    pub duration_sec: f64,
    pub audio_rel_path: String,
    pub reference_text: String,
    #[serde(default)]
    pub has_fillers: bool,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchRunConfig {
    #[serde(default = "default_engine")]
    pub engine: String,
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default)]
    pub with_llm: bool,
    #[serde(default)]
    pub llm_url: Option<String>,
    #[serde(default)]
    pub llm_model_path: Option<String>,
    #[serde(default = "default_buckets")]
    pub buckets: Vec<String>,
    #[serde(default)]
    pub sample_ids: Option<Vec<String>>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default = "default_long_mode")]
    pub long_mode: String,
    #[serde(default)]
    pub out_name: Option<String>,
}

fn default_engine() -> String {
    "sense_voice".to_string()
}
fn default_lang() -> String {
    "auto".to_string()
}
fn default_buckets() -> Vec<String> {
    vec![
        "XS".to_string(),
        "S".to_string(),
        "M".to_string(),
        "L".to_string(),
        "XL".to_string(),
    ]
}
fn default_long_mode() -> String {
    "meeting".to_string()
}

impl Default for BenchRunConfig {
    fn default() -> Self {
        Self {
            engine: default_engine(),
            lang: default_lang(),
            with_llm: false,
            llm_url: None,
            llm_model_path: None,
            buckets: default_buckets(),
            sample_ids: None,
            limit: None,
            long_mode: default_long_mode(),
            out_name: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SampleResult {
    pub id: String,
    pub title: String,
    pub bucket: String,
    pub category: String,
    pub language: String,
    pub source: String,
    pub duration_sec: f64,
    pub pipeline_used: String,
    pub reference_text: String,
    pub asr_raw_text: String,
    pub polished_text: Option<String>,
    pub score: SampleScore,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BucketSummary {
    pub bucket: String,
    pub count: usize,
    pub total_duration_sec: f64,
    pub avg_asr_accuracy: f64,
    pub weighted_asr_accuracy: f64,
    pub avg_asr_mer: f64,
    pub avg_tail_recall: f64,
    pub tag_leak_rate: f64,
    pub repetition_loop_rate: f64,
    pub avg_rtf: f64,
    pub avg_e2e_accuracy: Option<f64>,
    pub avg_filler_removal: Option<f64>,
    pub avg_fact_retention: Option<f64>,
    pub truncation_pass_rate: Option<f64>,
    pub avg_composite_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchReport {
    pub run_id: String,
    pub created_at: String,
    pub config: BenchRunConfig,
    pub engine_label: String,
    pub llm_label: String,
    pub overall: BucketSummary,
    pub by_bucket: BTreeMap<String, BucketSummary>,
    pub samples: Vec<SampleResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BenchRunState {
    pub running: bool,
    pub run_id: String,
    pub phase: String,
    pub current_index: usize,
    pub total_samples: usize,
    pub current_sample_id: String,
    pub current_sample_title: String,
    pub current_sub_progress: String,
    pub logs: Vec<String>,
    pub completed_samples: Vec<SampleResult>,
    pub finished_report_id: Option<String>,
    pub error: Option<String>,
}

impl BenchRunState {
    pub fn push_log(&mut self, line: String) {
        self.logs.push(line);
        if self.logs.len() > 240 {
            let drain = self.logs.len() - 240;
            self.logs.drain(..drain);
        }
    }
}

pub fn resolve_workspace_root() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir() {
        for cand in [Some(cwd.as_path()), cwd.parent()] {
            if let Some(p) = cand {
                if p.join("benchmarks").is_dir() && p.join("src-tauri").is_dir() {
                    return p.to_path_buf();
                }
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().take(6) {
            if anc.join("benchmarks").is_dir() && anc.join("src-tauri").is_dir() {
                return anc.to_path_buf();
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

pub fn parse_asr_mode(raw: &str) -> Result<AsrEngineMode, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "sense_voice" | "sensevoice" | "sv" => Ok(AsrEngineMode::SenseVoice),
        "qwen3_asr_06b" | "qwen3_06b" | "0.6b" | "06b" => Ok(AsrEngineMode::Qwen3Asr06B),
        "qwen3_asr_17b" | "qwen3_17b" | "1.7b" | "17b" => Ok(AsrEngineMode::Qwen3Asr17B),
        "whisper_turbo" | "whisper" => Ok(AsrEngineMode::WhisperTurbo),
        other => Err(format!(
            "未知 ASR 引擎 '{other}'，可选: sense_voice, qwen3_asr_06b, qwen3_asr_17b"
        )),
    }
}

pub fn list_available_asr_engines(workspace: &Path) -> Vec<(String, String, bool)> {
    let asr_dir = workspace.join("models").join("asr");
    let asr_str = asr_dir.to_string_lossy().to_string();
    let sv = check_asr_models_for_mode(&asr_str, AsrEngineMode::SenseVoice);
    let q06 = check_asr_models_for_mode(&asr_str, AsrEngineMode::Qwen3Asr06B);
    let q17 = check_asr_models_for_mode(&asr_str, AsrEngineMode::Qwen3Asr17B);
    let q06_gguf = shion_type_lib::qwen3_asr_server::resolve_qwen3_asr_gguf_files(&asr_dir, "0.6b").is_some();
    let q17_gguf = shion_type_lib::qwen3_asr_server::resolve_qwen3_asr_gguf_files(&asr_dir, "1.7b").is_some();
    vec![
        (
            "sense_voice".to_string(),
            "Paraformer + SenseVoice-Small".to_string(),
            sv.sense_voice_present,
        ),
        (
            "qwen3_asr_06b".to_string(),
            if q06_gguf {
                "Paraformer + Qwen3-ASR 0.6B (GGUF GPU/Metal)".to_string()
            } else {
                "Paraformer + Qwen3-ASR 0.6B (INT8)".to_string()
            },
            q06.qwen3_06b_present,
        ),
        (
            "qwen3_asr_17b".to_string(),
            if q17_gguf {
                "Paraformer + Qwen3-ASR 1.7B (GGUF GPU/Metal)".to_string()
            } else {
                "Paraformer + Qwen3-ASR 1.7B (INT8)".to_string()
            },
            q17.qwen3_17b_present,
        ),
    ]
}

pub fn list_available_llm_models(workspace: &Path) -> Vec<(String, String, u64)> {
    let llm_dir = workspace.join("models").join("llm");
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(&llm_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
            {
                let name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let rel = format!("models/llm/{name}");
                let size_mb = fs::metadata(&p).map(|m| m.len() / 1_048_576).unwrap_or(0);
                out.push((rel, name, size_mb));
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

pub fn load_manifest(workspace: &Path) -> Result<DatasetManifest, String> {
    let path = workspace.join("benchmarks").join("dataset").join("manifest.json");
    if !path.is_file() {
        return Err(format!(
            "未找到评测集清单 {}，请先运行拉取脚本 (fetch)",
            path.display()
        ));
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("读取 manifest.json 失败: {e}"))?;
    serde_json::from_str::<DatasetManifest>(&raw)
        .map_err(|e| format!("解析 manifest.json 失败: {e}"))
}

fn detect_bench_llm_backend() -> LlmBackend {
    #[cfg(target_os = "macos")]
    {
        return LlmBackend::Metal;
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(out) = Command::new("nvidia-smi")
            .arg("--query-gpu=name")
            .arg("--format=csv,noheader")
            .output()
        {
            if out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty() {
                return LlmBackend::Cuda;
            }
        }
        LlmBackend::Cpu
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        LlmBackend::Cpu
    }
}

fn pick_default_gguf(workspace: &Path, preferred: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = preferred.filter(|s| !s.trim().is_empty()) {
        let resolved = resolve_workspace_or_exe_path(p);
        if resolved.is_file() {
            return Some(resolved);
        }
        let joined = workspace.join(p);
        if joined.is_file() {
            return Some(joined);
        }
    }
    let models = list_available_llm_models(workspace);
    // Prefer Qwen3-1.7B dictation polish model for fast deterministic benchmarking, else first available
    if let Some((rel, _, _)) = models
        .iter()
        .find(|(_, n, _)| n.to_ascii_lowercase().contains("1.7b"))
    {
        return Some(workspace.join(rel));
    }
    models.first().map(|(rel, _, _)| workspace.join(rel))
}

struct ManagedLlmEndpoint {
    endpoint: LlmEndpoint,
    label: String,
    _sidecar: Option<SidecarProcess>,
}

fn prepare_llm_endpoint(
    workspace: &Path,
    cfg: &BenchRunConfig,
    rt: &tokio::runtime::Runtime,
) -> Result<ManagedLlmEndpoint, String> {
    if let Some(ref custom_url) = cfg.llm_url.as_ref().filter(|s| !s.trim().is_empty()) {
        let health = rt.block_on(llm::check_health(custom_url, "local"));
        if !health.reachable {
            return Err(format!("指定 LLM 地址不可达 ({custom_url}): {}", health.message));
        }
        return Ok(ManagedLlmEndpoint {
            endpoint: LlmEndpoint {
                is_cloud: false,
                provider_label: "外部本地服务".to_string(),
                api_format: CloudApiFormat::Openai,
                base_url: custom_url.to_string(),
                model: "local".to_string(),
                api_key: None,
                fallback_local: None,
            },
            label: format!("External LLM ({custom_url})"),
            _sidecar: None,
        });
    }

    // Check if an existing ShionType llama-server on 18080 is already healthy
    let existing_health = rt.block_on(llm::check_health("http://127.0.0.1:18080", "local"));
    if existing_health.reachable && cfg.llm_model_path.is_none() {
        return Ok(ManagedLlmEndpoint {
            endpoint: LlmEndpoint {
                is_cloud: false,
                provider_label: "运行中本地服务".to_string(),
                api_format: CloudApiFormat::Openai,
                base_url: "http://127.0.0.1:18080".to_string(),
                model: "local".to_string(),
                api_key: None,
                fallback_local: None,
            },
            label: "Active llama-server (127.0.0.1:18080)".to_string(),
            _sidecar: None,
        });
    }

    let bin_name = if cfg!(target_os = "windows") {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    let bin_path = workspace
        .join("models")
        .join("bin")
        .join("llama-server")
        .join(bin_name);
    let gguf_path = pick_default_gguf(workspace, cfg.llm_model_path.as_deref())
        .ok_or_else(|| "models/llm 下未找到可用的 GGUF 模型".to_string())?;
    let backend = detect_bench_llm_backend();
    let bench_url = "http://127.0.0.1:18089";

    let sidecar = spawn_llm_sidecar(
        &bin_path.to_string_lossy(),
        &gguf_path.to_string_lossy(),
        bench_url,
        backend,
    )?;

    let deadline = Instant::now() + Duration::from_secs(60);
    let mut ready = false;
    while Instant::now() < deadline {
        let h = rt.block_on(llm::check_health(bench_url, "local"));
        if h.reachable {
            ready = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    if !ready {
        return Err("基准测试内置 llama-server 在 60 秒内未就绪".to_string());
    }

    let model_name = gguf_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "local-gguf".to_string());

    Ok(ManagedLlmEndpoint {
        endpoint: LlmEndpoint {
            is_cloud: false,
            provider_label: "本地基准服务".to_string(),
            api_format: CloudApiFormat::Openai,
            base_url: bench_url.to_string(),
            model: model_name.clone(),
            api_key: None,
            fallback_local: None,
        },
        label: format!("{model_name} ({backend:?})"),
        _sidecar: Some(sidecar),
    })
}

fn split_text_for_polish(raw: &str, max_chars: usize) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= max_chars {
        return vec![trimmed.to_string()];
    }
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for ch in trimmed.chars() {
        cur.push(ch);
        let len = cur.chars().count();
        let is_sentence_end = matches!(ch, '。' | '！' | '？' | '.' | '!' | '?' | '\n');
        let is_clause_end = matches!(ch, '，' | ',' | '；' | ';');
        if (is_sentence_end && len >= max_chars / 2)
            || (is_clause_end && len >= (max_chars * 3) / 4)
            || len >= max_chars
        {
            chunks.push(std::mem::take(&mut cur));
        }
    }
    if !cur.trim().is_empty() {
        chunks.push(cur);
    }
    chunks
}

fn transcribe_sample_asr(
    engine: &Arc<StreamingAsrEngine>,
    samples_16k: &[f32],
    long_mode: &str,
    sample_idx: usize,
    total_samples: usize,
    sample_id: &str,
    state: Option<&Arc<Mutex<BenchRunState>>>,
    cancel_flag: &AtomicBool,
    print_stdout: bool,
) -> Result<(String, String, u64), String> {
    let dur_sec = samples_16k.len() as f64 / 16_000.0;
    let started = Instant::now();

    if dur_sec <= 180.0 || long_mode == "quick" {
        let mut session = engine.create_quick_session_with_options(None, String::new());
        let total_chunks = samples_16k.chunks(320).len().max(1);
        for (cidx, chunk) in samples_16k.chunks(320).enumerate() {
            if cancel_flag.load(Ordering::Acquire) {
                return Err("基准测试已取消".to_string());
            }
            let _draft = session.accept_samples(chunk);
            if cidx % 200 == 0 || cidx + 1 == total_chunks {
                let pct = ((cidx + 1) * 100) / total_chunks;
                let msg = format!("流式喂入音频 {pct}% ({:.1}s)", (cidx * 320) as f64 / 16_000.0);
                if let Some(st) = state {
                    if let Ok(mut g) = st.lock() {
                        g.current_sub_progress = msg;
                    }
                }
            }
        }
        if let Some(st) = state {
            if let Ok(mut g) = st.lock() {
                g.current_sub_progress = "二阶段离线精转对齐中…".to_string();
            }
        }
        let finish = session.finish_pass2_with_segments();
        let elapsed = started.elapsed().as_millis() as u64;
        return Ok((finish.full_text, "quick_2pass".to_string(), elapsed));
    }

    if long_mode == "continuous" {
        let mut session = engine.create_continuous_session_with_options(None, String::new());
        let mut parts: Vec<String> = Vec::new();
        let total_chunks = samples_16k.chunks(320).len().max(1);
        for (cidx, chunk) in samples_16k.chunks(320).enumerate() {
            if cancel_flag.load(Ordering::Acquire) {
                return Err("基准测试已取消".to_string());
            }
            let step = session.accept_samples(chunk);
            for seg in step.committed_segments {
                let t = seg.trim();
                if !t.is_empty() {
                    parts.push(t.to_string());
                }
            }
            if cidx % 250 == 0 {
                let pct = ((cidx + 1) * 100) / total_chunks;
                if let Some(st) = state {
                    if let Ok(mut g) = st.lock() {
                        g.current_sub_progress = format!("连续流式识别 {pct}%");
                    }
                }
            }
        }
        if let Some(tail) = session.finish_tail() {
            let t = tail.trim();
            if !t.is_empty() {
                parts.push(t.to_string());
            }
        }
        let elapsed = started.elapsed().as_millis() as u64;
        return Ok((parts.join(" "), "continuous_vad".to_string(), elapsed));
    }

    // Default long-audio path (> 3 min): ShionType Meeting VAD segmentation + turn transcription
    if let Some(st) = state {
        if let Ok(mut g) = st.lock() {
            g.current_sub_progress = "Silero VAD 长音频切分中…".to_string();
        }
    }
    let raw_turns = meeting::segment_mic_turns(samples_16k, engine.vad_model_path());
    let merged = meeting::merge_and_sort_turns(raw_turns, 0.8, 22.0);
    let total_turns = merged.len().max(1);
    let mut texts = Vec::new();
    for (idx, turn) in merged.iter().enumerate() {
        if cancel_flag.load(Ordering::Acquire) {
            return Err("基准测试已取消".to_string());
        }
        let s0 = ((turn.start_sec * 16_000.0).floor() as usize).min(samples_16k.len());
        let s1 = ((turn.end_sec * 16_000.0).ceil() as usize).min(samples_16k.len());
        if s1 > s0 + 800 {
            let seg_txt = engine.transcribe_segment_16k(&samples_16k[s0..s1]);
            let clean = seg_txt.trim();
            if !clean.is_empty() {
                texts.push(clean.to_string());
            }
        }
        let msg = format!("长音频分段精转 {}/{total_turns}", idx + 1);
        if let Some(st) = state {
            if let Ok(mut g) = st.lock() {
                g.current_sub_progress = msg.clone();
            }
        }
        if print_stdout && ((idx + 1) % 10 == 0 || idx + 1 == total_turns) {
            println!(
                "  [{sample_idx:02}/{total_samples:02}] {sample_id}: {msg}"
            );
        }
    }
    let elapsed = started.elapsed().as_millis() as u64;
    Ok((texts.join(" "), "meeting_vad".to_string(), elapsed))
}

fn summarize_bucket(bucket: &str, items: &[&SampleResult]) -> BucketSummary {
    let count = items.len();
    if count == 0 {
        return BucketSummary {
            bucket: bucket.to_string(),
            count: 0,
            total_duration_sec: 0.0,
            avg_asr_accuracy: 0.0,
            weighted_asr_accuracy: 0.0,
            avg_asr_mer: 0.0,
            avg_tail_recall: 0.0,
            tag_leak_rate: 0.0,
            repetition_loop_rate: 0.0,
            avg_rtf: 0.0,
            avg_e2e_accuracy: None,
            avg_filler_removal: None,
            avg_fact_retention: None,
            truncation_pass_rate: None,
            avg_composite_score: 0.0,
        };
    }

    let n = count as f64;
    let total_duration_sec: f64 = items.iter().map(|s| s.duration_sec).sum();
    let total_ref_tokens: usize = items.iter().map(|s| s.score.tier1.alignment.ref_tokens).sum();
    let total_edits: usize = items
        .iter()
        .map(|s| {
            s.score.tier1.alignment.substitutions
                + s.score.tier1.alignment.deletions
                + s.score.tier1.alignment.insertions
        })
        .sum();
    let weighted_asr_accuracy = if total_ref_tokens > 0 {
        (1.0 - (total_edits as f64 / total_ref_tokens as f64)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let avg_asr_accuracy = items.iter().map(|s| s.score.tier1.alignment.accuracy).sum::<f64>() / n;
    let avg_asr_mer = items.iter().map(|s| s.score.tier1.alignment.mer).sum::<f64>() / n;
    let avg_tail_recall = items.iter().map(|s| s.score.tier1.tail_recall).sum::<f64>() / n;
    let tag_leak_rate = items
        .iter()
        .filter(|s| s.score.tier1.tag_leak_count > 0)
        .count() as f64
        / n;
    let repetition_loop_rate = items
        .iter()
        .filter(|s| s.score.tier1.repetition_loop_detected)
        .count() as f64
        / n;
    let avg_rtf = items.iter().map(|s| s.score.tier1.rtf).sum::<f64>() / n;
    let avg_composite_score = items.iter().map(|s| s.score.tier2.composite_score).sum::<f64>() / n;

    let t2_items: Vec<&SampleResult> = items.iter().copied().filter(|s| s.score.tier2.enabled).collect();
    let (avg_e2e_accuracy, avg_filler_removal, avg_fact_retention, truncation_pass_rate) =
        if !t2_items.is_empty() {
            let m = t2_items.len() as f64;
            let e2e = t2_items
                .iter()
                .filter_map(|s| s.score.tier2.alignment.as_ref().map(|a| a.accuracy))
                .sum::<f64>()
                / m;
            let fillers: Vec<f64> = t2_items
                .iter()
                .filter_map(|s| s.score.tier2.filler_removal_rate)
                .collect();
            let avg_fill = (!fillers.is_empty())
                .then(|| fillers.iter().sum::<f64>() / fillers.len() as f64);
            let fact = t2_items
                .iter()
                .map(|s| s.score.tier2.fact_retention_rate)
                .sum::<f64>()
                / m;
            let trunc = t2_items
                .iter()
                .filter(|s| s.score.tier2.truncation_guard_passed)
                .count() as f64
                / m;
            (Some(e2e), avg_fill, Some(fact), Some(trunc))
        } else {
            (None, None, None, None)
        };

    BucketSummary {
        bucket: bucket.to_string(),
        count,
        total_duration_sec,
        avg_asr_accuracy,
        weighted_asr_accuracy,
        avg_asr_mer,
        avg_tail_recall,
        tag_leak_rate,
        repetition_loop_rate,
        avg_rtf,
        avg_e2e_accuracy,
        avg_filler_removal,
        avg_fact_retention,
        truncation_pass_rate,
        avg_composite_score,
    }
}

pub fn render_markdown_report(report: &BenchReport) -> String {
    let mut md = String::new();
    md.push_str(&format!("# ShionType 语音识别基准评测报告 ({})\n\n", report.run_id));
    md.push_str(&format!("- **生成时间**：{}\n", report.created_at));
    md.push_str(&format!("- **ASR 引擎**：`{}`（{}，语言：`{}`）\n", report.config.engine, report.engine_label, report.config.lang));
    md.push_str(&format!("- **端到端整理 LLM**：{}\n", report.llm_label));
    md.push_str(&format!(
        "- **评测样本**：{} 条（总音频时长 {:.1} 分钟）\n\n",
        report.overall.count,
        report.overall.total_duration_sec / 60.0
    ));

    md.push_str("## 一、双层汇总成绩单\n\n");
    md.push_str("| 指标 | 数值 |\n|---|---|\n");
    md.push_str(&format!(
        "| Tier 1 · 纯 ASR 加权字准率（1 - TotalEdits / TotalRefTokens） | **{:.2}%** |\n",
        report.overall.weighted_asr_accuracy * 100.0
    ));
    md.push_str(&format!(
        "| Tier 1 · 纯 ASR 样本均准确率（1 - Avg MER） | **{:.2}%** (MER {:.2}%) |\n",
        report.overall.avg_asr_accuracy * 100.0,
        report.overall.avg_asr_mer * 100.0
    ));
    md.push_str(&format!(
        "| Tier 1 · 尾部句召回率 (Tail Recall) | **{:.2}%** |\n",
        report.overall.avg_tail_recall * 100.0
    ));
    md.push_str(&format!(
        "| Tier 1 · 标签泄漏率 (`<asr_text>` 等) | **{:.2}%** |\n",
        report.overall.tag_leak_rate * 100.0
    ));
    md.push_str(&format!(
        "| Tier 1 · 复读循环异常率 | **{:.2}%** |\n",
        report.overall.repetition_loop_rate * 100.0
    ));
    md.push_str(&format!(
        "| Tier 1 · 平均实时率 (Avg RTF) | **{:.3}x** |\n",
        report.overall.avg_rtf
    ));
    if let Some(e2e) = report.overall.avg_e2e_accuracy {
        md.push_str(&format!(
            "| Tier 2 · 端到端有效内容准确率（去口水词对齐 CC） | **{:.2}%** |\n",
            e2e * 100.0
        ));
        if let Some(fill) = report.overall.avg_filler_removal {
            md.push_str(&format!(
                "| Tier 2 · 口水词清除率 | **{:.2}%** |\n",
                fill * 100.0
            ));
        }
        if let Some(fact) = report.overall.avg_fact_retention {
            md.push_str(&format!(
                "| Tier 2 · 关键数字/术语保留率 | **{:.2}%** |\n",
                fact * 100.0
            ));
        }
        if let Some(trunc) = report.overall.truncation_pass_rate {
            md.push_str(&format!(
                "| Tier 2 · 长句防删截断守护通过率 | **{:.2}%** |\n",
                trunc * 100.0
            ));
        }
    }
    md.push_str(&format!(
        "| 综合评分 (Composite Score) | **{:.1} / 100** |\n\n",
        report.overall.avg_composite_score
    ));

    md.push_str("## 二、分时长档位 (XS / S / M / L / XL / XXL) 表现\n\n");
    md.push_str("| 档位 | 样本数 | 总时长 | Tier 1 均准率 | 加权准率 | Tail Recall | RTF | Tier 2 准率 | 综合分 |\n");
    md.push_str("|---|---:|---:|---:|---:|---:|---:|---:|---:|\n");
    for b in ["XS", "S", "M", "L", "XL", "XXL"] {
        if let Some(bs) = report.by_bucket.get(b) {
            let t2_str = bs
                .avg_e2e_accuracy
                .map(|v| format!("{:.2}%", v * 100.0))
                .unwrap_or_else(|| "-".to_string());
            md.push_str(&format!(
                "| {} | {} | {:.1}s | {:.2}% | {:.2}% | {:.2}% | {:.3}x | {} | {:.1} |\n",
                bs.bucket,
                bs.count,
                bs.total_duration_sec,
                bs.avg_asr_accuracy * 100.0,
                bs.weighted_asr_accuracy * 100.0,
                bs.avg_tail_recall * 100.0,
                bs.avg_rtf,
                t2_str,
                bs.avg_composite_score
            ));
        }
    }

    md.push_str("\n## 三、逐样本明细\n\n");
    md.push_str("| ID | 档位 | 语言 | 时长 | Tier 1 准率 | Tail | RTF | Tier 2 准率 | 路径 |\n");
    md.push_str("|---|---|---|---:|---:|---:|---:|---:|---|\n");
    for s in &report.samples {
        let t2 = s
            .score
            .tier2
            .alignment
            .as_ref()
            .map(|a| format!("{:.1}%", a.accuracy * 100.0))
            .unwrap_or_else(|| "-".to_string());
        md.push_str(&format!(
            "| {} | {} | {} | {:.1}s | {:.1}% | {:.1}% | {:.3}x | {} | `{}` |\n",
            s.id,
            s.bucket,
            s.language,
            s.duration_sec,
            s.score.tier1.alignment.accuracy * 100.0,
            s.score.tier1.tail_recall * 100.0,
            s.score.tier1.rtf,
            t2,
            s.pipeline_used
        ));
    }
    md
}

pub fn execute_benchmark(
    workspace: &Path,
    cfg: BenchRunConfig,
    state: Option<Arc<Mutex<BenchRunState>>>,
    cancel_flag: Arc<AtomicBool>,
    print_stdout: bool,
) -> Result<BenchReport, String> {
    let manifest = load_manifest(workspace)?;
    let wanted_buckets: Vec<String> = cfg.buckets.iter().map(|b| b.to_ascii_uppercase()).collect();
    let mut selected: Vec<DatasetSample> = manifest
        .samples
        .into_iter()
        .filter(|s| wanted_buckets.is_empty() || wanted_buckets.contains(&s.bucket.to_ascii_uppercase()))
        .filter(|s| match &cfg.sample_ids {
            Some(ids) if !ids.is_empty() => ids.iter().any(|id| id == &s.id),
            _ => true,
        })
        .collect();
    if let Some(lim) = cfg.limit {
        selected.truncate(lim);
    }
    if selected.is_empty() {
        return Err("没有匹配过滤条件的评测样本".to_string());
    }

    let run_id = cfg
        .out_name
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            format!(
                "bench_{}_{}",
                cfg.engine,
                Local::now().format("%Y%m%d_%H%M%S")
            )
        });

    let push_log = |msg: &str| {
        if let Some(ref st) = state {
            if let Ok(mut g) = st.lock() {
                g.push_log(msg.to_string());
            }
        }
        if print_stdout {
            println!("{msg}");
        }
    };

    if let Some(ref st) = state {
        if let Ok(mut g) = st.lock() {
            g.running = true;
            g.run_id = run_id.clone();
            g.phase = "loading_asr".to_string();
            g.current_index = 0;
            g.total_samples = selected.len();
            g.current_sample_id.clear();
            g.current_sample_title.clear();
            g.current_sub_progress = "正在加载 ASR 语音识别引擎…".to_string();
            g.logs.clear();
            g.completed_samples.clear();
            g.finished_report_id = None;
            g.error = None;
        }
    }

    let asr_mode = parse_asr_mode(&cfg.engine)?;
    let asr_dir = workspace.join("models").join("asr");
    push_log(&format!(
        "[BENCH] 加载 ASR 引擎 `{}` (lang={}) from {}",
        cfg.engine,
        cfg.lang,
        asr_dir.display()
    ));

    let engine = Arc::new(StreamingAsrEngine::load_for_mode(
        &asr_dir.to_string_lossy(),
        &cfg.lang,
        asr_mode,
        "",
    )?);
    push_log(&format!("[BENCH] 引擎就绪: {}", engine.engine_label));

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("初始化 Tokio 运行时失败: {e}"))?;

    let managed_llm = if cfg.with_llm {
        if let Some(ref st) = state {
            if let Ok(mut g) = st.lock() {
                g.phase = "starting_llm".to_string();
                g.current_sub_progress = "正在准备本地整理 LLM 服务…".to_string();
            }
        }
        push_log("[BENCH] 准备 Tier 2 本地整理 LLM 服务…");
        let llm = prepare_llm_endpoint(workspace, &cfg, &rt)?;
        push_log(&format!("[BENCH] LLM 就绪: {}", llm.label));
        Some(llm)
    } else {
        None
    };

    let llm_label = managed_llm
        .as_ref()
        .map(|l| l.label.clone())
        .unwrap_or_else(|| "未启用（仅 Tier 1 纯 ASR）".to_string());

    if let Some(ref st) = state {
        if let Ok(mut g) = st.lock() {
            g.phase = "running".to_string();
        }
    }

    let dataset_dir = workspace.join("benchmarks").join("dataset");
    let mut results = Vec::with_capacity(selected.len());

    for (idx, sample) in selected.iter().enumerate() {
        if cancel_flag.load(Ordering::Acquire) {
            return Err("基准测试已取消".to_string());
        }
        if let Some(ref st) = state {
            if let Ok(mut g) = st.lock() {
                g.current_index = idx + 1;
                g.current_sample_id = sample.id.clone();
                g.current_sample_title = sample.title.clone();
                g.current_sub_progress = "读取 16kHz WAV 音频…".to_string();
            }
        }

        let wav_path = dataset_dir.join(&sample.audio_rel_path);
        let samples_16k = meeting::read_wav_16k_f32(&wav_path)
            .map_err(|e| format!("读取样本 {} 音频失败: {e}", sample.id))?;
        let actual_dur = samples_16k.len() as f64 / 16_000.0;

        let (asr_text, pipeline_used, asr_ms) = transcribe_sample_asr(
            &engine,
            &samples_16k,
            &cfg.long_mode,
            idx + 1,
            selected.len(),
            &sample.id,
            state.as_ref(),
            &cancel_flag,
            print_stdout,
        )?;

        let mut polished_text: Option<String> = None;
        let mut llm_ms_total: u64 = 0;
        let mut llm_model_used = String::new();
        let mut fallback_used = false;

        if let Some(ref m_llm) = managed_llm {
            if let Some(ref st) = state {
                if let Ok(mut g) = st.lock() {
                    g.current_sub_progress = "Tier 2 TextPipeline 整理中…".to_string();
                }
            }
            if !asr_text.trim().is_empty() {
                let chunks = split_text_for_polish(&asr_text, 360);
                let total_chunks = chunks.len();
                let mut pol_parts = Vec::with_capacity(total_chunks);
                let mut prev_ctx: Option<String> = None;
                let llm_started = Instant::now();

                for (cidx, chunk) in chunks.iter().enumerate() {
                    if cancel_flag.load(Ordering::Acquire) {
                        return Err("基准测试已取消".to_string());
                    }
                    if total_chunks > 1 {
                        if let Some(ref st) = state {
                            if let Ok(mut g) = st.lock() {
                                g.current_sub_progress =
                                    format!("Tier 2 LLM 分段整理 {}/{total_chunks}", cidx + 1);
                            }
                        }
                    }
                    let mut ctx = UtteranceCtx::new(
                        PipelineMode::QuickDictation,
                        chunk.clone(),
                        m_llm.endpoint.clone(),
                        SystemPromptConfig::default(),
                        Vec::new(),
                        Vec::new(),
                        PunctuationStyle::Smart,
                        PolishTemplate::QuickClean,
                        false,
                        false,
                        false,
                        None,
                        prev_ctx.clone(),
                        None,
                        PersonalMemoryStore::default(),
                    );
                    match rt.block_on(TextPipeline::run(&mut ctx)) {
                        PipelineOutcome::Completed {
                            cleaned_text,
                            model_used,
                            local_fallback_notice,
                            ..
                        } => {
                            if llm_model_used.is_empty() {
                                llm_model_used = model_used;
                            }
                            if local_fallback_notice.is_some() {
                                fallback_used = true;
                            }
                            prev_ctx = Some(cleaned_text.clone());
                            pol_parts.push(cleaned_text);
                        }
                        PipelineOutcome::EmptyOrFiller => {}
                        PipelineOutcome::Failed { error, .. } => {
                            fallback_used = true;
                            push_log(&format!(
                                "  [WARN] {} LLM chunk {}/{} 失败，保留 ASR 原稿: {}",
                                sample.id,
                                cidx + 1,
                                total_chunks,
                                error
                            ));
                            pol_parts.push(chunk.clone());
                        }
                    }
                }
                llm_ms_total = llm_started.elapsed().as_millis() as u64;
                polished_text = Some(pol_parts.join(" "));
            } else {
                polished_text = Some(String::new());
            }
        }

        let score = evaluate_sample(
            &sample.reference_text,
            &asr_text,
            asr_ms,
            actual_dur,
            polished_text.as_deref(),
            llm_ms_total,
            &llm_model_used,
            fallback_used,
        );

        let t2_str = score
            .tier2
            .alignment
            .as_ref()
            .map(|a| format!(" | T2 {:.1}%", a.accuracy * 100.0))
            .unwrap_or_default();
        push_log(&format!(
            "[{:02}/{:02}] {:<26} {:>6.1}s | T1 {:.1}% | Tail {:.1}% | RTF {:.3}x{}",
            idx + 1,
            selected.len(),
            sample.id,
            actual_dur,
            score.tier1.alignment.accuracy * 100.0,
            score.tier1.tail_recall * 100.0,
            score.tier1.rtf,
            t2_str
        ));

        let item = SampleResult {
            id: sample.id.clone(),
            title: sample.title.clone(),
            bucket: sample.bucket.clone(),
            category: sample.category.clone(),
            language: sample.language.clone(),
            source: sample.source.clone(),
            duration_sec: actual_dur,
            pipeline_used,
            reference_text: sample.reference_text.clone(),
            asr_raw_text: asr_text,
            polished_text,
            score,
        };
        if let Some(ref st) = state {
            if let Ok(mut g) = st.lock() {
                g.completed_samples.push(item.clone());
            }
        }
        results.push(item);
    }

    let mut by_bucket = BTreeMap::new();
    for b in ["XS", "S", "M", "L", "XL", "XXL"] {
        let subset: Vec<&SampleResult> = results.iter().filter(|r| r.bucket == b).collect();
        if !subset.is_empty() {
            by_bucket.insert(b.to_string(), summarize_bucket(b, &subset));
        }
    }
    let all_refs: Vec<&SampleResult> = results.iter().collect();
    let overall = summarize_bucket("ALL", &all_refs);

    let report = BenchReport {
        run_id: run_id.clone(),
        created_at: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        config: cfg,
        engine_label: engine.engine_label.clone(),
        llm_label,
        overall,
        by_bucket,
        samples: results,
    };

    let results_dir = workspace.join("benchmarks").join("results");
    fs::create_dir_all(&results_dir).map_err(|e| format!("创建 results 目录失败: {e}"))?;
    let json_path = results_dir.join(format!("{run_id}.json"));
    let md_path = results_dir.join(format!("{run_id}.md"));

    let json_body = serde_json::to_string_pretty(&report)
        .map_err(|e| format!("序列化报告 JSON 失败: {e}"))?;
    fs::write(&json_path, json_body).map_err(|e| format!("写入 JSON 报告失败: {e}"))?;

    let md_body = render_markdown_report(&report);
    fs::write(&md_path, &md_body).map_err(|e| format!("写入 Markdown 报告失败: {e}"))?;

    push_log(&format!("[DONE] 报告已保存 -> {}", md_path.display()));
    Ok(report)
}
