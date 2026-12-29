//! Unified ShionType Correction Brain Runtime (`SHU1` v3 compressed binary + `SHION1:` U14 compat).
//!
//! - **Source of Truth (Git / Review)**: `src-tauri/assets/shion_brain.json` with readable named
//!   feature weights, rules, wordlists, and key-value tables.
//! - **Build Artifact**: `OUT_DIR/shion_brain.bin`, compiled and round-trip verified automatically
//!   by `src-tauri/build.rs` whenever `assets/shion_brain.json` changes.
//! - **Runtime Store**: Embedded via `include_bytes!`, checksum-verified, decompressed, and
//!   pre-indexed ONCE on first use into typed fields on [`ShionBrain`] behind
//!   `RwLock<Arc<ShionBrain>>`, guaranteeing zero per-utterance decode cost and zero `HashMap`
//!   lookups in hot loops.
//! - **U14 Compatibility**: Full `SHION1:` export/import and legacy `personal.u14` / v1 / v2
//!   compatibility is preserved via [`crate::correction::brain_codec`].

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use serde::{Deserialize, Serialize};

pub use crate::correction::brain_codec::*;

/// Compressed `SHU1` v3 binary brain compiled by `build.rs` from `src-tauri/assets/shion_brain.json`.
/// Verified (magic, version, length, SHA-256), decompressed, and cached once on first use.
pub static SHION_BRAIN_BIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shion_brain.bin"));

const HL_PACKS_DIR_NAME: &str = "hl_packs";
const BRAIN_OVERRIDE_BIN_FILENAME: &str = "shion_brain_override.bin";
const BRAIN_OVERRIDE_FILENAME: &str = "shion_brain_override.u14";
const LEGACY_BUILTIN_OVERRIDE_FILENAME: &str = "builtin_override.u14";
const PERSONAL_PACK_BIN_FILENAME: &str = "personal.bin";
const PERSONAL_PACK_FILENAME: &str = "personal.u14";


#[inline(always)]
fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

#[inline(always)]
fn b2f(v: bool) -> f32 {
    if v {
        1.0
    } else {
        0.0
    }
}

// ---------------------------------------------------------------------------
// Mode-A Feature Extractors (1-to-1 parity with `scripts/hl_train_shion_brain.py`)
// ---------------------------------------------------------------------------

pub fn has_directional_chrono_seq(sent: &str, ls: usize, le: usize) -> bool {
    let before = &sent[..ls];
    let after = &sent[le..];
    if ["先", "首先", "第一步", "第二步", "接着"]
        .iter()
        .any(|m| before.contains(m))
    {
        return true;
    }
    if ["第二步", "接着", "最后"]
        .iter()
        .any(|m| after.contains(m))
    {
        return true;
    }
    false
}

pub fn is_stacked_conj_after_ranhou(after_trim: &str) -> bool {
    const STACKED_CONJ_HEADS: &[&str] = &[
        "并且", "而且", "但是", "不过", "所以", "或者", "因为", "因此", "另外", "此外",
        "这个并且", "这个而且",
    ];
    STACKED_CONJ_HEADS.iter().any(|c| after_trim.starts_with(c))
}

pub fn is_temporal_or_particle_before_ranhou(before: &str) -> bool {
    const TEMPORAL_TAILS: &[&str] = &["之后，", "以后，", "的时候，", "的话，", "嘛，", "吧，"];
    TEMPORAL_TAILS.iter().any(|p| before.ends_with(p))
}

pub fn extract_ranhou_features(
    sent: &str,
    ls: usize,
    le: usize,
    unlocked_count: usize,
    has_chrono_seq: bool,
) -> [f32; HEAD_DIM] {
    const OPINION_OR_PURPOSE_HEADS: &[&str] = &[
        "我觉得", "我认为", "我发现", "我需要", "我想", "这个", "来表达",
    ];
    const ACTION_TAIL_HEADS: &[&str] = &["都可以", "可以", "修正", "写出", "做到", "用模型", "帮我"];

    let before = &sent[..ls];
    let after = &sent[le..];
    let after_trim = after.trim_start_matches(['，', ',', '、', ' ']);

    let high_density = unlocked_count >= 2;
    let very_high_density = unlocked_count >= 3;
    let stacked_conj = is_stacked_conj_after_ranhou(after_trim);
    let after_temporal = is_temporal_or_particle_before_ranhou(before);
    let at_sent_start = before.trim().is_empty();
    let has_comma_before = before.ends_with(['，', ',']);
    let has_comma_after = after.starts_with(['，', ',']);
    let after_opinion = OPINION_OR_PURPOSE_HEADS
        .iter()
        .any(|p| after_trim.starts_with(p));
    let after_purpose = after_trim.starts_with("来表达");
    let after_digit = after_trim.chars().next().is_some_and(|c| c.is_ascii_digit());
    let after_action = ACTION_TAIL_HEADS.iter().any(|p| after_trim.starts_with(p));
    let idiomatic_protect = after.starts_with('再')
        || after.starts_with('呢')
        || sent.contains("没有然后")
        || sent.contains("没然后");
    let single_mid = unlocked_count == 1 && !at_sent_start;

    [
        1.0,
        b2f(has_chrono_seq),
        b2f(high_density),
        b2f(very_high_density),
        b2f(stacked_conj),
        b2f(after_temporal),
        b2f(at_sent_start),
        b2f(has_comma_before),
        b2f(has_comma_after),
        b2f(after_purpose),
        b2f(after_digit),
        b2f(after_action),
        b2f(idiomatic_protect),
        b2f(single_mid),
        b2f(high_density && !has_chrono_seq),
        b2f(at_sent_start && has_comma_after && after_opinion),
    ]
}

fn is_possessive_pronoun_before_de(before: &str) -> bool {
    ["我", "你", "他", "她", "咱们", "我们", "你们", "他们", "她们"]
        .iter()
        .any(|p| {
            before.ends_with(p)
                && before[..before.len() - p.len()]
                    .chars()
                    .next_back()
                    .map(|c| !is_cjk_char(c))
                    .unwrap_or(true)
        })
}

pub fn extract_yige_features(sent: &str, before: &str, after: &str) -> [f32; HEAD_DIM] {
    const PARTITIVE_PREFIXES: &[&str] = &[
        "其中", "唯一", "最后", "最大", "最小", "最好", "最差", "最强", "最重要", "最关键",
        "剩下", "余下", "另外", "另一", "每个", "每", "哪", "任意", "任何", "某", "第一",
        "第二", "第三", "唯独", "仅剩", "仅存", "仅有", "总共", "一共", "只有一个", "只剩",
        "还有一个", "买", "拿", "送", "挑", "选", "借", "留", "剩", "多", "少",
    ];
    const CONCRETE_NOUNS: &[&str] = &[
        "人", "朋友", "同事", "同学", "客户", "老师", "学生", "工程师", "成员", "代表",
        "领导", "老板", "医生", "司机", "小孩", "孩子", "苹果", "杯子", "房间", "箱子",
        "包", "手机", "电脑", "耳机", "椅子", "桌子", "车", "店", "地方", "城市", "国家",
        "例子", "案例", "故事", "笑话", "愿望", "秘密", "缺点", "优点", "习惯", "爱好",
        "条件", "前提", "原因", "理由", "借口", "机会", "选择", "决定",
    ];
    const ABSTRACT_HEADS: &[&str] = &[
        "产品", "协作", "延伸", "整理", "场景", "转换", "范围", "功能", "模型", "方案",
        "优化", "方式", "形式", "过程", "机制", "方向", "趋势", "设计", "架构", "模块",
        "系统", "工具", "接口", "体验", "效果", "表现", "能力", "特点", "优势", "差异",
        "逻辑", "思路", "想法", "建议", "话题", "内容", "结果", "状态", "阶段", "版本",
        "流程", "细节", "指标", "目标", "规则", "策略", "原则", "方法", "技巧", "说话",
        "纠偏", "纠错", "识别", "输出", "输入", "处理", "支持", "实现", "演示", "测试",
        "问题", "扩展", "升级", "对比", "评估", "分析", "总结", "汇报", "说明", "解释",
        "反馈", "交互", "排版", "格式", "规范", "保护", "边界", "限制", "现象", "变化",
        "提升", "改进", "合并", "拆分", "匹配", "调度", "部署", "发布", "大小", "压缩",
        "纠正",
    ];
    const MODEL_OR_LATIN_TAILS: &[&str] = &["B", "b", "Agent", "AI", "LLM", "Code"];
    const DOMAIN_MODIFIER_TAILS: &[&str] = &[
        "以外", "测试", "转换", "形式", "通用", "本地", "纯代码", "目前", "这类", "那种",
    ];

    let after_first = after.chars().next();
    let after_has_2plus = after_first.is_some_and(|c| is_cjk_char(c) || c.is_ascii_alphanumeric())
        && after.chars().take(2).count() >= 2;
    let before_empty = before.trim().is_empty();
    let partitive = PARTITIVE_PREFIXES.iter().any(|p| before.ends_with(p));
    let concrete = CONCRETE_NOUNS.iter().any(|n| after.starts_with(n));
    let possessive = is_possessive_pronoun_before_de(before);
    let abstract_head = ABSTRACT_HEADS.iter().any(|h| after.starts_with(h));
    let model_or_latin = MODEL_OR_LATIN_TAILS.iter().any(|t| before.ends_with(t));
    let domain_mod = DOMAIN_MODIFIER_TAILS.iter().any(|t| before.ends_with(t));
    let it_pronoun = before.ends_with('它');
    let multi_yige = sent.matches("一个").count() >= 2;
    let after_punct_or_part = after_first.map_or(true, |c| {
        matches!(
            c,
            '，' | '。' | '！' | '？' | '!' | '?' | ',' | '；' | ';' | '：' | ':' | '的' | '了'
                | '啊' | '吧' | '嘛' | '字'
        )
    });
    let before_neg_q = ["不是", "没有", "哪", "没"].iter().any(|t| before.ends_with(t));
    let before_dig_num = before
        .chars()
        .next_back()
        .is_some_and(|c| c.is_ascii_digit() || matches!(c, '第' | '几' | '每'));

    [
        1.0,
        b2f(after_has_2plus),
        b2f(before_empty),
        b2f(partitive),
        b2f(concrete),
        b2f(possessive),
        b2f(abstract_head),
        b2f(model_or_latin),
        b2f(domain_mod),
        b2f(it_pronoun),
        b2f(multi_yige),
        b2f(possessive && abstract_head),
        b2f(after_punct_or_part),
        b2f(before_neg_q),
        b2f(before_dig_num),
        b2f(possessive && !abstract_head),
    ]
}

