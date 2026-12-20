use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, Layer, MixChannel, Texture, layer_index, plane::unpack};
use crate::raster::{Assets, texture_pixel};

/// A read-only point query on a saved texture tile. Coordinates count from the top left.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureLayerPoint {
    material: String,
    tile: u32,
    pixel: [u32; 2],
    #[serde(default = "all_channels")]
    channels: Vec<PickChannel>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(in crate::sculpt) enum PickChannel {
    BaseColor,
    Roughness,
    Metallic,
}

impl PickChannel {
    fn mix(self) -> MixChannel {
        match self {
            Self::BaseColor => MixChannel::BaseColor,
            Self::Roughness => MixChannel::Roughness,
            Self::Metallic => MixChannel::Metallic,
        }
    }
}

#[derive(Serialize)]
struct EffectiveMix {
    channel: PickChannel,
    opacity: f64,
    blend: super::Blend,
}

fn all_channels() -> Vec<PickChannel> {
    vec![
        PickChannel::BaseColor,
        PickChannel::Roughness,
        PickChannel::Metallic,
    ]
}

#[derive(Serialize)]
struct Hit<'a> {
    layer: &'a str,
    name: &'a str,
    blend: super::Blend,
    opacity: f64,
    channels: Vec<PickChannel>,
    coverage: Vec<f64>,
    effective_mix: Vec<EffectiveMix>,
}

struct Pixel<'a> {
    assets: &'a Assets,
    size: [u32; 2],
    at: [u32; 2],
}

impl Pixel<'_> {
    fn sample(&self, id: &str) -> Result<[u8; 4], String> {
        let image = self
            .assets
            .image(id)
            .ok_or("Missing Sculpt texture layer asset.")?;
        texture_pixel(&image.png, self.size, self.at)
    }

    fn hit<'a>(
        &self,
        layer: &'a Layer,
        channels: &[PickChannel],
    ) -> Result<Option<Hit<'a>>, String> {
        let mask = layer
            .mask_enabled()
            .map(|mask| self.sample(&mask.asset).map(|sample| mask.amount(&sample)))
            .transpose()?
            .unwrap_or(u16::MAX);
        if mask == 0 {
            return Ok(None);
        }

        let mut hit = Hit {
            layer: &layer.id,
            name: &layer.name,
            blend: layer.blend,
            opacity: layer.opacity,
            channels: Vec::new(),
            coverage: Vec::new(),
            effective_mix: Vec::new(),
        };
        for &channel in channels {
            let (opacity, blend) = layer.effective_mix(channel.mix());
            if opacity == 0.0 {
                continue;
            }
            let alpha = match channel {
                PickChannel::BaseColor => {
                    let source = f32::from(self.sample(&layer.asset)?[3]);
                    f64::from(source * (opacity as f32 / 255.0) * (f32::from(mask) / 65535.0))
                }
                PickChannel::Roughness | PickChannel::Metallic => {
                    let plane = match channel {
                        PickChannel::Roughness => layer.roughness.as_ref(),
                        PickChannel::Metallic => layer.metallic.as_ref(),
                        PickChannel::BaseColor => unreachable!("scalar channel"),
                    };
                    let Some(plane) = plane else { continue };
                    let (_, source) = unpack(&self.sample(&plane.asset)?);
                    f64::from(source) / 65535.0 * opacity * (f64::from(mask) / 65535.0)
                }
            };
            if alpha > 0.0 {
                hit.channels.push(channel);
                hit.coverage.push(alpha);
                hit.effective_mix.push(EffectiveMix {
                    channel,
                    opacity,
                    blend,
                });
            }
        }
        Ok((!hit.channels.is_empty()).then_some(hit))
    }
}

impl TextureLayerPoint {
    pub(in crate::sculpt) fn new(
        material: String,
        tile: u32,
        pixel: [u32; 2],
        channels: Vec<PickChannel>,
    ) -> Self {
        Self {
            material,
            tile,
            pixel,
            channels,
        }
    }

    pub(in crate::sculpt) fn validate_channels(channels: &[PickChannel]) -> Result<(), String> {
        if channels.is_empty()
            || channels.len() > 3
            || channels
                .iter()
                .enumerate()
                .any(|(i, c)| channels[..i].contains(c))
        {
            return Err("Specify one to three distinct texture channels.".into());
        }
        Ok(())
    }

    fn check(&self, texture: &Texture) -> Result<(), String> {
        if self.pixel[0] >= texture.width || self.pixel[1] >= texture.height {
            return Err(format!(
                "Texture pixel is outside the {} × {} tile.",
                texture.width, texture.height
            ));
        }
        Self::validate_channels(&self.channels)
    }
}

impl Document {
    /// Lists contributing layers from top to bottom in the requested channels.
    pub fn texture_layers_at(&self, point: &TextureLayerPoint) -> Result<Value, String> {
        self.texture_point_report(point, false, None)
    }

