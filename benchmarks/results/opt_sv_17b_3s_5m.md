# ShionType 语音识别基准评测报告 (opt_sv_17b_3s_5m)

- **生成时间**：2026-12-19 02:18:14
- **ASR 引擎**：`sense_voice`（2-Pass 流水线双引擎（Paraformer + SenseVoice-Small · DirectML GPU），语言：`auto`）
- **端到端整理 LLM**：qwen3-1.7b-lora-v2_1-dpo-q6_k.gguf (Cuda)
- **评测样本**：32 条（总音频时长 34.1 分钟）

## 一、双层汇总成绩单

| 指标 | 数值 |
|---|---|
| Tier 1 · 纯 ASR 加权字准率（1 - TotalEdits / TotalRefTokens） | **68.37%** |
| Tier 1 · 纯 ASR 样本均准确率（1 - Avg MER） | **77.16%** (MER 22.84%) |
| Tier 1 · 尾部句召回率 (Tail Recall) | **86.64%** |
| Tier 1 · 标签泄漏率 (`<asr_text>` 等) | **0.00%** |
| Tier 1 · 复读循环异常率 | **0.00%** |
| Tier 1 · 平均实时率 (Avg RTF) | **0.083x** |
| Tier 2 · 端到端有效内容准确率（去口水词对齐 CC） | **77.03%** |
| Tier 2 · 口水词清除率 | **17.40%** |
| Tier 2 · 关键数字/术语保留率 | **89.58%** |
| Tier 2 · 长句防删截断守护通过率 | **100.00%** |
| 综合评分 (Composite Score) | **81.3 / 100** |

## 二、分时长档位 (XS / S / M / L / XL / XXL) 表现

| 档位 | 样本数 | 总时长 | Tier 1 均准率 | 加权准率 | Tail Recall | RTF | Tier 2 准率 | 综合分 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| XS | 6 | 21.8s | 79.52% | 79.75% | 91.67% | 0.105x | 77.65% | 84.7 |
| S | 8 | 81.3s | 87.78% | 87.34% | 92.26% | 0.088x | 88.27% | 89.3 |
| M | 8 | 297.1s | 80.85% | 78.70% | 88.24% | 0.078x | 81.09% | 84.4 |
| L | 7 | 853.8s | 61.45% | 61.37% | 70.92% | 0.083x | 61.74% | 68.5 |
| XL | 3 | 791.8s | 70.95% | 69.51% | 94.05% | 0.035x | 70.70% | 74.5 |

## 三、逐样本明细

| ID | 档位 | 语言 | 时长 | Tier 1 准率 | Tail | RTF | Tier 2 准率 | 路径 |
|---|---|---|---:|---:|---:|---:|---:|---|
| XS01_ascend_mixed_3s | XS | mixed | 3.0s | 92.9% | 100.0% | 0.108x | 91.7% | `quick_2pass` |
| XS02_wenet_number_3s | XS | zh | 3.4s | 38.5% | 83.3% | 0.107x | 36.4% | `quick_2pass` |
| XS03_wenet_stutter_3s | XS | zh | 3.6s | 90.9% | 100.0% | 0.110x | 90.0% | `quick_2pass` |
| XS04_fleurs_clean_3s | XS | zh | 3.7s | 100.0% | 100.0% | 0.093x | 100.0% | `quick_2pass` |
| XS05_ascend_ism_4s | XS | mixed | 4.0s | 61.5% | 66.7% | 0.121x | 54.5% | `quick_2pass` |
| XS06_fleurs_clean_4s | XS | zh | 4.1s | 93.3% | 100.0% | 0.092x | 93.3% | `quick_2pass` |
| S01_fleurs_zh_clean | S | zh | 10.4s | 95.7% | 100.0% | 0.066x | 95.7% | `quick_2pass` |
| S02_fleurs_zh_numbers | S | zh | 13.9s | 96.7% | 100.0% | 0.073x | 96.7% | `quick_2pass` |
| S03_fleurs_zh_science | S | zh | 12.9s | 96.8% | 100.0% | 0.071x | 100.0% | `quick_2pass` |
| S04_fleurs_zh_short | S | zh | 8.3s | 90.5% | 100.0% | 0.084x | 90.5% | `quick_2pass` |
| S05_ascend_code_switch_1 | S | mixed | 7.9s | 87.5% | 100.0% | 0.110x | 87.5% | `quick_2pass` |
| S06_ascend_code_switch_2 | S | mixed | 7.9s | 67.7% | 66.7% | 0.109x | 64.3% | `quick_2pass` |
| S07_wenet_fillers_1 | S | zh | 6.2s | 82.6% | 100.0% | 0.108x | 84.6% | `quick_2pass` |
| S08_wenet_fillers_2 | S | zh | 13.8s | 84.8% | 71.4% | 0.080x | 87.0% | `quick_2pass` |
| M01_fleurs_long_15s | M | zh | 15.5s | 91.1% | 100.0% | 0.071x | 86.7% | `quick_2pass` |
| M02_fleurs_long_18s | M | zh | 18.4s | 93.8% | 100.0% | 0.087x | 93.8% | `quick_2pass` |
| M03_wenet_lecture_35s | M | zh | 35.0s | 95.4% | 100.0% | 0.081x | 95.1% | `quick_2pass` |
| M04_wenet_lecture_46s | M | zh | 45.8s | 94.7% | 89.3% | 0.077x | 94.6% | `quick_2pass` |
| M05_aishell4_30s | M | zh | 31.7s | 62.3% | 82.4% | 0.075x | 67.8% | `quick_2pass` |
| M06_aishell4_52s | M | zh | 57.7s | 56.2% | 64.3% | 0.072x | 55.8% | `quick_2pass` |
| M07_ted_kaifu_35s | M | en | 37.3s | 77.7% | 86.7% | 0.079x | 76.6% | `quick_2pass` |
| M08_ted_yanglan_55s | M | en | 55.7s | 75.7% | 83.3% | 0.079x | 78.4% | `quick_2pass` |
| L01_ascend_bilingual_80s | L | mixed | 83.0s | 60.6% | 64.3% | 0.122x | 61.1% | `quick_2pass` |
| L02_aishell4_75s | L | zh | 75.0s | 76.2% | 92.9% | 0.077x | 76.6% | `quick_2pass` |
| L03_aishell4_110s | L | zh | 118.7s | 54.5% | 57.1% | 0.070x | 55.3% | `quick_2pass` |
| L04_aishell4_145s | L | zh | 143.9s | 71.8% | 60.7% | 0.077x | 70.7% | `quick_2pass` |
| L05_aishell4_175s | L | zh | 178.3s | 48.1% | 85.7% | 0.069x | 43.8% | `quick_2pass` |
| L06_ted_yanglan_90s | L | en | 91.7s | 71.1% | 78.6% | 0.078x | 76.3% | `quick_2pass` |
| L07_ted_anti_160s | L | en | 163.4s | 47.8% | 57.1% | 0.090x | 48.4% | `quick_2pass` |
| XL01_aishell4_210s | XL | zh | 217.6s | 60.0% | 96.4% | 0.031x | 60.5% | `meeting_vad` |
| XL02b_ted_kaifu_270s | XL | en | 271.2s | 80.5% | 96.4% | 0.041x | 77.8% | `meeting_vad` |
| XL02_aishell4_300s | XL | zh | 303.1s | 72.4% | 89.3% | 0.031x | 73.9% | `meeting_vad` |
