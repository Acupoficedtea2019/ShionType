use std::ops::Range;

use crate::correction::types::{AppliedEdit, CorrectionInput, EditOpKind, ProtectionMask};

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

fn is_digit_char(ch: char) -> bool {
    ch.is_ascii_digit()
        || matches!(
            ch,
            '零' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十'
                | '百' | '千' | '万' | '亿'
        )
}

fn is_pause_punct(ch: char) -> bool {
    matches!(ch, '，' | ',' | '、' | '；' | ';')
}

fn is_sentence_end(ch: char) -> bool {
    matches!(ch, '。' | '！' | '？' | '!' | '?' | '\n' | '\r')
}

fn is_trailing_incomplete_repair_cue(text: &str) -> bool {
    let trimmed = text.trim_end_matches(|c: char| {
        c.is_whitespace() || matches!(c, '，' | ',' | '。' | '；' | ';' | '：' | ':' | '、' | '…' | '.')
    });
    const CUES: &[&str] = &[
        "不对", "说错了", "口误", "写错了", "讲错了", "打错了", "念错了", "更正", "改成", "换成",
    ];
    CUES.iter().any(|cue| trimmed.ends_with(cue))
}

/// Computes defensive inline protected byte ranges (quotes, backticks, URLs) so
/// edits never corrupt quoted speech even if an upstream stage shifted byte offsets.
fn collect_inline_locked_ranges(text: &str) -> Vec<Range<usize>> {
    if !text.contains(['“', '「', '『', '《', '‘', '"', '`']) && !text.contains("http") {
        return Vec::new();
    }
    let mut ranges = Vec::new();
    let pairs = [
        ('“', '”'),
        ('「', '」'),
        ('『', '』'),
        ('《', '》'),
        ('‘', '’'),
        ('"', '"'),
        ('`', '`'),
    ];
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let (sb, ch) = chars[i];
        if let Some(&(_, close)) = pairs.iter().find(|&&(open, _)| open == ch) {
            let mut found = None;
            for &(cb, c2) in &chars[i + 1..] {
                if c2 == close {
                    found = Some(cb + c2.len_utf8());
                    break;
                }
            }
            if let Some(eb) = found {
                ranges.push(sb..eb);
                while i < chars.len() && chars[i].0 < eb {
                    i += 1;
                }
                continue;
            }
        }
        let rest = &text[sb..];
        if rest.starts_with("http://") || rest.starts_with("https://") {
            let mut j = i;
            while j < chars.len() {
                let c2 = chars[j].1;
                if c2.is_whitespace() || matches!(c2, '，' | '。' | '！' | '？' | ')' | '）' | ',' | ';') {
                    break;
                }
                j += 1;
            }
            let eb = chars.get(j).map(|x| x.0).unwrap_or(text.len());
            ranges.push(sb..eb);
            i = j;
            continue;
        }
        i += 1;
    }
    ranges
}

fn is_locked(
    mask: &ProtectionMask,
    inline_locks: &[Range<usize>],
    start: usize,
    end: usize,
    text_len: usize,
) -> bool {
    let range = start..end;
    // Only trust mask ranges when they lie inside current text bounds cleanly.
    let mask_hit = mask
        .locked_byte_ranges
        .iter()
        .any(|locked| locked.end <= text_len && locked.start < range.end && range.start < locked.end);
    if mask_hit {
        return true;
    }
    inline_locks
        .iter()
        .any(|locked| locked.start < range.end && range.start < locked.end)
}

fn should_drop_both_commas_for_hesitation(left: &str, right: &str) -> bool {
    let left_trim = left.trim_end();
    let right_trim = right.trim_start();
    if left_trim.is_empty() || right_trim.is_empty() {
        return true;
    }
    // Keep one comma when the right side starts a new clause/subject/conjunction.
    const KEEP_COMMA_RIGHT: &[&str] = &[
        "然后", "不过", "但是", "可是", "然而", "所以", "因为", "而且", "并且", "如果", "虽然",
        "另外", "同时", "还有", "其实", "还是", "或者", "明天", "今天", "昨天", "后天", "咱们",
        "我们", "你们", "他们", "大家", "我", "你", "他", "她", "这", "那", "首先", "其次",
        "最后", "接着",
    ];
    // Drop both commas when the right side directly continues the predicate/adverbial.
    const DROP_COMMA_RIGHT: &[&str] = &[
        "大概", "大约", "应该", "应当", "可能", "也许", "估计", "差不多", "左右", "比较", "非常",
        "特别", "挺", "很", "太", "有点", "需要", "要", "会", "能", "可以", "是", "有", "没有",
        "正在", "已经", "还", "也", "都", "就", "才", "只", "先", "再", "又", "最", "更", "不",
        "没", "总共", "一共", "合计", "偏低", "偏高", "是多少", "怎么样", "如何",
    ];
    if DROP_COMMA_RIGHT.iter().any(|p| right_trim.starts_with(p)) {
        return true;
    }
    if KEEP_COMMA_RIGHT.iter().any(|p| right_trim.starts_with(p)) {
        return false;
    }
    // If left ends with a sentence-particle/verb completion, keep one comma.
    if ["一下", "了", "吧", "呢", "啊", "吗", "好", "行", "对", "是的", "知道", "没问题"]
        .iter()
        .any(|s| left_trim.ends_with(s))
    {
        return false;
    }
    // Default for pure hesitation vocalizations mid-clause: keep flow seamless.
    true
}

fn is_expressive_exclamation_remainder(remainder: &str) -> bool {
    (remainder.contains('！') || remainder.contains('!'))
        && ["太", "真", "好", "哇", "竟然", "居然", "没想到", "天哪", "天啊"]
            .iter()
            .any(|k| remainder.contains(k))
}

fn is_protected_emphasis_word(word: &str) -> bool {
    matches!(
        word,
        "可以" | "好的" | "好吧" | "行行" | "对对" | "是是" | "不不" | "好好" | "行啊" | "对啊"
            | "是的" | "谢谢" | "抱歉" | "加油" | "慢慢" | "非常" | "十分" | "特别" | "真的"
            | "确实" | "当然" | "肯定" | "完全" | "一定" | "千万" | "务必" | "绝对" | "收到"
            | "明白" | "知道" | "了解" | "不错" | "厉害" | "辛苦" | "客气" | "没问题" | "等等"
            | "拜拜" | "哈哈" | "呵呵" | "嘿嘿" | "嘻嘻" | "呜呜" | "哇哇" | "哎呀" | "不错不错"
            | "太好了" | "没关系" | "对不起" | "请进" | "欢迎" | "早安" | "晚安" | "你好"
            | "恭喜" | "加油加油" | "开心" | "高兴" | "热闹" | "大大" | "小小" | "多多" | "少少"
            | "轻轻" | "悄悄" | "刚刚" | "常常" | "往往" | "天天" | "年年" | "人人" | "家家"
            | "看看" | "说说" | "想想" | "试试" | "聊聊" | "问问" | "查查" | "找找" | "走走"
            | "坐坐" | "听听" | "写写" | "改改" | "调调" | "帮帮" | "点点" | "拍拍" | "换换"
            | "选选" | "动动" | "停停" | "歇歇" | "玩玩" | "学学" | "练练" | "比比" | "分分"
    )
}

fn is_abab_verb_reduplication(word: &str) -> bool {
    matches!(
        word,
        "研究" | "讨论" | "商量" | "考虑" | "检查" | "整理" | "学习" | "了解" | "体验" | "感受"
            | "观察" | "调查" | "打听" | "打扫" | "收拾" | "活动" | "锻炼" | "休息" | "放松"
            | "庆祝" | "感谢" | "招待" | "照顾" | "安慰" | "鼓励" | "提醒" | "沟通" | "联系"
            | "交流" | "切磋" | "练习" | "复习" | "预习" | "准备" | "策划" | "规划" | "安排"
            | "协调" | "确认" | "核实" | "核对" | "统计" | "计算" | "分析" | "评估" | "测试"
            | "验证" | "调试" | "优化" | "改进" | "完善" | "补充" | "修改" | "调整" | "汇总"
            | "梳理" | "排查" | "复盘" | "总结" | "汇报" | "分享" | "演示" | "介绍" | "说明"
            | "解释" | "对齐" | "同步" | "推进" | "跟进" | "反馈" | "适应" | "熟悉" | "消化"
            | "琢磨" | "掂量" | "斟酌" | "打磨" | "推敲" | "对比" | "比较" | "参考" | "借鉴"
            | "尝试" | "探索" | "参观" | "冷静" | "清醒" | "暖和" | "凉快" | "拜访" | "看望"
            | "问候" | "回忆" | "回味" | "欣赏" | "品尝" | "指导" | "指点" | "核查" | "审查"
            | "审核" | "评审" | "盘点" | "清点" | "归类" | "筛选" | "过滤" | "清理" | "修理"
            | "维修" | "保养" | "维护" | "培训" | "训练" | "演练" | "排练" | "模拟" | "展示"
            | "宣传" | "推广" | "磨合" | "配合" | "协作" | "合作" | "互动" | "散步" | "溜达"
            | "校验" | "压测" | "巡检" | "抽检" | "复核" | "审计" | "核算" | "打理"
    )
}

fn is_protected_single_3plus_char(ch: char) -> bool {
    matches!(
        ch,
        '不' | '别' | '对' | '是' | '行' | '好' | '嗯' | '啊' | '哦' | '哈' | '嘿' | '呵' | '嘻'
            | '呜' | '哇' | '哎' | '哒' | '咚' | '滴' | '嘟' | '铛' | '喵' | '汪' | '啦' | '么'
            | '砰' | '啪' | '等' | '慢' | '谁'
    )
}

fn is_non_aa_stutter_char(ch: char) -> bool {
    matches!(
        ch,
        '我' | '你' | '您' | '他' | '她' | '它' | '咱' | '这' | '那' | '就' | '但' | '却' | '因'
            | '所' | '并' | '且' | '虽' | '如' | '也' | '都' | '还' | '又' | '才' | '被' | '把'
            | '该' | '需' | '应' | '敢' | '愿' | '要' | '的' | '了' | '在'
    )
}

fn is_topic_opener_abort(left_frag: &str) -> bool {
    const TOPIC_PREFIXES: &[&str] = &[
        "关于", "对于", "针对", "至于", "说到", "说起", "这个", "那个", "之前说的", "刚才说的",
        "原本想", "本来想", "原本打算", "本来打算", "我本想", "我们本想", "我们原本", "我们本来",
        "我本来", "我原本", "我打算", "我准备", "我们打算", "我们准备",
    ];
    const TOPIC_SUFFIXES: &[&str] = &[
        "的事", "的事情", "的事儿", "的问题", "方面", "这块", "这事", "那件事", "那块", "部分",
        "情况", "方案", "计划", "需求", "角度", "层面", "上线", "上线吧", "排班", "重构", "修改",
        "优化", "测试", "分析", "处理", "导出", "导入",
    ];
    let has_prefix = TOPIC_PREFIXES.iter().any(|p| left_frag.starts_with(p));
    let has_suffix = TOPIC_SUFFIXES.iter().any(|s| left_frag.ends_with(s));
    let is_tentative = ["原本想", "本来想", "原本打算", "本来打算", "我本想", "我们本想", "我本来", "我原本", "我们本来", "我们原本"]
        .iter()
        .any(|p| left_frag.starts_with(p));
    let looks_completed = ["了", "完", "好", "过", "通过", "确定", "完成", "结束"]
        .iter()
        .any(|c| left_frag.contains(c));
    has_prefix && (has_suffix || is_tentative) && !looks_completed
}

