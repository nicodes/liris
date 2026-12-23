//! Reusable vector fills and nondestructive Draw appearance.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Document, valid_layer_id};

pub(super) mod effects;
pub(super) mod pattern;

pub use effects::MAX_DRAW_EFFECTS;
pub use pattern::MAX_DRAW_PATTERNS;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum AppearanceEdit {
    ReverseGradient {
        id: String,
    },
    CreatePattern(pattern::Create),
    SetPattern(pattern::Settings),
    ReplacePatternArt(pattern::Replacement),
    PlacePatternArt(pattern::Place),
    BindPattern(pattern::Bind),
    ClearPattern {
        id: String,
    },
    RemovePattern {
        id: String,
    },
    AddEffect {
        id: String,
        effect: effects::LiveEffect,
    },
    SetEffect {
        id: String,
        index: usize,
        effect: effects::LiveEffect,
    },
    SetEffectEnabled {
        id: String,
        index: usize,
        enabled: bool,
    },
    MoveEffect {
        id: String,
        index: usize,
        to: usize,
    },
    RemoveEffect {
        id: String,
        index: usize,
    },
}

/// Pixels of pattern tiles and filter passes in one PNG.
const MAX_WORK: u64 = 96_000_000;

impl AppearanceEdit {
    pub(super) fn resolve_initial(&mut self, document: &Document) -> Result<(), String> {
        let id = match self {
            Self::ReplacePatternArt(edit) => {
                return document.resolve_member_selections(&mut edit.members);
            }
            Self::CreatePattern(edit) => {
                return document.resolve_member_selections(&mut edit.members);
            }
            Self::ReverseGradient { id }
            | Self::ClearPattern { id }
            | Self::AddEffect { id, .. }
            | Self::SetEffect { id, .. }
            | Self::SetEffectEnabled { id, .. }
            | Self::MoveEffect { id, .. }
            | Self::RemoveEffect { id, .. } => id,
            Self::BindPattern(edit) => &mut edit.id,
            _ => return Ok(()),
        };
        if id == "@selection" {
            *id = document.resolve_selection(id)?.to_owned();
        }
        Ok(())
    }
}

impl Document {
    /// Lists stored reusable vector patterns, and when requested the live appearance of one layer or group.
    pub fn draw_appearance(&self, layer: Option<&str>) -> Result<Value, String> {
        let patterns = self
            .patterns
            .iter()
            .map(|(id, tile)| tile.inspect(id, self))
            .collect::<Vec<_>>();
        let appearance = if let Some(id) = layer {
            let id = self.resolve_selection(id)?;
            let effects = self.live_effects(id)?;
            let layer = self.layers.iter().find(|layer| layer.id == id);
            Some(json!({
                "id":id,
                "pattern":layer.and_then(|layer| layer.pattern.as_ref()),
                "effects":effects,
                "gradient":layer.and_then(|layer| layer.gradient.as_ref())
            }))
        } else {
            None
        };
        Ok(json!({"patterns":patterns,"appearance":appearance}))
    }

    pub(super) fn edit_appearance(&mut self, edit: AppearanceEdit) -> Result<(), String> {
        match edit {
            AppearanceEdit::ReverseGradient { id } => {
                let index = self.unlocked_index(&id)?;
                let layer = &mut self.layers[index];
                let gradient = layer
                    .gradient
                    .as_mut()
                    .ok_or("the layer has no gradient fill")?;
                gradient.reverse();
                gradient.validate()?;
                layer.fill.clone_from(&gradient.stops()[0].color);
            }
            AppearanceEdit::CreatePattern(edit) => self.create_draw_pattern(edit)?,
            AppearanceEdit::SetPattern(edit) => self.set_draw_pattern(edit)?,
            AppearanceEdit::ReplacePatternArt(edit) => self.replace_draw_pattern(edit)?,
            AppearanceEdit::PlacePatternArt(edit) => self.place_draw_pattern(edit)?,
            AppearanceEdit::BindPattern(edit) => self.bind_draw_pattern(edit)?,
            AppearanceEdit::ClearPattern { id } => {
                let index = self.unlocked_index(&id)?;
                let layer = &mut self.layers[index];
                if layer.pattern.take().is_none() {
                    return Err("the layer has no vector pattern fill".into());
                }
            }
            AppearanceEdit::RemovePattern { id } => self.remove_draw_pattern(&id)?,
            AppearanceEdit::AddEffect { id, effect } => {
                let effects = self.live_effects_mut(&id)?;
                if effects.len() >= MAX_DRAW_EFFECTS {
                    return Err(format!(
                        "a layer or group supports at most {MAX_DRAW_EFFECTS} live effects"
                    ));
                }
                effect.validate()?;
                effects.push(effect);
            }
            AppearanceEdit::SetEffect {
                id,
                index,
                mut effect,
            } => {
                effect.validate()?;
                let target = self
                    .live_effects_mut(&id)?
                    .get_mut(index)
                    .ok_or("unknown effect index")?;
                effect.enabled = target.enabled;
                *target = effect;
            }
            AppearanceEdit::SetEffectEnabled { id, index, enabled } => {
                let effects = self.live_effects_mut(&id)?;
                effects
                    .get_mut(index)
                    .ok_or("unknown effect index")?
                    .enabled = enabled;
            }
            AppearanceEdit::MoveEffect { id, index, to } => {
                let effects = self.live_effects_mut(&id)?;
                if index >= effects.len() || to >= effects.len() {
                    return Err(
                        "live effect order is zero-based and must refer to an existing effect"
                            .into(),
                    );
                }
                let effect = effects.remove(index);
                effects.insert(to, effect);
            }
            AppearanceEdit::RemoveEffect { id, index } => {
                let effects = self.live_effects_mut(&id)?;
                if index >= effects.len() {
                    return Err("unknown effect index".into());
                }
                effects.remove(index);
            }
        }
        Ok(())
    }

