"""`python -m unittest discover -s tools`: the list and the rules of addon.py."""

import json
import tempfile
import unittest
from pathlib import Path

import addon as tool


class Lists(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.dir = Path(folder.name)

    def crate(self, name, text):
        (self.dir / "addons" / name).mkdir(parents=True)
        (self.dir / "addons" / name / "Cargo.toml").write_text(text, encoding="utf-8")

    def test_the_repository_is_in_order(self):
        tool.addons()
        index = tool.read_index(tool.INDEX.read_text(encoding="utf-8"))
        ids = [e["id"] for e in index["addons"]]
        self.assertEqual(len(ids), len(set(ids)), "every add-on is listed once")

    def test_a_crate_says_its_version_and_the_player_it_needs(self):
        self.crate("one", '[package]\nname = "ump-addon-one"\nversion = "1.0.0"\n[package.metadata.addon]\nplayer = "2.41.0"\n')
        a = tool.addons(self.dir)[0]
        self.assertEqual((a["name"], a["library"], a["player"]), ("one", "ump_addon_one", "2.41.0"))
        self.assertEqual(a["platforms"], list(tool.PLATFORMS))
        self.crate("two", '[package]\nname = "two"\nversion = "1.0.0"\n')
        with self.assertRaisesRegex(tool.Problem, "addons/two.*player"):
            tool.addons(self.dir)

    def test_a_new_version_replaces_the_listed_one(self):
        a = {"name": "one", "version": "1.0.0", "player": "2.41.0", "platforms": ["linux-x64"], "library": "one"}
        index = tool.read_index('{"format": "universal-music-player-addons", "version": 1, "addons": []}')
        for version in ("1.0.0", "1.1.0"):
            a["version"] = version
            self.assertFalse(tool.listed(index, a))
            path = self.dir / tool.file_name(a, "linux-x64")
            path.write_bytes(b"abc")
            path.with_name(path.name + ".json").write_text(json.dumps({"id": "ump.one", "name": "One", "version": version}))
            index = tool.with_entry(index, tool.entry(a, self.dir))
            self.assertTrue(tool.listed(index, a))
        self.assertEqual(len(index["addons"]), 1)
        listed = index["addons"][0]
        self.assertEqual((listed["version"], listed["player"], listed["api"]), ("1.1.0", "2.41.0", 1))
        file = listed["files"]["linux-x64"]
        self.assertEqual(file["url"], f"https://github.com/{tool.REPOSITORY}/releases/download/one-v1.1.0/one-1.1.0-linux-x64.so")
        self.assertEqual((file["size"], file["sha256"][:8]), (3, "ba7816bf"))

    def test_a_description_must_match_the_crate(self):
        a = {"name": "one", "version": "1.0.0"}
        tool.check_info(a, {"id": "ump.one", "name": "One", "version": "1.0.0"})
        for bad in ({"id": "Bad Id", "name": "x", "version": "1.0.0"}, {"id": "a", "name": "", "version": "1.0.0"},
                    {"id": "a", "name": "x", "version": "1.0"}):
            with self.assertRaises(tool.Problem):
                tool.check_info(a, bad)


if __name__ == "__main__":
    unittest.main()
