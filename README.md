<a id="top"></a>

<p align="center">
  <img src="./src-tauri/icons/128x128.png" width="88" height="88" alt="ShionType 应用图标">
</p>

<h1 align="center">ShionType</h1>

<p align="center">
  <strong>简体中文</strong> | <a href="#english">English ↓</a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Version-v0.9.6-2563EB?style=flat-square" alt="Version v0.9.6">
  <img src="https://img.shields.io/badge/Windows-x64%20%2F%20ARM64-0EA5E9?style=flat-square" alt="Windows x64 / ARM64">
  <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-475569?style=flat-square" alt="macOS Apple Silicon">
  <img src="https://img.shields.io/badge/License-MIT-10B981?style=flat-square" alt="MIT License">
</p>

<p align="center"><strong>说话的带宽远大于打字</strong></p>

<p align="center">
  <a href="#核心定位">核心定位</a> ·
  <a href="#实际使用场景">实际使用场景</a> ·
  <a href="#系统架构与核心流程">架构与流程</a> ·
  <a href="#跨平台支持与下载">跨平台与下载</a>
</p>

## 核心定位

ShionType 是一款基于 ASR 模型结合本地与云端大模型的语音输入法，也是面向日常效率与沉淀的**个人工作复盘工具**。

日常开发口述需求、沟通同步、灵感记录乃至会议讨论，过去常常说完即散。ShionType 让你在任意输入框自然开口表达的同时，自动在**历史记录**中留存完整脉络——**无论是纯离线本地大模型，还是云端大模型**，都能将每天的语音转写为清晰可读的文字内容，**沿时间轴按项目自动梳理出当天完成了哪些工作事项**，并在一次次使用与纠错中持续形成你的专属个人记忆。

---

## 实际使用场景

### 1. 历史时间轴与每日工作复盘

写周报、站会同步或回顾本周推进进度时，不再需要翻找零散聊天记录。电脑空闲时，ShionType 会在后台把全天碎片化的口述语音按项目脉络聚类整理，挂在可视化的日期时间轴上。

<p align="center">
  <img src="./docs/screenshots/zh/timeline-review.png" width="840" alt="ShionType 历史记录时间轴与每日项目工作复盘界面">
  <br>
  <sub>历史总结 · 时间轴复盘（v0.9.6）</sub>
</p>

**界面看点与实际用法：**
- **顶部双域切换与安全隔离标识**：左上角可随时切换「本地记录 / 云端记录」，状态栏明确提示本地记录严格离线，仅允许本机大模型读取与整理，绝不越界发送至云端。
- **日期时间轴横向浏览**：中间的时间轴节点展示每日条目数与项目数；悬停节点即可预览当日关键词与总结，点击节点或滚动鼠标滚轮可快速切换不同日期。
- **强锚定 `[HH:MM:SS]` 的项目卡片**：下方卡片按项目列出当天推进的具体动作，每一条都绑定右侧真实的语音时间点（`11:18:04`、`15:06:30` 等），既防止模型编造进度，也支持一键导出当日 Markdown 复盘档案。

---

### 2. 个人记忆与自主学习闭环

同一个英文缩写、内部项目代号或标点习惯，不想每次说完都重新手改一遍。在历史记录中修改过一次识别结果，系统会自动提取你的纠错偏好与跨天高频词汇，并在不同软件与项目间自动切换语气。

<p align="center">
  <img src="./docs/screenshots/zh/personal-memory.png" width="840" alt="ShionType 个人记忆与自主学习界面">
  <br>
  <sub>历史总结 · 个人记忆与学习（v0.9.6）</sub>
</p>

**界面看点与实际用法：**
- **改一次即学会的纠错规则**：比如手动把「石音输入法」改回 `ShionType` 或把 `fact guard` 修正为 `FactGuard` 后，系统会自动沉淀纠错规则并统计命中次数与所属应用上下文，之后说话自动替换生效。
- **高频专有名词零手动自动入库**：无需逐词手动点“采纳”，后台会在分析历史记录后自动提炼跨日高频技术词汇与项目术语，默认折叠收纳为词数胶囊，不打扰日常界面阅读。
- **分应用与分项目独立风格**：针对 `Cursor` 等编码工具自动保持技术精炼、保留代码标识与中英留白；切换到 `WeChat` 等即时通讯工具时则自动切换为轻快口语、省略句末句号。

