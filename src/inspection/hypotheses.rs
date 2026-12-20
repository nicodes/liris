//! User-authored predictions and outcomes linked to saved observations.
use super::*;

const MAX_HYPOTHESES: usize = 64;
const MAX_LINKS: usize = 8;

pub const MAX_EDIT_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HypothesisStatus {
    #[default]
    Proposed,
    Testing,
    Recorded,
    Abandoned,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Hypothesis {
    id: String,
    prediction: String,
    #[serde(default)]
    status: HypothesisStatus,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    notes: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    outcome: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    observations: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum HypothesisEdit {
    Add {
        id: String,
        prediction: String,
        #[serde(default)]
        status: HypothesisStatus,
        #[serde(default)]
        notes: String,
        #[serde(default)]
        outcome: String,
        #[serde(default)]
        observations: Vec<String>,
    },
    Update {
        id: String,
        prediction: Option<String>,
        status: Option<HypothesisStatus>,
        notes: Option<String>,
        outcome: Option<String>,
        observations: Option<Vec<String>>,
    },
}

impl HypothesisEdit {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_EDIT_BYTES {
            return Err("inspection hypothesis edit exceeds 16 KiB".into());
        }
        serde_json::from_slice(bytes).map_err(|error| format!("invalid hypothesis edit: {error}"))
    }
}

fn note(text: &str, maximum: usize) -> Result<(), String> {
    if text.len() > maximum
        || text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
    {
        return Err(format!(
            "inspection notes and outcomes must be plain text of at most {maximum} bytes"
        ));
    }
    Ok(())
}

impl Evidence {
    pub(super) fn validate_hypotheses(&self) -> Result<(), String> {
        if self.hypotheses.len() > MAX_HYPOTHESES {
            return Err(format!(
                "inspection permits at most {MAX_HYPOTHESES} hypotheses"
            ));
        }
        let mut ids = BTreeSet::new();
        for item in &self.hypotheses {
            identifier(&item.id)?;
            if !ids.insert(&item.id) {
                return Err(format!("duplicate hypothesis ID {:?}", item.id));
            }
            plain(&item.prediction, 600)?;
            note(&item.notes, 2000)?;
            note(&item.outcome, 2000)?;
            if item.status == HypothesisStatus::Recorded && item.outcome.trim().is_empty() {
                return Err("recorded hypotheses require an outcome".into());
            }
            if item.observations.len() > MAX_LINKS {
                return Err(format!(
                    "a hypothesis can link to at most {MAX_LINKS} observations"
                ));
            }
            let mut links = BTreeSet::new();
            for id in &item.observations {
                identifier(id)?;
                if !links.insert(id) {
                    return Err(format!("duplicate hypothesis observation link {id:?}"));
                }
                if !self.steps.iter().any(|step| &step.id == id) {
                    return Err(format!("unknown hypothesis observation {id:?}"));
                }
            }
        }
        Ok(())
    }

    pub(super) fn preserve_hypotheses(&mut self, current: &Self) -> Result<(), String> {
        for id in current
            .hypotheses
            .iter()
            .flat_map(|item| &item.observations)
        {
            let prior = current.steps.iter().find(|step| &step.id == id);
            let replacement = self.steps.iter().find(|step| &step.id == id);
            if prior != replacement || current.scope != self.scope {
                return Err(format!(
                    "replacement would change linked observation {id:?}; update the hypothesis links first"
                ));
            }
        }
        self.hypotheses.clone_from(&current.hypotheses);
        Ok(())
    }

    fn edit_hypothesis(&mut self, edit: HypothesisEdit) -> Result<(), String> {
        match edit {
            HypothesisEdit::Add {
                id,
                prediction,
                status,
                notes,
                outcome,
                observations,
            } => {
                self.hypotheses.push(Hypothesis {
                    id,
                    prediction,
                    status,
                    notes,
                    outcome,
                    observations,
                });
            }
            HypothesisEdit::Update {
                id,
                prediction,
                status,
                notes,
                outcome,
                observations,
            } => {
                if prediction.is_none()
                    && status.is_none()
                    && notes.is_none()
                    && outcome.is_none()
                    && observations.is_none()
                {
                    return Err("give at least one hypothesis field to edit".into());
                }
                let row = self
                    .hypotheses
                    .iter_mut()
                    .find(|row| row.id == id)
                    .ok_or_else(|| format!("unknown hypothesis ID {id:?}"))?;
                if let Some(value) = prediction {
                    row.prediction = value;
                }
                if let Some(value) = status {
                    row.status = value;
                }
                if let Some(value) = notes {
                    row.notes = value;
                }
                if let Some(value) = outcome {
                    row.outcome = value;
                }
                if let Some(value) = observations {
                    row.observations = value;
                }
            }
        }
        self.validate_hypotheses()
    }
}

impl Document {
    pub(crate) fn edit_inspection_hypothesis(
        &mut self,
        edit: HypothesisEdit,
    ) -> Result<(), String> {
        let mut evidence = self
            .inspection()
            .ok_or("save owned observations before adding a hypothesis")?
            .clone();
        evidence.edit_hypothesis(edit)?;
        self.inspection = Some(std::sync::Arc::new(evidence));
        Ok(())
    }
}
