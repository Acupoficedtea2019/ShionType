<a id="top"></a>

<p align="center">
  <img src="./src-tauri/icons/128x128.png" width="88" height="88" alt="ShionType 应用图标">
</p>

<h1 align="center">ShionType</h1>

<p align="center">
  <strong>简体中文</strong> | <a href="#english">English ↓</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Version-v0.9.7-2563EB?style=flat-square" alt="Version v0.9.7">
  <img src="https://img.shields.io/badge/Windows-x64%20%2F%20ARM64-0EA5E9?style=flat-square" alt="Windows x64 / ARM64">
  <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-475569?style=flat-square" alt="macOS Apple Silicon">
  <img src="https://img.shields.io/badge/License-MIT-10B981?style=flat-square" alt="MIT License">
</p>

<p align="center"><strong>说话的带宽远大于打字</strong></p>

<p align="center">
  <a href="#核心定位">核心定位</a> ·
  <a href="#核心功能">核心功能</a> ·
  <a href="#使用方法与快速上手">使用方法</a> ·
  <a href="#系统架构与核心流程">架构与流程</a> ·
  <a href="#跨平台支持与下载">跨平台与下载</a> ·
  <a href="#特别鸣谢">特别鸣谢</a>
</p>

---

## 核心定位

ShionType 是一款基于 ASR 模型结合本地与云端大模型的语音输入法，也是面向日常效率与沉淀的**个人工作复盘工具**。

日常编程口述需求、团队同步、灵感记录乃至长会议讨论，过去常常说完即散。ShionType 让你在任意输入框自然开口表达的同时，将每一句话留存在**隐私隔离的历史库**中——**无论是纯离线本地大模型，还是云端大模型**，都能把碎片化口述整理为准确上屏的文字，并在电脑空闲时**沿日期时间轴按项目自动梳理当天推进的工作事项**，从你的每一次手动校对中持续学习，沉淀成懂你的专属输入法。

---

## 核心功能

| 能力维度 | 核心特性一览 |
| :--- | :--- |
| **高准度语音听写** | 2-Pass 双引擎语音识别（Streaming Paraformer 实时草稿 + `Qwen3-ASR` / `SenseVoice` / `Whisper-Large-v3-Turbo` 精转），流式分片极速整理，统一口语顺句、清除“啊/呃/那个”口水词并规范阿拉伯数字 |
| **Fact Guard 事实防改错** | 独立锁定并校验**金额、百分比、小数、日期时间、数量、否定词与限制条件（如“不要删除”）、文件名与代码标识符**，准确识别“周三……不对，改下周五”这类口述自纠，避免 ASR 听对却被大模型改错 |
| **时间轴复盘与个人记忆** | 本地与云端历史物理隔离；空闲自动提炼带 `[HH:MM:SS]` 锚点的项目日报；支持在历史界面直接改字学习纠错规则，跨日高频专词零手动入库，分应用与分项目自动切换语气排版 |
| **本地 / 云端双引擎一体化** | 硬件自动检测与模型一键部署；本地支持 `Qwen3-1.7B-Dictation-Polish` / `Qwen3.5-4B` / `9B`（CUDA / Metal / Vulkan / CPU）及骁龙 X `GenieX NPU`；云端支持 DeepSeek / OpenAI / Anthropic，内置 Token 消耗与费用估算 |
| **会议纪要与隐私保险库** | 支持线下单麦（`Alt+1`）与线上双轨系统内录（`Alt+2`）、暂停/恢复（`Alt+3`），`pyannote + 3D-Speaker` 自动分发言人并支持一键批量改名；6 位密码锁对文本（`.shionlog`）和会议录音（`.shionwav`）全量加密，API Key 存入系统凭据库 |
| **时音桌面陪伴 & 简单音律** | 内置 13 层 60–240Hz 骨骼动画「时音（Shion）」与极简白底「简单音律」双外观悬浮条，优先锚定输入光标位置，无焦点逐字直打 + 剪贴板保护粘贴 |

---

### 1. 即按即说听写、快速口令与 Fact Guard 事实保护

在 IDE、终端、文档或聊天软件中开口即输入，无需担心专有名词错别字、数字被模型改写或热键状态冲突。

<p align="center">
  <img src="./docs/screenshots/zh/voice-input.png" width="840" alt="ShionType 语音输入与全局热键设置界面">
  <br>
  <sub>语音输入 · 热键、手动测试与状态概览</sub>
</p>

