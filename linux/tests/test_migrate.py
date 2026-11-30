from __future__ import annotations

import os
import shutil
import stat
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from katydid.core import support  # noqa: E402
from katydid.core.support import LEGACY, Paths, migrate_legacy  # noqa: E402


class Migrate(unittest.TestCase):
    def setUp(self):
        self.root = tempfile.mkdtemp()
        self.env = {v: os.path.join(self.root, v) for v, _ in support.XDG}
        self.saved = (Paths.dev, Paths.home_override, os.environ.pop("KATYDID_HOME", None))
        Paths.dev, Paths.home_override = False, None

    def tearDown(self):
        Paths.dev, Paths.home_override = self.saved[0], self.saved[1]
        if self.saved[2] is not None:
            os.environ["KATYDID_HOME"] = self.saved[2]
        shutil.rmtree(self.root, ignore_errors=True)

    def put(self, path, text, mode=0o644):
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)
        os.chmod(path, mode)

    def test_old_folders_are_copied_once_and_keys_stay_private(self):
        config, data = self.env["XDG_CONFIG_HOME"], self.env["XDG_DATA_HOME"]
        key = os.path.join(config, LEGACY, "ling-api-key")
        self.put(key, "sk-old", 0o600)
        self.put(os.path.join(config, LEGACY, "settings.json"), "{}")
        self.put(os.path.join(data, LEGACY, "Sessions", "a", "session.json"), "{}")
        self.put(os.path.join(config, "autostart", "com.wquguru.%s.desktop" % LEGACY),
                 "Exec=/home/me/.local/lib/%s/bin/%s --background\n" % (LEGACY, LEGACY))

        moved = migrate_legacy(self.env)

        new_key = os.path.join(config, "katydid", "ling-api-key")
        with open(new_key, encoding="utf-8") as f:
            self.assertEqual("sk-old", f.read())
        self.assertEqual(0o600, stat.S_IMODE(os.stat(new_key).st_mode))
        self.assertTrue(os.path.isfile(key))
        self.assertTrue(os.path.isfile(os.path.join(data, "katydid", "Sessions", "a", "session.json")))
        autostart = os.path.join(config, "autostart", "com.rrimoe.katydid.desktop")
        with open(autostart, encoding="utf-8") as f:
            self.assertEqual("Exec=/home/me/.local/lib/katydid/bin/katydid --background\n", f.read())
        self.assertFalse(os.path.exists(os.path.join(config, "autostart", "com.wquguru.%s.desktop" % LEGACY)))
        self.assertIn(new_key.rsplit(os.sep, 1)[0], moved)

        self.put(new_key, "sk-new", 0o600)
        self.assertEqual([], migrate_legacy(self.env))
        with open(new_key, encoding="utf-8") as f:
            self.assertEqual("sk-new", f.read())

    def test_existing_new_folder_and_home_override_are_left_alone(self):
        config = self.env["XDG_CONFIG_HOME"]
        self.put(os.path.join(config, LEGACY, "settings.json"), '{"old": 1}')
        self.put(os.path.join(config, "katydid", "settings.json"), '{"new": 1}')
        self.assertEqual([], migrate_legacy(self.env))
        with open(os.path.join(config, "katydid", "settings.json"), encoding="utf-8") as f:
            self.assertEqual('{"new": 1}', f.read())

        Paths.home_override = os.path.join(self.root, "home")
        self.put(os.path.join(self.env["XDG_DATA_HOME"], LEGACY, "x"), "")
        self.assertEqual([], migrate_legacy(self.env))
        self.assertFalse(os.path.exists(os.path.join(self.env["XDG_DATA_HOME"], "katydid")))

    def test_dev_build_migrates_the_dev_folders(self):
        Paths.dev = True
        data = self.env["XDG_DATA_HOME"]
        self.put(os.path.join(data, LEGACY + "-dev", "FolderExport.json"), "{}")
        migrate_legacy(self.env)
        self.assertTrue(os.path.isfile(os.path.join(data, "katydid-dev", "FolderExport.json")))
        self.assertFalse(os.path.exists(os.path.join(data, "katydid")))


if __name__ == "__main__":
    unittest.main()
