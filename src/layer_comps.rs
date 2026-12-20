mod export;
pub use export::{
    LAYER_COMP_EXPORT_MAX_BYTES, LAYER_COMP_EXPORT_MAX_PIXELS, LayerCompExportEntry,
    LayerCompExportOptions, LayerCompImageFormat,
};

use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Blend, Document,
    groups::{Hierarchy, Node},
    valid_layer_id,
};

const MAX_COMPS: usize = 16;
const MAX_ENTRIES: usize = 256;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Options {
    visibility: bool,
    position: bool,
    appearance: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            visibility: true,
            position: true,
            appearance: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct OptionsPatch {
    #[serde(default, deserialize_with = "crate::present")]
    visibility: Option<bool>,
    #[serde(default, deserialize_with = "crate::present")]
    position: Option<bool>,
    #[serde(default, deserialize_with = "crate::present")]
    appearance: Option<bool>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Category {
    #[default]
    All,
    Visibility,
    Position,
    Appearance,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Edit {
    Capture {
        id: String,
        name: String,
        #[serde(default)]
        comment: String,
        #[serde(default)]
        options: Options,
    },
    Update {
        id: String,
        #[serde(default)]
        what: Category,
    },
    SetOptions {
        id: String,
        name: Option<String>,
        comment: Option<String>,
        options: Option<OptionsPatch>,
    },
    Apply {
        id: String,
    },
    Next,
    Previous,
    Restore,
    Duplicate {
        id: String,
        new_id: String,
        name: Option<String>,
    },
    Reorder {
        id: String,
        index: usize,
    },
    Remove {
        id: String,
    },
    ClearMissing {
        id: Option<String>,
    },
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct LayerComps {
    comps: Vec<Comp>,
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    working: BTreeMap<String, Working>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Comp {
    id: String,
    name: String,
    comment: String,
    options: Options,
    layers: BTreeMap<String, Saved>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    group: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<String>,
    values: Values,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    missing: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Values {
    visible: bool,
    x: f64,
    y: f64,
    opacity: f64,
    blend: Blend,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Working {
    group: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<String>,
    #[serde(default)]
    missing: bool,
    visible: Option<Change<bool>>,
    x: Option<Change<f64>>,
    y: Option<Change<f64>>,
    opacity: Option<Change<f64>>,
    blend: Option<Change<Blend>>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Change<T> {
    before: T,
    applied: T,
}

#[derive(Clone, Copy)]
struct Live<'a> {
    node: Node,
    parent: Option<&'a str>,
    values: Values,
    manages_position: bool,
    locked: bool,
}

/// Report for a read-only Layer Comp projection or a guarded apply.
#[derive(Debug, Default, Serialize)]
pub struct LayerCompReport {
    /// Layers or groups with at least one property change.
    pub changed: usize,
    /// Saved object IDs that no longer refer to their original objects.
    pub missing: Vec<String>,
    /// Object IDs whose position belongs to another group or layout.
    pub position_skipped: Vec<String>,
    /// Locked objects that would need changes. Apply refuses the whole change.
    pub locked: Vec<String>,
    preserved: Vec<Preserved>,
}

impl LayerComps {
    pub(super) fn is_empty(&self) -> bool {
        self.comps.is_empty() && self.working.is_empty()
    }

    pub(crate) fn mentions_layer(&self, id: &str) -> bool {
        self.comps.iter().any(|comp| comp.layers.contains_key(id)) || self.working.contains_key(id)
    }

    fn index(&self, id: &str) -> Result<usize, String> {
        self.comps
            .iter()
            .position(|comp| comp.id == id)
            .ok_or_else(|| format!("unknown Layer Comp {id:?}"))
    }

    fn check_new_id(&self, id: &str) -> Result<(), String> {
        if !valid_layer_id(id) || self.comps.iter().any(|comp| comp.id == id) {
            return Err("Layer Comp requires a valid, unique ID".into());
        }
        if self.comps.len() >= MAX_COMPS {
            return Err(format!(
                "a project can hold at most {MAX_COMPS} Layer Comps"
            ));
        }
        Ok(())
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        let mut ids = std::collections::BTreeSet::new();
        if self.comps.len() > MAX_COMPS
            || self.working.len() > MAX_ENTRIES
            || self
                .active
                .as_ref()
                .is_some_and(|id| self.index(id).is_err())
        {
            return Err("invalid saved Photo Layer Comp collection".into());
        }
        for comp in &self.comps {
            check_label(&comp.name, &comp.comment)?;
            if !valid_layer_id(&comp.id) || !ids.insert(&comp.id) || comp.layers.len() > MAX_ENTRIES
            {
                return Err("invalid or oversized saved Photo Layer Comp".into());
            }
            for (id, saved) in &comp.layers {
                validate_reference(id, saved.parent.as_deref())?;
                saved.values.validate(saved.group)?;
            }
        }
        for (id, working) in &self.working {
            validate_reference(id, working.parent.as_deref())?;
            working.validate()?;
        }
        Ok(())
    }
}

fn check_label(name: &str, comment: &str) -> Result<(), String> {
    if name.trim().is_empty()
        || name.chars().count() > 80
        || name.chars().any(char::is_control)
        || comment.chars().count() > 500
        || comment.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(
            "Layer Comp names require 1 to 80 characters and comments allow up to 500".into(),
        );
    }
    Ok(())
}

fn validate_reference(id: &str, parent: Option<&str>) -> Result<(), String> {
    if valid_layer_id(id) && parent.is_none_or(valid_layer_id) {
        Ok(())
    } else {
        Err("invalid saved Layer Comp object ID".into())
    }
}

impl Values {
    fn validate(self, group: bool) -> Result<(), String> {
        if self.x.is_finite()
            && self.y.is_finite()
            && (0.0..=1.0).contains(&self.opacity)
            && (group || self.blend != Blend::PassThrough)
        {
            Ok(())
        } else {
            Err("invalid saved Layer Comp layer properties".into())
        }
    }
}

impl Working {
    fn new(live: Live<'_>) -> Self {
        Self {
            group: matches!(live.node, Node::Group(_)),
            parent: live.parent.map(str::to_owned),
            missing: false,
            visible: None,
            x: None,
            y: None,
            opacity: None,
            blend: None,
        }
    }

    fn validate(&self) -> Result<(), String> {
        for value in [self.x, self.y].into_iter().flatten() {
            if !value.before.is_finite() || !value.applied.is_finite() {
                return Err("invalid saved Layer Comp restore position".into());
            }
        }
        if self.opacity.is_some_and(|value| {
            !(0.0..=1.0).contains(&value.before) || !(0.0..=1.0).contains(&value.applied)
        }) || !self.group
            && self.blend.is_some_and(|value| {
                value.before == Blend::PassThrough || value.applied == Blend::PassThrough
            })
        {
            return Err("invalid saved Layer Comp restore appearance".into());
        }
        Ok(())
    }

    fn record(&mut self, current: Live<'_>, applied: Values) {
        fn remember<T: PartialEq + Copy>(slot: &mut Option<Change<T>>, before: T, applied: T) {
            if before != applied {
                let before = slot
                    .filter(|old| old.applied == before)
                    .map_or(before, |old| old.before);
                *slot = (before != applied).then_some(Change { before, applied });
            }
        }
        if self.parent.as_deref() != current.parent {
            self.parent = current.parent.map(str::to_owned);
            self.x = None;
            self.y = None;
        }
        remember(&mut self.visible, current.values.visible, applied.visible);
        remember(&mut self.x, current.values.x, applied.x);
        remember(&mut self.y, current.values.y, applied.y);
        remember(&mut self.opacity, current.values.opacity, applied.opacity);
        remember(&mut self.blend, current.values.blend, applied.blend);
    }

    fn restored(&self, current: Live<'_>) -> (Values, bool) {
        fn restore<T: PartialEq + Copy>(slot: Option<Change<T>>, current: T) -> T {
            slot.filter(|old| old.applied == current)
                .map_or(current, |old| old.before)
        }
        let mut result = current.values;
        let position_allowed =
            self.parent.as_deref() == current.parent && !current.manages_position;
        if position_allowed {
            result.x = restore(self.x, result.x);
            result.y = restore(self.y, result.y);
        }
        result.visible = restore(self.visible, result.visible);
        result.opacity = restore(self.opacity, result.opacity);
        result.blend = restore(self.blend, result.blend);
        (
            result,
            !position_allowed && (self.x.is_some() || self.y.is_some()),
        )
    }
}

impl Document {
    fn comp_scene(&self) -> Result<BTreeMap<&str, Live<'_>>, String> {
        let hierarchy = Hierarchy::new(self)?;
        let mut entries = BTreeMap::new();
        for (&id, &node) in &hierarchy.nodes {
            let parent = hierarchy
                .parents
                .get(id)
                .map(|&index| self.groups[index].id.as_str());
            let manages_position = hierarchy
                .parents
                .get(id)
                .is_some_and(|&index| self.groups[index].frame.is_some());
            let values = self.comp_values(node);
            values.validate(matches!(node, Node::Group(_)))?;
            entries.insert(
                id,
                Live {
                    node,
                    parent,
                    values,
                    manages_position,
                    locked: hierarchy.unlocked(self, id).is_err(),
                },
            );
        }
        Ok(entries)
    }

    fn comp_values(&self, node: Node) -> Values {
        match node {
            Node::Layer(index) => {
                let layer = &self.layers[index];
                let [x, y] = layer.transform.map_or([layer.x, layer.y], |matrix| {
                    let [a, b, c, d, e, f] = matrix.0;
                    [a * layer.x + c * layer.y + e, b * layer.x + d * layer.y + f]
                });
                Values {
                    visible: layer.visible,
                    x,
                    y,
                    opacity: layer.opacity,
                    blend: layer.blend,
                }
            }
            Node::Group(index) => {
                let group = &self.groups[index];
                Values {
                    visible: group.visible,
                    x: group.transform.0[4],
                    y: group.transform.0[5],
                    opacity: group.opacity,
                    blend: group.blend,
                }
            }
        }
    }

    fn set_comp_values(&mut self, node: Node, before: Values, after: Values) {
        match node {
            Node::Layer(index) => {
                let layer = &mut self.layers[index];
                if let Some(matrix) = &mut layer.transform {
                    matrix.0[4] += after.x - before.x;
                    matrix.0[5] += after.y - before.y;
                } else {
                    layer.x = after.x;
                    layer.y = after.y;
                }
                layer.visible = after.visible;
                layer.opacity = after.opacity;
                layer.blend = after.blend;
            }
            Node::Group(index) => {
                let group = &mut self.groups[index];
                group.transform.0[4] = after.x;
                group.transform.0[5] = after.y;
                group.visible = after.visible;
                group.opacity = after.opacity;
                group.blend = after.blend;
            }
        }
    }

    fn capture_layer_comp(&self) -> Result<BTreeMap<String, Saved>, String> {
        if self.layers.len() + self.groups.len() > MAX_ENTRIES {
            return Err(format!(
                "Layer Comps support at most {MAX_ENTRIES} layers and groups"
            ));
        }
        Ok(self
            .comp_scene()?
            .into_iter()
            .map(|(id, live)| {
                (
                    id.to_owned(),
                    Saved {
                        group: matches!(live.node, Node::Group(_)),
                        parent: live.parent.map(str::to_owned),
                        values: live.values,
                        missing: false,
                    },
                )
            })
            .collect())
    }

    pub(super) fn reconcile_layer_comps(&mut self) {
        if self.layer_comps.is_empty() {
            return;
        }
        let layers: std::collections::BTreeSet<_> =
            self.layers.iter().map(|layer| layer.id.as_str()).collect();
        let groups: std::collections::BTreeSet<_> =
            self.groups.iter().map(|group| group.id.as_str()).collect();
        let missing = |id: &str, group| {
            if group {
                !groups.contains(id)
            } else {
                !layers.contains(id)
            }
        };
        let changed = self.layer_comps.comps.iter().any(|comp| {
            comp.layers
                .iter()
                .any(|(id, state)| !state.missing && missing(id, state.group))
        }) || self
            .layer_comps
            .working
            .iter()
            .any(|(id, state)| !state.missing && missing(id, state.group));
        if changed {
            let set = Arc::make_mut(&mut self.layer_comps);
            for comp in &mut set.comps {
                for (id, state) in &mut comp.layers {
                    state.missing |= missing(id, state.group);
                }
            }
            for (id, state) in &mut set.working {
                state.missing |= missing(id, state.group);
            }
        }
    }

    /// Lists compositions in their saved navigation order.
    pub fn read_layer_comps(&self) -> Value {
        let set = &self.layer_comps;
        json!({
            "comps": set.comps.iter().map(|comp| json!({
                "id":comp.id,"name":comp.name,"comment":comp.comment,"options":comp.options,
                "layers":comp.layers.len(),
                "missing_layers":comp.layers.iter().filter(|(_, state)| state.missing).map(|(id,_)|id).collect::<Vec<_>>()
            })).collect::<Vec<_>>(),
            "last_applied":set.active,
            "can_restore":!set.working.is_empty(),
            "maximum_comps":MAX_COMPS
        })
    }

    fn plan_layer_comp(
        &self,
        comp: Option<&Comp>,
        working: &BTreeMap<String, Working>,
    ) -> Result<(Vec<Planned>, LayerCompReport), String> {
        let scene = self.comp_scene()?;
        let mut report = LayerCompReport::default();
        let mut plan = Vec::new();
        fn consider(
            plan: &mut Vec<Planned>,
            report: &mut LayerCompReport,
            id: &str,
            live: Live<'_>,
            after: Values,
        ) {
            if live.values != after {
                report.changed += 1;
                if live.locked {
                    report.locked.push(id.into());
                }
                plan.push(Planned {
                    id: id.into(),
                    node: live.node,
                    parent: live.parent.map(str::to_owned),
                    before: live.values,
                    after,
                });
            }
        }
        if let Some(comp) = comp {
            for (id, saved) in &comp.layers {
                let Some(&live) = scene.get(id.as_str()).filter(|live| {
                    !saved.missing && saved.group == matches!(live.node, Node::Group(_))
                }) else {
                    report.missing.push(id.clone());
                    continue;
                };
                let mut after = live.values;
                if comp.options.visibility {
                    after.visible = saved.values.visible;
                }
                if comp.options.position {
                    if live.parent == saved.parent.as_deref() && !live.manages_position {
                        after.x = saved.values.x;
                        after.y = saved.values.y;
                    } else {
                        report.position_skipped.push(id.clone());
                    }
                }
                if comp.options.appearance {
                    after.opacity = saved.values.opacity;
                    after.blend = saved.values.blend;
                }
                consider(&mut plan, &mut report, id, live, after);
            }
        } else {
            for (id, saved) in working {
                let Some(&live) = scene.get(id.as_str()).filter(|live| {
                    !saved.missing && saved.group == matches!(live.node, Node::Group(_))
                }) else {
                    report.missing.push(id.clone());
                    continue;
                };
                let (after, skipped) = saved.restored(live);
                if skipped {
                    report.position_skipped.push(id.clone());
                }
                let fields = saved.preserved_fields(live);
                if !fields.is_empty() {
                    report.preserved.push(Preserved {
                        id: id.clone(),
                        fields,
                    });
                }
                consider(&mut plan, &mut report, id, live, after);
            }
        }
        Ok((plan, report))
    }

    /// Inspects a proposed composition or working-state restoration.
    pub fn preview_layer_comp(&self, id: Option<&str>) -> Result<LayerCompReport, String> {
        let comp = id
            .map(|id| self.layer_comps.index(id))
            .transpose()?
            .map(|index| &self.layer_comps.comps[index]);
        self.plan_layer_comp(comp, &self.layer_comps.working)
            .map(|(_, report)| report)
    }

    /// Renders an applicable composition without changing the project.
    pub fn preview_layer_comp_png(&self, id: Option<&str>) -> Result<Vec<u8>, String> {
        self.layer_comp_projection(id)?.render_png(None, 1, None)
    }

    fn layer_comp_projection(&self, id: Option<&str>) -> Result<Self, String> {
        let comp = id
            .map(|id| self.layer_comps.index(id))
            .transpose()?
            .map(|index| &self.layer_comps.comps[index]);
        let (plan, report) = self.plan_layer_comp(comp, &self.layer_comps.working)?;
        check_locks(&report)?;
        let mut view = self.clone();
        for item in plan {
            view.set_comp_values(item.node, item.before, item.after);
        }
        view.validate()?;
        Ok(view)
    }

    pub(super) fn edit_layer_comps(&mut self, edit: Edit) -> Result<(), String> {
        self.reconcile_layer_comps();
        let mut set = (*self.layer_comps).clone();
        match edit {
            Edit::Capture {
                id,
                name,
                comment,
                options,
            } => {
                set.check_new_id(&id)?;
                check_label(&name, &comment)?;
                set.comps.push(Comp {
                    id: id.clone(),
                    name,
                    comment,
                    options,
                    layers: self.capture_layer_comp()?,
                });
                set.active = Some(id);
            }
            Edit::Update { id, what } => {
                let current = self.capture_layer_comp()?;
                if id == "*" {
                    for comp in &mut set.comps {
                        comp.update(&current, what);
                    }
                } else {
                    let index = set.index(&id)?;
                    set.comps[index].update(&current, what);
                }
            }
            Edit::SetOptions {
                id,
                name,
                comment,
                options,
            } => {
                let index = set.index(&id)?;
                let comp = &mut set.comps[index];
                if let Some(name) = name {
                    comp.name = name;
                }
                if let Some(comment) = comment {
                    comp.comment = comment;
                }
                if let Some(options) = options {
                    if let Some(value) = options.visibility {
                        comp.options.visibility = value;
                    }
                    if let Some(value) = options.position {
                        comp.options.position = value;
                    }
                    if let Some(value) = options.appearance {
                        comp.options.appearance = value;
                    }
                }
                check_label(&comp.name, &comp.comment)?;
            }
            Edit::Duplicate { id, new_id, name } => {
                set.check_new_id(&new_id)?;
                let index = set.index(&id)?;
                let mut copy = set.comps[index].clone();
                copy.id = new_id;
                copy.name = name.unwrap_or_else(|| {
                    format!("{} copy", copy.name.chars().take(75).collect::<String>())
                });
                check_label(&copy.name, &copy.comment)?;
                set.comps.insert(index + 1, copy);
            }
            Edit::Reorder { id, index } => {
                if index >= set.comps.len() {
                    return Err("Layer Comp order index is outside the list".into());
                }
                let previous = set.index(&id)?;
                let comp = set.comps.remove(previous);
                set.comps.insert(index, comp);
            }
            Edit::Remove { id } => {
                let index = set.index(&id)?;
                set.comps.remove(index);
                if set.active.as_deref() == Some(&id) {
                    set.active = None;
                }
            }
            Edit::ClearMissing { id } => {
                let index = id.as_deref().map(|id| set.index(id)).transpose()?;
                for (i, comp) in set.comps.iter_mut().enumerate() {
                    if index.is_none_or(|index| i == index) {
                        comp.layers.retain(|_, item| !item.missing);
                    }
                }
            }
            Edit::Restore => {
                if set.working.is_empty() {
                    return Err("there is no working Layer Comp state to restore".into());
                }
                let (plan, report) = self.plan_layer_comp(None, &set.working)?;
                check_locks(&report)?;
                for item in plan {
                    self.set_comp_values(item.node, item.before, item.after);
                }
                set.working.clear();
                set.active = None;
            }
            Edit::Apply { .. } | Edit::Next | Edit::Previous => {
                let index = match edit {
                    Edit::Apply { id } => set.index(&id)?,
                    _ if set.comps.is_empty() => {
                        return Err("there are no saved Layer Comps".into());
                    }
                    Edit::Next => set.active.as_deref().map_or(Ok(0), |id| {
                        set.index(id).map(|index| (index + 1) % set.comps.len())
                    })?,
                    Edit::Previous => {
                        set.active
                            .as_deref()
                            .map_or(Ok(set.comps.len() - 1), |id| {
                                set.index(id)
                                    .map(|index| (index + set.comps.len() - 1) % set.comps.len())
                            })?
                    }
                    _ => unreachable!(),
                };
                let comp = &set.comps[index];
                let (plan, report) = self.plan_layer_comp(Some(comp), &set.working)?;
                check_locks(&report)?;
                for item in plan {
                    self.set_comp_values(item.node, item.before, item.after);
                    let live = Live {
                        node: item.node,
                        parent: item.parent.as_deref(),
                        values: item.before,
                        manages_position: false,
                        locked: false,
                    };
                    let applied = self.comp_values(item.node);
                    let working = set
                        .working
                        .entry(item.id)
                        .or_insert_with(|| Working::new(live));
                    if working.missing || working.group != matches!(item.node, Node::Group(_)) {
                        *working = Working::new(live);
                    }
                    working.record(live, applied);
                }
                set.working.retain(|_, item| {
                    item.visible.is_some()
                        || item.x.is_some()
                        || item.y.is_some()
                        || item.opacity.is_some()
                        || item.blend.is_some()
                });
                set.active = Some(comp.id.clone());
            }
        }
        set.validate()?;
        self.layer_comps = Arc::new(set);
        Ok(())
    }
}

impl Comp {
    fn update(&mut self, current: &BTreeMap<String, Saved>, what: Category) {
        if matches!(what, Category::All) {
            self.layers.clone_from(current);
            return;
        }
        for (id, saved) in current {
            let state = self
                .layers
                .entry(id.clone())
                .or_insert_with(|| saved.clone());
            if state.missing || state.group != saved.group {
                continue;
            }
            match what {
                Category::All => unreachable!(),
                Category::Visibility => state.values.visible = saved.values.visible,
                Category::Position => {
                    state.values.x = saved.values.x;
                    state.values.y = saved.values.y;
                    state.parent.clone_from(&saved.parent);
                }
                Category::Appearance => {
                    state.values.opacity = saved.values.opacity;
                    state.values.blend = saved.values.blend;
                }
            }
        }
    }
}

impl Working {
    fn preserved_fields(&self, live: Live<'_>) -> Vec<&'static str> {
        let mut fields = Vec::new();
        if self
            .visible
            .is_some_and(|saved| saved.applied != live.values.visible)
        {
            fields.push("visibility");
        }
        if self.x.is_some_and(|saved| saved.applied != live.values.x) {
            fields.push("x");
        }
        if self.y.is_some_and(|saved| saved.applied != live.values.y) {
            fields.push("y");
        }
        if self
            .opacity
            .is_some_and(|saved| saved.applied != live.values.opacity)
        {
            fields.push("opacity");
        }
        if self
            .blend
            .is_some_and(|saved| saved.applied != live.values.blend)
        {
            fields.push("blend");
        }
        fields
    }
}

#[derive(Debug, Serialize)]
struct Preserved {
    id: String,
    fields: Vec<&'static str>,
}

struct Planned {
    id: String,
    node: Node,
    parent: Option<String>,
    before: Values,
    after: Values,
}

fn check_locks(report: &LayerCompReport) -> Result<(), String> {
    if report.locked.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "Layer Comp would change locked layers or groups: {}",
            report.locked.join(", ")
        ))
    }
}
