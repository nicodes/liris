//! Native slide masters and layered text-placeholder settings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Deck, Document, MAX_SLIDE_FIELD_BYTES, Slide,
    artwork::{HEIGHT, Palette, WIDTH},
};
use crate::{present, valid_layer_id};

const MAX_THEMES: usize = 16;
pub(super) const MAX_MASTERS: usize = 16;
const MAX_LAYOUTS: usize = 48;
const MAX_SLOTS: usize = 16;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Masters {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) exchange_warnings: Vec<String>,
    #[serde(default)]
    pub(super) themes: BTreeMap<String, Theme>,
    #[serde(default)]
    pub(super) masters: BTreeMap<String, Master>,
    #[serde(default)]
    pub(super) layouts: BTreeMap<String, Layout>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Theme {
    pub(super) name: String,
    pub(super) background: String,
    pub(super) ink: String,
    pub(super) accent: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Master {
    pub(super) name: String,
    pub(super) theme: Option<String>,
    #[serde(default)]
    pub(super) slots: BTreeMap<String, Slot>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Layout {
    pub(super) name: String,
    pub(super) master: String,
    #[serde(default)]
    pub(super) background: Option<String>,
    #[serde(default)]
    pub(super) slots: BTreeMap<String, Patch>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) title_slide: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Kind {
    Title,
    #[default]
    Body,
    Text,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Font {
    #[default]
    Sans,
    Serif,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Vertical {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Slot {
    pub(super) kind: Kind,
    pub(super) bounds: [f32; 4],
    pub(super) font: Font,
    pub(super) size: f32,
    pub(super) color: String,
    pub(super) align: Align,
    pub(super) vertical: Vertical,
    pub(super) visible: bool,
}

impl Default for Slot {
    fn default() -> Self {
        Self {
            kind: Kind::Body,
            bounds: [72.0, 142.0, 816.0, 300.0],
            font: Font::Sans,
            size: 26.0,
            color: "ink".into(),
            align: Align::Left,
            vertical: Vertical::Top,
            visible: true,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Patch {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) kind: Option<Kind>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) bounds: Option<[f32; 4]>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) font: Option<Font>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) size: Option<f32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) color: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) align: Option<Align>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) vertical: Option<Vertical>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) visible: Option<bool>,
}

impl Patch {
    fn merge(&mut self, patch: Self) {
        macro_rules! overlay {
            ($($field:ident),+) => { $(if patch.$field.is_some() { self.$field = patch.$field; })+ }
        }
        overlay!(kind, bounds, font, size, color, align, vertical, visible);
    }

    pub(super) fn apply(&self, slot: &mut Slot) {
        macro_rules! overlay {
            ($($field:ident),+) => { $(if let Some(value) = &self.$field { slot.$field = value.clone(); })+ }
        }
        overlay!(kind, bounds, font, size, color, align, vertical, visible);
    }

    pub(super) fn empty(&self) -> bool {
        self.kind.is_none()
            && self.bounds.is_none()
            && self.font.is_none()
            && self.size.is_none()
            && self.color.is_none()
            && self.align.is_none()
            && self.vertical.is_none()
            && self.visible.is_none()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub(super) struct Local {
    pub(super) layout: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) background: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) slots: BTreeMap<String, Patch>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) text: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct ResolvedSlot<'a> {
    #[serde(flatten)]
    pub(super) slot: Slot,
    pub(super) text: &'a str,
    pub(super) layout_override: bool,
    pub(super) local_override: bool,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct Resolved<'a> {
    pub(super) theme: Option<&'a str>,
    pub(super) master: &'a str,
    pub(super) layout: &'a str,
    pub(super) background: String,
    pub(super) slots: BTreeMap<String, ResolvedSlot<'a>>,
}

impl Slot {
    pub(super) fn validate(&self) -> Result<(), String> {
        let [x, y, w, h] = self.bounds;
        if !self.bounds.into_iter().all(f32::is_finite)
            || x < 0.0
            || y < 0.0
            || w < 1.0
            || h < 1.0
            || x + w > WIDTH as f32 + 0.001
            || y + h > HEIGHT as f32 + 0.001
        {
            return Err("placeholder bounds must fit within the 960 × 540 point slide".into());
        }
        if !(6.0..=144.0).contains(&self.size) {
            return Err("placeholder size must be between 6 and 144 points".into());
        }
        if !matches!(self.color.as_str(), "ink" | "accent" | "background")
            && !valid_color(&self.color)
        {
            return Err("placeholder color must be ink, accent, background or #RRGGBB".into());
        }
        Ok(())
    }
}