    /// Indicates that a non-SVG editable export must account for new Draw appearance.
    pub fn has_draw_appearance(&self) -> bool {
        !self.patterns.is_empty()
            || self
                .layers
                .iter()
                .any(|layer| layer.pattern.is_some() || !layer.effects.is_empty())
            || self.groups.iter().any(|group| !group.effects.is_empty())
    }

    pub(super) fn validate_draw_appearance(&self) -> Result<(), String> {
        if self.patterns.len() > MAX_DRAW_PATTERNS {
            return Err(format!(
                "a project supports at most {MAX_DRAW_PATTERNS} vector patterns"
            ));
        }
        for (id, tile) in &self.patterns {
            pattern_key(id)?;
            tile.validate()?;
        }
        let masks = self
            .groups
            .iter()
            .filter_map(|group| group.clip.as_deref())
            .collect::<std::collections::HashSet<_>>();
        let compound = "release or expand a Draw compound before applying patterned fills or live effects to its artwork";
        for group in self.groups.iter().filter(|group| !group.effects.is_empty()) {
            effects::validate_effects(&group.effects)?;
            if self.component_incompatible_compound_node(&group.id) {
                return Err(compound.into());
            }
        }
        for layer in &self.layers {
            if let Some(binding) = &layer.pattern {
                binding.validate()?;
                if !self.patterns.contains_key(&binding.pattern) {
                    return Err(format!(
                        "layer {:?} binds an unknown vector pattern",
                        layer.id
                    ));
                }
            }
            if layer.pattern.is_some() || !layer.effects.is_empty() {
                layer.validate()?;
                if masks.contains(layer.id.as_str()) {
                    return Err(
                        "painted clipping masks do not support Draw patterns or live filters"
                            .into(),
                    );
                }
                if self.component_incompatible_compound_node(&layer.id) {
                    return Err(compound.into());
                }
            }
        }
        Ok(())
    }
}

fn pattern_key(value: &str) -> Result<(), String> {
    if !valid_layer_id(value) || value.len() > 96 {
        return Err(format!("invalid vector pattern ID {value:?}"));
    }
    Ok(())
}

impl Document {
    pub(super) fn appearance_preview(&self) -> Result<Value, String> {
        let tiles = self
            .patterns
            .iter()
            .map(|(id, tile)| {
                Ok((
                    id.clone(),
                    json!({"period":tile.period(),"copies":tile.offsets(&tile.art_bounds()?)?}),
                ))
            })
            .collect::<Result<serde_json::Map<String, Value>, String>>()?;
        Ok(json!({"tiles":tiles,"svg_losses":self.draw_appearance_svg_losses()}))
    }

    /// The SVG filter of each layer and group with an enabled live effect, for a live preview.
    pub fn live_effect_filters(
        &self,
    ) -> Result<std::collections::BTreeMap<String, String>, String> {
        if let Some(bent) = self.with_bent_groups()? {
            return bent.live_effect_filters();
        }
        let regions = self.effect_regions(|_| true)?;
        Ok(regions
            .into_iter()
            .map(|(id, effects, bounds)| {
                let mut recipe = String::new();
                effects::write_filter(&mut recipe, "effect", bounds, effects);
                (id.to_owned(), recipe.trim().to_owned())
            })
            .collect())
    }

