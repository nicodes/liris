use std::sync::atomic::{AtomicBool, Ordering};

use liris::roundtrip::{MAX_WAV_BYTES, Options, ReturnTestSettings, measure, prepare_return_test};
use serde::Deserialize;

use super::{
    ApiError, ApiResult, Bytes, OwnedSemaphorePermit, Reply, SlottedBody, StatusCode, WAV, decode,
    json_reply, response,
};

const MAX_OPTIONS_BYTES: usize = 1024;
pub(super) const MAX_BODY_BYTES: usize = 8 + MAX_OPTIONS_BYTES + 2 * MAX_WAV_BYTES;

#[derive(Deserialize)]
#[serde(untagged)]
enum AnalysisOptions {
    Prepared(PreparedOptions),
    Manual(Options),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparedOptions {
    test_settings: ReturnTestSettings,
    return_channel: u16,
    same_origin: bool,
}

pub(super) fn prepare(
    query: Option<&str>,
    wav: bool,
    slot: OwnedSemaphorePermit,
) -> ApiResult<Reply> {
    let mut rate = None;
    let mut delay = None;
    for part in query.unwrap_or("").split('&') {
        let (name, value) = part.split_once('=').ok_or_else(|| {
            ApiError::invalid("Use sample_rate and max_delay_ms for a return test")
        })?;
        let value = value
            .parse::<u32>()
            .map_err(|_| ApiError::invalid("Return test options must be integers"))?;
        match name {
            "sample_rate" if rate.is_none() => rate = Some(value),
            "max_delay_ms" if delay.is_none() => delay = Some(value),
            _ => {
                return Err(ApiError::invalid(
                    "Unexpected or repeated return test option",
                ));
            }
        }
    }
    let test = prepare_return_test(
        rate.ok_or_else(|| ApiError::invalid("Provide sample_rate"))?,
        delay.ok_or_else(|| ApiError::invalid("Provide max_delay_ms"))?,
    )
    .map_err(ApiError::invalid)?;
    if wav {
        Ok(response(
            StatusCode::OK,
            WAV,
            Bytes::from_owner(SlottedBody {
                bytes: test.wav,
                _slot: slot,
            }),
        ))
    } else {
        Ok(json_reply(StatusCode::OK, test.settings))
    }
}

pub(super) fn post(body: &[u8], cancelled: &AtomicBool) -> ApiResult<Reply> {
    let Some((lengths, data)) = body.split_at_checked(8) else {
        return Err(ApiError::invalid(
            "Expected analysis options followed by two WAVs",
        ));
    };
    let read_length =
        |bytes: &[u8]| u32::from_be_bytes(bytes.try_into().expect("4-byte field")) as usize;
    let options_len = read_length(&lengths[..4]);
    let reference_len = read_length(&lengths[4..]);
    let Some((raw_options, waves)) = data.split_at_checked(options_len) else {
        return Err(ApiError::invalid("Incomplete round-trip analysis options"));
    };
    let Some((reference, returned)) = waves.split_at_checked(reference_len) else {
        return Err(ApiError::invalid("Incomplete reference WAV"));
    };
    if options_len == 0
        || options_len > MAX_OPTIONS_BYTES
        || reference.is_empty()
        || reference.len() > MAX_WAV_BYTES
        || returned.is_empty()
        || returned.len() > MAX_WAV_BYTES
    {
        return Err(ApiError::invalid(
            "Use bounded options and two WAVs of up to 4 MiB each",
        ));
    }
    let options = match decode(raw_options, "Invalid round-trip analysis options")? {
        AnalysisOptions::Manual(options) => options,
        AnalysisOptions::Prepared(options) => options
            .test_settings
            .measurement_options(reference, options.return_channel, options.same_origin)
            .map_err(ApiError::invalid)?,
    };
    let report = measure(reference, returned, &options, || {
        cancelled.load(Ordering::Relaxed)
    })
    .map_err(ApiError::invalid)?;
    Ok(json_reply(StatusCode::OK, report))
}

const MAX_CORRECTION_OPTIONS: usize = 8192;
pub(super) const MAX_CORRECTION_BODY_BYTES: usize = 4 + MAX_CORRECTION_OPTIONS + MAX_WAV_BYTES;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TakeRequest {
    revision: u64,
    options: liris::take_timing::CorrectionOptions,
    review: Option<String>,
}

pub(super) fn correct_take(
    studio: &super::Studio,
    project: Option<&str>,
    apply: bool,
    body: &[u8],
    cancelled: &AtomicBool,
) -> ApiResult<Reply> {
    use liris::{ProjectEdit, ProjectError, ProjectFile};
    let Some((size, data)) = body.split_at_checked(4) else {
        return Err(ApiError::invalid(
            "Expected take timing settings followed by a calibration WAV",
        ));
    };
    let size = u32::from_be_bytes(size.try_into().expect("4-byte field")) as usize;
    let (options, returned) = data
        .split_at_checked(size)
        .filter(|(options, wav)| {
            !options.is_empty()
                && options.len() <= MAX_CORRECTION_OPTIONS
                && !wav.is_empty()
                && wav.len() <= MAX_WAV_BYTES
        })
        .ok_or_else(|| {
            ApiError::invalid("Expected bounded timing settings and a WAV of up to 4 MiB")
        })?;
    let request: TakeRequest = decode(options, "Invalid take timing options")?;
    if apply != request.review.is_some() {
        return Err(ApiError::invalid("Supply the review digest for apply only"));
    }
    let (_, path) = studio.map_project(project)?;
    let project = ProjectFile::new(path);
    let snapshot = project.read().map_err(ApiError::edit)?;
    if snapshot.revision != request.revision {
        return Err(ApiError::edit(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }));
    }
    let cancelled = || cancelled.load(Ordering::Relaxed);
    let plan = snapshot
        .document
        .prepare_take_correction(request.revision, &request.options, returned, cancelled)
        .map_err(ApiError::invalid)?;
    let mut report = plan.report().clone();
    if let Some(review) = request.review {
        let approved = plan.approve(&review).map_err(ApiError::invalid)?;
        let saved = project
            .update_cancellable(
                request.revision,
                ProjectEdit::CorrectTakeTiming(Box::new(approved)),
                cancelled,
            )
            .map_err(ApiError::edit)?;
        report["saved_revision"] = serde_json::json!(saved.revision);
    }
    Ok(json_reply(StatusCode::OK, report))
}
