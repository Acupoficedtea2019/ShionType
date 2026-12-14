# Windows ARM64（骁龙 X Elite SoC）适配方案

## 1. 结论摘要

**完全支持 Windows ARM64（骁龙 X Elite SoC），业务代码几乎无需改动，但不能直接将当前 `x86_64 + NVIDIA CUDA 12.4` 编译产物拷贝过去运行。**

- **不能直接拷贝的原因**：
  1. 当前 `shion-type.exe` 为 `x86_64` 架构，且内置 `llama-server.exe` 为 **NVIDIA CUDA 12.4** 构建；骁龙 X Elite 采用 **ARM64 + Qualcomm Adreno GPU**，CUDA 无法运行。
  2. 即使通过 Windows 11 ARM 的 Prism 转译层运行 x64 程序，ASR 与本地大模型推理也会出现明显降速与额外功耗。
- **原生 ARM64 可行性**：本项目所使用的客户端框架、Win32 底层 API、ASR 静态库及 LLM 推理引擎均已原生支持 `aarch64-pc-windows-msvc`，只需补齐下载脚本/启动参数适配并重新编出 ARM64 原生二进制即可。

---

## 2. 全链路原生支持核验

| 组件 | 适配状态 | 说明 |
| --- | --- | --- |
| **Rust + Tauri v2 + WebView2 + Win32 底层** | 原生支持 | `WH_KEYBOARD_LL`、`SendInput`、`WS_EX_NOACTIVATE`、`cpal`、`arboard` 等全部原生支持 `aarch64-pc-windows-msvc`，业务逻辑 100% 复用 |
| **ASR（`sherpa-onnx 2.0.4`）** | 原生支持 | 官方内置 Windows ARM64 静态预编译库（`sherpa-onnx-v2.0.4-win-arm64-static-MT-Release-lib.tar.bz2`）；`Streaming Paraformer` + `SenseVoice-Small INT8` + `Silero VAD` ONNX 模型跨架构通用 |
| **LLM 引擎（`llama.cpp` 基线 `b13171`）** | 原生支持 | 官方直接提供 3 个 Windows ARM64 原生预编译包，按需选用其一即可（见下表） |
| **本地模型权重** | 跨架构通用 | 现有的 `models/asr/` ONNX 模型与 `models/llm/Qwen3.5-4B-Q4_K_M.gguf`（或轻量档 `Qwen3.5-2B-Q4_K_M.gguf`）直接复用，无需重新量化或转换 |

### `llama.cpp`（`b13171`）Windows ARM64 官方预编译包对比

| 预编译包 | 体积（约） | 加速后端 | 特点与建议 |
| --- | --- | --- | --- |
| `llama-b13171-bin-win-cpu-arm64.zip` | ~13 MB | Oryon CPU（NEON / 点积优化） | **推荐默认**，最稳且吞吐通常最高 |
| `llama-b13171-bin-win-opencl-adreno-arm64.zip` | ~14.1 MB | Qualcomm Adreno GPU（OpenCL） | CPU 占用更低、温控表现更好 |
| `llama-b13171-bin-win-vulkan-arm64.zip` | ~25.3 MB | Vulkan 通用 GPU | 通用 GPU 备选方案 |

---

## 3. 骁龙 X Elite 性能与模型选型建议

基于骁龙 X Elite（12 核 Oryon CPU + Adreno X1-85 GPU + LPDDR5x 统一内存）的硬件特性：

- **ASR（双引擎）**：`Streaming Paraformer` 实时流式识别 + `SenseVoice-Small INT8` 精校在 Oryon ARM64 CPU 上非常轻快，基本无体感延迟。
- **LLM（`Qwen3.5-4B-Q4_K_M.gguf`）**：
  - **原生 ARM64 CPU 模式**：预计约 **18–35 tok/s**，整理 30–50 字口语短句约 **1–1.8 秒**。
  - **Adreno OpenCL 模式**：预计约 **10–20 tok/s**，CPU 负载更低、机身更凉快。
  - **电池/极致响应备选**：若希望在续航模式下获得亚秒级响应，可直接将模型切换为 `Qwen3.5-2B-Q4_K_M.gguf`（预计约 **35–60 tok/s**），无需修改代码逻辑。

---

## 4. 后续落地改造清单（仅 2 步）

### 步骤 A：适配下载脚本与 `llama-server` 启动参数

1. **下载脚本适配（`scripts/download-models.ps1`）**
   - 根据系统架构（`$env:PROCESSOR_ARCHITECTURE`）或显式参数（例如 `-Backend cpu-arm64 | opencl-adreno-arm64 | vulkan-arm64 | cuda-12.4`）自动拉取对应的 `llama-server` 预编译压缩包并解压到 `models/bin/llama-server/`。
   - 保持 `models/asr/` 与 `models/llm/` 的模型下载逻辑完全不变。
2. **启动参数适配（`src-tauri/src/llm_server.rs` 与 `src-tauri/src/state.rs`）**
   - 当前 `LlamaServerHandle::spawn` 硬编码了 `"-ngl", "99"`（面向 NVIDIA CUDA 全量卸载）。
   - 需要在 `AppConfig` / 启动逻辑中将其改为可配置或按后端/目标架构自动适配：
     - **ARM64 CPU 模式（`cpu-arm64`）**：使用 `"-ngl", "0"`，并按机器核心数设置合理的线程数（如 `"-t", "8"` ~ `"10"`）。
     - **GPU 卸载模式（`opencl-adreno-arm64` / `vulkan-arm64` / `cuda-12.4`）**：保留 `"-ngl", "99"`。
   - 避免在非 CUDA 环境下因参数写死而导致性能异常或启动报错。

### 步骤 B：编译原生 Windows ARM64 二进制

提供以下任一构建方式即可：

1. **方式一：在骁龙 X Elite 本机直接编译（最简单）**
   - 安装 Rust（`aarch64-pc-windows-msvc`）、Visual Studio 2022 Build Tools（勾选 ARM64 C++ 生成工具工作负载）、Node.js（Windows ARM64 版）。
   - 在项目根目录执行：
     ```powershell
     npm.cmd run tauri build -- --no-bundle
     ```
2. **方式二：在当前 x64 主机交叉编译**
   - 在 Visual Studio 2022 Build Tools 中补装 `MSVC v143 - VS 2022 C++ ARM64 build tools`。
   - 添加 Rust ARM64 目标并执行构建：
     ```powershell
     rustup target add aarch64-pc-windows-msvc
     npm.cmd run tauri build -- --no-bundle --target aarch64-pc-windows-msvc
     ```
   - 产物路径：`src-tauri/target/aarch64-pc-windows-msvc/release/shion-type.exe`。

---

## 5. 验收检查清单

- [ ] 打开 Windows 任务管理器 → 详细信息，确认 `shion-type.exe` 与 `llama-server.exe` 的“平台/体系结构”均为 **ARM64**（而非走 Prism 转译的 `x64`）。
- [ ] 启动后确认 `llama-server` 的 `/health` 接口正常就绪，主界面 LLM 状态转为在线。
- [ ] 验证热键悬浮球（无黑底/无黑框）、2-Pass 语音识别（实时草稿 + 松手精校）、阿拉伯数字与分点结构化整理、以及 `logs/YYYY-MM-DD.md` 日志写入全部正常。
- [ ] 在目标骁龙 X Elite 设备上实测对比 `cpu-arm64` 与 `opencl-adreno-arm64` 的生成速度（tok/s）与机身发热，择优设为默认后端。
