use std::ops::Range;

use crate::correction::protection::{
    build_protection_mask, format_canonical_num, is_zh_num_char, parse_numeric_str,
};
use crate::correction::types::{AppliedEdit, CorrectionInput, EditOpKind, ProtectionMask};

/// Output of the stateless speech self-repair & streaming revision engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfRepairOutput {
    pub text: String,
    pub edits: Vec<AppliedEdit>,
    pub deferred: bool,
    pub needs_llm_escalation: bool,
    pub has_repair_cue: bool,
}

/// Structured repair span exported for `fact_guard.rs` slot-level revocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredRepair {
    pub marker: String,
    pub old_text: String,
    pub new_text: String,
    pub old_span: Range<usize>,
    pub new_span: Range<usize>,
    pub unit_or_family: String,
    pub anchor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SlotFamily {
    Day,
    Weekday,
    CalendarDate,
    Period(&'static str),
    Holiday,
    Time,
    Quantity(String),
    Decimal,
    Location,
    Person,
    Tool,
}

impl SlotFamily {
    fn label(&self) -> String {
        match self {
            Self::Day => "日期".to_string(),
            Self::Weekday => "星期".to_string(),
            Self::CalendarDate => "月日".to_string(),
            Self::Period(p) => format!("周期:{p}"),
            Self::Holiday => "节日".to_string(),
            Self::Time => "时间".to_string(),
            Self::Quantity(u) => format!("数量:{u}"),
            Self::Decimal => "小数".to_string(),
            Self::Location => "地点".to_string(),
            Self::Person => "人名".to_string(),
            Self::Tool => "工具".to_string(),
        }
    }

    fn compatible_with(&self, other: &Self, allow_day_week_cross: bool) -> bool {
        if self == other {
            return true;
        }
        allow_day_week_cross
            && matches!(
                (self, other),
                (Self::Day, Self::Weekday) | (Self::Weekday, Self::Day)
            )
    }
}

#[derive(Debug, Clone)]
struct SlotToken {
    family: SlotFamily,
    full_span: Range<usize>,
    core_span: Range<usize>,
    has_meridiem: bool,
    is_decimal: bool,
    is_ordinal: bool,
    text: String,
    core_text: String,
    anchor: Option<String>,
}

#[derive(Debug, Clone)]
struct CueHit {
    full_span: Range<usize>,
    core_cue: String,
    is_chained_only: bool,
    has_preceding_sep: bool,
    has_leading_filler: bool,
    bridge_end: usize,
    bridge_verb: Option<String>,
}

const DAYS: &[&str] = &["大后天", "后天", "明天", "今天", "昨天", "前天"];
const WEEKDAY_PREFIXES: &[&str] = &["下下", "上上", "下", "上", "这", "本"];
const WEEKDAYS: &[&str] = &[
    "星期一", "星期二", "星期三", "星期四", "星期五", "星期六", "星期日", "星期天", "礼拜一",
    "礼拜二", "礼拜三", "礼拜四", "礼拜五", "礼拜六", "礼拜日", "礼拜天", "周一", "周二", "周三",
    "周四", "周五", "周六", "周日", "周天",
];
const WEEK_PERIODS: &[&str] = &["下下周", "上上周", "下周", "本周", "这周", "上周"];
const MONTH_PERIODS: &[&str] = &["下个月", "这个月", "上个月", "下月", "本月", "上月"];
const YEAR_PERIODS: &[&str] = &["大后年", "后年", "明年", "今年", "去年", "前年"];
const HOLIDAYS: &[&str] = &[
    "圣诞节", "元旦节", "元旦", "国庆节", "中秋节", "端午节", "春节", "清明节", "劳动节",
    "元宵节", "重阳节", "七夕节", "除夕", "七夕",
];
const MERIDIEMS: &[&str] = &[
    "明天早上", "今天早上", "后天早上", "明早", "今早", "昨晚", "明晚", "今晚", "早上", "早晨",
    "上午", "中午", "下午", "晚上", "傍晚", "凌晨", "夜里",
];
const UNITS: &[&str] = &[
    "平方公里", "个工位", "平方米", "个人", "小时", "分钟", "毫秒", "公里", "千米", "厘米",
    "毫米", "公斤", "毫升", "平米", "人次", "万元", "亿元", "块钱", "GB", "MB", "TB", "KB",
    "ms", "kg", "km", "cm", "mm", "ml", "㎡", "m²", "人", "箱", "件", "台", "套", "口", "场",
    "个", "条", "张", "份", "单", "元", "块", "万", "千", "亿", "米", "克", "吨", "升", "秒",
    "天", "批", "组", "班", "页", "行", "列", "项", "款", "笔", "家", "名", "位", "辆", "架",
    "艘", "本", "支", "瓶", "袋", "盒", "包", "桶", "罐", "棵", "只", "头", "匹", "间", "栋",
    "层", "户", "度", "斤", "亩", "坪", "平", "倍", "年", "月", "周", "g", "L", "%", "％",
];
const TIME_OF_DAY_ANCHORS: &[&str] = &[
    "明早", "今早", "昨晚", "明晚", "今晚", "早上", "早晨", "上午", "中午", "下午", "晚上",
    "傍晚", "凌晨", "夜里",
];
const ANCHORS: &[&str] = &[
    "大夜班", "白班", "夜班", "早班", "晚班", "中班", "上半场", "下半场", "第一批", "第二批",
    "第三批", "第一轮", "第二轮", "第三轮", "一车间", "二车间", "三车间", "一号仓", "二号仓",
    "三号仓", "研发组", "测试组", "产品组", "运营组", "标准版", "专业版", "基础版", "旗舰版",
    "明早", "今早", "昨晚", "明晚", "今晚", "早上", "早晨", "上午", "中午", "下午", "晚上",
    "傍晚", "凌晨", "夜里", "东莞", "广州", "深圳", "北京", "上海", "杭州", "成都", "重庆",
    "武汉", "西安", "苏州", "南京", "天津", "厦门", "青岛", "长沙", "郑州", "宁波", "无锡",
    "佛山", "合肥", "福州", "济南", "珠海", "惠州", "中山", "一厂", "二厂", "三厂", "一仓",
    "二仓", "三仓", "主仓", "分仓", "总仓", "冷链", "常温", "干线", "支线", "直发", "中转",
    "华东", "华南", "华北", "华中", "西南", "西北", "东北", "国内", "海外", "A区", "B区",
    "C区", "D区", "东区", "西区", "南区", "北区", "A组", "B组", "C组", "D组", "一组", "二组",
    "三组", "A店", "B店", "C店", "一线", "二线", "三线", "四线", "一楼", "二楼", "三楼",
    "四楼", "一期", "二期", "三期", "一档", "二档", "三档", "高配", "低配", "初稿", "终稿",
    "大件", "小件", "标品", "非标", "总部", "分部", "分店", "总店", "门店", "仓库", "线上",
    "线下", "微信", "飞书", "钉钉", "邮件", "短信", "电话", "网页", "上月", "本月", "下月",
    "上半年", "下半年",
];
const CITIES: &[&str] = &[
    "哈尔滨", "石家庄", "乌鲁木齐", "呼和浩特", "新加坡", "东莞", "广州", "深圳", "北京", "上海",
    "杭州", "成都", "重庆", "武汉", "西安", "苏州", "南京", "天津", "厦门", "青岛", "长沙",
    "郑州", "宁波", "无锡", "佛山", "合肥", "福州", "济南", "大连", "沈阳", "昆明", "南宁",
    "贵阳", "南昌", "太原", "长春", "兰州", "海口", "三亚", "香港", "澳门", "台北", "珠海",
    "惠州", "中山", "嘉兴", "常州", "徐州", "温州", "泉州", "烟台", "东京", "首尔", "伦敦",
    "纽约", "巴黎", "柏林", "悉尼",
];
const LOCATION_VERBS: &[&str] = &[
    "目的地是", "出发地是", "地点在", "地点是", "地址是", "飞往", "发往", "送到", "寄到",
    "发到", "去", "在", "从", "到",
];
const ANCHOR_CONNECTORS: &[&str] = &[
    "应该是", "应当是", "调整为", "调整成", "改为", "改成", "换成", "安排", "准备", "需要",
    "增加", "调到", "还是", "排", "设", "定", "给", "备", "发", "收", "留", "派", "到", "是",
    "为", "的",
];
const REPAIR_NEGATION_TAILS: &[&str] = &[
    "也不行", "还是不行", "都不行", "不行", "也不对", "不合适", "也不合适", "不可以", "也不可以",
    "没用", "太晚了", "太晚", "太早了", "太早",
];
const EVALUATIVE_NOUNS_BEFORE_BUDUI: &[&str] = &[
    "数据", "这个数", "那个数", "数字", "数量", "结果", "答案", "地址", "时间", "日期", "格式",
    "写法", "说法", "方向", "公式", "逻辑", "名字", "名称", "编号", "价格", "金额", "人名",
    "位置", "路径", "代码", "参数", "条件", "状态", "信息", "内容", "版本", "记录", "选项",
    "这个", "那个", "这里", "那里",
];
const CONDITIONAL_CUES: &[&str] = &["如果", "假如", "要是", "倘若", "若", "一旦", "只要"];
const PERSON_VERBS: &[&str] = &[
    "打电话给", "发消息给", "发邮件给", "汇报给", "抄送给", "同步给", "负责人是", "联系人是",
    "收件人是", "主讲人是", "对接人是", "审批人是", "经理是", "主管是", "组长是", "问一下",
    "问下", "叫上", "转告", "提醒", "告诉", "对接", "发给", "寄给", "转给", "交给", "抄送",
    "联系", "通知", "我叫", "叫", "找", "给",
];
const TOOL_VERBS: &[&str] = &["使用", "改用", "换成", "用"];
const KNOWN_TOOLS: &[&str] = &[
    "TypeScript",
    "JavaScript",
    "PostgreSQL",
    "PowerPoint",
    "Kubernetes",
    "ShionType",
    "Markdown",
    "DeepSeek",
    "Obsidian",
    "Tailwind",
    "GraphQL",
    "ChatGPT",
    "Whisper",
    "Android",
    "Windows",
    "Next.js",
    "Angular",
    "Node.js",
    "OpenAI",
    "Gemini",
    "Claude",
    "Python",
    "Golang",
    "Kotlin",
    "Flutter",
    "Ubuntu",
    "Safari",
    "VSCode",
    "Cursor",
    "GitHub",
    "GitLab",
    "Linear",
    "Notion",
    "Discord",
    "Feishu",
    "WeChat",
    "DingTalk",
    "SQLite",
    "MongoDB",
    "Postgres",
    "Docker",
    "Nginx",
    "Redis",
    "MySQL",
    "Kafka",
    "Linux",
    "macOS",
    "React",
    "Swift",
    "Tauri",
    "Excel",
    "Figma",
    "Slack",
    "Teams",
    "Qwen",
    "Chrome",
    "Edge",
    "Jira",
    "Zoom",
    "Lark",
    "Word",
    "Rust",
    "Java",
    "Node",
    "HTML",
    "Ruby",
    "YAML",
    "TOML",
    "JSON",
    "REST",
    "Vite",
    "C++",
    "PHP",
    "Vue",
    "CSS",
    "SQL",
    "PPT",
    "PDF",
    "CSV",
    "K8s",
    "API",
    "SDK",
    "CLI",
    "GPU",
    "CPU",
    "NPU",
    "RAM",
    "iOS",
    "C#",
    "Go",
];
const BRIDGE_VERBS: &[&str] = &[
    "应该是", "应当是", "打电话给", "发消息给", "发邮件给", "抄送给", "改成", "改为", "换成",
    "联系", "通知", "发给", "抄送", "转告", "提醒", "告诉", "对接", "我叫", "派", "安排", "使用",
    "用", "是",
];
const BACKREF_CUES: &[&str] = &["刚刚说的", "刚才说的", "前面说的", "上面说的", "之前说的"];

fn is_clause_sep(ch: char) -> bool {
    matches!(ch, '，' | ',' | '。' | '！' | '!' | '？' | '?' | '；' | ';' | '\n')
}

fn is_sentence_sep(ch: char) -> bool {
    matches!(ch, '。' | '！' | '!' | '？' | '?' | '\n')
}

fn is_pause_or_space(ch: char) -> bool {
    matches!(ch, '，' | ',' | '、' | ' ' | '\t')
}

fn canonical_unit(unit: &str) -> String {
    match unit {
        "个人" => "人".to_string(),
        "％" => "%".to_string(),
        "块钱" | "块" => "元".to_string(),
        "个工位" => "工位".to_string(),
        other => other.to_string(),
    }
}

fn is_zh_clock_char(ch: char) -> bool {
    matches!(
        ch,
        '零' | '〇' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十'
    )
}

fn match_prefix<'a>(s: &str, list: &[&'a str]) -> Option<&'a str> {
    list.iter().copied().find(|item| s.starts_with(item))
}

fn find_clause_start(s: &str, pos: usize) -> usize {
    let before = &s[..pos];
    before
        .rfind(is_clause_sep)
        .map(|i| i + before[i..].chars().next().map(char::len_utf8).unwrap_or(1))
        .unwrap_or(0)
}

fn find_clause_end(s: &str, pos: usize) -> usize {
    s[pos..]
        .find(is_clause_sep)
        .map(|rel| pos + rel)
        .unwrap_or(s.len())
}

fn find_anchor_for_span(text: &str, span: &Range<usize>, family: &SlotFamily) -> Option<String> {
    let c_start = find_clause_start(text, span.start);
    let c_end = find_clause_end(text, span.end);
    let local_before = &text[c_start..span.start];
    let local_after = &text[span.end..c_end];
    let skip_tod = matches!(family, SlotFamily::Time);

    let mut best: Option<(usize, &str)> = None;
    for &anc in ANCHORS {
        if skip_tod && TIME_OF_DAY_ANCHORS.contains(&anc) {
            continue;
        }
        if let Some(pos) = local_before.rfind(anc) {
            if best.map(|(p, _)| pos > p).unwrap_or(true) {
                best = Some((pos, anc));
            }
        }
    }
    if let Some((_, anc)) = best {
        return Some(anc.to_string());
    }

    // Post-verbal destination anchor (e.g., "上午9点到广州").
    for &anc in ANCHORS {
        if TIME_OF_DAY_ANCHORS.contains(&anc) {
            continue;
        }
        if local_after.contains(anc) {
            return Some(anc.to_string());
        }
    }
    None
}

