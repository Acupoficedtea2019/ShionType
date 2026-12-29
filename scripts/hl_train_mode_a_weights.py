#!/usr/bin/env python3
"""
ShionType Offline Slow-Loop Trainer — Mode-A Unicode Direct-Read Linear Scorer
==============================================================================

Implements closed-form weighted Ridge Regression (zero external dependencies,
pure Python 3 stdlib — inspired by Jiayi Weng's *Beating Neural Nets with Code*):

    W = solve(X^T D X + lambda * I, X^T D Y)

Trains 4 linear scoring heads (64 weights total) over interpretable spoken-Chinese
linguistic features, quantizes every weight into 7-bit exact tenths (`[-6.4, +6.3]`,
step `0.1`), and packs all 64 weights directly into ONE line of 32 safe BMP CJK
characters (`U+4E00..=U+8DFF`, 96 bytes UTF-8 / 64 bytes UTF-16) for zero-decompression,
O(1), sub-microsecond inference in Rust (`src-tauri/src/correction/mode_a_scorer.rs`).

Heads:
  1. `ranhou_drop_w`  (16 weights -> 8 CJK chars): `然后` DROP (> 0) vs KEEP (<= 0)
  2. `yige_drop_w`    (16 weights -> 8 CJK chars): `的一个` DROP (> 0) vs KEEP (<= 0)
  3. `period_join_w`  (16 weights -> 8 CJK chars): mid-text `。` DELETE-JOIN vs KEEP
  4. `period_comma_w` (16 weights -> 8 CJK chars): mid-text `。` DOWNGRADE-TO-COMMA vs KEEP

Usage:
  python3 scripts/hl_train_mode_a_weights.py
  python3 scripts/hl_train_mode_a_weights.py --write-json src-tauri/assets/hl_lexicon_rules.json
  python3 scripts/hl_train_mode_a_weights.py --data benchmarks/hl_suite/mode_a_disfluency_train.jsonl --emit-personal /tmp/personal_weights.json --bias-shift 0.4
"""

from __future__ import annotations

import argparse
import json
import math
import pathlib
import sys
from typing import Dict, List, Sequence, Tuple

UNICODE_BASE = 0x4E00
UNICODE_RADIX = 16_384

# ---------------------------------------------------------------------------
# Feature Names (must stay 1-to-1 aligned with `mode_a_scorer.rs`)
# ---------------------------------------------------------------------------

RANHOU_FEATURE_NAMES = [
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
]

YIGE_FEATURE_NAMES = [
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
]

PERIOD_FEATURE_NAMES = [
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
]

# ---------------------------------------------------------------------------
# Shared Linguistic Sets (EXACT parity with `mode_a_scorer.rs`)
# ---------------------------------------------------------------------------

CHRONO_SEQ_MARKERS = ("先", "首先", "第一步", "第二步", "接着", "最后")
STACKED_CONJ_HEADS = (
    "并且", "而且", "但是", "不过", "所以", "或者", "因为", "因此",
    "另外", "此外", "这个并且", "这个而且",
)
TEMPORAL_OR_PARTICLE_TAILS = ("之后，", "以后，", "的时候，", "的话，", "嘛，", "吧，")
OPINION_OR_PURPOSE_HEADS = (
    "我觉得", "我认为", "我发现", "我需要", "我想", "这个", "来表达",
)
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
DOMAIN_MODIFIER_TAILS = (
    "以外", "测试", "转换", "形式", "通用", "本地", "纯代码", "目前", "这类", "那种",
)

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
MODAL_AFTER_BA = (
    "应该", "可以", "可能", "需要", "其实", "还是", "就是", "主要", "大概", "我们", "它", "我",
)
NEW_TOPIC_STARTERS = ("首先", "第一", "第二", "另外", "总之", "最后", "不过", "但是")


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


# ---------------------------------------------------------------------------
# Feature Extractors (EXACT parity with Rust `mode_a_scorer.rs`)
# ---------------------------------------------------------------------------

def has_directional_chrono_seq(sent: str, ls: int, le: int) -> bool:
    before = sent[:ls]
    after = sent[le:]
    if any(m in before for m in ("先", "首先", "第一步", "第二步", "接着")):
        return True
    if any(m in after for m in ("第二步", "接着", "最后")):
        return True
    return False


