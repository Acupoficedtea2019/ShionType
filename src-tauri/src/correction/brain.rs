//! Unified ShionType Unicode Brain (`SHION-U14` v3 + Mode-A Direct-Read Linear Scorers).
//!
//! Consolidates ALL declarative knowledge across all 6 stages of the pure-code HL correction engine
//! AND all 7 Mode-A quantized linear weight heads into ONE single Unicode-encoded brain pack
//! (`src-tauri/src/correction/shion_brain_u14.rs`, compiled from `src-tauri/assets/shion_brain.json`).
//!
//! - **Mode A (Direct-Read O(1) Weights)**: 2 quantized `q7` floats (`[-6.4, +6.3]`, step `0.1`)
//!   packed per safe BMP CJK character (`U+4E00..=U+8DFF`), decoded directly with zero decompression:
//!   - `lexicon_scoring`  ( 8w =  4 chars)
//!   - `ranhou_drop`      (16w =  8 chars)
//!   - `yige_drop`        (16w =  8 chars)
//!   - `period_join`      (16w =  8 chars)
//!   - `period_comma`     (16w =  8 chars)
//!   - `budui_eval`       (16w =  8 chars)
//!   - `discourse_filler` (16w =  8 chars)
//!   Total: 104 quantized weights = 52 CJK characters (156 B UTF-8 / 104 B UTF-16).
//! - **Mode B (`SHION1:` v3 CJK-14bit Pack)**: Shared deduplicated string pool across all 64
//!   wordlists, 34 homophone rules, 107 transliteration rules, `kv_tables`, and `weights_u14`,
//!   compressed with pure-Rust Deflate, verified with SHA-256 + optional HMAC-SHA256, and mapped
//!   14 bits/char into `U+4E00..=U+8DFF`.
//! - **Runtime Store**: Decoded ONCE at startup/hot-reload into pre-indexed typed fields on
//!   [`ShionBrain`] behind `RwLock<Arc<ShionBrain>>`, guaranteeing zero per-utterance decode cost
//!   and zero `HashMap` lookups in inner loops.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::correction::shion_brain_u14::SHION_BRAIN_U14;

/// Safe BMP CJK Unified Ideographs block (`U+4E00..=U+8DFF`, 16,384 printable characters).
/// Each character encodes exactly 14 bits with zero escape/surrogate/whitespace issues.
pub const UNICODE_BASE: u32 = 0x4E00;
pub const UNICODE_RADIX: u32 = 16_384; // 2^14
pub const SHION_U14_PREFIX: &str = "SHION1:";

const ENVELOPE_MAGIC: [u8; 4] = *b"SHU1";
const FORMAT_VERSION: u8 = 3;
const FLAG_DEFLATE: u8 = 0x01;
const FLAG_HMAC_SHA256: u8 = 0x02;
const MAX_U14_CHARS: usize = 250_000;
const MAX_RAW_PAYLOAD_BYTES: usize = 8 * 1024 * 1024;
const CHECKSUM_LEN: usize = 8;
const HMAC_SIG_LEN: usize = 32;

const HL_PACKS_DIR_NAME: &str = "hl_packs";
const BRAIN_OVERRIDE_FILENAME: &str = "shion_brain_override.u14";
const LEGACY_BUILTIN_OVERRIDE_FILENAME: &str = "builtin_override.u14";
const PERSONAL_PACK_FILENAME: &str = "personal.u14";

pub const HEAD_DIM: usize = 16;
pub const HEAD_U14_CHARS: usize = HEAD_DIM / 2; // 8 CJK chars per 16-dim linear head

pub const KEY_W_LEXICON_SCORING: &str = "lexicon_scoring";
pub const KEY_W_RANHOU_DROP: &str = "ranhou_drop";
pub const KEY_W_YIGE_DROP: &str = "yige_drop";
pub const KEY_W_PERIOD_JOIN: &str = "period_join";
pub const KEY_W_PERIOD_COMMA: &str = "period_comma";
pub const KEY_W_BUDUI_EVAL: &str = "budui_eval";
pub const KEY_W_DISCOURSE_FILLER: &str = "discourse_filler";

/// Default Mode-A Unicode weight heads trained via closed-form weighted Ridge Regression
/// (`python3 scripts/hl_train_shion_brain.py --write-json src-tauri/assets/shion_brain.json`,
/// 100.0% train & 100.0% 5-fold CV accuracy, 0 FP across all 6 linear heads).
pub const DEFAULT_LEXICON_SCORING_U14: &str = "湏硊艖燞";
pub const DEFAULT_RANHOU_DROP_U14: &str = "渳枾聗牆煜罉弫祆";
pub const DEFAULT_YIGE_DROP_U14: &str = "氿渫柇癍瓌潇擀湀";
pub const DEFAULT_PERIOD_JOIN_U14: &str = "搻蛁渏湀湀湀湀湰";
pub const DEFAULT_PERIOD_COMMA_U14: &str = "攻沼潀菩淀藀派虂";
pub const DEFAULT_BUDUI_EVAL_U14: &str = "抾烂癗湏歀溾荟秀";
pub const DEFAULT_DISCOURSE_FILLER_U14: &str = "毇樾涽泈渷拇窿牁";

type HmacSha256 = Hmac<Sha256>;

// ---------------------------------------------------------------------------
// Mode A: Direct-Read Quantized Unicode Weight Codec (Zero-Decompression O(1))
// ---------------------------------------------------------------------------

/// Quantizes a float in `[-6.4, +6.3]` at exact `0.1` step into a 7-bit unsigned integer (`0..=127`).
#[inline(always)]
pub fn quantize_q7(value: f32) -> u8 {
    let scaled = (value * 10.0).round() as i32;
    (scaled.clamp(-64, 63) + 64) as u8
}

/// Dequantizes a 7-bit unsigned integer (`0..=127`) back to an exact IEEE-754 `f32` (`[-6.4, +6.3]`).
/// Dividing by `10.0` (instead of multiplying by `0.1`) guarantees exact bit-for-bit equality with
/// Rust decimal literals like `0.7_f32`, `1.5_f32`, `2.2_f32`, `3.5_f32`.
#[inline(always)]
pub fn dequantize_q7(q: u8) -> f32 {
    ((q.min(127) as i32) - 64) as f32 / 10.0
}

/// Packs two `q7` quantized weights directly into a single BMP CJK character (`U+4E00..=U+8DFF`).
#[inline(always)]
pub fn pack_q7_pair(a: f32, b: f32) -> char {
    let qa = (quantize_q7(a) & 0x7F) as u32;
    let qb = (quantize_q7(b) & 0x7F) as u32;
    char::from_u32(UNICODE_BASE + ((qa << 7) | qb)).expect("14-bit CJK codepoint is always valid")
}

/// Unpacks a single BMP CJK weight character into two exact `f32` weights in O(1).
#[inline(always)]
pub fn unpack_q7_pair(ch: char) -> Result<(f32, f32), String> {
    let cp = ch as u32;
    if cp < UNICODE_BASE || cp >= UNICODE_BASE + UNICODE_RADIX {
        return Err(format!(
            "character '{}' (U+{cp:04X}) is outside SHION-U14 weight range U+4E00..=U+8DFF",
            ch
        ));
    }
    let v = cp - UNICODE_BASE;
    let qa = ((v >> 7) & 0x7F) as u8;
    let qb = (v & 0x7F) as u8;
    Ok((dequantize_q7(qa), dequantize_q7(qb)))
}

/// Encodes an arbitrary slice of weights directly into a compact Mode-A CJK Unicode string
/// (2 weights per character, zero compression overhead).
pub fn encode_q7_weights(weights: &[f32]) -> String {
    let mut out = String::with_capacity((weights.len().div_ceil(2)) * 3);
    let mut i = 0;
    while i < weights.len() {
        let a = weights[i];
        let b = weights.get(i + 1).copied().unwrap_or(0.0);
        out.push(pack_q7_pair(a, b));
        i += 2;
    }
    out
}

