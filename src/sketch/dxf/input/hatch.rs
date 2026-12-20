use super::*;
use crate::sketch::detail::BlockMember;

#[derive(Clone, Copy)]
pub(in crate::sketch::dxf) enum Loop {
    Circle { center: Point, radius: f64 },
    Quad([Point; 4]),
}

impl Loop {
    fn same(self, other: Self) -> bool {
        match (self, other) {
            (
                Self::Circle {
                    center: a,
                    radius: r,
                },
                Self::Circle {
                    center: b,
                    radius: s,
                },
            ) => same_point(a, b) && close(r, s),
            (Self::Quad(a), Self::Quad(b)) => (0..4).any(|start| {
                (0..4).all(|n| same_point(a[n], b[(start + n) % 4]))
                    || (0..4).all(|n| same_point(a[n], b[(start + 4 - n) % 4]))
            }),
            _ => false,
        }
    }

    fn native(self) -> Result<ResolvedGeometry, String> {
        match self {
            Self::Circle { center, radius } => Ok(ResolvedGeometry::Circle { center, radius }),
            Self::Quad(points) => primitives::rectangle(&points),
        }
    }

    pub(in crate::sketch::dxf) fn from_geometry(geometry: ResolvedGeometry) -> Option<Self> {
        match geometry {
            ResolvedGeometry::Line { .. } | ResolvedGeometry::Arc { .. } => None,
            ResolvedGeometry::Circle { center, radius } => Some(Self::Circle { center, radius }),
            ResolvedGeometry::Rectangle {
                origin: [x, y],
                width,
                height,
            } => Some(Self::Quad([
                [x, y],
                [x + width, y],
                [x + width, y + height],
                [x, y + height],
            ])),
        }
    }

    fn placed(self, base: Point, at: Point, scale: f64, angle: f64) -> Self {
        let (sin, cos) = angle.to_radians().sin_cos();
        let transform = |[x, y]: Point| {
            let x = (x - base[0]) * scale;
            let y = (y - base[1]) * scale;
            [at[0] + cos * x - sin * y, at[1] + sin * x + cos * y]
        };
        match self {
            Self::Circle { center, radius } => Self::Circle {
                center: transform(center),
                radius: radius * scale,
            },
            Self::Quad(points) => Self::Quad(points.map(transform)),
        }
    }
}

fn xy(position: &Position) -> Point {
    if let Position::XY([Measure::Literal(x), Measure::Literal(y)]) = position {
        [*x, *y]
    } else {
        unreachable!("DXF INSERT and BLOCK positions import as fixed coordinates")
    }
}