def extract_ranhou_features(
    sent: str,
    ls: int,
    le: int,
    unlocked_count: int,
    has_chrono_seq: bool,
) -> List[float]:
    before = sent[:ls]
    after = sent[le:]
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
    idiomatic_protect = (
        after.startswith("再")
        or after.startswith("呢")
        or ("没有然后" in sent)
        or ("没然后" in sent)
    )
    single_mid = (unlocked_count == 1) and (not at_sent_start)

    return [
        1.0,
        1.0 if has_chrono_seq else 0.0,
        1.0 if high_density else 0.0,
        1.0 if very_high_density else 0.0,
        1.0 if stacked_conj else 0.0,
        1.0 if after_temporal else 0.0,
        1.0 if at_sent_start else 0.0,
        1.0 if has_comma_before else 0.0,
        1.0 if has_comma_after else 0.0,
        1.0 if after_purpose else 0.0,
        1.0 if after_digit else 0.0,
        1.0 if after_action else 0.0,
        1.0 if idiomatic_protect else 0.0,
        1.0 if single_mid else 0.0,
        1.0 if (high_density and not has_chrono_seq) else 0.0,
        1.0 if (at_sent_start and has_comma_after and after_opinion) else 0.0,
    ]


def extract_yige_features(sent: str, before: str, after: str) -> List[float]:
    after_has_2plus = (
        len(after) >= 2 and (is_cjk_char(after[0]) or is_ascii_alnum(after[0]))
    )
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
    before_dig_num = bool(before) and (
        (before[-1].isascii() and before[-1].isdigit()) or before[-1] in "第几每"
    )

    return [
        1.0,
        1.0 if after_has_2plus else 0.0,
        1.0 if before_empty else 0.0,
        1.0 if partitive else 0.0,
        1.0 if concrete else 0.0,
        1.0 if possessive else 0.0,
        1.0 if abstract else 0.0,
        1.0 if model_or_latin else 0.0,
        1.0 if domain_mod else 0.0,
        1.0 if it_pronoun else 0.0,
        1.0 if multi_yige else 0.0,
        1.0 if (possessive and abstract) else 0.0,
        1.0 if after_punct_or_part else 0.0,
        1.0 if before_neg_q else 0.0,
        1.0 if before_dig_num else 0.0,
        1.0 if (possessive and not abstract) else 0.0,
    ]


def extract_period_features(before: str, after: str) -> List[float]:
    # Find start of current clause before `。`
    seps = "。！？!?;；，,\n"
    clause_start = 0
    for i in range(len(before) - 1, -1, -1):
        if before[i] in seps:
            clause_start = i + 1
            break
    clause = before[clause_start:].strip()
    clause_len = len(clause)
    after_trim = after.lstrip()

    after_starts_content = bool(after_trim) and (
        is_cjk_char(after_trim[0]) or is_ascii_alnum(after_trim[0])
    )
    before_prenominal_de = any(before.endswith(m) for m in PRENOMINAL_DE)
    before_yige_non_term = before.endswith("一个") and not any(
        before.endswith(g) for g in TERMINAL_YIGE_GUARDS
    )
    after_new_subj = any(after_trim.startswith(p) for p in NEW_SENT_SUBJ_OR_CONJ)
    after_hua = after_trim.startswith("话")
    after_cont = any(after_trim.startswith(p) for p in CONTINUATION_CONJ)
    before_short_opener = clause_len <= 5 and any(
        clause.endswith(o) for o in SHORT_OPENERS
    )
    before_topic_ba = clause_len <= 8 and clause.endswith("吧")
    after_modal_ba = any(after_trim.startswith(p) for p in MODAL_AFTER_BA)

    topic_echo = False
    for k in range(2, min(13, len(clause) + 1)):
        tail = clause[-k:]
        if after_trim.startswith(tail + "的话") or after_trim.startswith(tail + "呢"):
            topic_echo = True
            break

    clause_long = clause_len >= 9
    clause_final_marker = bool(clause) and (
        clause[-1] in "了吗呢啊呀" or (clause[-1] == "的" and not before_prenominal_de)
    )
    after_new_topic = any(after_trim.startswith(p) for p in NEW_TOPIC_STARTERS)

    return [
        1.0,
        1.0 if after_starts_content else 0.0,
        1.0 if before_prenominal_de else 0.0,
        1.0 if before_yige_non_term else 0.0,
        1.0 if after_new_subj else 0.0,
        1.0 if after_hua else 0.0,
        1.0 if after_cont else 0.0,
        1.0 if before_short_opener else 0.0,
        1.0 if before_topic_ba else 0.0,
        1.0 if after_modal_ba else 0.0,
        1.0 if topic_echo else 0.0,
        1.0 if clause_long else 0.0,
        1.0 if clause_final_marker else 0.0,
        1.0 if after_new_topic else 0.0,
        1.0 if (before_topic_ba and after_modal_ba) else 0.0,
        1.0 if (before_yige_non_term and after_starts_content and not after_new_subj) else 0.0,
    ]


