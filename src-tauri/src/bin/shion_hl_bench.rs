use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use shion_type_lib::correction::brain::{
    build_inspect_report, builtin_brain_spec, decode_pack_auto_verified, decode_pack_bin,
    decode_pack_bin_verified, decode_pack_u14_verified, encode_pack_bin, encode_pack_bin_signed,
    encode_pack_u14, encode_pack_u14_signed, set_eval_pack_override, wrap_u14_lines, ModeAWeights,
    ShionBrain, ShionBrainSpec, SHION_BRAIN_BIN, SHION_U14_PREFIX,
};
use shion_type_lib::correction::{AppliedEdit, CorrectionEngine, CorrectionInput};
use shion_type_lib::domain::{
    count_content_units, is_dictation_output_truncated, post_clean_dictation_output,
    sanitize_asr_raw_output, PunctuationStyle,
};
use shion_type_lib::fact_guard::extract_protected_facts;
use shion_type_lib::personal_memory::{
    DiscoveredTerm, LearnedCorrectionRule, MemoryItemStatus, PersonalMemoryStore, ProjectMemory,
};

const DEFAULT_REPAIR_LAB_DIR: &str = "benchmarks/repair-lab/ShionType-RepairLab";
const DEFAULT_AUDIO32_PATH: &str = "benchmarks/hl_suite/shion_bench_32_audio.jsonl";
const DEFAULT_DEV_SCENARIOS_PATH: &str = "benchmarks/hl_suite/dev_16scenarios.jsonl";

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return;
    }

    let sub = args[0].as_str();
    let rest = &args[1..];
    let res = match sub {
        "repair-lab" => cmd_repair_lab(rest),
        "scenarios" => cmd_scenarios(rest),
        "audio32" => cmd_audio32(rest),
        "pack" => cmd_pack(rest),
        "unpack" => cmd_unpack(rest),
        "inspect" => cmd_inspect(rest),
        "verify-pack" => cmd_verify_pack(rest),
        "parity-snapshot" => cmd_parity_snapshot(rest),
        other => Err(format!("Unknown subcommand: {other}")),
    };

    if let Err(err) = res {
        eprintln!("error: {err}");
        print_usage();
        std::process::exit(1);
    }
}

fn print_usage() {
    eprintln!(
        "Usage:
  shion_hl_bench repair-lab [--strict-round1 | --full-16] [--repair-lab-dir <path>] [--detail]
  shion_hl_bench scenarios --data <path> [--detail] [--label <name>] [--no-samples]
  shion_hl_bench audio32 [--engine <qwen3_17b|qwen3_06b|sensevoice|all>] [--data <path>] [--detail]
  shion_hl_bench pack --input <shion_brain.json> [--output-bin <pack.bin>] [--output <pack.u14>] [--emit-rust <out.rs>] [--hmac-key <secret>] [--verify-roundtrip]
  shion_hl_bench unpack --input <pack.bin|pack.u14> --output <shion_brain.json> [--hmac-key <secret>]
  shion_hl_bench inspect --pack <pack.bin|pack.u14|SHION1-string> [--hmac-key <secret>]
  shion_hl_bench verify-pack --pack <pack.bin|pack.u14|SHION1-string> [--mode <overlay|replace>] [--scenarios <jsonl>] [--repair-lab-dir <dir>] [--hmac-key <secret>]
  shion_hl_bench parity-snapshot [--out <snapshot.json>] [--compare <baseline.json>] [--pack <pack.bin|pack.u14|SHION1-string>]"
    );
}

fn resolve_repo_path(rel_or_abs: &str) -> PathBuf {
    let p = PathBuf::from(rel_or_abs);
    if p.is_absolute() || p.exists() {
        return p;
    }
    let parent = Path::new("..").join(&p);
    if parent.exists() {
        return parent;
    }
    p
}

fn read_jsonl<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Vec<T>, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    let mut rows = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let item: T = serde_json::from_str(trimmed)
            .map_err(|e| format!("{}:{}: JSON parse error: {e}", path.display(), idx + 1))?;
        rows.push(item);
    }
    Ok(rows)
}

fn percentile_u64(samples: &mut [u64], pct: f64) -> u64 {
    if samples.is_empty() {
        return 0;
    }
    samples.sort_unstable();
    let idx = ((samples.len() - 1) as f64 * pct).round() as usize;
    samples[idx.min(samples.len() - 1)]
}

fn print_latency_us(label: &str, values: &[u64]) {
    if values.is_empty() {
        println!("{label}: n=0");
        return;
    }
    let mut buf = values.to_vec();
    let p50 = percentile_u64(&mut buf, 0.50);
    let p95 = percentile_u64(&mut buf, 0.95);
    let p99 = percentile_u64(&mut buf, 0.99);
    let max = *buf.last().unwrap_or(&0);
    let sum: u128 = buf.iter().map(|&v| v as u128).sum();
    let avg = sum as f64 / buf.len() as f64;
    println!(
        "{label}: n={} avg={avg:.1}us P50={p50}us P95={p95}us P99={p99}us max={max}us",
        buf.len()
    );
}

// ---------------------------------------------------------------------------
// Subcommand 1: repair-lab
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct RepairLabFrame {
    raw: String,
    #[allow(dead_code)]
    want: String,
}

#[derive(Debug, Deserialize)]
struct RepairLabCase {
    id: String,
    frames: Vec<RepairLabFrame>,
}

#[derive(Debug, Serialize)]
struct RepairLabPredRow {
    id: String,
    outputs: Vec<String>,
}

fn cmd_repair_lab(args: &[String]) -> Result<(), String> {
    let mut strict_round1 = false;
    let mut detail = false;
    let mut repair_lab_dir = PathBuf::from(DEFAULT_REPAIR_LAB_DIR);

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--strict-round1" => strict_round1 = true,
            "--full-16" => strict_round1 = false,
            "--detail" => detail = true,
            "--repair-lab-dir" => {
                i += 1;
                let v = args.get(i).ok_or("--repair-lab-dir requires a path")?;
                repair_lab_dir = PathBuf::from(v);
            }
            other => return Err(format!("unknown flag for repair-lab: {other}")),
        }
        i += 1;
    }

    if !repair_lab_dir.exists() {
        return Err(format!(
            "RepairLab directory not found: {}",
            repair_lab_dir.display()
        ));
    }

    let tmp_dir = env::temp_dir().join(format!(
        "shion-hl-bench-repair-lab-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp_dir);
    fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("failed to create temp dir {}: {e}", tmp_dir.display()))?;

    let profile = if strict_round1 {
        "strict-round1"
    } else {
        "full-16"
    };
    println!("=== RepairLab Cross-Verification (profile={profile}) ===");

    let mut all_lat_us = Vec::new();
    let mut all_engine_us = Vec::new();
    let mut total_deferred = 0usize;
    let mut total_revoked = 0usize;

    let suites = [
        ("demo", "data/demo.jsonl", "reference/preview.jsonl"),
        ("probe", "data/probe.jsonl", "reference/probe-preview.jsonl"),
    ];

    let result = (|| -> Result<(), String> {
        for (name, data_rel, base_rel) in suites {
            let data_path = repair_lab_dir.join(data_rel);
            let cases: Vec<RepairLabCase> = read_jsonl(&data_path)?;
            let pred_path = tmp_dir.join(format!("{name}_predictions.jsonl"));
            let out_dir = tmp_dir.join(format!("{name}_out"));
            let mut pred_lines = String::new();
            let mut suite_lat_us = Vec::new();

            for c in &cases {
                let mut outputs = Vec::with_capacity(c.frames.len());
                for (j, f) in c.frames.iter().enumerate() {
                    let is_final = j + 1 == c.frames.len();
                    let input =
                        CorrectionInput::for_repair_lab(&f.raw, is_final, strict_round1);
                    let t0 = Instant::now();
                    let outcome = CorrectionEngine::run(&input);
                    let wall_us = t0.elapsed().as_micros() as u64;
                    suite_lat_us.push(wall_us);
                    all_lat_us.push(wall_us);
                    all_engine_us.push(outcome.elapsed_us);
                    if outcome.deferred {
                        total_deferred += 1;
                    }
                    if outcome.fact_guard_revoked {
                        total_revoked += 1;
                    }
                    outputs.push(outcome.text);
                }
                let row = RepairLabPredRow {
                    id: c.id.clone(),
                    outputs,
                };
                pred_lines.push_str(
                    &serde_json::to_string(&row)
                        .map_err(|e| format!("serialize pred error: {e}"))?,
                );
                pred_lines.push('\n');
            }

            fs::write(&pred_path, pred_lines)
                .map_err(|e| format!("failed to write {}: {e}", pred_path.display()))?;

            println!("\n--- Suite: {name} ({} cases, {} frames) ---", cases.len(), suite_lat_us.len());
            let mut cmd = Command::new("node");
            cmd.current_dir(&repair_lab_dir)
                .arg("bench.mjs")
                .arg("--data")
                .arg(data_rel)
                .arg("--base")
                .arg(base_rel)
                .arg("--predictions")
                .arg(&pred_path)
                .arg("--out")
                .arg(&out_dir);
            if detail {
                cmd.arg("--detail");
            }
            let output = cmd
                .output()
                .map_err(|e| format!("failed to execute node bench.mjs: {e}"))?;
            print!("{}", String::from_utf8_lossy(&output.stdout));
            if !output.stderr.is_empty() {
                eprint!("{}", String::from_utf8_lossy(&output.stderr));
            }
            if !output.status.success() {
                return Err(format!("node bench.mjs failed for {name}"));
            }

            let metrics_path = out_dir.join("metrics.json");
            let metrics_text = fs::read_to_string(&metrics_path)
                .map_err(|e| format!("failed to read {}: {e}", metrics_path.display()))?;
            let metrics: Value = serde_json::from_str(&metrics_text)
                .map_err(|e| format!("invalid metrics.json: {e}"))?;
            let fixed = metrics["pair"]["fixed"].as_array().map_or(0, |a| a.len());
            let broken = metrics["pair"]["broken"].as_array().map_or(0, |a| a.len());
            let both_wrong = metrics["pair"]["bothWrong"].as_array().map_or(0, |a| a.len());
            let both_right = metrics["pair"]["bothRight"].as_array().map_or(0, |a| a.len());
            println!(
                "Paired vs old preview ({name}): fixed={fixed} broken={broken} still_wrong={both_wrong} both_right={both_right}"
            );
            print_latency_us(&format!("Latency wall ({name})"), &suite_lat_us);
        }

        println!("\n--- Combined RepairLab Telemetry ---");
        print_latency_us("Latency wall (all 68 cases)", &all_lat_us);
        print_latency_us("Latency engine.elapsed_us", &all_engine_us);
        println!("deferred_frames={total_deferred} fact_guard_revoked_frames={total_revoked}");
        Ok(())
    })();

    let _ = fs::remove_dir_all(&tmp_dir);
    result
}

// ---------------------------------------------------------------------------
// Subcommand 2: scenarios
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ScenarioBinding {
    entity: String,
    value: String,
    unit: String,
}

