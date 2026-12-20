use std::panic::catch_unwind;

use kurbo::{BezPath, PathEl, Point, Rect, Vec2};
use linesweeper::topology::{Contours, Topology};

use super::{
    CutPath, EPSILON, HoleChange, MAX_STENCIL_KERF_VERTICES, MaterialChange, STENCIL_FLATTEN_MM,
    Stencil, StencilKerfMode, TopologyChanges,
};
use crate::FillRule;
use crate::stencil::{MAX_STENCIL_COMMANDS, decode_path};

const MAX_OFFSET_EDGES: usize = 8192;
const MAX_SWEEP_STEPS: usize = 2_000_000;
const MAX_POSSIBLE_INTERSECTIONS: usize = 65_536;
const MITER_LIMIT: f64 = 4.0;

pub(super) fn cut_paths(stencil: &Stencil) -> Result<(Vec<CutPath>, TopologyChanges), String> {
    let indexes: Vec<_> = (0..stencil.shapes.len()).collect();
    cut_paths_for(stencil, &indexes, &mut flatten_budget(stencil))
}

pub(super) fn flatten_budget(stencil: &Stencil) -> usize {
    if stencil.production.kerf > 0.0 {
        MAX_STENCIL_KERF_VERTICES
    } else {
        MAX_STENCIL_COMMANDS
    }
}

pub(super) fn cut_paths_for(
    stencil: &Stencil,
    indexes: &[usize],
    budget: &mut usize,
) -> Result<(Vec<CutPath>, TopologyChanges), String> {
    let mut shapes = Vec::with_capacity(indexes.len());
    for &index in indexes {
        let shape = &stencil.shapes[index];
        let mut rings = Vec::with_capacity(shape.contours.len());
        for contour in &shape.contours {
            let path = decode_path(&contour.path)?;
            let points = flatten(&path, budget)
                .map_err(|error| format!("stencil contour {:?}: {error}", contour.id))?;
            if points.len() < 3 || area(&points).abs() <= EPSILON * EPSILON {
                return Err(format!(
                    "stencil contour {:?} is below the production precision",
                    contour.id
                ));
            }
            rings.push(points);
        }
        shapes.push((shape.rule, rings));
    }
    let mut changes = TopologyChanges {
        source_contours: shapes.iter().map(|(_, rings)| rings.len()).sum(),
        ..TopologyChanges::default()
    };
    let mut rings = if stencil.production.kerf == 0.0 || shapes.is_empty() {
        changes.filled_boundaries = changes.source_contours;
        shapes.into_iter().flat_map(|(_, rings)| rings).collect()
    } else {
        let source = source_boundaries(shapes)?;
        changes.filled_boundaries = source.iter().map(Vec::len).sum();
        let radius = stencil.production.kerf * 0.5;
        match stencil.production.kerf_mode {
            StencilKerfMode::Merge => merged(&source, radius, &mut changes)?,
            StencilKerfMode::Separate => separate(&source, radius, &mut changes)?,
        }
    };
    for hole in changes
        .collapsed_holes
        .iter_mut()
        .chain(&mut changes.retained_holes)
    {
        hole.source_shape = indexes[hole.source_shape - 1] + 1;
    }
    order(&mut rings);
    changes.prepared_paths = rings.len();
    let paths = rings
        .into_iter()
        .map(|points| CutPath {
            points,
            closed: true,
        })
        .collect();
    Ok((paths, changes))
}

pub(in crate::stencil) fn print_bleed(
    stencil: &Stencil,
    radius: f64,
) -> Result<Vec<BezPath>, String> {
    let mut budget = MAX_STENCIL_KERF_VERTICES;
    let mut shapes = Vec::with_capacity(stencil.shapes.len());
    for shape in &stencil.shapes {
        let mut rings = Vec::with_capacity(shape.contours.len());
        for contour in &shape.contours {
            let points = flatten(&decode_path(&contour.path)?, &mut budget)?;
            if points.len() < 3 {
                return Err("A contour is below the print bleed precision".into());
            }
            rings.push(points);
        }
        shapes.push((shape.rule, rings));
    }
    let boundaries = source_boundaries(shapes)?;
    let mut budget = MAX_OFFSET_EDGES;
    boundaries
        .into_iter()
        .map(|rings| {
            let expansion = offset(rings.iter().map(Vec::as_slice), radius)?;
            let mut path = BezPath::new();
            for ring in expansion {
                budget = budget
                    .checked_sub(ring.len())
                    .ok_or("Print bleed exceeds the total geometry budget")?;
                append_ring(&mut path, &ring);
            }
            Ok(path)
        })
        .collect()
}

