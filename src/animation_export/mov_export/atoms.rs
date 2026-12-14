#[derive(Clone, Copy, Default)]
pub(super) struct Sample {
    pub(super) offset: u32,
    pub(super) size: u32,
}

pub(super) struct VideoTrack {
    pub(super) width: u16,
    pub(super) height: u16,
    pub(super) timescale: u32,
    pub(super) frame_ticks: u32,
    pub(super) samples: Vec<Sample>,
}

impl VideoTrack {
    fn duration(&self) -> u32 {
        self.frame_ticks * self.samples.len() as u32
    }
}

#[derive(Clone, Copy)]
pub(super) struct AudioTrack {
    pub(super) rate: u32,
    pub(super) frames: u32,
    pub(super) offset: u32,
}

pub(super) fn movie_atom(video: &VideoTrack, audio: Option<AudioTrack>) -> Vec<u8> {
    let (timescale, video_ticks, audio_ticks) = movie_timing(video, audio);
    let mut atom = Atoms::default();
    atom.boxed(b"moov", |out| {
        out.full(b"mvhd", 0, |out| {
            out.zeros(8); // creation and modification dates
            out.u32(timescale);
            out.u32(video_ticks.max(audio_ticks));
            out.u32(1 << 16); // preferred rate
            out.u16(1 << 8); // preferred volume
            out.zeros(10);
            out.identity_matrix();
            out.zeros(24);
            out.u32(if audio.is_some() { 3 } else { 2 }); // next track ID
        });
        out.boxed(b"trak", |out| {
            out.track_header(1, video_ticks, (video.width, video.height), false);
            out.boxed(b"mdia", |out| {
                out.media_header(video.timescale, video.duration(), b"vide", b"Video");
                out.boxed(b"minf", |out| {
                    out.full(b"vmhd", 1, |out| out.zeros(8)); // graphics mode and opcolor
                    out.data_reference();
                    out.boxed(b"stbl", |out| out.video_samples(video));
                });
            });
        });
        if let Some(audio) = audio {
            out.boxed(b"trak", |out| {
                out.track_header(2, audio_ticks, (0, 0), true);
                out.boxed(b"mdia", |out| {
                    out.media_header(audio.rate, audio.frames, b"soun", b"Sound");
                    out.boxed(b"minf", |out| {
                        out.full(b"smhd", 0, |out| out.zeros(4));
                        out.data_reference();
                        out.boxed(b"stbl", |out| out.audio_samples(audio));
                    });
                });
            });
        }
    });
    atom.0
}

fn movie_timing(video: &VideoTrack, audio: Option<AudioTrack>) -> (u32, u32, u32) {
    let Some(audio) = audio else {
        return (video.timescale, video.duration(), 0);
    };
    let mut a = video.timescale;
    let mut b = audio.rate;
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let common = u64::from(video.timescale / a) * u64::from(audio.rate);
    let video_ticks = u64::from(video.duration()) * (common / u64::from(video.timescale));
    let audio_ticks = u64::from(audio.frames) * (common / u64::from(audio.rate));
    if let (Ok(common), Ok(video_ticks), Ok(audio_ticks)) = (
        u32::try_from(common),
        u32::try_from(video_ticks),
        u32::try_from(audio_ticks),
    ) {
        return (common, video_ticks, audio_ticks);
    }

    // Keep video duration exact when the common clock exceeds 32-bit atoms.
    // The audio media clock still stores its exact PCM count independently.
    let audio_ticks = ((u64::from(audio.frames) * u64::from(video.timescale)
        + u64::from(audio.rate / 2))
        / u64::from(audio.rate)) as u32;
    (video.timescale, video.duration(), audio_ticks)
}

#[derive(Default)]
struct Atoms(Vec<u8>);

impl Atoms {
    fn boxed(&mut self, kind: &[u8; 4], body: impl FnOnce(&mut Self)) {
        let offset = self.0.len();
        self.u32(0);
        self.bytes(kind);
        body(self);
        let size = (self.0.len() - offset) as u32;
        self.0[offset..offset + 4].copy_from_slice(&size.to_be_bytes());
    }

    fn full(&mut self, kind: &[u8; 4], flags: u32, body: impl FnOnce(&mut Self)) {
        self.boxed(kind, |out| {
            out.u32(flags); // version zero
            body(out);
        });
    }

