use super::*;
use liris::inspection::{self, CaptureMode, Evidence, HypothesisEdit, Tolerance};

pub(super) struct Request {
    project: Option<String>,
    revision: u64,
    operation: Operation,
}

#[derive(Clone, Copy)]
enum Operation {
    Preview,
    Capture(CaptureMode),
    Verify(Tolerance),
    EditHypothesis,
}

impl Request {
    pub(super) fn parse(
        project: Option<&str>,
        endpoint: &str,
        query: Option<&str>,
    ) -> ApiResult<Self> {
        let (revision, mut fields) = revision_query_fields(query, "inspection")?;
        let operation = match endpoint {
            "inspection-preflight" => Operation::Preview,
            "inspection-hypothesis" => Operation::EditHypothesis,
            "inspection-capture" => {
                if fields.remove("approve_owned").as_deref() != Some("true") {
                    return Err(ApiError::invalid(
                        "capture requires explicit approval of an owned local sample",
                    ));
                }
                Operation::Capture(
                    CaptureMode::parse(fields.remove("mode").as_deref().unwrap_or("new"))
                        .map_err(ApiError::invalid)?,
                )
            }
            "inspection-verify" => Operation::Verify(Tolerance {
                channel: optional(&mut fields, "channel")?.unwrap_or(0),
                pixels: optional(&mut fields, "pixels")?.unwrap_or(0),
            }),
            _ => return Err(ApiError::not_found("Unknown inspection operation")),
        };
        if !fields.is_empty() {
            return Err(ApiError::invalid("unexpected inspection query field"));
        }
        Ok(Self {
            project: project.map(str::to_owned),
            revision,
            operation,
        })
    }

    pub(super) fn is_hypothesis(&self) -> bool {
        matches!(self.operation, Operation::EditHypothesis)
    }

    pub(super) fn execute(self, studio: &Studio, body: &[u8]) -> ApiResult<Reply> {
        let (_, path) = studio.map_project(self.project.as_deref())?;
        let project = ProjectFile::new(path);
        if self.is_hypothesis() {
            let edit = HypothesisEdit::read(body).map_err(ApiError::invalid)?;
            let snapshot = project
                .update(
                    Some(self.revision),
                    ProjectEdit::EditInspectionHypothesis(edit),
                )
                .map_err(ApiError::edit)?;
            let evidence = snapshot
                .document
                .inspection()
                .expect("hypothesis updates saved evidence")
                .summary()
                .map_err(ApiError::invalid)?;
            return Ok(json_reply(
                StatusCode::OK,
                json!({"revision":snapshot.revision,"evidence":evidence}),
            ));
        }
        let snapshot = pinned(&project, self.revision)?;
        let input = Evidence::read(body).map_err(ApiError::invalid)?;
        match self.operation {
            Operation::EditHypothesis => unreachable!("handled before capture decoding"),
            Operation::Preview => Ok(json_reply(
                StatusCode::OK,
                json!({"revision":snapshot.revision,"evidence":input.summary().map_err(ApiError::invalid)?}),
            )),
            Operation::Capture(mode) => {
                let snapshot = project
                    .update(
                        Some(self.revision),
                        ProjectEdit::CaptureInspection(Box::new(input), mode, true),
                    )
                    .map_err(ApiError::edit)?;
                let evidence = snapshot
                    .document
                    .inspection()
                    .expect("capture saves evidence")
                    .summary()
                    .map_err(ApiError::invalid)?;
                Ok(json_reply(
                    StatusCode::OK,
                    json!({"revision":snapshot.revision,"evidence":evidence}),
                ))
            }
            Operation::Verify(tolerance) => {
                let evidence = snapshot
                    .document
                    .inspection()
                    .ok_or_else(|| ApiError::not_found("no inspection evidence is saved"))?;
                let mut report = evidence
                    .verify(&input, tolerance)
                    .map_err(ApiError::invalid)?;
                report["revision"] = json!(snapshot.revision);
                Ok(json_reply(StatusCode::OK, report))
            }
        }
    }
}

