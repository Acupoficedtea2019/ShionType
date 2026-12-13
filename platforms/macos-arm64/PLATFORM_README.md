# ShionType · macOS Apple Silicon（M1–M4 Metal 加速版）

## 1. 目标硬件与推理方案
- **目标平台**：macOS Apple Silicon (`aarch64-apple-darwin`)，支持 Apple Silicon M1–M4（Metal GPU 统一内存加速）及 Intel Mac。
- **推理与语音方案**：
  - 本地引擎：`llama.cpp` + **Apple Metal GPU**，`Qwen3.5-4B (Q4_K_M)`（32GB+ 内存自动推荐 `9B`，`< 14GB` 推荐 `2B`）
  - 云端引擎：支持 DeepSeek / OpenAI / Anthropic 格式自动识别与本地离线引擎物理隔离
  - 前置 ASR：`Silero VAD` + `SenseVoice-Small` + `Streaming Paraformer`（支持按需切换 Whisper-Large-v3-Turbo / Qwen3-ASR）
- **macOS 专属特性**：
  - **Shion（时音）60 FPS Canvas 悬浮窗 & 极简冰蓝气泡**、跨应用 Shift+Left 原位选区替换与安全剪贴板保护
  - **全局热键（含会议模式 `Alt+1` / `Alt+2`）**、辅助功能 / 输入监控 / 麦克风权限引导
  - 线上双轨会议内录自动检测虚拟声卡（如 BlackHole 2ch），也可直接使用线下单麦会议模式
  - `.dylib` 版本符号链接自动自愈

## 2. 本目录独立开发与打包命令
在 macOS 终端进入本目录 `platforms/macos-arm64` 后执行：
```bash
export SHERPA_ONNX_ARCHIVE_DIR="$HOME/sherpa-cache"
bash scripts/build-macos-dmg.sh
```
或直接通过仓库根目录下的 `.github/workflows/build-macos-dmg.yml` 在 GitHub Actions (`macos-15`) 云端自动构建并生成 `.dmg` 安装包。
