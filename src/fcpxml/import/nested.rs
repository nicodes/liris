use crate::interchange::nested::{Budget, Window};

use super::*;

pub(super) struct Header {
    pub(super) length: f64,
    pub(super) rate: Option<u32>,
}

pub(super) fn sequence_header(
    sequence: Node<'_, '_>,
    format: &str,
    fps: f64,
) -> Result<Header, String> {
    tag(
        sequence,
        "sequence",
        &[
            "format",
            "duration",
            "tcStart",
            "tcFormat",
            "audioLayout",
            "audioRate",
        ],
    )?;
    if required(sequence, "format")? != format
        || optional_time(sequence, "tcStart", 0.0)? != 0.0
        || sequence
            .attribute("tcFormat")
            .is_some_and(|value| value != "NDF")
        || sequence
            .attribute("audioLayout")
            .is_some_and(|value| value != "stereo")
    {
        return Err(
            "FCPXML requires shared picture format, zero timecode and stereo sequence".into(),
        );
    }
    let length = positive_time(sequence, "duration")?;
    if whole(length * fps).is_none_or(|frames| !(1..=MAX_TIMELINE_FRAMES).contains(&frames)) {
        return Err("FCPXML sequence duration must be a supported whole-frame interval".into());
    }
    let rate = sequence
        .attribute("audioRate")
        .map(audio_rate)
        .transpose()?;
    Ok(Header { length, rate })
}

type Flattened<'a> = (Vec<Cut<'a>>, BTreeMap<&'a str, Streams>, usize, Option<u32>);

pub(super) fn read<'a, 'input>(
    sequence: Node<'a, 'input>,
    resources: &Resources<'a, 'input>,
    format: &str,
    rate: Option<u32>,
) -> Result<Flattened<'a>, String> {
    let mut walker = Walker {
        resources,
        format,
        rate,
        budget: Budget::default(),
        active: BTreeSet::new(),
        seen_assets: BTreeSet::new(),
        references: BTreeMap::new(),
    };
    let result = walker.story(sequence, 0)?;
    if walker.seen_assets.len() != resources.assets.len() {
        return Err("unused FCPXML asset definition".into());
    }
    Ok((result, walker.references, walker.budget.nests, walker.rate))
}

struct Walker<'a, 'input, 'r> {
    resources: &'r Resources<'a, 'input>,
    format: &'r str,
    rate: Option<u32>,
    budget: Budget,
    active: BTreeSet<&'a str>,
    seen_assets: BTreeSet<&'a str>,
    references: BTreeMap<&'a str, Streams>,
}

