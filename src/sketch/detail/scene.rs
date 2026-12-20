use std::collections::{HashMap, HashSet};

use super::{radial::RadialMark, *};
use crate::sketch::{
    arc::CircularArc,
    solve::{ResolvedEntity, ResolvedGeometry},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::sketch) enum MarkKind {
    Hatch,
    Instance,
    Array,
    Measurement,
    Radial,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(in crate::sketch) struct Mark {
    pub(in crate::sketch) id: String,
    pub(in crate::sketch) layer: String,
    pub(in crate::sketch) kind: MarkKind,
    pub(in crate::sketch) shapes: Vec<Graphic>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(in crate::sketch) enum Graphic {
    Line {
        from: Point,
        to: Point,
    },
    Path {
        points: Vec<Point>,
        closed: bool,
        filled: bool,
    },
    Circle {
        center: Point,
        radius: f64,
    },
    Arc {
        arc: CircularArc,
    },
    Text {
        at: Point,
        text: String,
        height: f64,
        rotation: f64,
    },
}

#[derive(Debug)]
pub(in crate::sketch) struct Scene {
    fixed: Vec<Mark>,
    measurements: Vec<DimensionMark>,
    radial: Vec<RadialMark>,
}

#[derive(Debug)]
struct DimensionMark {
    id: String,
    layer: String,
    source: [Point; 2],
    ends: [Point; 2],
    direction: Point,
    side: Point,
    label: String,
}

impl Scene {
    pub(in crate::sketch) fn resolve(
        sketch: &Sketch,
        geometry: &[ResolvedEntity],
    ) -> Result<Self, String> {
        let details = &sketch.details;
        validate_ids(&details.measurements, MAX_MEASUREMENTS)?;
        validate_ids(&details.radial_measurements, MAX_MEASUREMENTS)?;
        validate_ids(&details.blocks, MAX_BLOCKS)?;
        validate_ids(&details.instances, MAX_INSTANCES)?;
        validate_ids(&details.arrays, MAX_ARRAYS)?;
        validate_ids(&details.hatches, MAX_HATCHES)?;
        if let Some(sheet) = &details.sheet {
            sheet.validate()?;
        }
        let ctx = Context::new(sketch, geometry);
        let mut blocks = HashMap::new();
        for block in &details.blocks {
            checked_name(&block.spec.name)?;
            let base = ctx.position(&block.spec.base)?;
            if !(1..=MAX_BLOCK_MEMBERS).contains(&block.spec.members.len()) {
                return Err(format!(
                    "block {:?} requires 1 to {MAX_BLOCK_MEMBERS} unique primitive members",
                    block.id
                ));
            }
            let mut ids = HashSet::new();
            let mut members = Vec::new();
            for member in &block.spec.members {
                if !ids.insert(member) {
                    return Err(format!(
                        "duplicate member {member:?} in block {:?}",
                        block.id
                    ));
                }
                members.push((member.as_str(), ctx.entity(member)?));
            }
            blocks.insert(block.id.as_str(), (base, members));
        }
        let mut placed = HashMap::new();
        let mut fixed = Vec::new();
        let mut count = 0;
        for instance in &details.instances {
            let spec = &instance.spec;
            sketch.layer(&spec.layer)?;
            let (base, primitives) = blocks
                .get(spec.block.as_str())
                .ok_or_else(|| format!("unknown sketch block {:?}", spec.block))?;
            count += primitives.len();
            if count > MAX_BLOCK_GEOMETRY {
                return Err(format!(
                    "expanded block geometry exceeds {MAX_BLOCK_GEOMETRY} primitives"
                ));
            }
            let angle = spec.rotation;
            let scale = spec.scale;
            if !(-36_000.0..=36_000.0).contains(&angle) || !(0.001..=1000.0).contains(&scale) {
                return Err("block instance rotation or uniform scale is out of range".into());
            }
            let transform = Transform::new(*base, ctx.position(&spec.at)?, angle, scale);
            let members = primitives
                .iter()
                .map(|&(id, geometry)| {
                    let graphic = Graphic::primitive(geometry, transform)?;
                    Ok((id, graphic))
                })
                .collect::<Result<Vec<_>, String>>()?;
            fixed.push(Mark {
                id: instance.id.clone(),
                layer: spec.layer.clone(),
                kind: MarkKind::Instance,
                shapes: members.iter().map(|(_, shape)| shape.clone()).collect(),
            });
            placed.insert(instance.id.as_str(), members);
        }

        for array in &details.arrays {
            let spec = &array.spec;
            sketch.layer(&spec.layer)?;
            let (base, primitives) = blocks.get(spec.block.as_str()).ok_or_else(|| {
                format!(
                    "unknown sketch block {:?} for array {:?}",
                    spec.block, array.id
                )
            })?;
            let placements = spec.placements(&ctx)?;
            count += placements.len() * primitives.len();
            if count > MAX_BLOCK_GEOMETRY {
                return Err(format!(
                    "expanded block geometry exceeds {MAX_BLOCK_GEOMETRY} primitives"
                ));
            }
            let mut shapes = Vec::with_capacity(placements.len() * primitives.len());
            for (at, angle) in placements {
                let transform = Transform::new(*base, at, angle, 1.0);
                for &(_, geometry) in primitives {
                    shapes.push(Graphic::primitive(geometry, transform)?);
                }
            }
            fixed.push(Mark {
                id: array.id.clone(),
                layer: spec.layer.clone(),
                kind: MarkKind::Array,
                shapes,
            });
        }
        let outline = |reference: &OutlineRef| -> Result<Graphic, String> {
            match reference {
                OutlineRef::Entity(id) => {
                    Graphic::primitive(ctx.entity(id)?, Transform::identity())
                }
                OutlineRef::Member(reference) => placed
                    .get(reference.instance.as_str())
                    .and_then(|members| members.iter().find(|(name, _)| *name == reference.member))
                    .map(|(_, shape)| shape.clone())
                    .ok_or_else(|| {
                        format!(
                            "unknown block member {:?} in instance {:?}",
                            reference.member, reference.instance
                        )
                    }),
            }
        };
        let mut hatch_work = 0;
        for hatch in &details.hatches {
            let spec = &hatch.spec;
            sketch.layer(&spec.layer)?;
            if spec.cutouts.len() > MAX_CUTOUTS {
                return Err(format!(
                    "hatch {:?} exceeds {MAX_CUTOUTS} cutouts",
                    hatch.id
                ));
            }
            let boundary = outline(&spec.boundary)?;
            let cutouts = spec
                .cutouts
                .iter()
                .map(outline)
                .collect::<Result<Vec<_>, _>>()?;
            let shapes = hatch::lines(
                &boundary,
                &cutouts,
                spec.angle,
                spec.spacing,
                &mut hatch_work,
            )?;
            fixed.push(Mark {
                id: hatch.id.clone(),
                layer: spec.layer.clone(),
                kind: MarkKind::Hatch,
                shapes,
            });
        }
        let measurements = details
            .measurements
            .iter()
            .map(|item| {
                let spec = &item.spec;
                sketch.layer(&spec.layer)?;
                let from = ctx.position(&spec.from)?;
                let to = ctx.position(&spec.to)?;
                DimensionMark::new(item, from, to, sketch.unit)
                    .map_err(|error| format!("measurement {:?}: {error}", item.id))
            })
            .collect::<Result<_, _>>()?;
        let radial = details.radial_measurements.iter().map(|item| {
            let spec = &item.spec;
            sketch.layer(&spec.layer)?;
            let circle_required = || format!(
                "Radial measurement {:?} requires circle {:?}; remove or retarget the measurement first",
                item.id, spec.circle
            );
            let ResolvedGeometry::Circle { center, radius } =
                ctx.entity(&spec.circle).map_err(|_| circle_required())?
            else {
                return Err(circle_required());
            };
            RadialMark::new(item, center, radius, sketch.unit)
                .map_err(|error| format!("radial measurement {:?}: {error}", item.id))
        }).collect::<Result<_, _>>()?;
        Ok(Self {
            fixed,
            measurements,
            radial,
        })
    }

    pub(in crate::sketch) fn marks(&self, style: f64) -> Vec<Mark> {
        self.fixed
            .iter()
            .cloned()
            .chain(self.measurements.iter().map(|mark| mark.render(style)))
            .chain(self.radial.iter().map(|mark| mark.render(style)))
            .collect()
    }
    pub(in crate::sketch) fn radial_values(&self) -> impl Iterator<Item = (&str, f64)> {
        self.radial
            .iter()
            .map(|mark| (mark.id.as_str(), mark.value_mm))
    }
}

pub(in crate::sketch) struct Context<'a> {
    entities: HashMap<&'a str, ResolvedGeometry>,
    dimensions: HashMap<&'a str, f64>,
}

impl<'a> Context<'a> {
    pub(in crate::sketch) fn new(sketch: &'a Sketch, geometry: &'a [ResolvedEntity]) -> Self {
        Self {
            entities: geometry
                .iter()
                .map(|entity| (entity.id.as_str(), entity.geometry))
                .collect(),
            dimensions: sketch
                .dimensions
                .iter()
                .map(|dimension| (dimension.id.as_str(), dimension.value_mm))
                .collect(),
        }
    }

    pub(in crate::sketch) fn entity(&self, id: &str) -> Result<ResolvedGeometry, String> {
        self.entities
            .get(id)
            .copied()
            .ok_or_else(|| format!("unknown sketch primitive {id:?}"))
    }

    fn measure(&self, measure: &Measure) -> Result<f64, String> {
        coordinate(match measure {
            Measure::Literal(value) => *value,
            Measure::Driven(driven) => {
                self.dimensions
                    .get(driven.dimension.as_str())
                    .ok_or_else(|| format!("unknown sketch dimension {:?}", driven.dimension))?
                    * driven.scale
            }
        })
    }

    pub(in crate::sketch) fn position(&self, value: &Position) -> Result<Point, String> {
        match value {
            Position::XY([x, y]) => Ok([self.measure(x)?, self.measure(y)?]),
            Position::Snap(reference) => {
                let [x, y] = self
                    .entity(&reference.entity)?
                    .point(reference.feature)
                    .ok_or_else(|| {
                        format!(
                            "snap {:?} is unavailable on {:?}",
                            reference.feature, reference.entity
                        )
                    })?;
                let [dx, dy] = &reference.offset;
                Ok([
                    coordinate(x + self.measure(dx)?)?,
                    coordinate(y + self.measure(dy)?)?,
                ])
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Transform {
    base: Point,
    at: Point,
    cos: f64,
    sin: f64,
    scale: f64,
}

impl Transform {
    fn new(base: Point, at: Point, degrees: f64, scale: f64) -> Self {
        let (sin, cos) = degrees.to_radians().sin_cos();
        Self {
            base,
            at,
            cos,
            sin,
            scale,
        }
    }

    pub(super) fn identity() -> Self {
        Self {
            base: [0.0; 2],
            at: [0.0; 2],
            cos: 1.0,
            sin: 0.0,
            scale: 1.0,
        }
    }

    fn point(self, [x, y]: Point) -> Result<Point, String> {
        let x = (x - self.base[0]) * self.scale;
        let y = (y - self.base[1]) * self.scale;
        Ok([
            coordinate(self.at[0] + x * self.cos - y * self.sin)?,
            coordinate(self.at[1] + x * self.sin + y * self.cos)?,
        ])
    }
}

impl Graphic {
    pub(super) fn primitive(
        geometry: ResolvedGeometry,
        transform: Transform,
    ) -> Result<Self, String> {
        Ok(match geometry {
            ResolvedGeometry::Line { from, to } => Self::Line {
                from: transform.point(from)?,
                to: transform.point(to)?,
            },
            ResolvedGeometry::Rectangle {
                origin: [x, y],
                width,
                height,
            } => Self::Path {
                points: [
                    [x, y],
                    [x + width, y],
                    [x + width, y + height],
                    [x, y + height],
                ]
                .map(|point| transform.point(point))
                .into_iter()
                .collect::<Result<_, _>>()?,
                closed: true,
                filled: false,
            },
            ResolvedGeometry::Arc { arc } => Self::Arc {
                arc: CircularArc::new(
                    transform.point(arc.center)?,
                    arc.radius * transform.scale,
                    arc.start_angle + transform.sin.atan2(transform.cos).to_degrees(),
                    arc.sweep_angle,
                )?,
            },
            ResolvedGeometry::Circle { center, radius } => {
                let center = transform.point(center)?;
                let radius = positive(radius * transform.scale)?;
                for value in center {
                    coordinate(value - radius)?;
                    coordinate(value + radius)?;
                }
                Self::Circle { center, radius }
            }
        })
    }

    pub(in crate::sketch) fn points(&self) -> Vec<Point> {
        match self {
            Self::Line { from, to } => vec![*from, *to],
            Self::Path { points, .. } => points.clone(),
            Self::Arc { arc } => arc.bounds().to_vec(),
            Self::Circle {
                center: [x, y],
                radius,
            } => vec![[x - radius, y - radius], [x + radius, y + radius]],
            Self::Text {
                at,
                text,
                height,
                rotation,
            } => {
                let half = text.len() as f64 * height * 0.4;
                let (s, c) = rotation.to_radians().sin_cos();
                [
                    [-half, -height * 0.3],
                    [half, -height * 0.3],
                    [half, *height],
                    [-half, *height],
                ]
                .map(|[x, y]| [at[0] + x * c - y * s, at[1] + x * s + y * c])
                .to_vec()
            }
        }
    }
}

impl DimensionMark {
    fn new(
        item: &Record<Measurement>,
        mut a: Point,
        mut b: Point,
        unit: SketchUnit,
    ) -> Result<Self, String> {
        let spec = &item.spec;
        coordinate(spec.offset)?;
        if spec.precision > 6 {
            return Err("measurement precision must be from 0 to 6 decimal places".into());
        }
        let (direction, normal, ends, length) = match spec.kind {
            MeasurementKind::Horizontal => {
                if a[0] > b[0] {
                    std::mem::swap(&mut a, &mut b);
                }
                let y = outside(a[1], b[1], spec.offset);
                ([1.0, 0.0], [0.0, 1.0], [[a[0], y], [b[0], y]], b[0] - a[0])
            }
            MeasurementKind::Vertical => {
                if a[1] > b[1] {
                    std::mem::swap(&mut a, &mut b);
                }
                let x = outside(a[0], b[0], spec.offset);
                ([0.0, 1.0], [1.0, 0.0], [[x, a[1]], [x, b[1]]], b[1] - a[1])
            }
            MeasurementKind::Aligned => {
                if a[0] > b[0] || (a[0] == b[0] && a[1] > b[1]) {
                    std::mem::swap(&mut a, &mut b);
                }
                let delta = sub(b, a);
                let length = delta[0].hypot(delta[1]);
                if length < MIN_LENGTH_MM {
                    return Err("measured points coincide".into());
                }
                let direction = [delta[0] / length, delta[1] / length];
                let normal = [-direction[1], direction[0]];
                (
                    direction,
                    normal,
                    [along(a, normal, spec.offset), along(b, normal, spec.offset)],
                    length,
                )
            }
        };
        if length < MIN_LENGTH_MM {
            return Err("measured points coincide along the dimension axis".into());
        }
        for value in ends.iter().flatten() {
            coordinate(*value)?;
        }
        let side = if spec.offset < 0.0 {
            [-normal[0], -normal[1]]
        } else {
            normal
        };
        Ok(Self {
            id: item.id.clone(),
            layer: spec.layer.clone(),
            source: [a, b],
            ends,
            direction,
            side,
            label: measurement_label(length, spec.precision, unit),
        })
    }

    fn render(&self, style: f64) -> Mark {
        let [a, b] = self.ends;
        let direction = self.direction;
        let side = self.side;
        let length = (2.5 * style).min((b[0] - a[0]).hypot(b[1] - a[1]) / 4.0);
        let normal = [-direction[1], direction[0]];
        let arrow = |tip, sign| {
            let shoulder = along(tip, direction, sign * length);
            Graphic::Path {
                points: vec![
                    tip,
                    along(shoulder, normal, length * 0.25),
                    along(shoulder, normal, -length * 0.25),
                ],
                closed: true,
                filled: true,
            }
        };
        let mut shapes = vec![
            Graphic::Line { from: a, to: b },
            arrow(a, 1.0),
            arrow(b, -1.0),
        ];
        for (&target, &source) in self.ends.iter().zip(&self.source) {
            let gap = ((target[0] - source[0]).hypot(target[1] - source[1]) * 0.5).min(style * 0.6);
            shapes.push(Graphic::Line {
                from: along(source, side, gap),
                to: along(target, side, 1.4 * style),
            });
        }
        let middle = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
        shapes.push(Graphic::Text {
            at: along(middle, side, 1.4 * style),
            text: self.label.clone(),
            height: 2.8 * style,
            rotation: direction[1].atan2(direction[0]).to_degrees(),
        });
        Mark {
            id: self.id.clone(),
            layer: self.layer.clone(),
            kind: MarkKind::Measurement,
            shapes,
        }
    }
}

pub(super) fn measurement_label(length: f64, precision: u8, unit: SketchUnit) -> String {
    let units = match unit {
        SketchUnit::Millimetres => "mm",
        SketchUnit::Centimetres => "cm",
        SketchUnit::Inches => "in",
    };
    let value = format!("{:.*}", usize::from(precision), length / unit.mm());
    let label = if precision == 0 {
        value.as_str()
    } else {
        value.trim_end_matches('0').trim_end_matches('.')
    };
    format!("{label} {units}")
}

fn outside(a: f64, b: f64, offset: f64) -> f64 {
    if offset < 0.0 {
        a.min(b) + offset
    } else {
        a.max(b) + offset
    }
}

pub(super) fn along(a: Point, direction: Point, distance: f64) -> Point {
    [
        a[0] + direction[0] * distance,
        a[1] + direction[1] * distance,
    ]
}

pub(super) fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
pub(super) fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
