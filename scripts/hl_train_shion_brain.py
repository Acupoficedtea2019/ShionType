#!/usr/bin/env python3
"""
ShionType Unified Offline Slow-Loop Ridge Trainer
=================================================

Trains ALL 6 Mode-A direct-read Unicode linear scoring heads (96 quantized weights = 48 CJK chars)
via zero-dependency closed-form weighted Ridge Regression:

    W = solve(X^T D X + lambda * I, X^T D Y)

Heads trained as readable named weights into `src-tauri/assets/shion_brain.json`
(auto-packed by `src-tauri/build.rs` into `OUT_DIR/shion_brain.bin`, with optional `.u14` export):
  1. `ranhou_drop`      (16w = 8 chars): `然后` DROP (> 0) vs KEEP (<= 0)
  2. `yige_drop`        (16w = 8 chars): `的一个` DROP (> 0) vs KEEP (<= 0)
  3. `period_join`      (16w = 8 chars): mid-text `。` DELETE-JOIN vs KEEP
  4. `period_comma`     (16w = 8 chars): mid-text `。` DOWNGRADE-TO-COMMA vs KEEP
  5. `budui_eval`       (16w = 8 chars): `不对` EVALUATIVE KEEP (> 0) vs SELF-REPAIR (<= 0)
  6. `discourse_filler` (16w = 8 chars): pause-bounded `，那个/就是/呃，` DROP (> 0) vs KEEP (<= 0)

Usage:
  python3 scripts/hl_train_shion_brain.py --write-json src-tauri/assets/shion_brain.json
  python3 scripts/hl_train_shion_brain.py --emit-personal /tmp/personal_brain.json --bias-shift 0.2
"""

from __future__ import annotations

import argparse
import json
import pathlib
import sys
from typing import Dict, List, Sequence, Tuple

UNICODE_BASE = 0x4E00
UNICODE_RADIX = 16_384

LEXICON_SCORING_FEATURES = [
    "keep_score",
    "homophone_accept_score",
    "pos_strong_weight",
    "pos_weak_weight",
    "neg_cue_weight",
    "workforce_app_bonus",
    "paiban_plan_bonus",
    "translit_base_score",
]
DEFAULT_LEXICON_SCORING_WEIGHTS = [0.0, 1.5, 2.0, 1.0, 4.0, 2.2, 0.7, 3.0]

RANHOU_FEATURES = [
    "bias", "has_chrono_seq", "high_density_ge2", "very_high_density_ge3",
    "stacked_conj", "after_temporal_or_particle", "at_sentence_start", "has_comma_before",
    "has_comma_after", "after_purpose_laibiaoda", "after_ascii_digit", "after_action_tail",
    "idiomatic_or_zai_protect", "single_mid_sentence", "high_density_no_chrono", "sent_start_comma_opinion",
]

YIGE_FEATURES = [
    "bias", "after_has_2plus_content", "before_is_empty", "before_partitive_or_superlative",
    "after_concrete_countable", "before_possessive_pronoun", "after_abstract_head", "before_model_or_latin_head",
    "before_domain_modifier", "before_it_pronoun", "multi_yige_in_sentence", "possessive_and_abstract",
    "after_punct_or_particle", "before_negation_or_question", "before_digit_or_numeral", "possessive_and_not_abstract",
]

PERIOD_FEATURES = [
    "bias", "after_starts_content", "before_prenominal_de", "before_yige_non_terminal",
    "after_new_sent_subj_or_conj", "after_starts_hua", "after_continuation_conj", "before_short_opener",
    "before_topic_ba_short", "after_modal_after_ba", "topic_echo_across_period", "clause_long_complete",
    "clause_ends_sentence_final", "after_new_topic_starter", "topic_ba_and_modal", "yige_join_safe",
]

BUDUI_FEATURES = [
    "bias", "has_leading_filler", "ends_evaluative_noun", "ends_de_shijian_or_shu",
    "ends_eval_adverb", "ends_de_verb_eval", "has_conditional_cue", "ends_where_or_how",
    "filler_overrides_eval", "local_has_digit", "local_len_le4", "local_len_ge8",
    "eval_noun_no_filler", "eval_adv_no_filler", "eval_de_verb_no_filler", "cond_no_filler",
]

