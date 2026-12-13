# ShionType

一款 **100% 本地离线、低延迟、跨平台（Windows 优先，兼容 macOS）** 的 AI 语音输入与口述整理桌面应用。专为受限办公内网与高隐私需求场景打造，利用本地流式语音识别与小参数大模型纠错润色，替代云端语音输入法。

## 核心特性

- **100% 本地离线运行**：音频识别与文本整理全程在本地完成，断网可用，数据零外传。
- **双模式自适应场景**：
  - **极速优先模式**（日常 1~5 句聊天）：全局热键呼出无焦点悬浮条，边说边实时逐字转写，松手后 0.5~1.2 秒内自动整理并保护剪贴板粘贴回原光标处。
  - **诊断优先模式**（10~20 分钟短会议 / 长篇口述）：可折叠工作台、VAD 自动分句与时间戳、实时本地草稿落盘防丢、支持校对/纪要/汇报多模板切换与人工微调后上屏。
- **自定义热词与领域词典**：统一注入语音识别与大模型润色环节，降低专有名词错误率。
- **纯离线模型管理**：支持直接导入本地模型目录，适配内网离线分发。

## 默认技术栈与模型基线

- **桌面应用框架**：Tauri v2（Rust 核心 + React / TypeScript 前端）
- **流式 ASR 引擎**：`sherpa-onnx`（进程内 Rust 绑定，CPU 运行：`Silero VAD` + `Streaming Paraformer zh-en`）
- **本地整理 LLM**：`llama.cpp` (`llama-server` Sidecar) + **`Qwen3.5-4B`**（GGUF `Q4_K_M`，强制关闭思考模式）
  - Windows 主力支持 NVIDIA CUDA 加速（如 RTX 4060 8GB）
  - macOS 支持 Apple Silicon Metal 加速（如 MacBook Air M4 16GB）

## 项目文档

- 产品需求文档：[docs/PRD.md](./docs/PRD.md)
- 技术架构设计：[docs/ARCHITECTURE.md](./docs/ARCHITECTURE.md)

## 开发环境前置要求

### Windows（Phase 1 优先开发平台）
- **Node.js**（推荐 v20+，当前已就绪）
- **WebView2 Runtime**（Windows 11 默认已带）
- **Visual Studio C++ Build Tools**（MSVC v143 + Windows SDK，编译 Tauri 与链接 `sherpa-onnx` 必需）
- **Rust 工具链**（`rustup` / `cargo`）

### macOS（Phase 3 适配平台）
- Xcode Command Line Tools（`xcode-select --install`）
- Rust 工具链（`rustup` / `cargo`）
- Node.js
