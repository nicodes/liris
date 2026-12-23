use crate::{Document, Layer, LevelLink, LevelProperty};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

const MAX_FORMULA: usize = 240;
const MAX_NODES: usize = 96;
const MAX_LAYERS: usize = 24;
const MAX_RESULT: f64 = 1_000_000.0;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Property {
    X,
    Y,
    Opacity,
    Blur,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Formula {
    source: String,
    #[serde(skip)]
    tree: Node,
}

impl<'de> Deserialize<'de> for Formula {
    fn deserialize<D: serde::Deserializer<'de>>(data: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            source: String,
        }
        let input = Input::deserialize(data)?;
        Formula::parse(input.source).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug)]
enum Node {
    Number(f64),
    Frame,
    Time,
    Value,
    Neg(Box<Node>),
    Binary(u8, Box<Node>, Box<Node>),
    Call(Function, Vec<Node>),
}

#[derive(Clone, Copy, Debug)]
enum Function {
    Sin,
    Cos,
    Abs,
    Min,
    Max,
    Clamp,
}

struct Parser<'a> {
    input: &'a str,
    nodes: usize,
}

impl Formula {
    fn parse(source: String) -> Result<Self, String> {
        if source.is_empty() || source.len() > MAX_FORMULA || !source.is_ascii() {
            return Err(format!(
                "expression must contain 1 to {MAX_FORMULA} ASCII bytes"
            ));
        }
        let mut parser = Parser {
            input: &source,
            nodes: 0,
        };
        let tree = parser.expression(0, 0)?;
        if !parser.input.trim().is_empty() {
            return Err("unexpected text after expression".into());
        }
        Ok(Self { source, tree })
    }
}

impl Parser<'_> {
    fn take(&mut self, byte: u8) -> bool {
        self.input = self.input.trim_start();
        if self.input.as_bytes().first() == Some(&byte) {
            self.input = &self.input[1..];
            true
        } else {
            false
        }
    }

    fn expression(&mut self, precedence: u8, depth: u8) -> Result<Node, String> {
        self.nodes += 1;
        if self.nodes > MAX_NODES || depth > 20 {
            return Err("expression exceeds its complexity limit".into());
        }
        let next = depth + 1;
        let mut left = if self.take(b'-') {
            Node::Neg(Box::new(self.expression(3, next)?))
        } else if self.take(b'(') {
            let node = self.expression(0, next)?;
            if !self.take(b')') {
                return Err("expected closing parenthesis".into());
            }
            node
        } else {
            self.atom(next)?
        };
        loop {
            self.input = self.input.trim_start();
            let Some(operator) = self.input.as_bytes().first().copied() else {
                break;
            };
            let priority = match operator {
                b'+' | b'-' => 1,
                b'*' | b'/' => 2,
                _ => break,
            };
            if priority < precedence {
                break;
            }
            self.input = &self.input[1..];
            left = Node::Binary(
                operator,
                Box::new(left),
                Box::new(self.expression(priority + 1, next)?),
            );
        }
        Ok(left)
    }

    fn atom(&mut self, depth: u8) -> Result<Node, String> {
        let bytes = self.input.as_bytes();
        if bytes
            .first()
            .is_some_and(|b| b.is_ascii_digit() || *b == b'.')
        {
            let len = bytes
                .iter()
                .take_while(|b| b.is_ascii_digit() || **b == b'.')
                .count();
            let value = self.input[..len]
                .parse::<f64>()
                .map_err(|_| "invalid decimal number")?;
            self.input = &self.input[len..];
            return Ok(Node::Number(checked(value)?));
        }
        let len = bytes.iter().take_while(|b| b.is_ascii_alphabetic()).count();
        let name = &self.input[..len];
        self.input = &self.input[len..];
        let (function, count) = match name {
            "frame" => return Ok(Node::Frame),
            "time" => return Ok(Node::Time),
            "value" => return Ok(Node::Value),
            "pi" => return Ok(Node::Number(std::f64::consts::PI)),
            "sin" => (Function::Sin, 1),
            "cos" => (Function::Cos, 1),
            "abs" => (Function::Abs, 1),
            "min" => (Function::Min, 2),
            "max" => (Function::Max, 2),
            "clamp" => (Function::Clamp, 3),
            _ => return Err(format!("unknown expression term {name:?}")),
        };
        if !self.take(b'(') {
            return Err("expected a function argument list".into());
        }
        let mut args = Vec::new();
        for index in 0..count {
            if index > 0 && !self.take(b',') {
                return Err("wrong number of expression arguments".into());
            }
            args.push(self.expression(0, depth)?);
        }
        if !self.take(b')') {
            return Err("wrong number of expression arguments".into());
        }
        Ok(Node::Call(function, args))
    }
}

#[derive(Clone, Copy)]
struct Inputs {
    frame: f64,
    time: f64,
    value: f64,
}

