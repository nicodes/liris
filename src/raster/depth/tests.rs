use super::*;
use crate::{EditBatch, ProjectEdit, ProjectError, ProjectFile};

const SOURCE_PIXELS: [[u16; 4]; 6] = [
    [5, 17, 32_771, 3277],
    [65_525, 182, 23_117, 65_535],
    [3, 29, 5721, 24_018],
    [58_117, 40_180, 19, 0],
    [755, 21_111, 65_533, 38_888],
    [30_206, 55_019, 101, 65_535],
];

fn authored_png(icc: Option<Vec<u8>>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut info = png::Info::with_size(3, 2);
    info.color_type = png::ColorType::Rgba;
    info.bit_depth = png::BitDepth::Sixteen;
    info.icc_profile = icc.map(std::borrow::Cow::Owned);
    let raw: Vec<u8> = SOURCE_PIXELS
        .into_iter()
        .flatten()
        .flat_map(u16::to_be_bytes)
        .collect();
    let mut writer = png::Encoder::with_info(&mut bytes, info)
        .unwrap()
        .write_header()
        .unwrap();
    writer.write_image_data(&raw).unwrap();
    writer.finish().unwrap();
    bytes
}

fn read_png_codes(bytes: &[u8]) -> Vec<u16> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let metadata = reader.next_frame(&mut data).unwrap();
    assert_eq!(metadata.bit_depth, png::BitDepth::Sixteen);
    assert!(matches!(
        metadata.color_type,
        png::ColorType::Rgb | png::ColorType::Rgba
    ));
    assert!(reader.info().srgb.is_some());
    data[..metadata.buffer_size()]
        .chunks_exact(2)
        .map(|pair| u16::from_be_bytes(pair.try_into().unwrap()))
        .collect()
}

fn output(format: DepthFormat, depth: u8, allow_loss: bool) -> DepthExport {
    DepthExport {
        format,
        depth: Some(depth),
        allow_loss,
        quality: 94,
    }
}

const ADJUST: &str = "edit_depth_photo";

#[test]
fn png_sixteen_round_trips_exact_codes_and_crop_coordinates() {
    let mut photo = Document::from_depth_photo(&authored_png(None), None).unwrap();
    let png = output(DepthFormat::Png, 16, false);
    assert_eq!(
        read_png_codes(&photo.export_depth_photo(&png).unwrap()),
        SOURCE_PIXELS.concat()
    );
    photo
        .edit(&[json!({"op":ADJUST,"edit":{"action":"adjust","crop":[1,0,1,2]}})])
        .unwrap();
    let state = photo.photo_depth_state().unwrap();
    assert_eq!(state["crop"], json!([1, 0, 1, 2]));
    assert_eq!(
        read_png_codes(&photo.export_depth_photo(&png).unwrap()),
        [SOURCE_PIXELS[1], SOURCE_PIXELS[4]].concat()
    );
    for crop in [[1, 1, 3, 2], [u32::MAX, 0, 2, 1], [0, 0, 0, 1]] {
        assert!(
            photo
                .edit(&[json!({"op":ADJUST,"edit":{"action":"adjust","crop":crop}})])
                .is_err()
        );
    }
    assert_eq!(photo.photo_depth_state().unwrap(), state);
    let jpeg = output(DepthFormat::Jpeg, 8, false);
    let report = photo.depth_export_report(&jpeg).unwrap();
    assert_eq!(report["losses"].as_array().unwrap().len(), 3);
    assert!(
        photo
            .export_depth_photo(&jpeg)
            .unwrap_err()
            .contains("Transparency")
    );
    let jpeg = photo
        .export_depth_photo(&output(DepthFormat::Jpeg, 8, true))
        .unwrap();
    let source = Document::inspect_depth_source(&jpeg, None).unwrap();
    assert_eq!(source["input_depth"], 8);
    assert_eq!(source["color"]["profile"], "icc");
    assert_eq!(source["color"]["transfer"], "srgb");
}

fn authored_hdr() -> Vec<u8> {
    let mut bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\nPRIMARIES=0.64 0.33 0.30 0.60 0.15 0.06 0.3127 0.3290\n\n-Y 2 +X 3\n".to_vec();
    bytes.extend([
        128, 64, 32, 132, 64, 128, 32, 130, 128, 64, 24, 129, 128, 126, 110, 128, 60, 28, 70, 129,
        0, 0, 0, 0,
    ]);
    bytes
}

#[test]
fn hdr_tiff_keep_linear_intensity_and_sdr_requires_opt_in() {
    let mut photo = Document::from_depth_photo(&authored_hdr(), None).unwrap();
    assert_eq!(
        photo.photo_depth_state().unwrap()["linear_range"],
        json!([0.0, 8.0])
    );
    photo
        .edit(&[json!({"op":ADJUST,"edit":{"action":"adjust","exposure":1.0,"crop":[1,0,2,1]}})])
        .unwrap();
    assert_eq!(
        photo.photo_depth_state().unwrap()["linear_range"],
        json!([0.375, 4.0])
    );
    let tiff = output(DepthFormat::Tiff, 32, false);
    let encoded = photo.export_depth_photo(&tiff).unwrap();
    let decoded = formats::read(&encoded, Some(DepthFormat::Tiff)).unwrap();
    assert_eq!([decoded.width, decoded.height], [2, 1]);
    assert_eq!(decoded.depth, 32);
    assert_eq!(decoded.color.transfer, Transfer::LinearSrgb);
    assert_eq!(decoded.color.profile, Profile::Icc);
    assert_eq!(
        decoded.pixels,
        vec![[2.0, 4.0, 1.0, 1.0], [2.0, 1.0, 0.375, 1.0]]
    );

    let png = output(DepthFormat::Png, 16, false);
    let report = photo.depth_export_report(&png).unwrap();
    assert_eq!(report["peak_linear"], 4.0);
    assert_eq!(report["requires_allow_loss"], true);
    assert!(photo.export_depth_photo(&png).is_err());
    assert_eq!(
        read_png_codes(
            &photo
                .export_depth_photo(&output(DepthFormat::Png, 16, true))
                .unwrap()
        )[0],
        65_535,
    );
    let hdr = output(DepthFormat::Hdr, 32, true);
    let encoded = photo.export_depth_photo(&hdr).unwrap();
    assert_eq!(
        formats::read(&encoded, None).unwrap().pixels,
        decoded.pixels
    );
}

