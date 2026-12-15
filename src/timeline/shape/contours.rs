//! Area-ranked correspondence for compound shape keys.

use super::{ContourPair, Cubic, ShapeKey, area, contour};

pub(super) fn match_outlines(a: &ShapeKey, b: &ShapeKey) -> Vec<ContourPair> {
    let (mut first, mut second) = (by_area(a), by_area(b));
    let mut output = Vec::with_capacity(first.len().max(second.len()));
    let matches = first.len().min(second.len());
    for (a, b) in first.drain(..matches).zip(second.drain(..matches)) {
        output.push(ContourPair::aligned(a, b));
    }
    for contour in first {
        let point = collapsed(&contour);
        output.push(ContourPair::new(&contour, &point));
    }
    for contour in second {
        let point = collapsed(&contour);
        output.push(ContourPair::new(&point, &contour));
    }
    output
}

fn by_area(key: &ShapeKey) -> Vec<Vec<Cubic>> {
    let outlines = if key.is_compound() {
        key.0.outlines.clone()
    } else {
        vec![contour(key, false)]
    };
    let mut ranked = outlines
        .into_iter()
        .enumerate()
        .map(|(order, contour)| {
            let [x, y] = contour[0][0];
            let local = contour
                .iter()
                .map(|curve| curve.map(|[u, v]| [u - x, v - y]))
                .collect::<Vec<_>>();
            (area(&local).abs(), order, contour)
        })
        .collect::<Vec<_>>();
    ranked.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
    // Restore authored order for equal areas, allowing for roundoff when
    // identical contours are translated or use different starting vertices.
    let mut begin = 0;
    while begin < ranked.len() {
        let largest = ranked[begin].0;
        let tolerance = largest * 64.0 * f64::EPSILON;
        let end = begin + ranked[begin..].partition_point(|entry| largest - entry.0 <= tolerance);
        ranked[begin..end].sort_unstable_by_key(|entry| entry.1);
        begin = end;
    }
    ranked.into_iter().map(|(_, _, contour)| contour).collect()
}

fn collapsed(contour: &[Cubic]) -> Vec<Cubic> {
    // The first move and every edge endpoint contribute to the average,
    // including the last endpoint that returns to the first point.
    let mut center = contour[0][0];
    for curve in contour {
        center[0] += curve[3][0];
        center[1] += curve[3][1];
    }
    let center = center.map(|sum| sum / (contour.len() + 1) as f64);
    vec![[center; 4]; contour.len()]
}
