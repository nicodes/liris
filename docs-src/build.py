#!/usr/bin/env python3
"""Generate and verify the GitHub Pages site from the README and Liris CLI."""

from __future__ import annotations

import argparse
from contextlib import ExitStack, contextmanager
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import sys
from tempfile import NamedTemporaryFile, TemporaryDirectory

# Running the builder should not write Python caches beside the source files.
sys.dont_write_bytecode = True

import verify


ROOT = Path(__file__).resolve().parents[1]
MANIFEST = ".liris-generated.json"
PUBLISH_BACKUP = ".liris-publish"


def generate(root: Path, binary: Path, output: Path) -> None:
    import commands
    import examples
    import manual
    import website

    rows = commands.catalog(binary)
    chapters = manual.chapters(root / "README.md")
    cards = examples.build(binary, output)
    website.render(output, binary, rows, chapters, cards)
    marker = output / ".nojekyll"
    if not marker.exists() and not marker.is_symlink():
        marker.touch()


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


def file_hash(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for chunk in iter(lambda: source.read(65536), b""):
            digest.update(chunk)
    return digest.hexdigest()


def describe_errors(message: str, errors: list[str]) -> ValueError:
    details = errors[:20]
    if len(errors) > len(details):
        details.append(f"… and {len(errors) - len(details)} more")
    return ValueError(message + "\n" + "\n".join(details))


def stage_manifest(output: Path) -> dict[str, str]:
    entries = tree(output)
    errors = [f"{name} is a {kind}" for name, kind in entries.items() if kind not in {"file", "directory"}]
    for name in (".nojekyll", "index.html"):
        if entries.get(name) != "file":
            errors.append(f"{name} is missing or is not a regular file")
    for name in (MANIFEST, PUBLISH_BACKUP):
        if name in entries:
            errors.append(f"{name} is reserved for publication")
    if errors:
        raise describe_errors("Invalid generated files", errors)

    verify.check(output)
    hashes = {name: file_hash(output / name) for name, kind in entries.items() if kind == "file"}
    manifest = output / MANIFEST
    manifest.write_text(json.dumps(hashes, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    return {**hashes, MANIFEST: file_hash(manifest)}


def read_manifest(root: Path, entries: dict[str, str]) -> dict[str, str]:
    if MANIFEST not in entries:
        return {}
    if entries[MANIFEST] != "file":
        raise ValueError(f"{root / MANIFEST} must be a regular file")
    try:
        hashes = json.loads((root / MANIFEST).read_text(encoding="utf-8"))
        if not isinstance(hashes, dict):
            raise ValueError("expected an object of paths and file hashes")
        for name, value in hashes.items():
            parts = name.split("/")
            if (
                parts[0] in {MANIFEST, PUBLISH_BACKUP} or "\\" in name or "\x00" in name
                or any(part in ("", ".", "..") for part in parts)
            ):
                raise ValueError(f"invalid generated path {name!r}")
            if not isinstance(value, str) or not re.fullmatch(r"[a-f0-9]{64}", value):
                raise ValueError(f"invalid file hash for {name!r}")
    except (UnicodeError, ValueError) as error:
        raise ValueError(f"Invalid ownership file {root / MANIFEST}. {error}") from error
    return hashes


def check_current(root: Path, output: Path, hashes: dict[str, str]) -> None:
    actual = tree(root)
    expected = tree(output)
    errors = []
    for name in sorted(set(actual) | set(expected)):
        if name not in actual:
            errors.append(f"missing docs/{name}")
        elif name not in expected:
            errors.append(f"unexpected docs/{name}")
        elif actual[name] != expected[name]:
            errors.append(f"docs/{name} is a {actual[name]}, expected {expected[name]}")
        elif expected[name] == "file":
            if file_hash(root / name) != hashes[name]:
                errors.append(f"changed docs/{name}")
            # Git tracks the executable bit. Read/write permissions depend on the checkout.
            if (root / name).stat().st_mode & stat.S_IXUSR:
                errors.append(f"docs/{name} is executable")
    if errors:
        raise describe_errors("The published docs differ from a fresh build", errors)


def publish(root: Path, output: Path, hashes: dict[str, str]) -> None:
    with publication(root) as (backup, undo):
        publish_tree(root, output, hashes, backup, undo)


def publish_tree(
    root: Path, output: Path, hashes: dict[str, str], backup: Path, undo: ExitStack,
) -> None:
    existing = tree(root)
    owned = read_manifest(root, existing)
    writes = set()
    obsolete = []
    errors = []

    for name, digest in hashes.items():
        for parent in PurePosixPath(name).parents:
            component = parent.as_posix()
            if component in existing and existing[component] != "directory":
                errors.append(f"docs/{component} blocks the generated path docs/{name}")
                break
        else:
            kind = existing.get(name)
            if kind is None:
                writes.add(name)
            elif kind != "file":
                errors.append(f"docs/{name} is a {kind}")
            else:
                current = file_hash(root / name)
                if current == digest and not (root / name).stat().st_mode & stat.S_IXUSR:
                    continue
                if name == MANIFEST or owned.get(name) == current:
                    writes.add(name)
                else:
                    errors.append(f"docs/{name} is unrelated or has local edits")

    for name in sorted(set(owned) - set(hashes)):
        if name not in existing:
            continue
        if existing[name] == "file" and file_hash(root / name) == owned[name]:
            obsolete.append(name)
        else:
            errors.append(f"obsolete docs/{name} has local edits or is no longer a regular file")

    if errors:
        raise describe_errors("The build would overwrite or remove existing content", errors)

    order = sorted(writes - {MANIFEST}) + obsolete
    if MANIFEST in writes:
        order.append(MANIFEST)
    new_directories = {
        parent for name in writes for parent in PurePosixPath(name).parents
        if parent.parts and parent.as_posix() not in existing
    }
    for parent in sorted(new_directories, key=lambda path: (len(path.parts), path)):
        undo.callback(remove_empty_directory, root / parent)

    # Same-filesystem links let rollback restore the original files without copying bytes.
    for name in order:
        if name in existing:
            saved = backup / name
            saved.parent.mkdir(parents=True, exist_ok=True)
            os.link(root / name, saved, follow_symlinks=False)

    for name in order:
        target = root / name
        saved = backup / name if name in existing else None
        undo.callback(restore_file, target, saved)
        if name in writes:
            publish_file(output / name, target)
            continue
        target.unlink()
        parent = target.parent
        while parent != root and not any(parent.iterdir()):
            mode = stat.S_IMODE(parent.stat().st_mode)
            parent.rmdir()
            undo.callback(restore_directory, parent, mode)
            parent = parent.parent


@contextmanager
def publication(root: Path):
    if root.is_symlink() or (root.exists() and not root.is_dir()):
        raise ValueError(f"{root} must be a regular directory")
    created_root = not root.exists()
    root.mkdir(exist_ok=True)
    backup = root / PUBLISH_BACKUP
    try:
        backup.mkdir(mode=0o700)
    except FileExistsError as error:
        raise ValueError(f"{backup} already exists. Check for an active publication or saved rollback files.") from error

    keep_backup = False
    undo = ExitStack()
    try:
        yield backup, undo
    except BaseException as error:
        try:
            undo.close()
        except OSError as rollback_error:
            keep_backup = True
            raise OSError(
                f"{error}\nRollback also failed: {rollback_error}\nRemaining rollback files are in {backup}."
            ) from error
        raise
    else:
        undo.pop_all()
    finally:
        if not keep_backup:
            shutil.rmtree(backup)
            if created_root:
                remove_empty_directory(root)


def restore_file(target: Path, saved: Path | None) -> None:
    if saved is None:
        target.unlink(missing_ok=True)
        return
    try:
        if os.path.samestat(target.lstat(), saved.stat()):
            return
    except FileNotFoundError:
        pass
    saved.replace(target)


def restore_directory(path: Path, mode: int) -> None:
    path.mkdir()
    path.chmod(mode)


def remove_empty_directory(path: Path) -> None:
    if not path.is_symlink() and path.is_dir() and not any(path.iterdir()):
        path.rmdir()


def publish_file(source: Path, target: Path) -> None:
    target.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(prefix=".liris-docs-", dir=target.parent, delete=False) as handle:
        staging = Path(handle.name)
        try:
            with source.open("rb") as original:
                shutil.copyfileobj(original, handle)
            handle.close()
            staging.chmod(0o644)
            staging.replace(target)
        finally:
            staging.unlink(missing_ok=True)


def build(root: Path, binary: Path, *, check: bool = False) -> None:
    binary = binary.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise ValueError(f"Liris executable is missing or not executable at {binary}. Pass --liris PATH.")
    with TemporaryDirectory(prefix="liris-docs-") as temporary:
        output = Path(temporary)
        generate(root, binary, output)
        hashes = stage_manifest(output)
        destination = root / "docs"
        if check:
            check_current(destination, output, hashes)
        else:
            publish(destination, output, hashes)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--liris", type=Path, default=ROOT / ".artifacts" / "build" / "liris",
                        help="path to the built Liris executable")
    parser.add_argument("--check", action="store_true", help="compare generated files with docs/ without writing")
    arguments = parser.parse_args(argv)
    try:
        build(ROOT, arguments.liris, check=arguments.check)
    except (OSError, ValueError, RuntimeError) as error:
        print(error, file=sys.stderr)
        return 1
    print("Docs match the current build." if arguments.check else "Generated and verified docs/.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
