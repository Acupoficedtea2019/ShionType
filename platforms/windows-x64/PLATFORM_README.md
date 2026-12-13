# ShionType · Windows x64（台式机 / 独立显卡版）

## 1. 目标硬件与推理方案
- **目标平台**：Windows 10 / 11 x86_64（例如 i5-12600KF + RTX 4060 主机或 AMD/Intel 核显设备）
- **默认引擎**：`llama.cpp`（NVIDIA 显卡自动匹配 **CUDA 12.4**；无 N 卡自动适配 **Vulkan / CPU**）
- **默认模型**：`Qwen3.5-4B (Q4_K_M)`（亦可选 `2B` / `9B`）
- **语音识别**：`sherpa-onnx`（Silero VAD + SenseVoice-Small + Streaming Paraformer，本地 CPU）

## 2. 本目录独立开发与打包命令
在本目录 `platforms/windows-x64` 下直接执行：
```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build-windows-x64.ps1
```
或分步执行测试与构建：
```powershell
npm.cmd install
npm.cmd run build
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"
cargo test --release --manifest-path src-tauri/Cargo.toml
npm.cmd run tauri build
```
构建完成的安装包会同时输出到当前目录的 `releases/`。
