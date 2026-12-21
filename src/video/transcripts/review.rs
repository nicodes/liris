use std::collections::BTreeMap;

use liris::{
    ProjectFile,
    recordings::transcript_review::{
        MAX_SPEAKER_ALIASES, MAX_TRANSCRIPT_SEARCH_PAGE, MAX_TRANSCRIPT_SEARCH_QUERY_BYTES,
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Operation, execute};
use crate::{Result, argument, option};

pub(super) const VERBS: &[&str] = &[
    "search-transcript",
    "list-transcript-speakers",
    "preview-transcript-speaker",
    "rename-transcript-speaker",
];

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum SpeakerName {
    Set { name: String },
    Restore,
}

impl SpeakerName {
    pub(super) fn as_deref(&self) -> Option<&str> {
        match self {
            Self::Set { name } => Some(name),
            Self::Restore => None,
        }
    }

    pub(super) fn into_option(self) -> Option<String> {
        match self {
            Self::Set { name } => Some(name),
            Self::Restore => None,
        }
    }
}

pub(super) fn describe(verb: &str) -> Option<Value> {
    let (params, flags, example, behavior) = match verb {
        "search-transcript" => (
            "--query TEXT [--offset N] [--limit N]",
            vec![
                option("query", "literal-text", true),
                option("offset", "nonnegative-integer", false),
                option("limit", "integer-from-1-to-50", false),
            ],
            " --query 'Café light' --if-revision 7",
            "Find literal text using Unicode lowercase in one saved recording. Results carry the source-time window and first/last word IDs when word timings match. Segment-only hits use the segment range. Results are ordered by transcript segment, then word occurrence. No regular expressions, fuzzy matching or cross-segment phrase search.",
        ),
        "list-transcript-speakers" => (
            "",
            vec![],
            " --if-revision 7",
            "List exact original speaker labels, current display names and affected segment/word counts. Unlabeled speech is not assigned an identity.",
        ),
        "preview-transcript-speaker" | "rename-transcript-speaker" => (
            "--speaker LABEL (--name NAME | --restore)",
            vec![
                option("speaker", "exact-original-speaker-label", true),
                option("name", "speaker-display-name", false),
                option("restore", "flag", false),
            ],
            " --speaker 'Speaker 1' --name 'Field Lead' --if-revision 7",
            if verb == "preview-transcript-speaker" {
                "Review a local speaker display name and affected segment and word counts without editing."
            } else {
                "Change only the speaker display name in one undoable edit. The original identity, portable transcript, media, captions and word timings stay intact."
            },
        ),
        _ => return None,
    };
    let mut options = flags;
    options.push(option("if-revision", "nonnegative-integer", true));
    Some(json!({"verb":verb,
        "syntax":format!("liris video {verb} PROJECT ID {params} --if-revision N"),
        "arguments":[argument("project","project-file",true),argument("id","recording-id",true)],
        "options":options,
        "examples":[format!("liris video {verb} interview.json take{example}")],
        "behavior":behavior,
        "limits":{"query_bytes":MAX_TRANSCRIPT_SEARCH_QUERY_BYTES, "result_page":MAX_TRANSCRIPT_SEARCH_PAGE,
            "speaker_overrides":MAX_SPEAKER_ALIASES,"display_name_bytes":96},
        "timebase":"Integer microseconds relative to the recording origin. Start is inclusive and end is exclusive, except a timed zero-duration word may have equal start and end.",
        "speaker_identity":"Original exact label within this imported recording transcript. Duplicate display names keep separate identities. Removing or replacing a transcript clears its names. Native transcript JSON still carries the original labels.",
    }))
}

pub(super) fn run(verb: &str, args: &[String]) -> Result<Value> {
    let invalid = || format!("Invalid arguments. Run liris video describe {verb}");
    let [path, id, rest @ ..] = args else {
        return Err(invalid());
    };
    let mut args = rest.iter().map(String::as_str);
    let mut flags = BTreeMap::new();
    let mut restore = false;
    while let Some(flag) = args.next() {
        let allowed = match verb {
            "search-transcript" => matches!(flag, "--query" | "--offset" | "--limit"),
            "preview-transcript-speaker" | "rename-transcript-speaker" => {
                matches!(flag, "--speaker" | "--name")
            }
            _ => false,
        };
        if flag == "--restore"
            && !restore
            && matches!(
                verb,
                "preview-transcript-speaker" | "rename-transcript-speaker"
            )
        {
            restore = true;
        } else if (!(flag == "--if-revision" || allowed))
            || flags
                .insert(flag, args.next().ok_or_else(invalid)?)
                .is_some()
        {
            return Err(invalid());
        }
    }
    let revision = flags
        .get("--if-revision")
        .ok_or_else(invalid)?
        .parse::<u64>()
        .map_err(|_| invalid())?;
    let required = |key| {
        flags
            .get(key)
            .ok_or_else(invalid)
            .map(|value| (*value).to_owned())
    };
    let count = |key, default| {
        flags.get(key).map_or(Ok(default), |value| {
            value.parse::<usize>().map_err(|_| invalid())
        })
    };
    let id = id.clone();
    let operation = match verb {
        "list-transcript-speakers" => Operation::Speakers { id },
        "search-transcript" => Operation::Search {
            id,
            query: required("--query")?,
            offset: count("--offset", 0)?,
            limit: count("--limit", MAX_TRANSCRIPT_SEARCH_PAGE)?,
        },
        _ => {
            let speaker = required("--speaker")?;
            let name = match (flags.get("--name"), restore) {
                (Some(name), false) => SpeakerName::Set {
                    name: (*name).to_owned(),
                },
                (None, true) => SpeakerName::Restore,
                _ => return Err(invalid()),
            };
            if verb == "preview-transcript-speaker" {
                Operation::PreviewSpeaker { id, speaker, name }
            } else {
                Operation::RenameSpeaker { id, speaker, name }
            }
        }
    };
    execute(&ProjectFile::new(path), revision, operation).map_err(|error| error.to_string())
}