#[derive(Debug, Deserialize)]
struct ScenarioFrame {
    raw: String,
    want: String,
    #[serde(default)]
    expect_defer: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct ScenarioCase {
    id: String,
    scenario: u8,
    #[serde(default)]
    scenario_name: String,
    #[allow(dead_code)]
    #[serde(default)]
    kind: String,
    #[serde(default)]
    app_context: Option<String>,
    #[serde(default)]
    hotwords: Vec<String>,
    #[serde(default = "default_true")]
    enable_itn: bool,
    #[serde(default = "default_true")]
    enable_thousands_sep: bool,
    #[serde(default = "default_true")]
    enable_24h_time: bool,
    #[serde(default = "default_true")]
    enable_spoken_punct: bool,
    #[serde(default = "default_true")]
    enable_structured_list: bool,
    #[serde(default)]
    punctuation_style: String,
    #[serde(default = "default_true")]
    allow_chained_repairs: bool,
    #[serde(default = "default_true")]
    allow_decimal_repairs: bool,
    #[serde(default)]
    is_negative_keep: bool,
    #[serde(default)]
    expect_defer: bool,
    #[serde(default)]
    expect_llm_escalation: bool,
    #[serde(default)]
    keep: Vec<String>,
    #[serde(default)]
    anchor: String,
    #[serde(default)]
    anchor_start_frame: usize,
    #[serde(default)]
    bindings: Vec<ScenarioBinding>,
    #[serde(default)]
    accept_alts: Vec<String>,
    frames: Vec<ScenarioFrame>,
    #[allow(dead_code)]
    #[serde(default)]
    note: String,
}

fn default_true() -> bool {
    true
}

fn parse_punct_style(s: &str) -> PunctuationStyle {
    match s.trim().to_ascii_lowercase().as_str() {
        "casual_no_period" => PunctuationStyle::CasualNoPeriod,
        "clean_only" => PunctuationStyle::CleanOnly,
        "raw_no_punct" => PunctuationStyle::RawNoPunct,
        _ => PunctuationStyle::Smart,
    }
}

fn matches_want(pred: &str, want: &str, accept_alts: &[String]) -> bool {
    if pred == want {
        return true;
    }
    accept_alts.iter().any(|alt| pred == alt)
}

fn is_clause_delim(ch: char) -> bool {
    matches!(ch, '，' | '。' | '；' | '！' | '？' | ',' | ';' | '!' | '?' | '\n')
}

fn check_binding_in_text(
    text: &str,
    target: &ScenarioBinding,
    all_bindings: &[ScenarioBinding],
) -> bool {
    let val_unit_compact = format!("{}{}", target.value, target.unit);
    let val_unit_spaced = format!("{} {}", target.value, target.unit);

    let clauses: Vec<&str> = text.split(is_clause_delim).collect();
    for clause in clauses {
        let mut search_from = 0;
        while let Some(rel) = clause[search_from..].find(&target.entity) {
            let ent_start = search_from + rel;
            let ent_end = ent_start + target.entity.len();
            // Bound search before any other competing binding's entity in this clause.
            let mut slice_end = clause.len();
            for other in all_bindings {
                if other.entity != target.entity && !other.entity.is_empty() {
                    if let Some(o_rel) = clause[ent_end..].find(&other.entity) {
                        slice_end = slice_end.min(ent_end + o_rel);
                    }
                }
            }
            let window = &clause[ent_end..slice_end];
            let hit_compact = window.find(&val_unit_compact);
            let hit_spaced = window.find(&val_unit_spaced);
            if let Some(hit_pos) = hit_compact.or(hit_spaced) {
                // Reject if an earlier number with the same unit appears between entity and hit.
                let prefix = &window[..hit_pos];
                let conflicting = !target.unit.is_empty() && prefix.contains(&target.unit);
                if !conflicting {
                    return true;
                }
            }
            search_from = ent_end;
        }
    }
    false
}

#[derive(Default)]
struct ScenarioBucket {
    #[allow(dead_code)]
    name: String,
    cases: usize,
    final_exact: usize,
    all_frames: usize,
    pos_total: usize,
    pos_exact: usize,
    pos_or_esc: usize,
    neg_total: usize,
    neg_harmed: usize,
    keep_total: usize,
    keep_lost: usize,
    defer_total: usize,
    defer_pass: usize,
    stream_anchor_total: usize,
    stream_anchor_pass: usize,
    stream_anchor_started: usize,
    stream_anchor_reverted: usize,
    binding_total: usize,
    binding_pass: usize,
    esc_expected: usize,
    esc_hit: usize,
    esc_any: usize,
    revoked_frames: usize,
    total_frames: usize,
    correct_frames: usize,
}

impl ScenarioBucket {
    fn add_from(&mut self, other: &ScenarioBucket) {
        self.cases += other.cases;
        self.final_exact += other.final_exact;
        self.all_frames += other.all_frames;
        self.pos_total += other.pos_total;
        self.pos_exact += other.pos_exact;
        self.pos_or_esc += other.pos_or_esc;
        self.neg_total += other.neg_total;
        self.neg_harmed += other.neg_harmed;
        self.keep_total += other.keep_total;
        self.keep_lost += other.keep_lost;
        self.defer_total += other.defer_total;
        self.defer_pass += other.defer_pass;
        self.stream_anchor_total += other.stream_anchor_total;
        self.stream_anchor_pass += other.stream_anchor_pass;
        self.stream_anchor_started += other.stream_anchor_started;
        self.stream_anchor_reverted += other.stream_anchor_reverted;
        self.binding_total += other.binding_total;
        self.binding_pass += other.binding_pass;
        self.esc_expected += other.esc_expected;
        self.esc_hit += other.esc_hit;
        self.esc_any += other.esc_any;
        self.revoked_frames += other.revoked_frames;
        self.total_frames += other.total_frames;
        self.correct_frames += other.correct_frames;
    }
}

fn cmd_scenarios(args: &[String]) -> Result<(), String> {
    let mut data_path: Option<PathBuf> = None;
    let mut detail = false;
    let mut no_samples = false;
    let mut label = String::from("scenarios");

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--data" => {
                i += 1;
                let v = args.get(i).ok_or("--data requires a path")?;
                data_path = Some(resolve_repo_path(v));
            }
            "--label" => {
                i += 1;
                let v = args.get(i).ok_or("--label requires a name")?;
                label = v.clone();
            }
            "--detail" => detail = true,
            "--no-samples" => no_samples = true,
            other => return Err(format!("unknown flag for scenarios: {other}")),
        }
        i += 1;
    }

    let data_path = data_path.ok_or("scenarios requires --data <path>")?;
    // Hard safety guard: never dump individual samples from sealed_heldout!
    let path_lower = data_path.to_string_lossy().to_ascii_lowercase();
    if path_lower.contains("sealed_heldout") || path_lower.contains("heldout") {
        no_samples = true;
    }

    let cases: Vec<ScenarioCase> = read_jsonl(&data_path)?;
    let mut buckets: BTreeMap<u8, ScenarioBucket> = BTreeMap::new();
    let mut all_lat_us = Vec::new();
    let mut all_engine_us = Vec::new();
    let mut failures: Vec<String> = Vec::new();

    for c in &cases {
        if c.frames.is_empty() {
            return Err(format!("case {} has no frames", c.id));
        }
        let b = buckets.entry(c.scenario).or_insert_with(|| ScenarioBucket {
            name: c.scenario_name.clone(),
            ..Default::default()
        });
        b.cases += 1;

        let style = parse_punct_style(&c.punctuation_style);
        let mut frame_outputs = Vec::with_capacity(c.frames.len());
        let mut frame_outcomes = Vec::with_capacity(c.frames.len());
        let mut all_ok = true;
        let mut last_escalated = false;

        for (j, fr) in c.frames.iter().enumerate() {
            let is_final = j + 1 == c.frames.len();
            let input = CorrectionInput {
                raw: &fr.raw,
                is_final,
                app_context: c.app_context.as_deref(),
                user_hotwords: &c.hotwords,
                memory: None,
                enable_itn: c.enable_itn,
                enable_thousands_sep: c.enable_thousands_sep,
                enable_24h_time: c.enable_24h_time,
                enable_spoken_punct: c.enable_spoken_punct,
                enable_structured_list: c.enable_structured_list,
                punctuation_style: style,
                allow_chained_repairs: c.allow_chained_repairs,
                allow_decimal_repairs: c.allow_decimal_repairs,
            };

            let t0 = Instant::now();
            let outcome = CorrectionEngine::run(&input);
            let wall_us = t0.elapsed().as_micros() as u64;
            all_lat_us.push(wall_us);
            all_engine_us.push(outcome.elapsed_us);

            b.total_frames += 1;
            if outcome.fact_guard_revoked {
                b.revoked_frames += 1;
            }
            if outcome.needs_llm_escalation {
                b.esc_any += 1;
            }
            if is_final {
                last_escalated = outcome.needs_llm_escalation;
            }

            let alts = if is_final { &c.accept_alts[..] } else { &[] };
            let frame_ok = matches_want(&outcome.text, &fr.want, alts);
            if frame_ok {
                b.correct_frames += 1;
            } else {
                all_ok = false;
            }

            let expect_def = fr.expect_defer.unwrap_or(c.expect_defer);
            if expect_def {
                b.defer_total += 1;
                if outcome.deferred && outcome.text == fr.raw {
                    b.defer_pass += 1;
                }
            }

            frame_outputs.push(outcome.text.clone());
            frame_outcomes.push(outcome);
        }

        let last_fr = c.frames.last().unwrap();
        let last_pred = frame_outputs.last().unwrap();
        let last_outcome = frame_outcomes.last().unwrap();
        let final_ok = matches_want(last_pred, &last_fr.want, &c.accept_alts);
        if final_ok {
            b.final_exact += 1;
        }
        if all_ok {
            b.all_frames += 1;
        }

        let is_pos_edit = !c.is_negative_keep && !c.expect_defer && last_fr.raw != last_fr.want;
        if is_pos_edit {
            b.pos_total += 1;
            if final_ok {
                b.pos_exact += 1;
            }
            if final_ok || last_escalated {
                b.pos_or_esc += 1;
            }
        }

        if c.is_negative_keep {
            b.neg_total += 1;
            if *last_pred != last_fr.raw {
                b.neg_harmed += 1;
            }
        }

        let mut keep_failed = Vec::new();
        if !c.keep.is_empty() {
            b.keep_total += 1;
            for k in &c.keep {
                if !last_pred.contains(k.as_str()) {
                    keep_failed.push(k.as_str());
                }
            }
            if !keep_failed.is_empty() {
                b.keep_lost += 1;
            }
        }

        let mut anchor_ok = true;
        if !c.anchor.is_empty() {
            b.stream_anchor_total += 1;
            let start = c.anchor_start_frame.min(frame_outputs.len() - 1);
            let started = frame_outputs[start].starts_with(&c.anchor);
            let stable = frame_outputs[start..]
                .iter()
                .all(|o| o.starts_with(&c.anchor));
            if started {
                b.stream_anchor_started += 1;
            }
            if stable {
                b.stream_anchor_pass += 1;
            } else {
                anchor_ok = false;
                if started {
                    b.stream_anchor_reverted += 1;
                }
            }
        }

        let mut binding_failed = false;
        if !c.bindings.is_empty() {
            b.binding_total += 1;
            let ok_all = c
                .bindings
                .iter()
                .all(|bind| check_binding_in_text(last_pred, bind, &c.bindings));
            if ok_all {
                b.binding_pass += 1;
            } else {
                binding_failed = true;
            }
        }

        if c.expect_llm_escalation {
            b.esc_expected += 1;
            if last_escalated {
                b.esc_hit += 1;
            }
        }

        let revoke_reasons: Vec<String> = frame_outcomes
            .iter()
            .flat_map(|o| o.edits.iter())
            .filter(|e| e.reason.starts_with("fact_guard_revoked"))
            .map(|e| e.reason.clone())
            .collect();

        if detail
            && !no_samples
            && (!all_ok
                || !keep_failed.is_empty()
                || !anchor_ok
                || binding_failed
                || !revoke_reasons.is_empty())
        {
            let rev_note = if revoke_reasons.is_empty() {
                String::new()
            } else {
                format!("\n  rev : {}", revoke_reasons.join(" | "))
            };
            failures.push(format!(
                "[{}] S{:02} final_ok={} all_ok={} defer={} esc={} revoked={} keep_lost={:?} anchor_ok={} bind_ok={}\n  raw : {}\n  want: {}\n  pred: {}{rev_note}",
                c.id,
                c.scenario,
                final_ok,
                all_ok,
                last_outcome.deferred,
                last_outcome.needs_llm_escalation,
                last_outcome.fact_guard_revoked,
                keep_failed,
                anchor_ok,
                !binding_failed,
                last_fr.raw.replace('\n', "\\n"),
                last_fr.want.replace('\n', "\\n"),
                last_pred.replace('\n', "\\n"),
            ));
        }
    }

    let mut total = ScenarioBucket::default();
    println!("=== 16-Scenario Evaluation: {label} (no_samples={no_samples}) ===");
    println!(
        "{:<4} {:>7} {:>7} {:>7} {:>8} {:>7} {:>7} {:>7} {:>7} {:>6}",
        "Scen", "Exact", "Frames", "PosRec", "NegHarm", "KeepLst", "Defer", "Anchor", "Bind", "Revkd"
    );
    for (sc, b) in &buckets {
        total.add_from(b);
        let pct_str = |num: usize, den: usize| -> String {
            if den == 0 {
                "-".to_string()
            } else {
                format!("{num}/{den}")
            }
        };
        println!(
            "S{:02}  {:>7} {:>7} {:>7} {:>8} {:>7} {:>7} {:>7} {:>7} {:>6}",
            sc,
            pct_str(b.final_exact, b.cases),
            pct_str(b.correct_frames, b.total_frames),
            pct_str(b.pos_exact, b.pos_total),
            pct_str(b.neg_harmed, b.neg_total),
            pct_str(b.keep_lost, b.keep_total),
            pct_str(b.defer_pass, b.defer_total),
            pct_str(b.stream_anchor_pass, b.stream_anchor_total),
            pct_str(b.binding_pass, b.binding_total),
            b.revoked_frames,
        );
    }

    let rate = |n: usize, d: usize| if d == 0 { 0.0 } else { 100.0 * n as f64 / d as f64 };
    println!("-----------------------------------------------------------------------------");
    println!(
        "ALL  {}/{} ({:.1}%) | all_frames_cases={}/{} | frames={}/{} ({:.1}%)",
        total.final_exact,
        total.cases,
        rate(total.final_exact, total.cases),
        total.all_frames,
        total.cases,
        total.correct_frames,
        total.total_frames,
        rate(total.correct_frames, total.total_frames),
    );
    println!(
        "pos_repair_recall={}/{} ({:.1}%) | pos_or_escalated={}/{} ({:.1}%)",
        total.pos_exact,
        total.pos_total,
        rate(total.pos_exact, total.pos_total),
        total.pos_or_esc,
        total.pos_total,
        rate(total.pos_or_esc, total.pos_total),
    );
    println!(
        "neg_keep_harm={}/{} ({:.2}%) | keep_lost={}/{} | defer_acc={}/{} ({:.1}%)",
        total.neg_harmed,
        total.neg_total,
        rate(total.neg_harmed, total.neg_total),
        total.keep_lost,
        total.keep_total,
        total.defer_pass,
        total.defer_total,
        rate(total.defer_pass, total.defer_total),
    );
    println!(
        "stream_anchor={}/{} (reverted={}/{}) | relational_binding={}/{} | fact_guard_revoked={} | escalated={} (expected_hit={}/{})",
        total.stream_anchor_pass,
        total.stream_anchor_total,
        total.stream_anchor_reverted,
        total.stream_anchor_started,
        total.binding_pass,
        total.binding_total,
        total.revoked_frames,
        total.esc_any,
        total.esc_hit,
        total.esc_expected,
    );
    print_latency_us("Latency wall (per frame)", &all_lat_us);
    print_latency_us("Latency engine.elapsed_us", &all_engine_us);

    if detail && !no_samples && !failures.is_empty() {
        println!("\n--- Failures ({}) ---", failures.len());
        for line in failures {
            println!("{line}");
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Subcommand 3: audio32 (ported metrics from 146abce metrics.rs)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Audio32Row {
    id: String,
    #[allow(dead_code)]
    bucket: String,
    #[allow(dead_code)]
    category: String,
    #[allow(dead_code)]
    language: String,
    duration_sec: f64,
    reference_text: String,
    sensevoice_raw: String,
    #[serde(default)]
    sensevoice_llm_polished: String,
    #[serde(default)]
    sensevoice_llm_elapsed_ms: u64,
    qwen3_06b_raw: String,
    #[serde(default)]
    qwen3_06b_llm_polished: String,
    #[serde(default)]
    qwen3_06b_llm_elapsed_ms: u64,
    qwen3_17b_raw: String,
    qwen3_17b_llm_polished: String,
    llm_elapsed_ms: u64,
    #[serde(default)]
    v097_tier1: Option<Value>,
    #[serde(default)]
    v097_tier2: Option<Value>,
    #[serde(default)]
    v097_sv_tier2: Option<Value>,
    #[serde(default)]
    v097_q06_tier2: Option<Value>,
}

/// Exact frozen snapshot of ShionType v0.9.7 `domain::deterministic_clean_dictation`
/// before CorrectionEngine integration, so 4-way comparisons remain faithful.
fn v097_deterministic_clean_dictation(raw: &str) -> String {
    let mut s = sanitize_asr_raw_output(raw);
    if s.is_empty() {
        return s;
    }
    const LEADING_FILLERS: &[&str] = &[
        "就是说",
        "然后呢",
        "怎么说呢",
        "这个吧",
        "那个",
        "这个",
        "就是",
        "嗯",
        "啊",
        "呃",
        "额",
        "哦",
        "哎",
    ];
    loop {
        let mut stripped_any = false;
        let trimmed = s.trim_start();
        for filler in LEADING_FILLERS {
            if let Some(rest) = trimmed.strip_prefix(filler) {
                let next_ch = rest.chars().next();
                if next_ch.is_none()
                    || next_ch.is_some_and(|c| {
                        c.is_whitespace() || matches!(c, '，' | ',' | '。' | '、' | '！' | '？')
                    })
                {
                    s = rest
                        .trim_start_matches(|c: char| {
                            c.is_whitespace() || matches!(c, '，' | ',' | '、')
                        })
                        .to_string();
                    stripped_any = true;
                    break;
                }
            }
        }
        if !stripped_any {
            break;
        }
    }
    post_clean_dictation_output(s.trim())
}

#[derive(Default)]
struct WayAgg {
    n: usize,
    sum_t1_acc: f64,
    sum_t2_acc: f64,
    sum_t2_mer: f64,
    sum_tail_recall: f64,
    filler_rates: Vec<f64>,
    sum_fact_ret: f64,
    sum_fact_ref: f64,
    trunc_pass: usize,
    tag_leaks: usize,
    rep_loops: usize,
    sum_composite: f64,
    lat_us: Vec<u64>,
    lat_dict_us: Vec<u64>,
    lat_xl_us: Vec<u64>,
    changed: usize,
    deferred: usize,
    escalated: usize,
    revoked: usize,
}

impl WayAgg {
    fn record(
        &mut self,
        ref_text: &str,
        raw_asr: &str,
        hyp_text: &str,
        dur_sec: f64,
        elapsed_us: u64,
        deferred: bool,
        escalated: bool,
        revoked: bool,
    ) {
        let sc = evaluate_audio_sample(ref_text, raw_asr, hyp_text, dur_sec);
        self.n += 1;
        self.sum_t1_acc += sc.raw_vs_ref_acc;
        self.sum_t2_acc += sc.t2_acc;
        self.sum_t2_mer += sc.t2_mer;
        self.sum_tail_recall += sc.tail_recall;
        if let Some(fr) = sc.filler_removal_rate {
            self.filler_rates.push(fr);
        }
        self.sum_fact_ret += sc.fact_retention_rate;
        self.sum_fact_ref += sc.fact_vs_ref_rate;
        if sc.truncation_guard_passed {
            self.trunc_pass += 1;
        }
        if sc.hyp_tag_leaks > 0 {
            self.tag_leaks += 1;
        }
        if sc.hyp_rep_loop {
            self.rep_loops += 1;
        }
        self.sum_composite += sc.composite_score;
        self.lat_us.push(elapsed_us);
        if dur_sec <= 180.0 {
            self.lat_dict_us.push(elapsed_us);
        } else {
            self.lat_xl_us.push(elapsed_us);
        }
        if hyp_text != raw_asr {
            self.changed += 1;
        }
        if deferred {
            self.deferred += 1;
        }
        if escalated {
            self.escalated += 1;
        }
        if revoked {
            self.revoked += 1;
        }
    }
}

fn fmt_lat_triple(values: &[u64], lat_in_ms: bool) -> String {
    let mut buf = values.to_vec();
    let p50 = percentile_u64(&mut buf, 0.50);
    let p95 = percentile_u64(&mut buf, 0.95);
    let p99 = percentile_u64(&mut buf, 0.99);
    if lat_in_ms {
        format!("P50={}ms P95={}ms P99={}ms", p50 / 1000, p95 / 1000, p99 / 1000)
    } else {
        format!("P50={}us P95={}us P99={}us", p50, p95, p99)
    }
}

fn print_way(label: &str, a: &WayAgg, lat_in_ms: bool) {
    let n = a.n.max(1) as f64;
    let avg_filler = if a.filler_rates.is_empty() {
        0.0
    } else {
        a.filler_rates.iter().sum::<f64>() / a.filler_rates.len() as f64
    };
    let lat_str = fmt_lat_triple(&a.lat_us, lat_in_ms);
    println!(
        "{:<18} T1={:5.2}% T2={:5.2}% MER={:5.2}% Tail={:5.2}% Fill={:5.2}% FactRaw={:5.2}% FactRef={:5.2}% Trunc={:2}/{:2} Tag={} Rep={} Comp={:5.2} chg={:2} | {lat_str}",
        label,
        100.0 * a.sum_t1_acc / n,
        100.0 * a.sum_t2_acc / n,
        100.0 * a.sum_t2_mer / n,
        100.0 * a.sum_tail_recall / n,
        100.0 * avg_filler,
        100.0 * a.sum_fact_ret / n,
        100.0 * a.sum_fact_ref / n,
        a.trunc_pass,
        a.n,
        a.tag_leaks,
        a.rep_loops,
        a.sum_composite / n,
        a.changed,
    );
    if !a.lat_dict_us.is_empty() && !a.lat_xl_us.is_empty() && !lat_in_ms {
        println!(
            "   {:<15} dict(<=180s,n={}): {} | XL(>180s,n={}): {}",
            "",
            a.lat_dict_us.len(),
            fmt_lat_triple(&a.lat_dict_us, false),
            a.lat_xl_us.len(),
            fmt_lat_triple(&a.lat_xl_us, false),
        );
    }
}

fn tally_fillers(raw: &str, counts: &mut BTreeMap<String, usize>) {
    let stage_clean = strip_stage_and_markup(raw);
    let (no_en, en_cnt) = strip_isolated_en_hesitations(&stage_clean);
    if en_cnt > 0 {
        *counts.entry("um/uh".to_string()).or_insert(0) += en_cnt;
    }
    for phrase in ["嗯哼", "呢个", "那个", "这个", "就是说", "然后呢"] {
        let c = no_en.matches(phrase).count();
        if c > 0 {
            *counts.entry(phrase.to_string()).or_insert(0) += c;
        }
    }
    for ch in no_en.chars() {
        if matches!(ch, '呃' | '啊' | '嗯' | '哦' | '唉' | '哎' | '诶' | '嘛' | '哈') {
            *counts.entry(ch.to_string()).or_insert(0) += 1;
        }
    }
}

fn profile_hl_stages(raw: &str) -> (u64, u64, u64, u64, u64, u64) {
    use shion_type_lib::correction::{
        disfluency, normalize_format, phonetic_lexicon, protection, self_repair,
    };
    let input = CorrectionInput::for_dictation(raw, true, None, &[], None);
    let t0 = Instant::now();
    let base_mask = protection::build_protection_mask(raw);
    let snapshot = protection::capture_relational_snapshot(raw);
    let s1 = t0.elapsed().as_micros() as u64;
    let locked = base_mask.is_fully_protected_utterance();
    let mut current = raw.to_string();
    let mut edits = Vec::new();
    let t1 = Instant::now();
    if !locked {
        let (after, mut e) = phonetic_lexicon::apply_recognition_repairs(&current, &base_mask, &input);
        current = after;
        edits.append(&mut e);
    }
    let s2 = t1.elapsed().as_micros() as u64;
    let t2 = Instant::now();
    let rep = self_repair::apply_self_repairs(&current, &input);
    current = rep.text;
    edits.extend(rep.edits);
    let s3 = t2.elapsed().as_micros() as u64;
    let t3 = Instant::now();
    if !locked && !rep.deferred {
        let m4 = protection::build_protection_mask(&current);
        let (after, mut e) = disfluency::apply_disfluency_cleanup(&current, &m4, &input);
        current = after;
        edits.append(&mut e);
    }
    let s4 = t3.elapsed().as_micros() as u64;
    let t4 = Instant::now();
    if !locked && !rep.deferred {
        let m5 = protection::build_protection_mask(&current);
        let (after, mut e) = normalize_format::apply_normalization_and_formatting(&current, &m5, &input);
        current = after;
        edits.append(&mut e);
    }
    let s5 = t4.elapsed().as_micros() as u64;
    let t5 = Instant::now();
    let _ = protection::verify_relational_integrity(&snapshot, &current, &edits);
    let s6 = t5.elapsed().as_micros() as u64;
    (s1, s2, s3, s4, s5, s6)
}

fn cmd_audio32(args: &[String]) -> Result<(), String> {
    let mut engine = String::from("all");
    let mut data_path = resolve_repo_path(DEFAULT_AUDIO32_PATH);
    let mut detail = false;
    let mut dump_fillers = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--engine" => {
                i += 1;
                engine = args.get(i).ok_or("--engine requires a value")?.clone();
            }
            "--data" => {
                i += 1;
                let v = args.get(i).ok_or("--data requires a path")?;
                data_path = resolve_repo_path(v);
            }
            "--detail" => detail = true,
            "--dump-fillers" => dump_fillers = true,
            other => return Err(format!("unknown flag for audio32: {other}")),
        }
        i += 1;
    }

    let engines: Vec<&str> = match engine.as_str() {
        "qwen3_17b" => vec!["qwen3_17b"],
        "qwen3_06b" => vec!["qwen3_06b"],
        "sensevoice" => vec!["sensevoice"],
        "all" => vec!["qwen3_17b", "qwen3_06b", "sensevoice"],
        other => return Err(format!("invalid --engine: {other}")),
    };

    let rows: Vec<Audio32Row> = read_jsonl(&data_path)?;
    println!("=== Audio32 4-Way Comparison ({} clips) ===", rows.len());

    for eng in engines {
        println!("\n--- Engine: {eng} ---");
        let mut w_raw = WayAgg::default();
        let mut w_v097 = WayAgg::default();
        let mut w_llm = WayAgg::default();
        let mut w_hl = WayAgg::default();
        let mut recorded_comp_sum = 0.0;
        let mut recorded_comp_n = 0usize;
        let mut fillers_raw: BTreeMap<String, usize> = BTreeMap::new();
        let mut fillers_v097: BTreeMap<String, usize> = BTreeMap::new();
        let mut fillers_llm: BTreeMap<String, usize> = BTreeMap::new();
        let mut fillers_hl: BTreeMap<String, usize> = BTreeMap::new();

        let mut filler_ctx: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
        for r in &rows {
            let (raw, llm_pol, llm_ms, rec_t2) = match eng {
                "qwen3_17b" => (
                    &r.qwen3_17b_raw,
                    &r.qwen3_17b_llm_polished,
                    r.llm_elapsed_ms,
                    r.v097_tier2.as_ref(),
                ),
                "qwen3_06b" => (
                    &r.qwen3_06b_raw,
                    &r.qwen3_06b_llm_polished,
                    r.qwen3_06b_llm_elapsed_ms,
                    r.v097_q06_tier2.as_ref(),
                ),
                _ => (
                    &r.sensevoice_raw,
                    &r.sensevoice_llm_polished,
                    r.sensevoice_llm_elapsed_ms,
                    r.v097_sv_tier2.as_ref(),
                ),
            };
            if let Some(t2) = rec_t2.and_then(|v| v["composite_score"].as_f64()) {
                recorded_comp_sum += t2;
                recorded_comp_n += 1;
            }
            if eng == "qwen3_17b" {
                let _ = &r.v097_tier1;
            }

            // 1. Raw ASR
            w_raw.record(&r.reference_text, raw, raw, r.duration_sec, 0, false, false, false);
            tally_fillers(raw, &mut fillers_raw);

            // 2. v0.9.7 deterministic fallback
            let t0 = Instant::now();
            let v097_out = v097_deterministic_clean_dictation(raw);
            let v097_us = t0.elapsed().as_micros() as u64;
            w_v097.record(
                &r.reference_text,
                raw,
                &v097_out,
                r.duration_sec,
                v097_us,
                false,
                false,
                false,
            );
            tally_fillers(&v097_out, &mut fillers_v097);

            // 3. Recorded Qwen3-1.7B LLM
            w_llm.record(
                &r.reference_text,
                raw,
                llm_pol,
                r.duration_sec,
                llm_ms * 1000,
                false,
                false,
                false,
            );
            tally_fillers(llm_pol, &mut fillers_llm);

            // 4. New pure-code HL Engine
            let input = CorrectionInput::for_dictation(raw, true, None, &[], None);
            let t1 = Instant::now();
            let out = CorrectionEngine::run(&input);
            let hl_us = t1.elapsed().as_micros() as u64;
            w_hl.record(
                &r.reference_text,
                raw,
                &out.text,
                r.duration_sec,
                hl_us,
                out.deferred,
                out.needs_llm_escalation,
                out.fact_guard_revoked,
            );
            tally_fillers(&out.text, &mut fillers_hl);

            if dump_fillers {
                if r.id == "XL02_aishell4_300s" {
                    use shion_type_lib::correction::{
                        disfluency, normalize_format, phonetic_lexicon, protection, self_repair,
                    };
                    let m1 = protection::build_protection_mask(raw);
                    let snap = protection::capture_relational_snapshot(raw);
                    let (s2, mut e) = phonetic_lexicon::apply_recognition_repairs(raw, &m1, &input);
                    let sr = self_repair::apply_self_repairs(&s2, &input);
                    let s3 = sr.text;
                    e.extend(sr.edits);
                    let m4 = protection::build_protection_mask(&s3);
                    let (s4, mut e4) = disfluency::apply_disfluency_cleanup(&s3, &m4, &input);
                    e.append(&mut e4);
                    let m5 = protection::build_protection_mask(&s4);
                    let (s5, mut e5) = normalize_format::apply_normalization_and_formatting(&s4, &m5, &input);
                    e.append(&mut e5);
                    let vres = protection::verify_relational_integrity(&snap, &s5, &e);
                    let snip = |t: &str| -> String {
                        if let Some(pos) = t.find("突发") {
                            let c: Vec<char> = t[pos..].chars().take(34).collect();
                            c.into_iter().collect()
                        } else {
                            "<none>".to_string()
                        }
                    };
                    println!("  [XL02 {eng} TRACE]\n    raw: {}\n    s4 : {}\n    s5 : {}\n    verify: {vres:?}", snip(raw), snip(&s4), snip(&s5));
                }
                for tok in ["呃", "嗯", "啊", "就是说", "这个", "那个"] {
                    let chars: Vec<char> = out.text.chars().collect();
                    let tchars: Vec<char> = tok.chars().collect();
                    let tlen = tchars.len();
                    let mut p = 0usize;
                    while p + tlen <= chars.len() {
                        if &chars[p..p + tlen] == &tchars[..] {
                            let lo = p.saturating_sub(8);
                            let hi = (p + tlen + 8).min(chars.len());
                            let sn: String = chars[lo..hi].iter().collect();
                            filler_ctx.entry(tok).or_default().push(sn.replace('\n', " "));
                            p += tlen;
                        } else {
                            p += 1;
                        }
                    }
                }
            }

            if detail {
                let hl_sc = evaluate_audio_sample(&r.reference_text, raw, &out.text, r.duration_sec);
                let llm_sc = evaluate_audio_sample(&r.reference_text, raw, llm_pol, r.duration_sec);
                if out.fact_guard_revoked || hl_us > 1000 || (hl_sc.t2_acc - llm_sc.t2_acc).abs() > 0.05 {
                    let rev_reason = out
                        .edits
                        .iter()
                        .find(|e| e.reason.starts_with("fact_guard_revoked"))
                        .map(|e| e.reason.as_str())
                        .unwrap_or("-");
                    let stage_str = if hl_us > 1000 {
                        let (s1, s2, s3, s4, s5, s6) = profile_hl_stages(raw);
                        format!(" stages_us=[mask={s1},rec={s2},rep={s3},dis={s4},norm={s5},grd={s6}]")
                    } else {
                        String::new()
                    };
                    println!(
                        "  [{}] dur={:.0}s chars={} lat={}us llm_t2={:.3} hl_t2={:.3} factRaw={:.2} factRef={:.2} rev={} ({rev_reason}){stage_str}",
                        r.id,
                        r.duration_sec,
                        raw.chars().count(),
                        hl_us,
                        llm_sc.t2_acc,
                        hl_sc.t2_acc,
                        hl_sc.fact_retention_rate,
                        hl_sc.fact_vs_ref_rate,
                        out.fact_guard_revoked,
                    );
                }
            }
        }

        print_way("1. Raw ASR", &w_raw, false);
        print_way("2. v0.9.7 DetFB", &w_v097, false);
        print_way("3. Qwen3-1.7B LLM", &w_llm, true);
        print_way("4. New HL Engine", &w_hl, false);
        if detail {
            println!("   Fillers remaining (raw):  {fillers_raw:?}");
            println!("   Fillers remaining (v097): {fillers_v097:?}");
            println!("   Fillers remaining (llm):  {fillers_llm:?}");
            println!("   Fillers remaining (hl):   {fillers_hl:?}");
        }
        if dump_fillers {
            for tok in ["呃", "嗯", "啊", "就是说", "这个", "那个"] {
                if let Some(list) = filler_ctx.get(tok) {
                    let cap = if tok == "这个" || tok == "那个" { 16 } else { list.len() };
                    println!("   CTX[{tok}] (total={}, showing {}):", list.len(), cap.min(list.len()));
                    for s in list.iter().take(cap) {
                        println!("     |{s}|");
                    }
                }
            }
        }
        if recorded_comp_n > 0 {
            println!(
                "   HL telemetry: deferred={} escalated={} fact_guard_revoked={} | 146abce recorded LLM avg_comp={:.2}",
                w_hl.deferred,
                w_hl.escalated,
                w_hl.revoked,
                recorded_comp_sum / recorded_comp_n as f64
            );
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Metrics ported from commit 146abce: src-tauri/src/bin/shion_bench/metrics.rs
// ---------------------------------------------------------------------------

struct AudioSampleScore {
    raw_vs_ref_acc: f64,
    t2_acc: f64,
    t2_mer: f64,
    tail_recall: f64,
    filler_removal_rate: Option<f64>,
    fact_retention_rate: f64,
    fact_vs_ref_rate: f64,
    truncation_guard_passed: bool,
    hyp_tag_leaks: usize,
    hyp_rep_loop: bool,
    composite_score: f64,
}

fn compute_fact_rate(source_text: &str, hyp_norm_t1: &str) -> f64 {
    let facts = extract_protected_facts(source_text);
    let mut fact_items: Vec<String> = facts
        .numerics
        .iter()
        .map(|n| n.canonical_value.to_string())
        .collect();
    for id in &facts.identifiers {
        fact_items.push(id.to_ascii_lowercase());
    }
    let unique_facts: HashSet<String> = fact_items.into_iter().collect();
    let fact_total = unique_facts.len();
    if fact_total == 0 {
        return 1.0;
    }
    let fact_preserved = unique_facts
        .iter()
        .filter(|f| {
            if hyp_norm_t1.contains(f.as_str()) {
                return true;
            }
            if let Some(stem) = f.strip_suffix(".0") {
                return hyp_norm_t1.contains(stem);
            }
            false
        })
        .count();
    fact_preserved as f64 / fact_total as f64
}

fn evaluate_audio_sample(
    reference_text: &str,
    asr_raw_text: &str,
    polished_text: &str,
    _duration_sec: f64,
) -> AudioSampleScore {
    let ref_norm_t1 = normalize_for_eval(reference_text, false);
    let raw_norm_t1 = normalize_for_eval(asr_raw_text, false);
    let ref_toks_t1 = tokenize_mixed(&ref_norm_t1);
    let raw_toks_t1 = tokenize_mixed(&raw_norm_t1);

    let (raw_subs, raw_dels, raw_ins) = edit_counts(&ref_toks_t1, &raw_toks_t1);
    let raw_mer = if ref_toks_t1.is_empty() {
        if raw_toks_t1.is_empty() { 0.0 } else { 1.0 }
    } else {
        (raw_subs + raw_dels + raw_ins) as f64 / ref_toks_t1.len() as f64
    };
    let raw_acc = (1.0 - raw_mer).clamp(0.0, 1.0);

    let ref_norm_t2 = normalize_for_eval(reference_text, true);
    let hyp_norm_t2 = normalize_for_eval(polished_text, true);
    let ref_toks_t2 = tokenize_mixed(&ref_norm_t2);
    let hyp_toks_t2 = tokenize_mixed(&hyp_norm_t2);
    let (subs, dels, ins) = edit_counts(&ref_toks_t2, &hyp_toks_t2);
    let t2_mer = if ref_toks_t2.is_empty() {
        if hyp_toks_t2.is_empty() { 0.0 } else { 1.0 }
    } else {
        (subs + dels + ins) as f64 / ref_toks_t2.len() as f64
    };
    let t2_acc = (1.0 - t2_mer).clamp(0.0, 1.0);

    let hyp_norm_t1 = normalize_for_eval(polished_text, false);
    let hyp_toks_t1 = tokenize_mixed(&hyp_norm_t1);
    let tail_recall = compute_tail_recall(&ref_toks_t1, &hyp_toks_t1);

    let f_before = count_spoken_fillers(asr_raw_text);
    let f_after = count_spoken_fillers(polished_text);
    let f_rate = if f_before > 0 {
        Some(((f_before.saturating_sub(f_after)) as f64 / f_before as f64).clamp(0.0, 1.0))
    } else {
        None
    };

    let fact_rate = compute_fact_rate(asr_raw_text, &hyp_norm_t1);
    let fact_vs_ref_rate = compute_fact_rate(reference_text, &hyp_norm_t1);

    let raw_tag_leaks = detect_asr_tag_leaks(asr_raw_text).len();
    let raw_rep_loop = detect_repetition_loop(&raw_toks_t1);
    let hyp_tag_leaks = detect_asr_tag_leaks(polished_text).len();
    let hyp_rep_loop = detect_repetition_loop(&hyp_toks_t1);

    let non_empty_raw = count_content_units(asr_raw_text) > 0;
    let non_empty_pol = count_content_units(polished_text) > 0;
    let trunc_ok = (!non_empty_raw || non_empty_pol)
        && !is_dictation_output_truncated(asr_raw_text, polished_text)
        && hyp_tag_leaks == 0;

    let filler_component = f_rate.unwrap_or(1.0);
    let trunc_component = if trunc_ok { 1.0 } else { 0.0 };
    let clean_component = if raw_tag_leaks == 0 && !raw_rep_loop {
        1.0
    } else {
        0.0
    };
    let composite = 100.0
        * (0.35 * raw_acc
            + 0.25 * t2_acc
            + 0.15 * compute_tail_recall(&ref_toks_t1, &raw_toks_t1)
            + 0.10 * fact_rate
            + 0.05 * filler_component
            + 0.05 * trunc_component
            + 0.05 * clean_component);

    AudioSampleScore {
        raw_vs_ref_acc: raw_acc,
        t2_acc,
        t2_mer,
        tail_recall,
        filler_removal_rate: f_rate,
        fact_retention_rate: fact_rate,
        fact_vs_ref_rate,
        truncation_guard_passed: trunc_ok,
        hyp_tag_leaks,
        hyp_rep_loop,
        composite_score: composite,
    }
}

fn trad_to_simp(ch: char) -> char {
    match ch {
        '說' => '说', '話' => '话', '開' => '开', '關' => '关', '會' => '会', '議' => '议',
        '認' => '认', '識' => '识', '這' => '这', '個' => '个', '們' => '们', '為' => '为',
        '與' => '与', '產' => '产', '體' => '体', '學' => '学', '國' => '国', '電' => '电',
        '腦' => '脑', '網' => '网', '機' => '机', '時' => '时', '間' => '间', '動' => '动',
        '經' => '经', '過' => '过', '進' => '进', '發' => '发', '現' => '现', '實' => '实',
        '對' => '对', '請' => '请', '讓' => '让', '從' => '从', '問' => '问', '題' => '题',
        '點' => '点', '結' => '结', '論' => '论', '應' => '应', '該' => '该', '還' => '还',
        '沒' => '没', '無' => '无', '業' => '业', '務' => '务', '區' => '区', '條' => '条',
        '線' => '线', '計' => '计', '劃' => '划', '轉' => '转', '換' => '换', '專' => '专',
        '將' => '将', '裡' => '里', '後' => '后', '麼' => '么', '兩' => '两', '來' => '来',
        '見' => '见', '覺' => '觉', '變' => '变', '樣' => '样', '種' => '种', '類' => '类',
        '場' => '场', '記' => '记', '錄' => '录', '內' => '内', '寫' => '写', '讀' => '读',
        '聽' => '听', '講' => '讲', '語' => '语', '調' => '调', '優' => '优', '準' => '准',
        '確' => '确', '數' => '数', '據' => '据', '資' => '资', '訊' => '讯', '統' => '统',
        '軟' => '软', '圖' => '图', '組' => '组', '織' => '织', '員' => '员', '處' => '处',
        '報' => '报', '總' => '总', '單' => '单', '雙' => '双', '複' => '复', '雜' => '杂',
        '簡' => '简', '難' => '难', '長' => '长', '舊' => '旧', '買' => '买', '賣' => '卖',
        '錢' => '钱', '價' => '价', '萬' => '万', '億' => '亿', '歲' => '岁', '號' => '号',
        '東' => '东', '邊' => '边', '當' => '当', '雖' => '虽', '給' => '给', '幫' => '帮',
        '極' => '极', '飛' => '飞', '車' => '车', '門' => '门', '樓' => '楼', '醫' => '医',
        '銀' => '银', '漲' => '涨', '斷' => '断', '續' => '续', '連' => '连', '壞' => '坏',
        '錯' => '错', '誤' => '误', '選' => '选', '擇' => '择', '決' => '决', '試' => '试',
        '驗' => '验', '測' => '测', '標' => '标',
        _ => ch,
    }
}

fn is_cjk(ch: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&ch) || ('\u{3400}'..='\u{4DBF}').contains(&ch)
}

fn zh_digit_val(ch: char) -> Option<u64> {
    match ch {
        '零' | '〇' => Some(0),
        '一' | '壹' => Some(1),
        '二' | '两' | '貳' | '贰' => Some(2),
        '三' | '參' | '叁' => Some(3),
        '四' | '肆' => Some(4),
        '五' | '伍' => Some(5),
        '六' | '陸' | '陆' => Some(6),
        '七' | '柒' => Some(7),
        '八' | '捌' => Some(8),
        '九' | '玖' => Some(9),
        _ => None,
    }
}

fn parse_zh_compound_number(chars: &[char]) -> Option<u64> {
    if chars.is_empty() {
        return None;
    }
    if chars.len() >= 2 && chars.iter().all(|c| zh_digit_val(*c).is_some()) {
        return None;
    }
    let mut total: u64 = 0;
    let mut section: u64 = 0;
    let mut current: u64 = 0;
    let mut has_any = false;
    for &c in chars {
        if let Some(d) = zh_digit_val(c) {
            current = d;
            has_any = true;
        } else {
            let unit = match c {
                '十' | '拾' => 10,
                '百' | '佰' => 100,
                '千' | '仟' => 1000,
                '万' => {
                    section = (section + current) * 10_000;
                    total += section;
                    section = 0;
                    current = 0;
                    has_any = true;
                    continue;
                }
                '亿' => {
                    section = (section + current) * 100_000_000;
                    total += section;
                    section = 0;
                    current = 0;
                    has_any = true;
                    continue;
                }
                _ => return None,
            };
            has_any = true;
            if unit == 10 && current == 0 && section == 0 {
                current = 1;
            }
            section += current * unit;
            current = 0;
        }
    }
    if !has_any {
        return None;
    }
    Some(total + section + current)
}

fn is_zh_num_char(c: char) -> bool {
    zh_digit_val(c).is_some() || matches!(c, '十' | '拾' | '百' | '佰' | '千' | '仟' | '万' | '亿')
}

fn normalize_spoken_chinese_numbers(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < chars.len() {
        if i + 3 < chars.len() && chars[i] == '百' && chars[i + 1] == '分' && chars[i + 2] == '之' {
            let mut j = i + 3;
            let mut ascii_num = String::new();
            while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.') {
                ascii_num.push(chars[j]);
                j += 1;
            }
            if !ascii_num.is_empty() {
                out.push_str(&ascii_num);
                out.push('%');
                i = j;
                continue;
            }
            let num_start = i + 3;
            let mut num_end = num_start;
            while num_end < chars.len() && is_zh_num_char(chars[num_end]) {
                num_end += 1;
            }
            if num_end > num_start {
                if let Some(val) = parse_zh_compound_number(&chars[num_start..num_end]) {
                    out.push_str(&val.to_string());
                    out.push('%');
                    i = num_end;
                    continue;
                }
                if num_end - num_start == 1 {
                    if let Some(d) = zh_digit_val(chars[num_start]) {
                        out.push_str(&d.to_string());
                        out.push('%');
                        i = num_end;
                        continue;
                    }
                }
            }
        }
        if is_zh_num_char(chars[i]) {
            let mut j = i;
            while j < chars.len() && is_zh_num_char(chars[j]) {
                j += 1;
            }
            let span = &chars[i..j];
            let prev = i.checked_sub(1).map(|k| chars[k]);
            let next = chars.get(j).copied();

            if span.len() >= 2 && span.iter().all(|c| zh_digit_val(*c).is_some()) {
                let digits: String = span
                    .iter()
                    .filter_map(|c| zh_digit_val(*c))
                    .map(|d| char::from_digit(d as u32, 10).unwrap_or('0'))
                    .collect();
                if (span.len() == 4 && (digits.starts_with("19") || digits.starts_with("20")))
                    || (span.len() >= 3 && (digits.starts_with('0') || next == Some('号')))
                {
                    out.push_str(&digits);
                    i = j;
                    continue;
                }
            }

            let has_multiplier = span
                .iter()
                .any(|c| matches!(c, '十' | '拾' | '百' | '佰' | '千' | '仟' | '万' | '亿'));
            if has_multiplier {
                let is_idiom = (span == ['十'] && next == Some('分'))
                    || (span == ['一', '百'] && next == Some('分'))
                    || (span == ['万', '一']);
                if !is_idiom {
                    if let Some(val) = parse_zh_compound_number(span) {
                        out.push_str(&val.to_string());
                        i = j;
                        continue;
                    }
                }
            }

            if span.len() == 1 {
                if let Some(d) = zh_digit_val(span[0]) {
                    let is_ordinal = prev == Some('第') && d >= 1;
                    let before_ascii_id = next.is_some_and(|c| c.is_ascii_alphabetic());
                    let before_counter = d >= 2
                        && next.is_some_and(|c| {
                            matches!(
                                c,
                                '年' | '月' | '日' | '号' | '天' | '周' | '次' | '个' | '米'
                                    | '岁' | '点' | '元' | '块' | '秒' | '分' | '倍' | '亿' | '万'
                            )
                        });
                    if is_ordinal || before_ascii_id || before_counter {
                        out.push_str(&d.to_string());
                        i = j;
                        continue;
                    }
                }
            }

            for &c in span {
                out.push(c);
            }
            i = j;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn strip_stage_and_markup(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '<' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == '>') {
                i += rel_end + 2;
                out.push(' ');
                continue;
            }
        }
        if ch == '[' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == ']') {
                if rel_end <= 24 {
                    i += rel_end + 2;
                    out.push(' ');
                    continue;
                }
            }
        }
        if ch == '(' {
            if let Some(rel_end) = chars[i + 1..].iter().position(|&c| c == ')') {
                let inside: String = chars[i + 1..i + 1 + rel_end].iter().collect();
                let lower = inside.to_ascii_lowercase();
                if matches!(
                    lower.trim(),
                    "applause" | "laughter" | "music" | "cheers" | "sighs" | "笑声" | "掌声" | "音乐"
                ) {
                    i += rel_end + 2;
                    out.push(' ');
                    continue;
                }
            }
        }
        let norm = match ch {
            '\u{3000}' => ' ',
            'ａ'..='ｚ' | 'Ａ'..='Ｚ' | '０'..='９' => {
                char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch)
            }
            '％' => '%',
            '．' => '.',
            _ => trad_to_simp(ch),
        };
        out.push(norm);
        i += 1;
    }
    out
}

