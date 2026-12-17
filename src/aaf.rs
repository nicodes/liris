//! Bounded AAF composition inspection and selective native import.
use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

mod author;
mod cfb;
mod export;
mod import;
pub use import::{
    AAF_MAX_MEDIA_BYTES, AafDestination, AafImport, AafMediaRequirement, AafOptions, AafSelection,
};
mod package;
pub use package::{AAF_EXCHANGE_MAX_BYTES, read_aaf_exchange, resolve_aaf_exchange};
mod props;
mod time;

use props::{MobId, Properties, class, id_string};
use time::{Rate, Time};

pub const AAF_MAX_BYTES: usize = 24 * 1024 * 1024;
const MAX_MOBS: usize = 256;
const MAX_TRACKS: usize = 32;
const MAX_COMPONENTS: usize = 512;
const MAX_REF_DEPTH: usize = 8;

const HEADER: u8 = 0x2f;
const CONTENT: u8 = 0x18;
const COMPOSITION: u8 = 0x35;
const MASTER: u8 = 0x36;
const SOURCE: u8 = 0x37;
const TIMELINE_SLOT: u8 = 0x3b;
const SEQUENCE: u8 = 0x0f;
const FILLER: u8 = 0x09;
const SOURCE_CLIP: u8 = 0x11;
const TIMECODE: u8 = 0x14;
const ESSENCE: u8 = 0x23;
const PCM_DESCRIPTOR: u8 = 0x48;
const CDCI_DESCRIPTOR: u8 = 0x28;
const RGBA_DESCRIPTOR: u8 = 0x29;

const SOUND_ID: [u8; 16] = [2, 2, 3, 1, 0, 2, 0, 0, 6, 14, 43, 52, 4, 1, 1, 1];
const PICTURE_ID: [u8; 16] = [2, 2, 3, 1, 0, 1, 0, 0, 6, 14, 43, 52, 4, 1, 1, 1];
const TIMECODE_ID: [u8; 16] = [1, 2, 3, 1, 0, 1, 0, 0, 6, 14, 43, 52, 4, 1, 1, 1];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AafTrackKind {
    Audio,
    Picture,
    Other,
}

fn data_kind(props: &Properties) -> Result<AafTrackKind, String> {
    Ok(match props.weak_id(0x0201)? {
        SOUND_ID => AafTrackKind::Audio,
        PICTURE_ID => AafTrackKind::Picture,
        _ => AafTrackKind::Other,
    })
}

