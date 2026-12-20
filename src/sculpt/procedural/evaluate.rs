use super::*;

#[derive(Clone, Copy)]
pub(super) struct Size {
    pub(super) width: u32,
    pub(super) height: u32,
}

impl Size {
    pub(super) fn new(width: u32, height: u32) -> Result<Self, String> {
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
            return Err(format!(
                "material map dimensions must be between 1 and {MAX_SIDE}"
            ));
        }
        Ok(Self { width, height })
    }

    pub(super) fn pixels(self) -> usize {
        self.width as usize * self.height as usize
    }
}

pub(super) struct Raster {
    pub(super) kind: Signal,
    pub(super) values: Vec<f32>,
    pub(super) sbs_normal: bool,
}

pub(super) struct Baked<'a> {
    plan: Plan<'a>,
    maps: Vec<Option<Raster>>,
}

impl Baked<'_> {
    pub(super) fn output(&self, output: MaterialOutput) -> Option<&Raster> {
        let source = self.plan.graph.outputs.get(&output)?;
        self.node(source)
    }

    fn node(&self, id: &str) -> Option<&Raster> {
        self.maps[self.plan.representatives[*self.plan.index.get(id)?]].as_ref()
    }
}

impl MaterialGraph {
    pub(super) fn bake(&self, size: Size, outputs: &[MaterialOutput]) -> Result<Baked<'_>, String> {
        let plan = self.plan()?;
        let sources = outputs
            .iter()
            .filter_map(|output| self.outputs.get(output))
            .map(|id| plan.index[id.as_str()])
            .collect::<Vec<_>>();
        plan.run(size, &sources)
    }
}

impl<'a> Plan<'a> {
    fn run(self, size: Size, roots: &[usize]) -> Result<Baked<'a>, String> {
        let mut used = vec![false; self.graph.nodes.len()];
        let mut pending: Vec<_> = roots
            .iter()
            .map(|&node| self.representatives[node])
            .collect();
        while let Some(node) = pending.pop() {
            if used[node] {
                continue;
            }
            used[node] = true;
            for (index, (port, _, required)) in
                self.graph.nodes[node].spec.ports().iter().enumerate()
            {
                match self.inputs[node][index] {
                    Some(source) => pending.push(self.representatives[source]),
                    None if *required => {
                        return Err(format!(
                            "connect the {port:?} port on node {:?}",
                            self.graph.nodes[node].id
                        ));
                    }
                    None => {}
                }
            }
        }
        let pixels = size.pixels() as u64;
        let (samples, work) = self
            .order
            .iter()
            .copied()
            .filter(|&index| used[index])
            .map(|index| {
                let spec = &self.specs[index];
                (spec.signal().channels() as u64, spec.cost())
            })
            .fold((0_u64, 0_u64), |(s, w), (cs, cw)| (s + cs, w + cw));
        if pixels * samples > MAX_SAMPLES || pixels * work > MAX_WORK {
            return Err("material evaluation exceeds the work or memory budget; choose a smaller map or simpler graph".into());
        }
        let mut maps = self.graph.nodes.iter().map(|_| None).collect::<Vec<_>>();
        for &node in &self.order {
            if !used[node] {
                continue;
            }
            let input = |port: usize| {
                self.inputs[node][port].and_then(|index| maps[self.representatives[index]].as_ref())
            };
            let map = evaluate(
                &self.specs[node],
                self.graph.seed,
                size,
                [input(0), input(1), input(2)],
            );
            maps[node] = Some(map);
        }
        Ok(Baked { plan: self, maps })
    }
}