DISCOURSE_FEATURES = [
    "bias", "is_pure_hesitation", "is_discourse_filler", "is_jiushi",
    "left_ends_emphasis_de", "is_multi_char_discourse", "is_nage_zhege", "right_has_content",
    "left_is_empty", "right_is_empty", "jiushi_and_emphasis_de", "pure_and_right_content",
    "discourse_safe_and_content", "left_len_ge2", "right_len_ge2", "filler_not_jiushi",
]

STACKED_CONJ_HEADS = (
    "并且", "而且", "但是", "不过", "所以", "或者", "因为", "因此",
    "另外", "此外", "这个并且", "这个而且",
)
TEMPORAL_OR_PARTICLE_TAILS = ("之后，", "以后，", "的时候，", "的话，", "嘛，", "吧，")
OPINION_OR_PURPOSE_HEADS = ("我觉得", "我认为", "我发现", "我需要", "我想", "这个", "来表达")
ACTION_TAIL_HEADS = ("都可以", "可以", "修正", "写出", "做到", "用模型", "帮我")

PARTITIVE_SUPERLATIVE_PREFIXES = (
    "其中", "唯一", "最后", "最大", "最小", "最好", "最差", "最强", "最重要", "最关键",
    "剩下", "余下", "另外", "另一", "每个", "每", "哪", "任意", "任何", "某", "第一",
    "第二", "第三", "唯独", "仅剩", "仅存", "仅有", "总共", "一共", "只有一个", "只剩",
    "还有一个", "买", "拿", "送", "挑", "选", "借", "留", "剩", "多", "少",
)
CONCRETE_COUNTABLE_NOUNS = (
    "人", "朋友", "同事", "同学", "客户", "老师", "学生", "工程师", "成员", "代表",
    "领导", "老板", "医生", "司机", "小孩", "孩子", "苹果", "杯子", "房间", "箱子",
    "包", "手机", "电脑", "耳机", "椅子", "桌子", "车", "店", "地方", "城市", "国家",
    "例子", "案例", "故事", "笑话", "愿望", "秘密", "缺点", "优点", "习惯", "爱好",
    "条件", "前提", "原因", "理由", "借口", "机会", "选择", "决定",
)
POSSESSIVE_PRONOUNS = ("我", "你", "他", "她", "咱们", "我们", "你们", "他们", "她们")
ABSTRACT_HEADS = (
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
)
MODEL_OR_LATIN_TAILS = ("B", "b", "Agent", "AI", "LLM", "Code")
DOMAIN_MODIFIER_TAILS = ("以外", "测试", "转换", "形式", "通用", "本地", "纯代码", "目前", "这类", "那种")

PRENOMINAL_DE = (
    "目前的", "现在的", "之前的", "原来的", "主要的", "具体的", "相关的", "对应的",
    "通用的", "本地的", "云端的", "纯代码的", "形式的",
)
TERMINAL_YIGE_GUARDS = (
    "只剩一个", "还剩一个", "剩一个", "最后一个", "就这一个", "只有一个", "还有一个",
    "买了一个", "加一个", "打一个", "差一个", "缺一个",
)
NEW_SENT_SUBJ_OR_CONJ = ("然后", "所以", "但是", "因为", "如果", "我", "你", "他", "这", "那")
CONTINUATION_CONJ = (
    "或者", "而且", "并且", "以及", "而是", "乃至", "来表达", "来说", "来讲", "的话",
    "说的", "指的", "讲的", "就是做到", "然后。来表达", "然后，来表达",
)
SHORT_OPENERS = (
    "我觉得", "我认为", "我发现", "我想", "比如说", "比如", "就是", "就是说", "然后",
    "并且", "而且", "或者", "但是", "不过", "因为", "所以", "其实", "另外", "首先", "其次",
)
MODAL_AFTER_BA = ("应该", "可以", "可能", "需要", "其实", "还是", "就是", "主要", "大概", "我们", "它", "我")
NEW_TOPIC_STARTERS = ("首先", "第一", "第二", "另外", "总之", "最后", "不过", "但是")

