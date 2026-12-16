use std::{collections::BTreeSet, fmt::Write, sync::Arc};

use kurbo::{Affine, BezPath, PathEl, Point};
use serde_json::{Value as Json, json};

use super::{
    PdfBox, display,
    pages::{self, Page},
    parse::{Cursor, Dict, File, Value, get},
};
use crate::{Document, groups::Matrix};

mod gradient;
mod resources;

const MAX_DECODED_BYTES: usize = 4 * 1024 * 1024;
const MAX_SVG_BYTES: usize = 3 * 1024 * 1024;
const MAX_OPERATORS: usize = 70_000;
const MAX_RENDER_NODES: usize = 1800;

pub(crate) fn load(bytes: Vec<u8>, ordinal: usize) -> Result<(Document, Json), String> {
    let file = File::read_illustration(Arc::from(bytes))?;
    let pages = pages::collect(&file)?;
    let page = ordinal
        .checked_sub(1)
        .and_then(|index| pages.get(index))
        .ok_or_else(|| format!("illustration page must be from 1 to {}", pages.len()))?;
    let catalog = file.dict(file.root)?;
    let mut warnings = Vec::new();
    if get(catalog, b"Names").is_some()
        || get(catalog, b"AF").is_some()
        || get(catalog, b"PieceInfo").is_some()
    {
        warnings.push("PDF attachments and application-private editing data are omitted.");
    }
    if !page.annotations.is_empty()
        || !page.widgets.is_empty()
        || get(catalog, b"AcroForm").is_some()
    {
        warnings.push("Annotations and form controls are omitted from Draw artwork.");
    }
    if get(&page.extras, b"Group").is_some() {
        resources::transparency_group(
            &file,
            get(&page.extras, b"Group").expect("checked page group"),
        )?;
    }
    if pages.len() > 1 {
        warnings.push("This import uses the selected PDF page.");
    }
    let mut plan = Reader {
        file: &file,
        definitions: String::new(),
        drawing: String::new(),
        ops: 0,
        rendered: 0,
        decoded: 0,
        tokens: 250_000,
        forms: Vec::new(),
        optional: resources::Optional::read(&file, catalog)?,
        warnings: BTreeSet::new(),
        pending: None,
        open_clips: Vec::new(),
    };
    let mut content = Vec::new();
    for id in &page.contents {
        content.extend(plan.stream(*id)?);
        content.push(b'\n');
    }
    let state = State::default();
    let resources = file
        .resolve(&page.resources)?
        .dict()
        .ok_or("invalid PDF page resources")?;
    plan.read_content(&content, resources, state)?;
    plan.sync_clips(&[]);
    warnings.extend(plan.warnings.iter().copied());
    let PdfBox([left, _, _, top]) = page.crop;
    let (width, height) = page_size(page);
    let transform = Matrix(
        (Affine::new(display(page.crop, page.rotation))
            * Affine::new([1.0, 0.0, 0.0, -1.0, -left, top]))
        .as_coeffs(),
    );
    let mut svg =
        format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\">");
    if !plan.definitions.is_empty() {
        write!(svg, "<defs>{}</defs>", plan.definitions).unwrap();
    }
    svg.push_str("<g transform=\"");
    transform.write_svg(&mut svg);
    write!(svg, "\">{}</g></svg>", plan.drawing).unwrap();
    let document =
        Document::from_svg(&svg).map_err(|error| format!("cannot convert PDF artwork: {error}"))?;
    Ok((
        document,
        json!({"page":ordinal,"pages":pages.len(),"width":width,"height":height,
        "unit":"pt","path_count":plan.rendered,"warnings":warnings}),
    ))
}

fn page_size(page: &Page) -> (f64, f64) {
    let (w, h) = (page.crop.width(), page.crop.height());
    if page.rotation % 180 == 90 {
        (h, w)
    } else {
        (w, h)
    }
}

