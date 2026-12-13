use crate::state::LlmBackend;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

/// Resolve a relative asset/model path across dev working dirs (`shion-type/` or `src-tauri/`)
/// and packaged executable locations.
pub fn resolve_workspace_or_exe_path(raw: &str) -> PathBuf {
    let candidate = PathBuf::from(raw);
    if candidate.is_absolute() {
        return candidate;
    }

    if let Ok(cwd) = std::env::current_dir() {
        let direct = cwd.join(&candidate);
        if direct.exists() {
            return direct;
        }
        if let Some(parent) = cwd.parent() {
            let parent_cand = parent.join(&candidate);
            if parent_cand.exists() {
                return parent_cand;
            }
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let exe_cand = exe_dir.join(&candidate);
            if exe_cand.exists() {
                return exe_cand;
            }
            // In debug builds (`src-tauri/target/debug/shion-type.exe`), walk up to workspace root.
            for ancestor in exe_dir.ancestors().take(4) {
                let up_cand = ancestor.join(&candidate);
                if up_cand.exists() {
                    return up_cand;
                }
            }
        }
    }

    candidate
}

pub fn parse_port_from_url(base_url: &str) -> u16 {
    let trimmed = base_url.trim().trim_end_matches('/');
    if let Some(after_scheme) = trimmed.split("://").nth(1) {
        let host_port = after_scheme.split('/').next().unwrap_or(after_scheme);
        if let Some((_, port_str)) = host_port.rsplit_once(':') {
            if let Ok(port) = port_str.parse::<u16>() {
                return port;
            }
        }
    }
    18080
}

pub struct LlamaServerHandle {
    child: Child,
}

impl LlamaServerHandle {
    fn spawn_geniex(binary_raw: &str) -> Result<Self, String> {
        let cand = resolve_workspace_or_exe_path(binary_raw);
        let geniex_path = if cand.is_file() {
            cand
        } else if let Some(found) = crate::installer::find_geniex_binary() {
            found
        } else {
            return Err("未找到高通 GenieX 可执行文件 (geniex.exe)，请在安装向导中重新安装或配置 GenieX".to_string());
        };

        let log_dir = geniex_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(std::env::temp_dir);
        let log_path = log_dir.join("geniex-server.log");
        let stderr_stdio = std::fs::File::create(&log_path)
            .map(Stdio::from)
            .unwrap_or_else(|_| Stdio::null());

        let mut cmd = Command::new(&geniex_path);
        cmd.arg("serve")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr_stdio);

        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 GenieX NPU 服务失败 ({}): {e}", geniex_path.display()))?;

        std::thread::sleep(Duration::from_millis(300));
        if let Ok(Some(status)) = child.try_wait() {
            let log_tail = std::fs::read_to_string(&log_path)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            return Err(match log_tail {
                Some(tail) => format!("GenieX NPU 服务启动后立即退出 ({status}): {tail}"),
                None => format!("GenieX NPU 服务启动后立即退出 ({status})，请检查是否已导入 Qwen3-4B QNN 模型"),
            });
        }

        Ok(Self { child })
    }

    pub fn spawn(
        binary_raw: &str,
        model_raw: &str,
        base_url: &str,
        backend: LlmBackend,
    ) -> Result<Self, String> {
        if backend == LlmBackend::QnnNpu {
            return Self::spawn_geniex(binary_raw);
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
        let bin_dir = binary_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));

        crate::installer::ensure_macos_dylib_symlinks(&bin_dir);
        crate::installer::ensure_executable_bit(&binary_path);

        let port_str = port.to_string();
        let max_threads = if cfg!(all(target_os = "windows", target_arch = "aarch64")) {
            10
        } else {
            12
        };
        let threads_str = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(8)
            .clamp(4, max_threads)
            .to_string();

        let mut args: Vec<String> = vec![
            "-m".to_string(),
            model_path.to_string_lossy().into_owned(),
            "--host".to_string(),
            "127.0.0.1".to_string(),
            "--port".to_string(),
            port_str,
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
                args.push(threads_str);
            }
        }

        args.extend([
            "-c".to_string(),
            "8192".to_string(),
            "-ctk".to_string(),
            "q8_0".to_string(),
            "-ctv".to_string(),
            "q8_0".to_string(),
            "--cache-prompt".to_string(),
            "--chat-template-kwargs".to_string(),
            r#"{"enable_thinking":false}"#.to_string(),
        ]);

        let log_path = bin_dir.join("llama-server.log");
        let stderr_stdio = std::fs::File::create(&log_path)
            .map(Stdio::from)
            .unwrap_or_else(|_| Stdio::null());

        let mut cmd = Command::new(&binary_path);
        cmd.current_dir(&bin_dir)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr_stdio);

        #[cfg(target_os = "macos")]
        {
            cmd.env("DYLD_LIBRARY_PATH", &bin_dir);
        }

        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 llama-server 失败 ({}): {e}", binary_path.display()))?;

        // Catch immediate crash (e.g., missing dylib or CUDA DLL).
        std::thread::sleep(Duration::from_millis(250));
        if let Ok(Some(status)) = child.try_wait() {
            let log_tail = std::fs::read_to_string(&log_path)
                .ok()
                .map(|s| {
                    let trimmed = s.trim();
                    let chars: Vec<char> = trimmed.chars().collect();
                    if chars.len() > 400 {
                        chars[chars.len() - 400..].iter().collect::<String>()
                    } else {
                        trimmed.to_string()
                    }
                })
                .filter(|s| !s.is_empty());
            return match log_tail {
                Some(tail) => Err(format!(
                    "llama-server 启动后立即退出，退出码: {status}\n详情: {tail}"
                )),
                None => Err(format!("llama-server 启动后立即退出，退出码: {status}")),
            };
        }

        Ok(Self { child })
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn stop(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Drop for LlamaServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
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
}