EVALUATIVE_NOUNS_BEFORE_BUDUI = (
    "数据", "这个数", "那个数", "数字", "数量", "结果", "答案", "地址", "时间", "日期", "格式",
    "写法", "说法", "方向", "公式", "逻辑", "名字", "名称", "编号", "价格", "金额", "人名",
    "位置", "路径", "代码", "参数", "条件", "状态", "信息", "内容", "版本", "记录", "选项",
    "这个", "那个", "这里", "那里",
)
EVAL_ADVERBS_BEFORE_BUDUI = ("有点", "不太", "好像", "明显", "感觉", "确实", "完全", "根本", "太")
EVAL_DE_VERBS_BEFORE_BUDUI = ("说的", "写的", "算的", "做的", "排的", "定的", "填的", "改的")
CONDITIONAL_CUES = ("如果", "假如", "要是", "倘若", "若", "一旦", "只要")

EMPHASIS_DE_BEFORE_JIUSHI = ("说的", "要的", "指的", "为的", "靠的", "怕的", "缺的", "改的", "差的", "找的")
MULTI_CHAR_DISCOURSE = ("怎么说呢", "怎么讲呢", "然后呢", "就是说", "那啥")


def is_cjk_char(ch: str) -> bool:
    cp = ord(ch)
    return (0x4E00 <= cp <= 0x9FFF) or (0x3400 <= cp <= 0x4DBF) or (0xF900 <= cp <= 0xFAFF)


def is_ascii_alnum(ch: str) -> bool:
    return ch.isascii() and ch.isalnum()


def is_possessive_before_de(before: str) -> bool:
    for p in POSSESSIVE_PRONOUNS:
        if before.endswith(p):
            prefix = before[: len(before) - len(p)]
            if not prefix or not is_cjk_char(prefix[-1]):
                return True
    return False


def has_directional_chrono_seq(sent: str, ls: int, le: int) -> bool:
    before, after = sent[:ls], sent[le:]
    if any(m in before for m in ("先", "首先", "第一步", "第二步", "接着")):
        return True
    if any(m in after for m in ("第二步", "接着", "最后")):
        return True
    return False


def extract_ranhou_features(sent: str, ls: int, le: int, unlocked_count: int, has_chrono_seq: bool) -> List[float]:
    before, after = sent[:ls], sent[le:]
    after_trim = after.lstrip("，,、 ")
    high_density = unlocked_count >= 2
    very_high_density = unlocked_count >= 3
    stacked_conj = any(after_trim.startswith(c) for c in STACKED_CONJ_HEADS)
    after_temporal = any(before.endswith(p) for p in TEMPORAL_OR_PARTICLE_TAILS)
    at_sent_start = before.strip() == ""
    has_comma_before = before.endswith(("，", ","))
    has_comma_after = after.startswith(("，", ","))
    after_opinion = any(after_trim.startswith(p) for p in OPINION_OR_PURPOSE_HEADS)
    after_purpose = after_trim.startswith("来表达")
    after_digit = bool(after_trim) and after_trim[0].isascii() and after_trim[0].isdigit()
    after_action = any(after_trim.startswith(p) for p in ACTION_TAIL_HEADS)
    idiomatic_protect = after.startswith("再") or after.startswith("呢") or ("没有然后" in sent) or ("没然后" in sent)
    single_mid = (unlocked_count == 1) and (not at_sent_start)
    return [
        1.0, float(has_chrono_seq), float(high_density), float(very_high_density),
        float(stacked_conj), float(after_temporal), float(at_sent_start), float(has_comma_before),
        float(has_comma_after), float(after_purpose), float(after_digit), float(after_action),
        float(idiomatic_protect), float(single_mid),
        float(high_density and not has_chrono_seq),
        float(at_sent_start and has_comma_after and after_opinion),
    ]


