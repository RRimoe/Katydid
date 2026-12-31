<p align="center">
  <img src="docs/icon.png" width="128" height="128" alt="Katydid logo">
</p>

<h1 align="center">Katydid</h1>

<p align="center">
  <strong>Live translated subtitles, meeting notes, voice interpreting, and video dubbing, with the AI running on your own computer.</strong><br>
  No API keys. No Ollama or LM Studio to install. No bots joining your calls.
</p>

<p align="center">
  <a href="https://github.com/RRimoe/Katydid/releases"><img src="https://img.shields.io/badge/Version-v0.6.6-00C885?style=for-the-badge&logoColor=091311" alt="Version v0.6.6"></a>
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

<p align="center">
  <a href="#download">Download</a> ·
  <a href="#dub-a-video">Dub a video</a> ·
  <a href="#core-features">Features</a> ·
  <a href="#1-click-hardware-profiles--local-ai-stack">Hardware profiles</a> ·
  <a href="#what-goes-online">What goes online</a> ·
  <a href="CHANGELOG.md">Changelog</a>
</p>

---

**Katydid** is a dark-themed, zero-config, local-first fork of [Cicada](https://github.com/wquguru/cicada) built for effortless multilingual meetings, streams, and calls. It captures system audio directly without joining as a meeting bot, generates live bilingual subtitles and structured notes, separates speakers locally, and translates your own voice back into the call in real time. It also dubs whole videos into another language, in voices close to the original ones.

Instead of asking users to register API keys, configure local ports, or manually install external runtimes like Ollama or LM Studio, Katydid bundles a lightweight cross-platform Rust sidecar (`katydid-sidecar`) that auto-detects your GPU/CPU, lets you pick one of **3 one-click hardware profiles**, downloads the models that profile needs, and unloads them when your call ends.

<p align="center">
  <img src="docs/screenshot-main.png" width="860" alt="Katydid dark UI showing structured bilingual meeting notes, conclusions, action items, and topics">
</p>

---

## Highlights

- **Zero-Config Local AI**: No API keys, no local URLs, no external AI apps required. Open Katydid, pick a hardware profile, and start listening.
- **3 One-Click Hardware Profiles**: Pre-tuned Speech-to-Text (STT) + Translation/Notes (LLM) stacks for CPU laptops, 8 GB GPUs / Apple Silicon, and 12 GB+ GPUs.
- **Automatic Hardware Acceleration**: Uses the graphics card whenever there is one, through **Vulkan** (NVIDIA, AMD, Intel) or **Metal** (Apple Silicon): it loads as much of the translation and voice models as the free memory holds and leaves the rest to the CPU. Whisper also uses **CUDA** on NVIDIA cards on Windows.
- **Dynamic Memory Guard (Anti-Swap)**: Checks free RAM and VRAM before every meeting, safely downgrades to a lighter profile if memory is tight, and unloads the models when the call ends. On Windows the models load when the app opens and stay in memory (about 4.5 GB with the Light profile) so listening starts at once; one switch turns that off.
- **Meeting or Video (Windows)**: Video mode shows only the translation as it is written, without speakers or notes, for the lowest delay.
- **Dub a video (new in 0.5.0)**: Paste a link or drop a file: Katydid translates the lines, speaks them in a voice cloned from each person, keeps the music and effects, and saves an MP4 or MKV with both audio tracks and both subtitles. See [Dub a video](#dub-a-video).
- **Subtitles from a link (Windows, new in 0.6.0)**: Give Katydid the video's link first: it listens and translates ahead of you, then shows each subtitle as the person speaks. See [Subtitles from a link](#subtitles-from-a-link).
- **Local mode**: With the Katydid local AI service and its offline switch on (both are the default), recognition, translation, notes, and voices run on your computer and Google Translate is never called. Records, recordings, and voiceprints are stored only on your computer. A few things still go online; see [What goes online](#what-goes-online).
- **Built-in VAD & tuned defaults**: Voice Activity Detection filters silence before transcription; an `8192`-token context window, Flash Attention, and short translation prompts are pre-configured in the manifest.
- **Katydid Dark Theme & Multilingual UI**: Cohesive dark UI across Windows, macOS, and Linux, fully localized in **Italian**, **English**, **Chinese**, **Japanese**, and **Korean**.
- **Guided Virtual Microphone Setup**: Optional one-click **VB-Cable** setup right inside the Windows installer (SHA-256 verified), automatic PipeWire/PulseAudio virtual mic on Linux, and guided BlackHole 2ch setup on macOS.
- **Model manifest**: Recommended models, quantized Hugging Face links, and prompts live in [`sidecar/models-manifest.json`](sidecar/models-manifest.json). The sidecar fetches the latest copy from this repository at startup and falls back to its cached or bundled copy when offline.

---

## Download

Get the latest version from the **[Releases page](https://github.com/RRimoe/Katydid/releases/latest)**.

| System | File | Install |
|---|---|---|
| **Windows** 10 (2004) or 11 | `Katydid-<version>-Windows-x64.exe` | Double-click it; no admin rights needed. If SmartScreen stops it: **More info › Run anyway**. |
| **macOS** 14.4 or later | `Katydid-<version>-macOS-AppleSilicon.dmg` or `-Intel.dmg` | Open it and drag **Katydid** into **Applications**. If macOS blocks the first launch: **System Settings › Privacy & Security › Open Anyway**. |
| **Linux** Ubuntu 22.04 or 24.04 | `Katydid-<version>-Linux.tar.gz` | `tar xzf Katydid-<version>-Linux.tar.gz && katydid-linux/install.sh` |

Then open Katydid, pick a hardware profile, and wait for its models to download, about 4 to 7.5 GB depending on the profile. Dubbing downloads its own components the first time you use it.

---

## Subtitles from a link

Live subtitles come a moment after the voice, because a sentence has to be heard before it can be translated. On Windows, **Subtitles from a link** in the tray panel removes that delay:

1. Paste the video's link, or drop a file, and pick the language. Katydid downloads only the audio, then transcribes and translates it.
2. When the bar at the bottom of the screen says so, play the video in your browser or player with its sound on. There is no need to wait for the whole video: Katydid keeps preparing ahead of you. On a computer without a graphics card and with fast talkers it may ask for a longer head start.
3. Katydid compares the computer's sound with the audio it downloaded, so it knows where you are. It follows pauses, jumps, and playback at 0.75x, 1.25x, and 1.5x, and waits while an advert plays.

It understands 25 European languages, Japanese, Korean, Chinese, and Cantonese. The video has to be one `yt-dlp` can download without signing in. If the video is muted, Katydid can't tell where you are.

---

## Dub a video

<p align="center">
  <img src="docs/screenshot-dub.png" width="680" alt="Katydid Dub a video window with the link field, target language, quality choice, and two example videos"><br>
  <sub>The dubbing window on Linux, with example videos.</sub>
</p>

Open **Dub a video** from the tray panel on Windows, the menu bar panel or the File menu on Mac, or the tray menu on Linux. It takes a link (any site `yt-dlp` supports, without signing in) or a video file, and dubs into Italian, English, Spanish, French, German, or Portuguese. It recognizes the language of the video by itself: 25 European languages, Japanese, Korean, Chinese and Cantonese, plus Thai, Vietnamese, Indonesian, Malay, Hindi, Filipino, Arabic, Persian, Turkish and Macedonian, which have been tested less. The first video in one of the non-European ones downloads about 2.7 GB more.

1. The voices are separated from the music and effects.
2. Each line is transcribed, matched to who says it, and timed on the actual sound of the voice, pauses included. Screams and laughs without words keep the original voice.
3. The local LLM writes translations meant to last as long as the original line, and Katydid picks the best fit.
4. Qwen3-TTS clones each person's voice from the video and speaks the line. Katydid keeps the take that is clear, sounds most like the original person, at the same pitch, and lands on time; a line that runs too long is rewritten, and one of eight words or more that ends too early is said in more words, if a check finds the same meaning. Chatterbox then brings the voice of the chosen take closer to the original one, and that version stays only if it really is closer and just as clear.
5. Each phrase starts where the original phrase starts, a shorter one keeps its natural speed and pauses where the person pauses, and the new voices are mixed with the original music into a `Katydid` folder in your videos.

The file is an **MP4** unless you choose otherwise: it opens on iPhone, iPad, TVs and almost every device. A video in a format those don't play (VP9, AV1, 10-bit H.264) is converted, which makes saving longer. **MKV** never touches the picture or the original audio, but on iPhone and iPad it needs an app like VLC. Both hold the dubbed audio, the original audio and the two subtitles, which start switched off.

**Fast** writes one translation and one take per line, **Balanced** compares several translations and up to three takes, **Cinema** makes up to six takes and uses a cleaner voice separation. A line is spoken again only when another take is likely to sound better. Without a graphics card the voices are slow: count about five seconds for every second of speech, for each take. A film is meant to run overnight: Katydid keeps the computer awake while it dubs, tries again by itself after a hiccup, and stops making extra takes after eight hours of work. Keep the laptop plugged in and open, and leave about 5 GB of free space for a two-hour film. Everything can be paused, picks up where it left off, and waits while a meeting is on. Only dub videos you have the right to use; the file's metadata says the dubbing was made with AI.

| Component | Use | License |
|---|---|---|
| [yt-dlp](https://github.com/yt-dlp/yt-dlp) and [Deno](https://github.com/denoland/deno) | Downloading a link | Unlicense, MIT |
| [FFmpeg](https://ffmpeg.org) | Reading and writing media (downloaded, run as a separate program) | GPL-3.0 |
| [Spleeter](https://github.com/deezer/spleeter), UVR MDX-Net | Separating voices from music | MIT |
| [Whisper tiny](https://github.com/openai/whisper) | Recognizing the language | MIT |
| [Qwen3-ASR 1.7B](https://huggingface.co/Qwen/Qwen3-ASR-1.7B) | Transcribing Asian and other non-European languages (downloaded only when needed) | Apache-2.0 |
| [SenseVoice Small](https://github.com/FunAudioLLM/SenseVoice) | Timing the words in Japanese, Korean, Chinese and Cantonese (downloaded only when needed) | FunASR Model License |
| [WeSpeaker](https://github.com/wenet-e2e/wespeaker) ResNet34-LM | Telling speakers apart | CC BY 4.0 |
| [Qwen3-TTS](https://github.com/QwenLM/Qwen3-TTS) 1.7B | Cloned voices (1.7 GB) | Apache 2.0 |
| [Chatterbox](https://github.com/resemble-ai/chatterbox) voice conversion, [ONNX build](https://huggingface.co/onnx-community/chatterbox-multilingual-ONNX) | Bringing each dubbed voice closer to the original one (1.1 GB) | MIT |

---

## Core Features

- **Works with any audio source**: Zoom, Microsoft Teams, Google Meet, Discord, Slack, Webex, YouTube, Twitch, podcasts, and local audio/video files — no bot joins your meeting.
- **Live bilingual subtitles & structured notes**: Floating non-intrusive notes window (hidden from screen sharing on macOS & Windows) with real-time summary, topics, conclusions, and action items.
- **Simultaneous voice interpreting**: Hold the talk key (right `Ctrl` on Windows, right `⌥` on macOS) and speak in your language — the call hears your translated speech through the virtual microphone.
- **On-device speaker separation**: Bundled WeSpeaker ResNet34-LM voiceprint model distinguishes speakers locally without sending audio to third-party servers.
- **Bilingual records & export**: Click any transcript line to jump straight to that moment in the recording, fix misheard terms across the whole session, and export to Markdown, Word, SRT, or an Obsidian vault folder.

---

## 1-Click Hardware Profiles & Local AI Stack

<p align="center">
  <img src="docs/screenshot-local-ai.png" width="800" alt="Katydid zero-config Local AI settings showing automatic hardware acceleration, 3 one-click hardware profiles, Anti-Swap memory guard, and the offline switch">
</p>

| Profile | Target Hardware | Speech-to-Text (STT) | Translation & Notes (LLM) | Est. Memory | Optimizations |
|---|---|---|---|---|---|
| **Light** (`light`) | CPU only / 8 GB RAM | **NVIDIA Parakeet TDT 0.6B v3** (INT8) | **Gemma 4 E2B** (`Q4_K_M`) | ~4.5 GB | `ctx 8192`, Flash Attention, VAD, `thinking: off` |
| **Balanced** (`balanced`) | 8 GB GPU / Apple Silicon | **Whisper Large v3 Turbo** (`Q5_0`) | **Qwen 3.5 4B** (`Q4_K_M`) | ~4.2 GB | `ctx 8192`, full GPU offload, Flash Attention, VAD |
| **High Quality** (`high`) | 12 GB+ Dedicated GPU | **Whisper Large v3 Turbo** (`Q8_0`) | **Qwen 3.5 9B** (`Q4_K_M`) | ~7.8 GB | `ctx 8192`, full GPU offload, Flash Attention, VAD |

Additional pre-configured models available in the manifest include **Gemma 4 E4B** (`Q4_K_M`), **Ministral 3 3B** and **8B** (`Q4_K_M`), and **Kokoro 82M Multilingual TTS** (`kokoro-multi-lang-v1_0`, 24 kHz natural voices in Italian, English, Spanish, French, Portuguese, Japanese, and Chinese via `sherpa-onnx-offline-tts`). German is spoken by Piper voices and Korean by a Mimic3 voice. All model weights and runtimes (`llama.cpp`, `whisper.cpp`, `sherpa-onnx`) are downloaded from Hugging Face and GitHub Releases with resumable transfers and progress reporting. Every download is checked against a SHA-256 before it is used: the one pinned in the manifest, the Hugging Face ETag, or the digest GitHub publishes for the release asset (or the release's `.sha256` file). A runtime whose hash can't be checked is not installed. The manifest downloaded at start can update models from Hugging Face and GitHub Releases, but never the runtimes.

> **Prefer a cloud or LAN provider?** You can still switch at any time in **Settings › AI Service** to Ling, OpenRouter, ZenMux, OpenAI, or any OpenAI-compatible LAN server.

---

## What goes online

In local mode (**Settings › AI Service › Katydid Local AI** with **100% local offline mode** on, the default), speech recognition, translation, notes, and voices run on your computer through the sidecar on `127.0.0.1`. Katydid still connects to the internet in these cases:

- **Model downloads**: when you pick a profile, the sidecar downloads its models and runtimes (`llama.cpp`, `whisper.cpp`, `sherpa-onnx`) from Hugging Face and GitHub Releases. After that they run offline. If the installed `llama.cpp` can't use your graphics card, the sidecar downloads the one that can (about 40 MB) from GitHub when it starts.
- **Dubbing**: the first time you dub a video, the sidecar downloads the dubbing components from Hugging Face and GitHub Releases. For a link, `yt-dlp` contacts the video's site from your computer, and the sidecar checks GitHub once a day for a newer `yt-dlp`. Transcription, translation, and voices run on your computer.
- **Subtitles from a link**: the same downloads as dubbing, without the voices: `yt-dlp` fetches the video's audio from its site. The sound of the computer is compared with it on your computer only.
- **Model manifest**: each time the sidecar starts, it fetches `sidecar/models-manifest.json` from this repository's `main` branch on GitHub.
- **Update checks**: the apps ask the GitHub API for new Katydid releases at launch and every few hours. No audio or text is sent. There is no switch for this yet.
- **Things you start yourself**: sharing a meeting link uploads that meeting to the share server (still upstream Cicada's `cicada.indaloop.app`); setting up the virtual microphone downloads VB-Cable or BlackHole; links in the app open in your browser.
- **On a Mac**, macOS may download speech or translation language files from Apple the first time a language is used.

If you turn the offline switch off, unfinished lines, and sentences the local model can't translate, go to Google Translate (`translate.googleapis.com`). If you pick another AI service (Ling, OpenRouter, ZenMux, OpenAI, or your own server), audio and text go to that service.

---

## Architecture

Katydid decouples AI inference from the native desktop clients via a single Rust sidecar running silently on `http://127.0.0.1:18765` and exposing standard OpenAI-compatible endpoints (`/v1/audio/transcriptions`, `/v1/chat/completions`, and `/v1/audio/speech`) plus Katydid lifecycle APIs (`/v1/katydid/*`).

```mermaid
flowchart LR
    UI["Native Client<br/>Windows WPF · macOS SwiftUI · Linux GTK"] -->|Auto-start & lifecycle| SC["katydid-sidecar (Rust)<br/>127.0.0.1:18765"]
    SC -->|Hardware Auto-Detect<br/>CUDA / Metal / Vulkan / AVX2| GUARD["Anti-Swap Guard<br/>Load on call · Unload on stop"]
    SC -->|VAD + /v1/audio/transcriptions| STT["STT Engine<br/>Parakeet TDT 0.6B v3 / whisper.cpp"]
    SC -->|/v1/chat/completions| LLM["LLM Engine<br/>llama.cpp (Qwen 3.5 / Gemma 4 / Ministral 3)"]
    SC -->|/v1/audio/speech| TTS["Native TTS Engine<br/>Kokoro-82M / Piper / Mimic3 (sherpa-onnx)"]
    SC -->|Downloads on first use| HF["Hugging Face & GitHub Releases<br/>+ models-manifest.json"]
```

---

## Build from Source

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
dotnet build windows/src/Katydid/Katydid.csproj
KATYDID_DEV=1 ./windows/src/Katydid/bin/Debug/net10.0-windows10.0.19041.0/win-x64/Katydid.exe &
```

> `katydid-sidecar.exe` is automatically bundled both alongside `Katydid.exe` and embedded inside the single-file installer so end users need only one executable.

To run the Windows unit test suite:

```bash
dotnet run --project windows/tests/Katydid.Tests/Katydid.Tests.csproj
```

### 3. Build on macOS

```bash
scripts/build.sh
open build/Katydid.app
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
| [`Sources/Katydid/`](Sources/Katydid/) | Native macOS SwiftUI client and shared Swift core |
| [`linux/`](linux/) | Native Linux GTK 3 client and PipeWire/PulseAudio virtual microphone integration |
| [`android/`](android/) | Android port of Cicada, without the local AI yet |
| [`ios/`](ios/) | iOS port of Cicada, without the local AI yet |
| [`Resources/`](Resources/) | Shared `.lproj` localization tables (`it`, `en`, `zh-Hans`, `ja`, `ko`) |

---

## Credits & License

Katydid is licensed under the **[Apache-2.0 License](LICENSE)**.

- Forked from [wquguru/cicada](https://github.com/wquguru/cicada) (Apache-2.0).
- Local inference powered by [llama.cpp](https://github.com/ggml-org/llama.cpp), [whisper.cpp](https://github.com/ggml-org/whisper.cpp), and [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (NVIDIA Parakeet TDT).
- Bundled speaker voiceprint model: [WeSpeaker](https://github.com/wenet-e2e/wespeaker) ResNet34-LM (CC BY 4.0).
- Virtual audio drivers (**VB-Cable** on Windows, **BlackHole 2ch** on macOS) are never bundled in the repository or installers; they are downloaded from their official sources only when requested by the user and verified against pinned SHA-256 checksums.
