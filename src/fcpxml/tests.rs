use std::io::{Cursor, Read};

use serde_json::json;
use zip::ZipArchive;

use super::*;
use crate::{
    audio::{WavPlacement, tests::tone},
    png_render::encode_png,
    raster::SequencePlacement,
};

fn scene() -> Document {
    let mut doc = Document::new(4, 3).unwrap();
    doc.edit(&[json!({"op":"set_timeline","fps":30_000.0/1001.0,"frames":12})])
        .unwrap();
    let frames = (0..6)
        .map(|i| {
            (
                format!("pic{i}.png"),
                encode_png(4, 3, [20 + i * 30, 132, 58, 255].repeat(12)).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    for (id, start) in [("primary", 0), ("upper", 3)] {
        doc.apply_sequence(SequencePlacement::new(&frames, id, start, 0.0, 0.0).unwrap())
            .unwrap();
    }
    // The MOV must retain the final sample beyond floor(6*48000/(30000/1001)).
    doc.apply_wav(WavPlacement::new(&tone(2, 48_000, 9610), "paired", 0).unwrap())
        .unwrap();
    doc.apply_wav(WavPlacement::new(&tone(1, 48_000, 300), "cue", 1601).unwrap())
        .unwrap();
    doc.edit(&[
        json!({"op":"link","id":"primary","clip":"paired"}),
        json!({"op":"set_span","id":"primary","start":2,"end":6}),
        json!({"op":"set_span","id":"upper","start":3,"end":5}),
        json!({"op":"set","id":"primary","name":"A & B \"<Review>\""}),
    ])
    .unwrap();
    doc
}

fn entry(zip: &mut ZipArchive<Cursor<Vec<u8>>>, name: &str) -> Vec<u8> {
    let mut data = Vec::new();
    zip.by_name(name).unwrap().read_to_end(&mut data).unwrap();
    data
}

#[test]
fn fcpxml_preserves_primary_ranges_connected_offsets_and_full_source_audio() {
    let doc = scene();
    let bytes = doc.export_fcpxml().unwrap();
    assert_eq!(bytes, doc.export_fcpxml().unwrap());
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert_eq!(zip.len(), 3);
    let xml = String::from_utf8(entry(&mut zip, "timeline.fcpxml")).unwrap();
    let xml = xml.replace("<!DOCTYPE fcpxml>\n", "");
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let root = parsed.root_element();
    assert_eq!(root.attribute("version"), Some("1.10"));
    let format = root
        .descendants()
        .find(|node| node.has_tag_name("format"))
        .unwrap();
    assert_eq!(format.attribute("frameDuration"), Some("1001/30000s"));
    let sequence = root
        .descendants()
        .find(|node| node.has_tag_name("sequence"))
        .unwrap();
    assert_eq!(sequence.attribute("duration"), Some("1001/2500s"));
    let parent = sequence
        .descendants()
        .find(|node| node.attribute("name") == Some("A & B \"<Review>\""))
        .unwrap();
    assert_eq!(parent.attribute("start"), Some("1001/15000s"));
    assert_eq!(parent.attribute("srcEnable"), Some("all"));
    let connected = parent
        .children()
        .find(|node| node.has_tag_name("asset-clip"))
        .unwrap();
    assert_eq!(connected.attribute("name"), Some("upper"));
    assert_eq!(connected.attribute("lane"), Some("1"));
    assert_eq!(connected.attribute("offset"), Some("1001/10000s"));
    assert_eq!(connected.attribute("srcEnable"), Some("video"));
    assert_eq!(connected.attribute("ref"), parent.attribute("ref"));
    let cue = sequence
        .descendants()
        .find(|node| node.attribute("name") == Some("cue"))
        .unwrap();
    assert_eq!(cue.parent_element().unwrap().tag_name().name(), "gap");
    assert_eq!(cue.attribute("offset"), Some("1601/48000s"));
    assert_eq!(cue.attribute("duration"), Some("1/160s"));
    assert_eq!(cue.attribute("srcEnable"), Some("audio"));
    let mov = Document::from_mov(&entry(&mut zip, "media/clip-1.mov"), "reopened").unwrap();
    assert_eq!(mov.require_timeline().unwrap().frames, 6);
    assert_eq!(mov.bounce_wav(None, None).unwrap(), tone(2, 48_000, 9610));
    assert_eq!(entry(&mut zip, "media/audio-1.wav"), tone(1, 48_000, 300));
}

#[test]
fn fcpxml_rejects_unrepresentable_state_and_honors_cancellation() {
    let mut doc = scene();
    let mut calls = 0;
    let error = doc
        .export_fcpxml_cancellable(|| {
            calls += 1;
            calls > 10
        })
        .unwrap_err();
    assert!(error.contains("cancelled"));
    doc.edit(&[json!({"op":"set_clip","id":"cue","gain_db":-2.0})])
        .unwrap();
    let error = doc.export_fcpxml().unwrap_err();
    assert!(error.contains("gain"), "{error}");
}

#[test]
fn fcpxml_converts_full_mono_float_soundtrack_with_the_shared_pcm_mixer() {
    let mut doc = scene();
    doc.edit(&[
        json!({"op":"unlink","id":"primary"}),
        json!({"op":"remove_clip","id":"paired"}),
        json!({"op":"remove_clip","id":"cue"}),
        json!({"op":"clear_span","id":"primary"}),
    ])
    .unwrap();

    let samples = 9609_u32;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 4).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    for value in [16_u32, 0x10003, 48_000, 192_000, 0x200004] {
        wav.extend_from_slice(&value.to_le_bytes());
    }
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 4).to_le_bytes());
    for i in 0..samples {
        let value = if i % 2 == 0 { 1.25_f32 } else { -0.25 };
        wav.extend_from_slice(&value.to_le_bytes());
    }
    doc.apply_wav(WavPlacement::new(&wav, "voice", 0).unwrap())
        .unwrap();
    doc.edit(&[json!({"op":"link","id":"primary","clip":"voice"})])
        .unwrap();
    let mut zip = ZipArchive::new(Cursor::new(doc.export_fcpxml().unwrap())).unwrap();
    let mov = Document::from_mov(&entry(&mut zip, "media/clip-1.mov"), "reopened").unwrap();
    assert_eq!(
        mov.bounce_wav(None, None).unwrap(),
        doc.bounce_wav(None, None).unwrap()
    );
}

