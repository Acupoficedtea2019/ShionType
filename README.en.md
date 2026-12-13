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
  <a href="#architecture-and-workflow">Architecture &amp; Workflow</a> ·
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
- **Privacy Vault Protection**: Lock historical logs, meeting transcripts, and meeting audio recordings behind a 6-character local encryption passphrase for end-to-end peace of mind.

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

## Architecture and Workflow

ShionType is built on **Tauri v2 (Rust backend + React 19 / TypeScript UI)**. Low-latency speech recognition (ASR) runs directly inside the Rust process, LLMs run isolated via local Sidecar or cloud APIs, and an interruptible background scheduler continuously turns daily transcripts into timeline-organized work reviews.

### System Architecture

```mermaid
flowchart TB
    subgraph UI_LAYER["UI Layer (React 19 + TypeScript)"]
        UI1["Main Workbench · Dictation / Meetings / History Timeline / Engine Control"]
        UI2["Non-Activating Overlay · Animated Shion Mascot / Minimal Live Pill"]
    end

    subgraph CORE_LAYER["Rust Core & Platform Layer (Tauri v2)"]
        CORE["State Machine & Dispatcher · Tauri IPC Commands & Events"]
        PLAT["Thin OS Adapters · Win32 Low-Level Hooks / macOS CGEventTap / Clipboard-Safe Paste"]
        AUDIO["Audio Pipeline · 16kHz PCM Capture & Dual-Track Online Meeting Loopback"]
        WORKER["Idle History Worker · Foreground Preemption & Exponential Backoff"]
    end

    subgraph AI_LAYER["Two-Stage Inference Engines"]
        ASR["In-Process Local ASR · sherpa-onnx (Silero VAD + Paraformer / SenseVoice / Qwen3-ASR / Whisper)"]
        LOCAL_LLM["Local LLM · llama-server Sidecar / Snapdragon X GenieX NPU (Qwen3.5)"]
        CLOUD_LLM["Cloud LLM · DeepSeek / OpenAI / Anthropic Compatible APIs"]
    end

    subgraph STORE_LAYER["Isolated & Encrypted Vault Storage"]
        VAULT_L["Local Vault · logs/local (.shionlog / Local Meetings)"]
        VAULT_C["Cloud Vault · logs/cloud (.shionlog / Cloud Meetings)"]
    end

    UI1 <-->|"IPC State & Events"| CORE
    UI2 <-->|"Live Drafts & Audio Waveforms"| CORE
    CORE <--> PLAT
    CORE -->|"16kHz Mono PCM Frames"| AUDIO
    AUDIO -->|"Audio Stream"| ASR
    ASR -->|"Streaming Drafts + Pass-2 Transcripts"| CORE
    CORE <-->|"Local Logs Stay On-Device"| LOCAL_LLM
    CORE <-->|"Cloud Sessions & Cloud Review"| CLOUD_LLM
    CORE <-->|"Encrypted Local Scope"| VAULT_L
    CORE <-->|"Isolated Cloud Scope"| VAULT_C
    WORKER -->|"Scan Unsummarized Dates"| VAULT_L
    WORKER -->|"Scan Unsummarized Dates"| VAULT_C
    WORKER -->|"Run Local Review on Idle"| LOCAL_LLM
    WORKER -->|"Run Cloud Review on Idle"| CLOUD_LLM
```

### End-to-End Workflow

```mermaid
flowchart LR
    subgraph FG["Foreground Real-Time Path · Dictation & Meetings"]
        F1["Global Hotkey / Meeting Trigger"] --> F2["Audio Capture + Silero VAD Segmentation"]
        F2 --> F3["Streaming Paraformer Live Drafts"]
        F2 --> F4["Pass-2 High-Accuracy ASR (SenseVoice / Qwen3-ASR / Whisper)"]
        F4 --> F5["Hotword Biasing & Snippets / Calc Fast-Path"]
        F5 --> F6["Local LLM or Cloud API Refinement"]
        F6 --> F7["Insert at Cursor / Save Minutes + Store [HH:MM:SS] Entry"]
    end

    subgraph BG["Background Review Path · Timeline Reflection"]
        B1["Idle Check (Preempted Instantly on Foreground Input)"] --> B2["Read Daily Timestamped Logs"]
        B2 --> B3["Strict Engine Routing (Local Logs→Local LLM / Cloud Logs→Cloud LLM)"]
        B3 --> B4["JSON-Mode + Deterministic Repair + Timestamp Verification"]
        B4 --> B5["Update Timeline Project Cards & One-Click Markdown Export"]
    end

    F7 -.->|"Fingerprint Updated"| B2
```

### Key Architectural Highlights

| Architectural Choice | Why It Matters |
| :--- | :--- |
| **In-Process ASR + Sidecar LLM Isolation** | `sherpa-onnx` consumes 16kHz PCM frames with zero IPC serialization overhead, while `llama-server` runs isolated so model reloads or GPU faults never crash the app or lose drafts. |
| **Two-Stage Speech Recognition** | Streaming Paraformer drives instant live previews while you speak, followed by high-accuracy second-pass decoding (SenseVoice, Qwen3-ASR, or Whisper) upon release. |
| **Low-Latency LLM Pipeline** | Disables hidden thinking tokens (`enable_thinking=false`) and keeps prefix KV Cache warm for sub-second polishing; calculators and voice snippets bypass inference entirely. |
| **Foreground-First Preemptive Review** | Background timeline summarization runs strictly when idle, yields immediately on any voice/meeting trigger, and applies exponential backoff on transient failures. |
| **Scope Isolation & PIN Vault** | Physically separates local and cloud records across storage and prompts, backed by an optional 6-character alphanumeric local encryption lock. |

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
