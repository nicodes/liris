use serde_json::json;

use super::*;
use crate::raster::decode_rgba;

fn long(value: usize, version: PhotoshopFormat) -> Vec<u8> {
    match version {
        PhotoshopFormat::Psd => (value as u32).to_be_bytes().to_vec(),
        PhotoshopFormat::Psb => (value as u64).to_be_bytes().to_vec(),
    }
}

fn raw(samples: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0, 0];
    bytes.extend_from_slice(samples);
    bytes
}

fn header(format: PhotoshopFormat, channels: u16) -> Vec<u8> {
    let mut bytes = b"8BPS".to_vec();
    bytes.extend(format.version().to_be_bytes());
    bytes.extend([0; 6]);
    bytes.extend(channels.to_be_bytes());
    bytes.extend(5u32.to_be_bytes());
    bytes.extend(7u32.to_be_bytes());
    bytes.extend([0, 8, 0, 3]);
    bytes.extend([0; 8]);
    bytes
}

fn fixture(format: PhotoshopFormat) -> Vec<u8> {
    // Deliberately use an arbitrary plane order, a non-square layer and
    // a disabled relative mask that covers only part of the layer.
    let mut records = (-2i16).to_be_bytes().to_vec();
    let mut channel_data = Vec::new();
    let mut rle_red = vec![0, 1];
    let row_lengths = [2u16, 4];
    for count in row_lengths {
        if format == PhotoshopFormat::Psb {
            rle_red.extend(u32::from(count).to_be_bytes());
        } else {
            rle_red.extend(count.to_be_bytes());
        }
    }
    rle_red.extend([254, 10, 2, 40, 50, 60]);
    layer(
        format,
        &mut records,
        &mut channel_data,
        [0, 0, 5, 7],
        &[
            (0, raw(&[210; 35])),
            (1, raw(&[160; 35])),
            (2, raw(&[120; 35])),
        ],
        false,
    );
    layer(
        format,
        &mut records,
        &mut channel_data,
        [1, -1, 3, 2],
        &[
            (-2, raw(&[64, 0])),
            (2, raw(&[84, 85, 86, 87, 88, 89])),
            (-1, raw(&[0, 28, 255, 128, 200, 1])),
            (0, rle_red),
            (1, raw(&[1, 2, 3, 4, 5, 6])),
        ],
        true,
    );
    records.extend(channel_data);
    if records.len() % 2 == 1 {
        records.push(0);
    }
    let mut layer_section = long(records.len(), format);
    layer_section.extend(records);
    layer_section.extend(14u32.to_be_bytes());
    layer_section.extend([0, 0, 255, 255, 0, 0, 0, 0, 0, 0, 0, 50, 128, 0]);
    let mut bytes = header(format, 4);
    bytes.extend(long(layer_section.len(), format));
    bytes.extend(layer_section);
    // A bogus all-transparent preview must never replace editable layers.
    bytes.extend(raw(&[0; 140]));
    bytes
}

fn layer(
    format: PhotoshopFormat,
    records: &mut Vec<u8>,
    channel_data: &mut Vec<u8>,
    bounds: [i32; 4],
    channels: &[(i16, Vec<u8>)],
    top: bool,
) {
    for coord in bounds {
        records.extend(coord.to_be_bytes());
    }
    records.extend((channels.len() as u16).to_be_bytes());
    for (id, payload) in channels {
        records.extend(id.to_be_bytes());
        records.extend(long(payload.len(), format));
        channel_data.extend_from_slice(payload);
    }
    let mut extra = Vec::new();
    if top {
        records.extend(b"8BIMmul ");
        records.extend([128, 0, 8, 0]);
        extra.extend(20u32.to_be_bytes());
        for coord in [0i32, 1, 1, 3] {
            extra.extend(coord.to_be_bytes());
        }
        extra.extend([255, 3, 0, 0]);
        extra.extend(8u32.to_be_bytes());
        extra.extend([0, 0, 255, 255, 0, 0, 255, 255]);
        extra.extend([3, b'F', b'o', b'g']);
        let utf16 = "Fog 雪 🏔".encode_utf16().collect::<Vec<_>>();
        extra.extend(b"8BIMluni");
        extra.extend((4u32 + utf16.len() as u32 * 2).to_be_bytes());
        extra.extend((utf16.len() as u32).to_be_bytes());
        for unit in utf16 {
            extra.extend(unit.to_be_bytes());
        }
    } else {
        records.extend(b"8BIMnorm");
        records.extend([255, 0, 10, 0]);
        extra.extend([0; 8]);
        extra.extend([4, b'C', b'a', b'f', 0x8e, 0, 0, 0]);
        extra.extend(b"8BIMlspf");
        extra.extend(4u32.to_be_bytes());
        extra.extend(0x8000_0000u32.to_be_bytes());
    }
    records.extend((extra.len() as u32).to_be_bytes());
    records.extend(extra);
}

