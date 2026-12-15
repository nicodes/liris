use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Deserializer, Serialize, de};
use skrifa::{
    FontRef, GlyphId, MetadataProvider, Tag,
    instance::Location,
    raw::{TableProvider, tables::glyf::Glyph},
};

pub const FONT_MAX_VARIATION_AXES: usize = 64;
const MAX_GLYPH_TUPLES: usize = 128;
const MAX_SHARED_TUPLES: usize = 4096;
const MAX_GLYPH_VARIATION_WORK: usize = 262_144;
const MAX_FONT_VARIATION_WORK: usize = 12_000_000;

#[derive(Clone, Debug, Default, Serialize)]
#[serde(transparent)]
pub struct FontAxes(BTreeMap<String, f64>);

impl<'de> Deserialize<'de> for FontAxes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Axes;
        impl<'de> de::Visitor<'de> for Axes {
            type Value = FontAxes;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a map of four-byte OpenType axis tags to finite numbers")
            }

            fn visit_map<A: de::MapAccess<'de>>(self, mut input: A) -> Result<FontAxes, A::Error> {
                let mut values = BTreeMap::new();
                while let Some((tag, value)) = input.next_entry::<String, f64>()? {
                    if tag.len() != 4
                        || Tag::new_checked(tag.as_bytes()).is_err()
                        || !value.is_finite()
                    {
                        return Err(de::Error::custom("invalid font axis tag or coordinate"));
                    }
                    if values.len() >= FONT_MAX_VARIATION_AXES {
                        return Err(de::Error::custom("too many font axis overrides"));
                    }
                    if values.insert(tag, value).is_some() {
                        return Err(de::Error::custom("duplicate font axis override"));
                    }
                }
                Ok(FontAxes(values))
            }
        }
        deserializer.deserialize_map(Axes)
    }
}

