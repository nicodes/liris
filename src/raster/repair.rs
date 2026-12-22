use serde::Deserialize;

use super::{
    Document, MAX_RASTER_EDIT_PIXELS,
    brush::{BrushPoint, DabSettings, HealMask, source_over},
    decode_rgba, encode_image, encode_png,
};

mod arc;
mod area;
mod corner;
mod edge;
mod matching;
mod periodic;
mod protect;
pub use protect::{MAX_PHOTO_REPAIR_PROTECTED_AREAS, RepairProtection};
mod structure;
mod variants;

/// The rendered PNG, its source context and the affected rectangle, in that order.
type RepairAreaPreview = (Vec<u8>, [i32; 4], [i32; 4]);

/// The source crop preview and its exact effective repair footprint.
pub struct RepairAreaDetails {
    pub png: Vec<u8>,
    pub context_rect: [i32; 4],
    pub affected_rect: [i32; 4],
    pub protection: Option<RepairProtection>,
}

const MAX_SEARCH_WORK: u64 = 12_000_000;
const TILE: usize = 32;
const FULL_PATCH: usize = 56;

/// Spot repair methods accepted by the CLI and batch edits.
pub const PHOTO_REPAIR_METHODS: [&str; 6] = [
    "content-aware",
    "proximity",
    "texture",
    "guided-arc",
    "guided-corner",
    "edge-repair",
];
pub const PHOTO_REPAIR_CONTEXT_MIN: u32 = 32;
pub const PHOTO_REPAIR_CONTEXT_MAX: u32 = 64;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RepairMethod {
    #[default]
    ContentAware,
    Proximity,
    Texture,
    GuidedArc,
    GuidedCorner,
    EdgeRepair,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepairStroke {
    pub(crate) id: String,
    points: Vec<BrushPoint>,
    #[serde(default)]
    method: RepairMethod,
    #[serde(default)]
    preserve_edges: bool,
    #[serde(default, deserialize_with = "crate::present")]
    context_padding: Option<u32>,
    #[serde(default, deserialize_with = "crate::present")]
    edge_points: Option<[[f64; 2]; 3]>,
    #[serde(default)]
    protected_rects: Vec<protect::Rect>,
    #[serde(default)]
    stroke_smoothing: f64,
    #[serde(flatten)]
    settings: DabSettings,
}

impl Document {
    pub(crate) fn repair_raster(
        &mut self,
        stroke: RepairStroke,
        processed_pixels: &mut u64,
    ) -> Result<(), String> {
        stroke.validate()?;
        let index = self.repair_raster_target(&stroke.id)?;
        let raster = self.layers[index]
            .raster
            .as_ref()
            .expect("validated raster");
        let size = [raster.width as usize, raster.height as usize];
        let Some(mask) = stroke.sample_mask(size, processed_pixels)? else {
            return if stroke.has_protection()
                || matches!(
                    stroke.method,
                    RepairMethod::GuidedCorner | RepairMethod::EdgeRepair
                ) {
                Err("The repair stroke affects no source pixels".into())
            } else {
                Ok(())
            };
        };
        let original = self
            .assets
            .0
            .get(&raster.asset)
            .ok_or_else(|| format!("missing raster asset {:?}", raster.asset))?;
        let (_, _, mut pixels) = decode_rgba(&original.png, true)?;
        let mut output = pixels.clone();
        let mut budget = Work {
            used: 0,
            batch: processed_pixels,
        };
        let protection = if stroke.has_protection() {
            budget.charge(mask.cover.len() * stroke.protected_rects.len())?;
            Some(protect::Footprint::measure(
                &stroke.protected_rects,
                size,
                &mask,
                stroke.bounded_padding().is_some(),
            )?)
        } else {
            None
        };
        let changed = fill_stroke(&stroke, size, &pixels, mask, &mut output, &mut budget)?;
        if changed {
            let output = if let Some(protection) = protection {
                if !protection.copy_candidate(&mut pixels, &output) {
                    return Ok(());
                }
                pixels
            } else {
                drop(pixels);
                output
            };
            let image = encode_image(raster.width, raster.height, output)?;
            let previous = self.install_raster_image(index, image);
            self.prune_raster_asset(&previous);
        }
        Ok(())
    }

    fn repair_raster_target(&self, id: &str) -> Result<usize, String> {
        let index = self.unlocked_index(id)?;
        self.layers[index]
            .raster
            .as_ref()
            .ok_or_else(|| format!("layer {id:?} is not a raster"))?
            .require_editable_pixels()?;
        Ok(index)
    }

    /// Propose guides from an explicit marked spot without changing the document.
    pub fn suggest_photo_repair_corner(
        &self,
        mut change: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        use serde_json::{Value, json};
        let fields = change
            .as_object_mut()
            .ok_or("Expected one marked repair spot")?;
        if fields.remove("op") != Some(Value::String("suggest_photo_corner".into()))
            || fields.contains_key("method")
            || fields.contains_key("edge_points")
        {
            return Err("Supply one marked spot without a repair method or existing guides".into());
        }
        fields.insert("method".into(), json!("guided-corner"));
        let stroke: RepairStroke =
            serde_json::from_value(change.clone()).map_err(|err| err.to_string())?;
        if stroke.points.len() != 1 || stroke.preserve_edges || stroke.stroke_smoothing != 0.0 {
            return Err("Corner suggestion expects exactly one unsmoothed dab".into());
        }
        stroke.settings.validate()?;
        let padding = stroke.context_padding.unwrap_or(PHOTO_REPAIR_CONTEXT_MIN);
        if !(PHOTO_REPAIR_CONTEXT_MIN..=PHOTO_REPAIR_CONTEXT_MAX).contains(&padding) {
            return Err("Corner suggestion context padding must be 32–64 source pixels".into());
        }
        let id = self.resolve_selection(&stroke.id)?;
        let index = self.repair_raster_target(id)?;
        let layer = &self.layers[index];
        let tree = crate::groups::Hierarchy::new(self)?;
        if crate::draw_similar::ineligible_layer(self, &tree, layer).is_some() {
            return Err("Choose an unlocked and visible raster target".into());
        }
        let raster = layer.raster.as_ref().expect("validated raster");
        let size = [raster.width as usize, raster.height as usize];
        let declined = |reason: &str| json!({"status":"declined","reason":reason});
        if stroke.settings.opacity == 0.0 {
            return Ok(declined("Choose a nonzero brush opacity"));
        }
        if !(4.0..=32.0).contains(&stroke.settings.diameter()) {
            return Ok(declined(
                "Choose a small marked dab, 4–32 source pixels in diameter",
            ));
        }
        let mut used = 0;
        let Some(mask) = stroke.sample_mask(size, &mut used)? else {
            return Ok(declined("The marked dab affects no source pixels"));
        };
        let area = area::RepairArea::new(size, &mask, padding)?;
        if stroke.has_protection() {
            protect::Footprint::measure(&stroke.protected_rects, size, &mask, true)?;
        }
        let original = self
            .assets
            .0
            .get(&raster.asset)
            .ok_or("Missing raster asset")?;
        let (_, _, pixels) = decode_rgba(&original.png, true)?;
        let repair = Repair::new(size, &pixels, &mask);
        let [x, y, _] = stroke.points[0].coordinates();
        let mut work = Work {
            used: 0,
            batch: &mut used,
        };
        let evidence: corner::Evidence =
            match repair.propose_corner(area.context, [x, y], &stroke.protected_rects, &mut work) {
                Ok(evidence) => evidence,
                Err(reason) => return Ok(declined(&reason)),
            };
        change["op"] = json!("repair");
        change["id"] = json!(id);
        change["edge_points"] = json!(evidence.points);
        Ok(
            json!({"status":"suggested","change":change,"evidence":evidence,
            "marked_center":[x,y],"affected_rect":area.affected.rect(),"context_rect":area.context.rect()}),
        )
    }

    /// Renders the affected and inference areas of an explicitly targeted stroke.
    pub fn preview_photo_repair_areas(
        &self,
        change: serde_json::Value,
    ) -> Result<RepairAreaPreview, String> {
        let preview = self.preview_photo_repair_details(change)?;
        Ok((preview.png, preview.context_rect, preview.affected_rect))
    }

    /// Renders affected source pixels, with protected pixels shown separately.
    pub fn preview_photo_repair_details(
        &self,
        change: serde_json::Value,
    ) -> Result<RepairAreaDetails, String> {
        self.render_photo_repair_source(change, true)
    }

    /// Renders the source crop around a repair with its original pixel alpha.
    pub fn preview_photo_repair_crop(
        &self,
        change: serde_json::Value,
    ) -> Result<RepairAreaDetails, String> {
        self.render_photo_repair_source(change, false)
    }

    fn render_photo_repair_source(
        &self,
        mut change: serde_json::Value,
        show_areas: bool,
    ) -> Result<RepairAreaDetails, String> {
        use serde_json::Value;
        let fields = change.as_object_mut().ok_or("Expected one repair stroke")?;
        if fields.remove("op") != Some(Value::String("repair".into())) {
            return Err("Expected one repair stroke".into());
        }
        let stroke: RepairStroke = serde_json::from_value(change).map_err(|err| err.to_string())?;
        stroke.validate()?;
        let bounded_padding = stroke.bounded_padding();
        let padding = bounded_padding
            .or(stroke.has_protection().then_some(8))
            .or((!show_areas).then_some(PHOTO_REPAIR_CONTEXT_MIN))
            .ok_or("Area preview requires context padding or protected rectangles")?;
        let index = self.repair_raster_target(self.resolve_selection(&stroke.id)?)?;
        let raster = self.layers[index]
            .raster
            .as_ref()
            .expect("validated raster");
        let size = [raster.width as usize, raster.height as usize];
        let mut processed = 0;
        let mask = stroke
            .sample_mask(size, &mut processed)?
            .ok_or("The stroke affects no pixels")?;
        let area = area::RepairArea::new(size, &mask, padding)?;
        let protection = stroke
            .has_protection()
            .then(|| {
                protect::Footprint::measure(
                    &stroke.protected_rects,
                    size,
                    &mask,
                    bounded_padding.is_some(),
                )
            })
            .transpose()?;
        let original = self
            .assets
            .0
            .get(&raster.asset)
            .ok_or_else(|| format!("missing raster asset {:?}", raster.asset))?;
        let (_, _, pixels) = decode_rgba(&original.png, true)?;
        let [width, height] = area.size();
        let preview = if show_areas {
            area.preview(size, &pixels, &mask, &stroke.protected_rects)
        } else {
            area.crop(size, &pixels)
        };
        Ok(RepairAreaDetails {
            png: encode_png(width as u32, height as u32, preview)?,
            context_rect: area.context.rect(),
            affected_rect: protection
                .as_ref()
                .map_or(area.affected, |footprint| footprint.effective)
                .rect(),
            protection: protection.map(|footprint| footprint.report),
        })
    }
}

impl RepairStroke {
    fn guided_name(&self) -> Option<&'static str> {
        match self.method {
            RepairMethod::GuidedArc => Some("Guided arc"),
            RepairMethod::GuidedCorner => Some("Guided corner"),
            _ => None,
        }
    }

    pub(crate) fn revision_guard_name(&self) -> Option<&'static str> {
        self.guided_name()
            .or(matches!(self.method, RepairMethod::EdgeRepair).then_some("Edge"))
    }

    fn bounded_padding(&self) -> Option<u32> {
        self.context_padding.or(self
            .revision_guard_name()
            .is_some()
            .then_some(PHOTO_REPAIR_CONTEXT_MIN))
    }

    pub(crate) fn has_protection(&self) -> bool {
        !self.protected_rects.is_empty()
    }

    fn validate(&self) -> Result<(), String> {
        if self.preserve_edges && !matches!(self.method, RepairMethod::Texture) {
            return Err("Preserve edges requires the texture repair method".into());
        }
        if let Some(method) = self.guided_name() {
            if self.edge_points.is_none() {
                return Err(format!(
                    "{method} repair requires exactly three edge points"
                ));
            }
            if self.points.len() != 1 {
                return Err(format!("{method} repair takes one brush point"));
            }
        } else if self.edge_points.is_some() {
            return Err("Edge points require a guided repair method".into());
        }
        if matches!(self.method, RepairMethod::EdgeRepair)
            && (self.points.len() != 1
                || self.stroke_smoothing != 0.0
                || !(4.0..=32.0).contains(&self.settings.diameter()))
        {
            return Err(
                "Edge repair takes one unsmoothed dab, 4–32 source pixels in diameter".into(),
            );
        }
        if let Some(padding) = self.context_padding {
            if !matches!(
                self.method,
                RepairMethod::Texture
                    | RepairMethod::GuidedArc
                    | RepairMethod::GuidedCorner
                    | RepairMethod::EdgeRepair
            ) {
                return Err(
                    "Context padding requires Texture, Edge repair or a guided repair method"
                        .into(),
                );
            }
            if !(PHOTO_REPAIR_CONTEXT_MIN..=PHOTO_REPAIR_CONTEXT_MAX).contains(&padding) {
                return Err(format!(
                    "Repair context padding must be {PHOTO_REPAIR_CONTEXT_MIN}–{PHOTO_REPAIR_CONTEXT_MAX} source pixels"
                ));
            }
        }
        self.settings.validate()
    }

    fn sample_mask(
        &self,
        size: [usize; 2],
        processed: &mut u64,
    ) -> Result<Option<HealMask>, String> {
        protect::validate(&self.protected_rects, size)?;
        let dabs = self.settings.dabs(&self.points, self.stroke_smoothing)?;
        let mask = self
            .settings
            .sampled_mask(dabs, size, size, [0, 0], processed, "repair")?;
        Ok(mask.filter(|mask| {
            (self.context_padding.is_none()
                && !self.has_protection()
                && !matches!(self.method, RepairMethod::EdgeRepair))
                || mask.cover.iter().any(|&value| value > 0.0)
        }))
    }
}