fn apply_half_sentence_abort_and_refinement(
    text: &str,
    mask: &ProtectionMask,
    edits: &mut Vec<AppliedEdit>,
) -> String {
    let has_abort = text.contains('…') || text.contains("...") || text.contains("——");
    let has_refine = text.contains("地说")
        || text.contains("来说")
        || text.contains("来讲")
        || text.contains("句话说")
        || text.contains("意思是")
        || text.contains("应该说")
        || text.contains("或者说")
        || text.contains("不如说");
    if !has_abort && !has_refine {
        return text.to_string();
    }
    let mut cur = text.to_string();

    // Pattern 7a: Explicit ellipsis/dash abort (`……` / `...` / `…` / `——`) where
    // the left fragment ends dangling or is an abandoned topic/tentative opener and the right side restarts cleanly.
    const ABORT_MARKERS: &[&str] = &["……", "...", "——", "…"];
    const DANGLING_SUFFIXES: &[&str] = &[
        "方面来", "角度来", "层面来", "方面去", "角度去", "方式来", "的话", "来说", "看来",
        "来讲", "来看", "我想说", "我觉得", "我认为", "我感觉", "我们要", "我们应该", "我想",
        "我打算", "我准备", "本来想", "原本想", "打算", "准备", "计划", "想要", "试图", "试着",
        "考虑", "希望", "来", "去", "把", "将", "对", "向", "往", "从", "在", "给", "为", "让",
        "叫", "用", "拿", "按照", "按", "根据", "关于", "对于", "针对", "通过", "因为", "所以",
        "但是", "不过", "而且", "并且", "如果", "虽然", "或者", "还是", "就是", "应该", "应当",
        "需要", "可以", "是", "有", "没有", "要", "想", "能", "得", "的", "地", "和", "跟",
        "与", "或", "比", "被", "先", "再", "然后", "变成", "做成", "改成", "换成", "用来", "用于",
    ];
    const RESTART_PREFIXES: &[&str] = &[
        "我们", "我", "你们", "你", "他们", "她", "他", "咱们", "大家", "其实", "算了", "还是",
        "重新", "不如", "干脆", "直接", "应该", "需要", "先", "今天", "明天", "现在", "目前",
        "这个", "那个", "换个", "换成", "改成", "最好", "建议", "麻烦", "请",
    ];
    const CONCESSIVE_OR_ADDITIVE: &[&str] = &[
        "不过", "但是", "然而", "可是", "而且", "并且", "同时", "另外", "也要", "还要", "不仅",
        "除了", "顺便", "所以", "因此", "结果", "然后", "接着", "最后", "尤其是",
    ];

    if has_abort {
        loop {
            let inline_locks = collect_inline_locked_ranges(&cur);
            let mut found: Option<(usize, usize, String)> = None;
            for marker in ABORT_MARKERS {
                let mut search_from = 0usize;
                while let Some(rel) = cur[search_from..].find(marker) {
                    let m_start = search_from + rel;
                    let m_end = m_start + marker.len();
                    search_from = m_end;
                    if is_locked(mask, &inline_locks, m_start, m_end, cur.len()) {
                        continue;
                    }
                    // Limit left fragment to current sentence after last sentence terminator.
                    let seg_start = cur[..m_start]
                        .char_indices()
                        .rev()
                        .find(|&(_, c)| is_sentence_end(c))
                        .map(|(idx, c)| idx + c.len_utf8())
                        .unwrap_or(0);
                    let left_frag = cur[seg_start..m_start].trim();
                    let right_frag = cur[m_end..].trim_start();
                    if left_frag.is_empty() || right_frag.is_empty() {
                        continue;
                    }
                    if is_locked(mask, &inline_locks, seg_start, m_end, cur.len()) {
                        continue;
                    }
                    // Never drop fragments carrying numeric facts or strong negation/bounds.
                    let left_has_fact_or_bound = left_frag.chars().any(|c| c.is_ascii_digit())
                        || ["不要", "不能", "禁止", "不超过", "不低于", "至少", "最多", "除非", "必须"]
                            .iter()
                            .any(|k| left_frag.contains(k));
                    if left_has_fact_or_bound {
                        continue;
                    }
                    let explicit_right_abort = ["算了", "干脆", "重新来", "不如先", "不如"]
                        .iter()
                        .any(|p| right_frag.starts_with(p));
                    let left_completed_past = left_frag.contains('了')
                        || left_frag.contains("完成")
                        || left_frag.contains("结束");
                    let dangling = DANGLING_SUFFIXES.iter().any(|s| left_frag.ends_with(s))
                        || is_topic_opener_abort(left_frag)
                        || (explicit_right_abort && !left_completed_past);
                    let restarts = RESTART_PREFIXES.iter().any(|p| right_frag.starts_with(p));
                    let additive = CONCESSIVE_OR_ADDITIVE.iter().any(|c| right_frag.contains(c));
                    // Guard conditional sentences like `如果今天下雨……我们就不去了`.
                    let is_conditional = (left_frag.starts_with("如果") || left_frag.starts_with("要是"))
                        && (right_frag.contains('就') || !explicit_right_abort);
                    if dangling && restarts && !additive && !is_conditional {
                        found = Some((seg_start, m_end, cur[seg_start..m_end].to_string()));
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            if let Some((start, end, old_text)) = found {
                let trimmed_right_lead = cur[end..].len() - cur[end..].trim_start().len();
                let mut next = String::with_capacity(cur.len());
                next.push_str(&cur[..start]);
                next.push_str(&cur[end + trimmed_right_lead..]);
                edits.push(AppliedEdit {
                    scenario_id: 7,
                    op: EditOpKind::Delete,
                    old_text,
                    new_text: String::new(),
                    reason: "scenario07:half_sentence_abort".to_string(),
                });
                cur = next;
            } else {
                break;
            }
        }
    }

    if !has_refine {
        return cur;
    }

    // Pattern 7c: Explicit self-refinement with overlapping noun/topic phrase:
    // `...货量预测的，准确地说，是货量预测误差过大的问题。`
    //   -> `...货量预测误差过大的问题。`
    const REFINEMENT_MARKERS: &[&str] = &[
        "，更准确地说，",
        "，准确地说，",
        "，准确地说是",
        "，准确来讲，",
        "，更严格地说，",
        "，严格来说，",
        "，严格地说，",
        "，严格来讲，",
        "，更确切地说，",
        "，确切地说，",
        "，确切来讲，",
        "，具体地说，",
        "，具体来说，",
        "，换句话说，",
        "，我的意思是，",
        "，应该说是，",
        "，应该说，",
        "，或者说，",
        "，不如说，",
    ];
    loop {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut applied = false;
        for marker in REFINEMENT_MARKERS {
            let Some(m_start) = cur.find(marker) else {
                continue;
            };
            let m_end = m_start + marker.len();
            if is_locked(mask, &inline_locks, m_start, m_end, cur.len()) {
                continue;
            }
            let left = cur[..m_start].trim_end();
            let right = cur[m_end..].trim_start();
            let left_core = left.strip_suffix('的').unwrap_or(left);
            let right_has_shi = right.starts_with('是');
            let right_core = if right_has_shi { &right['是'.len_utf8()..] } else { right };

            let lc: Vec<(usize, char)> = left_core.char_indices().collect();
            let rc: Vec<(usize, char)> = right_core.char_indices().collect();
            let max_ov = lc.len().min(rc.len());
            let mut best_ov = 0usize;
            for ov in (2..=max_ov).rev() {
                let l_slice = &lc[lc.len() - ov..];
                let r_slice = &rc[..ov];
                if l_slice.iter().zip(r_slice.iter()).all(|(a, b)| a.1 == b.1) {
                    best_ov = ov;
                    break;
                }
            }
            if best_ov < 2 {
                continue;
            }
            let cut_byte = lc[lc.len() - best_ov].0;
            let keep_left = &left_core[..cut_byte];
            // Only strip leading `是` from `right` when `keep_left` already introduces `是`
            // (or when `right_core` merges directly into `keep_left` grammatically).
            let merged_right = if right_has_shi && keep_left.ends_with('是') {
                right_core
            } else if right_has_shi && !keep_left.is_empty() && !keep_left.ends_with(['，', '。', '：']) {
                // e.g. `我们要解决货量预测的，准确地说，是货量预测误差` -> drop redundant `是`
                right_core
            } else {
                right
            };
            let span_end = cur[m_end..].len() - right.len() + m_end + (right.len() - merged_right.len());
            let old_text = cur[cut_byte..span_end].to_string();
            if is_locked(mask, &inline_locks, cut_byte, span_end, cur.len()) {
                continue;
            }
            let mut next = String::with_capacity(cur.len());
            next.push_str(keep_left);
            next.push_str(merged_right);
            edits.push(AppliedEdit {
                scenario_id: 7,
                op: EditOpKind::Replace,
                old_text,
                new_text: String::new(),
                reason: "scenario07:self_refinement_overlap".to_string(),
            });
            cur = next;
            applied = true;
            break;
        }
        if !applied {
            break;
        }
    }

    cur
}

fn apply_fillers(
    text: &str,
    mask: &ProtectionMask,
    edits: &mut Vec<AppliedEdit>,
) -> String {
    let mut cur = text.to_string();

    // 1. Leading / sentence-start pause fillers (`嗯，`, `那个，`, `就是，`, `呃，`, etc.).
    const LEADING_FILLERS: &[&str] = &[
        "怎么说呢", "怎么讲呢", "然后呢", "嗯那个", "呃那个", "额那个", "啊那个", "就那个",
        "就这个", "就是说", "那个吧", "这个吧", "那什么", "那啥", "那个", "这个", "就是",
        "嗯嗯", "嗯", "呃", "额", "唔", "诶", "唉", "欸", "啊", "哦",
    ];
    loop {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut changed = false;
        let starts: Vec<usize> = std::iter::once(0usize)
            .chain(
                cur.char_indices()
                    .filter(|&(_, c)| is_sentence_end(c))
                    .map(|(idx, c)| idx + c.len_utf8()),
            )
            .collect();

        for pos in starts {
            if pos >= cur.len() {
                continue;
            }
            let ws_len = cur[pos..].len() - cur[pos..].trim_start().len();
            let start = pos + ws_len;
            let rest = &cur[start..];
            if rest.is_empty() {
                continue;
            }
            for &filler in LEADING_FILLERS {
                if !rest.starts_with(filler) {
                    continue;
                }
                let after = &rest[filler.len()..];
                let Some(next_ch) = after.chars().next() else {
                    // Standalone utterance like `嗯` -> keep!
                    continue;
                };
                // Keep interrogative/exclamative interjections (`嗯？`, `啊？`, `呃？`, `哦？`).
                if matches!(next_ch, '？' | '?' | '！' | '!') {
                    continue;
                }
                let period_vocal = next_ch == '。'
                    && matches!(filler, "嗯" | "嗯嗯" | "呃" | "额" | "唔")
                    && !after['。'.len_utf8()..].trim().is_empty();
                if next_ch == '。' && !period_vocal {
                    continue;
                }
                let has_pause = is_pause_punct(next_ch) || next_ch == ' ' || period_vocal;
                let unpunct_vocal = !has_pause
                    && match filler {
                        "呃" | "唔" => after.chars().count() >= 2,
                        "嗯" => [
                            "今天", "明天", "昨天", "我", "你", "他", "她", "我们", "好的", "行",
                            "可以", "没问题", "那个", "就是", "然后", "所以", "因为", "但是",
                            "不过", "首先", "现在", "帮我", "请",
                        ]
                        .iter()
                        .any(|p| after.starts_with(p)),
                        _ => false,
                    };
                if !has_pause && !unpunct_vocal {
                    continue;
                }
                let sep_len = if has_pause {
                    let mut l = next_ch.len_utf8();
                    for ch in after[l..].chars() {
                        if is_pause_punct(ch) || ch == ' ' {
                            l += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                    l
                } else {
                    0
                };
                let remainder = after[sep_len..].trim_start();
                if remainder.is_empty() {
                    continue;
                }
                if matches!(filler, "啊" | "哦") && is_expressive_exclamation_remainder(remainder) {
                    continue;
                }
                let end = start + filler.len() + sep_len;
                if is_locked(mask, &inline_locks, start, end, cur.len()) {
                    continue;
                }
                let old_text = cur[start..end].to_string();
                let mut next = String::with_capacity(cur.len());
                next.push_str(&cur[..start]);
                next.push_str(&cur[end..]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text,
                    new_text: String::new(),
                    reason: format!("scenario05:leading_filler({filler})"),
                });
                cur = next;
                changed = true;
                break;
            }
            if changed {
                break;
            }
        }
        if !changed {
            break;
        }
    }

    // 2. Mid-sentence hesitation fillers surrounded by pauses (`，呃，`, `，嗯，`, `，那个，`, `，就是，`).
    if cur.contains(['，', ',', '、', '；', ';']) {
        const PURE_HESITATION: &[&str] = &["呃", "嗯", "额", "唔", "啊", "哦", "诶", "哎"];
        const DISCOURSE_FILLERS: &[&str] = &[
            "怎么说呢", "怎么讲呢", "然后呢", "那个", "就是说", "就是", "那啥", "这个吧", "那个吧",
        ];
        let mut active: Vec<(&'static str, bool)> = PURE_HESITATION
            .iter()
            .filter(|f| cur.contains(**f))
            .map(|f| (*f, true))
            .chain(
                DISCOURSE_FILLERS
                    .iter()
                    .filter(|f| cur.contains(**f))
                    .map(|f| (*f, false)),
            )
            .collect();
        while !active.is_empty() {
            let inline_locks = collect_inline_locked_ranges(&cur);
            let mut matched: Option<(usize, usize, String, bool, &'static str)> = None;

            for &(filler, is_pure) in &active {
                let mut search = 0usize;
                while let Some(rel) = cur[search..].find(filler) {
                    let fs = search + rel;
                    let fe = fs + filler.len();
                    search = fe;
                    if fs == 0 || fe >= cur.len() {
                        continue;
                    }
                    let prev_ch = cur[..fs].chars().next_back();
                    let next_ch = cur[fe..].chars().next();
                    let Some(pc) = prev_ch else { continue };
                    let Some(nc) = next_ch else { continue };
                    if !is_pause_punct(pc) || !is_pause_punct(nc) {
                        continue;
                    }
                    let ls = fs - pc.len_utf8();
                    let re = fe + nc.len_utf8();
                    if is_locked(mask, &inline_locks, ls, re, cur.len()) {
                        continue;
                    }
                    // Protect emphasis phrases before `，就是，`.
                    if filler == "就是" {
                        let left_tail = &cur[..ls];
                        if ["说的", "要的", "指的", "为的", "靠的", "怕的", "缺的", "改的", "差的", "找的"]
                            .iter()
                            .any(|s| left_tail.ends_with(s))
                        {
                            continue;
                        }
                    }
                    let drop_both =
                        is_pure && should_drop_both_commas_for_hesitation(&cur[..ls], &cur[re..]);
                    matched = Some((ls, re, cur[ls..re].to_string(), drop_both, filler));
                    break;
                }
                if matched.is_some() {
                    break;
                }
            }

            if let Some((ls, re, old_text, drop_both, filler)) = matched {
                let replacement = if drop_both { "" } else { "，" };
                let mut next = String::with_capacity(cur.len());
                next.push_str(&cur[..ls]);
                next.push_str(replacement);
                next.push_str(&cur[re..]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text,
                    new_text: replacement.to_string(),
                    reason: format!("scenario05:mid_filler({filler})"),
                });
                cur = next;
                active.retain(|&(f, _)| cur.contains(f));
            } else {
                break;
            }
        }
    }

    // 2b. Pause-preceded hesitation `啊` right before a pronoun (`，啊我们` -> `，我们`),
    // strictly protecting clause-final modal particles (`运动啊，`, `不容易啊`).
    if cur.contains("，啊") || cur.contains(",啊") {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut out = String::with_capacity(cur.len());
        let mut cursor = 0usize;
        while let Some(rel) = cur[cursor..].find('啊') {
            let fs = cursor + rel;
            let fe = fs + '啊'.len_utf8();
            let prev = cur[..fs].chars().next_back();
            let tail = &cur[fe..];
            let after_comma = matches!(prev, Some('，' | ','));
            let before_pronoun = ["我", "你", "他", "她", "咱", "这", "那", "大家"]
                .iter()
                .any(|p| tail.starts_with(p));
            if after_comma && before_pronoun && !is_locked(mask, &inline_locks, fs, fe, cur.len()) {
                out.push_str(&cur[cursor..fs]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text: "啊".to_string(),
                    new_text: String::new(),
                    reason: "scenario05:hesitation_ah_after_comma".to_string(),
                });
            } else {
                out.push_str(&cur[cursor..fe]);
            }
            cursor = fe;
        }
        out.push_str(&cur[cursor..]);
        cur = out;
    }

    // 3a. Single-pass unpunctuated inline pure hesitation vocalizations `呃` / `嗯`
    // (protects `呃逆` / `打呃`, interrogatives/exclamatives `嗯？`/`嗯！`, and standalone `嗯`/`嗯嗯`).
    let cur_trim = cur.trim();
    if cur.contains(['呃', '嗯'])
        && !matches!(cur_trim, "嗯" | "嗯嗯" | "呃" | "嗯。" | "呃。" | "嗯？" | "呃？")
    {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let chars: Vec<(usize, char)> = cur.char_indices().collect();
        let mut out = String::with_capacity(cur.len());
        let mut i = 0usize;
        while i < chars.len() {
            let (sb, ch) = chars[i];
            if !matches!(ch, '呃' | '嗯') {
                out.push(ch);
                i += 1;
                continue;
            }
            let mut run_end = i + 1;
            while run_end < chars.len() && chars[run_end].1 == ch {
                run_end += 1;
            }
            let eb = chars.get(run_end).map(|x| x.0).unwrap_or(cur.len());
            let prev = if i > 0 { Some(chars[i - 1].1) } else { None };
            let next = chars.get(run_end).map(|x| x.1);
            let guarded = is_locked(mask, &inline_locks, sb, eb, cur.len())
                || (ch == '呃' && (prev == Some('打') || next == Some('逆')))
                || matches!(next, Some('？' | '?' | '！' | '!'));
            if guarded {
                out.push_str(&cur[sb..eb]);
            } else {
                // Avoid double comma/space or trailing orphaned `，` before `。`.
                if matches!(prev, Some('，' | ',')) && matches!(next, Some('。' | '！' | '？' | '!' | '?')) {
                    if out.ends_with(['，', ',']) {
                        out.pop();
                    }
                }
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text: cur[sb..eb].to_string(),
                    new_text: String::new(),
                    reason: format!("scenario05:inline_hesitation({ch})"),
                });
            }
            i = run_end;
        }
        cur = out;
    }

    // 3b. English spoken hesitation fillers (`um`, `uh`, and pause-flanked `er`) with strict word boundaries.
    if cur.bytes().any(|b| matches!(b, b'u' | b'U' | b'e' | b'E')) {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let chars: Vec<(usize, char)> = cur.char_indices().collect();
        let mut out = String::with_capacity(cur.len());
        let mut i = 0usize;
        let mut cap_next = false;
        while i < chars.len() {
            let (sb, ch) = chars[i];
            if cap_next && ch.is_ascii_lowercase() {
                out.push(ch.to_ascii_uppercase());
                cap_next = false;
                i += 1;
                continue;
            }
            if cap_next && !ch.is_whitespace() && !is_pause_punct(ch) {
                cap_next = false;
            }
            if i + 2 <= chars.len()
                && matches!(ch, 'u' | 'U' | 'e' | 'E')
                && (i == 0 || !chars[i - 1].1.is_ascii_alphanumeric() && chars[i - 1].1 != '\'')
                && (i + 2 == chars.len()
                    || (!chars[i + 2].1.is_ascii_alphanumeric() && chars[i + 2].1 != '\''))
            {
                let eb = chars.get(i + 2).map(|x| x.0).unwrap_or(cur.len());
                let tok = &cur[sb..eb];
                let is_um_uh = tok.eq_ignore_ascii_case("um") || tok.eq_ignore_ascii_case("uh");
                let prev = if i > 0 { Some(chars[i - 1].1) } else { None };
                let next = chars.get(i + 2).map(|x| x.1);
                let is_pause_er = tok.eq_ignore_ascii_case("er")
                    && (prev.is_some_and(is_pause_punct) || next.is_some_and(is_pause_punct));
                if (is_um_uh || is_pause_er) && !is_locked(mask, &inline_locks, sb, eb, cur.len()) {
                    let at_sent_start = i == 0
                        || out
                            .trim_end()
                            .chars()
                            .next_back()
                            .is_some_and(is_sentence_end);
                    let was_cap = ch.is_ascii_uppercase();
                    let mut skip_end = i + 2;
                    let had_comma_before = out.trim_end().ends_with([',', '，']);
                    if skip_end < chars.len() && is_pause_punct(chars[skip_end].1) {
                        if had_comma_before || at_sent_start {
                            skip_end += 1;
                        }
                    }
                    while skip_end < chars.len() && chars[skip_end].1 == ' ' {
                        skip_end += 1;
                    }
                    // Avoid gluing adjacent ASCII words when there was no space left in `out`.
                    let need_space = !out.is_empty()
                        && !out.ends_with([' ', '\n', '，', '。', '！', '？', '：', '；'])
                        && skip_end < chars.len()
                        && chars[skip_end].1.is_ascii_alphanumeric();
                    if need_space {
                        out.push(' ');
                    }
                    if at_sent_start && was_cap {
                        cap_next = true;
                    }
                    let full_eb = chars.get(skip_end).map(|x| x.0).unwrap_or(cur.len());
                    edits.push(AppliedEdit {
                        scenario_id: 5,
                        op: EditOpKind::Delete,
                        old_text: cur[sb..full_eb].to_string(),
                        new_text: String::new(),
                        reason: format!("scenario05:en_filler({tok})"),
                    });
                    i = skip_end;
                    continue;
                }
            }
            out.push(ch);
            i += 1;
        }
        cur = out;
    }

    // 3c. Spoken discourse filler `就是说` (protects `也就是说` / `那就是说` / `意思是说`).
    if cur.contains("就是说") {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut out = String::with_capacity(cur.len());
        let mut cursor = 0usize;
        while let Some(rel) = cur[cursor..].find("就是说") {
            let fs = cursor + rel;
            let fe = fs + "就是说".len();
            let head = &cur[..fs];
            let protected = ["也", "那", "意思"]
                .iter()
                .any(|p| head.ends_with(p))
                || is_locked(mask, &inline_locks, fs, fe, cur.len());
            if protected {
                out.push_str(&cur[cursor..fe]);
                cursor = fe;
                continue;
            }
            let mut cut_start = fs;
            let mut cut_end = fe;
            let comma_before = cur[cursor..fs].ends_with(['，', ',']);
            let comma_after = cur[fe..].starts_with(['，', ',']);
            if comma_before {
                let pc = cur[cursor..fs].chars().next_back().unwrap();
                if comma_after {
                    cut_end += cur[fe..].chars().next().unwrap().len_utf8();
                } else {
                    cut_start -= pc.len_utf8();
                }
            } else if comma_after {
                cut_end += cur[fe..].chars().next().unwrap().len_utf8();
            }
            out.push_str(&cur[cursor..cut_start]);
            edits.push(AppliedEdit {
                scenario_id: 5,
                op: EditOpKind::Delete,
                old_text: cur[cut_start..cut_end].to_string(),
                new_text: String::new(),
                reason: "scenario05:discourse_filler(就是说)".to_string(),
            });
            cursor = cut_end;
        }
        out.push_str(&cur[cursor..]);
        cur = out;
    }

    // 3d. Stacked filler demonstratives (`这个这个那个`, `那个那个`, `这个那个`, `那个这个`)
    // and `那个` directly before plural personal pronouns (`咱们`/`我们`/`你们`/`他们`).
    if cur.contains("那个") || cur.contains("这个") {
        const STACKED: &[&str] = &["这个这个那个", "那个那个这个", "这个那个", "那个这个", "那个那个"];
        let inline_locks = collect_inline_locked_ranges(&cur);
        for pat in STACKED {
            if !cur.contains(pat) {
                continue;
            }
            let mut next = String::with_capacity(cur.len());
            let mut cursor = 0usize;
            while let Some(rel) = cur[cursor..].find(pat) {
                let ps = cursor + rel;
                let pe = ps + pat.len();
                let next_ch = cur[pe..].chars().next();
                let guarded = matches!(next_ch, Some('的' | '都' | '和' | '或' | '比' | '跟' | '是'))
                    || is_locked(mask, &inline_locks, ps, pe, cur.len());
                if guarded {
                    next.push_str(&cur[cursor..pe]);
                } else {
                    next.push_str(&cur[cursor..ps]);
                    edits.push(AppliedEdit {
                        scenario_id: 5,
                        op: EditOpKind::Delete,
                        old_text: (*pat).to_string(),
                        new_text: String::new(),
                        reason: format!("scenario05:stacked_filler({pat})"),
                    });
                }
                cursor = pe;
            }
            next.push_str(&cur[cursor..]);
            cur = next;
        }
        if cur.contains("那个") {
            let inline_locks = collect_inline_locked_ranges(&cur);
            let mut next = String::with_capacity(cur.len());
            let mut cursor = 0usize;
            while let Some(rel) = cur[cursor..].find("那个") {
                let ps = cursor + rel;
                let pe = ps + "那个".len();
                let prev = cur[..ps].chars().next_back();
                let tail = &cur[pe..];
                let before_plural_pron = ["咱们", "我们", "你们", "他们"]
                    .iter()
                    .any(|p| tail.starts_with(p));
                let verb_guard = matches!(prev, Some('选' | '找' | '挑' | '帮' | '叫' | '请' | '问' | '给' | '看'));
                if before_plural_pron && !verb_guard && !is_locked(mask, &inline_locks, ps, pe, cur.len()) {
                    next.push_str(&cur[cursor..ps]);
                    edits.push(AppliedEdit {
                        scenario_id: 5,
                        op: EditOpKind::Delete,
                        old_text: "那个".to_string(),
                        new_text: String::new(),
                        reason: "scenario05:filler_before_pronoun(那个)".to_string(),
                    });
                } else {
                    next.push_str(&cur[cursor..pe]);
                }
                cursor = pe;
            }
            next.push_str(&cur[cursor..]);
            cur = next;
        }
    }

    // 4. Redundant filler demonstrative `今天这个打包环节` -> `今天打包环节`.
    // Strictly protects real demonstratives like `帮我打开那个文件` and `我说的就是这个问题`.
    if cur.contains("这个") {
        const TIME_PREFIXES: &[&str] = &["今天", "昨天", "明天", "现在", "目前", "最近", "当天", "当期"];
        const WORKFLOW_TOPICS: &[&str] = &[
            "打包", "分拣", "集货", "集合", "出库", "入库", "发货", "收货", "理货", "备货", "复核",
            "装车", "排班", "排产", "盘点", "调度", "审核", "测试", "编译", "构建", "部署", "开发",
            "上线", "运营", "售后", "客服", "质检", "搬运", "装卸", "加工", "生产", "装配", "配送",
            "派送", "揽收", "中转", "运输", "清点", "交接", "巡检",
        ];
        const WORKFLOW_HEADS: &[&str] = &["环节", "流程", "阶段", "步骤", "节点", "工序", "作业", "任务", "班次"];

        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut next = String::with_capacity(cur.len());
        let mut cursor = 0usize;
        while let Some(rel) = cur[cursor..].find("这个") {
            let zs = cursor + rel;
            let ze = zs + "这个".len();
            let head = &cur[..zs];
            let tail = &cur[ze..];
            let has_time_prefix = TIME_PREFIXES.iter().any(|p| head.ends_with(p));
            let is_workflow_np = has_time_prefix
                && !is_locked(mask, &inline_locks, zs, ze, cur.len())
                && (WORKFLOW_TOPICS.iter().any(|t| tail.starts_with(t)) || {
                    let chars: Vec<char> = tail.chars().take(4).collect();
                    chars.len() >= 4
                        && chars.iter().all(|&c| is_cjk_char(c))
                        && WORKFLOW_HEADS
                            .iter()
                            .any(|h| tail.chars().skip(2).collect::<String>().starts_with(h))
                });
            if is_workflow_np {
                next.push_str(&cur[cursor..zs]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text: "这个".to_string(),
                    new_text: String::new(),
                    reason: "scenario05:filler_demonstrative(这个)".to_string(),
                });
            } else {
                next.push_str(&cur[cursor..ze]);
            }
            cursor = ze;
        }
        next.push_str(&cur[cursor..]);
        cur = next;
    }

    cur = apply_spoken_thinking_fillers(&cur, mask, edits);
    cur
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
        "表现", "反馈", "交互", "排版", "格式", "规范", "保护", "边界", "限制", "现象",
        "变化", "提升", "改进", "合并", "拆分", "匹配", "调度", "部署", "发布", "流程",
    ];
    ABSTRACT_HEADS.iter().any(|h| after.starts_with(h))
}

