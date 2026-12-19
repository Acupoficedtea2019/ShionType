use crate::domain::llama_binary_name;
use crate::infra::audio_capture::encode_wav_16k_mono_pcm16;
use crate::infra::paths::resolve_workspace_or_exe_path;
use crate::infra::sidecar::{resolve_bin_dir, SidecarLaunchSpec, SidecarProcess};
use crate::whisper_server::make_whisper_cli_model_arg;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Deserialize;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Qwen3GgufPaths {
    pub model_path: PathBuf,
    pub mmproj_path: PathBuf,
}

fn normalize_qwen3_variant(variant: &str) -> Option<&'static str> {
    match variant.trim().to_ascii_lowercase().as_str() {
        "0.6b" | "06b" | "qwen3_asr_06b" => Some("0.6b"),
        "1.7b" | "17b" | "qwen3_asr_17b" => Some("1.7b"),
        _ => None,
    }
}

fn is_valid_gguf_file(path: &Path, min_bytes: u64) -> bool {
    path.is_file()
        && fs::metadata(path)
            .map(|m| m.len() >= min_bytes)
            .unwrap_or(false)
}

fn scan_gguf_pair(dir: &Path, norm_variant: &str, min_bytes: u64) -> Option<Qwen3GgufPaths> {
    let entries = fs::read_dir(dir).ok()?;
    let mut model_candidates: Vec<(bool, PathBuf)> = Vec::new();
    let mut mmproj_candidates: Vec<(bool, PathBuf)> = Vec::new();

    for entry in entries.flatten() {
        let path = entry.path();
        if !is_valid_gguf_file(&path, min_bytes) {
            continue;
        }
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        if !lower.ends_with(".gguf") {
            continue;
        }
        let prefer_q8 = lower.contains("q8_0");
        if lower.starts_with("mmproj-") {
            mmproj_candidates.push((prefer_q8, path));
        } else if lower.contains(norm_variant) {
            model_candidates.push((prefer_q8, path));
        }
    }

    model_candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    mmproj_candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let (_, model_path) = model_candidates.into_iter().next()?;
    let (_, mmproj_path) = mmproj_candidates.into_iter().next()?;
    Some(Qwen3GgufPaths {
        model_path,
        mmproj_path,
    })
}

pub fn resolve_qwen3_asr_gguf_files(asr_dir: &Path, variant: &str) -> Option<Qwen3GgufPaths> {
    resolve_qwen3_asr_gguf_files_with_min(asr_dir, variant, 1_000_000)
}

fn resolve_qwen3_asr_gguf_files_with_min(
    asr_dir: &Path,
    variant: &str,
    min_bytes: u64,
) -> Option<Qwen3GgufPaths> {
    let norm = normalize_qwen3_variant(variant)?;
    let candidates = [
        asr_dir.join(format!("qwen3-asr-{norm}-gguf")),
        asr_dir.join(format!("qwen3-asr-{norm}")),
    ];
    for dir in candidates {
        if dir.is_dir() {
            if let Some(pair) = scan_gguf_pair(&dir, norm, min_bytes) {
                return Some(pair);
            }
        }
    }
    None
}

pub fn resolve_llama_server_for_asr(asr_dir: &Path) -> Option<PathBuf> {
    let bin_name = llama_binary_name();
    if let Some(parent) = asr_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        let sibling = parent.join("bin").join("llama-server").join(bin_name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    let fallback = resolve_workspace_or_exe_path(&format!("models/bin/llama-server/{bin_name}"));
    fallback.is_file().then_some(fallback)
}

fn allocate_asr_port() -> Result<u16, String> {
    if let Ok(listener) = TcpListener::bind("127.0.0.1:18083") {
        let port = listener
            .local_addr()
            .map_err(|e| format!("读取 Qwen3-ASR 端口失败: {e}"))?
            .port();
        drop(listener);
        return Ok(port);
    }
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("分配 Qwen3-ASR 本地端口失败: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("读取 Qwen3-ASR 临时端口失败: {e}"))?
        .port();
    drop(listener);
    Ok(port)
}

fn check_health_sync(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(400)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(400)));
    if stream
        .write_all(b"GET /health HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .is_err()
    {
        return false;
    }
    let mut buf = [0u8; 256];
    let n = stream.read(&mut buf).unwrap_or(0);
    if n == 0 {
        return false;
    }
    let head = String::from_utf8_lossy(&buf[..n]);
    head.starts_with("HTTP/1.0 200") || head.starts_with("HTTP/1.1 200")
}

#[derive(Deserialize)]
struct ChatCompletionsResp {
    #[serde(default)]
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    #[serde(default)]
    message: ChatMsg,
}

#[derive(Deserialize, Default)]
struct ChatMsg {
    #[serde(default)]
    content: Option<String>,
}

fn decode_http_response_text(raw_bytes: &[u8]) -> Result<(u16, String), String> {
    let header_end = raw_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "Qwen3-ASR 服务返回了无效 HTTP 响应".to_string())?;
    let headers_str = String::from_utf8_lossy(&raw_bytes[..header_end]);
    let status_line = headers_str.lines().next().unwrap_or_default();
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    let body_bytes = &raw_bytes[header_end + 4..];

    let is_chunked = headers_str
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked");
    let body = if is_chunked {
        let decoded = decode_chunked_body(body_bytes)?;
        String::from_utf8_lossy(&decoded).into_owned()
    } else {
        String::from_utf8_lossy(body_bytes).into_owned()
    };

    let parsed = serde_json::from_str::<ChatCompletionsResp>(&body)
        .ok()
        .and_then(|r| r.choices.into_iter().next())
        .and_then(|c| c.message.content)
        .unwrap_or(body);
    Ok((status_code, parsed))
}

