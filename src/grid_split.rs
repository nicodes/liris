use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{Document, Layer, Shape, valid_dimension, valid_layer_id};

pub const MAX_DRAW_GRID_CELLS: usize = 256;
pub const MAX_DRAW_GRID_AXIS: usize = 64;
const MAX_PREFIX_BYTES: usize = 64;
const MAX_ORIGIN: f64 = 1.0e12;

/// Replaces one plain Draw rectangle with a rectangular grid of editable cells.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DrawGridSplit {
    id: String,
    rows: usize,
    columns: usize,
    #[serde(default)]
    row_gutter: f64,
    #[serde(default)]
    column_gutter: f64,
    prefix: Option<String>,
}

impl DrawGridSplit {
    pub(crate) fn id_mut(&mut self) -> &mut String {
        &mut self.id
    }
}

/// Read-only grid geometry with fresh layer IDs in stacking order.
#[derive(Debug, Serialize)]
pub struct DrawGridSplitPlan {
    source: String,
    source_bounds: [f64; 4],
    source_stack_index: usize,
    rows: usize,
    columns: usize,
    row_gutter: f64,
    column_gutter: f64,
    cell_size: [f64; 2],
    cells: Vec<Cell>,
    selection: String,
    paint: Paint,
}

#[derive(Debug, Serialize)]
struct Cell {
    id: String,
    row: usize,
    column: usize,
    bounds: [f64; 4],
}

#[derive(Debug, Serialize)]
struct Paint {
    fill: String,
    stroke: String,
    stroke_width: f64,
    opacity: f64,
}

fn axis(origin: f64, extent: f64, count: usize, gutter: f64) -> Result<(f64, Vec<f64>), String> {
    if !gutter.is_finite() || gutter < 0.0 {
        return Err("Grid gutters must be finite and nonnegative.".into());
    }
    if origin.abs() > MAX_ORIGIN || !origin.is_finite() {
        return Err("The source origin exceeds the grid coordinate limit.".into());
    }
    let count_px = count as f64;
    let cell = (extent - (count_px - 1.0) * gutter) / count_px;
    if !valid_dimension(cell) {
        return Err(
            "Grid gutters and counts must leave each cell at least 1 px wide and high.".into(),
        );
    }
    let step = if count > 1 { cell + gutter } else { cell };
    let starts: Vec<_> = (0..count).map(|i| step.mul_add(i as f64, origin)).collect();
    if gutter > 0.0 && starts.windows(2).any(|pair| pair[1] <= pair[0] + cell) {
        return Err("The gutter is too small to represent at the source coordinates.".into());
    }
    Ok((cell, starts))
}

fn intersects(board: &crate::Artboard, layer: &Layer) -> bool {
    let margin = if layer.stroke == "none" {
        0.0
    } else {
        layer.stroke_width * 0.5
    };
    layer.x - margin < board.x + board.width
        && layer.x + layer.width + margin > board.x
        && layer.y - margin < board.y + board.height
        && layer.y + layer.height + margin > board.y
}

impl Document {
    fn grid_source(&self, id: &str) -> Result<(usize, &Layer), String> {
        self.require_root_layer(id, "split into a grid")?;
        let index = self.unlocked_index(id)?;
        let layer = &self.layers[index];
        if !matches!(layer.kind, Shape::Rectangle) || !layer.visible {
            return Err("Choose a visible, square-cornered rectangle.".into());
        }
        if layer.transform.is_some()
            || !layer.blend.is_normal()
            || layer.gradient.is_some()
            || layer.pattern.is_some()
            || layer.fill_token.is_some()
            || layer.stroke_token.is_some()
            || !layer.stroke_style.dashes.is_empty()
            || !layer.effects.is_empty()
            || layer.envelope.is_some()
            || layer.instance.is_some()
            || layer.guide
            || layer.adjustment.is_some()
            || layer.keep_area
        {
            return Err("Grid split requires an untransformed rectangle with normal blending, solid paint and no live effects.".into());
        }
        if layer.span.is_some()
            || !layer.keyframes.is_empty()
            || layer.editorial_label.is_some()
            || self.has_linked_audio(id)
            || self.has_saved_video_track_placement(id)
            || self.motion_controlled_layer(id)
            || self.motion_scene.is_some()
            || !self.expressions.is_empty()
            || self.multicam.as_ref().is_some_and(|rig| rig.owns_layer(id))
        {
            return Err(
                "Grid split cannot replace a timed, tracked, or motion-dependent rectangle.".into(),
            );
        }
        if self.components.clipboard_member(id)
            || self.component_incompatible_compound_node(id)
            || self.publication.is_some()
            || self.layer_comps.mentions_layer(id)
            || self
                .interactions
                .iter()
                .any(|interaction| interaction.id == id)
        {
            return Err("Grid split cannot replace rectangle artwork referenced by another document feature.".into());
        }
        if self
            .artboards()
            .iter()
            .any(|board| board.locked && intersects(board, layer))
        {
            return Err("The rectangle intersects a locked artboard.".into());
        }
        Ok((index, layer))
    }

