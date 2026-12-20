use std::path::Path;

use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{PhotoQuery, Snapshot};
use serde_json::{Map, Value, json};

use crate::{Result, finite_number};

use liris::PHOTO_IMPORT_MAX_BATCH_BYTES;
pub(crate) const RATING_OPS: &[&str] = &["at-least", "exactly", "at-most"];
pub(crate) const FLAGS: &[&str] = &["pick", "reject", "none"];
pub(crate) const LABELS: &[&str] = &["red", "yellow", "green", "blue", "purple", "none"];

pub(crate) fn help() -> Value {
    json!({
        "scope":"The photo library stores normalized PNG, JPEG or DNG imports separately from the layer stack. Place-photo creates a layer from the original asset. Photo edits on layers preserve the library original.",
        "limits":{
            "maximum_photos":liris::PHOTO_MAX_PHOTOS,"maximum_albums":liris::PHOTO_MAX_ALBUMS,
            "maximum_saved_filters":liris::PHOTO_MAX_FILTERS,"maximum_name_characters":liris::PHOTO_MAX_NAME_CHARS,
            "maximum_import_bytes_per_cli_batch":PHOTO_IMPORT_MAX_BATCH_BYTES
        },
        "imports":"Add-photo accepts a file or stdin. Add-photos takes ID and file pairs and commits all imports together. Default display names are leaf filenames, or the ID for stdin. Batch image_data uses standard padded base64. DNG imports embed the original bytes including metadata.",
        "virtual_copies":"A virtual copy forks the saved development, masks and photo metadata with a new ID and name. Copying a copy preserves the same original. Albums and print assignments remain attached to their own entries. Detach or remove all copies before removing the original. Detaching retains the current image and development.",
        "rating":{"minimum":0,"maximum":5,"zero":"unrated; disables the rating constraint in a query","comparison":RATING_OPS,"default_comparison":"at-least"},
        "flags":FLAGS,
        "labels":LABELS,
        "filters":"Predicates combine with AND. Search matches a case-insensitive substring of the name, including the extension. Use --filter ID by itself to run a saved predicate on current metadata.",
        "assets":"Photo records contain a normalized PNG asset digest. Studio serves referenced assets as /assets/SHA256.png.",
        "batch_examples":{
            "add-photo":{"op":"add_photo","id":"frame","name":"Frame.jpg","image_data":"STANDARD_PADDED_BASE64"},
            "create-virtual-copy":{"op":"create_virtual_copy","source":"frame","id":"alt","name":"Sunset alternate"},
            "detach-virtual-copy":{"op":"detach_virtual_copy","id":"alt"},
            "set-photo":{"op":"set_photo","id":"frame","rating":4,"flag":"pick","label":"green"},
            "remove-photo":{"op":"remove_photo","id":"frame"},
            "place-photo":{"op":"place_photo","id":"frame","layer":"print-layer","x":12,"y":8},
            "add-album":{"op":"add_album","id":"prints","name":"Prints"},
            "set-album":{"op":"set_album","id":"prints","name":"Selected prints"},
            "remove-album":{"op":"remove_album","id":"prints"},
            "include-photo":{"op":"include_photo","album":"prints","id":"frame"},
            "exclude-photo":{"op":"exclude_photo","album":"prints","id":"frame"},
            "save-filter":{"op":"save_filter","id":"best","name":"Best","query":{"rating":4,"rating_op":"at-least","flag":"pick"}},
            "remove-filter":{"op":"remove_filter","id":"best"}
        }
    })
}

fn options(flags: &[String], names: &[&str]) -> Result<Map<String, Value>> {
    if !flags.len().is_multiple_of(2) {
        return Err("Expected one value for each photo library option".into());
    }
    let mut values = Map::new();
    for pair in flags.chunks_exact(2) {
        let key = pair[0]
            .strip_prefix("--")
            .filter(|key| names.contains(key))
            .ok_or_else(|| format!("Unknown photo library option {:?}", pair[0]))?;
        let key = key.replace('-', "_");
        if values.contains_key(&key) {
            return Err(format!("Repeated photo library option {}", pair[0]));
        }
        let value = match key.as_str() {
            "rating" => json!(
                pair[1]
                    .parse::<u8>()
                    .ok()
                    .filter(
                        |number| *number <= 5 && pair[1].bytes().all(|byte| byte.is_ascii_digit())
                    )
                    .ok_or("--rating requires an integer from 0 to 5")?
            ),
            "x" | "y" => json!(finite_number(&pair[1], &pair[0])?),
            "flag" if !FLAGS.contains(&pair[1].as_str()) => {
                return Err("Use --flag pick, reject or none".into());
            }
            "label" if !LABELS.contains(&pair[1].as_str()) => {
                return Err("Use --label red, yellow, green, blue, purple or none".into());
            }
            "rating_op" if !RATING_OPS.contains(&pair[1].as_str()) => {
                return Err("Use --rating-op at-least, exactly or at-most".into());
            }
            _ => json!(pair[1]),
        };
        values.insert(key, value);
    }
    Ok(values)
}

