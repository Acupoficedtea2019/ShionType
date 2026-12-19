use crate::domain::specs::{Qwen3AsrFileSpec, Qwen3AsrModelSpec, WHISPER_TURBO_HF_REPO, WHISPER_TURBO_MODEL_FILENAME, WHISPER_TURBO_MODEL_MB};
use crate::domain::{DownloadMirror, LlmBackend};
use crate::infra::paths::{ensure_executable_bit, ensure_macos_dylib_symlinks};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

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

pub const DIAR_SEG_ARCHIVE_NAME: &str = "sherpa-onnx-pyannote-segmentation-3-0.tar.bz2";
pub const DIAR_SEG_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2";
pub const DIAR_SEG_MB: f64 = 6.6;

pub const DIAR_EMB_FILENAME: &str = "3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";
pub const DIAR_EMB_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";
pub const DIAR_EMB_MB: f64 = 27.0;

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

pub fn build_qwen3_file_urls(
    mirror: DownloadMirror,
    custom_base: &str,
    spec: &Qwen3AsrModelSpec,
    fspec: &Qwen3AsrFileSpec,
) -> Vec<String> {
    let ms_url = (!spec.modelscope_repo.is_empty() && !fspec.modelscope_path.is_empty()).then(|| {
        format!(
            "https://www.modelscope.cn/models/{}/resolve/master/{}",
            spec.modelscope_repo, fspec.modelscope_path
        )
    });
    let hf_mirror_url = format!(
        "https://hf-mirror.com/{}/resolve/main/{}",
        spec.hf_repo, fspec.rel_path
    );
    let hf_official_url = format!(
        "https://huggingface.co/{}/resolve/main/{}",
        spec.hf_repo, fspec.rel_path
    );
    match mirror {
        DownloadMirror::CnMirror => {
            let mut out = Vec::new();
            if let Some(ms) = ms_url {
                out.push(ms);
            }
            out.push(hf_mirror_url);
            out.push(hf_official_url);
            out
        }
        DownloadMirror::GithubOfficial => {
            let mut out = vec![hf_official_url];
            if let Some(ms) = ms_url {
                out.push(ms);
            }
            out.push(hf_mirror_url);
            out
        }
        DownloadMirror::Custom => {
            let trimmed = custom_base.trim().trim_end_matches('/');
            if trimmed.is_empty() {
                let mut out = Vec::new();
                if let Some(ms) = ms_url {
                    out.push(ms);
                }
                out.push(hf_mirror_url);
                out.push(hf_official_url);
                out
            } else {
                let mut out = vec![format!("{trimmed}/{}", fspec.rel_path)];
                if !fspec.modelscope_path.is_empty() {
                    out.push(format!("{trimmed}/{}", fspec.modelscope_path));
                }
                if let Some(ms) = ms_url {
                    out.push(ms);
                }
                out.push(hf_official_url);
                out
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

#[derive(Debug, Clone)]
pub struct MirrorConfig {
    pub mirror: DownloadMirror,
    pub custom_base: String,
}

impl MirrorConfig {
    pub fn new(mirror: DownloadMirror, custom_base: impl Into<String>) -> Self {
        Self {
            mirror,
            custom_base: custom_base.into(),
        }
    }

    pub fn github_urls(&self, gh_url: &str, filename: &str) -> Vec<String> {
        build_github_urls(self.mirror, &self.custom_base, gh_url, filename)
    }

    pub fn hf_urls(&self, repo: &str, filename: &str) -> Vec<String> {
        build_hf_urls(self.mirror, &self.custom_base, repo, filename)
    }

    pub fn qwen3_urls(&self, spec: &Qwen3AsrModelSpec, fspec: &Qwen3AsrFileSpec) -> Vec<String> {
        build_qwen3_file_urls(self.mirror, &self.custom_base, spec, fspec)
    }
}

fn shared_download_client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(12))
                .user_agent("ShionType/0.9.6")
                .build()
                .map_err(|e| format!("创建下载客户端失败: {e}"))
        })
        .as_ref()
        .map_err(|e| e.clone())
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
    let client = shared_download_client()?;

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

        let resp = match tokio::time::timeout(Duration::from_secs(20), req.send()).await {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => {
                last_err = format!("连接 {url} 失败: {e}");
                continue;
            }
            Err(_) => {
                last_err = format!("连接 {url} 超时 (20s)");
                continue;
            }
        };

        let status = resp.status();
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

        'stream_loop: loop {
            let chunk_deadline = tokio::time::Instant::now() + Duration::from_secs(30);
            let chunk_res = loop {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err("用户已取消安装".to_string());
                }
                let rem = chunk_deadline.saturating_duration_since(tokio::time::Instant::now());
                if rem.is_zero() {
                    stream_err = Some("下载数据流读取超时 (30s)".to_string());
                    break 'stream_loop;
                }
                let step = rem.min(Duration::from_millis(400));
                match tokio::time::timeout(step, stream.chunk()).await {
                    Ok(Ok(Some(bytes))) => break Ok(bytes),
                    Ok(Ok(None)) => break 'stream_loop,
                    Ok(Err(e)) => break Err(e),
                    Err(_) => continue,
                }
            };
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

