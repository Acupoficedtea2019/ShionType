use crate::infra::paths::{ensure_executable_bit, ensure_macos_dylib_symlinks};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
mod win_job {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use std::sync::OnceLock;

    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x2000;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct IoCounters {
        counters: [u64; 6],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateJobObjectW(attrs: *const c_void, name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            job: *mut c_void,
            info_class: i32,
            info: *const c_void,
            info_len: u32,
        ) -> i32;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    pub(super) fn create_kill_on_close_job() -> Option<*mut c_void> {
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut info: JobObjectExtendedLimitInformation = std::mem::zeroed();
            info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                (&info as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
            );
            if ok == 0 {
                let _ = CloseHandle(job);
                return None;
            }
            Some(job)
        }
    }

    pub(super) fn assign_child_to_job(job: *mut c_void, child: &Child) -> bool {
        unsafe { AssignProcessToJobObject(job, child.as_raw_handle()) != 0 }
    }

    pub(super) fn assign_child_to_global_job(child: &Child) {
        static SIDECAR_JOB: OnceLock<Option<usize>> = OnceLock::new();
        let job_ptr = SIDECAR_JOB
            .get_or_init(|| create_kill_on_close_job().map(|p| p as usize))
            .map(|addr| addr as *mut c_void);
        let Some(job) = job_ptr else {
            return;
        };
        if !assign_child_to_job(job, child) {
            eprintln!("[sidecar] warning: AssignProcessToJobObject returned 0");
        }
    }

    #[cfg(test)]
    pub(super) fn close_job_handle(job: *mut c_void) {
        unsafe {
            let _ = CloseHandle(job);
        }
    }
}

pub fn parse_port_from_url(base_url: &str, default_port: u16) -> u16 {
    let trimmed = base_url.trim().trim_end_matches('/');
    if let Some(after_scheme) = trimmed.split("://").nth(1) {
        let host_port = after_scheme.split('/').next().unwrap_or(after_scheme);
        if let Some((_, port_str)) = host_port.rsplit_once(':') {
            if let Ok(port) = port_str.parse::<u16>() {
                return port;
            }
        }
    }
    default_port
}

pub fn log_indicates_unsupported_flag(log_text: &str, extra_patterns: &[&str]) -> bool {
    let lower = log_text.to_ascii_lowercase();
    if lower.contains("invalid argument")
        || lower.contains("unknown argument")
        || lower.contains("unrecognized")
        || lower.contains("error: unknown")
        || lower.contains("error while handling argument")
    {
        return true;
    }
    extra_patterns
        .iter()
        .any(|pat| !pat.is_empty() && lower.contains(&pat.to_ascii_lowercase()))
}

#[derive(Debug, Clone)]
pub struct SidecarLaunchSpec {
    pub label: String,
    pub binary: PathBuf,
    pub working_dir: Option<PathBuf>,
    pub args: Vec<String>,
    pub log_path: PathBuf,
    pub merge_stdout_to_log: bool,
    pub startup_grace: Duration,
    pub fallback_log_patterns: Vec<String>,
    pub macos_dyld_dir: Option<PathBuf>,
}

pub struct SidecarProcess {
    child: Child,
}

impl SidecarProcess {
    pub fn spawn_profiles(
        specs: &[SidecarLaunchSpec],
        all_failed_err: &str,
        empty_log_hint: Option<&str>,
    ) -> Result<Self, String> {
        for (idx, spec) in specs.iter().enumerate() {
            if let Some(dyld_dir) = spec.macos_dyld_dir.as_deref() {
                ensure_macos_dylib_symlinks(dyld_dir);
            }
            ensure_executable_bit(&spec.binary);

            let (stdout_stdio, stderr_stdio) = if spec.merge_stdout_to_log {
                let stdout_file = std::fs::File::create(&spec.log_path).ok();
                let stderr = stdout_file
                    .as_ref()
                    .and_then(|f| f.try_clone().ok())
                    .map(Stdio::from)
                    .unwrap_or_else(Stdio::null);
                let stdout = stdout_file.map(Stdio::from).unwrap_or_else(Stdio::null);
                (stdout, stderr)
            } else {
                let stderr = std::fs::File::create(&spec.log_path)
                    .map(Stdio::from)
                    .unwrap_or_else(|_| Stdio::null());
                (Stdio::null(), stderr)
            };

            let mut cmd = Command::new(&spec.binary);
            cmd.args(&spec.args)
                .stdin(Stdio::null())
                .stdout(stdout_stdio)
                .stderr(stderr_stdio);

            if let Some(dir) = spec.working_dir.as_deref() {
                cmd.current_dir(dir);
            }

            #[cfg(target_os = "macos")]
            if let Some(dyld_dir) = spec.macos_dyld_dir.as_deref() {
                cmd.env("DYLD_LIBRARY_PATH", dyld_dir);
            }

            #[cfg(target_os = "windows")]
            {
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                cmd.creation_flags(CREATE_NO_WINDOW);
            }

            let mut child = cmd.spawn().map_err(|e| {
                format!(
                    "启动 {} 失败 ({}): {e}",
                    spec.label,
                    spec.binary.display()
                )
            })?;

            #[cfg(target_os = "windows")]
            win_job::assign_child_to_global_job(&child);

            if !spec.startup_grace.is_zero() {
                std::thread::sleep(spec.startup_grace);
            }

            let Some(status) = child.try_wait().ok().flatten() else {
                return Ok(Self { child });
            };

            let raw_log = std::fs::read_to_string(&spec.log_path).unwrap_or_default();
            let extra_refs: Vec<&str> = spec
                .fallback_log_patterns
                .iter()
                .map(String::as_str)
                .collect();
            if idx + 1 < specs.len() && log_indicates_unsupported_flag(&raw_log, &extra_refs) {
                continue;
            }

            let tail = tail_chars(raw_log.trim(), 240);
            if tail.is_empty() {
                return Err(match empty_log_hint {
                    Some(hint) => format!(
                        "{} 启动后立即退出（退出码 {status}），{hint}",
                        spec.label
                    ),
                    None => format!("{} 启动后立即退出（退出码 {status}）", spec.label),
                });
            }
            eprintln!(
                "[sidecar] {} exited immediately ({status}): {tail}",
                spec.label
            );
            return Err(format!(
                "{} 启动后立即退出（退出码 {status}），请查看引擎日志",
                spec.label
            ));
        }

        Err(all_failed_err.to_string())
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

impl Drop for SidecarProcess {
    fn drop(&mut self) {
        self.stop();
    }
}

fn tail_chars(input: &str, max_chars: usize) -> String {
    let chars: Vec<char> = input.chars().collect();
    if chars.len() > max_chars {
        chars[chars.len() - max_chars..].iter().collect()
    } else {
        input.to_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarWaitOutcome {
    Ready,
    ProcessExited,
    TimedOut,
}

#[derive(Default)]
pub struct SidecarSupervisor {
    inner: Mutex<Option<SidecarProcess>>,
}

impl SidecarSupervisor {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
        }
    }

    pub fn is_alive(&self) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        guard.as_mut().is_some_and(SidecarProcess::is_alive)
    }

    pub fn ensure_running_with<F>(&self, spawn_fn: F) -> Result<bool, String>
    where
        F: FnOnce() -> Result<SidecarProcess, String>,
    {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "sidecar supervisor lock poisoned".to_string())?;
        if let Some(ref mut existing) = *guard {
            if existing.is_alive() {
                return Ok(false);
            }
        }
        let proc = spawn_fn()?;
        *guard = Some(proc);
        Ok(true)
    }

