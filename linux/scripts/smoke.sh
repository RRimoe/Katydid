#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
ctl="$here/scripts/katydidctl"; [ -x "$ctl" ] || ctl="$here/bin/katydidctl"
export KATYDID_HOME="${KATYDID_HOME:-$(mktemp -d)}"
[ -f "$KATYDID_HOME/ling-api-key" ] || { printf 'sk-smoke-test-key' > "$KATYDID_HOME/ling-api-key"; chmod 600 "$KATYDID_HOME/ling-api-key"; }
printf '{"onboarded" : true}' > "$KATYDID_HOME/settings.json"
"$here/bin/katydid" --dev > "$KATYDID_HOME/app.out" 2>&1 &
app=$!
trap 'kill $app 2>/dev/null || true' EXIT
for _ in $(seq 1 50); do "$ctl" state >/dev/null 2>&1 && break; sleep 0.2; done
"$ctl" state | grep -q '"ok":true' || { echo "app didn't start"; cat "$KATYDID_HOME/app.out"; exit 1; }
"$ctl" show records >/dev/null
"$ctl" start >/dev/null
python3 - "$KATYDID_HOME/tone.wav" <<'PY'
import math, struct, sys, wave
w = wave.open(sys.argv[1], "wb"); w.setnchannels(1); w.setsampwidth(2); w.setframerate(16000)
w.writeframes(b"".join(struct.pack("<h", int(12000 * math.sin(2 * math.pi * 440 * i / 16000))) for i in range(32000))); w.close()
PY
sleep 1
(command -v pw-play >/dev/null && pw-play "$KATYDID_HOME/tone.wav") || paplay "$KATYDID_HOME/tone.wav"
sleep 1
state="$("$ctl" state)"
echo "$state"
"$ctl" windows
python3 -c 'import json,sys; s=json.loads(sys.argv[1]); assert s["listening"], "not listening"; assert s["peak"] > 0.05, "monitor heard nothing (peak %s)" % s["peak"]' "$state"
[ -z "${SMOKE_VOICES:-}" ] || python3 -c 'import json,sys; assert json.loads(sys.argv[1])["speakers"]["available"], "voiceprint library did not load"' "$state"
"$ctl" stop >/dev/null
"$ctl" quit >/dev/null || true
wait $app 2>/dev/null || true
echo "smoke: ok"
