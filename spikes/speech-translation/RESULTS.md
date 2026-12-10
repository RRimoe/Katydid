# Results (2026-12-10)

CPU only: 4 vCPU cloud container, 15 GB RAM, llama.cpp b12774, sherpa-onnx 1.13.8. Four synthetic Kokoro clips (29 Silero segments, 24 app segments).
Latency per segment, median (p90). First word = cut wait + ASR + time to first token; full = cut wait + ASR + whole reply.
For C the Italian only starts after the ORIGINAL line, so its first word is close to full.
RAM is the llama-server peak; text pipelines also need Parakeet (~0.95 GB).

| Run | Segmenter | First word s | Full s | LLM peak GB | Bad segments |
|---|---|---|---|---|---|
| A Gemma 4 E2B text (light today) | app | 1.55 (2.04) | 3.74 (5.26) | 4.6 | 0/24, but cut mid-sentence |
| B Gemma 4 E2B text | silero | 1.20 (2.20) | 3.02 (3.68) | 4.6 | 1/29 |
| B Gemma 3 1B | silero | 1.57 (2.42) | 2.52 (3.05) | 1.6 | 4/29 (repeats, English) |
| B Qwen2.5 1.5B | silero | 1.17 (2.06) | 2.17 (3.31) | 2.2 | 16/29 left in English |
| B Ministral 3 3B | silero | 1.70 (2.23) | 3.99 (4.88) | 5.4 | 1/29 |
| C Gemma 4 E2B audio (BF16 mmproj) | silero | ~5.1 | 5.08 (6.27) | 5.8 | 2/29 (format, invented words) |
| C Qwen2.5-Omni 3B audio (F16 mmproj) | silero | ~27 | 27.1 (29.9) | 7.6 | 4/29 (format) |

Original WER: Parakeet 3-14% everywhere. C Gemma 4 E2B: 5-13%, 18.5% on the noisy clip (one reply echoed the prompt, one added "keep it until"); it spells numbers and drops punctuation. C Qwen2.5-Omni: 3-9% but writes "TRANslazione:" in 3 replies.

Bad = empty, untranslated (mostly English) or a repeat of the previous line, by a crude word check (results/*.json have every segment).
