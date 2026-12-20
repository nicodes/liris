use std::collections::BTreeMap;

use liris::{ProjectError, ProjectFile, TextureLayerPoint};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["read-texture-layers-at", "pick-texture-layer"];
pub(crate) const MAX_BODY: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StudioRequest {
    pub revision: u64,
    pub spec: TextureLayerPoint,
    #[serde(default)]
    pub pick: bool,
    pub layer: Option<String>,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let pick = verb == "pick-texture-layer";
    let mut options = vec![
        option("material", "exact-material-name", true),
        option("tile", "udim-integer", true),
        option("pixel", "zero-based-x,y", true),
        option("channels", "base-color,roughness,metallic", false),
        option("if-revision", "nonnegative-integer", true),
    ];
    if pick {
        options.push(option("layer", "contributing-texture-layer-id", false));
    }
    let layer = if pick { " [--layer ID]" } else { "" };
    let example = if pick { " --layer ink" } else { "" };
    Some(json!({
        "verb":verb,"arguments":[argument("project","project-file",true)],
        "options":options,"syntax":format!("PROJECT --material NAME --tile UDIM --pixel X,Y [--channels LIST]{layer} --if-revision N"),
        "examples":[format!("liris sculpt {verb} panel.json --material Enamel --tile 1001 --pixel 16,12 --channels base-color,roughness{example} --if-revision 4")],
        "requires_revision":true,"read_only":true,
        "texture_layers_at":{
            "coordinate":"Zero-based integer pixel measured from the tile's top left; x increases right and y down.",
            "channels":["base-color","roughness","metallic"],
            "behavior":"List layers from top to bottom with positive source coverage in the requested channels. Default to all three. Coverage multiplies source alpha, effective channel opacity and enabled mask amount, using the channel compositor's precision. Values in coverage and effective_mix match the order of channels. Top-level opacity and blend report the layer defaults.",
            "blend":"Layers with positive coverage are included even when another layer covers them or their blend leaves the visible pixel unchanged.",
            "pick":"Without --layer, pick the top listed layer. With --layer, require the specified layer to contribute in a requested channel. Picking returns an ID without editing the project.",
            "scope":"Saved texture tile pixels only. Independent mesh normal and occlusion maps have no editable layer in this lookup."
        }
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [project, rest @ ..] = args else {
        return Err("Provide a Sculpt project and tile pixel.".into());
    };
    if !rest.len().is_multiple_of(2) {
        return Err("Expected a value for each texture layer lookup flag.".into());
    }
    let pick = verb == "pick-texture-layer";
    let mut fields = BTreeMap::new();
    for pair in rest.chunks_exact(2) {
        let flag = pair[0].as_str();
        let allowed = matches!(
            flag,
            "--material" | "--tile" | "--pixel" | "--channels" | "--if-revision"
        ) || (pick && flag == "--layer");
        if !allowed {
            return Err(format!("Unknown texture layer lookup flag {flag:?}."));
        }
        if fields.insert(flag, pair[1].as_str()).is_some() {
            return Err(format!("Repeated texture layer lookup flag {flag}."));
        }
    }
    let get = |flag| {
        fields
            .get(flag)
            .copied()
            .ok_or_else(|| format!("Texture layer lookup requires {flag}."))
    };
    let revision = get("--if-revision")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision.")?;
    let tile = get("--tile")?
        .parse::<u32>()
        .map_err(|_| "Expected an integer UDIM tile.")?;
    let (x, y) = get("--pixel")?
        .split_once(',')
        .ok_or("Expected --pixel X,Y.")?;
    let parse_pixel = |value: &str| {
        value
            .trim()
            .parse::<u32>()
            .map_err(|_| "Pixel coordinates must be nonnegative integers.")
    };
    let mut query = json!({"material":get("--material")?,"tile":tile,"pixel":[parse_pixel(x)?,parse_pixel(y)?]});
    if let Some(channels) = fields.get("--channels") {
        query["channels"] = json!(channels.split(',').map(str::trim).collect::<Vec<_>>());
    }
    let spec = serde_json::from_value(query).map_err(|error| error.to_string())?;
    let snapshot = ProjectFile::new(project)
        .read()
        .map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    let mut report = if pick {
        snapshot
            .document
            .pick_texture_layer(&spec, fields.get("--layer").copied())?
    } else {
        snapshot.document.texture_layers_at(&spec)?
    };
    report["revision"] = json!(snapshot.revision);
    Ok(Some(report))
}
