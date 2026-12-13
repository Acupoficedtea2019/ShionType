# ShionType 技术架构设计文档（ARCHITECTURE）

## 1. 总体架构与数据流

ShionType 采用 **Tauri v2（Rust 核心 + React/TypeScript UI）+ 双本地推理引擎** 的桌面端架构：
- **ASR（听得快）**：`sherpa-onnx` 以 Rust 进程内绑定运行在 CPU 上，直接消费麦克风 16kHz PCM 音频流，实现低延迟流式预览且不抢占 GPU 显存。
- **LLM（理得顺）**：`llama.cpp` (`llama-server`) 以 Tauri Sidecar 进程运行（支持 Windows CUDA、macOS Metal 与 CPU 回退），通过本地 HTTP SSE 提供 OpenAI 兼容接口运行 **`Qwen3.5-4B`**。
- **平台薄适配层**：仅将无焦点窗口、全局热键监听、剪贴板保护粘贴与推理二进制分发抽离为平台适配模块，其余业务状态机与界面逻辑在 Windows 和 macOS 间共享。

```mermaid
flowchart TD
    UI["前端 UI (React + TypeScript)<br/>极速悬浮条 / 诊断工作台 / 设置与词典"]
    Core["Tauri v2 Rust 核心层<br/>双模式状态机 / 音频采集 / 粘贴调度 / 草稿落盘"]
    Platform["平台薄适配层<br/>Windows Win32 / macOS Cocoa 与 Accessibility"]
    ASR["进程内 ASR 引擎 (sherpa-onnx)<br/>Silero VAD + Streaming Paraformer"]
    LLM["Sidecar LLM 引擎 (llama-server)<br/>Qwen3.5-4B CUDA / Metal / CPU"]
    Store["本地持久化存储<br/>离线模型目录 / 热词词表 / 会议草稿与历史"]

    UI <-->|"IPC Commands & Events (实时流式推送)"| Core
    Core <--> Platform
    Core -->|"16kHz 单声道 PCM 帧"| ASR
    ASR -->|"流式增量文本 & VAD 分句"| Core
    Core -->|"本地 HTTP SSE (enable_thinking=false)"| LLM
    LLM -->|"流式纠错与整理结果"| Core
    Core <--> Store
```

---

## 2. 关键技术选型决策（ADR）

### ADR-01：桌面端框架选用 Tauri v2（Rust + React/TypeScript/Vite）
- **决策**：采用 Tauri v2 构建桌面主程序与前端界面。
- **原因**：
  - 内存占用低、安装包体积极小，适合作为后台常驻输入辅助工具；
  - 前后端分离清晰，前端（React + TypeScript）可高效构建高精致度的透明悬浮条与可折叠诊断工作台；
  - 原生支持 Windows 与 macOS 双端构建，Rust 后端方便直接调用操作系统底层窗口与输入 API。

### ADR-02：`sherpa-onnx` 采用 Rust 进程内绑定
- **决策**：通过官方 `sherpa-onnx` Rust crate 在 Tauri Rust 进程内直接嵌入 ASR 引擎，而非拆分为独立 CLI 子进程。
- **原因**：
  - 音频采集（`cpal`）产生的高频 16kHz PCM 数据帧可直接零序列化开销送入 `OnlineRecognizer` / `SileroVAD`，消除跨进程管道延迟；
  - 方便在“极速模式”和“诊断模式”之间以同一套音频流无缝切换“流式预览”与“VAD 断句落盘”。
- **构建依赖**：Windows 环境下编译链接 `sherpa-onnx` C/C++ 预编译库需安装 **Visual Studio C++ Build Tools（MSVC v143 + Windows SDK）**（不支持 MinGW）。

### ADR-03：`llama.cpp` (`llama-server`) 采用 Tauri Sidecar (`externalBin`)
- **决策**：将 `llama-server` 打包为 Tauri Sidecar 子进程（同时配置兼容标准 OpenAI 本地接口，保留对接 Ollama 或 macOS `mlx-lm` 的灵活性）。
- **原因**：
  - **进程与故障隔离**：大模型显存/内存管理复杂，Sidecar 隔离可确保即使推理服务异常或切换模型重启，也不会拖垮桌面主界面与未保存的会议草稿；
  - **开箱即用**：用户无需预先安装 Ollama 或 Python 环境，配合离线模型包即可在内网直接使用；
  - **一套模型通吃双端**：同一份 `Qwen3.5-4B` GGUF 量化文件同时支持 Windows CUDA（RTX 4060）、macOS Metal（M4）与纯 CPU 回退。

---

## 3. `Qwen3.5-4B` 低延迟推理与长会议上下文设计

### 3.1 `llama-server` 启动与请求规范
为压榨出极速模式的亚秒级体感，启动与请求必须满足以下配置：

1. **强制关闭思考模式（关键）**
   - Qwen3 / Qwen3.5 系列支持推理思考，若不关闭会在润色前生成大量 `<think>` 内容导致延迟飙升。
   - Sidecar 启动参数中显式传入：
     ```bash
     --chat-template-kwargs '{"enable_thinking":false}'
     ```
   - *(注：在 Windows PowerShell 手动调试时需注意引号转义 `{\"enable_thinking\":false}`；Rust `Command::args` 传参可直接传递原始参数字符串，不受 shell 引号解析影响。)*
   - 同时在每次 `/v1/chat/completions` 请求体中兜底携带：
     ```json
     {
       "chat_template_kwargs": { "enable_thinking": false }
     }
     ```
