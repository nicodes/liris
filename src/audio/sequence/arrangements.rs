use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Document, Placement, Sequence, valid_layer_id};

const MAX_PATTERN_ARRANGEMENTS: usize = 8;
const MAX_SAVED_PLACEMENTS: usize = 4096;
const MAIN: &str = "main";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Arrangements {
    active: String,
    rows: Vec<Arrangement>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Arrangement {
    id: String,
    name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    placements: Vec<Placement>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ArrangementEdit {
    Add {
        id: String,
        name: String,
    },
    Clone {
        source: String,
        id: String,
        name: String,
    },
    Select {
        id: String,
    },
    Rename {
        id: String,
        name: String,
    },
    Move {
        id: String,
        to: usize,
    },
    Remove {
        id: String,
    },
}

impl Arrangement {
    fn main() -> Self {
        Self {
            id: MAIN.into(),
            name: "Main".into(),
            placements: Vec::new(),
        }
    }
}

impl Arrangements {
    fn row(&self, id: &str) -> Result<usize, String> {
        self.rows
            .iter()
            .position(|row| row.id == id)
            .ok_or_else(|| format!("Unknown pattern arrangement {id:?}"))
    }

    fn placements<'a>(&'a self, row: &'a Arrangement, active: &'a [Placement]) -> &'a [Placement] {
        if self.active == row.id {
            active
        } else {
            &row.placements
        }
    }

    fn select(&mut self, target: usize, placements: &mut Vec<Placement>) -> Result<(), String> {
        let current = self.row(&self.active)?;
        if current != target {
            self.rows[current].placements = std::mem::take(placements);
            *placements = std::mem::take(&mut self.rows[target].placements);
            self.active.clone_from(&self.rows[target].id);
        }
        Ok(())
    }

    fn insert(
        &mut self,
        id: String,
        name: String,
        after: usize,
        contents: Vec<Placement>,
        placements: &mut Vec<Placement>,
    ) -> Result<(), String> {
        if self.rows.len() >= MAX_PATTERN_ARRANGEMENTS {
            return Err(format!(
                "At most {MAX_PATTERN_ARRANGEMENTS} pattern arrangements are supported"
            ));
        }
        if self.rows.iter().any(|row| row.id == id) {
            return Err(format!("Duplicate pattern arrangement ID {id:?}"));
        }
        let target = after + 1;
        self.rows.insert(
            target,
            Arrangement {
                id,
                name,
                placements: contents,
            },
        );
        self.select(target, placements)
    }
}

impl Sequence {
    pub(super) fn uses_implicit_pattern(&self) -> bool {
        self.arrangements.is_none() && self.placements.is_empty()
    }

    fn begin_arrangements(&mut self) -> &mut Arrangements {
        if self.uses_implicit_pattern()
            && let Some(pattern) = self.patterns.first()
        {
            self.placements.push(Placement {
                id: "legacy-first-pattern".into(),
                pattern: pattern.id.clone(),
                track: 0,
                start: 0,
                muted: false,
                offset: 0,
                length: None,
                continuity: None,
            });
        }
        self.arrangements.get_or_insert_with(|| Arrangements {
            active: MAIN.into(),
            rows: vec![Arrangement::main()],
        })
    }

    pub(super) fn edit_arrangements(&mut self, edit: ArrangementEdit) -> Result<(), String> {
        self.begin_arrangements();
        let book = self
            .arrangements
            .as_mut()
            .expect("initialized arrangements");
        let placements = &mut self.placements;
        match edit {
            ArrangementEdit::Add { id, name } => {
                book.insert(id, name, book.row(&book.active)?, Vec::new(), placements)?;
            }
            ArrangementEdit::Clone { source, id, name } => {
                let source = book.row(&source)?;
                let contents = book.placements(&book.rows[source], placements).to_vec();
                book.insert(id, name, source, contents, placements)?;
            }
            ArrangementEdit::Select { id } => {
                if book.active == id {
                    return Err("That arrangement is already active".into());
                }
                book.select(book.row(&id)?, placements)?;
            }
            ArrangementEdit::Rename { id, name } => {
                let row = book.row(&id)?;
                if book.rows[row].name == name {
                    return Err("The arrangement already has that name".into());
                }
                book.rows[row].name = name;
            }
            ArrangementEdit::Move { id, to } => {
                let from = book.row(&id)?;
                if to >= book.rows.len() {
                    return Err("Arrangement destination is outside the list".into());
                }
                if from == to {
                    return Err("The arrangement is already at that position".into());
                }
                let row = book.rows.remove(from);
                book.rows.insert(to, row);
            }
            ArrangementEdit::Remove { id } => {
                if book.rows.len() == 1 {
                    return Err("The last pattern arrangement cannot be removed".into());
                }
                let from = book.row(&id)?;
                if id == book.active {
                    let next = if from + 1 < book.rows.len() {
                        from + 1
                    } else {
                        from - 1
                    };
                    book.select(next, placements)?;
                }
                book.rows.remove(from);
            }
        }
        Ok(())
    }

