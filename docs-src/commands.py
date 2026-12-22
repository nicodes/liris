"""Generate the reference catalog from the public Liris discovery commands."""

import json
import re
import subprocess
from collections import defaultdict
from pathlib import Path


WORKSPACES = ("audio", "canvas", "docs", "draw", "photo", "sculpt", "video")
DISPLAY_SPELLINGS = {
    name.lower(): name
    for name in (
        "AAF AIFF APNG BWF CAD CLAP CSS CSV DNG DOCX DTCG DXF EPUB FCPXML FLAC GIF GLB HDR HTML ICC "
        "IDML INDD JPEG JSON Lottie MIDI MOV MP4 OBJ OCR ORA OTIO PDF Penpot PNG PPTX ProRes PSD PSB "
        "RAW RGB SVG TSV USD USDZ UV VST3 WAV WebP XFL XLSX XMP ZIP glTF"
    ).split()
}

# Short verbs often need a subject, even when their CLI metadata has notes.
SHORT_SUMMARIES = {
    "adjust": "Adjust the colors or tones of a raster layer.",
    "align": "Align layers by their geometric bounds.",
    "apply": "Apply a batch of edits from JSON.",
    "bake": "Bake a material map to an image.",
    "boards": "List the project’s artboards.",
    "bounce": "Export a stereo audio mix.",
    "bounds": "Read the geometric bounds of a layer.",
    "clip": "Use a group member’s geometry as its clipping mask.",
    "clone": "Paint with pixels sampled from a raster layer.",
    "colors": "List the project’s color tokens.",
    "combine": "Combine two layers into a vector path.",
    "compare": "Compare a document’s paragraphs with a second document.",
    "create": "Create a rectangle, ellipse, or path layer.",
    "crop": "Crop raster artwork.",
    "delete": "Delete a layer.",
    "describe": "Show detailed help for a workspace command.",
    "develop": "Set development adjustments for a photo.",
    "distribute": "Distribute layers by their geometric bounds.",
    "duplicate": "Duplicate a layer.",
    "export": "Export project content to an external format.",
    "group": "Group layers together.",
    "heal": "Repair part of a raster layer using a sampled area.",
    "help": "List workspace commands and usage notes.",
    "import": "Create a project from an external file.",
    "inspect": "Inspect saved project data.",
    "lanes": "Read the picture and sound lanes in the timeline.",
    "link": "Link a picture layer with its audio clip.",
    "merge": "Generate documents using a template and records from a sheet.",
    "mesh": "Read evaluated mesh geometry.",
    "move": "Move a layer.",
    "new": "Create a blank project.",
    "onion": "Render an onion-skin preview of neighboring frames.",
    "paint": "Paint or erase on a raster layer.",
    "photos": "List photos in the project library.",
    "place": "Add media to an existing project.",
    "points": "Read the points and handles of a vector path.",
    "precompose": "Create a composition from selected layers and place an instance.",
    "preview": "Preview interactions between artboards.",
    "redo": "Redo an undone edit.",
    "render": "Render project content to an output file or stdout.",
    "reorder": "Change the stacking order of a layer.",
    "repair": "Repair blemishes in a raster layer.",
    "resize": "Resample raster artwork to new dimensions.",
    "ripple": "Trim a sequence edge and shift affected later clips.",
    "roll": "Move the shared cut between two adjacent layers.",
    "sample": "Read evaluated layer properties at a timeline frame.",
    "seek": "Find a timeline position relative to a starting frame.",
    "select": "Select a layer.",
    "selection": "Read the current selection.",
    "set": "Change a layer’s properties.",
    "slide": "Move a layer between two adjacent cuts.",
    "slides": "List the slides in a presentation.",
    "slip": "Shift a clip’s source range within its current timeline span.",
    "transform": "Transform artwork with a matrix or geometric operation.",
    "unclip": "Release a clipping mask from its group.",
    "undo": "Undo the most recent edit.",
    "ungroup": "Remove a group while keeping its member layers.",
    "unlink": "Unlink a picture layer and its audio clip.",
}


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