#[derive(Clone)]
struct State {
    matrix: Affine,
    default_matrix: Affine,
    gradient: Option<gradient::Gradient>,
    pattern_space: bool,
    fill: String,
    stroke: String,
    width: f64,
    cap: &'static str,
    join: &'static str,
    miter: f64,
    dashes: Vec<f64>,
    offset: f64,
    fill_alpha: f64,
    stroke_alpha: f64,
    clips: Vec<usize>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            matrix: Affine::IDENTITY,
            default_matrix: Affine::IDENTITY,
            gradient: None,
            pattern_space: false,
            fill: "#000000".into(),
            stroke: "#000000".into(),
            width: 1.0,
            cap: "butt",
            join: "miter",
            miter: 10.0,
            dashes: Vec::new(),
            offset: 0.0,
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
            clips: Vec::new(),
        }
    }
}

struct Reader<'a> {
    file: &'a File,
    definitions: String,
    drawing: String,
    ops: usize,
    rendered: usize,
    decoded: usize,
    tokens: usize,
    forms: Vec<usize>,
    optional: resources::Optional,
    warnings: BTreeSet<&'static str>,
    pending: Option<Paint>,
    open_clips: Vec<usize>,
}

struct Paint {
    state: State,
    path: BezPath,
    fill: bool,
    stroke: bool,
    even: bool,
}

struct Context {
    state: State,
    stack: Vec<State>,
    path: BezPath,
    pending_clip: Option<bool>,
    marks: Vec<bool>,
}

