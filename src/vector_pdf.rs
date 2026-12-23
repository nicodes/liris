//! Editable Draw exchange through the portable PDF artwork.

use serde_json::Value;

use crate::Document;

mod export;

/// A parsed, bounded page of editable PDF artwork and its import report.
pub struct PreparedVectorPdf {
    pub(crate) artwork: Document,
    report: Value,
}

impl PreparedVectorPdf {
    /// Reads one page from a PDF or the portable PDF portion of an AI file.
    pub fn read(bytes: Vec<u8>, page: usize) -> Result<Self, String> {
        let (artwork, report) = crate::docs::pdf::vector::load(bytes, page)?;
        Ok(Self { artwork, report })
    }

    pub fn report(&self) -> &Value {
        &self.report
    }

    /// Renders the verified editable approximation as a local SVG preview.
    pub fn preview_svg(&self) -> Result<String, String> {
        self.artwork.svg()
    }

    /// Creates a native drawing with the original illustrated page size.
    pub fn into_document(self, allow_loss: bool) -> Result<Document, String> {
        self.require_consent(allow_loss)?;
        Ok(self.artwork)
    }

    pub(crate) fn require_consent(&self, allow_loss: bool) -> Result<(), String> {
        if !allow_loss
            && self.report["warnings"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        {
            return Err("PDF illustration import has reported losses; review the preview before allowing them".into());
        }
        Ok(())
    }
}

impl Document {
    /// Writes printable PDF vector artwork and describes any conversion losses.
    /// Coordinates use one PDF point per native drawing unit.
    pub fn export_vector_pdf(
        &self,
        board: Option<&str>,
        all: bool,
    ) -> Result<(Vec<u8>, Value), String> {
        if self.has_draw_envelopes() {
            return export::prepare(&self.project_envelopes()?, board, all);
        }
        if self.has_ink() {
            return export::prepare(&self.project_ink()?, board, all);
        }
        export::prepare(self, board, all)
    }
}

impl PreparedVectorPdf {
    pub(crate) fn place(
        mut self,
        target: &mut Document,
        id: &str,
        x: f64,
        y: f64,
        allow_loss: bool,
    ) -> Result<(), String> {
        use crate::{Blend, Group, Matrix, groups::Hierarchy, valid_layer_id};
        use std::collections::BTreeMap;
        self.require_consent(allow_loss)?;
        if !valid_layer_id(id)
            || id.len() > 64
            || ![x, y]
                .into_iter()
                .all(|number| number.is_finite() && number.abs() <= 1e6)
        {
            return Err("placed PDF artwork requires an ID of at most 64 characters and bounded coordinates".into());
        }
        if self.artwork.layers.is_empty() {
            return Err("selected PDF page contains no visible editable artwork".into());
        }
        let hierarchy = Hierarchy::new(&self.artwork)?;
        let mut members = hierarchy
            .roots(&self.artwork)?
            .into_iter()
            .map(|root| format!("{id}-{root}"))
            .collect::<Vec<_>>();
        let existing = Hierarchy::new(target)?;
        if existing.nodes.contains_key(id)
            || hierarchy
                .nodes
                .keys()
                .any(|name| existing.nodes.contains_key(format!("{id}-{name}").as_str()))
        {
            return Err("placed PDF artwork IDs conflict with this project".into());
        }
        let mask_id = format!("{id}-page-crop");
        if existing.nodes.contains_key(mask_id.as_str()) {
            return Err("placed PDF page crop ID already exists".into());
        }
        let width = self.artwork.width;
        let height = self.artwork.height;
        let mut crop = Document::from_svg(&format!(
            "<svg width=\"{width}\" height=\"{height}\"><rect id=\"crop\" width=\"{width}\" height=\"{height}\" fill=\"none\"/></svg>"
        ))?;
        let mut mask = crop
            .layers
            .pop()
            .ok_or("could not create a crop for the PDF page")?;
        mask.id.clone_from(&mask_id);
        mask.visible = false;
        for layer in &mut self.artwork.layers {
            layer.id = format!("{id}-{}", layer.id);
        }
        for group in &mut self.artwork.groups {
            group.id = format!("{id}-{}", group.id);
            for member in &mut group.members {
                *member = format!("{id}-{member}");
            }
            if let Some(clip) = &mut group.clip {
                *clip = format!("{id}-{clip}");
            }
        }
        members.insert(0, mask_id.clone());
        target.layers.push(mask);
        target.layers.append(&mut self.artwork.layers);
        target.groups.append(&mut self.artwork.groups);
        target.groups.push(Group {
            keyframes: Vec::new(),
            effects: Vec::new(),
            envelope: None,
            object_blend: None,
            id: id.into(),
            members,
            transform: Matrix([1.0, 0.0, 0.0, 1.0, x, y]),
            clip: Some(mask_id),
            frame: None,
            frame_items: BTreeMap::new(),
            name: Some("PDF artwork".into()),
            blend: Blend::PassThrough,
            opacity: 1.0,
            visible: true,
        });
        target.validate()
    }
}