# ---------------------------------------------------------------------------
# Mode-A Quantization & CJK-14bit Unicode Codec (EXACT parity with Rust)
# ---------------------------------------------------------------------------

def quantize_q7(v: float) -> int:
    q = int(round(v * 10.0))
    return max(-64, min(63, q)) + 64


def dequantize_q7(q: int) -> float:
    return (min(127, max(0, q)) - 64) / 10.0


def pack_q7_pair(a: float, b: float) -> str:
    qa = quantize_q7(a) & 0x7F
    qb = quantize_q7(b) & 0x7F
    return chr(UNICODE_BASE + ((qa << 7) | qb))


def unpack_q7_pair(ch: str) -> Tuple[float, float]:
    cp = ord(ch)
    if not (UNICODE_BASE <= cp < UNICODE_BASE + UNICODE_RADIX):
        raise ValueError(f"char {ch!r} out of SHION-U14 weight range")
    v = cp - UNICODE_BASE
    return dequantize_q7((v >> 7) & 0x7F), dequantize_q7(v & 0x7F)


def encode_q7_weights(weights: Sequence[float]) -> str:
    out = []
    for i in range(0, len(weights), 2):
        a = weights[i]
        b = weights[i + 1] if i + 1 < len(weights) else 0.0
        out.append(pack_q7_pair(a, b))
    return "".join(out)


def decode_q7_weights(s: str, count: int) -> List[float]:
    clean = [c for c in s if not c.isspace()]
    out: List[float] = []
    for ch in clean:
        a, b = unpack_q7_pair(ch)
        out.append(a)
        if len(out) < count:
            out.append(b)
        if len(out) >= count:
            break
    return out


# ---------------------------------------------------------------------------
# Zero-Dependency Weighted Closed-Form Ridge Solver:
#   (X^T D X + lambda * I_reg) w = X^T D y
# ---------------------------------------------------------------------------

def solve_linear_system(A: List[List[float]], b: List[float]) -> List[float]:
    n = len(b)
    M = [row[:] + [b[i]] for i, row in enumerate(A)]
    for col in range(n):
        # Partial pivoting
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


def fit_weighted_ridge(
    X: List[List[float]],
    y: List[float],
    sample_weights: List[float],
    lam: float,
) -> List[float]:
    d = len(X[0])
    XtX = [[0.0] * d for _ in range(d)]
    Xty = [0.0] * d
    for xi, yi, wi in zip(X, y, sample_weights):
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
        # Regularize all features; keep light regularization on bias too so it stays in q7 range.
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
    ranhou_data: List[Tuple[List[float], int, str]] = []
    yige_data: List[Tuple[List[float], int, str]] = []
    period_data: List[Tuple[List[float], int, str]] = []

    for line_no, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = line.strip()
        if not line:
            continue
        row = json.loads(line)
        if row.get("skip"):
            continue
        task = row["task"]
        sent = row["sent"]
        occ = row["occ"]
        label = int(row["label"])
        note = row.get("note", f"line {line_no}")

        if task == "ranhou":
            ls, le = find_nth_span(sent, "然后", occ)
            has_chrono = has_directional_chrono_seq(sent, ls, le)
            # Count unlocked occurrences excluding `然后再` (matching Rust loop)
            unlocked = 0
            scan = 0
            while True:
                idx = sent.find("然后", scan)
                if idx == -1:
                    break
                end = idx + len("然后")
                if not sent[end:].startswith("再"):
                    unlocked += 1
                scan = end
            feats = extract_ranhou_features(sent, ls, le, unlocked, has_chrono)
            ranhou_data.append((feats, label, f"{note} | {sent}"))
        elif task == "yige":
            ps, pe = find_nth_span(sent, "的一个", occ)
            before = sent[:ps]
            after = sent[pe:]
            feats = extract_yige_features(sent, before, after)
            yige_data.append((feats, label, f"{note} | {sent}"))
        elif task == "period":
            ps, pe = find_nth_span(sent, "。", occ)
            before = sent[:ps]
            after = sent[pe:]
            feats = extract_period_features(before, after)
            period_data.append((feats, label, f"{note} | {sent}"))
        else:
            raise ValueError(f"unknown task {task!r} on line {line_no}")

    return ranhou_data, yige_data, period_data


