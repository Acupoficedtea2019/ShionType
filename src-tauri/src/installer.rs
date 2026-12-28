use crate::asr;
use crate::domain::{
    AppConfig, AsrEngineMode, CloudApiConfig, DownloadMirror, EngineSource, LlmBackend, LlmTier,
    SystemAudioCaptureStatus,
};
use crate::infra::audio_capture::probe_system_audio_capture;
pub use crate::domain::specs::*;
pub use crate::infra::assets::*;
use crate::infra::paths::resolve_workspace_or_exe_path;
pub use crate::infra::paths::{
    ensure_executable_bit, ensure_macos_dylib_symlinks, find_geniex_binary,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(target_os = "windows")]
use std::process::Stdio;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DriveInfo {
    pub name: String,
    pub root: String,
    pub free_gb: f64,
    pub total_gb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GpuInfo {
    pub name: String,
    #[serde(default)]
    pub vram_mb: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HardwareClassification {
    pub hardware_tier: String,
    pub best_gpu_name: Option<String>,
    pub best_gpu_vram_gb: f64,
    pub recommended_starter_mode: String,
    pub recommended_asr_mode: AsrEngineMode,
    pub recommended_backend: LlmBackend,
    pub recommended_tier: LlmTier,
    pub legacy_hw_warning: bool,
    pub max_recommended_llm_tier: LlmTier,
    pub snapdragon_chipset: Option<String>,
    pub has_snapdragon_npu: bool,
    pub has_nvidia: bool,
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
    pub system_audio: SystemAudioCaptureStatus,
    #[serde(default)]
    pub hardware_tier: String,
    #[serde(default)]
    pub best_gpu_name: Option<String>,
    #[serde(default)]
    pub best_gpu_vram_gb: f64,
    #[serde(default)]
    pub recommended_starter_mode: String,
    #[serde(default)]
    pub recommended_asr_mode: AsrEngineMode,
    #[serde(default)]
    pub legacy_hw_warning: bool,
    #[serde(default)]
    pub max_recommended_llm_tier: LlmTier,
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
    #[serde(default)]
    pub install_virtual_audio: bool,
    #[serde(default)]
    pub asr_only: bool,
    #[serde(default)]
    pub include_qwen3_asr_06b: bool,
    #[serde(default)]
    pub paraformer_only_asr: bool,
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
    if !asr_ok {
        return false;
    }
    if cfg.setup_completed {
        return true;
    }
    if cfg.engine_source == EngineSource::PureCode {
        return true;
    }
    if cfg.engine_source == EngineSource::Cloud {
        return !cfg.cloud_api.api_key.trim().is_empty();
    }
    if cfg.llm_backend == LlmBackend::QnnNpu {
        let bin_ok = resolve_workspace_or_exe_path(&cfg.llm_binary_path).is_file()
            || find_geniex_binary().is_some();
        let model_ok = resolve_workspace_or_exe_path(&cfg.llm_model_path).is_file()
            || cfg.llm_model.starts_with("ai-hub-models/");
        return bin_ok && model_ok;
    }
    let bin_ok = resolve_workspace_or_exe_path(&cfg.llm_binary_path).is_file();
    let model_ok = resolve_workspace_or_exe_path(&cfg.llm_model_path).is_file();
    bin_ok && model_ok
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

fn normalize_gpu_key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn gpu_names_match(a: &str, b: &str) -> bool {
    let ka = normalize_gpu_key(a);
    let kb = normalize_gpu_key(b);
    !ka.is_empty() && !kb.is_empty() && ka == kb
}

pub fn parse_nvidia_smi_csv(stdout: &str) -> Vec<GpuInfo> {
    let mut out = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((name_part, mem_part)) = trimmed.rsplit_once(',') else {
            continue;
        };
        let name = name_part.trim();
        if name.is_empty() {
            continue;
        }
        let mem_str = mem_part.trim();
        let vram_mb = mem_str
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v.round() as u64)
            .unwrap_or(0);
        out.push(GpuInfo {
            name: name.to_string(),
            vram_mb,
        });
    }
    out
}

pub fn merge_gpu_infos(
    nvidia_gpus: &[GpuInfo],
    reg_gpus: &[GpuInfo],
    wmi_gpus: &[GpuInfo],
) -> Vec<GpuInfo> {
    let mut merged: Vec<GpuInfo> = Vec::new();
    for src in [nvidia_gpus, reg_gpus, wmi_gpus] {
        for item in src {
            let clean_name = item.name.trim();
            if clean_name.is_empty() {
                continue;
            }
            if let Some(existing) = merged.iter_mut().find(|g| gpu_names_match(&g.name, clean_name))
            {
                existing.vram_mb = existing.vram_mb.max(item.vram_mb);
            } else {
                merged.push(GpuInfo {
                    name: clean_name.to_string(),
                    vram_mb: item.vram_mb,
                });
            }
        }
    }
    merged
}

fn tokens_alnum_lower(s: &str) -> Vec<String> {
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_leading_u32(s: &str) -> Option<u32> {
    let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn is_nvidia_brand(name_lower: &str) -> bool {
    name_lower.contains("nvidia")
        || name_lower.contains("geforce")
        || name_lower.contains("rtx")
        || name_lower.contains("gtx")
        || name_lower.contains("quadro")
}

fn is_qualifying_nvidia_gpu(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if !is_nvidia_brand(&lower) {
        return false;
    }
    let toks = tokens_alnum_lower(&lower);

    // Exclude legacy GeForce MX / GT lines.
    if toks.iter().any(|t| {
        (t.starts_with("mx") && t.len() >= 4 && t[2..].chars().next().is_some_and(|c| c.is_ascii_digit()))
            || (t == "gt")
            || (t.starts_with("gt")
                && !t.starts_with("gtx")
                && t.len() >= 4
                && t[2..].chars().next().is_some_and(|c| c.is_ascii_digit()))
    }) {
        return false;
    }

    // RTX 20/30/40/50, RTX A-series, RTX Ada / workstation RTX.
    if toks.iter().any(|t| t == "rtx") {
        return true;
    }

    // GTX 1050/1060/1070/1080 and 1650/1660 (exclude GTX 9xx/7xx/6xx/5xx/4xx/1630).
    for (i, tok) in toks.iter().enumerate() {
        let model_num = if tok == "gtx" {
            toks.get(i + 1).and_then(|next| parse_leading_u32(next))
        } else if let Some(rest) = tok.strip_prefix("gtx") {
            parse_leading_u32(rest)
        } else {
            None
        };
        if let Some(num) = model_num {
            return (1050..=1089).contains(&num) || (1650..=1669).contains(&num);
        }
    }

    // Quadro P1000+, Quadro T-series, Quadro A-series (and NVIDIA T/A workstation cards).
    let is_workstation = toks.iter().any(|t| t == "quadro" || t == "nvidia");
    if is_workstation {
        for tok in &toks {
            if let Some(rest) = tok.strip_prefix('p') {
                if let Some(num) = parse_leading_u32(rest) {
                    if num >= 1000 && toks.iter().any(|t| t == "quadro") {
                        return true;
                    }
                }
            }
            if let Some(rest) = tok.strip_prefix('t') {
                if let Some(num) = parse_leading_u32(rest) {
                    if num >= 400 {
                        return true;
                    }
                }
            }
            if let Some(rest) = tok.strip_prefix('a') {
                if let Some(num) = parse_leading_u32(rest) {
                    if num >= 1000 || (toks.iter().any(|t| t == "quadro") && num >= 400) {
                        return true;
                    }
                }
            }
        }
    }

    false
}

fn is_qualifying_amd_gpu(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let toks = tokens_alnum_lower(&lower);
    if !toks.iter().any(|t| t == "radeon" || t == "amd" || t == "rx" || t.starts_with("rx")) {
        return false;
    }
    if lower.contains("vega") {
        return false;
    }
    if toks
        .iter()
        .any(|t| matches!(t.as_str(), "610m" | "660m" | "680m" | "740m" | "760m" | "780m" | "840m" | "860m" | "880m" | "890m"))
    {
        return false;
    }
    for (i, tok) in toks.iter().enumerate() {
        let model_num = if tok == "rx" {
            toks.get(i + 1).and_then(|next| parse_leading_u32(next))
        } else if let Some(rest) = tok.strip_prefix("rx") {
            parse_leading_u32(rest)
        } else {
            None
        };
        if let Some(num) = model_num {
            return (6500..=6999).contains(&num)
                || (7600..=7999).contains(&num)
                || (9060..=9999).contains(&num);
        }
    }
    false
}

fn is_legacy_cpu(os: &str, arch: &str, cpu_name: &str) -> bool {
    if os == "macos" && arch == "x86_64" {
        return true;
    }
    let lower = cpu_name.to_ascii_lowercase();
    if lower.trim().is_empty() {
        return false;
    }
    if lower.contains("pentium")
        || lower.contains("celeron")
        || lower.contains("core 2")
        || lower.contains("core(tm)2")
        || lower.contains("core2")
        || lower.contains("athlon")
        || lower.contains("phenom")
        || lower.contains("sempron")
        || lower.contains("fx-")
    {
        return true;
    }
    let toks = tokens_alnum_lower(&lower);

    // Old Xeon E3 / E5 / E7 / X56xx / X55xx / X54xx / X34xx / L56xx / W35xx / W36xx
    if toks.iter().any(|t| t == "xeon")
        && toks.iter().any(|t| {
            matches!(t.as_str(), "e3" | "e5" | "e7")
                || t.starts_with("x56")
                || t.starts_with("x55")
                || t.starts_with("x54")
                || t.starts_with("x34")
                || t.starts_with("l56")
                || t.starts_with("w35")
                || t.starts_with("w36")
        })
    {
        return true;
    }

    // AMD FX (space separated) or A4/A6/A8/A10/A12 APUs.
    if toks
        .iter()
        .any(|t| matches!(t.as_str(), "a4" | "a6" | "a8" | "a10" | "a12"))
        && (lower.contains("amd") || lower.contains("apu") || lower.contains("radeon"))
    {
        return true;
    }
    for (i, tok) in toks.iter().enumerate() {
        if tok == "fx" && toks.get(i + 1).and_then(|n| parse_leading_u32(n)).is_some() {
            return true;
        }
    }

    // Intel Core i3/i5/i7/i9: 1st-9th Gen are legacy; 10th+ Gen are modern.
    for (i, tok) in toks.iter().enumerate() {
        if matches!(tok.as_str(), "i3" | "i5" | "i7" | "i9") {
            if let Some(num) = toks.get(i + 1).and_then(|n| parse_leading_u32(n)) {
                if num < 10_000 {
                    return true;
                }
                return false;
            }
        }
    }

    // AMD Ryzen 1xxx/2xxx are legacy; 3xxx+ are modern.
    if let Some(pos) = toks.iter().position(|t| t == "ryzen") {
        for tok in toks.iter().skip(pos + 1).take(4) {
            if let Some(num) = parse_leading_u32(tok) {
                if (1000..=2999).contains(&num) {
                    return true;
                }
                if num >= 3000 {
                    return false;
                }
            }
        }
    }

    false
}

fn round_vram_gb(vram_mb: u64) -> f64 {
    if vram_mb == 0 {
        0.0
    } else {
        ((vram_mb as f64 / 1024.0) * 10.0).round() / 10.0
    }
}

pub fn classify_hardware(
    os: &str,
    arch: &str,
    cpu_name: &str,
    gpus: &[GpuInfo],
    total_ram_gb: f64,
) -> HardwareClassification {
    let gpu_names: Vec<String> = gpus.iter().map(|g| g.name.clone()).collect();
    let has_nvidia = gpu_names.iter().any(|g| is_nvidia_brand(&g.to_ascii_lowercase()));
    let snapdragon_chipset =
        detect_snapdragon_chipset(os, arch, cpu_name, &gpu_names).map(str::to_string);
    let has_snapdragon_npu = snapdragon_chipset.is_some();

    // 1. Apple Silicon M1+ (macOS arm64) -> Tier 2 Metal
    if os == "macos" && arch == "aarch64" {
        let best_gpu_name = gpus
            .first()
            .map(|g| g.name.clone())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                let brand = cpu_name.trim();
                (!brand.is_empty()).then(|| format!("{brand} (Apple Metal GPU)"))
            });
        let max_recommended_llm_tier = if total_ram_gb >= 30.0 {
            LlmTier::High9B
        } else if total_ram_gb >= 14.0 {
            LlmTier::Standard4B
        } else {
            LlmTier::Low2B
        };
        return HardwareClassification {
            hardware_tier: "capable_local".to_string(),
            best_gpu_name,
            best_gpu_vram_gb: (total_ram_gb * 10.0).round() / 10.0,
            recommended_starter_mode: "local_06b_17b".to_string(),
            recommended_asr_mode: AsrEngineMode::Qwen3Asr06B,
            recommended_backend: LlmBackend::Metal,
            recommended_tier: LlmTier::Low2B,
            legacy_hw_warning: false,
            max_recommended_llm_tier,
            snapdragon_chipset,
            has_snapdragon_npu,
            has_nvidia,
        };
    }

    // 2. Qualcomm Snapdragon X Plus / Elite / X2 Elite -> Tier 2 QnnNpu
    if has_snapdragon_npu {
        let best_gpu_name = gpus
            .first()
            .map(|g| g.name.clone())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| Some("Qualcomm Hexagon NPU".to_string()));
        let max_recommended_llm_tier = if total_ram_gb >= 14.0 {
            LlmTier::Standard4B
        } else {
            LlmTier::Low2B
        };
        return HardwareClassification {
            hardware_tier: "capable_local".to_string(),
            best_gpu_name,
            best_gpu_vram_gb: 0.0,
            recommended_starter_mode: "local_06b_17b".to_string(),
            recommended_asr_mode: AsrEngineMode::Qwen3Asr06B,
            recommended_backend: LlmBackend::QnnNpu,
            recommended_tier: LlmTier::Low2B,
            legacy_hw_warning: false,
            max_recommended_llm_tier,
            snapdragon_chipset,
            has_snapdragon_npu,
            has_nvidia,
        };
    }

    // 3. Qualifying discrete GPU >= 4GB VRAM (takes priority over old CPU!)
    const MIN_TIER2_VRAM_MB: u64 = 3800;
    let best_qualifying = gpus
        .iter()
        .filter_map(|g| {
            if g.vram_mb < MIN_TIER2_VRAM_MB {
                return None;
            }
            if is_qualifying_nvidia_gpu(&g.name) {
                Some((g, LlmBackend::Cuda, 1u8))
            } else if is_qualifying_amd_gpu(&g.name) {
                Some((g, LlmBackend::Vulkan, 0u8))
            } else {
                None
            }
        })
        .max_by(|a, b| a.0.vram_mb.cmp(&b.0.vram_mb).then_with(|| a.2.cmp(&b.2)));

    if let Some((best_gpu, backend, _)) = best_qualifying {
        let max_recommended_llm_tier = if best_gpu.vram_mb >= 11500 {
            LlmTier::High9B
        } else if best_gpu.vram_mb >= 7500 {
            LlmTier::Standard4B
        } else {
            LlmTier::Low2B
        };
        return HardwareClassification {
            hardware_tier: "capable_local".to_string(),
            best_gpu_name: Some(best_gpu.name.clone()),
            best_gpu_vram_gb: round_vram_gb(best_gpu.vram_mb),
            recommended_starter_mode: "local_06b_17b".to_string(),
            recommended_asr_mode: AsrEngineMode::Qwen3Asr06B,
            recommended_backend: backend,
            recommended_tier: LlmTier::Low2B,
            legacy_hw_warning: false,
            max_recommended_llm_tier,
            snapdragon_chipset,
            has_snapdragon_npu,
            has_nvidia,
        };
    }

    // 4. Fallback: pick best reported GPU for display, classify CPU into Tier 0 or Tier 1.
    let best_any = gpus
        .iter()
        .max_by_key(|g| g.vram_mb)
        .filter(|g| !g.name.trim().is_empty());
    let best_gpu_name = best_any.map(|g| g.name.clone());
    let best_gpu_vram_gb = best_any.map(|g| round_vram_gb(g.vram_mb)).unwrap_or(0.0);
    let legacy = is_legacy_cpu(os, arch, cpu_name);

    HardwareClassification {
        hardware_tier: if legacy {
            "legacy_cloud_recommended"
        } else {
            "lightweight_cpu"
        }
        .to_string(),
        best_gpu_name,
        best_gpu_vram_gb,
        recommended_starter_mode: "paraformer_only".to_string(),
        recommended_asr_mode: AsrEngineMode::SenseVoice,
        recommended_backend: LlmBackend::Cpu,
        recommended_tier: LlmTier::Low2B,
        legacy_hw_warning: legacy,
        max_recommended_llm_tier: LlmTier::Low2B,
        snapdragon_chipset,
        has_snapdragon_npu,
        has_nvidia,
    }
}

