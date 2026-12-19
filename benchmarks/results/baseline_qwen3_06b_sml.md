# ShionType 语音识别基准评测报告 (baseline_qwen3_06b_sml)

- **生成时间**：2026-12-18 08:48:21
- **ASR 引擎**：`qwen3_asr_06b`（2-Pass 流水线双引擎（Paraformer + Qwen3-ASR 0.6B INT8 · DirectML GPU），语言：`auto`）
- **端到端整理 LLM**：未启用（仅 Tier 1 纯 ASR）
- **评测样本**：23 条（总音频时长 20.5 分钟）

## 一、双层汇总成绩单

| 指标 | 数值 |
|---|---|
| Tier 1 · 纯 ASR 加权字准率（1 - TotalEdits / TotalRefTokens） | **77.09%** |
| Tier 1 · 纯 ASR 样本均准确率（1 - Avg MER） | **87.14%** (MER 12.86%) |
| Tier 1 · 尾部句召回率 (Tail Recall) | **92.09%** |
| Tier 1 · 标签泄漏率 (`<asr_text>` 等) | **0.00%** |
| Tier 1 · 复读循环异常率 | **0.00%** |
| Tier 1 · 平均实时率 (Avg RTF) | **0.206x** |
| 综合评分 (Composite Score) | **89.7 / 100** |

## 二、分时长档位 (S / M / L / XL) 表现

| 档位 | 样本数 | 总时长 | Tier 1 均准率 | 加权准率 | Tail Recall | RTF | Tier 2 准率 | 综合分 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| S | 8 | 81.3s | 96.78% | 96.51% | 96.43% | 0.204x | - | 97.0 |
| M | 8 | 297.1s | 88.83% | 86.36% | 95.12% | 0.215x | - | 91.5 |
| L | 7 | 853.8s | 74.20% | 71.84% | 83.67% | 0.199x | - | 79.1 |

## 三、逐样本明细

| ID | 档位 | 语言 | 时长 | Tier 1 准率 | Tail | RTF | Tier 2 准率 | 路径 |
|---|---|---|---:|---:|---:|---:|---:|---|
| S01_fleurs_zh_clean | S | zh | 10.4s | 100.0% | 100.0% | 0.188x | - | `quick_2pass` |
| S02_fleurs_zh_numbers | S | zh | 13.9s | 100.0% | 100.0% | 0.180x | - | `quick_2pass` |
| S03_fleurs_zh_science | S | zh | 12.9s | 100.0% | 100.0% | 0.140x | - | `quick_2pass` |
| S04_fleurs_zh_short | S | zh | 8.3s | 100.0% | 100.0% | 0.186x | - | `quick_2pass` |
| S05_ascend_code_switch_1 | S | mixed | 7.9s | 95.8% | 100.0% | 0.217x | - | `quick_2pass` |
| S06_ascend_code_switch_2 | S | mixed | 7.9s | 87.1% | 100.0% | 0.226x | - | `quick_2pass` |
| S07_wenet_fillers_1 | S | zh | 6.2s | 95.7% | 100.0% | 0.233x | - | `quick_2pass` |
| S08_wenet_fillers_2 | S | zh | 13.8s | 95.7% | 71.4% | 0.264x | - | `quick_2pass` |
| M01_fleurs_long_15s | M | zh | 15.5s | 95.6% | 100.0% | 0.172x | - | `quick_2pass` |
| M02_fleurs_long_18s | M | zh | 18.4s | 95.8% | 100.0% | 0.219x | - | `quick_2pass` |
| M03_wenet_lecture_35s | M | zh | 35.0s | 98.7% | 100.0% | 0.242x | - | `quick_2pass` |
| M04_wenet_lecture_46s | M | zh | 45.8s | 98.4% | 96.4% | 0.254x | - | `quick_2pass` |
| M05_aishell4_30s | M | zh | 31.7s | 75.5% | 82.4% | 0.209x | - | `quick_2pass` |
| M06_aishell4_52s | M | zh | 57.7s | 61.5% | 82.1% | 0.188x | - | `quick_2pass` |
| M07_ted_kaifu_35s | M | en | 37.3s | 91.5% | 100.0% | 0.255x | - | `quick_2pass` |
| M08_ted_yanglan_55s | M | en | 55.7s | 93.7% | 100.0% | 0.180x | - | `quick_2pass` |
| L01_ascend_bilingual_80s | L | mixed | 83.0s | 80.7% | 96.4% | 0.205x | - | `quick_2pass` |
| L02_aishell4_75s | L | zh | 75.0s | 75.7% | 85.7% | 0.193x | - | `quick_2pass` |
| L03_aishell4_110s | L | zh | 118.7s | 60.1% | 75.0% | 0.197x | - | `quick_2pass` |
| L04_aishell4_145s | L | zh | 143.9s | 74.3% | 57.1% | 0.186x | - | `quick_2pass` |
| L05_aishell4_175s | L | zh | 178.3s | 55.4% | 85.7% | 0.167x | - | `quick_2pass` |
| L06_ted_yanglan_90s | L | en | 91.7s | 90.5% | 89.3% | 0.209x | - | `quick_2pass` |
| L07_ted_anti_160s | L | en | 163.4s | 82.7% | 96.4% | 0.236x | - | `quick_2pass` |
