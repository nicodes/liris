use std::fmt::{Display, Write};

use super::super::evaluate::{Size, linear_color};
use super::*;

pub(super) fn diagnostics(graph: &MaterialGraph) -> Result<Diagnostics, String> {
    let mut info = Diagnostics::default();
    if graph.seed > i32::MAX as u32 {
        return Err("SBS absolute graph seed must fit a nonnegative signed 32-bit integer".into());
    }
    for node in &graph.nodes {
        match &node.spec {
            MaterialNode::Random { .. } => info.warn(RANDOM_WARNING),
            MaterialNode::Value { .. }
            | MaterialNode::Color { .. }
            | MaterialNode::Gradient { .. }
            | MaterialNode::Ramp {method:RampMethod::Sbs,..} => {}
            MaterialNode::Ramp {..} => info.loss(format!("SBS color ramp {:?} rounds the stops to linear 8-bit values; select the SBS ramp method to preview this explicitly",node.id)),
            MaterialNode::Levels { gamma, .. } if *gamma == 1.0 => {}
            MaterialNode::Normal {
                method: NormalMethod::Sbs,
                strength,
            } if *strength <= 10.0 => {}
            MaterialNode::Levels { .. } => {
                return Err(format!(
                    "SBS file requires gamma 1 on Levels node {:?}",
                    node.id
                ));
            }
            MaterialNode::Normal { .. } => {
                return Err(format!(
                    "SBS file requires the SBS normal method and strength at most 10 on node {:?}",
                    node.id
                ));
            }
            _ => {
                return Err(format!(
                    "material node {:?} has no supported SBS definition; keep this graph in a Liris project",
                    node.id
                ));
            }
        }
    }
    if graph.nodes.iter().any(|node| node.bypassed) {
        info.loss(BYPASS_PORTABILITY);
    }
    check_complete(graph)?;
    info.warn("SBS assigns numeric component IDs and exports with a 256 × 256 default size. Map render size can be selected separately.");
    Ok(info)
}

fn check_complete(graph: &MaterialGraph) -> Result<(), String> {
    let outputs = graph.outputs.keys().copied().collect::<Vec<_>>();
    graph.bake(Size::new(1, 1)?, &outputs).map(|_| ())
}

pub(super) fn write(graph: &MaterialGraph) -> Result<Vec<u8>, String> {
    let mut writer = Writer {
        text: String::new(),
        next: 1,
    };
    writer
        .text
        .push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
    writer.open("package");
    writer.value("identifier", &graph.name);
    writer.value("formatVersion", "1.1.0.202401");
    writer.value("updaterVersion", "0.1.0");
    writer.value("fileUID", 0);
    writer.value("versionUID", 0);
    writer.open("dependencies");
    writer.open("dependency");
    writer.value("filename", "?himself");
    writer.uid();
    writer.value("type", "package");
    writer.value("fileUID", 0);
    writer.value("versionUID", 0);
    writer.close("dependency");
    writer.close("dependencies");
    writer.open("content");
    writer.open("graph");
    writer.value("identifier", &graph.name);
    writer.uid();
    writer.value("graphtype", "material");
    writer.empty("attributes");
    writer.empty("paraminputs");
    writer.open("graphOutputs");
    let mut declared = Vec::new();
    for &output in graph.outputs.keys() {
        writer.open("graphoutput");
        let name = usage(output);
        writer.value("identifier", name);
        let uid = writer.uid();
        declared.push((output, uid));
        writer.open("attributes");
        writer.value("label", name);
        writer.close("attributes");
        writer.open("usages");
        writer.open("usage");
        writer.value("components", "RGBA");
        writer.value("name", name);
        writer.close("usage");
        writer.close("usages");
        writer.value("group", "Material");
        writer.value("channels", comp_type(output.kind()));
        writer.close("graphoutput");
    }
    writer.close("graphOutputs");
    writer.open("compNodes");
    let handles = graph
        .nodes
        .iter()
        .map(|node| (node.id.as_str(), (writer.allocate(), writer.allocate())))
        .collect::<HashMap<_, _>>();
    for node in &graph.nodes {
        let &(uid, port_uid) = &handles[node.id.as_str()];
        writer.open("compNode");
        writer.value("uid", uid);
        if node.bypassed {
            writer.value(BYPASS_MARKER, 1);
        }
        writer.position(node.at);
        writer.open("attributes");
        writer.value("label", &node.label);
        writer.close("attributes");
        writer.open("compOutputs");
        writer.open("compOutput");
        writer.value("uid", port_uid);
        writer.value("comptype", comp_type(node.spec.signal()));
        writer.close("compOutput");
        writer.close("compOutputs");
        if let Some(link) = graph.links.iter().find(|link| link.node == node.id) {
            writer.connection("input1", handles[link.source.as_str()]);
        }
        writer.open("compImplementation");
        writer.filter(&node.spec);
        writer.close("compImplementation");
        writer.close("compNode");
    }
    for (index, &(output, uid)) in declared.iter().enumerate() {
        writer.open("compNode");
        writer.uid();
        let right = graph
            .nodes
            .iter()
            .map(|node| node.at[0])
            .max()
            .unwrap_or(360);
        writer.position([(right + 220).min(4096), 50 + index as i32 * 130]);
        writer.connection("inputNodeOutput", handles[graph.outputs[&output].as_str()]);
        writer.open("compImplementation");
        writer.open("compOutputBridge");
        writer.value("output", uid);
        writer.close("compOutputBridge");
        writer.close("compImplementation");
        writer.close("compNode");
    }
    writer.close("compNodes");
    writer.open("baseParameters");
    writer.parameter("format", "constantValueInt32", 1);
    writer.parameter("randomseed", "constantValueInt32", graph.seed);
    writer.close("baseParameters");
    writer.empty("GUIObjects");
    writer.open("options");
    writer.open("option");
    writer.value("name", "defaultParentSize");
    writer.value("value", "8x8");
    writer.close("option");
    writer.close("options");
    writer.open("root");
    writer.open("rootOutputs");
    for &(_, uid) in &declared {
        writer.open("rootOutput");
        writer.value("output", uid);
        writer.value("format", 0);
        writer.value("usertag", "");
        writer.close("rootOutput");
    }
    writer.close("rootOutputs");
    writer.close("root");
    writer.close("graph");
    writer.close("content");
    writer.close("package");
    if writer.text.len() > MAX_SBS_BYTES {
        return Err("SBS output exceeds 4 MiB".into());
    }
    Ok(writer.text.into_bytes())
}

