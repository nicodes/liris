use super::atom::{Atom, atoms, one, only, optional, u16_at, u32_at};

/// Restrict the optional decoder to regular, self-contained ISO media files.
pub(crate) fn check_local_codec_container(bytes: &[u8], video: bool) -> Result<(), String> {
    let top = atoms(bytes, 0)?;
    only(
        &top,
        &[*b"ftyp", *b"moov", *b"mdat", *b"wide", *b"free", *b"skip"],
    )?;
    let brand = one(&top, b"ftyp")?;
    if brand.bytes.len() < 8 || !brand.bytes.len().is_multiple_of(4) {
        return Err("invalid MP4 or QuickTime file type".into());
    }
    if !top
        .iter()
        .any(|atom| atom.kind == *b"mdat" && !atom.bytes.is_empty())
    {
        return Err("compressed movie requires local media data".into());
    }
    let movie = children(one(&top, b"moov")?)?;
    only(
        &movie,
        &[*b"mvhd", *b"trak", *b"udta", *b"meta", *b"free", *b"skip"],
    )?;
    let tracks: Vec<_> = movie.iter().filter(|a| a.kind == *b"trak").collect();
    if tracks.is_empty() || tracks.len() > if video { 2 } else { 1 } {
        return Err("unsupported compressed media track count".into());
    }
    let mut h264 = false;
    for track in tracks {
        let track = children(*track)?;
        if let Some(edit) = optional(&track, b"edts")? {
            let edit = children(edit)?;
            let list = one(&edit, b"elst")?.bytes;
            let version = u32_at(list, 0)?;
            let valid = match version {
                0 if list.len() == 20 => {
                    u32_at(list, 12)? <= i32::MAX as u32 && u32_at(list, 16)? == 1 << 16
                }
                0x0100_0000 if list.len() == 28 => list[16] < 128 && u32_at(list, 24)? == 1 << 16,
                _ => false,
            };
            if u32_at(list, 4)? != 1 || !valid {
                return Err(
                    "compressed media supports one continuous, unit-rate edit per track".into(),
                );
            }
        }
        let media = children(one(&track, b"mdia")?)?;
        let info = children(one(&media, b"minf")?)?;
        let data = children(one(&info, b"dinf")?)?;
        let refs = one(&data, b"dref")?.bytes;
        if u32_at(refs, 0)? != 0 || u32_at(refs, 4)? != 1 {
            return Err("compressed media requires one local data reference per track".into());
        }
        let refs = atoms(&refs[8..], 0)?;
        if refs.len() != 1 || refs[0].kind != *b"url " || refs[0].bytes != [0, 0, 0, 1] {
            return Err("compressed media cannot use an external data reference".into());
        }
        let table = children(one(&info, b"stbl")?)?;
        let desc = one(&table, b"stsd")?.bytes;
        if u32_at(desc, 0)? != 0 || u32_at(desc, 4)? != 1 {
            return Err("compressed media requires one sample description per track".into());
        }
        let entries = atoms(&desc[8..], 0)?;
        if entries.len() != 1 || u16_at(entries[0].bytes, 6)? != 1 {
            return Err("invalid compressed media data reference index".into());
        }
        let codec = entries[0].kind;
        if !(codec == *b"mp4a" || video && matches!(&codec, b"avc1" | b"avc3")) {
            return Err("expected an H.264 or AAC track in the compressed media file".into());
        }
        h264 |= matches!(&codec, b"avc1" | b"avc3");
    }
    if video && !h264 {
        return Err("compressed movie has no H.264 picture".into());
    }
    Ok(())
}

fn children(atom: Atom<'_>) -> Result<Vec<Atom<'_>>, String> {
    atoms(atom.bytes, atom.payload_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        [
            (payload.len() as u32 + 8).to_be_bytes().as_slice(),
            kind,
            payload,
        ]
        .concat()
    }

    fn audio_file(local: bool) -> Vec<u8> {
        let reference = atom(b"url ", &[0, 0, 0, u8::from(local)]);
        let dref = atom(
            b"dref",
            &[&[0, 0, 0, 0, 0, 0, 0, 1], reference.as_slice()].concat(),
        );
        let sample = atom(b"mp4a", &[0, 0, 0, 0, 0, 0, 0, 1]);
        let stsd = atom(
            b"stsd",
            &[&[0, 0, 0, 0, 0, 0, 0, 1], sample.as_slice()].concat(),
        );
        let info = atom(
            b"minf",
            &[atom(b"dinf", &dref), atom(b"stbl", &stsd)].concat(),
        );
        let track = atom(b"trak", &atom(b"mdia", &info));
        [
            atom(b"ftyp", b"isom\0\0\0\0"),
            atom(b"moov", &track),
            atom(b"mdat", &[0]),
        ]
        .concat()
    }

    #[test]
    fn accepts_only_regular_self_contained_codec_inputs() {
        assert!(check_local_codec_container(&audio_file(true), false).is_ok());
        assert!(
            check_local_codec_container(&audio_file(true), true)
                .unwrap_err()
                .contains("H.264")
        );
        assert!(
            check_local_codec_container(&audio_file(false), false)
                .unwrap_err()
                .contains("external data reference")
        );
        let mut fragmented = audio_file(true);
        fragmented.extend(atom(b"moof", &[]));
        assert!(
            check_local_codec_container(&fragmented, false)
                .unwrap_err()
                .contains("moof")
        );
    }
}