fn apply_spoken_thinking_fillers(
    text: &str,
    mask: &ProtectionMask,
    edits: &mut Vec<AppliedEdit>,
) -> String {
    let mut cur = text.to_string();

    // 1. Demonstrative echo across `就是`: `这个就是这个` -> `这个`, `那个就是那个` -> `那个`.
    for (pat, rep) in [
        ("这个就是这个", "这个"),
        ("那个就是那个", "那个"),
        ("这种就是这种", "这种"),
        ("那种就是那种", "那种"),
    ] {
        if cur.contains(pat) {
            let inline_locks = collect_inline_locked_ranges(&cur);
            let mut next = String::with_capacity(cur.len());
            let mut cursor = 0usize;
            while let Some(rel) = cur[cursor..].find(pat) {
                let ps = cursor + rel;
                let pe = ps + pat.len();
                if is_locked(mask, &inline_locks, ps, pe, cur.len()) {
                    next.push_str(&cur[cursor..pe]);
                } else {
                    next.push_str(&cur[cursor..ps]);
                    next.push_str(rep);
                    edits.push(AppliedEdit {
                        scenario_id: 5,
                        op: EditOpKind::Replace,
                        old_text: pat.to_string(),
                        new_text: rep.to_string(),
                        reason: format!("scenario05:demonstrative_echo({pat})"),
                    });
                }
                cursor = pe;
            }
            next.push_str(&cur[cursor..]);
            cur = next;
        }
    }

    // 2. Parallel `边X然后边Y` -> `边X边Y` (e.g., `边说话然后边思考` -> `边说话边思考`).
    if cur.contains("然后边") && cur.contains('边') {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut next = String::with_capacity(cur.len());
        let mut cursor = 0usize;
        while let Some(rel) = cur[cursor..].find("然后边") {
            let rs = cursor + rel;
            let re = rs + "然后".len();
            let before = &cur[..rs];
            let has_matching_bian = before
                .rfind('边')
                .map(|bpos| {
                    let span = &before[bpos + '边'.len_utf8()..];
                    let cnt = span.chars().count();
                    (1..=4).contains(&cnt) && span.chars().all(is_cjk_char)
                })
                .unwrap_or(false);
            if has_matching_bian && !is_locked(mask, &inline_locks, rs, re, cur.len()) {
                next.push_str(&cur[cursor..rs]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text: "然后".to_string(),
                    new_text: String::new(),
                    reason: "scenario05:parallel_bian_ranhou".to_string(),
                });
                cursor = re;
            } else {
                next.push_str(&cur[cursor..re]);
                cursor = re;
            }
        }
        next.push_str(&cur[cursor..]);
        cur = next;
    }

    // 3. Redundant `然后` in thinking-while-speaking utterances:
    //    - stacked conjunction (`然后并且` / `然后而且` / `然后但是` / `然后不过` / `然后所以` / `然后或者`)
    //    - after temporal clause terminator (`之后，然后` / `以后，然后` / `的时候，然后` / `的话，然后`)
    //    - high-density thinking-pause `然后` (>= 2 unlocked occurrences in one sentence without
    //      chronological sequence markers `先`/`首先`/`接着`/`最后`), or `然后，这个` before conjunction.
    if cur.contains("然后") {
        let inline_locks = collect_inline_locked_ranges(&cur);
        // Split into sentences preserving terminators so density checks stay sentence-local.
        let mut sent_ranges: Vec<(usize, usize)> = Vec::new();
        let mut s_start = 0usize;
        for (idx, ch) in cur.char_indices() {
            if is_sentence_end(ch) {
                let end = idx + ch.len_utf8();
                sent_ranges.push((s_start, end));
                s_start = end;
            }
        }
        if s_start < cur.len() {
            sent_ranges.push((s_start, cur.len()));
        }

        let mut next_full = String::with_capacity(cur.len());
        for (ss, se) in sent_ranges {
            let sent = &cur[ss..se];
            if !sent.contains("然后") {
                next_full.push_str(sent);
                continue;
            }
            let has_chrono_seq = ["先", "首先", "第一步", "第二步", "接着", "最后"]
                .iter()
                .any(|m| sent.contains(m));

            // Count unlocked `然后` occurrences in this sentence.
            let mut unlocked_positions: Vec<(usize, usize)> = Vec::new();
            let mut scan = 0usize;
            while let Some(rel) = sent[scan..].find("然后") {
                let ls = scan + rel;
                let le = ls + "然后".len();
                let gs = ss + ls;
                let ge = ss + le;
                if !is_locked(mask, &inline_locks, gs, ge, cur.len()) {
                    // Do not touch `然后再` (e.g., `然后再进行打包`).
                    if !sent[le..].starts_with('再') {
                        unlocked_positions.push((ls, le));
                    }
                }
                scan = le;
            }

            if unlocked_positions.is_empty() {
                next_full.push_str(sent);
                continue;
            }

            let high_density = unlocked_positions.len() >= 2 && !has_chrono_seq;
            let mut out_sent = String::with_capacity(sent.len());
            let mut cursor = 0usize;

            for &(ls, le) in &unlocked_positions {
                if ls < cursor {
                    continue;
                }
                let before = &sent[..ls];
                let after = &sent[le..];
                let after_trim = after.trim_start_matches(['，', ',', '、', ' ']);

                let stacked_conj = [
                    "并且", "而且", "但是", "不过", "所以", "或者", "因为", "因此", "另外", "此外",
                    "但是", "这个并且", "这个而且",
                ]
                .iter()
                .any(|c| after_trim.starts_with(c));

                let after_temporal = ["之后，", "以后，", "的时候，", "的话，", "嘛，", "吧，"]
                    .iter()
                    .any(|p| before.ends_with(p));

                let sentence_initial_opinion = before.trim().is_empty()
                    && after.starts_with(['，', ','])
                    && ["我觉得", "我认为", "我发现", "我需要", "我想", "这个", "并且", "而且", "来表达"]
                        .iter()
                        .any(|p| after_trim.starts_with(p));

                let mid_clause_break = before.ends_with(['，', ','])
                    && (high_density
                        || after_trim.starts_with("来表达")
                        || after_trim.starts_with("并且")
                        || after_trim.starts_with("而且")
                        || (after_trim.chars().next().is_some_and(|c| c.is_ascii_digit())
                            && !has_chrono_seq));

                let should_drop = stacked_conj
                    || (after_temporal && !has_chrono_seq)
                    || (sentence_initial_opinion && !has_chrono_seq)
                    || (high_density && before.trim().is_empty())
                    || mid_clause_break;

                if !should_drop {
                    continue;
                }

                let mut del_start = ls;
                let mut del_end = le;

                // Determine whether to drop surrounding comma cleanly.
                let has_comma_before = before.ends_with(['，', ',']);
                let has_comma_after = after.starts_with(['，', ',']);
                let prev_before_comma = if has_comma_before {
                    let c = before.chars().next_back().unwrap();
                    &before[..before.len() - c.len_utf8()]
                } else {
                    before
                };

                if has_comma_before && has_comma_after {
                    // `A，然后，B` -> keep single comma if A is clause, else drop both.
                    let c_after = after.chars().next().unwrap();
                    del_end += c_after.len_utf8();
                } else if has_comma_after {
                    let c_after = after.chars().next().unwrap();
                    del_end += c_after.len_utf8();
                } else if has_comma_before {
                    // For tight intra-clause breaks like `问题，然后都可以`, `都可以，然后修正`,
                    // `用模型，然后写出`, `超过，然后1.7B`, drop the comma too unless after temporal clause.
                    let tight_join = !after_temporal
                        && !stacked_conj
                        && (["都可以", "可以", "修正", "写出", "来表达", "做到"]
                            .iter()
                            .any(|w| after.starts_with(w))
                            || after.chars().next().is_some_and(|c| c.is_ascii_digit())
                            || prev_before_comma.ends_with("都可以")
                            || prev_before_comma.ends_with("超过"));
                    if tight_join {
                        let c_before = before.chars().next_back().unwrap();
                        del_start -= c_before.len_utf8();
                    }
                }

                out_sent.push_str(&sent[cursor..del_start]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text: sent[del_start..del_end].to_string(),
                    new_text: String::new(),
                    reason: "scenario05:thinking_pause_ranhou".to_string(),
                });
                cursor = del_end;
            }
            out_sent.push_str(&sent[cursor..]);
            next_full.push_str(&out_sent);
        }
        cur = next_full;
    }

    // 4. Filler `这个` immediately before a conjunction (`这个并且` / `这个而且` / `这个但是` / `这个所以`).
    for conj in ["并且", "而且", "但是", "所以", "或者"] {
        let pat = format!("这个{conj}");
        if cur.contains(&pat) {
            let inline_locks = collect_inline_locked_ranges(&cur);
            let mut next = String::with_capacity(cur.len());
            let mut cursor = 0usize;
            while let Some(rel) = cur[cursor..].find(&pat) {
                let ps = cursor + rel;
                let zs = ps;
                let ze = ps + "这个".len();
                let prev = cur[..zs].chars().next_back();
                let at_clause_head = prev.is_none()
                    || matches!(prev, Some('，' | ',' | '。' | '！' | '？' | '；' | '\n'));
                if at_clause_head && !is_locked(mask, &inline_locks, zs, ze, cur.len()) {
                    next.push_str(&cur[cursor..zs]);
                    edits.push(AppliedEdit {
                        scenario_id: 5,
                        op: EditOpKind::Delete,
                        old_text: "这个".to_string(),
                        new_text: String::new(),
                        reason: "scenario05:filler_zhege_before_conj".to_string(),
                    });
                    cursor = ze;
                } else {
                    next.push_str(&cur[cursor..ze]);
                    cursor = ze;
                }
            }
            next.push_str(&cur[cursor..]);
            cur = next;
        }
    }

    // 5. Mid-clause filler `，就是做到` / `就是做到` after subject (`让这个代码，就是做到` -> `让这个代码做到`).
    if cur.contains("，就是做到") {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut next = String::with_capacity(cur.len());
        let mut cursor = 0usize;
        while let Some(rel) = cur[cursor..].find("，就是做到") {
            let ps = cursor + rel;
            let del_end = ps + "，就是".len();
            if !is_locked(mask, &inline_locks, ps, del_end, cur.len()) {
                next.push_str(&cur[cursor..ps]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text: "，就是".to_string(),
                    new_text: String::new(),
                    reason: "scenario05:mid_clause_jiushi".to_string(),
                });
                cursor = del_end;
            } else {
                next.push_str(&cur[cursor..del_end]);
                cursor = del_end;
            }
        }
        next.push_str(&cur[cursor..]);
        cur = next;
    }

    // 6. Overused spoken filler `一个`:
    //    6a. `这类的一个` / `那类的一个` / `这种的一个` / `那种的一个` -> `这类` / `那类` / `这种` / `那种`
    for (pat, rep) in [
        ("这类的一个", "这类"),
        ("那类的一个", "那类"),
        ("这种的一个", "这种"),
        ("那种的一个", "那种"),
    ] {
        if cur.contains(pat) {
            let inline_locks = collect_inline_locked_ranges(&cur);
            let mut next = String::with_capacity(cur.len());
            let mut cursor = 0usize;
            while let Some(rel) = cur[cursor..].find(pat) {
                let ps = cursor + rel;
                let pe = ps + pat.len();
                if !is_locked(mask, &inline_locks, ps, pe, cur.len()) {
                    next.push_str(&cur[cursor..ps]);
                    next.push_str(rep);
                    edits.push(AppliedEdit {
                        scenario_id: 5,
                        op: EditOpKind::Replace,
                        old_text: pat.to_string(),
                        new_text: rep.to_string(),
                        reason: format!("scenario05:filler_yige({pat})"),
                    });
                } else {
                    next.push_str(&cur[cursor..pe]);
                }
                cursor = pe;
            }
            next.push_str(&cur[cursor..]);
            cur = next;
        }
    }

    //    6b. `了一个` directly before degree/plural modifiers (`支持了一个多` -> `支持了多`).
    if cur.contains("了一个") {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut next = String::with_capacity(cur.len());
        let mut cursor = 0usize;
        while let Some(rel) = cur[cursor..].find("了一个") {
            let ps = cursor + rel;
            let yige_s = ps + '了'.len_utf8();
            let yige_e = yige_s + "一个".len();
            let after = &cur[yige_e..];
            let before_plural_or_deg = ["多", "很", "非常", "比较", "更", "各种", "所有"]
                .iter()
                .any(|w| after.starts_with(w));
            if before_plural_or_deg && !is_locked(mask, &inline_locks, yige_s, yige_e, cur.len()) {
                next.push_str(&cur[cursor..yige_s]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text: "一个".to_string(),
                    new_text: String::new(),
                    reason: "scenario05:filler_le_yige_before_plural".to_string(),
                });
                cursor = yige_e;
            } else {
                next.push_str(&cur[cursor..yige_e]);
                cursor = yige_e;
            }
        }
        next.push_str(&cur[cursor..]);
        cur = next;
    }

    //    6c. `或者说一个` before model spec (`或者说一个2B到4B` -> `或者说2B到4B`).
    if cur.contains("或者说一个") {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut next = String::with_capacity(cur.len());
        let mut cursor = 0usize;
        while let Some(rel) = cur[cursor..].find("或者说一个") {
            let ps = cursor + rel;
            let yige_s = ps + "或者说".len();
            let yige_e = yige_s + "一个".len();
            let after = &cur[yige_e..];
            let before_spec = after.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
            if before_spec && !is_locked(mask, &inline_locks, yige_s, yige_e, cur.len()) {
                next.push_str(&cur[cursor..yige_s]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text: "一个".to_string(),
                    new_text: String::new(),
                    reason: "scenario05:filler_yige_before_spec".to_string(),
                });
                cursor = yige_e;
            } else {
                next.push_str(&cur[cursor..yige_e]);
                cursor = yige_e;
            }
        }
        next.push_str(&cur[cursor..]);
        cur = next;
    }

    //    6d. `的一个` -> `的` for spoken filler nouns (`形式的一个整理`, `1.7B的一个整理模型`,
    //        `以外的一个延伸`, `多Agent的一个协作`, `测试的一个转换的一个场景`, `它的一个说话转换`),
    //        strictly preserving partitives (`其中一个`), superlatives (`最好的一个`), and concrete humans (`他的一个朋友`).
    if cur.contains("的一个") {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut next = String::with_capacity(cur.len());
        let mut cursor = 0usize;
        while let Some(rel) = cur[cursor..].find("的一个") {
            let ps = cursor + rel;
            let yige_s = ps + '的'.len_utf8();
            let yige_e = yige_s + "一个".len();
            let before = &cur[..ps];
            let after = &cur[yige_e..];
            let after_has_content = after
                .chars()
                .next()
                .is_some_and(|c| is_cjk_char(c) || c.is_ascii_alphanumeric())
                && after.chars().take(2).count() >= 2;
            let allowed_possessive = !is_possessive_pronoun_before_de(before)
                || has_abstract_noun_after_yige(after);
            let guarded = !after_has_content
                || before.trim().is_empty()
                || is_partitive_or_superlative_before_de_yige(before)
                || is_concrete_countable_after_de_yige(after)
                || !allowed_possessive
                || is_locked(mask, &inline_locks, yige_s, yige_e, cur.len());
            if !guarded && (has_abstract_noun_after_yige(after) || before.ends_with(['B', 'b']) || before.ends_with("以外") || before.ends_with("测试") || before.ends_with("转换") || before.ends_with("形式") || before.ends_with("Agent") || before.ends_with("它")) {
                next.push_str(&cur[cursor..yige_s]);
                edits.push(AppliedEdit {
                    scenario_id: 5,
                    op: EditOpKind::Delete,
                    old_text: "一个".to_string(),
                    new_text: String::new(),
                    reason: "scenario05:filler_de_yige".to_string(),
                });
                cursor = yige_e;
            } else {
                next.push_str(&cur[cursor..yige_e]);
                cursor = yige_e;
            }
        }
        next.push_str(&cur[cursor..]);
        cur = next;
    }

    cur
}

