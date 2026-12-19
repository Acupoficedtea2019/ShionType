use crate::runner::{
    execute_benchmark, list_available_asr_engines, list_available_llm_models, load_manifest,
    BenchReport, BenchRunConfig, BenchRunState,
};
use serde::Serialize;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Debug, Clone, Serialize, Default)]
struct FetchState {
    running: bool,
    logs: Vec<String>,
    exit_code: Option<i32>,
    error: Option<String>,
}

struct AppCtx {
    workspace: PathBuf,
    run_state: Arc<Mutex<BenchRunState>>,
    run_cancel: Arc<AtomicBool>,
    fetch_state: Arc<Mutex<FetchState>>,
}

#[derive(Serialize)]
struct EngineInfo {
    id: String,
    label: String,
    ready: bool,
}

#[derive(Serialize)]
struct LlmModelInfo {
    path: String,
    name: String,
    size_mb: u64,
}

#[derive(Serialize)]
struct ResultSummaryItem {
    run_id: String,
    created_at: String,
    engine: String,
    engine_label: String,
    llm_label: String,
    sample_count: usize,
    total_duration_sec: f64,
    weighted_asr_accuracy: f64,
    avg_asr_accuracy: f64,
    avg_tail_recall: f64,
    tag_leak_rate: f64,
    avg_rtf: f64,
    avg_e2e_accuracy: Option<f64>,
    avg_composite_score: f64,
}

fn safe_rel_path(base: &Path, raw_rel: &str) -> Option<PathBuf> {
    let decoded = raw_rel.split('?').next().unwrap_or("");
    let clean = decoded.trim_start_matches('/');
    let rel = Path::new(clean);
    let mut joined = base.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(seg) => joined.push(seg),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(joined)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 96
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !id.contains("..")
}

fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("md") => "text/markdown; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("woff2") => "font/woff2",
        Some("wav") => "audio/wav",
        _ => "application/octet-stream",
    }
}

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
) {
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn write_json(stream: &mut TcpStream, status: &str, body: &str) {
    write_response(stream, status, "application/json; charset=utf-8", &[], body.as_bytes());
}

fn write_json_err(stream: &mut TcpStream, status: &str, msg: &str) {
    let json = serde_json::json!({ "error": msg }).to_string();
    write_json(stream, status, &json);
}

fn serve_file(stream: &mut TcpStream, path: &Path) {
    if !path.is_file() {
        write_json_err(stream, "404 Not Found", "File not found");
        return;
    }
    match fs::read(path) {
        Ok(bytes) => write_response(stream, "200 OK", mime_for_path(path), &[], &bytes),
        Err(e) => write_json_err(stream, "500 Internal Server Error", &e.to_string()),
    }
}

fn serve_audio_with_range(stream: &mut TcpStream, path: &Path, range_header: Option<&str>) {
    let Ok(mut file) = File::open(path) else {
        write_json_err(stream, "404 Not Found", "Audio WAV not found");
        return;
    };
    let Ok(meta) = file.metadata() else {
        write_json_err(stream, "500 Internal Server Error", "Metadata failed");
        return;
    };
    let total = meta.len();
    if let Some(rh) = range_header {
        if let Some(spec) = rh.strip_prefix("bytes=") {
            let parts: Vec<&str> = spec.split('-').collect();
            if parts.len() == 2 {
                let start = parts[0].trim().parse::<u64>().unwrap_or(0);
                let end = parts[1]
                    .trim()
                    .parse::<u64>()
                    .ok()
                    .unwrap_or_else(|| total.saturating_sub(1))
                    .min(total.saturating_sub(1));
                if start <= end && end < total {
                    let len = (end - start + 1) as usize;
                    if file.seek(SeekFrom::Start(start)).is_ok() {
                        let mut buf = vec![0u8; len];
                        if file.read_exact(&mut buf).is_ok() {
                            let content_range = format!("bytes {start}-{end}/{total}");
                            write_response(
                                stream,
                                "206 Partial Content",
                                "audio/wav",
                                &[
                                    ("Accept-Ranges", "bytes"),
                                    ("Content-Range", &content_range),
                                ],
                                &buf,
                            );
                            return;
                        }
                    }
                }
            }
        }
    }
    let mut all = Vec::with_capacity(total as usize);
    if file.read_to_end(&mut all).is_ok() {
        write_response(
            stream,
            "200 OK",
            "audio/wav",
            &[("Accept-Ranges", "bytes")],
            &all,
        );
    } else {
        write_json_err(stream, "500 Internal Server Error", "Read audio failed");
    }
}

fn list_result_summaries(workspace: &Path) -> Vec<ResultSummaryItem> {
    let dir = workspace.join("benchmarks").join("results");
    let mut items = Vec::new();
    let Ok(rd) = fs::read_dir(&dir) else {
        return items;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(rep) = serde_json::from_str::<BenchReport>(&raw) {
                    items.push(ResultSummaryItem {
                        run_id: rep.run_id,
                        created_at: rep.created_at,
                        engine: rep.config.engine,
                        engine_label: rep.engine_label,
                        llm_label: rep.llm_label,
                        sample_count: rep.overall.count,
                        total_duration_sec: rep.overall.total_duration_sec,
                        weighted_asr_accuracy: rep.overall.weighted_asr_accuracy,
                        avg_asr_accuracy: rep.overall.avg_asr_accuracy,
                        avg_tail_recall: rep.overall.avg_tail_recall,
                        tag_leak_rate: rep.overall.tag_leak_rate,
                        avg_rtf: rep.overall.avg_rtf,
                        avg_e2e_accuracy: rep.overall.avg_e2e_accuracy,
                        avg_composite_score: rep.overall.avg_composite_score,
                    });
                }
            }
        }
    }
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    items
}