def train_binary_head(
    name: str,
    data: List[Tuple[List[float], int, str]],
    feature_names: List[str],
    neg_weight: float = 2.0,
    target_scale: float = 2.5,
) -> Tuple[List[float], Dict[str, object]]:
    """Grid-searches lambda & asymmetric Ridge weighting to maximize post-q7 accuracy with 0 FP."""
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
                    tp += 1
                    min_margin = min(min_margin, s)
                elif lbl == 0 and pred == 0:
                    tn += 1
                    min_margin = min(min_margin, -s)
                elif lbl == 0 and pred == 1:
                    fp += 1
                else:
                    fn += 1

            # 5-fold deterministic cross-validation (post-q7 quantization)
            cv_correct = 0
            cv_fp = 0
            for fold in range(n_folds):
                tr_X = [X[i] for i in range(len(X)) if i % n_folds != fold]
                tr_y = [y_reg[i] for i in range(len(X)) if i % n_folds != fold]
                tr_w = [1.0 if y_bin[i] == 1 else nw for i in range(len(X)) if i % n_folds != fold]
                wf = decode_q7_weights(
                    encode_q7_weights(fit_weighted_ridge(tr_X, tr_y, tr_w, lam)), len(X[0])
                )
                for i in range(len(X)):
                    if i % n_folds == fold:
                        pred = 1 if dot(X[i], wf) > 0.0 else 0
                        if pred == y_bin[i]:
                            cv_correct += 1
                        elif y_bin[i] == 0 and pred == 1:
                            cv_fp += 1

            clipped = sum(1 for v in w_cont if v < -6.4 or v > 6.3)
            # Rank: zero train FP & zero CV FP first, then best CV + train accuracy, zero clipping, widest safety margin
            key = (-fp, -cv_fp, cv_correct, tp + tn, -clipped, round(min_margin, 3), -lam)
            if best is None or key > best[0]:
                best = (key, lam, nw, w_cont, w_q, u14, tp, tn, fp, fn, cv_correct, cv_fp, min_margin)

    assert best is not None
    _, lam, nw, w_cont, w_q, u14, tp, tn, fp, fn, cv_correct, cv_fp, min_margin = best
    max_q_err = max(abs(a - b) for a, b in zip(w_cont, w_q))
    misclassified = []
    for xi, lbl, desc in data:
        s = dot(xi, w_q)
        pred = 1 if s > 0.0 else 0
        if pred != lbl:
            misclassified.append((lbl, pred, round(s, 3), desc))

    report = {
        "head": name,
        "samples": len(data),
        "lambda": lam,
        "neg_weight": nw,
        "tp": tp,
        "tn": tn,
        "fp": fp,
        "fn": fn,
        "acc": (tp + tn) / max(1, len(data)),
        "cv_acc": cv_correct / max(1, len(data)),
        "cv_fp": cv_fp,
        "min_margin": round(min_margin, 3),
        "max_quant_err": round(max_q_err, 4),
        "u14": u14,
        "weights": list(zip(feature_names, w_q)),
        "misclassified": misclassified,
    }
    return w_q, report


def eval_period_multiclass(
    period_data: List[Tuple[List[float], int, str]],
    w_join: List[float],
    w_comma: List[float],
) -> Dict[str, object]:
    correct = 0
    false_edits = 0
    errors = []
    for xi, lbl, desc in period_data:
        sj = dot(xi, w_join)
        sc = dot(xi, w_comma)
        if sj > 0.0 and sj >= sc:
            pred = 2
        elif sc > 0.0:
            pred = 1
        else:
            pred = 0
        if pred == lbl:
            correct += 1
        else:
            if lbl == 0 and pred != 0:
                false_edits += 1
            errors.append((lbl, pred, round(sj, 2), round(sc, 2), desc))
    return {
        "samples": len(period_data),
        "correct": correct,
        "acc": correct / max(1, len(period_data)),
        "false_edits_on_keep": false_edits,
        "errors": errors,
    }


