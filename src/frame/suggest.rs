//! Proposes frame geometry without changing layer order or edited documents.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Align, Direction, Frame, FrameItem, Justify, LayoutTree, Lines, SetFrame, grid, size};
use crate::{
    Document,
    bounds::{Bounds, Extent},
    frame::item::SetFrameItem,
    groups::{Hierarchy, Matrix},
    valid_layer_id,
};

const MAX_MEMBERS: usize = 64;
const MAX_DEPTH: usize = 4;
const TOLERANCE: f64 = 0.005;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LayoutSuggestion {
    id: String,
    #[serde(default)]
    members: Vec<String>,
    #[serde(default)]
    direction: Option<Direction>,
}

#[derive(Clone)]
struct Member {
    id: String,
    bounds: Extent,
    index: usize,
}

struct Plan {
    id: String,
    members: Vec<String>,
    existing: bool,
    arrangement: Arrangement,
    reasons: BTreeMap<String, &'static str>,
}

struct Arrangement {
    frame: Frame,
    bands: Vec<Band>,
    items: Vec<(String, FrameItem)>,
}

struct Band {
    id: String,
    members: Vec<String>,
    arrangement: Option<Arrangement>,
}

fn bounds(items: &[Member]) -> Extent {
    items
        .iter()
        .map(|item| item.bounds)
        .reduce(|a, b| Extent {
            min: std::array::from_fn(|axis| a.min[axis].min(b.min[axis])),
            max: std::array::from_fn(|axis| a.max[axis].max(b.max[axis])),
        })
        .expect("a layout has members")
}

fn separated_bands(items: &[Member], axis: usize) -> Vec<Vec<Member>> {
    let mut sorted = items.to_vec();
    sorted.sort_by(|a, b| {
        a.bounds.min[axis]
            .total_cmp(&b.bounds.min[axis])
            .then(a.index.cmp(&b.index))
    });
    let mut bands: Vec<Vec<Member>> = Vec::new();
    let mut end = f64::NEG_INFINITY;
    for member in sorted {
        if member.bounds.min[axis] >= end - TOLERANCE {
            end = member.bounds.max[axis];
            bands.push(vec![member]);
        } else if let Some(band) = bands.last_mut() {
            end = end.max(member.bounds.max[axis]);
            band.push(member);
        }
    }
    bands
}

fn gap(bands: &[Vec<Member>], axis: usize) -> f64 {
    let extents = bands.iter().map(|band| bounds(band)).collect::<Vec<_>>();
    extents
        .windows(2)
        .map(|pair| (pair[1].min[axis] - pair[0].max[axis]).max(0.0))
        .reduce(f64::min)
        .unwrap_or(0.0)
}

fn frame(extent: Extent, direction: Direction, gap: f64, line_gap: f64) -> Frame {
    let [width, height] = size(extent);
    Frame {
        x: extent.min[0],
        y: extent.min[1],
        width,
        height,
        direction,
        gap,
        padding: [0.0; 4],
        justify: Justify::Start,
        align: Align::Start,
        hug_width: false,
        hug_height: false,
        wrap: false,
        line_gap,
        lines: Lines::Packed,
        columns: grid::default_count(),
        rows: grid::default_count(),
        column_tracks: Vec::new(),
        row_tracks: Vec::new(),
    }
}

fn coordinates(bands: &[Vec<Member>]) -> BTreeMap<&str, u8> {
    bands
        .iter()
        .enumerate()
        .flat_map(|(index, band)| {
            band.iter()
                .map(move |member| (member.id.as_str(), index as u8))
        })
        .collect()
}

fn normal_grid(items: &[Member], axes: &[Vec<Vec<Member>>; 2]) -> bool {
    if axes.iter().any(|bands| bands.len() < 2) || axes[0].len() * axes[1].len() != items.len() {
        return false;
    }
    distinct_cells(items, axes)
}

fn distinct_cells(items: &[Member], axes: &[Vec<Vec<Member>>; 2]) -> bool {
    let [columns, rows] = axes.each_ref().map(|bands| coordinates(bands));
    items
        .iter()
        .map(|item| (columns[item.id.as_str()], rows[item.id.as_str()]))
        .collect::<BTreeSet<_>>()
        .len()
        == items.len()
}

fn grid_layout(
    items: &[Member],
    axes: &[Vec<Vec<Member>>; 2],
    extent: Extent,
) -> Result<Arrangement, String> {
    if !distinct_cells(items, axes) {
        return Err("overlapping members would share a suggested grid cell".into());
    }
    let mut frame = frame(extent, Direction::Grid, gap(&axes[0], 0), gap(&axes[1], 1));
    frame.columns = axes[0].len() as u16;
    frame.rows = axes[1].len() as u16;
    let tracks = |axis: usize| {
        axes[axis]
            .iter()
            .map(|band| grid::Track::Fixed(size(bounds(band))[axis]))
            .collect()
    };
    frame.column_tracks = tracks(0);
    frame.row_tracks = tracks(1);
    let [columns, rows] = axes.each_ref().map(|bands| coordinates(bands));
    let mut rules = Vec::with_capacity(items.len());
    for item in items {
        let mut rule = FrameItem::default();
        rule.column = Some(columns[item.id.as_str()]);
        rule.row = Some(rows[item.id.as_str()]);
        rules.push((item.id.clone(), rule));
    }
    Ok(Arrangement {
        frame,
        bands: Vec::new(),
        items: rules,
    })
}

