<p align="center">
  <img src="./src-tauri/icons/128x128.png" width="88" height="88" alt="ShionType 应用图标">
</p>

<h1 align="center">ShionType</h1>

<p align="center">
  <strong>简体中文</strong> | <a href="./README.en.md">English</a>
</p>

<p align="center"><strong>把每天说出口的工作，沿时间轴沉淀成清晰的个人复盘。</strong></p>

<p align="center">
  <a href="#核心定位">核心定位</a> ·
  <a href="#时间轴工作复盘">时间轴工作复盘</a> ·
  <a href="#本地与云端双引擎">本地与云端双引擎</a> ·
  <a href="#多场景特色体验">多场景特色体验</a> ·
  <a href="#跨平台支持">跨平台支持</a>
</p>

## 核心定位

ShionType 是一款基于 ASR 模型结合本地与云端大模型的语音输入识别软件。它也是面向日常效率与沉淀的**个人工作复盘工具**。

日常开发口述需求、沟通同步、灵感记录乃至会议讨论，过去常常说完即散。ShionType 让你自然开口表达，同时在**历史记录**中自动留存脉络——**无论是纯离线本地大模型，还是云端大模型**，都能将每天的语音转写为清晰可读的文字内容，并**依据时间轴自动梳理出当天完成了哪些工作事项**。

## 时间轴工作复盘

```mermaid
flowchart LR
    A["日常开口表达"] --> B["实时语音转写与文字沉淀（本地 / 云端双引擎）"]
    B --> C["历史记录时间轴"]
    C --> D["按项目梳理当日完成事项（强锚定原始时间戳）"]
```

- **本地 / 云端大模型均可自动复盘**：无论你选择本机离线运行还是接入云端接口，系统都会把全天语音转写并整理为结构化记录，在空闲时段自动提炼当日核心成果。
- **沿时间轴梳理当日完成事项**：历史记录以日期时间轴呈现每一天的工作轨迹——悬停节点即可一眼预览当日关键词与总览，点开即可按项目查看具体推进内容，并自动将日常闲聊、测试语或短口令归入零碎项，不干扰工作主线。
- **强锚定原始时间戳，忠实不编造**：时间轴上的每一条工作结论都严格对应真实发言的 `[HH:MM:SS]` 时间点，随时可对照原始流水核查细节，杜绝脑补不存在的任务进度。
- **一键导出复盘记录**：支持按日导出标准 Markdown 复盘档案，轻松衔接每日站会、周报总结与个人知识库沉淀。

<p align="center">
  <img src="./docs/screenshots/zh/timeline-review.png" width="840" alt="ShionType 历史记录时间轴与每日项目工作复盘界面">
  <br>
  <sub>历史记录时间轴：按日期回顾当天完成的事项与对应原始时间戳，支持本地与云端独立复盘</sub>
</p>

## 本地与云端双引擎

- **纯离线本地模式**：语音识别、文本整理与历史工作复盘可完全在本机独立完成，无网络也可顺畅使用，数据全程不出设备，并原生适配 NVIDIA GPU、Apple Silicon Metal 与骁龙 X NPU 等硬件加速。
- **云端引擎灵活接入**：兼容 DeepSeek、OpenAI、Anthropic 等主流云端大模型接口，零本地算力门槛即可获得高速、高质量的转写整理与每日时间轴复盘体验。
- **本地与云端物理隔离**：历史记录按引擎作用域严格分域存储与复盘——本地工作日志仅允许本地大模型读取与整理，云端模型绝不会触碰或回溯本地记录。
- **隐私加密锁保护**：支持为历史日志与会议文字档案设置 6 位加密锁，为个人工作记录提供额外安全屏障。

<p align="center">
  <img src="./docs/screenshots/zh/dual-engine.png" width="840" alt="ShionType ASR 语音识别与本地/云端大模型双引擎配置界面">
  <br>
  <sub>双引擎架构：本地离线识别配合本地大模型或云端 API，兼顾离线隐私与云端高质量整理</sub>
</p>

## 多场景特色体验

| 场景特色 | 形象与状态 | 核心体验 |
| :---: | :---: | --- |
| **每日工作复盘** | <img src="./src/assets/shion/poses/10-think.png" width="76" alt="时音思考复盘"> | 历史时间轴按日聚合关键词、项目进展与具体行动项，随时回看每天完成了什么。 |
| **自然口述，秒变书面稿** | <img src="./src/assets/shion/poses/15-vibe-code.png" width="76" alt="时音口述整理"> | 实时去除口头禅、纠正同音错字、处理中英混排并自动分段，支持专有热词与常用语口令。 |
| **会议多说话人纪要** | <img src="./src/assets/shion/poses/03-write-a.png" width="76" alt="时音记录会议"> | 自动区分不同参会人，沉淀带时间戳的逐字稿与结构化会议纪要，直接汇入个人工作档案。 |
| **时音（Shion）桌面轻陪伴** | <img src="./src/assets/shion/poses/12-success.png" width="76" alt="时音桌面陪伴"> | 提供灵动角色与极简字幕气泡两种桌面外观，边说边看实时识别文字与声纹波动，专注不被打断。 |

<table>
  <tr>
    <td align="center" width="50%">
      <img src="./docs/screenshots/zh/voice-input.png" alt="语音输入界面展示"><br>
      <sub><b>语音输入</b> · 即说即写与自动语境润色</sub>
    </td>
    <td align="center" width="50%">
      <img src="./docs/screenshots/zh/meeting-minutes.png" alt="会议模式界面展示"><br>
      <sub><b>会议模式</b> · 自动区分发言人与结构化纪要</sub>
    </td>
  </tr>
</table>

<p align="center">
  <img src="./docs/screenshots/zh/appearance-overlay.png" width="760" alt="ShionType 桌面悬浮陪伴与实时字幕预览">
  <br>
  <sub><b>桌面悬浮陪伴</b> · 时音动态形象与极简实时识别字幕气泡自由切换</sub>
</p>

## 跨平台支持

前往 [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) 下载对应平台安装包（或查看 [GitHub Actions](https://github.com/Acupoficedtea2019/ShionType/actions) 构建产物）。

| 平台 | 硬件与推理特色 |
| --- | --- |
| [Windows 10 / 11 x64](./platforms/windows-x64/) | 支持 NVIDIA CUDA、Vulkan 与 CPU 推理 |
| [macOS 12+ · Apple Silicon](./platforms/macos-arm64/) | 原生支持 Apple Silicon Metal 加速 |
| [Windows 11 ARM64](./platforms/windows-arm64/) | 支持 OpenCL、Vulkan、CPU 及骁龙 X 系列 NPU |

---

<p align="center">
  <a href="./platforms/README.md">平台说明</a> ·
  <a href="./docs/ARCHITECTURE.md">架构设计</a> ·
  <a href="./docs/PRD.md">产品需求</a> ·
  <a href="./LICENSE">MIT License</a> © 2026 Acupoficedtea
</p>
