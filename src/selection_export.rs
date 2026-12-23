use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    path::Path,
};

use resvg::usvg;
use serde::{Deserialize, Serialize};

use crate::{
    Artboard, Document, MAX_SELECTION_BYTES, PNG_MAX_DIMENSION, PNG_MAX_PIXELS, ProjectError,
    ProjectFile,
    bounds::parent_transform,
    clipboard::{MAX_NODES, collect, translated_layer},
    groups::{Hierarchy, Node},
};

/// Portable still artwork formats for an isolated selection.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectionExportFormat {
    Png,
    Svg,
    Pdf,
}

/// Read-only crop review or export of a specific project revision.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionExportRequest {
    pub revision: u64,
    #[serde(default)]
    pub ids: Vec<String>,
    pub format: SelectionExportFormat,
}

#[derive(Serialize, Debug)]
pub struct SelectionExportReview {
    pub revision: u64,
    pub format: SelectionExportFormat,
    pub roots: Vec<String>,
    pub skipped: Vec<String>,
    /// Integer crop in the original document coordinates, [x, y, width, height].
    pub bounds: [f64; 4],
}

impl SelectionExportFormat {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "png" => Ok(Self::Png),
            "svg" => Ok(Self::Svg),
            "pdf" => Ok(Self::Pdf),
            _ => Err("Choose png, svg or pdf".into()),
        }
    }
}

impl ProjectFile {
    fn prepare_selection_export(
        &self,
        request: &SelectionExportRequest,
    ) -> Result<(Document, SelectionExportReview), ProjectError> {
        let snapshot = self.read()?;
        if snapshot.revision != request.revision {
            return Err(ProjectError::Conflict {
                current_revision: snapshot.revision,
            });
        }
        snapshot
            .document
            .selection_export(request)
            .map_err(ProjectError::InvalidEdit)
    }

    pub fn review_selection_export(
        &self,
        request: &SelectionExportRequest,
    ) -> Result<SelectionExportReview, ProjectError> {
        let (document, review) = self.prepare_selection_export(request)?;
        if matches!(request.format, SelectionExportFormat::Pdf) {
            pdf(&document).map_err(ProjectError::InvalidEdit)?;
        }
        Ok(review)
    }

    pub fn export_selection(
        &self,
        request: &SelectionExportRequest,
    ) -> Result<Vec<u8>, ProjectError> {
        let (document, _) = self.prepare_selection_export(request)?;
        let bytes = match request.format {
            SelectionExportFormat::Png => document.render_png(None, 1, None),
            SelectionExportFormat::Svg => document.svg().map(String::into_bytes),
            SelectionExportFormat::Pdf => pdf(&document),
        }
        .map_err(ProjectError::InvalidEdit)?;
        if bytes.len() > MAX_SELECTION_BYTES {
            return Err(ProjectError::InvalidEdit(
                "Selection export exceeds 8 MiB".into(),
            ));
        }
        Ok(bytes)
    }

    pub fn write_selection_export(
        &self,
        output: &Path,
        request: &SelectionExportRequest,
    ) -> Result<usize, ProjectError> {
        let bytes = self.export_selection(request)?;
        crate::project::store(output, &bytes, false)?;
        Ok(bytes.len())
    }
}

fn pdf(document: &Document) -> Result<Vec<u8>, String> {
    let (bytes, report) = document.export_vector_pdf(None, false)?;
    if report["warnings"].as_array().is_some_and(|warnings| {
        warnings.iter().any(|warning| {
            warning.as_str() != Some("Live typography becomes editable vector outlines.")
        })
    }) {
        return Err(format!(
            "Selection cannot be exported faithfully as vector PDF: {}",
            report["warnings"]
        ));
    }
    Ok(bytes)
}

