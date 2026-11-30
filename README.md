<p align="center">
  <img src="docs/icon.png" width="128" height="128" alt="Katydid logo">
</p>

<h1 align="center">Katydid</h1>

<p align="center">
  <strong>Zero-config, 100% local AI live subtitles, bilingual meeting notes, and simultaneous voice interpreting.</strong><br>
  No API keys. No Ollama or LM Studio to install. No bots joining your calls.
</p>

<p align="center">
  <a href="https://github.com/RRimoe/Katydid/releases"><img src="https://img.shields.io/badge/Version-v0.3.0-00C885?style=for-the-badge&logoColor=091311" alt="Version v0.3.0"></a>
  &nbsp;
  <a href="README.md"><img src="https://img.shields.io/badge/English-Active-1C212C?style=for-the-badge" alt="English"></a>
  &nbsp;
  <a href="README.it.md"><img src="https://img.shields.io/badge/Italiano-Leggi%20in%20Italiano-0F1218?style=for-the-badge" alt="Leggi in Italiano"></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Windows-10%2F11-0F1218?logo=windows&logoColor=00C885" alt="Windows 10/11">
  <img src="https://img.shields.io/badge/macOS-14.4%2B-0F1218?logo=apple&logoColor=00C885" alt="macOS 14.4+">
  <img src="https://img.shields.io/badge/Linux-Ubuntu%2022.04%2B-0F1218?logo=ubuntu&logoColor=00C885" alt="Linux Ubuntu 22.04+">
  <img src="https://img.shields.io/badge/Sidecar-Rust-0F1218?logo=rust&logoColor=00C885" alt="Rust Sidecar">
  <img src="https://img.shields.io/badge/License-Apache--2.0-0F1218" alt="Apache-2.0 License">
</p>

---

