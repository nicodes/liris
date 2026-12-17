"""Verify the browser replay and the saved outputs."""

import json
from pathlib import Path
import re
import struct
import sys
import wave
from xml.etree import ElementTree


def verify(directory):
    log = (directory / "browser.log").read_text(encoding="utf-8")
    match = re.search(r'\{"passed":"studio-keyboard","results":\[[^\n]*\]\}', log)
    if match is None:
        raise SystemExit("Keyboard replay did not finish. Check browser.log.")
    results = json.loads(match[0])["results"]
    modes = {"canvas", "draw", "photo", "video", "audio", "sculpt", "docs"}
    assert len(results) == 14
    assert {(row["width"], row["mode"]) for row in results} == {
        (width, mode) for width in (1240, 320) for mode in modes
    }
    peaks = []
    for width in (1240, 320):
        for mode in ("canvas", "draw", "photo"):
            svg = ElementTree.parse(directory / f"{mode}-{width}.svg").getroot()
            assert svg.tag == "{http://www.w3.org/2000/svg}svg"
            shape = svg.find(".//{http://www.w3.org/2000/svg}rect")
            if mode == "draw":
                assert float(shape.attrib["x"]) == width / 10
            if mode == "photo":
                assert float(shape.attrib["width"]) == width / 10 + 40
        png = (directory / f"video-{width}.png").read_bytes()
        assert png.startswith(b"\x89PNG\r\n\x1a\n") and b"IEND" in png[-12:]
        with wave.open(str(directory / f"audio-{width}.wav"), "rb") as mix:
            assert (mix.getnchannels(), mix.getframerate(), mix.getnframes()) == (2, 44100, 4410)
            samples = mix.readframes(mix.getnframes())
        peaks.append(max(abs(value) for (value,) in struct.iter_unpack("<h", samples)))
        model = (directory / f"sculpt-{width}.obj").read_text(encoding="utf-8")
        assert any(line.startswith("f ") for line in model.splitlines())
        text = (directory / f"docs-{width}.txt").read_text(encoding="utf-8")
        assert text.strip() == f"Keyboard document {width}"
    assert peaks[0] > peaks[1] > 0
    print("Verified 14 keyboard edits, undo/redo operations and saved outputs.")


if __name__ == "__main__":
    verify(Path(sys.argv[1]))
