use std::path::Path;

use liris::{FONT_SESSION_MAX_FACES, ProjectError, ProjectFile};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Result, argument, option};

pub(crate) const VERBS: &[&str] = &["preview-font-session", "export-font-session"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Request {
    pub revision: u64,
    pub fonts: Vec<String>,
    pub plan: Option<String>,
    #[serde(default)]
    pub acknowledge_rights: bool,
}

pub(crate) fn describe(verb: &str) -> Option<Value> {
    if !VERBS.contains(&verb) {
        return None;
    }
    let export = verb == VERBS[1];
    let mut arguments = vec![argument("project", "project-file", true)];
    let mut options = vec![
        option("font", "existing-embedded-face-digest", true),
        option("if-revision", "nonnegative-integer", true),
    ];
    if export {
        arguments.push(argument("output", "new-zip-file", true));
        options.extend([
            option("plan", "review-token", true),
            option("acknowledge-rights", "true", true),
        ]);
    }
    Some(json!({
        "verb":verb,"arguments":arguments,"options":options,"repeatable":["--font"],"requires_revision":true,
        "syntax":format!("liris canvas {verb} {} --font FACE [--font FACE ...] --if-revision N{}",if export {"PROJECT OUTPUT.zip"}else{"PROJECT"},if export {" --plan TOKEN --acknowledge-rights true"}else{""}),
        "examples":[if export {
            "liris canvas export-font-session design.json demo.zip --font \"$FONT\" --if-revision 3 --plan \"$PLAN\" --acknowledge-rights true"
        } else {
            "liris canvas preview-font-session design.json --font \"$FONT\" --if-revision 3"
        }],
        "scope":"Review and export up to eight explicitly selected embedded faces. Set FONT from the real digest returned by read-project-font-labels and PLAN from this preview. Export requires an eligible OS/2 fsType=0 on every font plus explicit permission acknowledgment. This does not determine your rights.",
        "activation":"Extract into a new private folder. The included standalone Fontconfig file finds only selected fonts in the kit. Use it in a fresh process and choose a temporary cache directory. Leaving the process environment ends the session. Liris never activates fonts on the host.",
        "limits":{"faces":FONT_SESSION_MAX_FACES,"embedded_bytes":liris::FONT_MAX_PROJECT_BYTES}
    }))
}

pub(crate) fn run(verb: &str, input: &[String]) -> Result<Option<Value>> {
    let exporting = verb == VERBS[1];
    let positional = if exporting { 2 } else { 1 };
    if input.len() < positional {
        return Err("Provide a project path and, when exporting, a new ZIP destination".into());
    }
    let mut fonts = Vec::new();
    let mut revision = None;
    let mut plan = None;
    let mut acknowledged = false;
    for pair in input[positional..].chunks(2) {
        match pair {
            [option, value] if option == "--font" && fonts.len() < FONT_SESSION_MAX_FACES => {
                fonts.push(value.clone())
            }
            [option, value] if option == "--if-revision" && revision.is_none() => {
                revision = Some(value.parse::<u64>().map_err(|_| "Invalid revision")?)
            }
            [option, value] if option == "--plan" && exporting && plan.is_none() => {
                plan = Some(value)
            }
            [option, value]
                if option == "--acknowledge-rights"
                    && exporting
                    && !acknowledged
                    && value == "true" =>
            {
                acknowledged = true
            }
            _ => return Err("Invalid, repeated or excessive font session option".into()),
        }
    }
    let revision = revision.ok_or("Font session preview and export require --if-revision")?;
    let snapshot = ProjectFile::new(&input[0])
        .read()
        .map_err(|error| error.to_string())?;
    if snapshot.revision != revision {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if exporting {
        let plan = plan.ok_or("Export requires --plan from the reviewed preview")?;
        let bytes =
            snapshot.write_font_session(Path::new(&input[1]), &fonts, plan, acknowledged)?;
        return Ok(Some(
            json!({"revision":revision,"bytes":bytes,"face_count":fonts.len(),"output":input[1]}),
        ));
    }
    Ok(Some(snapshot.preview_font_session(&fonts)?))
}
