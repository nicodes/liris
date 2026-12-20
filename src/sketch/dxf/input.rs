use std::collections::{HashMap, HashSet};

use super::{
    pairs::{self, Pair, *},
    *,
};
use crate::sketch::{
    detail::{Block, Hatch, Instance, Measurement, MeasurementKind, OutlineRef, Record},
    solve::ResolvedGeometry,
};

pub(in crate::sketch::dxf) mod hatch;
mod primitives;

pub(super) fn read(bytes: &[u8]) -> Result<SketchDxfImport, String> {
    let groups = pairs::read(bytes)?;
    let sections = sections(&groups)?;
    let mut diagnostics = Diagnostics::default();
    let (unit, factor) = model_units(
        sections.get("HEADER").copied().unwrap_or_default(),
        &mut diagnostics,
    )?;
    let mut drawing = Drawing {
        sketch: Sketch::new(unit),
        factor,
        diagnostics,
        layers: HashMap::new(),
        blocks: HashMap::new(),
        handles: HashMap::new(),
        primitives: HashMap::new(),
        template_layer: None,
        styles: HashMap::new(),
    };
    drawing.sketch.layers.clear();
    let tables = sections.get("TABLES").copied().unwrap_or_default();
    drawing.read_layers(tables)?;
    drawing.read_styles(tables)?;
    drawing.ensure_layer("0")?;
    drawing.read_blocks(sections.get("BLOCKS").copied().unwrap_or_default())?;
    let entities = sections
        .get("ENTITIES")
        .ok_or("DXF is missing its ENTITIES section")?;
    let records = records(entities).collect::<Vec<_>>();
    if records.len() > 4096 {
        return Err("DXF model record count exceeds 4096".into());
    }
    let mut annotations = Vec::new();
    let mut seen_layer = None;
    let mut earlier_layers = HashSet::new();
    for record in records {
        let context = || {
            format!(
                "DXF {} {}",
                record.kind,
                get(record.data, 5).unwrap_or("(without handle)")
            )
        };
        if integer(record.data, 67, 0)? != 0
            || get(record.data, 410).is_some_and(|space| !space.eq_ignore_ascii_case("Model"))
        {
            drawing
                .diagnostics
                .loss("Paper-space entities and layouts are omitted");
            continue;
        }
        let layer = get(record.data, 8).unwrap_or("0");
        if seen_layer != Some(layer) && !earlier_layers.insert(layer) {
            drawing
                .diagnostics
                .warn("Model records are grouped by drawing layer");
        }
        seen_layer = Some(layer);
        drawing.appearance(record.data)?;
        let result = match record.kind {
            "LINE" | "CIRCLE" | "ARC" | "LWPOLYLINE" => drawing
                .add_primitive(record.kind, record.data, None)
                .map(|_| ()),
            "INSERT" => drawing.insert(record.data),
            "DIMENSION" | "HATCH" => {
                annotations.push(record);
                continue;
            }
            _ => Err(format!("unsupported model-space entity {}", record.kind)),
        };
        result.map_err(|error| format!("{}: {error}", context()))?;
    }
    for record in annotations {
        let result = if record.kind == "DIMENSION" {
            drawing.measurement(record.data)
        } else {
            drawing.hatch(record.data)
        };
        result.map_err(|error| {
            format!(
                "DXF {} {}: {error}",
                record.kind,
                get(record.data, 5).unwrap_or("(without handle)")
            )
        })?;
    }
    drawing.sketch.validate()?;
    Ok(SketchDxfImport {
        sketch: drawing.sketch,
        diagnostics: drawing.diagnostics,
        version: None,
    })
}

