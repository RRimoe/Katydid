#!/bin/bash
set -euo pipefail
ks="${KATYDID_KEYSTORE:-$HOME/.katydid-android/release.jks}"
keytool="$HOME/.katydid-android/jdk/Contents/Home/bin/keytool"
if [ -e "$ks" ]; then
  echo "$ks already exists: never replace it (installed copies could no longer update)" >&2
else
  pw=$(openssl rand -hex 24)
  mkdir -p "$(dirname "$ks")"
  "$keytool" -genkeypair -keystore "$ks" -storetype PKCS12 -alias katydid -keyalg RSA -keysize 4096 \
    -validity 10950 -dname "CN=Katydid, O=rrimoe" -storepass "$pw" -keypass "$pw" >/dev/null
  chmod 600 "$ks"
  security add-generic-password -a "$USER" -s katydid-android-release -w "$pw" -U
  echo "made $ks; the password is in the Keychain (security find-generic-password -s katydid-android-release -w)"
fi
pw=$(security find-generic-password -s katydid-android-release -w)
"$keytool" -list -v -keystore "$ks" -storepass "$pw" -alias katydid | grep -E "Owner|SHA256:"
if [ "${1:-}" = --github ]; then
  base64 -i "$ks" | gh secret set ANDROID_KEYSTORE_BASE64
  printf %s "$pw" | gh secret set ANDROID_KEYSTORE_PASSWORD
  echo "set ANDROID_KEYSTORE_BASE64 and ANDROID_KEYSTORE_PASSWORD"
fi
echo "back up $ks and its password somewhere safe (a password manager): losing either means a new app id"