def extract_yige_features(sent: str, before: str, after: str) -> List[float]:
    after_has_2plus = len(after) >= 2 and (is_cjk_char(after[0]) or is_ascii_alnum(after[0]))
    before_empty = before.strip() == ""
    partitive = any(before.endswith(p) for p in PARTITIVE_SUPERLATIVE_PREFIXES)
    concrete = any(after.startswith(n) for n in CONCRETE_COUNTABLE_NOUNS)
    possessive = is_possessive_before_de(before)
    abstract = any(after.startswith(h) for h in ABSTRACT_HEADS)
    model_or_latin = any(before.endswith(t) for t in MODEL_OR_LATIN_TAILS)
    domain_mod = any(before.endswith(t) for t in DOMAIN_MODIFIER_TAILS)
    it_pronoun = before.endswith("它")
    multi_yige = sent.count("一个") >= 2
    after_punct_or_part = (not after) or (after[0] in "，。！？!?,；;：:的了啊吧嘛字")
    before_neg_q = before.endswith(("不是", "没有", "哪", "没"))
    before_dig_num = bool(before) and ((before[-1].isascii() and before[-1].isdigit()) or before[-1] in "第几每")
    return [
        1.0, float(after_has_2plus), float(before_empty), float(partitive),
        float(concrete), float(possessive), float(abstract), float(model_or_latin),
        float(domain_mod), float(it_pronoun), float(multi_yige), float(possessive and abstract),
        float(after_punct_or_part), float(before_neg_q), float(before_dig_num), float(possessive and not abstract),
    ]


def extract_period_features(before: str, after: str) -> List[float]:
    seps = "。！？!?;；，,\n"
    clause_start = 0
    for i in range(len(before) - 1, -1, -1):
        if before[i] in seps:
            clause_start = i + 1
            break
    clause = before[clause_start:].strip()
    clause_len = len(clause)
    after_trim = after.lstrip()
    after_starts_content = bool(after_trim) and (is_cjk_char(after_trim[0]) or is_ascii_alnum(after_trim[0]))
    before_prenominal_de = any(before.endswith(m) for m in PRENOMINAL_DE)
    before_yige_non_term = before.endswith("一个") and not any(before.endswith(g) for g in TERMINAL_YIGE_GUARDS)
    after_new_subj = any(after_trim.startswith(p) for p in NEW_SENT_SUBJ_OR_CONJ)
    after_hua = after_trim.startswith("话")
    after_cont = any(after_trim.startswith(p) for p in CONTINUATION_CONJ)
    before_short_opener = clause_len <= 5 and any(clause.endswith(o) for o in SHORT_OPENERS)
    before_topic_ba = clause_len <= 8 and clause.endswith("吧")
    after_modal_ba = any(after_trim.startswith(p) for p in MODAL_AFTER_BA)
    topic_echo = any(
        after_trim.startswith(clause[-k:] + "的话") or after_trim.startswith(clause[-k:] + "呢")
        for k in range(2, min(13, len(clause) + 1))
    )
    clause_long = clause_len >= 9
    clause_final_marker = bool(clause) and (clause[-1] in "了吗呢啊呀" or (clause[-1] == "的" and not before_prenominal_de))
    after_new_topic = any(after_trim.startswith(p) for p in NEW_TOPIC_STARTERS)
    return [
        1.0, float(after_starts_content), float(before_prenominal_de), float(before_yige_non_term),
        float(after_new_subj), float(after_hua), float(after_cont), float(before_short_opener),
        float(before_topic_ba), float(after_modal_ba), float(topic_echo), float(clause_long),
        float(clause_final_marker), float(after_new_topic),
        float(before_topic_ba and after_modal_ba),
        float(before_yige_non_term and after_starts_content and not after_new_subj),
    ]


def extract_budui_features(local: str, has_leading_filler: bool) -> List[float]:
    local = local.strip()
    ends_eval_noun = any(local.endswith(n) for n in EVALUATIVE_NOUNS_BEFORE_BUDUI)
    ends_de_shijian_shu = local.endswith("的时间") or local.endswith("的数") or (local.endswith("数") and "这个" in local)
    ends_eval_adv = any(local.endswith(a) for a in EVAL_ADVERBS_BEFORE_BUDUI)
    ends_de_verb = any(local.endswith(v) for v in EVAL_DE_VERBS_BEFORE_BUDUI)
    has_cond = any(c in local for c in CONDITIONAL_CUES)
    ends_where = local.endswith(("哪里", "哪儿", "怎么"))
    has_digit = any(ch.isdigit() for ch in local)
    llen = len(local)
    eval_any = ends_eval_noun or ends_de_shijian_shu
    return [
        1.0,
        float(has_leading_filler),
        float(ends_eval_noun),
        float(ends_de_shijian_shu),
        float(ends_eval_adv),
        float(ends_de_verb),
        float(has_cond),
        float(ends_where),
        float(has_leading_filler and (eval_any or ends_eval_adv or ends_de_verb or has_cond)),
        float(has_digit),
        float(llen <= 4),
        float(llen >= 8),
        float(eval_any and not has_leading_filler),
        float((ends_eval_adv or ends_where) and not has_leading_filler),
        float(ends_de_verb and not has_leading_filler),
        float(has_cond and not has_leading_filler),
    ]


