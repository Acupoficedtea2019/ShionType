//! Shared pure-Rust codec for ShionType Correction Brain (`SHU1` binary + `SHION1:` U14 text).
//!
//! This module is intentionally self-contained (depends only on `serde`, `flate2`, `sha2`, `hmac`)
//! so it can be shared verbatim by:
//! - `src-tauri/build.rs` (compiles `assets/shion_brain.json` -> `OUT_DIR/shion_brain.bin` at build time)
//! - `src-tauri/src/correction/brain.rs` (embeds and decodes `shion_brain.bin` at runtime + hot-reload)
//! - `src-tauri/src/bin/shion_hl_bench.rs` (pack/unpack/inspect/verify-pack/parity CLI tools)

use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};

use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use hmac::{Hmac, Mac};
use serde::ser::SerializeMap;
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

/// Safe BMP CJK Unified Ideographs block (`U+4E00..=U+8DFF`, 16,384 printable characters).
/// Each character encodes exactly 14 bits with zero escape/surrogate/whitespace issues.
pub const UNICODE_BASE: u32 = 0x4E00;
pub const UNICODE_RADIX: u32 = 16_384; // 2^14
pub const SHION_U14_PREFIX: &str = "SHION1:";

pub const ENVELOPE_MAGIC: [u8; 4] = *b"SHU1";
pub const FORMAT_VERSION: u8 = 3;
pub const FLAG_DEFLATE: u8 = 0x01;
pub const FLAG_HMAC_SHA256: u8 = 0x02;
const KNOWN_FLAGS_MASK: u8 = FLAG_DEFLATE | FLAG_HMAC_SHA256;
pub const MAX_U14_CHARS: usize = 250_000;
pub const MAX_RAW_PAYLOAD_BYTES: usize = 8 * 1024 * 1024;
pub const CHECKSUM_LEN: usize = 8;
pub const HMAC_SIG_LEN: usize = 32;

pub const HEAD_DIM: usize = 16;
pub const HEAD_U14_CHARS: usize = HEAD_DIM / 2; // 8 CJK chars per 16-dim linear head

pub const KEY_W_LEXICON_SCORING: &str = "lexicon_scoring";
pub const KEY_W_RANHOU_DROP: &str = "ranhou_drop";
pub const KEY_W_YIGE_DROP: &str = "yige_drop";
pub const KEY_W_PERIOD_JOIN: &str = "period_join";
pub const KEY_W_PERIOD_COMMA: &str = "period_comma";
pub const KEY_W_BUDUI_EVAL: &str = "budui_eval";
pub const KEY_W_DISCOURSE_FILLER: &str = "discourse_filler";

/// Canonical ordering of all 7 Mode-A heads for deterministic serialization and ribbon generation.
pub const CANONICAL_HEAD_ORDER: [&str; 7] = [
    KEY_W_LEXICON_SCORING,
    KEY_W_RANHOU_DROP,
    KEY_W_YIGE_DROP,
    KEY_W_PERIOD_JOIN,
    KEY_W_PERIOD_COMMA,
    KEY_W_BUDUI_EVAL,
    KEY_W_DISCOURSE_FILLER,
];

/// Fixed feature-index tables for all 7 Mode-A heads (total: 8 + 6 * 16 = 104 parameters).
/// Packing and unpacking ALWAYS index by these explicit feature names, making the binary format
/// immune to JSON key reordering.
pub const LEXICON_SCORING_FEATURES: [&str; 8] = [
    "keep_score",
    "homophone_accept_score",
    "pos_strong_weight",
    "pos_weak_weight",
    "neg_cue_weight",
    "workforce_app_bonus",
    "paiban_plan_bonus",
    "translit_base_score",
];

pub const RANHOU_FEATURES: [&str; HEAD_DIM] = [
    "bias",
    "has_chrono_seq",
    "high_density_ge2",
    "very_high_density_ge3",
    "stacked_conj",
    "after_temporal_or_particle",
    "at_sentence_start",
    "has_comma_before",
    "has_comma_after",
    "after_purpose_laibiaoda",
    "after_ascii_digit",
    "after_action_tail",
    "idiomatic_or_zai_protect",
    "single_mid_sentence",
    "high_density_no_chrono",
    "sent_start_comma_opinion",
];

