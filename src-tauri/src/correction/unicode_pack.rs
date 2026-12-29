use std::collections::{HashMap, HashSet};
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

use crate::correction::builtin_lexicon_u14::BUILTIN_LEXICON_U14;
use crate::correction::mode_a_scorer::ModeADisfluencyWeights;

/// Safe BMP CJK Unified Ideographs block (`U+4E00..=U+8DFF`, 16,384 printable characters).
/// Each character encodes exactly 14 bits with zero escape/surrogate/whitespace issues.
pub const UNICODE_BASE: u32 = 0x4E00;
pub const UNICODE_RADIX: u32 = 16_384; // 2^14
pub const SHION_U14_PREFIX: &str = "SHION1:";

const ENVELOPE_MAGIC: [u8; 4] = *b"SHU1";
const FORMAT_VERSION: u8 = 2;
const FLAG_DEFLATE: u8 = 0x01;
const FLAG_HMAC_SHA256: u8 = 0x02;
const MAX_U14_CHARS: usize = 200_000;
const MAX_RAW_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
const CHECKSUM_LEN: usize = 8;
const HMAC_SIG_LEN: usize = 32;

const HL_PACKS_DIR_NAME: &str = "hl_packs";
const BUILTIN_OVERRIDE_FILENAME: &str = "builtin_override.u14";
const PERSONAL_PACK_FILENAME: &str = "personal.u14";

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

/// Global scoring thresholds/weights for Stage-2 phonetic & transliteration matching.
/// Serialized directly as a 4-character Mode-A Unicode weight string inside every `SHION1:` pack.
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
        Self {
            keep_score: 0.0,
            homophone_accept_score: 1.5,
            pos_strong_weight: 2.0,
            pos_weak_weight: 1.0,
            neg_cue_weight: 4.0,
            workforce_app_bonus: 2.2,
            paiban_plan_bonus: 0.7,
            translit_base_score: 3.0,
        }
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

// ---------------------------------------------------------------------------
// Declarative Lexicon Pack Schema (Auditable JSON <-> Binary <-> SHION-U14)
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HlLexiconPackSpec {
    #[serde(default = "default_pack_version")]
    pub pack_version: u16,
    #[serde(default = "default_pack_id")]
    pub pack_id: String,
    #[serde(default)]
    pub created_at_unix: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scoring_weights: Option<ScoringWeights>,
    /// Optional 32-character Mode-A direct-read CJK weight string for spoken disfluency
    /// (`ranhou_drop`, `yige_drop`, `period_join`, `period_comma`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disfluency_weights_u14: Option<String>,
    #[serde(default)]
    pub homophone_rules: Vec<HomophoneRuleSpec>,
    #[serde(default)]
    pub translit_rules: Vec<TranslitRuleSpec>,
    #[serde(default)]
    pub spaced_acronyms: Vec<String>,
    #[serde(default)]
    pub jinbu_verbs: Vec<String>,
}

impl HlLexiconPackSpec {
    /// Returns the concatenated Mode-A Unicode weight ribbon for all homophone rules (2 CJK chars/rule).
    pub fn homophone_weights_ribbon(&self) -> String {
        let mut out = String::with_capacity(self.homophone_rules.len() * 6);
        for rule in &self.homophone_rules {
            out.push_str(&rule.weights_to_unicode_u14());
        }
        out
    }
}

fn default_scenario_1() -> u8 {
    1
}
fn default_scenario_3() -> u8 {
    3
}
fn default_pack_version() -> u16 {
    1
}
fn default_pack_id() -> String {
    "personal".to_string()
}
fn is_false(v: &bool) -> bool {
    !*v
}

