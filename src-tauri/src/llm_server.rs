use crate::domain::LlmBackend;
use crate::infra::paths::{find_geniex_binary, resolve_workspace_or_exe_path};
use crate::infra::sidecar::{resolve_bin_dir, SidecarLaunchSpec, SidecarProcess};
use std::path::Path;
use std::time::Duration;

pub fn parse_port_from_url(base_url: &str) -> u16 {
    crate::infra::sidecar::parse_port_from_url(base_url, 18080)
}

pub fn build_llama_server_args(
    model_path: &Path,
    port: u16,
    backend: LlmBackend,
    threads: usize,
    enable_speculative: bool,
    enable_advanced_kv: bool,
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-m".to_string(),
        model_path.to_string_lossy().into_owned(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
    ];

    match backend {
        LlmBackend::Cuda | LlmBackend::Metal | LlmBackend::OpenCl | LlmBackend::Vulkan => {
            args.push("-ngl".to_string());
            args.push("99".to_string());
        }
        LlmBackend::Cpu | LlmBackend::QnnNpu => {
            args.push("-ngl".to_string());
            args.push("0".to_string());
            args.push("-t".to_string());
            args.push(threads.to_string());
        }
    }

    let is_metal = backend == LlmBackend::Metal;
    args.extend([
        "-c".to_string(),
        if is_metal { "4096" } else { "8192" }.to_string(),
    ]);
    if !is_metal {
        args.extend([
            "-ctk".to_string(),
            "q8_0".to_string(),
            "-ctv".to_string(),
            "q8_0".to_string(),
        ]);
    }
    args.extend([
        "--cache-prompt".to_string(),
        "--chat-template-kwargs".to_string(),
        r#"{"enable_thinking":false}"#.to_string(),
    ]);

    if enable_advanced_kv {
        if is_metal {
            args.extend(["-np".to_string(), "2".to_string()]);
        } else {
            args.extend([
                "-np".to_string(),
                "1".to_string(),
                "-fa".to_string(),
                "on".to_string(),
                "--cache-reuse".to_string(),
                "256".to_string(),
            ]);
        }
    }

    if enable_speculative && !is_metal {
        args.extend([
            "--spec-type".to_string(),
            "ngram-simple".to_string(),
            "--spec-ngram-simple-size-n".to_string(),
            "4".to_string(),
            "--spec-ngram-simple-size-m".to_string(),
            "16".to_string(),
            "--spec-ngram-simple-min-hits".to_string(),
            "1".to_string(),
        ]);
    }

    args
}

#[allow(dead_code)]
pub type LlamaServerHandle = SidecarProcess;

fn spawn_geniex_sidecar(binary_raw: &str) -> Result<SidecarProcess, String> {
    let cand = resolve_workspace_or_exe_path(binary_raw);
    let geniex_path = if cand.is_file() {
        cand
    } else if let Some(found) = find_geniex_binary() {
        found
    } else {
        return Err(
            "未找到高通 GenieX 可执行文件 (geniex.exe)，请在安装向导中重新安装或配置 GenieX"
                .to_string(),
        );
    };

    let log_dir = geniex_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let spec = SidecarLaunchSpec {
        label: "GenieX NPU 服务".to_string(),
        binary: geniex_path,
        working_dir: None,
        args: vec!["serve".to_string()],
        log_path: log_dir.join("geniex-server.log"),
        merge_stdout_to_log: false,
        startup_grace: Duration::from_millis(300),
        fallback_log_patterns: Vec::new(),
        macos_dyld_dir: None,
    };
    SidecarProcess::spawn_profiles(
        &[spec],
        "GenieX NPU 服务启动失败",
        Some("请检查是否已导入 Qwen3-4B QNN 模型"),
    )
}

