//! Replayable object-space Sculpt brushes and local surface refinement.
use serde::{Deserialize, Serialize};

use super::{
    Bounds, Document, MAX_COORD, Mesh, MeshAsset, Point, Sculpt, bounded,
    components::{
        ComponentTarget,
        topology::{Topology, TopologyCounts},
    },
    scene::SceneBounds,
};

mod brush;
mod view;

const MAX_STROKES: usize = 96;
const MAX_SAMPLES: usize = 128;
const MAX_REPLAY_WORK: usize = 40_000_000;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OrganicStack {
    base_asset: String,
    strokes: Vec<OrganicStroke>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OrganicSample {
    pub point: Point,
    pub pressure_bp: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OrganicStroke {
    pub id: String,
    pub profile: OrganicProfile,
    pub samples: Vec<OrganicSample>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OrganicProfile {
    pub radius: f64,
    pub strength: f64,
    #[serde(default)]
    pub symmetry: [bool; 3],
    pub brush: OrganicBrush,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OrganicBrush {
    Draw { inward: bool },
    Grab { offset: Point },
    Smooth,
    Mask { erase: bool },
    Refine,
    ResetMask,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OrganicEdit {
    pub target: ComponentTarget,
    pub operation: OrganicOperation,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum OrganicOperation {
    Add { stroke: OrganicStroke },
    Replace { stroke: OrganicStroke },
    Remove { id: String },
    Move { id: String, index: usize },
    Clear,
    Bake,
}

#[derive(Clone, Debug, Serialize)]
pub struct OrganicGeometry {
    pub asset: String,
    pub topology: TopologyCounts,
    pub bounds: SceneBounds,
}

#[derive(Clone, Debug, Serialize)]
pub struct OrganicReview {
    pub target: ComponentTarget,
    pub strokes: Vec<OrganicStroke>,
    pub base: OrganicGeometry,
    pub evaluated: OrganicGeometry,
    pub masked_vertices: usize,
    pub mask_values_retained_on_bake: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum OrganicView {
    #[default]
    Front,
    Right,
    ThreeQuarter,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointerSample {
    pub position: [f64; 2],
    pub pressure_bp: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OrganicGesture {
    pub id: String,
    pub profile: OrganicProfile,
    pub view: OrganicView,
    pub samples: Vec<PointerSample>,
}

impl OrganicStroke {
    fn validate(&self) -> Result<(), String> {
        if self.id.len() > 64 || !crate::valid_layer_id(&self.id) {
            return Err("A Sculpt stroke needs a stable ID of at most 64 bytes".into());
        }
        if self.samples.is_empty() || self.samples.len() > MAX_SAMPLES {
            return Err(format!(
                "A Sculpt stroke needs 1–{MAX_SAMPLES} object-space samples"
            ));
        }
        if self
            .samples
            .iter()
            .any(|sample| !bounded(sample.point, MAX_COORD) || sample.pressure_bp > 10_000)
        {
            return Err("Sculpt brush samples need bounded object-space coordinates and pressure within 0–10,000".into());
        }
        self.profile.validate()
    }
}

impl OrganicProfile {
    fn validate(&self) -> Result<(), String> {
        if !self.radius.is_finite()
            || self.radius <= 0.0
            || self.radius > MAX_COORD
            || !self.strength.is_finite()
            || !(0.0..=1.0).contains(&self.strength)
        {
            return Err("Choose a positive finite brush radius and strength within 0–1".into());
        }
        if let OrganicBrush::Grab { offset } = &self.brush
            && !bounded(*offset, MAX_COORD)
        {
            return Err("Grab offsets must stay inside the Sculpt object-space limits".into());
        }
        Ok(())
    }
}

impl Sculpt {
    pub(super) fn organic_enabled(&self) -> bool {
        self.organic
            .as_ref()
            .is_some_and(|stack| !stack.strokes.is_empty())
    }

    pub(super) fn organic_mesh(&self, mesh: &Mesh) -> Result<Option<Mesh>, String> {
        self.organic
            .as_ref()
            .map(|stack| brush::replay(mesh, &stack.strokes).map(|result| result.mesh))
            .transpose()
    }
}

impl Document {
    pub fn has_sculpt_strokes(&self, object: &str) -> bool {
        self.sculpt_object_state(object)
            .is_ok_and(Sculpt::organic_enabled)
    }

    pub fn inspect_sculpt_strokes(&self, object: &str) -> Result<OrganicReview, String> {
        let state = self.sculpt_object_state(object)?;
        let base = self.mesh_assets.get(&state.asset)?;
        let strokes = state
            .organic
            .as_ref()
            .map_or(&[][..], |stack| stack.strokes.as_slice());
        let original = geometry(state.asset.clone(), &base.mesh)?;
        let (evaluated, masked_vertices) = if strokes.is_empty() {
            (original.clone(), 0)
        } else {
            let applied = brush::replay(&base.mesh, strokes)?;
            let (asset, _) = MeshAsset::new_checked(applied.mesh.clone())?;
            (geometry(asset, &applied.mesh)?, applied.masked_vertices)
        };
        Ok(OrganicReview {
            target: ComponentTarget {
                object: object.into(),
                base_asset: state.asset.clone(),
            },
            strokes: strokes.to_vec(),
            base: original,
            evaluated,
            masked_vertices,
            mask_values_retained_on_bake: false,
        })
    }

    pub fn render_sculpt_brush_view(
        &self,
        object: &str,
        orientation: OrganicView,
    ) -> Result<Vec<u8>, String> {
        let state = self.sculpt_object_state(object)?;
        let asset = self.mesh_assets.get(&state.asset)?;
        let base = state.organic_mesh(&asset.mesh)?;
        view::image(base.as_ref().unwrap_or(&asset.mesh), orientation)
    }

    /// Resolves a captured orthographic pointer gesture against the actual organic
    /// surface and returns the same object-space command used by the CLI.
    pub fn sculpt_stroke_from_gesture(
        &self,
        target: &ComponentTarget,
        gesture: &OrganicGesture,
    ) -> Result<OrganicStroke, String> {
        let state = self.sculpt_object_state(&target.object)?;
        guard_asset(state, target)?;
        let asset = self.mesh_assets.get(&state.asset)?;
        let evaluated = state.organic_mesh(&asset.mesh)?;
        let stroke = view::gesture(evaluated.as_ref().unwrap_or(&asset.mesh), gesture)?;
        stroke.validate()?;
        Ok(stroke)
    }

    pub fn preview_sculpt_stroke(
        &self,
        edit: OrganicEdit,
        orientation: OrganicView,
    ) -> Result<(OrganicReview, Vec<u8>), String> {
        let mut candidate = self.clone();
        let id = edit.target.object.clone();
        candidate.edit_sculpt_strokes(edit)?;
        let review = candidate.inspect_sculpt_strokes(&id)?;
        let proof = candidate.render_sculpt_brush_view(&id, orientation)?;
        Ok((review, proof))
    }

    pub(crate) fn edit_sculpt_strokes(&mut self, edit: OrganicEdit) -> Result<(), String> {
        if self.sculpt_has_skin_binding(&edit.target.object)? {
            return Err("Unbind the skin before editing brush strokes".into());
        }
        let object = &edit.target.object;
        let state = self.sculpt_object_state(object)?;
        guard_asset(state, &edit.target)?;
        if state.has_texture_decals() {
            return Err("Remove or flatten editable decals before changing the base surface with brush strokes".into());
        }
        let base_asset = self.mesh_assets.get(&state.asset)?;
        let mut strokes = state
            .organic
            .as_ref()
            .map_or_else(Vec::new, |stack| stack.strokes.clone());
        let find = |strokes: &[OrganicStroke], id: &str| {
            strokes
                .iter()
                .position(|stroke| stroke.id == id)
                .ok_or_else(|| format!("Unknown Sculpt stroke {id:?}"))
        };
        match edit.operation {
            OrganicOperation::Add { stroke } => strokes.push(stroke),
            OrganicOperation::Replace { stroke } => {
                let position = find(&strokes, &stroke.id)?;
                strokes[position] = stroke;
            }
            OrganicOperation::Move { id, index } => {
                let position = find(&strokes, &id)?;
                if index >= strokes.len() {
                    return Err("Stroke position is outside the saved list".into());
                }
                let stroke = strokes.remove(position);
                strokes.insert(index, stroke);
            }
            OrganicOperation::Remove { id } => {
                let position = find(&strokes, &id)?;
                strokes.remove(position);
            }
            OrganicOperation::Clear => strokes.clear(),
            OrganicOperation::Bake => {
                if strokes.is_empty() {
                    return Err("There are no Sculpt strokes to bake".into());
                }
                let applied = brush::replay(&base_asset.mesh, &strokes)?;
                if applied.masked_vertices != 0 {
                    return Err("Bake would discard an active brush mask. Clear the mask with the Erase mask brush or keep the editable strokes.".into());
                }
                if state.modifiers.iter().any(|modifier| modifier.enabled) {
                    return Err("Clear or disable modifier edits that depend on the organic mesh before baking it".into());
                }
                let mut candidate = self.clone();
                candidate.sculpt_modifier_state_mut(object)?.organic = None;
                candidate.replace_sculpt_object_mesh(
                    object,
                    &edit.target.base_asset,
                    applied.mesh,
                )?;
                *self = candidate;
                return Ok(());
            }
        }
        validate_stack(&strokes)?;
        if !strokes.is_empty() {
            if !state.mesh_maps.is_empty() {
                return Err("Remove baked mesh maps before sculpting and rebake after the surface is finalized".into());
            }
            let applied = brush::replay(&base_asset.mesh, &strokes)?;
            MeshAsset::new_checked(applied.mesh)?;
        }
        let mut candidate = self.clone();
        candidate.sculpt_modifier_state_mut(object)?.organic =
            (!strokes.is_empty()).then_some(OrganicStack {
                base_asset: edit.target.base_asset,
                strokes,
            });
        if state.modifiers.iter().any(|modifier| modifier.enabled)
            && let Some(error) = candidate.inspect_sculpt_modifiers(object)?.evaluation_error
        {
            return Err(format!(
                "The brush edit invalidates an enabled modifier ({error}). Disable or remove that modifier first."
            ));
        }
        *self = candidate;
        Ok(())
    }

    pub(crate) fn validate_sculpt_organic(&self) -> Result<(), String> {
        for state in self.sculpt_states() {
            if let Some(stack) = &state.organic {
                if stack.base_asset != state.asset || stack.strokes.is_empty() {
                    return Err("A saved Sculpt stroke stack references stale base geometry".into());
                }
                validate_stack(&stack.strokes)?;
            }
        }
        Ok(())
    }
}

fn guard_asset(state: &Sculpt, target: &ComponentTarget) -> Result<(), String> {
    if state.asset != target.base_asset {
        return Err(
            "The Sculpt base changed. Review the surface and record the brush stroke again.".into(),
        );
    }
    Ok(())
}

fn validate_stack(strokes: &[OrganicStroke]) -> Result<(), String> {
    if strokes.len() > MAX_STROKES {
        return Err(format!(
            "Save at most {MAX_STROKES} editable Sculpt strokes before baking"
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for stroke in strokes {
        stroke.validate()?;
        if !seen.insert(&stroke.id) {
            return Err("Sculpt stroke IDs must be unique within an object".into());
        }
    }
    Ok(())
}

fn geometry(asset: String, mesh: &Mesh) -> Result<OrganicGeometry, String> {
    let bounds = Bounds::of(mesh.positions.iter().copied())?.into();
    Ok(OrganicGeometry {
        asset,
        topology: Topology::new(mesh).counts(),
        bounds,
    })
}

#[cfg(test)]
mod tests;
