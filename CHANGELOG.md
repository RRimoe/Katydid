# Changelog

One section per release, newest first; one version covers every platform. `scripts/release.sh`
writes it from the `feat:` and `fix:` commits since the last tag, grouped by platform (the commit's
scope), and the release workflow publishes it as the release notes. Lines under `## Unreleased` become the release's summary.

Katydid is a fork of [Cicada](https://github.com/wquguru/cicada) 1.11.0. Everything up to that
release is in [Cicada's changelog](https://github.com/wquguru/cicada/blob/main/CHANGELOG.md); the
sections below are Katydid's own.

## 0.6.6 — 2026-12-31

On Windows, updating Katydid now updates its local AI too. Until now the first one installed stayed, so later improvements to dubbing, MP4 included, never arrived.

### Windows

#### Fixed

- Updating Katydid also updates its local AI, so a video dubbed as MP4 is saved as MP4 and the dubbing improvements of the last versions arrive

### Mac

#### Fixed

- After an update, the local AI of the previous version no longer keeps running

### Linux

#### Fixed

- After an update, the local AI of the previous version no longer keeps running

## 0.6.5 — 2026-12-30

Dubbed voices sound more like the people in the video, in every language.

### Mac

#### Fixed

- A dubbed voice keeps the pitch of the original one; in some languages, such as Portuguese, it could come out higher
- Dubbed lines are brought closer to the original voice when that helps, without spoiling the pronunciation
- Dubbing downloads one more component, about 1.1 GB, the first time

### Windows

#### Fixed

- A dubbed voice keeps the pitch of the original one; in some languages, such as Portuguese, it could come out higher
- Dubbed lines are brought closer to the original voice when that helps, without spoiling the pronunciation
- Dubbing downloads one more component, about 1.1 GB, the first time

### Linux

#### Fixed

- A dubbed voice keeps the pitch of the original one; in some languages, such as Portuguese, it could come out higher
- Dubbed lines are brought closer to the original voice when that helps, without spoiling the pronunciation
- Dubbing downloads one more component, about 1.1 GB, the first time

## 0.6.4 — 2026-12-30

Dubbed videos are saved as MP4, ready for iPhone and TVs, or as MKV if you prefer.

### Mac

#### Added

- Choose the format of a dubbed video: MP4, which opens on iPhone, TVs and almost every device, or MKV
- A video that iPhone can't play is converted when you choose MP4

### Windows

#### Added

- Choose the format of a dubbed video: MP4, which opens on iPhone, TVs and almost every device, or MKV
- A video that iPhone can't play is converted when you choose MP4

### Linux

#### Added

- Choose the format of a dubbed video: MP4, which opens on iPhone, TVs and almost every device, or MKV
- A video that iPhone can't play is converted when you choose MP4

## 0.6.3 — 2026-12-30

Katydid uses the graphics card whenever there is one, for translation, dubbing voices and subtitles from a link.

### Mac

#### Fixed

- If the local AI stops unexpectedly, it starts again by itself

### Windows

#### Fixed

- On a PC with an NVIDIA card, translation and dubbing voices use the graphics card; before, they ran on the processor without saying so
- A graphics card with little memory takes the part of the models that fits, and if it fails the work goes on with the processor
- If the local AI stops unexpectedly, it starts again by itself
- Subtitles from a link say sooner when to start the video, and no longer show a wrong number of minutes

### Linux

#### Fixed

- A graphics card with little memory takes the part of the models that fits, and if it fails the work goes on with the processor
- If the local AI stops unexpectedly, it starts again by itself

## 0.6.2 — 2026-12-29

Dubbed sentences are written to last about as long as the original ones, so the voices keep their natural speed.

### Mac

#### Fixed

- In a dubbed video a long line that would end too early is said in more words with the same meaning, so it lasts about as long as the original
- In a dubbed video the voice is no longer slowed down to fill the time

### Windows

#### Fixed

- In a dubbed video a long line that would end too early is said in more words with the same meaning, so it lasts about as long as the original
- In a dubbed video the voice is no longer slowed down to fill the time

### Linux

#### Fixed

- In a dubbed video a long line that would end too early is said in more words with the same meaning, so it lasts about as long as the original
- In a dubbed video the voice is no longer slowed down to fill the time

## 0.6.1 — 2026-12-29

Dubbed videos stay closer to the picture, and scraps of the original voice are no longer heard under the new one.

### Mac

#### Fixed

- In a dubbed video the new voice follows the pauses of the original one and no longer finishes long before the person stops talking
- In a dubbed video recorded in a quiet place, scraps of the original voice are no longer heard under the new one

### Windows

#### Fixed

- In a dubbed video the new voice follows the pauses of the original one and no longer finishes long before the person stops talking
- In a dubbed video recorded in a quiet place, scraps of the original voice are no longer heard under the new one

### Linux

#### Fixed

- In a dubbed video the new voice follows the pauses of the original one and no longer finishes long before the person stops talking
- In a dubbed video recorded in a quiet place, scraps of the original voice are no longer heard under the new one

## 0.6.0 — 2026-12-29

On Windows, subtitles can be prepared ahead from a video's link, so they appear in sync with the voice instead of a moment later. Mac and Linux have no changes in this version.

### Mac

No changes for the Mac: same app as 0.5.3, with the new version number.

### Windows

#### New

- Subtitles from a link: paste a video's link or drop a file, and Katydid transcribes and translates it ahead of you, then shows each subtitle as the person speaks ([#7](https://github.com/RRimoe/Katydid/pull/7))
- The subtitles find the video by its sound and follow pauses, jumps and playback at 0.75x, 1.25x and 1.5x ([#7](https://github.com/RRimoe/Katydid/pull/7))

### Linux

No changes for Linux: same app as 0.5.3, with the new version number.

## 0.5.3 — 2026-12-29

Dubbed videos sound more natural: voices speak without the accent of the original language, and each character keeps one voice from start to end.

### Mac

#### Fixed

- In a dubbed video each character keeps the same voice ([98f0e31](https://github.com/RRimoe/Katydid/commit/98f0e319f649fc9ecf42f7ca17c95a2bece440c3))
- Dubbed voices speak the new language without the accent of the original one ([4110191](https://github.com/RRimoe/Katydid/commit/41101916e30af204e35b0aa00a28c0654ff810fc))
- A dubbed video no longer leaves a well translated line in the original language ([d662dd1](https://github.com/RRimoe/Katydid/commit/d662dd172db2f5aa919db20ac22ae9638509fc89))

### Windows

#### Fixed

- In a dubbed video each character keeps the same voice ([98f0e31](https://github.com/RRimoe/Katydid/commit/98f0e319f649fc9ecf42f7ca17c95a2bece440c3))
- Dubbed voices speak the new language without the accent of the original one ([4110191](https://github.com/RRimoe/Katydid/commit/41101916e30af204e35b0aa00a28c0654ff810fc))
- A dubbed video no longer leaves a well translated line in the original language ([d662dd1](https://github.com/RRimoe/Katydid/commit/d662dd172db2f5aa919db20ac22ae9638509fc89))

### Linux

#### Fixed

- In a dubbed video each character keeps the same voice ([98f0e31](https://github.com/RRimoe/Katydid/commit/98f0e319f649fc9ecf42f7ca17c95a2bece440c3))
- Dubbed voices speak the new language without the accent of the original one ([4110191](https://github.com/RRimoe/Katydid/commit/41101916e30af204e35b0aa00a28c0654ff810fc))
- A dubbed video no longer leaves a well translated line in the original language ([d662dd1](https://github.com/RRimoe/Katydid/commit/d662dd172db2f5aa919db20ac22ae9638509fc89))

## 0.5.0 — 2026-12-29

Local translation is much faster and better: Gemma 4 E2B in the light profile, speech recognition that stays loaded, translations that appear as they are written, and notes written after the meeting. On Windows a Video mode shows only the translation, and the models load when the app opens.

Version 0.5.0 dubs a video from a link or a file, on your own computer and in voices close to the original ones, also from Japanese, Korean, Chinese and Cantonese.

### Mac

#### New

- The light profile uses Gemma 4 E2B, which translates better and faster ([6f21ccd](https://github.com/RRimoe/Katydid/commit/6f21ccdd00ec1a8c82b53bf1f46d434a4e51418b))
- The local AI streams translations and speech, and final transcription goes before drafts ([d0c2d76](https://github.com/RRimoe/Katydid/commit/d0c2d763a301d7bb1b44dab11e7111ce1a8b9329))
- Local translations stream in on the Mac and sentences are cut sooner ([ef14cb2](https://github.com/RRimoe/Katydid/commit/ef14cb26c8a0d8a86f9f3b9a7152d6fb44e459a2))
- Dub a video from a link or file into six languages, on your own computer ([d268fe7](https://github.com/RRimoe/Katydid/commit/d268fe7ba29d4431320419309986c5694be19895))
- Dubbing a video calls its models less often, so it takes less time ([020d238](https://github.com/RRimoe/Katydid/commit/020d23833ed7a4ccfe577c216b8710530c6db242))

#### Fixed

- Keep your settings after the move to the Katydid bundle id ([5590b48](https://github.com/RRimoe/Katydid/commit/5590b48e561c59a9ebfc1a3a0aff12c3e06a2616))
- Let the local AI download models over HTTPS ([3e753cc](https://github.com/RRimoe/Katydid/commit/3e753cc9fdad8cae27d6c5bfe8237c67f18752e1))
- Say when the local AI has no models instead of reporting it ready ([60d52a5](https://github.com/RRimoe/Katydid/commit/60d52a5b6c7e6cd860391ac973072fea9bb2ba5e))
- Pin the Parakeet model's SHA-256 so it downloads without the GitHub API ([d65c451](https://github.com/RRimoe/Katydid/commit/d65c4517f5ee1d51ffe034a1af7c8461edf932c2))
- The local AI hears audio sent by the Windows app ([b1a5daa](https://github.com/RRimoe/Katydid/commit/b1a5daaef03d34e7e2f5a357b89960394265ed5b))
- A second local AI process no longer locks the app out ([f07dc75](https://github.com/RRimoe/Katydid/commit/f07dc752d4f12f2bdc086fe4ba3fb1467c53eb65))
- Local subtitles keep up by keeping the speech model loaded and not waiting for the notes ([3b0df4e](https://github.com/RRimoe/Katydid/commit/3b0df4e2499861a5566400bfa2f37babf3bfb4fd))
- Local notes are no longer cut off and the light profile uses the graphics card ([0f108e1](https://github.com/RRimoe/Katydid/commit/0f108e18eabfb93eadffa8c250f299d3159a11bd))
- Local transcription is fast again on many-core computers ([f9719b7](https://github.com/RRimoe/Katydid/commit/f9719b75b533efc1c067f3bf60b592259fb42e59))
- Laptops with integrated graphics get the light profile recommended ([5466adb](https://github.com/RRimoe/Katydid/commit/5466adb9cd35e155c33c78589212c6dad5a553a2))
- Local translations start appearing as soon as the model writes the first word ([4ee41fd](https://github.com/RRimoe/Katydid/commit/4ee41fdc9b4a90e8fc0a740308952be2f92ceef6))
- Each local spoken clause starts playing as soon as it is synthesized ([5d461ae](https://github.com/RRimoe/Katydid/commit/5d461ae9fd47046117a88fab58b0c8cf8f2bc0d1))
- A full stop heard at a short pause or a length cut no longer splits a sentence into two lines ([aed5cb3](https://github.com/RRimoe/Katydid/commit/aed5cb3072eb233b7baecf6323d659686cbb891a))
- Slow computers have time to load the local models, and a loaded profile is not loaded again ([3ec10dc](https://github.com/RRimoe/Katydid/commit/3ec10dcefe6be9319381093d46aa2f131dd1779c))
- The Light profile downloads again after the speech models were republished ([81f166c](https://github.com/RRimoe/Katydid/commit/81f166c43210d548f8008cc1d929beff4e118a36))

### Windows

#### New

- Local notes are written after the meeting so subtitles stay fast ([d29eac7](https://github.com/RRimoe/Katydid/commit/d29eac7b32996ddf7af53c89d466740e604b00d5))
- Words show while someone speaks and local translations arrive sooner ([eb18fe8](https://github.com/RRimoe/Katydid/commit/eb18fe83397c5058bf51ba0b01fb82e918051707))
- Local translation knows what the conversation is about ([5644f99](https://github.com/RRimoe/Katydid/commit/5644f99c2ba2a51e8c5130647974a025aa81089c))
- Draft translations show while someone speaks and speech starts clause by clause ([bc5141f](https://github.com/RRimoe/Katydid/commit/bc5141f123d1af1ec9ec203b5fe2656807346914))
- A Video mode shows only the translation, and the local models load when the app opens ([11b27cd](https://github.com/RRimoe/Katydid/commit/11b27cdd511babdf560fc169d1d6cc6e0747321d))
- Dub a video from a link or file into six languages, on your own computer ([29620e6](https://github.com/RRimoe/Katydid/commit/29620e63b80be752975c23a768b128518c71b013))
- Dubbed voices sound closer to the original ones and each phrase starts when the original does ([32a7e67](https://github.com/RRimoe/Katydid/commit/32a7e67cc8bf52d1b345395f98002e12c63b1274))
- A whole film can be dubbed overnight, with the computer kept awake and hiccups retried ([275e827](https://github.com/RRimoe/Katydid/commit/275e827d3f0e968263bbc8acf974c49e629db8a8))
- Dub anime and films in Japanese, Korean, Chinese and other Asian languages ([01efedd](https://github.com/RRimoe/Katydid/commit/01efedd1b1262740df4f5aac9a9e43f58f3c6e04))
- Dubbing a video calls its models less often, so it takes less time ([020d238](https://github.com/RRimoe/Katydid/commit/020d23833ed7a4ccfe577c216b8710530c6db242))

#### Fixed

- The local AI is started once and its errors are readable ([ed7e6ad](https://github.com/RRimoe/Katydid/commit/ed7e6ad8db67093b312222f9dd6a643b04280fe4))
- Local notes always have topics and take half the time ([0b791d5](https://github.com/RRimoe/Katydid/commit/0b791d549bd3f695305fd25ab2649873da54b44f))
- Spoken translations no longer start with the model's preamble or untranslated text ([1dbcd0e](https://github.com/RRimoe/Katydid/commit/1dbcd0e6889d1d20195cca3ba88d2b620e2c1398))
- Live notes keep updating during speech with online AI services ([2567e3e](https://github.com/RRimoe/Katydid/commit/2567e3eb7290ddef5819425d83588fdd915d7c7a))
- Late translations and corrections of earlier lines show up in the transcript ([1fd5b12](https://github.com/RRimoe/Katydid/commit/1fd5b123c4948b4d19e2f9fb6acbeac55115af25))
- A full stop heard at a short pause no longer splits a sentence into two lines ([a435b3e](https://github.com/RRimoe/Katydid/commit/a435b3e414346e692f14ab535db8c834c5c0c6c8))
- Local translations no longer repeat the line before ([569db55](https://github.com/RRimoe/Katydid/commit/569db55cb62c6c2bef061d6827501bdb3e14b471))
- The meeting models are no longer loaded while a video is being dubbed ([efb6300](https://github.com/RRimoe/Katydid/commit/efb63002d5918840efcf70752b61d2f0d8fa07e3))
- The dubbed track no longer drifts from the picture near the end of a long film ([8e1dc8a](https://github.com/RRimoe/Katydid/commit/8e1dc8a9b3d28206f73785cc691fc83470ff7d5b))
- A sentence broken by a short pause is dubbed as one line, by one voice ([d72f6cb](https://github.com/RRimoe/Katydid/commit/d72f6cb71b993132340fbfc9abe864a33e367f67))
- Dubbing no longer adds words the original does not say to fill the time ([8a951c5](https://github.com/RRimoe/Katydid/commit/8a951c51abed11de98fe9f2e4f756d4b0ed3a1be))
- Dubbing uses feminine and masculine words that match who speaks and who listens ([ad201c7](https://github.com/RRimoe/Katydid/commit/ad201c766fd0ddeb5cbff44cc9e85ae6e8e49b26))
- A dubbed line that comes out short stays short instead of getting new words ([fefdb23](https://github.com/RRimoe/Katydid/commit/fefdb235f0fb260aca2008b366abd3e776c54a67))

### Linux

#### New

- Local words and translations show while someone speaks ([e8ec1d7](https://github.com/RRimoe/Katydid/commit/e8ec1d72e2096b66b7a2327795626726de2f682b))
- Dub a video from a link or file into six languages, on your own computer ([017fdcb](https://github.com/RRimoe/Katydid/commit/017fdcb6f7b287d089fdaa061d3a1c5388f6a219))
- Dubbing a video calls its models less often, so it takes less time ([020d238](https://github.com/RRimoe/Katydid/commit/020d23833ed7a4ccfe577c216b8710530c6db242))

#### Fixed

- Late translations and corrections of earlier lines show up in the transcript ([88e7f55](https://github.com/RRimoe/Katydid/commit/88e7f551b9247653ea6bf830c72c8f455a5fde67))
- A full stop heard at a short pause no longer splits a sentence into two lines ([d402ab3](https://github.com/RRimoe/Katydid/commit/d402ab3f8e8aec35b3f419e00a81b136ad687db3))
- Local translations no longer repeat the line before ([e39bb23](https://github.com/RRimoe/Katydid/commit/e39bb23f89fda584c67c821a2d2b1f075a26ea0f))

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
