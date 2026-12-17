use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::super::{
    Document, Slide,
    media::{Picture, validate_bounds},
};
use crate::valid_layer_id;

pub const SLIDE_AV_MAX_BYTES: usize = 4 * 1024 * 1024;
pub(in crate::docs::slides) const MAX_DECK_BYTES: usize = 12 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Wave,
    Webm,
}

impl Kind {
    fn mime(self) -> &'static str {
        match self {
            Self::Wave => "audio/wav",
            Self::Webm => "video/webm",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::docs::slides) struct Clip {
    pub(in crate::docs::slides) id: String,
    pub(in crate::docs::slides) name: String,
    kind: Kind,
    pub(in crate::docs::slides) bounds: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::docs::slides) audio_frame: Option<[f32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(in crate::docs::slides) poster: Option<Picture>,
    data: String,
}

impl Clip {
    pub(in crate::docs::slides) fn from_bytes(
        id: String,
        name: String,
        bounds: Option<[f32; 4]>,
        bytes: Vec<u8>,
    ) -> Result<Self, String> {
        let (kind, bytes) = validate_kind(bytes, false)?;
        let bounds = match (kind, bounds) {
            (Kind::Webm, None) => Some([144.0, 81.0, 672.0, 378.0]),
            (_, value) => value,
        };
        Ok(Self {
            id,
            name,
            kind,
            bounds,
            audio_frame: None,
            poster: None,
            data: STANDARD.encode(bytes),
        })
    }

    pub(in crate::docs::slides) fn encoded(&self) -> Result<Vec<u8>, String> {
        decode(&self.data)
    }

    pub(in crate::docs::slides) fn mime(&self) -> &'static str {
        self.kind.mime()
    }

    pub(in crate::docs::slides) fn powerpoint_frame(&self) -> [f32; 4] {
        self.bounds
            .or(self.audio_frame)
            .unwrap_or([456.0, 246.0, 48.0, 48.0])
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub(crate) enum SlideAvEdit {
    Place {
        slide: String,
        id: String,
        name: String,
        bounds: Option<[f32; 4]>,
        data: String,
    },
    Remove {
        slide: String,
        id: String,
    },
}

fn decode(data: &str) -> Result<Vec<u8>, String> {
    if data.len() > SLIDE_AV_MAX_BYTES.div_ceil(3) * 4 {
        return Err("slide clip exceeds 4 MiB".into());
    }
    let bytes = STANDARD
        .decode(data)
        .map_err(|_| "invalid base64 slide clip")?;
    if !(12..=SLIDE_AV_MAX_BYTES).contains(&bytes.len()) {
        return Err("slide clip has an invalid encoded length".into());
    }
    Ok(bytes)
}

fn validate_kind(bytes: Vec<u8>, normalized: bool) -> Result<(Kind, Vec<u8>), String> {
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        return Ok((Kind::Wave, crate::audio::slide_wave(bytes, normalized)?));
    }
    validate_webm(&bytes)?;
    Ok((Kind::Webm, bytes))
}

fn validate_webm(bytes: &[u8]) -> Result<(), String> {
    let mut count = 0;
    let mut input = bytes;
    let (head, mut header) = element(&mut input, &mut count)?;
    if head != 0x1a45dfa3 {
        return Err("slide clips support PCM WAV and VP8/VP9 WebM".into());
    }
    let mut doctype = false;
    while !header.is_empty() {
        let (id, payload) = element(&mut header, &mut count)?;
        if id == 0x4282 && payload == b"webm" {
            doctype = true;
        }
    }
    if !doctype {
        return Err("slide video requires a WebM document".into());
    }
    let (segment, mut data) = element(&mut input, &mut count)?;
    if segment != 0x18538067 || !input.is_empty() {
        return Err("invalid WebM segment".into());
    }
    let mut has_cluster = false;
    let mut video_count = 0;
    let mut audio_count = 0;
    while !data.is_empty() {
        let (id, payload) = element(&mut data, &mut count)?;
        match id {
            0x1f43b675 => {
                if !payload.is_empty() {
                    has_cluster = true;
                }
            }
            0x1654ae6b => {
                let mut tracks = payload;
                while !tracks.is_empty() {
                    let (id, mut track) = element(&mut tracks, &mut count)?;
                    if id != 0xae {
                        return Err("unsupported WebM track element".into());
                    }
                    let mut codec = None;
                    let mut kind = None;
                    while !track.is_empty() {
                        let (id, payload) = element(&mut track, &mut count)?;
                        match id {
                            0x83 => kind = Some(payload),
                            0x86 => codec = Some(payload),
                            0x6d80 => {
                                return Err(
                                    "encoded WebM track transformations are unsupported".into()
                                );
                            }
                            _ => (),
                        }
                    }
                    match (kind, codec) {
                        (Some([1]), Some(b"V_VP8" | b"V_VP9")) => video_count += 1,
                        (Some([2]), Some(b"A_OPUS" | b"A_VORBIS")) => audio_count += 1,
                        _ => {
                            return Err(
                                "WebM supports one VP8/VP9 track and optional Opus/Vorbis audio"
                                    .into(),
                            );
                        }
                    }
                }
            }
            0x114d9b74 | 0x1549a966 | 0x1c53bb6b | 0xec | 0x1254c367 => (),
            _ => {
                return Err(
                    "WebM attachments, chapters and unsupported segment data are refused".into(),
                );
            }
        }
    }
    if video_count != 1 || audio_count > 1 || !has_cluster {
        return Err("WebM requires video data and one supported video track".into());
    }
    Ok(())
}

fn element<'a>(input: &mut &'a [u8], count: &mut usize) -> Result<(u64, &'a [u8]), String> {
    *count += 1;
    if *count > 8192 {
        return Err("WebM exceeds the element budget".into());
    }
    let (id, _) = integer(input, false)?;
    let (size, unspecified) = integer(input, true)?;
    let size = if unspecified {
        if id != 0x18538067 {
            return Err("only the WebM segment may have an unspecified length".into());
        }
        input.len()
    } else {
        usize::try_from(size).map_err(|_| "invalid WebM element length")?
    };
    let (payload, rest) = input
        .split_at_checked(size)
        .ok_or("truncated WebM element")?;
    *input = rest;
    Ok((id, payload))
}

