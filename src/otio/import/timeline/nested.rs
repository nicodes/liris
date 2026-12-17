use std::collections::BTreeMap;

use serde_json::Value;

use crate::interchange::nested::{Budget, Window};

use super::*;

const UNSUPPORTED: &str =
    "unsupported OTIO timeline item (transitions and unsupported nested items)";

pub(super) fn visit_leaves<'a>(
    tracks: &'a [Value],
    visitor: &mut impl FnMut(&'a Value, Kind) -> Result<(), String>,
) -> Result<(), String> {
    fn visit<'a>(
        tracks: &'a [Value],
        parent: Option<Kind>,
        depth: usize,
        budget: &mut Budget,
        visitor: &mut impl FnMut(&'a Value, Kind) -> Result<(), String>,
    ) -> Result<(), String> {
        for track in tracks {
            budget.visit(depth)?;
            let kind = track_kind(track)?;
            if parent.is_some_and(|parent| parent != kind) {
                continue;
            }
            for clip in children(track)? {
                budget.visit(depth)?;
                match clip["OTIO_SCHEMA"].as_str() {
                    Some("Gap.1") => (),
                    Some("Clip.2") => visitor(clip, kind)?,
                    Some("Stack.1") => visit(
                        children(clip)?,
                        projection(clip, kind),
                        depth + 1,
                        budget,
                        visitor,
                    )?,
                    _ => return Err(UNSUPPORTED.into()),
                }
            }
        }
        Ok(())
    }
    visit(tracks, None, 0, &mut Budget::default(), visitor)
}

// Some writers duplicate the full child stack for each parent stream.
fn projection(stack: &Value, kind: Kind) -> Option<Kind> {
    stack["metadata"]["filmcraft"]["clip"]
        .is_object()
        .then_some(kind)
}

pub(super) fn expand(
    tracks: &[Value],
    fps: f64,
    dimensions: (u32, u32),
    rate: u32,
) -> Result<(Vec<Item>, f64, usize), String> {
    let mut expansion = Expansion {
        fps,
        dimensions,
        rate,
        clips: Vec::new(),
        budget: Budget::default(),
        scopes: BTreeMap::new(),
        links: BTreeMap::new(),
        next_scope: 0,
    };
    let mut length: f64 = 0.0;
    for track in tracks {
        length = length.max(expansion.track(track, TrackView::default())?);
    }
    let audio = expansion
        .clips
        .iter()
        .filter(|clip| clip.kind == Kind::Audio)
        .count();
    if audio > crate::AUDIO_MAX_CLIPS {
        return Err("expanded OTIO exceeds the native audio clip limit".into());
    }
    Ok((expansion.clips, length, expansion.budget.nests))
}

#[derive(Clone, Copy, Default)]
struct TrackView {
    trim: Option<Window>,
    depth: usize,
    scope: u32,
    locked: bool,
}

type InstanceKey = (u32, u32, u64, u64, u64);

struct Expansion {
    fps: f64,
    dimensions: (u32, u32),
    rate: u32,
    clips: Vec<Item>,
    budget: Budget,
    scopes: BTreeMap<InstanceKey, u32>,
    links: BTreeMap<(u32, u32), u32>,
    next_scope: u32,
}

impl Expansion {
    fn track(&mut self, track: &Value, view: TrackView) -> Result<f64, String> {
        self.budget.visit(view.depth)?;
        neutral(track)?;
        let vendor = &track["metadata"]["filmcraft"];
        check_vendor_mix(vendor, "track")?;
        if !empty(&vendor["effects"]) || !track["source_range"].is_null() {
            return Err("OTIO track effects and trims are unsupported".into());
        }
        let kind = track_kind(track)?;
        let locked = view.locked || vendor["locked"].as_bool().unwrap_or(false);
        let mut cursor = 0.0;
        let mut residual = 0.0;
        for node in children(track)? {
            self.budget.visit(view.depth)?;
            neutral(node)?;
            let range = item_range(node, self.fps, view.depth, &mut self.budget)?;
            let section = if let Some(trim) = view.trim {
                trim.intersect(cursor, range.length)
            } else {
                Some((cursor, 0.0, range.length))
            };
            match node["OTIO_SCHEMA"].as_str() {
                Some("Gap.1") if range.start == 0.0 => (),
                Some("Clip.2") => {
                    if let Some((at, offset, length)) = section {
                        if self.clips.len() == MAX_OTIO_CLIPS {
                            return Err("too many expanded OTIO clips".into());
                        }
                        let adjusted = SourceRange {
                            start: range.start + offset,
                            length,
                            frame_clock: range.frame_clock
                                && whole(offset * self.fps).is_some()
                                && whole(length * self.fps).is_some(),
                        };
                        let mut clip =
                            read_clip(node, kind, at, adjusted, self.fps, locked, self.dimensions)?;
                        if view.depth != 0 {
                            clip.private = Value::Null;
                        }
                        clip.link = clip.link.map(|link| {
                            let next = self.links.len() as u32 + 1;
                            *self.links.entry((view.scope, link)).or_insert(next)
                        });
                        self.clips.push(clip);
                    }
                }
                Some("Stack.1") => {
                    self.stack(node, kind, range, section, TrackView { locked, ..view })?
                }
                _ => return Err(UNSUPPORTED.into()),
            }
            let corrected = range.length - residual;
            let next = cursor + corrected;
            residual = (next - cursor) - corrected;
            cursor = next;
            if cursor * self.fps > f64::from(MAX_TIMELINE_FRAMES) + 1e-8 {
                return Err("OTIO track exceeds timeline length limit".into());
            }
        }
        if kind == Kind::Video && whole(cursor * self.fps).is_none() {
            return Err("OTIO picture tracks must use whole-frame cuts and gaps".into());
        }
        Ok(cursor)
    }

