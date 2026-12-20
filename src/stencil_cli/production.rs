use std::{collections::BTreeMap, path::Path};

use liris::{
    MAX_STENCIL_KERF_MM, MAX_STENCIL_KERF_VERTICES, MAX_STENCIL_MAP_COLUMNS, MAX_STENCIL_SHEETS,
    ProjectFile, STENCIL_FLATTEN_MM, STENCIL_MAP_DEFAULT_COLUMNS, StencilKerfMode,
    StencilProduction, StencilTiles,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option, write_binary_stdout};

use super::{apply, pinned};

pub(super) const VERBS: &[&str] = &[
    "set-stencil-production",
    "set-stencil-mat",
    "remove-stencil-mat",
    "assign-stencil-mat",
    "release-stencil-mat",
    "preview-stencil-mat",
    "read-stencil-production",
    "export-stencil-sheet",
    "dry-run-stencil",
    "read-stencil-sheet-map",
    "export-stencil-sheet-map",
];

pub(crate) fn help() -> Value {
    json!({
        "units":"Millimetres. Sheet-local coordinates have their origin at the upper left; DXF uses lower-left origin with Y increasing up. Sheets are numbered from 1 in row-major order.",
        "kerf":"A nonnegative full cut width. A positive value expands material outward by half that width, shrinks holes and merges overlapping material regions. Acute corners have a miter limit of four. Artwork stays editable; paths beyond the original design sheet fail with a bounds diagnostic.",
        "kerf_mode":"Merge expands the union of filled regions and removes collapsed holes. Separate offsets each filled component independently and retains collapsed holes at their original geometry for comparison. Preview and dry-run reports list affected hole bounds and combined material regions. Both modes keep the source editable.",
        "tiling":"The pitch is stock size minus overlap. Last sheets shrink to the design page edge. Crossing cut paths are clipped open, with no added boundary cuts. Neighboring sheets share geometry within their overlap.",
        "registration":"Optional brackets and overlap centerlines are separate visual SVG groups and DXF layers. The overlap centerline aligns at the same page coordinate on both sheets.",
        "dry_run":"Deterministic sheet-local paths with travel, cut lengths and geometric order. Closed contours include their closing edge. The motion geometry includes only the CUT layer. It has no operations for device setup or execution.",
        "manual_mats":"Name stock mats with independent dimensions. Assign a stable piece ID from read-stencil-production; a piece contains one imported silhouette and all of its contours. Assigned pieces retain holes and are packed in source order without rotation, leaving 1 mm between their bounding boxes. Other pieces keep their automatic sheet layout. Empty manual mats do not produce cut sheets. Use the preview to check assignment or mat size conflicts.",
        "sheet_map":"Review all prepared sheets in numbered order at common scale. Wrap by 1–12 columns. Each open cut has two endpoints; corners count against both bordering sides. SVG maps are review illustrations.",
        "exchange":"SVG and DXF use the same flattened design geometry, with separate cut, registration and overlap groups or layers. DXF is a millimetre LWPOLYLINE drawing.",
        "limits":{"sheet_count":MAX_STENCIL_SHEETS,"kerf_mm":[0, MAX_STENCIL_KERF_MM],
            "max_kerf_input_vertices":MAX_STENCIL_KERF_VERTICES,"flatten_tolerance_mm":STENCIL_FLATTEN_MM},
        "batch_example":[{"op":"edit_stencil","edit":{"kind":"set_production","production":{
            "kerf":0.8,"tiles":{"width":36,"height":30,"overlap":5},"registration":true
        }}}]
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    let file = argument("file", "project-file", true);
    let sheet = || option("sheet", "one-based-sheet-number", false);
    let (arguments, mut options, syntax, example) = match verb {
        "set-stencil-production" => (
            vec![file],
            vec![
                option("kerf", "millimetres", false),
                option("kerf-mode", "merge|separate", false),
                option("tiling", "single|tiles", false),
                option("tile-width", "millimetres", false),
                option("tile-height", "millimetres", false),
                option("overlap", "millimetres", false),
                option("registration", "true|false", false),
            ],
            "FILE [--kerf MM] [--kerf-mode merge|separate] [--tiling single|tiles] [--tile-width MM --tile-height MM] [--overlap MM] [--registration BOOL]",
            "paper.json --kerf 0.8 --tile-width 36 --tile-height 30 --overlap 5 --registration true",
        ),
        "set-stencil-mat" => (
            vec![file],
            vec![
                option("mat", "mat-id", true),
                option("width", "millimetres", true),
                option("height", "millimetres", true),
            ],
            "FILE --mat ID --width MM --height MM",
            "paper.json --mat blue-stock --width 70 --height 45",
        ),
        "remove-stencil-mat" => (
            vec![file],
            vec![option("mat", "empty-mat-id", true)],
            "FILE --mat ID",
            "paper.json --mat blue-stock",
        ),
        "assign-stencil-mat" => (
            vec![file],
            vec![
                option("piece", "piece-id", true),
                option("mat", "mat-id", true),
            ],
            "FILE --piece ID --mat ID",
            "paper.json --piece contour-2 --mat blue-stock",
        ),
        "release-stencil-mat" => (
            vec![file],
            vec![option("piece", "piece-id", true)],
            "FILE --piece ID",
            "paper.json --piece contour-2",
        ),
        "preview-stencil-mat" => (
            vec![file],
            vec![
                option("piece", "piece-id", false),
                option("mat", "mat-id", false),
                option("width", "millimetres", false),
                option("height", "millimetres", false),
            ],
            "FILE (--piece ID [--mat ID] | --mat ID --width MM --height MM)",
            "paper.json --piece contour-2 --mat blue-stock",
        ),
        "read-stencil-production" => (
            vec![file],
            vec![sheet()],
            "FILE [--sheet N]",
            "paper.json --sheet 2",
        ),
        "export-stencil-sheet" => (
            vec![
                file,
                argument("output", "new-svg-or-dxf-file-or-stdout", true),
            ],
            vec![sheet(), option("format", "svg|dxf", false)],
            "FILE OUTPUT.svg|OUTPUT.dxf|- [--sheet N] [--format svg|dxf]",
            "paper.json sheet-2.dxf --sheet 2",
        ),
        "read-stencil-sheet-map" => (
            vec![file],
            vec![option("columns", "wrapping-columns-1-to-12", false)],
            "FILE [--columns N]",
            "paper.json --columns 3",
        ),
        "export-stencil-sheet-map" => (
            vec![file, argument("output", "new-svg-file-or-stdout", true)],
            vec![option("columns", "wrapping-columns-1-to-12", false)],
            "FILE OUTPUT.svg|- [--columns N]",
            "paper.json sheet-map.svg --columns 3",
        ),
        "dry-run-stencil" => (
            vec![file],
            vec![sheet()],
            "FILE [--sheet N]",
            "paper.json --sheet 2",
        ),
        _ => return None,
    };
    let guarded = verb.ends_with("-stencil-mat") || verb == "export-stencil-sheet-map";
    options.push(option("if-revision", "nonnegative-integer", guarded));
    let revision = if guarded {
        "--if-revision N"
    } else {
        "[--if-revision N]"
    };
    let example_revision = if guarded { " --if-revision 4" } else { "" };
    Some(json!({
        "verb":verb,"syntax":format!("liris sculpt {verb} {syntax} {revision}"),
        "arguments":arguments,"options":options,"examples":[format!("liris sculpt {verb} {example}{example_revision}")],
        "production":help()
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let count = if matches!(verb, "export-stencil-sheet" | "export-stencil-sheet-map") {
        2
    } else {
        1
    };
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Missing stencil arguments or option values. Run liris sculpt describe {verb}"
        ));
    }
    let mut flags = BTreeMap::new();
    for pair in args[count..].chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated option {}", pair[0]));
        }
    }
    let revision = flags
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "Invalid revision")?;
    if verb == "export-stencil-sheet-map" && revision.is_none() {
        return Err("Stencil sheet map export requires --if-revision".into());
    }
    let project = ProjectFile::new(&args[0]);
    let snapshot = pinned(&project, revision)?;
    if verb.ends_with("-stencil-mat") {
        let revision = revision.ok_or("Manual stencil mat commands require --if-revision")?;
        let edit = mat_edit(verb, &mut flags)?;
        unknown(&flags)?;
        let change = json!({"op":"edit_stencil","edit":edit});
        let (mut result, revision) = if verb == "preview-stencil-mat" {
            (snapshot.document.preview_edit(change)?, revision)
        } else {
            let saved = apply(&project, Some(revision), vec![change])?;
            (
                saved.document.read_stencil_production(None)?,
                saved.revision,
            )
        };
        result["revision"] = json!(revision);
        return Ok(Some(result));
    }
    if verb == "set-stencil-production" {
        let mut settings = snapshot.document.stencil_production_settings()?;
        edit_settings(&mut settings, flags)?;
        let changes = vec![json!({"op":"edit_stencil","edit":{
            "kind":"set_production","production":settings
        }})];
        let saved = apply(&project, Some(snapshot.revision), changes)?;
        let report = saved.document.read_stencil_production(None)?;
        return Ok(Some(json!({
            "revision":saved.revision,"settings":settings,"topology":report["topology"]
        })));
    }

    if matches!(verb, "read-stencil-sheet-map" | "export-stencil-sheet-map") {
        let columns = flags
            .remove("--columns")
            .map(str::parse::<usize>)
            .transpose()
            .map_err(|_| format!("--columns must be between 1 and {MAX_STENCIL_MAP_COLUMNS}"))?
            .unwrap_or(STENCIL_MAP_DEFAULT_COLUMNS);
        unknown(&flags)?;
        let mut report = if verb == "read-stencil-sheet-map" {
            snapshot.document.read_stencil_sheet_map(columns)?
        } else {
            let output = &args[1];
            if output == "-" {
                let svg = snapshot.document.export_stencil_sheet_map(columns)?;
                return write_binary_stdout(svg.as_bytes());
            }
            let path = Path::new(output);
            if !path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
            {
                return Err("Stencil sheet map output requires an .svg filename or -".into());
            }
            let bytes = snapshot
                .write_stencil_sheet_map(path, columns)
                .map_err(|error| error.to_string())?;
            json!({"output":output,"bytes":bytes,"format":"svg","columns":columns,"unit":"mm"})
        };
        report["revision"] = json!(snapshot.revision);
        return Ok(Some(report));
    }

    let sheet = flags
        .remove("--sheet")
        .map(str::parse::<usize>)
        .transpose()
        .map_err(|_| "--sheet must be a positive integer")?;
    let mut result = match verb {
        "read-stencil-production" => {
            unknown(&flags)?;
            snapshot.document.read_stencil_production(sheet)?
        }
        "dry-run-stencil" => {
            unknown(&flags)?;
            snapshot.document.dry_run_stencil(sheet.unwrap_or(1))?
        }
        "export-stencil-sheet" => {
            let output = &args[1];
            let path = Path::new(output);
            let format = flags.remove("--format");
            unknown(&flags)?;
            let extension = path
                .extension()
                .and_then(|value| value.to_str())
                .map(str::to_ascii_lowercase);
            let kind = format.or(extension.as_deref()).unwrap_or("svg");
            if !matches!(kind, "svg" | "dxf") {
                return Err("stencil sheet export requires SVG or DXF".into());
            }
            let dxf = kind == "dxf";
            let sheet = sheet.unwrap_or(1);
            if output == "-" {
                let data = snapshot.document.export_stencil_sheet(sheet, dxf)?;
                return write_binary_stdout(data.as_bytes());
            }
            if extension.as_deref() != Some(kind) {
                return Err("stencil sheet export format must match the filename extension".into());
            }
            let bytes = snapshot
                .write_stencil_sheet(path, sheet, dxf)
                .map_err(|error| error.to_string())?;
            json!({"sheet":sheet,"output":output,"bytes":bytes,"format":kind,"unit":"mm"})
        }
        _ => unreachable!("validated stencil production verb"),
    };
    result["revision"] = json!(snapshot.revision);
    Ok(Some(result))
}

