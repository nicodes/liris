mod branding;
mod product;
mod render;
mod scene;
pub use branding::{GraphicBrandBinding, GraphicBrandReference, GraphicStyleOverrides};
pub use product::{PreparedProduct, ProductEdit, ProductInsert, ProductPlacement, ProductRender};
pub use render::EpisodeGraphicsCompositor;
pub(crate) use render::{Painter, Pose};
pub(crate) use scene::SceneLibrary;
pub use scene::{SCENE_MAX_BYTES, SceneInsert, ScenePlayback};

use std::{collections::BTreeSet, sync::Arc};

use serde::{Deserialize, Serialize};

use super::{EpisodeResolution, ResolvedEpisodeClip, SpeechSelection};
use crate::{Document, recordings::RecordingRational, valid_hex_paint, valid_layer_id};

const MAX_GRAPHICS: usize = 64;

impl super::Episode {
    pub(crate) fn graphic_fonts(&self) -> impl Iterator<Item = &str> {
        self.graphics
            .iter()
            .flat_map(|item| item.spec.local_fonts())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphicSpec {
    pub id: String,
    pub anchor: GraphicAnchor,
    pub content: GraphicContent,
    pub placement: Option<GraphicBox>,
    #[serde(default)]
    pub style: GraphicStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brand: Option<GraphicBrandBinding>,
    #[serde(default)]
    pub keys: Vec<GraphicKey>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GraphicAnchor {
    Output {
        start_frame: u32,
        end_frame: u32,
    },
    Clip {
        clip: String,
        start_us: u64,
        end_us: u64,
    },
    Speech {
        clip: String,
        selection: SpeechSelection,
    },
    Marker {
        marker: String,
        frames: u32,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GraphicContent {
    Product {
        insert: ProductInsert,
    },
    /// A Liris project of your own, drawn with its animation and transparency.
    Scene(SceneInsert),
    Title {
        title: String,
        subtitle: Option<String>,
    },
    LowerThird {
        name: String,
        role: Option<String>,
    },
    Diagram {
        nodes: Vec<DiagramNode>,
        #[serde(default)]
        links: Vec<DiagramLink>,
    },
    Callout {
        label: String,
        target_x: u16,
        target_y: u16,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiagramNode {
    pub id: String,
    pub label: String,
    pub x: u16,
    pub y: u16,
    #[serde(default)]
    pub reveal: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiagramLink {
    pub from: String,
    pub to: String,
}

/// Coordinates in thousandths of the output dimensions.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphicBox {
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct GraphicStyle {
    pub foreground: String,
    pub background: String,
    pub accent: String,
    pub font: Option<String>,
}

impl Default for GraphicStyle {
    fn default() -> Self {
        Self {
            foreground: "#ffffff".into(),
            background: "#1c2434".into(),
            accent: "#55ceb8".into(),
            font: None,
        }
    }
}

/// Key position and opacity are thousandths. Translation is in thousandths of the output.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphicKey {
    pub at: u16,
    pub opacity: u16,
    #[serde(default)]
    pub x: i16,
    #[serde(default)]
    pub y: i16,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GraphicRange {
    pub start_frame: u32,
    pub end_frame: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeGraphic {
    pub spec: GraphicSpec,
    pub original_range: GraphicRange,
    pub pin: Option<GraphicRange>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum GraphicEdit {
    Set {
        spec: Box<GraphicSpec>,
        #[serde(default)]
        replace: bool,
        /// The bytes of the project that a scene names.
        #[serde(skip)]
        scene: Option<Vec<u8>>,
    },
    Pin {
        id: String,
        pinned: bool,
    },
    Remove {
        id: String,
    },
}

#[derive(Clone, Debug, Serialize)]
pub struct GraphicStatus {
    pub item: EpisodeGraphic,
    pub range: Option<GraphicRange>,
    pub placement: GraphicBox,
    pub resolved_style: GraphicStyle,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_brand: Option<GraphicBrandReference>,
    pub diagnostics: Vec<String>,
}

impl GraphicEdit {
    /// Reads the file of a scene. Call it before the edit goes to the project.
    pub fn read_scene(
        &mut self,
        read: &mut dyn FnMut(&str, usize) -> Result<Vec<u8>, String>,
    ) -> Result<(), String> {
        if let Self::Set { spec, scene, .. } = self
            && let GraphicContent::Scene(insert) = &spec.content
        {
            let bytes = read(&insert.file, SCENE_MAX_BYTES);
            *scene = Some(bytes.map_err(|error| format!("{}: {error}", insert.file))?);
        }
        Ok(())
    }
}

impl GraphicContent {
    /// The words that a viewer reads, in reading order.
    pub(super) fn words(&self) -> Vec<&str> {
        match self {
            Self::Title { title, subtitle } => [Some(title), subtitle.as_ref()].to_vec(),
            Self::LowerThird { name, role } => [Some(name), role.as_ref()].to_vec(),
            Self::Callout { label, .. } => vec![Some(label)],
            Self::Scene(scene) => scene.text.values().map(Some).collect(),
            Self::Diagram { .. } | Self::Product { .. } => Vec::new(),
        }
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect()
    }
}

impl GraphicSpec {
    fn box_at_creation(&self) -> GraphicBox {
        self.placement.unwrap_or(match self.content {
            GraphicContent::Title { .. } => GraphicBox {
                x: 100,
                y: 180,
                width: 800,
                height: 280,
            },
            GraphicContent::LowerThird { .. } => GraphicBox {
                x: 100,
                y: 610,
                width: 640,
                height: 150,
            },
            GraphicContent::Diagram { .. } => GraphicBox {
                x: 120,
                y: 130,
                width: 760,
                height: 600,
            },
            GraphicContent::Callout { .. } => GraphicBox {
                x: 140,
                y: 180,
                width: 440,
                height: 130,
            },
            GraphicContent::Scene(_) => GraphicBox {
                x: 0,
                y: 0,
                width: 1000,
                height: 1000,
            },
            GraphicContent::Product { .. } => GraphicBox {
                x: 550,
                y: 180,
                width: 370,
                height: 550,
            },
        })
    }

    fn validate(&self) -> Result<(), String> {
        if let Some(brand) = &self.brand {
            brand.validate()?;
        }
        let text = |text: &str, limit| {
            !text.trim().is_empty() && text.len() <= limit && !text.chars().any(char::is_control)
        };
        let placement = self.box_at_creation();
        if !valid_layer_id(&self.id)
            || self.id.len() > 96
            || placement.width < 100
            || placement.height < 70
            || u32::from(placement.x) + u32::from(placement.width) > 1000
            || u32::from(placement.y) + u32::from(placement.height) > 1000
            || [
                &self.style.foreground,
                &self.style.background,
                &self.style.accent,
            ]
            .iter()
            .any(|color| color.len() != 7 || !valid_hex_paint(color))
            || self.style.font.as_ref().is_some_and(|font| {
                font.len() != 64 || !font.bytes().all(|digit| digit.is_ascii_hexdigit())
            })
            || self.keys.len() > 32
            || self.keys.windows(2).any(|pair| pair[0].at >= pair[1].at)
            || self.keys.iter().any(|key| {
                key.at > 1000
                    || key.opacity > 1000
                    || key.x.unsigned_abs() > 1000
                    || key.y.unsigned_abs() > 1000
            })
        {
            return Err("Invalid graphic ID, placement, style or animation keys".into());
        }
        let valid = match &self.content {
            GraphicContent::Scene(scene) => {
                scene.validate()?;
                true
            }
            GraphicContent::Product { insert } => insert.validate().is_ok(),
            GraphicContent::Title { title, subtitle } => {
                text(title, 180) && subtitle.as_deref().is_none_or(|value| text(value, 240))
            }
            GraphicContent::LowerThird { name, role } => {
                text(name, 180) && role.as_deref().is_none_or(|value| text(value, 240))
            }
            GraphicContent::Callout {
                label,
                target_x,
                target_y,
            } => text(label, 160) && *target_x <= 1000 && *target_y <= 1000,
            GraphicContent::Diagram { nodes, links } => {
                let mut ids = BTreeSet::new();
                (1..=12).contains(&nodes.len())
                    && nodes.iter().all(|node| {
                        text(&node.label, 100)
                            && node.id.len() <= 32
                            && valid_layer_id(&node.id)
                            && ids.insert(&node.id)
                            && (130..=870).contains(&node.x)
                            && (100..=900).contains(&node.y)
                            && node.reveal <= 1000
                    })
                    && links.len() <= 24
                    && links.iter().all(|link| {
                        link.from != link.to && ids.contains(&link.from) && ids.contains(&link.to)
                    })
            }
        };
        if !valid {
            return Err("Invalid graphic text, callout or diagram layout".into());
        }
        let anchor_valid = match &self.anchor {
            GraphicAnchor::Output {
                start_frame,
                end_frame,
            } => start_frame < end_frame,
            GraphicAnchor::Clip {
                clip,
                start_us,
                end_us,
            } => valid_layer_id(clip) && start_us < end_us,
            GraphicAnchor::Speech { clip, selection } => {
                valid_layer_id(clip) && valid_layer_id(&selection.recording)
            }
            GraphicAnchor::Marker { marker, frames } => valid_layer_id(marker) && *frames > 0,
        };
        if !anchor_valid {
            return Err("Invalid graphic source or output anchor".into());
        }
        Ok(())
    }
}

fn offset_frame(us: u64, clip: &ResolvedEpisodeClip, clock: RecordingRational, end: bool) -> u32 {
    let speed = clip.clip.speed.unwrap_or(RecordingRational {
        numerator: 1,
        denominator: 1,
    });
    let numerator = u128::from(us) * u128::from(speed.denominator) * u128::from(clock.numerator);
    let denominator = 1_000_000 * u128::from(speed.numerator) * u128::from(clock.denominator);
    let relative = if end {
        numerator.div_ceil(denominator)
    } else {
        numerator / denominator
    };
    clip.start_frame + relative.min(u128::from(clip.end_frame - clip.start_frame)) as u32
}

fn resolve(
    doc: &Document,
    program: &EpisodeResolution,
    anchor: &GraphicAnchor,
) -> Result<GraphicRange, String> {
    let clip_by_id = |id: &str| {
        program
            .clips
            .iter()
            .find(|clip| clip.clip.id == id)
            .ok_or("Anchored clip is outside the approved episode")
    };
    let from_source = |clip: &ResolvedEpisodeClip,
                       start: u64,
                       end: u64|
     -> Result<GraphicRange, String> {
        let source = &clip.clip.source;
        let asked = (start, end);
        let start = start.max(source.start_us);
        let end = end.min(source.end_us);
        if start >= end {
            let seconds = |us: u64| us as f64 / 1e6;
            return Err(format!(
                "Graphic source range was trimmed out of the approved clip. The graphic has {} to {} seconds of the recording, and clip {} has {} to {}",
                seconds(asked.0),
                seconds(asked.1),
                clip.clip.id,
                seconds(source.start_us),
                seconds(source.end_us)
            ));
        }
        Ok(GraphicRange {
            start_frame: offset_frame(start - source.start_us, clip, program.clock, false),
            end_frame: offset_frame(end - source.start_us, clip, program.clock, true),
        })
    };
    let range = match anchor {
        GraphicAnchor::Output {
            start_frame,
            end_frame,
        } => GraphicRange {
            start_frame: *start_frame,
            end_frame: *end_frame,
        },
        GraphicAnchor::Clip {
            clip,
            start_us,
            end_us,
        } => from_source(clip_by_id(clip)?, *start_us, *end_us)?,
        GraphicAnchor::Speech { clip, selection } => {
            let clip = clip_by_id(clip)?;
            let phrase = doc.speech_range(selection)?;
            if phrase.source.recording != clip.clip.source.recording {
                return Err("Selected speech belongs to a different recording".into());
            }
            from_source(clip, phrase.source.start_us, phrase.source.end_us)?
        }
        GraphicAnchor::Marker { marker, frames } => {
            let source = doc
                .timeline_markers
                .iter()
                .find(|item| &item.id == marker)
                .ok_or("Anchored timeline marker is missing")?;
            GraphicRange {
                start_frame: source.start,
                end_frame: source.start.saturating_add(*frames),
            }
        }
    };
    let range = GraphicRange {
        end_frame: range.end_frame.min(program.frame_count),
        ..range
    };
    if range.start_frame >= range.end_frame {
        return Err("Graphic range falls outside the approved frame clock".into());
    }
    Ok(range)
}

pub(super) fn inspect(
    doc: &Document,
    program: &EpisodeResolution,
    item: &EpisodeGraphic,
    captions: &[(u64, u64)],
) -> GraphicStatus {
    let mut diagnostics = Vec::new();
    let (placement, resolved_style, resolved_brand) =
        item.spec.resolve_brand(doc, &mut diagnostics);
    let range = match item.pin {
        Some(pin) => {
            let clipped = GraphicRange {
                end_frame: pin.end_frame.min(program.frame_count),
                ..pin
            };
            if clipped != pin {
                diagnostics.push("Pinned range exceeds the approved duration".into())
            }
            (clipped.start_frame < clipped.end_frame).then_some(clipped)
        }
        None => match resolve(doc, program, &item.spec.anchor) {
            Ok(range) => {
                if range != item.original_range {
                    diagnostics.push("Attached graphic moved with the approved cut".into())
                }
                Some(range)
            }
            Err(error) => {
                diagnostics.push(error);
                None
            }
        },
    };
    let extents = item
        .spec
        .keys
        .iter()
        .map(|key| (i32::from(key.x), i32::from(key.y)))
        .chain([(0, 0)]);
    let mut low = false;
    let mut unsafe_area = false;
    for (x, y) in extents {
        let left = i32::from(placement.x) + x;
        let top = i32::from(placement.y) + y;
        let right = left + i32::from(placement.width);
        let bottom = top + i32::from(placement.height);
        low |= bottom > 800;
        unsafe_area |= left < 50 || top < 50 || right > 950 || bottom > 950;
    }
    // The box of a scene is its canvas, which is mostly empty.
    if let GraphicContent::Scene(scene) = &item.spec.content {
        (low, unsafe_area) = (false, false);
        match doc.episode_scene(scene) {
            Ok(document)
                if range
                    .is_some_and(|range| scene.is_cut_short(document, range, program.clock)) =>
            {
                diagnostics.push("The scene is longer than the graphic, so its end is cut".into());
            }
            Ok(_) => {}
            Err(error) => diagnostics.push(error),
        }
    }
    if unsafe_area {
        diagnostics.push("Graphic or animation goes outside the title-safe area".into());
    }
    if low && let Some(span) = range {
        let time = |frame| {
            (u128::from(frame) * 1_000_000 * u128::from(program.clock.denominator)
                / u128::from(program.clock.numerator)) as u64
        };
        if captions
            .iter()
            .any(|&(start, end)| start < time(span.end_frame) && end > time(span.start_frame))
        {
            diagnostics.push("Graphic enters the caption area during a cue".into());
        }
    }
    GraphicStatus {
        item: item.clone(),
        range,
        placement,
        resolved_style,
        resolved_brand,
        diagnostics,
    }
}

impl Document {
    /// Renders an approved overlay over an independently verified recording frame.
    pub fn preview_episode_graphics_source(
        &self,
        root: &crate::recordings::RecordingRoot,
        frame: u32,
        [width, height]: [u32; 2],
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let program = self
            .resolve_episode_program()?
            .ok_or("Apply an approved episode first")?;
        let picture =
            self.episode_preview_picture(root, &program, frame, [width, height], cancelled)?;
        EpisodeGraphicsCompositor::new(self, &program)?
            .preview_on_picture(frame, width, height, &picture)
    }

    fn episode_scene(&self, scene: &SceneInsert) -> Result<&Document, String> {
        self.episode
            .as_deref()
            .ok_or("Apply an approved episode first")?
            .scenes
            .document(scene)
    }

    pub fn episode_graphics(&self) -> &[EpisodeGraphic] {
        self.episode
            .as_ref()
            .map_or(&[], |episode| episode.graphics.as_slice())
    }

    pub fn inspect_episode_graphics(&self) -> Result<Vec<GraphicStatus>, String> {
        let program = self
            .resolve_episode_program()?
            .ok_or("Apply an approved episode before placing graphics")?;
        let captions = self.preview_episode_publication().map_or_else(
            |_| Vec::new(),
            |preview| {
                preview
                    .cues
                    .into_iter()
                    .filter(|cue| !cue.repeats_a_graphic())
                    .map(|cue| (cue.cue.start_us, cue.cue.end_us))
                    .collect::<Vec<_>>()
            },
        );
        Ok(self
            .episode_graphics()
            .iter()
            .map(|item| inspect(self, &program, item, &captions))
            .collect())
    }

    pub(crate) fn validate_episode_graphics(&self) -> Result<(), String> {
        let items = self.episode_graphics();
        if items.len() > MAX_GRAPHICS {
            return Err("An episode can hold up to 64 graphics".into());
        }
        let mut ids = BTreeSet::new();
        for item in items {
            item.spec.validate()?;
            if let GraphicContent::Product { insert } = &item.spec.content {
                let image = self
                    .assets
                    .image(&insert.asset)
                    .ok_or("Missing approved product insert PNG")?;
                if (image.width, image.height) != (insert.width, insert.height) {
                    return Err("Product insert dimensions disagree with its PNG asset".into());
                }
            }
            if let GraphicContent::Scene(scene) = &item.spec.content {
                self.episode_scene(scene)?;
            }
            for font in item.spec.local_fonts() {
                self.font_assets.require_font(font)?;
            }
            if item.original_range.start_frame >= item.original_range.end_frame
                || item.pin.is_some_and(|pin| pin.start_frame >= pin.end_frame)
                || !ids.insert(&item.spec.id)
            {
                return Err("Invalid saved graphic range or duplicate ID".into());
            }
        }
        Ok(())
    }

    pub(crate) fn edit_episode_graphics(&mut self, edit: GraphicEdit) -> Result<(), String> {
        let program = self
            .resolve_episode_program()?
            .ok_or("Apply an approved episode before placing graphics")?;
        let mut episode = self
            .episode
            .as_deref()
            .cloned()
            .ok_or("Apply an approved episode first")?;
        match edit {
            GraphicEdit::Set {
                mut spec,
                replace,
                scene: file,
            } => {
                spec.validate()?;
                if let GraphicContent::Scene(scene) = &mut spec.content {
                    if let Some(file) = file {
                        let source = episode.scenes.embed(&file);
                        scene.source =
                            Some(source.map_err(|error| format!("{}: {error}", scene.file))?);
                    }
                    scene.resolved(&episode.scenes)?;
                }
                if let GraphicContent::Product { insert } = &spec.content
                    && self.inspect_product_insert(&spec.id).ok() != Some(insert)
                {
                    return Err("Preview and approve a rendered Sculpt view to create or refresh a product insert".into());
                }
                if let Some(item) = episode
                    .graphics
                    .iter_mut()
                    .find(|item| item.spec.id == spec.id)
                {
                    if !replace {
                        return Err(
                            "Graphic ID already exists. Confirm replacement to continue".into()
                        );
                    }
                    if item.pin.is_none() {
                        item.original_range = resolve(self, &program, &spec.anchor)?;
                    }
                    item.spec = *spec;
                } else {
                    let original_range = resolve(self, &program, &spec.anchor)?;
                    episode.graphics.push(EpisodeGraphic {
                        spec: *spec,
                        original_range,
                        pin: None,
                    });
                }
            }
            GraphicEdit::Pin { id, pinned } => {
                let item = episode
                    .graphics
                    .iter_mut()
                    .find(|item| item.spec.id == id)
                    .ok_or("Unknown graphics ID")?;
                item.pin = if pinned {
                    Some(
                        inspect(self, &program, item, &[])
                            .range
                            .ok_or("Graphic has no frame range to pin")?,
                    )
                } else {
                    None
                };
            }
            GraphicEdit::Remove { id } => {
                let index = episode
                    .graphics
                    .iter()
                    .position(|item| item.spec.id == id)
                    .ok_or("Unknown graphics ID")?;
                episode.graphics.remove(index);
            }
        }
        let used = episode
            .graphics
            .iter()
            .filter_map(|item| match &item.spec.content {
                GraphicContent::Scene(scene) => scene.source.as_deref(),
                _ => None,
            })
            .collect();
        episode.scenes.keep(&used);
        self.episode = Some(Arc::new(episode));
        self.refresh_raster_assets()?;
        self.validate_episode_graphics()
    }
}
