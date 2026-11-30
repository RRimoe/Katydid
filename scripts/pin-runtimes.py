#!/usr/bin/env python3
import json
import os
import re
import sys
import urllib.request

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
MANIFEST = os.path.join(ROOT, "sidecar", "models-manifest.json")
SKIP = (".sha256", ".sha256sum", ".sig", ".asc")
USAGE = 'Pin every sidecar runtime to a release tag, an exact asset and its SHA-256.\n\n  python3 scripts/pin-runtimes.py            # resolve and write sidecar/models-manifest.json\n  python3 scripts/pin-runtimes.py --dry-run  # show what would be pinned\n  python3 scripts/pin-runtimes.py --check    # fail if any runtime target is not pinned\n\nA runtime whose "version" is "latest" is pinned to the current latest tag; one with a tag keeps it.\nThe asset is the target\'s "asset_name" if set, otherwise the first asset (sorted by name) that\ncontains every "asset_match" token (then "asset_fallback") and none of "asset_exclude".\nThe hash is the digest GitHub publishes for the asset, or the release\'s .sha256 / checksum file.\nSet GITHUB_TOKEN to avoid the API rate limit.\n'
HEX = re.compile(r"^[0-9a-fA-F]{64}$")


def get(url, accept="application/vnd.github+json"):
    req = urllib.request.Request(url, headers={"User-Agent": "katydid-pin", "Accept": accept})
    token = os.environ.get("GITHUB_TOKEN")
    if token and url.startswith("https://api.github.com/"):
        req.add_header("Authorization", f"Bearer {token}")
    with urllib.request.urlopen(req, timeout=30) as r:
        return r.read()


def release(repo, version):
    if not version or version == "latest":
        url = f"https://api.github.com/repos/{repo}/releases/latest"
    else:
        url = f"https://api.github.com/repos/{repo}/releases/tags/{version}"
    return json.loads(get(url))


def pick(assets, target):
    if target.get("asset_name"):
        return next((a for a in assets if a["name"] == target["asset_name"]), None)
    exclude = [t.lower() for t in target.get("asset_exclude", [])]
    names = sorted(assets, key=lambda a: a["name"])
    for tokens in (target.get("asset_match", []), target.get("asset_fallback", [])):
        if not tokens:
            continue
        for a in names:
            n = a["name"].lower()
            if n.endswith(SKIP) or any(t in n for t in exclude):
                continue
            if all(t.lower() in n for t in tokens):
                return a
    return None


def sha_of(assets, asset):
    digest = asset.get("digest") or ""
    if digest.startswith("sha256:") and HEX.match(digest[7:]):
        return digest[7:].lower()
    name = asset["name"]
    wanted = {f"{name.lower()}.sha256", f"{name.lower()}.sha256sum", "sha256sums", "sha256sums.txt", "checksums.txt"}
    for a in assets:
        if a["name"].lower() not in wanted:
            continue
        text = get(a["browser_download_url"], "application/octet-stream").decode("utf-8", "replace")
        lines = [ln.split() for ln in text.splitlines() if ln.strip()]
        for parts in lines:
            if HEX.match(parts[0]) and (len(parts) > 1 and parts[1].lstrip("*") == name or len(lines) == 1 and len(parts) == 1):
                return parts[0].lower()
    return None


def dump(value, indent=0):
    pad = "  " * indent
    if isinstance(value, dict):
        if not value:
            return "{}"
        items = [f'{pad}  {json.dumps(k, ensure_ascii=False)}: {dump(v, indent + 1)}' for k, v in value.items()]
        return "{\n" + ",\n".join(items) + "\n" + pad + "}"
    if isinstance(value, list):
        if all(not isinstance(v, (dict, list)) for v in value):
            return "[" + ", ".join(json.dumps(v, ensure_ascii=False) for v in value) + "]"
        items = [f"{pad}  {dump(v, indent + 1)}" for v in value]
        return "[\n" + ",\n".join(items) + "\n" + pad + "]"
    return json.dumps(value, ensure_ascii=False)


def unpinned(manifest):
    out = []
    for engine, rt in manifest["runtimes"].items():
        for key, t in rt["targets"].items():
            if t.get("url"):
                if not HEX.match(t.get("sha256", "")):
                    out.append(f"{engine} {key}: url without sha256")
                continue
            if rt.get("version", "latest") == "latest" or not t.get("asset_name") or not HEX.match(t.get("sha256", "")):
                out.append(f"{engine} {key}")
    return out


def main():
    args = sys.argv[1:]
    if "-h" in args or "--help" in args:
        print(USAGE)
        return 0
    with open(MANIFEST, encoding="utf-8") as f:
        manifest = json.load(f)
    if "--check" in args:
        missing = unpinned(manifest)
        for m in missing:
            print("not pinned:", m)
        return 1 if missing else 0
    failed = False
    for engine, rt in manifest["runtimes"].items():
        repo = rt.get("github_repo")
        if not repo:
            continue
        rel = release(repo, rt.get("version", "latest"))
        rt["version"] = rel["tag_name"]
        assets = rel.get("assets", [])
        for key, t in rt["targets"].items():
            if t.get("url"):
                continue
            a = pick(assets, t)
            if not a:
                print(f"{engine} {key}: no asset matches", file=sys.stderr)
                failed = True
                continue
            sha = sha_of(assets, a)
            if not sha:
                print(f"{engine} {key}: {a['name']} has no published SHA-256", file=sys.stderr)
                failed = True
                continue
            t["asset_name"] = a["name"]
            t["sha256"] = sha
            print(f"{engine:12} {key:22} {rel['tag_name']:14} {a['name']}  {sha[:12]}…")
    if "--dry-run" not in args:
        with open(MANIFEST, "w", encoding="utf-8") as f:
            f.write(dump(manifest) + "\n")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
