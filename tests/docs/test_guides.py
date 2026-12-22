import re
import sys
import unittest
from html import escape, unescape
from html.parser import HTMLParser
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "docs-src"))
import guides
import manual


class GuideMarkup(HTMLParser):
    def __init__(self, source):
        super().__init__()
        self.tags = []
        self.feed(source)

    def handle_starttag(self, tag, attrs):
        self.tags.append((tag, dict(attrs)))

    @property
    def ids(self):
        return [attrs["id"] for _, attrs in self.tags if "id" in attrs]

    @property
    def hrefs(self):
        return [attrs["href"] for tag, attrs in self.tags if tag == "a" and "href" in attrs]


class GuideTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.chapters = manual.chapters(ROOT / "README.md")
        cls.pages = guides.render(cls.chapters)

    def test_directory_contains_every_topic_with_workspace_search_data(self):
        directory = GuideMarkup(self.pages["guides"])
        expected_topics = {
            f'{chapter["slug"]}/#{section["slug"]}'
            for chapter in self.chapters for section in chapter["sections"]
        }
        actual_topics = [href for href in directory.hrefs if "/#" in href]
        self.assertCountEqual(actual_topics, expected_topics)
        self.assertEqual([name for name in directory.ids if name in guides.WORKSPACES], list(guides.WORKSPACES))
        items = [attrs for _, attrs in directory.tags if "data-filter-item" in attrs]
        self.assertEqual(len(items), len(expected_topics))
        searchable = [
            attrs for attrs in items
            if attrs["data-workspace"] == "shared" and "Start with Liris" in attrs["data-search"]
        ]
        self.assertTrue(any("draw describe" in attrs["data-search"] and "--if-revision" in attrs["data-search"] for attrs in searchable))

    def test_chapter_contains_every_permalink_source_and_copyable_example(self):
        for chapter in self.chapters:
            with self.subTest(chapter=chapter["slug"]):
                body = self.pages[f'guides/{chapter["slug"]}']
                markup = GuideMarkup(body)
                examples = []
                for section in chapter["sections"]:
                    slug = section["slug"]
                    self.assertIn(slug, markup.ids)
                    self.assertEqual(markup.hrefs.count(f"#{slug}"), 2)
                    self.assertIn(f'https://github.com/nicodes/liris/blob/main/README.md#L{section["line"]}', markup.hrefs)
                    examples.extend(
                        (language or "text", unescape(code))
                        for language, code in guides.CODE_BLOCK.findall(section["html"])
                    )
                actual = [
                    (language, unescape(code))
                    for language, code in re.findall(r'<pre tabindex="0"><code class="language-([^"]+)">(.*?)</code></pre>', body, re.S)
                ]
                self.assertEqual(examples, actual)
                self.assertEqual(sum("data-copy" in attrs for _, attrs in markup.tags), len(examples))

    def test_guide_navigation_stays_within_workspaces(self):
        first_draw = GuideMarkup(self.pages["guides/import-and-move-artwork"])
        self.assertIn("../#draw", first_draw.hrefs)
        self.assertIn("../../workspaces/draw/", first_draw.hrefs)
        self.assertIn("../../commands/?workspace=draw", first_draw.hrefs)
        self.assertIn("../paths-and-shapes/", first_draw.hrefs)
        self.assertNotIn("../local-app-inspection/", first_draw.hrefs)

        first_shared = GuideMarkup(self.pages["guides/start-with-liris"])
        self.assertIn("../../start/", first_shared.hrefs)
        self.assertIn("../../commands/", first_shared.hrefs)

    def test_guide_escapes_titles_and_keeps_tables_scrollable(self):
        title = "Read <SVG> & reuse it"
        code = 'printf "<&lt;>"  \n'
        section = {
            "title": title, "slug": "svg", "summary": "Use this command.",
            "html": '<table><tr><td>SVG</td></tr></table>'
                    f'<pre><code class="language-sh">{escape(code)}</code></pre>',
            "line": 12,
        }
        chapter = {"title": title, "slug": "read-svg", "workspace": "draw", "sections": [section]}
        pages = guides.render([chapter])
        self.assertIn('<h1>Read &lt;SVG&gt; &amp; reuse it</h1>', pages["guides/read-svg"])
        self.assertIn('<div class="table-wrap"><table>', pages["guides/read-svg"])
        self.assertIn(escape(code, quote=False), pages["guides/read-svg"])
        self.assertIn('read-svg/#svg', GuideMarkup(pages["guides"]).hrefs)

    def test_related_topics_prioritize_sections_named_for_the_command(self):
        topics = guides.related_topics(self.chapters)
        self.assertEqual(topics["draw", "render"][:2], [
            ("../../guides/export-artwork/#render-a-png", "Render a PNG"),
            ("../../guides/export-artwork/#render-a-jpeg", "Render a JPEG"),
        ])

    def test_related_topics_find_multiple_exact_verbs_and_workspaces(self):
        workflow = {
            "slug": "two-workspaces", "title": "Two workspaces",
            "html": '''<pre><code class="language-sh">liris draw export-2d drawing.json art.svg
liris draw export-2d-zip drawing.json artwork.zip
printf 'drawing' | liris video import-art scene.json -
liris draw export-2d drawing.json backup.svg
liris draw export-2d.json
other-liris draw fake-command drawing.json
</code></pre>
<p>Use <code>liris vector inspect drawing.json</code> and <code>liris video sample scene.json</code>.
The words liris audio bounce outside code are prose. <code>liris org status</code>.</p>''',
        }
        gallery = {
            "slug": "example-gallery", "title": "Example gallery",
            "html": "<pre><code>liris draw export-2d gallery.json gallery.svg\n</code></pre>",
        }
        note = {
            "slug": "a-mention", "title": "A mention",
            "html": "<p>Run <code>liris draw export-2d drawing.json sample.svg</code>.</p>",
        }
        chapters = [
            {"workspace": "shared", "slug": "gallery", "sections": [gallery]},
            {"workspace": "draw", "slug": "artwork", "sections": [note, workflow, workflow]},
        ]
        related = guides.related_topics(chapters)
        self.assertEqual(set(related), {
            ("draw", "export-2d"), ("draw", "export-2d-zip"), ("draw", "inspect"),
            ("video", "import-art"), ("video", "sample"),
        })
        workflow_link = ("../../guides/artwork/#two-workspaces", "Two workspaces")
        self.assertEqual(related["draw", "export-2d"], [
            workflow_link,
            ("../../guides/gallery/#example-gallery", "Example gallery"),
            ("../../guides/artwork/#a-mention", "A mention"),
        ])
        for command in (("draw", "export-2d-zip"), ("draw", "inspect"), ("video", "sample"), ("video", "import-art")):
            self.assertEqual(related[command], [workflow_link])


if __name__ == "__main__":
    unittest.main()
