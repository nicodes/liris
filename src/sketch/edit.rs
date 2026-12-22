use super::*;

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SketchEdit {
    Detail {
        edit: super::detail::DetailEdit,
    },
    LayerState {
        edit: super::layer_states::LayerStateEdit,
    },
    ConstructArc {
        request: SketchArcRequest,
    },
    Init {
        #[serde(default)]
        unit: SketchUnit,
    },
    SetUnit {
        unit: SketchUnit,
    },
    AddLayer {
        id: String,
        name: String,
        #[serde(default = "default_color")]
        color: String,
    },
    SetLayer {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "present")]
        color: Option<String>,
        #[serde(default, deserialize_with = "present")]
        visible: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        locked: Option<bool>,
        #[serde(default, deserialize_with = "present")]
        index: Option<usize>,
    },
    AddDimension {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        value: f64,
    },
    SetDimension {
        id: String,
        #[serde(default, deserialize_with = "present")]
        name: Option<String>,
        #[serde(default, deserialize_with = "present")]
        value: Option<f64>,
    },
    AddEntity {
        id: String,
        layer: String,
        geometry: Geometry,
    },
    SetEntity {
        id: String,
        #[serde(default, deserialize_with = "present")]
        layer: Option<String>,
        #[serde(default, deserialize_with = "present")]
        geometry: Option<Geometry>,
    },
    SetParallel {
        follower: String,
        driver: String,
        anchor: super::parallel::Anchor,
        #[serde(default, deserialize_with = "present")]
        direction: Option<super::parallel::Direction>,
    },
    ClearParallel {
        follower: String,
    },
    Remove {
        kind: ItemKind,
        id: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ItemKind {
    Layer,
    Dimension,
    Entity,
}

fn default_color() -> String {
    DEFAULT_COLOR.into()
}

impl Document {
    pub(crate) fn edit_sketch(&mut self, edit: SketchEdit) -> Result<(), String> {
        if let SketchEdit::Init { unit } = edit {
            if self.sketch.is_some() {
                return Err("this project already has a Sculpt sketch".into());
            }
            self.sketch = Some(Arc::new(Sketch::new(unit)));
            return Ok(());
        }
        let sketch = self.sketch.as_mut().ok_or("create a Sculpt sketch first")?;
        Arc::make_mut(sketch).edit(edit)
    }

    pub(crate) fn validate_sketch_edit(&self, next: &Self) -> Result<(), String> {
        if let Some(sketch) = &next.sketch {
            sketch.validate()?;
            if let Some(before) = self
                .sketch
                .as_ref()
                .filter(|before| !Arc::ptr_eq(before, sketch))
            {
                solve::protect_locked(before, sketch)?;
                super::detail::protect_locked(before, sketch)?;
            }
        }
        Ok(())
    }
}

impl Sketch {
    fn edit(&mut self, edit: SketchEdit) -> Result<(), String> {
        use SketchEdit::*;
        match edit {
            Init { .. } => unreachable!("initialization is a document operation"),
            Detail { edit } => self.details.edit(&self.layers, self.unit, edit)?,
            LayerState { edit } => self.layer_states.edit(&mut self.layers, edit)?,
            ConstructArc { request } => self.add_constructed_arc(request)?,
            SetUnit { unit } => self.unit = unit,
            AddLayer { id, name, color } => {
                checked_id(&id)?;
                checked_name(&name)?;
                checked_color(&color)?;
                if self.layers.len() >= MAX_LAYERS {
                    return Err(format!("sketch supports at most {MAX_LAYERS} layers"));
                }
                if self.layers.iter().any(|layer| layer.id == id) {
                    return Err(format!("duplicate sketch layer {id:?}"));
                }
                self.layers.push(Layer {
                    id,
                    name,
                    color,
                    visible: true,
                    locked: false,
                });
            }
            SetLayer {
                id,
                name,
                color,
                visible,
                locked,
                index,
            } => {
                let old = self.layer_index(&id)?;
                if name.is_none()
                    && color.is_none()
                    && visible.is_none()
                    && locked.is_none()
                    && index.is_none()
                {
                    return Err(
                        "set-sketch-layer requires a name, color, visibility, lock, or order"
                            .into(),
                    );
                }
                let layer = &mut self.layers[old];
                if let Some(name) = name {
                    checked_name(&name)?;
                    layer.name = name;
                }
                if let Some(color) = color {
                    checked_color(&color)?;
                    layer.color = color;
                }
                if let Some(visible) = visible {
                    layer.visible = visible;
                }
                if let Some(locked) = locked {
                    layer.locked = locked;
                }
                if let Some(index) = index {
                    if index >= self.layers.len() {
                        return Err("sketch layer index is out of range".into());
                    }
                    let layer = self.layers.remove(old);
                    self.layers.insert(index, layer);
                }
            }
            AddDimension { id, name, value } => {
                checked_id(&id)?;
                let name = name.unwrap_or_else(|| id.clone());
                checked_name(&name)?;
                let value_mm = positive(value * self.unit.mm())?;
                if self.dimensions.len() >= MAX_DIMENSIONS {
                    return Err(format!(
                        "sketch supports at most {MAX_DIMENSIONS} driving dimensions"
                    ));
                }
                if self.dimensions.iter().any(|dimension| dimension.id == id) {
                    return Err(format!("duplicate sketch dimension {id:?}"));
                }
                self.dimensions.push(Dimension { id, name, value_mm });
            }
            SetDimension { id, name, value } => {
                if name.is_none() && value.is_none() {
                    return Err("set-dimension requires a name or value".into());
                }
                let index = self.dimension_index(&id)?;
                let dimension = &mut self.dimensions[index];
                if let Some(name) = name {
                    checked_name(&name)?;
                    dimension.name = name;
                }
                if let Some(value) = value {
                    dimension.value_mm = positive(value * self.unit.mm())?;
                }
            }
            AddEntity {
                id,
                layer,
                mut geometry,
            } => {
                checked_id(&id)?;
                self.require_unlocked(&layer)?;
                geometry.convert_to_mm(self.unit)?;
                if self.entities.len() >= MAX_ENTITIES {
                    return Err(format!("sketch supports at most {MAX_ENTITIES} entities"));
                }
                if self.entities.iter().any(|entity| entity.id == id) {
                    return Err(format!("duplicate sketch entity {id:?}"));
                }
                self.entities.push(Entity {
                    id,
                    layer,
                    geometry,
                });
            }
            SetEntity {
                id,
                layer,
                geometry,
            } => {
                if geometry.is_none() && layer.is_none() {
                    return Err("set-sketch-entity requires geometry or a layer".into());
                }
                let index = self.entity_index(&id)?;
                self.require_unlocked(&self.entities[index].layer)?;
                if let Some(layer) = layer {
                    self.require_unlocked(&layer)?;
                    self.entities[index].layer = layer;
                }
                if let Some(mut geometry) = geometry {
                    geometry.convert_to_mm(self.unit)?;
                    self.entities[index].geometry = geometry;
                }
            }
            SetParallel {
                follower,
                driver,
                anchor,
                direction,
            } => {
                self.set_parallel(follower, driver, anchor, direction)?;
            }
            ClearParallel { follower } => self.clear_parallel(&follower)?,
            Remove { kind, id } => self.remove(kind, &id)?,
        }
        self.solved.take();
        self.detail_scene.take();
        Ok(())
    }

    fn remove(&mut self, kind: ItemKind, id: &str) -> Result<(), String> {
        match kind {
            ItemKind::Layer => {
                self.require_unlocked(id)?;
                if self.layers.len() == 1 {
                    return Err("keep at least one sketch layer".into());
                }
                if self.entities.iter().any(|entity| entity.layer == id) {
                    return Err(format!("sketch layer {id:?} still contains entities"));
                }
                let index = self.layer_index(id)?;
                self.layers.remove(index);
                self.layer_states.removed(id);
            }
            ItemKind::Dimension => {
                let index = self.dimension_index(id)?;
                self.dimensions.remove(index);
            }
            ItemKind::Entity => {
                let index = self.entity_index(id)?;
                self.require_unlocked(&self.entities[index].layer)?;
                self.parallel_constraints
                    .retain(|constraint| constraint.follower != id);
                self.entities.remove(index);
            }
        }
        Ok(())
    }

    fn layer_index(&self, id: &str) -> Result<usize, String> {
        self.layers
            .iter()
            .position(|layer| layer.id == id)
            .ok_or_else(|| format!("unknown sketch layer {id:?}"))
    }

    fn dimension_index(&self, id: &str) -> Result<usize, String> {
        self.dimensions
            .iter()
            .position(|dimension| dimension.id == id)
            .ok_or_else(|| format!("unknown sketch dimension {id:?}"))
    }

    pub(super) fn entity_index(&self, id: &str) -> Result<usize, String> {
        self.entities
            .iter()
            .position(|entity| entity.id == id)
            .ok_or_else(|| format!("unknown sketch entity {id:?}"))
    }

    pub(super) fn require_unlocked(&self, id: &str) -> Result<(), String> {
        if self.layer(id)?.locked {
            return Err(format!("sketch layer {id:?} is locked"));
        }
        Ok(())
    }
}
