//! Bounded reader for classic single-image DNG with uncompressed 16-bit strips.

#[path = "dng/color.rs"]
mod color;
#[path = "dng/tiff.rs"]
mod tiff;

use tiff::{Directory, Endian, section};

const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_DIMENSION: u32 = 16_384;
const MAX_PIXELS: u64 = 9_000_000;

enum Layout {
    LinearRgb,
    Bayer([u8; 4]),
}

impl Layout {
    fn samples(&self) -> usize {
        match self {
            Self::LinearRgb => 3,
            Self::Bayer(_) => 1,
        }
    }
}

struct Image<'a> {
    width: u32,
    height: u32,
    rows_per_strip: u32,
    strips: Vec<&'a [u8]>,
    endian: Endian,
    layout: Layout,
    black: Vec<f64>,
    white: Vec<f64>,
    to_srgb: [[f64; 3]; 3],
}

pub(crate) fn inspect(bytes: &[u8]) -> Result<(u32, u32), String> {
    let image = Image::read(bytes)?;
    Ok((image.width, image.height))
}

pub(crate) fn develop(
    bytes: &[u8],
    exposure: f64,
    temperature: u32,
    tint: f64,
) -> Result<Vec<u8>, String> {
    develop_local(
        bytes,
        exposure,
        temperature,
        tint,
        &super::LocalExposure::default(),
        None,
    )
}

pub(crate) fn develop_local(
    bytes: &[u8],
    exposure: f64,
    temperature: u32,
    tint: f64,
    local: &super::LocalExposure,
    tone: Option<&super::ToneLut>,
) -> Result<Vec<u8>, String> {
    let gains = color::controls(exposure, temperature, tint)?;
    let image = Image::read(bytes)?;
    let mut output = Vec::with_capacity(image.width as usize * image.height as usize * 4);
    for y in 0..image.height {
        for x in 0..image.width {
            let linear = color::apply(image.to_srgb, image.pixel(x, y));
            let [gain, saturation, shadows] = local.at(x, y);
            let channels = std::array::from_fn(|i| linear[i] * gains[i] * gain);
            output.extend(finish_color(channels, saturation, shadows, tone));
            output.push(255);
        }
    }
    Ok(output)
}

pub(crate) fn adjust_rgba(
    rgba: &mut [u8],
    exposure: f64,
    temperature: u32,
    tint: f64,
) -> Result<(), String> {
    let gains = color::controls(exposure, temperature, tint)?;
    if !rgba.len().is_multiple_of(4) || (rgba.len() / 4) as u64 > MAX_PIXELS {
        return Err("Expected bounded RGBA8 pixels".into());
    }
    if gains == [1.0; 3] {
        return Ok(());
    }
    let lookup = gains.map(|gain| {
        std::array::from_fn::<_, 256, _>(|i| color::srgb_encode(color::srgb_decode(i as u8) * gain))
    });
    for pixel in rgba.chunks_exact_mut(4) {
        for channel in 0..3 {
            pixel[channel] = lookup[channel][usize::from(pixel[channel])];
        }
    }
    Ok(())
}

pub(crate) fn adjust_rgba_local(
    rgba: &mut [u8],
    dimensions: (u32, u32),
    exposure: f64,
    temperature: u32,
    tint: f64,
    local: &super::LocalExposure,
    tone: Option<&super::ToneLut>,
) -> Result<(), String> {
    if local.is_empty() && tone.is_none() {
        return adjust_rgba(rgba, exposure, temperature, tint);
    }
    let (width, height) = dimensions;
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0 || pixels > MAX_PIXELS || pixels * 4 != rgba.len() as u64 {
        return Err("Expected bounded RGBA8 pixels".into());
    }
    let gains = color::controls(exposure, temperature, tint)?;
    let lookup = std::array::from_fn::<_, 256, _>(|i| color::srgb_decode(i as u8));
    for (i, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        let i = i as u32;
        let [gain, saturation, shadows] = local.at(i % width, i / width);
        if gain == 1.0 && gains == [1.0; 3] && saturation == 0.0 && shadows == 0.0 && tone.is_none()
        {
            continue;
        }
        let channels = std::array::from_fn(|channel| {
            lookup[usize::from(pixel[channel])] * gains[channel] * gain
        });
        pixel[..3].copy_from_slice(&finish_color(channels, saturation, shadows, tone));
    }
    Ok(())
}

