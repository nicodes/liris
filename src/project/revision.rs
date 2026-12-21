use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{Document, ProjectError, ProjectFile, StoredProject};

const COMMENT_LIMIT: usize = 128;
const COMMENT_BYTES: usize = 2048;
const COMMENT_CHARS: usize = 512;
const DIFF_LIMIT: usize = 512;
const EDITABLE_FIELDS: &[&str] = &[
    "name",
    "x",
    "y",
    "width",
    "height",
    "fill",
    "fill_rule",
    "stroke",
    "stroke_width",
    "opacity",
    "visible",
    "blend",
];

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RevisionReview {
    pub(super) current: u64,
    pub(super) past: VecDeque<Option<u64>>,
    pub(super) future: VecDeque<Option<u64>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) comments: Vec<RevisionComment>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionLayer {
    pub from: u64,
    pub to: u64,
    pub layer: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionComment {
    pub id: u64,
    pub target: RevisionLayer,
    pub text: String,
}

#[derive(Serialize)]
pub struct RevisionEntry {
    pub id: u64,
    pub location: &'static str,
}

#[derive(Serialize)]
pub struct RevisionHistory {
    pub revision: u64,
    pub current: u64,
    pub entries: Vec<RevisionEntry>,
    pub unidentified: usize,
}

#[derive(Serialize)]
pub struct RevisionJump {
    pub revision: u64,
    pub from: u64,
    pub to: u64,
    pub direction: &'static str,
    pub steps: usize,
    pub unidentified_steps: usize,
    pub document_fields: Vec<String>,
    pub layers: Vec<LayerDifference>,
    pub omitted_layers: usize,
}

#[derive(Serialize)]
pub struct RevisionComparison {
    pub revision: u64,
    pub from: u64,
    pub to: u64,
    pub layers: Vec<LayerDifference>,
    pub omitted_layers: usize,
    pub document_fields: Vec<String>,
    pub comments: Vec<RevisionComment>,
}

#[derive(Serialize)]
pub struct LayerDifference {
    pub id: String,
    pub name: String,
    pub change: &'static str,
    pub fields: Vec<FieldDifference>,
    pub revertible: bool,
}

#[derive(Serialize)]
pub struct FieldDifference {
    pub field: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Value>,
}

fn invalid(message: impl Into<String>) -> ProjectError {
    ProjectError::InvalidEdit(message.into())
}

fn checked_layer(id: &str) -> Result<(), ProjectError> {
    if id.len() > 128 || !crate::valid_layer_id(id) {
        return Err(invalid("invalid layer ID for revision review"));
    }
    Ok(())
}

fn checked_comment(text: &str) -> Result<(), ProjectError> {
    if text.is_empty()
        || text.trim() != text
        || text.len() > COMMENT_BYTES
        || text.chars().count() > COMMENT_CHARS
        || text.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(invalid(
            "revision comments require 1 to 512 characters and may contain line breaks",
        ));
    }
    Ok(())
}

impl RevisionReview {
    pub(super) fn new(current: u64, past: usize, future: usize) -> Self {
        Self {
            current,
            past: VecDeque::from(vec![None; past]),
            future: VecDeque::from(vec![None; future]),
            comments: Vec::new(),
        }
    }

    fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.past
            .iter()
            .copied()
            .flatten()
            .chain(std::iter::once(self.current))
            .chain(self.future.iter().rev().copied().flatten())
    }

    pub(super) fn validate(
        &self,
        revision: u64,
        past: usize,
        future: usize,
    ) -> Result<(), ProjectError> {
        let mut ids = BTreeSet::new();
        if self.past.len() != past
            || self.future.len() != future
            || self.ids().any(|id| id > revision || !ids.insert(id))
            || self.comments.len() > COMMENT_LIMIT
        {
            return Err(ProjectError::InvalidDocument(
                "invalid revision review history".into(),
            ));
        }
        let positions = self
            .ids()
            .enumerate()
            .map(|(position, id)| (id, position))
            .collect::<BTreeMap<_, _>>();
        let mut comments = BTreeSet::new();
        for comment in &self.comments {
            checked_comment(&comment.text)?;
            checked_layer(&comment.target.layer)?;
            if comment.id > revision
                || ids.contains(&comment.id)
                || !comments.insert(comment.id)
                || positions
                    .get(&comment.target.from)
                    .zip(positions.get(&comment.target.to))
                    .is_none_or(|(before, after)| before >= after)
            {
                return Err(ProjectError::InvalidDocument(
                    "invalid revision comment history".into(),
                ));
            }
        }
        Ok(())
    }

    pub(super) fn prune(&mut self) {
        let ids: BTreeSet<_> = self.ids().collect();
        self.comments.retain(|comment| {
            ids.contains(&comment.target.from) && ids.contains(&comment.target.to)
        });
    }
}

