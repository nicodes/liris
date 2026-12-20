use base64::{Engine, engine::general_purpose::STANDARD};
use liris::{
    ProjectEdit, ProjectError, ProjectFile, Snapshot,
    episode::graphics::{PreparedProduct, ProductEdit, ProductPlacement, ProductRender},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &[
    "preview-product-insert",
    "place-product-insert",
    "refresh-product-insert",
];
pub(crate) const MAX_BODY: usize = 32 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StudioRequest {
    pub source_project: String,
    pub source_revision: u64,
    pub operation: Request,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    Preview {
        render: ProductRender,
    },
    Place {
        render: ProductRender,
        placement: ProductPlacement,
        approval: String,
    },
    Refresh {
        render: ProductRender,
        id: String,
        approval: String,
    },
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    let (behavior, examples): (&str, &[&str]) = match verb {
        "preview-product-insert" => (
            "Render and review a local Sculpt snapshot, saved camera and material view with transparency.",
            &[
                r#"product-episode.json ferry.json --source-revision 7 --if-revision 5 --spec '{"render":{"source_label":"Ferry model","camera":"Deck","width":640,"height":480,"view":"material"}}' > insert-review.json"#,
                r#"product-episode.json ferry.json --source-revision 8 --if-revision 6 --spec '{"render":{"source_label":"Ferry model","camera":"Deck","width":640,"height":480,"view":"material"}}' > refresh-review.json"#,
            ],
        ),
        "place-product-insert" => (
            "Place the reviewed transparent view as an editable episode graphic.",
            &[
                r#"product-episode.json ferry.json --source-revision 7 --if-revision 5 --spec "$(python3 -c 'import json; p=json.load(open("insert-review.json")); print(json.dumps({"approval":p["approval"],"render":{"source_label":"Ferry model","camera":"Deck","width":640,"height":480,"view":"material"},"placement":{"id":"ferry","anchor":{"kind":"output","start_frame":3,"end_frame":24}}}))')""#,
            ],
        ),
        "refresh-product-insert" => (
            "Refresh one reviewed product insert while preserving its anchor, placement and animation.",
            &[
                r#"product-episode.json ferry.json --source-revision 8 --if-revision 6 --spec "$(python3 -c 'import json; p=json.load(open("refresh-review.json")); print(json.dumps({"approval":p["approval"],"render":{"source_label":"Ferry model","camera":"Deck","width":640,"height":480,"view":"material"},"id":"ferry"}))')""#,
            ],
        ),
        _ => return None,
    };
    let examples: Vec<_> = examples
        .iter()
        .map(|example| format!("liris video {verb} {example}"))
        .collect();
    Some(
        json!({"verb":verb,"syntax":format!("liris video {verb} EPISODE SCULPT --source-revision N --if-revision N --spec JSON"),
            "behavior":behavior,"examples":examples,"arguments":[argument("episode","project-file",true),argument("sculpt","local-sculpt-project-file",true)],
            "options":[option("source-revision","nonnegative-integer",true),option("if-revision","nonnegative-integer",true),option("spec","json",true)],
            "render":{"source_label":"Product model","camera":"Portrait","width":640,"height":480,"view":"material"},
            "approval":"Carry the approval value from preview into place or refresh. All operations are pinned to both project revisions.",
        }),
    )
}

pub(crate) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [path, source_path, flags @ ..] = args else {
        return Err(invalid());
    };
    if flags.len() != 6 {
        return Err(invalid());
    }
    let mut revision = None;
    let mut source_revision = None;
    let mut data = None;
    for pair in flags.chunks_exact(2) {
        match pair[0].as_str() {
            "--if-revision" if revision.is_none() => {
                revision = Some(pair[1].parse().map_err(|_| invalid())?)
            }
            "--source-revision" if source_revision.is_none() => {
                source_revision = Some(pair[1].parse().map_err(|_| invalid())?)
            }
            "--spec" if data.is_none() && pair[1].len() <= MAX_BODY => {
                data = Some(
                    serde_json::from_str::<Value>(&pair[1]).map_err(|error| error.to_string())?,
                )
            }
            _ => return Err(invalid()),
        }
    }
    let mut data = data.ok_or_else(invalid)?;
    let action = match verb {
        "preview-product-insert" => "preview",
        "place-product-insert" => "place",
        "refresh-product-insert" => "refresh",
        _ => return Err(invalid()),
    };
    if data
        .as_object_mut()
        .ok_or_else(invalid)?
        .insert("action".into(), action.into())
        .is_some()
    {
        return Err(invalid());
    }
    let request = serde_json::from_value(data).map_err(|error| error.to_string())?;
    execute(
        &ProjectFile::new(path),
        revision.ok_or_else(invalid)?,
        &ProjectFile::new(source_path),
        source_revision.ok_or_else(invalid)?,
        request,
    )
    .map(Some)
    .map_err(|error| error.to_string())
}

fn guarded(file: &ProjectFile, revision: u64) -> std::result::Result<Snapshot, ProjectError> {
    let snapshot = file.read()?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        });
    }
    Ok(snapshot)
}

pub(crate) fn execute(
    file: &ProjectFile,
    revision: u64,
    source: &ProjectFile,
    source_revision: u64,
    request: Request,
) -> std::result::Result<Value, ProjectError> {
    let invalid = ProjectError::InvalidEdit;
    let target = guarded(file, revision)?;
    if target.document.episode_program().is_none() {
        return Err(invalid(
            "Apply an approved episode before previewing a product insert".into(),
        ));
    }
    if let Request::Refresh { id, .. } = &request {
        target
            .document
            .inspect_product_insert(id)
            .map_err(invalid)?;
    }
    let snapshot = guarded(source, source_revision)?;
    let render = match &request {
        Request::Preview { render }
        | Request::Place { render, .. }
        | Request::Refresh { render, .. } => render,
    };
    let insert = PreparedProduct::render(&snapshot, render).map_err(invalid)?;
    guarded(source, source_revision)?;
    let (id, edit) = match request {
        Request::Preview { .. } => {
            guarded(file, revision)?;
            return Ok(
                json!({"revision":revision,"source_revision":source_revision,"approval":insert.approval(),
                "insert":insert.metadata(),"png":STANDARD.encode(insert.png())}),
            );
        }
        Request::Place {
            placement,
            approval,
            ..
        } => (
            placement.id.clone(),
            ProductEdit::Place {
                insert,
                placement,
                approval,
            },
        ),
        Request::Refresh { id, approval, .. } => (
            id.clone(),
            ProductEdit::Refresh {
                insert,
                id,
                approval,
            },
        ),
    };
    let saved = file.update(Some(revision), ProjectEdit::EpisodeProduct(Box::new(edit)))?;
    let insert = saved
        .document
        .inspect_product_insert(&id)
        .map_err(invalid)?;
    Ok(json!({"revision":saved.revision,"id":id,"insert":insert}))
}
