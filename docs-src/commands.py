"""Generate the reference catalog from the public Liris discovery commands."""

import json
import re
import subprocess
from pathlib import Path


WORKSPACES = ("audio", "canvas", "docs", "draw", "photo", "sculpt", "video")


def _read_json(binary: Path, *arguments: str) -> dict:
    command = " ".join(("liris", *arguments))
    try:
        result = subprocess.run(
            [str(binary), *arguments],
            capture_output=True,
            check=True,
            encoding="utf-8",
            stdin=subprocess.DEVNULL,
            timeout=30,
        )
        data = json.loads(result.stdout)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        detail = getattr(error, "stderr", "") or str(error)
        raise ValueError(f"{command} failed ({detail.strip()})") from error
    if not isinstance(data, dict):
        raise ValueError(f"Expected a JSON object from {command}")
    return data


def _fields(description: dict, key: str, command: str) -> list[dict]:
    fields = description.get(key)
    if not isinstance(fields, list):
        raise ValueError(f"Expected {key} list for {command}")
    names = set()
    for field in fields:
        if (
            not isinstance(field, dict)
            or not isinstance(field.get("name"), str)
            or not field["name"].strip()
            or not isinstance(field.get("type"), str)
            or not field["type"].strip()
            or not isinstance(field.get("required"), bool)
        ):
            raise ValueError(f"Invalid {key} metadata for {command}")
        name = field["name"]
        if name in names or (key == "options" and not name.startswith("--")):
            raise ValueError(f"Invalid {key} name {name!r} for {command}")
        names.add(name)
    return fields


def _normalize(row: dict, workspace: str, verb: str) -> dict:
    command = f"liris {workspace} {verb}"
    description = row.get("description")
    syntax = row.get("syntax")
    if (
        not isinstance(description, dict)
        or description.get("verb") != verb
        or description.get("workspace", workspace) != workspace
        or not isinstance(syntax, str)
        or description.get("syntax") != syntax
    ):
        raise ValueError(f"The command list and describe disagree for {command}")

    examples = description.get("examples")
    if (
        not isinstance(examples, list)
        or not examples
        or any(not isinstance(example, str) or not example.strip() for example in examples)
        or examples[0] != row.get("example")
    ):
        raise ValueError(f"Invalid examples for {command}")

    arguments = _fields(description, "arguments", command)
    options = _fields(description, "options", command)
    explicit_guard = description.get("requires_revision")
    guard_option = next((field for field in options if field["name"] == "--if-revision"), None)
    read_only = description.get("read_only")
    for label, value in (("read_only", read_only), ("requires_revision", explicit_guard)):
        if value is not None and not isinstance(value, bool):
            raise ValueError(f"Expected boolean {label} for {command}")
    revision_guard = None
    if explicit_guard is True or (guard_option is not None and guard_option["required"]):
        revision_guard = "required"
    elif guard_option is not None:
        revision_guard = "optional"

    if syntax != command and not syntax.startswith(f"{command} "):
        raise ValueError(f"Syntax uses a different invocation for {command}")
    summary = row.get("summary")
    if not isinstance(summary, str) or not summary.strip() or description.get("summary") != summary:
        raise ValueError(f"Invalid summary for {command}")

    return {
        "workspace": workspace,
        "verb": verb,
        "usage": syntax,
        "summary": summary,
        "examples": examples,
        "arguments": arguments,
        "options": options,
        "read_only": read_only,
        "revision_guard": revision_guard,
        "description": description,
    }


def catalog(binary: Path) -> list[dict]:
    """Read every workspace command from the paged command list."""
    binary = binary.resolve()
    discovery_help = _read_json(binary, "commands", "--help")
    limit = discovery_help.get("max_limit")
    if type(limit) is not int or limit <= 0 or discovery_help.get("schema_version") != 1:
        raise ValueError("Unsupported liris commands discovery schema")
    if sorted(discovery_help.get("workspaces", [])) != list(WORKSPACES):
        raise ValueError("liris commands help lists unexpected workspaces")

    entries = []
    keys = []
    offset = 0
    total = None
    while offset is not None:
        page = _read_json(binary, "commands", "--details", "--limit", str(limit), "--offset", str(offset))
        rows = page.get("commands")
        if total is None:
            total = page.get("total")
            if type(total) is not int or total <= 0:
                raise ValueError("Missing command total in liris commands")
        count = min(limit, total - offset)
        end = offset + count
        metadata = {
            "schema_version": 1,
            "workspaces": list(WORKSPACES),
            "workspace": None,
            "offset": offset,
            "limit": limit,
            "total": total,
            "count": count,
            "next_offset": end if end < total else None,
        }
        for name, value in metadata.items():
            if name not in page or page[name] != value:
                raise ValueError(f"Unexpected liris commands {name} at offset {offset} (expected {value!r})")
        if not isinstance(rows, list) or len(rows) != count:
            raise ValueError(f"Wrong number of liris commands results at offset {offset}")
        for row in rows:
            workspace, verb = (row.get("workspace"), row.get("verb")) if isinstance(row, dict) else (None, None)
            if workspace not in WORKSPACES or not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", str(verb)):
                raise ValueError(f"Invalid command in liris commands at offset {offset}")
            keys.append((workspace, verb))
            entries.append(_normalize(row, workspace, verb))
        offset = metadata["next_offset"]

    if keys != sorted(set(keys)):
        raise ValueError("liris commands is not in order or repeats a command")
    if {workspace for workspace, _ in keys} != set(WORKSPACES):
        raise ValueError("liris commands has no command for a workspace")
    return entries