fn order(rings: &mut [Vec<Point>]) {
    // A contained path always has smaller area than its enclosure.
    rings.sort_by(|a, b| area(a).abs().total_cmp(&area(b).abs()));
}

fn area(points: &[Point]) -> f64 {
    let Some(&origin) = points.first() else {
        return 0.0;
    };
    edges(points)
        .map(|(a, b)| (a - origin).cross(b - origin))
        .sum::<f64>()
        / 2.0
}

fn edges(points: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
}

fn flatten(path: &BezPath, budget: &mut usize) -> Result<Vec<Point>, String> {
    let mut points = Vec::new();
    let mut previous = Point::ORIGIN;
    for element in path.elements() {
        match *element {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => {
                push_point(&mut points, p, budget)?;
                previous = p;
            }
            PathEl::QuadTo(c, p) => {
                let a = previous.lerp(c, 2.0 / 3.0);
                let b = p.lerp(c, 2.0 / 3.0);
                flatten_curve([previous, a, b, p], &mut points, budget, 0)?;
                previous = p;
            }
            PathEl::CurveTo(a, b, p) => {
                flatten_curve([previous, a, b, p], &mut points, budget, 0)?;
                previous = p;
            }
            PathEl::ClosePath => {}
        }
    }
    if points.len() > 1 && near(points[0], *points.last().unwrap()) {
        points.pop();
    }
    Ok(points)
}

fn push_point(points: &mut Vec<Point>, p: Point, budget: &mut usize) -> Result<(), String> {
    if points.last().is_some_and(|last| near(*last, p)) {
        return Ok(());
    }
    if *budget == 0 {
        return Err("flattened paths exceed the production vertex budget".into());
    }
    *budget -= 1;
    points.push(p);
    Ok(())
}

fn flatten_curve(
    cubic: [Point; 4],
    points: &mut Vec<Point>,
    budget: &mut usize,
    depth: usize,
) -> Result<(), String> {
    let [a, b, c, d] = cubic;
    let chord = d - a;
    let length2 = chord.hypot2();
    let distance2 = |p: Point| {
        let offset = p - a;
        let t = if length2 == 0.0 {
            0.0
        } else {
            (offset.dot(chord) / length2).clamp(0.0, 1.0)
        };
        (offset - chord * t).hypot2()
    };
    if distance2(b).max(distance2(c)) <= STENCIL_FLATTEN_MM * STENCIL_FLATTEN_MM {
        return push_point(points, d, budget);
    }
    if depth == 24 {
        return Err("curve cannot be flattened within the production precision".into());
    }
    let ab = a.midpoint(b);
    let bc = b.midpoint(c);
    let cd = c.midpoint(d);
    let abc = ab.midpoint(bc);
    let bcd = bc.midpoint(cd);
    let center = abc.midpoint(bcd);
    flatten_curve([a, ab, abc, center], points, budget, depth + 1)?;
    flatten_curve([center, bcd, cd, d], points, budget, depth + 1)
}

fn near(a: Point, b: Point) -> bool {
    (a - b).hypot2() <= EPSILON * EPSILON
}

fn append_ring(path: &mut BezPath, points: &[Point]) {
    path.move_to(points[0]);
    for &point in &points[1..] {
        path.line_to(point);
    }
    path.close_path();
}

fn normalized_rings(contours: Contours) -> Result<Vec<Vec<Point>>, String> {
    let mut budget = MAX_STENCIL_COMMANDS;
    let mut rings = Vec::new();
    for contour in contours.into_contours() {
        let mut ring = flatten(&contour.path, &mut budget)?;
        let area = area(&ring);
        // Touching band corners can have zero area at the sweep precision, and
        // a hole that closes under the kerf may be reduced to a point or line.
        if ring.len() < 3 || area.abs() <= EPSILON * EPSILON {
            continue;
        }
        if (area > 0.0) != contour.outer {
            ring.reverse();
        }
        rings.push(simplify_ring(ring));
    }
    Ok(rings)
}

