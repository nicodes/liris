import json
import os
import sys
import tempfile
import unittest
from html.parser import HTMLParser
from pathlib import Path


sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "docs-src"))
import commands
import reference


class ParsedPage(HTMLParser):
    def __init__(self, markup):
        super().__init__()
        self.ids = []
        self.links = []
        self.search = []
        self.details = []
        self.feed(markup)

    def handle_starttag(self, tag, attributes):
        attrs = dict(attributes)
        if "id" in attrs:
            self.ids.append(attrs["id"])
        if tag == "a" and "href" in attrs:
            self.links.append(attrs["href"])
        if "data-filter-item" in attrs:
            self.search.append(attrs["data-search"])
        if tag == "details" and "data-command" in attrs:
            self.details.append(attrs["id"])


class ReferenceTests(unittest.TestCase):
    def test_filter_supports_shared_guides_and_escapes_input(self):
        markup = reference.filters(["shared", "draw"], "guides", 'Find "guides" <here>')
        self.assertIn('<option value="shared">Shared</option>', markup)
        self.assertIn('<option value="draw">Draw</option>', markup)
        self.assertIn('aria-label="Search guides" hidden', markup)
        self.assertIn('placeholder="Find &quot;guides&quot; &lt;here&gt;"', markup)

    def test_static_links_and_escaped_help(self):
        entry = {
            "workspace": "draw",
            "verb": "create",
            "summary": "Create a <shape>.",
            "usage": "liris draw create FILE --style SVG",
            "examples": ["liris draw create art.json --style '<svg>&</svg>'"],
            "arguments": [],
            "options": [{"name": "--style", "type": "SVG", "required": True, "default": "<style>"}],
            "read_only": False,
            "revision_guard": "required",
            "description": {"behavior": "Create a <shape>. Saves the shape & style."},
        }
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)
            topics = {("draw", "create"): [("../../guides/demo/#create", "Lines & paths")]}
            pages = reference.render(output, [entry], topics)
            raw = json.loads((output / "commands" / "draw.json").read_text(encoding="utf-8"))

        index = ParsedPage(pages["commands"])
        self.assertIn("draw/#create", index.links)
        self.assertIn("art.json", index.search[0])
        self.assertIn("--style", index.search[0])
        detail = pages["commands/draw"]
        self.assertIn("../?workspace=draw", ParsedPage(detail).links)
        self.assertIn('<details id="create" class="command-detail" data-command>', detail)
        self.assertIn("liris draw describe create", detail)
        self.assertIn('href="../../guides/demo/#create">Lines &amp; paths</a>', detail)
        self.assertIn('href="../draw.json" data-catalog download', detail)
        self.assertIn("&lt;svg&gt;&amp;&lt;/svg&gt;", detail)
        self.assertIn("Saves the shape &amp; style.", detail)
        self.assertEqual(raw, [entry])

    @unittest.skipUnless(os.environ.get("LIRIS_DOCS_BINARY"), "set LIRIS_DOCS_BINARY to check the CLI reference")
    def test_current_cli_has_one_unique_link_per_command(self):
        rows = commands.catalog(Path(os.environ["LIRIS_DOCS_BINARY"]))
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory)
            pages = reference.render(output, rows)
            index = ParsedPage(pages["commands"])
            self.assertEqual(len(index.search), len(rows))
            self.assertEqual(len(index.ids), len(set(index.ids)))
            index_links = set(index.links)
            self.assertEqual(len(pages), len(commands.WORKSPACES) + 1)
            for workspace in commands.WORKSPACES:
                with self.subTest(workspace=workspace):
                    page = ParsedPage(pages[f"commands/{workspace}"])
                    expected = [entry for entry in rows if entry["workspace"] == workspace]
                    self.assertEqual(page.details, [entry["verb"] for entry in expected])
                    self.assertEqual(len(page.ids), len(set(page.ids)))
                    self.assertTrue({f"{workspace}/#{entry['verb']}" for entry in expected} <= index_links)
                    self.assertEqual(
                        expected,
                        json.loads((output / "commands" / f"{workspace}.json").read_text(encoding="utf-8")),
                    )


if __name__ == "__main__":
    unittest.main()