pub const YIGE_FEATURES: [&str; HEAD_DIM] = [
    "bias",
    "after_has_2plus_content",
    "before_is_empty",
    "before_partitive_or_superlative",
    "after_concrete_countable",
    "before_possessive_pronoun",
    "after_abstract_head",
    "before_model_or_latin_head",
    "before_domain_modifier",
    "before_it_pronoun",
    "multi_yige_in_sentence",
    "possessive_and_abstract",
    "after_punct_or_particle",
    "before_negation_or_question",
    "before_digit_or_numeral",
    "possessive_and_not_abstract",
];

pub const PERIOD_FEATURES: [&str; HEAD_DIM] = [
    "bias",
    "after_starts_content",
    "before_prenominal_de",
    "before_yige_non_terminal",
    "after_new_sent_subj_or_conj",
    "after_starts_hua",
    "after_continuation_conj",
    "before_short_opener",
    "before_topic_ba_short",
    "after_modal_after_ba",
    "topic_echo_across_period",
    "clause_long_complete",
    "clause_ends_sentence_final",
    "after_new_topic_starter",
    "topic_ba_and_modal",
    "yige_join_safe",
];

pub const BUDUI_FEATURES: [&str; HEAD_DIM] = [
    "bias",
    "has_leading_filler",
    "ends_evaluative_noun",
    "ends_de_shijian_or_shu",
    "ends_eval_adverb",
    "ends_de_verb_eval",
    "has_conditional_cue",
    "ends_where_or_how",
    "filler_overrides_eval",
    "local_has_digit",
    "local_len_le4",
    "local_len_ge8",
    "eval_noun_no_filler",
    "eval_adv_no_filler",
    "eval_de_verb_no_filler",
    "cond_no_filler",
];

pub const DISCOURSE_FEATURES: [&str; HEAD_DIM] = [
    "bias",
    "is_pure_hesitation",
    "is_discourse_filler",
    "is_jiushi",
    "left_ends_emphasis_de",
    "is_multi_char_discourse",
    "is_nage_zhege",
    "right_has_content",
    "left_is_empty",
    "right_is_empty",
    "jiushi_and_emphasis_de",
    "pure_and_right_content",
    "discourse_safe_and_content",
    "left_len_ge2",
    "right_len_ge2",
    "filler_not_jiushi",
];

/// Returns the fixed-index feature names for a canonical Mode-A head.
pub fn head_feature_names(head_name: &str) -> Option<&'static [&'static str]> {
    match head_name {
        KEY_W_LEXICON_SCORING => Some(&LEXICON_SCORING_FEATURES),
        KEY_W_RANHOU_DROP => Some(&RANHOU_FEATURES),
        KEY_W_YIGE_DROP => Some(&YIGE_FEATURES),
        KEY_W_PERIOD_JOIN | KEY_W_PERIOD_COMMA => Some(&PERIOD_FEATURES),
        KEY_W_BUDUI_EVAL => Some(&BUDUI_FEATURES),
        KEY_W_DISCOURSE_FILLER => Some(&DISCOURSE_FEATURES),
        _ => None,
    }
}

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
// Mode A: Direct-Read Quantized Weight Codec (`q7`, step 0.1, [-6.4, +6.3])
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

/// Decodes `expected_count` Mode-A weights directly from a CJK Unicode string in O(N).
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

