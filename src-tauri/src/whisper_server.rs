use crate::domain::{whisper_binary_name, AppConfig, WHISPER_TURBO_MODEL_FILENAME};
use crate::infra::paths::{
    ensure_executable_bit, ensure_macos_dylib_symlinks, resolve_workspace_or_exe_path,
};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhisperStatus {
    pub installed: bool,
    pub binary_present: bool,
    pub model_present: bool,
    pub binary_path: String,
    pub model_path: String,
    pub cuda_ready: bool,
    pub server_running: bool,
    pub server_reachable: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WhisperDownloadProgress {
    pub stage: String,
    pub percent: f64,
    pub downloaded_mb: f64,
    pub total_mb: f64,
    pub speed_mb_s: f64,
    pub detail: String,
    pub finished: bool,
    pub failed: bool,
    pub error_message: Option<String>,
}

fn shared_whisper_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .no_proxy()
                .connect_timeout(Duration::from_secs(3))
                .pool_idle_timeout(Duration::from_secs(90))
                .build()
                .map_err(|e| format!("Whisper HTTP client init failed: {e}"))
        })
        .as_ref()
        .map_err(|e| e.clone())
}

pub fn parse_whisper_port(base_url: &str) -> u16 {
    let trimmed = base_url.trim().trim_end_matches('/');
    if let Some(after_scheme) = trimmed.split("://").nth(1) {
        let host_port = after_scheme.split('/').next().unwrap_or(after_scheme);
        if let Some((_, port_str)) = host_port.rsplit_once(':') {
            if let Ok(port) = port_str.parse::<u16>() {
                return port;
            }
        }
    }
    18082
}

pub fn resolve_whisper_root(cfg: &AppConfig) -> PathBuf {
    if !cfg.models_root_dir.trim().is_empty() {
        return resolve_workspace_or_exe_path(cfg.models_root_dir.trim());
    }
    let asr_dir = resolve_workspace_or_exe_path(&cfg.asr_model_dir);
    if let Some(parent) = asr_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        return parent.to_path_buf();
    }
    resolve_workspace_or_exe_path("models")
}

pub fn resolve_whisper_paths(cfg: &AppConfig) -> (PathBuf, PathBuf) {
    let root = resolve_whisper_root(cfg);
    let bin_path = if !cfg.whisper_binary_path.trim().is_empty() {
        resolve_workspace_or_exe_path(&cfg.whisper_binary_path)
    } else {
        root.join("bin")
            .join("whisper-server")
            .join(whisper_binary_name())
    };
    let model_path = if !cfg.whisper_model_path.trim().is_empty() {
        resolve_workspace_or_exe_path(&cfg.whisper_model_path)
    } else {
        root.join("asr")
            .join("whisper")
            .join(WHISPER_TURBO_MODEL_FILENAME)
    };
    (bin_path, model_path)
}

pub fn build_whisper_server_args(
    model_path: &Path,
    port: u16,
    use_gpu: bool,
    threads: usize,
    enable_flash_attn: bool,
) -> Vec<String> {
    let mut args = vec![
        "-m".to_string(),
        model_path.to_string_lossy().into_owned(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "-t".to_string(),
        threads.to_string(),
    ];
    if !use_gpu {
        args.push("-ng".to_string());
    }
    if enable_flash_attn {
        args.push("-fa".to_string());
    }
    args
}

fn log_indicates_unsupported_whisper_flag(log_text: &str) -> bool {
    let lower = log_text.to_ascii_lowercase();
    lower.contains("unknown argument")
        || lower.contains("invalid argument")
        || lower.contains("unrecognized")
        || lower.contains("error: unknown")
}

fn strip_verbatim_prefix(p: &Path) -> PathBuf {
    let raw = p.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p.to_path_buf()
    }
}

fn components_equal(a: std::path::Component<'_>, b: std::path::Component<'_>) -> bool {
    #[cfg(target_os = "windows")]
    {
        a.as_os_str()
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
    }
    #[cfg(not(target_os = "windows"))]
    {
        a == b
    }
}