fn contains_digits(s: &str) -> bool {
    let char_count = s.chars().count();
    s.chars().all(is_digit_char)
        || s.chars().any(|c| {
            c.is_ascii_digit()
                || matches!(
                    c,
                    '零' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十'
                        | '百' | '千' | '万' | '亿'
                )
        })
        || (char_count <= 2 && s.contains('一'))
}

fn is_aab_word_stutter(ch: char, prev_ch: Option<char>, after_first: &str) -> bool {
    const AAB_WORDS: &[&str] = &[
        "已经", "正在", "感觉", "觉得", "其实", "必须", "非常", "特别", "总是", "总体", "总计",
        "总算", "可以", "可能", "可是", "或者", "而且", "既然", "到底", "只是", "只要", "只有",
        "没有", "没问题", "没关系", "有点", "有些", "有的", "有没有", "关于", "关闭", "为了",
        "为什么", "重新", "继续", "准备", "确认", "确定", "安排", "马上", "立刻", "应该",
        "需要", "然后", "因为", "所以", "但是", "虽然", "如果", "明天", "今天", "昨天", "现在",
        "目前", "大概", "否则", "除非", "至少", "最多", "最少", "最终", "通常", "经常", "基本",
        "主要", "尤其", "简直", "完全", "绝对", "肯定", "当然", "果然", "居然", "竟然", "突然",
        "偶尔", "反正", "实际", "事实", "总之", "另外", "同时", "并且", "还是", "还有",
        // Round 3 generalized polysyllabic verbs, adverbs & discourse conjunctions.
        "讨论", "研究", "整理", "处理", "测试", "验证", "修改", "优化", "补充", "完善", "排查",
        "梳理", "沟通", "联系", "跟进", "反馈", "解决", "构建", "编译", "部署", "配置", "升级",
        "删除", "添加", "创建", "保存", "保持", "坚持", "增加", "减少", "降低", "控制", "执行",
        "获取", "搜索", "复制", "粘贴", "显示", "隐藏", "启动", "停止", "刷新", "参考", "参加",
        "参与", "选择", "使用", "帮助", "告诉", "记住", "忘记", "知道", "考虑", "商量", "决定",
        "建议", "希望", "担心", "同意", "拒绝", "允许", "影响", "负责", "普遍", "格外", "相当",
        "稍微", "略微", "尽量", "尽快", "逐步", "逐渐", "随时", "立即", "赶紧", "赶快", "首先",
        "其次", "接着", "由于", "尽管", "此外", "假如", "无论", "即使", "哪怕", "与其", "宁可",
        "于是", "倒是", "反而", "原来", "本来", "显然", "明显", "难道", "根本", "至于", "关键",
        "或许", "也许", "估计", "几乎", "曾经", "刚才", "每天", "都是", "都要", "更加",
    ];
    let matched = AAB_WORDS.iter().any(|w| after_first.starts_with(w));
    if !matched {
        if ch == '先' {
            return ["先看", "先说", "先做", "先去", "先来", "先试", "先查", "先改", "先写", "先发", "先打", "先确", "先分", "先整", "先处", "先测", "先检", "先把"]
                .iter()
                .any(|w| after_first.starts_with(w))
                && !matches!(prev_ch, Some('领' | '最' | '祖' | '首' | '原'));
        }
        return false;
    }
    match ch {
        '总' => !matches!(prev_ch, Some('汇' | '老' | '副')),
        '有' => !matches!(
            prev_ch,
            Some('所' | '没' | '持' | '占' | '具' | '应' | '享' | '国' | '私' | '公' | '现' | '原' | '固' | '罕' | '稀')
        ),
        '可' => prev_ch != Some('不'),
        '为' => !matches!(prev_ch, Some('作' | '因' | '成')),
        '关' => !matches!(prev_ch, Some('开' | '闯' | '过' | '机')),
        '需' => true,
        '所' => prev_ch != Some('场') && prev_ch != Some('究'),
        '只' => !matches!(prev_ch, Some('一' | '两' | '三' | '几' | '每' | '这' | '那')),
        '更' => prev_ch != Some('变'),
        '增' => prev_ch != Some('新'),
        '决' => prev_ch != Some('解'),
        '建' => !matches!(prev_ch, Some('新' | '搭' | '创' | '重')),
        '考' => !matches!(prev_ch, Some('思' | '参')),
        '停' => prev_ch != Some('暂'),
        '确' => prev_ch != Some('准'),
        '重' => !matches!(prev_ch, Some('严' | '比' | '权' | '体' | '注' | '偏' | '稳' | '沉')),
        _ => true,
    }
}

