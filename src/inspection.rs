//! Local workflow evidence, portable handoff, and reproducible comparison.
use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Document, interchange::PackageWriter, raster};

mod hypotheses;
pub use hypotheses::{HypothesisEdit, HypothesisStatus, MAX_EDIT_BYTES};

pub const MAX_INPUT_BYTES: usize = 4 * 1024 * 1024;
const MAX_PNG_BYTES: usize = 1024 * 1024;
const MAX_SCREENSHOT_BYTES: usize = 2 * MAX_PNG_BYTES;
const MAX_SCREENSHOT_PIXELS: u64 = 2_073_600;
const MAX_TOTAL_PIXELS: u64 = 8 * 1024 * 1024;
const MAX_STEPS: usize = 24;
const MAX_FACTS: usize = 24;
const PNG_MAGIC: [u8; 8] = *b"\x89PNG\r\n\x1a\n";
const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum CaptureMode {
    New,
    Append,
    Replace,
}

impl CaptureMode {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "new" => Ok(Self::New),
            "append" => Ok(Self::Append),
            "replace" => Ok(Self::Replace),
            _ => Err("inspection mode must be new, append, or replace".into()),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    version: u32,
    project_label: String,
    scope: Scope,
    #[serde(default)]
    requirements: Vec<String>,
    steps: Vec<Step>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hypotheses: Vec<hypotheses::Hypothesis>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    sample: String,
    implementation: String,
    local_boundary: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Step {
    id: String,
    action: String,
    facts: Vec<Fact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    screenshot_png: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Fact {
    id: String,
    value: FactValue,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(untagged)]
enum FactValue {
    Boolean(bool),
    Integer(i64),
    Text(String),
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tolerance {
    /// A pixel differs if any premultiplied channel, including alpha, differs by more than this.
    pub channel: u8,
    /// Maximum number of differing pixels per screenshot.
    pub pixels: u32,
}

impl Evidence {
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_INPUT_BYTES {
            return Err("inspection input exceeds 4 MiB".into());
        }
        let mut evidence: Self = serde_json::from_slice(bytes)
            .map_err(|error| format!("invalid inspection evidence: {error}"))?;
        if !evidence.hypotheses.is_empty() {
            return Err("edit hypotheses on the saved project, outside of capture input".into());
        }
        evidence.validate_fields()?;
        let mut size = 0;
        let mut pixels = 0;
        for step in &mut evidence.steps {
            step.facts.sort_by(|left, right| left.id.cmp(&right.id));
            if let Some(encoded) = &mut step.screenshot_png {
                let bytes = screenshot_bytes(encoded)?;
                add_pixels(&mut pixels, &bytes)?;
                let (width, height, rgba) = raster::decode_rgba(&bytes, false)?;
                let image = raster::encode_image(width, height, rgba)?;
                add_size(&mut size, image.png.len())?;
                *encoded = STANDARD.encode(&**image.png);
            }
        }
        Ok(evidence)
    }

    pub(crate) fn validate_fields(&self) -> Result<(), String> {
        if self.version != VERSION || self.steps.is_empty() || self.steps.len() > MAX_STEPS {
            return Err("inspection evidence version 1 requires 1 to 24 observations".into());
        }
        plain(&self.project_label, 160)?;
        identifier(&self.scope.sample)?;
        identifier(&self.scope.implementation)?;
        plain(&self.scope.local_boundary, 400)?;
        if self.requirements.len() > MAX_STEPS {
            return Err("inspection evidence permits at most 24 requirements".into());
        }
        for requirement in &self.requirements {
            plain(requirement, 600)?;
        }
        let mut ids = BTreeSet::new();
        for step in &self.steps {
            identifier(&step.id)?;
            if !ids.insert(&step.id) {
                return Err(format!("duplicate observation ID {:?}", step.id));
            }
            plain(&step.action, 300)?;
            if step.facts.is_empty() || step.facts.len() > MAX_FACTS {
                return Err("each inspection observation requires 1 to 24 facts".into());
            }
            let mut ids = BTreeSet::new();
            for fact in &step.facts {
                identifier(&fact.id)?;
                if !ids.insert(&fact.id) {
                    return Err(format!("duplicate fact ID {:?} in {:?}", fact.id, step.id));
                }
                if let FactValue::Text(text) = &fact.value {
                    plain(text, 500)?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn validate_saved(&self) -> Result<(), String> {
        self.validate_fields()?;
        self.validate_hypotheses()?;
        let mut size = 0;
        let mut pixels = 0;
        for step in &self.steps {
            if let Some(encoded) = &step.screenshot_png {
                let bytes = screenshot_bytes(encoded)?;
                add_size(&mut size, bytes.len())?;
                add_pixels(&mut pixels, &bytes)?;
            }
        }
        if size == 0 {
            return Err("saved inspection evidence requires at least one screenshot".into());
        }
        Ok(())
    }

    pub fn summary(&self) -> Result<Value, String> {
        let mut steps = Vec::with_capacity(self.steps.len());
        for step in &self.steps {
            let screenshot = step
                .screenshot_png
                .as_deref()
                .map(|encoded| {
                    let bytes = screenshot_bytes(encoded)?;
                    let [width, height] = dimensions(&bytes)?;
                    Ok::<_, String>(json!({
                        "artifact": format!("screenshots/{}.png", step.id),
                        "sha256": format!("{:x}", Sha256::digest(&bytes)),
                        "width": width, "height": height, "bytes": bytes.len(),
                    }))
                })
                .transpose()?;
            steps.push(json!({
                "id": step.id, "action": step.action, "facts": step.facts, "screenshot": screenshot,
            }));
        }
        let mut summary = json!({"version":VERSION, "project_label":self.project_label, "scope":self.scope,
            "requirements":self.requirements, "steps":steps});
        if !self.hypotheses.is_empty() {
            summary["hypotheses"] = json!(self.hypotheses);
        }
        Ok(summary)
    }

    pub fn screenshot(&self, step: &str) -> Result<Option<Vec<u8>>, String> {
        self.steps
            .iter()
            .find(|item| item.id == step)
            .and_then(|item| item.screenshot_png.as_deref())
            .map(screenshot_bytes)
            .transpose()
    }

    pub fn handoff(&self, revision: u64) -> Result<Vec<u8>, String> {
        let mut package = PackageWriter::new("inspection handoff");
        let task = json!({
            "format":"liris-inspection-handoff", "revision":revision,
            "instructions":"Independently implement the stated requirements and record the observed facts and screenshots. Submit a version 1 inspection capture with a distinct implementation ID for verification.",
            "target":self.summary()?,
        });
        package.file(
            "task.json",
            &serde_json::to_vec_pretty(&task).map_err(|e| e.to_string())?,
        )?;
        for step in &self.steps {
            if let Some(encoded) = &step.screenshot_png {
                let bytes = screenshot_bytes(encoded)?;
                raster::decode_rgba(&bytes, true)?;
                package.file(&format!("screenshots/{}.png", step.id), &bytes)?;
            }
        }
        package.finish()
    }

    pub fn verify(&self, candidate: &Self, tolerance: Tolerance) -> Result<Value, String> {
        if self.scope.sample != candidate.scope.sample {
            return Err("candidate belongs to a different local sample".into());
        }
        if self.scope.implementation == candidate.scope.implementation {
            return Err(
                "candidate must declare an independently authored implementation ID".into(),
            );
        }
        if u64::from(tolerance.pixels) > MAX_SCREENSHOT_PIXELS {
            return Err("pixel tolerance exceeds the screenshot area limit".into());
        }
        let actual: BTreeMap<_, _> = candidate
            .steps
            .iter()
            .enumerate()
            .map(|(i, step)| (step.id.as_str(), (i, step)))
            .collect();
        let mut results = Vec::with_capacity(self.steps.len());
        let mut passed = true;
        for (index, expected) in self.steps.iter().enumerate() {
            let Some(&(actual_index, observed)) = actual.get(expected.id.as_str()) else {
                passed = false;
                results.push(
                    json!({"id":expected.id, "passed":false,"issues":["missing_observation"]}),
                );
                continue;
            };
            let behavior = compare_behavior(expected, observed, index == actual_index);
            let visual = compare_screenshot(expected, observed, tolerance)?;
            let no_behavior_issues = behavior["passed"] == true;
            let no_visual_issues = visual["passed"] == true;
            passed &= no_behavior_issues && no_visual_issues;
            results.push(
                json!({"id":expected.id,"passed":no_behavior_issues && no_visual_issues,
                "behavior":behavior,"visual":visual}),
            );
        }
        let expected_ids: BTreeSet<_> = self.steps.iter().map(|step| step.id.as_str()).collect();
        let extra: Vec<_> = candidate
            .steps
            .iter()
            .filter(|step| !expected_ids.contains(step.id.as_str()))
            .map(|step| &step.id)
            .collect();
        passed &= extra.is_empty();
        Ok(
            json!({"passed":passed,"sample":self.scope.sample,"reference":self.scope.implementation,
            "candidate":candidate.scope.implementation,"tolerance":tolerance,"steps":results,"unexpected_observations":extra}),
        )
    }
}

impl Document {
    pub fn inspection(&self) -> Option<&Evidence> {
        self.inspection.as_deref()
    }

    pub(crate) fn capture_inspection(
        &mut self,
        mut evidence: Evidence,
        mode: CaptureMode,
    ) -> Result<(), String> {
        if !evidence.hypotheses.is_empty() {
            return Err("edit hypotheses on the saved project, outside of capture input".into());
        }
        match (mode, self.inspection()) {
            (CaptureMode::New, Some(_)) => {
                return Err("inspection already exists; explicitly append or replace".into());
            }
            (CaptureMode::Append | CaptureMode::Replace, None) => {
                return Err("capture new evidence before appending or replacing".into());
            }
            (CaptureMode::Replace, Some(current)) => evidence.preserve_hypotheses(current)?,
            (CaptureMode::Append, Some(current)) => {
                if evidence.project_label != current.project_label
                    || evidence.scope != current.scope
                {
                    return Err(
                        "appended evidence must keep the saved project label and capture scope"
                            .into(),
                    );
                }
                let mut next = current.clone();
                for requirement in evidence.requirements {
                    if !next.requirements.contains(&requirement) {
                        next.requirements.push(requirement);
                    }
                }
                next.steps.append(&mut evidence.steps);
                evidence = next;
            }
            _ => {}
        }
        evidence.validate_saved()?;
        self.inspection = Some(std::sync::Arc::new(evidence));
        Ok(())
    }
}

fn compare_behavior(expected: &Step, observed: &Step, order: bool) -> Value {
    let a: BTreeMap<_, _> = expected
        .facts
        .iter()
        .map(|fact| (&fact.id, &fact.value))
        .collect();
    let b: BTreeMap<_, _> = observed
        .facts
        .iter()
        .map(|fact| (&fact.id, &fact.value))
        .collect();
    let keys: BTreeSet<_> = a.keys().chain(b.keys()).copied().collect();
    let mut differences = Vec::new();
    for key in keys {
        if a.get(key) != b.get(key) {
            differences.push(json!({"fact":key,"expected":a.get(key),"actual":b.get(key)}));
        }
    }
    let action = expected.action == observed.action;
    json!({"passed":order && action && differences.is_empty(),"order_matches":order,"action_matches":action,
        "expected_action":expected.action,"actual_action":observed.action,"fact_differences":differences})
}

fn compare_screenshot(
    expected: &Step,
    observed: &Step,
    tolerance: Tolerance,
) -> Result<Value, String> {
    let Some(expected) = &expected.screenshot_png else {
        return Ok(json!({"passed":true,"status":"not_required"}));
    };
    let Some(observed) = &observed.screenshot_png else {
        return Ok(json!({"passed":false,"status":"missing_screenshot"}));
    };
    let (wa, ha, a) = raster::decode_rgba(&screenshot_bytes(expected)?, true)?;
    let (wb, hb, b) = raster::decode_rgba(&screenshot_bytes(observed)?, true)?;
    if (wa, ha) != (wb, hb) {
        return Ok(
            json!({"passed":false,"status":"different_dimensions","expected":[wa,ha],"actual":[wb,hb]}),
        );
    }
    let mut different = 0;
    let mut peak = 0;
    for (a, b) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        let mut delta = a[3].abs_diff(b[3]);
        for i in 0..3 {
            delta = delta.max(premultiply(a[i], a[3]).abs_diff(premultiply(b[i], b[3])));
        }
        peak = peak.max(delta);
        different += u32::from(delta > tolerance.channel);
    }
    let passed = different <= tolerance.pixels;
    Ok(
        json!({"passed":passed,"status":if passed {"matched"} else {"pixel_difference"},
        "width":wa,"height":ha,"differing_pixels":different,"peak_channel_difference":peak}),
    )
}

fn premultiply(value: u8, alpha: u8) -> u8 {
    ((u16::from(value) * u16::from(alpha) + 127) / 255) as u8
}

fn plain(text: &str, limit: usize) -> Result<(), String> {
    if text.trim().is_empty() || text.len() > limit || text.chars().any(char::is_control) {
        return Err(format!(
            "inspection text must contain 1 to {limit} bytes of plain text"
        ));
    }
    Ok(())
}

fn identifier(text: &str) -> Result<(), String> {
    if text.is_empty()
        || text.len() > 48
        || text.starts_with('-')
        || text.ends_with('-')
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    {
        return Err(
            "inspection IDs use up to 48 lowercase ASCII letters, digits, and interior hyphens"
                .into(),
        );
    }
    Ok(())
}

fn add_size(total: &mut usize, bytes: usize) -> Result<(), String> {
    *total += bytes;
    if bytes > MAX_PNG_BYTES || *total > MAX_SCREENSHOT_BYTES {
        return Err("inspection screenshots exceed 1 MiB per image or 2 MiB total".into());
    }
    Ok(())
}

fn add_pixels(total: &mut u64, bytes: &[u8]) -> Result<(), String> {
    let [width, height] = dimensions(bytes)?;
    *total += u64::from(width) * u64::from(height);
    if *total > MAX_TOTAL_PIXELS {
        return Err("inspection exceeds eight million screenshot pixels".into());
    }
    Ok(())
}

fn screenshot_bytes(encoded: &str) -> Result<Vec<u8>, String> {
    if encoded.len() > MAX_PNG_BYTES.div_ceil(3) * 4 {
        return Err("inspection screenshot exceeds 1 MiB".into());
    }
    let bytes = STANDARD
        .decode(encoded)
        .map_err(|_| "inspection screenshot must be plain base64-encoded PNG")?;
    if bytes.len() > MAX_PNG_BYTES {
        return Err("inspection screenshot exceeds 1 MiB".into());
    }
    dimensions(&bytes)?;
    Ok(bytes)
}

fn dimensions(bytes: &[u8]) -> Result<[u32; 2], String> {
    if bytes.len() < 33 || !bytes.starts_with(&PNG_MAGIC) || &bytes[12..16] != b"IHDR" {
        return Err("inspection screenshot must be a PNG".into());
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().expect("four width bytes"));
    let height = u32::from_be_bytes(bytes[20..24].try_into().expect("four height bytes"));
    if !(1..=2048).contains(&width)
        || !(1..=2048).contains(&height)
        || u64::from(width) * u64::from(height) > MAX_SCREENSHOT_PIXELS
    {
        return Err(
            "inspection screenshot exceeds 2048 pixels per side or 2,073,600 pixels".into(),
        );
    }
    Ok([width, height])
}

/// A portable sample of a local review queue with original artwork.
pub fn sample() -> Result<Value, String> {
    let mut steps = Vec::new();
    for (index, (id, action, label)) in [
        ("open", "Open sample", "Waiting"),
        ("review", "Mark reviewed", "Reviewed"),
        ("send", "Send item", "Sent"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut pixels = Vec::with_capacity(320 * 176 * 4);
        for y in 0..176 {
            for x in 0..320 {
                let mut rgb = [22, 31, 48];
                if (12..308).contains(&x) && (12..164).contains(&y) {
                    rgb = [39, 54, 75];
                }
                if (26..294).contains(&x) && (36..42).contains(&y) {
                    rgb = [205, 226, 238];
                }
                if (26..294).contains(&x) && (68..118).contains(&y) {
                    rgb = [17, 26, 39];
                }
                for n in 0..3 {
                    let left = 41 + 84 * n;
                    if (left..left + 69).contains(&x) && (86..100).contains(&y) {
                        rgb = if n <= index {
                            [46, 197, 166]
                        } else {
                            [83, 105, 128]
                        };
                    }
                }
                pixels.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
        let png = raster::encode_image(320, 176, pixels)?;
        steps.push(
            json!({"id":id,"action":action,"facts":[{"id":"phase","value":label},
            {"id":"can-send","value": index == 1}],"screenshot_png":STANDARD.encode(&**png.png)}),
        );
    }
    Ok(
        json!({"version":VERSION,"project_label":"Review queue","scope":{"sample":"review-queue",
        "implementation":"studio-sample","local_boundary":"The three-state review card in the local project dialog"},
        "requirements":["An item starts waiting.","Reviewing an item makes Send available.","A sent item cannot be sent again."],"steps":steps}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_json(value: &Value) -> Result<Evidence, String> {
        Evidence::read(&serde_json::to_vec(value).unwrap())
    }

    #[test]
    fn inspection_verification_separates_behavior_missing_artifacts_and_pixel_tolerance() {
        let sample = sample().unwrap();
        let expected = read_json(&sample).unwrap();
        let mut independent = sample.clone();
        independent["scope"]["implementation"] = json!("independent-queue");
        let matched = expected
            .verify(&read_json(&independent).unwrap(), Tolerance::default())
            .unwrap();
        assert_eq!(matched["passed"], true);
        independent["steps"][0]["facts"][0]["value"] = json!("Broken");
        independent["steps"][1]
            .as_object_mut()
            .unwrap()
            .remove("screenshot_png");
        let png = expected.screenshot("send").unwrap().unwrap();
        let (width, height, mut rgba) = raster::decode_rgba(&png, true).unwrap();
        rgba[0] += 7;
        let modified = raster::encode_image(width, height, rgba).unwrap();
        independent["steps"][2]["screenshot_png"] = json!(STANDARD.encode(&**modified.png));
        let observed = read_json(&independent).unwrap();
        let strict = expected.verify(&observed, Tolerance::default()).unwrap();
        assert_eq!(strict["passed"], false);
        assert_eq!(
            strict["steps"][0]["behavior"]["fact_differences"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(strict["steps"][1]["visual"]["status"], "missing_screenshot");
        assert_eq!(strict["steps"][2]["visual"]["differing_pixels"], 1);
        assert_eq!(strict["steps"][2]["visual"]["peak_channel_difference"], 7);
        let lenient = expected
            .verify(
                &observed,
                Tolerance {
                    channel: 7,
                    pixels: 0,
                },
            )
            .unwrap();
        assert_eq!(lenient["steps"][2]["passed"], true);
        independent["steps"].as_array_mut().unwrap().pop();
        let missing = expected
            .verify(&read_json(&independent).unwrap(), Tolerance::default())
            .unwrap();
        assert_eq!(missing["steps"][2]["issues"][0], "missing_observation");
    }

    #[test]
    fn inspection_rejects_duplicate_unbounded_and_malformed_evidence() {
        let input = sample().unwrap();
        assert!(
            read_json(&input)
                .unwrap()
                .verify(&read_json(&input).unwrap(), Tolerance::default())
                .is_err()
        );
        let mut duplicate = input.clone();
        duplicate["steps"][0]["id"] = duplicate["steps"][1]["id"].clone();
        assert!(read_json(&duplicate).unwrap_err().contains("duplicate"));
        let mut bad_image = input.clone();
        bad_image["steps"][0]["screenshot_png"] = json!("aGVsbG8=");
        assert!(read_json(&bad_image).unwrap_err().contains("PNG"));
        assert!(Evidence::read(&vec![b' '; MAX_INPUT_BYTES + 1]).is_err());
    }
}