fn valid_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}

fn validate_id(value: &str) -> Result<(), String> {
    if !valid_layer_id(value) || value.len() > 64 {
        return Err(format!(
            "invalid slide master, layout, theme or placeholder ID {value:?}"
        ));
    }
    Ok(())
}

fn validate_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return Err("slide master, layout and theme names must contain 1–128 UTF-8 bytes".into());
    }
    Ok(())
}

fn validate_background(value: Option<&str>) -> Result<(), String> {
    if value.is_some_and(|value| {
        !matches!(value, "background" | "ink" | "accent") && !valid_color(value)
    }) {
        return Err("slide background must be background, ink, accent or #RRGGBB".into());
    }
    Ok(())
}

fn validate_text(value: &str) -> Result<(), String> {
    if value.len() > MAX_SLIDE_FIELD_BYTES
        || value
            .chars()
            .any(|value| value.is_control() && !matches!(value, '\n' | '\r' | '\t'))
    {
        return Err(
            "placeholder text exceeds its UTF-8 budget or contains an invalid control character"
                .into(),
        );
    }
    Ok(())
}

impl Masters {
    pub(super) fn is_empty(&self) -> bool {
        self.themes.is_empty()
            && self.masters.is_empty()
            && self.layouts.is_empty()
            && self.exchange_warnings.is_empty()
    }

