use crate::asr;
use crate::llm_server::resolve_workspace_or_exe_path;
use crate::state::{
    AppConfig, CloudApiConfig, DownloadMirror, EngineSource, LlmBackend, LlmTier,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DriveInfo {
    pub name: String,
    pub root: String,
    pub free_gb: f64,
    pub total_gb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemHardwareInfo {
    pub os: String,
    pub arch: String,
    pub is_supported_arch: bool,
    pub cpu_name: String,
    pub snapdragon_chipset: Option<String>,
    pub has_snapdragon_npu: bool,
    pub gpu_names: Vec<String>,
    pub has_nvidia: bool,
    pub total_ram_gb: f64,
    pub drives: Vec<DriveInfo>,
    pub default_models_dir: String,
    pub existing_models_dir: Option<String>,
    pub recommended_tier: LlmTier,
    pub recommended_backend: LlmBackend,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupRequest {
    pub models_dir: String,
    pub tier: LlmTier,
    pub backend: LlmBackend,
    pub mirror: DownloadMirror,
    pub custom_mirror_base: String,
    #[serde(default)]
    pub engine_source: EngineSource,
    #[serde(default)]
    pub cloud_api: Option<CloudApiConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupStepProgress {
    pub id: String,
    pub title: String,
    pub status: String,
    pub detail: String,
    pub percent: f64,
    pub downloaded_mb: f64,
    pub total_mb: f64,
    pub speed_mb_s: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupProgressEvent {
    pub overall_percent: f64,
    pub current_step_id: String,
    pub steps: Vec<SetupStepProgress>,
    pub finished: bool,
    pub failed: bool,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierModelSpec {
    pub model_label: &'static str,
    pub hf_repo: &'static str,
    pub filename: &'static str,
    pub size_mb: u64,
}

pub fn tier_spec(tier: LlmTier) -> TierModelSpec {
    match tier {
        LlmTier::Low2B => TierModelSpec {
            model_label: "Qwen3.5-2B",
            hf_repo: "unsloth/Qwen3.5-2B-GGUF",
            filename: "Qwen3.5-2B-Q4_K_M.gguf",
            size_mb: 1222,
        },
        LlmTier::Standard4B => TierModelSpec {
            model_label: "Qwen3.5-4B",
            hf_repo: "unsloth/Qwen3.5-4B-GGUF",
            filename: "Qwen3.5-4B-Q4_K_M.gguf",
            size_mb: 2614,
        },
        LlmTier::High9B => TierModelSpec {
            model_label: "Qwen3.5-9B",
            hf_repo: "unsloth/Qwen3.5-9B-GGUF",
            filename: "Qwen3.5-9B-Q4_K_M.gguf",
            size_mb: 5417,
        },
    }
}

pub fn llama_binary_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "llama-server.exe"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "llama-server"
    }
}

pub const WHISPER_TURBO_HF_REPO: &str = "ggerganov/whisper.cpp";
pub const WHISPER_TURBO_MODEL_FILENAME: &str = "ggml-large-v3-turbo-q5_0.bin";
pub const WHISPER_TURBO_MODEL_MB: f64 = 547.4;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Qwen3AsrFileSpec {
    pub rel_path: &'static str,
    pub modelscope_path: &'static str,
    pub size_mb: f64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Qwen3AsrModelSpec {
    pub variant: &'static str,
    pub dir_name: &'static str,
    pub display_name: &'static str,
    pub modelscope_repo: &'static str,
    pub hf_repo: &'static str,
    pub total_mb: f64,
    pub max_total_len: i32,
    pub max_new_tokens: i32,
    pub files: &'static [Qwen3AsrFileSpec],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Qwen3AsrDownloadProgress {
    pub variant: String,
    pub percent: f64,
    pub downloaded_mb: f64,
    pub total_mb: f64,
    pub speed_mb_s: f64,
    pub detail: String,
    pub finished: bool,
    pub failed: bool,
    pub error_message: Option<String>,
}

const QWEN3_ASR_06B_FILES: &[Qwen3AsrFileSpec] = &[
    Qwen3AsrFileSpec { rel_path: "conv_frontend.onnx", modelscope_path: "model_0.6B/conv_frontend.onnx", size_mb: 42.1 },
    Qwen3AsrFileSpec { rel_path: "encoder.int8.onnx", modelscope_path: "model_0.6B/encoder.int8.onnx", size_mb: 174.0 },
    Qwen3AsrFileSpec { rel_path: "decoder.int8.onnx", modelscope_path: "model_0.6B/decoder.int8.onnx", size_mb: 720.9 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/vocab.json", modelscope_path: "tokenizer/vocab.json", size_mb: 2.6 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/merges.txt", modelscope_path: "tokenizer/merges.txt", size_mb: 1.6 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/tokenizer_config.json", modelscope_path: "tokenizer/tokenizer_config.json", size_mb: 0.02 },
];

const QWEN3_ASR_17B_FILES: &[Qwen3AsrFileSpec] = &[
    Qwen3AsrFileSpec { rel_path: "conv_frontend.onnx", modelscope_path: "model_1.7B/conv_frontend.onnx", size_mb: 45.9 },
    Qwen3AsrFileSpec { rel_path: "encoder.int8.onnx", modelscope_path: "model_1.7B/encoder.int8.onnx", size_mb: 299.7 },
    Qwen3AsrFileSpec { rel_path: "decoder.int8.onnx", modelscope_path: "model_1.7B/decoder.int8.onnx", size_mb: 1943.1 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/vocab.json", modelscope_path: "tokenizer/vocab.json", size_mb: 2.6 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/merges.txt", modelscope_path: "tokenizer/merges.txt", size_mb: 1.6 },
    Qwen3AsrFileSpec { rel_path: "tokenizer/tokenizer_config.json", modelscope_path: "tokenizer/tokenizer_config.json", size_mb: 0.02 },
];

pub fn qwen3_asr_spec(variant: &str) -> Option<Qwen3AsrModelSpec> {
    match variant.trim().to_ascii_lowercase().as_str() {
        "0.6b" | "06b" | "qwen3_asr_06b" => Some(Qwen3AsrModelSpec {
            variant: "0.6b",
            dir_name: "qwen3-asr-0.6b",
            display_name: "Qwen3-ASR 0.6B (INT8)",
            modelscope_repo: "zengshuishui/Qwen3-ASR-onnx",
            hf_repo: "csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25",
            total_mb: 941.2,
            max_total_len: 512,
            max_new_tokens: 128,
            files: QWEN3_ASR_06B_FILES,
        }),
        "1.7b" | "17b" | "qwen3_asr_17b" => Some(Qwen3AsrModelSpec {
            variant: "1.7b",
            dir_name: "qwen3-asr-1.7b",
            display_name: "Qwen3-ASR 1.7B (INT8)",
            modelscope_repo: "zengshuishui/Qwen3-ASR-onnx",
            hf_repo: "thieunv-asilla/sherpa-onnx-qwen3-asr-1.7B-int8",
            total_mb: 2292.9,
            max_total_len: 512,
            max_new_tokens: 128,
            files: QWEN3_ASR_17B_FILES,
        }),
        _ => None,
    }
}

pub fn whisper_binary_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "whisper-server.exe"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "whisper-server"
    }
}

pub fn whisper_windows_archive(use_cuda: bool) -> (&'static str, &'static str, f64) {
    if use_cuda {
        (
            "whisper-bin-win-cuda-12.4.0-x64.zip",
            "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-win-cuda-12.4.0-x64.zip",
            701.5,
        )
    } else {
        (
            "whisper-bin-x64.zip",
            "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip",
            8.7,
        )
    }
}

pub fn macos_llama_archive(arch: &str) -> (&'static str, &'static str, f64) {
    if arch == "aarch64" {
        (
            "llama-b13171-bin-macos-arm64.tar.gz",
            "https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-macos-arm64.tar.gz",
            36.0,
        )
    } else {
        (
            "llama-b13171-bin-macos-x64.tar.gz",
            "https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-macos-x64.tar.gz",
            38.0,
        )
    }
}

pub const GENIEX_INSTALLER_FILENAME: &str = "geniex-cli-setup-windows-arm64-v0.13.0.exe";
pub const GENIEX_INSTALLER_URL: &str = "https://github.com/qualcomm/GenieX/releases/download/v0.13.0/geniex-cli-setup-windows-arm64-v0.13.0.exe";
pub const GENIEX_INSTALLER_MB: f64 = 70.6;
pub const GENIEX_MODEL_ID: &str = "ai-hub-models/Qwen3-4B-Instruct-2507";
pub const GENIEX_DEFAULT_BASE_URL: &str = "http://127.0.0.1:18181";

#[derive(Debug, Clone, PartialEq)]
pub struct QnnModelArchive {
    pub model_id: &'static str,
    pub model_label: &'static str,
    pub filename: &'static str,
    pub download_url: &'static str,
    pub size_mb: f64,
}

pub fn snapdragon_qnn_qwen3_4b_archive(chipset: Option<&str>) -> QnnModelArchive {
    match chipset {
        Some("qualcomm-snapdragon-x2-elite") => QnnModelArchive {
            model_id: GENIEX_MODEL_ID,
            model_label: "Qwen3-4B-Instruct-2507",
            filename: "qwen3_4b_instruct_2507-geniex_qairt-w4a16-qualcomm_snapdragon_x2_elite.zip",
            download_url: "https://qaihub-public-assets.s3.us-west-2.amazonaws.com/qai-hub-models/models/qwen3_4b_instruct_2507/releases/v0.68.0/qwen3_4b_instruct_2507-geniex_qairt-w4a16-qualcomm_snapdragon_x2_elite.zip",
            size_mb: 2545.0,
        },
        Some("qualcomm-snapdragon-x-plus-8-core") => QnnModelArchive {
            model_id: GENIEX_MODEL_ID,
            model_label: "Qwen3-4B-Instruct-2507",
            filename: "qwen3_4b_instruct_2507-geniex_qairt-w4a16-qualcomm_snapdragon_x_plus_8_core.zip",
            download_url: "https://qaihub-public-assets.s3.us-west-2.amazonaws.com/qai-hub-models/models/qwen3_4b_instruct_2507/releases/v0.68.0/qwen3_4b_instruct_2507-geniex_qairt-w4a16-qualcomm_snapdragon_x_plus_8_core.zip",
            size_mb: 2545.0,
        },
        _ => QnnModelArchive {
            model_id: GENIEX_MODEL_ID,
            model_label: "Qwen3-4B-Instruct-2507",
            filename: "qwen3_4b_instruct_2507-geniex_qairt-w4a16-qualcomm_snapdragon_x_elite.zip",
            download_url: "https://qaihub-public-assets.s3.us-west-2.amazonaws.com/qai-hub-models/models/qwen3_4b_instruct_2507/releases/v0.68.0/qwen3_4b_instruct_2507-geniex_qairt-w4a16-qualcomm_snapdragon_x_elite.zip",
            size_mb: 2544.7,
        },
    }
}

pub fn build_qnn_urls(
    mirror: DownloadMirror,
    custom_base: &str,
    official_url: &str,
    filename: &str,
) -> Vec<String> {
    match mirror {
        DownloadMirror::LocalOffline => Vec::new(),
        DownloadMirror::Custom => {
            let trimmed = custom_base.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                vec![official_url.to_string()]
            } else {
                vec![format!("{trimmed}/{filename}"), official_url.to_string()]
            }
        }
        DownloadMirror::CnMirror | DownloadMirror::GithubOfficial => vec![official_url.to_string()],
    }
}

pub fn find_geniex_binary() -> Option<PathBuf> {
    let exe_name = if cfg!(target_os = "windows") {
        "geniex.exe"
    } else {
        "geniex"
    };

    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let cand = dir.join(exe_name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let mut candidates = Vec::new();
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let local_pb = PathBuf::from(local);
            candidates.push(local_pb.join("Programs").join("GenieX").join(exe_name));
            candidates.push(
                local_pb
                    .join("Programs")
                    .join("Qualcomm")
                    .join("GenieX")
                    .join(exe_name),
            );
            candidates.push(local_pb.join("GenieX").join(exe_name));
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            let pf_pb = PathBuf::from(pf);
            candidates.push(pf_pb.join("GenieX").join(exe_name));
            candidates.push(pf_pb.join("Qualcomm").join("GenieX").join(exe_name));
        }
        if let Ok(profile) = std::env::var("USERPROFILE") {
            candidates.push(
                PathBuf::from(profile)
                    .join(".geniex")
                    .join("bin")
                    .join(exe_name),
            );
        }
        for cand in candidates {
            if cand.is_file() {
                return Some(cand);
            }
        }
    }

    None
}

pub fn detect_snapdragon_chipset(
    os: &str,
    arch: &str,
    cpu_name: &str,
    gpu_names: &[String],
) -> Option<&'static str> {
    if os != "windows" || arch != "aarch64" {
        return None;
    }
    let combined = format!(
        "{} {}",
        cpu_name.to_ascii_lowercase(),
        gpu_names.join(" ").to_ascii_lowercase()
    );
    if combined.contains("x2 elite") || combined.contains("x2e") {
        Some("qualcomm-snapdragon-x2-elite")
    } else if combined.contains("x elite") || combined.contains("x1e") {
        Some("qualcomm-snapdragon-x-elite")
    } else if combined.contains("x plus") || combined.contains("x1p") {
        Some("qualcomm-snapdragon-x-plus-8-core")
    } else if combined.contains("snapdragon") && combined.contains("oryon") {
        Some("qualcomm-snapdragon-x-elite")
    } else {
        None
    }
}

pub fn are_configured_assets_ready(cfg: &AppConfig) -> bool {
    let asr_ok = asr::check_asr_models(&cfg.asr_model_dir).ready;
    if cfg.engine_source == EngineSource::Cloud {
        return asr_ok && !cfg.cloud_api.api_key.trim().is_empty();
    }
    if cfg.llm_backend == LlmBackend::QnnNpu {
        let bin_ok = resolve_workspace_or_exe_path(&cfg.llm_binary_path).is_file()
            || find_geniex_binary().is_some();
        let model_ok = resolve_workspace_or_exe_path(&cfg.llm_model_path).is_file()
            || cfg.llm_model.starts_with("ai-hub-models/");
        return bin_ok && model_ok && asr_ok;
    }
    let bin_ok = resolve_workspace_or_exe_path(&cfg.llm_binary_path).is_file();
    let model_ok = resolve_workspace_or_exe_path(&cfg.llm_model_path).is_file();
    bin_ok && model_ok && asr_ok
}

pub fn pick_largest_free_drive(drives: &[DriveInfo]) -> Option<&DriveInfo> {
    drives
        .iter()
        .max_by(|a, b| a.free_gb.total_cmp(&b.free_gb))
}

fn dir_has_reusable_models(models_dir: &Path) -> bool {
    let llama_ok = models_dir
        .join("bin")
        .join("llama-server")
        .join(llama_binary_name())
        .is_file();
    let asr_dir = models_dir.join("asr");
    let asr_ok = asr::check_asr_models(&asr_dir.to_string_lossy()).ready;
    let llm_dir = models_dir.join("llm");
    let has_gguf = fs::read_dir(&llm_dir)
        .ok()
        .map(|entries| {
            entries
                .flatten()
                .any(|e| e.path().extension().and_then(|s| s.to_str()) == Some("gguf"))
        })
        .unwrap_or(false);
    llama_ok && asr_ok && has_gguf
}

#[derive(Deserialize)]
struct RawHwProbe {
    drives: Vec<DriveInfo>,
    gpus: Vec<String>,
    ram_bytes: u64,
    #[serde(default)]
    cpu_name: String,
}

#[cfg(target_os = "windows")]
fn probe_host_hw() -> RawHwProbe {
    let script = r#"
$drives = @([System.IO.DriveInfo]::GetDrives() | Where-Object { $_.DriveType -eq 'Fixed' -and $_.IsReady } | ForEach-Object {
  [PSCustomObject]@{
    name = $_.Name.TrimEnd('\')
    root = $_.RootDirectory.FullName
    free_gb = [math]::Round($_.AvailableFreeSpace / 1GB, 1)
    total_gb = [math]::Round($_.TotalSize / 1GB, 1)
  }
})
$gpus = @((Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | ForEach-Object { $_.Name }) | Where-Object { $_ })
$ram = (Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty TotalPhysicalMemory)
$cpu = (Get-CimInstance Win32_Processor -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Name)
if (-not $cpu) {
  $cpu = (Get-ItemProperty 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0' -Name ProcessorNameString -ErrorAction SilentlyContinue).ProcessorNameString
}
[PSCustomObject]@{ drives = $drives; gpus = $gpus; ram_bytes = [uint64]($ram); cpu_name = [string]$cpu } | ConvertTo-Json -Compress -Depth 4
"#;

    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);

    if let Ok(output) = cmd.output() {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            if let Ok(parsed) = serde_json::from_str::<RawHwProbe>(text.trim()) {
                return parsed;
            }
        }
    }

    RawHwProbe {
        drives: Vec::new(),
        gpus: Vec::new(),
        ram_bytes: 16 * 1024 * 1024 * 1024,
        cpu_name: String::new(),
    }
}

#[cfg(target_os = "macos")]
fn parse_df_k_line(mount_root: &str, name: &str) -> Option<DriveInfo> {
    let out = Command::new("df").args(["-k", mount_root]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let data_line = text.lines().nth(1)?;
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    if cols.len() < 4 {
        return None;
    }
    let total_kb: f64 = cols[1].parse().ok()?;
    let avail_kb: f64 = cols[3].parse().ok()?;
    Some(DriveInfo {
        name: name.to_string(),
        root: mount_root.to_string(),
        free_gb: ((avail_kb / (1024.0 * 1024.0)) * 10.0).round() / 10.0,
        total_gb: ((total_kb / (1024.0 * 1024.0)) * 10.0).round() / 10.0,
    })
}

#[cfg(target_os = "macos")]
fn probe_host_hw() -> RawHwProbe {
    let cpu_brand = Command::new("sysctl")
        .args(["-n", "machdep.cpu.brand_string"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Apple Silicon".to_string());

    let ram_bytes = Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok())
        .unwrap_or(16 * 1024 * 1024 * 1024);

    let mut drives = Vec::new();
    if let Some(root_drive) = parse_df_k_line("/", "Macintosh HD") {
        drives.push(root_drive);
    }
    if let Ok(entries) = fs::read_dir("/Volumes") {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                    if name == "Macintosh HD" {
                        continue;
                    }
                    if let Some(d) = parse_df_k_line(&path.to_string_lossy(), name) {
                        if d.total_gb > 1.0 {
                            drives.push(d);
                        }
                    }
                }
            }
        }
    }

    RawHwProbe {
        drives,
        gpus: vec![format!("{cpu_brand} (Apple Metal GPU)")],
        ram_bytes,
        cpu_name: cpu_brand,
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn probe_host_hw() -> RawHwProbe {
    RawHwProbe {
        drives: Vec::new(),
        gpus: Vec::new(),
        ram_bytes: 16 * 1024 * 1024 * 1024,
        cpu_name: String::new(),
    }
}

pub fn windows_llama_archives(
    arch: &str,
    backend: LlmBackend,
) -> Vec<(&'static str, &'static str, f64)> {
    if arch == "aarch64" {
        match backend {
            LlmBackend::OpenCl => vec![(
                "llama-b13171-bin-win-opencl-adreno-arm64.zip",
                "https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-win-opencl-adreno-arm64.zip",
                14.1,
            )],
            LlmBackend::Vulkan => vec![(
                "llama-b13171-bin-win-vulkan-arm64.zip",
                "https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-win-vulkan-arm64.zip",
                25.3,
            )],
            LlmBackend::Cuda | LlmBackend::Metal | LlmBackend::QnnNpu | LlmBackend::Cpu => vec![(
                "llama-b13171-bin-win-cpu-arm64.zip",
                "https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-win-cpu-arm64.zip",
                13.0,
            )],
        }
    } else {
        match backend {
            LlmBackend::Cuda => vec![
                (
                    "llama-b13171-bin-win-cuda-12.4-x64.zip",
                    "https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-win-cuda-12.4-x64.zip",
                    360.4,
                ),
                (
                    "cudart-llama-bin-win-cuda-12.4-x64.zip",
                    "https://github.com/ggml-org/llama.cpp/releases/download/b13171/cudart-llama-bin-win-cuda-12.4-x64.zip",
                    373.3,
                ),
            ],
            LlmBackend::Vulkan => vec![(
                "llama-b13171-bin-win-vulkan-x64.zip",
                "https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-win-vulkan-x64.zip",
                37.2,
            )],
            LlmBackend::OpenCl | LlmBackend::Metal | LlmBackend::QnnNpu | LlmBackend::Cpu => vec![(
                "llama-b13171-bin-win-cpu-x64.zip",
                "https://github.com/ggml-org/llama.cpp/releases/download/b13171/llama-b13171-bin-win-cpu-x64.zip",
                24.5,
            )],
        }
    }
}

pub fn detect_system_hardware(current_models_root: &str) -> SystemHardwareInfo {
    let os = std::env::consts::OS.to_string();
    let arch = std::env::consts::ARCH.to_string();
    let is_supported_arch = if cfg!(target_os = "macos") || cfg!(target_os = "windows") {
        arch == "aarch64" || arch == "x86_64"
    } else {
        arch == "x86_64"
    };
    let probe = probe_host_hw();

    let mut drives = probe.drives;
    drives.sort_by(|a, b| b.free_gb.total_cmp(&a.free_gb));

    let total_ram_gb = (probe.ram_bytes as f64) / (1024.0 * 1024.0 * 1024.0);
    let has_nvidia = probe.gpus.iter().any(|g| {
        let lower = g.to_ascii_lowercase();
        lower.contains("nvidia")
            || lower.contains("geforce")
            || lower.contains("rtx")
            || lower.contains("gtx")
            || lower.contains("quadro")
    });

    let snapdragon_chipset =
        detect_snapdragon_chipset(&os, &arch, &probe.cpu_name, &probe.gpus).map(str::to_string);
    let has_snapdragon_npu = snapdragon_chipset.is_some();

    let recommended_backend = if cfg!(target_os = "macos") {
        if arch == "aarch64" {
            LlmBackend::Metal
        } else {
            LlmBackend::Cpu
        }
    } else if cfg!(target_os = "windows") && arch == "aarch64" {
        if has_snapdragon_npu {
            LlmBackend::QnnNpu
        } else {
            LlmBackend::Cpu
        }
    } else if has_nvidia {
        LlmBackend::Cuda
    } else {
        LlmBackend::Vulkan
    };

    let high_vram_gpu = probe.gpus.iter().any(|g| {
        let lower = g.to_ascii_lowercase();
        lower.contains("4080")
            || lower.contains("4090")
            || lower.contains("3090")
            || lower.contains("5080")
            || lower.contains("5090")
            || lower.contains("4070 ti")
            || lower.contains("5070 ti")
    });

    let recommended_tier = if cfg!(target_os = "macos") {
        if total_ram_gb < 14.0 {
            LlmTier::Low2B
        } else if total_ram_gb >= 32.0 {
            LlmTier::High9B
        } else {
            LlmTier::Standard4B
        }
    } else if cfg!(target_os = "windows") && arch == "aarch64" {
        if total_ram_gb < 14.0 {
            LlmTier::Low2B
        } else {
            LlmTier::Standard4B
        }
    } else if total_ram_gb < 14.0 || !has_nvidia {
        LlmTier::Low2B
    } else if high_vram_gpu || total_ram_gb >= 48.0 {
        LlmTier::High9B
    } else {
        LlmTier::Standard4B
    };

    let default_models_dir = if cfg!(target_os = "macos") {
        if let Ok(home) = std::env::var("HOME") {
            format!("{home}/Library/Application Support/ShionType/models")
        } else {
            "models".to_string()
        }
    } else if let Some(best) = pick_largest_free_drive(&drives) {
        let sep = if best.root.ends_with('\\') || best.root.ends_with('/') {
            ""
        } else {
            "\\"
        };
        format!("{}{}ShionType\\models", best.root, sep)
    } else if let Ok(local) = std::env::var("LOCALAPPDATA") {
        format!("{local}\\ShionType\\models")
    } else {
        "models".to_string()
    };

    let mut candidate_dirs: Vec<PathBuf> = Vec::new();
    if !current_models_root.trim().is_empty() {
        candidate_dirs.push(PathBuf::from(current_models_root.trim()));
    }
    candidate_dirs.push(resolve_workspace_or_exe_path("models"));
    candidate_dirs.push(PathBuf::from(&default_models_dir));

    let existing_models_dir = candidate_dirs
        .into_iter()
        .find(|dir| dir_has_reusable_models(dir))
        .map(|p| p.to_string_lossy().to_string());

    SystemHardwareInfo {
        os,
        arch,
        is_supported_arch,
        cpu_name: probe.cpu_name,
        snapdragon_chipset,
        has_snapdragon_npu,
        gpu_names: probe.gpus,
        has_nvidia,
        total_ram_gb: (total_ram_gb * 10.0).round() / 10.0,
        drives,
        default_models_dir,
        existing_models_dir,
        recommended_tier,
        recommended_backend,
    }
}

pub fn build_hf_urls(
    mirror: DownloadMirror,
    custom_base: &str,
    repo: &str,
    filename: &str,
) -> Vec<String> {
    let mirror_url = format!("https://hf-mirror.com/{repo}/resolve/main/{filename}");
    let official_url = format!("https://huggingface.co/{repo}/resolve/main/{filename}");
    match mirror {
        DownloadMirror::CnMirror => vec![mirror_url, official_url],
        DownloadMirror::GithubOfficial => vec![official_url, mirror_url],
        DownloadMirror::Custom => {
            let trimmed = custom_base.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                vec![mirror_url, official_url]
            } else {
                vec![format!("{trimmed}/{filename}"), mirror_url, official_url]
            }
        }
        DownloadMirror::LocalOffline => Vec::new(),
    }
}

/// Build ordered candidate download URLs for Qwen3-ASR model weights.
/// China mainland (`CnMirror`) prefers ModelScope (`www.modelscope.cn`) directly
/// to avoid `hf-mirror.com` HTTP 308 redirects back to `huggingface.co`.
pub fn build_qwen3_file_urls(
    mirror: DownloadMirror,
    custom_base: &str,
    spec: &Qwen3AsrModelSpec,
    fspec: &Qwen3AsrFileSpec,
) -> Vec<String> {
    let ms_url = format!(
        "https://www.modelscope.cn/models/{}/resolve/master/{}",
        spec.modelscope_repo, fspec.modelscope_path
    );
    let hf_mirror_url = format!(
        "https://hf-mirror.com/{}/resolve/main/{}",
        spec.hf_repo, fspec.rel_path
    );
    let hf_official_url = format!(
        "https://huggingface.co/{}/resolve/main/{}",
        spec.hf_repo, fspec.rel_path
    );
    match mirror {
        DownloadMirror::CnMirror => vec![ms_url, hf_mirror_url, hf_official_url],
        DownloadMirror::GithubOfficial => vec![hf_official_url, ms_url, hf_mirror_url],
        DownloadMirror::Custom => {
            let trimmed = custom_base.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                vec![ms_url, hf_mirror_url, hf_official_url]
            } else {
                vec![
                    format!("{trimmed}/{}", fspec.rel_path),
                    format!("{trimmed}/{}", fspec.modelscope_path),
                    ms_url,
                    hf_official_url,
                ]
            }
        }
        DownloadMirror::LocalOffline => Vec::new(),
    }
}