impl FontAxes {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn location(&self, font: &FontRef<'_>, axes: &[Axis]) -> Result<Location, String> {
        if self.is_empty() {
            return Ok(Location::default());
        }
        let settings = self
            .0
            .iter()
            .map(|(tag, &value)| {
                let axis = axes
                    .iter()
                    .find(|axis| &axis.tag == tag)
                    .ok_or_else(|| format!("unknown font axis {tag:?}"))?;
                if !(axis.min..=axis.max).contains(&value) {
                    return Err(format!(
                        "font axis {tag:?} must be between {} and {}",
                        axis.min, axis.max
                    ));
                }
                Ok((
                    Tag::new_checked(tag.as_bytes()).expect("validated axis tag"),
                    value as f32,
                ))
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(font.axes().location(settings))
    }
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct Axis {
    tag: String,
    min: f64,
    default: f64,
    max: f64,
}

pub(super) fn axes(face: &FontRef<'_>) -> Result<Vec<Axis>, String> {
    if face.table_data(Tag::new(b"fvar")).is_none() {
        return Ok(Vec::new());
    }
    let fvar = face
        .fvar()
        .map_err(|_| "font has an invalid variation table")?;
    let records = fvar.axes().map_err(|_| "font has invalid variation axes")?;
    if records.is_empty()
        || records.len() > FONT_MAX_VARIATION_AXES
        || records.len() != usize::from(fvar.axis_count())
        || fvar.axis_size() != 20
    {
        return Err("font has an invalid or excessive set of variation axes".into());
    }
    let mut tags = HashSet::new();
    records
        .iter()
        .map(|axis| {
            let tag = axis.axis_tag().to_be_bytes();
            let min = axis.min_value().to_f64();
            let default = axis.default_value().to_f64();
            let max = axis.max_value().to_f64();
            if !tags.insert(tag)
                || Tag::new_checked(&tag).is_err()
                || !(min..=max).contains(&default)
            {
                return Err("font has malformed variation axis records".into());
            }
            let tag = String::from_utf8(tag.to_vec()).expect("printable ASCII font tag");
            Ok(Axis {
                tag,
                min,
                default,
                max,
            })
        })
        .collect()
}

fn word(data: &[u8], offset: usize) -> Result<u16, String> {
    let bytes = data
        .get(offset..offset + 2)
        .ok_or("font has truncated glyph variations")?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

fn take<'a>(data: &mut &'a [u8], count: usize) -> Result<&'a [u8], String> {
    let (head, tail) = data
        .split_at_checked(count)
        .ok_or("font has truncated glyph variation delta data")?;
    *data = tail;
    Ok(head)
}

fn packed_points(data: &mut &[u8], available: usize) -> Result<usize, String> {
    let first = take(data, 1)?[0];
    let count = if first & 0x80 == 0 {
        usize::from(first)
    } else {
        (usize::from(first & 0x7f) << 8) | usize::from(take(data, 1)?[0])
    };
    if count == 0 {
        return Ok(available);
    }
    if count > available {
        return Err("font variation references too many glyph points".into());
    }
    let mut read = 0;
    let mut index = 0;
    while read < count {
        let control = take(data, 1)?[0];
        let run = usize::from(control & 0x7f) + 1;
        let width = 1 + usize::from(control >> 7);
        let changes = take(data, run * width)?;
        for bytes in changes.chunks_exact(width) {
            let delta = if width == 1 {
                usize::from(bytes[0])
            } else {
                usize::from(u16::from_be_bytes([bytes[0], bytes[1]]))
            };
            index += delta;
            if index >= available || (read > 0 && delta == 0) {
                return Err("font variation point indices are invalid".into());
            }
            read += 1;
        }
    }
    if read != count {
        return Err("font has a malformed glyph variation point run".into());
    }
    Ok(count)
}

fn delta_runs(mut data: &[u8], points: usize) -> Result<(), String> {
    let mut remaining = points * 2;
    while remaining != 0 {
        let control = take(&mut data, 1)?[0];
        let count = usize::from(control & 0x3f) + 1;
        let width = [1, 2, 0, 4][usize::from(control >> 6)];
        if count > remaining || width == 4 {
            return Err("font has an invalid or unsupported glyph variation delta run".into());
        }
        take(&mut data, count * width)?;
        remaining -= count;
    }
    if !data.is_empty() {
        return Err("font has trailing bytes in glyph variation delta data".into());
    }
    Ok(())
}

pub(super) fn check_gvar(
    face: &FontRef<'_>,
    axes_count: usize,
    glyph_work: &mut [usize],
) -> Result<(), String> {
    let gvar = face
        .gvar()
        .map_err(|_| "editable variable fonts require a valid TrueType gvar table")?;
    if usize::from(gvar.axis_count()) != axes_count
        || usize::from(gvar.glyph_count()) != glyph_work.len()
    {
        return Err("font variation axis or glyph count does not match its outlines".into());
    }
    let bytes = gvar.as_bytes();
    let shared_count = usize::from(gvar.shared_tuple_count());
    let wide = word(bytes, 14)?;
    let offsets_end = 20 + (glyph_work.len() + 1) * if wide == 1 { 4 } else { 2 };
    let data_start = gvar.glyph_variation_data_array_offset() as usize;
    let shared_start = gvar.shared_tuples_offset().to_u32() as usize;
    let shared_end = shared_start.saturating_add(shared_count * axes_count * 2);
    if bytes.get(..4) != Some(b"\0\x01\0\0")
        || wide > 1
        || shared_count > MAX_SHARED_TUPLES
        || data_start < offsets_end
        || data_start > bytes.len()
    {
        return Err("font has invalid glyph variation offsets".into());
    }
    let mut previous = 0;
    for offset in gvar.glyph_variation_data_offsets().iter() {
        let offset = offset
            .map_err(|_| "font has malformed glyph variation offsets")?
            .get() as usize;
        if offset < previous || offset > bytes.len() - data_start {
            return Err("font has invalid glyph variation offsets".into());
        }
        previous = offset;
    }
    if shared_count > 0
        && (shared_start < offsets_end
            || shared_end > bytes.len()
            || (shared_start < data_start + previous && shared_end > data_start))
    {
        return Err("font has invalid shared variation tuple offsets".into());
    }
    gvar.shared_tuples()
        .map_err(|_| "font has malformed shared variation tuples")?;

    let glyf = face
        .glyf()
        .map_err(|_| "font has invalid variation glyph outlines")?;
    let long_loca = face
        .head()
        .map_err(|_| "font has no valid head table")?
        .index_to_loc_format()
        == 1;
    let loca = face
        .loca(long_loca)
        .map_err(|_| "font has invalid variation glyph locations")?;
    let mut total_work = 0usize;
    for (glyph, work) in glyph_work.iter_mut().enumerate() {
        let gid = GlyphId::new(glyph as u32);
        let Some(raw) = gvar
            .data_for_gid(gid)
            .map_err(|_| "font has invalid glyph variation offsets")?
        else {
            continue;
        };
        let data = raw.as_bytes();
        let count_and_flags = word(data, 0)?;
        let count = usize::from(count_and_flags & 0x0fff);
        let variation_start = usize::from(word(data, 2)?);
        if count > MAX_GLYPH_TUPLES
            || count_and_flags & 0x7000 != 0
            || !(4..=data.len()).contains(&variation_start)
        {
            return Err(
                "font glyph variation tuples are malformed or exceed the work limit".into(),
            );
        }
        let tuple_work = count.saturating_mul(*work + axes_count + 8);
        total_work = total_work.saturating_add(tuple_work);
        if tuple_work > MAX_GLYPH_VARIATION_WORK || total_work > MAX_FONT_VARIATION_WORK {
            return Err("font glyph variation tuples exceed the work limit".into());
        }
        let points = 4 + match loca
            .get_glyf(gid, &glyf)
            .map_err(|_| "font has an invalid variable glyph")?
        {
            Some(Glyph::Simple(glyph)) => glyph.num_points(),
            Some(Glyph::Composite(glyph)) => glyph.count_and_instructions().0,
            None => 0,
        };
        let mut variation = &data[variation_start..];
        let shared_points = if count_and_flags & 0x8000 != 0 {
            packed_points(&mut variation, points)?
        } else {
            points
        };
        let mut header = 4;
        for _ in 0..count {
            let tuple_len = usize::from(word(data, header)?);
            let flags = word(data, header + 2)?;
            header += 4;
            if flags & 0x1000 != 0 {
                return Err("font has an invalid glyph variation flag".into());
            }
            if flags & 0x8000 != 0 {
                header += axes_count * 2;
            } else if usize::from(flags & 0x0fff) >= shared_count {
                return Err("font references an unknown shared variation tuple".into());
            }
            if flags & 0x4000 != 0 {
                header += axes_count * 4;
            }
            if header > variation_start {
                return Err("font has a truncated glyph variation tuple header".into());
            }
            let mut tuple = take(&mut variation, tuple_len)?;
            let tuple_points = if flags & 0x2000 != 0 {
                packed_points(&mut tuple, points)?
            } else {
                shared_points
            };
            delta_runs(tuple, tuple_points)?;
        }
        let parsed = gvar
            .glyph_variation_data(gid)
            .map_err(|_| "font has malformed glyph variation data")?
            .ok_or("font is missing glyph variation data")?;
        if parsed.tuples().count() != count {
            return Err("font has truncated or malformed glyph variation tuples".into());
        }
        *work += tuple_work;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typography::font_fixture::{synthetic_ttf, synthetic_variable_ttf};
    use crate::{
        Document, EditBatch, ProjectEdit, ProjectFile, inspect_font, preview_font,
        preview_font_with_axes,
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde_json::json;

    fn wide() -> FontAxes {
        serde_json::from_str(r#"{"wdth":150}"#).unwrap()
    }

    #[test]
    fn variable_preview_and_shape_use_the_same_outlines_and_advance() {
        let bytes = synthetic_variable_ttf();
        let metadata = inspect_font(&bytes, "AB").unwrap();
        assert_eq!(metadata["usable"], true);
        assert_eq!(
            metadata["axes"],
            json!([{"tag":"wdth","min":50.0,"default":100.0,"max":150.0}])
        );
        let base = preview_font(&bytes, "AB").unwrap();
        let wide = preview_font_with_axes(&bytes, "AB", &wide()).unwrap();
        assert_ne!(base, wide);
        assert_eq!(
            preview_font_with_axes(
                &bytes,
                "AB",
                &serde_json::from_value(json!({"wdth":100})).unwrap()
            )
            .unwrap(),
            base
        );

        let mut doc = Document::new(400, 150).unwrap();
        doc.edit(&[json!({"op":"add_text","id":"label","x":0,"y":0,"size":64,"text":"AB","font_data":STANDARD.encode(bytes),"axes":{"wdth":150}})]).unwrap();
        let layer = &doc.inspect()["layers"][0];
        assert_eq!(layer["view_width"], 89.6);
        assert_eq!(layer["typography"]["available_axes"], metadata["axes"]);
        assert!(wide.contains(layer["d"].as_str().unwrap()));
        let mut saved = serde_json::to_value(&doc).unwrap();
        assert!(
            saved["layers"][0]["typography"]
                .get("available_axes")
                .is_none()
        );
        assert_eq!(
            saved["layers"][0]["typography"]["axes"],
            json!({"wdth":150.0})
        );
        let restored: Document = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(restored.inspect(), doc.inspect());
        saved["layers"][0]["typography"]["axes"] = json!({"wdth":100});
        assert!(serde_json::from_value::<Document>(saved).is_err());

        let font = layer["typography"]["font"].as_str().unwrap();
        doc.edit(&[json!({"op":"create","kind":"path","id":"baseline","x":0,"y":0,"width":300,"height":80,"d":"M0 40 L300 40"}),
            json!({"op":"text_on_path","id":"baseline","text":"AB","font":font,"size":64,"axes":{"wdth":150}})]).unwrap();
        assert_eq!(
            doc.inspect()["layers"][1]["typography"]["axes"]["wdth"],
            150.0
        );
        doc.edit(&[json!({"op":"set_text","id":"baseline","axes":{}})])
            .unwrap();
        assert!(
            doc.inspect()["layers"][1]["typography"]
                .get("axes")
                .is_none()
        );

        let path = std::env::temp_dir().join(format!(
            "liris-variable-font-history-{}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        let file = ProjectFile::new(path.join("project.json"));
        file.create(doc).unwrap();
        file.update(Some(0),ProjectEdit::Batch(EditBatch::try_from(vec![
            json!({"op":"set_text","id":"label","font_data":STANDARD.encode(synthetic_ttf())}),
        ]).unwrap())).unwrap();
        let static_layer = file.read().unwrap().document.inspect()["layers"][0].clone();
        assert!(static_layer["typography"].get("axes").is_none());
        assert!(static_layer["typography"].get("available_axes").is_none());
        let undone = file.update(Some(1), ProjectEdit::Undo).unwrap();
        assert_eq!(
            undone.document.inspect()["layers"][0]["typography"]["axes"]["wdth"],
            150.0
        );
        let redone = file.update(Some(2), ProjectEdit::Redo).unwrap();
        assert_eq!(redone.document.inspect()["layers"][0], static_layer);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn axis_requests_and_malformed_delta_data_fail_closed() {
        for invalid in [
            r#"{"wdth":100,"wdth":150}"#,
            r#"{"wght":null}"#,
            r#"{"wid":50}"#,
            "null",
        ] {
            assert!(serde_json::from_str::<FontAxes>(invalid).is_err());
        }
        let mut font = synthetic_variable_ttf();
        for invalid in [
            json!({"wght":100}),
            json!({"wdth":151}),
            json!({"WDTH":120}),
        ] {
            let axes = serde_json::from_value(invalid).unwrap();
            assert!(preview_font_with_axes(&font, "A", &axes).is_err());
        }
        assert!(preview_font_with_axes(&synthetic_ttf(), "A", &wide()).is_err());
        let directory = u16::from_be_bytes(font[4..6].try_into().unwrap()) as usize;
        let gvar = font[12..12 + directory * 16]
            .chunks_exact(16)
            .find(|record| &record[..4] == b"gvar")
            .unwrap();
        let position = u32::from_be_bytes(gvar[8..12].try_into().unwrap()) as usize;
        font[position + 40] = 0x7f;
        assert!(inspect_font(&font, "A").is_err());
        assert!(preview_font_with_axes(&font, "A", &wide()).is_err());
    }
}
