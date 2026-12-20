use std::{fmt::Write, sync::OnceLock};

use super::{
    evaluate::{self, Baked, Raster, Size},
    *,
};
use crate::{
    SculptMeshMap, SculptRenderOptions,
    raster::{Image, encode_image},
};

use super::super::{MeshMapPlacement, TexturePlacement};

const MAPS_FOR_PREVIEW: [MaterialOutput; 5] = [
    MaterialOutput::BaseColor,
    MaterialOutput::Roughness,
    MaterialOutput::Metallic,
    MaterialOutput::Normal,
    MaterialOutput::Height,
];
const MAPS_TO_APPLY: [MaterialOutput; 4] = [
    MaterialOutput::BaseColor,
    MaterialOutput::Roughness,
    MaterialOutput::Metallic,
    MaterialOutput::Normal,
];

/// Camera and map sampling settings for the procedural material preview.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MaterialPreview {
    pub width: u32,
    pub height: u32,
    pub size: u32,
    pub yaw: f64,
    pub pitch: f64,
    pub mesh: PreviewMesh,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewMesh {
    #[default]
    Sphere,
    Plane,
}

impl Default for MaterialPreview {
    fn default() -> Self {
        Self {
            width: 600,
            height: 480,
            size: 256,
            yaw: 36.0,
            pitch: 24.0,
            mesh: PreviewMesh::Sphere,
        }
    }
}

/// Bake the graph into an occupied UV material slot.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialApply {
    pub material: String,
    pub tile: u32,
    pub size: u32,
    #[serde(default)]
    pub replace: bool,
}

impl Document {
    /// Renders the saved graph on a built-in UV preview shape without editing the project.
    pub fn material_preview_png(&self, options: &MaterialPreview) -> Result<Vec<u8>, String> {
        let size = surface_size(options.size)?;
        if !(64..=1024).contains(&options.width) || !(64..=1024).contains(&options.height) {
            return Err("material preview dimensions must be between 64 and 1024".into());
        }
        let graph = self.material_graph()?;
        if graph.outputs.is_empty() {
            return Err("assign a material output before previewing the surface".into());
        }
        let outputs = if graph.outputs.contains_key(&MaterialOutput::Normal) {
            MAPS_TO_APPLY.as_slice()
        } else {
            MAPS_FOR_PREVIEW.as_slice()
        };
        let baked = graph.bake(size, outputs)?;
        let mut preview = preview_mesh(options.mesh)?;
        set_surface(&mut preview, &baked, size, "preview", 1001, true)?;
        preview.render_mesh_png(&SculptRenderOptions {
            width: options.width,
            height: options.height,
            view: "material".into(),
            projection: "ortho".into(),
            yaw: options.yaw,
            pitch: options.pitch,
            zoom: 1.45,
            background: "#252c35".into(),
            ..Default::default()
        })
    }

    pub(crate) fn apply_material_graph(&mut self, options: MaterialApply) -> Result<(), String> {
        let size = surface_size(options.size)?;
        let sculpt = self
            .sculpt
            .as_ref()
            .ok_or("place a UV-mapped Sculpt mesh before applying a material")?;
        sculpt.require_slot(&options.material, options.tile)?;
        let has_texture = sculpt
            .textures
            .iter()
            .any(|slot| slot.material == options.material && slot.tile == options.tile);
        let has_normal = sculpt.mesh_maps.iter().any(|slot| {
            slot.material == options.material
                && slot.tile == options.tile
                && slot.map == SculptMeshMap::Normal
        });
        if (has_texture || has_normal) && !options.replace {
            return Err(
                "material slot already has a texture or normal map; set replace explicitly".into(),
            );
        }
        let graph = self
            .material_graph
            .clone()
            .ok_or("this project has no material graph")?;
        if !graph.outputs.contains_key(&MaterialOutput::BaseColor) {
            return Err("assign a base-color output before applying the graph to a mesh".into());
        }
        let baked = graph.bake(size, &MAPS_TO_APPLY)?;
        // Explicit replacement owns only this slot. Remove its old assets before
        // accounting for the new ones. ProjectFile commits the edit as one revision.
        if has_texture {
            self.remove_texture(&options.material, options.tile)?;
        }
        if has_normal {
            self.remove_mesh_map(&options.material, options.tile, SculptMeshMap::Normal)?;
        }
        set_surface(self, &baked, size, &options.material, options.tile, false)
    }
}

