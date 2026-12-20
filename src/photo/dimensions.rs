use std::{collections::BTreeMap, path::Path};

use liris::{
    EditBatch, PHOTO_MAX_PPI, PHOTO_MIN_PPI, PHOTO_PERSPECTIVE_MAX_COORDINATE, PhotoDimensionEdit,
    PhotoInterpolation, PhotoLensEdge, PhotoPerspectiveCrop, PhotoRadialLens, PhotoResolution,
    ProjectEdit, ProjectError, ProjectFile, Snapshot,
};
use serde_json::{Value, json};

use crate::{Result, argument, finite_number, option};

const PERSPECTIVE: &str = "perspective-crop";
const PERSPECTIVE_PREVIEW: &str = "preview-perspective-crop";
const LENS: &str = "lens-correction";
const LENS_PREVIEW: &str = "preview-lens-correction";
pub(crate) const VERBS: &[&str] = &[
    "read-dimensions",
    "set-density",
    "crop",
    "resize",
    PERSPECTIVE_PREVIEW,
    PERSPECTIVE,
    LENS_PREVIEW,
    LENS,
];

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if matches!(verb, LENS | LENS_PREVIEW) {
        let preview = verb == LENS_PREVIEW;
        let mut options = vec![
            json!({"name":"--distortion","type":"number","required":true,"minimum":-100,"maximum":100}),
            json!({"name":"--edge","type":"enum","required":false,"values":["transparency","extend","black","white"],"default":"transparency"}),
            option("if-revision", "nonnegative-integer", true),
        ];
        let output = if preview {
            options.push(option("output", "new-png-file-or-stdout", false));
            " [--output PNG|-]"
        } else {
            ""
        };
        return Some(json!({
            "verb":verb,
            "syntax":format!("liris photo {verb} PROJECT --distortion N [--edge transparency|extend|black|white] --if-revision N{output}"),
            "arguments":[argument("project","project-file",true)],
            "options":options,
            "examples":[format!("liris photo {verb} architectural-photo.json --distortion -35 --edge transparency --if-revision 0{}", if preview {" --output proof.png"} else {""})],
            "scope":"Manual centered radial correction for one unlocked, unmasked, untransformed full-canvas 8-bit raster. Image size and print density are preserved. Negative amounts can expose edges. Zero leaves the raster unchanged.",
            "sampling":"Premultiplied Catmull–Rom sampling with a one-pixel transition for transparent or solid-filled edges.",
            "behavior":if preview {"Returns geometry without editing. --output writes the exact PNG from the corrected document."} else {"Applies one undoable raster edit. Repeated corrections apply to the current image."}
        }));
    }
    if matches!(verb, PERSPECTIVE | PERSPECTIVE_PREVIEW) {
        let preview = verb == PERSPECTIVE_PREVIEW;
        let mut options = vec![
            json!({"name":"--corners","type":"json-array","required":true,"length":4,"item_type":"pair-of-finite-pixel-coordinates","minimum_coordinate":-PHOTO_PERSPECTIVE_MAX_COORDINATE,"maximum_coordinate":PHOTO_PERSPECTIVE_MAX_COORDINATE}),
            option("width", "positive-integer-px", false),
            option("height", "positive-integer-px", false),
            json!({"name":"--interpolation","type":"enum","required":false,"values":["nearest","bilinear","bicubic"],"default":"bicubic"}),
            option("if-revision", "nonnegative-integer", true),
        ];
        for flag in ["ppi", "x-ppi", "y-ppi"] {
            options.push(json!({"name":format!("--{flag}"),"type":"number","minimum":PHOTO_MIN_PPI,"maximum":PHOTO_MAX_PPI,"required":false}));
        }
        let output = if preview {
            options.push(option("output", "new-png-file-or-stdout", false));
            " [--output PNG|-]"
        } else {
            ""
        };
        return Some(json!({
            "verb":verb,
            "syntax":format!("liris photo {verb} PROJECT --corners JSON [--width N] [--height N] [--interpolation nearest|bilinear|bicubic] [--ppi N | --x-ppi N --y-ppi N] --if-revision N{output}"),
            "arguments":[argument("project","project-file",true)],
            "options":options,
            "examples":[format!("liris photo {verb} scan.json --corners '[[12,10],[98,15],[111,72],[25,82]]' --width 90 --if-revision 0")],
            "corners":"Top-left, top-right, bottom-right, bottom-left in image pixel-edge coordinates. Convex quads can use either winding. A reverse winding mirrors the mapping. Output samples outside the source are transparent.",
            "size":"Output axes default to the longest corresponding opposite edges rounded to whole pixels. With one supplied axis the other preserves the inferred ratio.",
            "behavior":if preview {"Returns geometry without editing. --output writes the exact rectified PNG."} else {"Rectifies one full-canvas Photo raster in one undoable edit."}
        }));
    }
    let (syntax, example, behavior, mut fields) = match verb {
        "read-dimensions" => (
            "",
            "",
            "Reads canvas pixel dimensions, saved density on each axis and physical print dimensions when known.",
            vec![],
        ),
        "set-density" => (
            " --ppi N | --x-ppi N --y-ppi N | --clear true [--keep-print-size true]",
            " --ppi 300",
            "Changes print density without touching pixels, or resamples explicitly to keep the previous print size. Clearing removes the saved PNG density metadata.",
            vec![
                option("clear", "true", false),
                option("keep-print-size", "true", false),
            ],
        ),
        "crop" => (
            " --rect X,Y,WIDTH,HEIGHT [--target WIDTH,HEIGHT] [--ppi N | --x-ppi N --y-ppi N]",
            " --rect 4,3,20,18",
            "Crops the current raster to an in-bounds rectangle. An optional target resamples it by nearest neighbor. The existing density stays saved unless you specify a new one.",
            vec![
                option("rect", "integer-rectangle", true),
                option("target", "integer-size", false),
            ],
        ),
        "resize" => (
            " --width N --height N [--ppi N | --x-ppi N --y-ppi N]",
            " --width 640 --height 480",
            "Resamples the raster by nearest neighbor. Existing density stays saved unless you specify a new one.",
            vec![
                option("width", "integer", true),
                option("height", "integer", true),
            ],
        ),
        _ => return None,
    };
    let writes = verb != "read-dimensions";
    if writes {
        for field in ["ppi", "x-ppi", "y-ppi"] {
            fields.push(
                json!({"name":format!("--{field}"),"type":"number","minimum":PHOTO_MIN_PPI,
                "maximum":PHOTO_MAX_PPI,"required":false}),
            );
        }
    }
    fields.push(option("if-revision", "nonnegative-integer", writes));
    let guard = if writes {
        " --if-revision N"
    } else {
        " [--if-revision N]"
    };
    let example_guard = if writes { " --if-revision 0" } else { "" };
    Some(json!({
        "verb":verb,"syntax":format!("liris photo {verb} PROJECT{syntax}{guard}"),
        "arguments":[argument("project","project-file",true)],"options":fields,
        "examples":[format!("liris photo {verb} artwork.json{example}{example_guard}")],
        "behavior":behavior,
        "pixel_edit_scope":"Requires one unlocked, unmasked, untransformed full-canvas 8-bit raster layer. Density-only edits also work in layered documents.",
        "png_density":"A length unit of meter defines physical size. Unitless density retains pixel aspect only. PNG scale multiplies known metric density so the rendered print size stays approximately constant."
    }))
}