fn try_match_clock_time(text: &str, start: usize) -> Option<SlotToken> {
    let rest = &text[start..];
    let mut cur = start;
    let mut has_meridiem = false;
    if let Some(m) = match_prefix(rest, MERIDIEMS) {
        has_meridiem = true;
        cur += m.len();
    }
    let core_start = cur;
    let after_m = &text[cur..];

    // Arabic HH:MM or H:MM
    let mut digits_end = cur;
    while digits_end < text.len()
        && text[digits_end..]
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false)
    {
        digits_end += 1;
    }
    if digits_end > cur && digits_end - cur <= 2 {
        let sep_opt = text[digits_end..]
            .chars()
            .next()
            .filter(|c| matches!(c, ':' | '：' | '点' | '时'));
        if let Some(sep) = sep_opt {
            if matches!(sep, ':' | '：') {
                let min_start = digits_end + sep.len_utf8();
                let mut min_end = min_start;
                while min_end < text.len()
                    && text[min_end..]
                        .chars()
                        .next()
                        .map(|c| c.is_ascii_digit())
                        .unwrap_or(false)
                {
                    min_end += 1;
                }
                if min_end - min_start == 2 {
                    let full_span = start..min_end;
                    let core_span = core_start..min_end;
                    return Some(SlotToken {
                        family: SlotFamily::Time,
                        full_span: full_span.clone(),
                        core_span: core_span.clone(),
                        has_meridiem,
                        is_decimal: false,
                        is_ordinal: false,
                        text: text[full_span].to_string(),
                        core_text: text[core_span].to_string(),
                        anchor: None,
                    });
                }
            } else {
                // e.g. 9点 / 10点半 / 9点30分 / 9时
                let mut end = digits_end + sep.len_utf8();
                let tail = &text[end..];
                if tail.starts_with("半") {
                    end += "半".len();
                } else if tail.starts_with("一刻") || tail.starts_with("三刻") {
                    end += "一刻".len();
                } else {
                    let mut m_end = end;
                    while m_end < text.len()
                        && text[m_end..]
                            .chars()
                            .next()
                            .map(|c| c.is_ascii_digit() || is_zh_clock_char(c))
                            .unwrap_or(false)
                    {
                        m_end += text[m_end..].chars().next().unwrap().len_utf8();
                    }
                    if m_end > end && text[m_end..].starts_with('分') {
                        end = m_end + '分'.len_utf8();
                    } else if m_end > end && m_end - end <= 2 && text[end..m_end].chars().all(|c| c.is_ascii_digit()) {
                        end = m_end;
                    }
                }
                let full_span = start..end;
                let core_span = core_start..end;
                return Some(SlotToken {
                    family: SlotFamily::Time,
                    full_span: full_span.clone(),
                    core_span: core_span.clone(),
                    has_meridiem,
                    is_decimal: false,
                    is_ordinal: false,
                    text: text[full_span].to_string(),
                    core_text: text[core_span].to_string(),
                    anchor: None,
                });
            }
        }
    }

    // Chinese clock time: 三点 / 七点半 / 十点十五分 / 九点一刻
    let mut zh_end = cur;
    while zh_end < text.len() {
        let Some(c) = text[zh_end..].chars().next() else {
            break;
        };
        if is_zh_clock_char(c) {
            zh_end += c.len_utf8();
        } else {
            break;
        }
    }
    if zh_end > cur && after_m.len() > zh_end - cur {
        let rest_zh = &text[zh_end..];
        if rest_zh.starts_with('点') || rest_zh.starts_with('时') {
            let sep_len = rest_zh.chars().next().unwrap().len_utf8();
            let mut end = zh_end + sep_len;
            let tail = &text[end..];
            if tail.starts_with('半') {
                end += '半'.len_utf8();
            } else if tail.starts_with("一刻") || tail.starts_with("三刻") {
                end += "一刻".len();
            } else {
                let mut m_end = end;
                while m_end < text.len() {
                    let Some(c) = text[m_end..].chars().next() else {
                        break;
                    };
                    if is_zh_clock_char(c) {
                        m_end += c.len_utf8();
                    } else {
                        break;
                    }
                }
                if m_end > end && text[m_end..].starts_with('分') {
                    end = m_end + '分'.len_utf8();
                } else if m_end > end && rest_zh.starts_with('点') {
                    // Reject decimal readings like 三点一四一五九 or 零点二二
                    let num_part = &text[cur..zh_end];
                    if num_part == "零" || num_part == "〇" {
                        return None;
                    }
                    // Only accept as time if followed by time-like minute phrasing, else keep bare X点
                    if text[end..m_end].chars().count() >= 2 && !text[m_end..].starts_with('分') {
                        // Likely a decimal unless hour is valid and tail looks like minutes (e.g. 十/二十/三十/四十五)
                        let tail_s = &text[end..m_end];
                        if !tail_s.contains('十') {
                            return None;
                        }
                        end = m_end;
                    }
                }
            }
            let full_span = start..end;
            let core_span = core_start..end;
            return Some(SlotToken {
                family: SlotFamily::Time,
                full_span: full_span.clone(),
                core_span: core_span.clone(),
                has_meridiem,
                is_decimal: false,
                is_ordinal: false,
                text: text[full_span].to_string(),
                core_text: text[core_span].to_string(),
                anchor: None,
            });
        }
    }

    None
}

fn try_match_quantity(text: &str, start: usize) -> Option<SlotToken> {
    let rest = &text[start..];
    // Reject if preceded immediately by ASCII identifier char, decimal dot, %, or minus.
    if let Some(prev) = text[..start].chars().next_back() {
        if prev.is_ascii_alphanumeric()
            || matches!(prev, '_' | '.' | '．' | '%' | '％' | '-' | '−')
            || is_zh_num_char(prev)
        {
            return None;
        }
    }
    let is_ordinal = text[..start].ends_with('第');

    // 百分之<num>
    if rest.starts_with("百分之") {
        let ns = start + "百分之".len();
        let mut end = ns;
        let mut is_decimal = false;
        while end < text.len() {
            let Some(c) = text[end..].chars().next() else {
                break;
            };
            if is_zh_num_char(c) || c.is_ascii_digit() {
                end += c.len_utf8();
            } else if c == '点' || c == '.' {
                is_decimal = true;
                end += c.len_utf8();
            } else {
                break;
            }
        }
        if end > ns {
            let span = start..end;
            return Some(SlotToken {
                family: SlotFamily::Quantity("%".to_string()),
                full_span: span.clone(),
                core_span: span.clone(),
                has_meridiem: false,
                is_decimal,
                is_ordinal,
                text: text[span.clone()].to_string(),
                core_text: text[span].to_string(),
                anchor: None,
            });
        }
    }

    let first = rest.chars().next()?;
    let mut num_end = start;
    let mut is_decimal = false;
    if first.is_ascii_digit() {
        let mut digit_count = 0;
        while num_end < text.len() {
            let Some(c) = text[num_end..].chars().next() else {
                break;
            };
            if c.is_ascii_digit() {
                digit_count += 1;
                if digit_count > 10 {
                    break;
                }
                num_end += 1;
            } else if c == '.' && !is_decimal {
                if text[num_end + 1..]
                    .chars()
                    .next()
                    .map(|nc| nc.is_ascii_digit())
                    .unwrap_or(false)
                {
                    is_decimal = true;
                    num_end += 1;
                } else {
                    break;
                }
            } else {
                break;
            }
        }
    } else if is_zh_num_char(first) {
        let mut char_count = 0;
        while num_end < text.len() {
            let Some(c) = text[num_end..].chars().next() else {
                break;
            };
            if is_zh_num_char(c) {
                char_count += 1;
                if char_count > 12 {
                    break;
                }
                num_end += c.len_utf8();
            } else if c == '点' && !is_decimal {
                // Only treat 点 as decimal if next char is a Chinese digit and not a clock time (handled earlier)
                if text[num_end + '点'.len_utf8()..]
                    .chars()
                    .next()
                    .map(|nc| is_zh_num_char(nc))
                    .unwrap_or(false)
                {
                    is_decimal = true;
                    num_end += '点'.len_utf8();
                } else {
                    break;
                }
            } else {
                break;
            }
        }
    } else {
        return None;
    }

    if num_end == start {
        return None;
    }

    // Allow optional single space between number and unit (e.g. "17 箱").
    let mut unit_start = num_end;
    if text[unit_start..].starts_with(' ') || text[unit_start..].starts_with('\t') {
        unit_start += 1;
    }
    let unit = match_prefix(&text[unit_start..], UNITS)?;
    let full_end = unit_start + unit.len();
    // Avoid capturing "一个"/"一样" idiomatic uses? Wait: "3个工位", "2个", "10个人" must work.
    // Reject if "个" is followed immediately by "人" — already matched by longest-first "个人".
    let span = start..full_end;
    Some(SlotToken {
        family: SlotFamily::Quantity(canonical_unit(unit)),
        full_span: span.clone(),
        core_span: span.clone(),
        has_meridiem: false,
        is_decimal,
        is_ordinal,
        text: text[span.clone()].to_string(),
        core_text: text[span].to_string(),
        anchor: None,
    })
}

fn try_match_calendar_date(text: &str, start: usize) -> Option<SlotToken> {
    let mut i = start;
    // Match 1-2 Arabic digits or 1-3 Chinese numerals for month
    let first = text[i..].chars().next()?;
    if first.is_ascii_digit() {
        let mut me = i;
        while me < text.len()
            && text[me..]
                .chars()
                .next()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false)
            && me - i < 2
        {
            me += 1;
        }
        if me == i {
            return None;
        }
        i = me;
    } else if is_zh_clock_char(first) {
        let mut me = i;
        let mut cc = 0;
        while me < text.len() && cc < 3 {
            let Some(c) = text[me..].chars().next() else {
                break;
            };
            if is_zh_clock_char(c) {
                me += c.len_utf8();
                cc += 1;
            } else {
                break;
            }
        }
        if cc == 0 {
            return None;
        }
        i = me;
    } else {
        return None;
    }

    if !text[i..].starts_with('月') {
        return None;
    }
    i += '月'.len_utf8();
    let day_start = i;
    let df = text[i..].chars().next()?;
    if df.is_ascii_digit() {
        let mut de = i;
        while de < text.len()
            && text[de..]
                .chars()
                .next()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false)
            && de - day_start < 2
        {
            de += 1;
        }
        if de == day_start {
            return None;
        }
        i = de;
    } else if is_zh_clock_char(df) {
        let mut de = i;
        let mut cc = 0;
        while de < text.len() && cc < 3 {
            let Some(c) = text[de..].chars().next() else {
                break;
            };
            if is_zh_clock_char(c) {
                de += c.len_utf8();
                cc += 1;
            } else {
                break;
            }
        }
        if cc == 0 {
            return None;
        }
        i = de;
    } else {
        return None;
    }

    let suffix = if text[i..].starts_with('日') {
        "日"
    } else if text[i..].starts_with('号') {
        "号"
    } else {
        return None;
    };
    let end = i + suffix.len();
    let span = start..end;
    Some(SlotToken {
        family: SlotFamily::CalendarDate,
        full_span: span.clone(),
        core_span: span.clone(),
        has_meridiem: false,
        is_decimal: false,
        is_ordinal: false,
        text: text[span.clone()].to_string(),
        core_text: text[span].to_string(),
        anchor: None,
    })
}

fn try_match_slot_at(text: &str, start: usize) -> Option<SlotToken> {
    let rest = &text[start..];

    // 1. Holidays (before days/words)
    if let Some(h) = match_prefix(rest, HOLIDAYS) {
        let span = start..(start + h.len());
        return Some(SlotToken {
            family: SlotFamily::Holiday,
            full_span: span.clone(),
            core_span: span.clone(),
            has_meridiem: false,
            is_decimal: false,
            is_ordinal: false,
            text: h.to_string(),
            core_text: h.to_string(),
            anchor: None,
        });
    }

    // 2. Calendar dates (e.g., 5月3号, 12月20日)
    if let Some(cd) = try_match_calendar_date(text, start) {
        return Some(cd);
    }

    // 3. Clock times (check before bare relative day so "明早七点" matches as Time!)
    if let Some(t) = try_match_clock_time(text, start) {
        return Some(t);
    }

    // 4. Relative days
    if let Some(d) = match_prefix(rest, DAYS) {
        let span = start..(start + d.len());
        return Some(SlotToken {
            family: SlotFamily::Day,
            full_span: span.clone(),
            core_span: span.clone(),
            has_meridiem: false,
            is_decimal: false,
            is_ordinal: false,
            text: d.to_string(),
            core_text: d.to_string(),
            anchor: None,
        });
    }

    // 5. Weekdays with optional prefix (e.g. 下周一, 本周三, 上周五, 周三)
    if let Some(pfx) = match_prefix(rest, WEEKDAY_PREFIXES) {
        let after_pfx = &rest[pfx.len()..];
        if let Some(w) = match_prefix(after_pfx, WEEKDAYS) {
            let span = start..(start + pfx.len() + w.len());
            return Some(SlotToken {
                family: SlotFamily::Weekday,
                full_span: span.clone(),
                core_span: span.clone(),
                has_meridiem: false,
                is_decimal: false,
                is_ordinal: false,
                text: text[span.clone()].to_string(),
                core_text: text[span].to_string(),
                anchor: None,
            });
        }
    }
    if let Some(w) = match_prefix(rest, WEEKDAYS) {
        let span = start..(start + w.len());
        return Some(SlotToken {
            family: SlotFamily::Weekday,
            full_span: span.clone(),
            core_span: span.clone(),
            has_meridiem: false,
            is_decimal: false,
            is_ordinal: false,
            text: w.to_string(),
            core_text: w.to_string(),
            anchor: None,
        });
    }

    // 6. Relative periods (week / month / year)
    for (family_name, list) in [
        ("周", WEEK_PERIODS),
        ("月", MONTH_PERIODS),
        ("年", YEAR_PERIODS),
    ] {
        if let Some(p) = match_prefix(rest, list) {
            // Avoid capturing "本周" inside "本周送货75件" when repairing quantities — safe because family is Period("周").
            let span = start..(start + p.len());
            return Some(SlotToken {
                family: SlotFamily::Period(family_name),
                full_span: span.clone(),
                core_span: span.clone(),
                has_meridiem: false,
                is_decimal: false,
                is_ordinal: false,
                text: p.to_string(),
                core_text: p.to_string(),
                anchor: None,
            });
        }
    }

    // 7. Quantities / measures
    if let Some(q) = try_match_quantity(text, start) {
        return Some(q);
    }

    // 8. Bare decimal (e.g. 0.22 -> 0.18, gated downstream by allow_decimal_repairs)
    try_match_bare_decimal(text, start)
}

