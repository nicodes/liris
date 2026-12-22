import json
import re
import sys
import unittest
from html import unescape
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch


REPOSITORY = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPOSITORY / "docs-src"))
import manual


README_HEADING = re.compile(r"^#{2,3} ([^\n]+)$", re.M)
README_EXAMPLE = re.compile(r"^```([^\n]*)\n(.*?)^```$", re.M | re.S)
HTML_EXAMPLE = re.compile(r'<pre><code(?: class="language-([^"]*)")?>(.*?)</code></pre>', re.S)


class PublishedManualTests(unittest.TestCase):
    def test_shortcuts_close_at_the_first_pair_of_stars(self):
        self.assertEqual(
            manual.inline("**0** to fit or **Shift+0**, **P** for Brush or **E**", {}),
            "<strong>0</strong> to fit or <strong>Shift+0</strong>, "
            "<strong>P</strong> for Brush or <strong>E</strong>",
        )

    def test_every_readme_heading_and_code_block_survives_in_its_section(self):
        path = REPOSITORY / "README.md"
        source = path.read_text(encoding="utf-8")
        prose = README_EXAMPLE.sub(lambda match: re.sub(r"[^\n]", " ", match[0]), source)
        headings = list(README_HEADING.finditer(prose))
        chapters = manual.chapters(path)
        sections = [section for chapter in chapters for section in chapter["sections"]]
        index = {section["title"]: section for section in sections}
        self.assertCountEqual([heading[1] for heading in headings], [section["title"] for section in sections])
        self.assertEqual(len(sections), len({section["slug"] for section in sections}))
        self.assertEqual(set(manual.WORKSPACES), {chapter["workspace"] for chapter in chapters})

        for i, heading in enumerate(headings):
            after = headings[i + 1].start() if i + 1 < len(headings) else len(source)
            section = index[heading[1]]
            with self.subTest(section=heading[1]):
                self.assertEqual(section["line"], source.count("\n", 0, heading.start()) + 1)
                expected = README_EXAMPLE.findall(source[heading.end():after])
                examples = [(language, unescape(code)) for language, code in HTML_EXAMPLE.findall(section["html"])]
                self.assertEqual(expected, examples)
                self.assertTrue(section["html"].startswith(("<p>", "<pre>", "<table>", "<ul>", "<ol>")))
                self.assertTrue(section["summary"])
                self.assertLessEqual(len(section["summary"]), 180)
                self.assertNotIn("Generated from private documentation source", section["html"])

    def test_readme_task_prerequisites_are_linked(self):
        sections = {
            section["title"]: section["html"]
            for chapter in manual.chapters(REPOSITORY / "README.md")
            for section in chapter["sections"]
        }
        self.assertIn(
            '<a href="../start-with-liris/#getting-started">creating the example project</a>',
            sections["Open Studio"],
        )
        self.assertIn(
            '<a href="../animation-files/#export-an-animation">the four numbered frames exported above</a>',
            sections["Place a PNG sequence in Video"],
        )


class ManualFixtureTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.readme = Path(temp.name) / "README.md"
        self.topics = Path(temp.name) / "manual.json"
        context = patch.object(manual, "TOPICS", self.topics)
        context.start()
        self.addCleanup(context.stop)

    def fixture(self, content, sections):
        self.readme.write_bytes(content.encode("utf-8"))
        data = [
            {"slug": "setup", "title": "Setup", "workspace": "shared", "sections": sections},
        ]
        self.topics.write_text(json.dumps(data), encoding="utf-8")

    def test_formats_prose_and_preserves_the_original_code_bytes(self):
        code = '\r\n## A shell comment\r\nprintf "%s\u2028%s" "<&amp;>"   \r\n'
        self.fixture(
            '# Liris\r\n\r\n## Build it\r\n\r\n'
            'Use **Build**, *then* `echo "<&>"` and [open the next task](#verify-it).\r\n\r\n'
            '- Run `mise run setup`.\r\n- See [scripts](./scripts/build.sh).\r\n\r\n'
            '| Setting | Value |\r\n| --- | ---: |\r\n| Count | `12` |\r\n\r\n'
            '```sh\r\n' + code + '```\r\n\r\n'
            '### Verify it\r\n\r\n3. Retrieve the result.\r\n4. Check the output.\r\n',
            ["Build it", "Verify it"],
        )
        first, second = manual.chapters(self.readme)[0]["sections"]
        self.assertIn('<strong>Build</strong>, <em>then</em> <code>echo &quot;&lt;&amp;&gt;&quot;</code>', first["html"])
        self.assertIn('<a href="../setup/#verify-it">open the next task</a>', first["html"])
        self.assertIn('<ul><li>Run <code>mise run setup</code>.</li>', first["html"])
        self.assertIn('<a href="https://github.com/nicodes/liris/blob/main/scripts/build.sh">scripts</a>', first["html"])
        self.assertIn('<table><thead><tr><th scope="col">Setting</th>', first["html"])
        self.assertIn('<td class="align-right"><code>12</code></td>', first["html"])
        self.assertEqual([("sh", code)], [
            (language, unescape(text)) for language, text in HTML_EXAMPLE.findall(first["html"])
        ])
        self.assertEqual(first["summary"], 'Use Build, then echo "<&>" and open the next task.')
        self.assertEqual(second["html"], '<ol start="3"><li>Retrieve the result.</li><li>Check the output.</li></ol>')

    def test_unclassified_heading_fails_the_build(self):
        self.fixture("## Build it\n\n### Check a new option\n", ["Build it"])
        with self.assertRaisesRegex(ValueError, "Unclassified README heading: Check a new option"):
            manual.chapters(self.readme)

    def test_renamed_heading_identifies_the_old_and_new_name(self):
        self.fixture("## Compile the editor\n", ["Build it"])
        with self.assertRaisesRegex(ValueError, r"(?s)Unclassified README heading: Compile the editor.*Unknown heading in manual.json: Build it"):
            manual.chapters(self.readme)

    def test_duplicate_heading_fails_with_both_locations(self):
        self.fixture("## Build it\n\n### Build it\n", ["Build it"])
        with self.assertRaisesRegex(ValueError, "Duplicate README heading at lines 1 and 3: Build it"):
            manual.chapters(self.readme)

    def test_duplicate_assignment_fails_the_build(self):
        self.fixture("## Build it\n", ["Build it", "Build it"])
        with self.assertRaisesRegex(ValueError, "Duplicate manual assignment: Build it"):
            manual.chapters(self.readme)

    def test_anchor_collision_fails_the_build(self):
        self.fixture("## Open GLB\n\n### Open GLB!\n", ["Open GLB", "Open GLB!"])
        with self.assertRaisesRegex(ValueError, "duplicate README section anchor: Open GLB!"):
            manual.chapters(self.readme)

    def test_unknown_local_fragment_fails_the_build(self):
        self.fixture("## Build it\n\nSee [the test](README.md#missing-test).\n", ["Build it"])
        with self.assertRaisesRegex(ValueError, "Unknown README heading link: README.md#missing-test"):
            manual.chapters(self.readme)

    def test_unclosed_code_fence_fails_the_build(self):
        self.fixture("## Build it\n\n```sh\nprintf hello\n", ["Build it"])
        with self.assertRaisesRegex(ValueError, "Unclosed README code fence at line 3"):
            manual.chapters(self.readme)


if __name__ == "__main__":
    unittest.main()
