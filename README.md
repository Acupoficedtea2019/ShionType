<a id="top"></a>
<a id="english"></a>

<p align="center">
  <img src="./src-tauri/icons/128x128.png" width="88" height="88" alt="ShionType">
</p>

<h1 align="center">ShionType</h1>

<p align="center"><strong>按住说话，松开后文字就出现在光标处。</strong></p>

<p align="center">
  <img src="https://img.shields.io/badge/Version-v0.9.7-2563EB?style=flat-square" alt="v0.9.7">
  <img src="https://img.shields.io/badge/Windows-x64%20%2F%20ARM64-0EA5E9?style=flat-square" alt="Windows x64 / ARM64">
  <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-475569?style=flat-square" alt="macOS Apple Silicon">
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-10B981?style=flat-square" alt="MIT"></a>
</p>

<p align="center">
  <strong>简体中文</strong> · <a href="./README.en.md">English</a>
</p>

<p align="center">
  <a href="#start">安装与上手</a> ·
  <a href="#shortcuts">快捷键</a> ·
  <a href="#workflows">使用场景</a> ·
  <a href="#privacy">数据与隐私</a> ·
  <a href="#bench">评测</a> ·
  <a href="#dev">参与开发</a>
</p>

ShionType 是一款本地优先的桌面语音输入工具。你可以在编辑器里口述需求，在聊天框里直接输入译文，也可以把一场会议整理成带发言人的逐字稿和纪要。**只装语音包就能离线打字，无需 API Key。**

> **试着在代码编辑器里说一句**
>
> “嗯，帮我看一下登录页，那个，密码输错以后不要清空邮箱，验证码还是要重新发。”
>
> **开启顺句后的效果示例**
>
> 帮我看一下登录页。密码输错以后不要清空邮箱，验证码还是要重新发。

**v0.9.7** 新增中英双向互译和背景媒体回声消除。模型向导会根据电脑配置推荐起步方案。在支持分段整理的模式下，口述长段内容时就能在悬浮窗里看见整理中的草稿。主界面也针对高分屏调整了字号和布局。

<a id="start"></a>

## 第一次使用

### 1. 选择安装包

