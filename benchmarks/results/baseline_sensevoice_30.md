# ShionType 语音识别基准评测报告 (baseline_sensevoice_30)

- **生成时间**：2026-12-18 08:44:08
- **ASR 引擎**：`sense_voice`（2-Pass 流水线双引擎（Paraformer + SenseVoice-Small · DirectML GPU），语言：`auto`）
- **端到端整理 LLM**：qwen3-1.7b-lora-v2_1-dpo-q6_k.gguf (Cuda)
- **评测样本**：30 条（总音频时长 97.2 分钟）

## 一、双层汇总成绩单

| 指标 | 数值 |
|---|---|
| Tier 1 · 纯 ASR 加权字准率（1 - TotalEdits / TotalRefTokens） | **62.65%** |
| Tier 1 · 纯 ASR 样本均准确率（1 - Avg MER） | **74.25%** (MER 25.75%) |
| Tier 1 · 尾部句召回率 (Tail Recall) | **81.71%** |
| Tier 1 · 标签泄漏率 (`<asr_text>` 等) | **0.00%** |
| Tier 1 · 复读循环异常率 | **0.00%** |
| Tier 1 · 平均实时率 (Avg RTF) | **0.066x** |
| Tier 2 · 端到端有效内容准确率（去口水词对齐 CC） | **63.47%** |
| Tier 2 · 口水词清除率 | **65.39%** |
| Tier 2 · 关键数字/术语保留率 | **86.67%** |
| Tier 2 · 长句防删截断守护通过率 | **100.00%** |
| 综合评分 (Composite Score) | **76.8 / 100** |

## 二、分时长档位 (S / M / L / XL) 表现

| 档位 | 样本数 | 总时长 | Tier 1 均准率 | 加权准率 | Tail Recall | RTF | Tier 2 准率 | 综合分 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| S | 8 | 81.3s | 87.78% | 87.34% | 92.26% | 0.082x | 76.47% | 87.4 |
| M | 8 | 297.1s | 80.85% | 78.70% | 88.24% | 0.072x | 65.49% | 82.3 |
| L | 7 | 853.8s | 61.45% | 61.37% | 70.92% | 0.076x | 55.82% | 66.1 |
| XL | 7 | 4598.0s | 64.04% | 61.47% | 72.96% | 0.031x | 53.95% | 69.0 |

## 三、逐样本明细

| ID | 档位 | 语言 | 时长 | Tier 1 准率 | Tail | RTF | Tier 2 准率 | 路径 |
|---|---|---|---:|---:|---:|---:|---:|---|
| S01_fleurs_zh_clean | S | zh | 10.4s | 95.7% | 100.0% | 0.064x | 95.7% | `quick_2pass` |
| S02_fleurs_zh_numbers | S | zh | 13.9s | 96.7% | 100.0% | 0.067x | 96.7% | `quick_2pass` |
| S03_fleurs_zh_science | S | zh | 12.9s | 96.8% | 100.0% | 0.065x | 71.0% | `quick_2pass` |
| S04_fleurs_zh_short | S | zh | 8.3s | 90.5% | 100.0% | 0.079x | 90.5% | `quick_2pass` |
| S05_ascend_code_switch_1 | S | mixed | 7.9s | 87.5% | 100.0% | 0.103x | 66.7% | `quick_2pass` |
| S06_ascend_code_switch_2 | S | mixed | 7.9s | 67.7% | 66.7% | 0.103x | 42.9% | `quick_2pass` |
| S07_wenet_fillers_1 | S | zh | 6.2s | 82.6% | 100.0% | 0.099x | 61.5% | `quick_2pass` |
| S08_wenet_fillers_2 | S | zh | 13.8s | 84.8% | 71.4% | 0.076x | 87.0% | `quick_2pass` |
| M01_fleurs_long_15s | M | zh | 15.5s | 91.1% | 100.0% | 0.065x | 80.0% | `quick_2pass` |
| M02_fleurs_long_18s | M | zh | 18.4s | 93.8% | 100.0% | 0.081x | 72.9% | `quick_2pass` |
| M03_wenet_lecture_35s | M | zh | 35.0s | 95.4% | 100.0% | 0.076x | 64.1% | `quick_2pass` |
| M04_wenet_lecture_46s | M | zh | 45.8s | 94.7% | 89.3% | 0.072x | 94.6% | `quick_2pass` |
| M05_aishell4_30s | M | zh | 31.7s | 62.3% | 82.4% | 0.068x | 24.1% | `quick_2pass` |
| M06_aishell4_52s | M | zh | 57.7s | 56.2% | 64.3% | 0.068x | 27.9% | `quick_2pass` |
| M07_ted_kaifu_35s | M | en | 37.3s | 77.7% | 86.7% | 0.073x | 75.5% | `quick_2pass` |
| M08_ted_yanglan_55s | M | en | 55.7s | 75.7% | 83.3% | 0.074x | 84.7% | `quick_2pass` |
| L01_ascend_bilingual_80s | L | mixed | 83.0s | 60.6% | 64.3% | 0.114x | 56.5% | `quick_2pass` |
| L02_aishell4_75s | L | zh | 75.0s | 76.2% | 92.9% | 0.072x | 76.6% | `quick_2pass` |
| L03_aishell4_110s | L | zh | 118.7s | 54.5% | 57.1% | 0.066x | 34.7% | `quick_2pass` |
| L04_aishell4_145s | L | zh | 143.9s | 71.8% | 60.7% | 0.070x | 59.4% | `quick_2pass` |
| L05_aishell4_175s | L | zh | 178.3s | 48.1% | 85.7% | 0.064x | 49.8% | `quick_2pass` |
| L06_ted_yanglan_90s | L | en | 91.7s | 71.1% | 78.6% | 0.076x | 68.5% | `quick_2pass` |
| L07_ted_anti_160s | L | en | 163.4s | 47.8% | 57.1% | 0.071x | 45.2% | `quick_2pass` |
| XL01_aishell4_210s | XL | zh | 217.6s | 60.0% | 96.4% | 0.031x | 55.5% | `meeting_vad` |
| XL02_aishell4_300s | XL | zh | 303.1s | 72.4% | 89.3% | 0.028x | 54.6% | `meeting_vad` |
| XL03_ted_anti_480s | XL | en | 482.3s | 62.9% | 57.1% | 0.037x | 63.0% | `meeting_vad` |
| XL04_aishell4_600s | XL | zh | 598.1s | 46.2% | 60.7% | 0.026x | 35.3% | `meeting_vad` |
| XL05_ted_kaifu_full_880s | XL | en | 880.4s | 85.8% | 100.0% | 0.037x | 75.3% | `meeting_vad` |
| XL06_aishell4_900s | XL | zh | 904.0s | 71.1% | 60.7% | 0.033x | 51.7% | `meeting_vad` |
| XL07_aishell4_1200s | XL | zh | 1212.6s | 49.9% | 46.4% | 0.028x | 42.1% | `meeting_vad` |
