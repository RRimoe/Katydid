#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
"$here/vmctl.sh" ssh 'Get-Process Katydid -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep 1; Remove-Item C:\katydid-test\Katydid-win-arm64, C:\katydid-test\Katydid-win-x64 -Recurse -Force -ErrorAction SilentlyContinue; exit 0'
for rid in win-arm64 win-x64; do "$here/vmctl.sh" put "$here/../build/Katydid-$rid" C:/katydid-test/; done
"$here/vmctl.sh" put "$here/guest.ps1" C:/katydid-test/
echo deployed