def extract_discourse_features(left: str, filler: str, right: str, is_pure: bool) -> List[float]:
    left_t = left.strip()
    right_t = right.strip()
    is_disc = not is_pure
    is_jiushi = filler == "就是"
    left_emph = any(left_t.endswith(s) for s in EMPHASIS_DE_BEFORE_JIUSHI)
    is_multi = filler in MULTI_CHAR_DISCOURSE
    is_ng = filler in ("那个", "这个", "这个吧", "那个吧")
    right_has = bool(right_t) and (is_cjk_char(right_t[0]) or is_ascii_alnum(right_t[0]))
    return [
        1.0,
        float(is_pure),
        float(is_disc),
        float(is_jiushi),
        float(left_emph),
        float(is_multi),
        float(is_ng),
        float(right_has),
        float(len(left_t) == 0),
        float(len(right_t) == 0),
        float(is_jiushi and left_emph),
        float(is_pure and right_has),
        float(is_disc and not (is_jiushi and left_emph) and right_has),
        float(len(left_t) >= 2),
        float(len(right_t) >= 2),
        float(not is_jiushi),
    ]


def quantize_q7(v: float) -> int:
    return max(-64, min(63, int(round(v * 10.0)))) + 64


def dequantize_q7(q: int) -> float:
    return (min(127, max(0, q)) - 64) / 10.0


def encode_q7_weights(weights: Sequence[float]) -> str:
    out = []
    for i in range(0, len(weights), 2):
        qa = quantize_q7(weights[i]) & 0x7F
        qb = quantize_q7(weights[i + 1] if i + 1 < len(weights) else 0.0) & 0x7F
        out.append(chr(UNICODE_BASE + ((qa << 7) | qb)))
    return "".join(out)


def decode_q7_weights(s: str, count: int) -> List[float]:
    out: List[float] = []
    for ch in s:
        if ch.isspace():
            continue
        v = ord(ch) - UNICODE_BASE
        out.append(dequantize_q7((v >> 7) & 0x7F))
        if len(out) < count:
            out.append(dequantize_q7(v & 0x7F))
        if len(out) >= count:
            break
    return out


def solve_linear_system(A: List[List[float]], b: List[float]) -> List[float]:
    n = len(b)
    M = [row[:] + [b[i]] for i, row in enumerate(A)]
    for col in range(n):
        pivot_row = max(range(col, n), key=lambda r: abs(M[r][col]))
        if abs(M[pivot_row][col]) < 1e-12:
            raise ValueError(f"singular matrix at column {col}")
        M[col], M[pivot_row] = M[pivot_row], M[col]
        piv = M[col][col]
        for j in range(col, n + 1):
            M[col][j] /= piv
        for r in range(n):
            if r == col:
                continue
            factor = M[r][col]
            if factor == 0.0:
                continue
            for j in range(col, n + 1):
                M[r][j] -= factor * M[col][j]
    return [M[i][n] for i in range(n)]


def fit_weighted_ridge(X: List[List[float]], y: List[float], sw: List[float], lam: float) -> List[float]:
    d = len(X[0])
    XtX = [[0.0] * d for _ in range(d)]
    Xty = [0.0] * d
    for xi, yi, wi in zip(X, y, sw):
        for r in range(d):
            xr = xi[r]
            if xr == 0.0:
                continue
            wxr = wi * xr
            Xty[r] += wxr * yi
            for c in range(d):
                xc = xi[c]
                if xc != 0.0:
                    XtX[r][c] += wxr * xc
    for j in range(d):
        XtX[j][j] += lam * (0.25 if j == 0 else 1.0)
    return solve_linear_system(XtX, Xty)


