//! Sparse channel overrides. Existing layer opacity and blend are the live fallback.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Blend, Document, Layer, layer_index};
use crate::present;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum MixChannel {
    BaseColor,
    Roughness,
    Metallic,
}

impl MixChannel {
    const ALL: [Self; 3] = [Self::BaseColor, Self::Roughness, Self::Metallic];

    fn label(self) -> &'static str {
        match self {
            Self::BaseColor => "base-color",
            Self::Roughness => "roughness",
            Self::Metallic => "metallic",
        }
    }

    fn available(self, layer: &Layer) -> bool {
        match self {
            Self::BaseColor => true,
            Self::Roughness => layer.roughness.is_some(),
            Self::Metallic => layer.metallic.is_some(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Override {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    opacity: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    blend: Option<Blend>,
}

impl Override {
    fn is_empty(&self) -> bool {
        self.opacity.is_none() && self.blend.is_none()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub(super) struct ChannelMix {
    #[serde(default, skip_serializing_if = "Override::is_empty")]
    base_color: Override,
    #[serde(default, skip_serializing_if = "Override::is_empty")]
    roughness: Override,
    #[serde(default, skip_serializing_if = "Override::is_empty")]
    metallic: Override,
}

impl ChannelMix {
    pub(super) fn is_empty(&self) -> bool {
        MixChannel::ALL
            .into_iter()
            .all(|channel| self.get(channel).is_empty())
    }

    fn get(self, channel: MixChannel) -> Override {
        match channel {
            MixChannel::BaseColor => self.base_color,
            MixChannel::Roughness => self.roughness,
            MixChannel::Metallic => self.metallic,
        }
    }

    fn slot(&mut self, channel: MixChannel) -> &mut Override {
        match channel {
            MixChannel::BaseColor => &mut self.base_color,
            MixChannel::Roughness => &mut self.roughness,
            MixChannel::Metallic => &mut self.metallic,
        }
    }

    pub(super) fn clear(&mut self, channel: MixChannel) {
        *self.slot(channel) = Override::default();
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TextureChannelMixEdit {
    material: String,
    tile: u32,
    layer: String,
    channels: Changes,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Changes {
    #[serde(default, deserialize_with = "present")]
    base_color: Option<Change>,
    #[serde(default, deserialize_with = "present")]
    roughness: Option<Change>,
    #[serde(default, deserialize_with = "present")]
    metallic: Option<Change>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Set {
        #[serde(default, deserialize_with = "present")]
        opacity: Option<f64>,
        #[serde(default, deserialize_with = "present")]
        blend: Option<Blend>,
    },
    Clear,
    InheritOpacity,
    InheritBlend,
}

impl Changes {
    fn entries(self) -> [(MixChannel, Option<Change>); 3] {
        [
            (MixChannel::BaseColor, self.base_color),
            (MixChannel::Roughness, self.roughness),
            (MixChannel::Metallic, self.metallic),
        ]
    }
}

impl Layer {
    pub(super) fn effective_mix(&self, channel: MixChannel) -> (f64, Blend) {
        let settings = self.channel_mix.get(channel);
        (
            settings.opacity.unwrap_or(self.opacity),
            settings.blend.unwrap_or(self.blend),
        )
    }

    pub(super) fn validate_channel_mix(&self) -> Result<(), String> {
        for channel in MixChannel::ALL {
            let mix = self.channel_mix.get(channel);
            if !channel.available(self) && !mix.is_empty() {
                return Err(format!(
                    "Texture layer {:?} has no {} plane to override",
                    self.id,
                    channel.label()
                ));
            }
            if mix
                .opacity
                .is_some_and(|opacity| !(0.0..=1.0).contains(&opacity))
            {
                return Err("Texture channel opacity must be between 0 and 1".into());
            }
        }
        Ok(())
    }

    fn channel_mix_report(&self) -> Value {
        let channels: serde_json::Map<_, _> = MixChannel::ALL
            .into_iter()
            .map(|channel| {
                let (opacity, blend) = self.effective_mix(channel);
                (
                    channel.label().to_owned(),
                    json!({
                        "available":channel.available(self),
                        "override":self.channel_mix.get(channel),
                        "effective":{"opacity":opacity,"blend":blend}
                    }),
                )
            })
            .collect();
        json!({"layer":self.id,"name":self.name,"visible":self.visible,
            "layer_defaults":{"opacity":self.opacity,"blend":self.blend},"channels":channels})
    }
}

impl Document {
    pub(crate) fn edit_texture_channel_mix(
        &mut self,
        edit: &TextureChannelMixEdit,
        work: &mut u64,
    ) -> Result<(), String> {
        let index = self.texture_slot_index(&edit.material, edit.tile)?;
        let mut stack = self.sculpt.as_ref().expect("texture slot").textures[index].stack();
        let layer_index = layer_index(&stack, &edit.layer)?;
        let layer = &mut stack[layer_index];
        let previous = layer.channel_mix;
        for (channel, change) in edit.channels.entries() {
            let Some(change) = change else { continue };
            if !channel.available(layer) {
                return Err(format!(
                    "Texture layer {:?} has no {} plane to override",
                    layer.id,
                    channel.label()
                ));
            }
            let settings = layer.channel_mix.slot(channel);
            match change {
                Change::Set { opacity, blend } => {
                    if opacity.is_none() && blend.is_none() {
                        return Err("Set requires a channel opacity, blend or both".into());
                    }
                    if opacity.is_some() {
                        settings.opacity = opacity;
                    }
                    if blend.is_some() {
                        settings.blend = blend;
                    }
                }
                Change::Clear => *settings = Override::default(),
                Change::InheritOpacity => settings.opacity = None,
                Change::InheritBlend => settings.blend = None,
            }
        }
        if previous == layer.channel_mix {
            return Err("Texture channel overrides would remain unchanged".into());
        }
        layer.validate_channel_mix()?;
        self.publish_stack(index, stack, work)
    }

    /// Reads override fields and effective settings for all supported channels.
    pub fn texture_channel_mix(
        &self,
        material: &str,
        tile: u32,
        id: &str,
    ) -> Result<Value, String> {
        let index = self.texture_slot_index(material, tile)?;
        let texture = &self.sculpt.as_ref().expect("texture slot").textures[index];
        let stack = texture.stack();
        let layer = &stack[layer_index(&stack, id)?];
        let mut report = layer.channel_mix_report();
        report["material"] = json!(material);
        report["tile"] = json!(tile);
        report["composite"] = json!(texture.asset);
        Ok(report)
    }

    /// Rehearses the exact validated edit without advancing history.
    pub fn preview_texture_channel_mix(&self, request: &Value) -> Result<Value, String> {
        let edit: TextureChannelMixEdit = serde_json::from_value(request.clone())
            .map_err(|error| format!("Invalid texture channel mix edit: {error}"))?;
        let before = self.texture_channel_mix(&edit.material, edit.tile, &edit.layer)?;
        let mut candidate = self.clone();
        let mut work = 0;
        candidate.edit_texture_channel_mix(&edit, &mut work)?;
        candidate.validate()?;
        let mut after = candidate.texture_channel_mix(&edit.material, edit.tile, &edit.layer)?;
        after["before"] = before;
        Ok(after)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn fixture() -> Document {
        let mut doc = Document::from_obj(crate::sculpt::texture::tests::CROSS).unwrap();
        doc.edit(&[
            json!({"op":"create_texture","material":"A","tile":1001,"width":1,"height":1,"background":"#0000ff"}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"base","channel":"roughness","value":0.25}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"base","channel":"metallic","value":0.25}),
            json!({"op":"add_texture_layer","material":"A","tile":1001,"layer":"top","background":"#ff0000"}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"top","channel":"roughness","value":0.75}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"top","channel":"metallic","value":0.5}),
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"top","opacity":0.5}),
            json!({"op":"add_texture_mask","material":"A","tile":1001,"layer":"top","background":"black"}),
            json!({"op":"paint_texture_mask","material":"A","tile":1001,"layer":"top","points":[[0.5,0.5]],"size":1,"value":0.5}),
        ]).unwrap();
        doc
    }

    fn spec(channels: Value) -> Value {
        json!({"material":"A","tile":1001,"layer":"top","channels":channels})
    }

    fn apply(doc: &mut Document, channels: Value) {
        doc.edit(&[json!({"op":"edit_texture_channel_mix","edit":spec(channels)})])
            .unwrap();
    }

    fn scalar(doc: &Document, channel: &str, layer: Option<&str>) -> u16 {
        let png = doc.texture_channel_png("A", 1001, channel, layer).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(png)).read_info().unwrap();
        let mut sample = [0; 2];
        reader.next_frame(&mut sample).unwrap();
        u16::from_be_bytes(sample)
    }

    #[test]
    fn mixed_channels_share_mask_but_have_independent_composites() {
        let mut doc = fixture();
        let raw = scalar(&doc, "roughness", Some("top"));
        let before = doc.texture_png("A", 1001).unwrap().to_vec();
        let channels = json!({
            "base-color":{"kind":"set","opacity":0.0},
            "roughness":{"kind":"set","opacity":0.75,"blend":"screen"},
            "metallic":{"kind":"set","blend":"add"}
        });
        let plan = doc
            .preview_texture_channel_mix(&spec(channels.clone()))
            .unwrap();
        assert_eq!(doc.texture_png("A", 1001).unwrap(), before);
        apply(&mut doc, channels);
        let read = doc.texture_channel_mix("A", 1001, "top").unwrap();
        assert_eq!(plan["channels"], read["channels"]);
        assert_eq!(plan["composite"], read["composite"]);
        assert_eq!(
            crate::raster::decode_texture_png(doc.texture_png("A", 1001).unwrap()).unwrap(),
            [0, 0, 255, 255]
        );
        assert_eq!(scalar(&doc, "roughness", Some("top")), raw);
        // Screen(.25, .75) applied with 0.75 layer coverage and a 50% mask.
        assert!(scalar(&doc, "roughness", None).abs_diff(30208) <= 2);
        // Add(.25, .5) applied with the inherited 0.5 opacity and a 50% mask.
        assert!(scalar(&doc, "metallic", None).abs_diff(24576) <= 2);

        let point =
            serde_json::from_value(json!({"material":"A","tile":1001,"pixel":[0,0]})).unwrap();
        let hits = doc.texture_layers_at(&point).unwrap();
        assert_eq!(
            hits["layers"][0]["channels"],
            json!(["roughness", "metallic"])
        );
        let hit = &hits["layers"][0];
        assert_eq!(hit["effective_mix"][0]["blend"], "screen");
        assert!((hit["coverage"][0].as_f64().unwrap() - 0.375).abs() < 0.00002);
        assert!((hit["coverage"][1].as_f64().unwrap() - 0.25).abs() < 0.00002);

        let mut reopened: Document =
            serde_json::from_value(serde_json::to_value(&doc).unwrap()).unwrap();
        assert_eq!(
            reopened.texture_channel_mix("A", 1001, "top").unwrap(),
            read
        );
        apply(
            &mut reopened,
            json!({
                "base-color":{"kind":"clear"},
                "roughness":{"kind":"inherit_opacity"},
                "metallic":{"kind":"inherit_blend"}
            }),
        );
        assert_eq!(reopened.texture_png("A", 1001).unwrap(), before);
        let read = reopened.texture_channel_mix("A", 1001, "top").unwrap();
        assert_eq!(
            read["channels"]["roughness"]["effective"],
            json!({"opacity":0.5,"blend":"screen"})
        );
        assert_eq!(read["channels"]["metallic"]["override"], json!({}));
        reopened.edit(&[json!({"op":"remove_texture_channel","material":"A","tile":1001,"channel":"roughness","layer":"top"})]).unwrap();
        let read = reopened.texture_channel_mix("A", 1001, "top").unwrap();
        assert_eq!(read["channels"]["roughness"]["override"], json!({}));
        assert_eq!(read["channels"]["roughness"]["available"], false);
    }

    #[test]
    fn legacy_global_updates_affect_only_inherited_fields_and_bad_edits_are_atomic() {
        let mut doc = fixture();
        let old = serde_json::to_value(&doc).unwrap();
        assert!(
            old["sculpt"]["textures"][0]["layers"][1]
                .get("channel_mix")
                .is_none()
        );
        let restored: Document = serde_json::from_value(old).unwrap();
        assert_eq!(
            restored.texture_png("A", 1001).unwrap(),
            doc.texture_png("A", 1001).unwrap()
        );
        apply(
            &mut doc,
            json!({"base-color":{"kind":"set","blend":"multiply","opacity":0.25}}),
        );
        doc.edit(&[json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"top","opacity":0,"blend":"add"})]).unwrap();
        let report = doc.texture_channel_mix("A", 1001, "top").unwrap();
        assert_eq!(
            report["channels"]["base-color"]["effective"],
            json!({"opacity":0.25,"blend":"multiply"})
        );
        assert_eq!(
            report["channels"]["metallic"]["effective"],
            json!({"opacity":0.0,"blend":"add"})
        );
        let point =
            serde_json::from_value(json!({"material":"A","tile":1001,"pixel":[0,0]})).unwrap();
        assert_eq!(
            doc.texture_layers_at(&point).unwrap()["layers"][0]["channels"],
            json!(["base-color"])
        );
        let unchanged = doc.inspect();
        for invalid in [
            json!({"base-color":{"kind":"set","opacity":0.8},"roughness":{"kind":"set","opacity":1.5}}),
            json!({"base-color":{"kind":"set","blend":"subtract"}}),
            json!({"base-color":{"kind":"set"}}),
            json!({"normal":{"kind":"set","opacity":0.6}}),
            json!({"base-color":null}),
        ] {
            assert!(
                doc.preview_texture_channel_mix(&spec(invalid.clone()))
                    .is_err()
            );
            assert!(
                doc.edit(&[json!({"op":"edit_texture_channel_mix","edit":spec(invalid)})])
                    .is_err()
            );
            assert_eq!(doc.inspect(), unchanged);
        }
    }
}
