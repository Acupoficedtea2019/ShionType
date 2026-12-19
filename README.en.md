<a id="top"></a>

<p align="center">
  <img src="./src-tauri/icons/128x128.png" width="88" height="88" alt="ShionType">
</p>

<h1 align="center">ShionType</h1>

<p align="center"><strong>Hold a key, speak, and release to type at the cursor.</strong></p>

<p align="center">
  <img src="https://img.shields.io/badge/Version-v0.9.7-2563EB?style=flat-square" alt="v0.9.7">
  <img src="https://img.shields.io/badge/Windows-x64%20%2F%20ARM64-0EA5E9?style=flat-square" alt="Windows x64 / ARM64">
  <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-475569?style=flat-square" alt="macOS Apple Silicon">
  <a href="./LICENSE"><img src="https://img.shields.io/badge/License-MIT-10B981?style=flat-square" alt="MIT"></a>
</p>

<p align="center">
  <a href="./README.md">简体中文</a> · <strong>English</strong>
</p>

<p align="center">
  <a href="#start">Get started</a> ·
  <a href="#shortcuts">Shortcuts</a> ·
  <a href="#workflows">Workflows</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#bench">Benchmarks</a> ·
  <a href="#dev">Development</a>
</p>

ShionType is a local-first dictation app for Windows and macOS. Dictate a request in your code editor, reply in another language, or turn a meeting into a transcript and notes. **The voice pack alone is enough for offline typing. No API key required.**

> **Try a change request with Chinese ⇄ English Translation enabled**
>
> “登录页密码输错以后不要清空邮箱，验证码还是要重新发。”
>
> **Example English output**
>
> On the login page, if the password is wrong, don't clear the email address. Send a new verification code.

**New in v0.9.7** — Chinese ⇄ English translation, echo cancellation for media playback, and a setup guide that recommends models for your computer. Supported dictation modes can start cleaning up longer passages while you speak. The overlay shows a live draft, and the desktop layout now adapts to high-DPI displays.

<a id="start"></a>

## Get started

### 1. Pick your installer

