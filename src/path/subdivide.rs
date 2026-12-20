use std::fmt::Write;

use serde::{Deserialize, Serialize};

use super::{PathData, Segment};
use crate::{Document, Shape, groups::Hierarchy};

pub const MAX_SUBDIVISION_SOURCE_COMMANDS: usize = 2_048;
pub const MAX_SUBDIVISION_OUTPUT_COMMANDS: usize = 4_096;
const MAX_PATH_BYTES: usize = 512 * 1024;
const MAX_COORDINATE: f64 = 1.0e12;

type Point = [f64; 2];

/// Shape-preserving insertion on a path or on one SVG command.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PathAnchorInsertion {
    id: String,
    segment: Option<usize>,
    #[serde(default = "midpoint")]
    parameter: f64,
}

impl PathAnchorInsertion {
    pub(crate) fn id_mut(&mut self) -> &mut String {
        &mut self.id
    }
}

fn midpoint() -> f64 {
    0.5
}

/// A subdivision proposal in the stored path's coordinate space.
#[derive(Debug, Serialize)]
pub struct PathAnchorPlan {
    id: String,
    original: String,
    path: String,
    parameter: f64,
    before_anchors: usize,
    after_anchors: usize,
    anchors: Vec<Anchor>,
    skipped_segments: Vec<usize>,
    bounds: [f64; 4],
}

#[derive(Debug, Serialize)]
struct Anchor {
    segment: usize,
    command: char,
    point: Point,
}

fn mix(a: Point, b: Point, t: f64) -> Point {
    std::array::from_fn(|i| (b[i] - a[i]).mul_add(t, a[i]))
}

fn write_command(output: &mut String, command: u8, points: &[Point]) {
    output.push(char::from(command));
    for [x, y] in points {
        write!(output, " {x} {y}").expect("writing into a string succeeds");
    }
}

fn point(segment: &Segment, i: usize) -> Point {
    [
        segment.coordinates[i * 2].value,
        segment.coordinates[i * 2 + 1].value,
    ]
}

fn split(segment: &Segment, start: Point, end: Point, t: f64) -> Option<(String, Point)> {
    let mut text = String::new();
    let anchor = match segment.command {
        b'L' | b'Z' => {
            let anchor = mix(start, end, t);
            if anchor == start || anchor == end {
                return None;
            }
            write_command(&mut text, b'L', &[anchor]);
            text.push(' ');
            if segment.command == b'Z' {
                text.push('Z');
            } else {
                write_command(&mut text, b'L', &[end]);
            }
            anchor
        }
        b'Q' => {
            let control = point(segment, 0);
            let a = mix(start, control, t);
            let b = mix(control, end, t);
            let anchor = mix(a, b, t);
            if anchor == a || anchor == b {
                return None;
            }
            write_command(&mut text, b'Q', &[a, anchor]);
            text.push(' ');
            write_command(&mut text, b'Q', &[b, end]);
            anchor
        }
        b'C' => {
            let c1 = point(segment, 0);
            let c2 = point(segment, 1);
            let a = mix(start, c1, t);
            let b = mix(c1, c2, t);
            let c = mix(c2, end, t);
            let d = mix(a, b, t);
            let e = mix(b, c, t);
            let anchor = mix(d, e, t);
            if anchor == d || anchor == e {
                return None;
            }
            write_command(&mut text, b'C', &[a, d, anchor]);
            text.push(' ');
            write_command(&mut text, b'C', &[e, c, end]);
            anchor
        }
        _ => return None,
    };
    Some((text, anchor))
}

impl Document {
    /// Previews inserting exact anchors without changing the saved path.
    pub fn preview_insert_path_anchors(
        &self,
        edit: &PathAnchorInsertion,
    ) -> Result<PathAnchorPlan, String> {
        let id = self.resolve_selection(&edit.id)?;
        let layer = &self.layers[self.unlocked_index(id)?];
        if !matches!(layer.kind, Shape::Path) || layer.typography.is_some() || !layer.visible {
            return Err("Choose a visible editable Draw path.".into());
        }
        if self.publication.is_some()
            || layer.guide
            || layer.instance.is_some()
            || layer.envelope.is_some()
            || !layer.effects.is_empty()
            || layer
                .keyframes
                .iter()
                .any(|key| key.shape.is_some() || !key.hints.is_empty())
        {
            return Err("Anchor insertion requires ordinary path geometry without guides, shape keys, envelopes, or live effects.".into());
        }
        if !layer.stroke_style.dashes.is_empty()
            && (layer.stroke != "none" || layer.stroke_token.is_some())
        {
            return Err("Use a solid stroke before inserting anchors. Dash placement can depend on segment length estimates.".into());
        }
        let hierarchy = Hierarchy::new(self)?;
        hierarchy.unlocked(self, id)?;
        let mut node = id;
        loop {
            if self.components.clipboard_member(node)
                || self.component_incompatible_compound_node(node)
            {
                return Err("Choose a path outside components and live compounds.".into());
            }
            let Some(&index) = hierarchy.parents.get(node) else {
                break;
            };
            let parent = &self.groups[index];
            if parent.clip.as_deref() == Some(node)
                || parent.frame.is_some()
                || parent.object_blend.is_some()
                || !parent.visible
            {
                return Err(
                    "Choose visible path artwork outside masks, live blends and layout frames."
                        .into(),
                );
            }
            node = &parent.id;
        }
        plan(
            id,
            layer
                .d
                .as_ref()
                .ok_or("The selected layer has no path data.")?,
            edit,
        )
    }

