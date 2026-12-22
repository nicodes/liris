"""Turn the public README into task chapters using the assignments in manual.json."""

from collections.abc import Iterator
from dataclasses import dataclass, field
from html import escape, unescape
from pathlib import Path
from urllib.parse import quote, unquote, urlsplit, urlunsplit
import json
import re
import unicodedata


TOPICS = Path(__file__).with_suffix(".json")
REPOSITORY = "https://github.com/nicodes/liris/blob/main/"
WORKSPACES = {"canvas", "draw", "photo", "video", "audio", "sculpt", "docs", "shared"}
SLUG = re.compile(r"[a-z0-9]+(?:-[a-z0-9]+)*")
HEADING = re.compile(r"^ {0,3}(#{1,6})[ \t]+(.+?)\s*$")
FENCE = re.compile(r"^ {0,3}(`{3,}|~{3,})[ \t]*(\w[\w-]*)?[ \t]*$")
LIST_ITEM = re.compile(r"^([-+*]|[0-9]+\.) +(.*)$")
TABLE_DIVIDER = re.compile(r":?-{3,}:?")
PARAGRAPH_BREAK = re.compile(r"\n[\t ]*\n+")
INLINE = re.compile(
    r"(?P<escaped>\\[!#()*+\-.\[\]_`|\\])"
    r"|(?<!`)(?P<ticks>`+)(?!`)(?P<code>.+?)(?P=ticks)(?!`)"
    r"|\[(?P<label>[^\[\]\n]+)\]\((?P<url>[^()\s]*(?:\([^()\s]*\)[^()\s]*)*)\)"
    r"|\*\*(?=\S)(?P<strong>(?:(?!\*\*).)+?)(?<!\s)\*\*"
    r"|(?<!\*)\*(?P<emphasis>[^*\s](?:[^*]*?[^*\s])?)\*(?!\*)"
)


@dataclass(frozen=True)
class CodeBlock:
    language: str
    content: str


@dataclass
class Section:
    title: str
    line: int
    body: list[str | CodeBlock] = field(default_factory=list)


def slugify(title: str) -> str:
    ascii_title = unicodedata.normalize("NFKD", title).encode("ascii", "ignore").decode()
    return re.sub(r"[^a-z0-9]+", "-", ascii_title.lower().replace("'", "")).strip("-")


def markdown_parts(source: str) -> Iterator[tuple[int, str | CodeBlock]]:
    lines = iter(enumerate(source.splitlines(keepends=True), 1))
    for number, line in lines:
        fence = FENCE.fullmatch(line.rstrip("\r\n"))
        if not fence:
            yield number, line
            continue
        marker, language = fence.groups()
        closing = re.compile(r"^ {0,3}" + marker[0] + "{" + str(len(marker)) + r",}[ \t]*$")
        body = []
        for _, code_line in lines:
            if closing.fullmatch(code_line.rstrip("\r\n")):
                break
            body.append(code_line)
        else:
            raise ValueError(f"Unclosed README code fence at line {number}")
        yield number, CodeBlock(language or "", "".join(body))


def read_sections(path: Path) -> dict[str, Section]:
    sections: dict[str, Section] = {}
    current = None
    for number, part in markdown_parts(path.read_bytes().decode("utf-8")):
        heading = HEADING.fullmatch(part.rstrip("\r\n")) if isinstance(part, str) else None
        if heading:
            level = len(heading[1])
            title = re.sub(r"\s+#+$", "", heading[2])
            if level == 1 and not sections:
                continue
            if level not in (2, 3):
                raise ValueError(f"Unsupported README heading at line {number}: {title}")
            if title in sections:
                previous = sections[title].line
                raise ValueError(f"Duplicate README heading at lines {previous} and {number}: {title}")
            current = sections[title] = Section(title, number)
        elif current is not None:
            current.body.append(part)
    return sections


def link_target(target: str, anchors: dict[str, str]) -> str:
    url = urlsplit(target)
    if url.scheme in {"https", "http", "mailto"}:
        return target
    if url.scheme or url.netloc:
        raise ValueError(f"Unsupported README link: {target}")
    if url.path in {"", "README.md", "./README.md"} and url.fragment and not url.query:
        anchor = unquote(url.fragment)
        if anchor in anchors:
            return anchors[anchor]
        raise ValueError(f"Unknown README heading link: {target}")
    path = url.path.removeprefix("./").lstrip("/")
    return REPOSITORY + urlunsplit(("", "", quote(path, safe="/%"), url.query, url.fragment))


def inline(value: str, anchors: dict[str, str]) -> str:
    result = []
    offset = 0
    for match in INLINE.finditer(value):
        result.append(escape(value[offset:match.start()]))
        if match["escaped"]:
            result.append(escape(match["escaped"][1:]))
        elif match["code"] is not None:
            code = match["code"].replace("\n", " ")
            if code.startswith(" ") and code.endswith(" ") and code.strip():
                code = code[1:-1]
            result.append(f"<code>{escape(code)}</code>")
        elif match["label"]:
            href = escape(link_target(match["url"], anchors))
            result.append(f'<a href="{href}">{inline(match["label"], anchors)}</a>')
        elif match["strong"]:
            result.append(f'<strong>{inline(match["strong"], anchors)}</strong>')
        else:
            result.append(f'<em>{inline(match["emphasis"], anchors)}</em>')
        offset = match.end()
    result.append(escape(value[offset:]))
    return "".join(result)


def table_cells(line: str) -> list[str]:
    return [cell.strip() for cell in re.split(r"(?<!\\)\|", line.strip().strip("|"))]