fn normalize_for_eval(raw: &str, strip_fillers: bool) -> String {
    let stage_clean = strip_stage_and_markup(raw);
    let num_norm = normalize_spoken_chinese_numbers(&stage_clean);
    let mut cleaned = String::with_capacity(num_norm.len());
    for ch in num_norm.chars() {
        if ch.is_ascii_alphanumeric() || is_cjk(ch) || ch == '%' || ch == '.' || ch == '\'' {
            cleaned.push(ch.to_ascii_lowercase());
        } else {
            cleaned.push(' ');
        }
    }
    if strip_fillers {
        strip_chinese_fillers_for_eval(&cleaned)
    } else {
        cleaned
    }
}

fn strip_isolated_en_hesitations(input: &str) -> (String, usize) {
    let mut out = String::with_capacity(input.len());
    let mut count = 0usize;
    let chars: Vec<(usize, char)> = input.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (b, ch) = chars[i];
        let rest = &input[b..];
        if (rest.starts_with("um")
            || rest.starts_with("uh")
            || rest.starts_with("UM")
            || rest.starts_with("UH")
            || rest.starts_with("Um")
            || rest.starts_with("Uh"))
            && rest.len() >= 2
        {
            let prev_ok = i == 0 || (!chars[i - 1].1.is_ascii_alphanumeric() && chars[i - 1].1 != '\'');
            let after = chars.get(i + 2).map(|x| x.1);
            let next_ok = after.is_none_or(|c| !c.is_ascii_alphanumeric() && c != '\'');
            if prev_ok && next_ok {
                count += 1;
                out.push(' ');
                i += 2;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    (out, count)
}

fn strip_chinese_fillers_for_eval(norm: &str) -> String {
    let mut s = norm.to_string();
    for phrase in ["就是说", "然后呢", "那那个", "这这个", "嗯哼", "呢个", "那个", "这个"] {
        s = s.replace(phrase, " ");
    }
    let (s, _) = strip_isolated_en_hesitations(&s);
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        if matches!(ch, '呃' | '啊' | '嗯' | '哦' | '唉' | '哎' | '诶' | '嘛' | '哈' | '呢') {
            continue;
        }
        out.push(ch);
    }
    out
}

fn count_spoken_fillers(raw: &str) -> usize {
    let stage_clean = strip_stage_and_markup(raw);
    let (no_en, en_cnt) = strip_isolated_en_hesitations(&stage_clean);
    let mut count = en_cnt;
    for phrase in ["嗯哼", "呢个", "那个", "这个", "就是说", "然后呢"] {
        count += no_en.matches(phrase).count();
    }
    for ch in no_en.chars() {
        if matches!(ch, '呃' | '啊' | '嗯' | '哦' | '唉' | '哎' | '诶' | '嘛' | '哈') {
            count += 1;
        }
    }
    count
}

fn tokenize_mixed(norm: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut ascii_buf = String::new();
    let chars: Vec<char> = norm.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        let is_ascii_word = ch.is_ascii_alphanumeric()
            || ch == '%'
            || (ch == '\''
                && !ascii_buf.is_empty()
                && chars.get(idx + 1).is_some_and(|c| c.is_ascii_alphabetic()))
            || (ch == '.'
                && !ascii_buf.is_empty()
                && ascii_buf.chars().all(|c| c.is_ascii_digit())
                && chars.get(idx + 1).is_some_and(|c| c.is_ascii_digit()));
        if is_ascii_word {
            ascii_buf.push(ch.to_ascii_lowercase());
            continue;
        }
        if !ascii_buf.is_empty() {
            tokens.push(std::mem::take(&mut ascii_buf));
        }
        if is_cjk(ch) {
            tokens.push(ch.to_string());
        }
    }
    if !ascii_buf.is_empty() {
        tokens.push(ascii_buf);
    }
    tokens
}

