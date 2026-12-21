use std::{collections::BTreeMap, path::Path};

use liris::{ProjectError, ProjectFile, PublicationPackageOptions};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-publication-package", "export-publication-package"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub revision: u64,
    pub options: PublicationPackageOptions,
    pub plan: Option<String>,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let export = verb == "export-publication-package";
    let mut arguments = vec![argument("file", "project-file", true)];
    let mut options = vec![
        option("if-revision", "nonnegative-integer", true),
        json!({"name":"--proof","type":"boolean","required":false,"default":true}),
        json!({"name":"--acknowledge-fonts","type":"boolean","required":false,"default":false}),
    ];
    if export {
        arguments.push(argument("output", "new-zip-file", true));
        options.push(option("plan", "preview-plan", true));
    }
    let example = if export {
        r#"liris canvas export-publication-package document.json publication.zip --if-revision 4 --plan "$(python3 -c 'import json; print(json.load(open("review.json"))["plan"])')""#
    } else {
        "liris canvas preview-publication-package document.json --if-revision 4 > review.json"
    };
    Some(json!({
        "workspace":"canvas","verb":verb,"arguments":arguments,"options":options,
        "requires_revision":true,"mutates_project":false,
        "syntax":if export {
            "liris canvas export-publication-package PROJECT NEW.zip --if-revision N --plan PLAN [--proof BOOL] [--acknowledge-fonts BOOL]"
        } else {
            "liris canvas preview-publication-package PROJECT --if-revision N [--proof BOOL] [--acknowledge-fonts BOOL]"
        },
        "examples":[example],
        "package":{
            "files":["publication.json","manifest.json","artwork/<sha256>.png","proof.pdf (default, optional)"],
            "state":"Current editable publication at revision zero, including authored hidden and off-page content. No undo/redo, saved versions, review or sync/handoff history. No unused font library collections, family labels or smart filters.",
            "artwork":"Existing embedded normalized PNGs, one per distinct digest with per-layer uses. Imported missing/unverified artwork, Smart Objects, and active non-publication content block export. No source files are read or relinked.",
            "fonts":"Only embedded fonts needed by current layers or styles with verified editable embedding permission. Requires --acknowledge-fonts true in both commands.",
            "proof":"Size-accurate raster RGB proof for review. Requested proof errors block packaging. --proof false permits an explicit editable-only package.",
            "maximum_bytes":liris::PUBLICATION_PACKAGE_MAX_BYTES,
            "storage":"New .zip destination only, atomic no-overwrite. Use matching options and the plan returned by a ready preview."
        }
    }))
}

pub(crate) fn run(project: &ProjectFile, verb: &str, args: &[String]) -> Result<Option<Value>> {
    let export = verb == "export-publication-package";
    let (target, setup) = if export {
        let [target, flags @ ..] = args else {
            return Err("Supply a new .zip destination".into());
        };
        (Some(target), flags)
    } else {
        (None, args)
    };
    if !setup.len().is_multiple_of(2) {
        return Err("Each publication package option requires a value".into());
    }
    let mut flags = BTreeMap::new();
    for pair in setup.chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated package option {:?}", pair[0]));
        }
    }
    let revision = flags
        .remove("--if-revision")
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or("Publication packaging requires --if-revision N")?;
    let mut boolean = |name, default| match flags.remove(name) {
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        None => Ok(default),
        Some(_) => Err(format!("{name} requires true or false")),
    };
    let options = PublicationPackageOptions {
        proof: boolean("--proof", true)?,
        acknowledge_fonts: boolean("--acknowledge-fonts", false)?,
    };
    let plan = if export {
        Some(
            flags
                .remove("--plan")
                .ok_or("Publication package export requires a reviewed --plan")?,
        )
    } else {
        None
    };
    if let Some(flag) = flags.keys().next() {
        return Err(format!("Unknown package option {flag:?}"));
    }
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if let Some((plan, target)) = plan.zip(target) {
        let (bytes, manifest) = snapshot
            .write_publication_package(Path::new(target), options, plan)
            .map_err(|error| error.to_string())?;
        Ok(Some(
            json!({"revision":revision,"bytes":bytes,"manifest":manifest}),
        ))
    } else {
        snapshot
            .preview_publication_package(options, || false)
            .map(Some)
    }
}
