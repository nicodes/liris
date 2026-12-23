use std::fmt::Write;

use svgtypes::{PathParser, PathSegment};

use crate::PathData;

mod arc;

const MAX_DATA_BYTES: usize = 512 * 1024;
const MAX_SEGMENTS: usize = 32_768;

pub(super) fn parse(data: &str) -> Result<PathData, String> {
    check_data_size(data)?;
    // Every existing Liris path stores one explicit command per segment. Keep
    // its original spelling so reimporting an export leaves the path text intact.
    let explicit_segments = data
        .bytes()
        .filter(|byte| byte.is_ascii_alphabetic() && !matches!(byte, b'e' | b'E'))
        .count();
    check_segment_count(explicit_segments)?;
    if let Ok(path) = PathData::strict(data.to_owned()) {
        return Ok(path);
    }

    normalize(data)
}

pub(super) fn line(start: [f64; 2], end: [f64; 2]) -> Result<PathData, String> {
    let mut output = Output::default();
    output.write('M', &[start])?;
    output.write('L', &[end])?;
    PathData::try_from(output.data)
}

pub(super) fn point_list(points: &str, closed: bool) -> Result<PathData, String> {
    check_data_size(points)?;
    if !points.bytes().all(|byte| {
        byte.is_ascii_digit()
            || svg_whitespace(byte)
            || matches!(byte, b',' | b'.' | b'+' | b'-' | b'e' | b'E')
    }) {
        return Err("invalid SVG points list: expected only coordinates and separators".into());
    }

    // A move followed by extra coordinate pairs is SVG's shorthand for a
    // sequence of lines. The path parser reports malformed and unpaired data.
    let mut data = format!("M {points}");
    if closed {
        data.push_str(" Z");
    }
    normalize(&data).map_err(|error| format!("invalid SVG points list: {error}"))
}

fn check_data_size(data: &str) -> Result<(), String> {
    if data.len() > MAX_DATA_BYTES {
        return Err(format!(
            "SVG path data exceeds the {MAX_DATA_BYTES} byte limit"
        ));
    }
    Ok(())
}

fn check_segment_count(count: usize) -> Result<(), String> {
    if count > MAX_SEGMENTS {
        return Err(format!("SVG path exceeds the {MAX_SEGMENTS} segment limit"));
    }
    Ok(())
}

fn svg_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

#[derive(Clone, Copy)]
enum Control {
    None,
    Cubic([f64; 2]),
    Quadratic([f64; 2]),
}

fn reflect(point: [f64; 2], control: [f64; 2]) -> [f64; 2] {
    [
        point[0].mul_add(2.0, -control[0]),
        point[1].mul_add(2.0, -control[1]),
    ]
}

