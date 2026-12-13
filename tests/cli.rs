use serde_json::Value;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::process::{self, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const PROJECT: &str = "drawing.json";

struct Workspace(PathBuf);

impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let temp = std::env::temp_dir();
        loop {
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = temp.join(format!("liris-cli-{}-{sequence}", process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create test workspace {}: {error}", path.display()),
            }
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_liris"));
        command.current_dir(&self.0).arg("draw").args(args);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("launch liris")
    }

    fn ok(&self, args: &[&str]) -> Value {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "draw {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!(
                "draw {args:?} returned invalid JSON: {error}: {}",
                String::from_utf8_lossy(&output.stdout)
            )
        })
    }

    fn fails(&self, args: &[&str]) {
        let output = self.run(args);
        assert!(
            !output.status.success(),
            "draw {args:?} succeeded: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        let error: Value = serde_json::from_slice(&output.stderr).unwrap_or_else(|error| {
            panic!(
                "draw {args:?} returned invalid error JSON: {error}: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
        assert!(error.is_object(), "draw {args:?} returned {error}");
    }

    fn create_project(&self) -> Value {
        self.ok(&["new", PROJECT, "--width", "192", "--height", "96"])
    }

    fn create_dot(&self) -> Value {
        self.ok(&[
            "create", PROJECT, "ellipse", "dot", "--x", "20", "--y", "28", "--width", "40",
            "--height", "40", "--fill", "#ff6535",
        ])
    }

    fn inspect(&self) -> Value {
        self.ok(&["inspect", PROJECT])
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn assert_dot(doc: &Value, revision: u64, x: f64, y: f64, fill: &str) {
    assert_eq!(doc["revision"], revision);
    let layers = doc["layers"].as_array().expect("inspect lists layers");
    assert_eq!(layers.len(), 1);
    let dot = &layers[0];
    assert_eq!(dot["id"], "dot");
    assert_eq!(dot["x"].as_f64(), Some(x));
    assert_eq!(dot["y"].as_f64(), Some(y));
    assert_eq!(dot["fill"], fill);
}

#[test]
fn persists_edits_selection_and_history_between_invocations() {
    let workspace = Workspace::new();
    assert_eq!(workspace.create_project()["revision"], 0);
    let initial = workspace.inspect();
    assert_eq!(initial["width"].as_f64(), Some(192.0));
    assert_eq!(initial["height"].as_f64(), Some(96.0));
    assert_eq!(initial["layers"].as_array().unwrap().len(), 0);
    assert!(workspace.ok(&["selection", PROJECT]).is_null());

    assert_eq!(workspace.create_dot()["revision"], 1);
    assert_eq!(
        workspace.ok(&["move", PROJECT, "dot", "--x", "10", "--y", "15"])["revision"],
        2
    );
    assert_eq!(
        workspace.ok(&["set", PROJECT, "dot", "--fill", "#00ff00"])["revision"],
        3
    );
    assert_dot(&workspace.inspect(), 3, 10.0, 15.0, "#00ff00");

    assert_eq!(workspace.ok(&["undo", PROJECT])["revision"], 4);
    assert_dot(&workspace.inspect(), 4, 10.0, 15.0, "#ff6535");
    assert_eq!(workspace.ok(&["redo", PROJECT])["revision"], 5);
    assert_dot(&workspace.inspect(), 5, 10.0, 15.0, "#00ff00");

    workspace.ok(&["select", PROJECT, "dot"]);
    assert_eq!(workspace.ok(&["selection", PROJECT])["id"], "dot");
    assert_eq!(workspace.inspect()["selection"], "dot");
}

#[test]
fn rejects_stale_revisions_and_applies_batches_atomically() {
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.create_dot();

    assert_eq!(
        workspace.ok(&[
            "move",
            PROJECT,
            "dot",
            "--x",
            "10",
            "--y",
            "15",
            "--if-revision",
            "1",
        ])["revision"],
        2
    );
    let before_failure = workspace.inspect();
    workspace.fails(&[
        "move",
        PROJECT,
        "dot",
        "--x",
        "99",
        "--y",
        "99",
        "--if-revision",
        "1",
    ]);
    assert_eq!(workspace.inspect(), before_failure);

    workspace.fails(&[
        "apply",
        PROJECT,
        r#"[{"op":"move","id":"dot","x":15,"y":21},{"op":"move","id":"missing","x":0,"y":0}]"#,
    ]);
    assert_eq!(workspace.inspect(), before_failure);

    assert_eq!(
        workspace.ok(&[
            "apply",
            PROJECT,
            r#"[{"op":"move","id":"dot","x":15,"y":21},{"op":"move","id":"dot","x":24,"y":25}]"#,
        ])["revision"],
        3
    );
    assert_dot(&workspace.inspect(), 3, 24.0, 25.0, "#ff6535");

    workspace.ok(&["undo", PROJECT]);
    assert_dot(&workspace.inspect(), 4, 10.0, 15.0, "#ff6535");
}

#[test]
fn exports_svg_geometry_and_preserves_existing_files() {
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.create_dot();
    let project_path = workspace.0.join(PROJECT);
    let output_path = workspace.0.join("drawing.svg");
    let project_before = fs::read(&project_path).unwrap();

    let output = workspace.run(&["export", PROJECT, "drawing.svg"]);
    assert!(
        output.status.success(),
        "SVG export failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let svg = fs::read_to_string(&output_path).unwrap();
    assert!(svg.contains("<svg") && svg.contains("</svg>"), "{svg}");
    let ellipse = svg
        .split_once("<ellipse")
        .and_then(|(_, tail)| tail.split_once('>'))
        .map(|(attributes, _)| attributes)
        .unwrap_or_else(|| panic!("SVG has no ellipse: {svg}"));
    for (name, expected) in [("cx", 40.0), ("cy", 48.0), ("rx", 20.0), ("ry", 20.0)] {
        let (_, value) = ellipse
            .split_once(&format!(" {name}=\""))
            .unwrap_or_else(|| panic!("SVG ellipse has no {name}: {ellipse}"));
        let (number, _) = value.split_once('"').unwrap();
        assert_eq!(number.parse::<f64>().unwrap(), expected, "{name}");
    }
    assert!(ellipse.contains("fill=\"#ff6535\""), "{ellipse}");

    fs::write(&output_path, b"existing user data").unwrap();
    workspace.fails(&["export", PROJECT, "drawing.svg"]);
    assert_eq!(fs::read(&output_path).unwrap(), b"existing user data");
    assert_eq!(fs::read(&project_path).unwrap(), project_before);
}

#[test]
fn rejects_invalid_arguments_without_changing_the_project() {
    let workspace = Workspace::new();
    workspace.fails(&["new", PROJECT, "--width", "0", "--height", "96"]);
    assert!(!workspace.0.join(PROJECT).exists());

    workspace.create_project();
    workspace.create_dot();
    let before = workspace.inspect();

    workspace.fails(&["move", PROJECT, "dot", "--x", "abc", "--y", "15"]);
    workspace.fails(&["move", PROJECT, "dot", "--x", "10", "--unknown", "15"]);
    workspace.fails(&["apply", PROJECT, "["]);
    assert_eq!(workspace.inspect(), before);
}

#[test]
fn persists_and_exports_path_edits_with_strokes() {
    const ORIGINAL: &str = "M 0 0 L 12 0 Q 10 8 0 10 Z";
    const EDITED: &str = "M 0 0 L 8 6 C 9 7 10 8 12 10 Z";
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.ok(&[
        "create",
        PROJECT,
        "path",
        "mark",
        "--x",
        "4",
        "--y",
        "6",
        "--width",
        "12",
        "--height",
        "10",
        "--d",
        ORIGINAL,
        "--fill",
        "none",
        "--stroke",
        "#aa2244",
        "--stroke-width",
        "2",
    ]);
    let original = workspace.ok(&["inspect", PROJECT, "mark"]);
    assert_eq!(original["d"], ORIGINAL);
    assert_eq!(original["fill"], "none");
    assert_eq!(original["stroke"], "#aa2244");
    assert_eq!(original["stroke_width"].as_f64(), Some(2.0));

    workspace.ok(&[
        "set",
        PROJECT,
        "mark",
        "--d",
        EDITED,
        "--width",
        "24",
        "--stroke-width",
        "3",
    ]);
    let edited = workspace.ok(&["inspect", PROJECT, "mark"]);
    assert_eq!(edited["d"], EDITED);
    assert_eq!(edited["width"].as_f64(), Some(24.0));
    assert_eq!(edited["stroke_width"].as_f64(), Some(3.0));

    let prior = workspace.inspect();
    workspace.fails(&[
        "apply",
        PROJECT,
        r##"[{"op":"set","id":"mark","stroke":"#567"},{"op":"set","id":"mark","d":"M 0 0 L 1"}]"##,
    ]);
    assert_eq!(workspace.inspect(), prior);
    workspace.fails(&["set", PROJECT, "mark", "--stroke-width", "zero"]);
    workspace.fails(&["set", PROJECT, "mark", "--stroke-width", "0"]);
    assert_eq!(workspace.inspect(), prior);

    workspace.ok(&["undo", PROJECT]);
    assert_eq!(workspace.ok(&["inspect", PROJECT, "mark"]), original);
    workspace.ok(&["redo", PROJECT]);
    assert_eq!(workspace.ok(&["inspect", PROJECT, "mark"]), edited);

    workspace.ok(&["export", PROJECT, "paths.svg"]);
    let svg = fs::read_to_string(workspace.0.join("paths.svg")).unwrap();
    let path = svg
        .split_once("<path ")
        .and_then(|(_, tail)| tail.split_once('>'))
        .map(|(attributes, _)| attributes)
        .unwrap_or_else(|| panic!("SVG has no path: {svg}"));
    for attribute in [
        format!("d=\"{EDITED}\""),
        "fill=\"none\"".into(),
        "stroke=\"#aa2244\"".into(),
        "stroke-width=\"3\"".into(),
    ] {
        assert!(path.contains(&attribute), "{path}");
    }
    assert!(
        path.contains("transform=\"translate(4 6) scale(2 1)\""),
        "{path}"
    );
}

#[test]
fn accepts_stroke_properties_on_rectangles_and_ellipses() {
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.create_dot();
    workspace.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "box",
        "--x",
        "5",
        "--y",
        "10",
        "--width",
        "30",
        "--height",
        "20",
        "--stroke",
        "#123456",
        "--stroke-width",
        "2",
    ]);
    workspace.ok(&[
        "apply",
        PROJECT,
        r##"[{"op":"set","id":"dot","fill":"none","stroke":"#fedcba","stroke_width":4}]"##,
    ]);
    let ellipse = workspace.ok(&["inspect", PROJECT, "dot"]);
    assert_eq!(ellipse["fill"], "none");
    assert_eq!(ellipse["stroke"], "#fedcba");
    assert_eq!(ellipse["stroke_width"].as_f64(), Some(4.0));
    let rectangle = workspace.ok(&["inspect", PROJECT, "box"]);
    assert_eq!(rectangle["stroke"], "#123456");
    assert_eq!(rectangle["stroke_width"].as_f64(), Some(2.0));

    let prior = workspace.inspect();
    workspace.fails(&["set", PROJECT, "box", "--d", "M 0 0 L 1 1"]);
    workspace.fails(&[
        "move", PROJECT, "dot", "--x", "1", "--y", "2", "--stroke", "#fff",
    ]);
    workspace.fails(&[
        "set",
        PROJECT,
        "dot",
        "--stroke-width",
        "2",
        "--stroke-width",
        "3",
    ]);
    assert_eq!(workspace.inspect(), prior);
}

#[test]
fn discovers_workspaces_and_rejects_planned_edits() {
    let workspace = Workspace::new();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_liris"))
            .current_dir(&workspace.0)
            .args(args)
            .output()
            .unwrap()
    };

    let help = workspace.ok(&["--help"]);
    for flag in ["help", "--help"] {
        let output = run(&[flag]);
        assert!(output.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            help
        );
    }
    let workspaces = help["workspaces"].as_array().unwrap();
    let names = [
        "canvas", "draw", "photo", "video", "audio", "sculpt", "docs",
    ];
    assert_eq!(workspaces.len(), names.len());
    workspace.create_project();
    workspace.create_dot();
    let project_path = workspace.0.join(PROJECT);
    let before = fs::read(&project_path).unwrap();
    for (entry, name) in workspaces.iter().zip(names) {
        assert_eq!(entry["name"], name);
        if name == "draw" {
            assert_eq!(entry["status"], "partial");
            continue;
        }
        assert_eq!(entry["status"], "planned");
        let output = run(&[name, "delete", PROJECT, "dot"]);
        assert!(!output.status.success());
        let error = serde_json::from_slice::<Value>(&output.stderr).unwrap();
        assert_eq!(
            error["error"],
            format!("The {name} workspace is planned. Run liris help")
        );
    }
    let output = run(&["delete", PROJECT, "dot"]);
    assert!(!output.status.success());
    let error = serde_json::from_slice::<Value>(&output.stderr).unwrap();
    assert_eq!(error["error"], "Expected liris draw VERB. Run liris help");
    assert_eq!(fs::read(project_path).unwrap(), before);

    let description = workspace.ok(&["describe", "create"]);
    assert!(
        description["examples"][0]
            .as_str()
            .unwrap()
            .starts_with("liris draw create ")
    );
    let output = run(&["vector", "describe", "create"]);
    assert!(output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        description
    );

    let output = run(&["vector", "inspect", PROJECT]);
    assert!(output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        workspace.inspect()
    );
}

#[test]
fn describes_draw_verbs_without_opening_a_project() {
    let workspace = Workspace::new();
    let help = workspace.ok(&["--help"]);
    for verb in help["commands"].as_object().unwrap().keys() {
        let description = workspace.ok(&["describe", verb]);
        assert_eq!(description["verb"], *verb);
        assert!(description["arguments"].is_array());
        assert!(description["options"].is_array());
        assert!(!description["examples"].as_array().unwrap().is_empty());
    }

    let create = workspace.ok(&["describe", "create"]);
    assert_eq!(workspace.ok(&["create", "--help"]), create);
    let kinds = &create["arguments"][1]["values"];
    assert!(kinds.as_array().unwrap().contains(&Value::from("path")));
    let options = create["options"].as_array().unwrap();
    let option = |name| options.iter().find(|item| item["name"] == name).unwrap();
    assert_eq!(option("--x")["required"], true);
    assert_eq!(option("--d")["required_when"]["kind"], "path");
    assert_eq!(option("--stroke-width")["type"], "positive-number");

    let apply = workspace.ok(&["describe", "apply"]);
    assert!(apply["batch_example"].is_array());
    workspace.fails(&["describe", "absent"]);
    workspace.fails(&["describe", "create", PROJECT]);
    assert!(!workspace.0.join(PROJECT).exists());

    workspace.create_project();
    let batch = apply["batch_example"].to_string();
    assert_eq!(workspace.ok(&["apply", PROJECT, &batch])["revision"], 1);
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "mark"])["stroke"],
        "#003344"
    );
}