fn fill_stroke(
    stroke: &RepairStroke,
    size: [usize; 2],
    original: &[u8],
    mask: HealMask,
    output: &mut [u8],
    work: &mut Work<'_>,
) -> Result<bool, String> {
    if matches!(stroke.method, RepairMethod::EdgeRepair) {
        let padding = stroke.context_padding.unwrap_or(PHOTO_REPAIR_CONTEXT_MIN);
        let area = area::RepairArea::new(size, &mask, padding)?;
        let mut repair = Repair::new(size, original, &mask);
        repair.preserve_alpha = true;
        return repair.fill_edge(area.context, stroke, output, work);
    }
    if let Some(points) = stroke.edge_points {
        let area = area::RepairArea::new(
            size,
            &mask,
            stroke.context_padding.unwrap_or(PHOTO_REPAIR_CONTEXT_MIN),
        )?;
        let mut repair = Repair::new(size, original, &mask);
        repair.preserve_alpha = true;
        return if matches!(stroke.method, RepairMethod::GuidedCorner) {
            repair.fill_guided_corner(
                area.context,
                points,
                &stroke.protected_rects,
                output,
                stroke.settings.opacity,
                work,
            )
        } else {
            repair.fill_guided_arc(area.context, points, output, stroke.settings.opacity, work)
        };
    }
    if let Some(padding) = stroke.context_padding {
        return area::RepairArea::new(size, &mask, padding)?
            .fill(stroke, size, original, mask, output, work);
    }
    Repair::new(size, original, &mask).fill_with_method(
        stroke.method,
        stroke.preserve_edges,
        output,
        stroke.settings.opacity,
        work,
    )
}

