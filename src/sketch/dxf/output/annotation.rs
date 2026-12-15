use super::*;
use crate::sketch::{
    detail::{Hatch, Measurement, Record},
    dxf::input::hatch::{Loop, contains_circle, distance},
};

impl Plan<'_> {
    fn hatch_loop(&self, outline: &OutlineRef) -> Result<(Loop, &str), String> {
        match outline {
            OutlineRef::Entity(id) => {
                let shape = Loop::from_geometry(self.context.entity(id)?)
                    .ok_or("DXF hatch outline requires a rectangle or circle")?;
                Ok((shape, &self.handles[id.as_str()]))
            }
            OutlineRef::Member(reference) => {
                let instance = self
                    .sketch
                    .details
                    .instances
                    .iter()
                    .find(|item| item.id == reference.instance)
                    .expect("validated block instance");
                let block = self
                    .sketch
                    .details
                    .blocks
                    .iter()
                    .find(|item| item.id == instance.spec.block)
                    .expect("validated block definition");
                let index = block
                    .spec
                    .members
                    .iter()
                    .position(|member| *member == reference.member)
                    .expect("validated block member");
                let graphic = &self.mark(MarkKind::Instance, &reference.instance).shapes[index];
                let shape = match graphic {
                    Graphic::Circle { center, radius } => Loop::Circle {
                        center: *center,
                        radius: *radius,
                    },
                    Graphic::Path {
                        points,
                        closed: true,
                        ..
                    } => Loop::Quad(
                        points
                            .as_slice()
                            .try_into()
                            .map_err(|_| "DXF hatch rectangle requires four corners")?,
                    ),
                    _ => return Err("DXF hatch outline requires a rectangle or circle".into()),
                };
                Ok((shape, &self.instances[reference.instance.as_str()]))
            }
        }
    }

    pub(super) fn validate_hatches(&self) -> Result<(), String> {
        for hatch in &self.sketch.details.hatches {
            let (boundary, _) = self.hatch_loop(&hatch.spec.boundary)?;
            let mut previous: Vec<(Point, f64)> = Vec::new();
            for outline in &hatch.spec.cutouts {
                let (Loop::Circle { center, radius }, _) = self.hatch_loop(outline)? else {
                    return Err("DXF hatch cutout must be a circle".into());
                };
                if !contains_circle(boundary, center, radius)
                    || previous
                        .iter()
                        .any(|&(other, r)| distance(other, center) < r + radius - 1e-8)
                {
                    return Err(format!(
                        "hatch {:?} cannot export to DXF: circular cutouts must be disjoint and inside the boundary",
                        hatch.id
                    ));
                }
                previous.push((center, radius));
            }
        }
        Ok(())
    }

    pub(super) fn hatch(
        &self,
        w: &mut Writer,
        owner: &str,
        layer: &str,
        spec: &Hatch,
    ) -> Result<(), String> {
        let handle = w.handle();
        w.entity("HATCH", &handle, owner, layer, "AcDbHatch");
        w.position(10, [0.0, 0.0]);
        w.group(210, 0);
        w.group(220, 0);
        w.group(230, 1);
        w.group(2, "LIRIS_SECTION");
        w.group(70, 0);
        w.group(71, 1);
        w.group(91, 1 + spec.cutouts.len());
        for (index, reference) in std::iter::once(&spec.boundary)
            .chain(&spec.cutouts)
            .enumerate()
        {
            let (contour, source) = self.hatch_loop(reference)?;
            w.group(92, if index == 0 { 3 } else { 2 });
            w.group(72, u8::from(matches!(contour, Loop::Circle { .. })));
            w.group(73, 1);
            match contour {
                Loop::Quad(points) => {
                    w.group(93, 4);
                    for point in points {
                        w.xy(10, point);
                    }
                }
                Loop::Circle {
                    center: [x, y],
                    radius,
                } => {
                    w.group(93, 2);
                    for point in [[x - radius, y], [x + radius, y]] {
                        w.xy(10, point);
                        w.group(42, 1);
                    }
                }
            }
            w.group(97, 1);
            w.group(330, source);
        }
        w.group(75, 0);
        // A custom one-family pattern defined entirely by this entity's line data.
        w.group(76, 2);
        w.group(52, 0);
        w.group(41, 1);
        w.group(77, 0);
        w.group(78, 1);
        let angle = spec.angle.rem_euclid(180.0);
        let (sin, cos) = angle.to_radians().sin_cos();
        w.group(53, angle);
        w.group(43, 0);
        w.group(44, 0);
        w.group(45, -sin * spec.spacing / w.units);
        w.group(46, cos * spec.spacing / w.units);
        w.group(79, 0);
        w.group(98, 0);
        Ok(())
    }

    pub(super) fn dimension(
        &self,
        w: &mut Writer,
        owner: &str,
        layer: &str,
        index: usize,
        record: &Record<Measurement>,
    ) -> Result<(), String> {
        let spec = &record.spec;
        let shapes = &self.mark(MarkKind::Measurement, &record.id).shapes;
        let Graphic::Line { from, to } = shapes[0] else {
            unreachable!()
        };
        let Graphic::Text { at, .. } = &shapes[5] else {
            unreachable!()
        };
        let handle = w.handle();
        let [a, b] = [
            self.context.position(&spec.from)?,
            self.context.position(&spec.to)?,
        ];
        w.entity("DIMENSION", &handle, owner, layer, "AcDbDimension");
        w.group(2, format!("*D{}", index + 1));
        w.position(10, [(from[0] + to[0]) * 0.5, (from[1] + to[1]) * 0.5]);
        w.position(11, *at);
        w.group(
            70,
            32 + u8::from(matches!(spec.kind, MeasurementKind::Aligned)),
        );
        w.group(42, distance(from, to) / w.units);
        w.group(3, format!("Liris-{}", spec.precision));
        w.group(100, "AcDbAlignedDimension");
        w.position(13, a);
        w.position(14, b);
        if !matches!(spec.kind, MeasurementKind::Aligned) {
            w.group(
                50,
                if matches!(spec.kind, MeasurementKind::Horizontal) {
                    0
                } else {
                    90
                },
            );
            w.group(100, "AcDbRotatedDimension");
        }
        Ok(())
    }

    pub(super) fn dimension_block(&self, w: &mut Writer, owner: &str, shapes: &[Graphic]) {
        for shape in shapes {
            let handle = w.handle();
            match shape {
                Graphic::Line { from, to } => {
                    w.entity("LINE", &handle, owner, "0", "AcDbLine");
                    w.position(10, *from);
                    w.position(11, *to);
                }
                Graphic::Path {
                    points,
                    filled: true,
                    ..
                } if points.len() == 3 => {
                    w.entity("SOLID", &handle, owner, "0", "AcDbTrace");
                    for (index, p) in points.iter().chain(points.last()).enumerate() {
                        w.position(10 + index as u16, *p);
                    }
                }
                Graphic::Text {
                    at,
                    text,
                    height,
                    rotation,
                } => {
                    w.entity("TEXT", &handle, owner, "0", "AcDbText");
                    w.position(10, *at);
                    w.group(40, height / w.units);
                    w.group(1, text);
                    w.group(50, rotation);
                    w.group(72, 1);
                    w.position(11, *at);
                    w.group(100, "AcDbText");
                    w.group(73, 0);
                }
                _ => unreachable!("native measurement geometry"),
            }
        }
    }
}