pub(crate) fn view(snapshot: &Snapshot) -> Value {
    let mut output = json!(snapshot.document.photo_dimensions());
    output["revision"] = json!(snapshot.revision);
    output
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [file, flags @ ..] = args else {
        return Err("Specify a native Photo project".into());
    };
    let mut flags = Flags::parse(flags)?;
    let revision = flags
        .take("--if-revision")
        .map(|flag| flag.parse::<u64>())
        .transpose()
        .map_err(|_| "Enter an expected project revision")?;
    let project = ProjectFile::new(file);
    if verb == "read-dimensions" {
        flags.finish()?;
        let snapshot = project.read().map_err(|error| error.to_string())?;
        if revision.is_some_and(|revision| revision != snapshot.revision) {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            }
            .to_string());
        }
        return Ok(Some(view(&snapshot)));
    }
    let revision = revision.ok_or("Photo dimension edits require --if-revision")?;
    if matches!(verb, LENS | LENS_PREVIEW) {
        return run_lens(project, verb, revision, flags);
    }
    if matches!(verb, PERSPECTIVE | PERSPECTIVE_PREVIEW) {
        return run_perspective(project, verb, revision, flags);
    }
    let resolution = flags.resolution()?;
    let edit = match verb {
        "set-density" => {
            let clear = flags.switch("--clear")?;
            let keep_print_size = flags.switch("--keep-print-size")?;
            match (clear, resolution, keep_print_size) {
                (true, None, false) => PhotoDimensionEdit::ClearDensity {},
                (false, Some(resolution), keep_print_size) => PhotoDimensionEdit::SetDensity {
                    resolution,
                    keep_print_size,
                },
                _ => return Err("Choose one print resolution or --clear true".into()),
            }
        }
        "crop" => {
            let [x, y, width, height] = parts(flags.require("--rect")?, "crop X,Y,WIDTH,HEIGHT")?;
            let target = flags
                .take("--target")
                .map(|value| parts(value, "target WIDTH,HEIGHT"))
                .transpose()?;
            PhotoDimensionEdit::Crop {
                x,
                y,
                width,
                height,
                target,
                resolution,
            }
        }
        "resize" => PhotoDimensionEdit::Resize {
            width: flags.integer("--width")?,
            height: flags.integer("--height")?,
            resolution,
        },
        _ => return Err("Unknown Photo dimensions command".into()),
    };
    flags.finish()?;
    let batch = EditBatch::try_from(vec![json!({"op":"edit_photo_dimensions","edit":edit})])
        .map_err(|error| error.to_string())?;
    let snapshot = project
        .update(Some(revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(view(&snapshot)))
}

