use std::collections::HashSet;

use serde::Deserialize;

use super::{
    Document,
    bounds::{node_extent, parent_transform},
    groups::{Hierarchy, Matrix, Node},
    present,
};

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Horizontal {
    Left,
    Center,
    Right,
    Gap,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Vertical {
    Top,
    Center,
    Bottom,
    Gap,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Anchor {
    Min,
    Center,
    Max,
    Gap,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Arrange {
    pub(crate) ids: Vec<String>,
    #[serde(default, deserialize_with = "present")]
    horizontal: Option<Horizontal>,
    #[serde(default, deserialize_with = "present")]
    vertical: Option<Vertical>,
    #[serde(default, deserialize_with = "present")]
    board: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub(crate) key: Option<String>,
    #[serde(default, deserialize_with = "present")]
    spacing: Option<f64>,
}

impl Arrange {
    pub(super) fn resolve_selection(&mut self, document: &Document) -> Result<(), String> {
        document.resolve_member_selections(&mut self.ids)?;
        if let Some(key) = &mut self.key
            && key == "@selection"
        {
            *key = document.resolve_selection(key)?.to_owned();
        }
        Ok(())
    }

    fn axes(&self) -> [Option<Anchor>; 2] {
        [
            self.horizontal.map(|value| match value {
                Horizontal::Left => Anchor::Min,
                Horizontal::Center => Anchor::Center,
                Horizontal::Right => Anchor::Max,
                Horizontal::Gap => Anchor::Gap,
            }),
            self.vertical.map(|value| match value {
                Vertical::Top => Anchor::Min,
                Vertical::Center => Anchor::Center,
                Vertical::Bottom => Anchor::Max,
                Vertical::Gap => Anchor::Gap,
            }),
        ]
    }
}

#[derive(Clone, Copy)]
struct Span {
    min: f64,
    max: f64,
}

impl Span {
    fn checked(min: f64, max: f64) -> Result<Self, String> {
        if min > max || !(max - min).is_finite() {
            return Err("arrangement bounds exceed the numeric range".into());
        }
        Ok(Self { min, max })
    }

    fn anchor(self, anchor: Anchor) -> f64 {
        match anchor {
            Anchor::Min | Anchor::Gap => self.min,
            Anchor::Center => self.min.midpoint(self.max),
            Anchor::Max => self.max,
        }
    }

    fn placed_at(self, anchor: Anchor, line: f64) -> Self {
        let previous = self.anchor(anchor);
        Self {
            min: line - (previous - self.min),
            max: line + (self.max - previous),
        }
    }

    fn size(self) -> f64 {
        self.max - self.min
    }
}

struct Item<'a> {
    id: &'a str,
    node: Node,
    parent: Matrix,
    bounds: [Span; 2],
}

#[derive(Clone, Copy)]
enum Target {
    Selection,
    Board([Span; 2]),
    Key(usize),
}

impl Document {
    pub(super) fn arrange(&mut self, options: Arrange, distribute: bool) -> Result<(), String> {
        let axes = options.axes();
        if axes.iter().all(Option::is_none) {
            return Err("arrangement requires a horizontal or vertical axis".into());
        }
        if !distribute && axes.contains(&Some(Anchor::Gap)) {
            return Err("gap is only supported for distribution".into());
        }
        if options.board.is_some() && options.key.is_some() {
            return Err("choose an artboard or a key object, not both".into());
        }
        if options.spacing.is_some() && (!distribute || options.key.is_none()) {
            return Err("spacing is only supported for distribution around a key object".into());
        }
        if distribute && options.key.is_some() && !options.spacing.is_some_and(f64::is_finite) {
            return Err("distribution around a key object requires finite spacing".into());
        }
        let minimum = match (distribute, options.board.is_some(), options.key.is_some()) {
            (false, true, _) => 1,
            (true, false, false) => 3,
            _ => 2,
        };
        if options.ids.len() < minimum {
            return Err(format!("arrangement requires at least {minimum} item(s)"));
        }
        let target = if let Some(board) = &options.board {
            let boards = self.artboards();
            let board = boards
                .iter()
                .find(|candidate| candidate.id == *board)
                .ok_or_else(|| format!("unknown artboard {board:?}"))?;
            Target::Board([
                Span::checked(board.x, board.x + board.width)?,
                Span::checked(board.y, board.y + board.height)?,
            ])
        } else if let Some(key) = &options.key {
            let index = options
                .ids
                .iter()
                .position(|id| id == key)
                .ok_or("the key object must be one of the arrangement IDs")?;
            Target::Key(index)
        } else {
            Target::Selection
        };
        let bent = self.with_bent_groups()?;
        let drawn = bent.as_ref().unwrap_or(self);
        let hierarchy = Hierarchy::new(self)?;
        let mut selected = HashSet::with_capacity(options.ids.len());
        for id in &options.ids {
            if !hierarchy.nodes.contains_key(id.as_str()) {
                return Err(format!("unknown layer or group {id:?}"));
            }
            if !selected.insert(id.as_str()) {
                return Err(format!("duplicate arrangement ID {id:?}"));
            }
        }
        let mut items = Vec::with_capacity(options.ids.len());
        for id in &options.ids {
            let mut child = id.as_str();
            while let Some(&parent) = hierarchy.parents.get(child) {
                child = &self.groups[parent].id;
                if selected.contains(child) {
                    return Err(format!(
                        "cannot arrange {id:?} together with ancestor {child:?}"
                    ));
                }
            }
            hierarchy.unlocked(self, id)?;
            let node = hierarchy.nodes[id.as_str()];
            let parent = parent_transform(self, &hierarchy, id)?;
            let extent = node_extent(drawn, &hierarchy, node, parent)
                .map_err(|error| format!("bounds for {id:?}: {error}"))?;
            items.push(Item {
                id,
                node,
                parent,
                bounds: [
                    Span::checked(extent.min[0], extent.max[0])?,
                    Span::checked(extent.min[1], extent.max[1])?,
                ],
            });
        }
        let mut placements: Vec<_> = items.iter().map(|item| item.bounds).collect();
        for (axis, anchor) in axes.into_iter().enumerate() {
            if let Some(anchor) = anchor {
                if distribute {
                    distribute_axis(
                        &items,
                        &mut placements,
                        axis,
                        anchor,
                        target,
                        options.spacing,
                    );
                } else {
                    align_axis(&items, &mut placements, axis, anchor, target);
                }
            }
        }
        let mut moved = false;
        for (item, expected) in items.iter().zip(&placements) {
            for span in expected {
                Span::checked(span.min, span.max)?;
            }
            let offset = std::array::from_fn(|axis| expected[axis].min - item.bounds[axis].min);
            if offset != [0.0, 0.0] {
                let [x, y] = parent_offset(item.parent, offset)
                    .map_err(|error| format!("cannot arrange {:?}: {error}", item.id))?;
                self.transform_node(item.node, Matrix([1.0, 0.0, 0.0, 1.0, x, y]))?;
                moved = true;
            }
        }
        let verification;
        let hierarchy = if moved {
            verification = Hierarchy::new(self)?;
            &verification
        } else {
            // Reuse the original extents when no transform changed.
            return items
                .iter()
                .zip(placements)
                .try_for_each(|(item, expected)| verify_placement(item.id, item.bounds, expected));
        };
        let bent = self.with_bent_groups()?;
        let drawn = bent.as_ref().unwrap_or(self);
        for (item, expected) in items.iter().zip(placements) {
            let extent = node_extent(drawn, hierarchy, item.node, item.parent)
                .map_err(|error| format!("cannot arrange {:?}: {error}", item.id))?;
            let bounds = std::array::from_fn(|axis| Span {
                min: extent.min[axis],
                max: extent.max[axis],
            });
            verify_placement(item.id, bounds, expected)?;
        }
        Ok(())
    }
}

fn verify_placement(id: &str, bounds: [Span; 2], expected: [Span; 2]) -> Result<(), String> {
    for (actual, expected) in bounds.into_iter().zip(expected) {
        if !matches_bound(actual.min, expected.min) || !matches_bound(actual.max, expected.max) {
            return Err(format!(
                "cannot arrange {id:?}: translation loses precision in world coordinates"
            ));
        }
    }
    Ok(())
}

fn matches_bound(actual: f64, expected: f64) -> bool {
    // Reapplying a parent transform can round away a locally representable
    // translation, particularly when the parent's axes are nearly parallel.
    let tolerance = (expected.abs() * 1e-12).max(1e-7);
    expected.is_finite() && (actual - expected).abs() <= tolerance
}

fn align_axis(
    items: &[Item<'_>],
    placements: &mut [[Span; 2]],
    axis: usize,
    anchor: Anchor,
    target: Target,
) {
    let span = match target {
        Target::Selection => items
            .iter()
            .map(|item| item.bounds[axis])
            .reduce(|a, b| Span {
                min: a.min.min(b.min),
                max: a.max.max(b.max),
            })
            .expect("checked arrangement item count"),
        Target::Board(spans) => spans[axis],
        Target::Key(key) => items[key].bounds[axis],
    };
    let line = span.anchor(anchor);
    for (item, placement) in items.iter().zip(placements) {
        placement[axis] = item.bounds[axis].placed_at(anchor, line);
    }
}

fn distribute_axis(
    items: &[Item<'_>],
    placements: &mut [[Span; 2]],
    axis: usize,
    anchor: Anchor,
    target: Target,
    spacing: Option<f64>,
) {
    let mut order: Vec<_> = (0..items.len()).collect();
    let span = |index: usize| items[index].bounds[axis];
    let line = |index| span(index).anchor(anchor);
    order.sort_unstable_by(|&a, &b| {
        line(a)
            .partial_cmp(&line(b))
            .unwrap()
            .then_with(|| items[a].id.cmp(items[b].id))
    });

    if let Target::Key(key) = target {
        let spacing = spacing.expect("checked key spacing");
        let key_position = order.iter().position(|&index| index == key).unwrap();
        let mut next = span(key);
        for &index in order[..key_position].iter().rev() {
            next = if anchor == Anchor::Gap {
                span(index).placed_at(Anchor::Max, next.min - spacing)
            } else {
                span(index).placed_at(anchor, next.anchor(anchor) - spacing)
            };
            placements[index][axis] = next;
        }
        let mut previous = span(key);
        for &index in &order[key_position + 1..] {
            previous = if anchor == Anchor::Gap {
                span(index).placed_at(Anchor::Min, previous.max + spacing)
            } else {
                span(index).placed_at(anchor, previous.anchor(anchor) + spacing)
            };
            placements[index][axis] = previous;
        }
        return;
    }

    let first = order[0];
    let last = order[order.len() - 1];
    let (start, end) = match target {
        Target::Board(spans) => (spans[axis].min, spans[axis].max),
        _ => (span(first).min, span(last).max),
    };
    let steps = (items.len() - 1) as f64;
    if anchor == Anchor::Gap {
        let total_size: f64 = items.iter().map(|item| item.bounds[axis].size()).sum();
        let gap = (end - start - total_size) / steps;
        let mut next = start;
        for &index in &order[..order.len() - 1] {
            placements[index][axis] = span(index).placed_at(Anchor::Min, next);
            next = placements[index][axis].max + gap;
        }
        placements[last][axis] = span(last).placed_at(Anchor::Max, end);
    } else {
        placements[first][axis] = span(first).placed_at(Anchor::Min, start);
        placements[last][axis] = span(last).placed_at(Anchor::Max, end);
        let from = placements[first][axis].anchor(anchor);
        let to = placements[last][axis].anchor(anchor);
        for (rank, &index) in order.iter().enumerate().skip(1).take(order.len() - 2) {
            let t = rank as f64 / steps;
            placements[index][axis] = span(index).placed_at(anchor, from * (1.0 - t) + to * t);
        }
    }
}

pub(super) fn parent_offset(parent: Matrix, [x, y]: [f64; 2]) -> Result<[f64; 2], String> {
    // Solve the linear half of the parent transform. Its origin never participates.
    let [a, b, c, d, ..] = parent.0;
    let scale_x = a.abs().max(b.abs());
    let scale_y = c.abs().max(d.abs());
    let (a, b, c, d) = (a / scale_x, b / scale_x, c / scale_y, d / scale_y);
    let det = a * d - b * c;
    if det == 0.0 || !det.is_finite() {
        return Err("parent affine transform is degenerate".into());
    }
    let local = [
        (d * x - c * y) / det / scale_x,
        (a * y - b * x) / det / scale_y,
    ];
    if !local.into_iter().all(f64::is_finite) {
        return Err("translation exceeds the numeric range".into());
    }
    Ok(local)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn rectangle(id: &str, x: f64, y: f64, width: f64, height: f64) -> Value {
        json!({"op":"create","id":id,"kind":"rectangle","x":x,"y":y,"width":width,"height":height})
    }

    fn sample() -> Document {
        let mut doc = Document::new(160, 90).unwrap();
        doc.edit(&[
            rectangle("a", 2.5, 4.0, 10.0, 8.0),
            rectangle("b", 30.0, 20.0, 20.0, 6.0),
            rectangle("c", 60.5, 50.0, 8.0, 5.0),
        ])
        .unwrap();
        doc
    }

    fn left(doc: &Document, id: &str) -> f64 {
        doc.bounds(id).unwrap().x
    }

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-10, "{actual} vs {expected}");
    }

    #[test]
    fn aligns_to_finite_union_board_and_key_on_both_axes() {
        let mut doc = sample();
        doc.edit(&[
            json!({"op":"align","ids":["c","a","b"],"horizontal":"center","vertical":"bottom"}),
            json!({"op":"add_board","id":"detail","name":"Detail","x":1.25,"y":-3.5,"width":100.5,"height":80.25}),
            json!({"op":"set_board","id":"detail","locked":true}),
        ]).unwrap();
        for id in ["a", "b", "c"] {
            let bounds = doc.bounds(id).unwrap();
            close(bounds.x + bounds.width / 2.0, 35.5);
            close(bounds.y + bounds.height, 55.0);
        }
        doc.edit(&[json!({"op":"align","ids":["c"],"horizontal":"right","vertical":"top","board":"detail"})]).unwrap();
        let key = doc.bounds("c").unwrap();
        close(key.x + key.width, 101.75);
        close(key.y, -3.5);
        doc.edit(&[
            json!({"op":"align","ids":["a","c"],"horizontal":"right","vertical":"top","key":"c"}),
        ])
        .unwrap();
        let moved = doc.bounds("a").unwrap();
        close(moved.x + moved.width, 101.75);
        close(moved.y, -3.5);
        assert_eq!(doc.bounds("c").unwrap(), key);
    }

    #[test]
    fn line_gap_and_key_distributions_keep_expected_anchors() {
        let mut lines = sample();
        lines.edit(&[json!({"op":"distribute","ids":["c","a","b"],"horizontal":"right","vertical":"center"})]).unwrap();
        close(left(&lines, "a"), 2.5);
        close(left(&lines, "b"), 20.5);
        close(left(&lines, "c"), 60.5);
        let middle = lines.bounds("b").unwrap();
        close(middle.y + middle.height / 2.0, (8.0 + 52.5) / 2.0);

        let mut gaps = sample();
        gaps.edit(&[
            json!({"op":"distribute","ids":["b","c","a"],"horizontal":"gap","board":"main"}),
        ])
        .unwrap();
        close(left(&gaps, "a"), 0.0);
        close(left(&gaps, "b"), 71.0);
        close(left(&gaps, "c"), 152.0);

        let mut keyed = sample();
        keyed.edit(&[json!({"op":"distribute","ids":["b","c","a"],"horizontal":"gap","vertical":"bottom","key":"b","spacing":-2.5})]).unwrap();
        close(left(&keyed, "a"), 22.5);
        close(left(&keyed, "b"), 30.0);
        close(left(&keyed, "c"), 47.5);
        close(keyed.bounds("a").unwrap().y + 8.0, 28.5);
        close(keyed.bounds("c").unwrap().y + 5.0, 23.5);
    }

    #[test]
    fn keeps_board_outer_edges_and_ties_use_lexical_ids() {
        let mut doc = sample();
        doc.edit(&[
            json!({"op":"transform","id":"b","matrix":[1,0,0,1,-27.5,0]}),
            json!({"op":"distribute","ids":["b","c","a"],"horizontal":"left"}),
        ])
        .unwrap();
        close(left(&doc, "a"), 2.5);
        close(left(&doc, "b"), 31.5);
        close(left(&doc, "c"), 60.5);
        doc.edit(&[
            json!({"op":"distribute","ids":["a","b","c"],"horizontal":"center","board":"main"}),
        ])
        .unwrap();
        close(left(&doc, "a"), 0.0);
        close(left(&doc, "b"), 70.5);
        close(left(&doc, "c"), 152.0);
    }

    #[test]
    fn moves_children_across_transformed_parents_without_changing_other_state() {
        let mut doc = sample();
        doc.edit(&[
            rectangle("d", 9.0, 5.0, 2.0, 2.0),
            json!({"op":"group","id":"g","members":["a","b"]}),
            json!({"op":"group","id":"h","members":["c","d"]}),
            json!({"op":"transform","id":"g","matrix":[0,1,-1,0,20,30]}),
            json!({"op":"transform","id":"h","matrix":[-2,0,0,3,50,-10]}),
            json!({"op":"select","id":"a"}),
            json!({"op":"set_timeline","fps":12,"frames":10}),
            json!({"op":"set_key","id":"a","frame":5,"x":8}),
            json!({"op":"add_paragraph","id":"caption","text":"Layers"}),
        ])
        .unwrap();
        let before = doc.inspect();
        let key = doc.bounds("c").unwrap();
        doc.edit(&[json!({"op":"align","ids":["@selection","c"],"horizontal":"left","vertical":"top","key":"c"})]).unwrap();
        let moved = doc.bounds("a").unwrap();
        close(moved.x, key.x);
        close(moved.y, key.y);
        let mut after = doc.inspect();
        after["layers"][0]
            .as_object_mut()
            .unwrap()
            .remove("transform");
        assert_eq!(after, before);
        let reference = doc.bounds("h").unwrap();
        doc.edit(&[json!({"op":"align","ids":["g","h"],"horizontal":"center","key":"h"})])
            .unwrap();
        let group = doc.bounds("g").unwrap();
        close(
            group.x + group.width / 2.0,
            reference.x + reference.width / 2.0,
        );
    }

    #[test]
    fn rejects_invalid_requests_and_degenerate_motion_atomically() {
        let mut doc = sample();
        doc.edit(&[
            json!({"op":"group","id":"nested","members":["a","b"]}),
            json!({"op":"set","id":"b","locked":true}),
        ])
        .unwrap();
        let original = doc.inspect();
        for invalid in [
            json!({"op":"align","ids":["a","c"]}),
            json!({"op":"align","ids":["a","c"],"horizontal":"gap"}),
            json!({"op":"align","ids":["a","c"],"horizontal":"left","spacing":0}),
            json!({"op":"align","ids":["a","c"],"horizontal":"left","board":"main","key":"a"}),
            json!({"op":"align","ids":["nested","a"],"horizontal":"left"}),
            json!({"op":"align","ids":["nested","c"],"horizontal":"left"}),
            json!({"op":"align","ids":["b","c"],"horizontal":"left"}),
            json!({"op":"align","ids":["a","a"],"horizontal":"left"}),
            json!({"op":"align","ids":["a","x"],"horizontal":"left"}),
            json!({"op":"align","ids":["a","c"],"horizontal":"left","key":"b"}),
            json!({"op":"align","ids":["a","c"],"horizontal":"left","board":"missing"}),
            json!({"op":"align","ids":["a","c"],"horizontal":"top"}),
            json!({"op":"align","ids":["a","c"],"horizontal":"left","vertical":null}),
            json!({"op":"distribute","ids":["a","c"],"horizontal":"left"}),
            json!({"op":"distribute","ids":["a","c"],"horizontal":"left","key":"c"}),
        ] {
            assert!(
                doc.edit(&[
                    json!({"op":"align","ids":["a","c"],"horizontal":"left"}),
                    invalid.clone(),
                ])
                .is_err(),
                "{invalid}"
            );
            assert_eq!(doc.inspect(), original);
        }

        assert!(parent_offset(Matrix([1e-300, 0.0, 0.0, 1.0, 0.0, 0.0]), [1e20, 0.0]).is_err());
    }

    #[test]
    fn rejects_world_cancellation_without_rejecting_extreme_accurate_scales() {
        let mut doc = Document::new(320, 180).unwrap();
        doc.edit(&[
            rectangle("amber", 8.0, 112.0, 46.0, 21.0),
            rectangle("other", 15.0, 22.0, 7.0, 5.0),
            json!({"op":"group","id":"g","members":["amber","other"]}),
            json!({"op":"transform","id":"g","matrix":[1,1,1,1.0000000000000002,0,0]}),
        ])
        .unwrap();
        let before = doc.inspect();
        let error = doc
            .edit(&[json!({"op":"align","ids":["amber"],"horizontal":"center","board":"main"})])
            .unwrap_err();
        assert!(error.contains("translation loses precision"), "{error}");
        assert_eq!(doc.inspect(), before);

        let mut doc = sample();
        doc.edit(&[
            json!({"op":"group","id":"g","members":["a","b"]}),
            json!({"op":"transform","id":"g","matrix":[1e-180,0,0,1e180,0,0]}),
            json!({"op":"align","ids":["a"],"horizontal":"left","board":"main"}),
        ])
        .unwrap();
        close(left(&doc, "a"), 0.0);

        let mut doc = Document::new(160, 80).unwrap();
        doc.edit(&[
            rectangle("far", 1e18, 0.0, 512.0, 8.0),
            json!({"op":"add_board","id":"detail","name":"Detail","x":99.25,"y":0,"width":50,"height":50}),
        ]).unwrap();
        let before = doc.inspect();
        let error = doc
            .edit(&[json!({"op":"align","ids":["far"],"horizontal":"left","board":"detail"})])
            .unwrap_err();
        assert!(error.contains("translation loses precision"), "{error}");
        assert_eq!(doc.inspect(), before);
    }
}