#[test]
fn fcpxml_imports_our_package_as_editable_media_with_exact_audio() {
    let source = scene();
    let archive = source.export_fcpxml().unwrap();
    let mut imported = Document::from_timeline_zip(&archive).unwrap();
    let lanes = imported.video_lanes().unwrap();
    assert_eq!(lanes["frames"], 12);
    assert_eq!(imported.require_timeline().unwrap().fps, 30_000.0 / 1001.0);
    assert_eq!(lanes["video"][0]["start"], 2);
    assert_eq!(lanes["video"][0]["source_in"], 2);
    assert_eq!(lanes["video"][1]["start"], 3);
    assert_eq!(lanes["video"][1]["source_in"], 0);
    assert_equals_audio_base(&source, &imported);
    let shot = lanes["video"][0]["id"].as_str().unwrap();
    imported
        .edit(&[json!({"op":"clear_span","id":shot})])
        .unwrap();
    let lanes = imported.video_lanes().unwrap();
    assert_eq!(lanes["video"][0]["end"], 6);
    assert!(
        lanes["audio"]
            .as_array()
            .unwrap()
            .iter()
            .any(|clip| clip["linked_layer"] == shot && clip["sample_end"] == 9610)
    );
    assert!(
        Document::from_otio(&archive)
            .unwrap_err()
            .contains("timeline.otio")
    );
    assert!(
        Document::from_fcpxml(&source.export_otio().unwrap())
            .unwrap_err()
            .contains("timeline.fcpxml")
    );
    assert!(Document::from_timeline_zip(&source.export_otio().unwrap()).is_ok());
}

fn assert_equals_audio_base(source: &Document, imported: &Document) {
    let source_lanes = source.video_lanes().unwrap();
    let restored_lanes = imported.video_lanes().unwrap();
    let old = source_lanes["audio"].as_array().unwrap();
    let new = restored_lanes["audio"].as_array().unwrap();
    assert_eq!(old.len(), new.len());
    for (a, b) in old.iter().zip(new) {
        for field in ["sample_start", "sample_end", "offset"] {
            assert_eq!(a[field], b[field]);
        }
    }
    assert_eq!(
        source.bounce_wav(None, None).unwrap(),
        imported.bounce_wav(None, None).unwrap()
    );
}

fn rewrite(
    bytes: Vec<u8>,
    rewrite: impl FnOnce(String) -> String,
    extra_timeline: bool,
) -> Vec<u8> {
    use std::io::Write;
    let mut input = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let xml = String::from_utf8(entry(&mut input, "timeline.fcpxml")).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    output.start_file("timeline.fcpxml", options).unwrap();
    output.write_all(rewrite(xml).as_bytes()).unwrap();
    for path in ["media/clip-1.mov", "media/audio-1.wav"] {
        output.start_file(path, options).unwrap();
        output.write_all(&entry(&mut input, path)).unwrap();
    }
    if extra_timeline {
        output.start_file("timeline.otio", options).unwrap();
        output.write_all(b"{}").unwrap();
    }
    output.finish().unwrap().into_inner()
}