    pub fn restart_with<F>(&self, spawn_fn: F) -> Result<(), String>
    where
        F: FnOnce() -> Result<SidecarProcess, String>,
    {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "sidecar supervisor lock poisoned".to_string())?;
        if let Some(mut old) = guard.take() {
            old.stop();
        }
        let proc = spawn_fn()?;
        *guard = Some(proc);
        Ok(())
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(mut proc) = guard.take() {
                proc.stop();
            }
        }
    }

    pub fn take_if_exited(&self) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        let exited = guard
            .as_mut()
            .is_some_and(|proc| !proc.is_alive());
        if exited {
            guard.take();
        }
        exited
    }

    pub async fn wait_until_healthy<F, Fut>(
        &self,
        attempts: usize,
        interval: Duration,
        mut probe: F,
    ) -> SidecarWaitOutcome
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = bool>,
    {
        for _ in 0..attempts {
            if probe().await {
                return SidecarWaitOutcome::Ready;
            }
            if self.take_if_exited() {
                return SidecarWaitOutcome::ProcessExited;
            }
            tokio::time::sleep(interval).await;
        }
        SidecarWaitOutcome::TimedOut
    }
}

pub fn resolve_bin_dir(binary: &Path) -> PathBuf {
    binary
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_port_handles_valid_and_fallback_urls() {
        assert_eq!(parse_port_from_url("http://127.0.0.1:18080", 18080), 18080);
        assert_eq!(parse_port_from_url("http://localhost:9090/v1", 18080), 9090);
        assert_eq!(parse_port_from_url("http://127.0.0.1", 18082), 18082);
    }

    #[test]
    fn log_flag_detection_matches_common_and_extra_patterns() {
        assert!(log_indicates_unsupported_flag(
            "error while handling argument: --spec-type",
            &["--spec-"]
        ));
        assert!(log_indicates_unsupported_flag(
            "ERROR: unknown argument: -fa",
            &[]
        ));
        assert!(!log_indicates_unsupported_flag(
            "CUDA out of memory",
            &["--spec-", "--cache-reuse"]
        ));
    }

    #[tokio::test]
    async fn wait_until_healthy_returns_ready_or_timeout_without_process() {
        let sup = SidecarSupervisor::new();
        let mut calls = 0usize;
        let outcome = sup
            .wait_until_healthy(5, Duration::from_millis(1), || {
                calls += 1;
                async move { calls >= 2 }
            })
            .await;
        assert_eq!(outcome, SidecarWaitOutcome::Ready);
        assert_eq!(calls, 2);

        let timed_out = sup
            .wait_until_healthy(2, Duration::from_millis(1), || async { false })
            .await;
        assert_eq!(timed_out, SidecarWaitOutcome::TimedOut);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_job_object_kills_child_on_close() {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let job = win_job::create_kill_on_close_job().expect("job created");
        let mut child = Command::new("cmd.exe")
            .args(["/C", "ping -n 15 127.0.0.1 > nul"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .expect("spawn child");

        let assigned = win_job::assign_child_to_job(job, &child);
        if !assigned {
            let _ = child.kill();
            let _ = child.wait();
            win_job::close_job_handle(job);
            panic!("AssignProcessToJobObject returned 0");
        }
        assert!(matches!(child.try_wait(), Ok(None)));

        win_job::close_job_handle(job);

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let exited = loop {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break true;
            }
            if std::time::Instant::now() >= deadline {
                break false;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        if !exited {
            let _ = child.kill();
            let _ = child.wait();
            panic!("child survived job handle close");
        }
    }
}
