"""`python -m unittest discover -s tools`: the list and the rules of addon.py."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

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
        self.assertEqual(a["platforms"], list(tool.COMPUTERS))
        self.crate("two", '[package]\nname = "two"\nversion = "1.0.0"\n')
        with self.assertRaisesRegex(tool.Problem, "addons/two.*player"):
            tool.addons(self.dir)

    def test_the_phone_has_a_version_of_its_own(self):
        text = '[package]\nname = "one"\nversion = "1.0.0"\n[package.metadata.addon]\nplayer = "2.41.0"\nplatforms = ["linux-x64"]\n'
        self.crate("one", text + 'phone = "1.17.0"\n')
        a = tool.addons(self.dir)[0]
        self.assertEqual((a["platforms"], a["package"]), (["linux-x64", "android-arm64"], "one"))
        for platform in a["platforms"]:
            path = self.dir / tool.file_name(a, platform)
            path.write_bytes(b"abc")
            path.with_name(path.name + ".json").write_text('{"id": "ump.one", "name": "One", "version": "1.0.0", "description": "It."}')
        new = tool.entry(a, self.dir)
        self.assertEqual(list(new["files"]), ["linux-x64", "android-arm64 1.17.0"])
        self.assertTrue(new["files"]["android-arm64 1.17.0"]["url"].endswith("/one-v1.0.0/one-1.0.0-android-arm64.so"))
        self.assertIn("2.41.0 or newer (on Android the app 1.17.0 or newer).", tool.notes(a, new))
        # the list of platforms is for computers, and a version is one
        for wrong in (text.replace("linux-x64", "android-arm64"), text + 'phone = "yes"\n'):
            (self.dir / "addons" / "one" / "Cargo.toml").write_text(wrong, encoding="utf-8")
            with self.assertRaises(tool.Problem):
                tool.addons(self.dir)

    def test_a_file_for_the_phone_runs_on_every_phone(self):
        def told(machine="AArch64", needs="libaaudio.so", step="0x4000"):
            return (f"  Machine:                           {machine}\n"
                    f"  LOAD           0x000000 0x0000000000000000 0x0000000000000000 0x4b5a10 0x4b5a10 R   {step}\n"
                    f"  LOAD           0x4b8000 0x00000000004bc000 0x00000000004bc000 0x19d2f0 0x19d2f0 R E 0x4000\n"
                    f" 0x0000000000000001 (NEEDED)             Shared library: [{needs}]\n"
                    f" 0x0000000000000001 (NEEDED)             Shared library: [libc.so]\n")
        path = Path("one.so")
        with mock.patch.object(tool, "output_of", return_value=told()):
            tool.check_system(path, "android-arm64")
        for wrong, why in ((told(machine="Advanced Micro Devices X86-64"), "processor"), (told(needs="libc++_shared.so"), r"libc\+\+_shared"),
                           (told(step="0x1000"), "16 KB")):
            with mock.patch.object(tool, "output_of", return_value=wrong), self.assertRaisesRegex(tool.Problem, why):
                tool.check_system(path, "android-arm64")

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
