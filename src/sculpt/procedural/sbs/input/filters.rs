use super::super::evaluate::{linear_color, sample16, stored_value};
use super::*;

pub(super) fn label(kind: &str) -> &'static str {
    match kind {
        "uniform" => "Uniform",
        "pixelprocessor" => "Linear gradient",
        "gradient" => "Color ramp",
        "levels" => "Levels",
        "normal" => "SBS normal",
        _ => "SBS node",
    }
}

pub(super) fn parse(
    node: Xml<'_, '_>,
    diagnostics: &mut Diagnostics,
) -> Result<MaterialNode, String> {
    only(node, &["filter", "parameters", "paramsArrays"])?;
    let kind = value(node, "filter")?;
    let params = parameters(child(node, "parameters")?)?;
    match params.number("format", "constantValueInt32", 1_i32)? {
        0 if params
            .values
            .get("format")
            .is_some_and(|(mode, _)| *mode == 0) =>
        {
            diagnostics.loss("An 8-bit SBS component format becomes native floating point")
        }
        0 | 1 => (),
        _ => return Err("unsupported SBS component format; use an integer texture".into()),
    }
    let arrays = child(node, "paramsArrays")?;
    if kind != "gradient" && arrays.is_some() {
        return Err("SBS parameter arrays are supported only for a two-color ramp".into());
    }
    use MaterialNode::*;
    let spec = match kind {
        "uniform" => {
            params.only(&["format", "outputcolor", "colorswitch"])?;
            let rgba = params.vector4("outputcolor", [0.0, 0.0, 0.0, 1.0])?;
            if flag(&params, "colorswitch", true)? {
                Color {
                    color: rgb(rgba, diagnostics)?,
                }
            } else {
                if rgba[3] != 1.0 {
                    return Err("transparent SBS uniform values are unsupported".into());
                }
                Value { value: gray(rgba)? }
            }
        }
        "pixelprocessor" => {
            params.only(&["format", "perpixel", "colorswitch"])?;
            if flag(&params, "colorswitch", true)? {
                return Err(
                    "only grayscale coordinate gradient and random Pixel Processors are supported"
                        .into(),
                );
            }
            let program = params
                .get("perpixel", "dynamicValue")?
                .ok_or("SBS Pixel Processor has no dynamicValue")?;
            pixel_program(program, diagnostics)?
        }
        "gradient" => {
            params.only(&["format", "colorswitch", "interpmode"])?;
            if !flag(&params, "colorswitch", true)?
                || params.number("interpmode", "constantValueInt32", 0_i32)? != 0
            {
                return Err("SBS color ramps require linear RGB interpolation".into());
            }
            let [low, high] = ramp_arrays(
                arrays.ok_or("SBS Gradient map has no color stops")?,
                diagnostics,
            )?;
            Ramp {
                low,
                high,
                method: RampMethod::Sbs,
            }
        }
        "levels" => {
            params.only(&[
                "format",
                "levelinlow",
                "levelinmid",
                "levelinhigh",
                "leveloutlow",
                "levelouthigh",
                "clampinterm",
            ])?;
            if !flag(&params, "clampinterm", true)?
                || gray(params.vector4("levelinmid", [0.5; 4])?)? != 0.5
            {
                return Err(
                    "SBS Levels supports the neutral midpoint and clamped intermediate values"
                        .into(),
                );
            }
            let input_low = gray(params.vector4("levelinlow", [0.0; 4])?)?;
            let input_high = gray(params.vector4("levelinhigh", [1.0; 4])?)?;
            let output_low = gray(params.vector4("leveloutlow", [0.0; 4])?)?;
            let output_high = gray(params.vector4("levelouthigh", [1.0; 4])?)?;
            Levels {
                input_low,
                input_high,
                output_low,
                output_high,
                gamma: 1.0,
            }
        }
        "normal" => {
            params.only(&["format", "intensity", "inversedy", "input2alpha"])?;
            if !flag(&params, "inversedy", false)? || flag(&params, "input2alpha", true)? {
                return Err(
                    "SBS Normal requires OpenGL Y orientation and height in alpha disabled".into(),
                );
            }
            let strength = params.number("intensity", "constantValueFloat1", 1.0_f32)?;
            if !(0.0..=10.0).contains(&strength) {
                return Err("SBS Normal intensity must be between 0 and 10".into());
            }
            Normal {
                strength,
                method: NormalMethod::Sbs,
            }
        }
        _ => return Err(format!("unsupported SBS filter {kind:?}")),
    };
    spec.validate()?;
    Ok(spec)
}

fn flag(params: &Parameters<'_, '_>, name: &str, default: bool) -> Result<bool, String> {
    let Some(value) = params.get(name, "constantValueBool")? else {
        return Ok(default);
    };
    match attr(value)? {
        "0" | "false" => Ok(false),
        "1" | "true" => Ok(true),
        _ => Err(format!("invalid SBS boolean {name:?}")),
    }
}

fn rgb([r, g, b, a]: [f32; 4], diagnostics: &mut Diagnostics) -> Result<String, String> {
    if a != 1.0 || ![r, g, b].into_iter().all(|n| (0.0..=1.0).contains(&n)) {
        return Err("SBS interchange requires opaque RGB colors in the unit range".into());
    }
    let [red, green, blue] =
        [r, g, b].map(|n| (stored_value(Signal::Color, n) * 255.0).round() as u8);
    let color = format!("#{red:02x}{green:02x}{blue:02x}");
    if [r, g, b]
        .into_iter()
        .zip(linear_color(&color))
        .any(|(from, to)| sample16(from).abs_diff(sample16(to)) > 1)
    {
        diagnostics
            .loss("SBS RGB values outside the 8-bit sRGB palette are rounded to editable colors");
    }
    Ok(color)
}

