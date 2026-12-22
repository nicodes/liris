"""Replay the revision workflow and publish the verified Alpine example."""

import json
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory


ART = Path(__file__).with_name("art")


def run_draw(binary: Path, work: Path, arguments: tuple[str, ...], data: bytes = b""):
    return subprocess.run(
        [binary, "draw", *arguments],
        cwd=work,
        input=data,
        capture_output=True,
        timeout=30,
    )


def json_line(payload: bytes, step: str) -> tuple[str, dict]:
    text = payload.decode("utf-8").rstrip("\r\n")
    try:
        record = json.loads(text)
    except ValueError as error:
        raise RuntimeError(f"Alpine {step} did not emit valid JSON") from error
    if not isinstance(record, dict) or "\n" in text or "\r" in text:
        raise RuntimeError(f"Alpine {step} must emit one JSON object on one line")
    return text, record


def build(binary: Path, output: Path) -> dict[str, str]:
    binary = binary.resolve(strict=True)
    with TemporaryDirectory(prefix="liris-alpine-") as temporary:
        work = Path(temporary)

        def draw(*arguments: str, revision: int, data: bytes = b"") -> str:
            step = arguments[0]
            result = run_draw(binary, work, arguments, data)
            if result.returncode:
                detail = result.stderr.decode("utf-8").strip() or f"exit status {result.returncode}"
                raise RuntimeError(f"Alpine {step} failed: {detail}")
            line, record = json_line(result.stdout, step)
            if record.get("revision") != revision:
                raise RuntimeError(f"Alpine {step} expected revision {revision}: {line}")
            return line

        for name in ("alpine.svg", "twilight.json"):
            shutil.copyfile(ART / name, work / name)
        project = work / "alpine.json"
        palette = (work / "twilight.json").read_bytes()
        apply = ("apply", project.name, "-", "--if-revision", "0")

        imported = draw("import", project.name, "alpine.svg", revision=0)
        original_project = project.read_bytes()
        if json.loads(original_project).get("revision") != 0:
            raise RuntimeError("The initial Alpine project must be at revision 0")

        draw("render", project.name, "alpine.png", "--if-revision", "0", revision=0)
        original_image = (work / "alpine.png").read_bytes()
        applied = draw(*apply, revision=1, data=palette)
        rendered = draw("render", project.name, "twilight.png", "--if-revision", "1", revision=1)
        twilight_image = (work / "twilight.png").read_bytes()
        if twilight_image == original_image:
            raise RuntimeError("The twilight edit left the Alpine render unchanged")

        current_project = project.read_bytes()
        stale = run_draw(binary, work, apply, palette)
        conflict, diagnostic = json_line(stale.stderr, "revision conflict")
        if not stale.returncode or stale.stdout or "revision conflict" not in str(diagnostic.get("error", "")).lower():
            raise RuntimeError("The stale Alpine edit must return a revision conflict")
        if project.read_bytes() != current_project:
            raise RuntimeError("The stale Alpine edit changed the saved project")

        undone = draw("undo", project.name, "--if-revision", "1", revision=2)
        draw("render", project.name, "restored.png", "--if-revision", "2", revision=2)
        if (work / "restored.png").read_bytes() != original_image:
            raise RuntimeError("Undo did not restore the original Alpine render")

        destination = output / "examples"
        destination.mkdir(parents=True, exist_ok=True)
        for name in ("alpine.svg", "twilight.json", "alpine.png", "twilight.png"):
            shutil.copyfile(work / name, destination / name)
        (destination / project.name).write_bytes(original_project)

    return {"import": imported, "apply": applied, "render": rendered, "undo": undone, "conflict": conflict}
