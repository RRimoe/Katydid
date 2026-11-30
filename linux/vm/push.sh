#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
VM="${VM:-$HOME/VMs/katydid-ubuntu}"
o=(-q -i "$VM/vm_key" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ControlMaster=auto -o ControlPath="$VM/ssh.sock" -o ControlPersist=600)
ssh "${o[@]}" -p 2223 katydid@127.0.0.1 'pkill -f "python3 -m katydid[.]app" || true; rm -rf ~/katydid-linux'
scp "${o[@]}" -P 2223 -r "$here/build/katydid-linux" katydid@127.0.0.1:
scp "${o[@]}" -P 2223 "$here/scripts/katydidctl" "$here/scripts/smoke.sh" "$here/vm/focus_probe.py" "$here/vm/fullscreen_probe.py" "$here/vm/set_scale.py" "$here/vm/long_session.py" "$here/vm/click.py" "$here/vm/focus_test.sh" katydid@127.0.0.1:katydid-linux/bin/
scp "${o[@]}" -P 2223 -q "$here/native/voiceprint.c" "$here/native/build.sh" katydid@127.0.0.1:katydid-linux/lib/
ssh "${o[@]}" -p 2223 katydid@127.0.0.1 'cd ~/katydid-linux/lib && command -v gcc >/dev/null && bash build.sh . && rm -f voiceprint.c build.sh || echo "no gcc in the VM: sudo apt install build-essential"'
echo "pushed to ~/katydid-linux"
