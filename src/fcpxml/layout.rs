use std::{
    collections::HashMap,
    fmt::{self, Write},
};

use crate::{
    Document, Layer,
    animation_export::frame_rate,
    interchange::{audio_path, video_path},
    timeline::{Timeline, frame_sample},
};

#[derive(Clone, Copy)]
pub(super) struct SoundSource<'a> {
    pub(super) digest: &'a str,
    pub(super) samples: u32,
}

pub(super) struct MovieSource<'a> {
    pub(super) layer: &'a Layer,
    pub(super) audio: Option<SoundSource<'a>>,
    frames: u32,
}

pub(super) struct WavSource<'a> {
    pub(super) bytes: &'a [u8],
    samples: u32,
    channels: u16,
}

pub(super) struct Layout<'a> {
    pub(super) movies: Vec<MovieSource<'a>>,
    pub(super) wavs: Vec<WavSource<'a>>,
    pub(super) sample_rate: u32,
    story: Vec<Story<'a>>,
    dimensions: (u32, u32),
    frames: u32,
    clock: Clock,
}

struct Clip<'a> {
    id: usize,
    name: &'a str,
    start: u64,
    source: u64,
    duration: u64,
    lane: i32,
    enable: &'static str,
}

struct Story<'a> {
    start: u64,
    end: u64,
    clip: Option<Clip<'a>>,
    connected: Vec<Clip<'a>>,
}

impl<'a> Layout<'a> {
    pub(super) fn new(document: &'a Document, timeline: Timeline) -> Result<Self, String> {
        let (dimensions, picture, sound) = document.interchange_layers(timeline, super::FORMAT)?;
        let sample_rate = document
            .audio
            .as_ref()
            .map_or(48_000, |audio| audio.sample_rate);
        let (num, den) = frame_rate(timeline.fps);
        let clock = Clock {
            num,
            den,
            sample_rate,
        };
        let picture_by_id = document
            .layers
            .iter()
            .map(|layer| (layer.id.as_str(), layer))
            .collect::<HashMap<_, _>>();
        let paired = sound
            .iter()
            .filter_map(|audio| audio.linked_layer.map(|id| (id, audio)))
            .collect::<HashMap<_, _>>();
        let frames_for = |id| {
            let layer = picture_by_id[id];
            let frames = &layer
                .raster
                .as_ref()
                .and_then(|raster| raster.sequence.as_ref())
                .expect("checked interchange sequence")
                .frames;
            (layer, frames.as_slice())
        };
        let any_pair = picture
            .iter()
            .filter_map(|item| {
                let (_, frames) = frames_for(item.id);
                let audio = paired.get(item.id)?;
                Some((
                    frames,
                    SoundSource {
                        digest: audio.asset,
                        samples: audio.source_frames,
                    },
                ))
            })
            .fold(HashMap::new(), |mut by_frames, (frames, source)| {
                by_frames.entry(frames).or_insert(source);
                by_frames
            });
        let mut movies = Vec::new();
        let mut source_ids = HashMap::new();
        let mut story = Vec::new();
        let mut connected = Vec::new();
        let mut cursor = 0;
        for item in &picture {
            let (layer, frames) = frames_for(item.id);
            let paired_sound = paired.get(item.id);
            let audio = paired_sound
                .map(|audio| SoundSource {
                    digest: audio.asset,
                    samples: audio.source_frames,
                })
                .or_else(|| any_pair.get(frames).copied());
            let id = *source_ids
                .entry((frames, audio.map(|source| source.digest)))
                .or_insert_with(|| {
                    let id = movies.len();
                    movies.push(MovieSource {
                        layer,
                        audio,
                        frames: frames.len() as u32,
                    });
                    id
                });
            let start = clock.frame(item.start);
            let end = clock.frame(item.end);
            let clip = Clip {
                id: id + 2,
                name: layer.name.as_deref().unwrap_or(item.id),
                start,
                source: clock.frame(item.source_in.expect("checked interchange source in")),
                duration: end - start,
                lane: item.lane as i32 - 1,
                enable: if paired_sound.is_some() {
                    "all"
                } else {
                    "video"
                },
            };
            if clip.lane == 0 {
                if start > cursor {
                    story.push(Story::gap(cursor, start));
                }
                story.push(Story {
                    start,
                    end,
                    clip: Some(clip),
                    connected: Vec::new(),
                });
                cursor = end;
            } else {
                connected.push(clip);
            }
        }
        let sequence_end = clock.frame(timeline.frames);
        if cursor < sequence_end {
            story.push(Story::gap(cursor, sequence_end));
        }
        let mut wavs = Vec::new();
        let mut wav_ids = HashMap::new();
        for item in sound.iter().filter(|item| item.linked_layer.is_none()) {
            if u64::from(item.sample_end)
                > frame_sample(i64::from(timeline.frames), sample_rate, clock.fps()).floor() as u64
            {
                return Err(format!(
                    "FCPXML audio clip {:?} extends outside the timeline",
                    item.id
                ));
            }
            let id = if let Some(id) = wav_ids.get(item.asset) {
                *id
            } else {
                let id = wavs.len() + movies.len() + 2;
                let bytes = document
                    .asset_wav(item.asset)
                    .ok_or("missing FCPXML WAV source")?;
                wav_ids.insert(item.asset, id);
                wavs.push(WavSource {
                    bytes,
                    samples: item.source_frames,
                    channels: item.channels,
                });
                id
            };
            connected.push(Clip {
                id,
                name: item.id,
                start: clock.sample(item.sample_start),
                source: clock.sample(item.offset),
                duration: clock.sample(item.sample_end - item.sample_start),
                lane: -(item.lane as i32),
                enable: "audio",
            });
        }
        connected.sort_by_key(|clip| (clip.start, clip.lane));
        for clip in connected {
            let index = story.partition_point(|parent| parent.end <= clip.start);
            let parent = story
                .get_mut(index)
                .ok_or("FCPXML connected clip starts outside the primary story")?;
            parent.connected.push(clip);
        }
        Ok(Self {
            movies,
            wavs,
            sample_rate,
            story,
            dimensions,
            frames: timeline.frames,
            clock,
        })
    }