fn surface_size(size: u32) -> Result<Size, String> {
    if !(32..=512).contains(&size) {
        return Err("material preview and application map size must be between 32 and 512".into());
    }
    Size::new(size, size)
}

fn set_surface(
    document: &mut Document,
    baked: &Baked<'_>,
    size: Size,
    material: &str,
    tile: u32,
    height_to_normal: bool,
) -> Result<(), String> {
    let base = color(baked.output(MaterialOutput::BaseColor), size)?;
    let roughness = scalar(baked.output(MaterialOutput::Roughness), size, 0.5)?;
    let metallic = scalar(baked.output(MaterialOutput::Metallic), size, 0.0)?;
    let normal = if let Some(map) = baked.output(MaterialOutput::Normal) {
        Some(evaluate::png(map, size, 16)?)
    } else if height_to_normal && let Some(height) = baked.output(MaterialOutput::Height) {
        let normals = Raster {
            kind: Signal::Normal,
            values: evaluate::normals(size, &height.values, 0.12),
            sbs_normal: false,
        };
        Some(evaluate::png(&normals, size, 16)?)
    } else {
        None
    };
    document.apply_texture(TexturePlacement::from_pbr(
        base,
        [roughness, metallic],
        material.into(),
        tile,
    ))?;
    if let Some(normal) = normal {
        document.apply_mesh_map(MeshMapPlacement::new(
            &normal,
            material,
            tile,
            SculptMeshMap::Normal,
        )?)?;
    }
    Ok(())
}

fn color(map: Option<&Raster>, size: Size) -> Result<Image, String> {
    let rgba = if let Some(map) = map {
        map.values
            .chunks_exact(3)
            .flat_map(|pixel| {
                let channel = |index: usize| {
                    (evaluate::stored_value(Signal::Color, pixel[index]) * 255.0).round() as u8
                };
                [channel(0), channel(1), channel(2), 255]
            })
            .collect()
    } else {
        [140, 145, 154, 255].repeat(size.pixels())
    };
    encode_image(size.width, size.height, rgba)
}

fn scalar(map: Option<&Raster>, size: Size, default: f32) -> Result<Image, String> {
    let sample = |value: f32| {
        let [hi, lo] = evaluate::sample16(value).to_be_bytes();
        [hi, lo, 255, 255]
    };
    let rgba = if let Some(map) = map {
        map.values.iter().copied().flat_map(sample).collect()
    } else {
        sample(default).repeat(size.pixels())
    };
    encode_image(size.width, size.height, rgba)
}

fn preview_mesh(mesh: PreviewMesh) -> Result<Document, String> {
    static SPHERE: OnceLock<Result<Document, String>> = OnceLock::new();
    static PLANE: OnceLock<Result<Document, String>> = OnceLock::new();
    match mesh {
        PreviewMesh::Sphere => SPHERE.get_or_init(||Document::from_obj(sphere().as_bytes())),
        PreviewMesh::Plane => PLANE.get_or_init(||Document::from_obj(b"v -1 0 -1\nv 1 0 -1\nv 1 0 1\nv -1 0 1\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 1 0\nusemtl preview\nf 4/4/1 3/3/1 2/2/1\nf 4/4/1 2/2/1 1/1/1\n")),
    }.clone()
}

fn sphere() -> String {
    const U: usize = 56;
    const V: usize = 28;
    let mut text = String::new();
    for j in 0..=V {
        let v = j as f64 / V as f64;
        let lat = (v - 0.5) * (std::f64::consts::PI - 0.0002);
        for i in 0..=U {
            let u = i as f64 / U as f64;
            let angle = u * std::f64::consts::TAU;
            let [x, y, z] = [lat.cos() * angle.sin(), lat.sin(), lat.cos() * angle.cos()];
            let _ = writeln!(
                text,
                "v {x:.10} {y:.10} {z:.10}\nvt {u:.10} {v:.10}\nvn {x:.10} {y:.10} {z:.10}"
            );
        }
    }
    text.push_str("usemtl preview\n");
    for j in 0..V {
        for i in 0..U {
            let a = j * (U + 1) + i + 1;
            let b = a + 1;
            let c = a + U + 1;
            let d = c + 1;
            let _ = writeln!(
                text,
                "f {a}/{a}/{a} {b}/{b}/{b} {d}/{d}/{d}\nf {a}/{a}/{a} {d}/{d}/{d} {c}/{c}/{c}"
            );
        }
    }
    text
}
