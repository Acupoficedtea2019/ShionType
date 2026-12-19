# ShionType 语音识别基准评测报告 (opt_qwen3asr06b_e2e_3s_5m)

- **生成时间**：2026-12-19 02:32:35
- **ASR 引擎**：`qwen3_asr_06b`（2-Pass 流水线双引擎（Paraformer + Qwen3-ASR 0.6B INT8 · DirectML GPU），语言：`auto`）
- **端到端整理 LLM**：qwen3-1.7b-lora-v2_1-dpo-q6_k.gguf (Cuda)
- **评测样本**：32 条（总音频时长 34.1 分钟）

## 一、双层汇总成绩单

| 指标 | 数值 |
|---|---|
| Tier 1 · 纯 ASR 加权字准率（1 - TotalEdits / TotalRefTokens） | **75.52%** |
| Tier 1 · 纯 ASR 样本均准确率（1 - Avg MER） | **84.80%** (MER 15.20%) |
| Tier 1 · 尾部句召回率 (Tail Recall) | **91.90%** |
| Tier 1 · 标签泄漏率 (`<asr_text>` 等) | **0.00%** |
| Tier 1 · 复读循环异常率 | **0.00%** |
| Tier 1 · 平均实时率 (Avg RTF) | **0.240x** |
| Tier 2 · 端到端有效内容准确率（去口水词对齐 CC） | **81.75%** |
| Tier 2 · 口水词清除率 | **37.76%** |
| Tier 2 · 关键数字/术语保留率 | **84.11%** |
| Tier 2 · 长句防删截断守护通过率 | **96.88%** |
| 综合评分 (Composite Score) | **85.7 / 100** |

## 二、分时长档位 (XS / S / M / L / XL / XXL) 表现

| 档位 | 样本数 | 总时长 | Tier 1 均准率 | 加权准率 | Tail Recall | RTF | Tier 2 准率 | 综合分 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| XS | 6 | 21.8s | 80.80% | 81.01% | 88.89% | 0.311x | 79.17% | 85.2 |
| S | 8 | 81.3s | 96.78% | 96.51% | 96.43% | 0.240x | 95.36% | 95.4 |
| M | 8 | 297.1s | 88.83% | 86.36% | 95.12% | 0.239x | 84.90% | 87.0 |
| L | 7 | 853.8s | 74.20% | 71.84% | 83.67% | 0.212x | 70.55% | 77.0 |
| XL | 3 | 791.8s | 74.81% | 72.81% | 96.43% | 0.164x | 68.33% | 77.6 |

## 三、逐样本明细

| ID | 档位 | 语言 | 时长 | Tier 1 准率 | Tail | RTF | Tier 2 准率 | 路径 |
|---|---|---|---:|---:|---:|---:|---:|---|
| XS01_ascend_mixed_3s | XS | mixed | 3.0s | 92.9% | 100.0% | 0.355x | 91.7% | `quick_2pass` |
| XS02_wenet_number_3s | XS | zh | 3.4s | 38.5% | 83.3% | 0.293x | 36.4% | `quick_2pass` |
| XS03_wenet_stutter_3s | XS | zh | 3.6s | 90.9% | 100.0% | 0.321x | 90.0% | `quick_2pass` |
| XS04_fleurs_clean_3s | XS | zh | 3.7s | 100.0% | 100.0% | 0.285x | 100.0% | `quick_2pass` |
| XS05_ascend_ism_4s | XS | mixed | 4.0s | 69.2% | 50.0% | 0.325x | 63.6% | `quick_2pass` |
| XS06_fleurs_clean_4s | XS | zh | 4.1s | 93.3% | 100.0% | 0.285x | 93.3% | `quick_2pass` |
| S01_fleurs_zh_clean | S | zh | 10.4s | 100.0% | 100.0% | 0.205x | 100.0% | `quick_2pass` |
| S02_fleurs_zh_numbers | S | zh | 13.9s | 100.0% | 100.0% | 0.270x | 100.0% | `quick_2pass` |
| S03_fleurs_zh_science | S | zh | 12.9s | 100.0% | 100.0% | 0.142x | 100.0% | `quick_2pass` |
| S04_fleurs_zh_short | S | zh | 8.3s | 100.0% | 100.0% | 0.195x | 100.0% | `quick_2pass` |
| S05_ascend_code_switch_1 | S | mixed | 7.9s | 95.8% | 100.0% | 0.218x | 95.8% | `quick_2pass` |
| S06_ascend_code_switch_2 | S | mixed | 7.9s | 87.1% | 100.0% | 0.281x | 71.4% | `quick_2pass` |
| S07_wenet_fillers_1 | S | zh | 6.2s | 95.7% | 100.0% | 0.308x | 100.0% | `quick_2pass` |
| S08_wenet_fillers_2 | S | zh | 13.8s | 95.7% | 71.4% | 0.299x | 95.7% | `quick_2pass` |
| M01_fleurs_long_15s | M | zh | 15.5s | 95.6% | 100.0% | 0.219x | 95.6% | `quick_2pass` |
| M02_fleurs_long_18s | M | zh | 18.4s | 95.8% | 100.0% | 0.256x | 79.2% | `quick_2pass` |
| M03_wenet_lecture_35s | M | zh | 35.0s | 98.7% | 100.0% | 0.277x | 98.6% | `quick_2pass` |
| M04_wenet_lecture_46s | M | zh | 45.8s | 98.4% | 96.4% | 0.291x | 98.8% | `quick_2pass` |
| M05_aishell4_30s | M | zh | 31.7s | 75.5% | 82.4% | 0.220x | 80.5% | `quick_2pass` |
| M06_aishell4_52s | M | zh | 57.7s | 61.5% | 82.1% | 0.197x | 62.8% | `quick_2pass` |
| M07_ted_kaifu_35s | M | en | 37.3s | 91.5% | 100.0% | 0.262x | 75.5% | `quick_2pass` |
| M08_ted_yanglan_55s | M | en | 55.7s | 93.7% | 100.0% | 0.189x | 88.3% | `quick_2pass` |
| L01_ascend_bilingual_80s | L | mixed | 83.0s | 80.7% | 96.4% | 0.217x | 75.3% | `quick_2pass` |
| L02_aishell4_75s | L | zh | 75.0s | 75.7% | 85.7% | 0.221x | 74.9% | `quick_2pass` |
| L03_aishell4_110s | L | zh | 118.7s | 60.1% | 75.0% | 0.212x | 61.5% | `quick_2pass` |
| L04_aishell4_145s | L | zh | 143.9s | 74.3% | 57.1% | 0.196x | 63.8% | `quick_2pass` |
| L05_aishell4_175s | L | zh | 178.3s | 55.4% | 85.7% | 0.174x | 53.6% | `quick_2pass` |
| L06_ted_yanglan_90s | L | en | 91.7s | 90.5% | 89.3% | 0.218x | 88.8% | `quick_2pass` |
| L07_ted_anti_160s | L | en | 163.4s | 82.7% | 96.4% | 0.246x | 76.0% | `quick_2pass` |
| XL01_aishell4_210s | XL | zh | 217.6s | 62.3% | 96.4% | 0.177x | 58.3% | `meeting_vad` |
| XL02b_ted_kaifu_270s | XL | en | 271.2s | 89.6% | 100.0% | 0.174x | 80.5% | `meeting_vad` |
| XL02_aishell4_300s | XL | zh | 303.1s | 72.6% | 92.9% | 0.140x | 66.2% | `meeting_vad` |
