<p align="center">
  <img src="./src-tauri/icons/128x128.png" width="88" height="88" alt="ShionType 应用图标">
</p>

<h1 align="center">ShionType</h1>

<p align="center">
  <strong>简体中文</strong> | <a href="./README.en.md">English</a>
</p>

<p align="center"><strong>把每天说出口的工作，沿时间轴沉淀成清晰的个人复盘。</strong></p>

<p align="center">
  <a href="#核心定位">核心定位</a> ·
  <a href="#时间轴工作复盘">时间轴工作复盘</a> ·
  <a href="#本地与云端双引擎">本地与云端双引擎</a> ·
  <a href="#多场景特色体验">多场景特色体验</a> ·
  <a href="#工作架构与流程图">架构与流程</a> ·
  <a href="#跨平台支持">跨平台支持</a>
</p>

## 核心定位

ShionType 是一款基于 ASR 模型结合本地与云端大模型的语音输入识别软件。它也是面向日常效率与沉淀的**个人工作复盘工具**。

日常开发口述需求、沟通同步、灵感记录乃至会议讨论，过去常常说完即散。ShionType 让你自然开口表达，同时在**历史记录**中自动留存脉络——**无论是纯离线本地大模型，还是云端大模型**，都能将每天的语音转写为清晰可读的文字内容，并**依据时间轴自动梳理出当天完成了哪些工作事项**。

## 时间轴工作复盘

```mermaid
flowchart LR
    A["日常开口表达"] --> B["实时语音转写与文字沉淀（本地 / 云端双引擎）"]
    B --> C["历史记录时间轴"]
    C --> D["按项目梳理当日完成事项（强锚定原始时间戳）"]
```

- **本地 / 云端大模型均可自动复盘**：无论你选择本机离线运行还是接入云端接口，系统都会把全天语音转写并整理为结构化记录，在空闲时段自动提炼当日核心成果。
- **沿时间轴梳理当日完成事项**：历史记录以日期时间轴呈现每一天的工作轨迹——悬停节点即可一眼预览当日关键词与总览，点开即可按项目查看具体推进内容，并自动将日常闲聊、测试语或短口令归入零碎项，不干扰工作主线。
- **强锚定原始时间戳，忠实不编造**：时间轴上的每一条工作结论都严格对应真实发言的 `[HH:MM:SS]` 时间点，随时可对照原始流水核查细节，杜绝脑补不存在的任务进度。
- **一键导出复盘记录**：支持按日导出标准 Markdown 复盘档案，轻松衔接每日站会、周报总结与个人知识库沉淀。

<p align="center">
  <img src="./docs/screenshots/zh/timeline-review.png" width="840" alt="ShionType 历史记录时间轴与每日项目工作复盘界面">
  <br>
  <sub>历史记录时间轴：按日期回顾当天完成的事项与对应原始时间戳，支持本地与云端独立复盘</sub>
</p>

## 本地与云端双引擎

- **纯离线本地模式**：语音识别、文本整理与历史工作复盘可完全在本机独立完成，无网络也可顺畅使用，数据全程不出设备，并原生适配 NVIDIA GPU、Apple Silicon Metal 与骁龙 X NPU 等硬件加速。
- **云端引擎灵活接入**：兼容 DeepSeek、OpenAI、Anthropic 等主流云端大模型接口，零本地算力门槛即可获得高速、高质量的转写整理与每日时间轴复盘体验。
- **本地与云端物理隔离**：历史记录按引擎作用域严格分域存储与复盘——本地工作日志仅允许本地大模型读取与整理，云端模型绝不会触碰或回溯本地记录。
- **隐私加密锁保护**：支持为历史日志、会议文字档案与会议录音音频设置 6 位加密锁，为个人工作记录提供全方位安全屏障。

<p align="center">
  <img src="./docs/screenshots/zh/dual-engine.png" width="840" alt="ShionType ASR 语音识别与本地/云端大模型双引擎配置界面">
  <br>
  <sub>双引擎架构：本地离线识别配合本地大模型或云端 API，兼顾离线隐私与云端高质量整理</sub>
</p>

## 多场景特色体验