    /// Resolves one contributing layer without changing the saved graph or revision.
    pub fn pick_texture_layer(
        &self,
        point: &TextureLayerPoint,
        layer: Option<&str>,
    ) -> Result<Value, String> {
        self.texture_point_report(point, true, layer)
    }

    fn texture_point_report(
        &self,
        point: &TextureLayerPoint,
        pick: bool,
        layer: Option<&str>,
    ) -> Result<Value, String> {
        let index = self.texture_slot_index(&point.material, point.tile)?;
        let texture = &self.sculpt.as_ref().expect("texture slot").textures[index];
        point.check(texture)?;
        let stack = texture.stack();
        if let Some(id) = layer {
            layer_index(&stack, id)?;
        }
        let pixel = Pixel {
            assets: &self.assets,
            size: [texture.width, texture.height],
            at: point.pixel,
        };
        let mut hits = Vec::new();
        for entry in stack.iter().rev().filter(|layer| layer.visible) {
            if let Some(hit) = pixel.hit(entry, &point.channels)? {
                hits.push(hit);
            }
        }
        let mut report = json!({"material":point.material,"tile":point.tile,"pixel":point.pixel,
            "size":pixel.size,"channels":point.channels,"layers":hits});
        if pick {
            let hit = match layer {
                Some(id) => hits.iter().find(|hit| hit.layer == id).ok_or_else(|| {
                    format!(
                        "Layer {id:?} has no contribution at this pixel in the requested channels."
                    )
                })?,
                None => hits.first().ok_or(
                    "No texture layer contributes at this pixel in the requested channels.",
                )?,
            };
            report["layer"] = json!(hit.layer);
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point(channels: Value, px: [u32; 2]) -> TextureLayerPoint {
        serde_json::from_value(json!({"material":"A","tile":1001,"pixel":px,"channels":channels}))
            .unwrap()
    }

    #[test]
    fn layers_at_uses_top_order_and_the_saved_mask_channel_and_blend() {
        let mut doc = Document::from_obj(crate::sculpt::texture::tests::CROSS).unwrap();
        let all = json!(["base-color", "roughness", "metallic"]);
        let focus = point(all.clone(), [2, 2]);
        doc.edit(&[json!({"op":"create_texture","material":"A","tile":1001,
            "width":5,"height":5,"background":"#324c60"})])
            .unwrap();
        assert_eq!(
            doc.pick_texture_layer(&focus, None).unwrap()["layer"],
            "base"
        );
        doc.edit(&[
            json!({"op":"add_texture_layer","material":"A","tile":1001,"layer":"rough"}),
            json!({"op":"fill_texture_channel","material":"A","tile":1001,"layer":"rough","channel":"roughness","value":0.4}),
            json!({"op":"add_texture_layer","material":"A","tile":1001,"layer":"ink","background":"#ffffff"}),
            json!({"op":"set_texture_layer","material":"A","tile":1001,"layer":"ink","blend":"multiply","opacity":0.5}),
            json!({"op":"add_texture_mask","material":"A","tile":1001,"layer":"ink","background":"black"}),
            json!({"op":"paint_texture_mask","material":"A","tile":1001,"layer":"ink","points":[[2.5,2.5]],"size":1,"value":0.5}),
        ]).unwrap();
        let before = doc.inspect();
        let report = doc.texture_layers_at(&focus).unwrap();
        assert_eq!(report["layers"][0]["layer"], "ink");
        assert_eq!(report["layers"][0]["channels"], json!(["base-color"]));
        assert_eq!(report["layers"][0]["blend"], "multiply");
        let coverage = report["layers"][0]["coverage"][0].as_f64().unwrap();
        assert!((coverage - 0.25).abs() < 0.00002);
        assert_eq!(report["layers"][1]["layer"], "rough");
        assert_eq!(report["layers"][2]["layer"], "base");
        assert_eq!(
            doc.pick_texture_layer(&focus, Some("rough")).unwrap()["layer"],
            "rough"
        );
        let off = point(all, [0, 0]);
        assert_eq!(
            doc.pick_texture_layer(&off, None).unwrap()["layer"],
            "rough"
        );
        assert!(
            doc.pick_texture_layer(&off, Some("ink"))
                .unwrap_err()
                .contains("no contribution")
        );
        let metallic = point(json!(["metallic"]), [2, 2]);
        assert_eq!(
            doc.texture_layers_at(&metallic).unwrap()["layers"],
            json!([])
        );
        assert!(doc.pick_texture_layer(&metallic, None).is_err());
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn layers_at_refuses_bad_coordinates_and_repeated_channels() {
        let mut doc = Document::from_obj(crate::sculpt::texture::tests::CROSS).unwrap();
        doc.edit(&[json!({"op":"create_texture","material":"A","tile":1001,
            "width":2,"height":3,"background":"#000000"})])
            .unwrap();
        for spec in [
            point(json!(["base-color"]), [2, 0]),
            point(json!(["base-color"]), [0, 3]),
            point(json!([]), [0, 0]),
            point(json!(["base-color", "base-color"]), [0, 0]),
        ] {
            assert!(doc.texture_layers_at(&spec).is_err());
        }
    }
}
