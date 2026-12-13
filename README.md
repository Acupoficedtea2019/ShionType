<p align="center">
  <img src="./src-tauri/icons/128x128.png" width="88" height="88" alt="ShionType 应用图标">
</p>

<h1 align="center">ShionType</h1>

<p align="center"><strong>按住说话，让时音把整理好的文字写到光标处。</strong></p>

<p align="center">
  <a href="#快速开始">快速开始</a> ·
  <a href="#默认快捷键">快捷键</a> ·
  <a href="#本地模型">本地模型</a> ·
  <a href="#词库与口令">词库与口令</a> ·
  <a href="#会议与历史记录">会议记录</a> ·
  <a href="#数据与隐私">数据与隐私</a> ·
  <a href="#从源码运行">源码构建</a>
</p>

ShionType 是一款支持离线听写的桌面语音输入工具。你可以在编辑器里向编程助手口述需求，在聊天框里回复消息，或在文档里整理会议笔记。

**语音识别和文字整理都可以在本机完成。** 说话时，你能实时看到转写草稿。松开快捷键后，本地小模型会根据识别结果去除口头禅、修正同音字、补标点并分段。本地模型安装好后，日常听写无需联网，也无需 API Key。

| 场景 | 你说的话 | 整理结果示例 |
| :---: | :--- | :--- |
| <img src="./src/assets/shion/poses/15-vibe-code.png" width="76" alt="时音举起代码标记"><br>口述需求 | 嗯，那个登录页改两处啊，第一记住上次用的邮箱，第二密码输错了别清空邮箱。 | 1. 记住上次登录使用的邮箱。<br>2. 密码输入错误时，保留邮箱。 |
| <img src="./src/assets/shion/poses/03-write-a.png" width="76" alt="时音在笔记本上书写"><br>英文回复 | 明天下午三点开会同步进度，**把这句话转换成英文**。 | Let's meet at 3 p.m. tomorrow to go over our progress. |
| <img src="./src/assets/shion/poses/12-success.png" width="76" alt="时音竖起大拇指"><br>口述算式 | 两百乘以百分之十五等于 | `200*15%=30` |

## 快速开始