**Katydid** is a dark-themed, zero-config, local-first fork of [Cicada](https://github.com/wquguru/cicada) built for effortless multilingual meetings, streams, and calls. It captures system audio directly without joining as a meeting bot, generates live bilingual subtitles and structured notes, separates speakers locally, and translates your own voice back into the call in real time.

Instead of asking users to register API keys, configure local ports, or manually install external runtimes like Ollama or LM Studio, Katydid bundles a lightweight cross-platform Rust sidecar (`katydid-sidecar`) that auto-detects your GPU/CPU, lets you pick one of **3 one-click hardware profiles**, verifies model integrity via SHA-256, and frees 100% of RAM/VRAM as soon as your call ends.

<p align="center">
  <img src="docs/screenshot-main.png" width="860" alt="Katydid dark UI showing structured bilingual meeting notes, conclusions, action items, and topics">
</p>

---

## Highlights

- **Zero-Config Local AI**: No API keys, no local URLs, no external AI apps required. Open Katydid, pick a hardware profile, and start listening.
- **3 One-Click Hardware Profiles**: Pre-tuned Speech-to-Text (STT) + Translation/Notes (LLM) stacks for CPU laptops, 8 GB GPUs / Apple Silicon, and 12 GB+ GPUs.
- **Automatic Hardware Acceleration**: Auto-detects **CUDA** (NVIDIA), **Metal** (Apple Silicon), **Vulkan**, or **CPU AVX2** at startup without manual flags.
- **Dynamic Memory Guard (Anti-Swap)**: Checks free RAM and VRAM before every meeting, safely downgrades to a lighter profile if memory is tight, and unloads all workers the second the call ends.
- **100% Offline & Private Mode**: Audio, transcripts, voiceprints, and notes stay strictly on your machine — zero traffic to Google or external cloud APIs when offline mode is enabled.
- **Built-in VAD & Prompt Hardening**: Voice Activity Detection filters silence before transcription; context windows (`2048`/`4096`), Flash Attention, and low-latency translation prompts are pre-configured in the manifest.
- **Katydid Dark Theme & Multilingual UI**: Cohesive dark UI across Windows, macOS, and Linux, fully localized in **Italian**, **English**, **Chinese**, **Japanese**, and **Korean**.
- **Guided Virtual Microphone Setup**: Optional one-click **VB-Cable** setup right inside the Windows installer (SHA-256 verified), automatic PipeWire/PulseAudio virtual mic on Linux, and guided BlackHole 2ch setup on macOS.
- **Remote Model Manifest**: Recommended models, quantized Hugging Face links, and prompts live in [`sidecar/models-manifest.json`](sidecar/models-manifest.json) with automatic offline cache fallback.

---

## Architecture

Katydid decouples AI inference from the native desktop clients via a single ~1.2 MB Rust sidecar running silently on `http://127.0.0.1:18765` and exposing standard OpenAI-compatible endpoints (`/v1/audio/transcriptions`, `/v1/chat/completions`, and `/v1/audio/speech`) plus Katydid lifecycle APIs (`/v1/katydid/*`).

```mermaid
flowchart LR
    UI["Native Client<br/>Windows WPF · macOS SwiftUI · Linux GTK"] -->|Auto-start & lifecycle| SC["katydid-sidecar (Rust)<br/>127.0.0.1:18765"]
    SC -->|Hardware Auto-Detect<br/>CUDA / Metal / Vulkan / AVX2| GUARD["Anti-Swap Guard<br/>Load on call · Unload on stop"]
    SC -->|VAD + /v1/audio/transcriptions| STT["STT Engine<br/>Parakeet TDT 0.6B v3 / whisper.cpp"]
    SC -->|/v1/chat/completions| LLM["LLM Engine<br/>llama.cpp (Qwen 3.5 / Gemma 4 / Ministral 3)"]
    SC -->|/v1/audio/speech| TTS["Native TTS Engine<br/>Kokoro-82M (sherpa-onnx)"]
    SC -->|SHA-256 / ETag verified| HF["Hugging Face & GitHub Releases<br/>+ models-manifest.json"]
```

---

## 1-Click Hardware Profiles & Local AI Stack

<p align="center">
  <img src="docs/screenshot-local-ai.png" width="800" alt="Katydid zero-config Local AI settings showing automatic hardware acceleration, 3 one-click hardware profiles, Anti-Swap memory guard, and 100% offline mode">
</p>

| Profile | Target Hardware | Speech-to-Text (STT) | Translation & Notes (LLM) | Est. Memory | Optimizations |
|---|---|---|---|---|---|
| **Light** (`light`) | CPU only / 8 GB RAM | **NVIDIA Parakeet TDT 0.6B v3** (INT8) | **Ministral 3 3B** (`Q4_K_M`) | ~3.2 GB | `ctx 2048`, Flash Attention, VAD, `thinking: off` |
| **Balanced** (`balanced`) | 8 GB GPU / Apple Silicon | **Whisper Large v3 Turbo** (`Q5_0`) | **Qwen 3.5 4B** (`Q4_K_M`) | ~4.2 GB | `ctx 4096`, full GPU offload, Flash Attention, VAD |
| **High Quality** (`high`) | 12 GB+ Dedicated GPU | **Whisper Large v3 Turbo** (`Q8_0`) | **Qwen 3.5 9B** (`Q4_K_M`) | ~7.8 GB | `ctx 4096`, full GPU offload, Flash Attention, VAD |

Additional pre-configured models available in the manifest include **Gemma 4 E4B** (`Q4_K_M`), **Ministral 3 8B** (`Q4_K_M`), and **Kokoro 82M Multilingual TTS** (`kokoro-multi-lang-v1_0`, 24 kHz natural voices in Italian, English, Spanish, French, Portuguese, Japanese, and Chinese via `sherpa-onnx-offline-tts`). All model weights and runtimes (`llama.cpp`, `whisper.cpp`, `sherpa-onnx`) are downloaded directly from Hugging Face and GitHub Releases with resumable transfers, progress reporting, and SHA-256 / Hugging Face LFS ETag verification.

> **Prefer a cloud or LAN provider?** You can still switch at any time in **Settings › AI Service** to Ling, OpenRouter, ZenMux, OpenAI, or any OpenAI-compatible LAN server.

---

## Core Features

- **Works with any audio source**: Zoom, Microsoft Teams, Google Meet, Discord, Slack, Webex, YouTube, Twitch, podcasts, and local audio/video files — no bot joins your meeting.
- **Live bilingual subtitles & structured notes**: Floating non-intrusive notes window (hidden from screen sharing on macOS & Windows) with real-time summary, topics, conclusions, and action items.
- **Simultaneous voice interpreting**: Hold the talk key (right `Ctrl` on Windows, right `⌥` on macOS) and speak in your language — the call hears your translated speech through the virtual microphone.
- **On-device speaker separation**: Bundled WeSpeaker ResNet34-LM voiceprint model distinguishes speakers locally without sending audio to third-party servers.
- **Bilingual records & export**: Click any transcript line to jump straight to that moment in the recording, fix misheard terms across the whole session, and export to Markdown, Word, SRT, or an Obsidian vault folder.

---

## Quick Start & Building from Source

### Prerequisites
- **Rust toolchain** (`cargo`) — to build `katydid-sidecar`
- **Windows**: `.NET 10 SDK` (`dotnet`)
- **macOS**: Xcode Command Line Tools (`swift`)
- **Linux**: Python 3 + GTK 3 (`PyGObject`), PipeWire/PulseAudio

### 1. Build the Rust Sidecar

```bash
cargo build --release --manifest-path sidecar/Cargo.toml
cargo test --manifest-path sidecar/Cargo.toml
```

### 2. Run on Windows (Git Bash)

```bash
dotnet build windows/src/Cicada/Cicada.csproj
CICADA_DEV=1 ./windows/src/Cicada/bin/Debug/net10.0-windows10.0.19041.0/win-x64/Cicada.exe &
```

> `katydid-sidecar.exe` is automatically bundled both alongside `Cicada.exe` and embedded inside the single-file installer so end users need only one executable.

To run the Windows unit test suite:

```bash
dotnet run --project windows/tests/Cicada.Tests/Cicada.Tests.csproj
```

### 3. Build on macOS

```bash
scripts/build.sh
open build/Cicada.app
```

### 4. Build on Linux

```bash
linux/scripts/build.sh
```

---

## Project Layout

| Path | Description |
|---|---|
| [`sidecar/`](sidecar/) | Cross-platform Rust sidecar (`katydid-sidecar`), hardware detector, VAD, downloader, worker manager, and [`models-manifest.json`](sidecar/models-manifest.json) |
| [`windows/`](windows/) | Native Windows WPF client, single-file installer with guided VB-Cable setup, and unit tests |
| [`Sources/Cicada/`](Sources/Cicada/) | Native macOS SwiftUI client and shared Swift core |
| [`linux/`](linux/) | Native Linux GTK 3 client and PipeWire/PulseAudio virtual microphone integration |
| [`android/`](android/) | Android client with Italian & multilingual localization |
| [`Resources/`](Resources/) | Shared `.lproj` localization tables (`it`, `en`, `zh-Hans`, `ja`, `ko`) |

---

## Credits & License

Katydid is licensed under the **[Apache-2.0 License](LICENSE)**.

- Forked from [wquguru/cicada](https://github.com/wquguru/cicada) (Apache-2.0).
- Local inference powered by [llama.cpp](https://github.com/ggml-org/llama.cpp), [whisper.cpp](https://github.com/ggml-org/whisper.cpp), and [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (NVIDIA Parakeet TDT).
- Bundled speaker voiceprint model: [WeSpeaker](https://github.com/wenet-e2e/wespeaker) ResNet34-LM (CC BY 4.0).
- Virtual audio drivers (**VB-Cable** on Windows, **BlackHole 2ch** on macOS) are never bundled in the repository or installers; they are downloaded from their official sources only when requested by the user and verified against pinned SHA-256 checksums.