def dot(a: Sequence[float], b: Sequence[float]) -> float:
    return sum(x * y for x, y in zip(a, b))


def find_nth_span(text: str, needle: str, occ: int) -> Tuple[int, int]:
    start = 0
    for k in range(occ + 1):
        idx = text.find(needle, start)
        if idx == -1:
            raise ValueError(f"occurrence {occ} of {needle!r} not found in {text!r}")
        if k == occ:
            return idx, idx + len(needle)
        start = idx + len(needle)
    raise AssertionError("unreachable")


def load_dataset(path: pathlib.Path):
    buckets: Dict[str, List[Tuple[List[float], int, str]]] = {
        "ranhou": [], "yige": [], "period": [], "budui": [], "discourse": []
    }
    for line_no, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = line.strip()
        if not line:
            continue
        row = json.loads(line)
        if row.get("skip"):
            continue
        task = row["task"]
        lbl = int(row["label"])
        note = row.get("note", f"L{line_no}")
        if task == "ranhou":
            sent, occ = row["sent"], row["occ"]
            ls, le = find_nth_span(sent, "然后", occ)
            has_chrono = has_directional_chrono_seq(sent, ls, le)
            unlocked, scan = 0, 0
            while True:
                idx = sent.find("然后", scan)
                if idx == -1:
                    break
                end = idx + len("然后")
                if not sent[end:].startswith("再"):
                    unlocked += 1
                scan = end
            buckets["ranhou"].append((extract_ranhou_features(sent, ls, le, unlocked, has_chrono), lbl, f"{note} | {sent}"))
        elif task == "yige":
            sent, occ = row["sent"], row["occ"]
            ps, pe = find_nth_span(sent, "的一个", occ)
            buckets["yige"].append((extract_yige_features(sent, sent[:ps], sent[pe:]), lbl, f"{note} | {sent}"))
        elif task == "period":
            sent, occ = row["sent"], row["occ"]
            ps, pe = find_nth_span(sent, "。", occ)
            buckets["period"].append((extract_period_features(sent[:ps], sent[pe:]), lbl, f"{note} | {sent}"))
        elif task == "budui":
            buckets["budui"].append((extract_budui_features(row["left"], bool(row["has_filler"])), lbl, f"{note} | {row['left']}不对"))
        elif task == "discourse":
            buckets["discourse"].append((
                extract_discourse_features(row["left"], row["filler"], row["right"], bool(row["is_pure"])),
                lbl,
                f"{note} | {row['left']}，{row['filler']}，{row['right']}",
            ))
        else:
            raise ValueError(f"unknown task {task!r}")
    return buckets