    pub(super) fn validate(&self, slides: &[Slide]) -> Result<(), String> {
        if self.themes.len() > MAX_THEMES
            || self.masters.len() > MAX_MASTERS
            || self.layouts.len() > MAX_LAYOUTS
        {
            return Err(
                "slide decks support up to 16 named themes, 16 masters and 48 custom layouts"
                    .into(),
            );
        }
        if self.exchange_warnings.len() > 64
            || self
                .exchange_warnings
                .iter()
                .any(|warning| warning.len() > 256)
        {
            return Err("slide exchange warnings exceed the deck limit".into());
        }
        for (id, theme) in &self.themes {
            validate_id(id)?;
            validate_name(&theme.name)?;
            if ![&theme.background, &theme.ink, &theme.accent]
                .into_iter()
                .all(|value| valid_color(value))
            {
                return Err("slide theme colors must be #RRGGBB".into());
            }
        }
        for (id, master) in &self.masters {
            validate_id(id)?;
            validate_name(&master.name)?;
            if master
                .theme
                .as_ref()
                .is_some_and(|theme| !self.themes.contains_key(theme))
            {
                return Err(format!("master {id:?} references an unknown slide theme"));
            }
            if master.slots.len() > MAX_SLOTS {
                return Err("slide masters support up to 16 text placeholders".into());
            }
            for (key, slot) in &master.slots {
                validate_id(key)?;
                slot.validate()?;
            }
        }
        for (id, layout) in &self.layouts {
            validate_id(id)?;
            validate_name(&layout.name)?;
            validate_background(layout.background.as_deref())?;
            let (_, slots) = self.layout_slots(layout)?;
            for slot in slots.values() {
                slot.validate()?;
            }
        }
        for slide in slides {
            if let Some(local) = &slide.custom {
                let layout = self
                    .layouts
                    .get(&local.layout)
                    .ok_or_else(|| format!("slide {:?} uses an unknown custom layout", slide.id))?;
                let (_, mut slots) = self.layout_slots(layout)?;
                validate_background(local.background.as_deref())?;
                for link in &slide.links {
                    if let super::links::Target::Text { field, .. } = &link.target
                        && !slots.contains_key(field)
                    {
                        return Err(format!(
                            "Remove the web link before removing placeholder {field:?}"
                        ));
                    }
                }
                if local.slots.len() > MAX_SLOTS || local.text.len() > MAX_SLOTS {
                    return Err("slides support up to 16 text placeholders".into());
                }
                for (id, patch) in &local.slots {
                    if patch.kind.is_some() {
                        return Err(
                            "slide-local settings cannot change the placeholder role".into()
                        );
                    }
                    let slot = slots.get_mut(id).ok_or_else(|| {
                        format!("slide {:?} uses a missing placeholder {id:?}", slide.id)
                    })?;
                    patch.apply(slot);
                    slot.validate()?;
                }
                for (id, text) in &local.text {
                    if !slots.contains_key(id)
                        || matches!(id.as_str(), "title" | "body" | "secondary")
                    {
                        return Err(format!("invalid extra slide placeholder {id:?}"));
                    }
                    validate_text(text)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn layout_slots<'a>(
        &'a self,
        layout: &Layout,
    ) -> Result<(&'a Master, BTreeMap<String, Slot>), String> {
        let master = self
            .masters
            .get(&layout.master)
            .ok_or_else(|| format!("unknown slide master {:?}", layout.master))?;
        let mut slots = master.slots.clone();
        if layout.slots.len() > MAX_SLOTS {
            return Err("slide layouts support up to 16 text placeholders".into());
        }
        for (id, patch) in &layout.slots {
            validate_id(id)?;
            if !slots.contains_key(id) && patch.bounds.is_none() {
                return Err(format!("new layout placeholder {id:?} needs bounds"));
            }
            patch.apply(slots.entry(id.clone()).or_default());
        }
        if slots.len() > MAX_SLOTS {
            return Err("slide layouts support up to 16 text placeholders".into());
        }
        Ok((master, slots))
    }

    pub(super) fn resolve<'a>(
        &'a self,
        deck: &Deck,
        slide: &'a Slide,
    ) -> Result<Option<Resolved<'a>>, String> {
        let Some(local) = &slide.custom else {
            return Ok(None);
        };
        let layout = self
            .layouts
            .get(&local.layout)
            .ok_or("missing slide layout")?;
        let (master, slots) = self.layout_slots(layout)?;
        let builtin = Palette::from(deck.theme);
        let theme = master.theme.as_ref().and_then(|id| self.themes.get(id));
        let ink = theme
            .map(|theme| theme.ink.clone())
            .unwrap_or_else(|| format!("#{}", builtin.ink));
        let accent = theme
            .map(|theme| theme.accent.clone())
            .unwrap_or_else(|| format!("#{}", builtin.accent));
        let base = theme
            .map(|theme| theme.background.clone())
            .unwrap_or_else(|| format!("#{}", builtin.background));
        let background = match local.background.as_deref().or(layout.background.as_deref()) {
            None | Some("background") => base,
            Some("ink") => ink.clone(),
            Some("accent") => accent.clone(),
            Some(value) => value.into(),
        };
        let slots = slots
            .into_iter()
            .map(|(id, mut slot)| {
                let local_patch = local.slots.get(&id);
                if let Some(patch) = local_patch {
                    patch.apply(&mut slot);
                }
                slot.color = match slot.color.as_str() {
                    "background" => background.clone(),
                    "ink" => ink.clone(),
                    "accent" => accent.clone(),
                    _ => slot.color,
                };
                let text = match id.as_str() {
                    "title" => slide.title.as_str(),
                    "body" => slide.body.as_str(),
                    "secondary" => slide.secondary.as_str(),
                    _ => local.text.get(&id).map_or("", String::as_str),
                };
                let layout_override = layout.slots.contains_key(&id);
                (
                    id,
                    ResolvedSlot {
                        slot,
                        text,
                        layout_override,
                        local_override: local_patch.is_some(),
                    },
                )
            })
            .collect();
        Ok(Some(Resolved {
            theme: master.theme.as_deref(),
            master: &layout.master,
            layout: &local.layout,
            background,
            slots,
        }))
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum MasterEdit {
    SetTheme {
        id: String,
        theme: Theme,
    },
    RemoveTheme {
        id: String,
    },
    SetMaster {
        id: String,
        name: String,
        theme: Option<String>,
    },
    RemoveMaster {
        id: String,
    },
    SetMasterPlaceholder {
        master: String,
        id: String,
        slot: Slot,
    },
    RemoveMasterPlaceholder {
        master: String,
        id: String,
    },
    SetLayout {
        id: String,
        name: String,
        master: String,
        background: Option<String>,
    },
    RemoveLayout {
        id: String,
    },
    SetLayoutPlaceholder {
        layout: String,
        id: String,
        patch: Patch,
    },
    ResetLayoutPlaceholder {
        layout: String,
        id: String,
    },
    UseLayout {
        slide: String,
        layout: Option<String>,
    },
    SetSlidePlaceholder {
        slide: String,
        id: String,
        #[serde(default)]
        patch: Patch,
        text: Option<String>,
    },
    ResetSlidePlaceholder {
        slide: String,
        id: String,
    },
    SetSlideBackground {
        slide: String,
        background: Option<String>,
    },
}

impl Document {
    pub(crate) fn edit_slide_master(&mut self, edit: MasterEdit) -> Result<(), String> {
        let deck = self.deck_or_create();
        match edit {
            MasterEdit::SetTheme { id, theme } => {
                deck.masters.themes.insert(id, theme);
            }
            MasterEdit::RemoveTheme { id } => remove(&mut deck.masters.themes, &id)?,
            MasterEdit::SetMaster { id, name, theme } => {
                let master = deck.masters.masters.entry(id).or_insert_with(|| Master {
                    name: String::new(),
                    theme: None,
                    slots: default_slots(),
                });
                master.name = name;
                master.theme = theme;
            }
            MasterEdit::RemoveMaster { id } => remove(&mut deck.masters.masters, &id)?,
            MasterEdit::SetMasterPlaceholder { master, id, slot } => {
                get(&mut deck.masters.masters, &master)?
                    .slots
                    .insert(id, slot);
            }
            MasterEdit::RemoveMasterPlaceholder { master, id } => {
                remove(&mut get(&mut deck.masters.masters, &master)?.slots, &id)?
            }
            MasterEdit::SetLayout {
                id,
                name,
                master,
                background,
            } => {
                let layout = deck.masters.layouts.entry(id).or_insert_with(|| Layout {
                    name: String::new(),
                    master: String::new(),
                    background: None,
                    slots: BTreeMap::new(),
                    title_slide: false,
                });
                layout.name = name;
                layout.master = master;
                layout.background = background;
            }
            MasterEdit::RemoveLayout { id } => remove(&mut deck.masters.layouts, &id)?,
            MasterEdit::SetLayoutPlaceholder { layout, id, patch } => {
                if patch.empty() {
                    return Err("a layout placeholder edit needs at least one setting".into());
                }
                get(&mut deck.masters.layouts, &layout)?
                    .slots
                    .entry(id)
                    .or_default()
                    .merge(patch);
            }
            MasterEdit::ResetLayoutPlaceholder { layout, id } => {
                remove(&mut get(&mut deck.masters.layouts, &layout)?.slots, &id)?
            }
            MasterEdit::UseLayout { slide, layout } => {
                let index = deck.index(&slide)?;
                let slide = &mut deck.slides[index];
                if let Some(layout) = layout {
                    slide.custom.get_or_insert_with(Local::default).layout = layout;
                } else {
                    if slide.custom.as_ref().is_some_and(|local| {
                        !local.text.is_empty()
                            || !local.slots.is_empty()
                            || local.background.is_some()
                    }) {
                        return Err("clear local placeholders and background before returning to a built-in layout".into());
                    }
                    slide.custom = None;
                }
            }
            MasterEdit::SetSlidePlaceholder {
                slide,
                id,
                patch,
                text,
            } => {
                let index = deck.index(&slide)?;
                let slide = &mut deck.slides[index];
                let before = slide.clone();
                let local = slide
                    .custom
                    .as_mut()
                    .ok_or("choose a custom layout before editing slide placeholders")?;
                let layout = deck
                    .masters
                    .layouts
                    .get(&local.layout)
                    .ok_or("missing slide layout")?;
                if !deck.masters.layout_slots(layout)?.1.contains_key(&id) {
                    return Err(format!("unknown placeholder {id:?} on the slide layout"));
                }
                if patch.empty() && text.is_none() {
                    return Err("a slide placeholder edit needs text or a local setting".into());
                }
                if !patch.empty() {
                    local.slots.entry(id.clone()).or_default().merge(patch);
                }
                if let Some(text) = text {
                    match id.as_str() {
                        "title" => slide.title = text,
                        "body" => slide.body = text,
                        "secondary" => slide.secondary = text,
                        _ if text.is_empty() => {
                            local.text.remove(&id);
                        }
                        _ => {
                            local.text.insert(id, text);
                        }
                    }
                }
                slide.keep_linked_text(&before)?;
            }
            MasterEdit::ResetSlidePlaceholder { slide, id } => {
                let index = deck.index(&slide)?;
                let local = deck.slides[index]
                    .custom
                    .as_mut()
                    .ok_or("slide has no custom layout")?;
                remove(&mut local.slots, &id)?;
            }
            MasterEdit::SetSlideBackground { slide, background } => {
                let index = deck.index(&slide)?;
                let local = deck.slides[index]
                    .custom
                    .as_mut()
                    .ok_or("slide has no custom layout")?;
                local.background = background;
            }
        }
        Ok(())
    }

    /// Reads saved master definitions and, optionally, one slide's effective placeholder settings.
    pub fn read_slide_masters(&self, id: Option<&str>) -> Result<Value, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let active = id
            .map(|id| {
                deck.index(id)
                    .and_then(|index| deck.masters.resolve(deck, &deck.slides[index]))
            })
            .transpose()?
            .flatten();
        Ok(
            json!({"size":[WIDTH,HEIGHT],"themes":deck.masters.themes,"masters":deck.masters.masters,"layouts":deck.masters.layouts,"selected":active,"exchange_warnings":deck.masters.exchange_warnings}),
        )
    }
}

fn default_slots() -> BTreeMap<String, Slot> {
    BTreeMap::from([
        (
            "title".into(),
            Slot {
                kind: Kind::Title,
                bounds: [72.0, 48.0, 816.0, 86.0],
                font: Font::Serif,
                size: 52.0,
                ..Slot::default()
            },
        ),
        ("body".into(), Slot::default()),
    ])
}

fn get<'a, T>(map: &'a mut BTreeMap<String, T>, id: &str) -> Result<&'a mut T, String> {
    map.get_mut(id)
        .ok_or_else(|| format!("unknown slide master or layout {id:?}"))
}

