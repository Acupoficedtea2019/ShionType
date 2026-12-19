# ShionType 语音识别双层基准评测套件 (`benchmarks/` + `shion_bench`)

本套基准评测直接复用 ShionType 生产环境的流式 ASR 引擎（`QuickTwoPassSession` / `meeting_vad`）与 8 阶段 `TextPipeline` 文本整理管线，核心聚焦 **32 条覆盖 3 秒～5 分钟的真实人工字幕 / 人工 CC 音频**（外加 5 条 8～20 分钟 XXL 压测档位）。

---

## 一、评测数据集构成（核心 32 条 3s~5min + 5 条 XXL 压测 · 严格不含机器自动字幕）

| 档位 | 时长范围 | 样本数 | 数据来源 | 覆盖能力重点 |
|---|---|---:|---|---|
| **XS（超短）** | 3s ~ 5s | 6 | `CAiRE/ASCEND`、`zxsddcs/wenetspeech`、`mteb/fleurs` | 超短口令/混杂英语术语(`ISM`)、叠词口水词、极短句误触发检查 |
| **S（短句）** | 5s ~ 15s | 8 | `mteb/fleurs`、`CAiRE/ASCEND`、`zxsddcs/wenetspeech` | 基础字准率、数字年份、中英混杂、重度口语赘词 |
| **M（常规）** | 15s ~ 60s | 8 | `mteb/fleurs`、`WenetSpeech_temp`、`AISHELL-4`、`TED.com` 人工 CC | 连续讲座口水词+百分比、跨 10s 分块谷底切分、英文演讲 |
| **L（长句）** | 1m ~ 3m | 7 | `CAiRE/ASCEND`、`AISHELL-4`、`TED.com` 人工 CC | 逼近 180s Quick 上限的 Pass-1/Pass-2 尾部对齐与防删句 |
| **XL（长会）** | 3m ~ 5m | 3 | `AISHELL-4`（210s/300s）、`TED.com`（270s 英文独白） | 3～5 分钟 VAD 分段精转稳定性、实时率 RTF 与分段整理 |
| **XXL（压测，默认不跑）** | 8m ~ 20m | 5 | `TED.com`、`AISHELL-4`（600s/900s/1200s） | 超长会议极限压测（可通过 `--buckets XS,S,M,L,XL,XXL` 启用） |

---

## 二、双层打分机制（Two-Tier Scoring）

1. **对称文本规范化**：比对前对参考 CC 与识别结果**同时**执行繁简统一、全半角与大小写归一、中文口语数字（`二零一九`、`百分之三十六`）转阿拉伯数字，避免因格式差异误判。
2. **Tier 1 · 纯 ASR 指标（零 LLM 干预）**：
   - **字准率 / MER**：中英混合 token 级编辑距离准确率（中文按字、英文按词）。
   - **尾部句召回率 (Tail Recall)**：专门监测超长语音最后 1–2 句话是否丢失。
   - **标签泄漏率 / 复读循环率**：检测 `<asr_text>`、`language Chinese<asr_text>` 泄漏与连续 4+ 次复读卡死。
   - **平均实时率 (RTF)**：`ASR 耗时 / 音频时长`。
3. **Tier 2 · 端到端语音整理（ASR + 8 阶 `TextPipeline`）**：
   - **端到端有效内容准确率**：去除口水词（`嗯/啊/那个/这个`）后与参考字幕对齐。
   - **口水词清除率** & **关键事实保留率**（借助 `fact_guard` 提取数字与专有标识）。
   - **长句防删守卫通过率**：复核 `is_dictation_output_truncated` 是否出现异常浓缩删句。

---

## 三、一键使用方式

### 1. 启动 ShionType 同风格本地 Web 评测控制台（推荐）
可直接双击桌面快捷方式 **`ShionType Bench.lnk`** 启动（简洁双页签：「跑分与结果」+「数据集与历史」），或命令行运行：
```powershell
.\benchmarks\run_bench.ps1
# 或直接启动已编译的可执行文件
.\src-tauri\target\release\shion_bench.exe serve --port 18790 --open
```

### 2. 纯命令行（CLI）拉取数据集与一键跑分
```powershell
# 1) 自动拉取并校验 37 条 (核心 32 条 3s~5min + 5 条 XXL 压测)
.\benchmarks\run_bench.ps1 fetch

# 2) 跑 SenseVoice 双层（ASR + 本地 1.7B LLM 整理，3s~5min）评测
.\benchmarks\run_bench.ps1 run --engine sense_voice --lang auto --with-llm --out opt_sv_17b_3s_5m

# 3) 跑 Qwen3-ASR 0.6B 双层评测
.\benchmarks\run_bench.ps1 run --engine qwen3_asr_06b --lang auto --with-llm --out opt_qwen3asr06b_e2e_3s_5m
```

生成的报告位于 `benchmarks/results/<run_id>.json` 与 `<run_id>.md`，可在 Web 控制台「跑分与结果」右上角下拉框或「数据集与历史」页查看与导出。
