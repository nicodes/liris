use rusty_flac::StreamInfo;

use super::{SAMPLE_RATE_ERROR, codec};

const MAX_METADATA_BLOCKS: usize = 128;

pub(super) fn stream(bytes: &[u8]) -> Result<(StreamInfo, &[u8]), String> {
    let mut bytes = bytes
        .strip_prefix(b"fLaC")
        .ok_or("expected native fLaC audio")?;
    let mut info = None;
    for index in 0..MAX_METADATA_BLOCKS {
        let [flags, a, b, c] = take(&mut bytes, 4)?.try_into().expect("metadata header");
        let kind = flags & 0x7f;
        let payload = take(&mut bytes, u32::from_be_bytes([0, a, b, c]) as usize)?;
        if index == 0 {
            if kind != 0 || payload.len() != 34 {
                return Err("FLAC requires a single 34-byte STREAMINFO first".into());
            }
            let stream = StreamInfo::parse(payload).map_err(codec)?;
            if !(16..=65535).contains(&stream.min_block_size)
                || !(stream.min_block_size..=65535).contains(&stream.max_block_size)
                || (stream.min_frame_size != 0
                    && stream.max_frame_size != 0
                    && stream.min_frame_size > stream.max_frame_size)
            {
                return Err("invalid FLAC STREAMINFO block or frame size".into());
            }
            info = Some(stream);
        } else if matches!(kind, 0 | 127) {
            return Err("invalid or duplicate FLAC metadata block".into());
        }
        if flags & 0x80 != 0 {
            return Ok((info.expect("first metadata parsed"), bytes));
        }
    }
    Err("FLAC exceeds the metadata block limit".into())
}

fn take<'a>(data: &mut &'a [u8], size: usize) -> Result<&'a [u8], String> {
    let (head, tail) = data
        .split_at_checked(size)
        .ok_or("truncated FLAC metadata or frame header")?;
    *data = tail;
    Ok(head)
}

fn number(bytes: &mut &[u8]) -> Result<u64, String> {
    let lead = take(bytes, 1)?[0];
    if lead < 0x80 {
        return Ok(u64::from(lead));
    }
    let count = lead.leading_ones();
    if !(2..=7).contains(&count) {
        return Err("invalid FLAC frame or sample number".into());
    }
    let mut value = u64::from(lead & (0x7f >> count));
    for &continuation in take(bytes, count as usize - 1)? {
        if continuation & 0xc0 != 0x80 {
            return Err("invalid FLAC frame or sample number".into());
        }
        value = (value << 6) | u64::from(continuation & 63);
    }
    let minimum = [0x80, 0x800, 0x1_0000, 0x20_0000, 0x400_0000, 0x8000_0000][count as usize - 2];
    if value < minimum {
        return Err("overlong FLAC frame or sample number".into());
    }
    Ok(value)
}

#[derive(Clone, Copy)]
pub(super) struct FrameHeader {
    pub(super) samples: usize,
    variable: bool,
    number: u64,
}

impl FrameHeader {
    pub(super) fn parse(mut bytes: &[u8], info: &StreamInfo) -> Result<Self, String> {
        let [a, b, c, d] = take(&mut bytes, 4)?
            .try_into()
            .expect("frame header prefix");
        if a != 0xff || !matches!(b, 0xf8 | 0xf9) || d & 1 != 0 {
            return Err("invalid FLAC frame sync or reserved bit".into());
        }
        let variable = b & 1 == 1;
        let number = number(&mut bytes)?;
        if !variable && number >= 1 << 31 {
            return Err("FLAC fixed frame number is out of range".into());
        }
        let block = c >> 4;
        let samples = match block {
            0 => return Err("invalid FLAC frame block size".into()),
            1 => 192,
            2..=5 => 576 << (block - 2),
            6 => usize::from(take(&mut bytes, 1)?[0]) + 1,
            7 => usize::from(u16::from_be_bytes(take(&mut bytes, 2)?.try_into().unwrap())) + 1,
            _ => 256 << (block - 8),
        };
        let rate = match c & 15 {
            0 => info.sample_rate,
            9 => 44_100,
            10 => 48_000,
            12 => u32::from(take(&mut bytes, 1)?[0]) * 1000,
            13 => u32::from(u16::from_be_bytes(take(&mut bytes, 2)?.try_into().unwrap())),
            14 => u32::from(u16::from_be_bytes(take(&mut bytes, 2)?.try_into().unwrap())) * 10,
            _ => return Err(SAMPLE_RATE_ERROR.into()),
        };
        let bits = match (d >> 1) & 7 {
            0 => info.bits_per_sample,
            4 => 16,
            6 => 24,
            _ => return Err("invalid FLAC frame bit depth".into()),
        };
        let channels = match d >> 4 {
            0 => 1,
            1 | 8..=10 => 2,
            _ => return Err("invalid FLAC frame channel assignment".into()),
        };
        if rate != info.sample_rate || bits != info.bits_per_sample || channels != info.channels {
            return Err(
                "FLAC frame sample rate, bit depth or channels disagree with STREAMINFO".into(),
            );
        }
        if samples > info.max_block_size as usize {
            return Err("FLAC frame exceeds STREAMINFO block size".into());
        }
        Ok(Self {
            samples,
            variable,
            number,
        })
    }
}

#[derive(Default)]
pub(super) struct FrameClock {
    frames: u64,
    samples: usize,
    variable: Option<bool>,
}

impl FrameClock {
    pub(super) fn start(&self, frame: FrameHeader, info: &StreamInfo) -> Result<usize, String> {
        let number = if frame.variable {
            self.samples as u64
        } else {
            self.frames
        };
        if frame.number != number
            || self
                .variable
                .is_some_and(|previous| previous != frame.variable)
        {
            return Err("FLAC frames are out of order or use mixed blocking strategies".into());
        }
        let next = self
            .samples
            .checked_add(frame.samples)
            .ok_or("FLAC sample count overflow")?;
        if info.total_samples != 0 && next as u64 > info.total_samples {
            return Err("FLAC frames exceed the declared sample count".into());
        }
        Ok(next)
    }

    pub(super) fn finish(
        &mut self,
        frame: FrameHeader,
        info: &StreamInfo,
        has_more: bool,
    ) -> Result<(), String> {
        // The final frame may be shorter than the nominal minimum.
        if has_more
            && (frame.samples < info.min_block_size as usize
                || (!frame.variable && frame.samples != info.max_block_size as usize))
        {
            return Err("FLAC frame block size changed before the final frame".into());
        }
        self.samples += frame.samples;
        self.frames += 1;
        self.variable = Some(frame.variable);
        Ok(())
    }

    pub(super) fn samples(&self) -> usize {
        self.samples
    }
}
