use std::collections::HashSet;

use kurbo::Shape as _;
use serde_json::{Value, json};
use skrifa::{
    FontRef, MetadataProvider, Tag,
    instance::{LocationRef, Size},
    raw::{
        TableProvider,
        tables::{head::MacStyle, os2::SelectionFlags},
    },
    string::StringId,
};

use super::{Align, FONT_IMPORT_MAX_BYTES, Layout, Typography, default_leading, glyf_limits, pool};

/// Maximum input size for font inspection and preview.
pub const FONT_MAX_BYTES: usize = FONT_IMPORT_MAX_BYTES;
/// Maximum number of Unicode scalars in an inspection or preview sample.
pub const FONT_SAMPLE_MAX_CHARS: usize = 128;
/// Shared sample for callers that do not specify one.
pub const FONT_DEFAULT_SAMPLE: &str = "Liris 123";

const MAX_VARIATION_AXES: usize = 64;
const MAX_METADATA_RECORDS: usize = 4096;
const MAX_CMAP_RECORDS: usize = 512;

pub fn validate_font_sample(sample: &str) -> Result<(), String> {
    if sample.is_empty()
        || sample.len() > 4 * FONT_SAMPLE_MAX_CHARS
        || sample.chars().count() > FONT_SAMPLE_MAX_CHARS
        || sample.chars().any(char::is_control)
    {
        return Err(format!(
            "font sample must have 1 to {FONT_SAMPLE_MAX_CHARS} Unicode scalars without control characters"
        ));
    }
    Ok(())
}

fn axes(face: &FontRef<'_>) -> Result<Vec<Value>, String> {
    if face.table_data(Tag::new(b"fvar")).is_none() {
        return Ok(Vec::new());
    }
    let fvar = face
        .fvar()
        .map_err(|_| "font has an invalid variation table")?;
    let axes = face.axes();
    if axes.is_empty()
        || axes.len() > MAX_VARIATION_AXES
        || fvar
            .axes()
            .map_err(|_| "font has invalid variation axes")?
            .len()
            != axes.len()
    {
        return Err("font has an invalid or excessive set of variation axes".into());
    }
    let mut tags = HashSet::new();
    axes.iter()
        .map(|axis| {
            let tag = axis.tag().to_be_bytes();
            let min = axis.min_value();
            let default = axis.default_value();
            let max = axis.max_value();
            if !tags.insert(tag)
                || !tag.iter().all(|b| (b' '..=b'~').contains(b))
                || !(min..=max).contains(&default)
            {
                return Err("font has malformed variation axis records".into());
            }
            let tag = std::str::from_utf8(&tag).expect("printable ASCII font tag");
            Ok(json!({"tag":tag,"min":min,"default":default,"max":max}))
        })
        .collect()
}

/// Reports the metadata and nominal glyph coverage of a single local font.
pub fn inspect_font(bytes: &[u8], sample: &str) -> Result<Value, String> {
    validate_font_sample(sample)?;
    let face = pool::open_face(bytes)?;
    let head = face.head().map_err(|_| "font has no valid head table")?;
    let units_per_em = head.units_per_em();
    let glyph_count = face
        .maxp()
        .map_err(|_| "font has no valid glyph count")?
        .num_glyphs();
    if glyph_count == 0 || !(16..=16_384).contains(&units_per_em) {
        return Err("font has invalid glyph count or units per em".into());
    }
    let cmap = face.cmap().map_err(|_| "font has no valid character map")?;
    if cmap.encoding_records().len() > MAX_CMAP_RECORDS {
        return Err("font has too many character map records".into());
    }
    if face.table_data(Tag::new(b"name")).is_some()
        && face
            .name()
            .map_err(|_| "font has a malformed name table")?
            .name_record()
            .len()
            > MAX_METADATA_RECORDS
    {
        return Err("font has too many name records".into());
    }
    let charmap = face.charmap();
    let axes = axes(&face)?;
    let (family, style) = pool::family_and_style(&face);
    let postscript_name = pool::font_label(&face, &[StringId::POSTSCRIPT_NAME]);
    let os2 = if face.table_data(Tag::new(b"OS/2")).is_some() {
        Some(face.os2().map_err(|_| "font has an invalid OS/2 table")?)
    } else {
        None
    };
    let weight = os2
        .as_ref()
        .map(|table| table.us_weight_class())
        .filter(|value| (1..=1000).contains(value))
        .unwrap_or_else(|| {
            if head.mac_style().contains(MacStyle::BOLD) {
                700
            } else {
                400
            }
        });
    let width = os2
        .as_ref()
        .map(|table| table.us_width_class())
        .filter(|value| (1..=9).contains(value))
        .unwrap_or(5);
    let italic = head.mac_style().contains(MacStyle::ITALIC)
        || os2.is_some_and(|table| {
            table
                .fs_selection()
                .intersects(SelectionFlags::ITALIC | SelectionFlags::OBLIQUE)
        });

    let mut seen = HashSet::new();
    let coverage = sample
        .chars()
        .filter(|c| seen.insert(*c))
        .map(|character| {
            let codepoint = u32::from(character);
            let glyph_id = charmap
                .map(character)
                .map(skrifa::GlyphId::to_u32)
                .filter(|&glyph| glyph != 0 && glyph < u32::from(glyph_count));
            json!({"character":character, "codepoint":codepoint, "glyph_id":glyph_id})
        })
        .collect::<Vec<_>>();

    if face.table_data(Tag::new(b"glyf")).is_some() {
        glyf_limits::validate(&face)?;
    } else if face.table_data(Tag::new(b"CFF ")).is_some() {
        face.cff()
            .map_err(|_| "font has a malformed CFF outline table")?;
    } else if face.table_data(Tag::new(b"CFF2")).is_some() {
        face.cff2()
            .map_err(|_| "font has a malformed CFF2 outline table")?;
    }
    let mut reason = pool::check_editable(&face).err();
    if reason.is_none() {
        let metrics = face.metrics(Size::unscaled(), LocationRef::default());
        if !metrics.ascent.is_finite()
            || !metrics.descent.is_finite()
            || metrics.ascent <= metrics.descent
        {
            return Err("font has invalid text metrics".into());
        }
        if !charmap.has_map() {
            reason = Some("font has no supported character mapping".into());
        }
    }

    Ok(json!({
        "id":pool::fingerprint(bytes), "family":family, "style":style, "postscript_name":postscript_name,
        "weight":weight, "width":width, "italic":italic, "glyph_count":glyph_count,
        "units_per_em":units_per_em, "axes":axes, "usable":reason.is_none(), "reason":reason, "coverage":coverage,
    }))
}