    /// Describes native appearance metadata omitted by a standard SVG image.
    pub fn draw_appearance_svg_losses(&self) -> Vec<&'static str> {
        let mut notices = Vec::new();
        let hidden = self.nonrendering_group_members();
        if self.patterns.keys().any(|id| {
            !self.layers.iter().any(|layer| {
                layer.visible
                    && !hidden.contains(layer.id.as_str())
                    && layer
                        .pattern
                        .as_ref()
                        .is_some_and(|binding| &binding.pattern == id)
            })
        }) {
            notices.push("SVG omits vector pattern swatches without a visible binding.");
        }
        if self
            .layers
            .iter()
            .map(|layer| &layer.effects)
            .chain(self.groups.iter().map(|group| &group.effects))
            .any(|effects| effects.iter().any(|effect| !effect.enabled))
        {
            notices.push("SVG omits bypassed live effects.");
        }
        notices
    }

    pub(super) fn png_appearance_budget(
        &self,
        scale: u32,
        canvas: u64,
        hidden: &std::collections::HashSet<&str>,
    ) -> Result<u64, String> {
        use crate::{Matrix, Shape, bounds::parent_transform, groups::Hierarchy};
        if !self.has_draw_appearance() {
            return Ok(0);
        }
        if let Some(bent) = self.with_bent_groups()? {
            return bent.png_appearance_budget(scale, canvas, hidden);
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut total: u64 = 0;
        let mut peak: u64 = 0;
        for layer in self
            .layers
            .iter()
            .filter(|layer| layer.visible && !hidden.contains(layer.id.as_str()))
        {
            if layer.pattern.is_none() {
                continue;
            }
            let parent = parent_transform(self, &hierarchy, &layer.id)?;
            if let Some(binding) = &layer.pattern {
                let local = layer.transform.unwrap_or(Matrix::IDENTITY);
                let geometry = if matches!(layer.kind, Shape::Path) {
                    Matrix([
                        layer.width / layer.view_width.expect("path viewport"),
                        0.0,
                        0.0,
                        layer.height / layer.view_height.expect("path viewport"),
                        0.0,
                        0.0,
                    ])
                } else {
                    Matrix::IDENTITY
                };
                let matrix = parent
                    .compose(local)?
                    .compose(geometry)?
                    .compose(binding.transform)?;
                let [w, h] = self.patterns[&binding.pattern].period();
                let [a, b, c, d, _, _] = matrix.0;
                // Match resvg's per-axis tile allocation, including tilted or
                // heavily sheared tiles whose raster exceeds their screen bounds.
                let x = w * a.hypot(c) * f64::from(scale);
                let y = h * b.hypot(d) * f64::from(scale);
                if x < 0.5 || y < 0.5 {
                    return Err(
                        "PNG pattern tile is smaller than a raster pixel; increase its scale"
                            .into(),
                    );
                }
                let pixels = bounded_surface(x, y, scale, "pattern tile")?;
                total = total.saturating_add(pixels);
                peak = peak.max(pixels.saturating_mul(8));
            }
        }
        for (id, effects, bounds) in self.effect_regions(|id| !hidden.contains(id))? {
            if self
                .layers
                .iter()
                .any(|layer| layer.id == id && !layer.visible)
            {
                continue;
            }
            let [a, b, c, d, ..] = parent_transform(self, &hierarchy, id)?.0;
            let factor = f64::from(scale);
            let (w, h) = (bounds.width, bounds.height);
            let (x, y) = (a.abs() * w + c.abs() * h, b.abs() * w + d.abs() * h);
            // The renderer allocates no more than the canvas for one filter.
            let pixels = ((factor * x).ceil() * (factor * y).ceil()).min(canvas as f64) as u64;
            let work = effects
                .iter()
                .filter(|effect| effect.enabled)
                .map(effects::LiveEffect::work)
                .sum::<u64>();
            total = total.saturating_add(pixels.saturating_mul(work));
            // A shadow holds source, blur, masked fill and merged surfaces. An outline also holds
            // each grown copy until it merges them.
            let surfaces = if work > effects.len() as u64 { 64 } else { 24 };
            peak = peak.max(pixels.saturating_mul(surfaces));
        }
        if total > MAX_WORK {
            return Err(format!(
                "PNG patterns and live effects need {total} pixels of work at scale {scale}, and the limit is {MAX_WORK}; use a smaller scale or put one effect on a group in place of one on each member"
            ));
        }
        Ok(peak)
    }
}

fn bounded_surface(x: f64, y: f64, scale: u32, kind: &str) -> Result<u64, String> {
    let x = x.ceil().max(1.0);
    let y = y.ceil().max(1.0);
    if x > 8192.0 || y > 8192.0 || !x.is_finite() || !y.is_finite() || x * y > 8_388_608.0 {
        return Err(format!(
            "PNG {kind} exceeds the transformed Draw appearance surface budget at scale {scale}"
        ));
    }
    Ok((x * y) as u64)
}