fn edit_counts(ref_tokens: &[String], hyp_tokens: &[String]) -> (usize, usize, usize) {
    let n = ref_tokens.len();
    let m = hyp_tokens.len();
    if n == 0 {
        return (0, 0, m);
    }
    if m == 0 {
        return (0, n, 0);
    }
    let mut prev: Vec<(u32, u32, u32, u32)> = (0..=m).map(|j| (j as u32, 0, 0, j as u32)).collect();
    let mut curr = vec![(0u32, 0u32, 0u32, 0u32); m + 1];
    for i in 1..=n {
        curr[0] = (i as u32, 0, i as u32, 0);
        for j in 1..=m {
            if ref_tokens[i - 1] == hyp_tokens[j - 1] {
                curr[j] = prev[j - 1];
            } else {
                let sub = prev[j - 1];
                let del = prev[j];
                let ins = curr[j - 1];
                if sub.0 <= del.0 && sub.0 <= ins.0 {
                    curr[j] = (sub.0 + 1, sub.1 + 1, sub.2, sub.3);
                } else if del.0 <= ins.0 {
                    curr[j] = (del.0 + 1, del.1, del.2 + 1, del.3);
                } else {
                    curr[j] = (ins.0 + 1, ins.1, ins.2, ins.3 + 1);
                }
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    let (_, s, d, ins) = prev[m];
    (s as usize, d as usize, ins as usize)
}

fn compute_tail_recall(ref_tokens: &[String], hyp_tokens: &[String]) -> f64 {
    if ref_tokens.is_empty() {
        return 1.0;
    }
    if hyp_tokens.is_empty() {
        return 0.0;
    }
    let tail_r_len = (ref_tokens.len() / 6).clamp(6, 28).min(ref_tokens.len());
    let tail_h_len = (hyp_tokens.len() / 3).clamp(24, 96).min(hyp_tokens.len());
    let ref_tail = &ref_tokens[ref_tokens.len() - tail_r_len..];
    let hyp_tail = &hyp_tokens[hyp_tokens.len() - tail_h_len..];
    let n = ref_tail.len();
    let m = hyp_tail.len();
    let mut dp = vec![0usize; m + 1];
    for i in 1..=n {
        let mut prev_diag = 0;
        for j in 1..=m {
            let saved = dp[j];
            if ref_tail[i - 1] == hyp_tail[j - 1] {
                dp[j] = prev_diag + 1;
            } else {
                dp[j] = dp[j].max(dp[j - 1]);
            }
            prev_diag = saved;
        }
    }
    dp[m] as f64 / n as f64
}

fn detect_asr_tag_leaks(raw: &str) -> Vec<String> {
    let lower = raw.to_ascii_lowercase();
    let mut hits = Vec::new();
    for pat in [
        "<asr_text>",
        "language chinese<asr",
        "language english<asr",
        "language cantonese<asr",
        "<|im_start|>",
        "<|im_end|>",
        "<|endoftext|>",
        "<|audio_start|>",
        "<|audio_end|>",
        "<|zh|>",
        "<|en|>",
        "<unk>",
    ] {
        if lower.contains(pat) {
            hits.push(pat.to_string());
        }
    }
    if lower.starts_with("language chinese")
        || lower.starts_with("language english")
        || lower.starts_with("language cantonese")
    {
        hits.push("leading language scaffold".to_string());
    }
    hits
}

fn detect_repetition_loop(tokens: &[String]) -> bool {
    if tokens.len() < 16 {
        return false;
    }
    for gram_len in [4usize, 6, 8, 12] {
        if tokens.len() < gram_len * 4 {
            continue;
        }
        let mut i = 0;
        while i + gram_len * 4 <= tokens.len() {
            let pat = &tokens[i..i + gram_len];
            let mut reps = 1usize;
            let mut pos = i + gram_len;
            while pos + gram_len <= tokens.len() && &tokens[pos..pos + gram_len] == pat {
                reps += 1;
                pos += gram_len;
            }
            if reps >= 4 {
                return true;
            }
            i += 1;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Subcommands 4-7: SHION-U14 Unicode Rule & Weight Pack Toolchain
// ---------------------------------------------------------------------------

fn load_pack_bytes_arg(arg: &str) -> Result<Vec<u8>, String> {
    let trimmed = arg.trim();
    if trimmed.starts_with(SHION_U14_PREFIX) {
        return Ok(trimmed.as_bytes().to_vec());
    }
    let path = resolve_repo_path(trimmed);
    fs::read(&path).map_err(|e| format!("failed to read pack {}: {e}", path.display()))
}

fn emit_rust_u14_module(
    out_path: &Path,
    spec: &ShionBrainSpec,
    wrapped_u14: &str,
    sha256_hex: &str,
    u14_chars: usize,
    raw_bytes: usize,
    compressed_bytes: usize,
    unique_strings: usize,
    weights: &ModeAWeights,
) -> Result<(), String> {
    let mut rust = String::with_capacity(wrapped_u14.len() + 1024);
    rust.push_str("//! Optional exported SHION-U14 unified Unicode Brain (all 6 stages + 7 Mode-A heads).\n");
    rust.push_str("//! Source of truth: `src-tauri/assets/shion_brain.json`\n");
    rust.push_str("//! Default release builds embed `OUT_DIR/shion_brain.bin` generated by `src-tauri/build.rs`.\n");
    rust.push_str("//! Export on demand with:\n");
    rust.push_str("//! `cargo run --release --manifest-path src-tauri/Cargo.toml --features hl-bench --bin shion_hl_bench -- pack --input src-tauri/assets/shion_brain.json --emit-rust shion_brain_u14.rs --verify-roundtrip`\n");
    rust.push_str("//!\n");
    rust.push_str(&format!(
        "//! Pack: `{}` v{} | {} homophone + {} translit + {} wordlists ({} entries) + {} kv_tables\n",
        spec.pack_id,
        spec.pack_version,
        spec.homophone_rules.len(),
        spec.translit_rules.len(),
        spec.wordlists.len(),
        spec.total_wordlist_entries(),
        spec.kv_tables.len(),
    ));
    rust.push_str(&format!(
        "//! Payload: {} unique strings | raw={} B -> deflate={} B -> {} CJK-14bit chars ({} B UTF-8 / {} B UTF-16)\n",
        unique_strings,
        raw_bytes,
        compressed_bytes,
        u14_chars,
        SHION_U14_PREFIX.len() + u14_chars * 3,
        SHION_U14_PREFIX.len() * 2 + u14_chars * 2,
    ));
    rust.push_str(&format!(
        "//! Mode-A 7 heads (104w=52c): `{}`\n//! SHA-256: `{}`\n\n",
        weights.full_ribbon_u14(),
        sha256_hex
    ));
    rust.push_str("pub const SHION_BRAIN_U14: &str = concat!(\n");
    for line in wrapped_u14.lines() {
        rust.push_str("    \"");
        rust.push_str(line);
        rust.push_str("\",\n");
    }
    rust.push_str(");\n");

    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
        }
    }
    fs::write(out_path, rust.as_bytes())
        .map_err(|e| format!("failed to write {}: {e}", out_path.display()))
}

fn cmd_pack(args: &[String]) -> Result<(), String> {
    let mut input_path: Option<PathBuf> = None;
    let mut output_bin_path: Option<PathBuf> = None;
    let mut output_path: Option<PathBuf> = None;
    let mut emit_rust_path: Option<PathBuf> = None;
    let mut hmac_key: Option<String> = None;
    let mut verify_roundtrip = false;
    let mut wrap_width: usize = 80;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--input" => {
                i += 1;
                let v = args.get(i).ok_or("--input requires a JSON file path")?;
                input_path = Some(resolve_repo_path(v));
            }
            "--output-bin" => {
                i += 1;
                let v = args.get(i).ok_or("--output-bin requires a path")?;
                output_bin_path = Some(PathBuf::from(v));
            }
            "--output" => {
                i += 1;
                let v = args.get(i).ok_or("--output requires a path")?;
                output_path = Some(PathBuf::from(v));
            }
            "--emit-rust" => {
                i += 1;
                let v = args.get(i).ok_or("--emit-rust requires a path")?;
                emit_rust_path = Some(PathBuf::from(v));
            }
            "--hmac-key" => {
                i += 1;
                let v = args.get(i).ok_or("--hmac-key requires a secret string")?;
                hmac_key = Some(v.clone());
            }
            "--width" => {
                i += 1;
                let v = args.get(i).ok_or("--width requires a number")?;
                wrap_width = v
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --width: {v}"))?;
            }
            "--verify-roundtrip" => verify_roundtrip = true,
            other => return Err(format!("unknown flag for pack: {other}")),
        }
        i += 1;
    }

    let input_path = input_path.ok_or("pack requires --input <shion_brain.json>")?;
    let json_text = fs::read_to_string(&input_path)
        .map_err(|e| format!("failed to read {}: {e}", input_path.display()))?;
    let spec: ShionBrainSpec = serde_json::from_str(&json_text)
        .map_err(|e| format!("failed to parse JSON {}: {e}", input_path.display()))?;
    let canonical = spec.canonicalized()?;

    let encoded_bin = match &hmac_key {
        Some(key) => encode_pack_bin_signed(&canonical, key.as_bytes())?,
        None => encode_pack_bin(&canonical)?,
    };
    let encoded_u14 = match &hmac_key {
        Some(key) => encode_pack_u14_signed(&canonical, key.as_bytes())?,
        None => encode_pack_u14(&canonical)?,
    };
    let wrapped = wrap_u14_lines(&encoded_u14, wrap_width);
    let key_bytes = hmac_key.as_deref().map(str::as_bytes);
    let decoded_bin = decode_pack_bin_verified(&encoded_bin, key_bytes)?;
    let decoded_u14 = decode_pack_u14_verified(&wrapped, key_bytes)?;

    if verify_roundtrip {
        if decoded_bin.spec != canonical {
            return Err("SHU1 binary round-trip verification FAILED: decoded spec differs from input JSON".to_string());
        }
        if decoded_u14.spec != canonical {
            return Err("SHION-U14 round-trip verification FAILED: decoded spec differs from input JSON".to_string());
        }
        if decoded_bin.sha256_hex != decoded_u14.sha256_hex {
            return Err("binary vs U14 SHA-256 mismatch".to_string());
        }
    }

    if let Some(ref bin_p) = output_bin_path {
        if let Some(parent) = bin_p.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
            }
        }
        fs::write(bin_p, &encoded_bin)
            .map_err(|e| format!("failed to write {}: {e}", bin_p.display()))?;
    }

    if let Some(ref out_p) = output_path {
        if let Some(parent) = out_p.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
            }
        }
        fs::write(out_p, format!("{wrapped}\n").as_bytes())
            .map_err(|e| format!("failed to write {}: {e}", out_p.display()))?;
    }

    let weights = ModeAWeights::from_spec(&decoded_bin.spec)?;

    if let Some(ref rust_p) = emit_rust_path {
        emit_rust_u14_module(
            rust_p,
            &decoded_u14.spec,
            &wrapped,
            &decoded_u14.sha256_hex,
            decoded_u14.u14_chars,
            decoded_u14.raw_binary_bytes,
            decoded_u14.compressed_bytes,
            decoded_u14.unique_strings,
            &weights,
        )?;
    }

    let report = build_inspect_report(decoded_bin)?;
    println!("=== Shion Brain Pack Compiled Successfully (SHU1 Binary + SHION1 U14) ===");
    println!(
        "pack_id={} v{} signed={} sha256={}",
        report.pack_id, report.pack_version, report.signed, report.sha256_hex
    );
    println!(
        "contents: {} homophone + {} translit + {} wordlists ({} entries) + {} kv_tables (unique_strings={})",
        report.homophone_rule_count,
        report.translit_rule_count,
        report.wordlist_count,
        report.wordlist_entry_count,
        report.kv_table_count,
        report.unique_strings
    );
    println!(
        "size: json={} B -> raw_bin={} B -> deflate={} B -> bin_envelope={} B | u14={} chars ({} B UTF-8 / {} B UTF-16)",
        json_text.len(),
        report.raw_binary_bytes,
        report.compressed_bytes,
        report.envelope_bytes,
        report.u14_chars,
        report.u14_utf8_bytes,
        report.u14_utf16_bytes
    );
    println!(
        "mode-A weights ({} heads, 104w=52c): `{}` | homophone_ribbon={} chars",
        report.mode_a_heads_count,
        report.all_weights_u14,
        report.homophone_weights_ribbon_chars
    );
    if verify_roundtrip {
        println!("round-trip check: PASS (100% lossless exact spec match for BOTH .bin and .u14)");
    }
    if output_bin_path.is_none() && output_path.is_none() && emit_rust_path.is_none() {
        println!("\n{wrapped}");
    }
    Ok(())
}

