#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
root=..
afconvert -f WAVE -d LEI16@16000 -c 1 "$root/Resources/sample/sample.m4a" app/src/main/assets/sample.wav
mkdir -p build
if [ "${RELEASE:-}" = 1 ]; then
  ks="${KATYDID_KEYSTORE:-$HOME/.katydid-android/release.jks}"
  if [ -f "$ks" ]; then
    export KATYDID_KEYSTORE="$ks"
    [ -n "${KATYDID_KEYSTORE_PASSWORD:-}" ] || KATYDID_KEYSTORE_PASSWORD=$(security find-generic-password -s katydid-android-release -w)
    export KATYDID_KEYSTORE_PASSWORD
    scripts/gradle.sh :app:assembleRelease
    out="build/Katydid-$(tr -d '[:space:]' < "$root/VERSION")-Android.apk"
    cp app/build/outputs/apk/release/app-release.apk "$out"
    scripts/check-release.sh "$out"
    echo "$out ($(du -h "$out" | cut -f1))"
  else
    echo "no release key ($ks): building unsigned; scripts/keystore.sh makes one" >&2
    scripts/gradle.sh :app:assembleRelease
    cp app/build/outputs/apk/release/app-release-unsigned.apk build/Katydid-unsigned.apk && echo "build/Katydid-unsigned.apk ($(du -h build/Katydid-unsigned.apk | cut -f1))"
  fi
else
  scripts/gradle.sh :app:assembleDebug
  cp app/build/outputs/apk/debug/app-debug.apk build/Katydid-dev.apk && echo "build/Katydid-dev.apk ($(du -h build/Katydid-dev.apk | cut -f1))"
fi