fn try_match_bare_decimal(text: &str, start: usize) -> Option<SlotToken> {
    if let Some(prev) = text[..start].chars().next_back() {
        if prev.is_ascii_alphanumeric() || matches!(prev, '_' | '.' | '-' | '−') {
            return None;
        }
    }
    let rest = &text[start..];
    let first = rest.chars().next()?;
    if !first.is_ascii_digit() {
        return None;
    }
    let mut end = start;
    let mut saw_dot = false;
    let mut frac_digits = 0;
    while end < text.len() {
        let Some(c) = text[end..].chars().next() else {
            break;
        };
        if c.is_ascii_digit() {
            if saw_dot {
                frac_digits += 1;
            }
            end += 1;
        } else if c == '.' && !saw_dot {
            saw_dot = true;
            end += 1;
        } else {
            break;
        }
    }
    if !saw_dot || frac_digits == 0 {
        return None;
    }
    // Reject dotted versions (e.g. 0.9.7) or identifiers followed by letters/units.
    if let Some(nc) = text[end..].chars().next() {
        if nc == '.' || nc.is_ascii_alphanumeric() || nc == '%' || nc == '％' {
            return None;
        }
    }
    let span = start..end;
    Some(SlotToken {
        family: SlotFamily::Decimal,
        full_span: span.clone(),
        core_span: span.clone(),
        has_meridiem: false,
        is_decimal: true,
        is_ordinal: false,
        text: text[span.clone()].to_string(),
        core_text: text[span].to_string(),
        anchor: None,
    })
}

fn scan_slot_tokens(text: &str, mask: &ProtectionMask) -> Vec<SlotToken> {
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if let Some(mut tok) = try_match_slot_at(text, i) {
            if !mask.overlaps(&tok.full_span) {
                tok.anchor = find_anchor_for_span(text, &tok.full_span, &tok.family);
                let next_i = tok.full_span.end;
                tokens.push(tok);
                i = next_i;
                continue;
            }
        }
        i += ch.len_utf8();
    }
    tokens
}

fn scan_anchored_person_or_tool(text: &str, mask: &ProtectionMask) -> Vec<SlotToken> {
    let mut out: Vec<SlotToken> = Vec::new();
    // Person patterns: 我叫X, 打电话给X, 发消息给X, 联系X, 通知X, 找X
    for &verb in PERSON_VERBS {
        let mut cursor = 0;
        while let Some(rel) = text[cursor..].find(verb) {
            let v_start = cursor + rel;
            let v_end = v_start + verb.len();
            let after = &text[v_end..];
            // Skip optional spaces
            let ws_len = after.len() - after.trim_start().len();
            let name_start = v_end + ws_len;
            let name_rest = &text[name_start..];
            let mut name_end = name_start;
            let mut char_cnt = 0;
            while name_end < text.len() && char_cnt < 4 {
                let Some(c) = text[name_end..].chars().next() else {
                    break;
                };
                if is_clause_sep(c) || c.is_whitespace() || matches!(c, '吧' | '啊' | '吗' | '呢' | '的') {
                    break;
                }
                if ('\u{4E00}'..='\u{9FFF}').contains(&c) {
                    name_end += c.len_utf8();
                    char_cnt += 1;
                } else {
                    break;
                }
            }
            if (2..=3).contains(&char_cnt) && !mask.overlaps(&(name_start..name_end)) {
                let name = &text[name_start..name_end];
                // Avoid common non-name words like "明天"/"安排"/"他们"/"大家"/"我们"/"客户"
                let is_non_name = matches!(
                    name,
                    "明天" | "后天" | "今天" | "昨天" | "夜班" | "白班" | "早班" | "晚班"
                        | "安排" | "处理" | "准备" | "大家" | "我们" | "他们" | "她们" | "你们"
                        | "自己" | "这个" | "那个" | "什么" | "怎么"
                );
                if !is_non_name
                    && !name_rest.starts_with("安排")
                    && !out
                        .iter()
                        .any(|t: &SlotToken| t.full_span.start < name_end && name_start < t.full_span.end)
                {
                    out.push(SlotToken {
                        family: SlotFamily::Person,
                        full_span: name_start..name_end,
                        core_span: name_start..name_end,
                        has_meridiem: false,
                        is_decimal: false,
                        is_ordinal: false,
                        text: name.to_string(),
                        core_text: name.to_string(),
                        anchor: Some(verb.to_string()),
                    });
                }
            }
            cursor = v_end;
        }
    }

    // Tool patterns: 使用 Python, 用 Rust, etc.
    for &verb in TOOL_VERBS {
        let mut cursor = 0;
        while let Some(rel) = text[cursor..].find(verb) {
            let v_start = cursor + rel;
            let v_end = v_start + verb.len();
            let after = &text[v_end..];
            let ws_len = after.len() - after.trim_start().len();
            let t_start = v_end + ws_len;
            if let Some(tool) = match_prefix(&text[t_start..], KNOWN_TOOLS) {
                let t_end = t_start + tool.len();
                // Make sure next char isn't alphanumeric extending the word
                let next_ok = text[t_end..]
                    .chars()
                    .next()
                    .map(|c| !c.is_ascii_alphanumeric())
                    .unwrap_or(true);
                if next_ok
                    && !mask.overlaps(&(t_start..t_end))
                    && !out
                        .iter()
                        .any(|t: &SlotToken| t.full_span.start < t_end && t_start < t.full_span.end)
                {
                    out.push(SlotToken {
                        family: SlotFamily::Tool,
                        full_span: t_start..t_end,
                        core_span: t_start..t_end,
                        has_meridiem: false,
                        is_decimal: false,
                        is_ordinal: false,
                        text: tool.to_string(),
                        core_text: tool.to_string(),
                        anchor: Some(verb.to_string()),
                    });
                }
            }
            cursor = v_end;
        }
    }

    // Location patterns: 从上海出发, 飞往北京, 发往广州, 地点在深圳, 去南京, etc.
    for &verb in LOCATION_VERBS {
        let mut cursor = 0;
        while let Some(rel) = text[cursor..].find(verb) {
            let v_start = cursor + rel;
            let v_end = v_start + verb.len();
            let after = &text[v_end..];
            let ws_len = after.len() - after.trim_start().len();
            let c_start = v_end + ws_len;
            if let Some(city) = match_prefix(&text[c_start..], CITIES) {
                let c_end = c_start + city.len();
                if !mask.overlaps(&(c_start..c_end))
                    && !out
                        .iter()
                        .any(|t: &SlotToken| t.full_span.start < c_end && c_start < t.full_span.end)
                {
                    out.push(SlotToken {
                        family: SlotFamily::Location,
                        full_span: c_start..c_end,
                        core_span: c_start..c_end,
                        has_meridiem: false,
                        is_decimal: false,
                        is_ordinal: false,
                        text: city.to_string(),
                        core_text: city.to_string(),
                        anchor: Some(verb.to_string()),
                    });
                }
            }
            cursor = v_end;
        }
    }
    out
}

fn scan_repair_cues(raw: &str, mask: &ProtectionMask) -> Vec<CueHit> {
    let mut hits: Vec<CueHit> = Vec::new();
    let core_cues: &[(&str, bool)] = &[
        ("说错了", false),
        ("讲错了", false),
        ("打错了", false),
        ("念错了", false),
        ("记错了", false),
        ("写错了", false),
        ("看错了", false),
        ("听错了", false),
        ("报错了", false),
        ("输错了", false),
        ("选错了", false),
        ("算错了", false),
        ("发错了", false),
        ("搞错了", false),
        ("口误", false),
        ("更正为", false),
        ("更正成", false),
        ("更正是", false),
        ("修正为", false),
        ("修正成", false),
        ("更正", false),
        ("修正", false),
        ("不对", false),
        ("不是", false), // Only accepted when preceded by filler 哦/噢/呃/啊/哎呀/抱歉!
        ("改为", false),
        ("改成", false),
        ("换成", false),
        ("算了", true),
        ("还是", true),
    ];

    let mut i = 0;
    while i < raw.len() {
        let Some(ch) = raw[i..].chars().next() else {
            break;
        };
        let mut matched: Option<CueHit> = None;

        // Track leading pause/space and optional hesitation/apology filler
        let mut start = i;
        let mut has_preceding_sep = false;
        while start < raw.len() {
            let Some(c) = raw[start..].chars().next() else {
                break;
            };
            if is_pause_or_space(c) {
                has_preceding_sep = true;
                start += c.len_utf8();
            } else {
                break;
            }
        }
        let mut filler_pos = start;
        let mut has_leading_filler = false;
        for _ in 0..2 {
            let prev = filler_pos;
            for filler in [
                "不好意思", "对不起", "等一下", "哎呀", "抱歉", "等下", "哦", "噢", "呃", "额",
                "啊", "诶", "哎",
            ] {
                if raw[filler_pos..].starts_with(filler) {
                    has_leading_filler = true;
                    filler_pos += filler.len();
                    break;
                }
            }
            while filler_pos < raw.len() {
                let Some(c) = raw[filler_pos..].chars().next() else {
                    break;
                };
                if is_pause_or_space(c) {
                    filler_pos += c.len_utf8();
                } else {
                    break;
                }
            }
            if filler_pos == prev {
                break;
            }
        }

        // Only allow cue matching at positions where we started directly on filler or core or separator.
        let at_token_start = i == start || has_preceding_sep;
        if at_token_start {
            for &(cue, chained_only) in core_cues {
                if !raw[filler_pos..].starts_with(cue) {
                    continue;
                }
                if cue == "不是" && !has_leading_filler {
                    continue;
                }
                // Guard "对不对" / "对吗"
                if cue == "不对" && raw[..filler_pos].ends_with('对') {
                    continue;
                }
                // Guard "也不是" / "不对吗" / "不对啊" / "不对呢"
                if cue == "不对" {
                    let after_cue = &raw[filler_pos + cue.len()..];
                    if after_cue.starts_with('吗')
                        || after_cue.starts_with('呢')
                        || after_cue.starts_with('啊')
                        || after_cue.starts_with('呀')
                    {
                        continue;
                    }
                    // Also skip "也不对" (negation of a previous repair value!)
                    if raw[..filler_pos].ends_with('也') {
                        continue;
                    }
                }
                // Guard bare "还是" inside normal prose/questions ("我还是...", "A还是B？")
                if cue == "还是"
                    && (raw[..filler_pos].ends_with("还")
                        || (!has_preceding_sep && !raw[..filler_pos].ends_with("算了")))
                {
                    continue;
                }
                // Guard "算了" in "就算了" / "就算了吧" or mid-word without separator
                if cue == "算了" && (raw[..filler_pos].ends_with('就') || !has_preceding_sep) {
                    continue;
                }
                // Guard "<anchor>改成<val>" inside an already-started repair clause (e.g., "，不对，白班改成180", "，不对，下午改成40箱").
                if matches!(cue, "改成" | "改为" | "换成") && !has_preceding_sep {
                    if let Some(prev) = hits.last() {
                        let gap = &raw[prev.bridge_end..filler_pos];
                        let gap_chars = gap.chars().count();
                        let gap_is_num_only = !gap.is_empty()
                            && gap.chars().all(|c| c.is_ascii_digit() || is_zh_num_char(c));
                        let gap_is_quantity = gap
                            .chars()
                            .next()
                            .map(|c| c.is_ascii_digit() || is_zh_num_char(c))
                            .unwrap_or(false)
                            && UNITS.iter().any(|u| gap.ends_with(u));
                        if ANCHORS.contains(&gap)
                            || ((1..=4).contains(&gap_chars)
                                && !gap.chars().any(is_clause_sep)
                                && !gap_is_num_only
                                && !gap_is_quantity)
                        {
                            continue;
                        }
                    }
                }

                let mut end = filler_pos + cue.len();
                // Consume trailing separators after cue
                while end < raw.len() {
                    let Some(c) = raw[end..].chars().next() else {
                        break;
                    };
                    if is_pause_or_space(c) {
                        end += c.len_utf8();
                    } else {
                        break;
                    }
                }

                // Consume optional chaining ("算了，还是") and bridge verbs ("应该是"/"改成"/"派"/"用")
                let mut bridge_end = end;
                let mut bridge_verb = None;
                if cue == "算了" && raw[bridge_end..].starts_with("还是") {
                    bridge_end += "还是".len();
                    while bridge_end < raw.len() {
                        let Some(c) = raw[bridge_end..].chars().next() else {
                            break;
                        };
                        if is_pause_or_space(c) {
                            bridge_end += c.len_utf8();
                        } else {
                            break;
                        }
                    }
                }
                if let Some(bv) = match_prefix(&raw[bridge_end..], BRIDGE_VERBS) {
                    // Don't consume "是" if preceded directly by a day? Actually after "口误，是21套",
                    // "应该是小李", "改为" it's safe to consume!
                    let after_bv = &raw[bridge_end + bv.len()..];
                    // Avoid consuming "用" inside "用户"/"不用"/"有用"
                    let skip_bv = (bv == "用"
                        && (after_bv.starts_with('户') || after_bv.starts_with('于')))
                        || (bv == "派" && after_bv.starts_with("发"));
                    if !skip_bv {
                        bridge_verb = Some(bv.to_string());
                        bridge_end += bv.len();
                        while bridge_end < raw.len() {
                            let Some(c) = raw[bridge_end..].chars().next() else {
                                break;
                            };
                            if is_pause_or_space(c) {
                                bridge_end += c.len_utf8();
                            } else {
                                break;
                            }
                        }
                    }
                }

                let full_span = i..end;
                if !mask.overlaps(&(filler_pos..(filler_pos + cue.len()))) {
                    matched = Some(CueHit {
                        full_span,
                        core_cue: cue.to_string(),
                        is_chained_only: chained_only,
                        has_preceding_sep,
                        has_leading_filler,
                        bridge_end,
                        bridge_verb,
                    });
                    break;
                }
            }
        }

        if let Some(hit) = matched {
            let next_i = hit.bridge_end;
            hits.push(hit);
            i = next_i;
            continue;
        }
        i += ch.len_utf8();
    }

    hits
}

fn is_evaluative_budui(left_trimmed: &str, cue: &CueHit) -> bool {
    if cue.core_cue != "不对" {
        return false;
    }
    if cue.has_leading_filler {
        return false;
    }
    // Check if the clause immediately before "不对" ends with an evaluative noun ("数据不对", "地址不对", "明天开会的时间不对").
    let c_start = find_clause_start(left_trimmed, left_trimmed.len());
    let local = left_trimmed[c_start..].trim();
    if local.ends_with("的时间")
        || local.ends_with("的数")
        || local.ends_with("数") && local.contains("这个")
    {
        return true;
    }
    for &noun in EVALUATIVE_NOUNS_BEFORE_BUDUI {
        if local.ends_with(noun) {
            return true;
        }
    }
    false
}

fn has_conditional_in_visible(visible: &str) -> bool {
    CONDITIONAL_CUES.iter().any(|c| visible.contains(c))
}

fn local_clause_has_negation(left: &str, target_start: usize) -> bool {
    let c_start = find_clause_start(left, target_start);
    let prefix = &left[c_start..target_start];
    prefix.contains('不')
        || prefix.contains('别')
        || prefix.contains('勿')
        || prefix.contains('没')
}