pub(crate) fn corner_light(rgba: &mut [u8], width: u32, height: u32, amount: f64) {
    let [cx, cy] = [f64::from(width) / 2.0, f64::from(height) / 2.0];
    let rate = (1.5 * amount / 100.0) / (cx * cx + cy * cy).powi(2);
    let linear = std::array::from_fn::<_, 256, _>(|i| color::srgb_decode(i as u8));
    for (i, pixel) in rgba.chunks_exact_mut(4).enumerate() {
        if pixel[3] == 0 {
            continue;
        }
        let x = (i as u32) % width;
        let y = (i as u32) / width;
        let [dx, dy] = [f64::from(x) + 0.5 - cx, f64::from(y) + 0.5 - cy];
        let strength = rate * (dx * dx + dy * dy).powi(2);
        let gain = strength.exp2();
        for channel in &mut pixel[..3] {
            *channel = color::srgb_encode(linear[usize::from(*channel)] * gain);
        }
    }
}

fn finish_color(
    linear: [f64; 3],
    saturation: f64,
    shadows: f64,
    tone: Option<&super::ToneLut>,
) -> [u8; 3] {
    if saturation == 0.0 && shadows == 0.0 && tone.is_none() {
        return linear.map(color::srgb_encode);
    }
    let rgb = linear.map(color::srgb_unit);
    let luma = (0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]).clamp(0.0, 1.0);
    // Shadows taper smoothly toward highlights and leave both endpoints fixed.
    let shadow_luma = (luma + shadows * luma * (1.0 - luma).powi(5)).clamp(0.0, 1.0);
    let target = tone.map_or(shadow_luma, |curve| curve.apply(shadow_luma));
    let chroma = rgb.map(|value| value - luma);
    // Scale the entire chroma vector to fit the output gamut without changing hue.
    let gain = chroma.iter().fold(1.0 + saturation, |scale, &value| {
        if value > 0.0 {
            scale.min((1.0 - target) / value)
        } else if value < 0.0 {
            scale.min(-target / value)
        } else {
            scale
        }
    });
    chroma.map(|value| ((target + gain * value).clamp(0.0, 1.0) * 255.0).round() as u8)
}