pub(crate) const QUERY_FLAGS: &[&str] =
    &["search", "album", "rating", "rating-op", "flag", "label"];

pub(crate) fn query_options() -> Vec<Value> {
    vec![
        crate::option("search", "string", false),
        crate::option("album", "album-id", false),
        json!({"name":"--rating","type":"integer","minimum":0,"maximum":5,"required":false}),
        json!({"name":"--rating-op","type":"enum","values":RATING_OPS,"default":"at-least","required":false}),
        json!({"name":"--flag","type":"enum","values":FLAGS,"required":false}),
        json!({"name":"--label","type":"enum","values":LABELS,"required":false}),
    ]
}

fn parse_query(values: Map<String, Value>) -> Result<PhotoQuery> {
    serde_json::from_value(Value::Object(values))
        .map_err(|error| format!("Invalid photo query: {error}"))
}

pub(crate) fn read(snapshot: &Snapshot, args: &[String]) -> Result<Value> {
    if let [flag, filter] = args
        && flag == "--filter"
    {
        return query(snapshot, &PhotoQuery::default(), Some(filter));
    }
    let query_fields = parse_query(options(args, QUERY_FLAGS)?)?;
    query(snapshot, &query_fields, None)
}

pub(crate) fn query(
    snapshot: &Snapshot,
    query: &PhotoQuery,
    filter: Option<&str>,
) -> Result<Value> {
    let mut result = snapshot.document.photos(query, filter)?;
    result["revision"] = json!(snapshot.revision);
    Ok(result)
}

pub(super) fn import_photo(
    id: &str,
    source: &str,
    name: Option<&Value>,
    remaining: &mut usize,
) -> Result<Value> {
    let default_name = || -> Result<&str> {
        if source == "-" {
            return Ok(id);
        }
        Path::new(source)
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.rsplit('\\').next())
            .filter(|name| !name.is_empty())
            .ok_or_else(|| "Expected a UTF-8 photo filename".into())
    };
    let name = match name {
        Some(name) => name.as_str().expect("name option is a string"),
        None => default_name()?,
    };
    if id.len() > 255 || name.chars().count() > liris::PHOTO_MAX_NAME_CHARS {
        return Err("Photo ID or display name exceeds the library limit".into());
    }
    let data = crate::read_source(source, *remaining, "photo library batch")?;
    *remaining -= data.len();
    Ok(json!({"op":"add_photo","id":id,"name":name,"image_data":STANDARD.encode(data)}))
}

pub(crate) fn steps(verb: &str, args: &[String]) -> Result<Vec<Value>> {
    let mut remaining = PHOTO_IMPORT_MAX_BATCH_BYTES;
    let change = match (verb, args) {
        ("create-virtual-copy", [source, id, flag, name]) if flag == "--name" => {
            json!({"source":source,"id":id,"name":name})
        }
        ("detach-virtual-copy", [id]) => json!({"id":id}),
        ("add-photo", [id, source, flags @ ..]) => {
            let fields = options(flags, &["name"])?;
            import_photo(id, source, fields.get("name"), &mut remaining)?
        }
        ("add-photos", pairs) if !pairs.is_empty() && pairs.len().is_multiple_of(2) => {
            if pairs.len() / 2 > liris::PHOTO_MAX_PHOTOS
                || pairs.chunks_exact(2).any(|pair| pair[1] == "-")
            {
                return Err(format!(
                    "add-photos requires at most {} ID and file pairs. Use add-photo for stdin.",
                    liris::PHOTO_MAX_PHOTOS
                ));
            }
            return pairs
                .chunks_exact(2)
                .map(|pair| import_photo(&pair[0], &pair[1], None, &mut remaining))
                .collect();
        }
        ("set-photo", [id, flags @ ..]) if !flags.is_empty() => {
            let mut fields = options(flags, &["name", "rating", "flag", "label"])?;
            fields.insert("id".into(), json!(id));
            Value::Object(fields)
        }
        ("place-photo", [id, layer, flags @ ..]) => {
            let mut fields = options(flags, &["x", "y"])?;
            fields.insert("id".into(), json!(id));
            fields.insert("layer".into(), json!(layer));
            Value::Object(fields)
        }
        ("add-album" | "set-album", [id, flag, name]) if flag == "--name" => {
            json!({"id":id,"name":name})
        }
        ("include-photo" | "exclude-photo", [album, id]) => json!({"album":album,"id":id}),
        ("remove-photo" | "remove-album" | "remove-filter", [id]) => json!({"id":id}),
        ("save-filter", [id, flags @ ..]) => {
            let names = QUERY_FLAGS
                .iter()
                .copied()
                .chain(["name"])
                .collect::<Vec<_>>();
            let mut values = options(flags, &names)?;
            let name = values.remove("name").ok_or("save-filter requires --name")?;
            json!({"id":id,"name":name,"query":parse_query(values)?})
        }
        _ => return Err(format!("Invalid arguments. Run liris photo {verb} --help")),
    };
    let mut change = change;
    change["op"] = json!(verb.replace('-', "_"));
    Ok(vec![change])
}