fn is_incomplete_new_value(phrase: &str) -> bool {
    let trimmed = phrase.trim();
    if trimmed.is_empty() {
        return true;
    }
    if matches!(
        trimmed,
        "改成" | "改为" | "换成" | "调整为" | "调整成" | "是" | "应该" | "应该是" | "后" | "大"
            | "大后" | "明" | "今" | "昨" | "前" | "周" | "星" | "星期" | "礼" | "礼拜"
            | "下" | "上" | "本" | "这" | "下下" | "上上" | "下星期" | "上星期" | "本星期"
            | "这星期" | "下礼拜" | "上礼拜" | "本礼拜" | "这礼拜" | "排" | "安排" | "准备"
            | "派" | "给"
    ) {
        return true;
    }
    // Bare digits without unit (e.g. "…，不对，1" or "…，不对，15") stay deferred,
    // while complete decimals like "0.18" are allowed through (gated downstream by allow_decimal_repairs).
    let is_complete_bare_decimal = if let Some((l, r)) = trimmed.split_once('.') {
        !l.is_empty()
            && !r.is_empty()
            && !r.contains('.')
            && l.chars().all(|c| c.is_ascii_digit())
            && r.chars().all(|c| c.is_ascii_digit())
    } else {
        false
    };
    if !is_complete_bare_decimal
        && trimmed
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || is_zh_num_char(c))
    {
        return true;
    }
    false
}

fn strip_optional_anchor_prefix(s: &str) -> (Option<String>, usize) {
    let trimmed_lead = s.len() - s.trim_start().len();
    let rest = &s[trimmed_lead..];
    for &anc in ANCHORS {
        if rest.starts_with(anc) {
            let mut off = trimmed_lead + anc.len();
            for &conn in ANCHOR_CONNECTORS {
                if s[off..].starts_with(conn) {
                    off += conn.len();
                    break;
                }
            }
            while off < s.len()
                && s[off..]
                    .chars()
                    .next()
                    .map(|c| c.is_whitespace())
                    .unwrap_or(false)
            {
                off += 1;
            }
            return (Some(anc.to_string()), off);
        }
    }
    (None, trimmed_lead)
}

fn is_incomplete_trailing_after_anchor(after_trimmed: &str) -> bool {
    if is_incomplete_new_value(after_trimmed) {
        return true;
    }
    let (anc, off) = strip_optional_anchor_prefix(after_trimmed);
    if anc.is_some() && is_incomplete_new_value(&after_trimmed[off..]) {
        return true;
    }
    false
}

fn strip_optional_day_ref(s: &str) -> Option<(&str, usize)> {
    for &d in DAYS {
        if s.starts_with(d) {
            let after = &s[d.len()..];
            if let Some(conn) = ["就是", "是"].iter().find(|c| after.starts_with(**c)) {
                return Some((d, d.len() + conn.len()));
            }
        }
    }
    for &w in WEEKDAYS {
        if s.starts_with(w) {
            let after = &s[w.len()..];
            if let Some(conn) = ["就是", "是"].iter().find(|c| after.starts_with(**c)) {
                return Some((w, w.len() + conn.len()));
            }
        }
    }
    None
}

fn try_extract_dynamic_anchor_slot(phrase: &str, start_off: usize) -> Option<(String, SlotToken, usize)> {
    let rest = &phrase[start_off..];
    // Scan up to 4 chars ahead for a slot preceded by an unseen anchor noun (e.g. 研发组12人, 饮料40箱, 一号门3人).
    let char_offsets: Vec<usize> = rest.char_indices().map(|(i, _)| i).collect();
    for (ci, &rel) in char_offsets.iter().enumerate() {
        if ci == 0 || ci > 4 {
            continue;
        }
        let abs = start_off + rel;
        let prefix = rest[..rel].trim();
        if prefix.is_empty() || prefix.chars().any(|c| c.is_whitespace() || is_clause_sep(c)) {
            continue;
        }
        if matches!(
            prefix,
            "现在" | "目前" | "大概" | "大约" | "预计" | "一共" | "总共" | "合计" | "最多"
                | "最少" | "至少" | "上限" | "下限" | "应该" | "还是" | "直接" | "其实"
                | "本来" | "原本" | "重新" | "先" | "再" | "改" | "改为" | "改成" | "换成"
                | "明天" | "后天" | "今天" | "昨天" | "前天" | "大后天" | "只" | "就" | "约"
                | "排" | "派" | "安排" | "准备" | "需要"
        ) {
            continue;
        }
        // Reject prefixes that end with a numeral or digit so we don't chop a number in half.
        if let Some(last) = prefix.chars().next_back() {
            if last.is_ascii_digit() || is_zh_num_char(last) {
                continue;
            }
        }
        // Try matching a slot directly after optional connector.
        let mut val_off = abs;
        let mut anchor_str = prefix;
        let mut stripped_conn = false;
        for &conn in ANCHOR_CONNECTORS {
            if let Some(stripped) = prefix.strip_suffix(conn) {
                if !stripped.is_empty() {
                    anchor_str = stripped;
                    stripped_conn = true;
                    break;
                }
            }
        }
        if !stripped_conn {
            for &conn in ANCHOR_CONNECTORS {
                if phrase[val_off..].starts_with(conn) {
                    val_off += conn.len();
                    break;
                }
            }
        }
        if anchor_str.chars().count() < 1 || anchor_str.chars().count() > 4 {
            continue;
        }
        if let Some(tok) = try_match_slot_at(phrase, val_off) {
            let consumed = tok.full_span.end;
            return Some((anchor_str.to_string(), tok, consumed));
        }
    }
    None
}

fn local_clause_contains_anchor(left: &str, span: &Range<usize>, anchor: &str) -> bool {
    let c_start = find_clause_start(left, span.start);
    let c_end = find_clause_end(left, span.end);
    let before = &left[c_start..span.start];
    let after = &left[span.end..c_end];
    before.contains(anchor) || after.contains(anchor)
}

fn parse_repair_value(
    raw_after: &str,
    allow_person_tool: bool,
    bridge_verb: Option<&str>,
) -> Option<(Option<String>, Option<String>, SlotToken, usize, bool)> {
    // Returns: (anchor, day_ref, new_token, consumed_bytes_in_raw_after, is_negated_tail)
    let end_punct = raw_after
        .find(|c: char| matches!(c, '，' | ',' | '。' | '！' | '!' | '；' | ';' | '\n'))
        .unwrap_or(raw_after.len());
    let phrase = &raw_after[..end_punct];
    let p_trimmed = phrase.trim();
    if is_incomplete_new_value(p_trimmed) {
        return None;
    }

    let lead = phrase.len() - phrase.trim_start().len();
    let mut anchor: Option<String> = None;
    let mut day_ref: Option<String> = None;
    let mut off = lead;

    // 1. Check holiday day/weekday reference first (e.g., "明天是元旦节").
    if let Some((dr, dr_len)) = strip_optional_day_ref(&phrase[lead..]) {
        day_ref = Some(dr.to_string());
        off = lead + dr_len;
        while off < phrase.len()
            && phrase[off..]
                .chars()
                .next()
                .map(|c| c.is_whitespace())
                .unwrap_or(false)
        {
            off += 1;
        }
    }

    // 2. Try direct slot token match (keeps standalone "下月"/"本月"/"上午10点" intact).
    let mut parsed_tok = try_match_slot_at(phrase, off);
    let mut consumed_end = parsed_tok
        .as_ref()
        .map(|t| t.full_span.end)
        .unwrap_or(off);

    // 3. Otherwise try stripping a static anchor prefix (e.g., "下午改成40箱", "白班180人", "广州是上午10点到").
    // Commit only when a valid slot actually follows so compound anchors ("冷链区排15人", "华南仓100箱")
    // and standalone cities ("杭州") can fall through to steps 4 / Location parsing.
    if parsed_tok.is_none() && day_ref.is_none() {
        let (anc, anc_off) = strip_optional_anchor_prefix(phrase);
        if anc.is_some() {
            if let Some(tok) = try_match_slot_at(phrase, anc_off) {
                consumed_end = tok.full_span.end;
                anchor = anc;
                off = anc_off;
                parsed_tok = Some(tok);
            }
        }
    }

    // 4. Dynamic unseen anchor fallback (e.g., "研发组12人", "水果改成40箱", "一车间25台").
    if parsed_tok.is_none() && anchor.is_none() && day_ref.is_none() {
        if let Some((dyn_anc, tok, end)) = try_extract_dynamic_anchor_slot(phrase, off) {
            anchor = Some(dyn_anc);
            parsed_tok = Some(tok);
            consumed_end = end;
        }
    }

    // Try anchored tool, city/location, or person name if no standard slot matched
    if parsed_tok.is_none() && allow_person_tool {
        let val_slice = &phrase[off..];
        if let Some(tool) = match_prefix(val_slice, KNOWN_TOOLS) {
            let t_end = off + tool.len();
            let next_ok = phrase[t_end..]
                .chars()
                .next()
                .map(|c| !c.is_ascii_alphanumeric())
                .unwrap_or(true);
            if next_ok {
                parsed_tok = Some(SlotToken {
                    family: SlotFamily::Tool,
                    full_span: off..t_end,
                    core_span: off..t_end,
                    has_meridiem: false,
                    is_decimal: false,
                    is_ordinal: false,
                    text: tool.to_string(),
                    core_text: tool.to_string(),
                    anchor: bridge_verb.map(|s| s.to_string()),
                });
                consumed_end = t_end;
            }
        } else if let Some(city) = match_prefix(val_slice, CITIES) {
            let c_end = off + city.len();
            let tail = phrase[c_end..].trim();
            if tail.is_empty()
                || matches!(tail, "出发" | "开会" | "出差" | "发货" | "发车" | "吧" | "啊")
                || REPAIR_NEGATION_TAILS.iter().any(|nt| tail.starts_with(nt))
            {
                parsed_tok = Some(SlotToken {
                    family: SlotFamily::Location,
                    full_span: off..c_end,
                    core_span: off..c_end,
                    has_meridiem: false,
                    is_decimal: false,
                    is_ordinal: false,
                    text: city.to_string(),
                    core_text: city.to_string(),
                    anchor: bridge_verb.map(|s| s.to_string()),
                });
                consumed_end = c_end;
            }
        } else {
            let mut n_end = off;
            let mut cc = 0;
            while n_end < phrase.len() && cc < 4 {
                let Some(c) = phrase[n_end..].chars().next() else {
                    break;
                };
                if ('\u{4E00}'..='\u{9FFF}').contains(&c)
                    && !matches!(c, '吧' | '啊' | '吗' | '呢' | '就' | '还' | '也' | '不' | '再')
                {
                    n_end += c.len_utf8();
                    cc += 1;
                } else {
                    break;
                }
            }
            if (2..=3).contains(&cc) && n_end == phrase.trim_end().len() {
                let name = &phrase[off..n_end];
                let is_action_word = matches!(
                    name,
                    "取消" | "推迟" | "暂停" | "改期" | "延后" | "提前" | "重做" | "重来"
                        | "忽略" | "删除" | "删掉" | "撤回" | "撤销" | "重发" | "再看" | "等等"
                        | "保留" | "算了" | "不管" | "不用" | "不要" | "可以" | "继续" | "停止"
                        | "结束" | "开始" | "修改" | "重写" | "调整" | "确认" | "待定" | "暂定"
                );
                if !is_action_word {
                    parsed_tok = Some(SlotToken {
                        family: SlotFamily::Person,
                        full_span: off..n_end,
                        core_span: off..n_end,
                        has_meridiem: false,
                        is_decimal: false,
                        is_ordinal: false,
                        text: name.to_string(),
                        core_text: name.to_string(),
                        anchor: bridge_verb.map(|s| s.to_string()),
                    });
                    consumed_end = n_end;
                }
            }
        }
    }

    let tok = parsed_tok?;
    let tail_in_phrase = &phrase[consumed_end..];
    let tail_trimmed = tail_in_phrase.trim_start();

    // Detect semantic negation of the repair itself ("后天也不行", "明天也不对").
    let is_negated_tail = REPAIR_NEGATION_TAILS
        .iter()
        .any(|nt| tail_trimmed.starts_with(nt));

    // If the repair phrase contains an echoed trailing verb like "广州是上午10点到", consume "到".
    if !is_negated_tail && anchor.is_some() && tail_trimmed == "到" {
        consumed_end = phrase.len();
    }

    Some((anchor, day_ref, tok, consumed_end, is_negated_tail))
}

fn find_visible_window(left: &str, require_holiday_fallback: bool) -> (usize, &str) {
    let trimmed = left.trim_end_matches(|c: char| is_sentence_sep(c));
    let mut s_start = trimmed
        .rfind(is_sentence_sep)
        .map(|i| i + trimmed[i..].chars().next().map(char::len_utf8).unwrap_or(1))
        .unwrap_or(0);
    // For patterns like "明天就是圣诞节了，我该准备哪些东西？哦不对，明天是元旦节",
    // expand backward across the question sentence so the holiday slot is visible.
    if require_holiday_fallback && s_start > 0 {
        let prev_trimmed = trimmed[..s_start].trim_end_matches(|c: char| is_sentence_sep(c));
        s_start = prev_trimmed
            .rfind(is_sentence_sep)
            .map(|i| i + prev_trimmed[i..].chars().next().map(char::len_utf8).unwrap_or(1))
            .unwrap_or(0);
    }
    (s_start, &left[s_start..])
}

fn select_best_candidate<'a>(
    left: &str,
    candidates: &'a [SlotToken],
    new_tok: &SlotToken,
    anchor: Option<&str>,
    day_ref: Option<&str>,
    allow_decimal: bool,
    allow_day_week_cross: bool,
) -> Option<&'a SlotToken> {
    if let Some(dr) = day_ref {
        if new_tok.family != SlotFamily::Holiday {
            return None;
        }
        let day_refs: Vec<&SlotToken> = candidates
            .iter()
            .filter(|c| c.family == SlotFamily::Day || c.family == SlotFamily::Weekday)
            .collect();
        if day_refs.len() != 1 || day_refs[0].text != dr {
            return None;
        }
    }

    let mut scored: Vec<(i32, &SlotToken)> = Vec::new();
    for cand in candidates {
        if !cand.family.compatible_with(&new_tok.family, allow_day_week_cross) {
            continue;
        }
        if cand.is_decimal && !allow_decimal {
            continue;
        }
        if cand.is_ordinal && matches!(cand.family, SlotFamily::Quantity(_)) {
            continue;
        }
        if local_clause_has_negation(left, cand.full_span.start) {
            continue;
        }
        let mut score = 10i32;
        if let Some(req_anc) = anchor {
            let static_match = cand.anchor.as_deref() == Some(req_anc);
            let clause_match = local_clause_contains_anchor(left, &cand.full_span, req_anc);
            if static_match || clause_match {
                score += 100;
            } else if cand.anchor.is_some() {
                score -= 100;
            } else {
                score -= 50;
            }
        }
        if score > 0 {
            scored.push((score, cand));
        }
    }

    if scored.is_empty() {
        return None;
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    if scored.len() >= 2 && scored[0].0 - scored[1].0 < 20 {
        // Ambiguous tie (e.g., "白班150人，夜班80人，不对，180人" or "明天、后天都行，不对，今天").
        return None;
    }
    Some(scored[0].1)
}