struct Work<'a> {
    used: u64,
    batch: &'a mut u64,
}

impl Work<'_> {
    fn remaining(&self) -> usize {
        (MAX_SEARCH_WORK - self.used).min(MAX_RASTER_EDIT_PIXELS - *self.batch) as usize
    }

    fn charge(&mut self, count: usize) -> Result<(), String> {
        let count = count as u64;
        if self.used + count > MAX_SEARCH_WORK || *self.batch + count > MAX_RASTER_EDIT_PIXELS {
            return Err("spot repair exceeds the bounded search or batch pixel work limit".into());
        }
        self.used += count;
        *self.batch += count;
        Ok(())
    }
}

type Point = [i32; 2];
type Color = [f64; 4];

#[derive(Clone, Copy)]
struct Region {
    min: Point,
    max: Point,
}

impl Region {
    fn points(self) -> impl Iterator<Item = Point> {
        (self.min[1]..self.max[1])
            .flat_map(move |y| (self.min[0]..self.max[0]).map(move |x| [x, y]))
    }
    fn rect(self) -> [i32; 4] {
        [
            self.min[0],
            self.min[1],
            self.max[0] - self.min[0],
            self.max[1] - self.min[1],
        ]
    }

    fn shifted(self, [x, y]: Point) -> Self {
        Self {
            min: [self.min[0] + x, self.min[1] + y],
            max: [self.max[0] + x, self.max[1] + y],
        }
    }
}