- **双触发全局热键**：按住说话（默认 `右Alt` / `Right Option`）适合短平快回复；连续口述切换键（默认 `Ctrl + Shift + Space`）适合不限时长的长文梳理，支持任意单修饰键与组合键自定义录制。
- **确定性生命周期保护**：每次语音交互绑定独立令牌（`VoiceOperationToken`）并经统一状态机串行调度，彻底杜绝“已取消内容突然上屏”或前次任务污染后次状态的问题。
- **算式与常用语免推理直出**：支持语音算式即时出结果（如 `240 * 0.85 = 204`）与自定义触发口令片段替换；支持中文、英文及多种方言自由混说。

---

### 2. 本地离线与云端双引擎（集成硬件检测、部署与费用统计）

所有引擎管理与环境部署整合在「模型引擎」统一页面，既能在敏感内网纯离线运行，也可按需切换云端强模型。

<p align="center">
  <img src="./docs/screenshots/zh/dual-engine.png" width="840" alt="ShionType 模型引擎配置界面">
  <br>
  <sub>模型引擎 · 多引擎 ASR 切换、本地/云端双后端与实时状态指示灯</sub>
</p>

- **第 1 步 · 进程内多选 ASR**：直接在 Rust 进程内通过 `sherpa-onnx` 运行 Silero VAD，并可在 `Qwen3-ASR 0.6B/1.7B`、`SenseVoice-Small`、`Whisper-Large-v3-Turbo` 间切换，自动注入动态热词偏置。
- **第 2 步 · 硬件自适应本地模型**：首次部署直接在「模型引擎」内完成硬件探测与一键下载：
  - **2B 轻量专精**：`Qwen3-1.7B-Dictation-Polish (Q6_K · DPO)`，专为去口水词、口语纠偏与高速输出微调，轻薄本/核显首选。
  - **4B 标准 / 9B 高配**：`Qwen3.5-4B` / `Qwen3.5-9B (Q4_K_M)`，兼顾逻辑整理与长会议总结。
  - **骁龙 X 系列 NPU**：Windows ARM64 原生支持 Qualcomm GenieX + `Qwen3-4B-Instruct-2507 (QNN W4A16)`。
- **云端兼容与透明计费**：兼容 DeepSeek、OpenAI、Anthropic 格式，API Key 通过 DPAPI / macOS Keychain + AES-GCM 加密存储；实时统计今日及累计输入/输出 Token 数与对应费率估算，超时或断网可自动兜底切回本地模型。

---

### 3. 时间轴工作复盘与历史沉淀

每天的碎片口述不只是“打完字就消失”，而是沿时间轴沉淀为清晰可追溯的项目档案。

<p align="center">
  <img src="./docs/screenshots/zh/timeline-review.png" width="840" alt="ShionType 历史项目时间轴与每日复盘界面">
  <br>
  <sub>历史总结 · 每日时间轴复盘与项目进度梳理</sub>
</p>

- **本地 / 云端双域物理隔离**：左侧自由切换「本地记录 / 云端记录」，本地作用域严格离线，绝对禁止向云端发送任何本地记录或私有热词。
- **强绑定时间戳的项目日报**：空闲时段由后台协程自动将全天输入按项目归类总结；每条动作均强制锚定原始口述时间 `[HH:MM:SS]`，杜绝模型幻觉，并支持一键导出当日 Markdown。

---

### 4. 个人记忆与自主风格进化

用得越久，系统对你的名字、缩写、项目术语和不同软件下的行文习惯越准确。

<p align="center">
  <img src="./docs/screenshots/zh/personal-memory.png" width="840" alt="ShionType 个人记忆与自主学习界面">
  <br>
  <sub>个人记忆 · 纠错规则、折叠收纳的高频专词与分应用表达习惯</sub>
</p>

- **改一次即记住的纠错规则**：在历史记录里修正一次识别结果（如 `石音输入法 → ShionType`），即会自动生成带应用上下文与命中计数的纠错规则，后续说话自动替换。
- **高频专有名词零手动沉淀**：后台持续统计跨天反复出现的技术术语与项目名，默认折叠收纳为精简词数胶囊并自动同步至 ASR 热词偏置与大模型提示词。
- **分应用 & 分项目上下文记忆**：自动识别前台焦点应用——在 `Cursor` 等编码工具里保留文件名、变量反引号与中英留白；在 `WeChat` / `Slack` 等聊天场景则自动省略句末句号、保持轻快口语。

---

### 5. 多说话人会议纪要与 `.shionwav` 录音加密

在「语音输入 → 会议记录」子页签中即可完成从录音、说话人区分到结构化纪要生成的全部工作。

