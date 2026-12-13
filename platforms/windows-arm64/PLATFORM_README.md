# ShionType · Windows ARM64（高通骁龙 X Elite / Hexagon NPU 版）

## 1. 目标硬件与推理方案
- **目标平台**：Windows 11 on ARM (`aarch64-pc-windows-msvc`)，高通骁龙 X Elite / X Plus / X2 Elite SoC
- **默认 NPU 引擎**：检测到骁龙 X 系列 SoC 时默认推荐 **Qualcomm Hexagon NPU（GenieX / QNN）**
- **默认 NPU 模型**：高通官方预编译 **`Qwen3-4B-Instruct-2507 (QNN W4A16)`**（约 2.49 GB）
- **可选回退引擎**：在安装向导可随时切回 **Oryon ARM64 CPU** / **Adreno OpenCL GPU** / **Vulkan ARM64** 使用 `Qwen3.5 (2B / 4B / 9B GGUF)`
- **语音识别**：`sherpa-onnx` ARM64 原生 CPU（Silero VAD + SenseVoice-Small + Streaming Paraformer）

## 2. 本目录独立开发与打包命令
- **在骁龙 X Elite 本机一键打包**：
  ```powershell
  powershell -ExecutionPolicy Bypass -File .\scripts\build-windows-arm64.ps1
  ```
- **在 x64 主机交叉编译（需已装 VS 2022 C++ ARM64 build tools）**：
  ```powershell
  powershell -ExecutionPolicy Bypass -File .\scripts\build-windows-arm64.ps1 -SkipTests
  ```
- **GitHub Actions 云端自动构建**：已保留 `.github/workflows/build-windows-arm64.yml`（基于 `windows-11-arm` runner）。
- 当前已打包的源码归档位于本目录 `releases/ShionType-0.5.4-win-arm64-npu-src.zip`。