#[test]
fn commits_only_one_concurrent_edit_at_a_given_revision() {
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.create_dot();
    let children = ["31", "47"].map(|x| {
        workspace
            .command(&[
                "move",
                PROJECT,
                "dot",
                "--x",
                x,
                "--y",
                "15",
                "--if-revision",
                "1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("launch concurrent edit")
    });
    let results = children.map(|child| child.wait_with_output().unwrap());
    let wins = results.each_ref().map(|result| result.status.success());
    assert_ne!(wins[0], wins[1], "{results:?}");
    let (x, winner, loser) = if wins[0] {
        (31.0, &results[0], &results[1])
    } else {
        (47.0, &results[1], &results[0])
    };
    let response: Value = serde_json::from_slice(&winner.stdout).unwrap();
    assert_eq!(response["revision"], 2);
    let error: Value = serde_json::from_slice(&loser.stderr).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("Revision conflict")
    );
    assert_dot(&workspace.inspect(), 2, x, 15.0, "#ff6535");
}

#[test]
fn edits_selected_path_points_in_local_coordinates() {
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.ok(&[
        "apply",
        PROJECT,
        r#"[{"op":"create","kind":"path","id":"mark","x":4,"y":6,"width":12,"height":10,"d":"M 0 0 Q 8 0 12 10 Z"},{"op":"select","id":"mark"}]"#,
    ]);
    let before = workspace.ok(&["points", PROJECT, "@selection"]);
    assert_eq!(before["revision"], 1);
    let points = before["points"].as_array().unwrap();
    assert_eq!(points.len(), 3);
    assert_eq!(points[0]["segment"], 0);
    assert_eq!(points[0]["role"], "anchor");
    assert_eq!(points[1]["segment"], 1);
    assert_eq!(points[1]["point"], 0);
    assert_eq!(points[1]["command"], "Q");
    assert_eq!(points[1]["role"], "control");
    assert_eq!(points[1]["x"].as_f64(), Some(8.0));
    assert_eq!(points[1]["y"].as_f64(), Some(0.0));
    assert_eq!(points[2]["point"], 1);
    assert_eq!(points[2]["role"], "anchor");

    assert_eq!(
        workspace.ok(&[
            "move-point",
            PROJECT,
            "@selection",
            "--segment",
            "1",
            "--point",
            "0",
            "--x",
            "5",
            "--y",
            "6",
            "--if-revision",
            "1",
        ])["revision"],
        2
    );
    let moved = workspace.ok(&["points", PROJECT, "mark"]);
    assert_eq!(moved["revision"], 2);
    assert_eq!(moved["points"][1]["x"].as_f64(), Some(5.0));
    assert_eq!(moved["points"][1]["y"].as_f64(), Some(6.0));
    assert_eq!(moved["points"][2], points[2]);
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "mark"])["d"],
        "M 0 0 Q 5 6 12 10 Z"
    );

    workspace.fails(&[
        "move-point",
        PROJECT,
        "mark",
        "--segment",
        "1",
        "--point",
        "0",
        "--x",
        "7",
        "--y",
        "7",
        "--if-revision",
        "1",
    ]);
    workspace.fails(&[
        "move-point",
        PROJECT,
        "mark",
        "--segment",
        "2",
        "--point",
        "0",
        "--x",
        "7",
        "--y",
        "7",
    ]);
    workspace.fails(&[
        "apply",
        PROJECT,
        r#"[{"op":"move_point","id":"@selection","segment":1,"point":1,"x":9,"y":9},{"op":"move_point","id":"mark","segment":1,"point":2,"x":0,"y":0}]"#,
    ]);
    assert_eq!(workspace.ok(&["points", PROJECT, "mark"]), moved);

    workspace.ok(&["undo", PROJECT]);
    assert_eq!(
        workspace.ok(&["points", PROJECT, "mark"])["points"],
        before["points"]
    );
    workspace.ok(&["redo", PROJECT]);
    assert_eq!(
        workspace.ok(&["points", PROJECT, "mark"])["points"],
        moved["points"]
    );

    workspace.ok(&["set", PROJECT, "mark", "--locked", "true"]);
    let locked = workspace.inspect();
    assert_eq!(
        workspace.ok(&["points", PROJECT, "mark"])["points"],
        moved["points"]
    );
    workspace.fails(&[
        "move-point",
        PROJECT,
        "mark",
        "--segment",
        "1",
        "--point",
        "0",
        "--x",
        "7",
        "--y",
        "7",
    ]);
    assert_eq!(workspace.inspect(), locked);
    workspace.create_dot();
    workspace.fails(&["points", PROJECT, "dot"]);
}