fn evaluate(spec: &MaterialNode, seed: u32, size: Size, inputs: [Option<&Raster>; 3]) -> Raster {
    let source = |port: usize| {
        &inputs[port]
            .expect("connected material input is evaluated")
            .values
    };
    let count = size.pixels();
    use MaterialNode::*;
    let values = match spec {
        Value { value } => vec![*value; count],
        Color { color } => linear_color(color).repeat(count),
        Gradient { axis } => grid(size, |x, y| match axis {
            GradientAxis::Horizontal => x,
            GradientAxis::Vertical => y,
        }),
        Random { limit } => (0..count)
            .map(|index| {
                let x = (index % size.width as usize) as u32;
                let y = (index / size.width as usize) as u32;
                unit_random(x, y, seed) * limit
            })
            .collect(),
        Noise {
            scale,
            octaves,
            persistence,
            salt,
        } => {
            let initial = seed ^ salt.rotate_left(13);
            grid(size, |x, y| {
                let mut amplitude = 1.0;
                let mut value = 0.0;
                let mut total = 0.0;
                for n in 0..*octaves {
                    let frequency = u32::from(*scale) << n;
                    value += noise(
                        x,
                        y,
                        frequency,
                        initial.wrapping_add(u32::from(n).wrapping_mul(0x9e37_79b9)),
                    ) * amplitude;
                    total += amplitude;
                    amplitude *= persistence;
                }
                value / total
            })
        }
        Checker { cells, low, high } => grid(size, |x, y| {
            let count = f32::from(*cells) * 2.0;
            if ((x * count) as u32 + (y * count) as u32).is_multiple_of(2) {
                *low
            } else {
                *high
            }
        }),
        Levels {
            input_low,
            input_high,
            output_low,
            output_high,
            gamma,
        } => source(0)
            .iter()
            .map(|&value| {
                let value = ((value - input_low) / (input_high - input_low))
                    .clamp(0.0, 1.0)
                    .powf(1.0 / gamma);
                lerp(*output_low, *output_high, value)
            })
            .collect(),
        Invert => source(0).iter().map(|value| 1.0 - value).collect(),
        Multiply => source(0)
            .iter()
            .zip(source(1))
            .map(|(a, b)| a * b)
            .collect(),
        Mix { amount, .. } => {
            let channels = spec.signal().channels();
            let mask = inputs[2].map(|map| map.values.as_slice());
            source(0)
                .iter()
                .zip(source(1))
                .enumerate()
                .map(|(index, (&a, &b))| {
                    lerp(
                        a,
                        b,
                        mask.map_or(*amount, |pixels| pixels[index / channels]),
                    )
                })
                .collect()
        }
        Ramp { low, high, method } => {
            let [a, b] = [low, high].map(|color| {
                let value = linear_color(color);
                match method {
                    RampMethod::Linear => value,
                    RampMethod::Sbs => value.map(|channel| (channel * 255.0).round() / 255.0),
                }
            });
            source(0)
                .iter()
                .flat_map(|&value| {
                    std::array::from_fn::<_, 3, _>(|channel| lerp(a[channel], b[channel], value))
                })
                .collect()
        }
        Normal {
            strength,
            method: NormalMethod::Central,
        } => normals(size, source(0), *strength),
        Normal {
            strength,
            method: NormalMethod::Sbs,
        } => sbs_normals(size, source(0), *strength),
    };
    Raster {
        kind: spec.signal(),
        values,
        sbs_normal: matches!(
            spec,
            Normal {
                method: NormalMethod::Sbs,
                ..
            }
        ),
    }
}

fn grid(size: Size, mut pixel: impl FnMut(f32, f32) -> f32) -> Vec<f32> {
    let mut values = Vec::with_capacity(size.pixels());
    for y in 0..size.height {
        let y = (y as f32 + 0.5) / size.height as f32;
        for x in 0..size.width {
            values.push(pixel((x as f32 + 0.5) / size.width as f32, y));
        }
    }
    values
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn unit_random(x: u32, y: u32, seed: u32) -> f32 {
    let mut value = seed ^ x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77);
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^= value >> 16;
    (value >> 8) as f32 / 16_777_215.0
}

fn noise(x: f32, y: f32, frequency: u32, seed: u32) -> f32 {
    let x = x * frequency as f32;
    let y = y * frequency as f32;
    let [ix, iy] = [x as u32, y as u32];
    let smooth = |v: f32| v * v * v * (v * (v * 6.0 - 15.0) + 10.0);
    let tx = smooth(x - ix as f32);
    let ty = smooth(y - iy as f32);
    let corner = |x: u32, y: u32| unit_random(x % frequency, y % frequency, seed);
    lerp(
        lerp(corner(ix, iy), corner(ix + 1, iy), tx),
        lerp(corner(ix, iy + 1), corner(ix + 1, iy + 1), tx),
        ty,
    )
}

pub(super) fn normals(size: Size, height: &[f32], strength: f32) -> Vec<f32> {
    let [w, h] = [size.width as usize, size.height as usize];
    let mut result = Vec::with_capacity(size.pixels() * 3);
    for y in 0..h {
        for x in 0..w {
            let dx = height[y * w + (x + 1) % w] - height[y * w + (x + w - 1) % w];
            let dy = height[((y + h - 1) % h) * w + x] - height[((y + 1) % h) * w + x];
            let slope = [
                -dx * w as f32 * 0.5 * strength,
                -dy * h as f32 * 0.5 * strength,
                1.0,
            ];
            let inverse = (slope[0] * slope[0] + slope[1] * slope[1] + 1.0)
                .sqrt()
                .recip();
            result.extend(slope.map(|value| value * inverse * 0.5 + 0.5));
        }
    }
    result
}

