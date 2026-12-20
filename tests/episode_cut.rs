use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

use liris::ProjectFile;
use serde_json::{Value, json};

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("episode-cut-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_liris"))
            .current_dir(&self.0)
            .env("LIRIS_PREFERENCES_FILE", self.0.join("preferences.json"))
            .arg("video")
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> Value {
        let result = self.run(args);
        assert!(
            result.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice(&result.stdout).unwrap()
    }

    fn refuses(&self, args: &[&str], reason: &str) {
        let before = fs::read(self.0.join("review.json")).unwrap();
        let result = self.run(args);
        assert!(!result.status.success(), "{args:?} succeeded");
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(reason),
            "{args:?}: {result:?}"
        );
        assert_eq!(fs::read(self.0.join("review.json")).unwrap(), before);
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn episode_cut_keeps_protected_ranges_and_requires_re_review_after_a_human_edit() {
    let workspace = Workspace::new();
    let project = "review.json";
    workspace.ok(&["new", project, "--width", "64", "--height", "32"]);
    workspace.ok(&[
        "set-timeline",
        project,
        "--fps",
        "30000/1001",
        "--frames",
        "240",
    ]);
    let path = workspace.0.join(project);
    let mut fixture: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    // Episode editing uses saved source metadata. The fixture needs no decoder or media bytes.
    fixture["document"]["recordings"] = json!([{
        "id":"source-a","path":"camera.mov","sha256":"ab".repeat(32),"byte_length":1,
        "duration_us":7_000_000,"width":48,"height":24,"rotation":0,
        "time_base":{"numerator":1,"denominator":30_000},
        "fps":{"numerator":30_000,"denominator":1001},"video_stream_index":0,
    }]);
    fs::write(&path, serde_json::to_vec(&fixture).unwrap()).unwrap();
    let proposal = json!({
        "brief":{"audience":"Museum members","target_duration_us":500_000,"protected":[
            {"id":"handle","source":{"recording":"source-a","start_us":200_000,"end_us":230_000},"label":"Door opens"}
        ]},
        "clips":[
            {"id":"arrival","source":{"recording":"source-a","start_us":100_000,"end_us":349_999},"reason":"Show the entrance",
                "speed":{"numerator":4,"denominator":3},"transition":{"kind":"dip_to_black","duration_us":100_000}},
            {"id":"inside","source":{"recording":"source-a","start_us":1_100_000,"end_us":1_349_999},"reason":"Identify the room",
                "speed":{"numerator":4,"denominator":3}},
            {"id":"slate","source":{"recording":"source-a","start_us":4_000_000,"end_us":5_000_000},"reason":"Reserve a fallback take"},
        ],
    }).to_string();
    let before = fs::read(&path).unwrap();
    let preview = workspace.ok(&[
        "preview-episode",
        project,
        "--spec",
        &proposal,
        "--if-revision",
        "1",
    ]);
    assert_eq!(preview["preview"]["omitted"][0]["end_us"], 100_000);
    assert_eq!(preview["preview"]["uncovered_protected"], json!([]));
    assert_eq!(fs::read(&path).unwrap(), before);
    workspace.ok(&[
        "save-episode-draft",
        project,
        "--spec",
        &proposal,
        "--if-revision",
        "1",
    ]);
    workspace.refuses(
        &["apply-episode", project, "--if-revision", "2"],
        "Accept or reject",
    );
    workspace.refuses(
        &[
            "edit-episode-choice",
            project,
            "--spec",
            r#"{"action":"trim","id":"arrival","start_us":210000,"end_us":340000}"#,
            "--if-revision",
            "2",
        ],
        "protected",
    );
    let edit = |change: Value, revision: u64| {
        workspace.ok(&[
            "edit-episode-choice",
            project,
            "--spec",
            &change.to_string(),
            "--if-revision",
            &revision.to_string(),
        ])
    };
    edit(
        json!({"action":"decide","id":"arrival","decision":"accepted"}),
        2,
    );
    edit(
        json!({"action":"decide","id":"inside","decision":"accepted"}),
        3,
    );
    edit(
        json!({"action":"decide","id":"slate","decision":"rejected"}),
        4,
    );
    edit(json!({"action":"lock","id":"arrival","locked":true}), 5);
    workspace.refuses(
        &[
            "edit-episode-choice",
            project,
            "--spec",
            r#"{"action":"move","id":"inside","index":0}"#,
            "--if-revision",
            "6",
        ],
        "locked",
    );
    workspace.refuses(
        &[
            "remove-recording",
            project,
            "source-a",
            "--if-revision",
            "6",
        ],
        "episode",
    );
    workspace.ok(&[
        "create",
        project,
        "rectangle",
        "human-title",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "8",
        "--height",
        "4",
    ]);
    assert_eq!(
        workspace.ok(&["read-episode", project])["draft_stale"],
        true
    );
    workspace.refuses(
        &["apply-episode", project, "--if-revision", "6"],
        "revision",
    );
    workspace.refuses(
        &["apply-episode", project, "--if-revision", "7"],
        "re-review",
    );
    workspace.ok(&["review-episode-draft", project, "--if-revision", "7"]);
    let applied = workspace.ok(&["apply-episode", project, "--if-revision", "8"]);
    let program = &applied["program"];
    assert_eq!(program["duration_us"], 374_999);
    assert_eq!(program["frame_count"], 11);
    assert_eq!(program["sample_count"], 18_000);
    assert_eq!(program["clips"][0]["end_frame"], 6);
    assert_eq!(program["clips"][1]["start_frame"], 6);
    assert_eq!(program["clips"][1]["end_frame"], 11);
    assert_eq!(program["clips"][1]["start_sample"], 9_000);
    assert_eq!(program["clips"][1]["end_sample"], 18_000);
    assert_eq!(
        program["omitted"].as_array().unwrap().last().unwrap()["start_us"],
        1_349_999
    );
    let saved = ProjectFile::new(&path).read().unwrap();
    let typed = saved.document.resolve_episode_program().unwrap().unwrap();
    assert_eq!(typed.clip_at_frame(6).unwrap().clip.id, "inside");
    assert_eq!(typed.clip_at_sample(9_000).unwrap().clip.id, "inside");
    assert!(typed.clip_at_frame(11).is_none());
    assert!(typed.clip_at_sample(18_000).is_none());
    let document: Value = serde_json::to_value(&saved.document).unwrap();
    assert_eq!(document["timeline"]["frames"], 11);
    assert_eq!(document["layers"][0]["id"], "human-title");
    workspace.ok(&["undo", project, "--if-revision", "9"]);
    let undone = ProjectFile::new(&path).read().unwrap().document;
    assert!(undone.episode_program().is_none());
    assert!(undone.episode_draft().is_some());
    let document: Value = serde_json::to_value(&undone).unwrap();
    assert_eq!(document["timeline"]["frames"], 240);
    assert_eq!(document["layers"][0]["id"], "human-title");
}