fn overlap(first: Extent, second: Extent) -> bool {
    (0..2).all(|axis| {
        first.min[axis].max(second.min[axis]) + TOLERANCE < first.max[axis].min(second.max[axis])
    })
}

fn area(extent: Extent) -> f64 {
    let [width, height] = size(extent);
    width * height
}

fn outlier(item: &Member, others: &[Member]) -> bool {
    others.iter().any(|other| {
        item.index != other.index
            && area(item.bounds) <= area(other.bounds) * 0.75
            && overlap(item.bounds, other.bounds)
    })
}

fn band_id(reserved: &mut BTreeSet<String>, ordinal: &mut usize) -> String {
    loop {
        *ordinal += 1;
        let next = format!("layout-band-{ordinal}");
        if reserved.insert(next.clone()) {
            return next;
        }
    }
}

fn build(
    items: &[Member],
    extent: Extent,
    requested: Option<Direction>,
    depth: usize,
    reserved: &mut BTreeSet<String>,
    ordinal: &mut usize,
    reasons: &mut BTreeMap<String, &'static str>,
) -> Result<Option<Arrangement>, String> {
    let axes = [separated_bands(items, 0), separated_bands(items, 1)];
    if matches!(requested, Some(Direction::Grid))
        || requested.is_none() && normal_grid(items, &axes)
    {
        return grid_layout(items, &axes, extent).map(Some);
    }
    let available = [axes[0].len(), axes[1].len()];
    let axis = match requested {
        Some(Direction::Row) => 0,
        Some(Direction::Column) => 1,
        _ if available[0] > available[1] => 0,
        _ => 1,
    };
    if available[axis] < 2 || depth >= MAX_DEPTH {
        return Ok(None);
    }
    let mut bands = Vec::new();
    for band in axes[axis].iter().filter(|band| band.len() > 1) {
        let mut sorted = band.clone();
        sorted.sort_by_key(|item| item.index);
        if sorted.last().unwrap().index - sorted[0].index != sorted.len() - 1 {
            return Err("overlapping layout bands are interleaved in layer order".into());
        }
        let id = band_id(reserved, ordinal);
        let inner = build(
            &sorted,
            bounds(&sorted),
            None,
            depth + 1,
            reserved,
            ordinal,
            reasons,
        )?;
        if inner.is_none() {
            for member in &sorted {
                reasons.insert(
                    member.id.clone(),
                    "Overlapping band keeps its internal positions.",
                );
            }
        }
        bands.push(Band {
            id,
            members: sorted.into_iter().map(|item| item.id).collect(),
            arrangement: inner,
        });
    }
    let direction = if axis == 0 {
        Direction::Row
    } else {
        Direction::Column
    };
    Ok(Some(Arrangement {
        frame: frame(extent, direction, gap(&axes[axis], axis), 0.0),
        bands,
        items: Vec::new(),
    }))
}