fn remove<T>(map: &mut BTreeMap<String, T>, id: &str) -> Result<(), String> {
    map.remove(id)
        .map(|_| ())
        .ok_or_else(|| format!("unknown slide master, theme, layout or placeholder {id:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::docs::slides::{PowerPointFormat, SlideImageFormat, SlidePdfOptions};

    fn fixture() -> Document {
        let mut doc = Document::new_docs().unwrap();
        doc.edit(&[
            json!({"op":"add_slide","id":"field-slide","title":"Field station","body":"Frozen transect","notes":"Check the wind record.\nTwo observers."}),
            json!({"op":"add_slide","id":"move-slide","title":"North drainage","body":"Site two","after":"field-slide"}),
            json!({"op":"add_slide","id":"evening-slide","title":"Evening ridge","body":"Survey memory","after":"move-slide"}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-theme","id":"ridge","theme":{"name":"Ridge palette","background":"#f7f1e5","ink":"#232b3d","accent":"#206064"}}}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-theme","id":"midnight","theme":{"name":"Evening palette","background":"#202b42","ink":"#f0f1ee","accent":"#aac9ee"}}}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-master","id":"field","name":"Field survey","theme":"ridge"}}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-master","id":"evening","name":"Evening","theme":"midnight"}}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-layout","id":"observations","name":"Field Station","master":"field"}}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-layout","id":"closing","name":"Closing notes","master":"evening"}}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-layout-placeholder","layout":"observations","id":"body","patch":{"bounds":[88,168,480,100]}}}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-layout-placeholder","layout":"observations","id":"sidebar","patch":{"kind":"text","bounds":[610,168,260,100],"color":"accent"}}}),
            json!({"op":"edit_slide_master","edit":{"kind":"use-layout","slide":"field-slide","layout":"observations"}}),
            json!({"op":"edit_slide_master","edit":{"kind":"use-layout","slide":"move-slide","layout":"observations"}}),
            json!({"op":"edit_slide_master","edit":{"kind":"use-layout","slide":"evening-slide","layout":"closing"}}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-slide-placeholder","slide":"field-slide","id":"sidebar","text":"Station 02"}}),
        ]).unwrap();
        doc
    }

    #[test]
    fn masters_resolve_inheritance_local_reset_and_native_exports() {
        let mut doc = fixture();
        let read = |doc: &Document, id: &str| {
            doc.read_slide_masters(Some(id)).unwrap()["selected"].clone()
        };
        assert_eq!(
            read(&doc, "field-slide")["slots"]["body"]["bounds"],
            json!([88.0, 168.0, 480.0, 100.0])
        );
        assert_eq!(read(&doc, "evening-slide")["background"], "#202b42");
        doc.edit(&[
            json!({"op":"edit_slide_master","edit":{"kind":"set-slide-placeholder","slide":"field-slide","id":"body","patch":{"bounds":[155,234,430,110]}}}),
            json!({"op":"edit_slide_master","edit":{"kind":"set-layout-placeholder","layout":"observations","id":"body","patch":{"bounds":[132,192,450,112]}}}),
        ]).unwrap();
        assert_eq!(
            read(&doc, "field-slide")["slots"]["body"]["bounds"],
            json!([155.0, 234.0, 430.0, 110.0])
        );
        assert_eq!(
            read(&doc, "move-slide")["slots"]["body"]["bounds"],
            json!([132.0, 192.0, 450.0, 112.0])
        );
        doc.edit(&[json!({"op":"edit_slide_master","edit":{"kind":"reset-slide-placeholder","slide":"field-slide","id":"body"}})]).unwrap();
        assert_eq!(
            read(&doc, "field-slide")["slots"]["body"]["bounds"],
            json!([132.0, 192.0, 450.0, 112.0])
        );
        assert_eq!(
            read(&doc, "field-slide")["slots"]["body"]["text"],
            "Frozen transect"
        );
        let png = doc
            .render_slide("field-slide", 1, SlideImageFormat::Png)
            .unwrap();
        assert!(png.starts_with(b"\x89PNG"));
        let pdf = doc.export_slides_pdf(SlidePdfOptions::default()).unwrap();
        assert!(pdf.starts_with(b"%PDF-1.7"));
        assert!(
            doc.edit(&[
                json!({"op":"edit_slide_master","edit":{"kind":"remove-master","id":"field"}})
            ])
            .is_err()
        );
        assert!(doc.edit(&[json!({"op":"edit_slide_master","edit":{"kind":"set-slide-placeholder","slide":"field-slide","id":"unknown","text":"Unbound"}})]).is_err());
        assert!(doc.edit(&[json!({"op":"edit_slide_master","edit":{"kind":"set-layout-placeholder","layout":"observations","id":"body","patch":{"bounds":[959,539,5,5]}}})]).is_err());
    }

    #[test]
    fn masters_survive_editable_powerpoint_presentation_template_and_show() {
        let mut doc = fixture();
        doc.edit(&[json!({"op":"edit_slide_master","edit":{"kind":"set-slide-placeholder","slide":"field-slide","id":"body","patch":{"bounds":[155,234,430,110]}}})]).unwrap();
        for kind in [
            PowerPointFormat::Presentation,
            PowerPointFormat::Template,
            PowerPointFormat::Show,
        ] {
            let encoded = doc.export_powerpoint(false, kind).unwrap();
            assert_eq!(encoded, doc.export_powerpoint(false, kind).unwrap());
            let opened = Document::from_pptx(&encoded).unwrap();
            let opened_masters = opened.read_slide_masters(Some("slide-1")).unwrap();
            assert_eq!(opened_masters["masters"].as_object().unwrap().len(), 2);
            let selected = opened_masters["selected"].clone();
            assert_eq!(
                selected["slots"]["body"]["bounds"],
                json!([155.0, 234.0, 430.0, 110.0])
            );
            assert_eq!(selected["slots"]["body"]["local_override"], true);
            assert_eq!(selected["slots"]["sidebar"]["text"], "Station 02");
            assert_eq!(
                opened.slides(false)["slides"][0]["notes"],
                "Check the wind record.\nTwo observers."
            );
            assert_eq!(
                opened.read_slide_masters(Some("slide-3")).unwrap()["selected"]["background"],
                "#202b42"
            );
        }
    }
    #[test]
    fn a_six_layout_custom_template_keeps_its_master_on_reopen() {
        let mut doc = Document::new_docs().unwrap();
        let master = json!({"op":"edit_slide_master","edit":{"kind":"set-master","id":"field","name":"Field survey"}});
        let mut edits = vec![master];
        for index in 0..6 {
            edits.push(json!({"op":"edit_slide_master","edit":{"kind":"set-layout","id":format!("layout-{index}"),"name":format!("Station {index}"),"master":"field"}}));
        }
        doc.edit(&edits).unwrap();
        let file = doc
            .export_powerpoint(false, PowerPointFormat::Template)
            .unwrap();
        let opened = Document::from_pptx(&file).unwrap();
        let masters = opened.read_slide_masters(None).unwrap();
        assert_eq!(masters["layouts"].as_object().unwrap().len(), 6);
        assert_eq!(masters["masters"]["master-1"]["name"], "Field survey");
    }
}
