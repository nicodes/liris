mod player;

pub use player::{PROTOTYPE_HTML_MAX_BOARDS, PROTOTYPE_HTML_MAX_BYTES, PROTOTYPE_HTML_MAX_PIXELS};

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Artboard, Document,
    bounds::{Extent, layer_extent, parent_transform},
    groups::{Hierarchy, Node},
    present,
};

pub const PROTOTYPE_MAX_EVENTS: usize = 128;
pub const PROTOTYPE_MAX_CLICKS: usize = PROTOTYPE_MAX_EVENTS;
pub const PROTOTYPE_MAX_INTERACTIONS: usize = 4096;

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    #[default]
    Click,
    Hover,
    Press,
}

impl Trigger {
    fn is_click(&self) -> bool {
        *self == Self::Click
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PrototypeEvent {
    pub trigger: Trigger,
    pub id: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Action {
    Navigate,
    Back,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Interaction {
    pub(super) board: String,
    pub(super) id: String,
    pub(super) trigger: Trigger,
    pub(super) action: Action,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) target: Option<String>,
}

impl Interaction {
    fn validate(&self, boards: &HashSet<&str>, layers: &HashSet<&str>) -> Result<(), String> {
        if !boards.contains(self.board.as_str()) {
            return Err(format!("unknown interaction artboard {:?}", self.board));
        }
        if !layers.contains(self.id.as_str()) {
            return Err(format!("unknown interaction layer {:?}", self.id));
        }
        match (self.action, self.target.as_deref()) {
            (Action::Navigate, Some(target)) if boards.contains(target) => Ok(()),
            (Action::Navigate, Some(target)) => {
                Err(format!("unknown navigation target artboard {target:?}"))
            }
            (Action::Navigate, None) => Err("navigate requires a target artboard".into()),
            (Action::Back, None) => Ok(()),
            (Action::Back, Some(_)) => Err("back cannot specify a target artboard".into()),
        }
    }
}

#[derive(Serialize)]
struct Hotspot<'a> {
    id: &'a str,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    #[serde(skip_serializing_if = "Trigger::is_click")]
    trigger: Trigger,
    action: Action,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<&'a str>,
}

type Routes<'a> = HashMap<&'a str, Vec<Hotspot<'a>>>;

impl Document {
    pub(super) fn validate_interactions(&self, layers: &HashSet<&str>) -> Result<(), String> {
        if self.interactions.is_empty() {
            return Ok(());
        }
        if self.interactions.len() > PROTOTYPE_MAX_INTERACTIONS {
            return Err(format!(
                "prototype supports at most {PROTOTYPE_MAX_INTERACTIONS} interactions"
            ));
        }
        let artboards = self.artboards();
        let boards = artboards.iter().map(|board| board.id.as_str()).collect();
        let mut keys = HashSet::new();
        for interaction in &self.interactions {
            interaction.validate(&boards, layers)?;
            if !keys.insert((&interaction.board, &interaction.id, interaction.trigger)) {
                return Err(format!(
                    "duplicate trigger for layer {:?} on artboard {:?}",
                    interaction.id, interaction.board
                ));
            }
        }
        Ok(())
    }

    fn check_interaction_edit(&self, board: &str, id: &str) -> Result<(), String> {
        let boards = self.artboards();
        let artboard = find_board(&boards, board)?;
        if artboard.locked {
            return Err(format!("artboard {board:?} is locked"));
        }
        self.layers[self.layer_index(id)?].require_unlocked()
    }

    pub(super) fn set_interaction(&mut self, interaction: Interaction) -> Result<(), String> {
        self.check_interaction_edit(&interaction.board, &interaction.id)?;
        let artboards = self.artboards();
        interaction.validate(
            &artboards.iter().map(|board| board.id.as_str()).collect(),
            &HashSet::from([interaction.id.as_str()]),
        )?;
        if let Some(old) = self.interactions.iter_mut().find(|old| {
            old.board == interaction.board
                && old.id == interaction.id
                && old.trigger == interaction.trigger
        }) {
            *old = interaction;
        } else {
            if self.interactions.len() == PROTOTYPE_MAX_INTERACTIONS {
                return Err(format!(
                    "prototype supports at most {PROTOTYPE_MAX_INTERACTIONS} interactions"
                ));
            }
            self.interactions.push(interaction);
        }
        Ok(())
    }

    pub(super) fn remove_board_interactions(&mut self, id: &str) {
        self.interactions.retain(|interaction| {
            interaction.board != id && interaction.target.as_deref() != Some(id)
        });
    }

    pub(super) fn clear_interaction(
        &mut self,
        board: &str,
        id: &str,
        trigger: Trigger,
    ) -> Result<(), String> {
        self.check_interaction_edit(board, id)?;
        self.interactions.retain(|interaction| {
            interaction.board != board || interaction.id != id || interaction.trigger != trigger
        });
        Ok(())
    }

    /// Evaluates click navigation starting on the supplied or first artboard.
    pub fn preview_prototype(
        &self,
        start: Option<&str>,
        clicks: &[String],
    ) -> Result<Value, String> {
        if clicks.len() > PROTOTYPE_MAX_CLICKS {
            return Err(format!(
                "prototype preview allows at most {PROTOTYPE_MAX_CLICKS} clicks"
            ));
        }
        self.replay_prototype(start, clicks.iter().map(|id| (Trigger::Click, id.as_str())))
    }

    /// Replays explicit hotspot events in order, without writing project state.
    pub fn preview_prototype_events(
        &self,
        start: Option<&str>,
        events: &[PrototypeEvent],
    ) -> Result<Value, String> {
        if events.len() > PROTOTYPE_MAX_EVENTS {
            return Err(format!(
                "prototype preview allows at most {PROTOTYPE_MAX_EVENTS} events"
            ));
        }
        self.replay_prototype(
            start,
            events
                .iter()
                .map(|event| (event.trigger, event.id.as_str())),
        )
    }

    fn replay_prototype<'a>(
        &self,
        start: Option<&str>,
        events: impl ExactSizeIterator<Item = (Trigger, &'a str)>,
    ) -> Result<Value, String> {
        let artboards = self.artboards();
        let mut board = start.map_or(Ok(&artboards[0]), |start| find_board(&artboards, start))?;
        if self.interactions.is_empty() && events.len() == 0 {
            return Ok(json!({"board":board.id,"history":[],"hotspots":[]}));
        }
        let boards: HashMap<_, _> = artboards
            .iter()
            .map(|board| (board.id.as_str(), board))
            .collect();
        let routes = self.prototype_routes(&boards)?;
        let hotspots =
            |board: &Artboard| routes.get(board.id.as_str()).map_or(&[][..], Vec::as_slice);
        let mut history: Vec<&Artboard> = Vec::new();
        for (index, (trigger, id)) in events.enumerate() {
            let hotspot = hotspots(board)
                .iter()
                .find(|hotspot| hotspot.id == id && hotspot.trigger == trigger)
                .ok_or_else(|| {
                    let kind = match trigger {
                        Trigger::Click => "click",
                        Trigger::Hover => "hover",
                        Trigger::Press => "press",
                    };
                    format!(
                        "{kind} {}: inactive or unknown hotspot {id:?} on artboard {:?}",
                        index + 1,
                        board.id
                    )
                })?;
            if let Some(target) = hotspot.target {
                history.push(board);
                board = boards[target];
            } else if let Some(previous) = history.pop() {
                board = previous;
            }
        }
        Ok(json!({
            "board":board.id,
            "history":history.iter().map(|board| &board.id).collect::<Vec<_>>(),
            "hotspots":hotspots(board),
        }))
    }

    fn prototype_routes<'a>(
        &'a self,
        boards: &HashMap<&'a str, &Artboard>,
    ) -> Result<Routes<'a>, String> {
        if self.interactions.is_empty() {
            return Ok(HashMap::new());
        }
        let hierarchy = Hierarchy::new(self)?;
        let mut routes = HashMap::<_, Vec<_>>::new();
        let mut geometry = Geometry::default();
        for interaction in &self.interactions {
            let artboard = boards[interaction.board.as_str()];
            let Node::Layer(index) = hierarchy.nodes[interaction.id.as_str()] else {
                return Err("prototype interaction target must be a layer".into());
            };
            let Some(extent) = self.hotspot_extent(&hierarchy, index, &mut geometry)? else {
                continue;
            };
            let viewport = Extent {
                min: [artboard.x, artboard.y],
                max: [artboard.x + artboard.width, artboard.y + artboard.height],
            };
            if let Some(clipped) = intersection(extent, viewport) {
                routes.entry(interaction.board.as_str()).or_default().push((
                    index,
                    Hotspot {
                        id: &interaction.id,
                        x: clipped.min[0] - artboard.x,
                        y: clipped.min[1] - artboard.y,
                        width: clipped.max[0] - clipped.min[0],
                        height: clipped.max[1] - clipped.min[1],
                        trigger: interaction.trigger,
                        action: interaction.action,
                        target: interaction.target.as_deref(),
                    },
                ));
            }
        }
        Ok(routes
            .into_iter()
            .map(|(board, mut hotspots)| {
                hotspots.sort_unstable_by_key(|(index, hotspot)| (*index, hotspot.trigger));
                (
                    board,
                    hotspots.into_iter().map(|(_, hotspot)| hotspot).collect(),
                )
            })
            .collect())
    }

