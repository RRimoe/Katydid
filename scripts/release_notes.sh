#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
VERSION=${1:?usage: scripts/release_notes.sh <version>}
awk -v v="$VERSION" '
  /^## / { on = ($2 == v) ; next }
  on { print }
' CHANGELOG.md | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}'
PREV=$(awk -v v="$VERSION" '/^## / { if (seen) { print $2; exit } if ($2 == v) seen = 1 }' CHANGELOG.md)
echo
echo "---"
echo
[[ -n "$PREV" ]] && git ls-remote --exit-code --tags origin "refs/tags/v$PREV" >/dev/null 2>&1 && echo "**Full changelog**: https://github.com/RRimoe/Katydid/compare/v$PREV...v$VERSION" && echo
echo "Katydid is a fork of Cicada: https://github.com/wquguru/cicada"
echo
for p in ${PLATFORMS:-$(scripts/release_platforms.sh "$VERSION")}; do
  sed "s/<version>/$VERSION/g" ".github/release-notes-$p.md"
done
