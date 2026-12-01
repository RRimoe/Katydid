from __future__ import annotations

import io
import os
import random
import socket
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
import wave

from . import aicheck, jsonfmt, proxy, sidecar, strings
from .jsonfmt import arr, obj, string
from .providers import LING, AIConfig, catalog, is_local, is_nearby, thought
from .support import Log, Paths


class AIKey:
    def __init__(self, path: str | None = None, service=None):
        self._path = path
        self.service = service or (lambda: "ling")
        self._cache: dict = {}
        self._lock = threading.Lock()

    @property
    def path(self) -> str:
        return self._path or Paths.key_file(self.service())

    def read(self) -> str | None:
        path = self.path
        with self._lock:
            if path in self._cache:
                return self._cache[path]
            value = None
            try:
                if os.path.isfile(path):
                    with open(path, encoding="utf-8") as f:
                        value = f.read().strip() or None
            except OSError as e:
                Log.d("ai key: read failed %s" % type(e).__name__)
            self._cache[path] = value
            return value

    def save(self, key: str) -> bool:
        k = key.strip()
        path = self.path
        with self._lock:
            try:
                os.makedirs(os.path.dirname(path), mode=0o700, exist_ok=True)
                fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
                with os.fdopen(fd, "w", encoding="utf-8") as f:
                    f.write(k)
                os.chmod(path, 0o600)
                self._cache[path] = k
                return True
            except OSError as e:
                Log.d("ai key: save failed %s" % type(e).__name__)
                return False

    def remove(self) -> None:
        path = self.path
        with self._lock:
            try:
                os.remove(path)
            except OSError:
                pass
            self._cache[path] = None

    def reload(self) -> None:
        with self._lock:
            self._cache.clear()

    @staticmethod
    def masked(key: str) -> str:
        return "sk-…" if len(key) <= 8 else key[:3] + "•" * 12 + key[-4:]


SPEAK, TRANSLATE, NOTES = 0, 1, 2
PRIORITY_NAMES = {SPEAK: "speak", TRANSLATE: "translate", NOTES: "notes"}

NONE, UNCHECKED, CHECKING, OK, INVALID, UNREACHABLE = "none", "unchecked", "checking", "ok", "invalid", "unreachable"


class LingError(Exception):
    NO_KEY, INVALID_KEY, RATE_LIMITED, HIJACKED, TIMEOUT, HTTP, NETWORK, PARSE = (
        "NoKey", "InvalidKey", "RateLimited", "Hijacked", "Timeout", "Http", "Network", "Parse")

    def __init__(self, kind: str, status: int = 0, retry_after: float | None = None):
        super().__init__("http%d" % status if kind == self.HTTP else kind)
        self.kind = kind
        self.status = status
        self.retry_after = retry_after


class Response:
    def __init__(self, status: int, body: str, retry_after: str | None = None):
        self.status = status
        self.body = body
        self.retry_after = retry_after


def retry_after_seconds(value: str | None, now: float | None = None) -> float | None:
    if not value:
        return None
    try:
        return max(0.0, float(value.strip()))
    except ValueError:
        pass
    try:
        import email.utils
        when = email.utils.parsedate_to_datetime(value.strip())
    except (TypeError, ValueError, IndexError):
        return None
    if when is None:
        return None
    return max(0.0, when.timestamp() - (time.time() if now is None else now))


class Clock:
    @staticmethod
    def now() -> float:
        return time.monotonic()

    @staticmethod
    def wait(condition: threading.Condition, seconds: float | None) -> None:
        condition.wait(seconds)


class StreamResponse:
    def __init__(self, status: int, lines, content_type: str = "text/event-stream", chunks=None):
        self.status = status
        self.lines = lines
        self.content_type = content_type
        self.chunks = chunks


class UrlTransport:
    @staticmethod
    def send(url: str, method: str, body: str | bytes | None, headers: dict, timeout: float) -> Response:
        data = body if isinstance(body, (bytes, bytearray)) else (body.encode() if body is not None else None)
        req = urllib.request.Request(url, data=data, method=method, headers=headers)
        try:
            with proxy.urlopen(req, timeout=timeout) as r:
                return Response(r.status, r.read().decode("utf-8", "replace"))
        except urllib.error.HTTPError as e:
            return Response(e.code, e.read().decode("utf-8", "replace") if e.fp else "",
                            e.headers.get("Retry-After") if e.headers else None)
        except socket.timeout as e:
            raise TimeoutError() from e
        except urllib.error.URLError as e:
            if isinstance(e.reason, socket.timeout):
                raise TimeoutError() from e
            raise OSError(str(e.reason)) from e

    @staticmethod
    def stream(url: str, body: str, headers: dict, timeout: float) -> StreamResponse:
        req = urllib.request.Request(url, data=body.encode(), method="POST", headers=headers)
        try:
            r = proxy.urlopen(req, timeout=timeout)
        except urllib.error.HTTPError as e:
            return StreamResponse(e.code, iter(()))
        except socket.timeout as e:
            raise TimeoutError() from e
        except urllib.error.URLError as e:
            raise OSError(str(e.reason)) from e

        def lines():
            with r:
                for raw in r:
                    yield raw.decode("utf-8", "replace").rstrip("\r\n")

        def chunks():
            with r:
                while True:
                    b = r.read(4800)
                    if not b:
                        return
                    yield b
        return StreamResponse(r.status, lines(), r.headers.get("Content-Type") or "", chunks())


