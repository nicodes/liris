use std::{collections::BTreeMap, fmt::Write};

use crate::{
    Artboard, Document, FillRule, Layer, Matrix, Shape,
    groups::{Hierarchy, Node},
    pdf_file::File,
    stroke_style::{Cap, Join},
};
use serde_json::{Value, json};

mod gradient;

const MAX_PDF_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PDF_DRAWING: usize = 3 * 1024 * 1024;
const MAX_ARTBOARDS: usize = 32;

pub(super) fn prepare(
    document: &Document,
    requested: Option<&str>,
    all: bool,
) -> Result<(Vec<u8>, Value), String> {
    document.validate()?;
    let boards = document.artboards();
    let boards = select_boards(&boards, requested, all)?;
    let mut writer = Writer {
        file: File::new(MAX_PDF_BYTES, "vector PDF").map_err(io)?,
        alpha: BTreeMap::new(),
        forms: BTreeMap::new(),
        patterns: BTreeMap::new(),
        nodes: 0,
        warnings: Vec::new(),
    };
    let catalog = writer.file.reserve();
    let tree = writer.file.reserve();
    let mut pages = Vec::new();
    for board in boards {
        let view = document.board_palette(&board.id)?;
        pages.push(writer.page(&view, board, tree)?);
    }
    let kids = pages
        .iter()
        .map(|(id, _)| format!("{id} 0 R"))
        .collect::<Vec<_>>()
        .join(" ");
    writer
        .file
        .object(
            tree,
            format_args!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len()),
        )
        .map_err(io)?;
    writer
        .file
        .object(
            catalog,
            format_args!("<< /Type /Catalog /Pages {tree} 0 R >>"),
        )
        .map_err(io)?;
    let bytes = writer.file.finish(catalog).map_err(io)?;
    let info = json!({"pages":pages.into_iter().map(|(_,report)|report).collect::<Vec<_>>(),
        "bytes":bytes.len(),"warnings":writer.warnings});
    Ok((bytes, info))
}

fn select_boards<'a>(
    boards: &'a [Artboard],
    requested: Option<&str>,
    all: bool,
) -> Result<Vec<&'a Artboard>, String> {
    if all {
        if requested.is_some() || boards.len() > MAX_ARTBOARDS {
            return Err(format!(
                "all-artboard PDF export accepts at most {MAX_ARTBOARDS} artboards and no individual board ID"
            ));
        }
        Ok(boards.iter().collect())
    } else if let Some(id) = requested {
        Ok(vec![
            boards
                .iter()
                .find(|board| board.id == id)
                .ok_or_else(|| format!("unknown artboard {id:?}"))?,
        ])
    } else {
        Ok(vec![&boards[0]])
    }
}

struct Writer {
    file: File,
    alpha: BTreeMap<u64, usize>,
    forms: BTreeMap<String, usize>,
    patterns: BTreeMap<String, usize>,
    nodes: usize,
    warnings: Vec<&'static str>,
}

impl Writer {
    fn page(
        &mut self,
        document: &Document,
        board: &Artboard,
        parent: usize,
    ) -> Result<(usize, Value), String> {
        if !(1.0..=20_000.0).contains(&board.width) || !(1.0..=20_000.0).contains(&board.height) {
            return Err("PDF artboard sides must be from 1 to 20,000 points".into());
        }
        let hierarchy = Hierarchy::new(document)?;
        self.forms.clear();
        self.patterns.clear();
        let mut content = String::from("q\n");
        let page_transform = Matrix([1.0, 0.0, 0.0, -1.0, -board.x, board.y + board.height]);
        matrix(&mut content, page_transform)?;
        for root in hierarchy.roots(document)? {
            self.node(document, &hierarchy, root, &mut content, page_transform, 0)?;
        }
        content.push_str("Q\n");
        let contents = self.file.reserve();
        self.file.stream(contents, content.as_bytes()).map_err(io)?;
        let page = self.file.reserve();
        let resources = self.resources();
        self.file.object(page,format_args!("<< /Type /Page /Parent {parent} 0 R /MediaBox [0 0 {} {}] /Resources {resources} /Contents {contents} 0 R >>",
            decimal(board.width)?,decimal(board.height)?)).map_err(io)?;
        Ok((
            page,
            json!({"board":board.id,"width":board.width,"height":board.height,"unit":"pt"}),
        ))
    }