fn is_repeat_separator(ch: char) -> bool {
    ch == ' ' || is_pause_punct(ch) || matches!(ch, '…' | '.' | '—')
}

fn apply_stutters_and_repeats(
    text: &str,
    mask: &ProtectionMask,
    edits: &mut Vec<AppliedEdit>,
) -> String {
    let mut cur = text.to_string();

    // 1. Multi-char immediate phrase repeats (len 18 down to 2), with optional pause/space/ellipsis/dash between them.
    // Handles both Scenario 06 (`今天今天的`, `需要需要`, `然后然后`, `我想说的是我想说的是`, `需要…需要`)
    // and Scenario 07 comma-restart (`做成一个，做成一个可以交互的 HTML 看板`).
    loop {
        let chars: Vec<(usize, char)> = cur.char_indices().collect();
        let n = chars.len();
        if n < 4 {
            break;
        }
        let inline_locks = collect_inline_locked_ranges(&cur);
        let mut found: Option<(usize, usize, String, u8, &'static str)> = None;

        'outer: for len in (2..=18.min(n / 2)).rev() {
            for i in 0..=n - 2 * len {
                let c0 = chars[i].1;
                if is_repeat_separator(c0) || is_sentence_end(c0) {
                    continue;
                }
                // Fast-path: check likely repeat head char before scanning separators/digits.
                let base_sep = i + len;
                let sep_end = if chars[base_sep].1 == c0 {
                    base_sep
                } else if is_repeat_separator(chars[base_sep].1) {
                    let mut se = base_sep + 1;
                    while se < n && se - base_sep < 3 && is_repeat_separator(chars[se].1) {
                        se += 1;
                    }
                    if se + len > n || chars[se].1 != c0 {
                        continue;
                    }
                    se
                } else {
                    continue;
                };
                if sep_end + len > n {
                    continue;
                }
                let same = (1..len).all(|k| chars[i + k].1 == chars[sep_end + k].1);
                if !same {
                    continue;
                }
                let first_cjk = chars[i..i + len].iter().any(|&(_, c)| is_cjk_char(c));
                if !first_cjk {
                    continue;
                }
                if chars[i..i + len]
                    .iter()
                    .any(|&(_, c)| is_pause_punct(c) || is_sentence_end(c) || c == '…')
                {
                    continue;
                }
                let fs = chars[i].0;
                let fe = chars[i + len].0;
                let chunk = &cur[fs..fe];
                if contains_digits(chunk) {
                    continue;
                }
                let had_comma = (base_sep..sep_end).any(|idx| is_pause_punct(chars[idx].1));
                let sb = fs;
                let eb = chars
                    .get(sep_end + len)
                    .map(|x| x.0)
                    .unwrap_or(cur.len());
                if is_locked(mask, &inline_locks, sb, eb, cur.len()) {
                    continue;
                }
                if len == 2 {
                    if is_protected_emphasis_word(chunk) {
                        continue;
                    }
                    if !had_comma && is_abab_verb_reduplication(chunk) {
                        continue;
                    }
                } else if len <= 4 && is_protected_emphasis_word(chunk) {
                    continue;
                }
                if had_comma
                    && matches!(
                        chunk,
                        "可以" | "好的" | "不错" | "收到" | "明白" | "知道" | "谢谢" | "没问题"
                            | "加油" | "真的" | "当然" | "肯定" | "确实"
                    )
                {
                    continue;
                }
                let del_start = chars[i + len].0;
                let del_end = eb;
                let scenario = if had_comma && len >= 3 { 7 } else { 6 };
                let reason = if had_comma && len >= 3 {
                    "scenario07:comma_phrase_restart"
                } else {
                    "scenario06:phrase_repeat"
                };
                found = Some((
                    del_start,
                    del_end,
                    cur[del_start..del_end].to_string(),
                    scenario,
                    reason,
                ));
                break 'outer;
            }
        }

        if let Some((ds, de, old_text, scenario_id, reason)) = found {
            let mut next = String::with_capacity(cur.len());
            next.push_str(&cur[..ds]);
            next.push_str(&cur[de..]);
            edits.push(AppliedEdit {
                scenario_id,
                op: EditOpKind::Delete,
                old_text,
                new_text: String::new(),
                reason: reason.to_string(),
            });
            cur = next;
        } else {
            break;
        }
    }

    // 1b. Prefix-truncated restart across comma (`你发，你会发现` -> `你会发现`, `我觉，我会觉得` -> `我会觉得`).
    if cur.contains(['，', ',']) {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let chars: Vec<(usize, char)> = cur.char_indices().collect();
        let n = chars.len();
        let mut out = String::with_capacity(cur.len());
        let mut i = 0usize;
        while i < n {
            if i + 5 < n {
                let a = chars[i].1;
                let b = chars[i + 1].1;
                let sep = chars[i + 2].1;
                let at_clause_start = i == 0
                    || is_sentence_end(chars[i - 1].1)
                    || is_pause_punct(chars[i - 1].1);
                let is_subject_a = matches!(a, '我' | '你' | '他' | '她' | '它' | '咱' | '这' | '那');
                let is_modal_x = matches!(
                    chars[i + 4].1,
                    '会' | '要' | '想' | '能' | '可' | '也' | '都' | '就' | '还' | '正' | '在'
                        | '很' | '挺' | '才' | '没' | '不' | '再'
                );
                if at_clause_start
                    && is_subject_a
                    && is_cjk_char(b)
                    && matches!(sep, '，' | ',')
                    && chars[i + 3].1 == a
                    && is_modal_x
                    && chars[i + 5].1 == b
                {
                    let sb = chars[i].0;
                    let eb = chars[i + 3].0;
                    if !is_locked(mask, &inline_locks, sb, chars[i + 5].0 + b.len_utf8(), cur.len()) {
                        edits.push(AppliedEdit {
                            scenario_id: 7,
                            op: EditOpKind::Delete,
                            old_text: cur[sb..eb].to_string(),
                            new_text: String::new(),
                            reason: "scenario07:prefix_truncated_restart".to_string(),
                        });
                        i += 3;
                        continue;
                    }
                }
            }
            out.push(chars[i].1);
            i += 1;
        }
        cur = out;
    }

    // 1c. Spaced pronoun repeat across short temporal/epistemic adverb (`它目前它` -> `它目前`).
    {
        const MID_ADVS: &[&str] = &[
            "目前", "现在", "其实", "已经", "大概", "好像", "应该", "基本", "本身", "本来",
        ];
        const PRONS: &[char] = &['它', '我', '你', '他', '她'];
        let inline_locks = collect_inline_locked_ranges(&cur);
        let chars: Vec<(usize, char)> = cur.char_indices().collect();
        let n = chars.len();
        let mut out = String::with_capacity(cur.len());
        let mut i = 0usize;
        while i < n {
            let (sb, ch) = chars[i];
            if PRONS.contains(&ch) && i + 3 < n {
                let prev = if i > 0 { Some(chars[i - 1].1) } else { None };
                let prev_blocks = matches!(prev, Some('给' | '让' | '把' | '跟' | '和' | '对' | '比'));
                if !prev_blocks && chars[i + 3].1 == ch {
                    let adv_s = chars[i + 1].0;
                    let adv_e = chars[i + 3].0;
                    let adv = &cur[adv_s..adv_e];
                    let next_after = chars.get(i + 4).map(|x| x.1);
                    if MID_ADVS.contains(&adv)
                        && next_after != Some('们')
                        && !is_locked(mask, &inline_locks, sb, chars[i + 3].0 + ch.len_utf8(), cur.len())
                    {
                        out.push(ch);
                        out.push_str(adv);
                        edits.push(AppliedEdit {
                            scenario_id: 6,
                            op: EditOpKind::Delete,
                            old_text: ch.to_string(),
                            new_text: String::new(),
                            reason: format!("scenario06:spaced_pronoun_repeat({ch}{adv}{ch})"),
                        });
                        i += 4;
                        continue;
                    }
                }
            }
            out.push(ch);
            i += 1;
        }
        cur = out;
    }

    // 2. Single-character pause-separated stutters (`上、上班`, `我…我觉得`, `我，我觉得`, `多，多Agent`).
    if cur.contains(['、', '…', '，', ',']) {
        let inline_locks = collect_inline_locked_ranges(&cur);
        let chars: Vec<(usize, char)> = cur.char_indices().collect();
        let n = chars.len();
        let mut out = String::with_capacity(cur.len());
        let mut i = 0usize;
        while i < n {
            let (sb, ch) = chars[i];
            if is_cjk_char(ch) && !is_digit_char(ch) && !is_protected_single_3plus_char(ch) {
                let mut j = i + 1;
                while j < n && j - (i + 1) < 2 && matches!(chars[j].1, '、' | '…' | '，' | ',') {
                    j += 1;
                }
                let sep_len = j - (i + 1);
                let only_dunhao = sep_len == 1 && chars[i + 1].1 == '、';
                let at_clause_start = i == 0
                    || is_sentence_end(chars[i - 1].1)
                    || is_pause_punct(chars[i - 1].1);
                let continues_into_ascii =
                    j + 1 < n && chars[j + 1].1.is_ascii_alphanumeric();
                let continues_into_cjk = j + 1 < n && is_cjk_char(chars[j + 1].1);
                let is_emphasis_interjection = matches!(
                    ch,
                    '对' | '好' | '是' | '行' | '嗯' | '啊' | '哦' | '喂' | '来' | '走'
                        | '快' | '慢' | '等' | '停' | '看' | '听' | '谢' | '别' | '不' | '没'
                );
                let allow_sep = only_dunhao
                    || (sep_len >= 1
                        && (chars[i + 1].1 == '…'
                            || (is_non_aa_stutter_char(ch)
                                && !matches!(ch, '的' | '了' | '在' | '把' | '才' | '都'))
                            || (sep_len == 1
                                && matches!(chars[i + 1].1, '，' | ',')
                                && (continues_into_ascii
                                    || (at_clause_start && continues_into_cjk))
                                && !is_emphasis_interjection
                                && !matches!(ch, '的' | '了' | '在' | '把' | '才' | '都'))));
                if sep_len >= 1
                    && allow_sep
                    && j < n
                    && chars[j].1 == ch
                    && !is_locked(mask, &inline_locks, sb, chars[j].0 + ch.len_utf8(), cur.len())
                {
                    let eb = chars[j].0;
                    edits.push(AppliedEdit {
                        scenario_id: 6,
                        op: EditOpKind::Delete,
                        old_text: cur[sb..eb].to_string(),
                        new_text: String::new(),
                        reason: format!("scenario06:pause_stutter({ch})"),
                    });
                    i = j;
                    continue;
                }
            }
            out.push(ch);
            i += 1;
        }
        cur = out;
    }

    // 3. Single-character stutters (`我我我觉得` -> `我觉得`, `他他他` -> `他`, `重重新` -> `重新`, `做做一个` -> `做一个`).
    let inline_locks = collect_inline_locked_ranges(&cur);
    let chars: Vec<(usize, char)> = cur.char_indices().collect();
    let n = chars.len();
    let mut out = String::with_capacity(cur.len());
    let mut i = 0usize;
    while i < n {
        let (sb, ch) = chars[i];
        let is_liang_range_stutter = ch == '两'
            && i + 2 < n
            && chars[i + 1].1 == '两'
            && (i == 0 || chars[i - 1].1 != '三');
        if !is_cjk_char(ch) || (is_digit_char(ch) && !is_liang_range_stutter) {
            out.push(ch);
            i += 1;
            continue;
        }
        let mut run_end = i + 1;
        while run_end < n && chars[run_end].1 == ch {
            run_end += 1;
        }
        let run_len = run_end - i;
        if run_len == 1 {
            out.push(ch);
            i += 1;
            continue;
        }
        let eb = chars.get(run_end).map(|x| x.0).unwrap_or(cur.len());
        if is_locked(mask, &inline_locks, sb, eb, cur.len()) {
            for &(_, c2) in &chars[i..run_end] {
                out.push(c2);
            }
            i = run_end;
            continue;
        }
        let prev_ch = if i > 0 { Some(chars[i - 1].1) } else { None };
        let next_ch = chars.get(run_end).map(|x| x.1);

        let is_verb_quantifier_stutter = run_len == 2
            && matches!(
                ch,
                '做' | '写' | '看' | '说' | '搞' | '弄' | '加' | '改' | '跑' | '测' | '发' | '打'
                    | '买' | '用' | '找' | '查' | '走' | '来' | '去' | '拿' | '给' | '开' | '关'
                    | '换' | '试'
            )
            && ["一个", "一下", "一遍", "一次", "一点", "一些", "完", "好", "成", "到", "过", "出", "起"]
                .iter()
                .any(|s| cur[eb..].starts_with(s));

        let should_collapse = if ch == '两' {
            next_ch == Some('三') && prev_ch != Some('三')
        } else if run_len >= 3 {
            !is_protected_single_3plus_char(ch)
        } else {
            // run_len == 2: guard AABB words first, then check verb+quantifier stutter,
            // polysyllabic AAB prefix stutter table, then strictly non-AA stutter-prone chars.
            let is_aabb_head =
                run_end + 1 < n && chars[run_end].1 == chars[run_end + 1].1 && chars[run_end].1 != ch;
            if is_aabb_head {
                false
            } else if is_verb_quantifier_stutter || is_aab_word_stutter(ch, prev_ch, &cur[chars[i + 1].0..]) {
                true
            } else if !is_non_aa_stutter_char(ch) {
                false
            } else {
                let guarded = match ch {
                    '的' => matches!(prev_ch, Some('目' | '标' | '打' | '摩' | '面')),
                    '了' => {
                        matches!(prev_ch, Some('不' | '草' | '未' | '无' | '终' | '总'))
                            || matches!(next_ch, Some('之' | '无'))
                    }
                    '在' => matches!(
                        prev_ch,
                        Some('现' | '实' | '存' | '所' | '内' | '外' | '潜' | '泛' | '自' | '正')
                    ),
                    '把' => matches!(
                        prev_ch,
                        Some('一' | '两' | '三' | '四' | '五' | '几' | '每' | '手' | '拖' | '这' | '那')
                    ),
                    '就' => matches!(prev_ch, Some('成' | '造' | '迁' | '将' | '屈' | '凑')),
                    '都' => matches!(
                        prev_ch,
                        Some('首' | '成' | '古' | '帝' | '魔' | '京' | '神' | '花' | '大')
                    ),
                    '才' => matches!(prev_ch, Some('人' | '天' | '鬼' | '蠢' | '刚' | '奇' | '全' | '英')),
                    '所' => next_ch != Some('以'),
                    '因' => next_ch != Some('为'),
                    '但' => next_ch != Some('是'),
                    '虽' => next_ch != Some('然'),
                    '如' => next_ch != Some('果'),
                    '要' => prev_ch == Some('需'),
                    _ => false,
                };
                !guarded
            }
        };

        if should_collapse {
            out.push(ch);
            edits.push(AppliedEdit {
                scenario_id: 6,
                op: EditOpKind::Delete,
                old_text: cur[sb..eb].to_string(),
                new_text: ch.to_string(),
                reason: format!("scenario06:single_char_stutter({ch}x{run_len})"),
            });
        } else {
            for &(_, c2) in &chars[i..run_end] {
                out.push(c2);
            }
        }
        i = run_end;
    }

    out
}