BASE = LING.base
TTS_MODEL = LING.voice_models[0].id
TTS_RATE = 24000
AUDIO_MODEL = LING.hear_models[0].id
HIJACK_PREFIXES = ("根据现有检索证据", "暂未找到足够可靠的信息", "根据检索", "作为一个人工智能语言模型")


CHECK_SENTENCE = ("Translate the text into Simplified Chinese. Reply with the translation only.\n\n"
                  "We will ship the new version on Friday after the design review.")


def silence_wav(seconds: float = 0.5) -> bytes:
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(16000)
        w.writeframes(b"\x00\x00" * int(16000 * seconds))
    return buf.getvalue()


NOTES_KEY = "custom-notes"


class _Gate:
    def __init__(self):
        self.waiting: list = []
        self.last_start = -1e9
        self.paused_until = 0.0


def _ling_config() -> AIConfig:
    return AIConfig(LING, LING.base, LING.text_models[0].id, LING.hear_models[0].id, LING.voice_models[0].id, LING.base)


class LingClient:
    spacing: float | None = None

    def __init__(self, key: AIKey, transport=UrlTransport, config=None, clock=None, notes_key: AIKey | None = None):
        self.key = key
        self.notes_key_file = notes_key or AIKey(service=lambda: NOTES_KEY)
        self.transport = transport
        self.clock = clock or Clock()
        self.config = config or _ling_config
        self.key_state = NONE if self.current_key() is None else UNCHECKED
        self.check_result = aicheck.AICheck()
        self.seconds: float | None = None
        self.last_voice: tuple | None = None
        self.proxy_hint = proxy.hint
        self.simulate: str | None = None
        self.text_catalog: list = []
        self.hear_catalog: list = []
        self.notes_catalog: list = []
        self._listed: tuple = (None, None)
        self.rate_limited_at = None
        self._listeners = []
        self._gate = threading.Condition()
        self._gates: dict = {}
        self._seq = 0
        self._check_lock = threading.Lock()
        self._check_seq = 0
        self._checking = 0
        self._plain_bases: set = set()

    def on_change(self, listener) -> None:
        self._listeners.append(listener)

    def _changed(self) -> None:
        for l in list(self._listeners):
            l()

    @property
    def provider(self):
        return self.config().provider

    def current_key(self) -> str | None:
        c = self.config()
        k = self.key.read()
        if k is None and c.provider.id in ("custom", "katydid-local") and c.base and is_nearby(c.base):
            return ""
        return k

    @property
    def has_key(self) -> bool:
        return self.current_key() is not None

    def notes_key(self) -> str | None:
        if self.config().notes_own_service:
            own = self.notes_key_file.read()
            if own is not None:
                return own
        return self.current_key()

    @property
    def notes_has_own_key(self) -> bool:
        return self.config().notes_own_service and self.notes_key_file.read() is not None

    @property
    def usable(self) -> bool:
        return self.has_key and self.key_state != INVALID

    @property
    def transcribes(self) -> bool:
        return self.usable and self.config().transcribes

    @property
    def speaks(self) -> bool:
        return self.usable and self.config().has_voices

    @property
    def hears(self) -> bool | None:
        st = self.check_result["hear"]
        if st.kind == aicheck.FAIL and st.reason == aicheck.DEAF:
            return False
        if st.kind in (aicheck.OK, aicheck.BUSY_STATE) or self.config().is_ling:
            return True
        return None

    @property
    def can_hear(self) -> bool:
        return self.usable and self.hears is not False and bool(self.config().hear_model)

    @property
    def service_name(self) -> str:
        p = self.provider
        return p.name if p.id != "custom" else strings.L("这个服务")

    @property
    def service_label(self) -> str:
        host = self.service_host
        return host if self.provider.id == "custom" and host else self.service_name

    @property
    def service_host(self) -> str:
        c = self.config()
        return urllib.parse.urlsplit(c.base or c.provider.base or "").hostname or ""

    @property
    def hear_host(self) -> str:
        c = self.config()
        return urllib.parse.urlsplit(c.hear_url or "").hostname or self.service_host

    def message(self) -> str | None:
        c = self.config()
        f = self.check_result.failure
        host = self.hear_host if f is not None and f[0] == "hear" else self.service_host
        return self.check_result.message(self.service_label, host, c.text_model, c.hear_model)

    def _classify(self, e: LingError, at: str, audio: bool = False):
        cl = aicheck.classify(e, at, audio)
        if audio and cl is not None and cl[1] == aicheck.UNREACHABLE and self.config().own_hear_address:
            return "hear", aicheck.UNREACHABLE, None
        return cl

    def key_changed(self) -> None:
        self.key.reload()
        self.notes_key_file.reload()
        with self._check_lock:
            self._check_seq += 1
            self.check_result = aicheck.AICheck()
        self.key_state = NONE if self.current_key() is None else UNCHECKED
        self.last_voice = None
        self._plain_bases = set()
        self.text_catalog, self.hear_catalog, self.notes_catalog = [], [], []
        self._listed = (None, None)
        self._changed()

    def check(self) -> str:
        with self._check_lock:
            self._check_seq += 1
            seq = self._check_seq
        k = self.current_key()
        c = self.config()
        if k is None:
            with self._check_lock:
                self.check_result = aicheck.AICheck()
            self.key_state = NONE
            self._changed()
            return NONE
        r = aicheck.AICheck()
        r["reach"] = aicheck.State(aicheck.RUNNING)
        with self._check_lock:
            self.check_result = r.copy()
        self.key_state = CHECKING
        self._changed()
        with self._check_lock:
            self._checking += 1
        try:
            r = self._run_check(r, c, k, seq)
        finally:
            with self._check_lock:
                self._checking -= 1
        return self._finish_check(r, c, seq)

    def _run_check(self, r, c: AIConfig, k: str, seq: int = 0):
        if self.simulate:
            return aicheck.simulated(self.simulate)
        if c.provider.id == "custom" and c.base is None:
            r.fail("reach", aicheck.BAD_ADDRESS, reached=False)
            return r
        if (aicheck.owner(k) or ("", False))[1]:
            r.fail("key", aicheck.MGMT_KEY, reached=False)
            return r
        started = time.monotonic()
        try:
            if c.is_ling:
                self.chat("Reply with OK.", "Reply.", SPEAK, max_tokens=5, timeout=10.0, model="Ling-3.0-tiny")
            elif c.provider.id == "custom":
                roots: list = []
                asked = time.monotonic()
                self.chat(CHECK_SENTENCE, "Translate.", SPEAK, max_tokens=120, timeout=30.0, reply=roots)
                r.translate = aicheck.Speed(time.monotonic() - asked, bool(roots) and thought(roots[-1]))
            else:
                self.chat("Reply with OK.", "Reply.", SPEAK, max_tokens=5, timeout=20.0)
            self.seconds = time.monotonic() - started
            r.pass_up_to("text", self.seconds)
            if c.notes_apart:
                r.notes = aicheck.State(aicheck.RUNNING)
                with self._check_lock:
                    if seq == self._check_seq:
                        self.check_result = r.copy()
                self._changed()
                r.notes = self._check_notes(c)
            elif c.provider.id == "custom":
                ask = "Reply with the JSON object {\"ok\": true}."
                try:
                    self.chat(ask, "Reply.", SPEAK, json=True, max_tokens=20, timeout=30.0, json_fallback=False)
                except LingError as e:
                    if e.kind != LingError.HTTP:
                        raise
                    try:
                        said = self.chat(ask, "Reply.", SPEAK, max_tokens=20, timeout=30.0)
                    except LingError:
                        said = None
                    if not answers_json(said):
                        r.fail("text", aicheck.NO_JSON, e.status)
        except LingError as e:
            self._failed(r, aicheck.classify(e, "text"), "text")
        except Exception:  # noqa: BLE001
            r.fail("reach", aicheck.UNREACHABLE)
        if r.failure is not None or c.is_ling:
            return r
        if not c.hear_model:
            r.fail("hear", aicheck.DEAF)
        elif c.hear_url is None:
            r.fail("hear", aicheck.BAD_ADDRESS)
        else:
            started = time.monotonic()
            try:
                if c.transcribes:
                    self.transcribe(silence_wav(), None, timeout=20.0)
                else:
                    self.chat("Transcribe the audio.", "Reply with what is said, or NONE.", SPEAK, max_tokens=10, timeout=20.0,
                              model=c.hear_model, audio=silence_wav())
                r["hear"] = aicheck.State(aicheck.OK, time.monotonic() - started)
            except LingError as e:
                if e.kind == LingError.HIJACKED:
                    r["hear"] = aicheck.State(aicheck.OK, time.monotonic() - started)
                else:
                    self._failed(r, self._classify(e, "hear", audio=True), "hear")
            except Exception:  # noqa: BLE001
                r.fail("hear" if c.own_hear_address else "reach", aicheck.UNREACHABLE)
        if c.provider.id == "openrouter" and r.failure is None:
            r.balance = aicheck.balance(self._get_json("key", k), self._get_json("credits", k))
        if r.failure is None or r.failure[0] == "hear":
            self.fetch_catalog()
            every, hear = self._listed
            if every is not None and c.text_model and r["text"].kind == aicheck.UNTESTED:
                if c.text_model not in every:
                    r.fail("text", aicheck.NO_MODEL)
                else:
                    r["text"] = aicheck.State(aicheck.OK)
            if hear is not None and not c.own_hear_address and c.hear_model not in hear and r.failure is None:
                r.fail("hear", aicheck.DEAF)
        return r

    def _check_notes(self, config: AIConfig):
        if config.notes_bad_address:
            return aicheck.State(aicheck.FAIL, reason=aicheck.BAD_ADDRESS)
        c = config.for_notes
        k = self.notes_key()
        if k is None or c.base is None:
            return aicheck.State(aicheck.FAIL, reason=aicheck.INVALID_KEY)
        body = {"model": c.text_model,
                "messages": [{"role": "system", "content": "Reply with the JSON object {\"ok\": true}."},
                             {"role": "user", "content": "Reply."}],
                "stream": False}
        c.shape(body, 20, template_kwargs=c.base not in self._plain_bases)
        body["response_format"] = {"type": "json_object"}
        asked = time.monotonic()
        try:
            self._acquire(SPEAK, c.provider.spacing, base=c.base)
            try:
                self._post_chat(c.base, body, k, 60.0, notes=True)
                result = aicheck.State(aicheck.OK, time.monotonic() - asked)
            except LingError as e:
                if not (e.kind == LingError.HTTP and e.status in (400, 422)):
                    raise
                del body["response_format"]
                try:
                    root = self._post_chat(c.base, body, k, 60.0, notes=True)
                except LingError:
                    root = None
                choices = arr((root or {}).get("choices"))
                said = string((obj((obj(choices[0]) or {}).get("message")) or {}).get("content")) if choices else None
                result = (aicheck.State(aicheck.OK, time.monotonic() - asked) if answers_json(said)
                          else aicheck.State(aicheck.FAIL, reason=aicheck.NO_JSON, code=e.status))
        except LingError as e:
            _, reason, code = aicheck.classify(e, "text") or ("text", aicheck.SERVER_ERROR, None)
            result = aicheck.State(aicheck.FAIL, reason=reason, code=code)
        except Exception:  # noqa: BLE001
            result = aicheck.State(aicheck.FAIL, reason=aicheck.UNREACHABLE)
        if c.base != config.base:
            self.fetch_notes_catalog()
        return result

    @staticmethod
    def _failed(r, classified, step: str) -> None:
        if classified is None:
            r.pass_up_to(step, None)
            return
        at, reason, code = classified
        if reason == aicheck.BUSY:
            r.pass_up_to(at, None)
            r[at] = aicheck.State(aicheck.BUSY_STATE)
        else:
            r.fail(at, reason, code)

    def _finish_check(self, r, c: AIConfig, seq: int) -> str:
        if r.reason == aicheck.UNREACHABLE and r.proxy is None:
            try:
                r.proxy = self.proxy_hint()
            except Exception:  # noqa: BLE001
                r.proxy = None
        if self.simulate == "lowBalance":
            r.balance = 0.4
        r.at = time.time()
        with self._check_lock:
            if seq != self._check_seq:
                Log.d("ai %s: check result dropped (settings changed meanwhile)" % c.provider.id)
                return self.key_state
            self.check_result = r
        self._sync_key_state()
        Log.d("ai %s: check -> %s" % (c.provider.id, r.summary()))
        self._changed()
        return self.key_state

    def _sync_key_state(self) -> None:
        if not self.has_key:
            self.key_state = NONE
            return
        r = self.check_result
        f = r.failure
        if f is not None and f[1] in (aicheck.INVALID_KEY, aicheck.MGMT_KEY):
            self.key_state = INVALID
        elif f is not None and f[0] != "hear" and f[1] != aicheck.BUSY:
            self.key_state = UNREACHABLE
        elif r.at is not None and not r.running:
            self.key_state = OK
            for s in ("reach", "key", "text"):
                if r[s].kind == aicheck.OK and r[s].seconds is not None:
                    self.seconds = r[s].seconds

    def observe(self, failure: LingError | None, seconds: float = 0.0, audio: bool = False, notes: bool = False) -> None:
        if self._checking or self.simulate or not self.has_key:
            return
        if notes:
            if not self.config().notes_apart:
                return
            if failure is not None:
                cl = aicheck.classify(failure, "text")
                if cl is None or cl[1] == aicheck.SERVER_ERROR:
                    return
                now = aicheck.State(aicheck.FAIL, reason=cl[1], code=cl[2])
            else:
                now = aicheck.State(aicheck.OK, seconds)
            with self._check_lock:
                old = self.check_result
                if old.running or (old.notes is not None and old.notes.kind == aicheck.OK and now.kind == aicheck.OK):
                    return
                r = old.copy()
                r.notes = now
                self.check_result = r
            Log.d("ai: notes from a real request -> %s" % r.summary())
            self._changed()
            return
        with self._check_lock:
            old = self.check_result
            if old.running:
                return
            r = old.copy()
            if failure is not None:
                cl = self._classify(failure, "hear" if audio else "text", audio)
                if cl is None or cl[1] == aicheck.SERVER_ERROR:
                    return
                step, reason, code = cl
                if reason == aicheck.BUSY:
                    r.pass_up_to("key", None)
                    r[step] = aicheck.State(aicheck.BUSY_STATE)
                else:
                    r.fail(step, reason, code)
            elif audio:
                r.pass_up_to("key", None)
                r["hear"] = aicheck.State(aicheck.OK, seconds)
            else:
                r.pass_up_to("text", seconds)
            r.at = time.time()
            r.passive = True
            if r.reason != aicheck.UNREACHABLE:
                r.proxy = None
            if [r[s] for s in aicheck.STEPS] == [old[s] for s in aicheck.STEPS] and old.passive and old.at is not None:
                old.at = r.at
                return
            newly_unreachable = r.reason == aicheck.UNREACHABLE and old.reason != aicheck.UNREACHABLE
            self.check_result = r
        self._sync_key_state()
        Log.d("ai: from a real request -> %s" % r.summary())
        self._changed()
        if newly_unreachable:
            threading.Thread(target=self._word_proxy, daemon=True).start()

    def _word_proxy(self) -> None:
        hint = self.proxy_hint()
        with self._check_lock:
            if self.check_result.reason != aicheck.UNREACHABLE:
                return
            nxt = self.check_result.copy()
            nxt.proxy = hint
            self.check_result = nxt
        self._changed()

    def network_changed(self) -> bool:
        r = self.check_result
        if not self.has_key or r.reason != aicheck.UNREACHABLE or r.running:
            return False
        Log.d("ai: network changed while unreachable, checking again")
        threading.Thread(target=self.check, daemon=True).start()
        return True

    def _get_json(self, path: str, k: str):
        c = self.config()
        try:
            res = self.transport.send(c.base + path, "GET", None, self._headers(k, c.base + path), 15.0)
        except (OSError, TimeoutError):
            return None
        return jsonfmt.parse_object(res.body) if res.status == 200 else None

    def fetch_catalog(self) -> None:
        c = self.config()
        k = self.current_key()
        if c.is_ling or k is None or c.base is None:
            return
        try:
            res = self.transport.send(c.base + "models", "GET", None, self._headers(k, c.base), 20.0)
        except (OSError, TimeoutError):
            return
        if res.status != 200:
            return
        self.text_catalog = catalog(res.body, [m.id for m in c.provider.text_models], hears=False)
        self.hear_catalog = catalog(res.body, [m.id for m in c.provider.hear_models], hears=True)
        self._listed = aicheck.listed(res.body)
        Log.d("ai %s: %d models, %d hear" % (c.provider.id, len(self.text_catalog), len(self.hear_catalog)))
        self._changed()

    def fetch_notes_catalog(self) -> None:
        c = self.config()
        n = c.for_notes
        k = self.notes_key()
        if not c.notes_apart or n.base is None or n.base == c.base or k is None:
            return
        try:
            res = self.transport.send(n.base + "models", "GET", None, self._headers(k, n.base), 20.0)
        except (OSError, TimeoutError):
            return
        if res.status != 200:
            return
        self.notes_catalog = catalog(res.body, [], hears=False)
        Log.d("ai notes: %d models" % len(self.notes_catalog))
        self._changed()

    def chat(self, content: str, instruction: str, priority: int, json: bool = False, max_tokens: int = 1024,
             timeout: float = 30.0, model: str | None = None, audio: bytes | None = None, patient: bool = False,
             reply: list | None = None, json_fallback: bool = True, on_delta=None) -> str:
        c = self.config()
        notes_side = priority == NOTES and audio is None and c.notes_apart
        if notes_side:
            c = c.for_notes
        k = self.notes_key() if notes_side else self.current_key()
        if k is None:
            raise LingError(LingError.NO_KEY)
        if (self.check_result.notes is not None and self.check_result.notes.reason == aicheck.INVALID_KEY) if notes_side \
                else self.key_state == INVALID:
            raise LingError(LingError.INVALID_KEY)
        base = c.base if audio is None else c.hear_url
        if base is None:
            raise LingError(LingError.NO_KEY)
        model = model or c.text_model
        streaming = on_delta is not None and audio is None and not json
        user = instruction if audio is None else [c.audio_part(audio, model), {"type": "text", "text": instruction}]
        body = {"model": model,
                "messages": [{"role": "system", "content": content}, {"role": "user", "content": user}],
                "stream": streaming}
        c.shape(body, max_tokens, template_kwargs=base not in self._plain_bases)
        if json:
            body["response_format"] = {"type": "json_object"}
        waits = retry_waits(priority, audio is not None, patient)
        attempt = 1
        name = PRIORITY_NAMES[priority]
        ticket = None
        while True:
            ticket = self._acquire(priority, c.provider.spacing, ticket, fail_if_paused=not waits, base=c.base)
            started = time.monotonic()
            try:
                if streaming:
                    root = self._post_chat_stream(base, body, k, timeout, notes=notes_side, on_delta=on_delta)
                else:
                    try:
                        root = self._post_chat(base, body, k, timeout, notes=notes_side)
                    except LingError as e:
                        if not (json_fallback and e.kind == LingError.HTTP and e.status == 400 and "response_format" in body):
                            raise
                        Log.d("ling: %s JSON mode refused (400), asking again without it" % name)
                        del body["response_format"]
                        root = self._post_chat(base, body, k, timeout, notes=notes_side)
                choices = arr(root.get("choices"))
                choice = obj(choices[0]) if choices else None
                text = string((obj(choice.get("message")) or {}).get("content")) if choice else None
                if text is None:
                    raise LingError(LingError.PARSE)
                finish = string(choice.get("finish_reason"))
                trimmed = text.strip()
                if (finish is None and c.is_ling) or trimmed.startswith(HIJACK_PREFIXES):
                    Log.d("ling: %s search-style reply dropped" % name)
                    raise LingError(LingError.HIJACKED)
                usage = obj(root.get("usage")) or {}
                Log.d("ai %s: %s ok %d ms tokens=%s/%s" % (c.provider.id, name, (time.monotonic() - started) * 1000,
                                                           usage.get("prompt_tokens"), usage.get("completion_tokens")))
                if self.rate_limited_at is not None:
                    self.rate_limited_at = None
                    self._changed()
                self.observe(None, time.monotonic() - started, audio is not None, notes=notes_side)
                if reply is not None:
                    reply.append(root)
                return trimmed
            except LingError as e:
                self.observe(e, audio=audio is not None, notes=notes_side)
                if e.kind != LingError.RATE_LIMITED:
                    raise
                wait = self._rate_limited(waits[min(attempt, len(waits)) - 1] if waits else 1.0, e.retry_after, base=c.base)
                if attempt > len(waits) or wait is None:
                    self.rate_limited_at = time.time()
                    self._changed()
                    raise
                Log.d("ling: %s 429, retry in %.1f s" % (name, wait))
                attempt += 1

    def transcribe(self, wav: bytes, language: str | None = None, timeout: float = 25.0,
                   draft: bool = False, skip_vad: bool = False) -> tuple[str, str | None] | None:
        c = self.config()
        base = c.hear_url or c.base
        k = self.current_key()
        if base is None or k is None:
            raise LingError(LingError.NO_KEY)
        self._acquire(TRANSLATE, c.provider.spacing, base=c.base)
        started = time.monotonic()
        boundary = "----KatydidLinuxBoundary719283"
        parts = []
        parts.append(("--%s\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n" % boundary).encode() + wav + b"\r\n")
        if c.hear_model:
            parts.append(("--%s\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n%s\r\n" % (boundary, c.hear_model)).encode())
        if language and language != "auto":
            parts.append(("--%s\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\n%s\r\n" % (boundary, language)).encode())
        parts.append(("--%s--\r\n" % boundary).encode())
        payload = b"".join(parts)
        headers = self._headers(k, base)
        headers["Content-Type"] = "multipart/form-data; boundary=" + boundary
        headers["X-Katydid-Priority"] = "draft" if draft else "final"
        if skip_vad:
            headers["X-Katydid-VAD"] = "off"
        try:
            res = self.transport.send(base + "audio/transcriptions", "POST", payload, headers, 10.0 if draft else timeout)
        except TimeoutError:
            raise LingError(LingError.TIMEOUT) from None
        except OSError:
            raise LingError(LingError.NETWORK) from None
        if res.status in (401, 403):
            self.key_state = INVALID
            self._changed()
            raise LingError(LingError.INVALID_KEY)
        if res.status == 429:
            raise LingError(LingError.RATE_LIMITED, res.status, retry_after_seconds(res.retry_after))
        if res.status != 200:
            raise LingError(LingError.HTTP, res.status)
        root = jsonfmt.parse_object(res.body)
        if root is None:
            raise LingError(LingError.PARSE)
        text = (string(root.get("text")) or "").strip()
        lang = (string(root.get("language")) or "").strip() or None
        Log.d("ai %s: transcribe ok %d ms chars=%d" % (c.provider.id, (time.monotonic() - started) * 1000, len(text)))
        return (text, lang) if text else None

    def speech(self, text: str, voice: str | None = "UK_Charlotte", language: str | None = None, timeout: float = 20.0,
               reference: tuple | None = None):
        try:
            yield from self._speech(text, voice, language, timeout, reference)
        except GeneratorExit:
            raise
        except Exception:
            self.last_voice = (False, time.time())
            raise
        self.last_voice = (True, time.time())

    def _speech(self, text: str, voice: str | None, language: str | None, timeout: float, reference: tuple | None = None):
        k = self.current_key()
        if k is None:
            raise LingError(LingError.NO_KEY)
        c = self.config()
        if not c.has_voices:
            raise LingError(LingError.NO_KEY)
        body = {"model": c.voice_model, "input": text, "response_format": "pcm"}
        if c.is_ling:
            body.update({"sample_rate": TTS_RATE, "stream": True, "stream_format": "sse"})
            if reference:
                body["references"] = [{"audio": reference[0], "text": reference[1]}]
                timeout = max(timeout, 30.0)
            else:
                body["voice"] = voice or "UK_Charlotte"
            if language:
                body["language_id"] = language
        elif c.is_local_engine:
            body.update({"stream": True, "stream_format": "sse"})
            if language:
                body["language"] = language
            ids = [v.id for v in c.voices]
            body["voice"] = voice if voice in ids else (ids[0] if ids else "af_heart")
        else:
            if c.provider.id != "openrouter":
                body["stream"] = True
            ids = [v.id for v in c.voices]
            body["voice"] = voice if voice in ids else (ids[0] if ids else (c.custom_voice or "Kore"))
        self._acquire(SPEAK, c.provider.spacing)
        try:
            res = self.transport.stream(c.voice_base + "audio/speech", jsonfmt.write(body, pretty=False), self._headers(k, c.voice_base), timeout)
        except TimeoutError:
            raise LingError(LingError.TIMEOUT) from None
        except OSError:
            raise LingError(LingError.NETWORK) from None
        if res.status in (401, 403):
            self.key_state = INVALID
            self._changed()
            raise LingError(LingError.INVALID_KEY)
        if res.status == 429:
            raise LingError(LingError.RATE_LIMITED)
        if res.status != 200:
            Log.d("ai %s: speech HTTP %d" % (c.provider.id, res.status))
            raise LingError(LingError.HTTP, res.status)
        kind = res.content_type or ""
        if "event-stream" in kind or res.chunks is None:
            for line in res.lines:
                if not line.startswith("data:"):
                    continue
                o = jsonfmt.parse_object(line[5:].strip())
                if o is None:
                    continue
                if o.get("type") == "speech.audio.done":
                    break
                audio = o.get("audio")
                if isinstance(audio, str) and audio:
                    yield _b64(audio)
        elif "json" in kind:
            o = jsonfmt.parse_object(b"".join(res.chunks).decode("utf-8", "replace"))
            audio = (o or {}).get("audio")
            if not isinstance(audio, str):
                raise LingError(LingError.PARSE)
            yield pcm_from_wav(_b64(audio))
        else:
            for b in res.chunks:
                yield b

    def _headers(self, k: str, url: str | None = None) -> dict:
        h = {"Content-Type": "application/json", "User-Agent": "Katydid-Linux/0.1"}
        if k:
            h["Authorization"] = "Bearer " + k
        elif url and is_local(url) and self.config().provider.id == "katydid-local":
            h.update(sidecar.auth_headers())
        return h

    def _post_chat_stream(self, base: str, body: dict, k: str, timeout: float, notes: bool = False, on_delta=None) -> dict:
        try:
            return self._post_stream(base + "chat/completions", body, k, timeout, notes, on_delta)
        except LingError as e:
            if not (e.kind == LingError.HTTP and e.status in (400, 422) and "chat_template_kwargs" in body):
                raise
            plain = {kk: v for kk, v in body.items() if kk != "chat_template_kwargs"}
            root = self._post_stream(base + "chat/completions", plain, k, timeout, notes, on_delta)
            Log.d("ai custom: chat_template_kwargs refused (HTTP %d), sent without it from now on" % e.status)
            self._plain_bases.add(base)
            return root

    def _post_stream(self, url: str, body: dict, k: str, timeout: float, notes: bool, on_delta) -> dict:
        try:
            res = self.transport.stream(url, jsonfmt.write(body, pretty=False), self._headers(k, url), timeout)
        except TimeoutError:
            raise LingError(LingError.TIMEOUT) from None
        except OSError:
            raise LingError(LingError.NETWORK) from None
        if res.status in (401, 403):
            if not notes and self.key_state != INVALID:
                self.key_state = INVALID
                self._changed()
            raise LingError(LingError.INVALID_KEY)
        if res.status == 429:
            raise LingError(LingError.RATE_LIMITED, res.status)
        if res.status != 200:
            raise LingError(LingError.HTTP, res.status)
        kind = res.content_type or ""
        if "event-stream" not in kind:
            raw = b"".join(res.chunks or ()).decode("utf-8", "replace")
            root = jsonfmt.parse_object(raw)
            if root is None:
                raise LingError(LingError.PARSE)
            choices = arr(root.get("choices"))
            msg = obj(obj(choices[0]).get("message")) if choices else None
            txt = string((msg or {}).get("content"))
            if txt and txt.strip():
                on_delta(txt.strip())
            return root
        acc: list[str] = []
        finish = None
        usage = None
        for line in res.lines:
            if not line.startswith("data:"):
                continue
            raw = line[5:].strip()
            if not raw:
                continue
            if raw == "[DONE]":
                break
            chunk = jsonfmt.parse_object(raw)
            if chunk is None:
                continue
            if obj(chunk.get("usage")) is not None:
                usage = chunk.get("usage")
            choices = arr(chunk.get("choices"))
            choice = obj(choices[0]) if choices else None
            if choice:
                fr = string(choice.get("finish_reason"))
                if fr:
                    finish = fr
                piece = string((obj(choice.get("delta")) or {}).get("content")) or string((obj(choice.get("message")) or {}).get("content"))
                if piece:
                    acc.append(piece)
                    on_delta("".join(acc))
        root = {"choices": [{"message": {"content": "".join(acc)}, "finish_reason": finish or "stop"}]}
        if usage is not None:
            root["usage"] = usage
        return root

    def _post_chat(self, base: str, body: dict, k: str, timeout: float, notes: bool = False) -> dict:
        try:
            return self._post(base + "chat/completions", jsonfmt.write(body, pretty=False), k, timeout, notes)
        except LingError as e:
            if not (e.kind == LingError.HTTP and e.status in (400, 422) and "chat_template_kwargs" in body):
                raise
            plain = {kk: v for kk, v in body.items() if kk != "chat_template_kwargs"}
            root = self._post(base + "chat/completions", jsonfmt.write(plain, pretty=False), k, timeout, notes)
            Log.d("ai custom: chat_template_kwargs refused (HTTP %d), sent without it from now on" % e.status)
            self._plain_bases.add(base)
            return root

    def _post(self, url: str, payload: str, k: str, timeout: float, notes: bool = False) -> dict:
        try:
            res = self.transport.send(url, "POST", payload, self._headers(k, url), timeout)
        except TimeoutError:
            raise LingError(LingError.TIMEOUT) from None
        except OSError as e:
            Log.d("ling: network error %s" % type(e).__name__)
            raise LingError(LingError.NETWORK) from None
        if res.status in (401, 403):
            if not notes and self.key_state != INVALID:
                self.key_state = INVALID
                self._changed()
            raise LingError(LingError.INVALID_KEY)
        if res.status == 429:
            raise LingError(LingError.RATE_LIMITED, retry_after=retry_after_seconds(getattr(res, "retry_after", None)))
        if res.status != 200:
            Log.d("ling: HTTP %d" % res.status)
            raise LingError(LingError.HTTP, res.status)
        root = jsonfmt.parse_object(res.body)
        if root is None:
            raise LingError(LingError.PARSE)
        return root

    def _server(self, base: str | None = None) -> _Gate:
        if base is None:
            c = self.config()
            base = c.base or c.provider.base
        host = urllib.parse.urlsplit(base or "").hostname or ""
        g = self._gates.get(host)
        if g is None:
            g = self._gates[host] = _Gate()
        return g

    def _acquire(self, priority: int, spacing: float = 0.6, ticket: int | None = None,
                 fail_if_paused: bool = False, base: str | None = None) -> int:
        spacing = LingClient.spacing if LingClient.spacing is not None else spacing
        with self._gate:
            g = self._server(base)
            if fail_if_paused and g.paused_until > self.clock.now():
                raise LingError(LingError.RATE_LIMITED)
            if ticket is None:
                self._seq += 1
                ticket = self._seq
            me = (priority, ticket)
            g.waiting.append(me)
            try:
                while True:
                    head = min(g.waiting)
                    now = self.clock.now()
                    wait = max(spacing - (now - g.last_start), g.paused_until - now)
                    if head == me and wait <= 0:
                        g.waiting.remove(me)
                        g.last_start = now
                        self._gate.notify_all()
                        return ticket
                    self.clock.wait(self._gate, wait if head == me else None)
            except BaseException:
                if me in g.waiting:
                    g.waiting.remove(me)
                self._gate.notify_all()
                raise

    def _rate_limited(self, backoff: float, retry_after: float | None, base: str | None = None) -> float | None:
        wait = max(backoff, retry_after or 0.0) + random.random() * 0.5
        with self._gate:
            g = self._server(base)
            g.paused_until = max(g.paused_until, self.clock.now() + min(wait, MAX_PAUSE))
            self._gate.notify_all()
        return wait if wait <= MAX_PAUSE else None


MAX_PAUSE = 30.0


def answers_json(text: str | None) -> bool:
    if not text:
        return False
    a, z = text.find("{"), text.rfind("}")
    return 0 <= a < z and jsonfmt.parse_object(text[a:z + 1]) is not None


def retry_waits(priority: int, audio: bool = False, patient: bool = False) -> list:
    if priority == NOTES:
        return [1, 2, 4, 8, 16, 30] if patient else [1, 2, 4]
    if audio:
        return [1, 2, 4, 8] if priority == TRANSLATE else [1]
    return []


def _b64(s: str) -> bytes:
    import base64
    return base64.b64decode(s)


def pcm_from_wav(wav: bytes) -> bytes:
    if wav[:4] != b"RIFF":
        return wav
    at = 12
    while at + 8 <= len(wav):
        size = int.from_bytes(wav[at + 4:at + 8], "little")
        if wav[at:at + 4] == b"data":
            return wav[at + 8:at + 8 + size]
        at += 8 + size + (size & 1)
    return b""
