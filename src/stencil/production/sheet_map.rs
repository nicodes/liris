use std::{fmt, io::Write as _};

use serde::Serialize;
use serde_json::{Value, json};

use crate::{Document, bounded_output::LimitedOutput};

use super::{
    EPSILON, Production, Sheet,
    exchange::{layers, write_svg_paths},
};

pub const STENCIL_MAP_DEFAULT_COLUMNS: usize = 3;
pub const MAX_STENCIL_MAP_COLUMNS: usize = 12;
pub const MAX_STENCIL_MAP_SVG_BYTES: u64 = 24 * 1024 * 1024;

const GUTTER_MM: f64 = 8.0;
const LABEL_MM: f64 = 12.0;
const HEADER_MM: f64 = 14.0;
const MIN_CELL_MM: f64 = 46.0;

#[derive(Clone, Copy, Default, Serialize)]
struct OpenEdges {
    open_paths: usize,
    endpoints: usize,
    left: usize,
    top: usize,
    right: usize,
    bottom: usize,
    corners: usize,
    interior: usize,
}

impl OpenEdges {
    fn count(sheet: &Sheet) -> Self {
        let mut totals = Self::default();
        for path in sheet.paths.iter().filter(|path| !path.closed) {
            totals.open_paths += 1;
            for point in [path.points[0], path.points[path.points.len() - 1]] {
                let left = point.x.abs() <= EPSILON;
                let top = point.y.abs() <= EPSILON;
                let right = (point.x - sheet.bounds.width()).abs() <= EPSILON;
                let bottom = (point.y - sheet.bounds.height()).abs() <= EPSILON;
                let sides = [left, top, right, bottom]
                    .into_iter()
                    .filter(|side| *side)
                    .count();
                totals.endpoints += 1;
                totals.left += usize::from(left);
                totals.top += usize::from(top);
                totals.right += usize::from(right);
                totals.bottom += usize::from(bottom);
                totals.corners += usize::from(sides > 1);
                totals.interior += usize::from(sides == 0);
            }
        }
        totals
    }

    fn accumulate(&mut self, other: Self) {
        self.open_paths += other.open_paths;
        self.endpoints += other.endpoints;
        self.left += other.left;
        self.top += other.top;
        self.right += other.right;
        self.bottom += other.bottom;
        self.corners += other.corners;
        self.interior += other.interior;
    }
}

struct Cell<'a> {
    sheet: &'a Sheet,
    x: f64,
    y: f64,
    row: usize,
    column: usize,
    open: OpenEdges,
}

struct SheetMap<'a> {
    plan: &'a Production,
    columns: usize,
    rows: usize,
    width: f64,
    height: f64,
    cells: Vec<Cell<'a>>,
}

impl<'a> SheetMap<'a> {
    fn new(plan: &'a Production, columns: usize) -> Self {
        let mut cells = Vec::with_capacity(plan.sheets.len());
        let mut width = 82.0_f64;
        let mut y = HEADER_MM + LABEL_MM;
        for (row, sheets) in plan.sheets.chunks(columns).enumerate() {
            let mut x = GUTTER_MM;
            let mut row_height = 0.0_f64;
            for (column, sheet) in sheets.iter().enumerate() {
                cells.push(Cell {
                    sheet,
                    x,
                    y,
                    row: row + 1,
                    column: column + 1,
                    open: OpenEdges::count(sheet),
                });
                x += sheet.bounds.width().max(MIN_CELL_MM) + GUTTER_MM;
                row_height = row_height.max(sheet.bounds.height());
            }
            width = width.max(x);
            y += row_height + LABEL_MM + GUTTER_MM;
        }
        Self {
            plan,
            columns,
            rows: plan.sheets.len().div_ceil(columns),
            width,
            height: y - LABEL_MM,
            cells,
        }
    }