fn decode_chunked_body(mut bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let Some(crlf) = bytes.windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = std::str::from_utf8(&bytes[..crlf])
            .map_err(|e| format!("解析 HTTP 分块大小失败: {e}"))?;
        let hex_part = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|e| format!("无效 HTTP 分块长度 '{hex_part}': {e}"))?;
        bytes = &bytes[crlf + 2..];
        if chunk_len == 0 {
            break;
        }
        let take = chunk_len.min(bytes.len());
        out.extend_from_slice(&bytes[..take]);
        bytes = &bytes[take..];
        if bytes.starts_with(b"\r\n") {
            bytes = &bytes[2..];
        }
    }
    Ok(out)
}

pub struct Qwen3GgufBackend {
    _process: SidecarProcess,
    port: u16,
    pub accel_label: String,
    request_lock: Mutex<()>,
}

impl Qwen3GgufBackend {
    pub fn try_spawn(asr_dir: &Path, variant: &str) -> Result<Self, String> {
        let norm = normalize_qwen3_variant(variant)
            .ok_or_else(|| format!("不支持的 Qwen3-ASR GGUF 规格: {variant}"))?;
        let paths = resolve_qwen3_asr_gguf_files(asr_dir, norm)
            .ok_or_else(|| format!("未找到 Qwen3-ASR {norm} GGUF 模型文件"))?;
        let bin = resolve_llama_server_for_asr(asr_dir)
            .ok_or_else(|| "未找到用于 Qwen3-ASR 加速的 llama-server 可执行文件".to_string())?;

        let bin_dir = resolve_bin_dir(&bin);
        let model_arg = make_whisper_cli_model_arg(&bin_dir, &paths.model_path);
        let mmproj_arg = make_whisper_cli_model_arg(&bin_dir, &paths.mmproj_path);
        let port = allocate_asr_port()?;

        let threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8)
            .clamp(4, 12);

        let (use_gpu, accel_label) = {
            #[cfg(target_os = "macos")]
            {
                (true, "Metal GPU".to_string())
            }
            #[cfg(not(target_os = "macos"))]
            {
                if bin_dir.join("ggml-cuda.dll").is_file() || bin_dir.join("libggml-cuda.so").is_file()
                {
                    (true, "CUDA GPU".to_string())
                } else if bin_dir.join("ggml-vulkan.dll").is_file()
                    || bin_dir.join("libggml-vulkan.so").is_file()
                {
                    (true, "Vulkan GPU".to_string())
                } else {
                    (false, format!("CPU {threads}T"))
                }
            }
        };

        let mut args = vec![
            "-m".to_string(),
            model_arg,
            "--mmproj".to_string(),
            mmproj_arg,
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            port.to_string(),
            "-ngl".to_string(),
            if use_gpu { "99" } else { "0" }.to_string(),
            "-c".to_string(),
            "2048".to_string(),
            "-np".to_string(),
            "1".to_string(),
        ];
        if !use_gpu {
            args.push("-t".to_string());
            args.push(threads.to_string());
        }

        let spec = SidecarLaunchSpec {
            label: format!("qwen3-asr-{norm}"),
            binary: bin,
            working_dir: Some(bin_dir.clone()),
            args,
            log_path: bin_dir.join(format!("qwen3-asr-{norm}.log")),
            merge_stdout_to_log: true,
            startup_grace: Duration::from_millis(250),
            fallback_log_patterns: Vec::new(),
            macos_dyld_dir: Some(bin_dir),
        };

        let mut proc = SidecarProcess::spawn_profiles(
            &[spec],
            &format!("Qwen3-ASR {norm} GGUF 加速服务启动失败"),
            None,
        )?;

