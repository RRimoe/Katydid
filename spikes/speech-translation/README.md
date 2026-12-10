# Speech translation spike (EN to IT)

Experiment, not shipped. Compares the current local pipeline with direct speech translation.

- A: app segmenter (0.6 s pause, 8 s cap) + Parakeet TDT 0.6B v3 + Gemma 4 E2B text translation (light profile today)
- B: Silero VAD (0.3 s silence, 6 s hard cap) + Parakeet + 1-3B LLM (Gemma 3 1B, Qwen2.5 1.5B, Ministral 3 3B)
- C: Silero VAD + audio straight into an omni model via llama.cpp mtmd (Gemma 4 E2B + mmproj, Qwen2.5-Omni 3B), using the app's own LANG/ORIGINAL/TRANSLATION hear prompt

CPU only (4 cores, Linux), sherpa-onnx 1.13.8, llama.cpp b12774.

```bash
python3 -m venv venv && venv/bin/pip install sherpa-onnx==1.13.8 numpy soundfile psutil
python3 fetch.py dl                       # needs huggingface.co
venv/bin/python -I make_clips.py models/kokoro/kokoro-multi-lang-v1_0 clips
venv/bin/python -I bench_asr.py <repo> models clips results
venv/bin/python -I bench_llm.py --llama models/llama/llama-b12774 --model dl/<gguf> [--mmproj dl/<mmproj>] \
  --asr results/asr.json --clips clips --mode app|silero --label <name> --out results/<name>.json
```