    fn stack(
        &mut self,
        node: &Value,
        kind: Kind,
        range: SourceRange,
        section: Option<(f64, f64, f64)>,
        view: TrackView,
    ) -> Result<(), String> {
        let vendor = &node["metadata"]["filmcraft"];
        check_vendor_mix(vendor, "nested timeline")?;
        if !node["metadata"]["liris"].is_null() {
            return Err("OTIO nested container uses unsupported native metadata".into());
        }
        let settings = &vendor["settings"];
        for (name, expected) in [("width", self.dimensions.0), ("height", self.dimensions.1)] {
            if !settings[name].is_null() && integer(&settings[name], name)? != expected {
                return Err("OTIO nested picture format differs from the parent".into());
            }
        }
        if !settings["sample_rate"].is_null()
            && integer(&settings["sample_rate"], "sample rate")? != self.rate
        {
            return Err("OTIO nested sample rate differs from the parent".into());
        }
        let declared = &settings["frame_rate"];
        if !declared.is_null() {
            let num = integer(&declared["num"], "frame rate numerator")?;
            let den = integer(&declared["den"], "frame rate denominator")?;
            if den == 0 || !matching_fps(self.fps, f64::from(num) / f64::from(den)) {
                return Err("OTIO nested frame rate differs from the parent".into());
            }
        }
        if !settings["par"].is_null() && settings["par"] != serde_json::json!([1, 1]) {
            return Err("OTIO nested timeline requires square pixels".into());
        }
        let nest_clip = &vendor["clip"];
        check_vendor_mix(nest_clip, "nested clip")?;
        filmcraft::check_clip(nest_clip, self.dimensions, kind == Kind::Video)?;
        let children = children(node)?;
        let duration = stack_duration(children, self.fps, view.depth + 1, &mut self.budget)?;
        let Some((at, offset, length)) = section else {
            return Ok(());
        };
        Window {
            at: 0.0,
            start: range.start,
            length: range.length,
        }
        .check(duration, "OTIO")?;
        let trim = Window {
            at,
            start: range.start + offset,
            length,
        };
        self.budget.nests += 1;
        let scope = self.scope(view.scope, nest_clip, trim)?;
        for track in children {
            if projection(node, kind)
                .is_none_or(|stream| track_kind(track).is_ok_and(|actual| actual == stream))
            {
                self.track(
                    track,
                    TrackView {
                        trim: Some(trim),
                        scope,
                        depth: view.depth + 1,
                        ..view
                    },
                )?;
            }
        }
        Ok(())
    }

    fn scope(&mut self, parent: u32, meta: &Value, window: Window) -> Result<u32, String> {
        if !meta["link"].is_null() {
            let link = integer(&meta["link"], "nested clip link")?;
            if link != 0 {
                let units = |t: f64| (t * 1e9).round() as u64;
                let next = self.next_scope + 1;
                let scope = *self
                    .scopes
                    .entry((
                        parent,
                        link,
                        units(window.at),
                        units(window.start),
                        units(window.length),
                    ))
                    .or_insert(next);
                self.next_scope = self.next_scope.max(scope);
                return Ok(scope);
            }
        }
        self.next_scope += 1;
        Ok(self.next_scope)
    }
}

fn item_range(
    node: &Value,
    fps: f64,
    depth: usize,
    budget: &mut Budget,
) -> Result<SourceRange, String> {
    if node["OTIO_SCHEMA"] == "Stack.1" && node["source_range"].is_null() {
        let length = stack_duration(children(node)?, fps, depth + 1, budget)?;
        if length <= 0.0 {
            return Err("empty OTIO nested stack".into());
        }
        return Ok(SourceRange {
            start: 0.0,
            length,
            frame_clock: whole(length * fps).is_some(),
        });
    }
    read_range(&node["source_range"], fps)
}

fn stack_duration(
    tracks: &[Value],
    fps: f64,
    depth: usize,
    budget: &mut Budget,
) -> Result<f64, String> {
    let mut duration: f64 = 0.0;
    for track in tracks {
        budget.visit(depth)?;
        track_kind(track)?;
        let mut length = 0.0;
        for node in children(track)? {
            budget.visit(depth)?;
            length += item_range(node, fps, depth, budget)?.length;
        }
        duration = duration.max(length);
    }
    Ok(duration)
}
