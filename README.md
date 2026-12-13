<!-- Generated from private documentation source. Do not edit directly. Source SHA256: bcbf23bc72f5d98a1714fd29bfd1c3539aa06ad83ac1841bc9a59cdacd9386d2 -->

# Liris

Create a local vector document, edit its layers and export an SVG from the shell. The current development build supports rectangles and ellipses.

## Getting started

From a checkout with Mise 2026.9.12 and a native linker installed, use `mise run help` for the task list, `mise run setup` to prepare dependencies, `mise run build` to build and verify the executable and `mise run test` for checks. For a development executable outside Mise, use Rust 1.94.0 with `cargo build --locked --target-dir target` and run `target/debug/liris` in place of `liris` below.

```sh
liris vector new lake.json --width 960 --height 720
liris vector create lake.json ellipse sun --x 484 --y 70 --width 292 --height 292 --fill '#fa5737'
liris vector select lake.json sun
liris vector selection lake.json
liris vector set lake.json @selection --fill '#f6b942'
liris vector inspect lake.json
liris vector export lake.json lake.svg
```

Each command opens the specified project. Coordinates are pixels from the upper left of the canvas. For an ellipse, x and y locate the upper left of its bounding box. The first layer is at the back. Use `liris vector help` for commands and options.

## Batch edits

```sh
liris vector apply lake.json '[{"op":"move","id":"sun","x":410,"y":50},{"op":"set","id":"sun","opacity":0.8}]'
liris vector undo lake.json
liris vector redo lake.json
```

Pass `-` instead of a JSON array to read it from standard input. An entire batch commits as one revision. An invalid step rejects the batch. The target `@selection` uses the selection at the start of the batch. Pass `--if-revision N` with an edit to reject changes since the revision returned by inspection.

Project files keep up to 50 undo steps. A sibling `.liris-lock` file coordinates concurrent edits. New projects and SVG exports refuse to replace files. Use `liris vector export lake.json -` for SVG on standard output. Other vector commands emit JSON. Errors return a nonzero exit status and JSON on standard error.