---

### 3. 自然口述即写与 Fact Guard 事实保护

在 IDE、浏览器或聊天软件里写长段说明、报数或下达技术指令时，常见痛点是“ASR 明明听对了，大模型润色时却把数字、否定词或文件名改错了”。

<p align="center">
  <img src="./docs/screenshots/zh/voice-input.png" width="840" alt="ShionType 语音输入、全局热键与事实保护界面">
  <br>
  <sub>语音输入 · 热键工作流（v0.9.6）</sub>
</p>

**界面看点与实际用法：**
- **即按即说的多模式热键**：首页直接展示当前生效的快捷组合键——单键按住（如 `右Alt`）适合随口短句，连按或切换键（`Ctrl + Shift + Space`）适合不限时长的连续口述，热键完全可在 OS 原生钩子中自由改键。
- **Fact Guard 关键事实防改错**：独立保护并校验**金额、百分比、小数、日期时间、数量、否定词与限制条件（如“不要删除”）、文件名与代码标识符**；针对“定在周三，不对，改到下周五”这类口述自我纠偏也能准确保留最终结论。
- **即说即写 + 常用语口令与算式直出**：支持先由流式引擎输出低延迟草稿，松手后通过二阶段精识别与大模型润色平滑上屏；算式计算与自定义口令可直接免推理毫秒级输出。

---

### 4. 本地离线与云端双引擎灵活配合

在公司内网或离线笔记本上需要极致隐私，在日常联网写作或复杂长总结时又希望使用更强算力，可以在同一套工作流里自由选择后端引擎，并确保两套历史记录彻底隔离。

<p align="center">
  <img src="./docs/screenshots/zh/dual-engine.png" width="840" alt="ShionType ASR 语音识别与本地/云端大模型双引擎配置界面">
  <br>
  <sub>模型引擎 · 本地离线与云端 API 配置（v0.9.6）</sub>
</p>

**界面看点与实际用法：**
- **第 1 步 · 进程内语音识别引擎**：在 `sherpa-onnx` 进程内直接运行 Silero VAD + `Qwen3-ASR` / `SenseVoice` / `Whisper`，内置国内镜像源一键拉取，说话即触发原生热词偏置。
- **第 2 步 · 本地推理与云端 API 双轨切换**：本地端支持按显卡/NPU/内存选择 `Qwen3.5`（2B / 4B / 9B）并随软件自动启停 `llama-server`（Windows ARM64 支持骁龙 GenieX NPU）；云端端兼容 DeepSeek、OpenAI、Anthropic 格式，填写的 API Key 会通过系统凭据库（DPAPI / macOS Keychain）加密保存。
- **隐私授权可控**：开启云端引擎前会明确确认隔离边界，默认不同步本地专有热词库至云端，需要时才可手动勾选授权。

---

### 5. 多说话人会议纪要与录音流式加密

线下小组讨论或线上语音会议结束后，自动整理出分发言人的完整逐字稿与结构化行动项，且本地录音与文本全部纳入隐私保护范围。

<p align="center">
  <img src="./docs/screenshots/zh/meeting-minutes.png" width="840" alt="ShionType 会议模式多说话人声纹分离与结构化纪要界面">
  <br>
  <sub>会议模式 · 声纹逐字稿与长纪要（v0.9.6）</sub>
</p>

**界面看点与实际用法：**
- **双模式会议录制**：上方一键区分「线下会议（单麦 · `Alt+1`）」与「线上会议（双轨内录 · `Alt+2`）」，同时与主历史一样按「本地会议 / 云端会议」分域隔离存储。
- **说话人批量一键改名**：自动完成声纹分离后，点击发言人胶囊（如「参会人 1」）即可把整篇逐字稿中的所有同名段落批量改为真实姓名。
- **`.shionwav` 会议录音加密**：开启右上角 6 位隐私加密锁后，新录制与历史遗留的会议音频都会自动转存为加密 `.shionwav` 文件，即使直接打开硬盘文件夹也无法读取或播放原始内容。

---

### 6. 时音（Shion）桌面轻陪伴与实时字幕