    /// Previews a complete rectangle replacement without editing the document.
    pub fn preview_draw_grid_split(
        &self,
        edit: &DrawGridSplit,
    ) -> Result<DrawGridSplitPlan, String> {
        let id = self.resolve_selection(&edit.id)?;
        let (index, source) = self.grid_source(id)?;
        let cells = edit.rows.checked_mul(edit.columns);
        if !(1..=MAX_DRAW_GRID_AXIS).contains(&edit.rows)
            || !(1..=MAX_DRAW_GRID_AXIS).contains(&edit.columns)
            || cells.is_none_or(|cells| !(2..=MAX_DRAW_GRID_CELLS).contains(&cells))
        {
            return Err(format!(
                "Grid split needs 1–{MAX_DRAW_GRID_AXIS} rows and columns and 2–{MAX_DRAW_GRID_CELLS} total cells."
            ));
        }
        let prefix = edit.prefix.clone().unwrap_or_else(|| format!("{id}-grid"));
        if prefix.len() > MAX_PREFIX_BYTES || !valid_layer_id(&prefix) {
            return Err("Use a valid layer ID prefix of at most 64 ASCII characters.".into());
        }
        let (width, xs) = axis(source.x, source.width, edit.columns, edit.column_gutter)?;
        let (height, ys) = axis(source.y, source.height, edit.rows, edit.row_gutter)?;
        let occupied: HashSet<_> = self
            .layers
            .iter()
            .map(|item| item.id.as_str())
            .chain(self.groups.iter().map(|group| group.id.as_str()))
            .collect();
        let mut cells = Vec::with_capacity(edit.rows * edit.columns);
        for (row, &y) in ys.iter().enumerate() {
            for (column, &x) in xs.iter().enumerate() {
                let row = row + 1;
                let column = column + 1;
                let id = format!("{prefix}-r{row}-c{column}");
                if occupied.contains(id.as_str()) || self.layer_comps.mentions_layer(&id) {
                    return Err(format!(
                        "Grid cell ID {id:?} is already in use. Choose a different prefix."
                    ));
                }
                cells.push(Cell {
                    id,
                    row,
                    column,
                    bounds: [x, y, width, height],
                });
            }
        }
        Ok(DrawGridSplitPlan {
            source: id.to_owned(),
            source_bounds: [source.x, source.y, source.width, source.height],
            source_stack_index: index,
            rows: edit.rows,
            columns: edit.columns,
            row_gutter: edit.row_gutter,
            column_gutter: edit.column_gutter,
            cell_size: [width, height],
            selection: cells[0].id.clone(),
            cells,
            paint: Paint {
                fill: source.fill.clone(),
                stroke: source.stroke.clone(),
                stroke_width: source.stroke_width,
                opacity: source.opacity,
            },
        })
    }

