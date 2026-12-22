use serde::Deserialize;

use super::{Document, MAX_RASTER_EDIT_PIXELS, decode_rgba, encode_image};

pub(crate) const MAX_BRUSH_POINTS: usize = 8192;
const MAX_DABS: usize = 65_536;
const MIN_STEP: f64 = 0.25;

#[derive(Clone, Copy, Deserialize)]
#[serde(untagged)]
pub(super) enum BrushPoint {
    Position([f64; 2]),
    WithPressure([f64; 3]),
}

impl BrushPoint {
    pub(super) fn coordinates(self) -> [f64; 3] {
        match self {
            Self::Position([x, y]) => [x, y, 1.0],
            Self::WithPressure(point) => point,
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Mode {
    #[default]
    Normal,
    Erase,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Pressure {
    #[default]
    None,
    Size,
    Opacity,
    Both,
}

#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct DabSettings {
    size: f64,
    hardness: f64,
    pub(super) opacity: f64,
    flow: f64,
    spacing: f64,
    pressure: Pressure,
}

impl Default for DabSettings {
    fn default() -> Self {
        Self {
            size: 20.0,
            hardness: 1.0,
            opacity: 1.0,
            flow: 1.0,
            spacing: 0.1,
            pressure: Pressure::None,
        }
    }
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum PaintTarget {
    #[default]
    Pixels,
    Mask,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stroke {
    pub(crate) id: String,
    points: Vec<BrushPoint>,
    #[serde(default = "default_color")]
    color: String,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    target: PaintTarget,
    #[serde(flatten)]
    settings: DabSettings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TextureStroke {
    pub(crate) material: String,
    pub(crate) tile: u32,
    #[serde(default, deserialize_with = "crate::present")]
    pub(crate) layer: Option<String>,
    points: Vec<BrushPoint>,
    #[serde(default = "default_color")]
    color: String,
    #[serde(default)]
    mode: Mode,
    #[serde(flatten)]
    settings: DabSettings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TextureMaskStroke {
    pub(crate) material: String,
    pub(crate) tile: u32,
    pub(crate) layer: String,
    points: Vec<BrushPoint>,
    #[serde(default = "default_mask_value")]
    value: f64,
    #[serde(default)]
    mode: Mode,
    #[serde(flatten)]
    settings: DabSettings,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TextureChannelStroke {
    pub(crate) material: String,
    pub(crate) tile: u32,
    pub(crate) layer: String,
    pub(crate) channel: crate::sculpt::texture::Channel,
    points: Vec<BrushPoint>,
    #[serde(default, deserialize_with = "crate::present")]
    value: Option<f64>,
    #[serde(default)]
    mode: Mode,
    #[serde(flatten)]
    settings: DabSettings,
}

impl TextureChannelStroke {
    pub(crate) fn erases(&self) -> bool {
        matches!(self.mode, Mode::Erase)
    }

    pub(crate) fn deposits(
        &self,
        size: (u32, u32),
        work: &mut u64,
    ) -> Result<Option<MaskDeposit>, String> {
        let value = self
            .value
            .or_else(|| self.erases().then_some(0.0))
            .ok_or("paint_texture_channel requires a value")?;
        sculpt_deposit(&self.points, &self.settings, self.mode, value, size, work)
    }
}

fn default_mask_value() -> f64 {
    1.0
}

pub(crate) struct MaskDeposit {
    pub(crate) coverage: Vec<f32>,
    pub(crate) opacity: f64,
    pub(crate) value: f64,
    pub(crate) erase: bool,
}

impl TextureMaskStroke {
    pub(crate) fn deposits(
        &self,
        size: (u32, u32),
        work: &mut u64,
    ) -> Result<Option<MaskDeposit>, String> {
        sculpt_deposit(
            &self.points,
            &self.settings,
            self.mode,
            self.value,
            size,
            work,
        )
    }
}

fn sculpt_deposit(
    points: &[BrushPoint],
    settings: &DabSettings,
    mode: Mode,
    value: f64,
    size: (u32, u32),
    work: &mut u64,
) -> Result<Option<MaskDeposit>, String> {
    if !(0.0..=1.0).contains(&value) {
        return Err("texture brush value must be between 0 and 1".into());
    }
    settings.validate()?;
    let profile = BrushProfile::Sculpt;
    let dabs = settings.dabs_with_profile(points, profile, 0.0)?;
    let coverage =
        settings.mask_with_profile(dabs, size.0 as usize, size.1 as usize, 0, profile, work)?;
    Ok(coverage.map(|coverage| MaskDeposit {
        coverage,
        opacity: settings.opacity,
        value,
        erase: matches!(mode, Mode::Erase),
    }))
}

impl TextureStroke {
    pub(crate) fn painted_image(
        &self,
        image: &super::Image,
        processed_pixels: &mut u64,
    ) -> Result<Option<super::Image>, String> {
        let Some(paint) = prepare_paint(
            &self.points,
            &self.settings,
            &self.color,
            (image.width, image.height),
            BrushProfile::Sculpt,
            processed_pixels,
        )?
        else {
            return Ok(None);
        };
        let mut rgba = super::decode_texture_png(&image.png)?;
        let changed = composite(
            &mut rgba,
            &paint.coverage,
            paint.color,
            self.settings.opacity,
            self.mode,
            BrushProfile::Sculpt,
        );
        drop(paint);
        if changed {
            return encode_image(image.width, image.height, rgba).map(Some);
        }
        Ok(None)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Dab {
    x: f64,
    y: f64,
    radius: f64,
    opacity: f64,
}

impl DabSettings {
    pub(super) fn diameter(&self) -> f64 {
        self.size
    }

    pub(super) fn dab_radius(&self, point: BrushPoint) -> f64 {
        self.dab(point.coordinates()).radius
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if !(0.5..=5000.0).contains(&self.size) {
            return Err("brush size must be between 0.5 and 5000 pixels".into());
        }
        if !(0.0..=10.0).contains(&self.spacing) {
            return Err("brush spacing must be between 0 and 10 brush diameters".into());
        }
        for (value, name) in [
            (self.hardness, "hardness"),
            (self.flow, "flow"),
            (self.opacity, "opacity"),
        ] {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("brush {name} must be between 0 and 1"));
            }
        }
        Ok(())
    }

    fn dab(&self, [x, y, pressure]: [f64; 3]) -> Dab {
        let radius = self.size
            * 0.5
            * if matches!(self.pressure, Pressure::Size | Pressure::Both) {
                pressure
            } else {
                1.0
            };
        let opacity = if matches!(self.pressure, Pressure::Opacity | Pressure::Both) {
            pressure
        } else {
            1.0
        };
        Dab {
            x,
            y,
            radius,
            opacity,
        }
    }

    fn step(&self, radius: f64) -> f64 {
        (2.0 * radius * self.spacing).max(MIN_STEP)
    }
}

impl DabSettings {
    pub(super) fn dabs(&self, points: &[BrushPoint], smoothing: f64) -> Result<Vec<Dab>, String> {
        self.dabs_with_profile(points, BrushProfile::Photo, smoothing)
    }

    fn dabs_with_profile(
        &self,
        points: &[BrushPoint],
        profile: BrushProfile,
        smoothing: f64,
    ) -> Result<Vec<Dab>, String> {
        if points.is_empty() || points.len() > MAX_BRUSH_POINTS {
            return Err(format!(
                "a brush stroke requires 1 to {MAX_BRUSH_POINTS} points"
            ));
        }
        let mut points: Vec<_> = points.iter().map(|point| point.coordinates()).collect();
        for &[x, y, pressure] in &points {
            if !x.is_finite() || !y.is_finite() || !(0.0..=1.0).contains(&pressure) {
                return Err(
                    "brush points require finite coordinates and pressure between 0 and 1".into(),
                );
            }
        }
        let step = self.step(self.size * 0.5);
        let length: f64 = points
            .windows(2)
            .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
            .sum();
        if !length.is_finite() || length > step * MAX_DABS as f64 {
            return Err(format!("brush path exceeds the {MAX_DABS} dab work limit"));
        }
        if !(0.0..=100.0).contains(&smoothing) {
            return Err("stroke smoothing must be between 0 and 100 percent".into());
        }
        if smoothing > 0.0 {
            // Keep duplicate samples because each one advances the filter again.
            let follow = 1.0 - smoothing.min(95.0) / 100.0;
            let mut previous = points[0];
            for point in &mut points[1..] {
                for axis in 0..2 {
                    point[axis] = previous[axis] + follow * (point[axis] - previous[axis]);
                }
                previous = *point;
            }
        }
        let mut dabs = Vec::with_capacity(((length / step).ceil() as usize).max(1));
        let initial = self.dab(points[0]);
        dabs.push(initial);
        let advance = |along: f64, radius: f64| match profile {
            BrushProfile::Photo => along + self.step(radius),
            BrushProfile::Sculpt => {
                let step = (2.0 * radius as f32 * self.spacing as f32).max(MIN_STEP as f32);
                f64::from(along as f32 + step)
            }
        };
        let mut remaining = advance(0.0, initial.radius);
        for pair in points.windows(2) {
            let [a, b] = [pair[0], pair[1]];
            let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
            let length = dx.hypot(dy);
            if length == 0.0 {
                continue;
            }
            let mut along = remaining;
            // The segment end belongs to the next segment, if there is one.
            while along < length - (length * 1e-12).max(1e-12) {
                if dabs.len() >= MAX_DABS {
                    return Err(format!("brush path exceeds the {MAX_DABS} dab work limit"));
                }
                let t = along / length;
                let dab = self.dab([
                    dx.mul_add(t, a[0]),
                    dy.mul_add(t, a[1]),
                    (b[2] - a[2]).mul_add(t, a[2]).clamp(0.0, 1.0),
                ]);
                dabs.push(dab);
                let next = advance(along, dab.radius);
                if next <= along {
                    return Err("brush spacing is below the stroke's coordinate precision".into());
                }
                along = next;
            }
            let carry = (along - length).max(0.0);
            remaining = match profile {
                BrushProfile::Photo => carry,
                BrushProfile::Sculpt => f64::from(carry as f32),
            };
        }
        Ok(dabs)
    }
}

#[derive(Clone, Copy)]
enum BrushProfile {
    Photo,
    Sculpt,
}

#[derive(Clone, Copy)]
struct Kernel {
    profile: BrushProfile,
    core: f64,
    inverse_sigma: f64,
    reach: f64,
    peak: f64,
}

impl Kernel {
    fn new(radius: f64, hardness: f64) -> Self {
        // A subpixel dab spreads its coverage rather than depositing a fully
        // opaque pixel whenever it lands precisely on a sample center.
        let sample_radius = radius.max(0.65);
        let peak = (radius / sample_radius).powi(2);
        let radius = sample_radius;
        // Radial feather curves expressed as fractions of the brush radius.
        // Interpolate the measured response between hardness settings.
        const PROFILES: [(f64, f64); 9] = [
            (0.007, 0.653),
            (0.180, 0.551),
            (0.344, 0.463),
            (0.493, 0.375),
            (0.632, 0.286),
            (0.722, 0.224),
            (0.811, 0.168),
            (0.878, 0.118),
            (1.000, 0.000),
        ];
        let index = (hardness * 8.0).floor().min(7.0) as usize;
        let t = hardness * 8.0 - index as f64;
        let (a, b) = (PROFILES[index], PROFILES[index + 1]);
        let floor = (radius * 0.19 + 0.43).min(1.18).min(radius * 0.62);
        let tiny = (4.0 - radius).max(0.0) * radius.min(1.0) * (1.0 - 1.6 * hardness).max(0.0);
        let core = (((b.0 - a.0).mul_add(t, a.0)) * radius - 0.075 * tiny).min(radius - floor);
        let sigma = (((b.1 - a.1).mul_add(t, a.1)) * radius + 0.065 * tiny).max(floor);
        let correction =
            ((4.0 - radius) * 2.0).clamp(0.0, 1.0) * ((0.625 - hardness) * 32.0).clamp(0.0, 1.0);
        let (core, peak) = if correction > 0.0 {
            let target = coverage_fraction(index, t) * radius * radius;
            let sigma_squared = sigma * sigma;
            // The integral over a flat core and a Gaussian rim is
            // π(core² + √π core σ + σ²). Solve for a smaller core when
            // the antialiasing floor makes a tiny feather too broad.
            let extra = (target - sigma_squared).max(0.0);
            let linear = std::f64::consts::PI.sqrt() * sigma;
            let corrected_core = 2.0 * extra / (linear.hypot(2.0 * extra.sqrt()) + linear);
            let corrected_peak = (target / sigma_squared).min(1.0);
            (
                (corrected_core - core).mul_add(correction, core),
                ((corrected_peak - 1.0).mul_add(correction, 1.0)) * peak,
            )
        } else {
            (core, peak)
        };
        Self {
            profile: BrushProfile::Photo,
            core,
            inverse_sigma: sigma.recip(),
            reach: core + 3.1 * sigma,
            peak,
        }
    }

    fn sculpt(radius: f64, hardness: f64) -> Self {
        let core = radius * hardness.min(0.999);
        Self {
            profile: BrushProfile::Sculpt,
            core,
            inverse_sigma: (radius - core).recip(),
            reach: radius,
            peak: 1.0,
        }
    }

    fn alpha(self, distance: f64) -> f64 {
        if matches!(self.profile, BrushProfile::Sculpt) {
            if distance >= self.reach {
                return 0.0;
            }
            if distance <= self.core {
                return 1.0;
            }
            let t = ((distance - self.core) * self.inverse_sigma).clamp(0.0, 1.0);
            return 1.0 - t * t * (3.0 - 2.0 * t);
        }
        if distance <= self.core {
            return self.peak.min(1.0);
        }
        let feather = (distance - self.core) * self.inverse_sigma;
        if feather >= 3.1 {
            0.0
        } else {
            (self.peak * (-feather * feather).exp()).min(1.0)
        }
    }

    fn stabilize_subpixel(self, dab: Dab, hardness: f64) -> Self {
        let correction = ((1.5 - dab.radius) * 2.0).clamp(0.0, 1.0);
        if matches!(self.profile, BrushProfile::Sculpt) || correction == 0.0 || self.peak == 0.0 {
            return self;
        }
        let t = hardness * 8.0;
        let index = (t as usize).min(7);
        let target = std::f64::consts::PI
            * dab.radius
            * dab.radius
            * coverage_fraction(index, t - index as f64);
        // Sum the stamp over its fractional sample grid before clipping. A
        // stroke at a canvas edge must not inherit the off-canvas coverage.
        let (x, y) = (dab.x.rem_euclid(1.0), dab.y.rem_euclid(1.0));
        let extent = self.reach.ceil() as i32 + 1;
        let mut sampled = 0.0;
        for row in -extent..=extent {
            for column in -extent..=extent {
                let dx = f64::from(column) + 0.5 - x;
                let dy = f64::from(row) + 0.5 - y;
                sampled += self.alpha((dx * dx + dy * dy).sqrt());
            }
        }
        if sampled == 0.0 {
            return self;
        }
        let gain = (target / sampled - 1.0).mul_add(correction, 1.0);
        Self {
            peak: self.peak * gain,
            ..self
        }
    }

    fn scan_work(self, dab: Dab) -> u64 {
        if matches!(self.profile, BrushProfile::Sculpt) || dab.radius >= 1.5 || self.peak == 0.0 {
            0
        } else {
            (2 * (self.reach.ceil() as u64 + 1) + 1).pow(2)
        }
    }
}

fn coverage_fraction(index: usize, t: f64) -> f64 {
    const COVERAGE: [f64; 9] = [
        0.434, 0.512, 0.615, 0.710, 0.819, 0.949, 0.949, 0.949, 0.949,
    ];
    (COVERAGE[index + 1] - COVERAGE[index]).mul_add(t, COVERAGE[index])
}

type Rect = [usize; 4];

fn clip_dab(dab: Dab, kernel: Kernel, width: usize, height: usize) -> Rect {
    let edge = |value: f64, size: usize| value.clamp(0.0, size as f64) as usize;
    [
        edge((dab.x - kernel.reach).floor(), width),
        edge((dab.y - kernel.reach).floor(), height),
        edge((dab.x + kernel.reach).ceil(), width),
        edge((dab.y + kernel.reach).ceil(), height),
    ]
}

fn draw_dab(mask: &mut [f32], width: usize, dab: Dab, kernel: Kernel, rect: Rect, flow: f64) {
    let [left, top, right, bottom] = rect;
    for y in top..bottom {
        let dy = y as f64 + 0.5 - dab.y;
        for x in left..right {
            let dx = x as f64 + 0.5 - dab.x;
            let distance = (dx * dx + dy * dy).sqrt();
            let pixel = &mut mask[y * width + x];
            let prior = f64::from(*pixel);
            if dab.opacity > prior {
                let strength = flow * kernel.alpha(distance);
                *pixel = (dab.opacity - prior).mul_add(strength, prior) as f32;
            }
        }
    }
}

fn default_color() -> String {
    "#000000".into()
}

fn paint_color(color: &str) -> Result<[u8; 3], String> {
    let hex = color
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or("brush color must be #RRGGBB")?;
    let rgb = u32::from_str_radix(hex, 16).map_err(|_| "brush color must be #RRGGBB")?;
    let [_, r, g, b] = rgb.to_be_bytes();
    Ok([r, g, b])
}

pub(super) fn source_over(pixel: &mut [u8], color: &[u8], deposit: f64) {
    let underlying = (f64::from(pixel[3]) / 255.0) * (1.0 - deposit);
    let alpha = underlying + deposit;
    let encoded = (alpha * 255.0).round() as u8;
    if encoded > 0 {
        for (channel, source) in pixel[..3].iter_mut().zip(color) {
            *channel = ((f64::from(*channel) * underlying + f64::from(*source) * deposit) / alpha)
                .round() as u8;
        }
    }
    pixel[3] = encoded;
}

fn linear_source_over(pixel: &mut [u8], color: [u8; 3], deposit: f64) {
    let underlying = (f64::from(pixel[3]) / 255.0) * (1.0 - deposit);
    let alpha = underlying + deposit;
    let encoded = (alpha * 255.0).round() as u8;
    if encoded > 0 {
        if underlying == 0.0 {
            pixel[..3].copy_from_slice(&color);
        } else {
            static LINEAR: std::sync::OnceLock<[f64; 256]> = std::sync::OnceLock::new();
            let linear = LINEAR.get_or_init(|| {
                std::array::from_fn(|component| {
                    let c = component as f64 / 255.0;
                    if c <= 0.04045 {
                        c / 12.92
                    } else {
                        ((c + 0.055) / 1.055).powf(2.4)
                    }
                })
            });
            for (channel, source) in pixel[..3].iter_mut().zip(color) {
                if *channel != source {
                    let value = (linear[*channel as usize] * underlying
                        + linear[source as usize] * deposit)
                        / alpha;
                    let srgb = if value <= 0.0031308 {
                        12.92 * value
                    } else {
                        1.055 * value.powf(1.0 / 2.4) - 0.055
                    };
                    *channel = (srgb * 255.0).round() as u8;
                }
            }
        }
    }
    pixel[3] = encoded;
}

fn composite(
    rgba: &mut [u8],
    mask: &[f32],
    color: [u8; 3],
    opacity: f64,
    mode: Mode,
    profile: BrushProfile,
) -> bool {
    let mut changed = false;
    for (pixel, &amount) in rgba.chunks_exact_mut(4).zip(mask) {
        let deposit = f64::from(amount) * opacity;
        if deposit <= 0.0 {
            continue;
        }
        let before = [pixel[0], pixel[1], pixel[2], pixel[3]];
        match mode {
            Mode::Erase => {
                pixel[3] = ((f64::from(pixel[3]) / 255.0) * (1.0 - deposit) * 255.0).round() as u8
            }
            Mode::Normal => match profile {
                BrushProfile::Photo => source_over(pixel, &color, deposit),
                BrushProfile::Sculpt => linear_source_over(pixel, color, deposit),
            },
        }
        changed |= pixel != before;
    }
    changed
}

pub(super) const MAX_HEAL_REGION: usize = 512 * 1024;

pub(super) struct HealMask {
    pub(super) origin: [isize; 2],
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) cover: Vec<f32>,
    pub(super) dab_count: usize,
}

impl DabSettings {
    pub(super) fn sampled_mask(
        &self,
        mut dabs: Vec<Dab>,
        target_size: [usize; 2],
        source_size: [usize; 2],
        offset: [i64; 2],
        processed_pixels: &mut u64,
        operation: &str,
    ) -> Result<Option<HealMask>, String> {
        if self.flow == 0.0 || self.opacity == 0.0 {
            return Ok(None);
        }
        // Callers check that the images overlap before converting to local coordinates.
        let [source_left, source_top] = offset.map(|offset| -offset as isize);
        let source_right = source_left + source_size[0] as isize;
        let source_bottom = source_top + source_size[1] as isize;
        let (mut left, mut top, mut right, mut bottom) =
            (source_right, source_bottom, source_left, source_top);
        let mut dab_count = 0;
        for dab in &dabs {
            if dab.radius == 0.0 || dab.opacity == 0.0 {
                continue;
            }
            let reach = Kernel::new(dab.radius, self.hardness).reach;
            let x_min = ((dab.x - reach).floor() as isize).max(source_left);
            let y_min = ((dab.y - reach).floor() as isize).max(source_top);
            let x_max = ((dab.x + reach).ceil() as isize).min(source_right);
            let y_max = ((dab.y + reach).ceil() as isize).min(source_bottom);
            if x_min < x_max && y_min < y_max {
                left = left.min(x_min);
                top = top.min(y_min);
                right = right.max(x_max);
                bottom = bottom.max(y_max);
                dab_count += 1;
            }
        }
        if left >= right
            || top >= bottom
            || right <= 0
            || bottom <= 0
            || left >= target_size[0] as isize
            || top >= target_size[1] as isize
        {
            return Ok(None);
        }
        let (width, height) = ((right - left) as usize, (bottom - top) as usize);
        if (width + 2) * (height + 2) > MAX_HEAL_REGION {
            return Err(format!(
                "{operation} area exceeds the {MAX_HEAL_REGION} pixel scratch limit"
            ));
        }
        for dab in &mut dabs {
            dab.x -= left as f64;
            dab.y -= top as f64;
        }
        let decode_work = target_size[0] * target_size[1] + source_size[0] * source_size[1];
        let Some(cover) = self.mask(dabs, width, height, decode_work as u64, processed_pixels)?
        else {
            return Ok(None);
        };
        Ok(Some(HealMask {
            origin: [left, top],
            width,
            height,
            cover,
            dab_count,
        }))
    }
}

impl DabSettings {
    pub(super) fn mask(
        &self,
        dabs: Vec<Dab>,
        width: usize,
        height: usize,
        extra_work: u64,
        processed_pixels: &mut u64,
    ) -> Result<Option<Vec<f32>>, String> {
        self.mask_with_profile(
            dabs,
            width,
            height,
            extra_work,
            BrushProfile::Photo,
            processed_pixels,
        )
    }

    fn mask_with_profile(
        &self,
        dabs: Vec<Dab>,
        width: usize,
        height: usize,
        extra_work: u64,
        profile: BrushProfile,
        processed_pixels: &mut u64,
    ) -> Result<Option<Vec<f32>>, String> {
        if self.flow == 0.0 || self.opacity == 0.0 {
            return Ok(None);
        }
        let mut work = width as u64 * height as u64 + extra_work;
        let mut visible = Vec::new();
        for dab in dabs
            .into_iter()
            .filter(|dab| dab.radius > 0.0 && dab.opacity > 0.0)
        {
            let kernel = match profile {
                BrushProfile::Photo => Kernel::new(dab.radius, self.hardness),
                BrushProfile::Sculpt => Kernel::sculpt(dab.radius, self.hardness),
            };
            let rect = clip_dab(dab, kernel, width, height);
            let [left, top, right, bottom] = rect;
            if right > left && bottom > top {
                work += (right - left) as u64 * (bottom - top) as u64 + kernel.scan_work(dab);
                if work + *processed_pixels > MAX_RASTER_EDIT_PIXELS {
                    return Err(format!(
                        "raster stroke exceeds the {MAX_RASTER_EDIT_PIXELS} pixel work limit"
                    ));
                }
                visible.push((dab, kernel, rect));
            }
        }
        if visible.is_empty() {
            return Ok(None);
        }
        *processed_pixels += work;
        let mut mask = vec![0.0; width * height];
        for (dab, kernel, rect) in visible {
            let kernel = kernel.stabilize_subpixel(dab, self.hardness);
            draw_dab(&mut mask, width, dab, kernel, rect, self.flow);
        }
        Ok(Some(mask))
    }
}

fn composite_mask(
    rgba: &mut [u8],
    coverage: &[f32],
    color: [u8; 3],
    opacity: f64,
    mode: Mode,
) -> bool {
    let gray = match mode {
        Mode::Normal => {
            let [r, g, b] = color.map(u32::from);
            f64::from((30 * r + 59 * g + 11 * b + 50) / 100)
        }
        Mode::Erase => 255.0,
    };
    let mut changed = false;
    for (pixel, &amount) in rgba.chunks_exact_mut(4).zip(coverage) {
        let before = pixel[3];
        let previous = f64::from(before);
        pixel[3] = (gray - previous)
            .mul_add(f64::from(amount) * opacity, previous)
            .round() as u8;
        changed |= pixel[3] != before;
    }
    changed
}

struct PreparedPaint {
    coverage: Vec<f32>,
    color: [u8; 3],
}

fn prepare_paint(
    points: &[BrushPoint],
    settings: &DabSettings,
    color: &str,
    (width, height): (u32, u32),
    profile: BrushProfile,
    processed_pixels: &mut u64,
) -> Result<Option<PreparedPaint>, String> {
    settings.validate()?;
    let color = paint_color(color)?;
    let dabs = settings.dabs_with_profile(points, profile, 0.0)?;
    let coverage = settings.mask_with_profile(
        dabs,
        width as usize,
        height as usize,
        0,
        profile,
        processed_pixels,
    )?;
    Ok(coverage.map(|coverage| PreparedPaint { coverage, color }))
}

impl Document {
    pub(crate) fn paint_raster(
        &mut self,
        stroke: Stroke,
        processed_pixels: &mut u64,
    ) -> Result<(), String> {
        let index = self.unlocked_index(&stroke.id)?;
        let raster = self.layers[index]
            .raster
            .as_ref()
            .ok_or_else(|| format!("layer {:?} is not a raster", stroke.id))?;
        let asset = match stroke.target {
            PaintTarget::Pixels => {
                raster.require_editable_pixels()?;
                &raster.asset
            }
            PaintTarget::Mask => {
                raster.require_static_pixels()?;
                &raster
                    .mask
                    .as_ref()
                    .ok_or("raster layer has no mask")?
                    .asset
            }
        };
        let settings = &stroke.settings;
        let Some(paint) = prepare_paint(
            &stroke.points,
            settings,
            &stroke.color,
            (raster.width, raster.height),
            BrushProfile::Photo,
            processed_pixels,
        )?
        else {
            return Ok(());
        };
        let source = self
            .assets
            .0
            .get(asset)
            .ok_or_else(|| format!("missing raster asset {asset:?}"))?;
        let (image_width, image_height, mut rgba) = decode_rgba(&source.png, true)?;
        let changed = match stroke.target {
            PaintTarget::Pixels => composite(
                &mut rgba,
                &paint.coverage,
                paint.color,
                settings.opacity,
                stroke.mode,
                BrushProfile::Photo,
            ),
            PaintTarget::Mask => composite_mask(
                &mut rgba,
                &paint.coverage,
                paint.color,
                settings.opacity,
                stroke.mode,
            ),
        };
        drop(paint);
        if changed {
            let image = encode_image(image_width, image_height, rgba)?;
            match stroke.target {
                PaintTarget::Pixels => {
                    let previous = self.install_raster_image(index, image);
                    self.prune_raster_asset(&previous);
                }
                PaintTarget::Mask => self.install_mask_image(index, image),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn pixels(doc: &Document, layer: usize) -> Vec<u8> {
        let state = doc.inspect();
        let asset = state["layers"][layer]["raster"]["asset"].as_str().unwrap();
        decode_rgba(doc.asset_png(asset).unwrap(), true).unwrap().2
    }

    #[test]
    fn paint_blends_and_erases_alpha_once_per_stroke_and_can_reset() {
        let mut doc = Document::new_photo(32.0, 32.0, "#204060", "tile").unwrap();
        let original = pixels(&doc, 0);
        doc.edit(&[json!({
            "op":"paint","id":"@selection","points":[[4,16],[26,16]],
            "size":8,"color":"#a0c0e0","opacity":0.5
        })])
        .unwrap();
        let at = (16 * 32 + 16) * 4;
        let painted = pixels(&doc, 0);
        assert_eq!(&painted[at..at + 4], &[96, 128, 160, 255]);
        doc.edit(&[json!({
            "op":"paint","id":"tile","points":[[4,16],[26,16]],
            "size":8,"mode":"erase","opacity":0.5
        })])
        .unwrap();
        let erased = pixels(&doc, 0);
        assert_eq!(&erased[at..at + 4], &[96, 128, 160, 128]);
        doc.edit(&[json!({"op":"adjust","id":"tile","adjustment":{"kind":"reset"}})])
            .unwrap();
        assert_eq!(pixels(&doc, 0), original);
    }

    #[test]
    fn round_feather_matches_measured_hardness_and_pressure_coverage() {
        for (hardness, pressure, point, measured_area) in [
            (1.0, "none", json!([32, 32]), 194.78),
            (1.0, "size", json!([32, 32, 0.5]), 47.63),
            (1.0, "both", json!([32, 32, 0.5]), 23.80),
            (0.5, "none", json!([32, 32]), 161.20),
            (0.0, "none", json!([32, 32]), 87.22),
        ] {
            let mut doc = Document::new_photo(64.0, 64.0, "transparent", "image").unwrap();
            doc.edit(&[json!({
                "op":"paint","id":"image","points":[point],
                "color":"#39a432","size":16,"hardness":hardness,"pressure":pressure,
            })])
            .unwrap();
            let area: f64 = pixels(&doc, 0)
                .chunks_exact(4)
                .map(|pixel| f64::from(pixel[3]) / 255.0)
                .sum();
            assert!(
                (area / measured_area - 1.0).abs() < 0.015,
                "measured {measured_area}, got {area}"
            );
        }
    }

    #[test]
    fn tiny_feathers_keep_coverage_close_across_hardness_and_sample_phase() {
        for (size, hardness, expected) in [
            (2.0, 0.375, 2.23),
            (2.0, 0.5, 2.57),
            (4.0, 0.5, 10.29),
            (7.0, 0.5, 31.52),
        ] {
            let mut doc = Document::new_photo(24.0, 24.0, "transparent", "image").unwrap();
            doc.edit(&[json!({
                "op":"paint","id":"image","points":[[12,12]],
                "size":size,"hardness":hardness,
            })])
            .unwrap();
            let area: f64 = pixels(&doc, 0)
                .chunks_exact(4)
                .map(|pixel| f64::from(pixel[3]) / 255.0)
                .sum();
            assert!((area - expected).abs() <= 0.18, "{size} {hardness}: {area}");
        }
        let mut center_coverage = Vec::new();
        for center in [[8.0, 8.0], [8.5, 8.5]] {
            let mut doc = Document::new_photo(16.0, 16.0, "transparent", "image").unwrap();
            doc.edit(&[json!({"op":"paint","id":"image","points":[center],"size":0.5})])
                .unwrap();
            let alpha: Vec<_> = pixels(&doc, 0)
                .chunks_exact(4)
                .map(|pixel| pixel[3])
                .collect();
            assert!(alpha.iter().all(|&value| value < 64));
            center_coverage.push(alpha.into_iter().map(u32::from).sum::<u32>());
        }
        assert!(center_coverage[0].abs_diff(center_coverage[1]) <= 3);
        assert!(center_coverage[0] > 0);
    }

    #[test]
    fn paint_ignores_empty_dabs_and_rejects_invalid_or_excessive_work_atomically() {
        let mut doc = Document::new_photo(32.0, 32.0, "transparent", "image").unwrap();
        let initial = doc.inspect();
        for point in [
            json!([14, 14, 0]),
            json!([14.5, 14.5, 1e-20]),
            json!([1e300, 1e300, 1]),
        ] {
            doc.edit(&[json!({
                "op":"paint","id":"image","points":[point],"pressure":"both"
            })])
            .unwrap();
            assert_eq!(doc.inspect(), initial);
        }
        for invalid in [
            json!({"op":"paint","id":"image","points":[]}),
            json!({"op":"paint","id":"image","points":[[1,2,3,4]]}),
            json!({"op":"paint","id":"image","points":[[1,2,-0.01]]}),
            json!({"op":"paint","id":"image","points":[[1,2]],"hardness":null}),
            json!({"op":"paint","id":"image","points":[[1,2]],"flow":1.1}),
            json!({"op":"paint","id":"image","points":[[1,2]],"color":"red"}),
            json!({"op":"paint","id":"image","points":[[1,2]],"blend":"normal"}),
            json!({"op":"paint","id":"image","points":[[-1e200,0],[1e200,0]]}),
        ] {
            let valid = json!({"op":"paint","id":"image","points":[[16,16]],"color":"#ffe000"});
            assert!(doc.edit(&[valid, invalid.clone()]).is_err(), "{invalid}");
            assert_eq!(doc.inspect(), initial);
        }
        let stroke = serde_json::from_value(json!({"id":"image","points":[[16,16]]})).unwrap();
        assert!(
            doc.paint_raster(stroke, &mut (MAX_RASTER_EDIT_PIXELS - 1))
                .is_err()
        );
        assert_eq!(doc.inspect(), initial);
    }

    #[test]
    fn sculpt_hardness_keeps_a_thin_smooth_edge() {
        let radius = 25.6;
        let hard = Kernel::sculpt(radius, 1.0);
        assert_eq!(hard.alpha(radius * 0.998), 1.0);
        assert!((hard.alpha(radius * 0.9995) - 0.5).abs() < 1e-10);
        assert_eq!(hard.alpha(radius), 0.0);
        for distance in [0.0, radius * 0.9995, radius] {
            assert_eq!(
                hard.alpha(distance),
                Kernel::sculpt(radius, 0.999).alpha(distance)
            );
        }
    }

    #[test]
    fn sculpt_single_precision_spacing_matches_terminal_dab_counts() {
        let points = [
            BrushPoint::Position([64.0, 64.0]),
            BrushPoint::Position([192.0, 64.0]),
        ];
        for (size, sculpt, photo) in [(12.8, 101, 100), (25.6, 51, 50), (51.2, 25, 25)] {
            let settings = DabSettings {
                size,
                ..Default::default()
            };
            let result = settings
                .dabs_with_profile(&points, BrushProfile::Sculpt, 0.0)
                .unwrap();
            assert_eq!(result.len(), sculpt);
            assert!(result.windows(2).all(|pair| pair[0].x < pair[1].x));
            assert!(result.last().unwrap().x < 192.0);
            assert_eq!(settings.dabs(&points, 0.0).unwrap().len(), photo);
        }
    }
}
