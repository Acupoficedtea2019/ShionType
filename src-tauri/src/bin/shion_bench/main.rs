mod metrics;
mod runner;
mod server;

use runner::{
    execute_benchmark, render_markdown_report, resolve_workspace_root, BenchReport, BenchRunConfig,
};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

fn print_usage() {
    println!(
        r#"ShionType 语音识别双层基准评测工具 (shion_bench)

用法:
  shion_bench serve [--port 18790] [--open]
      启动与 ShionType 视觉一致的本地 Web 评测控制台

  shion_bench fetch [--force] [--verify-only]
      自动拉取并校验 37 条覆盖 3s~5min（+ XXL 压测）的真实 CC/人工精标音频数据集

  shion_bench run [选项]
      执行一键双层跑分并输出 JSON + Markdown 成绩单
      --engine <sense_voice|qwen3_asr_06b|qwen3_asr_17b>   指定 ASR 引擎（默认 sense_voice）
      --lang <auto|zh|en>                                指定识别语言（默认 auto）
      --with-llm                                         开启 Tier 2 端到端 TextPipeline 整理评测
      --llm-model <path>                                 指定本地 GGUF 模型路径
      --llm-url <url>                                    指定已运行的本地 OpenAI 兼容服务地址
      --buckets <XS,S,M,L,XL,XXL>                        过滤时长档位（默认 XS,S,M,L,XL）
      --ids <id1,id2,...>                                仅运行指定样本 ID
      --limit <N>                                        限制最多运行前 N 条样本
      --long-mode <meeting|continuous|quick>             >3 分钟长音频路由策略（默认 meeting）
      --out <run_id>                                     自定义输出报告文件名

  shion_bench report <path/to/report.json>
      打印并重新渲染 Markdown 评测报告"#
    );
}

fn next_arg_val(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    if *idx + 1 >= args.len() {
        return Err(format!("参数 {flag} 缺少值"));
    }
    *idx += 1;
    Ok(args[*idx].clone())
}

fn cmd_fetch(workspace: PathBuf, rest: &[String]) -> Result<(), String> {
    let script = workspace.join("benchmarks").join("fetch_dataset.py");
    let python_bin = if cfg!(target_os = "windows") {
        "python"
    } else {
        "python3"
    };
    let status = Command::new(python_bin)
        .arg("-u")
        .arg(script)
        .args(rest)
        .current_dir(&workspace)
        .env("PYTHONIOENCODING", "utf-8")
        .status()
        .map_err(|e| format!("运行 fetch_dataset.py 失败: {e}"))?;
    if !status.success() {
        return Err(format!("fetch_dataset.py 退出码 {:?}", status.code()));
    }
    Ok(())
}

fn cmd_run(workspace: PathBuf, rest: &[String]) -> Result<(), String> {
    let mut cfg = BenchRunConfig::default();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--engine" => cfg.engine = next_arg_val(rest, &mut i, "--engine")?,
            "--lang" => cfg.lang = next_arg_val(rest, &mut i, "--lang")?,
            "--with-llm" => cfg.with_llm = true,
            "--llm-model" => cfg.llm_model_path = Some(next_arg_val(rest, &mut i, "--llm-model")?),
            "--llm-url" => cfg.llm_url = Some(next_arg_val(rest, &mut i, "--llm-url")?),
            "--buckets" => {
                let raw = next_arg_val(rest, &mut i, "--buckets")?;
                cfg.buckets = raw
                    .split(',')
                    .map(|s| s.trim().to_ascii_uppercase())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            "--ids" => {
                let raw = next_arg_val(rest, &mut i, "--ids")?;
                cfg.sample_ids = Some(
                    raw.split(',')
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect(),
                );
            }
            "--limit" => {
                let raw = next_arg_val(rest, &mut i, "--limit")?;
                cfg.limit = Some(
                    raw.parse::<usize>()
                        .map_err(|_| format!("--limit 值无效: {raw}"))?,
                );
            }
            "--long-mode" => cfg.long_mode = next_arg_val(rest, &mut i, "--long-mode")?,
            "--out" => cfg.out_name = Some(next_arg_val(rest, &mut i, "--out")?),
            other => return Err(format!("未知参数: {other}")),
        }
        i += 1;
    }

    let cancel = Arc::new(AtomicBool::new(false));
    let report = execute_benchmark(&workspace, cfg, None, cancel, true)?;
    println!("\n{}", render_markdown_report(&report));
    Ok(())
}

fn cmd_serve(workspace: PathBuf, rest: &[String]) -> Result<(), String> {
    let mut port: u16 = 18790;
    let mut auto_open = false;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "--port" => {
                let raw = next_arg_val(rest, &mut i, "--port")?;
                port = raw
                    .parse::<u16>()
                    .map_err(|_| format!("--port 值无效: {raw}"))?;
            }
            "--open" => auto_open = true,
            other => return Err(format!("未知参数: {other}")),
        }
        i += 1;
    }
    server::run_server(workspace, port, auto_open)
}

fn cmd_report(rest: &[String]) -> Result<(), String> {
    let path = rest.first().ok_or_else(|| "请指定 JSON 报告路径".to_string())?;
    let raw = fs::read_to_string(path).map_err(|e| format!("读取报告失败: {e}"))?;
    let report: BenchReport =
        serde_json::from_str(&raw).map_err(|e| format!("解析报告失败: {e}"))?;
    println!("{}", render_markdown_report(&report));
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        print_usage();
        return ExitCode::SUCCESS;
    }
    let workspace = resolve_workspace_root();
    let sub = args[1].as_str();
    let rest = &args[2..];

    let res = match sub {
        "help" | "-h" | "--help" => {
            print_usage();
            Ok(())
        }
        "fetch" => cmd_fetch(workspace, rest),
        "run" => cmd_run(workspace, rest),
        "serve" => cmd_serve(workspace, rest),
        "report" => cmd_report(rest),
        other => Err(format!("未知子命令 '{other}'，运行 `shion_bench --help` 查看说明")),
    };

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("[ERROR] {err}");
            ExitCode::FAILURE
        }
    }
}