在 [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) 查找适合你电脑的安装包。若发布页没有对应文件，可查看 [GitHub Actions](https://github.com/Acupoficedtea2019/ShionType/actions) 中成功构建的 **Artifacts**，或[从源码运行](#从源码运行)。

| 平台 | 安装包 | 本地推理后端 |
| --- | --- | --- |
| [Windows 10 / 11 x64](./platforms/windows-x64/) | NSIS 安装程序 `.exe` | CUDA、Vulkan 或 CPU |
| [macOS 12+ · Apple Silicon](./platforms/macos-arm64/) | 打开 `.dmg`，将应用拖入「应用程序」 | Metal |
| [Windows 11 ARM64](./platforms/windows-arm64/) | ARM64 安装程序 `.exe` | OpenCL、Vulkan、CPU，骁龙 X 系列还可选 QNN / GenieX |

以下说明基于当前主分支的 **v0.9.5.8** 源码。

### 第一次用本地模型听写

1. **选择本地引擎。** 首次启动时，安装向导预选了云端引擎。点击「本地引擎（纯离线）」，即可跳过 API Key 配置。
2. **准备模型。** 先用标有「推荐本机」的配置，确认模型存放目录，点击「开始安装并适配」。已有完整模型目录时，可以选择「导入本地离线模型目录」。
3. **检查权限和状态。** 允许应用使用麦克风。macOS 还需开启「辅助功能」和「输入监控」。打开「模型引擎」，确认显示「语音识别就绪」和「整理模型运行中」。
4. **试说一句。** 把光标放进空白文档，按住右侧 <kbd>Alt</kbd>（Mac 用右侧 <kbd>Option</kbd>），说「嗯，明天下午三点开会」，然后松开。等文字整理完成后再移动光标。

## 默认快捷键

| 操作 | Windows | macOS | 如何结束 |
| --- | --- | --- | --- |
| 按住说话 | 右侧 `Alt` | 右侧 `Option` | 松开按键 |
| 连续输入，按停顿分段 | `Ctrl + Shift + Space` | `Control + Shift + Space` | 再按一次组合键或按回车 |
| 线下会议，录制麦克风 | `Alt + 1` | `Option + 1` | 再按一次组合键 |
| 线上会议，录制麦克风和系统声音 | `Alt + 2` | `Option + 2` | 再按一次组合键 |

在「语音输入」里可以更换快捷键、选择麦克风。默认的「自动」模式会根据口述长度和内容选择整理方式。点击「自动」可手动切换到 **极速顺句、精细校对、结构化纪要、邮件汇报**。平时聊天不想在句末加句号，可以选择「轻量口语」。

在「外观」里可以切换时音（Shion）和极简气泡。如果不想让中间草稿出现在输入框里，选择「悬浮实时草稿气泡」。看到「已复制到剪贴板」提示时，回到目标输入框粘贴即可。

## 本地模型

```mermaid
flowchart LR
    A["麦克风"] --> B["本地语音识别"]
    B --> C["热词纠正与指令识别"]
    C --> D["本地规则直接处理"]
    C --> E["本地小模型整理"]
    C -. 可选 .-> F["云端 API 整理"]
    D --> G["输入框或剪贴板"]
    E --> G
    F --> G
```

语音识别（ASR）和文本整理（LLM）可以分别配置。专有名词经常听错时，先试[热词](#词库与口令)或更换识别模型。识别准确但语气不合适时，调整整理模板或系统提示词即可。

- **语音识别**使用 `sherpa-onnx`。Silero VAD 检测停顿，Streaming Paraformer 生成实时草稿，默认由 **SenseVoice-Small** 完成第二遍识别。「模型引擎」里还可选择 Qwen3-ASR 0.6B / 1.7B 或 Whisper Large v3 Turbo。macOS 和 Windows ARM64 使用 Whisper 时需自行准备 `whisper-server`。
- **文本整理**通常通过 `llama.cpp` 的 `llama-server` 在本机运行 **Qwen3.5**。常用语、算式和部分简单短句可以直接按规则输出，省去一次模型推理。

| Qwen3.5 模型 | 权重大小（约） | 如何选择 |
| --- | ---: | --- |
| 2B | 1.19 GB | 轻薄本、核显或主要使用 CPU，优先节省内存 |
| 4B | 2.55 GB | 日常听写、中英混排和一般文档整理 |
| 9B | 5.29 GB | 内存或显存充足，经常整理长文和复杂术语 |

表中仅计 GGUF Q4_K_M 权重。首次安装还需约 **455 MB** 的基础识别模型，以及所选平台的推理程序。

**骁龙 X 系列**选择 NPU 加速时，向导会引导安装 GenieX，并导入与芯片匹配的 Qwen3-4B-Instruct-2507（QNN W4A16）模型。如需使用表中的 GGUF 模型，可切换到 CPU、OpenCL 或 Vulkan。

<details>
<summary>如何把使用 llama.cpp 的模型带到离线电脑上？</summary>

先在相同系统和架构的联网电脑上完成安装，选用与目标电脑兼容的推理后端。需要离线整理会议时，先用一段测试录音完成一次会议整理。然后复制整个模型存放目录，保留以下子目录。

| 相对路径 | 内容 |
| --- | --- |
| `asr/` | Silero VAD、Streaming Paraformer、词表和 `sense-voice/` |
| `bin/llama-server/` | 对应平台的推理程序和依赖库 |
| `llm/` | 与所选模型档位匹配的 `.gguf` 文件 |
| `diarization/` | 会议说话人分离模型，首次处理会议时按需下载 |

在离线电脑的安装向导中选择相同的模型档位和推理后端，将下载源设为「导入本地离线模型目录」，再选择包含上述子目录的根目录。

</details>

## 词库与口令

把下面的内容保存为 `.md` 或 `.txt` 文件，在「词库与常用语」中点击「导入 MD / TXT」。也可以直接使用[完整词库模板](./docs/glossary-template.md)。

```markdown
## 专有热词

- ShionType <= 时音输入法
- GitHub
- SenseVoice

## 常用语口令

- 日报开头 -> 【日报 {{date}} {{weekday}}】\n今日进展
- 会议时间 -> {{tomorrow_cn}} 下午 3 点
```

说「时音输入法」时，热词规则会将它纠正为 `ShionType`。单独说「日报开头」时，口令会填入当天日期和星期，再换行写入「今日进展」。

临时想换一种写法，可以在口述末尾加上「改成更正式的邮件语气」或「整理成条理分明的要点清单」。如果每次都要遵循同一套写作习惯，可在「系统提示词管理」中分别设置简单整理、长文校对、会议纪要和历史总结的要求。

## 会议与历史记录

- **会议模式**在录制结束后区分发言人，生成带时间戳的逐字稿和 Markdown 纪要。可以修改发言人姓名、重新生成纪要，或单独复制逐字稿。macOS 录制系统声音需要配置虚拟声卡（如 BlackHole 2ch）和多输出设备。
- **历史总结**可以按日期回看原始转写和整理结果，按项目查看当天进展。点击「导出当日本地 MD」即可把当天的 Markdown 记录复制到剪贴板。

## 数据与隐私

- **本地模式**下，语音识别和文本整理都在本机运行。模型下载和可选的天气缓存需要联网，天气缓存默认关闭。
- **云端模式**仍在本机识别语音。启用后，待整理文本会发送到你配置的 DeepSeek、OpenAI 或 Anthropic 兼容接口。请求可能带有近期上下文，Windows 上还可能包含当前应用名和窗口标题。附带本地热词表需要单独授权。
- **隐私锁**保护转换日志和会议文字记录。本地模式和云端模式的记录在本机分开存放。在「历史总结」中设置 6 位字母与数字混合密码后，日志和会议文字记录分别加密保存为 `.shionlog` 和 `.shionmeet`。设置密码前，记录可能以明文保存。
- **分享文件前**请检查 `meetings/` 中的原始 WAV 录音和可能包含 API Key 的 `config.json`。这两类文件不受上述隐私锁保护。

## 从源码运行

桌面端使用 **Tauri 2、Rust、React 19 和 TypeScript**。准备 Node.js 20、npm 和 Rust stable。Windows 需要 Visual Studio C++ 构建工具与 Windows SDK，macOS 需要 Xcode Command Line Tools。

在仓库根目录执行以下命令。根据目标平台，将第一行的目录换成 `platforms/windows-arm64` 或 `platforms/macos-arm64`。Windows ARM64 还需要对应的 MSVC ARM64 构建工具。

```sh
cd platforms/windows-x64
npm ci
npm run tauri dev
```

`npm run tauri dev` 会同时启动 Vite 和桌面端。首次运行仍需在向导中准备模型。

<details>
<summary>测试与打包</summary>

在对应的平台目录中检查前端并运行 Rust 测试。

```sh
npm run build
cargo test --release --manifest-path src-tauri/Cargo.toml
```

**Windows x64** 在同一目录下打包，安装程序输出到 `src-tauri/target/release/bundle/nsis/`。

```powershell
npm run tauri build -- --bundles nsis
```

**macOS Apple Silicon** 在 `platforms/macos-arm64/` 下运行打包脚本。脚本会安装依赖、运行测试并打印 DMG 路径。

```sh
bash scripts/build-macos-dmg.sh
```

**Windows ARM64** 请参考[独立构建说明](./platforms/windows-arm64/PLATFORM_README.md)。

[GitHub Actions 工作流](./.github/workflows/)使用各自的 `platforms/` 子工程，可手动触发，也可由 `v*` 标签触发。构建结果上传到对应运行的 Artifacts。

</details>

[平台目录](./platforms/README.md) · [架构设计](./docs/ARCHITECTURE.md) · [产品需求](./docs/PRD.md) · [MIT License](./LICENSE) © 2026 Acupoficedtea
