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
        self.output = self.root / "docs"
        self.pages = {"index.html": "<h1>First version</h1>", "assets/old.css": ""}
        generator = patch.object(build, "generate", side_effect=self.render)
        generator.start()
        self.addCleanup(generator.stop)

    def render(self, root, binary, target):
        self.assertEqual(root, self.root)
        self.assertEqual(binary, self.binary)
        for name, content in {".nojekyll": "", **self.pages}.items():
            path = target / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")

    def test_build_checks_and_updates_owned_files(self):
        build.build(self.root, self.binary)
        self.assertEqual((self.output / "index.html").stat().st_mode & 0o777, 0o644)
        build.build(self.root, self.binary, check=True)

        unrelated = self.write("docs/assets/keep.txt", "Leave this file.")
        self.pages = {"index.html": "<h1>Second version</h1>"}
        build.build(self.root, self.binary)
        self.assertEqual((self.output / "index.html").read_text(), self.pages["index.html"])
        self.assertFalse((self.output / "assets/old.css").exists())
        self.assertEqual(unrelated.read_text(), "Leave this file.")
        with self.assertRaisesRegex(ValueError, r"unexpected docs/assets/keep\.txt"):
            build.build(self.root, self.binary, check=True)
        self.assertEqual(unrelated.read_text(), "Leave this file.")

    def test_checks_report_drift_without_updating_local_files(self):
        build.build(self.root, self.binary)
        updated = self.write("docs/index.html", "<h1>Local edit</h1>")
        (self.output / "assets/old.css").unlink()
        with self.assertRaises(ValueError) as failure:
            build.build(self.root, self.binary, check=True)
        self.assertIn("changed docs/index.html", str(failure.exception))
        self.assertIn("missing docs/assets/old.css", str(failure.exception))
        self.assertEqual(updated.read_text(), "<h1>Local edit</h1>")

    def test_check_respects_checkout_permissions_and_reports_executable_changes(self):
        build.build(self.root, self.binary)
        page = self.output / "index.html"
        page.chmod(0o664)
        build.build(self.root, self.binary, check=True)
        self.assertEqual(page.stat().st_mode & 0o777, 0o664)
        page.chmod(0o755)
        with self.assertRaisesRegex(ValueError, "index.html is executable"):
            build.build(self.root, self.binary, check=True)

    def test_conflicting_files_and_symlinks_abort_before_writes(self):
        page = self.write("docs/index.html", "existing unrelated index")
        outside = self.write("outside/old.css", "keep this")
        (self.output / "assets").symlink_to(outside.parent, target_is_directory=True)

        with self.assertRaises(ValueError) as failure:
            build.build(self.root, self.binary)
        self.assertIn("docs/index.html is unrelated or has local edits", str(failure.exception))
        self.assertIn("docs/assets blocks the generated path docs/assets/old.css", str(failure.exception))
        self.assertEqual(page.read_text(), "existing unrelated index")
        self.assertEqual(outside.read_text(), "keep this")
        self.assertFalse((self.output / ".nojekyll").exists())

    def test_refuses_to_replace_a_generated_file_with_unpublished_edits(self):
        build.build(self.root, self.binary)
        page = self.write("docs/index.html", "current edit")
        self.pages["index.html"] = "<h1>Next version</h1>"
        self.pages["new.html"] = "<h1>New page</h1>"
        with self.assertRaisesRegex(ValueError, r"docs/index\.html is unrelated or has local edits"):
            build.build(self.root, self.binary)
        self.assertEqual(page.read_text(), "current edit")
        self.assertFalse((self.output / "new.html").exists())

    def test_invalid_staged_output_leaves_previous_docs_intact(self):
        build.build(self.root, self.binary)
        self.pages["index.html"] = '<a href="missing.html">Broken</a>'
        with self.assertRaisesRegex(ValueError, r"missing local target missing\.html"):
            build.build(self.root, self.binary)
        self.assertEqual((self.output / "index.html").read_text(), "<h1>First version</h1>")

    def test_mid_publish_failure_restores_the_previous_site(self):
        build.build(self.root, self.binary)
        initial = self.pages.copy()
        manifest = (self.output / build.MANIFEST).read_bytes()
        outside = self.write("outside.txt", "Leave this file.")
        link = self.output / "unrelated-link"
        link.symlink_to(outside)
        original_publish = build.publish_file

        def fail_on_index(source, target):
            if target.name == "index.html":
                self.assertTrue((self.output / "assets" / "new.css").is_file())
                raise OSError("simulated write failure")
            original_publish(source, target)

        self.pages = {"assets/new.css": "a {}", "index.html": "<h1>Second version</h1>"}
        with patch.object(build, "publish_file", side_effect=fail_on_index):
            with self.assertRaisesRegex(OSError, "simulated write failure"):
                build.build(self.root, self.binary)

        self.assertTrue(link.is_symlink())
        self.assertEqual(outside.read_text(), "Leave this file.")
        self.assertEqual((self.output / build.MANIFEST).read_bytes(), manifest)
        self.assertFalse((self.output / "assets" / "new.css").exists())
        link.unlink()
        self.pages = initial
        build.build(self.root, self.binary, check=True)

        self.pages = {"assets/new.css": "b {}", "index.html": "<h1>Third version</h1>"}
        build.build(self.root, self.binary)
        build.build(self.root, self.binary, check=True)

    def test_manifest_failure_restores_replaced_and_removed_files(self):
        self.pages["assets/old.css"] = "a {}"
        build.build(self.root, self.binary)
        initial = self.pages.copy()
        manifest = (self.output / build.MANIFEST).read_bytes()
        original_publish = build.publish_file

        def fail_on_manifest(source, target):
            if target.name == build.MANIFEST:
                self.assertFalse((self.output / "assets").exists())
                self.assertEqual((self.output / "index.html").read_text(), "<h1>Second version</h1>")
                raise OSError("simulated manifest failure")
            original_publish(source, target)

        self.pages = {"new/guide/index.html": "<h1>New guide</h1>", "index.html": "<h1>Second version</h1>"}
        with patch.object(build, "publish_file", side_effect=fail_on_manifest):
            with self.assertRaisesRegex(OSError, "simulated manifest failure"):
                build.build(self.root, self.binary)

        self.assertEqual((self.output / build.MANIFEST).read_bytes(), manifest)
        self.pages = initial
        build.build(self.root, self.binary, check=True)

    def test_failed_initial_publication_removes_its_new_tree(self):
        original_publish = build.publish_file

        def fail_on_index(source, target):
            if target.name == "index.html":
                self.assertTrue((self.output / ".nojekyll").is_file())
                raise OSError("simulated first publication failure")
            original_publish(source, target)

        with patch.object(build, "publish_file", side_effect=fail_on_index):
            with self.assertRaisesRegex(OSError, "simulated first publication failure"):
                build.build(self.root, self.binary)
        self.assertFalse(self.output.exists())
        build.build(self.root, self.binary)
        build.build(self.root, self.binary, check=True)

    def test_active_publication_blocks_another_publisher(self):
        build.build(self.root, self.binary)
        with build.publication(self.output):
            with self.assertRaisesRegex(ValueError, "Check for an active publication"):
                build.build(self.root, self.binary)
        build.build(self.root, self.binary, check=True)


class GeneratorTests(Fixture):
    def test_supplies_data_to_the_website_and_creates_nojekyll_marker(self):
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
        self.assertTrue((output / ".nojekyll").is_file())


@unittest.skipUnless(os.environ.get("LIRIS_DOCS_BINARY"), "set LIRIS_DOCS_BINARY to verify the real site")
class LiveBuildTests(unittest.TestCase):
    def test_site_builds_from_another_working_directory(self):
        binary = str(Path(os.environ["LIRIS_DOCS_BINARY"]).resolve())
        with TemporaryDirectory() as other_directory:
            run = subprocess.run(
                [sys.executable, str(ROOT / "docs-src/build.py"), "--liris", binary, "--check"],
                cwd=other_directory,
                text=True,
                capture_output=True,
            )
        # The pages in docs/ are built again after a group of merges, so old pages
        # are only a warning. A site that does not build is always an error.
        if run.returncode and run.stderr.startswith("The published docs differ from a fresh build"):
            print(f"::warning title=docs/ is older than its source::{run.stderr.splitlines()[0]}", file=sys.stderr)
            if not os.environ.get("LIRIS_DOCS_STRICT"):
                return
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)


if __name__ == "__main__":
    unittest.main()
