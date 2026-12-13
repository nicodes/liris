use std::fmt::Write;

use serde::{Deserialize, Serialize};

/// Maximum UTF-8 byte length for a layer or group display name.
pub const MAX_DISPLAY_NAME_BYTES: usize = 512;

macro_rules! blend_modes {
    ($( $variant:ident => $css:literal ),+ $(,)?) => {
        /// Editable CSS blend modes shared by layers and groups.
        pub const BLEND_MODES: &[&str] = &[$($css),+];

        #[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
        pub(super) enum Blend {
            $(#[serde(rename = $css)] $variant,)+
            #[serde(rename = "pass-through")]
            PassThrough,
        }

        impl Blend {
            pub(super) fn css(self) -> Option<&'static str> {
                match self {
                    $(Self::$variant => Some($css),)+
                    Self::PassThrough => None,
                }
            }

            pub(super) fn parse_css(value: &str) -> Result<Self, String> {
                match value {
                    $($css => Ok(Self::$variant),)+
                    _ => Err(format!("unsupported SVG blend mode {value:?}")),
                }
            }
        }
    };
}

blend_modes! {
    Normal => "normal",
    Multiply => "multiply",
    Screen => "screen",
    Overlay => "overlay",
    Darken => "darken",
    Lighten => "lighten",
    ColorDodge => "color-dodge",
    ColorBurn => "color-burn",
    HardLight => "hard-light",
    SoftLight => "soft-light",
    Difference => "difference",
    Exclusion => "exclusion",
    Hue => "hue",
    Saturation => "saturation",
    Color => "color",
    Luminosity => "luminosity",
}

impl Blend {
    pub(super) fn normal() -> Self {
        Self::Normal
    }
    pub(super) fn pass_through() -> Self {
        Self::PassThrough
    }
    pub(super) fn is_normal(&self) -> bool {
        *self == Self::Normal
    }
    pub(super) fn is_pass_through(&self) -> bool {
        *self == Self::PassThrough
    }

    pub(super) fn write_layer(self, output: &mut String) {
        if self != Self::Normal
            && let Some(css) = self.css()
        {
            let _ = write!(output, " style=\"mix-blend-mode:{css}\"");
        }
    }

    pub(super) fn write_mask_metadata(self, output: &mut String) {
        if self != Self::Normal
            && let Some(css) = self.css()
        {
            let _ = write!(output, " data-blend=\"{css}\"");
        }
    }

    pub(super) fn write_group(self, output: &mut String) {
        if self == Self::Normal {
            output.push_str(" style=\"isolation:isolate\"");
        } else if let Some(css) = self.css() {
            let _ = write!(output, " style=\"isolation:isolate;mix-blend-mode:{css}\"");
        }
    }
}

pub(super) fn validate_name(name: &str) -> Result<(), String> {
    if name.len() > MAX_DISPLAY_NAME_BYTES
        || name
            .chars()
            .any(|character| character.is_control() || matches!(character, '\u{fffe}' | '\u{ffff}'))
    {
        return Err(format!(
            "display name must be at most {MAX_DISPLAY_NAME_BYTES} UTF-8 bytes without control or invalid XML characters"
        ));
    }
    Ok(())
}

pub(super) fn parse_name(name: &str) -> Result<Option<String>, String> {
    validate_name(name)?;
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

pub(super) fn deserialize_name<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    let value = String::deserialize(deserializer)?;
    parse_name(&value).map_err(serde::de::Error::custom)
}