def _normalize(row: dict, workspace: str, verb: str, syntax: str) -> dict:
    command = f"liris {workspace} {verb}"
    description = row.get("description")
    if (
        not isinstance(description, dict)
        or description.get("verb") != verb
        or description.get("workspace", workspace) != workspace
        or description.get("syntax") != syntax
        or row.get("syntax") != syntax
    ):
        raise ValueError(f"Discovery and workspace help disagree for {command}")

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

    usage = syntax
    if not usage.startswith("liris "):
        # Legacy workspace help lists operands after an implicit project FILE.
        operands = [syntax] if syntax else []
        if arguments and arguments[0]["name"] == "file" and arguments[0]["type"] == "project-file":
            operands.insert(0, "FILE" if arguments[0]["required"] else "[FILE]")
        usage = " ".join([command, *operands])
    elif usage != command and not usage.startswith(f"{command} "):
        raise ValueError(f"Syntax uses a different invocation for {command}")
    if guard_option is not None and "--if-revision" not in usage:
        usage += " --if-revision N" if revision_guard == "required" else " [--if-revision N]"

    return {
        "workspace": workspace,
        "verb": verb,
        "usage": usage,
        "examples": examples,
        "arguments": arguments,
        "options": options,
        "read_only": read_only,
        "revision_guard": revision_guard,
        "description": description,
    }


def _add_summaries(entries: list[dict]) -> None:
    behavior_verbs = defaultdict(set)
    for entry in entries:
        behavior = entry["description"].get("behavior")
        if isinstance(behavior, str):
            behavior_verbs[behavior].add(entry["verb"])

    for entry in entries:
        verb = entry["verb"]
        summary = SHORT_SUMMARIES.get(verb)
        behavior = entry["description"].get("behavior")
        if summary is None and isinstance(behavior, str) and len(behavior_verbs[behavior]) == 1:
            first_sentence = re.split(r"(?<=[.!?])\s+(?=[A-Z])", behavior.strip(), maxsplit=1)[0]
            if first_sentence and len(first_sentence) <= 180:
                summary = first_sentence
        if summary is None:
            words = [DISPLAY_SPELLINGS.get(word, word) for word in verb.split("-")]
            sentence = " ".join(words)
            summary = sentence[0].upper() + sentence[1:] + "."
        entry["summary"] = summary


def catalog(binary: Path) -> list[dict]:
    """Read every canonical workspace command, checking discovery against help."""
    binary = binary.resolve()
    discovery_help = _read_json(binary, "commands", "--help")
    limit = discovery_help.get("max_limit")
    if type(limit) is not int or limit <= 0 or discovery_help.get("schema_version") != 1:
        raise ValueError("Unsupported liris commands discovery schema")
    if sorted(discovery_help.get("workspaces", [])) != list(WORKSPACES):
        raise ValueError("liris commands help lists unexpected workspaces")

    inventory = {}
    for workspace in WORKSPACES:
        commands = _read_json(binary, workspace, "help").get("commands")
        if not isinstance(commands, dict) or not commands:
            raise ValueError(f"Missing command inventory in liris {workspace} help")
        for verb, syntax in commands.items():
            if not re.fullmatch(r"[a-z0-9]+(?:-[a-z0-9]+)*", verb) or not isinstance(syntax, str):
                raise ValueError(f"Invalid command inventory in liris {workspace} help")
            inventory[(workspace, verb)] = syntax

    entries = []
    expected = sorted(inventory)
    total = len(expected)
    for offset in range(0, total, limit):
        page = _read_json(binary, "commands", "--details", "--limit", str(limit), "--offset", str(offset))
        keys = expected[offset:offset + limit]
        end = offset + len(keys)
        metadata = {
            "schema_version": 1,
            "workspaces": list(WORKSPACES),
            "workspace": None,
            "query": None,
            "offset": offset,
            "limit": limit,
            "total": total,
            "count": len(keys),
            "next_offset": end if end < total else None,
        }
        rows = page.get("commands")
        for name, value in metadata.items():
            if name not in page or page[name] != value:
                raise ValueError(f"Unexpected liris commands {name} at offset {offset} (expected {value!r})")
        if not isinstance(rows, list) or len(rows) != len(keys):
            raise ValueError(f"Wrong number of liris commands results at offset {offset}")
        for row, (workspace, verb) in zip(rows, keys):
            if not isinstance(row, dict) or (row.get("workspace"), row.get("verb")) != (workspace, verb):
                raise ValueError(f"Expected liris {workspace} {verb} in discovery at offset {offset}")
            entries.append(_normalize(row, workspace, verb, inventory[(workspace, verb)]))

    _add_summaries(entries)
    return entries
