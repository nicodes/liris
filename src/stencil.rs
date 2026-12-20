use std::{collections::BTreeMap, fmt::Write};

use kurbo::{BezPath, PathEl, Point, Shape as KurboShape};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, FillRule, PathData};

pub(crate) mod placement;
mod print_proof;
mod production;
mod raster;
mod registration;
pub use print_proof::StencilPrintProofSpec;
pub use production::{
    MAX_STENCIL_KERF_MM, MAX_STENCIL_KERF_VERTICES, MAX_STENCIL_MAP_COLUMNS,
    MAX_STENCIL_MAP_SVG_BYTES, MAX_STENCIL_SHEETS, STENCIL_FLATTEN_MM, STENCIL_MAP_DEFAULT_COLUMNS,
    StencilKerfMode, StencilProduction, StencilTiles,
};
mod vector;

pub const MAX_STENCIL_INPUT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_STENCIL_SVG_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_STENCIL_PIXELS: u64 = 4_194_304;
pub const MAX_STENCIL_CONTOURS: usize = 2048;
pub const MAX_STENCIL_COMMANDS: usize = 65_536;
pub const STENCIL_DEFAULT_DPI: f64 = 96.0;
pub const STENCIL_DEFAULT_THRESHOLD: u8 = 128;
const MAX_SHEET_MM: f64 = 10_000.0;
const MIN_SHEET_MM: f64 = 0.01;
const BOUND_TOLERANCE: f64 = 1e-7;
const MIN_AREA_MM2: f64 = 1e-10;
const MAX_PATH_BYTES: usize = 4 * 1024 * 1024;
const MM_PER_INCH: f64 = 25.4;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stencil {
    width: f64,
    height: f64,
    shapes: Vec<Silhouette>,
    #[serde(default, skip_serializing_if = "StencilProduction::is_default")]
    production: StencilProduction,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    manual_mats: BTreeMap<String, ManualMat>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    mat_assignments: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Silhouette {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    piece: Option<String>,
    rule: FillRule,
    contours: Vec<Contour>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Contour {
    id: String,
    path: PathData,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ManualMat {
    width: f64,
    height: f64,
}

impl Silhouette {
    fn piece_id(&self) -> &str {
        self.piece
            .as_deref()
            .unwrap_or_else(|| self.contours.first().map_or("", |contour| &contour.id))
    }
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum StencilEdit {
    MoveContour {
        id: String,
        dx: f64,
        dy: f64,
    },
    SetContourPoint {
        id: String,
        segment: usize,
        point: usize,
        x: f64,
        y: f64,
    },
    RemoveContour {
        id: String,
    },
    SetProduction {
        production: StencilProduction,
    },
    SetMat {
        id: String,
        width: f64,
        height: f64,
    },
    RemoveMat {
        id: String,
    },
    AssignMat {
        piece: String,
        mat: Option<String>,
    },
    PlaceCopies {
        placement: placement::Placement,
    },
    SetSheet {
        width: f64,
        height: f64,
    },
}

pub(crate) fn default_threshold() -> u8 {
    STENCIL_DEFAULT_THRESHOLD
}
pub(crate) fn default_dpi() -> f64 {
    STENCIL_DEFAULT_DPI
}

impl Stencil {
    fn make(
        width: f64,
        height: f64,
        shapes: Vec<(FillRule, Vec<BezPath>)>,
    ) -> Result<Self, String> {
        let mut count = 0;
        let mut stencil = Self {
            width,
            height,
            shapes: Vec::new(),
            production: StencilProduction::default(),
            manual_mats: BTreeMap::new(),
            mat_assignments: BTreeMap::new(),
        };
        for (rule, paths) in shapes {
            if paths.is_empty() {
                continue;
            }
            let mut contours = Vec::new();
            for path in paths {
                count += 1;
                if count > MAX_STENCIL_CONTOURS {
                    return Err(format!("stencil exceeds {MAX_STENCIL_CONTOURS} contours"));
                }
                let contour = Contour {
                    id: format!("contour-{count}"),
                    path: encode_path(&path)?,
                };
                contours.push(contour);
            }
            stencil.shapes.push(Silhouette {
                piece: None,
                rule,
                contours,
            });
        }
        stencil.validate()?;
        if count == 0 {
            return Err("source contains no supported closed stencil contours".into());
        }
        Ok(stencil)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        validate_sheet(self.width, self.height)?;
        self.production.validate(self.width, self.height)?;
        if self.manual_mats.len() > production::MAX_MANUAL_MATS {
            return Err(format!(
                "Stencil supports at most {} manual mats",
                production::MAX_MANUAL_MATS
            ));
        }
        for (id, mat) in &self.manual_mats {
            if id.len() > 64 || !crate::valid_layer_id(id) {
                return Err(format!("invalid manual mat ID {id:?}"));
            }
            validate_sheet(mat.width, mat.height)?;
        }
        let mut ids = std::collections::HashSet::new();
        let mut pieces = std::collections::HashSet::new();
        let mut commands = 0usize;
        let mut bytes = 0usize;
        for shape in &self.shapes {
            if shape.contours.is_empty() {
                return Err("stencil silhouettes need at least one contour".into());
            }
            let piece = shape.piece_id();
            if piece.len() > 80 || !crate::valid_layer_id(piece) || !pieces.insert(piece) {
                return Err("stencil piece IDs must be valid and unique".into());
            }
            for contour in &shape.contours {
                if contour.id.len() > 80
                    || !crate::valid_layer_id(&contour.id)
                    || !ids.insert(&contour.id)
                {
                    return Err("stencil contour IDs must be valid and unique".into());
                }
                let path = decode_path(&contour.path)?;
                commands += path.elements().len();
                bytes += contour.path.as_str().len();
                if ids.len() > MAX_STENCIL_CONTOURS
                    || commands > MAX_STENCIL_COMMANDS
                    || bytes > MAX_PATH_BYTES
                {
                    return Err("stencil exceeds the closed contour geometry budget".into());
                }
                let area = path.area();
                let bounds = path.bounding_box();
                if !area.is_finite() || area.abs() < MIN_AREA_MM2 {
                    return Err(format!(
                        "stencil contour {:?} must enclose a nonzero area",
                        contour.id
                    ));
                }
                if bounds.x0 < -BOUND_TOLERANCE
                    || bounds.y0 < -BOUND_TOLERANCE
                    || bounds.x1 > self.width + BOUND_TOLERANCE
                    || bounds.y1 > self.height + BOUND_TOLERANCE
                {
                    return Err(format!(
                        "stencil contour {:?} is outside the millimetre sheet",
                        contour.id
                    ));
                }
            }
        }
        for (piece, mat) in &self.mat_assignments {
            if !pieces.contains(piece.as_str()) || !self.manual_mats.contains_key(mat) {
                return Err("stencil assignment needs a known piece and manual mat".into());
            }
        }
        Ok(())
    }

    fn contour_mut(&mut self, id: &str) -> Result<&mut Contour, String> {
        self.shapes
            .iter_mut()
            .flat_map(|shape| &mut shape.contours)
            .find(|contour| contour.id == id)
            .ok_or_else(|| format!("unknown stencil contour {id:?}"))
    }

    fn edit(&mut self, edit: StencilEdit) -> Result<(), String> {
        let checks_production = matches!(
            &edit,
            StencilEdit::SetProduction { .. }
                | StencilEdit::SetMat { .. }
                | StencilEdit::AssignMat { .. }
        );
        match edit {
            StencilEdit::MoveContour { id, dx, dy } => {
                if !dx.is_finite() || !dy.is_finite() {
                    return Err("stencil translation must be finite".into());
                }
                let contour = self.contour_mut(&id)?;
                let path = kurbo::Affine::translate((dx, dy)) * decode_path(&contour.path)?;
                contour.path = encode_path(&path)?;
            }
            StencilEdit::SetContourPoint {
                id,
                segment,
                point,
                x,
                y,
            } => {
                self.contour_mut(&id)?
                    .path
                    .move_point(segment, point, x, y)?;
            }
            StencilEdit::RemoveContour { id } => {
                self.contour_mut(&id)?;
                for shape in &mut self.shapes {
                    let piece = shape.piece_id().to_owned();
                    shape.contours.retain(|contour| contour.id != id);
                    if shape.contours.is_empty() {
                        self.mat_assignments.remove(&piece);
                    } else if shape.piece_id() != piece {
                        shape.piece = Some(piece);
                    }
                }
                self.shapes.retain(|shape| !shape.contours.is_empty());
            }
            StencilEdit::SetProduction { production } => {
                production.validate(self.width, self.height)?;
                self.production = production;
            }
            StencilEdit::SetMat { id, width, height } => {
                self.manual_mats.insert(id, ManualMat { width, height });
            }
            StencilEdit::RemoveMat { id } => {
                if self.mat_assignments.values().any(|mat| *mat == id) {
                    return Err("Release all pieces before removing a manual mat".into());
                }
                self.manual_mats.remove(&id).ok_or("unknown manual mat")?;
            }
            StencilEdit::AssignMat { piece, mat } => {
                if !self.shapes.iter().any(|shape| shape.piece_id() == piece) {
                    return Err(format!("unknown stencil piece {piece:?}"));
                }
                if let Some(mat) = mat {
                    if !self.manual_mats.contains_key(&mat) {
                        return Err(format!("unknown manual mat {mat:?}"));
                    }
                    self.mat_assignments.insert(piece, mat);
                } else {
                    self.mat_assignments.remove(&piece);
                }
            }
            StencilEdit::PlaceCopies { placement } => {
                return self.apply_placement(&placement).map(|_| ());
            }
            StencilEdit::SetSheet { width, height } => {
                self.width = width;
                self.height = height;
            }
        }
        self.validate()?;
        if checks_production || !self.mat_assignments.is_empty() {
            production::check_production(self)?;
        }
        Ok(())
    }
}

fn validate_sheet(width: f64, height: f64) -> Result<(), String> {
    if !(MIN_SHEET_MM..=MAX_SHEET_MM).contains(&width)
        || !(MIN_SHEET_MM..=MAX_SHEET_MM).contains(&height)
    {
        return Err(format!(
            "stencil sheet dimensions must be {MIN_SHEET_MM} to {MAX_SHEET_MM} millimetres"
        ));
    }
    Ok(())
}

fn decode_path(path: &PathData) -> Result<BezPath, String> {
    let elements = path.segments();
    if elements.len() < 3
        || elements[0].command != b'M'
        || elements.last().is_none_or(|end| end.command != b'Z')
        || elements[1..elements.len() - 1]
            .iter()
            .any(|part| matches!(part.command, b'M' | b'Z'))
    {
        return Err("a stencil contour requires one explicit closed path".into());
    }
    let mut result = BezPath::new();
    for element in elements {
        let at = |i: usize| {
            Point::new(
                element.coordinates[i].value,
                element.coordinates[i + 1].value,
            )
        };
        match element.command {
            b'M' => result.move_to(at(0)),
            b'L' => result.line_to(at(0)),
            b'Q' => result.quad_to(at(0), at(2)),
            b'C' => result.curve_to(at(0), at(2), at(4)),
            b'Z' => result.close_path(),
            _ => unreachable!("validated editable path command"),
        }
    }
    Ok(result)
}

fn encode_path(path: &BezPath) -> Result<PathData, String> {
    let mut result = String::new();
    for element in path.elements() {
        match element {
            PathEl::MoveTo(a) => write!(result, "M{} {} ", a.x, a.y),
            PathEl::LineTo(a) => write!(result, "L{} {} ", a.x, a.y),
            PathEl::QuadTo(a, b) => write!(result, "Q{} {} {} {} ", a.x, a.y, b.x, b.y),
            PathEl::CurveTo(a, b, c) => {
                write!(result, "C{} {} {} {} {} {} ", a.x, a.y, b.x, b.y, c.x, c.y)
            }
            PathEl::ClosePath => write!(result, "Z"),
        }
        .expect("writes to String cannot fail");
    }
    PathData::try_from(result)
}

impl Document {
    pub(crate) fn trace_stencil_base64(
        &mut self,
        image: &str,
        threshold: u8,
        dpi: f64,
        replace: bool,
    ) -> Result<(), String> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        self.require_stencil_destination(replace)?;
        if image.len()
            > base64::encoded_len(MAX_STENCIL_INPUT_BYTES, true).expect("stencil byte cap fits")
        {
            return Err(format!(
                "stencil image exceeds {MAX_STENCIL_INPUT_BYTES} bytes"
            ));
        }
        let bytes = STANDARD
            .decode(image)
            .map_err(|_| "stencil image_data requires base64 PNG or JPEG")?;
        self.trace_stencil(&bytes, threshold, dpi, replace)
    }

    pub(crate) fn import_stencil(&mut self, svg: &str, replace: bool) -> Result<(), String> {
        self.require_stencil_destination(replace)?;
        self.stencil = Some(std::sync::Arc::new(vector::import(svg)?));
        Ok(())
    }

    pub(crate) fn trace_stencil(
        &mut self,
        bytes: &[u8],
        threshold: u8,
        dpi: f64,
        replace: bool,
    ) -> Result<(), String> {
        self.require_stencil_destination(replace)?;
        self.stencil = Some(std::sync::Arc::new(raster::trace(bytes, threshold, dpi)?));
        Ok(())
    }

    fn require_stencil_destination(&self, replace: bool) -> Result<(), String> {
        if self.stencil.is_some() && !replace {
            return Err(
                "a stencil already exists; use explicit replace to overwrite its artwork".into(),
            );
        }
        Ok(())
    }

    pub(crate) fn edit_stencil(&mut self, edit: StencilEdit) -> Result<(), String> {
        let stencil = self.stencil.as_mut().ok_or("document has no stencil")?;
        std::sync::Arc::make_mut(stencil).edit(edit)
    }

    pub fn read_stencil(&self) -> Result<Value, String> {
        let stencil = self.stencil.as_ref().ok_or("document has no stencil")?;
        let mut shapes = Vec::with_capacity(stencil.shapes.len());
        let mut contour_count = 0;
        for shape in &stencil.shapes {
            let mut contours = Vec::with_capacity(shape.contours.len());
            for contour in &shape.contours {
                let path = decode_path(&contour.path)?;
                let area = path.area();
                let bounds = path.bounding_box();
                let winding = if area > 0.0 {
                    "clockwise"
                } else {
                    "counterclockwise"
                };
                contours.push(json!({
                    "id": contour.id,
                    "d": contour.path,
                    "points": contour.path.points(),
                    "winding": winding,
                    "signed_area_mm2": area,
                    "bounds": [bounds.x0, bounds.y0, bounds.x1, bounds.y1]
                }));
            }
            contour_count += contours.len();
            shapes.push(json!({"piece":shape.piece_id(),"rule":shape.rule,"contours":contours}));
        }
        Ok(json!({
            "unit": "mm",
            "width": stencil.width,
            "height": stencil.height,
            "contour_count": contour_count,
            "shapes": shapes
        }))
    }

    pub fn stencil_svg(&self) -> Result<String, String> {
        let stencil = self.stencil.as_ref().ok_or("document has no stencil")?;
        let (width, height) = (stencil.width, stencil.height);
        let mut svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"0 0 {width} {height}\">\n"
        );
        svg.push_str("<g fill=\"none\" stroke=\"#000000\" stroke-width=\"0.1\">\n");
        write_stencil_paths(stencil, &mut svg);
        svg.push_str("</g>\n</svg>\n");
        Ok(svg)
    }
}

fn write_stencil_paths(stencil: &Stencil, svg: &mut String) {
    for (index, shape) in stencil.shapes.iter().enumerate() {
        let rule = match shape.rule {
            FillRule::Evenodd => "evenodd",
            FillRule::Nonzero => "nonzero",
        };
        write!(
            svg,
            "<path id=\"silhouette-{}\" fill-rule=\"{rule}\" d=\"",
            index + 1
        )
        .expect("writes to String cannot fail");
        for (part, contour) in shape.contours.iter().enumerate() {
            if part != 0 {
                svg.push(' ');
            }
            svg.push_str(contour.path.as_str());
        }
        svg.push_str("\"/>\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
    }

    fn check_bounds(contour: &Value, expected: [f64; 4]) {
        for (index, value) in expected.into_iter().enumerate() {
            near(contour["bounds"][index].as_f64().unwrap(), value);
        }
    }

    #[test]
    fn diagonal_raster_islands_and_holes_trace_exact_pixel_edges() {
        let pixel = |x, y| {
            let outer = (2..10).contains(&x) && (2..10).contains(&y);
            let hole = (4..8).contains(&x) && (4..8).contains(&y);
            let diagonal = (10..14).contains(&x) && (10..14).contains(&y);
            if (outer && !hole) || diagonal {
                [0, 0, 0, 255]
            } else {
                [0, 0, 0, 0]
            }
        };
        let image = (0..21)
            .flat_map(|y| (0..26).flat_map(move |x| pixel(x, y)))
            .collect();
        let bytes = crate::png_render::encode_png(26, 21, image).unwrap();
        let mut document = Document::new(1, 1).unwrap();
        document.trace_stencil(&bytes, 128, 96.0, false).unwrap();
        let data = document.read_stencil().unwrap();
        let scale = 25.4 / 96.0;
        near(data["width"].as_f64().unwrap(), 26.0 * scale);
        near(data["height"].as_f64().unwrap(), 21.0 * scale);
        assert_eq!(data["contour_count"], 3);
        let shape = &data["shapes"][0];
        assert_eq!(shape["rule"], "evenodd");
        let contours = shape["contours"].as_array().unwrap();
        for (contour, (edges, area)) in contours.iter().zip([
            ([2.0, 2.0, 10.0, 10.0], 64.0),
            ([4.0, 4.0, 8.0, 8.0], -16.0),
            ([10.0, 10.0, 14.0, 14.0], 16.0),
        ]) {
            check_bounds(contour, edges.map(|point| point * scale));
            near(
                contour["signed_area_mm2"].as_f64().unwrap(),
                area * scale * scale,
            );
            assert_eq!(contour["points"].as_array().unwrap().len(), 4);
            assert!(contour["d"].as_str().unwrap().ends_with('Z'));
        }
        assert!(document.trace_stencil(&bytes, 128, 96.0, false).is_err());
        document.trace_stencil(&bytes, 128, 192.0, true).unwrap();
        near(
            document.read_stencil().unwrap()["width"].as_f64().unwrap(),
            13.0 * scale,
        );
    }

    #[test]
    fn vector_stencil_maps_viewbox_and_keeps_editable_curves() {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="2in" height="2.54cm"
            viewBox="10 20 96 96" preserveAspectRatio="xMaxYMin meet">
          <g transform="translate(2 3)">
           <path fill-rule="evenodd" d="M20 30 L50 30 L50 60 L20 60 Z M30 40 L40 40 L40 50 L30 50 Z"/>
           <ellipse cx="75" cy="75" rx="10" ry="8"/>
          </g></svg>"#;
        let mut document = Document::new(1, 1).unwrap();
        document.import_stencil(source, false).unwrap();
        let data = document.read_stencil().unwrap();
        near(data["width"].as_f64().unwrap(), 50.8);
        near(data["height"].as_f64().unwrap(), 25.4);
        assert_eq!(data["contour_count"], 3);
        let scale = 25.4 / 96.0;
        let compound = &data["shapes"][0];
        assert_eq!(compound["rule"], "evenodd");
        check_bounds(
            &compound["contours"][0],
            [108.0, 13.0, 138.0, 43.0].map(|n| n * scale),
        );
        check_bounds(
            &compound["contours"][1],
            [118.0, 23.0, 128.0, 33.0].map(|n| n * scale),
        );
        let ellipse = &data["shapes"][1]["contours"][0];
        assert!(ellipse["d"].as_str().unwrap().contains('C'));

        let mut reimported = Document::new(1, 1).unwrap();
        let svg = document.stencil_svg().unwrap();
        assert!(svg.contains("width=\"50.8mm\" height=\"25.4mm\""));
        assert_eq!(svg.matches("<path ").count(), 2);
        reimported.import_stencil(&svg, false).unwrap();
        let reopened = reimported.read_stencil().unwrap();
        assert_eq!(reopened["contour_count"], 3);
        assert_eq!(reopened["shapes"][0]["rule"], "evenodd");
        check_bounds(
            &reopened["shapes"][0]["contours"][0],
            [108.0, 13.0, 138.0, 43.0].map(|n| n * scale),
        );

        let no_aspect = source.replace("xMaxYMin meet", "none");
        document.import_stencil(&no_aspect, true).unwrap();
        let stretched = document.read_stencil().unwrap();
        check_bounds(
            &stretched["shapes"][0]["contours"][0],
            [24.0, 13.0, 84.0, 43.0].map(|n| n * scale),
        );
        let clipped = source.replace("xMaxYMin meet", "xMidYMid slice");
        assert!(
            document
                .import_stencil(&clipped, true)
                .unwrap_err()
                .contains("outside")
        );
        assert_eq!(document.read_stencil().unwrap(), stretched);
    }

    #[test]
    fn stencil_class_keeps_transforms_dimensions_and_qualified_cut_topology() {
        let source = r##"<svg xmlns="http://www.w3.org/2000/svg" class="card" width="80mm" height="50mm" viewBox="0 0 40 25">
          <g class="structure" data-layer="cut" style="display:inline" fill="none" stroke="#232323" transform="translate(2 3)">
            <path class="detail" data-kind="cut" d="M1 1 H16 V16 H1 Z M4 5 H10 V10 H4 Z"/>
            <rect class="covered" style="display:none" x="1" y="1" width="1" height="1"/>
            <path class="unpainted" stroke-width="0" d="M20 1 H24 V7 H20 Z"/>
          </g>
        </svg>"##;
        let art = source.replace("80mm", "80").replace("50mm", "50");
        assert!(Document::from_svg(&art).unwrap_err().contains("class"));
        let mut doc = Document::new(1, 1).unwrap();
        doc.import_stencil(source, false).unwrap();
        let view = doc.read_stencil().unwrap();
        assert!((view["width"].as_f64().unwrap() - 80.0).abs() < 1e-8);
        assert!((view["height"].as_f64().unwrap() - 50.0).abs() < 1e-8);
        assert_eq!(view["contour_count"], 2);
        assert_eq!(view["shapes"][0]["rule"], "evenodd");
        check_bounds(&view["shapes"][0]["contours"][0], [6.0, 8.0, 36.0, 38.0]);
        check_bounds(&view["shapes"][0]["contours"][1], [12.0, 16.0, 24.0, 26.0]);
        for override_rule in [
            source.replace("class=\"card\"", "class=\"card\" fill-rule=\"nonzero\""),
            source.replace(
                "data-kind=\"cut\"",
                "style=\"fill-rule:nonzero\" data-kind=\"cut\"",
            ),
            source
                .replace("data-layer=\"cut\"", "")
                .replace("data-kind=\"cut\"", ""),
            source.replace("fill=\"none\"", "fill=\"black\""),
        ] {
            doc.import_stencil(&override_rule, true).unwrap();
            assert_eq!(doc.read_stencil().unwrap()["shapes"][0]["rule"], "nonzero");
        }
    }

    #[test]
    fn stencil_rejects_noncut_metadata_active_svg_and_lossy_strokes() {
        let mut doc = Document::new(1, 1).unwrap();
        let wrap = |markup| {
            format!(r#"<svg width="32mm" height="20mm" viewBox="0 0 32 20">{markup}</svg>"#)
        };
        doc.import_stencil(
            &wrap(r#"<rect x="2" y="2" width="12" height="10"/>"#),
            false,
        )
        .unwrap();
        let before = doc.read_stencil().unwrap();
        for (geometry, diagnostic) in [
            (
                r#"<rect class="boundary" data-kind="engrave" x="2" y="2" width="12" height="10"/>"#,
                "non-cut",
            ),
            (
                r#"<g data-layer="guide"><rect x="2" y="2" width="12" height="10"/></g>"#,
                "non-cut",
            ),
            (
                r#"<rect class="boundary" onclick="x()" x="2" y="2" width="12" height="10"/>"#,
                "onclick",
            ),
            (
                r#"<style>.boundary { display: none }</style><rect class="boundary" x="2" y="2" width="12" height="10"/>"#,
                "unsupported SVG element",
            ),
            (
                r#"<rect class="boundary" style="display:contents" x="2" y="2" width="12" height="10"/>"#,
                "display",
            ),
            (
                r#"<rect class="boundary" style="filter:url(#f)" x="2" y="2" width="12" height="10"/>"#,
                "style property",
            ),
            (
                r#"<rect class="boundary" fill="none" stroke="black" stroke-dasharray="2 2" x="2" y="2" width="12" height="10"/>"#,
                "dashed stroke",
            ),
        ] {
            let error = doc.import_stencil(&wrap(geometry), true).unwrap_err();
            assert!(error.contains(diagnostic), "{error}");
            assert_eq!(doc.read_stencil().unwrap(), before);
        }
    }

    #[test]
    fn stroke_only_svg_requires_closed_cutting_paths() {
        let mut document = Document::new(1, 1).unwrap();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm"
            viewBox="0 0 40 20"><path d="M1 1 Q15 20 20 1" fill="none" stroke="black"/></svg>"#;
        assert!(
            document
                .import_stencil(svg, false)
                .unwrap_err()
                .contains("closed")
        );
        let closed = svg.replace("20 1\"", "20 1 Z\"");
        document.import_stencil(&closed, false).unwrap();
        let data = document.read_stencil().unwrap();
        assert_eq!(data["contour_count"], 1);
        assert_eq!(
            data["shapes"][0]["contours"][0]["points"][1]["role"],
            "control"
        );
    }
}
