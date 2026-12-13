<p align="center">
  <img src="./src-tauri/icons/128x128.png" width="88" height="88" alt="ShionType App Icon">
</p>

<h1 align="center">ShionType</h1>

<p align="center">
  <a href="./README.md">简体中文</a> | <strong>English</strong>
</p>

<p align="center"><strong>Turn your daily spoken work into a clear, timeline-organized personal review.</strong></p>

<p align="center">
  <a href="#core-positioning">Core Positioning</a> ·
  <a href="#timeline-work-review">Timeline Work Review</a> ·
  <a href="#local-and-cloud-dual-engines">Local &amp; Cloud Dual Engines</a> ·
  <a href="#feature-highlights">Feature Highlights</a> ·
  <a href="#cross-platform-support">Cross-Platform Support</a>
</p>

## Core Positioning

ShionType is a voice input and speech recognition app powered by ASR models combined with local and cloud LLMs. It is also a **personal work review tool** built for daily productivity and reflection.

Requirements you dictate while coding, quick status updates, fleeting ideas, and meeting discussions usually vanish as soon as they are spoken. ShionType captures what you say effortlessly and keeps every thread intact inside **History**—whether powered by a **local LLM** or a **cloud LLM**, it transcribes your daily speech into clean text and **organizes what you accomplished each day along a timeline**.

## Timeline Work Review

```mermaid
flowchart LR
    A["Daily Spoken Thoughts"] --> B["Real-Time Transcription & Text Polish (Local / Cloud LLMs)"]
    B --> C["History Timeline"]
    C --> D["Daily Completed Work by Project (Timestamp-Anchored)"]
```

- **Powered by Both Local and Cloud LLMs**: Whether you run models completely offline on your own machine or connect a cloud API, ShionType transcribes your daily speech into readable records and silently distills your daily achievements in the background.
- **Timeline Organization of Completed Work**: History presents each day along an interactive timeline—hover over any date to preview key topics and an overview, or click to inspect project-by-project progress and completed tasks while casual chatter and quick test utterances are separated automatically.
- **Strictly Anchored to Real Timestamps**: Every summarized action item in the timeline is tied back to the exact `[HH:MM:SS]` utterance in the original log, letting you trace context anytime without fabricated progress.
- **One-Click Review Export**: Export any day's record as structured Markdown to feed seamlessly into daily standups, weekly reports, or your personal knowledge base.

<p align="center">
  <img src="./docs/screenshots/en/timeline-review.png" width="840" alt="ShionType History Timeline and Daily Work Review UI">
  <br>
  <sub>History Timeline: review daily completed projects anchored to exact timestamps with isolated local and cloud scopes</sub>
</p>

## Local and Cloud Dual Engines

- **Pure Offline Local Mode**: Speech recognition, text refinement, and daily work review can all run entirely on-device—works without internet, keeps data on your machine, and supports GPU, Apple Silicon Metal, and Snapdragon X NPU acceleration.
- **Flexible Cloud Engine Support**: Zero local hardware barrier with fast response across DeepSeek, OpenAI, Anthropic, and compatible endpoints—offering the same full transcription and timeline-based work review pipeline.
- **Physical Isolation Between Local & Cloud Records**: Local and cloud history records are stored and reviewed in strictly separated scopes—local logs are processed only by local models and never exposed to cloud endpoints.
- **Privacy Vault Protection**: Lock historical logs and meeting transcripts behind a 6-character local encryption passphrase for added peace of mind.

<p align="center">
  <img src="./docs/screenshots/en/dual-engine.png" width="840" alt="ShionType ASR & Local/Cloud Dual LLM Engine UI">
  <br>
  <sub>Dual-Engine Architecture: combine on-device speech recognition with either an offline local LLM or compatible cloud APIs</sub>
</p>

## Feature Highlights

| Highlight | Shion Showcase | Experience |
| :---: | :---: | --- |
| **Daily Work Review** | <img src="./src/assets/shion/poses/10-think.png" width="76" alt="Shion Reviewing"> | Aggregates daily keywords, project summaries, and timestamped actions along a visual timeline so you can always see what got done. |
| **Spoken Words to Ready Text** | <img src="./src/assets/shion/poses/15-vibe-code.png" width="76" alt="Shion Dictating"> | Removes filler words, fixes homophones, handles bilingual speech, and supports custom hotwords and voice snippets in real time. |
| **Multi-Speaker Meeting Notes** | <img src="./src/assets/shion/poses/03-write-a.png" width="76" alt="Shion Taking Notes"> | Distinguishes speakers and turns discussions into timestamped transcripts and structured Markdown minutes inside your archive. |
| **Light Desktop Companion** | <img src="./src/assets/shion/poses/12-success.png" width="76" alt="Shion Companion"> | Switch between the expressive Shion character and a minimal live-caption pill with responsive audio waves that stays out of your way. |

<table>
  <tr>
    <td align="center" width="50%">
      <img src="./docs/screenshots/en/voice-input.png" alt="Voice Input UI Showcase"><br>
      <sub><b>Voice Input</b> · Instant dictation and smart refinement</sub>
    </td>
    <td align="center" width="50%">
      <img src="./docs/screenshots/en/meeting-minutes.png" alt="Meeting Mode UI Showcase"><br>
      <sub><b>Meetings</b> · Multi-speaker transcripts and structured minutes</sub>
    </td>
  </tr>
</table>

<p align="center">
  <img src="./docs/screenshots/en/appearance-overlay.png" width="760" alt="ShionType Floating Companion & Live Caption Overlay Preview">
  <br>
  <sub><b>Desktop Companion</b> · Expressive Shion overlay or minimal live-caption bubble</sub>
</p>

## Cross-Platform Support

Download installers from [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) (or check build artifacts in [GitHub Actions](https://github.com/Acupoficedtea2019/ShionType/actions)).

| Platform | Acceleration & Runtime Highlights |
| --- | --- |
| [Windows 10 / 11 x64](./platforms/windows-x64/) | Supports NVIDIA CUDA, Vulkan, and CPU inference |
| [macOS 12+ · Apple Silicon](./platforms/macos-arm64/) | Native Apple Silicon Metal acceleration |
| [Windows 11 ARM64](./platforms/windows-arm64/) | Supports OpenCL, Vulkan, CPU, and Snapdragon X NPU |

---

<p align="center">
  <a href="./platforms/README.md">Platforms</a> ·
  <a href="./docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="./docs/PRD.md">PRD</a> ·
  <a href="./LICENSE">MIT License</a> © 2026 Acupoficedtea
</p>