def train_binary_head(name: str, data, feature_names, neg_weight: float = 2.0, target_scale: float = 2.5):
    X = [x for x, _, _ in data]
    y_bin = [lbl for _, lbl, _ in data]
    y_reg = [target_scale if lbl == 1 else -target_scale for lbl in y_bin]
    best = None
    n_folds = 5
    for nw in (1.0, 1.5, neg_weight, 3.0):
        sw = [1.0 if lbl == 1 else nw for lbl in y_bin]
        for lam in (0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 4.0):
            w_cont = fit_weighted_ridge(X, y_reg, sw, lam)
            u14 = encode_q7_weights(w_cont)
            w_q = decode_q7_weights(u14, len(w_cont))
            tp = tn = fp = fn = 0
            min_margin = 1e9
            for xi, lbl in zip(X, y_bin):
                s = dot(xi, w_q)
                pred = 1 if s > 0.0 else 0
                if lbl == 1 and pred == 1:
                    tp += 1; min_margin = min(min_margin, s)
                elif lbl == 0 and pred == 0:
                    tn += 1; min_margin = min(min_margin, -s)
                elif lbl == 0 and pred == 1:
                    fp += 1
                else:
                    fn += 1
            cv_ok = cv_fp = 0
            for fold in range(n_folds):
                tr_X = [X[i] for i in range(len(X)) if i % n_folds != fold]
                tr_y = [y_reg[i] for i in range(len(X)) if i % n_folds != fold]
                tr_w = [1.0 if y_bin[i] == 1 else nw for i in range(len(X)) if i % n_folds != fold]
                wf = decode_q7_weights(encode_q7_weights(fit_weighted_ridge(tr_X, tr_y, tr_w, lam)), len(X[0]))
                for i in range(len(X)):
                    if i % n_folds == fold:
                        p = 1 if dot(X[i], wf) > 0.0 else 0
                        if p == y_bin[i]:
                            cv_ok += 1
                        elif y_bin[i] == 0 and p == 1:
                            cv_fp += 1
            clipped = sum(1 for v in w_cont if v < -6.4 or v > 6.3)
            key = (-fp, -cv_fp, cv_ok, tp + tn, -clipped, round(min_margin, 3), -lam)
            if best is None or key > best[0]:
                best = (key, lam, nw, w_cont, w_q, u14, tp, tn, fp, fn, cv_ok, cv_fp, min_margin)

    assert best is not None
    _, lam, nw, w_cont, w_q, u14, tp, tn, fp, fn, cv_ok, cv_fp, min_margin = best
    misses = [(lbl, 1 if dot(xi, w_q) > 0 else 0, round(dot(xi, w_q), 2), d)
              for xi, lbl, d in data if (1 if dot(xi, w_q) > 0 else 0) != lbl]
    rep = {
        "head": name, "samples": len(data), "lambda": lam, "neg_weight": nw,
        "tp": tp, "tn": tn, "fp": fp, "fn": fn,
        "acc": (tp + tn) / max(1, len(data)), "cv_acc": cv_ok / max(1, len(data)),
        "cv_fp": cv_fp, "min_margin": round(min_margin, 3),
        "max_quant_err": round(max(abs(a - b) for a, b in zip(w_cont, w_q)), 4),
        "u14": u14, "weights": list(zip(feature_names, w_q)), "misses": misses,
    }
    return w_q, rep


def print_rep(rep) -> None:
    print(
        f"[{rep['head']:16s}] n={rep['samples']:2d} acc={rep['acc']*100:5.1f}% "
        f"5fold_cv={rep['cv_acc']*100:5.1f}% (cv_FP={rep['cv_fp']}) "
        f"margin={rep['min_margin']:4.1f} u14=`{rep['u14']}`"
    )
    ranked = sorted(rep["weights"], key=lambda kv: abs(kv[1]), reverse=True)
    print("   top:", ", ".join(f"{k}={v:+.1f}" for k, v in ranked[:6] if abs(v) >= 0.1))
    for ms in rep["misses"]:
        print("   MISS:", ms)