fn sbs_normals(size: Size, height: &[f32], intensity: f32) -> Vec<f32> {
    let [w, h] = [size.width as usize, size.height as usize];
    let gain = (w.max(h) as f32 / 256.0) * intensity;
    let mut result = Vec::with_capacity(size.pixels() * 3);
    for y in 0..h {
        for x in 0..w {
            let value = height[y * w + x];
            // SBS OpenGL normals use a backward difference with a wrapped sample.
            let dx = (height[y * w + (x + w - 1) % w] - value) * gain;
            let dy = (value - height[((y + h - 1) % h) * w + x]) * gain;
            let inverse = (dx * dx + dy * dy + 1.0).sqrt().recip();
            result.extend([dx, dy, 1.0].map(|component| component * inverse * 0.5 + 0.5));
        }
    }
    result
}

pub(super) fn linear_color(color: &str) -> [f32; 3] {
    color_rgb(color)
        .expect("validated material color")
        .map(|byte| {
            let value = f32::from(byte) / 255.0;
            if value <= 0.040_45 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        })
}

pub(super) fn stored_value(kind: Signal, value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    if kind != Signal::Color {
        return value;
    }
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

pub(super) fn sample16(value: f32) -> u16 {
    (value.clamp(0.0, 1.0) * 65_535.0).round() as u16
}

fn png_sample(map: &Raster, index: usize, value: f32, maximum: u16) -> u16 {
    // For encoded SBS normals, an exactly neutral tangential component
    // lands halfway between code values. Use the lower half of that tie.
    if map.sbs_normal && index % 3 != 2 && value == 0.5 {
        maximum / 2
    } else {
        (stored_value(map.kind, value) * f32::from(maximum)).round() as u16
    }
}

pub(super) fn png(map: &Raster, size: Size, depth: u8) -> Result<Vec<u8>, String> {
    let type_ = if map.kind == Signal::Scalar {
        png::ColorType::Grayscale
    } else {
        png::ColorType::Rgb
    };
    let (bit_depth, bytes) = match depth {
        8 => (
            png::BitDepth::Eight,
            map.values
                .iter()
                .enumerate()
                .map(|(index, &value)| png_sample(map, index, value, u16::from(u8::MAX)) as u8)
                .collect::<Vec<_>>(),
        ),
        16 => (
            png::BitDepth::Sixteen,
            map.values
                .iter()
                .enumerate()
                .flat_map(|(index, &value)| png_sample(map, index, value, u16::MAX).to_be_bytes())
                .collect(),
        ),
        _ => return Err("material PNG depth must be 8 or 16 bits".into()),
    };
    let mut image = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut image, size.width, size.height);
        encoder.set_color(type_);
        encoder.set_depth(bit_depth);
        if map.kind == Signal::Color {
            encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        }
        let mut writer = encoder.write_header().map_err(|error| error.to_string())?;
        writer
            .write_image_data(&bytes)
            .map_err(|error| error.to_string())?;
        writer.finish().map_err(|error| error.to_string())?;
    }
    Ok(image)
}

impl Document {
    /// Bakes one assigned material channel as an 8-bit or 16-bit PNG.
    pub fn material_map_png(
        &self,
        output: MaterialOutput,
        width: u32,
        height: u32,
        depth: u8,
    ) -> Result<Vec<u8>, String> {
        let size = Size::new(width, height)?;
        let graph = self.material_graph()?;
        let baked = graph.bake(size, &[output])?;
        let map = baked
            .output(output)
            .ok_or_else(|| format!("material output {output:?} has no assigned node"))?;
        png(map, size, depth)
    }

    /// Bakes one selected node as an 8-bit or 16-bit PNG.
    pub fn material_node_png(
        &self,
        id: &str,
        width: u32,
        height: u32,
        depth: u8,
    ) -> Result<Vec<u8>, String> {
        let size = Size::new(width, height)?;
        let plan = self.material_graph()?.plan()?;
        let index = *plan
            .index
            .get(id)
            .ok_or_else(|| format!("unknown material node {id:?}"))?;
        let map = plan.run(size, &[index])?;
        png(map.node(id).expect("baked material node"), size, depth)
    }
}
