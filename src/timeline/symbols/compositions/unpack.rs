use std::collections::{BTreeSet, HashSet};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Blend, Document, Group, Layer, groups::Matrix, timeline::saved_tracks::TrackKind};

use super::super::expand::group_from_instance;
use super::{LayerSpan, Playback, composition_range, require_composition_layer};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct UnpackComposition {
    pub(crate) id: String,
}

struct Unpack {
    index: usize,
    layers: Vec<Layer>,
    group: Group,
    report: Value,
}

impl Document {
    /// Describes the same clipped group, IDs, and timeline intervals that the edit will create.
    pub fn inspect_unpack_composition(&self, id: &str) -> Result<Value, String> {
        self.plan_unpack_composition(id).map(|plan| plan.report)
    }

    /// Renders a proposed unpack only when the sampled stage PNG is byte-identical.
    pub fn preview_unpack_composition_frame(
        &self,
        id: &str,
        frame: u32,
    ) -> Result<(Vec<u8>, Value), String> {
        let report = self.inspect_unpack_composition(id)?;
        let before = self.at_frame(frame)?.render_png(None, 1, None)?;
        let mut draft = self.clone();
        draft.edit(&[json!({"op":"unpack_composition","id":id})])?;
        let after = draft.at_frame(frame)?.render_png(None, 1, None)?;
        if before != after {
            return Err("The unpack preview changed the sampled stage frame".into());
        }
        Ok((after, report))
    }

    pub(crate) fn unpack_composition(&mut self, args: UnpackComposition) -> Result<(), String> {
        let plan = self.plan_unpack_composition(&args.id)?;
        if self.selection.as_ref() == Some(&plan.group.id) {
            self.selection = plan.layers.get(1).map(|layer| layer.id.clone());
        }
        self.layers.splice(plan.index..=plan.index, plan.layers);
        self.groups.push(plan.group);
        self.validate_hierarchy()?;
        self.validate_timeline()?;
        Ok(())
    }

