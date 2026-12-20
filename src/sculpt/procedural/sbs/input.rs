use std::collections::{HashMap, HashSet};

use roxmltree::{Node as Xml, ParsingOptions};

use super::*;

mod filters;

pub(super) fn read(bytes: &[u8]) -> Result<MaterialSbsImport, String> {
    if bytes.len() > MAX_SBS_BYTES {
        return Err("SBS exceeds the 4 MiB input limit".into());
    }
    if bytes.starts_with(b"PK") || bytes.starts_with(b"7z") {
        return Err("SBS archives are unsupported; open a standalone XML .sbs file".into());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "SBS requires a UTF-8 XML package")?;
    let xml = roxmltree::Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 40_000,
            ..Default::default()
        },
    )
    .map_err(|error| format!("invalid SBS XML: {error}"))?;
    let root = xml.root_element();
    if !root.has_tag_name("package") || root.tag_name().namespace().is_some() {
        return Err("SBS must contain one XML package".into());
    }
    if xml
        .descendants()
        .any(|node| node.is_element() && node.tag_name().namespace().is_some())
    {
        return Err("namespaced SBS extensions are unsupported".into());
    }
    only(
        root,
        &[
            "identifier",
            "formatVersion",
            "updaterVersion",
            "fileUID",
            "versionUID",
            "dependencies",
            "content",
            "attributes",
        ],
    )?;
    if let Some(dependencies) = child(root, "dependencies")? {
        only(dependencies, &["dependency"])?;
        let entries = dependencies
            .children()
            .filter(Xml::is_element)
            .collect::<Vec<_>>();
        if entries.len() > 1 {
            return Err("external SBS packages and resources are unsupported".into());
        }
        for dependency in entries {
            only(
                dependency,
                &["filename", "uid", "type", "fileUID", "versionUID"],
            )?;
            if value(dependency, "filename")? != "?himself"
                || value(dependency, "type")? != "package"
            {
                return Err("external SBS packages, paths and URLs are unsupported".into());
            }
        }
    }
    let content = required(root, "content")?;
    only(content, &["graph", "group"])?;
    for group in children(content, "group") {
        only(group, &["uid", "identifier", "content", "attributes"])?;
        if child(group, "content")?
            .is_some_and(|node| node.children().any(|entry| entry.is_element()))
        {
            return Err("embedded SBS resources and additional graphs are unsupported".into());
        }
    }
    let root_graph = required(content, "graph")?;
    parse_graph(root_graph)
}

