//! One mesh that bends all members of a group.

use kurbo::{Affine, BezPath, Rect, Shape as _};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Area, Envelope, EnvelopeEdit, bend_path, check_source, path_bounds, unbendable};
use crate::{
    Document, Layer, Matrix, PathData, Shape,
    groups::{Hierarchy, Node},
};

/// The mesh of a group. Its unit is the box around the members when the envelope
/// was made, so other words or members fill the same bent area.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GroupEnvelope {
    area: Area,
    mesh: Envelope,
}

/// One layer below the group.
struct Member {
    index: usize,
    /// From the coordinates of its path data to those inside the group.
    place: Affine,
    path: BezPath,
}

impl Member {
    fn read(layer: &Layer, index: usize, parent: Matrix) -> Result<Self, String> {
        let matrix = layer.stroke_geometry_matrix(parent)?;
        let mut place = Affine::new(matrix.0);
        if !matches!(layer.kind, Shape::Path) {
            place *= Affine::translate((layer.x, layer.y));
        }
        if place.determinant().abs() < 1e-12 {
            return Err(format!("layer {:?} has no area to bend", layer.id));
        }
        Ok(Self {
            index,
            place,
            path: layer.fixed_stroke_path(parent)?,
        })
    }
}

impl Document {
    pub(super) fn has_group_envelopes(&self) -> bool {
        self.groups.iter().any(|group| group.envelope.is_some())
    }

    pub(super) fn group_with_id(&self, id: &str) -> Option<usize> {
        // A shape with content bends as a whole, unless only its outline was bent before.
        let bent = |layer: &crate::Layer| layer.id == id && layer.envelope.is_some();
        if self.layers.iter().any(bent) {
            return None;
        }
        let id = self.whole_id(id);
        self.groups.iter().position(|group| group.id == id)
    }

    /// The document with its bent members, if a group has an envelope.
    pub(crate) fn with_bent_groups(&self) -> Result<Option<Self>, String> {
        if !self.has_group_envelopes() {
            return Ok(None);
        }
        self.project_envelopes().map(Some)
    }

    pub(super) fn validate_group_envelopes(&self) -> Result<(), String> {
        if !self.has_group_envelopes() {
            return Ok(());
        }
        for group in &self.groups {
            let Some(GroupEnvelope { area, mesh }) = &group.envelope else {
                continue;
            };
            if ![area.x, area.y].into_iter().all(super::bounded)
                || ![area.width, area.height]
                    .into_iter()
                    .all(|side| super::bounded(side) && side > 1e-8)
            {
                return Err(format!("group {:?} has an invalid envelope area", group.id));
            }
            mesh.validate(*area)?;
        }
        self.project_envelopes().map(drop)
    }

    /// Bends the members of each group, from the innermost group outward.
    pub(super) fn project_group_envelopes(&mut self) -> Result<(), String> {
        let mut order = Vec::new();
        if self.has_group_envelopes() {
            let hierarchy = Hierarchy::new(self)?;
            for (index, group) in self.groups.iter().enumerate() {
                if group.envelope.is_some() {
                    let mut depth = 0;
                    let mut child = group.id.as_str();
                    while let Some(&parent) = hierarchy.parents.get(child) {
                        depth += 1;
                        child = &self.groups[parent].id;
                    }
                    order.push((depth, index));
                }
            }
        }
        order.sort_by_key(|(depth, _)| std::cmp::Reverse(*depth));
        for (_, index) in order {
            self.bend_group(index)?;
        }
        Ok(())
    }

    fn bend_group(&mut self, index: usize) -> Result<(), String> {
        let members = self.bent_members(index)?;
        let Some(GroupEnvelope { area, mesh }) = self.groups[index].envelope.take() else {
            return Ok(());
        };
        let bounds = content_bounds(&members, area)?;
        let warp = mesh.warp()?;
        for member in members {
            let layer = &mut self.layers[member.index];
            let source = area.enter() * member.path;
            let bent = bend_path(&warp, &source, bounds, area, layer.stroke == "none")?;
            let path = member.place.inverse() * area.leave() * bent;
            layer.detach_points();
            layer.typography = None;
            if !matches!(layer.kind, Shape::Path) {
                layer.kind = Shape::Path;
                (layer.view_width, layer.view_height) = (Some(layer.width), Some(layer.height));
            }
            layer.d = Some(PathData::try_from(path.to_svg())?);
        }
        Ok(())
    }