#[derive(Clone, Debug, Serialize)]
struct Composition {
    id: String,
    name: String,
    #[serde(skip)]
    object: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Format {
    Pcm {
        sample_rate: u32,
        channels: u16,
        bits: u16,
    },
    Picture {
        width: u32,
        height: u32,
        frame_rate: Rate,
    },
}

#[derive(Clone, Debug, Serialize)]
struct Source {
    id: String,
    name: String,
    duration: Time,
    format: Format,
    embedded: bool,
    #[serde(skip)]
    stream: Option<usize>,
    #[serde(skip)]
    local_locator: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct Cut {
    name: String,
    source: String,
    start: Time,
    duration: Time,
    source_start: Time,
}

#[derive(Clone, Debug, Serialize)]
struct Track {
    id: u32,
    name: String,
    kind: AafTrackKind,
    edit_rate: Rate,
    duration: Time,
    clips: Vec<Cut>,
    #[serde(skip_serializing_if = "is_zero")]
    flattened_nests: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    unsupported: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize)]
struct Timecode {
    start_frame: i64,
    nominal_fps: u16,
    drop_frame: bool,
    edit_rate: Rate,
}

#[derive(Debug, Serialize)]
struct Plan {
    composition: Composition,
    tracks: Vec<Track>,
    sources: BTreeMap<String, Source>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timecode: Option<Timecode>,
    warnings: Vec<&'static str>,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

struct Expansion {
    stack: BTreeSet<(MobId, u32)>,
    remaining: usize,
    flattened: usize,
}

struct Slot {
    id: u32,
    name: String,
    rate: Rate,
    origin: i64,
    segment: usize,
    physical: Option<u32>,
}

impl Slot {
    fn read(file: &cfb::File<'_>, object: usize) -> Result<Self, String> {
        if class(file, object) != TIMELINE_SLOT {
            return Err("AAF slot is not a timeline slot".into());
        }
        let props = Properties::read(file, object)?;
        let id = props.number(0x4801)?;
        if id == 0 {
            return Err("AAF timeline slot ID must be positive".into());
        }
        Ok(Self {
            id,
            name: bounded_name(&props, 0x4802, &format!("Track {id}"))?,
            rate: Rate::read(props.data(0x4b01)?)?,
            origin: props.integer(0x4b02)?,
            segment: props.object(file, object, 0x4803)?,
            physical: props
                .has(0x4804)
                .then(|| props.number(0x4804))
                .transpose()?,
        })
    }
}

struct Aaf<'a> {
    file: cfb::File<'a>,
    mobs: BTreeMap<MobId, usize>,
    compositions: Vec<Composition>,
    essence: BTreeMap<MobId, usize>,
}

impl<'a> Aaf<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let file = cfb::File::parse(bytes)?;
        let root = Properties::read(&file, 0)?;
        let header = root.object(&file, 0, 0x0002)?;
        if class(&file, header) != HEADER {
            return Err("Compound File header is not an AAF Header object".into());
        }
        let props = Properties::read(&file, header)?;
        if props.data::<2>(0x3b01)? != *b"II" {
            return Err("AAF object storage must use little-endian byte order".into());
        }
        let content = props.object(&file, header, 0x3b03)?;
        if class(&file, content) != CONTENT {
            return Err("AAF header does not reference a ContentStorage object".into());
        }
        let properties = Properties::read(&file, content)?;
        let mut compositions = Vec::new();
        let mut mobs = BTreeMap::new();
        for (id, object) in properties.mob_set(&file, content, 0x1901, 0x4401, MAX_MOBS)? {
            mobs.insert(id, object);
            if class(&file, object) == COMPOSITION {
                let props = Properties::read(&file, object)?;
                compositions.push(Composition {
                    object,
                    id: id_string(&id),
                    name: bounded_name(&props, 0x4402, "Composition")?,
                });
            }
        }
        if compositions.is_empty() {
            return Err("AAF contains no editable composition Mob".into());
        }
        let mut essence = BTreeMap::new();
        if properties.has(0x1902) {
            for (id, object) in properties.mob_set(&file, content, 0x1902, 0x2701, MAX_MOBS)? {
                if class(&file, object) != ESSENCE || !mobs.contains_key(&id) {
                    return Err("unmatched AAF EssenceData object".into());
                }
                essence.insert(id, object);
            }
        }
        Ok(Self {
            file,
            mobs,
            compositions,
            essence,
        })
    }

    fn composition(&self, id: Option<&str>) -> Result<&Composition, String> {
        match id {
            Some(id) => self
                .compositions
                .iter()
                .find(|item| item.id == id)
                .ok_or_else(|| format!("unknown AAF composition {id:?}")),
            None if self.compositions.len() == 1 => Ok(&self.compositions[0]),
            None => Err("choose an AAF composition by its ID from read-aaf".into()),
        }
    }

    fn plan(&self, composition: &Composition) -> Result<Plan, String> {
        let props = Properties::read(&self.file, composition.object)?;
        let slots = props.vector(&self.file, composition.object, 0x4403, MAX_TRACKS)?;
        let mut plan = Plan {
            composition: composition.clone(),
            tracks: Vec::new(),
            sources: BTreeMap::new(),
            timecode: None,
            warnings: vec![
                "AAF transfers cuts, track names and source handles. Mix routing, automation, effects, clip links and absolute timecode rebasing are outside this import.",
                "Audio cuts between samples round to the nearest sample. Picture cuts must align exactly to frames.",
            ],
        };
        let mut ids = BTreeSet::new();
        let mut total_clips = 0;
        let mut expansion = Expansion {
            stack: BTreeSet::new(),
            remaining: MAX_COMPONENTS * MAX_REF_DEPTH,
            flattened: 0,
        };
        for object in slots {
            let slot = Slot::read(&self.file, object)?;
            if !ids.insert(slot.id) {
                return Err("duplicate AAF composition slot ID".into());
            }
            let properties = Properties::read(&self.file, slot.segment)?;
            if properties.weak_id(0x0201)? == TIMECODE_ID
                && class(&self.file, slot.segment) == TIMECODE
            {
                if plan.timecode.is_some() {
                    return Err("AAF composition contains multiple timecode slots".into());
                }
                let drop_frame = properties.data::<1>(0x1503)?[0];
                if drop_frame > 1 {
                    return Err("invalid AAF drop-frame flag".into());
                }
                plan.timecode = Some(Timecode {
                    start_frame: properties.integer(0x1501)?,
                    nominal_fps: u16::from_le_bytes(properties.data(0x1502)?),
                    drop_frame: drop_frame == 1,
                    edit_rate: slot.rate,
                });
                continue;
            }
            let kind = data_kind(&properties)?;
            let duration = Time::units(properties.integer(0x0202)?, slot.rate)?;
            let mut track = Track {
                id: slot.id,
                name: slot.name.clone(),
                kind,
                edit_rate: slot.rate,
                duration,
                clips: Vec::new(),
                flattened_nests: 0,
                unsupported: None,
            };
            let mut track_sources = BTreeMap::new();
            expansion.stack.clear();
            expansion.flattened = 0;
            match self.track_cuts(&slot, kind, duration, &mut track_sources, &mut expansion) {
                Ok(clips) => {
                    total_clips += clips.len();
                    if total_clips > MAX_COMPONENTS {
                        return Err(format!("AAF composition exceeds {MAX_COMPONENTS} clips"));
                    }
                    let used = clips
                        .iter()
                        .map(|clip| clip.source.as_str())
                        .collect::<BTreeSet<_>>();
                    track_sources.retain(|source, _| used.contains(source.as_str()));
                    track.clips = clips;
                    track.flattened_nests = expansion.flattened;
                    plan.sources.extend(track_sources);
                }
                Err(reason) => track.unsupported = Some(reason),
            }
            plan.tracks.push(track);
        }
        if plan.tracks.iter().any(|track| track.flattened_nests != 0) {
            plan.warnings.push("Compatible nested AAF track references expand into editable cuts. Nest containers and cross-track links are omitted.");
        }
        Ok(plan)
    }

    fn track_cuts(
        &self,
        slot: &Slot,
        kind: AafTrackKind,
        duration: Time,
        sources: &mut BTreeMap<String, Source>,
        expansion: &mut Expansion,
    ) -> Result<Vec<Cut>, String> {
        if slot.origin != 0 {
            return Err(
                "nonzero AAF slot origins require timeline rebasing, which is unsupported".into(),
            );
        }
        if kind == AafTrackKind::Other {
            return Err("AAF slot uses an unsupported data definition".into());
        }
        let nodes = if class(&self.file, slot.segment) == SEQUENCE {
            let props = Properties::read(&self.file, slot.segment)?;
            props.vector(&self.file, slot.segment, 0x1001, MAX_COMPONENTS)?
        } else {
            vec![slot.segment]
        };
        let mut cursor = Time::ZERO;
        let mut cuts = Vec::new();
        for node in nodes {
            expansion.remaining = expansion
                .remaining
                .checked_sub(1)
                .ok_or("AAF nested expansion exceeds the component budget")?;
            let editorial = class(&self.file, node);
            if !matches!(editorial, FILLER | SOURCE_CLIP) {
                return Err(format!(
                    "unsupported AAF editorial component class {editorial:#04x}; only flat SourceClip and Filler are editable"
                ));
            }
            let props = Properties::read(&self.file, node)?;
            if data_kind(&props)? != kind {
                return Err("AAF sequence mixes incompatible data definitions".into());
            }
            let length = Time::units(props.integer(0x0202)?, slot.rate)?;
            if editorial == SOURCE_CLIP {
                if length == Time::ZERO {
                    return Err("AAF source clip needs positive length".into());
                }
                let target: MobId = props.data(0x1101)?;
                let nested = self
                    .mobs
                    .get(&target)
                    .copied()
                    .filter(|&object| class(&self.file, object) == COMPOSITION);
                if let Some(object) = nested {
                    let slot_id = props.number(0x1102)?;
                    let offset = props.integer(0x1201)?;
                    let (slot, available) = self.nested_slot(object, slot_id)?;
                    let child_start = Time::units(offset, slot.rate)?;
                    let child_end = child_start.add(length)?;
                    if child_end.compare(available).is_gt() {
                        return Err(
                            "nested compositions cannot trim beyond their child timeline".into(),
                        );
                    }
                    let record = Properties::read(&self.file, slot.segment)?;
                    if data_kind(&record)? != kind {
                        return Err(
                            "AAF nested track data definition differs from the parent edit".into(),
                        );
                    }
                    let child_length = Time::units(record.integer(0x0202)?, slot.rate)?;
                    let key = (target, slot_id);
                    if expansion.stack.len() >= MAX_REF_DEPTH || !expansion.stack.insert(key) {
                        return Err(
                            "nested compositions exceed the nesting limit or contain a cycle"
                                .into(),
                        );
                    }
                    let child = self.track_cuts(&slot, kind, child_length, sources, expansion)?;
                    expansion.stack.remove(&key);
                    expansion.flattened += 1;
                    for mut cut in child {
                        let cut_end = cut.start.add(cut.duration)?;
                        let start = if cut.start.compare(child_start).is_lt() {
                            child_start
                        } else {
                            cut.start
                        };
                        let end = if cut_end.compare(child_end).is_gt() {
                            child_end
                        } else {
                            cut_end
                        };
                        if !start.compare(end).is_lt() {
                            continue;
                        }
                        cut.source_start = cut.source_start.add(start.subtract(cut.start)?)?;
                        cut.start = cursor.add(start.subtract(child_start)?)?;
                        cut.duration = end.subtract(start)?;
                        cuts.push(cut);
                    }
                } else {
                    let (source, source_start) = self.resolve(&props, kind, length)?;
                    cuts.push(Cut {
                        name: source.name.clone(),
                        source: source.id.clone(),
                        start: cursor,
                        duration: length,
                        source_start,
                    });
                    sources.entry(source.id.clone()).or_insert(source);
                }
                if cuts.len() > MAX_COMPONENTS {
                    return Err("AAF nested expansion exceeds the editable cut limit".into());
                }
            }
            cursor = cursor.add(length)?;
        }
        if cursor != duration {
            return Err("AAF sequence components do not match the declared track length".into());
        }
        Ok(cuts)
    }

    fn nested_slot(&self, object: usize, id: u32) -> Result<(Slot, Time), String> {
        let mob = Properties::read(&self.file, object)?;
        let mut duration = Time::ZERO;
        let mut selected = None;
        let mut seen = BTreeSet::new();
        for node in mob.vector(&self.file, object, 0x4403, MAX_TRACKS)? {
            let slot = Slot::read(&self.file, node)?;
            if !seen.insert(slot.id) {
                return Err("duplicate AAF nested slot ID".into());
            }
            let record = Properties::read(&self.file, slot.segment)?;
            let length = Time::units(record.integer(0x0202)?, slot.rate)?;
            if duration.compare(length).is_lt() {
                duration = length;
            }
            if slot.id == id {
                selected = Some(slot);
            }
        }
        Ok((
            selected.ok_or("nested compositions reference a missing child track")?,
            duration,
        ))
    }

    fn resolve(
        &self,
        clip: &Properties,
        kind: AafTrackKind,
        length: Time,
    ) -> Result<(Source, Time), String> {
        let mut target: MobId = clip.data(0x1101)?;
        let mut slot_id = clip.number(0x1102)?;
        let mut units = clip.integer(0x1201)?;
        let mut offset = Time::ZERO;
        let mut visited = BTreeSet::new();
        for _ in 0..MAX_REF_DEPTH {
            if !visited.insert((target, slot_id)) {
                return Err("cyclic AAF SourceClip reference".into());
            }
            let &object = self
                .mobs
                .get(&target)
                .ok_or("AAF source points to a missing MobID")?;
            let mob_class = class(&self.file, object);
            if !matches!(mob_class, MASTER | SOURCE) {
                return Err(
                    "nested compositions and non-file AAF source mobs are unsupported".into(),
                );
            }
            let obj = Properties::read(&self.file, object)?;
            let list = obj.vector(&self.file, object, 0x4403, MAX_TRACKS)?;
            let mut slots = BTreeMap::new();
            for node in list {
                let slot = Slot::read(&self.file, node)?;
                if slots.insert(slot.id, slot).is_some() {
                    return Err("duplicate AAF source slot ID".into());
                }
            }
            let slot = slots
                .get(&slot_id)
                .ok_or("AAF SourceClip references a missing source slot")?;
            if slot.origin != 0
                || (mob_class == SOURCE && slot.physical.is_some_and(|physical| physical > 1))
            {
                return Err(
                    "physical channel selection or nonzero AAF source origin is unsupported".into(),
                );
            }
            if class(&self.file, slot.segment) != SOURCE_CLIP {
                return Err("AAF file source slot requires a plain SourceClip".into());
            }
            let props = Properties::read(&self.file, slot.segment)?;
            if data_kind(&props)? != kind {
                return Err("AAF source data definition does not match the cut".into());
            }
            offset = offset.add(Time::units(units, slot.rate)?)?;
            let available = Time::units(props.integer(0x0202)?, slot.rate)?;
            if offset.add(length)?.compare(available).is_gt() {
                return Err("AAF source trim exceeds available MobSlot handles".into());
            }
            if mob_class == SOURCE {
                if props.integer(0x1201)? != 0 {
                    return Err("nonzero terminal AAF file-source offset is unsupported".into());
                }
                let descriptor = obj.object(&self.file, object, 0x4701)?;
                let source = self.file_source(&obj, descriptor, target, kind, slots.len())?;
                if offset.add(length)?.compare(source.duration).is_gt() {
                    return Err("AAF cut exceeds the file descriptor duration".into());
                }
                return Ok((source, offset));
            }
            target = props.data(0x1101)?;
            slot_id = props.number(0x1102)?;
            units = props.integer(0x1201)?;
        }
        Err("AAF source reference exceeds the chain depth limit".into())
    }

    fn file_source(
        &self,
        object: &Properties,
        descriptor: usize,
        id: MobId,
        kind: AafTrackKind,
        slots: usize,
    ) -> Result<Source, String> {
        let props = Properties::read(&self.file, descriptor)?;
        let rate = Rate::read(props.data(0x3001)?)?;
        let duration = Time::units(props.integer(0x3002)?, rate)?;
        let format = match (kind, class(&self.file, descriptor)) {
            (AafTrackKind::Audio, PCM_DESCRIPTOR) => {
                let channels = props.number(0x3d07)?;
                let bits = props.number(0x3d01)?;
                let audio_rate = Rate::read(props.data(0x3d03)?)?;
                if !matches!(channels, 1 | 2)
                    || !matches!(bits, 16 | 24)
                    || audio_rate != rate
                    || rate.denominator != 1
                    || !matches!(rate.numerator, 44_100 | 48_000)
                    || props.has(0x3d06)
                    || slots != 1
                {
                    return Err("AAF audio requires one uncompressed 16/24-bit mono or stereo slot at 44.1/48 kHz".into());
                }
                let stride = u32::from(u16::from_le_bytes(props.data(0x3d0a)?));
                if stride != channels * bits / 8 {
                    return Err("AAF PCM descriptor block alignment is inconsistent".into());
                }
                Format::Pcm {
                    sample_rate: rate.numerator,
                    channels: channels as u16,
                    bits: bits as u16,
                }
            }
            (AafTrackKind::Picture, CDCI_DESCRIPTOR | RGBA_DESCRIPTOR) => {
                let width = props.number(0x3203)?;
                let height = props.number(0x3202)?;
                if width == 0
                    || height == 0
                    || width > 8192
                    || height > 8192
                    || props.has(0x320c) && props.data::<1>(0x320c)? != [0]
                {
                    return Err("AAF picture requires bounded progressive frame dimensions".into());
                }
                Format::Picture {
                    width,
                    height,
                    frame_rate: rate,
                }
            }
            _ => return Err("unsupported AAF file essence descriptor".into()),
        };
        let mut stream = None;
        if let Some(&essence) = self.essence.get(&id) {
            if !matches!(format, Format::Pcm { .. }) {
                return Err(
                    "embedded AAF picture essence is unsupported; use an external picture source"
                        .into(),
                );
            }
            let properties = Properties::read(&self.file, essence)?;
            let pcm_stream = properties.stream(&self.file, essence, 0x2702)?;
            let Format::Pcm {
                sample_rate,
                channels,
                bits,
            } = format
            else {
                unreachable!()
            };
            let (frames, fractions) = duration.rounded(Rate::integer(sample_rate))?;
            let expected = u64::from(frames) * u64::from(channels) * u64::from(bits / 8);
            if fractions
                || self.file.stream_len(pcm_stream)? as u64 != expected
                || expected > crate::WAV_IMPORT_MAX_BYTES as u64
            {
                return Err("embedded AAF PCM stream does not match its bounded descriptor".into());
            }
            stream = Some(pcm_stream);
        }
        let id = id_string(&id);
        Ok(Source {
            id,
            name: bounded_name(object, 0x4402, "Source media")?,
            duration,
            format,
            embedded: stream.is_some(),
            stream,
            local_locator: self.local_locator(descriptor, &props, kind).ok().flatten(),
        })
    }
    fn local_locator(
        &self,
        descriptor: usize,
        props: &Properties,
        kind: AafTrackKind,
    ) -> Result<Option<String>, String> {
        if !props.has(0x2f01) {
            return Ok(None);
        }
        let slots = props.vector(&self.file, descriptor, 0x2f01, 1)?;
        let [locator] = slots.as_slice() else {
            return Ok(None);
        };
        if class(&self.file, *locator) != 0x32 {
            return Ok(None);
        }
        let path = Properties::read(&self.file, *locator)?.text(0x4001)?;
        let matching_kind = match kind {
            AafTrackKind::Picture => path.ends_with(".mov"),
            AafTrackKind::Audio => path.ends_with(".wav"),
            AafTrackKind::Other => false,
        };
        Ok((matching_kind && package::media_limit(&path).is_some()).then_some(path))
    }
}

fn bounded_name(props: &Properties, field: u16, fallback: &str) -> Result<String, String> {
    let name = if props.has(field) {
        props.text(field)?
    } else {
        fallback.into()
    };
    let name = name.trim();
    if name.len() > 256 || name.chars().any(char::is_control) {
        return Err("AAF name exceeds 256 bytes or contains control characters".into());
    }
    Ok(if name.is_empty() {
        fallback.into()
    } else {
        name.into()
    })
}

/// Lists AAF compositions and, when one is selected, its tracks and media requirements.
/// This operation reads only the supplied byte slice.
pub fn read_aaf(bytes: &[u8], composition: Option<&str>) -> Result<serde_json::Value, String> {
    let aaf = Aaf::read(bytes)?;
    if aaf.compositions.len() > 1 && composition.is_none() {
        return Ok(
            serde_json::json!({"compositions":aaf.compositions,"requires_composition":true}),
        );
    }
    let plan = aaf.plan(aaf.composition(composition)?)?;
    let mut result = serde_json::to_value(plan).map_err(|error| error.to_string())?;
    result["compositions"] = serde_json::json!(aaf.compositions);
    Ok(result)
}

#[cfg(test)]
mod tests;
