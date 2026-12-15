use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct Pair<'a>(pub(super) u16, pub(super) &'a str);

pub(super) fn read(bytes: &[u8]) -> Result<Vec<Pair<'_>>, String> {
    if bytes.len() > MAX_DXF_BYTES {
        return Err("DXF exceeds the 8 MiB input limit".into());
    }
    if bytes.starts_with(b"AutoCAD Binary DXF") {
        return Err("binary DXF is unsupported; use text DXF".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "text DXF must be UTF-8 or ASCII")?;
    let mut lines = text.trim_start_matches('\u{feff}').lines();
    let mut pairs = Vec::new();
    while let Some(code) = lines.next() {
        if pairs.len() == MAX_PAIRS {
            return Err("DXF exceeds the group count limit".into());
        }
        let value = lines
            .next()
            .ok_or("DXF ends after an unpaired group code")?;
        if code.len() > 12 || value.len() > 4096 || value.bytes().any(|byte| byte == 0) {
            return Err(format!("invalid DXF group at line {}", pairs.len() * 2 + 1));
        }
        pairs.push(Pair(
            code.trim()
                .parse::<u16>()
                .map_err(|_| "invalid DXF group code")?,
            value,
        ));
    }
    Ok(pairs)
}

pub(super) fn get<'a>(data: &[Pair<'a>], code: u16) -> Option<&'a str> {
    data.iter()
        .find(|pair| pair.0 == code)
        .map(|pair| pair.1.trim())
}

pub(super) fn finite(value: &str) -> Result<f64, String> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| "invalid finite DXF number".into())
}

pub(super) fn number(data: &[Pair<'_>], code: u16) -> Result<f64, String> {
    get(data, code)
        .ok_or_else(|| format!("missing DXF group {code}"))
        .and_then(finite)
}

pub(super) fn optional(data: &[Pair<'_>], code: u16, default: f64) -> Result<f64, String> {
    get(data, code).map_or(Ok(default), finite)
}

pub(super) fn integer(data: &[Pair<'_>], code: u16, default: i32) -> Result<i32, String> {
    get(data, code).map_or(Ok(default), |value| {
        value
            .parse::<i32>()
            .map_err(|_| format!("invalid DXF integer in group {code}"))
    })
}

pub(super) fn point(data: &[Pair<'_>], code: u16, units: f64) -> Result<Point, String> {
    Ok([
        coordinate(number(data, code)? * units)?,
        coordinate(number(data, code + 10)? * units)?,
    ])
}

pub(super) fn planar(data: &[Pair<'_>], elevations: &[u16]) -> Result<(), String> {
    for &code in elevations {
        if optional(data, code, 0.0)? != 0.0 {
            return Err("DXF geometry must have zero model Z and thickness".into());
        }
    }
    if optional(data, 210, 0.0)? != 0.0
        || optional(data, 220, 0.0)? != 0.0
        || optional(data, 230, 1.0)? != 1.0
    {
        return Err("DXF entity uses a nonstandard extrusion normal".into());
    }
    Ok(())
}

pub(super) struct Record<'a, 'p> {
    pub(super) kind: &'a str,
    pub(super) data: &'p [Pair<'a>],
}

pub(super) fn records<'a, 'p>(mut data: &'p [Pair<'a>]) -> impl Iterator<Item = Record<'a, 'p>> {
    std::iter::from_fn(move || {
        while let Some(Pair(code, kind)) = data.first().copied() {
            data = &data[1..];
            if code == 0 {
                let end = data
                    .iter()
                    .position(|pair| pair.0 == 0)
                    .unwrap_or(data.len());
                let record = Record {
                    kind: kind.trim(),
                    data: &data[..end],
                };
                data = &data[end..];
                return Some(record);
            }
        }
        None
    })
}