| 场景特色 | 形象与状态 | 核心体验 |
| :---: | :---: | --- |
| **每日工作复盘** | <img src="./src/assets/shion/poses/10-think.png" width="76" alt="时音思考复盘"> | 历史时间轴按日聚合关键词、项目进展与具体行动项，随时回看每天完成了什么。 |
| **自然口述，秒变书面稿** | <img src="./src/assets/shion/poses/15-vibe-code.png" width="76" alt="时音口述整理"> | 实时去除口头禅、纠正同音错字、处理中英混排并自动分段，支持专有热词与常用语口令。 |
| **会议多说话人纪要** | <img src="./src/assets/shion/poses/03-write-a.png" width="76" alt="时音记录会议"> | 自动区分不同参会人，沉淀带时间戳的逐字稿与结构化会议纪要，直接汇入个人工作档案。 |
| **时音（Shion）桌面轻陪伴** | <img src="./src/assets/shion/poses/12-success.png" width="76" alt="时音桌面陪伴"> | 提供灵动角色与极简字幕气泡两种桌面外观，边说边看实时识别文字与声纹波动，专注不被打断。 |

<table>
  <tr>
    <td align="center" width="50%">
      <img src="./docs/screenshots/zh/voice-input.png" alt="语音输入界面展示"><br>
      <sub><b>语音输入</b> · 即说即写与自动语境润色</sub>
    </td>
    <td align="center" width="50%">
      <img src="./docs/screenshots/zh/meeting-minutes.png" alt="会议模式界面展示"><br>
      <sub><b>会议模式</b> · 自动区分发言人与结构化纪要</sub>
    </td>
  </tr>
</table>

<p align="center">
  <img src="./docs/screenshots/zh/appearance-overlay.png" width="760" alt="ShionType 桌面悬浮陪伴与实时字幕预览">
  <br>
  <sub><b>桌面悬浮陪伴</b> · 时音动态形象与极简实时识别字幕气泡自由切换</sub>
</p>

## 工作架构与流程图

ShionType 采用 **Tauri v2（Rust 核心 + React 19 / TypeScript 前端）** 驱动桌面端，将低延迟本机音频/语音识别（ASR）嵌入 Rust 进程内部，将大模型（LLM）通过 Sidecar / 云端接口进行推理隔离，并由空闲后台调度器自动完成每日时间轴工作复盘。

### 系统总体架构

```mermaid
flowchart TB
    subgraph UI_LAYER["交互界面层 (React 19 + TypeScript)"]
        UI1["主工作台 · 语音输入 / 会议纪要 / 历史时间轴 / 引擎管理"]
        UI2["无焦点悬浮窗 · 时音动态陪伴 / 极简实时识别字幕"]
    end

    subgraph CORE_LAYER["Rust 核心与平台适配层 (Tauri v2)"]
        CORE["状态机与调度中心 · Tauri IPC 命令与事件流"]
        PLAT["跨平台薄适配 · Win32 底层钩子 / macOS CGEventTap / 剪贴板保护粘贴"]
        AUDIO["音频引擎 · 16kHz PCM 采集与线上会议双轨内录"]
        WORKER["空闲后台复盘调度器 · 前台抢占让路与失败退避"]
    end

    subgraph AI_LAYER["双阶段推理引擎层"]
        ASR["进程内本地 ASR · sherpa-onnx (Silero VAD + Paraformer / SenseVoice / Qwen3-ASR / Whisper)"]
        LOCAL_LLM["本地大模型 · llama-server Sidecar / 骁龙 X GenieX NPU (Qwen3.5)"]
        CLOUD_LLM["云端大模型 · DeepSeek / OpenAI / Anthropic 兼容接口"]
    end

    subgraph STORE_LAYER["物理隔离与加密存储层"]
        VAULT_L["本地记录库 · logs/local (.shionlog / 本地会议)"]
        VAULT_C["云端记录库 · logs/cloud (.shionlog / 云端会议)"]
    end

    UI1 <-->|"IPC 实时状态推送"| CORE
    UI2 <-->|"实时转写草稿与声纹波纹"| CORE
    CORE <--> PLAT
    CORE -->|"16kHz 单声道帧"| AUDIO
    AUDIO -->|"实时音频流"| ASR
    ASR -->|"流式草稿 + 精识别文本"| CORE
    CORE <-->|"本地日志仅走本机推理"| LOCAL_LLM
    CORE <-->|"云端会话与云端复盘"| CLOUD_LLM
    CORE <-->|"本地作用域加密落盘"| VAULT_L
    CORE <-->|"云端作用域独立落盘"| VAULT_C
    WORKER -->|"按作用域读取未整理日期"| VAULT_L
    WORKER -->|"按作用域读取未整理日期"| VAULT_C
    WORKER -->|"空闲时段调用对应模型"| LOCAL_LLM
    WORKER -->|"空闲时段调用对应模型"| CLOUD_LLM
```

