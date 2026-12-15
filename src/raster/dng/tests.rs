use super::*;

fn short(endian: Endian, value: u16) -> [u8; 2] {
    match endian {
        Endian::Little => value.to_le_bytes(),
        Endian::Big => value.to_be_bytes(),
    }
}

fn long(endian: Endian, value: u32) -> [u8; 4] {
    match endian {
        Endian::Little => value.to_le_bytes(),
        Endian::Big => value.to_be_bytes(),
    }
}

fn fixture(endian: Endian, pattern: Option<[u8; 4]>, levels: [u16; 3]) -> Vec<u8> {
    let (width, height) = (4u16, 4u16);
    let samples = if pattern.is_some() { 1 } else { 3 };
    let shorts = |values: &[u16]| {
        values
            .iter()
            .flat_map(|&value| short(endian, value))
            .collect::<Vec<_>>()
    };
    let longs = |values: &[u32]| {
        values
            .iter()
            .flat_map(|&value| long(endian, value))
            .collect::<Vec<_>>()
    };
    let mut fields = vec![
        (256, 3, 1, shorts(&[width])),
        (257, 3, 1, shorts(&[height])),
        (258, 3, samples, shorts(&vec![16; samples as usize])),
        (259, 3, 1, shorts(&[1])),
        (
            262,
            3,
            1,
            shorts(&[if pattern.is_some() { 32803 } else { 34892 }]),
        ),
        (266, 3, 1, shorts(&[1])),
        (273, 4, 2, longs(&[0, 0])),
        (277, 3, 1, shorts(&[samples as u16])),
        (278, 3, 1, shorts(&[2])),
        (279, 4, 2, longs(&[u32::from(width) * samples * 4; 2])),
        (50706, 1, 4, vec![1, 4, 0, 0]),
        (50714, 3, samples, shorts(&vec![100; samples as usize])),
        (50717, 3, samples, shorts(&vec![10100; samples as usize])),
        (
            50721,
            10,
            9,
            longs(&[1, 1, 0, 1, 0, 1, 0, 1, 1, 1, 0, 1, 0, 1, 0, 1, 1, 1]),
        ),
        (50728, 5, 3, longs(&[1, 1, 1, 1, 1, 1])),
    ];
    if let Some(pattern) = pattern {
        fields.extend([
            (33421, 3, 2, shorts(&[2, 2])),
            (33422, 1, 4, pattern.to_vec()),
        ]);
    }
    fields.sort_unstable_by_key(|field| field.0);
    let mut file = match endian {
        Endian::Little => b"II".to_vec(),
        Endian::Big => b"MM".to_vec(),
    };
    file.extend(short(endian, 42));
    file.extend(long(endian, 8));
    file.extend(short(endian, fields.len() as u16));
    file.resize(14 + fields.len() * 12, 0);
    let mut strip_pointer = 0;
    for (index, (tag, kind, count, data)) in fields.into_iter().enumerate() {
        let start = 10 + 12 * index;
        file[start..start + 2].copy_from_slice(&short(endian, tag));
        file[start + 2..start + 4].copy_from_slice(&short(endian, kind));
        file[start + 4..start + 8].copy_from_slice(&long(endian, count));
        if data.len() <= 4 {
            file[start + 8..start + 8 + data.len()].copy_from_slice(&data);
        } else {
            let offset = file.len();
            file[start + 8..start + 12].copy_from_slice(&long(endian, offset as u32));
            file.extend(data);
            if tag == 273 {
                strip_pointer = offset;
            }
        }
    }
    for strip in 0..2 {
        let offset = file.len();
        file[strip_pointer + strip * 4..strip_pointer + (strip + 1) * 4]
            .copy_from_slice(&long(endian, offset as u32));
        for y in strip as u32 * 2..strip as u32 * 2 + 2 {
            for x in 0..u32::from(width) {
                if let Some(pattern) = pattern {
                    file.extend(short(endian, levels[pattern[site(x, y)] as usize]));
                } else {
                    file.extend(shorts(&levels));
                }
            }
        }
    }
    file
}

