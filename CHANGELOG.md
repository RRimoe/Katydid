# Changelog

One section per release, newest first; one version covers every platform. `scripts/release.sh`
writes it from the `feat:` and `fix:` commits since the last tag, grouped by platform (the commit's
scope), and the release workflow publishes it as the release notes. Lines under `## Unreleased` become the release's summary.

Katydid is a fork of [Cicada](https://github.com/wquguru/cicada) 1.11.0. Everything up to that
release is in [Cicada's changelog](https://github.com/wquguru/cicada/blob/main/CHANGELOG.md); the
sections below are Katydid's own.

## Unreleased

Local translation is much faster and better: Gemma 4 E2B in the light profile, speech recognition that stays loaded, translations that appear as they are written, and notes written after the meeting. On Windows a Video mode shows only the translation, and the models load when the app opens.

Version 0.5.0 dubs a video from a link or a file, on your own computer and in voices close to the original ones, also from Japanese, Korean, Chinese and Cantonese.

## 0.3.0 — 2026-11-30

Katydid speaks with its own local voices: Kokoro-82M runs in the sidecar, so simultaneous interpreting no longer needs a cloud voice.

### Mac

#### New

- With the Katydid local AI service, interpreting speaks through Kokoro-82M voices made on this computer, in Italian, English, Spanish, French, Portuguese, Japanese and Chinese ([58cc9d2](https://github.com/RRimoe/Katydid/commit/58cc9d241226b32eb02231370630f62777fba6f5))

### Windows

#### New

- With the Katydid local AI service, interpreting speaks through Kokoro-82M voices made on this PC ([58cc9d2](https://github.com/RRimoe/Katydid/commit/58cc9d241226b32eb02231370630f62777fba6f5))

#### Fixed

- The app reaches the local AI service even when Windows has a proxy set ([2589ce8](https://github.com/RRimoe/Katydid/commit/2589ce8fbdf626cf2ecb84a00a4551fbbcd0bd93))

### Linux

#### New

- With the Katydid local AI service, interpreting speaks through Kokoro-82M voices made on this computer ([58cc9d2](https://github.com/RRimoe/Katydid/commit/58cc9d241226b32eb02231370630f62777fba6f5))

## 0.2.0 — 2026-11-30

Faster recognition on laptops without a GPU, and one installer on Windows that carries the local AI with it.

### Mac

#### New

- The Light profile recognizes speech with NVIDIA Parakeet TDT 0.6B v3, fast enough on a CPU ([c0bed79](https://github.com/RRimoe/Katydid/commit/c0bed79af115b55060200fcb65d8063783bad968))
- Settings › AI Service shows the detected hardware, the three profiles with one-click download, download progress and the memory guard, in the dark theme ([c0bed79](https://github.com/RRimoe/Katydid/commit/c0bed79af115b55060200fcb65d8063783bad968))
- The local AI picks the llama.cpp, whisper.cpp and sherpa-onnx builds for this computer from their GitHub releases ([c0bed79](https://github.com/RRimoe/Katydid/commit/c0bed79af115b55060200fcb65d8063783bad968))

### Windows

#### New

- The installer is one file that carries the local AI service and installs it beside the app ([c0bed79](https://github.com/RRimoe/Katydid/commit/c0bed79af115b55060200fcb65d8063783bad968))
- The Light profile recognizes speech with NVIDIA Parakeet TDT 0.6B v3, fast enough on a CPU ([c0bed79](https://github.com/RRimoe/Katydid/commit/c0bed79af115b55060200fcb65d8063783bad968))

### Linux

#### New

- Settings › AI Service shows the detected hardware, the three profiles with one-click download and the memory guard, and the whole app uses the dark theme ([c0bed79](https://github.com/RRimoe/Katydid/commit/c0bed79af115b55060200fcb65d8063783bad968))
- The Light profile recognizes speech with NVIDIA Parakeet TDT 0.6B v3, fast enough on a CPU ([c0bed79](https://github.com/RRimoe/Katydid/commit/c0bed79af115b55060200fcb65d8063783bad968))

## 0.1.1 — 2026-11-30

### Mac

No changes; released to keep every platform on the same version.

### Windows

#### New

- The Windows app uses Katydid's dark theme ([9d4694c](https://github.com/RRimoe/Katydid/commit/9d4694c6d1975090d7595cc3cfaf761ecc40aba3))

### Linux

No changes; released to keep every platform on the same version.

## 0.1.0 — 2026-11-30

The first Katydid release: Cicada renamed, in Italian, with a local AI service that needs no API key.

### Mac

#### New

- The app is called Katydid, has a new icon and speaks Italian ([a17840d](https://github.com/RRimoe/Katydid/commit/a17840d3bbefb1b0da2e5c1117f831236b36766e))
- Katydid Local AI is the default AI service: it detects the GPU, offers Light, Balanced and High profiles, downloads the models and runs recognition, translation and notes on this computer without an API key ([18e9280](https://github.com/RRimoe/Katydid/commit/18e9280cf470868d2cd45f71aacb739fff4dcbc2))
- Models load when a meeting starts and are unloaded when it ends, and a lighter profile is used when memory is short ([18e9280](https://github.com/RRimoe/Katydid/commit/18e9280cf470868d2cd45f71aacb739fff4dcbc2))

### Windows

#### New

- The app is called Katydid and speaks Italian ([a17840d](https://github.com/RRimoe/Katydid/commit/a17840d3bbefb1b0da2e5c1117f831236b36766e))
- Katydid Local AI is the default AI service, with Light, Balanced and High profiles and no API key ([18e9280](https://github.com/RRimoe/Katydid/commit/18e9280cf470868d2cd45f71aacb739fff4dcbc2))

### Linux

#### New

- The app is called Katydid and speaks Italian ([a17840d](https://github.com/RRimoe/Katydid/commit/a17840d3bbefb1b0da2e5c1117f831236b36766e))
- Katydid Local AI is the default AI service, with Light, Balanced and High profiles and no API key ([18e9280](https://github.com/RRimoe/Katydid/commit/18e9280cf470868d2cd45f71aacb739fff4dcbc2))
