use std::{
    fs::File,
    io::{self, Read},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::{Result, finite_number, option};

use liris::{FONT_IMPORT_MAX_BYTES, FontAxes};
pub(crate) const AXES_JSON_MAX_BYTES: usize = 4096;
const FONT_NOTE: &str = "Font data is embedded in the project. Choose a font you have permission to embed. Use a static or supported variable font with TrueType outlines (.ttf or .otf), up to 4 MiB. CFF and CFF2 outlines are unsupported.";

pub(super) fn options(verb: &str) -> Vec<Value> {
    let point = verb == "add-text";
    let path = verb == "text-on-path";
    let mut options = vec![
        json!({"name":"--text","type":"string","required":point||path,"maximum_unicode_scalars":1024,"maximum_lines":if path {1} else {64}}),
        json!({"name":"--font-file","type":"truetype-file-or-stdin","required":false,"maximum_bytes":FONT_IMPORT_MAX_BYTES}),
        option("font", "embedded-font-id", false),
        option("axes", "font-axis-overrides-json-object", false),
        json!({"name":"--size","required":false,"type":"number","minimum":0.1,"maximum":1296,"default_for_add":32}),
        json!({"name":"--tracking","required":false,"type":"number","minimum":-500,"maximum":5000,"default_for_add":0,"unit":"thousandths of an em"}),
        json!({"name":"--align","required":false,"type":"enum","values":["left","center","right"],"default_for_add":"left"}),
    ];
    if point || path {
        options.push(json!({"name":"--fill","type":"paint","required":false,"default":"#000000"}));
    }
    if !path {
        options.extend([
            json!({"name":"--fit-width","required":false,"type":"positive-number","description":"The widest that the letters can be. Liris finds the size, now and after each change of the text."}),
            json!({"name":"--fit-height","required":false,"type":"positive-number","description":"The highest that the letters can be. --x and --y are the top left of the box."}),
            json!({"name":"--max-size","required":false,"type":"number","maximum":1296,"description":"Short words do not become larger than this in their box."}),
            json!({"name":"--vertical","required":false,"type":"enum","values":["top","middle","bottom"],"default":"middle","description":"The place of the letters in a box that is higher. --align gives the horizontal place."}),
        ]);
        options.push(json!({"name":"--leading","required":false,"type":"number","minimum":0.5,"maximum":10,"default_for_add":1.2,"unit":"multiple of font size"}));
    }
    match verb {
        "add-text" => options.extend([option("x", "number", true), option("y", "number", true)]),
        "text-on-path" => options.extend([
            json!({"name":"--start","required":false,"type":"number","minimum":0,"maximum":1,"default":0}),
            json!({"name":"--end","required":false,"type":"number","minimum":0,"maximum":1,"default":1}),
            json!({"name":"--offset","required":false,"type":"number","default":0,"unit":"local pixels"}),
        ]),
        _ => options.push(option("baseline", "json-object", false)),
    }
    options
}

pub(super) fn capabilities() -> Value {
    json!({
        "embedding":FONT_NOTE,
        "font_data":{"encoding":"standard-padded-base64","maximum_decoded_bytes":FONT_IMPORT_MAX_BYTES,"applies_to":["add_text","text_on_path","set_text"]},
        "font":{"type":"embedded-font-id","encoding":"lowercase SHA-256 hex","discovery":"layer.typography.font in inspect or Studio state"},
        "axes":axes_help(),
        "coordinates":"x and y set the top-left of the logical line box in document pixels. Size is in pixels, tracking in thousandths of an em, and leading is a multiple of size.",
        "text":"Use LF for line breaks. Supply at least one visible glyph, up to 1024 Unicode scalars and 64 lines. SVG and raster exports draw the shaped outlines."
    })
}

pub(crate) fn axes_help() -> Value {
    json!({
        "type":"json-object",
        "example":{"wdth":75,"wght":797},
        "maximum_json_bytes_for_cli_or_preview_header":AXES_JSON_MAX_BYTES,
        "maximum_axes":liris::FONT_MAX_VARIATION_AXES,
        "constraints":"Use unique case-sensitive four-byte axis tags and finite numbers within the chosen font's declared ranges. Inspect-font and typography.available_axes show available axes.",
        "behavior":"An explicit map replaces overrides. Use {} to reset. Omitted tags use font defaults. Editing text without an axes map preserves overrides on the current font. Choosing a different font without an axes map clears them."
    })
}

pub(crate) fn parse_axes(value: &str) -> Result<FontAxes> {
    if value.len() > AXES_JSON_MAX_BYTES {
        return Err(format!(
            "Font axis JSON exceeds {AXES_JSON_MAX_BYTES} bytes"
        ));
    }
    serde_json::from_str(value).map_err(|error| format!("Invalid font axis JSON: {error}"))
}

pub(super) fn baseline_capabilities() -> Value {
    json!({
        "d":{"type":"svg-path-data","required":true,"contours":1},
        "start":{"type":"number","minimum":0,"maximum":1,"default":0},
        "end":{"type":"number","minimum":0,"maximum":1,"default":1},
        "offset":{"type":"number","default":0,"unit":"local pixels"},
        "range":"Start must be less than end. Fractions measure distance along the path.",
        "replacement":"set_text requires d when replacing a baseline. Omitted start, end and offset keep their previous values.",
        "offset_direction":"Positive offset moves text down on a left-to-right horizontal baseline.",
        "overflow":"Inspect typography.overflow for clipped text. The full input text is retained."
    })
}

pub(super) fn edit(verb: &str, id: &str, flags: &[String]) -> Result<Value> {
    let point = verb == "add-text";
    let path = verb == "text-on-path";
    let create = point || path;
    if !flags.len().is_multiple_of(2) {
        return Err(format!("Expected a value for each {verb} option"));
    }
    if !create && flags.is_empty() {
        return Err("Specify at least one text edit option".into());
    }
    let mut fields = json!({"id":id});
    let mut font_path = None;
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = &pair[1];
        let field = flag
            .strip_prefix("--")
            .ok_or_else(|| format!("Expected a named {verb} option"))?
            .replace('-', "_");
        let field = field.as_str();
        if fields.get(field).is_some() || (flag == "--font-file" && font_path.is_some()) {
            return Err(format!("Repeated {flag}"));
        }
        fields[field] = match flag {
            "--font-file" => {
                font_path = Some(value.as_str());
                continue;
            }
            "--text" | "--font" | "--align" => json!(value),
            "--fill" if create => json!(value),
            "--x" | "--y" if point => json!(finite_number(value, flag)?),
            "--start" | "--end" | "--offset" if path => json!(finite_number(value, flag)?),
            "--fit-width" | "--fit-height" | "--max-size" if !path => {
                json!(finite_number(value, flag)?)
            }
            "--vertical" if !path => json!(value),
            "--leading" if !path => json!(finite_number(value, flag)?),
            "--size" | "--tracking" => json!(finite_number(value, flag)?),
            "--axes" => json!(parse_axes(value)?),
            "--baseline" if !create => {
                let baseline: Value = serde_json::from_str(value)
                    .map_err(|error| format!("Invalid --baseline JSON: {error}"))?;
                if !baseline.is_object() {
                    return Err("--baseline requires a JSON object".into());
                }
                baseline
            }
            _ => return Err(format!("Unknown {verb} option {flag}")),
        };
    }
    let embedded = fields.get("font").is_some();
    if font_path.is_some() && embedded || create && font_path.is_none() && !embedded {
        return Err("Choose exactly one of --font-file or --font".into());
    }
    if create {
        let required: &[&str] = if point {
            &["text", "x", "y"]
        } else {
            &["text"]
        };
        for &key in required {
            if fields.get(key).is_none() {
                return Err(format!("Provide --{key}"));
            }
        }
    }
    if let Some(path) = font_path {
        fields["font_data"] = json!(embedded_font_data(path)?);
    }
    Ok(fields)
}

pub(crate) fn embedded_font_data(path: &str) -> Result<String> {
    Ok(STANDARD.encode(read_font(path)?))
}

fn read_font(path: &str) -> Result<Vec<u8>> {
    fn bounded_read(reader: impl Read) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        reader
            .take((FONT_IMPORT_MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("Cannot read font: {error}"))?;
        if bytes.len() > FONT_IMPORT_MAX_BYTES {
            return Err("Font input exceeds 4 MiB".into());
        }
        Ok(bytes)
    }
    if path == "-" {
        bounded_read(io::stdin().lock())
    } else {
        let file = File::open(path).map_err(|error| format!("Cannot open font {path}: {error}"))?;
        bounded_read(file)
    }
}
