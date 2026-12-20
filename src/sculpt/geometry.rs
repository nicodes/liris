//! Typed, reproducible sources for editable Sculpt base meshes.
mod mesh;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::scene::{SceneBounds, SceneEdit, SceneOperation, SceneTransform};
use super::{Document, Mesh, Sculpt};

const MAX_PARAMETERS: usize = 24;
const MAX_NODES: usize = 16;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum GeometryValue {
    /// Meters in the object-local frame.
    Length(f64),
    Ratio(f64),
    Count(u16),
    Seed(u32),
}

impl GeometryValue {
    fn valid(self) -> bool {
        match self {
            Self::Length(value) => (0.0001..=100_000.0).contains(&value),
            Self::Ratio(value) => (0.0..=1.0).contains(&value),
            Self::Count(_) | Self::Seed(_) => true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryParameter {
    pub id: String,
    pub label: String,
    pub value: GeometryValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GeometryInput {
    Parameter { id: String },
    Value { value: GeometryValue },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GeometryEffect {
    VaseProfile {
        height: GeometryInput,
        radius: GeometryInput,
        wall: GeometryInput,
    },
    RadialFlutes {
        profile: String,
        count: GeometryInput,
        depth: GeometryInput,
        seed: GeometryInput,
    },
    Revolve {
        profile: String,
        sides: GeometryInput,
        rings: GeometryInput,
    },
}

impl GeometryEffect {
    fn source(&self) -> Option<&str> {
        match self {
            Self::VaseProfile { .. } => None,
            Self::RadialFlutes { profile, .. } | Self::Revolve { profile, .. } => Some(profile),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryNode {
    pub id: String,
    pub effect: GeometryEffect,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GeometryGraph {
    pub version: u8,
    pub parameters: Vec<GeometryParameter>,
    pub nodes: Vec<GeometryNode>,
    pub output: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GeometryRecipe {
    graph: Arc<GeometryGraph>,
    generated_asset: String,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum GeometryEdit {
    Create {
        id: String,
        name: String,
        graph: GeometryGraph,
        #[serde(default)]
        local: SceneTransform,
    },
    Parameters {
        object: String,
        expected_asset: String,
        values: BTreeMap<String, GeometryValue>,
    },
    ReplaceGraph {
        object: String,
        expected_asset: String,
        graph: GeometryGraph,
    },
    Detach {
        object: String,
        expected_asset: String,
    },
}

impl GeometryEdit {
    pub fn object(&self) -> &str {
        match self {
            Self::Create { id, .. } => id,
            Self::Parameters { object, .. }
            | Self::ReplaceGraph { object, .. }
            | Self::Detach { object, .. } => object,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct GeometryObject<'a> {
    pub object: &'a str,
    pub asset: &'a str,
    pub generated_asset: Option<&'a str>,
    pub current: bool,
    pub graph: Option<&'a GeometryGraph>,
    pub vertices: usize,
    pub triangles: usize,
    pub materials: &'a [String],
    pub bounds: SceneBounds,
}

fn valid_id(id: &str) -> bool {
    id.len() <= 64 && crate::valid_layer_id(id)
}

impl GeometryGraph {
    /// A hollow object with independent height, radius, wall and fluting controls.
    pub fn fluted_vase() -> Self {
        let parameter = |id: &str, label: &str, value| GeometryParameter {
            id: id.into(),
            label: label.into(),
            value,
        };
        let named = |id: &str| GeometryInput::Parameter { id: id.into() };
        let count = |value| GeometryInput::Value {
            value: GeometryValue::Count(value),
        };
        Self {
            version: 1,
            parameters: vec![
                parameter("height", "Height (m)", GeometryValue::Length(0.24)),
                parameter("radius", "Radius (m)", GeometryValue::Length(0.09)),
                parameter("wall", "Wall (m)", GeometryValue::Length(0.004)),
                parameter("flute-count", "Flute count", GeometryValue::Count(12)),
                parameter("flute-depth", "Flute depth", GeometryValue::Ratio(0.12)),
                parameter("seed", "Seed", GeometryValue::Seed(0)),
            ],
            nodes: vec![
                GeometryNode {
                    id: "profile".into(),
                    effect: GeometryEffect::VaseProfile {
                        height: named("height"),
                        radius: named("radius"),
                        wall: named("wall"),
                    },
                },
                GeometryNode {
                    id: "flutes".into(),
                    effect: GeometryEffect::RadialFlutes {
                        profile: "profile".into(),
                        count: named("flute-count"),
                        depth: named("flute-depth"),
                        seed: named("seed"),
                    },
                },
                GeometryNode {
                    id: "vase".into(),
                    effect: GeometryEffect::Revolve {
                        profile: "flutes".into(),
                        sides: count(128),
                        rings: count(28),
                    },
                },
            ],
            output: "vase".into(),
        }
    }

    fn compile(&self) -> Result<mesh::Vase, String> {
        if self.version != 1
            || self.parameters.len() > MAX_PARAMETERS
            || self.nodes.is_empty()
            || self.nodes.len() > MAX_NODES
        {
            return Err("Geometry graph version or size is unsupported".into());
        }
        let mut parameters = BTreeMap::new();
        for parameter in &self.parameters {
            if !valid_id(&parameter.id)
                || parameter.label.trim().is_empty()
                || parameter.label.len() > 96
                || parameter.label.chars().any(char::is_control)
                || !parameter.value.valid()
                || parameters
                    .insert(parameter.id.as_str(), parameter.value)
                    .is_some()
            {
                return Err(format!(
                    "Invalid or duplicate geometry parameter {:?}",
                    parameter.id
                ));
            }
        }
        let mut nodes = BTreeMap::new();
        for node in &self.nodes {
            if !valid_id(&node.id) || nodes.insert(node.id.as_str(), &node.effect).is_some() {
                return Err(format!("Invalid or duplicate geometry node {:?}", node.id));
            }
        }
        let mut visited = BTreeSet::new();
        let mut link = Some(self.output.as_str());
        while let Some(id) = link {
            if !visited.insert(id) {
                return Err(format!("Geometry graph has a cycle at node {id:?}"));
            }
            let effect = nodes
                .get(id)
                .ok_or_else(|| format!("Unknown geometry node {id:?}"))?;
            link = effect.source();
        }
        if nodes.len() != visited.len() {
            return Err("Every geometry node must contribute to the selected output".into());
        }
        let resolve = |input: &GeometryInput| -> Result<GeometryValue, String> {
            let value = match input {
                GeometryInput::Parameter { id } => parameters
                    .get(id.as_str())
                    .copied()
                    .ok_or_else(|| format!("Unknown geometry parameter {id:?}"))?,
                GeometryInput::Value { value } => *value,
            };
            if !value.valid() {
                return Err("Geometry input is outside its supported type range".into());
            }
            Ok(value)
        };
        let GeometryEffect::Revolve {
            profile,
            sides,
            rings,
        } = nodes[self.output.as_str()]
        else {
            return Err("A geometry graph must output a revolve mesh node".into());
        };
        let (profile, flutes) = match nodes[profile.as_str()] {
            GeometryEffect::RadialFlutes {
                profile,
                count,
                depth,
                seed,
            } => {
                let (
                    GeometryValue::Count(count),
                    GeometryValue::Ratio(depth),
                    GeometryValue::Seed(seed),
                ) = (resolve(count)?, resolve(depth)?, resolve(seed)?)
                else {
                    return Err("Radial flutes require count, ratio and seed inputs".into());
                };
                (profile, Some(mesh::Flutes { count, depth, seed }))
            }
            _ => (profile, None),
        };
        let GeometryEffect::VaseProfile {
            height,
            radius,
            wall,
        } = nodes[profile.as_str()]
        else {
            return Err("Revolve and flutes require a vase profile input".into());
        };
        let (
            GeometryValue::Length(height),
            GeometryValue::Length(radius),
            GeometryValue::Length(wall),
        ) = (resolve(height)?, resolve(radius)?, resolve(wall)?)
        else {
            return Err("Vase profile height, radius and wall require length inputs".into());
        };
        let (GeometryValue::Count(sides), GeometryValue::Count(rings)) =
            (resolve(sides)?, resolve(rings)?)
        else {
            return Err("Revolve resolution requires whole count inputs".into());
        };
        let vase = mesh::Vase {
            height,
            radius,
            wall,
            flutes,
            sides,
            rings,
        };
        vase.validate()?;
        Ok(vase)
    }

    fn with_values(&self, values: BTreeMap<String, GeometryValue>) -> Result<Self, String> {
        if values.is_empty() || values.len() > MAX_PARAMETERS {
            return Err("Choose one or more named geometry parameter values".into());
        }
        let mut updated = self.clone();
        for (id, value) in values {
            let parameter = updated
                .parameters
                .iter_mut()
                .find(|item| item.id == id)
                .ok_or_else(|| format!("Unknown geometry parameter {id:?}"))?;
            if std::mem::discriminant(&parameter.value) != std::mem::discriminant(&value) {
                return Err(format!(
                    "Geometry parameter {id:?} requires its saved value type"
                ));
            }
            parameter.value = value;
        }
        Ok(updated)
    }

    pub(super) fn mesh(&self) -> Result<Mesh, String> {
        self.compile()?.build()
    }
}

impl GeometryRecipe {
    pub(super) fn new(graph: GeometryGraph, generated_asset: String) -> Self {
        Self {
            graph: Arc::new(graph),
            generated_asset,
        }
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        self.graph.compile()?;
        if self.generated_asset.len() != 64
            || !self
                .generated_asset
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("Invalid generated Sculpt mesh identity".into());
        }
        Ok(())
    }

    pub(super) fn asset(&self) -> &str {
        &self.generated_asset
    }
}

impl Sculpt {
    fn require_geometry(&self, expected_asset: &str) -> Result<&GeometryRecipe, String> {
        if self.asset != expected_asset {
            return Err("The Sculpt base mesh changed. Inspect the object again.".into());
        }
        self.geometry
            .as_ref()
            .ok_or_else(|| "This object has no geometry nodes".into())
    }
}

impl Document {
    pub fn inspect_sculpt_geometry(&self, object: &str) -> Result<GeometryObject<'_>, String> {
        let scene = self.inspect_sculpt_scene()?;
        let geometry = scene
            .objects
            .into_iter()
            .find(|item| item.id == object)
            .ok_or_else(|| format!("Unknown Sculpt object {object:?}"))?;
        let sculpt = self.sculpt_object_state(geometry.id)?;
        let recipe = sculpt.geometry.as_ref();
        Ok(GeometryObject {
            object: geometry.id,
            asset: geometry.asset,
            generated_asset: recipe.map(|saved| saved.generated_asset.as_str()),
            current: recipe.is_some_and(|saved| saved.generated_asset == geometry.asset),
            graph: recipe.map(|saved| saved.graph.as_ref()),
            bounds: geometry.bounds,
            vertices: geometry.vertices,
            triangles: geometry.triangles,
            materials: &sculpt.summary.materials,
        })
    }

    pub(crate) fn edit_sculpt_geometry(&mut self, edit: GeometryEdit) -> Result<(), String> {
        let (object, expected, graph) = match edit {
            GeometryEdit::Create {
                id,
                name,
                graph,
                local,
            } => {
                return self.edit_sculpt_scene(SceneEdit {
                    operations: vec![
                        SceneOperation::CreateGeometry {
                            id: id.clone(),
                            name,
                            graph,
                            local,
                        },
                        SceneOperation::Select { id },
                    ],
                });
            }
            GeometryEdit::Detach {
                object,
                expected_asset,
            } => {
                self.sculpt_object_state(&object)?
                    .require_geometry(&expected_asset)?;
                self.sculpt_object_state_mut(&object)?.geometry = None;
                return Ok(());
            }
            GeometryEdit::Parameters {
                object,
                expected_asset,
                values,
            } => {
                let recipe = self
                    .sculpt_object_state(&object)?
                    .require_geometry(&expected_asset)?;
                let graph = recipe.graph.with_values(values)?;
                (object, expected_asset, graph)
            }
            GeometryEdit::ReplaceGraph {
                object,
                expected_asset,
                graph,
            } => (object, expected_asset, graph),
        };
        let state = self.sculpt_object_state(&object)?;
        let recipe = state.require_geometry(&expected)?;
        if recipe.generated_asset != expected {
            return Err("The generated base was edited directly. Undo those mesh edits or detach the geometry nodes before proceeding.".into());
        }
        let mesh = graph.mesh()?;
        let digest = self.replace_sculpt_object_mesh(&object, &expected, mesh)?;
        self.sculpt_object_state_mut(&object)?.geometry = Some(GeometryRecipe::new(graph, digest));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sculpt_geometry_seed_dimensions_and_topology_are_reproducible() {
        let graph = GeometryGraph::fluted_vase();
        let first = graph.mesh().unwrap();
        let second = graph.mesh().unwrap();
        assert_eq!(first.positions, second.positions);
        assert_eq!(first.triangles, second.triangles);
        let (digest, _) = super::super::MeshAsset::new_checked(second).unwrap();
        let (again, _) = super::super::MeshAsset::new_checked(graph.mesh().unwrap()).unwrap();
        assert_eq!(digest, again);
        let variants = [
            ("height", GeometryValue::Length(0.31)),
            ("radius", GeometryValue::Length(0.12)),
            ("flute-count", GeometryValue::Count(16)),
            ("seed", GeometryValue::Seed(23)),
        ];
        for (parameter, value) in variants {
            let updated = graph
                .with_values(BTreeMap::from([(parameter.into(), value)]))
                .unwrap()
                .mesh()
                .unwrap();
            assert_ne!(first.positions, updated.positions, "{parameter}");
            assert_eq!(first.triangles, updated.triangles, "{parameter}");
            assert_eq!(first.uvs, updated.uvs, "{parameter}");
            assert_eq!(first.materials, updated.materials);
        }
        assert!(first.positions.iter().any(|point| point[1] == 0.24));
        assert!(
            first
                .positions
                .iter()
                .all(|point| (0.0..=0.24).contains(&point[1]))
        );
        let mut edges = BTreeMap::<_, (u8, i8)>::new();
        for triangle in first.triangles {
            let points = triangle.map(|id| {
                first.positions[id as usize].map(|f| if f == 0.0 { 0 } else { f.to_bits() })
            });
            for (a, b) in [
                (points[0], points[1]),
                (points[1], points[2]),
                (points[2], points[0]),
            ] {
                let (key, direction) = if a < b { ([a, b], 1) } else { ([b, a], -1) };
                let entry = edges.entry(key).or_default();
                entry.0 += 1;
                entry.1 += direction;
            }
        }
        assert!(
            edges.values().all(|entry| *entry == (2, 0)),
            "the hollow vase is a closed oriented surface"
        );
    }

    #[test]
    fn sculpt_geometry_rejects_cycles_bad_types_and_excessive_meshes() {
        let mut cycle = GeometryGraph::fluted_vase();
        if let GeometryEffect::RadialFlutes { profile, .. } = &mut cycle.nodes[1].effect {
            *profile = "vase".into();
        }
        assert!(cycle.mesh().unwrap_err().contains("cycle"));
        let mut missing = GeometryGraph::fluted_vase();
        missing.nodes.remove(0);
        assert!(
            missing
                .mesh()
                .unwrap_err()
                .contains("Unknown geometry node")
        );
        let mut wrong_type = GeometryGraph::fluted_vase();
        wrong_type.parameters[0].value = GeometryValue::Ratio(0.24);
        assert!(wrong_type.mesh().unwrap_err().contains("require length"));
        let mut excess = GeometryGraph::fluted_vase();
        if let GeometryEffect::Revolve { sides, rings, .. } = &mut excess.nodes[2].effect {
            *sides = GeometryInput::Value {
                value: GeometryValue::Count(512),
            };
            *rings = GeometryInput::Value {
                value: GeometryValue::Count(128),
            };
        }
        assert!(excess.mesh().unwrap_err().contains("mesh budget"));
    }
}
