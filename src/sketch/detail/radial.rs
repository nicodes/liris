use super::{
    Graphic, Mark, MarkKind, Point, Record, SketchUnit, coordinate, positive,
    scene::{along, measurement_label},
};

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RadialMeasurement {
    pub(super) layer: String,
    pub(super) circle: String,
    pub(super) kind: RadialKind,
    pub(super) angle: f64,
    pub(super) leader: f64,
    #[serde(default = "super::two")]
    pub(super) precision: u8,
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum RadialKind {
    Radius,
    Diameter,
}

impl RadialMeasurement {
    pub(super) fn convert_to_mm(&mut self, unit: SketchUnit) -> Result<(), String> {
        self.leader = positive(self.leader * unit.mm())?;
        self.check()?;
        self.angle = self.angle.rem_euclid(360.0);
        Ok(())
    }

    fn check(&self) -> Result<(), String> {
        positive(self.leader)?;
        if !(-36000.0..=36000.0).contains(&self.angle) {
            return Err(
                "radial leader angle must be finite and between −36,000° and 36,000°".into(),
            );
        }
        if self.precision > 6 {
            return Err("radial measurement precision must be from 0 to 6 decimal places".into());
        }
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct RadialMark {
    pub(super) id: String,
    pub(super) value_mm: f64,
    layer: String,
    center: Point,
    direction: Point,
    radius: f64,
    leader: f64,
    label: String,
    shelf: f64,
    kind: RadialKind,
}

impl RadialMark {
    pub(super) fn new(
        item: &Record<RadialMeasurement>,
        center: Point,
        radius: f64,
        unit: SketchUnit,
    ) -> Result<Self, String> {
        let spec = &item.spec;
        spec.check()?;
        let angle = spec.angle.to_radians();
        let (sin, cos) = angle.sin_cos();
        let value_mm = match spec.kind {
            RadialKind::Radius => radius,
            RadialKind::Diameter => 2.0 * radius,
        };
        // Keep the shelf and text origin invariant when changing display units,
        // including on locked annotation layers.
        let longest = [
            SketchUnit::Millimetres,
            SketchUnit::Centimetres,
            SketchUnit::Inches,
        ]
        .into_iter()
        .map(|unit| measurement_label(value_mm, spec.precision, unit).len())
        .max()
        .expect("at least one sketch unit");
        let prefix = match spec.kind {
            RadialKind::Radius => "R",
            RadialKind::Diameter => "DIA",
        };
        let mark = Self {
            id: item.id.clone(),
            value_mm,
            layer: spec.layer.clone(),
            center,
            direction: [cos, sin],
            radius,
            leader: spec.leader,
            label: format!(
                "{prefix} {}",
                measurement_label(value_mm, spec.precision, unit)
            ),
            shelf: (longest + prefix.len() + 1) as f64 * 1.65 + 2.0,
            kind: spec.kind,
        };
        for shape in mark.render(1.0).shapes {
            for point in shape.points() {
                for axis in point {
                    coordinate(axis)?;
                }
            }
        }
        Ok(mark)
    }

    pub(super) fn render(&self, style: f64) -> Mark {
        let [dx, dy] = self.direction;
        let normal = [-dy, dx];
        let rim = along(self.center, self.direction, self.radius);
        let elbow = along(rim, self.direction, self.leader);
        let shelf = self.shelf * style * if dx < -1e-9 { -1.0 } else { 1.0 };
        let shelf_end = [elbow[0] + shelf, elbow[1]];
        let tip_to_shoulder = (style * 2.5).min(self.radius * 0.45);
        let arrow = |tip: Point, offset| {
            let shoulder = along(tip, self.direction, offset);
            let width = offset.abs() * 0.27;
            Graphic::Path {
                points: vec![
                    tip,
                    along(shoulder, normal, width),
                    along(shoulder, normal, -width),
                ],
                closed: true,
                filled: true,
            }
        };
        let mut shapes = Vec::with_capacity(6);
        match self.kind {
            RadialKind::Radius => {
                shapes.push(Graphic::Line {
                    from: rim,
                    to: elbow,
                });
                shapes.push(arrow(rim, tip_to_shoulder.min(self.leader * 0.65)));
            }
            RadialKind::Diameter => {
                let opposite = along(self.center, self.direction, -self.radius);
                shapes.push(Graphic::Line {
                    from: opposite,
                    to: elbow,
                });
                shapes.push(arrow(opposite, tip_to_shoulder));
                shapes.push(arrow(rim, -tip_to_shoulder));
            }
        }
        shapes.push(Graphic::Line {
            from: elbow,
            to: shelf_end,
        });
        shapes.push(Graphic::Text {
            at: [elbow[0] + shelf * 0.5, elbow[1] + 1.2 * style],
            text: self.label.clone(),
            height: 2.8 * style,
            rotation: 0.0,
        });
        Mark {
            id: self.id.clone(),
            layer: self.layer.clone(),
            kind: MarkKind::Radial,
            shapes,
        }
    }
}