impl StoredProject {
    pub(super) fn review_mut(&mut self) -> &mut RevisionReview {
        self.review.get_or_insert_with(|| {
            RevisionReview::new(self.revision, self.past.len(), self.future.len())
        })
    }

    // Keep the document copy in a short-lived frame. Keeping a separate
    // copy in every dispatch arm can exhaust a Studio worker's stack in
    // unoptimized builds, even though only one arm runs per edit.
    pub(super) fn edit_document<T>(
        &mut self,
        next: u64,
        change: impl FnOnce(&mut Document) -> Result<T, String>,
    ) -> Result<(), ProjectError> {
        let mut edited = self.document.clone();
        change(&mut edited).map_err(ProjectError::InvalidEdit)?;
        self.commit_document(edited, next);
        Ok(())
    }

    pub(super) fn commit_document(&mut self, mut document: Document, next: u64) {
        document.reconcile_layer_comps();
        document.reconcile_draw_selection_sets();
        let review = self.review_mut();
        review
            .past
            .push_back(Some(std::mem::replace(&mut review.current, next)));
        review.future.clear();
        review.prune();
        self.past
            .push_back(std::mem::replace(&mut self.document, document));
        self.future.clear();
    }

    pub(super) fn navigate_history(
        &mut self,
        undo: bool,
        steps: usize,
        anonymous_endpoint: Option<u64>,
    ) -> Result<(), ProjectError> {
        self.review_mut();
        let review = self.review.as_mut().expect("initialized revision review");
        let (ids, moved_ids, documents, moved_documents) = if undo {
            (
                &mut review.past,
                &mut review.future,
                &mut self.past,
                &mut self.future,
            )
        } else {
            (
                &mut review.future,
                &mut review.past,
                &mut self.future,
                &mut self.past,
            )
        };
        if steps > ids.len() {
            return Err(if undo {
                ProjectError::NothingToUndo
            } else {
                ProjectError::NothingToRedo
            });
        }
        let mut current = Some(review.current);
        for _ in 0..steps {
            let id = ids.pop_back().expect("planned revision history step");
            let document = documents
                .pop_back()
                .expect("revision metadata matches document history");
            moved_ids.push_back(std::mem::replace(&mut current, id));
            moved_documents.push_back(std::mem::replace(&mut self.document, document));
        }
        review.current = current
            .or(anonymous_endpoint)
            .expect("identified revision endpoint");
        Ok(())
    }

    fn jump_position(&self, id: u64) -> Result<(u64, bool, usize), ProjectError> {
        let current = self
            .review
            .as_ref()
            .map_or(self.revision, |review| review.current);
        if current == id {
            return Err(invalid("the selected saved revision is already current"));
        }
        let mut matches = self.review.iter().flat_map(|review| {
            [(true, &review.past), (false, &review.future)]
                .into_iter()
                .flat_map(|(undo, ids)| {
                    ids.iter()
                        .rev()
                        .enumerate()
                        .filter_map(move |(offset, found)| {
                            (*found == Some(id)).then_some((current, undo, offset + 1))
                        })
                })
        });
        let position = matches.next().ok_or_else(|| {
            invalid(format!("saved revision {id} is unavailable; unidentified history entries cannot be selected"))
        })?;
        if matches.next().is_some() {
            return Err(invalid("the selected saved revision is ambiguous"));
        }
        Ok(position)
    }