fn run_lens(
    project: ProjectFile,
    verb: &str,
    revision: u64,
    mut flags: Flags<'_>,
) -> Result<Option<Value>> {
    let distortion = finite_number(flags.require("--distortion")?, "distortion")?;
    let edge = match flags.take("--edge") {
        None | Some("transparency") => PhotoLensEdge::Transparency,
        Some("extend") => PhotoLensEdge::Extend,
        Some("black") => PhotoLensEdge::Black,
        Some("white") => PhotoLensEdge::White,
        _ => return Err("Use transparency, extend, black or white for --edge".into()),
    };
    let lens = PhotoRadialLens { distortion, edge };
    let preview = verb == LENS_PREVIEW;
    let output = if preview {
        flags.take("--output")
    } else {
        None
    };
    flags.finish()?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = json!(snapshot.document.preview_photo_radial_lens(lens)?);
    report["revision"] = json!(revision);
    if let Some(output) = output {
        if output == "-" {
            return crate::write_binary_stdout(&snapshot.document.preview_photo_radial_png(lens)?);
        }
        let path = Path::new(output);
        if !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return Err("Lens preview output requires a new .png file or stdout".into());
        }
        report["bytes"] = json!(
            snapshot
                .write_photo_radial_preview(path, lens)
                .map_err(|error| error.to_string())?
        );
        report["output"] = json!(output);
    } else if !preview {
        let edit = PhotoDimensionEdit::RadialLens { lens };
        let batch = EditBatch::try_from(vec![json!({"op":"edit_photo_dimensions","edit":edit})])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        report["revision"] = json!(saved.revision);
    }
    Ok(Some(report))
}

