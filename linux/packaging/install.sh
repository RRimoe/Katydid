#!/bin/sh
set -e
src="$(cd "$(dirname "$0")" && pwd)"
lib="$HOME/.local/lib/katydid"; bin="$HOME/.local/bin"; share="$HOME/.local/share"
if [ "$1" = "--remove" ]; then
  rm -rf "$lib" "$bin/katydid" "$share/applications/com.rrimoe.katydid.desktop" "$share/icons/hicolor/scalable/apps/katydid.svg" \
         "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/com.rrimoe.katydid.desktop"
  python3 - <<'PY' 2>/dev/null || true
from gi.repository import Gio
schema = "org.gnome.settings-daemon.plugins.media-keys"
if Gio.SettingsSchemaSource.get_default().lookup(schema, True):
    keys = Gio.Settings.new(schema)
    ours = {"/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/%s/" % n for n in ("katydid", "katydid-speak")}
    keys.set_strv("custom-keybindings", [p for p in keys.get_strv("custom-keybindings") if p not in ours])
    Gio.Settings.sync()
PY
  echo "Katydid removed."; exit 0
fi
missing=""
python3 -c 'import gi; gi.require_version("Gtk", "3.0"); from gi.repository import Gtk' 2>/dev/null || missing="$missing python3-gi gir1.2-gtk-3.0"
python3 -c 'import ctypes.util, sys; sys.exit(0 if ctypes.util.find_library("pulse-simple") else 1)' || missing="$missing libpulse0"
if [ -n "$missing" ]; then echo "Katydid needs:$missing  (sudo apt install$missing)"; exit 1; fi
[ "$1" = "--check" ] && exit 0
old=cicada
rm -rf "$HOME/.local/lib/$old" "$bin/$old" "$share/applications/com.wquguru.$old.desktop" "$share/icons/hicolor/scalable/apps/$old.svg"
rm -rf "$lib" && mkdir -p "$lib" "$bin" "$share/applications" "$share/icons/hicolor/scalable/apps"
cp -R "$src/katydid" "$src/lproj" "$src/bin" "$lib/"
[ -f "$src/sample.wav" ] && cp "$src/sample.wav" "$lib/"
for d in models lib; do [ -d "$src/$d" ] && cp -R "$src/$d" "$lib/"; done
cp "$src/katydid.svg" "$lib/"
cp "$src/VERSION" "$lib/"
ln -sf "$lib/bin/katydid" "$bin/katydid"
sed "s|@BIN@|$lib/bin/katydid|" "$src/com.rrimoe.katydid.desktop" > "$share/applications/com.rrimoe.katydid.desktop"
cp "$src/katydid.svg" "$share/icons/hicolor/scalable/apps/katydid.svg"
gtk-update-icon-cache -q "$share/icons/hicolor" 2>/dev/null || true
echo "Katydid installed: open it from the app grid (Katydid / Katydid)."