impl<'a, 'input> Walker<'a, 'input, '_> {
    fn story(&mut self, sequence: Node<'a, 'input>, depth: usize) -> Result<Vec<Cut<'a>>, String> {
        self.budget.visit(depth)?;
        let fps = self.resources.fps;
        let header = sequence_header(sequence, self.format, fps)?;
        if let Some(rate) = header.rate {
            if self.rate.is_some_and(|parent| parent != rate) {
                return Err("FCPXML nested sample rate differs from the parent".into());
            }
            self.rate = Some(rate);
        }
        let spine = only_child(sequence)?;
        tag(spine, "spine", &[])?;
        let mut cuts = Vec::new();
        let mut cursor = 0.0;
        for node in elements(spine) {
            self.budget.visit(depth)?;
            let length = positive_time(node, "duration")?;
            let at = optional_time(node, "offset", cursor)?;
            let source = optional_time(node, "start", 0.0)?;
            let end = at + length;
            if !near(at, cursor)
                || whole(at * fps).is_none()
                || whole(end * fps).is_none()
                || (end > header.length && !near(end, header.length))
            {
                return Err(
                    "FCPXML primary spine must be contiguous and use whole-frame positions".into(),
                );
            }
            if node.has_tag_name("gap") {
                tag(node, "gap", &["name", "offset", "start", "duration"])?;
            } else {
                cuts.extend(self.clip(node, at, 0, depth)?);
            }
            for child in elements(node) {
                self.budget.visit(depth)?;
                if !(child.has_tag_name("asset-clip")
                    || child.has_tag_name("ref-clip")
                    || node.has_tag_name("gap"))
                {
                    adjustment(child)?;
                    continue;
                }
                let offset = time(required(child, "offset")?)?;
                let relative = offset - source;
                if relative < 0.0 && !near(relative, 0.0)
                    || relative >= length
                    || near(relative, length)
                {
                    return Err("FCPXML connected clip starts outside its parent".into());
                }
                let lane: i32 = required(child, "lane")?
                    .parse()
                    .map_err(|_| "invalid FCPXML connected lane")?;
                if lane == 0 || lane.unsigned_abs() > MAX_INTERCHANGE_CLIPS as u32 {
                    return Err("invalid FCPXML connected lane".into());
                }
                let destination = at + relative.max(0.0);
                let out = destination + positive_time(child, "duration")?;
                if out > header.length && !near(out, header.length) {
                    return Err("FCPXML connected clip exceeds the declared timeline".into());
                }
                for adjustment_node in elements(child) {
                    adjustment(adjustment_node)?;
                }
                cuts.extend(self.clip(child, destination, lane, depth)?);
            }
            if cuts.len() > MAX_INTERCHANGE_CLIPS {
                return Err("too many expanded FCPXML clips".into());
            }
            cursor = end;
        }
        Ok(cuts)
    }

    fn clip(
        &mut self,
        node: Node<'a, 'input>,
        at: f64,
        lane: i32,
        depth: usize,
    ) -> Result<Vec<Cut<'a>>, String> {
        if !node.has_tag_name("ref-clip") {
            let (id, cut) = read_cut(node, &self.resources.assets, at, lane)?;
            self.seen_assets.insert(id);
            let stream = self.references.entry(cut.asset.path).or_default();
            if cut.enable == Enable::Audio {
                stream.audio = true;
            } else {
                stream.picture = true;
                stream.optional_audio |= cut.enable == Enable::All;
            }
            return Ok(vec![cut]);
        }
        tag(
            node,
            "ref-clip",
            &[
                "name",
                "ref",
                "offset",
                "start",
                "duration",
                "lane",
                "srcEnable",
                "enabled",
            ],
        )?;
        if node.attribute("enabled").is_some_and(|value| value != "1")
            || lane == 0 && node.attribute("lane").is_some_and(|value| value != "0")
        {
            return Err("disabled or invalid primary FCPXML nested clip".into());
        }
        let mode = match node.attribute("srcEnable") {
            None | Some("all") if lane >= 0 => Enable::All,
            None | Some("all" | "audio") if lane <= 0 => Enable::Audio,
            Some("video") if lane >= 0 => Enable::Video,
            _ => return Err("unsupported FCPXML nested stream selection".into()),
        };
        let id = required(node, "ref")?;
        let sequence = *self
            .resources
            .media
            .get(id)
            .ok_or("FCPXML nested clip references undeclared media")?;
        if !self.active.insert(id) {
            return Err("cyclic FCPXML nested media reference".into());
        }
        let header = sequence_header(sequence, self.format, self.resources.fps)?;
        let trim = Window {
            at,
            start: optional_time(node, "start", 0.0)?,
            length: positive_time(node, "duration")?,
        };
        trim.check(header.length, "FCPXML")?;
        self.budget.nests += 1;
        let child = self.story(sequence, depth + 1)?;
        self.active.remove(id);
        let mut result = Vec::new();
        for mut cut in child {
            let Some((at, offset, length)) = trim.intersect(cut.at, cut.length) else {
                continue;
            };
            cut.enable = match (mode, cut.enable) {
                (Enable::Audio, Enable::Video) | (Enable::Video, Enable::Audio) => continue,
                (Enable::Audio, Enable::All) if cut.asset.has_audio == Some(false) => continue,
                (Enable::Audio, Enable::All) => Enable::Audio,
                (Enable::Video, Enable::All) => Enable::Video,
                (_, enable) => enable,
            };
            cut.at = at;
            cut.start += offset;
            cut.length = length;
            cut.lane.insert(0, lane);
            result.push(cut);
        }
        Ok(result)
    }
}