fn simplify_ring(ring: Vec<Point>) -> Vec<Point> {
    let length = ring.len();
    let indices = (0..length).filter(|&index| {
        let previous = ring[(index + length - 1) % length];
        let current = ring[index];
        let next = ring[(index + 1) % length];
        let a = current - previous;
        let b = next - current;
        a.dot(b) <= 0.0 || a.cross(b).abs() > EPSILON * (next - previous).hypot()
    });
    // Keep an extremely small ring intact if its vertices are all significant
    // only in combination.
    if indices.clone().take(3).count() < 3 {
        return ring;
    }
    indices.map(|index| ring[index]).collect()
}

fn sweep(path: &BezPath, rule: FillRule) -> Result<Contours, String> {
    limit_sweep(path)?;
    catch_unwind(|| {
        let topology = Topology::<i32>::from_paths([(path, ())], EPSILON)
            .map_err(|error| format!("could not resolve stencil topology: {error:?}"))?;
        if topology
            .segment_indices()
            .take(MAX_OFFSET_EDGES + 1)
            .count()
            > MAX_OFFSET_EDGES
        {
            return Err("kerf intersections exceed the geometry limit".into());
        }
        Ok(topology.contours(|winding| match rule {
            FillRule::Evenodd => winding % 2 != 0,
            FillRule::Nonzero => *winding != 0,
        }))
    })
    .map_err(|_| "kerf topology could not be resolved at the shared precision")?
}

fn limit_sweep(path: &BezPath) -> Result<(), String> {
    let mut ends = Vec::new();
    let mut start = Point::ORIGIN;
    let mut prior = start;
    for element in path.elements() {
        let next = match *element {
            PathEl::MoveTo(point) => {
                start = point;
                prior = point;
                continue;
            }
            PathEl::LineTo(point) => point,
            PathEl::ClosePath => start,
            _ => unreachable!("kerf sweep receives flattened rings"),
        };
        if !near(prior, next) {
            ends.push(Rect::from_points(prior, next).inflate(EPSILON, EPSILON));
            if ends.len() > MAX_OFFSET_EDGES {
                return Err("kerf outlines exceed the geometry limit".into());
            }
        }
        prior = next;
    }
    ends.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let mut comparisons = 0;
    let mut overlaps = 0;
    for (index, a) in ends.iter().enumerate() {
        for b in &ends[index + 1..] {
            if b.x0 > a.x1 {
                break;
            }
            comparisons += 1;
            overlaps += usize::from(a.y0 <= b.y1 && b.y0 <= a.y1);
            if comparisons > MAX_SWEEP_STEPS || overlaps > MAX_POSSIBLE_INTERSECTIONS {
                return Err(
                    "kerf outlines are too dense to resolve within the geometry budget".into(),
                );
            }
        }
    }
    Ok(())
}

type Ring = Vec<Point>;

fn source_boundaries(shapes: Vec<(FillRule, Vec<Ring>)>) -> Result<Vec<Vec<Ring>>, String> {
    let mut boundaries = Vec::with_capacity(shapes.len());
    let mut vertices = 0;
    for (rule, rings) in shapes {
        let mut shape = BezPath::new();
        for ring in rings {
            append_ring(&mut shape, &ring);
        }
        let contours = normalized_rings(sweep(&shape, rule)?)?;
        vertices += contours.iter().map(Vec::len).sum::<usize>();
        if vertices > MAX_OFFSET_EDGES {
            return Err("stencil boundaries exceed the kerf geometry limit".into());
        }
        boundaries.push(contours);
    }
    Ok(boundaries)
}