impl Document {
    fn selection_export(
        &self,
        request: &SelectionExportRequest,
    ) -> Result<(Self, SelectionExportReview), String> {
        if self.publication.is_some() || self.motion_frame.is_some() {
            return Err(
                "Selection export supports artwork documents outside Publication layout and Motion"
                    .into(),
            );
        }
        let ids: Vec<&str> = if request.ids.is_empty() {
            self.selection.iter().map(String::as_str).collect()
        } else {
            request.ids.iter().map(String::as_str).collect()
        };
        if ids.is_empty() || ids.len() > MAX_NODES {
            return Err(format!("Choose 1 to {MAX_NODES} artwork IDs"));
        }

        let hierarchy = Hierarchy::new(self)?;
        let mut visible = self.svg_visible_nodes()?;
        visible.retain(|id| {
            let mut child = *id;
            if matches!(hierarchy.nodes[child], Node::Layer(index) if self.layers[index].opacity == 0.0)
                || matches!(hierarchy.nodes[child], Node::Group(index) if self.groups[index].opacity == 0.0)
            {
                return false;
            }
            while let Some(&index) = hierarchy.parents.get(child) {
                let group = &self.groups[index];
                if group.opacity == 0.0 {
                    return false;
                }
                child = &group.id;
            }
            true
        });
        let requested: BTreeSet<_> = ids.into_iter().collect();
        let mut roots = HashSet::new();
        let mut skipped = Vec::new();
        for id in requested.iter().copied() {
            if !hierarchy.nodes.contains_key(id) {
                return Err(format!("Unknown layer or group {id:?}"));
            }
            if !visible.contains(id) {
                skipped.push(id.to_owned());
                continue;
            }
            let mut parent_id = id;
            let mut covered = false;
            let mut required_parent = None;
            while let Some(&index) = hierarchy.parents.get(parent_id) {
                let parent = &self.groups[index];
                if requested.contains(parent.id.as_str()) {
                    covered = true;
                    break;
                }
                if parent.clip.is_some()
                    || parent.opacity != 1.0
                    || !parent.blend.is_pass_through()
                    || self.compounds.contains_key(&parent.id)
                    || self.components.clipboard_member(&parent.id)
                    || parent.object_blend.is_some()
                {
                    required_parent.get_or_insert(parent.id.as_str());
                }
                parent_id = parent.id.as_str();
            }
            if covered {
                continue;
            }
            if let Some(parent) = required_parent {
                return Err(format!(
                    "Select parent group {parent:?} to preserve the appearance of {id:?}"
                ));
            }
            roots.insert(id);
        }
        let mut nodes = HashSet::new();
        for id in roots.iter().copied() {
            collect(self, &hierarchy, id, &mut nodes);
        }
        if nodes.is_empty() || nodes.len() > MAX_NODES {
            return Err(format!(
                "Export a visible selection of at most {MAX_NODES} layers and groups"
            ));
        }

        // Retain clips owned by included groups even when their mask is unpainted.
        let clip_masks: HashSet<_> = self
            .groups
            .iter()
            .filter(|group| {
                nodes.contains(group.id.as_str()) && visible.contains(group.id.as_str())
            })
            .filter_map(|group| group.clip.as_deref())
            .collect();
        nodes.retain(|id| visible.contains(id) || clip_masks.contains(id));

        let names: BTreeMap<_, _> = self
            .layers
            .iter()
            .map(|layer| layer.id.as_str())
            .chain(self.groups.iter().map(|group| group.id.as_str()))
            .filter(|id| nodes.contains(id))
            .enumerate()
            .map(|(index, id)| (id, format!("art-{}", index + 1)))
            .collect();
        let mut fragment = Self::new(1, 1)?;
        let mut ordered_roots = Vec::new();
        for source in self
            .layers
            .iter()
            .filter(|layer| nodes.contains(layer.id.as_str()))
        {
            let id = source.id.as_str();
            if self.compounds.contains_key(id)
                || self.components.clipboard_member(id)
                || self.expressions.contains_key(id)
                || source.instance.is_some()
                || source.adjustment.is_some()
                || source.span.is_some()
                || !source.keyframes.is_empty()
                || !source.blend.is_normal()
                || source.pattern.is_some()
                || source
                    .raster
                    .as_ref()
                    .is_some_and(|raster| raster.sequence.is_some() || raster.is_smart())
            {
                return Err(format!(
                    "Artwork {id:?} depends on an unsupported live, timed or backdrop feature"
                ));
            }
            if source.raster.is_some() && !matches!(request.format, SelectionExportFormat::Png) {
                return Err("Choose PNG for selections containing raster artwork. Vector export would expose embedded source pixels or omit them.".into());
            }
            let mut layer = source.clone();
            if roots.contains(id) {
                translated_layer(&mut layer, parent_transform(self, &hierarchy, id)?)?;
            }
            layer.id.clone_from(&names[id]);
            layer.name = None;
            layer.editorial_label = None;
            layer.fill_token = None;
            layer.stroke_token = None;
            layer.locked = false;
            fragment.layers.push(layer);
        }
        for source in self
            .groups
            .iter()
            .filter(|group| nodes.contains(group.id.as_str()))
        {
            let id = source.id.as_str();
            if self.compounds.contains_key(id)
                || self.components.clipboard_member(id)
                || !source.keyframes.is_empty()
                || !(source.blend.is_normal() || source.blend.is_pass_through())
            {
                return Err(format!(
                    "Group {id:?} uses an unsupported appearance dependency"
                ));
            }
            let mut group = source.clone();
            if roots.contains(id) {
                group.transform =
                    parent_transform(self, &hierarchy, id)?.compose(group.transform)?;
            }
            group.id.clone_from(&names[id]);
            group.name = None;
            group.object_blend = None;
            group.frame = None;
            group.frame_items.clear();
            group.members = group
                .members
                .iter()
                .filter_map(|id| names.get(id.as_str()).cloned())
                .collect();
            group.clip = group.clip.as_ref().map(|mask| names[mask.as_str()].clone());
            fragment.groups.push(group);
        }
        let by_generated: BTreeMap<_, _> = names
            .iter()
            .map(|(source, id)| (id.as_str(), *source))
            .collect();
        for rendered_root in Hierarchy::new(&fragment)?.roots(&fragment)? {
            ordered_roots.push(by_generated[rendered_root].to_owned());
        }
        fragment.assets =
            self.assets
                .referenced_by(fragment.layers.iter(), None, &Default::default())?;
        fragment.font_assets = self
            .font_assets
            .referenced_by(&fragment.layers, &[], None)?;
        if fragment.assets.field_bytes() + fragment.font_assets.field_bytes() > MAX_SELECTION_BYTES
        {
            return Err("Selection inputs exceed 8 MiB".into());
        }
        fragment = fragment.project_envelopes()?;
        let bounds = measure(&fragment)?;
        let [x, y, width, height] = bounds;
        fragment.artboards = Some(vec![Artboard {
            id: "selection".into(),
            name: "Selection".into(),
            x: 0.0,
            y: 0.0,
            width,
            height,
            locked: false,
        }]);
        // Own local origin for portable SVG and PDF; the source origin is reported above.
        let translation = crate::Matrix([1.0, 0.0, 0.0, 1.0, -x, -y]);
        for layer in &mut fragment.layers {
            if roots.contains(by_generated[layer.id.as_str()]) {
                translated_layer(layer, translation)?;
            }
        }
        for group in &mut fragment.groups {
            if roots.contains(by_generated[group.id.as_str()]) {
                group.transform = translation.compose(group.transform)?;
            }
        }
        Ok((
            fragment,
            SelectionExportReview {
                revision: request.revision,
                format: request.format,
                roots: ordered_roots,
                skipped,
                bounds,
            },
        ))
    }
}

