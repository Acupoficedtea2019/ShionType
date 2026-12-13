# ShionType

> **你的个人 Vibe Coding 语音输入口** · 基于本地低延迟语音识别 + 本地 / 云端大模型协同的跨平台 AI 语音输入与会议整理桌面工作台（支持 **Windows x64** 与 **macOS Apple Silicon**）。

## 核心能力

- **全链路低延迟语音输入**：全局热键随时呼出，支持边说边实时打字上屏，松手后自动按「**自动 / 极速顺句 / 精细校对 / 结构化纪要 / 邮件汇报**」整理替换，无输入框焦点时自动安全存入剪贴板。
- **Shion（时音）60 FPS Canvas 动态陪伴**：无残影、无抽搐的 60 帧 HiDPI Canvas 动画角色与极简冰蓝气泡，待机从容、书写流畅，支持原地专注交互。
- **双引擎自由切换与物理级隐私隔离**：
  - **本地离线引擎**：`sherpa-onnx`（Silero VAD + SenseVoice-Small + Streaming Paraformer / Whisper-Turbo / Qwen3-ASR）+ `llama.cpp`（Qwen3.5 CUDA / Metal GPU 加速）。
  - **云端引擎**：自动识别 DeepSeek / OpenAI / Anthropic 接口格式；启用前强制隐私确认，本地记录与云端记录物理分文件隔离，互不可见。
- **加密历史总结与会议模式**：
  - **历史总结**：6 位字母数字隐私锁（X25519 + AES-256-GCM 加密落盘 `.shionlog`），上下交替居中时间轴，悬停关键词气泡、滚轮快速切日与后台每日项目复盘。
  - **会议模式**：`Alt+1` 线下单麦 / `Alt+2` 线上双轨内录，本地声纹分离说话人并提炼结构化纪要（`.shionmeet` 共享同一把 6 位隐私锁）。
- **词库热词与智能语音指令**：支持专有热词、常用语口令、动态时间/天气变量、算式补全及句尾直出指令。

## 工程目录

- [platforms/windows-x64](./platforms/windows-x64)：Windows x64 主力版本（CUDA / Vulkan / CPU + NSIS 安装包）
- [platforms/macos-arm64](./platforms/macos-arm64)：macOS Apple Silicon 完整对齐版本（Metal GPU + DMG 安装包）
- [platforms/windows-arm64](./platforms/windows-arm64)：Windows ARM64（骁龙 X Elite / QNN NPU）版本
- [.github/workflows](./.github/workflows)：GitHub Actions 自动构建（Windows x64 `.exe`、Windows ARM64 `.exe` 与 macOS `.dmg`）

## 本地开发与构建

### Windows x64
```powershell
cd platforms\windows-x64
npm ci
npm run build
cargo test --release --manifest-path src-tauri\Cargo.toml
npm run tauri build
```

### macOS Apple Silicon (M1–M4)
```bash
cd platforms/macos-arm64
bash scripts/build-macos-dmg.sh
```
或直接推送代码与 tag 至 GitHub，通过 GitHub Actions 在 `macos-14` 上自动生成 `.dmg` 安装包。

## 开源协议

本项目基于 [MIT License](./LICENSE) 开源（Copyright © 2026 Acupoficedtea）。
