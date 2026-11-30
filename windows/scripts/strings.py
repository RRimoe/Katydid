#!/usr/bin/env python3
import re, sys, pathlib
sys.stdout.reconfigure(encoding="utf-8")
win = pathlib.Path(__file__).resolve().parent.parent
root = win.parent
keys = []
for f in sorted((win / "src").rglob("*.cs")):
    for k in re.findall(r'\bLF?\("((?:[^"\\]|\\.)*)"', f.read_text(encoding="utf-8")):
        if k not in keys: keys.append(k)
def table(path):
    if not path.exists(): return {}
    return dict(re.findall(r'^"((?:[^"\\]|\\.)*)"\s*=\s*"((?:[^"\\]|\\.)*)";', path.read_text(encoding="utf-8"), re.M))
missing_any = False
for lang in ["en", "ja", "ko", "it"]:
    have = table(root / f"Resources/{lang}.lproj/Localizable.strings") | table(win / f"src/Katydid/Strings/{lang}.lproj/Windows.strings")
    missing = [k for k in keys if k not in have]
    if missing:
        missing_any = True
        print(f"{lang}: {len(missing)} missing")
        for k in missing: print(f"  {k}")
        if "--write" in sys.argv:
            out = win / f"src/Katydid/Strings/{lang}.lproj/Windows.strings"
            out.parent.mkdir(parents=True, exist_ok=True)
            with out.open("a", encoding="utf-8") as f:
                for k in missing: f.write(f'"{k}" = "{k}"; /* TODO */\n')
sys.exit(1 if missing_any else 0)