fn merged(
    source: &[Vec<Ring>],
    radius: f64,
    changes: &mut TopologyChanges,
) -> Result<Vec<Ring>, String> {
    let mut material = BezPath::new();
    for ring in source.iter().flatten() {
        append_ring(&mut material, ring);
    }
    let boundaries = normalized_rings(sweep(&material, FillRule::Nonzero)?)?;
    let mut result = offset(boundaries.iter().map(Vec::as_slice), radius)?;
    order(&mut result);

    let holes = source
        .iter()
        .enumerate()
        .flat_map(|(shape, rings)| {
            rings
                .iter()
                .filter(|ring| area(ring) < 0.0)
                .map(move |ring| (shape + 1, ring))
        })
        .collect::<Vec<_>>();
    for index in disappeared_holes(&holes, &result) {
        changes.collapsed_holes.push(hole_change(holes[index]));
    }

    let mut represented = vec![0; result.len()];
    for ring in source.iter().flatten().filter(|ring| area(ring) > 0.0) {
        let owner = region_owner(ring[0], &result)
            .ok_or("kerf output did not preserve an original material region")?;
        represented[owner] += 1;
    }
    changes.combined_material = represented
        .into_iter()
        .enumerate()
        .filter(|(_, count)| *count > 1)
        .map(|(index, source_regions)| MaterialChange {
            prepared_path: index + 1,
            source_regions,
        })
        .collect();
    Ok(result)
}

fn separate(
    source: &[Vec<Ring>],
    radius: f64,
    changes: &mut TopologyChanges,
) -> Result<Vec<Ring>, String> {
    let mut prepared = Vec::new();
    let mut vertices = 0;
    for (shape, rings) in source.iter().enumerate() {
        let mut holes_by_region = vec![Vec::new(); rings.len()];
        for hole in rings.iter().filter(|ring| area(ring) < 0.0) {
            let hole_area = area(hole).abs();
            let candidates = rings
                .iter()
                .enumerate()
                .filter(|(_, ring)| area(ring) > hole_area);
            let owner =
                owner(hole[0], candidates).ok_or("stencil hole has no material enclosure")?;
            holes_by_region[owner].push((shape + 1, hole));
        }
        for (index, ring) in rings
            .iter()
            .enumerate()
            .filter(|(_, ring)| area(ring) > 0.0)
        {
            let holes = &holes_by_region[index];
            let boundaries = std::iter::once(ring.as_slice())
                .chain(holes.iter().map(|(_, hole)| hole.as_slice()));
            let mut result = offset(boundaries, radius)?;
            if result.iter().all(|ring| area(ring) <= 0.0) {
                return Err("kerf output did not preserve an original material region".into());
            }
            for index in disappeared_holes(holes, &result) {
                changes.retained_holes.push(hole_change(holes[index]));
                result.push(holes[index].1.clone());
            }
            vertices += result.iter().map(Vec::len).sum::<usize>();
            if vertices > MAX_STENCIL_COMMANDS {
                return Err("separate kerf outlines exceed the output geometry budget".into());
            }
            prepared.extend(result);
        }
    }
    Ok(prepared)
}

fn region_owner(point: Point, rings: &[Ring]) -> Option<usize> {
    owner(
        point,
        rings
            .iter()
            .enumerate()
            .filter(|(_, ring)| area(ring) > 0.0),
    )
}

fn owner<'a>(point: Point, candidates: impl Iterator<Item = (usize, &'a Ring)>) -> Option<usize> {
    candidates
        .filter(|(_, ring)| contains(ring, point))
        .min_by(|(_, a), (_, b)| area(a).abs().total_cmp(&area(b).abs()))
        .map(|(index, _)| index)
}

fn contains(ring: &[Point], p: Point) -> bool {
    let mut inside = false;
    for (a, b) in edges(ring) {
        let ab = b - a;
        let ap = p - a;
        let tolerance = EPSILON * ab.hypot();
        if ab.cross(ap).abs() <= tolerance
            && ap.dot(ab) >= -tolerance
            && ap.dot(ab) <= ab.hypot2() + tolerance
        {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * ab.x / ab.y {
            inside = !inside;
        }
    }
    inside
}

fn disappeared_holes(holes: &[(usize, &Ring)], result: &[Ring]) -> Vec<usize> {
    let mut retained = vec![false; holes.len()];
    for ring in result.iter().filter(|ring| area(ring) < 0.0) {
        let candidates = holes.iter().enumerate().map(|(i, (_, hole))| (i, *hole));
        if let Some(index) = owner(ring[0], candidates) {
            retained[index] = true;
        }
    }
    retained
        .iter()
        .enumerate()
        .filter(|(_, exists)| !**exists)
        .map(|(index, _)| index)
        .collect()
}

fn hole_change((source_shape, hole): (usize, &Ring)) -> HoleChange {
    let bounds = hole
        .iter()
        .fold(Rect::from_points(hole[0], hole[0]), |bounds, &point| {
            bounds.union_pt(point)
        });
    HoleChange {
        source_shape,
        bounds: [bounds.x0, bounds.y0, bounds.x1, bounds.y1],
    }
}

fn offset<'a>(
    boundaries: impl Iterator<Item = &'a [Point]>,
    radius: f64,
) -> Result<Vec<Ring>, String> {
    let mut expanded = BezPath::new();
    for ring in boundaries {
        append_ring(&mut expanded, ring);
        add_offset_bands(&mut expanded, ring, radius);
        if expanded.elements().len() > MAX_OFFSET_EDGES {
            return Err("kerf bands exceed the geometry limit".into());
        }
    }
    normalized_rings(sweep(&expanded, FillRule::Nonzero)?)
}

