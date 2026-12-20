use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["find-similar"];

pub(crate) fn describe() -> Value {
    json!({
        "verb":"find-similar",
        "syntax":"liris draw find-similar PROJECT ID|@selection --by CRITERION --if-revision N",
        "arguments":[argument("project","project-file",true),argument("id","layer-id-or-saved-selection",true)],
        "options":[option("by","saved-layer-criterion",true),option("if-revision","nonnegative-integer",true)],
        "criteria":liris::DRAW_SIMILAR_CRITERIA,
        "behavior":"Returns reusable layer IDs in bottom-to-top stack order, including the reference. The query does not edit the project or saved selection. Hidden or locked matches are reported and excluded from the IDs.",
        "limits":"Compares exact saved leaf properties, not composited group color, opacity, blend or rendered stroke size. Fill matching uses solid colors or None. Stroke weight is the saved width, or 0 when the layer has no stroke. Guides, masks, instances and compound internals are excluded.",
        "examples":["liris draw find-similar poster.json @selection --by fill --if-revision 9"],
        "batch_example":[{"op":"set","id":"first","opacity":0.75},{"op":"set","id":"second","opacity":0.75}],
    })
}

pub(crate) fn run(args: &[String]) -> Result<Option<Value>> {
    let [file, id, flags @ ..] = args else {
        return Err("Provide a project and reference layer ID".into());
    };
    let mut pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err("Similarity options require flag and value pairs".into());
    }
    let (mut by, mut revision) = (None, None);
    for pair in &mut pairs {
        match pair[0].as_str() {
            "--by" if by.is_none() => by = Some(pair[1].as_str()),
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse::<u64>().map_err(|_| "Invalid revision")?);
            }
            _ => return Err(format!("Unknown or repeated flag {}", pair[0])),
        }
    }
    liris::ProjectFile::new(file)
        .find_similar_draw_layers(
            id,
            by.ok_or("Specify --by")?,
            revision.ok_or("Specify --if-revision")?,
        )
        .map(Some)
        .map_err(|error| error.to_string())
}