Look for your platform on [Releases](https://github.com/Acupoficedtea2019/ShionType/releases). If a build is unavailable, check the [GitHub Actions artifacts](https://github.com/Acupoficedtea2019/ShionType/actions) or [build from source](#dev).

| Computer | Installer | First launch |
| --- | --- | --- |
| Windows on Intel or AMD | x64 `.exe` | Run the installer and allow desktop apps to use your microphone. |
| Windows on ARM, including Snapdragon | ARM64 `.exe` | Use the native ARM64 installer and check the hardware options in the setup guide. |
| macOS 12+ on Apple silicon | `.dmg` | Drag ShionType into Applications. Check Microphone, Accessibility, and Input Monitoring permissions when prompted. |

### 2. Decide what runs on your computer

Open **Model Engine → Capability Guide**. Speech recognition turns audio into text. An optional language model handles cleanup, translation, and summaries. Download the components once, then use the local models offline.

| Goal | Choose | What runs |
| --- | --- | --- |
| Try dictation or use a lightweight laptop | Install 227 MB Voice Pack | Paraformer transcribes speech locally and returns the text directly. |
| Transcribe and clean up text offline | Install Offline Starter | Paraformer provides the draft, Qwen3-ASR 0.6B refines it, and Qwen3 1.7B cleans it up. |
| Recognize speech locally and use a cloud model for writing | Install the voice pack, then configure a cloud API | Choose a provider and model, supply your key, and review the data-sharing settings. |

The guide highlights a suitable option for your hardware. If it recommends the full offline setup, you can still choose **Start with 227 MB voice pack only**. The size refers to the basic voice pack alone.

<details>
<summary>When should I try a different model?</summary>

- **Specialized vocabulary or mixed Chinese and English.** Compare Qwen3-ASR 0.6B and 1.7B on phrases you use often. Other recognition options include SenseVoice-Small and Whisper Large v3 Turbo.
- **Everyday cleanup.** Start with Qwen3-1.7B-Dictation-Polish. For longer meeting summaries or more extensive rewrites, try Qwen3.5-4B or 9B if you have enough memory.
- **Hardware acceleration.** Depending on the model and device, the guide may offer CPU, CUDA, Vulkan, Metal, or GenieX on supported Snapdragon X hardware.
- **Cloud processing.** ShionType supports DeepSeek, OpenAI, and Anthropic APIs. The app estimates costs from token usage. Your provider determines the final bill.

</details>

### 3. Dictate your first sentence

Place the cursor in a blank document. Hold <kbd>Right Alt</kbd> on Windows or <kbd>Right Option</kbd> on Mac, speak, and release.

If no text appears, open **Settings → Manual Voice Input & Mic Test**. Click **Start Voice Input**, speak, then click **Stop & Transcribe**. If this works, check your shortcut and make sure the intended text field has focus. If the microphone meter stays flat, select a microphone under **Voice Input** and check system permissions.

<a id="shortcuts"></a>

## Default shortcuts

| Action | Keys | How to use |
| --- | --- | --- |
| Push to talk | `Right Alt` | Hold to record and release to finish. |
| Continuous dictation | `Ctrl + Shift + Space` | Press once to start. Press again or hit `Enter` to finish. |
| In-person meeting | `Alt + 1` | Start or stop microphone recording. |
| Online meeting | `Alt + 2` | Start or stop separate microphone and system audio tracks. |
| Pause a meeting | `Alt + 3` | Pause or resume recording. |

Use `Option` for `Alt` on Mac. To change bindings, expand **Hotkeys** under **Voice Input → Voice Dictation**.

<a id="workflows"></a>

## Everyday workflows

### Dictate a coding task or reply in another language

- **Keep both languages.** Leave Chinese ⇄ English Translation off when mixing Chinese with English code terms. Add project names, library names, or aliases under **Glossary & Snippets**. For example, `Claude <= 克劳德, 可劳德` maps two common phonetic spellings to Claude.
- **Translate as you dictate.** Enable a local or cloud language model, then turn on **Voice Input → Chinese ⇄ English Translation**. Speak Chinese for English output, or English for Simplified Chinese. For a single request, enable voice commands and try “明天下午三点开会同步进度，把这句话转换成英文” to translate a meeting reminder.
- **Choose where drafts appear.** In **Settings**, choose **Orb Draft Bubble** to preview text in the overlay. With in-dialog streaming, the source text may appear in the destination first. If a model is unavailable, the original wording may remain. Check the translation before sending.
- **Dictate while media plays.** Background Media Echo Cancellation is on by default. When system audio is available as a reference, ShionType tries to suppress speaker playback picked up by the microphone. Dual-track meeting recording keeps system audio separate.

<p align="center">
  <img src="./src/assets/shion/poses/02-listen.png" width="78" alt="Shion listening">
  <img src="./src/assets/shion/poses/15-vibe-code.png" width="78" alt="Shion transcribing">
  <img src="./src/assets/shion/poses/10-think.png" width="78" alt="Shion processing text">
  <img src="./src/assets/shion/poses/12-success.png" width="78" alt="Shion indicating completion">
  <br>
  <sub>Click Shion on the Voice Input page to see how many times you’ve dictated today. A compact waveform overlay is also available in Settings.</sub>
</p>

### Spend less time fixing names and repeated phrases

Open **History Summary → Personal Memory** to review correction rules, frequent terms, and app preferences. With automatic learning enabled, edits in your history can create suggested rules. You can also accept or dismiss corrections captured from other text fields. Eligible suggestions left unreviewed may take effect the next day.

- Under **Glossary & Snippets**, map a trigger such as `daily report` to `[Daily report {{date}}]`. To reuse a team vocabulary list, import a Markdown or TXT file following the [glossary template](./docs/glossary-template.md).
- Enable **Smart Math Evaluation** to calculate expressions such as `10+21=` locally.
- Use **System Prompts** to customize the style of text cleanup or the format of meeting minutes.

### Find a remark after a meeting or review the day

Go to **Voice Input → Meeting Notes** and choose microphone or dual-track recording. Windows supports system audio capture. On Mac, configure BlackHole 2ch for dual-track capture. Speaker identification may require additional model downloads. Get participants’ consent before recording.

After a meeting, review the transcript, click a speaker name to rename their turns throughout, and use a language model to produce minutes. Export the result as Markdown. For day-to-day dictation, open **History Summary → Timeline Review** to browse by project, trace an item back to the original entry by timestamp, or export the day’s records.

<p align="center">
  <a href="./docs/screenshots/en/personal-memory.png"><img src="./docs/screenshots/en/personal-memory.png" width="48%" alt="Personal Memory with corrections and frequent terms"></a>
  <a href="./docs/screenshots/en/timeline-review.png"><img src="./docs/screenshots/en/timeline-review.png" width="48%" alt="Timeline Review grouped by project"></a>
  <br>
  <sub>Personal Memory and Timeline Review. Click to enlarge. These screenshots show v0.9.6. Some controls have moved.</sub>
</p>

More screenshots · [Voice Input](./docs/screenshots/en/voice-input.png) · [Model Engine](./docs/screenshots/en/dual-engine.png) · [Meeting Notes](./docs/screenshots/en/meeting-minutes.png) · [Overlay](./docs/screenshots/en/appearance-overlay.png)

<a id="privacy"></a>

## Data and privacy

| Mode | What happens to your data |
| --- | --- |
| Local recognition and cleanup | Dictation and cleanup can run offline once local models are installed. Model downloads and optional features such as weather lookups use the network. |
| Cloud processing | Speech recognition still runs on your computer. Cleanup, translation, cloud-mode history summaries, and meeting minutes send the relevant text and context to your provider. Sharing your local glossary is opt-in. |
| History and meetings | Local-mode and cloud-mode records are stored separately on your computer. Enable the privacy lock to encrypt history and meeting archives. The six-character PIN must include letters and digits. |

**Keep your PIN safe.** If you forget the PIN, you cannot recover your encrypted records. Resetting the vault clears history and meeting data. Protect exported Markdown files separately because they contain readable text.

<a id="bench"></a>

## Recognition benchmarks

One local CUDA run used Paraformer and Qwen3-ASR 1.7B GGUF, with Qwen3-1.7B-Dictation-Polish Q6_K for cleanup. The test covered **32 clips totaling 34.1 minutes** across Mandarin, mixed Chinese and English, English talks, and group meetings.

| Metric | Result | Interpretation |
| --- | ---: | --- |
| Mean recognition accuracy | 88.82% | Each clip counts equally. |
| Token-weighted recognition accuracy | 82.73% | Longer reference transcripts carry more weight. |
| Tail recall | 93.23% | Measures how much of the reference ending appears near the end of the transcript. |
| Mean real-time factor | 0.112× | Average of recognition time divided by clip duration, excluding cleanup and insertion into an app. |

<details>
<summary>Breakdown, method, and limitations</summary>

| Corpus | Clips | Token-weighted recognition accuracy |
| --- | ---: | ---: |
| FLEURS · Mandarin | 8 | 98.67% |
| WeNet · Chinese speech and lectures | 6 | 97.47% |
| TED · English talks | 5 | 90.63% |
| ASCEND · Mixed Chinese and English | 5 | 80.33% |
| AISHELL-4 · Group meetings | 8 | 77.53% |

ShionType-Bench generated this local report on 2026-12-19 at 19:54. Clips up to 180 seconds used two-pass dictation. Longer clips were split by voice activity. Scoring normalizes selected number formats and counts substitutions, insertions, and deletions over Chinese characters and English words. The eight meeting clips came from just two sessions. The benchmark tool and audio are separate from this repository. File processing does not measure the wait between releasing a shortcut and seeing the final text.

After cleanup, mean accuracy was **86.76%** against references with fillers removed. This comparison can penalize useful rewrites and cannot fully measure meaning. Fact Guard checks details such as numbers, negations, and identifiers during standard cleanup. Verify important amounts, conditions, and names against the source.

</details>

<a id="dev"></a>

## Run from source and contribute

The app uses Tauri 2, Rust, React 19, and TypeScript. Set up Node.js 20, stable Rust, and the Tauri build tools for your platform. Follow the matching workflow below to obtain the sherpa-onnx 2.0.4 static library for your architecture. Set `SHERPA_ONNX_LIB_DIR` to the extracted `lib` directory.

[Windows x64](./.github/workflows/build-windows-x64.yml) · [Windows ARM64](./.github/workflows/build-windows-arm64.yml) · [macOS Apple silicon](./.github/workflows/build-macos-dmg.yml)

Install dependencies and start the desktop app from the repository root.

```sh
npm ci
npm run tauri dev
```

Before submitting a change, run `npm run build` for the frontend and `cargo test --release --manifest-path src-tauri/Cargo.toml` for Rust tests. The Windows x64 [packaging script](./scripts/build-windows-x64.ps1) stops processes named `shion-type` and `llama-server`. Use the commands above for routine development.

| Area | Entry points |
| --- | --- |
| Audio input and echo cancellation | [Capture](./src-tauri/src/infra/audio_capture.rs) · [Echo cancellation](./src-tauri/src/infra/aec.rs) |
| Drafts, final transcription, and insertion | [Recognition](./src-tauri/src/asr.rs) · [Dictation](./src-tauri/src/services/dictation.rs) |
| Cleanup, translation, and fact checks | [Text pipeline](./src-tauri/src/pipeline/mod.rs) · [Model calls](./src-tauri/src/llm.rs) · [Fact Guard](./src-tauri/src/fact_guard.rs) |
| Personal memory and meetings | [Learning](./src-tauri/src/personal_memory.rs) · [Meeting processing](./src-tauri/src/services/meeting_svc.rs) |
| Desktop UI and model installation | [Features](./src/features/) · [Setup guide](./src/features/engine/ModelCapabilityHub.tsx) · [Hardware detection](./src-tauri/src/installer.rs) |

For recognition issues, include your OS, app version, models, input mode, and a redacted example with the expected wording, raw transcript, and final text. For latency issues, distinguish first and subsequent runs, and specify whether you measured file processing or the time from releasing the key to text appearing. Omit API keys and private recordings.

[Architecture notes](./docs/ARCHITECTURE.md) · [Architecture diagram](./docs/diagrams/architecture-en.svg) · [Dictation flow](./docs/diagrams/workflow-en.svg) · [Product spec](./docs/PRD.md)

## Credits and license

Thanks to the authors and maintainers of these projects, models, and typefaces.

- [OpenTypeless](https://github.com/tover0314-w/opentypeless), [Handy](https://github.com/cjpais/Handy), [Tauri](https://github.com/tauri-apps/tauri), [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), [llama.cpp](https://github.com/ggml-org/llama.cpp)
- [whisper.cpp](https://github.com/ggml-org/whisper.cpp), [GenieX](https://github.com/qualcomm/GenieX), [BlackHole](https://github.com/ExistentialAudio/BlackHole), [Nunito](https://github.com/googlefonts/nunito), [Resource Han Rounded CN](https://github.com/CyanoHao/Resource-Han-Rounded)
- [Qwen3](https://github.com/QwenLM/Qwen3), [Qwen3.5](https://huggingface.co/unsloth), [Qwen3-ASR](https://github.com/QwenLM/Qwen3-ASR), [Qwen3-1.7B-Dictation-Polish](https://huggingface.co/liangyue36/qwen3-1.7b-dictation-polish-GGUF)
- [Paraformer](https://github.com/modelscope/FunASR), [SenseVoice](https://github.com/FunAudioLLM/SenseVoice), [Whisper-Large-v3-Turbo](https://github.com/openai/whisper), [Silero VAD](https://github.com/snakers4/silero-vad), [pyannote](https://github.com/pyannote/pyannote-audio), [3D-Speaker](https://github.com/modelscope/3D-Speaker)

ShionType source code is available under the [MIT License](./LICENSE). Third-party models, runtimes, and fonts retain their own licenses.

<p align="center"><a href="#top">Back to top</a></p>