    pub(super) fn jump_revision(&mut self, id: u64) -> Result<(), ProjectError> {
        let (_, undo, steps) = self.jump_position(id)?;
        self.navigate_history(undo, steps, None)
    }

    pub(super) fn drop_revision(&mut self, past: bool) {
        if let Some(review) = &mut self.review {
            let stack = if past {
                &mut review.past
            } else {
                &mut review.future
            };
            stack.pop_front();
            review.prune();
        }
    }

    fn entries(&self, include_future: bool) -> Vec<(u64, &'static str, &Document)> {
        let Some(review) = &self.review else {
            return vec![(self.revision, "current", &self.document)];
        };
        let mut entries = review
            .past
            .iter()
            .zip(&self.past)
            .filter_map(|(id, doc)| id.map(|id| (id, "undo", doc)))
            .collect::<Vec<_>>();
        entries.push((review.current, "current", &self.document));
        if include_future {
            entries.extend(
                review
                    .future
                    .iter()
                    .zip(&self.future)
                    .rev()
                    .filter_map(|(id, doc)| id.map(|id| (id, "redo", doc))),
            );
        }
        entries
    }

    fn retained_document(&self, id: u64) -> Result<&Document, ProjectError> {
        self.entries(true)
            .into_iter()
            .find_map(|(saved, _, document)| (saved == id).then_some(document))
            .ok_or_else(|| {
                invalid(format!(
                    "saved revision {id} is unavailable in retained history"
                ))
            })
    }

    fn pair(
        &self,
        from: u64,
        to: u64,
        include_future: bool,
    ) -> Result<(&Document, &Document), ProjectError> {
        let found = self.entries(include_future);
        let index = |id| {
            found.iter().position(|entry| entry.0 == id).ok_or_else(|| {
                invalid(format!(
                    "saved revision {id} is unavailable in retained history"
                ))
            })
        };
        let left = index(from)?;
        let right = index(to)?;
        if left >= right {
            return Err(invalid("choose two saved revisions in history order"));
        }
        Ok((found[left].2, found[right].2))
    }

    fn guarded(&self, expected: Option<u64>) -> Result<(), ProjectError> {
        if expected.is_some_and(|expected| expected != self.revision) {
            return Err(ProjectError::Conflict {
                current_revision: self.revision,
            });
        }
        Ok(())
    }

    fn continuously_present(&self, from: u64) -> BTreeSet<&str> {
        let Some(review) = &self.review else {
            return BTreeSet::new();
        };
        let Some(index) = review.past.iter().position(|id| *id == Some(from)) else {
            return BTreeSet::new();
        };
        let mut retained = self.past[index]
            .layers
            .iter()
            .map(|layer| layer.id.as_str())
            .collect::<BTreeSet<_>>();
        for document in self
            .past
            .iter()
            .skip(index + 1)
            .chain(std::iter::once(&self.document))
        {
            let present = document
                .layers
                .iter()
                .map(|layer| layer.id.as_str())
                .collect::<BTreeSet<_>>();
            retained.retain(|id| present.contains(id));
        }
        retained
    }

    pub(super) fn add_revision_comment(
        &mut self,
        target: RevisionLayer,
        text: String,
        next: u64,
    ) -> Result<(), ProjectError> {
        checked_layer(&target.layer)?;
        let text = text.trim().to_owned();
        checked_comment(&text)?;
        let (before, after) = self.pair(target.from, target.to, true)?;
        if differences(before, after, Some(&target.layer), 1)?
            .0
            .is_empty()
        {
            return Err(invalid("revision comments must target a changed layer"));
        }
        let review = self.review_mut();
        if review.comments.len() >= COMMENT_LIMIT {
            return Err(invalid(
                "revision comments exceed the retained comment limit",
            ));
        }
        review.comments.push(RevisionComment {
            id: next,
            target,
            text,
        });
        Ok(())
    }

