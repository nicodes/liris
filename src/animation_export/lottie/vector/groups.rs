mod mask;

use std::io::Write;

use serde_json::{Value, json};

use crate::{
    Document, Layer, Matrix,
    groups::{Group, Hierarchy, Node},
};

use super::{
    AnimationExport, AnimationOptions, Budget, Layers, LimitedOutput, Range, affine, check,
    fixed_transform, null, require_numbers, write_end, write_error, write_shape,
};

const MAX_COMPS: usize = 1024;
const MAX_COMP_EDGE: f64 = 32768.0;
const MAX_COMP_PIXELS: u64 = 16_000_000;
const MAX_TOTAL_COMP_PIXELS: u64 = 64_000_000;

pub(super) struct Request<'a> {
    pub(super) document: &'a Document,
    pub(super) options: AnimationOptions<'a>,
    pub(super) summary: AnimationExport,
    pub(super) root_transform: Value,
    pub(super) viewport: [f64; 4],
}

struct Comp<'a> {
    group: &'a Group,
    origin: [f64; 2],
    size: [u32; 2],
    transform: Value,
    clip: Option<&'a Layer>,
    range: Range,
}

struct Scene<'a> {
    document: &'a Document,
    hierarchy: Hierarchy<'a>,
    comps: Vec<Option<Comp<'a>>>,
    viewport: [f64; 4],
    count: usize,
    pixels: u64,
}

struct Work<'a, C> {
    budget: &'a mut Budget,
    mask_samples: usize,
    cancelled: &'a mut C,
}

pub(super) fn write(
    request: Request<'_>,
    output: &mut LimitedOutput,
    budget: &mut Budget,
    cancelled: &mut impl FnMut() -> bool,
) -> Result<(), String> {
    let Request {
        document,
        options,
        summary,
        root_transform,
        viewport,
    } = request;
    let hierarchy = Hierarchy::new(document)?;
    let roots = hierarchy.roots(document)?;
    let mut scene = Scene {
        document,
        hierarchy,
        viewport,
        comps: (0..document.groups.len()).map(|_| None).collect(),
        count: 0,
        pixels: 0,
    };
    let range = Range::full(summary);
    for &id in &roots {
        scene.plan(id, range, Matrix::IDENTITY, cancelled)?;
    }
    let mut first = true;
    let mut work = Work {
        budget,
        mask_samples: 0,
        cancelled,
    };
    for (index, comp) in scene
        .comps
        .iter()
        .enumerate()
        .filter_map(|(index, comp)| comp.as_ref().map(|comp| (index, comp)))
    {
        check(work.cancelled)?;
        if !first {
            write!(output, ",").map_err(write_error)?;
        }
        first = false;
        write!(
            output,
            "{{\"id\":\"group_{index}\",\"w\":{},\"h\":{},\"layers\":[",
            comp.size[0], comp.size[1]
        )
        .map_err(write_error)?;
        let mut layers = Layers::new(output);
        scene.write_members(
            &mut layers,
            comp.group.members.iter().map(String::as_str),
            comp.group.clip.as_deref(),
            comp.range,
            &mut work,
        )?;
        layers.write(&null(
            1,
            None,
            "Group origin",
            summary.frames,
            fixed_transform([-comp.origin[0], -comp.origin[1], 0.0], [100.0; 3], 0.0),
        ))?;
        write!(output, "]}}").map_err(write_error)?;
    }
    write!(output, "],\"layers\":[").map_err(write_error)?;
    let mut layers = Layers::new(output);
    let index = scene.write_members(&mut layers, roots.into_iter(), None, range, &mut work)?;
    write_end(
        &mut layers,
        root_transform,
        options.background,
        summary,
        index,
    )
}