fn gray([r, g, b, _]: [f32; 4]) -> Result<f32, String> {
    if r == g && g == b && (0.0..=1.0).contains(&r) {
        Ok(r)
    } else {
        Err("SBS grayscale settings require equal RGB components in the unit range".into())
    }
}

fn ramp_arrays(node: Xml<'_, '_>, diagnostics: &mut Diagnostics) -> Result<[String; 2], String> {
    only(node, &["paramsArray"])?;
    let array = required(node, "paramsArray")?;
    only(array, &["name", "uid", "paramsArrayCells"])?;
    if value(array, "name")? != "gradientrgba" {
        return Err("unsupported SBS gradient parameter array".into());
    }
    let container = required(array, "paramsArrayCells")?;
    only(container, &["paramsArrayCell"])?;
    let cells = children(container, "paramsArrayCell")
        .take(3)
        .collect::<Vec<_>>();
    let [first, last] = cells.as_slice() else {
        return Err("SBS color ramp requires precisely two stops".into());
    };
    let parse = |cell: Xml<'_, '_>, expected: f32, diagnostics: &mut Diagnostics| {
        only(cell, &["uid", "parameters"])?;
        let values = parameters(Some(required(cell, "parameters")?))?;
        values.only(&["position", "midpoint", "value"])?;
        let location = values.number("position", "constantValueFloat1", -1.0_f32)?;
        let midpoint = values.number("midpoint", "constantValueFloat1", 0.0_f32)?;
        if location != expected || !matches!(midpoint, 0.0 | 0.5) {
            return Err("SBS ramp stops must be at 0 and 1 with a default midpoint".into());
        }
        rgb(values.vector4("value", [0.0; 4])?, diagnostics)
    };
    Ok([
        parse(*first, 0.0, diagnostics)?,
        parse(*last, 1.0, diagnostics)?,
    ])
}

fn pixel_program(
    program: Xml<'_, '_>,
    diagnostics: &mut Diagnostics,
) -> Result<MaterialNode, String> {
    only(program, &["rootnode", "paramNodes"])?;
    let root = number::<u32>(program, "rootnode")?;
    let nodes = required(program, "paramNodes")?;
    only(nodes, &["paramNode"])?;
    let items = children(nodes, "paramNode").take(3).collect::<Vec<_>>();
    let [one, two] = items.as_slice() else {
        return Err("expected a two-node coordinate gradient or random function".into());
    };
    let (source, operation) = if number::<u32>(*one, "uid")? == root {
        (*two, *one)
    } else {
        (*one, *two)
    };
    let source_uid = number::<u32>(source, "uid")?;
    if source_uid == 0
        || root == 0
        || root == source_uid
        || number::<u32>(operation, "uid")? != root
        || value(operation, "type")? != "256"
    {
        return Err("invalid SBS Pixel Processor node identifiers or output type".into());
    }
    for entry in [source, operation] {
        only(
            entry,
            &[
                "uid",
                "function",
                "type",
                "GUILayout",
                "connections",
                "funcDatas",
            ],
        )?;
    }
    if child(source, "connections")?
        .is_some_and(|group| group.children().any(|item| item.is_element()))
    {
        return Err("SBS Pixel Processor source must have no inputs".into());
    }
    let group = required(operation, "connections")?;
    only(group, &["connection"])?;
    let link = required(group, "connection")?;
    only(link, &["identifier", "connRef"])?;
    if number::<u32>(link, "connRef")? != source_uid {
        return Err("SBS Pixel Processor requires a direct source connection".into());
    }
    match (value(source,"function")?,value(source,"type")?,value(operation,"function")?,value(link,"identifier")?) {
        ("get_float2","512","swizzle1","vector") => {
            if function_value(source,"get_float2","constantValueString")? != "$pos" {
                return Err("SBS function inputs and variable references are unsupported".into());
            }
            let axis=match function_value(operation, "swizzle1","constantValueInt32")?{
                "0"=>GradientAxis::Horizontal,
                "1"=>GradientAxis::Vertical,
                _=>return Err("SBS gradient axis must be X or Y".into()),
            };
            Ok(MaterialNode::Gradient{axis})
        }
        ("const_float1","256","rand","a") if child(operation,"funcDatas")?.is_none() => {
            let limit=function_value(source,"const_float1","constantValueFloat1")?.parse::<f32>()
                .map_err(|_|"SBS random maximum must be a scalar")?;
            if !(0.0..=1.0).contains(&limit) {
                return Err("SBS random maximum must be between zero and one".into());
            }
            diagnostics.warn(RANDOM_WARNING);
            Ok(MaterialNode::Random{limit})
        }
        _=> Err("SBS Pixel Processor must extract one position component or sample a random value with a constant maximum".into()),
    }
}

fn function_value<'a>(
    node: Xml<'a, '_>,
    operation: &str,
    kind: &'static str,
) -> Result<&'a str, String> {
    let data = required(node, "funcDatas")?;
    only(data, &["funcData"])?;
    let value_node = required(data, "funcData")?;
    only(value_node, &["name", "constantValue"])?;
    if value(value_node, "name")? != operation {
        return Err("unexpected SBS function parameter".into());
    }
    let constant = required(value_node, "constantValue")?;
    only(constant, &[kind])?;
    value(constant, kind)
}