fn cmd_unpack(args: &[String]) -> Result<(), String> {
    let mut input_arg: Option<String> = None;
    let mut output_path: Option<PathBuf> = None;
    let mut hmac_key: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--input" => {
                i += 1;
                input_arg = Some(args.get(i).ok_or("--input requires a pack path or SHION1 string")?.clone());
            }
            "--output" => {
                i += 1;
                output_path = Some(PathBuf::from(args.get(i).ok_or("--output requires a JSON path")?));
            }
            "--hmac-key" => {
                i += 1;
                hmac_key = Some(args.get(i).ok_or("--hmac-key requires a secret")?.clone());
            }
            other => return Err(format!("unknown flag for unpack: {other}")),
        }
        i += 1;
    }

    let input_arg = input_arg.ok_or("unpack requires --input <pack.bin|pack.u14>")?;
    let output_path = output_path.ok_or("unpack requires --output <shion_brain.json>")?;
    let pack_bytes = load_pack_bytes_arg(&input_arg)?;
    let decoded = decode_pack_auto_verified(&pack_bytes, hmac_key.as_deref().map(str::as_bytes))?;
    let json = serde_json::to_string_pretty(&decoded.spec)
        .map_err(|e| format!("failed to serialize JSON: {e}"))?;
    fs::write(&output_path, format!("{json}\n").as_bytes())
        .map_err(|e| format!("failed to write {}: {e}", output_path.display()))?;
    println!(
        "Unpacked [{}] {} v{} (sha256={}) -> {} ({} homophone, {} translit, {} wordlists, {} named weight heads)",
        decoded.format.as_str(),
        decoded.spec.pack_id,
        decoded.spec.pack_version,
        decoded.sha256_hex,
        output_path.display(),
        decoded.spec.homophone_rules.len(),
        decoded.spec.translit_rules.len(),
        decoded.spec.wordlists.len(),
        decoded.spec.weights.len()
    );
    Ok(())
}