/// Decodes `expected_count` Mode-A weights directly from a CJK Unicode string in O(N) with zero decompression.
pub fn decode_q7_weights(encoded: &str, expected_count: usize) -> Result<Vec<f32>, String> {
    let chars: Vec<char> = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    let needed_chars = expected_count.div_ceil(2);
    if chars.len() < needed_chars {
        return Err(format!(
            "Mode-A weight string too short: need {} chars for {} weights, got {}",
            needed_chars,
            expected_count,
            chars.len()
        ));
    }
    let mut out = Vec::with_capacity(expected_count);
    for ch in chars.into_iter().take(needed_chars) {
        let (a, b) = unpack_q7_pair(ch)?;
        out.push(a);
        if out.len() < expected_count {
            out.push(b);
        }
    }
    Ok(out)
}

fn decode_head16_u14(encoded: &str, head_name: &str) -> Result<[f32; HEAD_DIM], String> {
    let non_ws = encoded.chars().filter(|c| !c.is_whitespace()).count();
    if non_ws != HEAD_U14_CHARS {
        return Err(format!(
            "Mode-A weight head '{head_name}' must have exactly {HEAD_U14_CHARS} CJK chars, got {non_ws}"
        ));
    }
    let v = decode_q7_weights(encoded, HEAD_DIM)?;
    let mut arr = [0.0f32; HEAD_DIM];
    arr.copy_from_slice(&v);
    Ok(arr)
}

/// Global scoring thresholds/weights for Stage-2 phonetic & transliteration matching.
/// Serialized directly as a 4-character Mode-A Unicode weight string (`lexicon_scoring`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScoringWeights {
    pub keep_score: f32,
    pub homophone_accept_score: f32,
    pub pos_strong_weight: f32,
    pub pos_weak_weight: f32,
    pub neg_cue_weight: f32,
    pub workforce_app_bonus: f32,
    pub paiban_plan_bonus: f32,
    pub translit_base_score: f32,
}

impl Default for ScoringWeights {
    fn default() -> Self {
        Self::from_unicode_u14(DEFAULT_LEXICON_SCORING_U14)
            .expect("DEFAULT_LEXICON_SCORING_U14 must always decode cleanly")
    }
}

impl ScoringWeights {
    pub const WEIGHT_COUNT: usize = 8;

    pub fn to_array(&self) -> [f32; Self::WEIGHT_COUNT] {
        [
            self.keep_score,
            self.homophone_accept_score,
            self.pos_strong_weight,
            self.pos_weak_weight,
            self.neg_cue_weight,
            self.workforce_app_bonus,
            self.paiban_plan_bonus,
            self.translit_base_score,
        ]
    }

    pub fn to_unicode_u14(&self) -> String {
        encode_q7_weights(&self.to_array())
    }

