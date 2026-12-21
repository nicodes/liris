use std::io::Cursor;

use super::*;

fn operation(edit: Value) -> Value {
    json!({"op":"edit_material","edit":edit})
}

fn slate() -> Document {
    let mut doc = Document::new(120, 120).unwrap();
    doc.edit(&[operation(
        json!({"action":"new","preset":"slate","name":"Slate","seed":42}),
    )])
    .unwrap();
    doc
}

fn decode(bytes: &[u8]) -> (png::OutputInfo, Vec<u8>) {
    let mut decoder = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut data = vec![0; decoder.output_buffer_size().unwrap()];
    let format = decoder.next_frame(&mut data).unwrap();
    data.truncate(format.buffer_size());
    (format, data)
}

#[test]
fn graph_positions_stay_distinct_and_editable_at_maximum_width_and_depth() {
    let mut doc = Document::new(120, 120).unwrap();
    doc.edit(&[operation(json!({"action":"new","name":"Full graph"}))])
        .unwrap();
    for i in 0..MAX_NODES {
        let id = format!("source-{i}");
        let chained = i > 0 && i <= MAX_DEPTH;
        let spec = if chained {
            json!({"kind":"invert"})
        } else {
            json!({"kind":"value","value":0.4})
        };
        let mut edits = vec![operation(
            json!({"action":"add_node","id":id,"label":"Signal","spec":spec}),
        )];
        if chained {
            edits.push(operation(json!({"action":"connect","node":id,"port":"source","source":format!("source-{}",i-1)})));
        }
        doc.edit(&edits).unwrap();
    }
    let check = |doc: &Document| {
        let graph = doc.material_graph().unwrap();
        for (i, node) in graph.nodes.iter().enumerate() {
            assert!(node.at.iter().all(|n| (-4096..=4096).contains(n)));
            for prior in &graph.nodes[..i] {
                assert!(
                    node.at[0].abs_diff(prior.at[0]) >= 192
                        || node.at[1].abs_diff(prior.at[1]) >= 172
                );
            }
        }
    };
    check(&doc);
    let edits = [operation(json!({"action":"arrange"}))];
    doc.edit(&edits).unwrap();
    check(&doc);
    let graph = doc.material_graph().unwrap();
    assert!(
        graph.nodes[..=MAX_DEPTH]
            .windows(2)
            .all(|pair| pair[0].at[0] < pair[1].at[0])
    );
    let first = doc.material_graph_state().unwrap();
    doc.edit(&edits).unwrap();
    assert_eq!(doc.material_graph_state().unwrap(), first);
}

#[test]
fn seed_changes_propagate_without_changing_independent_maps_and_reopen_exactly() {
    let mut doc = slate();
    let read = |document: &Document, output| document.material_map_png(output, 96, 64, 16).unwrap();
    let earlier = [
        read(&doc, MaterialOutput::Height),
        read(&doc, MaterialOutput::Metallic),
    ];
    assert_eq!(read(&doc, MaterialOutput::Height), earlier[0]);
    doc.edit(&[operation(json!({"action":"set_graph","seed":27}))])
        .unwrap();
    assert_eq!(read(&doc, MaterialOutput::Metallic), earlier[1]);
    let later = read(&doc, MaterialOutput::Height);
    assert_ne!(later, earlier[0]);
    let (format, pixels) = decode(&later);
    assert_eq!(
        (
            format.width,
            format.height,
            format.bit_depth,
            format.color_type
        ),
        (96, 64, png::BitDepth::Sixteen, png::ColorType::Grayscale)
    );
    assert!(pixels.chunks_exact(2).any(|pixel| pixel != &pixels[..2]));
    let normalized = serde_json::to_vec(&doc).unwrap();
    let reopened: Document = serde_json::from_slice(&normalized).unwrap();
    assert_eq!(
        reopened.material_graph_state().unwrap(),
        doc.material_graph_state().unwrap()
    );
    assert_eq!(read(&reopened, MaterialOutput::Height), later);
}