/// Computes a pure-ASCII relative model argument from `bin_dir` to `model_path` when possible.
/// `whisper-server.exe` on Windows receives CLI argv in ACP (GBK) while opening `-m` via UTF-8,
/// so passing `..\..\asr\whisper\model.bin` avoids Chinese/non-ASCII parent directory failures.
pub fn make_whisper_cli_model_arg(bin_dir: &Path, model_path: &Path) -> String {
    let base = strip_verbatim_prefix(bin_dir);
    let target = strip_verbatim_prefix(model_path);
    let base_comps: Vec<_> = base.components().collect();
    let target_comps: Vec<_> = target.components().collect();

    if !base_comps.is_empty() && !target_comps.is_empty() {
        let mut common = 0usize;
        while common < base_comps.len()
            && common < target_comps.len()
            && components_equal(base_comps[common], target_comps[common])
        {
            common += 1;
        }
        if common > 0 {
            let mut rel = PathBuf::new();
            for _ in common..base_comps.len() {
                rel.push("..");
            }
            for comp in &target_comps[common..] {
                rel.push(comp.as_os_str());
            }
            let rel_str = rel.to_string_lossy().into_owned();
            if !rel_str.is_empty() && rel_str.is_ascii() {
                return rel_str;
            }
        }
    }

    target.to_string_lossy().into_owned()
}

pub struct WhisperServerHandle {
    child: Child,
}