impl Drawing {
    pub(super) fn hatch(&mut self, data: &[Pair<'_>]) -> Result<(), String> {
        if self.sketch.details.hatches.len() == 32 {
            return Err("DXF exceeds 32 hatches".into());
        }
        let split = data
            .iter()
            .position(|pair| pair.0 == 91)
            .ok_or("DXF HATCH is missing its boundary loop count")?;
        let (header, loops) = data.split_at(split);
        planar(header, &[30])?;
        if integer(header, 70, 0)? != 0 {
            return Err(
                "solid and gradient DXF hatches are outside the patterned hatch types".into(),
            );
        }
        let count = integer(loops, 91, 0)?;
        if !(1..=65).contains(&count) {
            return Err("DXF HATCH requires 1 to 65 loops".into());
        }
        let style = loops
            .iter()
            .position(|pair| pair.0 == 75)
            .ok_or("DXF HATCH missing its style")?;
        let paths = &loops[1..style];
        let pattern = &loops[style..];
        if integer(pattern, 75, -1)? != 0 {
            return Err("DXF HATCH requires the normal island style".into());
        }
        if integer(pattern, 78, 0)? != 1
            || integer(pattern, 77, 0)? != 0
            || integer(pattern, 79, -1)? != 0
            || get(pattern, 450).is_some()
        {
            return Err("DXF HATCH requires one family of solid parallel pattern lines".into());
        }
        let angle = number(pattern, 53)?.rem_euclid(180.0);
        let (sin, cos) = angle.to_radians().sin_cos();
        let intercept = |x, y| cos * y - sin * x;
        let spacing =
            positive(intercept(number(pattern, 45)?, number(pattern, 46)?).abs() * self.factor)?;
        let phase = intercept(number(pattern, 43)?, number(pattern, 44)?) * self.factor / spacing;
        if !close(phase, phase.round()) {
            self.diagnostics
                .loss("A shifted hatch pattern origin was reset to the model origin");
        }
        let mut boundaries = Vec::new();
        let mut current = paths;
        while !current.is_empty() {
            if current[0].0 != 92 || boundaries.len() >= count as usize {
                return Err("malformed DXF HATCH loop list".into());
            }
            let next = current[1..]
                .iter()
                .position(|pair| pair.0 == 92)
                .map(|index| index + 1)
                .unwrap_or(current.len());
            let path = &current[..next];
            current = &current[next..];
            let flags = integer(path, 92, 0)?;
            let refs_at = path
                .iter()
                .position(|pair| pair.0 == 97)
                .ok_or("DXF HATCH loop misses association count")?;
            let (body, refs) = path.split_at(refs_at);
            let handle_count = integer(refs, 97, 0)?;
            if !(0..=64).contains(&handle_count) {
                return Err("DXF HATCH association count exceeds 64".into());
            }
            let source = refs[1..]
                .iter()
                .filter(|pair| pair.0 == 330)
                .map(|pair| pair.1.trim())
                .collect::<Vec<_>>();
            if source.len() != handle_count as usize {
                return Err("DXF HATCH association count does not match handles".into());
            }
            let contour = if flags & 2 != 0 {
                poly_loop(body, self.factor)?
            } else {
                edges_loop(body, self.factor)?
            };
            boundaries.push((flags, contour, source));
        }
        if boundaries.len() != count as usize {
            return Err("DXF HATCH loop count does not match data".into());
        }
        let outer = boundaries
            .iter()
            .position(|(flags, _, _)| flags & 1 != 0)
            .or_else(|| boundaries.iter().position(|(flags, _, _)| flags & 16 != 0))
            .unwrap_or(0);
        if boundaries
            .iter()
            .enumerate()
            .any(|(index, (flags, _, _))| index != outer && flags & 1 != 0)
        {
            return Err("DXF HATCH with disconnected outer loops is unsupported".into());
        }
        let (_, boundary_contour, sources) = boundaries.remove(outer);
        let mut holes = Vec::new();
        for (_, contour, _) in &boundaries {
            let Loop::Circle { center, radius } = contour else {
                return Err("DXF HATCH cutouts must be circular".into());
            };
            if !contains_circle(boundary_contour, *center, *radius)
                || holes.iter().any(|&(other, other_radius): &(Point, f64)| {
                    distance(other, *center) < other_radius + radius - 1e-8
                })
            {
                return Err(
                    "DXF HATCH cutouts must be disjoint and inside the section boundary".into(),
                );
            }
            holes.push((*center, *radius));
        }
        let boundary = self.outline(boundary_contour, &sources)?;
        let mut cutouts = Vec::new();
        for (_, contour, sources) in boundaries {
            cutouts.push(self.outline(contour, &sources)?);
        }
        let id = format!("dxf-hatch-{}", self.sketch.details.hatches.len() + 1);
        let layer = self.ensure_layer(get(data, 8).unwrap_or("0"))?;
        self.sketch.details.hatches.push(Record {
            id,
            spec: Hatch {
                layer,
                boundary,
                cutouts,
                spacing,
                angle,
            },
        });
        Ok(())
    }

    fn outline(&mut self, contour: Loop, handles: &[&str]) -> Result<OutlineRef, String> {
        for &handle in handles {
            let Some(id) = self.handles.get(&handle.to_ascii_uppercase()) else {
                continue;
            };
            if let Some(shape) = self
                .primitives
                .get(id)
                .and_then(|geometry| Loop::from_geometry(*geometry))
                && shape.same(contour)
            {
                return Ok(OutlineRef::Entity(id.clone()));
            }
            if let Some(instance) = self
                .sketch
                .details
                .instances
                .iter()
                .find(|item| item.id == *id)
            {
                let block = self
                    .sketch
                    .details
                    .blocks
                    .iter()
                    .find(|block| block.id == instance.spec.block)
                    .expect("supported inserts reference existing blocks");
                let matches = block
                    .spec
                    .members
                    .iter()
                    .filter(|member| {
                        Loop::from_geometry(self.primitives[*member]).is_some_and(|shape| {
                            shape
                                .placed(
                                    xy(&block.spec.base),
                                    xy(&instance.spec.at),
                                    instance.spec.scale,
                                    instance.spec.rotation,
                                )
                                .same(contour)
                        })
                    })
                    .collect::<Vec<_>>();
                if let [member] = matches.as_slice() {
                    return Ok(OutlineRef::Member(BlockMember {
                        instance: instance.id.clone(),
                        member: (**member).clone(),
                    }));
                }
            }
        }
        if !handles.is_empty() {
            self.diagnostics
                .loss("Unresolved DXF hatch associations use editable hidden outline geometry");
        }
        let template = self.templates()?;
        Ok(OutlineRef::Entity(self.add_geometry(
            contour.native()?,
            template,
            None,
        )?))
    }
}

pub(in crate::sketch::dxf) fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub(in crate::sketch::dxf) fn contains_circle(boundary: Loop, center: Point, radius: f64) -> bool {
    match boundary {
        Loop::Circle {
            center: outer,
            radius: r,
        } => distance(center, outer) + radius <= r + 1e-8,
        Loop::Quad(points) => {
            let signed_distance = |a: Point, b: Point, p: Point| {
                let [x, y] = [b[0] - a[0], b[1] - a[1]];
                (x * (p[1] - a[1]) - y * (p[0] - a[0])) / x.hypot(y)
            };
            let direction = signed_distance(points[0], points[1], points[2]).signum();
            (0..4).all(|i| {
                signed_distance(points[i], points[(i + 1) % 4], center) * direction >= radius - 1e-8
            })
        }
    }
}

fn poly_loop(data: &[Pair<'_>], units: f64) -> Result<Loop, String> {
    if integer(data, 73, 0)? != 1 {
        return Err("DXF HATCH polylines must be closed".into());
    }
    let count = integer(data, 93, 0)?;
    let verts = primitives::vertices(data, units)?;
    let bulges = data
        .iter()
        .filter(|pair| pair.0 == 42)
        .map(|pair| finite(pair.1))
        .collect::<Result<Vec<_>, _>>()?;
    if count == 2
        && let ([a, b], [p, q]) = (verts.as_slice(), bulges.as_slice())
        && close(p.abs(), 1.0)
        && close(*p, *q)
    {
        return circle_at_diameter(*a, *b);
    }
    let [a, b, c, d] = verts.as_slice() else {
        return Err("DXF HATCH loop requires a four-point rectangle or full circle".into());
    };
    if count != 4 || bulges.iter().any(|&value| value != 0.0) {
        return Err("curved DXF hatch polylines require two semicircular bulges".into());
    }
    quad([*a, *b, *c, *d])
}

fn edges_loop(data: &[Pair<'_>], units: f64) -> Result<Loop, String> {
    let count = integer(data, 93, 0)?;
    let mut edges = data.split(|pair| pair.0 == 72).skip(1);
    let types = data
        .iter()
        .filter(|pair| pair.0 == 72)
        .map(|pair| pair.1.trim())
        .collect::<Vec<_>>();
    if count == 1 && types == ["2"] {
        let edge = edges.next().unwrap();
        let sweep = (number(edge, 51)? - number(edge, 50)?).abs();
        if close(sweep, 360.0) {
            return Ok(Loop::Circle {
                center: point(edge, 10, units)?,
                radius: positive(number(edge, 40)? * units)?,
            });
        }
    }
    if count == 4 && types == ["1"; 4] {
        let mut lines = Vec::new();
        for edge in edges {
            lines.push([point(edge, 10, units)?, point(edge, 11, units)?]);
        }
        if (0..4).all(|i| same_point(lines[i][1], lines[(i + 1) % 4][0])) {
            return quad([lines[0][0], lines[1][0], lines[2][0], lines[3][0]]);
        }
    }
    Err("DXF HATCH edge loops support four rectangle lines or one full circle arc".into())
}

fn quad(points: [Point; 4]) -> Result<Loop, String> {
    let [a, b, c, d] = points;
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let ux = d[0] - a[0];
    let uy = d[1] - a[1];
    let edge = positive(dx.hypot(dy))?;
    let side = positive(ux.hypot(uy))?;
    if !same_point(c, [b[0] + ux, b[1] + uy]) || ((dx * ux + dy * uy) / (edge * side)).abs() > 1e-9
    {
        return Err("DXF HATCH polyline is not rectangular".into());
    }
    Ok(Loop::Quad(points))
}

fn circle_at_diameter(a: Point, b: Point) -> Result<Loop, String> {
    Ok(Loop::Circle {
        center: [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0],
        radius: positive(distance(a, b) * 0.5)?,
    })
}
