use std::fmt::Write;

use super::{
    Sketch,
    solve::{ResolvedEntity, ResolvedGeometry},
};

pub(super) fn viewport(sketch: &Sketch, entities: &[ResolvedEntity]) -> [f64; 4] {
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

pub(super) fn export(sketch: &Sketch, entities: &[ResolvedEntity]) -> String {
    let [x, y, w, h] = viewport(sketch, entities);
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
        for entity in entities.iter().filter(|entity| entity.layer == layer.id) {
            let id = &entity.id;
            match entity.geometry {
                ResolvedGeometry::Line { from: [x1, y1], to: [x2, y2] } =>
                    writeln!(out, "    <line id=\"entity-{id}\" x1=\"{x1}\" y1=\"{}\" x2=\"{x2}\" y2=\"{}\"/>", -y1, -y2).unwrap(),
                ResolvedGeometry::Rectangle { origin: [x, y], width, height } =>
                    writeln!(out, "    <rect id=\"entity-{id}\" x=\"{x}\" y=\"{}\" width=\"{width}\" height=\"{height}\"/>", -(y + height)).unwrap(),
                ResolvedGeometry::Circle { center: [x, y], radius } =>
                    writeln!(out, "    <circle id=\"entity-{id}\" cx=\"{x}\" cy=\"{}\" r=\"{radius}\"/>", -y).unwrap(),
            }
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