struct Writer {
    text: String,
    next: u32,
}

impl Writer {
    fn allocate(&mut self) -> u32 {
        let uid = self.next;
        self.next += 1;
        uid
    }

    fn uid(&mut self) -> u32 {
        let uid = self.allocate();
        self.value("uid", uid);
        uid
    }

    fn open(&mut self, name: &str) {
        let _ = write!(self.text, "<{name}>");
    }

    fn close(&mut self, name: &str) {
        let _ = write!(self.text, "</{name}>");
    }

    fn empty(&mut self, name: &str) {
        let _ = write!(self.text, "<{name}/>");
    }

    fn value(&mut self, name: &str, value: impl Display) {
        let _ = write!(self.text, "<{name} v=\"");
        for c in value.to_string().chars() {
            match c {
                '&' => self.text.push_str("&amp;"),
                '<' => self.text.push_str("&lt;"),
                '>' => self.text.push_str("&gt;"),
                '"' => self.text.push_str("&quot;"),
                '\'' => self.text.push_str("&apos;"),
                _ => self.text.push(c),
            }
        }
        self.text.push_str("\"/>");
    }

    fn parameter(&mut self, name: &str, value_type: &str, value: impl Display) {
        self.open("parameter");
        self.value("name", name);
        self.value("relativeTo", 0);
        self.open("paramValue");
        self.value(value_type, value);
        self.close("paramValue");
        self.close("parameter");
    }

    fn position(&mut self, [x, y]: [i32; 2]) {
        self.open("GUILayout");
        self.value("gpos", format_args!("{x} {y} 0"));
        self.close("GUILayout");
    }

    fn connection(&mut self, port: &str, (node, output): (u32, u32)) {
        self.open("connections");
        self.open("connection");
        self.value("identifier", port);
        self.value("connRef", node);
        self.value("connRefOutput", output);
        self.close("connection");
        self.close("connections");
    }

