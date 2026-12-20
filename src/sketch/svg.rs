use std::fmt::Write;

use super::{
    Sketch,
    arc::CircularArc,
    detail::{Graphic, Mark, MarkKind},
    solve::{ResolvedEntity, ResolvedGeometry},
};

pub(super) fn viewport(sketch: &Sketch, entities: &[ResolvedEntity], marks: &[Mark]) -> [f64; 4] {
    let mut bounds = None::<[[f64; 2]; 2]>;
    for entity in entities {
        if !sketch.layer(&entity.layer).is_ok_and(|layer| layer.visible) {
            continue;
        }
        let [[x0, y0], [x1, y1]] = entity.geometry.bounds();
        bounds = Some(match bounds {
            None => [[x0, y0], [x1, y1]],
            Some([[left, bottom], [right, top]]) => {
                [[left.min(x0), bottom.min(y0)], [right.max(x1), top.max(y1)]]
            }
        });
    }
    for mark in marks
        .iter()
        .filter(|mark| sketch.layer(&mark.layer).is_ok_and(|layer| layer.visible))
    {
        for [x, y] in mark.shapes.iter().flat_map(Graphic::points) {
            bounds = Some(match bounds {
                None => [[x, y], [x, y]],
                Some([[x0, y0], [x1, y1]]) => [[x0.min(x), y0.min(y)], [x1.max(x), y1.max(y)]],
            });
        }
    }
    let Some([[x0, y0], [x1, y1]]) = bounds else {
        return [-10.0, -65.0, 100.0, 75.0];
    };
    let (width, height) = (x1 - x0, y1 - y0);
    let padding = (width.max(height) * 0.08).clamp(1.0, 10.0);
    [
        x0 - padding,
        -y1 - padding,
        width + 2.0 * padding,
        height + 2.0 * padding,
    ]
}

pub(super) fn export(sketch: &Sketch, entities: &[ResolvedEntity], marks: &[Mark]) -> String {
    let [x, y, w, h] = viewport(sketch, entities, marks);
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}mm\" height=\"{h}mm\" viewBox=\"{x} {y} {w} {h}\" fill=\"none\" stroke-width=\"0.25\" stroke-linecap=\"round\" stroke-linejoin=\"round\">\n  <title>Sculpt sketch</title>\n"
    );
    for layer in &sketch.layers {
        write!(
            out,
            "  <g id=\"layer-{}\" stroke=\"{}\"",
            layer.id, layer.color
        )
        .unwrap();
        if !layer.visible {
            out.push_str(" display=\"none\"");
        }
        if layer.locked {
            out.push_str(" data-locked=\"true\"");
        }
        out.push_str(">\n    <title>");
        escape_text(&layer.name, &mut out);
        out.push_str("</title>\n");
        for mark in marks
            .iter()
            .filter(|mark| mark.layer == layer.id && mark.kind == MarkKind::Hatch)
        {
            write_mark(&mut out, mark, &layer.color);
        }
        for entity in entities.iter().filter(|entity| entity.layer == layer.id) {
            let id = &entity.id;
            match entity.geometry {
                ResolvedGeometry::Line { from: [x1, y1], to: [x2, y2] } =>
                    writeln!(out, "    <line id=\"entity-{id}\" x1=\"{x1}\" y1=\"{}\" x2=\"{x2}\" y2=\"{}\"/>", -y1, -y2).unwrap(),
                ResolvedGeometry::Rectangle { origin: [x, y], width, height } =>
                    writeln!(out, "    <rect id=\"entity-{id}\" x=\"{x}\" y=\"{}\" width=\"{width}\" height=\"{height}\"/>", -(y + height)).unwrap(),
                ResolvedGeometry::Arc { arc } =>
                    write_arc(&mut out, arc, 0.0, &format!(" id=\"entity-{id}\"")),
                ResolvedGeometry::Circle { center: [x, y], radius } =>
                    writeln!(out, "    <circle id=\"entity-{id}\" cx=\"{x}\" cy=\"{}\" r=\"{radius}\"/>", -y).unwrap(),
            }
        }
        for mark in marks
            .iter()
            .filter(|mark| mark.layer == layer.id && mark.kind != MarkKind::Hatch)
        {
            write_mark(&mut out, mark, &layer.color);
        }
        out.push_str("  </g>\n");
    }
    out.push_str("</svg>\n");
    out
}

fn escape_text(text: &str, output: &mut String) {
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            other => output.push(other),
        }
    }
}

fn write_mark(out: &mut String, mark: &Mark, color: &str) {
    let (kind, stroke) = match mark.kind {
        MarkKind::Hatch => ("hatch", 0.13),
        MarkKind::Instance => ("instance", 0.25),
        MarkKind::Array => ("array", 0.25),
        MarkKind::Measurement => ("measurement", 0.18),
        MarkKind::Radial => ("radial", 0.18),
    };
    writeln!(
        out,
        "    <g id=\"{kind}-{}\" stroke-width=\"{stroke}\" color=\"{color}\">",
        mark.id
    )
    .unwrap();
    for shape in &mark.shapes {
        write_graphic(out, shape, 0.0);
    }
    out.push_str("    </g>\n");
}

fn write_arc(out: &mut String, arc: CircularArc, bottom: f64, attributes: &str) {
    let [[x, y], [u, v]] = arc.endpoints();
    let r = arc.radius;
    let large = u8::from(arc.sweep_angle > 180.0);
    writeln!(
        out,
        "      <path{attributes} d=\"M {x} {} A {r} {r} 0 {large} 0 {u} {}\"/>",
        bottom - y,
        bottom - v
    )
    .unwrap();
}

pub(super) fn write_graphic(out: &mut String, graphic: &Graphic, bottom: f64) {
    match graphic {
        Graphic::Line {
            from: [x, y],
            to: [u, v],
        } => {
            writeln!(
                out,
                "      <line x1=\"{x}\" y1=\"{}\" x2=\"{u}\" y2=\"{}\"/>",
                bottom - y,
                bottom - v
            )
            .unwrap();
        }
        Graphic::Path {
            points,
            closed,
            filled,
        } => {
            let element = if *closed { "polygon" } else { "polyline" };
            write!(out, "      <{element} points=\"").unwrap();
            for [x, y] in points {
                write!(out, "{x},{} ", bottom - y).unwrap();
            }
            if *filled {
                out.push_str("\" stroke=\"none\" fill=\"currentColor\"");
            } else {
                out.push('"');
            }
            out.push_str("/>\n");
        }
        Graphic::Arc { arc } => write_arc(out, *arc, bottom, ""),
        Graphic::Circle {
            center: [x, y],
            radius,
        } => {
            writeln!(
                out,
                "      <circle cx=\"{x}\" cy=\"{}\" r=\"{radius}\"/>",
                bottom - y
            )
            .unwrap();
        }
        Graphic::Text {
            at: [x, y],
            text,
            height,
            rotation,
        } => {
            let y = bottom - y;
            write!(out,"      <text x=\"{x}\" y=\"{y}\" text-anchor=\"middle\" font-family=\"Helvetica, sans-serif\" font-size=\"{height}\" stroke=\"none\" fill=\"currentColor\" transform=\"rotate({} {x} {y})\">",-rotation).unwrap();
            escape_text(text, out);
            out.push_str("</text>\n");
        }
    }
}
