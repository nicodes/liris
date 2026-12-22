import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "docs-src"))
import alpine


@unittest.skipUnless(os.environ.get("LIRIS_DOCS_BINARY"), "set LIRIS_DOCS_BINARY to check the CLI")
class AlpineExampleTests(unittest.TestCase):
    def test_build_publishes_the_original_project_and_verified_renders(self):
        binary = Path(os.environ["LIRIS_DOCS_BINARY"]).resolve()
        with TemporaryDirectory() as directory:
            root = Path(directory)
            output = root / "site"
            published = output / "examples"
            published.mkdir(parents=True)
            (published / "existing.txt").write_text("Keep this example.", encoding="utf-8")

            logs = alpine.build(binary, output)
            self.assertEqual({key: json.loads(line)["revision"] for key, line in logs.items() if key != "conflict"}, {
                "import": 0, "apply": 1, "render": 1, "undo": 2,
            })
            self.assertTrue(all("\n" not in line and "\r" not in line for line in logs.values()))
            self.assertEqual(json.loads(logs["render"])["output"], "twilight.png")
            self.assertIn("revision conflict", json.loads(logs["conflict"])["error"].lower())
            self.assertEqual({path.name for path in published.iterdir()}, {
                "alpine.svg", "alpine.json", "twilight.json", "alpine.png", "twilight.png", "existing.txt",
            })
            self.assertEqual((published / "existing.txt").read_text(encoding="utf-8"), "Keep this example.")

            for name in ("alpine.svg", "twilight.json"):
                self.assertEqual((published / name).read_bytes(), (alpine.ART / name).read_bytes())

            png_header = b"\x89PNG\r\n\x1a\n"
            original = (published / "alpine.png").read_bytes()
            twilight = (published / "twilight.png").read_bytes()
            self.assertTrue(original.startswith(png_header))
            self.assertTrue(twilight.startswith(png_header))
            self.assertNotEqual(original, twilight)

            subprocess.run(
                [binary, "draw", "import", "alpine.json", published / "alpine.svg"],
                cwd=root,
                check=True,
                capture_output=True,
            )
            self.assertEqual((published / "alpine.json").read_bytes(), (root / "alpine.json").read_bytes())


if __name__ == "__main__":
    unittest.main()