    pub(super) fn revert_revision_layer(
        &self,
        target: &RevisionLayer,
    ) -> Result<Document, ProjectError> {
        checked_layer(&target.layer)?;
        let (before, after) = self.pair(target.from, target.to, false)?;
        if !self
            .continuously_present(target.from)
            .contains(target.layer.as_str())
        {
            return Err(invalid(
                "the selected layer is missing from an intervening saved revision",
            ));
        }
        let (difference, _) = differences(before, after, Some(&target.layer), 1)?;
        let supported = difference.first().is_some_and(|layer| {
            layer.change == "modified"
                && layer
                    .fields
                    .iter()
                    .all(|field| EDITABLE_FIELDS.contains(&field.field.as_str()))
        });
        if !supported {
            return Err(invalid(
                "the selected change includes unsupported layer properties or structure",
            ));
        }
        let edits = inverse_changes(before, after, &self.document, &target.layer)
            .map_err(ProjectError::InvalidEdit)?;
        let mut document = self.document.clone();
        document.edit(&edits).map_err(ProjectError::InvalidEdit)?;
        Ok(document)
    }
}

impl ProjectFile {
    /// Lists retained document identities and the latest write revision.
    pub fn revision_history(&self, expected: Option<u64>) -> Result<RevisionHistory, ProjectError> {
        let project = self.load()?;
        project.guarded(expected)?;
        let entries = project
            .entries(true)
            .into_iter()
            .map(|(id, location, _)| RevisionEntry { id, location })
            .collect::<Vec<_>>();
        Ok(RevisionHistory {
            revision: project.revision,
            current: project
                .review
                .as_ref()
                .map_or(project.revision, |review| review.current),
            unidentified: 1 + project.past.len() + project.future.len() - entries.len(),
            entries,
        })
    }

    /// Compares two retained snapshots without making a project edit.
    pub fn compare_revisions(
        &self,
        from: u64,
        to: u64,
        expected: Option<u64>,
    ) -> Result<RevisionComparison, ProjectError> {
        let project = self.load()?;
        project.guarded(expected)?;
        let (before, after) = project.pair(from, to, true)?;
        let past_target = project.pair(from, to, false).is_ok();
        let retained = if past_target {
            project.continuously_present(from)
        } else {
            BTreeSet::new()
        };
        let (mut layers, omitted_layers) = differences(before, after, None, DIFF_LIMIT)?;
        for layer in &mut layers {
            layer.revertible = past_target
                && layer.change == "modified"
                && retained.contains(layer.id.as_str())
                && layer
                    .fields
                    .iter()
                    .all(|field| EDITABLE_FIELDS.contains(&field.field.as_str()))
                && inverse_changes(before, after, &project.document, &layer.id).is_ok();
        }
        let comments = project
            .review
            .iter()
            .flat_map(|review| &review.comments)
            .filter(|comment| comment.target.from == from && comment.target.to == to)
            .cloned()
            .collect();
        let left = object(&before.view(false))?;
        let right = object(&after.view(false))?;
        let document_fields = changed(&left, &right)
            .filter(|key| !matches!(*key, "layers" | "selection"))
            .map(str::to_owned)
            .collect();
        Ok(RevisionComparison {
            revision: project.revision,
            from,
            to,
            layers,
            omitted_layers,
            document_fields,
            comments,
        })
    }

    /// Reviews navigation to a retained saved revision without changing the history cursor.
    pub fn preview_revision_jump(
        &self,
        id: u64,
        expected: Option<u64>,
    ) -> Result<RevisionJump, ProjectError> {
        let project = self.load()?;
        project.guarded(expected)?;
        let (from, undo, steps) = project.jump_position(id)?;
        let (documents, ids, direction) = if undo {
            (
                &project.past,
                &project.review.as_ref().unwrap().past,
                "undo",
            )
        } else {
            (
                &project.future,
                &project.review.as_ref().unwrap().future,
                "redo",
            )
        };
        let target = &documents[documents.len() - steps];
        let before = object(&project.document.project_view())?;
        let after = object(&target.project_view())?;
        let document_fields = changed(&before, &after)
            .filter(|key| *key != "layers")
            .map(str::to_owned)
            .collect();
        let (layers, omitted_layers) = differences(&project.document, target, None, DIFF_LIMIT)?;
        Ok(RevisionJump {
            revision: project.revision,
            from,
            to: id,
            direction,
            steps,
            unidentified_steps: ids
                .iter()
                .rev()
                .take(steps)
                .filter(|id| id.is_none())
                .count(),
            document_fields,
            layers,
            omitted_layers,
        })
    }

