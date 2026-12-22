"""Render the command index, workspace references, and JSON downloads."""

import json
from collections import defaultdict
from html import escape
from itertools import groupby
from pathlib import Path

from layout import aside, heading, link, listing


WORKSPACE_NAMES = {
    "canvas": "Canvas",
    "draw": "Draw",
    "photo": "Photo",
    "video": "Video",
    "audio": "Audio",
    "sculpt": "Sculpt",
    "docs": "Docs",
    "shared": "Shared",
}


def filters(workspaces: list[str], noun: str, placeholder: str) -> str:
    """Provide controls for results inside the same data-filter container."""
    options = ["<option value=\"\">All workspaces</option>"]
    for workspace in workspaces:
        label = WORKSPACE_NAMES.get(workspace, workspace.capitalize())
        options.append(f'<option value="{escape(workspace)}">{escape(label)}</option>')

    return (
        f'<form class="filter-form" role="search" aria-label="Search {escape(noun)}" hidden>'
        '<div class="filter-controls">'
        '<div class="filter-query"><label for="filter-query">Search</label>'
        f'<input id="filter-query" name="q" type="search" placeholder="{escape(placeholder)}" '
        'autocomplete="off" spellcheck="false" aria-keyshortcuts="/" aria-describedby="filter-shortcut">'
        '</div><div class="filter-workspace"><label for="filter-workspace">Workspace</label>'
        f'<select id="filter-workspace" name="workspace">{"".join(options)}</select></div>'
        '<button class="filter-clear" type="button">Clear filters</button></div>'
        '<p id="filter-shortcut" class="filter-shortcut">Press <kbd>/</kbd> to search.</p>'
        f'<p class="filter-status" role="status" data-noun="{escape(noun)}"></p></form>'
        f'<p class="filter-empty" hidden>No {escape(noun)} match these filters.</p>'
    )


def _search_text(entry: dict) -> str:
    fields = [*entry["arguments"], *entry["options"]]
    return " ".join(dict.fromkeys([
        entry["workspace"], entry["verb"], entry["summary"], entry["usage"], *entry["examples"],
        *(field["name"] for field in fields), *(field["type"] for field in fields),
    ]))


def _command_link(entry: dict) -> str:
    workspace, verb = entry["workspace"], entry["verb"]
    return (
        f'<li data-filter-item data-workspace="{escape(workspace)}" data-search="{escape(_search_text(entry))}">'
        f'<a href="{escape(workspace)}/#{escape(verb)}"><code>{escape(verb)}</code></a></li>'
    )


def _directory(workspaces: dict[str, list[dict]]) -> str:
    total = sum(map(len, workspaces.values()))
    title = heading("CLI reference", "Commands", f"Browse {total:,} commands or search by command, flag, or example.")
    navigation = aside([(f"#{workspace}", WORKSPACE_NAMES[workspace]) for workspace in workspaces])
    groups = []
    for workspace, entries in workspaces.items():
        name = WORKSPACE_NAMES[workspace]
        workspace_link = link(f"{workspace}/", f"{name} command reference")
        groups.append(
            f'<section class="command-group" id="{workspace}" aria-labelledby="{workspace}-heading" data-filter-group>'
            f'<div class="command-group-heading"><h2 id="{workspace}-heading">{escape(name)}</h2>'
            f'{workspace_link}</div><ul class="command-links">'
            + "".join(map(_command_link, entries))
            + '</ul></section>'
        )
    search = filters(list(workspaces), "commands", "For example, export or --if-revision")
    return (
        f'{title}<div class="docs-layout">{navigation}<article class="article rich command-directory" data-filter>'
        + search + "".join(groups) + '</article></div>'
    )


def _field_list(title: str, fields: list[dict], revision_guard: str | None) -> str:
    blocks = []
    for field in fields:
        required = field["required"] or (field["name"] == "--if-revision" and revision_guard == "required")
        marker = "Required" if required else "Optional"
        constraints = []
        for key, value in field.items():
            if key not in {"name", "type", "required", "description"}:
                label = escape(key.replace("_", " ").capitalize())
                text = value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)
                constraints.append(f'<div><dt>{label}</dt><dd><code>{escape(text)}</code></dd></div>')
        constraint_list = f'<dl class="command-constraints">{"".join(constraints)}</dl>' if constraints else ""
        description = f'<p>{escape(field["description"])}</p>' if field.get("description") else ""
        blocks.append(
            f'<div class="command-field"><dt><code>{escape(field["name"])}</code></dt>'
            f'<dd><span class="command-field-meta"><code>{escape(field["type"])}</code> · {marker}</span>'
            f'{description}{constraint_list}</dd></div>'
        )
    return f'<h4>{escape(title)}</h4><dl class="command-fields">{"".join(blocks)}</dl>' if blocks else ""