pub(crate) fn normalize(data: &str) -> Result<PathData, String> {
    // The grammar disallows commas between a command's final coordinate and
    // the next explicit command or end of data. The parser tolerates these.
    let mut after_comma = false;
    for byte in data.bytes().filter(|byte| !svg_whitespace(*byte)) {
        if after_comma && !matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.') {
            return Err("invalid comma in SVG path data".into());
        }
        after_comma = byte == b',';
    }
    if after_comma {
        return Err("trailing comma in SVG path data".into());
    }

    let mut output = Output::default();
    let mut current = [0.0, 0.0];
    let mut subpath_start = current;
    let mut control = Control::None;
    for (index, segment) in PathParser::from(data).enumerate() {
        check_segment_count(index + 1)?;
        let segment = segment.map_err(|error| format!("invalid SVG path data: {error}"))?;
        let absolute = |x, y| {
            if segment.is_abs() {
                [x, y]
            } else {
                [current[0] + x, current[1] + y]
            }
        };
        let previous_control = std::mem::replace(&mut control, Control::None);
        current = match segment {
            PathSegment::MoveTo { x, y, .. } => {
                subpath_start = absolute(x, y);
                output.write('M', &[subpath_start])?;
                subpath_start
            }
            PathSegment::LineTo { x, y, .. } => {
                let end = absolute(x, y);
                output.write('L', &[end])?;
                end
            }
            PathSegment::HorizontalLineTo { x, .. } => {
                let end = [absolute(x, 0.0)[0], current[1]];
                output.write('L', &[end])?;
                end
            }
            PathSegment::VerticalLineTo { y, .. } => {
                let end = [current[0], absolute(0.0, y)[1]];
                output.write('L', &[end])?;
                end
            }
            PathSegment::CurveTo {
                x1,
                y1,
                x2,
                y2,
                x,
                y,
                ..
            } => {
                let first = absolute(x1, y1);
                let second = absolute(x2, y2);
                let end = absolute(x, y);
                output.write('C', &[first, second, end])?;
                control = Control::Cubic(second);
                end
            }
            PathSegment::SmoothCurveTo { x2, y2, x, y, .. } => {
                let first = match previous_control {
                    Control::Cubic(point) => reflect(current, point),
                    _ => current,
                };
                let second = absolute(x2, y2);
                let end = absolute(x, y);
                output.write('C', &[first, second, end])?;
                control = Control::Cubic(second);
                end
            }
            PathSegment::Quadratic { x1, y1, x, y, .. } => {
                let handle = absolute(x1, y1);
                let end = absolute(x, y);
                output.write('Q', &[handle, end])?;
                control = Control::Quadratic(handle);
                end
            }
            PathSegment::SmoothQuadratic { x, y, .. } => {
                let handle = match previous_control {
                    Control::Quadratic(point) => reflect(current, point),
                    _ => current,
                };
                let end = absolute(x, y);
                output.write('Q', &[handle, end])?;
                control = Control::Quadratic(handle);
                end
            }
            PathSegment::ClosePath { .. } => {
                output.write('Z', &[])?;
                subpath_start
            }
            PathSegment::EllipticalArc {
                rx,
                ry,
                x_axis_rotation,
                large_arc,
                sweep,
                x,
                y,
                ..
            } => {
                let end = absolute(x, y);
                arc::write(
                    &mut output,
                    current,
                    end,
                    arc::Parameters {
                        radii: [rx, ry],
                        rotation: x_axis_rotation,
                        large: large_arc,
                        sweep,
                    },
                )?;
                end
            }
        };
    }

    PathData::strict(output.data)
}

#[derive(Default)]
struct Output {
    data: String,
    segments: usize,
}

impl Output {
    fn write(&mut self, command: char, points: &[[f64; 2]]) -> Result<(), String> {
        self.segments += 1;
        check_segment_count(self.segments)?;
        if !self.data.is_empty() {
            self.data.push(' ');
        }
        self.data.push(command);
        for coordinate in points.iter().flatten().copied() {
            if !coordinate.is_finite() {
                return Err("SVG path normalization produced a non-finite coordinate".into());
            }
            let magnitude = coordinate.abs();
            // Avoid expanding a short exponent into hundreds of characters.
            if magnitude >= 1e16 || (magnitude != 0.0 && magnitude < 1e-6) {
                write!(self.data, " {coordinate:e}").expect("writing to a String is infallible");
            } else {
                write!(self.data, " {coordinate}").expect("writing to a String is infallible");
            }
        }
        check_data_size(&self.data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_relative_moves_implicit_lines_and_axis_aligned_commands() {
        let path = parse("m10 20 5-3 2 4 h3 4 V30 35 z l2-3 m1 2 3 4 Z").unwrap();
        assert_eq!(
            path.as_str(),
            "M 10 20 L 15 17 L 17 21 L 20 21 L 24 21 L 24 30 L 24 35 Z L 12 17 M 13 19 L 16 23 Z"
        );
        assert_eq!(
            parse(" M.5.75l.25-.25 H1e1 ").unwrap().as_str(),
            "M 0.5 0.75 L 0.75 0.5 L 10 0.5"
        );
    }

    #[test]
    fn reflects_only_the_compatible_preceding_curve_handle() {
        let path = parse(
            "M10 10 C12 13 15 16 20 20 s2 4 10 10 3 6 10 0 Q45 35 50 30 t10 -5 10 5 S80 40 90 30 T100 30 Z t4 3",
        )
        .unwrap();
        assert_eq!(
            path.as_str(),
            "M 10 10 C 12 13 15 16 20 20 C 25 24 22 24 30 30 C 38 36 33 36 40 30 Q 45 35 50 30 Q 55 25 60 25 Q 65 25 70 30 C 70 30 80 40 90 30 Q 90 30 100 30 Z Q 10 10 14 13"
        );
    }

    #[test]
    fn preserves_existing_absolute_path_spelling() {
        let data = " M0,.5L3-1Q6,4 .8 5C1 2 3 4 5 6Z ";
        assert_eq!(parse(data).unwrap().as_str(), data);
    }

    #[test]
    fn rejects_incomplete_or_nonfinite_path_geometry() {
        for malformed in [
            "",
            "h10 v10",
            "M0 10",
            "M0 0 Z",
            "M0 0 L1",
            "M0,0 l2,3,",
            "M0,0, L2,3",
            "M,0,0 L2,3",
            "M0,0 l2,,3",
            "M0 0 l1e- 3",
            "M0 0 l0 1e309",
            "M1e308 0 h1e308",
            "M0 0 Q0 0 1e308 0 T10 20",
            "M0 0 L2 2 z 3 4",
            "M0 0 L2 2 R3 4",
        ] {
            assert!(parse(malformed).is_err(), "accepted {malformed:?}");
        }
    }

    fn cubic_points(data: &str) -> Vec<[f64; 2]> {
        parse(data)
            .unwrap()
            .points()
            .as_array()
            .unwrap()
            .iter()
            .filter(|point| point["command"] == "C")
            .map(|point| [point["x"].as_f64().unwrap(), point["y"].as_f64().unwrap()])
            .collect()
    }

    fn close_to(actual: [f64; 2], expected: [f64; 2]) {
        for (actual, expected) in actual.into_iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 1e-12,
                "{actual} is not near {expected}"
            );
        }
    }

