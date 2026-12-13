<!-- Generated from private documentation source. Do not edit directly. Source SHA256: b6706de8a708e6df71fe9224e28755a1bd739a08fa8ed151d1a85f74b858a267 -->

# Liris

Create a local vector document, edit its layers and export an SVG from the shell. The current development build supports rectangles, ellipses and paths.

Use `liris help` for the list of workspaces and their implementation status. The illustration commands live under `liris draw`. Existing `liris vector` commands remain compatible.

## Getting started

From a checkout with Mise 2026.9.12 and a native linker installed, use `mise run help` for the task list, `mise run setup` to prepare dependencies, `mise run build` to build and verify the executable and `mise run test` for checks. For a development executable outside Mise, use Rust 1.94.0 with `cargo build --locked --target-dir target` and run `target/debug/liris` in place of `liris` below.

```sh
liris draw describe create
liris draw new lake.json --width 960 --height 720
liris draw create lake.json ellipse sun --x 484 --y 70 --width 292 --height 292 --fill '#fa5737'
liris draw create lake.json path ridge --x 0 --y 200 --width 960 --height 300 --d 'M 0 300 L 510 0 L 960 300 Z' --fill '#567c66' --stroke '#284333' --stroke-width 2
liris draw points lake.json ridge
liris draw move-point lake.json ridge --segment 1 --point 0 --x 480 --y 20
liris draw select lake.json sun
liris draw selection lake.json
liris draw set lake.json @selection --fill '#f6b942'
liris draw inspect lake.json
liris draw export lake.json lake.svg
```

Each command opens the specified project. Coordinates are pixels from the upper left of the canvas. For an ellipse, x and y locate the upper left of its bounding box. The first layer is at the back. Use `liris draw help` for commands and options.

Paths accept absolute M, L, Q, C and Z commands with local coordinates. Segment indices count every command from zero, including M and Z. Point indices count coordinate pairs within a segment from zero. The last pair is the anchor. Earlier pairs are control points. Set the fill and stroke separately using hex colors or `none`. Use `liris draw describe VERB` for structured command details.

## Import an SVG

Create an editable project from an SVG. The destination must be new. Use `-` for standard input.

```sh
liris draw import imported.json lake.svg
liris draw set imported.json ridge --fill-rule evenodd
liris draw points imported.json ridge
liris draw export imported.json revised.svg
```

The importer accepts UTF-8 SVG up to 4 MiB with a whole-pixel viewport. It reads rectangles, circles, ellipses, lines, polylines, polygons and paths. It expands relative commands, repeated pairs, horizontal and vertical segments and smooth curves into editable absolute commands. Each imported path has a 512 KiB and 32,768 segment limit. It flattens simple groups and supports translation, positive axis scaling, solid paint, and nonzero or even-odd fill rules. Imported path coordinates remain local to the original SVG frame. Unsupported features such as elliptical arcs, text, external images, gradients and rotations produce errors. Export writes visible layers only. Use the project file to retain hidden layers, locks and history.

## Batch edits

```sh
liris draw apply lake.json '[{"op":"move","id":"sun","x":410,"y":50},{"op":"set","id":"sun","opacity":0.8}]'
liris draw undo lake.json
liris draw redo lake.json
```

Pass `-` instead of a JSON array to read it from standard input. An entire batch commits as one revision. An invalid step rejects the batch. The target `@selection` uses the selection at the start of the batch. Pass `--if-revision N` with an edit to reject changes since the revision returned by inspection.

Project files keep up to 50 undo steps. To stay within 32 MiB, Liris drops the oldest undo steps first, then the farthest redo steps. If the current document alone exceeds the limit, the write fails and the saved file stays intact. A sibling `.liris-lock` file coordinates concurrent edits. New projects and SVG exports refuse to replace files. Use `liris draw export lake.json -` for SVG on standard output. Other Draw commands emit JSON. Errors return a nonzero exit status and JSON on standard error.