    fn view(&self) -> Value {
        let mut open = OpenEdges::default();
        let mut manual = 0;
        let mut path_count = 0;
        let cells: Vec<_> = self
            .cells
            .iter()
            .map(|cell| {
                let mut summary = cell.sheet.summary();
                open.accumulate(cell.open);
                manual += usize::from(cell.sheet.manual_mat.is_some());
                path_count += cell.sheet.paths.len();
                summary["map_position"] = json!([cell.x, cell.y]);
                summary["map_row"] = json!(cell.row);
                summary["map_column"] = json!(cell.column);
                summary["open_edges"] = json!(cell.open);
                summary
            })
            .collect();
        json!({
            "version":1,"kind":"stencil_sheet_map","unit":"mm","geometry_scale":1,
            "columns":self.columns,"rows":self.rows,"width":self.width,"height":self.height,
            "page_width":self.plan.width,"page_height":self.plan.height,
            "sheet_count":cells.len(),"manual_sheet_count":manual,"automatic_sheet_count":cells.len()-manual,
            "cut_paths":path_count,"open_edges":open,"sheets":cells
        })
    }

    fn svg(&self) -> Result<String, String> {
        let mut text = SvgOutput(LimitedOutput::new(
            MAX_STENCIL_MAP_SVG_BYTES,
            "stencil map SVG",
        ));
        self.write_svg(&mut text)
            .map_err(|_| "Stencil sheet map SVG exceeds the output byte limit".to_owned())?;
        String::from_utf8(text.0.bytes).map_err(|_| "Could not encode stencil map SVG".into())
    }

    fn write_svg(&self, text: &mut impl fmt::Write) -> fmt::Result {
        let (width, height) = (self.width, self.height);
        writeln!(
            text,
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"0 0 {width} {height}\" role=\"img\" aria-labelledby=\"map-title map-description\">"
        )?;
        writeln!(
            text,
            "<title id=\"map-title\">Stencil sheet map</title><desc id=\"map-description\">{} numbered sheets at a common physical scale. Review only. Use individual cut sheet exports for production.</desc>",
            self.cells.len()
        )?;
        writeln!(
            text,
            "<rect width=\"{width}\" height=\"{height}\" fill=\"#f1f4f7\"/>"
        )?;
        writeln!(
            text,
            "<g font-family=\"sans-serif\" fill=\"#183042\"><text x=\"{GUTTER_MM}\" y=\"8\" font-size=\"4.4\" font-weight=\"bold\">Stencil sheet map</text><text x=\"{GUTTER_MM}\" y=\"13\" font-size=\"3\">Review only · {} sheets</text></g>",
            self.cells.len()
        )?;
        for cell in &self.cells {
            let (sheet, x, y) = (cell.sheet, cell.x, cell.y);
            let number = sheet.number;
            let (w, h) = (sheet.bounds.width(), sheet.bounds.height());
            writeln!(
                text,
                "<g id=\"sheet-{number}\" data-sheet=\"{number}\" transform=\"translate({x} {y})\">"
            )?;
            if let Some(mat) = &sheet.manual_mat {
                // Native mat IDs are restricted to ASCII letters, digits, hyphens, periods and underscores.
                writeln!(text, "<title>Sheet {number} · Mat {mat}</title>")?;
            } else {
                writeln!(
                    text,
                    "<title>Sheet {number} · Design row {}, column {}</title>",
                    sheet.row, sheet.column
                )?;
            }
            writeln!(
                text,
                "<g font-family=\"sans-serif\" fill=\"#183042\"><text x=\"0\" y=\"-6\" font-size=\"3.8\" font-weight=\"bold\">Sheet {number}{}</text><text x=\"0\" y=\"-1.8\" font-size=\"3\">{w:.2} × {h:.2} mm · {} open</text></g>",
                if sheet.manual_mat.is_some() {
                    " · Mat"
                } else {
                    ""
                },
                cell.open.open_paths
            )?;
            writeln!(
                text,
                "<rect class=\"sheet-stock\" width=\"{w}\" height=\"{h}\" fill=\"white\" stroke=\"#9ba9b7\" stroke-width=\"0.25\"/>"
            )?;
            for (layer, color, paths) in layers(sheet) {
                if paths.is_empty() {
                    continue;
                }
                let weight = if layer == "cut" { 0.23 } else { 0.16 };
                writeln!(
                    text,
                    "<g id=\"sheet-{number}-{layer}\" data-layer=\"{layer}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"{weight}\">"
                )?;
                write_svg_paths(text, paths)?;
                writeln!(text, "</g>")?;
            }
            writeln!(text, "</g>")?;
        }
        writeln!(text, "</svg>")
    }
}