#[test]
fn composed_gray_color_and_normal_maps_preserve_png_signal_encoding() {
    let mut doc = Document::new(120, 120).unwrap();
    doc.edit(&[
        operation(json!({"action":"new","name":"Swatch"})),
        operation(json!({"action":"add_node","id":"a","label":"Constant","at":[0,0],"spec":{"kind":"value","value":0.25}})),
        operation(json!({"action":"add_node","id":"b","label":"Invert","at":[220,0],"spec":{"kind":"invert"}})),
        operation(json!({"action":"add_node","id":"n","label":"Normal","at":[440,0],"spec":{"kind":"normal","strength":1}})),
        operation(json!({"action":"add_node","id":"c","label":"Color","at":[0,150],"spec":{"kind":"color","color":"#386e74"}})),
        operation(json!({"action":"connect","node":"b","port":"source","source":"a"})),
        operation(json!({"action":"connect","node":"n","port":"source","source":"b"})),
        operation(json!({"action":"assign","output":"roughness","source":"b"})),
        operation(json!({"action":"assign","output":"normal","source":"n"})),
        operation(json!({"action":"assign","output":"base-color","source":"c"})),
    ]).unwrap();
    let map = |output, depth| decode(&doc.material_map_png(output, 3, 2, depth).unwrap());
    let (format, pixels) = map(MaterialOutput::Roughness, 16);
    assert_eq!(format.color_type, png::ColorType::Grayscale);
    assert_eq!(pixels, [191, 255].repeat(6));
    assert_eq!(
        map(MaterialOutput::Normal, 16).1,
        [128, 0, 128, 0, 255, 255].repeat(6)
    );
    assert_eq!(
        map(MaterialOutput::BaseColor, 8).1,
        [56, 110, 116].repeat(6)
    );
    assert!(
        doc.material_map_png(MaterialOutput::Height, 16, 16, 8)
            .is_err()
    );
}

#[test]
fn cycles_wrong_signals_unconnected_branches_and_work_are_bounded() {
    let mut doc = slate();
    let baseline = doc.material_graph_state().unwrap();
    for edit in [
        json!({"action":"connect","node":"relief","port":"source","source":"relief"}),
        json!({"action":"connect","node":"normal","port":"source","source":"color"}),
        json!({"action":"assign","output":"roughness","source":"normal"}),
        json!({"action":"set_node","id":"grain","spec":{"kind":"noise","scale":8,"octaves":7,"persistence":0.5,"salt":0}}),
    ] {
        assert!(doc.edit(&[operation(edit)]).is_err());
        assert_eq!(doc.material_graph_state().unwrap(), baseline);
    }
    doc.edit(&[
        operation(json!({"action":"add_node","id":"expensive","label":"Another noise","at":[0,200],"spec":{"kind":"noise","scale":14,"octaves":6,"persistence":0.5,"salt":22}})),
        operation(json!({"action":"add_node","id":"combined","label":"Multiply","at":[220,200],"spec":{"kind":"multiply"}})),
        operation(json!({"action":"connect","node":"combined","port":"a","source":"grain"})),
    ]).unwrap();
    assert!(
        doc.material_node_png("combined", 64, 64, 8)
            .unwrap_err()
            .contains("connect")
    );
    assert!(
        doc.material_map_png(MaterialOutput::Roughness, 64, 64, 8)
            .is_ok()
    );
    doc.edit(&[operation(
        json!({"action":"connect","node":"combined","port":"b","source":"expensive"}),
    )])
    .unwrap();
    assert!(
        doc.material_node_png("combined", 1024, 1024, 8)
            .unwrap_err()
            .contains("budget")
    );
    assert!(doc.material_node_png("combined", 256, 256, 8).is_ok());
}

