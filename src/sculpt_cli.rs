use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read},
    path::Path,
};

use liris::{
    Document, OBJ_IMPORT_MAX_BYTES, PNG_IMPORT_MAX_BYTES, ProjectEdit, ProjectFile,
    SCULPT_PNG_MAX_DIMENSION, SCULPT_TEXTURE_MAX_COUNT, SCULPT_TEXTURE_MAX_DIMENSION,
    SCULPT_TEXTURE_MAX_PIXELS, SCULPT_TEXTURE_MAX_TILE, SculptRenderOptions, Snapshot,
    is_valid_sculpt_material_name,
};
use serde_json::{Value, json};

use crate::Result;

pub(super) const VERBS: &[&str] = &[
    "import",
    "place",
    "inspect",
    "mesh",
    "set-mesh",
    "remove-mesh",
    "export",
    "render",
    "set-texture",
    "remove-texture",
    "export-texture",
    "apply",
    "undo",
    "redo",
    "describe",
    "help",
];
pub(super) const TRANSFORM_OPTIONS: &[(&str, &str)] = &[
    ("x", "x"),
    ("y", "y"),
    ("z", "z"),
    ("scale", "scale"),
    ("rotate-x", "rotate_x"),
    ("rotate-y", "rotate_y"),
    ("rotate-z", "rotate_z"),
];
pub(super) const BATCH_EXAMPLE: &str = r#"[{"op":"set_mesh","x":3,"scale":2,"rotate_z":90}]"#;
pub(super) const SCOPE: &str = "One mesh per project. OBJ interchange preserves triangulated geometry, UVs, normals, and material names. Use embedded PNG textures for base color. OBJ files carry material names and geometry.";

pub(super) fn import(project: &ProjectFile, args: &[String]) -> Result<Document> {
    let [source] = args else {
        return Err("Expected liris sculpt import PROJECT SOURCE.obj|-".into());
    };
    project
        .check_new_destination()
        .map_err(|error| error.to_string())?;
    Document::from_obj(&read_obj(source)?)
}

pub(super) fn place(args: &[String]) -> Result<ProjectEdit> {
    let [source] = args else {
        return Err("Expected liris sculpt place PROJECT SOURCE.obj|- [--if-revision N]".into());
    };
    ProjectEdit::place_obj(&read_obj(source)?).map_err(|error| error.to_string())
}

fn read_obj(source: &str) -> Result<Vec<u8>> {
    fn read(source: impl Read) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        source
            .take((OBJ_IMPORT_MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > OBJ_IMPORT_MAX_BYTES {
            return Err("OBJ input exceeds 8 MiB".into());
        }
        Ok(bytes)
    }
    if source == "-" {
        read(io::stdin().lock())
    } else {
        let file = File::open(source).map_err(|error| format!("Cannot open {source}: {error}"))?;
        read(file)
    }
}

pub(super) fn set_mesh(args: &[String]) -> Result<Value> {
    if args.is_empty() || !args.len().is_multiple_of(2) {
        return Err("Expected at least one mesh transform option and value".into());
    }
    let mut change = json!({});
    for pair in args.chunks_exact(2) {
        let name = pair[0].strip_prefix("--").unwrap_or_default();
        let (_, key) = TRANSFORM_OPTIONS
            .iter()
            .find(|(flag, _)| *flag == name)
            .ok_or_else(|| format!("Unknown mesh option {}", pair[0]))?;
        if change.get(key).is_some() {
            return Err(format!("Repeated mesh option {}", pair[0]));
        }
        let value = pair[1]
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| format!("Expected a finite number for {}", pair[0]))?;
        if *key == "scale" && value <= 0.0 {
            return Err("Mesh scale must be positive".into());
        }
        change[key] = json!(value);
    }
    Ok(change)
}

pub(super) fn export(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target] = args else {
        return Err("Expected liris sculpt export PROJECT OUTPUT.obj|-".into());
    };
    if target == "-" {
        return crate::write_binary_stdout(snapshot.document.export_obj()?.as_bytes());
    }
    let bytes = snapshot
        .write_obj(Path::new(target))
        .map_err(|error| error.to_string())?;
    Ok(Some(
        json!({"revision":snapshot.revision,"output":target,"bytes":bytes}),
    ))
}

pub(super) const RENDER_SYNTAX: &str = "OUTPUT.png|- [--view shaded|color|wire|uv] [--projection ortho|perspective] [--width N] [--height N] [--yaw DEGREES] [--pitch DEGREES] [--zoom FACTOR] [--background #RRGGBB|transparent]";

pub(super) fn render_option_help() -> Vec<Value> {
    let defaults = SculptRenderOptions::default();
    vec![
        json!({"name":"--view","type":"enum","required":false,"values":["shaded","color","wire","uv"],"default":defaults.view}),
        json!({"name":"--projection","type":"enum","required":false,"values":["ortho","perspective"],"default":defaults.projection}),
        json!({"name":"--width","type":"integer","required":false,"minimum":1,"maximum":SCULPT_PNG_MAX_DIMENSION,"default":defaults.width}),
        json!({"name":"--height","type":"integer","required":false,"minimum":1,"maximum":SCULPT_PNG_MAX_DIMENSION,"default":defaults.height}),
        json!({"name":"--yaw","type":"number","unit":"degrees","required":false,"minimum":-36000,"maximum":36000,"default":defaults.yaw}),
        json!({"name":"--pitch","type":"number","unit":"degrees","required":false,"minimum":-90,"maximum":90,"default":defaults.pitch}),
        json!({"name":"--zoom","type":"number","required":false,"minimum":0.25,"maximum":12,"default":defaults.zoom}),
        json!({"name":"--background","type":"hex-rgb-or-transparent","required":false,"default":defaults.background}),
    ]
}

