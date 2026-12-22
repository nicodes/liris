"""Replay the public example recipes and collect their native exports."""

from __future__ import annotations

import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
from tempfile import TemporaryDirectory
import wave


RECIPES = {
    "canvas": {
        "title": "Night Signal",
        "description": "Set a two-line headline and event details in editable text frames, then render a print layout at its trim size.",
        "alt": "Night Signal electronic music poster with dark type and an orange record on cream paper.",
    },
    "draw": {
        "title": "Paper koi",
        "description": "Build an illustration from editable Bézier paths, a gradient fill, and a handful of shapes.",
        "alt": "An orange and cream koi swims through curved currents on a dark teal background.",
    },
    "photo": {
        "title": "Light ribbons",
        "description": "Paint pressure-sensitive strokes on a raster layer, cut across them with a layer mask, and adjust the exposure.",
        "alt": "Ribbons of coral, amber, cyan, and purple light cross on a deep violet background.",
    },
    "video": {
        "title": "Orbital relay",
        "description": "Guide a moving light around a planet on a Bézier motion path and export it as a looping GIF.",
        "alt": "An animation of an amber relay orbiting a violet planet against a dark star field.",
    },
    "audio": {
        "title": "Glass current",
        "description": "Build a swung pattern with synthesized drums, bass, and keys, repeat it twice on the playlist, and bounce a stereo mix.",
        "alt": "The left and right waveforms of the two-bar stereo mix, drawn in mint and lavender.",
        "sound": "examples/audio.wav",
    },
    "sculpt": {
        "title": "Fluted ceramic",
        "description": "Revolve a vase profile with sixteen radial flutes, add a celadon glaze color, and render the editable model in perspective.",
        "alt": "A mint-green fluted ceramic vase viewed from above its rim against a dark violet backdrop.",
    },
    "docs": {
        "title": "After the rain",
        "description": "Build a two-slide field guide with a title page, speaker notes, and a two-column observation checklist.",
        "alt": "A midnight-blue title slide reads After the rain in large white serif type.",
    },
}


def build(binary: Path, output: Path) -> list[dict[str, str]]:
    """Return example cards and write their assets to the docs tree."""
    recipes = Path(__file__).with_name("examples")
    cards = []
    assets = []
    with TemporaryDirectory(prefix="liris-examples-") as temporary:
        scratch = Path(temporary)
        liris = scratch / "liris"
        liris.symlink_to(binary.resolve(strict=True))
        env = os.environ.copy()
        env["PATH"] = str(scratch) + os.pathsep + env.get("PATH", os.defpath)

        for workspace, metadata in RECIPES.items():
            replay = scratch / workspace
            replay.mkdir()
            commands = (recipes / f"{workspace}.sh").read_text(encoding="utf-8").strip()
            run = subprocess.run(
                ["/bin/sh", "-e"],
                input=commands + "\n",
                cwd=replay,
                env=env,
                encoding="utf-8",
                capture_output=True,
            )
            if run.returncode:
                detail = run.stderr.strip() or f"shell exited with status {run.returncode}"
                raise RuntimeError(f"{workspace} example failed: {detail}")

            result = json.loads(run.stdout.splitlines()[-1])
            project = f"{workspace}.json"
            preview = f"{workspace}.gif" if workspace == "video" else f"{workspace}.png"
            assets.extend((replay / project, replay / preview))
            if workspace == "audio":
                assets.append(replay / "audio.wav")
                render_waveform(liris, replay)
            cards.append(
                {
                    **metadata,
                    "workspace": workspace,
                    "commands": commands,
                    "project": f"examples/{project}",
                    "preview": f"examples/{preview}",
                    "result": json.dumps(result, indent=2),
                }
            )

        destination = output / "examples"
        destination.mkdir(parents=True, exist_ok=True)
        for asset in assets:
            shutil.copyfile(asset, destination / asset.name)
    return cards


def render_waveform(liris: Path, replay: Path) -> None:
    """Turn the 16-bit stereo bounce into two peak envelopes and render in Draw."""
    with wave.open(str(replay / "audio.wav"), "rb") as source:
        if (source.getnchannels(), source.getsampwidth()) != (2, 2):
            raise ValueError("The audio example must bounce 16-bit stereo PCM")
        count = source.getnframes()
        frames = struct.iter_unpack("<hh", source.readframes(count))

    bins = 528
    peaks = [[0] * bins, [0] * bins]
    for index, (left, right) in enumerate(frames):
        column = index * bins // count
        peaks[0][column] = max(peaks[0][column], abs(left))
        peaks[1][column] = max(peaks[1][column], abs(right))
    level = max(max(channel) for channel in peaks)
    if not level:
        raise ValueError("The audio example produced a silent mix")

    grid = "M36 100 L563 100 M36 238 L563 238 "
    grid += " ".join(f"M{x} 34 L{x} 304" for x in (36, 102, 168, 234, 300, 366, 432, 498, 563))
    changes = [
        {"op": "create", "kind": "rectangle", "id": "paper", "x": 0, "y": 0,
         "width": 600, "height": 338, "fill": "#172633"},
        {"op": "create", "kind": "path", "id": "grid", "x": 0, "y": 0,
         "width": 600, "height": 338, "d": grid, "fill": "none", "stroke": "#354652", "stroke_width": 1},
    ]
    for channel, center, color, label in zip(peaks, (100, 238), ("#8ce5c2", "#beaeff"), ("left", "right")):
        path = " ".join(
            f"M{36 + column} {center - amplitude} L{36 + column} {center + amplitude}"
            for column, peak in enumerate(channel)
            if (amplitude := round(59 * peak / level)) > 0
        )
        changes.append(
            {"op": "create", "kind": "path", "id": label, "x": 0, "y": 0,
             "width": 600, "height": 338, "d": path, "fill": "none", "stroke": color, "stroke_width": 1}
        )

    for command, data in (
        (["new", "waveform.json", "--width", "600", "--height", "338"], None),
        (["apply", "waveform.json", "-"], json.dumps(changes)),
        (["render", "waveform.json", "audio.png"], None),
    ):
        subprocess.run(
            [liris, "draw", *command],
            cwd=replay,
            input=data,
            encoding="utf-8",
            stdout=subprocess.DEVNULL,
            check=True,
        )
