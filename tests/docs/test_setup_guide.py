import json
import os
import re
import shlex
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "docs-src"))
import manual
import setup_guide


class SetupGuideTests(unittest.TestCase):
    def test_lists_every_mise_task_and_links_to_each_section(self):
        source = (ROOT / "mise.toml").read_text(encoding="utf-8")
        configured = [name.strip('"') for name in re.findall(r'^\[tasks\.(.+)\]$', source, re.M)]
        documented = [name for name, _ in setup_guide.TASKS]
        self.assertCountEqual(configured, documented)

        page = setup_guide.render()
        sections = re.findall(r'<section id="([^"]+)"', page)
        self.assertEqual(len(set(sections)), 6)
        for section in sections:
            self.assertIn(f'href="#{section}"', page)

    def test_linked_guide_anchors_exist(self):
        chapters = manual.chapters(ROOT / "README.md")
        references = {chapter["slug"]: {section["slug"] for section in chapter["sections"]} for chapter in chapters}
        links = re.findall(r'href="\.\./guides/([^/]+)/(?:(#[^"]+))?"', setup_guide.render())
        self.assertTrue(links)
        for chapter, anchor in links:
            self.assertIn(chapter, references)
            if anchor:
                self.assertIn(anchor[1:], references[chapter])


@unittest.skipUnless(os.environ.get("LIRIS_DOCS_BINARY"), "set LIRIS_DOCS_BINARY to check the CLI")
class LiveSetupGuideTests(unittest.TestCase):
    def test_cli_help_status_and_project_listing_examples(self):
        binary = Path(os.environ["LIRIS_DOCS_BINARY"]).resolve()
        with TemporaryDirectory() as directory:
            work = Path(directory)
            env = {
                **os.environ,
                "LIRIS_PREFERENCES_FILE": str(work / "preferences.json"),
                **{name: str(work / "unavailable") for name in (
                    "LIRIS_FFMPEG", "LIRIS_FFPROBE", "LIRIS_TESSERACT", "LIRIS_QPDF", "LIRIS_PYHANKO_PYTHON",
                )},
            }

            def run(command):
                args = shlex.split(command)
                self.assertEqual(args[0], "liris")
                return subprocess.run(
                    [binary, *args[1:]], cwd=work, env=env, check=True,
                    text=True, capture_output=True, timeout=15,
                ).stdout

            version, usage, found, listed, verb = [
                run(line) for line in setup_guide.DISCOVERY.splitlines()
            ]
            self.assertTrue(version.startswith("liris "))
            self.assertIn("draw", json.loads(usage)["workspaces"])
            self.assertEqual(json.loads(found)["matches"][0]["command"], "draw render")
            self.assertGreater(json.loads(listed)["count"], 0)
            self.assertEqual(json.loads(verb)["verb"], "render")

            for line in setup_guide.OPTIONAL_TOOLS.splitlines():
                self.assertIsInstance(json.loads(run(line)), dict)
            self.assertIsInstance(json.loads(run("liris org status"))["available"], bool)
            self.assertIn("compare-images", json.loads(run("liris inspect-app --help"))["commands"])
            self.assertIn("host", json.loads(run("liris preferences --help"))["scopes"])

            run("liris draw new alpine.json --width 160 --height 100")
            self.assertIn("alpine", run(setup_guide.STUDIO.splitlines()[0]))


if __name__ == "__main__":
    unittest.main()