fn assemble_revised_with_rest(revised: &str, rest: &str) -> String {
    if rest.is_empty() {
        return revised.to_string();
    }
    let rev_ends_sent = revised
        .chars()
        .next_back()
        .map(is_sentence_sep)
        .unwrap_or(false);
    let rest_starts_dup_punct = rest
        .chars()
        .next()
        .map(|c| matches!(c, '，' | ',' | '。'))
        .unwrap_or(false);
    if rev_ends_sent && rest_starts_dup_punct {
        let first_len = rest.chars().next().unwrap().len_utf8();
        format!("{revised}{}", &rest[first_len..])
    } else {
        format!("{revised}{rest}")
    }
}

fn apply_single_slot_replace(
    left: &str,
    target: &SlotToken,
    new_tok: &SlotToken,
    strip_particle_ba: bool,
) -> (Range<usize>, String, String) {
    let use_core = target.family == SlotFamily::Time
        && target.has_meridiem
        && !new_tok.has_meridiem;
    let span = if use_core {
        target.core_span.clone()
    } else {
        target.full_span.clone()
    };
    let old_text = left[span.clone()].to_string();
    let replacement = if use_core {
        new_tok.core_text.clone()
    } else {
        new_tok.text.clone()
    };

    let prefix = &left[..span.start];
    let mut suffix = &left[span.end..];
    if strip_particle_ba && (suffix == "吧" || suffix == "啊") {
        suffix = "";
    }
    (span, old_text, format!("{prefix}{replacement}{suffix}"))
}

// ---------------------------------------------------------------------------
// Scenario 12: Whole-clause revoke, partial list removal, polarity reversal
// ---------------------------------------------------------------------------

fn try_remove_list_item(
    raw: &str,
    s1_end: usize,
    sep_len: usize,
    s2_item: &str,
    s2_rest_end: usize,
) -> Option<SelfRepairOutput> {
    let s1 = &raw[..s1_end];
    let item = s2_item
        .trim()
        .trim_start_matches("其中的")
        .trim_start_matches("其中")
        .trim_start_matches("把")
        .trim_end_matches('了')
        .trim();
    if !s1.contains('、') || item.is_empty() || item.chars().count() > 12 {
        return None;
    }
    let matches: Vec<usize> = s1.match_indices(item).map(|(p, _)| p).collect();
    if matches.len() != 1 {
        return None;
    }
    let m_start = matches[0];
    let m_end = m_start + item.len();
    let (del_start, del_end) = if s1[..m_start].ends_with('、') {
        (m_start - '、'.len_utf8(), m_end)
    } else if s1[..m_start].ends_with("以及") {
        (m_start - "以及".len(), m_end)
    } else if s1[..m_start].ends_with('和') {
        (m_start - '和'.len_utf8(), m_end)
    } else if s1[m_end..].starts_with('、') {
        (m_start, m_end + '、'.len_utf8())
    } else if s1[m_end..].starts_with("以及") {
        (m_start, m_end + "以及".len())
    } else if s1[m_end..].starts_with('和') {
        (m_start, m_end + '和'.len_utf8())
    } else {
        return None;
    };
    let removed_item = raw[del_start..del_end].to_string();
    let removed_s2 = raw[s1_end + sep_len..s2_rest_end].to_string();
    let s1_fixed = format!(
        "{}{}",
        &raw[..del_start],
        &raw[del_end..s1_end + sep_len]
    );
    let after_s2 = &raw[s2_rest_end..];
    Some(SelfRepairOutput {
        text: format!("{s1_fixed}{after_s2}"),
        edits: vec![
            AppliedEdit {
                scenario_id: 12,
                op: EditOpKind::Revoke,
                old_text: removed_item,
                new_text: String::new(),
                reason: "partial list item removed".to_string(),
            },
            AppliedEdit {
                scenario_id: 12,
                op: EditOpKind::Revoke,
                old_text: removed_s2,
                new_text: String::new(),
                reason: "consume partial revocation directive".to_string(),
            },
        ],
        deferred: false,
        needs_llm_escalation: false,
        has_repair_cue: true,
    })
}

fn is_only_keep_others_tail(s2_tail: &str) -> bool {
    let t = s2_tail.trim();
    t.is_empty()
        || t.trim_matches(|c: char| is_clause_sep(c) || c == ' ')
            .is_empty()
        || [
            "其他保留", "其余保留", "别的保留", "剩下保留", "剩下的保留",
            "其他不变", "其余不变", "其他照旧", "其余照旧", "其他照常",
            "其他继续", "其余继续",
        ]
        .iter()
        .any(|k| t.contains(k))
}