#[test]
fn native_renderer_uses_the_baked_graph_and_uv_application_writes_editable_maps() {
    let mut graph = slate();
    let preview = MaterialPreview {
        width: 192,
        height: 144,
        size: 64,
        ..MaterialPreview::default()
    };
    let first = graph.material_preview_png(&preview).unwrap();
    assert_eq!(first, graph.material_preview_png(&preview).unwrap());
    graph
        .edit(&[operation(json!({"action":"set_graph","seed":777}))])
        .unwrap();
    assert_ne!(first, graph.material_preview_png(&preview).unwrap());
    let mesh = b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl plate\nf 1/1 2/2 3/3 4/4\n";
    let mut document = Document::from_obj(mesh).unwrap();
    document.material_graph = graph.material_graph.clone();
    let request = MaterialApply {
        material: "plate".into(),
        tile: 1001,
        size: 64,
        replace: false,
    };
    document.apply_material_graph(request.clone()).unwrap();
    let roughness = document
        .texture_channel_png("plate", 1001, "roughness", None)
        .unwrap();
    let expected = graph
        .material_map_png(MaterialOutput::Roughness, 64, 64, 16)
        .unwrap();
    assert_eq!(decode(&roughness).1, decode(&expected).1);
    let normal = document
        .mesh_map_png("plate", 1001, crate::SculptMeshMap::Normal)
        .unwrap();
    assert_eq!(
        decode(&normal).1,
        decode(
            &graph
                .material_map_png(MaterialOutput::Normal, 64, 64, 16)
                .unwrap()
        )
        .1
    );
    assert!(
        document
            .apply_material_graph(request)
            .unwrap_err()
            .contains("replace")
    );
}

#[test]
fn control_presets_reopen_apply_and_render_without_editing_the_current_values() {
    let mut doc = Document::new(128, 128).unwrap();
    let controls = |edit| operation(json!({"action":"controls","edit":edit}));
    doc.edit(&[
        operation(json!({"action":"new","name":"Cold ceramic"})),
        operation(json!({"action":"add_node","id":"swatch","label":"Swatch","spec":{"kind":"color","color":"#335874"}})),
        operation(json!({"action":"add_node","id":"finish","label":"Finish","spec":{"kind":"value","value":0.4}})),
        operation(json!({"action":"add_node","id":"checks","label":"Checks","spec":{"kind":"checker","cells":3,"low":0.1,"high":0.9}})),
        operation(json!({"action":"assign","output":"base-color","source":"swatch"})),
        controls(json!({"action":"expose","id":"glaze","node":"swatch","parameter":"color"})),
        controls(json!({"action":"expose","id":"count","node":"checks","parameter":"cells"})),
        controls(json!({"action":"save_preset","name":"Sea mist"})),
    ]).unwrap();
    let read = |doc: &Document| {
        doc.material_map_png(MaterialOutput::BaseColor, 32, 32, 8)
            .unwrap()
    };
    let cool = read(&doc);
    assert_eq!(&decode(&cool).1[..3], &[51, 88, 116]);
    doc.edit(&[
        controls(json!({"action":"set","id":"glaze","value":"#a64f2b"})),
        controls(json!({"action":"set","id":"count","value":8})),
        controls(json!({"action":"expose","id":"gloss","node":"finish","parameter":"value"})),
        controls(json!({"action":"set","id":"gloss","value":0.75})),
        controls(json!({"action":"save_preset","name":"Kiln ember"})),
    ])
    .unwrap();
    let warm = read(&doc);
    assert_eq!(&decode(&warm).1[..3], &[166, 79, 43]);
    assert_ne!(warm, cool);

    let bytes = serde_json::to_vec(&doc).unwrap();
    let mut reopened: Document = serde_json::from_slice(&bytes).unwrap();
    let selected = reopened.with_material_control_preset("Sea mist").unwrap();
    assert_eq!(read(&selected), cool);
    assert_eq!(read(&reopened), warm);
    assert_eq!(serde_json::to_vec(&reopened).unwrap(), bytes);
    let projected = selected.material_graph_state().unwrap();
    assert_eq!(projected["controls"][1]["value"], 3.0);
    assert_eq!(projected["controls"][2]["value"], 0.75);
    assert_eq!(
        projected["control_presets"]["Sea mist"],
        json!({"count":3.0,"glaze":"#335874"})
    );

    assert!(reopened.with_material_control_preset("Missing").is_err());
    assert!(
        reopened
            .edit(&[controls(json!({"action":"save_preset","name":"Sea mist"}))])
            .is_err()
    );
    assert_eq!(serde_json::to_vec(&reopened).unwrap(), bytes);
    reopened
        .edit(&[controls(json!({"action":"apply_preset","name":"Sea mist"}))])
        .unwrap();
    assert_eq!(read(&reopened), cool);

    reopened
        .edit(&[controls(json!({"action":"remove","id":"glaze"}))])
        .unwrap();
    let pruned = reopened.material_graph_state().unwrap();
    assert_eq!(pruned["control_presets"]["Sea mist"], json!({"count":3.0}));
    reopened
        .edit(&[
            controls(json!({"action":"remove","id":"count"})),
            controls(json!({"action":"remove_preset","name":"Kiln ember"})),
        ])
        .unwrap();
    assert!(
        reopened
            .material_graph_state()
            .unwrap()
            .get("control_presets")
            .is_none()
    );
}