#[test]
fn failed_edit_and_conversion_undo_restore_original_linear_data_after_open() {
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root =
        Scratch(std::env::temp_dir().join(format!("liris-depth-{}-{stamp}", std::process::id())));
    std::fs::create_dir(&root.0).unwrap();
    let project = ProjectFile::new(root.0.join("precision.json"));
    let source = Document::from_depth_photo(&authored_png(None), None).unwrap();
    let png = output(DepthFormat::Png, 16, false);
    let original = source.export_depth_photo(&png).unwrap();
    let first = project.create(source).unwrap();
    let revision = first.revision;
    let convert = || {
        ProjectEdit::Batch(
            EditBatch::try_from(vec![
                json!({"op":ADJUST,"edit":{"action":"convert_to_eight"}}),
            ])
            .unwrap(),
        )
    };
    let change =
        vec![json!({"op":ADJUST,"edit":{"action":"adjust","exposure":1.0,"crop":[1,0,2,2]}})];
    let adjusted = project
        .update(
            Some(revision),
            ProjectEdit::Batch(EditBatch::try_from(change).unwrap()),
        )
        .unwrap();
    let adjusted_state = project
        .read()
        .unwrap()
        .document
        .photo_depth_state()
        .unwrap();
    assert_eq!(adjusted_state["exposure"], 1.0);
    let stale = project.update(Some(revision), convert()).unwrap_err();
    assert!(
        matches!(stale, ProjectError::Conflict{current_revision} if current_revision == adjusted.revision)
    );
    let deleted = ProjectEdit::Batch(
        EditBatch::try_from(vec![json!({"op":"delete","id":"source"})]).unwrap(),
    );
    assert!(
        project
            .update(Some(adjusted.revision), deleted)
            .unwrap_err()
            .to_string()
            .contains("convert to 8-bit")
    );
    assert_eq!(project.read().unwrap().revision, adjusted.revision);
    let converted = project.update(Some(adjusted.revision), convert()).unwrap();
    assert!(
        project
            .read()
            .unwrap()
            .document
            .photo_depth_state()
            .is_err()
    );
    let restored = project
        .update(Some(converted.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(
        restored.document.photo_depth_state().unwrap(),
        adjusted_state
    );
    project
        .update(Some(restored.revision), ProjectEdit::Undo)
        .unwrap();
    assert_eq!(
        project
            .read()
            .unwrap()
            .document
            .export_depth_photo(&png)
            .unwrap(),
        original
    );
}

#[test]
fn rejects_bad_profiles_nonfinite_tiff_and_truncated_or_overlarge_input() {
    let mut bad = profile::canonical(Transfer::Srgb);
    let signature = bad.windows(4).position(|bytes| bytes == b"rXYZ").unwrap();
    let colorant =
        u32::from_be_bytes(bad[signature + 4..signature + 8].try_into().unwrap()) as usize;
    bad[colorant + 8..colorant + 12].fill(0);
    assert!(
        Document::from_depth_photo(&authored_png(Some(bad)), None)
            .unwrap_err()
            .contains("ICC primaries")
    );
    let mut bad = authored_hdr();
    bad.pop();
    assert!(
        Document::from_depth_photo(&bad, None)
            .unwrap_err()
            .contains("truncated")
    );
    let bad = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1000 +X 1000\n";
    assert!(
        Document::from_depth_photo(bad, None)
            .unwrap_err()
            .contains("at most 750000 pixels")
    );
    let source = Document::from_depth_photo(&authored_hdr(), None).unwrap();
    let mut bad = source
        .export_depth_photo(&output(DepthFormat::Tiff, 32, false))
        .unwrap();
    // Find the strip offset in the emitted little-endian classic TIFF IFD.
    let offset = u32::from_le_bytes(bad[4..8].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes(bad[offset..offset + 2].try_into().unwrap()) as usize;
    let strip = bad[offset + 2..offset + 2 + 12 * count]
        .chunks_exact(12)
        .find(|record| record[..2] == 273_u16.to_le_bytes())
        .unwrap();
    let pixels = u32::from_le_bytes(strip[8..12].try_into().unwrap()) as usize;
    bad[pixels..pixels + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(
        Document::from_depth_photo(&bad, None)
            .unwrap_err()
            .contains("nonfinite")
    );
}

#[test]
fn rgbe_round_trips_representable_shadows() {
    let mut hdr = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 2\n".to_vec();
    hdr.extend([64, 128, 32, 103, 8, 45, 215, 1]);
    let samples = formats::read(&hdr, None).unwrap().pixels;
    let report = Document::inspect_depth_source(&hdr, None).unwrap();
    assert_eq!(report["sample_depth"], 8);
    assert_eq!(report["encoding"], "rgbe-shared-exponent");
    assert!(samples[1][0] > 0.0);
    let photo = Document::from_depth_photo(&hdr, None).unwrap();
    let round_trip = photo
        .export_depth_photo(&output(DepthFormat::Hdr, 32, true))
        .unwrap();
    assert_eq!(formats::read(&round_trip, None).unwrap().pixels, samples);
}