    /// Encodes a retained document as a new editable project at revision zero.
    pub fn copy_revision(&self, saved: u64, expected: u64) -> Result<Vec<u8>, ProjectError> {
        let project = self.load()?;
        project.guarded(Some(expected))?;
        // Loading a project gives each snapshot only the assets it references.
        let document = project.retained_document(saved)?;
        document
            .smart_assets
            .require_standalone_revision_sources()
            .map_err(invalid)?;
        super::encode_standalone_project(document.clone(), super::MAX_FILE_BYTES as usize)
    }

    /// Writes a retained document copy to a new .json file without changing the source.
    pub fn write_revision_copy(
        &self,
        saved: u64,
        expected: u64,
        output: &std::path::Path,
    ) -> Result<usize, ProjectError> {
        if !output
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case("json"))
        {
            return Err(invalid(
                "Revision copy output requires a new .json file or stdout",
            ));
        }
        ProjectFile::new(output).check_new_destination()?;
        let bytes = self.copy_revision(saved, expected)?;
        super::store(output, &bytes, false)?;
        Ok(bytes.len())
    }

    /// Renders saved artwork on its first artboard with the normal PNG renderer.
    pub fn render_revision(&self, id: u64, expected: Option<u64>) -> Result<Vec<u8>, ProjectError> {
        let project = self.load()?;
        project.guarded(expected)?;
        let document = project.retained_document(id)?;
        if document.layers.is_empty()
            && (document.docs.is_some() || document.sculpt.is_some() || document.audio.is_some())
        {
            return Err(invalid("saved revision has no artwork preview"));
        }
        document
            .render_png(None, 1, None)
            .map_err(ProjectError::InvalidEdit)
    }
}

fn object(value: &impl Serialize) -> Result<Map<String, Value>, ProjectError> {
    match serde_json::to_value(value).map_err(ProjectError::InvalidProject)? {
        Value::Object(value) => Ok(value),
        _ => unreachable!("revision differences serialize structs"),
    }
}

fn changed<'a>(
    before: &'a Map<String, Value>,
    after: &'a Map<String, Value>,
) -> impl Iterator<Item = &'a str> {
    before
        .keys()
        .chain(after.keys())
        .map(String::as_str)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|key| before.get(*key) != after.get(*key))
}

fn brief(value: Option<&Value>) -> Option<Value> {
    value
        .filter(|value| match value {
            Value::String(value) => value.chars().count() <= 128,
            Value::Bool(_) | Value::Number(_) => true,
            _ => false,
        })
        .cloned()
}

type Layers<'a> = BTreeMap<&'a str, &'a crate::Layer>;

fn parents(document: &Document) -> BTreeMap<&str, &str> {
    document
        .groups
        .iter()
        .flat_map(|group| {
            group
                .members
                .iter()
                .map(|member| (member.as_str(), group.id.as_str()))
        })
        .collect()
}