fn cmd_inspect(args: &[String]) -> Result<(), String> {
    let mut pack_arg: Option<String> = None;
    let mut hmac_key: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pack" => {
                i += 1;
                pack_arg = Some(args.get(i).ok_or("--pack requires a path or SHION1 string")?.clone());
            }
            "--hmac-key" => {
                i += 1;
                hmac_key = Some(args.get(i).ok_or("--hmac-key requires a secret")?.clone());
            }
            other if pack_arg.is_none() && !other.starts_with("--") => {
                pack_arg = Some(other.to_string());
            }
            other => return Err(format!("unknown flag for inspect: {other}")),
        }
        i += 1;
    }

    let pack_arg = pack_arg.ok_or("inspect requires --pack <pack.bin|pack.u14|SHION1-string>")?;
    let pack_bytes = load_pack_bytes_arg(&pack_arg)?;
    let decoded = decode_pack_auto_verified(&pack_bytes, hmac_key.as_deref().map(str::as_bytes))?;
    let report = build_inspect_report(decoded)?;
    let pretty = serde_json::to_string_pretty(&report)
        .map_err(|e| format!("failed to format report: {e}"))?;
    println!("{pretty}");
    Ok(())
}

fn eval_scenarios_totals(data_path: &Path) -> Result<(ScenarioBucket, Vec<u64>), String> {
    let cases: Vec<ScenarioCase> = read_jsonl(data_path)?;
    let mut total = ScenarioBucket::default();
    let mut lat_us = Vec::new();
    for c in &cases {
        if c.frames.is_empty() {
            return Err(format!("case {} has no frames", c.id));
        }
        total.cases += 1;
        let style = parse_punct_style(&c.punctuation_style);
        let mut frame_outputs = Vec::with_capacity(c.frames.len());
        let mut all_ok = true;
        let mut last_escalated = false;

        for (j, fr) in c.frames.iter().enumerate() {
            let is_final = j + 1 == c.frames.len();
            let input = CorrectionInput {
                raw: &fr.raw,
                is_final,
                app_context: c.app_context.as_deref(),
                user_hotwords: &c.hotwords,
                memory: None,
                enable_itn: c.enable_itn,
                enable_thousands_sep: c.enable_thousands_sep,
                enable_24h_time: c.enable_24h_time,
                enable_spoken_punct: c.enable_spoken_punct,
                enable_structured_list: c.enable_structured_list,
                punctuation_style: style,
                allow_chained_repairs: c.allow_chained_repairs,
                allow_decimal_repairs: c.allow_decimal_repairs,
            };
            let t0 = Instant::now();
            let outcome = CorrectionEngine::run(&input);
            lat_us.push(t0.elapsed().as_micros() as u64);
            total.total_frames += 1;
            if outcome.fact_guard_revoked {
                total.revoked_frames += 1;
            }
            if is_final {
                last_escalated = outcome.needs_llm_escalation;
            }
            let alts = if is_final { &c.accept_alts[..] } else { &[] };
            if matches_want(&outcome.text, &fr.want, alts) {
                total.correct_frames += 1;
            } else {
                all_ok = false;
            }
            let expect_def = fr.expect_defer.unwrap_or(c.expect_defer);
            if expect_def {
                total.defer_total += 1;
                if outcome.deferred && outcome.text == fr.raw {
                    total.defer_pass += 1;
                }
            }
            frame_outputs.push(outcome.text);
        }

        let last_fr = c.frames.last().unwrap();
        let last_pred = frame_outputs.last().unwrap();
        let final_ok = matches_want(last_pred, &last_fr.want, &c.accept_alts);
        if final_ok {
            total.final_exact += 1;
        }
        if all_ok {
            total.all_frames += 1;
        }
        if !c.is_negative_keep && !c.expect_defer && last_fr.raw != last_fr.want {
            total.pos_total += 1;
            if final_ok {
                total.pos_exact += 1;
            }
            if final_ok || last_escalated {
                total.pos_or_esc += 1;
            }
        }
        if c.is_negative_keep {
            total.neg_total += 1;
            if *last_pred != last_fr.raw {
                total.neg_harmed += 1;
            }
        }
        if !c.keep.is_empty() {
            total.keep_total += 1;
            if c.keep.iter().any(|k| !last_pred.contains(k.as_str())) {
                total.keep_lost += 1;
            }
        }
    }
    Ok((total, lat_us))
}