fn parse_graph(graph: Xml<'_, '_>) -> Result<MaterialSbsImport, String> {
    only(
        graph,
        &[
            "identifier",
            "uid",
            "graphtype",
            "attributes",
            "paraminputs",
            "graphOutputs",
            "compNodes",
            "baseParameters",
            "GUIObjects",
            "options",
            "root",
        ],
    )?;
    if text(graph, "graphtype")?.is_some_and(|kind| kind != "material") {
        return Err("SBS requires one material graph".into());
    }
    if child(graph, "paraminputs")?
        .is_some_and(|inputs| inputs.children().any(|entry| entry.is_element()))
    {
        return Err("exposed SBS parameter programs are unsupported".into());
    }
    let mut diagnostics = Diagnostics::default();
    if child(graph, "GUIObjects")?
        .is_some_and(|items| items.children().any(|entry| entry.is_element()))
    {
        diagnostics.loss("SBS frames and annotations are omitted");
    }
    let name = value(graph, "identifier")?.to_owned();
    let base = parameters(child(graph, "baseParameters")?)?;
    base.only(&[
        "format",
        "randomseed",
        "outputsize",
        "tiling",
        "pixelsize",
        "pixelratio",
    ])?;
    let seed = base.number("randomseed", "constantValueInt32", 0_u32)?;
    if seed > i32::MAX as u32 {
        return Err("SBS seed must fit a nonnegative signed 32-bit integer".into());
    }
    verify_base(&base, &mut diagnostics)?;
    if let Some(options) = child(graph, "options")? {
        validate_options(options, &mut diagnostics)?;
    }
    let mut material = MaterialGraph::empty(name, seed);
    let declarations = out_declarations(required(graph, "graphOutputs")?)?;
    let comps = required(graph, "compNodes")?;
    only(comps, &["compNode"])?;
    if children(comps, "compNode").take(MAX_NODES + 6).count() > MAX_NODES + 5 {
        return Err("SBS graph exceeds 64 editable nodes and five output bridges".into());
    }
    let mut handles = HashSet::new();
    let mut node_outputs = HashMap::new();
    let mut pending = Vec::new();
    for comp in children(comps, "compNode") {
        only(
            comp,
            &[
                "uid",
                "GUILayout",
                "compOutputs",
                "connections",
                "compImplementation",
                "attributes",
                BYPASS_MARKER,
            ],
        )?;
        let uid = number::<u32>(comp, "uid")?;
        if uid == 0 || !handles.insert(uid) {
            return Err("duplicate or zero SBS component UID".into());
        }
        let id = format!("n{uid}");
        let imp = required(comp, "compImplementation")?;
        only(imp, &["compFilter", "compOutputBridge"])?;
        let links = connections(child(comp, "connections")?)?;
        let bypass_marker = child(comp, BYPASS_MARKER)?;
        if bypass_marker.is_some_and(|node| node.attributes().len() != 1) {
            return Err("Malformed materialcraftDisabled bypass marker in SBS".into());
        }
        let bypassed = match bypass_marker.map(attr).transpose()? {
            None | Some("0") => false,
            Some("1") => true,
            _ => {
                return Err("The materialcraftDisabled bypass marker in SBS must be 0 or 1".into());
            }
        };
        if let Some(bridge) = child(imp, "compOutputBridge")? {
            if child(imp, "compFilter")?.is_some()
                || child(comp, "compOutputs")?.is_some()
                || bypass_marker.is_some()
            {
                return Err("invalid SBS output bridge".into());
            }
            only(bridge, &["output"])?;
            let output = number::<u32>(bridge, "output")?;
            let [connection] = links.as_slice() else {
                return Err("SBS output bridge must have one connection".into());
            };
            if connection.port != "inputNodeOutput" {
                return Err("unsupported SBS output bridge port".into());
            }
            pending.push(Pending::Output(output, connection.clone()));
            continue;
        }
        let filter = required(imp, "compFilter")?;
        let kind = value(filter, "filter")?;
        let spec = filters::parse(filter, &mut diagnostics)
            .map_err(|error| format!("SBS {kind} component {uid}: {error}"))?;
        let ports = required(comp, "compOutputs")?;
        only(ports, &["compOutput"])?;
        let output = required(ports, "compOutput")?;
        only(output, &["uid", "comptype", "identifier"])?;
        if number::<u8>(output, "comptype")? != comp_type(spec.signal()) {
            return Err(format!(
                "SBS component {uid} output type does not match its filter"
            ));
        }
        let handle = number::<u32>(output, "uid")?;
        if handle == 0 || !handles.insert(handle) {
            return Err("duplicate or zero SBS output UID".into());
        }
        node_outputs.insert(uid, (handle, id.clone(), spec.signal()));
        let at = position(comp, &mut diagnostics)?;
        let fallback = if matches!(spec, MaterialNode::Random { .. }) {
            "Random pixels"
        } else {
            filters::label(kind)
        };
        let label = if let Some(attributes) = child(comp, "attributes")? {
            text(attributes, "label")?.unwrap_or(fallback).to_owned()
        } else {
            fallback.to_owned()
        };
        if bypass_marker.is_some() && !spec.supports_bypass() {
            return Err(format!(
                "SBS bypass has no supported passthrough for component {uid} ({kind})"
            ));
        }
        if bypassed {
            diagnostics.warn(BYPASS_PORTABILITY);
        }
        let native_ports = spec.ports();
        for connection in links {
            if connection.port != "input1" || native_ports.len() != 1 {
                return Err(format!(
                    "unsupported SBS port {:?} on {kind}",
                    connection.port
                ));
            }
            pending.push(Pending::Link(id.clone(), connection));
        }
        material.nodes.push(Node {
            id,
            at,
            label,
            spec,
            bypassed,
        });
    }
    let find = |connection: &Connection| -> Result<&(u32, String, Signal), String> {
        node_outputs
            .get(&connection.source)
            .filter(|(out, _, _)| *out == connection.source_output)
            .ok_or_else(|| {
                format!(
                    "invalid SBS connection from UID {} output {}",
                    connection.source, connection.source_output
                )
            })
    };
    let mut assigned = HashSet::new();
    for item in pending {
        match item {
            Pending::Link(node, connection) => {
                let (_, source, _) = find(&connection)?;
                material.links.push(Link {
                    source: source.clone(),
                    node,
                    port: "source".into(),
                });
            }
            Pending::Output(uid, connection) => {
                let (_, source, kind) = find(&connection)?;
                let &(output, channels) = declarations
                    .get(&uid)
                    .ok_or("SBS output bridge refers to an undeclared output")?;
                if !assigned.insert(uid) || *kind != output.kind() || channels != comp_type(*kind) {
                    return Err(
                        "SBS output bridges must be unique and match their usage and channel type"
                            .into(),
                    );
                }
                material.outputs.insert(output, source.clone());
            }
        }
    }
    if assigned.len() != declarations.len() {
        return Err("SBS graph has unconnected declared outputs".into());
    }
    if let Some(root) = child(graph, "root")? {
        validate_root(root, &assigned)?;
    }
    material.validate()?;
    Ok(MaterialSbsImport {
        graph: material,
        diagnostics,
    })
}

