//! Physical placement of complete editable stencil pieces.
use std::collections::BTreeSet;

use kurbo::{Affine, BezPath, Rect, Shape};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    BOUND_TOLERANCE, Contour, MAX_PATH_BYTES, MAX_SHEET_MM, MAX_STENCIL_COMMANDS,
    MAX_STENCIL_CONTOURS, Silhouette, Stencil, decode_path, encode_path,
    production::check_production,
};
use crate::Document;

const MAX_SELECTION: usize = 16;
const MAX_REPEAT: usize = 32;
const MAX_GENERATED: usize = 96;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Placement {
    pieces: Vec<String>,
    gap_mm: f64,
    operation: Operation,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
enum Operation {
    Array { axis: Axis, count: usize },
    Mirror { side: Side },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Side {
    Left,
    Right,
    Above,
    Below,
}

fn bounds(rect: Rect) -> [f64; 4] {
    [rect.x0, rect.y0, rect.x1, rect.y1]
}

fn new_id(used: &mut BTreeSet<String>, prefix: &str, next: &mut usize) -> String {
    loop {
        let candidate = format!("{prefix}-{next}");
        *next += 1;
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
}

impl Placement {
    fn transforms(&self, bounds: Rect) -> Result<Vec<Affine>, String> {
        if !(0.0..=MAX_SHEET_MM).contains(&self.gap_mm) {
            return Err("Stencil placement gap must be finite and between 0 and 10000 mm".into());
        }
        let gap = self.gap_mm;
        match self.operation {
            Operation::Array { axis, count } => {
                if !(2..=MAX_REPEAT).contains(&count) {
                    return Err(format!(
                        "Stencil array count includes the original and must be between 2 and {MAX_REPEAT}"
                    ));
                }
                let step = match axis {
                    Axis::Horizontal => [bounds.width() + gap, 0.0],
                    Axis::Vertical => [0.0, bounds.height() + gap],
                };
                Ok((1..count)
                    .map(|i| Affine::translate((step[0] * i as f64, step[1] * i as f64)))
                    .collect())
            }
            Operation::Mirror { side } => {
                let matrix = match side {
                    Side::Left => [-1.0, 0.0, 0.0, 1.0, 2.0 * bounds.x0 - gap, 0.0],
                    Side::Right => [-1.0, 0.0, 0.0, 1.0, 2.0 * bounds.x1 + gap, 0.0],
                    Side::Above => [1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * bounds.y0 - gap],
                    Side::Below => [1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * bounds.y1 + gap],
                };
                Ok(vec![Affine::new(matrix)])
            }
        }
    }
}

struct Source<'a> {
    shape: &'a Silhouette,
    paths: Vec<BezPath>,
    bounds: Rect,
}

impl Stencil {
    pub(super) fn apply_placement(&mut self, placement: &Placement) -> Result<Value, String> {
        let (copies, report) = self.plan_placement(placement)?;
        let original_len = self.shapes.len();
        self.shapes.extend(copies);
        if let Err(error) = self.validate().and_then(|()| check_production(self)) {
            self.shapes.truncate(original_len);
            return Err(error);
        }
        Ok(report)
    }

    fn plan_placement(&self, placement: &Placement) -> Result<(Vec<Silhouette>, Value), String> {
        if placement.pieces.is_empty() || placement.pieces.len() > MAX_SELECTION {
            return Err(format!(
                "Choose between 1 and {MAX_SELECTION} whole stencil pieces"
            ));
        }
        let mut distinct = BTreeSet::new();
        let mut sources = Vec::new();
        for id in &placement.pieces {
            if !distinct.insert(id) {
                return Err(format!("Repeated stencil piece ID {id:?}"));
            }
            let shape = self
                .shapes
                .iter()
                .find(|shape| shape.piece_id() == id)
                .ok_or_else(|| format!("Unknown stencil piece {id:?}; select a whole piece ID"))?;
            let paths = shape
                .contours
                .iter()
                .map(|contour| decode_path(&contour.path))
                .collect::<Result<Vec<_>, _>>()?;
            let bounds = paths
                .iter()
                .map(Shape::bounding_box)
                .reduce(|bounds, next| bounds.union(next))
                .ok_or("Stencil pieces need a closed outline")?;
            sources.push(Source {
                shape,
                paths,
                bounds,
            });
        }
        let selected_bounds = sources
            .iter()
            .map(|source| source.bounds)
            .reduce(|bounds, next| bounds.union(next))
            .expect("nonempty selection");
        let transforms = placement.transforms(selected_bounds)?;
        let generated = sources.len() * transforms.len();
        if generated > MAX_GENERATED {
            return Err(format!(
                "Stencil placement adds at most {MAX_GENERATED} pieces per edit"
            ));
        }
        let all_contours = self.shapes.iter().flat_map(|shape| &shape.contours);
        let added_contours = sources
            .iter()
            .map(|source| source.paths.len())
            .sum::<usize>()
            * transforms.len();
        let added_commands = sources
            .iter()
            .flat_map(|source| &source.paths)
            .map(|path| path.elements().len())
            .sum::<usize>()
            * transforms.len();
        let (count, commands, mut bytes) =
            all_contours
                .clone()
                .fold((0, 0, 0), |(count, commands, bytes), contour| {
                    (
                        count + 1,
                        commands + contour.path.segments().len(),
                        bytes + contour.path.as_str().len(),
                    )
                });
        if count + added_contours > MAX_STENCIL_CONTOURS
            || commands + added_commands > MAX_STENCIL_COMMANDS
        {
            return Err("Stencil placement exceeds the closed contour geometry budget".into());
        }
        let mut used = all_contours
            .map(|contour| contour.id.clone())
            .chain(self.shapes.iter().map(|shape| shape.piece_id().to_owned()))
            .collect::<BTreeSet<_>>();
        let (mut next_piece, mut next_contour) = (1, 1);
        let mut copies = Vec::with_capacity(generated);
        let mut rows = Vec::with_capacity(generated);
        for (i, matrix) in transforms.into_iter().enumerate() {
            let box_on_sheet = matrix.transform_rect_bbox(selected_bounds);
            if box_on_sheet.x0 < -BOUND_TOLERANCE
                || box_on_sheet.y0 < -BOUND_TOLERANCE
                || box_on_sheet.x1 > self.width + BOUND_TOLERANCE
                || box_on_sheet.y1 > self.height + BOUND_TOLERANCE
            {
                return Err(format!(
                    "Copy {} is outside the original {} × {} mm stock",
                    i + 1,
                    self.width,
                    self.height
                ));
            }
            for source in &sources {
                let piece = new_id(&mut used, "piece-copy", &mut next_piece);
                let mut contours = Vec::with_capacity(source.paths.len());
                for path in &source.paths {
                    let path = encode_path(&(matrix * path.clone()))?;
                    bytes += path.as_str().len();
                    if bytes > MAX_PATH_BYTES {
                        return Err(
                            "Stencil placement exceeds the closed contour data budget".into()
                        );
                    }
                    contours.push(Contour {
                        id: new_id(&mut used, "contour-copy", &mut next_contour),
                        path,
                    });
                }
                rows.push(json!({
                    "id":piece,"source":source.shape.piece_id(),"copy":i+1,
                    "bounds_mm":bounds(matrix.transform_rect_bbox(source.bounds)),
                    "transform":matrix.as_coeffs(),"automatic_stock":true,
                    "contours":contours.iter().map(|contour| &contour.id).collect::<Vec<_>>(),
                }));
                copies.push(Silhouette {
                    piece: Some(piece),
                    rule: source.shape.rule,
                    contours,
                });
            }
        }
        Ok((
            copies,
            json!({
                "unit":"mm","operation":placement.operation,"pieces":placement.pieces,"gap_mm":placement.gap_mm,
                "source_bounds_mm":bounds(selected_bounds),"stock_size_mm":[self.width,self.height],
                "added_pieces":generated,"added_contours":added_contours,"copies":rows,
            }),
        ))
    }
}

impl Document {
    pub(crate) fn preview_stencil_placement(&self, placement: &Placement) -> Result<Value, String> {
        let mut copy = self
            .stencil
            .as_deref()
            .ok_or("Document has no stencil")?
            .clone();
        copy.apply_placement(placement)
    }
}