fn measure(fragment: &Document) -> Result<[f64; 4], String> {
    let svg = fragment.svg()?;
    if svg.len() > MAX_SELECTION_BYTES {
        return Err("Selection SVG exceeds 8 MiB".into());
    }
    let tree = usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default())
        .map_err(|error| format!("Cannot measure selection: {error}"))?;
    let [left, top, right, bottom] =
        group_bounds(tree.root()).ok_or("Selection has no visible painted geometry")?;
    let x = f64::from(left).floor();
    let y = f64::from(top).floor();
    let width = f64::from(right).ceil() - x;
    let height = f64::from(bottom).ceil() - y;
    // The vector parser uses f32 coordinates. Keep an explicit range where rounding is useful.
    if ![x, y, width, height]
        .into_iter()
        .all(|n| n.is_finite() && n.abs() <= 1e6)
        || !(1.0..=f64::from(PNG_MAX_DIMENSION)).contains(&width)
        || !(1.0..=f64::from(PNG_MAX_DIMENSION)).contains(&height)
        || width * height > PNG_MAX_PIXELS as f64
    {
        return Err("Selection crop exceeds the supported coordinate or pixel limits".into());
    }
    Ok([x, y, width, height])
}

fn group_bounds(group: &usvg::Group) -> Option<[f32; 4]> {
    if group.opacity().get() == 0.0 {
        return None;
    }
    let mut bounds = group
        .children()
        .iter()
        .filter_map(|node| match node {
            usvg::Node::Group(child) => group_bounds(child),
            usvg::Node::Path(path)
                if !path.is_visible()
                    || !(path.fill().is_some_and(|fill| fill.opacity().get() > 0.0)
                        || path
                            .stroke()
                            .is_some_and(|stroke| stroke.opacity().get() > 0.0)) =>
            {
                None
            }
            usvg::Node::Image(image) if !image.is_visible() => None,
            _ => {
                let rect = node.abs_stroke_bounding_box()?;
                (rect.width() > 0.0 && rect.height() > 0.0)
                    .then(|| [rect.left(), rect.top(), rect.right(), rect.bottom()])
            }
        })
        .reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })?;
    if !group.filters().is_empty() {
        let rect = group.abs_layer_bounding_box()?;
        bounds = [rect.left(), rect.top(), rect.right(), rect.bottom()];
    }
    if let Some(clip) = group.clip_path() {
        let clip_transform = group.abs_transform().pre_concat(clip.transform());
        let rect = clip.root().abs_bounding_box()?.transform(clip_transform)?;
        bounds = [
            bounds[0].max(rect.left()),
            bounds[1].max(rect.top()),
            bounds[2].min(rect.right()),
            bounds[3].min(rect.bottom()),
        ];
    }
    (bounds[2] > bounds[0] && bounds[3] > bounds[1]).then_some(bounds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_transformed_group_in_local_coordinates_without_neighbors_or_labels() {
        let document = Document::from_svg(
            r#"<svg width="100" height="80">
              <g id="secret-group" data-name="Private name" transform="translate(12 7)">
                <rect id="red" x="3" y="4" width="20" height="10" fill="red"/>
                <circle id="blue" cx="26" cy="11" r="4" fill="blue"/>
              </g>
              <rect id="neighbor" x="16" y="12" width="3" height="4" fill="lime"/>
            </svg>"#,
        )
        .unwrap();
        let request = SelectionExportRequest {
            revision: 0,
            format: SelectionExportFormat::Svg,
            ids: vec!["secret-group".into(), "blue".into()],
        };
        let (fragment, review) = document.selection_export(&request).unwrap();
        assert_eq!(review.bounds, [15.0, 11.0, 27.0, 11.0]);
        assert_eq!(review.roots, ["secret-group"]);
        let svg = fragment.svg().unwrap();
        assert!(svg.contains("viewBox=\"0 0 27 11\""));
        assert!(svg.contains("#ff0000"));
        assert!(!svg.contains("secret-group"));
        assert!(!svg.contains("Private name"));
        assert!(!svg.contains("#00ff00"));
        assert!(
            fragment
                .render_png(None, 1, None)
                .unwrap()
                .starts_with(b"\x89PNG\r\n\x1a\n")
        );
        assert!(pdf(&fragment).unwrap().starts_with(b"%PDF-"));
    }

    #[test]
    fn empty_paint_returns_no_bounds_instead_of_an_origin_crop() {
        let document = Document::from_svg(
            r#"<svg width="80" height="70">
            <rect id="outline" x="10" y="20" width="15" height="12" fill="none" stroke="none"/>
            <rect id="hidden-paint" x="28" y="10" width="8" height="8" fill="blue" visibility="hidden"/>
            </svg>"#,
        )
        .unwrap();
        assert!(
            measure(&document)
                .unwrap_err()
                .contains("no visible painted geometry")
        );
    }

    #[test]
    fn unpainted_neighbors_inside_selection_do_not_expand_the_crop() {
        let document = Document::from_svg(
            r#"<svg width="90" height="80">
            <g id="selected" data-name="Selected">
              <rect id="visible" x="24" y="16" width="8" height="7" fill="red"/>
              <rect id="unpainted" x="2" y="3" width="70" height="60" fill="none" stroke="none"/>
              <rect id="hidden" x="50" y="50" width="10" height="10" fill="blue" visibility="hidden"/>
            </g></svg>"#,
        ).unwrap();
        let request = SelectionExportRequest {
            revision: 0,
            format: SelectionExportFormat::Svg,
            ids: vec!["selected".into()],
        };
        let (_, review) = document.selection_export(&request).unwrap();
        assert_eq!(review.bounds, [24.0, 16.0, 8.0, 7.0]);
    }

    #[test]
    fn clip_owner_crops_paint_and_partial_selection_is_refused() {
        let document = Document::from_svg(
            r#"<svg width="80" height="70">
             <defs><clipPath id="clip"><rect x="10" y="12" width="16" height="18"/></clipPath></defs>
             <g id="outer" data-name="Outer" transform="translate(4 3)">
               <g id="cut" transform="translate(3 5)" clip-path="url(#clip)" opacity="0.75">
                 <rect id="paint" width="50" height="60" fill="blue"/>
               </g>
             </g>
             <rect id="hidden" x="61" y="45" width="8" height="8" fill="green" visibility="hidden"/>
            </svg>"#,
        ).unwrap();
        let mut request = SelectionExportRequest {
            revision: 0,
            format: SelectionExportFormat::Png,
            ids: vec!["paint".into()],
        };
        assert!(
            document
                .selection_export(&request)
                .unwrap_err()
                .contains("parent group")
        );
        request.ids = vec!["paint".into(), "outer".into(), "hidden".into()];
        let (_, review) = document.selection_export(&request).unwrap();
        assert_eq!(review.bounds, [17.0, 20.0, 16.0, 18.0]);
        assert_eq!(review.skipped, ["hidden"]);
        assert_eq!(review.roots, ["outer"]);
        request.ids = vec!["unknown-z".into(), "unknown-a".into()];
        let error = document.selection_export(&request).unwrap_err();
        assert!(error.contains("unknown-a"));
    }
}