pub(super) fn render_options<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<SculptRenderOptions> {
    let mut options = SculptRenderOptions::default();
    let mut seen = HashSet::new();
    for (key, value) in pairs {
        if !seen.insert(key) {
            return Err(format!("Repeated Sculpt render option {key}"));
        }
        match key {
            "width" | "height" => {
                let dimension = value
                    .parse::<u32>()
                    .ok()
                    .filter(|_| value.bytes().all(|byte| byte.is_ascii_digit()))
                    .ok_or_else(|| format!("Expected an integer for {key}"))?;
                if key == "width" {
                    options.width = dimension;
                } else {
                    options.height = dimension;
                }
            }
            "yaw" | "pitch" | "zoom" => {
                let number = value
                    .parse::<f64>()
                    .ok()
                    .filter(|number| number.is_finite())
                    .ok_or_else(|| format!("Expected a finite number for {key}"))?;
                match key {
                    "yaw" => options.yaw = number,
                    "pitch" => options.pitch = number,
                    _ => options.zoom = number,
                }
            }
            "view" => options.view = value.into(),
            "projection" => options.projection = value.into(),
            "background" => options.background = value.into(),
            _ => return Err(format!("Unknown Sculpt render option {key}")),
        }
    }
    options.validate()?;
    Ok(options)
}

pub(super) fn render(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(format!(
            "Expected liris sculpt render PROJECT {RENDER_SYNTAX}"
        ));
    };
    if !flags.len().is_multiple_of(2) {
        return Err("Expected a value for each Sculpt render option".into());
    }
    let options = render_options(flags.chunks_exact(2).map(|pair| {
        (
            pair[0].strip_prefix("--").unwrap_or_default(),
            pair[1].as_str(),
        )
    }))?;
    if target == "-" {
        return crate::write_binary_stdout(&snapshot.document.render_mesh_png(&options)?);
    }
    let bytes = snapshot
        .write_mesh_png(Path::new(target), &options)
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({
        "revision":snapshot.revision,
        "output":target,
        "bytes":bytes,
        "width":options.width,
        "height":options.height,
        "view":options.view,
        "projection":options.projection,
    })))
}

pub(super) const TEXTURE_SLOT: &str = "--material NAME --tile UDIM";

pub(super) fn texture_limits() -> Value {
    json!({
        "maximum_input_bytes": PNG_IMPORT_MAX_BYTES,
        "maximum_textures": SCULPT_TEXTURE_MAX_COUNT,
        "maximum_side": SCULPT_TEXTURE_MAX_DIMENSION,
        "maximum_total_decoded_pixels": SCULPT_TEXTURE_MAX_PIXELS,
        "minimum_tile": 1001,
        "maximum_tile": SCULPT_TEXTURE_MAX_TILE,
    })
}

pub(super) fn texture_tile(value: &str) -> Result<u32> {
    value
        .parse::<u32>()
        .ok()
        .filter(|tile| {
            (1001..=SCULPT_TEXTURE_MAX_TILE).contains(tile)
                && value.bytes().all(|byte| byte.is_ascii_digit())
        })
        .ok_or_else(|| {
            format!("Expected an integer UDIM tile number from 1001 to {SCULPT_TEXTURE_MAX_TILE}")
        })
}

fn texture_slot(flags: &[String]) -> Result<(&str, u32)> {
    let [first, first_value, second, second_value] = flags else {
        return Err(format!("Expected {TEXTURE_SLOT}"));
    };
    let (material, tile) = match (first.as_str(), second.as_str()) {
        ("--material", "--tile") => (first_value, second_value),
        ("--tile", "--material") => (second_value, first_value),
        _ => return Err(format!("Expected {TEXTURE_SLOT}")),
    };
    if !is_valid_sculpt_material_name(material) {
        return Err("Invalid Sculpt material name".into());
    }
    Ok((material, texture_tile(tile)?))
}

pub(super) fn set_texture(args: &[String]) -> Result<ProjectEdit> {
    let [source, flags @ ..] = args else {
        return Err(format!(
            "Expected liris sculpt set-texture PROJECT PNG|- {TEXTURE_SLOT}"
        ));
    };
    let (material, tile) = texture_slot(flags)?;
    let bytes = crate::photo::read_png(source)?;
    ProjectEdit::set_texture(&bytes, material, tile).map_err(|error| error.to_string())
}

pub(super) fn remove_texture(args: &[String]) -> Result<Value> {
    let (material, tile) = texture_slot(args)?;
    Ok(json!({"material":material,"tile":tile}))
}

pub(super) fn export_texture(snapshot: &Snapshot, args: &[String]) -> Result<Option<Value>> {
    let [target, flags @ ..] = args else {
        return Err(format!(
            "Expected liris sculpt export-texture PROJECT PNG|- {TEXTURE_SLOT}"
        ));
    };
    let (material, tile) = texture_slot(flags)?;
    if target == "-" {
        return crate::write_binary_stdout(snapshot.document.texture_png(material, tile)?);
    }
    let bytes = snapshot
        .write_texture_png(Path::new(target), material, tile)
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({
        "revision":snapshot.revision,"output":target,"bytes":bytes,"material":material,"tile":tile
    })))
}