    fn plan_unpack_composition(&self, id: &str) -> Result<Unpack, String> {
        let id = self.resolve_selection(id)?;
        let timeline = self.require_timeline()?;
        self.require_root_layer(id, "unpack")?;
        let index = self.unlocked_index(id)?;
        let layer = &self.layers[index];
        let instance = layer
            .instance
            .as_ref()
            .filter(|instance| instance.source_origin.is_some())
            .ok_or("Select a root Video composition instance to unpack")?;
        let definition = self.symbols_library()?.lookup(instance)?;
        let (source_in, source_out) = composition_range(layer, instance, definition.frames)?;
        let origin = instance.source_origin.expect("timed composition");
        let span = layer.span.expect("validated source range");
        if instance.playback != Playback::Once
            || instance.offset != 0
            || layer.width != definition.width
            || layer.height != definition.height
            || !plain(layer)
            || !layer.visible
            || layer.opacity != 1.0
            || layer
                .transform
                .is_some_and(|matrix| matrix.0[..4] != Matrix::IDENTITY.0[..4])
        {
            return Err("Unpack requires a visible, fully opaque, normal composition instance with translation only".into());
        }
        if !definition.groups.is_empty() {
            return Err(
                "Unpack currently supports flat composition contents without nested groups".into(),
            );
        }
        if self.has_linked_audio(id)
            || self.expressions.contains_key(id)
            || self.motion_scene.is_some()
            || self
                .multicam
                .as_ref()
                .is_some_and(|multicam| multicam.owns_layer(id))
            || self.interactions.iter().any(|interaction| {
                interaction.id == id
                    || interaction.target.as_deref() == Some(id)
                    || interaction.else_target.as_deref() == Some(id)
            })
        {
            return Err("Remove dependent picture, interaction, audio or motion references before unpacking".into());
        }
        if let Some(tracks) = &self.tracks
            && tracks.membership(TrackKind::Video)?.contains_key(id)
        {
            return Err("Remove the instance from its saved track before unpacking".into());
        }
        if self.unpack_has_other_refs() {
            return Err(
                "Remove layer references before unpacking this composition instance".into(),
            );
        }
        let mut used: HashSet<_> = self
            .layers
            .iter()
            .map(|layer| layer.id.clone())
            .chain(self.groups.iter().map(|group| group.id.clone()))
            .collect();
        let mut children = Vec::with_capacity(definition.layers.len() + 1);
        let mut entries = Vec::with_capacity(definition.layers.len());
        let mut omitted = Vec::new();
        let mut review = BTreeSet::from([span.start, span.end - 1]);
        if span.start > 0 {
            review.insert(span.start - 1);
        }
        if span.end < timeline.frames {
            review.insert(span.end);
        }
        for (offset, source) in definition.layers.iter().enumerate() {
            require_composition_layer(source)?;
            if source.instance.is_some()
                || !plain(source)
                || source.locked
                || source.track_locked
                || source
                    .raster
                    .as_ref()
                    .is_some_and(|raster| raster.mask.is_some())
            {
                return Err(format!(
                    "Cannot unpack unsupported or locked composition layer {:?}",
                    source.id
                ));
            }
            let local = source.span.unwrap_or(LayerSpan {
                start: 0,
                end: definition.frames,
            });
            let start = i64::from(local.start)
                .checked_add(origin)
                .ok_or("Unpack source start overflows")?
                .max(i64::from(span.start));
            let end = i64::from(local.end)
                .checked_add(origin)
                .ok_or("Unpack source end overflows")?
                .min(i64::from(span.end));
            if start >= end {
                omitted.push(source.id.clone());
                continue;
            }
            let span = LayerSpan {
                start: u32::try_from(start).map_err(|_| "Unpack layer start is out of range")?,
                end: u32::try_from(end).map_err(|_| "Unpack layer end is out of range")?,
            };
            span.validate(timeline)?;
            let mut child = source.clone();
            child.id = fresh_id(id, offset + 1, &mut used);
            if child.name.is_none() && child.id != source.id {
                child.name = Some(source.id.clone());
            }
            child.span = Some(span);
            if let Some(sequence) = child
                .raster
                .as_mut()
                .and_then(|raster| raster.sequence.as_mut())
            {
                sequence.start = sequence
                    .start
                    .checked_add(origin)
                    .ok_or("Unpack sequence source clock overflows")?;
            }
            review.insert(span.start);
            review.insert(span.end - 1);
            entries.push(json!({"source":source.id,"id":child.id,"span":span}));
            children.push(child);
        }
        if children.is_empty() {
            return Err("No editable composition layers intersect this instance span".into());
        }
        let clip_id = fresh_id(id, 0, &mut used);
        // The root group and rectangular viewport reproduce the existing
        // renderer's composition isolation and clipping. The viewport is the
        // first, non-painting leaf as in ordinary project clip groups.
        let mut clip = layer.clone();
        clip.id.clone_from(&clip_id);
        clip.name = Some("Composition viewport".into());
        clip.instance = None;
        clip.x = 0.0;
        clip.y = 0.0;
        clip.transform = None;
        clip.span = None;
        clip.onion = false;
        clip.write_solid_paint(crate::PaintField::Fill, "none".into());
        clip.write_solid_paint(crate::PaintField::Stroke, "none".into());
        clip.gradient = None;
        let members = std::iter::once(clip_id.clone())
            .chain(children.iter().map(|child| child.id.clone()))
            .collect();
        children.insert(0, clip);
        let position = layer
            .transform
            .unwrap_or(Matrix::IDENTITY)
            .compose(Matrix([1.0, 0.0, 0.0, 1.0, layer.x, layer.y]))?;
        let group = group_from_instance(layer.clone(), members, position, Some(clip_id.clone()));
        let report = json!({
            "instance":id,"composition":instance.symbol,"group":id,"viewport_clip":clip_id,
            "span":span,"source_origin":origin,"source_in":source_in,"source_out":source_out,
            "viewport":{"width":definition.width,"height":definition.height},"children":entries,
            "omitted_outside_span":omitted,"review_frames":review
        });
        Ok(Unpack {
            index,
            layers: children,
            group,
            report,
        })
    }

    fn unpack_has_other_refs(&self) -> bool {
        // These optional stage models can bind one node by ID or require a
        // particular layer type. Keep the first writable slice outside them.
        self.draw_perspective.is_some() || !self.layer_comps.is_empty()
    }
}

fn plain(layer: &Layer) -> bool {
    layer.blend == Blend::Normal
        && layer.adjustment.is_none()
        && layer.keyframes.is_empty()
        && layer.effects.is_empty()
        && layer.pattern.is_none()
        && layer.envelope.is_none()
        && !layer.guide
        && !layer.keep_area
}

fn fresh_id(instance: &str, position: usize, used: &mut HashSet<String>) -> String {
    let prefix = instance.chars().take(72).collect::<String>();
    let base = if position == 0 {
        format!("{prefix}-viewport")
    } else {
        format!("{prefix}-layer-{position}")
    };
    let mut id = base.clone();
    let mut serial = 1;
    while !used.insert(id.clone()) {
        id = format!("{base}-{serial}");
        serial += 1;
    }
    id
}