fn cmd_verify_pack(args: &[String]) -> Result<(), String> {
    let mut pack_arg: Option<String> = None;
    let mut replace_mode = false;
    let mut scenarios_path = resolve_repo_path(DEFAULT_DEV_SCENARIOS_PATH);
    let mut repair_lab_dir: Option<PathBuf> = None;
    let mut hmac_key: Option<String> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--pack" => {
                i += 1;
                pack_arg = Some(args.get(i).ok_or("--pack requires a path or SHION1 string")?.clone());
            }
            "--mode" => {
                i += 1;
                let mode = args.get(i).ok_or("--mode requires overlay or replace")?;
                replace_mode = match mode.as_str() {
                    "overlay" => false,
                    "replace" => true,
                    other => return Err(format!("invalid --mode '{other}' (expected overlay or replace)")),
                };
            }
            "--scenarios" => {
                i += 1;
                scenarios_path = resolve_repo_path(args.get(i).ok_or("--scenarios requires a path")?);
            }
            "--repair-lab-dir" => {
                i += 1;
                repair_lab_dir = Some(resolve_repo_path(args.get(i).ok_or("--repair-lab-dir requires a path")?));
            }
            "--hmac-key" => {
                i += 1;
                hmac_key = Some(args.get(i).ok_or("--hmac-key requires a secret")?.clone());
            }
            other => return Err(format!("unknown flag for verify-pack: {other}")),
        }
        i += 1;
    }

    let pack_arg = pack_arg.ok_or("verify-pack requires --pack <pack.bin|pack.u14|SHION1-string>")?;
    let pack_bytes = load_pack_bytes_arg(&pack_arg)?;
    let decoded = decode_pack_auto_verified(&pack_bytes, hmac_key.as_deref().map(str::as_bytes))?;

    println!(
        "=== Shion Brain Zero-Regression Gate [{}]: {} v{} (mode={}, sha256={}) ===",
        decoded.format.as_str(),
        decoded.spec.pack_id,
        decoded.spec.pack_version,
        if replace_mode { "replace" } else { "overlay" },
        &decoded.sha256_hex[..16]
    );

    if !scenarios_path.exists() {
        return Err(format!("scenarios dataset not found: {}", scenarios_path.display()));
    }

    // 1. Baseline built-in evaluation
    set_eval_pack_override(None);
    let (base, mut base_lat) = eval_scenarios_totals(&scenarios_path)?;
    let base_p50 = percentile_u64(&mut base_lat, 0.50);

    // 2. Candidate pack hot-loaded evaluation
    let st = set_eval_pack_override(Some((decoded.spec.clone(), replace_mode)));
    let (cand, mut cand_lat) = eval_scenarios_totals(&scenarios_path)?;
    let cand_p50 = percentile_u64(&mut cand_lat, 0.50);

    println!(
        "Loaded unified brain: {} homophone + {} translit + {} wordlists ({} entries) | Mode-A(104w=52c)=`{}`",
        st.homophone_rule_count,
        st.translit_rule_count,
        st.wordlist_count,
        st.wordlist_entry_count,
        st.all_weights_u14
    );
    println!(
        "Baseline : exact={}/{} | negHarm={}/{} | keepLost={}/{} | revoked={} | P50={}us",
        base.final_exact, base.cases, base.neg_harmed, base.neg_total, base.keep_lost, base.keep_total, base.revoked_frames, base_p50
    );
    println!(
        "Candidate: exact={}/{} | negHarm={}/{} | keepLost={}/{} | revoked={} | P50={}us",
        cand.final_exact, cand.cases, cand.neg_harmed, cand.neg_total, cand.keep_lost, cand.keep_total, cand.revoked_frames, cand_p50
    );

    let mut gate_errors: Vec<String> = Vec::new();
    if cand.neg_harmed > base.neg_harmed {
        gate_errors.push(format!(
            "neg_keep_harm regressed: {} -> {}",
            base.neg_harmed, cand.neg_harmed
        ));
    }
    if cand.keep_lost > base.keep_lost {
        gate_errors.push(format!(
            "keep_lost regressed: {} -> {}",
            base.keep_lost, cand.keep_lost
        ));
    }
    if cand.revoked_frames > 0 {
        gate_errors.push(format!("fact_guard_revoked non-zero: {}", cand.revoked_frames));
    }
    if cand.final_exact < base.final_exact {
        gate_errors.push(format!(
            "final_exact regressed: {}/{} -> {}/{}",
            base.final_exact, base.cases, cand.final_exact, cand.cases
        ));
    }

    if let Some(rl_dir) = repair_lab_dir {
        if rl_dir.exists() {
            println!("Running RepairLab strict-round1 with candidate pack hot-loaded...");
            cmd_repair_lab(&[
                "--strict-round1".to_string(),
                "--repair-lab-dir".to_string(),
                rl_dir.to_string_lossy().to_string(),
            ])?;
        }
    }

    // Restore built-in state.
    set_eval_pack_override(None);

    if !gate_errors.is_empty() {
        return Err(format!(
            "VERIFY-PACK GATE FAILED:\n  - {}",
            gate_errors.join("\n  - ")
        ));
    }
    println!("VERIFY-PACK GATE: PASS (zero regression, safe for deployment)");
    Ok(())
}

// ---------------------------------------------------------------------------
// Subcommand 8: parity-snapshot (Freeze & Compare U14 vs Binary Equivalence)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ParityFrameRecord {
    suite: String,
    case_id: String,
    frame_idx: usize,
    is_final: bool,
    memory_on: bool,
    raw: String,
    text: String,
    edits: Vec<AppliedEdit>,
    deferred: bool,
    fact_guard_revoked: bool,
    needs_llm_escalation: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ParitySnapshot {
    pack_id: String,
    pack_version: u16,
    active_sha256_hex: String,
    all_weights_u14: String,
    weights_104: BTreeMap<String, Vec<f32>>,
    homophone_rule_count: usize,
    translit_rule_count: usize,
    wordlist_count: usize,
    wordlist_entry_count: usize,
    kv_table_count: usize,
    decode_median_us: u64,
    build_brain_median_us: u64,
    frames: Vec<ParityFrameRecord>,
}

fn frozen_personal_memory_snapshot() -> PersonalMemoryStore {
    PersonalMemoryStore {
        schema_version: 1,
        active_focus_project: Some("ShionType".to_string()),
        correction_rules: vec![
            LearnedCorrectionRule {
                id: "rule-active-1".to_string(),
                wrong: "星海".to_string(),
                right: "星瀚".to_string(),
                occurrences: 4,
                confidence: 0.95,
                status: MemoryItemStatus::Active,
                source: "user_edit".to_string(),
                app_context_hint: None,
                updated_at: "2026-12-29T00:00:00Z".to_string(),
                captured_date: Some("2026-12-29".to_string()),
                auto_approve_eligible: true,
                auto_approved: true,
            },
            LearnedCorrectionRule {
                id: "rule-dismissed-undo".to_string(),
                wrong: "排版".to_string(),
                right: "拍板".to_string(),
                occurrences: 2,
                confidence: 0.5,
                status: MemoryItemStatus::Dismissed,
                source: "user_undo".to_string(),
                app_context_hint: None,
                updated_at: "2026-12-29T00:00:00Z".to_string(),
                captured_date: Some("2026-12-29".to_string()),
                auto_approve_eligible: false,
                auto_approved: false,
            },
        ],
        discovered_terms: vec![DiscoveredTerm {
            id: "term-1".to_string(),
            term: "ShionBrain".to_string(),
            category: "tech".to_string(),
            frequency: 7,
            days_seen: vec!["2026-12-28".to_string(), "2026-12-29".to_string()],
            confidence: 0.92,
            status: MemoryItemStatus::Active,
            updated_at: "2026-12-29T00:00:00Z".to_string(),
        }],
        app_profiles: Vec::new(),
        project_memories: vec![ProjectMemory {
            id: "proj-shion".to_string(),
            name: "ShionType".to_string(),
            aliases: vec!["小紫".to_string()],
            glossary: vec!["Qwen3-ASR".to_string(), "Mode-A".to_string()],
            recent_context: "本地语音纠偏引擎".to_string(),
            active_dates: vec!["2026-12-29".to_string()],
            enabled: true,
            updated_at: "2026-12-29T00:00:00Z".to_string(),
        }],
        style_profile: Default::default(),
    }
}