fn add_offset_bands(output: &mut BezPath, ring: &[Point], radius: f64) {
    let length = ring.len();
    for i in 0..length {
        let previous = ring[(i + length - 1) % length];
        let current = ring[i];
        let next = ring[(i + 1) % length];
        let incoming = (current - previous).normalize();
        let outgoing = (next - current).normalize();
        let normal = |v: Vec2| Vec2::new(v.y, -v.x) * radius;
        let before = normal(incoming);
        let after = normal(outgoing);

        // The material is on the right of each directed edge in the sheet coordinate system.
        append_ring(output, &[current, current + after, next + after, next]);
        if incoming.cross(outgoing) > EPSILON {
            let miter = (before + after) / (1.0 + incoming.dot(outgoing));
            let mut corner = vec![current, current + before];
            if miter.hypot() <= MITER_LIMIT * radius {
                corner.push(current + miter);
            }
            corner.push(current + after);
            append_ring(output, &corner);
        }
    }
}

pub(super) fn clip(path: &CutPath, bounds: Rect) -> Vec<CutPath> {
    let includes = |p: &Point| {
        p.x >= bounds.x0 - EPSILON
            && p.x <= bounds.x1 + EPSILON
            && p.y >= bounds.y0 - EPSILON
            && p.y <= bounds.y1 + EPSILON
    };
    if path.points.iter().all(includes) {
        return vec![path.clone()];
    }
    let mut fragments: Vec<CutPath> = Vec::new();
    let mut active = Vec::new();
    let flush = |active: &mut Vec<Point>, fragments: &mut Vec<CutPath>| {
        if active.len() > 1 {
            fragments.push(CutPath {
                points: std::mem::take(active),
                closed: false,
            });
        } else {
            active.clear();
        }
    };
    let segment_count = path.points.len() - usize::from(!path.closed);
    let mut starts_at_origin = false;
    let mut ends_at_origin = false;
    for (index, (from, to)) in edges(&path.points).take(segment_count).enumerate() {
        let Some((start, end)) = clip_segment(from, to, bounds) else {
            flush(&mut active, &mut fragments);
            continue;
        };
        if index == 0 {
            starts_at_origin = near(start, from);
        }
        if index + 1 == segment_count {
            ends_at_origin = near(end, to);
        }
        if active.last().is_some_and(|last| !near(*last, start)) {
            flush(&mut active, &mut fragments);
        }
        if active.is_empty() {
            active.push(start);
        }
        active.push(end);
        if !near(end, to) {
            flush(&mut active, &mut fragments);
        }
    }
    flush(&mut active, &mut fragments);
    if path.closed && fragments.len() > 1 && starts_at_origin && ends_at_origin {
        let tail = fragments.pop().unwrap();
        fragments[0].points.splice(..1, tail.points);
    }
    fragments
}

fn clip_segment(start: Point, end: Point, bounds: Rect) -> Option<(Point, Point)> {
    let direction = end - start;
    let (mut first, mut last) = (0.0_f64, 1.0_f64);
    for (p, q) in [
        (-direction.x, start.x - bounds.x0),
        (direction.x, bounds.x1 - start.x),
        (-direction.y, start.y - bounds.y0),
        (direction.y, bounds.y1 - start.y),
    ] {
        if p < 0.0 {
            first = first.max(q / p);
        } else if p > 0.0 {
            last = last.min(q / p);
        } else if q < -EPSILON {
            return None;
        }
    }
    if last <= first {
        return None;
    }
    let a = start + direction * first;
    let b = start + direction * last;
    (!near(a, b)).then_some((a, b))
}
