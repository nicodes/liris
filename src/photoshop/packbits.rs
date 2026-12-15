use super::{PhotoshopFormat, Size, check_cancelled, read::Reader};

// PackBits packets are confined to one row. Control byte -128 is a no-op.
fn decode_row(row: &mut [u8], encoded: &[u8]) -> Result<(), String> {
    let mut data = Reader::new(encoded);
    let mut written = 0;
    while !data.is_empty() {
        let control = data.u8()? as i8;
        if control == -128 {
            continue;
        }
        let count = if control < 0 {
            (1 - i16::from(control)) as usize
        } else {
            control as usize + 1
        };
        let end = written + count;
        let output = row
            .get_mut(written..end)
            .ok_or("Photoshop PackBits row expands past its expected width")?;
        if control < 0 {
            output.fill(data.u8()?);
        } else {
            output.copy_from_slice(data.take(count)?);
        }
        written = end;
    }
    if written != row.len() {
        return Err("Photoshop PackBits row is shorter than its expected width".into());
    }
    Ok(())
}

pub(super) fn decode(
    reader: &mut Reader<'_>,
    size: Size,
    channels: usize,
    format: PhotoshopFormat,
) -> Result<Vec<u8>, String> {
    let method = reader.u16()?;
    let width = size.width as usize;
    let rows = size.height as usize * channels;
    match method {
        0 => Ok(reader.take(width * rows)?.to_vec()),
        1 => {
            let mut table =
                reader.section(rows * if format == PhotoshopFormat::Psb { 4 } else { 2 })?;
            let mut output = vec![0; width * rows];
            for row in output.chunks_exact_mut(width) {
                let len = match format {
                    PhotoshopFormat::Psd => usize::from(table.u16()?),
                    PhotoshopFormat::Psb => table.size32()?,
                };
                decode_row(row, reader.take(len)?)?;
            }
            Ok(output)
        }
        _ => Err(format!(
            "unsupported Photoshop channel compression {method}; use Raw or PackBits RLE"
        )),
    }
}

fn run_length(row: &[u8]) -> usize {
    row.iter()
        .take(128)
        .take_while(|&&value| value == row[0])
        .count()
}

fn encode_row(mut row: &[u8], output: &mut Vec<u8>) {
    while !row.is_empty() {
        let run = run_length(row);
        if run >= 3 {
            output.push((1_i16 - run as i16) as u8);
            output.push(row[0]);
            row = &row[run..];
            continue;
        }
        let mut count = run;
        while count < row.len().min(128) && run_length(&row[count..]) < 3 {
            count += 1;
        }
        output.push((count - 1) as u8);
        output.extend_from_slice(&row[..count]);
        row = &row[count..];
    }
}

pub(super) fn encode(
    planes: &[&[u8]],
    size: Size,
    format: PhotoshopFormat,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Vec<u8>, String> {
    let table_bytes =
        planes.len() * size.height as usize * if format == PhotoshopFormat::Psb { 4 } else { 2 };
    let raw_bytes = planes.len() * size.pixels();
    if table_bytes < raw_bytes {
        let mut table = Vec::with_capacity(2 + table_bytes);
        let mut packed = Vec::new();
        table.extend(1u16.to_be_bytes());
        'pack: for plane in planes {
            for row in plane.chunks_exact(size.width as usize) {
                check_cancelled(cancelled)?;
                let before = packed.len();
                encode_row(row, &mut packed);
                let len = packed.len() - before;
                match format {
                    PhotoshopFormat::Psd => table.extend((len as u16).to_be_bytes()),
                    PhotoshopFormat::Psb => table.extend((len as u32).to_be_bytes()),
                }
                if table_bytes + packed.len() >= raw_bytes {
                    break 'pack;
                }
            }
        }
        if table_bytes + packed.len() < raw_bytes {
            table.extend(packed);
            return Ok(table);
        }
    }
    let mut raw = Vec::with_capacity(2 + raw_bytes);
    raw.extend(0u16.to_be_bytes());
    for plane in planes {
        check_cancelled(cancelled)?;
        raw.extend_from_slice(plane);
    }
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_preserve_singletons_long_runs_and_row_boundaries() {
        let input = (0..259u16)
            .map(|value| value as u8)
            .chain([7; 259])
            .chain([8, 8, 1, 9, 9, 2])
            .collect::<Vec<_>>();
        let mut bytes = vec![128];
        encode_row(&input, &mut bytes);
        let mut output = vec![0; input.len()];
        decode_row(&mut output, &bytes).unwrap();
        assert_eq!(output, input);
        for malformed in [&[0][..], &[255], &[2, 1, 2, 3], &[0, 8], &[128]] {
            assert!(decode_row(&mut [0; 2], malformed).is_err(), "{malformed:?}");
        }
    }
}