2. **启用前缀 KV Cache 复用（`--cache-prompt`）**
   - 将固定的“整理角色指令 + 用户自定义热词词典”置于 System Prompt 前部；开启 `--cache-prompt` 后，首轮计算完成即常驻 KV Cache，后续短句只需预填充新增语音文本，可将首字响应时间（TTFT）压缩至 ~80–150ms。
3. **硬件卸载与上下文配置**
   - **RTX 4060 8GB / Mac M4 16GB**：开启 `-ngl 99`（全层卸载至 GPU/Metal）。
   - **上下文窗口**：默认 `-c 8192`（足以覆盖 10~20 分钟会议的 3,000~5,000 中文字符）；针对长会议场景可扩展至 `-c 16384` 并启用 KV Cache 量化（`-ctk q8_0 -ctv q8_0`）以控制显存/内存占用。

### 3.2 10~20 分钟短会议防丢与超长策略
- **实时草稿落盘**：诊断模式下，每经过 Silero VAD 分句提交一条文本，立即以增量方式写入本地草稿文件（如应用数据目录下的 `drafts/<session_id>.jsonl`），记录 `seq`、`start_ms`、`end_ms`、`raw_text`。即使发生崩溃，重启后可完整恢复。
- **上下文分块（Map-Reduce）兜底**：
  - 20 分钟正常语速中文口述通常在 3,000~5,000 字左右，大部分场景可由 `Qwen3.5-4B` 单次整段整理完成（保证全局人称、术语和逻辑连贯）。
  - 若会议超时或文本 token 超过当前安全上下文阈值（如 > 6,000 tokens），自动按话题段落/时间切片分块校对，最后合并或生成结构化总结。

### 3.3 Prompt 约束设计原则
- **极速模式 System Prompt**：强调“仅输出整理后的最终文本，不加任何解释、前缀或引号；保留说话人原意与技术术语；仅做口水词清理、同音字纠错、标点恢复与语序微调”。
- **诊断模式多模板**：通过切换独立模板 Prompt，分别输出“精细校对版”、“结构化纪要（结论 + 分点 + 待办）”或“正式汇报/邮件格式”。

---

## 4. 跨平台薄适配层设计（Windows vs macOS）

Rust 层定义统一 trait/接口（位于 `src-tauri/src/platform/`），通过条件编译 `#[cfg(target_os = "windows")]` 与 `#[cfg(target_os = "macos")]` 隔离平台差异：

| 适配能力 | Windows 实现方案 | macOS 实现方案 |
| :--- | :--- | :--- |
| **无焦点悬浮窗** | Win32 `WS_EX_NOACTIVATE` + `WS_EX_TOPMOST`（确保弹出与更新时不夺走微信/IDE 焦点） | Cocoa 非激活 `NSPanel`（`NSWindowStyleMaskNonactivatingPanel` + 浮动层级） |
| **全局热键（含长按检测）** | Windows 底层键盘钩子（`WH_KEYBOARD_LL`）或热键监听（精确捕获 KeyDown / KeyUp） | `CGEventTap` 监听全局按键按下与抬起（首次启动引导用户开启“辅助功能”权限） |
| **剪贴板保护粘贴** | 读取/备份当前剪贴板 → 写入成品 → `SendInput` 发送 `Ctrl+V` → 延时（默认 ~120ms，可配）还原原剪贴板 | 读取/备份 `NSPasteboard` → 写入成品 → `CGEvent` 发送 `Cmd+V` → 延时还原原剪贴板 |
| **Sidecar 二进制命名** | `src-tauri/binaries/llama-server-x86_64-pc-windows-msvc.exe`（附带 CUDA DLL 或静态构建） | `src-tauri/binaries/llama-server-aarch64-apple-darwin`（Metal 加速） |

---

## 5. 规划项目目录结构

```text
shion-type/
├── docs/
│   ├── PRD.md                    # 产品需求文档
│   └── ARCHITECTURE.md           # 技术架构设计文档
├── src/                          # React + TypeScript 前端界面
│   ├── windows/
│   │   ├── OverlayBar.tsx        # 极速模式：无焦点悬浮实时转写条
│   │   ├── ReviewWorkbench.tsx   # 诊断模式：可折叠会议工作台
│   │   └── SettingsModal.tsx     # 设置、热词词典与离线模型管理
│   ├── components/
│   └── stores/
├── src-tauri/                    # Tauri v2 Rust 核心后端
│   ├── binaries/                 # Sidecar 二进制（不入 Git）
│   └── src/
│       ├── audio/                # cpal 麦克风采集与 16kHz 重采样（预留系统内录）
│       ├── asr/                  # sherpa-onnx 集成（Silero VAD + Streaming Paraformer）
│       ├── llm/                  # llama-server Sidecar 生命周期管理与 SSE 客户端
│       ├── platform/             # Windows / macOS 薄适配层（热键、无焦点窗、粘贴）
│       ├── state/                # 双模式状态机（Idle / Listening / Polishing / Reviewing）
│       └── storage/              # 配置、热词词典与会议草稿落盘
├── models/                       # 本地离线模型目录（不入 Git）
├── scripts/                      # 开发辅助脚本（模型校验、打包准备）
├── README.md
└── .gitignore
```