impl<'a> Image<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self, String> {
        if bytes.len() > MAX_BYTES {
            return Err("DNG input exceeds 16 MiB".into());
        }
        let ifd = Directory::read(bytes)?;
        let version = ifd.required(50706)?.bytes(4)?;
        if version[0] != 1 || version[1] > 7 {
            return Err("Unsupported DNG version".into());
        }
        if let Some(backward) = ifd.field(50707) {
            let version = backward.bytes(4)?;
            if version[0] != 1 || version[1] > 4 {
                return Err("Unsupported DNG backward-compatible version".into());
            }
        }

        // Reject metadata that would alter the expected raw geometry or color.
        ifd.require_tags_absent(&[
            322, 323, 324, 325, 330, 338, 34675, 50712, 50715, 50716, 50722, 50724, 50725, 50726,
            50729, 50779, 50830, 50964, 50965, 50974, 50975, 51008, 51009, 51022, 51125, 52531,
            52532, 52533,
        ])?;
        for (tag, expected) in [
            (254, 0), // NewSubfileType
            (259, 1), // Compression
            (266, 1), // FillOrder
            (274, 1), // Orientation
            (284, 1), // PlanarConfiguration
            (317, 1), // Predictor
        ] {
            if ifd.scalar(tag, Some(expected))? != expected {
                return Err(format!("Unsupported DNG TIFF tag {tag} value"));
            }
        }

        let width = ifd.scalar(256, None)?;
        let height = ifd.scalar(257, None)?;
        if !(2..=MAX_DIMENSION).contains(&width)
            || !(2..=MAX_DIMENSION).contains(&height)
            || u64::from(width) * u64::from(height) > MAX_PIXELS
        {
            return Err(
                "DNG dimensions exceed 16384 per side or 9 million pixels, or are below 2×2".into(),
            );
        }
        check_geometry(&ifd, width, height)?;
        let layout = read_layout(&ifd)?;
        let samples = layout.samples();
        if ifd.scalar(277, Some(1))? as usize != samples
            || ifd
                .required(258)?
                .shorts(samples)?
                .iter()
                .any(|&bits| bits != 16)
        {
            return Err("DNG requires unsigned chunky 16-bit samples".into());
        }
        if let Some(format) = ifd.field(339)
            && format.shorts(samples)?.iter().any(|&kind| kind != 1)
        {
            return Err("DNG requires unsigned samples".into());
        }

        let rows_per_strip = ifd.scalar(278, Some(height))?;
        if rows_per_strip == 0 {
            return Err("Invalid DNG strip height".into());
        }
        let count = height.div_ceil(rows_per_strip) as usize;
        let starts = ifd.required(273)?.unsigned(count)?;
        let lengths = ifd.required(279)?.unsigned(count)?;
        let mut strips = Vec::with_capacity(count);
        for (index, (&start, length)) in starts.iter().zip(lengths).enumerate() {
            let rows = (height - index as u32 * rows_per_strip).min(rows_per_strip);
            let expected = rows as usize * width as usize * samples * 2;
            if length as usize != expected {
                return Err("Unexpected DNG strip size".into());
            }
            strips.push(section(bytes, start as usize, expected)?);
        }
        ifd.verify_strip_ranges(&strips, &starts)?;
        let (black, white) = levels(&ifd, &layout)?;
        let matrix = ifd
            .required(50721)?
            .numbers(9, &[10])?
            .try_into()
            .expect("nine matrix coefficients");
        let neutral = ifd
            .required(50728)?
            .numbers(3, &[3, 4, 5])?
            .try_into()
            .expect("three neutral coefficients");
        let to_srgb = color::camera_to_srgb(matrix, neutral)?;
        Ok(Self {
            width,
            height,
            rows_per_strip,
            strips,
            endian: ifd.endian,
            layout,
            black,
            white,
            to_srgb,
        })
    }

    fn sample(&self, x: u32, y: u32, channel: usize) -> f64 {
        let samples = self.layout.samples();
        let row = y % self.rows_per_strip;
        let strip = self.strips[(y / self.rows_per_strip) as usize];
        let offset = ((row as usize * self.width as usize + x as usize) * samples + channel) * 2;
        let value = f64::from(self.endian.short(&strip[offset..offset + 2]));
        let black = self.black[if self.black.len() == 4 {
            site(x, y)
        } else {
            channel
        }];
        let white = self.white[channel];
        ((value - black) / (white - black)).clamp(0.0, 1.0)
    }

    fn pixel(&self, x: u32, y: u32) -> [f64; 3] {
        match self.layout {
            Layout::LinearRgb => std::array::from_fn(|channel| self.sample(x, y, channel)),
            Layout::Bayer(pattern) => {
                let known = pattern[site(x, y)] as usize;
                let mut sum = [0.0; 3];
                let mut count = [0_u8; 3];
                for y in y.saturating_sub(1)..=(y + 1).min(self.height - 1) {
                    for x in x.saturating_sub(1)..=(x + 1).min(self.width - 1) {
                        let channel = pattern[site(x, y)] as usize;
                        if channel != known {
                            sum[channel] += self.sample(x, y, 0);
                            count[channel] += 1;
                        }
                    }
                }
                sum[known] = self.sample(x, y, 0);
                count[known] = 1;
                std::array::from_fn(|channel| sum[channel] / f64::from(count[channel]))
            }
        }
    }
}