    fn hotspot_extent(
        &self,
        hierarchy: &Hierarchy<'_>,
        index: usize,
        geometry: &mut Geometry,
    ) -> Result<Option<Extent>, String> {
        let layer = &self.layers[index];
        if !layer.visible || layer.empty_path_text() {
            return Ok(None);
        }
        let mut id = layer.id.as_str();
        let mut bounds = geometry.extent(self, hierarchy, index)?;
        while let Some(&parent_index) = hierarchy.parents.get(id) {
            let group = &self.groups[parent_index];
            if !group.visible || group.clip.as_deref() == Some(id) {
                return Ok(None);
            }
            if let Some(mask) = &group.clip {
                let Node::Layer(index) = hierarchy.nodes[mask.as_str()] else {
                    return Err("invalid prototype clip mask".into());
                };
                let mask = &self.layers[index];
                if mask.empty_path_text() {
                    return Ok(None);
                }
                let Some(clipped) = intersection(bounds, geometry.extent(self, hierarchy, index)?)
                else {
                    return Ok(None);
                };
                bounds = clipped;
            }
            id = &group.id;
        }
        Ok(Some(bounds))
    }
}

#[derive(Default)]
struct Geometry {
    extents: HashMap<usize, Extent>,
    path_bytes: usize,
}