### 核心工作流程图

```mermaid
flowchart LR
    subgraph FG["前台实时链路 · 听写与会议"]
        F1["全局快捷键 / 会议触发"] --> F2["音频采集 + Silero VAD 断句"]
        F2 --> F3["Streaming Paraformer 实时草稿上屏"]
        F2 --> F4["二阶段精识别 (SenseVoice / Qwen3-ASR / Whisper)"]
        F4 --> F5["专有热词纠偏 & 口令/算式直出"]
        F5 --> F6["本地 LLM 或云端 API 语境润色"]
        F6 --> F7["写入光标 / 会议纪要 + 按作用域落盘 [HH:MM:SS]"]
    end

    subgraph BG["后台复盘链路 · 时间轴梳理"]
        B1["空闲检测 (前台语音/会议触发即刻让路)"] --> B2["读取当日带时间戳日志"]
        B2 --> B3["严格路由对应引擎 (本地日志→本地模型 / 云端日志→云端模型)"]
        B3 --> B4["强约束 JSON 解析 + 畸形修复 + 时间戳防伪核验"]
        B4 --> B5["生成历史时间轴项目卡片 & 一键导出 Markdown"]
    end

    F7 -.->|"触发指纹变更"| B2
```

### 关键架构设计

| 架构设计 | 核心优势 |
| :--- | :--- |
| **进程内 ASR + Sidecar LLM 隔离** | `sherpa-onnx` 直接零序列化消费 16kHz PCM 音频帧；`llama-server` 作为独立子进程隔离显存管理与异常重启，互不拖垮。 |
| **二阶段语音识别** | 说话瞬间先由流式引擎输出低延迟草稿与声纹波纹反馈，松手后交由高精度离线识别引擎进行终审复核。 |
| **低延迟推理优化** | 显式关闭推理思考开销（`enable_thinking=false`）并开启前缀 KV Cache 复用，日常短句亚秒级完成整理；算式与口令规则直出免推理。 |
| **前台优先抢占式复盘** | 后台历史整理仅在用户空闲时段静默执行；一旦按下听写或会议键立即发出取消信号让路，并支持失败指数退避。 |
| **双作用域隔离与隐私锁** | 本地与云端日志物理分库存储并严格禁止越界访问，支持 6 位混合密码锁对历史记录与会议纪要进行本地加密存储。 |

## 跨平台支持

前往 [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) 下载对应平台安装包（或查看 [GitHub Actions](https://github.com/Acupoficedtea2019/ShionType/actions) 构建产物）。

| 平台 | 硬件与推理特色 |
| --- | --- |
| [Windows 10 / 11 x64](./platforms/windows-x64/) | 支持 NVIDIA CUDA、Vulkan 与 CPU 推理 |
| [macOS 12+ · Apple Silicon](./platforms/macos-arm64/) | 原生支持 Apple Silicon Metal 加速 |
| [Windows 11 ARM64](./platforms/windows-arm64/) | 支持 OpenCL、Vulkan、CPU 及骁龙 X 系列 NPU |

---

<p align="center">
  <a href="./platforms/README.md">平台说明</a> ·
  <a href="./docs/ARCHITECTURE.md">架构设计</a> ·
  <a href="./docs/PRD.md">产品需求</a> ·
  <a href="./LICENSE">MIT License</a> © 2026 Acupoficedtea
</p>