pub fn decode_head16_u14(encoded: &str, head_name: &str) -> Result<[f32; HEAD_DIM], String> {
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

/// Validates and packs a named feature-weight map strictly by its canonical feature index table.
pub fn encode_named_head_to_u14(
    head_name: &str,
    named: &BTreeMap<String, f32>,
) -> Result<String, String> {
    let features = head_feature_names(head_name)
        .ok_or_else(|| format!("unknown Mode-A weight head '{head_name}' in `weights`"))?;

    // Reject unknown / typo feature names explicitly.
    for key in named.keys() {
        if !features.contains(&key.as_str()) {
            return Err(format!(
                "Mode-A weight head '{head_name}' contains unknown feature '{key}'"
            ));
        }
    }

    let mut ordered = Vec::with_capacity(features.len());
    for &feat in features {
        let val = *named.get(feat).ok_or_else(|| {
            format!("Mode-A weight head '{head_name}' is missing required feature '{feat}'")
        })?;
        if !val.is_finite() {
            return Err(format!(
                "Mode-A weight head '{head_name}.{feat}' must be finite, got {val}"
            ));
        }
        if val < -6.4 - 1e-5 || val > 6.3 + 1e-5 {
            return Err(format!(
                "Mode-A weight head '{head_name}.{feat}'={val} is outside q7 range [-6.4, 6.3]"
            ));
        }
        let roundtrip = dequantize_q7(quantize_q7(val));
        if (val - roundtrip).abs() > 1e-3 {
            return Err(format!(
                "Mode-A weight head '{head_name}.{feat}'={val} is not a 0.1 q7 step (nearest={roundtrip:.1})"
            ));
        }
        ordered.push(roundtrip);
    }

    Ok(encode_q7_weights(&ordered))
}

/// Decodes a canonical Mode-A U14 head string into a named `feature_name -> f32` map.
pub fn decode_u14_head_to_named(
    head_name: &str,
    u14: &str,
) -> Result<BTreeMap<String, f32>, String> {
    let features = head_feature_names(head_name)
        .ok_or_else(|| format!("unknown Mode-A weight head '{head_name}'"))?;
    let expected_chars = features.len().div_ceil(2);
    let non_ws = u14.chars().filter(|c| !c.is_whitespace()).count();
    if non_ws != expected_chars {
        return Err(format!(
            "Mode-A weight head '{head_name}' expected {expected_chars} CJK chars, got {non_ws}"
        ));
    }
    let vals = decode_q7_weights(u14, features.len())?;
    let mut map = BTreeMap::new();
    for (&feat, val) in features.iter().zip(vals.into_iter()) {
        map.insert(feat.to_string(), val);
    }
    Ok(map)
}

/// Global scoring thresholds/weights for Stage-2 phonetic & transliteration matching.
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

    pub fn from_spec(spec: &ShionBrainSpec) -> Result<Self, String> {
        let resolved = spec.resolve_weights_u14_map()?;
        Self::from_map(&resolved)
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

    pub fn to_named_map(&self) -> BTreeMap<String, BTreeMap<String, f32>> {
        let mut out = BTreeMap::new();
        for (head, u14) in self.to_map() {
            if let Ok(named) = decode_u14_head_to_named(&head, &u14) {
                out.insert(head, named);
            }
        }
        out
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

// ---------------------------------------------------------------------------
// Unified Declarative Brain Schema (Auditable JSON <-> SHU1 Binary <-> SHION1:)
// ---------------------------------------------------------------------------

struct OrderedFeatureMap<'a> {
    head_name: &'a str,
    features: &'a BTreeMap<String, f32>,
}

impl<'a> Serialize for OrderedFeatureMap<'a> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.features.len()))?;
        if let Some(canonical) = head_feature_names(self.head_name) {
            for &feat in canonical {
                if let Some(v) = self.features.get(feat) {
                    map.serialize_entry(feat, v)?;
                }
            }
            for (k, v) in self.features {
                if !canonical.contains(&k.as_str()) {
                    map.serialize_entry(k, v)?;
                }
            }
        } else {
            for (k, v) in self.features {
                map.serialize_entry(k, v)?;
            }
        }
        map.end()
    }
}