fn run_perspective(
    project: ProjectFile,
    verb: &str,
    revision: u64,
    mut flags: Flags<'_>,
) -> Result<Option<Value>> {
    let corners = serde_json::from_str(flags.require("--corners")?)
        .map_err(|_| "Specify --corners as four [x,y] pairs")?;
    let interpolation = match flags.take("--interpolation") {
        Some("nearest") => PhotoInterpolation::Nearest,
        Some("bilinear") => PhotoInterpolation::Bilinear,
        None | Some("bicubic") => PhotoInterpolation::Bicubic,
        _ => return Err("Use nearest, bilinear, or bicubic interpolation".into()),
    };
    let crop = PhotoPerspectiveCrop {
        corners,
        interpolation,
        width: flags.optional_integer("--width")?,
        height: flags.optional_integer("--height")?,
        resolution: flags.resolution()?,
    };
    let preview = verb == PERSPECTIVE_PREVIEW;
    let output = if preview {
        flags.take("--output")
    } else {
        None
    };
    flags.finish()?;
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = json!(snapshot.document.preview_photo_perspective_crop(&crop)?);
    report["revision"] = json!(revision);
    if preview {
        if let Some(output) = output {
            if output == "-" {
                return crate::write_binary_stdout(
                    &snapshot.document.preview_photo_perspective_png(crop)?,
                );
            }
            report["bytes"] = json!(
                snapshot
                    .write_photo_perspective_preview(Path::new(output), crop)
                    .map_err(|error| error.to_string())?
            );
            report["output"] = json!(output);
        }
    } else {
        let edit = PhotoDimensionEdit::PerspectiveCrop { crop };
        let batch = EditBatch::try_from(vec![json!({"op":"edit_photo_dimensions","edit":edit})])
            .map_err(|error| error.to_string())?;
        let saved = project
            .update(Some(revision), ProjectEdit::Batch(batch))
            .map_err(|error| error.to_string())?;
        report["revision"] = json!(saved.revision);
    }
    Ok(Some(report))
}

struct Flags<'a>(BTreeMap<&'a str, &'a str>);

impl<'a> Flags<'a> {
    fn parse(args: &'a [String]) -> Result<Self> {
        if !args.len().is_multiple_of(2) {
            return Err("Each Photo option requires a value".into());
        }
        let mut flags = BTreeMap::new();
        for pair in args.chunks_exact(2) {
            if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
                return Err(format!("Repeated option {}", pair[0]));
            }
        }
        Ok(Self(flags))
    }

    fn take(&mut self, name: &str) -> Option<&'a str> {
        self.0.remove(name)
    }
    fn require(&mut self, name: &str) -> Result<&'a str> {
        self.take(name).ok_or_else(|| format!("Specify {name}"))
    }
    fn integer(&mut self, name: &str) -> Result<u32> {
        self.require(name)?
            .parse()
            .map_err(|_| format!("{name} must be a whole number"))
    }
    fn optional_integer(&mut self, name: &str) -> Result<Option<u32>> {
        self.take(name)
            .map(|value| {
                value
                    .parse()
                    .map_err(|_| format!("{name} must be a whole number"))
            })
            .transpose()
    }
    fn switch(&mut self, name: &str) -> Result<bool> {
        match self.take(name) {
            None => Ok(false),
            Some("true") => Ok(true),
            Some(_) => Err(format!("Expected {name} true")),
        }
    }
    fn resolution(&mut self) -> Result<Option<PhotoResolution>> {
        match (
            self.take("--ppi"),
            self.take("--x-ppi"),
            self.take("--y-ppi"),
        ) {
            (None, None, None) => Ok(None),
            (Some(ppi), None, None) => {
                let ppi = finite_number(ppi, "ppi")?;
                Ok(Some(PhotoResolution {
                    x_ppi: ppi,
                    y_ppi: ppi,
                }))
            }
            (None, Some(x), Some(y)) => Ok(Some(PhotoResolution {
                x_ppi: finite_number(x, "x-ppi")?,
                y_ppi: finite_number(y, "y-ppi")?,
            })),
            _ => Err("Use --ppi for both axes or specify --x-ppi and --y-ppi together".into()),
        }
    }
    fn finish(self) -> Result<()> {
        if let Some(flag) = self.0.keys().next() {
            return Err(format!("Unexpected Photo option {flag}"));
        }
        Ok(())
    }
}

fn parts<const N: usize>(value: &str, name: &str) -> Result<[u32; N]> {
    value
        .split(',')
        .map(|item| item.parse::<u32>())
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()
        .and_then(|parts| parts.try_into().ok())
        .ok_or_else(|| format!("Enter whole numbers for {name}"))
}
