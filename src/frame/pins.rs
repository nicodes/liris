//! Apply saved absolute-item constraints after frame dimensions settle.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Document, Frame, Hierarchy, MAX_DIMENSION, MAX_WORK, Matrix, Node, near};
use crate::Shape;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ResizeRule {
    #[default]
    Fixed,
    Low,
    High,
    Center,
    Stretch,
    Scale,
}

impl ResizeRule {
    pub(super) fn is_fixed(&self) -> bool {
        *self == Self::Fixed
    }

    pub(super) fn changes_size(self) -> bool {
        matches!(self, Self::Stretch | Self::Scale)
    }

    fn apply(self, before: Axis, after: Axis, position: f64, size: f64) -> (f64, f64) {
        if before == after {
            return (position, size);
        }
        let translation = after.origin - before.origin;
        let change = after.size - before.size;
        match self {
            Self::Fixed => (position, size),
            Self::Low => (position + translation, size),
            Self::High => (position + (translation + change), size),
            Self::Center => (position + (translation + change / 2.0), size),
            Self::Stretch => (position + translation, size + change),
            Self::Scale => {
                let scale = after.size / before.size;
                (
                    after.origin + (position - before.origin) * scale,
                    size * scale,
                )
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Axis {
    origin: f64,
    size: f64,
}

fn bounds(frame: &Frame) -> [Axis; 2] {
    [
        Axis {
            origin: frame.x,
            size: frame.width,
        },
        Axis {
            origin: frame.y,
            size: frame.height,
        },
    ]
}

struct FrameBasis {
    bounds: [Axis; 2],
    items: BTreeMap<String, [ResizeRule; 2]>,
}

#[derive(Default)]
pub(crate) struct PinBasis(BTreeMap<String, FrameBasis>);

struct PinPlacement {
    layer: usize,
    position: [f64; 2],
    dimensions: [f64; 2],
    translation: [f64; 2],
}

impl Document {
    pub(crate) fn frame_pin_basis(&self) -> PinBasis {
        PinBasis(
            self.groups
                .iter()
                .filter_map(|group| {
                    let frame = group.frame.as_ref()?;
                    let items: BTreeMap<_, _> = group
                        .frame_items
                        .iter()
                        .filter(|(_, rule)| rule.has_resize_rules())
                        .map(|(id, rule)| (id.clone(), rule.resize_rules()))
                        .collect();
                    (!items.is_empty()).then(|| {
                        (
                            group.id.clone(),
                            FrameBasis {
                                bounds: bounds(frame),
                                items,
                            },
                        )
                    })
                })
                .collect(),
        )
    }

    pub(super) fn apply_resize_pins(
        &mut self,
        previous: PinBasis,
        work: &mut usize,
    ) -> Result<bool, String> {
        if previous.0.is_empty() {
            return Ok(false);
        }
        let hierarchy = Hierarchy::new(self)?;
        let replicas: std::collections::HashSet<_> = self.components.replica_nodes().collect();
        let mut planned = Vec::new();
        for group in &self.groups {
            let (Some(frame), Some(old)) = (group.frame.as_ref(), previous.0.get(&group.id)) else {
                continue;
            };
            let new = bounds(frame);
            if old.bounds == new {
                continue;
            }
            for (id, rule) in &group.frame_items {
                *work = work.saturating_add(1);
                if *work > MAX_WORK {
                    return Err("document exceeds the frame layout work limit".into());
                }
                let axes = rule.resize_rules();
                if old.items.get(id).copied() != Some(axes) {
                    continue;
                }
                let node = hierarchy.nodes[id.as_str()];
                let index = resize_target(self, node, axes)?;
                let layer = &self.layers[index];
                let [_, _, _, _, tx, ty] = layer.transform.unwrap_or(Matrix::IDENTITY).0;
                let prior = [layer.x + tx, layer.y + ty];
                let sizes = [layer.width, layer.height];
                let targets = std::array::from_fn::<_, 2, _>(|axis| {
                    axes[axis].apply(old.bounds[axis], new[axis], prior[axis], sizes[axis])
                });
                let position = targets.map(|(position, _)| position);
                let dimensions = targets.map(|(_, size)| size);
                if position == prior && dimensions == sizes {
                    continue;
                }
                if targets.iter().any(|&(position, size)| {
                    !(position.is_finite()
                        && size > 0.0
                        && size <= MAX_DIMENSION
                        && (position + size).is_finite()
                        && position + size > position)
                }) {
                    return Err(format!(
                        "frame {:?} resize would give pinned child {id:?} invalid bounds",
                        group.id
                    ));
                }
                hierarchy.unlocked(self, id)?;
                if replicas.contains(id.as_str()) {
                    return Err(format!(
                        "cannot resize a linked component child {id:?}; edit the main component or detach the instance"
                    ));
                }
                let translation = std::array::from_fn(|axis| position[axis] - prior[axis]);
                planned.push(PinPlacement {
                    layer: index,
                    position,
                    dimensions,
                    translation,
                });
            }
        }
        if planned.is_empty() {
            return Ok(false);
        }
        drop(replicas);
        drop(hierarchy);
        for pin in planned {
            let layer = &mut self.layers[pin.layer];
            [layer.width, layer.height] = pin.dimensions;
            let [x, y] = pin.translation;
            if x != 0.0 || y != 0.0 {
                self.transform_node(Node::Layer(pin.layer), Matrix([1.0, 0.0, 0.0, 1.0, x, y]))?;
            }
            let layer = &self.layers[pin.layer];
            layer.validate()?;
            let [_, _, _, _, x, y] = layer.transform.unwrap_or(Matrix::IDENTITY).0;
            if !near(layer.x + x, pin.position[0]) || !near(layer.y + y, pin.position[1]) {
                return Err(format!(
                    "pinned child {:?} loses precision in frame-local coordinates",
                    layer.id
                ));
            }
        }
        Ok(true)
    }
}

pub(super) fn resize_target(
    document: &Document,
    node: Node,
    axes: [ResizeRule; 2],
) -> Result<usize, String> {
    let Node::Layer(index) = node else {
        return Err(
            "frame resize rules require an ordinary layer directly inside the frame".into(),
        );
    };
    let layer = &document.layers[index];
    if layer.transform.unwrap_or(Matrix::IDENTITY).0[..4] != Matrix::IDENTITY.0[..4] {
        return Err(format!(
            "pinned child {:?} must use a translation-only transform",
            layer.id
        ));
    }
    if layer.instance.is_some()
        || layer.span.is_some()
        || !layer.keyframes.is_empty()
        || layer.adjustment.is_some()
        || layer.guide
    {
        return Err(format!(
            "pinned child {:?} must be ordinary static artwork",
            layer.id
        ));
    }
    if axes.into_iter().any(ResizeRule::changes_size)
        && !matches!(layer.kind, Shape::Rectangle | Shape::Ellipse)
    {
        return Err(format!(
            "stretch and scale require a rectangle or ellipse on pinned child {:?}",
            layer.id
        ));
    }
    Ok(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn rectangle(id: &str, x: f64, y: f64, width: f64, height: f64) -> Value {
        json!({"op":"create","id":id,"kind":"rectangle","x":x,"y":y,"width":width,"height":height})
    }

    fn local_box(doc: &Document, id: &str) -> [f64; 4] {
        let layer = &doc.layers[doc.layer_index(id).unwrap()];
        let [_, _, _, _, x, y] = layer.transform.unwrap_or(Matrix::IDENTITY).0;
        [layer.x + x, layer.y + y, layer.width, layer.height]
    }

    fn at(doc: &mut Document, id: &str, x: f64, y: f64) {
        let [old_x, old_y, ..] = local_box(doc, id);
        doc.edit(&[json!({"op":"transform","id":id,"matrix":[1,0,0,1,x-old_x,y-old_y]})])
            .unwrap();
    }

    fn frame(id: &str, x: f64, y: f64, w: f64, h: f64) -> Value {
        json!({"op":"set_frame","id":id,"x":x,"y":y,"width":w,"height":h})
    }

    #[test]
    fn responsive_absolute_axes_use_prior_local_bounds_and_final_frame_origin() {
        let mut doc = Document::new(320, 240).unwrap();
        doc.edit(&[
            rectangle("right", 80., 40., 25., 15.),
            rectangle("stretch", 35., 30., 70., 12.),
            rectangle("scale", 30., 56., 20., 15.),
            rectangle("fixed", 56., 80., 12., 8.),
            json!({"op":"group","id":"bench","members":["right","stretch","scale","fixed"]}),
            frame("bench", 20., 20., 100., 80.),
            json!({"op":"set_frame_item","id":"right","absolute":true,"resize_x":"high","resize_y":"center"}),
            json!({"op":"set_frame_item","id":"stretch","absolute":true,"resize_x":"stretch","resize_y":"low"}),
            json!({"op":"set_frame_item","id":"scale","absolute":true,"resize_x":"scale","resize_y":"scale"}),
            json!({"op":"set_frame_item","id":"fixed","absolute":true}),
        ]).unwrap();
        for (id, x, y) in [
            ("right", 80., 40.),
            ("stretch", 35., 30.),
            ("scale", 30., 56.),
            ("fixed", 56., 80.),
        ] {
            at(&mut doc, id, x, y);
        }
        let mut doc: Document = serde_json::from_slice(&serde_json::to_vec(&doc).unwrap()).unwrap();
        doc.edit(&[frame("bench", 37., 29., 180., 120.)]).unwrap();
        for (id, expected) in [
            ("right", [177., 69., 25., 15.]),
            ("stretch", [52., 39., 150., 12.]),
            ("scale", [55., 83., 36., 22.5]),
            ("fixed", [56., 80., 12., 8.]),
        ] {
            assert_eq!(local_box(&doc, id), expected, "{id}");
        }
        let before = serde_json::to_vec(&doc).unwrap();
        let error = doc
            .edit(&[frame("bench", 37., 29., 20., 120.)])
            .unwrap_err();
        assert!(
            error.contains("stretch") && error.contains("invalid bounds"),
            "{error}"
        );
        assert_eq!(serde_json::to_vec(&doc).unwrap(), before);
        doc.edit(&[json!({"op":"set","id":"right","locked":true})])
            .unwrap();
        let locked = serde_json::to_vec(&doc).unwrap();
        assert!(
            doc.edit(&[frame("bench", 37., 29., 160., 120.)])
                .unwrap_err()
                .contains("locked")
        );
        assert_eq!(serde_json::to_vec(&doc).unwrap(), locked);
    }

    #[test]
    fn pinned_badge_follows_a_nested_frame_that_fills_its_parent_grid() {
        let mut doc = Document::new(360, 240).unwrap();
        doc.edit(&[
            rectangle("badge", 46., 38., 12., 10.),
            rectangle("content", 20., 20., 24., 18.),
            rectangle("outside", 5., 5., 8., 8.),
            json!({"op":"group","id":"nested","members":["badge","content"]}),
            frame("nested", 20., 20., 100., 70.),
            json!({"op":"set_frame_item","id":"badge","absolute":true,"resize_x":"high"}),
        ])
        .unwrap();
        at(&mut doc, "badge", 46., 38.);
        doc.edit(&[
            json!({"op":"group","id":"outer","members":["nested","outside"]}),
            json!({"op":"set_frame","id":"outer","x":0,"y":0,"width":150,"height":100,"direction":"grid",
                "columns":1,"rows":1,"column_tracks":["1fr"],"row_tracks":["1fr"],"padding":[10,10,10,10]}),
            json!({"op":"set_frame_item","id":"outside","absolute":true}),
            json!({"op":"set_frame_item","id":"nested","fill_width":true}),
        ]).unwrap();
        let before = local_box(&doc, "badge");
        let width = |doc: &Document| {
            doc.groups
                .iter()
                .find(|group| group.id == "nested")
                .unwrap()
                .frame
                .as_ref()
                .unwrap()
                .width
        };
        assert_eq!(width(&doc), 130.);
        doc.edit(&[json!({"op":"set_frame","id":"outer","x":0,"y":0,"width":210,"height":100,"direction":"grid",
            "columns":1,"rows":1,"column_tracks":["1fr"],"row_tracks":["1fr"],"padding":[10,10,10,10]})]).unwrap();
        assert_eq!(width(&doc), 190.);
        assert_eq!(
            local_box(&doc, "badge"),
            [before[0] + 60., before[1], before[2], before[3]]
        );
        assert!(
            doc.edit(
                &[json!({"op":"set_frame_item","id":"nested","absolute":true,
            "resize_x":"high"})]
            )
            .unwrap_err()
            .contains("directly")
        );
    }

    #[test]
    fn rejects_fill_and_shape_conflicts_and_exchanges_pins_as_current_geometry() {
        let mut doc = Document::new(320, 240).unwrap();
        doc.edit(&[
            rectangle("box", 20., 20., 30., 15.),
            json!({"op":"create","id":"path","kind":"path","d":"M0 0 L10 0 L0 10 Z",
                "x":60,"y":20,"width":10,"height":10}),
            json!({"op":"group","id":"bench","members":["box","path"]}),
            frame("bench", 20., 20., 120., 80.),
        ])
        .unwrap();
        let previous = serde_json::to_vec(&doc).unwrap();
        for rule in [
            json!({"op":"set_frame_item","id":"box","resize_x":"low"}),
            json!({"op":"set_frame_item","id":"box","absolute":true,"fill_width":true,"resize_x":"stretch"}),
            json!({"op":"set_frame_item","id":"path","absolute":true,"resize_x":"scale"}),
        ] {
            assert!(doc.edit(&[rule]).is_err());
            assert_eq!(serde_json::to_vec(&doc).unwrap(), previous);
        }
        doc.edit(&[json!({"op":"set_frame_item","id":"path","absolute":true,"resize_x":"high"})])
            .unwrap();
        assert!(doc.export_penpot(false).is_err());
    }
}
