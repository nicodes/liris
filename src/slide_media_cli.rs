use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use liris::{
    EditBatch, ProjectEdit, ProjectError, ProjectFile, SLIDE_AV_MAX_BYTES, SLIDE_PICTURE_MAX_BYTES,
};
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source};

pub(super) const VERBS: &[&str] = &[
    "read-slide-media",
    "read-slide-playback",
    "set-slide-playback",
    "place-slide-clip",
    "remove-slide-clip",
    "place-slide-picture",
    "replace-slide-picture",
    "set-slide-chart",
    "add-slide-table",
    "read-slide-table",
    "set-slide-table",
    "set-slide-object",
    "move-slide-object",
    "remove-slide-object",
];

pub(super) fn help() -> Value {
    json!({
        "model":"Pictures and charts are placed in a slide-local back-to-front stack above the slide text. The original 8-bit RGB/RGBA PNG or JPEG and crop remain separate. Bounds are left, top, width and height in points on a 960 × 540 slide. Crop gives left, top, right and bottom as fractions of the original picture.",
        "charts":"Chart JSON accepts kind column, bar, line or area, title, categories, series of name and values, legend bottom|top|left|right|none, gridlines and data_labels. Use null for a gap. Each series has the same category count. New charts default to [144,81,672,378] points. Editing chart data keeps saved bounds unless new bounds are supplied.",
        "tables":"Slide tables have a stable object ID and hold 1–24 rows, 1–16 columns and up to 256 cells. Track and cell indices are zero-based. The creation spec takes name, bounds, rows, columns and optional changes. Set-slide-table accepts an array of up to 32 set-cells, insert-track, remove-track, resize-track, distribute-tracks or set-style operations. Insert after uses after: true. Inserted tracks copy the preceding track extent, or the first track at the leading edge. Distribute-tracks equalizes the selected axis while preserving its extent. Omit range for all tracks or pass [first,last] with inclusive ascending indices. Keep_total transfers width from the next column. Cells support multiline text, RGB fill, left/center/right align, top/middle/bottom vertical, and a text_style object for size (6–72 pt), bold, italic and RGB color. Omit text_style to retain it or supply an empty object to inherit. Set-style accepts the preset accent1, grid or none. Changes that would clip text or move the frame beyond the slide are refused.",
        "table_example":[{"op":"set-cells","cells":[{"row":0,"column":0,"text":"Site","align":"left"}]},{"op":"set-style","header_row":true,"banded_rows":true},{"op":"resize-track","axis":"column","index":0,"size":156,"keep_total":true},{"op":"distribute-tracks","axis":"column","range":[0,1]}],
        "exchange":"PPTX, POTX and PPSX use native picture, chart, basic table and manually played PCM WAV or VP8/VP9 WebM parts. Table exchange supports simple rectangular grids, header and row bands, alignment, direct RGB fill and uniform text formatting. Merges, custom borders and margins, rotated or flipped frames and mixed cell typography are refused. Export embeds the original clip data and poster, or creates a play symbol. Chart import reads saved caches and normalizes chart styling. External media references, trims, fades, automatic playback and unsupported formats are refused.",
        "playback":"Set a transition (none, fade, wipe-left or wipe-right) and ordered effects (appear, fade-in, fade-out or pulse). Timing uses integer milliseconds. Effects start on-click, with-previous or after-previous. The initial automatic group begins on entry. Each click releases the next group. Explicit timed advance requires enabling timings during presentation.",
        "clips":"Local 16-bit PCM WAV and VP8/VP9 WebM clips are limited to 4 MiB each. Start each clip explicitly during presentation. The project embeds the normalized data. PDF, PNG and GIF render slide artwork silently.",
        "playback_example":{"transition":{"kind":"fade","duration_ms":450,"on_click":true,"advance_after_ms":1800},"effects":[{"object":"picture","kind":"fade-in","start":"on-click","delay_ms":0,"duration_ms":360}]},
        "limits":{"objects_per_slide":32,"objects_per_deck":512,"picture_bytes":SLIDE_PICTURE_MAX_BYTES,"picture_pixels":8388608,"combined_slide_pixels":16777216,"deck_picture_bytes":12582912,"deck_picture_pixels":134217728,"chart_categories":48,"chart_series":8},
        "batch_example":[{"op":"edit_slide_media","edit":{"kind":"set-chart","slide":"ridge","id":"visits","bounds":[398,85,490,330],"chart":{"kind":"column","title":"Visits","categories":["Mar","Apr","May"],"series":[{"name":"North","values":[12,18,-2]}]}}}],
    })
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    let mut args = vec![
        argument("file", "project-file", true),
        argument("slide", "slide-id", true),
    ];
    let mut opts = vec![option("if-revision", "nonnegative-integer", false)];
    let bounds = || option("bounds", "left,top,width,height-points", false);
    let name = || option("name", "display-name", false);
    let (syntax, example) = match verb {
        "read-slide-media" | "read-slide-playback" => ("FILE SLIDE", "field.json ridge"),
        "place-slide-clip" => {
            args.extend([
                argument("id", "clip-id", true),
                argument("source", "wav-webm-file-or-stdin", true),
            ]);
            opts.extend([bounds(), name()]);
            (
                "FILE SLIDE ID INPUT.wav|INPUT.webm|- [--name TEXT] [--bounds X,Y,W,H]",
                "field.json ridge clip demo.webm",
            )
        }
        "remove-slide-clip" => {
            args.push(argument("id", "clip-id", true));
            ("FILE SLIDE ID", "field.json ridge clip")
        }
        "set-slide-playback" => {
            args.push(argument("source", "playback-json-file-or-stdin", true));
            (
                "FILE SLIDE PLAYBACK.json|-",
                "field.json ridge playback.json --if-revision 4",
            )
        }

        "place-slide-picture" => {
            args.extend([
                argument("id", "stable-object-id", true),
                argument("source", "png-jpeg-file-or-stdin", true),
            ]);
            opts.extend([bounds(), name()]);
            (
                "FILE SLIDE ID PICTURE.png|PICTURE.jpg|- [--bounds X,Y,W,H] [--name TEXT]",
                "field.json ridge view ridge.jpg --bounds 48,92,330,260",
            )
        }
        "replace-slide-picture" => {
            args.extend([
                argument("id", "object-id", true),
                argument("source", "png-jpeg-file-or-stdin", true),
            ]);
            (
                "FILE SLIDE ID PICTURE.png|PICTURE.jpg|-",
                "field.json ridge view ridge-sunset.png",
            )
        }
        "set-slide-chart" => {
            args.extend([
                argument("id", "stable-object-id", true),
                argument("source", "chart-json-file-or-stdin", true),
            ]);
            opts.extend([bounds(), name()]);
            (
                "FILE SLIDE ID CHART.json|- [--bounds X,Y,W,H] [--name TEXT]",
                "field.json ridge visits readings.json --bounds 398,85,490,330",
            )
        }
        "add-slide-table" | "set-slide-table" => {
            args.extend([
                argument("id", "stable-object-id", true),
                argument("source", "table-json-file-or-stdin", true),
            ]);
            (
                "FILE SLIDE ID SPEC.json|-",
                "field.json ridge observations table.json",
            )
        }
        "read-slide-table" => {
            args.push(argument("id", "stable-object-id", true));
            ("FILE SLIDE ID", "field.json ridge observations")
        }
        "set-slide-object" => {
            args.push(argument("id", "object-id", true));
            opts.extend([
                bounds(),
                name(),
                option("crop", "left,top,right,bottom-fractions", false),
            ]);
            (
                "FILE SLIDE ID [--bounds X,Y,W,H] [--name TEXT] [--crop L,T,R,B]",
                "field.json ridge view --crop 0.125,0.1,0.2,0.05",
            )
        }
        "move-slide-object" => {
            args.extend([
                argument("id", "object-id", true),
                argument("index", "zero-based-stack-index", true),
            ]);
            ("FILE SLIDE ID INDEX", "field.json ridge view 0")
        }
        "remove-slide-object" => {
            args.push(argument("id", "object-id", true));
            ("FILE SLIDE ID", "field.json ridge view")
        }
        _ => return None,
    };
    Some(
        json!({"verb":verb,"syntax":format!("liris docs {verb} {syntax} [--if-revision N]"),
        "arguments":args,"options":opts,"examples":[format!("liris docs {verb} {example}")],"slide_media":help()}),
    )
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let count = match verb {
        "read-slide-media" | "read-slide-playback" => 2,
        "place-slide-clip"
        | "place-slide-picture"
        | "replace-slide-picture"
        | "set-slide-chart"
        | "add-slide-table"
        | "set-slide-table"
        | "move-slide-object" => 4,
        _ => 3,
    };
    if args.len() < count || !(args.len() - count).is_multiple_of(2) {
        return Err(format!(
            "Incomplete slide media command. Run liris docs describe {verb}"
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
    let project = ProjectFile::new(&args[0]);
    let snapshot = project.read().map_err(|e| e.to_string())?;
    if revision.is_some_and(|saved| saved != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let slide = &args[1];
    if verb == "read-slide-media" || verb == "read-slide-playback" {
        finish(&flags)?;
        let mut result = if verb == "read-slide-playback" {
            snapshot.document.read_slide_playback(slide)?
        } else {
            snapshot.document.read_slide_media(slide)?
        };
        result["revision"] = json!(snapshot.revision);
        return Ok(Some(result));
    }
    if verb == "read-slide-table" {
        finish(&flags)?;
        let mut value = snapshot.document.read_slide_table(slide, &args[2])?;
        value["revision"] = json!(snapshot.revision);
        return Ok(Some(value));
    }
    if verb == "set-slide-playback" {
        finish(&flags)?;
        let bytes = read_source(&args[2], 64 * 1024, "slide playback JSON")?;
        let playback: Value = serde_json::from_slice(&bytes)
            .map_err(|error| format!("Invalid slide playback JSON: {error}"))?;
        let batch = EditBatch::try_from(vec![
            json!({"op":"set_slide_playback","id":slide,"playback":playback}),
        ])
        .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        let mut result = saved.document.read_slide_playback(slide)?;
        result["revision"] = json!(saved.revision);
        return Ok(Some(result));
    }
    if matches!(verb, "place-slide-clip" | "remove-slide-clip") {
        let id = &args[2];
        let edit = if verb == "place-slide-clip" {
            let source = &args[3];
            let basename = std::path::Path::new(source)
                .file_name()
                .and_then(|v| v.to_str())
                .filter(|v| *v != "-")
                .unwrap_or("Clip");
            let name = flags.remove("--name").unwrap_or(basename);
            let bounds = coordinates(flags.remove("--bounds"))?;
            finish(&flags)?;
            let data = read_source(source, SLIDE_AV_MAX_BYTES, "slide playback clip")?;
            json!({"kind":"place","slide":slide,"id":id,"name":name,"bounds":bounds,"data":STANDARD.encode(data)})
        } else {
            finish(&flags)?;
            json!({"kind":"remove","slide":slide,"id":id})
        };
        let batch = EditBatch::try_from(vec![json!({"op":"edit_slide_av","edit":edit})])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        let mut result = saved.document.read_slide_playback(slide)?;
        result["revision"] = json!(saved.revision);
        return Ok(Some(result));
    }
    let id = &args[2];
    let edit = match verb {
        "place-slide-picture" | "replace-slide-picture" => {
            let mut result = if verb == "place-slide-picture" {
                let source = &args[3];
                let basename = std::path::Path::new(source)
                    .file_name()
                    .and_then(|v| v.to_str())
                    .filter(|v| *v != "-")
                    .unwrap_or("Picture");
                json!({"kind":"place-image","slide":slide,"id":id,"name":flags.remove("--name").unwrap_or(basename),"bounds":coordinates(flags.remove("--bounds"))?})
            } else {
                json!({"kind":"replace-image","slide":slide,"id":id})
            };
            finish(&flags)?;
            result["data"] = json!(STANDARD.encode(read_source(
                &args[3],
                SLIDE_PICTURE_MAX_BYTES,
                "slide picture"
            )?));
            result
        }
        "set-slide-chart" => {
            let name = flags.remove("--name");
            let bounds = coordinates(flags.remove("--bounds"))?;
            finish(&flags)?;
            let bytes = read_source(&args[3], 128 * 1024, "slide chart JSON")?;
            let chart: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("Invalid slide chart JSON: {error}"))?;
            json!({"kind":"set-chart","slide":slide,"id":id,"name":name,"bounds":bounds,"chart":chart})
        }
        "add-slide-table" => {
            let input = read_source(&args[3], 128 * 1024, "slide table JSON")?;
            let spec: NewTable = serde_json::from_slice(&input)
                .map_err(|error| format!("Invalid slide table JSON: {error}"))?;
            json!({"kind":"add-table","slide":slide,"id":id,
                "name":spec.name,"bounds":spec.bounds,"rows":spec.rows,
                "columns":spec.columns,"changes":spec.changes})
        }
        "set-slide-table" => {
            let input = read_source(&args[3], 128 * 1024, "slide table changes JSON")?;
            let changes: Vec<Value> = serde_json::from_slice(&input)
                .map_err(|error| format!("Invalid slide table changes JSON: {error}"))?;
            json!({"kind":"set-table","slide":slide,"id":id,"changes":changes})
        }
        "set-slide-object" => {
            let name = flags.remove("--name");
            let bounds = coordinates(flags.remove("--bounds"))?;
            let crop = coordinates(flags.remove("--crop"))?;
            if name.is_none() && bounds.is_none() && crop.is_none() {
                return Err("Expected --name, --bounds or --crop".into());
            }
            json!({"kind":"set-object","slide":slide,"id":id,"name":name,"bounds":bounds,"crop":crop})
        }
        "move-slide-object" => json!({"kind":"move-object","slide":slide,"id":id,
            "index":args[3].parse::<usize>().map_err(|_|"Expected a zero-based stack index")?}),
        "remove-slide-object" => json!({"kind":"remove-object","slide":slide,"id":id}),
        _ => return Err("Unknown slide media command".into()),
    };
    finish(&flags)?;
    let batch = EditBatch::try_from(vec![json!({"op":"edit_slide_media","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    let mut result = if matches!(verb, "add-slide-table" | "set-slide-table") {
        saved.document.read_slide_table(slide, id)?
    } else {
        saved.document.read_slide_media(slide)?
    };
    result["revision"] = json!(saved.revision);
    Ok(Some(result))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct NewTable {
    name: String,
    bounds: [f32; 4],
    rows: usize,
    columns: usize,
    #[serde(default)]
    changes: Vec<Value>,
}

fn coordinates(raw: Option<&str>) -> Result<Option<[f32; 4]>> {
    raw.map(|raw| {
        let values = raw
            .split(',')
            .map(|value| value.trim().parse::<f32>())
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| "Expected four finite comma-separated coordinates")?;
        let values: [f32; 4] = values
            .try_into()
            .map_err(|_| "Expected four comma-separated coordinates")?;
        if !values.iter().all(|v| v.is_finite()) {
            return Err("Expected four finite coordinates".into());
        }
        Ok(values)
    })
    .transpose()
}

fn finish(flags: &BTreeMap<&str, &str>) -> Result<()> {
    if let Some((flag, _)) = flags.first_key_value() {
        return Err(format!("Unknown slide media option {flag}"));
    }
    Ok(())
}