<p align="center">
  <img src="./docs/screenshots/zh/meeting-minutes.png" width="840" alt="ShionType 会议模式声纹逐字稿与纪要生成界面">
  <br>
  <sub>语音输入 · 会议记录、声纹发言人批量改名与结构化纪要</sub>
</p>

- **线下单麦 & 线上双轨系统内录**：支持 `Alt+1` 线下单麦录制与 `Alt+2` 线上双轨内录（Windows WASAPI 原生内录 / macOS 一体化安装 BlackHole 2ch 虚拟声卡），并支持 `Alt+3` 随时暂停/继续。
- **声纹分离与批量改名**：自动结合 `pyannote-segmentation-3.0` 与 `3D-Speaker` 区分多说话人；点击「参会人 1」即可将整篇逐字稿中的同名发言批量替换为真实姓名。
- **长会议零丢失保护 + 全链路加密**：超长会议分段持久化可恢复草稿；开启 6 位隐私密码锁后，历史文本（`.shionlog`）与会议原始音频（`.shionwav`）全量加密落盘。

---

### 6. 13 层高刷时音陪伴、简单音律与实时悬浮窗

不抢占任何窗口焦点，说话时就在光标附近安静反馈录音进度与实时字幕。

<p align="center">
  <img src="./docs/screenshots/zh/appearance-overlay.png" width="840" alt="ShionType 设置页面与 13 层时音动态悬浮预览">
  <br>
  <sub>设置 · 13 层 60–240Hz 时音陪伴、简单音律风格与上屏方式设置</sub>
</p>

- **双悬浮外观任选**：
  - **Shion（时音）· 动态看板娘**：采用 13 层独立骨骼图层的 60–240Hz 高刷交互形象，随着「倾听 → 实时记录 → 整理 → 完成 / 隐私」流畅衔接动作与表情。
  - **简单音律**：去图标极简白色半透明胶囊，保留冰蓝弦波动态与渐显 AI 字幕流，在完成或出错瞬间展示简洁状态微章。
- **跟随对话框或底部居中固定**：按热键唤起时优先精准停靠在当前活动输入框上方；无输入框时默认停靠在屏幕底部中央，不随鼠标随机漂移。
- **智能混合上屏**：支持边说边输出实时草稿，释放热键后平滑整理替换；长文本自动走剪贴板保护粘贴并在短延迟后还原用户原有剪贴板内容。

<p align="center">
  <img src="./src/assets/shion/poses/02-listen.png" width="64" alt="倾听">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/15-vibe-code.png" width="64" alt="实时记录">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/10-think.png" width="64" alt="整理思考">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/12-success.png" width="64" alt="整理完成">
  <br>
  <sub>时音（Shion）状态示例：倾听采集 · 实时记录 · 整理思考 · 完成输出</sub>
</p>

---

## 使用方法与快速上手

### 第一步：下载与安装

