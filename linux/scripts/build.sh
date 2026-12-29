#!/bin/bash
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
root="$(dirname "$here")"
version="$(tr -d '[:space:]' < "$root/VERSION")"
out="$here/build/katydid-linux"
rm -rf "$out" && mkdir -p "$out/lproj"
rsync -a --exclude __pycache__ "$here/katydid" "$out/"
for lang in zh-Hans en ja ko it; do
  mkdir -p "$out/lproj/$lang.lproj"
  cp "$root/Resources/$lang.lproj/Localizable.strings" "$out/lproj/$lang.lproj/"
  [ -f "$root/Resources/$lang.lproj/Localizable.stringsdict" ] && cp "$root/Resources/$lang.lproj/Localizable.stringsdict" "$out/lproj/$lang.lproj/"
  [ -f "$here/strings/$lang.lproj/Linux.strings" ] && cp "$here/strings/$lang.lproj/Linux.strings" "$out/lproj/$lang.lproj/"
done
mkdir -p "$out/bin" && cp "$here/bin/katydid" "$out/bin/"
if [ -f "$here/native/out/katydid-sidecar" ]; then
  install -m 755 "$here/native/out/katydid-sidecar" "$out/bin/katydid-sidecar"
elif [ "$(uname)" = Linux ] && command -v cargo >/dev/null 2>&1 && [ -f "$root/sidecar/Cargo.toml" ]; then
  cargo build --release --manifest-path "$root/sidecar/Cargo.toml" && cp "$root/sidecar/target/release/katydid-sidecar" "$out/bin/katydid-sidecar" || true
fi
mkdir -p "$out/models" "$out/lib" && cp "$here/models/voiceprint.bin" "$out/models/"
if [ "$(uname)" = Linux ] && [ ! -f "$here/native/out/libkatydid-voice-$(uname -m).so" ] && command -v "${CC:-gcc}" >/dev/null; then
  "$here/native/build.sh"
fi
cp "$here"/native/out/libkatydid-voice-*.so "$out/lib/" 2>/dev/null || echo "note: no voiceprint library in this build (说话人识别 unavailable)" >&2
cp "$root/VERSION" "$out/"
sample="$root/Resources/sample/sample.m4a"
if command -v afconvert >/dev/null; then afconvert -f WAVE -d LEI16@16000 -c 1 "$sample" "$out/sample.wav"
elif command -v ffmpeg >/dev/null; then ffmpeg -loglevel error -y -i "$sample" -ac 1 -ar 16000 -c:a pcm_s16le "$out/sample.wav"
else echo "warning: no afconvert or ffmpeg, the build has no sample meeting" >&2; fi
cp "$here/packaging/com.rrimoe.katydid.desktop" "$here/packaging/install.sh" "$out/"
cp "$root/site/icon.svg" "$out/katydid.svg"
tar -C "$here/build" -czf "$here/build/katydid-linux-$version.tar.gz" katydid-linux
echo "build/katydid-linux-$version.tar.gz"
