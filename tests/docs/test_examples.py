import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
import wave


ROOT = Path(__file__).resolve().parents[2]
SOURCES = ROOT / "docs-src"
sys.path.insert(0, str(SOURCES))
import examples


INSPECTIONS = {
    "canvas": "read-stories",
    "draw": "inspect",
    "photo": "inspect",
    "video": "read-motion",
    "audio": "inspect",
    "sculpt": "read-geometry",
    "docs": "slides",
}


class RecipeTests(unittest.TestCase):
    def test_all_workspace_recipes_are_valid_shell(self):
        recipes = sorted((SOURCES / "examples").glob("*.sh"))
        self.assertCountEqual([recipe.stem for recipe in recipes], INSPECTIONS)
        for recipe in recipes:
            with self.subTest(workspace=recipe.stem):
                commands = recipe.read_text(encoding="utf-8")
                self.assertIn(f"liris {recipe.stem} new {recipe.stem}.json", commands)
                check = subprocess.run(["/bin/sh", "-n"], input=commands, text=True, capture_output=True)
                self.assertEqual(check.returncode, 0, check.stderr)


@unittest.skipUnless(os.environ.get("LIRIS_DOCS_BINARY"), "set LIRIS_DOCS_BINARY to replay the examples")
class LiveExampleTests(unittest.TestCase):
    def test_downloads_match_replayed_recipes_and_open_in_isolation(self):
        binary = Path(os.environ["LIRIS_DOCS_BINARY"]).resolve()
        with TemporaryDirectory() as temporary:
            root = Path(temporary)
            published = root / "published"
            cards = examples.build(binary, published)
            self.assertEqual([card["workspace"] for card in cards], list(INSPECTIONS))

            bin_dir = root / "bin"
            bin_dir.mkdir()
            (bin_dir / "liris").symlink_to(binary)
            env = {**os.environ, "PATH": str(bin_dir) + os.pathsep + os.defpath}
            for card in cards:
                workspace = card["workspace"]
                with self.subTest(workspace=workspace):
                    self.assert_example(root, published, card, binary, env)

    def assert_example(self, root, published, card, binary, env):
        workspace = card["workspace"]
        replay = root / workspace
        replay.mkdir()
        result = subprocess.run(
            ["/bin/sh", "-e"], input=card["commands"] + "\n", cwd=replay, env=env,
            text=True, capture_output=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        receipt = json.loads(result.stdout.splitlines()[-1])
        self.assertEqual(receipt, json.loads(card["result"]))

        project = published / card["project"]
        original = project.read_bytes()
        self.assertEqual(project.name, f"{workspace}.json")
        self.assertEqual(original, (replay / project.name).read_bytes())
        self.assertIsInstance(json.loads(original), dict)
        self.assertNotIn(os.fsencode(root), original)

        preview = published / card["preview"]
        preview_bytes = preview.read_bytes()
        if workspace == "video":
            self.assertTrue(preview_bytes.startswith(b"GIF89a"))
            self.assertGreater(receipt["frames"], 1)
        else:
            self.assertTrue(preview_bytes.startswith(b"\x89PNG\r\n\x1a\n"))
        self.assertTrue(card["alt"].strip())

        if workspace == "audio":
            sound = published / card["sound"]
            self.assertEqual(receipt["output"], sound.name)
            self.assertEqual(receipt["bytes"], sound.stat().st_size)
            self.assertEqual(sound.read_bytes(), (replay / sound.name).read_bytes())
            with wave.open(str(sound), "rb") as audio:
                self.assertEqual(audio.getnchannels(), 2)
                self.assertEqual(audio.getsampwidth(), 2)
                self.assertGreater(audio.getnframes(), 0)
        else:
            self.assertNotIn("sound", card)
            self.assertEqual(receipt["output"], preview.name)
            self.assertEqual(receipt["bytes"], len(preview_bytes))
            self.assertEqual(preview_bytes, (replay / preview.name).read_bytes())

        isolated = replay / "isolated"
        isolated.mkdir()
        copy = isolated / "download.json"
        shutil.copyfile(project, copy)
        inspected = subprocess.run(
            [binary, workspace, INSPECTIONS[workspace], copy.name], cwd=isolated,
            text=True, capture_output=True,
        )
        self.assertEqual(inspected.returncode, 0, inspected.stderr)
        self.assertIsInstance(json.loads(inspected.stdout), dict)
        self.assertEqual(copy.read_bytes(), original)
        self.assertEqual(project.read_bytes(), original)


if __name__ == "__main__":
    unittest.main()