前往 [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) 下载对应平台安装包（或从 [GitHub Actions](https://github.com/Acupoficedtea2019/ShionType/actions) 获取最新构建）：

- **Windows x64**：运行 NSIS 安装包安装即可；独立显卡会自动匹配 CUDA 12.4，核显/无独显自动适配 Vulkan / CPU。
- **Windows ARM64（骁龙 X 系列）**：运行 ARM64 原生安装包，支持 Qualcomm Hexagon NPU（GenieX）或 Oryon CPU / Adreno OpenCL。
- **macOS Apple Silicon**：将 `ShionType.app` 拖入「应用程序」后，如遇开源社区签名未公证拦截提示“已损坏 / 无法验证开发者”，在终端执行一次：
  ```bash
  xattr -cr /Applications/ShionType.app
  ```
  首次打开按照界面内精简的 **「macOS 权限检测」3 行清单**，依次点击「去授权」打开**麦克风**、**辅助功能**与**输入监控**权限即可（覆盖更新后如热键失效，在系统设置里先用 `-` 移除旧条目再重新添加即可）。

### 第二步：初始化引擎与模型

1. 打开左侧 **「模型引擎」**：
   - **纯离线本地模式（推荐隐私场景）**：点击「展开部署与下载」，确认硬件检测结果后一键拉取前置 ASR 双引擎与推荐的本地模型权重（轻量首选 `Qwen3-1.7B-Dictation-Polish`，标准推荐 `Qwen3.5-4B`；macOS 可同期勾选安装 BlackHole 2ch 虚拟声卡以备线上会议内录）。
   - **云端加速模式**：切至右侧「云端引擎」卡片，填入 DeepSeek / OpenAI / Anthropic 等 API Key 并点击保存启用，随后即可直接下载前置 ASR 开始使用。
2. 观察左下角状态指示灯变绿（`本地运行中` 或 `云端就绪`），表示可以随时呼出听写。

### 第三步：日常使用与常用快捷键

| 默认快捷键 | 使用场景 | 操作方式（均可在「语音输入」自定义改键） |
| :--- | :--- | :--- |
| **`右Alt`** / **`右Option`** | 日常短句、快速回复 | **按住说话**，松手即由 ASR 精转 + 大模型润色并上屏 |
| **`Ctrl + Shift + Space`** | 长段思路、文档口述 | **按一次开始**连续录音（不限时长），再按一次或按 `Enter` 结束 |
| **`Alt + 1`** | 线下单麦会议 | 开启/结束线下麦克风会议录制 |
| **`Alt + 2`** | 线上双轨会议 | 开启/结束系统声音 + 麦克风双轨会议录制 |
| **`Alt + 3`** | 会议临时停顿 | 暂停 / 恢复当前进行中的会议录制 |

### 第四步：进阶效率小技巧

- **让软件越用越顺手**：在「历史总结」中直接编辑修正识别结果，或进入「个人记忆与学习」微调不同软件的风格偏好。
- **词库与常用语口令**：在「词库与常用语」添加公司/项目专有名词或高频回复模板（支持标准 Markdown 词库一键导入导出，格式见 [glossary-template.md](./docs/glossary-template.md)）。
- **自定义提示词 & 隐私锁**：在「系统提示词管理」调整不同场景风格，并在右上角启用 **6 位字母数字混合隐私锁**，彻底加密历史日志与会议录音文件。

---

## 系统架构与核心流程

ShionType 基于 **Tauri v2（Rust 后端 + React 19 / TypeScript 前端）** 构建，将低延迟音频采集、ASR 推理、事实校验、统一状态调度与加密仓储封装在轻量化的 Rust 服务层内。

### 系统总体架构

<p align="center">
  <img src="./docs/diagrams/architecture-zh.svg" width="100%" alt="ShionType 系统总体架构图">
</p>

### 端到端核心工作流程

<p align="center">
  <img src="./docs/diagrams/workflow-zh.svg" width="100%" alt="ShionType 端到端核心工作流程图">
</p>

### 核心模块设计说明

| 模块 | 设计重点 |
| :--- | :--- |
| **VoiceOperationToken + TranscriptionCoordinator** | 单向事件调度器协调全局快捷键、托盘、悬浮窗与工作台等多路触发入口；独立操作令牌严格隔离旧任务取消/超时状态，防止跨任务串扰 |
| **进程内 ASR + Sidecar LLM 隔离** | `sherpa-onnx` 直接消费 16kHz PCM 流零拷贝推理；`llama-server` / `whisper-server` / `GenieX` 以独立受控子进程运行，单点异常不影响主进程 |
| **8 阶段文本管线 + Fact Guard** | 串联动态变量、语音算式、指令变换、常用语替换、热词纠偏、个人记忆注入、大模型润色与 `FactGuard` 确定性数值/代码/否定/自纠复核 |
| **可抢占空闲后台调度** | 时间轴项目汇总与高频术语提取仅在空闲时执行，一旦用户触发新的语音听写立即优雅让路，并具备 JSON 修复与时间戳真值校验 |
| **双作用域加密金库** | `logs/local` 与 `logs/cloud` 物理隔离；凭据写入 DPAPI / Keychain，文本 `.shionlog` 与录音 `.shionwav` 支持 PBKDF2 + AES-256-GCM 流式加密 |

---

## 跨平台支持与下载

三端功能保持完全一致，所有构建脚本与工作流均开源在仓库中：

| 平台 | 硬件加速与系统特性 | 构建说明 |
| :--- | :--- | :--- |
| [Windows 10 / 11 x64](./scripts/build-windows-x64.ps1) | NVIDIA CUDA 12.4、Vulkan、CPU 推理；Win32 底层钩子与无焦点悬浮盾 | `.exe` 安装包（NSIS） |
| [macOS 12+ · Apple Silicon](./scripts/build-macos-dmg.sh) | 原生 Apple Silicon Metal 加速；`CGEventTap` 热键生命周期守护、Accessibility 锚点与 BlackHole 安装 | `.dmg`（双轨/严格重签） |
| [Windows 11 ARM64](./scripts/build-windows-arm64.ps1) | 高通骁龙 X 系列 GenieX NPU（QNN W4A16）、Oryon ARM64 CPU、Adreno OpenCL 与 Vulkan | ARM64 `.exe` 安装包 |

---

## 特别鸣谢

- **开源项目**：[OpenTypeless](https://github.com/tover0314-w/opentypeless)、[Handy](https://github.com/cjpais/Handy)、[Tauri](https://github.com/tauri-apps/tauri)、[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)、[llama.cpp](https://github.com/ggml-org/llama.cpp)、[whisper.cpp](https://github.com/ggml-org/whisper.cpp)、[GenieX](https://github.com/qualcomm/GenieX)、[BlackHole](https://github.com/ExistentialAudio/BlackHole)、[Nunito](https://github.com/googlefonts/nunito)、[Resource Han Rounded CN](https://github.com/CyanoHao/Resource-Han-Rounded)
- **开源模型**：[Qwen3](https://github.com/QwenLM/Qwen3)、[Qwen3.5](https://huggingface.co/unsloth)、[Qwen3-ASR](https://github.com/QwenLM/Qwen3-ASR)、[Qwen3-1.7B-Dictation-Polish](https://huggingface.co/liangyue36/qwen3-1.7b-dictation-polish-GGUF)、[Paraformer](https://github.com/modelscope/FunASR)、[SenseVoice](https://github.com/FunAudioLLM/SenseVoice)、[Whisper-Large-v3-Turbo](https://github.com/openai/whisper)、[Silero VAD](https://github.com/snakers4/silero-vad)、[pyannote](https://github.com/pyannote/pyannote-audio)、[3D-Speaker](https://github.com/modelscope/3D-Speaker)

---

<br>

<a id="english"></a>

<h1 align="center">ShionType · English</h1>

<p align="center">
  <a href="#top">↑ 返回简体中文</a> | <strong>English</strong>
</p>

<p align="center"><strong>Speech has far higher bandwidth than typing.</strong></p>

<p align="center">
  <a href="#core-positioning">Core Positioning</a> ·
  <a href="#core-features">Core Features</a> ·
  <a href="#quick-start--usage-guide">Usage Guide</a> ·
  <a href="#architecture--end-to-end-workflow">Architecture &amp; Workflow</a> ·
  <a href="#cross-platform-support--downloads">Downloads</a> ·
  <a href="#special-thanks">Acknowledgements</a>
</p>

---

## Core Positioning

ShionType is a voice input method powered by ASR models combined with local and cloud LLMs, and also a **personal work review tool** built for daily productivity and reflection.

Dictated engineering tasks, quick team updates, fleeting thoughts, and long meetings usually vanish once spoken. ShionType inserts polished text cleanly into any active input box while preserving every entry in a **scope-isolated personal vault**—whether running **100% offline with local models** or connected to **cloud LLMs**, it distills your daily speech along an interactive **project timeline**, learns continuously from your manual corrections in History, and adapts naturally to your writing style.

---

## Core Features

| Area | Highlights |
| :--- | :--- |
| **2-Pass Streaming Dictation** | Real-time Paraformer drafts + Pass-2 accuracy with `Qwen3-ASR 0.6B/1.7B`, `SenseVoice-Small`, or `Whisper-Large-v3-Turbo`; streaming chunk polishing removes fillers, enforces Arabic numerals, and preserves conversational intent |
| **Fact Guard Verification** | Deterministically protects **monetary amounts, percentages, decimals, dates, times, quantities, negations/constraints, filenames, and code identifiers**—including spoken self-corrections—preventing LLM rewrites from corrupting accurate ASR output |
| **Timeline Review & Auto-Learning** | Physically separated Local & Cloud scopes; idle background summarization with `[HH:MM:SS]`-anchored project cards; learns correction rules from in-app History edits, auto-discovered hotwords, and per-app / per-project style profiles |
| **Unified Local & Cloud Engines** | Integrated hardware probe and one-click model deployment inside Model Engine; local support for `Qwen3-1.7B-Dictation-Polish` / `Qwen3.5-4B/9B` (CUDA / Metal / Vulkan / CPU) & Snapdragon GenieX NPU; cloud support for DeepSeek / OpenAI / Anthropic with live token & cost tracking |
| **Multi-Speaker Meetings & Vault** | In-person mic (`Alt+1`), dual-track online loopback (`Alt+2`, WASAPI / BlackHole 2ch), and pause/resume (`Alt+3`); `pyannote + 3D-Speaker` diarization with batch speaker renaming; optional 6-char PIN encrypting both `.shionlog` transcripts and `.shionwav` audio |
| **Live2D Shion & Simple Rhythm Overlay** | Choice of a 13-layer 60–240Hz animated **Shion** companion or minimal ice-blue **Simple Rhythm** pill, caret-anchored (or screen-bottom centered) without stealing focus, plus clipboard-preserving insertion |

---

### 1. Instant Dictation, Voice Shortcuts & Fact Guard

Speak naturally into IDEs, terminals, documents, or messaging apps without worrying about corrupted identifiers, altered numbers, or hotkey race conditions.

<p align="center">
  <img src="./docs/screenshots/en/voice-input.png" width="840" alt="ShionType Voice Input and Global Hotkeys UI">
  <br>
  <sub>Voice Input · Global Hotkeys, Mic Test &amp; Dictation Controls</sub>
</p>

- **Hold & Hands-Free Hotkeys**: Hold a single modifier key (`Right Alt` / `Right Option`) for quick replies, or toggle unlimited continuous dictation (`Ctrl + Shift + Space`); fully customizable via native OS hooks.
- **Token-Fenced Lifecycle**: Every speech capture receives an isolated `VoiceOperationToken` coordinated through a single `TranscriptionCoordinator`, preventing canceled sessions from leaking into active input boxes.
- **Fast-Path Math & Snippets**: Spoken arithmetic evaluates instantaneously (`240 * 0.85 = 204`) alongside custom snippet expansions and multilingual mixed speech.

---

### 2. Integrated Local Offline & Cloud Dual Engines

Hardware probing, prerequisite ASR installation, local sidecar management, and cloud billing now live together inside **Model Engine**.

<p align="center">
  <img src="./docs/screenshots/en/dual-engine.png" width="840" alt="ShionType Dual Engine and Hardware Deployment UI">
  <br>
  <sub>Model Engine · Multi-Engine ASR Switcher, Local/Cloud Backends &amp; Status LEDs</sub>
</p>

- **Step 1 · In-Process ASR Engines**: Run Silero VAD + `Qwen3-ASR 0.6B/1.7B`, `SenseVoice-Small`, or `Whisper-Large-v3-Turbo` via `sherpa-onnx` with mirror switching and dynamic hotword biasing.
- **Step 2 · Local Models vs. Cloud APIs**:
  - **2B Dictation Pro**: `Qwen3-1.7B-Dictation-Polish (Q6_K · DPO)` fine-tuned specifically for ultra-fast filler cleanup, self-correction, and hotword fidelity.
  - **4B Standard / 9B High**: `Qwen3.5-4B` and `Qwen3.5-9B (Q4_K_M)` via `llama-server` (CUDA / Metal / Vulkan / CPU), plus `Qwen3-4B-Instruct-2507 (QNN W4A16)` for Snapdragon X GenieX NPU.
  - **Cloud & Cost Transparency**: Supports DeepSeek, OpenAI, and Anthropic endpoints with OS credential storage (DPAPI / macOS Keychain + AES-GCM), live daily/total token counters, estimated cost readout, and automatic local fallback.

---

### 3. Project Timeline Review & History Archive

Turn everyday voice inputs into an auditable timeline of completed engineering and communication milestones.

<p align="center">
  <img src="./docs/screenshots/en/timeline-review.png" width="840" alt="ShionType History Timeline and Daily Work Review UI">
  <br>
  <sub>History Summary · Timestamp-Anchored Timeline &amp; Project Breakdown</sub>
</p>

- **Physical Local / Cloud Isolation**: Toggle between **Local Logs** and **Cloud Logs**; offline records never leave your machine and never share data with cloud APIs.
- **Anchored `[HH:MM:SS]` Summaries**: Idle background summarization clusters daily entries into project cards pinned to exact spoken timestamps, ready for one-click Markdown export.

---

### 4. Personal Memory & Style Adaptation

Every correction teaches ShionType your exact project names, casing conventions, and app-specific tone.

<p align="center">
  <img src="./docs/screenshots/en/personal-memory.png" width="840" alt="ShionType Personal Memory and Autonomous Learning UI">
  <br>
  <sub>History Summary · Correction Rules, Collapsed High-Frequency Terms &amp; App Profiles</sub>
</p>

- **One-Edit Correction Rules**: Correct an entry once inside History to create scoped auto-replacement rules with hit counters and app context hints.
- **Zero-Manual Hotword Discovery**: Cross-day recurring domain terms automatically promote into a neatly collapsed pill and feed directly into ASR hotword biasing.
- **Per-App & Project Formatting**: Keeps filenames, code symbols, and CJK-Latin spacing crisp in **Cursor**, while adopting relaxed punctuation in chat apps like **Slack** or **WeChat**.

---

### 5. Multi-Speaker Meeting Minutes & Encrypted Audio

Located right inside **Voice Input → Meeting Notes**, handling everything from recording to diarization and vault encryption.

<p align="center">
  <img src="./docs/screenshots/en/meeting-minutes.png" width="840" alt="ShionType Multi-Speaker Meeting Minutes UI">
  <br>
  <sub>Voice Input · Meeting Notes, Speaker Batch Renaming &amp; Structured Minutes</sub>
</p>

- **In-Person Mic & Online Dual-Track Capture**: Start room recording (`Alt+1`) or dual-track loopback (`Alt+2`, Windows WASAPI / macOS BlackHole 2ch) and pause/resume anytime (`Alt+3`).
- **Speaker Diarization & Batch Rename**: Powered by `pyannote-segmentation-3.0` and `3D-Speaker` embeddings; click any speaker badge (`Speaker 1`) to rename every utterance by that person in one click.
- **Crash-Safe Drafts & `.shionwav` Encryption**: Long sessions persist recoverable chunks incrementally, and enabling the 6-character Privacy Vault encrypts both `.shionlog` transcripts and `.shionwav` recordings on disk.

---

### 6. Live2D Shion & Simple Rhythm Companion Overlay

A non-activating floating bar anchors cleanly above your active text box without stealing window focus.

<p align="center">
  <img src="./docs/screenshots/en/appearance-overlay.png" width="840" alt="ShionType Settings and 13-Layer Live2D Shion Preview">
  <br>
  <sub>Settings · 13-Layer 60–240Hz Shion Companion &amp; Simple Rhythm Bubble</sub>
</p>

- **Two Distinct Overlay Styles**:
  - **Shion · Live Animated Companion**: 13-layer articulated 60–240Hz rig smoothly blending between `Listening`, `Recording`, `Polishing`, `Done`, and `Privacy` postures.
  - **Simple Rhythm**: Clean icon-free white translucent pill with responsive ice-blue string waves and smoothly fading live captions, showing only minimal status badges upon completion or error.
- **Caret Anchoring & Clipboard-Safe Insertion**: Docks near the active dialog box (or centered at the bottom edge when no box is focused), streaming live drafts and pasting multi-line output while restoring your previous clipboard.

<p align="center">
  <img src="./src/assets/shion/poses/02-listen.png" width="64" alt="Listening">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/15-vibe-code.png" width="64" alt="Dictating">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/10-think.png" width="64" alt="Polishing">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/12-success.png" width="64" alt="Completed">
  <br>
  <sub>Shion companion postures: Listening · Dictating · Polishing · Completed</sub>
</p>

---

## Quick Start & Usage Guide

### 1. Install & Grant Permissions

Download your installer from [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) (or [GitHub Actions](https://github.com/Acupoficedtea2019/ShionType/actions)):

- **Windows x64 / ARM64**: Run the NSIS `.exe` installer. Hardware detection automatically matches CUDA 12.4, Vulkan, CPU, or Qualcomm Snapdragon X GenieX NPU.
- **macOS (Apple Silicon)**: Drag `ShionType.app` into **Applications**. Because automated community builds use strict Ad-hoc signing without paid Apple notarization, run this once in Terminal if Gatekeeper flags the app on first launch:
  ```bash
  xattr -cr /Applications/ShionType.app
  ```
  On first launch, follow the concise 3-row **macOS Permissions** checklist to grant **Microphone**, **Accessibility**, and **Input Monitoring** (after overwriting an existing build, remove the old entries with `-` and re-add them if hotkeys stop responding).

### 2. Deploy ASR & LLM Engines

1. Open **Model Engine**:
   - **Local Offline Mode**: Expand **Model Download, Hardware & Deployment**, verify the detected backend, and install the prerequisite ASR bundle plus your chosen local LLM (`Qwen3-1.7B-Dictation-Polish` for speed or `Qwen3.5-4B` for balanced quality; optionally install BlackHole 2ch on macOS for online meetings).
   - **Cloud Mode**: Switch to **Cloud Engine**, enter your API Key (DeepSeek / OpenAI / Anthropic), save & acknowledge isolation rules, and download only the lightweight prerequisite ASR bundle.
2. Once the bottom-left LED turns green (**Local Active** / **Cloud Ready**), you are ready to dictate anywhere.

### 3. Essential Hotkeys

| Default Shortcut | Mode | How It Works (Fully Customizable in Voice Input) |
| :--- | :--- | :--- |
| **`Right Alt`** / **`Right Option`** | Push-to-Talk | **Hold** while speaking; release to transcribe, Fact-Guard check, and insert |
| **`Ctrl + Shift + Space`** | Continuous Dictation | **Press once** to start hands-free long dictation; press again or `Enter` to commit |
| **`Alt + 1`** | In-Person Meeting | Start / stop single-microphone meeting capture |
| **`Alt + 2`** | Online Meeting | Start / stop dual-track loopback + microphone meeting capture |
| **`Alt + 3`** | Meeting Pause | Pause / resume an active meeting recording |

---

## Architecture & End-to-End Workflow

Built on **Tauri v2 (Rust backend + React 19 / TypeScript frontend)**, ShionType runs low-latency audio capture, in-process ASR, deterministic fact verification, coordinated task scheduling, and vault encryption inside clean Rust service layers.

### System Architecture

<p align="center">
  <img src="./docs/diagrams/architecture-en.svg" width="100%" alt="ShionType System Architecture">
</p>

### End-to-End Core Workflow

<p align="center">
  <img src="./docs/diagrams/workflow-en.svg" width="100%" alt="ShionType End-to-End Core Workflow">
</p>

### Key Architectural Highlights

| Module | Design Focus |
| :--- | :--- |
| **VoiceOperationToken + TranscriptionCoordinator** | Single serial coordinator mediates shortcuts, tray, overlay, and manual triggers while operation tokens prevent stale tasks from mutating UI or clipboard state |
| **In-Process ASR + Sidecar LLM** | `sherpa-onnx` consumes 16kHz PCM frames in-process; `llama-server`, `whisper-server`, and `GenieX` run isolated in managed subprocesses |
| **8-Stage Pipeline + Fact Guard** | Combines dynamic variables, calculator, voice commands, snippets, hotwords, memory injection, LLM polishing, and deterministic `FactGuard` validation |
| **Preemptive Idle Summarizer** | Runs project timeline & hotword synthesis only while idle, yields immediately on new dictation, repairs malformed JSON, and verifies timestamps |
| **Dual-Scope Vault Encryption** | Physically separates `logs/local` and `logs/cloud`; secrets live in DPAPI / Keychain and vault files (`.shionlog`, `.shionwav`) use PBKDF2 + AES-256-GCM |

---

## Cross-Platform Support & Downloads

| Platform | Acceleration & Runtime Highlights | Packaging |
| :--- | :--- | :--- |
| [Windows 10 / 11 x64](./scripts/build-windows-x64.ps1) | NVIDIA CUDA 12.4, Vulkan, and CPU inference; Win32 hooks & borderless overlay shield | NSIS `.exe` Installer |
| [macOS 12+ · Apple Silicon](./scripts/build-macos-dmg.sh) | Apple Silicon Metal GPU; `CGEventTap` lifecycle recovery, Accessibility caret anchoring & BlackHole installer | `.dmg` (deep-signed) |
| [Windows 11 ARM64](./scripts/build-windows-arm64.ps1) | Snapdragon X GenieX NPU (QNN W4A16), Oryon ARM64 CPU, Adreno OpenCL, and Vulkan | Native ARM64 `.exe` Installer |

---

## Special Thanks

- **Open-Source Projects**: [OpenTypeless](https://github.com/tover0314-w/opentypeless), [Handy](https://github.com/cjpais/Handy), [Tauri](https://github.com/tauri-apps/tauri), [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), [llama.cpp](https://github.com/ggml-org/llama.cpp), [whisper.cpp](https://github.com/ggml-org/whisper.cpp), [GenieX](https://github.com/qualcomm/GenieX), [BlackHole](https://github.com/ExistentialAudio/BlackHole), [Nunito](https://github.com/googlefonts/nunito), [Resource Han Rounded CN](https://github.com/CyanoHao/Resource-Han-Rounded)
- **Open-Source Models**: [Qwen3](https://github.com/QwenLM/Qwen3), [Qwen3.5](https://huggingface.co/unsloth), [Qwen3-ASR](https://github.com/QwenLM/Qwen3-ASR), [Qwen3-1.7B-Dictation-Polish](https://huggingface.co/liangyue36/qwen3-1.7b-dictation-polish-GGUF), [Paraformer](https://github.com/modelscope/FunASR), [SenseVoice](https://github.com/FunAudioLLM/SenseVoice), [Whisper-Large-v3-Turbo](https://github.com/openai/whisper), [Silero VAD](https://github.com/snakers4/silero-vad), [pyannote](https://github.com/pyannote/pyannote-audio), [3D-Speaker](https://github.com/modelscope/3D-Speaker)

---

<p align="center">
  <a href="./.github/workflows/">CI Workflows</a> ·
  <a href="./docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="./docs/PRD.md">PRD</a> ·
  <a href="./LICENSE">MIT License</a> © 2026 Acupoficedtea
</p>