pub fn flatten_runtime_dir(
    src_dir: &Path,
    dest_dir: &Path,
    extra_binaries: &[&str],
) -> Result<(), String> {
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
                let keep = extra_binaries.contains(&fname)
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

pub fn flatten_llama_dir(src_dir: &Path, dest_dir: &Path) -> Result<(), String> {
    flatten_runtime_dir(src_dir, dest_dir, &["llama-server", "llama-server.exe"])
}

pub fn flatten_whisper_dir(src_dir: &Path, dest_dir: &Path) -> Result<(), String> {
    flatten_runtime_dir(
        src_dir,
        dest_dir,
        &[
            "whisper-server",
            "whisper-server.exe",
            "whisper-cli",
            "whisper-cli.exe",
        ],
    )
}

#[allow(dead_code)]
pub fn move_matching_files_recursive(
    src_dir: &Path,
    dest_dir: &Path,
    names: &[&str],
) -> Result<(), String> {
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

pub fn find_file_recursive(dir: &Path, target_name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_file_recursive(&p, target_name) {
                return Some(found);
            }
        } else if p
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|n| n == target_name)
        {
            return Some(p);
        }
    }
    None
}

pub fn resolve_diarization_models(diar_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let seg = find_file_recursive(diar_dir, "model.onnx")
        .or_else(|| find_file_recursive(diar_dir, "model.int8.onnx"))?;
    let emb = diar_dir.join(DIAR_EMB_FILENAME);
    if seg.is_file() && emb.is_file() {
        Some((seg, emb))
    } else {
        None
    }
}

pub struct AssetManager;

impl AssetManager {
    pub async fn download_and_extract<F>(
        urls: &[String],
        archive_dest: &Path,
        expected_mb: f64,
        extract_dir: &Path,
        format: ArchiveFormat,
        cancel_flag: &AtomicBool,
        on_progress: F,
    ) -> Result<(), String>
    where
        F: FnMut(f64, f64, f64, f64),
    {
        download_file_resumable(urls, archive_dest, expected_mb, cancel_flag, on_progress).await?;
        run_tar_extract_fmt(archive_dest, extract_dir, format)?;
        let _ = fs::remove_file(archive_dest);
        Ok(())
    }

    pub async fn ensure_diarization_bundle<F>(
        diar_dir: &Path,
        mirror_cfg: &MirrorConfig,
        cancel_flag: &AtomicBool,
        mut on_progress: F,
    ) -> Result<(PathBuf, PathBuf), String>
    where
        F: FnMut(f64, String),
    {
        if let Some(paths) = resolve_diarization_models(diar_dir) {
            return Ok(paths);
        }

        fs::create_dir_all(diar_dir).map_err(|e| format!("创建声纹模型目录失败: {e}"))?;

        if find_file_recursive(diar_dir, "model.onnx").is_none() {
            let seg_archive = diar_dir.join(DIAR_SEG_ARCHIVE_NAME);
            let urls = mirror_cfg.github_urls(DIAR_SEG_URL, DIAR_SEG_ARCHIVE_NAME);
            on_progress(
                5.0,
                "正在下载声纹说话人切分模型 (Pyannote 6.6 MB)...".to_string(),
            );
            Self::download_and_extract(
                &urls,
                &seg_archive,
                DIAR_SEG_MB,
                diar_dir,
                ArchiveFormat::TarBz2,
                cancel_flag,
                |pct, dl, tot, _| {
                    on_progress(
                        pct * 0.25,
                        format!("正在下载说话人切分模型 ({dl:.1}/{tot:.1} MB)"),
                    );
                },
            )
            .await?;
        }

        let emb_dest = diar_dir.join(DIAR_EMB_FILENAME);
        if !emb_dest.is_file() {
            let urls = mirror_cfg.github_urls(DIAR_EMB_URL, DIAR_EMB_FILENAME);
            on_progress(
                30.0,
                "正在下载中文声纹识别模型 (3D-Speaker 27 MB)...".to_string(),
            );
            download_file_resumable(
                &urls,
                &emb_dest,
                DIAR_EMB_MB,
                cancel_flag,
                |pct, dl, tot, _| {
                    on_progress(
                        25.0 + pct * 0.75,
                        format!("正在下载 3D-Speaker 声纹模型 ({dl:.1}/{tot:.1} MB)"),
                    );
                },
            )
            .await?;
        }

        resolve_diarization_models(diar_dir)
            .ok_or_else(|| "声纹模型下载完成但未找到预期的 ONNX 文件".to_string())
    }