fn differences(
    before: &Document,
    after: &Document,
    only: Option<&str>,
    limit: usize,
) -> Result<(Vec<LayerDifference>, usize), ProjectError> {
    fn map(document: &Document) -> Layers<'_> {
        document
            .layers
            .iter()
            .map(|layer| (layer.id.as_str(), layer))
            .collect()
    }
    let left = map(before);
    let right = map(after);
    let ids = left
        .keys()
        .chain(right.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    let common_order = |document: &Document| {
        document
            .layers
            .iter()
            .filter(|layer| {
                left.contains_key(layer.id.as_str()) && right.contains_key(layer.id.as_str())
            })
            .enumerate()
            .map(|(position, layer)| (layer.id.clone(), position))
            .collect::<BTreeMap<_, _>>()
    };
    let left_order = common_order(before);
    let right_order = common_order(after);
    let left_parents = parents(before);
    let right_parents = parents(after);
    let mut rows = Vec::new();
    let mut omitted = 0;
    for id in ids
        .into_iter()
        .filter(|id| only.is_none_or(|only| only == *id))
    {
        let left = left.get(id);
        let right = right.get(id);
        let (change, layer, fields) = match (left, right) {
            (None, Some(layer)) => ("added", layer, Vec::new()),
            (Some(layer), None) => ("removed", layer, Vec::new()),
            (Some(left), Some(right)) => {
                let left = object(*left)?;
                let after_layer = object(*right)?;
                let mut fields = changed(&left, &after_layer)
                    .map(|key| FieldDifference {
                        field: key.into(),
                        before: brief(left.get(key)),
                        after: brief(after_layer.get(key)),
                    })
                    .collect::<Vec<_>>();
                let before_parent = left_parents.get(id).copied();
                let after_parent = right_parents.get(id).copied();
                if before_parent != after_parent {
                    fields.push(FieldDifference {
                        field: "parent".into(),
                        before: before_parent.map(Value::from),
                        after: after_parent.map(Value::from),
                    });
                }
                if left_order.get(id) != right_order.get(id) {
                    fields.push(FieldDifference {
                        field: "order".into(),
                        before: left_order.get(id).copied().map(Value::from),
                        after: right_order.get(id).copied().map(Value::from),
                    });
                }
                if fields.is_empty() {
                    continue;
                }
                ("modified", right, fields)
            }
            _ => unreachable!(),
        };
        if rows.len() >= limit {
            omitted += 1;
            continue;
        }
        rows.push(LayerDifference {
            id: id.into(),
            name: layer.name.clone().unwrap_or_else(|| id.into()),
            change,
            fields,
            revertible: false,
        });
    }
    Ok((rows, omitted))
}

fn inverse_changes(
    before: &Document,
    after: &Document,
    current: &Document,
    id: &str,
) -> Result<Vec<Value>, String> {
    let read = |document: &Document| -> Result<Map<String, Value>, String> {
        document.require_root_layer(id, "revert")?;
        let layer = &document.layers[document.layer_index(id)?];
        if layer.raster.is_some() || layer.instance.is_some() || layer.typography.is_some() {
            return Err(
                "selective revert supports top-level vector layers without asset-backed content"
                    .into(),
            );
        }
        object(layer).map_err(|error| error.to_string())
    };
    let before = read(before)?;
    let after = read(after)?;
    let current_layer = read(current)?;
    current.unlocked_index(id)?;
    if current_layer["kind"] != after["kind"] {
        return Err("the layer type changed after the selected revision".into());
    }
    let fields = changed(&before, &after).collect::<Vec<_>>();
    if fields.is_empty() || fields.iter().any(|key| !EDITABLE_FIELDS.contains(key)) {
        return Err(
            "the selected change includes unsupported layer properties or structure".into(),
        );
    }
    if fields.iter().any(|key| {
        current_layer.get(*key) != after.get(*key)
            || match *key {
                "fill" => ["gradient", "pattern", "fill_token"]
                    .iter()
                    .any(|key| current_layer.contains_key(*key)),
                "stroke" => current_layer.contains_key("stroke_token"),
                _ => false,
            }
    }) {
        return Err("the selected layer properties changed after the chosen revision".into());
    }
    let mut changes = Vec::new();
    if fields.iter().any(|field| matches!(*field, "x" | "y")) {
        let position = |axis: &str| {
            if fields.contains(&axis) {
                &before[axis]
            } else {
                &current_layer[axis]
            }
        };
        changes.push(json!({"op":"move","id":id,"x":position("x"),"y":position("y")}));
    }
    let mut settings = Map::new();
    for key in fields.into_iter().filter(|key| !matches!(*key, "x" | "y")) {
        let value = match before.get(key) {
            Some(value) => value.clone(),
            None if key == "blend" => json!("normal"),
            None => return Err(format!("selective revert cannot clear the {key} property")),
        };
        settings.insert(key.into(), value);
    }
    if !settings.is_empty() {
        settings.insert("op".into(), json!("set"));
        settings.insert("id".into(), json!(id));
        changes.push(Value::Object(settings));
    }
    Ok(changes)
}
