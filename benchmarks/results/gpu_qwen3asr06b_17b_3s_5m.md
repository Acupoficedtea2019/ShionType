# ShionType 语音识别基准评测报告 (gpu_qwen3asr06b_17b_3s_5m)

- **生成时间**：2026-12-19 12:16:28
- **ASR 引擎**：`qwen3_asr_06b`（2-Pass 流水线双引擎（Paraformer + Qwen3-ASR 0.6B GGUF · CUDA GPU），语言：`auto`）
- **端到端整理 LLM**：qwen3-1.7b-lora-v2_1-dpo-q6_k.gguf (Cuda)
- **评测样本**：32 条（总音频时长 34.1 分钟）

## 一、双层汇总成绩单

| 指标 | 数值 |
|---|---|
| Tier 1 · 纯 ASR 加权字准率（1 - TotalEdits / TotalRefTokens） | **81.36%** |
| Tier 1 · 纯 ASR 样本均准确率（1 - Avg MER） | **88.39%** (MER 11.61%) |
| Tier 1 · 尾部句召回率 (Tail Recall) | **92.71%** |
| Tier 1 · 标签泄漏率 (`<asr_text>` 等) | **0.00%** |
| Tier 1 · 复读循环异常率 | **0.00%** |
| Tier 1 · 平均实时率 (Avg RTF) | **0.087x** |
| Tier 2 · 端到端有效内容准确率（去口水词对齐 CC） | **86.44%** |
| Tier 2 · 口水词清除率 | **44.02%** |
| Tier 2 · 关键数字/术语保留率 | **82.03%** |
| Tier 2 · 长句防删截断守护通过率 | **100.00%** |
| 综合评分 (Composite Score) | **88.3 / 100** |

## 二、分时长档位 (XS / S / M / L / XL / XXL) 表现

| 档位 | 样本数 | 总时长 | Tier 1 均准率 | 加权准率 | Tail Recall | RTF | Tier 2 准率 | 综合分 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| XS | 6 | 21.8s | 88.49% | 88.61% | 91.67% | 0.112x | 86.74% | 89.3 |
| S | 8 | 81.3s | 95.96% | 95.20% | 96.43% | 0.090x | 94.37% | 94.6 |
| M | 8 | 297.1s | 92.10% | 90.56% | 94.96% | 0.086x | 90.78% | 90.5 |
| L | 7 | 853.8s | 77.93% | 76.50% | 85.20% | 0.090x | 75.79% | 81.5 |
| XL | 3 | 791.8s | 82.51% | 81.27% | 96.43% | 0.024x | 77.90% | 79.1 |

## 三、逐样本明细

| ID | 档位 | 语言 | 时长 | Tier 1 准率 | Tail | RTF | Tier 2 准率 | 路径 |
|---|---|---|---:|---:|---:|---:|---:|---|
| XS01_ascend_mixed_3s | XS | mixed | 3.0s | 92.9% | 100.0% | 0.140x | 91.7% | `quick_2pass` |
| XS02_wenet_number_3s | XS | zh | 3.4s | 84.6% | 100.0% | 0.113x | 81.8% | `quick_2pass` |
| XS03_wenet_stutter_3s | XS | zh | 3.6s | 90.9% | 100.0% | 0.111x | 90.0% | `quick_2pass` |
| XS04_fleurs_clean_3s | XS | zh | 3.7s | 100.0% | 100.0% | 0.093x | 100.0% | `quick_2pass` |
| XS05_ascend_ism_4s | XS | mixed | 4.0s | 69.2% | 50.0% | 0.120x | 63.6% | `quick_2pass` |
| XS06_fleurs_clean_4s | XS | zh | 4.1s | 93.3% | 100.0% | 0.093x | 93.3% | `quick_2pass` |
| S01_fleurs_zh_clean | S | zh | 10.4s | 100.0% | 100.0% | 0.086x | 100.0% | `quick_2pass` |
| S02_fleurs_zh_numbers | S | zh | 13.9s | 100.0% | 100.0% | 0.086x | 100.0% | `quick_2pass` |
| S03_fleurs_zh_science | S | zh | 12.9s | 100.0% | 100.0% | 0.076x | 100.0% | `quick_2pass` |
| S04_fleurs_zh_short | S | zh | 8.3s | 100.0% | 100.0% | 0.078x | 100.0% | `quick_2pass` |
| S05_ascend_code_switch_1 | S | mixed | 7.9s | 95.8% | 100.0% | 0.096x | 95.8% | `quick_2pass` |
| S06_ascend_code_switch_2 | S | mixed | 7.9s | 87.1% | 100.0% | 0.103x | 67.9% | `quick_2pass` |
| S07_wenet_fillers_1 | S | zh | 6.2s | 95.7% | 100.0% | 0.100x | 100.0% | `quick_2pass` |
| S08_wenet_fillers_2 | S | zh | 13.8s | 89.1% | 71.4% | 0.099x | 91.3% | `quick_2pass` |
| M01_fleurs_long_15s | M | zh | 15.5s | 97.8% | 100.0% | 0.082x | 97.8% | `quick_2pass` |
| M02_fleurs_long_18s | M | zh | 18.4s | 95.8% | 100.0% | 0.078x | 95.8% | `quick_2pass` |
| M03_wenet_lecture_35s | M | zh | 35.0s | 98.7% | 100.0% | 0.097x | 98.6% | `quick_2pass` |
| M04_wenet_lecture_46s | M | zh | 45.8s | 97.9% | 96.4% | 0.094x | 93.5% | `quick_2pass` |
| M05_aishell4_30s | M | zh | 31.7s | 84.9% | 88.2% | 0.084x | 89.7% | `quick_2pass` |
| M06_aishell4_52s | M | zh | 57.7s | 75.5% | 75.0% | 0.079x | 68.6% | `quick_2pass` |
| M07_ted_kaifu_35s | M | en | 37.3s | 92.6% | 100.0% | 0.089x | 90.4% | `quick_2pass` |
| M08_ted_yanglan_55s | M | en | 55.7s | 93.7% | 100.0% | 0.087x | 91.9% | `quick_2pass` |
| L01_ascend_bilingual_80s | L | mixed | 83.0s | 80.3% | 96.4% | 0.091x | 81.8% | `quick_2pass` |
| L02_aishell4_75s | L | zh | 75.0s | 85.5% | 92.9% | 0.087x | 81.1% | `quick_2pass` |
| L03_aishell4_110s | L | zh | 118.7s | 66.8% | 89.3% | 0.084x | 62.5% | `quick_2pass` |
| L04_aishell4_145s | L | zh | 143.9s | 78.8% | 60.7% | 0.081x | 74.6% | `quick_2pass` |
| L05_aishell4_175s | L | zh | 178.3s | 63.8% | 78.6% | 0.107x | 63.3% | `quick_2pass` |
| L06_ted_yanglan_90s | L | en | 91.7s | 90.5% | 89.3% | 0.090x | 89.7% | `quick_2pass` |
| L07_ted_anti_160s | L | en | 163.4s | 79.8% | 89.3% | 0.092x | 77.6% | `quick_2pass` |
| XL01_aishell4_210s | XL | zh | 217.6s | 72.9% | 96.4% | 0.026x | 67.0% | `meeting_vad` |
| XL02b_ted_kaifu_270s | XL | en | 271.2s | 90.8% | 100.0% | 0.025x | 90.1% | `meeting_vad` |
| XL02_aishell4_300s | XL | zh | 303.1s | 83.9% | 92.9% | 0.021x | 76.6% | `meeting_vad` |