#[test]
fn describes_path_point_commands_and_batch_fields() {
    let workspace = Workspace::new();
    let points = workspace.ok(&["describe", "points"]);
    assert_eq!(points["arguments"][1]["name"], "id");
    assert!(points["options"].as_array().unwrap().is_empty());
    let edit = workspace.ok(&["move-point", "--help"]);
    let options = edit["options"].as_array().unwrap();
    for name in ["--segment", "--point"] {
        let option = options
            .iter()
            .find(|option| option["name"] == name)
            .unwrap();
        assert_eq!(option["type"], "nonnegative-integer");
        assert_eq!(option["required"], true);
    }
    let apply = workspace.ok(&["describe", "apply"]);
    assert!(
        apply["operations"]
            .as_array()
            .unwrap()
            .contains(&Value::from("move_point"))
    );
}

const IMPORT_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60" viewBox="0 0 80 60">
  <rect id="box" x="2" y="3" width="12" height="16" fill="#446688"/>
  <circle id="circle" cx="32" cy="24" r="6" fill="#224466"/>
  <path id="mark" d="M 0 0 L 30 0 L 30 20 L 0 20 Z M 10 5 L 20 5 L 20 15 L 10 15 Z" fill="#881144" fill-rule="evenodd"/>
</svg>"##;

