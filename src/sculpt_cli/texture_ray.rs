use std::collections::BTreeMap;

use liris::{ProjectError, ProjectFile, SculptTextureRay};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option, read_source};

pub(crate) const VERBS: &[&str] = &["read-texture-ray", "pick-texture-ray"];
pub(crate) const MAX_BODY: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StudioRequest {
    pub revision: u64,
    pub spec: SculptTextureRay,
    #[serde(default)]
    pub pick: bool,
    pub layer: Option<String>,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let pick = verb == "pick-texture-ray";
    let spec = json!({"point":[320.5,240.5],"render":{"width":640,"height":480,"view":"material","projection":"perspective","yaw":0,"pitch":0}});
    let mut options = vec![
        option("spec", "sculpt-texture-ray-json-or-stdin", true),
        option("if-revision", "nonnegative-integer", true),
    ];
    if pick {
        options.push(option("layer", "contributing-texture-layer-id", false));
    }
    Some(json!({
        "verb":verb,"arguments":[argument("project","project-file",true)],"options":options,
        "syntax":format!("PROJECT --spec JSON|-{} --if-revision N",if pick {" [--layer ID]"} else {""}),
        "examples":[format!("liris sculpt {verb} stage.json --spec '{spec}' --if-revision 4")],
        "spec_example":spec,"read_only":true,"requires_revision":true,
        "texture_ray":{
            "geometry":"Use the native filled raster projection for one saved standalone mesh. The foremost evaluated triangle wins, and equal depths follow the raster draw order. Interpolation is perspective correct.",
            "support":"Shaded, color, material, roughness and metallic views, with orthographic or perspective camera settings or one saved camera. Explicit scene objects, active frames, path lighting, UV and wire views are outside this operation.",
            "point":"Use continuous top-left viewport coordinates. To hit the center of pixel x,y, give [x+0.5,y+0.5]. This is one geometric sample, not an antialiasing average.",
            "texture":"Resolve UDIM using half-open tile bounds. Nearest texel gives the editable texture location; visual rendering uses bilinear sampling. A visible triangle with no usable UV or texture stays the hit.",
            "channels":"By default comes from the view. Override with channels chosen from base-color, roughness and metallic.",
            "pick":"Resolve the top contributing layer or an explicit contributing ID with --layer. No selection is saved to the project."
        }
    }))
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let [path, args @ ..] = args else {
        return Err("Supply a Sculpt project.".into());
    };
    if !args.len().is_multiple_of(2) {
        return Err("Expected a value for each projected texture lookup flag.".into());
    }
    let pick = verb == "pick-texture-ray";
    let mut options = BTreeMap::new();
    for pair in args.chunks_exact(2) {
        let key = pair[0].as_str();
        if !(matches!(key, "--spec" | "--if-revision") || pick && key == "--layer") {
            return Err(format!("Unknown projected texture lookup flag {key:?}."));
        }
        if options.insert(key, pair[1].as_str()).is_some() {
            return Err(format!("Repeated projected texture lookup flag {key}."));
        }
    }
    let revision = options
        .get("--if-revision")
        .ok_or("Projected texture lookup requires --if-revision N.")?
        .parse::<u64>()
        .map_err(|_| "Invalid revision.")?;
    let value = options
        .get("--spec")
        .copied()
        .ok_or("Supply --spec JSON or --spec - for stdin.")?;
    let data = if value == "-" {
        read_source(value, MAX_BODY, "projected texture lookup")?
    } else if value.len() <= MAX_BODY {
        value.as_bytes().to_vec()
    } else {
        return Err("Projected texture lookup JSON exceeds 4 KiB.".into());
    };
    let spec = serde_json::from_slice(&data).map_err(|error| error.to_string())?;
    let snapshot = ProjectFile::new(path)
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
            .pick_sculpt_texture_ray(&spec, options.get("--layer").copied())?
    } else {
        snapshot.document.sculpt_texture_ray(&spec)?
    };
    report["revision"] = json!(revision);
    Ok(Some(report))
}
