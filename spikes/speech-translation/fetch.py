import json
import subprocess
import sys
import urllib.request
from pathlib import Path

GITHUB = "https://github.com/k2-fsa/sherpa-onnx/releases/download"

FILES = {
    "parakeet.tar.bz2": GITHUB + "/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2",
    "silero_vad.onnx": GITHUB + "/asr-models/silero_vad.onnx",
    "kokoro.tar.bz2": GITHUB + "/tts-models/kokoro-multi-lang-v1_0.tar.bz2",
    "llama.tgz": "https://github.com/ggml-org/llama.cpp/releases/download/b12774/llama-b12774-bin-ubuntu-x64.tar.gz",
}

HF = {
    "gemma-4-e2b": ("unsloth/gemma-4-E2B-it-GGUF", "Q4_K_M.gguf"),
    "gemma-4-e2b-mmproj": ("ggml-org/gemma-4-E2B-it-GGUF", "mmproj"),
    "gemma-3-1b": ("ggml-org/gemma-3-1b-it-GGUF", "Q4_K_M.gguf"),
    "qwen2.5-1.5b": ("Qwen/Qwen2.5-1.5B-Instruct-GGUF", "q4_k_m.gguf"),
    "ministral-3-3b": ("bartowski/mistralai_Ministral-3-3B-Instruct-2512-GGUF", "Q4_K_M.gguf"),
    "qwen2.5-omni-3b": ("ggml-org/Qwen2.5-Omni-3B-GGUF", "Q4_K_M.gguf"),
    "qwen2.5-omni-3b-mmproj": ("ggml-org/Qwen2.5-Omni-3B-GGUF", "mmproj"),
}


def hf_file(repo, pattern):
    with urllib.request.urlopen(f"https://huggingface.co/api/models/{repo}", timeout=30) as r:
        names = [s["rfilename"] for s in json.load(r)["siblings"]]
    hits = sorted(n for n in names if pattern.lower() in n.lower() and n.endswith(".gguf") and "/" not in n)
    if pattern == "mmproj":
        hits = sorted(hits, key=lambda n: ("f16" not in n.lower(), n))
    if not hits:
        raise SystemExit(f"{repo}: no file matching {pattern} in {names}")
    return hits[0]


def get(url, dest):
    if dest.exists():
        return
    subprocess.run(["curl", "-fsSL", "--retry", "4", "-o", str(dest) + ".part", url], check=True)
    Path(str(dest) + ".part").rename(dest)


def main():
    dl = Path(sys.argv[1])
    dl.mkdir(parents=True, exist_ok=True)
    wanted = sys.argv[2:] or list(HF)
    for key in wanted:
        repo, pattern = HF[key]
        name = hf_file(repo, pattern)
        dest = dl / f"{key}__{name}"
        print(key, "<-", repo, name, flush=True)
        get(f"https://huggingface.co/{repo}/resolve/main/{name}", dest)


if __name__ == "__main__":
    main()
