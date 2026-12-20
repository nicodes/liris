use serde::{Deserialize, Serialize};

use super::Document;
use crate::png_render::{PngPlan, encode_png};
use package::{Package, write_package};

mod package;
mod stack;

const THUMBNAIL_SIDE: u32 = 256;

/// Maximum input and output size of an OpenRaster package.
pub const ORA_MAX_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OpenRasterInfo {
    xres: f64,
    yres: f64,
    #[serde(
        default,
        deserialize_with = "super::presentation::deserialize_name",
        skip_serializing_if = "Option::is_none"
    )]
    name: Option<String>,
}

impl Default for OpenRasterInfo {
    fn default() -> Self {
        Self {
            xres: 72.0,
            yres: 72.0,
            name: None,
        }
    }
}

impl OpenRasterInfo {
    pub(super) fn validate(&self) -> Result<(), String> {
        if [self.xres, self.yres]
            .iter()
            .any(|&rate| !rate.is_finite() || rate <= 0.0)
        {
            return Err("OpenRaster resolution must be positive and finite".into());
        }
        if let Some(name) = &self.name {
            super::presentation::validate_name(name)?;
        }
        Ok(())
    }
}

impl Document {
    /// Imports an editable layered OpenRaster image from a bounded in-memory package.
    pub fn from_ora(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > ORA_MAX_BYTES {
            return Err(format!("OpenRaster input exceeds {ORA_MAX_BYTES} bytes"));
        }
        let mut package = Package::open(bytes)?;
        let xml = package.stack_xml()?;
        stack::import(&xml, &mut package)
    }

    /// Exports the base raster layers, then renders a merged image and thumbnail.
    pub fn export_ora(&self) -> Result<Vec<u8>, String> {
        if !self.board_color_modes.is_empty() {
            return Err("Editable OpenRaster cannot preserve artboard color modes. Export a rendered image to keep the current colors.".into());
        }
        self.require_flattenable_export()?;
        let (stack, images) = stack::export(self)?;
        let images: Vec<_> = images
            .iter()
            .map(|(name, bytes)| (name.as_str(), *bytes))
            .collect();
        let plan = PngPlan::new(self, None, 1, None)?;
        let rgba = plan.render_pixels(self, None)?;
        let thumbnail = thumbnail(plan.width, plan.height, &rgba)?;
        let merged = encode_png(plan.width, plan.height, rgba)?;
        write_package(&stack, &images, &merged, &thumbnail)
    }
}

