use super::{EvaluatedMesh, Point, SculptBakeProjection, check_cancel, cross, dot, sub};

pub(super) const EPSILON: f64 = 1e-7;
const LEAF_TRIANGLES: usize = 6;
const TRAVERSAL_LIMIT: u64 = 192_000_000;
const CANCEL_INTERVAL: u64 = 65_536;

pub(super) fn normalize_positions(mesh: &EvaluatedMesh<'_>) -> Vec<Point> {
    let longest = (0..3)
        .map(|axis| mesh.bounds.max[axis] - mesh.bounds.min[axis])
        .fold(0.0, f64::max);
    let center = mesh.bounds.center();
    mesh.positions
        .iter()
        .map(|point| std::array::from_fn(|axis| (point[axis] - center[axis]) / longest))
        .collect()
}

#[derive(Clone, Copy)]
struct Bounds {
    min: Point,
    max: Point,
}

impl Bounds {
    fn triangle(points: [Point; 3]) -> Self {
        let [a, b, c] = points;
        Self {
            min: std::array::from_fn(|axis| a[axis].min(b[axis]).min(c[axis])),
            max: std::array::from_fn(|axis| a[axis].max(b[axis]).max(c[axis])),
        }
    }

    fn include(self, other: Self) -> Self {
        Self {
            min: std::array::from_fn(|axis| self.min[axis].min(other.min[axis])),
            max: std::array::from_fn(|axis| self.max[axis].max(other.max[axis])),
        }
    }

    fn enter(self, ray: &Ray, limit: f64) -> Option<f64> {
        let mut near = ray.minimum;
        let mut far = limit;
        for axis in 0..3 {
            let origin = ray.origin[axis];
            if ray.direction[axis].abs() < 1e-15 {
                if origin < self.min[axis] || origin > self.max[axis] {
                    return None;
                }
                continue;
            }
            let lo = (self.min[axis] - origin) * ray.inverse[axis];
            let hi = (self.max[axis] - origin) * ray.inverse[axis];
            near = near.max(lo.min(hi));
            far = far.min(lo.max(hi));
            if near > far {
                return None;
            }
        }
        Some(near)
    }
}

struct Triangle {
    id: u32,
    a: Point,
    edge1: Point,
    edge2: Point,
    bounds: Bounds,
}

impl Triangle {
    fn new(id: u32, points: [Point; 3]) -> Self {
        let [a, b, c] = points;
        Self {
            id,
            a,
            edge1: sub(b, a),
            edge2: sub(c, a),
            bounds: Bounds::triangle(points),
        }
    }

    fn hit(&self, ray: &Ray) -> Option<Hit> {
        let p = cross(ray.direction, self.edge2);
        let det = dot(p, self.edge1);
        if det == 0.0 || (ray.cull_backfaces && det < 0.0) {
            return None;
        }
        let t = sub(ray.origin, self.a);
        let u = dot(t, p) / det;
        if !(-1e-12..=1.0 + 1e-12).contains(&u) {
            return None;
        }
        let q = cross(t, self.edge1);
        let v = dot(ray.direction, q) / det;
        if v < -1e-12 || u + v > 1.0 + 1e-12 {
            return None;
        }
        let distance = dot(self.edge2, q) / det;
        (distance >= ray.minimum).then_some(Hit {
            distance,
            triangle: self.id,
            weights: [1.0 - u - v, u, v],
        })
    }
}

#[derive(Clone, Copy)]
pub(in crate::sculpt) struct Hit {
    pub(in crate::sculpt) distance: f64,
    pub(in crate::sculpt) triangle: u32,
    pub(in crate::sculpt) weights: Point,
}

struct Ray {
    origin: Point,
    direction: Point,
    inverse: Point,
    ignored: u32,
    minimum: f64,
    cull_backfaces: bool,
}

struct Node {
    bounds: Bounds,
    kind: NodeKind,
}

enum NodeKind {
    Leaf { start: usize, len: usize },
    Branch { left: usize, right: usize },
}

pub(in crate::sculpt) struct Bvh {
    nodes: Vec<Node>,
    triangles: Vec<Triangle>,
    root: usize,
    remaining: u64,
    check_at: u64,
}

