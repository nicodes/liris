use super::{EvaluatedMesh, Point, check_cancel, cross, dot, sub};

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
        let mut near = 0.0_f64;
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

    fn hit(&self, ray: &Ray) -> Option<f64> {
        let p = cross(ray.direction, self.edge2);
        let det = dot(p, self.edge1);
        if det == 0.0 {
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
        (distance > EPSILON * 0.1).then_some(distance)
    }
}

struct Ray {
    origin: Point,
    direction: Point,
    inverse: Point,
    ignored: u32,
}

struct Node {
    bounds: Bounds,
    kind: NodeKind,
}

enum NodeKind {
    Leaf { start: usize, len: usize },
    Branch { left: usize, right: usize },
}

pub(super) struct Bvh {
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
        let mut triangles = Vec::with_capacity(mesh.triangles.len());
        for (index, &indices) in mesh.triangles.iter().enumerate() {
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
        };
        let mut closest = limit;
        self.remaining = self.remaining.saturating_sub(1);
        if self.nodes[self.root].bounds.enter(&ray, closest).is_some() {
            self.visit(self.root, &ray, &mut closest)?;
        }
        if self.remaining == 0 {
            return Err(work_error());
        }
        if self.remaining <= self.check_at {
            check_cancel(cancelled)?;
            self.check_at = self.remaining.saturating_sub(CANCEL_INTERVAL);
        }
        Ok((closest < limit).then_some(closest))
    }

    fn visit(&mut self, index: usize, ray: &Ray, closest: &mut f64) -> Result<(), String> {
        match self.nodes[index].kind {
            NodeKind::Leaf { start, len } => {
                self.remaining = self
                    .remaining
                    .checked_sub(len as u64)
                    .ok_or_else(work_error)?;
                for triangle in &self.triangles[start..start + len] {
                    if ray.ignored != triangle.id
                        && let Some(distance) = triangle.hit(ray)
                    {
                        *closest = closest.min(distance);
                    }
                }
            }
            NodeKind::Branch { left, right } => {
                self.remaining = self.remaining.checked_sub(2).ok_or_else(work_error)?;
                let mut children = [left, right].map(|child| {
                    self.nodes[child]
                        .bounds
                        .enter(ray, *closest)
                        .map(|near| (near, child))
                });
                if let [Some((a, _)), Some((b, _))] = children
                    && a > b
                {
                    children.swap(0, 1);
                }
                for (near, child) in children.into_iter().flatten() {
                    if near <= *closest {
                        self.visit(child, ray, closest)?;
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