    pub(crate) fn insert_path_anchors(&mut self, edit: &PathAnchorInsertion) -> Result<(), String> {
        let plan = self.preview_insert_path_anchors(edit)?;
        let index = self.unlocked_index(&plan.id)?;
        self.layers[index].d = Some(PathData::try_from(plan.path)?);
        Ok(())
    }
}

fn plan(id: &str, source: &PathData, edit: &PathAnchorInsertion) -> Result<PathAnchorPlan, String> {
    let t = edit.parameter;
    if !(0.0 < t && t < 1.0) {
        return Err("Path parameter must be strictly between 0 and 1.".into());
    }
    let source = source.as_str();
    if source.len() > MAX_PATH_BYTES {
        return Err("Anchor insertion exceeds the path text limit.".into());
    }
    let commands = super::parse_with_limit(source, MAX_SUBDIVISION_SOURCE_COMMANDS)
        .map_err(|e| e.replace("simplification limit", "anchor insertion limit"))?;
    if let Some(i) = edit.segment
        && commands
            .get(i)
            .is_none_or(|segment| segment.command == b'M')
    {
        return Err("Select a line, quadratic, cubic, or closing command on this path.".into());
    }

    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    let mut cursor = 0;
    let mut path = String::with_capacity(source.len());
    let mut subpath = [0.0, 0.0];
    let mut previous = subpath;
    let mut anchors = Vec::new();
    let mut skipped_segments = Vec::new();
    let mut before_anchors = 0;
    for (i, segment) in commands.iter().enumerate() {
        for pair in segment.coordinates.chunks_exact(2) {
            for axis in 0..2 {
                let value = pair[axis].value;
                if value.abs() > MAX_COORDINATE {
                    return Err("Anchor insertion exceeds the path coordinate limit.".into());
                }
                low[axis] = low[axis].min(value);
                high[axis] = high[axis].max(value);
            }
        }
        if segment.command != b'Z' {
            before_anchors += 1;
        }
        if segment.command == b'M' {
            subpath = point(segment, 0);
            previous = subpath;
            continue;
        }
        let end = if segment.command == b'Z' {
            subpath
        } else {
            point(segment, segment.coordinates.len() / 2 - 1)
        };
        if edit.segment.is_none_or(|selected| selected == i) {
            if let Some((replacement, point)) = split(segment, previous, end, t) {
                path.push_str(&source[cursor..segment.span.start]);
                path.push_str(&replacement);
                cursor = segment.span.end;
                anchors.push(Anchor {
                    segment: i,
                    command: char::from(segment.command),
                    point,
                });
            } else {
                skipped_segments.push(i);
            }
        }
        previous = end;
    }
    if anchors.is_empty() {
        return Err("No usable anchor at that parameter. Choose a nonzero edge and avoid stationary points.".into());
    }
    path.push_str(&source[cursor..]);
    if path.len() > MAX_PATH_BYTES
        || commands.len() + anchors.len() > MAX_SUBDIVISION_OUTPUT_COMMANDS
    {
        return Err("The subdivided path exceeds the output limit.".into());
    }
    Ok(PathAnchorPlan {
        id: id.to_owned(),
        original: source.to_owned(),
        path,
        parameter: t,
        before_anchors,
        after_anchors: before_anchors + anchors.len(),
        anchors,
        skipped_segments,
        bounds: [low[0], low[1], high[0] - low[0], high[1] - low[1]],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn input(segment: Option<usize>, parameter: f64) -> PathAnchorInsertion {
        PathAnchorInsertion {
            id: "mark".into(),
            segment,
            parameter,
        }
    }

    #[test]
    fn subdivides_lines_quadratics_cubics_and_closures_without_rewriting_other_commands() {
        let data =
            PathData::try_from("M0,0L10,0 Q14 8 18 0 C24 3 25 8 30 0L30 8Z".to_owned()).unwrap();
        let result = plan("mark", &data, &input(Some(2), 0.25)).unwrap();
        assert_eq!(
            result.path,
            "M0,0L10,0 Q 11 2 12 3 Q 15 6 18 0 C24 3 25 8 30 0L30 8Z"
        );
        assert_eq!(result.anchors[0].point, [12.0, 3.0]);
        let result = plan("mark", &data, &input(Some(5), 0.5)).unwrap();
        assert_eq!(
            result.path,
            "M0,0L10,0 Q14 8 18 0 C24 3 25 8 30 0L30 8L 15 4 Z"
        );
        let result = plan("mark", &data, &input(None, 0.5)).unwrap();
        assert_eq!((result.before_anchors, result.after_anchors), (5, 10));
        assert_eq!(
            result
                .anchors
                .iter()
                .map(|item| item.segment)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        assert!(PathData::try_from(result.path).is_ok());
    }

    #[test]
    fn invalid_segment_and_stationary_derivatives_are_atomic() {
        let data = PathData::try_from("M0 0 L0 0 C1 0 1 0 0 0 Z".to_owned()).unwrap();
        for segment in [None, Some(0), Some(1), Some(2), Some(3), Some(4)] {
            assert!(plan("mark", &data, &input(segment, 0.5)).is_err());
        }
        let data = PathData::try_from("M0 0 L10 0 L0 0 Z M4 4 L8 8".to_owned()).unwrap();
        let result = plan("mark", &data, &input(None, 0.5)).unwrap();
        assert_eq!(result.skipped_segments, [3]);
        assert_eq!(result.anchors.len(), 3);
        assert!(plan("mark", &data, &input(None, 0.0)).is_err());
        assert!(plan("mark", &data, &input(None, 1.0)).is_err());
        assert!(plan("mark", &data, &input(None, f64::NAN)).is_err());
    }

    #[test]
    fn exact_cubic_insertion_keeps_layer_identity_transform_and_rendered_pixels() {
        let mut doc = Document::new(120, 74).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"path","id":"mark","width":120,"height":74,"x":0,"y":0,
                "d":"M 12 26 C 19 2 57 59 80 24","fill":"none","stroke":"#51486c"}),
            json!({"op":"transform","id":"mark","matrix":[1,0,0,1,6,3]}),
            json!({"op":"select","id":"mark"}),
        ])
        .unwrap();
        let before = doc.render_png(None, 1, None).unwrap();
        let original = doc.inspect();
        let edit = input(Some(1), 0.5);
        let plan = doc.preview_insert_path_anchors(&edit).unwrap();
        assert_eq!(plan.anchors[0].point, [40.0, 29.125]);
        assert_eq!(
            plan.path,
            "M 12 26 C 15.5 14 26.75 22.25 40 29.125 C 53.25 36 68.5 41.5 80 24"
        );
        assert_eq!(doc.inspect(), original);
        doc.edit(&[json!({"op":"insert_path_anchors","edit":{"id":"@selection","segment":1}})])
            .unwrap();
        let next = doc.inspect();
        for key in [
            "id",
            "x",
            "y",
            "width",
            "height",
            "transform",
            "fill",
            "stroke",
        ] {
            assert_eq!(next["layers"][0][key], original["layers"][0][key], "{key}");
        }
        assert_eq!(next["selection"], "mark");
        assert_eq!(doc.render_png(None, 1, None).unwrap(), before);
    }

    #[test]
    fn lock_dashes_and_shape_animation_cannot_change_the_source() {
        let mut doc = Document::new(120, 74).unwrap();
        doc.edit(&[
            json!({"op":"create","kind":"path","id":"mark","width":120,"height":74,"x":0,"y":0,
            "d":"M 12 12 L 52 12 L 52 32 L 12 32 Z","fill":"#348b83","stroke":"#111111"}),
        ])
        .unwrap();
        let original = doc.clone();
        let edit = json!({"op":"insert_path_anchors","edit":{"id":"mark"}});
        let mut variants = vec![
            vec![json!({"op":"set","id":"mark","locked":true})],
            vec![json!({"op":"set","id":"mark","stroke_style":{"dashes":[4,2]}})],
            vec![
                json!({"op":"set_timeline","fps":12,"frames":6}),
                json!({"op":"set_key","id":"mark","frame":0,"shape":{"kind":"path","d":"M12 12 L52 12 L52 32 L12 32 Z","width":120,"height":74,"fill":"#348b83"}}),
            ],
        ];
        for changes in variants.drain(..) {
            doc = original.clone();
            doc.edit(&changes).unwrap();
            let before = doc.inspect();
            assert!(doc.edit(std::slice::from_ref(&edit)).is_err());
            assert_eq!(doc.inspect(), before);
        }
    }
}