fn site(x: u32, y: u32) -> usize {
    ((y % 2) * 2 + x % 2) as usize
}

fn check_geometry(ifd: &Directory<'_>, width: u32, height: u32) -> Result<(), String> {
    for (tag, expected, kinds) in [
        (50718, vec![1.0, 1.0], &[5][..]),       // DefaultScale
        (50719, vec![0.0, 0.0], &[3, 4, 5][..]), // DefaultCropOrigin
        (
            50720,
            vec![f64::from(width), f64::from(height)],
            &[3, 4, 5][..],
        ), // DefaultCropSize
        (50730, vec![0.0], &[10][..]),           // BaselineExposure
        (
            50829,
            vec![0.0, 0.0, f64::from(height), f64::from(width)],
            &[3, 4][..],
        ), // ActiveArea
    ] {
        if let Some(field) = ifd.field(tag)
            && field.numbers(expected.len(), kinds)? != expected
        {
            return Err(format!(
                "DNG cropping, nondefault scale or baseline exposure is unsupported (tag {tag})"
            ));
        }
    }
    for (tag, expected) in [
        (50723, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0][..]),
        (50727, &[1.0, 1.0, 1.0][..]),
    ] {
        if let Some(field) = ifd.field(tag)
            && field.numbers(expected.len(), &[5, 10])? != expected
        {
            return Err(format!(
                "Nondefault DNG camera calibration or analog balance (tag {tag})"
            ));
        }
    }
    Ok(())
}

fn read_layout(ifd: &Directory<'_>) -> Result<Layout, String> {
    match ifd.scalar(262, None)? {
        34892 => {
            ifd.require_tags_absent(&[33421, 33422, 50710, 50711])?;
            Ok(Layout::LinearRgb)
        }
        32803 => {
            if ifd.required(33421)?.shorts(2)? != [2, 2]
                || ifd.scalar(50711, Some(1))? != 1
                || ifd
                    .field(50710)
                    .map(|field| field.bytes(3))
                    .transpose()?
                    .is_some_and(|colors| colors != [0, 1, 2])
            {
                return Err("Unsupported DNG color filter geometry".into());
            }
            let pattern = ifd.required(33422)?.bytes(4)?;
            if !matches!(
                pattern,
                [0, 1, 1, 2] | [2, 1, 1, 0] | [1, 0, 2, 1] | [1, 2, 0, 1]
            ) {
                return Err("DNG requires one of the four RGB Bayer patterns".into());
            }
            Ok(Layout::Bayer(
                pattern.try_into().expect("four Bayer entries"),
            ))
        }
        _ => Err("DNG requires uncompressed linear RGB or Bayer CFA pixels".into()),
    }
}

fn levels(ifd: &Directory<'_>, layout: &Layout) -> Result<(Vec<f64>, Vec<f64>), String> {
    let samples = layout.samples();
    let black_count = match ifd
        .field(50713)
        .map(|field| field.shorts(2))
        .transpose()?
        .as_deref()
    {
        None | Some([1, 1]) => samples,
        Some([2, 2]) if matches!(layout, Layout::Bayer(_)) => 4,
        _ => return Err("Unsupported DNG black level repeat dimensions".into()),
    };
    let black = ifd
        .field(50714)
        .map(|field| field.numbers(black_count, &[3, 4, 5]))
        .transpose()?
        .unwrap_or_else(|| vec![0.0; black_count]);
    let white = ifd
        .field(50717)
        .map(|field| field.numbers(samples, &[3, 4]))
        .transpose()?
        .unwrap_or_else(|| vec![65535.0; samples]);
    for (index, &value) in black.iter().enumerate() {
        let white = white[index % samples];
        if !(0.0 <= value && value < white && white <= 65535.0) {
            return Err("Invalid DNG black or white level".into());
        }
    }
    Ok((black, white))
}

#[cfg(test)]
#[path = "dng/tests.rs"]
mod tests;