在 [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) 查找对应平台的安装包。若该版本尚未提供安装包，可查看 [GitHub Actions 构建产物](https://github.com/Acupoficedtea2019/ShionType/actions) 或[从源码构建](#dev)。

| 电脑 | 安装包 | 首次使用 |
| --- | --- | --- |
| Windows · Intel / AMD | x64 `.exe` | 运行安装程序，允许桌面应用使用麦克风 |
| Windows · 骁龙等 ARM 设备 | ARM64 `.exe` | 选择原生 ARM64 包，按向导检测结果选择推理后端 |
| macOS 12+ · Apple Silicon | `.dmg` | 将 ShionType 拖入「应用程序」，按提示检查麦克风、辅助功能和输入监控权限 |

### 2. 选择要下载的模型

打开 **模型引擎 → 能力向导与推荐**。语音识别负责把声音变成文字，整理模型负责顺句、翻译和总结。首次下载需要联网，安装完成后可以离线使用本地模型。

| 你想先做什么 | 在向导里选什么 | 会用到什么 |
| --- | --- | --- |
| 先试试语音打字，或用轻薄本办公 | 安装 227 MB 语音包 | Paraformer 在本机识别，直接输出文字 |
| 在本地完成识别和顺句 | 一键安装全离线起步包 | Paraformer 出草稿，Qwen3-ASR 0.6B 精转，Qwen3 1.7B 整理 |
| 本机识别，交给云端整理 | 先装语音包，再选「配置云端 API」 | 填写服务商、模型和密钥，确认将发送的数据范围 |

向导优先显示适合本机的方案。看到全离线起步包时，也可以选「先只装 227 MB 基础语音包」。这里的 **227 MB 仅指基础语音包**。

<details>
<summary>什么时候需要换模型？</summary>

- **术语多或经常中英混说**，可以用自己的常用句对比 Qwen3-ASR 0.6B 和 1.7B。识别引擎还可选 SenseVoice-Small、Whisper Large v3 Turbo。
- **主要做日常顺句**，可先试 Qwen3-1.7B-Dictation-Polish。**常做长会议总结或深度改写**，可按可用内存和显存试用 Qwen3.5-4B / 9B。
- **硬件加速**取决于模型和设备。可用选项包括 CPU、CUDA、Vulkan 和 Metal，部分骁龙 X 设备可用 GenieX。以向导实际列出的选项为准。
- **云端整理**支持 DeepSeek、OpenAI 和 Anthropic 等接口。可查看 Token 用量与估算费用，实际计费以服务商为准。

</details>

### 3. 说出第一句话

把光标放进记事本或聊天输入框，按住 <kbd>右 Alt</kbd>（Mac 上为 <kbd>右 Option</kbd>），说一句话后松开。第一次建议用空白文档试一下。

如果没有出字，打开 **设置 → 即时语音测试 / 手动输入**，点击「开始语音输入」，说完点「停止并识别」。这里能识别，就检查快捷键和目标窗口焦点。没有声音时，到「语音输入」选择麦克风并检查系统权限。

<a id="shortcuts"></a>

## 默认快捷键

| 操作 | 按键 | 用法 |
| --- | --- | --- |
| 按住说话 | `右 Alt` | 按住录音，松开完成输入 |
| 连续口述 | `Ctrl + Shift + Space` | 按一次开始，再按一次或按 `Enter` 结束 |
| 线下会议 | `Alt + 1` | 开始或结束麦克风录音 |
| 线上会议 | `Alt + 2` | 开始或结束麦克风与系统声音双轨录音 |
| 会议暂停 | `Alt + 3` | 暂停或继续当前会议 |

Mac 上用 `Option` 对应 `Alt`。要改键，展开 **语音输入 → 即时语音输入 → 快捷键**。

<a id="workflows"></a>

## 用在日常工作里

### 把需求说给编程助手，或直接回复英文消息

- **保留中英混说**。口述代码需求时，保持「中英双向互译」关闭。把项目名、库名或常见误听写进「词库与常用语」，例如 `Claude <= 克劳德, 可劳德`。
- **连续翻译**。启用本地或云端整理模型，打开 **语音输入 → 中英双向互译**。说中文输出英文，说英文输出简体中文。只想翻译一句时，可开启「智能语音指令」，试说「明天下午三点开会同步进度，把这句话转换成英文」。
- **选择草稿显示位置**。在「设置」里选「悬浮实时草稿气泡」，可先在气泡里看草稿。选「对话框内实时上屏」时，原文可能先出现在目标输入框。模型不可用时也可能保留原文，发送前请核对译文。
- **边看视频边口述**。「背景媒体回声消除」默认开启。能读取系统播放声音时，它会尝试减弱麦克风收到的外放声。会议双轨录音会独立保留系统声音。

<p align="center">
  <img src="./src/assets/shion/poses/02-listen.png" width="78" alt="时音在倾听">
  <img src="./src/assets/shion/poses/15-vibe-code.png" width="78" alt="时音在记录">
  <img src="./src/assets/shion/poses/10-think.png" width="78" alt="时音在整理">
  <img src="./src/assets/shion/poses/12-success.png" width="78" alt="时音提示完成">
  <br>
  <sub>点击「语音输入」页的时音（Shion），可以查看今天说了多少句。偏爱简洁界面，也可以在「设置」里换成「简单音律」。</sub>
</p>

### 让下一次输入少改几个字

在 **历史总结 → 个人记忆与学习** 查看纠错规则、高频词和应用偏好。启用自动学习后，手动修正历史文本可以生成候选规则。也可以检查从外部输入框捕获的修改，采纳或忽略建议。符合条件的候选若未处理，次日可能自动生效。

还可以按自己的习惯设置常用语和整理方式。

- 在「词库与常用语」里给「日报开头」绑定 `【日报 {{date}}】`，说出口令就能带上当天日期。团队已有术语表时，可按[词库模板](./docs/glossary-template.md)导入 Markdown 或 TXT 文件。
- 打开「智能算式补全」，说「十加二十一等于」，可在本机直接算出结果。
- 想定制纪要格式或顺句风格，可在「系统提示词管理」里修改对应的提示词。

### 会后找回一句话，或回顾一天的工作

在 **语音输入 → 会议记录** 选择单麦或双轨录制。Windows 支持系统声音内录，Mac 的双轨录制需配置 BlackHole 2ch。首次区分发言人可能需要下载额外模型。录制前请征得参会人同意。

散会后可查看逐字稿，点击发言人姓名批量改名，再用整理模型生成纪要并导出 Markdown。平时的口述记录则可以在 **历史总结 → 时间轴复盘** 按项目查看，依据时间戳回查原话，或导出当天记录。

<p align="center">
  <a href="./docs/screenshots/zh/personal-memory.png"><img src="./docs/screenshots/zh/personal-memory.png" width="48%" alt="个人记忆中的纠错规则和高频词"></a>
  <a href="./docs/screenshots/zh/timeline-review.png"><img src="./docs/screenshots/zh/timeline-review.png" width="48%" alt="按项目分组的时间轴复盘"></a>
  <br>
  <sub>个人记忆与时间轴复盘 · 点击放大。截图来自 v0.9.6，部分入口已调整。</sub>
</p>

更多界面参考　[语音输入](./docs/screenshots/zh/voice-input.png) · [模型引擎](./docs/screenshots/zh/dual-engine.png) · [会议纪要](./docs/screenshots/zh/meeting-minutes.png) · [悬浮窗](./docs/screenshots/zh/appearance-overlay.png)

<a id="privacy"></a>

## 数据与隐私

| 模式 | 数据如何处理 |
| --- | --- |
| 本地识别与整理 | 安装好所需模型后，听写和本地整理都能离线运行。下载模型、启用天气查询等功能会联网。 |
| 云端整理 | 语音仍在本机转写。整理、翻译、云端记录总结和会议纪要会把相应文本及所需上下文发给配置的服务商。默认不附加本地热词表，可单独授权。 |
| 历史与会议 | 本地模式和云端模式的记录在本机分开保存。启用隐私锁后，历史日志与会议归档可加密保存。密码为 6 位，需同时包含字母和数字。 |

**请保管好隐私密码。** 忘记密码后无法找回原加密记录，重置会清空历史和会议数据。导出的 Markdown 是可读文本，请单独保管。

<a id="bench"></a>

## 识别表现

一次本地 CUDA 测试使用 Paraformer 与 Qwen3-ASR 1.7B GGUF，整理模型为 Qwen3-1.7B-Dictation-Polish Q6_K。测试共 **32 段音频、34.1 分钟**，包含普通话、中英混说、英文演讲和多人会议。

| 指标 | 结果 | 如何理解 |
| --- | ---: | --- |
| 识别准确率，按样本平均 | 88.82% | 每段音频权重相同 |
| 识别准确率，按参考文本长度加权 | 82.73% | 按参考文本总量计算，长段影响更大 |
| 尾部召回率 | 93.23% | 核对参考文本末尾的内容是否出现在转录末尾 |
| 平均实时率 RTF | 0.112× | 各段识别耗时与音频时长之比的平均值，不含整理和上屏时间 |

<details>
<summary>查看分组表现、测试方法和局限</summary>

| 语料 | 片段数 | 识别准确率，按参考文本长度加权 |
| --- | ---: | ---: |
| FLEURS · 普通话 | 8 | 98.67% |
| WeNet · 中文口语与讲课 | 6 | 97.47% |
| TED · 英文演讲 | 5 | 90.63% |
| ASCEND · 中英混说 | 5 | 80.33% |
| AISHELL-4 · 多人会议 | 8 | 77.53% |

数据来自 ShionType-Bench 于 2026-12-19 19:54 生成的本地报告。180 秒以内使用双阶段听写，更长的音频按语音活动分段转录。评测先统一部分数字写法，再按中文字和英文词计算替换、插入和删除。会议片段只来自两场会议。基准工具和原始音频独立于此仓库。文件评测未测量从松开快捷键到文字上屏的等待时间。

整理后按去除口水词的参考文本对齐，样本平均准确率为 **86.76%**。这种计分会惩罚部分合理改写，也不能完整衡量语义保真度。Fact Guard 会在常规整理流程中检查数字、否定词和标识符等内容。重要金额、条件和人名仍建议对照原文核实。

</details>

<a id="dev"></a>

## 从源码运行与参与开发

桌面端使用 Tauri 2、Rust、React 19 和 TypeScript。请准备 Node.js 20、稳定版 Rust 和对应平台的 Tauri 构建工具。原生依赖使用 sherpa-onnx 2.0.4。按下方平台工作流准备匹配架构的静态库，并将 `SHERPA_ONNX_LIB_DIR` 指向解压后的 `lib` 目录。

[Windows x64](./.github/workflows/build-windows-x64.yml) · [Windows ARM64](./.github/workflows/build-windows-arm64.yml) · [macOS Apple Silicon](./.github/workflows/build-macos-dmg.yml)

在仓库根目录安装依赖并启动桌面端。

```sh
npm ci
npm run tauri dev
```

提交前可运行 `npm run build` 检查前端，运行 `cargo test --release --manifest-path src-tauri/Cargo.toml` 执行 Rust 测试。Windows x64 的[打包脚本](./scripts/build-windows-x64.ps1)会停止名为 `shion-type` 和 `llama-server` 的进程，日常开发可直接使用上面的命令。

| 想了解或改进 | 从这里开始 |
| --- | --- |
| 录音与回声消除 | [音频采集](./src-tauri/src/infra/audio_capture.rs) · [回声消除](./src-tauri/src/infra/aec.rs) |
| 实时草稿、精转与上屏 | [语音识别](./src-tauri/src/asr.rs) · [听写流程](./src-tauri/src/services/dictation.rs) |
| 顺句、翻译与事实保护 | [文本处理流程](./src-tauri/src/pipeline/mod.rs) · [模型调用](./src-tauri/src/llm.rs) · [Fact Guard](./src-tauri/src/fact_guard.rs) |
| 个人记忆与会议 | [纠错学习](./src-tauri/src/personal_memory.rs) · [会议处理](./src-tauri/src/services/meeting_svc.rs) |
| 桌面界面与模型安装 | [功能页面](./src/features/) · [安装向导](./src/features/engine/ModelCapabilityHub.tsx) · [硬件检测](./src-tauri/src/installer.rs) |

反馈识别问题时，请附上系统、版本、模型、输入模式，以及脱敏后的「期望文本 / 原始识别 / 整理结果」。反馈延迟时，请分别说明首次和后续输入的耗时，并注明是文件转录还是松键到上屏。请勿提交密钥或私人录音。

[架构说明](./docs/ARCHITECTURE.md) · [架构图](./docs/diagrams/architecture-zh.svg) · [听写流程图](./docs/diagrams/workflow-zh.svg) · [产品设计](./docs/PRD.md)

## 致谢与许可

感谢以下项目、模型和字体的作者与维护者。

- [OpenTypeless](https://github.com/tover0314-w/opentypeless)、[Handy](https://github.com/cjpais/Handy)、[Tauri](https://github.com/tauri-apps/tauri)、[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx)、[llama.cpp](https://github.com/ggml-org/llama.cpp)
- [whisper.cpp](https://github.com/ggml-org/whisper.cpp)、[GenieX](https://github.com/qualcomm/GenieX)、[BlackHole](https://github.com/ExistentialAudio/BlackHole)、[Nunito](https://github.com/googlefonts/nunito)、[Resource Han Rounded CN](https://github.com/CyanoHao/Resource-Han-Rounded)
- [Qwen3](https://github.com/QwenLM/Qwen3)、[Qwen3.5](https://huggingface.co/unsloth)、[Qwen3-ASR](https://github.com/QwenLM/Qwen3-ASR)、[Qwen3-1.7B-Dictation-Polish](https://huggingface.co/liangyue36/qwen3-1.7b-dictation-polish-GGUF)
- [Paraformer](https://github.com/modelscope/FunASR)、[SenseVoice](https://github.com/FunAudioLLM/SenseVoice)、[Whisper-Large-v3-Turbo](https://github.com/openai/whisper)、[Silero VAD](https://github.com/snakers4/silero-vad)、[pyannote](https://github.com/pyannote/pyannote-audio)、[3D-Speaker](https://github.com/modelscope/3D-Speaker)

ShionType 源码采用 [MIT 许可证](./LICENSE)。第三方模型、运行时与字体遵循各自的许可条款。

<p align="center"><a href="#top">返回顶部</a></p>
