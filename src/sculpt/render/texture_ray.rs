use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Document, SculptRenderOptions, Triangle, View, sculpt_fitted_bounds, surface_vertices,
    texture::texture_tile_uv,
};
use crate::sculpt::texture::{PickChannel, TextureLayerPoint};

/// Read a continuous point in a saved mesh's native raster projection.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SculptTextureRay {
    render: SculptRenderOptions,
    point: [f64; 2],
    channels: Option<Vec<PickChannel>>,
}

impl Document {
    /// Reports the first surface hit and any editable texture layers at its nearest texel.
    pub fn sculpt_texture_ray(&self, spec: &SculptTextureRay) -> Result<Value, String> {
        self.texture_ray_report(spec, false, None)
    }

    /// Resolves a contributing layer at a projected point without changing the project.
    pub fn pick_sculpt_texture_ray(
        &self,
        spec: &SculptTextureRay,
        layer: Option<&str>,
    ) -> Result<Value, String> {
        self.texture_ray_report(spec, true, layer)
    }

    fn texture_ray_report(
        &self,
        spec: &SculptTextureRay,
        pick: bool,
        layer: Option<&str>,
    ) -> Result<Value, String> {
        if self.sculpt_scene.is_some() {
            return Err("Projected texture picking requires a standalone mesh. Pick a texture tile directly for scene objects.".into());
        }
        if spec.render.lighting.is_some() || spec.render.frame.is_some() {
            return Err("Projected texture picking requires a static native raster view without path lighting.".into());
        }
        let saved = spec
            .render
            .camera
            .as_deref()
            .map(|name| self.camera_pose(name))
            .transpose()?;
        let mut config = spec.render.config(saved)?;
        let channels = spec.channels.clone().unwrap_or_else(|| match config.view {
            View::Roughness => vec![PickChannel::Roughness],
            View::Metallic => vec![PickChannel::Metallic],
            View::Material => vec![
                PickChannel::BaseColor,
                PickChannel::Roughness,
                PickChannel::Metallic,
            ],
            _ => vec![PickChannel::BaseColor],
        });
        TextureLayerPoint::validate_channels(&channels)?;
        if matches!(config.view, View::Uv | View::Wire) {
            return Err("Projected texture picking requires shaded, color, material, roughness or metallic view.".into());
        }
        let [x, y] = spec.point;
        if !(0.0..f64::from(config.width)).contains(&x)
            || !(0.0..f64::from(config.height)).contains(&y)
        {
            return Err("Projected point is outside the native raster viewport.".into());
        }
        let mut report = json!({"point":spec.point,"viewport":[config.width,config.height],
            "projection":config.projection.as_str(),"view":spec.render.view,
            "channels":channels,"hit":null,"layers":[]});
        let surface = self.with_sculpt_evaluation(|doc| {
            let objects = doc.evaluated_sculpt_scene()?;
            let [(_, mesh)] = objects.as_slice() else {
                return Err("Projected texture picking requires one evaluated mesh.".into());
            };
            let bounds = doc.sculpt_raster_bounds(&objects)?;
            let (center, radius) = sculpt_fitted_bounds(bounds);
            config.aim(center, radius)?;
            let vertices = surface_vertices(mesh, bounds, &config);
            let mut closest = None;
            let mut depth = f64::NEG_INFINITY;
            for (index, (&indices, &material)) in
                mesh.triangles.iter().zip(mesh.material_indices).enumerate()
            {
                let [Some(a), Some(b), Some(c)] = indices.map(|index| vertices[index as usize])
                else {
                    continue;
                };
                let projected = [a, b, c];
                let Some(triangle) = Triangle::new(projected, [0.0; 3], 0) else {
                    continue;
                };
                let Some((candidate, weights, uv)) = triangle.surface_hit(spec.point) else {
                    continue;
                };
                if candidate >= depth {
                    let weighted = std::array::from_fn::<_, 3, _>(|i| {
                        weights[i] * projected[i].inverse_distance
                    });
                    let total = weighted.iter().sum::<f64>();
                    let positions = indices.map(|i| mesh.positions[i as usize]);
                    let position = std::array::from_fn::<_, 3, _>(|axis| {
                        (0..3)
                            .map(|i| positions[i][axis] * (weighted[i] / total))
                            .sum::<f64>()
                    });
                    let [a, b, c] = indices.map(|i| mesh.uvs[i as usize]);
                    let uv_area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
                    closest = Some((
                        index,
                        mesh.materials[material as usize].clone(),
                        position,
                        (uv_area.is_finite() && uv_area != 0.0).then_some(uv),
                    ));
                    depth = candidate;
                }
            }
            Ok(closest)
        })?;
        let Some((index, material, position, uv)) = surface else {
            if pick {
                return Err("No mesh surface at this projected point.".into());
            }
            report["status"] = json!("miss");
            return Ok(report);
        };
        report["hit"] = json!({"triangle":index,"material":material,"position":position,"uv":uv});
        let Some((tile, local)) = uv.and_then(texture_tile_uv) else {
            if pick {
                return Err("The visible triangle has no usable UV in a supported tile.".into());
            }
            report["status"] = json!("unusable_uv");
            return Ok(report);
        };
        report["hit"]["tile"] = json!(tile);
        report["hit"]["tile_uv"] = json!(local);
        let texture = self.sculpt.as_ref().and_then(|mesh| {
            mesh.texture_references()
                .iter()
                .find(|item| item.material == material && item.tile == tile)
        });
        let Some(texture) = texture else {
            if pick {
                return Err("The visible material tile has no editable texture.".into());
            }
            report["status"] = json!("untextured");
            return Ok(report);
        };
        let x = ((local[0] * f64::from(texture.width)).floor() as u32).min(texture.width - 1);
        let y =
            (((1.0 - local[1]) * f64::from(texture.height)).floor() as u32).min(texture.height - 1);
        let point = TextureLayerPoint::new(material, tile, [x, y], channels);
        let layers = if pick {
            self.pick_texture_layer(&point, layer)?
        } else {
            self.texture_layers_at(&point)?
        };
        report["status"] = json!("texture");
        report["hit"]["pixel"] = json!([x, y]);
        report["hit"]["texture_size"] = layers["size"].clone();
        report["layers"] = layers["layers"].clone();
        if pick {
            report["layer"] = layers["layer"].clone();
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OCCLUSION: &str = "v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nv -1 -1 0.4\nv 1 -1 0.4\nv 1 1 0.4\nv -1 1 0.4\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvt 2 0\nvt 2 1\nusemtl Rear\nf 1/1 2/2 3/3 4/4\nusemtl Front\nf 5/2 6/5 7/6 8/3\n";

    fn query(point: [f64; 2], render: Value) -> SculptTextureRay {
        serde_json::from_value(json!({"point":point,"render":render})).unwrap()
    }

    fn view(projection: &str) -> Value {
        json!({"width":100,"height":100,"view":"color","projection":projection,"yaw":0,"pitch":0,"distance":3})
    }

    #[test]
    fn projected_texture_hit_retains_untinted_occluder_and_resolves_front_tile() {
        let mut doc = Document::from_obj(OCCLUSION.as_bytes()).unwrap();
        doc.edit(&[json!({"op":"create_texture","material":"Rear","tile":1001,"width":8,"height":8,"background":"#467359"})]).unwrap();
        let sample = query([50.0, 50.0], view("ortho"));
        let report = doc.sculpt_texture_ray(&sample).unwrap();
        assert_eq!(report["status"], "untextured");
        assert_eq!(report["hit"]["material"], "Front");
        assert_eq!(report["hit"]["tile"], 1002);
        assert!(doc.pick_sculpt_texture_ray(&sample, None).is_err());
        doc.edit(&[
            json!({"op":"create_texture","material":"Front","tile":1002,"width":9,"height":7,"background":"#b67e54"}),
            json!({"op":"add_texture_layer","material":"Front","tile":1002,"layer":"upper","background":"#e0a05d"}),
        ]).unwrap();
        let before = doc.inspect();
        let report = doc.pick_sculpt_texture_ray(&sample, None).unwrap();
        assert_eq!(report["layer"], "upper");
        assert_eq!(report["layers"][1]["layer"], "base");
        assert_eq!(report["hit"]["pixel"], json!([4, 3]));
        assert_eq!(
            doc.pick_sculpt_texture_ray(&sample, Some("base")).unwrap()["layer"],
            "base"
        );
        assert_eq!(
            doc.sculpt_texture_ray(&query([0.0, 0.0], view("ortho")))
                .unwrap()["status"],
            "miss"
        );
        assert!(
            doc.sculpt_texture_ray(&query([100.0, 50.0], view("ortho")))
                .is_err()
        );
        assert_eq!(doc.inspect(), before);
    }

    #[test]
    fn perspective_hit_matches_independent_plane_projection_and_uv() {
        let source=b"v -1 -1 -0.35\nv 1 -1 0.35\nv 1 1 0.35\nv -1 1 -0.35\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl Panel\nf 1/1 2/2 3/3 4/4\n";
        let mut doc = Document::from_obj(source).unwrap();
        doc.edit(
            &[json!({"op":"create_texture","material":"Panel","tile":1001,
            "width":18,"height":12,"background":"#467359"})],
        )
        .unwrap();
        let start = doc
            .sculpt_texture_ray(&query([60.0, 50.0], view("perspective")))
            .unwrap();
        let radius = (2.0_f64 + 0.35_f64.powi(2)).sqrt();
        let scale = 50.0 / 20.0_f64.to_radians().tan();
        let x = 10.0 * 3.0 * radius / (scale + 10.0 * 0.35);
        let u = (x + 1.0) * 0.5;
        assert_eq!(start["status"], "texture");
        assert!((start["hit"]["position"][0].as_f64().unwrap() - x).abs() < 1e-10);
        assert!((start["hit"]["uv"][0].as_f64().unwrap() - u).abs() < 1e-10);
        assert_eq!(start["hit"]["pixel"][0], (18.0 * u).floor() as u32);
        assert_eq!(texture_tile_uv([1.0, 0.0]), Some((1002, [0.0, 0.0])));
        assert_eq!(texture_tile_uv([0.999, 0.0]).unwrap().0, 1001);
        assert_eq!(texture_tile_uv([10.0, 0.5]), None);
        assert_eq!(texture_tile_uv([-0.001, 0.0]), None);
    }

    #[test]
    fn projected_texture_reports_degenerate_uv_without_falling_through() {
        let invalid = OCCLUSION.replace("f 5/2 6/5 7/6 8/3", "f 5/2 6/2 7/2 8/2");
        let doc = Document::from_obj(invalid.as_bytes()).unwrap();
        let hit = doc
            .sculpt_texture_ray(&query([50.0, 50.0], view("ortho")))
            .unwrap();
        assert_eq!(hit["status"], "unusable_uv");
        assert_eq!(hit["hit"]["material"], "Front");
        assert_eq!(hit["hit"]["uv"], Value::Null);
        assert!(
            doc.sculpt_texture_ray(&query(
                [50.0, 50.0],
                json!({"width":100,"height":100,"view":"wire"})
            ))
            .is_err()
        );
    }
}
