use kurbo::{Affine, BezPath, Ellipse, Point, Rect, Shape as KurboShape};

use crate::{Blend, Document, Layer, Matrix, Shape, bounds::parent_transform, groups::Hierarchy};

use super::{MAX_STENCIL_SVG_BYTES, MM_PER_INCH, PathData, STENCIL_DEFAULT_DPI, Stencil};

pub(super) fn import(svg: &str) -> Result<Stencil, String> {
    if svg.len() > MAX_STENCIL_SVG_BYTES {
        return Err(format!("stencil SVG exceeds {MAX_STENCIL_SVG_BYTES} bytes"));
    }
    let (source, [width, height]) = Document::from_stencil_svg(svg)?;
    for group in &source.groups {
        if group.clip.is_some()
            || group.opacity != 1.0
            || !matches!(group.blend, Blend::PassThrough | Blend::Normal)
        {
            return Err(
                "stencil SVG does not support clipping, partial opacity or blend effects".into(),
            );
        }
    }
    let hierarchy = Hierarchy::new(&source)?;
    let hidden = source.nonrendering_group_members();
    if let Some(group) = source.groups.iter().find(|group| {
        !group.effects.is_empty() && group.visible && !hidden.contains(group.id.as_str())
    }) {
        return Err(format!(
            "stencil SVG group {:?} has unsupported live effects",
            group.id
        ));
    }
    let scale = MM_PER_INCH / STENCIL_DEFAULT_DPI;
    let mut shapes = Vec::new();
    for layer in source.layers.iter().filter(|layer| {
        layer.visible && layer.opacity != 0.0 && !hidden.contains(layer.id.as_str())
    }) {
        if layer.opacity != 1.0
            || layer.gradient.is_some()
            || layer.pattern.is_some()
            || !layer.effects.is_empty()
            || layer.blend != Blend::Normal
        {
            return Err(format!(
                "stencil SVG layer {:?} has unsupported paint, opacity or effects",
                layer.id
            ));
        }
        let visible_stroke = layer.stroke != "none" && layer.stroke_width > 0.0;
        if layer.fill == "none" && !visible_stroke {
            continue;
        }
        if visible_stroke && !layer.stroke_style.dashes.is_empty() {
            return Err(format!(
                "stencil SVG layer {:?} has an unsupported dashed stroke",
                layer.id
            ));
        }
        let world = parent_transform(&source, &hierarchy, &layer.id)?
            .compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
        let (paths, pose) = outlines(layer)?;
        let matrix = Affine::scale(scale) * Affine::new(world.compose(pose)?.0);
        shapes.push((
            layer.fill_rule,
            paths.into_iter().map(|path| matrix * path).collect(),
        ));
    }
    Stencil::make(width * scale, height * scale, shapes)
}

fn outlines(layer: &Layer) -> Result<(Vec<BezPath>, Matrix), String> {
    if matches!(layer.kind, Shape::Raster) {
        return Err(
            "stencil vector input requires closed SVG artwork without embedded images".into(),
        );
    }
    if matches!(layer.kind, Shape::Rectangle) {
        let path = Rect::new(
            layer.x,
            layer.y,
            layer.x + layer.width,
            layer.y + layer.height,
        )
        .to_path(0.0);
        return Ok((vec![path], Matrix::IDENTITY));
    }
    if matches!(layer.kind, Shape::Ellipse) {
        let (rx, ry) = (layer.width / 2.0, layer.height / 2.0);
        let mut path = Ellipse::new((layer.x + rx, layer.y + ry), (rx, ry), 0.0).to_path(0.001);
        path.close_path();
        return Ok((vec![path], Matrix::IDENTITY));
    }
    let path = layer.d.as_ref().ok_or("stencil SVG path is empty")?;
    let matrix = Matrix([
        layer.width / layer.view_width.ok_or("missing SVG path view width")?,
        0.0,
        0.0,
        layer.height / layer.view_height.ok_or("missing SVG path view height")?,
        layer.x,
        layer.y,
    ]);
    let paths = closed_paths(path, layer.fill != "none")
        .map_err(|error| format!("stencil SVG layer {:?}: {error}", layer.id))?;
    Ok((paths, matrix))
}

fn closed_paths(source: &PathData, fill_closes: bool) -> Result<Vec<BezPath>, String> {
    let mut paths = Vec::new();
    let mut path = BezPath::new();
    let mut start = Point::ORIGIN;
    let mut end = start;
    let finish =
        |path: &mut BezPath, paths: &mut Vec<BezPath>, start: Point, end: Point, closed: bool| {
            if path.elements().len() <= 1 {
                *path = BezPath::new();
                return Ok(());
            }
            if !closed && !fill_closes && start != end {
                return Err("stroke-only artwork must use closed cut paths");
            }
            path.close_path();
            paths.push(std::mem::take(path));
            Ok(())
        };
    for segment in source.segments() {
        let at = |i: usize| {
            Point::new(
                segment.coordinates[i].value,
                segment.coordinates[i + 1].value,
            )
        };
        match segment.command {
            b'M' => {
                finish(&mut path, &mut paths, start, end, false)?;
                start = at(0);
                end = start;
                path.move_to(start);
            }
            b'L' => {
                end = at(0);
                path.line_to(end);
            }
            b'Q' => {
                end = at(2);
                path.quad_to(at(0), end);
            }
            b'C' => {
                end = at(4);
                path.curve_to(at(0), at(2), end);
            }
            b'Z' => {
                finish(&mut path, &mut paths, start, end, true)?;
                path.move_to(start);
                end = start;
            }
            _ => unreachable!("validated SVG path command"),
        }
    }
    finish(&mut path, &mut paths, start, end, false)?;
    Ok(paths)
}