    #[test]
    fn elliptical_arcs_use_quarter_turn_cubics_and_exact_endpoints() {
        let points = cubic_points("M10 48 A33 33 0 1 1 76 48 A33 33 0 1 1 10 48");
        assert_eq!(points.len(), 12);
        let kappa = 4.0 * (2.0_f64.sqrt() - 1.0) / 3.0;
        close_to(points[0], [10.0, 48.0 - 33.0 * kappa]);
        close_to(points[1], [43.0 - 33.0 * kappa, 15.0]);
        close_to(points[2], [43.0, 15.0]);
        close_to(points[3], [43.0 + 33.0 * kappa, 15.0]);
        assert_eq!(points[5], [76.0, 48.0]);
        assert_eq!(points[11], [10.0, 48.0]);
        let precise = cubic_points("M0 0 A3 2 28 0 0 1.2345678901234567 0.12345678901234567");
        assert_eq!(
            precise.last(),
            Some(&[1.2345678901234567, 0.12345678901234567])
        );
    }

    #[test]
    fn rotates_ellipses_and_respects_the_large_and_sweep_flags() {
        let rotated = cubic_points("M0 8 A8 3 450 0 1 -3 0");
        let kappa = 4.0 * (2.0_f64.sqrt() - 1.0) / 3.0;
        assert_eq!(rotated.len(), 3);
        close_to(rotated[0], [-3.0 * kappa, 8.0]);
        close_to(rotated[1], [-3.0, 8.0 * kappa]);
        assert_eq!(rotated[2], [-3.0, 0.0]);

        for sweep in ["0", "1"] {
            let short = cubic_points(&format!("M0 0 A20 20 15 0 {sweep} 10 0"));
            let long = cubic_points(&format!("M0 0 A20 20 15 1 {sweep} 10 0"));
            assert_eq!(short.len(), 3);
            assert_eq!(long.len(), 12);
            let expected_side = if sweep == "1" { -1.0 } else { 1.0 };
            assert_eq!(short[0][1].signum(), expected_side);
            assert_eq!(long[0][1].signum(), expected_side);
            assert_eq!(long.last(), short.last());
        }
    }

    #[test]
    fn enlarges_undersized_radii_and_handles_compact_repeated_relative_arcs() {
        let corrected = cubic_points("M0 0 A2 4 0 0 1 10 0");
        assert_eq!(corrected.len(), 6);
        close_to(corrected[2], [5.0, -10.0]);
        assert_eq!(corrected[5], [10.0, 0.0]);
        assert_eq!(corrected, cubic_points("M0 0 A-2 -4 360 0 1 10 0"));
        let repeated = cubic_points("m10 48 a33 33 0 1166 0 33 33 0 11-66 0 z");
        let explicit = cubic_points("M10 48 A33 33 0 1 1 76 48 A33 33 0 1 1 10 48 Z");
        assert_eq!(repeated, explicit);
    }