#[test]
fn material_sbs_requires_acknowledging_preset_loss() {
    let mut doc = Document::new(64, 64).unwrap();
    doc.edit(&[operation(
        json!({"action":"new","preset":"sbs","name":"Pewter"}),
    )])
    .unwrap();
    let graph = doc.material_graph_state().unwrap();
    let node = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["spec"]["kind"] == "ramp")
        .unwrap();
    doc.edit(&[
        operation(json!({"action":"controls","edit":{"action":"expose","id":"rim","node":node["id"],"parameter":"low"}})),
        operation(json!({"action":"controls","edit":{"action":"save_preset","name":"Polished"}})),
    ]).unwrap();
    let report = doc.material_sbs_report().unwrap();
    assert!(report["losses"].as_array().unwrap().iter().any(|loss| {
        loss.as_str()
            .unwrap()
            .contains("saved material control presets")
    }));
    assert!(doc.material_sbs(false).is_err());
    let exported = doc.material_sbs(true).unwrap();
    let imported = sbs::MaterialSbsImport::read(&exported)
        .unwrap()
        .into_document(true)
        .unwrap();
    assert!(
        imported
            .material_graph_state()
            .unwrap()
            .get("control_presets")
            .is_none()
    );
}

#[test]
fn selected_material_layout_keeps_other_nodes_graph_and_map_bytes() {
    let mut doc = Document::new(120, 120).unwrap();
    doc.edit(&[operation(
        json!({"action":"new","preset":"sbs","name":"Glaze","seed":17}),
    )])
    .unwrap();
    doc.edit(&[
        operation(json!({"action":"set_node","id":"gradient","at":[-117,141]})),
        operation(json!({"action":"set_node","id":"color","at":[403,-64]})),
        operation(json!({"action":"set_node","id":"roughness","at":[53,27]})),
        operation(json!({"action":"set_node","id":"normal","at":[117,409]})),
    ])
    .unwrap();
    let saved = doc.material_graph_state().unwrap();
    let pixels = doc
        .material_map_png(MaterialOutput::BaseColor, 32, 24, 8)
        .unwrap();
    let edit = operation(
        json!({"action":"layout","layout":{"mode":"vdistribute","nodes":["roughness","gradient","color"]}}),
    );
    let preview = doc.preview_edit(edit.clone()).unwrap();
    assert_eq!(preview["axis"], "y");
    assert_eq!(preview["changed"], 1);
    assert_eq!(preview["nodes"][2]["after"], json!([53, 39]));
    assert_eq!(doc.material_graph_state().unwrap(), saved);
    doc.edit(&[edit]).unwrap();
    let mut altered = doc.material_graph_state().unwrap();
    assert_eq!(altered["nodes"][3], saved["nodes"][3]);
    altered["nodes"][2]["at"] = saved["nodes"][2]["at"].clone();
    assert_eq!(altered, saved);
    assert_eq!(
        doc.material_map_png(MaterialOutput::BaseColor, 32, 24, 8)
            .unwrap(),
        pixels
    );
}