impl Geometry {
    fn extent(
        &mut self,
        doc: &Document,
        hierarchy: &Hierarchy<'_>,
        index: usize,
    ) -> Result<Extent, String> {
        if let Some(&extent) = self.extents.get(&index) {
            return Ok(extent);
        }
        let layer = &doc.layers[index];
        self.path_bytes += layer.d.as_ref().map_or(0, |path| path.as_str().len());
        if self.path_bytes > crate::MAX_FILE_BYTES as usize {
            return Err("prototype preview exceeds its path geometry budget".into());
        }
        let extent = layer_extent(layer, parent_transform(doc, hierarchy, &layer.id)?)?;
        self.extents.insert(index, extent);
        Ok(extent)
    }
}

fn find_board<'a>(boards: &'a [Artboard], id: &str) -> Result<&'a Artboard, String> {
    boards
        .iter()
        .find(|board| board.id == id)
        .ok_or_else(|| format!("unknown artboard {id:?}"))
}

fn intersection(a: Extent, b: Extent) -> Option<Extent> {
    let min = std::array::from_fn(|axis| a.min[axis].max(b.min[axis]));
    let max = std::array::from_fn(|axis| a.max[axis].min(b.max[axis]));
    (max[0] > min[0] && max[1] > min[1]).then_some(Extent { min, max })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> Document {
        let mut doc = Document::new(100, 80).unwrap();
        doc.edit(&[
            json!({"op":"add_board","id":"detail","name":"Detail","x":90,"y":5,"width":25,"height":50}),
            json!({"op":"create","kind":"rectangle","id":"open","x":85,"y":0,"width":20,"height":20}),
            json!({"op":"create","kind":"rectangle","id":"home","x":95,"y":15,"width":5,"height":15}),
            json!({"op":"select","id":"open"}),
        ]).unwrap();
        doc.edit(&[
            json!({"op":"set_interaction","board":"detail","id":"home","trigger":"click","action":"back"}),
            json!({"op":"set_interaction","board":"main","id":"@selection","trigger":"click","action":"navigate","target":"detail"}),
            json!({"op":"set_interaction","board":"detail","id":"open","trigger":"click","action":"back"}),
        ]).unwrap();
        doc
    }

    #[test]
    fn clips_bounds_to_board_and_navigates_in_paint_order() {
        let doc = scene();
        let view = doc.preview_prototype(None, &[]).unwrap();
        assert_eq!(
            view,
            json!({"board":"main","history":[],"hotspots":[
                {"id":"open","x":85.0,"y":0.0,"width":15.0,"height":20.0,"action":"navigate","target":"detail"}
            ]})
        );
        let view = doc.preview_prototype(None, &["open".to_owned()]).unwrap();
        assert_eq!(
            view,
            json!({"board":"detail","history":["main"],"hotspots":[
                {"id":"open","x":0.0,"y":0.0,"width":15.0,"height":15.0,"action":"back"},
                {"id":"home","x":5.0,"y":10.0,"width":5.0,"height":15.0,"action":"back"}
            ]})
        );
        let returned = doc
            .preview_prototype(None, &["open".into(), "home".into()])
            .unwrap();
        assert_eq!(returned["board"], "main");
        let unchanged = doc
            .preview_prototype(Some("detail"), &["home".into()])
            .unwrap();
        assert_eq!(unchanged["board"], "detail");
        assert_eq!(unchanged["history"], json!([]));
        assert!(doc.preview_prototype(None, &["home".into()]).is_err());
        assert!(
            doc.preview_prototype(None, &vec![String::new(); PROTOTYPE_MAX_CLICKS + 1])
                .is_err()
        );
    }

    #[test]
    fn transformed_masks_bound_hotspots_without_becoming_hotspots() {
        let mut doc = scene();
        doc.edit(&[
            json!({"op":"group","id":"panel","members":["open","home"]}),
            json!({"op":"clip","id":"panel","mask":"open"}),
            json!({"op":"transform","id":"panel","matrix":[1,0,0,1,-2,0]}),
        ])
        .unwrap();
        assert_eq!(
            doc.preview_prototype(Some("detail"), &[]).unwrap()["hotspots"],
            json!([
                {"id":"home","x":3.0,"y":10.0,"width":5.0,"height":5.0,"action":"back"}
            ])
        );
        doc.edit(&[json!({"op":"set","id":"panel","visible":false})])
            .unwrap();
        assert_eq!(
            doc.preview_prototype(Some("detail"), &[]).unwrap()["hotspots"],
            json!([])
        );
    }

    #[test]
    fn validates_saved_routes_and_cleans_deleted_references() {
        let mut doc = scene();
        let saved = serde_json::to_value(&doc).unwrap();
        let reopened: Document = serde_json::from_value(saved.clone()).unwrap();
        assert_eq!(reopened.inspect(), doc.inspect());
        for field in ["board", "id", "target"] {
            let mut invalid = saved.clone();
            invalid["interactions"][1][field] = json!("missing");
            assert!(serde_json::from_value::<Document>(invalid).is_err());
        }
        let mut invalid = saved;
        let routes = invalid["interactions"].as_array_mut().unwrap();
        routes.push(routes[0].clone());
        assert!(serde_json::from_value::<Document>(invalid).is_err());
        doc.edit(&[json!({"op":"remove_board","id":"detail"})])
            .unwrap();
        assert!(doc.inspect().get("interactions").is_none());

        let mut doc = scene();
        doc.edit(&[json!({"op":"delete","id":"open"})]).unwrap();
        assert_eq!(doc.inspect()["interactions"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn locked_and_malformed_interactions_are_atomic() {
        let mut doc = scene();
        doc.edit(&[json!({"op":"set","id":"open","locked":true})])
            .unwrap();
        let old = doc.inspect();
        for edit in [
            json!({"op":"clear_interaction","board":"main","id":"open"}),
            json!({"op":"set_interaction","board":"detail","id":"home","trigger":"unknown","action":"back"}),
            json!({"op":"set_interaction","board":"detail","id":"home","trigger":"click","action":"back","target":"main"}),
            json!({"op":"set_interaction","board":"detail","id":"home","trigger":"click","action":"navigate"}),
            json!({"op":"set_interaction","board":"detail","id":"home","trigger":"click","action":"back","extra":false}),
        ] {
            assert!(doc.edit(&[edit]).is_err());
            assert_eq!(doc.inspect(), old);
        }
    }
}
