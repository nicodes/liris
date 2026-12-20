use super::*;

pub(super) fn geometry(
    kind: &str,
    data: &[Pair<'_>],
    units: f64,
) -> Result<ResolvedGeometry, String> {
    match kind {
        "LINE" => {
            planar(data, &[30, 31, 39])?;
            Ok(ResolvedGeometry::Line {
                from: point(data, 10, units)?,
                to: point(data, 11, units)?,
            })
        }
        "ARC" => {
            planar(data, &[30, 39])?;
            let start = number(data, 50)?.rem_euclid(360.0);
            let end = number(data, 51)?.rem_euclid(360.0);
            Ok(ResolvedGeometry::Arc {
                arc: crate::sketch::arc::CircularArc::new(
                    point(data, 10, units)?,
                    number(data, 40)? * units,
                    start,
                    (end - start).rem_euclid(360.0),
                )?,
            })
        }
        "CIRCLE" => {
            planar(data, &[30, 39])?;
            Ok(ResolvedGeometry::Circle {
                center: point(data, 10, units)?,
                radius: positive(number(data, 40)? * units)?,
            })
        }
        "LWPOLYLINE" => {
            planar(data, &[38, 39, 43])?;
            if integer(data, 70, 0)? & 1 == 0 || integer(data, 90, -1)? != 4 {
                return Err(
                    "only closed four-vertex rectangular DXF polylines are supported".into(),
                );
            }
            if data
                .iter()
                .filter(|pair| matches!(pair.0, 40..=42))
                .any(|pair| !finite(pair.1).is_ok_and(|value| value == 0.0))
            {
                return Err("widths and curved edges in DXF polylines are unsupported".into());
            }
            let points = vertices(data, units)?;
            if points.len() != 4 {
                return Err("DXF polyline vertex count does not match its data".into());
            }
            rectangle(&points)
        }
        _ => Err(format!("unsupported DXF primitive {kind}")),
    }
}

pub(super) fn vertices(data: &[Pair<'_>], factor: f64) -> Result<Vec<Point>, String> {
    let xs = data.iter().filter(|pair| pair.0 == 10);
    let ys = data.iter().filter(|pair| pair.0 == 20);
    if xs.clone().count() != ys.clone().count() || xs.clone().count() > 512 {
        return Err("invalid or oversized DXF vertex list".into());
    }
    xs.zip(ys)
        .map(|(x, y)| {
            Ok([
                coordinate(finite(x.1)? * factor)?,
                coordinate(finite(y.1)? * factor)?,
            ])
        })
        .collect()
}

pub(super) fn rectangle(points: &[Point]) -> Result<ResolvedGeometry, String> {
    let &[a, b, c, d] = points else {
        return Err("DXF rectangle needs four corners".into());
    };
    let axis = |[a, b]: [Point; 2]| match (close(a[0], b[0]), close(a[1], b[1])) {
        (false, true) => Some(0),
        (true, false) => Some(1),
        _ => None,
    };
    let [Some(ab), Some(bc), Some(cd), Some(da)] =
        [axis([a, b]), axis([b, c]), axis([c, d]), axis([d, a])]
    else {
        return Err("only axis-aligned DXF rectangular polylines are supported".into());
    };
    if ab == bc || ab != cd || bc != da {
        return Err("DXF polyline corners do not form a rectangle".into());
    }
    let origin = [a[0].min(c[0]), a[1].min(c[1])];
    Ok(ResolvedGeometry::Rectangle {
        origin,
        width: positive((a[0] - c[0]).abs())?,
        height: positive((a[1] - c[1]).abs())?,
    })
}

impl Drawing {
    pub(super) fn measurement(&mut self, data: &[Pair<'_>]) -> Result<(), String> {
        if self.sketch.details.measurements.len() == 128 {
            return Err("DXF exceeds 128 dimensions".into());
        }
        planar(data, &[30, 31, 33, 34])?;
        let flags = integer(data, 70, 0)?;
        if flags & 128 != 0 {
            self.diagnostics
                .loss("Custom DXF dimension text placement is omitted");
        }
        let kind = match flags & 15 {
            0 => {
                let angle = optional(data, 50, 0.0)?.rem_euclid(180.0);
                if close(angle, 0.0) {
                    MeasurementKind::Horizontal
                } else if close(angle, 90.0) {
                    MeasurementKind::Vertical
                } else {
                    return Err(
                        "rotated DXF linear dimensions require a horizontal or vertical axis"
                            .into(),
                    );
                }
            }
            1 => MeasurementKind::Aligned,
            _ => {
                return Err(
                    "DXF dimension type is unsupported; use linear or aligned dimensions".into(),
                );
            }
        };
        if get(data, 1).is_some_and(|text| !matches!(text, "" | "<>"))
            || get(data, 53).is_some()
            || get(data, 52).is_some()
        {
            self.diagnostics.loss(
                "Custom DXF dimension text, rotations and extension-line overrides are omitted",
            );
        }
        let style = get(data, 3).unwrap_or("Standard").to_lowercase();
        if !matches!(style.as_str(), "standard" | "iso-25") && !style.starts_with("liris-")
            || data
                .iter()
                .any(|pair| pair.0 == 1000 && pair.1.trim() == "DSTYLE")
        {
            self.diagnostics
                .loss("DXF dimension styling is normalized to the native drafting style");
        }
        let source_precision = self.styles.get(&style).copied().unwrap_or(2);
        let precision = source_precision.clamp(0, 6) as u8;
        if i32::from(precision) != source_precision {
            self.diagnostics
                .loss("DXF dimension precision was clamped to six decimal places");
        }
        let a = point(data, 13, self.factor)?;
        let b = point(data, 14, self.factor)?;
        let at = point(data, 10, self.factor)?;
        let offset = match kind {
            MeasurementKind::Horizontal => self.measurement_offset(a[1], b[1], at[1]),
            MeasurementKind::Vertical => self.measurement_offset(a[0], b[0], at[0]),
            MeasurementKind::Aligned => {
                let (a, b) = if a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])).is_gt() {
                    (b, a)
                } else {
                    (a, b)
                };
                let dx = b[0] - a[0];
                let dy = b[1] - a[1];
                let length = positive(dx.hypot(dy))?;
                ((at[1] - a[1]) * dx - (at[0] - a[0]) * dy) / length
            }
        };
        let references = data
            .iter()
            .filter(|pair| pair.0 == 1005)
            .filter_map(|pair| self.handles.get(&pair.1.trim().to_ascii_uppercase()))
            .collect::<Vec<_>>();
        let from = self.dimension_position(a, &references);
        let to = self.dimension_position(b, &references);
        if (get(data, 360).is_some() || !references.is_empty())
            && (matches!(from, Position::XY(_)) || matches!(to, Position::XY(_)))
        {
            self.diagnostics
                .loss("Unresolved DXF dimension associations become fixed measured points");
        }
        let layer = self.ensure_layer(get(data, 8).unwrap_or("0"))?;
        let id = format!(
            "dxf-dimension-{}",
            self.sketch.details.measurements.len() + 1
        );
        self.sketch.details.measurements.push(Record {
            id,
            spec: Measurement {
                layer,
                kind,
                from,
                to,
                offset,
                precision,
            },
        });
        Ok(())
    }

    fn dimension_position(&self, point: Point, references: &[&String]) -> Position {
        use Feature::*;
        let features = [
            Start,
            End,
            Midpoint,
            BottomLeft,
            BottomRight,
            TopLeft,
            TopRight,
            Center,
            North,
            South,
            East,
            West,
        ];
        let candidates = references
            .iter()
            .filter_map(|&id| {
                let geometry = self.primitives.get(id)?;
                let feature = features.iter().find(|&&feature| {
                    geometry
                        .point(feature)
                        .is_some_and(|candidate| same_point(point, candidate))
                })?;
                Some((id, feature))
            })
            .collect::<Vec<_>>();
        let Some(&(entity, feature)) = candidates.first() else {
            return literal(point);
        };
        if candidates.iter().any(|(id, _)| *id != entity) {
            return literal(point);
        }
        Position::Snap(SnapRef {
            entity: entity.clone(),
            feature: *feature,
            offset: [Measure::Literal(0.0), Measure::Literal(0.0)],
        })
    }

    fn measurement_offset(&mut self, a: f64, b: f64, line: f64) -> f64 {
        let min = a.min(b);
        let max = a.max(b);
        if line >= max {
            return line - max;
        }
        if line < min {
            return line - min;
        }
        self.diagnostics
            .loss("A dimension line between staggered endpoints was moved to the outside");
        if line - min < max - line {
            -MIN_LENGTH_MM
        } else {
            0.0
        }
    }
}
