use std::{
    fs,
    process::{Command, Output},
};

use liris::{Document, ProjectFile};
use serde_json::Value;

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_liris"))
        .env_remove("LIRIS_MEDIA_ROOT")
        .args(args)
        .output()
        .unwrap()
}

fn json(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn recording_cli_describes_root_and_revision_options() {
    let help = json(cli(&["video", "describe", "attach-recording"]));
    assert_eq!(help["verb"], "attach-recording");
    assert!(help["syntax"].as_str().unwrap().contains("--if-revision N"));
    assert!(
        help["syntax"]
            .as_str()
            .unwrap()
            .contains("--media-root DIR")
    );
    assert!(help["syntax"].as_str().unwrap().contains("[--id ID]"));
    let without_root = cli(&["video", "browse-recordings"]);
    assert!(!without_root.status.success());
    assert!(String::from_utf8_lossy(&without_root.stderr).contains("LIRIS_MEDIA_ROOT"));
}

#[test]
fn recording_cli_browses_one_root_and_guards_project_before_probing() {
    let path = fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("liris-recording-cli-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&path).unwrap();
    fs::create_dir(path.join("takes")).unwrap();
    fs::write(path.join("take.mp4"), b"invalid movie").unwrap();
    fs::write(path.join("ignore.jpg"), b"not a movie").unwrap();
    let edit = path.join("edit.json");
    let snapshot = ProjectFile::new(&edit)
        .create(Document::new(8, 8).unwrap())
        .unwrap();
    let root = path.to_str().unwrap();
    let edit = edit.to_str().unwrap();
    let browse = json(cli(&["video", "browse-recordings", "--media-root", root]));
    assert_eq!(browse["entries"].as_array().unwrap().len(), 2);
    assert_eq!(browse["entries"][0]["path"], "takes");
    assert_eq!(browse["entries"][1]["path"], "take.mp4");
    let list = json(cli(&["video", "list-recordings", edit]));
    assert_eq!(list["revision"], snapshot.revision);
    assert_eq!(list["recordings"].as_array().unwrap().len(), 0);
    let before = fs::read(edit).unwrap();
    let stale = (snapshot.revision + 1).to_string();
    let result = cli(&[
        "video",
        "attach-recording",
        edit,
        "take.mp4",
        "--if-revision",
        &stale,
        "--media-root",
        root,
    ]);
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("revision"), "{error}");
    assert_eq!(fs::read(edit).unwrap(), before);
    fs::remove_dir_all(path).unwrap();
}