#[derive(Deserialize)]
struct RawHwProbe {
    drives: Vec<DriveInfo>,
    gpus: Vec<String>,
    #[serde(default)]
    reg_gpus: Vec<GpuInfo>,
    #[serde(default)]
    wmi_gpus: Vec<GpuInfo>,
    ram_bytes: u64,
    #[serde(default)]
    cpu_name: String,
}

#[cfg(target_os = "windows")]
fn query_nvidia_smi_gpus() -> Vec<GpuInfo> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let candidates = [
        "nvidia-smi",
        r"C:\Windows\System32\nvidia-smi.exe",
        r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe",
    ];
    for bin in candidates {
        let mut cmd = Command::new(bin);
        cmd.args([
            "--query-gpu=name,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
        if let Ok(output) = cmd.output() {
            if output.status.success() {
                let parsed = parse_nvidia_smi_csv(&String::from_utf8_lossy(&output.stdout));
                if !parsed.is_empty() {
                    return parsed;
                }
            }
        }
    }
    Vec::new()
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
$wmi_gpus = @(Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | Where-Object { $_.Name } | ForEach-Object {
  $vramBytes = if ($null -ne $_.AdapterRAM) { [uint64]$_.AdapterRAM } else { [uint64]0 }
  [PSCustomObject]@{
    name = [string]$_.Name
    vram_mb = [uint64][math]::Floor([double]$vramBytes / 1MB)
  }
})
$reg_gpus = @(Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\00*' -ErrorAction SilentlyContinue | Where-Object { $_.DriverDesc } | ForEach-Object {
  $raw = $_.'HardwareInformation.qwMemorySize'
  $vramBytes = [uint64]0
  if ($raw -is [byte[]] -and $raw.Length -ge 8) {
    $vramBytes = [BitConverter]::ToUInt64($raw, 0)
  } elseif ($null -ne $raw) {
    try { $vramBytes = [uint64]$raw } catch { $vramBytes = [uint64]0 }
  }
  [PSCustomObject]@{
    name = [string]$_.DriverDesc
    vram_mb = [uint64][math]::Floor([double]$vramBytes / 1MB)
  }
})
$gpus = @($wmi_gpus | ForEach-Object { $_.name })
$ram = (Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty TotalPhysicalMemory)
$cpu = (Get-CimInstance Win32_Processor -ErrorAction SilentlyContinue | Select-Object -First 1 -ExpandProperty Name)
if (-not $cpu) {
  $cpu = (Get-ItemProperty 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0' -Name ProcessorNameString -ErrorAction SilentlyContinue).ProcessorNameString
}
[PSCustomObject]@{ drives = $drives; gpus = $gpus; reg_gpus = $reg_gpus; wmi_gpus = $wmi_gpus; ram_bytes = [uint64]($ram); cpu_name = [string]$cpu } | ConvertTo-Json -Compress -Depth 4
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
        reg_gpus: Vec::new(),
        wmi_gpus: Vec::new(),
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

    let gpu_label = if std::env::consts::ARCH == "aarch64" {
        format!("{cpu_brand} (Apple Metal GPU)")
    } else {
        cpu_brand.clone()
    };
    let wmi_gpus = if std::env::consts::ARCH == "aarch64" {
        vec![GpuInfo {
            name: gpu_label.clone(),
            vram_mb: ram_bytes / (1024 * 1024),
        }]
    } else {
        Vec::new()
    };

    RawHwProbe {
        drives,
        gpus: vec![gpu_label],
        reg_gpus: Vec::new(),
        wmi_gpus,
        ram_bytes,
        cpu_name: cpu_brand,
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn probe_host_hw() -> RawHwProbe {
    RawHwProbe {
        drives: Vec::new(),
        gpus: Vec::new(),
        reg_gpus: Vec::new(),
        wmi_gpus: Vec::new(),
        ram_bytes: 16 * 1024 * 1024 * 1024,
        cpu_name: String::new(),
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
    #[cfg(target_os = "windows")]
    let nvidia_gpus = query_nvidia_smi_gpus();
    #[cfg(not(target_os = "windows"))]
    let nvidia_gpus: Vec<GpuInfo> = Vec::new();

    let mut gpu_infos = merge_gpu_infos(&nvidia_gpus, &probe.reg_gpus, &probe.wmi_gpus);
    if gpu_infos.is_empty() && !probe.gpus.is_empty() {
        gpu_infos = probe
            .gpus
            .iter()
            .map(|name| GpuInfo {
                name: name.clone(),
                vram_mb: 0,
            })
            .collect();
    }

    let classified = classify_hardware(&os, &arch, &probe.cpu_name, &gpu_infos, total_ram_gb);
    let gpu_names = if !gpu_infos.is_empty() {
        gpu_infos.into_iter().map(|g| g.name).collect()
    } else {
        probe.gpus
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
        snapdragon_chipset: classified.snapdragon_chipset,
        has_snapdragon_npu: classified.has_snapdragon_npu,
        gpu_names,
        has_nvidia: classified.has_nvidia,
        total_ram_gb: (total_ram_gb * 10.0).round() / 10.0,
        drives,
        default_models_dir,
        existing_models_dir,
        recommended_tier: classified.recommended_tier,
        recommended_backend: classified.recommended_backend,
        system_audio: probe_system_audio_capture(),
        hardware_tier: classified.hardware_tier,
        best_gpu_name: classified.best_gpu_name,
        best_gpu_vram_gb: classified.best_gpu_vram_gb,
        recommended_starter_mode: classified.recommended_starter_mode,
        recommended_asr_mode: classified.recommended_asr_mode,
        legacy_hw_warning: classified.legacy_hw_warning,
        max_recommended_llm_tier: classified.max_recommended_llm_tier,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::paths::parse_versioned_dylib_name;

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
        assert_eq!(
            tier_spec(LlmTier::Low2B).filename,
            "qwen3-1.7b-lora-v2_1-dpo-q6_k.gguf"
        );
        assert_eq!(tier_spec(LlmTier::Low2B).size_mb, 1352);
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
        assert_eq!(s06.max_total_len, 1024);
        assert_eq!(s06.max_new_tokens, 448);
        let u06_cn = build_qwen3_file_urls(DownloadMirror::CnMirror, "", &s06, &s06.files[0]);
        assert!(u06_cn[0].starts_with("https://www.modelscope.cn/models/zengshuishui/Qwen3-ASR-onnx/resolve/master/model_0.6B/"));
        let u06_gh = build_qwen3_file_urls(DownloadMirror::GithubOfficial, "", &s06, &s06.files[0]);
        assert!(u06_gh[0].starts_with("https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/main/"));

        let s17 = qwen3_asr_spec("qwen3_asr_17b").unwrap();
        assert_eq!(s17.variant, "1.7b");
        assert_eq!(s17.dir_name, "qwen3-asr-1.7b");
        assert_eq!(s17.files.len(), 6);
        assert_eq!(s17.max_total_len, 1024);
        assert_eq!(s17.max_new_tokens, 448);
        let u17_cn = build_qwen3_file_urls(DownloadMirror::CnMirror, "", &s17, &s17.files[2]);
        assert_eq!(
            u17_cn[0],
            "https://www.modelscope.cn/models/zengshuishui/Qwen3-ASR-onnx/resolve/master/model_1.7B/decoder.int8.onnx"
        );
        assert!(qwen3_asr_spec("unknown").is_none());
    }

    #[test]
    fn classify_hardware_covers_all_three_tiers_and_vram_rules() {
        let gpu = |name: &str, vram_mb: u64| GpuInfo {
            name: name.to_string(),
            vram_mb,
        };

        let c_9400_3060 = classify_hardware(
            "windows",
            "x86_64",
            "Intel(R) Core(TM) i5-9400F CPU @ 2.90GHz",
            &[gpu("NVIDIA GeForce RTX 3060", 12288)],
            16.0,
        );
        assert_eq!(c_9400_3060.hardware_tier, "capable_local");
        assert_eq!(c_9400_3060.recommended_backend, LlmBackend::Cuda);
        assert_eq!(c_9400_3060.recommended_tier, LlmTier::Low2B);
        assert_eq!(c_9400_3060.max_recommended_llm_tier, LlmTier::High9B);
        assert_eq!(c_9400_3060.recommended_starter_mode, "local_06b_17b");
        assert_eq!(c_9400_3060.recommended_asr_mode, AsrEngineMode::Qwen3Asr06B);
        assert!(!c_9400_3060.legacy_hw_warning);
        assert_eq!(c_9400_3060.best_gpu_vram_gb, 12.0);

        let c_12450h = classify_hardware(
            "windows",
            "x86_64",
            "12th Gen Intel(R) Core(TM) i5-12450H",
            &[gpu("Intel(R) UHD Graphics", 0)],
            16.0,
        );
        assert_eq!(c_12450h.hardware_tier, "lightweight_cpu");
        assert_eq!(c_12450h.recommended_backend, LlmBackend::Cpu);
        assert_eq!(c_12450h.recommended_starter_mode, "paraformer_only");
        assert_eq!(c_12450h.recommended_asr_mode, AsrEngineMode::SenseVoice);
        assert!(!c_12450h.legacy_hw_warning);

        let c_8700 = classify_hardware(
            "windows",
            "x86_64",
            "Intel(R) Core(TM) i7-8700 CPU @ 3.20GHz",
            &[gpu("Intel(R) UHD Graphics 630", 0)],
            16.0,
        );
        assert_eq!(c_8700.hardware_tier, "legacy_cloud_recommended");
        assert_eq!(c_8700.recommended_backend, LlmBackend::Cpu);
        assert_eq!(c_8700.recommended_starter_mode, "paraformer_only");
        assert!(c_8700.legacy_hw_warning);

        let c_2600_gt1030 = classify_hardware(
            "windows",
            "x86_64",
            "AMD Ryzen 5 2600 Six-Core Processor",
            &[gpu("NVIDIA GeForce GT 1030", 2048)],
            16.0,
        );
        assert_eq!(c_2600_gt1030.hardware_tier, "legacy_cloud_recommended");
        assert!(c_2600_gt1030.legacy_hw_warning);

        let c_5600_1050_2g = classify_hardware(
            "windows",
            "x86_64",
            "AMD Ryzen 5 5600 6-Core Processor",
            &[gpu("NVIDIA GeForce GTX 1050", 2048)],
            16.0,
        );
        assert_eq!(c_5600_1050_2g.hardware_tier, "lightweight_cpu");
        assert!(!c_5600_1050_2g.legacy_hw_warning);

        let c_5600_1050ti_4g = classify_hardware(
            "windows",
            "x86_64",
            "AMD Ryzen 5 5600 6-Core Processor",
            &[gpu("NVIDIA GeForce GTX 1050 Ti", 4096)],
            16.0,
        );
        assert_eq!(c_5600_1050ti_4g.hardware_tier, "capable_local");
        assert_eq!(c_5600_1050ti_4g.recommended_backend, LlmBackend::Cuda);
        assert_eq!(c_5600_1050ti_4g.max_recommended_llm_tier, LlmTier::Low2B);

        let c_7840hs_780m = classify_hardware(
            "windows",
            "x86_64",
            "AMD Ryzen 7 7840HS w/ Radeon 780M Graphics",
            &[gpu("AMD Radeon 780M Graphics", 4096)],
            16.0,
        );
        assert_eq!(c_7840hs_780m.hardware_tier, "lightweight_cpu");
        assert!(!c_7840hs_780m.legacy_hw_warning);

        let c_rx6600 = classify_hardware(
            "windows",
            "x86_64",
            "AMD Ryzen 5 5600 6-Core Processor",
            &[gpu("AMD Radeon RX 6600", 8192)],
            16.0,
        );
        assert_eq!(c_rx6600.hardware_tier, "capable_local");
        assert_eq!(c_rx6600.recommended_backend, LlmBackend::Vulkan);
        assert_eq!(c_rx6600.max_recommended_llm_tier, LlmTier::Standard4B);

        let c_rx6500xt = classify_hardware(
            "windows",
            "x86_64",
            "AMD Ryzen 5 5600 6-Core Processor",
            &[gpu("AMD Radeon RX 6500 XT", 4096)],
            16.0,
        );
        assert_eq!(c_rx6500xt.hardware_tier, "capable_local");
        assert_eq!(c_rx6500xt.recommended_backend, LlmBackend::Vulkan);
        assert_eq!(c_rx6500xt.max_recommended_llm_tier, LlmTier::Low2B);

        let c_intel_mac = classify_hardware(
            "macos",
            "x86_64",
            "Intel(R) Core(TM) i9-9880H CPU @ 2.30GHz",
            &[gpu("Intel UHD Graphics 630", 0)],
            16.0,
        );
        assert_eq!(c_intel_mac.hardware_tier, "legacy_cloud_recommended");
        assert_eq!(c_intel_mac.recommended_backend, LlmBackend::Cpu);
        assert!(c_intel_mac.legacy_hw_warning);

        let c_m1_8g = classify_hardware(
            "macos",
            "aarch64",
            "Apple M1",
            &[gpu("Apple M1 (Apple Metal GPU)", 8192)],
            8.0,
        );
        assert_eq!(c_m1_8g.hardware_tier, "capable_local");
        assert_eq!(c_m1_8g.recommended_backend, LlmBackend::Metal);
        assert_eq!(c_m1_8g.max_recommended_llm_tier, LlmTier::Low2B);

        let c_m4_16g = classify_hardware(
            "macos",
            "aarch64",
            "Apple M4",
            &[gpu("Apple M4 (Apple Metal GPU)", 16384)],
            16.0,
        );
        assert_eq!(c_m4_16g.hardware_tier, "capable_local");
        assert_eq!(c_m4_16g.recommended_backend, LlmBackend::Metal);
        assert_eq!(c_m4_16g.max_recommended_llm_tier, LlmTier::Standard4B);

        let c_m4max_36g = classify_hardware(
            "macos",
            "aarch64",
            "Apple M4 Max",
            &[gpu("Apple M4 Max (Apple Metal GPU)", 36864)],
            36.0,
        );
        assert_eq!(c_m4max_36g.hardware_tier, "capable_local");
        assert_eq!(c_m4max_36g.recommended_backend, LlmBackend::Metal);
        assert_eq!(c_m4max_36g.max_recommended_llm_tier, LlmTier::High9B);

        let c_snapdragon = classify_hardware(
            "windows",
            "aarch64",
            "Snapdragon(R) X Plus - X1P42100 - Qualcomm(R) Oryon(TM) CPU",
            &[gpu("Qualcomm(R) Adreno(TM) X1-45 GPU", 0)],
            16.0,
        );
        assert_eq!(c_snapdragon.hardware_tier, "capable_local");
        assert_eq!(c_snapdragon.recommended_backend, LlmBackend::QnnNpu);
        assert_eq!(c_snapdragon.max_recommended_llm_tier, LlmTier::Standard4B);
    }

    #[test]
    fn gpu_csv_parse_merge_and_legacy_cpu_edge_cases() {
        let parsed = parse_nvidia_smi_csv(
            "NVIDIA GeForce RTX 3060, 12288\nNVIDIA GeForce GTX 1050 Ti, 4096\n",
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].vram_mb, 12288);
        let merged = merge_gpu_infos(
            &parsed,
            &[GpuInfo {
                name: "NVIDIA GeForce RTX 3060".to_string(),
                vram_mb: 12280,
            }],
            &[
                GpuInfo {
                    name: "NVIDIA GeForce RTX 3060".to_string(),
                    vram_mb: 4095,
                },
                GpuInfo {
                    name: "Intel(R) UHD Graphics 630".to_string(),
                    vram_mb: 1024,
                },
            ],
        );
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].vram_mb, 12288);

        assert!(is_legacy_cpu("windows", "x86_64", "Intel(R) Xeon(R) CPU E5-2678 v3"));
        assert!(is_legacy_cpu("windows", "x86_64", "Intel(R) Celeron(R) N4020"));
        assert!(is_legacy_cpu("windows", "x86_64", "AMD Athlon 3000G"));
        assert!(is_legacy_cpu("windows", "x86_64", "AMD FX-8350 Eight-Core"));
        assert!(is_legacy_cpu("windows", "x86_64", "AMD A10-7850K APU"));
        assert!(!is_legacy_cpu("windows", "x86_64", "Intel(R) Core(TM) Ultra 7 155H"));
        assert!(!is_legacy_cpu("windows", "x86_64", "AMD Ryzen 5 5600"));
        assert!(!is_qualifying_amd_gpu("AMD Radeon RX 580 2048SP"));
        assert!(!is_qualifying_amd_gpu("AMD Radeon RX 5700 XT"));
        assert!(!is_qualifying_amd_gpu("AMD Radeon RX 6400"));
        assert!(!is_qualifying_nvidia_gpu("NVIDIA GeForce GTX 970"));
        assert!(!is_qualifying_nvidia_gpu("NVIDIA GeForce MX450"));
    }

    #[test]
    fn are_configured_assets_ready_allows_completed_asr_only_and_cloud() {
        let base = std::env::temp_dir().join(format!(
            "shion_type_ready_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let asr_dir = base.join("asr");
        fs::create_dir_all(&asr_dir).unwrap();
        fs::write(asr_dir.join("tokens.txt"), b"tok").unwrap();
        fs::write(asr_dir.join("encoder.int8.onnx"), b"enc").unwrap();
        fs::write(asr_dir.join("decoder.int8.onnx"), b"dec").unwrap();

        let mut cfg = AppConfig::default();
        cfg.asr_model_dir = asr_dir.to_string_lossy().to_string();
        cfg.llm_binary_path = base.join("missing-llama.exe").to_string_lossy().to_string();
        cfg.llm_model_path = String::new();
        cfg.setup_completed = false;
        assert!(!are_configured_assets_ready(&cfg));

        cfg.setup_completed = true;
        assert!(are_configured_assets_ready(&cfg));

        cfg.engine_source = EngineSource::Cloud;
        cfg.cloud_api.api_key = String::new();
        assert!(are_configured_assets_ready(&cfg));

        cfg.setup_completed = false;
        assert!(!are_configured_assets_ready(&cfg));
        cfg.cloud_api.api_key = "sk-test".to_string();
        assert!(are_configured_assets_ready(&cfg));

        let _ = fs::remove_dir_all(&base);
    }
}
