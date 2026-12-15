use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::CSS_PX_PER_MM;

pub(super) const MAX_RULES: usize = 128;
const MAX_OFFSET_MM: f64 = 100.0;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum WrapMode {
    Off,
    Bounds,
    Jump,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum WrapSide {
    #[default]
    Both,
    Left,
    Right,
    Largest,
    TowardSpine,
    AwayFromSpine,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WrapRule {
    pub(super) mode: WrapMode,
    #[serde(default)]
    pub(super) side: WrapSide,
    #[serde(default)]
    pub(super) offsets_mm: [f64; 4],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) apply_to_inherited: bool,
}

impl WrapRule {
    pub(super) fn validate(self) -> Result<(), String> {
        if self
            .offsets_mm
            .iter()
            .any(|amount| !(-MAX_OFFSET_MM..=MAX_OFFSET_MM).contains(amount))
        {
            return Err("text wrap offsets must be between -100 and 100 mm".into());
        }
        if self.mode != WrapMode::Bounds && self.side != WrapSide::Both {
            return Err("choose a wrap side only when using bounding-box wrap".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Obstacle {
    mode: WrapMode,
    side: WrapSide,
    min: [f64; 2],
    max: [f64; 2],
}

impl Obstacle {
    pub(super) fn new(
        mut rule: WrapRule,
        side: super::Side,
        origin: [f64; 2],
        extent: crate::bounds::Extent,
    ) -> Option<Self> {
        if rule.mode == WrapMode::Off {
            return None;
        }
        rule.side = match (rule.side, side) {
            (WrapSide::TowardSpine, super::Side::Right)
            | (WrapSide::AwayFromSpine, super::Side::Left) => WrapSide::Left,
            (WrapSide::TowardSpine, super::Side::Left)
            | (WrapSide::AwayFromSpine, super::Side::Right) => WrapSide::Right,
            (side, _) => side,
        };
        let [top, left, bottom, right] = rule.offsets_mm.map(|mm| mm * CSS_PX_PER_MM);
        let min = [
            extent.min[0] - origin[0] - left,
            extent.min[1] - origin[1] - top,
        ];
        let max = [
            extent.max[0] - origin[0] + right,
            extent.max[1] - origin[1] + bottom,
        ];
        (min[0] < max[0] && min[1] < max[1]).then_some(Self {
            mode: rule.mode,
            side: rule.side,
            min,
            max,
        })
    }

    fn blocked(self, horizontal: [f64; 2], vertical: [f64; 2]) -> Option<[f64; 2]> {
        let [left, right] = horizontal;
        if self.min[1] >= vertical[1]
            || self.max[1] <= vertical[0]
            || self.min[0] >= right
            || self.max[0] <= left
        {
            return None;
        }
        if self.mode == WrapMode::Jump {
            return Some(horizontal);
        }
        let mut side = self.side;
        if side == WrapSide::Largest {
            side = if self.min[0] - left >= right - self.max[0] {
                WrapSide::Left
            } else {
                WrapSide::Right
            };
        }
        Some(match side {
            WrapSide::Both => [self.min[0].max(left), self.max[0].min(right)],
            WrapSide::Left => [self.min[0].max(left), right],
            WrapSide::Right => [left, self.max[0].min(right)],
            _ => unreachable!("wrap sides are resolved against the page and frame"),
        })
    }
}

#[derive(Debug, PartialEq)]
pub(super) struct PlacedObstacle {
    object: String,
    source: String,
    obstacle: Obstacle,
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct WrapGeometry(BTreeMap<String, Vec<PlacedObstacle>>);

impl WrapGeometry {
    pub(super) fn add(&mut self, page: &str, object: &str, source: &str, obstacle: Obstacle) {
        self.0
            .entry(page.to_owned())
            .or_default()
            .push(PlacedObstacle {
                object: object.to_owned(),
                source: source.to_owned(),
                obstacle,
            });
    }

    pub(super) fn for_page(&self, page: &str) -> &[PlacedObstacle] {
        self.0.get(page).map(Vec::as_slice).unwrap_or_default()
    }

    pub(super) fn report(&self) -> Value {
        json!(self.0.iter().map(|(page, items)| (page, items.iter().map(|item| {
            let [left,top] = item.obstacle.min;
            let [right,bottom] = item.obstacle.max;
            json!({
                "object":item.object,"rule_source":item.source,"mode":item.obstacle.mode,"side":item.obstacle.side,
                "rect_mm":[left/CSS_PX_PER_MM,top/CSS_PX_PER_MM,(right-left)/CSS_PX_PER_MM,(bottom-top)/CSS_PX_PER_MM]
            })
        }).collect::<Vec<_>>())).collect::<BTreeMap<_,_>>())
    }
}

pub(super) fn row_intervals(
    obstacles: &[PlacedObstacle],
    horizontal: [f64; 2],
    vertical: [f64; 2],
    blocked: &mut Vec<[f64; 2]>,
    available: &mut Vec<[f64; 2]>,
) {
    blocked.clear();
    available.clear();
    blocked.extend(
        obstacles
            .iter()
            .filter_map(|obstacle| obstacle.obstacle.blocked(horizontal, vertical)),
    );
    blocked.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
    let [mut cursor, right] = horizontal;
    for &[left, end] in blocked.iter() {
        if left > cursor {
            available.push([cursor, left]);
        }
        cursor = cursor.max(end);
    }
    if cursor < right {
        available.push([cursor, right]);
    }
}

#[cfg(test)]
mod tests {
    use crate::Document;
    use serde_json::json;

    #[test]
    fn canvas_publication_wrap_cache_is_keyed_by_live_geometry() {
        let mut document = Document::new_sized(100.0, 100.0).unwrap();
        document
            .edit(&[json!({"op":"publication","edit":{
                "action":"start","width_mm":100,"height_mm":120
            }})])
            .unwrap();
        let publication = document.publication_info().unwrap();
        let board = &publication["pages"][0]["board"];
        let x = board["x"].as_f64().unwrap();
        let y = board["y"].as_f64().unwrap();
        document.edit(&[
            json!({"op":"create","id":"rect","kind":"rectangle","x":x+40.0,"y":y+40.0,"width":240,"height":150}),
            json!({"op":"publication","edit":{"action":"set_text_wrap","id":"rect","rule":{"mode":"jump"}}}),
            json!({"op":"story","edit":{"action":"add_story","id":"story","name":"Story","text":"Morning mist over the harbor. A quiet ferry."}}),
            json!({"op":"story","edit":{"action":"add_frame","id":"first","name":"Opening","page":"page-1","story":"story",
                "rect":{"x_mm":12,"y_mm":12,"width_mm":62,"height_mm":28}}}),
        ]).unwrap();
        let mut moved = document.clone();
        moved
            .edit(&[json!({"op":"move","id":"rect","x":x+40.0,"y":y+350.0})])
            .unwrap();
        for _ in 0..3 {
            let blocked = document.publication_stories().unwrap();
            let clear = moved.publication_stories().unwrap();
            assert_eq!(blocked["frames"][0]["visible_text"], "");
            assert!(blocked["frames"][0]["blocked_rows"].as_u64().unwrap() > 0);
            assert_eq!(
                clear["frames"][0]["visible_text"],
                "Morning mist over the harbor. A quiet ferry."
            );
        }
    }
}
