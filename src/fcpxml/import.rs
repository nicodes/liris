use std::collections::{BTreeMap, BTreeSet};

use roxmltree::{Node, ParsingOptions};
use serde_json::Value;

use crate::{
    Document,
    interchange::{
        MAX_INTERCHANGE_CLIPS,
        decode::{Edit, Item, Kind, SourceRange, Sources, Streams, matching_fps, near, whole},
        package::{Format, Package, media_path},
    },
    timeline::{MAX_TIMELINE_FRAMES, Timeline},
};

impl Document {
    /// Opens an FCPXML package as a new editable document with embedded media.
    pub fn from_fcpxml(bytes: &[u8]) -> Result<Self, String> {
        Self::fcpxml_zip(Package::open(bytes)?)
    }

    pub(crate) fn fcpxml_zip(mut package: Package<'_>) -> Result<Self, String> {
        if package.format != Format::Fcpxml {
            return Err("ZIP does not contain a root timeline.fcpxml".into());
        }
        let xml = package.read("timeline.fcpxml", 8 * 1024 * 1024)?;
        let xml =
            std::str::from_utf8(&xml).map_err(|error| format!("invalid FCPXML UTF-8: {error}"))?;
        // The ordinary bare declaration has no document type definitions.
        // Leave all other declarations for the DTD-disabled parser to reject.
        let xml = xml.replacen("<!DOCTYPE fcpxml>", "", 1);
        let doc = roxmltree::Document::parse_with_options(
            &xml,
            ParsingOptions {
                nodes_limit: 50_000,
                ..Default::default()
            },
        )
        .map_err(|error| format!("invalid FCPXML: {error}"))?;
        let layout = Layout::read(doc.root_element())?;
        let sources = Sources::load(&mut package, layout.references()?)?;
        let edit = layout.resolve(&sources)?;
        sources.assemble(&edit)
    }
}

#[derive(Clone, Copy)]
struct Asset<'a> {
    path: &'a str,
    duration: f64,
    has_audio: Option<bool>,
    rate: Option<u32>,
    channels: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Enable {
    All,
    Video,
    Audio,
}

struct Cut<'a> {
    at: f64,
    start: f64,
    length: f64,
    lane: i32,
    name: &'a str,
    asset: Asset<'a>,
    enable: Enable,
}

struct Layout<'a> {
    dimensions: (u32, u32),
    fps: f64,
    frames: u32,
    rate: Option<u32>,
    cuts: Vec<Cut<'a>>,
}