def _notes(entry: dict) -> str:
    description = entry["description"]
    notes = []
    for key in ("behavior", "scope", "usage", "note"):
        value = description.get(key)
        if isinstance(value, str) and value != entry["summary"] and value not in notes:
            value = value.removeprefix(entry["summary"] + " ")
            notes.append(value)
    return (
        '<div class="command-notes">' + "".join(f'<p>{escape(note)}</p>' for note in notes) + '</div>'
        if notes else ""
    )


def _command_detail(entry: dict, topics: dict) -> str:
    workspace, verb = entry["workspace"], entry["verb"]
    revision_guard = entry["revision_guard"]
    labels = []
    if entry["read_only"] is True:
        labels.append("Read-only.")
    elif entry["read_only"] is False:
        labels.append("Writes changes.")
    if revision_guard == "required":
        labels.append("Requires <code>--if-revision</code>.")
    elif revision_guard == "optional":
        labels.append("Accepts <code>--if-revision</code>.")
    access = f'<p class="command-access">{" ".join(labels)}</p>' if labels else ""
    usage = listing(entry["usage"], label="Usage")
    arguments = _field_list("Arguments", entry["arguments"], revision_guard)
    options = _field_list("Options", entry["options"], revision_guard)
    examples = "".join(listing(example, label="Terminal") for example in entry["examples"])
    describe = listing(f"liris {workspace} describe {verb}", label="CLI help")
    permalink = link(f"#{verb}", "Link to this command")
    example_heading = "Example" if len(entry["examples"]) == 1 else "Examples"
    references = topics.get((workspace, verb), [])
    related = ""
    if references:
        shortcuts = "".join(f"<li>{link(href, title)}</li>" for href, title in references[:3])
        related = f'<h4>In the guides</h4><ul class="command-topics">{shortcuts}</ul>'
    return (
        f'<details id="{escape(verb)}" class="command-detail" data-command><summary>'
        f'<code class="command-name">{escape(verb)}</code>'
        f'<span class="command-summary">{escape(entry["summary"])}</span></summary>'
        f'<div class="command-body">{access}{_notes(entry)}{usage}{arguments}{options}'
        f'<h4>{example_heading}</h4>{examples}{related}{describe}'
        '<details class="command-json" hidden><summary>Full CLI description as JSON</summary>'
        '<pre tabindex="0"><code></code></pre></details>'
        f'<p class="command-actions">{permalink}</p></div></details>'
    )


def _workspace(workspace: str, entries: list[dict], topics: dict) -> str:
    name = WORKSPACE_NAMES[workspace]
    title = heading("CLI reference", f"{name} commands", f"Usage and examples for {len(entries):,} {name} commands.")
    index = f"../?workspace={workspace}"
    overview = f"../../workspaces/{workspace}/"
    guides = f"../../guides/?workspace={workspace}"
    navigation = aside([
        ("#reference-command-list", "Command list"),
        (index, "Search commands"),
        (overview, f"{name} workspace"),
        (guides, f"{name} guides"),
    ])
    initials = []
    groups = []
    for initial, matches in groupby(entries, key=lambda entry: entry["verb"][0]):
        anchor = f"reference-initial-{initial}"
        initials.append(link(f"#{anchor}", initial.upper()))
        groups.append(
            f'<div class="command-list"><h3 id="{escape(anchor)}">{escape(initial.upper())}</h3>'
            + "".join(_command_detail(entry, topics) for entry in matches) + '</div>'
        )
    return (
        f'{title}<div class="docs-layout">{navigation}<article class="article rich command-reference">'
        '<section id="reference-command-list" aria-labelledby="reference-command-heading">'
        '<h2 id="reference-command-heading">Command list</h2>'
        f'<p class="command-actions">{link(index, f"Search {name} commands")} · '
        f'<a href="../{workspace}.json" data-catalog download>Download command JSON</a></p>'
        '<p>Use your own file paths, item IDs, and current project revision when running an example.</p>'
        f'<nav class="command-jumps" aria-label="Command initials">{"".join(initials)}</nav>'
        '<a class="command-list-skip" href="#reference-end">Skip command list</a>'
        + "".join(groups)
        + f'</section><p id="reference-end" tabindex="-1">{link(index, "Back to command search")}</p></article></div>'
    )


def render(output: Path, rows: list[dict], topics: dict | None = None) -> dict[str, str]:
    """Return generated page bodies and write the downloadable catalogs."""
    collected = defaultdict(list)
    for entry in rows:
        collected[entry["workspace"]].append(entry)
    workspaces = {
        workspace: sorted(collected[workspace], key=lambda entry: entry["verb"])
        for workspace in WORKSPACE_NAMES
        if workspace in collected
    }
    pages = {"commands": _directory(workspaces)}
    directory = output / "commands"
    directory.mkdir(parents=True, exist_ok=True)
    for workspace, entries in workspaces.items():
        pages[f"commands/{workspace}"] = _workspace(workspace, entries, topics or {})
        data = json.dumps(entries, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
        (directory / f"{workspace}.json").write_bytes((data + "\n").encode("utf-8"))
    return pages
