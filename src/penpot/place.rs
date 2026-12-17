use std::collections::{BTreeSet, HashSet};

use crate::{Document, groups::Hierarchy};

use super::PenpotReport;

/// A validated, self-contained design snapshot with its preflight report.
pub struct PreparedPenpot {
    pub(super) document: Document,
    pub(super) report: PenpotReport,
    pub(super) library_only: bool,
}

impl PreparedPenpot {
    pub fn read(bytes: &[u8], library_only: bool) -> Result<Self, String> {
        let (mut document, mut report) = super::import::parse(bytes)?;
        if library_only {
            let sources = document
                .components
                .definitions
                .values()
                .flat_map(|definition| definition.variants.values())
                .flat_map(|variant| variant.nodes.values().cloned())
                .collect::<HashSet<_>>();
            if sources.is_empty() && document.color_tokens.is_empty() {
                return Err(
                    "Penpot file contains no supported local components or color tokens".into(),
                );
            }
            document.layers.retain(|layer| sources.contains(&layer.id));
            document.groups.retain(|group| sources.contains(&group.id));
            document.components.instances.clear();
            document.interactions.clear();
            document.artboards = None;
            report.shapes = document.layers.len();
            report.boards = 0;
            report.interactions = 0;
            report.instances = 0;
            document.validate()?;
        }
        Ok(Self {
            document,
            report,
            library_only,
        })
    }

    pub fn report(&self) -> &PenpotReport {
        &self.report
    }

    pub fn document(self, allow_loss: bool) -> Result<Document, String> {
        self.report.require_consent(allow_loss)?;
        Ok(self.document)
    }

    /// Reports identifiers and names whose reuse would make placement ambiguous.
    pub fn collisions(&self, target: &Document) -> BTreeSet<String> {
        let incoming = &self.document;
        let mut collisions = BTreeSet::new();
        if self.already_tracked(target) {
            collisions.insert(
                "This Penpot library is already tracked. Use Refresh Penpot library.".into(),
            );
        }
        let shapes = target
            .layers
            .iter()
            .map(|layer| &layer.id)
            .chain(target.groups.iter().map(|group| &group.id))
            .collect::<HashSet<_>>();
        for id in incoming
            .layers
            .iter()
            .map(|layer| &layer.id)
            .chain(incoming.groups.iter().map(|group| &group.id))
        {
            if shapes.contains(id) {
                collisions.insert(format!("Artwork ID {id:?}"));
            }
        }
        for (id, definition) in &incoming.components.definitions {
            if target.components.definitions.contains_key(id) {
                collisions.insert(format!("Component ID {id:?}"));
            }
            if target
                .components
                .definitions
                .values()
                .any(|other| other.name == definition.name)
            {
                collisions.insert(format!("Component name {:?}", definition.name));
            }
        }
        for token in &incoming.color_tokens {
            if target
                .color_tokens
                .iter()
                .any(|other| other.id == token.id || other.name == token.name)
            {
                collisions.insert(format!("Color token {:?}", token.name));
            }
        }
        for mode in &incoming.color_modes {
            if target
                .color_modes
                .iter()
                .any(|other| other.id == mode.id || other.name == mode.name)
            {
                collisions.insert(format!("Color mode {:?}", mode.name));
            }
        }
        if let Some(boards) = &incoming.artboards {
            let existing = target.artboards();
            for board in boards {
                if existing.iter().any(|other| other.id == board.id) {
                    collisions.insert(format!("Artboard ID {:?}", board.id));
                }
            }
        }
        collisions
    }

    pub fn placement_report(&self, target: &Document) -> PenpotReport {
        let mut report = self.report.clone();
        if !target.color_tokens.is_empty() && self.document.active_color_mode.is_some() {
            report.warn("The destination keeps its active color mode; imported color modes are available for explicit switching");
        }
        report
    }

    pub(crate) fn apply(self, target: &mut Document, allow_loss: bool) -> Result<(), String> {
        let report = self.placement_report(target);
        report.require_consent(allow_loss)?;
        let collisions = self.collisions(target);
        if !collisions.is_empty() {
            return Err(format!(
                "Penpot placement has collisions: {}",
                collisions.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }

        if self.library_only {
            self.track_import(target)?;
        }
        let source = self.document;
        let rooted = Hierarchy::new(&source)?
            .roots(&source)?
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let mut roots = Hierarchy::new(target)?
            .roots(target)?
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let source_active = source.active_color_mode.clone();
        let target_active = target.active_color_mode.clone();
        let adopt_mode = target.color_tokens.is_empty();
        target.font_assets.retain_required(
            &source.font_assets,
            source
                .layers
                .iter()
                .filter_map(|layer| layer.typography.as_ref().map(|text| text.font.as_str())),
        )?;
        for token in source.color_tokens {
            target.add_color(token.id, Some(token.name), token.value)?;
        }
        for mode in source.color_modes {
            target.add_color_mode(mode.id.clone(), Some(mode.name), None)?;
            for (id, value) in mode.values {
                target.set_color(&id, None, Some(value), Some(mode.id.clone()))?;
            }
        }
        if let Some(boards) = source.artboards {
            for board in boards {
                target.add_board(board)?;
            }
        }
        target.layers.extend(source.layers);
        target.groups.extend(source.groups);
        target
            .components
            .definitions
            .extend(source.components.definitions);
        target
            .components
            .instances
            .extend(source.components.instances);
        target.interactions.extend(source.interactions);
        if adopt_mode {
            target.use_color_mode(source_active.as_deref().unwrap_or("base"))?;
        } else {
            target.use_color_mode(target_active.as_deref().unwrap_or("base"))?;
        }
        roots.extend(rooted);
        target.reorder_leaves(&roots)?;
        target.validate()
    }
}