// ---------------------------------------------------------------------------
// Mode B: SHION1 CJK-14bit Envelope + Deflate + SHA-256 + Optional HMAC-SHA256
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct DecodedPack {
    pub spec: HlLexiconPackSpec,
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
    pub homophone_rule_count: usize,
    pub translit_rule_count: usize,
    pub spaced_acronym_count: usize,
    pub jinbu_verb_count: usize,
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
    // Canonical zero-padding check.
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

fn serialize_spec_binary(spec: &HlLexiconPackSpec) -> Result<(Vec<u8>, usize), String> {
    let mut pool = StringPoolBuilder::new();
    let pack_id_idx = pool.intern(&spec.pack_id)?;
    let (has_scoring, scoring_idx) = match &spec.scoring_weights {
        Some(sw) => (1u8, pool.intern(&sw.to_unicode_u14())?),
        None => (0u8, pool.intern("")?),
    };
    let (has_disfluency, disfluency_idx) = match &spec.disfluency_weights_u14 {
        Some(dw_str) => {
            // Validate strictly before packing so corrupt Mode-A weight strings can never enter a pack.
            let canonical = ModeADisfluencyWeights::from_unicode_u14(dw_str)?.to_unicode_u14();
            (1u8, pool.intern(&canonical)?)
        }
        None => (0u8, pool.intern("")?),
    };

    let mut body = Vec::with_capacity(8192);

    // 1. Homophone rules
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

    // 2. Translit rules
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

    // 3. Spaced acronyms + Jinbu verbs
    for list in [&spec.spaced_acronyms, &spec.jinbu_verbs] {
        let n = u16::try_from(list.len())
            .map_err(|_| "lexicon list exceeded 65,535 items".to_string())?;
        push_u16(&mut body, n);
        for item in list {
            let id = pool.intern(item)?;
            push_u16(&mut body, id);
        }
    }

    // Assemble final binary: header + string pool + body
    let unique_strings = pool.strings.len();
    let mut raw = Vec::with_capacity(body.len() + unique_strings * 10 + 36);
    push_u16(&mut raw, spec.pack_version);
    push_u64(&mut raw, spec.created_at_unix);
    push_u16(&mut raw, pack_id_idx);
    raw.push(has_scoring);
    push_u16(&mut raw, scoring_idx);
    raw.push(has_disfluency);
    push_u16(&mut raw, disfluency_idx);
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

fn deserialize_spec_binary(
    raw: &[u8],
    format_version: u8,
) -> Result<(HlLexiconPackSpec, usize), String> {
    let mut r = BinReader::new(raw);
    let pack_version = r.read_u16()?;
    let created_at_unix = r.read_u64()?;
    let pack_id_idx = r.read_u16()?;
    let has_scoring = r.read_u8()?;
    let scoring_idx = r.read_u16()?;
    let (has_disfluency, disfluency_idx) = if format_version >= 2 {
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
    let scoring_weights = if has_scoring != 0 {
        let sw_str = pool_get(&pool, scoring_idx)?;
        Some(ScoringWeights::from_unicode_u14(&sw_str)?)
    } else {
        None
    };
    let disfluency_weights_u14 = if has_disfluency != 0 {
        let dw_str = pool_get(&pool, disfluency_idx)?;
        // Validate strictly on decode.
        let canonical = ModeADisfluencyWeights::from_unicode_u14(&dw_str)?.to_unicode_u14();
        Some(canonical)
    } else {
        None
    };

    let h_count = r.read_u16()? as usize;
    let mut homophone_rules = Vec::with_capacity(h_count);
    for _ in 0..h_count {
        let wrong = pool_get(&pool, r.read_u16()?)?;
        let right = pool_get(&pool, r.read_u16()?)?;
        let prev_char_block = pool_get(&pool, r.read_u16()?)?;
        let next_char_block = pool_get(&pool, r.read_u16()?)?;
        let scenario_id = r.read_u8()?;
        let flags = r.read_u8()?;
        let base_score = dequantize_q7(r.read_u8()?);
        let scene_bonus_coding = dequantize_q7(r.read_u8()?);
        let scene_penalty_doc = dequantize_q7(r.read_u8()?);
        let pos_strong = r.read_pool_list(&pool)?;
        let pos_weak = r.read_pool_list(&pool)?;
        let neg_cues = r.read_pool_list(&pool)?;
        let next_prefix_block = r.read_pool_list(&pool)?;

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
        let alias = pool_get(&pool, r.read_u16()?)?;
        let canonical = pool_get(&pool, r.read_u16()?)?;
        let prev_char_block = pool_get(&pool, r.read_u16()?)?;
        let next_char_block = pool_get(&pool, r.read_u16()?)?;
        let scenario_id = r.read_u8()?;
        let flags = r.read_u8()?;
        let pos_cues = r.read_pool_list(&pool)?;
        let neg_cues = r.read_pool_list(&pool)?;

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

    let spaced_acronyms = r.read_pool_list(&pool)?;
    let jinbu_verbs = r.read_pool_list(&pool)?;

    if r.pos != raw.len() {
        return Err(format!(
            "SHION-U14 payload has {} trailing unread bytes",
            raw.len() - r.pos
        ));
    }

    Ok((
        HlLexiconPackSpec {
            pack_version,
            pack_id,
            created_at_unix,
            scoring_weights,
            disfluency_weights_u14,
            homophone_rules,
            translit_rules,
            spaced_acronyms,
            jinbu_verbs,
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

/// Encodes a declarative `HlLexiconPackSpec` into a compact, checksummed `SHION1:...` CJK-14bit string.
pub fn encode_pack_u14(spec: &HlLexiconPackSpec) -> Result<String, String> {
    encode_pack_u14_internal(spec, None)
}

/// Encodes and signs a `HlLexiconPackSpec` using HMAC-SHA256 for verified cloud OTA updates.
pub fn encode_pack_u14_signed(spec: &HlLexiconPackSpec, hmac_key: &[u8]) -> Result<String, String> {
    encode_pack_u14_internal(spec, Some(hmac_key))
}

fn encode_pack_u14_internal(
    spec: &HlLexiconPackSpec,
    hmac_key: Option<&[u8]>,
) -> Result<String, String> {
    let (raw, _unique) = serialize_spec_binary(spec)?;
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

/// Decodes and checksum-verifies a `SHION1:...` CJK-14bit Unicode pack string.
pub fn decode_pack_u14(u14_text: &str) -> Result<DecodedPack, String> {
    decode_pack_u14_verified(u14_text, None)
}

/// Decodes a `SHION1:...` pack and, when `hmac_key` is `Some`, enforces HMAC-SHA256 signature validation.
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
    if version != 1 && version != FORMAT_VERSION {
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
        return Err("SHION-U14 SHA-256 checksum verification failed (pack corrupted or tampered)".to_string());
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
    let mut out = String::with_capacity(SHION_U14_PREFIX.len() + clean.len() * 3 + clean.len() / step + 4);
    out.push_str(SHION_U14_PREFIX);
    for (idx, ch) in clean.iter().enumerate() {
        if idx > 0 && idx % step == 0 {
            out.push('\n');
        }
        out.push(*ch);
    }
    out
}

/// Inspects a `SHION1:...` Unicode pack and returns a human/UI-friendly verification report.
pub fn inspect_pack_u14(u14_text: &str) -> Result<PackInspectReport, String> {
    let decoded = decode_pack_u14(u14_text)?;
    let sw = decoded.spec.scoring_weights.unwrap_or_default();
    let dw = decoded
        .spec
        .disfluency_weights_u14
        .as_deref()
        .and_then(|s| ModeADisfluencyWeights::from_unicode_u14(s).ok())
        .unwrap_or_default();
    let ribbon = decoded.spec.homophone_weights_ribbon();
    let ribbon_chars = ribbon.chars().count();
    let preview: String = ribbon.chars().take(32).collect();
    Ok(PackInspectReport {
        pack_id: decoded.spec.pack_id,
        pack_version: decoded.spec.pack_version,
        created_at_unix: decoded.spec.created_at_unix,
        sha256_hex: decoded.sha256_hex,
        signed: decoded.signed,
        scoring_weights_u14: sw.to_unicode_u14(),
        has_custom_scoring_weights: decoded.spec.scoring_weights.is_some(),
        disfluency_weights_u14: dw.to_unicode_u14(),
        has_custom_disfluency_weights: decoded.spec.disfluency_weights_u14.is_some(),
        homophone_rule_count: decoded.spec.homophone_rules.len(),
        translit_rule_count: decoded.spec.translit_rules.len(),
        spaced_acronym_count: decoded.spec.spaced_acronyms.len(),
        jinbu_verb_count: decoded.spec.jinbu_verbs.len(),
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
// Layered Merge & Pre-Indexed Runtime Store (Zero Per-Utterance Decode Cost)
// ---------------------------------------------------------------------------

/// Merges a personal/overlay pack on top of a base pack.
/// - `disabled: true` removes matching rules (by `(wrong, right)` or all rules matching `wrong` when `right` is empty; same for `(alias, canonical)` case-insensitively).
/// - Active overlay rules replace matching base rules in-place or append if new.
/// - `scoring_weights` and `disfluency_weights_u14` in `overlay` override base weights when present.
pub fn merge_packs(base: &HlLexiconPackSpec, overlay: &HlLexiconPackSpec) -> HlLexiconPackSpec {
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

    let mut spaced_acronyms = base.spaced_acronyms.clone();
    let mut acr_seen: HashSet<String> = spaced_acronyms.iter().cloned().collect();
    for item in &overlay.spaced_acronyms {
        let upper = item.to_ascii_uppercase();
        if acr_seen.insert(upper.clone()) {
            spaced_acronyms.push(upper);
        }
    }

    let mut jinbu_verbs = base.jinbu_verbs.clone();
    let mut verb_seen: HashSet<String> = jinbu_verbs.iter().cloned().collect();
    for item in &overlay.jinbu_verbs {
        if verb_seen.insert(item.clone()) {
            jinbu_verbs.push(item.clone());
        }
    }

    HlLexiconPackSpec {
        pack_version: base.pack_version,
        pack_id: base.pack_id.clone(),
        created_at_unix: base.created_at_unix.max(overlay.created_at_unix),
        scoring_weights: overlay.scoring_weights.or(base.scoring_weights),
        disfluency_weights_u14: overlay
            .disfluency_weights_u14
            .clone()
            .or_else(|| base.disfluency_weights_u14.clone()),
        homophone_rules,
        translit_rules,
        spaced_acronyms,
        jinbu_verbs,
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
    pub builtin_u14_chars: usize,
    pub builtin_u14_utf8_bytes: usize,
    pub active_sha256_hex: String,
    pub scoring_weights_u14: String,
    pub disfluency_weights_u14: String,
    pub last_warning: Option<String>,
}

#[derive(Debug, Clone)]
pub struct LoadedLexiconPack {
    pub scoring: ScoringWeights,
    pub disfluency_weights: ModeADisfluencyWeights,
    pub homophone_rules: Vec<RuntimeHomophoneRule>,
    pub translit_rules: Vec<RuntimeTranslitRule>,
    pub spaced_acronyms: HashSet<String>,
    pub jinbu_verbs: Vec<String>,
    pub merged_spec: HlLexiconPackSpec,
    pub personal_spec: Option<HlLexiconPackSpec>,
    pub status: HlPackRuntimeStatus,
}

impl LoadedLexiconPack {
    pub fn from_specs(
        base: &HlLexiconPackSpec,
        personal: Option<&HlLexiconPackSpec>,
        has_builtin_override: bool,
        last_warning: Option<String>,
    ) -> Self {
        let merged = match personal {
            Some(overlay) => merge_packs(base, overlay),
            None => base.clone(),
        };
        let scoring = merged.scoring_weights.unwrap_or_default();
        let disfluency_weights = merged
            .disfluency_weights_u14
            .as_deref()
            .and_then(|s| ModeADisfluencyWeights::from_unicode_u14(s).ok())
            .unwrap_or_default();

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

        let spaced_acronyms: HashSet<String> = merged.spaced_acronyms.iter().cloned().collect();
        let jinbu_verbs = merged.jinbu_verbs.clone();

        let active_sha256_hex = serialize_spec_binary(&merged)
            .map(|(raw, _)| hex_encode_lower(&sha256_bytes(&raw)))
            .unwrap_or_default();
        let builtin_u14_chars = BUILTIN_LEXICON_U14
            .trim()
            .strip_prefix(SHION_U14_PREFIX)
            .unwrap_or(BUILTIN_LEXICON_U14)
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
            homophone_rule_count: homophone_rules.len(),
            translit_rule_count: translit_rules.len(),
            spaced_acronym_count: spaced_acronyms.len(),
            jinbu_verb_count: jinbu_verbs.len(),
            builtin_u14_chars,
            builtin_u14_utf8_bytes: SHION_U14_PREFIX.len() + builtin_u14_chars * 3,
            active_sha256_hex,
            scoring_weights_u14: scoring.to_unicode_u14(),
            disfluency_weights_u14: disfluency_weights.to_unicode_u14(),
            last_warning,
        };

        Self {
            scoring,
            disfluency_weights,
            homophone_rules,
            translit_rules,
            spaced_acronyms,
            jinbu_verbs,
            merged_spec: merged,
            personal_spec: personal.cloned(),
            status,
        }
    }
}

static BUILTIN_SPEC_CACHE: OnceLock<HlLexiconPackSpec> = OnceLock::new();
static ACTIVE_LEXICON_STORE: OnceLock<RwLock<Arc<LoadedLexiconPack>>> = OnceLock::new();

/// Decodes and caches the compiled-in `SHION-U14` lexicon specification.
pub fn builtin_pack_spec() -> &'static HlLexiconPackSpec {
    BUILTIN_SPEC_CACHE.get_or_init(|| {
        decode_pack_u14(BUILTIN_LEXICON_U14)
            .expect("built-in SHION-U14 lexicon pack must always decode cleanly")
            .spec
    })
}

fn active_store() -> &'static RwLock<Arc<LoadedLexiconPack>> {
    ACTIVE_LEXICON_STORE.get_or_init(|| {
        let base = builtin_pack_spec();
        RwLock::new(Arc::new(LoadedLexiconPack::from_specs(
            base, None, false, None,
        )))
    })
}

#[cfg(test)]
thread_local! {
    static TEST_LEXICON_OVERRIDE: std::cell::RefCell<Option<Arc<LoadedLexiconPack>>> =
        const { std::cell::RefCell::new(None) };
}

/// Returns the active pre-indexed lexicon pack (O(1) `Arc` clone, zero decoding per utterance).
pub fn active_lexicon() -> Arc<LoadedLexiconPack> {
    #[cfg(test)]
    if let Some(local) = TEST_LEXICON_OVERRIDE.with(|cell| cell.borrow().clone()) {
        return local;
    }
    active_store()
        .read()
        .expect("active lexicon lock poisoned")
        .clone()
}

pub fn current_pack_status() -> HlPackRuntimeStatus {
    active_lexicon().status.clone()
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
    // On Windows fs::rename fails if target exists; remove first best-effort.
    #[cfg(target_os = "windows")]
    if path.exists() {
        let _ = fs::remove_file(path);
    }
    fs::rename(&tmp, path)
        .map_err(|e| format!("failed to commit pack {}: {e}", path.display()))?;
    Ok(())
}

/// Loads optional `builtin_override.u14` and `personal.u14` from `<data_dir>/hl_packs/`.
/// Never panics or aborts startup: invalid files produce a diagnostic warning and safely fall back.
pub fn init_runtime_packs(data_dir: &Path) -> HlPackRuntimeStatus {
    let dir = hl_packs_dir(data_dir);
    let builtin = builtin_pack_spec();
    let mut warnings: Vec<String> = Vec::new();

    let (base_spec, has_builtin_override) = {
        let override_path = dir.join(BUILTIN_OVERRIDE_FILENAME);
        if override_path.exists() {
            match fs::read_to_string(&override_path)
                .map_err(|e| format!("read {}: {e}", override_path.display()))
                .and_then(|txt| decode_pack_u14(&txt))
            {
                Ok(decoded) if decoded.spec.pack_version >= builtin.pack_version => {
                    (decoded.spec, true)
                }
                Ok(decoded) => {
                    warnings.push(format!(
                        "ignored stale builtin_override.u14 (v{} < built-in v{})",
                        decoded.spec.pack_version, builtin.pack_version
                    ));
                    (builtin.clone(), false)
                }
                Err(err) => {
                    warnings.push(format!("ignored invalid builtin_override.u14: {err}"));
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
    let loaded = Arc::new(LoadedLexiconPack::from_specs(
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
    // Reload full layered stack from disk so builtin_override + new personal pack stay in sync.
    let status = init_runtime_packs(data_dir);
    if status.has_personal_overlay {
        Ok(status)
    } else {
        // Fallback: directly apply validated decoded pack in-memory.
        let base = builtin_pack_spec();
        let loaded = Arc::new(LoadedLexiconPack::from_specs(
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

/// Removes `<data_dir>/hl_packs/personal.u14` (if present) and hot-reloads the base pack.
pub fn clear_personal_pack(data_dir: &Path) -> Result<HlPackRuntimeStatus, String> {
    let path = hl_packs_dir(data_dir).join(PERSONAL_PACK_FILENAME);
    if path.exists() {
        fs::remove_file(&path)
            .map_err(|e| format!("failed to remove {}: {e}", path.display()))?;
    }
    Ok(init_runtime_packs(data_dir))
}

/// Exports either the active personal overlay pack (`include_builtin = false`) or the full
/// merged pack (`include_builtin = true`) as a copy-pasteable `SHION1:...` Unicode string.
pub fn export_active_pack_u14(include_builtin: bool) -> Result<String, String> {
    let loaded = active_lexicon();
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
/// - `None`: resets active lexicon back to the compiled-in built-in pack.
/// - `Some((spec, false))`: hot-loads `spec` as a personal overlay on top of built-in.
/// - `Some((spec, true))`: hot-loads `spec` as a complete replacement of built-in.
pub fn set_eval_pack_override(
    candidate: Option<(HlLexiconPackSpec, bool)>,
) -> HlPackRuntimeStatus {
    let builtin = builtin_pack_spec();
    let loaded = match candidate {
        None => LoadedLexiconPack::from_specs(builtin, None, false, None),
        Some((spec, false)) => LoadedLexiconPack::from_specs(builtin, Some(&spec), false, None),
        Some((spec, true)) => LoadedLexiconPack::from_specs(&spec, None, true, None),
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

    // Serialize tests that temporarily mutate the global ACTIVE_LEXICON_STORE.
    static RUNTIME_PACK_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn mode_a_q7_roundtrips_every_valid_tenth_without_float_drift() {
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

        let sw = ScoringWeights::default();
        let sw_u14 = sw.to_unicode_u14();
        assert_eq!(sw_u14.chars().count(), 4);
        assert_eq!(ScoringWeights::from_unicode_u14(&sw_u14).unwrap(), sw);
    }

    #[test]
    fn mode_b_shion_u14_roundtrips_and_rejects_tampering_and_bad_hmac() {
        let spec = HlLexiconPackSpec {
            pack_version: 3,
            pack_id: "test-pack".to_string(),
            created_at_unix: 1_767_014_400,
            scoring_weights: Some(ScoringWeights::default()),
            disfluency_weights_u14: Some(
                crate::correction::mode_a_scorer::DEFAULT_DISFLUENCY_WEIGHTS_U14.to_string(),
            ),
            homophone_rules: vec![HomophoneRuleSpec {
                wrong: "旧片".to_string(),
                right: "纠偏".to_string(),
                scenario_id: 1,
                pos_strong: vec!["引擎".to_string(), "语音".to_string()],
                pos_weak: vec!["模型".to_string()],
                neg_cues: vec!["电影".to_string(), "老电影".to_string()],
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
            spaced_acronyms: vec!["HL".to_string()],
            jinbu_verbs: vec!["演化".to_string()],
        };

        let key = b"shion-slow-loop-signing-key";
        let signed_u14 = encode_pack_u14_signed(&spec, key).expect("encode signed");
        assert!(signed_u14.starts_with(SHION_U14_PREFIX));

        // Wrapped formatting with newlines decodes cleanly.
        let wrapped = wrap_u14_lines(&signed_u14, 16);
        let decoded = decode_pack_u14_verified(&wrapped, Some(key)).expect("decode verified");
        assert!(decoded.signed);
        assert_eq!(decoded.spec, spec);

        // Wrong HMAC key must fail.
        assert!(decode_pack_u14_verified(&wrapped, Some(b"wrong-key")).is_err());

        // Unsigned pack rejected when HMAC verification is required.
        let unsigned_u14 = encode_pack_u14(&spec).expect("encode unsigned");
        assert!(decode_pack_u14_verified(&unsigned_u14, Some(key)).is_err());

        // Flipping a single CJK character must trigger checksum/frame failure.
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

    fn with_thread_local_overlay<F: FnOnce()>(overlay: &HlLexiconPackSpec, f: F) {
        let base = builtin_pack_spec();
        let loaded = Arc::new(LoadedLexiconPack::from_specs(
            base,
            Some(overlay),
            false,
            None,
        ));
        TEST_LEXICON_OVERRIDE.with(|cell| *cell.borrow_mut() = Some(loaded));
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                TEST_LEXICON_OVERRIDE.with(|cell| *cell.borrow_mut() = None);
            }
        }
        let _reset = Reset;
        f();
    }

    #[test]
    fn personal_u14_tombstone_and_scoring_override_affect_live_engine_isolated() {
        let mut conservative_dw = ModeADisfluencyWeights::default();
        conservative_dw.ranhou_drop_w[0] = -5.0; // ultra-conservative: keep `然后` even after `之后，`
        let overlay = HlLexiconPackSpec {
            pack_version: 2,
            pack_id: "isolated-tombstone-test".to_string(),
            created_at_unix: 1_767_014_500,
            scoring_weights: None,
            disfluency_weights_u14: Some(conservative_dw.to_unicode_u14()),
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
            spaced_acronyms: vec!["U14".to_string()],
            jinbu_verbs: vec![],
        };

        // Baseline: built-in leaves `旧片引擎` alone, repairs `人员排版`, and cleans `之后，然后`.
        let before = CorrectionEngine::run(&CorrectionInput::for_dictation(
            "告诉下我这个旧片引擎目前的大小是多少？",
            true,
            None,
            &[],
            None,
        ));
        assert!(before.text.contains("旧片引擎"), "got {}", before.text);

        let before_ranhou = CorrectionEngine::run(&CorrectionInput::for_dictation(
            "做完测试之后，然后把报告发到群里。",
            true,
            None,
            &[],
            None,
        ));
        assert!(!before_ranhou.text.contains("然后"), "got {}", before_ranhou.text);

        with_thread_local_overlay(&overlay, || {
            let after = CorrectionEngine::run(&CorrectionInput::for_dictation(
                "告诉下我这个旧片引擎目前的大小是多少？",
                true,
                None,
                &[],
                None,
            ));
            assert!(after.text.contains("纠偏引擎"), "got {}", after.text);

            // Mode-A conservative weight override keeps `之后，然后` live with zero restart!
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

            // Negative guard still protects `看旧片电影`.
            let neg = CorrectionEngine::run(&CorrectionInput::for_dictation(
                "周末在家看旧片电影很放松。",
                true,
                None,
                &[],
                None,
            ));
            assert!(neg.text.contains("旧片电影"), "got {}", neg.text);

            // Disabled built-in `排版 -> 排班` must stay suppressed while overlay is active.
            let disabled_check = CorrectionEngine::run(&CorrectionInput::for_dictation(
                "明天车间人员排版需要重新确认。",
                true,
                None,
                &[],
                None,
            ));
            assert!(
                disabled_check.text.contains("人员排版"),
                "tombstone should suppress built-in rule: {}",
                disabled_check.text
            );
        });
    }

    #[test]
    fn disk_personal_u14_hot_reload_export_and_corrupt_fallback() {
        let _guard = RUNTIME_PACK_TEST_LOCK.lock().unwrap();
        let tmp_dir = std::env::temp_dir().join(format!(
            "shion_u14_disk_hot_reload_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);

        // Strictly additive personal rule so concurrent test threads never observe regressions.
        let personal = HlLexiconPackSpec {
            pack_version: 2,
            pack_id: "user-personal-disk".to_string(),
            created_at_unix: 1_767_014_600,
            scoring_weights: None,
            disfluency_weights_u14: None,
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
            spaced_acronyms: vec![],
            jinbu_verbs: vec![],
        };
        let personal_u14 = encode_pack_u14(&personal).expect("encode personal");
        let st = apply_personal_pack_u14(&tmp_dir, &personal_u14).expect("apply personal.u14");
        assert!(st.has_personal_overlay);
        assert_eq!(st.personal_pack_id.as_deref(), Some("user-personal-disk"));
        assert!(hl_packs_dir(&tmp_dir).join(PERSONAL_PACK_FILENAME).exists());

        // Export personal pack round-trips cleanly.
        let exported = export_active_pack_u14(false).expect("export personal");
        assert_eq!(decode_pack_u14(&exported).unwrap().spec, personal);

        // Corrupt file on disk produces warning and cleanly falls back to built-in without panicking.
        fs::write(
            hl_packs_dir(&tmp_dir).join(PERSONAL_PACK_FILENAME),
            "SHION1:一二三四五六",
        )
        .unwrap();
        let fallback = init_runtime_packs(&tmp_dir);
        assert!(!fallback.has_personal_overlay);
        assert!(fallback.last_warning.is_some());

        // Clean up and restore built-in state.
        let cleared = clear_personal_pack(&tmp_dir).expect("clear personal");
        assert!(!cleared.has_personal_overlay);
        let _ = fs::remove_dir_all(&tmp_dir);
        set_eval_pack_override(None);
    }

    #[test]
    fn builtin_u14_stays_in_sync_with_canonical_json_source() {
        let json_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/hl_lexicon_rules.json");
        let json_text = fs::read_to_string(&json_path)
            .expect("canonical src-tauri/assets/hl_lexicon_rules.json must exist");
        let json_spec: HlLexiconPackSpec =
            serde_json::from_str(&json_text).expect("parse hl_lexicon_rules.json");
        let decoded = decode_pack_u14(BUILTIN_LEXICON_U14).expect("decode BUILTIN_LEXICON_U14");
        assert_eq!(
            decoded.spec, json_spec,
            "BUILTIN_LEXICON_U14 is out of sync with assets/hl_lexicon_rules.json; re-run shion_hl_bench pack"
        );
        assert_eq!(decoded.spec.homophone_rules.len(), 34);
        assert_eq!(decoded.spec.translit_rules.len(), 107);
        assert_eq!(decoded.spec.spaced_acronyms.len(), 91);
        assert_eq!(decoded.spec.jinbu_verbs.len(), 50);
    }

    #[test]
    fn builtin_override_version_gate_rejects_stale_and_accepts_newer() {
        let _guard = RUNTIME_PACK_TEST_LOCK.lock().unwrap();
        let tmp_dir = std::env::temp_dir().join(format!(
            "shion_u14_override_gate_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp_dir);
        let packs_dir = hl_packs_dir(&tmp_dir);
        fs::create_dir_all(&packs_dir).unwrap();

        // Stale v0 override must be ignored with a warning.
        let mut stale = builtin_pack_spec().clone();
        stale.pack_version = 0;
        let stale_u14 = encode_pack_u14(&stale).unwrap();
        fs::write(packs_dir.join(BUILTIN_OVERRIDE_FILENAME), stale_u14).unwrap();
        let st_stale = init_runtime_packs(&tmp_dir);
        assert!(!st_stale.has_builtin_override);
        assert!(st_stale
            .last_warning
            .as_deref()
            .is_some_and(|w| w.contains("stale")));

        // Newer v2 override (additive copy of builtin) must activate cleanly.
        let mut newer = builtin_pack_spec().clone();
        newer.pack_version = builtin_pack_spec().pack_version + 1;
        newer.pack_id = "shion-ota-v2".to_string();
        let newer_u14 = encode_pack_u14(&newer).unwrap();
        fs::write(packs_dir.join(BUILTIN_OVERRIDE_FILENAME), newer_u14).unwrap();
        let st_newer = init_runtime_packs(&tmp_dir);
        assert!(st_newer.has_builtin_override);
        assert_eq!(st_newer.active_pack_id, "shion-ota-v2");
        assert_eq!(st_newer.base_version, newer.pack_version);

        // Clean up and restore built-in pack.
        let _ = fs::remove_dir_all(&tmp_dir);
        set_eval_pack_override(None);
    }
}
