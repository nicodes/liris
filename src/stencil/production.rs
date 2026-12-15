use kurbo::{Point, Rect, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Stencil, validate_sheet};

mod exchange;
mod geometry;

pub const STENCIL_FLATTEN_MM: f64 = 0.01;
pub const MAX_STENCIL_KERF_MM: f64 = 5.0;
pub const MAX_STENCIL_SHEETS: usize = 128;
pub const MAX_STENCIL_KERF_VERTICES: usize = 1024;
const MAX_LAYOUT_VERTICES: usize = 262_144;
const EPSILON: f64 = 1e-7;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StencilProduction {
    pub kerf: f64,
    pub kerf_mode: StencilKerfMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tiles: Option<StencilTiles>,
    pub registration: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StencilKerfMode {
    #[default]
    Merge,
    Separate,
}

#[derive(Default, Serialize)]
struct TopologyChanges {
    source_contours: usize,
    filled_boundaries: usize,
    prepared_paths: usize,
    collapsed_holes: Vec<HoleChange>,
    retained_holes: Vec<HoleChange>,
    combined_material: Vec<MaterialChange>,
}

#[derive(Serialize)]
struct HoleChange {
    source_shape: usize,
    bounds: [f64; 4],
}

#[derive(Serialize)]
struct MaterialChange {
    prepared_path: usize,
    source_regions: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StencilTiles {
    pub width: f64,
    pub height: f64,
    pub overlap: f64,
}

impl StencilProduction {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn tiles(self, width: f64, height: f64) -> Result<Grid, String> {
        if !(0.0..=MAX_STENCIL_KERF_MM).contains(&self.kerf) {
            return Err(format!(
                "kerf must be 0 to {MAX_STENCIL_KERF_MM} millimetres"
            ));
        }
        let Some(tile) = self.tiles else {
            return Ok(Grid {
                width,
                height,
                overlap: 0.0,
                columns: 1,
                rows: 1,
            });
        };
        validate_sheet(tile.width, tile.height)?;
        if !tile.overlap.is_finite()
            || tile.overlap < 0.0
            || tile.overlap >= tile.width.min(tile.height)
        {
            return Err(
                "sheet overlap must be nonnegative and smaller than both stock dimensions".into(),
            );
        }
        let count = |extent: f64, stock: f64| {
            if extent <= stock + EPSILON {
                1
            } else {
                (((extent - stock - EPSILON) / (stock - tile.overlap)).ceil() as usize)
                    .saturating_add(1)
            }
        };
        let columns = count(width, tile.width);
        let rows = count(height, tile.height);
        if columns.saturating_mul(rows) > MAX_STENCIL_SHEETS {
            return Err(format!("tiling exceeds {MAX_STENCIL_SHEETS} sheets"));
        }
        Ok(Grid {
            width: tile.width,
            height: tile.height,
            overlap: tile.overlap,
            columns,
            rows,
        })
    }

    pub(super) fn validate(self, width: f64, height: f64) -> Result<(), String> {
        let grid = self.tiles(width, height)?;
        if self.registration {
            let edge = grid.rect(grid.rows - 1, grid.columns - 1, width, height);
            if edge.width().min(edge.height()) < 1.0 {
                return Err(
                    "registration requires each sheet to be at least 1 mm on both axes".into(),
                );
            }
        }
        Ok(())
    }
}

struct Grid {
    width: f64,
    height: f64,
    overlap: f64,
    columns: usize,
    rows: usize,
}

impl Grid {
    fn rect(&self, row: usize, column: usize, width: f64, height: f64) -> Rect {
        let x = column as f64 * (self.width - self.overlap);
        let y = row as f64 * (self.height - self.overlap);
        Rect::new(
            x,
            y,
            (x + self.width).min(width),
            (y + self.height).min(height),
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
struct CutPath {
    points: Vec<Point>,
    closed: bool,
}

impl CutPath {
    fn view(&self) -> Value {
        json!({
            "points": self.points.iter().map(|p|[p.x,p.y]).collect::<Vec<_>>(),
            "closed": self.closed
        })
    }

    fn translate(&mut self, delta: Vec2) {
        for point in &mut self.points {
            *point += delta;
        }
    }
}

struct Sheet {
    number: usize,
    row: usize,
    column: usize,
    bounds: Rect,
    paths: Vec<CutPath>,
    registration: Vec<CutPath>,
    guides: Vec<CutPath>,
}

impl Sheet {
    fn summary(&self) -> Value {
        json!({
            "sheet": self.number, "row": self.row, "column": self.column,
            "origin": [self.bounds.x0, self.bounds.y0],
            "width": self.bounds.width(), "height": self.bounds.height(),
            "paths": self.paths.len(),
            "closed_paths": self.paths.iter().filter(|path| path.closed).count(),
            "registration_marks": self.registration.len(), "overlap_guides": self.guides.len()
        })
    }

    fn view(&self) -> Value {
        let mut out = self.summary();
        out["cut"] = self.paths.iter().map(CutPath::view).collect();
        out["registration"] = self.registration.iter().map(CutPath::view).collect();
        out["guides"] = self.guides.iter().map(CutPath::view).collect();
        out
    }
}

struct Production {
    width: f64,
    height: f64,
    settings: StencilProduction,
    sheets: Vec<Sheet>,
    topology: TopologyChanges,
}

impl Production {
    fn make(stencil: &Stencil) -> Result<Self, String> {
        let settings = stencil.production;
        let grid = settings.tiles(stencil.width, stencil.height)?;
        let (paths, topology) = geometry::cut_paths(stencil)?;
        let page = Rect::new(0.0, 0.0, stencil.width, stencil.height);
        if paths.iter().flat_map(|path| &path.points).any(|p| {
            p.x < -EPSILON || p.y < -EPSILON || p.x > page.x1 + EPSILON || p.y > page.y1 + EPSILON
        }) {
            return Err("kerf places the cut outside the design sheet; enlarge the sheet or move the artwork inward".into());
        }

        let mut sheets = Vec::new();
        let mut vertices = 0;
        for row in 0..grid.rows {
            for column in 0..grid.columns {
                let bounds = grid.rect(row, column, stencil.width, stencil.height);
                let mut cut: Vec<_> = paths
                    .iter()
                    .flat_map(|path| geometry::clip(path, bounds))
                    .collect();
                for path in &mut cut {
                    path.translate(-bounds.origin().to_vec2());
                    for point in &mut path.points {
                        point.x = point.x.clamp(0.0, bounds.width());
                        point.y = point.y.clamp(0.0, bounds.height());
                    }
                    vertices += path.points.len();
                    if vertices > MAX_LAYOUT_VERTICES {
                        return Err("tiled stencil exceeds the output geometry budget".into());
                    }
                }
                let registration = if settings.registration {
                    marks(bounds.width(), bounds.height())
                } else {
                    Vec::new()
                };
                let guides = if settings.registration {
                    guides(&grid, row, column, bounds.width(), bounds.height())
                } else {
                    Vec::new()
                };
                sheets.push(Sheet {
                    number: sheets.len() + 1,
                    row: row + 1,
                    column: column + 1,
                    bounds,
                    paths: cut,
                    registration,
                    guides,
                });
            }
        }
        Ok(Self {
            width: stencil.width,
            height: stencil.height,
            settings,
            sheets,
            topology,
        })
    }

    fn sheet(&self, number: usize) -> Result<&Sheet, String> {
        number
            .checked_sub(1)
            .and_then(|index| self.sheets.get(index))
            .ok_or_else(|| format!("choose a sheet from 1 to {}", self.sheets.len()))
    }

    fn view(&self, selected: Option<usize>) -> Result<Value, String> {
        let mut out = json!({
            "unit":"mm", "axis":"x-right_y-down", "page_width":self.width, "page_height":self.height,
            "settings": self.settings, "topology": self.topology,
            "sheets": self.sheets.iter().map(Sheet::summary).collect::<Vec<_>>()
        });
        if let Some(number) = selected {
            out["selected"] = self.sheet(number)?.view();
        }
        Ok(out)
    }
}

fn marks(width: f64, height: f64) -> Vec<CutPath> {
    let side = width.min(height);
    let inset = 4.0_f64.min(side / 8.0);
    let arm = 8.0_f64.min(side / 5.0);
    let bracket = |x, y, sx, sy| CutPath {
        points: vec![
            Point::new(x + sx * arm, y),
            Point::new(x, y),
            Point::new(x, y + sy * arm),
        ],
        closed: false,
    };
    vec![
        bracket(inset, inset, 1.0, 1.0),
        bracket(width - inset, inset, -1.0, 1.0),
        bracket(inset, height - inset, 1.0, -1.0),
    ]
}

fn guides(grid: &Grid, row: usize, column: usize, width: f64, height: f64) -> Vec<CutPath> {
    if grid.overlap == 0.0 {
        return Vec::new();
    }
    let mut paths = Vec::new();
    let mut guide = |x, y| {
        paths.push(CutPath {
            points: vec![x, y],
            closed: false,
        })
    };
    if column > 0 {
        let x = (grid.overlap / 2.0).min(width);
        guide(Point::new(x, 0.0), Point::new(x, height));
    }
    if column + 1 < grid.columns {
        let x = (width - grid.overlap / 2.0).max(0.0);
        guide(Point::new(x, 0.0), Point::new(x, height));
    }
    if row > 0 {
        let y = (grid.overlap / 2.0).min(height);
        guide(Point::new(0.0, y), Point::new(width, y));
    }
    if row + 1 < grid.rows {
        let y = (height - grid.overlap / 2.0).max(0.0);
        guide(Point::new(0.0, y), Point::new(width, y));
    }
    paths
}

pub(super) fn check_production(stencil: &Stencil) -> Result<(), String> {
    Production::make(stencil).map(|_| ())
}

impl crate::Document {
    pub fn stencil_production_settings(&self) -> Result<StencilProduction, String> {
        Ok(self
            .stencil
            .as_ref()
            .ok_or("document has no stencil")?
            .production)
    }

    pub fn read_stencil_production(&self, sheet: Option<usize>) -> Result<Value, String> {
        Production::make(self.stencil.as_ref().ok_or("document has no stencil")?)?.view(sheet)
    }

    pub fn export_stencil_sheet(&self, sheet: usize, dxf: bool) -> Result<String, String> {
        let production = Production::make(self.stencil.as_ref().ok_or("document has no stencil")?)?;
        let sheet = production.sheet(sheet)?;
        Ok(if dxf {
            exchange::dxf(sheet)
        } else {
            exchange::svg(sheet)
        })
    }

    pub fn dry_run_stencil(&self, sheet: usize) -> Result<Value, String> {
        let production = Production::make(self.stencil.as_ref().ok_or("document has no stencil")?)?;
        let mut report = exchange::dry_run(production.sheet(sheet)?);
        report["topology"] = json!(production.topology);
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    fn document(svg: &str) -> Document {
        let mut document = Document::new(1, 1).unwrap();
        document.import_stencil(svg, false).unwrap();
        document
    }

    fn bounds(path: &CutPath) -> [f64; 4] {
        path.points.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |[x0, y0, x1, y1], p| [x0.min(p.x), y0.min(p.y), x1.max(p.x), y1.max(p.y)],
        )
    }

    fn near(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
    }

    const VINYL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="52mm" viewBox="0 0 80 52">
        <path fill-rule="evenodd" d="M5 6H52V39H5Z M15 14H30V28H15Z"/>
        <circle cx="66" cy="34" r="9"/>
        <path d="M8 42H26V47H20V49H8Z"/>
    </svg>"#;

    #[test]
    fn kerf_keeps_physical_page_and_adjusts_nested_contours() {
        let mut document = document(VINYL);
        let base = document.stencil_svg().unwrap();
        let stencil = std::sync::Arc::make_mut(document.stencil.as_mut().unwrap());
        stencil.production.kerf = 0.8;
        let drawn = Production::make(stencil).unwrap();
        near(drawn.width, 80.0);
        near(drawn.height, 52.0);
        let paths = &drawn.sheets[0].paths;
        assert_eq!(paths.len(), 4);
        assert!(paths.iter().all(|path| path.closed));
        let hole = paths
            .iter()
            .find(|path| bounds(path)[0] > 14.0 && bounds(path)[2] < 31.0)
            .unwrap();
        for (actual, expected) in bounds(hole).into_iter().zip([15.4, 14.4, 29.6, 27.6]) {
            near(actual, expected);
        }
        let outline = paths.iter().find(|path| bounds(path)[0] < 5.0).unwrap();
        for (actual, expected) in bounds(outline).into_iter().zip([4.6, 5.6, 52.4, 39.4]) {
            near(actual, expected);
        }
        let circle = paths.iter().find(|path| bounds(path)[0] > 50.0).unwrap();
        for (actual, expected) in bounds(circle).into_iter().zip([56.6, 24.6, 75.4, 43.4]) {
            assert!((actual - expected).abs() <= 0.013, "{actual} != {expected}");
        }
        assert_eq!(document.stencil_svg().unwrap(), base);
    }

    #[test]
    fn kerf_resolves_vanishing_holes_and_overlapping_material() {
        let artwork = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30">
           <path fill-rule="evenodd" d="M5 5H23V25H5Z M10 12H10.5V15H10Z"/>
           <rect x="23.4" y="9" width="6.6" height="8"/>
        </svg>"#;
        let mut document = document(artwork);
        let stencil = std::sync::Arc::make_mut(document.stencil.as_mut().unwrap());
        assert_eq!(geometry::cut_paths(stencil).unwrap().0.len(), 3);
        stencil.production.kerf = 0.8;
        let (paths, changes) = geometry::cut_paths(stencil).unwrap();
        assert_eq!(paths.len(), 1);
        assert_eq!(changes.collapsed_holes.len(), 1);
        assert_eq!(changes.combined_material[0].source_regions, 2);
        stencil.production.kerf_mode = StencilKerfMode::Separate;
        let (separate, changes) = geometry::cut_paths(stencil).unwrap();
        assert_eq!(separate.len(), 3);
        assert_eq!(changes.retained_holes.len(), 1);
        assert!(changes.collapsed_holes.is_empty());
        assert!(changes.combined_material.is_empty());
        for (actual, expected) in bounds(&separate[0])
            .into_iter()
            .zip([10.0, 12.0, 10.5, 15.0])
        {
            near(actual, expected);
        }
        stencil.production.kerf_mode = StencilKerfMode::Merge;
        let outline = &paths[0];
        assert!(outline.closed);
        for (actual, expected) in bounds(outline).into_iter().zip([4.6, 4.6, 30.4, 25.4]) {
            near(actual, expected);
        }
        stencil.production.kerf = 2.0;
        stencil.width = 30.5;
        assert!(Production::make(stencil).err().unwrap().contains("outside"));
    }

    #[test]
    fn sheet_clipping_does_not_connect_separate_runs_or_add_edges() {
        let path = CutPath {
            points: [
                (2., 2.),
                (8., 2.),
                (8., 4.),
                (4., 4.),
                (4., 6.),
                (8., 6.),
                (8., 8.),
                (2., 8.),
            ]
            .into_iter()
            .map(Point::from)
            .collect(),
            closed: true,
        };
        let tile = Rect::new(5.0, 0.0, 10.0, 10.0);
        let clipped = geometry::clip(&path, tile);
        assert_eq!(clipped.len(), 2);
        assert!(
            clipped
                .iter()
                .all(|path| !path.closed && path.points.len() == 4)
        );
        let expected = [
            [(5.0, 2.0), (8.0, 2.0), (8.0, 4.0), (5.0, 4.0)],
            [(5.0, 6.0), (8.0, 6.0), (8.0, 8.0), (5.0, 8.0)],
        ];
        for (fragment, expected) in clipped.iter().zip(expected) {
            assert_eq!(fragment.points, expected.map(Point::from));
        }
    }

    #[test]
    fn tiled_guides_align_and_do_not_enter_the_dry_run() {
        let mut document = document(VINYL);
        let stencil = std::sync::Arc::make_mut(document.stencil.as_mut().unwrap());
        stencil.production = StencilProduction {
            kerf: 0.8,
            kerf_mode: StencilKerfMode::Merge,
            tiles: Some(StencilTiles {
                width: 36.0,
                height: 30.0,
                overlap: 5.0,
            }),
            registration: true,
        };
        let original = Production::make(stencil).unwrap();
        assert_eq!(original.sheets.len(), 6);
        let corners = original
            .sheets
            .iter()
            .map(|sheet| {
                [
                    sheet.bounds.x0,
                    sheet.bounds.y0,
                    sheet.bounds.width(),
                    sheet.bounds.height(),
                ]
            })
            .collect::<Vec<_>>();
        for (actual, expected) in corners.into_iter().zip([
            [0., 0., 36., 30.],
            [31., 0., 36., 30.],
            [62., 0., 18., 30.],
            [0., 25., 36., 27.],
            [31., 25., 36., 27.],
            [62., 25., 18., 27.],
        ]) {
            for (a, b) in actual.into_iter().zip(expected) {
                near(a, b);
            }
        }
        assert_eq!(original.sheets[0].registration.len(), 3);
        let seam = |sheet: &Sheet, index| -> f64 {
            let local: &CutPath = &sheet.guides[index];
            sheet.bounds.x0 + local.points[0].x
        };
        near(seam(&original.sheets[0], 0), seam(&original.sheets[1], 0));
        let selected = &original.sheets[0];
        let dry = exchange::dry_run(selected);
        assert_eq!(dry["paths"].as_array().unwrap().len(), selected.paths.len());
        let svg = exchange::svg(selected);
        let dxf = exchange::dxf(selected);
        assert!(svg.contains("id=\"registration\"") && svg.contains("id=\"overlap\""));
        assert!(dxf.contains("$INSUNITS\n70\n4\n") && dxf.contains("8\nREGISTRATION\n"));
        let mut repeat_stencil = stencil.clone();
        repeat_stencil.production.registration = false;
        let repeat = Production::make(&repeat_stencil).unwrap();
        assert_eq!(exchange::dry_run(&repeat.sheets[0]), dry);
        assert_eq!(
            exchange::svg(&Production::make(stencil).unwrap().sheets[0]),
            svg
        );
        assert_eq!(
            exchange::dxf(&Production::make(stencil).unwrap().sheets[0]),
            dxf
        );
    }
}