pub fn extract_period_features(before: &str, after: &str) -> [f32; HEAD_DIM] {
    const PRENOMINAL_DE: &[&str] = &[
        "目前的", "现在的", "之前的", "原来的", "主要的", "具体的", "相关的", "对应的",
        "通用的", "本地的", "云端的", "纯代码的", "形式的",
    ];
    const TERMINAL_YIGE_GUARDS: &[&str] = &[
        "只剩一个", "还剩一个", "剩一个", "最后一个", "就这一个", "只有一个", "还有一个",
        "买了一个", "加一个", "打一个", "差一个", "缺一个",
    ];
    const NEW_SENT_SUBJ_OR_CONJ: &[&str] =
        &["然后", "所以", "但是", "因为", "如果", "我", "你", "他", "这", "那"];
    const CONTINUATION_CONJ: &[&str] = &[
        "或者", "而且", "并且", "以及", "而是", "乃至", "来表达", "来说", "来讲", "的话",
        "说的", "指的", "讲的", "就是做到", "然后。来表达", "然后，来表达",
    ];
    const SHORT_OPENERS: &[&str] = &[
        "我觉得", "我认为", "我发现", "我想", "比如说", "比如", "就是", "就是说", "然后",
        "并且", "而且", "或者", "但是", "不过", "因为", "所以", "其实", "另外", "首先", "其次",
    ];
    const MODAL_AFTER_BA: &[&str] = &[
        "应该", "可以", "可能", "需要", "其实", "还是", "就是", "主要", "大概", "我们", "它", "我",
    ];
    const NEW_TOPIC_STARTERS: &[&str] =
        &["首先", "第一", "第二", "另外", "总之", "最后", "不过", "但是"];

    let clause_start = before
        .rfind(['。', '！', '？', '!', '?', '；', ';', '，', ',', '\n'])
        .map(|i| i + before[i..].chars().next().map(char::len_utf8).unwrap_or(1))
        .unwrap_or(0);
    let clause = before[clause_start..].trim();
    let clause_chars: Vec<char> = clause.chars().collect();
    let clause_len = clause_chars.len();
    let after_trim = after.trim_start();

    let after_starts_content = after_trim
        .chars()
        .next()
        .is_some_and(|c| is_cjk_char(c) || c.is_ascii_alphanumeric());
    let before_prenominal_de = PRENOMINAL_DE.iter().any(|m| before.ends_with(m));
    let before_yige_non_term = before.ends_with("一个")
        && !TERMINAL_YIGE_GUARDS.iter().any(|g| before.ends_with(g));
    let after_new_subj = NEW_SENT_SUBJ_OR_CONJ
        .iter()
        .any(|p| after_trim.starts_with(p));
    let after_hua = after_trim.starts_with("话");
    let after_cont = CONTINUATION_CONJ.iter().any(|p| after_trim.starts_with(p));
    let before_short_opener = clause_len <= 5 && SHORT_OPENERS.iter().any(|o| clause.ends_with(o));
    let before_topic_ba = clause_len <= 8 && clause.ends_with('吧');
    let after_modal_ba = MODAL_AFTER_BA.iter().any(|p| after_trim.starts_with(p));

    let max_k = 12.min(clause_len);
    let topic_echo = (2..=max_k).any(|k| {
        let tail: String = clause_chars[clause_len - k..].iter().collect();
        after_trim
            .strip_prefix(&tail)
            .is_some_and(|rest| rest.starts_with("的话") || rest.starts_with('呢'))
    });

    let clause_long = clause_len >= 9;
    let clause_final_marker = clause.chars().next_back().is_some_and(|c| {
        matches!(c, '了' | '吗' | '呢' | '啊' | '呀') || (c == '的' && !before_prenominal_de)
    });
    let after_new_topic = NEW_TOPIC_STARTERS
        .iter()
        .any(|p| after_trim.starts_with(p));

    [
        1.0,
        b2f(after_starts_content),
        b2f(before_prenominal_de),
        b2f(before_yige_non_term),
        b2f(after_new_subj),
        b2f(after_hua),
        b2f(after_cont),
        b2f(before_short_opener),
        b2f(before_topic_ba),
        b2f(after_modal_ba),
        b2f(topic_echo),
        b2f(clause_long),
        b2f(clause_final_marker),
        b2f(after_new_topic),
        b2f(before_topic_ba && after_modal_ba),
        b2f(before_yige_non_term && after_starts_content && !after_new_subj),
    ]
}

/// Extracts the 16-dim feature vector for evaluative vs self-repair `不对`.
/// Strictly inspects ONLY the local left clause and `has_leading_filler` so streaming
/// incomplete-tail deferral (`"明天安排150人处理800件，不对"`) is never misclassified.
pub fn extract_budui_features(
    local_raw: &str,
    has_leading_filler: bool,
    evaluative_nouns: &[String],
    conditional_cues: &[String],
) -> [f32; HEAD_DIM] {
    const EVAL_ADVERBS: &[&str] = &[
        "有点", "不太", "好像", "明显", "感觉", "确实", "完全", "根本", "太",
    ];
    const EVAL_DE_VERBS: &[&str] = &[
        "说的", "写的", "算的", "做的", "排的", "定的", "填的", "改的",
    ];

    let local = local_raw.trim();
    let ends_eval_noun = evaluative_nouns.iter().any(|n| local.ends_with(n.as_str()));
    let ends_de_shijian_shu = local.ends_with("的时间")
        || local.ends_with("的数")
        || (local.ends_with('数') && local.contains("这个"));
    let ends_eval_adv = EVAL_ADVERBS.iter().any(|a| local.ends_with(a));
    let ends_de_verb = EVAL_DE_VERBS.iter().any(|v| local.ends_with(v));
    let has_cond = conditional_cues.iter().any(|c| local.contains(c.as_str()));
    let ends_where = local.ends_with("哪里") || local.ends_with("哪儿") || local.ends_with("怎么");
    let has_digit = local.chars().any(|c| c.is_ascii_digit());
    let llen = local.chars().count();
    let eval_any = ends_eval_noun || ends_de_shijian_shu;

    [
        1.0,
        b2f(has_leading_filler),
        b2f(ends_eval_noun),
        b2f(ends_de_shijian_shu),
        b2f(ends_eval_adv),
        b2f(ends_de_verb),
        b2f(has_cond),
        b2f(ends_where),
        b2f(has_leading_filler && (eval_any || ends_eval_adv || ends_de_verb || has_cond)),
        b2f(has_digit),
        b2f(llen <= 4),
        b2f(llen >= 8),
        b2f(eval_any && !has_leading_filler),
        b2f((ends_eval_adv || ends_where) && !has_leading_filler),
        b2f(ends_de_verb && !has_leading_filler),
        b2f(has_cond && !has_leading_filler),
    ]
}

/// Extracts the 16-dim feature vector for pause-bounded mid-clause fillers (`，那个/就是/呃，`).
pub fn extract_discourse_features(
    left: &str,
    filler: &str,
    right: &str,
    is_pure: bool,
) -> [f32; HEAD_DIM] {
    const EMPHASIS_DE_BEFORE_JIUSHI: &[&str] = &[
        "说的", "要的", "指的", "为的", "靠的", "怕的", "缺的", "改的", "差的", "找的",
    ];
    const MULTI_CHAR_DISCOURSE: &[&str] = &["怎么说呢", "怎么讲呢", "然后呢", "就是说", "那啥"];

    let left_t = left.trim();
    let right_t = right.trim();
    let is_disc = !is_pure;
    let is_jiushi = filler == "就是";
    let left_emph = EMPHASIS_DE_BEFORE_JIUSHI
        .iter()
        .any(|s| left_t.ends_with(s));
    let is_multi = MULTI_CHAR_DISCOURSE.contains(&filler);
    let is_ng = matches!(filler, "那个" | "这个" | "这个吧" | "那个吧");
    let right_has = right_t
        .chars()
        .next()
        .is_some_and(|c| is_cjk_char(c) || c.is_ascii_alphanumeric());
    let left_len = left_t.chars().count();
    let right_len = right_t.chars().count();

    [
        1.0,
        b2f(is_pure),
        b2f(is_disc),
        b2f(is_jiushi),
        b2f(left_emph),
        b2f(is_multi),
        b2f(is_ng),
        b2f(right_has),
        b2f(left_len == 0),
        b2f(right_len == 0),
        b2f(is_jiushi && left_emph),
        b2f(is_pure && right_has),
        b2f(is_disc && !(is_jiushi && left_emph) && right_has),
        b2f(left_len >= 2),
        b2f(right_len >= 2),
        b2f(!is_jiushi),
    ]
}