fn verify_base(
    parameters: &Parameters<'_, '_>,
    diagnostics: &mut Diagnostics,
) -> Result<(), String> {
    match parameters.number("format", "constantValueInt32", 1_i32)? {
        0 => diagnostics
            .loss("An 8-bit SBS graph's intermediate precision becomes native floating point"),
        1 => (),
        _ => return Err("only 8-bit and 16-bit SBS integer graph formats are supported".into()),
    }
    if parameters.values.contains_key("outputsize") {
        diagnostics.warn("SBS default output size becomes an explicit map export setting in Liris");
    }
    if parameters.values.contains_key("pixelsize") || parameters.values.contains_key("pixelratio") {
        return Err("SBS physical pixel size and pixel aspect overrides are unsupported".into());
    }
    if parameters.number("tiling", "constantValueInt32", 3_i32)? != 3 {
        return Err(
            "only horizontally and vertically tiled SBS texture boundaries are supported".into(),
        );
    }
    Ok(())
}

fn validate_options(node: Xml<'_, '_>, diagnostics: &mut Diagnostics) -> Result<(), String> {
    only(node, &["option"])?;
    let mut seen = false;
    for item in children(node, "option") {
        only(item, &["name", "value"])?;
        if value(item, "name")? != "defaultParentSize" || seen {
            return Err("unsupported or duplicate SBS graph option".into());
        }
        seen = true;
        let raw = value(item, "value")?;
        let (w, h) = raw
            .split_once('x')
            .ok_or("invalid SBS parent output size")?;
        let valid = |part: &str| part.parse::<u8>().is_ok_and(|size| size <= 16);
        if !valid(w) || !valid(h) {
            return Err("invalid SBS parent output size".into());
        }
        if raw != "8x8" {
            diagnostics
                .warn("SBS default output size becomes an explicit map export setting in Liris");
        }
    }
    Ok(())
}

fn validate_root(root: Xml<'_, '_>, declared: &HashSet<u32>) -> Result<(), String> {
    only(root, &["rootOutputs"])?;
    let list = required(root, "rootOutputs")?;
    only(list, &["rootOutput"])?;
    let mut ids = HashSet::new();
    for item in children(list, "rootOutput") {
        only(item, &["output", "format", "usertag"])?;
        let uid = number::<u32>(item, "output")?;
        if !declared.contains(&uid) || !ids.insert(uid) {
            return Err("invalid SBS root output list".into());
        }
        if text(item, "format")?.is_some_and(|format| format != "0") {
            return Err("SBS per-output format overrides are unsupported".into());
        }
    }
    if ids != *declared {
        return Err("SBS root output list omits declared outputs".into());
    }
    Ok(())
}

