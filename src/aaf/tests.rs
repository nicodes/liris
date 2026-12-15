#[path = "../../tests/support/aaf.rs"]
mod original;

use super::*;

fn options(tracks: Vec<u32>) -> AafOptions {
    AafOptions {
        destination: AafDestination::Audio,
        composition: None,
        tracks,
        prefix: "take".into(),
        offset: 321,
    }
}

#[test]
fn aaf_selective_resolution_uses_stable_source_ids_and_keeps_source_handles() {
    let bytes = original::file(original::Case::default());
    let report = read_aaf(&bytes, None).unwrap();
    assert_eq!(report["tracks"][0]["id"], 7);
    assert_eq!(report["tracks"][1]["id"], 8);
    assert_eq!(report["sources"].as_object().unwrap().len(), 2);
    assert!(!report.to_string().contains("unrequested.invalid"));

    let preview = AafSelection::new(&bytes, options(vec![7])).unwrap();
    assert_eq!(preview.media().len(), 1);
    let id = preview.media()[0].id.clone();
    let other = report["sources"]
        .as_object()
        .unwrap()
        .keys()
        .find(|key| **key != id)
        .unwrap()
        .clone();
    for supplied in [
        vec![],
        vec![id.clone(), id.clone()],
        vec![id.clone(), other],
        vec!["Shared display name.wav".into()],
    ] {
        let selected = AafSelection::new(&bytes, options(vec![7])).unwrap();
        assert!(
            selected
                .resolve(&supplied, |_| panic!("unexpected media read"))
                .is_err()
        );
    }
    let mut count = 0;
    let selected = preview
        .resolve(std::slice::from_ref(&id), |request| {
            count += 1;
            assert_eq!(request.id, id);
            Ok(original::mono_wav())
        })
        .unwrap();
    let (doc, metadata) = selected.new_document().unwrap();
    assert_eq!(count, 1);
    assert_eq!(metadata["rounded_audio_clips"], 0);
    let state = doc.inspect();
    let clip = &state["audio"]["clips"][0];
    assert_eq!(clip["name"], "Shared display name.wav");
    assert_eq!(clip["source_frames"], 4800);
    assert_eq!(clip["start"], 561);
    assert_eq!(clip["offset"], 1250);
    assert_eq!(clip["length"], 840);
    assert_eq!(state["tracks"]["audio"][0]["name"], "Rain");
    assert_eq!(state["tracks"]["audio"].as_array().unwrap().len(), 1);
    assert!(state["timeline"].is_null());
}

#[test]
fn aaf_embedded_pcm_has_same_native_samples_and_needs_no_mapping() {
    let embedded = original::file(original::Case {
        embedded_first: true,
        ..Default::default()
    });
    let selected = AafSelection::new(&embedded, options(vec![7])).unwrap();
    assert!(selected.media().is_empty());
    let first = selected
        .resolve(&[], |_| panic!("embedded PCM was not read internally"))
        .unwrap()
        .new_document()
        .unwrap()
        .0;
    let external = original::file(original::Case::default());
    let selected = AafSelection::new(&external, options(vec![7])).unwrap();
    let id = selected.media()[0].id.clone();
    let second = selected
        .resolve(&[id], |_| Ok(original::mono_wav()))
        .unwrap()
        .new_document()
        .unwrap()
        .0;
    assert_eq!(
        first.bounce_wav(None, None).unwrap(),
        second.bounce_wav(None, None).unwrap()
    );
    assert_eq!(first.inspect()["audio"], second.inspect()["audio"]);
}

#[test]
fn aaf_embedded_stereo_24_keeps_signed_pcm_and_source_handles() {
    let embedded = original::file(original::Case {
        embedded_first: true,
        stereo_24: true,
        ..Default::default()
    });
    let selected = AafSelection::new(&embedded, options(vec![7])).unwrap();
    let (doc, _) = selected
        .resolve(&[], |_| panic!("embedded PCM needs no mapping"))
        .unwrap()
        .new_document()
        .unwrap();
    let state = doc.inspect();
    let clip = &state["audio"]["clips"][0];
    assert_eq!(clip["source_frames"], 4800);
    assert_eq!(
        doc.aaf_audio_format().unwrap(),
        (48_000, 2, crate::WavDepth::Pcm24, 4800)
    );
    let bytes = doc.asset_wav(clip["asset"].as_str().unwrap()).unwrap();
    assert!(bytes.ends_with(&original::stereo_pcm_24()));
}

#[test]
fn aaf_nested_track_is_diagnosed_and_an_explicit_other_track_is_importable() {
    let fixture = original::file(original::Case {
        nested_second: true,
        ..Default::default()
    });
    let info = read_aaf(&fixture, None).unwrap();
    assert!(
        info["tracks"][1]["unsupported"]
            .as_str()
            .unwrap()
            .contains("nested compositions")
    );
    assert!(
        AafSelection::new(&fixture, options(vec![7, 8]))
            .err()
            .unwrap()
            .contains("Bridge")
    );
    assert!(AafSelection::new(&fixture, options(vec![7])).is_ok());
    let over = original::file(original::Case {
        extreme_duration: true,
        ..Default::default()
    });
    assert!(read_aaf(&over, None).unwrap_err().contains("24 hours"));
    let alias = original::file(original::Case {
        duplicate_mob: true,
        ..Default::default()
    });
    assert!(read_aaf(&alias, None).unwrap_err().contains("aliased"));
}

#[test]
fn aaf_rejects_cyclic_regular_and_mini_chains_dir_aliases_and_truncated_input() {
    let bytes = original::file(original::Case::default());
    let sector = |index: u32| (index as usize + 1) * 512;
    let dir = cfb::word(&bytes, 48);
    let mini = cfb::word(&bytes, 60);
    let fat = cfb::word(&bytes, 76);
    let mut looped = bytes.clone();
    let entry = sector(fat) + dir as usize * 4;
    looped[entry..entry + 4].copy_from_slice(&dir.to_le_bytes());
    assert!(read_aaf(&looped, None).unwrap_err().contains("cyclic"));
    let mut mini_alias = bytes.clone();
    // Mini sector zero is the first property stream and cannot point to itself.
    mini_alias[sector(mini)..sector(mini) + 4].copy_from_slice(&0_u32.to_le_bytes());
    assert!(read_aaf(&mini_alias, None).is_err());
    let mut directory_alias = bytes.clone();
    let root = sector(dir);
    let child = cfb::word(&bytes, root + 76);
    let indexed = root + child as usize * 128;
    // Directory entries are physically consecutive in this original fixture.
    directory_alias[indexed + 72..indexed + 76].copy_from_slice(&child.to_le_bytes());
    assert!(read_aaf(&directory_alias, None).is_err());
    for size in [0, 7, 128, 512, bytes.len() - 1] {
        assert!(read_aaf(&bytes[..size], None).is_err());
    }
}