def print_head_report(rep: Dict[str, object]) -> None:
    print(
        f"[{rep['head']}] n={rep['samples']} acc={rep['acc']*100:.1f}% "
        f"5fold_cv={rep['cv_acc']*100:.1f}% (cv_FP={rep['cv_fp']}) "
        f"(TP={rep['tp']} TN={rep['tn']} FP={rep['fp']} FN={rep['fn']}) "
        f"lambda={rep['lambda']} neg_w={rep['neg_weight']} "
        f"min_margin={rep['min_margin']} max_q7_err={rep['max_quant_err']} "
        f"u14=`{rep['u14']}`"
    )
    ranked = sorted(rep["weights"], key=lambda kv: abs(kv[1]), reverse=True)
    top_str = ", ".join(f"{k}={v:+.1f}" for k, v in ranked[:8] if abs(v) >= 0.1)
    print(f"   top weights: {top_str}")
    if rep["misclassified"]:
        for lbl, pred, sc, desc in rep["misclassified"]:
            print(f"   MISS lbl={lbl} pred={pred} score={sc}: {desc}")


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Train ShionType Mode-A Unicode direct-read linear weights via closed-form Ridge Regression."
    )
    parser.add_argument(
        "--data",
        type=pathlib.Path,
        default=pathlib.Path("benchmarks/hl_suite/mode_a_disfluency_train.jsonl"),
        help="Training JSONL dataset path",
    )
    parser.add_argument(
        "--write-json",
        type=pathlib.Path,
        default=None,
        help="Optionally write the trained 32-char disfluency_weights_u14 into hl_lexicon_rules.json",
    )
    parser.add_argument(
        "--emit-personal",
        type=pathlib.Path,
        default=None,
        help="Optionally emit a standalone personal overlay JSON carrying only the trained Mode-A weights",
    )
    parser.add_argument(
        "--bias-shift",
        type=float,
        default=0.0,
        help="Optional personal aggressiveness bias shift on ranhou/yige heads (e.g. +0.4 or -0.4)",
    )
    args = parser.parse_args()

    ranhou_data, yige_data, period_data = load_dataset(args.data)
    print(
        f"=== ShionType Offline Slow-Loop Ridge Trainer ===\n"
        f"dataset: {args.data} (ranhou={len(ranhou_data)}, yige={len(yige_data)}, period={len(period_data)})"
    )

    w_ranhou, rep_ranhou = train_binary_head("ranhou_drop", ranhou_data, RANHOU_FEATURE_NAMES)
    w_yige, rep_yige = train_binary_head("yige_drop", yige_data, YIGE_FEATURE_NAMES)

    # Period 3-class -> 2 One-vs-Rest heads vs KEEP=0.0
    period_join_data = [(x, 1 if lbl == 2 else 0, d) for x, lbl, d in period_data]
    period_comma_data = [(x, 1 if lbl == 1 else 0, d) for x, lbl, d in period_data]
    w_pjoin, rep_pjoin = train_binary_head("period_join", period_join_data, PERIOD_FEATURE_NAMES)
    w_pcomma, rep_pcomma = train_binary_head("period_comma", period_comma_data, PERIOD_FEATURE_NAMES)

    if args.bias_shift != 0.0:
        w_ranhou = [w_ranhou[0] + args.bias_shift] + w_ranhou[1:]
        w_yige = [w_yige[0] + args.bias_shift] + w_yige[1:]

    print_head_report(rep_ranhou)
    print_head_report(rep_yige)
    print_head_report(rep_pjoin)
    print_head_report(rep_pcomma)

    mc = eval_period_multiclass(period_data, w_pjoin, w_pcomma)
    print(
        f"[period_3class] n={mc['samples']} exact={mc['correct']}/{mc['samples']} "
        f"({mc['acc']*100:.1f}%) false_edits_on_keep={mc['false_edits_on_keep']}"
    )
    for err in mc["errors"]:
        print(f"   PERIOD MISS: {err}")

    all_64 = w_ranhou + w_yige + w_pjoin + w_pcomma
    u14_32 = encode_q7_weights(all_64)
    # Lossless round-trip assertion
    assert decode_q7_weights(u14_32, 64) == [dequantize_q7(quantize_q7(v)) for v in all_64]

    print("\n=== Mode-A Direct-Read Unicode Weight String (64 weights = 32 CJK chars) ===")
    print(f"UTF-8 bytes: {len(u14_32.encode('utf-8'))} B | UTF-16 bytes: {len(u14_32)*2} B | chars: {len(u14_32)}")
    print(f"DISFLUENCY_WEIGHTS_U14 = \"{u14_32}\"")

    if args.write_json is not None:
        doc = json.loads(args.write_json.read_text(encoding="utf-8"))
        doc["disfluency_weights_u14"] = u14_32
        args.write_json.write_text(
            json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        print(f"Updated {args.write_json} with disfluency_weights_u14.")

    if args.emit_personal is not None:
        personal = {
            "pack_version": 2,
            "pack_id": "personal-mode-a-disfluency",
            "created_at_unix": 1767016000,
            "disfluency_weights_u14": u14_32,
        }
        args.emit_personal.write_text(
            json.dumps(personal, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        print(f"Wrote personal Mode-A overlay JSON to {args.emit_personal}.")

    # Gate: exit non-zero if any false positives on training safety set
    total_fp = rep_ranhou["fp"] + rep_yige["fp"] + mc["false_edits_on_keep"]
    if total_fp > 0:
        print(f"WARNING: {total_fp} false positives detected!", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