fn out_declarations(node: Xml<'_, '_>) -> Result<HashMap<u32, (MaterialOutput, u8)>, String> {
    only(node, &["graphoutput"])?;
    let mut out = HashMap::new();
    let mut types = HashSet::new();
    for item in children(node, "graphoutput") {
        only(
            item,
            &[
                "identifier",
                "uid",
                "attributes",
                "usages",
                "group",
                "channels",
            ],
        )?;
        let uid = number::<u32>(item, "uid")?;
        let usages = required(item, "usages")?;
        only(usages, &["usage"])?;
        let usage = required(usages, "usage")?;
        only(usage, &["components", "name"])?;
        let kind = output_kind(value(usage, "name")?)?;
        if value(usage, "components")? != "RGBA" {
            return Err("SBS partial output component routing is unsupported".into());
        }
        if uid == 0
            || !types.insert(super::usage(kind))
            || out.insert(uid, (kind, number(item, "channels")?)).is_some()
        {
            return Err("duplicate or invalid SBS output UID or usage".into());
        }
    }
    Ok(out)
}

fn position(node: Xml<'_, '_>, diagnostics: &mut Diagnostics) -> Result<[i32; 2], String> {
    let Some(layout) = child(node, "GUILayout")? else {
        return Ok([0, 0]);
    };
    let coordinates = floats::<3>(value(layout, "gpos")?)?;
    if coordinates[2] != 0.0
        || coordinates[..2]
            .iter()
            .any(|value| value.abs() > 4096.0 || value.fract() != 0.0)
    {
        diagnostics.loss("SBS node positions were rounded or clamped to the native board");
    }
    Ok([coordinates[0], coordinates[1]].map(|n| n.round().clamp(-4096.0, 4096.0) as i32))
}

#[derive(Clone)]
struct Connection {
    source: u32,
    source_output: u32,
    port: String,
}

enum Pending {
    Link(String, Connection),
    Output(u32, Connection),
}

fn connections(node: Option<Xml<'_, '_>>) -> Result<Vec<Connection>, String> {
    let Some(node) = node else {
        return Ok(Vec::new());
    };
    only(node, &["connection"])?;
    let mut links = Vec::new();
    for link in children(node, "connection") {
        if links.len() == 3 {
            return Err("SBS component has too many input links".into());
        }
        only(link, &["identifier", "connRef", "connRefOutput"])?;
        links.push(Connection {
            source: number(link, "connRef")?,
            source_output: number(link, "connRefOutput")?,
            port: value(link, "identifier")?.to_owned(),
        });
    }
    Ok(links)
}

struct Parameters<'a, 'i> {
    values: HashMap<&'a str, (i32, Xml<'a, 'i>)>,
}

fn parameters<'a, 'i>(node: Option<Xml<'a, 'i>>) -> Result<Parameters<'a, 'i>, String> {
    let mut result = Parameters {
        values: HashMap::new(),
    };
    let Some(node) = node else {
        return Ok(result);
    };
    only(node, &["parameter"])?;
    for parameter in children(node, "parameter") {
        if result.values.len() == 24 {
            return Err("too many SBS component parameters".into());
        }
        only(parameter, &["name", "relativeTo", "paramValue"])?;
        let name = value(parameter, "name")?;
        let mode = text(parameter, "relativeTo")?.map_or(Ok(0), |mode| {
            mode.parse::<i32>()
                .map_err(|_| "invalid SBS parameter mode")
        })?;
        let values = required(parameter, "paramValue")?;
        let mut entries = values.children().filter(Xml::is_element);
        let selected = entries.next().ok_or("empty SBS parameter value")?;
        if entries.next().is_some() || result.values.insert(name, (mode, selected)).is_some() {
            return Err(format!("duplicate SBS parameter or value {name:?}"));
        }
    }
    Ok(result)
}