说话时不想盯着主窗口切来切去，桌面边缘会出现小巧的无焦点悬浮条，在不抢占当前输入法焦点的前提下，直观给出录音状态与实时文字反馈。

<p align="center">
  <img src="./docs/screenshots/zh/appearance-overlay.png" width="840" alt="ShionType 外观设置与时音悬浮窗实时预览">
  <br>
  <sub>外观设置 · 时音动态陪伴与实时识别字幕预览（v0.9.6）</sub>
</p>

**界面看点与实际用法：**
- **双外观随时切换**：支持「Shion（时音）· 动态看板娘」陪伴风格与极简冰蓝字幕气泡；上方预览栏可直接点击「倾听 / 记录 / 整理 / 完成 / 隐私守护」查看不同阶段动画。
- **实时文字与高辨识声纹波纹**：气泡左侧声纹条随麦克风音量实时跃动，右侧实时展示当前识别出的文字片段，不再单调卡在固定提示词上。
- **逐字直打 + 剪贴板保护粘贴**：长段多行整理内容自动通过保护粘贴上屏并在短延迟后恢复剪贴板原内容，不破坏用户原本复制的文本。

<p align="center">
  <img src="./src/assets/shion/poses/02-listen.png" width="64" alt="倾听">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/15-vibe-code.png" width="64" alt="实时记录">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/10-think.png" width="64" alt="思考复盘">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/12-success.png" width="64" alt="整理完成">
  <br>
  <sub>时音（Shion）陪伴状态示例：倾听采集 · 实时记录 · 复盘整理 · 输出完成</sub>
</p>

---

## 系统架构与核心流程

ShionType 采用 **Tauri v2（Rust 核心 + React 19 / TypeScript 前端）** 构建，将低延迟音频采集与 ASR 识别留在 Rust 进程内，通过 Sidecar 隔离本机大模型推理，并由可抢占的后台调度器与 Fact Guard 守护数据准确性与隐私边界。

### 系统总体架构

<p align="center">
  <img src="./docs/diagrams/architecture-zh.svg" width="100%" alt="ShionType 系统总体架构图">
</p>

### 端到端核心工作流程

<p align="center">
  <img src="./docs/diagrams/workflow-zh.svg" width="100%" alt="ShionType 端到端核心工作流程图">
</p>

### 关键架构设计

| 架构模块 | 核心设计亮点 |
| :--- | :--- |
| **进程内 ASR + Sidecar LLM 隔离** | `sherpa-onnx` 直接消费 16kHz PCM 音频帧避免序列化开销；`llama-server` 独立子进程运行并支持 CUDA / Metal / Vulkan / GenieX NPU 加速，显存或推理异常不拖垮主程序。 |
| **二阶段识别 + Fact Guard 防改错** | 说话时先用流式 Paraformer 输出低延迟草稿与声纹波纹，松手后交给高精度二阶段识别终审；`FactGuard` 独立守护金额、日期、否定词、代码标识符与口述自纠。 |
| **个人记忆闭环进化** | 在历史界面修正单条结果即自动沉淀纠错规则；跨日高频专业术语零手动自动入库，并按前台应用与重点项目自动适配排版及语气。 |
| **前台优先可抢占空闲复盘** | 后台历史总结仅在电脑空闲期运行，一旦触发快捷键听写或会议录音立即取消让路，配合严格 JSON 修复、时间戳真实性校验与指数退避重试。 |
| **双域隔离与全链路加密** | 本地与云端日志物理分库（`logs/local` 与 `logs/cloud`）；API Key 采用系统凭据库（DPAPI / Keychain）+ AES-GCM 加密，隐私锁开启后历史文本（`.shionlog`）与会议录音（`.shionwav`）全量加密落盘。 |

---

## 跨平台支持与下载

