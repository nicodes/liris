mod overlay;
mod player;
use overlay::{Overlay, OverlayOptions};
pub use overlay::{OverlayDismiss, PROTOTYPE_MAX_OVERLAYS};

pub use player::{PROTOTYPE_HTML_MAX_BOARDS, PROTOTYPE_HTML_MAX_BYTES, PROTOTYPE_HTML_MAX_PIXELS};

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    Artboard, Document,
    bounds::{Extent, layer_extent, parent_transform},
    groups::{Hierarchy, Node},
    present, valid_layer_id,
};

pub const PROTOTYPE_MAX_EVENTS: usize = 128;
pub const PROTOTYPE_MAX_CLICKS: usize = PROTOTYPE_MAX_EVENTS;
pub const PROTOTYPE_MAX_INTERACTIONS: usize = 4096;
pub const PROTOTYPE_MAX_BOOLEANS: usize = 64;
pub const PROTOTYPE_MAX_DELAY_MS: u32 = 600_000;

#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    #[default]
    Click,
    Hover,
    Press,
    Delay,
}

impl Trigger {
    fn is_click(&self) -> bool {
        *self == Self::Click
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PrototypeEvent {
    #[serde(deserialize_with = "deserialize_input_trigger")]
    pub trigger: Trigger,
    pub id: String,
}

fn deserialize_input_trigger<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Trigger, D::Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "lowercase")]
    enum Input {
        Click,
        Hover,
        Press,
    }

    Ok(match Input::deserialize(input)? {
        Input::Click => Trigger::Click,
        Input::Hover => Trigger::Hover,
        Input::Press => Trigger::Press,
    })
}

