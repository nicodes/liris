use std::{
    collections::HashMap,
    fmt,
    io::{self, Write},
};

use base64::{Engine, display::Base64Display, engine::general_purpose::STANDARD};
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::{Artboard, Document, Hotspot, find_board};
use crate::{
    animation_export::{ANIMATION_MAX_PIXELS, MAX_SVG_WORK_BYTES},
    bounded_output::LimitedOutput,
    png_render::{PngPlan, encode_png},
};

pub const PROTOTYPE_HTML_MAX_BOARDS: usize = 64;
pub const PROTOTYPE_HTML_MAX_PIXELS: u64 = 64_000_000;
pub const PROTOTYPE_HTML_MAX_BYTES: usize = 32 * 1024 * 1024;

const TEMPLATE: &str = include_str!("../../studio/prototype.html");
const INPUT_SCRIPT: &str = include_str!("../../studio/prototype-input.js");
const INPUT_SLOT: &str = "__LIRIS_INPUT__";
const HASH_SLOT: &str = "__LIRIS_HASH__";
const DATA_SLOT: &str = "__LIRIS_DATA__";

#[derive(Serialize)]
struct BoardData<'a> {
    id: &'a str,
    name: &'a str,
    width: f64,
    height: f64,
    hotspots: &'a [Hotspot<'a>],
    image: ImageData<'a>,
}

struct ImageData<'a>(&'a [u8]);

impl fmt::Display for ImageData<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "data:image/png;base64,{}",
            Base64Display::new(self.0, &STANDARD)
        )
    }
}

