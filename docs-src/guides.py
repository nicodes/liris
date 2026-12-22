"""Render the task guide directory and chapter bodies."""

from collections import Counter, defaultdict
from html import escape, unescape
import re

from layout import aside, heading, link, listing
from reference import filters


WORKSPACES = ("shared", "canvas", "draw", "photo", "video", "audio", "sculpt", "docs")
COMMAND_WORKSPACES = frozenset(WORKSPACES[1:]) | {"vector"}
CODE_BLOCK = re.compile(r'<pre><code(?: class="language-([\w-]+)")?>(.*?)</code></pre>', re.S)
CODE = re.compile(r"<code[^>]*>(.*?)</code>", re.S)
COMMAND = re.compile(
    r"(?<![\w.-])liris[ \t]+([a-z][a-z0-9-]*)"
    r"(?:[ \t]+([a-z][a-z0-9-]*)(?=$|[\s;&|<>()'\"`]))?"
)
OPTION = re.compile(r"(?<![\w-])--[a-z][a-z0-9-]*")


def search_terms(chapter: dict, section: dict) -> str:
    examples = "\n".join(unescape(code) for code in CODE.findall(section["html"]))
    commands = (" ".join(word for word in match if word) for match in COMMAND.findall(examples))
    terms = dict.fromkeys([*commands, *OPTION.findall(examples)])
    return " ".join([chapter["title"], section["summary"], *terms])


def workspace_commands(examples: list[str]) -> Counter[tuple[str, str]]:
    return Counter(
        ("draw" if workspace == "vector" else workspace, verb)
        for example in examples
        for workspace, verb in COMMAND.findall(unescape(example))
        if verb and workspace in COMMAND_WORKSPACES
    )


def related_topics(chapters: list[dict]) -> dict[tuple[str, str], list[tuple[str, str]]]:
    """List guide topics for each command, with runnable examples ranked first."""
    matches = defaultdict(dict)
    for chapter in chapters:
        for section in chapter["sections"]:
            body = section["html"]
            examples = workspace_commands([code for _, code in CODE_BLOCK.findall(body)])
            mentions = workspace_commands(CODE.findall(CODE_BLOCK.sub("", body)))
            slug = section["slug"]
            topic = (f'../../guides/{chapter["slug"]}/#{slug}', section["title"])
            for command in examples | mentions:
                workspace, verb = command
                rank = (
                    examples[command] > 0,
                    chapter["workspace"] == workspace,
                    f"-{verb}-" in f"-{slug}-",
                    examples[command],
                    mentions[command],
                )
                matches[command][topic] = max(rank, matches[command].get(topic, rank))
    return {
        command: sorted(topics, key=topics.__getitem__, reverse=True)
        for command, topics in matches.items()
    }


def guide_directory(groups: dict[str, list[dict]]) -> str:
    workspace_jumps = "".join(
        f"<li>{link(f'#{workspace}', workspace.title())}</li>" for workspace in groups
    )
    workspace_sections = []
    for workspace, chapters in groups.items():
        chapter_sections = []
        for chapter in chapters:
            slug = chapter["slug"]
            topics = []
            for section in chapter["sections"]:
                href = f'{slug}/#{section["slug"]}'
                search = escape(search_terms(chapter, section), quote=True)
                topics.append(
                    f'<li data-filter-item data-workspace="{workspace}" data-search="{search}">'
                    f'{link(href, section["title"])}</li>'
                )
            chapter_sections.append(
                '<section class="guide-chapter" data-filter-group>'
                f'<h3>{link(f"{slug}/", chapter["title"])}</h3>'
                f'<ul class="guide-topics">{"".join(topics)}</ul></section>'
            )
        workspace_sections.append(
            f'<section class="guide-workspace" id="{workspace}" data-filter-group>'
            f'<h2>{workspace.title()}</h2>'
            f'<div class="guide-chapters">{"".join(chapter_sections)}</div></section>'
        )
    controls = filters(list(groups), noun="topics", placeholder="Search topics, commands or options")
    return (
        heading("Documentation", "Task guides", "")
        + f'<div class="guide-directory" data-filter>{controls}'
        + f'<nav class="guide-jumps" aria-label="Guide workspaces"><ul>{workspace_jumps}</ul></nav>'
        + "".join(workspace_sections)
        + "</div>"
    )


def guide_section(section: dict) -> str:
    slug = section["slug"]
    title = section["title"]

    def render_listing(match: re.Match[str]) -> str:
        language = match[1] or "text"
        label = {"sh": "Terminal", "json": "JSON"}.get(language, "Example")
        return listing(unescape(match[2]), label=label, language=language)

    body = CODE_BLOCK.sub(render_listing, section["html"])
    body = re.sub(r"<table>.*?</table>", r'<div class="table-wrap">\g<0></div>', body, flags=re.S)
    source = f'https://github.com/nicodes/liris/blob/main/README.md#L{section["line"]}'
    return (
        f'<section class="guide-topic" id="{escape(slug)}">'
        f'<header class="guide-topic-header"><h2>{link(f"#{slug}", title)}</h2>'
        f'<span class="guide-source">{link(source, "README source")}</span></header>{body}</section>'
    )


def guide_chapter(chapters: list[dict], index: int) -> str:
    chapter = chapters[index]
    workspace = chapter["workspace"]
    links = [link(f"../#{workspace}", "All guides")]
    if workspace == "shared":
        links.extend([link("../../start/", "Quickstart"), link("../../commands/", "Commands")])
    else:
        links.extend([
            link(f"../../workspaces/{workspace}/", "Workspace"),
            link(f"../../commands/?workspace={workspace}", "Commands"),
        ])

    adjacent = []
    for position, direction in ((index - 1, "Previous"), (index + 1, "Next")):
        if 0 <= position < len(chapters):
            neighbor = chapters[position]
            destination = link(f'../{neighbor["slug"]}/', neighbor["title"])
            adjacent.append(f'<div><span>{direction} guide</span>{destination}</div>')
    pagination = ""
    if adjacent:
        pagination = f'<nav class="guide-pagination" aria-label="Related guides">{"".join(adjacent)}</nav>'

    contents = aside([(f'#{section["slug"]}', section["title"]) for section in chapter["sections"]])
    body = "".join(guide_section(section) for section in chapter["sections"])
    return (
        heading(f"{workspace.title()} guides", chapter["title"], "")
        + f'<nav class="guide-context" aria-label="Guide navigation">{"".join(links)}</nav>'
        + f'<div class="docs-layout">{contents}<article class="article rich">{body}{pagination}</article></div>'
    )


def render(chapters: list[dict]) -> dict[str, str]:
    groups = {
        workspace: [chapter for chapter in chapters if chapter["workspace"] == workspace]
        for workspace in WORKSPACES
    }
    groups = {workspace: members for workspace, members in groups.items() if members}
    pages = {"guides": guide_directory(groups)}
    for members in groups.values():
        for i, chapter in enumerate(members):
            pages[f'guides/{chapter["slug"]}'] = guide_chapter(members, i)
    return pages
