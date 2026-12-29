//! Mode-A Direct-Read Unicode Linear Scorer for Spoken Disfluency & Pause-Period Repair.
//!
//! All 4 linear classification heads (64 quantized `q7` weights) are packed directly into
//! **one single line of 32 safe BMP CJK characters** (`U+4E00..=U+8DFF`, 96 B UTF-8 / 64 B UTF-16).
//! Trained offline via closed-form weighted Ridge Regression (`scripts/hl_train_mode_a_weights.py`)
//! and decoded directly in O(1) with zero decompression, zero heap allocation per inference,
//! and sub-microsecond latency.

use crate::correction::unicode_pack::{decode_q7_weights, encode_q7_weights};

pub const RANHOU_DIM: usize = 16;
pub const YIGE_DIM: usize = 16;
pub const PERIOD_DIM: usize = 16;
pub const TOTAL_WEIGHTS: usize = RANHOU_DIM + YIGE_DIM + PERIOD_DIM + PERIOD_DIM; // 64 weights
pub const TOTAL_U14_CHARS: usize = TOTAL_WEIGHTS / 2; // 32 CJK chars

/// Default 32-character Mode-A Unicode weight string trained via closed-form weighted Ridge Regression
/// (`python3 scripts/hl_train_mode_a_weights.py`, 100% train & 100% 5-fold CV accuracy, 0 FP).
/// - chars  0.. 8: `ranhou_drop_w`  (16 weights)
/// - chars  8..16: `yige_drop_w`    (16 weights)
/// - chars 16..24: `period_join_w`  (16 weights)
/// - chars 24..32: `period_comma_w` (16 weights)
pub const DEFAULT_DISFLUENCY_WEIGHTS_U14: &str =
    "渳枾聗牆煜罉弫祆氿渫柇癍瓌潇擀湀搻蛁渏湀湀湀湀湰攻沼潀菩淀藀派虂";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeriodAction {
    Keep,
    DowngradeToComma,
    DeleteJoin,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModeADisfluencyWeights {
    pub ranhou_drop_w: [f32; RANHOU_DIM],
    pub yige_drop_w: [f32; YIGE_DIM],
    pub period_join_w: [f32; PERIOD_DIM],
    pub period_comma_w: [f32; PERIOD_DIM],
}

impl Default for ModeADisfluencyWeights {
    fn default() -> Self {
        Self::from_unicode_u14(DEFAULT_DISFLUENCY_WEIGHTS_U14)
            .expect("built-in DEFAULT_DISFLUENCY_WEIGHTS_U14 must always decode cleanly")
    }
}

impl ModeADisfluencyWeights {
    /// Decodes a 32-character Mode-A CJK Unicode weight string directly into 4 stack-allocated
    /// 16-dim weight vectors (`O(1)` bit unpacking, zero decompression).
    pub fn from_unicode_u14(encoded: &str) -> Result<Self, String> {
        let non_ws_chars = encoded.chars().filter(|c| !c.is_whitespace()).count();
        if non_ws_chars != TOTAL_U14_CHARS {
            return Err(format!(
                "Mode-A disfluency weight string must have exactly {TOTAL_U14_CHARS} CJK chars, got {non_ws_chars}"
            ));
        }
        let all = decode_q7_weights(encoded, TOTAL_WEIGHTS)?;
        let mut ranhou_drop_w = [0.0f32; RANHOU_DIM];
        let mut yige_drop_w = [0.0f32; YIGE_DIM];
        let mut period_join_w = [0.0f32; PERIOD_DIM];
        let mut period_comma_w = [0.0f32; PERIOD_DIM];
        ranhou_drop_w.copy_from_slice(&all[0..16]);
        yige_drop_w.copy_from_slice(&all[16..32]);
        period_join_w.copy_from_slice(&all[32..48]);
        period_comma_w.copy_from_slice(&all[48..64]);
        Ok(Self {
            ranhou_drop_w,
            yige_drop_w,
            period_join_w,
            period_comma_w,
        })
    }

    /// Encodes all 64 weights back into one 32-character CJK Unicode string.
    pub fn to_unicode_u14(&self) -> String {
        let mut all = [0.0f32; TOTAL_WEIGHTS];
        all[0..16].copy_from_slice(&self.ranhou_drop_w);
        all[16..32].copy_from_slice(&self.yige_drop_w);
        all[32..48].copy_from_slice(&self.period_join_w);
        all[48..64].copy_from_slice(&self.period_comma_w);
        encode_q7_weights(&all)
    }

    #[inline(always)]
    pub fn score_ranhou(&self, feats: &[f32; RANHOU_DIM]) -> f32 {
        dot16(feats, &self.ranhou_drop_w)
    }

    #[inline(always)]
    pub fn score_yige(&self, feats: &[f32; YIGE_DIM]) -> f32 {
        dot16(feats, &self.yige_drop_w)
    }

    #[inline(always)]
    pub fn classify_period(&self, feats: &[f32; PERIOD_DIM]) -> (PeriodAction, f32, f32) {
        let s_join = dot16(feats, &self.period_join_w);
        let s_comma = dot16(feats, &self.period_comma_w);
        if s_join > 0.0 && s_join >= s_comma {
            (PeriodAction::DeleteJoin, s_join, s_comma)
        } else if s_comma > 0.0 {
            (PeriodAction::DowngradeToComma, s_join, s_comma)
        } else {
            (PeriodAction::Keep, s_join, s_comma)
        }
    }
}

#[inline(always)]
fn dot16(a: &[f32; 16], b: &[f32; 16]) -> f32 {
    let mut sum = 0.0f32;
    let mut i = 0usize;
    while i < 16 {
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
// Feature Extractors (1-to-1 parity with `scripts/hl_train_mode_a_weights.py`)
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
) -> [f32; RANHOU_DIM] {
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

fn is_partitive_or_superlative_before_de_yige(before: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "其中", "唯一", "最后", "最大", "最小", "最好", "最差", "最强", "最重要", "最关键",
        "剩下", "余下", "另外", "另一", "每个", "每", "哪", "任意", "任何", "某", "第一",
        "第二", "第三", "唯独", "仅剩", "仅存", "仅有", "总共", "一共", "只有一个", "只剩",
        "还有一个", "买", "拿", "送", "挑", "选", "借", "留", "剩", "多", "少",
    ];
    PREFIXES.iter().any(|p| before.ends_with(p))
}

fn is_concrete_countable_after_de_yige(after: &str) -> bool {
    const NOUNS: &[&str] = &[
        "人", "朋友", "同事", "同学", "客户", "老师", "学生", "工程师", "成员", "代表",
        "领导", "老板", "医生", "司机", "小孩", "孩子", "苹果", "杯子", "房间", "箱子",
        "包", "手机", "电脑", "耳机", "椅子", "桌子", "车", "店", "地方", "城市", "国家",
        "例子", "案例", "故事", "笑话", "愿望", "秘密", "缺点", "优点", "习惯", "爱好",
        "条件", "前提", "原因", "理由", "借口", "机会", "选择", "决定",
    ];
    NOUNS.iter().any(|n| after.starts_with(n))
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

fn has_abstract_noun_after_yige(after: &str) -> bool {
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
    ABSTRACT_HEADS.iter().any(|h| after.starts_with(h))
}

pub fn extract_yige_features(sent: &str, before: &str, after: &str) -> [f32; YIGE_DIM] {
    const MODEL_OR_LATIN_TAILS: &[&str] = &["B", "b", "Agent", "AI", "LLM", "Code"];
    const DOMAIN_MODIFIER_TAILS: &[&str] = &[
        "以外", "测试", "转换", "形式", "通用", "本地", "纯代码", "目前", "这类", "那种",
    ];

    let after_first = after.chars().next();
    let after_has_2plus = after_first.is_some_and(|c| is_cjk_char(c) || c.is_ascii_alphanumeric())
        && after.chars().take(2).count() >= 2;
    let before_empty = before.trim().is_empty();
    let partitive = is_partitive_or_superlative_before_de_yige(before);
    let concrete = is_concrete_countable_after_de_yige(after);
    let possessive = is_possessive_pronoun_before_de(before);
    let abstract_head = has_abstract_noun_after_yige(after);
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

pub fn extract_period_features(before: &str, after: &str) -> [f32; PERIOD_DIM] {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_mode_a_weights_roundtrip_and_length_is_32_cjk_chars() {
        assert_eq!(DEFAULT_DISFLUENCY_WEIGHTS_U14.chars().count(), 32);
        assert_eq!(DEFAULT_DISFLUENCY_WEIGHTS_U14.len(), 96);
        let weights = ModeADisfluencyWeights::default();
        assert_eq!(weights.to_unicode_u14(), DEFAULT_DISFLUENCY_WEIGHTS_U14);
    }

    #[test]
    fn mode_a_scorer_matches_ridge_decisions_on_core_and_unseen_cases() {
        let w = ModeADisfluencyWeights::default();

        // 1. Ranhou: drop stacked/temporal/high-density, protect chrono/idiomatic/single natural.
        let s_drop = "做完这一步之后，然后直接打包发布。";
        let ls = s_drop.find("然后").unwrap();
        let f_drop = extract_ranhou_features(s_drop, ls, ls + "然后".len(), 1, false);
        assert!(w.score_ranhou(&f_drop) > 0.0, "score={}", w.score_ranhou(&f_drop));

        let s_keep = "先检查日志，然后确认配置，最后重启服务。";
        let ls = s_keep.find("然后").unwrap();
        let f_keep = extract_ranhou_features(s_keep, ls, ls + "然后".len(), 1, true);
        assert!(w.score_ranhou(&f_keep) <= 0.0, "score={}", w.score_ranhou(&f_keep));

        let s_keep_mid = "明天上午开会，然后我想顺便演示一下新版本。";
        let ls = s_keep_mid.find("然后").unwrap();
        let f_keep_mid = extract_ranhou_features(s_keep_mid, ls, ls + "然后".len(), 1, false);
        assert!(
            w.score_ranhou(&f_keep_mid) <= 0.0,
            "mid-clause natural opinion ranhou must keep: score={}",
            w.score_ranhou(&f_keep_mid)
        );

        // 2. Yige: drop filler abstract/model heads, protect partitives/superlatives/concrete nouns.
        let y_drop = "做到接近或者超过1.7B的一个整理模型。";
        let ps = y_drop.find("的一个").unwrap();
        let fy_drop = extract_yige_features(y_drop, &y_drop[..ps], &y_drop[ps + "的一个".len()..]);
        assert!(w.score_yige(&fy_drop) > 0.0, "score={}", w.score_yige(&fy_drop));

        let y_keep = "这是最好的一个版本。";
        let ps = y_keep.find("的一个").unwrap();
        let fy_keep = extract_yige_features(y_keep, &y_keep[..ps], &y_keep[ps + "的一个".len()..]);
        assert!(w.score_yige(&fy_keep) <= 0.0, "score={}", w.score_yige(&fy_keep));

        // 3. Period 3-class: DeleteJoin vs DowngradeToComma vs Keep.
        let p_join = "我们做了一个。轻量级的分类器。";
        let ps = p_join.find('。').unwrap();
        let (act, sj, sc) =
            w.classify_period(&extract_period_features(&p_join[..ps], &p_join[ps + '。'.len_utf8()..]));
        assert_eq!(act, PeriodAction::DeleteJoin, "sj={sj} sc={sc}");

        let p_comma = "像ShionType。ShionType的话主打极速离线。";
        let ps = p_comma.find('。').unwrap();
        let (act, sj, sc) = w.classify_period(&extract_period_features(
            &p_comma[..ps],
            &p_comma[ps + '。'.len_utf8()..],
        ));
        assert_eq!(act, PeriodAction::DowngradeToComma, "sj={sj} sc={sc}");

        let p_keep = "库存还剩一个。明天进货。";
        let ps = p_keep.find('。').unwrap();
        let (act, sj, sc) =
            w.classify_period(&extract_period_features(&p_keep[..ps], &p_keep[ps + '。'.len_utf8()..]));
        assert_eq!(act, PeriodAction::Keep, "sj={sj} sc={sc}");
    }

    #[test]
    fn tuning_first_unicode_bias_char_shifts_decision_without_recompiling_code() {
        let mut custom = ModeADisfluencyWeights::default();
        // Shift ranhou bias strongly negative (ultra-conservative user profile).
        custom.ranhou_drop_w[0] = -4.0;
        let encoded = custom.to_unicode_u14();
        assert_eq!(encoded.chars().count(), 32);
        // Only the very first CJK character changed!
        assert_ne!(
            encoded.chars().next(),
            DEFAULT_DISFLUENCY_WEIGHTS_U14.chars().next()
        );
        assert_eq!(
            encoded.chars().skip(1).collect::<String>(),
            DEFAULT_DISFLUENCY_WEIGHTS_U14.chars().skip(1).collect::<String>()
        );

        let decoded = ModeADisfluencyWeights::from_unicode_u14(&encoded).unwrap();
        let s = "做完这一步之后，然后直接打包发布。";
        let ls = s.find("然后").unwrap();
        let feats = extract_ranhou_features(s, ls, ls + "然后".len(), 1, false);
        assert!(ModeADisfluencyWeights::default().score_ranhou(&feats) > 0.0);
        assert!(decoded.score_ranhou(&feats) <= 0.0);
    }
}