fn sections<'a, 'p>(groups: &'p [Pair<'a>]) -> Result<HashMap<&'a str, &'p [Pair<'a>]>, String> {
    let mut input = groups;
    let mut output = HashMap::new();
    while let Some(Pair(code, value)) = input.first().copied() {
        input = &input[1..];
        if code == 999 {
            continue;
        }
        if (code, value.trim()) == (0, "EOF") {
            if input.iter().any(|pair| pair.0 != 999) {
                return Err("DXF contains data after EOF".into());
            }
            return Ok(output);
        }
        if (code, value.trim()) != (0, "SECTION") {
            return Err("expected a DXF SECTION record".into());
        }
        let Some(Pair(2, name)) = input.first().copied() else {
            return Err("DXF SECTION requires a section name".into());
        };
        input = &input[1..];
        let end = input
            .iter()
            .position(|pair| pair.0 == 0 && pair.1.trim() == "ENDSEC")
            .ok_or("DXF SECTION has no ENDSEC")?;
        if output.insert(name.trim(), &input[..end]).is_some() {
            return Err(format!("duplicate DXF section {name:?}"));
        }
        input = &input[end + 1..];
    }
    Err("DXF is missing EOF".into())
}

fn model_units(
    header: &[Pair<'_>],
    diagnostics: &mut Diagnostics,
) -> Result<(SketchUnit, f64), String> {
    let variable = |name: &str| {
        header
            .iter()
            .position(|pair| pair.0 == 9 && pair.1.trim() == name)
            .and_then(|index| header.get(index + 1))
    };
    if let Some(Pair(1, version)) = variable("$ACADVER")
        && !matches!(
            version.trim(),
            "AC1009"
                | "AC1012"
                | "AC1014"
                | "AC1015"
                | "AC1018"
                | "AC1021"
                | "AC1024"
                | "AC1027"
                | "AC1032"
        )
    {
        return Err(format!("unsupported DXF version {version:?}"));
    }
    let unit = match variable("$INSUNITS") {
        Some(Pair(70, value)) => value
            .trim()
            .parse::<u8>()
            .map_err(|_| "invalid DXF $INSUNITS")?,
        Some(_) => return Err("invalid DXF $INSUNITS group".into()),
        None => 0,
    };
    use SketchUnit::*;
    Ok(match unit {
        0 => {
            diagnostics
                .loss("The file has no model unit. Coordinates are interpreted as millimetres");
            (Millimetres, 1.0)
        }
        1 => (Inches, 25.4),
        4 => (Millimetres, 1.0),
        5 => (Centimetres, 10.0),
        2 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 | 16 => {
            diagnostics.warn("The source unit was converted to a millimetre display while preserving physical size");
            let factor = match unit {
                2 => 304.8,
                6 => 1000.0,
                7 => 1e6,
                8 => 0.000_025_4,
                9 => 0.0254,
                10 => 914.4,
                11 => 1e-7,
                12 => 1e-6,
                13 => 0.001,
                14 => 100.0,
                15 => 1e4,
                16 => 1e5,
                _ => unreachable!(),
            };
            (Millimetres, factor)
        }
        _ => return Err(format!("unsupported DXF model unit code {unit}")),
    })
}

struct Drawing {
    sketch: Sketch,
    factor: f64,
    diagnostics: Diagnostics,
    layers: HashMap<String, String>,
    blocks: HashMap<String, usize>,
    handles: HashMap<String, String>,
    primitives: HashMap<String, ResolvedGeometry>,
    template_layer: Option<String>,
    styles: HashMap<String, i32>,
}

impl Drawing {
    fn read_layers(&mut self, data: &[Pair<'_>]) -> Result<(), String> {
        for record in records(data).filter(|record| record.kind == "LAYER") {
            let name = get(record.data, 2).ok_or("DXF LAYER missing its name")?;
            checked_name(name)?;
            let flags = integer(record.data, 70, 0)?;
            let aci = integer(record.data, 62, 7)?;
            let true_color = integer(record.data, 420, -1)?;
            let key = name.to_lowercase();
            if self.layers.contains_key(&key) {
                return Err(format!("duplicate DXF layer {name:?}"));
            }
            if flags & 16 != 0 {
                return Err(format!("external DXF layer {name:?} is unsupported"));
            }
            if !get(record.data, 6).is_none_or(|value| value.eq_ignore_ascii_case("Continuous")) {
                self.diagnostics
                    .loss("Custom layer linetypes become continuous");
            }
            if !matches!(integer(record.data, 370, -3)?, -3..=-1) {
                self.diagnostics
                    .loss("Custom layer lineweights are omitted");
            }
            if flags & 2 != 0
                || integer(record.data, 290, 1)? == 0 && !name.eq_ignore_ascii_case("Defpoints")
            {
                self.diagnostics
                    .loss("Layer plotting and per-viewport visibility settings are omitted");
            }
            let rgb = if true_color == -1 {
                if aci.unsigned_abs() == 7 {
                    self.diagnostics
                        .warn("Adaptive DXF foreground is mapped to a dark sketch layer color");
                }
                aci_color(aci.unsigned_abs())?
            } else if (0..=0xFF_FF_FF).contains(&true_color) {
                true_color as u32
            } else {
                return Err("invalid DXF layer true color".into());
            };
            self.add_layer(
                name,
                format!("#{rgb:06x}"),
                aci >= 0 && flags & 1 == 0,
                flags & 4 != 0,
            )?;
        }
        Ok(())
    }

    fn read_styles(&mut self, data: &[Pair<'_>]) -> Result<(), String> {
        for record in records(data).filter(|record| record.kind == "DIMSTYLE") {
            if let Some(name) = get(record.data, 2) {
                self.styles
                    .insert(name.to_lowercase(), integer(record.data, 271, 2)?);
            }
        }
        Ok(())
    }

    fn add_layer(
        &mut self,
        name: &str,
        color: String,
        visible: bool,
        locked: bool,
    ) -> Result<String, String> {
        if self.sketch.layers.len() == MAX_LAYERS {
            return Err(format!("DXF exceeds the {MAX_LAYERS} sketch layer limit"));
        }
        let id = format!("dxf-layer-{}", self.sketch.layers.len() + 1);
        self.sketch.layers.push(Layer {
            id: id.clone(),
            name: name.to_owned(),
            color,
            visible,
            locked,
        });
        self.layers.insert(name.to_lowercase(), id.clone());
        Ok(id)
    }

    fn ensure_layer(&mut self, name: &str) -> Result<String, String> {
        if let Some(id) = self.layers.get(&name.to_lowercase()) {
            return Ok(id.clone());
        }
        checked_name(name)?;
        if name != "0" {
            self.diagnostics
                .warn("Undeclared entity layers received default drawing settings");
        }
        self.add_layer(name, "#263242".into(), true, false)
    }

    fn templates(&mut self) -> Result<String, String> {
        if let Some(id) = &self.template_layer {
            return Ok(id.clone());
        }
        let base = "DXF source geometry";
        let mut name = base.to_owned();
        for suffix in 2..=MAX_LAYERS + 1 {
            let Some(id) = self.layers.get(&name.to_lowercase()) else {
                break;
            };
            let layer = self.sketch.layer(id)?;
            if !layer.visible && !layer.locked {
                self.template_layer = Some(id.clone());
                return Ok(id.clone());
            }
            name = format!("{base} {suffix}");
        }
        let id = self.add_layer(&name, "#ffffff".into(), false, false)?;
        self.template_layer = Some(id.clone());
        Ok(id)
    }

    fn appearance(&mut self, data: &[Pair<'_>]) -> Result<(), String> {
        if integer(data, 62, 256)? != 256 || get(data, 420).is_some() || get(data, 430).is_some() {
            self.diagnostics
                .loss("Entity-level color and block color overrides use the drawing layer color");
        }
        if !get(data, 6).is_none_or(|value| value.eq_ignore_ascii_case("BYLAYER"))
            || !matches!(integer(data, 370, -1)?, -3..=-1)
            || get(data, 440).is_some()
        {
            self.diagnostics
                .loss("Entity linetypes, lineweights and transparency overrides are omitted");
        }
        if integer(data, 60, 0)? != 0 {
            return Err("invisible entity overrides are unsupported; use hidden layers".into());
        }
        Ok(())
    }

    fn add_geometry(
        &mut self,
        resolved: ResolvedGeometry,
        layer: String,
        handle: Option<&str>,
    ) -> Result<String, String> {
        if self.sketch.entities.len() == MAX_ENTITIES {
            return Err(format!(
                "DXF exceeds the {MAX_ENTITIES} sketch entity limit"
            ));
        }
        let id = format!("dxf-entity-{}", self.sketch.entities.len() + 1);
        if let Some(handle) = handle {
            self.add_handle(handle, &id)?;
        }
        let geometry = match resolved {
            ResolvedGeometry::Line { from, to } => Geometry::Line {
                from: literal(from),
                to: literal(to),
            },
            ResolvedGeometry::Arc { arc } => Geometry::Arc {
                center: literal(arc.center),
                radius: Measure::Literal(arc.radius),
                start_angle: arc.start_angle,
                sweep_angle: arc.sweep_angle,
            },
            ResolvedGeometry::Circle { center, radius } => Geometry::Circle {
                center: literal(center),
                radius: Measure::Literal(radius),
            },
            ResolvedGeometry::Rectangle {
                origin,
                width,
                height,
            } => Geometry::Rectangle {
                origin: literal(origin),
                width: Measure::Literal(width),
                height: Measure::Literal(height),
            },
        };
        self.primitives.insert(id.clone(), resolved);
        self.sketch.entities.push(Entity {
            id: id.clone(),
            layer,
            geometry,
        });
        Ok(id)
    }

    fn add_handle(&mut self, handle: &str, id: &str) -> Result<(), String> {
        if handle.len() > 16 || u64::from_str_radix(handle, 16).is_err() {
            return Err(format!("invalid DXF handle {handle:?}"));
        }
        if self
            .handles
            .insert(handle.to_ascii_uppercase(), id.to_owned())
            .is_some()
        {
            return Err(format!("duplicate DXF handle {handle}"));
        }
        Ok(())
    }

    fn add_primitive(
        &mut self,
        kind: &str,
        data: &[Pair<'_>],
        template: Option<&str>,
    ) -> Result<String, String> {
        let resolved = primitives::geometry(kind, data, self.factor)?;
        let layer = match template {
            Some(id) => id.to_owned(),
            None => self.ensure_layer(get(data, 8).unwrap_or("0"))?,
        };
        self.add_geometry(resolved, layer, get(data, 5))
    }

    fn read_blocks(&mut self, data: &[Pair<'_>]) -> Result<(), String> {
        let mut records = records(data);
        while let Some(record) = records.next() {
            if record.kind != "BLOCK" {
                return Err("expected a BLOCK record in the DXF BLOCKS section".into());
            }
            let name = get(record.data, 2).ok_or("DXF BLOCK missing name")?;
            let special = name.starts_with('*');
            let flags = integer(record.data, 70, 0)?;
            let is_layout = name.to_ascii_uppercase().starts_with("*PAPER_SPACE")
                || name.eq_ignore_ascii_case("*MODEL_SPACE");
            let is_dimension = name.to_ascii_uppercase().starts_with("*D");
            if special && !is_layout && !is_dimension {
                return Err(format!(
                    "unsupported anonymous or special DXF block {name:?}"
                ));
            }
            if !special && flags & (4 | 8 | 16 | 32 | 64) != 0 {
                return Err(format!("external DXF block {name:?} is unsupported"));
            }
            let mut members = Vec::new();
            loop {
                let child = records.next().ok_or("DXF BLOCK missing ENDBLK")?;
                if child.kind == "ENDBLK" {
                    break;
                }
                if is_layout && name.to_ascii_uppercase().starts_with("*PAPER_SPACE") {
                    self.diagnostics
                        .loss("Paper-space entities and layouts are omitted");
                }
                if special {
                    continue;
                }
                self.appearance(child.data)?;
                if get(child.data, 8).is_some_and(|layer| layer != "0") {
                    self.diagnostics
                        .loss("Per-member DXF block layers use the instance drawing layer");
                }
                let template = self.templates()?;
                members.push(self.add_primitive(child.kind, child.data, Some(&template))?);
                if members.len() > 64 {
                    return Err("DXF block exceeds 64 member primitives".into());
                }
            }
            if special {
                continue;
            }
            if self.sketch.details.blocks.len() == 64 {
                return Err("DXF exceeds 64 block definitions".into());
            }
            if members.is_empty() {
                return Err(format!("DXF block {name:?} has no supported members"));
            }
            planar(record.data, &[30])?;
            let id = format!("dxf-block-{}", self.sketch.details.blocks.len() + 1);
            let base = literal(point(record.data, 10, self.factor)?);
            if self
                .blocks
                .insert(name.to_lowercase(), self.sketch.details.blocks.len())
                .is_some()
            {
                return Err(format!("duplicate DXF block {name:?}"));
            }
            self.sketch.details.blocks.push(Record {
                id,
                spec: Block {
                    name: name.to_owned(),
                    base,
                    members,
                },
            });
        }
        Ok(())
    }

    fn insert(&mut self, data: &[Pair<'_>]) -> Result<(), String> {
        planar(data, &[30])?;
        let name = get(data, 2).ok_or("DXF INSERT missing block name")?;
        let index = self
            .blocks
            .get(&name.to_lowercase())
            .ok_or_else(|| format!("unknown DXF block {name:?}"))?;
        let block = self.sketch.details.blocks[*index].id.clone();
        let scale = optional(data, 41, 1.0)?;
        if !close(scale, optional(data, 42, 1.0)?)
            || !close(scale, optional(data, 43, 1.0)?)
            || scale <= 0.0
            || integer(data, 66, 0)? != 0
            || integer(data, 70, 1)? != 1
            || integer(data, 71, 1)? != 1
        {
            return Err("DXF INSERT requires uniform positive scale and a single instance without attributes".into());
        }
        let layer = self.ensure_layer(get(data, 8).unwrap_or("0"))?;
        let id = format!("dxf-instance-{}", self.sketch.details.instances.len() + 1);
        if let Some(handle) = get(data, 5) {
            self.add_handle(handle, &id)?;
        }
        self.sketch.details.instances.push(Record {
            id,
            spec: Instance {
                layer,
                block,
                at: literal(point(data, 10, self.factor)?),
                scale,
                rotation: optional(data, 50, 0.0)?,
            },
        });
        if self.sketch.details.instances.len() > 128 {
            return Err("DXF exceeds 128 block instances".into());
        }
        Ok(())
    }
}

fn aci_color(index: u32) -> Result<u32, String> {
    let base = [
        0, 0xff0000, 0xffff00, 0x00ff00, 0x00ffff, 0x0000ff, 0xff00ff, 0x263242, 0x808080, 0xc0c0c0,
    ];
    if index < 10 {
        return Ok(base[index as usize]);
    }
    if (250..=255).contains(&index) {
        return Ok([0x33, 0x50, 0x69, 0x82, 0xbe, 0xff][index as usize - 250] * 0x010101);
    }
    if index > 255 {
        return Err("invalid DXF layer color index".into());
    }
    let hue = (index - 10) / 10;
    let tone = (index - 10) % 10;
    let value = [255, 165, 127, 76, 38][(tone / 2) as usize];
    let floor = if tone % 2 == 1 { value / 2 } else { 0 };
    let rising = floor + (value - floor) * (hue % 4) / 4;
    let falling = value - (value - floor) * (hue % 4) / 4;
    let [r, g, b] = match hue / 4 {
        0 => [value, rising, floor],
        1 => [falling, value, floor],
        2 => [floor, value, rising],
        3 => [floor, falling, value],
        4 => [rising, floor, value],
        _ => [value, floor, falling],
    };
    Ok(r << 16 | g << 8 | b)
}