fn optional<T: std::str::FromStr>(
    fields: &mut BTreeMap<String, String>,
    key: &str,
) -> ApiResult<Option<T>> {
    fields
        .remove(key)
        .map(|value| {
            value
                .parse()
                .map_err(|_| ApiError::invalid(format!("invalid inspection {key} tolerance")))
        })
        .transpose()
}

fn pinned(project: &ProjectFile, revision: u64) -> ApiResult<liris::Snapshot> {
    let snapshot = project.read().map_err(ApiError::unavailable)?;
    if snapshot.revision != revision {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }));
    }
    Ok(snapshot)
}

pub(super) fn read(
    studio: &Studio,
    project: Option<&str>,
    endpoint: &str,
    query: Option<&str>,
) -> ApiResult<Reply> {
    if endpoint == "inspection-sample.json" {
        if query.is_some() {
            return Err(ApiError::invalid("sample takes no query fields"));
        }
        let bytes = serde_json::to_vec_pretty(&inspection::sample().map_err(ApiError::invalid)?)
            .map_err(ApiError::unavailable)?;
        return attachment(JSON, bytes, "inspection-sample.json");
    }
    let (revision, fields) = revision_query_fields(query, "inspection read")?;
    if !fields.is_empty() {
        return Err(ApiError::invalid("unexpected inspection read query field"));
    }
    let (_, path) = studio.map_project(project)?;
    let snapshot = pinned(&ProjectFile::new(path), revision)?;
    let evidence = snapshot.document.inspection();
    if endpoint == "inspection" {
        let summary = evidence
            .map(Evidence::summary)
            .transpose()
            .map_err(ApiError::invalid)?;
        return Ok(json_reply(
            StatusCode::OK,
            json!({"revision":snapshot.revision,"evidence":summary}),
        ));
    }
    let evidence =
        evidence.ok_or_else(|| ApiError::not_found("no inspection evidence is saved"))?;
    if endpoint == "inspection-handoff.zip" {
        let bytes = evidence.handoff(revision).map_err(ApiError::invalid)?;
        return attachment("application/zip", bytes, "inspection-handoff.zip");
    }
    let step = endpoint
        .strip_prefix("inspection-screenshot/")
        .and_then(|name| name.strip_suffix(".png"))
        .ok_or_else(|| ApiError::not_found("Unknown inspection artifact"))?;
    let bytes = evidence
        .screenshot(step)
        .map_err(ApiError::invalid)?
        .ok_or_else(|| ApiError::not_found("No screenshot for the requested observation"))?;
    Ok(response(StatusCode::OK, PNG, bytes))
}

pub(super) fn compare(
    studio: &Studio,
    id: Option<&str>,
    query: Option<&str>,
    png: bool,
    slot: OwnedSemaphorePermit,
) -> ApiResult<Reply> {
    let (revision, mut fields) = revision_query_fields(query, "screenshot comparison")?;
    let baseline = fields
        .remove("baseline")
        .ok_or_else(|| ApiError::invalid("Choose a baseline screenshot observation"))?;
    let comparison = fields
        .remove("comparison")
        .ok_or_else(|| ApiError::invalid("Choose a comparison screenshot observation"))?;
    let tolerance = Tolerance {
        channel: optional(&mut fields, "channel")?.unwrap_or(0),
        pixels: optional(&mut fields, "pixels")?.unwrap_or(0),
    };
    if !fields.is_empty() {
        return Err(ApiError::invalid(
            "Unexpected screenshot comparison options",
        ));
    }
    let (_, path) = studio.map_project(id)?;
    let snapshot = pinned(&ProjectFile::new(path), revision)?;
    let evidence = snapshot
        .document
        .inspection()
        .ok_or_else(|| ApiError::not_found("No inspection evidence is saved"))?;
    let result = evidence
        .compare_saved_images(&baseline, &comparison, tolerance, png)
        .map_err(ApiError::invalid)?;
    if png {
        let bytes = result.png.ok_or_else(|| {
            ApiError::invalid("No difference mask for screenshots with unequal dimensions")
        })?;
        Ok(response(
            StatusCode::OK,
            PNG,
            Bytes::from_owner(SlottedBody { bytes, _slot: slot }),
        ))
    } else {
        Ok(json_reply(
            StatusCode::OK,
            json!({"revision":revision,"comparison":result.report}),
        ))
    }
}
