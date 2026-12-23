use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Blend, Document, Shape,
    groups::{Group, Hierarchy, Matrix, Node},
    presentation, valid_layer_id,
};

mod transfer;
use transfer::RoleTransfer;

const MAX_COMPONENTS: usize = 32;
const MAX_VARIANTS: usize = 12;
const MAX_ROLES: usize = 64;
const MAX_INSTANCES: usize = 96;
const MAX_SOURCE_NODES: usize = 2048;
const MAX_INSTANCE_NODES: usize = 2048;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ComponentLibrary {
    pub(super) definitions: BTreeMap<String, Definition>,
    pub(super) instances: BTreeMap<String, ComponentInstance>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Definition {
    pub(super) name: String,
    pub(super) default_variant: String,
    roles: BTreeMap<String, Role>,
    pub(super) variants: BTreeMap<String, Variant>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Role {
    kind: RoleKind,
    parent: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RoleKind {
    Group,
    Rectangle,
    Ellipse,
    Path,
    Text,
    Raster,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Variant {
    pub(super) name: String,
    pub(super) root: String,
    pub(super) nodes: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ComponentInstance {
    pub(super) component: String,
    pub(super) variant: String,
    pub(super) nodes: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) overrides: BTreeMap<String, Fields>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Fields {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) fill: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) stroke: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) visible: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) opacity: Option<f64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Field {
    Text,
    Fill,
    Stroke,
    Visible,
    Opacity,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ComponentEdit {
    Create {
        id: String,
        name: String,
        root: String,
        variant: String,
        variant_name: Option<String>,
    },
    AddVariant {
        id: String,
        variant: String,
        root: String,
        name: String,
    },
    Place {
        id: String,
        component: String,
        variant: Option<String>,
        name: Option<String>,
        x: f64,
        y: f64,
        parent: Option<String>,
    },
    SetInstance {
        id: String,
        variant: Option<String>,
        name: Option<String>,
        x: Option<f64>,
        y: Option<f64>,
    },
    SetOverride {
        id: String,
        role: String,
        fields: Fields,
    },
    ClearOverride {
        id: String,
        role: String,
        field: Option<Field>,
    },
    TransferOverrides(RoleTransfer),
    #[serde(skip)]
    ClearTransfer {
        id: String,
        fields: BTreeMap<String, Vec<Field>>,
    },
    Detach {
        id: String,
    },
}

#[derive(Default)]
pub(super) struct ComponentGuard {
    replicas: BTreeMap<String, Vec<u8>>,
    sources: BTreeMap<String, Vec<u8>>,
}

struct SourceNode {
    id: String,
    role: Role,
}

fn key(id: &str) -> Result<(), String> {
    if id.len() > 96 || !valid_layer_id(id) {
        return Err(format!("invalid component ID {id:?}"));
    }
    Ok(())
}

fn name(value: &str) -> Result<(), String> {
    presentation::validate_name(value)?;
    if value.trim().is_empty() {
        return Err("a component or variant needs a name".into());
    }
    Ok(())
}

impl Fields {
    pub(super) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn validate(&self, kind: RoleKind) -> Result<(), String> {
        if self.is_empty() {
            return Err("provide at least one component override field".into());
        }
        if self.text.is_some() && kind != RoleKind::Text {
            return Err("text overrides require an editable text role".into());
        }
        if (self.fill.is_some() || self.stroke.is_some())
            && matches!(kind, RoleKind::Group | RoleKind::Raster)
        {
            return Err("fill and stroke overrides require a vector or text role".into());
        }
        for paint in [&self.fill, &self.stroke].into_iter().flatten() {
            if paint != "none" && !crate::valid_hex_paint(paint) {
                return Err("component paints must be hex colors or none".into());
            }
        }
        if self
            .opacity
            .is_some_and(|value| !(0.0..=1.0).contains(&value))
        {
            return Err("component opacity must be between 0 and 1".into());
        }
        Ok(())
    }

    fn patch(&mut self, next: Self) {
        if next.text.is_some() {
            self.text = next.text;
        }
        if next.fill.is_some() {
            self.fill = next.fill;
        }
        if next.stroke.is_some() {
            self.stroke = next.stroke;
        }
        if next.visible.is_some() {
            self.visible = next.visible;
        }
        if next.opacity.is_some() {
            self.opacity = next.opacity;
        }
    }

    fn clear(&mut self, field: Field) {
        match field {
            Field::Text => self.text = None,
            Field::Fill => self.fill = None,
            Field::Stroke => self.stroke = None,
            Field::Visible => self.visible = None,
            Field::Opacity => self.opacity = None,
        }
    }
}

impl Definition {
    pub(crate) fn accepts_library_refresh(&self, next: &Self) -> bool {
        self.roles == next.roles
            && self.variants.iter().all(|(id, current)| {
                next.variants.get(id).is_some_and(|variant| {
                    variant.nodes == current.nodes && variant.root == current.root
                })
            })
    }

    fn variant(&self, id: &str) -> Result<&Variant, String> {
        self.variants
            .get(id)
            .ok_or_else(|| format!("unknown component variant {id:?}"))
    }

    fn default_variant(&self) -> Result<&Variant, String> {
        self.variant(&self.default_variant)
    }
}

impl ComponentLibrary {
    pub(super) fn is_empty(&self) -> bool {
        self.definitions.is_empty() && self.instances.is_empty()
    }

    fn definition(&self, id: &str) -> Result<&Definition, String> {
        self.definitions
            .get(id)
            .ok_or_else(|| format!("unknown Canvas component {id:?}"))
    }

    fn instance(&self, id: &str) -> Result<&ComponentInstance, String> {
        self.instances
            .get(id)
            .ok_or_else(|| format!("unknown component instance {id:?}"))
    }

    pub(super) fn clipboard_member(&self, id: &str) -> bool {
        self.variant_nodes()
            .chain(self.replica_nodes())
            .any(|node| node == id)
    }

    pub(super) fn variant_nodes<'a>(&'a self) -> impl Iterator<Item = &'a str> + 'a {
        self.definitions
            .values()
            .flat_map(|definition| definition.variants.values())
            .flat_map(|variant| variant.nodes.values().map(String::as_str))
    }

    pub(super) fn replica_nodes(&self) -> impl Iterator<Item = &str> {
        self.instances
            .values()
            .flat_map(|instance| instance.nodes.values().map(String::as_str))
    }

    pub(super) fn validate(&self, document: &Document) -> Result<(), String> {
        if self.is_empty() {
            return Ok(());
        }
        if self.definitions.len() > MAX_COMPONENTS
            || self.instances.len() > MAX_INSTANCES
            || self.variant_nodes().count() > MAX_SOURCE_NODES
            || self.replica_nodes().count() > MAX_INSTANCE_NODES
        {
            return Err("Canvas component, variant, or linked node limits exceeded".into());
        }
        let hierarchy = Hierarchy::new(document)?;
        let mut masters = BTreeSet::new();
        for (id, definition) in &self.definitions {
            key(id)?;
            name(&definition.name)?;
            definition.default_variant()?;
            if definition.variants.len() > MAX_VARIANTS {
                return Err(format!(
                    "a component supports at most {MAX_VARIANTS} variants"
                ));
            }
            for (tag, variant) in &definition.variants {
                key(tag)?;
                name(&variant.name)?;
                let sources = walk(document, &hierarchy, &variant.root)?;
                let reverse = variant
                    .nodes
                    .iter()
                    .map(|(role, id)| (id.as_str(), role.as_str()))
                    .collect::<BTreeMap<_, _>>();
                if sources.len() != definition.roles.len()
                    || reverse.len() != sources.len()
                    || variant.nodes.len() != sources.len()
                {
                    return Err(format!(
                        "component variant {tag:?} changed structure; source roles must remain intact"
                    ));
                }
                for source in sources {
                    let role = reverse
                        .get(source.id.as_str())
                        .and_then(|id| definition.roles.get(*id))
                        .ok_or_else(|| {
                            format!("component source role {:?} is missing", source.id)
                        })?;
                    let parent = source
                        .role
                        .parent
                        .as_deref()
                        .and_then(|parent| reverse.get(parent).copied());
                    if role.kind != source.role.kind
                        || role.parent.as_deref() != parent
                        || !masters.insert(source.id)
                    {
                        return Err("component source roles must preserve compatible shape types and group structure".into());
                    }
                }
            }
        }
        let mut replicas = BTreeSet::new();
        for (id, instance) in &self.instances {
            key(id)?;
            let definition = self.definition(&instance.component)?;
            let variant = definition.variant(&instance.variant)?;
            let root_role = variant
                .nodes
                .iter()
                .find(|(_, source)| *source == &variant.root)
                .map(|(role, _)| role)
                .ok_or("component variant source root is missing")?;
            let Node::Group(index) = locate(&hierarchy, id)? else {
                return Err("component wrapper must be a group".into());
            };
            let wrapper = &document.groups[index];
            if wrapper.frame.is_some()
                || wrapper.clip.is_some()
                || wrapper.members.len() != 1
                || instance.nodes.get(root_role) != wrapper.members.first()
                || instance.nodes.len() != definition.roles.len()
            {
                return Err(format!(
                    "component instance {id:?} must retain its linked structure; detach it first"
                ));
            }
            for (role, node) in &instance.nodes {
                if masters.contains(node)
                    || !replicas.insert(node)
                    || self.instances.contains_key(node)
                {
                    return Err(
                        "nested or shared component instance projections are unsupported".into(),
                    );
                }
                let source = definition.roles.get(role).ok_or("unknown component role")?;
                let parent = source
                    .parent
                    .as_ref()
                    .and_then(|id| instance.nodes.get(id))
                    .map_or(id.as_str(), String::as_str);
                let intended = match locate(&hierarchy, parent)? {
                    Node::Group(index) => index,
                    _ => return Err("invalid component replica parent".into()),
                };
                let actual = locate(&hierarchy, node)?;
                let child_count = definition
                    .roles
                    .values()
                    .filter(|child| child.parent.as_ref() == Some(role))
                    .count();
                if hierarchy.parents.get(node.as_str()) != Some(&intended)
                    || layer_kind(document, actual)? != source.kind
                    || matches!(actual,Node::Group(group) if document.groups[group].members.len()!=child_count)
                {
                    return Err("component instance roles do not match the source structure; detach before editing child geometry".into());
                }
            }
            for (role, fields) in &instance.overrides {
                fields.validate(
                    definition
                        .roles
                        .get(role)
                        .ok_or("unknown override role")?
                        .kind,
                )?;
            }
        }
        // A template cannot contain a linked wrapper, even if its inner roles
        // would otherwise look like an ordinary group subtree.
        if self.instances.keys().any(|id| masters.contains(id)) {
            return Err("component sources cannot contain linked instances".into());
        }
        Ok(())
    }

    fn effective_variant(&self, instance: &ComponentInstance) -> Result<&Variant, String> {
        self.definition(&instance.component)?
            .variant(&instance.variant)
    }
}

fn locate(hierarchy: &Hierarchy<'_>, id: &str) -> Result<Node, String> {
    hierarchy
        .nodes
        .get(id)
        .copied()
        .ok_or_else(|| format!("missing component artwork {id:?}"))
}

fn layer_kind(document: &Document, node: Node) -> Result<RoleKind, String> {
    let index = match node {
        Node::Layer(index) => index,
        Node::Group(index) if !document.groups[index].keyframes.is_empty() => {
            return Err("components support static artwork; remove the keys of the group".into());
        }
        Node::Group(_) => return Ok(RoleKind::Group),
    };
    let layer = &document.layers[index];
    if layer.pattern.is_some() || !layer.effects.is_empty() {
        return Err("Draw vector patterns and effects on Canvas component sources require independent artwork".into());
    }
    if layer.instance.is_some()
        || layer.span.is_some()
        || !layer.keyframes.is_empty()
        || document.is_smart_layer(&layer.id)
        || layer
            .typography
            .as_ref()
            .is_some_and(|text| text.component_path_bound())
    {
        return Err("components support static artwork without motion, path-bound text, or embedded Smart Objects".into());
    }
    Ok(if layer.typography.is_some() {
        RoleKind::Text
    } else {
        match layer.kind {
            Shape::Rectangle => RoleKind::Rectangle,
            Shape::Ellipse => RoleKind::Ellipse,
            Shape::Path => RoleKind::Path,
            Shape::Raster => RoleKind::Raster,
        }
    })
}

fn walk(
    document: &Document,
    hierarchy: &Hierarchy<'_>,
    root: &str,
) -> Result<Vec<SourceNode>, String> {
    if hierarchy.parents.contains_key(root) {
        return Err("component source must be top-level artwork".into());
    }
    let mut pending = vec![(root, None)];
    let mut sources = Vec::new();
    while let Some((id, parent)) = pending.pop() {
        if document.component_incompatible_compound_node(id) {
            return Err(
                "expand Draw compounds before using them in Canvas component sources".into(),
            );
        }
        if sources.len() == MAX_ROLES {
            return Err(format!(
                "a component variant supports at most {MAX_ROLES} artwork roles"
            ));
        }
        let node = locate(hierarchy, id)?;
        sources.push(SourceNode {
            id: id.into(),
            role: Role {
                kind: layer_kind(document, node)?,
                parent: parent.map(str::to_owned),
            },
        });
        if let Node::Group(index) = node {
            pending.extend(
                document.groups[index]
                    .members
                    .iter()
                    .rev()
                    .map(|child| (child.as_str(), Some(id))),
            );
        }
    }
    Ok(sources)
}

fn fingerprint<'a>(
    document: &Document,
    hierarchy: &Hierarchy<'_>,
    nodes: impl Iterator<Item = &'a str>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    nodes
        .map(|id| {
            let bytes = match locate(hierarchy, id)? {
                Node::Layer(index) => serde_json::to_vec(&document.layers[index]),
                Node::Group(index) => serde_json::to_vec(&document.groups[index]),
            }
            .map_err(|error| error.to_string())?;
            Ok((id.to_owned(), bytes))
        })
        .collect()
}

impl Document {
    pub(super) fn component_guard(&self) -> Result<ComponentGuard, String> {
        if self.components.is_empty() {
            return Ok(ComponentGuard::default());
        }
        let hierarchy = Hierarchy::new(self)?;
        Ok(ComponentGuard {
            replicas: fingerprint(self, &hierarchy, self.components.replica_nodes())?,
            sources: fingerprint(self, &hierarchy, self.components.variant_nodes())?,
        })
    }

    pub(super) fn guard_component_duplicate(&self, id: &str) -> Result<(), String> {
        if self.components.instances.is_empty() {
            return Ok(());
        }
        let hierarchy = Hierarchy::new(self)?;
        for instance in self.components.instances.keys() {
            let mut node = instance.as_str();
            loop {
                if node == id {
                    return Err("duplicating a linked instance or its parent would lose its component linkage; place another instance or detach first".into());
                }
                let Some(&parent) = hierarchy.parents.get(node) else {
                    break;
                };
                node = &self.groups[parent].id;
            }
        }
        Ok(())
    }

    pub(super) fn settle_components(
        &mut self,
        guard: &ComponentGuard,
        work: &mut usize,
    ) -> Result<bool, String> {
        if self.components.is_empty() && guard.replicas.is_empty() {
            return Ok(false);
        }
        self.components.validate(self)?;
        let now = self.component_guard()?;
        if now.replicas != guard.replicas {
            return Err("linked instance artwork cannot be edited directly; edit a component override or detach the instance".into());
        }
        let mut changed = Vec::new();
        for (id, instance) in &self.components.instances {
            let variant = self.components.effective_variant(instance)?;
            if variant
                .nodes
                .values()
                .any(|node| now.sources.get(node) != guard.sources.get(node))
            {
                changed.push(id.clone());
            }
        }
        for id in &changed {
            self.rebuild_component(id, work)?;
        }
        Ok(!changed.is_empty())
    }

    pub(super) fn edit_component(
        &mut self,
        edit: ComponentEdit,
        work: &mut usize,
    ) -> Result<(), String> {
        let mut rebuild = None;
        match edit {
            ComponentEdit::Create {
                id,
                name: label,
                root,
                variant,
                variant_name,
            } => {
                key(&id)?;
                key(&variant)?;
                name(&label)?;
                let hierarchy = Hierarchy::new(self)?;
                if self.components.definitions.contains_key(&id) {
                    return Err(format!("component {id:?} already exists"));
                }
                let root = self.resolve_selection(&root)?.to_owned();
                let sources = walk(self, &hierarchy, &root)?;
                let nodes = sources
                    .iter()
                    .map(|source| (source.id.clone(), source.id.clone()))
                    .collect();
                let roles = sources
                    .into_iter()
                    .map(|source| (source.id, source.role))
                    .collect();
                self.components.definitions.insert(
                    id,
                    Definition {
                        name: label,
                        default_variant: variant.clone(),
                        roles,
                        variants: BTreeMap::from([(
                            variant.clone(),
                            Variant {
                                name: variant_name.unwrap_or(variant),
                                root,
                                nodes,
                            },
                        )]),
                    },
                );
            }
            ComponentEdit::AddVariant {
                id,
                variant,
                root,
                name: label,
            } => {
                key(&variant)?;
                name(&label)?;
                let hierarchy = Hierarchy::new(self)?;
                let root = self.resolve_selection(&root)?.to_owned();
                let definition = self.components.definition(&id)?;
                if definition.variants.contains_key(&variant) {
                    return Err(format!("component variant {variant:?} already exists"));
                }
                let base = definition.default_variant()?;
                let order = walk(self, &hierarchy, &base.root)?;
                let sources = walk(self, &hierarchy, &root)?;
                if order.len() != sources.len() {
                    return Err(
                        "component variant artwork must match the default role structure".into(),
                    );
                }
                let keys = base
                    .nodes
                    .iter()
                    .map(|(role, source)| (source.as_str(), role.as_str()))
                    .collect::<BTreeMap<_, _>>();
                let nodes = order
                    .iter()
                    .zip(sources)
                    .map(|(base, source)| (keys[base.id.as_str()].to_owned(), source.id))
                    .collect();
                self.components
                    .definitions
                    .get_mut(&id)
                    .expect("known component")
                    .variants
                    .insert(
                        variant,
                        Variant {
                            name: label,
                            root,
                            nodes,
                        },
                    );
            }
            ComponentEdit::Place {
                id,
                component,
                variant,
                name: label,
                x,
                y,
                parent,
            } => {
                key(&id)?;
                let hierarchy = Hierarchy::new(self)?;
                if hierarchy.nodes.contains_key(id.as_str()) {
                    return Err(format!("artwork {id:?} already exists"));
                }
                let definition = self.components.definition(&component)?;
                let variant = variant.unwrap_or_else(|| definition.default_variant.clone());
                let source = definition.variant(&variant)?;
                let label = label.unwrap_or_else(|| definition.name.clone());
                name(&label)?;
                let matrix = Matrix([1.0, 0.0, 0.0, 1.0, x, y]);
                matrix.validate()?;
                let mut nodes = BTreeMap::new();
                let mut ordinal = 0;
                for role in definition.roles.keys() {
                    let node = loop {
                        ordinal += 1;
                        let next = format!("{id}-component-{ordinal}");
                        if !hierarchy.nodes.contains_key(next.as_str()) {
                            break next;
                        }
                    };
                    nodes.insert(role.clone(), node);
                }
                let root_role = source
                    .nodes
                    .iter()
                    .find(|(_, node)| *node == &source.root)
                    .map(|(role, _)| role)
                    .ok_or("component source root is missing")?;
                let parent_index = if let Some(parent) = parent.as_deref() {
                    let Node::Group(index) = locate(&hierarchy, parent)? else {
                        return Err("component parent must be a group".into());
                    };
                    Some(index)
                } else {
                    None
                };
                let member = nodes[root_role].clone();
                self.components.instances.insert(
                    id.clone(),
                    ComponentInstance {
                        component,
                        variant,
                        nodes,
                        overrides: BTreeMap::new(),
                    },
                );
                self.rebuild_component(&id, work)?;
                self.groups.push(Group {
                    keyframes: Vec::new(),
                    effects: Vec::new(),
                    envelope: None,
                    object_blend: None,
                    id: id.clone(),
                    members: vec![member],
                    transform: matrix,
                    clip: None,
                    name: Some(label),
                    frame: None,
                    frame_items: BTreeMap::new(),
                    blend: Blend::PassThrough,
                    opacity: 1.0,
                    visible: true,
                });
                if let Some(index) = parent_index {
                    self.groups[index].members.push(id);
                }
                self.refresh_component_paint_order()?;
            }
            ComponentEdit::SetInstance {
                id,
                variant,
                name: label,
                x,
                y,
            } => {
                if variant.is_none() && label.is_none() && x.is_none() && y.is_none() {
                    return Err(
                        "provide a variant, name, or position for the component instance".into(),
                    );
                }
                let instance = self.components.instance(&id)?;
                let definition = self.components.definition(&instance.component)?;
                if let Some(tag) = &variant {
                    definition.variant(tag)?;
                }
                let hierarchy = Hierarchy::new(self)?;
                let Node::Group(index) = locate(&hierarchy, &id)? else {
                    return Err("invalid component wrapper".into());
                };
                if (x.is_some() || y.is_some()) && hierarchy.parents.contains_key(id.as_str()) {
                    return Err(
                        "use group transform to position an instance nested in another group"
                            .into(),
                    );
                }
                let wrapper = &mut self.groups[index];
                if let Some(label) = label {
                    name(&label)?;
                    wrapper.name = Some(label);
                }
                if let Some(x) = x {
                    wrapper.transform.0[4] = x;
                }
                if let Some(y) = y {
                    wrapper.transform.0[5] = y;
                }
                wrapper.transform.validate()?;
                if let Some(variant) = variant {
                    self.components
                        .instances
                        .get_mut(&id)
                        .expect("known instance")
                        .variant = variant;
                    rebuild = Some(id);
                }
            }
            ComponentEdit::SetOverride { id, role, fields } => {
                let instance = self.components.instance(&id)?;
                let definition = self.components.definition(&instance.component)?;
                fields.validate(
                    definition
                        .roles
                        .get(&role)
                        .ok_or("unknown component role")?
                        .kind,
                )?;
                self.components
                    .instances
                    .get_mut(&id)
                    .expect("known instance")
                    .overrides
                    .entry(role)
                    .or_default()
                    .patch(fields);
                rebuild = Some(id);
            }
            ComponentEdit::ClearOverride { id, role, field } => {
                let instance = self
                    .components
                    .instances
                    .get_mut(&id)
                    .ok_or("unknown component instance")?;
                let fields = instance
                    .overrides
                    .get_mut(&role)
                    .ok_or("no local override for this component role")?;
                if let Some(field) = field {
                    fields.clear(field);
                }
                if field.is_none() || fields.is_empty() {
                    instance.overrides.remove(&role);
                }
                rebuild = Some(id);
            }
            ComponentEdit::TransferOverrides(_) => {
                return Err("component override transfer must be the only edit in a batch".into());
            }
            ComponentEdit::ClearTransfer { id, fields } => {
                let instance = self
                    .components
                    .instances
                    .get_mut(&id)
                    .ok_or("unknown component instance")?;
                for (role, selected) in fields {
                    let overrides = instance
                        .overrides
                        .get_mut(&role)
                        .ok_or("no local overrides for the selected component role")?;
                    for field in selected {
                        overrides.clear(field);
                    }
                    if overrides.is_empty() {
                        instance.overrides.remove(&role);
                    }
                }
                rebuild = Some(id);
            }
            ComponentEdit::Detach { id } => {
                self.components
                    .instances
                    .remove(&id)
                    .ok_or("unknown component instance")?;
            }
        }
        if let Some(id) = rebuild {
            self.rebuild_component(&id, work)?;
        }
        self.components.validate(self)
    }

    pub(super) fn rebuild_component(&mut self, id: &str, work: &mut usize) -> Result<(), String> {
        let instance = self.components.instance(id)?.clone();
        let variant = self.components.effective_variant(&instance)?.clone();
        let hierarchy = Hierarchy::new(self)?;
        let bounds = self.bounds(&variant.root)?;
        let origin = Matrix([1.0, 0.0, 0.0, 1.0, -bounds.x, -bounds.y]);
        let mapping = variant
            .nodes
            .iter()
            .map(|(role, node)| (node.as_str(), instance.nodes[role].as_str()))
            .collect::<BTreeMap<_, _>>();
        let mut text = Vec::new();
        let mut layers = Vec::new();
        let mut groups = Vec::new();
        for (role, source_id) in &variant.nodes {
            let target = instance.nodes[role].as_str();
            let fields = instance.overrides.get(role);
            let is_root = source_id == &variant.root;
            match locate(&hierarchy, source_id)? {
                Node::Layer(index) => {
                    let mut layer = self.layers[index].clone();
                    layer.id = target.into();
                    layer.locked = false;
                    layer.track_locked = false;
                    if is_root {
                        let matrix = origin.compose(layer.transform.unwrap_or(Matrix::IDENTITY))?;
                        layer.transform = (matrix != Matrix::IDENTITY).then_some(matrix);
                    }
                    if let Some(fields) = fields {
                        if let Some(fill) = &fields.fill {
                            layer.fill = fill.clone();
                            layer.fill_token = None;
                            layer.gradient = None;
                        }
                        if let Some(stroke) = &fields.stroke {
                            layer.stroke = stroke.clone();
                            layer.stroke_token = None;
                        }
                        if let Some(visible) = fields.visible {
                            layer.visible = visible;
                        }
                        if let Some(opacity) = fields.opacity {
                            layer.opacity = opacity;
                        }
                        if let Some(value) = &fields.text {
                            text.push((target.to_owned(), value.clone()));
                        }
                    }
                    layers.push(layer);
                }
                Node::Group(index) => {
                    let mut group = self.groups[index].clone();
                    group.id = target.into();
                    group.members = group
                        .members
                        .iter()
                        .map(|id| mapping[id.as_str()].into())
                        .collect();
                    group.clip = group.clip.as_deref().map(|id| mapping[id].into());
                    group.frame_items = group
                        .frame_items
                        .iter()
                        .map(|(id, item)| (mapping[id.as_str()].into(), *item))
                        .collect();
                    if is_root {
                        group.transform = origin.compose(group.transform)?;
                    }
                    if let Some(fields) = fields {
                        if let Some(visible) = fields.visible {
                            group.visible = visible;
                        }
                        if let Some(opacity) = fields.opacity {
                            group.opacity = opacity;
                        }
                    }
                    groups.push(group);
                }
            }
        }
        for layer in layers {
            if let Some(existing) = self
                .layers
                .iter_mut()
                .find(|existing| existing.id == layer.id)
            {
                *existing = layer;
            } else {
                self.append(layer)?;
            }
        }
        for group in groups {
            if let Some(existing) = self
                .groups
                .iter_mut()
                .find(|existing| existing.id == group.id)
            {
                *existing = group;
            } else {
                self.groups.push(group);
            }
        }
        self.refresh_component_paint_order()?;
        for (id, text) in text {
            let edit = serde_json::from_value(json!({"id":id,"text":text}))
                .expect("component text fields are serializable");
            self.set_text(edit, work)?;
        }
        Ok(())
    }

    fn refresh_component_paint_order(&mut self) -> Result<(), String> {
        let order = Hierarchy::new(self)?
            .roots(self)?
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        self.reorder_leaves(&order)
    }

    /// Inspects variant sources, linked roles, and explicit and effective instance values.
    pub fn canvas_components(&self) -> Result<Value, String> {
        let hierarchy = Hierarchy::new(self)?;
        let mut instances = Vec::new();
        for (id, instance) in &self.components.instances {
            let variant = self.components.effective_variant(instance)?;
            let mut roles = Vec::new();
            for (role, source) in &variant.nodes {
                let node = &instance.nodes[role];
                let (source_name, base) = values(self, locate(&hierarchy, source)?);
                let (_, effective) = values(self, locate(&hierarchy, node)?);
                roles.push(json!({"role":role,"node":node,"source":source,"name":source_name.unwrap_or(source),
                    "override":instance.overrides.get(role),"source_values":base,"effective_values":effective}));
            }
            instances.push(
                json!({"id":id,"component":instance.component,"variant":instance.variant,
                "bounds":self.bounds(id)?,"roles":roles}),
            );
        }
        Ok(json!({"definitions":self.components.definitions,"instances":instances}))
    }

    /// Whether this document retains Canvas component definitions or links.
    pub fn has_canvas_components(&self) -> bool {
        !self.components.is_empty()
    }
}

fn values(document: &Document, node: Node) -> (Option<&str>, Value) {
    match node {
        Node::Group(index) => {
            let group = &document.groups[index];
            (
                group.name.as_deref(),
                json!({"visible":group.visible,"opacity":group.opacity}),
            )
        }
        Node::Layer(index) => {
            let layer = &document.layers[index];
            let mut value = json!({"visible":layer.visible,"opacity":layer.opacity});
            if !matches!(layer.kind, Shape::Raster) {
                value["fill"] = json!(layer.fill);
                value["stroke"] = json!(layer.stroke);
                value["fill_token"] = json!(layer.fill_token);
                value["stroke_token"] = json!(layer.stroke_token);
            }
            if let Some(text) = &layer.typography {
                value["text"] = json!(text.component_text());
            }
            (layer.name.as_deref(), value)
        }
    }
}
