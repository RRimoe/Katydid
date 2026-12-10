import json
import re
import sys
import threading
import time
from array import array
from pathlib import Path

import numpy as np
import psutil
import sherpa_onnx
import soundfile as sf

RATE = 16000


class PeakRss:
    def __init__(self, pid=None):
        self.proc = psutil.Process(pid)
        self.peak = 0
        self.stop = False
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        while not self.stop:
            try:
                self.peak = max(self.peak, self.proc.memory_info().rss)
            except psutil.Error:
                return
            time.sleep(0.05)


def app_segments(repo, x, pause=None, cap=None):
    sys.path.insert(0, str(repo / "linux"))
    from katydid.core.segmenter import Segmenter
    seg = Segmenter(pause=pause, max_length=cap)
    pcm = array("h", (np.clip(x, -1, 1) * 32767).astype(np.int16).tobytes())
    out = []
    pos = [0]
    seg.on_segment = lambda s: out.append((s.start, s.start + s.seconds, pos[0] / RATE, np.array(s.samples, np.float32) / 32768))
    step = RATE // 10
    for i in range(0, len(pcm), step):
        pos[0] = i + len(pcm[i:i + step])
        seg.feed(pcm[i:i + step])
    pos[0] = len(pcm)
    seg.flush()
    return out


def silero_segments(model, x, silence, cap):
    cfg = sherpa_onnx.VadModelConfig()
    cfg.silero_vad.model = str(model)
    cfg.silero_vad.min_silence_duration = silence
    cfg.silero_vad.min_speech_duration = 0.25
    cfg.silero_vad.max_speech_duration = cap
    cfg.silero_vad.threshold = 0.5
    cfg.sample_rate = RATE
    vad = sherpa_onnx.VoiceActivityDetector(cfg, buffer_size_in_seconds=60)
    win = cfg.silero_vad.window_size
    out = []
    pad = int(0.15 * RATE)
    for i in range(0, len(x), win):
        vad.accept_waveform(x[i:i + win])
        while not vad.empty():
            s = vad.front
            a, b = s.start, s.start + len(s.samples)
            out.append((a / RATE, b / RATE, min(len(x), i + win) / RATE, x[max(0, a - pad):b + pad].copy()))
            vad.pop()
    vad.flush()
    while not vad.empty():
        s = vad.front
        a, b = s.start, s.start + len(s.samples)
        out.append((a / RATE, b / RATE, len(x) / RATE, x[max(0, a - pad):b + pad].copy()))
        vad.pop()
    return [piece for seg in out for piece in hard_cap(seg, x, cap)]


def hard_cap(seg, x, cap):
    a, b, emitted, samples = seg
    if samples is None:
        samples = x[int(a * RATE):int(b * RATE) + int(0.15 * RATE)].copy()
    if b - a <= cap + 0.5:
        return [(a, b, emitted, samples)]
    frame = 480
    lo, hi = int((a + cap - 2.0) * RATE), int((a + cap) * RATE)
    levels = [np.sqrt(np.mean(x[i:i + frame] ** 2)) for i in range(lo, hi, frame)]
    cut = (lo + frame * int(np.argmin(levels))) / RATE
    pad = int(0.15 * RATE)
    head = (a, cut, a + cap, x[max(0, int(a * RATE) - pad):int(cut * RATE)].copy())
    return [head] + hard_cap((cut, b, emitted, None), x, cap)


def words(t):
    return re.sub(r"[^a-z0-9' ]", " ", t.lower().replace("-", " ")).split()


def wer(ref, hyp):
    r, h = words(ref), words(hyp)
    d = list(range(len(h) + 1))
    for i in range(1, len(r) + 1):
        prev, d[0] = d[0], i
        for j in range(1, len(h) + 1):
            cur = min(d[j] + 1, d[j - 1] + 1, prev + (r[i - 1] != h[j - 1]))
            prev, d[j] = d[j], cur
    return d[len(h)] / max(1, len(r))


MODES = {
    "app": ("app", 0.6, 8.0),
    "app_local": ("app", 0.4, 4.5),
    "app_36": ("app", 0.3, 6.0),
    "silero": ("silero", 0.3, 6.0),
}


def main():
    repo, models, clips, out = (Path(a) for a in sys.argv[1:5])
    out.mkdir(parents=True, exist_ok=True)
    mon = PeakRss()
    p = models / "parakeet" / "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"
    rec = sherpa_onnx.OfflineRecognizer.from_transducer(
        encoder=str(p / "encoder.int8.onnx"), decoder=str(p / "decoder.int8.onnx"), joiner=str(p / "joiner.int8.onnx"),
        tokens=str(p / "tokens.txt"), model_type="nemo_transducer", num_threads=4)
    loaded = psutil.Process().memory_info().rss
    refs = json.loads((clips / "references.json").read_text())
    result = json.loads((out / "asr.json").read_text()) if (out / "asr.json").exists() else {}
    for mode in sys.argv[5:] or MODES:
        for name, ref in refs.items():
            x, _ = sf.read(clips / f"{name}.wav", dtype="float32")
            kind, pause, cap = MODES[mode]
            segs = (app_segments(repo, x, pause, cap) if kind == "app"
                    else silero_segments(models / "silero_vad.onnx", x, pause, cap))
            rows = []
            for k, (a, b, emitted, samples) in enumerate(segs):
                t0 = time.perf_counter()
                s = rec.create_stream()
                s.accept_waveform(RATE, samples)
                rec.decode_stream(s)
                ms = (time.perf_counter() - t0) * 1000
                wav = out / "segments" / mode / f"{name}_{k:02d}.wav"
                wav.parent.mkdir(parents=True, exist_ok=True)
                sf.write(wav, samples, RATE, subtype="PCM_16")
                rows.append({"i": k, "start": round(a, 2), "end": round(b, 2), "audio_s": round(len(samples) / RATE, 2),
                             "cut_wait_ms": round((emitted - b) * 1000), "asr_ms": round(ms), "text": s.result.text.strip(),
                             "wav": str(wav)})
            hyp = " ".join(r["text"] for r in rows)
            result.setdefault(mode, {})[name] = {"wer": round(wer(ref["text"], hyp), 3), "segments": rows}
            print(mode, name, len(rows), "segs, WER", result[mode][name]["wer"],
                  "asr ms median", int(np.median([r["asr_ms"] for r in rows])))
    mon.stop = True
    result["rss_mb"] = {"after_load": round(loaded / 2**20), "peak": round(mon.peak / 2**20)}
    (out / "asr.json").write_text(json.dumps(result, indent=1, ensure_ascii=False))
    print(result["rss_mb"])


if __name__ == "__main__":
    main()