impl Serialize for ImageData<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl Document {
    /// Exports all artboards and their active hotspot geometry in a self-contained HTML player.
    pub fn export_prototype_html(&self, start: Option<&str>) -> Result<Vec<u8>, String> {
        let artboards = self.artboards();
        let start = start.map_or(Ok(&artboards[0]), |id| find_board(&artboards, id))?;
        if artboards.len() > PROTOTYPE_HTML_MAX_BOARDS {
            return Err(format!(
                "prototype HTML supports at most {PROTOTYPE_HTML_MAX_BOARDS} artboards"
            ));
        }

        let mut pixels = 0;
        let mut source_pixels = 0;
        let mut plans = Vec::with_capacity(artboards.len());
        for board in artboards.iter() {
            let plan = PngPlan::new(self, Some(&board.id), 1, None)
                .map_err(|error| format!("artboard {:?}: {error}", board.id))?;
            pixels += plan.pixels;
            if pixels > PROTOTYPE_HTML_MAX_PIXELS {
                return Err(format!(
                    "prototype HTML exceeds {PROTOTYPE_HTML_MAX_PIXELS} output pixels"
                ));
            }
            source_pixels += plan.source_pixels;
            if source_pixels > ANIMATION_MAX_PIXELS {
                return Err("prototype HTML exceeds the source image pixel budget".into());
            }
            plans.push((board, plan));
        }

        let boards: HashMap<_, _> = artboards
            .iter()
            .map(|board| (board.id.as_str(), board))
            .collect();
        let routes = self.prototype_routes(&boards)?;
        let template = prepare_template(&TEMPLATE.replace(INPUT_SLOT, INPUT_SCRIPT))?;
        let (prefix, suffix) = template
            .split_once(DATA_SLOT)
            .ok_or("missing prototype data slot")?;
        let mut output = LimitedOutput::new(PROTOTYPE_HTML_MAX_BYTES as u64, "prototype HTML");
        output.write_all(prefix.as_bytes()).map_err(output_error)?;
        output.write_all(br#"{"start":"#).map_err(output_error)?;
        json(&mut output, &start.id)?;
        if !self.prototype_booleans.is_empty() {
            output.write_all(br#","booleans":"#).map_err(output_error)?;
            json(&mut output, &self.prototype_booleans)?;
        }
        output.write_all(br#","boards":["#).map_err(output_error)?;
        let mut svg_budget = MAX_SVG_WORK_BYTES;
        for (index, (board, plan)) in plans.into_iter().enumerate() {
            if index > 0 {
                output.write_all(b",").map_err(output_error)?;
            }
            let pixels = plan
                .render_pixels(self, Some(&mut svg_budget))
                .map_err(|error| format!("artboard {:?}: {error}", board.id))?;
            let png = encode_png(plan.width, plan.height, pixels)?;
            let hotspots = routes.get(board.id.as_str()).map_or(&[][..], Vec::as_slice);
            write_board(&mut output, board, hotspots, &png)?;
        }
        output.write_all(b"]}").map_err(output_error)?;
        output.write_all(suffix.as_bytes()).map_err(output_error)?;
        Ok(output.bytes)
    }
}

fn write_board(
    output: &mut LimitedOutput,
    board: &Artboard,
    hotspots: &[Hotspot<'_>],
    png: &[u8],
) -> Result<(), String> {
    let data = BoardData {
        id: &board.id,
        name: &board.name,
        width: board.width,
        height: board.height,
        hotspots,
        image: ImageData(png),
    };
    json(output, &data)
}

struct ScriptJson<'a>(&'a mut LimitedOutput);

impl Write for ScriptJson<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        write_script_json(self.0, data)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

fn json(output: &mut LimitedOutput, value: &impl Serialize) -> Result<(), String> {
    serde_json::to_writer(ScriptJson(output), value).map_err(|error| error.to_string())
}

fn write_script_json(output: &mut LimitedOutput, data: &[u8]) -> io::Result<()> {
    let mut start = 0;
    for (index, &byte) in data.iter().enumerate() {
        let escaped = match byte {
            b'<' => b"\\u003c",
            b'>' => b"\\u003e",
            b'&' => b"\\u0026",
            _ => continue,
        };
        output.write_all(&data[start..index])?;
        output.write_all(escaped)?;
        start = index + 1;
    }
    output.write_all(&data[start..])
}

fn prepare_template(source: &str) -> Result<String, String> {
    // The HTML parser normalizes CRLF and CR before validating inline script hashes.
    let source = source.replace("\r\n", "\n").replace('\r', "\n");
    if source.matches(HASH_SLOT).count() != 1 || source.matches(DATA_SLOT).count() != 1 {
        return Err("prototype template must have one data slot and one hash slot".into());
    }
    let (_, script) = source
        .split_once("<script>")
        .ok_or("missing prototype player script")?;
    let (script, _) = script
        .split_once("</script>")
        .ok_or("unclosed prototype player script")?;
    if source.matches("<script>").count() != 1
        || script.contains(HASH_SLOT)
        || script.contains(DATA_SLOT)
    {
        return Err("invalid prototype player script template".into());
    }
    let hash = STANDARD.encode(Sha256::digest(script.as_bytes()));
    Ok(source.replacen(HASH_SLOT, &hash, 1))
}

fn output_error(error: io::Error) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn portable_player_keeps_exact_pngs_and_script_safe_metadata() {
        let mut doc = Document::new_sized(20.5, 21.25).unwrap();
        let name = "Lake </ScRiPt><script>evil()</script> & __LIRIS_DATA__ __LIRIS_HASH__";
        doc.edit(&[
            json!({"op":"add_board","id":"detail","name":name,"x":2,"y":3,"width":18,"height":20}),
            json!({"op":"create","kind":"rectangle","id":"open","x":0,"y":0,"width":7,"height":8,"fill":"#ff0000"}),
            json!({"op":"set_interaction","board":"main","id":"open","trigger":"click","action":"navigate","target":"detail"}),
        ]).unwrap();

        let exported = doc.export_prototype_html(Some("detail")).unwrap();
        assert_eq!(exported, doc.export_prototype_html(Some("detail")).unwrap());
        let html = std::str::from_utf8(&exported).unwrap();
        assert_eq!(html.matches("<script").count(), 2);
        assert!(!html.contains("</ScRiPt>"));
        let (_, data) = html
            .split_once(r#"<script id="prototype-data" type="application/json">"#)
            .unwrap();
        let (data, _) = data.split_once("</script>").unwrap();
        let data: Value = serde_json::from_str(data).unwrap();
        assert_eq!(data["start"], "detail");
        assert_eq!(data["boards"][0]["width"], 20.5);
        assert_eq!(data["boards"][1]["name"], name);
        assert_eq!(
            data["boards"][0]["hotspots"],
            doc.preview_prototype(None, &[]).unwrap()["hotspots"]
        );
        for (index, id) in ["main", "detail"].into_iter().enumerate() {
            let embedded = data["boards"][index]["image"]
                .as_str()
                .unwrap()
                .strip_prefix("data:image/png;base64,")
                .unwrap();
            assert_eq!(
                STANDARD.decode(embedded).unwrap(),
                doc.render_png(Some(id), 1, None).unwrap()
            );
        }
        let (_, script) = html.split_once("<script>").unwrap();
        let (script, _) = script.split_once("</script>").unwrap();
        let hash = STANDARD.encode(Sha256::digest(script.as_bytes()));
        assert!(html.contains(&format!("script-src 'sha256-{hash}'")));
        assert!(doc.export_prototype_html(Some("missing")).is_err());
    }

    #[test]
    fn rejects_limits_before_rendering_and_during_serialization() {
        let mut oversized = Document::new(3_000, 3_000).unwrap();
        let boards: Vec<_> = (0..7).map(|index| json!({
            "op":"add_board","id":format!("board{index}"),"name":"Board","x":0,"y":0,"width":3000,"height":3000
        })).collect();
        oversized.edit(&boards).unwrap();
        assert!(
            oversized
                .export_prototype_html(None)
                .unwrap_err()
                .contains("64000000 output pixels")
        );

        let mut too_many = Document::new(1, 1).unwrap();
        let boards: Vec<_> = (0..64).map(|index| json!({
            "op":"add_board","id":format!("board{index}"),"name":"Board","x":0,"y":0,"width":1,"height":1
        })).collect();
        too_many.edit(&boards).unwrap();
        assert!(
            too_many
                .export_prototype_html(None)
                .unwrap_err()
                .contains("at most 64 artboards")
        );

        let mut output = LimitedOutput::new(128, "prototype HTML");
        let doc = Document::new(1, 1).unwrap();
        let error = write_board(&mut output, &doc.artboards()[0], &[], &[0; 256]).unwrap_err();
        assert!(error.contains("exceeds 128 bytes"));
        assert!(output.bytes.len() <= 128);
    }
}
