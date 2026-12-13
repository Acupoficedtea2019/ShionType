<p align="center">
  <img src="./src-tauri/icons/128x128.png" width="88" height="88" alt="ShionType App Icon">
</p>

<h1 align="center">ShionType</h1>

<p align="center">
  <a href="./README.md">简体中文</a> | <strong>English</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Version-v0.9.6-2563EB?style=flat-square" alt="Version v0.9.6">
  <img src="https://img.shields.io/badge/Windows-x64%20%2F%20ARM64-0EA5E9?style=flat-square" alt="Windows x64 / ARM64">
  <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-475569?style=flat-square" alt="macOS Apple Silicon">
  <img src="https://img.shields.io/badge/License-MIT-10B981?style=flat-square" alt="MIT License">
</p>

<p align="center"><strong>Turn your daily spoken work into a clear, timeline-organized personal review.</strong></p>

<p align="center">
  <a href="#core-positioning">Core Positioning</a> ·
  <a href="#product-walkthrough--real-world-scenarios">Product Walkthrough</a> ·
  <a href="#architecture--end-to-end-workflow">Architecture &amp; Workflow</a> ·
  <a href="#cross-platform-support--downloads">Cross-Platform &amp; Downloads</a>
</p>

## Core Positioning

ShionType is a voice input and speech recognition app powered by on-device ASR models combined with local and cloud LLMs, designed from the ground up as a **personal work review tool** for daily productivity and reflection.

Requirements dictated while coding, quick updates, fleeting thoughts, and meeting discussions usually vanish once spoken. ShionType captures what you say into any active window while preserving every thread in **History**—whether you choose an **offline local LLM** or a **cloud LLM**, it transcribes daily speech into clean prose, **organizes completed tasks by project along a daily timeline**, and continuously learns your vocabulary and style from every correction.

---

## Product Walkthrough & Real-World Scenarios

### 1. History Timeline & Daily Work Review

When writing daily standups, weekly summaries, or checking what moved forward across multiple projects, you no longer need to dig through scattered chat logs. During idle moments, ShionType silently organizes each day's spoken entries onto an interactive timeline.