    pub(super) fn inactive_pattern_use<'a>(&'a self, id: &'a str) -> Option<&'a str> {
        self.inactive_pattern_placements(id)
            .next()
            .map(|(_, name, _)| name)
    }

    pub(super) fn inactive_pattern_placements<'a>(
        &'a self,
        id: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'a str, &'a Placement)> {
        self.arrangements
            .iter()
            .flat_map(|book| &book.rows)
            .flat_map(move |row| {
                row.placements
                    .iter()
                    .filter(move |placement| placement.pattern == id)
                    .map(|placement| (row.id.as_str(), row.name.as_str(), placement))
            })
    }

    pub(super) fn validate_arrangements(&self, rate: u32) -> Result<(), String> {
        let Some(book) = &self.arrangements else {
            return Ok(());
        };
        if book.rows.is_empty() || book.rows.len() > MAX_PATTERN_ARRANGEMENTS {
            return Err(format!(
                "Pattern arrangement list must contain 1 to {MAX_PATTERN_ARRANGEMENTS} rows"
            ));
        }
        let active = book.row(&book.active)?;
        if !book.rows[active].placements.is_empty() {
            return Err("Active arrangement has two conflicting placement lists".into());
        }
        if self.placements.len()
            + book
                .rows
                .iter()
                .map(|row| row.placements.len())
                .sum::<usize>()
            > MAX_SAVED_PLACEMENTS
        {
            return Err(format!(
                "At most {MAX_SAVED_PLACEMENTS} placements across all arrangements are supported"
            ));
        }
        let mut ids = HashSet::new();
        let mut names = HashSet::new();
        for (index, row) in book.rows.iter().enumerate() {
            if !valid_layer_id(&row.id) || !ids.insert(&row.id) {
                return Err(format!("Invalid or duplicate arrangement ID {:?}", row.id));
            }
            if row.name.trim() != row.name
                || row.name.is_empty()
                || row.name.len() > 96
                || row.name.chars().any(char::is_control)
                || !names.insert(row.name.to_lowercase())
            {
                return Err("Arrangement names must be unique, nonblank, trimmed text up to 96 UTF-8 bytes with no controls".into());
            }
            if index != active {
                self.validate_layout(&row.placements, rate, false)
                    .map_err(|error| format!("Arrangement {:?}: {error}", row.name))?;
            }
        }
        Ok(())
    }

    fn arrangement_report(&self, rate: u32) -> Result<Value, String> {
        let (active, rows) = if let Some(book) = &self.arrangements {
            let rows = book
                .rows
                .iter()
                .enumerate()
                .map(|(index, row)| {
                    json!({"id":row.id,"name":row.name,"index":index,
                    "placements":book.placements(row,&self.placements)})
                })
                .collect::<Vec<_>>();
            (book.active.as_str(), rows)
        } else {
            (
                MAIN,
                vec![json!({"id":MAIN,"name":"Main","index":0,"placements":self.placements})],
            )
        };
        Ok(json!({
            "active":active,"arrangements":rows,"saved":self.arrangements.is_some(),
            "sample_rate":rate,"pattern_end_sample":self.end(rate)?,
            "implicit_pattern":self.patterns.first().filter(|_| self.uses_implicit_pattern()).map(|p| &p.id),
        }))
    }
}