struct SvgOutput(LimitedOutput);

impl fmt::Write for SvgOutput {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        self.0.write_all(value.as_bytes()).map_err(|_| fmt::Error)
    }
}

impl Document {
    fn stencil_map_production(&self, columns: usize) -> Result<Production, String> {
        if !(1..=MAX_STENCIL_MAP_COLUMNS).contains(&columns) {
            return Err(format!(
                "Choose 1–{MAX_STENCIL_MAP_COLUMNS} wrapping columns"
            ));
        }
        Production::make(self.stencil.as_ref().ok_or("document has no stencil")?)
    }

    /// Summarizes every prepared sheet in numbered order and includes map offsets in millimetres.
    pub fn read_stencil_sheet_map(&self, columns: usize) -> Result<Value, String> {
        let production = self.stencil_map_production(columns)?;
        Ok(SheetMap::new(&production, columns).view())
    }

    /// Exports a common-scale review SVG containing all prepared sheets.
    pub fn export_stencil_sheet_map(&self, columns: usize) -> Result<String, String> {
        let production = self.stencil_map_production(columns)?;
        SheetMap::new(&production, columns).svg()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_all_sheets_and_preserves_local_geometry_and_manual_mat_sizes() {
        let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="90mm" height="60mm" viewBox="0 0 90 60">
            <path d="M 7 9 H 43 V 42 H 7 Z M 15 17 V 25 H 23 V 17 Z" fill-rule="evenodd"/>
            <path d="M 49 15 H 77 V 35 H 49 Z"/>
        </svg>"#;
        let mut document = Document::new(1, 1).unwrap();
        document.import_stencil(source, false).unwrap();
        document.edit(&[
            json!({"op":"edit_stencil","edit":{"kind":"set_production","production":{
                "tiles":{"width":36,"height":32,"overlap":4},"registration":true
            }}}),
            json!({"op":"edit_stencil","edit":{"kind":"set_mat","id":"blue","width":64,"height":48}}),
            json!({"op":"edit_stencil","edit":{"kind":"assign_mat","piece":"contour-3","mat":"blue"}}),
        ]).unwrap();
        let review = document.read_stencil_sheet_map(2).unwrap();
        assert_eq!(review["sheet_count"], 7);
        assert_eq!(review["rows"], 4);
        assert_eq!(review["manual_sheet_count"], 1);
        assert_eq!(review["sheets"][2]["map_column"], 1);
        assert_eq!(review["sheets"][2]["map_row"], 2);
        assert_eq!(review["sheets"][6]["width"], 64.0);
        assert_eq!(review["sheets"][6]["height"], 48.0);
        assert_eq!(review["sheets"][6]["manual_mat"], "blue");
        let count = review["open_edges"]["open_paths"].as_u64().unwrap();
        assert!(count > 0);
        assert_eq!(review["open_edges"]["endpoints"], count * 2);
        assert!(review["open_edges"]["left"].as_u64().unwrap() > 0);
        let svg = document.export_stencil_sheet_map(2).unwrap();
        assert!(svg.contains("id=\"sheet-7-registration\""));
        assert!(svg.contains("id=\"sheet-1-overlap\""));
        let sheet = document.export_stencil_sheet(1, false).unwrap();
        let cut = sheet
            .lines()
            .find(|line| line.starts_with("<path"))
            .unwrap();
        assert!(svg.contains(cut));
        assert!(document.export_stencil_sheet_map(0).is_err());
        assert!(
            document
                .read_stencil_sheet_map(MAX_STENCIL_MAP_COLUMNS + 1)
                .is_err()
        );
    }
}