<p align="center">
  <img src="./docs/screenshots/en/timeline-review.png" width="840" alt="ShionType History Timeline and Daily Work Review UI">
  <br>
  <sub>History Summary · Timeline Review (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Dual-Scope Isolation Header**: Switch cleanly between **Local Logs** and **Cloud Logs** at the top left. The status badge confirms that offline local records remain strictly on-device and invisible to cloud APIs.
- **Interactive Horizontal Timeline**: Each date node summarizes total entries and active projects; hover over any date to preview keywords, click a node or scroll the mouse wheel to jump across days.
- **Timestamp-Anchored Project Cards**: Every summarized action below is tied to its exact spoken `[HH:MM:SS]` timestamp (`11:18:04`, `15:06:30`), preventing fabricated progress and supporting one-click Markdown export.

---

### 2. Personal Memory & Autonomous Learning

Tired of repeatedly fixing the same project codename, technical term, or punctuation preference after dictation? Edit an entry directly in History once, and ShionType turns your edits into persistent rules while adapting tone automatically per application and project.

<p align="center">
  <img src="./docs/screenshots/en/personal-memory.png" width="840" alt="ShionType Personal Memory and Autonomous Learning UI">
  <br>
  <sub>History Summary · Personal Memory (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Edit-Once Correction Rules**: Fixing `shine type` to `ShionType` or `fact guard` to `FactGuard` automatically learns a scoped replacement rule—complete with occurrence count and app hint—applied on future dictations.
- **Zero-Manual High-Frequency Terms**: Recurring domain terms and project names across days are automatically extracted and synced to ASR hotwords, tucked neatly into a collapsed pill by default so the workspace stays calm.
- **Per-App & Project Profiles**: Automatically keeps technical identifiers and code formatting intact inside **Cursor**, while adopting a relaxed, period-free conversational cadence in chat apps like **Slack**.

---

### 3. Instant Dictation & Fact Guard Protection

When dictating technical notes, prices, schedules, or refactoring instructions into an IDE or browser, the worst frustration is when ASR heard you accurately—only for an LLM polish step to silently alter a number, flip a negation, or corrupt a filename.

<p align="center">
  <img src="./docs/screenshots/en/voice-input.png" width="840" alt="ShionType Voice Input Hotkeys and Dictation Settings UI">
  <br>
  <sub>Voice Input · Global Hotkeys &amp; Fact Guard (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Multi-Mode Global Hotkeys**: The overview highlights your active shortcuts—hold a single key like `RightAlt` for quick replies, or toggle hands-free dictation (`Ctrl + Shift + Space`) for unlimited long-form thinking, all customizable via native OS hooks.
- **Fact Guard Deterministic Verification**: Independently locks and verifies **amounts, percentages, decimals, dates, times, quantities, negations/constraints, filenames, and code symbols**—while respecting spoken self-corrections (`"Wednesday—wait, move it to next Friday"`).
- **Sub-Second Streaming & Fast-Path Rules**: Streaming Paraformer previews appear immediately as you speak, followed by Pass-2 decoding and LLM polishing; voice snippets and spoken math bypass LLM inference completely.

---

### 4. Local Offline & Cloud Dual Engines

Switch seamlessly between complete offline privacy for sensitive work and cloud-scale language models when speed or long-context synthesis matters—without mixing history scopes or risking credential leaks.

<p align="center">
  <img src="./docs/screenshots/en/dual-engine.png" width="840" alt="ShionType Local Offline ASR and Dual LLM Engine Configuration UI">
  <br>
  <sub>Model Engine · Local Offline &amp; Cloud Dual Engines (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Step 1 · In-Process Speech Recognition**: `sherpa-onnx` runs directly inside the Rust process with Silero VAD + `Qwen3-ASR`, `SenseVoice`, or `Whisper`, supporting one-click downloads and dynamic hotword biasing.
- **Step 2 · Local Sidecar vs. Cloud APIs**: Run `Qwen3.5` (2B / 4B / 9B) locally via `llama-server` (CUDA / Apple Silicon Metal / Vulkan) or Snapdragon GenieX NPU, or connect DeepSeek / OpenAI / Anthropic endpoints with API keys encrypted via OS credential vaults (DPAPI / macOS Keychain + AES-GCM fallback).
- **Explicit Privacy Guardrails**: Enabling Cloud mode presents clear scope isolation guarantees, keeping local custom hotwords off cloud requests unless explicitly authorized.

---

### 5. Multi-Speaker Meeting Notes & Encrypted Audio

Capture offline team discussions or online calls with automatic speaker diarization, batch speaker renaming, structured Markdown minutes, and encrypted on-disk audio storage.

<p align="center">
  <img src="./docs/screenshots/en/meeting-minutes.png" width="840" alt="ShionType Multi-Speaker Meeting Minutes UI">
  <br>
  <sub>Meetings · Speaker Diarization &amp; Structured Minutes (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Offline Mic & Dual-Track Online Capture**: Launch single-mic room capture (`Alt+1`) or system-loopback online meeting capture (`Alt+2`), strictly separated into **Local** and **Cloud** scopes.
- **One-Click Batch Speaker Renaming**: Click any detected speaker pill (such as `Speaker 1`) to rename every turn spoken by that participant across the entire transcript and summary.
- **Streaming `.shionwav` Audio Encryption**: When the 6-character Privacy Vault lock is enabled, both new recordings and legacy WAV files migrate seamlessly into encrypted `.shionwav` archives.

---

### 6. Light Desktop Companion & Live Captions

Stay focused inside your editor or browser without alt-tabbing back to the main window—ShionType floats a non-activating companion bar near your cursor that shows live audio responsiveness without stealing focus.

<p align="center">
  <img src="./docs/screenshots/en/appearance-overlay.png" width="840" alt="ShionType Appearance Settings and Live Companion Overlay Preview">
  <br>
  <sub>Appearance · Expressive Shion Mascot &amp; Live-Caption Bubble (v0.9.6)</sub>
</p>

**What You're Looking At:**
- **Two Switchable Overlay Styles**: Choose between the animated **Shion** companion and a minimal ice-blue live-caption pill, with interactive state previews (`Listening`, `Recording`, `Polishing`, `Done`, `Privacy`) right inside Appearance.
- **Live Text + Responsive Waveform**: Real-time recognized words update live alongside high-contrast audio wave bars instead of static placeholder labels.
- **Clipboard-Safe Insertion**: Short bursts type smoothly at the cursor while multi-line structured text uses clipboard-preserving paste that restores your previous clipboard automatically.

<p align="center">
  <img src="./src/assets/shion/poses/02-listen.png" width="64" alt="Listening">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/15-vibe-code.png" width="64" alt="Dictating">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/10-think.png" width="64" alt="Reviewing">&nbsp;&nbsp;&nbsp;&nbsp;
  <img src="./src/assets/shion/poses/12-success.png" width="64" alt="Completed">
  <br>
  <sub>Shion companion states: Listening · Dictating · Reviewing · Completed</sub>
</p>

---

## Architecture & End-to-End Workflow

Built on **Tauri v2 (Rust backend + React 19 / TypeScript frontend)**, ShionType embeds low-latency audio capture and ASR directly in Rust, isolates local LLM execution in a Sidecar process, and pairs a preemptive background worker with Fact Guard to deliver speed, accuracy, and strict privacy boundaries.

### System Architecture

<p align="center">
  <img src="./docs/diagrams/architecture-en.svg" width="100%" alt="ShionType System Architecture">
</p>

### End-to-End Core Workflow

<p align="center">
  <img src="./docs/diagrams/workflow-en.svg" width="100%" alt="ShionType End-to-End Core Workflow">
</p>

### Key Architectural Highlights

| Architectural Choice | Why It Matters |
| :--- | :--- |
| **In-Process ASR + Sidecar LLM Isolation** | `sherpa-onnx` consumes 16kHz PCM frames with zero IPC serialization overhead, while `llama-server` / GenieX NPU runs isolated so reloads or GPU faults never crash the app or lose drafts. |
| **Two-Stage ASR + Fact Guard** | Streaming Paraformer drives instant previews while you speak, followed by high-accuracy Pass-2 decoding; `FactGuard` verifies numbers, dates, negations, code identifiers, and spoken self-edits after polishing. |
| **Self-Learning Memory Loop** | Direct edits in History immediately capture correction rules, cross-day terms promote into ASR hotwords automatically, and writing styles adapt per foreground app and active focus project. |
| **Foreground-First Preemptive Review** | Background timeline summarization runs strictly when idle, yields immediately on any voice/meeting trigger, repairs malformed LLM JSON deterministically, and verifies every quoted timestamp. |
| **Scope Isolation & Vault Encryption** | Local (`logs/local`) and cloud (`logs/cloud`) scopes stay physically separated; API keys use DPAPI / macOS Keychain + AES-GCM, and an optional 6-character PIN encrypts `.shionlog` transcripts and `.shionwav` audio. |

---

## Cross-Platform Support & Downloads

Download installers from [Releases](https://github.com/Acupoficedtea2019/ShionType/releases) (or check build artifacts in [GitHub Actions](https://github.com/Acupoficedtea2019/ShionType/actions)). Full feature parity is maintained across all three targets:

| Platform | Acceleration & Runtime Highlights | Packaging |
| :--- | :--- | :--- |
| [Windows 10 / 11 x64](./platforms/windows-x64/) | NVIDIA CUDA, Vulkan, and CPU inference; Win32 low-level hotkey hooks & non-activating overlay | NSIS `.exe` Installer |
| [macOS 12+ · Apple Silicon](./platforms/macos-arm64/) | Native Apple Silicon Metal acceleration; `CGEventTap` combo hotkeys & Accessibility caret anchoring | `.dmg` (strict deep-signed) |
| [Windows 11 ARM64](./platforms/windows-arm64/) | OpenCL, Vulkan, CPU, and Snapdragon X series GenieX NPU acceleration | Native ARM64 `.exe` Installer |

> **First-Launch Note for macOS Community Builds**: Automated open-source builds use strict deep Ad-hoc signing (without paid Apple Developer notarization). After dragging `ShionType.app` into **Applications**, if macOS Gatekeeper reports the app as damaged or unverified, run this command once in Terminal:
> ```bash
> xattr -cr /Applications/ShionType.app
> ```

---

<p align="center">
  <a href="./platforms/README.md">Platforms</a> ·
  <a href="./docs/ARCHITECTURE.md">Architecture</a> ·
  <a href="./docs/PRD.md">PRD</a> ·
  <a href="./LICENSE">MIT License</a> © 2026 Acupoficedtea
</p>