#[test]
fn accepts_independent_non_square_psd_and_psb_with_channel_order_and_editable_masks() {
    for format in [PhotoshopFormat::Psd, PhotoshopFormat::Psb] {
        let mut doc = Document::from_photoshop(&fixture(format), format).unwrap();
        let state = doc.inspect();
        assert_eq!(state["width"], 7.0);
        assert_eq!(state["height"], 5.0);
        let back = &state["layers"][0];
        assert_eq!(back["name"], "Café");
        assert_eq!(back["visible"], false);
        assert_eq!(back["locked"], true);
        let front = &state["layers"][1];
        assert_eq!(front["name"], "Fog 雪 🏔");
        assert_eq!(front["x"], -1.0);
        assert_eq!(front["y"], 1.0);
        assert_eq!(front["width"], 3.0);
        assert_eq!(front["height"], 2.0);
        assert_eq!(front["blend"], "multiply");
        assert_eq!(front["opacity"], 128.0 / 255.0);
        assert_eq!(front["raster"]["mask"]["enabled"], false);
        let raster = doc.layers[1].raster.as_ref().unwrap();
        let (_, _, rgba) = decode_rgba(doc.asset_png(&raster.asset).unwrap(), true).unwrap();
        assert_eq!(
            rgba,
            [
                10, 1, 84, 0, 10, 2, 85, 28, 10, 3, 86, 255, 40, 4, 87, 128, 50, 5, 88, 200, 60, 6,
                89, 1
            ]
        );
        let mask = raster.mask.as_ref().unwrap();
        let (_, _, rgba) = decode_rgba(doc.asset_png(&mask.asset).unwrap(), true).unwrap();
        assert_eq!(
            rgba.chunks_exact(4)
                .map(|pixel| pixel[3])
                .collect::<Vec<_>>(),
            [255, 64, 0, 255, 255, 255]
        );

        let without_mask = doc.render_png(None, 1, None).unwrap();
        doc.edit(&[json!({"op":"set_mask","id":"layer-2","enabled":true})])
            .unwrap();
        let native = doc.render_png(None, 1, None).unwrap();
        assert_ne!(native, without_mask);
        for target in [PhotoshopFormat::Psd, PhotoshopFormat::Psb] {
            let export = doc.export_photoshop(target).unwrap();
            assert_eq!(
                export[..6],
                [b'8', b'B', b'P', b'S', 0, target.version() as u8]
            );
            assert_eq!(doc.export_photoshop(target).unwrap(), export);
            let replay = Document::from_photoshop(&export, target).unwrap();
            assert_eq!(replay.inspect(), doc.inspect());
            assert_eq!(replay.render_png(None, 1, None).unwrap(), native);
            assert_eq!(replay.export_photoshop(target).unwrap(), export);
        }
    }
}

