from __future__ import annotations

import json
import os
import subprocess
import time
import urllib.error
import urllib.request

from .. import VERSION

DEFAULT_PORT = 18765


def base_url(port: int = DEFAULT_PORT) -> str:
    return f"http://127.0.0.1:{port or DEFAULT_PORT}/v1/"


def data_dir() -> str:
    env = os.environ.get("KATYDID_DATA_DIR")
    if env:
        return env
    base = os.environ.get("XDG_DATA_HOME") or os.path.join(os.path.expanduser("~"), ".local", "share")
    return os.path.join(base, "katydid", "sidecar")


def token_path() -> str:
    return os.path.join(data_dir(), "sidecar.token")


def read_token() -> str | None:
    try:
        with open(token_path(), encoding="utf-8") as f:
            t = f.read().strip()
    except OSError:
        return None
    return t or None


def auth_headers() -> dict:
    t = read_token()
    return {"Authorization": "Bearer " + t} if t else {}


def profile_models(profile: str | None) -> tuple[str, str]:
    if profile == "light":
        return ("parakeet-tdt-0.6b-v3", "gemma-4-e2b-q4_k_m")
    if profile == "high":
        return ("whisper-large-v3-turbo-q8_0", "qwen3.5-9b-q4_k_m")
    return ("whisper-large-v3-turbo-q5_0", "qwen3.5-4b-q4_k_m")


_DIRECT = urllib.request.build_opener(urllib.request.ProxyHandler({}))


class SidecarClient:
    def __init__(self, port: int = DEFAULT_PORT):
        self.port = port or DEFAULT_PORT
        self._proc: subprocess.Popen | None = None
        self._checked = False

    def _url(self, path: str) -> str:
        return f"http://127.0.0.1:{self.port}{path}"

    def ping(self, timeout: float = 1.5) -> bool:
        try:
            with _DIRECT.open(self._url("/v1/katydid/health"), timeout=timeout) as r:
                return r.status == 200
        except (OSError, urllib.error.URLError):
            return False

    def _get(self, path: str, timeout: float) -> dict | None:
        req = urllib.request.Request(self._url(path), headers=auth_headers())
        try:
            with _DIRECT.open(req, timeout=timeout) as r:
                return json.loads(r.read().decode("utf-8"))
        except (OSError, urllib.error.URLError, ValueError):
            return None

    def status(self, timeout: float = 3.0) -> dict | None:
        return self._get("/v1/katydid/status", timeout)

    def _post(self, path: str, payload: dict, timeout: float = 30.0) -> dict | None:
        data = json.dumps(payload).encode("utf-8")
        headers = {"Content-Type": "application/json", **auth_headers()}
        req = urllib.request.Request(self._url(path), data=data, headers=headers, method="POST")
        try:
            with _DIRECT.open(req, timeout=timeout) as r:
                return json.loads(r.read().decode("utf-8"))
        except (OSError, urllib.error.URLError, ValueError):
            return None

    def _replaced(self) -> bool:
        if self._checked:
            return False
        self._checked = True
        running = (self.status() or {}).get("version")
        if running in (None, VERSION):
            return False
        self.shutdown()
        for _ in range(50):
            if not self.ping():
                return True
            time.sleep(0.2)
        return False

    def ensure_running(self, binary: str | None = None) -> bool:
        if self.ping() and not (binary is None and self._replaced()):
            return True
        bin_path = binary or self.find_binary()
        if not bin_path or not os.path.isfile(bin_path):
            return False
        self._proc = subprocess.Popen(
            [bin_path, "--port", str(self.port)],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        for _ in range(20):
            time.sleep(0.15)
            if self.ping():
                return True
        return False

    def select_profile(self, profile: str) -> dict | None:
        return self._post("/v1/katydid/profile", {"profile": profile})

    def start_download(self, profile: str) -> dict | None:
        return self._post("/v1/katydid/download", {"profile": profile})

    def download_progress(self, timeout: float = 3.0) -> dict | None:
        return self._get("/v1/katydid/download/progress", timeout)

    def load_for_meeting(self, profile: str = "auto") -> dict | None:
        return self._post("/v1/katydid/load", {"profile": profile})

    def unload_after_meeting(self) -> dict | None:
        return self._post("/v1/katydid/unload", {})

    def dubs(self) -> dict | None:
        return self._get("/v1/katydid/dub", 10.0)

    def start_dub(self, source: str, target: str, quality: str, fmt: str, folder: str) -> str | None:
        return self._dub("", {"source": source, "target": target, "quality": quality, "format": fmt, "output_dir": folder})

    def dub_action(self, action: str, job_id: str) -> str | None:
        return self._dub("/" + action, {"id": job_id})

    def _dub(self, path: str, payload: dict) -> str | None:
        headers = {"Content-Type": "application/json", **auth_headers()}
        req = urllib.request.Request(self._url("/v1/katydid/dub" + path), data=json.dumps(payload).encode("utf-8"),
                                     headers=headers, method="POST")
        try:
            with _DIRECT.open(req, timeout=30.0):
                return None
        except urllib.error.HTTPError as e:
            try:
                error = json.loads(e.read().decode("utf-8")).get("error")
            except (ValueError, AttributeError, OSError):
                error = None
            if isinstance(error, dict):
                error = error.get("message")
            return error if isinstance(error, str) and error else "internal"
        except (OSError, ValueError):
            return "internal"

    def shutdown(self) -> None:
        self._post("/v1/katydid/shutdown", {}, timeout=2.0)
        if self._proc and self._proc.poll() is None:
            self._proc.terminate()

    @staticmethod
    def find_binary() -> str | None:
        here = os.path.dirname(os.path.abspath(__file__))
        candidates = [
            os.path.join(here, "..", "..", "bin", "katydid-sidecar"),
            os.path.join(here, "..", "..", "..", "sidecar", "target", "release", "katydid-sidecar"),
            os.path.join(here, "..", "..", "..", "sidecar", "target", "debug", "katydid-sidecar"),
            os.path.expanduser("~/.local/bin/katydid-sidecar"),
            "/usr/local/bin/katydid-sidecar",
        ]
        for c in candidates:
            p = os.path.normpath(c)
            if os.path.isfile(p) and os.access(p, os.X_OK):
                return p
        return None
