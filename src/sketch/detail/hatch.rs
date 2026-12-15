//! Explicit hatch strokes clipped to the analytic section boundary.

use super::{
    MAX_HATCH_LINES, MIN_LENGTH_MM, Point, positive,
    scene::{Graphic, along, dot, sub},
};

pub(super) fn lines(
    boundary: &Graphic,
    cutouts: &[Graphic],
    angle: f64,
    spacing: f64,
    work: &mut usize,
) -> Result<Vec<Graphic>, String> {
    positive(spacing)?;
    if !(-36_000.0..=36_000.0).contains(&angle) {
        return Err("hatch angle is out of range".into());
    }
    if !matches!(
        boundary,
        Graphic::Circle { .. } | Graphic::Path { closed: true, .. }
    ) {
        return Err("hatch requires a closed rectangle or circle boundary".into());
    }
    if cutouts
        .iter()
        .any(|shape| !matches!(shape, Graphic::Circle { .. }))
    {
        return Err("hatch cutouts must refer to circles".into());
    }
    let (sin, cos) = angle.to_radians().sin_cos();
    let axis = [cos, sin];
    let normal = [-sin, cos];
    let [lo, hi] = match boundary {
        Graphic::Circle { center, radius } => {
            let intercept = dot(normal, *center);
            [intercept - radius, intercept + radius]
        }
        Graphic::Path { points, .. } => {
            points
                .iter()
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], &point| {
                    let intercept = dot(normal, point);
                    [lo.min(intercept), hi.max(intercept)]
                })
        }
        _ => unreachable!("checked boundary"),
    };
    let start = (lo / spacing).ceil() as i64;
    let end = (hi / spacing).floor() as i64;
    let candidates = if end >= start {
        (end - start + 1) as u64
    } else {
        0
    };
    if candidates > (MAX_HATCH_LINES - *work) as u64 {
        return Err("sketch hatch line budget exceeded; use a larger spacing".into());
    }
    *work += candidates as usize;
    let mut shapes = Vec::new();
    for index in start..=end {
        let origin = along([0.0, 0.0], normal, index as f64 * spacing);
        let Some([start, end]) = interval(boundary, origin, axis, normal) else {
            continue;
        };
        let mut holes = cutouts
            .iter()
            .filter_map(|hole| interval(hole, origin, axis, normal))
            .map(|[lo, hi]| [lo.max(start), hi.min(end)])
            .filter(|[lo, hi]| lo < hi)
            .collect::<Vec<_>>();
        holes.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
        let mut left = start;
        for [lo, hi] in holes.into_iter().chain([[end, end]]) {
            if lo - left > MIN_LENGTH_MM {
                if *work == MAX_HATCH_LINES {
                    return Err("sketch hatch line budget exceeded; use a larger spacing".into());
                }
                *work += 1;
                shapes.push(Graphic::Line {
                    from: along(origin, axis, left),
                    to: along(origin, axis, lo),
                });
            }
            left = left.max(hi);
        }
    }
    Ok(shapes)
}

fn interval(shape: &Graphic, origin: Point, axis: Point, normal: Point) -> Option<[f64; 2]> {
    match shape {
        Graphic::Circle { center, radius } => {
            let relative = sub(*center, origin);
            let perpendicular = dot(relative, normal).abs();
            if perpendicular >= *radius {
                return None;
            }
            let half = ((radius - perpendicular) * (radius + perpendicular)).sqrt();
            let middle = dot(relative, axis);
            Some([middle - half, middle + half])
        }
        Graphic::Path {
            points,
            closed: true,
            ..
        } => {
            let cross = |a: Point, b: Point| a[0] * b[1] - a[1] * b[0];
            let mut min = f64::NEG_INFINITY;
            let mut max = f64::INFINITY;
            for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)) {
                let edge = sub(b, a);
                let slope = cross(edge, axis);
                let intercept = cross(edge, sub(origin, a));
                // Rectangle vertices arrive counterclockwise under positive uniform scale.
                if slope.abs() <= 1e-12 * edge[0].hypot(edge[1]) {
                    if intercept <= 0.0 {
                        return None;
                    }
                } else if slope > 0.0 {
                    min = min.max(-intercept / slope);
                } else {
                    max = max.min(-intercept / slope);
                }
            }
            (min < max).then_some([min, max])
        }
        _ => None,
    }
}