/// An input on the displayed board, or an explicit advance of prototype time.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum PrototypeStep {
    Dismiss {
        dismiss: OverlayDismiss,
        #[serde(default)]
        elapsed_ms: u32,
    },
    Wait {
        wait_ms: u32,
    },
    Input {
        trigger: Trigger,
        id: String,
        #[serde(default)]
        elapsed_ms: u32,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Navigate,
    Back,
    OpenOverlay,
    SwapOverlay,
    CloseOverlay,
    SetBoolean,
    Branch,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PrototypeBoolean {
    id: String,
    name: String,
    initial: bool,
}

impl PrototypeBoolean {
    fn validate(&self) -> Result<(), String> {
        if self.id.len() > 64 || !valid_layer_id(&self.id) {
            return Err(format!("Invalid prototype Boolean ID {:?}", self.id));
        }
        if self.name.trim().is_empty()
            || self.name.chars().count() > 80
            || self.name.chars().any(char::is_control)
        {
            return Err("Prototype Boolean name must contain 1 to 80 printable characters".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BooleanAction {
    pub(super) variable: String,
    pub(super) value: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Interaction {
    pub(super) board: String,
    pub(super) id: String,
    pub(super) trigger: Trigger,
    pub(super) action: Action,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) delay_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) overlay: Option<OverlayOptions>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) target: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) else_target: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub(super) state: Option<BooleanAction>,
}

impl Interaction {
    fn validate(
        &self,
        boards: &HashSet<&str>,
        layers: &HashSet<&str>,
        variables: &HashSet<&str>,
    ) -> Result<(), String> {
        if !boards.contains(self.board.as_str()) {
            return Err(format!("unknown interaction artboard {:?}", self.board));
        }
        if !layers.contains(self.id.as_str()) {
            return Err(format!("unknown interaction layer {:?}", self.id));
        }
        match (self.trigger, self.delay_ms) {
            (Trigger::Delay, Some(1..=PROTOTYPE_MAX_DELAY_MS))
            | (Trigger::Hover | Trigger::Press, Some(0..=PROTOTYPE_MAX_DELAY_MS))
            | (Trigger::Click | Trigger::Hover | Trigger::Press, None) => {}
            (Trigger::Click, Some(_)) => return Err("Click actions do not take a delay".into()),
            _ => {
                return Err(format!(
                    "Prototype delay must be between 1 and {PROTOTYPE_MAX_DELAY_MS} milliseconds"
                ));
            }
        }
        if self.overlay.is_some() && !matches!(self.action, Action::OpenOverlay) {
            return Err("Placement options apply only when opening an overlay".into());
        }
        match (self.action, &self.state) {
            (Action::SetBoolean | Action::Branch, Some(state)) => {
                if !variables.contains(state.variable.as_str()) {
                    return Err(format!("Unknown prototype Boolean {:?}", state.variable));
                }
            }
            (Action::SetBoolean | Action::Branch, None) => {
                return Err("This action requires a Boolean and value".into());
            }
            (_, Some(_)) => return Err("This action cannot specify a Boolean".into()),
            (_, None) => {}
        }
        match (self.action, self.else_target.as_deref()) {
            (Action::Branch, Some(target)) if boards.contains(target) => {}
            (Action::Branch, Some(target)) => {
                return Err(format!("Unknown else artboard {target:?}"));
            }
            (Action::Branch, None) => return Err("Branch requires an else artboard".into()),
            (_, Some(_)) => return Err("Only a branch can specify an else artboard".into()),
            (_, None) => {}
        }
        match (self.action, self.target.as_deref()) {
            (
                Action::Navigate | Action::OpenOverlay | Action::SwapOverlay | Action::Branch,
                Some(target),
            ) if boards.contains(target) => Ok(()),
            (
                Action::Navigate | Action::OpenOverlay | Action::SwapOverlay | Action::Branch,
                Some(target),
            ) => Err(format!("Unknown target artboard {target:?}")),
            (
                Action::Navigate | Action::OpenOverlay | Action::SwapOverlay | Action::Branch,
                None,
            ) => Err("This action requires a target artboard".into()),
            (Action::Back | Action::CloseOverlay | Action::SetBoolean, None) => Ok(()),
            (Action::Back | Action::CloseOverlay | Action::SetBoolean, Some(_)) => {
                Err("This action cannot specify a target artboard".into())
            }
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
    delay_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    overlay: Option<OverlayOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    else_target: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<&'a BooleanAction>,
}

type Routes<'a> = HashMap<&'a str, Vec<Hotspot<'a>>>;

struct Replay<'a, 'r> {
    routes: &'r Routes<'a>,
    boards: &'r HashMap<&'a str, &'a Artboard>,
    board: &'a str,
    history: Vec<&'a str>,
    variables: std::collections::BTreeMap<&'a str, bool>,
    overlays: Vec<Overlay<'a>>,
    pending: Vec<(u32, &'r Hotspot<'a>)>,
    elapsed: u32,
    events: usize,
}

impl<'a, 'r> Replay<'a, 'r> {
    fn foreground(&self) -> &'a str {
        self.overlays
            .last()
            .map_or(self.board, |overlay| overlay.board)
    }

    fn hits(&self) -> &'r [Hotspot<'a>] {
        self.routes
            .get(self.foreground())
            .map_or(&[][..], Vec::as_slice)
    }

    fn arm_board(&mut self) {
        self.pending = self
            .hits()
            .iter()
            .filter(|hit| hit.trigger == Trigger::Delay)
            .map(|hit| (self.elapsed + hit.delay_ms.unwrap_or(0), hit))
            .collect();
    }

    fn fire(&mut self, hit: &Hotspot<'a>) {
        self.events += 1;
        let previous = (self.board, self.foreground(), self.overlays.len());
        match hit.action {
            Action::SetBoolean => {
                if let Some(state) = hit.state {
                    self.variables.insert(state.variable.as_str(), state.value);
                }
            }
            Action::Navigate | Action::Branch => {
                let target = match hit.state {
                    Some(state)
                        if self.variables.get(state.variable.as_str()) != Some(&state.value) =>
                    {
                        hit.else_target
                    }
                    _ => hit.target,
                };
                if let Some(target) = target {
                    self.history.push(self.board);
                    self.board = target;
                    self.overlays.clear();
                }
            }
            Action::Back => {
                if self.overlays.pop().is_none()
                    && let Some(prior) = self.history.pop()
                {
                    self.board = prior;
                }
            }
            Action::OpenOverlay => {
                if self.overlays.len() < PROTOTYPE_MAX_OVERLAYS
                    && let Some(target) = hit.target
                {
                    let overlay = Overlay::open(
                        self.boards[self.board],
                        self.boards[target],
                        hit.overlay.unwrap_or_default(),
                        hit,
                        self.overlays.last(),
                    );
                    self.overlays.push(overlay);
                }
            }
            Action::SwapOverlay => {
                if let (Some(current), Some(target)) = (self.overlays.last_mut(), hit.target) {
                    *current = current.swap(self.boards[self.board], self.boards[target]);
                }
            }
            Action::CloseOverlay => {
                self.overlays.pop();
            }
        }
        if (self.board, self.foreground(), self.overlays.len()) != previous {
            self.arm_board();
        }
        if self.events >= PROTOTYPE_MAX_EVENTS {
            self.pending.clear();
        }
    }

    fn dismiss(&mut self, dismissal: OverlayDismiss) -> Result<(), String> {
        let overlay = self.overlays.last().ok_or("No overlay is open")?;
        if matches!(dismissal, OverlayDismiss::Outside) && !overlay.dismiss_outside {
            return Err("This overlay does not dismiss from outside".into());
        }
        self.overlays.pop();
        self.events += 1;
        self.arm_board();
        if self.events >= PROTOTYPE_MAX_EVENTS {
            self.pending.clear();
        }
        Ok(())
    }

    fn advance(&mut self, wait_ms: u32) -> Result<(), String> {
        if wait_ms > PROTOTYPE_MAX_DELAY_MS {
            return Err(format!(
                "Prototype wait must be at most {PROTOTYPE_MAX_DELAY_MS} milliseconds"
            ));
        }
        let until = self.elapsed + wait_ms;
        while let Some((index, &(due, hit))) = self
            .pending
            .iter()
            .enumerate()
            .min_by_key(|(_, (due, _))| *due)
        {
            if due > until {
                break;
            }
            self.pending.remove(index);
            self.elapsed = due;
            self.fire(hit);
        }
        self.elapsed = until;
        Ok(())
    }

    fn input(&mut self, trigger: Trigger, id: &str, index: usize) -> Result<(), String> {
        let kind = match trigger {
            Trigger::Click => "click",
            Trigger::Hover => "hover",
            Trigger::Press => "press",
            Trigger::Delay => return Err("Advance prototype time to fire delayed triggers".into()),
        };
        let hit = self
            .hits()
            .iter()
            .find(|hit| hit.trigger == trigger && hit.id == id)
            .ok_or_else(|| {
                format!(
                    "{kind} {index}: inactive or unknown hotspot {id:?} on artboard {:?}",
                    self.board
                )
            })?;
        if matches!(hit.action, Action::OpenOverlay)
            && self.overlays.len() >= PROTOTYPE_MAX_OVERLAYS
        {
            return Err(format!(
                "Prototype supports at most {PROTOTYPE_MAX_OVERLAYS} open overlays"
            ));
        }
        if matches!(hit.action, Action::SwapOverlay | Action::CloseOverlay)
            && self.overlays.is_empty()
        {
            return Err("This action requires an open overlay".into());
        }
        if let Some(delay) = hit.delay_ms.filter(|delay| *delay > 0) {
            self.pending.push((self.elapsed + delay, hit));
        } else {
            self.fire(hit);
        }
        Ok(())
    }
}

impl Document {
    pub(super) fn set_prototype_boolean(
        &mut self,
        variable: PrototypeBoolean,
    ) -> Result<(), String> {
        variable.validate()?;
        if let Some(existing) = self
            .prototype_booleans
            .iter_mut()
            .find(|entry| entry.id == variable.id)
        {
            *existing = variable;
        } else {
            if self.prototype_booleans.len() >= PROTOTYPE_MAX_BOOLEANS {
                return Err(format!(
                    "Prototype supports at most {PROTOTYPE_MAX_BOOLEANS} Booleans"
                ));
            }
            self.prototype_booleans.push(variable);
        }
        Ok(())
    }

    pub(super) fn clear_prototype_boolean(&mut self, variable: &str) -> Result<(), String> {
        if !self
            .prototype_booleans
            .iter()
            .any(|entry| entry.id == variable)
        {
            return Err(format!("Unknown prototype Boolean {variable:?}"));
        }
        if self.interactions.iter().any(|interaction| {
            interaction
                .state
                .as_ref()
                .is_some_and(|state| state.variable == variable)
        }) {
            return Err(format!(
                "Prototype Boolean {variable:?} is used by an interaction"
            ));
        }
        self.prototype_booleans.retain(|entry| entry.id != variable);
        Ok(())
    }

    pub(super) fn validate_interactions(&self, layers: &HashSet<&str>) -> Result<(), String> {
        if self.prototype_booleans.len() > PROTOTYPE_MAX_BOOLEANS {
            return Err(format!(
                "Prototype supports at most {PROTOTYPE_MAX_BOOLEANS} Booleans"
            ));
        }
        let mut variables = HashSet::new();
        for variable in &self.prototype_booleans {
            variable.validate()?;
            if !variables.insert(variable.id.as_str()) {
                return Err(format!("Duplicate prototype Boolean {:?}", variable.id));
            }
        }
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
            interaction.validate(&boards, layers, &variables)?;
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
            &self
                .prototype_booleans
                .iter()
                .map(|entry| entry.id.as_str())
                .collect(),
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
            interaction.board != id
                && interaction.target.as_deref() != Some(id)
                && interaction.else_target.as_deref() != Some(id)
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
        let steps = clicks
            .iter()
            .map(|id| PrototypeStep::Input {
                trigger: Trigger::Click,
                id: id.clone(),
                elapsed_ms: 0,
            })
            .collect::<Vec<_>>();
        self.replay_prototype(start, &steps, false)
    }

    /// Replays explicit hotspot events without advancing prototype time.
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
        let steps = events
            .iter()
            .map(|event| PrototypeStep::Input {
                trigger: event.trigger,
                id: event.id.clone(),
                elapsed_ms: 0,
            })
            .collect::<Vec<_>>();
        self.replay_prototype(start, &steps, false)
    }

    /// Replays input and explicit elapsed time without writing project state.
    pub fn preview_prototype_steps(
        &self,
        start: Option<&str>,
        steps: &[PrototypeStep],
    ) -> Result<Value, String> {
        self.replay_prototype(start, steps, true)
    }

    fn replay_prototype(
        &self,
        start: Option<&str>,
        steps: &[PrototypeStep],
        timed: bool,
    ) -> Result<Value, String> {
        if steps.len() > PROTOTYPE_MAX_EVENTS {
            return Err(format!(
                "prototype preview allows at most {PROTOTYPE_MAX_EVENTS} steps"
            ));
        }
        let artboards = self.artboards();
        let initial = start.map_or(Ok(&artboards[0]), |start| find_board(&artboards, start))?;
        let boards: HashMap<_, _> = artboards
            .iter()
            .map(|board| (board.id.as_str(), board))
            .collect();
        let routes = self.prototype_routes(&boards)?;
        let mut replay = Replay {
            routes: &routes,
            boards: &boards,
            board: &initial.id,
            history: Vec::new(),
            variables: self
                .prototype_booleans
                .iter()
                .map(|entry| (entry.id.as_str(), entry.initial))
                .collect(),
            overlays: Vec::new(),
            pending: Vec::new(),
            elapsed: 0,
            events: 0,
        };
        replay.arm_board();
        for (index, step) in steps.iter().enumerate() {
            match step {
                PrototypeStep::Wait { wait_ms } => replay.advance(*wait_ms)?,
                PrototypeStep::Dismiss {
                    dismiss,
                    elapsed_ms,
                } => {
                    replay.advance(*elapsed_ms)?;
                    if replay.events == PROTOTYPE_MAX_EVENTS {
                        break;
                    }
                    replay.dismiss(*dismiss)?;
                }
                PrototypeStep::Input {
                    trigger,
                    id,
                    elapsed_ms,
                } => {
                    replay.advance(*elapsed_ms)?;
                    if replay.events == PROTOTYPE_MAX_EVENTS {
                        break;
                    }
                    replay.input(*trigger, id, index + 1)?;
                }
            }
        }
        let mut result =
            json!({"board":replay.board,"history":replay.history,"hotspots":replay.hits()});
        if !replay.variables.is_empty() {
            result["variables"] = json!(replay.variables);
        }
        if timed
            || self.interactions.iter().any(|entry| {
                matches!(
                    entry.action,
                    Action::OpenOverlay | Action::SwapOverlay | Action::CloseOverlay
                )
            })
        {
            result["foreground"] = json!(replay.foreground());
            result["overlays"] = json!(replay.overlays);
        }
        if timed {
            result["elapsed_ms"] = json!(replay.elapsed);
            result["event_count"] = json!(replay.events);
            result["next_delay_ms"] = json!(
                replay
                    .pending
                    .iter()
                    .map(|(due, _)| due.saturating_sub(replay.elapsed))
                    .min()
            );
        }
        Ok(result)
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
                        delay_ms: interaction.delay_ms,
                        overlay: interaction.overlay,
                        target: interaction.target.as_deref(),
                        else_target: interaction.else_target.as_deref(),
                        state: interaction.state.as_ref(),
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