/// Shapes the sample with the editable text engine and returns standalone SVG outlines.
pub fn preview_font(bytes: &[u8], sample: &str) -> Result<String, String> {
    validate_font_sample(sample)?;
    if bytes.len() > FONT_MAX_BYTES {
        return Err("font exceeds the 4 MiB input limit".into());
    }
    let font = pool::EmbeddedFont::new(bytes.to_vec())?;
    let sample = Typography {
        text: sample.to_owned(),
        font: String::new(),
        family: font.family.clone(),
        style: font.style.clone(),
        size: 64.0,
        tracking: 0.0,
        leading: default_leading(),
        align: Align::Left,
        baseline: None,
        overflow: None,
        work: 0,
    };
    let layout = Layout::with_font(&sample, &font, &mut 0)?;
    let path = layout.path.as_str();
    let ink = kurbo::BezPath::from_svg(path)
        .map_err(|_| "cannot fit font outline preview")?
        .bounding_box();
    if !ink.is_finite() || ink.width() <= 0.0 || ink.height() <= 0.0 {
        return Err("preview must contain visible outline ink".into());
    }
    let margin = (ink.height() * 0.08).clamp(2.0, 16.0);
    let bounds = ink.inflate(margin, margin);
    let width = bounds.width();
    let height = bounds.height();
    let scale = (2048.0 / width.max(height)).min(1.0);
    let (pixels_x, pixels_y) = ((width * scale).ceil(), (height * scale).ceil());
    Ok(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{pixels_x}" height="{pixels_y}" viewBox="{} {} {width} {height}"><path fill="#202633" d="{path}"/></svg>"##,
        bounds.x0, bounds.y0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::typography::font_fixture::{synthetic_ttf, synthetic_ttf_with_permissions};

    #[test]
    fn metadata_identity_and_first_seen_unicode_coverage() {
        let bytes = synthetic_ttf();
        let info = inspect_font(&bytes, "BAé 😀BA").unwrap();
        assert_eq!(info["id"], pool::fingerprint(&bytes));
        assert_eq!(info["family"], "Liris Fixture");
        assert_eq!(info["style"], "Regular");
        assert!(info["postscript_name"].is_null());
        assert_eq!(info["weight"], 400);
        assert_eq!(info["width"], 5);
        assert_eq!(info["italic"], false);
        assert_eq!(info["usable"], true);
        assert_eq!(info["units_per_em"], 1000);
        assert_eq!(info["glyph_count"], 4);
        assert_eq!(info["axes"], json!([]));
        assert_eq!(
            info["coverage"],
            json!([
                {"character":"B","codepoint":66,"glyph_id":3},
                {"character":"A","codepoint":65,"glyph_id":2},
                {"character":"é","codepoint":233,"glyph_id":null},
                {"character":" ","codepoint":32,"glyph_id":1},
                {"character":"😀","codepoint":128512,"glyph_id":null},
            ])
        );
    }

    #[test]
    fn previews_are_fitted_shaped_outlines_without_runtime_fonts() {
        let bytes = synthetic_ttf();
        let svg = preview_font(&bytes, "AB").unwrap();
        assert_eq!(preview_font(&bytes, "AB").unwrap(), svg);
        let xml = roxmltree::Document::parse(&svg).unwrap();
        let root = xml.root_element();
        let path = root.first_element_child().unwrap();
        assert_eq!(path.tag_name().name(), "path");
        let curve = kurbo::BezPath::from_svg(path.attribute("d").unwrap()).unwrap();
        let ink = curve.bounding_box();
        let viewport: Vec<f64> = root
            .attribute("viewBox")
            .unwrap()
            .split_ascii_whitespace()
            .map(|part| part.parse().unwrap())
            .collect();
        assert!(viewport[0] < ink.x0 && viewport[1] < ink.y0);
        assert!(viewport[0] + viewport[2] > ink.x1 && viewport[1] + viewport[3] > ink.y1);
        assert!((ink.width() - 70.4).abs() < 1e-6);
        assert!((ink.height() - 44.8).abs() < 1e-6);
        assert!(!svg.contains("font-family") && !svg.contains("data:") && !svg.contains("<text"));
        assert!(
            preview_font(&bytes, " 😀")
                .unwrap_err()
                .contains("missing a glyph")
        );
        assert!(preview_font(&bytes, " ").is_err());
    }

    #[test]
    fn restricted_faces_keep_nominal_coverage_but_cannot_render() {
        for flags in [2, 4, 0x200] {
            let bytes = synthetic_ttf_with_permissions(Some(flags));
            let info = inspect_font(&bytes, "A").unwrap();
            assert_eq!(info["usable"], false);
            assert_eq!(info["coverage"][0]["glyph_id"], 2);
            assert!(info["reason"].as_str().unwrap().contains("embedding"));
            assert!(preview_font(&bytes, "A").unwrap_err().contains("embedding"));
        }
        let editable = synthetic_ttf_with_permissions(Some(8));
        assert_eq!(inspect_font(&editable, "A").unwrap()["usable"], true);
        assert!(preview_font(&editable, "A").is_ok());
    }

    fn append_table(bytes: &[u8], tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let count = usize::from(u16::from_be_bytes(bytes[4..6].try_into().unwrap()));
        let mut output = bytes[..12].to_vec();
        output[4..6].copy_from_slice(&((count + 1) as u16).to_be_bytes());
        let mut records = bytes[12..12 + count * 16]
            .chunks_exact(16)
            .map(|record| {
                let mut record: [u8; 16] = record.try_into().unwrap();
                let offset = u32::from_be_bytes(record[8..12].try_into().unwrap());
                record[8..12].copy_from_slice(&(offset + 16).to_be_bytes());
                record
            })
            .collect::<Vec<_>>();
        let mut record = [0; 16];
        record[..4].copy_from_slice(tag);
        record[8..12].copy_from_slice(&((bytes.len() + 16) as u32).to_be_bytes());
        record[12..16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        records.push(record);
        records.sort();
        for record in records {
            output.extend(record);
        }
        output.extend(&bytes[12 + count * 16..]);
        output.extend(data);
        output
    }

    #[test]
    fn variable_axes_report_actual_ranges_and_refuse_malformed_records() {
        let words: [u16; 8] = [1, 0, 16, 2, 1, 20, 0, 8];
        let mut fvar: Vec<u8> = words.into_iter().flat_map(u16::to_be_bytes).collect();
        fvar.extend(b"wght");
        for coordinate in [100i32, 400, 900] {
            fvar.extend((coordinate << 16).to_be_bytes());
        }
        fvar.extend([0, 0, 1, 0]);
        let font = synthetic_ttf();
        let variable = append_table(&font, b"fvar", &fvar);
        let info = inspect_font(&variable, "A").unwrap();
        assert_eq!(info["usable"], false);
        assert_eq!(
            info["axes"],
            json!([{"tag":"wght","min":100.0,"default":400.0,"max":900.0}])
        );
        assert!(
            preview_font(&variable, "A")
                .unwrap_err()
                .contains("variable")
        );
        fvar[28..32].copy_from_slice(&(200i32 << 16).to_be_bytes());
        assert!(inspect_font(&append_table(&font, b"fvar", &fvar), "A").is_err());
    }

    #[test]
    fn rejects_malformed_containers_and_unbounded_samples() {
        let mut bytes = synthetic_ttf();
        for sample in [String::new(), "A".repeat(129), "A\nB".into(), "A\0".into()] {
            assert!(inspect_font(&bytes, &sample).is_err());
            assert!(preview_font(&bytes, &sample).is_err());
        }
        assert!(validate_font_sample(&"😀".repeat(128)).is_ok());
        assert!(inspect_font(&vec![0; FONT_MAX_BYTES + 1], "A").is_err());
        assert!(inspect_font(b"ttcf\0\0\0\0\0\0\0\0", "A").is_err());
        bytes[20..24].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(inspect_font(&bytes, "A").is_err());
        assert!(preview_font(&bytes, "A").is_err());
    }
}