fn try_scenario_12_revocation(raw: &str, mask: &ProtectionMask) -> Option<SelfRepairOutput> {
    if mask.is_meta_preserve_utterance || mask.is_imperative_edit_command {
        return None;
    }

    // 12A. Whole-clause cancel: "<S1>。算了，这个要求取消，<S2>"
    for cancel_phrase in [
        "这个要求先取消",
        "这个需求先取消",
        "先取消这个要求",
        "先取消这个需求",
        "取消这个要求",
        "取消这个需求",
        "取消这个任务",
        "取消这个方案",
        "取消前面那个",
        "取消刚才那个",
        "这个要求取消",
        "这个需求取消",
        "这个任务取消",
        "这个方案取消",
        "这个先取消",
        "这句取消",
        "这句不要了",
        "前面那句取消",
        "前面那个取消",
        "前面说的取消",
        "刚才那句取消",
        "刚才说的取消",
        "上面那句取消",
        "上面那个取消",
        "把前面那个取消",
        "前面那句不要了",
        "前面那段不要了",
        "刚才那句不要了",
        "刚才那段不要了",
        "上面那句不要了",
        "前面的取消",
        "刚才的取消",
        "刚才那个取消",
        "这条取消",
        "这条不要了",
        "这个取消",
        "算了不做了",
        "不用做了",
        "先不做了",
        "全部取消",
        "不做了",
    ] {
        if let Some(pos) = raw.find(cancel_phrase) {
            if mask.overlaps(&(pos..pos + cancel_phrase.len())) {
                continue;
            }
            let before = &raw[..pos];
            // Must follow a sentence boundary (and optional "算了，"/"不对，"/"还是算了，").
            let sent_end = before.rfind(is_sentence_sep);
            if let Some(se) = sent_end {
                let between = before[se + before[se..].chars().next().unwrap().len_utf8()..]
                    .trim_matches(|c: char| is_pause_or_space(c));
                let valid_between = between.is_empty()
                    || matches!(between, "算了" | "还是算了" | "不对" | "等一下" | "等等");
                if valid_between {
                    let after_start = pos + cancel_phrase.len();
                    let after = raw[after_start..]
                        .trim_start_matches(|c: char| is_pause_or_space(c));
                    if !after.is_empty() {
                        let revoked = raw[..raw.len() - after.len()].to_string();
                        return Some(SelfRepairOutput {
                            text: after.to_string(),
                            edits: vec![AppliedEdit {
                                scenario_id: 12,
                                op: EditOpKind::Revoke,
                                old_text: revoked,
                                new_text: String::new(),
                                reason: "whole-clause cancellation".to_string(),
                            }],
                            deferred: false,
                            needs_llm_escalation: false,
                            has_repair_cue: true,
                        });
                    }
                }
            }
        }
    }

    // 12B-1. Partial list item removal (item-first suffix form): "...A、B、C。B不要了，其他保留。"
    for neg_suffix in [
        "先不要了", "不需要了", "不要了", "不用了", "先不要", "取消了", "划掉", "移除", "剔除",
        "删除", "去掉", "删掉", "取消",
    ] {
        if let Some(neg_pos) = raw.find(neg_suffix) {
            if mask.overlaps(&(neg_pos..neg_pos + neg_suffix.len())) {
                continue;
            }
            let before_neg = &raw[..neg_pos];
            if let Some(se) = before_neg.rfind(is_sentence_sep) {
                let sep_len = before_neg[se..].chars().next().unwrap().len_utf8();
                let s2_item = before_neg[se + sep_len..].trim();
                let after_neg = &raw[neg_pos + neg_suffix.len()..];
                let s2_rest_end = after_neg
                    .find(is_sentence_sep)
                    .map(|r| {
                        neg_pos
                            + neg_suffix.len()
                            + r
                            + after_neg[r..].chars().next().unwrap().len_utf8()
                    })
                    .unwrap_or(raw.len());
                let s2_tail = &raw[neg_pos + neg_suffix.len()..s2_rest_end];
                if is_only_keep_others_tail(s2_tail) {
                    if let Some(res) =
                        try_remove_list_item(raw, se, sep_len, s2_item, s2_rest_end)
                    {
                        return Some(res);
                    }
                }
            }
        }
    }

    // 12B-2. Partial list item removal (verb-first prefix form): "...A、B、C。去掉B，其他保留。"
    for (se, sep_ch) in raw.char_indices().filter(|(_, c)| is_sentence_sep(*c)) {
        let sep_len = sep_ch.len_utf8();
        let s2_start = se + sep_len;
        let s2_all = &raw[s2_start..];
        let s2_rest_end = s2_all
            .find(is_sentence_sep)
            .map(|r| s2_start + r + s2_all[r..].chars().next().unwrap().len_utf8())
            .unwrap_or(raw.len());
        let s2 = raw[s2_start..s2_rest_end].trim();
        for pfx in [
            "不需要", "先不要", "去掉", "删掉", "删除", "移除", "剔除", "划掉", "取消", "不要",
        ] {
            if let Some(after_pfx) = s2.strip_prefix(pfx) {
                let clause_end = after_pfx
                    .find(|c: char| is_clause_sep(c) || c == ' ')
                    .unwrap_or(after_pfx.len());
                let item = after_pfx[..clause_end]
                    .trim()
                    .trim_end_matches('了');
                let tail = &after_pfx[clause_end..];
                if is_only_keep_others_tail(tail) {
                    if let Some(res) =
                        try_remove_list_item(raw, se, sep_len, item, s2_rest_end)
                    {
                        return Some(res);
                    }
                }
            }
        }
    }

    // 12C. Polarity / intent reversal (both affirmative->negative and negative->affirmative).
    for pause_cue in ["等一下", "先等等", "等等", "先别急", "算了", "不对"] {
        let is_strict_cue = !matches!(pause_cue, "算了" | "不对");
        if let Some(p_pos) = raw.find(pause_cue) {
            if mask.overlaps(&(p_pos..p_pos + pause_cue.len())) {
                continue;
            }
            let before = &raw[..p_pos];
            let Some(se) = before.rfind(is_sentence_sep) else {
                continue;
            };
            let sep_len = before[se..].chars().next().unwrap().len_utf8();
            let between_sep_and_cue = before[se + sep_len..].trim();
            if !between_sep_and_cue.is_empty() {
                continue;
            }
            let s1 = &raw[..se];
            let after_cue = raw[p_pos + pause_cue.len()..]
                .trim_start_matches(|c: char| is_pause_or_space(c));
            if after_cue.is_empty() {
                if is_strict_cue {
                    // Incomplete streaming frame ("...。等一下，") -> DEFER!
                    return Some(SelfRepairOutput {
                        text: raw.to_string(),
                        edits: vec![AppliedEdit {
                            scenario_id: 15,
                            op: EditOpKind::Defer,
                            old_text: raw.to_string(),
                            new_text: raw.to_string(),
                            reason: "incomplete polarity reversal frame".to_string(),
                        }],
                        deferred: true,
                        needs_llm_escalation: false,
                        has_repair_cue: true,
                    });
                }
                continue;
            }
            // Affirmative -> Negative ("可以直接上线。等一下，先不要上线，还需要测试。")
            // Negative -> Affirmative ("先不要发布。算了，还是照常发布吧。")
            for (is_neg_to_aff, rev_cue) in [
                (false, "还是先不要"),
                (false, "暂时不要"),
                (false, "先不要"),
                (false, "先暂缓"),
                (false, "暂时别"),
                (false, "先别"),
                (false, "不要"),
                (false, "暂缓"),
                (false, "推迟"),
                (false, "不能"),
                (false, "不可"),
                (false, "先不"),
                (false, "不用"),
                (false, "别"),
                (true, "还是照常"),
                (true, "还是继续"),
                (true, "还是恢复"),
                (true, "照常"),
                (true, "继续"),
                (true, "恢复"),
            ] {
                if let Some(after_rev) = after_cue.strip_prefix(rev_cue) {
                    let clause_end = after_rev.find(is_clause_sep).unwrap_or(after_rev.len());
                    let action_raw = after_rev[..clause_end].trim();
                    let action = action_raw.trim_end_matches(|c: char| matches!(c, '吧' | '了'));
                    if action.chars().count() >= 2 && s1.ends_with(action) {
                        let s1_action_start = s1.len() - action.len();
                        let s1_prefix = &s1[..s1_action_start];
                        let mut trimmed_prefix = s1_prefix;
                        let modals: &[&str] = if is_neg_to_aff {
                            &[
                                "暂时不要", "先不要", "先暂停", "暂时别", "先别", "不要", "暂停",
                                "暂缓", "先不", "不能", "别", "先",
                            ]
                        } else {
                            &[
                                "可以直接", "可以马上", "可以立刻", "马上可以", "可以", "能够",
                                "应该", "打算", "准备", "计划", "照常", "继续", "能", "先", "需要",
                            ]
                        };
                        let mut matched_modal = false;
                        for m in modals {
                            if trimmed_prefix.ends_with(m) {
                                trimmed_prefix = &trimmed_prefix[..trimmed_prefix.len() - m.len()];
                                matched_modal = true;
                                break;
                            }
                        }
                        if is_neg_to_aff && !matched_modal {
                            continue;
                        }
                        let rev_phrase = &after_cue[..rev_cue.len() + clause_end];
                        let tail = &after_cue[rev_cue.len() + clause_end..];
                        let old_span_text = raw[trimmed_prefix.len()..se + sep_len].to_string();
                        let new_text = format!("{trimmed_prefix}{rev_phrase}{tail}");
                        return Some(SelfRepairOutput {
                            text: new_text,
                            edits: vec![
                                AppliedEdit {
                                    scenario_id: 12,
                                    op: EditOpKind::Replace,
                                    old_text: old_span_text,
                                    new_text: rev_phrase.to_string(),
                                    reason: "polarity reversal".to_string(),
                                },
                                AppliedEdit {
                                    scenario_id: 12,
                                    op: EditOpKind::Delete,
                                    old_text: raw[se + sep_len..raw.len() - after_cue.len()]
                                        .to_string(),
                                    new_text: String::new(),
                                    reason: "consume reversal cue".to_string(),
                                },
                            ],
                            deferred: false,
                            needs_llm_escalation: false,
                            has_repair_cue: true,
                        });
                    }
                }
            }
            if is_strict_cue {
                // Explicit reversal marker couldn't be resolved structurally -> escalate!
                return Some(SelfRepairOutput {
                    text: raw.to_string(),
                    edits: Vec::new(),
                    deferred: false,
                    needs_llm_escalation: true,
                    has_repair_cue: true,
                });
            }
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Scenario 11: Cross-sentence back-reference
// ---------------------------------------------------------------------------

fn canonicalize_backref_phrase(s: &str) -> String {
    let compact = s.trim().replace(' ', "");
    // Normalize Chinese clock times like 九点 -> 9点, 十点半 -> 10点半 for matching.
    let mut out = String::with_capacity(compact.len());
    let mut i = 0;
    while i < compact.len() {
        let Some(ch) = compact[i..].chars().next() else {
            break;
        };
        if is_zh_num_char(ch) {
            let start = i;
            let mut end = i;
            while end < compact.len() {
                let Some(c) = compact[end..].chars().next() else {
                    break;
                };
                if is_zh_num_char(c) {
                    end += c.len_utf8();
                } else {
                    break;
                }
            }
            if let Some(val) = parse_numeric_str(&compact[start..end]) {
                out.push_str(&format_canonical_num(val));
                i = end;
                continue;
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_backref_matches(haystack: &str, needle: &str, mask: &ProtectionMask) -> Vec<Range<usize>> {
    let trimmed = needle.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let exact: Vec<Range<usize>> = haystack
        .match_indices(trimmed)
        .map(|(s, _)| s..(s + trimmed.len()))
        .filter(|r| !mask.overlaps(r))
        .collect();
    if !exact.is_empty() {
        return exact;
    }

    // Fallback: Chinese <-> Arabic numeric / whitespace equivalence.
    let target_canon = canonicalize_backref_phrase(trimmed);
    let target_chars = target_canon.chars().count();
    if target_chars == 0 {
        return Vec::new();
    }
    let char_bounds: Vec<usize> = haystack
        .char_indices()
        .map(|(idx, _)| idx)
        .chain(std::iter::once(haystack.len()))
        .collect();
    let mut matches = Vec::new();
    let mut si = 0;
    while si + 1 < char_bounds.len() {
        let start = char_bounds[si];
        let mut ei = si + 1;
        while ei < char_bounds.len() && ei - si <= trimmed.chars().count() + 6 {
            let end = char_bounds[ei];
            if canonicalize_backref_phrase(&haystack[start..end]) == target_canon
                && !mask.overlaps(&(start..end))
            {
                matches.push(start..end);
                si = ei - 1;
                break;
            }
            ei += 1;
        }
        si += 1;
    }
    matches
}

fn try_scenario_11_backref(raw: &str, mask: &ProtectionMask) -> Option<SelfRepairOutput> {
    let mut hit_cue: Option<(usize, &str)> = None;
    for &cue in BACKREF_CUES {
        if let Some(pos) = raw.find(cue) {
            if !mask.overlaps(&(pos..pos + cue.len())) {
                hit_cue = Some((pos, cue));
                break;
            }
        }
    }
    let (cue_pos, cue) = hit_cue?;

    // Find start of the back-reference sentence (including optional "哦对了，" / "对了，").
    let before = &raw[..cue_pos];
    let sent_start = before
        .rfind(is_sentence_sep)
        .map(|i| i + before[i..].chars().next().map(char::len_utf8).unwrap_or(1))
        .unwrap_or(0);
    let prior_draft = &raw[..sent_start];
    if prior_draft.trim().is_empty() {
        return Some(SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: true,
            needs_llm_escalation: false,
            has_repair_cue: true,
        });
    }

    let after_cue = &raw[cue_pos + cue.len()..];
    let mut verb_pos: Option<(usize, &str)> = None;
    for v in ["改成", "改为", "换成"] {
        if let Some(p) = after_cue.find(v) {
            verb_pos = Some((p, v));
            break;
        }
    }
    let Some((v_rel, verb)) = verb_pos else {
        return Some(SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: true,
            needs_llm_escalation: false,
            has_repair_cue: true,
        });
    };

    let old_phrase = after_cue[..v_rel].trim();
    let new_rest = &after_cue[v_rel + verb.len()..];
    let new_end = new_rest
        .find(is_sentence_sep)
        .unwrap_or(new_rest.len());
    let new_phrase = new_rest[..new_end].trim();
    if old_phrase.is_empty() || new_phrase.is_empty() {
        return Some(SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: true,
            needs_llm_escalation: false,
            has_repair_cue: true,
        });
    }

    let matches = find_backref_matches(prior_draft, old_phrase, mask);
    if matches.len() != 1 {
        // Ambiguous or missing target -> strictly DEFER.
        return Some(SelfRepairOutput {
            text: raw.to_string(),
            edits: vec![AppliedEdit {
                scenario_id: 11,
                op: EditOpKind::Defer,
                old_text: old_phrase.to_string(),
                new_text: new_phrase.to_string(),
                reason: if matches.is_empty() {
                    "back-reference target not found in current draft".to_string()
                } else {
                    "ambiguous back-reference target".to_string()
                },
            }],
            deferred: true,
            needs_llm_escalation: false,
            has_repair_cue: true,
        });
    }

    let m = &matches[0];
    let matched_old = prior_draft[m.clone()].to_string();
    let trailing_after_sent = &new_rest[new_end..];
    let skip_sep = trailing_after_sent
        .chars()
        .next()
        .filter(|c| is_sentence_sep(*c))
        .map(char::len_utf8)
        .unwrap_or(0);
    let tail = &trailing_after_sent[skip_sep..];
    let consumed_sent = raw[sent_start..raw.len() - tail.len()].to_string();

    let updated_prior = format!(
        "{}{}{}",
        &prior_draft[..m.start],
        new_phrase,
        &prior_draft[m.end..]
    );
    Some(SelfRepairOutput {
        text: format!("{updated_prior}{tail}"),
        edits: vec![
            AppliedEdit {
                scenario_id: 11,
                op: EditOpKind::Replace,
                old_text: matched_old,
                new_text: new_phrase.to_string(),
                reason: "cross-sentence back-reference replace".to_string(),
            },
            AppliedEdit {
                scenario_id: 11,
                op: EditOpKind::Delete,
                old_text: consumed_sent,
                new_text: String::new(),
                reason: "consume back-reference clause".to_string(),
            },
        ],
        deferred: false,
        needs_llm_escalation: false,
        has_repair_cue: true,
    })
}

// ---------------------------------------------------------------------------
// Scenario 10: Chained multi-repairs
// ---------------------------------------------------------------------------

fn try_chained_repairs(
    raw: &str,
    mask: &ProtectionMask,
    cues: &[CueHit],
    input: &CorrectionInput<'_>,
) -> SelfRepairOutput {
    if !input.allow_chained_repairs {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: vec![AppliedEdit {
                scenario_id: 10,
                op: EditOpKind::Defer,
                old_text: raw.to_string(),
                new_text: raw.to_string(),
                reason: "chained repairs disabled by profile".to_string(),
            }],
            deferred: true,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    }

    let first_cue = &cues[0];
    let left = raw[..first_cue.full_span.start]
        .trim_end_matches(|c: char| is_pause_or_space(c));
    if left.is_empty() || is_evaluative_budui(left, first_cue) {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: false,
        };
    }

    let (win_start, visible) = find_visible_window(left, false);
    if has_conditional_in_visible(visible) {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    }

    // Parse each link segment between cue[k].bridge_end and cue[k+1].full_span.start (or raw.len()).
    let mut final_valid: Option<(Option<String>, SlotToken, usize)> = None;
    let mut last_negated = false;

    for (idx, cue) in cues.iter().enumerate() {
        let seg_start = cue.bridge_end;
        let seg_end = cues
            .get(idx + 1)
            .map(|next| next.full_span.start)
            .unwrap_or(raw.len());
        let seg = &raw[seg_start..seg_end];
        let is_last = idx + 1 == cues.len();

        let Some((anchor, _day_ref, tok, consumed, is_neg)) =
            parse_repair_value(seg, true, cue.bridge_verb.as_deref())
        else {
            if is_last {
                // Incomplete trailing chained repair (e.g. "周三，不对，周五，不对，") -> DEFER
                return SelfRepairOutput {
                    text: raw.to_string(),
                    edits: vec![AppliedEdit {
                        scenario_id: 15,
                        op: EditOpKind::Defer,
                        old_text: raw.to_string(),
                        new_text: raw.to_string(),
                        reason: "incomplete trailing chained repair".to_string(),
                    }],
                    deferred: true,
                    needs_llm_escalation: false,
                    has_repair_cue: true,
                };
            }
            return SelfRepairOutput {
                text: raw.to_string(),
                edits: Vec::new(),
                deferred: true,
                needs_llm_escalation: false,
                has_repair_cue: true,
            };
        };

        last_negated = is_neg;
        if !is_neg {
            final_valid = Some((anchor, tok, seg_start + consumed));
        }
    }

    if last_negated {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: vec![AppliedEdit {
                scenario_id: 15,
                op: EditOpKind::Revoke,
                old_text: raw.to_string(),
                new_text: raw.to_string(),
                reason: "final chained repair value was negated".to_string(),
            }],
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    }

    let Some((final_anchor, final_tok, last_val_end)) = final_valid else {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: true,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    };

    let mut cands = scan_slot_tokens(visible, mask);
    cands.extend(scan_anchored_person_or_tool(visible, mask));
    for c in &mut cands {
        c.full_span.start += win_start;
        c.full_span.end += win_start;
        c.core_span.start += win_start;
        c.core_span.end += win_start;
    }

    let Some(target) = select_best_candidate(
        left,
        &cands,
        &final_tok,
        final_anchor.as_deref(),
        None,
        input.allow_decimal_repairs,
        true,
    ) else {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: vec![AppliedEdit {
                scenario_id: 10,
                op: EditOpKind::Defer,
                old_text: raw.to_string(),
                new_text: raw.to_string(),
                reason: "chained repair target ambiguous or missing".to_string(),
            }],
            deferred: true,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    };

    let (_span, old_text, revised) =
        apply_single_slot_replace(left, target, &final_tok, false);
    let rest = &raw[last_val_end..];
    let consumed_chain = raw[left.len()..last_val_end].to_string();
    let final_text = assemble_revised_with_rest(&revised, rest);

    SelfRepairOutput {
        text: final_text,
        edits: vec![
            AppliedEdit {
                scenario_id: 10,
                op: EditOpKind::Replace,
                old_text,
                new_text: final_tok.text,
                reason: "chained multi-repair resolved to latest non-negated version".to_string(),
            },
            AppliedEdit {
                scenario_id: 10,
                op: EditOpKind::Delete,
                old_text: consumed_chain,
                new_text: String::new(),
                reason: "consume chained repair clause".to_string(),
            },
        ],
        deferred: false,
        needs_llm_escalation: false,
        has_repair_cue: true,
    }
}

/// Extracts structured repair spans for `fact_guard.rs` slot-level revocation.
pub fn extract_structured_repairs(
    raw: &str,
    _allow_chained: bool,
    allow_decimal: bool,
) -> Vec<StructuredRepair> {
    let mask = build_protection_mask(raw);
    if mask.is_meta_preserve_utterance || mask.is_imperative_edit_command {
        return Vec::new();
    }
    let cues = scan_repair_cues(raw, &mask);
    if cues.is_empty() {
        return Vec::new();
    }
    if cues.len() == 1 {
        let cue = &cues[0];
        if cue.is_chained_only {
            return Vec::new();
        }
        let left = raw[..cue.full_span.start]
            .trim_end_matches(|c: char| is_pause_or_space(c));
        if left.is_empty() || is_evaluative_budui(left, cue) {
            return Vec::new();
        }
        let after = &raw[cue.bridge_end..];
        let Some((anchor, day_ref, new_tok, consumed, is_neg)) =
            parse_repair_value(after, true, cue.bridge_verb.as_deref())
        else {
            return Vec::new();
        };
        if is_neg {
            return Vec::new();
        }
        let (win_start, visible) =
            find_visible_window(left, day_ref.is_some() || new_tok.family == SlotFamily::Holiday);
        if has_conditional_in_visible(visible) {
            return Vec::new();
        }
        let mut cands = scan_slot_tokens(visible, &mask);
        cands.extend(scan_anchored_person_or_tool(visible, &mask));
        for c in &mut cands {
            c.full_span.start += win_start;
            c.full_span.end += win_start;
            c.core_span.start += win_start;
            c.core_span.end += win_start;
        }
        let Some(target) = select_best_candidate(
            left,
            &cands,
            &new_tok,
            anchor.as_deref(),
            day_ref.as_deref(),
            allow_decimal,
            false,
        ) else {
            return Vec::new();
        };
        if target.text == new_tok.text {
            return Vec::new();
        }
        let new_span = (cue.bridge_end + new_tok.full_span.start)
            ..(cue.bridge_end + consumed.min(after.len()));
        return vec![StructuredRepair {
            marker: cue.core_cue.clone(),
            old_text: target.text.clone(),
            new_text: new_tok.text.clone(),
            old_span: target.full_span.clone(),
            new_span,
            unit_or_family: target.family.label(),
            anchor: anchor.or_else(|| target.anchor.clone()),
        }];
    }
    Vec::new()
}

fn try_unit_elided_anchor_repair(
    raw: &str,
    left: &str,
    cue: &CueHit,
    after: &str,
    mask: &ProtectionMask,
    input: &CorrectionInput<'_>,
) -> Option<SelfRepairOutput> {
    let end_punct = after
        .find(|c: char| matches!(c, '，' | ',' | '。' | '！' | '!' | '；' | ';' | '\n'))
        .unwrap_or(after.len());
    let phrase = &after[..end_punct];
    let (anc_opt, off) = {
        let (static_anc, s_off) = strip_optional_anchor_prefix(phrase);
        let static_has_num = static_anc.is_some()
            && phrase[s_off..]
                .trim_start()
                .chars()
                .next()
                .map(|c| c.is_ascii_digit() || is_zh_num_char(c))
                .unwrap_or(false);
        if static_has_num {
            (static_anc, s_off)
        } else {
            // Try dynamic 1..=4 char anchor before a bare number + optional connector.
            let char_offsets: Vec<usize> = phrase.char_indices().map(|(i, _)| i).collect();
            let mut found = (None, 0);
            for (ci, &rel) in char_offsets.iter().enumerate() {
                if ci == 0 || ci > 4 {
                    continue;
                }
                let pfx = phrase[..rel].trim();
                if pfx.is_empty() || pfx.chars().any(|c| c.is_whitespace() || is_clause_sep(c)) {
                    continue;
                }
                if pfx.chars().next_back().map(|c| c.is_ascii_digit() || is_zh_num_char(c)).unwrap_or(false) {
                    continue;
                }
                let mut clean_anc = pfx;
                let mut val_off = rel;
                let mut stripped = false;
                for &conn in ANCHOR_CONNECTORS {
                    if let Some(s) = pfx.strip_suffix(conn) {
                        if !s.is_empty() {
                            clean_anc = s;
                            stripped = true;
                            break;
                        }
                    }
                }
                if !stripped {
                    for &conn in ANCHOR_CONNECTORS {
                        if phrase[val_off..].starts_with(conn) {
                            val_off += conn.len();
                            break;
                        }
                    }
                }
                let rest_num = phrase[val_off..].trim();
                if !rest_num.is_empty()
                    && rest_num.chars().all(|c| c.is_ascii_digit() || c == '.' || is_zh_num_char(c))
                {
                    found = (Some(clean_anc.to_string()), val_off);
                    break;
                }
            }
            found
        }
    };

    let anchor = anc_opt?;
    let val_slice = phrase[off..].trim_start();
    let num_end = val_slice
        .char_indices()
        .take_while(|(_, c)| c.is_ascii_digit() || *c == '.' || is_zh_num_char(*c))
        .last()
        .map(|(idx, c)| idx + c.len_utf8())?;
    let num_str = &val_slice[..num_end];
    if num_str.contains('.') && !input.allow_decimal_repairs {
        return None;
    }
    if parse_numeric_str(num_str).is_none() {
        return None;
    }
    let tail_trimmed = val_slice[num_end..].trim_start();
    if REPAIR_NEGATION_TAILS.iter().any(|nt| tail_trimmed.starts_with(nt)) {
        return None;
    }
    if !tail_trimmed.is_empty() {
        return None;
    }

    let (win_start, visible) = find_visible_window(left, false);
    if has_conditional_in_visible(visible) {
        return None;
    }
    let mut cands = scan_slot_tokens(visible, mask);
    for c in &mut cands {
        c.full_span.start += win_start;
        c.full_span.end += win_start;
        c.core_span.start += win_start;
        c.core_span.end += win_start;
    }
    let matching: Vec<&SlotToken> = cands
        .iter()
        .filter(|c| {
            matches!(c.family, SlotFamily::Quantity(_))
                && (!c.is_decimal || input.allow_decimal_repairs)
                && !c.is_ordinal
                && !local_clause_has_negation(left, c.full_span.start)
                && (c.anchor.as_deref() == Some(anchor.as_str())
                    || local_clause_contains_anchor(left, &c.full_span, &anchor))
        })
        .collect();
    if matching.len() != 1 {
        return None;
    }

    let target = matching[0];
    let unit_suffix = UNITS
        .iter()
        .copied()
        .find(|u| target.text.ends_with(u))
        .unwrap_or("");
    if unit_suffix.is_empty() {
        return None;
    }
    let full_new = format!("{num_str}{unit_suffix}");
    if full_new == target.text {
        return None;
    }
    let old_text = target.text.clone();
    let revised = format!(
        "{}{}{}",
        &left[..target.full_span.start],
        full_new,
        &left[target.full_span.end..]
    );
    let consumed_end = cue.bridge_end + end_punct;
    let rest = &raw[consumed_end..];
    let consumed_repair_clause = raw[left.len()..consumed_end].to_string();
    Some(SelfRepairOutput {
        text: assemble_revised_with_rest(&revised, rest),
        edits: vec![
            AppliedEdit {
                scenario_id: 9,
                op: EditOpKind::Replace,
                old_text,
                new_text: full_new,
                reason: "unit-elided anchored multi-entity repair".to_string(),
            },
            AppliedEdit {
                scenario_id: 9,
                op: EditOpKind::Delete,
                old_text: consumed_repair_clause,
                new_text: String::new(),
                reason: "consume repair marker and new-value span".to_string(),
            },
        ],
        deferred: false,
        needs_llm_escalation: false,
        has_repair_cue: true,
    })
}

/// Stateless pure-Rust self-repair engine covering Scenarios 08, 09, 10, 11, 12, 15, and 16.
pub fn apply_self_repairs(raw: &str, input: &CorrectionInput<'_>) -> SelfRepairOutput {
    if raw.trim().is_empty() || raw.chars().count() > 2048 {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: false,
        };
    }

    let mask = build_protection_mask(raw);
    if mask.is_meta_preserve_utterance || mask.is_imperative_edit_command {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: false,
        };
    }

    // Scenario 12: whole-clause cancel, partial list revocation, polarity reversal
    if let Some(res) = try_scenario_12_revocation(raw, &mask) {
        return res;
    }

    // Scenario 11: cross-sentence back-reference
    if let Some(res) = try_scenario_11_backref(raw, &mask) {
        return res;
    }

    let cues = scan_repair_cues(raw, &mask);
    if cues.is_empty() {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: false,
        };
    }

    // Filter out standalone chained-only cues ("算了", "还是") when there's no primary repair cue.
    let has_primary = cues.iter().any(|c| !c.is_chained_only);
    if !has_primary {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: false,
        };
    }

    // Scenario 10 (or Scenario 15 "…也不行，还是周五吧"): 2+ repair cues
    if cues.len() >= 2 {
        return try_chained_repairs(raw, &mask, &cues, input);
    }

    // Single repair cue (Scenarios 08, 09, 15)
    let cue = &cues[0];
    if cue.is_chained_only {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: false,
        };
    }

    let prefix = &raw[..cue.full_span.start];
    let left = prefix.trim_end_matches(|c: char| is_pause_or_space(c));
    if left.is_empty() {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: false,
        };
    }

    // Guard bare "不对" directly attached to a non-unit, non-filler left context (e.g. "这个数据不对").
    if cue.core_cue == "不对"
        && !cue.has_preceding_sep
        && !cue.has_leading_filler
        && !UNITS.iter().any(|u| left.ends_with(u))
    {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: false,
        };
    }

    if is_evaluative_budui(left, cue) {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: false,
        };
    }

    let after = &raw[cue.bridge_end..];
    let Some((anchor, day_ref, new_tok, consumed, is_negated_tail)) =
        parse_repair_value(after, true, cue.bridge_verb.as_deref())
    else {
        // Strict final-frame unit-elided anchor repair (e.g. "白班150人，夜班80人，不对，白班改成180").
        // Never fires during streaming (is_final == false) or without an explicit anchor!
        if input.is_final {
            if let Some(res) = try_unit_elided_anchor_repair(raw, left, cue, after, &mask, input) {
                return res;
            }
        }
        // Incomplete streaming trailing repair (e.g., "…，不对", "…，不对，改成", "…，不对，15", "…，不对，后")
        let after_trimmed = after.trim();
        let is_streaming_incomplete = is_incomplete_trailing_after_anchor(after_trimmed);
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: if is_streaming_incomplete {
                vec![AppliedEdit {
                    scenario_id: 15,
                    op: EditOpKind::Defer,
                    old_text: raw.to_string(),
                    new_text: raw.to_string(),
                    reason: "incomplete trailing repair cue".to_string(),
                }]
            } else {
                Vec::new()
            },
            deferred: is_streaming_incomplete,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    };

    // Scenario 15C: semantic negation of the repair itself ("明天发货，不对，后天也不行")
    if is_negated_tail {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: vec![AppliedEdit {
                scenario_id: 15,
                op: EditOpKind::Revoke,
                old_text: raw.to_string(),
                new_text: raw.to_string(),
                reason: "repair value negated by following clause".to_string(),
            }],
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    }

    let (win_start, visible) =
        find_visible_window(left, day_ref.is_some() || new_tok.family == SlotFamily::Holiday);
    if has_conditional_in_visible(visible) {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    }

    let mut cands = scan_slot_tokens(visible, &mask);
    cands.extend(scan_anchored_person_or_tool(visible, &mask));
    for c in &mut cands {
        c.full_span.start += win_start;
        c.full_span.end += win_start;
        c.core_span.start += win_start;
        c.core_span.end += win_start;
    }

    let Some(target) = select_best_candidate(
        left,
        &cands,
        &new_tok,
        anchor.as_deref(),
        day_ref.as_deref(),
        input.allow_decimal_repairs,
        false,
    ) else {
        // Check whether this was a locked/decimal refusal vs genuine multi-entity ambiguity.
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: vec![AppliedEdit {
                scenario_id: 9,
                op: EditOpKind::Defer,
                old_text: raw.to_string(),
                new_text: raw.to_string(),
                reason: "target ambiguous, unit-mismatched, or protected".to_string(),
            }],
            deferred: true,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    };

    if target.text == new_tok.text {
        return SelfRepairOutput {
            text: raw.to_string(),
            edits: Vec::new(),
            deferred: false,
            needs_llm_escalation: false,
            has_repair_cue: true,
        };
    }

    let same_family_count = cands
        .iter()
        .filter(|c| c.family == new_tok.family)
        .count();
    let scenario_id = if same_family_count > 1 || anchor.is_some() {
        9
    } else {
        8
    };

    let strip_ba = cue.has_leading_filler && cue.bridge_verb.is_some();
    let (_span, old_text, revised) = apply_single_slot_replace(left, target, &new_tok, strip_ba);
    let consumed_end = cue.bridge_end + consumed;
    let rest = &raw[consumed_end..];
    let consumed_repair_clause = raw[left.len()..consumed_end].to_string();
    let final_text = assemble_revised_with_rest(&revised, rest);

    SelfRepairOutput {
        text: final_text,
        edits: vec![
            AppliedEdit {
                scenario_id,
                op: EditOpKind::Replace,
                old_text,
                new_text: new_tok.text,
                reason: if scenario_id == 9 {
                    "multi-entity localized self-repair".to_string()
                } else {
                    "single-entity self-repair".to_string()
                },
            },
            AppliedEdit {
                scenario_id,
                op: EditOpKind::Delete,
                old_text: consumed_repair_clause,
                new_text: String::new(),
                reason: "consume repair marker and new-value span".to_string(),
            },
        ],
        deferred: false,
        needs_llm_escalation: false,
        has_repair_cue: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::correction::protection::capture_relational_snapshot;
    use crate::correction::protection::verify_relational_integrity;

    fn run_lab(raw: &str, strict: bool) -> SelfRepairOutput {
        let inp = CorrectionInput::for_repair_lab(raw, true, strict);
        apply_self_repairs(raw, &inp)
    }

    fn run_full(raw: &str) -> SelfRepairOutput {
        let inp = CorrectionInput::for_dictation(raw, true, None, &[], None);
        apply_self_repairs(raw, &inp)
    }

    fn assert_with_fact_guard(raw: &str, expected: &str, strict: bool) {
        let out = run_lab(raw, strict);
        assert_eq!(out.text, expected, "input={raw}");
        let snap = capture_relational_snapshot(raw);
        let check = verify_relational_integrity(&snap, &out.text, &out.edits);
        assert!(
            check.is_ok(),
            "FactGuard rejected valid repair for {raw:?} -> {:?}: {:?}\nedits={:?}",
            out.text,
            check,
            out.edits
        );
    }

    #[test]
    fn scenario_08_single_entity_and_punctuationless() {
        assert_with_fact_guard("明天开会，不对，后天", "后天开会", true);
        assert_with_fact_guard("我叫张三，说错了，李四", "我叫李四", false);
        assert_with_fact_guard("打电话给小张，说错了，应该是小李", "打电话给小李", false);
        assert_with_fact_guard("使用 Python，不对，使用 Rust", "使用 Rust", false);
        assert_with_fact_guard("今天安排150人，不对，180人", "今天安排180人", true);
        assert_with_fact_guard("周三发货，改成周五", "周五发货", true);
        assert_with_fact_guard("下午三点发车，不对，四点", "下午四点发车", false);
        assert_with_fact_guard("明早七点，不对，七点半来接我", "明早七点半来接我", false);
        assert_with_fact_guard("本月目标93%，不对，改成95%", "本月目标95%", false);
        assert_with_fact_guard("这批是4101口，不对，4103口", "这批是4103口", false);
        assert_with_fact_guard("会议定在星期一，哦不是，星期二", "会议定在星期二", false);
        assert_with_fact_guard("清点了30件不对40件", "清点了40件", true);
        assert_with_fact_guard("大概派十个人吧哦不是派十二个人", "大概派十二个人", false);
        assert_with_fact_guard("明天安排二十人处理六百件，不对二十五人然后一起下班", "明天安排二十五人处理六百件然后一起下班", false);
        assert_with_fact_guard("再订 17 箱，噢不对，改成 19 箱，地址不变", "再订 19 箱，地址不变", false);
        assert_with_fact_guard("申请2个工位，说错了，3个工位", "申请3个工位", false);
        assert_with_fact_guard("上限是5人，不对，8人", "上限是8人", false);
        assert_with_fact_guard("我估计40件，不对，45件左右", "我估计45件左右", false);
        assert_with_fact_guard("别迟到，周日来，不对，周六", "别迟到，周六来", false);
        assert_with_fact_guard("一共38人，不对，40人就够了", "一共40人就够了", false);
        assert_with_fact_guard(
            "明天就是圣诞节了，我该准备哪些东西？哦不对，明天是元旦节",
            "明天就是元旦节了，我该准备哪些东西？",
            true,
        );
    }

    #[test]
    fn scenario_09_multi_entity_and_defer() {
        assert_with_fact_guard("明天安排150人处理800件，不对，改成180人。", "明天安排180人处理800件。", true);
        assert_with_fact_guard("明天白班150人，夜班80人，不对，白班180人", "明天白班180人，夜班80人", false);
        assert_with_fact_guard(
            "从东莞出发，上午9点到广州，下午3点到深圳，不对，广州是上午10点到",
            "从东莞出发，上午10点到广州，下午3点到深圳",
            false,
        );
        // Ambiguous -> DEFER!
        let amb = run_full("白班150人，夜班80人，不对，180人");
        assert_eq!(amb.text, "白班150人，夜班80人，不对，180人");
        assert!(amb.deferred);

        let mm = run_full("计划发20箱，不对，30件");
        assert_eq!(mm.text, "计划发20箱，不对，30件");
        assert!(mm.deferred);

        let days_amb = run_full("明天、后天都行，不对，今天");
        assert_eq!(days_amb.text, "明天、后天都行，不对，今天");
        assert!(days_amb.deferred);
    }

    #[test]
    fn scenario_10_chained_and_strict_mode() {
        // Strict round1 profile rejects chained repairs
        let strict = run_lab("周三出发，不对，周五，不对，周六", true);
        assert_eq!(strict.text, "周三出发，不对，周五，不对，周六");
        assert!(strict.deferred);

        // Full profile resolves chained repairs left-to-right
        assert_eq!(run_full("明天，不对，后天，算了，大后天开会").text, "大后天开会");
        assert_eq!(run_full("安排100人，不对120人，还是150人吧").text, "安排150人吧");
        assert_eq!(run_full("使用 Python，不对 Rust，算了还是 Python").text, "使用 Python");
        assert_eq!(run_full("预算3000元，改成4000元，不对，4500元").text, "预算4500元");
        assert_eq!(
            run_full("原来安排100人，昨天追加到120人，今天最终安排150人").text,
            "原来安排100人，昨天追加到120人，今天最终安排150人"
        );
    }

    #[test]
    fn scenario_11_cross_sentence_backref() {
        assert_eq!(
            run_full("明天上午九点召开部门会议，主要讨论新人产能爬坡的问题，所有班组长都需要参加。哦对了，刚刚说的九点改成十点。").text,
            "明天上午十点召开部门会议，主要讨论新人产能爬坡的问题，所有班组长都需要参加。"
        );
        assert_eq!(
            run_full("帮我做一个 HTML 工具，支持 Excel 导入、数据筛选和图表分析。刚刚说的 HTML 工具改成 Python 桌面工具。").text,
            "帮我做一个 Python 桌面工具，支持 Excel 导入、数据筛选和图表分析。"
        );
        // Ambiguous duplicate back-ref -> DEFER
        let amb = run_full("早上九点开会，晚上九点聚餐。刚刚说的九点改成十点。");
        assert!(amb.deferred);
        assert_eq!(amb.text, "早上九点开会，晚上九点聚餐。刚刚说的九点改成十点。");
    }

    #[test]
    fn scenario_12_revoke_partial_and_polarity() {
        let whole_raw = "帮我生成一份 Excel 表格。算了，这个要求取消，直接做 HTML 看板。";
        let whole = run_full(whole_raw);
        assert_eq!(whole.text, "直接做 HTML 看板。");
        assert!(verify_relational_integrity(&capture_relational_snapshot(whole_raw), &whole.text, &whole.edits).is_ok());

        let part_raw = "帮我做一个看板，需要趋势图、柱状图、饼图。饼图不要了，其他保留。";
        let part = run_full(part_raw);
        assert_eq!(part.text, "帮我做一个看板，需要趋势图、柱状图。");
        assert!(verify_relational_integrity(&capture_relational_snapshot(part_raw), &part.text, &part.edits).is_ok());

        let pol_raw = "这个版本可以直接上线。等一下，先不要上线，还需要测试。";
        let pol = run_full(pol_raw);
        assert_eq!(pol.text, "这个版本先不要上线，还需要测试。");
        assert!(verify_relational_integrity(&capture_relational_snapshot(pol_raw), &pol.text, &pol.edits).is_ok());
    }

    #[test]
    fn scenario_15_streaming_periods_and_semantic_negation() {
        // Continue-03 period preservation across all 3 frames!
        assert_with_fact_guard("今天修好14台，不对，16台", "今天修好16台", true);
        assert_with_fact_guard("今天修好14台，不对，16台。", "今天修好16台。", true);
        assert_with_fact_guard("今天修好14台，不对，16台。还有2台返厂。", "今天修好16台。还有2台返厂。", true);

        // Incomplete streaming frames -> DEFER
        for inc in [
            "明天安排150人处理800件，不对",
            "这次要400件，不对，改成",
            "上午派12人，不对，1",
            "下午需要3台，不对，15",
            "明天开会，不对，后",
        ] {
            let out = run_full(inc);
            assert_eq!(out.text, inc, "incomplete={inc}");
            assert!(out.deferred, "expected defer for {inc}");
        }

        // Semantic negation of repair -> REVOKE, then override
        assert_eq!(run_full("明天发货，不对，后天").text, "后天发货");
        assert_eq!(run_full("明天发货，不对，后天也不行").text, "明天发货，不对，后天也不行");
        assert_eq!(run_full("今天发车，不对，明天也不行").text, "今天发车，不对，明天也不行");
        assert_eq!(run_full("明天发货，不对，后天也不行，还是周五吧").text, "周五发货吧");
    }

    #[test]
    fn scenario_16_syntactic_traps_preserved() {
        for raw in [
            "这个数据不对，重新计算",
            "周三到货，地址不对，周四再看",
            "今天这个数不对，明天",
            "明天开会的时间不对，后天",
            "不是150人，是150件",
            "请不要把周三改为周五",
            "把按钮文字从今天改成明天",
            "保留周三，改成周五",
            "若周三发货，不对，周五",
            "例如周三上线，不对，周五",
            "请原样保留：明天上班，不对，后天",
            "这条写的是：今天排8人，不对，10人",
            "他说周三不对，周四",
            "他说“明天开会，不对，后天”",
            "项目编号A12件，不对，13件",
            "你说的对不对",
            "他问明天开会对不对，后天再答复。",
        ] {
            let out = run_full(raw);
            assert_eq!(out.text, raw, "trap modified: {raw}");
        }

        // Decimal guard respects allow_decimal_repairs
        assert_eq!(run_lab("第5天收到1.5箱，不对，2箱", true).text, "第5天收到1.5箱，不对，2箱");
        assert_eq!(run_full("第5天收到1.5箱，不对，2箱").text, "第5天收到2箱");
    }

    #[test]
    fn scenario_09_time_of_day_anchor_and_object_noun_preserved() {
        let raw = "上午准备50箱水果，下午准备30箱饮料，不对，下午改成40箱。";
        assert_with_fact_guard(raw, "上午准备50箱水果，下午准备40箱饮料。", false);

        // Object noun preserved with swapped shift anchor order
        assert_with_fact_guard(
            "早班运出20件玻璃，晚班运出35件陶瓷，不对，早班28件",
            "早班运出28件玻璃，晚班运出35件陶瓷",
            false,
        );
    }

    #[test]
    fn scenario_09_dynamic_unseen_anchors_and_ambiguous_defer() {
        assert_with_fact_guard(
            "冷链区排12人，分拣区排20人，不对，冷链区排15人",
            "冷链区排15人，分拣区排20人",
            false,
        );
        assert_with_fact_guard(
            "华东仓发80台，华南仓发60台，不对，华南仓改成75台",
            "华东仓发80台，华南仓发75台",
            false,
        );
        // Without anchor, must still DEFER!
        let amb = run_full("冷链区排12人，分拣区排20人，不对，15人");
        assert!(amb.deferred);
        assert_eq!(amb.text, "冷链区排12人，分拣区排20人，不对，15人");
    }

    #[test]
    fn scenario_15_weekday_prefixes_with_continuation_and_partial_defer() {
        let f1 = run_full("周五上线，不对，周六");
        assert_eq!(f1.text, "周六上线");
        let f2 = run_full("周五上线，不对，下周一");
        assert_eq!(f2.text, "下周一上线");
        let f3 = run_full("周五上线，不对，下周一，通知测试组");
        assert_eq!(f3.text, "下周一上线，通知测试组");

        let partial = run_full("周五上线，不对，下周");
        assert!(partial.deferred);
        assert_eq!(partial.text, "周五上线，不对，下周");

        assert_with_fact_guard("本周三评审，改为下周五，议程不变", "下周五评审，议程不变", false);
        assert_with_fact_guard("上周二发货，说错了，这周四", "这周四发货", false);
    }

    #[test]
    fn scenario_08_relative_periods_and_calendar_dates() {
        assert_eq!(run_full("本周复盘，不对，下周").text, "下周复盘");
        assert_eq!(run_full("本月结算，改为下月，通知财务").text, "下月结算，通知财务");
        assert_eq!(run_full("今年上线，说错了，明年").text, "明年上线");
        assert_eq!(run_full("5月3号开会，不对，5月5号").text, "5月5号开会");
        assert_eq!(run_full("12月20日封板，改成12月25日，别忘同步").text, "12月25日封板，别忘同步");
    }

    #[test]
    fn scenario_08_broad_units_and_person_role_anchors() {
        assert_eq!(run_full("单箱限重15公斤，不对，20公斤").text, "单箱限重20公斤");
        assert_eq!(run_full("距离园区12公里，说错了，18公里").text, "距离园区18公里");
        assert_eq!(run_full("模型显存8GB，改为12GB").text, "模型显存12GB");
        assert_eq!(run_full("打印50张，不对，80张，明天用").text, "打印80张，明天用");
        assert_eq!(run_full("发给王强，说错了，陈敏").text, "发给陈敏");
        assert_eq!(run_full("抄送给林峰，不对，应该是周涛").text, "抄送给周涛");
        assert_eq!(run_full("周五是端午节了，需要放假吗？哦不对，周五是清明节").text, "周五是清明节了，需要放假吗？");
    }

    #[test]
    fn scenario_15_anchored_streaming_sequence() {
        let f1 = run_full("白班排80人，夜班排60人，不对，白班排");
        assert!(f1.deferred);
        assert_eq!(f1.text, "白班排80人，夜班排60人，不对，白班排");

        let f2 = run_full("白班排80人，夜班排60人，不对，白班排90人");
        assert_eq!(f2.text, "白班排90人，夜班排60人");

        let f3 = run_full("白班排80人，夜班排60人，不对，白班排90人，明早交接");
        assert_eq!(f3.text, "白班排90人，夜班排60人，明早交接");
        let snap = capture_relational_snapshot("白班排80人，夜班排60人，不对，白班排90人，明早交接");
        assert!(verify_relational_integrity(&snap, &f3.text, &f3.edits).is_ok());
    }

    #[test]
    fn scenario_12_whole_cancel_variants() {
        let out = run_full("先导出十份日报。算了，前面说的取消，直接生成周报。");
        assert_eq!(out.text, "直接生成周报。");
        let out2 = run_full("安排全体加班。这个方案取消，按正常排班执行。");
        assert_eq!(out2.text, "按正常排班执行。");
    }

    #[test]
    fn scenario_12_partial_list_prefix_verb_variants() {
        let r1 = "报告需要摘要、图表、附录。去掉附录，其他保留。";
        let o1 = run_full(r1);
        assert_eq!(o1.text, "报告需要摘要、图表。");
        assert!(verify_relational_integrity(&capture_relational_snapshot(r1), &o1.text, &o1.edits).is_ok());

        let r2 = "准备苹果、香蕉、橘子。不要香蕉了，其他保留。";
        let o2 = run_full(r2);
        assert_eq!(o2.text, "准备苹果、橘子。");
        assert!(verify_relational_integrity(&capture_relational_snapshot(r2), &o2.text, &o2.edits).is_ok());
    }

    #[test]
    fn scenario_12_polarity_reversal_variants_and_escalation() {
        let r1 = "明天打算合并代码。等一下，先别合并代码，再跑一遍测试。";
        let o1 = run_full(r1);
        assert_eq!(o1.text, "明天先别合并代码，再跑一遍测试。");
        assert!(verify_relational_integrity(&capture_relational_snapshot(r1), &o1.text, &o1.edits).is_ok());

        let esc = run_full("这部分逻辑很复杂。等一下，把整体架构重新梳理一下。");
        assert!(esc.needs_llm_escalation);
        assert_eq!(esc.text, "这部分逻辑很复杂。等一下，把整体架构重新梳理一下。");
    }

    #[test]
    fn ablation_strict_flags_and_structured_repair_export() {
        let chained = "安排100人，不对120人，还是150人吧";
        assert!(run_lab(chained, true).deferred);
        assert_eq!(run_lab(chained, false).text, "安排150人吧");

        let dec = "采购2.5吨原料，不对，3吨";
        assert!(run_lab(dec, true).deferred);
        assert_eq!(run_lab(dec, false).text, "采购3吨原料");

        let sr = extract_structured_repairs("上午准备50箱水果，下午准备30箱饮料，不对，下午改成40箱。", true, true);
        assert_eq!(sr.len(), 1);
        assert_eq!(sr[0].old_text, "30箱");
        assert_eq!(sr[0].new_text, "40箱");
        assert_eq!(sr[0].anchor.as_deref(), Some("下午"));
    }

    #[test]
    fn scenario_08_locations_bare_decimals_and_apology_cues() {
        assert_eq!(run_full("从上海出发，不对，杭州").text, "从杭州出发");
        assert_eq!(run_full("飞往北京，抱歉，说错了，深圳").text, "飞往深圳");
        assert_eq!(run_full("阈值设为0.22，不对，0.18").text, "阈值设为0.18");
        assert_eq!(run_lab("阈值设为0.22，不对，0.18", true).text, "阈值设为0.22，不对，0.18");
        assert_eq!(run_full("发给王强，不好意思，记错了，应该是陈敏").text, "发给陈敏");
        assert_eq!(run_full("今天安排150人，哎呀不对是180人").text, "今天安排180人");
    }

    #[test]
    fn scenario_09_unit_elided_final_anchor_repair_only_when_final() {
        let raw = "白班150人，夜班80人，不对，白班改成180";
        let final_out = run_full(raw);
        assert_eq!(final_out.text, "白班180人，夜班80人");
        assert!(verify_relational_integrity(&capture_relational_snapshot(raw), &final_out.text, &final_out.edits).is_ok());

        // Mid-stream frame must still defer until is_final or explicit unit arrives.
        let mid_inp = CorrectionInput::for_dictation(raw, false, None, &[], None);
        let mid_out = apply_self_repairs(raw, &mid_inp);
        assert!(mid_out.deferred);
        assert_eq!(mid_out.text, raw);

        // Unanchored bare number must still defer even when is_final!
        let unanc = run_full("白班150人，夜班80人，不对，180");
        assert!(unanc.deferred);
    }

    #[test]
    fn scenario_09_extended_channel_tier_anchors() {
        assert_with_fact_guard(
            "线上预算3000元，线下预算2000元，不对，线上改成3500元",
            "线上预算3500元，线下预算2000元",
            false,
        );
        assert_with_fact_guard(
            "华东仓发120箱，华南仓发90箱，不对，华南仓100箱",
            "华东仓发120箱，华南仓发100箱",
            false,
        );
    }

    #[test]
    fn scenario_12_extended_list_and_conjunction_revocation() {
        let r1 = "报告需要趋势图、柱状图和饼图。饼图不要了，其他保留。";
        let o1 = run_full(r1);
        assert_eq!(o1.text, "报告需要趋势图、柱状图。");
        assert!(verify_relational_integrity(&capture_relational_snapshot(r1), &o1.text, &o1.edits).is_ok());

        let r2 = "准备方案书、预算表、时间表。移除预算表，其余不变。";
        let o2 = run_full(r2);
        assert_eq!(o2.text, "准备方案书、时间表。");
        assert!(verify_relational_integrity(&capture_relational_snapshot(r2), &o2.text, &o2.edits).is_ok());

        let r3 = "需要导出PDF、Excel、CSV。把CSV去掉，其他保留。";
        let o3 = run_full(r3);
        assert_eq!(o3.text, "需要导出PDF、Excel。");
    }

    #[test]
    fn scenario_12_negative_to_affirmative_polarity_reversal() {
        let r1 = "明天先不要发布。算了，还是照常发布吧。";
        let o1 = run_full(r1);
        assert_eq!(o1.text, "明天还是照常发布吧。");

        let r2 = "先暂停同步。等一下，恢复同步。";
        let o2 = run_full(r2);
        assert_eq!(o2.text, "恢复同步。");

        let r3 = "这个版本可以直接上线。等一下，先不上线，再检查一下。";
        let o3 = run_full(r3);
        assert_eq!(o3.text, "这个版本先不上线，再检查一下。");
    }
}