fn thumbnail(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    let largest = width.max(height);
    if largest <= THUMBNAIL_SIDE {
        return encode_png(width, height, rgba.to_vec());
    }
    let scaled = |extent| {
        ((f64::from(extent) * f64::from(THUMBNAIL_SIDE) / f64::from(largest)).round() as u32).max(1)
    };
    let (w, h) = (scaled(width), scaled(height));
    let mut output = Vec::with_capacity((w * h * 4) as usize);
    // Average in premultiplied space so transparent texels cannot tint the preview.
    for y in 0..h {
        let y0 = y * height / h;
        let y1 = (y + 1) * height / h;
        for x in 0..w {
            let x0 = x * width / w;
            let x1 = (x + 1) * width / w;
            let count = (x1 - x0) * (y1 - y0);
            let mut alpha = 0_u64;
            let mut premul = [0_u64; 3];
            for y in y0..y1 {
                let a = ((width * y + x0) * 4) as usize;
                let b = a + ((x1 - x0) * 4) as usize;
                for pixel in rgba[a..b].chunks_exact(4) {
                    let opacity = u64::from(pixel[3]);
                    alpha += opacity;
                    for (axis, channel) in premul.iter_mut().enumerate() {
                        *channel += u64::from(pixel[axis]) * opacity;
                    }
                }
            }
            if alpha == 0 {
                output.extend_from_slice(&[0; 4]);
            } else {
                output.extend(premul.map(|color| ((color + alpha / 2) / alpha) as u8));
                output.push(((alpha + u64::from(count / 2)) / u64::from(count)) as u8);
            }
        }
    }
    encode_png(w, h, output)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};

    use serde_json::json;
    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

    use super::*;

    fn rgba() -> Vec<u8> {
        encode_png(
            2,
            2,
            vec![
                220, 0, 20, 255, 0, 220, 10, 128, 15, 10, 220, 0, 240, 240, 240, 255,
            ],
        )
        .unwrap()
    }

    fn package(stack: &str) -> Vec<u8> {
        let image = rgba();
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in [
            ("mimetype", b"image/openraster".as_slice()),
            ("stack.xml", stack.as_bytes()),
            ("data/item.png", image.as_slice()),
            ("data/repeated.png", image.as_slice()),
        ] {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn part(bytes: &[u8], path: &str) -> Vec<u8> {
        let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut data = Vec::new();
        zip.by_name(path).unwrap().read_to_end(&mut data).unwrap();
        data
    }

    #[test]
    fn ora_preserves_order_names_nested_options_and_deduplicates_pngs() {
        let initial = package(
            r#"<image version="0.0.6" w="300" h="100" xres="120" name="Canvas &amp; 雪">
          <stack>
            <stack name="Paint &amp; Ink" opacity="0.5" visibility="hidden" isolation="isolate" composite-op="svg:overlay" x="1" y="2">
              <layer src="data/repeated.png" name="Ink" x="-4" y="6" edit-locked="true" composite-op="svg:screen"/>
            </stack>
            <layer src="data/item.png" name="Ink" x="3" y="4" />
          </stack>
        </image>"#,
        );
        let doc = Document::from_ora(&initial).unwrap();
        let state = doc.inspect();
        assert_eq!(
            state["openraster"],
            json!({"xres":120.0,"yres":72.0,"name":"Canvas & 雪"})
        );
        assert_eq!(state["layers"][0]["id"], "layer-1");
        assert_eq!(state["layers"][0]["name"], "Ink");
        assert_eq!(state["layers"][1]["name"], "Ink");
        assert_eq!(state["layers"][1]["x"], -3.0);
        assert_eq!(state["layers"][1]["y"], 8.0);
        assert_eq!(state["layers"][1]["locked"], true);
        assert_eq!(state["layers"][1]["blend"], "screen");
        assert_eq!(state["groups"][0]["members"], json!(["layer-2"]));
        assert_eq!(state["groups"][0]["visible"], false);
        assert_eq!(state["groups"][0]["opacity"], 0.5);
        assert_eq!(state["groups"][0]["blend"], "overlay");
        assert!(state.get("assets").is_none());
        let native = serde_json::to_value(&doc).unwrap();
        assert_eq!(native["assets"].as_array().unwrap().len(), 1);
        assert_eq!(
            serde_json::from_value::<Document>(native)
                .unwrap()
                .inspect(),
            state
        );

        let ora = doc.export_ora().unwrap();
        assert_eq!(ora, doc.export_ora().unwrap());
        let mut zip = ZipArchive::new(Cursor::new(&ora)).unwrap();
        let mimetype = zip.by_index(0).unwrap();
        assert_eq!(mimetype.name().unwrap(), "mimetype");
        assert_eq!(mimetype.compression(), zip::CompressionMethod::Stored);
        assert_eq!(
            part(&ora, "mergedimage.png"),
            doc.render_png(None, 1, None).unwrap()
        );
        let thumb = part(&ora, "Thumbnails/thumbnail.png");
        assert_eq!(&thumb[16..24], &[0, 0, 1, 0, 0, 0, 0, 85]);
        let layer_png = part(&ora, "data/layer0.png");
        assert_eq!(layer_png, rgba());
        let reopened = Document::from_ora(&ora).unwrap();
        assert_eq!(reopened.inspect(), state);
        assert_eq!(reopened.export_ora().unwrap(), ora);
    }

    #[test]
    fn ora_maps_every_editable_blend_and_rejects_unsupported_imports() {
        for css in crate::BLEND_MODES {
            let op = if *css == "normal" { "src-over" } else { css };
            let xml = format!(
                r#"<image w="4" h="4"><stack><layer name="Ink" src="data/item.png" composite-op="svg:{op}"/></stack></image>"#
            );
            let input = package(&xml);
            let doc = Document::from_ora(&input).unwrap();
            let export = doc.export_ora().unwrap();
            let stack = String::from_utf8(part(&export, "stack.xml")).unwrap();
            assert!(stack.contains(&format!(r#"composite-op="svg:{op}""#)));
        }

        for body in [
            r#"<layer src="data/item.png"><mask src="data/item.png"/></layer>"#,
            r#"<layer src="https://invalid.example/image.png"/>"#,
            r#"<layer src="../data/item.png"/>"#,
            r#"<layer src="data/item.png" composite-op="svg:dst-in"/>"#,
            r#"<layer src="data/item.png" opacity="NaN"/>"#,
            r#"<layer src="data/item.png" x="2.5"/>"#,
            r#"<stack opacity=".5" isolation="auto"><layer src="data/item.png"/></stack>"#,
            r#"<stack edit-locked="true"><layer src="data/item.png"/></stack>"#,
            r#"<stack x="2147483647"><layer src="data/item.png" x="1"/></stack>"#,
            r#"<stack><unrecognized/></stack>"#,
        ] {
            let xml = format!("<image w=\"4\" h=\"4\"><stack>{body}</stack></image>");
            assert!(Document::from_ora(&package(&xml)).is_err(), "{body}");
        }
        for xml in [
            r#"<image w="4" h="2.5"><stack/></image>"#,
            r#"<image w="4" h="2" xres="-1"><stack/></image>"#,
            r#"<image w="4" h="2"><stack/><stack/></image>"#,
            r#"<!DOCTYPE image><image w="4" h="2"><stack/></image>"#,
            r#"<?example ping?><image w="4" h="2"><stack/></image>"#,
        ] {
            assert!(Document::from_ora(&package(xml)).is_err(), "{xml}");
        }
    }

    #[test]
    fn ora_missing_group_isolation_matches_explicit_isolate() {
        let scene = |mode| {
            format!(
                r#"<image w="4" h="4"><stack><stack {mode}><layer src="data/item.png" composite-op="svg:multiply"/></stack><layer src="data/item.png"/></stack></image>"#
            )
        };
        let default = Document::from_ora(&package(&scene(""))).unwrap();
        let isolated = Document::from_ora(&package(&scene(r#"isolation="isolate""#))).unwrap();
        let auto = Document::from_ora(&package(&scene(r#"isolation="auto""#))).unwrap();
        assert_eq!(default.inspect()["groups"][0]["blend"], "normal");
        assert_eq!(default.inspect(), isolated.inspect());
        assert_eq!(
            default.render_png(None, 1, None),
            isolated.render_png(None, 1, None)
        );
        assert_ne!(
            default.render_png(None, 1, None),
            auto.render_png(None, 1, None)
        );
    }

    #[test]
    fn ora_exports_integer_translations_and_rejects_unrepresentable_artwork() {
        let mut doc = Document::from_png(&rgba(), "raster").unwrap();
        doc.edit(&[json!({"op":"transform","id":"raster","matrix":[1,0,0,1,-3,2]})])
            .unwrap();
        let exported = Document::from_ora(&doc.export_ora().unwrap()).unwrap();
        assert_eq!(exported.inspect()["layers"][0]["x"], -3.0);
        assert_eq!(exported.inspect()["layers"][0]["y"], 2.0);

        let changes = [
            json!({"op":"set","id":"raster","width":1}),
            json!({"op":"transform","id":"raster","matrix":[1,0,0,1,0.5,0]}),
            json!({"op":"transform","id":"raster","matrix":[0,1,-1,0,0,0]}),
            json!({"op":"set_board","id":"main","x":1}),
            json!({"op":"add_board","id":"extra","name":"Extra","x":0,"y":0,"width":2,"height":2}),
            json!({"op":"create","id":"vector","kind":"rectangle","x":0,"y":0,"width":1,"height":1}),
        ];
        for change in changes {
            let mut candidate = doc.clone();
            candidate.edit(std::slice::from_ref(&change)).unwrap();
            assert!(candidate.export_ora().is_err(), "{change}");
        }

        let mut doc = Document::from_ora(&package(r#"<image w="4" h="4"><stack><stack isolation="auto"><layer src="data/item.png"/></stack></stack></image>"#)).unwrap();
        doc.edit(&[json!({"op":"set","id":"group-1","opacity":0.5})])
            .unwrap();
        assert!(doc.export_ora().unwrap_err().contains("pass-through"));
    }
}
