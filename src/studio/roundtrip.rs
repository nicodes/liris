use std::sync::atomic::{AtomicBool, Ordering};

use liris::roundtrip::{MAX_WAV_BYTES, Options, measure};

use super::{ApiError, ApiResult, Reply, StatusCode, decode, json_reply};

const MAX_OPTIONS_BYTES: usize = 1024;
pub(super) const MAX_BODY_BYTES: usize = 8 + MAX_OPTIONS_BYTES + 2 * MAX_WAV_BYTES;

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
    let options: Options = decode(raw_options, "Invalid round-trip analysis options")?;
    let report = measure(reference, returned, &options, || {
        cancelled.load(Ordering::Relaxed)
    })
    .map_err(ApiError::invalid)?;
    Ok(json_reply(StatusCode::OK, report))
}
