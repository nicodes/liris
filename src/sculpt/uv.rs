use std::collections::BTreeSet;

use super::{Mesh, Uv};

const SCANLINES: u32 = 512;
const MAX_EVENTS: usize = 1_000_000;
const MAX_TILE_CHECKS: usize = 1_000_000;
const MAX_TILES: usize = 4096;
const MAX_TILE_ROWS: u32 = 1_000_000;
const UV_AREA_EPSILON: f64 = 1e-14;

pub(super) struct Stats {
    pub outside: usize,
    pub zero: usize,
    pub tiles: Vec<u32>,
    pub overlap: Option<f64>,
    pub material_tiles: Vec<Vec<u32>>,
}

pub(super) fn inspect(mesh: &Mesh) -> Result<Stats, String> {
    let mut stats = Stats {
        outside: 0,
        zero: 0,
        tiles: Vec::new(),
        overlap: None,
        material_tiles: Vec::new(),
    };
    let mut tiles = BTreeSet::new();
    let mut material_tiles = vec![BTreeSet::new(); mesh.materials.len()];
    let mut checked = 0;
    let mut positive = Vec::new();
    for (triangle, &material) in mesh.triangles.iter().zip(&mesh.material_indices) {
        let occupied = &mut material_tiles[material as usize];
        let corners = triangle.map(|index| mesh.uvs[index as usize]);
        if corners
            .iter()
            .flatten()
            .any(|&value| !(0.0..=1.0).contains(&value))
        {
            stats.outside += 1;
        }
        if area2(corners[0], corners[1], corners[2]).abs() <= UV_AREA_EPSILON {
            stats.zero += 1;
            // A palette texture can color a whole triangle from one point.
            if let Some(tile) = tile_of(corners[0]) {
                occupied.insert(tile);
            }
            continue;
        }
        positive.push(corners);
        let mins = std::array::from_fn::<_, 2, _>(|axis| {
            corners
                .iter()
                .map(|uv| uv[axis])
                .fold(f64::INFINITY, f64::min)
        });
        let maxs = std::array::from_fn::<_, 2, _>(|axis| {
            corners
                .iter()
                .map(|uv| uv[axis])
                .fold(f64::NEG_INFINITY, f64::max)
        });
        let left = mins[0].floor().max(0.0) as u32;
        let right = maxs[0].ceil().clamp(0.0, 10.0) as u32;
        let top = mins[1].floor().max(0.0) as u32;
        let bottom = maxs[1].ceil().max(0.0) as u32;
        let work = (right.saturating_sub(left) as usize) * (bottom.saturating_sub(top) as usize);
        checked += work;
        if checked > MAX_TILE_CHECKS {
            return Err("OBJ UVs exceed the tile coverage work limit".into());
        }
        if work == 0 {
            continue;
        }
        for v in top..bottom {
            for u in left..right {
                let tile = 1001 + u + 10 * v;
                if !occupied.contains(&tile) && intersects_tile(corners, u, v) {
                    occupied.insert(tile);
                    tiles.insert(tile);
                    if tiles.len() > MAX_TILES {
                        return Err(format!("OBJ occupies more than {MAX_TILES} UDIM tiles"));
                    }
                }
            }
        }
    }
    stats.tiles = tiles.into_iter().collect();
    stats.material_tiles = material_tiles
        .into_iter()
        .map(|tiles| tiles.into_iter().collect())
        .collect();
    stats.overlap = projected_overlap(&positive);
    Ok(stats)
}

/// The tile of one point. An upper edge belongs to the tile below it.
fn tile_of(uv: Uv) -> Option<u32> {
    let [u, v] = uv.map(|value| (value.ceil() - 1.0).max(0.0));
    (uv.iter().all(|&value| value >= 0.0) && u < 10.0 && v < f64::from(MAX_TILE_ROWS))
        .then(|| 1001 + u as u32 + 10 * v as u32)
}

fn area2([ax, ay]: Uv, [bx, by]: Uv, [cx, cy]: Uv) -> f64 {
    (bx - ax) * (cy - ay) - (by - ay) * (cx - ax)
}

