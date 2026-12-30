from __future__ import annotations

import os
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))

from katydid.core import dubbing  # noqa: E402


class Sidecar:
    def __init__(self, jobs):
        self.jobs = jobs
        self.sent = []

    def ensure_running(self):
        return True

    def dubs(self):
        return {"jobs": [dict(j) for j in self.jobs], "missing_bytes": {"it": {"fast": 1_700_000_000}}}

    def start_dub(self, *args):
        self.sent.append(("start", *args))
        return None

    def dub_action(self, action, job_id):
        self.sent.append((action, job_id))
        job = next(j for j in self.jobs if j["id"] == job_id)
        job["state"] = {"pause": "paused", "resume": "queued"}.get(action, job["state"])


class DubbingTests(unittest.TestCase):
    def test_sources(self):
        self.assertEqual(dubbing.source("  https://www.youtube.com/watch?v=abc \n"), "https://www.youtube.com/watch?v=abc")
        self.assertEqual(dubbing.source("youtu.be/abc"), "https://youtu.be/abc")
        for bad in ("", None, "ciao", "ftp://x.it/a", "https://nohost", "/no/such/file.mp4", "https://a.it/b c"):
            self.assertIsNone(dubbing.source(bad), bad)
        with tempfile.NamedTemporaryFile(suffix=" a.mp4") as f:
            self.assertEqual(dubbing.source('"%s"' % f.name), f.name)
            self.assertEqual(dubbing.source("file://" + f.name.replace(" ", "%20")), f.name)

    def test_names_and_sizes(self):
        self.assertEqual([dubbing.target_for(t) for t in ("it", "pt-BR", "ja")], ["it", "pt", "en"])
        self.assertEqual(dubbing.size(1_690_000_000), "1.7 GB")
        self.assertEqual(dubbing.size(26_000_000), "26 MB")
        self.assertEqual(dubbing.missing({"missing_bytes": {"it": {"fast": 5}}}, "it", "fast"), 5)
        self.assertEqual(dubbing.missing(None, "it", "fast"), 0)

    def test_meetings_hold_the_queue(self):
        side = Sidecar([{"id": "1", "state": "running"}, {"id": "2", "state": "paused"}])
        q = dubbing.DubQueue(side, lambda f: f())
        q.refresh()
        self.assertTrue(q.busy)
        q.hold()
        self.assertFalse(q.busy)
        self.assertEqual(q.held, {"1"})
        q.release()
        self.assertEqual(side.sent, [("pause", "1"), ("resume", "1")])
        self.assertFalse(q.held)

    def test_the_format_reaches_the_sidecar(self):
        side = Sidecar([])
        dubbing.DubQueue(side, lambda f: f()).start("/a.mov", "pt", "fast", "mp4", "/out")
        self.assertEqual(side.sent, [("start", "/a.mov", "pt", "fast", "mp4", "/out")])

    def test_the_end_is_told_once(self):
        ended = []
        side = Sidecar([{"id": "1", "state": "running"}])
        q = dubbing.DubQueue(side, lambda f: f(), on_end=ended.append)
        q.refresh()
        side.jobs[0]["state"] = "done"
        q.poll()
        q.poll()
        q.refresh()
        self.assertEqual([j["id"] for j in ended], ["1"])


if __name__ == "__main__":
    unittest.main()