impl Reader<'_> {
    fn stream(&mut self, id: usize) -> Result<Vec<u8>, String> {
        let data = self.file.stream(id, MAX_DECODED_BYTES - self.decoded)?;
        self.decoded += data.len();
        Ok(data)
    }

    fn read_content(&mut self, data: &[u8], resources: &Dict, state: State) -> Result<(), String> {
        let mut cx = Context {
            state,
            stack: Vec::new(),
            path: BezPath::new(),
            pending_clip: None,
            marks: Vec::new(),
        };
        let mut cursor = Cursor::at(data, 0);
        let mut args = Vec::new();
        while let Some(byte) = cursor.peek() {
            if matches!(
                byte,
                b'/' | b'(' | b'[' | b'<' | b'+' | b'-' | b'.' | b'0'..=b'9'
            ) {
                if args.len() >= 16 {
                    return Err("too many operands in PDF artwork".into());
                }
                args.push(cursor.value(&mut self.tokens)?);
                continue;
            }
            let op = cursor.word()?;
            self.ops += 1;
            if self.ops > MAX_OPERATORS {
                return Err("PDF artwork exceeds the operator budget".into());
            }
            if !cx.marks.contains(&false) || matches!(op, b"BMC" | b"BDC" | b"EMC") {
                self.operation(&mut cx, resources, op, &args)
                    .map_err(|error| {
                        format!(
                            "PDF {} at content byte {}: {error}",
                            String::from_utf8_lossy(op),
                            cursor.pos
                        )
                    })?;
            }
            if self.drawing.len() + self.definitions.len() > MAX_SVG_BYTES {
                return Err("editable PDF artwork exceeds the drawing budget".into());
            }
            args.clear();
        }
        if !args.is_empty()
            || !cx.stack.is_empty()
            || !cx.marks.is_empty()
            || cx.pending_clip.is_some()
            || !cx.path.elements().is_empty()
        {
            return Err("unbalanced PDF artwork graphics, marked content or path".into());
        }
        self.flush()
    }

    fn operation(
        &mut self,
        cx: &mut Context,
        resources: &Dict,
        op: &[u8],
        args: &[Value],
    ) -> Result<(), String> {
        let n = |index| number(args.get(index), "operand");
        let point = |start| Ok::<_, String>(Point::new(n(start)?, n(start + 1)?));
        let arity = |count| {
            if args.len() == count {
                Ok(())
            } else {
                Err("incorrect operand count".to_owned())
            }
        };
        match op {
            b"q" => {
                arity(0)?;
                if cx.stack.len() >= 24 {
                    return Err("PDF graphics state depth exceeded".into());
                }
                cx.stack.push(cx.state.clone());
            }
            b"Q" => {
                arity(0)?;
                if !cx.path.elements().is_empty() {
                    return Err(
                        "changing graphics transforms during path construction is unsupported"
                            .into(),
                    );
                }
                cx.state = cx.stack.pop().ok_or("unbalanced graphics restore")?;
            }
            b"cm" => {
                arity(6)?;
                if !cx.path.elements().is_empty() {
                    return Err(
                        "changing graphics transforms during path construction is unsupported"
                            .into(),
                    );
                }
                cx.state.matrix = checked_transform(
                    cx.state.matrix * Affine::new([n(0)?, n(1)?, n(2)?, n(3)?, n(4)?, n(5)?]),
                )?;
            }
            b"m" => {
                arity(2)?;
                cx.path.move_to(point(0)?);
            }
            b"l" => {
                arity(2)?;
                last_point(&cx.path)?;
                cx.path.line_to(point(0)?);
            }
            b"c" | b"v" | b"y" => {
                let last = last_point(&cx.path)?;
                let (a, b, c) = match op {
                    b"c" => {
                        arity(6)?;
                        (point(0)?, point(2)?, point(4)?)
                    }
                    b"v" => {
                        arity(4)?;
                        (last, point(0)?, point(2)?)
                    }
                    _ => {
                        arity(4)?;
                        let end = point(2)?;
                        (point(0)?, end, end)
                    }
                };
                cx.path.curve_to(a, b, c);
            }
            b"h" => {
                arity(0)?;
                last_point(&cx.path)?;
                cx.path.close_path();
            }
            b"re" => {
                arity(4)?;
                rectangle(&mut cx.path, [n(0)?, n(1)?, n(0)? + n(2)?, n(1)? + n(3)?]);
            }
            b"W" | b"W*" => {
                arity(0)?;
                if cx.pending_clip.replace(op == b"W*").is_some() {
                    return Err("multiple clipping operators on one path".into());
                }
            }
            b"n" | b"f" | b"F" | b"f*" | b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" => {
                arity(0)?;
                if matches!(op, b"s" | b"b" | b"b*") && !cx.path.elements().is_empty() {
                    cx.path.close_path();
                }
                let path = std::mem::take(&mut cx.path);
                if op != b"n" && !path.elements().is_empty() {
                    self.queue(Paint {
                        state: cx.state.clone(),
                        path: path.clone(),
                        fill: !matches!(op, b"S" | b"s"),
                        stroke: matches!(op, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*"),
                        even: op.ends_with(b"*"),
                    })?;
                }
                if let Some(even) = cx.pending_clip.take() {
                    self.clip(&mut cx.state, &path, even)?;
                }
            }
            b"rg" | b"RG" | b"g" | b"G" | b"k" | b"K" => {
                let ink = match op {
                    b"rg" | b"RG" => {
                        arity(3)?;
                        [unit(n(0)?)?, unit(n(1)?)?, unit(n(2)?)?]
                    }
                    b"g" | b"G" => {
                        arity(1)?;
                        [unit(n(0)?)?; 3]
                    }
                    _ => {
                        arity(4)?;
                        let k = unit(n(3)?)?;
                        self.warnings.insert(
                            "DeviceCMYK colors are converted to RGB without a press profile.",
                        );
                        [
                            (1.0 - unit(n(0)?)?) * (1.0 - k),
                            (1.0 - unit(n(1)?)?) * (1.0 - k),
                            (1.0 - unit(n(2)?)?) * (1.0 - k),
                        ]
                    }
                };
                let [r, g, b] = ink.map(|value| (value * 255.0).round() as u8);
                let color = format!("#{r:02x}{g:02x}{b:02x}");
                if op[0].is_ascii_lowercase() {
                    cx.state.fill = color;
                    cx.state.gradient = None;
                    cx.state.pattern_space = false;
                } else {
                    cx.state.stroke = color;
                }
            }
            b"cs" => {
                arity(1)?;
                if name(args.first())? != b"Pattern" {
                    return Err("unsupported PDF fill color space".into());
                }
                cx.state.pattern_space = true;
                cx.state.gradient = None;
            }
            b"scn" => {
                arity(1)?;
                if !cx.state.pattern_space {
                    return Err("unsupported PDF fill color".into());
                }
                cx.state.gradient = Some(gradient::Gradient::read(
                    self.file,
                    resources,
                    name(args.first())?,
                    cx.state.default_matrix,
                )?);
            }
            b"w" => {
                arity(1)?;
                cx.state.width = n(0)?;
                if cx.state.width < 0.0 {
                    return Err("negative stroke width".into());
                }
            }
            b"J" | b"j" => {
                arity(1)?;
                match (op, n(0)?) {
                    (b"J", 0.0) => cx.state.cap = "butt",
                    (b"J", 1.0) => cx.state.cap = "round",
                    (b"J", 2.0) => cx.state.cap = "square",
                    (b"j", 0.0) => cx.state.join = "miter",
                    (b"j", 1.0) => cx.state.join = "round",
                    (b"j", 2.0) => cx.state.join = "bevel",
                    _ => return Err("unsupported stroke join or cap".into()),
                }
            }
            b"M" => {
                arity(1)?;
                cx.state.miter = n(0)?;
                if cx.state.miter < 1.0 {
                    return Err("invalid miter limit".into());
                }
            }
            b"d" => {
                arity(2)?;
                let dashes = args[0]
                    .array()
                    .filter(|items| items.len() <= 32)
                    .ok_or("invalid dash array")?;
                cx.state.dashes = dashes
                    .iter()
                    .map(|dash| number(Some(dash), "dash"))
                    .collect::<Result<_, _>>()?;
                if cx.state.dashes.iter().any(|dash| *dash < 0.0)
                    || !cx.state.dashes.is_empty()
                        && !cx.state.dashes.iter().any(|dash| *dash > 0.0)
                {
                    return Err("invalid dash lengths".into());
                }
                cx.state.offset = n(1)?;
            }
            b"gs" => {
                arity(1)?;
                resources::graphics(self.file, resources, name(args.first())?, &mut cx.state)?;
            }
            b"Do" => {
                arity(1)?;
                if !cx.path.elements().is_empty() {
                    return Err("Form XObject inside an unfinished path".into());
                }
                self.flush()?;
                self.form(resources, name(args.first())?, &cx.state)?;
            }
            b"BMC" | b"BDC" => {
                arity(if op == b"BMC" { 1 } else { 2 })?;
                if cx.marks.len() >= 20 {
                    return Err("PDF marked content nesting exceeds its limit".into());
                }
                let tag = name(args.first())?;
                let visible = if tag == b"OC" {
                    self.optional.visible(
                        self.file,
                        resources,
                        args.get(1)
                            .ok_or("optional content lacks a layer reference")?,
                    )?
                } else {
                    true
                };
                cx.marks.push(visible);
            }
            b"EMC" => {
                arity(0)?;
                cx.marks.pop().ok_or("unbalanced marked content")?;
            }
            b"i" | b"ri" => {
                arity(1)?;
            }
            b"BT" | b"ET" => {
                return Err("PDF text requires outlines before editable Draw import".into());
            }
            b"sh" => return Err("PDF shading is outside the editable Draw import subset".into()),
            _ => return Err("unsupported editable PDF artwork operator".into()),
        }
        if cx.path.elements().len() > 4000 {
            return Err("one PDF artwork path exceeds its anchor budget".into());
        }
        Ok(())
    }

    fn queue(&mut self, item: Paint) -> Result<(), String> {
        if let Some(previous) = self.pending.as_mut()
            && previous.fill
            && !previous.stroke
            && !item.fill
            && item.stroke
            && previous.state.fill_alpha == 1.0
            && item.state.stroke_alpha == 1.0
            && previous.state.matrix == item.state.matrix
            && previous.state.clips == item.state.clips
            && previous.path == item.path
        {
            previous.state.stroke = item.state.stroke;
            previous.state.width = item.state.width;
            previous.state.cap = item.state.cap;
            previous.state.join = item.state.join;
            previous.state.miter = item.state.miter;
            previous.state.dashes = item.state.dashes;
            previous.state.offset = item.state.offset;
            previous.state.stroke_alpha = item.state.stroke_alpha;
            previous.stroke = true;
            return Ok(());
        }
        self.flush()?;
        self.pending = Some(item);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), String> {
        if let Some(item) = self.pending.take() {
            self.paint(&item.state, &item.path, item.fill, item.stroke, item.even)?;
        }
        Ok(())
    }

    fn paint(
        &mut self,
        state: &State,
        path: &BezPath,
        fill: bool,
        stroke: bool,
        even: bool,
    ) -> Result<(), String> {
        if path
            .elements()
            .iter()
            .all(|el| matches!(el, PathEl::MoveTo(_) | PathEl::ClosePath))
        {
            return Ok(());
        }
        if stroke && state.width == 0.0 {
            return Err("device-dependent PDF hairlines cannot remain editable".into());
        }
        if fill && stroke && (state.fill_alpha != 1.0 || state.stroke_alpha != 1.0) {
            self.paint(state, path, true, false, even)?;
            return self.paint(state, path, false, true, even);
        }
        self.rendered += 1;
        if self.rendered > MAX_RENDER_NODES {
            return Err("PDF artwork exceeds the editable path limit".into());
        }
        self.sync_clips(&state.clips);
        let mut gradient_fill = String::new();
        if fill && let Some(gradient) = &state.gradient {
            gradient.write_svg(&mut self.definitions, self.rendered, state.matrix)?;
            gradient_fill = format!("url(#pdf-ramp-{})", self.rendered);
        }
        if fill && state.pattern_space && state.gradient.is_none() {
            return Err("missing PDF gradient pattern".into());
        }
        let fill_color = if !fill {
            "none"
        } else if gradient_fill.is_empty() {
            &state.fill
        } else {
            &gradient_fill
        };
        let stroke_color = if stroke { &state.stroke } else { "none" };
        let opacity = if fill {
            state.fill_alpha
        } else {
            state.stroke_alpha
        };
        write!(self.drawing,"<path id=\"pdf-path-{}\" fill=\"{fill_color}\" stroke=\"{stroke_color}\" opacity=\"{opacity}\" fill-rule=\"{}\" transform=\"",
            self.rendered, if even {"evenodd"} else {"nonzero"}).unwrap();
        Matrix(state.matrix.as_coeffs()).write_svg(&mut self.drawing);
        self.drawing.push('"');
        if stroke {
            write!(self.drawing," stroke-width=\"{}\" stroke-linecap=\"{}\" stroke-linejoin=\"{}\" stroke-miterlimit=\"{}\"",
                state.width,state.cap,state.join,state.miter).unwrap();
            if !state.dashes.is_empty() {
                self.drawing.push_str(" stroke-dasharray=\"");
                for (index, dash) in state.dashes.iter().enumerate() {
                    if index > 0 {
                        self.drawing.push(' ');
                    }
                    write!(self.drawing, "{dash}").unwrap();
                }
                write!(self.drawing, "\" stroke-dashoffset=\"{}\"", state.offset).unwrap();
            }
        }
        write!(self.drawing, " d=\"{}\"/>", path.to_svg()).unwrap();
        Ok(())
    }

    fn sync_clips(&mut self, target: &[usize]) {
        let shared = self
            .open_clips
            .iter()
            .zip(target)
            .take_while(|(left, right)| left == right)
            .count();
        for _ in shared..self.open_clips.len() {
            self.drawing.push_str("</g>");
        }
        for id in &target[shared..] {
            write!(self.drawing, "<g clip-path=\"url(#pdf-clip-{id})\">").unwrap();
        }
        self.open_clips.clear();
        self.open_clips.extend_from_slice(target);
    }

    fn clip(&mut self, state: &mut State, path: &BezPath, even: bool) -> Result<(), String> {
        if state.clips.len() >= 10 || path.elements().len() < 2 {
            return Err("PDF clip geometry is empty or too deeply nested".into());
        }
        let id = self.ops;
        write!(self.definitions,"<clipPath id=\"pdf-clip-{id}\" clipPathUnits=\"userSpaceOnUse\"><path clip-rule=\"{}\" d=\"{}\" transform=\"",
            if even {"evenodd"} else {"nonzero"}, path.to_svg()).unwrap();
        Matrix(state.matrix.as_coeffs()).write_svg(&mut self.definitions);
        self.definitions.push_str("\"/></clipPath>");
        state.clips.push(id);
        Ok(())
    }

    fn form(&mut self, outer: &Dict, name: &[u8], inherited: &State) -> Result<(), String> {
        let id = resources::get_resource(self.file, outer, b"XObject", name)?
            .reference()
            .ok_or("PDF Form XObject must be indirect")?;
        if self.forms.len() >= 8 || self.forms.contains(&id) {
            return Err("recursive or excessively nested PDF Form XObjects".into());
        }
        let form = self.file.dict(id)?;
        if get(form, b"Subtype").and_then(Value::name) != Some(b"Form") {
            return Err(
                "images and non-Form XObjects are outside editable PDF artwork import".into(),
            );
        }
        if let Some(layer) = get(form, b"OC")
            && !self.optional.layer(self.file, layer)?
        {
            return Ok(());
        }
        let bounds = resources::array::<4>(self.file, get(form, b"BBox"), "Form bounds")?;
        if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] {
            return Err("invalid PDF Form bounds".into());
        }
        let transform = if let Some(matrix) = get(form, b"Matrix") {
            Affine::new(resources::array(self.file, Some(matrix), "Form matrix")?)
        } else {
            Affine::IDENTITY
        };
        let resources = if let Some(resources) = get(form, b"Resources") {
            self.file
                .resolve(resources)?
                .dict()
                .ok_or("invalid PDF Form resources")?
        } else {
            outer
        };
        let mut state = inherited.clone();
        state.matrix = checked_transform(state.matrix * transform)?;
        state.default_matrix = state.matrix;
        let mut path = BezPath::new();
        rectangle(&mut path, bounds);
        let transparent = if let Some(group) = get(form, b"Group") {
            resources::transparency_group(self.file, group)?;
            if inherited.fill_alpha != inherited.stroke_alpha {
                return Err("unequal alpha on a PDF transparency group is unsupported".into());
            }
            self.sync_clips(&[]);
            state.fill_alpha = 1.0;
            state.stroke_alpha = 1.0;
            write!(
                self.drawing,
                "<g opacity=\"{}\" style=\"isolation:isolate\">",
                inherited.fill_alpha
            )
            .unwrap();
            true
        } else {
            false
        };
        self.clip(&mut state, &path, false)?;
        self.forms.push(id);
        let data = self.stream(id)?;
        self.read_content(&data, resources, state)?;
        self.forms.pop();
        if transparent {
            self.sync_clips(&[]);
            self.drawing.push_str("</g>");
        }
        Ok(())
    }
}