// ---------------------------------------------------------------------------
// Layered Merge & Pre-Indexed Typed Runtime Brain (Zero Hot-Loop Overhead)
// ---------------------------------------------------------------------------

/// Merges a personal/overlay brain pack on top of a base brain pack.
/// - `weights` / legacy `weights_u14`: overlay heads replace matching base heads (canonicalized to named `weights`).
/// - `homophone_rules` / `translit_rules`: supports `disabled: true` tombstones + replace/append.
/// - `wordlists`: order-preserving deduplicated union (uppercasing `phonetic.spaced_acronyms`).
/// - `kv_tables`: replace matching keys in-place or append new pairs.
pub fn merge_brains(base: &ShionBrainSpec, overlay: &ShionBrainSpec) -> ShionBrainSpec {
    let mut merged_u14 = base.resolve_weights_u14_map().unwrap_or_else(|_| base.weights_u14.clone());
    let overlay_u14 = overlay
        .resolve_weights_u14_map()
        .unwrap_or_else(|_| overlay.weights_u14.clone());
    for (k, v) in overlay_u14 {
        merged_u14.insert(k, v);
    }

    let mut weights = BTreeMap::new();
    let mut weights_u14 = BTreeMap::new();
    for (head, u14) in merged_u14 {
        if let Ok(named) = decode_u14_head_to_named(&head, &u14) {
            weights.insert(head, named);
        } else {
            weights_u14.insert(head, u14);
        }
    }

    let mut homophone_rules = base.homophone_rules.clone();
    for rule in &overlay.homophone_rules {
        if rule.disabled {
            homophone_rules.retain(|existing| {
                if rule.right.is_empty() {
                    existing.wrong != rule.wrong
                } else {
                    !(existing.wrong == rule.wrong && existing.right == rule.right)
                }
            });
            continue;
        }
        if let Some(pos) = homophone_rules
            .iter()
            .position(|existing| existing.wrong == rule.wrong && existing.right == rule.right)
        {
            homophone_rules[pos] = rule.clone();
        } else {
            homophone_rules.push(rule.clone());
        }
    }

    let mut translit_rules = base.translit_rules.clone();
    for rule in &overlay.translit_rules {
        let alias_low = rule.alias.to_ascii_lowercase();
        if rule.disabled {
            translit_rules.retain(|existing| {
                let same_alias = existing.alias.to_ascii_lowercase() == alias_low;
                if rule.canonical.is_empty() {
                    !same_alias
                } else {
                    !(same_alias && existing.canonical == rule.canonical)
                }
            });
            continue;
        }
        if let Some(pos) = translit_rules.iter().position(|existing| {
            existing.alias.to_ascii_lowercase() == alias_low
                && existing.canonical == rule.canonical
        }) {
            translit_rules[pos] = rule.clone();
        } else {
            translit_rules.push(rule.clone());
        }
    }

    let mut wordlists = base.wordlists.clone();
    for (name, items) in &overlay.wordlists {
        let entry = wordlists.entry(name.clone()).or_default();
        let mut seen: HashSet<String> = entry.iter().cloned().collect();
        let is_acr = name == "phonetic.spaced_acronyms";
        for item in items {
            let norm = if is_acr {
                item.to_ascii_uppercase()
            } else {
                item.clone()
            };
            if seen.insert(norm.clone()) {
                entry.push(norm);
            }
        }
    }

    let mut kv_tables = base.kv_tables.clone();
    for (name, pairs) in &overlay.kv_tables {
        let entry = kv_tables.entry(name.clone()).or_default();
        for (k, v) in pairs {
            if let Some(existing) = entry.iter_mut().find(|(ek, _)| ek == k) {
                existing.1 = v.clone();
            } else {
                entry.push((k.clone(), v.clone()));
            }
        }
    }

    ShionBrainSpec {
        pack_version: base.pack_version,
        pack_id: base.pack_id.clone(),
        created_at_unix: base.created_at_unix.max(overlay.created_at_unix),
        weights,
        weights_u14,
        homophone_rules,
        translit_rules,
        wordlists,
        kv_tables,
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeHomophoneRule {
    pub wrong: String,
    pub wrong_chars: Vec<char>,
    pub first_char: char,
    pub right: String,
    pub scenario_id: u8,
    pub pos_strong: Vec<String>,
    pub pos_weak: Vec<String>,
    pub neg_cues: Vec<String>,
    pub prev_char_block: Vec<char>,
    pub next_char_block: Vec<char>,
    pub next_prefix_block: Vec<String>,
    pub base_score: f32,
    pub scene_bonus_coding: f32,
    pub scene_penalty_doc: f32,
    pub allow_without_cue: bool,
}

#[derive(Debug, Clone)]
pub struct RuntimeTranslitRule {
    pub alias: String,
    pub alias_chars: Vec<char>,
    pub first_char_lower: char,
    pub ascii_starts: bool,
    pub ascii_ends: bool,
    pub is_pure_ascii_alias: bool,
    pub canonical: String,
    pub scenario_id: u8,
    pub pos_cues: Vec<String>,
    pub neg_cues: Vec<String>,
    pub prev_char_block: Vec<char>,
    pub next_char_block: Vec<char>,
    pub require_cue_or_coding: bool,
    pub requires_ai_context: bool,
    pub cloud_guard: bool,
    pub space_cjk_on_replace: bool,
}

#[derive(Debug, Clone)]
pub struct ProtectionTables {
    pub known_units: Vec<String>,
    pub shift_and_role_anchors: Vec<String>,
    pub polarity_and_bound_cues: Vec<String>,
    pub direction_cues: Vec<String>,
    pub question_phrases: Vec<String>,
    pub meta_preserve_cues: Vec<String>,
    pub example_preserve_cues: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct LexiconTables {
    pub homophone_rules: Vec<RuntimeHomophoneRule>,
    pub translit_rules: Vec<RuntimeTranslitRule>,
    pub spaced_acronyms: HashSet<String>,
    pub jinbu_verbs: Vec<String>,
    pub ai_tech_cues: Vec<String>,
    pub cloud_infra_guards: Vec<String>,
    pub workforce_app_cues: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RepairTables {
    pub days: Vec<String>,
    pub weekday_prefixes: Vec<String>,
    pub weekdays: Vec<String>,
    pub week_periods: Vec<String>,
    pub month_periods: Vec<String>,
    pub year_periods: Vec<String>,
    pub holidays: Vec<String>,
    pub meridiems: Vec<String>,
    pub units: Vec<String>,
    pub time_of_day_anchors: Vec<String>,
    pub anchors: Vec<String>,
    pub cities: Vec<String>,
    pub location_verbs: Vec<String>,
    pub anchor_connectors: Vec<String>,
    pub negation_tails: Vec<String>,
    pub evaluative_nouns_before_budui: Vec<String>,
    pub conditional_cues: Vec<String>,
    pub person_verbs: Vec<String>,
    pub tool_verbs: Vec<String>,
    pub known_tools: Vec<String>,
    pub bridge_verbs: Vec<String>,
    pub backref_cues: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct DisfluencyTables {
    pub incomplete_repair_cues: Vec<String>,
    pub keep_comma_right: Vec<String>,
    pub drop_comma_right: Vec<String>,
    pub topic_prefixes: Vec<String>,
    pub topic_suffixes: Vec<String>,
    pub abort_markers: Vec<String>,
    pub dangling_suffixes: Vec<String>,
    pub restart_prefixes: Vec<String>,
    pub concessive_or_additive: Vec<String>,
    pub refinement_markers: Vec<String>,
    pub leading_fillers: Vec<String>,
    pub pure_hesitation: Vec<String>,
    pub discourse_fillers: Vec<String>,
    pub stacked_fillers: Vec<String>,
    pub time_prefixes: Vec<String>,
    pub workflow_topics: Vec<String>,
    pub workflow_heads: Vec<String>,
    pub aab_words: HashSet<String>,
    pub mid_advs: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct FormatTables {
    pub spoken_punct_cmds: Vec<(String, String)>,
    pub punct_meta_prefixes: Vec<String>,
    pub punct_meta_suffixes: Vec<String>,
    pub punct_clause_meta_cues: Vec<String>,
    pub itn_seq_prefixes: Vec<String>,
    pub itn_clock_cues: Vec<String>,
    pub itn_multi_units: Vec<String>,
    pub list_intro_tails: Vec<String>,
    pub list_nouns: Vec<String>,
    pub list_tail_openers: Vec<String>,
    pub question_cues: Vec<String>,
    pub aside_meta_after: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HlPackRuntimeStatus {
    pub active_pack_id: String,
    pub base_version: u16,
    pub has_builtin_override: bool,
    pub has_personal_overlay: bool,
    pub personal_pack_id: Option<String>,
    pub personal_version: Option<u16>,
    pub homophone_rule_count: usize,
    pub translit_rule_count: usize,
    pub spaced_acronym_count: usize,
    pub jinbu_verb_count: usize,
    pub wordlist_count: usize,
    pub wordlist_entry_count: usize,
    pub kv_table_count: usize,
    pub mode_a_heads_count: usize,
    pub builtin_format: String,
    pub builtin_binary_bytes: usize,
    pub builtin_u14_chars: usize,
    pub builtin_u14_utf8_bytes: usize,
    pub active_sha256_hex: String,
    pub scoring_weights_u14: String,
    pub disfluency_weights_u14: String,
    pub all_weights_u14: String,
    pub last_warning: Option<String>,
}

/// Pre-indexed unified runtime brain across all 6 stages.
#[derive(Debug, Clone)]
pub struct ShionBrain {
    pub weights: ModeAWeights,
    pub protection: ProtectionTables,
    pub lexicon: LexiconTables,
    pub repair: RepairTables,
    pub disfluency: DisfluencyTables,
    pub format: FormatTables,
    pub merged_spec: ShionBrainSpec,
    pub personal_spec: Option<ShionBrainSpec>,
    pub status: HlPackRuntimeStatus,
}

fn wl(map: &BTreeMap<String, Vec<String>>, key: &str) -> Vec<String> {
    map.get(key).cloned().unwrap_or_default()
}

impl ShionBrain {
    pub fn from_specs(
        base: &ShionBrainSpec,
        personal: Option<&ShionBrainSpec>,
        has_builtin_override: bool,
        last_warning: Option<String>,
    ) -> Self {
        let merged = match personal {
            Some(overlay) => merge_brains(base, overlay),
            None => base.canonicalized().unwrap_or_else(|_| base.clone()),
        };
        let weights = ModeAWeights::from_spec(&merged).unwrap_or_default();

        let homophone_rules = merged
            .homophone_rules
            .iter()
            .filter(|r| !r.disabled)
            .filter_map(|r| {
                let wrong_chars: Vec<char> = r.wrong.chars().collect();
                let first_char = *wrong_chars.first()?;
                Some(RuntimeHomophoneRule {
                    wrong: r.wrong.clone(),
                    wrong_chars,
                    first_char,
                    right: r.right.clone(),
                    scenario_id: r.scenario_id,
                    pos_strong: r.pos_strong.clone(),
                    pos_weak: r.pos_weak.clone(),
                    neg_cues: r.neg_cues.clone(),
                    prev_char_block: r.prev_char_block.chars().collect(),
                    next_char_block: r.next_char_block.chars().collect(),
                    next_prefix_block: r.next_prefix_block.clone(),
                    base_score: r.base_score,
                    scene_bonus_coding: r.scene_bonus_coding,
                    scene_penalty_doc: r.scene_penalty_doc,
                    allow_without_cue: r.allow_without_cue,
                })
            })
            .collect::<Vec<_>>();

        let translit_rules = merged
            .translit_rules
            .iter()
            .filter(|r| !r.disabled)
            .filter_map(|r| {
                let alias_chars: Vec<char> = r.alias.chars().collect();
                let first = *alias_chars.first()?;
                let last = *alias_chars.last()?;
                let is_pure_ascii_alias = alias_chars.iter().all(|c| c.is_ascii());
                Some(RuntimeTranslitRule {
                    alias: r.alias.clone(),
                    first_char_lower: first.to_ascii_lowercase(),
                    ascii_starts: first.is_ascii_alphanumeric(),
                    ascii_ends: last.is_ascii_alphanumeric(),
                    is_pure_ascii_alias,
                    alias_chars,
                    canonical: r.canonical.clone(),
                    scenario_id: r.scenario_id,
                    pos_cues: r.pos_cues.clone(),
                    neg_cues: r.neg_cues.clone(),
                    prev_char_block: r.prev_char_block.chars().collect(),
                    next_char_block: r.next_char_block.chars().collect(),
                    require_cue_or_coding: r.require_cue_or_coding,
                    requires_ai_context: r.requires_ai_context,
                    cloud_guard: r.cloud_guard,
                    space_cjk_on_replace: r.space_cjk_on_replace,
                })
            })
            .collect::<Vec<_>>();

        let wls = &merged.wordlists;
        let spaced_acronyms: HashSet<String> = wl(wls, "phonetic.spaced_acronyms")
            .into_iter()
            .collect();
        let jinbu_verbs = wl(wls, "phonetic.jinbu_verbs");

        let protection = ProtectionTables {
            known_units: wl(wls, "protection.known_units"),
            shift_and_role_anchors: wl(wls, "protection.shift_and_role_anchors"),
            polarity_and_bound_cues: wl(wls, "protection.polarity_and_bound_cues"),
            direction_cues: wl(wls, "protection.direction_cues"),
            question_phrases: wl(wls, "protection.question_phrases"),
            meta_preserve_cues: wl(wls, "protection.meta_preserve_cues"),
            example_preserve_cues: wl(wls, "protection.example_preserve_cues"),
        };

        let lexicon = LexiconTables {
            homophone_rules,
            translit_rules,
            spaced_acronyms,
            jinbu_verbs,
            ai_tech_cues: wl(wls, "phonetic.ai_tech_cues"),
            cloud_infra_guards: wl(wls, "phonetic.cloud_infra_guards"),
            workforce_app_cues: wl(wls, "phonetic.workforce_app_cues"),
        };

        let repair = RepairTables {
            days: wl(wls, "repair.days"),
            weekday_prefixes: wl(wls, "repair.weekday_prefixes"),
            weekdays: wl(wls, "repair.weekdays"),
            week_periods: wl(wls, "repair.week_periods"),
            month_periods: wl(wls, "repair.month_periods"),
            year_periods: wl(wls, "repair.year_periods"),
            holidays: wl(wls, "repair.holidays"),
            meridiems: wl(wls, "repair.meridiems"),
            units: wl(wls, "repair.units"),
            time_of_day_anchors: wl(wls, "repair.time_of_day_anchors"),
            anchors: wl(wls, "repair.anchors"),
            cities: wl(wls, "repair.cities"),
            location_verbs: wl(wls, "repair.location_verbs"),
            anchor_connectors: wl(wls, "repair.anchor_connectors"),
            negation_tails: wl(wls, "repair.negation_tails"),
            evaluative_nouns_before_budui: wl(wls, "repair.evaluative_nouns_before_budui"),
            conditional_cues: wl(wls, "repair.conditional_cues"),
            person_verbs: wl(wls, "repair.person_verbs"),
            tool_verbs: wl(wls, "repair.tool_verbs"),
            known_tools: wl(wls, "repair.known_tools"),
            bridge_verbs: wl(wls, "repair.bridge_verbs"),
            backref_cues: wl(wls, "repair.backref_cues"),
        };

        let disfluency = DisfluencyTables {
            incomplete_repair_cues: wl(wls, "disfluency.incomplete_repair_cues"),
            keep_comma_right: wl(wls, "disfluency.keep_comma_right"),
            drop_comma_right: wl(wls, "disfluency.drop_comma_right"),
            topic_prefixes: wl(wls, "disfluency.topic_prefixes"),
            topic_suffixes: wl(wls, "disfluency.topic_suffixes"),
            abort_markers: wl(wls, "disfluency.abort_markers"),
            dangling_suffixes: wl(wls, "disfluency.dangling_suffixes"),
            restart_prefixes: wl(wls, "disfluency.restart_prefixes"),
            concessive_or_additive: wl(wls, "disfluency.concessive_or_additive"),
            refinement_markers: wl(wls, "disfluency.refinement_markers"),
            leading_fillers: wl(wls, "disfluency.leading_fillers"),
            pure_hesitation: wl(wls, "disfluency.pure_hesitation"),
            discourse_fillers: wl(wls, "disfluency.discourse_fillers"),
            stacked_fillers: wl(wls, "disfluency.stacked_fillers"),
            time_prefixes: wl(wls, "disfluency.time_prefixes"),
            workflow_topics: wl(wls, "disfluency.workflow_topics"),
            workflow_heads: wl(wls, "disfluency.workflow_heads"),
            aab_words: wl(wls, "disfluency.aab_words").into_iter().collect(),
            mid_advs: wl(wls, "disfluency.mid_advs"),
        };

        let format = FormatTables {
            spoken_punct_cmds: merged
                .kv_tables
                .get("format.spoken_punct_cmds")
                .cloned()
                .unwrap_or_default(),
            punct_meta_prefixes: wl(wls, "format.punct_meta_prefixes"),
            punct_meta_suffixes: wl(wls, "format.punct_meta_suffixes"),
            punct_clause_meta_cues: wl(wls, "format.punct_clause_meta_cues"),
            itn_seq_prefixes: wl(wls, "format.itn_seq_prefixes"),
            itn_clock_cues: wl(wls, "format.itn_clock_cues"),
            itn_multi_units: wl(wls, "format.itn_multi_units"),
            list_intro_tails: wl(wls, "format.list_intro_tails"),
            list_nouns: wl(wls, "format.list_nouns"),
            list_tail_openers: wl(wls, "format.list_tail_openers"),
            question_cues: wl(wls, "format.question_cues"),
            aside_meta_after: wl(wls, "format.aside_meta_after"),
        };

        let active_sha256_hex = serialize_spec_binary_v3(&merged)
            .map(|(raw, _)| hex_encode_lower(&sha256_bytes(&raw)))
            .unwrap_or_default();
        let builtin_binary_bytes = SHION_BRAIN_BIN.len();
        let builtin_u14_chars = u14_chars_for_envelope_bytes(builtin_binary_bytes);

        let status = HlPackRuntimeStatus {
            active_pack_id: merged.pack_id.clone(),
            base_version: base.pack_version,
            has_builtin_override,
            has_personal_overlay: personal.is_some(),
            personal_pack_id: personal.map(|p| p.pack_id.clone()),
            personal_version: personal.map(|p| p.pack_version),
            homophone_rule_count: lexicon.homophone_rules.len(),
            translit_rule_count: lexicon.translit_rules.len(),
            spaced_acronym_count: lexicon.spaced_acronyms.len(),
            jinbu_verb_count: lexicon.jinbu_verbs.len(),
            wordlist_count: merged.wordlists.len(),
            wordlist_entry_count: merged.total_wordlist_entries(),
            kv_table_count: merged.kv_tables.len(),
            mode_a_heads_count: merged
                .weights
                .len()
                .max(merged.weights_u14.len())
                .max(7),
            builtin_format: PackFormat::Binary.as_str().to_string(),
            builtin_binary_bytes,
            builtin_u14_chars,
            builtin_u14_utf8_bytes: SHION_U14_PREFIX.len() + builtin_u14_chars * 3,
            active_sha256_hex,
            scoring_weights_u14: weights.lexicon_scoring.to_unicode_u14(),
            disfluency_weights_u14: weights.disfluency_ribbon_u14(),
            all_weights_u14: weights.full_ribbon_u14(),
            last_warning,
        };

        Self {
            weights,
            protection,
            lexicon,
            repair,
            disfluency,
            format,
            merged_spec: merged,
            personal_spec: personal.cloned(),
            status,
        }
    }
}

static BUILTIN_BRAIN_CACHE: OnceLock<ShionBrainSpec> = OnceLock::new();
static ACTIVE_BRAIN_STORE: OnceLock<RwLock<Arc<ShionBrain>>> = OnceLock::new();

/// Decodes, verifies, and caches the compiled-in `OUT_DIR/shion_brain.bin` unified brain pack.
pub fn builtin_brain_spec() -> &'static ShionBrainSpec {
    BUILTIN_BRAIN_CACHE.get_or_init(|| {
        decode_pack_bin(SHION_BRAIN_BIN)
            .expect("built-in shion_brain.bin pack must always decode and pass checksum verification")
            .spec
    })
}

fn active_store() -> &'static RwLock<Arc<ShionBrain>> {
    ACTIVE_BRAIN_STORE.get_or_init(|| {
        let base = builtin_brain_spec();
        RwLock::new(Arc::new(ShionBrain::from_specs(base, None, false, None)))
    })
}

#[cfg(test)]
thread_local! {
    static TEST_BRAIN_OVERRIDE: std::cell::RefCell<Option<Arc<ShionBrain>>> =
        const { std::cell::RefCell::new(None) };
}

/// Returns the active pre-indexed unified brain (O(1) `Arc` clone, zero decoding per utterance).
pub fn active_brain() -> Arc<ShionBrain> {
    #[cfg(test)]
    if let Some(local) = TEST_BRAIN_OVERRIDE.with(|cell| cell.borrow().clone()) {
        return local;
    }
    active_store()
        .read()
        .expect("active brain lock poisoned")
        .clone()
}

pub fn current_pack_status() -> HlPackRuntimeStatus {
    active_brain().status.clone()
}

pub fn hl_packs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(HL_PACKS_DIR_NAME)
}

fn write_atomic_bytes(path: &Path, content: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("pack.tmp");
    fs::write(&tmp, content)
        .map_err(|e| format!("failed to write temporary pack {}: {e}", tmp.display()))?;
    #[cfg(target_os = "windows")]
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)
        .map_err(|e| format!("failed to commit pack {}: {e}", path.display()))?;
    Ok(())
}

/// Loads optional base override (`shion_brain_override.bin` / `shion_brain_override.u14` /
/// legacy `builtin_override.u14`) and personal overlay (`personal.bin` / `personal.u14`) from
/// `<data_dir>/hl_packs/`. Invalid, truncated, corrupted, or stale packs are rejected with a
/// clear diagnostic in `status.last_warning` and never abort startup.
pub fn init_runtime_packs(data_dir: &Path) -> HlPackRuntimeStatus {
    let dir = hl_packs_dir(data_dir);
    let builtin = builtin_brain_spec();
    let mut warnings: Vec<String> = Vec::new();

    let (base_spec, has_builtin_override) = {
        let candidates = [
            dir.join(BRAIN_OVERRIDE_BIN_FILENAME),
            dir.join(BRAIN_OVERRIDE_FILENAME),
            dir.join(LEGACY_BUILTIN_OVERRIDE_FILENAME),
        ];
        if let Some(override_path) = candidates.into_iter().find(|p| p.exists()) {
            let fname = override_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(BRAIN_OVERRIDE_BIN_FILENAME);
            match fs::read(&override_path)
                .map_err(|e| format!("read {}: {e}", override_path.display()))
                .and_then(|bytes| decode_pack_auto_verified(&bytes, None))
            {
                Ok(decoded) if decoded.spec.pack_version >= builtin.pack_version => {
                    (decoded.spec, true)
                }
                Ok(decoded) => {
                    warnings.push(format!(
                        "ignored stale {fname} (v{} < built-in v{})",
                        decoded.spec.pack_version, builtin.pack_version
                    ));
                    (builtin.clone(), false)
                }
                Err(err) => {
                    warnings.push(format!("ignored invalid {fname}: {err}"));
                    (builtin.clone(), false)
                }
            }
        } else {
            (builtin.clone(), false)
        }
    };

    let personal_spec = {
        let candidates = [
            dir.join(PERSONAL_PACK_BIN_FILENAME),
            dir.join(PERSONAL_PACK_FILENAME),
        ];
        if let Some(personal_path) = candidates.into_iter().find(|p| p.exists()) {
            let fname = personal_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(PERSONAL_PACK_FILENAME);
            match fs::read(&personal_path)
                .map_err(|e| format!("read {}: {e}", personal_path.display()))
                .and_then(|bytes| decode_pack_auto_verified(&bytes, None))
            {
                Ok(decoded) => Some(decoded.spec),
                Err(err) => {
                    warnings.push(format!("ignored invalid {fname}: {err}"));
                    None
                }
            }
        } else {
            None
        }
    };

    let warning_msg = if warnings.is_empty() {
        None
    } else {
        Some(warnings.join("; "))
    };
    let loaded = Arc::new(ShionBrain::from_specs(
        &base_spec,
        personal_spec.as_ref(),
        has_builtin_override,
        warning_msg,
    ));
    let status = loaded.status.clone();
    if let Ok(mut guard) = active_store().write() {
        *guard = loaded;
    }
    status
}

/// Validates, atomically persists to `<data_dir>/hl_packs/personal.u14`, and hot-reloads a user Unicode pack.
pub fn apply_personal_pack_u14(
    data_dir: &Path,
    pack_u14: &str,
) -> Result<HlPackRuntimeStatus, String> {
    let decoded = decode_pack_u14(pack_u14)?;
    let normalized = wrap_u14_lines(pack_u14, 80);
    let bin_path = hl_packs_dir(data_dir).join(PERSONAL_PACK_BIN_FILENAME);
    if bin_path.exists() {
        let _ = fs::remove_file(&bin_path);
    }
    let path = hl_packs_dir(data_dir).join(PERSONAL_PACK_FILENAME);
    write_atomic_bytes(&path, normalized.as_bytes())?;
    let status = init_runtime_packs(data_dir);
    if status.has_personal_overlay {
        Ok(status)
    } else {
        let base = builtin_brain_spec();
        let loaded = Arc::new(ShionBrain::from_specs(
            base,
            Some(&decoded.spec),
            false,
            None,
        ));
        let st = loaded.status.clone();
        if let Ok(mut guard) = active_store().write() {
            *guard = loaded;
        }
        Ok(st)
    }
}

/// Validates, atomically persists to `<data_dir>/hl_packs/personal.bin`, and hot-reloads a user binary pack.
pub fn apply_personal_pack_bin(
    data_dir: &Path,
    pack_bin: &[u8],
) -> Result<HlPackRuntimeStatus, String> {
    let decoded = decode_pack_bin(pack_bin)?;
    let u14_path = hl_packs_dir(data_dir).join(PERSONAL_PACK_FILENAME);
    if u14_path.exists() {
        let _ = fs::remove_file(&u14_path);
    }
    let path = hl_packs_dir(data_dir).join(PERSONAL_PACK_BIN_FILENAME);
    write_atomic_bytes(&path, pack_bin)?;
    let status = init_runtime_packs(data_dir);
    if status.has_personal_overlay {
        Ok(status)
    } else {
        let base = builtin_brain_spec();
        let loaded = Arc::new(ShionBrain::from_specs(
            base,
            Some(&decoded.spec),
            false,
            None,
        ));
        let st = loaded.status.clone();
        if let Ok(mut guard) = active_store().write() {
            *guard = loaded;
        }
        Ok(st)
    }
}

/// Removes `<data_dir>/hl_packs/personal.{bin,u14}` (if present) and hot-reloads the base brain.
pub fn clear_personal_pack(data_dir: &Path) -> Result<HlPackRuntimeStatus, String> {
    for fname in [PERSONAL_PACK_BIN_FILENAME, PERSONAL_PACK_FILENAME] {
        let path = hl_packs_dir(data_dir).join(fname);
        if path.exists() {
            fs::remove_file(&path)
                .map_err(|e| format!("failed to remove {}: {e}", path.display()))?;
        }
    }
    Ok(init_runtime_packs(data_dir))
}

/// Exports either the active personal overlay pack (`include_builtin = false`) or the full
/// merged brain pack (`include_builtin = true`) as a copy-pasteable `SHION1:...` Unicode string.
pub fn export_active_pack_u14(include_builtin: bool) -> Result<String, String> {
    let loaded = active_brain();
    let spec = if include_builtin {
        &loaded.merged_spec
    } else if let Some(ref personal) = loaded.personal_spec {
        personal
    } else {
        return Err("no personal overlay pack is currently loaded".to_string());
    };
    encode_pack_u14(spec)
}

/// Exports either the active personal overlay pack (`include_builtin = false`) or the full
/// merged brain pack (`include_builtin = true`) as a compact `SHU1` v3 compressed binary pack.
pub fn export_active_pack_bin(include_builtin: bool) -> Result<Vec<u8>, String> {
    let loaded = active_brain();
    let spec = if include_builtin {
        &loaded.merged_spec
    } else if let Some(ref personal) = loaded.personal_spec {
        personal
    } else {
        return Err("no personal overlay pack is currently loaded".to_string());
    };
    encode_pack_bin(spec)
}

/// In-memory override helper for offline `shion_hl_bench verify-pack` and unit tests.
pub fn set_eval_pack_override(candidate: Option<(ShionBrainSpec, bool)>) -> HlPackRuntimeStatus {
    let builtin = builtin_brain_spec();
    let loaded = match candidate {
        None => ShionBrain::from_specs(builtin, None, false, None),
        Some((spec, false)) => ShionBrain::from_specs(builtin, Some(&spec), false, None),
        Some((spec, true)) => ShionBrain::from_specs(&spec, None, true, None),
    };
    let status = loaded.status.clone();
    if let Ok(mut guard) = active_store().write() {
        *guard = Arc::new(loaded);
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::correction::{CorrectionEngine, CorrectionInput};
    use std::sync::Mutex;

    static RUNTIME_PACK_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn mode_a_q7_and_all_7_heads_roundtrip_without_float_drift() {
        let mut weights = Vec::new();
        for i in -64..=63 {
            weights.push(i as f32 / 10.0);
        }
        let encoded = encode_q7_weights(&weights);
        assert_eq!(encoded.chars().count(), 64);
        assert!(encoded
            .chars()
            .all(|c| (UNICODE_BASE..UNICODE_BASE + UNICODE_RADIX).contains(&(c as u32))));
        let decoded = decode_q7_weights(&encoded, weights.len()).expect("decode q7");
        assert_eq!(decoded, weights);

        let all = ModeAWeights::default();
        assert_eq!(all.full_ribbon_u14().chars().count(), 52);
        assert_eq!(all.disfluency_ribbon_u14().chars().count(), 32);
        let restored = ModeAWeights::from_map(&all.to_map()).unwrap();
        assert_eq!(restored, all);
    }

    #[test]
    fn mode_a_all_6_linear_heads_match_ridge_decisions_and_single_char_bias_shift() {
        let w = ModeAWeights::default();

        // 1. Ranhou
        let s_drop = "做完这一步之后，然后直接打包发布。";
        let ls = s_drop.find("然后").unwrap();
        assert!(w.score_ranhou(&extract_ranhou_features(s_drop, ls, ls + "然后".len(), 1, false)) > 0.0);

        let s_keep_mid = "明天上午开会，然后我想顺便演示一下新版本。";
        let ls = s_keep_mid.find("然后").unwrap();
        assert!(w.score_ranhou(&extract_ranhou_features(s_keep_mid, ls, ls + "然后".len(), 1, false)) <= 0.0);

        // 2. Yige
        let y_drop = "做到接近或者超过1.7B的一个整理模型。";
        let ps = y_drop.find("的一个").unwrap();
        assert!(w.score_yige(&extract_yige_features(y_drop, &y_drop[..ps], &y_drop[ps + "的一个".len()..])) > 0.0);

        let y_keep = "这是最好的一个版本。";
        let ps = y_keep.find("的一个").unwrap();
        assert!(w.score_yige(&extract_yige_features(y_keep, &y_keep[..ps], &y_keep[ps + "的一个".len()..])) <= 0.0);

        // 3. Period 3-class
        let p_join = "我们做了一个。轻量级的分类器。";
        let ps = p_join.find('。').unwrap();
        assert_eq!(
            w.classify_period(&extract_period_features(&p_join[..ps], &p_join[ps + '。'.len_utf8()..])).0,
            PeriodAction::DeleteJoin
        );
        let p_comma = "像ShionType。ShionType的话主打极速离线。";
        let ps = p_comma.find('。').unwrap();
        assert_eq!(
            w.classify_period(&extract_period_features(&p_comma[..ps], &p_comma[ps + '。'.len_utf8()..])).0,
            PeriodAction::DowngradeToComma
        );
        let p_keep = "库存还剩一个。明天进货。";
        let ps = p_keep.find('。').unwrap();
        assert_eq!(
            w.classify_period(&extract_period_features(&p_keep[..ps], &p_keep[ps + '。'.len_utf8()..])).0,
            PeriodAction::Keep
        );

        // 4. Budui evaluative vs self-repair (including filler override)
        let b = active_brain();
        let eval_f = extract_budui_features(
            "明天开会的时间",
            false,
            &b.repair.evaluative_nouns_before_budui,
            &b.repair.conditional_cues,
        );
        assert!(w.score_budui_eval(&eval_f) > 0.0);
        let filler_override_f = extract_budui_features(
            "明天开会的时间",
            true,
            &b.repair.evaluative_nouns_before_budui,
            &b.repair.conditional_cues,
        );
        assert!(w.score_budui_eval(&filler_override_f) <= 0.0);
        let repair_f = extract_budui_features(
            "明天安排150人处理800件",
            false,
            &b.repair.evaluative_nouns_before_budui,
            &b.repair.conditional_cues,
        );
        assert!(w.score_budui_eval(&repair_f) <= 0.0);

        // 5. Discourse filler drop vs protected `说的，就是，`
        let d_drop = extract_discourse_features("我今天", "那个", "下午去北京", false);
        assert!(w.score_discourse_filler(&d_drop) > 0.0);
        let d_keep = extract_discourse_features("我说的", "就是", "这件事", false);
        assert!(w.score_discourse_filler(&d_keep) <= 0.0);

        // 6. Single CJK char bias flip changes decision without recompiling code
        let mut custom = w;
        custom.ranhou_drop[0] = -4.0;
        let orig_u14 = encode_q7_weights(&w.ranhou_drop);
        let custom_u14 = encode_q7_weights(&custom.ranhou_drop);
        assert_ne!(orig_u14.chars().next(), custom_u14.chars().next());
        assert_eq!(
            orig_u14.chars().skip(1).collect::<String>(),
            custom_u14.chars().skip(1).collect::<String>()
        );
        let f_drop = extract_ranhou_features(s_drop, s_drop.find("然后").unwrap(), s_drop.find("然后").unwrap() + "然后".len(), 1, false);
        assert!(custom.score_ranhou(&f_drop) <= 0.0);
    }

    #[test]
    fn mode_b_v3_shion_bin_and_u14_roundtrip_and_reject_tampering_and_bad_hmac() {
        let mut spec = ShionBrainSpec {
            pack_version: 3,
            pack_id: "test-unified-brain".to_string(),
            created_at_unix: 1_767_023_500,
            weights: ModeAWeights::default().to_named_map(),
            weights_u14: BTreeMap::new(),
            homophone_rules: vec![HomophoneRuleSpec {
                wrong: "旧片".to_string(),
                right: "纠偏".to_string(),
                scenario_id: 1,
                pos_strong: vec!["引擎".to_string(), "语音".to_string()],
                pos_weak: vec!["模型".to_string()],
                neg_cues: vec!["电影".to_string()],
                prev_char_block: String::new(),
                next_char_block: "子".to_string(),
                next_prefix_block: vec!["放映".to_string()],
                base_score: 0.4,
                scene_bonus_coding: 0.5,
                scene_penalty_doc: 0.0,
                allow_without_cue: false,
                disabled: false,
            }],
            translit_rules: vec![TranslitRuleSpec {
                alias: "希翁".to_string(),
                canonical: "Shion".to_string(),
                scenario_id: 2,
                pos_cues: vec!["语音".to_string()],
                neg_cues: vec![],
                prev_char_block: String::new(),
                next_char_block: String::new(),
                require_cue_or_coding: false,
                requires_ai_context: false,
                cloud_guard: false,
                space_cjk_on_replace: true,
                disabled: false,
            }],
            wordlists: BTreeMap::new(),
            kv_tables: BTreeMap::new(),
        };
        spec.wordlists
            .insert("repair.known_tools".to_string(), vec!["ShionType".to_string()]);
        spec.kv_tables.insert(
            "format.spoken_punct_cmds".to_string(),
            vec![("逗号".to_string(), "，".to_string())],
        );

        let key = b"shion-slow-loop-signing-key";
        let signed_bin = encode_pack_bin_signed(&spec, key).expect("encode signed bin");
        let signed_u14 = encode_pack_u14_signed(&spec, key).expect("encode signed u14");
        assert!(signed_bin.starts_with(&ENVELOPE_MAGIC));
        assert!(signed_u14.starts_with(SHION_U14_PREFIX));

        let decoded_bin = decode_pack_bin_verified(&signed_bin, Some(key)).expect("decode bin");
        let wrapped = wrap_u14_lines(&signed_u14, 16);
        let decoded_u14 = decode_pack_u14_verified(&wrapped, Some(key)).expect("decode u14");
        assert!(decoded_bin.signed && decoded_u14.signed);
        assert_eq!(decoded_bin.spec, spec);
        assert_eq!(decoded_u14.spec, spec);
        assert_eq!(decoded_bin.sha256_hex, decoded_u14.sha256_hex);

        assert!(decode_pack_bin_verified(&signed_bin, Some(b"wrong-key")).is_err());
        assert!(decode_pack_u14_verified(&wrapped, Some(b"wrong-key")).is_err());

        let unsigned_bin = encode_pack_bin(&spec).expect("encode unsigned bin");
        let unsigned_u14 = encode_pack_u14(&spec).expect("encode unsigned u14");
        assert!(decode_pack_bin_verified(&unsigned_bin, Some(key)).is_err());
        assert!(decode_pack_u14_verified(&unsigned_u14, Some(key)).is_err());

        // Single-byte flip in binary and single-char flip in U14 both fail integrity verification.
        let mut tampered_bin = unsigned_bin.clone();
        let mid_b = tampered_bin.len() / 2;
        tampered_bin[mid_b] ^= 0x01;
        assert!(decode_pack_bin(&tampered_bin).is_err());

        let mut chars: Vec<char> = unsigned_u14.chars().collect();
        let mid = SHION_U14_PREFIX.len() + 6;
        let orig = chars[mid] as u32;
        chars[mid] = char::from_u32(if orig == UNICODE_BASE {
            UNICODE_BASE + 1
        } else {
            orig - 1
        })
        .unwrap();
        let tampered: String = chars.into_iter().collect();
        assert!(decode_pack_u14(&tampered).is_err());
    }

    #[test]
    fn corrupted_truncated_and_incompatible_version_packs_rejected_with_clear_errors() {
        let valid_bin = SHION_BRAIN_BIN.to_vec();
        assert!(decode_pack_bin(&valid_bin).is_ok());

        // 1. Truncated header
        let err = decode_pack_bin(&valid_bin[..10]).unwrap_err();
        assert!(err.contains("truncated"), "unexpected err: {err}");

        // 2. Bad magic
        let mut bad_magic = valid_bin.clone();
        bad_magic[0] = b'X';
        let err = decode_pack_bin(&bad_magic).unwrap_err();
        assert!(err.contains("magic"), "unexpected err: {err}");

        // 3. Incompatible format versions (0 and 99)
        let mut v0 = valid_bin.clone();
        v0[4] = 0;
        let err = decode_pack_bin(&v0).unwrap_err();
        assert!(err.contains("unsupported") && err.contains("version"), "unexpected err: {err}");

        let mut v99 = valid_bin.clone();
        v99[4] = 99;
        let err = decode_pack_bin(&v99).unwrap_err();
        assert!(err.contains("unsupported") && err.contains("version"), "unexpected err: {err}");

        // 4. Unknown header flags
        let mut bad_flags = valid_bin.clone();
        bad_flags[5] |= 0x80;
        let err = decode_pack_bin(&bad_flags).unwrap_err();
        assert!(err.contains("flags"), "unexpected err: {err}");

        // 5. Truncated compressed body
        let err = decode_pack_bin(&valid_bin[..valid_bin.len() - 12]).unwrap_err();
        assert!(
            err.contains("deflate") || err.contains("length"),
            "unexpected err: {err}"
        );

        // 6. Corrupted checksum byte
        let mut bad_sum = valid_bin.clone();
        bad_sum[10] ^= 0xFF;
        let err = decode_pack_bin(&bad_sum).unwrap_err();
        assert!(err.contains("checksum"), "unexpected err: {err}");

        // 7. Mismatched raw_len header
        let mut bad_len = valid_bin.clone();
        bad_len[6] ^= 0x01;
        let err = decode_pack_bin(&bad_len).unwrap_err();
        assert!(err.contains("length"), "unexpected err: {err}");

        // 8. Auto-detect rejects random garbage
        let err = decode_pack_auto_verified(b"not a valid pack", None).unwrap_err();
        assert!(err.contains("unrecognized"), "unexpected err: {err}");
    }

    #[test]
    fn json_weight_key_reordering_produces_bit_exact_identical_binary_and_rejects_bad_features() {
        let json_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/shion_brain.json");
        let json_text = fs::read_to_string(&json_path).expect("read shion_brain.json");
        let canonical: ShionBrainSpec = serde_json::from_str(&json_text).expect("parse json");

        // Build a JSON where every weight head's keys are reversed alphabetically.
        let mut val: serde_json::Value = serde_json::from_str(&json_text).unwrap();
        let weights_obj = val.get_mut("weights").unwrap().as_object_mut().unwrap();
        let mut reversed_heads = serde_json::Map::new();
        let head_keys: Vec<String> = weights_obj.keys().rev().cloned().collect();
        for hk in head_keys {
            let feats = weights_obj.get(&hk).unwrap().as_object().unwrap();
            let mut rev_feats = serde_json::Map::new();
            for fk in feats.keys().rev() {
                rev_feats.insert(fk.clone(), feats.get(fk).unwrap().clone());
            }
            reversed_heads.insert(hk, serde_json::Value::Object(rev_feats));
        }
        val["weights"] = serde_json::Value::Object(reversed_heads);

        let reordered_json = serde_json::to_string(&val).unwrap();
        let reordered: ShionBrainSpec = serde_json::from_str(&reordered_json).unwrap();

        let bin_a = encode_pack_bin(&canonical).expect("encode canonical");
        let bin_b = encode_pack_bin(&reordered).expect("encode reordered");
        assert_eq!(bin_a, bin_b, "JSON key order must never affect encoded binary bytes");

        // Reject unknown/typo feature name.
        let mut bad_unknown = canonical.clone();
        bad_unknown
            .weights
            .get_mut(KEY_W_RANHOU_DROP)
            .unwrap()
            .insert("nonexistent_feature_typo".to_string(), 1.0);
        let err = encode_pack_bin(&bad_unknown).unwrap_err();
        assert!(err.contains("unknown feature"), "unexpected err: {err}");

        // Reject missing required feature.
        let mut bad_missing = canonical.clone();
        bad_missing
            .weights
            .get_mut(KEY_W_RANHOU_DROP)
            .unwrap()
            .remove("has_chrono_seq");
        let err = encode_pack_bin(&bad_missing).unwrap_err();
        assert!(err.contains("missing required feature"), "unexpected err: {err}");

        // Reject out-of-range weight.
        let mut bad_range = canonical.clone();
        bad_range
            .weights
            .get_mut(KEY_W_RANHOU_DROP)
            .unwrap()
            .insert("bias".to_string(), 9.9);
        let err = encode_pack_bin(&bad_range).unwrap_err();
        assert!(err.contains("outside q7 range"), "unexpected err: {err}");
    }

    fn with_thread_local_overlay<F: FnOnce()>(overlay: &ShionBrainSpec, f: F) {
        let base = builtin_brain_spec();
        let loaded = Arc::new(ShionBrain::from_specs(base, Some(overlay), false, None));
        TEST_BRAIN_OVERRIDE.with(|cell| *cell.borrow_mut() = Some(loaded));
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                TEST_BRAIN_OVERRIDE.with(|cell| *cell.borrow_mut() = None);
            }
        }
        let _reset = Reset;
        f();
    }

    #[test]
    fn personal_overlay_hot_reloads_rules_wordlists_and_mode_a_weights_isolated() {
        let mut conservative = ModeAWeights::default();
        conservative.ranhou_drop[0] = -5.0;

        // Also verifies legacy `weights_u14`-only personal overlays continue to work seamlessly.
        let mut overlay = ShionBrainSpec {
            pack_version: 3,
            pack_id: "isolated-unified-test".to_string(),
            created_at_unix: 1_767_023_600,
            weights: BTreeMap::new(),
            weights_u14: BTreeMap::from([(
                KEY_W_RANHOU_DROP.to_string(),
                encode_q7_weights(&conservative.ranhou_drop),
            )]),
            homophone_rules: vec![
                HomophoneRuleSpec {
                    wrong: "旧片".to_string(),
                    right: "纠偏".to_string(),
                    scenario_id: 1,
                    pos_strong: vec!["引擎".to_string(), "语音".to_string()],
                    pos_weak: vec!["大小".to_string()],
                    neg_cues: vec!["电影".to_string()],
                    prev_char_block: String::new(),
                    next_char_block: String::new(),
                    next_prefix_block: vec![],
                    base_score: 0.2,
                    scene_bonus_coding: 0.4,
                    scene_penalty_doc: 0.0,
                    allow_without_cue: false,
                    disabled: false,
                },
                HomophoneRuleSpec {
                    wrong: "排版".to_string(),
                    right: "排班".to_string(),
                    scenario_id: 1,
                    pos_strong: vec![],
                    pos_weak: vec![],
                    neg_cues: vec![],
                    prev_char_block: String::new(),
                    next_char_block: String::new(),
                    next_prefix_block: vec![],
                    base_score: 0.0,
                    scene_bonus_coding: 0.0,
                    scene_penalty_doc: 0.0,
                    allow_without_cue: false,
                    disabled: true,
                },
            ],
            translit_rules: vec![],
            wordlists: BTreeMap::from([
                ("phonetic.spaced_acronyms".to_string(), vec!["U14".to_string()]),
                ("repair.known_tools".to_string(), vec!["ShionLab".to_string()]),
            ]),
            kv_tables: BTreeMap::new(),
        };

        // Baseline checks
        let before_ranhou = CorrectionEngine::run(&CorrectionInput::for_dictation(
            "做完测试之后，然后把报告发到群里。",
            true,
            None,
            &[],
            None,
        ));
        assert!(!before_ranhou.text.contains("然后"), "got {}", before_ranhou.text);

        with_thread_local_overlay(&overlay, || {
            let after_lex = CorrectionEngine::run(&CorrectionInput::for_dictation(
                "告诉下我这个旧片引擎目前的大小是多少？",
                true,
                None,
                &[],
                None,
            ));
            assert!(after_lex.text.contains("纠偏引擎"), "got {}", after_lex.text);

            let after_ranhou = CorrectionEngine::run(&CorrectionInput::for_dictation(
                "做完测试之后，然后把报告发到群里。",
                true,
                None,
                &[],
                None,
            ));
            assert!(
                after_ranhou.text.contains("然后"),
                "Mode-A hot-reloaded bias shift should preserve 然后: {}",
                after_ranhou.text
            );

            // Personal wordlist addition (`repair.known_tools += ShionLab`) hot-reloads Stage 3!
            let after_tool = CorrectionEngine::run(&CorrectionInput::for_dictation(
                "我们用Cursor跑实验，不对，ShionLab",
                true,
                None,
                &[],
                None,
            ));
            assert!(after_tool.text.contains("ShionLab"), "got {}", after_tool.text);

            // Tombstone suppresses built-in `排版 -> 排班`.
            let disabled_check = CorrectionEngine::run(&CorrectionInput::for_dictation(
                "明天车间人员排版需要重新确认。",
                true,
                None,
                &[],
                None,
            ));
            assert!(disabled_check.text.contains("人员排版"), "got {}", disabled_check.text);
        });

        overlay.pack_version = 4;
        assert_eq!(overlay.pack_version, 4);
    }

    #[test]
    fn disk_personal_bin_and_u14_hot_reload_export_and_corrupt_fallback() {
        let _guard = RUNTIME_PACK_TEST_LOCK.lock().unwrap();
        let tmp_dir = std::env::temp_dir().join(format!(
            "shion_brain_disk_hot_reload_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);

        let personal = ShionBrainSpec {
            pack_version: 3,
            pack_id: "user-personal-brain".to_string(),
            created_at_unix: 1_767_023_700,
            weights: BTreeMap::new(),
            weights_u14: BTreeMap::new(),
            homophone_rules: vec![HomophoneRuleSpec {
                wrong: "旧片".to_string(),
                right: "纠偏".to_string(),
                scenario_id: 1,
                pos_strong: vec!["引擎".to_string(), "语音".to_string()],
                pos_weak: vec![],
                neg_cues: vec!["电影".to_string()],
                prev_char_block: String::new(),
                next_char_block: String::new(),
                next_prefix_block: vec![],
                base_score: 0.2,
                scene_bonus_coding: 0.4,
                scene_penalty_doc: 0.0,
                allow_without_cue: false,
                disabled: false,
            }],
            translit_rules: vec![],
            wordlists: BTreeMap::new(),
            kv_tables: BTreeMap::new(),
        };

        // 1. Apply legacy U14 personal pack and export both U14 & Binary.
        let personal_u14 = encode_pack_u14(&personal).expect("encode personal u14");
        let st = apply_personal_pack_u14(&tmp_dir, &personal_u14).expect("apply personal.u14");
        assert!(st.has_personal_overlay);
        assert_eq!(st.builtin_format, "bin");
        assert_eq!(st.personal_pack_id.as_deref(), Some("user-personal-brain"));
        assert!(hl_packs_dir(&tmp_dir).join(PERSONAL_PACK_FILENAME).exists());

        let exported_u14 = export_active_pack_u14(false).expect("export personal u14");
        let exported_bin = export_active_pack_bin(false).expect("export personal bin");
        assert_eq!(decode_pack_u14(&exported_u14).unwrap().spec, personal);
        assert_eq!(decode_pack_bin(&exported_bin).unwrap().spec, personal);

        // 2. Apply binary personal pack and verify seamless reload.
        let st_bin = apply_personal_pack_bin(&tmp_dir, &exported_bin).expect("apply personal.bin");
        assert!(st_bin.has_personal_overlay);
        assert!(hl_packs_dir(&tmp_dir).join(PERSONAL_PACK_BIN_FILENAME).exists());
        assert!(!hl_packs_dir(&tmp_dir).join(PERSONAL_PACK_FILENAME).exists());

        // 3. Corrupt binary file on disk produces clear warning and safely falls back.
        fs::write(
            hl_packs_dir(&tmp_dir).join(PERSONAL_PACK_BIN_FILENAME),
            b"SHU1\x63\x01truncated",
        )
        .unwrap();
        let fallback_bin = init_runtime_packs(&tmp_dir);
        assert!(!fallback_bin.has_personal_overlay);
        assert!(fallback_bin
            .last_warning
            .as_deref()
            .is_some_and(|w| w.contains("personal.bin") && w.contains("truncated")));

        let _ = clear_personal_pack(&tmp_dir).expect("clear personal bin");

        // 4. Corrupt U14 file on disk produces warning and safely falls back.
        fs::write(
            hl_packs_dir(&tmp_dir).join(PERSONAL_PACK_FILENAME),
            "SHION1:一二三四五六",
        )
        .unwrap();
        let fallback = init_runtime_packs(&tmp_dir);
        assert!(!fallback.has_personal_overlay);
        assert!(fallback.last_warning.is_some());

        let cleared = clear_personal_pack(&tmp_dir).expect("clear personal");
        assert!(!cleared.has_personal_overlay);
        let _ = fs::remove_dir_all(&tmp_dir);
        set_eval_pack_override(None);
    }

    #[test]
    fn builtin_shion_brain_bin_matches_json_and_u14_across_all_104_weights_and_rules() {
        let json_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/shion_brain.json");
        let json_text = fs::read_to_string(&json_path)
            .expect("canonical src-tauri/assets/shion_brain.json must exist");
        let json_spec: ShionBrainSpec =
            serde_json::from_str(&json_text).expect("parse shion_brain.json");

        // Ensure canonical JSON uses readable named `weights` and no opaque `weights_u14`.
        assert_eq!(json_spec.weights.len(), 7);
        assert!(json_spec.weights_u14.is_empty());

        let decoded_bin = decode_pack_bin(SHION_BRAIN_BIN).expect("decode embedded shion_brain.bin");
        let exported_u14 = encode_pack_u14(&json_spec).expect("export U14 from JSON");
        let decoded_u14 = decode_pack_u14(&exported_u14).expect("decode exported U14");

        assert_eq!(decoded_bin.spec, json_spec);
        assert_eq!(decoded_u14.spec, json_spec);
        assert_eq!(decoded_bin.sha256_hex, decoded_u14.sha256_hex);
        assert_eq!(
            ModeAWeights::from_spec(&decoded_bin.spec).unwrap(),
            ModeAWeights::from_spec(&decoded_u14.spec).unwrap()
        );
        assert_eq!(
            ModeAWeights::from_spec(&decoded_bin.spec).unwrap(),
            ModeAWeights::default()
        );

        // Verify all 104 parameters exist by name across all 7 heads.
        let total_params: usize = decoded_bin.spec.weights.values().map(BTreeMap::len).sum();
        assert_eq!(total_params, 104);
        assert_eq!(decoded_bin.spec.homophone_rules.len(), 34);
        assert_eq!(decoded_bin.spec.translit_rules.len(), 107);
        assert_eq!(decoded_bin.spec.wordlists.len(), 64);
        assert_eq!(decoded_bin.spec.kv_tables.len(), 1);
        assert!(
            SHION_BRAIN_BIN.len() < decoded_u14.u14_utf8_bytes,
            "embedded binary ({} B) must be smaller than U14 UTF-8 ({} B)",
            SHION_BRAIN_BIN.len(),
            decoded_u14.u14_utf8_bytes
        );
    }

    #[test]
    fn builtin_override_version_gate_rejects_stale_and_accepts_newer_bin_and_u14() {
        let _guard = RUNTIME_PACK_TEST_LOCK.lock().unwrap();
        let tmp_dir = std::env::temp_dir().join(format!(
            "shion_brain_override_gate_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);
        let packs_dir = hl_packs_dir(&tmp_dir);
        fs::create_dir_all(&packs_dir).unwrap();

        let mut stale = builtin_brain_spec().clone();
        stale.pack_version = 0;
        let stale_bin = encode_pack_bin(&stale).unwrap();
        fs::write(packs_dir.join(BRAIN_OVERRIDE_BIN_FILENAME), stale_bin).unwrap();
        let st_stale = init_runtime_packs(&tmp_dir);
        assert!(!st_stale.has_builtin_override);
        assert!(st_stale
            .last_warning
            .as_deref()
            .is_some_and(|w| w.contains("stale")));

        let mut newer = builtin_brain_spec().clone();
        newer.pack_version = builtin_brain_spec().pack_version + 1;
        newer.pack_id = "shion-brain-ota-v4".to_string();
        let newer_bin = encode_pack_bin(&newer).unwrap();
        fs::write(packs_dir.join(BRAIN_OVERRIDE_BIN_FILENAME), newer_bin).unwrap();
        let st_newer = init_runtime_packs(&tmp_dir);
        assert!(st_newer.has_builtin_override);
        assert_eq!(st_newer.active_pack_id, "shion-brain-ota-v4");
        assert_eq!(st_newer.base_version, newer.pack_version);

        // Removing .bin and placing legacy .u14 override also works seamlessly.
        fs::remove_file(packs_dir.join(BRAIN_OVERRIDE_BIN_FILENAME)).unwrap();
        newer.pack_id = "shion-brain-ota-v4-u14".to_string();
        let newer_u14 = encode_pack_u14(&newer).unwrap();
        fs::write(packs_dir.join(BRAIN_OVERRIDE_FILENAME), newer_u14).unwrap();
        let st_u14 = init_runtime_packs(&tmp_dir);
        assert!(st_u14.has_builtin_override);
        assert_eq!(st_u14.active_pack_id, "shion-brain-ota-v4-u14");

        let _ = fs::remove_dir_all(&tmp_dir);
        set_eval_pack_override(None);
    }
}
