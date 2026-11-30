#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
VM="${VM:-$HOME/VMs/katydid-win11}"
cd "$VM"
share=/opt/homebrew/share/qemu

install=()
virtio=()
[ -f virtio-win.iso ] && virtio=(-drive file=virtio-win.iso,media=cdrom,if=none,id=cd2,readonly=on -device usb-storage,drive=cd2)
if [ ! -f disk.qcow2 ]; then
  qemu-img create -f qcow2 disk.qcow2 64G >/dev/null
  cp "$share/edk2-arm-vars.fd" vars.fd
  rm -rf seed && mkdir seed
  cp "$here/autounattend.xml" "$here/firstlogon.ps1" seed/
  cp vm_key.pub seed/authorized_keys
  [ -f OpenSSH-ARM64.zip ] && cp OpenSSH-ARM64.zip seed/
  rm -f seed.iso && hdiutil makehybrid -quiet -iso -joliet -o seed.iso seed
  install=(-drive file=win11.iso,media=cdrom,if=none,id=cd0,readonly=on -device usb-storage,drive=cd0,bootindex=0
           -drive file=seed.iso,media=cdrom,if=none,id=cd1,readonly=on -device usb-storage,drive=cd1)
fi

qemu-system-aarch64 \
  -name katydid-win11 -machine virt,highmem=on -accel hvf -cpu host -smp 4 -m 8G -device qemu-xhci \
  -drive if=pflash,format=raw,readonly=on,file="$share/edk2-aarch64-code.fd" \
  -drive if=pflash,format=raw,file=vars.fd \
  -device nvme,drive=hd,serial=katydid,bootindex=1 -drive file=disk.qcow2,if=none,id=hd,discard=unmap \
  ${install[@]+"${install[@]}"} \
  ${virtio[@]+"${virtio[@]}"} \
  -device virtio-gpu-pci -device usb-kbd -device usb-tablet \
  -audiodev none,id=snd -device usb-audio,audiodev=snd \
  -nic user,model=virtio-net-pci,hostfwd=tcp:127.0.0.1:2222-:22 \
  -vnc 127.0.0.1:1 -monitor unix:"$VM/monitor.sock",server,nowait -daemonize -pidfile "$VM/qemu.pid" </dev/null >/dev/null 2>"$VM/qemu.log" || { cat "$VM/qemu.log" >&2; exit 1; }