pub fn build_github_urls(
    mirror: DownloadMirror,
    custom_base: &str,
    gh_url: &str,
    filename: &str,
) -> Vec<String> {
    let ghproxy = format!("https://gh-proxy.com/{gh_url}");
    let ghfast = format!("https://ghfast.top/{gh_url}");
    match mirror {
        DownloadMirror::CnMirror => vec![ghproxy, gh_url.to_string(), ghfast],
        DownloadMirror::GithubOfficial => vec![gh_url.to_string(), ghproxy],
        DownloadMirror::Custom => {
            let trimmed = custom_base.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                vec![ghproxy, gh_url.to_string()]
            } else {
                vec![format!("{trimmed}/{filename}"), ghproxy, gh_url.to_string()]
            }
        }
        DownloadMirror::LocalOffline => Vec::new(),
    }
}

pub async fn download_file_resumable<F>(
    urls: &[String],
    dest: &Path,
    expected_mb_hint: f64,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<(), String>
where
    F: FnMut(f64, f64, f64, f64),
{
    if dest.is_file()
        && fs::metadata(dest).map(|m| m.len() > 0).unwrap_or(false)
    {
        on_progress(100.0, expected_mb_hint, expected_mb_hint, 0.0);
        return Ok(());
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建目录失败: {e}"))?;
    }

    let part_path = PathBuf::from(format!("{}.part", dest.to_string_lossy()));
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(12))
        .user_agent("ShionType/0.8.0")
        .build()
        .map_err(|e| format!("创建下载客户端失败: {e}"))?;

    let mut last_err = String::from("未提供可用下载地址");
    for url in urls {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err("用户已取消安装".to_string());
        }

        let existing_bytes = fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        let mut req = client.get(url);
        if existing_bytes > 0 {
            req = req.header("Range", format!("bytes={existing_bytes}-"));
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                last_err = format!("连接 {url} 失败: {e}");
                continue;
            }
        };

        let status = resp.status();
        // Range Satisfiable edge case: server returns 416 when .part is already complete.
        if status.as_u16() == 416 && existing_bytes > 0 {
            let _ = fs::remove_file(dest);
            fs::rename(&part_path, dest).map_err(|e| format!("保存下载文件失败: {e}"))?;
            let mb = existing_bytes as f64 / (1024.0 * 1024.0);
            on_progress(100.0, mb, mb, 0.0);
            return Ok(());
        }

        if !status.is_success() {
            last_err = format!("源 {url} 返回 HTTP {}", status.as_u16());
            continue;
        }

        let is_partial = status.as_u16() == 206;
        let base_offset = if is_partial { existing_bytes } else { 0 };
        let content_len = resp.content_length().unwrap_or(0);
        let total_bytes = if content_len > 0 {
            base_offset + content_len
        } else {
            (expected_mb_hint * 1024.0 * 1024.0) as u64
        };

        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .append(is_partial)
            .truncate(!is_partial)
            .open(&part_path)
            .map_err(|e| format!("打开临时文件失败: {e}"))?;

        let mut downloaded = base_offset;
        let mut session_bytes = 0_u64;
        let started = Instant::now();
        let mut last_emit = Instant::now();
        let mut stream = resp;
        let mut stream_err: Option<String> = None;

        while let Some(chunk_res) = stream.chunk().await.transpose() {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("用户已取消安装".to_string());
            }
            match chunk_res {
                Ok(bytes) => {
                    file.write_all(&bytes)
                        .map_err(|e| format!("写入文件失败: {e}"))?;
                    downloaded += bytes.len() as u64;
                    session_bytes += bytes.len() as u64;

                    if last_emit.elapsed() >= Duration::from_millis(160) {
                        let elapsed = started.elapsed().as_secs_f64().max(0.05);
                        let speed = (session_bytes as f64 / (1024.0 * 1024.0)) / elapsed;
                        let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
                        let tot_mb = (total_bytes.max(downloaded)) as f64 / (1024.0 * 1024.0);
                        let pct = if tot_mb > 0.0 {
                            ((dl_mb / tot_mb) * 100.0).min(99.5)
                        } else {
                            0.0
                        };
                        on_progress(pct, dl_mb, tot_mb, speed);
                        last_emit = Instant::now();
                    }
                }
                Err(e) => {
                    stream_err = Some(format!("传输中断: {e}"));
                    break;
                }
            }
        }

        if let Some(err) = stream_err {
            last_err = err;
            continue;
        }

        file.flush().map_err(|e| format!("刷新缓存失败: {e}"))?;
        drop(file);
        if dest.exists() {
            let _ = fs::remove_file(dest);
        }
        fs::rename(&part_path, dest).map_err(|e| format!("重命名文件失败: {e}"))?;

        let final_mb = downloaded as f64 / (1024.0 * 1024.0);
        on_progress(100.0, final_mb, final_mb.max(expected_mb_hint), 0.0);
        return Ok(());
    }

    Err(last_err)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub enum ArchiveFormat {
    Zip,
    TarBz2,
    TarGz,
}

