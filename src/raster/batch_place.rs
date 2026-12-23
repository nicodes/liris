//! Pictures placed by a batch, next to shapes, groups and keys.

use std::collections::HashMap;

use serde::Deserialize;

use super::{Image, JPEG_IMPORT_MAX_BYTES, PNG_IMPORT_MAX_BYTES, Placement, jpeg, normalized_png};
use crate::{BatchErrors, Change, Document, batch::Step, presentation};

/// `{"op":"place_image","id":"hero","source":"hero.png","x":0,"y":0,"width":640}`
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlaceImage {
    id: String,
    source: String,
    #[serde(default)]
    x: f64,
    #[serde(default)]
    y: f64,
    width: Option<f64>,
    height: Option<f64>,
    name: Option<String>,
    #[serde(skip)]
    image: Option<Image>,
}

/// Returns the bytes of a file. It gets the name and the most bytes to return.
pub type ReadFile<'a> = dyn FnMut(&str, usize) -> Result<Vec<u8>, String> + 'a;

/// Reads the pictures that a batch names. Each file is read and decoded once.
pub(crate) fn load(
    changes: &mut [Change],
    steps: &mut [Step],
    read: &mut ReadFile<'_>,
) -> Result<(), String> {
    let mut images = HashMap::<String, Image>::new();
    let mut errors = BatchErrors::default();
    // A placed object is one written change, followed by a change that Liris adds.
    let written = changes
        .iter_mut()
        .filter(|change| !matches!(change, Change::Reorder { placed: true, .. }));
    for (change, step) in written.zip(steps) {
        if errors.is_full() {
            break;
        }
        let Change::PlaceImage(place) = change else {
            continue;
        };
        if let Some(image) = images.get(&place.source) {
            place.image = Some(image.clone());
            step.image = Some(image.clone());
            continue;
        }
        let image = match read(
            &place.source,
            PNG_IMPORT_MAX_BYTES.max(JPEG_IMPORT_MAX_BYTES),
        )
        .and_then(|bytes| {
            if bytes.starts_with(&[0xff, 0xd8]) {
                jpeg::normalized_jpeg(&bytes)
            } else {
                normalized_png(&bytes)
            }
        }) {
            Ok(image) => image,
            Err(error) => {
                errors.add(&step.label, &format!("{}: {error}", place.source));
                continue;
            }
        };
        images.insert(place.source.clone(), image.clone());
        step.image = Some(image.clone());
        place.image = Some(image);
    }
    errors.into_result()
}

impl PlaceImage {
    pub(crate) fn set_image(&mut self, image: Option<Image>) {
        self.image = image;
    }
}

impl Document {
    pub(crate) fn place_image(&mut self, place: PlaceImage) -> Result<(), String> {
        let image = place.image.ok_or(
            "place_image reads a file, so it works only in a batch of the command line: liris WORKSPACE apply PROJECT BATCH",
        )?;
        let native = [f64::from(image.width), f64::from(image.height)];
        let [width, height] = match (place.width, place.height) {
            (None, None) => native,
            (Some(width), None) => [width, width * native[1] / native[0]],
            (None, Some(height)) => [height * native[0] / native[1], height],
            (Some(width), Some(height)) => [width, height],
        };
        self.apply_raster(Placement::from_image(image, &place.id, place.x, place.y)?)?;
        let layer = self.layers.last_mut().expect("placed picture");
        layer.width = width;
        layer.height = height;
        if let Some(name) = place.name {
            layer.name = presentation::parse_name(&name)?;
        }
        layer.validate()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::encode_image;
    use crate::{Document, EditBatch};

    #[test]
    fn a_batch_places_pictures_between_shapes_and_reads_each_file_once() {
        let png = encode_image(4, 2, [10, 20, 30, 255].repeat(8)).unwrap().png;
        let mut batch = vec![
            json!({"op":"create","id":"ground","kind":"rectangle","x":0,"y":0,"width":20,"height":20}),
            json!({"op":"place_image","id":"hero","source":"hero.png","x":3,"y":4}),
            json!({"op":"place_image","id":"small","source":"hero.png","width":2,"name":"Small hero"}),
            json!({"op":"create","id":"front","kind":"rectangle","x":0,"y":0,"width":2,"height":2}),
            json!({"op":"group","id":"all","members":["hero","small"]}),
            json!({"op":"place_image","id":"back","source":"hero.png","below":"ground"}),
            json!({"op":"place_image","id":"last","source":"hero.png","inside":"all"}),
        ];
        let mut reads = 0;
        let edits = EditBatch::with_files(batch.clone(), &mut |source, _| {
            reads += 1;
            assert_eq!(source, "hero.png");
            Ok(png.to_vec())
        })
        .unwrap();
        assert_eq!(reads, 1);
        let doc = Document::new(20, 20)
            .unwrap()
            .edited_changes(edits.into_changes().into_iter().map(Ok))
            .unwrap();
        let state = doc.inspect();
        let ids: Vec<_> = state["layers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|layer| layer["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["back", "ground", "hero", "small", "last", "front"]);
        let small = &state["layers"][3];
        assert_eq!(
            (&small["width"], &small["height"]),
            (&json!(2.0), &json!(1.0))
        );
        assert_eq!(small["name"], "Small hero");
        assert_eq!(doc.assets.0.len(), 1);

        let error = Document::new(20, 20).unwrap().edit(&batch).unwrap_err();
        assert!(error.contains("command line"), "{error}");
        batch[0]["to"] = json!("back");
        let error = EditBatch::with_files(batch, &mut |_, _| Err("no such file".into()))
            .err()
            .unwrap();
        assert!(
            error
                .to_string()
                .contains("change 2 (place_image \"hero\"): hero.png: no such file")
        );
    }
}