    pub(crate) fn split_draw_grid(&mut self, edit: &DrawGridSplit) -> Result<(), String> {
        let plan = self.preview_draw_grid_split(edit)?;
        let index = plan.source_stack_index;
        let source = &self.layers[index];
        let mut layers = Vec::with_capacity(plan.cells.len());
        for cell in plan.cells {
            let [x, y, width, height] = cell.bounds;
            let mut layer = source.clone();
            layer.id = cell.id;
            layer.x = x;
            layer.y = y;
            layer.width = width;
            layer.height = height;
            layer.validate()?;
            layers.push(layer);
        }
        self.layers.splice(index..=index, layers);
        self.selection = Some(plan.selection);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rectangle(id: &str, x: f64, y: f64, width: f64, height: f64) -> serde_json::Value {
        json!({"op":"create","id":id,"kind":"rectangle","x":x,"y":y,"width":width,"height":height,
            "fill":"#348b83","stroke":"#111111","stroke_width":2,"opacity":0.6})
    }

    fn fixture() -> Document {
        let mut doc = Document::new(120, 74).unwrap();
        doc.edit(&[
            rectangle("below", 0.0, 0.0, 120.0, 74.0),
            rectangle("panel", 12.0, 10.0, 44.0, 30.0),
            rectangle("above", 20.0, 20.0, 10.0, 10.0),
            json!({"op":"select","id":"panel"}),
        ])
        .unwrap();
        doc
    }

    fn input(id: &str) -> DrawGridSplit {
        DrawGridSplit {
            id: id.into(),
            rows: 2,
            columns: 3,
            row_gutter: 6.0,
            column_gutter: 4.0,
            prefix: None,
        }
    }

    #[test]
    fn ordered_cells_replace_the_source_at_its_old_stack_position_with_original_paint() {
        let mut doc = fixture();
        let edit = input("@selection");
        let before = doc.inspect();
        let plan = doc.preview_draw_grid_split(&edit).unwrap();
        assert_eq!(doc.inspect(), before);
        assert_eq!(plan.source_stack_index, 1);
        assert_eq!(plan.cell_size, [12.0, 12.0]);
        assert_eq!(
            plan.cells
                .iter()
                .map(|cell| cell.bounds)
                .collect::<Vec<_>>(),
            [
                [12.0, 10.0, 12.0, 12.0],
                [28.0, 10.0, 12.0, 12.0],
                [44.0, 10.0, 12.0, 12.0],
                [12.0, 28.0, 12.0, 12.0],
                [28.0, 28.0, 12.0, 12.0],
                [44.0, 28.0, 12.0, 12.0],
            ]
        );
        doc.edit(&[json!({"op":"split_draw_grid","edit":edit})])
            .unwrap();
        assert_eq!(doc.layers.len(), 8);
        assert_eq!(doc.layers[0].id, "below");
        assert_eq!(doc.layers[7].id, "above");
        assert!(doc.layer_index("panel").is_err());
        assert_eq!(doc.selection.as_deref(), Some("panel-grid-r1-c1"));
        for (layer, cell) in doc.layers[1..7].iter().zip(plan.cells) {
            assert_eq!(&layer.id, &cell.id);
            assert_eq!(layer.fill, "#348b83");
            assert_eq!(layer.stroke, "#111111");
            assert_eq!(layer.stroke_width, 2.0);
            assert_eq!(layer.opacity, 0.6);
        }
    }

    #[test]
    fn guards_fractional_bounds_invalid_counts_gutters_and_collisions() {
        let mut doc = fixture();
        doc.edit(&[
            rectangle("fractional", 4.5, -12.0, 53.25, 39.5),
            rectangle("panel-grid-r1-c1", 5.0, 5.0, 8.0, 8.0),
        ])
        .unwrap();
        let mut fractional = input("fractional");
        fractional.rows = 3;
        fractional.columns = 2;
        fractional.row_gutter = 1.25;
        fractional.column_gutter = 2.5;
        let plan = doc.preview_draw_grid_split(&fractional).unwrap();
        let [x, y, w, h] = plan.cells[5].bounds;
        assert_eq!(x + w, 57.75);
        assert!((y + h - 27.5).abs() < 1e-10);
        for invalid in [
            input("panel"),
            DrawGridSplit {
                prefix: Some("fresh".into()),
                rows: usize::MAX,
                ..input("panel")
            },
            DrawGridSplit {
                prefix: Some("fresh".into()),
                rows: 32,
                columns: 32,
                ..input("panel")
            },
            DrawGridSplit {
                prefix: Some("fresh".into()),
                rows: 1,
                columns: 1,
                ..input("panel")
            },
            DrawGridSplit {
                prefix: Some("fresh".into()),
                row_gutter: -1.0,
                ..input("panel")
            },
            DrawGridSplit {
                prefix: Some("fresh".into()),
                row_gutter: f64::INFINITY,
                ..input("panel")
            },
            DrawGridSplit {
                prefix: Some("fresh".into()),
                column_gutter: 23.0,
                ..input("panel")
            },
        ] {
            assert!(
                doc.preview_draw_grid_split(&invalid).is_err(),
                "{invalid:?}"
            );
        }
        assert!(
            doc.preview_draw_grid_split(&DrawGridSplit {
                prefix: Some("fresh".into()),
                ..input("panel")
            })
            .is_ok()
        );
    }

    #[test]
    fn guarded_sources_keep_their_membership_and_geometry() {
        let original = fixture();
        for change in [
            json!({"op":"set","id":"panel","locked":true}),
            json!({"op":"transform","id":"panel","matrix":[1,0,0,1,2,1]}),
            json!({"op":"group","id":"group","members":["panel","above"]}),
            json!({"op":"edit_layer_comps","edit":{"action":"capture","id":"saved","name":"Saved view"}}),
        ] {
            let mut doc = original.clone();
            doc.edit(&[change]).unwrap();
            let before = doc.inspect();
            assert!(
                doc.edit(&[json!({"op":"split_draw_grid","edit":input("panel")})])
                    .is_err()
            );
            assert_eq!(doc.inspect(), before);
        }
    }
}