pub fn run_tar_extract_fmt(
    archive: &Path,
    dest_dir: &Path,
    format: ArchiveFormat,
) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建解压目录失败: {e}"))?;
    let flag = match format {
        ArchiveFormat::Zip => "-xf",
        ArchiveFormat::TarBz2 => "-xjf",
        ArchiveFormat::TarGz => "-xzf",
    };
    let tar_bin = if cfg!(target_os = "windows") {
        "tar.exe"
    } else {
        "tar"
    };
    let mut cmd = Command::new(tar_bin);
    cmd.args([
        flag,
        archive.to_string_lossy().as_ref(),
        "-C",
        dest_dir.to_string_lossy().as_ref(),
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = cmd
        .output()
        .map_err(|e| format!("调用 {tar_bin} 解压失败: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("解压 {} 失败: {}", archive.display(), stderr.trim()));
    }
    Ok(())
}

pub fn ensure_executable_bit(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o755);
            let _ = fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg_attr(not(unix), allow(dead_code))]
pub fn parse_versioned_dylib_name(fname: &str) -> Option<(&str, &str)> {
    let base = fname.strip_suffix(".dylib")?;
    let mut parts = base.rsplitn(4, '.');
    let patch = parts.next()?;
    let minor = parts.next()?;
    let major = parts.next()?;
    let stem = parts.next()?;
    if stem.is_empty()
        || [major, minor, patch]
            .iter()
            .any(|seg| seg.is_empty() || !seg.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some((stem, major))
}

pub fn ensure_macos_dylib_symlinks(bin_dir: &Path) {
    #[cfg(unix)]
    {
        if let Ok(entries) = fs::read_dir(bin_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.is_dir() || meta.file_type().is_symlink() {
                    continue;
                }
                let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if let Some((stem, major)) = parse_versioned_dylib_name(fname) {
                    let ver_alias = format!("{stem}.{major}.dylib");
                    let ver_path = bin_dir.join(&ver_alias);
                    if fs::symlink_metadata(&ver_path).is_err() {
                        let _ = std::os::unix::fs::symlink(fname, &ver_path);
                    }
                    let unver_alias = format!("{stem}.dylib");
                    let unver_path = bin_dir.join(&unver_alias);
                    if fs::symlink_metadata(&unver_path).is_err() {
                        let _ = std::os::unix::fs::symlink(&ver_alias, &unver_path);
                    }
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = bin_dir;
    }

    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("xattr")
            .args(["-cr", bin_dir.to_string_lossy().as_ref()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

pub fn flatten_llama_dir(src_dir: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建目标目录失败: {e}"))?;
    let mut stack = vec![src_dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let is_dir = meta.is_dir();
            let is_symlink = meta.file_type().is_symlink();
            if is_dir {
                stack.push(path);
            } else if meta.is_file() || is_symlink {
                let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let keep = fname == "llama-server"
                    || fname == "llama-server.exe"
                    || fname.ends_with(".dylib")
                    || fname.ends_with(".metal")
                    || fname.ends_with(".dll")
                    || fname.ends_with(".so");
                if keep {
                    let target = dest_dir.join(fname);
                    if fs::symlink_metadata(&target).is_ok() {
                        let _ = fs::remove_file(&target);
                    }
                    if is_symlink {
                        #[cfg(unix)]
                        {
                            if fs::rename(&path, &target).is_err() {
                                let link_target = fs::read_link(&path)
                                    .map_err(|e| format!("读取符号链接 {fname} 失败: {e}"))?;
                                std::os::unix::fs::symlink(&link_target, &target)
                                    .map_err(|e| format!("创建符号链接 {fname} 失败: {e}"))?;
                                let _ = fs::remove_file(&path);
                            }
                        }
                        #[cfg(not(unix))]
                        {
                            if fs::rename(&path, &target).is_err() {
                                fs::copy(&path, &target)
                                    .map_err(|e| format!("复制文件 {fname} 失败: {e}"))?;
                                let _ = fs::remove_file(&path);
                            }
                        }
                    } else {
                        if fs::rename(&path, &target).is_err() {
                            fs::copy(&path, &target)
                                .map_err(|e| format!("复制文件 {fname} 失败: {e}"))?;
                            let _ = fs::remove_file(&path);
                        }
                        ensure_executable_bit(&target);
                    }
                }
            }
        }
    }

    ensure_macos_dylib_symlinks(dest_dir);

    Ok(())
}

pub fn flatten_whisper_dir(src_dir: &Path, dest_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建 Whisper 目标目录失败: {e}"))?;
    let mut stack = vec![src_dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            let is_dir = meta.is_dir();
            let is_symlink = meta.file_type().is_symlink();
            if is_dir {
                stack.push(path);
            } else if meta.is_file() || is_symlink {
                let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let keep = fname == "whisper-server"
                    || fname == "whisper-server.exe"
                    || fname == "whisper-cli"
                    || fname == "whisper-cli.exe"
                    || fname.ends_with(".dylib")
                    || fname.ends_with(".metal")
                    || fname.ends_with(".dll")
                    || fname.ends_with(".so");
                if keep {
                    let target = dest_dir.join(fname);
                    if fs::symlink_metadata(&target).is_ok() {
                        let _ = fs::remove_file(&target);
                    }
                    if fs::rename(&path, &target).is_err() {
                        fs::copy(&path, &target)
                            .map_err(|e| format!("复制文件 {fname} 失败: {e}"))?;
                        let _ = fs::remove_file(&path);
                    }
                    ensure_executable_bit(&target);
                }
            }
        }
    }

    ensure_macos_dylib_symlinks(dest_dir);

    Ok(())
}

#[allow(dead_code)]
pub fn move_matching_files_recursive(src_dir: &Path, dest_dir: &Path, names: &[&str]) -> Result<(), String> {
    fs::create_dir_all(dest_dir).map_err(|e| format!("创建目标目录失败: {e}"))?;
    let mut stack = vec![src_dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.is_file() {
                if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                    if names.contains(&fname) {
                        let target = dest_dir.join(fname);
                        if target.exists() {
                            let _ = fs::remove_file(&target);
                        }
                        if fs::rename(&path, &target).is_err() {
                            fs::copy(&path, &target)
                                .map_err(|e| format!("复制文件 {fname} 失败: {e}"))?;
                            let _ = fs::remove_file(&path);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_url_builders_respect_selected_mirror() {
        let cn_hf = build_hf_urls(
            DownloadMirror::CnMirror,
            "",
            "unsloth/Qwen3.5-4B-GGUF",
            "Qwen3.5-4B-Q4_K_M.gguf",
        );
        assert!(cn_hf[0].starts_with("https://hf-mirror.com/"));

        let cn_gh = build_github_urls(
            DownloadMirror::CnMirror,
            "",
            "https://github.com/org/repo/releases/download/v1/app.zip",
            "app.zip",
        );
        assert!(cn_gh[0].starts_with("https://gh-proxy.com/"));

        let custom_gh = build_github_urls(
            DownloadMirror::Custom,
            "https://gitee.com/user/mirror/releases/download/v1/",
            "https://github.com/org/repo/releases/download/v1/app.zip",
            "app.zip",
        );
        assert_eq!(
            custom_gh[0],
            "https://gitee.com/user/mirror/releases/download/v1/app.zip"
        );
    }

    #[test]
    fn tier_specs_and_largest_drive_selection_work() {
        assert_eq!(tier_spec(LlmTier::Low2B).filename, "Qwen3.5-2B-Q4_K_M.gguf");
        assert_eq!(tier_spec(LlmTier::Standard4B).size_mb, 2614);
        assert_eq!(tier_spec(LlmTier::High9B).filename, "Qwen3.5-9B-Q4_K_M.gguf");

        let drives = vec![
            DriveInfo {
                name: "C:".to_string(),
                root: "C:\\".to_string(),
                free_gb: 17.7,
                total_gb: 220.4,
            },
            DriveInfo {
                name: "G:".to_string(),
                root: "G:\\".to_string(),
                free_gb: 480.4,
                total_gb: 831.0,
            },
        ];
        assert_eq!(
            pick_largest_free_drive(&drives).map(|d| d.name.as_str()),
            Some("G:")
        );
    }

    #[test]
    fn macos_archive_and_metal_backend_serialize_cleanly() {
        let (fname, url, _) = macos_llama_archive("aarch64");
        assert_eq!(fname, "llama-b13171-bin-macos-arm64.tar.gz");
        assert!(url.contains("llama-b13171-bin-macos-arm64.tar.gz"));
        let json = serde_json::to_string(&LlmBackend::Metal).unwrap();
        assert_eq!(json, "\"metal\"");
    }

    #[test]
    fn parse_versioned_dylib_name_extracts_stem_and_major() {
        assert_eq!(
            parse_versioned_dylib_name("libllama-common.1.1.1.dylib"),
            Some(("libllama-common", "1"))
        );
        assert_eq!(
            parse_versioned_dylib_name("libggml-metal.1.2.0.dylib"),
            Some(("libggml-metal", "1"))
        );
        assert_eq!(parse_versioned_dylib_name("libllama-server-impl.dylib"), None);
        assert_eq!(parse_versioned_dylib_name("libllama.1.dylib"), None);
    }

    #[test]
    fn flatten_llama_dir_keeps_binaries_and_dylibs() {
        let base = std::env::temp_dir().join(format!(
            "shion_type_flatten_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let src = base.join("src").join("llama-b13171");
        let dest = base.join("dest");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("llama-server"), b"bin").unwrap();
        fs::write(src.join("libllama.1.1.1.dylib"), b"dylib").unwrap();
        #[cfg(unix)]
        {
            let _ = std::os::unix::fs::symlink("libllama.1.1.1.dylib", src.join("libllama.1.dylib"));
        }

        flatten_llama_dir(&base.join("src"), &dest).unwrap();
        assert!(dest.join("llama-server").is_file());
        assert!(dest.join("libllama.1.1.1.dylib").is_file());
        #[cfg(unix)]
        {
            let meta = fs::symlink_metadata(dest.join("libllama.1.dylib")).unwrap();
            assert!(meta.file_type().is_symlink());
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn windows_arm64_archives_and_opencl_serialize_cleanly() {
        let cpu = windows_llama_archives("aarch64", LlmBackend::Cpu);
        assert_eq!(cpu.len(), 1);
        assert_eq!(cpu[0].0, "llama-b13171-bin-win-cpu-arm64.zip");

        let opencl = windows_llama_archives("aarch64", LlmBackend::OpenCl);
        assert_eq!(opencl.len(), 1);
        assert_eq!(opencl[0].0, "llama-b13171-bin-win-opencl-adreno-arm64.zip");

        let vulkan = windows_llama_archives("aarch64", LlmBackend::Vulkan);
        assert_eq!(vulkan.len(), 1);
        assert_eq!(vulkan[0].0, "llama-b13171-bin-win-vulkan-arm64.zip");

        let x64_cuda = windows_llama_archives("x86_64", LlmBackend::Cuda);
        assert_eq!(x64_cuda.len(), 2);

        let serialized = serde_json::to_string(&LlmBackend::OpenCl).unwrap();
        assert_eq!(serialized, "\"opencl\"");
    }

    #[test]
    fn snapdragon_x_chipset_detection_and_qnn_archives_work() {
        assert_eq!(
            detect_snapdragon_chipset(
                "windows",
                "aarch64",
                "Snapdragon(R) X Elite - X1E80100 - Qualcomm(R) Oryon(TM) CPU",
                &[]
            ),
            Some("qualcomm-snapdragon-x-elite")
        );
        assert_eq!(
            detect_snapdragon_chipset(
                "windows",
                "aarch64",
                "Snapdragon(R) X Plus - X1P42100 - Qualcomm(R) Oryon(TM) CPU",
                &[]
            ),
            Some("qualcomm-snapdragon-x-plus-8-core")
        );
        assert_eq!(
            detect_snapdragon_chipset(
                "windows",
                "aarch64",
                "Snapdragon X2 Elite",
                &[]
            ),
            Some("qualcomm-snapdragon-x2-elite")
        );
        assert_eq!(
            detect_snapdragon_chipset(
                "windows",
                "x86_64",
                "Snapdragon X Elite",
                &[]
            ),
            None
        );
        assert_eq!(
            detect_snapdragon_chipset("macos", "aarch64", "Apple M4", &[]),
            None
        );

        let x_elite = snapdragon_qnn_qwen3_4b_archive(Some("qualcomm-snapdragon-x-elite"));
        assert!(x_elite
            .download_url
            .contains("qwen3_4b_instruct_2507-geniex_qairt-w4a16-qualcomm_snapdragon_x_elite.zip"));

        let x_plus = snapdragon_qnn_qwen3_4b_archive(Some("qualcomm-snapdragon-x-plus-8-core"));
        assert!(x_plus
            .download_url
            .contains("qualcomm_snapdragon_x_plus_8_core.zip"));

        let x2_elite = snapdragon_qnn_qwen3_4b_archive(Some("qualcomm-snapdragon-x2-elite"));
        assert!(x2_elite
            .download_url
            .contains("qualcomm_snapdragon_x2_elite.zip"));

        let fallback = snapdragon_qnn_qwen3_4b_archive(None);
        assert_eq!(fallback.filename, x_elite.filename);

        let qnn_urls = build_qnn_urls(
            DownloadMirror::CnMirror,
            "",
            x_elite.download_url,
            x_elite.filename,
        );
        assert_eq!(qnn_urls, vec![x_elite.download_url.to_string()]);

        assert_eq!(
            serde_json::to_string(&LlmBackend::QnnNpu).unwrap(),
            "\"qnn_npu\""
        );
    }

    #[test]
    fn whisper_archive_and_flatten_dir_work() {
        let cuda_arch = whisper_windows_archive(true);
        assert_eq!(cuda_arch.0, "whisper-bin-win-cuda-12.4.0-x64.zip");
        assert!(cuda_arch.1.contains("b5907"));
        let cpu_arch = whisper_windows_archive(false);
        assert_eq!(cpu_arch.0, "whisper-bin-x64.zip");

        let base = std::env::temp_dir().join(format!("shion_type_whisper_flat_{}", std::process::id()));
        let nested = base.join("src").join("Release");
        let dest = base.join("dest");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("whisper-server.exe"), b"bin").unwrap();
        fs::write(nested.join("ggml-cuda.dll"), b"dll").unwrap();
        fs::write(nested.join("README.txt"), b"ignore").unwrap();

        flatten_whisper_dir(&base.join("src"), &dest).unwrap();
        assert!(dest.join("whisper-server.exe").is_file());
        assert!(dest.join("ggml-cuda.dll").is_file());
        assert!(!dest.join("README.txt").is_file());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn qwen3_asr_specs_and_hf_urls_are_valid() {
        let s06 = qwen3_asr_spec("0.6b").unwrap();
        assert_eq!(s06.dir_name, "qwen3-asr-0.6b");
        assert_eq!(s06.files.len(), 6);
        assert_eq!(s06.max_total_len, 512);
        let u06_cn = build_qwen3_file_urls(DownloadMirror::CnMirror, "", &s06, &s06.files[0]);
        assert!(u06_cn[0].starts_with("https://www.modelscope.cn/models/zengshuishui/Qwen3-ASR-onnx/resolve/master/model_0.6B/"));
        let u06_gh = build_qwen3_file_urls(DownloadMirror::GithubOfficial, "", &s06, &s06.files[0]);
        assert!(u06_gh[0].starts_with("https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/main/"));

        let s17 = qwen3_asr_spec("qwen3_asr_17b").unwrap();
        assert_eq!(s17.variant, "1.7b");
        assert_eq!(s17.dir_name, "qwen3-asr-1.7b");
        assert_eq!(s17.files.len(), 6);
        assert_eq!(s17.max_total_len, 512);
        let u17_cn = build_qwen3_file_urls(DownloadMirror::CnMirror, "", &s17, &s17.files[2]);
        assert_eq!(
            u17_cn[0],
            "https://www.modelscope.cn/models/zengshuishui/Qwen3-ASR-onnx/resolve/master/model_1.7B/decoder.int8.onnx"
        );
        assert!(qwen3_asr_spec("unknown").is_none());
    }
}