#[test]
fn imports_and_round_trips_editable_svg_shapes() {
    let workspace = Workspace::new();
    fs::write(workspace.0.join("source.svg"), IMPORT_SVG).unwrap();

    let imported = workspace.ok(&["import", PROJECT, "source.svg"]);
    assert_eq!(
        imported,
        serde_json::json!({"revision": 0, "action": "import"})
    );
    let doc = workspace.inspect();
    assert_eq!(doc["width"], 80);
    assert_eq!(doc["height"], 60);
    let layers = doc["layers"].as_array().unwrap();
    assert_eq!(layers.len(), 3);
    assert_eq!(layers[0]["id"], "box");
    assert_eq!(layers[0]["kind"], "rectangle");
    assert_eq!(layers[0]["width"].as_f64(), Some(12.0));
    assert_eq!(layers[1]["id"], "circle");
    assert_eq!(layers[1]["kind"], "ellipse");
    assert_eq!(layers[1]["x"].as_f64(), Some(26.0));
    assert_eq!(layers[1]["width"].as_f64(), Some(12.0));
    assert_eq!(layers[2]["id"], "mark");
    assert_eq!(layers[2]["fill_rule"], "evenodd");

    let before = workspace.ok(&["points", PROJECT, "mark"]);
    assert_eq!(before["points"][1]["role"], "anchor");
    assert_eq!(before["points"][1]["x"].as_f64(), Some(30.0));
    let moved = workspace.ok(&[
        "move-point",
        PROJECT,
        "mark",
        "--segment",
        "1",
        "--point",
        "0",
        "--x",
        "25",
        "--y",
        "3",
        "--if-revision",
        "0",
    ]);
    assert_eq!(moved["revision"], 1);
    let after = workspace.ok(&["points", PROJECT, "mark"]);
    assert_eq!(after["points"][1]["x"].as_f64(), Some(25.0));
    assert_eq!(after["points"][1]["y"].as_f64(), Some(3.0));

    workspace.ok(&["export", PROJECT, "export.svg"]);
    let export = fs::read_to_string(workspace.0.join("export.svg")).unwrap();
    assert!(export.contains(r#"fill-rule="evenodd""#));
    workspace.ok(&["import", "round-trip.json", "export.svg"]);
    let reopened = workspace.ok(&["points", "round-trip.json", "mark"]);
    assert_eq!(reopened["revision"], 0);
    assert_eq!(reopened["points"], after["points"]);
    assert_eq!(
        workspace.ok(&["inspect", "round-trip.json"])["layers"],
        workspace.inspect()["layers"]
    );
}

#[test]
fn imports_svg_from_stdin_and_rejects_invalid_creations() {
    let workspace = Workspace::new();
    let mut child = workspace
        .command(&["import", PROJECT, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(IMPORT_SVG.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["revision"],
        0
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    fs::write(workspace.0.join("source.svg"), IMPORT_SVG).unwrap();
    workspace.fails(&["import", PROJECT, "source.svg"]);
    assert_eq!(fs::read(path).unwrap(), before);
    workspace.fails(&[
        "import",
        "rejected.json",
        "source.svg",
        "--if-revision",
        "0",
    ]);
    workspace.fails(&["import", "rejected.json", "source.svg", "extra"]);
    workspace.fails(&["import", "rejected.json", "missing.svg"]);

    for invalid in [
        b"<svg".as_slice(),
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image href="image.png"/></svg>"#,
        b"\xff",
    ] {
        fs::write(workspace.0.join("invalid.svg"), invalid).unwrap();
        workspace.fails(&["import", "rejected.json", "invalid.svg"]);
        assert!(!workspace.0.join("rejected.json").exists());
    }
    let large_svg = fs::File::create(workspace.0.join("large.svg")).unwrap();
    large_svg.set_len(32 * 1024 * 1024 + 1).unwrap();
    let output = workspace.run(&["import", "rejected.json", "large.svg"]);
    assert!(!output.status.success());
    let error = serde_json::from_slice::<Value>(&output.stderr).unwrap();
    assert_eq!(error["error"], "Input exceeds 32 MiB");
    assert!(!workspace.0.join("rejected.json").exists());
    let description = workspace.ok(&["import", "--help"]);
    assert_eq!(description["arguments"][1]["type"], "svg-file-or-stdin");
    assert!(description["options"].as_array().unwrap().is_empty());
}

#[test]
fn creates_and_updates_path_fill_rules() {
    let workspace = Workspace::new();
    workspace.create_project();

    for verb in ["create", "set"] {
        let description = workspace.ok(&["describe", verb]);
        let rule = description["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == "--fill-rule")
            .unwrap();
        assert_eq!(rule["values"], serde_json::json!(["nonzero", "evenodd"]));
    }
    workspace.ok(&[
        "create",
        PROJECT,
        "path",
        "mark",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "20",
        "--height",
        "10",
        "--d",
        "M 0 0 L 20 0 L 20 10 Z",
        "--fill-rule",
        "evenodd",
    ]);
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "mark"])["fill_rule"],
        "evenodd"
    );
    workspace.fails(&["set", PROJECT, "mark", "--fill-rule", "invalid"]);
    assert_eq!(workspace.inspect()["revision"], 1);
    workspace.ok(&["set", PROJECT, "mark", "--fill-rule", "nonzero"]);
    workspace.ok(&["export", PROJECT, "updated.svg"]);
    let svg = fs::read_to_string(workspace.0.join("updated.svg")).unwrap();
    assert!(!svg.contains(r#"fill-rule="evenodd""#));
}

#[cfg(target_os = "linux")]
#[test]
fn stdin_batch_uses_the_selection_at_commit_without_holding_a_lock() {
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.create_dot();
    workspace.ok(&["duplicate", PROJECT, "dot", "copy"]);
    workspace.ok(&["select", PROJECT, "dot"]);

    let mut child = workspace
        .command(&["apply", PROJECT, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();

    // This exceeds the capacity of a new Linux pipe, so the child must read
    // from it before the write returns, with stdin still open.
    input.write_all(&vec![b' '; 2 * 1024 * 1024]).unwrap();
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(workspace.0.join(format!("{PROJECT}.liris-lock")))
        .unwrap();
    let available = lock.try_lock().is_ok();
    drop(lock);
    if !available {
        drop(input);
        let _ = child.wait();
        panic!("apply held the project lock while reading stdin");
    }

    workspace.ok(&["select", PROJECT, "copy"]);
    input
        .write_all(
            br##"[
        {"op":"select","id":"dot"},
        {"op":"set","id":"@selection","fill":"#224466"}
    ]"##,
        )
        .unwrap();
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    assert_eq!(workspace.ok(&["selection", PROJECT])["id"], "dot");
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "dot"])["fill"],
        "#ff6535"
    );
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "copy"])["fill"],
        "#224466"
    );
}