    pub fn from_unicode_u14(encoded: &str) -> Result<Self, String> {
        let non_ws = encoded.chars().filter(|c| !c.is_whitespace()).count();
        if non_ws != 4 {
            return Err(format!(
                "lexicon_scoring weight string must have exactly 4 CJK chars, got {non_ws}"
            ));
        }
        let w = decode_q7_weights(encoded, Self::WEIGHT_COUNT)?;
        Ok(Self {
            keep_score: w[0],
            homophone_accept_score: w[1],
            pos_strong_weight: w[2],
            pos_weak_weight: w[3],
            neg_cue_weight: w[4],
            workforce_app_bonus: w[5],
            paiban_plan_bonus: w[6],
            translit_base_score: w[7],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodAction {
    Keep,
    DowngradeToComma,
    DeleteJoin,
}

/// All 7 decoded Mode-A direct-read weight heads (104 quantized weights = 52 CJK chars).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModeAWeights {
    pub lexicon_scoring: ScoringWeights,
    pub ranhou_drop: [f32; HEAD_DIM],
    pub yige_drop: [f32; HEAD_DIM],
    pub period_join: [f32; HEAD_DIM],
    pub period_comma: [f32; HEAD_DIM],
    pub budui_eval: [f32; HEAD_DIM],
    pub discourse_filler: [f32; HEAD_DIM],
}

impl Default for ModeAWeights {
    fn default() -> Self {
        Self {
            lexicon_scoring: ScoringWeights::default(),
            ranhou_drop: decode_head16_u14(DEFAULT_RANHOU_DROP_U14, KEY_W_RANHOU_DROP)
                .expect("default ranhou_drop"),
            yige_drop: decode_head16_u14(DEFAULT_YIGE_DROP_U14, KEY_W_YIGE_DROP)
                .expect("default yige_drop"),
            period_join: decode_head16_u14(DEFAULT_PERIOD_JOIN_U14, KEY_W_PERIOD_JOIN)
                .expect("default period_join"),
            period_comma: decode_head16_u14(DEFAULT_PERIOD_COMMA_U14, KEY_W_PERIOD_COMMA)
                .expect("default period_comma"),
            budui_eval: decode_head16_u14(DEFAULT_BUDUI_EVAL_U14, KEY_W_BUDUI_EVAL)
                .expect("default budui_eval"),
            discourse_filler: decode_head16_u14(
                DEFAULT_DISCOURSE_FILLER_U14,
                KEY_W_DISCOURSE_FILLER,
            )
            .expect("default discourse_filler"),
        }
    }
}

impl ModeAWeights {
    pub fn from_map(map: &BTreeMap<String, String>) -> Result<Self, String> {
        let mut out = Self::default();
        if let Some(s) = map.get(KEY_W_LEXICON_SCORING) {
            out.lexicon_scoring = ScoringWeights::from_unicode_u14(s)?;
        }
        if let Some(s) = map.get(KEY_W_RANHOU_DROP) {
            out.ranhou_drop = decode_head16_u14(s, KEY_W_RANHOU_DROP)?;
        }
        if let Some(s) = map.get(KEY_W_YIGE_DROP) {
            out.yige_drop = decode_head16_u14(s, KEY_W_YIGE_DROP)?;
        }
        if let Some(s) = map.get(KEY_W_PERIOD_JOIN) {
            out.period_join = decode_head16_u14(s, KEY_W_PERIOD_JOIN)?;
        }
        if let Some(s) = map.get(KEY_W_PERIOD_COMMA) {
            out.period_comma = decode_head16_u14(s, KEY_W_PERIOD_COMMA)?;
        }
        if let Some(s) = map.get(KEY_W_BUDUI_EVAL) {
            out.budui_eval = decode_head16_u14(s, KEY_W_BUDUI_EVAL)?;
        }
        if let Some(s) = map.get(KEY_W_DISCOURSE_FILLER) {
            out.discourse_filler = decode_head16_u14(s, KEY_W_DISCOURSE_FILLER)?;
        }
        Ok(out)
    }

    pub fn to_map(&self) -> BTreeMap<String, String> {
        let mut m = BTreeMap::new();
        m.insert(
            KEY_W_LEXICON_SCORING.to_string(),
            self.lexicon_scoring.to_unicode_u14(),
        );
        m.insert(
            KEY_W_RANHOU_DROP.to_string(),
            encode_q7_weights(&self.ranhou_drop),
        );
        m.insert(
            KEY_W_YIGE_DROP.to_string(),
            encode_q7_weights(&self.yige_drop),
        );
        m.insert(
            KEY_W_PERIOD_JOIN.to_string(),
            encode_q7_weights(&self.period_join),
        );
        m.insert(
            KEY_W_PERIOD_COMMA.to_string(),
            encode_q7_weights(&self.period_comma),
        );
        m.insert(
            KEY_W_BUDUI_EVAL.to_string(),
            encode_q7_weights(&self.budui_eval),
        );
        m.insert(
            KEY_W_DISCOURSE_FILLER.to_string(),
            encode_q7_weights(&self.discourse_filler),
        );
        m
    }

    /// Concatenated 32-char legacy disfluency ribbon (`ranhou` + `yige` + `period_join` + `period_comma`).
    pub fn disfluency_ribbon_u14(&self) -> String {
        let mut s = String::with_capacity(32 * 3);
        s.push_str(&encode_q7_weights(&self.ranhou_drop));
        s.push_str(&encode_q7_weights(&self.yige_drop));
        s.push_str(&encode_q7_weights(&self.period_join));
        s.push_str(&encode_q7_weights(&self.period_comma));
        s
    }

    /// Concatenated 52-char ribbon of ALL 7 Mode-A heads (104 quantized weights).
    pub fn full_ribbon_u14(&self) -> String {
        let mut s = String::with_capacity(52 * 3);
        s.push_str(&self.lexicon_scoring.to_unicode_u14());
        s.push_str(&encode_q7_weights(&self.ranhou_drop));
        s.push_str(&encode_q7_weights(&self.yige_drop));
        s.push_str(&encode_q7_weights(&self.period_join));
        s.push_str(&encode_q7_weights(&self.period_comma));
        s.push_str(&encode_q7_weights(&self.budui_eval));
        s.push_str(&encode_q7_weights(&self.discourse_filler));
        s
    }

    #[inline(always)]
    pub fn score_ranhou(&self, feats: &[f32; HEAD_DIM]) -> f32 {
        dot16(feats, &self.ranhou_drop)
    }

    #[inline(always)]
    pub fn score_yige(&self, feats: &[f32; HEAD_DIM]) -> f32 {
        dot16(feats, &self.yige_drop)
    }

    #[inline(always)]
    pub fn classify_period(&self, feats: &[f32; HEAD_DIM]) -> (PeriodAction, f32, f32) {
        let s_join = dot16(feats, &self.period_join);
        let s_comma = dot16(feats, &self.period_comma);
        if s_join > 0.0 && s_join >= s_comma {
            (PeriodAction::DeleteJoin, s_join, s_comma)
        } else if s_comma > 0.0 {
            (PeriodAction::DowngradeToComma, s_join, s_comma)
        } else {
            (PeriodAction::Keep, s_join, s_comma)
        }
    }

    #[inline(always)]
    pub fn score_budui_eval(&self, feats: &[f32; HEAD_DIM]) -> f32 {
        dot16(feats, &self.budui_eval)
    }

    #[inline(always)]
    pub fn score_discourse_filler(&self, feats: &[f32; HEAD_DIM]) -> f32 {
        dot16(feats, &self.discourse_filler)
    }
}

#[inline(always)]
fn dot16(a: &[f32; HEAD_DIM], b: &[f32; HEAD_DIM]) -> f32 {
    let mut sum = 0.0f32;
    let mut i = 0usize;
    while i < HEAD_DIM {
        sum += a[i] * b[i];
        i += 1;
    }
    sum
}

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
// Unified Declarative Brain Schema (Auditable JSON <-> Binary v3 <-> SHION1:)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HomophoneRuleSpec {
    pub wrong: String,
    pub right: String,
    #[serde(default = "default_scenario_1")]
    pub scenario_id: u8,
    #[serde(default)]
    pub pos_strong: Vec<String>,
    #[serde(default)]
    pub pos_weak: Vec<String>,
    #[serde(default)]
    pub neg_cues: Vec<String>,
    #[serde(default)]
    pub prev_char_block: String,
    #[serde(default)]
    pub next_char_block: String,
    #[serde(default)]
    pub next_prefix_block: Vec<String>,
    #[serde(default)]
    pub base_score: f32,
    #[serde(default)]
    pub scene_bonus_coding: f32,
    #[serde(default)]
    pub scene_penalty_doc: f32,
    #[serde(default)]
    pub allow_without_cue: bool,
    /// When `true` in a personal/overlay pack, disables matching built-in rule(s).
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

impl HomophoneRuleSpec {
    /// Encodes this rule's 4 numeric/flag parameters into 2 Mode-A CJK characters.
    pub fn weights_to_unicode_u14(&self) -> String {
        let c1 = pack_q7_pair(self.base_score, self.scene_bonus_coding);
        let flag_q = if self.allow_without_cue { 1u32 } else { 0u32 };
        let doc_q = (quantize_q7(self.scene_penalty_doc) & 0x7F) as u32;
        let c2 = char::from_u32(UNICODE_BASE + ((doc_q << 7) | flag_q))
            .expect("14-bit CJK codepoint is always valid");
        let mut s = String::with_capacity(6);
        s.push(c1);
        s.push(c2);
        s
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranslitRuleSpec {
    pub alias: String,
    pub canonical: String,
    #[serde(default = "default_scenario_3")]
    pub scenario_id: u8,
    #[serde(default)]
    pub pos_cues: Vec<String>,
    #[serde(default)]
    pub neg_cues: Vec<String>,
    #[serde(default)]
    pub prev_char_block: String,
    #[serde(default)]
    pub next_char_block: String,
    #[serde(default)]
    pub require_cue_or_coding: bool,
    #[serde(default)]
    pub requires_ai_context: bool,
    #[serde(default)]
    pub cloud_guard: bool,
    #[serde(default)]
    pub space_cjk_on_replace: bool,
    /// When `true` in a personal/overlay pack, disables matching built-in rule(s).
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
}

/// Complete declarative specification for ALL 6 stages + ALL 7 Mode-A weight heads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShionBrainSpec {
    #[serde(default = "default_pack_version")]
    pub pack_version: u16,
    #[serde(default = "default_pack_id")]
    pub pack_id: String,
    #[serde(default)]
    pub created_at_unix: u64,
    /// Named Mode-A direct-read CJK weight strings (`lexicon_scoring`, `ranhou_drop`,
    /// `yige_drop`, `period_join`, `period_comma`, `budui_eval`, `discourse_filler`).
    #[serde(default)]
    pub weights_u14: BTreeMap<String, String>,
    #[serde(default)]
    pub homophone_rules: Vec<HomophoneRuleSpec>,
    #[serde(default)]
    pub translit_rules: Vec<TranslitRuleSpec>,
    /// Named ordered wordlists across all stages (`protection.*`, `phonetic.*`, `repair.*`,
    /// `disfluency.*`, `format.*`), deduplicated through one shared string pool.
    #[serde(default)]
    pub wordlists: BTreeMap<String, Vec<String>>,
    /// Named key-value string pair tables (`format.spoken_punct_cmds`, etc.).
    #[serde(default)]
    pub kv_tables: BTreeMap<String, Vec<(String, String)>>,
}

impl Default for ShionBrainSpec {
    fn default() -> Self {
        Self {
            pack_version: default_pack_version(),
            pack_id: default_pack_id(),
            created_at_unix: 0,
            weights_u14: BTreeMap::new(),
            homophone_rules: Vec::new(),
            translit_rules: Vec::new(),
            wordlists: BTreeMap::new(),
            kv_tables: BTreeMap::new(),
        }
    }
}

impl ShionBrainSpec {
    /// Returns the concatenated Mode-A Unicode weight ribbon for all homophone rules (2 CJK chars/rule).
    pub fn homophone_weights_ribbon(&self) -> String {
        let mut out = String::with_capacity(self.homophone_rules.len() * 6);
        for rule in &self.homophone_rules {
            out.push_str(&rule.weights_to_unicode_u14());
        }
        out
    }

    pub fn total_wordlist_entries(&self) -> usize {
        self.wordlists.values().map(Vec::len).sum()
    }
}

fn default_scenario_1() -> u8 {
    1
}
fn default_scenario_3() -> u8 {
    3
}
fn default_pack_version() -> u16 {
    3
}
fn default_pack_id() -> String {
    "personal-shion-brain".to_string()
}
fn is_false(v: &bool) -> bool {
    !*v
}

// ---------------------------------------------------------------------------
// Mode B: SHION1 CJK-14bit Envelope + Deflate + SHA-256 + Optional HMAC-SHA256
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DecodedPack {
    pub spec: ShionBrainSpec,
    pub sha256_hex: String,
    pub signed: bool,
    pub raw_binary_bytes: usize,
    pub compressed_bytes: usize,
    pub u14_chars: usize,
    pub u14_utf8_bytes: usize,
    pub unique_strings: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackInspectReport {
    pub pack_id: String,
    pub pack_version: u16,
    pub created_at_unix: u64,
    pub sha256_hex: String,
    pub signed: bool,
    pub scoring_weights_u14: String,
    pub has_custom_scoring_weights: bool,
    pub disfluency_weights_u14: String,
    pub has_custom_disfluency_weights: bool,
    pub all_weights_u14: String,
    pub mode_a_heads_count: usize,
    pub homophone_rule_count: usize,
    pub translit_rule_count: usize,
    pub spaced_acronym_count: usize,
    pub jinbu_verb_count: usize,
    pub wordlist_count: usize,
    pub wordlist_entry_count: usize,
    pub kv_table_count: usize,
    pub unique_strings: usize,
    pub raw_binary_bytes: usize,
    pub compressed_bytes: usize,
    pub u14_chars: usize,
    pub u14_utf8_bytes: usize,
    pub u14_utf16_bytes: usize,
    pub homophone_weights_ribbon_chars: usize,
    pub homophone_weights_ribbon_preview: String,
}

fn encode_u14_bytes(payload: &[u8]) -> Result<String, String> {
    let len_u32 = u32::try_from(payload.len())
        .map_err(|_| "SHION-U14 envelope exceeds 4 GiB".to_string())?;
    let mut framed = Vec::with_capacity(4 + payload.len());
    framed.extend_from_slice(&len_u32.to_le_bytes());
    framed.extend_from_slice(payload);

    let mut bits: u32 = 0;
    let mut nbits: u32 = 0;
    let expected_chars = (framed.len() * 8).div_ceil(14);
    let mut out = String::with_capacity(SHION_U14_PREFIX.len() + expected_chars * 3);
    out.push_str(SHION_U14_PREFIX);

    for &byte in &framed {
        bits = (bits << 8) | (byte as u32);
        nbits += 8;
        while nbits >= 14 {
            nbits -= 14;
            let idx = (bits >> nbits) & 0x3FFF;
            out.push(char::from_u32(UNICODE_BASE + idx).expect("valid CJK codepoint"));
            bits &= (1u32 << nbits).saturating_sub(1);
        }
    }
    if nbits > 0 {
        let idx = (bits << (14 - nbits)) & 0x3FFF;
        out.push(char::from_u32(UNICODE_BASE + idx).expect("valid CJK codepoint"));
    }
    Ok(out)
}

fn decode_u14_bytes(u14_text: &str) -> Result<(Vec<u8>, usize), String> {
    let trimmed = u14_text.trim();
    let body = trimmed
        .strip_prefix(SHION_U14_PREFIX)
        .ok_or_else(|| format!("invalid SHION-U14 pack: missing '{SHION_U14_PREFIX}' prefix"))?;

    let mut char_count = 0usize;
    let mut bits: u32 = 0;
    let mut nbits: u32 = 0;
    let mut framed: Vec<u8> = Vec::with_capacity(body.len() / 2);

    for ch in body.chars() {
        if ch.is_whitespace() {
            continue;
        }
        char_count += 1;
        if char_count > MAX_U14_CHARS {
            return Err(format!("SHION-U14 pack exceeds max {MAX_U14_CHARS} chars"));
        }
        let cp = ch as u32;
        if cp < UNICODE_BASE || cp >= UNICODE_BASE + UNICODE_RADIX {
            return Err(format!(
                "invalid character '{}' (U+{cp:04X}) in SHION-U14 stream",
                ch
            ));
        }
        bits = (bits << 14) | (cp - UNICODE_BASE);
        nbits += 14;
        while nbits >= 8 {
            nbits -= 8;
            framed.push(((bits >> nbits) & 0xFF) as u8);
            bits &= (1u32 << nbits).saturating_sub(1);
        }
    }

    if framed.len() < 4 {
        return Err("truncated SHION-U14 stream (missing frame length)".to_string());
    }
    let expected_len = u32::from_le_bytes([framed[0], framed[1], framed[2], framed[3]]) as usize;
    let avail = framed.len() - 4;
    if expected_len > avail || avail - expected_len > 1 {
        return Err(format!(
            "SHION-U14 frame length mismatch: header={expected_len}, decoded={avail}"
        ));
    }
    if avail - expected_len == 1 && framed[4 + expected_len] != 0 {
        return Err("corrupted SHION-U14 trailing padding byte".to_string());
    }
    if bits != 0 {
        return Err("corrupted SHION-U14 trailing padding bits".to_string());
    }

    Ok((framed[4..4 + expected_len].to_vec(), char_count))
}

struct StringPoolBuilder {
    strings: Vec<String>,
    index: HashMap<String, u16>,
}

impl StringPoolBuilder {
    fn new() -> Self {
        Self {
            strings: Vec::new(),
            index: HashMap::new(),
        }
    }

    fn intern(&mut self, s: &str) -> Result<u16, String> {
        if let Some(&id) = self.index.get(s) {
            return Ok(id);
        }
        let id = u16::try_from(self.strings.len())
            .map_err(|_| "SHION-U14 string pool exceeded 65,535 unique strings".to_string())?;
        self.strings.push(s.to_string());
        self.index.insert(s.to_string(), id);
        Ok(id)
    }
}

fn push_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn push_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn push_u64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn validate_weights_map(weights_u14: &BTreeMap<String, String>) -> Result<(), String> {
    let _ = ModeAWeights::from_map(weights_u14)?;
    for (k, v) in weights_u14 {
        for ch in v.chars().filter(|c| !c.is_whitespace()) {
            let _ = unpack_q7_pair(ch)
                .map_err(|e| format!("invalid Mode-A weight char in head '{k}': {e}"))?;
        }
    }
    Ok(())
}

fn serialize_spec_binary_v3(spec: &ShionBrainSpec) -> Result<(Vec<u8>, usize), String> {
    validate_weights_map(&spec.weights_u14)?;

    let mut pool = StringPoolBuilder::new();
    let pack_id_idx = pool.intern(&spec.pack_id)?;
    let mut body = Vec::with_capacity(16_384);

    // 1. Mode-A weights_u14 map
    let w_count = u16::try_from(spec.weights_u14.len())
        .map_err(|_| "too many weight heads (max 65,535)".to_string())?;
    push_u16(&mut body, w_count);
    for (k, v) in &spec.weights_u14 {
        let kid = pool.intern(k)?;
        let clean: String = v.chars().filter(|c| !c.is_whitespace()).collect();
        let vid = pool.intern(&clean)?;
        push_u16(&mut body, kid);
        push_u16(&mut body, vid);
    }

    // 2. Homophone rules
    let h_count = u16::try_from(spec.homophone_rules.len())
        .map_err(|_| "too many homophone rules (max 65,535)".to_string())?;
    push_u16(&mut body, h_count);
    for rule in &spec.homophone_rules {
        let wrong_id = pool.intern(&rule.wrong)?;
        let right_id = pool.intern(&rule.right)?;
        let prev_id = pool.intern(&rule.prev_char_block)?;
        let next_id = pool.intern(&rule.next_char_block)?;
        let flags = (if rule.allow_without_cue { 0x01 } else { 0 })
            | (if rule.disabled { 0x02 } else { 0 });
        push_u16(&mut body, wrong_id);
        push_u16(&mut body, right_id);
        push_u16(&mut body, prev_id);
        push_u16(&mut body, next_id);
        body.push(rule.scenario_id);
        body.push(flags);
        body.push(quantize_q7(rule.base_score));
        body.push(quantize_q7(rule.scene_bonus_coding));
        body.push(quantize_q7(rule.scene_penalty_doc));

        for list in [
            &rule.pos_strong,
            &rule.pos_weak,
            &rule.neg_cues,
            &rule.next_prefix_block,
        ] {
            let n = u16::try_from(list.len())
                .map_err(|_| "cue list exceeded 65,535 items".to_string())?;
            push_u16(&mut body, n);
            for item in list {
                let id = pool.intern(item)?;
                push_u16(&mut body, id);
            }
        }
    }

    // 3. Translit rules
    let t_count = u16::try_from(spec.translit_rules.len())
        .map_err(|_| "too many translit rules (max 65,535)".to_string())?;
    push_u16(&mut body, t_count);
    for rule in &spec.translit_rules {
        let alias_id = pool.intern(&rule.alias)?;
        let canonical_id = pool.intern(&rule.canonical)?;
        let prev_id = pool.intern(&rule.prev_char_block)?;
        let next_id = pool.intern(&rule.next_char_block)?;
        let flags = (if rule.require_cue_or_coding { 0x01 } else { 0 })
            | (if rule.requires_ai_context { 0x02 } else { 0 })
            | (if rule.cloud_guard { 0x04 } else { 0 })
            | (if rule.space_cjk_on_replace { 0x08 } else { 0 })
            | (if rule.disabled { 0x10 } else { 0 });
        push_u16(&mut body, alias_id);
        push_u16(&mut body, canonical_id);
        push_u16(&mut body, prev_id);
        push_u16(&mut body, next_id);
        body.push(rule.scenario_id);
        body.push(flags);

        for list in [&rule.pos_cues, &rule.neg_cues] {
            let n = u16::try_from(list.len())
                .map_err(|_| "translit cue list exceeded 65,535 items".to_string())?;
            push_u16(&mut body, n);
            for item in list {
                let id = pool.intern(item)?;
                push_u16(&mut body, id);
            }
        }
    }

    // 4. Unified named wordlists
    let wl_count = u16::try_from(spec.wordlists.len())
        .map_err(|_| "too many wordlists (max 65,535)".to_string())?;
    push_u16(&mut body, wl_count);
    for (name, items) in &spec.wordlists {
        let name_id = pool.intern(name)?;
        let n = u16::try_from(items.len())
            .map_err(|_| format!("wordlist '{name}' exceeded 65,535 items"))?;
        push_u16(&mut body, name_id);
        push_u16(&mut body, n);
        for item in items {
            let id = pool.intern(item)?;
            push_u16(&mut body, id);
        }
    }

    // 5. Named key-value string pair tables
    let kv_count = u16::try_from(spec.kv_tables.len())
        .map_err(|_| "too many kv_tables (max 65,535)".to_string())?;
    push_u16(&mut body, kv_count);
    for (name, pairs) in &spec.kv_tables {
        let name_id = pool.intern(name)?;
        let n = u16::try_from(pairs.len())
            .map_err(|_| format!("kv_table '{name}' exceeded 65,535 pairs"))?;
        push_u16(&mut body, name_id);
        push_u16(&mut body, n);
        for (k, v) in pairs {
            let kid = pool.intern(k)?;
            let vid = pool.intern(v)?;
            push_u16(&mut body, kid);
            push_u16(&mut body, vid);
        }
    }

    // Assemble final binary: header + deduplicated string pool + body
    let unique_strings = pool.strings.len();
    let mut raw = Vec::with_capacity(body.len() + unique_strings * 10 + 32);
    push_u16(&mut raw, spec.pack_version);
    push_u64(&mut raw, spec.created_at_unix);
    push_u16(&mut raw, pack_id_idx);
    push_u32(&mut raw, unique_strings as u32);
    for s in &pool.strings {
        let bytes = s.as_bytes();
        let slen = u16::try_from(bytes.len())
            .map_err(|_| "single string pool entry exceeded 65,535 bytes".to_string())?;
        push_u16(&mut raw, slen);
        raw.extend_from_slice(bytes);
    }
    raw.extend_from_slice(&body);
    Ok((raw, unique_strings))
}

struct BinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BinReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_u8(&mut self) -> Result<u8, String> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or_else(|| "unexpected EOF reading u8 in SHION-U14 payload".to_string())?;
        self.pos += 1;
        Ok(b)
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        let end = self.pos + 2;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "unexpected EOF reading u16 in SHION-U14 payload".to_string())?;
        self.pos = end;
        Ok(u16::from_le_bytes([slice[0], slice[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        let end = self.pos + 4;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "unexpected EOF reading u32 in SHION-U14 payload".to_string())?;
        self.pos = end;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn read_u64(&mut self) -> Result<u64, String> {
        let end = self.pos + 8;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "unexpected EOF reading u64 in SHION-U14 payload".to_string())?;
        self.pos = end;
        Ok(u64::from_le_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]))
    }

    fn read_str_bytes(&mut self, len: usize) -> Result<String, String> {
        let end = self.pos + len;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "unexpected EOF reading UTF-8 string in SHION-U14 payload".to_string())?;
        self.pos = end;
        String::from_utf8(slice.to_vec())
            .map_err(|e| format!("invalid UTF-8 in SHION-U14 string pool: {e}"))
    }

    fn read_pool_list(&mut self, pool: &[String]) -> Result<Vec<String>, String> {
        let count = self.read_u16()? as usize;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            let idx = self.read_u16()? as usize;
            let s = pool
                .get(idx)
                .ok_or_else(|| format!("string pool index {idx} out of bounds"))?;
            out.push(s.clone());
        }
        Ok(out)
    }
}

fn pool_get(pool: &[String], idx: u16) -> Result<String, String> {
    pool.get(idx as usize)
        .cloned()
        .ok_or_else(|| format!("string pool index {idx} out of bounds"))
}

fn read_rules_section(
    r: &mut BinReader<'_>,
    pool: &[String],
) -> Result<(Vec<HomophoneRuleSpec>, Vec<TranslitRuleSpec>), String> {
    let h_count = r.read_u16()? as usize;
    let mut homophone_rules = Vec::with_capacity(h_count);
    for _ in 0..h_count {
        let wrong = pool_get(pool, r.read_u16()?)?;
        let right = pool_get(pool, r.read_u16()?)?;
        let prev_char_block = pool_get(pool, r.read_u16()?)?;
        let next_char_block = pool_get(pool, r.read_u16()?)?;
        let scenario_id = r.read_u8()?;
        let flags = r.read_u8()?;
        let base_score = dequantize_q7(r.read_u8()?);
        let scene_bonus_coding = dequantize_q7(r.read_u8()?);
        let scene_penalty_doc = dequantize_q7(r.read_u8()?);
        let pos_strong = r.read_pool_list(pool)?;
        let pos_weak = r.read_pool_list(pool)?;
        let neg_cues = r.read_pool_list(pool)?;
        let next_prefix_block = r.read_pool_list(pool)?;

        homophone_rules.push(HomophoneRuleSpec {
            wrong,
            right,
            scenario_id,
            pos_strong,
            pos_weak,
            neg_cues,
            prev_char_block,
            next_char_block,
            next_prefix_block,
            base_score,
            scene_bonus_coding,
            scene_penalty_doc,
            allow_without_cue: (flags & 0x01) != 0,
            disabled: (flags & 0x02) != 0,
        });
    }

    let t_count = r.read_u16()? as usize;
    let mut translit_rules = Vec::with_capacity(t_count);
    for _ in 0..t_count {
        let alias = pool_get(pool, r.read_u16()?)?;
        let canonical = pool_get(pool, r.read_u16()?)?;
        let prev_char_block = pool_get(pool, r.read_u16()?)?;
        let next_char_block = pool_get(pool, r.read_u16()?)?;
        let scenario_id = r.read_u8()?;
        let flags = r.read_u8()?;
        let pos_cues = r.read_pool_list(pool)?;
        let neg_cues = r.read_pool_list(pool)?;

        translit_rules.push(TranslitRuleSpec {
            alias,
            canonical,
            scenario_id,
            pos_cues,
            neg_cues,
            prev_char_block,
            next_char_block,
            require_cue_or_coding: (flags & 0x01) != 0,
            requires_ai_context: (flags & 0x02) != 0,
            cloud_guard: (flags & 0x04) != 0,
            space_cjk_on_replace: (flags & 0x08) != 0,
            disabled: (flags & 0x10) != 0,
        });
    }

    Ok((homophone_rules, translit_rules))
}

fn deserialize_spec_binary(
    raw: &[u8],
    format_version: u8,
) -> Result<(ShionBrainSpec, usize), String> {
    let mut r = BinReader::new(raw);
    let pack_version = r.read_u16()?;
    let created_at_unix = r.read_u64()?;
    let pack_id_idx = r.read_u16()?;

    if format_version <= 2 {
        // Legacy v1/v2 personal.u14 compatibility path.
        let has_scoring = r.read_u8()?;
        let scoring_idx = r.read_u16()?;
        let (has_disfluency, disfluency_idx) = if format_version == 2 {
            (r.read_u8()?, r.read_u16()?)
        } else {
            (0u8, 0u16)
        };
        let pool_count = r.read_u32()? as usize;
        if pool_count > 65_535 {
            return Err(format!("invalid string pool count {pool_count}"));
        }
        let mut pool = Vec::with_capacity(pool_count);
        for _ in 0..pool_count {
            let slen = r.read_u16()? as usize;
            pool.push(r.read_str_bytes(slen)?);
        }
        let pack_id = pool_get(&pool, pack_id_idx)?;
        let mut weights_u14 = BTreeMap::new();
        if has_scoring != 0 {
            let sw = ScoringWeights::from_unicode_u14(&pool_get(&pool, scoring_idx)?)?;
            weights_u14.insert(KEY_W_LEXICON_SCORING.to_string(), sw.to_unicode_u14());
        }
        if has_disfluency != 0 {
            let dw = pool_get(&pool, disfluency_idx)?;
            let chars: Vec<char> = dw.chars().filter(|c| !c.is_whitespace()).collect();
            if chars.len() != 32 {
                return Err(format!("legacy v2 disfluency_weights_u14 expected 32 chars, got {}", chars.len()));
            }
            for (idx, key) in [
                KEY_W_RANHOU_DROP,
                KEY_W_YIGE_DROP,
                KEY_W_PERIOD_JOIN,
                KEY_W_PERIOD_COMMA,
            ]
            .iter()
            .enumerate()
            {
                let slice: String = chars[idx * 8..(idx + 1) * 8].iter().collect();
                let _ = decode_head16_u14(&slice, key)?;
                weights_u14.insert((*key).to_string(), slice);
            }
        }
        let (homophone_rules, translit_rules) = read_rules_section(&mut r, &pool)?;
        let spaced_acronyms = r.read_pool_list(&pool)?;
        let jinbu_verbs = r.read_pool_list(&pool)?;
        if r.pos != raw.len() {
            return Err(format!(
                "SHION-U14 payload has {} trailing unread bytes",
                raw.len() - r.pos
            ));
        }
        let mut wordlists = BTreeMap::new();
        if !spaced_acronyms.is_empty() {
            wordlists.insert("phonetic.spaced_acronyms".to_string(), spaced_acronyms);
        }
        if !jinbu_verbs.is_empty() {
            wordlists.insert("phonetic.jinbu_verbs".to_string(), jinbu_verbs);
        }
        return Ok((
            ShionBrainSpec {
                pack_version,
                pack_id,
                created_at_unix,
                weights_u14,
                homophone_rules,
                translit_rules,
                wordlists,
                kv_tables: BTreeMap::new(),
            },
            pool_count,
        ));
    }

    // Unified v3 format.
    let pool_count = r.read_u32()? as usize;
    if pool_count > 65_535 {
        return Err(format!("invalid string pool count {pool_count}"));
    }
    let mut pool = Vec::with_capacity(pool_count);
    for _ in 0..pool_count {
        let slen = r.read_u16()? as usize;
        pool.push(r.read_str_bytes(slen)?);
    }
    let pack_id = pool_get(&pool, pack_id_idx)?;

    let w_count = r.read_u16()? as usize;
    let mut weights_u14 = BTreeMap::new();
    for _ in 0..w_count {
        let k = pool_get(&pool, r.read_u16()?)?;
        let v = pool_get(&pool, r.read_u16()?)?;
        weights_u14.insert(k, v);
    }
    validate_weights_map(&weights_u14)?;

    let (homophone_rules, translit_rules) = read_rules_section(&mut r, &pool)?;

    let wl_count = r.read_u16()? as usize;
    let mut wordlists = BTreeMap::new();
    for _ in 0..wl_count {
        let name = pool_get(&pool, r.read_u16()?)?;
        let items = r.read_pool_list(&pool)?;
        wordlists.insert(name, items);
    }

    let kv_count = r.read_u16()? as usize;
    let mut kv_tables = BTreeMap::new();
    for _ in 0..kv_count {
        let name = pool_get(&pool, r.read_u16()?)?;
        let p_count = r.read_u16()? as usize;
        let mut pairs = Vec::with_capacity(p_count);
        for _ in 0..p_count {
            let k = pool_get(&pool, r.read_u16()?)?;
            let v = pool_get(&pool, r.read_u16()?)?;
            pairs.push((k, v));
        }
        kv_tables.insert(name, pairs);
    }

    if r.pos != raw.len() {
        return Err(format!(
            "SHION-U14 payload has {} trailing unread bytes",
            raw.len() - r.pos
        ));
    }

    Ok((
        ShionBrainSpec {
            pack_version,
            pack_id,
            created_at_unix,
            weights_u14,
            homophone_rules,
            translit_rules,
            wordlists,
            kv_tables,
        },
        pool_count,
    ))
}

fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

fn hex_encode_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Encodes a unified `ShionBrainSpec` into a compact, checksummed `SHION1:...` CJK-14bit string.
pub fn encode_pack_u14(spec: &ShionBrainSpec) -> Result<String, String> {
    encode_pack_u14_internal(spec, None)
}

/// Encodes and signs a `ShionBrainSpec` using HMAC-SHA256 for verified cloud OTA updates.
pub fn encode_pack_u14_signed(spec: &ShionBrainSpec, hmac_key: &[u8]) -> Result<String, String> {
    encode_pack_u14_internal(spec, Some(hmac_key))
}

fn encode_pack_u14_internal(
    spec: &ShionBrainSpec,
    hmac_key: Option<&[u8]>,
) -> Result<String, String> {
    let (raw, _unique) = serialize_spec_binary_v3(spec)?;
    if raw.len() > MAX_RAW_PAYLOAD_BYTES {
        return Err(format!(
            "serialized pack exceeds {} bytes limit",
            MAX_RAW_PAYLOAD_BYTES
        ));
    }

    let digest = sha256_bytes(&raw);
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(&raw)
        .map_err(|e| format!("deflate encode failed: {e}"))?;
    let compressed = encoder
        .finish()
        .map_err(|e| format!("deflate finish failed: {e}"))?;

    let mut flags = FLAG_DEFLATE;
    if hmac_key.is_some() {
        flags |= FLAG_HMAC_SHA256;
    }

    let mut envelope = Vec::with_capacity(18 + compressed.len() + HMAC_SIG_LEN);
    envelope.extend_from_slice(&ENVELOPE_MAGIC);
    envelope.push(FORMAT_VERSION);
    envelope.push(flags);
    envelope.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    envelope.extend_from_slice(&digest[..CHECKSUM_LEN]);
    envelope.extend_from_slice(&compressed);

    if let Some(key) = hmac_key {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(key)
            .map_err(|e| format!("invalid HMAC key: {e}"))?;
        mac.update(&envelope);
        let tag = mac.finalize().into_bytes();
        envelope.extend_from_slice(&tag);
    }

    encode_u14_bytes(&envelope)
}

/// Decodes and checksum-verifies a `SHION1:...` CJK-14bit Unicode brain pack string.
pub fn decode_pack_u14(u14_text: &str) -> Result<DecodedPack, String> {
    decode_pack_u14_verified(u14_text, None)
}

/// Decodes a `SHION1:...` pack and, when `hmac_key` is `Some`, enforces HMAC-SHA256 validation.
pub fn decode_pack_u14_verified(
    u14_text: &str,
    hmac_key: Option<&[u8]>,
) -> Result<DecodedPack, String> {
    let (envelope, u14_chars) = decode_u14_bytes(u14_text)?;
    let header_len = 4 + 1 + 1 + 4 + CHECKSUM_LEN;
    if envelope.len() < header_len {
        return Err("SHION-U14 envelope truncated".to_string());
    }
    if envelope[0..4] != ENVELOPE_MAGIC {
        return Err("invalid SHION-U14 magic bytes".to_string());
    }
    let version = envelope[4];
    if version < 1 || version > FORMAT_VERSION {
        return Err(format!("unsupported SHION-U14 format version {version}"));
    }
    let flags = envelope[5];
    let raw_len = u32::from_le_bytes([envelope[6], envelope[7], envelope[8], envelope[9]]) as usize;
    if raw_len > MAX_RAW_PAYLOAD_BYTES {
        return Err(format!(
            "SHION-U14 raw payload length {raw_len} exceeds safety cap {MAX_RAW_PAYLOAD_BYTES}"
        ));
    }
    let expected_checksum = &envelope[10..10 + CHECKSUM_LEN];
    let is_signed = (flags & FLAG_HMAC_SHA256) != 0;

    let body_end = if is_signed {
        if envelope.len() < header_len + HMAC_SIG_LEN {
            return Err("truncated SHION-U14 HMAC signature".to_string());
        }
        envelope.len() - HMAC_SIG_LEN
    } else {
        envelope.len()
    };

    if let Some(key) = hmac_key {
        if !is_signed {
            return Err("SHION-U14 pack is unsigned, but HMAC verification was required".to_string());
        }
        let sig = &envelope[body_end..];
        let mut mac = <HmacSha256 as Mac>::new_from_slice(key)
            .map_err(|e| format!("invalid HMAC key: {e}"))?;
        mac.update(&envelope[..body_end]);
        mac.verify_slice(sig)
            .map_err(|_| "SHION-U14 HMAC-SHA256 signature verification failed".to_string())?;
    }

    let compressed = &envelope[header_len..body_end];
    let raw = if (flags & FLAG_DEFLATE) != 0 {
        let decoder = DeflateDecoder::new(compressed);
        let mut limited = decoder.take((raw_len as u64) + 1);
        let mut out = Vec::with_capacity(raw_len.min(256 * 1024));
        limited
            .read_to_end(&mut out)
            .map_err(|e| format!("SHION-U14 deflate decode failed: {e}"))?;
        if out.len() != raw_len {
            return Err(format!(
                "SHION-U14 decompressed length mismatch: expected {raw_len}, got {}",
                out.len()
            ));
        }
        out
    } else {
        if compressed.len() != raw_len {
            return Err("SHION-U14 uncompressed length mismatch".to_string());
        }
        compressed.to_vec()
    };

    let full_digest = sha256_bytes(&raw);
    if &full_digest[..CHECKSUM_LEN] != expected_checksum {
        return Err(
            "SHION-U14 SHA-256 checksum verification failed (pack corrupted or tampered)".to_string(),
        );
    }

    let (spec, unique_strings) = deserialize_spec_binary(&raw, version)?;
    let u14_utf8_bytes = SHION_U14_PREFIX.len() + u14_chars * 3;
    Ok(DecodedPack {
        spec,
        sha256_hex: hex_encode_lower(&full_digest),
        signed: is_signed,
        raw_binary_bytes: raw.len(),
        compressed_bytes: compressed.len(),
        u14_chars,
        u14_utf8_bytes,
        unique_strings,
    })
}

/// Formats a `SHION1:...` string into neatly wrapped lines (`width` CJK chars per line).
pub fn wrap_u14_lines(u14_text: &str, width: usize) -> String {
    let trimmed = u14_text.trim();
    let body = trimmed.strip_prefix(SHION_U14_PREFIX).unwrap_or(trimmed);
    let clean: Vec<char> = body.chars().filter(|c| !c.is_whitespace()).collect();
    let step = width.max(16);
    let mut out =
        String::with_capacity(SHION_U14_PREFIX.len() + clean.len() * 3 + clean.len() / step + 4);
    out.push_str(SHION_U14_PREFIX);
    for (idx, ch) in clean.iter().enumerate() {
        if idx > 0 && idx % step == 0 {
            out.push('\n');
        }
        out.push(*ch);
    }
    out
}

/// Inspects a `SHION1:...` Unicode brain pack and returns a human/UI-friendly verification report.
pub fn inspect_pack_u14(u14_text: &str) -> Result<PackInspectReport, String> {
    let decoded = decode_pack_u14(u14_text)?;
    let weights = ModeAWeights::from_map(&decoded.spec.weights_u14)?;
    let ribbon = decoded.spec.homophone_weights_ribbon();
    let ribbon_chars = ribbon.chars().count();
    let preview: String = ribbon.chars().take(32).collect();
    let has_custom_scoring = decoded.spec.weights_u14.contains_key(KEY_W_LEXICON_SCORING);
    let has_custom_disfluency = [
        KEY_W_RANHOU_DROP,
        KEY_W_YIGE_DROP,
        KEY_W_PERIOD_JOIN,
        KEY_W_PERIOD_COMMA,
        KEY_W_BUDUI_EVAL,
        KEY_W_DISCOURSE_FILLER,
    ]
    .iter()
    .any(|k| decoded.spec.weights_u14.contains_key(*k));
    let spaced_acronym_count = decoded
        .spec
        .wordlists
        .get("phonetic.spaced_acronyms")
        .map_or(0, Vec::len);
    let jinbu_verb_count = decoded
        .spec
        .wordlists
        .get("phonetic.jinbu_verbs")
        .map_or(0, Vec::len);

    Ok(PackInspectReport {
        pack_id: decoded.spec.pack_id.clone(),
        pack_version: decoded.spec.pack_version,
        created_at_unix: decoded.spec.created_at_unix,
        sha256_hex: decoded.sha256_hex,
        signed: decoded.signed,
        scoring_weights_u14: weights.lexicon_scoring.to_unicode_u14(),
        has_custom_scoring_weights: has_custom_scoring,
        disfluency_weights_u14: weights.disfluency_ribbon_u14(),
        has_custom_disfluency_weights: has_custom_disfluency,
        all_weights_u14: weights.full_ribbon_u14(),
        mode_a_heads_count: decoded.spec.weights_u14.len().max(7),
        homophone_rule_count: decoded.spec.homophone_rules.len(),
        translit_rule_count: decoded.spec.translit_rules.len(),
        spaced_acronym_count,
        jinbu_verb_count,
        wordlist_count: decoded.spec.wordlists.len(),
        wordlist_entry_count: decoded.spec.total_wordlist_entries(),
        kv_table_count: decoded.spec.kv_tables.len(),
        unique_strings: decoded.unique_strings,
        raw_binary_bytes: decoded.raw_binary_bytes,
        compressed_bytes: decoded.compressed_bytes,
        u14_chars: decoded.u14_chars,
        u14_utf8_bytes: decoded.u14_utf8_bytes,
        u14_utf16_bytes: SHION_U14_PREFIX.len() * 2 + decoded.u14_chars * 2,
        homophone_weights_ribbon_chars: ribbon_chars,
        homophone_weights_ribbon_preview: preview,
    })
}

// ---------------------------------------------------------------------------
// Layered Merge & Pre-Indexed Typed Runtime Brain (Zero Hot-Loop Overhead)
// ---------------------------------------------------------------------------

/// Merges a personal/overlay brain pack on top of a base brain pack.
/// - `weights_u14`: overlay keys replace matching base heads.
/// - `homophone_rules` / `translit_rules`: supports `disabled: true` tombstones + replace/append.
/// - `wordlists`: order-preserving deduplicated union (uppercasing `phonetic.spaced_acronyms`).
/// - `kv_tables`: replace matching keys in-place or append new pairs.
pub fn merge_brains(base: &ShionBrainSpec, overlay: &ShionBrainSpec) -> ShionBrainSpec {
    let mut weights_u14 = base.weights_u14.clone();
    for (k, v) in &overlay.weights_u14 {
        weights_u14.insert(k.clone(), v.clone());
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
            None => base.clone(),
        };
        let weights = ModeAWeights::from_map(&merged.weights_u14).unwrap_or_default();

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
        let builtin_u14_chars = SHION_BRAIN_U14
            .trim()
            .strip_prefix(SHION_U14_PREFIX)
            .unwrap_or(SHION_BRAIN_U14)
            .chars()
            .filter(|c| !c.is_whitespace())
            .count();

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
            mode_a_heads_count: merged.weights_u14.len().max(7),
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

/// Decodes and caches the compiled-in single-file `SHION-U14` unified brain specification.
pub fn builtin_brain_spec() -> &'static ShionBrainSpec {
    BUILTIN_BRAIN_CACHE.get_or_init(|| {
        decode_pack_u14(SHION_BRAIN_U14)
            .expect("built-in SHION_BRAIN_U14 pack must always decode cleanly")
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

fn write_atomic_utf8(path: &Path, content: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("u14.tmp");
    fs::write(&tmp, content.as_bytes())
        .map_err(|e| format!("failed to write temporary pack {}: {e}", tmp.display()))?;
    #[cfg(target_os = "windows")]
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)
        .map_err(|e| format!("failed to commit pack {}: {e}", path.display()))?;
    Ok(())
}

/// Loads optional `shion_brain_override.u14` (or legacy `builtin_override.u14`) and `personal.u14`
/// from `<data_dir>/hl_packs/`. Never panics or aborts startup.
pub fn init_runtime_packs(data_dir: &Path) -> HlPackRuntimeStatus {
    let dir = hl_packs_dir(data_dir);
    let builtin = builtin_brain_spec();
    let mut warnings: Vec<String> = Vec::new();

    let (base_spec, has_builtin_override) = {
        let primary = dir.join(BRAIN_OVERRIDE_FILENAME);
        let legacy = dir.join(LEGACY_BUILTIN_OVERRIDE_FILENAME);
        let chosen = if primary.exists() {
            Some(primary)
        } else if legacy.exists() {
            Some(legacy)
        } else {
            None
        };
        if let Some(override_path) = chosen {
            let fname = override_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(BRAIN_OVERRIDE_FILENAME);
            match fs::read_to_string(&override_path)
                .map_err(|e| format!("read {}: {e}", override_path.display()))
                .and_then(|txt| decode_pack_u14(&txt))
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
        let personal_path = dir.join(PERSONAL_PACK_FILENAME);
        if personal_path.exists() {
            match fs::read_to_string(&personal_path)
                .map_err(|e| format!("read {}: {e}", personal_path.display()))
                .and_then(|txt| decode_pack_u14(&txt))
            {
                Ok(decoded) => Some(decoded.spec),
                Err(err) => {
                    warnings.push(format!("ignored invalid personal.u14: {err}"));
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
    let path = hl_packs_dir(data_dir).join(PERSONAL_PACK_FILENAME);
    write_atomic_utf8(&path, &normalized)?;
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

/// Removes `<data_dir>/hl_packs/personal.u14` (if present) and hot-reloads the base brain.
pub fn clear_personal_pack(data_dir: &Path) -> Result<HlPackRuntimeStatus, String> {
    let path = hl_packs_dir(data_dir).join(PERSONAL_PACK_FILENAME);
    if path.exists() {
        fs::remove_file(&path)
            .map_err(|e| format!("failed to remove {}: {e}", path.display()))?;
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
        return Err("no personal.u14 overlay pack is currently loaded".to_string());
    };
    encode_pack_u14(spec)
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
    fn mode_b_v3_shion_u14_roundtrips_and_rejects_tampering_and_bad_hmac() {
        let mut spec = ShionBrainSpec {
            pack_version: 3,
            pack_id: "test-unified-brain".to_string(),
            created_at_unix: 1_767_023_500,
            weights_u14: ModeAWeights::default().to_map(),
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
        let signed_u14 = encode_pack_u14_signed(&spec, key).expect("encode signed");
        assert!(signed_u14.starts_with(SHION_U14_PREFIX));

        let wrapped = wrap_u14_lines(&signed_u14, 16);
        let decoded = decode_pack_u14_verified(&wrapped, Some(key)).expect("decode verified");
        assert!(decoded.signed);
        assert_eq!(decoded.spec, spec);

        assert!(decode_pack_u14_verified(&wrapped, Some(b"wrong-key")).is_err());

        let unsigned_u14 = encode_pack_u14(&spec).expect("encode unsigned");
        assert!(decode_pack_u14_verified(&unsigned_u14, Some(key)).is_err());

        // Single-character flip triggers checksum failure.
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
    fn personal_u14_hot_reloads_rules_wordlists_and_mode_a_weights_isolated() {
        let mut conservative = ModeAWeights::default();
        conservative.ranhou_drop[0] = -5.0;

        let mut overlay = ShionBrainSpec {
            pack_version: 3,
            pack_id: "isolated-unified-test".to_string(),
            created_at_unix: 1_767_023_600,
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

        // Verify unused mut lint stays clean.
        overlay.pack_version = 4;
        assert_eq!(overlay.pack_version, 4);
    }

    #[test]
    fn disk_personal_u14_hot_reload_export_and_corrupt_fallback() {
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
        let personal_u14 = encode_pack_u14(&personal).expect("encode personal");
        let st = apply_personal_pack_u14(&tmp_dir, &personal_u14).expect("apply personal.u14");
        assert!(st.has_personal_overlay);
        assert_eq!(st.personal_pack_id.as_deref(), Some("user-personal-brain"));
        assert!(hl_packs_dir(&tmp_dir).join(PERSONAL_PACK_FILENAME).exists());

        let exported = export_active_pack_u14(false).expect("export personal");
        assert_eq!(decode_pack_u14(&exported).unwrap().spec, personal);

        // Corrupt file on disk produces warning and safely falls back.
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
    fn builtin_shion_brain_u14_stays_in_sync_with_canonical_json_source() {
        let json_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/shion_brain.json");
        let json_text = fs::read_to_string(&json_path)
            .expect("canonical src-tauri/assets/shion_brain.json must exist");
        let json_spec: ShionBrainSpec =
            serde_json::from_str(&json_text).expect("parse shion_brain.json");
        let decoded = decode_pack_u14(SHION_BRAIN_U14).expect("decode SHION_BRAIN_U14");
        assert_eq!(
            decoded.spec, json_spec,
            "SHION_BRAIN_U14 is out of sync with assets/shion_brain.json; re-run shion_hl_bench pack"
        );
        assert_eq!(decoded.spec.weights_u14.len(), 7);
        assert_eq!(decoded.spec.homophone_rules.len(), 34);
        assert_eq!(decoded.spec.translit_rules.len(), 107);
        assert_eq!(decoded.spec.wordlists.len(), 64);
        assert_eq!(decoded.spec.kv_tables.len(), 1);
    }

    #[test]
    fn builtin_override_version_gate_rejects_stale_and_accepts_newer() {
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
        let stale_u14 = encode_pack_u14(&stale).unwrap();
        fs::write(packs_dir.join(BRAIN_OVERRIDE_FILENAME), stale_u14).unwrap();
        let st_stale = init_runtime_packs(&tmp_dir);
        assert!(!st_stale.has_builtin_override);
        assert!(st_stale
            .last_warning
            .as_deref()
            .is_some_and(|w| w.contains("stale")));

        let mut newer = builtin_brain_spec().clone();
        newer.pack_version = builtin_brain_spec().pack_version + 1;
        newer.pack_id = "shion-brain-ota-v4".to_string();
        let newer_u14 = encode_pack_u14(&newer).unwrap();
        fs::write(packs_dir.join(BRAIN_OVERRIDE_FILENAME), newer_u14).unwrap();
        let st_newer = init_runtime_packs(&tmp_dir);
        assert!(st_newer.has_builtin_override);
        assert_eq!(st_newer.active_pack_id, "shion-brain-ota-v4");
        assert_eq!(st_newer.base_version, newer.pack_version);

        let _ = fs::remove_dir_all(&tmp_dir);
        set_eval_pack_override(None);
    }
}
