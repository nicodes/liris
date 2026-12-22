"""Check files and references in the generated GitHub Pages tree."""

from __future__ import annotations

from html import unescape
from html.parser import HTMLParser
from pathlib import Path
import posixpath
import re
from urllib.parse import unquote, urljoin, urlsplit


PAGES_PATH = "/liris/"
PAGES_HOST = "nicodes.github.io"
MARKUP = {".html", ".htm", ".svg"}
TEXT = MARKUP | {".css", ".js", ".json", ".md", ".sh", ".txt", ".xml"}
LINK_ATTRIBUTES = {"action", "formaction", "href", "poster", "src", "xlink:href"}
SVG_PAINT_ATTRIBUTES = {"clip-path", "fill", "filter", "mask", "marker-end", "marker-mid", "marker-start", "stroke"}
PRIVATE_REFERENCES = {
    "local home directory": re.compile(r"(?<![\w.$/])/(?:home|Users)/[\w.-]+/|\b[A-Z]:[\\/]Users[\\/]", re.I),
    "absolute checkout or build directory": re.compile(r"(?<![\w.$/])/(?:[\w.-]+/)*\.(?:worktrees|artifacts)/", re.I),
    "local file URL": re.compile(r"\bfile://", re.I),
}
CSS_TOKEN = re.compile(
    r'''
    /\*.*?\*/
    | \burl\(\s*(?:"(?P<double>(?:\\.|[^"\\])*)"|'(?P<single>(?:\\.|[^'\\])*)'
      |(?P<bare>(?:\\.|[^)\\'"])*?))\s*\)
    | @import\s+(?:"(?P<import_double>(?:\\.|[^"\\])*)"|'(?P<import_single>(?:\\.|[^'\\])*)')
    | "(?:\\.|[^"\\])*" | '(?:\\.|[^'\\])*'
    ''',
    re.I | re.S | re.X,
)
CSS_ESCAPE = re.compile(r"\\(?:([\da-fA-F]{1,6})(?:\r\n|\s)?|(\r\n|[\n\r\f])|(.))")
SRCSET_CANDIDATE = re.compile(r"\s*([^\s,][^\s]*)(\s*[^,]*)")


def css_links(source: str, first_line: int = 1):
    for match in CSS_TOKEN.finditer(source):
        for value in match.groups():
            if value is not None:
                yield first_line + source.count("\n", 0, match.start()), CSS_ESCAPE.sub(
                    css_unescape, value
                )


def css_unescape(match: re.Match[str]) -> str:
    if match[1] is None:
        return match[3] or ""
    code = int(match[1], 16)
    return chr(code) if 0 < code <= 0x10FFFF and not 0xD800 <= code <= 0xDFFF else "\ufffd"


def srcset_links(value: str):
    # URL tokens end at whitespace. Trailing commas separate candidates, while
    # commas inside a data URL stay with that URL.
    rest = value
    while match := SRCSET_CANDIDATE.match(rest.lstrip(" ,\t\n\r\f")):
        rest = match.string
        url = match[1]
        yield url.rstrip(",")
        rest = rest[match.end(1) if url.endswith(",") else match.end():]


class Markup(HTMLParser):
    def __init__(self, path: str):
        super().__init__()
        self.path = path
        self.anchors: dict[str, int] = {}
        self.links: list[tuple[int, str, str]] = []
        self.errors: list[str] = []
        self.base: str | None = None
        self.in_style = False

    def handle_starttag(self, tag, attributes):
        line, _ = self.getpos()
        values = dict(attributes)
        anchors = {values.get("id")}
        if tag == "a":
            anchors.add(values.get("name"))
        for anchor in sorted(item for item in anchors if item is not None):
            if not anchor or any(character.isspace() for character in anchor):
                self.errors.append(f"{self.path}:{line}: invalid anchor {anchor!r}")
            elif anchor in self.anchors:
                first = self.anchors[anchor]
                self.errors.append(f"{self.path}:{line}: duplicate anchor {anchor!r} (first at line {first})")
            else:
                self.anchors[anchor] = line

        for name, value in attributes:
            if value is None:
                continue
            if tag == "base" and name == "href" and self.base is None:
                self.base = value
                self.links.append((line, "base href", value))
            elif name in LINK_ATTRIBUTES or (tag == "object" and name == "data"):
                self.links.append((line, name, value))
            elif name in {"srcset", "imagesrcset"}:
                self.links.extend((line, name, url) for url in srcset_links(value))
            elif name == "style" or name in SVG_PAINT_ATTRIBUTES:
                self.links.extend((offset, name, url) for offset, url in css_links(value, line))

        if tag == "style":
            self.in_style = True

    def handle_endtag(self, tag):
        if tag == "style":
            self.in_style = False

    def handle_data(self, data):
        if self.in_style:
            self.links.extend((line, "CSS url", url) for line, url in css_links(data, self.getpos()[0]))


