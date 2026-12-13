# ShionType 多平台独立工程目录

为了方便后续按平台单独迭代、优化模型后端与独立发版，根目录保持原有共享工作区（桌面快捷方式等仍可直接使用），同时在 `platforms/` 下拆分出三个**完全独立、互不干扰**的平台子工程目录：

| 平台子目录 | 目标设备与架构 | 默认推理后端 | 默认大模型 | 打包脚本 / 产物归档 |
| :--- | :--- | :--- | :--- | :--- |
| [`windows-x64/`](./windows-x64/) | Windows 10/11 x64（独显/核显主机） | NVIDIA CUDA 12.4 / Vulkan / CPU | `Qwen3.5-4B` (Q4_K_M GGUF) | `scripts/build-windows-x64.ps1` · `releases/` |
| [`windows-arm64/`](./windows-arm64/) | Windows 11 ARM64（骁龙 X Elite / Plus） | **Hexagon NPU（GenieX / QNN）**，可选 Oryon CPU / Adreno OpenCL | **`Qwen3-4B-Instruct-2507`** (QNN W4A16)，可选 Qwen3.5 GGUF | `scripts/build-windows-arm64.ps1` · `releases/` |
| [`macos-arm64/`](./macos-arm64/) | macOS Apple Silicon（M1–M4） | **Apple Metal GPU** 统一内存加速 | `Qwen3.5-4B` (Q4_K_M GGUF) | `scripts/build-macos-dmg.sh` · `releases/` |

> **使用方式**：后续需要针对某一个平台单独优化 UI、模型参数、系统 API 或修复问题时，直接把编辑器/终端切到对应的 `platforms/<平台>/` 目录即可独立编译、运行单元测试和打包，互不影响。
