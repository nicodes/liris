// Minimal static TrueType font drawn for these tests. A and B are distinct
// blocks with different advances, plus a space and the required missing glyph.
pub fn synthetic_ttf() -> Vec<u8> {
    synthetic_ttf_with_permissions(None)
}

pub fn synthetic_ttf_with_permissions(fs_type: Option<u16>) -> Vec<u8> {
    make_ttf(fs_type, false)
}

// Width variation on A adds 100 font units to the two right contour
// points and the right phantom point at the maximum axis location.
pub fn synthetic_variable_ttf() -> Vec<u8> {
    make_ttf(None, true)
}

fn make_ttf(fs_type: Option<u16>, variable: bool) -> Vec<u8> {
    fn words(values: &[u16]) -> Vec<u8> {
        values
            .iter()
            .flat_map(|value| value.to_be_bytes())
            .collect()
    }
    fn checksum(bytes: &[u8]) -> u32 {
        bytes.chunks(4).fold(0u32, |sum, chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            sum.wrapping_add(u32::from_be_bytes(word))
        })
    }
    fn rectangle(width: u16, height: u16) -> Vec<u8> {
        let mut glyph = words(&[1, 0, 0, width, height, 3, 0]);
        glyph.extend([1; 4]); // Four on-curve points with signed 16-bit deltas.
        glyph.extend(words(&[0, 0, width, 0]));
        glyph.extend(words(&[0, height, 0, 0u16.wrapping_sub(height)]));
        glyph
    }

    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&[0x5f, 0x0f, 0x3c, 0xf5]);
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[40..44].copy_from_slice(&words(&[600, 700]));
    head[46..48].copy_from_slice(&8u16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[..12].copy_from_slice(&words(&[1, 0, 800, 0u16.wrapping_sub(200), 0, 800]));
    hhea[34..36].copy_from_slice(&4u16.to_be_bytes());
    let mut maxp = words(&[1, 0, 4, 4, 1]);
    maxp.resize(32, 0);
    let hmtx = words(&[600, 0, 300, 0, 500, 0, 800, 0]);

    let first = rectangle(400, 700);
    let second = rectangle(600, 450);
    let loca = words(&[
        0,
        0,
        0,
        (first.len() / 2) as u16,
        ((first.len() + second.len()) / 2) as u16,
    ]);
    let glyf = [first, second].concat();
    // Microsoft Unicode BMP cmap, three segments including the sentinel.
    let cmap = words(&[
        0,
        1,
        3,
        1,
        0,
        12,
        4,
        40,
        0,
        6,
        4,
        1,
        2,
        0x20,
        0x42,
        0xffff,
        0,
        0x20,
        0x41,
        0xffff,
        1u16.wrapping_sub(0x20),
        2u16.wrapping_sub(0x41),
        1,
        0,
        0,
        0,
    ]);
    let family: Vec<u16> = "Liris Fixture".encode_utf16().collect();
    let style: Vec<u16> = "Regular".encode_utf16().collect();
    let family_len = (family.len() * 2) as u16;
    let mut name = words(&[
        0,
        2,
        30,
        3,
        1,
        0x0409,
        1,
        family_len,
        0,
        3,
        1,
        0x0409,
        2,
        (style.len() * 2) as u16,
        family_len,
    ]);
    name.extend(words(&family));
    name.extend(words(&style));
    let mut tables = vec![
        (b"cmap", cmap),
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
        (b"name", name),
    ];
    if let Some(fs_type) = fs_type {
        let mut os2 = vec![0; 96];
        os2[..10].copy_from_slice(&words(&[4, 600, 400, 5, fs_type]));
        os2[62..78].copy_from_slice(&words(&[
            1 << 6,
            0x20,
            0x42,
            800,
            0u16.wrapping_sub(200),
            0,
            800,
            200,
        ]));
        tables.insert(0, (b"OS/2", os2));
    }
    if variable {
        let mut fvar = words(&[1, 0, 16, 2, 1, 20, 0, 8]);
        fvar.extend_from_slice(b"wdth");
        fvar.extend(words(&[50, 0, 100, 0, 150, 0, 0, 256]));
        let mut gvar = words(&[
            1, 0, // version
            1, 0, // axis count, shared tuple count
            0, 30, // shared tuple offset
            4, 0, // glyph count, short offsets
            0, 30, // glyph variation data offset
            0, 0, 0, 10, 10, // per-glyph offsets divided by two
            1, 10, // one tuple, data offset
            10, 0x8000, 0x4000, // tuple bytes and embedded +1.0 peak
        ]);
        gvar.extend([7, 0, 0, 100, 100, 0, 100, 0, 0, 0x87]);
        tables.extend([(b"fvar", fvar), (b"gvar", gvar)]);
        tables.sort_by_key(|(tag, _)| *tag);
    }
    let count = tables.len() as u16;
    let mut font = words(&[1, 0, count, 128, 3, (count - 8) * 16]);
    font.resize(12 + tables.len() * 16, 0);
    let mut head_offset = 0;
    for (index, (tag, table)) in tables.into_iter().enumerate() {
        let offset = font.len();
        let record = 12 + index * 16;
        font[record..record + 4].copy_from_slice(tag);
        font[record + 4..record + 8].copy_from_slice(&checksum(&table).to_be_bytes());
        font[record + 8..record + 12].copy_from_slice(&(offset as u32).to_be_bytes());
        font[record + 12..record + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
        font.extend_from_slice(&table);
        font.resize(font.len().next_multiple_of(4), 0);
        if tag == b"head" {
            head_offset = offset;
        }
    }
    let adjust = 0xb1b0_afbau32.wrapping_sub(checksum(&font));
    font[head_offset + 8..head_offset + 12].copy_from_slice(&adjust.to_be_bytes());
    font
}