impl<'a, 'i> Parameters<'a, 'i> {
    fn only(&self, names: &[&str]) -> Result<(), String> {
        if let Some(name) = self.values.keys().find(|name| !names.contains(name)) {
            return Err(format!("unsupported SBS parameter {name:?}"));
        }
        Ok(())
    }

    fn get(&self, name: &str, kind: &str) -> Result<Option<Xml<'a, 'i>>, String> {
        let Some(&(mode, value)) = self.values.get(name) else {
            return Ok(None);
        };
        let size_or_format = matches!(name, "format" | "outputsize");
        if !value.has_tag_name(kind) || mode != 0 && !(size_or_format && matches!(mode, 1 | 2)) {
            return Err(format!(
                "unsupported type or inheritance for SBS parameter {name:?}"
            ));
        }
        Ok(Some(value))
    }

    fn number<T: std::str::FromStr>(
        &self,
        name: &str,
        kind: &str,
        default: T,
    ) -> Result<T, String> {
        self.get(name, kind)?.map_or(Ok(default), |value| {
            attr(value)?
                .parse()
                .map_err(|_| format!("invalid SBS numeric parameter {name:?}"))
        })
    }

    fn vector4(&self, name: &str, default: [f32; 4]) -> Result<[f32; 4], String> {
        self.get(name, "constantValueFloat4")?
            .map_or(Ok(default), |node| floats(attr(node)?))
    }
}

fn children<'a, 'i>(node: Xml<'a, 'i>, name: &'static str) -> impl Iterator<Item = Xml<'a, 'i>> {
    node.children()
        .filter(move |entry| entry.has_tag_name(name))
}

fn child<'a, 'i>(node: Xml<'a, 'i>, name: &'static str) -> Result<Option<Xml<'a, 'i>>, String> {
    let mut entries = children(node, name);
    let first = entries.next();
    if entries.next().is_some() {
        return Err(format!("duplicate SBS {name} element"));
    }
    Ok(first)
}

fn required<'a, 'i>(node: Xml<'a, 'i>, name: &'static str) -> Result<Xml<'a, 'i>, String> {
    child(node, name)?.ok_or_else(|| format!("missing SBS {name} element"))
}

fn text<'a>(node: Xml<'a, '_>, name: &'static str) -> Result<Option<&'a str>, String> {
    child(node, name)?.map(attr).transpose()
}

fn value<'a>(node: Xml<'a, '_>, name: &'static str) -> Result<&'a str, String> {
    attr(required(node, name)?)
}

fn attr<'a>(node: Xml<'a, '_>) -> Result<&'a str, String> {
    if node.children().any(|child| child.is_element()) {
        return Err("nested XML in SBS scalar".into());
    }
    node.attribute("v")
        .filter(|value| value.len() <= 2048)
        .ok_or_else(|| {
            format!(
                "missing or oversized SBS value for {}",
                node.tag_name().name()
            )
        })
}

fn number<T: std::str::FromStr>(node: Xml<'_, '_>, name: &'static str) -> Result<T, String> {
    value(node, name)?
        .parse()
        .map_err(|_| format!("invalid SBS number in {name}"))
}

fn floats<const N: usize>(value: &str) -> Result<[f32; N], String> {
    let mut fields = value.split_ascii_whitespace();
    let mut result = [0.0; N];
    for number in &mut result {
        *number = fields
            .next()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .ok_or("invalid SBS vector")?;
    }
    if fields.next().is_some() {
        return Err("unexpected extra values in SBS vector".into());
    }
    Ok(result)
}

fn only(node: Xml<'_, '_>, allowed: &[&str]) -> Result<(), String> {
    if let Some(child) = node
        .children()
        .find(|entry| entry.is_element() && !allowed.contains(&entry.tag_name().name()))
    {
        return Err(format!(
            "unsupported SBS element {} in {}",
            child.tag_name().name(),
            node.tag_name().name()
        ));
    }
    Ok(())
}