pub(super) fn write_name(name: Option<&str>, output: &mut String) {
    let Some(name) = name else { return };
    output.push_str(" data-name=\"");
    for character in name.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            _ => output.push(character),
        }
    }
    output.push('"');
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use serde_json::json;

    use crate::{AnimationOptions, Document};

    use super::*;

    fn scene() -> Document {
        let mut doc = Document::new(20, 16).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"rectangle","id":"back","x":0,"y":0,"width":10,"height":10,"fill":"#808080"}),
            json!({"op":"create","kind":"rectangle","id":"front","x":0,"y":0,"width":10,"height":10,"fill":"#e0e0e0"}),
            json!({"op":"create","kind":"rectangle","id":"side","x":12,"y":0,"width":4,"height":4,"fill":"#fff"}),
            json!({"op":"group","id":"group","members":["front","side"]}),
        ]).unwrap();
        doc
    }

    fn first_pixel(bytes: Vec<u8>) -> [u8; 4] {
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut buffer).unwrap();
        buffer[..4].try_into().unwrap()
    }

    #[test]
    fn group_blend_isolation_opacity_and_visibility_change_compositing() {
        let mut doc = scene();
        doc.edit(&[json!({"op":"set","id":"front","blend":"multiply"})])
            .unwrap();
        let pixels = |doc: &Document| first_pixel(doc.render_png(None, 1, None).unwrap());
        assert_eq!(pixels(&doc), [112, 112, 112, 255]);
        doc.edit(&[json!({"op":"set","id":"group","blend":"normal"})])
            .unwrap();
        assert_eq!(pixels(&doc), [224, 224, 224, 255]);
        doc.edit(&[json!({"op":"set","id":"group","opacity":0.5})])
            .unwrap();
        let faded = pixels(&doc);
        assert!(faded[0].abs_diff(176) <= 1);
        assert_eq!(faded[3], 255);
        doc.edit(&[json!({"op":"set","id":"group","visible":false})])
            .unwrap();
        assert_eq!(pixels(&doc), [128, 128, 128, 255]);
        let imported = Document::from_svg(&doc.svg().unwrap()).unwrap();
        assert_eq!(pixels(&imported), pixels(&doc));
        assert!(imported.inspect().get("groups").is_none());
        assert_eq!(imported.inspect()["layers"].as_array().unwrap().len(), 1);
        let reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(reopened.inspect()["groups"], doc.inspect()["groups"]);
        assert_eq!(reopened.inspect()["layers"][1]["visible"], true);
        doc.edit(&[json!({"op":"fit_board","id":"main"})]).unwrap();
        assert_eq!(doc.inspect()["artboards"][0]["width"], json!(10));
    }

    #[test]
    fn names_are_independent_of_ids_and_round_trip_with_escaped_svg() {
        let mut doc = scene();
        let name = "Paint ＆ <path> & \"quote\" 'name'";
        doc.edit(&[
            json!({"op":"set","id":"front","name":name,"blend":"color-dodge"}),
            json!({"op":"set","id":"group","name":"Over & under"}),
        ])
        .unwrap();
        let svg = doc.svg().unwrap();
        assert!(svg.contains(
            r#"data-name="Paint ＆ &lt;path&gt; &amp; &quot;quote&quot; &apos;name&apos;""#
        ));
        assert!(svg.contains(r#"style="mix-blend-mode:color-dodge""#));
        let reopened = Document::from_svg(&svg).unwrap();
        assert_eq!(reopened.inspect()["groups"][0]["name"], "Over & under");
        assert_eq!(reopened.inspect()["layers"][1]["name"], name);
        assert_eq!(reopened.inspect()["layers"][1]["id"], "front");
        doc.edit(&[json!({"op":"set","id":"front","name":"","blend":"normal"})])
            .unwrap();
        assert!(doc.inspect()["layers"][1].get("name").is_none());
        assert!(doc.inspect()["layers"][1].get("blend").is_none());
    }

    #[test]
    fn malformed_and_locked_presentation_edits_rollback() {
        let mut doc = scene();
        let defaults = doc.inspect();
        for invalid in [
            json!({"op":"set","id":"front","name":"Bad\nName"}),
            json!({"op":"set","id":"front","name":"🚀".repeat(MAX_DISPLAY_NAME_BYTES / 4 + 1)}),
            json!({"op":"set","id":"front","blend":"pass-through"}),
            json!({"op":"set","id":"group","opacity":1.1}),
            json!({"op":"set","id":"group","width":2.0}),
            json!({"op":"set","id":"group","locked":true}),
            json!({"op":"set","id":"group","blend":"plus"}),
            json!({"op":"set","id":"group","name":null}),
        ] {
            assert!(
                doc.edit(&[json!({"op":"set","id":"back","name":"Backdrop"}), invalid])
                    .is_err()
            );
            assert_eq!(doc.inspect(), defaults);
        }
        doc.edit(&[json!({"op":"set","id":"front","locked":true})])
            .unwrap();
        for id in ["front", "group"] {
            assert!(
                doc.edit(&[json!({"op":"set","id":id,"name":"Protected"})])
                    .is_err()
            );
        }
        doc.edit(&[
            json!({"op":"set","id":"front","locked":false}),
            json!({"op":"set","id":"group","opacity":0.5}),
        ])
        .unwrap();
        assert!(doc.edit(&[json!({"op":"ungroup","id":"group"})]).is_err());
    }

    #[test]
    fn svg_singleton_groups_keep_presentation_and_hidden_animation_stays_a_hold() {
        let mut doc = Document::from_svg(
            r##"<svg width="20" height="16"><g id="single" data-name="Group" display="none" opacity=".75" style="mix-blend-mode:screen"><rect id="rect" width="10" height="10" fill="#eef"/></g></svg>"##,
        ).unwrap();
        let state = doc.inspect();
        assert_eq!(state["groups"][0]["members"], json!(["rect"]));
        assert_eq!(state["groups"][0]["blend"], "screen");
        assert_eq!(state["groups"][0]["visible"], false);
        assert_eq!(state["groups"][0]["opacity"], 0.75);
        assert_eq!(state["layers"][0]["visible"], true);
        doc.edit(&[
            json!({"op":"set_timeline","fps":24,"frames":4}),
            json!({"op":"set_key","id":"rect","frame":0,"x":0}),
            json!({"op":"set_key","id":"rect","frame":3,"x":8}),
        ])
        .unwrap();
        let apng = doc.render_apng(AnimationOptions::default(), 0).unwrap();
        let reader = png::Decoder::new(Cursor::new(apng)).read_info().unwrap();
        assert_eq!(reader.info().animation_control.unwrap().num_frames, 1);
        doc.edit(&[json!({"op":"set","id":"single","visible":true})])
            .unwrap();
        assert!(first_pixel(doc.render_png(None, 1, None).unwrap())[3] > 0);
    }

    #[test]
    fn svg_omits_hidden_group_assets_but_keeps_assets_shared_with_visible_layers() {
        use crate::{png_render::encode_png, raster::Placement};
        let shared = encode_png(1, 1, vec![255, 0, 0, 255]).unwrap();
        let hidden = encode_png(1, 1, vec![0, 0, 255, 255]).unwrap();
        let mut doc = Document::new(20, 20).unwrap();
        for (id, png) in [
            ("visible", &shared),
            ("shared", &shared),
            ("private", &hidden),
        ] {
            doc.apply_raster(Placement::new(png, id, 0.0, 0.0).unwrap())
                .unwrap();
        }
        doc.edit(&[
            json!({"op":"group","id":"group","members":["shared","private"]}),
            json!({"op":"set","id":"group","name":"Hidden <group>","blend":"normal","visible":false}),
        ]).unwrap();
        let svg = doc.svg().unwrap();
        assert_eq!(svg.matches("<image ").count(), 1);
        assert_eq!(svg.matches("<use ").count(), 1);
        assert!(svg.contains(r#"id="visible""#));
        assert!(!svg.contains("Hidden"));
        doc.edit(&[
            json!({"op":"set","id":"group","visible":true}),
            json!({"op":"set","id":"shared","visible":false}),
            json!({"op":"set","id":"private","visible":false}),
        ])
        .unwrap();
        assert_eq!(doc.svg().unwrap(), svg);
    }

    #[test]
    fn clip_mask_blend_round_trips_without_changing_the_silhouette() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"clip","id":"group","mask":"front"}),
            json!({"op":"set","id":"front","name":"Mask","fill":"#ccc","stroke":"#ddd","stroke_width":2,"blend":"screen"}),
        ]).unwrap();
        let expected = doc.svg().unwrap();
        assert!(expected.contains(r#"data-name="Mask" data-blend="screen""#));
        assert_eq!(
            expected
                .matches(r#" style="mix-blend-mode:screen""#)
                .count(),
            2
        );
        let imported = Document::from_svg(&expected).unwrap();
        assert_eq!(imported.svg().unwrap(), expected);
        assert_eq!(imported.inspect()["layers"][1]["blend"], "screen");

        doc.edit(&[json!({"op":"set","id":"side","visible":false})])
            .unwrap();
        let mask_only = doc.svg().unwrap();
        assert_eq!(
            Document::from_svg(&mask_only).unwrap().svg().unwrap(),
            mask_only
        );
        doc.edit(&[json!({"op":"set","id":"group","visible":false})])
            .unwrap();
        let hidden = doc.svg().unwrap();
        assert!(!hidden.contains("clipPath"));
        let imported = Document::from_svg(&hidden).unwrap();
        assert_eq!(hidden, imported.svg().unwrap());
        assert_eq!(
            first_pixel(imported.render_png(None, 1, None).unwrap()),
            [128, 128, 128, 255]
        );
    }
}
