use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{
    Deck, Document, Slide,
    artwork::{HEIGHT, WIDTH},
    media::{FRAME_COUNT, validate_bounds},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SlideArrangeTarget {
    Slide,
    Selection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SlideAlignEdge {
    Left,
    Right,
    Center,
    Top,
    Bottom,
    Middle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SlideDistributeAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum SlideArrangement {
    Align { edge: SlideAlignEdge },
    Distribute { axis: SlideDistributeAxis },
}

#[derive(Debug, Serialize)]
pub struct SlideArrangementPlan {
    pub slide: String,
    pub operation: SlideArrangement,
    pub requested_target: SlideArrangeTarget,
    pub effective_target: SlideArrangeTarget,
    pub target_bounds: [f64; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    pub changed: usize,
    pub objects: Vec<SlideArrangementObject>,
}

#[derive(Debug, Serialize)]
pub struct SlideArrangementObject {
    pub id: String,
    pub before: [f64; 4],
    pub after: [f64; 4],
}

impl Document {
    pub fn preview_slide_arrangement(
        &self,
        slide: &str,
        ids: &[String],
        operation: SlideArrangement,
        target: SlideArrangeTarget,
    ) -> Result<SlideArrangementPlan, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let (plan, _) = plan(deck, slide, ids, operation, target)?;
        Ok(plan)
    }

    pub(crate) fn apply_slide_arrangement(
        &mut self,
        slide: &str,
        ids: &[String],
        operation: SlideArrangement,
        target: SlideArrangeTarget,
    ) -> Result<(), String> {
        let deck = self.deck_mut()?;
        let (plan, indices) = plan(deck, slide, ids, operation, target)?;
        if plan.changed == 0 {
            return Err("Selected objects already have the proposed layout".into());
        }
        let slide_index = deck.index(slide)?;
        let objects = &mut deck.slides[slide_index].objects;
        for (index, item) in indices.into_iter().zip(plan.objects) {
            objects[index].bounds = item.after.map(|coordinate| coordinate as f32);
        }
        Ok(())
    }
}

fn plan(
    deck: &Deck,
    id: &str,
    ids: &[String],
    operation: SlideArrangement,
    target: SlideArrangeTarget,
) -> Result<(SlideArrangementPlan, Vec<usize>), String> {
    let slide = &deck.slides[deck.index(id)?];
    if !(1..=FRAME_COUNT).contains(&ids.len()) {
        return Err(format!("Select 1 to {FRAME_COUNT} objects from this slide"));
    }
    let mut seen = HashSet::new();
    let indices = ids
        .iter()
        .map(|id| {
            if !seen.insert(id) {
                return Err(format!("Duplicate slide object {id:?}"));
            }
            slide
                .objects
                .iter()
                .position(|object| &object.id == id)
                .ok_or_else(|| format!("Unknown editable object {id:?} on this slide"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut objects: Vec<_> = indices
        .iter()
        .map(|&index| {
            let object = &slide.objects[index];
            let bounds = object.bounds.map(f64::from);
            SlideArrangementObject {
                id: object.id.clone(),
                before: bounds,
                after: bounds,
            }
        })
        .collect();

    let effective_target =
        if matches!(operation, SlideArrangement::Distribute { .. }) && ids.len() < 3 {
            SlideArrangeTarget::Slide
        } else {
            target
        };
    let target_bounds = match effective_target {
        SlideArrangeTarget::Slide => [0.0, 0.0, f64::from(WIDTH), f64::from(HEIGHT)],
        SlideArrangeTarget::Selection => selection_bounds(slide, &indices),
    };
    let axis = match operation {
        SlideArrangement::Align {
            edge: SlideAlignEdge::Left | SlideAlignEdge::Right | SlideAlignEdge::Center,
        }
        | SlideArrangement::Distribute {
            axis: SlideDistributeAxis::Horizontal,
        } => 0,
        _ => 1,
    };
    let extent = axis + 2;
    let mut gap = None;
    match operation {
        SlideArrangement::Align { edge } => {
            let factor = match edge {
                SlideAlignEdge::Left | SlideAlignEdge::Top => 0.0,
                SlideAlignEdge::Right | SlideAlignEdge::Bottom => 1.0,
                SlideAlignEdge::Center | SlideAlignEdge::Middle => 0.5,
            };
            for object in &mut objects {
                object.after[axis] =
                    target_bounds[axis] + factor * (target_bounds[extent] - object.before[extent]);
            }
        }
        SlideArrangement::Distribute { .. } if objects.len() == 1 => {
            objects[0].after[axis] =
                target_bounds[axis] + (target_bounds[extent] - objects[0].before[extent]) / 2.0;
        }
        SlideArrangement::Distribute { .. } => {
            let mut order: Vec<_> = (0..objects.len()).collect();
            order.sort_by(|&a, &b| {
                objects[a].before[axis]
                    .partial_cmp(&objects[b].before[axis])
                    .expect("validated slide bounds")
            });
            let occupied: f64 = objects.iter().map(|object| object.before[extent]).sum();
            let spacing = (target_bounds[extent] - occupied) / (objects.len() - 1) as f64;
            let mut position = target_bounds[axis];
            for index in order {
                objects[index].after[axis] = position;
                position += objects[index].before[extent] + spacing;
            }
            gap = Some(spacing);
        }
    }
    for object in &mut objects {
        let actual = object.after.map(|coordinate| coordinate as f32);
        validate_bounds(actual)?;
        object.after = actual.map(f64::from);
    }
    let changed = objects
        .iter()
        .filter(|object| object.before != object.after)
        .count();
    Ok((
        SlideArrangementPlan {
            slide: id.into(),
            operation,
            requested_target: target,
            effective_target,
            target_bounds,
            gap,
            changed,
            objects,
        },
        indices,
    ))
}

fn selection_bounds(slide: &Slide, indices: &[usize]) -> [f64; 4] {
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for &index in indices {
        let [x, y, width, height] = slide.objects[index].bounds.map(f64::from);
        low[0] = low[0].min(x);
        low[1] = low[1].min(y);
        high[0] = high[0].max(x + width);
        high[1] = high[1].max(y + height);
    }
    [low[0], low[1], high[0] - low[0], high[1] - low[1]]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::SlideImageFormat;
    use crate::docs::slides::media::{Content, Object};

    const BOUNDS: [[f32; 4]; 3] = [
        [54.0, 35.0, 46.0, 22.0],
        [105.0, 66.0, 82.0, 44.0],
        [312.0, 191.0, 19.0, 32.0],
    ];
    const HORIZONTAL: SlideArrangement = SlideArrangement::Distribute {
        axis: SlideDistributeAxis::Horizontal,
    };

    fn fixture() -> (Document, Vec<String>) {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[json!({"op":"add_slide","id":"layout","layout":"title-only","title":"Signal"})])
            .unwrap();
        let ids: Vec<_> = ["first", "second", "third"].map(str::to_owned).into();
        let objects = ids
            .iter()
            .zip(BOUNDS)
            .zip(["#bb0a30", "#4082c5", "#37815d"])
            .map(|((id, bounds), color)| Object {
                id: id.clone(),
                name: id.clone(),
                bounds,
                content: Content::Rectangle { fill: color.into() },
            })
            .collect();
        doc.deck_mut().unwrap().slides[0].objects = objects;
        doc.edit(&[json!({"op":"set_slide_playback","id":"layout","playback":{
            "effects":[{"object":"first","kind":"fade-in","start":"on-click","duration_ms":360}]}
        })]).unwrap();
        (doc, ids)
    }

    #[test]
    fn exact_edge_layout_keeps_saved_animation_and_matches_direct_renderer() {
        let (mut doc, ids) = fixture();
        let saved = doc.slides(false);
        let before = doc
            .render_slide("layout", 1, SlideImageFormat::Png)
            .unwrap();
        let plan = doc
            .preview_slide_arrangement("layout", &ids, HORIZONTAL, SlideArrangeTarget::Selection)
            .unwrap();
        assert_eq!(doc.slides(false), saved);
        assert_eq!(plan.target_bounds, [54.0, 35.0, 277.0, 188.0]);
        assert_eq!(plan.changed, 1);
        assert_eq!(plan.gap, Some(65.0));
        assert_eq!(plan.objects[1].after, [165.0, 66.0, 82.0, 44.0]);

        let mut control = doc.clone();
        control.deck_mut().unwrap().slides[0].objects[1].bounds[0] = 165.0;
        let expected = control
            .render_slide("layout", 1, SlideImageFormat::Png)
            .unwrap();
        doc.apply_slide_arrangement("layout", &ids, HORIZONTAL, SlideArrangeTarget::Selection)
            .unwrap();
        assert_eq!(doc.slides(false), control.slides(false));
        assert_eq!(
            doc.slides(false)["slides"][0]["playback"],
            saved["slides"][0]["playback"]
        );
        assert_eq!(
            doc.render_slide("layout", 1, SlideImageFormat::Png)
                .unwrap(),
            expected
        );
        assert_ne!(before, expected);
        assert!(
            doc.apply_slide_arrangement("layout", &ids, HORIZONTAL, SlideArrangeTarget::Selection)
                .is_err()
        );
    }

    #[test]
    fn distribution_ties_follow_input_order_and_short_selections_use_slide() {
        let (mut doc, ids) = fixture();
        doc.deck_mut().unwrap().slides[0].objects[1].bounds[0] = BOUNDS[0][0];
        let reversed = [ids[1].clone(), ids[0].clone(), ids[2].clone()];
        let plan = doc
            .preview_slide_arrangement(
                "layout",
                &reversed,
                HORIZONTAL,
                SlideArrangeTarget::Selection,
            )
            .unwrap();
        assert_eq!(plan.objects[0].after[0], 54.0);
        assert_eq!(plan.objects[1].after[0], 201.0);
        let pair = doc
            .preview_slide_arrangement(
                "layout",
                &ids[..2],
                HORIZONTAL,
                SlideArrangeTarget::Selection,
            )
            .unwrap();
        assert_eq!(pair.effective_target, SlideArrangeTarget::Slide);
        assert_eq!(pair.objects[0].after[0], 0.0);
        assert_eq!(pair.objects[1].after[0], 878.0);
        assert!(
            doc.preview_slide_arrangement(
                "layout",
                &[ids[0].clone(), ids[0].clone()],
                HORIZONTAL,
                SlideArrangeTarget::Slide
            )
            .is_err()
        );
    }
}
