import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from types import SimpleNamespace
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "docs-src"))
import build
import verify


class Fixture(unittest.TestCase):
    def setUp(self):
        temporary = TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        return path


class LinkTests(Fixture):
    def test_pages_links_fragments_and_assets(self):
        self.write("index.html", """<html>
            <link rel="stylesheet" href="/liris/assets/main.css">
            <a href="guide/#step%3Atwo">Guide</a>
            <a href="guide?layout=test#examples">Examples</a>
            <script src="assets/site.js"></script>
            <img srcset="assets/cover.png, data:image/png;base64,ABC 2x" src="assets/cover.png">
            <video poster="assets/cover.png"></video>
            <style>body { background: url('assets/cover.png'); }</style>
            <svg><use href="assets/icons.svg#check"></use></svg>
            <a href="https://example.test/far-away#out">External</a>
            <a href="http://localhost:8080/">Local Studio</a>
            <a href="mailto:hello@example.test">Mail</a>
            <code>./.artifacts/build/liris</code>
            <code>$PWD/.artifacts/build/liris</code>
        </html>""")
        self.write("guide/index.html", """<h1 id="step:two">Guide</h1>
            <a name="examples"></a>
            <a href="/liris/">Home</a>
            <a href="../assets/another%20cover.png" download>Download</a>
            <div style="background: url('../assets/cover.png')"></div>
        """)
        self.write("assets/site.js", "")
        self.write("assets/cover.png", "")
        self.write("assets/another cover.png", "")
        self.write("assets/icons.svg", '<svg><symbol id="check"></symbol></svg>')
        self.write("assets/main.css", """@import "colors.css";
            /* url(missing.png) */
            a::after { content: "url(missing.png)"; }
            body { background-image: url(cover.png); }
        """)
        self.write("assets/colors.css", "")
        verify.check(self.root)

    def test_reports_broken_links_anchors_assets_and_private_references_together(self):
        self.write("index.html", """<h1 id="repeat">Title</h1>
<a id="repeat" href="guide/#missing">Guide</a>
<a href="/missing-root">Wrong root</a>
<a href="lost/">Missing directory</a>
<img srcset="assets/good.png 1x, assets/bad.png 2x">
<style>body { background: url('missing.png'); }</style>
""")
        self.write("guide/index.html", '<h1 id="present">Guide</h1>')
        self.write("assets/good.png", "")
        self.write("catalog.json", '{"origin":"/home/example/Work/checkout"}')
        with self.assertRaises(ValueError) as failure:
            verify.check(self.root)
        message = str(failure.exception)
        self.assertIn("index.html:2: duplicate anchor 'repeat'", message)
        self.assertIn("missing anchor 'missing' in guide/index.html", message)
        self.assertIn("index.html:3:", message)
        self.assertIn("local path is outside /liris/", message)
        self.assertIn("missing local target lost/", message)
        self.assertIn("missing local target assets/bad.png", message)
        self.assertIn("index.html:6: CSS url='missing.png'", message)
        self.assertIn("catalog.json:1: contains a local home directory", message)
        self.assertNotIn("/home/example", message)


class BuildTests(Fixture):
    def setUp(self):
        super().setUp()
        self.binary = self.write("liris", "#!/bin/sh\n")
        self.binary.chmod(0o755)
        self.site = self.root / build.SITE
        self.pages = {"index.html": "<h1>First version</h1>", "assets/old.css": ""}
        generator = patch.object(build, "generate", side_effect=self.render)
        generator.start()
        self.addCleanup(generator.stop)

    def render(self, root, binary, target):
        self.assertEqual((root, binary), (self.root, self.binary))
        for name, content in self.pages.items():
            path = target / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")

    def test_each_build_replaces_the_whole_site(self):
        self.assertEqual(build.build(self.root, self.binary), self.site)
        self.pages = {"index.html": "<h1>Second version</h1>"}
        build.build(self.root, self.binary)
        self.assertEqual((self.site / "index.html").read_text(), "<h1>Second version</h1>")
        self.assertFalse((self.site / "assets").exists())
        self.assertEqual([path.name for path in self.site.parent.iterdir()], ["site"])

    def test_a_broken_build_leaves_the_last_site_in_place(self):
        build.build(self.root, self.binary)
        self.pages["index.html"] = '<a href="missing.html">Broken</a>'
        with self.assertRaisesRegex(ValueError, r"missing local target missing\.html"):
            build.build(self.root, self.binary)
        self.pages = {"guide.html": "<h1>No start page</h1>"}
        with self.assertRaisesRegex(ValueError, r"index\.html is missing"):
            build.build(self.root, self.binary)
        self.assertEqual((self.site / "index.html").read_text(), "<h1>First version</h1>")
        self.assertEqual([path.name for path in self.site.parent.iterdir()], ["site"])


class GeneratorTests(Fixture):
    def test_supplies_data_to_the_website(self):
        binary = self.write("liris", "")
        output = self.root / "staging"
        output.mkdir()
        rows, chapters, cards = ["catalog"], ["manual"], ["examples"]

        def render(path, cli, command_rows, manual_chapters, example_cards):
            self.assertEqual((path, cli), (output, binary))
            self.assertEqual((command_rows, manual_chapters, example_cards), (rows, chapters, cards))
            self.write("staging/index.html", "<h1>Liris</h1>")

        modules = {
            "commands": SimpleNamespace(catalog=lambda path: rows if path == binary else []),
            "manual": SimpleNamespace(
                chapters=lambda path: chapters if path == self.root / "README.md" else []
            ),
            "examples": SimpleNamespace(
                build=lambda path, target: cards if (path, target) == (binary, output) else []
            ),
            "website": SimpleNamespace(render=render),
        }
        with patch.dict(sys.modules, modules):
            build.generate(self.root, binary, output)
        self.assertTrue((output / "index.html").is_file())


@unittest.skipUnless(os.environ.get("LIRIS_DOCS_BINARY"), "set LIRIS_DOCS_BINARY to verify the real site")
class LiveBuildTests(unittest.TestCase):
    def test_site_builds_from_another_working_directory(self):
        binary = str(Path(os.environ["LIRIS_DOCS_BINARY"]).resolve())
        with TemporaryDirectory() as other_directory:
            run = subprocess.run(
                [sys.executable, str(ROOT / "docs-src/build.py"), "--liris", binary],
                cwd=other_directory,
                text=True,
                capture_output=True,
            )
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