    pub async fn ensure_whisper_turbo_bundle<F>(
        mirror_cfg: &MirrorConfig,
        use_cuda: bool,
        bin_path: &Path,
        bin_dir: &Path,
        model_path: &Path,
        tmp_dir: &Path,
        cancel_flag: &AtomicBool,
        mut on_progress: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str, f64, f64, f64, f64, String),
    {
        fs::create_dir_all(tmp_dir).map_err(|e| format!("创建临时目录失败: {e}"))?;

        let bin_ready = bin_path.is_file() && (!use_cuda || bin_dir.join("ggml-cuda.dll").is_file());
        if !bin_ready {
            if cfg!(target_os = "windows") && std::env::consts::ARCH == "x86_64" {
                let (fname, gh_url, mb_hint) = whisper_windows_archive(use_cuda);
                let zip_dest = tmp_dir.join(fname);
                let urls = mirror_cfg.github_urls(gh_url, fname);
                on_progress("binary", 1.0, 0.0, mb_hint, 0.0, format!("正在下载 {fname}..."));
                download_file_resumable(&urls, &zip_dest, mb_hint, cancel_flag, |pct, dl, tot, speed| {
                    on_progress(
                        "binary",
                        pct * 0.50,
                        dl,
                        tot,
                        speed,
                        format!("正在下载 whisper-server ({dl:.1}/{tot:.1} MB)..."),
                    );
                })
                .await?;

                on_progress("binary", 52.0, mb_hint, mb_hint, 0.0, format!("正在解压 {fname}..."));
                let extract_dir = tmp_dir.join("whisper_extract");
                let _ = fs::remove_dir_all(&extract_dir);
                run_tar_extract_fmt(&zip_dest, &extract_dir, ArchiveFormat::Zip)
                    .and_then(|_| flatten_whisper_dir(&extract_dir, bin_dir))?;
                let _ = fs::remove_file(&zip_dest);
                let _ = fs::remove_dir_all(&extract_dir);
            } else if !bin_path.is_file() {
                return Err(format!("请先将 whisper-server 放入 {}", bin_dir.display()));
            }
        }

        if !model_path.is_file() {
            let urls = mirror_cfg.hf_urls(WHISPER_TURBO_HF_REPO, WHISPER_TURBO_MODEL_FILENAME);
            on_progress(
                "model",
                55.0,
                0.0,
                WHISPER_TURBO_MODEL_MB,
                0.0,
                "正在下载 Whisper-Large-v3-Turbo (Q5_0)...".to_string(),
            );
            download_file_resumable(
                &urls,
                model_path,
                WHISPER_TURBO_MODEL_MB,
                cancel_flag,
                |pct, dl, tot, speed| {
                    on_progress(
                        "model",
                        55.0 + pct * 0.40,
                        dl,
                        tot,
                        speed,
                        format!("正在下载 Whisper-Large-v3-Turbo ({dl:.1}/{tot:.1} MB)..."),
                    );
                },
            )
            .await?;
        }

        Ok(())
    }

