from __future__ import annotations

import io
import os
import sys
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

from katydid.core import sidecar  # noqa: E402
from katydid.core.ling import AIKey, LingClient, Response, StreamResponse, silence_wav  # noqa: E402
from katydid.core.settings import AppSettings  # noqa: E402
from katydid.core.support import Paths  # noqa: E402
from katydid.core.translator import Translator  # noqa: E402

TOKEN = "ab" * 32


class Headers:
    def __init__(self):
        self.sent = []

    def send(self, url, method, body, headers, timeout):
        self.sent.append((url, dict(headers)))
        return Response(200, '{"data":[]}')


class Token(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="katydid-sidecar-")
        self.home = tempfile.mkdtemp(prefix="katydid-sidecar-")
        Paths.home_override = self.home
        Paths.log_override = os.path.join(self.home, "debug.log")
        self.env = mock.patch.dict(os.environ, {"KATYDID_DATA_DIR": self.dir})
        self.env.start()

    def tearDown(self):
        self.env.stop()
        Paths.home_override = None
        Paths.log_override = None

    def write(self, text):
        with open(os.path.join(self.dir, "sidecar.token"), "w", encoding="utf-8") as f:
            f.write(text)

    def test_data_dir(self):
        self.assertEqual(os.path.join(self.dir, "sidecar.token"), sidecar.token_path())
        with mock.patch.dict(os.environ, {"KATYDID_DATA_DIR": "", "XDG_DATA_HOME": "/x/data"}):
            self.assertEqual("/x/data/katydid/sidecar", sidecar.data_dir())
        env = {k: v for k, v in os.environ.items() if k not in ("KATYDID_DATA_DIR", "XDG_DATA_HOME")}
        with mock.patch.dict(os.environ, env, clear=True):
            self.assertEqual(os.path.expanduser("~/.local/share/katydid/sidecar"), sidecar.data_dir())

    def test_read_fresh_and_trimmed(self):
        self.assertIsNone(sidecar.read_token())
        self.assertEqual({}, sidecar.auth_headers())
        self.write("  \n")
        self.assertEqual({}, sidecar.auth_headers())
        self.write(TOKEN + "\n")
        self.assertEqual({"Authorization": "Bearer " + TOKEN}, sidecar.auth_headers())
        self.write("cd" * 32)
        self.assertEqual("cd" * 32, sidecar.read_token())

    def test_client_calls_carry_the_token(self):
        self.write(TOKEN)
        seen = []

        def urlopen(req, timeout=None):
            if isinstance(req, str):
                seen.append((req, None, None))
            else:
                seen.append((req.full_url, req.get_header("Authorization"), req.get_header("Origin")))
            return io.BytesIO(b"{}")

        c = sidecar.SidecarClient(4321)
        with mock.patch.object(sidecar._DIRECT, "open", urlopen):
            c.status()
            c.download_progress()
            c.select_profile("light")
            c.load_for_meeting()
            c.shutdown()
        self.assertEqual(5, len(seen))
        for url, auth, origin in seen:
            self.assertTrue(url.startswith("http://127.0.0.1:4321/v1/katydid/"), url)
            self.assertEqual("Bearer " + TOKEN, auth, url)
            self.assertIsNone(origin)

    def test_ai_calls_to_the_sidecar_carry_the_token(self):
        self.write(TOKEN)
        fake = Headers()
        s = AppSettings(aiProvider="katydid-local")
        LingClient(AIKey(service=lambda: s.aiProvider), fake, config=s.ai_config).fetch_catalog()
        self.assertEqual("http://127.0.0.1:18765/v1/models", fake.sent[0][0])
        self.assertEqual("Bearer " + TOKEN, fake.sent[0][1].get("Authorization"))

    def test_other_local_servers_never_see_it(self):
        self.write(TOKEN)
        fake = Headers()
        s = AppSettings(aiProvider="custom", aiCustomBase="localhost:11434/v1", aiModels={"custom": "qwen3:14b"})
        LingClient(AIKey(service=lambda: s.aiProvider), fake, config=s.ai_config).fetch_catalog()
        self.assertTrue(fake.sent)
        self.assertNotIn("Authorization", fake.sent[0][1])

    def test_transcribe_chat_stream_and_local_draft(self):
        self.write(TOKEN)
        seen_deltas = []

        class StreamFake:
            def __init__(self):
                self.calls = []

            def send(self, url, method, body, headers, timeout):
                self.calls.append((url, dict(headers), body))
                return Response(200, '{"text":"hello everyone","language":"en"}')

            def stream(self, url, body, headers, timeout):
                self.calls.append((url, dict(headers), body))
                lines = iter([
                    'data: {"choices":[{"delta":{"content":"Ciao"}}]}',
                    'data: {"choices":[{"delta":{"content":" tutti"},"finish_reason":"stop"}]}',
                    'data: [DONE]',
                ])
                return StreamResponse(200, lines, "text/event-stream", iter(()))

        s = AppSettings(aiProvider="katydid-local")
        self.assertTrue(s.notes_after)
        fake = StreamFake()
        ling = LingClient(AIKey(service=lambda: s.aiProvider), fake, config=s.ai_config)
        self.assertTrue(ling.transcribes)
        got = ling.transcribe(silence_wav(), "en", draft=True, skip_vad=True)
        self.assertEqual(("hello everyone", "en"), got)
        self.assertEqual("draft", fake.calls[0][1].get("X-Katydid-Priority"))
        self.assertEqual("off", fake.calls[0][1].get("X-Katydid-VAD"))
        tr = Translator(ling, transport=fake)
        tr.google_off = True
        out = tr.translate("hello everyone", "en", "it", Translator.DRAFT, on_delta=seen_deltas.append)
        self.assertEqual("Ciao tutti", out)
        self.assertEqual(["Ciao", "Ciao tutti"], seen_deltas)

    def test_local_translation_does_not_repeat_the_line_before(self):
        self.write(TOKEN)
        shown = []

        class EchoFake:
            def __init__(self):
                self.bodies = []

            def send(self, url, method, body, headers, timeout):
                return Response(200, '{"text":"","language":"en"}')

            def stream(self, url, body, headers, timeout):
                self.bodies.append(body)
                lines = iter([
                    'data: {"choices":[{"delta":{"content":"Buongiorno a tutti."}}]}',
                    'data: {"choices":[{"delta":{"content":" Oggi parliamo"}}]}',
                    'data: {"choices":[{"delta":{"content":" del bilancio."},"finish_reason":"stop"}]}',
                    'data: [DONE]',
                ])
                return StreamResponse(200, lines, "text/event-stream", iter(()))

        s = AppSettings(aiProvider="katydid-local")
        fake = EchoFake()
        ling = LingClient(AIKey(service=lambda: s.aiProvider), fake, config=s.ai_config)
        tr = Translator(ling, transport=fake)
        tr.google_off = True
        out = tr.translate("Today we talk about the budget.", "en", "it", Translator.SENTENCE,
                           before="Good morning everyone.", before_dst="Buongiorno a tutti.", on_delta=shown.append)
        self.assertEqual("Oggi parliamo del bilancio.", out)
        self.assertTrue(shown and all(not p.startswith("Buongiorno") for p in shown), shown)
        body = fake.bodies[-1] if isinstance(fake.bodies[-1], str) else fake.bodies[-1].decode()
        self.assertIn("already shown as: Buongiorno a tutti.", body)


class OldEngine(unittest.TestCase):
    def client(self, version):
        c = sidecar.SidecarClient()
        c.up, c.stops = True, 0
        c.ping = lambda timeout=1.5: c.up
        c.status = lambda timeout=3.0: {"version": version} if version else None

        def stop():
            c.stops, c.up = c.stops + 1, False
        c.shutdown = stop
        c.find_binary = lambda: None
        return c

    def test_an_old_engine_left_running_is_stopped(self):
        c = self.client("0.0.1")
        self.assertFalse(c.ensure_running())
        self.assertEqual((c.stops, c.up), (1, False))

    def test_the_right_engine_keeps_running(self):
        for version in (sidecar.VERSION, None):
            c = self.client(version)
            self.assertTrue(c.ensure_running() and c.ensure_running())
            self.assertEqual(c.stops, 0)


if __name__ == "__main__":
    unittest.main()