    #[test]
    fn skips_coincident_arcs_converts_zero_radii_and_resets_smooth_controls() {
        assert_eq!(
            parse("M0 0 C1 1 2 2 3 3 a10 10 0 1 0 0 0 s4 5 7 9")
                .unwrap()
                .as_str(),
            "M 0 0 C 1 1 2 2 3 3 C 3 3 7 8 10 12"
        );
        assert_eq!(
            parse("M0 0 Q1 1 3 3 a0 10 0 1 0 4 5 t7 9")
                .unwrap()
                .as_str(),
            "M 0 0 Q 1 1 3 3 L 7 8 Q 7 8 14 17"
        );
        let after_arc = cubic_points("M0 0 C1 1 2 2 3 3 A3 3 0 0 1 6 6 S8 8 10 10");
        assert_eq!(after_arc[6], [6.0, 6.0]);
        let after_arc = parse("M0 0 Q1 1 3 3 A3 3 0 0 1 6 6 T10 10").unwrap();
        assert!(after_arc.as_str().ends_with("Q 6 6 10 10"));
    }

    #[test]
    fn bounds_arc_expansion_and_rejects_malformed_or_overflowing_arcs() {
        for malformed in [
            "M0 0 A3 4 5 2 0 6 7",
            "M0 0 A3 4 5 1 0 6",
            "M0 0 A3 4 5 1 .5 6 7",
            "M0 0 A1e309 4 5 1 0 6 7",
            "M1e308 0 a1 1 0 0 1 1e308 0",
            "M1e308 0 A1e308 1e308 0 1 1 1.1e308 0",
        ] {
            assert!(parse(malformed).is_err(), "accepted {malformed:?}");
        }
        let generated = format!("M0 0{} A1 1 0 1 1 2 2", " L1 1".repeat(MAX_SEGMENTS - 3));
        let error = parse(&generated).unwrap_err();
        assert!(error.contains("segment limit"), "{error}");
        // The uncorrected chord/radius ratio overflows, but the actual
        // corrected ellipse is a circle of radius five.
        let scaled = cubic_points("M0 0 A1e-310 1e-310 0 0 1 10 0");
        close_to(scaled[2], [5.0, -5.0]);
        assert_eq!(scaled[5], [10.0, 0.0]);
    }

    #[test]
    fn validates_the_entire_points_list() {
        let points = "0,0 10,0 20,5 0,10";
        assert_eq!(
            point_list(points, false).unwrap().as_str(),
            "M 0 0 L 10 0 L 20 5 L 0 10"
        );
        assert_eq!(
            point_list(points, true).unwrap().as_str(),
            "M 0 0 L 10 0 L 20 5 L 0 10 Z"
        );
        for invalid in ["", "0 1", "0 1 2", "0 0 1 2 9", "0 0 1 2 Z", "1 2 3 4,"] {
            for closed in [false, true] {
                assert!(point_list(invalid, closed).is_err(), "accepted {invalid:?}");
            }
        }
    }

    #[test]
    fn bounds_both_original_and_expanded_path_data() {
        let exact = format!("M0 0{}", "L1 1".repeat(MAX_SEGMENTS - 1));
        assert!(parse(&exact).is_ok());
        let explicit = format!("{exact}L2 2");
        assert!(parse(&explicit).unwrap_err().contains("segment limit"));
        let implicit = format!("m0 0{}", " 1 1".repeat(MAX_SEGMENTS));
        assert!(parse(&implicit).unwrap_err().contains("segment limit"));
        assert!(
            point_list(&"0 0 ".repeat(MAX_SEGMENTS + 1), true)
                .unwrap_err()
                .contains("segment limit")
        );
        assert!(
            parse(&" ".repeat(MAX_DATA_BYTES + 1))
                .unwrap_err()
                .contains("byte limit")
        );
        let expansion = format!(
            "m1.234567890123456e60 1.234567890123456e60{}",
            " c1 1 1 1 1 1".repeat(6_000),
        );
        assert!(expansion.len() < MAX_DATA_BYTES);
        assert!(parse(&expansion).unwrap_err().contains("byte limit"));
    }
}
