use crate::domain::llama_binary_name;
use crate::infra::audio_capture::encode_wav_16k_mono_pcm16;
use crate::infra::paths::resolve_workspace_or_exe_path;
use crate::infra::sidecar::{resolve_bin_dir, SidecarLaunchSpec, SidecarProcess};
use crate::whisper_server::make_whisper_cli_model_arg;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Deserialize;
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub const DEFAULT_OMNI_ASR_MODEL: &str = "Qwen/Qwen3-ASR-1.7B";
const OMNI_KEYTERMS_MAX_ITEMS: usize = 20;
const OMNI_KEYTERM_MAX_CHARS: usize = 30;
const MIN_GGUF_BYTES: u64 = 1_000_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Qwen3GgufPaths {
    pub model_path: PathBuf,
    pub mmproj_path: PathBuf,
    pub draft_path: Option<PathBuf>,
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
    let mut draft_candidates: Vec<(bool, bool, PathBuf)> = Vec::new();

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
        } else if lower.contains("dflash") || lower.contains("draft") {
            let prefer_dflash = lower.contains("dflash");
            draft_candidates.push((prefer_dflash, prefer_q8, path));
        } else if lower.contains(norm_variant) {
            model_candidates.push((prefer_q8, path));
        }
    }

    model_candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    mmproj_candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    draft_candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let (_, model_path) = model_candidates.into_iter().next()?;
    let (_, mmproj_path) = mmproj_candidates.into_iter().next()?;
    let draft_path = draft_candidates.into_iter().next().map(|(_, _, p)| p);
    Some(Qwen3GgufPaths {
        model_path,
        mmproj_path,
        draft_path,
    })
}

