#!/usr/bin/env python3
"""Build and verify the documentation site from the README and Liris CLI."""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory

# Running the builder should not write Python caches beside the source files.
sys.dont_write_bytecode = True

import verify


ROOT = Path(__file__).resolve().parents[1]
SITE = Path(".artifacts/site")


def generate(root: Path, binary: Path, output: Path) -> None:
    import commands
    import examples
    import manual
    import website

    rows = commands.catalog(binary)
    chapters = manual.chapters(root / "README.md")
    cards = examples.build(binary, output)
    website.render(output, binary, rows, chapters, cards)


def tree(root: Path) -> dict[str, str]:
    """Read every relative entry without following any symlink."""
    if root.is_symlink() or (root.exists() and not root.is_dir()):
        raise ValueError(f"{root} must be a regular directory")
    entries = {}

    def visit(directory: Path) -> None:
        for child in sorted(directory.iterdir()):
            name = child.relative_to(root).as_posix()
            if child.is_symlink():
                entries[name] = "symlink"
            elif child.is_dir():
                entries[name] = "directory"
                visit(child)
            elif child.is_file():
                entries[name] = "file"
            else:
                entries[name] = "special file"

    if root.is_dir():
        visit(root)
    return entries


def describe_errors(message: str, errors: list[str]) -> ValueError:
    details = errors[:20]
    if len(errors) > len(details):
        details.append(f"… and {len(errors) - len(details)} more")
    return ValueError(message + "\n" + "\n".join(details))


def check_output(output: Path) -> None:
    entries = tree(output)
    errors = [f"{name} is a {kind}" for name, kind in entries.items() if kind not in {"file", "directory"}]
    if entries.get("index.html") != "file":
        errors.append("index.html is missing or is not a regular file")
    if errors:
        raise describe_errors("Invalid generated files", errors)
    verify.check(output)


def build(root: Path, binary: Path) -> Path:
    """Build and verify the whole site, then put it in place of the last one."""
    binary = binary.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise ValueError(f"Liris executable is missing or not executable at {binary}. Pass --liris PATH.")
    site = root / SITE
    site.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(prefix="liris-site-", dir=site.parent) as temporary:
        output = Path(temporary) / "new"
        output.mkdir()
        generate(root, binary, output)
        check_output(output)
        if site.exists():
            site.rename(Path(temporary) / "old")
        output.rename(site)
    return site


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--liris", type=Path, default=ROOT / ".artifacts" / "build" / "liris",
                        help="path to the built Liris executable")
    arguments = parser.parse_args(argv)
    try:
        site = build(ROOT, arguments.liris)
    except (OSError, ValueError, RuntimeError) as error:
        print(error, file=sys.stderr)
        return 1
    print(f"Built and verified the site in {site}. Open it with: python3 -m http.server --directory {site}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