#[test]
fn material_layout_checks_duplicates_span_and_tie_order() {
    let mut doc = Document::new(120, 120).unwrap();
    doc.edit(&[operation(json!({"action":"new","name":"Tied cards"}))])
        .unwrap();
    let add = |id, at| {
        operation(
            json!({"action":"add_node","id":id,"label":id,"at":at,"spec":{"kind":"value","value":0.5}}),
        )
    };
    doc.edit(&[
        add("z", [-4096, -2]),
        add("a", [-4096, -1]),
        add("b", [4096, 50]),
        add("c", [-4095, 15]),
    ])
    .unwrap();
    let layout =
        |mode, nodes| operation(json!({"action":"layout","layout":{"mode":mode,"nodes":nodes}}));
    let plan = doc
        .preview_edit(layout("hdistribute", vec!["z", "b", "a"]))
        .unwrap();
    assert_eq!(plan["nodes"][0]["after"], json!([0, -2]));
    assert_eq!(plan["nodes"][1]["after"], json!([-4096, -1]));
    assert_eq!(plan["nodes"][2]["after"], json!([4096, 50]));
    assert_eq!(
        doc.preview_edit(layout("vcenter", vec!["z", "a"])).unwrap()["nodes"][1]["after"],
        json!([-4096, -2])
    );
    assert_eq!(
        doc.preview_edit(layout("left", vec!["z", "a"])).unwrap()["changed"],
        0
    );
    for invalid in [
        layout("left", vec!["z", "z"]),
        layout("left", vec!["z", "missing"]),
        layout("hdistribute", vec!["z", "a", "c"]),
        layout("vdistribute", vec!["a", "b"]),
    ] {
        assert!(doc.preview_edit(invalid.clone()).is_err());
        assert!(doc.edit(&[invalid]).is_err());
    }
}

#[test]
fn bypassed_nodes_alias_their_input_in_map_preview_application_and_sbs() {
    let mut doc = Document::new(120, 120).unwrap();
    doc.edit(&[operation(
        json!({"action":"new","preset":"sbs","name":"Gravel","seed":9}),
    )])
    .unwrap();
    let read = |document: &Document, output| document.material_map_png(output, 64, 64, 16).unwrap();
    let enabled = read(&doc, MaterialOutput::Roughness);
    let height = read(&doc, MaterialOutput::Height);
    let normals = read(&doc, MaterialOutput::Normal);
    assert_ne!(enabled, height);
    let preview = MaterialPreview {
        width: 192,
        height: 144,
        size: 64,
        ..MaterialPreview::default()
    };
    let surface = doc.material_preview_png(&preview).unwrap();
    let edit =
        |id, bypassed| operation(json!({"action":"set_node_bypass","id":id,"bypassed":bypassed}));
    let before = doc.material_graph_state().unwrap();
    for id in ["gradient", "color", "normal"] {
        assert!(doc.edit(&[edit(id, true)]).is_err());
    }
    assert_eq!(doc.material_graph_state().unwrap(), before);
    doc.edit(&[edit("roughness", true)]).unwrap();
    assert_eq!(read(&doc, MaterialOutput::Roughness), height);
    assert_eq!(
        doc.material_node_png("roughness", 64, 64, 16).unwrap(),
        height
    );
    assert_eq!(read(&doc, MaterialOutput::Normal), normals);
    assert_ne!(doc.material_preview_png(&preview).unwrap(), surface);
    let bypassed = doc.material_graph_state().unwrap();
    assert_eq!(before["links"], bypassed["links"]);
    assert_eq!(before["outputs"], bypassed["outputs"]);
    assert_eq!(before["nodes"][2]["spec"], bypassed["nodes"][2]["spec"]);
    assert!(
        doc.edit(&[operation(
            json!({"action":"connect","node":"roughness","port":"source","source":null})
        )])
        .is_err()
    );
    assert!(
        doc.edit(&[operation(json!({"action":"remove_node","id":"gradient"}))])
            .is_err()
    );
    assert_eq!(doc.material_graph_state().unwrap(), bypassed);

    let mesh = b"v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl plate\nf 1/1 2/2 3/3 4/4\n";
    let mut applied = Document::from_obj(mesh).unwrap();
    applied.material_graph = doc.material_graph.clone();
    applied
        .apply_material_graph(MaterialApply {
            material: "plate".into(),
            tile: 1001,
            size: 64,
            replace: false,
        })
        .unwrap();
    let result = applied
        .texture_channel_png("plate", 1001, "roughness", None)
        .unwrap();
    assert_eq!(decode(&result).1, decode(&height).1);

    let report = doc.material_sbs_report().unwrap();
    assert_eq!(report["requires_allow_loss"], true);
    assert!(doc.material_sbs(false).is_err());
    let sbs = String::from_utf8(doc.material_sbs(true).unwrap()).unwrap();
    assert!(sbs.contains("materialcraftDisabled"));
    let round_trip = crate::MaterialSbsImport::read(sbs.as_bytes())
        .unwrap()
        .into_document(false)
        .unwrap();
    assert_eq!(read(&round_trip, MaterialOutput::Roughness), height);
    let invalid = sbs.replace(
        "materialcraftDisabled v=\"1\"",
        "materialcraftDisabled v=\"2\"",
    );
    assert!(crate::MaterialSbsImport::read(invalid.as_bytes()).is_err());

    doc.edit(&[
        operation(
            json!({"action":"add_node","id":"invert","label":"Inverse","spec":{"kind":"invert"}}),
        ),
        operation(json!({"action":"connect","node":"invert","port":"source","source":"roughness"})),
        edit("invert", true),
        operation(json!({"action":"assign","output":"metallic","source":"invert"})),
    ])
    .unwrap();
    assert_eq!(read(&doc, MaterialOutput::Metallic), height);
    assert!(doc.material_sbs(true).is_err());
    let saved = serde_json::to_vec(&doc).unwrap();
    doc = serde_json::from_slice(&saved).unwrap();
    assert_eq!(read(&doc, MaterialOutput::Metallic), height);
    doc.edit(&[edit("roughness", false)]).unwrap();
    assert_eq!(read(&doc, MaterialOutput::Roughness), enabled);
    assert_eq!(read(&doc, MaterialOutput::Metallic), enabled);
    doc.edit(&[
        edit("roughness",true),
        operation(json!({"action":"controls","edit":{"action":"expose","id":"finish","node":"roughness","parameter":"output_high"}})),
        operation(json!({"action":"controls","edit":{"action":"set","id":"finish","value":0.9}})),
    ]).unwrap();
    assert_eq!(read(&doc, MaterialOutput::Roughness), height);
    assert_eq!(
        doc.material_graph_state().unwrap()["controls"][0]["bindings"][0]["node"],
        "roughness"
    );
    doc.edit(&[edit("roughness", false)]).unwrap();
    assert_ne!(read(&doc, MaterialOutput::Roughness), enabled);
    assert_ne!(read(&doc, MaterialOutput::Roughness), height);
}

