import json
import random
import sys
from pathlib import Path

import numpy as np
import sherpa_onnx
import soundfile as sf

RATE = 16000

CLIPS = {
    "k8s_incident": (3, 1.0, None, [
        ("So, quick update on the outage from Tuesday night.", 0.7),
        ("The root cause was a misconfigured readiness probe on the payments service,", 0.25),
        ("which meant Kubernetes kept routing traffic to pods that were still warming their cache.", 0.8),
        ("Latency at the ninety-ninth percentile went from about two hundred milliseconds to over four seconds.", 0.6),
        ("We rolled back at eleven forty, and the error budget for this quarter is now basically gone.", 0.9),
        ("Going forward, I'd like every service to have a startup probe, not just a liveness check,", 0.3),
        ("and we should add a canary stage to the deployment pipeline before Friday.", 1.0),
    ]),
    "ml_review": (16, 1.05, None, [
        ("Okay, let's look at the evaluation numbers for the new retrieval model.", 0.6),
        ("We fine-tuned the embedding model on about forty thousand labeled pairs,", 0.3),
        ("and recall at ten improved from sixty-two to seventy-one percent on the held-out set.", 0.8),
        ("The catch is that inference is roughly thirty percent slower, because we doubled the context window to eight thousand tokens.", 0.7),
        ("If we quantize to int8 we probably get most of that back, but I haven't measured the accuracy drop yet.", 0.5),
        ("My suggestion is we ship it behind a feature flag and run an A B test for two weeks.", 1.0),
    ]),
    "db_migration": (21, 0.95, None, [
        ("Right, about the Postgres migration.", 0.5),
        ("We're moving the orders table to a partitioned layout, one partition per month,", 0.25),
        ("because the vacuum jobs are taking almost six hours and blocking the nightly backups.", 0.7),
        ("The plan is to use logical replication, so the old cluster stays writable during the copy.", 0.6),
        ("Cutover needs a short write freeze, I'd estimate under five minutes,", 0.3),
        ("and we'll schedule it for Sunday at three in the morning, Central European Time.", 0.6),
        ("Does anyone have objections, or anything that depends on the old foreign keys?", 1.0),
    ]),
    "security_noisy": (26, 1.0, 18.0, [
        ("One more thing before we wrap up: the security audit.", 0.6),
        ("They found that two internal APIs still accept tokens signed with the old RSA key,", 0.3),
        ("and one of the S3 buckets for log archives was readable by any authenticated AWS account.", 0.8),
        ("The bucket is fixed already, but rotating the signing key touches the mobile apps,", 0.25),
        ("so we need a release of iOS and Android with the new public key pinned before we revoke the old one.", 0.7),
        ("Let's target the end of the month, and I'll open a ticket for each team today.", 1.0),
    ]),
}


def tts():
    d = Path(sys.argv[1])
    cfg = sherpa_onnx.OfflineTtsConfig(
        model=sherpa_onnx.OfflineTtsModelConfig(
            kokoro=sherpa_onnx.OfflineTtsKokoroModelConfig(
                model=str(d / "model.onnx"), voices=str(d / "voices.bin"), tokens=str(d / "tokens.txt"),
                data_dir=str(d / "espeak-ng-data"), dict_dir=str(d / "dict"),
                lexicon=f"{d / 'lexicon-us-en.txt'},{d / 'lexicon-zh.txt'}", lang="en-us"),
            num_threads=4),
    )
    return sherpa_onnx.OfflineTts(cfg)


def to16k(samples, rate):
    if rate == RATE:
        return samples
    n = int(len(samples) * RATE / rate)
    return np.interp(np.linspace(0, len(samples) - 1, n), np.arange(len(samples)), samples).astype(np.float32)


def main():
    out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    engine = tts()
    rng = random.Random(7)
    refs = {}
    for name, (sid, speed, snr, parts) in CLIPS.items():
        audio = [np.zeros(int(0.4 * RATE), np.float32)]
        for text, pause in parts:
            g = engine.generate(text, sid=sid, speed=speed)
            audio.append(to16k(np.array(g.samples, np.float32), g.sample_rate))
            audio.append(np.zeros(int((pause + rng.uniform(-0.05, 0.05)) * RATE), np.float32))
        x = np.concatenate(audio)
        x = 0.5 * x / max(1e-6, np.abs(x).max())
        if snr is not None:
            noise = np.random.default_rng(3).standard_normal(len(x)).astype(np.float32)
            noise = np.convolve(noise, np.ones(8) / 8, mode="same")
            p = np.mean(x[np.abs(x) > 0.02] ** 2)
            x = x + noise * np.sqrt(p / (10 ** (snr / 10)) / np.mean(noise ** 2))
        sf.write(out / f"{name}.wav", x, RATE, subtype="PCM_16")
        refs[name] = {"text": " ".join(t for t, _ in parts), "seconds": round(len(x) / RATE, 1),
                      "voice_sid": sid, "snr_db": snr}
        print(name, refs[name]["seconds"], "s")
    (out / "references.json").write_text(json.dumps(refs, indent=1))


if __name__ == "__main__":
    main()
