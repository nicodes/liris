//! Read an offline editor observation without opening an effect or project.
use std::io::Cursor;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::plugin_bounce::{
    PLUGIN_PARAM_MAX_COUNT, PluginFormat, PluginParameter, PluginParameterCatalog,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Result, argument, read_source};

pub(crate) const VERB: &str = "inspect-clap-editor-report";
pub(crate) const MAX_INPUT: usize = 6 * 1024 * 1024;
const MAX_PNG: usize = 3 * 1024 * 1024;
const MAX_WIDTH: u32 = 1024;
const MAX_HEIGHT: u32 = 768;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Report {
    version: u32,
    kind: String,
    format: PluginFormat,
    effect: String,
    plugin_sha256: String,
    platform: String,
    api: String,
    floating: bool,
    image: Image,
    parameters: Vec<Observation>,
    limitations: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Image {
    encoding: String,
    mime: String,
    width: u32,
    height: u32,
    data: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    parameter: PluginParameter,
    #[serde(deserialize_with = "observed_value")]
    current: Option<f64>,
}

fn observed_value<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Option<f64>, D::Error> {
    Option::<f64>::deserialize(input)
}

pub(crate) fn describe() -> Value {
    json!({
        "verb":VERB,
        "syntax":"liris audio inspect-clap-editor-report REPORT|-",
        "arguments":[argument("report","local-json-file-or-stdin",true)],
        "options":[],
        "examples":["liris audio inspect-clap-editor-report ./editor-review.json",
                    "liris audio inspect-clap-editor-report - < ./editor-review.json"],
        "result":"Validated version 1 report under observation, with the screenshot file and decoded RGB SHA-256 digests.",
        "limits":{"input_bytes":MAX_INPUT,"png_bytes":MAX_PNG,"width":MAX_WIDTH,"height":MAX_HEIGHT,
                  "parameters":PLUGIN_PARAM_MAX_COUNT},
        "scope":"Reads saved observations on any platform. The reported module digest is checked for syntax; no module is opened and no provenance is asserted."
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [source] = args else {
        return Err("Expected liris audio inspect-clap-editor-report REPORT|-".into());
    };
    inspect(&read_source(source, MAX_INPUT, "editor review")?).map(Some)
}

pub(crate) fn inspect(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > MAX_INPUT {
        return Err("Editor review exceeds 6 MiB".into());
    }
    let report: Report = serde_json::from_slice(bytes)
        .map_err(|error| format!("Invalid editor review JSON: {error}"))?;
    if report.version != 1 || report.kind != "clap-editor-review" {
        return Err("Expected a version 1 CLAP editor review".into());
    }
    if report.format != PluginFormat::Clap || report.api != "x11" || report.floating {
        return Err("Version 1 requires an embedded X11 CLAP editor observation".into());
    }
    if !bounded_text(&report.platform, 200)
        || report.limitations.len() > 16
        || report
            .limitations
            .iter()
            .any(|text| !bounded_text(text, 240))
    {
        return Err("Invalid editor review platform or limitations".into());
    }
    let Report {
        version,
        effect,
        format,
        plugin_sha256,
        parameters,
        ..
    } = report;
    let (parameters, values): (Vec<_>, Vec<_>) = parameters
        .into_iter()
        .map(|entry| (entry.parameter, entry.current))
        .unzip();
    let catalog = PluginParameterCatalog {
        version,
        format,
        effect,
        plugin_sha256,
        parameters,
    };
    catalog.validate()?;
    let parameters = catalog
        .parameters
        .into_iter()
        .zip(values)
        .map(|(parameter, current)| {
            if current.is_some_and(|value| {
                !value.is_finite() || !(parameter.minimum..=parameter.maximum).contains(&value)
            }) {
                return Err(format!(
                    "Invalid observation for parameter {}",
                    parameter.id
                ));
            }
            Ok(Observation { parameter, current })
        })
        .collect::<Result<Vec<_>>>()?;
    let report = Report {
        effect: catalog.effect,
        plugin_sha256: catalog.plugin_sha256,
        parameters,
        ..report
    };
    let (png, rgb) = decode_png(&report.image)?;
    Ok(json!({
        "observation":report,
        "authenticity_verified":false,
        "png_sha256":format!("{:x}",Sha256::digest(&png)),
        "rgb_sha256":format!("{:x}",Sha256::digest(&rgb)),
    }))
}

fn bounded_text(text: &str, max_chars: usize) -> bool {
    !text.trim().is_empty()
        && text.chars().count() <= max_chars
        && !text.chars().any(char::is_control)
}

fn decode_png(image: &Image) -> Result<(Vec<u8>, Vec<u8>)> {
    if image.encoding != "base64" || image.mime != "image/png" {
        return Err("Expected a base64 PNG editor snapshot".into());
    }
    if !(1..=MAX_WIDTH).contains(&image.width) || !(1..=MAX_HEIGHT).contains(&image.height) {
        return Err("Editor snapshot exceeds the 1024×768 review bounds".into());
    }
    if image.data.len() > MAX_PNG * 4 / 3 {
        return Err("Editor snapshot exceeds 3 MiB".into());
    }
    let png = STANDARD
        .decode(&image.data)
        .map_err(|_| "Invalid editor snapshot base64")?;
    check_chunks(&png, image.width, image.height)?;
    let invalid = |_| "Invalid or truncated editor snapshot PNG".to_owned();
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(&png),
        png::Limits {
            bytes: 4 * 1024 * 1024,
        },
    );
    decoder.ignore_checksums(false);
    let mut reader = decoder.read_info().map_err(invalid)?;
    let mut rgb = vec![0; (image.width * image.height * 3) as usize];
    reader.next_frame(&mut rgb).map_err(invalid)?;
    reader.finish().map_err(invalid)?;
    Ok((png, rgb))
}

// p309 emits only these chunks. Reject metadata, animated images and appended
// content before decoding or passing bytes to a browser image element.
fn check_chunks(png: &[u8], width: u32, height: u32) -> Result<()> {
    let mut remaining = png
        .strip_prefix(b"\x89PNG\r\n\x1a\n")
        .ok_or("Invalid editor snapshot PNG signature")?;
    let mut saw_data = false;
    for index in 0..4096 {
        let header = remaining.get(..8).ok_or("Truncated editor snapshot PNG")?;
        let size = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        if size > MAX_PNG {
            return Err("Invalid editor snapshot PNG chunk length".into());
        }
        let payload = remaining
            .get(8..8 + size)
            .ok_or("Truncated editor snapshot PNG")?;
        remaining = remaining
            .get(12 + size..)
            .ok_or("Truncated editor snapshot PNG")?;
        match &header[4..] {
            b"IHDR" if index == 0 && size == 13 => {
                if payload[..4] != width.to_be_bytes()
                    || payload[4..8] != height.to_be_bytes()
                    || payload[8..] != [8, 2, 0, 0, 0]
                {
                    return Err("Expected an 8-bit RGB PNG matching the reported dimensions".into());
                }
            }
            b"IDAT" if index > 0 => saw_data = true,
            b"IEND" if size == 0 && saw_data && remaining.is_empty() => return Ok(()),
            _ => return Err("Unexpected chunk in editor snapshot PNG".into()),
        }
    }
    Err("Editor snapshot PNG has too many chunks".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PIXELS: &[u8] = &[20, 50, 100, 45, 255, 0];

    fn fixture() -> (Vec<u8>, Value) {
        let mut png = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png, 2, 1);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(PIXELS)
                .unwrap();
        }
        let report = json!({
            "version":1,"kind":"clap-editor-review","format":"clap",
            "effect":"org.example.colour","plugin_sha256":"a".repeat(64),
            "platform":"Synthetic capture","api":"x11","floating":false,
            "image":{"encoding":"base64","mime":"image/png","width":2,"height":1,"data":STANDARD.encode(&png)},
            "parameters":[{"current":-2,"parameter":{
                "id":4,"name":"Trim","unit":"dB","module":"Input",
                "minimum":-12,"maximum":12,"default":0,"step":null,"automatable":true,
                "read_only":false,"hidden":false,"bypass":false,"native_flags":0
            }}],
            "limitations":["Authored verification fixture."]
        });
        (png, report)
    }

    fn inspect_value(report: &Value) -> Result<Value> {
        inspect(&serde_json::to_vec(report).unwrap())
    }

    #[test]
    fn checks_pixels_and_current_values_without_attesting_origin() {
        let (png, mut report) = fixture();
        let output = inspect_value(&report).unwrap();
        assert_eq!(output["authenticity_verified"], false);
        assert_eq!(output["observation"]["parameters"][0]["current"], -2.0);
        assert_eq!(output["png_sha256"], format!("{:x}", Sha256::digest(&png)));
        assert_eq!(
            output["rgb_sha256"],
            format!("{:x}", Sha256::digest(PIXELS))
        );
        report["parameters"][0]["current"] = Value::Null;
        assert!(inspect_value(&report).is_ok());
        report["parameters"][0]
            .as_object_mut()
            .unwrap()
            .remove("current");
        assert!(inspect_value(&report).is_err());
    }

    #[test]
    fn refuses_invalid_identity_parameters_and_file_shape() {
        let (_, report) = fixture();
        for (field, value) in [
            ("version", json!(2)),
            ("plugin_sha256", json!("not-a-digest")),
            ("floating", json!(true)),
            ("format", json!("vst3")),
            ("location", json!("https://example.test/sample")),
        ] {
            let mut invalid = report.clone();
            invalid[field] = value;
            assert!(inspect_value(&invalid).is_err(), "{field}");
        }
        let mut invalid = report;
        invalid["parameters"][0]["current"] = json!(12.01);
        assert!(inspect_value(&invalid).is_err());
        assert!(inspect(&vec![b' '; MAX_INPUT + 1]).is_err());
    }

    #[test]
    fn refuses_corrupt_and_incompatible_pngs() {
        let (png, mut report) = fixture();
        let mut corrupt = png.clone();
        let last = corrupt.len() - 1;
        corrupt[last] ^= 1;
        for data in [
            corrupt,
            png[..png.len() - 4].to_vec(),
            [png.clone(), b"<svg />".to_vec()].concat(),
        ] {
            report["image"]["data"] = json!(STANDARD.encode(data));
            assert!(inspect_value(&report).is_err());
        }
        report["image"]["data"] = json!(STANDARD.encode(png));
        report["image"]["width"] = json!(3);
        assert!(inspect_value(&report).is_err());
        report["image"]["width"] = json!(1025);
        assert!(inspect_value(&report).is_err());
    }
}