/// Repairs obvious mid-sentence full-stop periods inserted by ASR on brief pauses
/// (e.g., `目前的。这个`, `一个。整理`, `我觉得。这个事情吧。应该`, `像Codex。或者像`, `像微信。微信的话`).
fn repair_asr_pause_periods(
    text: &str,
    mask: &ProtectionMask,
    edits: &mut Vec<AppliedEdit>,
) -> String {
    if !text.contains('。') {
        return text.to_string();
    }
    let inline_locks = collect_inline_locked_ranges(text);
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0usize;

    while let Some(rel) = text[cursor..].find('。') {
        let ps = cursor + rel;
        let pe = ps + '。'.len_utf8();
        let before = &text[..ps];
        let after = &text[pe..];

        if after.trim().is_empty() || is_locked(mask, &inline_locks, ps, pe, text.len()) {
            out.push_str(&text[cursor..pe]);
            cursor = pe;
            continue;
        }

        let clause_start = before
            .rfind(['。', '！', '？', '!', '?', '；', ';', '，', ',', '\n'])
            .map(|i| i + before[i..].chars().next().map(char::len_utf8).unwrap_or(1))
            .unwrap_or(0);
        let clause = before[clause_start..].trim();
        let clause_len = clause.chars().count();
        let after_trim = after.trim_start();

        // Rule A: delete stray `。` splitting a modifier from its head noun (`目前的。这个`, `一个。整理`).
        const PRENOMINAL_DE: &[&str] = &[
            "目前的", "现在的", "之前的", "原来的", "主要的", "具体的", "相关的", "对应的",
            "通用的", "本地的", "云端的", "纯代码的", "形式的",
        ];
        let after_starts_content = after_trim
            .chars()
            .next()
            .is_some_and(|c| is_cjk_char(c) || c.is_ascii_alphanumeric());
        let split_yige_head = before.ends_with("一个")
            && !["只剩一个", "最后一个", "就这一个", "只有一个", "还有一个", "买了一个", "加一个", "打一个"]
                .iter()
                .any(|g| before.ends_with(g))
            && after_starts_content
            && !["然后", "所以", "但是", "因为", "如果", "我", "你", "他", "这", "那"]
                .iter()
                .any(|p| after_trim.starts_with(p));
        let split_modifier_de = PRENOMINAL_DE.iter().any(|m| before.ends_with(m))
            && after_starts_content
            && !after_trim.starts_with("话");

        if split_yige_head || split_modifier_de {
            out.push_str(&text[cursor..ps]);
            edits.push(AppliedEdit {
                scenario_id: 5,
                op: EditOpKind::Delete,
                old_text: "。".to_string(),
                new_text: String::new(),
                reason: "scenario05:asr_pause_period_join".to_string(),
            });
            cursor = pe;
            continue;
        }

        // Rule B: downgrade stray `。` -> `，` before continuation conjunctions or after short discourse openers.
        let after_continuation = [
            "或者", "而且", "并且", "以及", "而是", "乃至", "来表达", "来说", "来讲", "的话",
            "说的", "指的", "讲的", "就是做到", "然后。来表达", "然后，来表达",
        ]
        .iter()
        .any(|p| after_trim.starts_with(p));

        const SHORT_OPENERS: &[&str] = &[
            "我觉得", "我认为", "我发现", "我想", "比如说", "比如", "就是", "就是说", "然后",
            "并且", "而且", "或者", "但是", "不过", "因为", "所以", "其实", "另外", "首先", "其次",
        ];
        let before_short_opener =
            clause_len <= 5 && SHORT_OPENERS.iter().any(|o| clause.ends_with(o));

        let before_topic_ba = clause_len <= 8
            && clause.ends_with('吧')
            && ["应该", "可以", "可能", "需要", "其实", "还是", "就是", "主要", "大概", "我们", "它", "我"]
                .iter()
                .any(|p| after_trim.starts_with(p));

        let topic_echo_across_period = {
            let bchars: Vec<char> = clause.chars().collect();
            (2..=4).any(|k| {
                bchars.len() >= k && {
                    let tail: String = bchars[bchars.len() - k..].iter().collect();
                    after_trim.starts_with(&format!("{tail}的话"))
                        || after_trim.starts_with(&format!("{tail}呢"))
                }
            })
        };

        if after_continuation
            || before_short_opener
            || before_topic_ba
            || topic_echo_across_period
        {
            out.push_str(&text[cursor..ps]);
            out.push('，');
            edits.push(AppliedEdit {
                scenario_id: 5,
                op: EditOpKind::Replace,
                old_text: "。".to_string(),
                new_text: "，".to_string(),
                reason: "scenario05:asr_pause_period_to_comma".to_string(),
            });
            cursor = pe;
            continue;
        }

        out.push_str(&text[cursor..pe]);
        cursor = pe;
    }
    out.push_str(&text[cursor..]);
    out
}