    /// Each layer below a group, or the reason why an envelope cannot bend it.
    fn bent_members(&self, index: usize) -> Result<Vec<Member>, String> {
        let hierarchy = Hierarchy::new(self)?;
        let mut members = Vec::new();
        let mut open = vec![(Node::Group(index), Matrix::IDENTITY)];
        let mut segments = 0;
        while let Some((node, parent)) = open.pop() {
            let id = match node {
                Node::Layer(index) => &self.layers[index].id,
                Node::Group(index) => &self.groups[index].id,
            };
            let refuse = |reason: &str| Err(format!("envelope: {id:?} {reason}"));
            if self.component_incompatible_compound_node(id) {
                return refuse("belongs to a live compound; expand the compound first");
            }
            match node {
                Node::Group(inner) => {
                    let group = &self.groups[inner];
                    if group.object_blend.is_some() {
                        return refuse("is an object blend; expand the blend first");
                    }
                    if group.frame.is_some() {
                        return refuse("is a frame; put its artwork in an ordinary group");
                    }
                    if inner != index && !group.keyframes.is_empty() {
                        return refuse("is animated; animate the group around it instead");
                    }
                    let place = if inner == index {
                        parent
                    } else {
                        parent.compose(group.transform)?
                    };
                    for member in &group.members {
                        open.push((hierarchy.nodes[member.as_str()], place));
                    }
                }
                Node::Layer(index) => {
                    let layer = &self.layers[index];
                    if layer.guide {
                        continue;
                    }
                    // A shape that only clips the others needs no paint.
                    let mask = self
                        .groups
                        .iter()
                        .any(|group| group.clip.as_deref() == Some(id.as_str()));
                    if let Some(reason) = unbendable(layer)
                        && !(mask && reason.contains("no fill"))
                    {
                        return refuse(reason);
                    }
                    let member = Member::read(layer, index, parent)?;
                    segments += member.path.elements().len();
                    check_source(segments)?;
                    members.push(member);
                }
            }
        }
        Ok(members)
    }

    pub(super) fn edit_group_envelope(
        &mut self,
        index: usize,
        edit: EnvelopeEdit,
    ) -> Result<(), String> {
        let id = self.groups[index].id.clone();
        Hierarchy::new(self)?.unlocked(self, &id)?;
        let missing = || format!("group {id:?} has no Draw envelope");
        match edit {
            EnvelopeEdit::Create {
                rows,
                columns,
                bend,
                ..
            } => {
                if self.groups[index].envelope.is_some() {
                    return Err(format!("group {id:?} already has a Draw envelope"));
                }
                // Envelopes inside the group bend first.
                let members = self.project_envelopes()?.bent_members(index)?;
                let whole = members
                    .iter()
                    .map(|member| member.path.bounding_box())
                    .reduce(|all, next| all.union(next))
                    .ok_or_else(|| format!("group {id:?} has nothing to bend"))?;
                let area = Area {
                    x: whole.x0,
                    y: whole.y0,
                    width: whole.width(),
                    height: whole.height(),
                };
                let bounds = content_bounds(&members, area)?;
                let mut mesh = Envelope::new(rows, columns, bounds)?;
                mesh.bend(bend, bounds, area)?;
                self.groups[index].envelope = Some(GroupEnvelope { area, mesh });
            }
            EnvelopeEdit::Release { outline, .. } => {
                if outline.is_some() {
                    return Err("an envelope on a group is released without an outline".into());
                }
                self.groups[index].envelope.take().ok_or_else(missing)?;
            }
            EnvelopeEdit::Expand { .. } => {
                self.groups[index].envelope.as_ref().ok_or_else(missing)?;
                let hierarchy = Hierarchy::new(self)?;
                let mut open = self.groups[index].members.clone();
                while let Some(member) = open.pop() {
                    let live = match hierarchy.nodes[member.as_str()] {
                        Node::Layer(index) => self.layers[index].envelope.is_some(),
                        Node::Group(index) => {
                            open.extend(self.groups[index].members.iter().cloned());
                            self.groups[index].envelope.is_some()
                        }
                    };
                    if live {
                        return Err(format!("expand the envelope of {member:?} first"));
                    }
                }
                self.bend_group(index)?;
            }
            edit => {
                let GroupEnvelope { area, mesh } =
                    self.groups[index].envelope.as_mut().ok_or_else(missing)?;
                mesh.edit_mesh(edit, *area)?;
            }
        }
        Ok(())
    }

    pub(super) fn inspect_group_envelope(&self, index: usize) -> Result<Value, String> {
        let group = &self.groups[index];
        let GroupEnvelope { area, mesh } = group
            .envelope
            .as_ref()
            .ok_or_else(|| format!("group {:?} has no Draw envelope", group.id))?;
        let mut report = mesh.inspect_mesh(*area)?;
        report["id"] = json!(group.id);
        report["source_kind"] = json!("group");
        report["area"] = json!([area.x, area.y, area.width, area.height]);
        Ok(report)
    }

    /// The bent path data of each layer that a group envelope changes, for the editor.
    pub(crate) fn bent_group_paths(&self) -> Result<Option<Value>, String> {
        let Some(bent) = self.with_bent_groups()? else {
            return Ok(None);
        };
        let mut paths = serde_json::Map::new();
        for (layer, bent) in self.layers.iter().zip(&bent.layers) {
            let same = match (&layer.d, &bent.d) {
                (Some(before), Some(after)) => before.as_str() == after.as_str(),
                (before, after) => before.is_none() && after.is_none(),
            };
            if !same && layer.envelope.is_none() {
                paths.insert(
                    layer.id.clone(),
                    json!({"d":bent.d,"view_width":bent.view_width,"view_height":bent.view_height}),
                );
            }
        }
        Ok(Some(Value::Object(paths)))
    }
}

