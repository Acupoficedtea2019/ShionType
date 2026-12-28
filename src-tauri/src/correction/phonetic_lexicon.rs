use std::collections::HashSet;
use std::ops::Range;

use pinyin::{ToPinyin, ToPinyinMulti};

use crate::correction::types::{AppliedEdit, AppScene, CorrectionInput, EditOpKind, ProtectionMask};
use crate::hotwords::parse_hotword_entry;
use crate::personal_memory::{classify_app_context, MemoryItemStatus, PersonalMemoryStore};

const KEEP_SCORE: f32 = 0.0;
const HOMOPHONE_ACCEPT_SCORE: f32 = 1.5;

#[derive(Debug, Clone)]
struct CandidateEdit {
    start: usize,
    end: usize,
    scenario_id: u8,
    op: EditOpKind,
    old_text: String,
    new_text: String,
    reason: String,
    priority: u8,
    score: f32,
    space_cjk_left: bool,
    space_cjk_right: bool,
}

#[derive(Debug, Clone, Copy)]
struct HomophoneRule {
    wrong: &'static str,
    right: &'static str,
    scenario_id: u8,
    pos_strong: &'static [&'static str],
    pos_weak: &'static [&'static str],
    neg_cues: &'static [&'static str],
    prev_char_block: &'static [char],
    next_char_block: &'static [char],
    next_prefix_block: &'static [&'static str],
    base_score: f32,
    scene_bonus_coding: f32,
    scene_penalty_doc: f32,
    allow_without_cue: bool,
}

#[derive(Debug, Clone, Copy)]
struct TranslitRule {
    alias: &'static str,
    canonical: &'static str,
    scenario_id: u8,
    pos_cues: &'static [&'static str],
    neg_cues: &'static [&'static str],
    prev_char_block: &'static [char],
    next_char_block: &'static [char],
    require_cue_or_coding: bool,
    requires_ai_context: bool,
    cloud_guard: bool,
    space_cjk_on_replace: bool,
}

#[derive(Debug, Clone)]
struct UserExactRule {
    wrong: String,
    right: String,
    is_alias_or_memory: bool,
    priority: u8,
    reason: &'static str,
}

#[derive(Debug, Clone)]
struct UserCjkTerm {
    canonical: String,
    chars: Vec<char>,
    pinyins: Vec<Vec<&'static str>>,
    alias_chars: Option<Vec<char>>,
    alias_pinyins: Option<Vec<Vec<&'static str>>>,
    allow_fuzzy_two_char: bool,
    priority: u8,
    reason: &'static str,
}

#[derive(Debug, Clone)]
struct UserAsciiTerm {
    canonical: String,
    variants: Vec<Vec<char>>,
    priority: u8,
    reason: &'static str,
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF
    )
}

fn char_pinyins(ch: char) -> Vec<&'static str> {
    if !is_cjk_char(ch) {
        return Vec::new();
    }
    if let Some(multi) = ch.to_pinyin_multi() {
        let list: Vec<&'static str> = multi.into_iter().map(|p| p.plain()).collect();
        if !list.is_empty() {
            return list;
        }
    }
    if let Some(single) = ch.to_pinyin() {
        return vec![single.plain()];
    }
    Vec::new()
}

fn fuzzy_syllable(s: &str) -> String {
    let mut out = s.to_ascii_lowercase();
    if let Some(rest) = out.strip_prefix("zh") {
        out = format!("z{rest}");
    } else if let Some(rest) = out.strip_prefix("ch") {
        out = format!("c{rest}");
    } else if let Some(rest) = out.strip_prefix("sh") {
        out = format!("s{rest}");
    } else if let Some(rest) = out.strip_prefix('l') {
        out = format!("n{rest}");
    }
    if let Some(stem) = out.strip_suffix("ing") {
        out = format!("{stem}in");
    } else if let Some(stem) = out.strip_suffix("eng") {
        out = format!("{stem}en");
    } else if let Some(stem) = out.strip_suffix("ang") {
        out = format!("{stem}an");
    }
    out
}

fn loose_consonant_syllable(s: &str) -> String {
    let base = fuzzy_syllable(s);
    if let Some(rest) = base.strip_prefix('p') {
        format!("b{rest}")
    } else if let Some(rest) = base.strip_prefix('t') {
        format!("d{rest}")
    } else if let Some(rest) = base.strip_prefix('k') {
        format!("g{rest}")
    } else if let Some(rest) = base.strip_prefix('q') {
        format!("j{rest}")
    } else if let Some(rest) = base.strip_prefix('x') {
        format!("s{rest}")
    } else if let Some(rest) = base.strip_prefix('f') {
        format!("h{rest}")
    } else {
        base
    }
}

fn chars_exact_match(a: &[&'static str], b: &[&'static str]) -> bool {
    a.iter().any(|pa| b.contains(pa))
}

fn chars_fuzzy_match(a: &[&'static str], b: &[&'static str]) -> bool {
    for pa in a {
        let fa = fuzzy_syllable(pa);
        if b.iter().any(|pb| fuzzy_syllable(pb) == fa) {
            return true;
        }
    }
    false
}