    pub(super) fn xml(&self) -> Result<String, String> {
        let mut xml = String::new();
        self.write_xml(&mut xml)
            .map_err(|_| "FCPXML time exceeds supported rational precision".to_owned())?;
        Ok(xml)
    }

    fn write_xml(&self, xml: &mut String) -> fmt::Result {
        let clock = self.clock;
        let (w, h) = self.dimensions;
        writeln!(
            xml,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE fcpxml>\n<fcpxml version=\"1.10\">\n<resources>"
        )?;
        writeln!(
            xml,
            "<format id=\"r1\" name=\"Liris\" frameDuration=\"{}\" width=\"{w}\" height=\"{h}\"/>",
            clock.time(clock.frame(1))
        )?;
        for (i, source) in self.movies.iter().enumerate() {
            let id = i + 2;
            let duration = clock.time(clock.frame(source.frames));
            let path = video_path(i);
            write!(
                xml,
                "<asset id=\"r{id}\" name=\"{}\" start=\"0s\" duration=\"{duration}\" hasVideo=\"1\" format=\"r1\"",
                escape(&path)
            )?;
            if source.audio.is_some() {
                write!(
                    xml,
                    " hasAudio=\"1\" audioSources=\"1\" audioChannels=\"2\" audioRate=\"{}\"",
                    self.sample_rate
                )?;
            }
            writeln!(
                xml,
                "><media-rep kind=\"original-media\" src=\"{path}\"/></asset>"
            )?;
        }
        for (i, source) in self.wavs.iter().enumerate() {
            let id = i + self.movies.len() + 2;
            let duration = clock.time(clock.sample(source.samples));
            let path = audio_path(i);
            writeln!(
                xml,
                "<asset id=\"r{id}\" name=\"{path}\" start=\"0s\" duration=\"{duration}\" hasAudio=\"1\" audioSources=\"1\" audioChannels=\"{}\" audioRate=\"{}\"><media-rep kind=\"original-media\" src=\"{path}\"/></asset>",
                source.channels, self.sample_rate
            )?;
        }
        let duration = clock.time(clock.frame(self.frames));
        let rate = if self.sample_rate == 48_000 {
            "48k"
        } else {
            "44.1k"
        };
        writeln!(
            xml,
            "</resources>\n<library><event name=\"Liris\"><project name=\"Liris Timeline\">\n<sequence format=\"r1\" duration=\"{duration}\" tcStart=\"0s\" tcFormat=\"NDF\" audioLayout=\"stereo\" audioRate=\"{rate}\"><spine>"
        )?;
        for story in &self.story {
            let source = if let Some(clip) = &story.clip {
                clip.open(xml, clock, clip.start)?;
                clip.source
            } else {
                writeln!(
                    xml,
                    "<gap name=\"Gap\" offset=\"{}\" start=\"0s\" duration=\"{}\">",
                    clock.time(story.start),
                    clock.time(story.end - story.start)
                )?;
                0
            };
            for clip in &story.connected {
                clip.open(xml, clock, source + (clip.start - story.start))?;
                writeln!(xml, "</asset-clip>")?;
            }
            writeln!(
                xml,
                "{}",
                if story.clip.is_some() {
                    "</asset-clip>"
                } else {
                    "</gap>"
                }
            )?;
        }
        writeln!(
            xml,
            "</spine></sequence></project></event></library>\n</fcpxml>"
        )
    }
}

impl Story<'_> {
    fn gap(start: u64, end: u64) -> Self {
        Self {
            start,
            end,
            clip: None,
            connected: Vec::new(),
        }
    }
}

impl Clip<'_> {
    fn open(&self, xml: &mut String, clock: Clock, offset: u64) -> fmt::Result {
        write!(
            xml,
            "<asset-clip name=\"{}\" ref=\"r{}\"",
            escape(self.name),
            self.id
        )?;
        if self.lane != 0 {
            write!(xml, " lane=\"{}\"", self.lane)?;
        }
        writeln!(
            xml,
            " offset=\"{}\" start=\"{}\" duration=\"{}\" srcEnable=\"{}\">",
            clock.time(offset),
            clock.time(self.source),
            clock.time(self.duration),
            self.enable
        )?;
        if self.enable != "audio" {
            writeln!(xml, "<adjust-conform type=\"none\"/>")?;
        }
        Ok(())
    }
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[derive(Clone, Copy)]
struct Clock {
    num: u32,
    den: u32,
    sample_rate: u32,
}

impl Clock {
    fn fps(self) -> f64 {
        f64::from(self.num) / f64::from(self.den)
    }
    fn frame(self, value: u32) -> u64 {
        u64::from(value) * u64::from(self.den) * u64::from(self.sample_rate)
    }
    fn sample(self, value: u32) -> u64 {
        u64::from(value) * u64::from(self.num)
    }
    fn time(self, ticks: u64) -> Rational {
        Rational(ticks, u64::from(self.num) * u64::from(self.sample_rate))
    }
}

struct Rational(u64, u64);

impl fmt::Display for Rational {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (mut a, mut b) = (self.0, self.1);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        let (num, den) = (self.0 / a, self.1 / a);
        if den > u64::from(i32::MAX as u32) {
            return Err(fmt::Error);
        }
        if den == 1 {
            write!(out, "{num}s")
        } else {
            write!(out, "{num}/{den}s")
        }
    }
}