    fn resources(&self) -> String {
        let mut result = String::from("<<");
        if !self.alpha.is_empty() {
            result.push_str(" /ExtGState <<");
            for id in self.alpha.values() {
                write!(result, " /a{id} {id} 0 R").unwrap();
            }
            result.push_str(" >>");
        }
        if !self.forms.is_empty() {
            result.push_str(" /XObject <<");
            for (name, id) in &self.forms {
                write!(result, " /{name} {id} 0 R").unwrap();
            }
            result.push_str(" >>");
        }
        if !self.patterns.is_empty() {
            result.push_str(" /Pattern <<");
            for (name, id) in &self.patterns {
                write!(result, " /{name} {id} 0 R").unwrap();
            }
            result.push_str(" >>");
        }
        result.push_str(" >>");
        result
    }

    fn node(
        &mut self,
        document: &Document,
        hierarchy: &Hierarchy<'_>,
        id: &str,
        out: &mut String,
        world: Matrix,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 20 || self.nodes >= 4000 || out.len() > MAX_PDF_DRAWING {
            return Err("vector PDF exceeds its artwork depth or size limit".into());
        }
        self.nodes += 1;
        match hierarchy.nodes[id] {
            Node::Layer(index) => {
                let layer = &document.layers[index];
                if layer.visible && !layer.guide && !layer.empty_path_text() {
                    self.layer(layer, out, world, true, true)?;
                }
            }
            Node::Group(index) => {
                let group = &document.groups[index];
                if !group.visible || group.opacity == 0.0 {
                    return Ok(());
                }
                if !group.blend.is_normal() && !group.blend.is_pass_through() {
                    return Err(format!(
                        "group {id:?} uses a blend outside editable PDF export"
                    ));
                }
                if group.effects.iter().any(|effect| effect.enabled) {
                    return Err(format!(
                        "group {id:?} has live effects outside editable PDF export"
                    ));
                }
                if group.frame.is_some() {
                    return Err("Canvas frames are outside editable Draw PDF export".into());
                }
                let mut contents = String::from("q\n");
                matrix(&mut contents, group.transform)?;
                let world = if group.opacity == 1.0 {
                    world.compose(group.transform)?
                } else {
                    group.transform
                };
                let mask = group
                    .clip
                    .as_deref()
                    .map(|id| match hierarchy.nodes[id] {
                        Node::Layer(index) => Ok(&document.layers[index]),
                        Node::Group(_) => Err("PDF clip must use a vector shape"),
                    })
                    .transpose()?;
                if let Some(mask) = mask {
                    if mask.empty_path_text() {
                        return Ok(());
                    }
                    if mask.visible && mask.opacity > 0.0 {
                        self.layer(mask, &mut contents, world, true, false)?;
                    }
                    contents.push_str("q\n");
                    let transform = shape_matrix(mask)?;
                    matrix(&mut contents, transform)?;
                    write_shape(&mut contents, mask)?;
                    contents.push_str(if matches!(mask.fill_rule, FillRule::Evenodd) {
                        "W* n\n"
                    } else {
                        "W n\n"
                    });
                    let inverse = kurbo::Affine::new(transform.0).inverse().as_coeffs();
                    matrix(&mut contents, Matrix(inverse))?;
                }
                if let Some(result) = document.compound_result(id) {
                    self.warn(
                        "Live compound members are represented by their current vector result.",
                    );
                    self.node(document, hierarchy, result, &mut contents, world, depth + 1)?;
                } else {
                    for member in &group.members {
                        if group.clip.as_ref() != Some(member) {
                            self.node(
                                document,
                                hierarchy,
                                member,
                                &mut contents,
                                world,
                                depth + 1,
                            )?;
                        }
                    }
                }
                if let Some(mask) = mask {
                    contents.push_str("Q\n");
                    if mask.visible && mask.opacity > 0.0 {
                        self.layer(mask, &mut contents, world, false, true)?;
                    }
                }
                contents.push_str("Q\n");
                if group.opacity == 1.0 {
                    out.push_str(&contents);
                } else {
                    let mut bounds = crate::bounds::Extent::empty();
                    paint_bounds(
                        document,
                        hierarchy,
                        Node::Group(index),
                        Matrix::IDENTITY,
                        &mut bounds,
                    )?;
                    if bounds.min[0].is_finite() {
                        let [x0, y0] = bounds.min;
                        let [x1, y1] = bounds.max;
                        self.transparent(out, &contents, [x0, y0, x1, y1], group.opacity)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn layer(
        &mut self,
        layer: &Layer,
        out: &mut String,
        world: Matrix,
        fill_allowed: bool,
        stroke_allowed: bool,
    ) -> Result<(), String> {
        if layer.opacity == 0.0
            || layer.fill == "none" && layer.stroke == "none" && layer.pattern.is_none()
        {
            return Ok(());
        }
        if layer.pattern.is_some()
            || !layer.effects.is_empty()
            || layer.instance.is_some()
            || matches!(layer.kind, Shape::Raster)
            || !layer.blend.is_normal()
            || layer.uses_document_stroke()
        {
            return Err(format!(
                "layer {:?} has artwork outside editable PDF export",
                layer.id
            ));
        }
        if layer.typography.is_some() {
            self.warn("Live typography becomes editable vector outlines.");
        }
        let mut body = String::from("q\n");
        let transform = shape_matrix(layer)?;
        matrix(&mut body, transform)?;
        let fill = if !fill_allowed {
            false
        } else if let Some(gradient) = &layer.gradient {
            let path_matrix = if layer.opacity == 1.0 {
                world.compose(transform)?
            } else {
                transform
            };
            let pattern = gradient::write(self, layer, gradient, path_matrix)?;
            writeln!(body, "/Pattern cs /{pattern} scn").unwrap();
            true
        } else if layer.fill != "none" {
            color(&mut body, &layer.fill, "rg")?;
            true
        } else {
            false
        };
        let stroke = stroke_allowed && layer.stroke != "none";
        if stroke {
            stroke_style(&mut body, layer)?;
        }
        write_shape(&mut body, layer)?;
        body.push_str(
            match (fill, stroke, matches!(layer.fill_rule, FillRule::Evenodd)) {
                (true, true, true) => "B*\n",
                (true, true, false) => "B\n",
                (true, false, true) => "f*\n",
                (true, false, false) => "f\n",
                (false, true, _) => "S\n",
                _ => "n\n",
            },
        );
        body.push_str("Q\n");
        if layer.opacity == 1.0 {
            out.push_str(&body);
        } else {
            let bounds = layer_paint_bounds(layer, Matrix::IDENTITY)?;
            let [x0, y0] = bounds.min;
            let [x1, y1] = bounds.max;
            self.transparent(out, &body, [x0, y0, x1, y1], layer.opacity)?;
        }
        Ok(())
    }

    fn transparent(
        &mut self,
        out: &mut String,
        body: &str,
        bounds: [f64; 4],
        opacity: f64,
    ) -> Result<(), String> {
        if self.forms.len() > 1000 {
            return Err("vector PDF has too many transparent objects".into());
        }
        let alpha = match self.alpha.get(&opacity.to_bits()) {
            Some(id) => *id,
            None => {
                let id = self.file.reserve();
                let value = decimal(opacity)?;
                self.file
                    .object(
                        id,
                        format_args!("<< /Type /ExtGState /ca {value} /CA {value} >>"),
                    )
                    .map_err(io)?;
                self.alpha.insert(opacity.to_bits(), id);
                id
            }
        };
        let id = self.file.reserve();
        let [x, y, right, bottom] = bounds.map(decimal);
        let resources = self.resources();
        let mut bytes=format!("<< /Type /XObject /Subtype /Form /BBox [{} {} {} {}] /Resources {resources} /Group << /S /Transparency /I true /CS /DeviceRGB >> /Length {} >>\nstream\n",
            x?,y?,right?,bottom?,body.len()).into_bytes();
        bytes.extend_from_slice(body.as_bytes());
        bytes.extend_from_slice(b"\nendstream");
        self.file.raw_object(id, &bytes).map_err(io)?;
        self.forms.insert(format!("x{id}"), id);
        writeln!(out, "q /a{alpha} gs /x{id} Do Q").unwrap();
        Ok(())
    }

    fn warn(&mut self, item: &'static str) {
        if !self.warnings.contains(&item) {
            self.warnings.push(item);
        }
    }
}

fn paint_bounds(
    document: &Document,
    hierarchy: &Hierarchy<'_>,
    node: Node,
    parent: Matrix,
    out: &mut crate::bounds::Extent,
) -> Result<(), String> {
    match node {
        Node::Layer(index) => {
            let layer = &document.layers[index];
            if !layer.empty_path_text() {
                let extent = layer_paint_bounds(layer, parent)?;
                out.include(extent.min)?;
                out.include(extent.max)?;
            }
        }
        Node::Group(index) => {
            let group = &document.groups[index];
            if group.visible {
                let world = parent.compose(group.transform)?;
                for member in &group.members {
                    paint_bounds(
                        document,
                        hierarchy,
                        hierarchy.nodes[member.as_str()],
                        world,
                        out,
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn layer_paint_bounds(layer: &Layer, parent: Matrix) -> Result<crate::bounds::Extent, String> {
    let extent = crate::bounds::layer_extent(layer, parent)?;
    let [a, b, c, d, _, _] = parent.compose(shape_matrix(layer)?)?.0;
    let padding = if layer.stroke != "none" {
        layer.stroke_width * a.hypot(b).max(c.hypot(d)) * layer.stroke_style.miter_limit.max(2.0)
            + 1.0
    } else {
        1.0
    };
    let mut paint = crate::bounds::Extent::empty();
    paint.include([extent.min[0] - padding, extent.min[1] - padding])?;
    paint.include([extent.max[0] + padding, extent.max[1] + padding])?;
    Ok(paint)
}

fn shape_matrix(layer: &Layer) -> Result<Matrix, String> {
    let mut matrix = layer.transform.unwrap_or(Matrix::IDENTITY);
    if matches!(layer.kind, Shape::Path) {
        matrix = matrix.compose(Matrix([
            layer.width / layer.view_width.ok_or("missing path width")?,
            0.0,
            0.0,
            layer.height / layer.view_height.ok_or("missing path height")?,
            layer.x,
            layer.y,
        ]))?;
    }
    Ok(matrix)
}

fn write_shape(out: &mut String, layer: &Layer) -> Result<(), String> {
    match layer.kind {
        Shape::Rectangle => {
            write_values(out, [layer.x, layer.y, layer.width, layer.height], "re")?;
        }
        Shape::Ellipse => {
            let rx = layer.width / 2.0;
            let ry = layer.height / 2.0;
            let x = layer.x + rx;
            let y = layer.y + ry;
            let k = 0.552_284_749_830_793_6;
            let (dx, dy) = (rx * k, ry * k);
            write_values(out, [x + rx, y], "m")?;
            for points in [
                [x + rx, y + dy, x + dx, y + ry, x, y + ry],
                [x - dx, y + ry, x - rx, y + dy, x - rx, y],
                [x - rx, y - dy, x - dx, y - ry, x, y - ry],
                [x + dx, y - ry, x + rx, y - dy, x + rx, y],
            ] {
                write_values(out, points, "c")?;
            }
            out.push_str("h\n");
        }
        Shape::Path => {
            let mut current = [0.0; 2];
            let mut start = current;
            let segments = layer.d.as_ref().ok_or("missing vector path")?.segments();
            if segments.len() > 3900 {
                return Err("PDF path exceeds the editable anchor limit".into());
            }
            for segment in segments {
                let values = segment
                    .coordinates
                    .iter()
                    .map(|coord| coord.value)
                    .collect::<Vec<_>>();
                match (segment.command, values.as_slice()) {
                    (b'M', [x, y]) => {
                        start = [*x, *y];
                        current = start;
                        write_values(out, current, "m")?;
                    }
                    (b'L', [x, y]) => {
                        current = [*x, *y];
                        write_values(out, current, "l")?;
                    }
                    (b'C', [a, b, c, d, x, y]) => {
                        current = [*x, *y];
                        write_values(out, [*a, *b, *c, *d, *x, *y], "c")?;
                    }
                    (b'Q', [a, b, x, y]) => {
                        let delta = 2.0 / 3.0;
                        write_values(
                            out,
                            [
                                current[0] + delta * (*a - current[0]),
                                current[1] + delta * (*b - current[1]),
                                *x + delta * (*a - *x),
                                *y + delta * (*b - *y),
                                *x,
                                *y,
                            ],
                            "c",
                        )?;
                        current = [*x, *y];
                    }
                    (b'Z', []) => {
                        out.push_str("h\n");
                        current = start;
                    }
                    _ => return Err("invalid vector path segment for PDF".into()),
                }
            }
        }
        Shape::Raster => return Err("PDF editable geometry does not include images".into()),
    }
    Ok(())
}

fn stroke_style(out: &mut String, layer: &Layer) -> Result<(), String> {
    color(out, &layer.stroke, "RG")?;
    let style = &layer.stroke_style;
    write_values(out, [layer.stroke_width], "w")?;
    let cap = match style.cap {
        Cap::Butt => 0,
        Cap::Round => 1,
        Cap::Square => 2,
    };
    let join = match style.join {
        Join::Miter => 0,
        Join::Round => 1,
        Join::Bevel => 2,
    };
    writeln!(out, "{cap} J {join} j").unwrap();
    write_values(out, [style.miter_limit], "M")?;
    if !style.dashes.is_empty() {
        out.push('[');
        for dash in &style.dashes {
            write!(out, "{} ", decimal(*dash)?).unwrap();
        }
        writeln!(out, "] {} d", decimal(style.dash_offset)?).unwrap();
    }
    Ok(())
}

fn rgb(hex: &str) -> Result<[f64; 3], String> {
    let code = hex
        .strip_prefix('#')
        .ok_or("invalid vector paint for PDF")?;
    let mut rgb = [0.0; 3];
    match code.len() {
        3 => {
            for (index, channel) in rgb.iter_mut().enumerate() {
                *channel = f64::from(
                    u8::from_str_radix(&code[index..index + 1], 16)
                        .map_err(|_| "invalid vector paint")?,
                ) / 15.0;
            }
        }
        6 => {
            for (index, channel) in rgb.iter_mut().enumerate() {
                *channel = f64::from(
                    u8::from_str_radix(&code[2 * index..2 * index + 2], 16)
                        .map_err(|_| "invalid vector paint")?,
                ) / 255.0;
            }
        }
        _ => return Err("invalid vector paint for PDF".into()),
    }
    Ok(rgb)
}

fn color(out: &mut String, hex: &str, operator: &str) -> Result<(), String> {
    write_values(out, rgb(hex)?, operator)
}

fn matrix(out: &mut String, matrix: Matrix) -> Result<(), String> {
    if matrix != Matrix::IDENTITY {
        write_values(out, matrix.0, "cm")?;
    }
    Ok(())
}

fn write_values(
    out: &mut String,
    values: impl IntoIterator<Item = f64>,
    operator: &str,
) -> Result<(), String> {
    for value in values {
        write!(out, "{} ", decimal(value)?).unwrap();
    }
    writeln!(out, "{operator}").unwrap();
    Ok(())
}

fn decimal(value: f64) -> Result<String, String> {
    if !value.is_finite() || value.abs() > 1e7 {
        return Err("PDF coordinate exceeds the supported numeric range".into());
    }
    // PDF numbers support decimals without exponent syntax.
    let formatted = format!("{value:.12}");
    Ok(formatted
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned())
}

fn io(error: std::io::Error) -> String {
    error.to_string()
}