pub fn spawn_llm_sidecar(
    binary_raw: &str,
    model_raw: &str,
    base_url: &str,
    backend: LlmBackend,
) -> Result<SidecarProcess, String> {
    if backend == LlmBackend::QnnNpu {
        return spawn_geniex_sidecar(binary_raw);
    }

    let binary_path = resolve_workspace_or_exe_path(binary_raw);
    let model_path = resolve_workspace_or_exe_path(model_raw);

    if !binary_path.is_file() {
        return Err(format!(
            "未找到 llama-server 可执行文件: {}",
            binary_path.display()
        ));
    }
    if !model_path.is_file() {
        return Err(format!(
            "未找到本地 GGUF 模型文件: {}",
            model_path.display()
        ));
    }

    let port = parse_port_from_url(base_url);
    let bin_dir = resolve_bin_dir(&binary_path);

    let max_threads = if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
        10
    } else {
        12
    };
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8)
        .clamp(4, max_threads);

    let log_path = bin_dir.join("llama-server.log");
    let profiles = [(true, true), (false, true), (false, false)];
    let fallback_patterns = vec![
        "--spec-".to_string(),
        "--cache-reuse".to_string(),
        "--flash-attn".to_string(),
    ];

    let specs: Vec<SidecarLaunchSpec> = profiles
        .iter()
        .map(
            |&(enable_speculative, enable_advanced_kv)| SidecarLaunchSpec {
                label: "llama-server".to_string(),
                binary: binary_path.clone(),
                working_dir: Some(bin_dir.clone()),
                args: build_llama_server_args(
                    &model_path,
                    port,
                    backend,
                    threads,
                    enable_speculative,
                    enable_advanced_kv,
                ),
                log_path: log_path.clone(),
                merge_stdout_to_log: false,
                startup_grace: Duration::from_millis(250),
                fallback_log_patterns: fallback_patterns.clone(),
                macos_dyld_dir: Some(bin_dir.clone()),
            },
        )
        .collect();

    SidecarProcess::spawn_profiles(&specs, "llama-server 启动失败", None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_port_handles_urls() {
        assert_eq!(parse_port_from_url("http://127.0.0.1:18080"), 18080);
        assert_eq!(parse_port_from_url("http://localhost:9090/v1"), 9090);
        assert_eq!(parse_port_from_url("http://127.0.0.1"), 18080);
    }

    #[test]
    fn build_llama_server_args_includes_perf_and_speculative_flags() {
        let model = Path::new("Qwen3.5-4B-Q4_K_M.gguf");
        let full = build_llama_server_args(model, 18080, LlmBackend::Cuda, 8, true, true);
        assert!(full.windows(2).any(|w| w == ["-np", "1"]));
        assert!(full.windows(2).any(|w| w == ["-fa", "on"]));
        assert!(full.windows(2).any(|w| w == ["--cache-reuse", "256"]));
        assert!(full.windows(2).any(|w| w == ["--spec-type", "ngram-simple"]));
        assert!(full
            .windows(2)
            .any(|w| w == ["--spec-ngram-simple-size-n", "4"]));

        let no_spec = build_llama_server_args(model, 18080, LlmBackend::Cpu, 6, false, true);
        assert!(no_spec.windows(2).any(|w| w == ["-np", "1"]));
        assert!(!no_spec.contains(&"--spec-type".to_string()));
        assert!(no_spec.windows(2).any(|w| w == ["-t", "6"]));

        let compat = build_llama_server_args(model, 18080, LlmBackend::Metal, 8, false, false);
        assert!(!compat.contains(&"-np".to_string()));
        assert!(!compat.contains(&"-fa".to_string()));

        let metal = build_llama_server_args(model, 18080, LlmBackend::Metal, 8, true, true);
        assert!(metal.windows(2).any(|w| w == ["-c", "4096"]));
        assert!(metal.windows(2).any(|w| w == ["-np", "2"]));
        assert!(!metal.contains(&"-ctk".to_string()));
        assert!(!metal.contains(&"--cache-reuse".to_string()));
        assert!(!metal.contains(&"--spec-type".to_string()));
    }
}