fn collect_weights_104(w: &ModeAWeights) -> BTreeMap<String, Vec<f32>> {
    let mut m = BTreeMap::new();
    m.insert("lexicon_scoring".to_string(), w.lexicon_scoring.to_array().to_vec());
    m.insert("ranhou_drop".to_string(), w.ranhou_drop.to_vec());
    m.insert("yige_drop".to_string(), w.yige_drop.to_vec());
    m.insert("period_join".to_string(), w.period_join.to_vec());
    m.insert("period_comma".to_string(), w.period_comma.to_vec());
    m.insert("budui_eval".to_string(), w.budui_eval.to_vec());
    m.insert("discourse_filler".to_string(), w.discourse_filler.to_vec());
    m
}

fn cmd_parity_snapshot(args: &[String]) -> Result<(), String> {
    let mut out_path: Option<PathBuf> = None;
    let mut compare_path: Option<PathBuf> = None;
    let mut pack_arg: Option<String> = None;
    let mut scenarios_path = resolve_repo_path(DEFAULT_DEV_SCENARIOS_PATH);
    let mut repair_lab_dir = resolve_repo_path(DEFAULT_REPAIR_LAB_DIR);

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                i += 1;
                out_path = Some(PathBuf::from(args.get(i).ok_or("--out requires a path")?));
            }
            "--compare" => {
                i += 1;
                compare_path = Some(PathBuf::from(args.get(i).ok_or("--compare requires a path")?));
            }
            "--pack" => {
                i += 1;
                pack_arg = Some(args.get(i).ok_or("--pack requires a pack path or SHION1 string")?.clone());
            }
            "--scenarios" => {
                i += 1;
                scenarios_path = resolve_repo_path(args.get(i).ok_or("--scenarios requires a path")?);
            }
            "--repair-lab-dir" => {
                i += 1;
                repair_lab_dir = resolve_repo_path(args.get(i).ok_or("--repair-lab-dir requires a path")?);
            }
            other => return Err(format!("unknown flag for parity-snapshot: {other}")),
        }
        i += 1;
    }

    let mut decode_samples = Vec::with_capacity(50);
    let active_spec = if let Some(ref arg) = pack_arg {
        let pack_bytes = load_pack_bytes_arg(arg)?;
        let mut last_spec = None;
        for _ in 0..50 {
            let t0 = Instant::now();
            let decoded = decode_pack_auto_verified(&pack_bytes, None)?;
            decode_samples.push(t0.elapsed().as_micros() as u64);
            last_spec = Some(decoded.spec);
        }
        let spec = last_spec.unwrap();
        set_eval_pack_override(Some((spec.clone(), true)));
        spec
    } else {
        set_eval_pack_override(None);
        let spec = builtin_brain_spec().clone();
        // Measure fresh cold-decode latency on the embedded `OUT_DIR/shion_brain.bin`.
        for _ in 0..50 {
            let t0 = Instant::now();
            let _ = decode_pack_bin(SHION_BRAIN_BIN)?;
            decode_samples.push(t0.elapsed().as_micros() as u64);
        }
        spec
    };

    let mut build_samples = Vec::with_capacity(30);
    for _ in 0..30 {
        let t0 = Instant::now();
        let _ = ShionBrain::from_specs(&active_spec, None, false, None);
        build_samples.push(t0.elapsed().as_micros() as u64);
    }

    let decode_median_us = percentile_u64(&mut decode_samples, 0.50);
    let build_brain_median_us = percentile_u64(&mut build_samples, 0.50);
    let brain = shion_type_lib::correction::brain::active_brain();
    let st = &brain.status;

    let mut frames: Vec<ParityFrameRecord> = Vec::new();

    // 1. All 156 dev_16scenarios cases (streaming + final)
    let dev_cases: Vec<ScenarioCase> = read_jsonl(&scenarios_path)?;
    for c in &dev_cases {
        let style = parse_punct_style(&c.punctuation_style);
        for (j, fr) in c.frames.iter().enumerate() {
            let is_final = j + 1 == c.frames.len();
            let input = CorrectionInput {
                raw: &fr.raw,
                is_final,
                app_context: c.app_context.as_deref(),
                user_hotwords: &c.hotwords,
                memory: None,
                enable_itn: c.enable_itn,
                enable_thousands_sep: c.enable_thousands_sep,
                enable_24h_time: c.enable_24h_time,
                enable_spoken_punct: c.enable_spoken_punct,
                enable_structured_list: c.enable_structured_list,
                punctuation_style: style,
                allow_chained_repairs: c.allow_chained_repairs,
                allow_decimal_repairs: c.allow_decimal_repairs,
            };
            let out = CorrectionEngine::run(&input);
            frames.push(ParityFrameRecord {
                suite: "dev_16scenarios".to_string(),
                case_id: c.id.clone(),
                frame_idx: j,
                is_final,
                memory_on: false,
                raw: fr.raw.clone(),
                text: out.text,
                edits: out.edits,
                deferred: out.deferred,
                fact_guard_revoked: out.fact_guard_revoked,
                needs_llm_escalation: out.needs_llm_escalation,
            });
        }
    }

    // 2. RepairLab demo + probe (strict-round1, streaming + final)
    for (suite_name, rel) in [("repair_lab_demo", "data/demo.jsonl"), ("repair_lab_probe", "data/probe.jsonl")] {
        let path = repair_lab_dir.join(rel);
        if path.exists() {
            let rl_cases: Vec<RepairLabCase> = read_jsonl(&path)?;
            for c in &rl_cases {
                for (j, fr) in c.frames.iter().enumerate() {
                    let is_final = j + 1 == c.frames.len();
                    let input = CorrectionInput::for_repair_lab(&fr.raw, is_final, true);
                    let out = CorrectionEngine::run(&input);
                    frames.push(ParityFrameRecord {
                        suite: suite_name.to_string(),
                        case_id: c.id.clone(),
                        frame_idx: j,
                        is_final,
                        memory_on: false,
                        raw: fr.raw.clone(),
                        text: out.text,
                        edits: out.edits,
                        deferred: out.deferred,
                        fact_guard_revoked: out.fact_guard_revoked,
                        needs_llm_escalation: out.needs_llm_escalation,
                    });
                }
            }
        }
    }

    // 3. Dictation streaming + final with PersonalMemory OFF vs ON
    let mem_snapshot = frozen_personal_memory_snapshot();
    let hotwords = vec!["Kimi Code".to_string(), "千问=千问大模型".to_string()];
    let dictation_cases: &[(&str, Option<&str>, &[&str])] = &[
        ("mem_learned_rule", Some("VSCode"), &["我们今天把星海的", "我们今天把星海的代码发布上线。"]),
        ("mem_dismissed_undo", Some("钉钉"), &["明天上午需要重新排版", "明天上午需要重新排版，先安排早班。"]),
        ("mem_project_glossary", Some("VSCode"), &["小紫这边准备接千问", "小紫这边准备接千问，或者像Chemical这类工具。"]),
        ("mem_ranhou_keep_chrono", None, &["先拣货，然后", "先拣货，然后打包。"]),
        ("mem_ranhou_drop_stacked", None, &["然后并且把数据", "然后并且把数据核对一遍。"]),
        ("mem_yige_drop_vs_keep", None, &["做到接近1.7B的一个整理模型", "这是最好的一个版本，做到接近1.7B的一个整理模型。"]),
        ("mem_budui_defer_vs_repair", None, &["明天安排150人处理800件，不对", "明天安排150人处理800件，不对，改成200人。"]),
        ("mem_budui_evaluative", None, &["这个数不对", "这个数不对，需要再核对。"]),
        ("mem_discourse_filler", None, &["我觉得，呃，", "我觉得，呃，这个方案不错，但他说的不就是这件事吗。"]),
        ("mem_spoken_punct_and_itn", None, &["一加一等于几问号", "三十七加六十四等于一百零一问号"]),
    ];

    for (memory_on, mem_opt) in [(false, None), (true, Some(&mem_snapshot))] {
        let suite = if memory_on { "dictation_memory_on" } else { "dictation_memory_off" };
        for (cid, ctx, raw_frames) in dictation_cases {
            for (j, raw) in raw_frames.iter().enumerate() {
                let is_final = j + 1 == raw_frames.len();
                let hw: &[String] = if memory_on { &hotwords } else { &[] };
                let input = CorrectionInput::for_dictation(raw, is_final, *ctx, hw, mem_opt);
                let out = CorrectionEngine::run(&input);
                frames.push(ParityFrameRecord {
                    suite: suite.to_string(),
                    case_id: (*cid).to_string(),
                    frame_idx: j,
                    is_final,
                    memory_on,
                    raw: (*raw).to_string(),
                    text: out.text,
                    edits: out.edits,
                    deferred: out.deferred,
                    fact_guard_revoked: out.fact_guard_revoked,
                    needs_llm_escalation: out.needs_llm_escalation,
                });
            }
        }
    }

    let snapshot = ParitySnapshot {
        pack_id: st.active_pack_id.clone(),
        pack_version: st.base_version,
        active_sha256_hex: st.active_sha256_hex.clone(),
        all_weights_u14: st.all_weights_u14.clone(),
        weights_104: collect_weights_104(&brain.weights),
        homophone_rule_count: st.homophone_rule_count,
        translit_rule_count: st.translit_rule_count,
        wordlist_count: st.wordlist_count,
        wordlist_entry_count: st.wordlist_entry_count,
        kv_table_count: st.kv_table_count,
        decode_median_us,
        build_brain_median_us,
        frames,
    };

    set_eval_pack_override(None);

    if let Some(ref p) = out_path {
        if let Some(parent) = p.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
            }
        }
        let json = serde_json::to_string_pretty(&snapshot)
            .map_err(|e| format!("serialize snapshot error: {e}"))?;
        fs::write(p, format!("{json}\n").as_bytes())
            .map_err(|e| format!("failed to write {}: {e}", p.display()))?;
        println!(
            "Saved parity snapshot: {} frames | sha256={} | decode_p50={}us | build_p50={}us -> {}",
            snapshot.frames.len(),
            &snapshot.active_sha256_hex[..16],
            snapshot.decode_median_us,
            snapshot.build_brain_median_us,
            p.display()
        );
    }

    if let Some(ref cmp_p) = compare_path {
        let base_txt = fs::read_to_string(cmp_p)
            .map_err(|e| format!("failed to read baseline {}: {e}", cmp_p.display()))?;
        let base: ParitySnapshot = serde_json::from_str(&base_txt)
            .map_err(|e| format!("failed to parse baseline {}: {e}", cmp_p.display()))?;

        let mut diffs = Vec::new();
        if base.active_sha256_hex != snapshot.active_sha256_hex {
            diffs.push(format!(
                "sha256 mismatch: baseline={} vs current={}",
                base.active_sha256_hex, snapshot.active_sha256_hex
            ));
        }
        if base.all_weights_u14 != snapshot.all_weights_u14 {
            diffs.push(format!(
                "all_weights_u14 mismatch: baseline={} vs current={}",
                base.all_weights_u14, snapshot.all_weights_u14
            ));
        }
        if base.weights_104 != snapshot.weights_104 {
            diffs.push("weights_104 float values differ".to_string());
        }
        if base.homophone_rule_count != snapshot.homophone_rule_count
            || base.translit_rule_count != snapshot.translit_rule_count
            || base.wordlist_count != snapshot.wordlist_count
            || base.wordlist_entry_count != snapshot.wordlist_entry_count
            || base.kv_table_count != snapshot.kv_table_count
        {
            diffs.push("rule/wordlist/kv counts differ".to_string());
        }
        if base.frames.len() != snapshot.frames.len() {
            diffs.push(format!(
                "frame count mismatch: baseline={} vs current={}",
                base.frames.len(),
                snapshot.frames.len()
            ));
        } else {
            for (b, c) in base.frames.iter().zip(snapshot.frames.iter()) {
                if b != c {
                    diffs.push(format!(
                        "[{}:{}#{} mem={}] text: {:?} -> {:?} | edits: {} -> {} | defer: {} -> {} | revoke: {} -> {}",
                        b.suite,
                        b.case_id,
                        b.frame_idx,
                        b.memory_on,
                        b.text,
                        c.text,
                        b.edits.len(),
                        c.edits.len(),
                        b.deferred,
                        c.deferred,
                        b.fact_guard_revoked,
                        c.fact_guard_revoked
                    ));
                }
            }
        }

        println!(
            "Parity Timing: baseline(decode={}us, build={}us) vs current(decode={}us, build={}us)",
            base.decode_median_us,
            base.build_brain_median_us,
            snapshot.decode_median_us,
            snapshot.build_brain_median_us
        );
        if !diffs.is_empty() {
            for d in diffs.iter().take(20) {
                eprintln!("  DIFF: {d}");
            }
            return Err(format!(
                "PARITY CHECK FAILED: {} differences across {} frames",
                diffs.len(),
                snapshot.frames.len()
            ));
        }
        println!(
            "PARITY CHECK: PASS (0 differences across {} frames, 104/104 weights, all rules/wordlists/memory/streaming/final identical)",
            snapshot.frames.len()
        );
    }

    Ok(())
}

