use std::path::Path;

use serde_json::{Value, json};

use crate::Result;

pub(super) fn quality(value: &str) -> Result<u8> {
    value
        .parse::<u8>()
        .ok()
        .filter(|number| {
            value.bytes().all(|byte| byte.is_ascii_digit()) && (1..=100).contains(number)
        })
        .ok_or_else(|| "JPEG quality must be an integer from 1 to 100".into())
}

pub(super) fn quality_info() -> Value {
    json!({"type":"integer","minimum":1,"maximum":100,"default":liris::JPEG_DEFAULT_QUALITY})
}

pub(super) fn has_jpeg_extension(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|extension| {
        extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg")
    })
}

pub(super) fn check_extension(path: &str, jpeg: bool) -> Result<()> {
    if !jpeg {
        if has_jpeg_extension(path) {
            return Err("The .jpg and .jpeg output extensions require JPEG rendering".into());
        }
    } else if let Some(extension) = Path::new(path).extension()
        && [
            "png", "apng", "gif", "svg", "ora", "webp", "avif", "bmp", "tif", "tiff", "pdf",
        ]
        .into_iter()
        .any(|name| extension.eq_ignore_ascii_case(name))
    {
        return Err(format!(
            "JPEG format conflicts with the .{} output extension",
            extension.to_string_lossy()
        ));
    }
    Ok(())
}