pub fn resolve_qwen3_asr_gguf_files(asr_dir: &Path, variant: &str) -> Option<Qwen3GgufPaths> {
    resolve_qwen3_asr_gguf_files_with_min(asr_dir, variant, MIN_GGUF_BYTES)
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

pub fn resolve_sglang_omni_mlx_binary(asr_dir: &Path) -> Option<PathBuf> {
    let bin_names: &[&str] = if cfg!(target_os = "windows") {
        &["qwen3_asr_server.exe", "qwen3_asr_server"]
    } else {
        &["qwen3_asr_server"]
    };
    if let Some(parent) = asr_dir.parent().filter(|p| !p.as_os_str().is_empty()) {
        for bin_name in bin_names {
            let sibling = parent.join("bin").join("sglang-omni-mlx").join(bin_name);
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    for bin_name in bin_names {
        let fallback =
            resolve_workspace_or_exe_path(&format!("models/bin/sglang-omni-mlx/{bin_name}"));
        if fallback.is_file() {
            return Some(fallback);
        }
    }
    None
}

pub fn resolve_qwen3_asr_dflash_dir(asr_dir: &Path, variant: &str) -> Option<PathBuf> {
    let norm = normalize_qwen3_variant(variant)?;
    let dir = asr_dir.join(format!("qwen3-asr-{norm}-dflash"));
    let non_empty = dir.is_dir()
        && fs::read_dir(&dir)
            .ok()
            .and_then(|mut it| it.next())
            .is_some();
    non_empty.then_some(dir)
}

pub fn resolve_qwen3_asr_mlx_dir(asr_dir: &Path, variant: &str) -> Option<PathBuf> {
    let norm = normalize_qwen3_variant(variant)?;
    let mlx_dir = asr_dir.join(format!("qwen3-asr-{norm}-mlx"));
    if mlx_dir.is_dir()
        && fs::read_dir(&mlx_dir)
            .ok()
            .and_then(|mut it| it.next())
            .is_some()
    {
        return Some(mlx_dir);
    }
    let generic_dir = asr_dir.join(format!("qwen3-asr-{norm}"));
    if generic_dir.is_dir() && generic_dir.join("config.json").is_file() {
        return Some(generic_dir);
    }
    None
}

fn allocate_port_prefer(preferred: u16) -> Result<u16, String> {
    if let Ok(listener) = TcpListener::bind(("127.0.0.1", preferred)) {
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

fn allocate_asr_port() -> Result<u16, String> {
    allocate_port_prefer(18083)
}

fn is_below_silence_floor(samples_16k: &[f32]) -> bool {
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
    peak < 0.010 || rms < 0.0020
}

fn format_host_header(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

pub fn parse_http_base_url(base_url: &str) -> Result<(String, u16, String), String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err("sglang-omni 服务地址不能为空".to_string());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("sglang-omni 服务地址包含非法空白或控制字符".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Err(
            "sglang-omni 同步客户端暂不支持 https://，请改用本地或内网 http:// 地址".to_string(),
        );
    }
    if !lower.starts_with("http://") {
        return Err("sglang-omni 服务地址须以 http:// 开头".to_string());
    }
    let rest = &trimmed["http://".len()..];
    let (authority, raw_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, ""),
    };
    if authority.is_empty() {
        return Err("sglang-omni 服务地址缺少主机名".to_string());
    }

    let (host, port) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some(close_idx) = after_open.find(']') else {
            return Err("sglang-omni IPv6 地址格式无效".to_string());
        };
        let ipv6_host = &after_open[..close_idx];
        if ipv6_host.is_empty() {
            return Err("sglang-omni IPv6 主机名为空".to_string());
        }
        let tail = &after_open[close_idx + 1..];
        let port = if tail.is_empty() {
            80
        } else if let Some(port_str) = tail.strip_prefix(':') {
            let p = port_str
                .parse::<u16>()
                .map_err(|_| format!("无效端口: {port_str}"))?;
            if p == 0 {
                return Err("端口不能为 0".to_string());
            }
            p
        } else {
            return Err(format!("无效主机地址: {authority}"));
        };
        (ipv6_host.to_string(), port)
    } else if let Some((h, port_str)) = authority.rsplit_once(':') {
        if h.is_empty() {
            return Err("sglang-omni 服务地址缺少主机名".to_string());
        }
        let p = port_str
            .parse::<u16>()
            .map_err(|_| format!("无效端口: {port_str}"))?;
        if p == 0 {
            return Err("端口不能为 0".to_string());
        }
        (h.to_string(), p)
    } else {
        (authority.to_string(), 80)
    };

    let mut base_path = raw_path.trim_end_matches('/').to_string();
    if let Some(stripped) = base_path.strip_suffix("/v1") {
        base_path = stripped.trim_end_matches('/').to_string();
    }
    Ok((host, port, base_path))
}

pub fn normalize_keyterms_for_omni(hotwords: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for canonical in crate::hotwords::extract_canonical_hotwords(hotwords) {
        let cleaned = canonical
            .replace(['\0', '\r', '\n'], " ")
            .trim()
            .chars()
            .take(OMNI_KEYTERM_MAX_CHARS)
            .collect::<String>()
            .trim()
            .to_string();
        if cleaned.is_empty() {
            continue;
        }
        if seen.insert(cleaned.to_lowercase()) {
            out.push(cleaned);
            if out.len() >= OMNI_KEYTERMS_MAX_ITEMS {
                break;
            }
        }
    }
    out
}

fn sanitize_multipart_value(value: &str) -> String {
    value.replace(['\0', '\r', '\n'], " ").trim().to_string()
}

pub fn build_multipart_transcription_body(
    wav_bytes: &[u8],
    model: &str,
    language: Option<&str>,
    keyterms: &[String],
) -> (String, Vec<u8>) {
    let mut boundary = "----ShionTypeOmniBoundary7d3f9a1c".to_string();
    while wav_bytes
        .windows(boundary.len())
        .any(|w| w == boundary.as_bytes())
    {
        boundary.push('x');
    }

    let model_clean = sanitize_multipart_value(model);
    let effective_model = if model_clean.is_empty() {
        DEFAULT_OMNI_ASR_MODEL
    } else {
        model_clean.as_str()
    };

    let mut body = Vec::with_capacity(wav_bytes.len() + 512);
    let push_text_field = |buf: &mut Vec<u8>, name: &str, val: &str| {
        buf.extend_from_slice(b"--");
        buf.extend_from_slice(boundary.as_bytes());
        buf.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        buf.extend_from_slice(name.as_bytes());
        buf.extend_from_slice(b"\"\r\n\r\n");
        buf.extend_from_slice(val.as_bytes());
        buf.extend_from_slice(b"\r\n");
    };

    // File field
    body.extend_from_slice(b"--");
    body.extend_from_slice(boundary.as_bytes());
    body.extend_from_slice(
        b"\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n",
    );
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(b"\r\n");

    push_text_field(&mut body, "model", effective_model);

    if let Some(raw_lang) = language {
        let lang = sanitize_multipart_value(raw_lang);
        if !lang.is_empty() && !lang.eq_ignore_ascii_case("auto") {
            push_text_field(&mut body, "language", &lang);
        }
    }

    let non_empty_terms: Vec<String> = keyterms
        .iter()
        .map(|s| sanitize_multipart_value(s))
        .filter(|s| !s.is_empty())
        .collect();
    if !non_empty_terms.is_empty() {
        if let Ok(json_arr) = serde_json::to_string(&non_empty_terms) {
            push_text_field(&mut body, "keyterms", &json_arr);
        }
    }

    body.extend_from_slice(b"--");
    body.extend_from_slice(boundary.as_bytes());
    body.extend_from_slice(b"--\r\n");

    (format!("multipart/form-data; boundary={boundary}"), body)
}

#[derive(Deserialize)]
struct OmniTranscriptionResp {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

pub fn decode_omni_transcription_json(body: &str) -> Result<String, String> {
    let parsed: OmniTranscriptionResp = serde_json::from_str(body)
        .map_err(|e| format!("解析 sglang-omni JSON 响应失败: {e}"))?;
    if let Some(text) = parsed.text {
        return Ok(text);
    }
    if let Some(err) = parsed.error {
        return Err(format!("sglang-omni 服务返回错误: {err}"));
    }
    Err("sglang-omni 响应缺少 text 字段".to_string())
}

#[derive(Deserialize)]
struct OpenAiModelsResp {
    #[serde(default)]
    data: Vec<OpenAiModelItem>,
}

#[derive(Deserialize)]
struct OpenAiModelItem {
    #[serde(default)]
    id: String,
}

fn connect_tcp_endpoint(
    host: &str,
    port: u16,
    connect_timeout: Duration,
    read_timeout: Duration,
    write_timeout: Duration,
) -> Result<TcpStream, String> {
    let addrs: Vec<SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("解析地址 {host}:{port} 失败: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("无法解析主机地址: {host}:{port}"));
    }
    let mut last_err = String::new();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, connect_timeout) {
            Ok(stream) => {
                let _ = stream.set_read_timeout(Some(read_timeout));
                let _ = stream.set_write_timeout(Some(write_timeout));
                return Ok(stream);
            }
            Err(e) => {
                last_err = e.to_string();
            }
        }
    }
    Err(format!("连接 {host}:{port} 失败: {last_err}"))
}

fn http_get_sync(
    host: &str,
    port: u16,
    path: &str,
    connect_timeout: Duration,
    io_timeout: Duration,
) -> Result<(u16, String), String> {
    let mut stream = connect_tcp_endpoint(host, port, connect_timeout, io_timeout, io_timeout)?;
    let host_hdr = format_host_header(host, port);
    let req = format!("GET {path} HTTP/1.0\r\nHost: {host_hdr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("发送 HTTP GET {path} 失败: {e}"))?;
    let mut resp = Vec::with_capacity(1024);
    stream
        .read_to_end(&mut resp)
        .map_err(|e| format!("读取 HTTP GET {path} 响应失败: {e}"))?;
    decode_http_response_raw(&resp)
}

pub fn probe_sglang_omni_endpoint(base_url: &str, model: &str) -> Result<String, String> {
    let (host, port, base_path) = parse_http_base_url(base_url)?;
    let connect_timeout = Duration::from_secs(2);
    let io_timeout = Duration::from_secs(2);
    let health_path = format!("{base_path}/health");
    let models_path = format!("{base_path}/v1/models");

    let health_ok = http_get_sync(&host, port, &health_path, connect_timeout, io_timeout)
        .map(|(code, _)| (200..300).contains(&code))
        .unwrap_or(false);

    let models_res = http_get_sync(&host, port, &models_path, connect_timeout, io_timeout);
    let target_model = model.trim();
    match models_res {
        Ok((code, body)) if (200..300).contains(&code) => {
            let ids: Vec<String> = serde_json::from_str::<OpenAiModelsResp>(&body)
                .map(|r| {
                    r.data
                        .into_iter()
                        .map(|m| m.id)
                        .filter(|id| !id.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            if !target_model.is_empty() && ids.iter().any(|id| id == target_model) {
                Ok(format!(
                    "已连接 sglang-omni（{host}:{port}），模型 {target_model} 可用"
                ))
            } else if !ids.is_empty() {
                let preview = ids
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、");
                Ok(format!(
                    "已连接 sglang-omni（{host}:{port}），在线模型：{preview}"
                ))
            } else {
                Ok(format!("已连接 sglang-omni（{host}:{port}），服务在线"))
            }
        }
        Ok((code, _)) if health_ok => Ok(format!(
            "已连接 sglang-omni（{host}:{port}），/health 正常（/v1/models HTTP {code}）"
        )),
        Err(_) if health_ok => Ok(format!("已连接 sglang-omni（{host}:{port}），/health 正常")),
        Ok((code, _)) => Err(format!(
            "无法确认 sglang-omni 服务（{host}:{port}）：/v1/models 返回 HTTP {code}"
        )),
        Err(e) => Err(format!("无法连接 sglang-omni（{host}:{port}）：{e}")),
    }
}

pub struct SglangOmniAsrClient {
    _process: Option<SidecarProcess>,
    host: String,
    port: u16,
    base_path: String,
    model: String,
    pub accel_label: String,
    request_lock: Mutex<()>,
}

impl SglangOmniAsrClient {
    pub fn connect_remote(base_url: &str, model: &str) -> Result<Self, String> {
        let (host, port, base_path) = parse_http_base_url(base_url)?;
        let _ = probe_sglang_omni_endpoint(base_url, model)?;
        let effective_model = if model.trim().is_empty() {
            DEFAULT_OMNI_ASR_MODEL.to_string()
        } else {
            model.trim().to_string()
        };
        Ok(Self {
            _process: None,
            host,
            port,
            base_path,
            model: effective_model,
            accel_label: "sglang-omni".to_string(),
            request_lock: Mutex::new(()),
        })
    }

    pub fn try_spawn_mlx(asr_dir: &Path, variant: &str) -> Result<Self, String> {
        let norm = normalize_qwen3_variant(variant)
            .ok_or_else(|| format!("不支持的 Qwen3-ASR MLX 规格: {variant}"))?;
        let bin = resolve_sglang_omni_mlx_binary(asr_dir)
            .ok_or_else(|| "未找到 sglang-omni-mlx qwen3_asr_server 可执行文件".to_string())?;
        let bin_dir = resolve_bin_dir(&bin);
        let mlx_dir = resolve_qwen3_asr_mlx_dir(asr_dir, norm);
        let dflash_dir = resolve_qwen3_asr_dflash_dir(asr_dir, norm);
        let port = allocate_port_prefer(18084)?;
        let model_id = if norm == "0.6b" {
            "Qwen/Qwen3-ASR-0.6B".to_string()
        } else {
            DEFAULT_OMNI_ASR_MODEL.to_string()
        };

        let mut base_args = vec![
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            port.to_string(),
        ];
        if let Some(ref dir) = mlx_dir {
            base_args.push("--model-path".to_string());
            base_args.push(dir.to_string_lossy().into_owned());
        }

        let plain_log = bin_dir.join(format!("sglang-omni-mlx-{norm}.log"));
        let dflash_log = bin_dir.join(format!("sglang-omni-mlx-{norm}-dflash.log"));
        let _ = fs::remove_file(&plain_log);
        let _ = fs::remove_file(&dflash_log);

        let mut specs = Vec::new();
        if let Some(ref draft_dir) = dflash_dir {
            let mut dflash_args = base_args.clone();
            dflash_args.push("--draft-model-path".to_string());
            dflash_args.push(draft_dir.to_string_lossy().into_owned());
            specs.push(SidecarLaunchSpec {
                label: format!("sglang-omni-mlx-{norm}-dflash"),
                binary: bin.clone(),
                working_dir: Some(bin_dir.clone()),
                args: dflash_args,
                log_path: dflash_log.clone(),
                merge_stdout_to_log: true,
                startup_grace: Duration::from_millis(250),
                fallback_log_patterns: vec!["--draft-model-path".to_string(), "draft".to_string()],
                macos_dyld_dir: Some(bin_dir.clone()),
            });
        }
        specs.push(SidecarLaunchSpec {
            label: format!("sglang-omni-mlx-{norm}"),
            binary: bin,
            working_dir: Some(bin_dir.clone()),
            args: base_args,
            log_path: plain_log.clone(),
            merge_stdout_to_log: true,
            startup_grace: Duration::from_millis(250),
            fallback_log_patterns: Vec::new(),
            macos_dyld_dir: Some(bin_dir),
        });

        let mut proc = SidecarProcess::spawn_profiles(
            &specs,
            &format!("sglang-omni MLX ({norm}) 服务启动失败"),
            None,
        )?;
        let dflash_active = dflash_dir.is_some() && dflash_log.exists() && !plain_log.exists();
        let accel_label = if dflash_active {
            "MLX · DFlash".to_string()
        } else {
            "MLX".to_string()
        };

        for _ in 0..160 {
            let healthy = http_get_sync(
                "127.0.0.1",
                port,
                "/health",
                Duration::from_millis(400),
                Duration::from_millis(800),
            )
            .map(|(c, _)| (200..300).contains(&c))
            .unwrap_or(false)
                || http_get_sync(
                    "127.0.0.1",
                    port,
                    "/v1/models",
                    Duration::from_millis(400),
                    Duration::from_millis(800),
                )
                .map(|(c, _)| (200..300).contains(&c))
                .unwrap_or(false);
            if healthy {
                return Ok(Self {
                    _process: Some(proc),
                    host: "127.0.0.1".to_string(),
                    port,
                    base_path: String::new(),
                    model: model_id,
                    accel_label,
                    request_lock: Mutex::new(()),
                });
            }
            if !proc.is_alive() {
                return Err(format!("sglang-omni MLX ({norm}) 服务启动过程中意外退出"));
            }
            std::thread::sleep(Duration::from_millis(150));
        }

        Err(format!("等待 sglang-omni MLX ({norm}) 服务就绪超时"))
    }

    pub fn transcribe_16k(
        &self,
        samples_16k: &[f32],
        language_opt: Option<&str>,
        keyterms: &[String],
    ) -> Result<String, String> {
        if samples_16k.len() < 1600 || is_below_silence_floor(samples_16k) {
            return Ok(String::new());
        }
        let wav_bytes = encode_wav_16k_mono_pcm16(samples_16k);
        let normalized_terms = normalize_keyterms_for_omni(keyterms);
        let (content_type, body_bytes) = build_multipart_transcription_body(
            &wav_bytes,
            &self.model,
            language_opt,
            &normalized_terms,
        );

        let _guard = self
            .request_lock
            .lock()
            .map_err(|_| "sglang-omni request lock poisoned".to_string())?;

        let mut stream = connect_tcp_endpoint(
            &self.host,
            self.port,
            Duration::from_secs(2),
            Duration::from_secs(35),
            Duration::from_secs(10),
        )?;
        let host_hdr = format_host_header(&self.host, self.port);
        let path = format!("{}/v1/audio/transcriptions", self.base_path);
        let header = format!(
            "POST {path} HTTP/1.0\r\nHost: {host_hdr}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body_bytes.len()
        );
        stream
            .write_all(header.as_bytes())
            .and_then(|_| stream.write_all(&body_bytes))
            .map_err(|e| format!("发送 sglang-omni 转写请求失败: {e}"))?;

        let mut resp_bytes = Vec::with_capacity(2048);
        stream
            .read_to_end(&mut resp_bytes)
            .map_err(|e| format!("读取 sglang-omni 转写响应失败: {e}"))?;

        let (status, raw_body) = decode_http_response_raw(&resp_bytes)?;
        if !(200..300).contains(&status) {
            return Err(format!("sglang-omni 返回 HTTP {status}: {raw_body}"));
        }

        let text = decode_omni_transcription_json(&raw_body)?;
        let sanitized = crate::domain::sanitize_asr_raw_output(&text);
        Ok(crate::domain::collapse_repetition_loops(&sanitized)
            .trim()
            .to_string())
    }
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

fn decode_http_response_raw(raw_bytes: &[u8]) -> Result<(u16, String), String> {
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
    Ok((status_code, body))
}

fn decode_http_response_text(raw_bytes: &[u8]) -> Result<(u16, String), String> {
    let (status_code, body) = decode_http_response_raw(raw_bytes)?;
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

        let (use_gpu, base_accel_label) = {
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

        let mut base_args = vec![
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
            base_args.push("-t".to_string());
            base_args.push(threads.to_string());
        }

        let plain_log = bin_dir.join(format!("qwen3-asr-{norm}.log"));
        let dflash_log = bin_dir.join(format!("qwen3-asr-{norm}-dflash.log"));
        let _ = fs::remove_file(&plain_log);
        let _ = fs::remove_file(&dflash_log);

        let mut specs = Vec::new();
        let has_draft = paths.draft_path.is_some();
        if let Some(ref draft_path) = paths.draft_path {
            let draft_arg = make_whisper_cli_model_arg(&bin_dir, draft_path);
            let mut dflash_args = base_args.clone();
            dflash_args.push("-md".to_string());
            dflash_args.push(draft_arg);
            specs.push(SidecarLaunchSpec {
                label: format!("qwen3-asr-{norm}-dflash"),
                binary: bin.clone(),
                working_dir: Some(bin_dir.clone()),
                args: dflash_args,
                log_path: dflash_log.clone(),
                merge_stdout_to_log: true,
                startup_grace: Duration::from_millis(250),
                fallback_log_patterns: vec!["-md".to_string(), "draft".to_string()],
                macos_dyld_dir: Some(bin_dir.clone()),
            });
        }
        specs.push(SidecarLaunchSpec {
            label: format!("qwen3-asr-{norm}"),
            binary: bin,
            working_dir: Some(bin_dir.clone()),
            args: base_args,
            log_path: plain_log.clone(),
            merge_stdout_to_log: true,
            startup_grace: Duration::from_millis(250),
            fallback_log_patterns: Vec::new(),
            macos_dyld_dir: Some(bin_dir),
        });

        let mut proc = SidecarProcess::spawn_profiles(
            &specs,
            &format!("Qwen3-ASR {norm} GGUF 加速服务启动失败"),
            None,
        )?;
        let dflash_active = has_draft && dflash_log.exists() && !plain_log.exists();
        let accel_label = if dflash_active {
            format!("{base_accel_label} · DFlash")
        } else {
            base_accel_label
        };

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
        if samples_16k.len() < 1600 || is_below_silence_floor(samples_16k) {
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
        assert!(found.draft_path.is_none());

        fs::write(dir06.join("Qwen3-ASR-0.6B-DFlash-Q8_0.gguf"), &m_dummy).unwrap();
        let found_draft = resolve_qwen3_asr_gguf_files_with_min(&base, "0.6b", 16).unwrap();
        assert_eq!(
            found_draft.model_path.file_name().and_then(|s| s.to_str()),
            Some("Qwen3-ASR-0.6B-Q8_0.gguf")
        );
        assert_eq!(
            found_draft
                .draft_path
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str()),
            Some("Qwen3-ASR-0.6B-DFlash-Q8_0.gguf")
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn normalize_keyterms_for_omni_strips_aliases_dedups_and_caps() {
        let mut input = vec![
            "Claude <= 克劳德, 可劳德".to_string(),
            "claude".to_string(),
            "   ".to_string(),
            "一个超过三十个字符长度的超级无敌长专业术语测试ABCDEFGHIJKLMNOPQRSTUVWXYZ".to_string(),
        ];
        for i in 0..30 {
            input.push(format!("Term{i:02}"));
        }
        let terms = normalize_keyterms_for_omni(&input);
        assert_eq!(terms.len(), 20);
        assert_eq!(terms[0], "Claude");
        assert!(terms.iter().all(|t| !t.is_empty()));
        assert!(terms.iter().all(|t| !t.contains("<=")));
        assert!(terms.iter().all(|t| t.chars().count() <= 30));
        assert_eq!(terms[1].chars().count(), 30);
    }

    #[test]
    fn build_multipart_transcription_body_formats_fields_and_omits_auto_lang() {
        let wav = b"RIFFfakeWAVEfmt ";
        let keyterms = vec!["ShionType".to_string(), "sglang-omni".to_string()];
        let (ct, body) = build_multipart_transcription_body(
            wav,
            "Qwen/Qwen3-ASR-1.7B",
            Some("auto"),
            &keyterms,
        );
        assert!(ct.starts_with("multipart/form-data; boundary="));
        let boundary = ct.strip_prefix("multipart/form-data; boundary=").unwrap();
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains(&format!("--{boundary}\r\n")));
        assert!(text.contains(&format!("--{boundary}--\r\n")));
        assert!(text.contains("name=\"file\"; filename=\"audio.wav\""));
        assert!(text.contains("Content-Type: audio/wav"));
        assert!(text.contains("name=\"model\"\r\n\r\nQwen/Qwen3-ASR-1.7B"));
        assert!(!text.contains("name=\"language\""));
        assert!(text.contains("name=\"keyterms\"\r\n\r\n[\"ShionType\",\"sglang-omni\"]"));

        let (_ct2, body2) =
            build_multipart_transcription_body(wav, "Qwen/Qwen3-ASR-0.6B", Some("Chinese"), &[]);
        let text2 = String::from_utf8_lossy(&body2);
        assert!(text2.contains("name=\"language\"\r\n\r\nChinese"));
        assert!(!text2.contains("name=\"keyterms\""));
    }

    #[test]
    fn decode_omni_transcription_json_handles_text_and_errors() {
        assert_eq!(
            decode_omni_transcription_json(r#"{"text":"你好世界"}"#).unwrap(),
            "你好世界"
        );
        assert_eq!(
            decode_omni_transcription_json(r#"{"text":""}"#).unwrap(),
            ""
        );
        assert!(decode_omni_transcription_json(r#"{"error":"bad audio"}"#).is_err());
        assert!(decode_omni_transcription_json(r#"<html>error</html>"#).is_err());
        assert!(decode_omni_transcription_json(r#"{}"#).is_err());
    }

    #[test]
    fn parse_http_base_url_normalizes_and_rejects_https_or_invalid() {
        assert_eq!(
            parse_http_base_url("http://127.0.0.1:8000").unwrap(),
            ("127.0.0.1".to_string(), 8000, String::new())
        );
        assert_eq!(
            parse_http_base_url("http://127.0.0.1:8000/v1/").unwrap(),
            ("127.0.0.1".to_string(), 8000, String::new())
        );
        assert_eq!(
            parse_http_base_url("http://localhost:9000/proxy/v1").unwrap(),
            ("localhost".to_string(), 9000, "/proxy".to_string())
        );
        assert_eq!(
            parse_http_base_url("http://[::1]:8080/v1").unwrap(),
            ("::1".to_string(), 8080, String::new())
        );
        assert!(parse_http_base_url("https://127.0.0.1:8000").is_err());
        assert!(parse_http_base_url("ftp://127.0.0.1:8000").is_err());
        assert!(parse_http_base_url("").is_err());
        assert!(parse_http_base_url("http://127.0.0.1:0").is_err());
        assert!(parse_http_base_url("http://127.0.0.1:8000\r\nX: y").is_err());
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
