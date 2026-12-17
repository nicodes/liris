use super::*;
use crate::{AnimationOptions, LottieMode};

struct Record(&'static str, Vec<u8>, Vec<Record>);

impl Record {
    fn field(tag: &'static str, size: usize, parts: &[(usize, &[u8])]) -> Self {
        let mut bytes = vec![0; size];
        for &(at, data) in parts {
            bytes[at..at + data.len()].copy_from_slice(data);
        }
        Self(tag, bytes, Vec::new())
    }

    fn list(tag: &'static str, children: Vec<Self>) -> Self {
        Self(tag, Vec::new(), children)
    }

    fn text(tag: &'static str, value: &str) -> Self {
        Self(tag, value.as_bytes().to_vec(), Vec::new())
    }

    fn riff(&self, output: &mut Vec<u8>) {
        let mut data = self.1.clone();
        if self.2.is_empty() {
            output.extend_from_slice(self.0.as_bytes());
        } else {
            output.extend_from_slice(if self.0 == "Egg!" { b"RIFX" } else { b"LIST" });
            data.extend_from_slice(self.0.as_bytes());
            for child in &self.2 {
                child.riff(&mut data);
            }
        }
        output.extend_from_slice(&(data.len() as u32).to_be_bytes());
        output.extend_from_slice(&data);
        if !data.len().is_multiple_of(2) {
            output.push(0);
        }
    }

    fn xml(&self, output: &mut String) {
        use std::fmt::Write;
        let tag = if self.0 == "Egg!" {
            "AfterEffectsProject"
        } else {
            self.0.trim()
        };
        if self.2.is_empty() {
            write!(output, "<{tag} bdata=\"").unwrap();
            for byte in &self.1 {
                write!(output, "{byte:02x}").unwrap();
            }
            output.push_str("\"/>");
        } else {
            write!(output, "<{tag}>").unwrap();
            for child in &self.2 {
                child.xml(output);
            }
            write!(output, "</{tag}>").unwrap();
        }
    }
}

fn record_fixture(unsupported_layer: bool) -> Record {
    let solid = Record::list(
        "Item",
        vec![
            Record::field(
                "idta",
                84,
                &[(0, &7u16.to_be_bytes()), (16, &40u32.to_be_bytes())],
            ),
            Record::list(
                "Pin ",
                vec![
                    Record::field(
                        "sspc",
                        222,
                        &[
                            (22, b"Soli"),
                            (32, &20u16.to_be_bytes()),
                            (36, &10u16.to_be_bytes()),
                        ],
                    ),
                    Record::field(
                        "opti",
                        282,
                        &[
                            (0, b"Soli"),
                            (10, &1f32.to_be_bytes()),
                            (14, &1f32.to_be_bytes()),
                        ],
                    ),
                ],
            ),
        ],
    );
    let position = Record::list(
        "tdbs",
        vec![Record::list(
            "list",
            vec![
                Record::field(
                    "lhd3",
                    52,
                    &[(8, &2u32.to_be_bytes()), (16, &128u32.to_be_bytes())],
                ),
                Record::field(
                    "ldat",
                    256,
                    &[
                        (4, &[1, 1]),
                        (56, &20f64.to_be_bytes()),
                        (64, &17f64.to_be_bytes()),
                        (128, &12_288u32.to_be_bytes()),
                        (132, &[1, 1]),
                        (184, &40f64.to_be_bytes()),
                        (192, &19f64.to_be_bytes()),
                    ],
                ),
            ],
        )],
    );
    let layer = Record::list(
        "Layr",
        vec![
            Record::field(
                "ldta",
                164,
                &[
                    (4, &0x20000u32.to_be_bytes()),
                    (8, &1u32.to_be_bytes()),
                    (16, &24_576u32.to_be_bytes()),
                    (24, &24_576u32.to_be_bytes()),
                    (28, &24_576u32.to_be_bytes()),
                    (32, &24_576u32.to_be_bytes()),
                    (38, &7u16.to_be_bytes()),
                    (40, &40u32.to_be_bytes()),
                    (
                        98,
                        &if unsupported_layer { 5u16 } else { 2u16 }.to_be_bytes(),
                    ),
                ],
            ),
            Record::text("Utf8", "Tangerine"),
            Record::list(
                "tdgp",
                vec![
                    Record::text("tdmn", "ADBE Transform Group"),
                    Record::list(
                        "tdgp",
                        vec![Record::text("tdmn", "ADBE Position"), position],
                    ),
                ],
            ),
        ],
    );
    let composition = Record::list(
        "Item",
        vec![
            Record::field(
                "idta",
                84,
                &[(0, &4u16.to_be_bytes()), (16, &28u32.to_be_bytes())],
            ),
            Record::text("Utf8", "Painted card"),
            Record::field(
                "cdta",
                204,
                &[
                    (4, &2048u32.to_be_bytes()),
                    (8, &24_576u32.to_be_bytes()),
                    (44, &24_576u32.to_be_bytes()),
                    (48, &24_576u32.to_be_bytes()),
                    (140, &64u16.to_be_bytes()),
                    (142, &36u16.to_be_bytes()),
                    (144, &1u32.to_be_bytes()),
                    (148, &1u32.to_be_bytes()),
                ],
            ),
            layer,
        ],
    );
    Record::list("Egg!", vec![Record::list("Fold", vec![composition, solid])])
}

fn frame_png(document: &Document, at: u32) -> Vec<u8> {
    document
        .at_frame(at)
        .unwrap()
        .render_png(None, 1, None)
        .unwrap()
}

#[test]
fn aep_and_aepx_reopen_editable_geometry_and_report_losses() {
    let fixture = record_fixture(false);
    let mut aep = Vec::new();
    let mut aepx = String::new();
    fixture.riff(&mut aep);
    fixture.xml(&mut aepx);
    let read_aep = AnimationImport::read(&aep, AnimationImportFormat::Aep).unwrap();
    let read_aepx = AnimationImport::read(aepx.as_bytes(), AnimationImportFormat::Aepx).unwrap();
    assert_eq!(
        read_aep.report()["compositions"],
        read_aepx.report()["compositions"]
    );
    assert_eq!(read_aep.report()["compositions"][0]["frames"], 12);
    assert!(read_aep.document(Some("3"), false).is_err());
    let (mut document, _) = read_aep.document(Some("28"), false).unwrap();
    let (xml_document, _) = read_aepx.document(None, false).unwrap();
    assert_eq!(document.layers[0].name.as_deref(), Some("Tangerine"));
    let state = document.layers[0].animation_sample(3);
    assert_eq!((state.x, state.y), (20.0, 13.0));
    for at in [0, 3, 6, 11] {
        assert_eq!(frame_png(&document, at), frame_png(&xml_document, at));
    }
    document
        .edit(&[json!({"op":"set_key","id":"animation-1","frame":3,"opacity":0.25})])
        .unwrap();
    assert_eq!(document.layers[0].animation_sample(3).opacity, 0.25);

    let mut aep = Vec::new();
    record_fixture(true).riff(&mut aep);
    let lossy = AnimationImport::read(&aep, AnimationImportFormat::Aep).unwrap();
    assert_eq!(lossy.report()["compositions"][0]["editable_layers"], 0);
    assert!(lossy.document(None, false).unwrap_err().contains("blend"));
    assert!(lossy.document(None, true).unwrap().0.layers.is_empty());
}

#[test]
fn animation_import_rejects_malformed_and_excessively_nested_inputs() {
    let mut aep = Vec::new();
    record_fixture(false).riff(&mut aep);
    assert!(AnimationImport::read(&aep[..aep.len() - 1], AnimationImportFormat::Aep).is_err());
    aep[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(AnimationImport::read(&aep, AnimationImportFormat::Aep).is_err());
    let xml = r#"<!DOCTYPE AfterEffectsProject [<!ENTITY x SYSTEM "file:///private">]><AfterEffectsProject>&x;</AfterEffectsProject>"#;
    assert!(AnimationImport::read(xml.as_bytes(), AnimationImportFormat::Aepx).is_err());
    let malformed = br#"<AfterEffectsProject><Fold><Item><idta bdata="0x"/></Item></Fold></AfterEffectsProject>"#;
    assert!(AnimationImport::read(malformed, AnimationImportFormat::Aepx).is_err());
    let deep = format!(
        "<AfterEffectsProject>{}{}</AfterEffectsProject>",
        "<Fold>".repeat(34),
        "</Fold>".repeat(34)
    );
    assert!(
        AnimationImport::read(deep.as_bytes(), AnimationImportFormat::Aepx)
            .err()
            .unwrap()
            .contains("nesting")
    );
    let deep = format!("{}0{}", "[".repeat(65), "]".repeat(65));
    assert!(
        AnimationImport::read(deep.as_bytes(), AnimationImportFormat::Lottie)
            .err()
            .unwrap()
            .contains("nesting")
    );
}

#[test]
fn lottie_vector_and_inline_frames_reopen_native_timing_and_pixels() {
    let mut source = Document::new(96, 60).unwrap();
    source.edit(&[
        json!({"op":"set_timeline","fps":12,"frames":9}),
        json!({"op":"create","kind":"rectangle","id":"card","x":4,"y":8,"width":24,"height":16,"fill":"#2299bb"}),
        json!({"op":"create","kind":"ellipse","id":"badge","x":50,"y":18,"width":12,"height":6,"fill":"#e2a526"}),
        json!({"op":"create","kind":"path","id":"ink","x":18,"y":34,"width":18,"height":12,
            "d":"M0 0 L18 0 L18 12 L0 12 Z M4 4 L8 4 L8 8 L4 8 Z","fill":"#ec3","fill_rule":"evenodd"}),
        json!({"op":"set_span","id":"badge","start":3,"end":8}),
        json!({"op":"set_key","id":"card","frame":0,"x":4,"opacity":1}),
        json!({"op":"set_key","id":"card","frame":6,"x":16,"opacity":0.5}),
    ]).unwrap();
    for mode in [LottieMode::Vector, LottieMode::Frames] {
        let bytes = source
            .render_lottie(AnimationOptions::default(), mode)
            .unwrap();
        let imported = AnimationImport::read(&bytes, AnimationImportFormat::Lottie).unwrap();
        let (document, report) = imported.document(None, false).unwrap();
        assert_eq!(report["losses"], json!([]));
        for at in 0..9 {
            assert_eq!(
                frame_png(&source, at),
                frame_png(&document, at),
                "frame {at} differed"
            );
        }
        if mode == LottieMode::Vector {
            assert_eq!(document.layers.len(), 3);
            assert!(matches!(document.layers[2].kind, crate::Shape::Path));
            assert_eq!(document.layers[0].animation_sample(3).x, 10.0);
        } else {
            assert!(
                document
                    .layers
                    .iter()
                    .all(|layer| matches!(layer.kind, crate::Shape::Raster))
            );
        }
    }
}

#[test]
fn lottie_diagnoses_external_media_cycles_and_unsupported_features() {
    let source = json!({"v":"5.12.0","w":80,"h":60,"fr":12,"ip":0,"op":12,
        "assets":[{"id":"image","w":1,"h":1,"u":"file:///","p":"must-not-open.png","e":0}],
        "layers":[
            {"ty":2,"nm":"External media","ind":1,"ip":0,"op":12,"refId":"image"},
            {"ty":1,"nm":"Parent cycle","ind":2,"parent":3,"ip":0,"op":12,"sc":"#663300","sw":10,"sh":10,"ks":{}},
            {"ty":3,"ind":3,"parent":3,"ks":{}},
            {"ty":1,"nm":"Ignored effect","ind":4,"ip":0,"op":12,"ef":[{"ty":5}],"ks":{}}
        ]
    });
    let input = AnimationImport::read(
        &serde_json::to_vec(&source).unwrap(),
        AnimationImportFormat::Lottie,
    )
    .unwrap();
    let losses = input.report()["compositions"][0]["losses"].to_string();
    for word in ["source paths and URLs", "cyclic", "effects"] {
        assert!(losses.contains(word), "{losses}");
    }
    assert!(input.document(None, false).is_err());
}