impl Document {
    /// Lists the active playlist and its saved alternatives.
    pub fn read_pattern_arrangements(&self) -> Result<Value, String> {
        self.require_arrangement_workspace()?;
        let rate = self
            .audio
            .as_ref()
            .map_or(48_000, |audio| audio.sample_rate);
        if let Some(sequence) = self
            .audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref())
        {
            sequence.arrangement_report(rate)
        } else {
            Sequence::default().arrangement_report(rate)
        }
    }

    pub(crate) fn preview_pattern_arrangements(
        &self,
        edit: ArrangementEdit,
    ) -> Result<Value, String> {
        let before = self.read_pattern_arrangements()?;
        let mut candidate = self.clone();
        candidate.edit_sequence(super::SequenceEdit::EditArrangements { edit })?;
        let after = candidate.read_pattern_arrangements()?;
        Ok(json!({"before":before,"after":after}))
    }

    pub(crate) fn has_pattern_arrangements(&self) -> bool {
        self.audio
            .as_ref()
            .and_then(|audio| audio.sequence.as_ref())
            .is_some_and(|sequence| sequence.arrangements.is_some())
    }

    pub(crate) fn validate_arrangement_workspace(&self) -> Result<(), String> {
        if self.has_pattern_arrangements() {
            self.require_arrangement_workspace()?;
        }
        Ok(())
    }

    pub(super) fn require_arrangement_workspace(&self) -> Result<(), String> {
        if self.timeline.is_some() || self.episode.is_some() {
            return Err(
                "Pattern arrangements support Audio projects without a Video timeline or Episode"
                    .into(),
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{MidiOptions, tests::tone};

    fn edit(doc: &mut Document, action: Value) -> Result<(), String> {
        doc.edit(&[json!({"op":"edit_arrangements","edit":action})])
    }

    #[test]
    fn variants_keep_split_timing_and_pcm_and_select_song_midi() {
        let mut doc = Document::from_wav(&tone(1, 48_000, 2048), "pcm").unwrap();
        let pcm = doc.bounce_wav(None, Some(2048)).unwrap();
        doc.edit(&[
            json!({"op":"add_pattern","id":"phrase","bars":2}),
            json!({"op":"add_note","pattern":"phrase","id":"note","voice":"keys","start":20,"length":80,"key":65}),
            json!({"op":"place_pattern","pattern":"phrase","id":"line","start":48}),
            json!({"op":"split_placement","id":"line","new_id":"held","at":101}),
        ]).unwrap();
        let authored = doc.inspect()["audio"]["sequence"].clone();
        assert!(authored.get("arrangements").is_none());
        let wav = doc.bounce_wav(None, None).unwrap();
        let midi = doc.export_midi(MidiOptions::default()).unwrap();
        let original_clips = doc.inspect()["audio"]["clips"].clone();

        let clone = json!({"action":"clone","source":"main","id":"outro","name":"Outro"});
        let review = doc
            .preview_pattern_arrangements(serde_json::from_value(clone.clone()).unwrap())
            .unwrap();
        assert_eq!(
            review["after"]["arrangements"][0]["placements"],
            review["after"]["arrangements"][1]["placements"]
        );
        assert_eq!(doc.inspect()["audio"]["sequence"], authored);
        edit(&mut doc, clone).unwrap();
        assert_eq!(doc.bounce_wav(None, None).unwrap(), wav);
        assert_eq!(doc.export_midi(MidiOptions::default()).unwrap(), midi);

        doc.edit(&[
            json!({"op":"set_placement","id":"line","start":140}),
            json!({"op":"set_placement","id":"held","start":193}),
        ])
        .unwrap();
        assert_ne!(doc.export_midi(MidiOptions::default()).unwrap(), midi);
        edit(
            &mut doc,
            json!({"action":"add","id":"break","name":"Break"}),
        )
        .unwrap();
        assert_eq!(
            doc.read_pattern_arrangements().unwrap()["pattern_end_sample"],
            0
        );
        assert_eq!(doc.bounce_wav(None, Some(2048)).unwrap(), pcm);
        for split in [
            crate::audio::MidiSplit::Single,
            crate::audio::MidiSplit::Voice,
        ] {
            let empty = doc
                .export_midi(MidiOptions {
                    split,
                    ..MidiOptions::default()
                })
                .unwrap();
            assert_eq!(&empty[..4], b"MThd");
            assert_eq!(&empty[10..12], &1_u16.to_be_bytes());
            assert_ne!(empty, midi);
            assert!(empty.ends_with(&[0, 255, 47, 0]));
        }
        assert_eq!(doc.inspect()["audio"]["clips"], original_clips);
        let snapshot = doc.inspect();
        assert!(
            doc.edit(&[json!({"op":"remove_pattern","id":"phrase"})])
                .unwrap_err()
                .contains("arrangement")
        );
        assert_eq!(doc.inspect(), snapshot);
        edit(&mut doc, json!({"action":"select","id":"main"})).unwrap();
        assert_eq!(doc.bounce_wav(None, None).unwrap(), wav);
        assert_eq!(doc.export_midi(MidiOptions::default()).unwrap(), midi);
        edit(
            &mut doc,
            json!({"action":"rename","id":"outro","name":"Dusk"}),
        )
        .unwrap();
        edit(&mut doc, json!({"action":"move","id":"break","to":0})).unwrap();
        assert_eq!(
            doc.read_pattern_arrangements().unwrap()["arrangements"][0]["id"],
            "break"
        );
        edit(&mut doc, json!({"action":"remove","id":"main"})).unwrap();
        assert_eq!(doc.read_pattern_arrangements().unwrap()["active"], "outro");
    }

    #[test]
    fn timeline_and_arrangements_cannot_coexist_or_hide_the_saved_playlists() {
        let mut doc = Document::new(64, 64).unwrap();
        edit(
            &mut doc,
            json!({"action":"add","id":"pause","name":"Pause"}),
        )
        .unwrap();
        let before = doc.inspect();
        let set = json!({"op":"set_timeline","fps":24,"frames":48});
        assert!(
            doc.edit(std::slice::from_ref(&set))
                .unwrap_err()
                .contains("arrangements")
        );
        assert_eq!(doc.inspect(), before);
        assert_eq!(doc.read_pattern_arrangements().unwrap()["active"], "pause");
        let proposal = crate::episode::EpisodeProposal {
            brief: crate::episode::EpisodeBrief {
                audience: "Local audience".into(),
                target_duration_us: 1_000_000,
                protected: Vec::new(),
            },
            clips: Vec::new(),
        };
        assert!(
            doc.preview_episode_proposal(&proposal)
                .unwrap_err()
                .contains("arrangements")
        );
        assert_eq!(doc.inspect(), before);

        let mut video = Document::new(64, 64).unwrap();
        video.edit(&[set]).unwrap();
        assert!(
            edit(
                &mut video,
                json!({"action":"add","id":"pause","name":"Pause"})
            )
            .is_err()
        );
        doc.timeline = video.timeline;
        assert!(doc.validate().unwrap_err().contains("arrangements"));
    }

    #[test]
    fn legacy_implicit_playback_survives_enabling_arrangements() {
        let mut doc = Document::new(64, 64).unwrap();
        doc.edit(&[
            json!({"op":"add_pattern","id":"intro","bars":2}),
            json!({"op":"add_note","pattern":"intro","id":"intro-1","voice":"keys","start":24,"length":30,"key":65}),
            json!({"op":"set_tempo","swing":0.5}),
        ]).unwrap();
        let before = doc.bounce_wav(None, None).unwrap();
        let midi = doc.export_midi(MidiOptions::default()).unwrap();
        edit(
            &mut doc,
            json!({"action":"clone","source":"main","id":"copy","name":"Copy"}),
        )
        .unwrap();
        assert_eq!(doc.bounce_wav(None, None).unwrap(), before);
        assert_eq!(doc.export_midi(MidiOptions::default()).unwrap(), midi);
        doc.edit(&[json!({"op":"set_placement","id":"legacy-first-pattern","offset":400})])
            .unwrap();
        edit(&mut doc, json!({"action":"select","id":"main"})).unwrap();
        let original = doc.inspect();
        assert!(
            doc.edit(&[json!({"op":"set_pattern","id":"intro","bars":1})])
                .unwrap_err()
                .contains("Arrangement \"Copy\"")
        );
        assert_eq!(doc.inspect(), original);
        assert!(
            edit(
                &mut doc,
                json!({"action":"rename","id":"copy","name":"MAIN"})
            )
            .is_err()
        );
        assert_eq!(doc.inspect(), original);
        edit(&mut doc, json!({"action":"remove","id":"copy"})).unwrap();
        assert!(edit(&mut doc, json!({"action":"remove","id":"main"})).is_err());
    }
}
