use super::*;

fn fixture() -> Document {
    let mut doc = Document::new(200, 150).unwrap();
    doc.edit(&[json!({"op":"edit_material","edit":{"action":"new","name":"Glaze & stone","seed":92,"preset":"sbs"}})]).unwrap();
    doc
}

#[test]
fn random_pixel_processor_preserves_seed_range_and_exact_program_shape() {
    let mut doc = fixture();
    doc.edit(&[json!({"op":"edit_material","edit":{"action":"set_node","id":"gradient","spec":{"kind":"random","limit":0.625}}})]).unwrap();
    let package = String::from_utf8(doc.material_sbs(false).unwrap()).unwrap();
    let read = MaterialSbsImport::read(package.as_bytes()).unwrap();
    assert!(
        read.report()["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|line| line.as_str() == Some(RANDOM_WARNING))
    );
    let mut reopened = read.into_document(false).unwrap();
    let render = |project: &Document| {
        project
            .material_map_png(MaterialOutput::Height, 71, 89, 16)
            .unwrap()
    };
    let first = render(&doc);
    assert_eq!(first, render(&reopened));
    reopened
        .edit(&[json!({"op":"edit_material","edit":{"action":"set_graph","seed":93}})])
        .unwrap();
    assert_ne!(first, render(&reopened));
    for invalid in [
        package.replace("0.625", "1.5"),
        package.replace("0.625", "NaN"),
        package.replace("0.625", "-0.5"),
        package.replace("const_float1", "get_float1"),
        package.replace("v=\"rand\"", "v=\"add\""),
        package.replace("v=\"a\"", "v=\"input\""),
    ] {
        assert_ne!(package, invalid);
        assert!(MaterialSbsImport::read(invalid.as_bytes()).is_err());
    }
}

#[test]
fn nonflat_sbs_graph_round_trips_as_editable_maps() {
    let doc = fixture();
    let package = doc.material_sbs(false).unwrap();
    assert_eq!(package, doc.material_sbs(false).unwrap());
    let read = MaterialSbsImport::read(&package).unwrap();
    let info = read.report();
    assert_eq!(info["name"], "Glaze & stone");
    assert_eq!(info["seed"], 92);
    assert_eq!(info["nodes"], 4);
    assert_eq!(info["links"], 3);
    assert_eq!(info["requires_allow_loss"], false);
    let mut reopened = read.into_document(false).unwrap();
    for (width, height, depth) in [(128, 64, 8), (256, 128, 16)] {
        for output in [
            MaterialOutput::BaseColor,
            MaterialOutput::Height,
            MaterialOutput::Normal,
            MaterialOutput::Roughness,
        ] {
            assert_eq!(
                doc.material_map_png(output, width, height, depth).unwrap(),
                reopened
                    .material_map_png(output, width, height, depth)
                    .unwrap()
            );
        }
    }
    let state = reopened.material_graph_state().unwrap();
    assert!(
        state["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["spec"]["kind"] == "normal" && node["spec"]["method"] == "sbs")
    );
    let gradient = state["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["spec"]["kind"] == "gradient")
        .unwrap()["id"]
        .as_str()
        .unwrap();
    reopened.edit(&[json!({"op":"edit_material","edit":{"action":"set_node","id":gradient,"spec":{"kind":"gradient","axis":"vertical"}}})]).unwrap();
    for output in [
        MaterialOutput::BaseColor,
        MaterialOutput::Normal,
        MaterialOutput::Roughness,
    ] {
        assert_ne!(
            doc.material_map_png(output, 64, 32, 16).unwrap(),
            reopened.material_map_png(output, 64, 32, 16).unwrap()
        );
    }
}

#[test]
fn sbs_rejects_archives_external_dependencies_unsupported_programs_and_unsafe_xml() {
    let package = String::from_utf8(fixture().material_sbs(false).unwrap()).unwrap();
    for (source, message) in [
        (
            package.replace("?himself", "https://example.invalid/external.sbs"),
            "external",
        ),
        (package.replace("?himself", "../external.sbs"), "external"),
        (package.replace("get_float2", "rand"), "must extract"),
        (
            package.replace("pixelprocessor", "bitmap"),
            "parameters are supported",
        ),
    ] {
        let err = MaterialSbsImport::read(source.as_bytes())
            .err()
            .expect("invalid package accepted");
        if source.contains("bitmap") {
            assert!(err.contains("unsupported SBS filter"), "{err}");
        } else {
            assert!(err.contains(message), "{err}");
        }
    }
    assert!(
        MaterialSbsImport::read(b"PK\x03\x04../../unsafe.sbs")
            .err()
            .unwrap()
            .contains("archives")
    );
    let dtd=br#"<!DOCTYPE package [<!ENTITY payload SYSTEM "file:///dev/null">]><package><identifier v="&payload;"/></package>"#;
    assert!(
        MaterialSbsImport::read(dtd)
            .err()
            .unwrap()
            .contains("invalid SBS XML")
    );
    assert!(
        MaterialSbsImport::read(&vec![b' '; MAX_SBS_BYTES + 1])
            .err()
            .unwrap()
            .contains("limit")
    );
}

#[test]
fn loss_acceptance_and_nonrepresentable_native_graphs_are_explicit() {
    let package = String::from_utf8(fixture().material_sbs(false).unwrap()).unwrap();
    let edited = package.replace("<GUIObjects/>", "<GUIObjects><frame/></GUIObjects>");
    let read = MaterialSbsImport::read(edited.as_bytes()).unwrap();
    assert!(read.report()["requires_allow_loss"].as_bool().unwrap());
    assert!(read.into_document(false).is_err());
    assert!(
        MaterialSbsImport::read(edited.as_bytes())
            .unwrap()
            .into_document(true)
            .is_ok()
    );
    let mut slate = Document::new(100, 100).unwrap();
    slate
        .edit(&[
            json!({"op":"edit_material","edit":{"action":"new","name":"Slate","preset":"slate"}}),
        ])
        .unwrap();
    assert!(
        slate
            .material_sbs_report()
            .unwrap_err()
            .contains("no supported SBS definition")
    );
    assert!(slate.material_sbs(true).is_err());
}