impl Bvh {
    pub(super) fn new(
        mesh: &EvaluatedMesh<'_>,
        positions: &[Point],
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Self, String> {
        Self::from_triangles(mesh.triangles, positions, cancelled)
    }

    pub(in crate::sculpt) fn from_triangles(
        indices: &[[u32; 3]],
        positions: &[Point],
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Self, String> {
        let mut triangles = Vec::with_capacity(indices.len());
        for (index, &indices) in indices.iter().enumerate() {
            if index.is_multiple_of(256) {
                check_cancel(cancelled)?;
            }
            triangles.push(Triangle::new(
                index as u32,
                indices.map(|i| positions[i as usize]),
            ));
        }
        let mut nodes = Vec::new();
        let root = Self::build(&mut nodes, &mut triangles, 0);
        check_cancel(cancelled)?;
        Ok(Self {
            nodes,
            triangles,
            root,
            remaining: TRAVERSAL_LIMIT,
            check_at: TRAVERSAL_LIMIT - CANCEL_INTERVAL,
        })
    }

    fn build(nodes: &mut Vec<Node>, triangles: &mut [Triangle], start: usize) -> usize {
        let bounds = triangles
            .iter()
            .map(|triangle| triangle.bounds)
            .reduce(Bounds::include)
            .expect("nonempty BVH branch");
        let len = triangles.len();
        let kind = if len <= LEAF_TRIANGLES {
            NodeKind::Leaf { start, len }
        } else {
            let axis = (0..3)
                .max_by(|&a, &b| {
                    (bounds.max[a] - bounds.min[a]).total_cmp(&(bounds.max[b] - bounds.min[b]))
                })
                .expect("three axes");
            let middle = len / 2;
            triangles.select_nth_unstable_by(middle, |a, b| {
                let center = |t: &Triangle| t.bounds.min[axis] + t.bounds.max[axis];
                center(a)
                    .total_cmp(&center(b))
                    .then_with(|| a.id.cmp(&b.id))
            });
            let (left, right) = triangles.split_at_mut(middle);
            NodeKind::Branch {
                left: Self::build(nodes, left, start),
                right: Self::build(nodes, right, start + middle),
            }
        };
        let index = nodes.len();
        nodes.push(Node { bounds, kind });
        index
    }

    pub(super) fn nearest(
        &mut self,
        origin: Point,
        direction: Point,
        limit: f64,
        ignored: u32,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<f64>, String> {
        let ray = Ray {
            origin,
            direction,
            inverse: direction.map(f64::recip),
            ignored,
            minimum: (EPSILON * 0.1).next_up(),
            cull_backfaces: false,
        };
        self.trace(&ray, limit, false, &|_| false, cancelled)
            .map(|hit| {
                hit.filter(|hit| hit.distance < limit)
                    .map(|hit| hit.distance)
            })
    }

    /// The nearest triangle that the ray does not pass through. `open` tells for
    /// a hit whether the triangle lets the ray through at that point.
    pub(in crate::sculpt) fn surface_hit(
        &mut self,
        origin: Point,
        direction: Point,
        limit: f64,
        ignored: u32,
        open: &impl Fn(&Hit) -> bool,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<Hit>, String> {
        let ray = Ray {
            origin,
            direction,
            inverse: direction.map(f64::recip),
            ignored,
            minimum: EPSILON * 0.1,
            cull_backfaces: false,
        };
        self.trace(&ray, limit, false, open, cancelled)
            .map(|hit| hit.filter(|hit| hit.distance < limit))
            .map_err(|error| error.replace("Sculpt bake", "Sculpt path render"))
    }

    pub(in crate::sculpt) fn occluded(
        &mut self,
        origin: Point,
        direction: Point,
        limit: f64,
        ignored: u32,
        open: &impl Fn(&Hit) -> bool,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<bool, String> {
        let ray = Ray {
            origin,
            direction,
            inverse: direction.map(f64::recip),
            ignored,
            minimum: EPSILON * 0.1,
            cull_backfaces: false,
        };
        self.trace(&ray, limit, true, open, cancelled)
            .map(|hit| hit.is_some())
            .map_err(|error| error.replace("Sculpt bake", "Sculpt path render"))
    }

    pub(in crate::sculpt) fn reset_traversal_budget(&mut self, limit: u64) {
        self.remaining = limit;
        self.check_at = limit.saturating_sub(CANCEL_INTERVAL);
    }

    pub(in crate::sculpt) fn remaining_traversal_budget(&self) -> u64 {
        self.remaining
    }

    pub(super) fn projection_hit(
        &mut self,
        origin: Point,
        outward: Point,
        projection: SculptBakeProjection,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<Hit>, String> {
        // Signed distances keep the origin near zero. Include both endpoints, with a
        // small tolerance for interpolation and intersection rounding in this normalized frame.
        let direction = outward.map(|axis| -axis);
        let tolerance = 16.0 * f64::EPSILON * projection.frontal.max(projection.rear).max(1.0);
        let ray = Ray {
            origin,
            direction,
            inverse: direction.map(f64::recip),
            ignored: u32::MAX,
            minimum: -projection.frontal - tolerance,
            cull_backfaces: true,
        };
        self.trace(
            &ray,
            projection.rear + tolerance,
            false,
            &|_| false,
            cancelled,
        )
    }

    fn trace(
        &mut self,
        ray: &Ray,
        limit: f64,
        any_hit: bool,
        open: &impl Fn(&Hit) -> bool,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Option<Hit>, String> {
        let mut closest = Hit {
            distance: limit,
            triangle: u32::MAX,
            weights: [0.0; 3],
        };
        self.remaining = self.remaining.saturating_sub(1);
        if self.nodes[self.root]
            .bounds
            .enter(ray, closest.distance)
            .is_some()
        {
            self.visit(self.root, ray, &mut closest, any_hit, open)?;
        }
        if self.remaining == 0 {
            return Err(work_error());
        }
        if self.remaining <= self.check_at {
            check_cancel(cancelled)?;
            self.check_at = self.remaining.saturating_sub(CANCEL_INTERVAL);
        }
        Ok((closest.triangle != u32::MAX).then_some(closest))
    }

    fn visit(
        &mut self,
        index: usize,
        ray: &Ray,
        closest: &mut Hit,
        any_hit: bool,
        open: &impl Fn(&Hit) -> bool,
    ) -> Result<(), String> {
        match self.nodes[index].kind {
            NodeKind::Leaf { start, len } => {
                if !any_hit {
                    self.remaining = self
                        .remaining
                        .checked_sub(len as u64)
                        .ok_or_else(work_error)?;
                }
                for triangle in &self.triangles[start..start + len] {
                    if any_hit {
                        self.remaining = self.remaining.checked_sub(1).ok_or_else(work_error)?;
                    }
                    if ray.ignored != triangle.id
                        && let Some(hit) = triangle.hit(ray)
                        && (hit.distance < closest.distance
                            || (!any_hit
                                && hit.distance == closest.distance
                                && hit.triangle < closest.triangle))
                        && !open(&hit)
                    {
                        *closest = hit;
                        if any_hit {
                            return Ok(());
                        }
                    }
                }
            }
            NodeKind::Branch { left, right } => {
                self.remaining = self.remaining.checked_sub(2).ok_or_else(work_error)?;
                let mut children = [left, right].map(|child| {
                    self.nodes[child]
                        .bounds
                        .enter(ray, closest.distance)
                        .map(|near| (near, child))
                });
                if let [Some((a, _)), Some((b, _))] = children
                    && a > b
                {
                    children.swap(0, 1);
                }
                for (near, child) in children.into_iter().flatten() {
                    if near <= closest.distance {
                        self.visit(child, ray, closest, any_hit, open)?;
                        if any_hit && closest.triangle != u32::MAX {
                            return Ok(());
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn work_error() -> String {
    "Sculpt bake exceeds the ray traversal work budget; try a smaller size, distance or ray count"
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_traversal_finds_nearest_hit_and_enforces_work_cap() {
        let mut triangles: Vec<_> = (1..=12)
            .rev()
            .map(|index| {
                let z = f64::from(index) / 16.0;
                Triangle::new(index, [[-1.0, -1.0, z], [1.0, -1.0, z], [0.0, 1.0, z]])
            })
            .collect();
        let mut nodes = Vec::new();
        let root = Bvh::build(&mut nodes, &mut triangles, 0);
        assert!(matches!(nodes[root].kind, NodeKind::Branch { .. }));
        let mut scene = Bvh {
            nodes,
            triangles,
            root,
            remaining: TRAVERSAL_LIMIT,
            check_at: 0,
        };
        let upward = [0.0, 0.0, 1.0];
        assert_eq!(
            scene
                .nearest([0.0; 3], upward, 1.0, u32::MAX, &mut || false)
                .unwrap(),
            Some(1.0 / 16.0)
        );
        assert_eq!(
            scene
                .nearest([0.0; 3], upward, 1.0, 1, &mut || false)
                .unwrap(),
            Some(2.0 / 16.0)
        );
        assert_eq!(
            scene
                .nearest([0.0; 3], upward, 0.05, 1, &mut || false)
                .unwrap(),
            None
        );
        scene.remaining = 3;
        assert!(
            scene
                .nearest([0.0; 3], upward, 1.0, 1, &mut || false)
                .unwrap_err()
                .contains("work budget")
        );
    }
}
