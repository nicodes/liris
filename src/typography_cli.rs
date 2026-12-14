use std::{
    fs::File,
    io::{self, Read},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

use crate::{Result, finite_number, option};

use liris::FONT_IMPORT_MAX_BYTES;
const FONT_NOTE: &str = "Font data is embedded in the project. Choose a font you have permission to embed. Use a static font with TrueType outlines (.ttf or .otf), up to 4 MiB. CFF outlines and variable fonts are unsupported.";

pub(super) fn options(add: bool) -> Vec<Value> {
    let mut options = vec![
        json!({"name":"--text","type":"string","required":add,"maximum_unicode_scalars":1024,"maximum_lines":64}),
        json!({"name":"--font-file","type":"static-truetype-file-or-stdin","required":false,"maximum_bytes":FONT_IMPORT_MAX_BYTES}),
        option("font", "embedded-font-id", false),
        json!({"name":"--size","type":"number","minimum":0.1,"maximum":1296,"default_for_add":32}),
        json!({"name":"--tracking","type":"number","minimum":-500,"maximum":5000,"default_for_add":0,"unit":"thousandths of an em"}),
        json!({"name":"--leading","type":"number","minimum":0.5,"maximum":10,"default_for_add":1.2,"unit":"multiple of font size"}),
        json!({"name":"--align","type":"enum","values":["left","center","right"],"default_for_add":"left"}),
    ];
    if add {
        options.extend([
            option("x", "number", true),
            option("y", "number", true),
            json!({"name":"--fill","type":"paint","required":false,"default":"#000000"}),
        ]);
    }
    options
}

pub(super) fn capabilities() -> Value {
    json!({
        "embedding":FONT_NOTE,
        "font_data":{"encoding":"standard-padded-base64","maximum_decoded_bytes":FONT_IMPORT_MAX_BYTES,"applies_to":["add_text","set_text"]},
        "font":{"type":"embedded-font-id","encoding":"lowercase SHA-256 hex","discovery":"layer.typography.font in inspect or Studio state"},
        "coordinates":"x and y set the top-left of the logical line box in document pixels. Size is in pixels, tracking in thousandths of an em, and leading is a multiple of size.",
        "text":"Use LF for line breaks. Supply at least one visible glyph, up to 1024 Unicode scalars and 64 lines. SVG and raster exports draw the shaped outlines."
    })
}

pub(super) fn edit(verb: &str, id: &str, flags: &[String]) -> Result<Value> {
    let add = verb == "add-text";
    if !flags.len().is_multiple_of(2) {
        return Err(format!("Expected a value for each {verb} option"));
    }
    if !add && flags.is_empty() {
        return Err("Specify at least one text edit option".into());
    }
    let mut fields = json!({"id":id});
    let mut font_path = None;
    for pair in flags.chunks_exact(2) {
        let flag = pair[0].as_str();
        let value = &pair[1];
        let field = flag
            .strip_prefix("--")
            .ok_or_else(|| format!("Expected a named {verb} option"))?;
        if fields.get(field).is_some() || (flag == "--font-file" && font_path.is_some()) {
            return Err(format!("Repeated {flag}"));
        }
        fields[field] = match flag {
            "--font-file" => {
                font_path = Some(value.as_str());
                continue;
            }
            "--text" | "--font" | "--align" => json!(value),
            "--fill" if add => json!(value),
            "--x" | "--y" if add => json!(finite_number(value, flag)?),
            "--size" | "--tracking" | "--leading" => json!(finite_number(value, flag)?),
            _ => return Err(format!("Unknown {verb} option {flag}")),
        };
    }
    let embedded = fields.get("font").is_some();
    if font_path.is_some() && embedded || add && font_path.is_none() && !embedded {
        return Err("Choose exactly one of --font-file or --font".into());
    }
    if add {
        for key in ["text", "x", "y"] {
            if fields.get(key).is_none() {
                return Err(format!("Provide --{key}"));
            }
        }
    }
    if let Some(path) = font_path {
        fields["font_data"] = json!(STANDARD.encode(read_font(path)?));
    }
    Ok(fields)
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
