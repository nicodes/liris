use liris::{PhotoCatalogFieldEdit, Snapshot};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, option, read_source};

pub(crate) const MAX_BODY: usize = 24 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PreviewRequest {
    pub revision: u64,
    pub edit: PhotoCatalogFieldEdit,
}

pub(crate) fn options() -> Vec<Value> {
    vec![option("spec", "photo-catalog-fields-json-or-stdin", true)]
}

pub(crate) const SET_EXAMPLE: &str = r#"shoot.json --spec '{"action":"set","id":"ridge","fields":{"title":"Spring survey","keywords":["field","ridge"]}}' --if-revision 2"#;
pub(crate) const COPY_EXAMPLE: &str = r#"shoot.json --spec '{"action":"copy","source":"ridge","targets":["harbor","orchard"],"fields":["title","keywords"]}' --if-revision 3"#;

pub(crate) fn help() -> Value {
    json!({
        "read":"Use photo photos to read the editorial field object and stable photo IDs.",
        "fields":["title","caption","creator","copyright","keywords"],
        "set":"Patch one photo. Omitted fields stay unchanged. Use null to clear any field; an empty keyword array also clears keywords.",
        "copy":"Transfer only the selected fields from a saved catalog photo. Empty source fields clear those destination fields. Keyword lists replace existing lists and retain order.",
        "preview":"Read-only preview of the before and after values per destination.",
        "apply":"One guarded undoable edit. Applying unchanged fields is refused.",
        "virtual_copies":"New variants start with the selected photo's saved editorial values and can change independently.",
        "privacy":"Editorial fields stay in the saved catalog. This operation does not read embedded camera metadata or add metadata to image or XMP exports.",
        "limits":{"maximum_input_bytes":MAX_BODY,"maximum_targets":liris::PHOTO_FIELDS_MAX_TARGETS,
           "single_line_characters":liris::PHOTO_FIELD_TEXT_LIMIT,"caption_characters":liris::PHOTO_FIELD_CAPTION_LIMIT,
           "maximum_unique_keywords":liris::PHOTO_FIELDS_MAX_KEYWORDS,"keyword_characters":liris::PHOTO_FIELD_KEYWORD_LIMIT},
        "batch_example":{"op":"edit_photo_catalog_fields","edit":{"action":"set","id":"ridge","fields":{"title":"Spring survey"}}}
    })
}

fn decode_spec(args: &[String]) -> Result<Vec<u8>> {
    let [spec_flag, spec] = args else {
        return Err("Supply --spec JSON or --spec - for stdin".into());
    };
    if spec_flag != "--spec" {
        return Err("Supply --spec JSON or --spec - for stdin".into());
    }
    if spec == "-" {
        return read_source(spec, MAX_BODY, "Photo catalog fields");
    }
    if spec.len() > MAX_BODY {
        return Err(format!(
            "Photo catalog fields JSON exceeds {MAX_BODY} bytes"
        ));
    }
    Ok(spec.as_bytes().to_vec())
}

pub(crate) fn preview(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    let edit = serde_json::from_slice(&decode_spec(args)?).map_err(|error| error.to_string())?;
    report(snapshot, edit)
}

pub(crate) fn report(snapshot: &Snapshot, edit: PhotoCatalogFieldEdit) -> Result<Value> {
    let mut result = snapshot.document.preview_photo_catalog_fields(edit)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

pub(crate) fn change(args: &[String]) -> Result<Value> {
    let bytes = decode_spec(args)?;
    serde_json::from_slice::<PhotoCatalogFieldEdit>(&bytes).map_err(|error| error.to_string())?;
    let edit: Value = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    Ok(json!({"op":"edit_photo_catalog_fields","edit":edit}))
}