/// The box around the members, in parts of the area.
fn content_bounds(members: &[Member], area: Area) -> Result<Rect, String> {
    let mut all = BezPath::new();
    for member in members {
        all.extend(member.path.iter());
    }
    path_bounds(&(area.enter() * all))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word() -> Document {
        let mut document = Document::new(400, 200).unwrap();
        let block = |id: &str, x: f64| json!({"op":"create","kind":"rectangle","id":id,"x":x,"y":100,"width":40,"height":50,"fill":"#246"});
        document
            .edit(&[
                block("a", 40.0),
                block("b", 180.0),
                json!({"op":"create","kind":"path","id":"c","points":"320,100* 360,100* 360,150* 320,150* z",
                    "fill":"#a42","stroke":"#111","stroke_width":4}),
                json!({"op":"transform","id":"b","matrix":[1,0,0,1,0,0]}),
                json!({"op":"group","id":"word","members":["a","b","c"]}),
            ])
            .unwrap();
        document
    }

    fn envelope(document: &mut Document, edit: Value) -> Result<(), String> {
        document.edit(&[json!({"op":"envelope","edit":edit})])
    }

    #[test]
    fn an_arch_bends_a_group_and_keeps_its_members_editable() {
        let mut document = word();
        let flat = document.svg().unwrap();
        envelope(
            &mut document,
            json!({"action":"create","id":"word","rows":1,"columns":4,"bend":0.25}),
        )
        .unwrap();
        // The middle rises by a quarter of 320 pixels, and the ends stay.
        let middle = document.bounds("b").unwrap();
        assert!((middle.y - 20.0).abs() < 0.5, "{middle:?}");
        let end = document.bounds("a").unwrap();
        assert!((end.y + end.height - 150.0).abs() < 0.1, "{end:?}");
        assert!((end.x - 40.0).abs() < 0.1, "{end:?}");
        assert!(document.svg().unwrap().contains("stroke-width=\"4\""));

        // An editor gets the same bent line and the area of its effects.
        document
            .edit(&[
                json!({"op":"set","id":"c","stroke_style":{"profile":"taper"}}),
                json!({"op":"appearance","edit":{"action":"add_effect","id":"word",
                    "effect":{"kind":"outline","width":4,"color":"#fff"}}}),
            ])
            .unwrap();
        let ink = document.ink_outlines().unwrap();
        assert!(document.svg().unwrap().contains(ink["c"].as_str().unwrap()));
        let filter = &document.live_effect_filters().unwrap()["word"];
        assert!(filter.contains("y=\"1"), "{filter}");
        document
            .edit(&[
                json!({"op":"set","id":"c","stroke_style":{}}),
                json!({"op":"appearance","edit":{"action":"remove_effect","id":"word","index":0}}),
            ])
            .unwrap();

        // A longer member fills the same arch.
        document
            .edit(&[json!({"op":"set","id":"b","width":60})])
            .unwrap();
        assert!((document.bounds("word").unwrap().width - 320.0).abs() < 0.5);
        document
            .edit(&[json!({"op":"set","id":"b","width":40})])
            .unwrap();

        let saved = serde_json::to_vec(&document).unwrap();
        let mut copy: Document = serde_json::from_slice(&saved).unwrap();
        let bent = copy.svg().unwrap();
        envelope(&mut copy, json!({"action":"expand","id":"word"})).unwrap();
        assert!(!copy.has_draw_envelopes());
        assert_eq!(copy.svg().unwrap(), bent);
        envelope(&mut document, json!({"action":"release","id":"word"})).unwrap();
        assert_eq!(document.svg().unwrap(), flat);
    }

    #[test]
    fn envelopes_nest_and_explain_what_they_cannot_bend() {
        let mut document = word();
        let create = |id: &str| json!({"action":"create","id":id,"rows":1,"columns":2,"bend":0.1});
        envelope(&mut document, create("a")).unwrap();
        envelope(&mut document, create("word")).unwrap();
        let error = envelope(&mut document, json!({"action":"expand","id":"word"})).unwrap_err();
        assert!(error.contains("\"a\" first"), "{error}");
        let error = envelope(
            &mut document,
            json!({"action":"create","id":"c","rows":1,"columns":1,"bend":0.5}),
        )
        .unwrap_err();
        assert!(error.contains("2 columns"), "{error}");
        let error = document
            .edit(&[json!({"op":"ungroup","id":"word"})])
            .unwrap_err();
        assert!(error.contains("envelope"), "{error}");
        document
            .edit(&[json!({"op":"set_timeline","fps":12,"frames":12})])
            .unwrap();
        let error = document
            .edit(&[
                json!({"op":"set_key","id":"b","frame":0,"x":180}),
                json!({"op":"set_key","id":"b","frame":6,"x":200}),
            ])
            .unwrap_err();
        assert!(error.contains("animated"), "{error}");
    }
}