impl<'a> Scene<'a> {
    fn plan(
        &mut self,
        id: &str,
        range: Range,
        parent: Matrix,
        cancelled: &mut impl FnMut() -> bool,
    ) -> Result<bool, String> {
        check(cancelled)?;
        let index = match self.hierarchy.nodes[id] {
            Node::Layer(index) => {
                let layer = &self.document.layers[index];
                let range = range.intersect(layer);
                return Ok(range.start < range.end
                    && layer.visible
                    && (layer.opacity > 0.0
                        || layer
                            .keyframes
                            .iter()
                            .any(|key| key.opacity.is_some_and(|opacity| opacity > 0.0))));
            }
            Node::Group(index) => index,
        };
        let group = &self.document.groups[index];
        if !group.visible || group.opacity == 0.0 {
            return Ok(false);
        }
        let clip = group.clip.as_ref().map(|id| {
            let Node::Layer(index) = self.hierarchy.nodes[id.as_str()] else {
                unreachable!("checked clip layer")
            };
            &self.document.layers[index]
        });
        let range = clip.map_or(range, |clip| range.intersect(clip));
        if range.start >= range.end {
            return Ok(false);
        }
        if let Some(clip) = clip {
            if group.outline().is_some() && !clip.keyframes.is_empty() {
                return Err(group_error(group, "keys on a shape that holds content"));
            }
            mask::check_paint(clip)?;
        }
        let world = parent
            .compose(group.transform)
            .map_err(|_| group_error(group, "extreme composed transform"))?;
        let mut active = false;
        for member in group
            .members
            .iter()
            .filter(|member| Some(*member) != group.clip.as_ref())
        {
            active |= self.plan(member, range, world, cancelled)?;
        }
        if !active {
            return Ok(false);
        }
        if !group.blend.is_pass_through() && !group.blend.is_normal() {
            return Err(group_error(group, "non-normal group blending"));
        }
        let (origin, size) =
            local_view(world, self.viewport).map_err(|reason| group_error(group, reason))?;
        self.count += 1;
        self.pixels += u64::from(size[0]) * u64::from(size[1]);
        if self.count > MAX_COMPS || self.pixels > MAX_TOTAL_COMP_PIXELS {
            return Err("Lottie group precompositions exceed the aggregate count or surface budget; use frames mode".into());
        }
        let adjusted = group
            .transform
            .compose(Matrix([1.0, 0.0, 0.0, 1.0, origin[0], origin[1]]))
            .map_err(|_| group_error(group, "extreme group origin"))?;
        let transform = affine(adjusted)
            .ok_or_else(|| group_error(group, "sheared or extreme group transform"))?;
        self.comps[index] = Some(Comp {
            group,
            origin,
            size,
            transform,
            clip,
            range,
        });
        Ok(true)
    }

    fn write_members(
        &self,
        layers: &mut Layers<'_>,
        members: impl DoubleEndedIterator<Item = &'a str>,
        exclude: Option<&str>,
        range: Range,
        work: &mut Work<'_, impl FnMut() -> bool>,
    ) -> Result<u32, String> {
        let mut index = 2;
        for id in members.rev().filter(|id| Some(*id) != exclude) {
            check(work.cancelled)?;
            match self.hierarchy.nodes[id] {
                Node::Layer(layer) => write_shape(
                    layers,
                    &self.document.layers[layer],
                    &mut index,
                    work.budget,
                    range,
                    work.cancelled,
                )?,
                Node::Group(group) => {
                    let Some(comp) = &self.comps[group] else {
                        continue;
                    };
                    let [w, h] = comp.size;
                    let mut transform = comp.transform.clone();
                    transform["o"] = json!({"a":0,"k":comp.group.opacity*100.0});
                    let mut layer = json!({
                        "ddd":0,"ind":index,"ty":0,"refId":format!("group_{group}"),"w":w,"h":h,
                        "nm":comp.group.name.as_deref().unwrap_or(id),"parent":1,"sr":1,"ks":transform,"ao":0,
                        "ip":comp.range.start-comp.range.origin,"op":comp.range.end-comp.range.origin,"st":0,"bm":0,
                    });
                    if let Some(clip) = comp.clip {
                        let clip = mask::ClipGeometry::new(clip)?.export(
                            clip,
                            comp.range,
                            comp.origin,
                            comp.group.opacity,
                            work,
                        )?;
                        layer["hasMask"] = Value::Bool(true);
                        layer["masksProperties"] = json!([clip.mask]);
                        layer["ks"]["o"] = clip.opacity;
                    }
                    layers.write(&layer)?;
                    index += 1;
                }
            }
        }
        Ok(index)
    }
}

fn local_view(world: Matrix, viewport: [f64; 4]) -> Result<([f64; 2], [u32; 2]), &'static str> {
    let [a, b, c, d, e, f] = world.0;
    let normalize = a.abs().max(b.abs()).max(c.abs()).max(d.abs());
    let [a, b, c, d] = [a, b, c, d].map(|v| v / normalize);
    let det = a * d - b * c;
    let [x0, y0, x1, y1] = viewport;
    let mut low = [f64::INFINITY; 2];
    let mut high = [f64::NEG_INFINITY; 2];
    for [x, y] in [[x0, y0], [x1, y0], [x0, y1], [x1, y1]] {
        let (x, y) = ((x - e) / normalize, (y - f) / normalize);
        let local = [(d * x - c * y) / det, (a * y - b * x) / det];
        require_numbers(local).map_err(|_| "unrepresentable inverse viewport")?;
        for i in 0..2 {
            low[i] = low[i].min(local[i]);
            high[i] = high[i].max(local[i]);
        }
    }
    let origin = low.map(|v| v.floor() - 1.0);
    let size = std::array::from_fn::<_, 2, _>(|i| high[i].ceil() + 1.0 - origin[i]);
    if size.iter().any(|v| !(1.0..=MAX_COMP_EDGE).contains(v))
        || size[0] * size[1] > MAX_COMP_PIXELS as f64
    {
        return Err("oversized local precomposition bounds");
    }
    Ok((origin, size.map(|v| v as u32)))
}

fn group_error(group: &Group, reason: &str) -> String {
    format!(
        "Lottie vector export cannot preserve {reason} in group {:?}; use frames mode",
        group.id
    )
}