    fn filter(&mut self, kind: &MaterialNode) {
        use MaterialNode::*;
        let name = match kind {
            Value { .. } | Color { .. } => "uniform",
            Gradient { .. } | Random { .. } => "pixelprocessor",
            Ramp { .. } => "gradient",
            Levels { .. } => "levels",
            Normal { .. } => "normal",
            _ => unreachable!("supported SBS export graph"),
        };
        self.open("compFilter");
        self.value("filter", name);
        self.open("parameters");
        match kind {
            Value { value } => {
                self.parameter(
                    "outputcolor",
                    "constantValueFloat4",
                    format_args!("{value} {value} {value} 1"),
                );
                self.parameter("colorswitch", "constantValueBool", 0);
            }
            Color { color } => {
                let [r, g, b] = linear_color(color);
                self.parameter(
                    "outputcolor",
                    "constantValueFloat4",
                    format_args!("{r} {g} {b} 1"),
                );
                self.parameter("colorswitch", "constantValueBool", 1);
            }
            Gradient { .. } | Random { .. } => {
                self.parameter("colorswitch", "constantValueBool", 0);
                self.pixel_processor(kind);
            }
            Levels {
                input_low,
                input_high,
                output_low,
                output_high,
                ..
            } => {
                for (name, value, alpha) in [
                    ("levelinlow", *input_low, 0.0),
                    ("levelinmid", 0.5, 0.5),
                    ("levelinhigh", *input_high, 1.0),
                    ("leveloutlow", *output_low, 0.0),
                    ("levelouthigh", *output_high, 1.0),
                ] {
                    self.parameter(
                        name,
                        "constantValueFloat4",
                        format_args!("{value} {value} {value} {alpha}"),
                    );
                }
                self.parameter("clampinterm", "constantValueBool", 1);
            }
            Normal { strength, .. } => {
                self.parameter("intensity", "constantValueFloat1", *strength);
                self.parameter("inversedy", "constantValueBool", 1);
                self.parameter("input2alpha", "constantValueBool", 0);
            }
            Ramp { .. } => {
                self.parameter("colorswitch", "constantValueBool", 1);
                self.parameter("interpmode", "constantValueInt32", 0);
            }
            _ => unreachable!("supported SBS export graph"),
        }
        self.close("parameters");
        if let Ramp { low, high, .. } = kind {
            self.ramp(low, high);
        }
        self.close("compFilter");
    }

    fn pixel_processor(&mut self, kind: &MaterialNode) {
        let (source_fn, source_type, operation, port) = match kind {
            MaterialNode::Gradient { .. } => ("get_float2", 512, "swizzle1", "vector"),
            MaterialNode::Random { .. } => ("const_float1", 256, "rand", "a"),
            _ => unreachable!("supported Pixel Processor"),
        };
        self.open("parameter");
        self.value("name", "perpixel");
        self.value("relativeTo", 0);
        self.open("paramValue");
        self.open("dynamicValue");
        let source = self.allocate();
        let root = self.allocate();
        self.value("rootnode", root);
        self.open("paramNodes");
        self.open("paramNode");
        self.value("uid", source);
        self.value("function", source_fn);
        self.value("type", source_type);
        self.position([0, 0]);
        self.empty("connections");
        if let MaterialNode::Random { limit } = kind {
            self.fn_value(source_fn, "constantValueFloat1", limit);
        } else {
            self.fn_value(source_fn, "constantValueString", "$pos");
        }
        self.close("paramNode");
        self.open("paramNode");
        self.value("uid", root);
        self.value("function", operation);
        self.value("type", 256);
        self.position([80, 0]);
        self.open("connections");
        self.open("connection");
        self.value("identifier", port);
        self.value("connRef", source);
        self.close("connection");
        self.close("connections");
        if let MaterialNode::Gradient { axis } = kind {
            self.fn_value(
                operation,
                "constantValueInt32",
                u8::from(matches!(axis, GradientAxis::Vertical)),
            );
        }
        self.close("paramNode");
        self.close("paramNodes");
        self.close("dynamicValue");
        self.close("paramValue");
        self.close("parameter");
    }

    fn fn_value(&mut self, operation: &str, kind: &str, value: impl Display) {
        self.open("funcDatas");
        self.open("funcData");
        self.value("name", operation);
        self.open("constantValue");
        self.value(kind, value);
        self.close("constantValue");
        self.close("funcData");
        self.close("funcDatas");
    }

    fn ramp(&mut self, low: &str, high: &str) {
        self.open("paramsArrays");
        self.open("paramsArray");
        self.value("name", "gradientrgba");
        self.uid();
        self.open("paramsArrayCells");
        for (index, color) in [low, high].into_iter().enumerate() {
            let [r, g, b] = linear_color(color);
            self.open("paramsArrayCell");
            self.uid();
            self.open("parameters");
            self.parameter("position", "constantValueFloat1", index);
            self.parameter("midpoint", "constantValueFloat1", 0);
            self.parameter(
                "value",
                "constantValueFloat4",
                format_args!("{r} {g} {b} 1"),
            );
            self.close("parameters");
            self.close("paramsArrayCell");
        }
        self.close("paramsArrayCells");
        self.close("paramsArray");
        self.close("paramsArrays");
    }
}