#[test]
fn sbs_normal_png_uses_lower_code_only_for_neutral_xy() {
    let mut doc = Document::new(120, 120).unwrap();
    doc.edit(&[
        operation(json!({"action":"new","preset":"sbs","name":"Flat swatch"})),
        operation(
            json!({"action":"set_node","id":"gradient","spec":{"kind":"value","value":0.375}}),
        ),
    ])
    .unwrap();
    for (depth, expected) in [
        (8, vec![127, 127, 255]),
        (16, vec![127, 255, 127, 255, 255, 255]),
    ] {
        let assigned = doc
            .material_map_png(MaterialOutput::Normal, 4, 3, depth)
            .unwrap();
        let node = doc.material_node_png("normal", 4, 3, depth).unwrap();
        assert_eq!(assigned, node);
        let (format, pixels) = decode(&assigned);
        assert_eq!(format.color_type, png::ColorType::Rgb);
        assert_eq!(pixels, expected.repeat(12));
    }

    doc.edit(&[operation(json!({"action":"set_node","id":"gradient",
        "spec":{"kind":"gradient","axis":"horizontal"}}))])
        .unwrap();
    let normals = decode(
        &doc.material_map_png(MaterialOutput::Normal, 16, 16, 16)
            .unwrap(),
    )
    .1;
    let code = |index: usize| u16::from_be_bytes([normals[index * 2], normals[index * 2 + 1]]);
    assert!(code(0) > 32768 && code(3) < 32767);
    assert_eq!((code(1), code(4)), (32767, 32767));
    assert!(code(2) < code(5));

    doc.edit(&[operation(json!({"action":"set_node","id":"normal",
        "spec":{"kind":"normal","strength":0.0,"method":"central"}}))])
        .unwrap();
    let central = decode(
        &doc.material_map_png(MaterialOutput::Normal, 4, 3, 16)
            .unwrap(),
    )
    .1;
    assert_eq!(central, [128, 0, 128, 0, 255, 255].repeat(12));
}