def local_target(origin: str, value: str, base: str | None) -> tuple[str, str] | None:
    """Return a site-relative file or directory and fragment, or None for an external URL."""
    source_url = f"https://{PAGES_HOST}{PAGES_PATH}{origin}"
    base_url = urljoin(source_url, base) if base is not None else source_url
    url = urlsplit(urljoin(base_url, value.strip()))
    if url.scheme == "file":
        raise ValueError("local file URL")
    if url.scheme not in {"https", "http"} or url.hostname != PAGES_HOST:
        return None

    path = unquote(url.path)
    if "\\" in path or "\x00" in path:
        raise ValueError("invalid URL path")
    normalized = posixpath.normpath(path)
    root = PAGES_PATH.rstrip("/")
    if normalized == root:
        return "", unquote(url.fragment)
    if not normalized.startswith(PAGES_PATH):
        if urlsplit(value.strip()).netloc:
            # Fully qualified links can refer to another site on the same host.
            return None
        raise ValueError(f"local path is outside {PAGES_PATH}")
    relative = normalized.removeprefix(PAGES_PATH)
    return relative + ("/" if path.endswith("/") else ""), unquote(url.fragment)


def check(root: Path) -> None:
    """Raise one error with file and line diagnostics for all invalid references."""
    files = {
        path.relative_to(root).as_posix(): path
        for path in root.rglob("*")
        if path.is_file() and not path.is_symlink()
    }
    pages: dict[str, Markup] = {}
    links: list[tuple[str, int, str, str, str | None]] = []
    errors = []
    for name, path in sorted(files.items()):
        if path.suffix.lower() not in TEXT:
            continue
        try:
            source = path.read_text(encoding="utf-8")
        except UnicodeError as error:
            errors.append(f"{name}: invalid UTF-8 text ({error})")
            continue

        for line, content in enumerate(source.splitlines(), 1):
            decoded = unquote(unescape(content)).replace(r"\/", "/")
            for description, pattern in PRIVATE_REFERENCES.items():
                if pattern.search(decoded):
                    errors.append(f"{name}:{line}: contains a {description}")

        if path.suffix.lower() in MARKUP:
            page = Markup(name)
            page.feed(source)
            page.close()
            pages[name] = page
            errors.extend(page.errors)
            links.extend(
                (name, line, attribute, value, None if attribute == "base href" else page.base)
                for line, attribute, value in page.links
            )
        elif path.suffix.lower() == ".css":
            links.extend((name, line, "CSS url", url, None) for line, url in css_links(source))

    for origin, line, attribute, value, base in links:
        if not value.strip():
            continue
        try:
            target = local_target(origin, value, base)
        except ValueError as error:
            errors.append(f"{origin}:{line}: {attribute}={value!r}: {error}")
            continue
        if target is None:
            continue
        name, fragment = target
        if Path(origin).suffix.lower() == ".css" and value.startswith("#"):
            # A fragment-only CSS URL refers to the document using the style.
            continue
        if name.endswith("/") or name not in files:
            index = posixpath.join(name, "index.html")
            if index not in files:
                errors.append(f"{origin}:{line}: {attribute}={value!r}: missing local target {name or '/'}")
                continue
            name = index
        anchor = fragment.split(":~:", 1)[0]
        if anchor and name in pages and anchor not in pages[name].anchors:
            errors.append(f"{origin}:{line}: {attribute}={value!r}: missing anchor {anchor!r} in {name}")

    if errors:
        raise ValueError("Invalid generated site:\n" + "\n".join(errors))