        for _ in 0..160 {
            if check_health_sync(port) {
                return Ok(Self {
                    _process: proc,
                    port,
                    accel_label,
                    request_lock: Mutex::new(()),
                });
            }
            if !proc.is_alive() {
                return Err(format!("Qwen3-ASR {norm} GGUF 服务启动过程中意外退出"));
            }
            std::thread::sleep(Duration::from_millis(150));
        }

        Err(format!("等待 Qwen3-ASR {norm} GGUF 服务就绪超时"))
    }

    pub fn transcribe_16k(
        &self,
        samples_16k: &[f32],
        _language_opt: Option<&str>,
    ) -> Result<String, String> {
        if samples_16k.len() < 1600 {
            return Ok(String::new());
        }
        let mut peak = 0.0_f32;
        let mut sq_sum = 0.0_f64;
        for &s in samples_16k {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
            let d = s as f64;
            sq_sum += d * d;
        }
        let rms = (sq_sum / samples_16k.len() as f64).sqrt() as f32;
        if peak < 0.010 || rms < 0.0020 {
            return Ok(String::new());
        }
        let wav_bytes = encode_wav_16k_mono_pcm16(samples_16k);
        let wav_b64 = STANDARD.encode(&wav_bytes);
        let secs = samples_16k.len() / 16_000;
        let max_tokens = ((secs.max(4) * 18) + 96).clamp(128, 768);

        let payload = serde_json::json!({
            "messages": [{
                "role": "user",
                "content": [{
                    "type": "input_audio",
                    "input_audio": {
                        "data": wav_b64,
                        "format": "wav"
                    }
                }]
            }],
            "temperature": 0.0,
            "cache_prompt": false,
            "max_tokens": max_tokens
        });
        let body_bytes =
            serde_json::to_vec(&payload).map_err(|e| format!("序列化音频请求失败: {e}"))?;

        let _guard = self
            .request_lock
            .lock()
            .map_err(|_| "qwen3-asr gguf request lock poisoned".to_string())?;

        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
            .map_err(|e| format!("连接 Qwen3-ASR 服务失败: {e}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(35)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

        let header = format!(
            "POST /v1/chat/completions HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.port,
            body_bytes.len()
        );
        stream
            .write_all(header.as_bytes())
            .and_then(|_| stream.write_all(&body_bytes))
            .map_err(|e| format!("发送 Qwen3-ASR 推理请求失败: {e}"))?;

        let mut resp_bytes = Vec::with_capacity(2048);
        stream
            .read_to_end(&mut resp_bytes)
            .map_err(|e| format!("读取 Qwen3-ASR 推理响应失败: {e}"))?;

        let (status, content) = decode_http_response_text(&resp_bytes)?;
        if !(200..300).contains(&status) {
            return Err(format!("Qwen3-ASR 服务返回 HTTP {status}: {content}"));
        }

        let sanitized = crate::domain::sanitize_asr_raw_output(&content);
        Ok(crate::domain::collapse_repetition_loops(&sanitized)
            .trim()
            .to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_qwen3_asr_gguf_files_discovers_q8_pair_and_rejects_incomplete() {
        let base = std::env::temp_dir().join(format!(
            "shion_type_qwen3_gguf_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let dir06 = base.join("qwen3-asr-0.6b-gguf");
        fs::create_dir_all(&dir06).unwrap();

        let m_dummy = vec![1u8; 32];
        fs::write(dir06.join("Qwen3-ASR-0.6B-Q8_0.gguf"), &m_dummy).unwrap();
        assert!(resolve_qwen3_asr_gguf_files_with_min(&base, "0.6b", 16).is_none());

        fs::write(dir06.join("mmproj-Qwen3-ASR-0.6B-Q8_0.gguf"), &m_dummy).unwrap();
        let found = resolve_qwen3_asr_gguf_files_with_min(&base, "0.6b", 16).unwrap();
        assert_eq!(
            found.model_path.file_name().and_then(|s| s.to_str()),
            Some("Qwen3-ASR-0.6B-Q8_0.gguf")
        );
        assert_eq!(
            found.mmproj_path.file_name().and_then(|s| s.to_str()),
            Some("mmproj-Qwen3-ASR-0.6B-Q8_0.gguf")
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn decode_http_response_text_handles_plain_and_chunked_json() {
        let plain = b"HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{\"choices\":[{\"message\":{\"content\":\"\xE4\xBD\xA0\xE5\xA5\xBD\"}}]}";
        let (code, text) = decode_http_response_text(plain).unwrap();
        assert_eq!(code, 200);
        assert_eq!(text, "你好");

        let json_body = "{\"choices\":[{\"message\":{\"content\":\"hello world\"}}]}";
        let chunked = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
            json_body.len(),
            json_body
        );
        let (code2, text2) = decode_http_response_text(chunked.as_bytes()).unwrap();
        assert_eq!(code2, 200);
        assert_eq!(text2, "hello world");
    }
}
