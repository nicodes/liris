use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    Document,
    groups::{Hierarchy, Node},
};

use super::{PreparedPenpot, valid_id};

const MAX_LIBRARIES: usize = 32;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub(crate) struct LibraryOrigins(BTreeMap<String, LibraryVersion>);

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct LibraryVersion {
    name: String,
    components: BTreeMap<String, ComponentVersion>,
    colors: BTreeMap<String, ColorVersion>,
    modes: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ComponentVersion {
    name: String,
    fingerprint: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct ColorVersion {
    name: String,
    values: BTreeMap<String, String>,
}

/// Read-only review of an explicit Penpot library refresh.
#[derive(Debug, Serialize)]
pub struct LibraryRefreshReport {
    pub library: String,
    pub name: String,
    pub tracking: bool,
    pub changed: bool,
    pub added: BTreeSet<String>,
    pub updated: BTreeSet<String>,
    pub retained: BTreeSet<String>,
    pub conflicts: BTreeSet<String>,
    pub warnings: BTreeSet<String>,
    pub instances: usize,
}

impl LibraryOrigins {
    pub(crate) fn tracks_component(&self, id: &str) -> bool {
        self.0
            .values()
            .any(|library| library.components.contains_key(id))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.0.len() > MAX_LIBRARIES {
            return Err(format!(
                "Canvas supports at most {MAX_LIBRARIES} tracked Penpot libraries"
            ));
        }
        let mut components = BTreeSet::new();
        let mut colors = BTreeSet::new();
        let mut modes = BTreeSet::new();
        for (source, version) in &self.0 {
            if !valid_id(source)
                || version.components.len() > 32
                || version.modes.len() > crate::color_tokens::MAX_COLOR_MODES
                || version.colors.len() > super::MAX_SHAPES
            {
                return Err("invalid tracked Penpot library".into());
            }
            super::label(&version.name)?;
            for (id, component) in &version.components {
                if !crate::valid_layer_id(id)
                    || !components.insert(id)
                    || !crate::raster::valid_digest(&component.fingerprint)
                {
                    return Err("invalid or shared Penpot library component".into());
                }
                super::label(&component.name)?;
            }
            for (id, color) in &version.colors {
                if !crate::valid_layer_id(id)
                    || !colors.insert(id)
                    || color.values.len() > version.modes.len() + 1
                    || !color.values.contains_key("base")
                {
                    return Err("invalid or shared Penpot library color".into());
                }
                super::label(&color.name)?;
                for (mode, value) in &color.values {
                    if (mode != "base" && !version.modes.contains_key(mode))
                        || !crate::valid_hex_paint(value)
                    {
                        return Err("invalid tracked Penpot library color mode".into());
                    }
                }
            }
            for (id, name) in &version.modes {
                if !crate::valid_layer_id(id) || id == "base" || !modes.insert(id) {
                    return Err("invalid or shared Penpot library mode".into());
                }
                super::label(name)?;
            }
        }
        Ok(())
    }
}

impl LibraryVersion {
    fn read(doc: &Document, name: &str) -> Result<Self, String> {
        let hierarchy = Hierarchy::new(doc)?;
        let components = doc
            .components
            .definitions
            .keys()
            .map(|id| Ok((id.clone(), component_version(doc, &hierarchy, id)?)))
            .collect::<Result<_, String>>()?;
        let colors = doc
            .color_tokens
            .iter()
            .map(|token| {
                let values = std::iter::once(("base".into(), token.value.clone()))
                    .chain(
                        doc.color_modes
                            .iter()
                            .map(|mode| (mode.id.clone(), mode.values[&token.id].clone())),
                    )
                    .collect();
                (
                    token.id.clone(),
                    ColorVersion {
                        name: token.name.clone(),
                        values,
                    },
                )
            })
            .collect();
        Ok(Self {
            name: name.into(),
            components,
            colors,
            modes: doc
                .color_modes
                .iter()
                .map(|mode| (mode.id.clone(), mode.name.clone()))
                .collect(),
        })
    }
}

fn component_version(
    doc: &Document,
    hierarchy: &Hierarchy<'_>,
    id: &str,
) -> Result<ComponentVersion, String> {
    let definition = &doc.components.definitions[id];
    let mut nodes = BTreeMap::new();
    for variant in definition.variants.values() {
        for node in variant.nodes.values() {
            let value = match hierarchy.nodes[node.as_str()] {
                Node::Layer(index) => {
                    let mut layer = doc.layers[index].clone();
                    if layer.fill_token.is_some() {
                        layer.fill.clear();
                    }
                    if layer.stroke_token.is_some() {
                        layer.stroke.clear();
                    }
                    serde_json::to_value(layer)
                }
                Node::Group(index) => serde_json::to_value(&doc.groups[index]),
            }
            .map_err(|error| error.to_string())?;
            nodes.insert(node, value);
        }
    }
    let bytes = serde_json::to_vec(&(definition, nodes)).map_err(|error| error.to_string())?;
    Ok(ComponentVersion {
        name: definition.name.clone(),
        fingerprint: crate::raster::digest(&bytes),
    })
}

impl PreparedPenpot {
    fn library_id(&self) -> Result<&str, String> {
        if !self.library_only {
            return Err("Choose a Penpot library for refresh".into());
        }
        self.report
            .source_file
            .as_deref()
            .ok_or_else(|| "Penpot library has no file identity".into())
    }

    pub(super) fn track_import(&self, target: &mut Document) -> Result<(), String> {
        let id = self.library_id()?;
        if target.penpot_libraries.0.contains_key(id) {
            return Err("This Penpot library is already tracked. Use library refresh.".into());
        }
        let version = LibraryVersion::read(&self.document, &self.report.name)?;
        target.penpot_libraries.0.insert(id.into(), version);
        target.penpot_libraries.validate()
    }

    pub(super) fn already_tracked(&self, target: &Document) -> bool {
        self.library_id()
            .is_ok_and(|id| target.penpot_libraries.0.contains_key(id))
    }

    /// Preflights the same validated scene that a revision-guarded library refresh would save.
    pub fn preview_library_refresh(
        &self,
        target: &Document,
    ) -> Result<LibraryRefreshReport, String> {
        self.plan_refresh(target).map(|(report, _)| report)
    }

    pub(crate) fn refresh_library(
        self,
        target: &mut Document,
        allow_loss: bool,
    ) -> Result<(), String> {
        let (report, candidate) = self.plan_refresh(target)?;
        if !report.conflicts.is_empty() {
            return Err(format!(
                "Penpot library conflicts: {}",
                report
                    .conflicts
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        if !allow_loss && !report.warnings.is_empty() {
            return Err(format!(
                "Penpot library refresh requires --allow-loss true. {}",
                report
                    .warnings
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(". ")
            ));
        }
        let candidate = candidate.ok_or("The library has no changes to apply")?;
        *target = candidate;
        Ok(())
    }

    fn plan_refresh(
        &self,
        target: &Document,
    ) -> Result<(LibraryRefreshReport, Option<Document>), String> {
        let source = &self.document;
        let id = self.library_id()?;
        let next = LibraryVersion::read(source, &self.report.name)?;
        let previous = target.penpot_libraries.0.get(id);
        let mut report = LibraryRefreshReport {
            library: id.into(),
            name: self.report.name.clone(),
            tracking: previous.is_none(),
            changed: false,
            added: BTreeSet::new(),
            updated: BTreeSet::new(),
            retained: BTreeSet::new(),
            conflicts: BTreeSet::new(),
            warnings: self.report.warnings.clone(),
            instances: 0,
        };
        let mut candidate = target.clone();
        let Some(previous) = previous else {
            verify_detached_copy(&next, target, &mut report)?;
            if report.conflicts.is_empty() {
                self.track_import(&mut candidate)?;
                report.changed = true;
                return Ok((report, Some(candidate)));
            }
            return Ok((report, None));
        };
        if next == *previous {
            return Ok((report, None));
        }

        // Removed exports remain available to the document and can be updated if published again.
        report.retained.extend(
            previous
                .components
                .iter()
                .filter(|(id, _)| !next.components.contains_key(*id))
                .map(|(_, value)| {
                    format!(
                        "Component {:?} left the source and remains in this project",
                        value.name
                    )
                }),
        );
        report.retained.extend(
            previous
                .colors
                .iter()
                .filter(|(id, _)| !next.colors.contains_key(*id))
                .map(|(_, value)| {
                    format!(
                        "Color {:?} left the source and remains in this project",
                        value.name
                    )
                }),
        );
        report.retained.extend(
            previous
                .modes
                .iter()
                .filter(|(id, _)| !next.modes.contains_key(*id))
                .map(|(_, name)| {
                    format!("Mode {name:?} left the source and remains in this project")
                }),
        );

        let components = plan_components(target, source, previous, &next, &mut report)?;
        apply_colors(&mut candidate, previous, &next, &mut report)?;
        if !report.conflicts.is_empty() {
            return Ok((report, None));
        }
        report.instances = apply_components(&mut candidate, source, &components)?;
        let active = target.active_color_mode.as_deref().unwrap_or("base");
        candidate.use_color_mode(active)?;

        let mut recorded = previous.clone();
        recorded.name = next.name;
        recorded.components.extend(next.components);
        recorded.colors.extend(next.colors);
        recorded.modes.extend(next.modes);
        if recorded == *previous && report.added.is_empty() && report.updated.is_empty() {
            return Ok((report, None));
        }
        candidate.penpot_libraries.0.insert(id.into(), recorded);
        candidate.validate()?;
        candidate.validate_frame_layout()?;
        report.changed = true;
        Ok((report, Some(candidate)))
    }
}

fn verify_detached_copy(
    version: &LibraryVersion,
    doc: &Document,
    report: &mut LibraryRefreshReport,
) -> Result<(), String> {
    let hierarchy = Hierarchy::new(doc)?;
    for (id, expected) in &version.components {
        if !doc.components.definitions.contains_key(id)
            || component_version(doc, &hierarchy, id)? != *expected
        {
            report.conflicts.insert(format!(
                "Component {:?} does not match its saved copy. Supply the original archive first",
                expected.name
            ));
        }
    }
    for (id, expected) in &version.colors {
        if !doc
            .color_tokens
            .iter()
            .any(|token| &token.id == id && token.name == expected.name)
            || expected
                .values
                .iter()
                .any(|(mode, value)| color_value(doc, id, mode) != Some(value))
        {
            report.conflicts.insert(format!(
                "Color {:?} does not match its saved copy. Supply the original archive first",
                expected.name
            ));
        }
    }
    for (id, name) in &version.modes {
        if !doc
            .color_modes
            .iter()
            .any(|mode| &mode.id == id && &mode.name == name)
        {
            report.conflicts.insert(format!(
                "Mode {name:?} does not match its saved copy. Supply the original archive first"
            ));
        }
    }
    Ok(())
}

fn plan_components(
    target: &Document,
    source: &Document,
    previous: &LibraryVersion,
    next: &LibraryVersion,
    report: &mut LibraryRefreshReport,
) -> Result<BTreeSet<String>, String> {
    let hierarchy = Hierarchy::new(target)?;
    let mut operations = BTreeSet::new();
    for (id, updated) in &next.components {
        let old = previous.components.get(id);
        if old == Some(updated) {
            continue;
        }
        let incoming = &source.components.definitions[id];
        let name = format!("Component {:?} ({id})", updated.name);
        let current = target.components.definitions.get(id);
        if let Some(old) = old {
            let Some(current) = current else {
                report
                    .conflicts
                    .insert(format!("{name} was removed in this project"));
                continue;
            };
            if !current.accepts_library_refresh(incoming) {
                report.conflicts.insert(format!(
                    "{name} changed an existing variant's roles, node IDs, or structure"
                ));
                continue;
            }
            let local = component_version(target, &hierarchy, id)?;
            if local != *old && local != *updated {
                report.conflicts.insert(format!(
                    "{name} was edited in both the project and the library"
                ));
                continue;
            }
        } else if current.is_some() {
            report
                .conflicts
                .insert(format!("{name} conflicts with an existing component ID"));
            continue;
        }
        if target
            .components
            .definitions
            .iter()
            .any(|(other, definition)| other != id && definition.name == updated.name)
        {
            report
                .conflicts
                .insert(format!("{name} conflicts with an existing component name"));
            continue;
        }
        let current_nodes: BTreeSet<_> = current
            .into_iter()
            .flat_map(|definition| definition.variants.values())
            .flat_map(|variant| variant.nodes.values())
            .collect();
        let occupied: Vec<_> = incoming
            .variants
            .values()
            .flat_map(|variant| variant.nodes.values())
            .filter(|node| {
                hierarchy.nodes.contains_key(node.as_str()) && !current_nodes.contains(node)
            })
            .collect();
        if !occupied.is_empty() {
            report.conflicts.extend(
                occupied
                    .into_iter()
                    .map(|node| format!("{name} conflicts with existing artwork ID {node:?}")),
            );
            continue;
        }
        if old.is_some() {
            report
                .updated
                .insert(format!("Component {:?}", updated.name));
        } else {
            report.added.insert(format!("Component {:?}", updated.name));
        }
        operations.insert(id.clone());
    }
    Ok(operations)
}

fn color_value<'a>(doc: &'a Document, id: &str, mode: &str) -> Option<&'a String> {
    if mode == "base" {
        doc.color_tokens
            .iter()
            .find(|token| token.id == id)
            .map(|token| &token.value)
    } else {
        doc.color_modes
            .iter()
            .find(|entry| entry.id == mode)?
            .values
            .get(id)
    }
}

fn apply_colors(
    doc: &mut Document,
    previous: &LibraryVersion,
    next: &LibraryVersion,
    report: &mut LibraryRefreshReport,
) -> Result<(), String> {
    let mut added_modes = BTreeSet::new();
    for (id, name) in &next.modes {
        let old = previous.modes.get(id);
        if old == Some(name) {
            continue;
        }
        let current = doc.color_modes.iter().position(|mode| &mode.id == id);
        if doc
            .color_modes
            .iter()
            .any(|mode| &mode.id != id && &mode.name == name)
            || old.is_none() == current.is_some()
        {
            report.conflicts.insert(format!(
                "Color mode {name:?} ({id}) conflicts with a local mode"
            ));
        } else if let Some(index) = current {
            if Some(&doc.color_modes[index].name) == old || &doc.color_modes[index].name == name {
                doc.color_modes[index].name.clone_from(name);
                report.updated.insert(format!("Mode {name:?}"));
            } else {
                report
                    .retained
                    .insert(format!("Mode {name:?} keeps its local name"));
            }
        } else {
            doc.add_color_mode(id.clone(), Some(name.clone()), None)?;
            report.added.insert(format!("Mode {name:?}"));
            added_modes.insert(id.as_str());
        }
    }
    for (id, next_color) in &next.colors {
        let old = previous.colors.get(id);
        let label = format!("Color {:?}", next_color.name);
        let current = doc.color_tokens.iter().position(|token| &token.id == id);
        if old.is_none() == current.is_some() {
            report.conflicts.insert(format!(
                "{label} ({id}) conflicts with a local color ID or removal"
            ));
            continue;
        }
        let update_name = old.is_none_or(|old| old.name != next_color.name);
        if update_name
            && doc
                .color_tokens
                .iter()
                .any(|token| &token.id != id && token.name == next_color.name)
        {
            report
                .conflicts
                .insert(format!("{label} conflicts with an existing color name"));
            continue;
        }
        if let Some(index) = current {
            if update_name {
                let local = &mut doc.color_tokens[index].name;
                if old.is_some_and(|old| &old.name == local) || *local == next_color.name {
                    local.clone_from(&next_color.name);
                    report.updated.insert(label.clone());
                } else {
                    report
                        .retained
                        .insert(format!("{label} keeps its local name"));
                }
            }
        } else {
            doc.add_color(
                id.clone(),
                Some(next_color.name.clone()),
                next_color.values["base"].clone(),
            )?;
            report.added.insert(label.clone());
        }

        for (mode, value) in &next_color.values {
            let mode_name = next.modes.get(mode).map_or("Base", String::as_str);
            let before = old.and_then(|color| color.values.get(mode));
            if before == Some(value) {
                continue;
            }
            let current_value = color_value(doc, id, mode);
            if current_value.is_none() {
                report
                    .conflicts
                    .insert(format!("{label} cannot update missing color mode {mode:?}"));
            } else if old.is_none()
                || added_modes.contains(mode.as_str())
                || current_value == before
                || current_value == Some(value)
            {
                doc.set_color(id, None, Some(value.clone()), Some(mode.clone()))?;
                if old.is_some() {
                    report
                        .updated
                        .insert(format!("{label}, mode {mode_name:?}"));
                }
            } else {
                report.retained.insert(format!(
                    "{label} keeps its local value in mode {mode_name:?}"
                ));
            }
        }
    }
    Ok(())
}

fn apply_components(
    doc: &mut Document,
    source: &Document,
    components: &BTreeSet<String>,
) -> Result<usize, String> {
    if components.is_empty() {
        return Ok(0);
    }
    let mut roots: Vec<_> = Hierarchy::new(doc)?
        .roots(doc)?
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut incoming_nodes = BTreeSet::new();
    for id in components {
        let definition = &source.components.definitions[id];
        for variant in definition.variants.values() {
            incoming_nodes.extend(variant.nodes.values().map(String::as_str));
        }
        doc.components
            .definitions
            .insert(id.clone(), definition.clone());
    }
    let mut layers = source
        .layers
        .iter()
        .filter(|layer| incoming_nodes.contains(layer.id.as_str()));
    doc.font_assets.retain_required(
        &source.font_assets,
        layers
            .clone()
            .filter_map(|layer| layer.typography.as_ref().map(|text| text.font.as_str())),
    )?;
    for layer in &mut layers {
        if let Some(current) = doc.layers.iter_mut().find(|current| current.id == layer.id) {
            *current = layer.clone();
        } else {
            doc.layers.push(layer.clone());
        }
    }
    for group in source
        .groups
        .iter()
        .filter(|group| incoming_nodes.contains(group.id.as_str()))
    {
        if let Some(current) = doc.groups.iter_mut().find(|current| current.id == group.id) {
            *current = group.clone();
        } else {
            doc.groups.push(group.clone());
        }
    }
    let original: BTreeSet<_> = roots.iter().cloned().collect();
    roots.extend(
        Hierarchy::new(source)?
            .roots(source)?
            .into_iter()
            .filter(|root| incoming_nodes.contains(root) && !original.contains(*root))
            .map(str::to_owned),
    );
    doc.reorder_leaves(&roots)?;
    let instances: Vec<_> = doc
        .components
        .instances
        .iter()
        .filter(|(_, instance)| components.contains(&instance.component))
        .map(|(id, _)| id.clone())
        .collect();
    let mut work = 0;
    for id in &instances {
        doc.rebuild_component(id, &mut work)?;
    }
    doc.reflow_frames(&mut work)?;
    Ok(instances.len())
}