fn tag(file: &[u8], target: u16) -> usize {
    let count = Endian::Little.short(&file[8..]);
    (0..usize::from(count))
        .map(|index| 10 + 12 * index)
        .find(|&offset| Endian::Little.short(&file[offset..]) == target)
        .unwrap()
}

#[test]
fn linear_exposure_and_bayer_patterns_use_same_linear_gray() {
    for endian in [Endian::Little, Endian::Big] {
        for pattern in [
            None,
            Some([0, 1, 1, 2]),
            Some([2, 1, 1, 0]),
            Some([1, 0, 2, 1]),
            Some([1, 2, 0, 1]),
        ] {
            let input = fixture(endian, pattern, [1900; 3]);
            assert_eq!(inspect(&input).unwrap(), (4, 4));
            for (exposure, expected) in [(0.0, 118u8), (1.0, 162), (-1.0, 85)] {
                let pixels = develop(&input, exposure, 6500, 0.0).unwrap();
                assert_eq!(pixels.len(), 64);
                for pixel in pixels.chunks_exact(4) {
                    assert_eq!(pixel[3], 255);
                    assert!(
                        pixel[..3].iter().all(|value| value.abs_diff(expected) <= 1),
                        "{pixel:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn all_bayer_layouts_recover_color_at_edges_and_across_strips() {
    let linear = develop(
        &fixture(Endian::Little, None, [3500, 1800, 800]),
        0.0,
        6500,
        0.0,
    )
    .unwrap();
    for pattern in [[0, 1, 1, 2], [2, 1, 1, 0], [1, 0, 2, 1], [1, 2, 0, 1]] {
        let bayer = develop(
            &fixture(Endian::Little, Some(pattern), [3500, 1800, 800]),
            0.0,
            6500,
            0.0,
        )
        .unwrap();
        assert_eq!(bayer, linear);
    }
    assert_ne!(linear[0], linear[2]);
}

#[test]
fn rgba_controls_keep_alpha_with_exact_neutral() {
    let original = [118, 118, 118, 37, 27, 96, 231, 0];
    let mut pixels = original;
    adjust_rgba(&mut pixels, 0.0, 6500, 0.0).unwrap();
    assert_eq!(pixels, original);
    adjust_rgba(&mut pixels, 1.0, 6500, 0.0).unwrap();
    assert!(pixels[..3].iter().all(|v| v.abs_diff(162) <= 1));
    assert_eq!([pixels[3], pixels[7]], [37, 0]);
    let mut warm = original;
    let mut cool = original;
    adjust_rgba(&mut warm, 0.0, 9000, 0.0).unwrap();
    adjust_rgba(&mut cool, 0.0, 4000, 0.0).unwrap();
    assert!(warm[0] > warm[2] && warm[0] > original[0]);
    assert!(cool[2] > cool[0] && cool[2] > original[2]);
    let mut magenta = original;
    adjust_rgba(&mut magenta, 0.0, 6500, 60.0).unwrap();
    assert!(magenta[0] > original[0] && magenta[1] == original[1] && magenta[2] > original[2]);
    assert!(adjust_rgba(&mut pixels, f64::NAN, 6500, 0.0).is_err());
    assert!(adjust_rgba(&mut pixels, 0.0, 0, 0.0).is_err());
    assert!(adjust_rgba(&mut pixels, 0.0, 6500, 151.0).is_err());
    assert!(adjust_rgba(&mut pixels[..7], 0.0, 6500, 0.0).is_err());
}

#[test]
fn rejects_truncated_overlapping_malformed_and_non_dng_metadata() {
    let original = fixture(Endian::Little, None, [1900; 3]);
    for len in [0, 7, 15, original.len() - 1] {
        assert!(inspect(&original[..len]).is_err());
    }
    let offsets = tag(&original, 273);
    let data = Endian::Little.long(&original[offsets + 8..]) as usize;
    let mut broken = original.clone();
    let first = Endian::Little.long(&broken[data..]);
    broken[data + 4..data + 8].copy_from_slice(&first.to_le_bytes());
    assert!(inspect(&broken).unwrap_err().contains("Overlapping"));
    broken = original.clone();
    broken[data..data + 4].copy_from_slice(&8u32.to_le_bytes());
    assert!(
        inspect(&broken)
            .unwrap_err()
            .contains("overlaps TIFF metadata")
    );
    broken = original.clone();
    let version = tag(&broken, 50706);
    broken[version..version + 2].copy_from_slice(&272u16.to_le_bytes());
    assert!(
        inspect(&broken)
            .unwrap_err()
            .contains("Missing DNG tag 50706")
    );
    broken = original.clone();
    broken[version..version + 2].copy_from_slice(&256u16.to_le_bytes());
    assert!(inspect(&broken).unwrap_err().contains("Duplicate"));
    broken = original.clone();
    let matrix = tag(&broken, 50721);
    let offset = Endian::Little.long(&broken[matrix + 8..]) as usize;
    broken[offset..offset + 4].fill(0);
    assert!(inspect(&broken).unwrap_err().contains("color matrix"));
    broken = original.clone();
    let bits = tag(&broken, 258);
    broken[bits + 4..bits + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(inspect(&broken).is_err());
    assert!(
        inspect(&vec![0; MAX_BYTES + 1])
            .unwrap_err()
            .contains("16 MiB")
    );
}

#[test]
fn malformed_bytes_fail_without_panicking() {
    for pattern in [None, Some([2, 1, 1, 0])] {
        let original = fixture(Endian::Little, pattern, [4000, 1800, 900]);
        for offset in 0..original.len() {
            let mut damaged = original.clone();
            damaged[offset] ^= 255;
            if inspect(&damaged).is_ok() {
                assert_eq!(develop(&damaged, 0.0, 6500, 0.0).unwrap().len(), 64);
            }
        }
    }
}

#[test]
fn rejects_unsupported_fill_order_row_layout_and_bits_type() {
    let mut input = fixture(Endian::Little, Some([0, 1, 1, 2]), [1900; 3]);
    let fill_order = tag(&input, 266);
    input[fill_order + 8..fill_order + 10].copy_from_slice(&2u16.to_le_bytes());
    assert!(inspect(&input).unwrap_err().contains("266"));
    input[fill_order + 8..fill_order + 10].copy_from_slice(&1u16.to_le_bytes());
    let bits = tag(&input, 258);
    input[bits + 2..bits + 4].copy_from_slice(&4u16.to_le_bytes());
    assert!(inspect(&input).unwrap_err().contains("258"));

    for unsupported in [50974u16, 50975u16] {
        let mut input = fixture(Endian::Little, None, [1900; 3]);
        let optional_black = tag(&input, 50714);
        input[optional_black..optional_black + 2].copy_from_slice(&unsupported.to_le_bytes());
        assert!(
            inspect(&input)
                .unwrap_err()
                .contains(&unsupported.to_string())
        );
    }
}

#[test]
fn daylight_white_balance_is_continuous_and_bounded() {
    for boundary in [4000, 7000, 25_000] {
        let before = color::controls(0.0, boundary - 1, 0.0).unwrap();
        let after = color::controls(0.0, boundary + 1, 0.0).unwrap();
        for (a, b) in before.into_iter().zip(after) {
            assert!((a - b).abs() <= 0.002 * a, "{boundary}: {a} vs {b}");
        }
    }
    for temperature in 2000..=50_000 {
        for tint in [-150.0, 0.0, 150.0] {
            let gains = color::controls(0.0, temperature, tint).unwrap();
            assert!(gains.iter().all(|gain| (1.0..=16.0).contains(gain)));
        }
    }
    for (temperature, tint, expected) in [
        (4200, 0.0, [115u8, 137, 176]),
        (8000, 0.0, [136, 129, 119]),
        (6500, 35.0, [128, 120, 128]),
    ] {
        let gains = color::controls(0.0, temperature, tint).unwrap();
        let patch = gains.map(|gain| color::srgb_encode(0.18 * gain));
        for (actual, target) in patch.into_iter().zip(expected) {
            assert!(
                actual.abs_diff(target) <= 5,
                "{temperature}/{tint}: {patch:?}"
            );
        }
    }
}