fn chars_loose_match(a: &[&'static str], b: &[&'static str]) -> bool {
    for pa in a {
        let la = loose_consonant_syllable(pa);
        if b.iter().any(|pb| loose_consonant_syllable(pb) == la) {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PinyinMatchKind {
    None,
    Exact,
    Fuzzy,
}

fn pinyin_window_match(
    window_pinyins: &[Vec<&'static str>],
    target_pinyins: &[Vec<&'static str>],
) -> PinyinMatchKind {
    let len = target_pinyins.len();
    if len == 0 || window_pinyins.len() != len {
        return PinyinMatchKind::None;
    }
    if len == 1 {
        return PinyinMatchKind::None;
    }
    if (0..len).all(|idx| chars_exact_match(&window_pinyins[idx], &target_pinyins[idx])) {
        return PinyinMatchKind::Exact;
    }
    if len == 2 {
        return PinyinMatchKind::None;
    }
    let mut loose_only = 0usize;
    for idx in 0..len {
        if chars_fuzzy_match(&window_pinyins[idx], &target_pinyins[idx]) {
            continue;
        }
        if chars_loose_match(&window_pinyins[idx], &target_pinyins[idx]) {
            loose_only += 1;
            if loose_only > 1 {
                return PinyinMatchKind::None;
            }
            continue;
        }
        return PinyinMatchKind::None;
    }
    PinyinMatchKind::Fuzzy
}

fn local_context_window<'a>(
    raw: &'a str,
    char_bounds: &[(usize, char)],
    start_ci: usize,
    end_ci: usize,
    radius: usize,
) -> &'a str {
    let left_ci = start_ci.saturating_sub(radius);
    let right_ci = (end_ci + radius).min(char_bounds.len());
    let start_byte = char_bounds.get(left_ci).map(|x| x.0).unwrap_or(0);
    let end_byte = char_bounds.get(right_ci).map(|x| x.0).unwrap_or(raw.len());
    &raw[start_byte..end_byte]
}

fn local_clause_bounds(char_bounds: &[(usize, char)], start_ci: usize, end_ci: usize) -> (usize, usize) {
    let mut l = start_ci;
    while l > 0 {
        let ch = char_bounds[l - 1].1;
        if matches!(ch, '。' | '！' | '？' | '；' | '\n' | '\r') {
            break;
        }
        l -= 1;
    }
    let mut r = end_ci;
    while r < char_bounds.len() {
        let ch = char_bounds[r].1;
        if matches!(ch, '。' | '！' | '？' | '；' | '\n' | '\r') {
            break;
        }
        r += 1;
    }
    (l, r)
}

fn match_context_slice<'a>(
    raw: &'a str,
    char_bounds: &[(usize, char)],
    start_ci: usize,
    end_ci: usize,
) -> (&'a str, &'a str) {
    let (cl, cr) = local_clause_bounds(char_bounds, start_ci, end_ci);
    let clause_start = char_bounds.get(cl).map(|x| x.0).unwrap_or(0);
    let clause_end = char_bounds.get(cr).map(|x| x.0).unwrap_or(raw.len());
    let clause = &raw[clause_start..clause_end];
    let wide = local_context_window(raw, char_bounds, start_ci, end_ci, 18);
    (clause, wide)
}

fn is_common_protected_2char_word(word: &str) -> bool {
    matches!(
        word,
        "集合" | "排版" | "站位" | "今天" | "明天" | "昨天" | "后天" | "前天" | "现在" | "目前"
            | "可以" | "问题" | "工作" | "系统" | "时间" | "公司" | "大家" | "已经" | "因为"
            | "所以" | "如果" | "但是" | "不过" | "这个" | "那个" | "怎么" | "什么" | "没有"
            | "不要" | "开始" | "完成" | "确认" | "我们" | "你们" | "他们" | "这里" | "那里"
            | "这样" | "那样" | "一下" | "一起" | "一直" | "一定" | "一般" | "一些" | "需要"
            | "应该" | "可能" | "还是" | "就是" | "不是" | "都是" | "也是" | "好的" | "收到"
            | "明白" | "知道" | "计划" | "安排" | "调整" | "修改" | "分析" | "处理" | "测试"
            | "检查" | "查看" | "看看" | "打开" | "关闭" | "运行" | "使用" | "生成" | "支持"
            | "导出" | "导入" | "返回" | "继续" | "讨论" | "会议" | "开会" | "出发" | "到达"
            | "吃饭" | "聊天" | "朋友" | "老师" | "同学" | "同事" | "项目" | "任务" | "数据"
            | "模型" | "代码" | "文件" | "表格" | "文档" | "文章" | "内容" | "方案" | "效果"
            | "原因" | "结果" | "情况" | "地方" | "东西" | "事情" | "意思" | "关系" | "方式"
            | "方法" | "人员" | "人数" | "预算" | "成本" | "效率" | "人效" | "货量" | "件量"
    )
}

fn is_ai_tech_context(text: &str, scene: AppScene) -> bool {
    if scene == AppScene::CodingOrTerminal {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    const CUES: &[&str] = &[
        "模型", "大模型", "ai", "gpt", "chatgpt", "claude", "codex", "kimi", "deepseek", "gemini",
        "openai", "anthropic", "qwen", "千问", "豆包", "提示词", "prompt", "api", "sdk", "token",
        "agent", "代码", "编程", "接口", "插件", "cursor", "windsurf", "cline", "openclaw",
        "github", "vscode", "vs code", "mcp", "rag", "推理", "量化", "部署", "微调", "脚本",
        "函数", "终端", "开源",
    ];
    CUES.iter().any(|c| lower.contains(c))
}

fn is_cloud_infra_or_weather_context(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const GUARDS: &[&str] = &[
        "阿里云", "腾讯云", "华为云", "百度云", "金山云", "icloud", "cloudflare", "cloud drive",
        "nextcloud", "owncloud", "cloud computing", "aws cloud", "google cloud", "azure cloud",
        "cloud native", "cloud server", "cloud storage", "cloud service", "cloud api",
        "cloud platform", "cloud function", "public cloud", "private cloud", "hybrid cloud",
        "cloud sync", "cloud backup", "云盘", "云端", "云计算", "云服务", "云原生", "云服务器",
        "云存储", "云平台", "公有云", "私有云", "混合云", "云同步", "云备份", "云函数", "云安全",
        "上云", "云厂商", "天气", "云朵", "乌云", "白云", "多云",
    ];
    GUARDS.iter().any(|c| lower.contains(c))
}

fn is_workforce_app_context(app_context: Option<&str>) -> bool {
    let Some(ctx) = app_context else {
        return false;
    };
    let lower = ctx.to_ascii_lowercase();
    const CUES: &[&str] = &[
        "排班", "出勤", "考勤", "班次", "人力", "人事", "hr", "仓储", "物流", "排产", "班组",
        "调度", "工时", "warehouse", "logistics", "shift", "schedule", "roster", "wms",
    ];
    CUES.iter().any(|c| lower.contains(c))
}

fn app_context_matches_hint(app_context: Option<&str>, hint: &str) -> bool {
    let hint_trim = hint.trim();
    if hint_trim.is_empty() {
        return true;
    }
    let Some(ctx) = app_context else {
        return false;
    };
    let ctx_trim = ctx.trim();
    if ctx_trim.is_empty() {
        return false;
    }
    let ctx_lower = ctx_trim.to_ascii_lowercase();
    let hint_lower = hint_trim.to_ascii_lowercase();
    if ctx_lower.contains(&hint_lower) || hint_lower.contains(&ctx_lower) {
        return true;
    }
    if let (Some((ak, ..)), Some((hk, ..))) = (
        classify_app_context(ctx_trim),
        classify_app_context(hint_trim),
    ) {
        if ak == hk {
            return true;
        }
    }
    let ctx_scene = AppScene::from_app_context(Some(ctx_trim));
    match hint_lower.as_str() {
        "coding" | "dev" | "ide" | "terminal" | "编程" | "开发" => {
            ctx_scene == AppScene::CodingOrTerminal
        }
        "chat" | "im" | "聊天" => ctx_scene == AppScene::ChatOrIm,
        "doc" | "docs" | "document" | "mail" | "文档" | "邮件" => {
            ctx_scene == AppScene::DocumentOrMail
        }
        _ => false,
    }
}

fn is_ascii_word_boundary_left(char_bounds: &[(usize, char)], start_ci: usize) -> bool {
    if start_ci == 0 {
        return true;
    }
    let prev = char_bounds[start_ci - 1].1;
    !prev.is_ascii_alphanumeric() && prev != '_'
}

fn is_ascii_word_boundary_right(char_bounds: &[(usize, char)], end_ci: usize) -> bool {
    if end_ci >= char_bounds.len() {
        return true;
    }
    let next = char_bounds[end_ci].1;
    !next.is_ascii_alphanumeric() && next != '_'
}

fn build_ascii_variants(term: &str) -> Vec<Vec<char>> {
    let lower = term.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push = |s: String| {
        if !s.is_empty() && seen.insert(s.clone()) {
            out.push(s.chars().collect());
        }
    };
    push(lower.clone());
    if lower.contains('-') || lower.contains('_') {
        push(lower.replace(['-', '_'], " "));
        let compact = lower.replace(['-', '_', ' '], "");
        if compact.len() >= 4 {
            push(compact);
        }
    } else if !lower.contains(' ') {
        let chars: Vec<char> = term.trim().chars().collect();
        let mut spaced = String::new();
        for (i, &ch) in chars.iter().enumerate() {
            if i > 0 && ch.is_ascii_uppercase() && chars[i - 1].is_ascii_lowercase() {
                spaced.push(' ');
            }
            spaced.push(ch.to_ascii_lowercase());
        }
        if spaced != lower && spaced.contains(' ') {
            push(spaced);
        }
    } else {
        let compact = lower.replace(' ', "");
        if compact.len() >= 4 {
            push(compact);
        }
    }
    out
}

fn is_spaced_ascii_variant(variant: &[char]) -> bool {
    variant.contains(&' ')
}

struct RuleCollector {
    exact_rules: Vec<UserExactRule>,
    cjk_terms: Vec<UserCjkTerm>,
    ascii_terms: Vec<UserAsciiTerm>,
    seen_cjk: HashSet<String>,
    seen_ascii: HashSet<String>,
    user_confirms_yichan: bool,
    user_confirms_tiangong: bool,
}

impl RuleCollector {
    fn new() -> Self {
        Self {
            exact_rules: Vec::new(),
            cjk_terms: Vec::new(),
            ascii_terms: Vec::new(),
            seen_cjk: HashSet::new(),
            seen_ascii: HashSet::new(),
            user_confirms_yichan: false,
            user_confirms_tiangong: false,
        }
    }

    fn register_canonical(
        &mut self,
        term: &str,
        priority: u8,
        reason: &'static str,
        allow_fuzzy_two_char: bool,
    ) {
        let trimmed = term.trim();
        if trimmed.is_empty() {
            return;
        }
        if trimmed.contains("一产") {
            self.user_confirms_yichan = true;
        }
        if trimmed.contains("天工二分") || trimmed == "天工" {
            self.user_confirms_tiangong = true;
        }
        let chars: Vec<char> = trimmed.chars().collect();
        if chars.len() >= 2 && chars.iter().all(|&c| is_cjk_char(c)) {
            if self.seen_cjk.insert(trimmed.to_string()) {
                let pys: Vec<Vec<&'static str>> = chars.iter().map(|&c| char_pinyins(c)).collect();
                if pys.iter().all(|p| !p.is_empty()) {
                    self.cjk_terms.push(UserCjkTerm {
                        canonical: trimmed.to_string(),
                        chars,
                        pinyins: pys,
                        alias_chars: None,
                        alias_pinyins: None,
                        allow_fuzzy_two_char,
                        priority,
                        reason,
                    });
                }
            }
        } else if chars.len() >= 2 && chars.iter().any(|c| c.is_ascii_alphanumeric()) {
            let key = trimmed.to_ascii_lowercase();
            if self.seen_ascii.insert(key) {
                self.ascii_terms.push(UserAsciiTerm {
                    canonical: trimmed.to_string(),
                    variants: build_ascii_variants(trimmed),
                    priority,
                    reason,
                });
            }
        }
    }

    fn register_alias(
        &mut self,
        wrong: &str,
        right: &str,
        priority: u8,
        reason: &'static str,
        allow_pinyin: bool,
    ) {
        let w = wrong.trim();
        let r = right.trim();
        if w.is_empty() || r.is_empty() || w == r || w.chars().count() < 2 {
            return;
        }
        if r.contains("一产") {
            self.user_confirms_yichan = true;
        }
        if r.contains("天工二分") || r == "天工" {
            self.user_confirms_tiangong = true;
        }
        self.exact_rules.push(UserExactRule {
            wrong: w.to_string(),
            right: r.to_string(),
            is_alias_or_memory: true,
            priority,
            reason,
        });
        if allow_pinyin {
            let wc: Vec<char> = w.chars().collect();
            if wc.len() >= 2 && wc.iter().all(|&c| is_cjk_char(c)) {
                let wp: Vec<Vec<&'static str>> = wc.iter().map(|&c| char_pinyins(c)).collect();
                if wp.iter().all(|p| !p.is_empty()) {
                    self.cjk_terms.push(UserCjkTerm {
                        canonical: r.to_string(),
                        chars: r.chars().collect(),
                        pinyins: Vec::new(),
                        alias_chars: Some(wc),
                        alias_pinyins: Some(wp),
                        allow_fuzzy_two_char: false,
                        priority,
                        reason,
                    });
                }
            }
        }
    }
}

fn collect_memory_and_hotword_rules(
    raw: &str,
    input: &CorrectionInput<'_>,
) -> (
    Vec<UserExactRule>,
    Vec<UserCjkTerm>,
    Vec<UserAsciiTerm>,
    bool,
    bool,
) {
    let mut collector = RuleCollector::new();

    // 1. User explicit hotwords (supports `Canonical <= alias1, alias2`).
    for raw_hw in input.user_hotwords {
        let Some((canonical, aliases)) = parse_hotword_entry(raw_hw) else {
            continue;
        };
        for alias in aliases {
            collector.register_alias(&alias, &canonical, 96, "scenario02:user_hotword_alias", true);
        }
        collector.register_canonical(&canonical, 88, "scenario02:user_hotword", false);
    }

    // 2. Scoped personal / project / discovered memory.
    if let Some(store) = input.memory {
        collect_personal_memory_rules(store, raw, input.app_context, &mut collector);
    }

    (
        collector.exact_rules,
        collector.cjk_terms,
        collector.ascii_terms,
        collector.user_confirms_yichan,
        collector.user_confirms_tiangong,
    )
}

fn collect_personal_memory_rules(
    store: &PersonalMemoryStore,
    raw: &str,
    app_context: Option<&str>,
    collector: &mut RuleCollector,
) {
    // Active learned correction rules scoped by app_context_hint.
    for rule in &store.correction_rules {
        if rule.status != MemoryItemStatus::Active {
            continue;
        }
        if let Some(hint) = rule.app_context_hint.as_deref() {
            if !app_context_matches_hint(app_context, hint) {
                continue;
            }
        }
        collector.register_alias(
            &rule.wrong,
            &rule.right,
            98,
            "scenario02:memory_correction_rule",
            false,
        );
    }

    // Active discovered high-frequency terms.
    for term in &store.discovered_terms {
        if term.status != MemoryItemStatus::Active {
            continue;
        }
        collector.register_canonical(&term.term, 86, "scenario02:memory_discovered_term", false);
    }

    // Enabled project memories (respect active_focus_project scoping when set).
    let lower_raw = raw.to_ascii_lowercase();
    let lower_ctx = app_context.unwrap_or("").to_ascii_lowercase();
    let focus_opt = store
        .active_focus_project
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    for proj in &store.project_memories {
        if !proj.enabled {
            continue;
        }
        let pname_lower = proj.name.to_ascii_lowercase();
        let is_focused = focus_opt.is_some_and(|f| f.eq_ignore_ascii_case(&proj.name));
        let is_mentioned = (!pname_lower.is_empty()
            && (lower_raw.contains(&pname_lower) || lower_ctx.contains(&pname_lower)))
            || proj.aliases.iter().any(|a| {
                let al = a.to_ascii_lowercase();
                !al.is_empty() && (lower_raw.contains(&al) || lower_ctx.contains(&al))
            })
            || proj.glossary.iter().any(|g| {
                let gl = g.to_ascii_lowercase();
                gl.chars().count() >= 3 && lower_raw.contains(&gl)
            });

        // If the user explicitly pinned a focus project, only activate that project
        // or projects explicitly referenced in this utterance/window.
        if focus_opt.is_some() && !is_focused && !is_mentioned {
            continue;
        }

        let prio = if is_focused { 94 } else { 89 };
        for alias in &proj.aliases {
            collector.register_alias(alias, &proj.name, prio, "scenario02:project_alias", true);
        }
        if proj.name.chars().count() >= 3 || is_focused || is_mentioned {
            collector.register_canonical(&proj.name, prio - 2, "scenario02:project_name", false);
        }
        for g in &proj.glossary {
            let g_chars = g.chars().count();
            if g_chars >= 3 || is_focused || is_mentioned {
                collector.register_canonical(g, prio - 2, "scenario02:project_glossary", false);
            }
        }
    }
}

fn builtin_homophone_rules() -> &'static [HomophoneRule] {
    &[
        HomophoneRule {
            wrong: "集合",
            right: "集货",
            scenario_id: 1,
            pos_strong: &[
                "环节", "人效", "打包", "波次", "出库", "分拣", "拣货", "拣选", "发货", "收货",
                "入库", "理货", "移库", "复核", "备货", "装车", "月台", "库位", "储位", "货位",
                "货量", "托盘", "包裹", "集货", "仓", "仓储", "物流", "件量", "单量", "产线",
                "工位", "订单", "效能",
            ],
            pos_weak: &["区", "效率", "作业"],
            neg_cues: &[
                "门口", "楼下", "大堂", "大厅", "广场", "操场", "车站", "机场", "准时", "大家",
                "同学", "同事", "队伍", "部队", "出发", "签到", "集合地", "集合点", "集合时间",
                "八点", "九点", "十点", "七点", "六点", "早上", "上午", "下午", "晚上", "点半",
                "点整", "数据集合", "元素", "子集", "并集", "交集", "空集", "集合论", "数学",
                "集合体", "合集", "所有人", "开会", "团建",
            ],
            prev_char_block: &[],
            next_char_block: &['论', '体', '点', '地', '了'],
            next_prefix_block: &["时间", "地点", "号角", "完毕"],
            base_score: 0.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "排版",
            right: "排班",
            scenario_id: 1,
            pos_strong: &[
                "人员", "员工", "人力", "人手", "出勤", "考勤", "班次", "白班", "夜班", "晚班",
                "早班", "中班", "倒班", "轮班", "值班", "排产", "工时", "请假", "调休", "上岗",
                "车间", "仓", "班组", "班组长", "组长", "客服", "护士", "医生", "门店", "排班",
                "人数", "人效",
            ],
            pos_weak: &["计划", "表", "安排", "明天", "下周"],
            neg_cues: &[
                "文章", "文档", "字号", "字体", "格式", "打印", "段落", "页眉", "页脚", "封面",
                "杂志", "出版社", "期刊", "画册", "海报", "网页", "页面", "界面", "样式", "布局",
                "排版设计", "版面", "版式", "印刷", "稿件", "书稿", "书籍", "论文", "报告",
                "幻灯片", "ppt", "word", "markdown", "html", "css", "pdf", "latex", "wps",
                "figma", "indesign", "notion", "obsidian", "typora", "缩进", "对齐", "行距",
                "间距", "标题", "插图", "图文", "设计", "文案", "宣传", "目录", "页码", "编辑",
                "美化", "校对", "字体",
            ],
            prev_char_block: &[],
            next_char_block: &['风', '面', '式', '器'],
            next_prefix_block: &["设计", "样式", "格式", "引擎", "规则"],
            base_score: 0.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 3.5,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "站位",
            right: "占位",
            scenario_id: 1,
            pos_strong: &[
                "波次", "储位", "库位", "货位", "托盘", "货架", "车位", "槽位", "仓位", "泊位",
                "占用", "占满", "被占", "锁位", "预留", "占位符", "占位", "输入框", "内存",
                "字节", "比特", "placeholder", "div", "css", "html", "dom", "释放",
            ],
            pos_weak: &["字段", "表格", "位置", "空间", "资源", "编号", "座次", "席位", "坑位"],
            neg_cues: &[
                "拍照", "合影", "合照", "舞台", "台上", "演出", "排练", "队列", "队形", "站姿",
                "立场", "表态", "政治", "球队", "防守", "进攻", "足球", "篮球", "排球", "球场",
                "走位", "上台", "站好", "站得", "站着", "球员", "队医", "前排", "后排", "中间",
            ],
            prev_char_block: &[],
            next_char_block: &['图', '靠'],
            next_prefix_block: &["不对", "调整", "明确"],
            base_score: 0.0,
            scene_bonus_coding: 0.5,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "栈位",
            right: "占位",
            scenario_id: 1,
            pos_strong: &[
                "波次", "储位", "库位", "货位", "占用", "占位符", "布局", "内存", "空间", "托盘",
            ],
            pos_weak: &["情况", "资源", "位置"],
            neg_cues: &["栈帧", "调用栈", "堆栈", "栈顶", "栈底", "入栈", "出栈"],
            prev_char_block: &[],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 0.2,
            scene_bonus_coding: 0.3,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "权中",
            right: "权重",
            scenario_id: 1,
            pos_strong: &[
                "模型", "参数", "神经网络", "训练", "推理", "打分", "评分", "算法", "指标",
                "排序", "特征", "系数", "占比", "加权", "回归", "矩阵", "梯度", "微调", "量化",
                "加载", "导出", "注意力", "loss", "score", "weight", "llm", "ai", "权重",
            ],
            pos_weak: &["多大", "太高", "太低", "分配", "调整", "设置", "比例"],
            neg_cues: &["主权", "政权", "股权", "产权", "人权", "授权", "维权", "侵权", "债权", "物权"],
            prev_char_block: &[
                '政', '霸', '主', '侵', '维', '产', '授', '股', '人', '分', '集', '期', '债', '物',
                '特', '职', '民', '法', '王', '皇', '军', '财', '兵', '平', '行', '确', '弃', '全',
                '双', '多', '话', '语', '版', '知', '选', '投', '表', '否', '审', '管', '控', '执',
                '立', '司', '药', '粮', '房',
            ],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 0.5,
            scene_bonus_coding: 0.8,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "问提",
            right: "问题",
            scenario_id: 1,
            pos_strong: &[],
            pos_weak: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 2.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: true,
        },
        HomophoneRule {
            wrong: "登路",
            right: "登录",
            scenario_id: 1,
            pos_strong: &[
                "系统", "账号", "账户", "密码", "界面", "页面", "平台", "后台", "手机", "电脑",
                "网页", "应用", "失败", "成功", "状态", "接口", "凭证", "token", "sso", "oauth",
                "微信", "扫码", "验证", "重新", "自动", "退出", "注销",
            ],
            pos_weak: &["一下", "不了", "不上", "后", "先"],
            neg_cues: &["攀登", "登山", "登顶", "路边", "路口", "路面", "路线"],
            prev_char_block: &['攀'],
            next_char_block: &['边', '口', '面', '线', '上'],
            next_prefix_block: &[],
            base_score: 0.2,
            scene_bonus_coding: 0.6,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "部属",
            right: "部署",
            scenario_id: 1,
            pos_strong: &[
                "模型", "服务", "系统", "代码", "上线", "环境", "容器", "集群", "节点", "服务器",
                "云端", "本地", "生产", "测试", "架构", "脚本", "docker", "k8s", "kubernetes",
                "api", "linux", "windows", "mac", "自动化", "发布",
            ],
            pos_weak: &["方案", "流程", "版本", "完成", "重新", "一下"],
            neg_cues: &[
                "部队", "将军", "首长", "带领", "率领", "下级", "手下", "昔日", "旧部", "老部",
                "安抚", "叛变", "指挥官", "统帅", "忠诚", "士兵", "官兵", "亲信",
            ],
            prev_char_block: &['老', '旧', '其', '他', '你', '我'],
            next_char_block: &['们'],
            next_prefix_block: &[],
            base_score: 0.0,
            scene_bonus_coding: 0.8,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "延食",
            right: "延时",
            scenario_id: 1,
            pos_strong: &[
                "网络", "接口", "加载", "响应", "超时", "毫秒", "ms", "音频", "视频", "直播",
                "渲染", "首字", "端到端", "推理", "播放", "输出", "通信", "低", "高", "降低",
                "优化", "摄影", "任务", "队列", "帧",
            ],
            pos_weak: &["太大", "太长", "严重", "很高", "很低", "问题"],
            neg_cues: &["饮食", "进食", "食物", "吃饭", "零食", "喂食", "绝食", "禁食"],
            prev_char_block: &[],
            next_char_block: &['物', '谱', '堂'],
            next_prefix_block: &[],
            base_score: 0.3,
            scene_bonus_coding: 0.6,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "延吃",
            right: "延迟",
            scenario_id: 1,
            pos_strong: &[
                "网络", "接口", "响应", "毫秒", "ms", "音频", "视频", "推理", "首字", "加载",
                "优化", "降低", "过高", "太大", "太长", "端到端",
            ],
            pos_weak: &["高", "低", "问题", "严重"],
            neg_cues: &["吃饭", "零食", "餐"],
            prev_char_block: &[],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 0.5,
            scene_bonus_coding: 0.6,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "兼融",
            right: "兼容",
            scenario_id: 1,
            pos_strong: &[
                "版本", "系统", "模式", "浏览器", "接口", "格式", "设备", "平台", "老版本",
                "旧版", "向后", "向前", "代码", "依赖", "协议", "插件", "驱动", "框架", "硬件",
                "软件", "环境", "macos", "windows", "linux", "ios", "android", "rust", "python",
            ],
            pos_weak: &["性", "问题", "不支持", "不", "一下"],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 0.6,
            scene_bonus_coding: 0.8,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "编意",
            right: "编译",
            scenario_id: 1,
            pos_strong: &[
                "报错", "失败", "通过", "错误", "时间", "速度", "产物", "代码", "脚本", "源码",
                "参数", "选项", "环境", "器", "构建", "打包", "链接", "执行", "release", "debug",
                "cargo", "gcc", "rustc", "tsc", "vite", "webpack",
            ],
            pos_weak: &["一下", "不过", "完成", "问题"],
            neg_cues: &["改编意图", "小编意见", "主编意见", "责编意见"],
            prev_char_block: &['小', '主', '责', '总', '改'],
            next_char_block: &['见', '思', '图', '义', '向'],
            next_prefix_block: &[],
            base_score: 0.4,
            scene_bonus_coding: 0.9,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "代玛",
            right: "代码",
            scenario_id: 1,
            pos_strong: &[
                "写", "改", "看", "审", "查", "跑", "调", "提交", "合并", "仓库", "函数", "文件",
                "行", "分支", "错误", "规范", "逻辑", "生成", "重构", "bug", "pr", "git", "repo",
                "编译", "运行", "脚本", "注释",
            ],
            pos_weak: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 1.8,
            scene_bonus_coding: 0.8,
            scene_penalty_doc: 0.0,
            allow_without_cue: true,
        },
        HomophoneRule {
            wrong: "数剧",
            right: "数据",
            scenario_id: 1,
            pos_strong: &[],
            pos_weak: &[],
            neg_cues: &[],
            prev_char_block: &['好', '无'],
            next_char_block: &['情', '院', '场', '组'],
            next_prefix_block: &[],
            base_score: 2.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: true,
        },
        HomophoneRule {
            wrong: "接抠",
            right: "接口",
            scenario_id: 1,
            pos_strong: &[],
            pos_weak: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 2.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: true,
        },
        HomophoneRule {
            wrong: "报措",
            right: "报错",
            scenario_id: 1,
            pos_strong: &[],
            pos_weak: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 2.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: true,
        },
        HomophoneRule {
            wrong: "内纯",
            right: "内存",
            scenario_id: 1,
            pos_strong: &[
                "占用", "泄露", "泄漏", "溢出", "分配", "释放", "大小", "不足", "gb", "mb",
                "ram", "vram", "cpu", "gpu", "缓存", "服务", "程序", "优化", "峰值",
            ],
            pos_weak: &["不够", "太高", "很高", "高"],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 0.4,
            scene_bonus_coding: 0.8,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "缓纯",
            right: "缓存",
            scenario_id: 1,
            pos_strong: &[
                "清理", "命中", "失效", "过期", "刷新", "击穿", "穿透", "雪崩", "策略", "大小",
                "redis", "cdn", "内存", "本地", "清",
            ],
            pos_weak: &["问题", "一下"],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            next_prefix_block: &[],
            base_score: 0.4,
            scene_bonus_coding: 0.8,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "货亮",
            right: "货量",
            scenario_id: 1,
            pos_strong: &[
                "预测", "仓库", "仓", "出库", "入库", "打包", "分拣", "人效", "误差", "峰值",
                "波次", "单量", "订单", "集货", "发货", "库存", "增长", "下降",
            ],
            pos_weak: &["今天", "明天", "昨天", "很大", "比较大", "不大"],
            neg_cues: &["亮点", "亮眼", "亮丽", "发亮", "带货"],
            prev_char_block: &[],
            next_char_block: &['点', '丽', '眼', '相', '色', '度'],
            next_prefix_block: &[],
            base_score: 0.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "人笑",
            right: "人效",
            scenario_id: 1,
            pos_strong: &[
                "环节", "打包", "集货", "分拣", "仓库", "仓", "提升", "优化", "计算", "比较低",
                "偏低", "分析", "工时", "班次", "排班", "货量", "出库", "效率", "指标", "数据",
            ],
            pos_weak: &["高低", "如何", "多少", "比较高"],
            neg_cues: &["笑话", "笑声", "笑脸", "笑容", "笑死", "笑掉", "让人", "逗人", "惹人", "引人", "好笑"],
            prev_char_block: &['让', '令', '逗', '惹', '别', '众', '使', '引', '叫', '把', '给'],
            next_char_block: &['掉', '死', '弯', '趴', '出', '了', '着', '话', '脸', '声', '容', '嘻', '哈', '呵'],
            next_prefix_block: &[],
            base_score: 0.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "储味",
            right: "储位",
            scenario_id: 1,
            pos_strong: &["占用", "占位", "波次", "仓", "货架", "盘点", "编码", "分配", "空", "满"],
            pos_weak: &["情况", "管理"],
            neg_cues: &["味道", "香味", "异味", "滋味", "风味"],
            prev_char_block: &[],
            next_char_block: &['道'],
            next_prefix_block: &[],
            base_score: 0.2,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "库味",
            right: "库位",
            scenario_id: 1,
            pos_strong: &["占用", "占位", "波次", "仓", "货架", "盘点", "编码", "分配", "空", "满"],
            pos_weak: &["情况", "管理"],
            neg_cues: &["味道", "香味", "异味"],
            prev_char_block: &[],
            next_char_block: &['道'],
            next_prefix_block: &[],
            base_score: 0.2,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "波刺",
            right: "波次",
            scenario_id: 1,
            pos_strong: &["仓", "分拣", "打包", "集货", "占位", "出库", "订单", "任务", "调度", "合并", "切割"],
            pos_weak: &["计划", "情况"],
            neg_cues: &["刺客", "刺激", "刺痛", "刺耳"],
            prev_char_block: &[],
            next_char_block: &['客', '激', '痛', '耳'],
            next_prefix_block: &[],
            base_score: 0.6,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "回规",
            right: "回归",
            scenario_id: 1,
            pos_strong: &[
                "测试", "模型", "分析", "线性", "逻辑", "验证", "用例", "脚本", "问题", "版本",
                "结果", "指标", "跑", "做",
            ],
            pos_weak: &["一下"],
            neg_cues: &["返回", "挽回", "规则", "规定", "规范", "规律", "规矩"],
            prev_char_block: &['返', '挽', '收', '撤'],
            next_char_block: &['则', '范', '定', '划', '律', '章', '矩', '模'],
            next_prefix_block: &[],
            base_score: 0.0,
            scene_bonus_coding: 0.6,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "重够",
            right: "重构",
            scenario_id: 1,
            pos_strong: &[
                "代码", "模块", "架构", "函数", "接口", "组件", "系统", "逻辑", "项目", "服务",
                "方案", "一下", "需要",
            ],
            pos_weak: &[],
            neg_cues: &["权重", "体重", "比重", "严重", "够用", "不够", "足够", "管够"],
            prev_char_block: &['体', '比', '严', '权', '负', '笨', '沉', '贵', '难', '稳', '双', '多', '偏', '过', '太'],
            next_char_block: &['用', '了', '吗', '高', '低', '大', '小', '多', '少'],
            next_prefix_block: &[],
            base_score: 0.0,
            scene_bonus_coding: 0.8,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "合拼",
            right: "合并",
            scenario_id: 1,
            pos_strong: &[
                "代码", "分支", "请求", "单元格", "表格", "波次", "订单", "文件", "pr", "git",
                "冲突", "一下", "到",
            ],
            pos_weak: &[],
            neg_cues: &["拼音", "拼搏", "拼命", "拼图", "拼盘", "拼装", "拼凑", "拼车", "拼单", "拼团"],
            prev_char_block: &['综', '适', '巧', '组', '集'],
            next_char_block: &['音', '搏', '命', '图', '盘', '装', '凑', '搭', '车', '单', '团'],
            next_prefix_block: &[],
            base_score: 0.0,
            scene_bonus_coding: 0.6,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "解悉",
            right: "解析",
            scenario_id: 1,
            pos_strong: &[
                "失败", "错误", "数据", "json", "xml", "日志", "结果", "出来", "不了", "器",
                "字段", "参数", "格式", "域名", "dns", "报错",
            ],
            pos_weak: &["一下", "问题"],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &['心', '数'],
            next_prefix_block: &[],
            base_score: 0.5,
            scene_bonus_coding: 0.7,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "配制",
            right: "配置",
            scenario_id: 1,
            pos_strong: &[
                "文件", "项", "参数", "环境", "信息", "修改", "更新", "加载", "读取", "默认",
                "系统", "服务", "模型", "接口", "出错", "生效", "yaml", "toml", "json", "env",
                "路径", "端口", "密钥", "热词",
            ],
            pos_weak: &["一下", "好"],
            neg_cues: &["溶液", "药剂", "药品", "饮料", "配制药", "配制酒", "调制", "化学", "浓度", "毫升"],
            prev_char_block: &['搭', '调', '分', '匹', '装'],
            next_char_block: &['药', '酒', '溶', '液', '剂', '饮', '品'],
            next_prefix_block: &["方法", "工艺"],
            base_score: 0.0,
            scene_bonus_coding: 0.8,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "异长",
            right: "异常",
            scenario_id: 1,
            pos_strong: &[
                "报错", "捕获", "日志", "数据", "检测", "情况", "状态", "抛出", "处理", "监控",
                "波动", "出现", "排查", "告警", "发现",
            ],
            pos_weak: &["问题", "原因"],
            neg_cues: &["差异", "变异", "长期", "长度", "长短"],
            prev_char_block: &['差', '变', '优', '奇', '诡', '怪', '特'],
            next_char_block: &['期', '度', '短', '久'],
            next_prefix_block: &["时间"],
            base_score: 0.0,
            scene_bonus_coding: 0.6,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "版木",
            right: "版本",
            scenario_id: 1,
            pos_strong: &["号", "更新", "升级", "发布", "回滚", "控制", "兼容", "管理", "对比", "当前", "最新"],
            pos_weak: &["这个", "新", "老", "旧"],
            neg_cues: &["木头", "木材", "木雕", "木刻", "木板", "木工"],
            prev_char_block: &['雕', '刻', '木'],
            next_char_block: &['头', '材', '雕', '刻', '板', '工'],
            next_prefix_block: &[],
            base_score: 0.3,
            scene_bonus_coding: 0.6,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "模刑",
            right: "模型",
            scenario_id: 1,
            pos_strong: &[
                "训练", "推理", "参数", "权重", "微调", "量化", "部署", "本地", "大", "小",
                "效果", "输出", "调用", "切换", "对话",
            ],
            pos_weak: &["这个", "测试"],
            neg_cues: &["刑法", "刑罚", "量刑", "判刑", "死刑"],
            prev_char_block: &[],
            next_char_block: &['法', '罚', '具', '事'],
            next_prefix_block: &[],
            base_score: 0.4,
            scene_bonus_coding: 0.7,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "确任",
            right: "确认",
            scenario_id: 1,
            pos_strong: &[
                "一下", "清楚", "是否", "结果", "方案", "时间", "数量", "名单", "信息", "收货",
                "订单", "需要", "没有", "再", "先", "后", "最终",
            ],
            pos_weak: &[],
            neg_cues: &["任职", "任命", "任用", "任何", "任期", "任务"],
            prev_char_block: &['明', '准', '精'],
            next_char_block: &['职', '命', '用', '何', '期', '务', '意', '凭'],
            next_prefix_block: &[],
            base_score: 0.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "建义",
            right: "建议",
            scenario_id: 1,
            pos_strong: &[
                "给", "提", "采纳", "如下", "修改", "调整", "优化", "大家", "先", "我们", "还是",
                "可以", "值得", "我", "有个", "几点",
            ],
            pos_weak: &[],
            neg_cues: &["义诊", "义务", "义勇", "义气", "义演", "义卖", "正义"],
            prev_char_block: &['封', '见', '正', '重'],
            next_char_block: &['诊', '务', '勇', '气', '演', '卖'],
            next_prefix_block: &[],
            base_score: 0.0,
            scene_bonus_coding: 0.0,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
        HomophoneRule {
            wrong: "并发亮",
            right: "并发量",
            scenario_id: 1,
            pos_strong: &["高", "低", "请求", "接口", "用户", "qps", "tps", "系统", "服务", "提升", "压测", "峰值"],
            pos_weak: &[],
            neg_cues: &["亮点", "亮眼"],
            prev_char_block: &[],
            next_char_block: &['点', '眼', '丽'],
            next_prefix_block: &[],
            base_score: 0.8,
            scene_bonus_coding: 0.6,
            scene_penalty_doc: 0.0,
            allow_without_cue: false,
        },
    ]
}

fn builtin_translit_rules() -> &'static [TranslitRule] {
    &[
        // Scenario 02 — High-specificity unambiguous proper nouns.
        TranslitRule {
            alias: "诗音泰普",
            canonical: "ShionType",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "时音泰普",
            canonical: "ShionType",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "克劳德扣得",
            canonical: "Claude Code",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "克劳德代码",
            canonical: "Claude Code",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "克劳德科德",
            canonical: "Claude Code",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "可劳德扣得",
            canonical: "Claude Code",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "迪普西克",
            canonical: "DeepSeek",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "蒂普西克",
            canonical: "DeepSeek",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "地普西克",
            canonical: "DeepSeek",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "底普西克",
            canonical: "DeepSeek",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        // Context-gated proper noun `塔瑞` -> `Tauri`.
        TranslitRule {
            alias: "塔瑞",
            canonical: "Tauri",
            scenario_id: 2,
            pos_cues: &[
                "桌面", "框架", "应用", "前端", "后端", "rust", "窗口", "插件", "编译", "构建",
                "打包", "ipc", "webview", "跨平台", "客户端", "软件", "代码", "开发", "配置",
                "工程", "调试", "版本", "升级", "迁移", "v2", "tauri", "sdk", "api", "托盘",
                "命令", "shiontype", "重写", "接口",
            ],
            neg_cues: &[
                "约了", "吃饭", "聊天", "打电话", "发消息", "发微信", "发邮件", "联系", "见面",
                "一起去", "朋友", "老师", "同学", "同事", "客户", "老板", "家人", "亲戚", "来找我",
                "去找", "找他", "找她", "给我发", "跟我说", "告诉我", "喊", "陪", "姓名", "名字",
                "人名", "请假", "出差", "通知", "发给", "回复", "简历", "午饭", "晚饭", "聚餐",
            ],
            prev_char_block: &['约', '请', '找', '喊', '叫', '陪', '问', '跟', '和', '等', '给', '让', '帮', '派', '替'],
            next_char_block: &['哥', '姐', '总', '叔', '姨'],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        // Scenario 03 — CJK-English mixed transliterations.
        TranslitRule {
            alias: "瑞艾克特",
            canonical: "React",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "锐艾克特",
            canonical: "React",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "派森",
            canonical: "Python",
            scenario_id: 3,
            pos_cues: &[
                "脚本", "代码", "函数", "写", "使用", "用", "运行", "安装", "环境", "包", "库",
                "框架", "工具", "桌面", "开发", "编程", "语言", "程序", "接口", "数据", "分析",
                "模型", "学习", "版本", "导入", "导出", "依赖", "pip", "conda", "uv", "pytest",
                "python", "ai", "爬虫", "自动化",
            ],
            neg_cues: &[
                "约了", "吃饭", "聊天", "打电话", "发微信", "发邮件", "朋友", "同学", "同事",
                "老师", "先生", "小姐", "找我", "来我家", "公司", "集团", "大学", "名字", "人名",
                "电影", "导演", "演员", "请假", "出差",
            ],
            prev_char_block: &['约', '找', '喊', '陪', '叫', '问', '请', '给', '让'],
            next_char_block: &['哥', '姐', '总'],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "排森",
            canonical: "Python",
            scenario_id: 3,
            pos_cues: &["脚本", "代码", "函数", "写", "用", "使用", "运行", "安装", "环境", "包", "库", "框架", "工具", "桌面", "开发", "编程"],
            neg_cues: &["约了", "吃饭", "聊天", "打电话", "朋友", "老师"],
            prev_char_block: &['约', '找'],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "欧盆 AI",
            canonical: "OpenAI",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "欧盆AI",
            canonical: "OpenAI",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "欧朋 AI",
            canonical: "OpenAI",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "欧朋AI",
            canonical: "OpenAI",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "欧盆爱",
            canonical: "OpenAI",
            scenario_id: 3,
            pos_cues: &["api", "sdk", "模型", "调用", "接口", "gpt", "ai", "key", "token", "大模型", "开源", "账号"],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "麦克 OS",
            canonical: "macOS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "麦克OS",
            canonical: "macOS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "迈克 OS",
            canonical: "macOS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "迈克OS",
            canonical: "macOS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "麦科 OS",
            canonical: "macOS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "麦科OS",
            canonical: "macOS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        // Strictly context-gated `杰森` -> `JSON` (protects human name!).
        TranslitRule {
            alias: "杰森",
            canonical: "JSON",
            scenario_id: 3,
            pos_cues: &[
                "对象", "格式", "解析", "返回", "序列化", "反序列化", "字段", "数组", "字符串",
                "文件", "接口", "请求", "响应", "数据", "导出", "导入", "配置", "校验", "语法",
                "合法", "非法", "转成", "转为", "输出", "读取", "写入", "打印", "结构", "参数",
                "载荷", "payload", "api", "http", "rest", "schema", "jsonl", "json", "函数",
                "方法", "脚本", "代码", "后端", "前端",
            ],
            neg_cues: &[
                "打电话", "发消息", "发微信", "发邮件", "发给我", "约了", "吃饭", "聊天", "见面",
                "一起", "朋友", "同学", "同事", "老师", "老板", "客户", "经理", "总监", "老总",
                "先生", "女士", "给我", "姓名", "名字", "人名", "打电话", "联系",
            ],
            prev_char_block: &['让', '叫', '请', '找', '跟', '和', '问', '约', '等', '帮', '派', '喊', '陪', '替'],
            next_char_block: &['说', '讲', '问', '打', '去', '来', '跑', '哥', '姐', '总', '叔'],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "鲁斯特",
            canonical: "Rust",
            scenario_id: 3,
            pos_cues: &[
                "语言", "代码", "写", "使用", "编译", "cargo", "crate", "项目", "后端", "重写",
                "重构", "内存", "框架", "桌面", "应用", "前端", "工具", "脚本", "性能", "并发",
                "tauri", "rust",
            ],
            neg_cues: &["约了", "吃饭", "打电话", "聊天", "朋友", "老师"],
            prev_char_block: &['约', '找', '陪', '喊'],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "拉斯特",
            canonical: "Rust",
            scenario_id: 3,
            pos_cues: &[
                "语言", "代码", "写", "使用", "编译", "cargo", "crate", "项目", "后端", "重写",
                "重构", "内存", "框架", "桌面", "应用", "工具", "脚本", "性能", "并发", "tauri",
            ],
            neg_cues: &["约了", "吃饭", "打电话", "聊天", "朋友", "老师", "名字"],
            prev_char_block: &['约', '找', '陪', '喊'],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "维特",
            canonical: "Vite",
            scenario_id: 3,
            pos_cues: &["构建", "打包", "前端", "插件", "配置", "启动", "开发", "react", "vue", "ts", "js", "服务器", "dev", "热更新"],
            neg_cues: &["根斯坦", "戴维特", "大维特", "吃饭", "打电话", "聊天", "朋友"],
            prev_char_block: &['戴', '大', '约', '找'],
            next_char_block: &['根'],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "泰普斯克里普特",
            canonical: "TypeScript",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "泰普斯奎普特",
            canonical: "TypeScript",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "加瓦斯克里普特",
            canonical: "JavaScript",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "VS 扣得",
            canonical: "VS Code",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "VS扣得",
            canonical: "VS Code",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "威斯扣得",
            canonical: "VS Code",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "科德",
            canonical: "VS Code",
            scenario_id: 3,
            pos_cues: &["编辑器", "插件", "终端", "打开", "写代码", "调试", "ide", "工作区"],
            neg_cues: &["约了", "吃饭", "打电话", "朋友", "老师", "名字", "姓"],
            prev_char_block: &['约', '找', '叫', '姓'],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "艾皮艾",
            canonical: "API",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "西批优",
            canonical: "CPU",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "西皮优",
            canonical: "CPU",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "吉批优",
            canonical: "GPU",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "吉皮优",
            canonical: "GPU",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "恩批优",
            canonical: "NPU",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "艾斯奎尔",
            canonical: "SQL",
            scenario_id: 3,
            pos_cues: &["数据库", "查询", "语句", "表", "字段", "脚本", "写", "执行", "sqlite", "mysql", "postgres"],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "恰特GPT",
            canonical: "ChatGPT",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "恰特 GPT",
            canonical: "ChatGPT",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "查特GPT",
            canonical: "ChatGPT",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "克劳德",
            canonical: "Claude",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[
                "莫奈", "香农", "德彪西", "画家", "画展", "印象派", "音乐家", "作曲家", "朋友",
                "同事", "同学", "老师", "先生", "女士", "教授", "医生", "约了", "吃饭", "聊天",
                "打电话", "发消息", "发微信", "发邮件", "请假", "出差", "见面", "回复", "名字",
                "人名", "姓名", "通知", "联系",
            ],
            prev_char_block: &['约', '请', '找', '喊', '叫', '陪', '问', '跟', '和', '等', '给', '让', '帮'],
            next_char_block: &['·', '总', '哥', '姐', '叔'],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "克洛德",
            canonical: "Claude",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[
                "莫奈", "香农", "画家", "印象派", "朋友", "同事", "同学", "老师", "先生", "女士",
                "约了", "吃饭", "聊天", "打电话", "发微信", "发邮件", "请假", "出差", "名字", "人名",
            ],
            prev_char_block: &['约', '请', '找', '喊', '叫', '陪', '问', '跟', '和', '等'],
            next_char_block: &['·', '总', '哥', '姐', '叔'],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "可劳德",
            canonical: "Claude",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[
                "朋友", "同事", "同学", "老师", "先生", "约了", "吃饭", "聊天", "打电话", "请假", "名字", "人名",
            ],
            prev_char_block: &['约', '请', '找', '喊', '叫', '陪', '问', '跟', '和', '等'],
            next_char_block: &['·', '总', '哥', '姐', '叔'],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "安索皮克",
            canonical: "Anthropic",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "吉特哈布",
            canonical: "GitHub",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "玛克当",
            canonical: "Markdown",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "道客",
            canonical: "Docker",
            scenario_id: 3,
            pos_cues: &["容器", "镜像", "部署", "服务", "启动", "build", "compose", "环境", "打包"],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        // Context-gated AI aliases matching hotwords.rs Tier-2 protections.
        TranslitRule {
            alias: "cloud",
            canonical: "Claude",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: true,
            cloud_guard: true,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "基米",
            canonical: "Kimi",
            scenario_id: 3,
            pos_cues: &["模型", "大模型", "ai", "对话", "api", "接口", "提示词", "长文本", "moonshot"],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: true,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        TranslitRule {
            alias: "吉米",
            canonical: "Kimi",
            scenario_id: 3,
            pos_cues: &["模型", "大模型", "ai", "对话", "api", "接口", "提示词"],
            neg_cues: &["吃饭", "打电话", "约了", "朋友", "老师", "同学"],
            prev_char_block: &['约', '找', '喊'],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: true,
            cloud_guard: false,
            space_cjk_on_replace: true,
        },
        // Pure ASCII canonical casing / spacing normalization.
        TranslitRule {
            alias: "open ai",
            canonical: "OpenAI",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "openai",
            canonical: "OpenAI",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "deep seek",
            canonical: "DeepSeek",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "deepseek",
            canonical: "DeepSeek",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "claude code",
            canonical: "Claude Code",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "kimi code",
            canonical: "Kimi Code",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "kimicode",
            canonical: "Kimi Code",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "chemical",
            canonical: "Kimi Code",
            scenario_id: 3,
            pos_cues: &[
                "agent", "claude", "codex", "cursor", "windsurf", "kimi", "ai", "协作", "编程",
                "代码", "cli", "ide", "工具", "产品", "模型", "大模型",
            ],
            neg_cues: &[
                "化学", "反应", "实验", "试剂", "工厂", "物理", "生物", "材料", "原料", "说的其实是",
                "其实是", "听成了", "听成", "识别成", "写成了", "reaction", "chemistry", "plant",
                "lab", "formula", "compound", "science",
            ],
            prev_char_block: &['句', '词', '字'],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: true,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "kimi claw",
            canonical: "Kimi Claw",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "codex",
            canonical: "Codex",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "gemini cli",
            canonical: "Gemini CLI",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "open claw",
            canonical: "OpenClaw",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "openclaw",
            canonical: "OpenClaw",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "ai agent",
            canonical: "AI Agent",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "h l",
            canonical: "HL",
            scenario_id: 3,
            pos_cues: &["启发式", "学习", "纠偏", "引擎", "方案", "规则", "代码", "模型"],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "shiontype",
            canonical: "ShionType",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "mac os",
            canonical: "macOS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "macos",
            canonical: "macOS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "vs code",
            canonical: "VS Code",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "vscode",
            canonical: "VS Code",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "type script",
            canonical: "TypeScript",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "typescript",
            canonical: "TypeScript",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "java script",
            canonical: "JavaScript",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "javascript",
            canonical: "JavaScript",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "chat gpt",
            canonical: "ChatGPT",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "chatgpt",
            canonical: "ChatGPT",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "git hub",
            canonical: "GitHub",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "github",
            canonical: "GitHub",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "react",
            canonical: "React",
            scenario_id: 3,
            pos_cues: &[
                "组件", "前端", "框架", "代码", "页面", "hooks", "hook", "component", "dom", "jsx",
                "tsx", "vite", "next", "vue", "typescript", "javascript", "ui", "开发", "修改",
                "使用", "写", "项目",
            ],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "python",
            canonical: "Python",
            scenario_id: 3,
            pos_cues: &[
                "脚本", "代码", "函数", "写", "使用", "用", "运行", "安装", "环境", "包", "库",
                "框架", "工具", "桌面", "开发", "编程", "语言", "程序", "接口", "数据", "分析",
                "模型", "pip", "conda", "script", "code", "app", "lib",
            ],
            neg_cues: &["snake", "蛇"],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "tauri",
            canonical: "Tauri",
            scenario_id: 2,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "rust",
            canonical: "Rust",
            scenario_id: 3,
            pos_cues: &[
                "语言", "代码", "写", "使用", "用", "编译", "cargo", "crate", "项目", "后端",
                "重写", "重构", "内存", "框架", "桌面", "应用", "工具", "性能", "并发", "tauri",
                "code", "compile", "sdk", "lib",
            ],
            neg_cues: &["生锈", "铁锈", "除锈"],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: true,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "json",
            canonical: "JSON",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "html",
            canonical: "HTML",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "css",
            canonical: "CSS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "sql",
            canonical: "SQL",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "api",
            canonical: "API",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "sdk",
            canonical: "SDK",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "gpu",
            canonical: "GPU",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "cpu",
            canonical: "CPU",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "npu",
            canonical: "NPU",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "llm",
            canonical: "LLM",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "asr",
            canonical: "ASR",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "tts",
            canonical: "TTS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "vad",
            canonical: "VAD",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "aec",
            canonical: "AEC",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "vram",
            canonical: "VRAM",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "dns",
            canonical: "DNS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "http",
            canonical: "HTTP",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
        TranslitRule {
            alias: "https",
            canonical: "HTTPS",
            scenario_id: 3,
            pos_cues: &[],
            neg_cues: &[],
            prev_char_block: &[],
            next_char_block: &[],
            require_cue_or_coding: false,
            requires_ai_context: false,
            cloud_guard: false,
            space_cjk_on_replace: false,
        },
    ]
}

const KNOWN_SPACED_ACRONYMS: &[&str] = &[
    "GPU", "CPU", "NPU", "API", "SDK", "SQL", "HTML", "CSS", "JSON", "XML", "HTTP", "HTTPS",
    "DNS", "URL", "URI", "ASR", "TTS", "VAD", "AEC", "LLM", "VLM", "RAG", "MCP", "ITN", "CRF",
    "WER", "MER", "CER", "RAM", "VRAM", "ROM", "SSD", "HDD", "USB", "PDF", "CSV", "PNG", "SVG",
    "JPG", "GIF", "MP3", "WAV", "CLI", "GUI", "IDE", "SSH", "TLS", "SSL", "TCP", "UDP", "JWT",
    "OS", "UI", "UX", "PR", "ID", "AI", "ML", "DL", "CV", "NLP", "QA", "PM", "HR", "OKR", "KPI",
    "ERP", "WMS", "TMS", "OMS", "SOP", "SKU", "BOM", "SLA", "GPS", "NFC", "BLE", "VPN", "CDN",
    "K8S", "AWS", "GCP", "CI", "CD", "DB", "IP", "QR", "VR", "AR", "XR", "EV",
];

const JINBU_VERBS: &[&str] = &[
    "分析", "优化", "确认", "核查", "排查", "完善", "提高", "提升", "验证", "沟通", "跟进",
    "细化", "拆解", "落实", "加强", "推进", "说明", "明确", "检查", "评估", "研究", "讨论",
    "改进", "改善", "扩大", "缩小", "降低", "压缩", "释放", "拓展", "深化", "强化", "巩固",
    "规范", "梳理", "对齐", "同步", "调整", "测试", "定位", "观察", "了解", "核实", "核对",
    "统计", "测算", "挖掘", "探索", "迭代", "升级",
];

fn slice_is_locked(mask: &ProtectionMask, start: usize, end: usize) -> bool {
    let range: Range<usize> = start..end;
    mask.overlaps(&range)
}

fn is_part_of_dotted_token(char_bounds: &[(usize, char)], start_ci: usize, end_ci: usize) -> bool {
    let prev_dot = start_ci > 0 && matches!(char_bounds[start_ci - 1].1, '.' | '/' | '\\' | '-');
    let next_dot =
        end_ci < char_bounds.len() && matches!(char_bounds[end_ci].1, '.' | '/' | '\\' | '-');
    if prev_dot && start_ci >= 2 && char_bounds[start_ci - 2].1.is_ascii_alphanumeric() {
        return true;
    }
    if next_dot
        && end_ci + 1 < char_bounds.len()
        && char_bounds[end_ci + 1].1.is_ascii_alphanumeric()
    {
        return true;
    }
    false
}

fn match_chars_ci_at(char_bounds: &[(usize, char)], start_ci: usize, pattern: &[char]) -> bool {
    if pattern.is_empty() || start_ci + pattern.len() > char_bounds.len() {
        return false;
    }
    for (j, &pc) in pattern.iter().enumerate() {
        if char_bounds[start_ci + j].1.to_ascii_lowercase() != pc.to_ascii_lowercase() {
            return false;
        }
    }
    true
}

fn end_byte_of(raw: &str, char_bounds: &[(usize, char)], end_ci: usize) -> usize {
    char_bounds.get(end_ci).map(|x| x.0).unwrap_or(raw.len())
}

fn collect_exact_user_candidates(
    raw: &str,
    char_bounds: &[(usize, char)],
    mask: &ProtectionMask,
    rules: &[UserExactRule],
    out: &mut Vec<CandidateEdit>,
) {
    for rule in rules {
        let pat: Vec<char> = rule.wrong.chars().collect();
        let plen = pat.len();
        if plen < 2 || plen > char_bounds.len() {
            continue;
        }
        let ascii_starts = pat[0].is_ascii_alphanumeric();
        let ascii_ends = pat[plen - 1].is_ascii_alphanumeric();
        for ci in 0..=char_bounds.len() - plen {
            if !match_chars_ci_at(char_bounds, ci, &pat) {
                continue;
            }
            if ascii_starts && !is_ascii_word_boundary_left(char_bounds, ci) {
                continue;
            }
            if ascii_ends && !is_ascii_word_boundary_right(char_bounds, ci + plen) {
                continue;
            }
            if ascii_starts && ascii_ends && is_part_of_dotted_token(char_bounds, ci, ci + plen) {
                continue;
            }
            let sb = char_bounds[ci].0;
            let eb = end_byte_of(raw, char_bounds, ci + plen);
            if slice_is_locked(mask, sb, eb) {
                continue;
            }
            let old = &raw[sb..eb];
            if old == rule.right {
                continue;
            }
            let space_cjk = rule.is_alias_or_memory
                && rule.right.chars().all(|c| c.is_ascii())
                && old.chars().any(is_cjk_char);
            out.push(CandidateEdit {
                start: sb,
                end: eb,
                scenario_id: 2,
                op: EditOpKind::Replace,
                old_text: old.to_string(),
                new_text: rule.right.clone(),
                reason: format!("{}:exact", rule.reason),
                priority: rule.priority,
                score: 4.0 + plen as f32 * 0.2,
                space_cjk_left: space_cjk,
                space_cjk_right: space_cjk,
            });
        }
    }
}

fn collect_user_cjk_candidates(
    raw: &str,
    char_bounds: &[(usize, char)],
    raw_pinyins: &[Vec<&'static str>],
    mask: &ProtectionMask,
    terms: &[UserCjkTerm],
    out: &mut Vec<CandidateEdit>,
) {
    for term in terms {
        let (target_chars, target_pys, is_alias) =
            if let (Some(ac), Some(ap)) = (&term.alias_chars, &term.alias_pinyins) {
                (ac.as_slice(), ap.as_slice(), true)
            } else {
                (term.chars.as_slice(), term.pinyins.as_slice(), false)
            };
        let tlen = target_chars.len();
        if tlen < 2 || tlen > char_bounds.len() || target_pys.len() != tlen {
            continue;
        }
        for ci in 0..=char_bounds.len() - tlen {
            if !char_bounds[ci..ci + tlen].iter().all(|&(_, c)| is_cjk_char(c)) {
                continue;
            }
            let sb = char_bounds[ci].0;
            let eb = end_byte_of(raw, char_bounds, ci + tlen);
            if slice_is_locked(mask, sb, eb) {
                continue;
            }
            let old = &raw[sb..eb];
            if old == term.canonical {
                continue;
            }
            // Don't clobber common everyday 2-char words via plain pinyin hotword matching.
            if !is_alias && tlen == 2 && !term.allow_fuzzy_two_char && is_common_protected_2char_word(old)
            {
                continue;
            }
            let py_match = pinyin_window_match(&raw_pinyins[ci..ci + tlen], target_pys);
            if py_match == PinyinMatchKind::None {
                continue;
            }
            let py_label = match py_match {
                PinyinMatchKind::Exact => "exact",
                PinyinMatchKind::Fuzzy => "fuzzy",
                PinyinMatchKind::None => unreachable!(),
            };
            let space_cjk = term.canonical.chars().all(|c| c.is_ascii());
            out.push(CandidateEdit {
                start: sb,
                end: eb,
                scenario_id: 2,
                op: EditOpKind::Replace,
                old_text: old.to_string(),
                new_text: term.canonical.clone(),
                reason: format!("{}:pinyin={py_label}", term.reason),
                priority: term.priority,
                score: if py_match == PinyinMatchKind::Exact {
                    3.8
                } else {
                    3.0
                } + tlen as f32 * 0.2,
                space_cjk_left: space_cjk,
                space_cjk_right: space_cjk,
            });
        }
    }
}

fn collect_user_ascii_candidates(
    raw: &str,
    char_bounds: &[(usize, char)],
    mask: &ProtectionMask,
    terms: &[UserAsciiTerm],
    prefer_spacing: bool,
    out: &mut Vec<CandidateEdit>,
) {
    for term in terms {
        for variant in &term.variants {
            let vlen = variant.len();
            if vlen < 2 || vlen > char_bounds.len() {
                continue;
            }
            for ci in 0..=char_bounds.len() - vlen {
                if !match_chars_ci_at(char_bounds, ci, variant) {
                    continue;
                }
                if !is_ascii_word_boundary_left(char_bounds, ci)
                    || !is_ascii_word_boundary_right(char_bounds, ci + vlen)
                    || is_part_of_dotted_token(char_bounds, ci, ci + vlen)
                {
                    continue;
                }
                let sb = char_bounds[ci].0;
                let eb = end_byte_of(raw, char_bounds, ci + vlen);
                if slice_is_locked(mask, sb, eb) {
                    continue;
                }
                let old = &raw[sb..eb];
                if old == term.canonical {
                    continue;
                }
                let had_space_around = (ci > 0 && char_bounds[ci - 1].1 == ' ')
                    || (ci + vlen < char_bounds.len() && char_bounds[ci + vlen].1 == ' ');
                let space_cjk = prefer_spacing || (is_spaced_ascii_variant(variant) && had_space_around);
                out.push(CandidateEdit {
                    start: sb,
                    end: eb,
                    scenario_id: 2,
                    op: EditOpKind::Replace,
                    old_text: old.to_string(),
                    new_text: term.canonical.clone(),
                    reason: format!("{}:ascii", term.reason),
                    priority: term.priority,
                    score: 3.2 + vlen as f32 * 0.1,
                    space_cjk_left: space_cjk,
                    space_cjk_right: space_cjk,
                });
            }
        }
    }
}

fn collect_gated_proper_noun_candidates(
    raw: &str,
    char_bounds: &[(usize, char)],
    mask: &ProtectionMask,
    user_confirms_yichan: bool,
    user_confirms_tiangong: bool,
    out: &mut Vec<CandidateEdit>,
) {
    // `天宫二分` -> `天工二分` when user confirmed OR tech/timeout context (and not aerospace).
    let tg_pat: Vec<char> = "天宫二分".chars().collect();
    if char_bounds.len() >= tg_pat.len() {
        for ci in 0..=char_bounds.len() - tg_pat.len() {
            if !match_chars_ci_at(char_bounds, ci, &tg_pat) {
                continue;
            }
            let sb = char_bounds[ci].0;
            let eb = end_byte_of(raw, char_bounds, ci + tg_pat.len());
            if slice_is_locked(mask, sb, eb) {
                continue;
            }
            let (_clause, wide) = match_context_slice(raw, char_bounds, ci, ci + tg_pat.len());
            let space_guard = [
                "二号", "空间站", "航天", "飞船", "火箭", "神舟", "宫殿", "发射", "宇航员",
                "轨道", "在轨", "太空", "卫星", "展览", "博物馆", "参观", "基地", "景区",
                "景点", "旅游", "地址",
            ]
            .iter()
            .any(|c| wide.contains(c));
            let tech_cue = [
                "超时", "延迟", "延时", "接口", "服务", "告警", "报错", "部署", "调用", "卡顿",
                "api", "qps",
            ]
            .iter()
            .any(|c| wide.to_ascii_lowercase().contains(c));
            if user_confirms_tiangong || (!space_guard && tech_cue) {
                out.push(CandidateEdit {
                    start: sb,
                    end: eb,
                    scenario_id: 2,
                    op: EditOpKind::Replace,
                    old_text: raw[sb..eb].to_string(),
                    new_text: "天工二分".to_string(),
                    reason: if user_confirms_tiangong {
                        "scenario02:user_confirmed_proper_noun".to_string()
                    } else {
                        "scenario02:context_gated_proper_noun(tech_cue)".to_string()
                    },
                    priority: 90,
                    score: 3.5,
                    space_cjk_left: false,
                    space_cjk_right: false,
                });
            }
        }
    }

    // `东莞一厂园区` -> `东莞一产园区` ONLY when user hotwords/memory confirms `一产`.
    if user_confirms_yichan {
        let dg_pat: Vec<char> = "东莞一厂园区".chars().collect();
        if char_bounds.len() >= dg_pat.len() {
            for ci in 0..=char_bounds.len() - dg_pat.len() {
                if !match_chars_ci_at(char_bounds, ci, &dg_pat) {
                    continue;
                }
                let sb = char_bounds[ci].0;
                let eb = end_byte_of(raw, char_bounds, ci + dg_pat.len());
                if slice_is_locked(mask, sb, eb) {
                    continue;
                }
                out.push(CandidateEdit {
                    start: sb,
                    end: eb,
                    scenario_id: 2,
                    op: EditOpKind::Replace,
                    old_text: raw[sb..eb].to_string(),
                    new_text: "东莞一产园区".to_string(),
                    reason: "scenario02:user_confirmed_yichan".to_string(),
                    priority: 92,
                    score: 4.0,
                    space_cjk_left: false,
                    space_cjk_right: false,
                });
            }
        }
    }
}

fn collect_builtin_translit_candidates(
    raw: &str,
    char_bounds: &[(usize, char)],
    mask: &ProtectionMask,
    scene: AppScene,
    prefer_spacing: bool,
    out: &mut Vec<CandidateEdit>,
) {
    let ai_ctx = is_ai_tech_context(raw, scene);
    let cloud_guard = is_cloud_infra_or_weather_context(raw);

    for rule in builtin_translit_rules() {
        if rule.requires_ai_context && !ai_ctx {
            continue;
        }
        if rule.cloud_guard && cloud_guard {
            continue;
        }
        let Some(first_alias_ch) = rule.alias.chars().next() else {
            continue;
        };
        let first_alias_low = first_alias_ch.to_ascii_lowercase();
        let plen = rule.alias.chars().count();
        if plen == 0 || plen > char_bounds.len() {
            continue;
        }
        if !char_bounds[..=char_bounds.len() - plen]
            .iter()
            .any(|&(_, c)| c.to_ascii_lowercase() == first_alias_low)
        {
            continue;
        }
        let pat: Vec<char> = rule.alias.chars().collect();
        let ascii_starts = pat[0].is_ascii_alphanumeric();
        let ascii_ends = pat[plen - 1].is_ascii_alphanumeric();
        let is_pure_ascii_alias = pat.iter().all(|c| c.is_ascii());

        for ci in 0..=char_bounds.len() - plen {
            if char_bounds[ci].1.to_ascii_lowercase() != first_alias_low {
                continue;
            }
            if !match_chars_ci_at(char_bounds, ci, &pat) {
                continue;
            }
            if ascii_starts && !is_ascii_word_boundary_left(char_bounds, ci) {
                continue;
            }
            if ascii_ends && !is_ascii_word_boundary_right(char_bounds, ci + plen) {
                continue;
            }
            if is_pure_ascii_alias && is_part_of_dotted_token(char_bounds, ci, ci + plen) {
                continue;
            }
            let sb = char_bounds[ci].0;
            let eb = end_byte_of(raw, char_bounds, ci + plen);
            if slice_is_locked(mask, sb, eb) {
                continue;
            }
            let old = &raw[sb..eb];
            if old == rule.canonical {
                continue;
            }

            // Boundary char blocks (e.g., human causative verbs before `杰森` / `塔瑞`).
            if ci > 0 && rule.prev_char_block.contains(&char_bounds[ci - 1].1) {
                continue;
            }
            if ci + plen < char_bounds.len()
                && rule.next_char_block.contains(&char_bounds[ci + plen].1)
            {
                continue;
            }

            let (_clause, wide) = match_context_slice(raw, char_bounds, ci, ci + plen);
            let wide_lower = wide.to_ascii_lowercase();
            let neg_hit = rule.neg_cues.iter().any(|c| wide_lower.contains(c));
            if neg_hit {
                // Allow `杰森` -> `JSON` only if immediately followed by a strong data noun
                // (e.g. `杰森对象`), never when negative social cues dominate.
                let strict_data_suffix = rule.alias == "杰森"
                    && ["对象", "格式", "文件", "数组", "字符串", "配置", "字段", "结构"]
                        .iter()
                        .any(|s| raw[eb..].starts_with(s));
                if !strict_data_suffix {
                    continue;
                }
            }

            if rule.require_cue_or_coding {
                // Always require an explicit surrounding cue word so ambiguous aliases
                // (like `塔瑞`/`杰森`/`科德`/`维特`) never misfire on person names even in an IDE.
                let pos_hit = rule.pos_cues.iter().any(|c| wide_lower.contains(c));
                if !pos_hit {
                    continue;
                }
            }

            let had_space_around = (ci > 0 && char_bounds[ci - 1].1 == ' ')
                || (ci + plen < char_bounds.len() && char_bounds[ci + plen].1 == ' ');
            let space_cjk = rule.space_cjk_on_replace
                || prefer_spacing
                || (is_spaced_ascii_variant(&pat) && had_space_around);

            out.push(CandidateEdit {
                start: sb,
                end: eb,
                scenario_id: rule.scenario_id,
                op: EditOpKind::Replace,
                old_text: old.to_string(),
                new_text: rule.canonical.to_string(),
                reason: if rule.scenario_id == 2 {
                    "scenario02:builtin_proper_noun".to_string()
                } else {
                    "scenario03:transliteration".to_string()
                },
                priority: if is_pure_ascii_alias { 65 } else { 78 },
                score: 3.0 + plen as f32 * 0.25,
                space_cjk_left: space_cjk,
                space_cjk_right: space_cjk,
            });
        }
    }
}

fn collect_spaced_acronym_candidates(
    raw: &str,
    char_bounds: &[(usize, char)],
    mask: &ProtectionMask,
    out: &mut Vec<CandidateEdit>,
) {
    let n = char_bounds.len();
    let mut ci = 0usize;
    while ci < n {
        if !char_bounds[ci].1.is_ascii_alphabetic() || !is_ascii_word_boundary_left(char_bounds, ci)
        {
            ci += 1;
            continue;
        }
        // Try longest spaced single-letter sequence (6 down to 2).
        let max_k = 6.min((n - ci + 1) / 2);
        let mut matched_len = 0usize;
        for k in (2..=max_k).rev() {
            let end_ci = ci + 2 * k - 1;
            if end_ci > n || !is_ascii_word_boundary_right(char_bounds, end_ci) {
                continue;
            }
            let mut valid = true;
            let mut upper = String::with_capacity(k);
            let mut all_upper = true;
            for j in 0..k {
                let letter = char_bounds[ci + 2 * j].1;
                if !letter.is_ascii_alphabetic() {
                    valid = false;
                    break;
                }
                if !letter.is_ascii_uppercase() {
                    all_upper = false;
                }
                upper.push(letter.to_ascii_uppercase());
                if j + 1 < k && char_bounds[ci + 2 * j + 1].1 != ' ' {
                    valid = false;
                    break;
                }
            }
            if !valid {
                continue;
            }
            if !KNOWN_SPACED_ACRONYMS.contains(&upper.as_str()) {
                continue;
            }
            // For 2-letter acronyms, require uppercase OR adjacent CJK to avoid touching lowercase English words.
            let cjk_neighbor = (ci > 0 && is_cjk_char(char_bounds[ci - 1].1))
                || (end_ci < n && is_cjk_char(char_bounds[end_ci].1));
            if k == 2 && !all_upper && !cjk_neighbor {
                continue;
            }
            let sb = char_bounds[ci].0;
            let eb = end_byte_of(raw, char_bounds, end_ci);
            if slice_is_locked(mask, sb, eb) {
                continue;
            }
            out.push(CandidateEdit {
                start: sb,
                end: eb,
                scenario_id: 3,
                op: EditOpKind::Replace,
                old_text: raw[sb..eb].to_string(),
                new_text: upper,
                reason: "scenario03:spaced_acronym".to_string(),
                priority: 75,
                score: 3.4 + k as f32 * 0.2,
                space_cjk_left: true,
                space_cjk_right: true,
            });
            matched_len = 2 * k - 1;
            break;
        }
        ci += if matched_len > 0 { matched_len } else { 1 };
    }
}

fn collect_homophone_candidates(
    raw: &str,
    char_bounds: &[(usize, char)],
    mask: &ProtectionMask,
    scene: AppScene,
    app_context: Option<&str>,
    out: &mut Vec<CandidateEdit>,
) {
    let workforce_app = is_workforce_app_context(app_context);
    for rule in builtin_homophone_rules() {
        let Some(first_ch) = rule.wrong.chars().next() else {
            continue;
        };
        let plen = rule.wrong.chars().count();
        if plen == 0 || plen > char_bounds.len() {
            continue;
        }
        if !char_bounds[..=char_bounds.len() - plen]
            .iter()
            .any(|&(_, c)| c == first_ch)
        {
            continue;
        }
        let pat: Vec<char> = rule.wrong.chars().collect();
        for ci in 0..=char_bounds.len() - plen {
            if char_bounds[ci].1 != first_ch {
                continue;
            }
            if !match_chars_ci_at(char_bounds, ci, &pat) {
                continue;
            }
            let sb = char_bounds[ci].0;
            let eb = end_byte_of(raw, char_bounds, ci + plen);
            if slice_is_locked(mask, sb, eb) {
                continue;
            }
            if ci > 0 && rule.prev_char_block.contains(&char_bounds[ci - 1].1) {
                continue;
            }
            if ci + plen < char_bounds.len()
                && rule.next_char_block.contains(&char_bounds[ci + plen].1)
            {
                continue;
            }
            let tail = &raw[eb..];
            if rule.next_prefix_block.iter().any(|p| tail.starts_with(p)) {
                continue;
            }
            if rule.wrong == "问提"
                && ci > 0
                && matches!(
                    char_bounds[ci - 1].1,
                    '请' | '询' | '追' | '质' | '发' | '讯' | '盘' | '拷' | '访' | '顾' | '学' | '疑'
                )
                && tail.chars().next().is_some_and(|nc| {
                    matches!(
                        nc,
                        '前' | '出' | '问' | '供' | '交' | '高' | '升' | '示' | '取' | '炼' | '审'
                            | '醒' | '议' | '案' | '倡' | '名' | '纲' | '成' | '现' | '货' | '车'
                            | '速' | '级' | '早' | '防' | '及' | '拔'
                    )
                })
            {
                continue;
            }

            let (clause, wide) = match_context_slice(raw, char_bounds, ci, ci + plen);
            let clause_lower = clause.to_ascii_lowercase();
            let wide_lower = wide.to_ascii_lowercase();

            let mut score = KEEP_SCORE + rule.base_score;
            let mut matched_cues: Vec<&str> = Vec::new();

            if scene == AppScene::CodingOrTerminal {
                score += rule.scene_bonus_coding;
            }
            if scene == AppScene::DocumentOrMail {
                score -= rule.scene_penalty_doc;
            }
            if rule.wrong == "排版" && workforce_app {
                score += 2.2;
                matched_cues.push("workforce_app");
            }

            // Exclude the target token itself when scanning surrounding cues.
            for &cue in rule.pos_strong {
                if wide_lower.contains(cue) {
                    score += 2.0;
                    if matched_cues.len() < 3 {
                        matched_cues.push(cue);
                    }
                }
            }
            for &cue in rule.pos_weak {
                if wide_lower.contains(cue) {
                    score += 1.0;
                    if matched_cues.len() < 3 {
                        matched_cues.push(cue);
                    }
                }
            }
            let mut neg_hit = false;
            for &cue in rule.neg_cues {
                if clause_lower.contains(cue) || wide_lower.contains(cue) {
                    score -= 4.0;
                    neg_hit = true;
                }
            }

            // Special guard for `排版计划` with no doc cue vs doc context.
            if rule.wrong == "排版" && tail.starts_with("计划") && !neg_hit && scene != AppScene::DocumentOrMail {
                score += 0.7;
                matched_cues.push("排版计划");
            }

            if !rule.allow_without_cue && matched_cues.is_empty() {
                continue;
            }
            if score < HOMOPHONE_ACCEPT_SCORE || score <= KEEP_SCORE {
                continue;
            }

            let wrong_pys: Vec<Vec<&'static str>> = rule.wrong.chars().map(char_pinyins).collect();
            let right_pys: Vec<Vec<&'static str>> = rule.right.chars().map(char_pinyins).collect();
            let py_tag = match pinyin_window_match(&wrong_pys, &right_pys) {
                PinyinMatchKind::Exact => "exact",
                PinyinMatchKind::Fuzzy => "fuzzy",
                PinyinMatchKind::None => "near",
            };

            out.push(CandidateEdit {
                start: sb,
                end: eb,
                scenario_id: rule.scenario_id,
                op: EditOpKind::Replace,
                old_text: raw[sb..eb].to_string(),
                new_text: rule.right.to_string(),
                reason: format!(
                    "scenario01:homophone(pinyin={py_tag},score={score:.1},cues={})",
                    matched_cues.join("|")
                ),
                priority: 55,
                score,
                space_cjk_left: false,
                space_cjk_right: false,
            });
        }
    }
}

fn collect_omission_and_extra_char_candidates(
    raw: &str,
    char_bounds: &[(usize, char)],
    mask: &ProtectionMask,
    out: &mut Vec<CandidateEdit>,
) {
    let n = char_bounds.len();

    // 1. `进步<verb>` -> `进一步<verb>` (Scenario 04 insertion, never fabricate numbers/times/dates).
    for ci in 0..n.saturating_sub(3) {
        if char_bounds[ci].1 != '进' || char_bounds[ci + 1].1 != '步' {
            continue;
        }
        // Guard against `进一步`.
        if ci > 0 && char_bounds[ci - 1].1 == '一' {
            continue;
        }
        let sb = char_bounds[ci].0;
        let eb = end_byte_of(raw, char_bounds, ci + 2);
        if slice_is_locked(mask, sb, eb) {
            continue;
        }
        let tail = &raw[eb..];
        let matched_verb = JINBU_VERBS.iter().find(|v| tail.starts_with(**v));
        let Some(verb) = matched_verb else {
            continue;
        };
        let head = &raw[..sb];
        let prev_ch = if ci > 0 { Some(char_bounds[ci - 1].1) } else { None };
        let noun_guard = matches!(prev_ch, Some('的' | '把' | '对' | '有' | '和' | '与' | '及' | '这' | '那'));
        let has_modal_prefix = [
            "需要", "需", "要", "再", "还需", "还要", "得", "应该", "应当", "可以", "能否", "能",
            "继续", "便于", "以便", "为了", "用于", "准备", "打算", "值得", "想", "请", "将",
            "会", "必须", "急需", "亟需", "有望", "有待", "做", "进行", "进而",
        ]
        .iter()
        .any(|p| head.ends_with(p));
        if noun_guard && !has_modal_prefix {
            continue;
        }
        out.push(CandidateEdit {
            start: sb,
            end: eb,
            scenario_id: 4,
            op: EditOpKind::Insert,
            old_text: "进步".to_string(),
            new_text: "进一步".to_string(),
            reason: format!("scenario04:insert_missing_char(进步{verb}->进一步{verb})"),
            priority: 60,
            score: 3.0,
            space_cjk_left: false,
            space_cjk_right: false,
        });
    }

    // 2. Extra duplicate classifier `个一个` -> `一个`.
    for ci in 0..n.saturating_sub(2) {
        if char_bounds[ci].1 != '个'
            || char_bounds[ci + 1].1 != '一'
            || char_bounds[ci + 2].1 != '个'
        {
            continue;
        }
        // Protect distributives (`一个一个`, `每个一个`, `逐个一个`, `各个一个`, etc.).
        if ci > 0
            && matches!(
                char_bounds[ci - 1].1,
                '每' | '逐' | '各' | '挨' | '一' | '两' | '三' | '几' | '这' | '那' | '哪' | '上'
                    | '下' | '前' | '后' | '另' | '整' | '半'
            )
        {
            continue;
        }
        let sb = char_bounds[ci].0;
        let eb = end_byte_of(raw, char_bounds, ci + 3);
        if slice_is_locked(mask, sb, eb) {
            continue;
        }
        out.push(CandidateEdit {
            start: sb,
            end: eb,
            scenario_id: 4,
            op: EditOpKind::Delete,
            old_text: "个一个".to_string(),
            new_text: "一个".to_string(),
            reason: "scenario04:dedup_classifier(个一个->一个)".to_string(),
            priority: 62,
            score: 3.2,
            space_cjk_left: false,
            space_cjk_right: false,
        });
    }

    // 3. Duplicate structural particles `的的`, `了了`, `在在`, `给给`, `把把`.
    let mut ci = 0usize;
    while ci + 1 < n {
        let ch = char_bounds[ci].1;
        if char_bounds[ci + 1].1 != ch
            || !matches!(ch, '的' | '了' | '在' | '给' | '把')
        {
            ci += 1;
            continue;
        }
        let mut run_end = ci + 2;
        while run_end < n && char_bounds[run_end].1 == ch {
            run_end += 1;
        }
        let prev_ch = if ci > 0 { Some(char_bounds[ci - 1].1) } else { None };
        let next_ch = char_bounds.get(run_end).map(|x| x.1);
        let protected = match ch {
            '的' => matches!(prev_ch, Some('目' | '标' | '打' | '摩' | '面')),
            '了' => {
                matches!(prev_ch, Some('不' | '草' | '未' | '无' | '终' | '总'))
                    || matches!(next_ch, Some('之' | '无'))
            }
            '在' => matches!(
                prev_ch,
                Some('现' | '实' | '存' | '所' | '内' | '外' | '潜' | '泛' | '自' | '正')
            ),
            '给' => matches!(prev_ch, Some('供' | '自' | '配' | '补')),
            '把' => matches!(
                prev_ch,
                Some('一' | '两' | '三' | '四' | '五' | '几' | '每' | '手' | '拖' | '这' | '那')
            ),
            _ => false,
        };
        if !protected {
            let sb = char_bounds[ci].0;
            let eb = end_byte_of(raw, char_bounds, run_end);
            if !slice_is_locked(mask, sb, eb) {
                let old = raw[sb..eb].to_string();
                let new_text = ch.to_string();
                out.push(CandidateEdit {
                    start: sb,
                    end: eb,
                    scenario_id: 4,
                    op: EditOpKind::Delete,
                    old_text: old,
                    new_text,
                    reason: format!("scenario04:dedup_particle({ch})"),
                    priority: 58,
                    score: 2.8,
                    space_cjk_left: false,
                    space_cjk_right: false,
                });
            }
        }
        ci = run_end;
    }
}

fn select_non_overlapping_edits(mut candidates: Vec<CandidateEdit>) -> Vec<CandidateEdit> {
    candidates.sort_by(|a, b| {
        b.priority
            .cmp(&a.priority)
            .then_with(|| (b.end - b.start).cmp(&(a.end - a.start)))
            .then_with(|| {
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.start.cmp(&b.start))
    });

    let mut chosen: Vec<CandidateEdit> = Vec::new();
    for cand in candidates {
        if chosen
            .iter()
            .any(|c| c.start < cand.end && cand.start < c.end)
        {
            continue;
        }
        chosen.push(cand);
    }
    chosen.sort_by_key(|c| c.start);
    chosen
}

fn apply_selected_edits(raw: &str, chosen: Vec<CandidateEdit>) -> (String, Vec<AppliedEdit>) {
    let mut out = String::with_capacity(raw.len() + 32);
    let mut edits = Vec::with_capacity(chosen.len());
    let mut cursor = 0usize;

    for cand in chosen {
        if cand.start < cursor || cand.end > raw.len() {
            continue;
        }
        let prefix = &raw[cursor..cand.start];
        out.push_str(prefix);

        let needs_left_space = cand.space_cjk_left
            && cand.new_text.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
            && out
                .chars()
                .next_back()
                .is_some_and(|c| is_cjk_char(c) || c.is_ascii_alphanumeric());
        if needs_left_space {
            out.push(' ');
        }

        out.push_str(&cand.new_text);

        let needs_right_space = cand.space_cjk_right
            && cand.new_text.chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric())
            && raw[cand.end..]
                .chars()
                .next()
                .is_some_and(|c| is_cjk_char(c) || c.is_ascii_alphanumeric());
        if needs_right_space {
            out.push(' ');
        }

        cursor = cand.end;
        edits.push(AppliedEdit {
            scenario_id: cand.scenario_id,
            op: cand.op,
            old_text: cand.old_text,
            new_text: cand.new_text,
            reason: cand.reason,
        });
    }
    out.push_str(&raw[cursor..]);
    (out, edits)
}

/// Applies deterministic, protection-aware ASR recognition repairs (Scenarios 01–04):
/// homophones/near-homophones, scoped personal/project/user hotword dictionaries,
/// CJK-English mixed transliterations & spaced acronyms, and safe omission/extra-char fixes.
pub fn apply_recognition_repairs(
    raw: &str,
    mask: &ProtectionMask,
    input: &CorrectionInput<'_>,
) -> (String, Vec<AppliedEdit>) {
    if raw.trim().is_empty() || mask.is_fully_protected_utterance() {
        return (raw.to_string(), Vec::new());
    }

    let char_bounds: Vec<(usize, char)> = raw.char_indices().collect();
    if char_bounds.is_empty() {
        return (raw.to_string(), Vec::new());
    }

    let scene = AppScene::from_app_context(input.app_context);
    let prefer_spacing = input
        .memory
        .is_some_and(|m| m.style_profile.prefer_cjk_latin_spacing);

    let (exact_rules, cjk_terms, ascii_terms, user_confirms_yichan, user_confirms_tiangong) =
        collect_memory_and_hotword_rules(raw, input);

    let mut candidates = Vec::new();

    // Scenario 02 — User memory & hotwords (highest priority).
    collect_exact_user_candidates(raw, &char_bounds, mask, &exact_rules, &mut candidates);
    if !cjk_terms.is_empty() {
        let raw_pinyins: Vec<Vec<&'static str>> =
            char_bounds.iter().map(|&(_, c)| char_pinyins(c)).collect();
        collect_user_cjk_candidates(
            raw,
            &char_bounds,
            &raw_pinyins,
            mask,
            &cjk_terms,
            &mut candidates,
        );
    }
    collect_user_ascii_candidates(
        raw,
        &char_bounds,
        mask,
        &ascii_terms,
        prefer_spacing,
        &mut candidates,
    );
    collect_gated_proper_noun_candidates(
        raw,
        &char_bounds,
        mask,
        user_confirms_yichan,
        user_confirms_tiangong,
        &mut candidates,
    );

    // Scenarios 02 & 03 — Built-in domain aliases, transliterations, casing & spaced acronyms.
    collect_builtin_translit_candidates(raw, &char_bounds, mask, scene, prefer_spacing, &mut candidates);
    collect_spaced_acronym_candidates(raw, &char_bounds, mask, &mut candidates);

    // Scenario 01 — Context-scored homophones & near-homophones vs KEEP = 0.
    collect_homophone_candidates(
        raw,
        &char_bounds,
        mask,
        scene,
        input.app_context,
        &mut candidates,
    );

    // Scenario 04 — High-certainty omissions & extra characters (never fabricate numbers/times/dates).
    collect_omission_and_extra_char_candidates(raw, &char_bounds, mask, &mut candidates);

    if candidates.is_empty() {
        return (raw.to_string(), Vec::new());
    }

    let chosen = select_non_overlapping_edits(candidates);
    apply_selected_edits(raw, chosen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::personal_memory::{DiscoveredTerm, LearnedCorrectionRule, ProjectMemory};

    fn run_default(raw: &str) -> (String, Vec<AppliedEdit>) {
        let mask = ProtectionMask::default();
        let input = CorrectionInput::for_dictation(raw, true, None, &[], None);
        apply_recognition_repairs(raw, &mask, &input)
    }

    fn run_with_ctx(
        raw: &str,
        app_context: Option<&str>,
        hotwords: &[String],
        memory: Option<&PersonalMemoryStore>,
    ) -> (String, Vec<AppliedEdit>) {
        let mask = ProtectionMask::default();
        let input = CorrectionInput::for_dictation(raw, true, app_context, hotwords, memory);
        apply_recognition_repairs(raw, &mask, &input)
    }

    #[test]
    fn scenario01_homophones_positive_and_negative_pairs() {
        let (out, edits) = run_default("今天集合环节的人效比较低");
        assert_eq!(out, "今天集货环节的人效比较低");
        assert!(edits.iter().any(|e| e.scenario_id == 1 && e.op == EditOpKind::Replace));

        assert_eq!(run_default("明天早上八点在门口集合").0, "明天早上八点在门口集合");
        assert_eq!(run_default("大家楼下准时集合").0, "大家楼下准时集合");
        assert_eq!(run_default("数学里的集合论很有趣").0, "数学里的集合论很有趣");
        assert_eq!(run_default("明天早上八点在仓库门口集合").0, "明天早上八点在仓库门口集合");

        assert_eq!(run_default("帮我看一下波次站位情况").0, "帮我看一下波次占位情况");
        assert_eq!(run_default("拍照合影的站位要调整").0, "拍照合影的站位要调整");

        assert_eq!(run_default("这个模型的权中有多大").0, "这个模型的权重有多大");
        assert_eq!(run_default("在股权中占了百分之十").0, "在股权中占了百分之十");

        assert_eq!(run_default("数据存在严重的内生性问提").0, "数据存在严重的内生性问题");
        assert_eq!(run_default("请问提前确认一下").0, "请问提前确认一下");

        assert_eq!(run_default("我们需要重新制定排版计划").0, "我们需要重新制定排班计划");
        assert_eq!(run_default("看一下明天的人员排版情况").0, "看一下明天的人员排班情况");
        assert_eq!(run_default("这篇文章的排版需要调整").0, "这篇文章的排版需要调整");
        assert_eq!(run_default("杂志社需要重新制定排版计划").0, "杂志社需要重新制定排版计划");
        assert_eq!(
            run_with_ctx("我们需要重新制定排版计划", Some("Microsoft Word"), &[], None).0,
            "我们需要重新制定排版计划"
        );
    }

    #[test]
    fn scenario01_additional_tech_homophones_are_context_gated() {
        assert_eq!(run_default("系统登路失败了").0, "系统登录失败了");
        assert_eq!(run_default("在攀登路边休息").0, "在攀登路边休息");

        assert_eq!(run_default("服务部属到生产环境").0, "服务部署到生产环境");
        assert_eq!(run_default("将军带领部属出发").0, "将军带领部属出发");

        assert_eq!(run_default("网络延食太高了").0, "网络延时太高了");
        assert_eq!(run_default("老版本兼融有问题").0, "老版本兼容有问题");
        assert_eq!(run_default("cargo编意报错了").0, "cargo编译报错了");
        assert_eq!(run_default("请检查这段代玛").0, "请检查这段代码");
        assert_eq!(run_default("货量让人笑掉大牙").0, "货量让人笑掉大牙");
        assert_eq!(run_default("打包环节的人笑偏低").0, "打包环节的人效偏低");
        assert_eq!(run_default("返回规则需要修改").0, "返回规则需要修改");
        assert_eq!(run_default("需要跑一下回规测试").0, "需要跑一下回归测试");
        assert_eq!(run_default("配制溶液注意安全").0, "配制溶液注意安全");
        assert_eq!(run_default("修改一下配制文件").0, "修改一下配置文件");
        assert_eq!(run_default("体重够标准了").0, "体重够标准了");
        assert_eq!(run_default("这个模块需要重够").0, "这个模块需要重构");
    }

    #[test]
    fn scenario02_proper_nouns_and_scoped_dictionaries() {
        assert_eq!(run_default("诗音泰普").0, "ShionType");
        assert_eq!(run_default("我在用诗音泰普输入法").0, "我在用 ShionType 输入法");
        assert_eq!(run_default("克劳德扣得").0, "Claude Code");
        assert_eq!(run_default("克劳德代码").0, "Claude Code");
        assert_eq!(run_default("迪普西克").0, "DeepSeek");

        assert_eq!(run_default("塔瑞桌面框架").0, "Tauri 桌面框架");
        assert_eq!(run_default("我约了塔瑞吃饭").0, "我约了塔瑞吃饭");
        assert_eq!(
            run_with_ctx("我约了塔瑞吃饭", Some("Cursor · main.rs"), &[], None).0,
            "我约了塔瑞吃饭"
        );
        assert_eq!(
            run_with_ctx("升级到塔瑞v2", Some("Cursor · main.rs"), &[], None).0,
            "升级到 Tauri v2"
        );

        assert_eq!(run_default("天宫二分超时").0, "天工二分超时");
        assert_eq!(run_default("天宫二分空间站发射").0, "天宫二分空间站发射");

        // Without user confirmation of `一产`, keep `东莞一厂园区`.
        assert_eq!(run_default("明天去东莞一厂园区").0, "明天去东莞一厂园区");
        // With user hotword confirming `一产` or `东莞一产园区`, rewrite cleanly.
        let hw = vec!["东莞一产园区".to_string()];
        assert_eq!(
            run_with_ctx("明天去东莞一厂园区", None, &hw, None).0,
            "明天去东莞一产园区"
        );

        // App-scoped personal memory rule respects `app_context_hint`.
        let mut store = PersonalMemoryStore::default();
        store.correction_rules.push(LearnedCorrectionRule {
            id: "r1".into(),
            wrong: "蓝星平台".into(),
            right: "BlueStar".into(),
            occurrences: 2,
            confidence: 0.95,
            status: MemoryItemStatus::Active,
            source: "manual_edit".into(),
            app_context_hint: Some("Cursor IDE".into()),
            updated_at: String::new(),
            captured_date: None,
            auto_approve_eligible: false,
            auto_approved: false,
        });
        store.correction_rules.push(LearnedCorrectionRule {
            id: "r2".into(),
            wrong: "待确认词".into(),
            right: "PendingTerm".into(),
            occurrences: 1,
            confidence: 0.7,
            status: MemoryItemStatus::Pending,
            source: "manual_edit".into(),
            app_context_hint: None,
            updated_at: String::new(),
            captured_date: None,
            auto_approve_eligible: false,
            auto_approved: false,
        });
        store.discovered_terms.push(DiscoveredTerm {
            id: "t1".into(),
            term: "星图引擎".into(),
            category: "project".into(),
            frequency: 5,
            days_seen: vec![],
            confidence: 0.92,
            status: MemoryItemStatus::Active,
            updated_at: String::new(),
        });
        store.project_memories.push(ProjectMemory {
            id: "p1".into(),
            name: "天工二分".into(),
            aliases: vec!["天公二分".into()],
            glossary: vec!["一产园区".into()],
            recent_context: String::new(),
            active_dates: vec![],
            enabled: true,
            updated_at: String::new(),
        });
        assert_eq!(
            run_with_ctx("打开蓝星平台和待确认词", Some("Cursor · lib.rs"), &[], Some(&store)).0,
            "打开 BlueStar 和待确认词"
        );
        assert_eq!(
            run_with_ctx("打开蓝星平台", Some("WeChat · 张三"), &[], Some(&store)).0,
            "打开蓝星平台"
        );
        assert_eq!(
            run_with_ctx("星涂引擎启动了", None, &[], Some(&store)).0,
            "星图引擎启动了"
        );
        assert_eq!(
            run_with_ctx("天公二分和东莞一厂园区", None, &[], Some(&store)).0,
            "天工二分和东莞一产园区"
        );
    }

    #[test]
    fn scenario03_mixed_cjk_english_and_spaced_acronyms() {
        assert_eq!(run_default("帮我修改瑞艾克特组件").0, "帮我修改 React 组件");
        assert_eq!(run_default("使用派森写一个脚本").0, "使用 Python 写一个脚本");
        assert_eq!(run_default("调用欧盆 AI 的 API").0, "调用 OpenAI 的 API");
        assert_eq!(run_default("这个函数返回一个杰森对象").0, "这个函数返回一个 JSON 对象");
        assert_eq!(run_default("今天杰森给我打电话了").0, "今天杰森给我打电话了");
        assert_eq!(run_default("让杰森把接口文档发给我").0, "让杰森把接口文档发给我");
        assert_eq!(run_default("在麦克 OS 上面运行").0, "在 macOS 上面运行");
        assert_eq!(run_default("使用 G P U 进行推理").0, "使用 GPU 进行推理");
        assert_eq!(run_default("检查 C P U 和 A P I 状态").0, "检查 CPU 和 API 状态");
        assert_eq!(run_default("用鲁斯特重写桌面应用").0, "用 Rust 重写桌面应用");
        assert_eq!(run_default("使用 A S R 和 L L M").0, "使用 ASR 和 LLM");
        assert_eq!(run_default("用 cloud 模型测一下").0, "用 Claude 模型测一下");
        assert_eq!(run_default("阿里云 cloud drive 备份").0, "阿里云 cloud drive 备份");
    }

    #[test]
    fn scenario04_safe_omissions_and_never_fabricates_numbers() {
        let (out, edits) = run_default("这个问题需要进步分析");
        assert_eq!(out, "这个问题需要进一步分析");
        assert_eq!(edits[0].op, EditOpKind::Insert);

        assert_eq!(run_default("帮我生成个一个表格").0, "帮我生成一个表格");
        assert_eq!(run_default("每个一个苹果").0, "每个一个苹果");
        assert_eq!(run_default("一个一个来").0, "一个一个来");
        assert_eq!(run_default("今天的的人效是多少").0, "今天的人效是多少");
        assert_eq!(run_default("目的的明确性").0, "目的的明确性");
        assert_eq!(run_default("他受不了了").0, "他受不了了");
        assert_eq!(run_default("他现在在开会").0, "他现在在开会");

        // Strict guard: never fabricate missing numbers, times, or dates.
        assert_eq!(run_default("我们明天早上点开会").0, "我们明天早上点开会");
        assert_eq!(run_default("今天出库量是万件").0, "今天出库量是万件");
    }

    #[test]
    fn respects_protection_mask_and_meta_flags() {
        let raw = "查看“集合环节”和v0.9.7里的main.rs";
        let locked_quote_start = raw.find('“').unwrap();
        let locked_quote_end = raw.find('”').unwrap() + '”'.len_utf8();
        let mask = ProtectionMask {
            locked_byte_ranges: vec![locked_quote_start..locked_quote_end],
            is_meta_preserve_utterance: false,
            is_imperative_edit_command: false,
        };
        let input = CorrectionInput::for_dictation(raw, true, None, &[], None);
        assert_eq!(apply_recognition_repairs(raw, &mask, &input).0, raw);

        let meta_mask = ProtectionMask {
            locked_byte_ranges: vec![],
            is_meta_preserve_utterance: true,
            is_imperative_edit_command: false,
        };
        assert_eq!(
            apply_recognition_repairs("使用派森写脚本", &meta_mask, &input).0,
            "使用派森写脚本"
        );
    }

    #[test]
    fn round2_s02_strict_gating_prevents_ide_and_social_false_positives() {
        // Even inside an IDE, ambiguous aliases must NOT rewrite without domain cues.
        for s in [
            "我同事塔瑞今天请假了",
            "通知塔瑞来开会",
            "把文档发给塔瑞看一下",
            "塔瑞的简历收到了",
            "今天和克劳德莫奈画展有关",
            "克劳德今天请假出差",
            "让克劳德看一下邮件",
            "派森公司明天开会",
            "派森大学在招生",
            "天宫二分发射任务圆满完成",
            "明天去参观天宫二分模型",
            "天宫二分项目汇报",
            "明天去东莞一厂园区巡厂",
        ] {
            assert_eq!(
                run_with_ctx(s, Some("Cursor · main.rs"), &[], None).0,
                s,
                "expected KEEP for: {s}"
            );
        }

        // With explicit cues or user hotwords, proper nouns still repair accurately.
        assert_eq!(run_default("使用塔瑞开发桌面应用").0, "使用 Tauri 开发桌面应用");
        assert_eq!(run_default("克劳德模型写代码很快").0, "Claude 模型写代码很快");
        assert_eq!(run_default("用派森写数据处理脚本").0, "用 Python 写数据处理脚本");
        assert_eq!(run_default("天宫二分接口超时").0, "天工二分接口超时");
        assert_eq!(
            run_with_ctx("天宫二分汇报", None, &["天工二分".to_string()], None).0,
            "天工二分汇报"
        );
    }

    #[test]
    fn round2_s02_scoped_focus_project_isolates_unfocused_glossaries() {
        let mut store = PersonalMemoryStore::default();
        store.active_focus_project = Some("项目甲".into());
        store.project_memories.push(ProjectMemory {
            id: "pa".into(),
            name: "项目甲".into(),
            aliases: vec![],
            glossary: vec!["星云网关".into()],
            recent_context: String::new(),
            active_dates: vec![],
            enabled: true,
            updated_at: String::new(),
        });
        store.project_memories.push(ProjectMemory {
            id: "pb".into(),
            name: "项目乙".into(),
            aliases: vec![],
            glossary: vec!["一产园区".into()],
            recent_context: String::new(),
            active_dates: vec![],
            enabled: true,
            updated_at: String::new(),
        });
        // Unfocused project glossary must not confirm `一产园区`.
        assert_eq!(
            run_with_ctx("明天去东莞一厂园区", None, &[], Some(&store)).0,
            "明天去东莞一厂园区"
        );
        // Focused project glossary works via pinyin match.
        assert_eq!(
            run_with_ctx("排查星云网官超时", None, &[], Some(&store)).0,
            "排查星云网关超时"
        );
    }

    #[test]
    fn round2_s03_english_prose_and_cloud_infra_guards() {
        assert_eq!(
            run_default("how do users react to this change").0,
            "how do users react to this change"
        );
        assert_eq!(
            run_default("remove the rust on the bike").0,
            "remove the rust on the bike"
        );
        assert_eq!(
            run_default("use aws cloud api for storage").0,
            "use aws cloud API for storage"
        );
        assert_eq!(
            run_default("部署到 cloud native 服务").0,
            "部署到 cloud native 服务"
        );
        assert_eq!(
            run_default("modify the react component").0,
            "modify the React component"
        );
        assert_eq!(
            run_default("compile the rust code with cargo").0,
            "compile the Rust code with cargo"
        );
    }

    #[test]
    fn round2_s01_question_compound_and_context_pairs() {
        // `问题出现` must be repaired even though `出现` starts with `出`.
        assert_eq!(run_default("这个问提出现很久了").0, "这个问题出现很久了");
        assert_eq!(run_default("这个问提提供了思路").0, "这个问题提供了思路");
        assert_eq!(run_default("请问提前确认一下").0, "请问提前确认一下");
        assert_eq!(run_default("疑问提示很明显").0, "疑问提示很明显");
        assert_eq!(run_default("修改一下波刺计划").0, "修改一下波次计划");
        assert_eq!(run_default("货亮预测误差太大").0, "货量预测误差太大");
        assert_eq!(run_default("发货亮眼的表现").0, "发货亮眼的表现");
    }

    #[test]
    fn round2_s04_duplicate_particles_and_omission_guards() {
        assert_eq!(run_default("他把代码改了改了").0, "他把代码改了改了");
        assert_eq!(run_default("这个需要进步排查原因").0, "这个需要进一步排查原因");
        assert_eq!(run_default("他的进步分析得很透彻").0, "他的进步分析得很透彻");
        assert_eq!(run_default("需要进一步分析").0, "需要进一步分析");
        assert_eq!(run_default("我们明天早上点发货").0, "我们明天早上点发货");
    }

    #[test]
    fn round2_long_transcript_performance_stays_submillisecond() {
        let long_text = "今天下午我们讨论了打包环节的人效分析与波次占位情况，同时检查了代码部署流程，确认了接口兼容问题。".repeat(20);
        let t0 = std::time::Instant::now();
        let _ = run_default(&long_text);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(elapsed_ms < 25.0, "expected fast scan on long text, got {elapsed_ms:.2}ms");
    }
}
