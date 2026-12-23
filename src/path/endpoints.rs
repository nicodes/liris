use std::fmt::Write;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Document, Layer, Shape, bounds::path_extent, groups::Matrix};

use super::PathData;

pub const MAX_ENDPOINT_COMMANDS: usize = 2048;
const MAX_COORDINATE: f64 = 1.0e9;
type Point = [f64; 2];

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Average,
    Join,
    AverageJoin,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Axis {
    X,
    Y,
    #[default]
    Both,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum End {
    First,
    Last,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Seam {
    #[default]
    Preserve,
    Corner,
    Smooth,
}

/// Request to average coordinates, bridge an open seam, or average and join.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PathEndpointEdit {
    action: Action,
    first: String,
    second: Option<String>,
    first_end: Option<End>,
    second_end: Option<End>,
    #[serde(default)]
    axis: Axis,
    #[serde(default)]
    seam: Seam,
}

#[derive(Clone, Copy, PartialEq)]
enum Controls {
    Line,
    Quadratic(Point),
    Cubic(Point, Point),
}

#[derive(Clone, Copy, PartialEq)]
struct Edge {
    start: Point,
    end: Point,
    controls: Controls,
}

impl Edge {
    fn line(start: Point, end: Point) -> Self {
        Self {
            start,
            end,
            controls: Controls::Line,
        }
    }

    fn cubic_controls(self) -> (Point, Point) {
        match self.controls {
            Controls::Line => (
                interpolate(self.start, self.end, 1. / 3.),
                interpolate(self.end, self.start, 1. / 3.),
            ),
            Controls::Quadratic(q) => (
                interpolate(self.start, q, 2. / 3.),
                interpolate(self.end, q, 2. / 3.),
            ),
            Controls::Cubic(a, b) => (a, b),
        }
    }

    fn move_endpoint(&mut self, end: End, to: Point) {
        let old = match end {
            End::First => self.start,
            End::Last => self.end,
        };
        if old == to {
            return;
        }
        let delta = [to[0] - old[0], to[1] - old[1]];
        if self.controls != Controls::Line {
            let (mut a, mut b) = self.cubic_controls();
            match end {
                End::First => a = add(a, delta),
                End::Last => b = add(b, delta),
            }
            self.controls = Controls::Cubic(a, b);
        }
        match end {
            End::First => self.start = to,
            End::Last => self.end = to,
        }
    }

    fn reverse(&mut self) {
        std::mem::swap(&mut self.start, &mut self.end);
        if let Controls::Cubic(a, b) = self.controls {
            self.controls = Controls::Cubic(b, a);
        }
    }

    fn write(&self, path: &mut String, origin: Point) -> Result<(), String> {
        match self.controls {
            Controls::Line => path.push_str(" L"),
            Controls::Quadratic(q) => {
                path.push_str(" Q");
                write_point(path, q, origin)?;
            }
            Controls::Cubic(a, b) => {
                path.push_str(" C");
                write_point(path, a, origin)?;
                write_point(path, b, origin)?;
            }
        }
        write_point(path, self.end, origin)
    }
}

#[derive(Clone, PartialEq)]
struct Contour {
    edges: Vec<Edge>,
    closed: bool,
}

impl Contour {
    fn read(layer: &Layer) -> Result<Self, String> {
        let source = layer.d.as_ref().ok_or("Choose an editable open path")?;
        let segments = source
            .bounded_segments(MAX_ENDPOINT_COMMANDS)
            .map_err(|_| {
                format!("An input path may contain at most {MAX_ENDPOINT_COMMANDS} commands")
            })?;
        let mut points = segments[0].coordinates.chunks_exact(2);
        let origin = [layer.x, layer.y];
        let point =
            |pair: &[super::Coordinate]| checked_point(add(origin, [pair[0].value, pair[1].value]));
        let mut start = point(points.next().expect("initial M coordinate"))?;
        let mut edges = Vec::with_capacity(segments.len() - 1);
        for segment in &segments[1..] {
            let coordinates = segment
                .coordinates
                .chunks_exact(2)
                .map(point)
                .collect::<Result<Vec<_>, _>>()?;
            let controls = match segment.command {
                b'L'=>Controls::Line,
                b'Q'=>Controls::Quadratic(coordinates[0]),
                b'C'=>Controls::Cubic(coordinates[0],coordinates[1]),
                _=>return Err("Choose a single open contour. Closed paths and paths with multiple subpaths are unsupported.".into()),
            };
            let end = *coordinates.last().expect("drawing command endpoint");
            edges.push(Edge {
                start,
                end,
                controls,
            });
            start = end;
        }
        if edges.is_empty()
            || !edges
                .iter()
                .any(|e| e.start != e.end || e.controls != Controls::Line)
        {
            return Err("The path needs measurable open geometry".into());
        }
        Ok(Self {
            edges,
            closed: false,
        })
    }

    fn endpoint(&self, end: End) -> Point {
        match end {
            End::First => self.edges[0].start,
            End::Last => self.edges.last().expect("open contour").end,
        }
    }

    fn move_endpoint(&mut self, end: End, to: Point) {
        match end {
            End::First => self.edges[0].move_endpoint(end, to),
            End::Last => self
                .edges
                .last_mut()
                .expect("open contour")
                .move_endpoint(end, to),
        }
    }

    fn reverse(&mut self) {
        self.edges.reverse();
        self.edges.iter_mut().for_each(Edge::reverse);
    }

    fn path(&self, origin: Point) -> Result<String, String> {
        if 1 + self.edges.len() + usize::from(self.closed) > MAX_ENDPOINT_COMMANDS {
            return Err(format!(
                "The resulting path would exceed {MAX_ENDPOINT_COMMANDS} commands"
            ));
        }
        let mut path = String::from("M");
        write_point(&mut path, self.endpoint(End::First), origin)?;
        for edge in &self.edges {
            edge.write(&mut path, origin)?;
        }
        if self.closed {
            path.push_str(" Z")
        }
        Ok(path)
    }

    fn placed(&self, mut layer: Layer) -> Result<Layer, String> {
        let path = self.path([0., 0.])?;
        layer.d = Some(PathData::try_from(path)?);
        let extent = path_extent(&layer, Matrix::IDENTITY)?;
        let [x, y] = extent.min;
        let width = extent.max[0] - x;
        let height = extent.max[1] - y;
        if width == 0.0 && height == 0.0 {
            return Err("Moving the endpoints would collapse the whole path".into());
        }
        layer.x = x;
        layer.y = y;
        layer.width = width.max(1.);
        layer.height = height.max(1.);
        layer.view_width = Some(layer.width);
        layer.view_height = Some(layer.height);
        layer.d = Some(PathData::try_from(self.path([x, y])?)?);
        layer.validate()?;
        Ok(layer)
    }
}

fn checked_point(point: Point) -> Result<Point, String> {
    if point.into_iter().all(|coord| coord.abs() <= MAX_COORDINATE) {
        Ok(point)
    } else {
        Err("Path coordinates exceed the bounded endpoint editing range".into())
    }
}

fn write_point(path: &mut String, point: Point, origin: Point) -> Result<(), String> {
    let [x, y] = checked_point(point)?;
    write!(path, " {} {}", x - origin[0], y - origin[1]).expect("writing to String");
    Ok(())
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}
fn interpolate(a: Point, b: Point, t: f64) -> Point {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}
fn distance(a: Point, b: Point) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

fn ends(first: &Contour, second: &Contour, a: Option<End>, b: Option<End>) -> (End, End) {
    let pairs = [
        (End::Last, End::First),
        (End::First, End::Last),
        (End::Last, End::Last),
        (End::First, End::First),
    ];
    pairs
        .into_iter()
        .filter(|(x, y)| a.is_none_or(|v| v == *x) && b.is_none_or(|v| v == *y))
        .min_by(|(x, y), (z, w)| {
            distance(first.endpoint(*x), second.endpoint(*y))
                .total_cmp(&distance(first.endpoint(*z), second.endpoint(*w)))
        })
        .expect("a matching endpoint pair")
}

fn seam(incoming: &mut Edge, outgoing: &mut Edge, style: Seam) -> Result<(), String> {
    if style == Seam::Preserve {
        return Ok(());
    }
    let at = incoming.end;
    let (mut left, mut right) = (at, at);
    if style == Seam::Smooth {
        let start = incoming.start;
        let finish = outgoing.end;
        let chord = distance(start, finish);
        if chord == 0. || start == at || finish == at {
            return Err("A smooth seam needs distinct adjacent anchors".into());
        }
        let direction = [
            (finish[0] - start[0]) / chord,
            (finish[1] - start[1]) / chord,
        ];
        let before = distance(start, at) / 3.;
        let after = distance(at, finish) / 3.;
        left = add(at, [-before * direction[0], -before * direction[1]]);
        right = add(at, [after * direction[0], after * direction[1]]);
    }
    for (edge, end, handle) in [(incoming, End::Last, left), (outgoing, End::First, right)] {
        if style == Seam::Corner && edge.controls == Controls::Line {
            continue;
        }
        let (a, b) = edge.cubic_controls();
        edge.controls = match end {
            End::First => Controls::Cubic(handle, b),
            End::Last => Controls::Cubic(a, handle),
        };
    }
    Ok(())
}

struct Plan {
    first: (usize, Layer),
    second: Option<(usize, Layer)>,
    remove: Option<String>,
    report: Value,
}

impl Document {
    fn endpoint_layer(&self, id: &str) -> Result<usize, String> {
        self.require_root_layer(id, "edit endpoints")?;
        let index = self.unlocked_index(id)?;
        let layer = &self.layers[index];
        if !matches!(layer.kind, Shape::Path)
            || !layer.visible
            || layer.guide
            || layer.typography.is_some()
            || layer.adjustment.is_some()
            || layer.instance.is_some()
            || layer.envelope.is_some()
            || layer.keep_area
            || !layer.effects.is_empty()
            || layer.span.is_some()
            || !layer.keyframes.is_empty()
            || self.publication.is_some()
            || self.timeline.is_some()
            || self.draw_scenes.is_some()
            || self.expressions.contains_key(id)
            || self.components.clipboard_member(id)
            || self.component_incompatible_compound_node(id)
            || self.has_draw_attachment(id)
            || self.has_linked_audio(id)
            || self
                .interactions
                .iter()
                .any(|interaction| interaction.id == id)
        {
            return Err("Choose visible, static, ordinary Draw paths without live artwork, links or animation".into());
        }
        if layer
            .transform
            .is_some_and(|transform| transform != Matrix::IDENTITY)
            || layer.view_width != Some(layer.width)
            || layer.view_height != Some(layer.height)
        {
            return Err(
                "Endpoint editing requires unit-scale paths without an affine transform".into(),
            );
        }
        if layer.gradient.is_some()
            || layer.pattern.is_some()
            || !layer.stroke_style.dashes.is_empty()
        {
            return Err("Endpoint editing requires plain paints and an undashed stroke".into());
        }
        Ok(index)
    }

    fn plan_path_endpoints(&self, edit: &PathEndpointEdit) -> Result<Plan, String> {
        if edit.action != Action::Average && edit.axis != Axis::Both {
            return Err("Choose X or Y only for averaging without joining".into());
        }
        if edit.action != Action::AverageJoin && edit.seam != Seam::Preserve {
            return Err("Choose a seam style only when averaging and joining".into());
        }
        let id = self.resolve_selection(&edit.first)?;
        let first_index = self.endpoint_layer(id)?;
        let original = &self.layers[first_index];
        let mut first = Contour::read(original)?;
        let original_first = first.clone();
        let mut second = edit.second.as_deref().map(|id| {
            let id = self.resolve_selection(id)?;
            let index = self.endpoint_layer(id)?;
            if index==first_index {
                return Err("Omit the second layer when editing both ends of one path".into());
            }
            let layer = &self.layers[index];
            if edit.action!=Action::Average {
                if first_index.abs_diff(index)!=1 {
                    return Err("Join only adjacent paths in the layer stack".into());
                }
                let same_color = original.stroke==layer.stroke || crate::color_tokens::same_color(&original.stroke,&layer.stroke);
                if !same_color || original.stroke=="none"
                    || original.stroke_width!=layer.stroke_width || original.stroke_style!=layer.stroke_style
                    || original.fill!="none" || layer.fill!="none" || original.fill_token.is_some() || layer.fill_token.is_some()
                    || original.stroke_token!=layer.stroke_token
                    || !original.blend.is_normal() || !layer.blend.is_normal()
                    || original.opacity!=1. || layer.opacity!=1.
                {
                    return Err("Join two unfilled paths with matching solid strokes, full opacity and normal blend".into());
                }
            }
            Contour::read(layer).map(|contour|(index,layer,contour))
        }).transpose()?;
        let original_second = second.as_ref().map(|(_, _, path)| path.clone());
        let (a, b) = if let Some((_, _, right)) = second.as_ref() {
            ends(&first, right, edit.first_end, edit.second_end)
        } else {
            let oppose = |end| {
                if end == End::First {
                    End::Last
                } else {
                    End::First
                }
            };
            let a = edit
                .first_end
                .or_else(|| edit.second_end.map(oppose))
                .unwrap_or(End::First);
            let b = edit.second_end.unwrap_or_else(|| oppose(a));
            if a == b {
                return Err("Choose opposite endpoints on one path".into());
            }
            (a, b)
        };
        let p = first.endpoint(a);
        let q = second
            .as_ref()
            .map_or(&first, |(_, _, path)| path)
            .endpoint(b);
        let midpoint = interpolate(p, q, 0.5);
        let moved = |prior: Point| {
            [
                if edit.axis == Axis::Y {
                    prior[0]
                } else {
                    midpoint[0]
                },
                if edit.axis == Axis::X {
                    prior[1]
                } else {
                    midpoint[1]
                },
            ]
        };
        let (p_after, q_after) = if edit.action == Action::Join {
            (p, q)
        } else {
            (moved(p), moved(q))
        };
        first.move_endpoint(a, p_after);
        if let Some((_, _, other)) = second.as_mut() {
            other.move_endpoint(b, q_after);
        } else {
            first.move_endpoint(b, q_after);
        }
        let mut removed = None;
        let mut output_second = None;
        let second_id = second
            .as_ref()
            .map(|(_, layer, _)| layer.id.as_str())
            .unwrap_or(id)
            .to_owned();
        if edit.action == Action::Average {
            if let Some((index, layer, other)) = second {
                output_second = Some((
                    index,
                    if q_after == q {
                        layer.clone()
                    } else {
                        other.placed(layer.clone())?
                    },
                ));
            }
        } else if let Some((_, layer, mut other)) = second {
            if a == End::First {
                first.reverse()
            }
            if b == End::Last {
                other.reverse()
            }
            let left = first.endpoint(End::Last);
            let right = other.endpoint(End::First);
            if left != right {
                first.edges.push(Edge::line(left, right));
            }
            seam(
                first.edges.last_mut().expect("first path"),
                &mut other.edges[0],
                edit.seam,
            )?;
            first.edges.append(&mut other.edges);
            removed = Some(layer.id.clone());
        } else {
            if edit.seam != Seam::Preserve {
                if first.edges.len() < 2 {
                    return Err(
                        "Styling a closing seam needs separate incoming and outgoing segments"
                            .into(),
                    );
                }
                let (head, tail) = first.edges.split_at_mut(1);
                seam(
                    tail.last_mut().expect("closing edge"),
                    &mut head[0],
                    edit.seam,
                )?;
            }
            first.closed = true;
        }
        let changed = edit.action != Action::Average || p_after != p || q_after != q;
        let resulting_first = if edit.action != Action::Average
            || p_after != p
            || (output_second.is_none() && q_after != q)
        {
            first.placed(original.clone())?
        } else {
            original.clone()
        };
        let render = |layer: &Layer| {
            json!({
                "id":layer.id,"path":layer.d.as_ref().map(PathData::as_str),
                "bounds":[layer.x,layer.y,layer.width,layer.height],
            })
        };
        let mut after = vec![render(&resulting_first)];
        let mut before = vec![original_first.path([0., 0.])?];
        if let Some((_, layer)) = &output_second {
            after.push(render(layer))
        }
        if let Some(path) = original_second {
            before.push(path.path([0., 0.])?)
        }
        let report = json!({
            "action":edit.action,"axis":edit.axis,"seam":edit.seam,"changed":changed,
            "first":{"id":id,"end":a,"before":p,"after":p_after},
            "second":{"id":second_id,"end":b,"before":q,"after":q_after},
            "connector":edit.action==Action::Join && p!=q,
            "closed":first.closed,"removed":removed,"before_paths":before,"paths":after,
        });
        Ok(Plan {
            first: (first_index, resulting_first),
            second: output_second,
            remove: removed,
            report,
        })
    }

    pub fn preview_path_endpoints(&self, edit: &PathEndpointEdit) -> Result<Value, String> {
        self.plan_path_endpoints(edit).map(|plan| plan.report)
    }

    pub(crate) fn edit_path_endpoints(&mut self, edit: &PathEndpointEdit) -> Result<(), String> {
        let plan = self.plan_path_endpoints(edit)?;
        if plan.report["changed"] != true {
            return Err("Those endpoint coordinates are already aligned".into());
        }
        let (index, first) = plan.first;
        let selection = first.id.clone();
        self.layers[index] = first;
        if let Some((index, second)) = plan.second {
            self.layers[index] = second;
        }
        if let Some(id) = plan.remove {
            self.delete_object(&id)?;
        }
        self.selection = Some(selection);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artwork() -> Document {
        let mut doc = Document::new(96, 76).unwrap();
        doc.edit(&[
            json!({"op":"create","id":"left","kind":"path","x":4,"y":10,"width":12,"height":10,"fill":"none","stroke":"#344962","d":"M 0 0 C 4 4 8 2 12 10"}),
            json!({"op":"create","id":"right","kind":"path","x":20,"y":28,"width":8,"height":8,"fill":"none","stroke":"#344962","d":"M 8 8 C 5 4 4 3 0 0"}),
        ]).unwrap();
        doc
    }

    fn change(action: &str, axis: &str, seam: &str) -> Value {
        json!({"op":"edit_path_endpoints","edit":{"action":action,"first":"left","second":"right",
            "first_end":"last","second_end":"last","axis":axis,"seam":seam}})
    }

    fn controls(edge: Edge) -> (Point, Point) {
        edge.cubic_controls()
    }

    #[test]
    fn path_endpoints_average_changes_only_requested_coordinate_and_attached_handle() {
        for (axis, p, q, left, right) in [
            ("x", [18., 20.], [18., 28.], [14., 12.], [22., 31.]),
            ("y", [16., 24.], [20., 24.], [12., 16.], [24., 27.]),
            ("both", [18., 24.], [18., 24.], [14., 16.], [22., 27.]),
        ] {
            let mut doc = artwork();
            let before = doc.svg().unwrap();
            let edit = change("average", axis, "preserve");
            let report = doc.preview_edit(edit.clone()).unwrap();
            assert_eq!(report["first"]["after"], json!(p));
            assert_eq!(report["second"]["after"], json!(q));
            assert_eq!(doc.svg().unwrap(), before);
            doc.edit(&[edit]).unwrap();
            let a = Contour::read(&doc.layers[0]).unwrap().edges[0];
            let b = Contour::read(&doc.layers[1]).unwrap().edges[0];
            assert_eq!(controls(a), ([8., 14.], left));
            assert_eq!(controls(b), ([25., 32.], right));
            assert_eq!((a.end, b.end), (p, q));
        }
    }

    #[test]
    fn path_endpoints_reverse_curves_bridge_and_style_midpoint() {
        let mut bridge = artwork();
        bridge.edit(&[change("join", "both", "preserve")]).unwrap();
        assert_eq!(bridge.layers.len(), 1);
        assert_eq!(bridge.selection.as_deref(), Some("left"));
        let joined = Contour::read(&bridge.layers[0]).unwrap();
        assert_eq!(joined.edges.len(), 3);
        assert_eq!(controls(joined.edges[0]), ([8., 14.], [12., 12.]));
        assert_eq!(joined.edges[1].start, [16., 20.]);
        assert_eq!(joined.edges[1].end, [20., 28.]);
        assert!(joined.edges[1].controls == Controls::Line);
        assert_eq!(controls(joined.edges[2]), ([24., 31.], [25., 32.]));
        for style in ["preserve", "corner", "smooth"] {
            let mut doc = artwork();
            let edit = change("average_join", "both", style);
            let report = doc.preview_edit(edit.clone()).unwrap();
            assert_eq!(report["removed"], "right");
            assert_eq!(report["paths"].as_array().unwrap().len(), 1);
            doc.edit(&[edit]).unwrap();
            let result = Contour::read(&doc.layers[0]).unwrap();
            let a = result.edges[0];
            let b = result.edges[1];
            assert_eq!((a.end, b.start), ([18., 24.], [18., 24.]));
            assert_eq!((controls(a).0, controls(b).1), ([8., 14.], [25., 32.]));
            if style == "preserve" {
                assert_eq!((controls(a).1, controls(b).0), ([14., 16.], [22., 27.]));
            }
            if style == "corner" {
                assert_eq!((controls(a).1, controls(b).0), ([18., 24.], [18., 24.]));
            }
            if style == "smooth" {
                assert!(distance(controls(a).1, [13.524, 19.151]) < 0.001);
                assert!(distance(controls(b).0, [21.532, 27.826]) < 0.001);
            }
        }
    }

    #[test]
    fn path_endpoints_close_and_reject_unsupported_geometry_atomically() {
        let mut doc = artwork();
        let close = json!({"op":"edit_path_endpoints","edit":{"action":"join","first":"left"}});
        let preview = doc.preview_edit(close.clone()).unwrap();
        assert_eq!(preview["closed"], true);
        doc.edit(std::slice::from_ref(&close)).unwrap();
        assert!(doc.layers[0].d.as_ref().unwrap().as_str().ends_with(" Z"));
        assert!(doc.edit(&[close]).is_err());

        let mut unsupported = artwork();
        unsupported
            .edit(&[json!({"op":"set","id":"right","stroke":"#abc"})])
            .unwrap();
        let before = unsupported.svg().unwrap();
        assert!(
            unsupported
                .edit(&[change("join", "both", "preserve")])
                .is_err()
        );
        assert_eq!(unsupported.svg().unwrap(), before);
        unsupported
            .edit(&[json!({"op":"set","id":"right","width":12})])
            .unwrap();
        assert!(
            unsupported
                .preview_edit(change("average", "both", "preserve"))
                .is_err()
        );
    }
}
