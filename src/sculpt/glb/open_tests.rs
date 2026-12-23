//! Opens neutral models with the parts that exporters really write.
use serde_json::{Value, json};

use super::{import::linear_to_srgb, model::object_id, srgb_to_linear};
use crate::{
    Document, ProjectEdit, ProjectFile, SculptRenderOptions, TextureWrap,
    raster::decode_texture_png,
    sculpt::{MaterialSurface, TexturePlacement},
};

const SOURCE: &[u8] =
    b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nusemtl Shell\nf 1/1 2/2 3/3\n";

fn rewrite(source: &[u8], mut change: impl FnMut(&mut Value, &mut Vec<u8>)) -> Vec<u8> {
    let json_len = u32::from_le_bytes(source[12..16].try_into().unwrap()) as usize;
    let mut root: Value = serde_json::from_slice(&source[20..20 + json_len]).unwrap();
    let mut bin = source[28 + json_len..].to_vec();
    change(&mut root, &mut bin);
    encode(&root, &bin)
}

pub(super) fn encode(root: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json = serde_json::to_vec(root).unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let size = (28 + json.len() + bin.len()) as u32;
    let mut out = b"glTF".to_vec();
    for number in [2, size, json.len() as u32] {
        out.extend(number.to_le_bytes());
    }
    out.extend(b"JSON");
    out.extend(json);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend_from_slice(bin);
    out
}

