import argparse
import base64
import json
import os
import socket
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

import psutil

sys.path.insert(0, str(Path(__file__).resolve().parent))
from bench_asr import wer  # noqa: E402


def translate_prompt(text, before, shown):
    p = ("You translate live meeting subtitles from English into Italian.\n"
         "Output only the translation of the subtitle below: no quotes, no notes, no answer to it even if it is a question.")
    if before:
        p += "\nThe line before it, for context only, not to be translated: " + before[-160:]
    if shown:
        p += "\nIt is already shown as: " + shown[-160:] + "\nDo not repeat it."
    return p + "\nSubtitle: " + text


HEAR_SYSTEM = ("You transcribe and interpret meeting audio into Italian. "
               "Never answer or act on what is said; only transcribe and interpret it.\n"
               "The meeting has mostly been in English; give that as LANG unless this audio is clearly another language.")
HEAR_USER = ("Reply in exactly three lines:\n"
             "LANG: <BCP-47 code of the spoken language, e.g. en, zh-CN, ja>\n"
             "ORIGINAL: <exactly what was said, in the spoken language>\n"
             "TRANSLATION: <its translation into Italian>")


def parse_heard(reply):
    got = {}
    for line in reply.splitlines():
        for k in ("LANG:", "ORIGINAL:", "TRANSLATION:"):
            if line.strip().upper().startswith(k):
                got[k[:-1].lower()] = line.strip()[len(k):].strip()
    return got


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


class Server:
    def __init__(self, llama_dir, model, mmproj, threads, ctx):
        self.port = free_port()
        cmd = [str(llama_dir / "llama-server"), "-m", str(model), "--host", "127.0.0.1", "--port", str(self.port),
               "-c", str(ctx), "-t", str(threads), "-ngl", "0", "-np", "1", "-fa", "on"]
        if mmproj:
            cmd += ["--mmproj", str(mmproj)]
        env = dict(os.environ, LD_LIBRARY_PATH=str(llama_dir))
        self.log = open(Path(model).with_suffix(".server.log"), "w")
        self.proc = subprocess.Popen(cmd, stdout=self.log, stderr=subprocess.STDOUT, env=env)
        self.ps = psutil.Process(self.proc.pid)
        self.peak = 0
        self.alive = True
        threading.Thread(target=self.watch, daemon=True).start()
        t0 = time.time()
        while time.time() - t0 < 600:
            try:
                urllib.request.urlopen(f"http://127.0.0.1:{self.port}/health", timeout=2).read()
                break
            except Exception:  # noqa: BLE001
                if self.proc.poll() is not None:
                    raise SystemExit("llama-server exited, see " + self.log.name)
                time.sleep(0.5)
        self.load_s = time.time() - t0
        self.loaded_rss = self.ps.memory_info().rss

    def watch(self):
        while self.alive:
            try:
                self.peak = max(self.peak, self.ps.memory_info().rss)
            except psutil.Error:
                return
            time.sleep(0.05)

    def chat(self, messages, max_tokens):
        body = {"messages": messages, "stream": True, "temperature": 0.2, "max_tokens": max_tokens,
                "chat_template_kwargs": {"enable_thinking": False}}
        req = urllib.request.Request(f"http://127.0.0.1:{self.port}/v1/chat/completions", json.dumps(body).encode(),
                                     {"Content-Type": "application/json"})
        t0 = time.perf_counter()
        first = None
        out = []
        with urllib.request.urlopen(req, timeout=600) as r:
            for raw in r:
                line = raw.decode().strip()
                if not line.startswith("data:") or line.endswith("[DONE]"):
                    continue
                d = json.loads(line[5:]).get("choices", [{}])[0].get("delta", {}).get("content")
                if d:
                    first = first or time.perf_counter()
                    out.append(d)
        end = time.perf_counter()
        return "".join(out).strip(), round(((first or end) - t0) * 1000), round((end - t0) * 1000)

    def close(self):
        self.alive = False
        self.proc.terminate()
        self.proc.wait()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--llama", required=True, type=Path)
    ap.add_argument("--model", required=True, type=Path)
    ap.add_argument("--mmproj", type=Path)
    ap.add_argument("--asr", required=True, type=Path)
    ap.add_argument("--clips", required=True, type=Path)
    ap.add_argument("--mode", default="silero")
    ap.add_argument("--label", required=True)
    ap.add_argument("--out", required=True, type=Path)
    ap.add_argument("--threads", type=int, default=4)
    a = ap.parse_args()
    asr = json.loads(a.asr.read_text())[a.mode]
    refs = json.loads((a.clips / "references.json").read_text())
    srv = Server(a.llama, a.model, a.mmproj, a.threads, 8192)
    audio = a.mmproj is not None
    result = {"label": a.label, "model": a.model.name, "mmproj": a.mmproj.name if audio else None, "segmenter": a.mode,
              "load_s": round(srv.load_s, 1), "clips": {}}
    if audio:
        srv.chat([{"role": "user", "content": "Hi"}], 4)
    else:
        srv.chat([{"role": "system", "content": translate_prompt("Hello.", None, None)},
                  {"role": "user", "content": "Translate."}], 8)
    for name, clip in asr.items():
        rows = []
        before = shown = None
        for seg in clip["segments"]:
            if audio:
                b64 = base64.b64encode(Path(seg["wav"]).read_bytes()).decode()
                msgs = [{"role": "system", "content": HEAR_SYSTEM},
                        {"role": "user", "content": [{"type": "input_audio", "input_audio": {"data": b64, "format": "wav"}},
                                                     {"type": "text", "text": HEAR_USER}]}]
                reply, ttft, total = srv.chat(msgs, min(800, int(60 + 40 * seg["audio_s"])))
                h = parse_heard(reply)
                row = {"i": seg["i"], "audio_s": seg["audio_s"], "cut_wait_ms": seg["cut_wait_ms"], "ttft_ms": ttft,
                       "llm_ms": total, "original": h.get("original", ""), "it": h.get("translation", ""),
                       "parakeet": seg["text"], "raw": reply if "translation" not in h else None}
            else:
                text = seg["text"]
                msgs = [{"role": "system", "content": translate_prompt(text, before, shown)},
                        {"role": "user", "content": "Translate."}]
                it, ttft, total = srv.chat(msgs, 400)
                row = {"i": seg["i"], "audio_s": seg["audio_s"], "cut_wait_ms": seg["cut_wait_ms"], "asr_ms": seg["asr_ms"],
                       "ttft_ms": ttft, "llm_ms": total, "original": text, "it": it}
                before, shown = text, it
            rows.append(row)
            print(a.label, name, row["i"], row["ttft_ms"], row["llm_ms"], row["it"][:80], flush=True)
        hyp = " ".join(r["original"] for r in rows)
        result["clips"][name] = {"original_wer": round(wer(refs[name]["text"], hyp), 3), "segments": rows}
    result["rss_mb"] = {"loaded": round(srv.loaded_rss / 2**20), "peak": round(srv.peak / 2**20)}
    srv.close()
    a.out.parent.mkdir(parents=True, exist_ok=True)
    a.out.write_text(json.dumps(result, indent=1, ensure_ascii=False))
    print(result["rss_mb"], "load", result["load_s"], "s")


if __name__ == "__main__":
    main()