fn cleanup_punctuation_artifacts(text: &str, mask: &ProtectionMask) -> String {
    let inline_locks = collect_inline_locked_ranges(text);
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        let (sb, ch) = chars[i];
        let eb = sb + ch.len_utf8();
        if is_locked(mask, &inline_locks, sb, eb, text.len()) {
            out.push(ch);
            i += 1;
            continue;
        }
        let prev_out = out.chars().next_back();
        let prev_non_ws = out.trim_end().chars().next_back();
        // Drop leading pause comma at start of utterance or right after sentence terminator.
        if matches!(ch, '，' | ',' | '、')
            && (prev_non_ws.is_none()
                || matches!(
                    prev_non_ws,
                    Some('。' | '！' | '？' | '!' | '?' | '：' | ':' | '；' | ';' | '\n')
                ))
        {
            i += 1;
            continue;
        }
        // Collapse repeated commas, including cross-script `, ，`.
        if matches!(ch, '，' | ',') && matches!(prev_non_ws, Some('，' | ',')) {
            i += 1;
            continue;
        }
        // Drop comma right before sentence terminator.
        if matches!(ch, '。' | '！' | '？' | '!' | '?') && matches!(prev_out, Some('，' | ',')) {
            out.pop();
        }
        // Collapse consecutive spaces (never touch newlines).
        if ch == ' ' && prev_out == Some(' ') {
            i += 1;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out.trim().to_string()
}

/// Applies deterministic spoken disfluency cleanup (Scenarios 05–07):
/// context-aware filler removal, stutter/repetition collapse with reduplication whitelists,
/// and half-sentence abort / overlapping self-refinement cleanup.
pub fn apply_disfluency_cleanup(
    raw: &str,
    mask: &ProtectionMask,
    _input: &CorrectionInput<'_>,
) -> (String, Vec<AppliedEdit>) {
    if raw.trim().is_empty()
        || mask.is_fully_protected_utterance()
        || is_trailing_incomplete_repair_cue(raw)
    {
        return (raw.to_string(), Vec::new());
    }

    let mut edits = Vec::new();
    let after_periods = repair_asr_pause_periods(raw, mask, &mut edits);
    let after_abort = apply_half_sentence_abort_and_refinement(&after_periods, mask, &mut edits);
    let after_fillers = apply_fillers(&after_abort, mask, &mut edits);
    let after_stutters = apply_stutters_and_repeats(&after_fillers, mask, &mut edits);

    if edits.is_empty() {
        return (raw.to_string(), Vec::new());
    }

    let cleaned = cleanup_punctuation_artifacts(&after_stutters, mask);
    if cleaned.is_empty() || cleaned == raw {
        return (raw.to_string(), Vec::new());
    }
    (cleaned, edits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_default(raw: &str) -> (String, Vec<AppliedEdit>) {
        let mask = ProtectionMask::default();
        let input = CorrectionInput::for_dictation(raw, true, None, &[], None);
        apply_disfluency_cleanup(raw, &mask, &input)
    }

    #[test]
    fn scenario05_context_aware_fillers_and_protections() {
        let (out, edits) = run_default("嗯，那个，我想问一下，就是，今天这个打包环节的人效，呃，大概是多少？");
        assert_eq!(out, "我想问一下，今天打包环节的人效大概是多少？");
        assert!(edits.iter().any(|e| e.scenario_id == 5 && e.op == EditOpKind::Delete));

        assert_eq!(run_default("那个，我想问一下").0, "我想问一下");
        assert_eq!(run_default("帮我打开那个文件").0, "帮我打开那个文件");
        assert_eq!(run_default("就是，今天比较忙").0, "今天比较忙");
        assert_eq!(run_default("我说的就是这个问题").0, "我说的就是这个问题");
        assert_eq!(run_default("嗯，好的收到。").0, "好的收到。");
        assert_eq!(run_default("嗯？你确定吗？").0, "嗯？你确定吗？");
        assert_eq!(run_default("啊？你说什么？").0, "啊？你说什么？");
        assert_eq!(run_default("嗯").0, "嗯");
        assert_eq!(run_default("呃今天下午开会").0, "今天下午开会");
        assert_eq!(run_default("额外成本要算进去").0, "额外成本要算进去");
    }

    #[test]
    fn scenario06_stutters_and_reduplication_whitelists() {
        assert_eq!(run_default("我我我觉得这个方案可以").0, "我觉得这个方案可以");
        assert_eq!(run_default("今天今天的货量比较大").0, "今天的货量比较大");
        assert_eq!(run_default("我们需要需要重新计算").0, "我们需要重新计算");
        assert_eq!(run_default("然后然后再进行打包").0, "然后再进行打包");
        assert_eq!(run_default("我想说的是我想说的是明天").0, "我想说的是明天");

        // Protected normal reduplications, emphasis, and negation intensity.
        assert_eq!(run_default("你帮我看看").0, "你帮我看看");
        assert_eq!(run_default("谢谢大家").0, "谢谢大家");
        assert_eq!(run_default("慢慢来").0, "慢慢来");
        assert_eq!(run_default("非常非常重要").0, "非常非常重要");
        assert_eq!(run_default("不不不，我不同意").0, "不不不，我不同意");
        assert_eq!(run_default("可以可以，没问题").0, "可以可以，没问题");
        assert_eq!(run_default("我们再研究研究").0, "我们再研究研究");
        assert_eq!(run_default("取得了成就就骄傲了").0, "取得了成就就骄傲了");
        assert_eq!(run_default("研究所所长来了").0, "研究所所长来了");
        assert_eq!(run_default("人才才能留下来").0, "人才才能留下来");
        assert_eq!(run_default("他现在在开会").0, "他现在在开会");
        assert_eq!(run_default("需要要求他们确认").0, "需要要求他们确认");
    }

    #[test]
    fn scenario07_half_sentence_abort_restart_and_refinement() {
        assert_eq!(
            run_default("我觉得这个问题应该从成本方面来……我们应该先分析人效的问题。").0,
            "我们应该先分析人效的问题。"
        );
        assert_eq!(
            run_default("帮我把这个表格做成一个，做成一个可以交互的 HTML 看板。").0,
            "帮我把这个表格做成一个可以交互的 HTML 看板。"
        );
        assert_eq!(
            run_default("我们现在要解决的是货量预测的，准确地说，是货量预测误差过大的问题。").0,
            "我们现在要解决的是货量预测误差过大的问题。"
        );

        // Protected concessive / additive pairs (no abort evidence!).
        assert_eq!(
            run_default("成本也要分析，不过我们应该先分析人效").0,
            "成本也要分析，不过我们应该先分析人效"
        );
        assert_eq!(
            run_default("成本很高，准确地说，是人力成本很高。").0,
            "成本很高，准确地说，是人力成本很高。"
        );
    }

    #[test]
    fn respects_trailing_repair_cues_and_protected_quotes() {
        assert_eq!(
            run_default("嗯，明天安排150人，不对").0,
            "嗯，明天安排150人，不对"
        );
        assert_eq!(
            run_default("他说“嗯，那个，我我我觉得可以”").0,
            "他说“嗯，那个，我我我觉得可以”"
        );
        let mask = ProtectionMask {
            locked_byte_ranges: vec![],
            is_meta_preserve_utterance: true,
            is_imperative_edit_command: false,
        };
        let input = CorrectionInput::for_dictation("我我我觉得可以", true, None, &[], None);
        assert_eq!(apply_disfluency_cleanup("我我我觉得可以", &mask, &input).0, "我我我觉得可以");
    }

    #[test]
    fn round2_s05_english_and_inline_spoken_fillers() {
        assert_eq!(
            run_default("So, um, what's your plan?").0,
            "So, what's your plan?"
        );
        assert_eq!(
            run_default("Um, actually, I agree.").0,
            "Actually, I agree."
        );
        assert_eq!(
            run_default("study in uh information systems").0,
            "study in information systems"
        );
        // Must not touch English words containing um/uh/er.
        assert_eq!(
            run_default("check the sum and server error").0,
            "check the sum and server error"
        );
        assert_eq!(
            run_default("嗯。今天把各位都叫过来。").0,
            "今天把各位都叫过来。"
        );
        assert_eq!(
            run_default("还有一些这个，呃。").0,
            "还有一些这个。"
        );
        assert_eq!(
            run_default("嗯嗯").0,
            "嗯嗯"
        );
        assert_eq!(
            run_default("下一步呢，就是说，先确认需求。").0,
            "下一步呢，先确认需求。"
        );
        assert_eq!(
            run_default("也就是说，预算保持不变。").0,
            "也就是说，预算保持不变。"
        );
        assert_eq!(
            run_default("这个这个那个咱们先讨论一下。").0,
            "咱们先讨论一下。"
        );
        assert_eq!(
            run_default("这个那个都挺好").0,
            "这个那个都挺好"
        );
    }

    #[test]
    fn round2_s06_aab_and_dunhao_stutters_with_protections() {
        assert_eq!(run_default("已已经确认完毕").0, "已经确认完毕");
        assert_eq!(run_default("感感觉还不错").0, "感觉还不错");
        assert_eq!(run_default("重重新计算一次").0, "重新计算一次");
        assert_eq!(run_default("马马上发出来").0, "马上发出来");
        assert_eq!(run_default("非非常感谢").0, "非常感谢");
        assert_eq!(run_default("特特别清楚").0, "特别清楚");
        assert_eq!(run_default("先先确认数据").0, "先确认数据");
        assert_eq!(run_default("上、上班高峰期").0, "上班高峰期");
        assert_eq!(run_default("我、我觉得没问题").0, "我觉得没问题");

        // Protections must hold.
        assert_eq!(run_default("高高兴兴去上班").0, "高高兴兴去上班");
        assert_eq!(run_default("马马虎虎凑合用").0, "马马虎虎凑合用");
        assert_eq!(run_default("可可爱爱").0, "可可爱爱");
        assert_eq!(run_default("可可粉很好喝").0, "可可粉很好喝");
        assert_eq!(run_default("汇总总数发给我").0, "汇总总数发给我");
        assert_eq!(run_default("非常非常重要").0, "非常非常重要");
        assert_eq!(run_default("不不不，我不同意").0, "不不不，我不同意");
        assert_eq!(run_default("可以可以，没问题").0, "可以可以，没问题");
        assert_eq!(run_default("一、二、三开始").0, "一、二、三开始");
    }

    #[test]
    fn round2_s07_topic_opener_ellipsis_abort_and_guards() {
        assert_eq!(
            run_default("关于下周排班的事……我觉得还是先确认预算吧。").0,
            "我觉得还是先确认预算吧。"
        );
        assert_eq!(
            run_default("这个打包流程的问题……我们还是先看分拣环节。").0,
            "我们还是先看分拣环节。"
        );
        // Completed clause or concessive/additive continuation must be kept.
        assert_eq!(
            run_default("昨天讨论了排班的事……然后今天确定了预算。").0,
            "昨天讨论了排班的事……然后今天确定了预算。"
        );
        assert_eq!(
            run_default("关于下周排班的事……我们已经定了，不过预算还要再核。").0,
            "关于下周排班的事……我们已经定了，不过预算还要再核。"
        );
    }

    #[test]
    fn round2_long_transcript_performance_stays_fast() {
        let long_text = "今天主要讨论一下小区环境问题，以及停车管理方案，另外把巡检节奏也确认清楚。".repeat(15);
        let t0 = std::time::Instant::now();
        let _ = run_default(&long_text);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(elapsed_ms < 25.0, "expected fast disfluency pass, got {elapsed_ms:.2}ms");
    }

    #[test]
    fn round2_s05_preserves_standalone_affirmation_and_question_fillers() {
        for s in ["嗯", "嗯？", "呃？", "啊？你确定？", "打呃很难受", "检查呃逆症状"] {
            assert_eq!(run_default(s).0, s, "expected KEEP for: {s}");
        }
    }

    #[test]
    fn round2_s05_filler_removal_handles_bilingual_clause_cleanly() {
        assert_eq!(
            run_default("Yeah, uh, where I come from, 嗯，我想先确认一下。").0,
            "Yeah, where I come from, 我想先确认一下。"
        );
    }

    #[test]
    fn round3_s06_ellipsis_comma_and_expanded_aab_stutters() {
        assert_eq!(run_default("需要…需要重新计算").0, "需要重新计算");
        assert_eq!(run_default("我觉得……我觉得先测试").0, "我觉得先测试");
        assert_eq!(run_default("我…我觉得没问题").0, "我觉得没问题");
        assert_eq!(run_default("这，这个方案不错").0, "这个方案不错");
        assert_eq!(run_default("讨讨论一下方案").0, "讨论一下方案");
        assert_eq!(run_default("更更加清楚了").0, "更加清楚了");
        assert_eq!(run_default("优优化一下流程").0, "优化一下流程");
        // Compound-suffix guards must stay protected.
        assert_eq!(run_default("变更更加麻烦").0, "变更更加麻烦");
        assert_eq!(run_default("新增增加成本").0, "新增增加成本");
        assert_eq!(run_default("解决决定不了").0, "解决决定不了");
        assert_eq!(run_default("不，不要删除").0, "不，不要删除");
        assert_eq!(run_default("好，好的").0, "好，好的");
    }

    #[test]
    fn round3_s07_tentative_aborts_and_refinement_variants() {
        assert_eq!(
            run_default("原本想下周上线……还是先做测试吧。").0,
            "还是先做测试吧。"
        );
        assert_eq!(
            run_default("我们准备改一下排班……算了，先分析人效。").0,
            "算了，先分析人效。"
        );
        assert_eq!(
            run_default("我们要解决的是货量预测的，准确地说是货量预测误差过大的问题。").0,
            "我们要解决的是货量预测误差过大的问题。"
        );
        // Conditional consequence must be kept!
        assert_eq!(
            run_default("如果今天下雨……我们就不去了。").0,
            "如果今天下雨……我们就不去了。"
        );
    }

    #[test]
    fn round3_s05_post_comma_ah_preserves_modal_particles() {
        assert_eq!(run_default("电动车的，啊我们先看一下。").0, "电动车的，我们先看一下。");
        assert_eq!(run_default("运动啊，大家一般都喜欢。").0, "运动啊，大家一般都喜欢。");
        assert_eq!(run_default("这个问题真不容易啊。").0, "这个问题真不容易啊。");
    }

    #[test]
    fn round3_s06_long_clause_repeat_over_12_chars() {
        assert_eq!(
            run_default("我们需要先确认今天打包环节的，我们需要先确认今天打包环节的整体人效。").0,
            "我们需要先确认今天打包环节的整体人效。"
        );
    }

    #[test]
    fn round4_s06_liang_range_stutter_and_guards() {
        assert_eq!(run_default("每家都是两两三辆车").0, "每家都是两三辆车");
        assert_eq!(run_default("大概两两三个人").0, "大概两三个人");
        assert_eq!(run_default("两两一组配对").0, "两两一组配对");
        assert_eq!(run_default("三三两两走过来").0, "三三两两走过来");
        assert_eq!(run_default("二零二六年").0, "二零二六年");
    }
}
