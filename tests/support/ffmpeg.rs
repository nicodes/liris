use std::{
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

/// The FFmpeg for a test. Without a working FFmpeg and FFprobe, the test must end:
/// on a developer machine it is skipped, and in CI this panics, so that no test passes unchecked.
pub fn ffmpeg() -> Option<PathBuf> {
    let tool = |variable: &str, name: &str| {
        let path = std::env::var_os(variable).map_or_else(|| name.into(), PathBuf::from);
        works(&path).then_some(path)
    };
    if let (Some(ffmpeg), Some(_)) = (
        tool("LIRIS_FFMPEG", "ffmpeg"),
        tool("LIRIS_FFPROBE", "ffprobe"),
    ) {
        return Some(ffmpeg);
    }
    let missing =
        "this test needs FFmpeg and FFprobe on PATH, or in LIRIS_FFMPEG and LIRIS_FFPROBE";
    assert!(std::env::var_os("CI").is_none(), "In CI, {missing}");
    // Cargo hides what `eprintln!` writes in a test that passes.
    let thread = std::thread::current();
    let _ = writeln!(
        std::io::stderr(),
        "Skipped {}: {missing}",
        thread.name().unwrap_or("a test")
    );
    None
}

fn works(tool: &Path) -> bool {
    Command::new(tool)
        .arg("-version")
        .output()
        .is_ok_and(|output| output.status.success())
}