impl<'a> Layout<'a> {
    fn read(root: Node<'a, '_>) -> Result<Self, String> {
        tag(root, "fcpxml", &["version"])?;
        if root.attribute("version") != Some("1.10") {
            return Err("FCPXML import requires version 1.10".into());
        }
        let (resources, library) = root_children(root)?;
        tag(library, "library", &["location"])?;
        if library.attribute("location").is_some() {
            return Err("external library locations are unsupported in FCPXML".into());
        }
        let event = only_child(library)?;
        tag(event, "event", &["name", "uid"])?;
        let project = only_child(event)?;
        tag(project, "project", &["name", "uid"])?;
        let sequence = only_child(project)?;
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
        if optional_time(sequence, "tcStart", 0.0)? != 0.0
            || sequence
                .attribute("tcFormat")
                .is_some_and(|value| value != "NDF")
            || sequence
                .attribute("audioLayout")
                .is_some_and(|value| value != "stereo")
        {
            return Err("FCPXML requires zero timecode and a stereo sequence".into());
        }

        let (dimensions, fps, assets) = resources_for(resources, required(sequence, "format")?)?;
        let frames = whole(time(required(sequence, "duration")?)? * fps)
            .filter(|frames| (1..=MAX_TIMELINE_FRAMES).contains(frames))
            .ok_or("FCPXML sequence duration must be a supported whole-frame interval")?;
        let rate = sequence
            .attribute("audioRate")
            .map(audio_rate)
            .transpose()?;
        let spine = only_child(sequence)?;
        tag(spine, "spine", &[])?;
        let mut cuts = Vec::new();
        let mut cursor = 0.0;
        let mut used = BTreeSet::new();
        let limit = f64::from(frames) / fps;
        for node in elements(spine) {
            let length = positive_time(node, "duration")?;
            let at = optional_time(node, "offset", cursor)?;
            let source = optional_time(node, "start", 0.0)?;
            let end = at + length;
            if !near(at, cursor)
                || whole(at * fps).is_none()
                || whole(end * fps).is_none()
                || (end > limit && !near(end, limit))
            {
                return Err(
                    "FCPXML primary spine must be contiguous and use whole-frame positions".into(),
                );
            }
            if node.has_tag_name("gap") {
                tag(node, "gap", &["name", "offset", "start", "duration"])?;
            } else {
                let (id, cut) = read_cut(node, &assets, at, 0)?;
                used.insert(id);
                cuts.push(cut);
            }
            for child in elements(node) {
                if !child.has_tag_name("asset-clip") && !node.has_tag_name("gap") {
                    adjustment(child)?;
                    continue;
                }
                let offset = time(required(child, "offset")?)?;
                let relative = offset - source;
                if (relative < 0.0 && !near(relative, 0.0))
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
                let (id, cut) = read_cut(child, &assets, at + relative.max(0.0), lane)?;
                used.insert(id);
                if cut.at + cut.length > limit && !near(cut.at + cut.length, limit) {
                    return Err("FCPXML connected clip exceeds the declared timeline".into());
                }
                for adjustment_node in elements(child) {
                    adjustment(adjustment_node)?;
                }
                cuts.push(cut);
                if cuts.len() > MAX_INTERCHANGE_CLIPS {
                    return Err("too many FCPXML clips".into());
                }
            }
            if cuts.len() > MAX_INTERCHANGE_CLIPS {
                return Err("too many FCPXML clips".into());
            }
            cursor = end;
        }
        if used.len() != assets.len() {
            return Err("unused FCPXML asset definition".into());
        }
        cuts.sort_by(|a, b| a.lane.cmp(&b.lane).then_with(|| a.at.total_cmp(&b.at)));
        for pair in cuts.windows(2) {
            if pair[0].lane == pair[1].lane {
                let end = pair[0].at + pair[0].length;
                if end > pair[1].at && !near(end, pair[1].at) {
                    return Err("overlapping cuts in one FCPXML lane".into());
                }
            }
        }
        Ok(Self {
            dimensions,
            fps,
            frames,
            rate,
            cuts,
        })
    }

    fn references(&self) -> Result<BTreeMap<&str, Streams>, String> {
        let mut refs = BTreeMap::<_, Streams>::new();
        for cut in &self.cuts {
            let entry = refs.entry(cut.asset.path).or_default();
            if cut.enable == Enable::Audio {
                entry.audio = true;
            } else {
                entry.picture = true;
                entry.optional_audio |= cut.enable == Enable::All;
            }
        }
        if !refs.values().any(|streams| streams.picture) {
            return Err("FCPXML requires a picture clip".into());
        }
        Ok(refs)
    }