#[test]
fn imports_a_flat_rgb_preview_only_when_there_are_no_layer_records() {
    let format = PhotoshopFormat::Psd;
    let mut bytes = header(format, 3);
    bytes.extend([0; 4]);
    bytes.extend(raw(&[255; 105]));
    let document = Document::from_photoshop(&bytes, format).unwrap();
    assert_eq!(document.layers.len(), 1);
    let image = document.layers[0].raster.as_ref().unwrap();
    let (_, _, rgba) = decode_rgba(document.asset_png(&image.asset).unwrap(), true).unwrap();
    assert_eq!(rgba, [255; 140]);

    let mut bytes = header(format, 4);
    bytes.extend([0; 4]);
    let matte = [[147; 35], [182; 35], [231; 35], [128; 35]].concat();
    bytes.extend(raw(&matte));
    let document = Document::from_photoshop(&bytes, format).unwrap();
    let image = document.layers[0].raster.as_ref().unwrap();
    let (_, _, rgba) = decode_rgba(document.asset_png(&image.asset).unwrap(), true).unwrap();
    assert_eq!(rgba, [40, 110, 207, 128].repeat(35));
}

#[test]
fn refuses_truncation_bogus_lengths_unsupported_features_and_large_decoded_stacks() {
    let format = PhotoshopFormat::Psb;
    let bytes = fixture(format);
    for end in 0..bytes.len() {
        assert!(
            Document::from_photoshop(&bytes[..end], format).is_err(),
            "prefix {end}"
        );
    }
    let mut invalid = bytes.clone();
    invalid[34..42].copy_from_slice(&u64::MAX.to_be_bytes());
    assert!(Document::from_photoshop(&invalid, format).is_err());
    let mut invalid = bytes.clone();
    invalid[22..24].copy_from_slice(&16u16.to_be_bytes());
    assert!(
        Document::from_photoshop(&invalid, format)
            .unwrap_err()
            .contains("8-bit RGB")
    );
    let mut invalid = bytes.clone();
    let unicode = invalid.windows(4).position(|part| part == b"luni").unwrap();
    invalid[unicode..unicode + 4].copy_from_slice(b"TySh");
    assert!(
        Document::from_photoshop(&invalid, format)
            .unwrap_err()
            .contains("TySh")
    );

    let mut invalid = bytes.clone();
    invalid[50..52].copy_from_slice(&129i16.to_be_bytes());
    assert!(
        Document::from_photoshop(&invalid, format)
            .unwrap_err()
            .contains("count")
    );
    // Top layer and its same-footprint mask exceed the charge in records.
    let top_blend = bytes
        .windows(8)
        .position(|part| part == b"8BIMmul ")
        .unwrap();
    let top_end = top_blend - 50 - 18 + 8;
    invalid = bytes.clone();
    invalid[top_end..top_end + 4].copy_from_slice(&2201i32.to_be_bytes());
    invalid[top_end + 4..top_end + 8].copy_from_slice(&3999i32.to_be_bytes());
    assert!(
        Document::from_photoshop(&invalid, format)
            .unwrap_err()
            .contains("pixel budget")
    );
}

#[test]
fn export_refuses_unrepresentable_content_and_checks_cancellation() {
    let format = PhotoshopFormat::Psd;
    let mut doc = Document::from_photoshop(&fixture(format), format).unwrap();
    assert!(
        doc.export_photoshop_cancellable(format, || true)
            .unwrap_err()
            .contains("cancelled")
    );
    doc.edit(&[json!({"op":"set_mask","id":"layer-2","density":0.5})])
        .unwrap();
    assert!(
        doc.export_photoshop(format)
            .unwrap_err()
            .contains("mask density")
    );
    let mut doc = Document::from_photoshop(&fixture(format), format).unwrap();
    doc.edit(&[json!({"op":"move","id":"layer-2","x":0.5,"y":4.0})])
        .unwrap();
    assert!(
        doc.export_photoshop(format)
            .unwrap_err()
            .contains("whole-pixel")
    );
    let mut doc = Document::from_photoshop(&fixture(format), format).unwrap();
    doc.edit(&[
        json!({"op":"set","id":"layer-1","locked":false}),
        json!({"op":"group","id":"folder","members":["layer-1","layer-2"]}),
    ])
    .unwrap();
    assert!(doc.export_photoshop(format).unwrap_err().contains("groups"));
}