impl Plan {
    fn new(document: &Document, request: &LayoutSuggestion) -> Result<Self, String> {
        let LayoutSuggestion {
            id,
            members,
            direction,
        } = request;
        if !valid_layer_id(id) {
            return Err("invalid layout frame ID".into());
        }
        let hierarchy = Hierarchy::new(document)?;
        let existing = members.is_empty();
        let parent;
        let ordered;
        if existing {
            let index = hierarchy.group_index(id)?;
            let group = &document.groups[index];
            if group.frame.is_some()
                || group.clip.is_some()
                || document.compound_result(id).is_some()
            {
                return Err(
                    "suggest layout on an ordinary group without an existing frame or mask".into(),
                );
            }
            parent = Some(index);
            ordered = group.members.clone();
        } else {
            if hierarchy.nodes.contains_key(id.as_str()) {
                return Err(format!("layout frame ID {id:?} already exists"));
            }
            let selection: BTreeSet<_> = members.iter().map(String::as_str).collect();
            if selection.len() != members.len() || !(2..=MAX_MEMBERS).contains(&selection.len()) {
                return Err(format!("select 2–{MAX_MEMBERS} distinct layout members"));
            }
            parent = hierarchy.parents.get(members[0].as_str()).copied();
            for member in members {
                if !hierarchy.nodes.contains_key(member.as_str())
                    || hierarchy.parents.get(member.as_str()).copied() != parent
                {
                    return Err("layout members must be siblings under the same parent".into());
                }
            }
            let siblings = match parent {
                Some(index) => document.groups[index]
                    .members
                    .iter()
                    .map(String::as_str)
                    .collect(),
                None => hierarchy.roots(document)?,
            };
            let first = siblings
                .iter()
                .position(|id| selection.contains(id))
                .expect("validated selection");
            let last = siblings
                .iter()
                .rposition(|id| selection.contains(id))
                .expect("validated selection");
            if last - first + 1 != selection.len() {
                return Err(
                    "unselected siblings are interleaved in layer order; select a contiguous set"
                        .into(),
                );
            }
            ordered = siblings[first..=last]
                .iter()
                .map(|id| (*id).to_owned())
                .collect();
        }
        if !(2..=MAX_MEMBERS).contains(&ordered.len()) {
            return Err(format!(
                "layout suggestions support 2–{MAX_MEMBERS} members"
            ));
        }
        let mut ancestor = parent;
        while let Some(index) = ancestor {
            let group = &document.groups[index];
            if group.frame.is_some()
                || group.clip.is_some()
                || document.compound_result(&group.id).is_some()
            {
                return Err(
                    "suggest layout outside existing frames, clipped groups and compounds".into(),
                );
            }
            ancestor = hierarchy.parents.get(group.id.as_str()).copied();
        }
        let tree = LayoutTree::new(document)?;
        let mut work = 0;
        let mut reasons = BTreeMap::new();
        let mut visible = Vec::new();
        for (index, id) in ordered.iter().enumerate() {
            hierarchy.unlocked(document, id)?;
            let node = hierarchy.nodes[id.as_str()];
            let value = tree.extent(document, node, Matrix::IDENTITY, &mut work)?;
            if let Some(extent) = value
                && size(extent).into_iter().all(|dimension| dimension > 0.0)
            {
                visible.push(Member {
                    id: id.clone(),
                    bounds: extent,
                    index,
                });
            } else {
                reasons.insert(id.clone(), "Hidden or zero-size member keeps its position.");
            }
        }
        let mut flow = visible
            .iter()
            .filter(|item| !outlier(item, &visible))
            .cloned()
            .collect::<Vec<_>>();
        if flow.len() < 2 {
            flow = visible.clone();
        } else {
            for item in visible.iter().filter(|item| outlier(item, &visible)) {
                reasons.insert(
                    item.id.clone(),
                    "Smaller overlapping member stays absolute.",
                );
            }
        }
        if flow.len() < 2 {
            return Err("layout needs at least two visible members with positive bounds".into());
        }
        let mut reserved = hierarchy
            .nodes
            .keys()
            .map(|id| (*id).to_owned())
            .collect::<BTreeSet<_>>();
        reserved.insert(id.clone());
        let mut arrangement = build(
            &flow,
            bounds(&flow),
            *direction,
            0,
            &mut reserved,
            &mut 0,
            &mut reasons,
        )?
        .ok_or("the selected geometry has no separable layout bands in this direction")?;
        for name in &ordered {
            if !flow.iter().any(|item| &item.id == name) {
                let mut rule = FrameItem::default();
                rule.absolute = true;
                arrangement.items.push((name.clone(), rule));
            }
        }
        Ok(Self {
            id: id.clone(),
            members: ordered,
            existing,
            arrangement,
            reasons,
        })
    }
}

impl Arrangement {
    fn install(self, document: &mut Document, id: String) -> Result<(), String> {
        for band in self.bands {
            document.group(band.id.clone(), band.members)?;
            if let Some(arrangement) = band.arrangement {
                arrangement.install(document, band.id)?;
            }
        }
        document.set_frame(SetFrame {
            id,
            frame: self.frame,
        })?;
        for (id, rule) in self.items {
            document.set_frame_item(SetFrameItem { id, rule })?;
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct MemberDelta {
    id: String,
    before: Bounds,
    after: Bounds,
    dx: f64,
    dy: f64,
    reason: &'static str,
}

impl Document {
    pub(crate) fn apply_layout_suggestion(
        &mut self,
        request: LayoutSuggestion,
    ) -> Result<(), String> {
        let plan = Plan::new(self, &request)?;
        if !plan.existing {
            self.group(plan.id.clone(), plan.members)?;
        }
        plan.arrangement.install(self, plan.id)
    }

    pub(crate) fn preview_layout_suggestion(
        &self,
        request: &LayoutSuggestion,
    ) -> Result<Value, String> {
        let plan = Plan::new(self, request)?;
        let direction = plan.arrangement.frame.direction;
        let mut candidate = self.clone();
        let mut change = serde_json::to_value(request).map_err(|error| error.to_string())?;
        change["op"] = json!("apply_layout_suggestion");
        candidate.edit(&[change])?;
        let mut members = Vec::new();
        for id in plan.members {
            let before = self.bounds(&id)?;
            let after = candidate.bounds(&id)?;
            let dx = after.x - before.x;
            let dy = after.y - before.y;
            let moved = dx.abs() > TOLERANCE || dy.abs() > TOLERANCE;
            let reason = plan.reasons.get(&id).copied().unwrap_or(if moved {
                "Frame gap or alignment changes this position."
            } else {
                "Position is preserved."
            });
            members.push(MemberDelta {
                id,
                before,
                after,
                dx,
                dy,
                reason,
            });
        }
        Ok(
            json!({"op":"apply_layout_suggestion","frame":plan.id,"direction":direction,"members":members}),
        )
    }
}