fn integer(input: &mut &[u8], strip: bool) -> Result<(u64, bool), String> {
    let byte = *input.first().ok_or("truncated WebM header")?;
    let length = byte.leading_zeros() as usize + 1;
    if length > if strip { 8 } else { 4 } {
        return Err("invalid WebM header integer".into());
    }
    let (integer, rest) = input
        .split_at_checked(length)
        .ok_or("truncated WebM integer")?;
    *input = rest;
    let start = if strip {
        byte & (0xff_u16 >> length) as u8
    } else {
        byte
    };
    let value = integer[1..].iter().fold(u64::from(start), |value, byte| {
        value * 256 + u64::from(*byte)
    });
    Ok((value, strip && value == (1u64 << (7 * length)) - 1))
}

pub(in crate::docs::slides) fn validate_slide(slide: &Slide) -> Result<(), String> {
    if slide.clips.len() > 4 {
        return Err("a slide supports up to four playback clips".into());
    }
    let mut ids = std::collections::HashSet::new();
    for clip in &slide.clips {
        if !valid_layer_id(&clip.id)
            || !ids.insert(clip.id.as_str())
            || clip.id.len() > 64
            || clip.name.len() > 256
            || clip.name.chars().any(char::is_control)
        {
            return Err("invalid or duplicate slide clip ID or name".into());
        }
        let (kind, _) = validate_kind(decode(&clip.data)?, true)?;
        if kind != clip.kind {
            return Err("slide clip assets disagree with the media type".into());
        }
        match (kind, clip.bounds) {
            (Kind::Webm, Some(bounds)) => validate_bounds(bounds)?,
            (Kind::Wave, None) => (),
            _ => {
                return Err(
                    "slide video requires a frame. Audio plays through presentation controls."
                        .into(),
                );
            }
        }
        if let Some(frame) = clip.audio_frame {
            if kind != Kind::Wave {
                return Err("only slide audio has a separate artwork frame".into());
            }
            validate_bounds(frame)?;
        }
        if let Some(poster) = &clip.poster {
            poster.encoded()?;
        }
    }
    Ok(())
}

pub(in crate::docs::slides) fn validate_deck(slides: &[Slide]) -> Result<(), String> {
    let count = slides.iter().map(|slide| slide.clips.len()).sum::<usize>();
    let bytes = slides
        .iter()
        .flat_map(|slide| &slide.clips)
        .map(|clip| clip.data.len() + clip.poster.as_ref().map_or(0, Picture::encoded_len))
        .sum::<usize>();
    if count > 64 || bytes > MAX_DECK_BYTES.div_ceil(3) * 4 {
        return Err("slide deck exceeds 64 playback clips or 12 MiB of audio/video".into());
    }
    Ok(())
}

pub(super) fn clips(slide: &Slide) -> Vec<Value> {
    slide.clips.iter().map(|clip| json!({"id":clip.id,"name":clip.name,"media_type":clip.mime(),"bounds":clip.bounds,"has_poster":clip.poster.is_some()})).collect()
}

impl Document {
    pub(crate) fn edit_slide_av(&mut self, edit: SlideAvEdit) -> Result<(), String> {
        let deck = self.deck_mut()?;
        let key = match &edit {
            SlideAvEdit::Place { slide, .. } | SlideAvEdit::Remove { slide, .. } => slide,
        };
        let index = deck.index(key)?;
        let slide = &mut deck.slides[index];
        match edit {
            SlideAvEdit::Place {
                id,
                name,
                bounds,
                data,
                ..
            } => {
                slide
                    .clips
                    .push(Clip::from_bytes(id, name, bounds, decode(&data)?)?);
            }
            SlideAvEdit::Remove { id, .. } => {
                let at = slide
                    .clips
                    .iter()
                    .position(|clip| clip.id == id)
                    .ok_or("unknown slide clip")?;
                slide.clips.remove(at);
            }
        }
        validate_slide(slide)?;
        validate_deck(&deck.slides)
    }

    fn saved_slide_clip(&self, slide: &str, id: &str) -> Result<&Clip, String> {
        let deck = self
            .docs
            .as_ref()
            .and_then(|docs| docs.deck.as_ref())
            .ok_or("document has no slide deck")?;
        let slide = &deck.slides[deck.index(slide)?];
        slide
            .clips
            .iter()
            .find(|clip| clip.id == id)
            .ok_or_else(|| "unknown slide clip".into())
    }

    /// Reads a saved local clip as audio or video.
    pub fn slide_clip(&self, slide: &str, id: &str) -> Result<(&'static str, Vec<u8>), String> {
        let clip = self.saved_slide_clip(slide, id)?;
        Ok((clip.mime(), clip.encoded()?))
    }

    /// Reads a saved preview image from an imported slide clip.
    pub fn slide_clip_poster(
        &self,
        slide: &str,
        id: &str,
    ) -> Result<(&'static str, Vec<u8>), String> {
        let poster = self
            .saved_slide_clip(slide, id)?
            .poster
            .as_ref()
            .ok_or("slide clip has no poster")?;
        Ok((poster.kind().mime(), poster.encoded()?))
    }
}