impl WhisperServerHandle {
    pub fn spawn(
        binary_path: &Path,
        model_path: &Path,
        base_url: &str,
        use_gpu: bool,
    ) -> Result<Self, String> {
        if !binary_path.is_file() {
            return Err(format!(
                "未找到 whisper-server 可执行文件: {}",
                binary_path.display()
            ));
        }
        if !model_path.is_file() {
            return Err(format!(
                "未找到 Whisper 模型文件: {}",
                model_path.display()
            ));
        }

        let bin_dir = binary_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        ensure_macos_dylib_symlinks(&bin_dir);
        ensure_executable_bit(binary_path);

        let model_arg = PathBuf::from(make_whisper_cli_model_arg(&bin_dir, model_path));
        let port = parse_whisper_port(base_url);
        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(6)
            .clamp(4, 8);
        let log_path = bin_dir.join("whisper-server.log");

        let profiles = [true, false];
        for (idx, &enable_fa) in profiles.iter().enumerate() {
            let args = build_whisper_server_args(&model_arg, port, use_gpu, threads, enable_fa);
            let stdout_file = std::fs::File::create(&log_path).ok();
            let stderr_stdio = stdout_file
                .as_ref()
                .and_then(|f| f.try_clone().ok())
                .map(Stdio::from)
                .unwrap_or_else(Stdio::null);
            let stdout_stdio = stdout_file.map(Stdio::from).unwrap_or_else(Stdio::null);

            let mut cmd = Command::new(binary_path);
            cmd.args(&args)
                .current_dir(&bin_dir)
                .stdin(Stdio::null())
                .stdout(stdout_stdio)
                .stderr(stderr_stdio);

            #[cfg(target_os = "windows")]
            {
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }

            let mut child = cmd.spawn().map_err(|e| {
                format!("启动 whisper-server 失败 ({}): {e}", binary_path.display())
            })?;

            std::thread::sleep(Duration::from_millis(350));
            if let Ok(Some(status)) = child.try_wait() {
                let log_tail = std::fs::read_to_string(&log_path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                if idx + 1 < profiles.len()
                    && log_tail
                        .as_deref()
                        .is_some_and(log_indicates_unsupported_whisper_flag)
                {
                    continue;
                }
                return Err(match log_tail {
                    Some(tail) => format!("whisper-server 启动后立即退出 ({status}): {tail}"),
                    None => format!("whisper-server 启动后立即退出 ({status})，请检查显卡驱动或模型文件"),
                });
            }

            return Ok(Self { child });
        }

        Err("whisper-server 启动失败：所有启动参数组合均已退出".to_string())
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for WhisperServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Encodes normalized mono 16kHz f32 audio into a standard 44-byte RIFF/WAVE PCM16 buffer.
pub fn encode_wav_16k_mono_pcm16(samples: &[f32]) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36u32.saturating_add(data_bytes);
    let mut out = Vec::with_capacity(44 + data_bytes as usize);

    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // PCM fmt chunk size
    out.extend_from_slice(&1u16.to_le_bytes()); // AudioFormat = 1 (PCM)
    out.extend_from_slice(&1u16.to_le_bytes()); // NumChannels = 1 (mono)
    out.extend_from_slice(&16_000u32.to_le_bytes()); // SampleRate = 16000
    out.extend_from_slice(&32_000u32.to_le_bytes()); // ByteRate = 16000 * 1 * 2
    out.extend_from_slice(&2u16.to_le_bytes()); // BlockAlign = 2
    out.extend_from_slice(&16u16.to_le_bytes()); // BitsPerSample = 16
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in samples {
        let clamped = s.clamp(-1.0, 1.0);
        let q = (clamped * 32767.0).round() as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }

    out
}

pub fn map_whisper_language(asr_lang: &str) -> &'static str {
    match asr_lang.trim().to_ascii_lowercase().as_str() {
        "zh" | "yue" => "zh",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        _ => "auto",
    }
}

/// Builds a concise Simplified-Chinese + custom-hotword initial_prompt for Whisper Turbo
/// within Whisper's 224-token prompt window.
pub fn build_whisper_initial_prompt(hotwords: &[String], app_context: Option<&str>) -> String {
    const BUILTIN_TERMS: &[&str] = &[
        "ChatGPT",
        "Claude",
        "Kimi",
        "DeepSeek",
        "OpenAI",
        "Anthropic",
        "Gemini",
        "Cursor",
        "GitHub",
        "Markdown",
        "Qwen",
        "Whisper",
    ];

    let mut seen = HashSet::new();
    let mut terms: Vec<String> = Vec::new();
    for term in crate::hotwords::extract_canonical_hotwords(hotwords) {
        if seen.insert(term.to_ascii_lowercase()) {
            terms.push(term);
        }
    }
    for &builtin in BUILTIN_TERMS {
        if seen.insert(builtin.to_ascii_lowercase()) {
            terms.push(builtin.to_string());
        }
    }

    let mut prompt = String::from("简体中文普通话。常用专有名词：");
    let mut current_chars = prompt.chars().count();
    let mut first = true;

    for term in terms {
        let sep_len = if first { 0 } else { 1 };
        let tlen = term.chars().count();
        if current_chars + sep_len + tlen > 180 {
            break;
        }
        if !first {
            prompt.push('、');
        }
        prompt.push_str(&term);
        current_chars += sep_len + tlen;
        first = false;
    }

    if let Some(ctx) = app_context.map(str::trim).filter(|c| !c.is_empty()) {
        let prefix = "。当前窗口：";
        let prefix_len = prefix.chars().count();
        let avail = 220usize.saturating_sub(current_chars + prefix_len);
        if avail >= 16 {
            let clipped: String = ctx.chars().take(avail).collect();
            prompt.push_str(prefix);
            prompt.push_str(clipped.trim());
        }
    }

    prompt
}

const MULTIPART_BOUNDARY: &str = "----ShionTypeWhisperBoundary7MA4YWxkTrZu0gW";

pub fn build_multipart_inference_body(
    wav_bytes: &[u8],
    language: &str,
    prompt: &str,
) -> (String, Vec<u8>) {
    let mut body = Vec::with_capacity(wav_bytes.len() + 1024);
    let append_field = |buf: &mut Vec<u8>, name: &str, value: &str| {
        buf.extend_from_slice(format!("--{MULTIPART_BOUNDARY}\r\n").as_bytes());
        buf.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        buf.extend_from_slice(value.as_bytes());
        buf.extend_from_slice(b"\r\n");
    };

    body.extend_from_slice(format!("--{MULTIPART_BOUNDARY}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\n",
    );
    body.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(b"\r\n");

    append_field(&mut body, "response_format", "json");
    append_field(&mut body, "temperature", "0.0");
    append_field(&mut body, "language", language);
    if !prompt.trim().is_empty() {
        append_field(&mut body, "prompt", prompt.trim());
    }
    body.extend_from_slice(format!("--{MULTIPART_BOUNDARY}--\r\n").as_bytes());

    let content_type = format!("multipart/form-data; boundary={MULTIPART_BOUNDARY}");
    (content_type, body)
}

pub fn clean_whisper_transcript(raw: &str) -> String {
    let collapsed = raw
        .replace("\r\n", " ")
        .replace(['\r', '\n'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return String::new();
    }

    let lower = trimmed.to_ascii_lowercase();
    let stripped_punct = trimmed
        .trim_matches(|c: char| c.is_whitespace() || "，。！？,.!?:：;；".contains(c));
    let stripped_lower = stripped_punct.to_ascii_lowercase();

    const SILENCE_EXACT: &[&str] = &[
        "[blank_audio]",
        "[空白音频]",
        "(空白音频)",
        "[silence]",
        "(silence)",
        "谢谢观看",
        "感谢观看",
        "请不吝点赞",
        "thanks for watching",
        "thank you for watching",
    ];
    if SILENCE_EXACT.contains(&lower.as_str()) || SILENCE_EXACT.contains(&stripped_lower.as_str()) {
        return String::new();
    }

    if (stripped_lower.starts_with("subtitles by")
        || stripped_punct.starts_with("字幕由")
        || stripped_punct.starts_with("(字幕"))
        && stripped_punct.chars().count() <= 32
    {
        return String::new();
    }

    trimmed.to_string()
}

#[derive(Deserialize)]
struct WhisperJsonResponse {
    #[serde(default)]
    text: String,
}

pub async fn check_whisper_health(base_url: &str) -> bool {
    let clean_base = base_url.trim().trim_end_matches('/');
    let Ok(client) = shared_whisper_client() else {
        return false;
    };
    let health_url = format!("{clean_base}/health");
    if let Ok(resp) = client
        .get(&health_url)
        .timeout(Duration::from_secs(2))
        .send()
        .await
    {
        let code = resp.status().as_u16();
        if resp.status().is_success() {
            return true;
        }
        if code == 404 || code == 405 {
            if let Ok(root_resp) = client
                .get(clean_base)
                .timeout(Duration::from_secs(2))
                .send()
                .await
            {
                return root_resp.status().is_success();
            }
        }
    }
    false
}

pub async fn transcribe_samples_async(
    base_url: &str,
    samples_16k: &[f32],
    language: &str,
    prompt: &str,
) -> Result<String, String> {
    let client = shared_whisper_client()?;
    let wav_bytes = encode_wav_16k_mono_pcm16(samples_16k);
    let (content_type, body) = build_multipart_inference_body(&wav_bytes, language, prompt);
    let url = format!("{}/inference", base_url.trim().trim_end_matches('/'));

    let resp = client
        .post(&url)
        .header("Content-Type", content_type)
        .body(body)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| format!("Whisper 服务请求失败: {e}"))?;

    let status = resp.status();
    let resp_text = resp
        .text()
        .await
        .map_err(|e| format!("读取 Whisper 响应失败: {e}"))?;

    if !status.is_success() {
        return Err(format!(
            "Whisper 服务返回 HTTP {}: {}",
            status.as_u16(),
            resp_text.trim()
        ));
    }

    let raw_text = serde_json::from_str::<WhisperJsonResponse>(&resp_text)
        .map(|parsed| parsed.text)
        .unwrap_or(resp_text);
    Ok(clean_whisper_transcript(&raw_text))
}

pub fn transcribe_samples_sync(
    base_url: &str,
    samples_16k: &[f32],
    language: &str,
    prompt: &str,
) -> Result<String, String> {
    tauri::async_runtime::block_on(transcribe_samples_async(
        base_url,
        samples_16k,
        language,
        prompt,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_encoder_produces_valid_riff_header_and_pcm16_samples() {
        let samples = [0.0_f32, 1.0, -1.0, 0.5];
        let wav = encode_wav_16k_mono_pcm16(&samples);
        assert_eq!(wav.len(), 44 + 8);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()), 8);
        assert_eq!(i16::from_le_bytes(wav[44..46].try_into().unwrap()), 0);
        assert_eq!(i16::from_le_bytes(wav[46..48].try_into().unwrap()), 32767);
        assert_eq!(i16::from_le_bytes(wav[48..50].try_into().unwrap()), -32767);
    }

    #[test]
    fn build_whisper_initial_prompt_anchors_simplified_zh_and_caps_length() {
        let user_hw = vec![
            "ShionType <= 时音".to_string(),
            "Claude <= 克劳德".to_string(),
            "自定义术语A".to_string(),
            "自定义术语B".to_string(),
        ];
        let prompt = build_whisper_initial_prompt(&user_hw, Some("Cursor · main.rs"));
        assert!(prompt.starts_with("简体中文普通话。常用专有名词："));
        assert!(prompt.contains("ShionType、Claude、自定义术语A、自定义术语B"));
        assert!(prompt.contains("ChatGPT"));
        assert!(prompt.contains("Kimi"));
        assert!(prompt.contains("。当前窗口：Cursor · main.rs"));

        let many: Vec<String> = (0..60).map(|i| format!("LongHotwordTerm{i}")).collect();
        let capped = build_whisper_initial_prompt(&many, Some("VS Code"));
        assert!(capped.chars().count() <= 220);
    }

    #[test]
    fn build_multipart_inference_body_formats_fields_and_wav() {
        let wav = encode_wav_16k_mono_pcm16(&[0.0, 0.25]);
        let (ct, body) = build_multipart_inference_body(&wav, "zh", "简体中文普通话。");
        assert!(ct.contains("multipart/form-data; boundary="));
        let body_lossy = String::from_utf8_lossy(&body);
        assert!(body_lossy.contains("name=\"file\"; filename=\"audio.wav\""));
        assert!(body_lossy.contains("name=\"response_format\"\r\n\r\njson"));
        assert!(body_lossy.contains("name=\"language\"\r\n\r\nzh"));
        assert!(body_lossy.contains("name=\"prompt\"\r\n\r\n简体中文普通话。"));
        assert!(body.ends_with(format!("--{MULTIPART_BOUNDARY}--\r\n").as_bytes()));
    }

    #[test]
    fn clean_whisper_transcript_filters_silence_hallucinations_and_keeps_speech() {
        assert_eq!(clean_whisper_transcript(" [BLANK_AUDIO] "), "");
        assert_eq!(clean_whisper_transcript("谢谢观看。"), "");
        assert_eq!(clean_whisper_transcript("Thanks for watching!"), "");
        assert_eq!(clean_whisper_transcript("字幕由某社区提供"), "");
        assert_eq!(
            clean_whisper_transcript("  比如 ChatGPT、\nClaude 模型以及 Kimi 模型  "),
            "比如 ChatGPT、 Claude 模型以及 Kimi 模型"
        );
    }

    #[test]
    fn build_whisper_server_args_respects_gpu_and_flash_attn() {
        let model = Path::new("models/asr/whisper/ggml-large-v3-turbo-q5_0.bin");
        let gpu_fa = build_whisper_server_args(model, 18082, true, 6, true);
        assert!(gpu_fa.contains(&"18082".to_string()));
        assert!(gpu_fa.contains(&"-fa".to_string()));
        assert!(!gpu_fa.contains(&"-ng".to_string()));

        let cpu_plain = build_whisper_server_args(model, 18082, false, 6, false);
        assert!(cpu_plain.contains(&"-ng".to_string()));
        assert!(!cpu_plain.contains(&"-fa".to_string()));
    }

    #[test]
    fn make_whisper_cli_model_arg_avoids_non_ascii_parent_dirs() {
        let root = if cfg!(target_os = "windows") {
            PathBuf::from(r"D:\")
        } else {
            PathBuf::from("/")
        }
        .join("测试目录")
        .join("中文路径")
        .join("shion-type-models");
        let bin_dir = root.join("bin").join("whisper-server");
        let model_path = root
            .join("asr")
            .join("whisper")
            .join("ggml-large-v3-turbo-q5_0.bin");
        let arg = make_whisper_cli_model_arg(&bin_dir, &model_path);
        assert!(arg.is_ascii());
        let expected = PathBuf::from("..")
            .join("..")
            .join("asr")
            .join("whisper")
            .join("ggml-large-v3-turbo-q5_0.bin")
            .to_string_lossy()
            .into_owned();
        assert_eq!(arg, expected);
    }
}