    fn resolve(&self, sources: &Sources<'_>) -> Result<Edit, String> {
        if sources.dimensions != self.dimensions || !matching_fps(sources.fps, self.fps) {
            return Err("FCPXML format does not match the decoded picture sources".into());
        }
        let rate = self.rate.or(sources.audio_rate).unwrap_or(48_000);
        if sources.audio_rate.is_some_and(|actual| actual != rate) {
            return Err("FCPXML sequence sample rate conflicts with its audio".into());
        }
        let mut clips = Vec::new();
        let mut audio_count = 0;
        for (index, cut) in self.cuts.iter().enumerate() {
            let source_audio = sources.audio_format(cut.asset.path)?;
            let sound = source_audio.is_some();
            if cut
                .asset
                .has_audio
                .is_some_and(|declared| declared != sound)
            {
                return Err(format!(
                    "FCPXML declared audio availability conflicts with {:?}",
                    cut.asset.path
                ));
            }
            if cut
                .asset
                .rate
                .is_some_and(|rate| source_audio.map(|format| format.0) != Some(rate))
                || cut
                    .asset
                    .channels
                    .is_some_and(|channels| source_audio.map(|format| format.1) != Some(channels))
            {
                return Err("FCPXML audio settings conflict with decoded media".into());
            }
            let source = sources.get(cut.asset.path);
            let frame_start = whole(cut.at * self.fps).is_some();
            let frame_range =
                whole(cut.start * self.fps).is_some() && whole(cut.length * self.fps).is_some();
            let paired = cut.enable == Enable::All && sound;
            let link = paired.then_some(index as u32 + 1);
            let item = |kind, name, frame_clock| Item {
                kind,
                at: cut.at,
                path: cut.asset.path.into(),
                range: SourceRange {
                    start: cut.start,
                    length: cut.length,
                    frame_clock,
                },
                available: SourceRange {
                    start: 0.0,
                    length: cut.asset.duration,
                    frame_clock: whole(cut.asset.duration * self.fps).is_some(),
                },
                name,
                private: Value::Null,
                link,
                track_locked: false,
                frame_start,
            };
            if cut.enable != Enable::Audio {
                clips.push(item(Kind::Video, cut.name.to_owned(), frame_range));
            }
            if cut.enable == Enable::Audio || paired {
                audio_count += 1;
                if audio_count > crate::AUDIO_MAX_CLIPS {
                    return Err("FCPXML exceeds the native audio clip limit".into());
                }
                let sample_rate = f64::from(rate);
                let exact_sample_range = [cut.at, cut.start, cut.length]
                    .into_iter()
                    .all(|value| whole(value * sample_rate).is_some());
                clips.push(item(
                    Kind::Audio,
                    cut.name.to_owned(),
                    frame_range && !exact_sample_range,
                ));
            }
            if cut.asset.path.ends_with(".mov")
                && !near(
                    cut.asset.duration * source.require_timeline()?.fps,
                    f64::from(source.require_timeline()?.frames),
                )
            {
                return Err("FCPXML asset duration conflicts with the decoded MOV".into());
            }
        }
        Ok(Edit {
            dimensions: self.dimensions,
            timeline: Timeline {
                fps: sources.fps,
                frames: self.frames,
            },
            media_fps: sources.fps,
            rate,
            keep_audio_session: false,
            clips,
        })
    }
}

type Resources<'a> = ((u32, u32), f64, BTreeMap<&'a str, Asset<'a>>);

fn root_children<'a, 'input>(
    root: Node<'a, 'input>,
) -> Result<(Node<'a, 'input>, Node<'a, 'input>), String> {
    let mut nodes = elements(root);
    let resources = nodes.next().ok_or("missing FCPXML resources")?;
    tag(resources, "resources", &[])?;
    let library = nodes.next().ok_or("missing FCPXML library")?;
    if nodes.next().is_some() {
        return Err("FCPXML supports one library per timeline".into());
    }
    Ok((resources, library))
}