def render_table(rows: list[list[str]], anchors: dict[str, str]) -> str:
    columns, dividers, *records = rows
    if any(len(row) != len(columns) for row in rows):
        raise ValueError("README table has inconsistent column counts")
    alignments = []
    for divider in dividers:
        alignment = "center" if divider.startswith(":") else "right"
        alignments.append(f' class="align-{alignment}"' if divider.endswith(":") else "")

    headers = "".join(
        f'<th scope="col"{align}>{inline(column, anchors)}</th>'
        for column, align in zip(columns, alignments)
    )
    body = "".join(
        "<tr>" + "".join(
            f"<td{align}>{inline(cell, anchors)}</td>"
            for cell, align in zip(row, alignments)
        ) + "</tr>"
        for row in records
    )
    return f"<table><thead><tr>{headers}</tr></thead><tbody>{body}</tbody></table>"


def render_text(lines: list[str], anchors: dict[str, str]) -> list[str]:
    html = []
    paragraphs = PARAGRAPH_BREAK.split("".join(lines).replace("\r\n", "\n").strip())
    for paragraph in paragraphs:
        if not paragraph:
            continue
        rows = paragraph.splitlines()
        if len(rows) > 1 and "|" in rows[0]:
            dividers = table_cells(rows[1])
            if all(TABLE_DIVIDER.fullmatch(divider) for divider in dividers):
                html.append(render_table([table_cells(row) for row in rows], anchors))
                continue
        items = [LIST_ITEM.fullmatch(row) for row in rows]
        if all(items):
            first_marker = items[0][1]
            tag = "ol" if first_marker.endswith(".") else "ul"
            start = f' start="{int(first_marker[:-1])}"' if tag == "ol" and first_marker != "1." else ""
            content = "".join(f"<li>{inline(item[2], anchors)}</li>" for item in items)
            html.append(f"<{tag}{start}>{content}</{tag}>")
            continue
        text = "\n".join(row.rstrip() for row in rows)
        html.append(f"<p>{inline(text, anchors)}</p>")
    return html


def link_references(section: Section, references: dict[str, str]) -> list[str | CodeBlock]:
    body = section.body.copy()
    for words, title in references.items():
        matches = [i for i, part in enumerate(body) if isinstance(part, str) and words in part]
        if len(matches) != 1 or body[matches[0]].count(words) != 1:
            raise ValueError(f"Expected one reference to {words!r} in {section.title}")
        index = matches[0]
        body[index] = body[index].replace(words, f"[{words}](#{slugify(title)})")
    return body


def render_section(section: Section, anchors: dict[str, str], references: dict[str, str]) -> dict:
    rendered = []
    text = []
    for part in link_references(section, references):
        if isinstance(part, CodeBlock):
            rendered.extend(render_text(text, anchors))
            text.clear()
            language = f' class="language-{part.language}"' if part.language else ""
            rendered.append(f"<pre><code{language}>{escape(part.content)}</code></pre>")
        else:
            text.append(part)
    rendered.extend(render_text(text, anchors))
    preview = next((block for block in rendered if block.startswith("<p>")), "")
    plain = " ".join(unescape(re.sub(r"<[^>]+>", "", preview)).split())
    summary = plain if len(plain) <= 180 else plain[:177].rsplit(" ", 1)[0] + "…"
    return {
        "slug": slugify(section.title),
        "title": section.title,
        "html": "\n".join(rendered),
        "summary": summary or section.title,
        "line": section.line,
    }


def topic_map(sections: dict[str, Section]) -> list[dict]:
    topics = json.loads(TOPICS.read_text(encoding="utf-8"))
    known_chapters = set()
    listed = set()
    stale = []
    for topic in topics:
        slug = topic["slug"]
        if not SLUG.fullmatch(slug) or slug in known_chapters:
            raise ValueError(f"Invalid or duplicate manual chapter slug: {slug}")
        known_chapters.add(slug)
        if topic["workspace"] not in WORKSPACES or not topic["title"] or not topic["sections"]:
            raise ValueError(f"Incomplete manual chapter: {slug}")
        for title in topic["sections"]:
            if title in listed:
                raise ValueError(f"Duplicate manual assignment: {title}")
            listed.add(title)
            if title not in sections:
                stale.append(title)
        for title, references in topic.get("references", {}).items():
            if title not in topic["sections"]:
                raise ValueError(f"Misplaced manual reference: {title}")
            for target in references.values():
                if target not in sections:
                    raise ValueError(f"Unknown reference in {title}: {target}")
    missing = [
        f"{section.title} (README line {section.line})"
        for section in sections.values() if section.title not in listed
    ]
    if missing or stale:
        details = [f"Unclassified README heading: {title}" for title in missing]
        details.extend(f"Unknown heading in manual.json: {title}" for title in stale)
        raise ValueError("\n".join(details))
    return topics


def chapters(path: Path) -> list[dict]:
    sections = read_sections(path)
    topics = topic_map(sections)
    anchors = {"liris": "../../"}
    for topic in topics:
        for title in topic["sections"]:
            anchor = slugify(title)
            if not anchor or anchor in anchors:
                raise ValueError(f"Invalid or duplicate README section anchor: {title}")
            anchors[anchor] = f'../{topic["slug"]}/#{anchor}'
    return [
        {
            "slug": topic["slug"],
            "title": topic["title"],
            "workspace": topic["workspace"],
            "sections": [
                render_section(sections[title], anchors, topic.get("references", {}).get(title, {}))
                for title in topic["sections"]
            ],
        }
        for topic in topics
    ]