struct AxisModel {
    axis: usize,
    start: i32,
    colors: Vec<Option<Color>>,
}

struct Repair<'a> {
    original: &'a [u8],
    size: Point,
    mask: &'a HealMask,
    bounds: Region,
    occupied: Vec<u32>,
    preserve_alpha: bool,
    texture_origin: Point,
}

impl<'a> Repair<'a> {
    fn new(size: [usize; 2], original: &'a [u8], mask: &'a HealMask) -> Self {
        let bounds = Region {
            min: mask.origin.map(|value| value as i32),
            max: [
                (mask.origin[0] + mask.width as isize) as i32,
                (mask.origin[1] + mask.height as isize) as i32,
            ],
        };
        let pitch = mask.width + 1;
        let mut occupied = vec![0; pitch * (mask.height + 1)];
        for y in 0..mask.height {
            let mut row = 0;
            for x in 0..mask.width {
                row += u32::from(mask.cover[y * mask.width + x] > 0.0);
                occupied[(y + 1) * pitch + x + 1] = row + occupied[y * pitch + x + 1];
            }
        }
        Self {
            original,
            size: size.map(|value| value as i32),
            mask,
            bounds,
            occupied,
            preserve_alpha: false,
            texture_origin: [0, 0],
        }
    }

    fn fill(&self, output: &mut [u8], opacity: f64, work: &mut Work<'_>) -> Result<bool, String> {
        let mut changed = false;
        if let Some(model) = self.axis_background(work)? {
            for point in self
                .bounds
                .points()
                .filter(|&point| self.coverage(point) > 0.0)
            {
                let background = model.colors[(point[model.axis] - model.start) as usize]
                    .expect("validated axis background");
                changed |= self.blend(output, point, background, opacity);
            }
            return Ok(changed);
        }
        if let Some(model) = self.continued_structure(work)? {
            for point in self
                .bounds
                .points()
                .filter(|&point| self.coverage(point) > 0.0)
            {
                changed |= self.blend(output, point, model.color(point), opacity);
            }
            return Ok(changed);
        }
        let step = if self.mask.width.max(self.mask.height) <= FULL_PATCH {
            FULL_PATCH
        } else {
            TILE
        };
        for y in (self.bounds.min[1]..self.bounds.max[1]).step_by(step) {
            for x in (self.bounds.min[0]..self.bounds.max[0]).step_by(step) {
                let tile = Region {
                    min: [x, y],
                    max: [
                        (x + step as i32).min(self.bounds.max[0]),
                        (y + step as i32).min(self.bounds.max[1]),
                    ],
                };
                let Some(tile) = self.covered_bounds(tile) else {
                    continue;
                };
                let patch = self.find_patch(tile, work)?;
                for point in tile.points().filter(|&point| self.coverage(point) > 0.0) {
                    let neighbor = if let Some(patch) = patch.filter(|p| p.score <= 5.0) {
                        patch.color(self, point)
                    } else {
                        let estimate = self.directional(point, work)?;
                        match (patch, estimate) {
                            (_, Some((score, color))) if score < -40.0 => color,
                            (Some(patch), _) if patch.score <= 100.0 => patch.color(self, point),
                            (_, Some((_, color))) => color,
                            (Some(patch), None) => patch.color(self, point),
                            (None, None) => {
                                return Err(
                                    "spot repair has insufficient clean nearby context".into()
                                );
                            }
                        }
                    };
                    changed |= self.blend(output, point, neighbor, opacity);
                }
            }
        }
        Ok(changed)
    }