fn last_point(path: &BezPath) -> Result<Point, String> {
    match path.elements().last() {
        Some(
            PathEl::MoveTo(point)
            | PathEl::LineTo(point)
            | PathEl::QuadTo(_, point)
            | PathEl::CurveTo(_, _, point),
        ) => Ok(*point),
        Some(PathEl::ClosePath) => path
            .elements()
            .iter()
            .rev()
            .find_map(|element| {
                if let PathEl::MoveTo(point) = element {
                    Some(*point)
                } else {
                    None
                }
            })
            .ok_or("path close has no subpath".into()),
        None => Err("PDF path segment has no initial point".into()),
    }
}

fn rectangle(path: &mut BezPath, [x0, y0, x1, y1]: [f64; 4]) {
    path.move_to((x0, y0));
    path.line_to((x1, y0));
    path.line_to((x1, y1));
    path.line_to((x0, y1));
    path.close_path();
}

fn checked_transform(value: Affine) -> Result<Affine, String> {
    let entries = value.as_coeffs();
    Matrix(entries).validate()?;
    if entries.iter().any(|value| value.abs() > 1e7) {
        return Err("PDF artwork transform is outside its numeric range".into());
    }
    Ok(value)
}

fn number(value: Option<&Value>, label: &str) -> Result<f64, String> {
    value
        .and_then(Value::number)
        .filter(|value| value.abs() <= 1e7)
        .ok_or_else(|| format!("invalid numerical PDF {label}"))
}

fn unit(value: f64) -> Result<f64, String> {
    if (0.0..=1.0).contains(&value) {
        Ok(value)
    } else {
        Err("PDF color or alpha must be from zero to one".into())
    }
}

fn name(value: Option<&Value>) -> Result<&[u8], String> {
    value
        .and_then(Value::name)
        .ok_or_else(|| "expected a PDF resource name".into())
}