#[test]
fn shared_and_unindexed_vertices_are_canonical_and_colors_survive_reload() {
    let source = Document::from_obj(SOURCE).unwrap().export_glb().unwrap();
    let imported = rewrite(&source, |root, _| {
        let prims = root["meshes"][0]["primitives"].as_array_mut().unwrap();
        let mut unindexed = prims[0].clone();
        unindexed.as_object_mut().unwrap().remove("indices");
        prims.push(unindexed);
        root["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"] = json!([0.2, 0.4, 0.6, 1]);
    });
    let doc = Document::from_glb(&imported).unwrap();
    assert_eq!(
        doc.mesh_json().unwrap()["positions"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(
        doc.mesh_json().unwrap()["triangles"],
        json!([[0, 1, 2], [0, 1, 2]])
    );
    assert_eq!(
        doc.inspect()["sculpt"]["material_colors"],
        json!([[0.2, 0.4, 0.6]])
    );
    let reopened: Document = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(reopened.inspect(), doc.inspect());

    let directory = std::env::temp_dir();
    let path = directory.join(format!("liris-test-glb-{}.json", std::process::id()));
    let file = ProjectFile::new(&path);
    file.create(Document::new(20, 20).unwrap()).unwrap();
    let result = file
        .update(Some(0), ProjectEdit::place_glb(&imported, None).unwrap())
        .unwrap();
    assert_eq!(
        result.document.mesh_json().unwrap(),
        doc.mesh_json().unwrap()
    );
    let undone = file.update(Some(1), ProjectEdit::Undo).unwrap();
    assert!(undone.document.mesh_json().is_err());
    assert!(
        file.update(Some(2), ProjectEdit::Redo)
            .unwrap()
            .document
            .mesh_json()
            .is_ok()
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn reads_strided_positions_normalized_uv_and_drops_unused_vertices() {
    let native = Document::from_obj(SOURCE).unwrap();
    let asset = native.export_glb().unwrap();
    let strided = rewrite(&asset, |root, bin| {
        for (index, size, stride, kind) in [(0, 12, 16, 5126), (1, 12, 12, 5126), (2, 8, 4, 5123)] {
            let view_index = root["accessors"][index]["bufferView"].as_u64().unwrap() as usize;
            let old = root["bufferViews"][view_index]["byteOffset"]
                .as_u64()
                .unwrap() as usize;
            let offset = bin.len();
            for vertex in [0, 1, 2, 0] {
                let start = old + size * vertex;
                if kind == 5123 {
                    for axis in [0, 4] {
                        let value = f32::from_le_bytes(
                            bin[start + axis..start + axis + 4].try_into().unwrap(),
                        );
                        bin.extend_from_slice(&((value * 65_535.0).round() as u16).to_le_bytes());
                    }
                } else {
                    bin.extend_from_within(start..start + size);
                    bin.resize(bin.len() + stride - size, 0);
                }
            }
            root["accessors"][index]["count"] = json!(4);
            root["bufferViews"][view_index]["byteOffset"] = json!(offset);
            root["bufferViews"][view_index]["byteLength"] = json!(stride * 4);
            root["bufferViews"][view_index]["byteStride"] = json!(stride);
            if kind == 5123 {
                root["accessors"][index]["componentType"] = json!(kind);
                root["accessors"][index]["normalized"] = json!(true);
            }
        }
        root["buffers"][0]["byteLength"] = json!(bin.len());
    });
    let imported = Document::from_glb(&strided).unwrap();
    assert_eq!(imported.mesh_json().unwrap(), native.mesh_json().unwrap());
    assert!(serde_json::from_value::<Document>(serde_json::to_value(&imported).unwrap()).is_ok());
}

#[test]
fn imports_embedded_png_and_bakes_base_color_factor() {
    let mut doc = Document::from_obj(SOURCE).unwrap();
    let png = crate::png_render::encode_png(1, 1, vec![220, 140, 100, 255]).unwrap();
    doc.apply_texture(TexturePlacement::new(&png, "Shell", 1001).unwrap())
        .unwrap();
    let asset = doc.export_glb().unwrap();
    let asset = rewrite(&asset, |root, _| {
        root["materials"][0]["pbrMetallicRoughness"]["baseColorFactor"] = json!([0.5, 1, 1, 1])
    });
    let imported = Document::from_glb(&asset).unwrap();
    let texture = imported.texture_png("Shell", 1001).unwrap();
    let channels = decode_texture_png(texture).unwrap();
    assert_eq!(&channels[1..], &[140, 100, 255]);
    let expected = (linear_to_srgb(srgb_to_linear(220.0 / 255.0) * 0.5) * 255.0).round() as u8;
    assert_eq!(channels[0], expected);
    assert_eq!(
        imported.mesh_json().unwrap()["uvs"],
        doc.mesh_json().unwrap()["uvs"]
    );
}

fn material_maps() -> Vec<u8> {
    let source = std::str::from_utf8(SOURCE)
        .unwrap()
        .replace("vt 1 0", "vt 2 0");
    let mut doc = Document::from_obj(source.as_bytes()).unwrap();
    doc.edit(&[
        json!({"op":"create_texture","material":"Shell","tile":1001,"width":2,"height":1,"background":"#804020"}),
        json!({"op":"create_texture","material":"Shell","tile":1002,"width":1,"height":1,"background":"#204060"}),
        json!({"op":"fill_texture_channel","material":"Shell","tile":1001,"layer":"base","channel":"roughness","value":0.2}),
        json!({"op":"fill_texture_channel","material":"Shell","tile":1001,"layer":"base","channel":"metallic","value":0.8}),
    ]).unwrap();
    doc.export_glb().unwrap()
}

fn samples(doc: &Document, channel: &str) -> Vec<u16> {
    let png = doc
        .texture_channel_png("Shell", 1001, channel, Some("base"))
        .unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(png))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    reader.next_frame(&mut pixels).unwrap();
    pixels
        .chunks_exact(2)
        .map(|sample| u16::from_be_bytes([sample[0], sample[1]]))
        .collect()
}

#[test]
fn packed_maps_share_atlas_and_apply_factors_before_editable_storage() {
    let asset = material_maps();
    let asset = rewrite(&asset, |root, _| {
        let pbr = &mut root["materials"][0]["pbrMetallicRoughness"];
        pbr["roughnessFactor"] = json!(0.5);
        pbr["metallicFactor"] = json!(0.25);
    });
    let doc = Document::from_glb(&asset).unwrap();
    assert_eq!(samples(&doc, "roughness"), [6554, 6554, 16448, 16448]);
    assert_eq!(samples(&doc, "metallic"), [13107, 13107, 0, 0]);
    let path = std::env::temp_dir().join(format!("liris-test-glb-pbr-{}.json", std::process::id()));
    let file = ProjectFile::new(&path);
    file.create(Document::new(20, 20).unwrap()).unwrap();
    let placed = file
        .update(Some(0), ProjectEdit::place_glb(&asset, None).unwrap())
        .unwrap();
    assert_eq!(
        samples(&placed.document, "metallic"),
        samples(&doc, "metallic")
    );
    assert!(
        file.update(Some(1), ProjectEdit::Undo)
            .unwrap()
            .document
            .mesh_json()
            .is_err()
    );
    let redone = file.update(Some(2), ProjectEdit::Redo).unwrap();
    assert_eq!(
        samples(&redone.document, "roughness"),
        samples(&doc, "roughness")
    );
    std::fs::remove_file(path).unwrap();
}

#[test]
fn standalone_map_and_invalid_packed_metadata() {
    let asset = material_maps();
    let standalone = rewrite(&asset, |root, _| {
        let pbr = root["materials"][0]["pbrMetallicRoughness"]
            .as_object_mut()
            .unwrap();
        pbr.remove("baseColorTexture");
        pbr.insert("baseColorFactor".into(), json!([0.25, 0.0, 1.0, 1.0]));
    });
    let doc = Document::from_glb(&standalone).unwrap();
    assert_eq!(
        decode_texture_png(doc.texture_png("Shell", 1001).unwrap()).unwrap(),
        [137, 0, 255, 255].repeat(4)
    );
    let missing = rewrite(&asset, |root, _| {
        root["materials"][0]["pbrMetallicRoughness"]["metallicRoughnessTexture"] =
            json!({"index":7});
    });
    let error = Document::from_glb(&missing).unwrap_err();
    assert!(
        error.contains(r#"materials[0] "Shell", metallic-roughness"#),
        "{error}"
    );

    let smaller = rewrite(&asset, |root, bin| {
        let png = crate::png_render::encode_png(1, 1, [255, 51, 0, 255].to_vec()).unwrap();
        let view = root["images"][1]["bufferView"].as_u64().unwrap() as usize;
        root["bufferViews"][view] = append(bin, &png);
        root["buffers"][0]["byteLength"] = json!(bin.len());
    });
    let doc = Document::from_glb(&smaller).unwrap();
    assert_eq!(samples(&doc, "roughness"), [13107; 4]);
}

#[test]
fn names_the_part_of_a_file_that_cannot_be_opened() {
    let source = Document::from_obj(SOURCE).unwrap().export_glb().unwrap();
    let error = |change: &dyn Fn(&mut Value, &mut Vec<u8>)| {
        Document::from_glb(&rewrite(&source, change)).unwrap_err()
    };
    for (expected, message) in [
        (
            "meshes[0], primitive 0, POSITION: accessors[0]",
            error(&|root, _| root["accessors"][0]["byteOffset"] = json!(usize::MAX)),
        ),
        (
            "indices: vertex 65535 does not exist",
            error(&|root, bin| {
                let index = &root["meshes"][0]["primitives"][0]["indices"];
                let index = index.as_u64().unwrap() as usize;
                let view = root["accessors"][index]["bufferView"].as_u64().unwrap() as usize;
                let start = root["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
                bin[start..start + 2].copy_from_slice(&u16::MAX.to_le_bytes());
            }),
        ),
        (
            "Export the model again without mesh compression",
            error(&|root, _| {
                root["extensionsRequired"] = json!(["KHR_draco_mesh_compression"]);
            }),
        ),
        (
            "all data embedded",
            error(&|root, _| root["buffers"][0]["uri"] = json!("part.bin")),
        ),
        (
            r#"materials[0] "Shell", base color"#,
            error(&|root, _| {
                root["images"] = json!([{"uri":"file:///asset.png"}]);
                root["textures"] = json!([{"source":0}]);
                root["materials"][0]["pbrMetallicRoughness"] =
                    json!({"baseColorTexture":{"index":0}});
            }),
        ),
        (
            "it has no JOINTS_0. Bind the mesh to the armature",
            error(&|root, _| {
                root["nodes"] = json!([{"mesh":0,"skin":0,"name":"Coat"}]);
                root["skins"] = json!([{"name":"Rig","joints":[0]}]);
            }),
        ),
        (
            "GLB nodes[0]",
            error(&|root, _| root["nodes"] = json!([{"mesh":"first"}])),
        ),
        (
            "is its own ancestor",
            error(&|root, _| root["nodes"] = json!([{"children":[0]}])),
        ),
    ] {
        assert!(
            message.contains(expected),
            "{expected:?} is not in {message:?}"
        );
    }
}

/// Adds data to the binary chunk and returns its buffer view.
fn append(bin: &mut Vec<u8>, data: &[u8]) -> Value {
    bin.resize(bin.len().next_multiple_of(4), 0);
    let offset = bin.len();
    bin.extend_from_slice(data);
    bin.resize(bin.len().next_multiple_of(4), 0);
    json!({"buffer":0,"byteOffset":offset,"byteLength":data.len()})
}

/// A flat square of 2 × 2 m that faces +Z, with one part for each material.
fn squares(materials: Value, texture: Option<&[u8]>, uvs: [[f32; 2]; 4]) -> Vec<u8> {
    let mut bin = Vec::new();
    let bytes = |values: &[f32]| {
        values
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let corners = [
        -1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 1.0, 1.0, 0.0, -1.0, 1.0, 0.0,
    ];
    let mut views = vec![
        append(&mut bin, &bytes(&corners)),
        append(&mut bin, &bytes(&uvs.concat())),
        append(&mut bin, &[0, 1, 2, 0, 2, 3]),
    ];
    let mut root = json!({
        "asset":{"version":"2.0","generator":"Test writer"},
        "accessors":[
            {"bufferView":0,"componentType":5126,"count":4,"type":"VEC3"},
            {"bufferView":1,"componentType":5126,"count":4,"type":"VEC2"},
            {"bufferView":2,"componentType":5121,"count":6,"type":"SCALAR"}
        ],
        "scenes":[{"nodes":[0]}],
        "nodes":[{"name":"Sign","mesh":0}],
        "materials":materials
    });
    root["meshes"] = json!([{"primitives":(0..materials.as_array().unwrap().len())
        .map(|index| json!({"attributes":{"POSITION":0,"TEXCOORD_0":1},"indices":2,"material":index}))
        .collect::<Vec<_>>()}]);
    if let Some(texture) = texture {
        views.push(append(&mut bin, texture));
        root["images"] = json!([{"bufferView":3,"mimeType":"image/png"}]);
        root["textures"] = json!([{"source":0}]);
    }
    root["bufferViews"] = json!(views);
    root["buffers"] = json!([{"byteLength":bin.len()}]);
    encode(&root, &bin)
}

const UNIT: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];

fn front(doc: &Document, view: &str, yaw: f64) -> Vec<u8> {
    let png = doc
        .render_mesh_png(&SculptRenderOptions {
            width: 40,
            height: 40,
            yaw,
            pitch: 0.0,
            view: view.into(),
            ..Default::default()
        })
        .unwrap();
    decode_texture_png(&png).unwrap()
}

fn pixel(image: &[u8], x: usize, y: usize) -> [u8; 4] {
    image[(y * 40 + x) * 4..][..4].try_into().unwrap()
}

#[test]
fn opens_optional_content_and_reports_what_it_leaves_out() {
    let mut glb = squares(
        json!([{
            "name":"Enamel",
            "extensions":{"KHR_materials_specular":{"specularFactor":0.2}},
            "extras":{"any":{"shape":[1,2,3]}},
            "emissiveFactor":[0.5,0,0],
            "pbrMetallicRoughness":{"baseColorFactor":[0.2,0.4,0.6,1],"metallicFactor":0,"roughnessFactor":0.3}
        }]),
        None,
        UNIT,
    );
    glb = rewrite(&glb, |root, _| {
        root["extensionsUsed"] = json!(["KHR_materials_specular", "VENDOR_note"]);
        root["extensions"] = json!({"VENDOR_note":{}});
        root["cameras"] = json!([{"name":"Eye","type":"perspective","perspective":{}}]);
        root["nodes"] = json!([
            {"name":"Holder","translation":[5,0,0],"children":[1,2],"extensions":{"VENDOR_note":{}}},
            {"name":"Front sign","mesh":0,"scale":[2,1,1],"children":[3]},
            {"name":"Eye","camera":0},
            {"name":"Small  sign!","mesh":0,"translation":[1,0,0]},
            {"name":"Not in the scene","mesh":0}
        ]);
        root["animations"] = json!([{"name":"Turn","channels":[],"samplers":[]}]);
        let attributes = &mut root["meshes"][0]["primitives"][0]["attributes"];
        attributes["_WEAR"] = json!(0);
        attributes["COLOR_0"] = json!(0);
        let mut lines = root["meshes"][0]["primitives"][0].clone();
        lines["mode"] = json!(1);
        root["meshes"][0]["primitives"]
            .as_array_mut()
            .unwrap()
            .push(lines);
    });
    let (doc, report) = Document::from_glb_with_report(&glb, None).unwrap();
    let scene = doc.inspect_sculpt_scene().unwrap();
    assert_eq!(scene.objects.len(), 2);
    assert_eq!(scene.objects[0].id, "front-sign");
    assert_eq!(scene.objects[1].id, "small-sign");
    assert_eq!(scene.objects[1].parent, Some("front-sign"));
    assert_eq!(scene.objects[1].world.position([0.0; 3]), [7.0, 0.0, 0.0]);
    let report = serde_json::to_value(report).unwrap();
    assert_eq!(report["generator"], "Test writer");
    assert_eq!(report["object_count"], 2);
    assert_eq!(report["triangles"], 4);
    assert_eq!(report["bounds"]["max"], json!([9.0, 1.0, 0.0]));
    assert_eq!(
        report["clips"],
        json!([{"name":"Turn","seconds":0.0,"channels":0,"objects":[]}])
    );
    let features: Vec<_> = report["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["feature"].as_str().unwrap())
        .collect();
    assert_eq!(
        features,
        [
            "KHR_materials_specular",
            "VENDOR_note",
            "cameras",
            "emission",
            "motion of objects",
            "points and lines",
            "vertex attribute _WEAR",
            "vertex colors"
        ]
    );
    assert_eq!(
        report["skipped"][0]["at"],
        json!([r#"materials[0] "Enamel""#])
    );
    let surface = doc.sculpt.as_ref().unwrap().surface("Enamel");
    assert_eq!(
        (surface.roughness, surface.metallic),
        (Some(0.3), Some(0.0))
    );
    let mesh = doc.mesh_json().unwrap();
    assert_eq!(mesh["normals"][0], json!([0.0, 0.0, 1.0]));
    let saved = serde_json::to_value(&doc).unwrap();
    assert_eq!(
        serde_json::from_value::<Document>(saved).unwrap().inspect(),
        doc.inspect()
    );
}

#[test]
fn cutouts_and_single_sided_faces_are_open_in_every_renderer() {
    // The left half of the picture is a hole.
    let png = crate::png_render::encode_png(2, 1, vec![255, 0, 0, 0, 0, 255, 0, 255]).unwrap();
    let glb = squares(
        json!([{"name":"Leaf","alphaMode":"MASK","alphaCutoff":0.6,
            "pbrMetallicRoughness":{"baseColorTexture":{"index":0},"metallicFactor":0}}]),
        Some(&png),
        UNIT,
    );
    let mut doc = Document::from_glb(&glb).unwrap();
    for view in ["color", "roughness"] {
        let image = front(&doc, view, 0.0);
        assert_eq!(pixel(&image, 13, 20)[3], 0, "{view}");
        assert_eq!(pixel(&image, 27, 20)[3], 255, "{view}");
    }
    let color = front(&doc, "color", 0.0);
    assert_eq!(pixel(&color, 27, 20), [0, 255, 0, 255]);
    assert!(
        color.chunks_exact(4).all(|pixel| pixel[0] == 0),
        "no color from the hole"
    );
    assert!(front(&doc, "color", 180.0).iter().all(|&value| value == 0));

    let path = |doc: &Document, yaw| {
        let options = crate::sculpt::render::SculptPathOptions {
            camera: SculptRenderOptions {
                width: 40,
                height: 40,
                yaw,
                pitch: 0.0,
                view: "material".into(),
                ..Default::default()
            },
            samples: 1,
            ..Default::default()
        };
        let (png, _) = doc
            .render_sculpt_path(&options, |_, _| {}, || false)
            .unwrap();
        decode_texture_png(&png).unwrap()
    };
    let image = path(&doc, 0.0);
    assert_eq!(
        (pixel(&image, 13, 20)[3], pixel(&image, 27, 20)[3]),
        (0, 255)
    );
    assert!(path(&doc, 180.0).iter().all(|&value| value == 0));

    // A card of two sheets back to back is solid from both sides.
    let card = rewrite(
        &squares(json!([{"name":"Card"}]), None, UNIT),
        |root, bin| {
            let indices = append(bin, &[0, 1, 2, 0, 2, 3, 0, 2, 1, 0, 3, 2]);
            root["bufferViews"][2] = indices;
            root["accessors"][2]["count"] = json!(12);
            root["buffers"][0]["byteLength"] = json!(bin.len());
        },
    );
    let card = Document::from_glb(&card).unwrap();
    for yaw in [0.0, 180.0] {
        assert_eq!(pixel(&path(&card, yaw), 20, 20)[3], 255, "{yaw}");
        assert_eq!(pixel(&front(&card, "color", yaw), 20, 20)[3], 255, "{yaw}");
    }

    let again = Document::from_glb(&doc.export_glb().unwrap()).unwrap();
    assert_eq!(
        again.sculpt.as_ref().unwrap().surfaces,
        doc.sculpt.as_ref().unwrap().surfaces
    );
    assert_eq!(front(&again, "color", 0.0), color);

    // A mirrored object still shows its front.
    doc.edit(&[json!({"op":"sculpt_scene","edit":{"operations":[
        {"action":"transform","id":"sign","local":[[-1,0,0,0],[0,1,0,0],[0,0,1,0]]}
    ]}})])
    .unwrap();
    let mirrored = front(&doc, "color", 0.0);
    assert_eq!(
        (pixel(&mirrored, 13, 20)[3], pixel(&mirrored, 27, 20)[3]),
        (255, 0)
    );
}

#[test]
fn repeated_palette_and_transformed_textures_keep_their_place() {
    let png = crate::png_render::encode_png(2, 1, vec![200, 0, 0, 255, 0, 0, 200, 255]).unwrap();
    let material = json!([{"name":"Tiles","doubleSided":true,
        "pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}]);
    // Two repeats across the square, far from the first tile.
    let wide = [[30.0, 1.0], [32.0, 1.0], [32.0, 0.0], [30.0, 0.0]];
    let doc = Document::from_glb(&squares(material.clone(), Some(&png), wide)).unwrap();
    let image = front(&doc, "color", 0.0);
    let dominant = |x| {
        if pixel(&image, x, 20)[0] > 100 {
            'r'
        } else {
            'b'
        }
    };
    assert_eq!([10, 17, 22, 29].map(dominant), ['r', 'b', 'r', 'b']);
    assert_eq!(
        doc.sculpt.as_ref().unwrap().surface("Tiles"),
        MaterialSurface {
            roughness: Some(1.0),
            metallic: Some(1.0),
            wrap: Some([TextureWrap::Repeat; 2]),
            ..Default::default()
        }
    );
    let again = Document::from_glb(&doc.export_glb().unwrap()).unwrap();
    assert_eq!(front(&again, "color", 0.0), image);

    // Every corner reads one point of the picture, moved there by the extension.
    let glb = rewrite(
        &squares(material, Some(&png), [[0.25, 0.5]; 4]),
        |root, _| {
            root["extensionsRequired"] = json!(["KHR_texture_transform"]);
            root["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["extensions"] =
                json!({"KHR_texture_transform":{"offset":[0.5,0]}});
        },
    );
    let (doc, report) = Document::from_glb_with_report(&glb, None).unwrap();
    assert!(report.skipped.is_empty());
    assert_eq!(pixel(&front(&doc, "color", 0.0), 20, 20), [0, 0, 200, 255]);
}

#[test]
fn a_second_model_joins_the_scene_with_its_own_ids() {
    let glb = squares(json!([{"name":"Paint"}]), None, UNIT);
    let mut doc = Document::from_glb(&glb).unwrap();
    doc.apply_glb(super::GlbPlacement::new(&glb, None).unwrap())
        .unwrap();
    let ids: Vec<_> = doc
        .inspect_sculpt_scene()
        .unwrap()
        .objects
        .iter()
        .map(|object| object.id.to_owned())
        .collect();
    assert_eq!(ids, ["sign", "sign-2"]);
    assert_eq!(doc.active_sculpt_object(), Some("sign"));

    let mut used = Default::default();
    for (name, expected) in [
        ("7 Doors", "object-7-doors"),
        ("  ", "object"),
        ("Ünder.Part", "nder-part"),
    ] {
        assert_eq!(object_id(name, &mut used), expected);
    }
}
