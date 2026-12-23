//! The ending of an output name and the format of the file must agree.

use std::path::Path;

use crate::Result;

/// Checks a name for a command that writes only one format. A name without an ending is fine.
pub(crate) fn check(target: &str, format: &str, command: &str) -> Result<()> {
    let Some(ending) = Path::new(target).extension().filter(|_| target != "-") else {
        return Ok(());
    };
    let ending = ending.to_string_lossy().to_ascii_lowercase();
    if ending == format {
        return Ok(());
    }
    let writer = match ending.as_str() {
        "svg" => "liris draw export",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "apng" => "liris draw render",
        "mp4" | "mov" => "liris video render",
        "wav" | "aif" | "aiff" | "aifc" | "flac" | "bwf" | "m4a" => "liris audio bounce",
        "pdf" | "ai" => "liris draw export-vector-pdf",
        "sketch" => "liris canvas export-sketch",
        "penpot" => "liris canvas export-penpot",
        "html" => "liris canvas export-prototype",
        "psd" | "psb" | "ora" => "liris photo export",
        "idml" => "liris canvas export-idml",
        "epub" => "liris canvas export-publication",
        _ => {
            return Err(format!(
                "{command} writes a .{format} file. Give the output a name that ends in .{format}"
            ));
        }
    };
    Err(format!(
        "{command} writes a .{format} file. For .{ending}, use {writer}"
    ))
}