fn resources_for<'a>(resources: Node<'a, '_>, selected: &str) -> Result<Resources<'a>, String> {
    let mut format = None;
    let mut assets = BTreeMap::new();
    for node in elements(resources) {
        let id = required(node, "id")?;
        if id.is_empty() || id.len() > 128 {
            return Err("invalid FCPXML resource ID".into());
        }
        if node.has_tag_name("format") {
            tag(
                node,
                "format",
                &["id", "name", "frameDuration", "width", "height"],
            )?;
            no_children(node)?;
            if id != selected || format.is_some() {
                return Err("FCPXML requires one shared picture format".into());
            }
            let (numerator, denominator) = time_parts(required(node, "frameDuration")?)?;
            let fps = f64::from(denominator) / numerator as f64;
            if !(1.0..=240.0).contains(&fps) {
                return Err("unsupported FCPXML frame rate".into());
            }
            format = Some(((number(node, "width")?, number(node, "height")?), fps));
        } else {
            tag(
                node,
                "asset",
                &[
                    "id",
                    "name",
                    "start",
                    "duration",
                    "hasVideo",
                    "hasAudio",
                    "format",
                    "audioSources",
                    "audioChannels",
                    "audioRate",
                ],
            )?;
            let media = only_child(node)?;
            tag(media, "media-rep", &["kind", "src"])?;
            no_children(media)?;
            let path = required(media, "src")?;
            if required(media, "kind")? != "original-media" || !media_path(path) {
                return Err("FCPXML requires a safe relative media/ path and an original-media representation".into());
            }
            let movie = path.ends_with(".mov");
            let has_audio = node.attribute("hasAudio").map(flag).transpose()?;
            if optional_time(node, "start", 0.0)? != 0.0
                || node
                    .attribute("format")
                    .is_some_and(|value| !movie || value != selected)
                || node
                    .attribute("hasVideo")
                    .map(flag)
                    .transpose()?
                    .is_some_and(|video| video != movie)
                || node
                    .attribute("audioSources")
                    .is_some_and(|value| value != "1")
                || !movie && has_audio == Some(false)
            {
                return Err("unsupported FCPXML asset timing or stream declarations".into());
            }
            let asset = Asset {
                path,
                duration: positive_time(node, "duration")?,
                has_audio,
                channels: node
                    .attribute("audioChannels")
                    .map(|value| {
                        value
                            .parse::<u32>()
                            .map_err(|_| "invalid FCPXML channel count")
                    })
                    .transpose()?,
                rate: node.attribute("audioRate").map(audio_rate).transpose()?,
            };
            if id == selected || assets.insert(id, asset).is_some() {
                return Err("duplicate FCPXML resource ID".into());
            }
        }
    }
    let (dimensions, fps) = format.ok_or("FCPXML lacks its declared picture format")?;
    Ok((dimensions, fps, assets))
}

fn read_cut<'a>(
    node: Node<'a, '_>,
    assets: &BTreeMap<&'a str, Asset<'a>>,
    at: f64,
    lane: i32,
) -> Result<(&'a str, Cut<'a>), String> {
    tag(
        node,
        "asset-clip",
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
        return Err("disabled or invalid primary FCPXML clip".into());
    }
    let id = required(node, "ref")?;
    let asset = *assets
        .get(id)
        .ok_or("FCPXML clip references an undeclared asset")?;
    let movie = asset.path.ends_with(".mov");
    let enable = match node.attribute("srcEnable") {
        None | Some("all") if movie => Enable::All,
        None | Some("all" | "audio") => Enable::Audio,
        Some("video") if movie => Enable::Video,
        _ => return Err("unsupported FCPXML clip stream selection".into()),
    };
    if lane > 0 && enable == Enable::Audio || lane < 0 && enable != Enable::Audio {
        return Err("FCPXML clip stream contradicts its connected lane".into());
    }
    Ok((
        id,
        Cut {
            at,
            start: optional_time(node, "start", 0.0)?,
            length: positive_time(node, "duration")?,
            lane,
            name: node.attribute("name").unwrap_or_default(),
            asset,
            enable,
        },
    ))
}

fn adjustment(node: Node<'_, '_>) -> Result<(), String> {
    no_children(node)?;
    if node.has_tag_name("adjust-conform") {
        tag(node, "adjust-conform", &["type"])?;
        if node.attribute("type") == Some("none") {
            return Ok(());
        }
    } else if node.has_tag_name("adjust-transform") {
        tag(
            node,
            "adjust-transform",
            &["position", "anchor", "scale", "rotation"],
        )?;
        let neutral_values = [
            ("position", [0.0, 0.0]),
            ("anchor", [0.0, 0.0]),
            ("scale", [1.0, 1.0]),
        ];
        for (field, expected) in neutral_values {
            if let Some(value) = node.attribute(field) {
                let mut values = value.split_ascii_whitespace();
                if !expected.into_iter().all(|expected| {
                    values.next().and_then(|v| v.parse::<f64>().ok()) == Some(expected)
                }) || values.next().is_some()
                {
                    return Err("nondefault FCPXML transform is unsupported".into());
                }
            }
        }
        if node
            .attribute("rotation")
            .is_none_or(|value| value.parse::<f64>() == Ok(0.0))
        {
            return Ok(());
        }
    }
    Err(format!(
        "unsupported FCPXML adjustment or effect {:?}",
        node.tag_name().name()
    ))
}