    fn axis_background(&self, work: &mut Work<'_>) -> Result<Option<AxisModel>, String> {
        let ring = Region {
            min: [
                (self.bounds.min[0] - 2).max(0),
                (self.bounds.min[1] - 2).max(0),
            ],
            max: [
                (self.bounds.max[0] + 2).min(self.size[0]),
                (self.bounds.max[1] + 2).min(self.size[1]),
            ],
        };
        let mut columns = vec![None; (ring.max[0] - ring.min[0]) as usize];
        let mut rows = vec![None; (ring.max[1] - ring.min[1]) as usize];
        let mut valid = [true; 2];
        let mut known = 0;
        for point in ring.points() {
            work.charge(1)?;
            if self.coverage(point) > 0.0 {
                continue;
            }
            known += 1;
            let color = self.color(point);
            let [x, y] = [
                (point[0] - ring.min[0]) as usize,
                (point[1] - ring.min[1]) as usize,
            ];
            for (invariant, slot) in valid.iter_mut().zip([&mut columns[x], &mut rows[y]]) {
                if slot.is_some_and(|first| first != color) {
                    *invariant = false;
                }
                *slot = Some(color);
            }
            if valid == [false; 2] {
                return Ok(None);
            }
        }
        if known < 4 {
            return Ok(None);
        }
        for point in self
            .bounds
            .points()
            .filter(|&point| self.coverage(point) > 0.0)
        {
            work.charge(1)?;
            let [x, y] = [
                (point[0] - ring.min[0]) as usize,
                (point[1] - ring.min[1]) as usize,
            ];
            valid[0] &= columns[x].is_some();
            valid[1] &= rows[y].is_some();
            if valid == [false; 2] {
                return Ok(None);
            }
        }
        Ok(valid.iter().position(|&valid| valid).map(|axis| AxisModel {
            axis,
            start: ring.min[axis],
            colors: if axis == 0 { columns } else { rows },
        }))
    }