#[test]
fn fcpxml_supports_nonzero_gap_origin_and_refuses_external_and_ambiguous_data() {
    let project = scene();
    let archive = project.export_fcpxml().unwrap();
    let shifted = rewrite(
        archive.clone(),
        |xml| {
            xml.replace(
                "<gap name=\"Gap\" offset=\"0s\" start=\"0s\"",
                "<gap name=\"Gap\" offset=\"0s\" start=\"1001/30000s\"",
            )
            .replace("offset=\"1601/48000s\"", "offset=\"16013/240000s\"")
        },
        false,
    );
    assert_equals_audio_base(&project, &Document::from_fcpxml(&shifted).unwrap());
    for (from, to, expected) in [
        (
            "media/clip-1.mov",
            "file:///tmp/clip-1.mov",
            "safe relative",
        ),
        ("media/clip-1.mov", "media/../clip-1.mov", "safe relative"),
        (
            "<!DOCTYPE fcpxml>",
            "<!DOCTYPE fcpxml SYSTEM \"file:///invalid\">",
            "DTD",
        ),
        (
            "<adjust-conform type=\"none\"/>",
            "<adjust-transform position=\"1 0\"/>",
            "transform",
        ),
        ("lane=\"1\"", "lane=\"-1\"", "lane"),
        (
            "duration=\"1001/2500s\"",
            "duration=\"1/10000s\"",
            "duration",
        ),
    ] {
        let malformed = rewrite(archive.clone(), |xml| xml.replace(from, to), false);
        let error = Document::from_fcpxml(&malformed).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    let double = rewrite(archive, |xml| xml, true);
    assert!(
        Document::from_timeline_zip(&double)
            .unwrap_err()
            .contains("exactly one")
    );
}

fn nested_scene(original: Vec<u8>, cycle: bool) -> Vec<u8> {
    rewrite(
        original,
        |xml| {
            let start = xml.find("<sequence ").unwrap();
            let end = xml.find("</sequence>").unwrap() + "</sequence>".len();
            let child = xml[start..end].to_owned();
            let format = child
                .split("format=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let reference =
                r#"<ref-clip ref="nest" offset="0s" start="1001/15000s" duration="1001/7500s"/>"#;
            let parent = format!(
                "<sequence format=\"{format}\" duration=\"1001/7500s\"><spine>{reference}</spine></sequence>"
            );
            let cyclic = format!(
                "<sequence format=\"{format}\" duration=\"1001/5000s\"><spine><ref-clip ref=\"nest\" start=\"0s\" duration=\"1001/5000s\"/></spine></sequence>"
            );
            let child = if cycle { &cyclic } else { &child };
            let xml = format!("{}{}{}", &xml[..start], parent, &xml[end..]);
            xml.replace(
                "</resources>",
                &format!("<media id=\"nest\" name=\"Child\">{child}</media></resources>"),
            )
        },
        false,
    )
}

#[test]
fn nested_fcpxml_preserves_compound_trim_and_movie_sync() {
    let archive = nested_scene(scene().export_fcpxml().unwrap(), false);
    assert!(
        Document::from_fcpxml(&archive)
            .unwrap_err()
            .contains("approval")
    );
    let prepared = Document::prepare_timeline_zip(&archive, Some("fcpxml")).unwrap();
    assert_eq!(prepared.report()["flattened_nest_placements"], 1);
    let document = prepared.into_document(true).unwrap();
    let lanes = document.video_lanes().unwrap();
    assert_eq!(lanes["frames"], 4);
    let video = lanes["video"].as_array().unwrap();
    let audio = lanes["audio"].as_array().unwrap();
    assert_eq!(video.len(), 2);
    assert_eq!(audio.len(), 1);
    let primary = video.iter().find(|clip| clip["start"] == 0).unwrap();
    assert_eq!(primary["source_in"], 2);
    assert_eq!(primary["source_out"], 6);
    assert_eq!(audio[0]["linked_layer"], primary["id"]);
    let roundtrip = Document::from_fcpxml(&document.export_fcpxml().unwrap()).unwrap();
    assert_eq!(
        document.bounce_wav(None, None).unwrap(),
        roundtrip.bounce_wav(None, None).unwrap()
    );
}

#[test]
fn nested_fcpxml_rejects_cyclic_compound_media() {
    let cyclic = nested_scene(scene().export_fcpxml().unwrap(), true);
    let error = Document::prepare_timeline_zip(&cyclic, None).err().unwrap();
    assert!(error.contains("cyclic"), "{error}");
}

#[test]
fn nested_fcpxml_rejects_excessive_depth() {
    let source = nested_scene(scene().export_fcpxml().unwrap(), false);
    let archive = rewrite(
        source,
        |xml| {
            let format = xml
                .split("<sequence format=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let mut media = String::new();
            let mut child = String::from("nest");
            for depth in 0..8 {
                let parent = format!("depth{depth}");
                media.push_str(&format!(
                    "<media id=\"{parent}\"><sequence format=\"{format}\" duration=\"1001/5000s\"><spine><ref-clip ref=\"{child}\" duration=\"1001/5000s\"/></spine></sequence></media>"
                ));
                child = parent;
            }
            xml.replace("ref=\"nest\"", &format!("ref=\"{child}\""))
                .replace("</resources>", &format!("{media}</resources>"))
        },
        false,
    );
    let error = Document::prepare_timeline_zip(&archive, None)
        .err()
        .unwrap();
    assert!(error.contains("depth or expansion limit"), "{error}");
}
