"""Create the original art, audio, text and mesh for the keyboard replay."""

import math
from pathlib import Path
import struct
import subprocess
import sys
import wave


def seed(binary, directory):
    project = directory / "project.json"

    def run(workspace, verb, *args):
        subprocess.run([binary, workspace, verb, project, *args], check=True,
                       stdout=subprocess.DEVNULL)

    audio = directory / "tone.wav"
    with wave.open(str(audio), "wb") as output:
        output.setparams((1, 2, 44100, 0, "NONE", ""))
        samples = (round(4000 * math.sin(index * math.tau * 440 / 44100))
                   for index in range(4410))
        output.writeframes(b"".join(struct.pack("<h", sample) for sample in samples))

    mesh = directory / "triangle.obj"
    mesh.write_text("v 0 0 0\nv 2 0 0\nv 0 2 0\nf 1 2 3\n", encoding="ascii")

    run("draw", "new", "--width", "600", "--height", "400")
    run("draw", "apply",
        '[{"op":"create","kind":"rectangle","id":"sample","x":70,"y":65,'
        '"width":144,"height":125,"fill":"#4455aa"},{"op":"select","id":"sample"}]')
    run("canvas", "set-board", "main", "--name", "Keyboard fixture")
    run("video", "set-timeline", "--fps", "24", "--frames", "120")
    run("audio", "place", "sound", audio, "--start", "0")
    run("docs", "apply", '[{"op":"add_paragraph","id":"intro","text":"Keyboard fixture"}]')
    run("sculpt", "place", mesh)


if __name__ == "__main__":
    seed(Path(sys.argv[1]).resolve(), Path(sys.argv[2]))