    fn bytes(&mut self, data: &[u8]) {
        self.0.extend_from_slice(data);
    }
    fn zeros(&mut self, count: usize) {
        self.0.resize(self.0.len() + count, 0);
    }
    fn u16(&mut self, value: u16) {
        self.bytes(&value.to_be_bytes());
    }
    fn u32(&mut self, value: u32) {
        self.bytes(&value.to_be_bytes());
    }

    fn identity_matrix(&mut self) {
        for value in [1 << 16, 0, 0, 0, 1 << 16, 0, 0, 0, 1 << 30] {
            self.u32(value);
        }
    }

    fn track_header(&mut self, id: u32, ticks: u32, (width, height): (u16, u16), audio: bool) {
        self.full(b"tkhd", 7, |out| {
            out.zeros(8);
            out.u32(id);
            out.u32(0);
            out.u32(ticks);
            out.zeros(12); // reserved, layer and alternate group
            out.u16(if audio { 0x0100 } else { 0 });
            out.u16(0);
            out.identity_matrix();
            out.u32(u32::from(width) << 16);
            out.u32(u32::from(height) << 16);
        });
    }

    fn media_header(&mut self, timescale: u32, ticks: u32, subtype: &[u8; 4], label: &[u8]) {
        self.full(b"mdhd", 0, |out| {
            out.zeros(8);
            out.u32(timescale);
            out.u32(ticks);
            out.zeros(4); // language and quality
        });
        self.handler(b"mhlr", subtype, label);
    }

    fn handler(&mut self, component: &[u8; 4], subtype: &[u8; 4], label: &[u8]) {
        self.full(b"hdlr", 0, |out| {
            out.bytes(component);
            out.bytes(subtype);
            out.zeros(12);
            out.bytes(&[label.len() as u8]);
            out.bytes(label);
        });
    }

    fn data_reference(&mut self) {
        self.handler(b"dhlr", b"alis", b"DataHandler");
        self.boxed(b"dinf", |out| {
            out.full(b"dref", 0, |out| {
                out.u32(1);
                out.full(b"alis", 1, |_| {}); // self-contained data reference
            });
        });
    }

    fn video_samples(&mut self, video: &VideoTrack) {
        self.full(b"stsd", 0, |out| {
            out.u32(1);
            out.boxed(b"jpeg", |out| {
                out.zeros(6);
                out.u16(1);
                out.zeros(16); // version, revision, vendor, quality
                out.u16(video.width);
                out.u16(video.height);
                out.u32(72 << 16);
                out.u32(72 << 16);
                out.u32(0); // data size
                out.u16(1); // images per sample
                let compressor = b"Motion JPEG";
                out.bytes(&[compressor.len() as u8]);
                out.bytes(compressor);
                out.zeros(31 - compressor.len());
                out.u16(24);
                out.u16(u16::MAX);
            });
        });
        let count = video.samples.len() as u32;
        self.sample_timing(count, video.frame_ticks, 1);
        self.full(b"stsz", 0, |out| {
            out.u32(0);
            out.u32(count);
            for sample in &video.samples {
                out.u32(sample.size);
            }
        });
        self.full(b"stco", 0, |out| {
            out.u32(count);
            for sample in &video.samples {
                out.u32(sample.offset);
            }
        });
    }

    fn audio_samples(&mut self, audio: AudioTrack) {
        self.full(b"stsd", 0, |out| {
            out.u32(1);
            out.boxed(b"sowt", |out| {
                out.zeros(6);
                out.u16(1);
                out.zeros(8); // version, revision and vendor
                out.u16(2);
                out.u16(16);
                out.zeros(4); // compression ID and packet size
                out.u32(audio.rate << 16);
            });
        });
        self.sample_timing(audio.frames, 1, audio.frames);
        self.full(b"stsz", 0, |out| {
            out.u32(4); // two i16 channels per sample
            out.u32(audio.frames);
        });
        self.full(b"stco", 0, |out| {
            out.u32(1);
            out.u32(audio.offset);
        });
    }

    fn sample_timing(&mut self, count: u32, ticks: u32, samples_per_chunk: u32) {
        self.full(b"stts", 0, |out| {
            out.u32(1);
            out.u32(count);
            out.u32(ticks);
        });
        self.full(b"stsc", 0, |out| {
            out.u32(1);
            out.u32(1);
            out.u32(samples_per_chunk);
            out.u32(1); // index of sample description
        });
    }
}