fn time_parts(value: &str) -> Result<(u64, u32), String> {
    let value = value.strip_suffix('s').ok_or("invalid FCPXML time unit")?;
    let (n, d) = value.split_once('/').unwrap_or((value, "1"));
    let n = n
        .parse::<u64>()
        .map_err(|_| "invalid FCPXML time numerator")?;
    let d = d
        .parse::<u32>()
        .ok()
        .filter(|d| (1..=i32::MAX as u32).contains(d))
        .ok_or("invalid FCPXML time denominator")?;
    Ok((n, d))
}

fn time(value: &str) -> Result<f64, String> {
    let (n, d) = time_parts(value)?;
    let seconds = n as f64 / f64::from(d);
    if seconds > f64::from(MAX_TIMELINE_FRAMES) * 2.0 {
        return Err("FCPXML time exceeds supported range".into());
    }
    Ok(seconds)
}

fn positive_time(node: Node<'_, '_>, key: &str) -> Result<f64, String> {
    let result = time(required(node, key)?)?;
    if result <= 0.0 {
        return Err(format!("FCPXML {key} must be positive"));
    }
    Ok(result)
}

fn optional_time(node: Node<'_, '_>, key: &str, default: f64) -> Result<f64, String> {
    node.attribute(key)
        .map(time)
        .transpose()
        .map(|v| v.unwrap_or(default))
}

fn audio_rate(value: &str) -> Result<u32, String> {
    match value {
        "48k" | "48000" => Ok(48_000),
        "44.1k" | "44100" => Ok(44_100),
        _ => Err("unsupported FCPXML sample rate".into()),
    }
}

fn flag(value: &str) -> Result<bool, String> {
    match value {
        "1" => Ok(true),
        "0" => Ok(false),
        _ => Err("invalid FCPXML media flag".into()),
    }
}

fn number(node: Node<'_, '_>, key: &str) -> Result<u32, String> {
    required(node, key)?
        .parse()
        .map_err(|_| format!("invalid FCPXML {key}"))
}

fn required<'a>(node: Node<'a, '_>, key: &str) -> Result<&'a str, String> {
    node.attribute(key)
        .ok_or_else(|| format!("missing FCPXML {key}"))
}

fn elements<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

fn no_children(node: Node<'_, '_>) -> Result<(), String> {
    if elements(node).next().is_some() {
        return Err("nested FCPXML content is unsupported here".into());
    }
    Ok(())
}

fn only_child<'a, 'input>(node: Node<'a, 'input>) -> Result<Node<'a, 'input>, String> {
    let mut nodes = elements(node);
    let first = nodes.next().ok_or("missing FCPXML element")?;
    if nodes.next().is_some() {
        return Err("unexpected extra FCPXML elements".into());
    }
    Ok(first)
}

fn tag(node: Node<'_, '_>, name: &str, supported: &[&str]) -> Result<(), String> {
    if !node.has_tag_name(name) || node.tag_name().namespace().is_some() {
        return Err(format!(
            "expected FCPXML {name}, found {:?}",
            node.tag_name().name()
        ));
    }
    if node
        .children()
        .any(|child| child.is_text() && child.text().is_some_and(|text| !text.trim().is_empty()))
    {
        return Err(format!("unexpected text inside FCPXML {name}"));
    }
    for attribute in node.attributes() {
        if attribute.namespace().is_some() || !supported.contains(&attribute.name()) {
            return Err(format!(
                "unsupported FCPXML {name} attribute {:?}",
                attribute.name()
            ));
        }
    }
    Ok(())
}
