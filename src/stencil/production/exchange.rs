use std::fmt::Write;

use kurbo::Point;
use serde_json::{Value, json};

use super::{CutPath, Sheet};

pub(super) fn svg(sheet: &Sheet) -> String {
    let (width, height) = (sheet.bounds.width(), sheet.bounds.height());
    let mut text = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"0 0 {width} {height}\">\n"
    );
    for (layer, color, paths) in layers(sheet) {
        if paths.is_empty() {
            continue;
        }
        writeln!(
            text,
            "<g id=\"{layer}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"0.1\">"
        )
        .expect("writing to String cannot fail");
        write_svg_paths(&mut text, paths).expect("writing to String cannot fail");
        text.push_str("</g>\n");
    }
    text.push_str("</svg>\n");
    text
}

pub(super) fn write_svg_paths(text: &mut impl Write, paths: &[CutPath]) -> std::fmt::Result {
    for path in paths {
        let first = path.points[0];
        write!(text, "<path d=\"M {} {}", first.x, first.y)?;
        for point in &path.points[1..] {
            write!(text, " L {} {}", point.x, point.y)?;
        }
        if path.closed {
            text.write_str(" Z")?;
        }
        writeln!(text, "\"/>")?;
    }
    Ok(())
}

pub(super) fn dxf(sheet: &Sheet) -> String {
    let (width, height) = (sheet.bounds.width(), sheet.bounds.height());
    let mut text = format!(
        "0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\n4\n9\n$MEASUREMENT\n70\n1\n9\n$EXTMIN\n10\n0\n20\n0\n30\n0\n9\n$EXTMAX\n10\n{width}\n20\n{height}\n30\n0\n0\nENDSEC\n"
    );
    text.push_str("0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n70\n3\n");
    for (layer, color) in [("CUT", 7), ("REGISTRATION", 5), ("OVERLAP", 4)] {
        writeln!(text, "0\nLAYER\n100\nAcDbSymbolTableRecord\n100\nAcDbLayerTableRecord\n2\n{layer}\n70\n0\n62\n{color}\n6\nCONTINUOUS")
            .expect("writing to String cannot fail");
    }
    text.push_str("0\nENDTAB\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");
    for (layer, _, paths) in layers(sheet) {
        let layer = layer.to_ascii_uppercase();
        for path in paths {
            writeln!(
                text,
                "0\nLWPOLYLINE\n100\nAcDbEntity\n8\n{layer}\n100\nAcDbPolyline\n90\n{}\n70\n{}",
                path.points.len(),
                u8::from(path.closed),
            )
            .expect("writing to String cannot fail");
            for point in &path.points {
                writeln!(text, "10\n{}\n20\n{}", point.x, height - point.y)
                    .expect("writing to String cannot fail");
            }
        }
    }
    text.push_str("0\nENDSEC\n0\nEOF\n");
    text
}

pub(super) fn dry_run(sheet: &Sheet) -> Value {
    let mut position = Point::ORIGIN;
    let mut travel_length = 0.0;
    let mut cut_length = 0.0;
    let paths: Vec<_> = sheet
        .paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let first = path.points[0];
            let last = *path
                .points
                .last()
                .expect("cut paths contain at least two points");
            let distance = position.distance(first);
            let mut length = path
                .points
                .windows(2)
                .map(|edge| edge[0].distance(edge[1]))
                .sum::<f64>();
            if path.closed {
                length += last.distance(first);
            }
            let view = json!({
                "order": index + 1,
                "travel_from": [position.x,position.y],
                "travel_to": [first.x,first.y],
                "travel_length_mm": distance,
                "cut_length_mm": length,
                "cut": path.view()
            });
            position = if path.closed { first } else { last };
            travel_length += distance;
            cut_length += length;
            view
        })
        .collect();
    json!({
        "version":1,"kind":"stencil_dry_run","unit":"mm","axis":"x-right_y-down",
        "sheet":sheet.number,"origin":[sheet.bounds.x0,sheet.bounds.y0],
        "width":sheet.bounds.width(),"height":sheet.bounds.height(),
        "initial_position":[0.0,0.0],"paths":paths,
        "travel_length_mm":travel_length,"cut_length_mm":cut_length
    })
}

pub(super) fn layers(sheet: &Sheet) -> [(&'static str, &'static str, &[CutPath]); 3] {
    [
        ("cut", "#000000", &sheet.paths),
        ("registration", "#1867a4", &sheet.registration),
        ("overlap", "#777777", &sheet.guides),
    ]
}