    pub async fn ensure_qwen3_asr_bundle<F>(
        mirror_cfg: &MirrorConfig,
        spec: &Qwen3AsrModelSpec,
        target_dir: &Path,
        cancel_flag: &AtomicBool,
        mut on_progress: F,
    ) -> Result<(), String>
    where
        F: FnMut(f64, f64, f64, f64, String),
    {
        fs::create_dir_all(target_dir).map_err(|e| format!("创建模型目录失败: {e}"))?;

        let mirror_label = match mirror_cfg.mirror {
            DownloadMirror::CnMirror => "魔搭 ModelScope 国内镜像",
            DownloadMirror::GithubOfficial => "HuggingFace 官方源",
            DownloadMirror::Custom => "自定义镜像源",
            DownloadMirror::LocalOffline => "本地离线模式",
        };

        let mut completed_mb = 0.0_f64;
        for fspec in spec.files {
            if cancel_flag.load(Ordering::Relaxed) {
                return Err("用户已取消 Qwen3-ASR 下载".to_string());
            }
            let dest = target_dir.join(fspec.rel_path);
            let exists_non_empty = dest.is_file()
                && fs::metadata(&dest).map(|m| m.len() > 0).unwrap_or(false);
            if exists_non_empty {
                completed_mb = (completed_mb + fspec.size_mb).min(spec.total_mb);
                on_progress(
                    (completed_mb / spec.total_mb) * 95.0,
                    completed_mb,
                    spec.total_mb,
                    0.0,
                    format!("已跳过完整文件：{}", fspec.rel_path),
                );
                continue;
            }

            let urls = mirror_cfg.qwen3_urls(spec, fspec);
            on_progress(
                ((completed_mb / spec.total_mb) * 95.0).max(0.5),
                completed_mb,
                spec.total_mb,
                0.0,
                format!("正在通过 [{mirror_label}] 准备下载 {}...", fspec.rel_path),
            );

            download_file_resumable(
                &urls,
                &dest,
                fspec.size_mb,
                cancel_flag,
                |_, dl_mb, _tot_mb, speed| {
                    let overall_dl = (completed_mb + dl_mb).min(spec.total_mb);
                    let overall_pct = ((overall_dl / spec.total_mb) * 95.0).clamp(0.5, 95.0);
                    on_progress(
                        overall_pct,
                        overall_dl,
                        spec.total_mb,
                        speed,
                        format!(
                            "[{mirror_label}] 正在下载 {} ({overall_dl:.1}/{:.1} MB)...",
                            fspec.rel_path, spec.total_mb
                        ),
                    );
                },
            )
            .await?;
            completed_mb = (completed_mb + fspec.size_mb).min(spec.total_mb);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::specs::qwen3_asr_spec;

    #[test]
    fn mirror_config_builds_expected_urls() {
        let cn = MirrorConfig::new(DownloadMirror::CnMirror, "");
        let hf = cn.hf_urls("unsloth/Qwen3.5-4B-GGUF", "Qwen3.5-4B-Q4_K_M.gguf");
        assert!(hf[0].starts_with("https://hf-mirror.com/"));

        let gh = cn.github_urls(
            "https://github.com/ggml-org/llama.cpp/releases/download/b13171/a.zip",
            "a.zip",
        );
        assert!(gh[0].starts_with("https://gh-proxy.com/"));

        let s06 = qwen3_asr_spec("0.6b").unwrap();
        let q3 = cn.qwen3_urls(&s06, &s06.files[0]);
        assert!(q3[0].starts_with("https://www.modelscope.cn/"));
    }

    #[test]
    fn flatten_runtime_dir_unifies_llama_and_whisper_binaries() {
        let base = std::env::temp_dir().join(format!(
            "shion_type_assets_flatten_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let src = base.join("src");
        let dst = base.join("dst");
        fs::create_dir_all(src.join("nested")).unwrap();
        fs::write(src.join("nested").join("whisper-server"), b"bin").unwrap();
        fs::write(src.join("nested").join("libwhisper.dylib"), b"dylib").unwrap();
        fs::write(src.join("nested").join("README.md"), b"doc").unwrap();

        flatten_whisper_dir(&src, &dst).unwrap();
        assert!(dst.join("whisper-server").is_file());
        assert!(dst.join("libwhisper.dylib").is_file());
        assert!(!dst.join("README.md").exists());

        let _ = fs::remove_dir_all(&base);
    }
}
