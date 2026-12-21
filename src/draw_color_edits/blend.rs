//! Ordinal interpolation of literal fill colors.

use serde::{Deserialize, Serialize};

pub(super) mod expansion;

use super::{ColorRow, format_rgb, parse_rgb};
use crate::{
    Document,
    bounds::{node_extent, parent_transform},
    groups::Hierarchy,
};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Direction {
    FrontToBack,
    Horizontal,
    Vertical,
}

#[derive(Serialize)]
pub(super) struct Order {
    direction: Direction,
    /// Ordered list includes the two unchanged endpoint objects.
    ordered: Vec<Position>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
}

impl Order {
    pub(super) fn reason(&self) -> Option<&'static str> {
        self.reason
    }
}

#[derive(Serialize)]
struct Position {
    id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    coordinate: Option<f64>,
}

pub(super) fn review(
    document: &Document,
    tree: &Hierarchy<'_>,
    direction: Direction,
    rows: &mut [ColorRow],
) -> Result<Order, String> {
    let mut eligible = Vec::new();
    for (row_index, row) in rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.before.is_some())
    {
        let layer_index = document.layer_index(&row.id)?;
        let coordinate = match direction {
            Direction::FrontToBack => None,
            Direction::Horizontal | Direction::Vertical => {
                let parent = parent_transform(document, tree, &row.id)?;
                let bounds = node_extent(document, tree, tree.nodes[row.id.as_str()], parent)?;
                let axis = usize::from(matches!(direction, Direction::Vertical));
                Some(bounds.min[axis].midpoint(bounds.max[axis]))
            }
        };
        eligible.push((row_index, layer_index, coordinate));
    }
    // Draw's leaf list is the paint stack from back to front.
    eligible.sort_by(
        |&(_, left, left_coordinate), &(_, right, right_coordinate)| match (
            left_coordinate,
            right_coordinate,
        ) {
            (Some(a), Some(b)) if a != b => a.total_cmp(&b),
            (Some(_), Some(_)) => left.cmp(&right),
            _ => right.cmp(&left),
        },
    );
    let ordered = eligible
        .iter()
        .map(|&(index, _, coordinate)| Position {
            id: rows[index].id.clone(),
            coordinate,
        })
        .collect();
    let reason = if eligible.len() < 3 {
        Some("Choose at least three supported objects with solid fills")
    } else {
        let first = eligible[0].0;
        let last = eligible[eligible.len() - 1].0;
        let endpoint = |index: usize| {
            parse_rgb(
                rows[index]
                    .before
                    .as_deref()
                    .expect("verified eligible paint"),
            )
        };
        let a = endpoint(first);
        let b = endpoint(last);
        let intervals = eligible.len() - 1;
        for (rank, &(index, _, _)) in eligible.iter().enumerate().skip(1).take(intervals - 1) {
            let color = std::array::from_fn(|channel| {
                ((usize::from(a[channel]) * (intervals - rank)
                    + usize::from(b[channel]) * rank
                    + intervals / 2)
                    / intervals) as u8
            });
            let row = &mut rows[index];
            if row
                .before
                .as_deref()
                .is_some_and(|paint| parse_rgb(paint) != color)
            {
                row.after = Some(format_rgb(color));
                row.status = "changed";
            }
        }
        None
    };
    Ok(Order {
        direction,
        ordered,
        reason,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scene() -> Document {
        let mut doc = Document::new(160, 90).unwrap();
        let changes = [
            ("wide", 3, 60, "#2072ac", false),
            ("narrow", 11, 8, "#cc9060", false),
            ("mid", 65, 12, "#69b550", false),
            ("spare", 83, 10, "#333", true),
            ("last", 96, 10, "#ec60a0", false),
        ]
        .into_iter()
        .map(|(id, x, width, fill, locked)| {
            json!({"op":"create","kind":"rectangle","id":id,
            "x":x,"y":10,"width":width,"height":15,"fill":fill,"stroke":"#123456",
            "stroke_width":2,"opacity":0.75,"locked":locked})
        })
        .collect::<Vec<_>>();
        doc.edit(&changes).unwrap();
        doc
    }

    fn request(ids: &[&str], direction: &str) -> serde_json::Value {
        json!({"op":"edit_draw_colors","edit":{"ids":ids,"fill":true,"stroke":false,
            "operation":{"kind":"blend","direction":direction}}})
    }

    #[test]
    fn horizontal_centers_rank_unequally_spaced_layers_and_preserve_endpoints() {
        let mut doc = scene();
        let original = doc.inspect();
        let change = request(&["last", "spare", "wide", "mid", "narrow"], "horizontal");
        let review = doc.preview_edit(change.clone()).unwrap();
        assert_eq!(review["changed_paints"], 2);
        assert_eq!(
            review["blend"]["ordered"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["narrow", "wide", "mid", "last"]
        );
        assert_eq!(review["rows"][1]["status"], "locked");
        assert_eq!(review["rows"][2]["after"], "#d78075");
        assert_eq!(review["rows"][3]["after"], "#e1708b");
        assert_eq!(doc.inspect(), original);
        doc.edit(&[change]).unwrap();
        for index in [1, 3, 4] {
            assert_eq!(doc.inspect()["layers"][index], original["layers"][index]);
        }
        assert_eq!(doc.layers[0].stroke, "#123456");
        assert_eq!(doc.layers[0].opacity, 0.75);
    }

    #[test]
    fn uses_stack_direction_and_refuses_two_eligible_fills() {
        let doc = scene();
        let review = doc
            .preview_edit(request(&["wide", "last", "mid", "narrow"], "front-to-back"))
            .unwrap();
        assert_eq!(review["blend"]["ordered"][0]["id"], "last");
        assert_eq!(review["blend"]["ordered"][3]["id"], "wide");
        let mut changed = doc.clone();
        let insufficient = request(&["narrow", "spare", "last"], "vertical");
        let review = doc.preview_edit(insufficient.clone()).unwrap();
        assert_eq!(review["changed_paints"], 0);
        assert_eq!(review["blend"]["ordered"].as_array().unwrap().len(), 2);
        assert!(
            changed
                .edit(&[insufficient])
                .unwrap_err()
                .to_string()
                .contains("at least three")
        );
        assert_eq!(changed.inspect(), doc.inspect());
    }
}