fn checked(value: f64) -> Result<f64, String> {
    if value.abs() <= MAX_RESULT {
        Ok(value)
    } else {
        Err("expression result is nonfinite or exceeds its numeric limit".into())
    }
}

impl Node {
    fn evaluate(&self, input: Inputs) -> Result<f64, String> {
        checked(match self {
            Self::Number(value) => *value,
            Self::Frame => input.frame,
            Self::Time => input.time,
            Self::Value => input.value,
            Self::Neg(value) => -value.evaluate(input)?,
            Self::Binary(operator, a, b) => {
                let a = a.evaluate(input)?;
                let b = b.evaluate(input)?;
                match operator {
                    b'+' => a + b,
                    b'-' => a - b,
                    b'*' => a * b,
                    b'/' => a / b,
                    _ => unreachable!(),
                }
            }
            Self::Call(function, args) => {
                let a = args[0].evaluate(input)?;
                match function {
                    Function::Sin => a.sin(),
                    Function::Cos => a.cos(),
                    Function::Abs => a.abs(),
                    Function::Min => a.min(args[1].evaluate(input)?),
                    Function::Max => a.max(args[1].evaluate(input)?),
                    Function::Clamp => {
                        let low = args[1].evaluate(input)?;
                        let high = args[2].evaluate(input)?;
                        if low > high {
                            return Err("clamp needs an ordered range".into());
                        }
                        a.clamp(low, high)
                    }
                }
            }
        })
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct LayerExpressions {
    #[serde(skip_serializing_if = "Option::is_none")]
    blur: Option<f64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    bindings: BTreeMap<Property, Formula>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    level_links: BTreeMap<LevelProperty, LevelLink>,
}

impl LayerExpressions {
    pub(crate) fn evaluate(
        &self,
        document: &Document,
        id: &str,
        [x, y, opacity]: [&mut f64; 3],
        frame: u32,
        fps: f64,
    ) -> Result<Option<f64>, String> {
        for (property, link) in &self.level_links {
            let value = link.value(document, frame);
            match property {
                LevelProperty::X => *x = value,
                LevelProperty::Y => *y = value,
                LevelProperty::Opacity => *opacity = value,
            }
        }
        let mut blur = self.blur;
        for (property, formula) in &self.bindings {
            let value = match property {
                Property::X => *x,
                Property::Y => *y,
                Property::Opacity => *opacity,
                Property::Blur => blur.unwrap_or(0.0),
            };
            let input = Inputs {
                frame: f64::from(frame),
                time: f64::from(frame) / fps,
                value,
            };
            let output = formula
                .tree
                .evaluate(input)
                .map_err(|e| format!("{} at frame {frame}, {property:?}: {e}", id))?;
            match property {
                Property::X => *x = output,
                Property::Y => *y = output,
                Property::Opacity => *opacity = output.clamp(0.0, 1.0),
                Property::Blur => blur = Some(output.clamp(0.0, 32.0)),
            }
        }
        Ok(blur.filter(|radius| *radius > 0.0))
    }

    pub(crate) fn uses_control(&self, id: &str) -> bool {
        self.level_links.values().any(|link| link.control == id)
    }

    pub(super) fn level_links(&self) -> &BTreeMap<LevelProperty, LevelLink> {
        &self.level_links
    }

    pub(crate) fn has_level_links(&self) -> bool {
        !self.level_links.is_empty()
    }

    pub(super) fn link_level(
        &mut self,
        property: LevelProperty,
        link: LevelLink,
        replace: bool,
    ) -> Result<(), String> {
        if !replace && self.level_links.contains_key(&property) {
            return Err(
                "This property already has an audio level link. Confirm replacement first.".into(),
            );
        }
        self.level_links.insert(property, link);
        Ok(())
    }

    pub(super) fn unlink_level(&mut self, property: LevelProperty) -> Result<(), String> {
        self.level_links
            .remove(&property)
            .map(|_| ())
            .ok_or_else(|| "This property has no audio level link".into())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.blur.is_none() && self.bindings.is_empty() && self.level_links.is_empty()
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ExpressionEdit {
    Set {
        layer: String,
        property: Property,
        source: String,
    },
    Remove {
        layer: String,
        property: Property,
    },
    Blur {
        layer: String,
        radius: Option<f64>,
    },
}

impl Document {
    pub(crate) fn copy_linked_level_state(&mut self, source: &str, target: &str) {
        if let Some(state) = self
            .expressions
            .get(source)
            .filter(|state| state.has_level_links())
            .cloned()
        {
            Arc::make_mut(&mut self.expressions).insert(target.to_owned(), state);
        }
    }

    pub(crate) fn edit_expression(&mut self, edit: ExpressionEdit) -> Result<(), String> {
        let id = match &edit {
            ExpressionEdit::Set { layer, .. }
            | ExpressionEdit::Remove { layer, .. }
            | ExpressionEdit::Blur { layer, .. } => layer,
        };
        self.require_picture(id, "expressions and blur")?;
        crate::groups::Hierarchy::new(self)?.unlocked(self, id)?;
        let map = Arc::make_mut(&mut self.expressions);
        let effects = map.entry(id.clone()).or_default();
        match edit {
            ExpressionEdit::Set {
                property, source, ..
            } => {
                effects.bindings.insert(property, Formula::parse(source)?);
            }
            ExpressionEdit::Remove { property, .. } => {
                if effects.bindings.remove(&property).is_none() {
                    return Err("this property has no expression".into());
                }
            }
            ExpressionEdit::Blur { radius, .. } => {
                effects.blur = radius;
                if radius.is_none() {
                    effects.bindings.remove(&Property::Blur);
                }
            }
        }
        map.retain(|_, effects| !effects.is_empty());
        Ok(())
    }

    pub(crate) fn validate_expressions(&self) -> Result<(), String> {
        if self.expressions.is_empty() {
            return Ok(());
        }
        self.require_timeline()?;
        if self.expressions.len() > MAX_LAYERS {
            return Err(format!(
                "expressions and blur support up to {MAX_LAYERS} layers"
            ));
        }
        for (id, state) in self.expressions.iter() {
            self.require_picture(id, "expressions and blur")?;
            for (property, link) in &state.level_links {
                link.validate(self, *property)?;
                let layer = &self.layers[self.layer_index(id)?];
                if matches!(property, LevelProperty::X | LevelProperty::Y)
                    && layer.keyframes.iter().any(|key| key.motion_path.is_some())
                {
                    return Err(
                        "A motion path and an audio level link cannot both drive position".into(),
                    );
                }
            }
            if state.blur.is_some() && self.is_motion_matte_source(id) {
                return Err(
                    "blur applies to visible picture layers; track matte sources cannot carry blur"
                        .into(),
                );
            }

            if state.is_empty() || state.blur.is_some_and(|n| !(0.0..=32.0).contains(&n)) {
                return Err("blur radius must be within 0 to 32 pixels".into());
            }
            if state.blur.is_none() && state.bindings.contains_key(&Property::Blur) {
                return Err("add Gaussian blur before assigning its expression".into());
            }
        }
        Ok(())
    }

    pub fn inspect_expressions(&self, frame: Option<u32>) -> Result<Value, String> {
        let sampled = frame
            .map(|frame| self.at_frame(frame).map(|doc| doc.inspect()))
            .transpose()?;
        Ok(json!({"layers":self.expressions.as_ref(),"sample":sampled}))
    }

    pub(crate) fn require_no_expression_exchange(&self) -> Result<(), String> {
        if !self.level_controls.is_empty() {
            return Err("Editable exchange cannot preserve audio level controls. Render finished frames or a movie.".into());
        }
        if self.expressions.is_empty() {
            Ok(())
        } else {
            Err("editable exchange cannot preserve expressions or blur. Render finished frames or a movie.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expression_math_is_bounded_and_uses_sampled_native_values() {
        let formula = Formula::parse("clamp(value + 0.15*sin(time*pi), 0, 1)".into()).unwrap();
        let input = Inputs {
            frame: 6.0,
            time: 0.5,
            value: 0.6,
        };
        assert!((formula.tree.evaluate(input).unwrap() - 0.75).abs() < 1e-10);
        assert_eq!(
            Formula::parse("2+3*4".into())
                .unwrap()
                .tree
                .evaluate(input)
                .unwrap(),
            14.0
        );
        for source in [
            "time; print(1)",
            "Math.sin(time)",
            "sqrt(2)",
            "sin(1,2)",
            "2 +",
            "1e9",
        ] {
            assert!(Formula::parse(source.into()).is_err(), "{source}");
        }
        assert!(
            Formula::parse("1/(frame-6)".into())
                .unwrap()
                .tree
                .evaluate(input)
                .is_err()
        );
        assert!(Formula::parse("(".repeat(32) + "1" + &")".repeat(32)).is_err());
    }
}

#[cfg(test)]
mod animation_tests {
    use super::*;
    use crate::AnimationOptions;

    #[test]
    fn expression_apng_samples_changes_between_ordinary_keys() {
        let mut doc = Document::new(10, 10).unwrap();
        doc.edit(&[
            json!({"op":"set_timeline","fps":12,"frames":6}),
            json!({"op":"create","id":"lamp","kind":"rectangle","x":0,"y":0,"width":10,"height":10}),
            json!({"op":"edit_expression","edit":{"kind":"set","layer":"lamp","property":"opacity","source":"0.2+frame/10"}}),
        ]).unwrap();
        let png = doc.render_apng(AnimationOptions::default(), 0).unwrap();
        let index = png.windows(4).position(|chunk| chunk == b"acTL").unwrap();
        assert_eq!(
            u32::from_be_bytes(png[index + 4..index + 8].try_into().unwrap()),
            6
        );
    }
}