fn mat_edit(verb: &str, flags: &mut BTreeMap<&str, &str>) -> Result<Value> {
    if verb == "set-stencil-mat"
        || (verb == "preview-stencil-mat" && !flags.contains_key("--piece"))
    {
        let id = flags.remove("--mat").ok_or("Specify --mat ID")?;
        let width = finite_number(
            flags.remove("--width").ok_or("Specify --width MM")?,
            "--width",
        )?;
        let height = finite_number(
            flags.remove("--height").ok_or("Specify --height MM")?,
            "--height",
        )?;
        return Ok(json!({"kind":"set_mat","id":id,"width":width,"height":height}));
    }
    if verb == "remove-stencil-mat" {
        let id = flags.remove("--mat").ok_or("Specify --mat ID")?;
        return Ok(json!({"kind":"remove_mat","id":id}));
    }
    let piece = flags.remove("--piece").ok_or("Specify --piece ID")?;
    let mat = if verb == "release-stencil-mat" {
        None
    } else {
        flags.remove("--mat")
    };
    if verb == "assign-stencil-mat" && mat.is_none() {
        return Err("Specify --mat ID".into());
    }
    Ok(json!({"kind":"assign_mat","piece":piece,"mat":mat}))
}

fn edit_settings(settings: &mut StencilProduction, mut flags: BTreeMap<&str, &str>) -> Result<()> {
    if flags.is_empty() {
        return Err("provide at least one stencil production setting".into());
    }
    if let Some(kerf) = number(&mut flags, "--kerf")? {
        settings.kerf = kerf;
    }
    if let Some(mode) = flags.remove("--kerf-mode") {
        settings.kerf_mode = match mode {
            "merge" => StencilKerfMode::Merge,
            "separate" => StencilKerfMode::Separate,
            _ => return Err("--kerf-mode expects merge or separate".into()),
        };
    }
    if let Some(value) = flags.remove("--registration") {
        settings.registration = value
            .parse::<bool>()
            .map_err(|_| "--registration expects true or false")?;
    }
    let width = number(&mut flags, "--tile-width")?;
    let height = number(&mut flags, "--tile-height")?;
    let overlap = number(&mut flags, "--overlap")?;
    let tiling = flags.remove("--tiling");
    unknown(&flags)?;
    if tiling == Some("single") {
        if width.is_some() || height.is_some() || overlap.is_some() {
            return Err("single-sheet layout does not accept stock dimensions or overlap".into());
        }
        settings.tiles = None;
    } else if tiling == Some("tiles") || tiling.is_none() {
        let saved = settings.tiles;
        if tiling.is_some() || width.is_some() || height.is_some() || overlap.is_some() {
            settings.tiles = Some(StencilTiles {
                width: width
                    .or(saved.map(|tile| tile.width))
                    .ok_or("tiling requires --tile-width")?,
                height: height
                    .or(saved.map(|tile| tile.height))
                    .ok_or("tiling requires --tile-height")?,
                overlap: overlap.or(saved.map(|tile| tile.overlap)).unwrap_or(0.0),
            });
        }
    } else {
        return Err("--tiling expects single or tiles".into());
    }
    Ok(())
}

fn number(flags: &mut BTreeMap<&str, &str>, key: &str) -> Result<Option<f64>> {
    flags
        .remove(key)
        .map(|raw| finite_number(raw, key))
        .transpose()
}

fn unknown(flags: &BTreeMap<&str, &str>) -> Result<()> {
    if let Some((flag, _)) = flags.first_key_value() {
        return Err(format!("Unknown stencil option {flag}"));
    }
    Ok(())
}