#[test]
fn duplicates_material_branch_with_reviewed_connections_and_independent_maps() {
    let mut doc = Document::new(960, 540).unwrap();
    doc.edit(&[
        operation(json!({"action":"new","name":"Branches","preset":"sbs"})),
        operation(json!({"action":"connect","source":"roughness","node":"normal","port":"source"})),
    ])
    .unwrap();
    let normal = |doc: &Document| {
        doc.material_map_png(MaterialOutput::Normal, 32, 32, 16)
            .unwrap()
    };
    let original = normal(&doc);
    let initial = doc.material_graph_state().unwrap();
    let duplicate = operation(json!({"action":"duplicate","edit":{
        "nodes":["normal","roughness"],"offset":[20,50],"ids":{"normal":"alternate-normal"}
    }}));
    let review = doc.preview_edit(duplicate.clone()).unwrap();
    assert_eq!(
        review["internal"],
        json!([{"source":"roughness-copy","node":"alternate-normal","port":"source"}])
    );
    assert_eq!(
        review["shared_inputs"],
        json!([{"source":"gradient","node":"roughness-copy","port":"source"}])
    );
    assert_eq!(review["nodes"][0]["at"], json!([300, 240]));
    assert_eq!(review["unchanged_outputs"], initial["outputs"]);
    assert_eq!(doc.material_graph_state().unwrap(), initial);
    doc.edit(&[duplicate]).unwrap();
    assert_eq!(normal(&doc), original);
    assert_eq!(
        doc.material_node_png("alternate-normal", 32, 32, 16)
            .unwrap(),
        original
    );
    doc.edit(&[operation(
        json!({"action":"set_node","id":"alternate-normal",
        "spec":{"kind":"normal","strength":2.25,"method":"sbs"}}),
    )])
    .unwrap();
    assert_eq!(normal(&doc), original);
    doc.edit(&[operation(
        json!({"action":"assign","output":"normal","source":"alternate-normal"}),
    )])
    .unwrap();
    assert_ne!(normal(&doc), original);
}

#[test]
fn material_duplicate_omit_refuses_disconnected_bypass_and_collisions_atomically() {
    let mut doc = Document::new(960, 540).unwrap();
    doc.edit(&[
        operation(json!({"action":"new","name":"Branches","preset":"sbs"})),
        operation(json!({"action":"set_node_bypass","id":"roughness","bypassed":true})),
    ])
    .unwrap();
    let initial = doc.material_graph_state().unwrap();
    for edit in [
        json!({"nodes":["roughness"],"incoming":"omit"}),
        json!({"nodes":["gradient"],"offset":[4096,0]}),
        json!({"nodes":["gradient"],"ids":{"gradient":"normal"}}),
        json!({"nodes":["gradient","gradient"]}),
        json!({"nodes":["nonexistent"]}),
    ] {
        let edit = operation(json!({"action":"duplicate","edit":edit}));
        assert!(doc.preview_edit(edit.clone()).is_err());
        assert!(doc.edit(&[edit]).is_err());
        assert_eq!(doc.material_graph_state().unwrap(), initial);
    }
    let edit = operation(
        json!({"action":"duplicate","edit":{"nodes":["roughness","gradient"],"incoming":"omit"}}),
    );
    let review = doc.preview_edit(edit.clone()).unwrap();
    assert_eq!(
        review["internal"],
        json!([{"source":"gradient-copy","node":"roughness-copy","port":"source"}])
    );
    assert_eq!(review["omitted_inputs"], json!([]));
    doc.edit(&[edit]).unwrap();
    assert_eq!(
        doc.material_node_png("gradient", 16, 16, 8).unwrap(),
        doc.material_node_png("roughness-copy", 16, 16, 8).unwrap()
    );
}
