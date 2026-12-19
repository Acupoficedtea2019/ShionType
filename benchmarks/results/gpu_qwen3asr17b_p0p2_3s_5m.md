# ShionType 语音识别基准评测报告 (gpu_qwen3asr17b_p0p2_3s_5m)

- **生成时间**：2026-12-19 13:06:15
- **ASR 引擎**：`qwen3_asr_17b`（2-Pass 流水线双引擎（Paraformer + Qwen3-ASR 1.7B GGUF · CUDA GPU），语言：`auto`）
- **端到端整理 LLM**：qwen3-1.7b-lora-v2_1-dpo-q6_k.gguf (Cuda)
- **评测样本**：32 条（总音频时长 34.1 分钟）

## 一、双层汇总成绩单

| 指标 | 数值 |
|---|---|
| Tier 1 · 纯 ASR 加权字准率（1 - TotalEdits / TotalRefTokens） | **82.73%** |
| Tier 1 · 纯 ASR 样本均准确率（1 - Avg MER） | **88.82%** (MER 11.18%) |
| Tier 1 · 尾部句召回率 (Tail Recall) | **93.23%** |
| Tier 1 · 标签泄漏率 (`<asr_text>` 等) | **0.00%** |
| Tier 1 · 复读循环异常率 | **0.00%** |
| Tier 1 · 平均实时率 (Avg RTF) | **0.088x** |
| Tier 2 · 端到端有效内容准确率（去口水词对齐 CC） | **86.76%** |
| Tier 2 · 口水词清除率 | **47.74%** |
| Tier 2 · 关键数字/术语保留率 | **77.81%** |
| Tier 2 · 长句防删截断守护通过率 | **100.00%** |
| 综合评分 (Composite Score) | **88.2 / 100** |

## 二、分时长档位 (XS / S / M / L / XL / XXL) 表现

| 档位 | 样本数 | 总时长 | Tier 1 均准率 | 加权准率 | Tail Recall | RTF | Tier 2 准率 | 综合分 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| XS | 6 | 21.8s | 88.49% | 88.61% | 91.67% | 0.125x | 86.74% | 89.3 |
| S | 8 | 81.3s | 94.66% | 94.32% | 98.21% | 0.088x | 92.89% | 94.3 |
| M | 8 | 297.1s | 93.57% | 92.44% | 95.69% | 0.074x | 91.87% | 91.3 |
| L | 7 | 853.8s | 78.94% | 77.53% | 84.69% | 0.096x | 76.35% | 79.6 |
| XL | 3 | 791.8s | 84.28% | 83.09% | 96.43% | 0.036x | 81.13% | 80.8 |

## 三、逐样本明细

| ID | 档位 | 语言 | 时长 | Tier 1 准率 | Tail | RTF | Tier 2 准率 | 路径 |
|---|---|---|---:|---:|---:|---:|---:|---|
| XS01_ascend_mixed_3s | XS | mixed | 3.0s | 92.9% | 100.0% | 0.187x | 91.7% | `quick_2pass` |
| XS02_wenet_number_3s | XS | zh | 3.4s | 84.6% | 100.0% | 0.132x | 81.8% | `quick_2pass` |
| XS03_wenet_stutter_3s | XS | zh | 3.6s | 90.9% | 100.0% | 0.118x | 90.0% | `quick_2pass` |
| XS04_fleurs_clean_3s | XS | zh | 3.7s | 100.0% | 100.0% | 0.095x | 100.0% | `quick_2pass` |
| XS05_ascend_ism_4s | XS | mixed | 4.0s | 69.2% | 50.0% | 0.119x | 63.6% | `quick_2pass` |
| XS06_fleurs_clean_4s | XS | zh | 4.1s | 93.3% | 100.0% | 0.100x | 93.3% | `quick_2pass` |
| S01_fleurs_zh_clean | S | zh | 10.4s | 100.0% | 100.0% | 0.065x | 100.0% | `quick_2pass` |
| S02_fleurs_zh_numbers | S | zh | 13.9s | 100.0% | 100.0% | 0.085x | 100.0% | `quick_2pass` |
| S03_fleurs_zh_science | S | zh | 12.9s | 100.0% | 100.0% | 0.067x | 100.0% | `quick_2pass` |
| S04_fleurs_zh_short | S | zh | 8.3s | 100.0% | 100.0% | 0.080x | 100.0% | `quick_2pass` |
| S05_ascend_code_switch_1 | S | mixed | 7.9s | 87.5% | 100.0% | 0.107x | 87.5% | `quick_2pass` |
| S06_ascend_code_switch_2 | S | mixed | 7.9s | 80.6% | 100.0% | 0.109x | 64.3% | `quick_2pass` |
| S07_wenet_fillers_1 | S | zh | 6.2s | 95.7% | 100.0% | 0.101x | 100.0% | `quick_2pass` |
| S08_wenet_fillers_2 | S | zh | 13.8s | 93.5% | 85.7% | 0.089x | 91.3% | `quick_2pass` |
| M01_fleurs_long_15s | M | zh | 15.5s | 100.0% | 100.0% | 0.068x | 97.8% | `quick_2pass` |
| M02_fleurs_long_18s | M | zh | 18.4s | 95.8% | 100.0% | 0.079x | 95.8% | `quick_2pass` |
| M03_wenet_lecture_35s | M | zh | 35.0s | 99.3% | 100.0% | 0.079x | 99.3% | `quick_2pass` |
| M04_wenet_lecture_46s | M | zh | 45.8s | 98.4% | 96.4% | 0.075x | 92.9% | `quick_2pass` |
| M05_aishell4_30s | M | zh | 31.7s | 84.9% | 94.1% | 0.072x | 89.7% | `quick_2pass` |
| M06_aishell4_52s | M | zh | 57.7s | 81.7% | 75.0% | 0.071x | 73.3% | `quick_2pass` |
| M07_ted_kaifu_35s | M | en | 37.3s | 94.7% | 100.0% | 0.075x | 92.6% | `quick_2pass` |
| M08_ted_yanglan_55s | M | en | 55.7s | 93.7% | 100.0% | 0.074x | 93.7% | `quick_2pass` |
| L01_ascend_bilingual_80s | L | mixed | 83.0s | 79.4% | 96.4% | 0.078x | 81.3% | `quick_2pass` |
| L02_aishell4_75s | L | zh | 75.0s | 86.3% | 92.9% | 0.077x | 78.6% | `quick_2pass` |
| L03_aishell4_110s | L | zh | 118.7s | 67.3% | 89.3% | 0.100x | 64.3% | `quick_2pass` |
| L04_aishell4_145s | L | zh | 143.9s | 80.5% | 57.1% | 0.120x | 73.5% | `quick_2pass` |
| L05_aishell4_175s | L | zh | 178.3s | 63.8% | 78.6% | 0.138x | 63.1% | `quick_2pass` |
| L06_ted_yanglan_90s | L | en | 91.7s | 92.2% | 92.9% | 0.082x | 91.4% | `quick_2pass` |
| L07_ted_anti_160s | L | en | 163.4s | 83.0% | 85.7% | 0.077x | 82.4% | `quick_2pass` |
| XL01_aishell4_210s | XL | zh | 217.6s | 76.3% | 96.4% | 0.040x | 70.1% | `meeting_vad` |
| XL02b_ted_kaifu_270s | XL | en | 271.2s | 92.8% | 100.0% | 0.038x | 92.0% | `meeting_vad` |
| XL02_aishell4_300s | XL | zh | 303.1s | 83.8% | 92.9% | 0.031x | 81.3% | `meeting_vad` |