fn intersects_tile(corners: [Uv; 3], u: u32, v: u32) -> bool {
    let u = f64::from(u);
    let v = f64::from(v);
    if corners
        .iter()
        .all(|&[x, y]| (u..=u + 1.0).contains(&x) && (v..=v + 1.0).contains(&y))
    {
        return true;
    }
    let mut input = corners.to_vec();
    let mut output = Vec::with_capacity(7);
    for (axis, edge, sign) in [
        (0, u, 1.0),
        (0, u + 1.0, -1.0),
        (1, v, 1.0),
        (1, v + 1.0, -1.0),
    ] {
        let Some(&last) = input.last() else {
            return false;
        };
        let mut previous = last;
        let mut before = sign * (previous[axis] - edge);
        for &current in &input {
            let distance = sign * (current[axis] - edge);
            if (distance >= 0.0) != (before >= 0.0) {
                let t = before / (before - distance);
                let mut added = previous;
                added[axis] = edge;
                added[1 - axis] += t * (current[1 - axis] - previous[1 - axis]);
                output.push(added);
            }
            if distance >= 0.0 {
                output.push(current);
            }
            previous = current;
            before = distance;
        }
        std::mem::swap(&mut input, &mut output);
        output.clear();
    }
    if input.len() < 3 {
        return false;
    }
    let area = input[1..]
        .windows(2)
        .map(|edge| area2(input[0], edge[0], edge[1]))
        .sum::<f64>()
        .abs();
    area > UV_AREA_EPSILON
}

#[derive(Clone, Copy)]
struct Event {
    x: f64,
    entering: bool,
}

// Intersect actual triangle interiors with horizontal scanlines. Sweep the
// resulting intervals to estimate the multiply covered share of covered area.
fn projected_overlap(triangles: &[[Uv; 3]]) -> Option<f64> {
    if triangles.len() <= 1 {
        return Some(0.0);
    }
    let min_y = triangles
        .iter()
        .flatten()
        .map(|uv| uv[1])
        .fold(f64::INFINITY, f64::min);
    let max_y = triangles
        .iter()
        .flatten()
        .map(|uv| uv[1])
        .fold(f64::NEG_INFINITY, f64::max);
    let height = max_y - min_y;
    let samples = height / f64::from(SCANLINES);
    let row = |y: f64| {
        (((y - min_y) / samples - 0.5)
            .ceil()
            .clamp(0.0, f64::from(SCANLINES))) as usize
    };
    let mut rows = vec![Vec::new(); SCANLINES as usize];
    let mut count = 0;
    for corners in triangles {
        let [a, b, c] = *corners;
        let low = a[1].min(b[1]).min(c[1]);
        let high = a[1].max(b[1]).max(c[1]);
        for (index, events) in rows.iter_mut().enumerate().take(row(high)).skip(row(low)) {
            let y = min_y + (index as f64 + 0.5) * samples;
            let mut min = f64::INFINITY;
            let mut max = f64::NEG_INFINITY;
            for ([x1, y1], [x2, y2]) in [(a, b), (b, c), (c, a)] {
                if y >= y1.min(y2) && y < y1.max(y2) {
                    let x = x1 + (x2 - x1) * ((y - y1) / (y2 - y1));
                    min = min.min(x);
                    max = max.max(x);
                }
            }
            if min < max {
                count += 2;
                if count > MAX_EVENTS {
                    return None;
                }
                events.push(Event {
                    x: min,
                    entering: true,
                });
                events.push(Event {
                    x: max,
                    entering: false,
                });
            }
        }
    }
    let mut covered = 0.0;
    let mut overlap = 0.0;
    for events in &mut rows {
        events.sort_unstable_by(|a, b| a.x.total_cmp(&b.x));
        let mut previous = 0.0;
        let mut active = 0_i32;
        for event in events {
            let width = event.x - previous;
            if active >= 1 {
                covered += width;
            }
            if active >= 2 {
                overlap += width;
            }
            active += if event.entering { 1 } else { -1 };
            previous = event.x;
        }
    }
    (covered > 0.0).then(|| {
        let ratio = overlap / covered;
        if ratio <= 1e-12 {
            0.0
        } else if ratio >= 1.0 - 1e-12 {
            1.0
        } else {
            ratio
        }
    })
}