fn serialize_ordered_weights<S: Serializer>(
    weights: &BTreeMap<String, BTreeMap<String, f32>>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    let mut map = serializer.serialize_map(Some(weights.len()))?;
    for &head in &CANONICAL_HEAD_ORDER {
        if let Some(feats) = weights.get(head) {
            map.serialize_entry(
                head,
                &OrderedFeatureMap {
                    head_name: head,
                    features: feats,
                },
            )?;
        }
    }
    for (head, feats) in weights {
        if !CANONICAL_HEAD_ORDER.contains(&head.as_str()) {
            map.serialize_entry(
                head,
                &OrderedFeatureMap {
                    head_name: head,
                    features: feats,
                },
            )?;
        }
    }
    map.end()
}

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
    /// Human-readable named Mode-A feature weights (`head_name -> { feature_name -> weight }`).
    /// Packed strictly by canonical feature index so JSON key reordering never shifts features.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        serialize_with = "serialize_ordered_weights"
    )]
    pub weights: BTreeMap<String, BTreeMap<String, f32>>,
    /// Legacy compact Mode-A CJK weight strings (accepted for backward compatibility with older
    /// personal overlays; canonical `shion_brain.json` stores readable `weights`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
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
            weights: BTreeMap::new(),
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

    /// Resolves `weights` (named floats) + legacy `weights_u14` into a validated U14 head map.
    /// Rejects missing features, unknown features, out-of-range weights, or conflicts between
    /// `weights` and `weights_u14`.
    pub fn resolve_weights_u14_map(&self) -> Result<BTreeMap<String, String>, String> {
        let mut resolved = BTreeMap::new();
        for (head, u14) in &self.weights_u14 {
            let clean: String = u14.chars().filter(|c| !c.is_whitespace()).collect();
            resolved.insert(head.clone(), clean);
        }
        for (head, named) in &self.weights {
            let encoded = encode_named_head_to_u14(head, named)?;
            if let Some(existing) = resolved.get(head) {
                if existing != &encoded {
                    return Err(format!(
                        "conflicting `weights` ({encoded}) and legacy `weights_u14` ({existing}) for head '{head}'"
                    ));
                }
            }
            resolved.insert(head.clone(), encoded);
        }
        validate_weights_map(&resolved)?;
        Ok(resolved)
    }

    /// Returns a canonicalized clone where all known Mode-A heads live in readable `weights`
    /// and `weights_u14` only retains non-standard custom keys (if any).
    pub fn canonicalized(&self) -> Result<Self, String> {
        let resolved = self.resolve_weights_u14_map()?;
        let mut weights = BTreeMap::new();
        let mut weights_u14 = BTreeMap::new();
        for (head, u14) in resolved {
            if head_feature_names(&head).is_some() {
                weights.insert(head.clone(), decode_u14_head_to_named(&head, &u14)?);
            } else {
                weights_u14.insert(head, u14);
            }
        }
        Ok(Self {
            pack_version: self.pack_version,
            pack_id: self.pack_id.clone(),
            created_at_unix: self.created_at_unix,
            weights,
            weights_u14,
            homophone_rules: self.homophone_rules.clone(),
            translit_rules: self.translit_rules.clone(),
            wordlists: self.wordlists.clone(),
            kv_tables: self.kv_tables.clone(),
        })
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
// SHU1 v3 Binary Envelope + Optional SHION1: CJK-14bit Text Transport
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PackFormat {
    Binary,
    U14,
}

impl PackFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            PackFormat::Binary => "bin",
            PackFormat::U14 => "u14",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DecodedPack {
    pub format: PackFormat,
    pub spec: ShionBrainSpec,
    pub sha256_hex: String,
    pub signed: bool,
    pub raw_binary_bytes: usize,
    pub compressed_bytes: usize,
    pub envelope_bytes: usize,
    pub u14_chars: usize,
    pub u14_utf8_bytes: usize,
    pub unique_strings: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PackInspectReport {
    pub format: PackFormat,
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
    pub envelope_bytes: usize,
    pub u14_chars: usize,
    pub u14_utf8_bytes: usize,
    pub u14_utf16_bytes: usize,
    pub homophone_weights_ribbon_chars: usize,
    pub homophone_weights_ribbon_preview: String,
}

/// Computes exact CJK-14bit char count required to represent `envelope_bytes` (with 4-byte length frame).
#[inline(always)]
pub fn u14_chars_for_envelope_bytes(envelope_bytes: usize) -> usize {
    ((envelope_bytes + 4) * 8).div_ceil(14)
}

pub fn encode_u14_bytes(payload: &[u8]) -> Result<String, String> {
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

pub fn decode_u14_bytes(u14_text: &str) -> Result<(Vec<u8>, usize), String> {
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
            .map_err(|_| "SHION brain string pool exceeded 65,535 unique strings".to_string())?;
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

pub fn serialize_spec_binary_v3(spec: &ShionBrainSpec) -> Result<(Vec<u8>, usize), String> {
    let weights_u14 = spec.resolve_weights_u14_map()?;

    let mut pool = StringPoolBuilder::new();
    let pack_id_idx = pool.intern(&spec.pack_id)?;
    let mut body = Vec::with_capacity(16_384);

    // 1. Mode-A weights map (stored in BTreeMap key order for deterministic v3 binary parity)
    let w_count = u16::try_from(weights_u14.len())
        .map_err(|_| "too many weight heads (max 65,535)".to_string())?;
    push_u16(&mut body, w_count);
    for (k, v) in &weights_u14 {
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
            .ok_or_else(|| "unexpected EOF reading u8 in SHION brain payload".to_string())?;
        self.pos += 1;
        Ok(b)
    }

    fn read_u16(&mut self) -> Result<u16, String> {
        let end = self.pos + 2;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "unexpected EOF reading u16 in SHION brain payload".to_string())?;
        self.pos = end;
        Ok(u16::from_le_bytes([slice[0], slice[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, String> {
        let end = self.pos + 4;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "unexpected EOF reading u32 in SHION brain payload".to_string())?;
        self.pos = end;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn read_u64(&mut self) -> Result<u64, String> {
        let end = self.pos + 8;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "unexpected EOF reading u64 in SHION brain payload".to_string())?;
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
            .ok_or_else(|| "unexpected EOF reading UTF-8 string in SHION brain payload".to_string())?;
        self.pos = end;
        String::from_utf8(slice.to_vec())
            .map_err(|e| format!("invalid UTF-8 in SHION brain string pool: {e}"))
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

fn split_weights_to_named_and_extra(
    raw_weights_u14: BTreeMap<String, String>,
) -> Result<(BTreeMap<String, BTreeMap<String, f32>>, BTreeMap<String, String>), String> {
    validate_weights_map(&raw_weights_u14)?;
    let mut weights = BTreeMap::new();
    let mut extra_u14 = BTreeMap::new();
    for (head, u14) in raw_weights_u14 {
        if head_feature_names(&head).is_some() {
            weights.insert(head.clone(), decode_u14_head_to_named(&head, &u14)?);
        } else {
            extra_u14.insert(head, u14);
        }
    }
    Ok((weights, extra_u14))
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
        let mut raw_weights_u14 = BTreeMap::new();
        if has_scoring != 0 {
            let sw = ScoringWeights::from_unicode_u14(&pool_get(&pool, scoring_idx)?)?;
            raw_weights_u14.insert(KEY_W_LEXICON_SCORING.to_string(), sw.to_unicode_u14());
        }
        if has_disfluency != 0 {
            let dw = pool_get(&pool, disfluency_idx)?;
            let chars: Vec<char> = dw.chars().filter(|c| !c.is_whitespace()).collect();
            if chars.len() != 32 {
                return Err(format!(
                    "legacy v2 disfluency_weights_u14 expected 32 chars, got {}",
                    chars.len()
                ));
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
                raw_weights_u14.insert((*key).to_string(), slice);
            }
        }
        let (weights, weights_u14) = split_weights_to_named_and_extra(raw_weights_u14)?;
        let (homophone_rules, translit_rules) = read_rules_section(&mut r, &pool)?;
        let spaced_acronyms = r.read_pool_list(&pool)?;
        let jinbu_verbs = r.read_pool_list(&pool)?;
        if r.pos != raw.len() {
            return Err(format!(
                "SHION brain payload has {} trailing unread bytes",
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
                weights,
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
    let mut raw_weights_u14 = BTreeMap::new();
    for _ in 0..w_count {
        let k = pool_get(&pool, r.read_u16()?)?;
        let v = pool_get(&pool, r.read_u16()?)?;
        raw_weights_u14.insert(k, v);
    }
    let (weights, weights_u14) = split_weights_to_named_and_extra(raw_weights_u14)?;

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
            "SHION brain payload has {} trailing unread bytes",
            raw.len() - r.pos
        ));
    }

    Ok((
        ShionBrainSpec {
            pack_version,
            pack_id,
            created_at_unix,
            weights,
            weights_u14,
            homophone_rules,
            translit_rules,
            wordlists,
            kv_tables,
        },
        pool_count,
    ))
}

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

pub fn hex_encode_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Encodes a unified `ShionBrainSpec` directly into the compact `SHU1` v3 compressed binary envelope.
pub fn encode_pack_bin(spec: &ShionBrainSpec) -> Result<Vec<u8>, String> {
    encode_pack_bin_internal(spec, None)
}

/// Encodes and signs a `ShionBrainSpec` into an HMAC-SHA256-authenticated `SHU1` v3 binary envelope.
pub fn encode_pack_bin_signed(spec: &ShionBrainSpec, hmac_key: &[u8]) -> Result<Vec<u8>, String> {
    encode_pack_bin_internal(spec, Some(hmac_key))
}

fn encode_pack_bin_internal(
    spec: &ShionBrainSpec,
    hmac_key: Option<&[u8]>,
) -> Result<Vec<u8>, String> {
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

    Ok(envelope)
}

/// Encodes a unified `ShionBrainSpec` into a compact, checksummed `SHION1:...` CJK-14bit string.
pub fn encode_pack_u14(spec: &ShionBrainSpec) -> Result<String, String> {
    let envelope = encode_pack_bin(spec)?;
    encode_u14_bytes(&envelope)
}

/// Encodes and signs a `ShionBrainSpec` using HMAC-SHA256 for verified `SHION1:...` text exchange.
pub fn encode_pack_u14_signed(spec: &ShionBrainSpec, hmac_key: &[u8]) -> Result<String, String> {
    let envelope = encode_pack_bin_signed(spec, hmac_key)?;
    encode_u14_bytes(&envelope)
}

/// Decodes and checksum-verifies a `SHU1` compressed binary brain pack.
pub fn decode_pack_bin(envelope: &[u8]) -> Result<DecodedPack, String> {
    decode_pack_bin_verified(envelope, None)
}

/// Decodes a `SHU1` compressed binary pack and, when `hmac_key` is `Some`, enforces HMAC-SHA256.
pub fn decode_pack_bin_verified(
    envelope: &[u8],
    hmac_key: Option<&[u8]>,
) -> Result<DecodedPack, String> {
    decode_envelope_verified(envelope, hmac_key, PackFormat::Binary, None)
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
    decode_envelope_verified(&envelope, hmac_key, PackFormat::U14, Some(u14_chars))
}

/// Auto-detects `SHU1` binary vs `SHION1:` UTF-8 text and decodes with integrity verification.
pub fn decode_pack_auto_verified(
    bytes: &[u8],
    hmac_key: Option<&[u8]>,
) -> Result<DecodedPack, String> {
    if bytes.starts_with(&ENVELOPE_MAGIC) {
        return decode_pack_bin_verified(bytes, hmac_key);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        if text.trim_start().starts_with(SHION_U14_PREFIX) {
            return decode_pack_u14_verified(text, hmac_key);
        }
    }
    Err("unrecognized Shion brain pack format: expected SHU1 binary magic or SHION1: U14 prefix".to_string())
}

fn decode_envelope_verified(
    envelope: &[u8],
    hmac_key: Option<&[u8]>,
    format: PackFormat,
    explicit_u14_chars: Option<usize>,
) -> Result<DecodedPack, String> {
    let header_len = 4 + 1 + 1 + 4 + CHECKSUM_LEN;
    if envelope.len() < header_len {
        return Err(format!(
            "SHION brain envelope truncated: need at least {header_len} bytes, got {}",
            envelope.len()
        ));
    }
    if envelope[0..4] != ENVELOPE_MAGIC {
        return Err("invalid SHION brain magic bytes (expected SHU1)".to_string());
    }
    let version = envelope[4];
    if version < 1 || version > FORMAT_VERSION {
        return Err(format!(
            "unsupported SHION brain format version {version} (supported: 1..={FORMAT_VERSION})"
        ));
    }
    let flags = envelope[5];
    if (flags & !KNOWN_FLAGS_MASK) != 0 {
        return Err(format!(
            "unsupported SHION brain header flags 0x{flags:02x}"
        ));
    }
    let raw_len = u32::from_le_bytes([envelope[6], envelope[7], envelope[8], envelope[9]]) as usize;
    if raw_len > MAX_RAW_PAYLOAD_BYTES {
        return Err(format!(
            "SHION brain raw payload length {raw_len} exceeds safety cap {MAX_RAW_PAYLOAD_BYTES}"
        ));
    }
    let expected_checksum = &envelope[10..10 + CHECKSUM_LEN];
    let is_signed = (flags & FLAG_HMAC_SHA256) != 0;

    let body_end = if is_signed {
        if envelope.len() < header_len + HMAC_SIG_LEN {
            return Err("truncated SHION brain HMAC signature".to_string());
        }
        envelope.len() - HMAC_SIG_LEN
    } else {
        envelope.len()
    };

    if let Some(key) = hmac_key {
        if !is_signed {
            return Err(
                "SHION brain pack is unsigned, but HMAC verification was required".to_string(),
            );
        }
        let sig = &envelope[body_end..];
        let mut mac = <HmacSha256 as Mac>::new_from_slice(key)
            .map_err(|e| format!("invalid HMAC key: {e}"))?;
        mac.update(&envelope[..body_end]);
        mac.verify_slice(sig)
            .map_err(|_| "SHION brain HMAC-SHA256 signature verification failed".to_string())?;
    }

    let compressed = &envelope[header_len..body_end];
    let raw = if (flags & FLAG_DEFLATE) != 0 {
        let decoder = DeflateDecoder::new(compressed);
        let mut limited = decoder.take((raw_len as u64) + 1);
        let mut out = Vec::with_capacity(raw_len.min(256 * 1024));
        limited
            .read_to_end(&mut out)
            .map_err(|e| format!("SHION brain deflate decode failed: {e}"))?;
        if out.len() != raw_len {
            return Err(format!(
                "SHION brain decompressed length mismatch: expected {raw_len}, got {}",
                out.len()
            ));
        }
        out
    } else {
        if compressed.len() != raw_len {
            return Err("SHION brain uncompressed length mismatch".to_string());
        }
        compressed.to_vec()
    };

    let full_digest = sha256_bytes(&raw);
    if &full_digest[..CHECKSUM_LEN] != expected_checksum {
        return Err(
            "SHION brain SHA-256 checksum verification failed (pack corrupted or tampered)"
                .to_string(),
        );
    }

    let (spec, unique_strings) = deserialize_spec_binary(&raw, version)?;
    let u14_chars = explicit_u14_chars.unwrap_or_else(|| u14_chars_for_envelope_bytes(envelope.len()));
    let u14_utf8_bytes = SHION_U14_PREFIX.len() + u14_chars * 3;
    Ok(DecodedPack {
        format,
        spec,
        sha256_hex: hex_encode_lower(&full_digest),
        signed: is_signed,
        raw_binary_bytes: raw.len(),
        compressed_bytes: compressed.len(),
        envelope_bytes: envelope.len(),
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

/// Builds a human/UI-friendly inspection report from any decoded pack (binary or U14).
pub fn build_inspect_report(decoded: DecodedPack) -> Result<PackInspectReport, String> {
    let resolved_weights = decoded.spec.resolve_weights_u14_map()?;
    let weights = ModeAWeights::from_map(&resolved_weights)?;
    let ribbon = decoded.spec.homophone_weights_ribbon();
    let ribbon_chars = ribbon.chars().count();
    let preview: String = ribbon.chars().take(32).collect();
    let has_custom_scoring = resolved_weights.contains_key(KEY_W_LEXICON_SCORING);
    let has_custom_disfluency = [
        KEY_W_RANHOU_DROP,
        KEY_W_YIGE_DROP,
        KEY_W_PERIOD_JOIN,
        KEY_W_PERIOD_COMMA,
        KEY_W_BUDUI_EVAL,
        KEY_W_DISCOURSE_FILLER,
    ]
    .iter()
    .any(|k| resolved_weights.contains_key(*k));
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
        format: decoded.format,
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
        mode_a_heads_count: resolved_weights.len().max(7),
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
        envelope_bytes: decoded.envelope_bytes,
        u14_chars: decoded.u14_chars,
        u14_utf8_bytes: decoded.u14_utf8_bytes,
        u14_utf16_bytes: SHION_U14_PREFIX.len() * 2 + decoded.u14_chars * 2,
        homophone_weights_ribbon_chars: ribbon_chars,
        homophone_weights_ribbon_preview: preview,
    })
}

/// Inspects a `SHION1:...` Unicode brain pack string.
pub fn inspect_pack_u14(u14_text: &str) -> Result<PackInspectReport, String> {
    build_inspect_report(decode_pack_u14(u14_text)?)
}

/// Inspects a `SHU1` binary or `SHION1:` text pack payload.
pub fn inspect_pack_auto(bytes: &[u8]) -> Result<PackInspectReport, String> {
    build_inspect_report(decode_pack_auto_verified(bytes, None)?)
}