def main() -> int:
    ap = argparse.ArgumentParser(description="Train all 6 ShionType Mode-A Unicode linear heads via closed-form Ridge Regression.")
    ap.add_argument("--data", type=pathlib.Path, default=pathlib.Path("benchmarks/hl_suite/shion_brain_train.jsonl"))
    ap.add_argument("--write-json", type=pathlib.Path, default=None)
    ap.add_argument("--emit-personal", type=pathlib.Path, default=None)
    ap.add_argument("--bias-shift", type=float, default=0.0)
    args = ap.parse_args()

    b = load_dataset(args.data)
    print(f"=== ShionType Unified Offline Slow-Loop Ridge Trainer ({args.data}) ===")

    w_rh, r_rh = train_binary_head("ranhou_drop", b["ranhou"], RANHOU_FEATURES)
    w_yg, r_yg = train_binary_head("yige_drop", b["yige"], YIGE_FEATURES)
    w_pj, r_pj = train_binary_head("period_join", [(x, 1 if l == 2 else 0, d) for x, l, d in b["period"]], PERIOD_FEATURES)
    w_pc, r_pc = train_binary_head("period_comma", [(x, 1 if l == 1 else 0, d) for x, l, d in b["period"]], PERIOD_FEATURES)
    w_bd, r_bd = train_binary_head("budui_eval", b["budui"], BUDUI_FEATURES)
    w_df, r_df = train_binary_head("discourse_filler", b["discourse"], DISCOURSE_FEATURES)

    if args.bias_shift != 0.0:
        w_rh = [w_rh[0] + args.bias_shift] + w_rh[1:]
        w_yg = [w_yg[0] + args.bias_shift] + w_yg[1:]

    for rep in (r_rh, r_yg, r_pj, r_pc, r_bd, r_df):
        print_rep(rep)

    def to_named(feature_names: Sequence[str], vals: Sequence[float]) -> Dict[str, float]:
        assert len(feature_names) == len(vals)
        return {name: round(float(v), 1) for name, v in zip(feature_names, vals)}

    lexicon_vals = list(DEFAULT_LEXICON_SCORING_WEIGHTS)
    if args.write_json is not None and args.write_json.exists():
        existing_doc = json.loads(args.write_json.read_text(encoding="utf-8"))
        existing_lex = existing_doc.get("weights", {}).get("lexicon_scoring")
        if isinstance(existing_lex, dict) and all(f in existing_lex for f in LEXICON_SCORING_FEATURES):
            lexicon_vals = [round(float(existing_lex[f]), 1) for f in LEXICON_SCORING_FEATURES]
        elif isinstance(existing_doc.get("weights_u14", {}).get("lexicon_scoring"), str):
            lexicon_vals = decode_q7_weights(
                existing_doc["weights_u14"]["lexicon_scoring"],
                len(LEXICON_SCORING_FEATURES),
            )

    named_weights = {
        "lexicon_scoring": to_named(LEXICON_SCORING_FEATURES, lexicon_vals),
        "ranhou_drop": to_named(RANHOU_FEATURES, w_rh),
        "yige_drop": to_named(YIGE_FEATURES, w_yg),
        "period_join": to_named(PERIOD_FEATURES, w_pj),
        "period_comma": to_named(PERIOD_FEATURES, w_pc),
        "budui_eval": to_named(BUDUI_FEATURES, w_bd),
        "discourse_filler": to_named(DISCOURSE_FEATURES, w_df),
    }

    weights_u14 = {
        "lexicon_scoring": encode_q7_weights(lexicon_vals),
        "ranhou_drop": encode_q7_weights(w_rh),
        "yige_drop": encode_q7_weights(w_yg),
        "period_join": encode_q7_weights(w_pj),
        "period_comma": encode_q7_weights(w_pc),
        "budui_eval": encode_q7_weights(w_bd),
        "discourse_filler": encode_q7_weights(w_df),
    }
    combined_6 = "".join(weights_u14[k] for k in ("ranhou_drop", "yige_drop", "period_join", "period_comma", "budui_eval", "discourse_filler"))
    print(f"\nALL 6 linear heads (96 weights = {len(combined_6)} CJK chars, {len(combined_6.encode())} B UTF-8 / {len(combined_6)*2} B UTF-16):")
    print(f"  {combined_6}")

    if args.write_json is not None:
        doc = json.loads(args.write_json.read_text(encoding="utf-8"))
        # Place readable named `weights` right after metadata header, removing opaque `weights_u14`.
        rebuilt = {}
        for k in ("pack_version", "pack_id", "created_at_unix"):
            if k in doc:
                rebuilt[k] = doc[k]
        rebuilt["weights"] = named_weights
        for k, v in doc.items():
            if k not in ("pack_version", "pack_id", "created_at_unix", "weights", "weights_u14"):
                rebuilt[k] = v
        args.write_json.write_text(json.dumps(rebuilt, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(f"Updated {args.write_json} with human-readable named weights for all 7 Mode-A heads (104 parameters).")

    if args.emit_personal is not None:
        personal = {
            "pack_version": 3,
            "pack_id": "personal-shion-brain",
            "created_at_unix": 1767023500,
            "weights": named_weights,
        }
        args.emit_personal.write_text(json.dumps(personal, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        print(f"Wrote personal Mode-A overlay JSON with named weights to {args.emit_personal}.")

    total_fp = sum(r["fp"] for r in (r_rh, r_yg, r_pj, r_pc, r_bd, r_df))
    return 1 if total_fp > 0 else 0


if __name__ == "__main__":
    raise SystemExit(main())
