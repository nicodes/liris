use std::collections::BTreeSet;

use super::{Dict, File, State, Value, get, number, unit};

pub(super) fn get_resource<'a>(
    file: &'a File,
    resources: &'a Dict,
    section: &[u8],
    name: &[u8],
) -> Result<&'a Value, String> {
    let group = get(resources, section).ok_or("missing PDF resource dictionary")?;
    file.resolve(group)?
        .dict()
        .and_then(|dict| get(dict, name))
        .ok_or_else(|| "unknown PDF resource".into())
}

pub(super) fn array<const N: usize>(
    file: &File,
    value: Option<&Value>,
    label: &str,
) -> Result<[f64; N], String> {
    let raw = value.ok_or_else(|| format!("missing PDF {label}"))?;
    let values = file
        .resolve(raw)?
        .array()
        .filter(|items| items.len() == N)
        .ok_or_else(|| format!("invalid PDF {label}"))?;
    let mut result = [0.0; N];
    for (out, item) in result.iter_mut().zip(values) {
        *out = number(Some(file.resolve(item)?), label)?;
    }
    Ok(result)
}

pub(super) fn transparency_group(file: &File, value: &Value) -> Result<(), String> {
    let group = file
        .resolve(value)?
        .dict()
        .ok_or("invalid PDF transparency group")?;
    if get(group, b"S").and_then(Value::name) != Some(b"Transparency")
        || get(group, b"K").is_some_and(|value| !matches!(value, Value::Bool(false)))
        || get(group, b"CS").is_some_and(|value| value.name() != Some(b"DeviceRGB"))
    {
        return Err(
            "PDF transparency group requires normal RGB compositing without knockout".into(),
        );
    }
    Ok(())
}

pub(super) fn graphics(
    file: &File,
    resources: &Dict,
    name: &[u8],
    state: &mut State,
) -> Result<(), String> {
    let gs = file
        .resolve(get_resource(file, resources, b"ExtGState", name)?)?
        .dict()
        .ok_or("invalid PDF graphics state")?;
    for (key, item) in gs {
        let value = file.resolve(item)?;
        match key.as_slice() {
            b"Type" if value.name() == Some(b"ExtGState") => {}
            b"ca" => state.fill_alpha = unit(number(Some(value), "fill opacity")?)?,
            b"CA" => state.stroke_alpha = unit(number(Some(value), "stroke opacity")?)?,
            b"BM" if value.name() == Some(b"Normal") => {}
            b"SMask" if value.name() == Some(b"None") => {}
            b"AIS" | b"OP" | b"op" if matches!(value, Value::Bool(false)) => {}
            b"OPM" if value.number() == Some(0.0) => {}
            _ => {
                return Err(format!(
                    "unsupported PDF graphics state entry /{}",
                    String::from_utf8_lossy(key)
                ));
            }
        }
    }
    Ok(())
}

pub(super) struct Optional {
    listed: BTreeSet<usize>,
    visible: BTreeSet<usize>,
}

impl Optional {
    pub(super) fn read(file: &File, catalog: &Dict) -> Result<Self, String> {
        let Some(root) = get(catalog, b"OCProperties") else {
            return Ok(Self {
                listed: BTreeSet::new(),
                visible: BTreeSet::new(),
            });
        };
        let root = file
            .resolve(root)?
            .dict()
            .ok_or("invalid PDF optional layer catalog")?;
        let listed = refs(file, get(root, b"OCGs"))?;
        let default = file
            .resolve(get(root, b"D").ok_or("PDF optional layers lack a default view")?)?
            .dict()
            .ok_or("invalid PDF optional layer view")?;
        let mut visible = match get(default, b"BaseState").and_then(Value::name) {
            None | Some(b"ON") => listed.clone(),
            Some(b"OFF") => BTreeSet::new(),
            _ => return Err("unsupported default state for PDF optional layers".into()),
        };
        let on = refs(file, get(default, b"ON"))?;
        let off = refs(file, get(default, b"OFF"))?;
        if !on.is_subset(&listed) || !off.is_subset(&listed) || !on.is_disjoint(&off) {
            return Err("invalid PDF optional layer visibility overrides".into());
        }
        visible.extend(on);
        visible.retain(|id| !off.contains(id));
        if let Some(usage) = get(default, b"AS") {
            let usage = file
                .resolve(usage)?
                .array()
                .ok_or("invalid PDF optional layer usage")?;
            for item in usage {
                let entry = file
                    .resolve(item)?
                    .dict()
                    .ok_or("invalid PDF optional layer usage entry")?;
                if get(entry, b"Event").and_then(Value::name) != Some(b"Print") {
                    return Err(
                        "view-dependent PDF optional layer visibility is unsupported".into(),
                    );
                }
            }
        }
        Ok(Self { listed, visible })
    }

    pub(super) fn visible(
        &self,
        file: &File,
        resources: &Dict,
        value: &Value,
    ) -> Result<bool, String> {
        let property = if let Some(name) = value.name() {
            get_resource(file, resources, b"Properties", name)?
        } else {
            value
        };
        self.layer(file, property)
    }

    pub(super) fn layer(&self, file: &File, value: &Value) -> Result<bool, String> {
        let reference = value
            .reference()
            .filter(|id| self.listed.contains(id))
            .ok_or("unknown PDF optional layer")?;
        if get(file.dict(reference)?, b"Type").and_then(Value::name) != Some(b"OCG") {
            return Err("compound optional-layer visibility is outside editable PDF import".into());
        }
        Ok(self.visible.contains(&reference))
    }
}

fn refs(file: &File, value: Option<&Value>) -> Result<BTreeSet<usize>, String> {
    let Some(value) = value else {
        return Ok(BTreeSet::new());
    };
    file.resolve(value)?
        .array()
        .ok_or("invalid PDF optional layer list")?
        .iter()
        .map(|item| {
            item.reference()
                .ok_or_else(|| "PDF optional layer must be indirect".into())
        })
        .collect()
}