    fn blend(&self, output: &mut [u8], point: Point, neighbor: Color, opacity: f64) -> bool {
        let index = self.index(point);
        let pixel = &mut output[index..][..4];
        let before: [u8; 4] = pixel.try_into().expect("RGBA pixel");
        let color = straight(neighbor);
        if color[3] == 0 || color == before && color[3] == 255 {
            return false;
        }
        let weight = f64::from(self.coverage(point)) * opacity * f64::from(color[3]) / 255.0;
        if self.preserve_alpha {
            if before[3] == 0 {
                return false;
            }
            for channel in 0..3 {
                let old = f64::from(before[channel]);
                pixel[channel] =
                    ((f64::from(color[channel]) - old).mul_add(weight, old)).round() as u8;
            }
        } else {
            source_over(pixel, &color, weight);
        }
        pixel != before
    }

    fn covered_bounds(&self, tile: Region) -> Option<Region> {
        let (mut min, mut max) = (tile.max, tile.min);
        for [x, y] in tile.points().filter(|&point| self.coverage(point) > 0.0) {
            min = [min[0].min(x), min[1].min(y)];
            max = [max[0].max(x + 1), max[1].max(y + 1)];
        }
        (min[0] < max[0] && min[1] < max[1]).then_some(Region { min, max })
    }

    fn coverage(&self, [x, y]: Point) -> f32 {
        let [left, top] = self.bounds.min;
        if x < left || y < top || x >= self.bounds.max[0] || y >= self.bounds.max[1] {
            return 0.0;
        }
        self.mask.cover[(y - top) as usize * self.mask.width + (x - left) as usize]
    }

    fn occupied(&self, region: Region) -> bool {
        let [left, top] = self.bounds.min;
        let [right, bottom] = self.bounds.max;
        let [x0, y0] = [
            region.min[0].clamp(left, right) - left,
            region.min[1].clamp(top, bottom) - top,
        ];
        let [x1, y1] = [
            region.max[0].clamp(left, right) - left,
            region.max[1].clamp(top, bottom) - top,
        ];
        let pitch = self.mask.width + 1;
        let at = |x: i32, y: i32| self.occupied[y as usize * pitch + x as usize];
        at(x1, y1) + at(x0, y0) > at(x0, y1) + at(x1, y0)
    }

    fn inside(&self, [x, y]: Point) -> bool {
        x >= 0 && y >= 0 && x < self.size[0] && y < self.size[1]
    }
    fn index(&self, [x, y]: Point) -> usize {
        (y as usize * self.size[0] as usize + x as usize) * 4
    }
    fn color(&self, point: Point) -> Color {
        let rgba = &self.original[self.index(point)..][..4];
        let alpha = f64::from(rgba[3]);
        std::array::from_fn(|i| {
            if i == 3 {
                alpha
            } else {
                f64::from(rgba[i]) * alpha / 255.0
            }
        })
    }
}

fn straight(mut color: Color) -> [u8; 4] {
    color[3] = color[3].clamp(0.0, 255.0);
    let scale = if color[3] == 0.0 {
        0.0
    } else {
        255.0 / color[3]
    };
    std::array::from_fn(|i| {
        if i == 3 {
            color[i].round() as u8
        } else {
            (color[i] * scale).round() as u8
        }
    })
}

#[cfg(test)]
mod tests;