前往 [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) 下载对应平台安装包（或查看 [GitHub Actions](https://github.com/Acupoficedtea2019/ShionType/actions) 构建产物）。三平台功能完整度保持一致：

| 平台 | 硬件加速与系统特色 | 安装包 / 构建说明 |
| :--- | :--- | :--- |
| [Windows 10 / 11 x64](./scripts/build-windows-x64.ps1) | 支持 NVIDIA CUDA、Vulkan 与 CPU 推理；Win32 底层全局热键与无焦点悬浮窗 | `.exe` 安装向导（NSIS） |
| [macOS 12+ · Apple Silicon](./scripts/build-macos-dmg.sh) | 原生支持 Apple Silicon Metal 加速；`CGEventTap` 全局组合热键与 Accessibility 锚点 | `.dmg`（附严格深度重签脚本） |
| [Windows 11 ARM64](./scripts/build-windows-arm64.ps1) | 支持 OpenCL、Vulkan、CPU 及骁龙 X 系列 GenieX NPU 加速 | ARM64 原生 `.exe` 安装包 |

> **macOS 社区构建首次打开提示**：开源社区自动构建使用严格深度 Ad-hoc 签名（不含付费 Apple 公证证书）。将 `ShionType.app` 拖入「应用程序」后，如遇系统提示“已损坏 / 无法验证开发者”，在「终端 Terminal」执行一次以下命令即可正常打开：
> ```bash
> xattr -cr /Applications/ShionType.app
> ```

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
  <a href="#real-world-scenarios">Real-World Scenarios</a> ·
  <a href="#architecture--end-to-end-workflow">Architecture &amp; Workflow</a> ·
  <a href="#cross-platform-support--downloads">Cross-Platform &amp; Downloads</a>
</p>

## Core Positioning

ShionType is a voice input method powered by ASR models combined with local and cloud LLMs, and also a **personal work review tool** built for daily productivity and reflection.

Requirements dictated while coding, quick updates, fleeting thoughts, and meeting discussions usually vanish once spoken. ShionType captures what you say into any active window while preserving every thread in **History**—whether you choose an **offline local LLM** or a **cloud LLM**, it transcribes daily speech into clean prose, **organizes completed tasks by project along a daily timeline**, and continuously learns your vocabulary and style from every correction.

---

## Real-World Scenarios

### 1. History Timeline & Daily Work Review

When writing daily standups, weekly summaries, or checking what moved forward across multiple projects, you no longer need to dig through scattered chat logs. During idle moments, ShionType silently organizes each day's spoken entries onto an interactive timeline.

<p align="center">
  <img src="./docs/screenshots/en/timeline-review.png" width="840" alt="ShionType History Timeline and Daily Work Review UI">
  <br>
  <sub>History Summary · Timeline Review (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Dual-Scope Isolation Header**: Switch cleanly between **Local Logs** and **Cloud Logs** at the top left. The status badge confirms that offline local records remain strictly on-device and invisible to cloud APIs.
- **Interactive Horizontal Timeline**: Each date node summarizes total entries and active projects; hover over any date to preview keywords, click a node or scroll the mouse wheel to jump across days.
- **Timestamp-Anchored Project Cards**: Every summarized action below is tied to its exact spoken `[HH:MM:SS]` timestamp (`11:18:04`, `15:06:30`), preventing fabricated progress and supporting one-click Markdown export.

---

### 2. Personal Memory & Autonomous Learning

Tired of repeatedly fixing the same project codename, technical term, or punctuation preference after dictation? Edit an entry directly in History once, and ShionType turns your edits into persistent rules while adapting tone automatically per application and project.

<p align="center">
  <img src="./docs/screenshots/en/personal-memory.png" width="840" alt="ShionType Personal Memory and Autonomous Learning UI">
  <br>
  <sub>History Summary · Personal Memory (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Edit-Once Correction Rules**: Fixing `shine type` to `ShionType` or `fact guard` to `FactGuard` automatically learns a scoped replacement rule—complete with occurrence count and app hint—applied on future dictations.
- **Zero-Manual High-Frequency Terms**: Recurring domain terms and project names across days are automatically extracted and synced to ASR hotwords, tucked neatly into a collapsed pill by default so the workspace stays calm.
- **Per-App & Project Profiles**: Automatically keeps technical identifiers and code formatting intact inside **Cursor**, while adopting a relaxed, period-free conversational cadence in chat apps like **Slack**.

---

### 3. Instant Dictation & Fact Guard Protection

When dictating technical notes, prices, schedules, or refactoring instructions into an IDE or browser, the worst frustration is when ASR heard you accurately—only for an LLM polish step to silently alter a number, flip a negation, or corrupt a filename.

<p align="center">
  <img src="./docs/screenshots/en/voice-input.png" width="840" alt="ShionType Voice Input Hotkeys and Dictation Settings UI">
  <br>
  <sub>Voice Input · Global Hotkeys &amp; Fact Guard (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Multi-Mode Global Hotkeys**: The overview highlights your active shortcuts—hold a single key like `RightAlt` for quick replies, or toggle hands-free dictation (`Ctrl + Shift + Space`) for unlimited long-form thinking, all customizable via native OS hooks.
- **Fact Guard Deterministic Verification**: Independently locks and verifies **amounts, percentages, decimals, dates, times, quantities, negations/constraints, filenames, and code symbols**—while respecting spoken self-corrections (`"Wednesday—wait, move it to next Friday"`).
- **Sub-Second Streaming & Fast-Path Rules**: Streaming Paraformer previews appear immediately as you speak, followed by Pass-2 decoding and LLM polishing; voice snippets and spoken math bypass LLM inference completely.

---

### 4. Local Offline & Cloud Dual Engines

Switch seamlessly between complete offline privacy for sensitive work and cloud-scale language models when speed or long-context synthesis matters—without mixing history scopes or risking credential leaks.

<p align="center">
  <img src="./docs/screenshots/en/dual-engine.png" width="840" alt="ShionType Local Offline ASR and Dual LLM Engine Configuration UI">
  <br>
  <sub>Model Engine · Local Offline &amp; Cloud Dual Engines (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Step 1 · In-Process Speech Recognition**: `sherpa-onnx` runs directly inside the Rust process with Silero VAD + `Qwen3-ASR`, `SenseVoice`, or `Whisper`, supporting one-click downloads and dynamic hotword biasing.
- **Step 2 · Local Sidecar vs. Cloud APIs**: Run `Qwen3.5` (2B / 4B / 9B) locally via `llama-server` (CUDA / Apple Silicon Metal / Vulkan) or Snapdragon GenieX NPU, or connect DeepSeek / OpenAI / Anthropic endpoints with API keys encrypted via OS credential vaults (DPAPI / macOS Keychain + AES-GCM fallback).
- **Explicit Privacy Guardrails**: Enabling Cloud mode presents clear scope isolation guarantees, keeping local custom hotwords off cloud requests unless explicitly authorized.

---

### 5. Multi-Speaker Meeting Notes & Encrypted Audio

Capture offline team discussions or online calls with automatic speaker diarization, batch speaker renaming, structured Markdown minutes, and encrypted on-disk audio storage.

<p align="center">
  <img src="./docs/screenshots/en/meeting-minutes.png" width="840" alt="ShionType Multi-Speaker Meeting Minutes UI">
  <br>
  <sub>Meetings · Speaker Diarization &amp; Structured Minutes (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Offline Mic & Dual-Track Online Capture**: Launch single-mic room capture (`Alt+1`) or system-loopback online meeting capture (`Alt+2`), strictly separated into **Local** and **Cloud** scopes.
- **One-Click Batch Speaker Renaming**: Click any detected speaker pill (such as `Speaker 1`) to rename every turn spoken by that participant across the entire transcript and summary.
- **Streaming `.shionwav` Audio Encryption**: When the 6-character Privacy Vault lock is enabled, both new recordings and legacy WAV files migrate seamlessly into encrypted `.shionwav` archives.

---

### 6. Light Desktop Companion & Live Captions

Stay focused inside your editor or browser without alt-tabbing back to the main window—ShionType floats a non-activating companion bar near your cursor that shows live audio responsiveness without stealing focus.

<p align="center">
  <img src="./docs/screenshots/en/appearance-overlay.png" width="840" alt="ShionType Appearance Settings and Live Companion Overlay Preview">
  <br>
  <sub>Appearance · Expressive Shion Mascot &amp; Live-Caption Bubble (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Two Switchable Overlay Styles**: Choose between the animated **Shion** companion and a minimal ice-blue live-caption pill, with interactive state previews (`Listening`, `Recording`, `Polishing`, `Done`, `Privacy`) right inside Appearance.
- **Live Text + Responsive Waveform**: Real-time recognized words update live alongside high-contrast audio wave bars instead of static placeholder labels.
- **Clipboard-Safe Insertion**: Short bursts type smoothly at the cursor while multi-line structured text uses clipboard-preserving paste that restores your previous clipboard automatically.

<p align="center">
  <img src="./src/assets/shion/poses/02-listen.png" width="64" alt="Listening">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/15-vibe-code.png" width="64" alt="Dictating">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/10-think.png" width="64" alt="Reviewing">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/12-success.png" width="64" alt="Completed">
  <br>
  <sub>Shion companion states: Listening · Dictating · Reviewing · Completed</sub>
</p>

---

## Architecture & End-to-End Workflow

Built on **Tauri v2 (Rust backend + React 19 / TypeScript frontend)**, ShionType embeds low-latency audio capture and ASR directly in Rust, isolates local LLM execution in a Sidecar process, and pairs a preemptive background worker with Fact Guard to deliver speed, accuracy, and strict privacy boundaries.

### System Architecture

<p align="center">
  <img src="./docs/diagrams/architecture-en.svg" width="100%" alt="ShionType System Architecture">
</p>

### End-to-End Core Workflow

<p align="center">
  <img src="./docs/diagrams/workflow-en.svg" width="100%" alt="ShionType End-to-End Core Workflow">
</p>

### Key Architectural Highlights

| Architectural Choice | Why It Matters |
| :--- | :--- |
| **In-Process ASR + Sidecar LLM Isolation** | `sherpa-onnx` consumes 16kHz PCM frames with zero IPC serialization overhead, while `llama-server` / GenieX NPU runs isolated so reloads or GPU faults never crash the app or lose drafts. |
| **Two-Stage ASR + Fact Guard** | Streaming Paraformer drives instant previews while you speak, followed by high-accuracy Pass-2 decoding; `FactGuard` verifies numbers, dates, negations, code identifiers, and spoken self-edits after polishing. |
| **Self-Learning Memory Loop** | Direct edits in History immediately capture correction rules, cross-day terms promote into ASR hotwords automatically, and writing styles adapt per foreground app and active focus project. |
| **Foreground-First Preemptive Review** | Background timeline summarization runs strictly when idle, yields immediately on any voice/meeting trigger, repairs malformed LLM JSON deterministically, and verifies every quoted timestamp. |
| **Scope Isolation & Vault Encryption** | Local (`logs/local`) and cloud (`logs/cloud`) scopes stay physically separated; API keys use DPAPI / macOS Keychain + AES-GCM, and an optional 6-character PIN encrypts `.shionlog` transcripts and `.shionwav` audio. |

---

## Cross-Platform Support & Downloads

Download installers from [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) (or check build artifacts in [GitHub Actions](https://github.com/Acupoficedtea2019/ShionType/actions)). Full feature parity is maintained across all three targets:

| Platform | Acceleration & Runtime Highlights | Packaging |
| :--- | :--- | :--- |
| [Windows 10 / 11 x64](./scripts/build-windows-x64.ps1) | NVIDIA CUDA, Vulkan, and CPU inference; Win32 low-level hotkey hooks & non-activating overlay | NSIS `.exe` Installer |
| [macOS 12+ · Apple Silicon](./scripts/build-macos-dmg.sh) | Native Apple Silicon Metal acceleration; `CGEventTap` combo hotkeys & Accessibility caret anchoring | `.dmg` (strict deep-signed) |
| [Windows 11 ARM64](./scripts/build-windows-arm64.ps1) | OpenCL, Vulkan, CPU, and Snapdragon X series GenieX NPU acceleration | Native ARM64 `.exe` Installer |

> **First-Launch Note for macOS Community Builds**: Automated open-source builds use strict deep Ad-hoc signing (without paid Apple Developer notarization). After dragging `ShionType.app` into **Applications**, if macOS Gatekeeper reports the app as damaged or unverified, run this command once in Terminal:
> ```bash
> xattr -cr /Applications/ShionType.app
> ```

---

<p align="center">
  <a href="./.github/workflows/">CI Workflows</a> ·
  <a href="./docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="./docs/PRD.md">PRD</a> ·
  <a href="./LICENSE">MIT License</a> © 2026 Acupoficedtea
</p>