fn handle_client(mut stream: TcpStream, ctx: Arc<AppCtx>) {
    let Ok(reader_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(reader_stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() || request_line.trim().is_empty() {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0];
    let raw_target = parts[1];
    let path_only = raw_target.split('?').next().unwrap_or("/");

    let mut content_length = 0usize;
    let mut range_header: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).is_err() {
            return;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let kl = k.trim().to_ascii_lowercase();
            if kl == "content-length" {
                content_length = v.trim().parse::<usize>().unwrap_or(0);
            } else if kl == "range" {
                range_header = Some(v.trim().to_string());
            }
        }
    }

    let mut body_bytes = vec![0u8; content_length.min(2 * 1024 * 1024)];
    if !body_bytes.is_empty() && reader.read_exact(&mut body_bytes).is_err() {
        write_json_err(&mut stream, "400 Bad Request", "Incomplete request body");
        return;
    }

    let ui_dir = ctx.workspace.join("benchmarks").join("ui");
    let assets_dir = ctx.workspace.join("src").join("assets");

    match (method, path_only) {
        ("GET", "/") => serve_file(&mut stream, &ui_dir.join("index.html")),
        ("GET", "/styles.css") => serve_file(&mut stream, &ui_dir.join("styles.css")),
        ("GET", "/app.js") => serve_file(&mut stream, &ui_dir.join("app.js")),
        ("GET", p) if p.starts_with("/assets/") => {
            if let Some(target) = safe_rel_path(&assets_dir, p.trim_start_matches("/assets/")) {
                serve_file(&mut stream, &target);
            } else {
                write_json_err(&mut stream, "403 Forbidden", "Invalid asset path");
            }
        }
        ("GET", "/api/status") => {
            let engines: Vec<EngineInfo> = list_available_asr_engines(&ctx.workspace)
                .into_iter()
                .map(|(id, label, ready)| EngineInfo { id, label, ready })
                .collect();
            let llm_models: Vec<LlmModelInfo> = list_available_llm_models(&ctx.workspace)
                .into_iter()
                .map(|(path, name, size_mb)| LlmModelInfo {
                    path,
                    name,
                    size_mb,
                })
                .collect();
            let dataset_info = match load_manifest(&ctx.workspace) {
                Ok(m) => {
                    let ds_dir = ctx.workspace.join("benchmarks").join("dataset");
                    let present = m
                        .samples
                        .iter()
                        .filter(|s| ds_dir.join(&s.audio_rel_path).is_file())
                        .count();
                    serde_json::json!({
                        "ready": present == m.total_samples && m.total_samples > 0,
                        "present_samples": present,
                        "total_samples": m.total_samples,
                        "total_duration_sec": m.total_duration_sec,
                        "generated_at": m.generated_at,
                    })
                }
                Err(_) => serde_json::json!({
                    "ready": false,
                    "present_samples": 0,
                    "total_samples": 0,
                    "total_duration_sec": 0.0,
                }),
            };
            let run_state = ctx.run_state.lock().map(|g| g.clone()).unwrap_or_default();
            let fetch_state = ctx.fetch_state.lock().map(|g| g.clone()).unwrap_or_default();
            let results = list_result_summaries(&ctx.workspace);
            let payload = serde_json::json!({
                "workspace": ctx.workspace.to_string_lossy(),
                "engines": engines,
                "llm_models": llm_models,
                "dataset": dataset_info,
                "run_state": run_state,
                "fetch_state": fetch_state,
                "results": results,
            });
            write_json(&mut stream, "200 OK", &payload.to_string());
        }
        ("GET", "/api/dataset") => match load_manifest(&ctx.workspace) {
            Ok(m) => {
                let ds_dir = ctx.workspace.join("benchmarks").join("dataset");
                let samples_json: Vec<serde_json::Value> = m
                    .samples
                    .iter()
                    .map(|s| {
                        let wav_path = ds_dir.join(&s.audio_rel_path);
                        let exists = wav_path.is_file();
                        let size_kb = fs::metadata(&wav_path).map(|md| md.len() / 1024).unwrap_or(0);
                        let mut v = serde_json::to_value(s).unwrap_or_default();
                        v["wav_exists"] = serde_json::json!(exists);
                        v["size_kb"] = serde_json::json!(size_kb);
                        v
                    })
                    .collect();
                let payload = serde_json::json!({
                    "version": m.version,
                    "generated_at": m.generated_at,
                    "total_samples": m.total_samples,
                    "total_duration_sec": m.total_duration_sec,
                    "samples": samples_json,
                });
                write_json(&mut stream, "200 OK", &payload.to_string());
            }
            Err(e) => write_json(
                &mut stream,
                "200 OK",
                &serde_json::json!({ "missing": true, "message": e, "samples": [] }).to_string(),
            ),
        },
        ("GET", "/api/fetch/state") => {
            let fs_val = ctx.fetch_state.lock().map(|g| g.clone()).unwrap_or_default();
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::to_string(&fs_val).unwrap_or_default(),
            );
        }
        ("POST", "/api/dataset/fetch") => {
            let force = String::from_utf8_lossy(&body_bytes).contains("\"force\":true");
            {
                let Ok(mut fs_g) = ctx.fetch_state.lock() else {
                    write_json_err(&mut stream, "500 Internal Server Error", "Lock failed");
                    return;
                };
                if fs_g.running {
                    write_json_err(&mut stream, "409 Conflict", "评测集拉取任务已在运行中");
                    return;
                }
                fs_g.running = true;
                fs_g.logs = vec!["[FETCH] 启动拉取脚本 benchmarks/fetch_dataset.py...".to_string()];
                fs_g.exit_code = None;
                fs_g.error = None;
            }
            let ctx_bg = Arc::clone(&ctx);
            thread::spawn(move || {
                let script = ctx_bg.workspace.join("benchmarks").join("fetch_dataset.py");
                let python_bin = if cfg!(target_os = "windows") {
                    "python"
                } else {
                    "python3"
                };
                let mut cmd = Command::new(python_bin);
                cmd.arg("-u")
                    .arg(&script)
                    .current_dir(&ctx_bg.workspace)
                    .env("PYTHONIOENCODING", "utf-8")
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                if force {
                    cmd.arg("--force");
                }
                match cmd.spawn() {
                    Ok(mut child) => {
                        if let Some(stdout) = child.stdout.take() {
                            let fs_clone = Arc::clone(&ctx_bg.fetch_state);
                            thread::spawn(move || {
                                let br = BufReader::new(stdout);
                                for line in br.lines().map_while(Result::ok) {
                                    if let Ok(mut g) = fs_clone.lock() {
                                        g.logs.push(line);
                                        if g.logs.len() > 260 {
                                            let d = g.logs.len() - 260;
                                            g.logs.drain(..d);
                                        }
                                    }
                                }
                            });
                        }
                        if let Some(stderr) = child.stderr.take() {
                            let fs_clone = Arc::clone(&ctx_bg.fetch_state);
                            thread::spawn(move || {
                                let br = BufReader::new(stderr);
                                for line in br.lines().map_while(Result::ok) {
                                    if !line.trim().is_empty() {
                                        if let Ok(mut g) = fs_clone.lock() {
                                            g.logs.push(format!("[stderr] {line}"));
                                            if g.logs.len() > 260 {
                                                let d = g.logs.len() - 260;
                                                g.logs.drain(..d);
                                            }
                                        }
                                    }
                                }
                            });
                        }
                        let status = child.wait();
                        if let Ok(mut g) = ctx_bg.fetch_state.lock() {
                            g.running = false;
                            match status {
                                Ok(es) => {
                                    g.exit_code = es.code();
                                    if !es.success() {
                                        g.error = Some(format!("拉取脚本退出码 {:?}", es.code()));
                                    }
                                }
                                Err(e) => g.error = Some(e.to_string()),
                            }
                        }
                    }
                    Err(e) => {
                        if let Ok(mut g) = ctx_bg.fetch_state.lock() {
                            g.running = false;
                            g.error = Some(format!("启动 Python 失败: {e}"));
                        }
                    }
                }
            });
            write_json(&mut stream, "200 OK", r#"{"started":true}"#);
        }
        ("GET", "/api/run/state") => {
            let st = ctx.run_state.lock().map(|g| g.clone()).unwrap_or_default();
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::to_string(&st).unwrap_or_default(),
            );
        }
        ("POST", "/api/run/start") => {
            let cfg: BenchRunConfig = if body_bytes.is_empty() {
                BenchRunConfig::default()
            } else {
                match serde_json::from_slice(&body_bytes) {
                    Ok(c) => c,
                    Err(e) => {
                        write_json_err(&mut stream, "400 Bad Request", &format!("配置 JSON 无效: {e}"));
                        return;
                    }
                }
            };
            {
                let Ok(mut g) = ctx.run_state.lock() else {
                    write_json_err(&mut stream, "500 Internal Server Error", "Lock failed");
                    return;
                };
                if g.running {
                    write_json_err(&mut stream, "409 Conflict", "已有基准测试任务正在执行");
                    return;
                }
                g.running = true;
                g.phase = "initializing".to_string();
                g.error = None;
                g.finished_report_id = None;
            }
            ctx.run_cancel.store(false, Ordering::SeqCst);
            let ctx_bg = Arc::clone(&ctx);
            thread::spawn(move || {
                let res = execute_benchmark(
                    &ctx_bg.workspace,
                    cfg,
                    Some(Arc::clone(&ctx_bg.run_state)),
                    Arc::clone(&ctx_bg.run_cancel),
                    false,
                );
                if let Ok(mut g) = ctx_bg.run_state.lock() {
                    g.running = false;
                    match res {
                        Ok(rep) => {
                            g.phase = "done".to_string();
                            g.finished_report_id = Some(rep.run_id);
                            g.current_sub_progress = "评测完成".to_string();
                        }
                        Err(e) => {
                            g.phase = if ctx_bg.run_cancel.load(Ordering::Acquire) {
                                "cancelled".to_string()
                            } else {
                                "error".to_string()
                            };
                            g.error = Some(e);
                        }
                    }
                }
            });
            write_json(&mut stream, "200 OK", r#"{"started":true}"#);
        }
        ("POST", "/api/run/cancel") => {
            ctx.run_cancel.store(true, Ordering::SeqCst);
            write_json(&mut stream, "200 OK", r#"{"cancelling":true}"#);
        }
        ("GET", "/api/results") => {
            let items = list_result_summaries(&ctx.workspace);
            write_json(
                &mut stream,
                "200 OK",
                &serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string()),
            );
        }
        ("GET", p) if p.starts_with("/api/results/") && p.ends_with("/markdown") => {
            let id = p
                .trim_start_matches("/api/results/")
                .trim_end_matches("/markdown");
            if !valid_id(id) {
                write_json_err(&mut stream, "400 Bad Request", "Invalid report ID");
                return;
            }
            let md_path = ctx
                .workspace
                .join("benchmarks")
                .join("results")
                .join(format!("{id}.md"));
            serve_file(&mut stream, &md_path);
        }
        ("GET", p) if p.starts_with("/api/results/") => {
            let id = p.trim_start_matches("/api/results/");
            if !valid_id(id) {
                write_json_err(&mut stream, "400 Bad Request", "Invalid report ID");
                return;
            }
            let json_path = ctx
                .workspace
                .join("benchmarks")
                .join("results")
                .join(format!("{id}.json"));
            serve_file(&mut stream, &json_path);
        }
        ("GET", p) if p.starts_with("/api/audio/") => {
            let id = p.trim_start_matches("/api/audio/");
            if !valid_id(id) {
                write_json_err(&mut stream, "400 Bad Request", "Invalid sample ID");
                return;
            }
            let wav_path = ctx
                .workspace
                .join("benchmarks")
                .join("dataset")
                .join("audio")
                .join(format!("{id}.wav"));
            serve_audio_with_range(&mut stream, &wav_path, range_header.as_deref());
        }
        _ => write_json_err(&mut stream, "404 Not Found", "Unknown endpoint"),
    }
}

fn open_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd").args(["/C", "start", "", url]).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(url).spawn();
    }
}

pub fn run_server(workspace: PathBuf, port: u16, auto_open: bool) -> Result<(), String> {
    let addr = format!("127.0.0.1:{port}");
    let listener =
        TcpListener::bind(&addr).map_err(|e| format!("绑定端口 {addr} 失败: {e}"))?;
    let url = format!("http://{addr}/");
    println!("[shion_bench] ShionType 语音识别基准评测面板已启动: {url}");
    println!("[shion_bench] 工作目录: {}", workspace.display());
    println!("[shion_bench] 按 Ctrl+C 停止服务");

    if auto_open {
        open_browser(&url);
    }

    let ctx = Arc::new(AppCtx {
        workspace,
        run_state: Arc::new(Mutex::new(BenchRunState::default())),
        run_cancel: Arc::new(AtomicBool::new(false)),
        fetch_state: Arc::new(Mutex::new(FetchState::default())),
    });

    for stream in listener.incoming().flatten() {
        let ctx_req = Arc::clone(&ctx);
        thread::spawn(move || handle_client(stream, ctx_req));
    }
    Ok(())
}
