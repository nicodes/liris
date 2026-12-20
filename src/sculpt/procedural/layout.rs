use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, MAX_NODES, MaterialGraph};

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Left,
    Right,
    Top,
    Bottom,
    Hcenter,
    Vcenter,
    Hdistribute,
    Vdistribute,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Layout {
    mode: Mode,
    nodes: Vec<String>,
}

#[derive(Serialize)]
struct Move<'a> {
    id: &'a str,
    label: &'a str,
    before: [i32; 2],
    after: [i32; 2],
}

impl Mode {
    fn axis(self) -> usize {
        match self {
            Self::Left | Self::Right | Self::Hcenter | Self::Hdistribute => 0,
            Self::Top | Self::Bottom | Self::Vcenter | Self::Vdistribute => 1,
        }
    }

    fn distribute(self) -> bool {
        matches!(self, Self::Hdistribute | Self::Vdistribute)
    }
}

fn divide_nearest(numerator: i32, denominator: i32) -> i32 {
    numerator.signum() * ((numerator.abs() + denominator / 2) / denominator)
}

impl MaterialGraph {
    fn layout_positions(&self, layout: &Layout) -> Result<Vec<(usize, [i32; 2])>, String> {
        let minimum = if layout.mode.distribute() { 3 } else { 2 };
        if !(minimum..=MAX_NODES).contains(&layout.nodes.len()) {
            return Err(format!(
                "Select {minimum}–{MAX_NODES} material nodes for this layout."
            ));
        }
        let mut ids = HashSet::with_capacity(layout.nodes.len());
        for id in &layout.nodes {
            if !ids.insert(id.as_str()) {
                return Err(format!("Material node {id:?} appears more than once."));
            }
            if !self.nodes.iter().any(|node| node.id == *id) {
                return Err(format!("Unknown material node {id:?}."));
            }
        }
        let axis = layout.mode.axis();
        let mut selected: Vec<_> = self
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| ids.contains(node.id.as_str()))
            .collect();
        selected.sort_unstable_by(|(_, a), (_, b)| {
            a.at[axis].cmp(&b.at[axis]).then_with(|| a.id.cmp(&b.id))
        });
        let start = selected[0].1.at[axis];
        let end = selected[selected.len() - 1].1.at[axis];
        let intervals = (selected.len() - 1) as i32;
        if layout.mode.distribute() && end - start < intervals {
            return Err("Selected node anchors are too close to distribute at distinct integer positions. Move an endpoint first.".into());
        }

        let mut result: Vec<_> = selected
            .into_iter()
            .enumerate()
            .map(|(rank, (index, node))| {
                let mut at = node.at;
                at[axis] = match layout.mode {
                    Mode::Left | Mode::Top => start,
                    Mode::Right | Mode::Bottom => end,
                    Mode::Hcenter | Mode::Vcenter => divide_nearest(start + end, 2),
                    Mode::Hdistribute | Mode::Vdistribute => {
                        divide_nearest(start * intervals + (end - start) * rank as i32, intervals)
                    }
                };
                (index, at)
            })
            .collect();
        result.sort_unstable_by_key(|(index, _)| *index);
        Ok(result)
    }

    pub(super) fn edit_layout(&mut self, layout: &Layout) -> Result<(), String> {
        let moves = self.layout_positions(layout)?;
        if moves
            .iter()
            .all(|(index, after)| self.nodes[*index].at == *after)
        {
            return Err(
                "Selected material node positions are already at the requested layout.".into(),
            );
        }
        for (index, at) in moves {
            self.nodes[index].at = at;
        }
        Ok(())
    }
}

impl Document {
    pub(crate) fn preview_material_layout(&self, layout: &Layout) -> Result<Value, String> {
        let graph = self
            .material_graph
            .as_ref()
            .ok_or("This project has no material graph.")?;
        let positions = graph.layout_positions(layout)?;
        let rows: Vec<_> = positions
            .into_iter()
            .map(|(index, after)| {
                let node = &graph.nodes[index];
                Move {
                    id: &node.id,
                    label: &node.label,
                    before: node.at,
                    after,
                }
            })
            .collect();
        let changed = rows.iter().filter(|row| row.before != row.after).count();
        Ok(
            json!({"mode":layout.mode,"nodes":rows,"changed":changed,"axis":if layout.mode.axis()==0 {"x"} else {"y"}}),
        )
    }
}
