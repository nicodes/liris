use std::f64::consts::{FRAC_PI_2, TAU};

use super::Output;

type Point = [f64; 2];

pub(super) struct Parameters {
    pub(super) radii: Point,
    pub(super) rotation: f64,
    pub(super) large: bool,
    pub(super) sweep: bool,
}

pub(super) fn write(
    output: &mut Output,
    start: Point,
    end: Point,
    arc: Parameters,
) -> Result<(), String> {
    if !start
        .into_iter()
        .chain(end)
        .chain(arc.radii)
        .chain([arc.rotation])
        .all(f64::is_finite)
    {
        return Err("SVG arc requires finite coordinates, radii, and rotation".into());
    }
    if start == end {
        return Ok(());
    }
    let [mut rx, mut ry] = arc.radii.map(f64::abs);
    if rx == 0.0 || ry == 0.0 {
        return output.write('L', &[end]);
    }

    // Express half the endpoint chord in the ellipse's unrotated coordinates.
    // https://www.w3.org/TR/SVG11/implnote.html#ArcImplementationNotes
    let (sin, cos) = match arc.rotation.rem_euclid(360.0) {
        0.0 | 360.0 => (0.0, 1.0),
        90.0 => (1.0, 0.0),
        180.0 => (0.0, -1.0),
        270.0 => (-1.0, 0.0),
        angle => angle.to_radians().sin_cos(),
    };
    let dx = half_difference(start[0], end[0]);
    let dy = half_difference(start[1], end[1]);
    let chord = [cos.mul_add(dx, sin * dy), (-sin).mul_add(dx, cos * dy)];

    let (direction, distance) = unit_chord(chord, &mut rx, &mut ry)?;
    // The normalized center is perpendicular to the chord. Separate its
    // direction and magnitude to avoid dividing by a tiny squared chord.
    let side = if arc.large == arc.sweep { -1.0 } else { 1.0 };
    let offset = side * ((1.0 - distance) * (1.0 + distance)).sqrt();
    let start_radial = [
        direction[0] * distance - direction[1] * offset,
        direction[1] * distance + direction[0] * offset,
    ];
    let short = 2.0 * distance.asin();
    let sweep = if arc.large { TAU - short } else { short };
    let sweep = if arc.sweep { sweep } else { -sweep };

    // Subdivide at quarter turns. Snap the section count at exact quadrants
    // against small inverse-trig rounding errors.
    let sections = (sweep.abs() / FRAC_PI_2 - 8.0 * f64::EPSILON)
        .ceil()
        .max(1.0) as u32;
    let step = sweep / f64::from(sections);
    let tangent_scale = (4.0 / 3.0) * (step / 4.0).tan();
    let project = |[x, y]: Point| {
        [
            (rx * cos).mul_add(x, -(ry * sin) * y),
            (rx * sin).mul_add(x, (ry * cos) * y),
        ]
    };
    let tangent = |[x, y]: Point| project([-y * tangent_scale, x * tangent_scale]);
    let mut anchor = start;
    let mut handle = tangent(start_radial);

    for section in 1..=sections {
        let angle = step * f64::from(section);
        let (sin, cos) = angle.sin_cos();
        let [x, y] = start_radial;
        let next_radial = [cos.mul_add(x, -sin * y), sin.mul_add(x, cos * y)];
        let next = if section == sections {
            end
        } else {
            // Project the displacement from the known exact start rather
            // than add two potentially large, nearly cancelling positions.
            let cos_minus_one = -2.0 * (angle / 2.0).sin().powi(2);
            let delta = project([
                cos_minus_one.mul_add(x, -sin * y),
                sin.mul_add(x, cos_minus_one * y),
            ]);
            [start[0] + delta[0], start[1] + delta[1]]
        };
        let next_handle = tangent(next_radial);
        output.write(
            'C',
            &[
                [anchor[0] + handle[0], anchor[1] + handle[1]],
                [next[0] - next_handle[0], next[1] - next_handle[1]],
                next,
            ],
        )?;
        anchor = next;
        handle = next_handle;
    }
    Ok(())
}

fn half_difference(a: f64, b: f64) -> f64 {
    let difference = a - b;
    if difference.is_finite() {
        difference / 2.0
    } else {
        a / 2.0 - b / 2.0
    }
}

// Return the unit direction and length of the chord normalized by the radii.
// For an ellipse too small to span the chord, grow both radii uniformly.
fn unit_chord(chord: Point, rx: &mut f64, ry: &mut f64) -> Result<(Point, f64), String> {
    const RANGE: &str = "SVG arc exceeds the representable coordinate range";

    if !chord.into_iter().all(f64::is_finite) || chord == [0.0, 0.0] {
        return Err(RANGE.into());
    }
    let x = chord[0] / *rx;
    let y = chord[1] / *ry;
    let length = x.hypot(y);
    if length == 0.0 {
        return Err(RANGE.into());
    }
    if length.is_finite() {
        let unit = [x / length, y / length];
        if length > 1.0 {
            *rx *= length;
            *ry *= length;
            if !rx.is_finite() || !ry.is_finite() {
                return Err(RANGE.into());
            }
        }
        return Ok((unit, length.min(1.0)));
    }

    // If the ratio itself overflows, the corrected radii can still fit.
    // Keep the uniform scale in logarithmic form only in this extreme case.
    let log_x = chord[0].abs().ln() - rx.ln();
    let log_y = chord[1].abs().ln() - ry.ln();
    let max = log_x.max(log_y);
    let x = (log_x - max).exp().copysign(chord[0]);
    let y = (log_y - max).exp().copysign(chord[1]);
    let length = x.hypot(y);
    let correction = max + length.ln();
    *rx = (rx.ln() + correction).exp();
    *ry = (ry.ln() + correction).exp();
    if !rx.is_finite() || !ry.is_finite() {
        return Err(RANGE.into());
    }
    Ok(([x / length, y / length], 1.0))
}
