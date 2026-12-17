mod support;

use serde_json::{Value, json};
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
        self.workspace_command("draw", args)
    }

    fn workspace_command(&self, workspace: &str, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_liris"));
        command.current_dir(&self.0).arg(workspace).args(args);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().expect("launch liris")
    }

    fn ok(&self, args: &[&str]) -> Value {
        self.workspace_ok("draw", args)
    }

    fn workspace_ok(&self, workspace: &str, args: &[&str]) -> Value {
        let output = self
            .workspace_command(workspace, args)
            .output()
            .expect("launch liris");
        assert!(
            output.status.success(),
            "{workspace} {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
            panic!(
                "{workspace} {args:?} returned invalid JSON: {error}: {}",
                String::from_utf8_lossy(&output.stdout)
            )
        })
    }

    fn fails(&self, args: &[&str]) {
        self.workspace_fails("draw", args);
    }

    fn workspace_fails(&self, workspace: &str, args: &[&str]) {
        let output = self
            .workspace_command(workspace, args)
            .output()
            .expect("launch liris");
        assert!(
            !output.status.success(),
            "{workspace} {args:?} succeeded: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        let error: Value = serde_json::from_slice(&output.stderr).unwrap_or_else(|error| {
            panic!(
                "{workspace} {args:?} returned invalid error JSON: {error}: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        });
        assert!(error.is_object(), "{workspace} {args:?} returned {error}");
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
fn sculpt_sketch_cli_solves_a_bracket_and_keeps_undo_and_exports_revisioned() {
    let workspace = Workspace::new();
    let cad = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    let help = cad(&["describe", "add-sketch-entity"]);
    assert!(
        help["sketch"]["constraints"]
            .as_str()
            .unwrap()
            .contains("explicit dependencies")
    );
    cad(&["new-sketch", PROJECT, "--unit", "mm"]);
    cad(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"edit_sketch","edit":{"action":"add_layer","id":"holes","name":"Mounting holes"}},
        {"op":"edit_sketch","edit":{"action":"add_dimension","id":"width","value":80}},
        {"op":"edit_sketch","edit":{"action":"add_entity","id":"plate","layer":"drawing",
            "geometry":{"kind":"rectangle","origin":[0,0],"width":{"dimension":"width"},"height":45}}},
        {"op":"edit_sketch","edit":{"action":"add_entity","id":"bore","layer":"holes",
            "geometry":{"kind":"circle","center":{"entity":"plate","feature":"bottom-right","offset":[-8,8]},"radius":3}}}
    ]"#,
        "--if-revision",
        "0",
    ]);
    let before = cad(&["read-sketch", PROJECT, "--if-revision", "1"]);
    assert_eq!(
        before["resolved"][1]["geometry"]["center"],
        json!([72.0, 8.0])
    );
    let snap = cad(&[
        "snap-sketch",
        PROJECT,
        "--x",
        "80.3",
        "--y",
        "0",
        "--tolerance",
        "1",
    ]);
    assert_eq!(snap["snap"]["entity"], "plate");
    assert_eq!(snap["snap"]["feature"], "bottom-right");
    cad(&[
        "set-dimension",
        PROJECT,
        "width",
        "--value",
        "96",
        "--if-revision",
        "1",
    ]);
    let after = cad(&["read-sketch", PROJECT]);
    assert_eq!(
        after["resolved"][1]["geometry"]["center"],
        json!([88.0, 8.0])
    );
    let stored = fs::read(workspace.0.join(PROJECT)).unwrap();
    workspace.workspace_fails(
        "sculpt",
        &["set-dimension", PROJECT, "width", "--value", "0"],
    );
    workspace.workspace_fails(
        "sculpt",
        &[
            "set-dimension",
            PROJECT,
            "width",
            "--value",
            "88",
            "--if-revision",
            "1",
        ],
    );
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), stored);
    cad(&[
        "export-sketch",
        PROJECT,
        "bracket.svg",
        "--if-revision",
        "2",
    ]);
    let svg = fs::read(workspace.0.join("bracket.svg")).unwrap();
    let stdout = workspace
        .workspace_command("sculpt", &["export-sketch", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(stdout.stdout, svg);
    assert!(
        std::str::from_utf8(&svg)
            .unwrap()
            .contains("<circle id=\"entity-bore\" cx=\"88\"")
    );
    workspace.workspace_fails("sculpt", &["export-sketch", PROJECT, "bracket.svg"]);
    cad(&["undo", PROJECT, "--if-revision", "2"]);
    assert_eq!(
        cad(&["read-sketch", PROJECT])["resolved"],
        before["resolved"]
    );
    cad(&["redo", PROJECT, "--if-revision", "3"]);
    assert_eq!(
        cad(&["read-sketch", PROJECT])["resolved"],
        after["resolved"]
    );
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
fn snapshot_commands_reject_stale_revisions_before_output() {
    let w = Workspace::new();
    w.create_project();
    w.create_dot();
    let path = w.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for app in [
        "draw", "canvas", "photo", "video", "audio", "docs", "sculpt",
    ] {
        let info = w.workspace_ok(app, &["describe", "inspect"]);
        assert_eq!(
            info["options"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|opt| opt["name"] == "--if-revision")
                .count(),
            1,
            "{app}"
        );
        let report = w.workspace_ok(app, &["inspect", PROJECT, "--if-revision", "1"]);
        assert_eq!(report["revision"], 1);
        w.workspace_fails(app, &["inspect", PROJECT, "--if-revision", "0"]);
    }
    for args in [
        &["render", PROJECT, "-", "--if-revision", "0"][..],
        &["export", PROJECT, "old.svg", "--if-revision", "0"],
        &[
            "render",
            PROJECT,
            "old.png",
            "--if-revision",
            "1",
            "--if-revision",
            "1",
        ],
    ] {
        let result = w.run(args);
        assert!(!result.status.success() && result.stdout.is_empty());
        assert!(serde_json::from_slice::<Value>(&result.stderr).unwrap()["error"].is_string());
    }
    assert!(!w.0.join("old.svg").exists());
    assert!(!w.0.join("old.png").exists());
    let png = w.run(&["render", PROJECT, "-", "--if-revision", "1"]);
    assert!(png.status.success());
    assert_eq!(png.stdout, w.run(&["render", PROJECT, "-"]).stdout);
    let bounds = w.ok(&["bounds", PROJECT, "dot", "--if-revision", "1"]);
    assert_eq!(bounds, w.ok(&["bounds", PROJECT, "dot"]));
    assert_eq!(fs::read(&path).unwrap(), before);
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
fn workspace_help_advertises_command_syntax_as_strings() {
    let workspace = Workspace::new();
    for name in [
        "canvas", "draw", "photo", "video", "audio", "sculpt", "docs",
    ] {
        let help = workspace.workspace_ok(name, &["help"]);
        let commands = help["commands"].as_object().unwrap();
        assert!(!commands.is_empty());
        for (verb, syntax) in commands {
            assert!(syntax.is_string(), "{name} {verb} has no syntax in help");
        }
        if name == "sculpt" {
            assert_eq!(commands["new-sketch"], "[--unit mm|cm|in]");
            assert_eq!(
                commands["add-sketch-entity"],
                "ID --layer ID --geometry JSON [--if-revision N]"
            );
            assert_eq!(commands["read-sketch"], "[--if-revision N]");
        }
    }
}

#[test]
fn discovers_workspaces_and_rejects_unscoped_edits() {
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
        assert_eq!(entry["status"], "partial");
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
    assert_eq!(
        points["options"],
        json!([{"name":"--if-revision","required":false,"type":"nonnegative-integer"}])
    );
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

#[test]
fn discovers_grouping_commands_and_batch_operations() {
    let workspace = Workspace::new();
    let help = workspace.ok(&["--help"]);
    let apply = workspace.ok(&["describe", "apply"]);
    for verb in ["group", "ungroup", "transform", "clip", "unclip"] {
        let description = workspace.ok(&[verb, "--help"]);
        assert_eq!(help["commands"][verb], description["syntax"]);
        assert_eq!(description["batch_example"][0]["op"], verb);
        assert!(
            apply["operations"]
                .as_array()
                .unwrap()
                .contains(&Value::from(verb))
        );
        assert!(
            description["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|option| option["name"] == "--if-revision")
        );
    }
    let group = workspace.ok(&["describe", "group"]);
    assert_eq!(group["arguments"][2]["minimum"], 2);
    assert_eq!(group["arguments"][2]["variadic"], true);
    let transform = workspace.ok(&["describe", "transform"]);
    assert_eq!(
        transform["exactly_one_of"],
        serde_json::json!(["--matrix", "--translate", "--rotate", "--scale"])
    );
    assert_eq!(
        transform["origin_requires_one_of"],
        serde_json::json!(["--rotate", "--scale"])
    );
}

#[test]
fn groups_and_clips_nested_transforms_through_saved_projects() {
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.create_dot();
    workspace.ok(&["duplicate", PROJECT, "dot", "copy"]);
    workspace.ok(&["duplicate", PROJECT, "dot", "mask"]);
    workspace.ok(&["select", PROJECT, "dot"]);

    let alias = Command::new(env!("CARGO_BIN_EXE_liris"))
        .current_dir(&workspace.0)
        .args([
            "vector",
            "group",
            PROJECT,
            "inner",
            "copy",
            "@selection",
            "--if-revision",
            "4",
        ])
        .output()
        .unwrap();
    assert!(
        alias.status.success(),
        "{}",
        String::from_utf8_lossy(&alias.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&alias.stdout).unwrap()["revision"],
        5
    );
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "inner"])["members"],
        serde_json::json!(["dot", "copy"])
    );
    workspace.ok(&["group", PROJECT, "outer", "inner", "mask"]);
    assert_eq!(workspace.ok(&["selection", PROJECT])["id"], "dot");
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "@selection"])["id"],
        "dot"
    );

    workspace.ok(&["transform", PROJECT, "inner", "--translate", "10,20"]);
    workspace.ok(&["transform", PROJECT, "inner", "--matrix", "2,0,0,2,0,0"]);
    let inner = workspace.ok(&["inspect", PROJECT, "inner"]);
    assert_matrix(&inner["transform"], [2.0, 0.0, 0.0, 2.0, 20.0, 40.0]);
    workspace.ok(&[
        "transform",
        PROJECT,
        "outer",
        "--origin",
        "4,5",
        "--scale",
        "2,3",
    ]);
    let outer = workspace.ok(&["inspect", PROJECT, "outer"]);
    assert_matrix(&outer["transform"], [2.0, 0.0, 0.0, 3.0, -4.0, -10.0]);
    workspace.ok(&[
        "transform",
        PROJECT,
        "@selection",
        "--rotate",
        "90",
        "--origin",
        "1,2",
    ]);
    assert_matrix(
        &workspace.ok(&["inspect", PROJECT, "dot"])["transform"],
        [0.0, 1.0, -1.0, 0.0, 3.0, 1.0],
    );

    workspace.ok(&["select", PROJECT, "mask"]);
    let clipped = workspace.ok(&[
        "clip",
        PROJECT,
        "outer",
        "@selection",
        "--if-revision",
        "11",
    ]);
    assert_eq!(clipped["revision"], 12);
    assert_eq!(workspace.ok(&["inspect", PROJECT, "outer"])["clip"], "mask");
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "outer"])["members"],
        serde_json::json!(["mask", "inner"])
    );
    let mask = workspace.ok(&["inspect", PROJECT, "mask"]);
    assert_eq!(mask["fill"], "none");
    assert_eq!(mask["stroke"], "none");
    workspace.ok(&["export", PROJECT, "grouped.svg"]);
    let svg = fs::read_to_string(workspace.0.join("grouped.svg")).unwrap();
    let outer_svg = svg
        .find(r#"<g id="outer" transform="matrix(2 0 0 3 -4 -10)""#)
        .unwrap();
    let inner_svg = svg
        .find(r#"<g id="inner" transform="matrix(2 0 0 2 20 40)""#)
        .unwrap();
    assert!(outer_svg < inner_svg);
    assert!(svg.contains("<clipPath"));
    assert!(svg.contains(r#"clip-path="url("#));
    let leaf = svg[inner_svg..]
        .split_once(r#"<ellipse id="dot""#)
        .unwrap()
        .1;
    assert!(
        leaf.split_once("/>")
            .unwrap()
            .0
            .contains(r#"transform="matrix("#)
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for args in [
        &["select", PROJECT, "outer"][..],
        &["clip", PROJECT, "outer", "dot"][..],
        &["ungroup", PROJECT, "outer"][..],
        &["unclip", PROJECT, "outer", "--if-revision", "11"][..],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"unclip","id":"outer"},{"op":"clip","id":"outer","mask":"inner"}]"#,
        ][..],
    ] {
        workspace.fails(args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    workspace.ok(&["undo", PROJECT]);
    assert!(workspace.ok(&["inspect", PROJECT, "outer"])["clip"].is_null());
    workspace.ok(&["redo", PROJECT]);
    assert_eq!(workspace.ok(&["inspect", PROJECT, "outer"])["clip"], "mask");
    workspace.ok(&[
        "set", PROJECT, "mask", "--fill", "#aabbcc", "--stroke", "#112233",
    ]);
    workspace.ok(&["export", PROJECT, "painted-mask.svg"]);
    let svg = fs::read_to_string(workspace.0.join("painted-mask.svg")).unwrap();
    let foreground = svg.find(r#"<g id="inner""#).unwrap();
    assert!(svg.rfind(r##"fill="#aabbcc""##).unwrap() < foreground);
    assert!(svg.rfind(r##"stroke="#112233""##).unwrap() > foreground);
    workspace.ok(&["unclip", PROJECT, "outer"]);
    let released = workspace.ok(&["inspect", PROJECT, "outer"]);
    assert!(released["clip"].is_null());
    assert_eq!(released["members"], serde_json::json!(["mask", "inner"]));
    let mask = workspace.ok(&["inspect", PROJECT, "mask"]);
    assert_eq!(mask["fill"], "#aabbcc");
    assert_eq!(mask["stroke"], "#112233");
    workspace.ok(&["ungroup", PROJECT, "outer"]);
    assert_matrix(
        &workspace.ok(&["inspect", PROJECT, "inner"])["transform"],
        [4.0, 0.0, 0.0, 6.0, 36.0, 110.0],
    );
    workspace.ok(&["set", PROJECT, "dot", "--fill", "#224466"]);
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "dot"])["fill"],
        "#224466"
    );
    workspace.fails(&["inspect", PROJECT, "outer"]);
}

fn assert_matrix(actual: &Value, expected: [f64; 6]) {
    let entries = actual.as_array().expect("inspect returns matrix entries");
    assert_eq!(entries.len(), expected.len());
    for (entry, value) in entries.iter().zip(expected) {
        assert!(
            (entry.as_f64().unwrap() - value).abs() < 1e-10,
            "{actual} differs from {expected:?}"
        );
    }
}

#[test]
fn rejects_invalid_group_and_transform_edits_without_writing() {
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.create_dot();
    workspace.ok(&["duplicate", PROJECT, "dot", "copy"]);
    workspace.ok(&["set", PROJECT, "dot", "--locked", "true"]);
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();

    for args in [
        &["group", PROJECT, "team", "copy"][..],
        &["group", PROJECT, "team", "copy", "copy"][..],
        &["group", PROJECT, "team", "dot", "copy"][..],
        &["group", PROJECT, "team", "copy", "missing"][..],
        &["transform", PROJECT, "dot", "--translate", "10,20"][..],
        &["transform", PROJECT, "copy", "--matrix", "1,0,0,1,0"][..],
        &["transform", PROJECT, "copy", "--matrix", "1,0,0,1,0,0,0"][..],
        &["transform", PROJECT, "copy", "--matrix", "1,0,0,0,0,0"][..],
        &["transform", PROJECT, "copy", "--rotate", "NaN"][..],
        &["transform", PROJECT, "copy", "--translate", "0,inf"][..],
        &[
            "transform",
            PROJECT,
            "copy",
            "--scale",
            "2,3",
            "--translate",
            "1,1",
        ][..],
        &[
            "transform",
            PROJECT,
            "copy",
            "--translate",
            "1,1",
            "--origin",
            "2,2",
        ][..],
        &[
            "transform",
            PROJECT,
            "copy",
            "--rotate",
            "30",
            "--origin",
            "2,2",
            "--origin",
            "1,1",
        ][..],
        &["transform", PROJECT, "copy", "--rotate"][..],
        &["transform", PROJECT, "copy"][..],
    ] {
        workspace.fails(args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    workspace.ok(&["set", PROJECT, "dot", "--locked", "false"]);
    workspace.ok(&["group", PROJECT, "team", "dot", "copy"]);
    workspace.ok(&["set", PROJECT, "dot", "--locked", "true"]);
    let before = fs::read(&path).unwrap();
    for args in [
        &["transform", PROJECT, "team", "--translate", "10,20"][..],
        &["ungroup", PROJECT, "team"][..],
        &["clip", PROJECT, "team", "copy"][..],
    ] {
        workspace.fails(args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

fn assert_bounds(bounds: &Value, id: &str, revision: u64, expected: [f64; 4]) {
    assert_eq!(bounds["id"], id);
    assert_eq!(bounds["revision"], revision);
    for (axis, expected) in ["x", "y", "width", "height"].into_iter().zip(expected) {
        let actual = bounds[axis]
            .as_f64()
            .unwrap_or_else(|| panic!("missing numeric {axis} in {bounds}"));
        assert!(
            (actual - expected).abs() < 1e-9,
            "{axis}: {actual} != {expected}"
        );
    }
}

#[test]
fn bounds_measure_transformed_layers_groups_and_mask_geometry() {
    let workspace = Workspace::new();
    workspace.create_project();
    let changes = serde_json::json!([
        {"op":"create","kind":"rectangle","id":"rect","x":10,"y":15,"width":86,"height":48},
        {"op":"create","kind":"ellipse","id":"ellipse","x":53,"y":3,"width":48,"height":44},
        {"op":"group","id":"gridpair","members":["rect","ellipse"]},
        {"op":"transform","id":"gridpair","matrix":[0,0.75,-0.75,0,120,5]},
        {"op":"set","id":"ellipse","visible":false,"locked":true,"stroke":"#abc","stroke_width":20},
        {"op":"select","id":"ellipse"}
    ])
    .to_string();
    workspace.ok(&["apply", PROJECT, &changes]);
    let before = workspace.inspect();
    assert_bounds(
        &workspace.ok(&["bounds", PROJECT, "gridpair"]),
        "gridpair",
        1,
        [72.75, 12.5, 45.0, 68.25],
    );
    assert_bounds(
        &workspace.ok(&["bounds", PROJECT, "@selection"]),
        "ellipse",
        1,
        [84.75, 44.75, 33.0, 36.0],
    );
    assert_bounds(
        &workspace.ok(&["bounds", PROJECT, "rect"]),
        "rect",
        1,
        [72.75, 12.5, 36.0, 64.5],
    );
    assert_eq!(before, workspace.inspect());
    workspace.fails(&["bounds", PROJECT, "missing"]);
    workspace.fails(&["bounds", PROJECT, "rect", "--if-revision", "0"]);

    let changes = serde_json::json!([
        {"op":"set","id":"ellipse","locked":false},
        {"op":"create","kind":"rectangle","id":"mask","x":40,"y":20,"width":50,"height":55},
        {"op":"group","id":"parent","members":["gridpair","mask"]},
        {"op":"clip","id":"parent","mask":"mask"},
        {"op":"transform","id":"parent","matrix":[1,0,0,1,14,-6]},
        {"op":"set","id":"mask","stroke":"#abc","stroke_width":23},
        {"op":"create","kind":"rectangle","id":"other","x":60,"y":25,"width":5,"height":5},
        {"op":"group","id":"outer","members":["parent","other"]}
    ])
    .to_string();
    workspace.ok(&["apply", PROJECT, &changes]);
    for id in ["parent", "outer", "mask"] {
        assert_bounds(
            &workspace.ok(&["bounds", PROJECT, id]),
            id,
            2,
            [54.0, 14.0, 50.0, 55.0],
        );
    }
    assert_bounds(
        &workspace.ok(&["bounds", PROJECT, "rect"]),
        "rect",
        2,
        [86.75, 6.5, 36.0, 64.5],
    );
}

#[test]
fn bounds_use_curve_extrema_and_the_transformed_ellipse() {
    let workspace = Workspace::new();
    workspace.create_project();
    let changes = serde_json::json!([
        {"op":"create","kind":"path","id":"quadratic","x":10,"y":20,"width":40,"height":40,
         "d":"M0 0 Q20 40 40 0 M900 900"},
        {"op":"transform","id":"quadratic","matrix":[1,0,1,1,0,0]},
        {"op":"create","kind":"path","id":"cubic","x":0,"y":0,"width":60,"height":60,
         "d":"M0 0 C0 60 60 60 60 0 Z L-5 -2 M999 999"},
        {"op":"transform","id":"cubic","matrix":[0,1,-1,0,0,0]},
        {"op":"create","kind":"ellipse","id":"oval","x":0,"y":0,"width":12,"height":16},
        {"op":"transform","id":"oval","matrix":[1,1,1,-1,0,0]},
        {"op":"create","kind":"path","id":"line","x":0,"y":0,"width":10,"height":10,"d":"M2 6 L8 6"},
        {"op":"set","id":"line","width":20,"height":5},
        {"op":"create","kind":"path","id":"s_curve","x":0,"y":0,"width":30,"height":30,"d":"M0 0 C10 30 20 -30 30 0"}
    ])
    .to_string();
    workspace.ok(&["apply", PROJECT, &changes]);
    for (id, expected) in [
        ("quadratic", [30.0, 20.0, 45.0, 20.0]),
        ("cubic", [-45.0, -5.0, 47.0, 65.0]),
        ("oval", [4.0, -12.0, 20.0, 20.0]),
        ("line", [4.0, 3.0, 12.0, 0.0]),
        (
            "s_curve",
            [0.0, -5.0 * 3.0_f64.sqrt(), 30.0, 10.0 * 3.0_f64.sqrt()],
        ),
    ] {
        assert_bounds(&workspace.ok(&["bounds", PROJECT, id]), id, 1, expected);
    }

    let description = workspace.ok(&["describe", "bounds"]);
    assert_eq!(description["syntax"], "ID");
    assert_eq!(
        description["options"],
        json!([{"name":"--if-revision","required":false,"type":"nonnegative-integer"}])
    );
    assert_eq!(
        description["response"],
        serde_json::json!(["revision", "id", "x", "y", "width", "height"])
    );
    assert_eq!(workspace.ok(&["help"])["commands"]["bounds"], "ID");
    workspace.fails(&["bounds", PROJECT, "@selection"]);
}

#[test]
fn bounds_handle_extreme_coordinates_without_nonfinite_json() {
    let workspace = Workspace::new();
    workspace.create_project();
    let changes = serde_json::json!([
        {"op":"create","kind":"path","id":"wide_curve","x":0,"y":0,"width":10,"height":10,
         "d":"M1e308 0 Q-1e308 2 1e308 0"},
        {"op":"create","kind":"path","id":"outside_range","x":0,"y":0,"width":10,"height":10,
         "d":"M-1e308 0 L1e308 0"}
    ])
    .to_string();
    workspace.ok(&["apply", PROJECT, &changes]);
    assert_bounds(
        &workspace.ok(&["bounds", PROJECT, "wide_curve"]),
        "wide_curve",
        1,
        [0.0, 0.0, 1e308, 1.0],
    );
    workspace.fails(&["bounds", PROJECT, "outside_range"]);
    assert_eq!(workspace.inspect()["revision"], 1);
}

#[test]
fn canvas_discovers_artboard_commands_and_reuses_draw_io() {
    let workspace = Workspace::new();
    let draw = workspace.ok(&["help"]);
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let help = canvas(&["--help"]);
    assert_eq!(help["commands"], draw["canvas_commands"]);
    assert!(help["commands"].get("create").is_none());
    for verb in help["commands"].as_object().unwrap().keys() {
        let description = canvas(&["describe", verb]);
        if verb == "help" {
            assert_eq!(canvas(&[verb, "--help"]), help);
        } else {
            assert_eq!(description, canvas(&[verb, "--help"]));
        }
        assert_eq!(description["verb"], *verb);
        assert!(
            description["examples"][0]
                .as_str()
                .unwrap()
                .starts_with("liris canvas ")
        );
    }
    let apply = canvas(&["describe", "apply"]);
    for op in ["add_board", "set_board", "remove_board", "reorder_board"] {
        assert!(
            apply["operations"]
                .as_array()
                .unwrap()
                .contains(&Value::from(op))
        );
    }
    let export = canvas(&["describe", "export"]);
    assert_eq!(
        export["mutually_exclusive"],
        serde_json::json!(["--board", "--range"])
    );

    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="20"><rect width="8" height="12"/></svg>"#;
    fs::write(workspace.0.join("drawing.svg"), svg).unwrap();
    assert_eq!(canvas(&["import", PROJECT, "drawing.svg"])["revision"], 0);
    let list = canvas(&["boards", PROJECT]);
    assert_eq!(list["boards"][0]["id"], "main");
    assert_eq!(list["boards"][0]["width"], 16);
    assert_eq!(list["boards"][0]["height"], 20);
    assert_eq!(canvas(&["inspect", PROJECT]), workspace.inspect());
    assert_eq!(workspace.inspect()["layers"].as_array().unwrap().len(), 1);
    workspace.workspace_fails("canvas", &["delete", PROJECT, "rect"]);
    workspace.workspace_fails("draw", &["boards", PROJECT]);
}

#[test]
fn persists_canvas_artboard_edits_with_revisions_and_history() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let fails = |args: &[&str]| workspace.workspace_fails("canvas", args);
    assert_eq!(
        canvas(&["new", PROJECT, "--width", "64", "--height", "32"])["revision"],
        0
    );
    let implicit = canvas(&["boards", PROJECT]);
    assert_eq!(implicit["boards"][0]["id"], "main");
    assert_eq!(implicit["boards"][0]["x"].as_f64(), Some(0.0));
    assert_eq!(implicit["boards"][0]["y"].as_f64(), Some(0.0));
    assert_eq!(implicit["boards"][0]["width"], 64);
    assert_eq!(implicit["boards"][0]["height"], 32);
    assert!(workspace.inspect().get("artboards").is_none());

    assert_eq!(
        canvas(&[
            "add-board",
            PROJECT,
            "cover",
            "--name",
            "Front cover",
            "--x",
            "-12.5",
            "--y",
            "4.25",
            "--width",
            "120",
            "--height",
            "90",
            "--if-revision",
            "0",
        ])["revision"],
        1
    );
    let changed = canvas(&["boards", PROJECT]);
    let cover = &changed["boards"][1];
    assert_eq!(cover["name"], "Front cover");
    assert_eq!(cover["x"].as_f64(), Some(-12.5));
    assert_eq!(cover["y"].as_f64(), Some(4.25));
    assert_eq!(cover["width"], 120);
    assert_eq!(cover["height"], 90);
    assert_eq!(workspace.inspect()["artboards"], changed["boards"]);
    canvas(&[
        "set-board",
        PROJECT,
        "cover",
        "--name",
        "--if-revision",
        "--if-revision",
        "1",
    ]);
    assert_eq!(
        canvas(&["boards", PROJECT])["boards"][1]["name"],
        "--if-revision"
    );
    canvas(&["set-board", PROJECT, "cover", "--locked", "true"]);
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for args in [
        &["remove-board", PROJECT, "cover"][..],
        &["reorder-board", PROJECT, "cover", "--index", "0"][..],
        &["set-board", PROJECT, "cover", "--x", "3"][..],
        &[
            "set-board",
            PROJECT,
            "cover",
            "--locked",
            "false",
            "--if-revision",
            "2",
        ][..],
        &["set-board", PROJECT, "main", "--width", "0"][..],
        &["set-board", PROJECT, "main", "--width", "0.5"][..],
        &["set-board", PROJECT, "main", "--x", "NaN"][..],
        &["set-board", PROJECT, "main"][..],
    ] {
        fails(args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    canvas(&["set-board", PROJECT, "cover", "--locked", "false"]);
    canvas(&["reorder-board", PROJECT, "cover", "--index", "0"]);
    assert_eq!(canvas(&["boards", PROJECT])["boards"][0]["id"], "cover");
    canvas(&["undo", PROJECT]);
    assert_eq!(canvas(&["boards", PROJECT])["boards"][0]["id"], "main");
    canvas(&["redo", PROJECT]);
    assert_eq!(canvas(&["boards", PROJECT])["boards"][0]["id"], "cover");
    canvas(&["remove-board", PROJECT, "main"]);
    fails(&["remove-board", PROJECT, "cover"]);
    assert_eq!(
        canvas(&["boards", PROJECT])["boards"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn exports_named_artboards_and_validated_ranges_without_clobbering() {
    let workspace = Workspace::new();
    workspace.create_project();
    workspace.create_dot();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let batch = r#"[{"op":"add_board","id":"cover","name":"Front cover","x":10,"y":-4,"width":120,"height":90},{"op":"add_board","id":"last","name":"Last page","x":200,"y":0,"width":60,"height":50}]"#;
    assert_eq!(canvas(&["apply", PROJECT, batch])["revision"], 2);

    let default = workspace.ok(&["export", PROJECT, "drawing.svg"]);
    assert!(default.get("board").is_none());
    assert!(
        fs::read_to_string(workspace.0.join("drawing.svg"))
            .unwrap()
            .contains("viewBox=\"0 0 192 96\"")
    );
    let out = workspace.workspace_ok(
        "vector",
        &["export", PROJECT, "cover.svg", "--board", "cover"],
    );
    assert_eq!(out["board"], "cover");
    assert_eq!(out["revision"], 2);
    let file = workspace.0.join("cover.svg");
    let content = fs::read_to_string(&file).unwrap();
    assert!(content.contains("viewBox=\"10 -4 120 90\""));
    assert_eq!(out["bytes"], content.len());
    let stdout = workspace
        .workspace_command("canvas", &["export", PROJECT, "-", "--board", "cover"])
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(
        String::from_utf8(stdout.stdout).unwrap().trim_end(),
        content.trim_end()
    );
    workspace.fails(&["export", PROJECT, "cover.svg", "--board", "main"]);
    assert_eq!(fs::read_to_string(&file).unwrap(), content);
    workspace.fails(&["export", PROJECT, "missing.svg", "--board", "missing"]);
    assert!(!workspace.0.join("missing.svg").exists());

    let range = canvas(&["export", PROJECT, "sheets", "--range", "3,1"]);
    assert_eq!(range["revision"], 2);
    assert_eq!(range["boards"].as_array().unwrap().len(), 2);
    assert_eq!(range["boards"][0]["id"], "main");
    assert_eq!(range["boards"][1]["id"], "last");
    let sheets = workspace.0.join("sheets");
    let main = sheets.join("01-main.svg");
    let last = sheets.join("03-last.svg");
    assert!(main.is_file());
    assert!(
        fs::read_to_string(last)
            .unwrap()
            .contains("viewBox=\"200 0 60 50\"")
    );
    let main_before = fs::read(&main).unwrap();
    workspace.fails(&["export", PROJECT, "sheets", "--range", "1-3"]);
    assert_eq!(fs::read(&main).unwrap(), main_before);
    assert_eq!(fs::read_dir(sheets).unwrap().count(), 2);

    for selector in ["", "0", "4", "1,", "2-1", "1-2,2", "1,1", "+1", "1-"] {
        workspace.fails(&["export", PROJECT, "invalid", "--range", selector]);
        assert!(
            !workspace.0.join("invalid").exists(),
            "invalid selector {selector:?}"
        );
    }
    workspace.fails(&["export", PROJECT, "-", "--range", "1"]);
    workspace.fails(&[
        "export", PROJECT, "invalid", "--board", "main", "--range", "1",
    ]);
    workspace.fails(&[
        "export",
        PROJECT,
        "invalid",
        "--board",
        "main",
        "--if-revision",
        "0",
    ]);
    let id = "z".repeat(128);
    canvas(&[
        "add-board",
        PROJECT,
        &id,
        "--name",
        "Long board ID",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "12",
        "--height",
        "18",
    ]);
    let bounded = canvas(&["export", PROJECT, "long", "--range", "4"]);
    assert_eq!(bounded["boards"][0]["id"], id);
    assert!(
        workspace
            .0
            .join("long")
            .join(format!("04-{}.svg", id))
            .is_file()
    );
    assert!(!workspace.0.join("invalid").exists());
}

fn create_boolean_pair(workspace: &Workspace, front_x: &str) {
    workspace.create_project();
    workspace.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "back",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "10",
        "--height",
        "8",
        "--fill",
        "#c02010",
        "--stroke",
        "#401000",
        "--stroke-width",
        "1",
        "--opacity",
        "0.5",
    ]);
    workspace.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "front",
        "--x",
        front_x,
        "--y",
        "2",
        "--width",
        "10",
        "--height",
        "8",
        "--fill",
        "#2040c0",
        "--stroke",
        "#001040",
        "--stroke-width",
        "2",
        "--opacity",
        "0.75",
    ]);
}

#[test]
fn discovers_boolean_combining_and_batch_operation() {
    let workspace = Workspace::new();
    let description = workspace.ok(&["describe", "combine"]);
    assert_eq!(description, workspace.ok(&["combine", "--help"]));
    assert_eq!(
        workspace.ok(&["help"])["commands"]["combine"],
        description["syntax"]
    );
    assert_eq!(
        description["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|arg| arg["name"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["file", "result", "first", "second"]
    );
    assert_eq!(description["options"][0]["name"], "--mode");
    assert_eq!(description["options"][0]["required"], true);
    assert_eq!(
        description["options"][0]["values"],
        serde_json::json!([
            "union",
            "intersect",
            "exclude",
            "subtract",
            "reverse-subtract"
        ])
    );
    assert_eq!(description["options"][1]["name"], "--if-revision");
    assert_eq!(description["batch_example"][0]["op"], "boolean");
    assert!(
        workspace.ok(&["describe", "apply"])["operations"]
            .as_array()
            .unwrap()
            .contains(&Value::from("boolean"))
    );
}

#[test]
fn combines_two_shapes_in_paint_order_and_keeps_the_correct_style() {
    for (mode, expected) in [
        ("union", [0.0, 0.0, 14.0, 10.0]),
        ("intersect", [4.0, 2.0, 6.0, 6.0]),
        ("exclude", [0.0, 0.0, 14.0, 10.0]),
        ("subtract", [0.0, 0.0, 10.0, 8.0]),
        ("reverse-subtract", [4.0, 2.0, 10.0, 8.0]),
    ] {
        let workspace = Workspace::new();
        create_boolean_pair(&workspace, "4");
        let saved = workspace.ok(&[
            "combine",
            PROJECT,
            "result",
            "front",
            "back",
            "--mode",
            mode,
            "--if-revision",
            "2",
        ]);
        assert_eq!(
            saved,
            serde_json::json!({"revision": 3, "action": "combine"})
        );
        let selection = workspace.ok(&["selection", PROJECT]);
        assert_eq!(selection["id"], "result");
        assert_eq!(selection["kind"], "path");
        let (fill, stroke, stroke_width, opacity) = if mode == "subtract" {
            ("#c02010", "#401000", 1.0, 0.5)
        } else {
            ("#2040c0", "#001040", 2.0, 0.75)
        };
        assert_eq!(selection["fill"], fill);
        assert_eq!(selection["stroke"], stroke);
        assert_eq!(selection["stroke_width"].as_f64(), Some(stroke_width));
        assert_eq!(selection["opacity"].as_f64(), Some(opacity));
        assert_eq!(workspace.inspect()["layers"].as_array().unwrap().len(), 1);
        let points = workspace.ok(&["points", PROJECT, "@selection"]);
        let components = points["points"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|point| point["command"] == "M")
            .count();
        assert_eq!(components, if mode == "exclude" { 2 } else { 1 });

        let bounds = workspace.ok(&["bounds", PROJECT, "@selection"]);
        for (key, value) in ["x", "y", "width", "height"].into_iter().zip(expected) {
            assert!(
                (bounds[key].as_f64().unwrap() - value).abs() < 1e-6,
                "unexpected {mode} bounds: {bounds}"
            );
        }
    }
}

#[test]
fn combines_hollow_shapes_edits_the_selection_and_round_trips_svg() {
    let workspace = Workspace::new();
    create_boolean_pair(&workspace, "4");
    workspace.ok(&["set", PROJECT, "front", "--fill", "none"]);
    workspace.ok(&["set", PROJECT, "back", "--fill", "none"]);
    workspace.ok(&["select", PROJECT, "front"]);
    let batch =
        r#"[{"op":"boolean","id":"result","mode":"intersect","members":["@selection","back"]}]"#;
    let saved = workspace.ok(&["apply", PROJECT, batch, "--if-revision", "5"]);
    assert_eq!(saved["revision"], 6);
    assert_eq!(workspace.ok(&["selection", PROJECT])["fill"], "none");
    assert!(
        workspace.ok(&["points", PROJECT, "@selection"])["points"]
            .as_array()
            .unwrap()
            .len()
            >= 4
    );

    workspace.ok(&["undo", PROJECT]);
    assert_eq!(workspace.ok(&["selection", PROJECT])["id"], "front");
    assert_eq!(workspace.inspect()["layers"].as_array().unwrap().len(), 2);
    workspace.ok(&["redo", PROJECT]);
    assert_eq!(workspace.ok(&["selection", PROJECT])["id"], "result");

    workspace.ok(&[
        "transform",
        PROJECT,
        "@selection",
        "--translate",
        "20,10",
        "--if-revision",
        "8",
    ]);
    let before = workspace.ok(&["bounds", PROJECT, "result"]);
    for (key, value) in [("x", 24.0), ("y", 12.0)] {
        assert!((before[key].as_f64().unwrap() - value).abs() < 1e-6);
    }
    workspace.ok(&["export", PROJECT, "combined.svg"]);
    workspace.ok(&["import", "round-trip.json", "combined.svg"]);
    let svg_bounds = workspace.ok(&["bounds", "round-trip.json", "result"]);
    for key in ["x", "y", "width", "height"] {
        assert!((svg_bounds[key].as_f64().unwrap() - before[key].as_f64().unwrap()).abs() < 1e-6);
    }
    let reimported = workspace.ok(&["inspect", "round-trip.json", "result"]);
    assert_eq!(reimported["kind"], "path");
    assert_eq!(reimported["fill"], "none");
    assert_eq!(reimported["stroke"], "#001040");
}

#[test]
fn rejects_invalid_boolean_edits_and_preserves_project_bytes() {
    let workspace = Workspace::new();
    create_boolean_pair(&workspace, "20");
    let file = workspace.0.join(PROJECT);
    let unchanged = |args: &[&str]| {
        let before = fs::read(&file).unwrap();
        workspace.fails(args);
        assert_eq!(fs::read(&file).unwrap(), before);
    };
    for args in [
        &[
            "combine",
            PROJECT,
            "result",
            "back",
            "front",
            "--mode",
            "intersect",
        ][..],
        &[
            "combine", PROJECT, "result", "back", "front", "--mode", "unknown",
        ][..],
        &["combine", PROJECT, "result", "back", "front"][..],
        &[
            "combine", PROJECT, "result", "back", "back", "--mode", "union",
        ][..],
        &[
            "combine", PROJECT, "back", "back", "front", "--mode", "union",
        ][..],
        &[
            "combine", PROJECT, "result", "missing", "front", "--mode", "union",
        ][..],
        &[
            "combine",
            PROJECT,
            "result",
            "@selection",
            "front",
            "--mode",
            "union",
        ][..],
        &[
            "combine",
            PROJECT,
            "result",
            "back",
            "front",
            "--mode",
            "union",
            "--if-revision",
            "1",
        ][..],
        &[
            "apply",
            PROJECT,
            r##"[{"op":"set","id":"back","fill":"#332288"},{"op":"boolean","id":"result","mode":"intersect","members":["back","front"]}]"##,
        ][..],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"boolean","id":"result","mode":"union","members":["back","front","extra"]}]"#,
        ][..],
    ] {
        unchanged(args);
    }
    let combine = [
        "combine", PROJECT, "result", "back", "front", "--mode", "union",
    ];
    workspace.ok(&["set", PROJECT, "front", "--locked", "true"]);
    unchanged(&combine);
    workspace.ok(&["set", PROJECT, "front", "--locked", "false"]);
    workspace.ok(&["set", PROJECT, "front", "--visible", "false"]);
    unchanged(&combine);
    workspace.ok(&["set", PROJECT, "front", "--visible", "true"]);
    workspace.ok(&["transform", PROJECT, "front", "--scale", "2,1"]);
    unchanged(&combine);
    workspace.ok(&["group", PROJECT, "group", "back", "front"]);
    unchanged(&combine);
}

fn decode_rgba_png(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    pixels.truncate(info.buffer_size());
    (info.width, info.height, pixels)
}

#[test]
fn discovers_png_render_for_draw_and_canvas() {
    let workspace = Workspace::new();
    for name in ["draw", "canvas"] {
        let info = workspace.workspace_ok(name, &["describe", "render"]);
        let help = workspace.workspace_ok(name, &["help"]);
        assert_eq!(info, workspace.workspace_ok(name, &["render", "--help"]));
        assert_eq!(help["commands"]["render"], info["syntax"]);
        let output = if name == "draw" {
            "image-file-directory-or-stdout"
        } else {
            "image-file-or-stdout"
        };
        assert_eq!(info["arguments"][1]["type"], output);
        assert_eq!(info["options"][0]["name"], "--board");
        assert_eq!(info["options"][1]["minimum"], 1);
        assert_eq!(info["options"][1]["maximum"], 8);
        assert_eq!(info["options"][1]["default"], 1);
        assert_eq!(info["options"][2]["type"], "hex-rgb");
        assert_eq!(info["limits"]["maximum_pixels"], 9_000_000);
        assert_eq!(
            info["limits"]["maximum_raster_surface_bytes"],
            128 * 1024 * 1024
        );
    }
}

#[test]
fn renders_scaled_rgba_png_from_a_clipped_transformed_offset_board() {
    let workspace = Workspace::new();
    workspace.ok(&["new", PROJECT, "--width", "16", "--height", "12"]);
    let edits = r##"[
        {"op":"create","kind":"rectangle","id":"art","x":2,"y":2,"width":8,"height":8,"fill":"#ff0000","opacity":0.5},
        {"op":"create","kind":"rectangle","id":"mask","x":4,"y":4,"width":6,"height":4},
        {"op":"group","id":"group","members":["art","mask"]},
        {"op":"clip","id":"group","mask":"mask"},
        {"op":"transform","id":"group","matrix":[1,0,0,1,3,2]},
        {"op":"add_board","id":"detail","name":"Detail","x":6,"y":5,"width":10,"height":8}
    ]"##;
    workspace.ok(&["apply", PROJECT, edits]);
    let project_before = fs::read(workspace.0.join(PROJECT)).unwrap();

    let output = workspace.ok(&["render", PROJECT, "drawing.png"]);
    let data = fs::read(workspace.0.join("drawing.png")).unwrap();
    let (width, height, _) = decode_rgba_png(&data);
    assert_eq!((width, height), (16, 12));
    assert_eq!(
        output,
        serde_json::json!({
            "revision":1, "output":"drawing.png", "bytes":data.len(), "scale":1,
        })
    );

    let output = workspace
        .workspace_command(
            "canvas",
            &["render", PROJECT, "-", "--board", "detail", "--scale", "2"],
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (width, height, rgba) = decode_rgba_png(&output.stdout);
    assert_eq!((width, height), (20, 16));
    let pixel = |x, y| {
        let index = ((y * width + x) * 4) as usize;
        &rgba[index..index + 4]
    };
    assert_eq!(pixel(0, 4), [0, 0, 0, 0]);
    assert_eq!(pixel(5, 5), [255, 0, 0, 128]);
    assert_eq!(pixel(15, 5), [0, 0, 0, 0]);
    assert_eq!(pixel(5, 12), [0, 0, 0, 0]);

    let output = workspace.workspace_ok(
        "canvas",
        &[
            "render",
            PROJECT,
            "solid.png",
            "--board",
            "detail",
            "--background",
            "#204060",
        ],
    );
    let data = fs::read(workspace.0.join("solid.png")).unwrap();
    let (width, height, rgba) = decode_rgba_png(&data);
    assert_eq!((width, height), (10, 8));
    assert_eq!(&rgba[..4], [32, 64, 96, 255]);
    let composite = &rgba[(2 * 10 + 3) * 4..][..4];
    for (measured, expected) in composite.iter().zip([144, 32, 48, 255]) {
        assert!(measured.abs_diff(expected) <= 1, "pixel was {composite:?}");
    }
    assert_eq!(output["board"], "detail");
    assert_eq!(output["bytes"], data.len());
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), project_before);
}

#[test]
fn png_render_refuses_invalid_options_overlarge_artboards_and_existing_outputs() {
    let workspace = Workspace::new();
    workspace.create_project();
    let existing = workspace.0.join("existing.png");
    fs::write(&existing, "keep this file").unwrap();
    workspace.fails(&["render", PROJECT, "existing.png"]);
    assert_eq!(fs::read_to_string(&existing).unwrap(), "keep this file");

    for flags in [
        &["--board", "missing"][..],
        &["--scale", "0"][..],
        &["--scale", "9"][..],
        &["--scale", "1.5"][..],
        &["--scale", "2", "--scale", "3"][..],
        &["--board", "main", "--board", "main"][..],
        &["--background", "#f00"][..],
        &["--background", "#+00001"][..],
        &["--background", "#00000000"][..],
        &["--background", "none"][..],
        &["--background", "#010203", "--background", "#050607"][..],
        &["--background"][..],
        &["--if-revision", "1"][..],
    ] {
        let mut args = vec!["render", PROJECT, "invalid.png"];
        args.extend_from_slice(flags);
        workspace.fails(&args);
        assert!(
            !workspace.0.join("invalid.png").exists(),
            "invalid flags {flags:?}"
        );
    }

    workspace.ok(&["new", "wide.json", "--width", "4096", "--height", "1"]);
    workspace.fails(&["render", "wide.json", "invalid.png", "--scale", "8"]);
    workspace.ok(&["new", "large.json", "--width", "4000", "--height", "4000"]);
    workspace.fails(&["render", "large.json", "invalid.png"]);
    assert!(!workspace.0.join("invalid.png").exists());
}

fn photo_stdin(workspace: &Workspace, args: &[&str], data: &[u8]) -> Value {
    let mut child = workspace
        .workspace_command("photo", args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(data).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn photo_discovers_its_workspace_and_round_trips_embedded_png() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let help = photo(&["help"]);
    assert_eq!(help["commands"], workspace.ok(&["help"])["photo_commands"]);
    for verb in [
        "new",
        "import",
        "place",
        "inspect",
        "bounds",
        "select",
        "selection",
        "move",
        "set",
        "transform",
        "duplicate",
        "delete",
        "reorder",
        "apply",
        "undo",
        "redo",
        "render",
        "export",
    ] {
        let info = photo(&["describe", verb]);
        assert_eq!(info["syntax"], help["commands"][verb]);
    }
    assert_eq!(
        photo(&["describe", "import"])["options"][0]["default"],
        "image-1"
    );
    let place = photo(&["place", "--help"]);
    assert_eq!(place["arguments"][2]["type"], "png-or-jpeg-file-or-stdin");
    assert_eq!(place["options"][2]["values"], json!(["png", "jpeg", "jpg"]));
    assert_eq!(place["options"][3]["name"], "--if-revision");

    let color = [0x24, 0x68, 0x9c, 255];
    let original = workspace.0.join("scan.png");
    fs::write(&original, support::photo_png(color)).unwrap();
    assert_eq!(
        photo(&["import", PROJECT, "scan.png", "--id", "scan"])["revision"],
        0
    );
    fs::remove_file(original).unwrap();

    let doc = workspace.inspect();
    assert_eq!(
        (doc["width"].as_u64(), doc["height"].as_u64()),
        (Some(2), Some(2))
    );
    assert_eq!(doc["selection"], "scan");
    assert_eq!(doc["layers"][0]["kind"], "raster");
    assert!(
        doc["layers"][0]["raster"]["asset"]
            .as_str()
            .is_some_and(|id| id.len() == 64)
    );
    assert_eq!(photo(&["inspect", PROJECT]), doc);
    assert_eq!(
        photo(&["bounds", PROJECT, "@selection"])["width"].as_f64(),
        Some(2.0)
    );

    photo(&["export", PROJECT, "embedded.svg"]);
    assert!(
        fs::read_to_string(workspace.0.join("embedded.svg"))
            .unwrap()
            .contains("data:image/png;base64,")
    );
    photo(&["render", PROJECT, "rendered.png"]);
    let rendered = fs::read(workspace.0.join("rendered.png")).unwrap();
    assert_eq!(decode_rgba_png(&rendered), (2, 2, color.repeat(4)));
    photo_stdin(&workspace, &["import", "reopened.json", "-"], &rendered);
    assert_eq!(photo(&["selection", "reopened.json"])["id"], "image-1");
    photo(&["render", "reopened.json", "again.png"]);
    assert_eq!(
        decode_rgba_png(&fs::read(workspace.0.join("again.png")).unwrap()),
        (2, 2, color.repeat(4))
    );
}

#[test]
fn photo_placement_from_stdin_is_one_undoable_revision() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    photo(&["new", PROJECT, "--width", "24", "--height", "20"]);
    let body = support::photo_png([32, 90, 190, 255]);
    let result = photo_stdin(
        &workspace,
        &[
            "place",
            PROJECT,
            "sticker",
            "-",
            "--y",
            "3",
            "--x",
            "4.5",
            "--if-revision",
            "0",
        ],
        &body,
    );
    assert_eq!(result, serde_json::json!({"revision":1,"action":"place"}));

    let image = photo(&["selection", PROJECT]);
    assert_eq!(image["id"], "sticker");
    assert_eq!(image["x"].as_f64(), Some(4.5));
    assert_eq!(image["y"].as_f64(), Some(3.0));
    assert_eq!(image["width"].as_f64(), Some(2.0));
    photo(&["undo", PROJECT, "--if-revision", "1"]);
    assert!(workspace.inspect()["layers"].as_array().unwrap().is_empty());
    photo(&["redo", PROJECT, "--if-revision", "2"]);
    assert_eq!(photo(&["selection", PROJECT]), image);
    workspace.ok(&["move", PROJECT, "sticker", "--x", "6", "--y", "4"]);
    assert_eq!(
        photo(&["bounds", PROJECT, "sticker"])["x"].as_f64(),
        Some(6.0)
    );
}

#[test]
fn rejects_invalid_photo_edits_and_preserves_existing_projects() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let fails = |args: &[&str]| workspace.workspace_fails("photo", args);
    fs::write(
        workspace.0.join("image.png"),
        support::photo_png([32, 90, 190, 255]),
    )
    .unwrap();
    fs::write(workspace.0.join("invalid.png"), b"broken png").unwrap();
    let oversized = fs::File::create(workspace.0.join("large.png")).unwrap();
    oversized.set_len(16 * 1024 * 1024 + 1).unwrap();
    for source in ["invalid.png", "large.png", "missing.png"] {
        fails(&["import", "invalid.json", source]);
        assert!(!workspace.0.join("invalid.json").exists());
    }
    fails(&["import", "invalid.json", "image.png", "--id", "../escape"]);
    assert!(!workspace.0.join("invalid.json").exists());

    photo(&["import", PROJECT, "image.png"]);
    photo(&[
        "place",
        PROJECT,
        "fresh",
        "image.png",
        "--x",
        "1",
        "--y",
        "2",
        "--if-revision",
        "0",
    ]);
    let file = workspace.0.join(PROJECT);
    let before = fs::read(&file).unwrap();
    for args in [
        &["import", PROJECT, "image.png"][..],
        &[
            "place",
            PROJECT,
            "image-1",
            "image.png",
            "--x",
            "1",
            "--y",
            "2",
        ][..],
        &[
            "place",
            PROJECT,
            "stale",
            "image.png",
            "--x",
            "1",
            "--y",
            "2",
            "--if-revision",
            "0",
        ][..],
        &[
            "place",
            PROJECT,
            "corrupt",
            "invalid.png",
            "--x",
            "1",
            "--y",
            "2",
        ][..],
        &[
            "place",
            PROJECT,
            "oversized",
            "large.png",
            "--x",
            "1",
            "--y",
            "2",
        ][..],
        &[
            "place",
            PROJECT,
            "invalid",
            "image.png",
            "--x",
            "NaN",
            "--y",
            "2",
        ][..],
        &["place", PROJECT, "invalid", "image.png", "--x", "1"][..],
    ] {
        fails(args);
        assert_eq!(fs::read(&file).unwrap(), before);
    }
}

#[test]
fn photo_discovers_each_adjustment_and_its_batch_form() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let description = photo(&["describe", "adjust"]);
    assert_eq!(description, photo(&["adjust", "--help"]));
    assert_eq!(
        photo(&["help"])["commands"]["adjust"],
        description["syntax"]
    );
    assert_eq!(
        description["exactly_one_of"],
        serde_json::json!([
            "--exposure",
            "--posterize",
            "--threshold",
            "--desaturate",
            "--invert",
            "--reset"
        ])
    );
    assert_eq!(description["options"][0]["minimum"].as_f64(), Some(-20.0));
    assert_eq!(description["options"][0]["maximum"].as_f64(), Some(20.0));
    assert_eq!(description["options"][1]["minimum"], 2);
    assert_eq!(description["options"][1]["maximum"], 255);
    assert_eq!(description["options"][2]["minimum"], 1);
    assert_eq!(description["options"][2]["maximum"], 255);
    assert_eq!(description["options"][6]["name"], "--if-revision");
    assert_eq!(description["batch_example"][0]["op"], "adjust");
    assert_eq!(
        description["batch_example"][0]["adjustment"]["kind"],
        "exposure"
    );
    assert_eq!(
        description["adjustment_examples"][1],
        serde_json::json!({"kind":"posterize","levels":8})
    );
    assert_eq!(
        description["adjustment_examples"][2],
        serde_json::json!({"kind":"threshold","level":128})
    );
    assert!(
        photo(&["describe", "apply"])["operations"]
            .as_array()
            .unwrap()
            .contains(&Value::from("adjust"))
    );
}

#[test]
fn photo_adjusts_raster_pixels_and_restores_the_original_with_history() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let original = [64, 128, 224, 128];
    fs::write(workspace.0.join("source.png"), support::photo_png(original)).unwrap();
    photo(&["import", PROJECT, "source.png"]);

    let read = || {
        let saved = liris::ProjectFile::new(workspace.0.join(PROJECT))
            .read()
            .unwrap();
        let layer = saved.document.inspect()["layers"][0].clone();
        let bytes = saved
            .document
            .asset_png(layer["raster"]["asset"].as_str().unwrap())
            .unwrap();
        let (width, height, pixels) = decode_rgba_png(bytes);
        assert_eq!((width, height), (2, 2));
        (layer, pixels)
    };
    let (initial, pixels) = read();
    assert_eq!(pixels, original.repeat(4));
    let original_id = initial["raster"]["asset"].as_str().unwrap();
    let mut revision = 0;

    for (flags, expected) in [
        (&["--exposure", "1"][..], [88, 175, 255, 128]),
        (&["--exposure", "-20"][..], [0, 0, 0, 128]),
        (&["--exposure", "20"][..], [255, 255, 255, 128]),
        (&["--posterize", "2"][..], [0, 255, 255, 128]),
        (&["--posterize", "4"][..], [85, 170, 255, 128]),
        (&["--posterize", "255"][..], [63, 127, 223, 128]),
        (&["--threshold", "1"][..], [255, 255, 255, 128]),
        (&["--threshold", "120"][..], [0, 0, 0, 128]),
        (&["--threshold", "255"][..], [0, 0, 0, 128]),
        (&["--desaturate"][..], [144, 144, 144, 128]),
        (&["--invert"][..], [191, 127, 31, 128]),
    ] {
        let expected_revision = revision.to_string();
        let mut args = vec!["adjust", PROJECT, "@selection"];
        args.extend_from_slice(flags);
        args.extend_from_slice(&["--if-revision", &expected_revision]);
        revision += 1;
        assert_eq!(
            photo(&args),
            serde_json::json!({"revision":revision,"action":"adjust"})
        );
        let (adjusted, pixels) = read();
        assert_eq!(pixels, expected.repeat(4), "{flags:?}");
        assert_eq!(adjusted["raster"]["original"], original_id);
        assert_ne!(adjusted["raster"]["asset"], original_id);

        revision += 1;
        assert_eq!(
            photo(&["adjust", PROJECT, "@selection", "--reset"])["revision"],
            revision
        );
        assert_eq!(read(), (initial.clone(), original.repeat(4)));
    }

    photo(&["undo", PROJECT]);
    let (layer, pixels) = read();
    assert_eq!(layer["raster"]["original"], original_id);
    assert_eq!(pixels, [191, 127, 31, 128].repeat(4));
    photo(&["redo", PROJECT]);
    assert_eq!(read(), (initial, original.repeat(4)));
}

#[test]
fn rejects_invalid_photo_adjustments_without_writing() {
    let workspace = Workspace::new();
    fs::write(
        workspace.0.join("source.png"),
        support::photo_png([64, 128, 224, 255]),
    )
    .unwrap();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    photo(&["import", PROJECT, "source.png"]);
    workspace.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "vector",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "1",
        "--height",
        "1",
    ]);
    let file = workspace.0.join(PROJECT);
    let unchanged = |args: &[&str]| {
        let before = fs::read(&file).unwrap();
        workspace.workspace_fails("photo", args);
        assert_eq!(fs::read(&file).unwrap(), before);
    };
    for flags in [
        &[][..],
        &["--invert", "--desaturate"][..],
        &["--reset", "true"][..],
        &["--exposure", "NaN"][..],
        &["--exposure", "-21"][..],
        &["--exposure", "20.5"][..],
        &["--posterize", "1"][..],
        &["--posterize", "256"][..],
        &["--posterize", "3.5"][..],
        &["--threshold", "0"][..],
        &["--threshold", "256"][..],
        &["--invert", "--if-revision", "0"][..],
    ] {
        let mut args = vec!["adjust", PROJECT, "image-1"];
        args.extend_from_slice(flags);
        unchanged(&args);
    }
    unchanged(&["adjust", PROJECT, "vector", "--invert"]);
    unchanged(&[
        "apply",
        PROJECT,
        r#"[{"op":"adjust","id":"image-1","adjustment":{"kind":"invert"}},{"op":"adjust","id":"vector","adjustment":{"kind":"invert"}}]"#,
    ]);
    photo(&["set", PROJECT, "image-1", "--locked", "true"]);
    unchanged(&["adjust", PROJECT, "image-1", "--invert"]);
}

#[test]
fn fits_canvas_to_overlapping_painted_artwork_without_moving_layers() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    canvas(&["new", PROJECT, "--width", "40", "--height", "30"]);
    let edits = r##"[
        {"op":"create","kind":"rectangle","id":"inside","x":6.25,"y":7.5,"width":8.1,"height":4.2,"stroke":"#660022","stroke_width":2,"locked":true},
        {"op":"create","kind":"rectangle","id":"edge","x":38,"y":11,"width":7.5,"height":3.25},
        {"op":"create","kind":"rectangle","id":"touching","x":40,"y":18,"width":4,"height":5},
        {"op":"create","kind":"rectangle","id":"outside","x":60,"y":40,"width":10,"height":10},
        {"op":"create","kind":"rectangle","id":"hidden","x":1,"y":1,"width":30,"height":28,"visible":false},
        {"op":"add_board","id":"second","name":"Second board","x":50,"y":40,"width":20,"height":20}
    ]"##;
    canvas(&["apply", PROJECT, edits]);
    let before = workspace.inspect();

    let info = canvas(&["describe", "fit-board"]);
    assert_eq!(info, canvas(&["fit-board", "--help"]));
    assert_eq!(canvas(&["help"])["commands"]["fit-board"], info["syntax"]);
    assert_eq!(info["options"][0]["name"], "--target");
    assert_eq!(info["options"][1]["name"], "--if-revision");
    assert_eq!(
        info["batch_example"][0],
        serde_json::json!({"op":"fit_board","id":"main"})
    );
    assert!(
        canvas(&["describe", "apply"])["operations"]
            .as_array()
            .unwrap()
            .contains(&Value::from("fit_board"))
    );

    assert_eq!(
        canvas(&["fit-board", PROJECT, "main", "--if-revision", "1"]),
        serde_json::json!({"revision":2,"action":"fit-board"})
    );
    let boards = canvas(&["boards", PROJECT]);
    assert_board_frame(&boards["boards"][0], [5.25, 6.5, 40.25, 7.75]);
    assert_eq!(boards["boards"][1], before["artboards"][1]);
    assert_eq!(workspace.inspect()["layers"], before["layers"]);

    canvas(&["export", PROJECT, "fitted.svg", "--board", "main"]);
    let svg = fs::read_to_string(workspace.0.join("fitted.svg")).unwrap();
    assert!(svg.contains(r#"viewBox="5.25 6.5 40.25 7.75""#));
    canvas(&["render", PROJECT, "fitted.png", "--board", "main"]);
    let (width, height, _) = decode_rgba_png(&fs::read(workspace.0.join("fitted.png")).unwrap());
    assert_eq!((width, height), (40, 8));

    canvas(&["undo", PROJECT, "--if-revision", "2"]);
    let restored = workspace.inspect();
    assert_eq!(restored["artboards"], before["artboards"]);
    assert_eq!(restored["layers"], before["layers"]);
}

fn assert_board_frame(board: &Value, expected: [f64; 4]) {
    for (key, value) in ["x", "y", "width", "height"].into_iter().zip(expected) {
        assert!(
            (board[key].as_f64().expect("numeric board frame") - value).abs() < 1e-8,
            "unexpected board frame: {board}"
        );
    }
}

#[test]
fn fits_canvas_to_explicit_groups_and_selection_outside_the_board() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    canvas(&["new", PROJECT, "--width", "40", "--height", "30"]);
    let edits = r#"[
        {"op":"create","kind":"rectangle","id":"art","x":0,"y":0,"width":20,"height":20},
        {"op":"create","kind":"rectangle","id":"mask","x":3.25,"y":4.5,"width":8.25,"height":5.75},
        {"op":"group","id":"clipped","members":["art","mask"]},
        {"op":"clip","id":"clipped","mask":"mask"},
        {"op":"transform","id":"clipped","matrix":[1,0,0,1,70.5,80.75]},
        {"op":"create","kind":"rectangle","id":"marker","x":-16.25,"y":-8.5,"width":3.5,"height":4.25}
    ]"#;
    canvas(&["apply", PROJECT, edits]);

    let file = workspace.0.join(PROJECT);
    let unchanged = |args: &[&str]| {
        let before = fs::read(&file).unwrap();
        workspace.workspace_fails("canvas", args);
        assert_eq!(fs::read(&file).unwrap(), before);
    };
    for args in [
        &["fit-board", PROJECT, "main"][..],
        &["fit-board", PROJECT, "main", "--target", "@selection"][..],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"select","id":"marker"},{"op":"fit_board","id":"main","target":"@selection"}]"#,
        ][..],
        &["fit-board", PROJECT, "main", "--target", "missing"][..],
        &["fit-board", PROJECT, "missing", "--target", "clipped"][..],
        &[
            "fit-board",
            PROJECT,
            "main",
            "--target",
            "clipped",
            "--if-revision",
            "0",
        ][..],
        &["fit-board", PROJECT, "main", "--target"][..],
        &[
            "fit-board",
            PROJECT,
            "main",
            "--target",
            "marker",
            "--target",
            "clipped",
        ][..],
    ] {
        unchanged(args);
    }
    canvas(&["set-board", PROJECT, "main", "--locked", "true"]);
    unchanged(&["fit-board", PROJECT, "main", "--target", "clipped"]);
    canvas(&["set-board", PROJECT, "main", "--locked", "false"]);

    let before = workspace.inspect();
    canvas(&[
        "fit-board",
        PROJECT,
        "main",
        "--target",
        "clipped",
        "--if-revision",
        "3",
    ]);
    assert_board_frame(
        &canvas(&["boards", PROJECT])["boards"][0],
        [73.75, 85.25, 8.25, 5.75],
    );
    workspace.ok(&["select", PROJECT, "marker"]);
    canvas(&["fit-board", PROJECT, "main", "--target", "@selection"]);
    assert_board_frame(
        &canvas(&["boards", PROJECT])["boards"][0],
        [-16.25, -8.5, 3.5, 4.25],
    );
    let fitted = workspace.inspect();
    assert_eq!(fitted["layers"], before["layers"]);
    assert_eq!(fitted["groups"], before["groups"]);
    assert_eq!(fitted["selection"], "marker");
    canvas(&["undo", PROJECT]);
    assert_board_frame(
        &canvas(&["boards", PROJECT])["boards"][0],
        [73.75, 85.25, 8.25, 5.75],
    );
}

#[test]
fn discovers_timeline_verbs_in_video_and_draw() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    for verb in [
        "new",
        "create",
        "inspect",
        "selection",
        "set-timeline",
        "set-key",
        "remove-key",
        "sample",
        "render",
    ] {
        let description = video(&["describe", verb]);
        assert_eq!(description, video(&[verb, "--help"]));
        assert_eq!(description["syntax"], video(&["help"])["commands"][verb]);
    }
    for verb in ["set-timeline", "set-key", "remove-key", "sample"] {
        assert_eq!(
            workspace.ok(&["help"])["commands"][verb],
            video(&["help"])["commands"][verb]
        );
    }
    let timeline = video(&["describe", "set-timeline"]);
    assert_eq!(timeline["options"][0]["type"], "number");
    assert_eq!(timeline["options"][0]["maximum"], 240);
    assert_eq!(timeline["options"][1]["maximum"], 1_000_000);
    assert_eq!(timeline["options"][2]["name"], "--if-revision");
    let sample = video(&["describe", "sample"]);
    assert_eq!(sample["options"].as_array().unwrap().len(), 2);
    assert_eq!(sample["options"][1]["name"], "--if-revision");
    assert_eq!(
        video(&["describe", "render"])["options"][3]["name"],
        "--frame"
    );
    assert_eq!(
        workspace.ok(&["describe", "render"])["options"][3]["name"],
        "--frame"
    );
    for op in ["set_timeline", "set_key", "remove_key"] {
        assert!(
            video(&["describe", "apply"])["operations"]
                .as_array()
                .unwrap()
                .contains(&Value::from(op))
        );
    }
}

#[test]
fn samples_and_renders_the_layer_animation_baseline_without_changing_the_project() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "144", "--height", "96"]);
    video(&[
        "create",
        PROJECT,
        "rectangle",
        "badge",
        "--x",
        "2",
        "--y",
        "1",
        "--width",
        "16",
        "--height",
        "12",
        "--fill",
        "#ff6535",
    ]);
    video(&["select", PROJECT, "badge"]);
    video(&[
        "set-timeline",
        PROJECT,
        "--fps",
        "12",
        "--frames",
        "24",
        "--if-revision",
        "2",
    ]);
    workspace.ok(&[
        "set-key",
        PROJECT,
        "@selection",
        "--frame",
        "3",
        "--x",
        "8",
        "--y",
        "12",
        "--opacity",
        "1",
        "--if-revision",
        "3",
    ]);
    let keyed = video(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "15",
        "--x",
        "104",
        "--y",
        "60",
        "--opacity",
        "0.25",
        "--if-revision",
        "4",
    ]);
    assert_eq!(keyed, serde_json::json!({"revision":5,"action":"set-key"}));

    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    let base = workspace.inspect();
    assert_eq!(base["layers"][0]["x"].as_f64(), Some(2.0));
    assert_eq!(base["layers"][0]["y"].as_f64(), Some(1.0));
    assert_eq!(base["timeline"]["fps"].as_f64(), Some(12.0));
    assert_eq!(base["timeline"]["frames"], 24);
    let keys = &base["layers"][0]["keyframes"];
    assert_eq!(keys[0]["frame"], 3);
    assert_eq!(keys[1]["frame"], 15);

    for (frame, x, y, opacity) in [
        (0, 8, 12, 1.0),
        (3, 8, 12, 1.0),
        (6, 32, 24, 0.8125),
        (9, 56, 36, 0.625),
        (12, 80, 48, 0.4375),
        (15, 104, 60, 0.25),
        (18, 104, 60, 0.25),
        (23, 104, 60, 0.25),
    ] {
        let index = frame.to_string();
        let sample = video(&["sample", PROJECT, "--frame", &index]);
        assert_eq!(sample["frame"], frame);
        assert_eq!(sample["revision"], 5);
        assert_eq!(sample["timeline"], base["timeline"]);
        assert_eq!(sample["layers"][0]["keyframes"], *keys);
        assert_eq!(sample["layers"][0]["x"].as_f64(), Some(f64::from(x)));
        assert_eq!(sample["layers"][0]["y"].as_f64(), Some(f64::from(y)));
        assert_eq!(sample["layers"][0]["opacity"].as_f64(), Some(opacity));

        let output = workspace
            .workspace_command("video", &["render", PROJECT, "-", "--frame", &index])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_badge_frame(&output.stdout, x, y, (opacity * 255.0).round() as u8);
    }

    let frame = workspace.ok(&["render", PROJECT, "frame.png", "--frame", "9"]);
    assert_eq!(frame["frame"], 9);
    assert_eq!(frame["revision"], 5);
    assert_badge_frame(
        &fs::read(workspace.0.join("frame.png")).unwrap(),
        56,
        36,
        159,
    );
    video(&["render", PROJECT, "base.png"]);
    assert_badge_frame(&fs::read(workspace.0.join("base.png")).unwrap(), 2, 1, 255);
    video(&["export", PROJECT, "base.svg"]);
    assert!(
        fs::read_to_string(workspace.0.join("base.svg"))
            .unwrap()
            .contains(r#"<rect id="badge" x="2" y="1""#)
    );
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
}

fn assert_badge_frame(png: &[u8], x: u32, y: u32, alpha: u8) {
    let (width, height, rgba) = decode_rgba_png(png);
    assert_eq!((width, height), (144, 96));
    for (index, pixel) in rgba.chunks_exact(4).enumerate() {
        let col = index as u32 % width;
        let row = index as u32 / width;
        if (x..x + 16).contains(&col) && (y..y + 12).contains(&row) {
            assert!(
                pixel[3].abs_diff(alpha) <= 1,
                "{col},{row} has {pixel:?}, expected alpha {alpha}"
            );
            for (actual, source) in pixel[..3].iter().zip([255u32, 101, 53]) {
                let premultiplied = u32::from(*actual) * u32::from(pixel[3]) / 255;
                let expected = source * u32::from(alpha) / 255;
                assert!(
                    premultiplied.abs_diff(expected) <= 1,
                    "{col},{row} has {pixel:?}"
                );
            }
        } else {
            assert_eq!(pixel[3], 0, "unexpected alpha at {col},{row}");
        }
    }
}

#[test]
fn merges_and_removes_sparse_timeline_keys_and_rejects_invalid_edits() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    workspace.create_project();
    workspace.create_dot();
    let file = workspace.0.join(PROJECT);
    let unchanged = |args: &[&str]| {
        let before = fs::read(&file).unwrap();
        workspace.workspace_fails("video", args);
        assert_eq!(fs::read(&file).unwrap(), before);
    };
    unchanged(&["sample", PROJECT, "--frame", "0"]);
    unchanged(&["render", PROJECT, "invalid.png", "--frame", "0"]);
    for (fps, frames) in [
        ("0", "24"),
        ("241", "24"),
        ("NaN", "24"),
        ("12", "0"),
        ("12", "1000001"),
        ("12", "24.5"),
    ] {
        unchanged(&["set-timeline", PROJECT, "--fps", fps, "--frames", frames]);
    }
    video(&["set-timeline", PROJECT, "--fps", "29.97", "--frames", "24"]);
    assert_eq!(workspace.inspect()["timeline"]["fps"].as_f64(), Some(29.97));
    unchanged(&["set-key", PROJECT, "@selection", "--frame", "3", "--x", "8"]);
    for frame in ["-1", "+1", "1.5", "4294967296", "24"] {
        unchanged(&["sample", PROJECT, "--frame", frame]);
        unchanged(&["render", PROJECT, "invalid.png", "--frame", frame]);
    }
    assert!(!workspace.0.join("invalid.png").exists());
    unchanged(&["sample", PROJECT, "--frame", "0", "--if-revision", "0"]);

    video(&["set-key", PROJECT, "dot", "--frame", "15", "--x", "30"]);
    video(&[
        "set-key",
        PROJECT,
        "dot",
        "--frame",
        "3",
        "--opacity",
        "0.25",
    ]);
    video(&[
        "set-key",
        PROJECT,
        "dot",
        "--frame",
        "15",
        "--opacity",
        "0.75",
    ]);
    let sampled = || video(&["sample", PROJECT, "--frame", "9"])["layers"][0].clone();
    let mid = sampled();
    assert_eq!(mid["x"].as_f64(), Some(30.0));
    assert_eq!(mid["y"].as_f64(), Some(28.0));
    assert_eq!(mid["opacity"].as_f64(), Some(0.5));
    assert_eq!(mid["keyframes"][1]["x"].as_f64(), Some(30.0));
    assert_eq!(mid["keyframes"][1]["opacity"].as_f64(), Some(0.75));
    assert_eq!(mid["keyframes"][0]["frame"], 3);
    assert_eq!(mid["keyframes"][1]["frame"], 15);

    for args in [
        &["set-key", PROJECT, "dot", "--frame", "15"][..],
        &["set-key", PROJECT, "dot", "--frame", "24", "--x", "4"][..],
        &[
            "set-key",
            PROJECT,
            "dot",
            "--frame",
            "15",
            "--opacity",
            "1.1",
        ][..],
        &[
            "set-key",
            PROJECT,
            "dot",
            "--frame",
            "15",
            "--x",
            "22",
            "--if-revision",
            "4",
        ][..],
        &[
            "remove-key",
            PROJECT,
            "dot",
            "--frame",
            "15",
            "--property",
            "fill",
        ][..],
        &["set-timeline", PROJECT, "--fps", "12", "--frames", "15"][..],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"set_key","id":"dot","frame":2,"y":12},{"op":"set_key","id":"dot","frame":24,"x":1}]"#,
        ][..],
    ] {
        unchanged(args);
    }
    video(&["set", PROJECT, "dot", "--locked", "true"]);
    unchanged(&["set-key", PROJECT, "dot", "--frame", "15", "--x", "22"]);
    unchanged(&["remove-key", PROJECT, "dot", "--frame", "15"]);
    video(&["undo", PROJECT]);

    video(&[
        "remove-key",
        PROJECT,
        "dot",
        "--frame",
        "15",
        "--property",
        "opacity",
    ]);
    let sparse = sampled();
    assert_eq!(sparse["opacity"].as_f64(), Some(0.25));
    assert_eq!(sparse["x"].as_f64(), Some(30.0));
    assert!(sparse["keyframes"][1].get("opacity").is_none());
    video(&["undo", PROJECT]);
    assert_eq!(sampled(), mid);
    video(&["redo", PROJECT]);
    assert_eq!(sampled(), sparse);
    video(&["remove-key", PROJECT, "dot", "--frame", "15"]);
    assert_eq!(sampled()["x"].as_f64(), Some(20.0));
}

#[test]
fn renders_an_animated_range_and_one_based_png_sequence_from_the_same_snapshot() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "144", "--height", "96"]);
    video(&["apply", PROJECT, support::ANIMATED_BADGE]);
    let project = workspace.0.join(PROJECT);
    let before = fs::read(&project).unwrap();

    let help = video(&["describe", "render"]);
    assert_eq!(
        help["options"][4]["values"],
        serde_json::json!([
            "apng",
            "gif",
            "webp",
            "sequence",
            "sprite-sheet",
            "lottie",
            "jpeg",
            "jpg",
            "png",
            "mov",
            "mp4",
            "prores"
        ])
    );
    assert_eq!(help["animation_limits"]["maximum_frames"], 600);
    assert_eq!(
        help["animation_limits"]["maximum_total_pixels"],
        240_000_000
    );
    assert_eq!(
        help["animation_limits"]["maximum_apng_bytes"],
        32 * 1024 * 1024
    );
    assert_eq!(
        workspace.ok(&["describe", "render"])["animation_limits"],
        help["animation_limits"]
    );

    let animated = video(&[
        "render",
        PROJECT,
        "animated.png",
        "--format",
        "apng",
        "--from",
        "6",
        "--to",
        "9",
        "--loop",
        "3",
        "--scale",
        "2",
        "--board",
        "main",
        "--background",
        "#ffffff",
    ]);
    let data = fs::read(workspace.0.join("animated.png")).unwrap();
    assert_eq!(
        animated,
        serde_json::json!({
            "revision":1, "output":"animated.png", "format":"apng", "from":6, "to":9,
            "frames":4,"loop":3,"board":"main","scale":2,"fps":12.0,"width":288,"height":192,"bytes":data.len()
        })
    );

    let sequence = workspace.ok(&[
        "render",
        PROJECT,
        "frames",
        "--format",
        "sequence",
        "--from",
        "6",
        "--to",
        "9",
        "--scale",
        "2",
        "--board",
        "main",
        "--background",
        "#ffffff",
    ]);
    assert_eq!(sequence["format"], "sequence");
    assert_eq!(sequence["revision"], 1);
    assert_eq!(sequence["frames"], 4);
    assert!(sequence.get("loop").is_none());
    let directory = workspace.0.join("frames");
    let names = fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        names,
        [
            "frame_00007.png",
            "frame_00008.png",
            "frame_00009.png",
            "frame_00010.png"
        ]
        .into_iter()
        .map(std::ffi::OsString::from)
        .collect()
    );

    let (plays, frames) = support::read_apng(&data);
    assert_eq!(plays, 3);
    assert_eq!(frames.len(), 4);
    let mut bytes = 0;
    for (index, animated) in frames.iter().enumerate() {
        let file = fs::read(directory.join(format!("frame_{:05}.png", index + 7))).unwrap();
        bytes += file.len();
        let (width, height, pixels) = decode_rgba_png(&file);
        assert_eq!((width, height), (288, 192));
        assert_eq!(animated.size, (width, height));
        assert_eq!(animated.delay, (1, 12));
        assert_eq!(&animated.pixels[..4], &[255; 4]);
        assert_eq!(animated.pixels, pixels);
        let frame_index = (index + 6).to_string();
        let still = workspace.run(&[
            "render",
            PROJECT,
            "-",
            "--frame",
            &frame_index,
            "--scale",
            "2",
            "--board",
            "main",
            "--background",
            "#ffffff",
        ]);
        assert!(still.status.success());
        assert_eq!(decode_rgba_png(&still.stdout).2, pixels);
    }
    assert_eq!(sequence["bytes"], bytes);
    assert_eq!(fs::read(project).unwrap(), before);

    workspace.fails(&["render", PROJECT, "animated.png", "--format", "apng"]);
    assert_eq!(fs::read(workspace.0.join("animated.png")).unwrap(), data);
    workspace.fails(&["render", PROJECT, "frames", "--format", "sequence"]);
    assert_eq!(fs::read_dir(directory).unwrap().count(), 4);
}

#[test]
fn animated_filename_selects_the_encoder_before_any_output_is_written() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "144", "--height", "96"]);
    video(&["apply", PROJECT, support::ANIMATED_BADGE]);
    let original = fs::read(workspace.0.join(PROJECT)).unwrap();

    for (mode, file, format, other) in [
        ("video", "sky.GiF", "gif", "apng"),
        ("draw", "test.APNG", "apng", "gif"),
    ] {
        for wrong in [other, "png", "jpeg", "lottie"] {
            workspace.workspace_fails(mode, &["render", PROJECT, file, "--format", wrong]);
            assert!(!workspace.0.join(file).exists());
        }
        let report = workspace.workspace_ok(
            mode,
            &[
                "render", PROJECT, file, "--loop", "2", "--from", "6", "--to", "8",
            ],
        );
        assert_eq!(report["format"], format);
        let bytes = fs::read(workspace.0.join(file)).unwrap();
        if format == "gif" {
            assert_eq!(support::read_gif(&bytes).1.len(), 3);
        } else {
            assert_eq!(support::read_apng(&bytes).1.len(), 3);
        }
        workspace.workspace_fails(mode, &["render", PROJECT, file]);
        assert_eq!(fs::read(workspace.0.join(file)).unwrap(), bytes);
    }
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), original);
}

#[test]
fn animated_render_defaults_to_full_range_and_supports_single_fractional_rate_frame() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "144", "--height", "96"]);
    video(&["apply", PROJECT, support::ANIMATED_BADGE]);

    let full = video(&["render", PROJECT, "full.png", "--format", "apng"]);
    assert_eq!(
        (full["from"].as_u64(), full["to"].as_u64()),
        (Some(0), Some(23))
    );
    let data = fs::read(workspace.0.join("full.png")).unwrap();
    let (plays, frames) = support::read_apng(&data);
    assert_eq!(plays, 0);
    let total_delay: f64 = frames
        .iter()
        .map(|frame| f64::from(frame.delay.0) / f64::from(frame.delay.1))
        .sum();
    assert!((total_delay - 2.0).abs() < 1e-10);
    assert_eq!(frames[0].size, (144, 96));
    assert_eq!(&frames[0].pixels[..4], &[0; 4]);

    video(&["set-timeline", PROJECT, "--fps", "29.97", "--frames", "24"]);
    let output = workspace.run(&[
        "render", PROJECT, "-", "--format", "apng", "--from", "9", "--to", "9",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (plays, one) = support::read_apng(&output.stdout);
    assert_eq!(plays, 0);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].delay, (100, 2997));
}

#[test]
fn rejects_invalid_animation_options_and_limits_before_publishing_output() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let fails = |args: &[&str]| workspace.workspace_fails("video", args);
    video(&["new", PROJECT, "--width", "1000", "--height", "1000"]);
    fails(&["render", PROJECT, "invalid", "--format", "apng"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "601"]);
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    for flags in [
        &["--format", "gif"][..],
        &["--format", "apng", "--format", "apng"][..],
        &["--format", "apng", "--frame", "1"][..],
        &["--format", "sequence", "--frame", "1"][..],
        &["--format", "sequence", "--loop", "0"][..],
        &["--format", "apng", "--loop", "-1"][..],
        &["--format", "apng", "--loop", "4294967296"][..],
        &["--format", "apng", "--from", "4", "--to", "3"][..],
        &["--format", "apng", "--to", "601"][..],
        &["--format", "apng"][..],
        &["--format", "sequence"][..],
        &["--format", "sequence", "--to", "240"][..],
        &["--format", "apng", "--to", "240"][..],
        &["--from", "0"][..],
        &["--loop", "0"][..],
    ] {
        let mut args = vec!["render", PROJECT, "invalid"];
        args.extend_from_slice(flags);
        fails(&args);
        assert!(!workspace.0.join("invalid").exists(), "options {flags:?}");
    }
    fails(&[
        "render", PROJECT, "-", "--format", "sequence", "--from", "0", "--to", "0",
    ]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
}

fn audio_stdin(workspace: &Workspace, args: &[&str], wav: &[u8]) -> Value {
    let mut child = workspace
        .workspace_command("audio", args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(wav).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn audio_import_gain_move_trim_and_bounce_match_pcm16_samples() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let wave = support::pulse_wav(2, 48_000);
    let (_, _, original) = support::decode_pcm16(&wave);
    let path = workspace.0.join("stereo.wav");
    fs::write(&path, wave).unwrap();

    let help = audio(&["help"]);
    assert_eq!(help["commands"], workspace.ok(&["help"])["audio_commands"]);
    let gain = audio(&["describe", "set-clip"]);
    assert_eq!(gain["options"][0]["minimum"].as_f64(), Some(-144.0));
    assert_eq!(gain["options"][0]["maximum"].as_f64(), Some(36.0));
    assert_eq!(
        audio(&["describe", "place"])["options"][0]["required"],
        true
    );
    assert_eq!(
        audio(&["describe", "bounce"])["limits"]["maximum_endpoint"],
        8_388_597
    );

    audio(&["import", PROJECT, "stereo.wav", "--id", "left"]);
    fs::remove_file(&path).unwrap();
    let inspect = audio(&["inspect", PROJECT]);
    assert_eq!(inspect["revision"], 0);
    assert_eq!(inspect["width"], 1920);
    assert_eq!(inspect["height"], 1080);
    assert!(inspect["layers"].as_array().unwrap().is_empty());
    assert!(inspect.get("audio_assets").is_none());
    assert_eq!(inspect["audio"]["sample_rate"], 48_000);
    let clip = audio(&["inspect", PROJECT, "left"]);
    assert_eq!(clip["asset"].as_str().unwrap().len(), 64);
    assert_eq!(clip["source_frames"], support::PULSE_FRAMES);
    assert_eq!(clip["start"], 0);
    assert_eq!(clip["offset"], 0);

    let bounce = |range: &[&str]| {
        let mut args = vec!["bounce", PROJECT, "-"];
        args.extend_from_slice(range);
        let output = workspace
            .workspace_command("audio", &args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let (channels, rate, samples) = support::decode_pcm16(&output.stdout);
        assert_eq!((channels, rate), (2, 48_000));
        samples
    };

    audio(&[
        "move-clip",
        PROJECT,
        "left",
        "--start",
        "2400",
        "--if-revision",
        "0",
    ]);
    let mixed = bounce(&[]);
    assert_eq!(mixed.len(), 14_400 * 2);
    assert!(mixed[..4800].iter().all(|sample| *sample == 0));
    assert_eq!(&mixed[4800..], original.as_slice());

    audio(&[
        "set-clip",
        PROJECT,
        "left",
        "--gain-db",
        "-6",
        "--muted",
        "false",
    ]);
    let gained = bounce(&["--start", "2400", "--end", "14400"]);
    let multiplier = 10_f64.powf(-6.0 / 20.0);
    let expected: Vec<i16> = original
        .iter()
        .map(|&sample| (f64::from(sample) * multiplier).round() as i16)
        .collect();
    assert_eq!(&gained[..2], &[4106, -2053]);
    assert_eq!(gained, expected);
    audio(&["undo", PROJECT]);

    audio(&["move-clip", PROJECT, "left", "--start", "4800"]);
    let moved = bounce(&[]);
    assert_eq!(moved.len(), 16_800 * 2);
    assert!(moved[..9600].iter().all(|sample| *sample == 0));
    assert_eq!(&moved[9600..], original.as_slice());
    audio(&["undo", PROJECT]);

    audio(&[
        "trim-clip",
        PROJECT,
        "left",
        "--start",
        "3600",
        "--end",
        "12000",
    ]);
    let trimmed = audio(&["inspect", PROJECT, "left"]);
    assert_eq!(trimmed["offset"], 1200);
    assert_eq!(trimmed["length"], 8400);
    audio(&["move-clip", PROJECT, "left", "--start", "7200"]);
    assert_eq!(audio(&["inspect", PROJECT, "left"])["offset"], 1200);
    assert_eq!(
        bounce(&["--start", "7200", "--end", "10000"]),
        &original[2400..8000]
    );

    let saved = audio(&[
        "bounce", PROJECT, "tail.wav", "--start", "15598", "--end", "15602",
    ]);
    let output = fs::read(workspace.0.join("tail.wav")).unwrap();
    assert_eq!(saved["bytes"], output.len());
    let tail = support::decode_pcm16(&output).2;
    assert_eq!(&tail[..4], &original[19196..19200]);
    assert_eq!(&tail[4..], &[0; 4]);
    workspace.workspace_fails("audio", &["bounce", PROJECT, "tail.wav"]);
    assert_eq!(fs::read(workspace.0.join("tail.wav")).unwrap(), output);
}

#[test]
fn mixes_stdin_mono_placement_and_preserves_artwork_and_video_keys() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    workspace.create_project();
    workspace.ok(&["apply", PROJECT, support::ANIMATED_BADGE]);
    let before = workspace.inspect();

    let stereo = support::pulse_wav(2, 48_000);
    fs::write(workspace.0.join("stereo.wav"), &stereo).unwrap();
    audio(&[
        "place",
        PROJECT,
        "badge",
        "stereo.wav",
        "--start",
        "2400",
        "--if-revision",
        "1",
    ]);
    let mono = support::pulse_wav(1, 48_000);
    assert_eq!(
        audio_stdin(
            &workspace,
            &[
                "place",
                PROJECT,
                "voice",
                "-",
                "--start",
                "4800",
                "--if-revision",
                "2",
            ],
            &mono
        ),
        serde_json::json!({"revision":3,"action":"place"})
    );
    assert_eq!(audio(&["inspect", PROJECT, "badge"])["channels"], 2);
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "badge"])["kind"],
        "rectangle"
    );

    let inspect = workspace.inspect();
    assert_eq!(inspect["layers"], before["layers"]);
    assert_eq!(inspect["timeline"], before["timeline"]);
    let mixed = workspace
        .workspace_command("audio", &["bounce", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(mixed.status.success());
    let (channels, sample_rate, pcm) = support::decode_pcm16(&mixed.stdout);
    assert_eq!((channels, sample_rate, pcm.len()), (2, 48_000, 16_800 * 2));
    assert_eq!(&pcm[4800 * 2..4800 * 2 + 2], &[13991, 1703]);
    assert_eq!(&pcm[14400 * 2..14400 * 2 + 2], &[5799, 5799]);

    let (_, _, original_stereo) = support::decode_pcm16(&stereo);
    let (_, _, original_mono) = support::decode_pcm16(&mono);
    let mono_pan = 10_f64.powf(-3.0 / 20.0);
    for (frame, output) in pcm.chunks_exact(2).enumerate() {
        let from_stereo = frame
            .checked_sub(2400)
            .and_then(|offset| original_stereo.get(2 * offset..2 * offset + 2))
            .unwrap_or(&[0, 0]);
        let from_mono = frame
            .checked_sub(4800)
            .and_then(|offset| original_mono.get(offset))
            .copied()
            .unwrap_or(0);
        let expected = [
            (f64::from(from_stereo[0]) + f64::from(from_mono) * mono_pan).round() as i16,
            (f64::from(from_stereo[1]) + f64::from(from_mono) * mono_pan).round() as i16,
        ];
        assert_eq!(output, expected, "frame {frame}");
    }

    audio(&["set-clip", PROJECT, "voice", "--muted", "true"]);
    let muted = workspace
        .workspace_command("audio", &["bounce", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(muted.status.success());
    let muted = support::decode_pcm16(&muted.stdout).2;
    assert_eq!(muted.len(), pcm.len());
    assert!(muted[14400 * 2..].iter().all(|sample| *sample == 0));
    audio(&["remove-clip", PROJECT, "voice"]);
    assert_eq!(
        audio(&["inspect", PROJECT])["audio"]["clips"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    audio(&["undo", PROJECT]);
    assert_eq!(audio(&["inspect", PROJECT, "voice"])["muted"], true);
    audio(&["redo", PROJECT]);
    assert_eq!(workspace.inspect()["layers"], before["layers"]);
}

#[test]
fn invalid_audio_edits_reject_limits_conflicts_and_locked_clips_atomically() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let fails = |args: &[&str]| workspace.workspace_fails("audio", args);
    fs::write(
        workspace.0.join("source.wav"),
        support::pulse_wav(1, 48_000),
    )
    .unwrap();
    fs::write(
        workspace.0.join("different.wav"),
        support::pulse_wav(1, 44_100),
    )
    .unwrap();
    fs::write(workspace.0.join("bad.wav"), b"not a WAV").unwrap();
    let large = fs::File::create(workspace.0.join("large.wav")).unwrap();
    large.set_len(16 * 1024 * 1024 + 1).unwrap();
    for input in ["bad.wav", "large.wav"] {
        fails(&["import", "invalid.json", input]);
        assert!(!workspace.0.join("invalid.json").exists());
    }
    audio_stdin(
        &workspace,
        &["import", "other.json", "-"],
        &support::pulse_wav(1, 44_100),
    );
    assert_eq!(
        audio(&["inspect", "other.json"])["audio"]["sample_rate"],
        44_100
    );
    audio(&["import", PROJECT, "source.wav"]);
    let project = workspace.0.join(PROJECT);
    let unchanged = |args: &[&str]| {
        let before = fs::read(&project).unwrap();
        fails(args);
        assert_eq!(fs::read(&project).unwrap(), before);
    };
    for args in [
        &["import", PROJECT, "source.wav"][..],
        &["place", PROJECT, "clip-1", "source.wav", "--start", "2400"][..],
        &["place", PROJECT, "new", "source.wav"][..],
        &["place", PROJECT, "new", "different.wav", "--start", "2400"][..],
        &["place", PROJECT, "new", "source.wav", "--start", "8388597"][..],
        &["move-clip", PROJECT, "clip-1", "--start", "1.5"][..],
        &[
            "move-clip",
            PROJECT,
            "clip-1",
            "--start",
            "2400",
            "--if-revision",
            "1",
        ][..],
        &["trim-clip", PROJECT, "clip-1", "--start", "20"][..],
        &[
            "trim-clip",
            PROJECT,
            "clip-1",
            "--start",
            "20",
            "--end",
            "10",
        ][..],
        &["set-clip", PROJECT, "clip-1", "--gain-db", "-145"][..],
        &["set-clip", PROJECT, "clip-1", "--gain-db", "37"][..],
        &["set-clip", PROJECT, "clip-1", "--gain-db", "NaN"][..],
        &["bounce", PROJECT, "invalid.wav", "--end", "8388598"][..],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"move_clip","id":"clip-1","start":2400},{"op":"trim_clip","id":"clip-1","start":2399,"end":12000}]"#,
        ][..],
    ] {
        unchanged(args);
    }
    assert!(!workspace.0.join("invalid.wav").exists());
    audio(&["set-clip", PROJECT, "clip-1", "--gain-db", "-144"]);
    audio(&["set-clip", PROJECT, "clip-1", "--gain-db", "36"]);
    audio(&["set-clip", PROJECT, "clip-1", "--locked", "true"]);
    unchanged(&["move-clip", PROJECT, "clip-1", "--start", "2400"]);
    unchanged(&[
        "trim-clip",
        PROJECT,
        "clip-1",
        "--start",
        "20",
        "--end",
        "25",
    ]);
    unchanged(&["remove-clip", PROJECT, "clip-1"]);
    unchanged(&[
        "set-clip",
        PROJECT,
        "clip-1",
        "--locked",
        "false",
        "--gain-db",
        "0",
    ]);
    audio(&["set-clip", PROJECT, "clip-1", "--locked", "false"]);
    audio(&["remove-clip", PROJECT, "clip-1"]);
    audio(&["bounce", PROJECT, "silence.wav", "--end", "2"]);
    assert_eq!(
        support::decode_pcm16(&fs::read(workspace.0.join("silence.wav")).unwrap()).2,
        [0; 4]
    );
}

fn fade_fixture() -> Workspace {
    let workspace = Workspace::new();
    fs::write(
        workspace.0.join("constant.wav"),
        support::constant_stereo_wav(),
    )
    .unwrap();
    workspace.workspace_ok("audio", &["import", PROJECT, "constant.wav"]);
    workspace.workspace_ok(
        "audio",
        &["move-clip", PROJECT, "clip-1", "--start", "2400"],
    );
    workspace
}

fn bounce_fade(workspace: &Workspace, flags: &[&str]) -> Vec<u8> {
    let mut args = vec!["bounce", PROJECT, "-"];
    args.extend_from_slice(flags);
    let output = workspace
        .workspace_command("audio", &args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn expected_fade_gain(
    frame: u32,
    bounce: std::ops::Range<u32>,
    clip: std::ops::Range<u32>,
    fades: [u32; 2],
    shape: &str,
) -> f64 {
    if !clip.contains(&frame) {
        return 0.0;
    }
    let curve = |ratio: f64| match shape {
        "linear" => ratio,
        "exponential" => ratio.powi(3),
        "logarithmic" => 1.0 - (1.0 - ratio).powi(3),
        "equal-power" => (ratio * std::f64::consts::FRAC_PI_2).sin(),
        "s-curve" => (1.0 - (ratio * std::f64::consts::PI).cos()) / 2.0,
        _ => panic!("unknown curve: {shape}"),
    };
    let at = |position: u32| {
        let in_ratio = f64::from(position - clip.start) / f64::from(fades[0]);
        let out_ratio = f64::from(clip.end - position) / f64::from(fades[1]);
        curve(in_ratio.min(1.0)) * curve(out_ratio.min(1.0))
    };
    let block = bounce.start + (frame - bounce.start) / 32 * 32;
    let first = block.max(clip.start);
    let last = (block + 32).min(bounce.end).min(clip.end) - 1;
    if first == last {
        return at(first);
    }
    let time = f64::from(frame - first) / f64::from(last - first);
    at(first) * (1.0 - time) + at(last) * time
}

#[test]
fn audio_fades_follow_measured_pcm_curves_in_full_and_off_grid_bounces() {
    let shapes = [
        "linear",
        "equal-power",
        "s-curve",
        "exponential",
        "logarithmic",
    ];
    for shape in shapes {
        let workspace = fade_fixture();
        let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
        let description = audio(&["describe", "fade-clip"]);
        assert_eq!(description, audio(&["fade-clip", "--help"]));
        assert_eq!(
            description["options"][2]["values"],
            serde_json::json!(shapes)
        );
        assert_eq!(description["options"][2]["default"], "linear");
        assert_eq!(description["options"][3]["name"], "--if-revision");
        assert_eq!(description["batch_example"][0]["op"], "fade_clip");

        audio(&[
            "fade-clip",
            PROJECT,
            "clip-1",
            "--side",
            "in",
            "--length",
            "2400",
            "--shape",
            shape,
        ]);
        audio(&[
            "fade-clip",
            PROJECT,
            "clip-1",
            "--side",
            "out",
            "--length",
            "4800",
            "--shape",
            shape,
        ]);
        for (range, flags) in [
            (0..14_400, &[][..]),
            (2_773..13_483, &["--start", "2773", "--end", "13483"][..]),
        ] {
            let (channels, rate, samples) = support::decode_pcm16(&bounce_fade(&workspace, flags));
            assert_eq!((channels, rate), (2, 48_000));
            assert_eq!(samples.len(), range.len() * 2);
            for (frame, pair) in range.clone().zip(samples.chunks_exact(2)) {
                let gain =
                    expected_fade_gain(frame, range.clone(), 2_400..14_400, [2_400, 4_800], shape);
                for (actual, source) in pair.iter().zip(support::FADE_SAMPLE) {
                    let expected = (f64::from(source) * gain).round() as i16;
                    assert!(
                        actual.abs_diff(expected) <= 1,
                        "{shape}, frame {frame}, source {source}: {actual} vs {expected}"
                    );
                }
            }
        }
    }
}

#[test]
fn audio_split_preserves_fades_gain_source_alignment_and_history() {
    let workspace = fade_fixture();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let split = audio(&["describe", "split-clip"]);
    assert_eq!(split["options"][0]["name"], "--at");
    assert_eq!(split["options"][0]["required"], true);
    assert_eq!(split["batch_example"][0]["op"], "split_clip");
    let operations = audio(&["describe", "apply"])["operations"].clone();
    for op in ["split_clip", "fade_clip"] {
        assert!(operations.as_array().unwrap().contains(&Value::from(op)));
    }
    audio(&[
        "fade-clip",
        PROJECT,
        "clip-1",
        "--side",
        "in",
        "--length",
        "2400",
    ]);
    audio(&[
        "fade-clip",
        PROJECT,
        "clip-1",
        "--side",
        "out",
        "--length",
        "4800",
    ]);
    audio(&["set-clip", PROJECT, "clip-1", "--gain-db", "-6"]);
    let unsplit = audio(&["inspect", PROJECT, "clip-1"]);
    assert_eq!(
        unsplit["fade_in"],
        serde_json::json!({"length":2400,"shape":"linear"})
    );
    assert_eq!(
        unsplit["fade_out"],
        serde_json::json!({"length":4800,"shape":"linear"})
    );
    let full = bounce_fade(&workspace, &[]);

    assert_eq!(
        audio(&[
            "split-clip",
            PROJECT,
            "clip-1",
            "tail",
            "--at",
            "8200",
            "--if-revision",
            "4"
        ]),
        serde_json::json!({"revision":5,"action":"split-clip"})
    );
    let left = audio(&["inspect", PROJECT, "clip-1"]);
    let right = audio(&["inspect", PROJECT, "tail"]);
    assert_eq!(left["start"], 2400);
    assert_eq!(left["length"], 5800);
    assert_eq!(left["offset"], 0);
    assert_eq!(left["fade_in"], unsplit["fade_in"]);
    assert!(left.get("fade_out").is_none());
    assert_eq!(right["start"], 8200);
    assert_eq!(right["length"], 6200);
    assert_eq!(right["offset"], 5800);
    assert_eq!(right["fade_out"], unsplit["fade_out"]);
    assert!(right.get("fade_in").is_none());
    for half in [left.clone(), right.clone()] {
        assert_eq!(half["asset"], unsplit["asset"]);
        assert_eq!(half["gain_db"].as_f64(), Some(-6.0));
        assert_eq!(half["source_frames"], 12_000);
    }
    assert_eq!(bounce_fade(&workspace, &[]), full);
    audio(&["undo", PROJECT, "--if-revision", "5"]);
    assert_eq!(audio(&["inspect", PROJECT, "clip-1"]), unsplit);
    audio(&["redo", PROJECT, "--if-revision", "6"]);
    assert_eq!(audio(&["inspect", PROJECT, "tail"]), right);
    assert_eq!(bounce_fade(&workspace, &[]), full);

    audio(&["undo", PROJECT]);
    audio(&[
        "split-clip",
        PROJECT,
        "clip-1",
        "short-tail",
        "--at",
        "3600",
    ]);
    assert_eq!(
        audio(&["inspect", PROJECT, "clip-1"])["fade_in"]["length"],
        1200
    );
    assert_eq!(audio(&["inspect", PROJECT, "short-tail"])["offset"], 1200);
    audio(&["undo", PROJECT]);

    audio(&[
        "trim-clip",
        PROJECT,
        "clip-1",
        "--start",
        "5600",
        "--end",
        "6600",
    ]);
    let trimmed = audio(&["inspect", PROJECT, "clip-1"]);
    assert_eq!(trimmed["offset"], 3200);
    assert_eq!(trimmed["fade_in"]["length"], 1000);
    assert_eq!(trimmed["fade_out"]["length"], 1000);
    audio(&[
        "fade-clip",
        PROJECT,
        "clip-1",
        "--side",
        "in",
        "--length",
        "99999",
    ]);
    assert_eq!(
        audio(&["inspect", PROJECT, "clip-1"])["fade_in"]["length"],
        1000
    );
    let mixed = support::decode_pcm16(&bounce_fade(
        &workspace,
        &["--start", "5600", "--end", "6600"],
    ))
    .2;
    for (frame, pair) in (5600..6600).zip(mixed.chunks_exact(2)) {
        let gain = expected_fade_gain(frame, 5600..6600, 5600..6600, [1000, 1000], "linear")
            * 10_f64.powf(-6.0 / 20.0);
        for (actual, source) in pair.iter().zip(support::FADE_SAMPLE) {
            assert!(actual.abs_diff((f64::from(source) * gain).round() as i16) <= 1);
        }
    }
    audio(&[
        "fade-clip",
        PROJECT,
        "clip-1",
        "--side",
        "in",
        "--length",
        "0",
    ]);
    let cleared = audio(&["inspect", PROJECT, "clip-1"]);
    assert!(cleared.get("fade_in").is_none());
    assert_eq!(cleared["fade_out"]["length"], 1000);
}

#[test]
fn rejects_invalid_or_locked_audio_split_and_fade_edits_atomically() {
    let workspace = fade_fixture();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let file = workspace.0.join(PROJECT);
    let unchanged = |args: &[&str]| {
        let before = fs::read(&file).unwrap();
        workspace.workspace_fails("audio", args);
        assert_eq!(fs::read(&file).unwrap(), before);
    };
    for args in [
        &["split-clip", PROJECT, "clip-1", "tail", "--at", "2400"][..],
        &["split-clip", PROJECT, "clip-1", "tail", "--at", "14400"][..],
        &["split-clip", PROJECT, "clip-1", "clip-1", "--at", "8200"][..],
        &["split-clip", PROJECT, "clip-1", "tail", "--at", "8200.5"][..],
        &[
            "split-clip",
            PROJECT,
            "clip-1",
            "tail",
            "--at",
            "8200",
            "--if-revision",
            "0",
        ][..],
        &["fade-clip", PROJECT, "clip-1", "--side", "in"][..],
        &[
            "fade-clip",
            PROJECT,
            "clip-1",
            "--side",
            "both",
            "--length",
            "1",
        ][..],
        &[
            "fade-clip",
            PROJECT,
            "clip-1",
            "--side",
            "out",
            "--length",
            "-1",
        ][..],
        &[
            "fade-clip",
            PROJECT,
            "clip-1",
            "--side",
            "out",
            "--length",
            "1",
            "--shape",
            "cubic",
        ][..],
        &[
            "fade-clip",
            PROJECT,
            "clip-1",
            "--side",
            "in",
            "--length",
            "100",
            "--length",
            "101",
        ][..],
        &[
            "fade-clip",
            PROJECT,
            "clip-1",
            "--side",
            "in",
            "--length",
            "100",
            "--if-revision",
            "0",
        ][..],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"fade_clip","id":"clip-1","side":"in","length":48,"shape":"linear"},{"op":"split_clip","id":"clip-1","new_id":"tail","at":14400}]"#,
        ][..],
    ] {
        unchanged(args);
    }
    audio(&["set-clip", PROJECT, "clip-1", "--locked", "true"]);
    unchanged(&["split-clip", PROJECT, "clip-1", "tail", "--at", "8200"]);
    unchanged(&[
        "fade-clip",
        PROJECT,
        "clip-1",
        "--side",
        "in",
        "--length",
        "2400",
    ]);
}

fn video_sound_wave(sample_rate: u32) -> Vec<u8> {
    // Reuse the fixture's conventional PCM16 header and replace the data with
    // the two-second, per-frame sequence used in the video acceptance probe.
    let mut wav = support::pulse_wav(2, sample_rate);
    wav.truncate(44);
    let frames = 2 * sample_rate;
    let data_bytes = frames * 4;
    wav[4..8].copy_from_slice(&(data_bytes + 36).to_le_bytes());
    wav[40..44].copy_from_slice(&data_bytes.to_le_bytes());
    for n in 0..frames {
        let left = (n % 30_001) as i16 - 15_000;
        wav.extend_from_slice(&left.to_le_bytes());
        wav.extend_from_slice(&(-left).to_le_bytes());
    }
    wav
}

#[test]
fn video_bounce_matches_reference_frame_ranges_at_both_sample_rates() {
    let mut decoded_samples = 0;
    for sample_rate in [44_100, 48_000] {
        let workspace = Workspace::new();
        let video = |args: &[&str]| workspace.workspace_ok("video", args);
        let source = video_sound_wave(sample_rate);
        let (_, _, original) = support::decode_pcm16(&source);
        fs::write(workspace.0.join("sound.wav"), source).unwrap();
        workspace.workspace_ok("audio", &["import", PROJECT, "sound.wav"]);

        for (fps_text, fps) in [
            ("12", 12.0),
            ("23.976", 23.976),
            ("29.97", 29.97),
            ("30", 30.0),
        ] {
            video(&["set-timeline", PROJECT, "--fps", fps_text, "--frames", "65"]);
            let saved = fs::read(workspace.0.join(PROJECT)).unwrap();
            let mut ranges = vec![(0, 1), (1, 2), (2, 3), (1, 4), (10, 20)];
            if fps > 12.0 {
                ranges.push((20, 30));
            }
            if sample_rate == 48_000 && fps == 30.0 {
                ranges.push((55, 65));
            }

            for (first, stop) in ranges {
                let last = stop - 1;
                let first_arg = first.to_string();
                let last_arg = last.to_string();
                let bounce = workspace
                    .workspace_command(
                        "video",
                        &[
                            "bounce", PROJECT, "-", "--from", &first_arg, "--to", &last_arg,
                        ],
                    )
                    .output()
                    .unwrap();
                assert!(
                    bounce.status.success(),
                    "{}",
                    String::from_utf8_lossy(&bounce.stderr)
                );
                let (channels, rate, samples) = support::decode_pcm16(&bounce.stdout);
                assert_eq!((channels, rate), (2, sample_rate));

                let start = (f64::from(first) * f64::from(sample_rate) / fps).floor() as usize;
                let end = (f64::from(stop) * f64::from(sample_rate) / fps).floor() as usize;
                assert_eq!(
                    samples.len(),
                    2 * (end - start),
                    "{sample_rate} Hz, {fps} fps, {first}–{last}"
                );
                decoded_samples += samples.len();
                for (index, actual) in samples.into_iter().enumerate() {
                    let expected = original.get(2 * start + index).copied().unwrap_or(0);
                    assert_eq!(
                        actual, expected,
                        "{sample_rate} Hz, {fps} fps, {first}–{last}, sample {index}"
                    );
                }
            }
            assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), saved);
        }
    }
    assert_eq!(decoded_samples, 796_788);
}

#[test]
fn video_bounce_discovers_frame_flags_and_reports_the_actual_wav_range() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let help = video(&["describe", "bounce"]);
    assert_eq!(help, video(&["bounce", "--help"]));
    assert_eq!(help["syntax"], video(&["help"])["commands"]["bounce"]);
    assert_eq!(help["options"][0]["name"], "--from");
    assert_eq!(help["options"][1]["name"], "--to");
    assert_eq!(help["options"].as_array().unwrap().len(), 4);
    assert_eq!(help["options"][3]["name"], "--if-revision");
    assert_eq!(
        audio(&["describe", "bounce"])["options"][0]["name"],
        "--start"
    );
    assert_eq!(
        audio(&["describe", "bounce"])["options"][1]["name"],
        "--end"
    );

    fs::write(workspace.0.join("sound.wav"), video_sound_wave(48_000)).unwrap();
    audio(&["import", PROJECT, "sound.wav"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "24"]);
    let default = video(&["bounce", PROJECT, "full.wav"]);
    let data = fs::read(workspace.0.join("full.wav")).unwrap();
    assert_eq!(
        default,
        serde_json::json!({"revision":1,"output":"full.wav","bytes":data.len(),"from":0,"to":23,"start":0,"end":96000,"sample_rate":48000})
    );
    assert_eq!(data, video_sound_wave(48_000));

    let first = video(&["bounce", PROJECT, "first.wav", "--to", "0"]);
    assert_eq!(
        (first["from"].as_u64(), first["to"].as_u64()),
        (Some(0), Some(0))
    );
    assert_eq!(
        (first["start"].as_u64(), first["end"].as_u64()),
        (Some(0), Some(4000))
    );
    let last = video(&["bounce", PROJECT, "last.wav", "--from", "23"]);
    assert_eq!(
        (last["from"].as_u64(), last["to"].as_u64()),
        (Some(23), Some(23))
    );
    assert_eq!(
        (last["start"].as_u64(), last["end"].as_u64()),
        (Some(92000), Some(96000))
    );

    audio(&[
        "bounce",
        PROJECT,
        "audio.wav",
        "--start",
        "92000",
        "--end",
        "96000",
    ]);
    assert_eq!(
        fs::read(workspace.0.join("last.wav")).unwrap(),
        fs::read(workspace.0.join("audio.wav")).unwrap()
    );

    video(&[
        "set-timeline",
        PROJECT,
        "--fps",
        "29.97",
        "--frames",
        "1001",
    ]);
    let decimal = video(&[
        "bounce",
        PROJECT,
        "decimal.wav",
        "--from",
        "1000",
        "--to",
        "1000",
    ]);
    // 30000/1001 would start this frame at sample 1601600.
    assert_eq!(decimal["start"], 1_601_601);
    assert_eq!(decimal["end"], 1_603_203);
    let (channels, rate, samples) =
        support::decode_pcm16(&fs::read(workspace.0.join("decimal.wav")).unwrap());
    assert_eq!((channels, rate, samples.len()), (2, 48_000, 3204));
    assert!(samples.iter().all(|sample| *sample == 0));
}

#[test]
fn video_bounce_rejects_missing_tracks_invalid_ranges_and_existing_destinations() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let fails = |args: &[&str]| workspace.workspace_fails("video", args);
    video(&["new", "silent.json", "--width", "32", "--height", "24"]);
    video(&[
        "set-timeline",
        "silent.json",
        "--fps",
        "12",
        "--frames",
        "24",
    ]);
    fails(&["bounce", "silent.json", "invalid.wav"]);
    assert!(!workspace.0.join("invalid.wav").exists());

    fs::write(workspace.0.join("sound.wav"), video_sound_wave(48_000)).unwrap();
    workspace.workspace_ok("audio", &["import", PROJECT, "sound.wav"]);
    fails(&["bounce", PROJECT, "invalid.wav"]);
    assert!(!workspace.0.join("invalid.wav").exists());

    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "24"]);
    let project = workspace.0.join(PROJECT);
    let saved = fs::read(&project).unwrap();
    for flags in [
        &["--from", "10", "--to", "9"][..],
        &["--from", "24"][..],
        &["--to", "24"][..],
        &["--from", "-1"][..],
        &["--from", "+1"][..],
        &["--from", "1.5"][..],
        &["--to", "4294967296"][..],
        &["--from", "0", "--from", "1"][..],
        &["--to"][..],
        &["--start", "4000", "--end", "8000"][..],
        &["--if-revision", "0"][..],
    ] {
        let mut args = vec!["bounce", PROJECT, "invalid.wav"];
        args.extend_from_slice(flags);
        fails(&args);
        assert!(!workspace.0.join("invalid.wav").exists());
        assert_eq!(fs::read(&project).unwrap(), saved);
    }

    let existing = workspace.0.join("existing.wav");
    fs::write(&existing, b"keep").unwrap();
    fails(&[
        "bounce",
        PROJECT,
        "existing.wav",
        "--from",
        "0",
        "--to",
        "0",
    ]);
    assert_eq!(fs::read(existing).unwrap(), b"keep");
    let directory = workspace.0.join("folder.wav");
    fs::create_dir(&directory).unwrap();
    fails(&["bounce", PROJECT, "folder.wav", "--from", "0", "--to", "0"]);
    assert!(directory.is_dir());

    video(&["set-timeline", PROJECT, "--fps", "1", "--frames", "1000000"]);
    let saved = fs::read(&project).unwrap();
    fails(&["bounce", PROJECT, "invalid.wav"]);
    fails(&[
        "bounce",
        PROJECT,
        "invalid.wav",
        "--from",
        "174",
        "--to",
        "174",
    ]);
    assert!(!workspace.0.join("invalid.wav").exists());
    assert_eq!(fs::read(&project).unwrap(), saved);
}

#[test]
fn docs_paragraph_commands_embed_text_and_preserve_edit_history() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let fail = |args: &[&str]| workspace.workspace_fails("docs", args);
    let export = docs(&["describe", "export"]);
    assert_eq!(export["options"][0]["name"], "--format");
    assert!(export.get("range_response").is_none());
    assert_eq!(
        export["file_response"],
        json!(["revision", "output", "format", "bytes"])
    );
    assert_eq!(docs(&["new", PROJECT])["revision"], 0);
    let blank = docs(&["inspect", PROJECT]);
    assert_eq!(blank["docs"]["paragraphs"], json!([]));
    assert_eq!(blank["width"], 816);
    assert_eq!(blank["height"], 1056);

    docs(&[
        "add-paragraph",
        PROJECT,
        "title",
        "--text",
        "Morning light",
        "--style",
        "heading-1",
    ]);
    docs(&[
        "add-paragraph",
        PROJECT,
        "quote",
        "--text",
        "A café by the lake 🏔",
        "--style",
        "quote",
    ]);
    docs(&[
        "add-paragraph",
        PROJECT,
        "literal",
        "--text",
        "--if-revision",
        "--after",
        "title",
        "--if-revision",
        "2",
    ]);
    docs(&[
        "set-paragraph",
        PROJECT,
        "literal",
        "--text",
        "--if-revision",
        "--style",
        "heading-3",
        "--if-revision",
        "3",
    ]);
    let literal = docs(&["inspect", PROJECT, "literal"]);
    assert_eq!(
        literal,
        json!({"id":"literal","style":"heading-3","text":"--if-revision"})
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    fail(&["remove-paragraph", PROJECT, "title", "--if-revision", "2"]);
    fail(&["add-paragraph", PROJECT, "title", "--text", "Duplicate"]);
    fail(&[
        "add-paragraph",
        PROJECT,
        "another",
        "--text",
        "New",
        "--after",
        "missing",
    ]);
    fail(&["set-paragraph", PROJECT, "literal", "--text", "break\nline"]);
    fail(&["set-paragraph", PROJECT, "literal", "--style", "emphasis"]);
    fail(&[
        "set-paragraph",
        PROJECT,
        "literal",
        "--text",
        "Repeated",
        "--text",
        "option",
    ]);
    fail(&["move-paragraph", PROJECT, "literal", "--index", "3"]);
    assert_eq!(fs::read(&path).unwrap(), before);

    docs(&[
        "set-paragraph",
        PROJECT,
        "literal",
        "--text",
        "The ridge glows.",
        "--style",
        "normal",
    ]);
    docs(&["move-paragraph", PROJECT, "literal", "--index", "2"]);
    docs(&["remove-paragraph", PROJECT, "literal"]);
    docs(&["undo", PROJECT, "--if-revision", "7"]);
    let undone = docs(&["inspect", PROJECT]);
    assert_eq!(undone["docs"]["paragraphs"][2]["id"], "literal");
    docs(&["redo", PROJECT, "--if-revision", "8"]);
    fail(&["inspect", PROJECT, "literal"]);

    let md = "# Morning light\n\n> A café by the lake 🏔\n";
    assert_eq!(
        docs(&["export", PROJECT, "story.md", "--format", "md"]),
        json!({
            "revision":9,"output":"story.md","format":"md","bytes":md.len()
        })
    );
    fail(&["export", PROJECT, "story.md", "--format", "txt"]);
    assert_eq!(
        fs::read_to_string(workspace.0.join("story.md")).unwrap(),
        md
    );
    let raw = workspace
        .workspace_command("docs", &["export", PROJECT, "-", "--format", "txt"])
        .output()
        .unwrap();
    assert!(raw.status.success());
    assert_eq!(
        raw.stdout,
        "Morning light\r\nA café by the lake 🏔".as_bytes()
    );
}

#[test]
fn docs_import_preserves_line_endings_and_reuses_existing_projects() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let fail = |args: &[&str]| workspace.workspace_fails("docs", args);
    let input = workspace.0.join("story.txt");
    fs::write(&input, "First\r\n\r  A café\t \n").unwrap();
    docs(&["import", "story.json", "story.txt"]);
    let story = docs(&["inspect", "story.json"]);
    assert_eq!(
        story["docs"]["paragraphs"],
        json!([
            {"id":"p-1","text":"First","style":"normal"},
            {"id":"p-2","text":"","style":"normal"},
            {"id":"p-3","text":"  A café\t ","style":"normal"},
            {"id":"p-4","text":"","style":"normal"}
        ])
    );
    docs(&["export", "story.json", "copy.txt", "--format", "txt"]);
    assert_eq!(
        fs::read(workspace.0.join("copy.txt")).unwrap(),
        "First\r\n\r\n  A café\t \r\n".as_bytes()
    );
    fs::write(&input, [0xff]).unwrap();
    fail(&["import", "invalid.json", "story.txt"]);
    fs::write(&input, vec![b' '; 1024 * 1024 + 1]).unwrap();
    fail(&["import", "invalid.json", "story.txt"]);
    assert!(!workspace.0.join("invalid.json").exists());

    let empty = workspace
        .workspace_command("docs", &["import", "empty.json", "-"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(empty.status.success());
    assert_eq!(
        docs(&["inspect", "empty.json"])["docs"]["paragraphs"][0]["text"],
        ""
    );

    workspace.create_project();
    workspace.create_dot();
    let artwork = workspace.ok(&["inspect", PROJECT]);
    fail(&["export", PROJECT, "invalid.txt", "--format", "txt"]);
    docs(&[
        "apply",
        PROJECT,
        r#"[{"op":"add_paragraph","id":"dot","text":"Drawing notes"}]"#,
    ]);
    let mixed = docs(&["inspect", PROJECT]);
    assert_eq!(mixed["layers"], artwork["layers"]);
    assert_eq!(docs(&["inspect", PROJECT, "dot"])["text"], "Drawing notes");
    fail(&["import", PROJECT, "story.txt"]);
    assert_eq!(docs(&["inspect", PROJECT]), mixed);
}

#[test]
fn docs_docx_interchange_supports_files_pipes_and_format_override() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let fail = |args: &[&str]| workspace.workspace_fails("docs", args);
    let info = docs(&["describe", "import"]);
    assert_eq!(
        info["options"][0]["values"],
        json!([
            "txt", "docx", "odt", "rtf", "doc", "csv", "tsv", "xlsx", "xlsm", "ods", "pptx",
            "potx", "ppsx"
        ])
    );
    assert!(info["docx_scope"].as_str().unwrap().contains("direct bold"));
    assert_eq!(
        docs(&["describe", "export"])["options"][0]["values"],
        json!([
            "txt", "md", "docx", "odt", "rtf", "pdf", "csv", "tsv", "xlsx", "xlsm"
        ])
    );

    docs(&["new", PROJECT]);
    let original = "  \tA café 🏔 <rain & snow>  ";
    docs(&[
        "add-paragraph",
        PROJECT,
        "caption",
        "--text",
        original,
        "--style",
        "heading-2",
    ]);
    docs(&["add-paragraph", PROJECT, "blank", "--text", ""]);
    for (extension, format) in [("TxT", "txt"), ("MD", "md"), ("DOCX", "docx")] {
        let path = format!("inferred.{extension}");
        assert_eq!(docs(&["export", PROJECT, &path])["format"], format);
        let explicit = workspace
            .workspace_command("docs", &["export", PROJECT, "-", "--format", format])
            .output()
            .unwrap();
        assert!(explicit.status.success());
        assert_eq!(fs::read(workspace.0.join(path)).unwrap(), explicit.stdout);
    }
    fail(&["export", PROJECT, "unknown.bin"]);
    fail(&["export", PROJECT, "-"]);
    let exported = docs(&["export", PROJECT, "Draft.DoCX", "--format", "docx"]);
    let archive = fs::read(workspace.0.join("Draft.DoCX")).unwrap();
    assert_eq!(
        exported,
        json!({"revision":2,"output":"Draft.DoCX","format":"docx","bytes":archive.len()})
    );
    assert!(archive.starts_with(b"PK\x03\x04"));
    fail(&["export", PROJECT, "Draft.DoCX", "--format", "docx"]);
    assert_eq!(fs::read(workspace.0.join("Draft.DoCX")).unwrap(), archive);
    let raw = workspace
        .workspace_command("docs", &["export", PROJECT, "-", "--format", "docx"])
        .output()
        .unwrap();
    assert!(raw.status.success());
    assert_eq!(raw.stdout, archive);

    docs(&["import", "copy.json", "Draft.DoCX"]);
    let copy = docs(&["inspect", "copy.json"]);
    assert_eq!(copy["revision"], 0);
    assert_eq!(
        copy["docs"]["paragraphs"],
        json!([
            {"id":"p-1","text":original,"style":"heading-2"},
            {"id":"p-2","text":"","style":"normal"},
        ])
    );
    let mut process = workspace
        .workspace_command("docs", &["import", "piped.json", "-", "--format", "docx"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process.stdin.take().unwrap().write_all(&archive).unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(docs(&["inspect", "piped.json"]), copy);
    fs::write(workspace.0.join("misnamed.docx"), b"Plain text").unwrap();
    fs::write(workspace.0.join("package.bin"), &archive).unwrap();
    docs(&["import", "explicit.json", "package.bin", "--format", "docx"]);
    assert_eq!(docs(&["inspect", "explicit.json"]), copy);
    docs(&["import", "plain.json", "misnamed.docx", "--format", "txt"]);
    assert_eq!(
        docs(&["inspect", "plain.json", "p-1"])["text"],
        "Plain text"
    );

    let before = fs::read(workspace.0.join("copy.json")).unwrap();
    fail(&["import", "copy.json", "Draft.DoCX"]);
    assert_eq!(fs::read(workspace.0.join("copy.json")).unwrap(), before);
    fail(&["import", "bad.json", "misnamed.docx"]);
    fail(&["import", "bad.json", "Draft.DoCX", "--format", "md"]);
    fail(&["import", "bad.json", "Draft.DoCX", "--if-revision", "0"]);
    let huge = fs::File::create(workspace.0.join("huge.docx")).unwrap();
    huge.set_len((16 * 1024 * 1024 + 1) as u64).unwrap();
    fail(&["import", "bad.json", "huge.docx"]);
    assert!(!workspace.0.join("bad.json").exists());
}

#[test]
fn sculpt_cli_round_trips_evaluated_obj_and_shares_guarded_history() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    let fail = |args: &[&str]| workspace.workspace_fails("sculpt", args);
    let input = workspace.0.join("peak.obj");
    fs::write(&input, support::TRIANGLE_OBJ).unwrap();
    assert_eq!(
        sculpt(&["describe", "place"])["options"][0]["name"],
        "--if-revision"
    );
    assert_eq!(
        sculpt(&["describe", "set-mesh"])["batch_example"][0]["op"],
        "set_mesh"
    );
    assert!(
        sculpt(&["describe", "export"])
            .get("range_response")
            .is_none()
    );
    assert_eq!(
        sculpt(&["import", "imported.json", "peak.obj"])["revision"],
        0
    );
    let untransformed = sculpt(&["mesh", "imported.json"]);
    assert_eq!(untransformed["triangles"], json!([[0, 1, 2]]));
    assert_eq!(untransformed["materials"], json!(["Stone"]));
    assert_eq!(untransformed["material_indices"], json!([0]));

    workspace.create_project();
    workspace.create_dot();
    let initial = workspace.inspect();
    fail(&["mesh", PROJECT]);
    fail(&["place", PROJECT, "peak.obj", "--if-revision", "0"]);
    assert_eq!(
        sculpt(&["place", PROJECT, "peak.obj", "--if-revision", "1"])["revision"],
        2
    );
    let placed = sculpt(&["inspect", PROJECT]);
    assert_eq!(placed["layers"], initial["layers"]);
    assert_eq!(placed["sculpt"]["summary"]["vertices"], 3);
    assert_eq!(placed["sculpt"]["summary"]["triangles"], 1);
    assert!(placed["sculpt"].get("positions").is_none());
    let project = workspace.0.join(PROJECT);
    let before = fs::read(&project).unwrap();
    fail(&["import", PROJECT, "peak.obj"]);
    fail(&["place", PROJECT, "peak.obj", "--if-revision", "2"]);
    fail(&["set-mesh", PROJECT, "--scale", "0"]);
    fail(&["set-mesh", PROJECT, "--x", "NaN"]);
    fail(&["set-mesh", PROJECT, "--y", "10", "--y", "20"]);
    fail(&["set-mesh", PROJECT, "--unknown", "1"]);
    fail(&["set-mesh", PROJECT]);
    assert_eq!(fs::read(&project).unwrap(), before);

    sculpt(&[
        "set-mesh",
        PROJECT,
        "--x",
        "3",
        "--z",
        "1",
        "--scale",
        "2",
        "--rotate-z",
        "90",
        "--if-revision",
        "2",
    ]);
    assert_eq!(
        sculpt(&["inspect", PROJECT])["sculpt"]["transform"],
        json!({
            "x":3.0,"y":0.0,"z":1.0,"scale":2.0,"rotate_x":0.0,"rotate_y":0.0,"rotate_z":90.0
        })
    );
    let evaluated = sculpt(&["mesh", PROJECT]);
    for (row, expected) in evaluated["positions"].as_array().unwrap().iter().zip([
        [6.0, -1.0, 1.0],
        [6.0, 3.0, 1.0],
        [2.0, -1.0, 1.0],
    ]) {
        for (actual, expected) in row.as_array().unwrap().iter().zip(expected) {
            assert!((actual.as_f64().unwrap() - expected).abs() < 1e-6);
        }
    }
    assert_eq!(evaluated["normals"], untransformed["normals"]);
    assert_eq!(evaluated["uvs"], untransformed["uvs"]);

    let exported = sculpt(&["export", PROJECT, "evaluated.obj"]);
    let path = workspace.0.join("evaluated.obj");
    let raw = fs::read(&path).unwrap();
    assert_eq!(
        exported,
        json!({"revision":3,"output":"evaluated.obj","bytes":raw.len()})
    );
    let stdout = workspace
        .workspace_command("sculpt", &["export", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(stdout.stdout, raw);
    fail(&["export", PROJECT, "evaluated.obj"]);
    assert_eq!(fs::read(&path).unwrap(), raw);
    assert!(!String::from_utf8_lossy(&raw).contains("mtllib"));
    sculpt(&["import", "evaluated.json", "evaluated.obj"]);
    let reimported = sculpt(&["mesh", "evaluated.json"]);
    assert_eq!(reimported["triangles"], evaluated["triangles"]);
    for (a, b) in reimported["positions"]
        .as_array()
        .unwrap()
        .iter()
        .zip(evaluated["positions"].as_array().unwrap())
    {
        for (a, b) in a.as_array().unwrap().iter().zip(b.as_array().unwrap()) {
            assert!((a.as_f64().unwrap() - b.as_f64().unwrap()).abs() < 1e-6);
        }
    }

    sculpt(&["remove-mesh", PROJECT, "--if-revision", "3"]);
    fail(&["mesh", PROJECT]);
    sculpt(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(sculpt(&["mesh", PROJECT]), evaluated);
    sculpt(&["redo", PROJECT, "--if-revision", "5"]);
    fail(&["mesh", PROJECT]);
    fail(&["remove-mesh", PROJECT, "--if-revision", "5"]);

    let pipe = |revision| {
        let mut child = workspace
            .workspace_command(
                "sculpt",
                &["place", PROJECT, "-", "--if-revision", revision],
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(support::TRIANGLE_OBJ)
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let stale = pipe("5");
    assert!(!stale.status.success());
    assert!(String::from_utf8_lossy(&stale.stderr).contains("revision"));
    let saved = pipe("6");
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    assert_eq!(sculpt(&["mesh", PROJECT]), untransformed);
    assert_eq!(sculpt(&["inspect", PROJECT])["layers"], initial["layers"]);

    fs::write(&input, b"v 0 0 0\nf 1 2 3\n").unwrap();
    fail(&["import", "bad.json", "peak.obj"]);
    fs::File::create(&input)
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    fail(&["import", "bad.json", "peak.obj"]);
    assert!(!workspace.0.join("bad.json").exists());
}

#[test]
fn sculpt_renders_png_to_new_files_and_stdout_without_editing_project() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    let fail = |args: &[&str]| workspace.workspace_fails("sculpt", args);

    let describe = sculpt(&["describe", "render"]);
    assert_eq!(sculpt(&["help"])["commands"]["render"], describe["syntax"]);
    assert_eq!(describe["limits"]["maximum_pixels"], 4194304);
    assert_eq!(
        describe["options"][0]["values"],
        json!([
            "shaded",
            "color",
            "wire",
            "uv",
            "material",
            "roughness",
            "metallic"
        ])
    );
    assert_eq!(describe["options"][2]["default"], 960);
    assert_eq!(describe["options"][3]["default"], 720);
    assert!(
        describe["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|opt| opt["name"] == "--if-revision")
    );
    assert!(
        describe["options"]
            .as_array()
            .unwrap()
            .iter()
            .all(|option| option["name"] != "--board")
    );

    workspace.create_project();
    fail(&["render", PROJECT, "missing.png"]);
    assert!(!workspace.0.join("missing.png").exists());
    fs::write(workspace.0.join("triangle.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["place", PROJECT, "triangle.obj", "--if-revision", "0"]);
    let source = fs::read(workspace.0.join(PROJECT)).unwrap();

    let rendered = sculpt(&[
        "render", PROJECT, "mesh.png", "--width", "160", "--height", "128",
    ]);
    let file = fs::read(workspace.0.join("mesh.png")).unwrap();
    assert_eq!(
        rendered,
        json!({
            "revision":1,"output":"mesh.png","width":160,"height":128,"view":"shaded",
            "projection":"ortho","bytes":file.len()
        })
    );
    let output = |flags: &[&str]| {
        let mut args = vec!["render", PROJECT, "-", "--width", "160", "--height", "128"];
        args.extend_from_slice(flags);
        let output = workspace
            .workspace_command("sculpt", &args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    assert_eq!(file, output(&[]));
    let (width, height, shaded) = decode_rgba_png(&file);
    assert_eq!((width, height), (160, 128));
    assert_eq!(&shaded[..4], &[0, 0, 0, 0]);
    assert!(shaded.chunks_exact(4).any(|pixel| pixel[3] > 0));

    let (_, _, wire) = decode_rgba_png(&output(&["--view", "wire"]));
    let (_, _, uv) = decode_rgba_png(&output(&["--view", "uv", "--background", "#12AbEF"]));
    let (_, _, camera) = decode_rgba_png(&output(&[
        "--projection",
        "perspective",
        "--yaw",
        "-10",
        "--pitch",
        "0",
        "--zoom",
        "1.25",
    ]));
    assert_ne!(wire, shaded);
    assert_ne!(camera, shaded);
    assert_eq!(&uv[..4], &[0x12, 0xab, 0xef, 255]);
    assert!(uv.chunks_exact(4).any(|pixel| pixel != &uv[..4]));

    fail(&["render", PROJECT, "mesh.png"]);
    assert_eq!(fs::read(workspace.0.join("mesh.png")).unwrap(), file);
    for flags in [
        &["--width", "0"][..],
        &["--height", "+1"],
        &["--width", "4097"],
        &["--width", "4096", "--height", "1025"],
        &["--height", "12", "--height", "12"],
        &["--view", "points"],
        &["--projection", "orthographic"],
        &["--yaw", "36000.1"],
        &["--pitch", "-91"],
        &["--zoom", "0.24"],
        &["--zoom", "NaN"],
        &["--background", "#abc"],
        &["--background", "Transparent"],
        &["--zoom"],
        &["--if-revision", "0"],
        &["--board", "main"],
    ] {
        let mut args = vec!["render", PROJECT, "invalid.png"];
        args.extend_from_slice(flags);
        fail(&args);
    }
    assert!(!workspace.0.join("invalid.png").exists());
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), source);
}

#[test]
fn sculpt_texture_slots_render_and_round_trip_with_history() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    let fail = |args: &[&str]| workspace.workspace_fails("sculpt", args);
    let texture_name = "--if-revision";
    assert_eq!(
        sculpt(&["describe", "set-texture"])["limits"]["maximum_textures"],
        16
    );
    assert_eq!(
        sculpt(&["describe", "remove-texture"])["batch_example"][0]["op"],
        "remove_texture"
    );
    assert!(
        sculpt(&["describe", "export-texture"])["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|option| option["name"] == "--if-revision")
    );
    let obj = std::str::from_utf8(support::TRIANGLE_OBJ)
        .unwrap()
        .replace("usemtl Stone", &format!("usemtl {texture_name}"));
    fs::write(workspace.0.join("triangle.obj"), obj).unwrap();
    fs::write(
        workspace.0.join("red.png"),
        support::photo_png([250, 20, 10, 255]),
    )
    .unwrap();
    let replacement = support::photo_png([10, 242, 22, 255]);
    fs::write(workspace.0.join("green.png"), &replacement).unwrap();
    sculpt(&["import", PROJECT, "triangle.obj"]);
    let mesh = sculpt(&["inspect", PROJECT]);
    assert_eq!(mesh["sculpt"]["material_tiles"], json!([[1001]]));
    let slot = ["--material", texture_name, "--tile", "1001"];
    let apply = |file: &str, expected: &str| {
        sculpt(&[
            "set-texture",
            PROJECT,
            file,
            "--material",
            texture_name,
            "--tile",
            "1001",
            "--if-revision",
            expected,
        ])
    };
    let texture = |target: &str| {
        sculpt(&[
            "export-texture",
            PROJECT,
            target,
            "--material",
            texture_name,
            "--tile",
            "1001",
        ])
    };
    let raw_texture = || {
        let output = workspace
            .workspace_command(
                "sculpt",
                &[
                    "export-texture",
                    PROJECT,
                    "-",
                    "--material",
                    texture_name,
                    "--tile",
                    "1001",
                ],
            )
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let render = |view: &str| {
        let output = workspace
            .workspace_command(
                "sculpt",
                &[
                    "render", PROJECT, "-", "--width", "96", "--height", "96", "--yaw", "0",
                    "--pitch", "0", "--view", view,
                ],
            )
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout).2
    };
    fail(&[
        "export-texture",
        PROJECT,
        "missing.png",
        slot[0],
        slot[1],
        slot[2],
        slot[3],
    ]);
    let baseline = render("shaded");
    apply("red.png", "0");
    let state = sculpt(&["inspect", PROJECT]);
    let red = state["sculpt"]["textures"][0].clone();
    assert_eq!(red["material"], texture_name);
    assert_eq!(red["tile"], 1001);
    assert_eq!(red["width"], 2);
    assert_eq!(red["height"], 2);
    assert_eq!(state["sculpt"]["summary"], mesh["sculpt"]["summary"]);
    assert!(
        render("color")
            .chunks_exact(4)
            .any(|pixel| pixel == [250, 20, 10, 255])
    );
    assert_ne!(render("shaded"), baseline);
    let report = texture("output.png");
    let original = raw_texture();
    assert_eq!(
        report,
        json!({
            "revision":1,"output":"output.png","material":texture_name,"tile":1001,"bytes":original.len()
        })
    );
    assert_eq!(original, fs::read(workspace.0.join("output.png")).unwrap());
    assert_eq!(decode_rgba_png(&original).2, [250, 20, 10, 255].repeat(4));

    let project_path = workspace.0.join(PROJECT);
    let actual = fs::read(&project_path).unwrap();
    fail(&[
        "export-texture",
        PROJECT,
        "output.png",
        "--material",
        texture_name,
        "--tile",
        "1001",
    ]);
    fail(&[
        "export-texture",
        PROJECT,
        "-",
        "--material",
        texture_name,
        "--tile",
        "1001",
        "--if-revision",
        "0",
    ]);
    fail(&[
        "set-texture",
        PROJECT,
        "green.png",
        "--material",
        texture_name,
        "--tile",
        "1001",
        "--if-revision",
        "0",
    ]);
    fail(&[
        "set-texture",
        PROJECT,
        "green.png",
        "--material",
        texture_name,
        "--tile",
        "1002",
    ]);
    fail(&[
        "set-texture",
        PROJECT,
        "green.png",
        "--material",
        "stone",
        "--tile",
        "1001",
    ]);
    fail(&[
        "set-texture",
        PROJECT,
        "triangle.obj",
        "--material",
        texture_name,
        "--tile",
        "1001",
    ]);
    fail(&[
        "set-texture",
        PROJECT,
        "green.png",
        "--material",
        texture_name,
        "--tile",
        "+1001",
    ]);
    fail(&[
        "remove-texture",
        PROJECT,
        "--material",
        texture_name,
        "--tile",
        "1001.0",
    ]);
    assert_eq!(fs::read(&project_path).unwrap(), actual);
    assert!(!workspace.0.join("missing.png").exists());

    let mut child = workspace
        .workspace_command(
            "sculpt",
            &[
                "set-texture",
                PROJECT,
                "-",
                "--tile",
                "1001",
                "--if-revision",
                "1",
                "--material",
                texture_name,
            ],
        )
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&replacement).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let green = raw_texture();
    assert_eq!(decode_rgba_png(&green).2, [10, 242, 22, 255].repeat(4));
    sculpt(&[
        "remove-texture",
        PROJECT,
        "--if-revision",
        "2",
        "--material",
        texture_name,
        "--tile",
        "1001",
    ]);
    fail(&[
        "export-texture",
        PROJECT,
        "-",
        "--material",
        texture_name,
        "--tile",
        "1001",
    ]);
    sculpt(&["undo", PROJECT, "--if-revision", "3"]);
    assert_eq!(raw_texture(), green);
    sculpt(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(raw_texture(), original);
    sculpt(&["redo", PROJECT, "--if-revision", "5"]);
    assert_eq!(raw_texture(), green);
    assert_eq!(fs::read(workspace.0.join("output.png")).unwrap(), original);
}

#[test]
fn fractional_board_sizes_survive_shared_project_creation_edits_and_svg_round_trip() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    for namespace in ["canvas", "draw", "vector", "photo", "video"] {
        let file = format!("{namespace}.json");
        let run = |args: &[&str]| workspace.workspace_ok(namespace, args);
        let width = &run(&["describe", "new"])["options"][0];
        assert_eq!(width["type"], "number");
        assert_eq!(width["minimum"], 1);
        assert_eq!(width["maximum"], u32::MAX);
        run(&["new", &file, "--width", "31.25", "--height", "20.25"]);
        let state = canvas(&["inspect", &file]);
        assert_eq!(state["width"], 31.25);
        assert_eq!(state["height"], 20.25);
        assert_board_frame(
            &canvas(&["boards", &file])["boards"][0],
            [0.0, 0.0, 31.25, 20.25],
        );
    }
    for invalid in ["0.9999", "-1.5", "4294967295.5", "NaN", "1e9999"] {
        workspace.workspace_fails(
            "canvas",
            &["new", "invalid.json", "--width", invalid, "--height", "10"],
        );
        assert!(!workspace.0.join("invalid.json").exists());
    }

    let source = r##"<svg xmlns="http://www.w3.org/2000/svg" width="41.125" height="37.75" viewBox="0 0 41.125 37.75"><rect id="shape" x="5.25" y="7.875" width="31.25" height="20.25" fill="#bf452d"/></svg>"##;
    fs::write(workspace.0.join("fractional.svg"), source).unwrap();
    canvas(&["import", PROJECT, "fractional.svg"]);
    let initial = canvas(&["inspect", PROJECT]);
    assert_eq!(initial["width"], 41.125);
    assert_eq!(initial["height"], 37.75);
    canvas(&[
        "add-board",
        PROJECT,
        "trim",
        "--name",
        "Trim",
        "--x",
        "5.25",
        "--y",
        "7.875",
        "--width",
        "20.125",
        "--height",
        "16.625",
    ]);
    canvas(&[
        "set-board",
        PROJECT,
        "trim",
        "--width",
        "31.25",
        "--height",
        "20.25",
        "--if-revision",
        "1",
    ]);
    let edited = canvas(&["boards", PROJECT]);
    assert_board_frame(&edited["boards"][1], [5.25, 7.875, 31.25, 20.25]);
    canvas(&[
        "fit-board",
        PROJECT,
        "main",
        "--target",
        "shape",
        "--if-revision",
        "2",
    ]);
    let fitted = canvas(&["inspect", PROJECT]);
    assert_board_frame(&fitted["artboards"][0], [5.25, 7.875, 31.25, 20.25]);
    assert_eq!(fitted["layers"], initial["layers"]);
    let file = workspace.0.join(PROJECT);
    let bytes = fs::read(&file).unwrap();
    for width in ["0.25", "Infinity", "4294967296"] {
        workspace.workspace_fails("canvas", &["set-board", PROJECT, "trim", "--width", width]);
        assert_eq!(fs::read(&file).unwrap(), bytes);
    }
    workspace.workspace_ok(
        "vector",
        &["export", PROJECT, "fitted.svg", "--board", "trim"],
    );
    let svg = fs::read_to_string(workspace.0.join("fitted.svg")).unwrap();
    assert!(svg.contains(r#"width="31.25" height="20.25""#));
    assert!(svg.contains(r#"viewBox="5.25 7.875 31.25 20.25""#));
    workspace.workspace_fails("canvas", &["export", PROJECT, "fitted.svg"]);
    assert_eq!(
        fs::read_to_string(workspace.0.join("fitted.svg")).unwrap(),
        svg
    );

    canvas(&["import", "roundtrip.json", "fitted.svg"]);
    let reopened = canvas(&["inspect", "roundtrip.json"]);
    assert_eq!(reopened["width"], 31.25);
    assert_eq!(reopened["height"], 20.25);
    assert_board_frame(
        &canvas(&["boards", "roundtrip.json"])["boards"][0],
        [5.25, 7.875, 31.25, 20.25],
    );
    assert_board_frame(&reopened["layers"][0], [5.25, 7.875, 31.25, 20.25]);

    let png = |project: &str, board: &str| {
        let result = workspace
            .workspace_command(
                "canvas",
                &["render", project, "-", "--board", board, "--scale", "2"],
            )
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    assert_eq!(png(PROJECT, "trim"), png("roundtrip.json", "main"));

    canvas(&["new", "legacy.json", "--width", "20", "--height", "10"]);
    let legacy = canvas(&["inspect", "legacy.json"]);
    assert_eq!(legacy["width"].as_u64(), Some(20));
    assert_eq!(legacy["height"].as_u64(), Some(10));
}

#[test]
fn fractional_artboard_scale_agrees_across_png_video_apng_and_sequences() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "31.25", "--height", "20.25"]);
    video(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","kind":"rectangle","id":"panel","x":0,"y":0,"width":31.25,"height":20.25,"fill":"#228849"},
        {"op":"set_timeline","fps":12,"frames":2},
        {"op":"set_key","id":"panel","frame":0,"x":0},
        {"op":"set_key","id":"panel","frame":1,"x":1}
    ]"##,
    ]);
    let render = |namespace: &str, args: &[&str]| {
        let output = workspace
            .workspace_command(namespace, args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    for (scale, expected) in [
        ("1", (31, 20)),
        ("2", (63, 41)),
        ("3", (94, 61)),
        ("4", (125, 81)),
    ] {
        let (width, height, _) = decode_rgba_png(&render(
            "canvas",
            &["render", PROJECT, "-", "--scale", scale],
        ));
        assert_eq!((width, height), expected);
    }
    let first = render(
        "video",
        &["render", PROJECT, "-", "--scale", "2", "--frame", "0"],
    );
    let second = render(
        "video",
        &["render", PROJECT, "-", "--scale", "2", "--frame", "1"],
    );
    let first = decode_rgba_png(&first);
    let second = decode_rgba_png(&second);
    assert_ne!(first.2, second.2);
    let alpha = |x: usize, y: usize| first.2[(y * 63 + x) * 4 + 3];
    assert_eq!(alpha(61, 39), 255);
    assert!(
        (1..255).contains(&alpha(62, 39)),
        "rounded width changed geometric scale"
    );
    assert!(
        (1..255).contains(&alpha(61, 40)),
        "rounded height changed geometric scale"
    );
    let apng = render(
        "video",
        &[
            "render", PROJECT, "-", "--scale", "2", "--format", "apng", "--from", "0", "--to", "1",
        ],
    );
    let (_, frames) = support::read_apng(&apng);
    assert_eq!(frames.len(), 2);
    let sequence = video(&[
        "render", PROJECT, "sequence", "--scale", "2", "--format", "sequence",
    ]);
    assert_eq!(sequence["width"], 63);
    assert_eq!(sequence["height"], 41);
    for (index, still) in [first, second].into_iter().enumerate() {
        assert_eq!(frames[index].size, (63, 41));
        assert_eq!(frames[index].pixels, still.2);
        let path = workspace
            .0
            .join("sequence")
            .join(format!("frame_{:05}.png", index + 1));
        assert_eq!(decode_rgba_png(&fs::read(path).unwrap()).2, still.2);
    }
    workspace.workspace_fails(
        "video",
        &["render", PROJECT, "sequence", "--format", "sequence"],
    );
}

#[test]
fn draw_and_photo_set_names_and_blends_with_guarded_history() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    for namespace in ["draw", "photo", "vector"] {
        let set = workspace.workspace_ok(namespace, &["describe", "set"]);
        assert_eq!(set["arguments"][1]["type"], "layer-or-group-id");
        let options = set["options"].as_array().unwrap();
        let name = options
            .iter()
            .find(|option| option["name"] == "--name")
            .unwrap();
        let blend = options
            .iter()
            .find(|option| option["name"] == "--blend")
            .unwrap();
        assert_eq!(name["maximum_utf8_bytes"], 512);
        assert_eq!(blend["values"].as_array().unwrap().len(), 17);
        assert_eq!(blend["group_only"], json!(["pass-through"]));
        assert_eq!(
            blend["default"],
            json!({"layer":"normal","group":"pass-through"})
        );
    }
    workspace.create_project();
    workspace.ok(&["apply", PROJECT, r##"[
        {"op":"create","id":"back","kind":"rectangle","x":0,"y":0,"width":10,"height":10,"fill":"#c86432"},
        {"op":"create","id":"front","kind":"rectangle","x":0,"y":0,"width":10,"height":10,"fill":"#64c8f0"},
        {"op":"create","id":"unused","kind":"rectangle","x":20,"y":20,"width":10,"height":10,"visible":false}
    ]"##]);
    let group = |args: &[&str]| workspace.workspace_ok("vector", args);
    let pixel = || {
        let output = workspace
            .workspace_command("draw", &["render", PROJECT, "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let (width, _, pixels) = decode_rgba_png(&output.stdout);
        let offset = ((2 * width + 2) * 4) as usize;
        <[u8; 4]>::try_from(&pixels[offset..offset + 4]).unwrap()
    };
    assert_eq!(pixel(), [100, 200, 240, 255]);
    photo(&[
        "set",
        PROJECT,
        "front",
        "--name",
        "00091",
        "--blend",
        "multiply",
        "--if-revision",
        "1",
    ]);
    let layer = photo(&["inspect", PROJECT, "front"]);
    assert_eq!(layer["name"], "00091");
    assert_eq!(layer["blend"], "multiply");
    let multiplied = pixel();
    for (actual, expected) in multiplied.into_iter().zip([78u8, 78, 47, 255]) {
        assert!(
            actual.abs_diff(expected) <= 1,
            "unexpected multiply output {multiplied:?}"
        );
    }

    photo(&["group", PROJECT, "stack", "front", "unused"]);
    assert_eq!(pixel(), multiplied);
    group(&[
        "set",
        PROJECT,
        "stack",
        "--name",
        "--if-revision",
        "--blend",
        "normal",
        "--if-revision",
        "3",
    ]);
    let stack = group(&["inspect", PROJECT, "stack"]);
    assert_eq!(stack["name"], "--if-revision");
    assert_eq!(stack["blend"], "normal");
    assert_eq!(pixel(), [100, 200, 240, 255]);
    group(&[
        "set",
        PROJECT,
        "stack",
        "--visible",
        "false",
        "--if-revision",
        "4",
    ]);
    assert_eq!(pixel(), [200, 100, 50, 255]);
    workspace.ok(&["undo", PROJECT, "--if-revision", "5"]);
    assert_eq!(pixel(), [100, 200, 240, 255]);
    workspace.ok(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(pixel(), multiplied);

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let long = "é".repeat(257);
    for args in [
        &["set", PROJECT, "front", "--blend", "pass-through"][..],
        &["set", PROJECT, "front", "--blend", "Multiply"],
        &["set", PROJECT, "front", "--name", "bad\nname"],
        &["set", PROJECT, "front", "--name", &long],
        &["set", PROJECT, "stack", "--fill", "#112233"],
        &[
            "set",
            PROJECT,
            "front",
            "--name",
            "stale",
            "--if-revision",
            "5",
        ],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"set","id":"front","name":"would change"},{"op":"set","id":"stack","width":20}]"#,
        ],
    ] {
        workspace.workspace_fails("photo", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    let full = "é".repeat(256);
    workspace.ok(&["set", PROJECT, "front", "--name", &full]);
    assert_eq!(workspace.ok(&["inspect", PROJECT, "front"])["name"], full);
    let markup = "雪 <script x=\"evil\"> & ' é";
    workspace.ok(&["set", PROJECT, "front", "--name", markup]);
    assert_eq!(workspace.ok(&["inspect", PROJECT, "front"])["name"], markup);
    let exported = workspace.run(&["export", PROJECT, "-"]);
    assert!(exported.status.success());
    let svg = String::from_utf8(exported.stdout).unwrap();
    let xml = roxmltree::Document::parse(&svg).unwrap();
    let front = xml
        .descendants()
        .find(|node| node.attribute("id") == Some("front"))
        .unwrap();
    assert_eq!(front.attribute("data-name"), Some(markup));
    assert!(xml.descendants().all(|node| !node.has_tag_name("script")));
    photo(&["set", PROJECT, "front", "--name", "", "--blend", "normal"]);
    let cleared = photo(&["inspect", PROJECT, "front"]);
    assert_eq!(cleared["id"], "front");
    assert_eq!(cleared["name"].as_str().unwrap_or("front"), "front");
    assert_eq!(cleared["blend"].as_str().unwrap_or("normal"), "normal");
    assert!(photo(&["help"])["commands"]["group"].is_string());
    assert!(photo(&["help"])["commands"]["ungroup"].is_string());
    photo(&[
        "set",
        PROJECT,
        "stack",
        "--name",
        "Photo group",
        "--blend",
        "normal",
    ]);
    photo(&["set", PROJECT, "stack", "--blend", "pass-through"]);
    photo(&["ungroup", PROJECT, "stack"]);
    let ungrouped = photo(&["inspect", PROJECT]);
    assert!(ungrouped["groups"].as_array().is_none_or(Vec::is_empty));
    assert!(
        ungrouped["layers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|layer| layer["id"] == "front")
    );
}

#[test]
fn photo_blends_embedded_png_pixels_with_the_shared_artwork() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    photo(&["new", PROJECT, "--width", "4", "--height", "4"]);
    workspace.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "base",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "4",
        "--height",
        "4",
        "--fill",
        "#c86432",
    ]);
    fs::write(
        workspace.0.join("patch.png"),
        support::photo_png([100, 200, 240, 255]),
    )
    .unwrap();
    photo(&[
        "place",
        PROJECT,
        "patch",
        "patch.png",
        "--x",
        "1",
        "--y",
        "1",
    ]);
    photo(&[
        "set",
        PROJECT,
        "@selection",
        "--name",
        "Patch",
        "--blend",
        "multiply",
        "--if-revision",
        "2",
    ]);
    assert_eq!(photo(&["inspect", PROJECT, "patch"])["name"], "Patch");
    let output = workspace
        .workspace_command("photo", &["render", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (_, _, pixels) = decode_rgba_png(&output.stdout);
    assert_eq!(&pixels[..4], &[200, 100, 50, 255]);
    for (&actual, expected) in pixels[20..24].iter().zip([78u8, 78, 47, 255]) {
        assert!(actual.abs_diff(expected) <= 1);
    }
}

#[test]
fn photo_photoshop_round_trips_files_and_streams_without_flattening() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let raw = |args: &[&str]| {
        let result = workspace.workspace_command("photo", args).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    let help = photo(&["describe", "import"]);
    assert_eq!(help["photoshop"]["maximum_input_bytes"], 32 * 1024 * 1024);
    fs::write(
        workspace.0.join("top.png"),
        support::photo_png([28, 104, 200, 96]),
    )
    .unwrap();
    photo(&[
        "new",
        PROJECT,
        "--width",
        "13",
        "--height",
        "9",
        "--background",
        "#675345",
    ]);
    photo(&[
        "place", PROJECT, "light", "top.png", "--x", "-1", "--y", "2",
    ]);
    photo(&[
        "set",
        PROJECT,
        "light",
        "--name",
        "High 山",
        "--opacity",
        "0.6",
        "--blend",
        "screen",
    ]);
    photo(&["add-mask", PROJECT, "light", "--from", "alpha"]);
    let file = workspace.0.join(PROJECT);
    let baseline = fs::read(&file).unwrap();
    let png = raw(&["render", PROJECT, "-"]);

    for (name, format, version) in [("layered.PSD", "psd", 1), ("layered.PSB", "psb", 2)] {
        let receipt = photo(&["export", PROJECT, name]);
        let bytes = fs::read(workspace.0.join(name)).unwrap();
        assert_eq!(&bytes[..6], &[b'8', b'B', b'P', b'S', 0, version]);
        assert_eq!(receipt["format"], format);
        assert_eq!(receipt["bytes"], bytes.len());
        assert_eq!(bytes, raw(&["export", PROJECT, "-", "--format", format]));
        let destination = format!("opened-{format}.json");
        let mut child = workspace
            .workspace_command("photo", &["import", &destination, "-", "--format", format])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&bytes).unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let state = photo(&["inspect", &destination]);
        assert_eq!(state["revision"], 0);
        assert_eq!(state["layers"].as_array().unwrap().len(), 2);
        let top = &state["layers"][1];
        assert_eq!(top["name"], "High 山");
        assert_eq!(top["x"], -1.0);
        assert_eq!(top["opacity"], 0.6);
        assert_eq!(top["blend"], "screen");
        assert_eq!(top["raster"]["mask"]["enabled"], true);
        assert_eq!(raw(&["render", &destination, "-"]), png);
        workspace.workspace_fails("photo", &["import", &destination, name]);
        workspace.workspace_fails("photo", &["export", PROJECT, name]);
        assert_eq!(fs::read(workspace.0.join(name)).unwrap(), bytes);
    }
    workspace.workspace_fails(
        "photo",
        &["import", "conflict.json", "layered.PSD", "--format", "psb"],
    );
    assert!(!workspace.0.join("conflict.json").exists());
    fs::copy(workspace.0.join("layered.PSD"), workspace.0.join("bad.PSB")).unwrap();
    workspace.workspace_fails("photo", &["import", "wrong-version.json", "bad.PSB"]);
    assert!(!workspace.0.join("wrong-version.json").exists());
    assert_eq!(fs::read(file).unwrap(), baseline);
}

#[test]
fn photo_openraster_round_trips_edited_layers_and_preserves_png_svg_defaults() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let fail = |args: &[&str]| workspace.workspace_fails("photo", args);
    let import = photo(&["describe", "import"]);
    assert_eq!(
        import["options"][1]["values"],
        json!(["png", "jpeg", "jpg", "ora", "psd", "psb"])
    );
    assert_eq!(
        import["openraster"]["maximum_input_bytes"],
        32 * 1024 * 1024
    );
    let export = photo(&["describe", "export"]);
    assert_eq!(
        export["options"][2]["values"],
        json!(["svg", "ora", "psd", "psb"])
    );

    fs::write(
        workspace.0.join("back.png"),
        support::photo_png([40, 214, 131, 255]),
    )
    .unwrap();
    fs::write(
        workspace.0.join("front.png"),
        support::photo_png([111, 61, 226, 255]),
    )
    .unwrap();
    photo(&["new", PROJECT, "--width", "8", "--height", "8"]);
    photo(&["place", PROJECT, "back", "back.png", "--x", "1", "--y", "1"]);
    photo(&[
        "place",
        PROJECT,
        "front",
        "front.png",
        "--x",
        "2",
        "--y",
        "-1",
    ]);
    photo(&[
        "set",
        PROJECT,
        "front",
        "--name",
        "雪 & Paint",
        "--opacity",
        "0.625",
        "--blend",
        "screen",
    ]);
    photo(&["group", PROJECT, "scene", "back", "front"]);
    photo(&[
        "set",
        PROJECT,
        "scene",
        "--name",
        "Ink & snow",
        "--blend",
        "normal",
    ]);
    let original_project = fs::read(workspace.0.join(PROJECT)).unwrap();
    let snapshot = photo(&["export", PROJECT, "scene.ORA"]);
    let bytes = fs::read(workspace.0.join("scene.ORA")).unwrap();
    assert_eq!(
        snapshot,
        json!({"revision":5,"output":"scene.ORA","format":"ora","bytes":bytes.len()})
    );
    let raw = |args: &[&str]| {
        let output = workspace.workspace_command("photo", args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    assert_eq!(bytes, raw(&["export", PROJECT, "-", "--format", "ora"]));
    assert!(bytes.starts_with(b"PK\x03\x04"));
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    assert_eq!(zip.by_index(0).unwrap().name().unwrap(), "mimetype");
    assert!(zip.by_name("stack.xml").is_ok());
    assert!(zip.by_name("mergedimage.png").is_ok());

    photo(&["import", "reopened.json", "scene.ORA"]);
    let reopened = photo(&["inspect", "reopened.json"]);
    assert_eq!(reopened["revision"], 0);
    assert_eq!(reopened["layers"][1]["name"], "雪 & Paint");
    assert_eq!(reopened["layers"][1]["blend"], "screen");
    assert_eq!(reopened["layers"][1]["y"].as_f64(), Some(-1.0));
    assert_eq!(reopened["groups"][0]["name"], "Ink & snow");
    assert_eq!(reopened["groups"][0]["blend"], "normal");
    assert_eq!(
        raw(&["render", PROJECT, "-"]),
        raw(&["render", "reopened.json", "-"])
    );

    let mut process = workspace
        .workspace_command("photo", &["import", "piped.json", "-", "--format", "ora"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process.stdin.take().unwrap().write_all(&bytes).unwrap();
    let output = process.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(photo(&["inspect", "piped.json"]), reopened);

    photo(&[
        "import", "png.json", "back.png", "--format", "png", "--id", "base",
    ]);
    assert_eq!(photo(&["inspect", "png.json"])["layers"][0]["id"], "base");
    let svg = raw(&["export", "png.json", "-"]);
    assert_eq!(svg, raw(&["export", "png.json", "-", "--format", "svg"]));
    assert!(String::from_utf8(svg).unwrap().starts_with("<svg"));
    for args in [
        &["import", "bad.json", "scene.ORA", "--format", "png"][..],
        &["import", "bad.json", "back.png", "--format", "ora"],
        &["import", "bad.json", "scene.ORA", "--id", "ignored"],
        &["import", PROJECT, "scene.ORA"],
        &["export", PROJECT, "bad.svg", "--format", "ora"],
        &["export", PROJECT, "bad.ora", "--format", "svg"],
        &[
            "export", PROJECT, "bad.ora", "--format", "ora", "--format", "ora",
        ],
        &["export", PROJECT, "bad.ora", "--board", "main"],
        &["export", PROJECT, "bad.ora", "--range", "1"],
        &["export", PROJECT, "scene.ORA"],
    ] {
        fail(args);
    }
    for path in ["bad.json", "bad.ora", "bad.svg"] {
        assert!(!workspace.0.join(path).exists());
    }
    assert_eq!(fs::read(workspace.0.join("scene.ORA")).unwrap(), bytes);
    assert_eq!(
        fs::read(workspace.0.join(PROJECT)).unwrap(),
        original_project
    );

    workspace.ok(&["new", "vector.json", "--width", "8", "--height", "8"]);
    workspace.ok(&[
        "create",
        "vector.json",
        "rectangle",
        "mark",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "4",
        "--height",
        "4",
    ]);
    fail(&["export", "vector.json", "vector.ora"]);
    assert!(!workspace.0.join("vector.ora").exists());
}

#[test]
fn draw_gradient_flags_round_trip_editable_fills_and_preserve_solid_edits() {
    let workspace = Workspace::new();
    workspace.ok(&["new", PROJECT, "--width", "32", "--height", "20"]);
    for verb in ["create", "set"] {
        let describe = workspace.ok(&["describe", verb]);
        assert_eq!(
            describe["mutually_exclusive"],
            json!(["--fill", "--gradient"])
        );
        assert_eq!(describe["gradient"]["linear"]["kind"], "linear");
        assert_eq!(describe["gradient"]["radial"]["kind"], "radial");
        assert_eq!(describe["gradient"]["stops"]["maximum_count"], 64);
    }
    let linear = r##"{"kind":"linear","x1":0,"y1":0,"x2":1,"y2":0,"stops":[{"offset":0,"color":"#f02132"},{"offset":1,"color":"#1645ed","opacity":0.75}]}"##;
    let radial = r##"{"kind":"radial","cx":0.5,"cy":0.5,"r":0.5,"fx":0.5,"fy":0.5,"spread":"reflect","units":"objectBoundingBox","transform":[1,0,0,1,0,0],"stops":[{"offset":0,"color":"#eeee00"},{"offset":0.5,"color":"#33ffaa"},{"offset":0.5,"color":"#112233"},{"offset":1,"color":"#4511f2"}]}"##;
    let create_flags = [
        "create",
        PROJECT,
        "rectangle",
        "field",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "32",
        "--height",
        "20",
    ];
    let mut invalid = create_flags.to_vec();
    invalid.extend(["--fill", "#000", "--gradient", linear]);
    workspace.fails(&invalid);
    let mut create = create_flags.to_vec();
    create.extend(["--gradient", linear, "--if-revision", "0"]);
    assert_eq!(workspace.ok(&create)["revision"], 1);
    let shape = || workspace.ok(&["inspect", PROJECT, "field"]);
    assert_eq!(shape()["fill"], "#f02132");
    assert_eq!(shape()["gradient"]["kind"], "linear");
    assert_eq!(shape()["gradient"]["stops"][1]["opacity"], 0.75);
    let render = |project: &str| {
        let output = workspace.run(&["render", project, "-"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let first = render(PROJECT);
    let (_, _, rgba) = decode_rgba_png(&first);
    let left = &rgba[32 * 10 * 4 + 4..][..4];
    let right = &rgba[32 * 10 * 4 + 29 * 4..][..4];
    assert!(left[0] > left[2] && right[2] > right[0] && right[3] < left[3]);

    let file = workspace.0.join(PROJECT);
    let before = fs::read(&file).unwrap();
    for flags in [
        &["--gradient", "[}"][..],
        &["--gradient", "null"],
        &["--gradient", "[]"],
        &["--gradient", "{}"],
        &["--gradient", linear, "--fill", "none"],
        &["--gradient", linear, "--gradient", radial],
        &["--gradient", radial, "--if-revision", "0"],
    ] {
        let mut args = vec!["set", PROJECT, "field"];
        args.extend_from_slice(flags);
        workspace.fails(&args);
        assert_eq!(fs::read(&file).unwrap(), before);
    }
    let mut descending: Value = serde_json::from_str(linear).unwrap();
    descending["stops"][0]["offset"] = json!(0.9);
    descending["stops"][1]["offset"] = json!(0.5);
    let batch = json!([
        {"op":"set","id":"field","name":"would be changed"},
        {"op":"set","id":"field","gradient":descending},
    ])
    .to_string();
    workspace.fails(&["apply", PROJECT, &batch]);
    assert_eq!(fs::read(&file).unwrap(), before);

    workspace.workspace_ok(
        "photo",
        &[
            "set",
            PROJECT,
            "field",
            "--gradient",
            radial,
            "--if-revision",
            "1",
        ],
    );
    assert_eq!(shape()["fill"], "#eeee00");
    assert_eq!(shape()["gradient"]["kind"], "radial");
    assert_eq!(shape()["gradient"]["spread"], "reflect");
    assert_ne!(render(PROJECT), first);
    workspace.ok(&["export", PROJECT, "gradient.svg"]);
    let svg = fs::read_to_string(workspace.0.join("gradient.svg")).unwrap();
    let xml = roxmltree::Document::parse(&svg).unwrap();
    let gradient = xml
        .descendants()
        .find(|node| node.has_tag_name("radialGradient"))
        .unwrap();
    assert_eq!(gradient.attribute("spreadMethod"), Some("reflect"));
    assert_eq!(
        gradient
            .children()
            .filter(|node| node.has_tag_name("stop"))
            .count(),
        4
    );
    workspace.ok(&["import", "reopened.json", "gradient.svg"]);
    let reopened = workspace.ok(&["inspect", "reopened.json"]);
    assert_eq!(reopened["layers"][0]["gradient"]["kind"], "radial");
    assert_eq!(render("reopened.json"), render(PROJECT));

    workspace.ok(&[
        "set",
        PROJECT,
        "field",
        "--fill",
        "#102030",
        "--if-revision",
        "2",
    ]);
    assert_eq!(shape()["fill"], "#102030");
    assert!(shape().get("gradient").is_none());
    workspace.ok(&["undo", PROJECT, "--if-revision", "3"]);
    assert_eq!(shape()["gradient"]["kind"], "radial");
    workspace.ok(&["redo", PROJECT, "--if-revision", "4"]);
    assert!(shape().get("gradient").is_none());
}

#[test]
fn shared_stroke_style_flags_persist_replace_and_render_at_scale() {
    let workspace = Workspace::new();
    workspace.ok(&["new", PROJECT, "--width", "36", "--height", "24"]);
    for verb in ["create", "set"] {
        let info = workspace.ok(&["describe", verb]);
        assert!(
            info["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|option| option["name"] == "--stroke-style")
        );
        assert_eq!(
            info["stroke_style"]["dashes"]["maximum_normalized_count"],
            64
        );
        assert_eq!(info["stroke_style"]["miter_limit"]["default"], 4);
        assert_eq!(info["stroke_style"]["scaling"]["default"], "transform");
    }
    let dashed = r#"{"join":"bevel","dashes":[4,4],"miter_limit":2}"#;
    let create = [
        "create",
        PROJECT,
        "path",
        "line",
        "--x",
        "6",
        "--y",
        "10",
        "--width",
        "24",
        "--height",
        "1",
        "--d",
        "M 0 0.5 L 24 0.5",
        "--fill",
        "none",
        "--stroke",
        "#1658ad",
        "--stroke-width",
        "4",
        "--stroke-style",
        dashed,
        "--if-revision",
        "0",
    ];
    assert_eq!(workspace.ok(&create)["revision"], 1);
    let inspect = || workspace.ok(&["inspect", PROJECT, "line"]);
    let style = inspect()["stroke_style"].clone();
    assert_eq!(style["join"], "bevel");
    assert_eq!(style["miter_limit"].as_f64(), Some(2.0));
    assert_eq!(
        style["dashes"]
            .as_array()
            .unwrap()
            .iter()
            .map(Value::as_f64)
            .collect::<Vec<_>>(),
        [Some(4.0), Some(4.0)],
    );
    assert!(style.get("cap").is_none());
    let render = |scale: &str| {
        let output = workspace.run(&["render", PROJECT, "-", "--scale", scale]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout)
    };
    let x_alpha =
        |(width, _, data): &(u32, u32, Vec<u8>), x, y| data[(y * *width as usize + x) * 4 + 3];
    let native = render("1");
    let scaled = render("2");
    assert_eq!((scaled.0, scaled.1), (72, 48));
    for (x, expected) in [(7, 255), (12, 0), (15, 255)] {
        assert_eq!(x_alpha(&native, x, 10), expected);
        assert_eq!(x_alpha(&scaled, x * 2, 20), expected);
    }

    let file = workspace.0.join(PROJECT);
    let before = fs::read(&file).unwrap();
    let overlong = json!({"dashes":vec![1;33]}).to_string();
    for invalid in [
        "[",
        "[]",
        "null",
        r#"{"cap":"sharp"}"#,
        r#"{"join":"point"}"#,
        r#"{"miter_limit":0.999}"#,
        r#"{"dash_offset":1e999}"#,
        r#"{"dashes":[3,-1]}"#,
        r#"{"dashes":[0,0,0]}"#,
        &overlong,
    ] {
        workspace.fails(&["set", PROJECT, "line", "--stroke-style", invalid]);
        assert_eq!(fs::read(&file).unwrap(), before);
    }
    workspace.fails(&[
        "set",
        PROJECT,
        "line",
        "--stroke-style",
        "{}",
        "--if-revision",
        "0",
    ]);
    let batch = r#"[{"op":"set","id":"line","name":"must rollback"},{"op":"set","id":"line","stroke_style":{"dashes":[0]}}]"#;
    workspace.fails(&["apply", PROJECT, batch]);
    assert_eq!(fs::read(&file).unwrap(), before);

    workspace.workspace_ok(
        "photo",
        &[
            "set",
            PROJECT,
            "line",
            "--stroke-style",
            r#"{"cap":"square","dash_offset":-2}"#,
            "--if-revision",
            "1",
        ],
    );
    let style = inspect()["stroke_style"].clone();
    assert_eq!(style["cap"], "square");
    assert_eq!(style["dash_offset"].as_f64(), Some(-2.0));
    assert!(style.get("dashes").is_none());
    assert!(style.get("join").is_none());
    assert!(style.get("miter_limit").is_none());
    let replacement = render("1");
    assert_eq!(x_alpha(&replacement, 4, 10), 255);
    assert_eq!(x_alpha(&replacement, 12, 10), 255);
    workspace.ok(&[
        "set",
        PROJECT,
        "line",
        "--stroke-style",
        "{}",
        "--if-revision",
        "2",
    ]);
    assert!(inspect().get("stroke_style").is_none());
    assert_eq!(x_alpha(&render("1"), 4, 10), 0);
    workspace.ok(&["undo", PROJECT, "--if-revision", "3"]);
    assert_eq!(render("1"), replacement);
    workspace.ok(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(render("2"), scaled);
    workspace.ok(&["redo", PROJECT, "--if-revision", "5"]);
    assert_eq!(render("1"), replacement);
}

#[test]
fn video_transform_keys_sample_independently_and_compose_with_base_matrix() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let fail = |args: &[&str]| workspace.workspace_fails("video", args);
    let describe = video(&["describe", "set-key"]);
    for flag in [
        "--rotation",
        "--scale-x",
        "--scale-y",
        "--anchor-x",
        "--anchor-y",
    ] {
        assert!(
            describe["key_properties"]
                .as_array()
                .unwrap()
                .contains(&json!(flag))
        );
    }
    let remove = video(&["describe", "remove-key"]);
    let spellings = remove["options"][1]["values"].as_array().unwrap();
    assert!(spellings.contains(&json!("scale-x")) && spellings.contains(&json!("scale_x")));
    video(&["new", PROJECT, "--width", "144", "--height", "96"]);
    video(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"badge","kind":"rectangle","x":20,"y":22,"width":16,"height":10,"fill":"#d91864"},
        {"op":"transform","id":"badge","matrix":[2,0,0,1,4,3]},
        {"op":"set_timeline","fps":12,"frames":8}
    ]"##,
    ]);
    workspace.ok(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "1",
        "--rotation",
        "350",
        "--if-revision",
        "1",
    ]);
    video(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "5",
        "--rotation",
        "550",
        "--if-revision",
        "2",
    ]);
    let sample = |frame: &str| video(&["sample", PROJECT, "--frame", frame]);
    let render = |frame: Option<&str>| {
        let output = match frame {
            Some(frame) => {
                workspace.workspace_command("video", &["render", PROJECT, "-", "--frame", frame])
            }
            None => workspace.workspace_command("video", &["render", PROJECT, "-"]),
        }
        .output()
        .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let bounds = |bytes: &[u8]| {
        let (width, _, rendered) = decode_rgba_png(bytes);
        let inspected = rendered
            .chunks_exact(4)
            .enumerate()
            .filter(|(_, pixel)| pixel[3] == 255)
            .map(|(index, _)| (index % width as usize, index / width as usize));
        inspected.fold(
            [usize::MAX, usize::MAX, 0, 0],
            |[left, top, right, bottom], (x, y)| {
                [left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)]
            },
        )
    };
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    let base = video(&["inspect", PROJECT]);
    assert!(base["layers"][0].get("motion").is_none());
    let middle = sample("3");
    assert_eq!(middle["revision"], 3);
    assert_eq!(middle["frame"], 3);
    assert_eq!(
        middle["layers"][0]["keyframes"],
        base["layers"][0]["keyframes"]
    );
    let motion = &middle["layers"][0]["motion"];
    for (field, value) in [
        ("rotation", 450.0),
        ("scale_x", 1.0),
        ("scale_y", 1.0),
        ("anchor_x", 8.0),
        ("anchor_y", 5.0),
    ] {
        assert_eq!(motion[field].as_f64(), Some(value));
    }
    assert_eq!(
        sample("0")["layers"][0]["motion"]["rotation"].as_f64(),
        Some(350.0)
    );
    assert_eq!(
        sample("7")["layers"][0]["motion"]["rotation"].as_f64(),
        Some(550.0)
    );
    assert_eq!(bounds(&render(None)), [44, 25, 76, 35]);
    assert_eq!(bounds(&render(Some("3"))), [50, 22, 70, 38]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);

    video(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "1",
        "--anchor-x",
        "2",
        "--scale-y",
        "-1",
        "--if-revision",
        "3",
    ]);
    video(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "5",
        "--anchor-x",
        "6",
        "--anchor-y",
        "3",
        "--if-revision",
        "4",
    ]);
    let motion = sample("3")["layers"][0]["motion"].clone();
    for (field, value) in [
        ("rotation", 450.0),
        ("scale_y", -1.0),
        ("anchor_x", 4.0),
        ("anchor_y", 3.0),
    ] {
        assert_eq!(motion[field].as_f64(), Some(value));
    }
    video(&[
        "remove-key",
        PROJECT,
        "badge",
        "--frame",
        "5",
        "--property",
        "anchor-x",
        "--if-revision",
        "5",
    ]);
    assert_eq!(
        sample("3")["layers"][0]["motion"]["anchor_x"].as_f64(),
        Some(2.0)
    );
    video(&[
        "remove-key",
        PROJECT,
        "badge",
        "--frame",
        "5",
        "--property",
        "anchor_y",
        "--if-revision",
        "6",
    ]);
    assert_eq!(
        sample("3")["layers"][0]["motion"]["anchor_y"].as_f64(),
        Some(5.0)
    );
    assert_eq!(
        sample("3")["layers"][0]["motion"]["rotation"].as_f64(),
        Some(450.0)
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for args in [
        &[
            "set-key",
            PROJECT,
            "badge",
            "--frame",
            "5",
            "--scale-x",
            "NaN",
        ][..],
        &[
            "set-key",
            PROJECT,
            "badge",
            "--frame",
            "5",
            "--anchor-y",
            "1e999",
        ],
        &[
            "set-key",
            PROJECT,
            "badge",
            "--frame",
            "5",
            "--rotation",
            "200",
            "--if-revision",
            "5",
        ],
        &[
            "set-key",
            PROJECT,
            "badge",
            "--frame",
            "8",
            "--rotation",
            "200",
        ],
        &[
            "set-key",
            PROJECT,
            "badge",
            "--frame",
            "5",
            "--rotation",
            "1",
            "--rotation",
            "2",
        ],
        &[
            "remove-key",
            PROJECT,
            "badge",
            "--frame",
            "1",
            "--property",
            "scale-z",
        ],
        &["sample", PROJECT, "--frame", "8"],
    ] {
        fail(args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}

#[test]
fn video_easing_edits_target_sparse_channels_and_preserve_key_history() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let fail = |args: &[&str]| workspace.workspace_fails("video", args);
    let help = video(&["describe", "set-key"]);
    assert_eq!(help["mutually_exclusive"], json!(["--ease", "--easing"]));
    assert_eq!(
        help["easing"]["presets"],
        json!(["linear", "hold", "ease-in", "ease-out", "ease-in-out"])
    );
    assert!(
        help["easing"]["channels"]
            .as_array()
            .unwrap()
            .contains(&json!("anchor_y"))
    );
    video(&["new", PROJECT, "--width", "144", "--height", "96"]);
    video(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"badge","kind":"rectangle","x":4,"y":3,"width":16,"height":12,"fill":"#d91864"},
        {"op":"set_timeline","fps":12,"frames":10},
        {"op":"set_key","id":"badge","frame":4,"y":21},
        {"op":"set_key","id":"badge","frame":8,"x":84,"rotation":180}
    ]"##,
    ]);
    workspace.ok(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "0",
        "--x",
        "20",
        "--rotation",
        "0",
        "--ease",
        "hold",
        "--if-revision",
        "1",
    ]);
    let sample = |frame| video(&["sample", PROJECT, "--frame", frame]);
    let x = |frame| sample(frame)["layers"][0]["x"].as_f64().unwrap();
    let easing = || video(&["inspect", PROJECT, "badge"])["keyframes"][0]["easing"].clone();
    assert_eq!(easing(), json!({"x":"hold","rotation":"hold"}));
    assert_eq!(x("4"), 20.0);
    assert_eq!(x("8"), 84.0);
    assert_eq!(sample("4")["layers"][0]["y"].as_f64(), Some(21.0));

    video(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "0",
        "--easing",
        r#"{"x":[0,0,1,0]}"#,
        "--if-revision",
        "2",
    ]);
    let key = easing();
    assert_eq!(
        key["x"]
            .as_array()
            .unwrap()
            .iter()
            .map(Value::as_f64)
            .collect::<Vec<_>>(),
        [Some(0.0), Some(0.0), Some(1.0), Some(0.0)]
    );
    assert_eq!(key["rotation"], "hold");
    assert!((x("4") - 28.0).abs() < 1e-8);
    assert_eq!(
        sample("4")["layers"][0]["motion"]["rotation"].as_f64(),
        Some(0.0)
    );

    video(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "0",
        "--x",
        "12",
        "--if-revision",
        "3",
    ]);
    assert_eq!(easing(), key);
    assert!((x("4") - 21.0).abs() < 1e-8);
    video(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "0",
        "--rotation",
        "0",
        "--ease",
        "[0,0,1,0]",
        "--if-revision",
        "4",
    ]);
    assert_eq!(easing()["rotation"], key["x"]);
    assert!(
        (sample("4")["layers"][0]["motion"]["rotation"]
            .as_f64()
            .unwrap()
            - 22.5)
            .abs()
            < 1e-8
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for flags in [
        &["--ease", "hold"][..],
        &[
            "--ease",
            "hold",
            "--easing",
            r#"{"x":"linear"}"#,
            "--x",
            "3",
        ],
        &["--ease", "bad", "--x", "3"],
        &["--ease", "[0,0,1]", "--x", "3"],
        &["--ease", "[0,2,1,1]", "--x", "3"],
        &["--easing", "[]"],
        &["--easing", r#"{"y":"hold"}"#],
        &["--easing", r#"{"anchor-z":"hold"}"#],
        &["--easing", r#"{"x":null}"#],
        &["--easing", r#"{"x":"linear"}"#, "--if-revision", "4"],
    ] {
        let mut args = vec!["set-key", PROJECT, "badge", "--frame", "0"];
        args.extend_from_slice(flags);
        fail(&args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    let batch = r#"[{"op":"set_key","id":"badge","frame":0,"easing":{"x":"linear"}},{"op":"set_key","id":"badge","frame":4,"easing":{"rotation":"hold"}}]"#;
    fail(&["apply", PROJECT, batch]);
    assert_eq!(fs::read(&path).unwrap(), before);

    video(&[
        "set-key",
        PROJECT,
        "badge",
        "--frame",
        "0",
        "--easing",
        r#"{"x":"linear"}"#,
        "--if-revision",
        "5",
    ]);
    assert!(easing().get("x").is_none());
    assert_eq!(x("4"), 48.0);
    video(&[
        "remove-key",
        PROJECT,
        "badge",
        "--frame",
        "0",
        "--property",
        "rotation",
        "--if-revision",
        "6",
    ]);
    assert!(
        video(&["inspect", PROJECT, "badge"])["keyframes"][0]
            .get("easing")
            .is_none()
    );
    video(&["undo", PROJECT, "--if-revision", "7"]);
    assert_eq!(easing()["rotation"], key["x"]);
    video(&["undo", PROJECT, "--if-revision", "8"]);
    assert!((x("4") - 21.0).abs() < 1e-8);
}

#[test]
fn audio_and_video_bounce_wav_depths_preserve_legacy_defaults_and_float_overs() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    for namespace in ["audio", "video"] {
        let describe = workspace.workspace_ok(namespace, &["describe", "bounce"]);
        assert_eq!(describe["options"][2]["values"], json!(["16", "24", "32f"]));
        let limits = &describe["limits"]["maximum_output_sample_frames_by_bit_depth"];
        assert_eq!(limits["16"], liris::WavDepth::Pcm16.max_frames());
        assert_eq!(limits["24"], liris::WavDepth::Pcm24.max_frames());
        assert_eq!(limits["32f"], liris::WavDepth::Float32.max_frames());
    }
    fs::write(
        workspace.0.join("fixed.wav"),
        support::depth_wav("24", [0.25, -0.25]),
    )
    .unwrap();
    fs::write(
        workspace.0.join("float.wav"),
        support::depth_wav("32f", [1.25, -1.25]),
    )
    .unwrap();
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "3"]);
    audio(&[
        "place",
        PROJECT,
        "fixed",
        "fixed.wav",
        "--start",
        "0",
        "--if-revision",
        "1",
    ]);
    audio(&[
        "place",
        PROJECT,
        "float",
        "float.wav",
        "--start",
        "0",
        "--if-revision",
        "2",
    ]);
    assert_eq!(audio(&["inspect", PROJECT, "fixed"])["bit_depth"], "24");
    assert_eq!(audio(&["inspect", PROJECT, "float"])["bit_depth"], "32f");
    audio(&["import", "standalone.json", "float.wav"]);
    assert_eq!(
        audio(&["inspect", "standalone.json", "clip-1"])["bit_depth"],
        "32f"
    );
    let mix = |namespace: &str, flags: &[&str]| {
        let output = workspace
            .workspace_command(namespace, &["bounce", PROJECT, "-"])
            .args(flags)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let default = mix("audio", &[]);
    assert_eq!(default, mix("audio", &["--bit-depth", "16"]));
    let legacy = audio(&["bounce", PROJECT, "legacy.wav"]);
    assert_eq!(
        legacy,
        json!({"revision":3,"output":"legacy.wav","bytes":default.len()})
    );
    let profile = support::decode_depth_wav(&default);
    assert_eq!(
        (
            profile.format,
            profile.bits,
            profile.frames,
            profile.fact_frames
        ),
        (1, 16, 32, None)
    );
    assert_eq!(&profile.samples[..4], b"\xff\x7f\x00\x80");

    let pcm24 = mix("audio", &["--bit-depth", "24"]);
    let fixed = support::decode_depth_wav(&pcm24);
    assert_eq!(
        (fixed.format, fixed.bits, fixed.frames, fixed.fact_frames),
        (1, 24, 32, None)
    );
    assert_eq!(&fixed.samples[..6], b"\xff\xff\x7f\x00\x00\x80");
    let float = mix("audio", &["--bit-depth", "32f"]);
    let profile = support::decode_depth_wav(&float);
    assert_eq!(
        (
            profile.format,
            profile.bits,
            profile.frames,
            profile.fact_frames
        ),
        (3, 32, 32, Some(32))
    );
    let floats: Vec<_> = profile
        .samples
        .chunks_exact(4)
        .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
        .collect();
    assert_eq!(floats, [1.5, -1.5].repeat(32));
    let exported = audio(&["bounce", PROJECT, "over.wav", "--bit-depth", "32f"]);
    assert_eq!(exported["bit_depth"], "32f");
    assert_eq!(fs::read(workspace.0.join("over.wav")).unwrap(), float);

    let video_frame = mix("video", &["--from", "0", "--to", "0", "--bit-depth", "24"]);
    assert_eq!(
        video_frame,
        mix(
            "audio",
            &["--start", "0", "--end", "4000", "--bit-depth", "24"]
        )
    );
    let profile = support::decode_depth_wav(&video_frame);
    assert_eq!(profile.frames, 4000);
    assert!(profile.samples[32 * 6..].iter().all(|&byte| byte == 0));
    let video_file = video(&[
        "bounce",
        PROJECT,
        "frame.wav",
        "--from",
        "0",
        "--to",
        "0",
        "--bit-depth",
        "24",
    ]);
    assert_eq!(video_file["bit_depth"], "24");
    assert_eq!(video_file["end"], 4000);

    let limit = (liris::WavDepth::Float32.max_frames() + 1).to_string();
    for flags in [
        &["--bit-depth", "32"][..],
        &["--bit-depth", "float"],
        &["--bit-depth"],
        &["--bit-depth", "24", "--bit-depth", "32f"],
        &["--bit-depth", "32f", "--end", &limit],
    ] {
        let mut args = vec!["bounce", PROJECT, "invalid.wav"];
        args.extend_from_slice(flags);
        workspace.workspace_fails("audio", &args);
        assert!(!workspace.0.join("invalid.wav").exists());
    }
    workspace.workspace_fails(
        "audio",
        &["bounce", PROJECT, "over.wav", "--bit-depth", "24"],
    );
    assert_eq!(fs::read(workspace.0.join("over.wav")).unwrap(), float);
}

#[test]
fn docs_inline_scalar_ranges_preserve_marks_through_text_edits_and_docx() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let fail = |args: &[&str]| workspace.workspace_fails("docs", args);
    let describe = docs(&["describe", "format-text"]);
    assert_eq!(
        describe["inline_formatting"]["marks"],
        json!(["bold", "italic", "underline", "strike"])
    );
    assert_eq!(
        describe["inline_formatting"]["maximum_runs_per_paragraph"],
        2048
    );
    assert_eq!(
        describe["inline_formatting"]["maximum_runs_per_document"],
        16384
    );
    assert_eq!(describe["options"][0]["name"], "--start");
    assert_eq!(
        docs(&["help"])["commands"]["format-text"],
        describe["syntax"]
    );

    docs(&["new", PROJECT]);
    docs(&[
        "add-paragraph",
        PROJECT,
        "title",
        "--text",
        "A🏔éZ",
        "--style",
        "heading-1",
        "--runs",
        r#"[{"start":1,"end":2,"bold":true,"underline":false},{"start":2,"end":3,"bold":true,"underline":false}]"#,
        "--if-revision",
        "0",
    ]);
    let inspect = || docs(&["inspect", PROJECT, "title"]);
    assert_eq!(
        inspect()["runs"],
        json!([{"start":1,"end":3,"bold":true,"underline":false}])
    );

    docs(&[
        "format-text",
        PROJECT,
        "title",
        "--start",
        "2",
        "--end",
        "4",
        "--italic",
        "true",
        "--if-revision",
        "1",
    ]);
    assert_eq!(
        inspect()["runs"],
        json!([
            {"start":1,"end":2,"bold":true,"underline":false},
            {"start":2,"end":3,"bold":true,"underline":false,"italic":true},
            {"start":3,"end":4,"italic":true}
        ])
    );
    docs(&[
        "set-paragraph",
        PROJECT,
        "title",
        "--text",
        "A🏔téZ",
        "--if-revision",
        "2",
    ]);
    let inherited = inspect();
    assert_eq!(
        inherited["runs"],
        json!([
            {"start":1,"end":3,"bold":true,"underline":false},
            {"start":3,"end":4,"bold":true,"underline":false,"italic":true},
            {"start":4,"end":5,"italic":true}
        ])
    );
    docs(&[
        "format-text",
        PROJECT,
        "title",
        "--start",
        "2",
        "--end",
        "4",
        "--clear",
        "true",
        "--if-revision",
        "3",
    ]);
    let cleared = inspect();
    assert_eq!(
        cleared["runs"],
        json!([
            {"start":1,"end":2,"bold":true,"underline":false},
            {"start":4,"end":5,"italic":true}
        ])
    );
    assert_eq!(cleared["style"], "heading-1");

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for flags in [
        &["--start", "0", "--end", "1", "--clear", "false"][..],
        &[
            "--start", "0", "--end", "1", "--clear", "true", "--strike", "false",
        ],
        &["--start", "0", "--end", "1"],
        &["--start", "0", "--end", "6", "--bold", "true"],
        &["--start", "+0", "--end", "1", "--bold", "true"],
        &["--start", "2", "--end", "2", "--bold", "true"],
        &[
            "--start",
            "0",
            "--end",
            "1",
            "--italic",
            "true",
            "--if-revision",
            "3",
        ],
    ] {
        let mut args = vec!["format-text", PROJECT, "title"];
        args.extend_from_slice(flags);
        fail(&args);
    }
    for invalid in [
        "null",
        "{}",
        "[",
        r#"[{"start":0,"end":2}]"#,
        r#"[{"start":0,"end":2,"italic":true},{"start":1,"end":3,"bold":true}]"#,
        r#"[{"start":0,"end":2,"emphasis":true}]"#,
    ] {
        fail(&["set-paragraph", PROJECT, "title", "--runs", invalid]);
    }
    fail(&[
        "apply",
        PROJECT,
        r#"[{"op":"format_text","id":"title","start":0,"end":1,"strike":false},{"op":"format_text","id":"title","start":0,"end":6,"bold":true}]"#,
    ]);
    assert_eq!(fs::read(&path).unwrap(), before);

    let export = |format| {
        let result = workspace
            .workspace_command("docs", &["export", PROJECT, "-", "--format", format])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    assert_eq!(export("txt"), "A🏔téZ".as_bytes());
    assert_eq!(export("md"), "# A🏔téZ\n".as_bytes());
    fs::write(workspace.0.join("marked.docx"), export("docx")).unwrap();
    docs(&["import", "reopen.json", "marked.docx"]);
    let reopened = docs(&["inspect", "reopen.json", "p-1"]);
    assert_eq!(reopened["text"], cleared["text"]);
    assert_eq!(reopened["style"], cleared["style"]);
    assert_eq!(reopened["runs"], cleared["runs"]);
    docs(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(inspect(), inherited);
    docs(&["redo", PROJECT, "--if-revision", "5"]);
    assert_eq!(inspect(), cleared);
    docs(&[
        "set-paragraph",
        PROJECT,
        "title",
        "--runs",
        r#"[{"start":0,"end":1,"strike":false}]"#,
        "--if-revision",
        "6",
    ]);
    assert_eq!(
        inspect()["runs"],
        json!([{"start":0,"end":1,"strike":false}])
    );
    docs(&[
        "set-paragraph",
        PROJECT,
        "title",
        "--runs",
        "[]",
        "--if-revision",
        "7",
    ]);
    assert!(inspect().get("runs").is_none());
}

#[test]
fn gif_cli_exports_one_frame_per_key_with_range_relative_delays_and_loop_counts() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    for namespace in ["draw", "video", "vector"] {
        let render = workspace.workspace_ok(namespace, &["describe", "render"]);
        assert_eq!(render["animation_limits"]["maximum_gif_playback_fps"], 50.0);
        assert_eq!(render["animation_limits"]["maximum_gif_plays"], 65_536);
        assert_eq!(
            render["animation_limits"]["maximum_gif_bytes"],
            32 * 1024 * 1024
        );
        assert!(render["options"].as_array().unwrap().iter().any(|option| {
            option["name"] == "--format"
                && option["values"].as_array().unwrap().contains(&json!("gif"))
        }));
    }
    video(&["new", PROJECT, "--width", "32", "--height", "16"]);
    video(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"badge","kind":"rectangle","x":2,"y":4,"width":6,"height":5,"fill":"#ff6535"},
        {"op":"set_timeline","fps":29.97,"frames":20},
        {"op":"set_key","id":"badge","frame":0,"opacity":0.51,"easing":{"opacity":"hold"}},
        {"op":"set_key","id":"badge","frame":7,"opacity":0.49,"easing":{"opacity":"hold"}},
        {"op":"set_key","id":"badge","frame":8,"opacity":0.51}
    ]"##,
    ]);
    let project = workspace.0.join(PROJECT);
    let before = fs::read(&project).unwrap();
    let options = [
        "--format", "gif", "--from", "6", "--to", "10", "--scale", "2", "--board", "main",
    ];
    let mut args = vec!["render", PROJECT, "preview.gif", "--loop", "3"];
    args.extend(options);
    let report = video(&args);
    let file = workspace.0.join("preview.gif");
    let bytes = fs::read(&file).unwrap();
    assert_eq!(report["format"], "gif");
    assert_eq!(report["board"], "main");
    assert_eq!(report["from"], 6);
    assert_eq!(report["to"], 10);
    assert_eq!(report["frames"], 5);
    assert_eq!(report["loop"], 3);
    assert_eq!(report["bytes"], bytes.len());

    let raw = |flags: &[&str]| {
        let output = workspace
            .workspace_command("draw", &["render", PROJECT, "-"])
            .args(options)
            .args(flags)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    assert_eq!(raw(&["--loop", "3"]), bytes);
    let (repeat, frames) = support::read_gif(&bytes);
    assert_eq!(repeat, gif::Repeat::Finite(2));
    assert_eq!(frames.len(), 5);
    for (index, (frame, delay)) in frames.iter().zip([3, 4, 3, 3, 4]).enumerate() {
        assert_eq!(frame.size, (64, 32));
        assert_eq!(frame.delay, delay);
        let alpha = frame.pixels[(10 * 64 + 6) * 4 + 3];
        assert_eq!(alpha, if index == 1 { 0 } else { 255 });
        assert_eq!(frame.pixels[3], 0);
    }
    assert_eq!(support::read_gif(&raw(&[])).0, gif::Repeat::Infinite);
    let once = raw(&["--loop", "1"]);
    assert_eq!(support::read_gif(&once).0, gif::Repeat::Finite(0));
    assert!(!once.windows(11).any(|bytes| bytes == b"NETSCAPE2.0"));
    assert_eq!(
        support::read_gif(&raw(&["--loop", "65536"])).0,
        gif::Repeat::Finite(u16::MAX)
    );
    let (_, opaque) = support::read_gif(&raw(&["--background", "#152b75"]));
    assert_eq!(&opaque[0].pixels[..4], &[0x15, 0x2b, 0x75, 255]);
    assert!(
        opaque
            .iter()
            .all(|frame| frame.pixels.chunks_exact(4).all(|pixel| pixel[3] == 255))
    );

    let fail = |args: &[&str]| workspace.workspace_fails("video", args);
    fail(&["render", PROJECT, "preview.gif", "--format", "gif"]);
    assert_eq!(fs::read(&file).unwrap(), bytes);
    for flags in [
        &["--loop", "65537"][..],
        &["--loop", "-1"],
        &["--loop", "1", "--loop", "2"],
        &["--frame", "3"],
        &["--from", "7", "--to", "6"],
        &["--to", "20"],
    ] {
        let mut args = vec!["render", PROJECT, "invalid.gif", "--format", "gif"];
        args.extend_from_slice(flags);
        fail(&args);
        assert!(!workspace.0.join("invalid.gif").exists());
    }
    assert_eq!(fs::read(&project).unwrap(), before);
    video(&["set-timeline", PROJECT, "--fps", "100.01", "--frames", "20"]);
    let faster = video(&[
        "render",
        PROJECT,
        "fast-timeline.gif",
        "--format",
        "gif",
        "--from",
        "6",
        "--to",
        "10",
    ]);
    assert_eq!(faster["fps"], 50.0);
    assert_eq!(faster["frames"], 5);
    let (_, frames) = support::read_gif(&fs::read(workspace.0.join("fast-timeline.gif")).unwrap());
    assert_eq!(frames.len(), 5);
    assert!(frames.iter().all(|frame| frame.delay == 2));
}

#[test]
fn webp_animation_preserves_rgba_holds_range_direction_and_loops() {
    use image_webp::{LoopCount, WebPDecoder};
    use std::{io::Cursor, num::NonZeroU16};

    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    for namespace in ["draw", "video", "vector"] {
        let describe = workspace.workspace_ok(namespace, &["describe", "render"]);
        assert_eq!(describe["animation_limits"]["maximum_webp_plays"], 65535);
        assert!(
            describe["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|option| {
                    option["name"] == "--format"
                        && option["values"]
                            .as_array()
                            .unwrap()
                            .contains(&json!("webp"))
                })
        );
    }
    video(&["new", PROJECT, "--width", "73", "--height", "51"]);
    video(&[
        "apply",
        PROJECT,
        r##"[
          {"op":"set_timeline","fps":29.97,"frames":7},
          {"op":"create","id":"red","kind":"rectangle","x":3,"y":4,"width":20,"height":13,"fill":"#db325c","opacity":0.5},
          {"op":"set_span","id":"red","start":0,"end":2},
          {"op":"create","id":"blue","kind":"ellipse","x":29,"y":9,"width":17,"height":15,"fill":"#268aca"},
          {"op":"set_span","id":"blue","start":2,"end":4},
          {"op":"create","id":"gold","kind":"rectangle","x":45,"y":32,"width":20,"height":13,"fill":"#c08533"},
          {"op":"set_span","id":"gold","start":5,"end":7}
        ]"##,
    ]);
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    let report = video(&[
        "render",
        PROJECT,
        "clip.webp",
        "--loop",
        "65535",
        "--if-revision",
        "1",
    ]);
    let bytes = fs::read(workspace.0.join("clip.webp")).unwrap();
    assert_eq!(report["format"], "webp");
    assert_eq!(report["direction"], "forward");
    assert_eq!(report["frames"], 7);
    assert_eq!(report["stored_frames"], 4);
    assert_eq!(report["duration_ms"], 234);
    assert_eq!(report["bytes"], bytes.len());

    let raw = |flags: &[&str]| {
        let output = workspace
            .command(&["render", PROJECT, "-", "--format", "webp"])
            .args(flags)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let png = |frame: &str| {
        let output = workspace.run(&["render", PROJECT, "-", "--frame", frame]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout).2
    };
    let red = png("0");
    let blue = png("2");
    let blank = png("4");
    let gold = png("5");
    assert!(blank.iter().all(|channel| *channel == 0));
    assert!(
        red.chunks_exact(4)
            .any(|pixel| (120..=135).contains(&pixel[3]))
    );
    let verify = |bytes: &[u8], plays, frames: &[(u32, &[u8])]| {
        let mut decoder = WebPDecoder::new(Cursor::new(bytes)).unwrap();
        assert_eq!(decoder.dimensions(), (73, 51));
        assert!(decoder.is_animated());
        assert!(decoder.has_alpha());
        assert!(!decoder.is_lossy());
        assert_eq!(decoder.num_frames() as usize, frames.len());
        assert_eq!(decoder.loop_count(), plays);
        assert_eq!(
            decoder.loop_duration(),
            frames
                .iter()
                .map(|(delay, _)| u64::from(*delay))
                .sum::<u64>()
        );
        let mut pixels = vec![0; 73 * 51 * 4];
        for (delay, expected) in frames {
            assert_eq!(decoder.read_frame(&mut pixels).unwrap(), *delay);
            assert_eq!(&pixels, expected);
        }
    };
    assert_eq!(raw(&["--loop", "65535"]), bytes);
    verify(
        &bytes,
        LoopCount::Times(NonZeroU16::new(65535).unwrap()),
        &[(67, &red), (66, &blue), (34, &blank), (67, &gold)],
    );
    verify(
        &raw(&["--from", "1", "--to", "4", "--direction", "reverse"]),
        LoopCount::Forever,
        &[(33, &blank), (67, &blue), (33, &red)],
    );
    verify(
        &raw(&["--from", "1", "--to", "4", "--direction", "ping-pong"]),
        LoopCount::Forever,
        &[(33, &red), (67, &blue), (33, &blank), (67, &blue)],
    );
    verify(
        &raw(&["--from", "4", "--to", "4", "--direction", "ping-pong"]),
        LoopCount::Forever,
        &[(33, &blank)],
    );

    let bytes = raw(&["--background", "#152b75", "--scale", "2"]);
    let mut opaque = WebPDecoder::new(Cursor::new(&bytes)).unwrap();
    assert!(!opaque.has_alpha());
    assert_eq!(opaque.dimensions(), (146, 102));
    let mut first = vec![0; opaque.output_buffer_size().unwrap()];
    assert_eq!(opaque.read_frame(&mut first).unwrap(), 67);
    assert_eq!(&first[..3], &[0x15, 0x2b, 0x75]);

    workspace.fails(&["render", PROJECT, "clip.webp"]);
    for args in [
        &["--loop", "65536"][..],
        &["--direction", "backwards"],
        &["--direction", "reverse", "--direction", "forward"],
        &["--frame", "3"],
        &["--from", "4", "--to", "3"],
        &["--to", "7"],
        &["--if-revision", "0"],
    ] {
        let mut command = vec!["render", PROJECT, "invalid.webp"];
        command.extend_from_slice(args);
        workspace.fails(&command);
        assert!(!workspace.0.join("invalid.webp").exists());
    }
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
}

#[test]
fn canvas_and_draw_arrange_world_bounds_with_history_and_guards() {
    let workspace = Workspace::new();
    workspace.create_project();
    let original = serde_json::json!([
        {"op":"create","id":"a","kind":"rectangle","x":0,"y":0,"width":10,"height":10},
        {"op":"create","id":"b","kind":"rectangle","x":20,"y":10,"width":20,"height":10},
        {"op":"create","id":"c","kind":"rectangle","x":70,"y":20,"width":10,"height":10},
        {"op":"create","id":"child","kind":"rectangle","x":5,"y":8,"width":2,"height":3},
        {"op":"create","id":"sibling","kind":"rectangle","x":10,"y":12,"width":2,"height":3},
        {"op":"group","id":"parent","members":["child","sibling"]},
        {"op":"transform","id":"parent","matrix":[0,2,-2,0,50,10]},
        {"op":"add_board","id":"card","name":"Card","x":4.5,"y":7.25,"width":100,"height":50},
        {"op":"select","id":"child"}
    ]);
    workspace.ok(&["apply", PROJECT, &original.to_string()]);
    for namespace in ["draw", "canvas", "vector"] {
        let help = workspace.workspace_ok(namespace, &["help"]);
        let align = workspace.workspace_ok(namespace, &["align", "--help"]);
        let distribute = workspace.workspace_ok(namespace, &["describe", "distribute"]);
        assert_eq!(help["commands"]["align"], align["syntax"]);
        assert_eq!(help["commands"]["distribute"], distribute["syntax"]);
        assert_eq!(align["minimum_items"]["board"], 1);
        assert_eq!(distribute["batch_example"][0]["horizontal"], "gap");
        assert!(
            workspace.workspace_ok(namespace, &["describe", "apply"])["operations"]
                .as_array()
                .unwrap()
                .contains(&Value::from("align"))
        );
    }

    let bounds = |id| workspace.ok(&["bounds", PROJECT, id]);
    assert_bounds(&bounds("child"), "child", 1, [28.0, 20.0, 6.0, 4.0]);
    assert_eq!(
        workspace.workspace_ok(
            "canvas",
            &[
                "align",
                PROJECT,
                "@selection",
                "--horizontal",
                "left",
                "--vertical",
                "bottom",
                "--board",
                "card",
                "--if-revision",
                "1"
            ]
        ),
        serde_json::json!({"action":"align","revision":2})
    );
    assert_bounds(&bounds("child"), "child", 2, [4.5, 53.25, 6.0, 4.0]);
    assert_bounds(&bounds("sibling"), "sibling", 2, [20.0, 30.0, 6.0, 4.0]);

    workspace.ok(&[
        "distribute",
        PROJECT,
        "c",
        "b",
        "a",
        "--horizontal",
        "gap",
        "--if-revision",
        "2",
    ]);
    assert_bounds(&bounds("a"), "a", 3, [0.0, 0.0, 10.0, 10.0]);
    assert_bounds(&bounds("b"), "b", 3, [30.0, 10.0, 20.0, 10.0]);
    assert_bounds(&bounds("c"), "c", 3, [70.0, 20.0, 10.0, 10.0]);

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let invalid: &[&[&str]] = &[
        &["align", PROJECT, "a", "b"],
        &["align", PROJECT, "a", "b", "--horizontal", "gap"],
        &[
            "align",
            PROJECT,
            "a",
            "b",
            "--horizontal",
            "left",
            "--key",
            "a",
            "--board",
            "card",
        ],
        &[
            "align",
            PROJECT,
            "a",
            "b",
            "--horizontal",
            "left",
            "--key",
            "c",
        ],
        &["align", PROJECT, "parent", "child", "--horizontal", "left"],
        &[
            "align",
            PROJECT,
            "a",
            "b",
            "--horizontal",
            "left",
            "--if-revision",
            "2",
        ],
        &["distribute", PROJECT, "a", "b", "--horizontal", "center"],
        &[
            "distribute",
            PROJECT,
            "a",
            "b",
            "--horizontal",
            "center",
            "--key",
            "b",
        ],
        &[
            "distribute",
            PROJECT,
            "a",
            "b",
            "--horizontal",
            "center",
            "--key",
            "b",
            "--spacing",
            "NaN",
        ],
        &[
            "distribute",
            PROJECT,
            "a",
            "b",
            "--horizontal",
            "center",
            "--key",
            "b",
            "--spacing",
            "4",
            "--spacing",
            "5",
        ],
    ];
    for args in invalid {
        workspace.fails(args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    workspace.ok(&["undo", PROJECT, "--if-revision", "3"]);
    assert_bounds(&bounds("b"), "b", 4, [20.0, 10.0, 20.0, 10.0]);
    workspace.ok(&["redo", PROJECT, "--if-revision", "4"]);
    assert_bounds(&bounds("b"), "b", 5, [30.0, 10.0, 20.0, 10.0]);
    workspace.ok(&["set", PROJECT, "b", "--locked", "true"]);
    let locked = fs::read(&path).unwrap();
    workspace.fails(&["align", PROJECT, "a", "b", "--horizontal", "right"]);
    assert_eq!(fs::read(&path).unwrap(), locked);
}

#[test]
fn photo_imports_oriented_jpeg_and_places_from_stdin_without_clobbering() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let bytes = support::photo_jpeg(6);
    fs::write(workspace.0.join("scan.JpEg"), &bytes).unwrap();
    let import = photo(&["describe", "import"]);
    assert!(import["jpeg"]["scope"].as_str().unwrap().contains("EXIF"));
    assert_eq!(import["jpeg"]["maximum_input_bytes"], 16 * 1024 * 1024);
    assert_eq!(
        photo(&["import", PROJECT, "scan.JpEg", "--id", "scan"])["revision"],
        0
    );
    let initial = photo(&["inspect", PROJECT]);
    assert_eq!(initial["width"], 2);
    assert_eq!(initial["height"], 3);
    assert_eq!(initial["selection"], "scan");
    let original = initial["layers"][0]["raster"]["asset"].clone();

    let from_stdin = photo_stdin(
        &workspace,
        &["import", "stdin.json", "-", "--format", "jpg"],
        &bytes,
    );
    assert_eq!(from_stdin["revision"], 0);
    assert_eq!(
        photo(&["inspect", "stdin.json"])["layers"][0]["raster"]["asset"],
        original
    );
    assert_eq!(
        photo_stdin(
            &workspace,
            &[
                "place",
                PROJECT,
                "next",
                "-",
                "--x",
                "-1.5",
                "--format",
                "jpeg",
                "--if-revision",
                "0",
                "--y",
                "1.25"
            ],
            &bytes,
        ),
        serde_json::json!({"revision":1,"action":"place"})
    );
    let placed = photo(&["inspect", PROJECT, "next"]);
    assert_eq!(placed["x"], -1.5);
    assert_eq!(placed["y"], 1.25);
    assert_eq!(placed["raster"]["asset"], original);
    assert_eq!(photo(&["inspect", PROJECT])["selection"], "next");

    fs::write(workspace.0.join("invalid.jpg"), b"not a JPEG").unwrap();
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let invalid: &[&[&str]] = &[
        &["import", PROJECT, "scan.JpEg"],
        &["import", "bad.json", "invalid.jpg"],
        &["import", "bad.json", "scan.JpEg", "--format", "ora"],
        &["import", "bad.json", "scan.JpEg", "--format", "png"],
        &[
            "place",
            PROJECT,
            "bad",
            "scan.JpEg",
            "--format",
            "png",
            "--x",
            "0",
            "--y",
            "0",
        ],
        &[
            "place",
            PROJECT,
            "bad",
            "invalid.jpg",
            "--x",
            "0",
            "--y",
            "0",
        ],
        &[
            "place",
            PROJECT,
            "bad",
            "scan.JpEg",
            "--x",
            "0",
            "--y",
            "0",
            "--if-revision",
            "0",
        ],
        &[
            "place",
            PROJECT,
            "next",
            "scan.JpEg",
            "--x",
            "0",
            "--y",
            "0",
        ],
        &["export", PROJECT, "unsupported.jpg"],
    ];
    for args in invalid {
        workspace.workspace_fails("photo", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert!(!workspace.0.join("bad.json").exists());
    assert!(!workspace.0.join("unsupported.jpg").exists());
    photo(&["undo", PROJECT, "--if-revision", "1"]);
    assert_eq!(photo(&["inspect", PROJECT])["layers"], initial["layers"]);
    photo(&["redo", PROJECT, "--if-revision", "2"]);
    assert_eq!(photo(&["inspect", PROJECT])["selection"], "next");
}

#[test]
fn shared_jpeg_render_preserves_static_options_and_supports_video_frames() {
    let workspace = Workspace::new();
    workspace.ok(&["new", PROJECT, "--width", "64", "--height", "64"]);
    workspace.ok(&[
        "apply", PROJECT,
        r##"[
            {"op":"create","kind":"rectangle","id":"patch","x":0,"y":0,"width":16,"height":16,"fill":"#ff0000","opacity":0.5},
            {"op":"add_board","id":"crop","name":"Crop","x":4,"y":4,"width":31.25,"height":28.5},
            {"op":"set_timeline","fps":24,"frames":2},
            {"op":"set_key","id":"patch","frame":0,"x":0},
            {"op":"set_key","id":"patch","frame":1,"x":40}
        ]"##,
    ]);
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let output = workspace.workspace_ok(
        "photo",
        &[
            "render",
            PROJECT,
            "crop.JpEg",
            "--board",
            "crop",
            "--scale",
            "2",
            "--quality",
            "85",
            "--background",
            "#0000ff",
        ],
    );
    let file = fs::read(workspace.0.join("crop.JpEg")).unwrap();
    assert_eq!(
        output,
        json!({"revision":1,"output":"crop.JpEg","bytes":file.len(),"scale":2,"board":"crop","format":"jpeg","quality":85})
    );
    for namespace in ["draw", "canvas", "photo", "video"] {
        let help = workspace.workspace_ok(namespace, &["render", "--help"]);
        let formats = help["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == "--format")
            .unwrap();
        assert!(
            formats["values"]
                .as_array()
                .unwrap()
                .contains(&json!("png"))
        );
        let explicit = workspace
            .workspace_command(
                namespace,
                &["render", PROJECT, "-", "--format", "png", "--board", "crop"],
            )
            .output()
            .unwrap();
        let implicit = workspace
            .workspace_command(namespace, &["render", PROJECT, "-", "--board", "crop"])
            .output()
            .unwrap();
        assert!(explicit.status.success() && implicit.status.success());
        assert!(explicit.stdout.starts_with(b"\x89PNG"));
        assert_eq!(explicit.stdout, implicit.stdout);
        assert_eq!(help["jpeg"]["quality"]["default"], 90);
        assert_eq!(help["jpeg"]["maximum_bytes"], 32 * 1024 * 1024);
        let raw = workspace
            .workspace_command(
                namespace,
                &[
                    "render",
                    PROJECT,
                    "-",
                    "--format",
                    "jpg",
                    "--board",
                    "crop",
                    "--scale",
                    "2",
                    "--quality",
                    "85",
                    "--background",
                    "#0000ff",
                ],
            )
            .output()
            .unwrap();
        assert!(
            raw.status.success(),
            "{}",
            String::from_utf8_lossy(&raw.stderr)
        );
        assert_eq!(file, raw.stdout);
    }
    let decoded = liris::Document::from_jpeg(&file, "check").unwrap();
    let png = decoded.render_png(None, 1, None).unwrap();
    let (width, height, pixels) = decode_rgba_png(&png);
    assert_eq!((width, height), (63, 57));
    assert!(pixels[0].abs_diff(128) <= 4);
    assert!(pixels[2].abs_diff(127) <= 4);
    for (channel, expected) in pixels[pixels.len() - 4..].iter().zip([0, 0, 255, 255]) {
        assert!(channel.abs_diff(expected) <= 3);
    }

    let frame = workspace
        .workspace_command(
            "video",
            &[
                "render", PROJECT, "-", "--format", "jpeg", "--board", "crop", "--frame", "1",
            ],
        )
        .output()
        .unwrap();
    assert!(
        frame.status.success(),
        "{}",
        String::from_utf8_lossy(&frame.stderr)
    );
    let decoded = liris::Document::from_jpeg(&frame.stdout, "check").unwrap();
    let png = decoded.render_png(None, 1, None).unwrap();
    assert!(
        decode_rgba_png(&png)
            .2
            .iter()
            .all(|channel| *channel >= 254)
    );

    let invalid: &[&[&str]] = &[
        &["render", PROJECT, "new.png", "--format", "jpeg"],
        &["render", PROJECT, "new.jpg", "--format", "png"],
        &[
            "render",
            PROJECT,
            "new.png",
            "--format",
            "png",
            "--quality",
            "80",
        ],
        &["render", PROJECT, "new.jpg", "--format", "gif"],
        &["render", PROJECT, "new.jpg", "--format", "apng"],
        &["render", PROJECT, "new.jpg", "--quality", "0"],
        &["render", PROJECT, "new.jpg", "--quality", "101"],
        &[
            "render",
            PROJECT,
            "new.jpg",
            "--quality",
            "5",
            "--quality",
            "10",
        ],
        &["render", PROJECT, "new.png", "--quality", "50"],
        &["render", PROJECT, "new.jpg", "--from", "0"],
        &["render", PROJECT, "new.jpg", "--to", "1"],
        &["render", PROJECT, "new.jpg", "--loop", "0"],
        &["render", PROJECT, "new.jpg", "--frame", "2"],
        &["render", PROJECT, "crop.JpEg", "--quality", "1"],
    ];
    for args in invalid {
        workspace.fails(args);
    }
    workspace.workspace_fails("photo", &["export", PROJECT, "new.jpg"]);
    workspace.workspace_fails("canvas", &["render", PROJECT, "new.jpg", "--frame", "0"]);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert_eq!(fs::read(workspace.0.join("crop.JpEg")).unwrap(), file);
    assert!(!workspace.0.join("new.jpg").exists());
    assert!(!workspace.0.join("new.png").exists());
}

#[test]
fn photo_paint_replaces_only_the_target_asset_and_exports_the_new_pixels() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let source = support::photo_png([0, 0, 255, 255]);
    fs::write(workspace.0.join("source.png"), source).unwrap();
    photo(&["import", PROJECT, "source.png"]);
    photo(&["duplicate", PROJECT, "image-1", "copy"]);
    photo(&["move", PROJECT, "copy", "--x", "12", "--y", "10"]);
    let before = photo(&["inspect", PROJECT, "image-1"])["raster"]["asset"].clone();
    assert_eq!(
        photo(&["inspect", PROJECT, "copy"])["raster"]["asset"],
        before
    );
    photo(&["select", PROJECT, "image-1"]);
    let description = photo(&["paint", "--help"]);
    assert_eq!(photo(&["help"])["commands"]["paint"], description["syntax"]);
    assert_eq!(description["options"][0]["maximum_items"], 8192);
    assert_eq!(description["batch_example"][0]["op"], "paint");

    let stroke = [
        "paint",
        PROJECT,
        "@selection",
        "--points",
        "[[0.5,0.5],[1.5,1.5,1]]",
        "--size",
        "20",
        "--hardness",
        "1",
        "--opacity",
        "1",
        "--flow",
        "1",
        "--spacing",
        "0.1",
        "--color",
        "#ff0000",
        "--mode",
        "normal",
        "--pressure",
        "both",
        "--if-revision",
        "3",
    ];
    assert_eq!(photo(&stroke), json!({"revision":4,"action":"paint"}));
    let painted = photo(&["inspect", PROJECT, "image-1"])["raster"]["asset"].clone();
    assert_ne!(painted, before);
    assert_eq!(
        photo(&["inspect", PROJECT, "copy"])["raster"]["asset"],
        before
    );
    let pixels = |project| {
        let output = workspace
            .workspace_command("photo", &["render", project, "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout).2
    };
    assert_eq!(pixels(PROJECT), [255, 0, 0, 255].repeat(4));
    photo(&["export", PROJECT, "paint.ora"]);
    photo(&["import", "reopened.json", "paint.ora"]);
    assert_eq!(pixels("reopened.json"), pixels(PROJECT));

    let path = workspace.0.join(PROJECT);
    let persisted = fs::read(&path).unwrap();
    workspace.workspace_fails("photo", &stroke);
    let invalid: &[&[&str]] = &[
        &["--points", "null"],
        &["--points", "[]"],
        &["--points", "[[0.5]]"],
        &["--points", "[[0.5,0.5,1.1]]"],
        &["--points", "[[0.5,0.5]]", "--pressure", "always"],
        &["--points", "[[0.5,0.5]]", "--size", "0.49"],
        &["--points", "[[0.5,0.5]]", "--flow", "1.1"],
        &["--points", "[[0.5,0.5]]", "--spacing", "-1"],
        &["--points", "[[0.5,0.5]]", "--color", "none"],
        &["--points", "[[0.5,0.5]]", "--mode", "screen"],
        &["--points", "[[0.5,0.5]]", "--hardness", "NaN"],
        &["--points", "[[0.5,0.5]]", "--points", "[[1,1]]"],
    ];
    for flags in invalid {
        let mut args = vec!["paint", PROJECT, "image-1"];
        args.extend_from_slice(flags);
        workspace.workspace_fails("photo", &args);
        assert_eq!(fs::read(&path).unwrap(), persisted);
    }
    let mut child = workspace
        .workspace_command("photo", &["apply", PROJECT, "-"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let excess = json!([{"op":"paint","id":"image-1","points":vec![[0.5,0.5];8193]}]);
    child
        .stdin
        .take()
        .unwrap()
        .write_all(excess.to_string().as_bytes())
        .unwrap();
    assert!(!child.wait_with_output().unwrap().status.success());
    assert_eq!(fs::read(&path).unwrap(), persisted);

    photo(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(pixels(PROJECT), [0, 0, 255, 255].repeat(4));
    photo(&["redo", PROJECT, "--if-revision", "5"]);
    assert_eq!(
        photo(&["inspect", PROJECT, "image-1"])["raster"]["asset"],
        painted
    );
    photo(&["set", PROJECT, "image-1", "--locked", "true"]);
    let locked = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "photo",
        &["paint", PROJECT, "image-1", "--points", "[[0.5,0.5]]"],
    );
    assert_eq!(fs::read(&path).unwrap(), locked);
}

#[test]
fn photo_can_start_with_a_paintable_layer_or_add_one_on_a_fractional_board() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let new = photo(&["new", "--help"]);
    assert_eq!(new["options"][3]["default"], "image");
    assert_eq!(
        photo(&["add-layer", "--help"])["batch_example"][0]["op"],
        "add_raster"
    );
    assert_eq!(
        photo(&[
            "new",
            PROJECT,
            "--width",
            "4.5",
            "--height",
            "3.25",
            "--background",
            "#174263"
        ])["revision"],
        0
    );
    let initial = photo(&["inspect", PROJECT]);
    assert_eq!(initial["width"], 4.5);
    assert_eq!(initial["height"], 3.25);
    assert_eq!(initial["selection"], "image");
    assert_eq!(initial["layers"][0]["raster"]["width"], 5);
    assert_eq!(initial["layers"][0]["raster"]["height"], 3);
    let output = workspace
        .workspace_command("photo", &["render", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(
        &decode_rgba_png(&output.stdout).2[..4],
        &[0x17, 0x42, 0x63, 255]
    );

    photo(&[
        "new",
        "transparent.json",
        "--width",
        "8",
        "--height",
        "8",
        "--background",
        "transparent",
        "--id",
        "ink",
    ]);
    let blank = photo(&["inspect", "transparent.json"]);
    assert_eq!(blank["selection"], "ink");
    photo(&[
        "paint",
        "transparent.json",
        "@selection",
        "--points",
        "[[0.5,0.5]]",
    ]);
    assert_ne!(
        photo(&["inspect", "transparent.json", "ink"])["raster"]["asset"],
        blank["layers"][0]["raster"]["asset"]
    );

    photo(&["new", "empty.json", "--width", "8", "--height", "8"]);
    assert_eq!(photo(&["inspect", "empty.json"])["layers"], json!([]));
    workspace.workspace_ok(
        "canvas",
        &[
            "add-board",
            "empty.json",
            "side",
            "--name",
            "Side",
            "--x",
            "-2.5",
            "--y",
            "9.25",
            "--width",
            "6.5",
            "--height",
            "5.49",
        ],
    );
    assert_eq!(
        photo(&[
            "add-layer",
            "empty.json",
            "ink",
            "--board",
            "side",
            "--width",
            "3",
            "--if-revision",
            "1"
        ]),
        json!({"revision":2,"action":"add-layer"})
    );
    let placed = photo(&["inspect", "empty.json", "ink"]);
    assert_eq!(placed["x"], -2.5);
    assert_eq!(placed["y"], 9.25);
    assert_eq!(placed["raster"]["width"], 3);
    assert_eq!(placed["raster"]["height"], 5);
    assert_eq!(photo(&["inspect", "empty.json"])["selection"], "ink");

    let path = workspace.0.join("empty.json");
    let before = fs::read(&path).unwrap();
    let bad: &[&[&str]] = &[
        &["add-layer", "empty.json", "ink"],
        &["add-layer", "empty.json", "other", "--board", "missing"],
        &["add-layer", "empty.json", "other", "--width", "2.5"],
        &[
            "add-layer",
            "empty.json",
            "other",
            "--width",
            "1000000",
            "--height",
            "1000000",
        ],
        &["add-layer", "empty.json", "other", "--if-revision", "1"],
        &[
            "new",
            "empty.json",
            "--width",
            "8",
            "--height",
            "8",
            "--background",
            "transparent",
        ],
        &[
            "new",
            "invalid.json",
            "--width",
            "8",
            "--height",
            "8",
            "--background",
            "none",
        ],
        &[
            "new",
            "invalid.json",
            "--width",
            "8",
            "--height",
            "8",
            "--id",
            "raster",
        ],
    ];
    for args in bad {
        workspace.workspace_fails("photo", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert!(!workspace.0.join("invalid.json").exists());
    photo(&["undo", "empty.json", "--if-revision", "2"]);
    assert_eq!(photo(&["inspect", "empty.json"])["layers"], json!([]));
}

#[test]
fn photo_clone_reads_original_pixels_and_rounds_source_offset() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let blue = [0, 0, 255, 255];
    let clear = [0, 0, 0, 0];
    let original = [red, green, blue, clear];
    fs::write(
        workspace.0.join("row.png"),
        support::clone_png_row(&original),
    )
    .unwrap();
    photo(&["import", PROJECT, "row.png", "--id", "row"]);
    let help = photo(&["clone", "--help"]);
    assert_eq!(photo(&["help"])["commands"]["clone"], help["syntax"]);
    assert_eq!(help["exactly_one_of"], json!(["--source", "--offset"]));
    assert_eq!(help["batch_example"][0]["source_layer"], "scan");
    for option in help["options"].as_array().unwrap() {
        assert_ne!(option["name"], "--color");
        assert_ne!(option["name"], "--mode");
    }
    assert!(
        photo(&["describe", "apply"])["operations"]
            .as_array()
            .unwrap()
            .contains(&json!("clone"))
    );

    let points = "[[1.5,0.5],[3.75,0.5,1]]";
    assert_eq!(
        photo(&[
            "clone",
            PROJECT,
            "@selection",
            "--points",
            points,
            "--source",
            "1,0.5",
            "--size",
            "4",
            "--spacing",
            "0.25",
            "--if-revision",
            "0",
        ]),
        json!({"revision":1,"action":"clone"})
    );
    let pixels = |project| {
        let output = workspace
            .workspace_command("photo", &["render", project, "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout).2
    };
    let expected = [red, red, green, blue].as_flattened().to_vec();
    assert_eq!(pixels(PROJECT), expected);

    photo(&["import", "offset.json", "row.png", "--id", "row"]);
    photo(&[
        "clone",
        "offset.json",
        "row",
        "--points",
        points,
        "--offset",
        "-0.5,0",
        "--size",
        "4",
        "--spacing",
        "0.25",
    ]);
    assert_eq!(pixels("offset.json"), expected);
    photo(&["undo", PROJECT, "--if-revision", "1"]);
    assert_eq!(pixels(PROJECT), original.as_flattened());
    photo(&["redo", PROJECT, "--if-revision", "2"]);
    assert_eq!(pixels(PROJECT), expected);

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let invalid: &[&[&str]] = &[
        &["--points", points],
        &["--points", points, "--source", "0,0", "--offset", "0,0"],
        &["--points", points, "--source", "0"],
        &["--points", points, "--source", "1,2,3"],
        &["--points", points, "--offset", "0,NaN"],
        &["--points", points, "--offset", "0,1", "--offset", "1,0"],
        &[
            "--points",
            points,
            "--offset",
            "0,0",
            "--source-layer",
            "missing",
        ],
        &["--points", points, "--offset", "0,0", "--color", "#ff0000"],
        &["--points", points, "--offset", "0,0", "--mode", "erase"],
        &["--points", points, "--offset", "0,0", "--if-revision", "0"],
    ];
    for flags in invalid {
        let mut args = vec!["clone", PROJECT, "row"];
        args.extend_from_slice(flags);
        workspace.workspace_fails("photo", &args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    photo(&["set", PROJECT, "row", "--locked", "true"]);
    let locked = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "photo",
        &[
            "clone", PROJECT, "row", "--points", points, "--offset", "-1,0",
        ],
    );
    assert_eq!(fs::read(&path).unwrap(), locked);
}

#[test]
fn editable_typography_embeds_reuses_and_outlines_an_original_font() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let font = support::synthetic_ttf();
    fs::write(workspace.0.join("fixture.ttf"), &font).unwrap();
    draw(&["new", PROJECT, "--width", "100", "--height", "100"]);
    for ns in ["draw", "canvas"] {
        let workspace_command = |args: &[&str]| workspace.workspace_ok(ns, args);
        let help = workspace_command(&["help"]);
        for operation in ["add-text", "set-text", "outline-text"] {
            assert_eq!(
                workspace_command(&["describe", operation])["syntax"],
                help["commands"][operation]
            );
        }
        let apply = workspace_command(&["describe", "apply"]);
        assert!(
            apply["operations"]
                .as_array()
                .unwrap()
                .contains(&json!("add_text"))
        );
    }
    assert_eq!(
        canvas(&[
            "add-text",
            PROJECT,
            "title",
            "--text",
            "AB\nB",
            "--font-file",
            "fixture.ttf",
            "--x",
            "10",
            "--y",
            "12",
            "--size",
            "20",
            "--tracking",
            "50",
            "--leading",
            "1.5",
            "--align",
            "center",
            "--fill",
            "#224466",
            "--if-revision",
            "0",
        ]),
        json!({"revision":1,"action":"add-text"})
    );
    let first = draw(&["inspect", PROJECT, "title"]);
    assert_eq!(first["kind"], "path");
    assert_eq!(first["x"], 10.0);
    assert_eq!(first["y"], 12.0);
    assert_eq!(first["fill"], "#224466");
    assert!(first["d"].as_str().is_some_and(|d| d.contains('Z')));
    // At 20 px per em, advances are 10 and 16 px, plus 1 px tracking.
    assert_eq!(first["view_width"].as_f64(), Some(27.0));
    assert_eq!(first["view_height"].as_f64(), Some(50.0));
    let rendered = workspace.run(&["render", PROJECT, "-"]);
    assert!(
        rendered.status.success(),
        "{}",
        String::from_utf8_lossy(&rendered.stderr)
    );
    let (width, _, rgba) = decode_rgba_png(&rendered.stdout);
    let alpha = |x, y| rgba[((y * width + x) * 4 + 3) as usize];
    // A is narrow and tall. B is wider and shorter, starting after the advance and tracking.
    assert_eq!(alpha(12, 15), 255);
    assert_eq!(alpha(23, 15), 0);
    assert_eq!(alpha(17, 24), 255);
    assert_eq!(alpha(20, 24), 0);
    assert_eq!(alpha(21, 24), 255);
    assert_eq!(alpha(32, 24), 255);
    assert_eq!(alpha(33, 24), 0);
    let typography = &first["typography"];
    assert_eq!(typography["family"], "Liris Fixture");
    assert_eq!(typography["style"], "Regular");
    assert_eq!(typography["text"], "AB\nB");
    assert_eq!(typography["size"].as_f64(), Some(20.0));
    assert_eq!(typography["tracking"].as_f64(), Some(50.0));
    assert_eq!(typography["leading"].as_f64(), Some(1.5));
    assert_eq!(typography["align"], "center");
    let font_id = typography["font"].as_str().unwrap();
    assert_eq!(font_id.len(), 64);
    assert!(
        font_id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    assert!(!first.to_string().contains("font_data"));

    fs::remove_file(workspace.0.join("fixture.ttf")).unwrap();
    draw(&[
        "add-text",
        PROJECT,
        "other",
        "--text",
        "B",
        "--font",
        font_id,
        "--x",
        "55",
        "--y",
        "5",
        "--if-revision",
        "1",
    ]);
    assert_eq!(
        draw(&["inspect", PROJECT, "other"])["typography"]["font"],
        font_id
    );
    canvas(&[
        "set-text",
        PROJECT,
        "title",
        "--text",
        "B",
        "--size",
        "24",
        "--align",
        "right",
        "--if-revision",
        "2",
    ]);
    let modified = draw(&["inspect", PROJECT, "title"]);
    assert_eq!(modified["typography"]["text"], "B");
    assert_eq!(modified["typography"]["size"].as_f64(), Some(24.0));
    assert_ne!(modified["d"], first["d"]);
    assert_eq!(modified["x"], first["x"]);
    assert_eq!(modified["y"], first["y"]);
    assert_eq!(modified["fill"], first["fill"]);

    let png = || {
        let output = workspace
            .workspace_command("canvas", &["render", PROJECT, "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let pixels = png();
    assert!(
        decode_rgba_png(&pixels)
            .2
            .chunks_exact(4)
            .any(|pixel| pixel[3] != 0)
    );
    draw(&["outline-text", PROJECT, "title", "--if-revision", "3"]);
    let outlined = draw(&["inspect", PROJECT, "title"]);
    assert!(outlined.get("typography").is_none());
    assert_eq!(outlined["d"], modified["d"]);
    assert_eq!(png(), pixels);
    draw(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(
        draw(&["inspect", PROJECT, "title"])["typography"],
        modified["typography"]
    );

    let mut child = workspace
        .workspace_command(
            "canvas",
            &[
                "add-text",
                PROJECT,
                "stdin-font",
                "--text",
                "AB",
                "--font-file",
                "-",
                "--x",
                "18",
                "--y",
                "56",
                "--if-revision",
                "5",
            ],
        )
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&font).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        draw(&["inspect", PROJECT, "stdin-font"])["typography"]["font"],
        font_id
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    fs::write(workspace.0.join("bad.ttf"), b"not a font").unwrap();
    let large = fs::File::create(workspace.0.join("large.ttf")).unwrap();
    large.set_len((4 * 1024 * 1024) + 1).unwrap();
    let invalid: &[&[&str]] = &[
        &["set-text", PROJECT, "title"],
        &[
            "set-text",
            PROJECT,
            "title",
            "--baseline",
            r#"{"d":"M0 0 L25 0"}"#,
        ],
        &["set-text", PROJECT, "title", "--size", "NaN"],
        &["set-text", PROJECT, "title", "--leading", "0.1"],
        &["set-text", PROJECT, "title", "--text", " \n "],
        &["set-text", PROJECT, "title", "--font-file", "bad.ttf"],
        &["set-text", PROJECT, "title", "--font-file", "large.ttf"],
        &[
            "set-text",
            PROJECT,
            "title",
            "--font-file",
            "bad.ttf",
            "--font",
            font_id,
        ],
        &[
            "set-text",
            PROJECT,
            "title",
            "--text",
            "AB",
            "--if-revision",
            "5",
        ],
        &[
            "add-text", PROJECT, "invalid", "--text", "A", "--x", "0", "--y", "0",
        ],
        &[
            "add-text", PROJECT, "invalid", "--text", "A", "--font", font_id, "--y", "0",
        ],
    ];
    for args in invalid {
        workspace.workspace_fails("canvas", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    for text in ["A".repeat(1025), "A\n".repeat(64)] {
        workspace.workspace_fails("canvas", &["set-text", PROJECT, "title", "--text", &text]);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    draw(&["set", PROJECT, "title", "--locked", "true"]);
    let locked = fs::read(&path).unwrap();
    workspace.workspace_fails("canvas", &["set-text", PROJECT, "title", "--text", "A"]);
    workspace.workspace_fails("canvas", &["outline-text", PROJECT, "title"]);
    assert_eq!(fs::read(&path).unwrap(), locked);
}

#[test]
fn editable_type_respects_true_type_embedding_permissions() {
    let workspace = Workspace::new();
    workspace.create_project();
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let input = workspace.0.join("permission-test.otf");
    let add = [
        "add-text",
        PROJECT,
        "caption",
        "--text",
        "AB",
        "--font-file",
        "permission-test.otf",
        "--x",
        "4",
        "--y",
        "5",
        "--if-revision",
        "0",
    ];
    for (label, fs_type) in [
        ("restricted license", 0x0002),
        ("preview and print only", 0x0004),
        ("editable with bitmap embedding only", 0x0208),
    ] {
        let font = support::synthetic_font::synthetic_ttf_with_permissions(Some(fs_type));
        fs::write(&input, font).unwrap();
        let output = workspace
            .workspace_command("canvas", &add)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{label}");
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            error["error"].as_str().unwrap().contains("embedding"),
            "{label}: {error}"
        );
        assert_eq!(fs::read(&path).unwrap(), before, "{label}");
    }
    fs::write(
        &input,
        support::synthetic_font::synthetic_ttf_with_permissions(Some(0x0008)),
    )
    .unwrap();
    assert_eq!(workspace.workspace_ok("canvas", &add)["revision"], 1);
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "caption"])["typography"]["family"],
        "Liris Fixture"
    );
}

#[test]
fn text_on_path_preserves_geometry_and_redraws_edited_baselines() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    fs::write(workspace.0.join("fixture.ttf"), support::synthetic_ttf()).unwrap();
    draw(&["new", PROJECT, "--width", "160", "--height", "110"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
            {"op":"create","kind":"path","id":"arc","x":5,"y":6,"width":100,"height":60,"d":"M0 30 L100 30","stroke":"#446688","stroke_width":3,"fill":"none"},
            {"op":"transform","id":"arc","matrix":[1,0,0,1,3,4]},
            {"op":"select","id":"arc"}
        ]"##,
    ]);
    let original = draw(&["inspect", PROJECT, "arc"]);
    for namespace in ["draw", "canvas"] {
        let command = |args: &[&str]| workspace.workspace_ok(namespace, args);
        let text_help = command(&["describe", "text-on-path"]);
        assert_eq!(
            command(&["help"])["commands"]["text-on-path"],
            text_help["syntax"]
        );
        assert_eq!(text_help["batch_example"][0]["op"], "text_on_path");
        assert_eq!(text_help["baseline"]["d"]["contours"], 1);
        assert!(
            command(&["describe", "apply"])["operations"]
                .as_array()
                .unwrap()
                .contains(&json!("text_on_path"))
        );
    }

    let path = workspace.0.join(PROJECT);
    let untyped = fs::read(&path).unwrap();
    for flags in [
        &["--text", "A\nB"][..],
        &["--text", "A", "--leading", "1.2"][..],
        &["--text", "A", "--start", "0.8", "--end", "0.2"][..],
        &["--text", "A", "--baseline", r#"{"d":"M0 0 L10 0"}"#][..],
    ] {
        let mut args = vec!["text-on-path", PROJECT, "arc", "--font-file", "fixture.ttf"];
        args.extend_from_slice(flags);
        workspace.workspace_fails("canvas", &args);
        assert_eq!(fs::read(&path).unwrap(), untyped);
    }

    assert_eq!(
        canvas(&[
            "text-on-path",
            PROJECT,
            "@selection",
            "--text",
            "AB",
            "--font-file",
            "fixture.ttf",
            "--size",
            "20",
            "--start",
            "0.1",
            "--end",
            "0.9",
            "--offset",
            "2",
            "--align",
            "left",
            "--fill",
            "#224466",
            "--if-revision",
            "1",
        ]),
        json!({"revision":2,"action":"text-on-path"})
    );
    let text = draw(&["inspect", PROJECT, "arc"]);
    assert_eq!(text["kind"], "path");
    for field in [
        "x",
        "y",
        "width",
        "height",
        "view_width",
        "view_height",
        "transform",
    ] {
        assert_eq!(text[field], original[field], "{field}");
    }
    assert_eq!(text["stroke"], "none");
    assert_eq!(text["fill"], "#224466");
    assert_eq!(text["typography"]["text"], "AB");
    let baseline = text["typography"]["baseline"].clone();
    assert_eq!(baseline["d"], original["d"]);
    assert_eq!(baseline["start"], 0.1);
    assert_eq!(baseline["end"], 0.9);
    assert_eq!(baseline["offset"].as_f64(), Some(2.0));
    assert_eq!(text["typography"]["overflow"], false);
    assert_ne!(text["d"], original["d"]);

    let render = || {
        let output = workspace.run(&["render", PROJECT, "-"]);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let (width, _, rgba) = decode_rgba_png(&render());
    // A sits 10 px along the path plus the layer's x offset. Its baseline
    // is two pixels down from the original path before layer translation.
    let alpha = |x, y| rgba[((y * width + x) * 4 + 3) as usize];
    assert_eq!(alpha(20, 29), 255);
    assert_eq!(alpha(20, 27), 0);
    assert_eq!(alpha(20, 43), 0);

    draw(&[
        "set-text",
        PROJECT,
        "arc",
        "--baseline",
        r#"{"d":"M0 40 Q50 0 100 40"}"#,
        "--if-revision",
        "2",
    ]);
    let curve = draw(&["inspect", PROJECT, "arc"]);
    assert_ne!(curve["d"], text["d"]);
    for key in ["start", "end", "offset"] {
        assert_eq!(curve["typography"]["baseline"][key], baseline[key]);
    }
    assert_ne!(curve["typography"]["baseline"]["d"], baseline["d"]);
    let curved_pixels = render();
    let before = fs::read(&path).unwrap();
    for flags in [
        &["--baseline", "null"][..],
        &["--baseline", r#"{"start":0.2}"#][..],
        &["--baseline", r#"{"d":"M0 0 L10 0 M0 1 L10 1"}"#][..],
        &["--baseline", r#"{"d":"M0 0 L100 0","start":0.9,"end":0.1}"#][..],
        &["--text", "A\nB"][..],
        &["--text", "B", "--if-revision", "2"][..],
    ] {
        let mut args = vec!["set-text", PROJECT, "arc"];
        args.extend_from_slice(flags);
        workspace.workspace_fails("canvas", &args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    canvas(&["outline-text", PROJECT, "arc", "--if-revision", "3"]);
    let outlined = draw(&["inspect", PROJECT, "arc"]);
    assert!(outlined.get("typography").is_none());
    assert_eq!(outlined["d"], curve["d"]);
    assert_eq!(render(), curved_pixels);
    draw(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(
        draw(&["inspect", PROJECT, "arc"])["typography"],
        curve["typography"]
    );
}

#[test]
fn docs_spreadsheets_recalculate_spills_and_keep_shared_history() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    workspace.create_project();
    workspace.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "art",
        "--x",
        "1",
        "--y",
        "2",
        "--width",
        "4",
        "--height",
        "5",
    ]);
    let help = docs(&["help"]);
    for verb in [
        "add-sheet",
        "rename-sheet",
        "remove-sheet",
        "set-cell",
        "set-range",
        "clear-range",
        "read-range",
    ] {
        assert_eq!(help["commands"][verb], docs(&["describe", verb])["syntax"]);
    }
    assert_eq!(help["spreadsheet"]["maximum_cells_per_range"], 16_384);
    let read_help = docs(&["describe", "read-range"]);
    assert!(
        read_help["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|option| option["name"] == "--if-revision")
    );

    assert_eq!(
        docs(&["add-sheet", PROJECT, "budget", "--if-revision", "1"]),
        json!({"revision":2,"action":"add-sheet"})
    );
    docs(&[
        "rename-sheet",
        PROJECT,
        "budget",
        "--name",
        "Trip budget",
        "--if-revision",
        "2",
    ]);
    docs(&["add-sheet", PROJECT, "other", "--name", "Previous"]);
    docs(&["add-paragraph", PROJECT, "notes", "--text", "Trip notes"]);
    assert_eq!(docs(&["inspect", PROJECT, "notes"])["text"], "Trip notes");
    let sheets = docs(&["inspect", PROJECT]);
    assert_eq!(sheets["docs"]["sheets"][0]["name"], "Trip budget");
    assert_eq!(sheets["docs"]["sheets"][1]["id"], "other");
    assert_eq!(sheets["layers"][0]["id"], "art");

    let matrix = json!([
        ["Item", "Qty", "Price", "Cost"],
        ["Pass", 3, 2.25, "=$B$2*C2"],
        ["Ticket", 2, 4.5, "=B3*C3"],
        [true, null, "", "=SUM(D2:D3)"]
    ]);
    let mut child = workspace
        .workspace_command(
            "docs",
            &[
                "set-range",
                PROJECT,
                "budget",
                "A1",
                "--values",
                "-",
                "--if-revision",
                "5",
            ],
        )
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(matrix.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["revision"],
        6
    );
    let read = |range| docs(&["read-range", PROJECT, "budget", range]);
    let cells = read("A1:E4");
    assert_eq!(cells["revision"], 6);
    assert_eq!(cells["sheet"], "budget");
    assert_eq!(cells["range"], "A1:E4");
    assert_eq!(cells["rows"][1][3]["value"].as_f64(), Some(6.75));
    assert_eq!(cells["rows"][2][3]["value"].as_f64(), Some(9.0));
    assert_eq!(cells["rows"][3][3]["value"].as_f64(), Some(15.75));
    assert_eq!(cells["rows"][3][0]["value"], true);
    for column in [1, 2, 4] {
        assert!(cells["rows"][3][column].is_null());
    }
    assert_eq!(cells["rows"][1][3]["input"], "=$B$2*C2");

    docs(&[
        "set-cell",
        PROJECT,
        "budget",
        "B2",
        "--input",
        "4",
        "--if-revision",
        "6",
    ]);
    assert_eq!(read("D4:D4")["rows"][0][0]["value"].as_f64(), Some(18.0));
    docs(&[
        "set-cell",
        PROJECT,
        "budget",
        "F2",
        "--input",
        "=SEQUENCE(3,2,10,2)",
    ]);
    docs(&["set-cell", PROJECT, "budget", "J2", "--input", "=SUM(F2#)"]);
    let spill = read("F2:G4");
    assert_eq!(spill["rows"][0][0]["spill_range"], "F2:G4");
    assert_eq!(spill["rows"][2][1]["value"].as_f64(), Some(20.0));
    assert_eq!(spill["rows"][2][1]["spill_from"], "F2");
    assert!(spill["rows"][2][1].get("input").is_none());
    assert_eq!(read("J2:J2")["rows"][0][0]["value"].as_f64(), Some(90.0));

    docs(&["set-cell", PROJECT, "budget", "G3", "--input", "8"]);
    let blocked = read("F2:G4");
    assert_eq!(blocked["rows"][0][0]["error"], "#SPILL!");
    assert!(blocked["rows"][0][0]["value"].is_null());
    assert_eq!(blocked["rows"][1][1]["value"].as_f64(), Some(8.0));
    docs(&["clear-range", PROJECT, "budget", "G3:G3"]);
    assert_eq!(read("F2:G4")["rows"], spill["rows"]);
    docs(&[
        "set-range",
        PROJECT,
        "budget",
        "A8",
        "--values",
        r#"[["=1/0","=C8","=B8","--if-revision","=IFERROR(A8,7)","'=A8"]]"#,
    ]);
    let errors = read("A8:F8");
    assert_eq!(errors["rows"][0][0]["error"], "#DIV/0!");
    assert_eq!(errors["rows"][0][1]["error"], "#CIRC!");
    assert_eq!(errors["rows"][0][2]["error"], "#CIRC!");
    assert_eq!(errors["rows"][0][4]["value"].as_f64(), Some(7.0));
    assert_eq!(errors["rows"][0][5]["value"], "=A8");
    docs(&[
        "set-cell",
        PROJECT,
        "budget",
        "D8",
        "--input",
        "--if-revision",
        "--if-revision",
        "12",
    ]);
    assert_eq!(read("D8:D8")["rows"][0][0]["value"], "--if-revision");
    assert_eq!(
        docs(&["read-range", PROJECT, "other", "A1:A1"])["rows"],
        json!([[null]])
    );

    let path = workspace.0.join(PROJECT);
    let persisted = fs::read(&path).unwrap();
    for invalid in [
        &["set-cell", PROJECT, "budget", "A1", "--input", "=1+"][..],
        &["set-cell", PROJECT, "budget", "IW1", "--input", "1"][..],
        &["set-range", PROJECT, "budget", "IV1", "--values", "[[1,2]]"][..],
        &[
            "set-range",
            PROJECT,
            "budget",
            "A1",
            "--values",
            "[[1], [2,3]]",
        ][..],
        &[
            "set-range",
            PROJECT,
            "budget",
            "A1",
            "--values",
            r#"[[1,{}]]"#,
        ][..],
        &["read-range", PROJECT, "budget", "A1:IV65536"][..],
        &[
            "set-cell",
            PROJECT,
            "budget",
            "A1",
            "--input",
            "1",
            "--if-revision",
            "12",
        ][..],
        &[
            "read-range",
            PROJECT,
            "budget",
            "A1:B2",
            "--if-revision",
            "12",
        ][..],
    ] {
        workspace.workspace_fails("docs", invalid);
        assert_eq!(fs::read(&path).unwrap(), persisted);
    }
    docs(&["remove-sheet", PROJECT, "other", "--if-revision", "13"]);
    workspace.workspace_fails("docs", &["read-range", PROJECT, "other", "A1:A1"]);
    docs(&["undo", PROJECT, "--if-revision", "14"]);
    assert_eq!(
        docs(&["read-range", PROJECT, "other", "A1:A1"])["rows"],
        json!([[null]])
    );
    assert_eq!(docs(&["inspect", PROJECT, "notes"])["text"], "Trip notes");
}

#[test]
fn docs_delimited_import_export_preserves_literals_and_calculates_exports() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let input = b"=1+2,'quote,\" space \",TRUE\r\n\"a\"\"b\r\nc\",3\n";
    fs::write(workspace.0.join("budget.CsV"), input).unwrap();
    let import = docs(&["describe", "import"]);
    assert_eq!(
        import["limits"]["maximum_delimited_input_bytes"],
        4 * 1024 * 1024
    );
    assert_eq!(docs(&["import", PROJECT, "budget.CsV"])["revision"], 0);
    let initial = docs(&["inspect", PROJECT]);
    let sheet = &initial["docs"]["sheets"][0];
    assert_eq!(sheet["name"], "Sheet 1");
    assert_eq!(sheet["id"], "sheet-1");
    assert_eq!(sheet["cells"]["A1"]["value"], "=1+2");
    assert_eq!(sheet["cells"]["B1"]["value"], "'quote");
    assert_eq!(sheet["cells"]["C1"]["value"], " space ");
    assert_eq!(sheet["cells"]["D1"]["value"], true);
    assert_eq!(sheet["cells"]["A2"]["value"], "a\"b\r\nc");
    assert_eq!(sheet["cells"]["B2"]["value"].as_f64(), Some(3.0));
    assert!(sheet["cells"].get("A3").is_none());

    docs(&[
        "set-cell",
        PROJECT,
        "sheet-1",
        "C2",
        "--input",
        "=B2*2",
        "--if-revision",
        "0",
    ]);
    docs(&["set-cell", PROJECT, "sheet-1", "D2", "--input", "=1/0"]);
    docs(&["add-sheet", PROJECT, "other"]);
    docs(&["set-cell", PROJECT, "other", "A1", "--input", "-5"]);
    assert_eq!(docs(&["export", PROJECT, "render.CSV"])["format"], "csv");
    let csv = fs::read(workspace.0.join("render.CSV")).unwrap();
    assert_eq!(
        csv,
        b"=1+2,'quote, space ,TRUE\r\n\"a\"\"b\r\nc\",3,6,#DIV/0!\r\n"
    );
    let output = workspace
        .workspace_command(
            "docs",
            &[
                "export", PROJECT, "-", "--sheet", "other", "--format", "tsv",
            ],
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"-5\r\n");

    let mut child = workspace
        .workspace_command("docs", &["import", "pipe.json", "-", "--format", "tsv"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"A\tB\r1\t2\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(docs(&["export", "pipe.json", "pipe.tsv"])["format"], "tsv");
    assert_eq!(
        fs::read(workspace.0.join("pipe.tsv")).unwrap(),
        b"A\tB\r\n1\t2\r\n"
    );

    fs::write(
        workspace.0.join("regional.csv"),
        b"sep=;\nleft;right\n1;2\n",
    )
    .unwrap();
    docs(&["import", "regional.json", "regional.csv"]);
    let regional = docs(&["read-range", "regional.json", "sheet-1", "A1:B2"]);
    assert_eq!(regional["rows"][0][0]["value"], "left");
    assert_eq!(regional["rows"][0][1]["value"], "right");
    docs(&["export", "regional.json", "regional-output.csv"]);
    assert_eq!(
        fs::read(workspace.0.join("regional-output.csv")).unwrap(),
        b"left;right\r\n1;2\r\n"
    );

    let project_path = workspace.0.join(PROJECT);
    let persisted = fs::read(&project_path).unwrap();
    fs::write(workspace.0.join("malformed.csv"), b"\"open").unwrap();
    fs::File::create(workspace.0.join("large.csv"))
        .unwrap()
        .set_len(4 * 1024 * 1024 + 1)
        .unwrap();
    let fail: &[&[&str]] = &[
        &["import", PROJECT, "budget.CsV"],
        &["import", "failed.json", "budget.CsV", "--format", "txt"],
        &["import", "failed.json", "budget.CsV", "--format", "tsv"],
        &["import", "failed.json", "malformed.csv"],
        &["import", "failed.json", "large.csv"],
        &["export", PROJECT, "render.CSV"],
        &["export", PROJECT, "new.tsv", "--format", "csv"],
        &["export", PROJECT, "new.tsv", "--format", "docx"],
        &["export", PROJECT, "new.docx", "--format", "csv"],
        &[
            "export", PROJECT, "new.txt", "--format", "txt", "--sheet", "other",
        ],
        &["export", PROJECT, "new.csv", "--sheet", "missing"],
        &["export", PROJECT, "-"],
    ];
    for args in fail {
        workspace.workspace_fails("docs", args);
        assert_eq!(fs::read(&project_path).unwrap(), persisted);
    }
    assert_eq!(fs::read(workspace.0.join("render.CSV")).unwrap(), csv);
    for name in ["failed.json", "new.tsv", "new.txt", "new.docx", "new.csv"] {
        assert!(!workspace.0.join(name).exists());
    }
    docs(&["set-cell", PROJECT, "other", "IV65536", "--input", "far"]);
    workspace.workspace_fails(
        "docs",
        &["export", PROJECT, "dense.csv", "--sheet", "other"],
    );
    assert!(!workspace.0.join("dense.csv").exists());
}

#[test]
fn docs_xlsx_charts_and_tables_are_editable_and_can_be_explicitly_omitted() {
    use std::io::Read;

    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let import_help = docs(&["describe", "import"]);
    assert!(
        import_help["options"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!({
                "name":"--without-charts","type":"flag","required":false,"default":false
            }))
    );
    assert!(
        import_help["options"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!({
                "name":"--without-tables","type":"flag","required":false,"default":false
            }))
    );
    let chart_help = docs(&["describe", "add-chart"]);
    assert_eq!(
        chart_help["chart"]["export"],
        "Export-chart produces standalone SVG. XLSX preserves supported editable column, bar, line and area charts. CSV and TSV contain cell values only."
    );
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"add_sheet","id":"sales"},
        {"op":"set_range","sheet":"sales","start":"A1","values":[["Month","Revenue"],["April",2],["May","=B2*3"]]},
        {"op":"add_chart","sheet":"sales","id":"trend","kind":"bar","range":"A1:B3","title":"Revenue"},
        {"op":"add_table","sheet":"sales","id":"annual","range":"A1:B3","name":"Annual","style":"TableStyleMedium4","last_column":true}
    ]"#,
    ]);
    docs(&["export", PROJECT, "charts.xlsx"]);
    let file = fs::read(workspace.0.join("charts.xlsx")).unwrap();
    let mut package = zip::ZipArchive::new(std::io::Cursor::new(&file)).unwrap();
    let chart_index = package
        .file_names()
        .position(|name| {
            name.is_ok_and(|name| name.starts_with("xl/charts/") && name.ends_with(".xml"))
        })
        .unwrap();
    let mut chart_xml = String::new();
    package
        .by_index(chart_index)
        .unwrap()
        .read_to_string(&mut chart_xml)
        .unwrap();
    let chart = roxmltree::Document::parse(&chart_xml).unwrap();
    assert!(
        chart
            .descendants()
            .any(|node| node.has_tag_name("barChart"))
    );
    assert!(chart.descendants().any(|node| node.has_tag_name("numRef")));
    docs(&["import", "charts.json", "charts.xlsx"]);
    let reopened = docs(&["inspect", "charts.json"]);
    let sheet = &reopened["docs"]["sheets"][0];
    assert_eq!(sheet["charts"][0]["title"], "Revenue");
    assert_eq!(sheet["charts"][0]["range"], "A1:B3");
    assert_eq!(sheet["charts"][0]["kind"], "bar");
    let table = &sheet["tables"][0];
    assert_eq!(table["name"], "Annual");
    assert_eq!(table["range"], "A1:B3");
    assert_eq!(table["style"], "TableStyleMedium4");
    assert_eq!(table["last_column"], true);
    assert_eq!(table["columns"], serde_json::json!(["Month", "Revenue"]));
    let id = sheet["id"].as_str().unwrap();
    docs(&["set-cell", "charts.json", id, "B2", "--input", "5"]);
    let rows = docs(&[
        "read-table",
        "charts.json",
        id,
        table["id"].as_str().unwrap(),
    ]);
    assert_eq!(rows["rows"][1][1]["value"].as_f64(), Some(15.0));
    let chart_id = sheet["charts"][0]["id"].as_str().unwrap();
    let refreshed = docs(&["read-chart", "charts.json", id, chart_id]);
    assert_eq!(refreshed["series"][0]["values"][1].as_f64(), Some(15.0));
    let changed = docs(&["inspect", "charts.json"]);
    assert_eq!(
        changed["docs"]["sheets"][0]["cells"]["B3"]["value"].as_f64(),
        Some(15.0)
    );
    docs(&[
        "import",
        "data.json",
        "charts.xlsx",
        "--without-charts",
        "--format",
        "xlsx",
    ]);
    let data = docs(&["inspect", "data.json"]);
    assert!(data["docs"]["sheets"][0].get("charts").is_none());
    assert_eq!(data["docs"]["sheets"][0]["cells"]["B3"]["input"], "=B2*3");
    assert_eq!(data["docs"]["sheets"][0]["tables"][0]["name"], "Annual");
    docs(&["import", "no-table.json", "charts.xlsx", "--without-tables"]);
    let no_table = docs(&["inspect", "no-table.json"]);
    assert!(no_table["docs"]["sheets"][0].get("tables").is_none());
    assert_eq!(
        no_table["docs"]["sheets"][0]["charts"][0]["title"],
        "Revenue"
    );
    docs(&[
        "import",
        "values.json",
        "charts.xlsx",
        "--without-tables",
        "--without-charts",
    ]);
    let values = docs(&["inspect", "values.json"]);
    assert!(values["docs"]["sheets"][0].get("tables").is_none());
    assert!(values["docs"]["sheets"][0].get("charts").is_none());
    assert_eq!(values["docs"]["sheets"][0]["cells"]["B3"]["input"], "=B2*3");
    for extra in [
        &["--without-tables", "--without-tables"][..],
        &["--without-tables", "--format", "csv"][..],
    ] {
        let mut args = vec!["import", "bad-table.json", "charts.xlsx"];
        args.extend_from_slice(extra);
        workspace.workspace_fails("docs", &args);
        assert!(!workspace.0.join("bad-table.json").exists());
    }
    let mut unsupported =
        zip::ZipWriter::new(fs::File::create(workspace.0.join("pie.xlsx")).unwrap());
    for index in 0..package.len() {
        let entry = package.by_index(index).unwrap();
        if index == chart_index {
            unsupported
                .start_file(
                    entry.name().unwrap(),
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            unsupported
                .write_all(chart_xml.replace("barChart", "pieChart").as_bytes())
                .unwrap();
        } else {
            unsupported.raw_copy_file(entry).unwrap();
        }
    }
    unsupported.finish().unwrap();
    let invalid = workspace
        .workspace_command("docs", &["import", "pie.json", "pie.xlsx"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    let error: serde_json::Value = serde_json::from_slice(&invalid.stderr).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .ends_with("; retry with --without-charts to recover worksheet data"),
        "{error}"
    );
    assert!(!workspace.0.join("pie.json").exists());
    docs(&["import", "pie.json", "pie.xlsx", "--without-charts"]);
    let recovered = docs(&["inspect", "pie.json"]);
    assert!(recovered["docs"]["sheets"][0].get("charts").is_none());
    assert_eq!(
        recovered["docs"]["sheets"][0]["cells"]["B3"]["input"],
        "=B2*3"
    );
    let mut unsupported_table =
        zip::ZipWriter::new(fs::File::create(workspace.0.join("dark.xlsx")).unwrap());
    let mut table_xml = String::new();
    for index in 0..package.len() {
        let mut entry = package.by_index(index).unwrap();
        let path = entry.name().unwrap().into_owned();
        if path.starts_with("xl/tables/") && path.ends_with(".xml") {
            entry.read_to_string(&mut table_xml).unwrap();
            unsupported_table
                .start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            unsupported_table
                .write_all(
                    table_xml
                        .replace("TableStyleMedium4", "TableStyleDark4")
                        .as_bytes(),
                )
                .unwrap();
        } else {
            unsupported_table.raw_copy_file(entry).unwrap();
        }
    }
    unsupported_table.finish().unwrap();
    let definition = roxmltree::Document::parse(&table_xml).unwrap();
    assert_eq!(
        definition.root_element().attribute("displayName"),
        Some("Annual")
    );
    assert_eq!(definition.root_element().attribute("ref"), Some("A1:B3"));
    let invalid = workspace
        .workspace_command("docs", &["import", "dark.json", "dark.xlsx"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    let error: serde_json::Value = serde_json::from_slice(&invalid.stderr).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .ends_with("; retry with --without-tables to recover worksheet data"),
        "{error}"
    );
    assert!(!workspace.0.join("dark.json").exists());
    docs(&["import", "dark.json", "dark.xlsx", "--without-tables"]);
    let recovered = docs(&["inspect", "dark.json"]);
    let recovered = &recovered["docs"]["sheets"][0];
    assert!(recovered.get("tables").is_none());
    assert_eq!(recovered["charts"][0]["title"], "Revenue");
    assert_eq!(recovered["cells"]["B3"]["input"], "=B2*3");
    let invalid = workspace
        .workspace_command(
            "docs",
            &[
                "import",
                "bad.json",
                "charts.xlsx",
                "--format",
                "csv",
                "--without-charts",
            ],
        )
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr)
            .contains("--without-charts and --without-tables apply only to XLSX or XLSM import")
    );
}

#[test]
fn docs_xlsx_interchange_keeps_named_sheets_cached_values_and_live_formulas() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r##"[
            {"op":"add_paragraph","id":"note","text":"Not a worksheet"},
            {"op":"add_sheet","id":"sales","name":"Mira's Café"},
            {"op":"add_sheet","id":"totals","name":"Totals & Notes"},
            {"op":"add_sheet","id":"markers","name":"_x0020_"},
            {"op":"set_range","sheet":"markers","start":"A1","values":[["=\"_x0041_\"","=#div/0!"]]},
            {"op":"set_range","sheet":"sales","start":"A1","values":[[3,2.25,"=A1*B1","'=literal",true],[" a<&\r\nb  ",false,"_x0041_",null,null]]},
            {"op":"set_cell","sheet":"sales","cell":"F1","input":"=sequence(2,2,10,2)"},
            {"op":"set_cell","sheet":"sales","cell":"I1","input":"=F1#"},
            {"op":"set_cell","sheet":"sales","cell":"I4","input":"=SUM(SEQUENCE(2,2,10,2))"},
            {"op":"set_cell","sheet":"sales","cell":"Q1","input":"=SEQUENCE(2,2)"},
            {"op":"set_cell","sheet":"sales","cell":"R1","input":"blocked"},
            {"op":"set_range","sheet":"totals","start":"A1","values":[["=SUM('Mira''s Café'!F1#)","=IF(TRUE,\"SEQUENCE(A1#)\",\"unused\")","=1/0","=COUNT(#REF!)","='Mira''s Café'!Q1"]]}
        ]"##,
    ]);
    let help = docs(&["describe", "import"]);
    assert_eq!(help["limits"]["maximum_xlsx_input_bytes"], 16 * 1024 * 1024);
    assert_eq!(
        docs(&["export", PROJECT, "workbook.XLSX"])["format"],
        "xlsx"
    );
    let file = fs::read(workspace.0.join("workbook.XLSX")).unwrap();
    let stdout = workspace
        .workspace_command("docs", &["export", PROJECT, "-", "--format", "xlsx"])
        .output()
        .unwrap();
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    assert_eq!(stdout.stdout, file);
    let mut package = zip::ZipArchive::new(std::io::Cursor::new(&file)).unwrap();
    let mut xml = |name: &str| {
        use std::io::Read as _;
        let mut result = String::new();
        package
            .by_name(name)
            .unwrap()
            .read_to_string(&mut result)
            .unwrap();
        result
    };
    let workbook = xml("xl/workbook.xml");
    let workbook = roxmltree::Document::parse(&workbook).unwrap();
    let names: Vec<_> = workbook
        .descendants()
        .filter(|node| node.has_tag_name("sheet"))
        .map(|node| node.attribute("name").unwrap())
        .collect();
    assert_eq!(names, ["Mira's Café", "Totals & Notes", "_x0020_"]);
    let first = xml("xl/worksheets/sheet1.xml");
    let first = roxmltree::Document::parse(&first).unwrap();
    let find = |address| {
        first
            .descendants()
            .find(|node| node.has_tag_name("c") && node.attribute("r") == Some(address))
            .unwrap()
    };
    assert_eq!(find("D1").attribute("t"), Some("inlineStr"));
    assert!(find("D1").children().all(|node| !node.has_tag_name("f")));
    assert_eq!(find("E1").attribute("t"), Some("b"));
    for (anchor, range) in [("F1", "F1:G2"), ("I1", "I1:J2")] {
        let cell = find(anchor);
        assert_eq!(cell.attribute("cm"), Some("1"));
        let formula = cell.children().find(|node| node.has_tag_name("f")).unwrap();
        assert_eq!(formula.attribute("t"), Some("array"));
        assert_eq!(formula.attribute("ref"), Some(range));
    }
    let scalar = find("I4")
        .children()
        .find(|node| node.has_tag_name("f"))
        .unwrap();
    assert_eq!(scalar.text(), Some("SUM(_xlfn.SEQUENCE(2,2,10,2))"));
    assert!(scalar.attribute("t").is_none());
    let blocked = find("Q1");
    assert_eq!(blocked.attribute("cm"), Some("1"));
    let blocked_formula = blocked
        .children()
        .find(|node| node.has_tag_name("f"))
        .unwrap();
    assert_eq!(blocked_formula.attribute("t"), Some("array"));
    assert_eq!(blocked_formula.attribute("ref"), Some("Q1"));
    assert!(xml("xl/metadata.xml").contains("dynamicArrayProperties"));
    let second = xml("xl/worksheets/sheet2.xml");
    let second = roxmltree::Document::parse(&second).unwrap();
    let propagated = second
        .descendants()
        .find(|node| node.has_tag_name("c") && node.attribute("r") == Some("E1"))
        .unwrap();
    assert!(propagated.attribute("cm").is_none());
    let propagated_formula = propagated
        .children()
        .find(|node| node.has_tag_name("f"))
        .unwrap();
    assert!(propagated_formula.attribute("t").is_none());
    let formulas: Vec<_> = second
        .descendants()
        .filter(|node| node.has_tag_name("f"))
        .filter_map(|node| node.text())
        .collect();
    assert_eq!(
        formulas,
        [
            "SUM(_xlfn.ANCHORARRAY('Mira''s Café'!F1))",
            r#"IF(TRUE,"SEQUENCE(A1#)","unused")"#,
            "1/0",
            "COUNT(#REF!)",
            "'Mira''s Café'!Q1"
        ]
    );

    assert_eq!(
        docs(&["import", "reopened.json", "workbook.XLSX"])["revision"],
        0
    );
    let state = docs(&["inspect", "reopened.json"]);
    let sales = &state["docs"]["sheets"][0];
    let totals = &state["docs"]["sheets"][1];
    assert_eq!(sales["name"], "Mira's Café");
    assert_eq!(totals["name"], "Totals & Notes");
    assert_eq!(sales["cells"]["D1"]["value"], "=literal");
    assert_eq!(sales["cells"]["A2"]["value"], " a<&\r\nb  ");
    assert_eq!(sales["cells"]["C2"]["value"], "_x0041_");
    assert_eq!(sales["cells"]["J2"]["value"].as_f64(), Some(16.0));
    assert_eq!(totals["cells"]["A1"]["value"].as_f64(), Some(52.0));
    assert_eq!(totals["cells"]["B1"]["value"], "SEQUENCE(A1#)");
    assert_eq!(totals["cells"]["C1"]["error"], "#DIV/0!");
    assert_eq!(sales["cells"]["Q1"]["error"], "#SPILL!");
    assert_eq!(totals["cells"]["E1"]["error"], "#SPILL!");
    let markers = &state["docs"]["sheets"][2];
    assert_eq!(markers["name"], "_x0020_");
    assert_eq!(markers["cells"]["A1"]["value"], "_x0041_");
    assert_eq!(markers["cells"]["B1"]["error"], "#DIV/0!");
    assert_eq!(state["docs"]["paragraphs"], json!([]));

    let sheet = sales["id"].as_str().unwrap();
    docs(&[
        "set-cell",
        "reopened.json",
        sheet,
        "F1",
        "--input",
        "=SEQUENCE(2,2,1,1)",
        "--if-revision",
        "0",
    ]);
    assert_eq!(
        docs(&["inspect", "reopened.json"])["docs"]["sheets"][1]["cells"]["A1"]["value"].as_f64(),
        Some(10.0)
    );
    assert_eq!(
        docs(&["inspect", "reopened.json"])["docs"]["sheets"][0]["cells"]["J2"]["value"].as_f64(),
        Some(4.0)
    );

    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    for args in [
        &["import", PROJECT, "workbook.XLSX"][..],
        &["import", "no.json", "workbook.XLSX", "--format", "csv"][..],
        &["export", PROJECT, "workbook.XLSX"][..],
        &["export", PROJECT, "no.xlsx", "--sheet", "sales"][..],
        &["export", PROJECT, "no.csv", "--format", "xlsx"][..],
    ] {
        workspace.workspace_fails("docs", args);
        assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
    }
    assert_eq!(fs::read(workspace.0.join("workbook.XLSX")).unwrap(), file);
    docs(&[
        "set-cell",
        PROJECT,
        "sales",
        "A4",
        "--input",
        r#"=IF(FALSE,WEBSERVICE("unused"),1)"#,
    ]);
    let failure = workspace
        .workspace_command("docs", &["export", PROJECT, "no.xlsx"])
        .output()
        .unwrap();
    assert!(!failure.status.success());
    let error = String::from_utf8_lossy(&failure.stderr);
    assert!(
        error.contains("Mira's Café") && error.contains("A4"),
        "{error}"
    );
    assert!(!workspace.0.join("no.xlsx").exists());
    docs(&["rename-sheet", PROJECT, "sales", "--name", "Invalid/Sheet"]);
    let invalid = workspace
        .workspace_command("docs", &["export", PROJECT, "no.xlsx"])
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("sheet name"));
    assert!(!workspace.0.join("no.xlsx").exists());
}

#[test]
fn docs_mail_merge_previews_numbered_records_and_exports_without_editing_the_project() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    fs::write(
        workspace.0.join("contacts.csv"),
        b"\r\nFull Name,Qty,Cost\r\nAna,3,1\r\n\r\nBo,4,2\r\n",
    )
    .unwrap();
    docs(&["import", PROJECT, "contacts.csv"]);
    docs(&[
        "apply",
        PROJECT,
        r##"[
            {"op":"add_paragraph","id":"greeting","style":"heading-1","text":"Dear {{Full Name}}","runs":[{"start":5,"end":18,"bold":true}]},
            {"op":"add_paragraph","id":"body","text":"Total {{Cost}}"},
            {"op":"set_cell","sheet":"sheet-1","cell":"C3","input":"=B3*2"},
            {"op":"set_cell","sheet":"sheet-1","cell":"C5","input":"=B5*2"}
        ]"##,
    ]);
    let help = docs(&["help"]);
    for verb in ["preview-merge", "merge"] {
        let details = docs(&["describe", verb]);
        assert_eq!(help["commands"][verb], details["syntax"]);
        assert!(
            details["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["name"] == "--if-revision")
        );
    }
    let default = docs(&["preview-merge", PROJECT, "--sheet", "sheet-1"]);
    assert_eq!(default["record"], 1);
    assert_eq!(default["row"], 3);
    assert_eq!(default["paragraphs"][0]["text"], "Dear Ana");
    let preview = docs(&[
        "preview-merge",
        PROJECT,
        "--sheet",
        "sheet-1",
        "--record",
        "2",
        "--if-revision",
        "1",
    ]);
    assert_eq!(preview["revision"], 1);
    assert_eq!(preview["sheet"], "sheet-1");
    assert_eq!(preview["fields"], json!(["Full Name", "Qty", "Cost"]));
    assert_eq!(preview["records"], 2);
    assert_eq!(preview["record"], 2);
    assert_eq!(preview["row"], 5);
    let greeting = &preview["paragraphs"][0];
    assert_eq!(greeting["id"], "greeting");
    assert_eq!(greeting["style"], "heading-1");
    assert_eq!(greeting["text"], "Dear Bo");
    assert_eq!(greeting["runs"], json!([{"start":5,"end":7,"bold":true}]));
    assert_eq!(preview["paragraphs"][1]["text"], "Total 8");

    let project = workspace.0.join(PROJECT);
    let bytes = fs::read(&project).unwrap();
    let rendered = docs(&[
        "merge",
        PROJECT,
        "letters.TXT",
        "--sheet",
        "sheet-1",
        "--if-revision",
        "1",
    ]);
    assert_eq!(rendered["revision"], 1);
    assert_eq!(rendered["format"], "txt");
    let txt = fs::read(workspace.0.join("letters.TXT")).unwrap();
    assert_eq!(txt, b"Dear Ana\r\nTotal 6\r\n\r\nDear Bo\r\nTotal 8");
    let stdout = workspace
        .workspace_command(
            "docs",
            &[
                "merge", PROJECT, "-", "--sheet", "sheet-1", "--format", "md", "--from", "2",
                "--to", "2",
            ],
        )
        .output()
        .unwrap();
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    let md = String::from_utf8(stdout.stdout).unwrap();
    assert!(md.contains("# Dear Bo"));
    assert!(md.contains("Total 8"));
    assert!(!md.contains("Ana"));

    docs(&["merge", PROJECT, "letters.docx", "--sheet", "sheet-1"]);
    docs(&["import", "reopened.json", "letters.docx"]);
    let reopened = docs(&["inspect", "reopened.json"]);
    let paragraphs = reopened["docs"]["paragraphs"].as_array().unwrap();
    assert_eq!(paragraphs[0]["text"], "Dear Ana");
    assert_eq!(
        paragraphs[0]["runs"],
        json!([{"start":5,"end":8,"bold":true}])
    );
    assert_eq!(paragraphs[1]["page_break_after"], true);
    assert_eq!(paragraphs[2]["text"], "Dear Bo");

    let invalid: &[&[&str]] = &[
        &["merge", PROJECT, "letters.TXT", "--sheet", "sheet-1"],
        &[
            "merge",
            PROJECT,
            "miss.txt",
            "--sheet",
            "sheet-1",
            "--if-revision",
            "0",
        ],
        &[
            "merge", PROJECT, "miss.txt", "--sheet", "sheet-1", "--format", "md",
        ],
        &[
            "merge", PROJECT, "miss.txt", "--sheet", "sheet-1", "--from", "2", "--to", "1",
        ],
        &[
            "merge", PROJECT, "miss.txt", "--sheet", "sheet-1", "--to", "3",
        ],
        &["merge", PROJECT, "miss.txt", "--sheet", "missing"],
        &["merge", PROJECT, "-", "--sheet", "sheet-1"],
        &[
            "preview-merge",
            PROJECT,
            "--sheet",
            "sheet-1",
            "--record",
            "0",
        ],
        &[
            "preview-merge",
            PROJECT,
            "--sheet",
            "sheet-1",
            "--record",
            "3",
        ],
        &[
            "preview-merge",
            PROJECT,
            "--sheet",
            "sheet-1",
            "--if-revision",
            "0",
        ],
    ];
    for args in invalid {
        workspace.workspace_fails("docs", args);
        assert_eq!(fs::read(&project).unwrap(), bytes);
    }
    assert!(!workspace.0.join("miss.txt").exists());
    assert_eq!(fs::read(workspace.0.join("letters.TXT")).unwrap(), txt);
    assert_eq!(
        docs(&["inspect", PROJECT, "greeting"])["text"],
        "Dear {{Full Name}}"
    );
}

#[test]
fn docs_import_sheet_appends_a_guarded_undoable_sheet_with_optional_literal_fields() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "add-paragraph",
        PROJECT,
        "intro",
        "--text",
        "Existing template",
    ]);
    docs(&["add-sheet", PROJECT, "original"]);
    docs(&["set-cell", PROJECT, "original", "A1", "--input", "=6*7"]);
    fs::write(
        workspace.0.join("labels.CsV"),
        b"sep=;\r\n0012;5.00;TRUE;'seed;=2+3\r\n",
    )
    .unwrap();
    let syntax = docs(&["describe", "import-sheet"]);
    assert_eq!(syntax["maximum_input_bytes"], 4 * 1024 * 1024);
    assert_eq!(
        docs(&["help"])["commands"]["import-sheet"],
        syntax["syntax"]
    );
    assert_eq!(
        docs(&[
            "import-sheet",
            PROJECT,
            "labels",
            "labels.CsV",
            "--as-text",
            "--name",
            "--if-revision",
            "--if-revision",
            "3"
        ]),
        json!({"revision":4,"action":"import-sheet","sheet":"labels"})
    );
    let read = |sheet, range| docs(&["read-range", PROJECT, sheet, range]);
    let labels = read("labels", "A1:E1");
    let values: Vec<_> = labels["rows"][0]
        .as_array()
        .unwrap()
        .iter()
        .map(|cell| cell["value"].as_str().unwrap())
        .collect();
    assert_eq!(values, ["0012", "5.00", "TRUE", "'seed", "=2+3"]);
    let initial = docs(&["inspect", PROJECT]);
    assert_eq!(initial["docs"]["sheets"][1]["name"], "--if-revision");
    assert_eq!(
        initial["docs"]["paragraphs"][0]["text"],
        "Existing template"
    );
    assert_eq!(
        read("original", "A1")["rows"][0][0]["value"].as_f64(),
        Some(42.0)
    );
    docs(&["export", PROJECT, "literal.csv", "--sheet", "labels"]);
    assert_eq!(
        fs::read(workspace.0.join("literal.csv")).unwrap(),
        b"0012;5.00;TRUE;'seed;=2+3\r\n"
    );

    let mut child = workspace
        .workspace_command(
            "docs",
            &[
                "import-sheet",
                PROJECT,
                "tabular",
                "-",
                "--format",
                "tsv",
                "--if-revision",
                "4",
            ],
        )
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"0012\t5.00\tTRUE\t=2+3\r\n")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap()["revision"],
        5
    );
    let typed = read("tabular", "A1:D1");
    assert_eq!(typed["rows"][0][0]["value"].as_f64(), Some(12.0));
    assert_eq!(typed["rows"][0][1]["value"].as_f64(), Some(5.0));
    assert_eq!(typed["rows"][0][2]["value"], true);
    assert_eq!(typed["rows"][0][3]["value"], "=2+3");
    assert_eq!(
        docs(&["inspect", PROJECT])["docs"]["sheets"][2]["name"],
        "tabular"
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    fs::write(workspace.0.join("bad.csv"), b"\"unterminated").unwrap();
    fs::File::create(workspace.0.join("oversized.csv"))
        .unwrap()
        .set_len(4 * 1024 * 1024 + 1)
        .unwrap();
    let invalid: &[&[&str]] = &[
        &["import-sheet", PROJECT, "new", "-"],
        &[
            "import-sheet",
            PROJECT,
            "new",
            "labels.CsV",
            "--format",
            "tsv",
        ],
        &[
            "import-sheet",
            PROJECT,
            "new",
            "labels.CsV",
            "--as-text",
            "true",
        ],
        &[
            "import-sheet",
            PROJECT,
            "new",
            "labels.CsV",
            "--as-text",
            "--as-text",
        ],
        &[
            "import-sheet",
            PROJECT,
            "new",
            "labels.CsV",
            "--if-revision",
            "4",
        ],
        &["import-sheet", PROJECT, "new", "bad.csv"],
        &["import-sheet", PROJECT, "new", "oversized.csv"],
        &["import-sheet", PROJECT, "original", "labels.CsV"],
        &[
            "import-sheet",
            PROJECT,
            "new",
            "labels.CsV",
            "--name",
            "ORIGINAL",
        ],
        &["import-sheet", "missing.json", "new", "labels.CsV"],
    ];
    for args in invalid {
        workspace.workspace_fails("docs", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert!(!workspace.0.join("missing.json").exists());
    docs(&["undo", PROJECT, "--if-revision", "5"]);
    docs(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(
        docs(&["inspect", PROJECT])["docs"]["sheets"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    docs(&["redo", PROJECT, "--if-revision", "7"]);
    assert_eq!(read("labels", "A1:E1")["rows"], labels["rows"]);
    docs(&["redo", PROJECT, "--if-revision", "8"]);
    assert_eq!(read("tabular", "A1:D1")["rows"], typed["rows"]);
}

#[test]
fn video_span_verbs_resample_keys_and_split_shared_layer_history() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    draw(&["new", PROJECT, "--width", "48", "--height", "24"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
            {"op":"create","kind":"rectangle","id":"badge","x":0,"y":2,"width":8,"height":6,"fill":"#cc4422"},
            {"op":"set_timeline","fps":12,"frames":8},
            {"op":"set_key","id":"badge","frame":1,"x":2},
            {"op":"set_key","id":"badge","frame":4,"x":14},
            {"op":"select","id":"badge"}
        ]"##,
    ]);
    for namespace in ["draw", "video"] {
        let command = |args: &[&str]| workspace.workspace_ok(namespace, args);
        let help = command(&["help"]);
        let apply = command(&["describe", "apply"]);
        for verb in ["set-span", "clear-span", "move-span", "split-layer"] {
            let details = command(&["describe", verb]);
            assert_eq!(help["commands"][verb], details["syntax"]);
            assert!(
                apply["operations"]
                    .as_array()
                    .unwrap()
                    .contains(&details["batch_example"][0]["op"])
            );
        }
    }
    let initial = draw(&["inspect", PROJECT, "badge"]);
    let path = workspace.0.join(PROJECT);
    assert_eq!(
        video(&[
            "set-span",
            PROJECT,
            "@selection",
            "--end",
            "6",
            "--start",
            "2",
            "--if-revision",
            "1"
        ]),
        json!({"revision":2,"action":"set-span"})
    );
    let crop = draw(&["inspect", PROJECT, "badge"]);
    assert_eq!(crop["span"], json!({"start":2,"end":6}));
    assert_eq!(crop["keyframes"], initial["keyframes"]);
    assert_eq!(crop["visible"], true);
    let sample = |frame| video(&["sample", PROJECT, "--frame", frame]);
    assert_eq!(sample("1")["layers"][0]["visible"], false);
    assert_eq!(sample("2")["layers"][0]["visible"], true);
    assert_eq!(sample("5")["layers"][0]["visible"], true);
    assert_eq!(sample("6")["layers"][0]["visible"], false);
    let before = fs::read(&path).unwrap();
    for args in [
        &["move-span", PROJECT, "badge", "--start", "0"][..],
        &["move-span", PROJECT, "badge", "--start", "5"][..],
        &["split-layer", PROJECT, "badge", "tail", "--frame", "2"][..],
        &["split-layer", PROJECT, "badge", "tail", "--frame", "6"][..],
        &["set-span", PROJECT, "badge", "--start", "2.0", "--end", "6"][..],
        &["set-span", PROJECT, "badge", "--start", "2", "--end", "9"][..],
        &["set-span", PROJECT, "badge", "--start", "2", "--end", "2"][..],
        &["clear-span", PROJECT, "badge", "--if-revision", "1"][..],
    ] {
        workspace.workspace_fails("video", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }

    draw(&[
        "move-span",
        PROJECT,
        "badge",
        "--start",
        "3",
        "--if-revision",
        "2",
    ]);
    let moved = video(&["inspect", PROJECT, "badge"]);
    assert_eq!(moved["span"], json!({"start":3,"end":7}));
    assert_eq!(moved["keyframes"][0]["frame"], 2);
    assert_eq!(moved["keyframes"][1]["frame"], 5);
    assert_eq!(sample("3")["layers"][0]["x"].as_f64(), Some(6.0));
    video(&[
        "split-layer",
        PROJECT,
        "badge",
        "tail",
        "--frame",
        "5",
        "--if-revision",
        "3",
    ]);
    let split = draw(&["inspect", PROJECT]);
    assert_eq!(split["selection"], "tail");
    assert_eq!(split["layers"][0]["id"], "badge");
    assert_eq!(split["layers"][1]["id"], "tail");
    assert_eq!(split["layers"][0]["span"], json!({"start":3,"end":5}));
    assert_eq!(split["layers"][1]["span"], json!({"start":5,"end":7}));
    assert_eq!(split["layers"][0]["keyframes"], moved["keyframes"]);
    assert_eq!(split["layers"][1]["keyframes"], moved["keyframes"]);
    assert_eq!(sample("5")["layers"][0]["visible"], false);
    assert_eq!(sample("5")["layers"][1]["visible"], true);

    let render = |extra: &[&str]| {
        let mut args = vec!["render", PROJECT, "-"];
        args.extend_from_slice(extra);
        let output = workspace
            .workspace_command("video", &args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout).2
    };
    assert_eq!(render(&[])[(2 * 48) * 4 + 3], 255);
    assert_eq!(render(&["--frame", "5"])[(2 * 48 + 14) * 4 + 3], 255);
    assert!(render(&["--frame", "7"]).iter().all(|byte| *byte == 0));
    draw(&["clear-span", PROJECT, "@selection", "--if-revision", "4"]);
    let cleared = video(&["inspect", PROJECT, "tail"]);
    assert!(cleared.get("span").is_none());
    assert_eq!(cleared["keyframes"], moved["keyframes"]);
    assert_eq!(sample("7")["layers"][1]["visible"], true);
    video(&["undo", PROJECT, "--if-revision", "5"]);
    video(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(draw(&["inspect", PROJECT])["layers"], json!([moved]));

    draw(&["set", PROJECT, "badge", "--locked", "true"]);
    let locked = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "video",
        &["split-layer", PROJECT, "badge", "tail", "--frame", "5"],
    );
    workspace.workspace_fails("video", &["clear-span", PROJECT, "badge"]);
    assert_eq!(fs::read(&path).unwrap(), locked);

    draw(&[
        "apply",
        PROJECT,
        r#"[{"op":"set","id":"badge","locked":false},{"op":"create","id":"sibling","kind":"rectangle","x":18,"y":0,"width":4,"height":4},{"op":"group","id":"pair","members":["badge","sibling"]}]"#,
    ]);
    let grouped = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "video",
        &["split-layer", PROJECT, "badge", "tail", "--frame", "5"],
    );
    assert_eq!(fs::read(&path).unwrap(), grouped);
}

#[test]
fn video_retime_clip_keeps_playback_offsets_and_history() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let footage = workspace.0.join("retime");
    fs::create_dir(&footage).unwrap();
    for index in 0..8 {
        fs::write(
            footage.join(format!("shot-{index:02}.png")),
            support::photo_png([10 + index * 20, 31, 63, 255]),
        )
        .unwrap();
    }
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    video(&["set-timeline", PROJECT, "--fps", "24", "--frames", "12"]);
    video(&["place-sequence", PROJECT, "shot", "retime", "--start", "3"]);
    video(&["set-span", PROJECT, "shot", "--start", "4", "--end", "9"]);
    assert_eq!(
        video(&["help"])["commands"]["retime-clip"],
        video(&["describe", "retime-clip"])["syntax"]
    );
    video(&[
        "retime-clip",
        PROJECT,
        "shot",
        "--rate",
        "200",
        "--if-revision",
        "3",
    ]);
    let after = video(&["lanes", PROJECT]);
    assert_eq!(
        after["video"][0]["playback"],
        json!({"rate":200.0,"reverse":false,"source_in":1.0,"source_out":6.0})
    );
    assert_eq!(after["video"][0]["end"], 7);
    workspace.workspace_fails(
        "video",
        &[
            "retime-clip",
            PROJECT,
            "shot",
            "--rate",
            "50",
            "--if-revision",
            "3",
        ],
    );
    video(&["set-span", PROJECT, "shot", "--start", "5", "--end", "7"]);
    assert_eq!(
        video(&["lanes", PROJECT])["video"][0]["playback"]["source_in"],
        3.0
    );
    video(&["undo", PROJECT, "--if-revision", "5"]);
    video(&["undo", PROJECT, "--if-revision", "6"]);
    let undone = video(&["lanes", PROJECT]);
    assert_eq!(undone["video"][0]["end"], 9);
    assert!(undone["video"][0].get("playback").is_none());
    video(&["redo", PROJECT, "--if-revision", "7"]);
    assert_eq!(
        video(&["lanes", PROJECT])["video"][0]["playback"],
        after["video"][0]["playback"]
    );
}

#[test]
fn video_retime_pitch_mode_toggles_at_fixed_speed_and_survives_history() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", "source.json", "--width", "16", "--height", "16"]);
    video(&[
        "set-timeline",
        "source.json",
        "--fps",
        "24",
        "--frames",
        "48",
    ]);
    fs::write(workspace.0.join("tone.wav"), video_sound_wave(48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", "source.json", "tone", "tone.wav", "--start", "0"],
    );
    video(&["render", "source.json", "source.mov"]);
    video(&["import", PROJECT, "source.mov"]);
    video(&["set-span", PROJECT, "video", "--start", "4", "--end", "16"]);
    video(&[
        "retime-clip",
        PROJECT,
        "video",
        "--rate",
        "150",
        "--reverse",
        "true",
    ]);
    let project = workspace.0.join(PROJECT);
    let original = fs::read(&project).unwrap();
    let playback = video(&["lanes", PROJECT])["video"][0]["playback"].clone();
    assert!(playback.get("preserve_pitch").is_none());
    let invalid = r#"{"op":"retime_clip","id":"video","rate":200.01,"preserve_pitch":true}"#;
    workspace.workspace_fails(
        "video",
        &["preview-edit", PROJECT, invalid, "--if-revision", "2"],
    );
    workspace.workspace_fails(
        "video",
        &[
            "retime-clip",
            PROJECT,
            "video",
            "--rate",
            "49.99",
            "--preserve-pitch",
            "true",
        ],
    );
    assert_eq!(fs::read(&project).unwrap(), original);
    let change = r#"{"op":"retime_clip","id":"video","rate":150,"reverse":true,"ripple":true,"preserve_pitch":true}"#;
    let preview = video(&["preview-edit", PROJECT, change, "--if-revision", "2"]);
    assert_eq!(preview["preserve_pitch"], true);
    assert_eq!(preview["layers"][0]["before"]["playback"], playback);
    assert_eq!(
        preview["layers"][0]["after"]["playback"]["preserve_pitch"],
        true
    );
    assert_eq!(preview["audio"][0]["before"], preview["audio"][0]["after"]);
    assert_eq!(fs::read(&project).unwrap(), original);
    video(&[
        "retime-clip",
        PROJECT,
        "video",
        "--rate",
        "150",
        "--reverse",
        "true",
        "--ripple",
        "true",
        "--preserve-pitch",
        "true",
        "--if-revision",
        "2",
    ]);
    let enabled = video(&["inspect", PROJECT]);
    let clip = &enabled["audio"]["clips"][0];
    assert_ne!(clip["asset"], clip["retime_source"]);
    let lane = video(&["lanes", PROJECT])["video"][0]["playback"].clone();
    assert_eq!(lane, preview["layers"][0]["after"]["playback"]);
    video(&["undo", PROJECT, "--if-revision", "3"]);
    assert_eq!(video(&["lanes", PROJECT])["video"][0]["playback"], playback);
    video(&["redo", PROJECT, "--if-revision", "4"]);
    let redone = video(&["inspect", PROJECT]);
    assert_eq!(redone["audio"]["clips"][0], *clip);
    video(&[
        "retime-clip",
        PROJECT,
        "video",
        "--rate",
        "150",
        "--reverse",
        "true",
        "--preserve-pitch",
        "false",
    ]);
    assert_eq!(video(&["lanes", PROJECT])["video"][0]["playback"], playback);
}

#[test]
fn video_retime_ripple_preview_and_apply_share_revision_guards() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let footage = workspace.0.join("ripple-source");
    fs::create_dir(&footage).unwrap();
    for index in 0..6 {
        fs::write(
            footage.join(format!("ripple-{index:02}.png")),
            support::photo_png([15 + index * 21, 153, 98, 255]),
        )
        .unwrap();
    }
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    video(&["set-timeline", PROJECT, "--fps", "24", "--frames", "19"]);
    video(&[
        "place-sequence",
        PROJECT,
        "shot",
        "ripple-source",
        "--start",
        "3",
    ]);
    video(&[
        "apply",
        PROJECT,
        r#"[
            {"op":"create","id":"later","kind":"rectangle","x":0,"y":0,"width":3,"height":4},
            {"op":"set_span","id":"later","start":12,"end":16},
            {"op":"set_key","id":"later","frame":14,"x":8},
            {"op":"select","id":"shot"}
        ]"#,
    ]);
    let project = workspace.0.join(PROJECT);
    let before = fs::read(&project).unwrap();
    let change = r#"{"op":"retime_clip","id":"@selection","rate":50,"ripple":true}"#;
    let preview = video(&["preview-edit", PROJECT, change, "--if-revision", "3"]);
    assert_eq!(preview["id"], "shot");
    assert_eq!(preview["revision"], 3);
    assert_eq!(preview["timeline"], json!({"before":19,"after":25}));
    assert_eq!(preview["layers"][0]["after"]["end"], 15);
    assert_eq!(preview["layers"][1]["id"], "later");
    assert_eq!(preview["layers"][1]["after"]["start"], 18);
    assert_eq!(fs::read(&project).unwrap(), before);
    for flags in [
        &["--rate", "50", "--ripple", "true", "--if-revision", "2"][..],
        &["--rate", "50", "--ripple", "maybe"],
        &["--rate", "50", "--ripple", "true", "--ripple", "false"],
    ] {
        let mut args = vec!["retime-clip", PROJECT, "shot"];
        args.extend_from_slice(flags);
        workspace.workspace_fails("video", &args);
        assert_eq!(fs::read(&project).unwrap(), before);
    }
    video(&[
        "retime-clip",
        PROJECT,
        "shot",
        "--ripple",
        "true",
        "--rate",
        "50",
        "--reverse",
        "false",
        "--if-revision",
        "3",
    ]);
    let after = video(&["inspect", PROJECT]);
    assert_eq!(after["timeline"]["frames"], 25);
    let later = after["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "later")
        .unwrap();
    assert_eq!(later["span"], json!({"start":18,"end":22}));
    assert_eq!(later["keyframes"][0]["frame"], 20);
    video(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(video(&["lanes", PROJECT])["frames"], 19);
    video(&["redo", PROJECT, "--if-revision", "5"]);
    assert_eq!(video(&["lanes", PROJECT])["frames"], 25);
}

#[test]
fn video_places_numbered_png_sequence_and_keeps_source_mapping_through_span_edits() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let scene = workspace.0.join("frames");
    fs::create_dir_all(scene.join("ignored")).unwrap();
    fs::write(scene.join("ignored/shot_004.png"), b"ignored subdirectory").unwrap();
    fs::write(scene.join("readme.txt"), b"ignored extension").unwrap();
    for (name, color) in [
        ("shot_003.png", [0, 0, 255, 255]),
        ("shot_001.png", [255, 0, 0, 255]),
        ("shot_002.PNG", [0, 255, 0, 255]),
    ] {
        fs::write(scene.join(name), support::photo_png(color)).unwrap();
    }
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    workspace.workspace_fails("video", &["place-sequence", PROJECT, "motion", "frames"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "6"]);
    let help = video(&["describe", "place-sequence"]);
    assert!(
        help["sequence"]["behavior"]
            .as_str()
            .unwrap()
            .contains("case-sensitive prefix")
    );
    let sample_help = video(&["describe", "sample"]);
    assert_eq!(
        sample_help["sequence_assets"],
        help["sequence"]["sample_assets"]
    );
    assert!(sample_help["sequence_assets"].get("raster.asset").is_some());
    assert!(
        sample_help["sequence_assets"]
            .get("raster.frame_asset")
            .is_some()
    );
    let clear_help = video(&["describe", "clear-span"]);
    assert!(
        clear_help["behavior"]
            .as_str()
            .unwrap()
            .contains("footage within the timeline")
    );
    assert_eq!(help["sequence"]["maximum_frames"], 128);
    assert_eq!(
        help["sequence"]["maximum_total_png_bytes"],
        16 * 1024 * 1024
    );
    assert_eq!(
        video(&["help"])["commands"]["place-sequence"],
        help["syntax"]
    );
    assert_eq!(
        video(&[
            "place-sequence",
            PROJECT,
            "motion",
            "frames",
            "--start",
            "2",
            "--x",
            "4",
            "--y",
            "3",
            "--if-revision",
            "1"
        ]),
        json!({"revision":2,"action":"place-sequence"})
    );
    let state = video(&["inspect", PROJECT]);
    assert_eq!(state["selection"], "motion");
    assert_eq!(state["layers"][0]["span"], json!({"start":2,"end":5}));
    let sequence = &state["layers"][0]["raster"]["sequence"];
    assert_eq!(sequence["start"], 2);
    assert_eq!(sequence["frames"].as_array().unwrap().len(), 3);
    assert_eq!(state["layers"][0]["raster"]["asset"], sequence["frames"][0]);

    let pixel = |frame| {
        let output = workspace
            .workspace_command("video", &["render", PROJECT, "-", "--frame", frame])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let (width, _, rgba) = decode_rgba_png(&output.stdout);
        let start = (3 * width as usize + 4) * 4;
        rgba[start..start + 4].to_vec()
    };
    assert_eq!(pixel("1"), [0, 0, 0, 0]);
    assert_eq!(pixel("2"), [255, 0, 0, 255]);
    assert_eq!(pixel("3"), [0, 255, 0, 255]);
    assert_eq!(pixel("4"), [0, 0, 255, 255]);
    assert_eq!(pixel("5"), [0, 0, 0, 0]);
    let sampled = video(&["sample", PROJECT, "--frame", "4"]);
    assert_eq!(
        sampled["layers"][0]["raster"]["frame_asset"],
        sequence["frames"][2]
    );
    assert_eq!(
        sampled["layers"][0]["raster"]["asset"],
        sequence["frames"][0]
    );
    video(&["set-span", PROJECT, "motion", "--start", "3", "--end", "4"]);
    assert_eq!(pixel("2"), [0, 0, 0, 0]);
    assert_eq!(pixel("3"), [0, 255, 0, 255]);
    video(&["move-span", PROJECT, "motion", "--start", "1"]);
    assert_eq!(pixel("1"), [0, 255, 0, 255]);
    assert_eq!(
        video(&["inspect", PROJECT, "motion"])["raster"]["sequence"]["start"],
        0
    );
    video(&["clear-span", PROJECT, "motion"]);
    assert_eq!(pixel("0"), [255, 0, 0, 255]);
    assert_eq!(pixel("2"), [0, 0, 255, 255]);
    assert_eq!(pixel("3"), [0, 0, 0, 0]);

    let path = workspace.0.join(PROJECT);
    let persisted = fs::read(&path).unwrap();
    let invalid: &[&[&str]] = &[
        &["place-sequence", PROJECT, "late", "frames", "--start", "4"],
        &[
            "place-sequence",
            PROJECT,
            "late",
            "frames",
            "--if-revision",
            "1",
        ],
        &["place-sequence", PROJECT, "motion", "frames"],
        &["place-sequence", PROJECT, "bad", "frames", "--x", "NaN"],
        &[
            "place-sequence",
            PROJECT,
            "bad",
            "frames",
            "--start",
            "3",
            "--start",
            "2",
        ],
    ];
    for args in invalid {
        workspace.workspace_fails("video", args);
        assert_eq!(fs::read(&path).unwrap(), persisted);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(scene.join("shot_003.png"), scene.join("shot_004.png")).unwrap();
        workspace.workspace_fails("video", &["place-sequence", PROJECT, "linked", "frames"]);
        fs::remove_file(scene.join("shot_004.png")).unwrap();
        std::os::unix::fs::symlink(&scene, workspace.0.join("linked-frames")).unwrap();
        workspace.workspace_fails(
            "video",
            &["place-sequence", PROJECT, "linked", "linked-frames"],
        );
        assert_eq!(fs::read(&path).unwrap(), persisted);
    }
    let oversized = fs::File::create(scene.join("shot_004.png")).unwrap();
    oversized.set_len(16 * 1024 * 1024 + 1).unwrap();
    workspace.workspace_fails("video", &["place-sequence", PROJECT, "too-big", "frames"]);
    assert_eq!(fs::read(&path).unwrap(), persisted);
    video(&["undo", PROJECT, "--if-revision", "5"]);
    assert_eq!(pixel("0"), [0, 0, 0, 0]);
    video(&["redo", PROJECT, "--if-revision", "6"]);
    assert_eq!(pixel("0"), [255, 0, 0, 255]);
}

#[test]
fn video_cut_edits_clamp_and_preview_without_writing_project_history() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let source = workspace.0.join("frames");
    fs::create_dir(&source).unwrap();
    for frame in 0..8 {
        fs::write(
            source.join(format!("frame_{frame}.png")),
            support::photo_png([frame * 30, 20, 90, 255]),
        )
        .unwrap();
    }
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "16"]);
    for (id, start) in [("left", "0"), ("middle", "3"), ("right", "6")] {
        video(&["place-sequence", PROJECT, id, "frames", "--start", start]);
    }
    video(&[
        "apply",
        PROJECT,
        r#"[
          {"op":"set_span","id":"left","start":1,"end":4},
          {"op":"set_span","id":"middle","start":4,"end":7},
          {"op":"set_span","id":"right","start":7,"end":10},
          {"op":"set_key","id":"middle","frame":2,"x":0},
          {"op":"set_key","id":"middle","frame":12,"x":5}
        ]"#,
    ]);
    let help = video(&["help"]);
    for verb in ["slip", "roll", "slide", "preview-edit"] {
        let describe = video(&["describe", verb]);
        assert_eq!(help["commands"][verb], describe["syntax"]);
        assert!(
            describe["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|option| option["name"] == "--if-revision")
        );
    }

    let path = workspace.0.join(PROJECT);
    let original = fs::read(&path).unwrap();
    let slip_change = r#"{"op":"slip","id":"middle","frames":99}"#;
    let preview = video(&["preview-edit", PROJECT, slip_change, "--if-revision", "5"]);
    assert_eq!(preview["revision"], 5);
    assert_eq!(preview["requested_frames"], 99);
    assert_eq!(preview["applied_frames"], 4);
    assert_eq!(preview["min_frames"], -1);
    assert_eq!(preview["max_frames"], 4);
    assert_eq!(preview["layers"][0]["id"], "middle");
    assert_eq!(
        preview["layers"][0]["before"],
        json!({"start":4,"end":7,"source_in":1,"source_out":4})
    );
    assert_eq!(
        preview["layers"][0]["after"],
        json!({"start":4,"end":7,"source_in":5,"source_out":8})
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    let middle_keys = video(&["inspect", PROJECT, "middle"])["keyframes"].clone();
    video(&[
        "slip",
        PROJECT,
        "middle",
        "--frames",
        "99",
        "--if-revision",
        "5",
    ]);
    let slipped = video(&["inspect", PROJECT, "middle"]);
    assert_eq!(slipped["span"], json!({"start":4,"end":7}));
    assert_eq!(slipped["raster"]["sequence"]["start"], -1);
    assert_eq!(slipped["keyframes"], middle_keys);
    video(&["undo", PROJECT, "--if-revision", "6"]);

    let roll_change = r#"{"op":"roll","left":"left","right":"middle","frames":99}"#;
    let roll = video(&["preview-edit", PROJECT, roll_change, "--if-revision", "7"]);
    assert_eq!(roll["min_frames"], -1);
    assert_eq!(roll["max_frames"], 2);
    assert_eq!(roll["applied_frames"], 2);
    assert_eq!(
        roll["layers"][0]["after"],
        json!({"start":1,"end":6,"source_in":1,"source_out":6})
    );
    assert_eq!(
        roll["layers"][1]["after"],
        json!({"start":6,"end":7,"source_in":3,"source_out":4})
    );
    video(&[
        "roll",
        PROJECT,
        "left",
        "middle",
        "--frames",
        "99",
        "--if-revision",
        "7",
    ]);
    assert_eq!(
        video(&["inspect", PROJECT, "middle"])["raster"]["sequence"]["start"],
        3
    );
    assert_eq!(
        video(&["inspect", PROJECT, "middle"])["span"],
        json!({"start":6,"end":7})
    );
    video(&["undo", PROJECT, "--if-revision", "8"]);

    let slide_change = r#"{"op":"slide","left":"left","id":"middle","right":"right","frames":99}"#;
    let slide = video(&["preview-edit", PROJECT, slide_change]);
    assert_eq!(slide["revision"], 9);
    assert_eq!(slide["min_frames"], -1);
    assert_eq!(slide["max_frames"], 2);
    assert_eq!(slide["applied_frames"], 2);
    assert_eq!(
        slide["layers"][1]["after"],
        json!({"start":6,"end":9,"source_in":1,"source_out":4})
    );
    video(&[
        "slide",
        PROJECT,
        "left",
        "middle",
        "right",
        "--frames",
        "99",
        "--if-revision",
        "9",
    ]);
    let middle = video(&["inspect", PROJECT, "middle"]);
    assert_eq!(middle["span"], json!({"start":6,"end":9}));
    assert_eq!(middle["raster"]["sequence"]["start"], 5);
    assert_eq!(middle["keyframes"][0]["frame"], 4);
    assert_eq!(middle["keyframes"][1]["frame"], 14);
    assert_eq!(
        video(&["inspect", PROJECT, "right"])["span"],
        json!({"start":9,"end":10})
    );

    let current = fs::read(&path).unwrap();
    let invalid: &[&[&str]] = &[
        &["preview-edit", PROJECT, slide_change, "--if-revision", "9"],
        &[
            "preview-edit",
            PROJECT,
            r#"{"op":"clear_span","id":"middle"}"#,
        ],
        &["preview-edit", PROJECT, "[]"],
        &["roll", PROJECT, "right", "middle", "--frames", "-1"],
        &["roll", PROJECT, "left", "right", "--frames", "-1"],
        &["slip", PROJECT, "middle", "--frames", "2147483648"],
        &[
            "slide",
            PROJECT,
            "left",
            "middle",
            "right",
            "--frames",
            "0",
            "--if-revision",
            "9",
        ],
    ];
    for args in invalid {
        workspace.workspace_fails("video", args);
        assert_eq!(fs::read(&path).unwrap(), current);
    }
    assert_eq!(
        video(&[
            "slip",
            PROJECT,
            "middle",
            "--frames",
            "0",
            "--if-revision",
            "10"
        ])["revision"],
        11
    );
}

#[test]
fn video_quicktime_exports_motion_jpeg_with_opt_inferred_audio_and_no_clobber() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "32", "--height", "24"]);
    video(&[
        "apply",
        PROJECT,
        r##"[
            {"op":"create","id":"badge","kind":"rectangle","x":0,"y":0,"width":4,"height":4,"fill":"#ff8833"},
            {"op":"set_timeline","fps":12,"frames":4},
            {"op":"set_key","id":"badge","frame":1,"x":4},
            {"op":"set_key","id":"badge","frame":2,"x":15}
        ]"##,
    ]);
    let help = video(&["describe", "render"]);
    assert_eq!(help["quicktime"]["background"]["default"], "#000000");
    assert_eq!(help["quicktime"]["quality"]["default"], 90);
    assert_eq!(help["quicktime"]["maximum_bytes"], 32 * 1024 * 1024);
    assert_eq!(workspace.ok(&["describe", "render"]).get("quicktime"), None);

    let soundless = video(&[
        "render",
        PROJECT,
        "no-session.mov",
        "--from",
        "1",
        "--to",
        "2",
    ]);
    assert_eq!(soundless["audio"], "auto");
    assert!(soundless["audio_track"].is_null());
    assert_eq!(
        support::mov_tracks(&fs::read(workspace.0.join("no-session.mov")).unwrap()),
        [(*b"vide", *b"jpeg")]
    );
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "tone", "tone.wav", "--start", "0"],
    );
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let report = video(&[
        "render",
        PROJECT,
        "clip.MoV",
        "--from",
        "1",
        "--to",
        "2",
        "--scale",
        "2",
        "--quality",
        "75",
        "--board",
        "main",
        "--background",
        "#123456",
    ]);
    assert_eq!(report["revision"], 2);
    assert_eq!(report["format"], "mov");
    assert_eq!(report["from"], 1);
    assert_eq!(report["to"], 2);
    assert_eq!(report["frames"], 2);
    assert_eq!(report["width"], 64);
    assert_eq!(report["height"], 48);
    assert_eq!(report["quality"], 75);
    assert_eq!(
        report["audio_track"],
        json!({"channels":2,"sample_rate":48000,"sample_frames":8000,"bit_depth":16})
    );
    let bytes = fs::read(workspace.0.join("clip.MoV")).unwrap();
    assert_eq!(report["bytes"], bytes.len());
    assert_eq!(
        support::mov_tracks(&bytes),
        [(*b"vide", *b"jpeg"), (*b"soun", *b"sowt")]
    );
    let pipe = workspace
        .workspace_command(
            "video",
            &[
                "render",
                PROJECT,
                "-",
                "--format",
                "mov",
                "--scale",
                "2",
                "--board",
                "main",
                "--from",
                "1",
                "--to",
                "2",
                "--quality",
                "75",
                "--background",
                "#123456",
                "--audio",
                "auto",
            ],
        )
        .output()
        .unwrap();
    assert!(
        pipe.status.success(),
        "{}",
        String::from_utf8_lossy(&pipe.stderr)
    );
    assert_eq!(pipe.stdout, bytes);
    let silent = video(&[
        "render",
        PROJECT,
        "silent.mov",
        "--audio",
        "none",
        "--from",
        "1",
        "--to",
        "2",
    ]);
    assert_eq!(silent["audio"], "none");
    assert!(silent["audio_track"].is_null());
    assert_eq!(
        support::mov_tracks(&fs::read(workspace.0.join("silent.mov")).unwrap()),
        [(*b"vide", *b"jpeg")]
    );

    let invalid: &[&[&str]] = &[
        &["render", PROJECT, "bad.mov", "--frame", "1"],
        &["render", PROJECT, "bad.mov", "--loop", "0"],
        &["render", PROJECT, "bad.mov", "--from", "3", "--to", "2"],
        &["render", PROJECT, "bad.mov", "--to", "4"],
        &["render", PROJECT, "bad.mov", "--audio", "wav"],
        &["render", PROJECT, "bad.mov", "--quality", "101"],
        &["render", PROJECT, "bad.mov", "--quality", "0"],
        &["render", PROJECT, "bad.mov", "--format", "gif"],
        &["render", PROJECT, "bad.png", "--format", "mov"],
        &["render", PROJECT, "bad.png", "--audio", "none"],
        &["render", PROJECT, "clip.MoV"],
    ];
    for args in invalid {
        workspace.workspace_fails("video", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    workspace.fails(&["render", PROJECT, "bad.mov"]);
    workspace.fails(&["render", PROJECT, "-", "--format", "mov"]);
    assert!(!workspace.0.join("bad.mov").exists());
    assert!(!workspace.0.join("bad.png").exists());
    assert_eq!(fs::read(workspace.0.join("clip.MoV")).unwrap(), bytes);
}

#[test]
fn video_imports_quicktime_from_file_and_stream_and_preserves_svg() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "32", "--height", "24"]);
    video(&[
        "apply",
        PROJECT,
        r##"[{"op":"create","id":"badge","kind":"rectangle","x":1,"y":1,"width":8,"height":6,"fill":"#2244aa"},
        {"op":"set_timeline","fps":12,"frames":2},{"op":"set_key","id":"badge","frame":0,"x":1},{"op":"set_key","id":"badge","frame":1,"x":15}]"##,
    ]);
    std::fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "tone", "tone.wav", "--start", "0"],
    );
    video(&["render", PROJECT, "clip.MoV"]);

    let help = video(&["describe", "import"]);
    assert_eq!(
        help["quicktime_import"]["maximum_mov_bytes"],
        32 * 1024 * 1024
    );
    assert_eq!(
        video(&["import", "opened.json", "clip.MoV", "--id", "take"])["revision"],
        0
    );
    let state = video(&["inspect", "opened.json"]);
    assert_eq!(state["timeline"]["frames"], 2);
    assert_eq!(state["timeline"]["fps"], 12.0);
    assert_eq!(state["layers"][0]["id"], "take");
    assert_eq!(
        state["layers"][0]["raster"]["sequence"]["frames"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(state["audio"]["clips"][0]["id"], "soundtrack");

    let bytes = fs::read(workspace.0.join("clip.MoV")).unwrap();
    let mut child = workspace
        .workspace_command("video", &["import", "stream.json", "-", "--format", "mov"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&bytes).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        video(&["inspect", "stream.json"])["layers"][0]["id"],
        "video"
    );

    let original = fs::read(workspace.0.join("opened.json")).unwrap();
    workspace.workspace_fails("video", &["import", "opened.json", "clip.MoV"]);
    assert_eq!(fs::read(workspace.0.join("opened.json")).unwrap(), original);
    fs::write(workspace.0.join("broken.mov"), b"not a movie").unwrap();
    fs::File::create(workspace.0.join("large.mov"))
        .unwrap()
        .set_len(32 * 1024 * 1024 + 1)
        .unwrap();
    fs::write(workspace.0.join("art.svg"), br#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="16"><rect id="mark" width="4" height="5"/></svg>"#).unwrap();
    for args in [
        &["import", "bad.json", "broken.mov"][..],
        &["import", "bad.json", "large.mov"],
        &["import", "bad.json", "art.svg", "--id", "mark"],
        &["import", "bad.json", "clip.MoV", "--format", "mjpeg"],
        &["import", "bad.json", "clip.MoV", "--id", "a", "--id", "b"],
    ] {
        workspace.workspace_fails("video", args);
        assert!(!workspace.0.join("bad.json").exists());
    }
    video(&["import", "vector.json", "art.svg"]);
    assert_eq!(
        video(&["inspect", "vector.json"])["layers"][0]["id"],
        "mark"
    );
    let mut child = workspace
        .workspace_command("video", &["import", "vector-stdin.json", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&fs::read(workspace.0.join("art.svg")).unwrap())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        video(&["inspect", "vector-stdin.json"])["layers"][0]["id"],
        "mark"
    );
}

#[test]
fn audio_only_aaf_from_linked_movie_requires_consent_and_keeps_samples() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    video(&["new", PROJECT, "--width", "24", "--height", "16"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "3"]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    audio(&["place", PROJECT, "tone", "tone.wav", "--start", "0"]);
    video(&["render", PROJECT, "source.mov"]);
    video(&["import", "linked.json", "source.mov"]);
    let project = workspace.0.join("linked.json");
    let before = fs::read(&project).unwrap();
    let plan = audio(&["read-aaf-export", "linked.json"]);
    assert_eq!(plan["picture_sources"], 0);
    assert_eq!(plan["embedded_pcm_sources"], 1);
    assert_eq!(plan["losses"], json!(["picture and sound edit links"]));
    workspace.workspace_fails("audio", &["export-aaf", "linked.json", "sound.aaf"]);
    assert!(!workspace.0.join("sound.aaf").exists());
    audio(&["export-aaf", "linked.json", "sound.aaf", "--allow-loss"]);
    audio(&["import-aaf", "back.json", "sound.aaf", "--tracks", "2"]);
    audio(&["bounce", "linked.json", "before.wav"]);
    audio(&["bounce", "back.json", "after.wav"]);
    assert_eq!(
        fs::read(workspace.0.join("before.wav")).unwrap(),
        fs::read(workspace.0.join("after.wav")).unwrap()
    );
    assert_eq!(before, fs::read(project).unwrap());
}

#[test]
fn video_linked_clips_follow_edits_and_reject_independent_changes() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "24", "--height", "16"]);
    video(&[
        "apply",
        PROJECT,
        r##"[{"op":"create","id":"badge","kind":"rectangle","x":1,"y":1,"width":8,"height":6,"fill":"#4499bb"},
        {"op":"set_timeline","fps":12,"frames":3}]"##,
    ]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "tone", "tone.wav", "--start", "0"],
    );
    video(&["render", PROJECT, "source.mov"]);
    let linked = "linked.json";
    video(&["import", linked, "source.mov"]);
    let describe = video(&["describe", "link"]);
    assert_eq!(
        describe["batch_example"][0],
        json!({"op":"link","id":"video","clip":"soundtrack"})
    );
    assert_eq!(describe["options"][0]["name"], "--if-revision");
    let initial = video(&["inspect", linked]);
    assert_eq!(initial["audio"]["clips"][0]["linked_layer"], "video");

    let path = workspace.0.join(linked);
    let initial_bytes = fs::read(&path).unwrap();
    workspace.workspace_fails("video", &["unlink", linked, "video", "--if-revision", "1"]);
    workspace.workspace_fails("video", &["delete", linked, "video"]);
    workspace.workspace_fails(
        "audio",
        &["move-clip", linked, "soundtrack", "--start", "1"],
    );
    workspace.workspace_fails(
        "video",
        &["set-timeline", linked, "--fps", "24", "--frames", "3"],
    );
    workspace.workspace_fails(
        "video",
        &[
            "apply",
            linked,
            r#"[{"op":"unlink","id":"video"},{"op":"link","id":"video","clip":"missing"}]"#,
        ],
    );
    assert_eq!(fs::read(&path).unwrap(), initial_bytes);

    video(&["select", linked, "video"]);
    video(&["unlink", linked, "@selection", "--if-revision", "1"]);
    assert!(
        video(&["inspect", linked])["audio"]["clips"][0]
            .get("linked_layer")
            .is_none()
    );
    video(&[
        "link",
        linked,
        "@selection",
        "soundtrack",
        "--if-revision",
        "2",
    ]);
    video(&[
        "split-layer",
        linked,
        "video",
        "tail",
        "--frame",
        "1",
        "--if-revision",
        "3",
    ]);
    let split = video(&["inspect", linked]);
    assert_eq!(split["revision"], 4);
    assert_eq!(split["layers"][1]["id"], "tail");
    let clips = split["audio"]["clips"].as_array().unwrap();
    assert_eq!(clips[0]["linked_layer"], "video");
    let tail = clips.iter().find(|clip| clip["id"] == "tail").unwrap();
    assert_eq!(tail["linked_layer"], "tail");
    assert_eq!(tail["start"], 4_000);
    assert_eq!(tail["offset"], 4_000);
    video(&["undo", linked]);
    assert_eq!(
        video(&["inspect", linked])["audio"]["clips"],
        initial["audio"]["clips"]
    );
    workspace.workspace_ok(
        "audio",
        &[
            "set-clip",
            linked,
            "soundtrack",
            "--gain-db",
            "-6",
            "--locked",
            "true",
        ],
    );
    let locked_bytes = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "video",
        &["set-span", linked, "video", "--start", "1", "--end", "3"],
    );
    assert_eq!(fs::read(&path).unwrap(), locked_bytes);
    let mixed = video(&["inspect", linked]);
    assert_eq!(mixed["audio"]["clips"][0]["gain_db"], -6.0);
    assert_eq!(mixed["audio"]["clips"][0]["linked_layer"], "video");
}

#[test]
fn video_ripple_previews_and_commits_sequence_trims_with_shifted_layers() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let source = workspace.0.join("frames");
    fs::create_dir(&source).unwrap();
    for frame in 0..4 {
        fs::write(
            source.join(format!("take{frame}.png")),
            support::photo_png([frame * 60, 20, 90, 255]),
        )
        .unwrap();
    }
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "9"]);
    video(&[
        "place-sequence",
        PROJECT,
        "middle",
        "frames",
        "--start",
        "2",
    ]);
    video(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"later","kind":"rectangle","x":1,"y":1,"width":4,"height":4,"fill":"#227799"},
        {"op":"set_span","id":"later","start":6,"end":8},
        {"op":"set_key","id":"later","frame":7,"x":3},
        {"op":"select","id":"middle"}
    ]"##,
    ]);
    let describe = video(&["describe", "ripple"]);
    assert_eq!(
        describe["batch_example"][0],
        json!({"op":"ripple","id":"middle","edge":"out","frames":-2})
    );
    assert_eq!(video(&["help"])["commands"]["ripple"], describe["syntax"]);
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let cut = r#"{"op":"ripple","id":"@selection","edge":"in","frames":1}"#;
    let preview = video(&["preview-edit", PROJECT, cut, "--if-revision", "3"]);
    assert_eq!(preview["revision"], 3);
    assert_eq!(preview["applied_frames"], 1);
    assert_eq!(preview["timeline"], json!({"before":9,"after":8}));
    assert_eq!(preview["layers"][0]["id"], "middle");
    assert_eq!(
        preview["layers"][0]["after"],
        json!({"start":2,"end":5,"source_in":1,"source_out":4})
    );
    assert_eq!(preview["layers"][1]["id"], "later");
    assert_eq!(preview["layers"][1]["after"], json!({"start":5,"end":7}));
    assert_eq!(fs::read(&path).unwrap(), before);
    for args in [
        &["preview-edit", PROJECT, cut, "--if-revision", "2"][..],
        &[
            "ripple",
            PROJECT,
            "middle",
            "--edge",
            "out",
            "--frames",
            "-1",
            "--if-revision",
            "2",
        ],
        &["ripple", PROJECT, "middle", "--edge", "out", "--edge", "in"],
        &[
            "ripple", PROJECT, "middle", "--frames", "1", "--frames", "0",
        ],
        &[
            "ripple", PROJECT, "middle", "--edge", "mid", "--frames", "1",
        ],
        &[
            "ripple",
            PROJECT,
            "middle",
            "--edge",
            "out",
            "--frames",
            "2147483648",
        ],
        &[
            "ripple", PROJECT, "later", "--edge", "out", "--frames", "-1",
        ],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"ripple","id":"middle","edge":"in","frames":1},{"op":"ripple","id":"missing","edge":"out","frames":-1}]"#,
        ],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"set","id":"later","locked":true},{"op":"ripple","id":"middle","edge":"out","frames":-1}]"#,
        ],
        &[
            "apply",
            PROJECT,
            r#"[{"op":"set_span","id":"later","start":5,"end":8},{"op":"ripple","id":"middle","edge":"out","frames":-1}]"#,
        ],
    ] {
        workspace.workspace_fails("video", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    video(&[
        "ripple",
        PROJECT,
        "@selection",
        "--frames",
        "1",
        "--edge",
        "in",
        "--if-revision",
        "3",
    ]);
    let changed = video(&["inspect", PROJECT]);
    assert_eq!(changed["timeline"]["frames"], 8);
    assert_eq!(changed["layers"][1]["keyframes"][0]["frame"], 6);
    video(&["undo", PROJECT]);
    let restored = video(&["inspect", PROJECT]);
    assert_eq!(restored["timeline"]["frames"], 9);
    assert_eq!(restored["layers"][1]["keyframes"][0]["frame"], 7);
    video(&[
        "ripple", PROJECT, "middle", "--edge", "out", "--frames", "-1",
    ]);
    assert_eq!(
        video(&["inspect", PROJECT])["layers"][0]["span"],
        json!({"start":2,"end":5})
    );
}

#[test]
fn video_prores_is_opt_in_and_missing_helpers_leave_the_destination_untouched() {
    let workspace = Workspace::new();
    workspace.workspace_ok(
        "video",
        &["new", PROJECT, "--width", "24", "--height", "16"],
    );
    workspace.workspace_ok(
        "video",
        &["set-timeline", PROJECT, "--fps", "24", "--frames", "2"],
    );
    let help = workspace.workspace_ok("video", &["describe", "render"]);
    assert_eq!(help["prores"]["default_profile"], "hq");
    let path = workspace.0.join("keep.mov");
    fs::write(&path, b"unmodified").unwrap();
    let run = |args: &[&str]| {
        let output = workspace
            .workspace_command("video", args)
            .env("LIRIS_FFMPEG", workspace.0.join("missing-ffmpeg"))
            .output()
            .unwrap();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };
    assert!(run(&["render", PROJECT, "keep.mov", "--alpha", "false"]).contains("--format prores"));
    assert!(
        run(&[
            "render",
            PROJECT,
            "keep.mov",
            "--format",
            "prores",
            "--if-revision",
            "0"
        ])
        .contains("revision")
    );
    assert!(
        run(&[
            "render",
            PROJECT,
            "absent.mov",
            "--format",
            "prores",
            "--if-revision",
            "1"
        ])
        .contains("requires local ffmpeg and ffprobe")
    );
    assert_eq!(fs::read(&path).unwrap(), b"unmodified");
    assert!(!workspace.0.join("absent.mov").exists());
    workspace.workspace_ok("video", &["render", PROJECT, "native.mov"]);
    assert_eq!(
        support::mov_tracks(&fs::read(workspace.0.join("native.mov")).unwrap())[0].1,
        *b"jpeg"
    );
}

#[test]
fn video_place_mov_keeps_handles_and_linked_sound_in_one_revision() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", "source.json", "--width", "24", "--height", "16"]);
    video(&[
        "apply",
        "source.json",
        r##"[
        {"op":"create","id":"badge","kind":"rectangle","x":1,"y":1,"width":5,"height":4,"fill":"#4499bb"},
        {"op":"set_timeline","fps":12,"frames":4},
        {"op":"set_key","id":"badge","frame":0,"x":1},
        {"op":"set_key","id":"badge","frame":3,"x":12}
    ]"##,
    ]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", "source.json", "tone", "tone.wav", "--start", "0"],
    );
    video(&["render", "source.json", "source.MOV"]);
    video(&["render", "source.json", "single.mov", "--to", "0"]);
    video(&["new", PROJECT, "--width", "32", "--height", "20"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "3"]);
    let help = video(&["describe", "place-mov"]);
    assert_eq!(
        help["quicktime_placement"]["maximum_input_bytes"],
        32 * 1024 * 1024
    );
    let path = workspace.0.join(PROJECT);
    let initial = fs::read(&path).unwrap();
    for args in [
        &[
            "place-mov",
            PROJECT,
            "take",
            "source.MOV",
            "--if-revision",
            "0",
        ][..],
        &[
            "place-mov",
            PROJECT,
            "take",
            "source.MOV",
            "--from",
            "2",
            "--to",
            "1",
        ],
        &["place-mov", PROJECT, "take", "single.mov"],
        &[
            "place-mov",
            PROJECT,
            "take",
            "source.MOV",
            "--silent",
            "--silent",
        ],
        &["place-mov", PROJECT, "take", "source.MOV", "--start", "-1"],
        &[
            "place-mov",
            PROJECT,
            "take",
            "source.MOV",
            "--start",
            "1",
            "--start",
            "2",
        ],
    ] {
        workspace.workspace_fails("video", args);
        assert_eq!(fs::read(&path).unwrap(), initial);
    }
    let result = video(&[
        "place-mov",
        PROJECT,
        "take",
        "source.MOV",
        "--to",
        "2",
        "--from",
        "1",
        "--start",
        "4",
        "--if-revision",
        "1",
    ]);
    assert_eq!(result, json!({"revision":2,"action":"place-mov"}));
    let state = video(&["inspect", PROJECT]);
    assert_eq!(state["timeline"]["frames"], 6);
    assert_eq!(state["selection"], "take");
    let layer = &state["layers"][0];
    assert_eq!(layer["span"], json!({"start":4,"end":6}));
    assert_eq!(layer["raster"]["sequence"]["start"], 3);
    assert_eq!(
        layer["raster"]["sequence"]["frames"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(layer["width"], 24.0);
    assert_eq!(layer["height"], 16.0);
    let sound = &state["audio"]["clips"][0];
    assert_eq!(sound["id"], "take");
    assert_eq!(sound["linked_layer"], "take");
    assert_eq!(sound["start"], 16_000);
    assert_eq!(sound["offset"], 4_000);
    assert_eq!(sound["length"], 8_000);
    video(&["undo", PROJECT]);
    let undone = video(&["inspect", PROJECT]);
    assert_eq!(undone["timeline"]["frames"], 3);
    assert_eq!(undone["layers"], json!([]));
    assert!(undone.get("audio").is_none());

    let mut child = workspace
        .workspace_command(
            "video",
            &[
                "place-mov",
                PROJECT,
                "silent",
                "-",
                "--silent",
                "--from",
                "1",
                "--to",
                "1",
                "--if-revision",
                "3",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&fs::read(workspace.0.join("source.MOV")).unwrap())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let silent = video(&["inspect", PROJECT]);
    assert_eq!(silent["selection"], "silent");
    assert_eq!(silent["layers"][0]["span"], json!({"start":0,"end":1}));
    assert!(silent.get("audio").is_none());
    video(&["new", "other.json", "--width", "24", "--height", "16"]);
    video(&["set-timeline", "other.json", "--fps", "24", "--frames", "3"]);
    let other = workspace.0.join("other.json");
    let different_fps = fs::read(&other).unwrap();
    workspace.workspace_fails(
        "video",
        &["place-mov", "other.json", "take", "source.MOV", "--silent"],
    );
    assert_eq!(fs::read(&other).unwrap(), different_fps);

    video(&["set-timeline", "other.json", "--fps", "12", "--frames", "3"]);
    fs::write(workspace.0.join("other.wav"), support::pulse_wav(2, 44_100)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", "other.json", "tone", "other.wav", "--start", "0"],
    );
    let different_sample_rate = fs::read(&other).unwrap();
    workspace.workspace_fails("video", &["place-mov", "other.json", "take", "source.MOV"]);
    assert_eq!(fs::read(&other).unwrap(), different_sample_rate);
    video(&["place-mov", "other.json", "take", "source.MOV", "--silent"]);
    assert_eq!(
        video(&["inspect", "other.json"])["audio"]["clips"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn video_lanes_projects_shared_timings_without_editing_the_project() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    workspace.workspace_fails("video", &["lanes", PROJECT]);
    let source = workspace.0.join("frames");
    fs::create_dir(&source).unwrap();
    for frame in 0..4 {
        fs::write(
            source.join(format!("take{frame}.png")),
            support::photo_png([frame * 60, 20, 90, 255]),
        )
        .unwrap();
    }
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "8"]);
    video(&["place-sequence", PROJECT, "shot", "frames", "--start", "1"]);
    video(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"set_span","id":"shot","start":2,"end":5},
        {"op":"create","id":"over","kind":"rectangle","x":1,"y":1,"width":4,"height":4,"fill":"#227799"},
        {"op":"set_span","id":"over","start":3,"end":6},
        {"op":"set","id":"over","visible":false,"locked":true},
        {"op":"create","id":"static","kind":"rectangle","x":2,"y":2,"width":4,"height":4,"fill":"#993311"}
    ]"##,
    ]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "late", "tone.wav", "--start", "40000"],
    );
    let path = workspace.0.join(PROJECT);
    let original = fs::read(&path).unwrap();
    let describe = video(&["describe", "lanes"]);
    assert_eq!(describe["options"][0]["name"], "--if-revision");
    assert!(describe.get("timeline_lanes").is_some());
    let lanes = video(&["lanes", PROJECT, "--if-revision", "4"]);
    assert_eq!(lanes, video(&["lanes", PROJECT]));
    assert_eq!(lanes["revision"], 4);
    assert_eq!(lanes["frames"], 8);
    assert_eq!(lanes["fps"], 12.0);
    assert_eq!(lanes["sample_rate"], 48_000);
    assert_eq!(
        lanes["video"],
        json!([
            {"lane":1,"id":"shot","start":2,"end":5,"source_in":1,"source_out":4,"locked":false,"visible":true},
            {"lane":2,"id":"over","start":3,"end":6,"locked":true,"visible":false}
        ])
    );
    assert_eq!(lanes["audio"][0]["id"], "late");
    assert_eq!(lanes["audio"][0]["lane"], 1);
    assert_eq!(lanes["audio"][0]["start"], 10);
    assert_eq!(lanes["audio"][0]["end"], 13);
    assert_eq!(lanes["audio"][0]["sample_start"], 40_000);
    assert_eq!(lanes["audio"][0].get("linked_layer"), Some(&Value::Null));
    workspace.workspace_fails("video", &["lanes", PROJECT, "--if-revision", "3"]);
    workspace.workspace_fails("video", &["lanes", PROJECT, "extra"]);
    workspace.fails(&["lanes", PROJECT]);
    assert_eq!(fs::read(path).unwrap(), original);
}

#[test]
fn video_lanes_and_bounce_share_integral_ntsc_sample_boundaries() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    let fps = (24_000.0_f64 / 1001.0).to_string();
    video(&["set-timeline", PROJECT, "--fps", &fps, "--frames", "8"]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "tone", "tone.wav", "--start", "2002"],
    );
    let audio = video(&["lanes", PROJECT])["audio"][0].clone();
    assert_eq!(audio["sample_start"], 2_002);
    assert_eq!(audio["start"], 1);
    let bounce = video(&["bounce", PROJECT, "first.wav", "--from", "0", "--to", "0"]);
    assert_eq!(bounce["start"], 0);
    assert_eq!(bounce["end"], 2_002);
    assert_eq!(
        fs::read(workspace.0.join("first.wav")).unwrap().len(),
        44 + 2_002 * 4
    );
}

#[test]
fn video_span_preview_matches_committed_linked_offsets_without_writing() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", "source.json", "--width", "24", "--height", "16"]);
    video(&[
        "set-timeline",
        "source.json",
        "--fps",
        "12",
        "--frames",
        "4",
    ]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", "source.json", "tone", "tone.wav", "--start", "0"],
    );
    video(&["render", "source.json", "source.mov"]);
    video(&["import", PROJECT, "source.mov"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "8"]);
    video(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"set_span","id":"video","start":1,"end":3},
        {"op":"set_key","id":"video","frame":1,"x":7},
        {"op":"select","id":"video"}
    ]"#,
    ]);
    let help = video(&["describe", "preview-edit"]);
    assert_eq!(help["span_preview"]["move_example"]["op"], "move_span");
    assert_eq!(help["span_preview"]["trim_example"]["op"], "set_span");
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let move_op = r#"{"op":"move_span","id":"@selection","start":2}"#;
    let trim_op = r#"{"op":"set_span","id":"video","start":2,"end":3}"#;
    let preview = video(&["preview-edit", PROJECT, move_op, "--if-revision", "2"]);
    assert_eq!(preview["revision"], 2);
    assert_eq!(preview["op"], "move_span");
    assert_eq!(
        preview["layers"][0],
        json!({"id":"video","key_shift":1,
        "before":{"start":1,"end":3,"source_in":1,"source_out":3},
        "after":{"start":2,"end":4,"source_in":1,"source_out":3}})
    );
    assert_eq!(
        preview["audio"][0],
        json!({"id":"soundtrack","linked_layer":"video",
        "before":{"start":4000,"offset":4000,"length":8000},
        "after":{"start":8000,"offset":4000,"length":8000}})
    );
    let trim = video(&["preview-edit", PROJECT, trim_op]);
    assert_eq!(trim["op"], "set_span");
    assert_eq!(trim["layers"][0]["key_shift"], 0);
    assert_eq!(
        trim["layers"][0]["after"],
        json!({"start":2,"end":3,"source_in":2,"source_out":3})
    );
    assert_eq!(
        trim["audio"][0]["after"],
        json!({"start":8000,"offset":8000,"length":4000})
    );
    workspace.workspace_fails(
        "video",
        &["preview-edit", PROJECT, move_op, "--if-revision", "1"],
    );
    workspace.workspace_fails(
        "video",
        &[
            "preview-edit",
            PROJECT,
            r#"{"op":"move_span","id":"video","start":8}"#,
        ],
    );
    workspace.workspace_fails(
        "video",
        &[
            "preview-edit",
            PROJECT,
            r#"{"op":"set_span","id":"video","start":3,"end":6}"#,
        ],
    );
    workspace.workspace_fails(
        "video",
        &[
            "apply",
            PROJECT,
            r#"[
        {"op":"move_span","id":"video","start":2},
        {"op":"set_span","id":"video","start":3,"end":3}
    ]"#,
        ],
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    video(&[
        "move-span",
        PROJECT,
        "@selection",
        "--start",
        "2",
        "--if-revision",
        "2",
    ]);
    let state = video(&["inspect", PROJECT]);
    assert_eq!(state["layers"][0]["span"], json!({"start":2,"end":4}));
    assert_eq!(state["layers"][0]["keyframes"][0]["frame"], 2);
    for field in ["start", "offset", "length"] {
        assert_eq!(
            state["audio"]["clips"][0][field],
            preview["audio"][0]["after"][field]
        );
    }
}

#[test]
fn video_export_otio_packages_full_sources_without_overwriting_or_editing() {
    use std::io::Read;
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let source = workspace.0.join("frames");
    fs::create_dir(&source).unwrap();
    for frame in 0..4 {
        fs::write(
            source.join(format!("take{frame}.png")),
            support::photo_png([frame * 60, 20, 90, 255]),
        )
        .unwrap();
    }
    video(&["new", PROJECT, "--width", "2", "--height", "2"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "8"]);
    video(&["place-sequence", PROJECT, "first", "frames", "--start", "1"]);
    video(&[
        "place-sequence",
        PROJECT,
        "second",
        "frames",
        "--start",
        "4",
    ]);
    video(&["set-span", PROJECT, "first", "--start", "2", "--end", "4"]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "tone", "tone.wav", "--start", "8000"],
    );
    let help = video(&["describe", "export-otio"]);
    assert_eq!(help["opentimelineio"]["maximum_bytes"], 64 * 1024 * 1024);
    assert_eq!(help["options"][0]["name"], "--if-revision");
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let report = video(&["export-otio", PROJECT, "cut.otio.zip", "--if-revision", "5"]);
    assert_eq!(report["format"], "otio");
    assert_eq!(report["revision"], 5);
    let bytes = fs::read(workspace.0.join("cut.otio.zip")).unwrap();
    assert_eq!(report["bytes"], bytes.len());
    let output = workspace
        .workspace_command("video", &["export-otio", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, bytes);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut names: Vec<_> = zip.file_names().map(Result::unwrap).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["media/audio-1.wav", "media/clip-1.mov", "timeline.otio"]
    );
    let manifest: Value = serde_json::from_reader(zip.by_name("timeline.otio").unwrap()).unwrap();
    assert_eq!(manifest["OTIO_SCHEMA"], "Timeline.1");
    let tracks = manifest["tracks"]["children"].as_array().unwrap();
    assert_eq!(tracks.len(), 2);
    let clips: Vec<_> = tracks[0]["children"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|child| child["OTIO_SCHEMA"] == "Clip.2")
        .collect();
    assert_eq!(clips.len(), 2);
    assert_eq!(
        clips[0]["source_range"]["start_time"]["value"].as_f64(),
        Some(1.0)
    );
    let media = &clips[0]["media_references"]["DEFAULT_MEDIA"];
    assert_eq!(media["target_url"], "media/clip-1.mov");
    assert_eq!(
        media["available_range"]["duration"]["value"].as_f64(),
        Some(4.0)
    );
    let mut wav = Vec::new();
    zip.by_name("media/audio-1.wav")
        .unwrap()
        .read_to_end(&mut wav)
        .unwrap();
    assert_eq!(wav, support::pulse_wav(2, 48_000));
    let mut mov = Vec::new();
    zip.by_name("media/clip-1.mov")
        .unwrap()
        .read_to_end(&mut mov)
        .unwrap();
    assert_eq!(support::mov_tracks(&mov), [(*b"vide", *b"jpeg")]);
    for args in [
        &["export-otio", PROJECT, "cut.otio.zip"][..],
        &["export-otio", PROJECT, "stale.zip", "--if-revision", "4"],
        &["export-otio", PROJECT, "wrong.otio"],
    ] {
        workspace.workspace_fails("video", args);
    }
    workspace.fails(&["export-otio", PROJECT, "-"]);
    assert!(!workspace.0.join("stale.zip").exists());
    assert!(!workspace.0.join("wrong.otio").exists());
    assert_eq!(fs::read(workspace.0.join("cut.otio.zip")).unwrap(), bytes);
    assert_eq!(fs::read(&path).unwrap(), before);

    video(&["set-key", PROJECT, "first", "--frame", "2", "--x", "1"]);
    let unsupported = fs::read(&path).unwrap();
    workspace.workspace_fails("video", &["export-otio", PROJECT, "unsupported.zip"]);
    assert!(!workspace.0.join("unsupported.zip").exists());
    assert_eq!(fs::read(path).unwrap(), unsupported);
}

#[test]
fn video_imports_otio_from_zip_file_or_stdin_without_clobber() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "2", "--height", "2"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "8"]);
    let source = workspace.0.join("frames");
    fs::create_dir(&source).unwrap();
    for frame in 0..4 {
        fs::write(
            source.join(format!("take{frame}.png")),
            support::photo_png([frame * 60, 20, 90, 255]),
        )
        .unwrap();
    }
    video(&["place-sequence", PROJECT, "take", "frames", "--start", "1"]);
    video(&["set-span", PROJECT, "take", "--start", "2", "--end", "4"]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "tone", "tone.wav", "--start", "8000"],
    );
    video(&["export-otio", PROJECT, "cut.OTIO.ZIP"]);
    let package = fs::read(workspace.0.join("cut.OTIO.ZIP")).unwrap();
    let help = video(&["describe", "import"]);
    assert_eq!(help["otio_import"]["maximum_input_bytes"], 64 * 1024 * 1024);
    assert_eq!(help["otio_import"]["media_type"], "application/zip");

    assert_eq!(
        video(&["import", "reopened.json", "cut.OTIO.ZIP"]),
        json!({"revision":0,"action":"import"})
    );
    let file = video(&["inspect", "reopened.json"]);
    assert_eq!(file["timeline"]["frames"], 8);
    assert_eq!(file["layers"][0]["span"], json!({"start":2,"end":4}));
    assert_eq!(
        file["layers"][0]["raster"]["sequence"]["frames"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(file["audio"]["clips"][0]["start"], 8_000);
    let mut child = workspace
        .workspace_command("video", &["import", "piped.json", "-", "--format", "otio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&package).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(video(&["inspect", "piped.json"]), file);

    let path = workspace.0.join("reopened.json");
    let before = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "video",
        &[
            "import",
            "reopened.json",
            "cut.OTIO.ZIP",
            "--format",
            "otio",
        ],
    );
    workspace.workspace_fails(
        "video",
        &["import", "invalid.json", "cut.OTIO.ZIP", "--id", "invalid"],
    );
    workspace.workspace_fails(
        "video",
        &[
            "import",
            "invalid.json",
            "cut.OTIO.ZIP",
            "--if-revision",
            "0",
        ],
    );
    assert_eq!(fs::read(path).unwrap(), before);
    for bytes in [33 * 1024 * 1024, 64 * 1024 * 1024 + 1] {
        fs::File::create(workspace.0.join("invalid.zip"))
            .unwrap()
            .set_len(bytes)
            .unwrap();
        let outcome = workspace
            .workspace_command("video", &["import", "invalid.json", "invalid.zip"])
            .output()
            .unwrap();
        assert!(!outcome.status.success());
        let error: Value = serde_json::from_slice(&outcome.stderr).unwrap();
        let limit_error = error["error"].as_str().unwrap().contains("input exceeds");
        assert_eq!(limit_error, bytes > 64 * 1024 * 1024, "{error}");
        assert!(!workspace.0.join("invalid.json").exists());
    }
}

#[test]
fn video_imports_flat_otio_with_explicit_movie_sound_and_wav() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "16", "--height", "12"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "4"]);
    let wav = support::pulse_wav(2, 48_000);
    fs::write(workspace.0.join("tone.wav"), &wav).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "tone", "tone.wav", "--start", "0"],
    );
    video(&["render", PROJECT, "source.mov"]);
    video(&["render", PROJECT, "silent.mov", "--audio", "none"]);
    let movie = fs::read(workspace.0.join("source.mov")).unwrap();
    let silent = fs::read(workspace.0.join("silent.mov")).unwrap();
    let time = |value| json!({"OTIO_SCHEMA":"RationalTime.1","value":value,"rate":12.0});
    let range = |start, duration| json!({"OTIO_SCHEMA":"TimeRange.1","start_time":time(start),"duration":time(duration)});
    let clip = |name, url, start, len, available| {
        json!({
            "OTIO_SCHEMA":"Clip.2","name":name,"source_range":range(start,len),
            "active_media_reference_key":"DEFAULT_MEDIA",
            "media_references":{"DEFAULT_MEDIA":{"OTIO_SCHEMA":"ExternalReference.1",
                "target_url":url,"available_range":range(0,available)}}
        })
    };
    let package = |audio_source, filename, linked| {
        let mut document = json!({
            "OTIO_SCHEMA":"Timeline.1","name":"Plain edit","tracks":{"OTIO_SCHEMA":"Stack.1","children":[
                {"OTIO_SCHEMA":"Track.1","kind":"Video","children":[clip("Picture","media/picture.mov",1,2,4)]},
                {"OTIO_SCHEMA":"Track.1","kind":"Audio","children":[
                    clip("Movie audio", audio_source, 1, 2, 4),
                    clip("WAV audio", "media/bed.wav", 0, 1, 3)
                ]}
            ]}
        });
        if linked {
            for track in document["tracks"]["children"].as_array_mut().unwrap() {
                track["children"][0]["metadata"] = json!({"filmcraft":{"link":1}});
            }
        }
        let mut zip = zip::ZipWriter::new(fs::File::create(workspace.0.join(filename)).unwrap());
        for (path, bytes) in [
            ("timeline.otio", document.to_string().as_bytes()),
            ("media/picture.mov", &movie),
            ("media/bed.wav", &wav),
        ] {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        if audio_source == "media/silent.mov" {
            zip.start_file("media/silent.mov", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&silent).unwrap();
        }
        zip.finish().unwrap();
    };
    package("media/picture.mov", "plain.otio.zip", false);
    video(&["import", "plain.json", "plain.otio.zip"]);
    let state = video(&["inspect", "plain.json"]);
    assert_eq!(state["width"], 16);
    assert_eq!(state["height"], 12);
    assert_eq!(state["timeline"]["frames"], 3);
    assert_eq!(state["layers"][0]["span"], json!({"start":0,"end":2}));
    let audio = state["audio"]["clips"].as_array().unwrap();
    assert_eq!(audio.len(), 2);
    assert_eq!(audio[0]["offset"], 4_000);
    assert_eq!(audio[0]["start"], 0);
    assert_eq!(audio[0]["length"], 8_000);
    assert_eq!(audio[1]["offset"], 0);
    assert_eq!(audio[1]["start"], 8_000);
    assert_eq!(audio[1]["length"], 4_000);
    assert!(audio.iter().all(|clip| clip.get("linked_layer").is_none()));

    package("media/picture.mov", "linked.otio.zip", true);
    video(&["import", "linked.json", "linked.otio.zip"]);
    let linked = video(&["inspect", "linked.json"]);
    assert_eq!(
        linked["audio"]["clips"][0]["linked_layer"],
        linked["layers"][0]["id"]
    );
    assert!(linked["audio"]["clips"][1].get("linked_layer").is_none());

    package("media/silent.mov", "wrong.otio.zip", false);
    workspace.workspace_fails("video", &["import", "failed.json", "wrong.otio.zip"]);
    assert!(!workspace.0.join("failed.json").exists());
}

#[test]
fn video_export_fcpxml_packages_linked_sources_and_preserves_existing_outputs() {
    use std::io::Read;
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", "source.json", "--width", "16", "--height", "12"]);
    video(&[
        "set-timeline",
        "source.json",
        "--fps",
        "12",
        "--frames",
        "4",
    ]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", "source.json", "tone", "tone.wav", "--start", "0"],
    );
    video(&["render", "source.json", "source.mov"]);
    video(&["import", PROJECT, "source.mov"]);
    video(&["set-span", PROJECT, "video", "--start", "1", "--end", "3"]);
    let independent = support::pulse_wav(1, 48_000);
    fs::write(workspace.0.join("independent.wav"), &independent).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "bed", "independent.wav", "--start", "0"],
    );

    let describe = video(&["describe", "export-fcpxml"]);
    assert_eq!(describe["fcpxml"]["maximum_bytes"], 64 * 1024 * 1024);
    assert_eq!(describe["options"][0]["name"], "--if-revision");
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let report = video(&[
        "export-fcpxml",
        PROJECT,
        "cut.fcpxml.zip",
        "--if-revision",
        "2",
    ]);
    assert_eq!(report["revision"], 2);
    assert_eq!(report["format"], "fcpxml");
    let bytes = fs::read(workspace.0.join("cut.fcpxml.zip")).unwrap();
    assert_eq!(report["bytes"], bytes.len());
    let raw = workspace
        .workspace_command("video", &["export-fcpxml", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(
        raw.status.success(),
        "{}",
        String::from_utf8_lossy(&raw.stderr)
    );
    assert_eq!(raw.stdout, bytes);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let mut names: Vec<_> = zip.file_names().map(Result::unwrap).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        ["media/audio-1.wav", "media/clip-1.mov", "timeline.fcpxml"]
    );
    let mut xml = String::new();
    zip.by_name("timeline.fcpxml")
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    let document = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(document.root_element().tag_name().name(), "fcpxml");
    let mut urls: Vec<_> = document
        .descendants()
        .filter_map(|node| node.attribute("src"))
        .collect();
    urls.sort_unstable();
    assert_eq!(urls, ["media/audio-1.wav", "media/clip-1.mov"]);
    let mut movie = Vec::new();
    zip.by_name("media/clip-1.mov")
        .unwrap()
        .read_to_end(&mut movie)
        .unwrap();
    assert_eq!(
        support::mov_tracks(&movie),
        [(*b"vide", *b"jpeg"), (*b"soun", *b"sowt")]
    );
    fs::write(workspace.0.join("full.mov"), movie).unwrap();
    video(&["import", "source-full.json", "full.mov"]);
    assert_eq!(
        video(&["inspect", "source-full.json"])["timeline"]["frames"],
        4
    );
    let mut wav = Vec::new();
    zip.by_name("media/audio-1.wav")
        .unwrap()
        .read_to_end(&mut wav)
        .unwrap();
    assert_eq!(wav, independent);

    for args in [
        &["export-fcpxml", PROJECT, "cut.fcpxml.zip"][..],
        &["export-fcpxml", PROJECT, "stale.zip", "--if-revision", "1"],
        &["export-fcpxml", PROJECT, "wrong.fcpxml"],
        &["export-fcpxml", PROJECT, "unknown.zip", "--frame", "0"],
    ] {
        workspace.workspace_fails("video", args);
    }
    workspace.fails(&["export-fcpxml", PROJECT, "-"]);
    assert_eq!(fs::read(workspace.0.join("cut.fcpxml.zip")).unwrap(), bytes);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(!workspace.0.join("stale.zip").exists());
    assert!(!workspace.0.join("wrong.fcpxml").exists());
    assert!(!workspace.0.join("unknown.zip").exists());

    let help = video(&["describe", "import"]);
    assert_eq!(
        help["timeline_import"]["formats"],
        json!(["otio", "fcpxml"])
    );
    assert_eq!(
        help["timeline_import"]["maximum_input_bytes"],
        64 * 1024 * 1024
    );
    fs::write(workspace.0.join("generic.zip"), &bytes).unwrap();
    assert_eq!(
        video(&["import", "reopened.json", "generic.zip"]),
        json!({"revision":0,"action":"import"})
    );
    let reopened = video(&["inspect", "reopened.json"]);
    assert_eq!(reopened["timeline"]["frames"], 4);
    assert_eq!(reopened["layers"][0]["span"], json!({"start":1,"end":3}));
    assert_eq!(
        reopened["layers"][0]["raster"]["sequence"]["frames"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let audio = reopened["audio"]["clips"].as_array().unwrap();
    assert_eq!(audio.len(), 2);
    assert!(
        audio
            .iter()
            .any(|clip| clip["linked_layer"] == reopened["layers"][0]["id"])
    );
    assert!(audio.iter().any(|clip| clip.get("linked_layer").is_none()));
    let mut child = workspace
        .workspace_command(
            "video",
            &["import", "piped.json", "-", "--format", "fcpxml"],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&bytes).unwrap();
    let imported = child.wait_with_output().unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    assert_eq!(video(&["inspect", "piped.json"]), reopened);
    workspace.workspace_fails("video", &["import", "reopened.json", "generic.zip"]);
    assert_eq!(video(&["inspect", "reopened.json"]), reopened);
    workspace.workspace_fails(
        "video",
        &["import", "wrong.json", "generic.zip", "--format", "otio"],
    );
    assert!(!workspace.0.join("wrong.json").exists());

    let mut zip = zip::ZipWriter::new(fs::File::create(workspace.0.join("ambiguous.zip")).unwrap());
    for (name, contents) in [("timeline.otio", "{}"), ("timeline.fcpxml", "<fcpxml/>")] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(contents.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let ambiguous = workspace
        .workspace_command("video", &["import", "retry.json", "ambiguous.zip"])
        .output()
        .unwrap();
    assert!(!ambiguous.status.success());
    let error: Value = serde_json::from_slice(&ambiguous.stderr).unwrap();
    assert!(
        error["error"]
            .as_str()
            .unwrap()
            .contains("exactly one root timeline")
    );
    assert!(!workspace.0.join("retry.json").exists());
    video(&["import", "retry.json", "generic.zip"]);
    assert_eq!(video(&["inspect", "retry.json"]), reopened);

    video(&["set-key", PROJECT, "video", "--frame", "1", "--x", "1"]);
    workspace.workspace_fails("video", &["export-fcpxml", PROJECT, "unsupported.zip"]);
    assert!(!workspace.0.join("unsupported.zip").exists());
}

#[test]
fn photo_heal_blends_local_tones_from_locked_sample_and_is_undoable() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let help = photo(&["describe", "heal"]);
    assert_eq!(help["options"], photo(&["describe", "clone"])["options"]);
    assert_eq!(help["exactly_one_of"], json!(["--source", "--offset"]));
    assert_eq!(help["batch_example"][0]["op"], "heal");
    assert!(
        photo(&["describe", "apply"])["operations"]
            .as_array()
            .unwrap()
            .contains(&json!("heal"))
    );
    fs::write(workspace.0.join("blemish.png"), support::heal_png(true)).unwrap();
    fs::write(workspace.0.join("sample.png"), support::heal_png(false)).unwrap();
    photo(&["import", PROJECT, "blemish.png", "--id", "target"]);
    photo(&[
        "place",
        PROJECT,
        "sample",
        "sample.png",
        "--x",
        "80",
        "--y",
        "0",
    ]);
    photo(&[
        "apply",
        PROJECT,
        r#"[{"op":"set","id":"sample","locked":true},{"op":"select","id":"target"}]"#,
    ]);
    let before = photo(&["inspect", PROJECT]);
    let path = workspace.0.join(PROJECT);
    let bytes = fs::read(&path).unwrap();
    let points = "[[20.5,20.5]]";
    for args in [
        &["heal", PROJECT, "target", "--points", points][..],
        &[
            "heal", PROJECT, "target", "--points", points, "--source", "20,20", "--offset", "0,0",
        ],
        &[
            "heal",
            PROJECT,
            "target",
            "--points",
            points,
            "--offset",
            "0,0",
            "--source-layer",
            "missing",
        ],
        &[
            "heal", PROJECT, "target", "--points", points, "--source", "NaN,1",
        ],
        &[
            "heal", PROJECT, "target", "--points", points, "--offset", "0,0", "--mode", "normal",
        ],
        &[
            "heal",
            PROJECT,
            "target",
            "--points",
            points,
            "--offset",
            "0,0",
            "--if-revision",
            "1",
        ],
        &[
            "heal", PROJECT, "sample", "--points", points, "--offset", "0,0",
        ],
    ] {
        workspace.workspace_fails("photo", args);
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    let healed = photo(&[
        "heal",
        PROJECT,
        "@selection",
        "--points",
        points,
        "--source",
        "19.5,20.5",
        "--source-layer",
        "sample",
        "--size",
        "18",
        "--if-revision",
        "2",
    ]);
    assert_eq!(healed, json!({"revision":3,"action":"heal"}));
    let after = photo(&["inspect", PROJECT]);
    assert_eq!(
        after["layers"][1]["raster"]["asset"],
        before["layers"][1]["raster"]["asset"]
    );
    assert_ne!(
        after["layers"][0]["raster"]["asset"],
        before["layers"][0]["raster"]["asset"]
    );
    let rendered = workspace
        .workspace_command("photo", &["render", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(rendered.status.success());
    let (width, height, pixels) = decode_rgba_png(&rendered.stdout);
    assert_eq!((width, height), (40, 40));
    let center = (20 * 40 + 20) * 4;
    assert_eq!(&pixels[center..center + 4], &[160, 160, 160, 255]);
    photo(&["undo", PROJECT, "--if-revision", "3"]);
    assert_eq!(photo(&["inspect", PROJECT])["layers"], before["layers"]);
}

#[test]
fn photo_repair_removes_a_blemish_with_shared_brush_flags_and_undo() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let source = support::heal_png(true);
    fs::write(workspace.0.join("blemish.png"), &source).unwrap();
    photo(&["import", PROJECT, "blemish.png", "--id", "target"]);
    let help = photo(&["describe", "repair"]);
    assert_eq!(help["batch_example"][0]["op"], "repair");
    assert_eq!(help["methods"]["default"], "content-aware");
    let method = help["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|option| option["name"] == "--method")
        .unwrap();
    assert_eq!(
        method["values"],
        json!(["content-aware", "proximity", "texture"])
    );
    let options: Vec<_> = help["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|option| option["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        options,
        [
            "--points",
            "--size",
            "--hardness",
            "--opacity",
            "--flow",
            "--spacing",
            "--method",
            "--preserve-edges",
            "--pressure",
            "--if-revision"
        ]
    );
    assert!(
        photo(&["describe", "apply"])["operations"]
            .as_array()
            .unwrap()
            .contains(&json!("repair"))
    );

    let path = workspace.0.join(PROJECT);
    let saved = fs::read(&path).unwrap();
    let before = photo(&["inspect", PROJECT]);
    let rendered = || {
        let output = workspace
            .workspace_command("photo", &["render", PROJECT, "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout).2
    };
    let original = rendered();
    let spot = (20 * 40 + 20) * 4;
    assert_eq!(&original[spot..spot + 4], &[30, 30, 30, 255]);
    let points = "[[20.5,20.5]]";
    for (flag, value) in [
        ("--source", "4,4"),
        ("--offset", "2,2"),
        ("--source-layer", "target"),
        ("--color", "#ffffff"),
        ("--mode", "normal"),
        ("--method", "unknown"),
        ("--preserve-edges", "true"),
        ("--preserve-edges", "yes"),
        ("--if-revision", "1"),
    ] {
        workspace.workspace_fails(
            "photo",
            &["repair", PROJECT, "target", "--points", points, flag, value],
        );
        assert_eq!(fs::read(&path).unwrap(), saved);
    }
    let report = photo(&[
        "repair",
        PROJECT,
        "@selection",
        "--points",
        points,
        "--size",
        "12",
        "--hardness",
        "1",
        "--spacing",
        "0.25",
        "--pressure",
        "none",
        "--flow",
        "1",
        "--opacity",
        "1",
        "--if-revision",
        "0",
    ]);
    assert_eq!(report, json!({"revision":1,"action":"repair"}));
    let fixed = rendered();
    assert_eq!(&fixed[spot..spot + 4], &[160, 160, 160, 255]);
    assert_eq!(&fixed[..4], &original[..4]);
    assert_eq!(fs::read(workspace.0.join("blemish.png")).unwrap(), source);
    workspace.workspace_fails("photo", &["render", PROJECT, "blemish.png"]);
    assert_eq!(fs::read(workspace.0.join("blemish.png")).unwrap(), source);
    photo(&["undo", PROJECT, "--if-revision", "1"]);
    assert_eq!(photo(&["inspect", PROJECT])["layers"], before["layers"]);
    assert_eq!(rendered(), original);
    photo(&[
        "repair",
        PROJECT,
        "target",
        "--method",
        "proximity",
        "--points",
        points,
        "--size",
        "12",
    ]);
    assert_eq!(rendered(), fixed);
    photo(&["set", PROJECT, "target", "--locked", "true"]);
    let locked = fs::read(&path).unwrap();
    workspace.workspace_fails("photo", &["repair", PROJECT, "target", "--points", points]);
    assert_eq!(fs::read(&path).unwrap(), locked);
}

#[test]
fn photo_layer_mask_commands_share_render_history_and_guards() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let color = [48, 96, 144, 255];
    let input = support::clone_png_row(&[color; 8]);
    fs::write(workspace.0.join("source.png"), &input).unwrap();
    photo(&["import", PROJECT, "source.png", "--id", "target"]);
    let help = photo(&["describe", "set-mask"]);
    assert_eq!(help["minimum_edit_options"], 1);
    assert_eq!(help["batch_example"][0]["op"], "set_mask");
    assert!(
        help["layer_mask"]["reset"]
            .as_str()
            .unwrap()
            .contains("new baseline")
    );
    let paint = photo(&["describe", "paint"]);
    assert!(
        paint["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg["name"] == "--target")
    );
    let original = photo(&["inspect", PROJECT]);
    let rendered = || {
        let output = workspace
            .workspace_command("photo", &["render", PROJECT, "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout).2
    };
    photo(&[
        "add-mask",
        PROJECT,
        "@selection",
        "--from",
        "hide",
        "--if-revision",
        "0",
    ]);
    assert!(rendered().chunks_exact(4).all(|pixel| pixel[3] == 0));
    let mask = photo(&["inspect", PROJECT])["layers"][0]["raster"]["mask"].clone();
    assert_eq!(mask["enabled"], true);
    assert_eq!(mask["density"], 1.0);
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for args in [
        &["add-mask", PROJECT, "target"][..],
        &["set-mask", PROJECT, "target", "--density", "1.1"],
        &["set-mask", PROJECT, "target", "--enabled", "1"],
        &["set-mask", PROJECT, "target"],
        &["remove-mask", PROJECT, "target", "--if-revision", "0"],
        &[
            "paint", PROJECT, "target", "--points", "[[1,1]]", "--target", "other",
        ],
        &["export", PROJECT, "unbaked.ora"],
    ] {
        workspace.workspace_fails("photo", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert!(!workspace.0.join("unbaked.ora").exists());
    photo(&[
        "paint",
        PROJECT,
        "@selection",
        "--target",
        "mask",
        "--points",
        "[[2.5,0.5,1]]",
        "--size",
        "4",
        "--mode",
        "erase",
        "--pressure",
        "opacity",
        "--if-revision",
        "1",
    ]);
    let painted = photo(&["inspect", PROJECT]);
    assert_ne!(
        painted["layers"][0]["raster"]["mask"]["asset"],
        mask["asset"]
    );
    assert_eq!(
        painted["layers"][0]["raster"]["asset"],
        original["layers"][0]["raster"]["asset"]
    );
    assert_eq!(&rendered()[8..12], &color);
    assert_eq!(rendered()[31], 0);
    photo(&[
        "set-mask",
        PROJECT,
        "target",
        "--density",
        "0.5",
        "--enabled",
        "true",
        "--if-revision",
        "2",
    ]);
    let mixed = rendered();
    assert!(mixed[31].abs_diff(128) <= 1);
    photo(&["apply-mask", PROJECT, "target", "--if-revision", "3"]);
    let baked = photo(&["inspect", PROJECT]);
    assert!(baked["layers"][0]["raster"].get("mask").is_none());
    for (baked, masked) in rendered().chunks_exact(4).zip(mixed.chunks_exact(4)) {
        assert_eq!(baked[3], masked[3]);
        assert!(
            baked[..3]
                .iter()
                .zip(&masked[..3])
                .all(|(a, b)| a.abs_diff(*b) <= 2)
        );
    }
    photo(&["export", PROJECT, "baked.ora"]);
    photo(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(rendered(), mixed);
    photo(&["remove-mask", PROJECT, "target", "--if-revision", "5"]);
    assert_eq!(rendered(), [color; 8].as_flattened());
    assert_eq!(fs::read(workspace.0.join("source.png")).unwrap(), input);
}

#[test]
fn sprite_sheet_cli_writes_guarded_png_json_pair_and_deterministic_zip() {
    use std::io::Read;
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    draw(&["new", PROJECT, "--width", "8", "--height", "6"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"mark","kind":"rectangle","x":0,"y":0,"width":2,"height":2,"fill":"#2299cc"},
        {"op":"set_timeline","fps":60,"frames":4},
        {"op":"set_key","id":"mark","frame":0,"x":0},
        {"op":"set_key","id":"mark","frame":3,"x":6}
    ]"##,
    ]);
    let options = [
        "--format",
        "sprite-sheet",
        "--from",
        "1",
        "--to",
        "3",
        "--columns",
        "2",
        "--padding",
        "1",
    ];
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let emit = |target| {
        let mut args = vec!["render", PROJECT, target];
        args.extend(options);
        draw(&args)
    };
    assert_eq!(
        draw(&["describe", "render"])["sprite_sheet"]["maximum_pixels"],
        9_000_000
    );
    let report = emit("Lake walk.2 雪.PNG");
    assert_eq!(report["revision"], 1);
    assert_eq!(report["format"], "sprite-sheet");
    assert_eq!(report["output"], "Lake walk.2 雪.PNG");
    assert_eq!(report["sidecar"], "Lake walk.2 雪.json");
    assert_eq!(report["width"], 17);
    assert_eq!(report["height"], 13);
    assert_eq!(report["columns"], 2);
    let png = fs::read(workspace.0.join("Lake walk.2 雪.PNG")).unwrap();
    let sidecar = fs::read(workspace.0.join("Lake walk.2 雪.json")).unwrap();
    let (width, height, pixels) = decode_rgba_png(&png);
    assert_eq!((width, height), (17, 13));
    let index = |x: usize, y: usize| (y * 17 + x) * 4 + 3;
    assert_eq!(pixels[index(2, 0)], 255);
    assert_eq!(pixels[index(13, 0)], 255);
    assert_eq!(pixels[index(6, 7)], 255);
    assert_eq!(pixels[index(8, 0)], 0);
    assert_eq!(pixels[index(15, 12)], 0);
    let manifest: Value = serde_json::from_slice(&sidecar).unwrap();
    assert_eq!(manifest["meta"]["image"], "Lake walk.2 雪.PNG");
    assert_eq!(manifest["frames"].as_object().unwrap().len(), 3);
    assert_eq!(manifest["frames"]["Lake walk.2 雪_0002"]["duration"], 20);
    assert_eq!(
        manifest["frames"]["Lake walk.2 雪_0004"]["frame"],
        json!({"x":0,"y":7,"w":8,"h":6})
    );

    let zip_report = emit("sprites.zip");
    let archive = fs::read(workspace.0.join("sprites.zip")).unwrap();
    assert_eq!(zip_report["bytes"], archive.len());
    let mut args = vec!["render", PROJECT, "-"];
    args.extend(options);
    let stdout = workspace
        .workspace_command("video", &args)
        .output()
        .unwrap();
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    assert_eq!(stdout.stdout, archive);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&archive)).unwrap();
    assert_eq!(zip.len(), 2);
    let mut png_in_zip = Vec::new();
    zip.by_name("sheet.png")
        .unwrap()
        .read_to_end(&mut png_in_zip)
        .unwrap();
    assert_eq!(png_in_zip, png);
    let zipped_manifest: Value =
        serde_json::from_reader(zip.by_name("sheet.json").unwrap()).unwrap();
    assert_eq!(zipped_manifest["meta"]["image"], "sheet.png");
    assert_eq!(
        zipped_manifest["frames"]["sheet_0002"],
        manifest["frames"]["Lake walk.2 雪_0002"]
    );

    fs::write(workspace.0.join("only-sidecar.json"), b"keep json").unwrap();
    fs::write(workspace.0.join("only-image.png"), b"keep image").unwrap();
    for target in [
        "Lake walk.2 雪.PNG",
        "sprites.zip",
        "only-sidecar.png",
        "only-image.png",
        "drawing.png",
    ] {
        workspace.workspace_fails(
            "draw",
            &["render", PROJECT, target, "--format", "sprite-sheet"],
        );
    }
    assert!(!workspace.0.join("only-sidecar.png").exists());
    assert!(!workspace.0.join("only-image.json").exists());
    assert!(!workspace.0.join("drawing.png").exists());
    assert_eq!(
        fs::read(workspace.0.join("only-sidecar.json")).unwrap(),
        b"keep json"
    );
    assert_eq!(
        fs::read(workspace.0.join("only-image.png")).unwrap(),
        b"keep image"
    );
    assert_eq!(
        fs::read(workspace.0.join("Lake walk.2 雪.PNG")).unwrap(),
        png
    );
    assert_eq!(
        fs::read(workspace.0.join("Lake walk.2 雪.json")).unwrap(),
        sidecar
    );
    assert_eq!(fs::read(workspace.0.join("sprites.zip")).unwrap(), archive);
    assert_eq!(fs::read(&path).unwrap(), before);

    for (flag, value) in [
        ("--columns", "0"),
        ("--columns", "601"),
        ("--padding", "16385"),
        ("--padding", "16384"),
        ("--frame", "0"),
        ("--loop", "0"),
        ("--quality", "90"),
        ("--columns", "+2"),
    ] {
        workspace.workspace_fails(
            "draw",
            &[
                "render",
                PROJECT,
                "failed.png",
                "--format",
                "sprite-sheet",
                flag,
                value,
            ],
        );
        assert!(!workspace.0.join("failed.png").exists());
        assert!(!workspace.0.join("failed.json").exists());
    }
    workspace.workspace_fails("draw", &["render", PROJECT, "failed.png", "--padding", "1"]);
    workspace.workspace_fails(
        "canvas",
        &["render", PROJECT, "failed.png", "--format", "sprite-sheet"],
    );
}

#[test]
fn lottie_cli_exports_vector_and_explicit_png_frames_with_no_overwrite() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    draw(&["new", PROJECT, "--width", "8", "--height", "6"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"mark","kind":"rectangle","x":0,"y":0,"width":2,"height":2,
         "gradient":{"kind":"linear","x1":0,"y1":0,"x2":1,"y2":0,
          "stops":[{"offset":0,"color":"#ff0000"},{"offset":1,"color":"#0000ff","opacity":0.5}]}},
        {"op":"create","id":"orb","kind":"ellipse","x":4,"y":3,"width":2,"height":2,
         "gradient":{"kind":"radial","cx":0.5,"cy":0.5,"r":0.5,
          "stops":[{"offset":0,"color":"#ffffff"},{"offset":1,"color":"#000000"}]}},
        {"op":"set_timeline","fps":12,"frames":4},
        {"op":"set_key","id":"mark","frame":0,"x":0},
        {"op":"set_key","id":"mark","frame":3,"x":6}
    ]"##,
    ]);
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let help = draw(&["describe", "render"]);
    assert_eq!(help["lottie"]["mode"]["default"], "vector");
    assert!(help["lottie"]["maximum_bytes"].as_u64().unwrap() > 0);
    assert!(help.get("sprite_sheet").is_some());
    let result = draw(&[
        "render",
        PROJECT,
        "shape.lottie.json",
        "--format",
        "lottie",
        "--from",
        "1",
        "--to",
        "2",
        "--scale",
        "2",
    ]);
    assert_eq!(result["revision"], 1);
    assert_eq!(result["format"], "lottie");
    assert_eq!(result["mode"], "vector");
    assert_eq!(result["from"], 1);
    assert_eq!(result["to"], 2);
    assert_eq!(result["frames"], 2);
    assert_eq!(result["fps"], 12.0);
    assert_eq!(result["width"], 16);
    assert_eq!(result["height"], 12);
    let vector_bytes = fs::read(workspace.0.join("shape.lottie.json")).unwrap();
    let vector: Value = serde_json::from_slice(&vector_bytes).unwrap();
    assert_eq!(vector["ip"].as_f64(), Some(0.0));
    assert_eq!(vector["op"].as_f64(), Some(2.0));
    assert_eq!(vector["fr"].as_f64(), Some(12.0));
    let gradient = |id: &str| {
        let layer = vector["layers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|layer| layer["nm"] == id)
            .expect("editable shape layer");
        assert_eq!(layer["ty"], 4);
        layer["shapes"][0]["it"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["ty"] == "gf")
            .expect("editable gradient fill")
    };
    let linear = gradient("mark");
    assert_eq!(linear["t"], 1);
    assert_eq!(linear["g"]["p"], 2);
    let stops: Vec<_> = linear["g"]["k"]["k"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_f64().unwrap())
        .collect();
    assert_eq!(
        stops,
        [0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.5]
    );
    let radial = gradient("orb");
    assert_eq!(radial["t"], 2);
    assert_eq!(radial["g"]["p"], 2);
    assert_eq!(vector["assets"], json!([]));
    let pipe = workspace
        .workspace_command(
            "video",
            &[
                "render",
                PROJECT,
                "-",
                "--format",
                "lottie",
                "--lottie-mode",
                "vector",
                "--from",
                "1",
                "--to",
                "2",
                "--scale",
                "2",
            ],
        )
        .output()
        .unwrap();
    assert!(
        pipe.status.success(),
        "{}",
        String::from_utf8_lossy(&pipe.stderr)
    );
    assert_eq!(pipe.stdout, vector_bytes);

    for (flag, value) in [
        ("--frame", "0"),
        ("--loop", "0"),
        ("--quality", "90"),
        ("--columns", "1"),
        ("--padding", "0"),
        ("--lottie-mode", "auto"),
        ("--from", "4"),
    ] {
        workspace.workspace_fails(
            "draw",
            &[
                "render",
                PROJECT,
                "invalid.json",
                "--format",
                "lottie",
                flag,
                value,
            ],
        );
    }
    workspace.workspace_fails(
        "draw",
        &["render", PROJECT, "invalid.json", "--lottie-mode", "frames"],
    );
    workspace.workspace_fails(
        "draw",
        &["render", PROJECT, "other.png", "--format", "lottie"],
    );
    workspace.workspace_fails(
        "canvas",
        &["render", PROJECT, "invalid.json", "--format", "lottie"],
    );
    workspace.workspace_fails("draw", &["render", PROJECT, PROJECT, "--format", "lottie"]);
    workspace.workspace_fails(
        "draw",
        &["render", PROJECT, "shape.lottie.json", "--format", "lottie"],
    );
    assert!(!workspace.0.join("invalid.json").exists());
    assert!(!workspace.0.join("other.png").exists());
    assert_eq!(
        fs::read(workspace.0.join("shape.lottie.json")).unwrap(),
        vector_bytes
    );
    assert_eq!(fs::read(&path).unwrap(), before);

    draw(&[
        "set",
        PROJECT,
        "mark",
        "--gradient",
        r##"{"kind":"linear","spread":"repeat","x2":0.5,"stops":[{"offset":0,"color":"#f00"},{"offset":1,"color":"#00f"}]}"##,
    ]);
    let repeated = workspace.run(&["render", PROJECT, "repeat.json", "--format", "lottie"]);
    assert!(!repeated.status.success());
    let failure = String::from_utf8_lossy(&repeated.stderr);
    assert!(
        failure.contains("gradient") && failure.contains("frames mode"),
        "{failure}"
    );
    assert!(!workspace.0.join("repeat.json").exists());
    draw(&[
        "render",
        PROJECT,
        "repeat.json",
        "--format",
        "lottie",
        "--lottie-mode",
        "frames",
    ]);
    draw(&["undo", PROJECT]);

    fs::write(
        workspace.0.join("raster.png"),
        support::photo_png([200, 30, 100, 255]),
    )
    .unwrap();
    workspace.workspace_ok(
        "photo",
        &[
            "place",
            PROJECT,
            "pixels",
            "raster.png",
            "--x",
            "0",
            "--y",
            "0",
        ],
    );
    let raster_project = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "draw",
        &["render", PROJECT, "unsupported.json", "--format", "lottie"],
    );
    assert!(!workspace.0.join("unsupported.json").exists());
    let report = draw(&[
        "render",
        PROJECT,
        "frames.json",
        "--format",
        "lottie",
        "--lottie-mode",
        "frames",
        "--from",
        "1",
        "--to",
        "2",
    ]);
    assert_eq!(report["mode"], "frames");
    assert_eq!(report["frames"], 2);
    let frames: Value =
        serde_json::from_slice(&fs::read(workspace.0.join("frames.json")).unwrap()).unwrap();
    let assets = frames["assets"].as_array().unwrap();
    let data = assets[0]["p"]
        .as_str()
        .unwrap()
        .strip_prefix("data:image/png;base64,")
        .unwrap();
    let (width, height, pixels) = decode_rgba_png(&STANDARD.decode(data).unwrap());
    assert_eq!((width, height), (8, 6));
    assert_eq!(&pixels[..4], &[200, 30, 100, 255]);
    assert_eq!(fs::read(&path).unwrap(), raster_project);
}

#[test]
fn onion_cli_renders_neighbors_and_persists_guarded_toggle_and_solo() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    draw(&["new", PROJECT, "--width", "12", "--height", "5"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"mark","kind":"rectangle","x":0,"y":0,"width":2,"height":2,"fill":"#ee2222"},
        {"op":"create","id":"other","kind":"rectangle","x":0,"y":3,"width":2,"height":2,"fill":"#ffffff"},
        {"op":"set_timeline","fps":12,"frames":3},
        {"op":"set_key","id":"mark","frame":0,"x":0},
        {"op":"set_key","id":"mark","frame":2,"x":8},
        {"op":"select","id":"mark"}
    ]"##,
    ]);
    let describe = draw(&["describe", "onion"]);
    assert_eq!(describe["onion"]["set_example"]["op"], "set_onion");
    assert!(
        draw(&["describe", "apply"])["operations"]
            .as_array()
            .unwrap()
            .contains(&json!("set_onion"))
    );
    let flags = [
        "--frame",
        "1",
        "--before",
        "1",
        "--after",
        "1",
        "--opacity",
        "1",
        "--fade",
        "false",
        "--keys-only",
        "true",
        "--before-color",
        "#0000ff",
        "--after-color",
        "#00ff00",
        "--overlay-only",
        "true",
    ];
    let to_file = |target| {
        let mut args = vec!["onion", PROJECT, target];
        args.extend(flags);
        draw(&args)
    };
    let report = to_file("ghosts.png");
    assert_eq!(report["revision"], 1);
    assert_eq!(report["frame"], 1);
    assert_eq!(report["overlay_only"], true);
    let png = fs::read(workspace.0.join("ghosts.png")).unwrap();
    assert_eq!(report["bytes"], png.len());
    let (width, height, pixels) = decode_rgba_png(&png);
    assert_eq!((width, height), (12, 5));
    assert_eq!(&pixels[..4], &[0, 0, 255, 255]);
    assert_eq!(&pixels[16..20], &[0, 0, 0, 0]);
    assert_eq!(&pixels[32..36], &[0, 255, 0, 255]);
    let mut args = vec!["onion", PROJECT, "-"];
    args.extend(flags);
    let raw = workspace
        .workspace_command("video", &args)
        .output()
        .unwrap();
    assert!(
        raw.status.success(),
        "{}",
        String::from_utf8_lossy(&raw.stderr)
    );
    assert_eq!(raw.stdout, png);

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for args in [
        &["onion", PROJECT, "ghosts.png", "--frame", "1"][..],
        &["onion", PROJECT, "failed.png"],
        &[
            "onion",
            PROJECT,
            "failed.png",
            "--frame",
            "1",
            "--scale",
            "0",
        ],
        &[
            "onion",
            PROJECT,
            "failed.png",
            "--frame",
            "1",
            "--before",
            "0",
            "--after",
            "0",
        ],
        &[
            "onion",
            PROJECT,
            "failed.png",
            "--frame",
            "1",
            "--after",
            "13",
        ],
        &[
            "onion",
            PROJECT,
            "failed.png",
            "--frame",
            "1",
            "--opacity",
            "NaN",
        ],
        &[
            "onion",
            PROJECT,
            "failed.png",
            "--frame",
            "1",
            "--before-color",
            "#abc",
        ],
        &[
            "onion",
            PROJECT,
            "failed.png",
            "--frame",
            "1",
            "--overlay-only",
            "1",
        ],
        &[
            "onion",
            PROJECT,
            "failed.png",
            "--frame",
            "1",
            "--frame",
            "2",
        ],
        &["set-onion", PROJECT, "mark", "--solo", "--enabled", "true"],
        &["set-onion", PROJECT, "mark", "--if-revision", "0"],
    ] {
        workspace.workspace_fails("draw", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert_eq!(fs::read(workspace.0.join("ghosts.png")).unwrap(), png);
    assert!(!workspace.0.join("failed.png").exists());

    draw(&["set-onion", PROJECT, "@selection", "--if-revision", "1"]);
    assert_eq!(draw(&["inspect", PROJECT, "mark"])["onion"], false);
    draw(&["set-onion", PROJECT, "mark", "--solo", "--if-revision", "2"]);
    let solo = draw(&["inspect", PROJECT]);
    assert_eq!(solo["layers"][0]["onion"], true);
    assert_eq!(solo["layers"][1]["onion"], false);
    draw(&["set-onion", PROJECT, "mark", "--solo", "--if-revision", "3"]);
    assert_eq!(draw(&["inspect", PROJECT, "other"])["onion"], true);
    draw(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(draw(&["inspect", PROJECT, "other"])["onion"], false);
}

#[test]
fn shape_tween_cli_interpolates_shape_independently_and_preserves_history() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    draw(&["new", PROJECT, "--width", "24", "--height", "16"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"mark","kind":"rectangle","x":6,"y":2,"width":4,"height":2,"fill":"#123456"},
        {"op":"set_timeline","fps":12,"frames":5},
        {"op":"select","id":"mark"}
    ]"##,
    ]);
    let help = draw(&["describe", "set-key"]);
    assert!(
        help["key_properties"]
            .as_array()
            .unwrap()
            .contains(&json!("--shape"))
    );
    assert!(
        help["easing"]["channels"]
            .as_array()
            .unwrap()
            .contains(&json!("shape"))
    );
    assert_eq!(
        help["shape_key"]["set_example"]["shape"]["kind"],
        "rectangle"
    );
    let start = r##"{"kind":"rectangle","width":4,"height":2,"fill":"#000000"}"##;
    let end = r##"{"kind":"ellipse","width":8,"height":6,"fill":"#c86432"}"##;
    draw(&[
        "set-key",
        PROJECT,
        "@selection",
        "--frame",
        "0",
        "--shape",
        start,
        "--ease",
        "hold",
        "--if-revision",
        "1",
    ]);
    draw(&["set-key", PROJECT, "mark", "--frame", "0", "--x", "6"]);
    workspace.workspace_ok(
        "video",
        &[
            "set-key",
            PROJECT,
            "mark",
            "--frame",
            "4",
            "--shape",
            end,
            "--x",
            "8",
            "--if-revision",
            "3",
        ],
    );
    let sample = |frame| draw(&["sample", PROJECT, "--frame", frame])["layers"][0].clone();
    assert_eq!(sample("0")["kind"], "rectangle");
    assert_eq!(sample("4")["kind"], "ellipse");
    assert_eq!(sample("2")["fill"], "#000000");
    assert_eq!(sample("2")["x"].as_f64(), Some(7.0));
    let stored = draw(&["inspect", PROJECT, "mark"]);
    assert_eq!(stored["keyframes"][0]["easing"]["shape"], "hold");
    assert_eq!(stored["keyframes"][1]["shape"]["kind"], "ellipse");

    draw(&[
        "set-key",
        PROJECT,
        "mark",
        "--frame",
        "0",
        "--easing",
        r#"{"shape":"linear"}"#,
        "--if-revision",
        "4",
    ]);
    let mid = sample("2");
    assert_eq!(mid["width"].as_f64(), Some(6.0));
    assert_eq!(mid["height"].as_f64(), Some(4.0));
    assert_eq!(mid["fill"], "#643219");
    assert_eq!(mid["x"].as_f64(), Some(7.0));
    draw(&["render", PROJECT, "mid.png", "--frame", "2"]);
    let png = fs::read(workspace.0.join("mid.png")).unwrap();
    let (_, _, pixels) = decode_rgba_png(&png);
    assert!(
        pixels
            .chunks_exact(4)
            .any(|pixel| pixel == [100, 50, 25, 255])
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let report = draw(&[
        "render",
        PROJECT,
        "shape.json",
        "--format",
        "lottie",
        "--from",
        "1",
        "--to",
        "3",
    ]);
    assert_eq!(report["mode"], "vector");
    assert_eq!(report["frames"], 3);
    let vector_bytes = fs::read(workspace.0.join("shape.json")).unwrap();
    let layout: Value = serde_json::from_slice(&vector_bytes).unwrap();
    assert_eq!(layout["ip"].as_f64(), Some(0.0));
    assert_eq!(layout["op"].as_f64(), Some(3.0));
    assert!(layout["assets"].as_array().unwrap().is_empty());
    let layer = layout["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["nm"] == "mark")
        .unwrap();
    assert_eq!(layer["ty"], 4);
    let geometry = layer["shapes"][0]["it"].as_array().unwrap();
    let contour = &geometry.iter().find(|entry| entry["ty"] == "sh").unwrap()["ks"];
    assert_eq!(contour["a"], 1);
    let keys = contour["k"].as_array().unwrap();
    assert_eq!(keys.first().unwrap()["t"].as_f64(), Some(0.0));
    assert_eq!(keys.last().unwrap()["t"].as_f64(), Some(2.0));
    assert_ne!(keys.first().unwrap()["s"], keys.last().unwrap()["s"]);
    let color = &geometry.iter().find(|entry| entry["ty"] == "fl").unwrap()["c"];
    assert_eq!(color["a"], 1);
    let colors = color["k"].as_array().unwrap();
    assert_ne!(colors.first().unwrap()["s"], colors.last().unwrap()["s"]);
    for args in [
        &[
            "set-key",
            PROJECT,
            "mark",
            "--frame",
            "0",
            "--shape",
            end,
            "--if-revision",
            "4",
        ][..],
        &["set-key", PROJECT, "mark", "--frame", "0", "--shape", "[]"],
        &[
            "set-key",
            PROJECT,
            "mark",
            "--frame",
            "0",
            "--shape",
            r##"{"kind":"path","width":4,"height":2,"fill":"#ff0000","d":"M0 0 L4 0 L4 2"}"##,
        ],
        &["render", PROJECT, "mid.png", "--frame", "2"],
        &["render", PROJECT, "shape.json", "--format", "lottie"],
    ] {
        workspace.workspace_fails("draw", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert_eq!(fs::read(workspace.0.join("mid.png")).unwrap(), png);
    assert_eq!(
        fs::read(workspace.0.join("shape.json")).unwrap(),
        vector_bytes
    );
    draw(&[
        "remove-key",
        PROJECT,
        "mark",
        "--frame",
        "4",
        "--property",
        "shape",
        "--if-revision",
        "5",
    ]);
    assert_eq!(sample("4")["kind"], "rectangle");
    assert_eq!(sample("4")["x"].as_f64(), Some(8.0));
    draw(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(sample("4")["kind"], "ellipse");
}

#[test]
fn shape_hints_cli_snap_activate_reindex_and_update_animated_exports() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    draw(&["new", PROJECT, "--width", "16", "--height", "12"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"mark","kind":"rectangle","x":2,"y":2,"width":8,"height":6,"fill":"#4488cc"},
        {"op":"set_timeline","fps":12,"frames":5},
        {"op":"set_key","id":"mark","frame":0,"shape":{"kind":"rectangle","width":8,"height":6,"fill":"#4488cc"}},
        {"op":"set_key","id":"mark","frame":4,"shape":{"kind":"path","width":8,"height":6,"fill":"#4488cc","d":"M0 0 L8 0 L8 6 L0 6 Z"}},
        {"op":"select","id":"mark"}
    ]"##,
    ]);
    let read = || draw(&["inspect", PROJECT, "mark"])["keyframes"][0]["hints"].clone();
    let png = || {
        let output = workspace
            .workspace_command("draw", &["render", PROJECT, "-", "--frame", "2"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let animate = |format| {
        let output = workspace
            .workspace_command("video", &["render", PROJECT, "-", "--format", format])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let help = draw(&["describe", "add-hint"]);
    assert_eq!(help["shape_hints"]["maximum_hints"], 26);
    let ops = draw(&["describe", "apply"])["operations"].clone();
    for op in ["add_hint", "move_hint", "remove_hint", "clear_hints"] {
        assert!(ops.as_array().unwrap().contains(&json!(op)));
    }
    let original = png();
    let original_apng = animate("apng");
    let original_lottie = animate("lottie");
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for args in [
        &["add-hint", PROJECT, "mark", "--frame", "4"][..],
        &[
            "add-hint", PROJECT, "mark", "--frame", "0", "--start", "[1]",
        ],
        &[
            "add-hint",
            PROJECT,
            "mark",
            "--frame",
            "0",
            "--start",
            "{\"x\":0,\"y\":0}",
        ],
        &[
            "add-hint",
            PROJECT,
            "mark",
            "--frame",
            "0",
            "--if-revision",
            "0",
        ],
        &[
            "move-hint",
            PROJECT,
            "mark",
            "--frame",
            "0",
            "--hint",
            "A",
            "--side",
            "end",
            "--x",
            "1",
            "--y",
            "0",
        ],
        &[
            "move-hint",
            PROJECT,
            "mark",
            "--frame",
            "0",
            "--hint",
            "a",
            "--side",
            "middle",
            "--x",
            "1",
            "--y",
            "0",
        ],
        &[
            "clear-hints",
            PROJECT,
            "mark",
            "--frame",
            "0",
            "--frame",
            "1",
        ],
    ] {
        workspace.workspace_fails("draw", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert_eq!(
        draw(&[
            "add-hint",
            PROJECT,
            "@selection",
            "--frame",
            "0",
            "--start",
            "[0.1,0.02]",
            "--if-revision",
            "1"
        ]),
        json!({"revision":2,"action":"add-hint"})
    );
    let hint = read();
    let start = &hint[0]["start"];
    assert!((start[0].as_f64().unwrap() - 0.1).abs() < 1e-4);
    assert!(start[1].as_f64().unwrap().abs() < 1e-4);
    assert!(hint[0].get("end").is_none());
    assert_eq!(png(), original);
    draw(&[
        "move-hint",
        PROJECT,
        "mark",
        "--frame",
        "0",
        "--hint",
        "a",
        "--side",
        "end",
        "--x",
        "8",
        "--y",
        "6",
        "--if-revision",
        "2",
    ]);
    let paired = read()[0].clone();
    assert_eq!(paired["end"][0].as_f64(), Some(8.0));
    assert_eq!(paired["end"][1].as_f64(), Some(6.0));
    assert_ne!(png(), original);
    assert_ne!(animate("apng"), original_apng);
    let lottie = animate("lottie");
    assert_ne!(lottie, original_lottie);
    assert_eq!(
        serde_json::from_slice::<Value>(&lottie).unwrap()["assets"],
        json!([])
    );

    draw(&[
        "add-hint", PROJECT, "mark", "--frame", "0", "--start", "[8,0]",
    ]);
    draw(&[
        "remove-hint",
        PROJECT,
        "mark",
        "--frame",
        "0",
        "--hint",
        "a",
    ]);
    assert_eq!(read()[0]["start"][0].as_f64(), Some(8.0));
    assert_eq!(png(), original);
    draw(&["clear-hints", PROJECT, "mark", "--frame", "0"]);
    assert!(read().is_null());
    draw(&["undo", PROJECT]);
    assert_eq!(read()[0]["start"][0].as_f64(), Some(8.0));
    draw(&["set", PROJECT, "mark", "--locked", "true"]);
    let locked = fs::read(&path).unwrap();
    workspace.workspace_fails("draw", &["clear-hints", PROJECT, "mark", "--frame", "0"]);
    assert_eq!(fs::read(path).unwrap(), locked);
}

#[test]
fn motion_path_cli_sets_pinned_pivot_range_and_shared_animated_exports() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    draw(&["new", PROJECT, "--width", "24", "--height", "20"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"mark","kind":"rectangle","width":2,"height":2,"x":15,"y":3,"fill":"#224466"},
        {"op":"create","id":"other","kind":"ellipse","width":2,"height":2,"x":18,"y":4,"fill":"#f30"},
        {"op":"set_timeline","fps":12,"frames":14},
        {"op":"set_key","id":"mark","frame":0,"x":15,"y":3,"rotation":10},
        {"op":"set_key","id":"mark","frame":13,"x":15,"y":3},
        {"op":"select","id":"mark"}
    ]"##,
    ]);
    let help = draw(&["describe", "set-motion-path"]);
    assert_eq!(help["batch_example"][0]["op"], "set_motion_path");
    assert!(
        draw(&["describe", "apply"])["operations"]
            .as_array()
            .unwrap()
            .contains(&json!("clear_motion_path"))
    );
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    for args in [
        &[
            "set-motion-path",
            PROJECT,
            "mark",
            "--from",
            "2",
            "--to",
            "2",
            "--d",
            "M2 4 L10 4",
        ][..],
        &[
            "set-motion-path",
            PROJECT,
            "mark",
            "--from",
            "2",
            "--to",
            "10",
            "--d",
            "m2 4 l10 4",
        ],
        &[
            "set-motion-path",
            PROJECT,
            "mark",
            "--from",
            "2",
            "--to",
            "10",
            "--d",
            "M2 4 L10 4",
            "--orient",
            "1",
        ],
        &[
            "set-motion-path",
            PROJECT,
            "mark",
            "--from",
            "2",
            "--to",
            "10",
            "--d",
            "M2 4 L10 4",
            "--pins",
            "{}",
        ],
        &[
            "set-motion-path",
            PROJECT,
            "mark",
            "--from",
            "2",
            "--to",
            "10",
            "--d",
            "M2 4 L10 4",
            "--if-revision",
            "0",
        ],
    ] {
        workspace.workspace_fails("draw", args);
        assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
    }
    draw(&[
        "set-motion-path",
        PROJECT,
        "@selection",
        "--from",
        "2",
        "--to",
        "10",
        "--d",
        "M2 4 L10 4 L10 12",
        "--orient",
        "true",
        "--ease",
        "linear",
        "--pins",
        r#"[{"anchor":1,"frame":6}]"#,
        "--if-revision",
        "1",
    ]);
    workspace.workspace_ok(
        "video",
        &[
            "set-motion-path",
            PROJECT,
            "other",
            "--from",
            "4",
            "--to",
            "7",
            "--d",
            "M17 10 L20 10",
        ],
    );
    let layer = draw(&["inspect", PROJECT, "mark"]);
    let paths = &layer["motion_paths"][0];
    assert_eq!(paths["from"], 2);
    assert_eq!(paths["to"], 10);
    let coords = paths["samples"].as_array().unwrap();
    assert_eq!(coords.len(), 9);
    for (index, expected) in [
        (0, [2.0, 4.0, 0.0]),
        (4, [10.0, 4.0, 0.0]),
        (8, [10.0, 12.0, 90.0]),
    ] {
        for (actual, expected) in coords[index].as_array().unwrap().iter().zip(expected) {
            assert!((actual.as_f64().unwrap() - expected).abs() < 1e-8);
        }
    }
    let motion = layer["keyframes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|key| key["frame"] == 2)
        .unwrap();
    assert_eq!(motion["motion_path"]["duration"], 8);
    assert_eq!(
        motion["motion_path"]["pins"],
        json!([{"anchor":1,"offset":4}])
    );
    let end = draw(&["sample", PROJECT, "--frame", "10"]);
    assert_eq!(end["layers"][0]["motion"]["rotation"].as_f64(), Some(100.0));
    let exterior = draw(&["sample", PROJECT, "--frame", "11"]);
    assert_eq!(exterior["layers"][0]["x"].as_f64(), Some(15.0));

    let animated = |format| {
        let output = workspace
            .workspace_command(
                "video",
                &[
                    "render", PROJECT, "-", "--format", format, "--from", "2", "--to", "10",
                ],
            )
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let apng = animated("apng");
    let (_, frames) = support::read_apng(&apng);
    assert!(!frames.is_empty());
    let lottie = animated("lottie");
    let document: Value = serde_json::from_slice(&lottie).unwrap();
    let layers = document["layers"].as_array().unwrap();
    for id in ["mark", "other"] {
        let rendered = layers.iter().find(|layer| layer["nm"] == id).unwrap();
        assert_eq!(rendered["ks"]["p"]["a"], 1);
    }
    let unchanged = fs::read(workspace.0.join(PROJECT)).unwrap();
    workspace.workspace_fails(
        "draw",
        &[
            "set-motion-path",
            PROJECT,
            "mark",
            "--from",
            "9",
            "--to",
            "12",
            "--d",
            "M2 4 L8 4",
        ],
    );
    workspace.workspace_fails(
        "draw",
        &[
            "clear-motion-path",
            PROJECT,
            "mark",
            "--from",
            "2",
            "--if-revision",
            "2",
        ],
    );
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), unchanged);
    draw(&[
        "clear-motion-path",
        PROJECT,
        "@selection",
        "--from",
        "2",
        "--if-revision",
        "3",
    ]);
    assert_ne!(animated("apng"), apng);
    assert_ne!(animated("lottie"), lottie);
    draw(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(animated("apng"), apng);
    assert_eq!(animated("lottie"), lottie);
}

#[test]
fn keep_area_cli_preserves_keys_and_switches_geometric_and_follow_sampling() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    draw(&["new", PROJECT, "--width", "32", "--height", "24"]);
    draw(&[
        "create",
        PROJECT,
        "rectangle",
        "untimed",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "1",
        "--height",
        "1",
    ]);
    workspace.workspace_fails(
        "draw",
        &["set-keep-area", PROJECT, "untimed", "--enabled", "true"],
    );
    draw(&["delete", PROJECT, "untimed"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"mark","kind":"rectangle","width":4,"height":4,"x":12,"y":10,"fill":"#2288bb"},
        {"op":"set_timeline","fps":12,"frames":5},
        {"op":"set_key","id":"mark","frame":0,"scale_x":1,"scale_y":-2},
        {"op":"set_key","id":"mark","frame":4,"scale_x":4},
        {"op":"select","id":"mark"}
    ]"##,
    ]);
    let layer = || draw(&["inspect", PROJECT, "mark"]);
    let sample = || draw(&["sample", PROJECT, "--frame", "2"])["layers"][0]["motion"].clone();
    let authored = layer()["keyframes"].clone();
    assert_eq!(layer()["keep_area"], false);
    assert_eq!(sample()["scale_x"].as_f64(), Some(2.5));
    assert_eq!(sample()["scale_y"].as_f64(), Some(-2.0));
    let help = draw(&["describe", "set-keep-area"]);
    assert_eq!(
        help["batch_example"][0],
        json!({"op":"set_keep_area","id":"badge","enabled":true})
    );
    assert!(
        draw(&["describe", "apply"])["operations"]
            .as_array()
            .unwrap()
            .contains(&json!("set_keep_area"))
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for flags in [
        &["set-keep-area", PROJECT, "mark"][..],
        &["set-keep-area", PROJECT, "mark", "--enabled", "1"],
        &[
            "set-keep-area",
            PROJECT,
            "mark",
            "--enabled",
            "true",
            "--if-revision",
            "0",
        ],
    ] {
        workspace.workspace_fails("draw", flags);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert_eq!(
        workspace.workspace_ok(
            "video",
            &[
                "set-keep-area",
                PROJECT,
                "@selection",
                "--enabled",
                "true",
                "--if-revision",
                "3"
            ]
        ),
        json!({"revision":4,"action":"set-keep-area"})
    );
    assert_eq!(layer()["keep_area"], true);
    assert_eq!(layer()["keyframes"], authored);
    assert_eq!(sample()["scale_x"].as_f64(), Some(2.0));
    assert_eq!(sample()["scale_y"].as_f64(), Some(-1.0));

    draw(&[
        "set-key",
        PROJECT,
        "mark",
        "--frame",
        "4",
        "--scale-y",
        "-2",
    ]);
    assert_eq!(sample()["scale_x"].as_f64(), Some(2.0));
    assert_eq!(sample()["scale_y"].as_f64(), Some(-2.0));
    draw(&["undo", PROJECT]);
    assert_eq!(sample()["scale_y"].as_f64(), Some(-1.0));
    draw(&["set-keep-area", PROJECT, "mark", "--enabled", "false"]);
    assert_eq!(layer()["keep_area"], false);
    assert_eq!(layer()["keyframes"], authored);
    assert_eq!(sample()["scale_x"].as_f64(), Some(2.5));
    draw(&["set", PROJECT, "mark", "--locked", "true"]);
    let locked = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "draw",
        &["set-keep-area", PROJECT, "mark", "--enabled", "true"],
    );
    assert_eq!(fs::read(path).unwrap(), locked);
}

#[test]
fn photo_mask_feather_cli_reads_preserved_assets_and_bakes_current_edge() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let row = [
        [64, 128, 192, 0],
        [64, 128, 192, 0],
        [64, 128, 192, 0],
        [64, 128, 192, 0],
        [64, 128, 192, 255],
        [64, 128, 192, 255],
        [64, 128, 192, 255],
        [64, 128, 192, 255],
    ];
    fs::write(workspace.0.join("edge.png"), support::clone_png_row(&row)).unwrap();
    photo(&["import", PROJECT, "edge.png", "--id", "edge"]);
    photo(&["add-mask", PROJECT, "edge", "--from", "alpha"]);
    let mask = || photo(&["inspect", PROJECT, "edge"])["raster"]["mask"].clone();
    let render = || {
        let output = workspace
            .workspace_command("photo", &["render", PROJECT, "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout).2
    };
    let original = mask();
    assert_eq!(original["feather"], 0.0);
    assert!(original.get("feather_asset").is_none());
    let sharp = render();
    let help = photo(&["describe", "set-mask"]);
    assert_eq!(
        help["layer_mask"]["feather"]["maximum"].as_f64(),
        Some(1000.0)
    );
    assert_eq!(help["batch_example"][0]["feather"], 2.5);
    let path = workspace.0.join(PROJECT);
    let saved = fs::read(&path).unwrap();
    for flags in [
        &["--feather", "1000.01"][..],
        &["--feather", "-1"],
        &["--feather", "NaN"],
        &["--feather", "2", "--feather", "3"],
        &["--feather", "2", "--if-revision", "0"],
    ] {
        let mut args = vec!["set-mask", PROJECT, "edge"];
        args.extend(flags);
        workspace.workspace_fails("photo", &args);
        assert_eq!(fs::read(&path).unwrap(), saved);
    }

    photo(&[
        "set-mask",
        PROJECT,
        "@selection",
        "--feather",
        "2.5",
        "--density",
        "0.75",
        "--enabled",
        "true",
        "--if-revision",
        "1",
    ]);
    let softened = mask();
    assert_eq!(softened["asset"], original["asset"]);
    assert_eq!(softened["feather"], 2.5);
    assert_eq!(softened["density"], 0.75);
    assert!(softened["feather_asset"].is_string());
    let soft = render();
    assert_ne!(soft, sharp);
    assert!(soft[4 * 3 + 3] > sharp[4 * 3 + 3]);
    assert!(soft[4 * 4 + 3] < sharp[4 * 4 + 3]);

    photo(&[
        "paint",
        PROJECT,
        "edge",
        "--target",
        "mask",
        "--points",
        "[[1.5,0.5]]",
        "--size",
        "4",
        "--mode",
        "erase",
    ]);
    let painted = mask();
    assert_ne!(painted["asset"], softened["asset"]);
    assert_ne!(painted["feather_asset"], softened["feather_asset"]);
    let edited = render();
    photo(&["set-mask", PROJECT, "edge", "--enabled", "false"]);
    assert_eq!(mask()["feather_asset"], painted["feather_asset"]);
    assert!(render().chunks_exact(4).all(|pixel| pixel[3] == 255));
    photo(&["set-mask", PROJECT, "edge", "--enabled", "true"]);
    assert_eq!(render(), edited);
    photo(&["apply-mask", PROJECT, "edge", "--if-revision", "5"]);
    assert!(mask().is_null());
    let baked = render();
    for (baked, mask) in baked.chunks_exact(4).zip(edited.chunks_exact(4)) {
        assert_eq!(baked[3], mask[3]);
    }
    photo(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(mask(), painted);
    assert_eq!(render(), edited);
}

#[test]
fn audio_aiff_bounce_and_input_autodetection_roundtrip_pcm_and_float() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let wav = support::pulse_wav(2, 48_000);
    fs::write(workspace.0.join("tone.wav"), &wav).unwrap();
    audio(&["import", PROJECT, "tone.wav"]);
    let describe = audio(&["describe", "bounce"]);
    assert_eq!(describe["aiff"]["maximum_output_bytes"], 32 * 1024 * 1024);
    assert_eq!(
        describe["aiff"]["maximum_output_sample_frames_by_bit_depth"]["16"],
        (32 * 1024 * 1024 - 54) / 4
    );
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    let emit = |format, depth| {
        let output = workspace
            .workspace_command(
                "audio",
                &[
                    "bounce",
                    PROJECT,
                    "-",
                    "--format",
                    format,
                    "--bit-depth",
                    depth,
                    "--start",
                    "0",
                    "--end",
                    "3",
                ],
            )
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let report = audio(&["bounce", PROJECT, "Mix.AIF", "--end", "3"]);
    assert_eq!(report["format"], "aiff");
    let classic = fs::read(workspace.0.join("Mix.AIF")).unwrap();
    assert_eq!(classic, emit("aiff", "16"));
    assert_eq!(&classic[..4], b"FORM");
    assert_eq!(&classic[8..12], b"AIFF");
    assert_eq!(classic.len(), 54 + 3 * 4);
    assert_eq!(&classic[54..58], &[0x20, 0x00, 0xf0, 0x00]);
    let pcm24 = emit("aiff", "24");
    assert_eq!(&pcm24[8..12], b"AIFF");
    assert_eq!(pcm24.len(), 54 + 3 * 6);
    assert_eq!(&pcm24[54..60], &[0x20, 0, 0, 0xf0, 0, 0]);
    let float = emit("aiff", "32f");
    assert_eq!(&float[8..12], b"AIFC");
    assert_eq!(float.len(), 84 + 3 * 8);
    assert!(float[..84].windows(4).any(|tag| tag == b"fl32"));
    assert_eq!(&float[84..88], &0.25_f32.to_be_bytes());

    let default = workspace
        .workspace_command("audio", &["bounce", PROJECT, "-", "--end", "3"])
        .output()
        .unwrap();
    assert_eq!(default.stdout, emit("wav", "16"));
    assert_eq!(fs::read(&path).unwrap(), before);
    for args in [
        &["bounce", PROJECT, "Mix.AIF", "--end", "3"][..],
        &["bounce", PROJECT, "invalid.aiff", "--format", "ogg"],
        &[
            "bounce",
            PROJECT,
            "invalid.aiff",
            "--format",
            "aiff",
            "--format",
            "wav",
        ],
        &["bounce", PROJECT, "invalid.aiff", "--end", "8388597"],
    ] {
        workspace.workspace_fails("audio", args);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    assert!(!workspace.0.join("invalid.aiff").exists());
    assert_eq!(fs::read(workspace.0.join("Mix.AIF")).unwrap(), classic);

    fs::write(workspace.0.join("misnamed.wav"), &classic).unwrap();
    audio(&["import", "new.json", "misnamed.wav", "--id", "piano"]);
    let clip = audio(&["inspect", "new.json", "piano"]);
    assert_eq!(clip["length"], 3);
    let bounced = workspace
        .workspace_command("audio", &["bounce", "new.json", "-"])
        .output()
        .unwrap();
    assert!(bounced.status.success());
    assert_eq!(bounced.stdout, default.stdout);
    let mut input = workspace
        .workspace_command(
            "audio",
            &[
                "place",
                "new.json",
                "tail",
                "-",
                "--start",
                "3",
                "--if-revision",
                "0",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    input.stdin.take().unwrap().write_all(&float).unwrap();
    let saved = input.wait_with_output().unwrap();
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let tail = audio(&["inspect", "new.json", "tail"]);
    assert_eq!(tail["start"], 3);
    assert_eq!(tail["bit_depth"], "32f");
}

#[test]
fn sculpt_create_and_paint_texture_support_guarded_linear_light_strokes() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "mesh.obj"]);
    let help = sculpt(&["describe", "paint-texture"]);
    assert_eq!(help["batch_example"][0]["op"], "paint_texture");
    assert!(
        help["options"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| o["name"] != "--target")
    );
    let slot = ["--material", "Stone", "--tile", "1001"];
    let command = |verb: &str, tail: &[&str]| {
        let mut args = vec![verb, PROJECT];
        args.extend(slot);
        args.extend(tail);
        sculpt(&args)
    };
    command(
        "create-texture",
        &[
            "--width",
            "8",
            "--height",
            "8",
            "--background",
            "#000000",
            "--if-revision",
            "0",
        ],
    );
    let path = workspace.0.join(PROJECT);
    let initial = fs::read(&path).unwrap();
    for args in [
        &[
            "create-texture",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--width",
            "8",
            "--height",
            "8",
        ][..],
        &[
            "create-texture",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1002",
            "--width",
            "8",
            "--height",
            "8",
        ],
        &[
            "paint-texture",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--points",
            "[]",
        ],
        &[
            "paint-texture",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--points",
            "[[4.5,4.5]]",
            "--target",
            "pixels",
        ],
        &[
            "paint-texture",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--points",
            "[[4.5,4.5]]",
            "--if-revision",
            "0",
        ],
    ] {
        workspace.workspace_fails("sculpt", args);
        assert_eq!(fs::read(&path).unwrap(), initial);
    }
    let exported = || {
        let mut args = vec!["export-texture", PROJECT, "-"];
        args.extend(slot);
        let output = workspace
            .workspace_command("sculpt", &args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        decode_rgba_png(&output.stdout)
    };
    let spot = (4 * 8 + 4) * 4;
    command(
        "paint-texture",
        &[
            "--points",
            "[[4.5,4.5,0.5]]",
            "--size",
            "4",
            "--hardness",
            "0",
            "--color",
            "#ffffff",
            "--pressure",
            "opacity",
            "--if-revision",
            "1",
        ],
    );
    let (width, height, painted) = exported();
    assert_eq!((width, height), (8, 8));
    assert_eq!(&painted[spot..spot + 4], &[188, 188, 188, 255]);
    assert_eq!(&painted[spot + 4..spot + 8], &[137, 137, 137, 255]);
    assert_eq!(&painted[..4], &[0, 0, 0, 255]);
    command(
        "paint-texture",
        &[
            "--points",
            "[[4.5,4.5]]",
            "--size",
            "4",
            "--mode",
            "erase",
            "--if-revision",
            "2",
        ],
    );
    assert_eq!(exported().2[spot + 3], 0);
    sculpt(&["undo", PROJECT, "--if-revision", "3"]);
    assert_eq!(exported().2, painted);
    sculpt(&[
        "export-texture",
        PROJECT,
        "saved.png",
        "--material",
        "Stone",
        "--tile",
        "1001",
    ]);
    let saved = fs::read(workspace.0.join("saved.png")).unwrap();
    workspace.workspace_fails(
        "sculpt",
        &[
            "export-texture",
            PROJECT,
            "saved.png",
            "--material",
            "Stone",
            "--tile",
            "1001",
        ],
    );
    assert_eq!(fs::read(workspace.0.join("saved.png")).unwrap(), saved);
}

#[test]
fn docs_format_range_preserves_values_styles_blanks_and_undo() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r#"[{"op":"add_sheet","id":"budget"},{"op":"set_cell","sheet":"budget","cell":"A1","input":"-1234.55"}]"#,
    ]);
    let help = docs(&["describe", "format-range"]);
    assert_eq!(help["batch_example"][0]["op"], "format_range");
    assert_eq!(
        help["spreadsheet"]["formatting"]["xlsx_limits"]["maximum_distinct_custom_fills"],
        4094
    );
    docs(&[
        "format-range",
        PROJECT,
        "budget",
        "A1:B1",
        "--bold",
        "true",
        "--color",
        "#abcdef",
        "--number-format",
        "currency",
        "--if-revision",
        "1",
    ]);
    let read = || docs(&["read-range", PROJECT, "budget", "A1:B1"]);
    let formatted = read();
    assert_eq!(formatted["styles"]["B1"]["color"], "#ABCDEF");
    assert_eq!(formatted["rows"][0][0]["value"].as_f64(), Some(-1234.55));
    assert_eq!(formatted["rows"][0][0]["display"], "-$1,234.55");
    assert!(formatted["rows"][0][1].is_null());
    for flags in [
        vec!["--bold", "true", "--if-revision", "1"],
        vec!["--clear", "true", "--bold", "false"],
        vec!["--decimals", "10"],
        vec!["--bold", "true", "--bold", "false"],
    ] {
        let mut args = vec!["format-range", PROJECT, "budget", "A1:B1"];
        args.extend(flags);
        workspace.workspace_fails("docs", &args);
    }
    assert_eq!(read(), formatted);
    docs(&[
        "format-range",
        PROJECT,
        "budget",
        "A1:B1",
        "--bold",
        "false",
    ]);
    assert!(read()["styles"]["A1"].get("bold").is_none());
    docs(&[
        "format-range",
        PROJECT,
        "budget",
        "A1:B1",
        "--clear",
        "true",
    ]);
    assert!(read().get("styles").is_none());
    docs(&["undo", PROJECT]);
    assert_eq!(read()["rows"][0][0]["display"], "-$1,234.55");
}

#[test]
fn docs_xlsx_exports_shared_styles_on_blank_cells_and_spill_outputs() {
    use std::io::{Cursor, Read};

    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"add_sheet","id":"budget"},
        {"op":"add_sheet","id":"other"},
        {"op":"set_cell","sheet":"budget","cell":"A1","input":"=SEQUENCE(1,2)"},
        {"op":"format_range","sheet":"budget","range":"A1:C1","bold":true,"fill":"#ABCDEF","number_format":"currency"},
        {"op":"format_range","sheet":"other","range":"A1","bold":true,"fill":"#ABCDEF","number_format":"currency"},
        {"op":"format_range","sheet":"other","range":"A2","color":"#001122","align":"right","number_format":"percent","decimals":0}
    ]"##,
    ]);
    let output = workspace
        .workspace_command("docs", &["export", PROJECT, "-", "--format", "xlsx"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut zip = zip::ZipArchive::new(Cursor::new(output.stdout)).unwrap();
    let mut part = |name| {
        let mut text = String::new();
        zip.by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    };
    let styles = part("xl/styles.xml");
    assert!(styles.contains(r#"<cellXfs count="3">"#));
    assert!(styles.contains(r#"<fonts count="3">"#));
    assert!(styles.contains(r#"<fills count="3">"#));
    assert!(styles.contains(r#"formatCode="&quot;$&quot;#,##0.00""#));
    assert!(styles.contains(r#"formatCode="0%""#));
    assert!(styles.contains(r#"<alignment horizontal="right"/>"#));
    assert!(styles.contains(r#"<fgColor rgb="FFABCDEF"/>"#));
    assert!(styles.contains(r#"<color rgb="FF001122"/>"#));
    let sheet = part("xl/worksheets/sheet1.xml");
    assert!(sheet.contains(r#"<c r="A1" s="1" cm="1">"#));
    assert!(sheet.contains(r#"<c r="B1" s="1"><v>2</v></c>"#));
    assert!(sheet.contains(r#"<c r="C1" s="1"/>"#));
    let other = part("xl/worksheets/sheet2.xml");
    assert!(other.contains(r#"<c r="A1" s="1"/>"#));
    assert!(other.contains(r#"<c r="A2" s="2"/>"#));
    assert!(part("[Content_Types].xml").contains("spreadsheetml.styles+xml"));
    let rels = part("xl/_rels/workbook.xml.rels");
    assert!(rels.contains(r#"Id="rId3""#) && rels.contains(r#"Id="rId4""#));
}

#[test]
fn audio_sequencer_edits_round_trip_and_bounce_without_sample_assets() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    assert_eq!(audio(&["new", PROJECT])["revision"], 0);
    audio(&["set-tempo", PROJECT, "--bpm", "120", "--swing", "0.5"]);
    audio(&["add-pattern", PROJECT, "verse", "--name", "Verse"]);
    audio(&[
        "add-note",
        PROJECT,
        "verse",
        "hit",
        "--voice",
        "kick",
        "--start",
        "24",
        "--if-revision",
        "2",
    ]);
    let state = audio(&["inspect", PROJECT]);
    let seq = &state["audio"]["sequence"];
    assert_eq!(state["audio"]["sample_rate"], 48_000);
    assert_eq!(seq["patterns"][0]["notes"][0]["length"], 24);
    let help = audio(&["describe", "add-note"]);
    let sequencer = &help["sequencer"];
    assert_eq!(sequencer["ticks_per_quarter"], 96);
    assert_eq!(sequencer["limits"]["maximum_name_utf8_bytes"], 256);
    assert_eq!(sequencer["limits"]["maximum_expanded_events"], 65_536);
    assert_eq!(
        sequencer["limits"]["maximum_total_event_sample_frames"],
        32_000_000
    );
    let auditions = workspace
        .workspace_command("audio", &["bounce", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(
        auditions.status.success(),
        "{}",
        String::from_utf8_lossy(&auditions.stderr)
    );
    assert_eq!(&auditions.stdout[..4], b"RIFF");
    let samples = &auditions.stdout[44..];
    assert_eq!(samples.len(), 96_000 * 4);
    assert!(samples[..7_000 * 4].iter().all(|byte| *byte == 0));
    assert!(samples[7_000 * 4..].iter().any(|byte| *byte != 0));

    audio(&[
        "place-pattern",
        PROJECT,
        "first",
        "--pattern",
        "verse",
        "--start",
        "384",
        "--muted",
        "true",
    ]);
    let placed = audio(&["inspect", PROJECT]);
    assert_eq!(placed["audio"]["sequence"]["placements"][0]["start"], 384);
    for args in [
        vec!["remove-pattern", PROJECT, "verse"],
        vec!["set-note", PROJECT, "verse", "hit", "--velocity", "2"],
        vec![
            "set-placement",
            PROJECT,
            "first",
            "--track",
            "1",
            "--if-revision",
            "3",
        ],
        vec!["set-tempo", PROJECT, "--swing", "0.4", "--swing", "0.6"],
        vec![
            "apply",
            PROJECT,
            r#"[{"op":"set_note","pattern":"verse","id":"hit","pan":-1},{"op":"set_tempo","bpm":null}]"#,
        ],
    ] {
        workspace.workspace_fails("audio", &args);
    }
    assert_eq!(audio(&["inspect", PROJECT]), placed);
    let muted = workspace
        .workspace_command("audio", &["bounce", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(muted.status.success());
    assert_eq!(muted.stdout.len(), 44 + 192_000 * 4);
    assert!(muted.stdout[44..].iter().all(|byte| *byte == 0));
    audio(&["undo", PROJECT]);
    assert_eq!(
        audio(&["inspect", PROJECT])["audio"]["sequence"],
        seq.clone()
    );
    audio(&["set-pattern", PROJECT, "verse", "--name", "Lead"]);
    audio(&["set-note", PROJECT, "verse", "hit", "--pan", "-0.5"]);
    audio(&[
        "place-pattern",
        PROJECT,
        "first",
        "--pattern",
        "verse",
        "--start",
        "0",
    ]);
    audio(&[
        "set-placement",
        PROJECT,
        "first",
        "--track",
        "2",
        "--muted",
        "false",
    ]);
    let edited = audio(&["inspect", PROJECT]);
    let edited = &edited["audio"]["sequence"];
    assert_eq!(edited["patterns"][0]["name"], "Lead");
    assert_eq!(edited["patterns"][0]["notes"][0]["pan"], -0.5);
    assert_eq!(edited["placements"][0]["track"], 2);
    audio(&["remove-placement", PROJECT, "first"]);
    audio(&["remove-note", PROJECT, "verse", "hit"]);
    assert_eq!(
        audio(&["inspect", PROJECT])["audio"]["sequence"]["patterns"][0]["notes"],
        json!([])
    );
    audio(&["remove-pattern", PROJECT, "verse"]);
}

#[test]
fn audio_beat_exports_are_revision_guarded_and_no_clobber() {
    use std::io::{Cursor, Read};

    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    audio(&["new", PROJECT]);
    audio(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"set_tempo","swing":1},
        {"op":"add_pattern","id":"intro"},
        {"op":"add_note","pattern":"intro","id":"kick","voice":"kick","start":24},
        {"op":"add_note","pattern":"intro","id":"bass","voice":"bass","start":0},
        {"op":"place_pattern","id":"first","pattern":"intro","start":0}
    ]"#,
    ]);
    let before = audio(&["inspect", PROJECT]);
    let midi = audio(&[
        "export-midi",
        PROJECT,
        "beat.MIDI",
        "--pattern",
        "intro",
        "--if-revision",
        "1",
    ]);
    assert_eq!(midi["revision"], 1);
    let midi = fs::read(workspace.0.join("beat.MIDI")).unwrap();
    assert_eq!(&midi[..10], b"MThd\x00\x00\x00\x06\x00\x01");
    let single = workspace
        .workspace_command(
            "audio",
            &[
                "export-midi",
                PROJECT,
                "-",
                "--timing",
                "written",
                "--split",
                "single",
                "--drums",
                "authored",
            ],
        )
        .output()
        .unwrap();
    assert!(
        single.status.success(),
        "{}",
        String::from_utf8_lossy(&single.stderr)
    );
    assert_eq!(&single.stdout[..10], b"MThd\x00\x00\x00\x06\x00\x00");
    let stems = audio(&[
        "export-stems",
        PROJECT,
        "beat.zip",
        "--group",
        "track",
        "--bit-depth",
        "16",
        "--start",
        "0",
        "--end",
        "8000",
    ]);
    assert_eq!(stems["revision"], 1);
    let zip_bytes = fs::read(workspace.0.join("beat.zip")).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(&zip_bytes)).unwrap();
    let mut manifest = String::new();
    archive
        .by_name("manifest.json")
        .unwrap()
        .read_to_string(&mut manifest)
        .unwrap();
    let manifest: Value = serde_json::from_str(&manifest).unwrap();
    assert_eq!(manifest["sample_rate"], 48_000);
    assert_eq!(manifest["channels"], 2);
    assert_eq!(manifest["bit_depth"], "16");
    assert_eq!(manifest["frames"], 8_000);
    assert_eq!(manifest["group"], "track");
    assert_eq!(manifest["stems"][0]["track"], 0);
    let mut wav = Vec::new();
    archive
        .by_name(manifest["stems"][0]["file"].as_str().unwrap())
        .unwrap()
        .read_to_end(&mut wav)
        .unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(wav.len(), 44 + 8_000 * 4);
    assert!(wav[44..].iter().any(|byte| *byte != 0));
    for args in [
        vec!["export-midi", PROJECT, "beat.MIDI"],
        vec!["export-stems", PROJECT, "beat.zip"],
        vec!["export-midi", PROJECT, "stale.mid", "--if-revision", "0"],
        vec!["export-stems", PROJECT, "stale.zip", "--if-revision", "0"],
        vec!["export-midi", PROJECT, "invalid.mid", "--timing", "fast"],
        vec![
            "export-stems",
            PROJECT,
            "invalid.zip",
            "--start",
            "10",
            "--end",
            "5",
        ],
        vec!["export-stems", PROJECT, "invalid.zip", "--bit-depth", "8"],
    ] {
        workspace.workspace_fails("audio", &args);
    }
    assert_eq!(fs::read(workspace.0.join("beat.MIDI")).unwrap(), midi);
    assert_eq!(fs::read(workspace.0.join("beat.zip")).unwrap(), zip_bytes);
    for name in ["stale.mid", "stale.zip", "invalid.mid", "invalid.zip"] {
        assert!(!workspace.0.join(name).exists());
    }
    assert_eq!(audio(&["inspect", PROJECT]), before);
}

#[test]
fn audio_midi_import_inspects_and_places_patterns_without_replacing_projects() {
    // Format 0, 96 PPQ, 100 BPM, one note at ticks 0–24.
    let midi = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x13\0\xff\x51\x03\x09\x27\xc0\0\x90\x3c\x64\x18\x80\x3c\0\0\xff\x2f\0";
    let workspace = Workspace::new();
    fs::write(workspace.0.join("part.MIDI"), midi).unwrap();
    fs::write(workspace.0.join("bad.mid"), b"MThd").unwrap();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let info = audio(&["midi-info", "part.MIDI", "--split", "channel"]);
    assert_eq!(info["format"], 0);
    assert_eq!(info["ppq"], 96);
    assert_eq!(info["bpm"].as_f64(), Some(100.0));
    assert_eq!(info["notes"], 1);

    let mut child = workspace
        .workspace_command("audio", &["import", PROJECT, "-", "--split", "single"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(midi).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let initial = audio(&["inspect", PROJECT]);
    let sequence = &initial["audio"]["sequence"];
    assert_eq!(sequence["bpm"].as_f64(), Some(100.0));
    assert_eq!(sequence["patterns"][0]["notes"][0]["key"], 60);

    audio(&["set-tempo", PROJECT, "--bpm", "124", "--swing", "0.5"]);
    let tempo = audio(&["inspect", PROJECT]);
    for args in [
        vec!["import", PROJECT, "part.MIDI"],
        vec!["import", "bad.json", "bad.mid"],
        vec!["import", "id.json", "part.MIDI", "--id", "riff"],
        vec![
            "place-midi",
            PROJECT,
            "next",
            "part.MIDI",
            "--start",
            "384",
            "--if-revision",
            "0",
        ],
        vec!["place-midi", PROJECT, "next", "part.MIDI", "--start", "-1"],
        vec!["midi-info", "part.MIDI", "--split", "invalid"],
    ] {
        workspace.workspace_fails("audio", &args);
    }
    assert_eq!(audio(&["inspect", PROJECT]), tempo);
    assert!(!workspace.0.join("bad.json").exists());
    assert!(!workspace.0.join("id.json").exists());

    assert_eq!(
        audio(&[
            "place-midi",
            PROJECT,
            "next",
            "part.MIDI",
            "--split",
            "track",
            "--start",
            "384",
            "--if-revision",
            "1"
        ])["revision"],
        2
    );
    let placed = audio(&["inspect", PROJECT]);
    let sequence = &placed["audio"]["sequence"];
    assert_eq!(sequence["bpm"].as_f64(), Some(124.0));
    assert_eq!(sequence["swing"].as_f64(), Some(0.5));
    assert_eq!(sequence["patterns"].as_array().unwrap().len(), 2);
    assert!(
        sequence["placements"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["start"] == 384)
    );
    audio(&["undo", PROJECT]);
    assert_eq!(audio(&["inspect", PROJECT])["audio"], tempo["audio"]);
}

#[test]
fn canvas_frame_cli_groups_and_patches_layout_in_guarded_history() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let apply = r##"[
        {"op":"create","id":"first","kind":"rectangle","x":0,"y":0,"width":10,"height":6,"fill":"#123456"},
        {"op":"create","id":"second","kind":"rectangle","x":0,"y":0,"width":8,"height":6,"fill":"#123456"},
        {"op":"select","id":"second"}
    ]"##;
    workspace.ok(&["new", PROJECT, "--width", "120", "--height", "100"]);
    canvas(&["apply", PROJECT, apply]);
    assert_eq!(
        canvas(&["describe", "add-frame"])["batch_example"][1]["op"],
        "set_frame"
    );
    let before = canvas(&["inspect", PROJECT]);
    for flags in [
        vec![
            "--x", "1e99", "--y", "20", "--width", "80", "--height", "40",
        ],
        vec![
            "--x",
            "10",
            "--y",
            "20",
            "--width",
            "80",
            "--height",
            "40",
            "--padding",
            "2,3",
        ],
        vec![
            "--x",
            "10",
            "--y",
            "20",
            "--width",
            "80",
            "--height",
            "40",
            "--if-revision",
            "0",
        ],
    ] {
        let mut args = vec!["add-frame", PROJECT, "cards", "first", "second"];
        args.extend(flags);
        workspace.workspace_fails("canvas", &args);
    }
    assert_eq!(canvas(&["inspect", PROJECT]), before);
    let added = canvas(&[
        "add-frame",
        PROJECT,
        "cards",
        "first",
        "second",
        "--x",
        "10",
        "--y",
        "20",
        "--width",
        "80",
        "--height",
        "40",
        "--padding",
        "2,3,4,5",
        "--gap",
        "4",
        "--if-revision",
        "1",
    ]);
    assert_eq!(added["revision"], 2);
    let state = canvas(&["inspect", PROJECT]);
    let frame = &state["groups"][0]["frame"];
    assert_eq!(
        canvas(&["inspect", PROJECT, "cards"])["frame"],
        frame.clone()
    );
    assert_eq!(state["groups"][0]["members"], json!(["first", "second"]));
    assert_eq!(frame["width"].as_f64(), Some(80.0));
    assert_eq!(frame["padding"][3].as_f64(), Some(5.0));
    assert_eq!(
        workspace.ok(&["bounds", PROJECT, "first"])["x"].as_f64(),
        Some(15.0)
    );

    canvas(&[
        "set-frame",
        PROJECT,
        "@selection",
        "--gap",
        "-5",
        "--if-revision",
        "2",
    ]);
    let edited = canvas(&["inspect", PROJECT]);
    let frame = &edited["groups"][0]["frame"];
    assert_eq!(frame["gap"].as_f64(), Some(-5.0));
    assert_eq!(frame["height"].as_f64(), Some(40.0));
    assert_eq!(
        workspace.ok(&["bounds", PROJECT, "second"])["x"].as_f64(),
        Some(20.0)
    );
    workspace.workspace_fails(
        "canvas",
        &[
            "set-frame",
            PROJECT,
            "cards",
            "--gap",
            "10",
            "--if-revision",
            "2",
        ],
    );
    assert_eq!(canvas(&["inspect", PROJECT]), edited);
    canvas(&["clear-frame", PROJECT, "cards", "--if-revision", "3"]);
    let cleared = canvas(&["inspect", PROJECT]);
    assert!(cleared["groups"][0].get("frame").is_none());
    assert_eq!(cleared["layers"], edited["layers"]);
    canvas(&["undo", PROJECT]);
    assert_eq!(
        canvas(&["inspect", PROJECT])["groups"][0]["frame"],
        frame.clone()
    );
}

#[test]
fn canvas_frame_item_patches_fill_limits_and_absolute_history() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "120", "--height", "100"]);
    canvas(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"fixed","kind":"rectangle","x":0,"y":0,"width":20,"height":10,"fill":"#112233"},
        {"op":"create","id":"card","kind":"ellipse","x":0,"y":0,"width":12,"height":10,"fill":"#112233"},
        {"op":"group","id":"cards","members":["fixed","card"]},
        {"op":"set_frame","id":"cards","x":0,"y":0,"width":100,"height":40,"gap":10},
        {"op":"select","id":"card"}
    ]"##,
    ]);
    assert_eq!(
        canvas(&["describe", "set-frame-item"])["batch_example"][0]["op"],
        "set_frame_item"
    );
    let inspect = || canvas(&["inspect", PROJECT]);
    let card_bounds = || workspace.ok(&["bounds", PROJECT, "card"]);
    canvas(&[
        "set-frame-item",
        PROJECT,
        "@selection",
        "--fill-width",
        "true",
        "--min-width",
        "40",
        "--max-width",
        "60",
        "--if-revision",
        "1",
    ]);
    assert_eq!(card_bounds()["width"].as_f64(), Some(60.0));
    assert_eq!(
        inspect()["groups"][0]["frame_items"]["card"]["min_width"].as_f64(),
        Some(40.0)
    );
    canvas(&["set-frame-item", PROJECT, "card", "--max-width", "none"]);
    let filled = inspect();
    let item = &filled["groups"][0]["frame_items"]["card"];
    assert_eq!(item["fill_width"], true);
    assert!(item.get("max_width").is_none());
    assert_eq!(card_bounds()["width"].as_f64(), Some(70.0));
    for flags in [
        vec!["--absolute", "true"],
        vec!["--min-width", "80", "--max-width", "70"],
        vec!["--fill-width", "false", "--if-revision", "2"],
    ] {
        let mut args = vec!["set-frame-item", PROJECT, "card"];
        args.extend(flags);
        workspace.workspace_fails("canvas", &args);
    }
    assert_eq!(inspect(), filled);
    canvas(&[
        "set-frame-item",
        PROJECT,
        "card",
        "--fill-width",
        "false",
        "--absolute",
        "true",
    ]);
    let absolute = inspect();
    let item = &absolute["groups"][0]["frame_items"]["card"];
    assert_eq!(item["absolute"], true);
    assert!(item.get("min_width").is_none());
    let bounds_before = card_bounds();
    canvas(&["set-frame", PROJECT, "cards", "--gap", "22"]);
    let bounds_after = card_bounds();
    assert_eq!(bounds_after["x"], bounds_before["x"]);
    assert_eq!(bounds_after["width"], bounds_before["width"]);
    canvas(&[
        "clear-frame-item",
        PROJECT,
        "@selection",
        "--if-revision",
        "5",
    ]);
    assert!(inspect()["groups"][0].get("frame_items").is_none());
    canvas(&["undo", PROJECT]);
    assert_eq!(
        inspect()["groups"][0]["frame_items"]["card"]["absolute"],
        true
    );
}

#[test]
fn canvas_wrap_row_patches_signed_line_gap_and_undoes() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "120", "--height", "100"]);
    canvas(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"create","id":"first","kind":"rectangle","x":0,"y":0,"width":20,"height":10},
        {"op":"create","id":"second","kind":"rectangle","x":0,"y":0,"width":20,"height":10},
        {"op":"create","id":"third","kind":"rectangle","x":0,"y":0,"width":20,"height":10}
    ]"#,
    ]);
    assert_eq!(
        canvas(&["describe", "add-frame"])["frame"]["default_layout"]["wrap"],
        false
    );
    canvas(&[
        "add-frame",
        PROJECT,
        "cards",
        "first",
        "second",
        "third",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "42",
        "--height",
        "40",
        "--wrap",
        "true",
        "--gap",
        "2",
        "--line-gap",
        "3",
        "--lines",
        "packed",
        "--if-revision",
        "1",
    ]);
    let y = || workspace.ok(&["bounds", PROJECT, "third"])["y"].as_f64();
    assert_eq!(y(), Some(13.0));
    canvas(&[
        "set-frame",
        PROJECT,
        "cards",
        "--line-gap",
        "-2",
        "--if-revision",
        "2",
    ]);
    assert_eq!(y(), Some(8.0));
    let patched = canvas(&["inspect", PROJECT, "cards"]);
    assert_eq!(patched["frame"]["wrap"], true);
    assert_eq!(
        patched["frame"]["lines"].as_str().unwrap_or("packed"),
        "packed"
    );
    assert_eq!(patched["frame"]["width"].as_f64(), Some(42.0));
    for flags in [
        vec!["--wrap", "yes"],
        vec!["--lines", "stretch"],
        vec!["--line-gap", "NaN"],
        vec!["--line-gap", "4", "--if-revision", "2"],
    ] {
        let mut args = vec!["set-frame", PROJECT, "cards"];
        args.extend(flags);
        workspace.workspace_fails("canvas", &args);
    }
    assert_eq!(canvas(&["inspect", PROJECT, "cards"]), patched);
    canvas(&["undo", PROJECT]);
    assert_eq!(y(), Some(13.0));
    canvas(&["redo", PROJECT]);
    assert_eq!(y(), Some(8.0));
}

#[test]
fn canvas_grid_tracks_infer_counts_patch_and_reset() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "120", "--height", "100"]);
    canvas(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"create","id":"first","kind":"rectangle","x":0,"y":0,"width":10,"height":5},
        {"op":"create","id":"second","kind":"rectangle","x":0,"y":0,"width":10,"height":5},
        {"op":"create","id":"third","kind":"rectangle","x":0,"y":0,"width":10,"height":5}
    ]"#,
    ]);
    let help = canvas(&["describe", "add-frame"]);
    assert_eq!(help["frame"]["grid"]["example"]["direction"], "grid");
    canvas(&[
        "add-frame",
        PROJECT,
        "cards",
        "first",
        "second",
        "third",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "100",
        "--height",
        "40",
        "--direction",
        "grid",
        "--column-tracks",
        "20,1fr",
        "--row-tracks",
        "10,2fr,1fr",
        "--gap",
        "5",
        "--line-gap",
        "3",
    ]);
    let second_x = || workspace.ok(&["bounds", PROJECT, "second"])["x"].as_f64();
    let inspect = || canvas(&["inspect", PROJECT, "cards"]);
    assert_eq!(second_x(), Some(25.0));
    assert_eq!(
        workspace.ok(&["bounds", PROJECT, "third"])["y"].as_f64(),
        Some(13.0)
    );
    canvas(&[
        "set-frame",
        PROJECT,
        "cards",
        "--gap",
        "10",
        "--if-revision",
        "2",
    ]);
    let patched = inspect();
    assert_eq!(patched["frame"]["column_tracks"][0].as_f64(), Some(20.0));
    assert_eq!(patched["frame"]["rows"], 3);
    assert_eq!(patched["frame"]["row_tracks"][1], "2fr");
    assert_eq!(second_x(), Some(30.0));
    for flags in [
        vec!["--columns", "3", "--column-tracks", "20,1fr"],
        vec!["--rows", "129"],
        vec!["--row-tracks", "0fr,auto"],
        vec!["--gap", "12", "--if-revision", "2"],
    ] {
        let mut args = vec!["set-frame", PROJECT, "cards"];
        args.extend(flags);
        workspace.workspace_fails("canvas", &args);
    }
    assert_eq!(inspect(), patched);
    canvas(&[
        "set-frame",
        PROJECT,
        "cards",
        "--columns",
        "3",
        "--row-tracks",
        "none",
    ]);
    let reset = inspect();
    assert_eq!(reset["frame"]["columns"], 3);
    assert_eq!(reset["frame"]["rows"], 3);
    for axis in ["column_tracks", "row_tracks"] {
        assert!(reset["frame"][axis].as_array().is_none_or(Vec::is_empty));
    }
    canvas(&["undo", PROJECT]);
    assert_eq!(inspect(), patched);
}

#[test]
fn canvas_grid_spans_reserve_cells_and_cli_auto_clears_overrides() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "100", "--height", "100"]);
    canvas(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"create","id":"first","kind":"rectangle","x":0,"y":0,"width":10,"height":10},
        {"op":"create","id":"pin","kind":"rectangle","x":0,"y":0,"width":10,"height":10},
        {"op":"group","id":"cards","members":["first","pin"]},
        {"op":"set_frame","id":"cards","x":0,"y":0,"width":90,"height":60,"direction":"grid","columns":3}
    ]"#,
    ]);
    let help = canvas(&["describe", "set-frame-item"]);
    assert_eq!(help["frame_item"]["grid"]["example"]["column_span"], 2);
    canvas(&[
        "set-frame-item",
        PROJECT,
        "pin",
        "--column",
        "0",
        "--row",
        "0",
        "--column-span",
        "2",
        "--row-span",
        "2",
        "--horizontal",
        "center",
        "--vertical",
        "end",
        "--if-revision",
        "1",
    ]);
    assert_bounds(
        &workspace.ok(&["bounds", PROJECT, "pin"]),
        "pin",
        2,
        [25.0, 50.0, 10.0, 10.0],
    );
    assert_bounds(
        &workspace.ok(&["bounds", PROJECT, "first"]),
        "first",
        2,
        [60.0, 0.0, 10.0, 10.0],
    );
    let inspect = || canvas(&["inspect", PROJECT, "cards"]);
    let pinned = inspect();
    for flags in [
        vec!["--row", "128"],
        vec!["--column-span", "0"],
        vec!["--vertical", "stretch"],
        vec!["--horizontal", "auto", "--if-revision", "1"],
    ] {
        let mut args = vec!["set-frame-item", PROJECT, "pin"];
        args.extend(flags);
        workspace.workspace_fails("canvas", &args);
    }
    assert_eq!(inspect(), pinned);
    canvas(&[
        "set-frame-item",
        PROJECT,
        "pin",
        "--horizontal",
        "auto",
        "--vertical",
        "auto",
    ]);
    assert_bounds(
        &workspace.ok(&["bounds", PROJECT, "pin"]),
        "pin",
        3,
        [0.0, 0.0, 10.0, 10.0],
    );
    let aligned = inspect();
    assert_eq!(aligned["frame_items"]["pin"]["row_span"], 2);
    for name in ["horizontal", "vertical"] {
        assert!(aligned["frame_items"]["pin"].get(name).is_none());
    }
    canvas(&[
        "set-frame-item",
        PROJECT,
        "pin",
        "--column",
        "auto",
        "--row",
        "auto",
        "--column-span",
        "1",
        "--row-span",
        "1",
    ]);
    let automatic = inspect();
    for name in ["column", "row"] {
        assert!(automatic["frame_items"]["pin"].get(name).is_none());
    }
    assert_bounds(
        &workspace.ok(&["bounds", PROJECT, "first"]),
        "first",
        4,
        [0.0, 0.0, 10.0, 10.0],
    );
    canvas(&["undo", PROJECT]);
    assert_eq!(inspect(), aligned);
}

#[test]
fn canvas_prototype_navigates_read_only_with_board_local_hotspots() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "100", "--height", "100"]);
    canvas(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"add_board","id":"detail","name":"Detail","x":100,"y":0,"width":100,"height":100},
        {"op":"create","id":"open","kind":"rectangle","x":95,"y":5,"width":20,"height":10},
        {"op":"create","id":"home","kind":"rectangle","x":115,"y":5,"width":10,"height":10}
    ]"#,
    ]);
    canvas(&[
        "set-interaction",
        PROJECT,
        "open",
        "--board",
        "main",
        "--trigger",
        "click",
        "--target",
        "detail",
    ]);
    canvas(&[
        "set-interaction",
        PROJECT,
        "home",
        "--board",
        "detail",
        "--back",
        "--if-revision",
        "2",
    ]);
    let help = canvas(&["describe", "preview"]);
    assert_eq!(help["prototype"]["maximum_clicks"], 128);
    let first = canvas(&["preview", PROJECT]);
    assert_eq!(first["board"], "main");
    assert_eq!(first["hotspots"][0]["target"], "detail");
    assert_eq!(first["hotspots"][0]["width"].as_f64(), Some(5.0));
    let detail = canvas(&["preview", PROJECT, "--click", "open", "--if-revision", "3"]);
    assert_eq!(detail["revision"], 3);
    assert_eq!(detail["board"], "detail");
    assert_eq!(detail["history"], json!(["main"]));
    assert_eq!(detail["hotspots"][0]["x"].as_f64(), Some(15.0));
    let back = canvas(&["preview", PROJECT, "--click", "open", "--click", "home"]);
    assert_eq!(back["board"], "main");
    assert_eq!(back["history"], json!([]));
    let state = canvas(&["inspect", PROJECT]);
    for args in [
        vec!["preview", PROJECT, "--click", "home"],
        vec![
            "preview",
            PROJECT,
            "--start",
            "detail",
            "--if-revision",
            "2",
        ],
        vec![
            "set-interaction",
            PROJECT,
            "open",
            "--board",
            "main",
            "--target",
            "detail",
            "--back",
        ],
    ] {
        workspace.workspace_fails("canvas", &args);
    }
    assert_eq!(canvas(&["inspect", PROJECT]), state);
    canvas(&[
        "clear-interaction",
        PROJECT,
        "open",
        "--board",
        "main",
        "--if-revision",
        "3",
    ]);
    assert_eq!(canvas(&["preview", PROJECT])["hotspots"], json!([]));
    canvas(&["undo", PROJECT]);
    assert_eq!(canvas(&["preview", PROJECT])["hotspots"], first["hotspots"]);
}

#[test]
fn canvas_export_prototype_writes_all_boards_without_overwrite() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "30", "--height", "20"]);
    canvas(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"add_board","id":"detail","name":"Detail","x":30,"y":0,"width":30,"height":20},
        {"op":"add_board","id":"unused","name":"Unused","x":60,"y":0,"width":30,"height":20},
        {"op":"create","id":"open","kind":"rectangle","x":5,"y":5,"width":10,"height":10,"fill":"#112233"},
        {"op":"set_interaction","id":"open","board":"main","trigger":"click","action":"navigate","target":"detail"}
    ]"##,
    ]);
    assert_eq!(
        canvas(&["describe", "export-prototype"])["prototype_export"]["maximum_boards"],
        64
    );
    let before = canvas(&["inspect", PROJECT]);
    let success = canvas(&[
        "export-prototype",
        PROJECT,
        "player.HTML",
        "--start",
        "detail",
        "--if-revision",
        "1",
    ]);
    assert_eq!(success["revision"], 1);
    let bytes = fs::read(workspace.0.join("player.HTML")).unwrap();
    assert_eq!(success["bytes"], bytes.len());
    let html = std::str::from_utf8(&bytes).unwrap();
    let (_, payload) = html
        .split_once(r#"<script id="prototype-data" type="application/json">"#)
        .unwrap();
    let payload: Value = serde_json::from_str(payload.split_once("</script>").unwrap().0).unwrap();
    assert_eq!(payload["start"], "detail");
    let boards = payload["boards"].as_array().unwrap();
    assert_eq!(boards.len(), 3);
    assert_eq!(boards[2]["id"], "unused");
    assert!(boards.iter().all(|board| {
        board["image"]
            .as_str()
            .is_some_and(|image| image.starts_with("data:image/png;base64,"))
    }));
    let stdout = workspace
        .workspace_command(
            "canvas",
            &["export-prototype", PROJECT, "-", "--start", "detail"],
        )
        .output()
        .unwrap();
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    assert_eq!(stdout.stdout, bytes);
    for args in [
        vec!["export-prototype", PROJECT, "player.HTML"],
        vec![
            "export-prototype",
            PROJECT,
            "missing.html",
            "--start",
            "wrong",
        ],
        vec![
            "export-prototype",
            PROJECT,
            "missing.html",
            "--if-revision",
            "0",
        ],
    ] {
        workspace.workspace_fails("canvas", &args);
    }
    assert_eq!(fs::read(workspace.0.join("player.HTML")).unwrap(), bytes);
    assert!(!workspace.0.join("missing.html").exists());
    assert_eq!(canvas(&["inspect", PROJECT]), before);
}

#[test]
fn canvas_color_tokens_report_usage_and_keep_native_paint() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "50", "--height", "50"]);
    canvas(&[
        "apply",
        PROJECT,
        r#"[{"op":"create","id":"button","kind":"rectangle","x":0,"y":0,"width":20,"height":10}]"#,
    ]);
    assert_eq!(canvas(&["colors", PROJECT])["color_tokens"], json!([]));
    canvas(&[
        "add-color",
        PROJECT,
        "accent",
        "--value",
        "#3167ab",
        "--name",
        "Accent",
    ]);
    canvas(&[
        "bind-color",
        PROJECT,
        "button",
        "--field",
        "fill",
        "--token",
        "accent",
        "--if-revision",
        "2",
    ]);
    let listed = canvas(&["colors", PROJECT]);
    assert_eq!(listed["revision"], 3);
    assert_eq!(
        listed["usage"]["accent"],
        json!([{"id":"button","field":"fill"}])
    );
    let layer = || workspace.ok(&["inspect", PROJECT, "button"]);
    assert_eq!(layer()["fill_token"], "accent");
    workspace.ok(&["set", PROJECT, "button", "--locked", "true"]);
    canvas(&[
        "set-color",
        PROJECT,
        "accent",
        "--value",
        "#aabbcc",
        "--if-revision",
        "4",
    ]);
    assert_eq!(
        layer()["fill"].as_str().unwrap().to_ascii_lowercase(),
        "#aabbcc"
    );
    workspace.workspace_fails(
        "canvas",
        &["unbind-color", PROJECT, "button", "--field", "fill"],
    );
    workspace.workspace_fails(
        "canvas",
        &["set-color", PROJECT, "accent", "--value", "#1234"],
    );
    workspace.workspace_fails(
        "canvas",
        &["remove-color", PROJECT, "accent", "--if-revision", "4"],
    );
    assert_eq!(canvas(&["colors", PROJECT])["revision"], 5);
    workspace.ok(&["set", PROJECT, "button", "--locked", "false"]);
    workspace.ok(&["set", PROJECT, "button", "--fill", "#ABC"]);
    assert_eq!(layer()["fill_token"], "accent");
    workspace.ok(&["set", PROJECT, "button", "--fill", "#000000"]);
    assert!(layer().get("fill_token").is_none());
    canvas(&[
        "bind-color",
        PROJECT,
        "button",
        "--field",
        "fill",
        "--token",
        "accent",
    ]);
    canvas(&["unbind-color", PROJECT, "button", "--field", "fill"]);
    assert!(layer().get("fill_token").is_none());
    assert_eq!(
        layer()["fill"].as_str().unwrap().to_ascii_lowercase(),
        "#aabbcc"
    );
    canvas(&[
        "bind-color",
        PROJECT,
        "button",
        "--field",
        "fill",
        "--token",
        "accent",
    ]);
    canvas(&["remove-color", PROJECT, "accent"]);
    assert!(layer().get("fill_token").is_none());
    assert_eq!(
        layer()["fill"].as_str().unwrap().to_ascii_lowercase(),
        "#aabbcc"
    );
    assert_eq!(canvas(&["colors", PROJECT])["color_tokens"], json!([]));
}

#[test]
fn canvas_color_modes_list_and_apply_active_palette_with_guarded_history() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "50", "--height", "50"]);
    canvas(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","id":"button","kind":"rectangle","x":0,"y":0,"width":20,"height":10},
        {"op":"add_color","id":"accent","value":"#123"},
        {"op":"bind_color","id":"button","field":"fill","token":"accent"}
    ]"##,
    ]);
    let colors = || canvas(&["colors", PROJECT]);
    assert_eq!(colors()["active_color_mode"], "base");
    assert_eq!(colors()["resolved"]["accent"], "#123");
    canvas(&["add-color-mode", PROJECT, "dark", "--name", "Dark"]);
    canvas(&[
        "set-color",
        PROJECT,
        "accent",
        "--value",
        "#abc",
        "--mode",
        "dark",
    ]);
    canvas(&["add-color-mode", PROJECT, "copy", "--from", "dark"]);
    canvas(&["rename-color-mode", PROJECT, "copy", "--name", "Copy Theme"]);
    assert_eq!(colors()["resolved"]["accent"], "#123");
    canvas(&["use-color-mode", PROJECT, "dark", "--if-revision", "5"]);
    canvas(&["set-color", PROJECT, "accent", "--value", "#234"]);
    canvas(&["add-color", PROJECT, "label", "--value", "#fef"]);
    let active = colors();
    assert_eq!(active["color_tokens"][0]["value"], "#123");
    assert_eq!(active["active_color_mode"], "dark");
    assert_eq!(active["resolved"], json!({"accent":"#234","label":"#fef"}));
    let copy = active["color_modes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|mode| mode["id"] == "copy")
        .unwrap();
    assert_eq!(copy["name"], "Copy Theme");
    assert_eq!(copy["values"], json!({"accent":"#abc","label":"#fef"}));
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "button"])["fill"],
        "#234"
    );
    for args in [
        vec![
            "set-color",
            PROJECT,
            "accent",
            "--name",
            "Renamed",
            "--mode",
            "dark",
        ],
        vec!["remove-color-mode", PROJECT, "base"],
        vec!["use-color-mode", PROJECT, "base", "--if-revision", "5"],
    ] {
        workspace.workspace_fails("canvas", &args);
    }
    assert_eq!(colors(), active);
    canvas(&["remove-color-mode", PROJECT, "dark"]);
    assert_eq!(colors()["active_color_mode"], "base");
    assert_eq!(
        workspace.ok(&["inspect", PROJECT, "button"])["fill"],
        "#123"
    );
    canvas(&["undo", PROJECT]);
    assert_eq!(colors()["resolved"], active["resolved"]);
}

#[test]
fn canvas_palette_export_preserves_base_and_modes_in_json_and_css() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "50", "--height", "50"]);
    canvas(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"add_color","id":"accent","name":"Brand / Accent","value":"#010203"},
        {"op":"add_color_mode","id":"dark","name":"Dark"},
        {"op":"set_color","id":"accent","value":"#aabbcc","mode":"dark"},
        {"op":"use_color_mode","id":"dark"}
    ]"##,
    ]);
    assert_eq!(
        canvas(&["describe", "export-colors"])["palette_export"]["default_collection"],
        "Project"
    );
    let state = canvas(&["colors", PROJECT]);
    let output = workspace
        .workspace_command("canvas", &["export-colors", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let dtcg: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(dtcg["Project"]["Brand"]["Accent"].get("$value").is_some());
    let saved = canvas(&[
        "export-colors",
        PROJECT,
        "palette.CSS",
        "--if-revision",
        "1",
    ]);
    assert_eq!(saved["format"], "css");
    let css = fs::read_to_string(workspace.0.join("palette.CSS")).unwrap();
    assert!(css.contains(":root"));
    assert!(css.contains("[data-project=\"Dark\"]"));
    assert!(css.contains("#010203"));
    assert!(css.contains("#aabbcc"));
    for args in [
        vec!["export-colors", PROJECT, "palette.CSS"],
        vec!["export-colors", PROJECT, "stale.json", "--if-revision", "0"],
        vec!["export-colors", PROJECT, "stale.json", "--format", "yaml"],
    ] {
        workspace.workspace_fails("canvas", &args);
    }
    assert!(!workspace.0.join("stale.json").exists());
    assert_eq!(
        fs::read_to_string(workspace.0.join("palette.CSS")).unwrap(),
        css
    );
    assert_eq!(canvas(&["colors", PROJECT]), state);
}

#[test]
fn canvas_palette_import_previews_and_updates_bound_colors_from_stdin() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "50", "--height", "50"]);
    workspace.ok(&["new", "source.json", "--width", "50", "--height", "50"]);
    canvas(&[
        "apply",
        "source.json",
        r##"[
        {"op":"add_color","id":"ink","name":"Brand/Ink","value":"#123"},
        {"op":"add_color","id":"surface","name":"Surface","value":"#fff"},
        {"op":"add_color_mode","id":"dark","name":"Dark"},
        {"op":"set_color","id":"ink","value":"#abc","mode":"dark"}
    ]"##,
    ]);
    canvas(&[
        "export-colors",
        "source.json",
        "palette.json",
        "--collection",
        "Studio Colors",
    ]);
    canvas(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"add_color","id":"native-ink","name":"Brand/Ink","value":"#000"},
        {"op":"add_color_mode","id":"night","name":"Dark"},
        {"op":"use_color_mode","id":"night"},
        {"op":"create","id":"button","kind":"rectangle","x":0,"y":0,"width":10,"height":10},
        {"op":"bind_color","id":"button","field":"fill","token":"native-ink"}
    ]"##,
    ]);
    for verb in ["preview-colors", "import-colors"] {
        let help = canvas(&["describe", verb]);
        assert!(
            help["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|option| option["name"] == "--if-revision")
        );
    }
    let before = canvas(&["colors", PROJECT]);
    let preview = canvas(&[
        "preview-colors",
        PROJECT,
        "palette.json",
        "--if-revision",
        "1",
    ]);
    assert_eq!(preview["revision"], 1);
    assert_eq!(preview["collection"], "Studio Colors");
    assert_eq!(preview["added"], 1);
    assert_eq!(preview["updated"], 1);
    assert!(
        preview["colors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|color| color["update"] == true && color["id"] == "native-ink")
    );
    workspace.workspace_fails("canvas", &["import-colors", PROJECT, "palette.json"]);
    workspace.workspace_fails(
        "canvas",
        &[
            "import-colors",
            PROJECT,
            "palette.json",
            "--update",
            "--if-revision",
            "0",
        ],
    );
    assert_eq!(canvas(&["colors", PROJECT]), before);
    let mut child = workspace
        .workspace_command(
            "canvas",
            &[
                "import-colors",
                PROJECT,
                "-",
                "--update",
                "--if-revision",
                "1",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&fs::read(workspace.0.join("palette.json")).unwrap())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let after = canvas(&["colors", PROJECT]);
    assert_eq!(after["active_color_mode"], "night");
    let ink = workspace.ok(&["inspect", PROJECT, "button"]);
    assert_eq!(ink["fill_token"], "native-ink");
    let hex = ink["fill"].as_str().unwrap().to_ascii_lowercase();
    assert!(matches!(hex.as_str(), "#abc" | "#aabbcc"));
    canvas(&["undo", PROJECT]);
    assert_eq!(canvas(&["colors", PROJECT])["resolved"], before["resolved"]);
}

#[test]
fn docs_slide_chart_defaults_match_reference_and_keep_explicit_geometry() {
    let workspace = Workspace::new();
    let run = |args: &[&str]| workspace.workspace_ok("docs", args);
    run(&["new", "deck.json"]);
    run(&["add-slide", "deck.json", "field"]);
    fs::write(
        workspace.0.join("chart.json"),
        r#"{"categories":["Mar"],"series":[{"name":"North","values":[12]}]}"#,
    )
    .unwrap();
    let created = run(&[
        "set-slide-chart",
        "deck.json",
        "field",
        "visits",
        "chart.json",
        "--if-revision",
        "1",
    ]);
    assert_eq!(
        created["objects"][0]["bounds"],
        json!([144.0, 81.0, 672.0, 378.0])
    );
    run(&[
        "set-slide-object",
        "deck.json",
        "field",
        "visits",
        "--bounds",
        "398,85,490,330",
        "--if-revision",
        "2",
    ]);
    fs::write(
        workspace.0.join("chart.json"),
        r#"{"categories":["Mar"],"series":[{"name":"North","values":[20]}]}"#,
    )
    .unwrap();
    let edited = run(&[
        "set-slide-chart",
        "deck.json",
        "field",
        "visits",
        "chart.json",
        "--if-revision",
        "3",
    ]);
    assert_eq!(
        edited["objects"][0]["bounds"],
        json!([398.0, 85.0, 490.0, 330.0])
    );
    assert_eq!(
        edited["objects"][0]["content"]["chart"]["series"][0]["values"],
        json!([20.0])
    );
}

#[test]
fn docs_slides_preserve_authored_text_and_guarded_history() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    assert_eq!(
        docs(&["slides", PROJECT, "--if-revision", "0"]),
        json!({"revision":0,"theme":"paper","slides":[]})
    );
    docs(&[
        "add-slide",
        PROJECT,
        "intro",
        "--layout",
        "title",
        "--title",
        "Morning",
        "--notes",
        "--if-revision",
    ]);
    docs(&[
        "add-slide",
        PROJECT,
        "appendix",
        "--hidden",
        "true",
        "--body",
        "Details",
        "--after",
        "intro",
        "--if-revision",
        "1",
    ]);
    docs(&["duplicate-slide", PROJECT, "intro", "copy"]);
    docs(&["move-slide", PROJECT, "appendix", "0"]);
    docs(&[
        "set-slide",
        PROJECT,
        "copy",
        "--layout",
        "two-column",
        "--secondary",
        "More",
    ]);
    docs(&["set-slide-theme", PROJECT, "midnight"]);
    let full = docs(&["slides", PROJECT]);
    assert_eq!(full["theme"], "midnight");
    assert_eq!(full["slides"][0]["id"], "appendix");
    assert_eq!(full["slides"][1]["notes"], "--if-revision");
    assert_eq!(full["slides"][2]["secondary"], "More");
    let visible = docs(&["slides", PROJECT, "--visible", "--if-revision", "6"]);
    assert_eq!(visible["revision"], 6);
    assert!(
        docs(&["describe", "slides"])["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|option| option["name"] == "--if-revision")
    );
    assert_eq!(visible["slides"].as_array().unwrap().len(), 2);
    assert!(visible["slides"][0].get("notes").is_none());
    for args in [
        vec!["slides", PROJECT, "--visible", "--if-revision", "5"],
        vec![
            "set-slide",
            PROJECT,
            "copy",
            "--title",
            "Stale",
            "--if-revision",
            "0",
        ],
        vec!["set-slide", PROJECT, "copy", "--after", "appendix"],
        vec!["move-slide", PROJECT, "copy", "-1"],
        vec!["set-slide-theme", PROJECT, "invalid"],
    ] {
        workspace.workspace_fails("docs", &args);
    }
    assert_eq!(docs(&["slides", PROJECT]), full);
    docs(&["remove-slide", PROJECT, "intro"]);
    assert_eq!(
        docs(&["slides", PROJECT])["slides"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    docs(&["undo", PROJECT]);
    assert_eq!(docs(&["slides", PROJECT])["slides"], full["slides"]);
}

#[test]
fn docs_export_slides_filters_hidden_notes_and_protects_destinations() {
    use std::io::{Cursor, Read};
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    workspace.workspace_fails("docs", &["export-slides", PROJECT, "empty.pptx"]);
    docs(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"add_slide","id":"front","title":"Front","body":"Body text","secondary":"Dormant text","notes":"A speaker note"},
        {"op":"add_slide","id":"secret","title":"Secret","hidden":true}
    ]"#,
    ]);
    docs(&["export-slides", PROJECT, "full.PPTX", "--if-revision", "1"]);
    let saved = fs::read(workspace.0.join("full.PPTX")).unwrap();
    let mut full = zip::ZipArchive::new(Cursor::new(&saved)).unwrap();
    assert!(full.by_name("ppt/slides/slide2.xml").is_ok());
    assert!(full.by_name("ppt/notesSlides/notesSlide1.xml").is_ok());
    let mut slide = String::new();
    full.by_name("ppt/slides/slide1.xml")
        .unwrap()
        .read_to_string(&mut slide)
        .unwrap();
    assert!(slide.contains("Body text"));
    assert!(!slide.contains("Dormant text"));
    let visible = workspace
        .workspace_command("docs", &["export-slides", PROJECT, "-", "--visible"])
        .output()
        .unwrap();
    assert!(
        visible.status.success(),
        "{}",
        String::from_utf8_lossy(&visible.stderr)
    );
    let visible = zip::ZipArchive::new(Cursor::new(visible.stdout)).unwrap();
    assert!(
        !visible
            .file_names()
            .any(|name| name.unwrap().starts_with("ppt/notesSlides/"))
    );
    assert!(
        !visible
            .file_names()
            .any(|name| name.unwrap() == "ppt/slides/slide2.xml")
    );
    workspace.workspace_fails("docs", &["export-slides", PROJECT, "full.PPTX"]);
    workspace.workspace_fails(
        "docs",
        &["export-slides", PROJECT, "bad.pptx", "--if-revision", "0"],
    );
    workspace.workspace_fails("docs", &["export-slides", PROJECT, "bad.7z"]);
    assert_eq!(fs::read(workspace.0.join("full.PPTX")).unwrap(), saved);
    for file in ["empty.pptx", "bad.pptx", "bad.7z"] {
        assert!(!workspace.0.join(file).exists());
    }
}

#[test]
fn docs_import_pptx_reopens_editable_deck_from_file_and_stdin() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"set_slide_theme","theme":"midnight"},
        {"op":"add_slide","id":"front","layout":"two-column","title":"Open","body":"Left","secondary":"Right","notes":"Presenter"},
        {"op":"add_slide","id":"hidden","layout":"section","title":"Secret","hidden":true}
    ]"#,
    ]);
    workspace.workspace_fails("docs", &["export", PROJECT, "wrong.pptx"]);
    workspace.workspace_fails(
        "docs",
        &["export", PROJECT, "wrong.pptx", "--format", "txt"],
    );
    assert!(!workspace.0.join("wrong.pptx").exists());
    docs(&["export-slides", PROJECT, "slides.PPTX"]);
    let bytes = fs::read(workspace.0.join("slides.PPTX")).unwrap();
    assert_eq!(
        docs(&["describe", "import"])["slide_import"]["maximum_input_bytes"],
        32 * 1024 * 1024
    );
    assert_eq!(
        docs(&["import", "reopened.json", "slides.PPTX"])["revision"],
        0
    );
    let deck = docs(&["slides", "reopened.json"]);
    assert_eq!(deck["theme"], "midnight");
    assert_eq!(deck["slides"][0]["layout"], "two-column");
    assert_eq!(deck["slides"][0]["notes"], "Presenter");
    assert_eq!(deck["slides"][0]["secondary"], "Right");
    assert_eq!(deck["slides"][1]["hidden"], true);
    let id = deck["slides"][0]["id"].as_str().unwrap();
    docs(&[
        "set-slide",
        "reopened.json",
        id,
        "--title",
        "Edited",
        "--if-revision",
        "0",
    ]);
    assert_eq!(
        docs(&["slides", "reopened.json"])["slides"][0]["title"],
        "Edited"
    );
    let mut child = workspace
        .workspace_command("docs", &["import", "piped.json", "-", "--format", "pptx"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&bytes).unwrap();
    let status = child.wait_with_output().unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert_eq!(docs(&["slides", "piped.json"]), deck);
    fs::write(workspace.0.join("invalid.pptx"), b"broken").unwrap();
    for args in [
        vec!["import", PROJECT, "slides.PPTX"],
        vec!["import", "missing.json", "invalid.pptx"],
        vec!["import", "missing.json", "slides.PPTX", "--format", "txt"],
    ] {
        workspace.workspace_fails("docs", &args);
    }
    assert!(!workspace.0.join("missing.json").exists());
}

#[test]
fn docs_slides_round_trip_embedded_clips_in_powerpoint_variants() {
    use std::io::{Cursor, Read};
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let wav = support::pulse_wav(1, 48_000);
    let video = include_bytes!("support/slide-exchange.webm");
    fs::write(workspace.0.join("tone.wav"), &wav).unwrap();
    fs::write(workspace.0.join("field.webm"), video).unwrap();
    docs(&["new", PROJECT]);
    docs(&["add-slide", PROJECT, "front", "--title", "Field test"]);
    docs(&["add-slide", PROJECT, "private", "--hidden", "true"]);
    docs(&["place-slide-clip", PROJECT, "front", "tone", "tone.wav"]);
    docs(&[
        "place-slide-clip",
        PROJECT,
        "front",
        "motion",
        "field.webm",
        "--bounds",
        "64,48,640,360",
    ]);
    docs(&["place-slide-clip", PROJECT, "private", "secret", "tone.wav"]);
    let saved = fs::read(workspace.0.join(PROJECT)).unwrap();
    for (extension, kind) in [
        ("pptx", "presentation"),
        ("potx", "template"),
        ("ppsx", "slideshow"),
    ] {
        let output = format!("slides.{extension}");
        docs(&[
            "export-slides",
            PROJECT,
            &output,
            "--visible",
            "--if-revision",
            "5",
        ]);
        let package = fs::read(workspace.0.join(&output)).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(&package)).unwrap();
        let mut content_types = String::new();
        archive
            .by_name("[Content_Types].xml")
            .unwrap()
            .read_to_string(&mut content_types)
            .unwrap();
        assert!(content_types.contains(&format!("presentationml.{kind}.main+xml")));
        for (part, expected) in [
            ("ppt/media/clip-1.wav", wav.as_slice()),
            ("ppt/media/clip-2.webm", video.as_slice()),
        ] {
            let mut bytes = Vec::new();
            archive
                .by_name(part)
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            assert_eq!(bytes, expected);
        }
        assert!(archive.by_name("ppt/media/clip-3.wav").is_err());
        let imported = format!("reopened-{extension}.json");
        docs(&["import", &imported, &output]);
        let clips = docs(&["read-slide-playback", &imported, "slide-1"])["clips"].clone();
        assert_eq!(clips.as_array().unwrap().len(), 2);
        assert_eq!(clips[0]["id"], "tone");
        assert_eq!(clips[0]["name"], "tone.wav");
        assert_eq!(clips[0]["has_poster"], true);
        assert_eq!(clips[1]["id"], "motion");
        assert_eq!(clips[1]["media_type"], "video/webm");
        assert_eq!(clips[1]["bounds"], json!([64.0, 48.0, 640.0, 360.0]));
        assert_eq!(clips[1]["has_poster"], true);
        workspace.workspace_fails("docs", &["export-slides", PROJECT, &output]);
        assert_eq!(fs::read(workspace.0.join(output)).unwrap(), package);
    }
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), saved);

    let package = fs::read(workspace.0.join("slides.pptx")).unwrap();
    let mut source = zip::ZipArchive::new(Cursor::new(package)).unwrap();
    let mut trimmed = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..source.len() {
        let mut part = source.by_index(index).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut data = Vec::new();
        part.read_to_end(&mut data).unwrap();
        if name == "ppt/slides/slide1.xml" {
            let xml = String::from_utf8(data).unwrap();
            let changed = xml.replace(
                r#"r:embed="rId4"/></p:ext>"#,
                r#"r:embed="rId4"><p14:trim st="100" end="120"/></p14:media></p:ext>"#,
            );
            assert_ne!(changed, xml);
            data = changed.into_bytes();
        }
        trimmed
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        trimmed.write_all(&data).unwrap();
    }
    fs::write(
        workspace.0.join("trimmed.pptx"),
        trimmed.finish().unwrap().into_inner(),
    )
    .unwrap();
    let failure = workspace
        .workspace_command("docs", &["import", "trimmed.json", "trimmed.pptx"])
        .output()
        .unwrap();
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("trim"));
    assert!(!workspace.0.join("trimmed.json").exists());
}

#[test]
fn docs_outline_previews_and_imports_as_one_guarded_edit() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"add_slide","id":"slide-1","title":"Existing"},
        {"op":"add_slide","id":"last","title":"Last"}
    ]"#,
    ]);
    fs::write(
        workspace.0.join("outline.md"),
        "# Intro\n- First point\n  - Nested point\n\n## Next\n- Final point\n",
    )
    .unwrap();
    let preview = docs(&[
        "preview-outline",
        PROJECT,
        "outline.md",
        "--after",
        "slide-1",
        "--if-revision",
        "1",
    ]);
    assert_eq!(preview["revision"], 1);
    assert_eq!(preview["format"], "markdown");
    assert_eq!(preview["added"], 2);
    assert_eq!(preview["slides"][0]["id"], "slide-2");
    assert_eq!(preview["slides"][0]["title"], "Intro");
    assert!(
        preview["slides"][0]["body"]
            .as_str()
            .unwrap()
            .contains("Nested point")
    );
    workspace.workspace_fails(
        "docs",
        &[
            "import-outline",
            PROJECT,
            "outline.md",
            "--if-revision",
            "0",
        ],
    );
    workspace.workspace_fails(
        "docs",
        &[
            "import-outline",
            PROJECT,
            "outline.md",
            "--after",
            "missing",
        ],
    );
    let before = docs(&["slides", PROJECT]);
    let mut child = workspace
        .workspace_command(
            "docs",
            &[
                "import-outline",
                PROJECT,
                "-",
                "--format",
                "text",
                "--after",
                "slide-1",
                "--if-revision",
                "1",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"Intro\n  First point\nNext\n\tFinal point\n")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let saved = docs(&["slides", PROJECT]);
    assert_eq!(saved["revision"], 2);
    assert_eq!(saved["slides"][1]["id"], "slide-2");
    assert_eq!(saved["slides"][1]["layout"], "content");
    assert_eq!(saved["slides"][2]["body"], "Final point");
    assert_eq!(saved["slides"][3]["id"], "last");
    docs(&["undo", PROJECT]);
    assert_eq!(docs(&["slides", PROJECT])["slides"], before["slides"]);
}

#[test]
fn docs_render_slide_pins_hidden_slide_png_and_jpeg_outputs() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "add-slide",
        PROJECT,
        "hero",
        "--title",
        "Editable slide",
        "--body",
        "Body",
        "--notes",
        "Speaker only",
        "--hidden",
        "true",
    ]);
    let png = workspace
        .workspace_command(
            "docs",
            &[
                "render-slide",
                PROJECT,
                "hero",
                "-",
                "--scale",
                "2",
                "--if-revision",
                "1",
            ],
        )
        .output()
        .unwrap();
    assert!(
        png.status.success(),
        "{}",
        String::from_utf8_lossy(&png.stderr)
    );
    assert_eq!(&png.stdout[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(
        u32::from_be_bytes(png.stdout[16..20].try_into().unwrap()),
        1920
    );
    assert_eq!(
        u32::from_be_bytes(png.stdout[20..24].try_into().unwrap()),
        1080
    );
    let transparent = docs(&[
        "render-slide",
        PROJECT,
        "hero",
        "transparent.png",
        "--transparent",
        "--if-revision",
        "1",
    ]);
    assert_eq!(transparent["transparent"], true);
    let (_, _, rgba) = decode_rgba_png(&fs::read(workspace.0.join("transparent.png")).unwrap());
    assert_eq!(rgba[3], 0);
    let summary = docs(&["render-slide", PROJECT, "hero", "hero.JPEG"]);
    assert_eq!(summary["format"], "jpeg");
    assert_eq!(summary["revision"], 1);
    let jpeg = fs::read(workspace.0.join("hero.JPEG")).unwrap();
    assert_eq!(&jpeg[..3], b"\xff\xd8\xff");
    for args in [
        vec!["render-slide", PROJECT, "hero", "hero.JPEG"],
        vec![
            "render-slide",
            PROJECT,
            "hero",
            "-",
            "--format",
            "jpeg",
            "--transparent",
        ],
        vec![
            "render-slide",
            PROJECT,
            "hero",
            "bad.png",
            "--if-revision",
            "0",
        ],
        vec!["render-slide", PROJECT, "missing", "bad.png"],
        vec!["render-slide", PROJECT, "hero", "bad.png", "--scale", "5"],
        vec![
            "render-slide",
            PROJECT,
            "hero",
            "bad.png",
            "--format",
            "jpeg",
        ],
    ] {
        workspace.workspace_fails("docs", &args);
    }
    assert_eq!(fs::read(workspace.0.join("hero.JPEG")).unwrap(), jpeg);
    assert!(!workspace.0.join("bad.png").exists());
    assert_eq!(docs(&["slides", PROJECT])["revision"], 1);
}

#[test]
fn docs_slide_gif_exports_ranges_and_guards_destinations() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"add_slide","id":"intro","title":"Intro"},
        {"op":"add_slide","id":"hidden","title":"Not normally exported","hidden":true},
        {"op":"add_slide","id":"end","title":"End"}
    ]"#,
    ]);
    let summary = docs(&[
        "export-slides",
        PROJECT,
        "output.GIF",
        "--width",
        "80",
        "--seconds-per-slide",
        "2.55",
        "--once",
        "--slides",
        "3,2,1,3",
        "--if-revision",
        "1",
    ]);
    assert_eq!(summary["format"], "gif");
    assert_eq!(summary["width"], 80);
    assert_eq!(summary["height"], 45);
    assert_eq!(summary["frames"], 2);
    assert_eq!(summary["delay_centiseconds"], 255);
    let bytes = fs::read(workspace.0.join("output.GIF")).unwrap();
    let mut decoded = gif::DecodeOptions::new()
        .read_info(std::io::Cursor::new(&bytes))
        .unwrap();
    assert_eq!((decoded.width(), decoded.height()), (80, 45));
    let mut delays = Vec::new();
    while let Some(frame) = decoded.read_next_frame().unwrap() {
        delays.push(frame.delay);
    }
    assert_eq!(delays, vec![255, 255]);
    let output = workspace
        .workspace_command(
            "docs",
            &[
                "export-slides",
                PROJECT,
                "-",
                "--format",
                "gif",
                "--width",
                "80",
                "--seconds-per-slide",
                "2.55",
                "--once",
                "--slides",
                "3,2,1,3",
            ],
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, bytes);
    for args in [
        vec!["export-slides", PROJECT, "output.GIF"],
        vec![
            "export-slides",
            PROJECT,
            "invalid.gif",
            "--if-revision",
            "0",
        ],
        vec!["export-slides", PROJECT, "invalid.gif", "--width", "15"],
        vec!["export-slides", PROJECT, "invalid.gif", "--slides", "7"],
        vec!["export-slides", PROJECT, "invalid.gif", "--visible"],
        vec!["export-slides", PROJECT, "invalid.gif", "--format", "pptx"],
        vec!["export-slides", PROJECT, "invalid.pptx", "--include-hidden"],
    ] {
        workspace.workspace_fails("docs", &args);
    }
    assert_eq!(fs::read(workspace.0.join("output.GIF")).unwrap(), bytes);
    assert!(!workspace.0.join("invalid.gif").exists());
    assert!(!workspace.0.join("invalid.pptx").exists());
}

#[test]
fn docs_slide_pdf_reports_page_geometry_and_protects_destinations() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"add_slide","id":"intro","title":"Intro","notes":"Presenter only"},
        {"op":"add_slide","id":"hidden","title":"Hidden","hidden":true},
        {"op":"add_slide","id":"end","title":"End"}
    ]"#,
    ]);
    let full = docs(&["export-slides", PROJECT, "slides.PDF", "--if-revision", "1"]);
    assert_eq!(full["layout"], "slides");
    assert_eq!(full["pages"], 2);
    assert_eq!(full["slides"], 2);
    assert_eq!(full["width"].as_f64(), Some(960.0));
    assert_eq!(full["height"].as_f64(), Some(540.0));
    let saved = fs::read(workspace.0.join("slides.PDF")).unwrap();
    assert!(saved.starts_with(b"%PDF-"));
    let handout = docs(&[
        "export-slides",
        PROJECT,
        "handout.pdf",
        "--layout",
        "handouts",
        "--include-hidden",
        "--slides",
        "3,2,3",
        "--per-page",
        "2",
        "--orientation",
        "landscape",
    ]);
    assert_eq!(handout["pages"], 1);
    assert_eq!(handout["slides"], 2);
    assert_eq!(handout["width"].as_f64(), Some(792.0));
    assert_eq!(handout["height"].as_f64(), Some(612.0));
    for args in [
        vec!["export-slides", PROJECT, "slides.PDF"],
        vec!["export-slides", PROJECT, "bad.pdf", "--if-revision", "0"],
        vec![
            "export-slides",
            PROJECT,
            "bad.pdf",
            "--orientation",
            "portrait",
        ],
        vec![
            "export-slides",
            PROJECT,
            "bad.pdf",
            "--layout",
            "notes",
            "--per-page",
            "1",
        ],
        vec![
            "export-slides",
            PROJECT,
            "bad.pdf",
            "--layout",
            "handouts",
            "--per-page",
            "5",
        ],
        vec!["export-slides", PROJECT, "bad.pdf", "--format", "gif"],
        vec!["export-slides", PROJECT, "bad.gif", "--no-text-layer"],
    ] {
        workspace.workspace_fails("docs", &args);
    }
    assert_eq!(fs::read(workspace.0.join("slides.PDF")).unwrap(), saved);
    assert!(!workspace.0.join("bad.pdf").exists());
    assert!(!workspace.0.join("bad.gif").exists());
}

#[test]
fn sculpt_glb_export_pins_binary_geometry_and_keeps_obj_default() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    workspace.ok(&["new", "blank.json", "--width", "20", "--height", "20"]);
    workspace.workspace_fails("sculpt", &["export", "blank.json", "empty.glb"]);
    assert!(!workspace.0.join("empty.glb").exists());
    fs::write(workspace.0.join("tri.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "tri.obj"]);
    sculpt(&["set-mesh", PROJECT, "--x", "2"]);
    sculpt(&[
        "create-texture",
        PROJECT,
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--width",
        "8",
        "--height",
        "8",
    ]);
    sculpt(&[
        "paint-texture",
        PROJECT,
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--points",
        "[[4,4]]",
        "--color",
        "#284a7c",
    ]);
    assert_eq!(
        sculpt(&["describe", "export"])["glb"]["media_type"],
        "model/gltf-binary"
    );
    let summary = sculpt(&["export", PROJECT, "mesh.GLB", "--if-revision", "3"]);
    assert_eq!(summary["format"], "glb");
    let bytes = fs::read(workspace.0.join("mesh.GLB")).unwrap();
    assert_eq!(&bytes[..8], b"glTF\x02\0\0\0");
    assert_eq!(
        u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize,
        bytes.len()
    );
    assert!(
        bytes
            .windows(8)
            .any(|window| window == b"\x89PNG\r\n\x1a\n")
    );
    let stdout = workspace
        .workspace_command("sculpt", &["export", PROJECT, "-", "--format", "glb"])
        .output()
        .unwrap();
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    assert_eq!(bytes, stdout.stdout);
    let obj = workspace
        .workspace_command("sculpt", &["export", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(obj.status.success());
    assert!(String::from_utf8(obj.stdout).unwrap().contains("v 2 "));
    for args in [
        vec!["export", PROJECT, "mesh.GLB"],
        vec!["export", PROJECT, "stale.glb", "--if-revision", "0"],
        vec!["export", PROJECT, "conflict.obj", "--format", "glb"],
        vec!["export", PROJECT, "conflict.glb", "--format", "obj"],
    ] {
        workspace.workspace_fails("sculpt", &args);
    }
    assert_eq!(fs::read(workspace.0.join("mesh.GLB")).unwrap(), bytes);
    for name in ["stale.glb", "conflict.obj", "conflict.glb"] {
        assert!(!workspace.0.join(name).exists());
    }
}

#[test]
fn sculpt_glb_import_reopens_mesh_and_places_stdin_atomically() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("source.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", "source.json", "source.obj"]);
    sculpt(&["set-mesh", "source.json", "--x", "3"]);
    sculpt(&["export", "source.json", "asset.GLB"]);
    let data = fs::read(workspace.0.join("asset.GLB")).unwrap();
    assert_eq!(
        sculpt(&["import", "opened.json", "asset.GLB"])["revision"],
        0
    );
    let mesh = sculpt(&["mesh", "opened.json"]);
    assert_eq!(mesh["materials"], json!(["Stone"]));
    assert_eq!(mesh["triangles"].as_array().unwrap().len(), 1);
    let obj = workspace
        .workspace_command("sculpt", &["export", "opened.json", "-"])
        .output()
        .unwrap();
    assert!(obj.status.success());
    assert!(String::from_utf8(obj.stdout).unwrap().contains("v 3 "));
    workspace.ok(&["new", PROJECT, "--width", "20", "--height", "20"]);
    fs::write(workspace.0.join("invalid.glb"), b"glTFbad").unwrap();
    for args in [
        vec!["place", PROJECT, "asset.GLB", "--if-revision", "1"],
        vec!["place", PROJECT, "invalid.glb"],
        vec!["import", "opened.json", "asset.GLB"],
        vec!["import", "bad.json", "invalid.glb"],
    ] {
        workspace.workspace_fails("sculpt", &args);
    }
    assert!(!workspace.0.join("bad.json").exists());
    assert!(workspace.inspect().get("sculpt").is_none());
    let mut child = workspace
        .workspace_command("sculpt", &["place", PROJECT, "-", "--if-revision", "0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(&data).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(sculpt(&["mesh", PROJECT]), mesh);
    workspace.workspace_fails("sculpt", &["place", PROJECT, "asset.GLB"]);
    sculpt(&["undo", PROJECT]);
    assert!(workspace.inspect().get("sculpt").is_none());
}

#[test]
fn sculpt_texture_layers_support_guarded_compositing_and_flatten_undo() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "mesh.obj"]);
    let command = |verb, flags: &[&str]| {
        let mut args = vec![verb, PROJECT, "--material", "Stone", "--tile", "1001"];
        args.extend_from_slice(flags);
        sculpt(&args)
    };
    command(
        "create-texture",
        &["--width", "8", "--height", "8", "--background", "#0000ff"],
    );
    command(
        "add-texture-layer",
        &[
            "--layer",
            "ink",
            "--background",
            "#ff0000",
            "--if-revision",
            "1",
        ],
    );
    command(
        "set-texture-layer",
        &["--layer", "ink", "--opacity", "0.5", "--blend", "normal"],
    );
    let inspect = || sculpt(&["inspect", PROJECT]);
    let before = inspect();
    assert_eq!(before["sculpt"]["textures"][0]["layers"][0]["id"], "base");
    assert_eq!(before["sculpt"]["textures"][0]["layers"][1]["opacity"], 0.5);
    let png = workspace
        .workspace_command(
            "sculpt",
            &[
                "export-texture",
                PROJECT,
                "-",
                "--material",
                "Stone",
                "--tile",
                "1001",
            ],
        )
        .output()
        .unwrap();
    assert!(png.status.success());
    let (_, _, pixels) = decode_rgba_png(&png.stdout);
    assert_eq!(&pixels[..4], &[188, 0, 188, 255]);
    for args in [
        vec![
            "set-texture-layer",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--layer",
            "ink",
            "--visible",
            "false",
            "--if-revision",
            "2",
        ],
        vec![
            "paint-texture",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--points",
            "[[1,1]]",
        ],
    ] {
        workspace.workspace_fails("sculpt", &args);
    }
    assert_eq!(inspect(), before);
    command(
        "duplicate-texture-layer",
        &[
            "--layer",
            "ink",
            "--new-layer",
            "copy",
            "--name",
            "Ink copy",
        ],
    );
    command(
        "set-texture-layer",
        &["--layer", "copy", "--index", "0", "--visible", "false"],
    );
    command("remove-texture-layer", &["--layer", "copy"]);
    command(
        "paint-texture",
        &[
            "--layer", "ink", "--points", "[[2,2]]", "--color", "#000000",
        ],
    );
    let stack = inspect()["sculpt"]["textures"][0].clone();
    command("flatten-texture", &[]);
    assert!(inspect()["sculpt"]["textures"][0].get("layers").is_none());
    sculpt(&["undo", PROJECT]);
    assert_eq!(inspect()["sculpt"]["textures"][0], stack);
}

#[test]
fn sculpt_texture_mask_cli_exports_linear_sixteen_bit_and_undoes() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "mesh.obj"]);
    sculpt(&[
        "create-texture",
        PROJECT,
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--width",
        "8",
        "--height",
        "8",
    ]);
    let command = |verb, args: &[&str]| {
        let mut flags = vec![
            verb,
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--layer",
            "base",
        ];
        flags.extend_from_slice(args);
        sculpt(&flags)
    };
    command(
        "add-texture-mask",
        &["--background", "black", "--if-revision", "1"],
    );
    command(
        "paint-texture-mask",
        &["--points", "[[4.5,4.5]]", "--size", "3", "--value", "0.5"],
    );
    let render = || {
        workspace
            .workspace_command(
                "sculpt",
                &[
                    "export-texture-mask",
                    PROJECT,
                    "-",
                    "--material",
                    "Stone",
                    "--tile",
                    "1001",
                    "--layer",
                    "base",
                ],
            )
            .output()
            .unwrap()
    };
    let png = render();
    assert!(
        png.status.success(),
        "{}",
        String::from_utf8_lossy(&png.stderr)
    );
    let mut reader = png::Decoder::new(std::io::Cursor::new(&png.stdout))
        .read_info()
        .unwrap();
    let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut bytes).unwrap();
    assert_eq!(frame.color_type, png::ColorType::Grayscale);
    assert_eq!(frame.bit_depth, png::BitDepth::Sixteen);
    let center = (4 * 8 + 4) * 2;
    assert_eq!(
        u16::from_be_bytes(bytes[center..center + 2].try_into().unwrap()),
        32768
    );
    command("invert-texture-mask", &[]);
    assert_ne!(render().stdout, png.stdout);
    sculpt(&["undo", PROJECT]);
    assert_eq!(render().stdout, png.stdout);
    command("set-texture-mask", &["--enabled", "false"]);
    assert!(!render().status.success());
    command("set-texture-mask", &["--enabled", "true"]);
    let args = [
        "export-texture-mask",
        PROJECT,
        "mask.PNG",
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--layer",
        "base",
    ];
    sculpt(&args);
    workspace.workspace_fails("sculpt", &args);
    assert_eq!(fs::read(workspace.0.join("mask.PNG")).unwrap(), png.stdout);
    command("clear-texture-mask", &[]);
    assert_ne!(render().stdout, png.stdout);
    command("remove-texture-mask", &[]);
    assert!(!render().status.success());
}

#[test]
fn sculpt_texture_channel_cli_preserves_scalar_data_through_flatten() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "mesh.obj"]);
    sculpt(&[
        "create-texture",
        PROJECT,
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--width",
        "8",
        "--height",
        "8",
    ]);
    let command = |verb, flags: &[&str]| {
        let mut args = vec![verb, PROJECT, "--material", "Stone", "--tile", "1001"];
        args.extend(flags);
        sculpt(&args)
    };
    for verb in [
        "add-texture-mask",
        "set-texture-mask",
        "paint-texture-mask",
        "invert-texture-mask",
        "clear-texture-mask",
        "remove-texture-mask",
        "fill-texture-channel",
        "paint-texture-channel",
        "remove-texture-channel",
    ] {
        assert_eq!(
            sculpt(&["describe", verb])["batch_example"][0]["op"],
            verb.replace('-', "_")
        );
    }
    command(
        "fill-texture-channel",
        &[
            "--layer",
            "base",
            "--channel",
            "roughness",
            "--value",
            "0.3",
            "--if-revision",
            "1",
        ],
    );
    command(
        "paint-texture-channel",
        &[
            "--layer",
            "base",
            "--channel",
            "metallic",
            "--points",
            "[[4.5,4.5]]",
            "--size",
            "3",
            "--value",
            "0.75",
        ],
    );
    let render = |channel| {
        let output = workspace
            .workspace_command(
                "sculpt",
                &[
                    "export-texture-channel",
                    PROJECT,
                    "-",
                    "--material",
                    "Stone",
                    "--tile",
                    "1001",
                    "--channel",
                    channel,
                ],
            )
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let roughness = render("roughness");
    let metallic = render("metallic");
    assert_ne!(roughness, metallic);
    command("flatten-texture", &[]);
    assert_eq!(render("roughness"), roughness);
    assert_eq!(render("metallic"), metallic);
    workspace.workspace_fails(
        "sculpt",
        &[
            "paint-texture-channel",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--layer",
            "base",
            "--channel",
            "roughness",
            "--points",
            "[[1,1]]",
        ],
    );
    command(
        "remove-texture-channel",
        &["--layer", "base", "--channel", "metallic"],
    );
    assert_eq!(render("roughness"), roughness);
    assert_ne!(render("metallic"), metallic);
    sculpt(&["undo", PROJECT]);
    assert_eq!(render("metallic"), metallic);
}

#[test]
fn sculpt_glb_material_channels_round_trip_as_editable_layers() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "mesh.obj"]);
    sculpt(&[
        "create-texture",
        PROJECT,
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--width",
        "8",
        "--height",
        "8",
        "--background",
        "#123456",
    ]);
    for (channel, value) in [("roughness", "0.3"), ("metallic", "0.75")] {
        sculpt(&[
            "fill-texture-channel",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--layer",
            "base",
            "--channel",
            channel,
            "--value",
            value,
        ]);
    }
    let help = sculpt(&["describe", "import"]);
    assert!(
        help["mesh_import"]["glb_scope"]
            .as_str()
            .unwrap()
            .contains("editable roughness")
    );
    sculpt(&["export", PROJECT, "packed.glb", "--if-revision", "3"]);
    let bytes = fs::read(workspace.0.join("packed.glb")).unwrap();
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let gltf: Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
    let pbr = &gltf["materials"][0]["pbrMetallicRoughness"];
    assert!(pbr["baseColorTexture"]["index"].is_number());
    assert!(pbr["metallicRoughnessTexture"]["index"].is_number());
    assert_eq!(pbr["roughnessFactor"].as_f64(), Some(1.0));
    sculpt(&["import", "packed.json", "packed.glb"]);
    let layer =
        || sculpt(&["inspect", "packed.json"])["sculpt"]["textures"][0]["layers"][0].clone();
    let restored = layer();
    assert!(restored["roughness"]["asset"].is_string());
    assert!(restored["metallic"]["asset"].is_string());
    let output = workspace
        .workspace_command(
            "sculpt",
            &[
                "export-texture-channel",
                "packed.json",
                "-",
                "--material",
                "Stone",
                "--tile",
                "1001",
                "--channel",
                "metallic",
            ],
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut reader = png::Decoder::new(std::io::Cursor::new(output.stdout))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(info.bit_depth, png::BitDepth::Sixteen);
    let offset = (info.width as usize * (info.height as usize / 2) + info.width as usize / 2) * 2;
    let metallic = f64::from(u16::from_be_bytes(
        pixels[offset..offset + 2].try_into().unwrap(),
    )) / 65535.0;
    assert!((metallic - 0.75).abs() <= 1.0 / 255.0);
    sculpt(&[
        "fill-texture-channel",
        "packed.json",
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--layer",
        "base",
        "--channel",
        "metallic",
        "--value",
        "0.2",
        "--if-revision",
        "0",
    ]);
    assert_eq!(layer()["roughness"], restored["roughness"]);
    assert_ne!(layer()["metallic"], restored["metallic"]);
    sculpt(&["undo", "packed.json"]);
    assert_eq!(layer(), restored);
}

#[test]
fn sculpt_material_preview_cli_reads_scalar_maps_without_changing_color() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "mesh.obj"]);
    let help = sculpt(&["describe", "render"]);
    let view = help["options"]
        .as_array()
        .unwrap()
        .iter()
        .find(|option| option["name"] == "--view")
        .unwrap();
    for name in [
        "shaded",
        "color",
        "wire",
        "uv",
        "material",
        "roughness",
        "metallic",
    ] {
        assert!(
            view["values"]
                .as_array()
                .unwrap()
                .iter()
                .any(|value| value == name)
        );
    }
    let render = |view| {
        let result = workspace
            .workspace_command(
                "sculpt",
                &[
                    "render", PROJECT, "-", "--view", view, "--width", "160", "--height", "120",
                ],
            )
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    let original = render("roughness");
    let (_, _, pixels) = decode_rgba_png(&original);
    assert!(
        pixels
            .chunks_exact(4)
            .any(|pixel| pixel == [128, 128, 128, 255])
    );
    sculpt(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create_texture","material":"Stone","tile":1001,"width":8,"height":8,"background":"#123456"}
    ]"##,
    ]);
    let material = render("material");
    let color = render("color");
    sculpt(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"fill_texture_channel","material":"Stone","tile":1001,"layer":"base","channel":"roughness","value":0.2},
        {"op":"fill_texture_channel","material":"Stone","tile":1001,"layer":"base","channel":"metallic","value":0.75}
    ]"#,
    ]);
    assert_ne!(render("material"), material);
    assert_eq!(render("color"), color);
    let (_, _, pixels) = decode_rgba_png(&render("roughness"));
    assert!(
        pixels
            .chunks_exact(4)
            .any(|pixel| pixel == [51, 51, 51, 255])
    );
    let (_, _, pixels) = decode_rgba_png(&render("metallic"));
    assert!(
        pixels
            .chunks_exact(4)
            .any(|pixel| pixel == [191, 191, 191, 255])
    );
    sculpt(&["undo", PROJECT]);
    assert_eq!(render("material"), material);
    workspace.workspace_fails("sculpt", &["render", PROJECT, "-", "--view", "unknown"]);
}

#[test]
fn sculpt_bake_exports_linear_sixteen_bit_maps_without_editing() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "mesh.obj"]);
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    for (map, color) in [
        ("normal", png::ColorType::Rgb),
        ("world-normal", png::ColorType::Rgb),
        ("ambient-occlusion", png::ColorType::Grayscale),
    ] {
        let receipt = sculpt(&[
            "bake",
            PROJECT,
            &format!("{map}.png"),
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--map",
            map,
            "--size",
            "16",
            "--if-revision",
            "0",
        ]);
        assert_eq!(receipt["width"], 16);
        assert_eq!(receipt["map"], map);
        let data = fs::read(workspace.0.join(format!("{map}.png"))).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(data))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(info.bit_depth, png::BitDepth::Sixteen);
        assert_eq!(info.color_type, color);
        if map == "ambient-occlusion" {
            assert!(pixels.iter().all(|byte| *byte == 255));
            assert_eq!(receipt["rays"], 64);
        } else {
            assert!(receipt.get("rays").is_none());
        }
    }
    for args in [
        vec![
            "bake",
            PROJECT,
            "normal.png",
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--map",
            "normal",
        ],
        vec![
            "bake",
            PROJECT,
            "bad.png",
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--map",
            "normal",
            "--rays",
            "64",
        ],
        vec![
            "bake",
            PROJECT,
            "bad.png",
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--map",
            "ambient-occlusion",
            "--distance",
            "0",
        ],
        vec![
            "bake",
            PROJECT,
            "bad.png",
            "--material",
            "Stone",
            "--tile",
            "1002",
            "--map",
            "normal",
        ],
        vec![
            "bake",
            PROJECT,
            "bad.png",
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--map",
            "normal",
            "--if-revision",
            "1",
        ],
    ] {
        workspace.workspace_fails("sculpt", &args);
    }
    assert!(!workspace.0.join("bad.png").exists());
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
}

#[test]
fn sculpt_mesh_maps_assign_baked_data_with_revisioned_undo() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "mesh.obj"]);
    let flags = [
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--map",
        "ambient-occlusion",
    ];
    let command = |verb, head: &[&str], tail: &[&str]| {
        let mut args = vec![verb, PROJECT];
        args.extend_from_slice(head);
        args.extend(flags);
        args.extend_from_slice(tail);
        sculpt(&args)
    };
    command("bake", &["baked.png"], &["--size", "16"]);
    workspace.workspace_fails(
        "sculpt",
        &[
            "set-mesh-map",
            PROJECT,
            "baked.png",
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--map",
            "world-normal",
        ],
    );
    command("set-mesh-map", &["baked.png"], &["--if-revision", "0"]);
    let assigned = sculpt(&["inspect", PROJECT]);
    assert_eq!(
        assigned["sculpt"]["mesh_maps"][0]["map"],
        "ambient-occlusion"
    );
    assert_eq!(assigned["sculpt"]["mesh_maps"][0]["width"], 16);
    command("export-mesh-map", &["saved.PNG"], &["--if-revision", "1"]);
    let png = fs::read(workspace.0.join("saved.PNG")).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(&png))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(frame.color_type, png::ColorType::Grayscale);
    assert_eq!(frame.bit_depth, png::BitDepth::Sixteen);
    assert!(pixels.iter().all(|byte| *byte == 255));
    for args in [
        vec![
            "export-mesh-map",
            PROJECT,
            "saved.PNG",
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--map",
            "ambient-occlusion",
        ],
        vec![
            "remove-mesh-map",
            PROJECT,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--map",
            "ambient-occlusion",
            "--if-revision",
            "0",
        ],
    ] {
        workspace.workspace_fails("sculpt", &args);
    }
    command("remove-mesh-map", &[], &["--if-revision", "1"]);
    assert!(
        sculpt(&["inspect", PROJECT])["sculpt"]
            .get("mesh_maps")
            .is_none()
    );
    sculpt(&["undo", PROJECT]);
    assert_eq!(
        sculpt(&["inspect", PROJECT])["sculpt"]["mesh_maps"],
        assigned["sculpt"]["mesh_maps"]
    );
    assert_eq!(fs::read(workspace.0.join("saved.PNG")).unwrap(), png);
}

#[test]
fn onion_fixed_ranges_match_relative_and_all_without_editing() {
    let workspace = Workspace::new();
    workspace.ok(&["new", PROJECT, "--width", "20", "--height", "8"]);
    workspace.ok(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"create","id":"mark","kind":"rectangle","x":0,"y":1,"width":2,"height":2},
        {"op":"set_timeline","fps":12,"frames":3},
        {"op":"set_key","id":"mark","frame":0,"x":0},
        {"op":"set_key","id":"mark","frame":2,"x":12}
    ]"#,
    ]);
    let render = |workspace_name: &str, flags: &[&str]| {
        let output = workspace
            .workspace_command(
                workspace_name,
                &["onion", PROJECT, "-", "--frame", "1", "--if-revision", "1"],
            )
            .args(flags)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let relative = render("draw", &["--before", "1", "--after", "1"]);
    assert_eq!(relative, render("video", &["--from", "0", "--to", "2"]));
    assert_eq!(relative, render("draw", &["--all", "true"]));
    let transparent = render(
        "draw",
        &["--from", "1", "--to", "1", "--overlay-only", "true"],
    );
    let (_, _, pixels) = decode_rgba_png(&transparent);
    assert!(pixels.chunks_exact(4).all(|pixel| pixel[3] == 0));
    let outside = render(
        "draw",
        &["--from", "2", "--to", "2", "--overlay-only", "true"],
    );
    let (_, _, pixels) = decode_rgba_png(&outside);
    assert!(pixels.chunks_exact(4).any(|pixel| pixel[3] != 0));
    for flags in [
        vec!["--from", "0"],
        vec!["--from", "0", "--to", "2", "--before", "1"],
        vec!["--all", "true", "--to", "2"],
        vec!["--all", "false"],
        vec!["--from", "2", "--to", "0"],
        vec!["--from", "0", "--to", "4294967296"],
        vec!["--from", "0", "--to", "600"],
        vec!["--from", "0", "--to", "2", "--if-revision", "0"],
    ] {
        let mut args = vec!["onion", PROJECT, "bad.png", "--frame", "1"];
        args.extend(flags);
        workspace.workspace_fails("draw", &args);
    }
    assert!(!workspace.0.join("bad.png").exists());
    assert_eq!(workspace.inspect()["revision"], 1);
}

#[test]
fn fixed_strokes_import_roundtrip_and_use_lottie_frames() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    fs::write(workspace.0.join("fixed.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24">
      <rect id="fixed" x="4" y="6" width="6" height="10" fill="none" stroke="#112233"
        stroke-width="2" stroke-dasharray="4 2" transform="scale(2 .5)" style="vector-effect:non-scaling-stroke"/>
      <g id="parent" vector-effect="non-scaling-stroke">
        <rect id="ordinary" x="20" y="4" width="5" height="6" stroke="#112233"/>
        <rect id="inherited" x="20" y="12" width="5" height="6" stroke="#112233" vector-effect="inherit"/>
      </g>
    </svg>"##).unwrap();
    fs::write(
        workspace.0.join("bad.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="24">
          <rect width="8" height="6" vector-effect="non-scaling-size"/>
        </svg>"#,
    )
    .unwrap();
    workspace.fails(&["import", "bad.json", "bad.svg"]);
    assert!(!workspace.0.join("bad.json").exists());

    draw(&["import", PROJECT, "fixed.svg"]);
    let fixed = draw(&["inspect", PROJECT, "fixed"]);
    assert_eq!(fixed["width"].as_f64(), Some(12.0));
    assert_eq!(fixed["height"].as_f64(), Some(5.0));
    assert_eq!(fixed["stroke_width"].as_f64(), Some(2.0));
    assert_eq!(fixed["stroke_style"]["dashes"][0].as_f64(), Some(4.0));
    assert_eq!(fixed["stroke_style"]["scaling"], "fixed");
    assert!(
        draw(&["inspect", PROJECT, "ordinary"])
            .get("stroke_style")
            .is_none()
    );
    assert_eq!(
        draw(&["inspect", PROJECT, "inherited"])["stroke_style"]["scaling"],
        "fixed"
    );
    draw(&["export", PROJECT, "roundtrip.svg"]);
    draw(&["import", "roundtrip.json", "roundtrip.svg"]);
    assert_eq!(
        draw(&["inspect", "roundtrip.json", "fixed"])["stroke_style"],
        fixed["stroke_style"]
    );

    draw(&["set-timeline", PROJECT, "--fps", "12", "--frames", "2"]);
    draw(&[
        "set-key",
        PROJECT,
        "fixed",
        "--frame",
        "1",
        "--scale-x",
        "2",
    ]);
    let path = workspace.0.join(PROJECT);
    let original = fs::read(&path).unwrap();
    let failed = workspace.run(&["render", PROJECT, "editable.json", "--format", "lottie"]);
    assert!(!failed.status.success());
    let error = String::from_utf8_lossy(&failed.stderr);
    assert!(
        error.contains("fixed-width or uniform strokes") && error.contains("frames"),
        "{error}"
    );
    assert!(!workspace.0.join("editable.json").exists());

    draw(&[
        "render",
        PROJECT,
        "frames.json",
        "--format",
        "lottie",
        "--lottie-mode",
        "frames",
    ]);
    let lottie: Value =
        serde_json::from_slice(&fs::read(workspace.0.join("frames.json")).unwrap()).unwrap();
    assert!(lottie["assets"].as_array().unwrap().iter().any(|asset| {
        asset["p"]
            .as_str()
            .is_some_and(|p| p.starts_with("data:image/png;base64,"))
    }));
    let invalid = workspace.run(&[
        "set",
        PROJECT,
        "fixed",
        "--stroke-style",
        r#"{"scaling":true}"#,
    ]);
    assert!(!invalid.status.success());
    assert_eq!(fs::read(&path).unwrap(), original);
    draw(&["set", PROJECT, "fixed", "--stroke-style", "{}"]);
    assert!(
        draw(&["inspect", PROJECT, "fixed"])
            .get("stroke_style")
            .is_none()
    );
    draw(&["undo", PROJECT]);
    assert_eq!(
        draw(&["inspect", PROJECT, "fixed"])["stroke_style"],
        fixed["stroke_style"]
    );
}

#[test]
fn fixed_stroke_painted_clip_survives_svg_reimport() {
    for scaling in ["fixed", "uniform"] {
        check_painted_clip_stroke(scaling);
    }
}

fn check_painted_clip_stroke(scaling: &str) {
    let workspace = Workspace::new();
    workspace.ok(&["new", PROJECT, "--width", "32", "--height", "24"]);
    workspace.ok(&[
        "apply",
        PROJECT,
        &r##"[
            {"op":"create","id":"mask","kind":"rectangle","x":2,"y":2,"width":8,"height":8},
            {"op":"create","id":"art","kind":"rectangle","x":3,"y":3,"width":8,"height":8},
            {"op":"group","id":"bundle","members":["mask","art"]},
            {"op":"clip","id":"bundle","mask":"mask"},
            {"op":"set","id":"mask","stroke":"#112233","stroke_width":2,
             "stroke_style":{"scaling":"SCALING","dashes":[2,1]}},
            {"op":"transform","id":"bundle","matrix":[4,0,0,1,0,0]}
        ]"##
        .replace("SCALING", scaling),
    ]);
    workspace.ok(&["export", PROJECT, "mask.svg"]);
    let svg = fs::read_to_string(workspace.0.join("mask.svg")).unwrap();
    let xml = roxmltree::Document::parse(&svg).unwrap();
    for name in ["rect", "use"] {
        assert!(
            xml.descendants().any(|node| {
                node.has_tag_name(name)
                    && node.attribute("vector-effect") == Some("non-scaling-stroke")
            }),
            "{svg}"
        );
    }
    let use_node = xml
        .descendants()
        .find(|node| node.has_tag_name("use"))
        .unwrap();
    if scaling == "uniform" {
        assert_eq!(use_node.attribute("data-liris-stroke-scale"), Some("2"));
        assert_eq!(use_node.attribute("stroke-width"), Some("4"));
        fs::write(
            workspace.0.join("invalid.svg"),
            svg.replace(
                "data-liris-stroke-scale=\"2\"",
                "data-liris-stroke-scale=\"0\"",
            ),
        )
        .unwrap();
        workspace.fails(&["import", "invalid.json", "invalid.svg"]);
        assert!(!workspace.0.join("invalid.json").exists());
    } else {
        assert_eq!(use_node.attribute("stroke-width"), Some("2"));
    }
    workspace.ok(&["import", "mask.json", "mask.svg"]);
    let mask = workspace.ok(&["inspect", "mask.json", "mask"]);
    assert_eq!(mask["stroke_width"].as_f64(), Some(2.0));
    assert_eq!(mask["stroke_style"]["scaling"], scaling);
    assert_eq!(mask["stroke_style"]["dashes"][1].as_f64(), Some(1.0));
}

#[test]
fn uniform_stroke_restores_base_width_and_transform_from_svg() {
    let workspace = Workspace::new();
    workspace.ok(&["new", PROJECT, "--width", "32", "--height", "24"]);
    workspace.ok(&[
        "apply",
        PROJECT,
        r##"[
            {"op":"create","id":"mark","kind":"rectangle","x":2,"y":2,"width":4,"height":8,
             "stroke":"#123456","stroke_width":2,
             "stroke_style":{"scaling":"uniform","dashes":[3,1],"dash_offset":-2}},
            {"op":"transform","id":"mark","matrix":[-4,0,0,1,30,0]}
        ]"##,
    ]);
    workspace.ok(&["export", PROJECT, "uniform.svg"]);
    let svg = fs::read_to_string(workspace.0.join("uniform.svg")).unwrap();
    let xml = roxmltree::Document::parse(&svg).unwrap();
    let mark = xml
        .descendants()
        .find(|node| node.attribute("id") == Some("mark"))
        .unwrap();
    assert_eq!(mark.attribute("data-liris-stroke-scale"), Some("2"));
    assert_eq!(mark.attribute("stroke-width"), Some("4"));
    assert_eq!(mark.attribute("stroke-dashoffset"), Some("-4"));
    workspace.ok(&["import", "roundtrip.json", "uniform.svg"]);
    let source = workspace.ok(&["inspect", PROJECT, "mark"]);
    let reopened = workspace.ok(&["inspect", "roundtrip.json", "mark"]);
    for field in [
        "stroke_width",
        "stroke_style",
        "transform",
        "width",
        "height",
    ] {
        assert_eq!(source[field], reopened[field], "{field}");
    }
    workspace.ok(&["set-timeline", PROJECT, "--fps", "12", "--frames", "2"]);
    workspace.fails(&["render", PROJECT, "uniform.json", "--format", "lottie"]);
    assert!(!workspace.0.join("uniform.json").exists());
}

#[test]
fn uniform_stroke_svg_roundtrip_preserves_transformed_path_pixels() {
    for clipped in [false, true] {
        let workspace = Workspace::new();
        workspace.ok(&["new", PROJECT, "--width", "160", "--height", "112"]);
        let mut changes = serde_json::json!([
            {"op":"create","id":"badge","kind":"path","x":56,"y":36,"width":48,"height":40,
             "d":"M0 20 Q24 -20 48 20 Q24 60 0 20 Z","fill":"#f98528","opacity":0.63},
            {"op":"set","id":"badge","width":60,"height":32},
            {"op":"transform","id":"badge","matrix":[2,0,0,0.5,-80,28]}
        ]);
        if clipped {
            changes.as_array_mut().unwrap().extend([
                serde_json::json!({"op":"create","id":"art","kind":"rectangle","x":10,"y":40,"width":100,"height":40,"fill":"#445566"}),
                serde_json::json!({"op":"group","id":"frame","members":["badge","art"]}),
                serde_json::json!({"op":"clip","id":"frame","mask":"badge"}),
            ]);
        }
        changes.as_array_mut().unwrap().push(serde_json::json!({
            "op":"set","id":"badge","stroke":"#1b2a4a","stroke_width":4,
            "stroke_style":{"scaling":"uniform","cap":"square","join":"bevel",
                "dashes":[4,6],"dash_offset":-1.25}
        }));
        workspace.ok(&["apply", PROJECT, &changes.to_string()]);
        workspace.ok(&["export", PROJECT, "uniform-path.svg"]);
        workspace.ok(&["import", "reopened.json", "uniform-path.svg"]);

        let source = workspace.ok(&["inspect", PROJECT, "badge"]);
        let reopened = workspace.ok(&["inspect", "reopened.json", "badge"]);
        for field in ["x", "y", "transform", "stroke_style"] {
            assert_eq!(source[field], reopened[field], "{field}, clipped={clipped}");
        }
        let render = |project| {
            let output = workspace.run(&["render", project, "-"]);
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            let mut reader = png::Decoder::new(std::io::Cursor::new(output.stdout))
                .read_info()
                .unwrap();
            let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
            reader.next_frame(&mut pixels).unwrap();
            pixels
        };
        let pixels = render(PROJECT);
        assert!(pixels.chunks_exact(4).any(|rgba| rgba[3] > 0));
        assert!(
            pixels == render("reopened.json"),
            "pixel mismatch, clipped={clipped}"
        );
    }
}

#[test]
fn audio_flac_cli_roundtrips_samples_and_guards_placement() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    fs::write(
        workspace.0.join("source.wav"),
        support::pulse_wav(2, 48_000),
    )
    .unwrap();
    audio(&["import", PROJECT, "source.wav"]);
    let metadata = audio(&[
        "bounce",
        PROJECT,
        "mix.FLAC",
        "--bit-depth",
        "24",
        "--end",
        "3",
    ]);
    assert_eq!(metadata["format"], "flac");
    let mixed = fs::read(workspace.0.join("mix.FLAC")).unwrap();
    assert!(mixed.starts_with(b"fLaC"));
    let output = workspace
        .workspace_command(
            "audio",
            &[
                "bounce",
                PROJECT,
                "-",
                "--format",
                "flac",
                "--bit-depth",
                "24",
                "--end",
                "3",
            ],
        )
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, mixed);
    workspace.workspace_fails("audio", &["bounce", PROJECT, "mix.FLAC"]);
    workspace.workspace_fails(
        "audio",
        &["bounce", PROJECT, "float.flac", "--bit-depth", "32f"],
    );
    assert_eq!(fs::read(workspace.0.join("mix.FLAC")).unwrap(), mixed);
    assert!(!workspace.0.join("float.flac").exists());
    workspace.workspace_fails(
        "audio",
        &[
            "bounce",
            PROJECT,
            "too-long.flac",
            "--bit-depth",
            "24",
            "--end",
            "8388597",
        ],
    );
    assert!(!workspace.0.join("too-long.flac").exists());

    fs::write(workspace.0.join("misnamed.wav"), &mixed).unwrap();
    audio(&["import", "reopened.json", "misnamed.wav", "--id", "mix"]);
    assert_eq!(
        audio(&["inspect", "reopened.json", "mix"])["bit_depth"],
        "24"
    );
    let wav = |project| {
        let output = workspace
            .workspace_command(
                "audio",
                &["bounce", project, "-", "--bit-depth", "24", "--end", "3"],
            )
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    assert_eq!(wav(PROJECT), wav("reopened.json"));

    let path = workspace.0.join("reopened.json");
    let before = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "audio",
        &[
            "place",
            "reopened.json",
            "tail",
            "mix.FLAC",
            "--start",
            "3",
            "--if-revision",
            "1",
        ],
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    let mut input = workspace
        .workspace_command(
            "audio",
            &[
                "place",
                "reopened.json",
                "tail",
                "-",
                "--start",
                "3",
                "--if-revision",
                "0",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    input.stdin.take().unwrap().write_all(&mixed).unwrap();
    let placed = input.wait_with_output().unwrap();
    assert!(
        placed.status.success(),
        "{}",
        String::from_utf8_lossy(&placed.stderr)
    );
    assert_eq!(audio(&["inspect", "reopened.json", "tail"])["start"], 3);
    audio(&["undo", "reopened.json"]);
    workspace.workspace_fails("audio", &["inspect", "reopened.json", "tail"]);

    fs::write(workspace.0.join("bad.flac"), &mixed[..10]).unwrap();
    workspace.workspace_fails("audio", &["import", "bad.json", "bad.flac"]);
    assert!(!workspace.0.join("bad.json").exists());
}

#[test]
fn audio_bwf_cli_preserves_exact_source_clock_and_opts_in_to_export() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let reference = 9_007_199_254_740_995_u64;
    let mut wave = support::pulse_wav(2, 48_000);
    let mut bext = [0_u8; 602];
    bext[..9].copy_from_slice(b"  Take 1 ");
    bext[256..262].copy_from_slice(b"Unit A");
    bext[338..346].copy_from_slice(&reference.to_le_bytes());
    bext[346] = 2;
    wave.extend_from_slice(b"bext");
    wave.extend_from_slice(&602u32.to_le_bytes());
    wave.extend_from_slice(&bext);
    let riff_size = wave.len() as u32 - 8;
    wave[4..8].copy_from_slice(&riff_size.to_le_bytes());
    fs::write(workspace.0.join("take.BWF"), &wave).unwrap();
    audio(&["import", PROJECT, "take.BWF", "--id", "take"]);
    let original = audio(&["inspect", PROJECT, "take"]);
    assert_eq!(original["start"], 0);
    assert_eq!(original["bwf"]["time_reference"], reference.to_string());
    assert_eq!(original["bwf"]["description"], "  Take 1");
    audio(&["move-clip", PROJECT, "take", "--start", "4"]);
    audio(&["trim-clip", PROJECT, "take", "--start", "6", "--end", "10"]);
    let trimmed = audio(&["inspect", PROJECT, "take"]);
    assert_eq!(trimmed["bwf"], original["bwf"]);
    let rebased =
        reference + trimmed["offset"].as_u64().unwrap() + 7 - trimmed["start"].as_u64().unwrap();
    let emit = |format, metadata_source| {
        let mut args = vec![
            "bounce", PROJECT, "-", "--format", format, "--start", "7", "--end", "10",
        ];
        if let Some(id) = metadata_source {
            args.extend(["--bwf-from", id]);
        }
        let output = workspace
            .workspace_command("audio", &args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let chunk = |bytes: &[u8], id: &[u8; 4]| {
        let mut i = 12;
        while i + 8 <= bytes.len() {
            let count = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().unwrap()) as usize;
            if &bytes[i..i + 4] == id {
                return Some(bytes[i + 8..i + 8 + count].to_vec());
            }
            i += 8 + count + (count & 1);
        }
        None
    };
    let ordinary = emit("wav", None);
    let blank = chunk(&emit("bwf", None), b"bext").unwrap();
    let copied = emit("bwf", Some("take"));
    let copied_metadata = chunk(&copied, b"bext").unwrap();
    assert!(blank[..338].iter().all(|&byte| byte == 0));
    assert_eq!(&blank[338..346], &7u64.to_le_bytes());
    assert_eq!(&copied_metadata[..8], b"  Take 1");
    assert_eq!(&copied_metadata[338..346], &rebased.to_le_bytes());
    assert!(chunk(&ordinary, b"bext").is_none());
    assert_eq!(chunk(&ordinary, b"data"), chunk(&copied, b"data"));

    let options = ["--start", "7", "--end", "10", "--bwf-from", "take"];
    let mut args = vec!["bounce", PROJECT, "output.BWF"];
    args.extend(options);
    let report = audio(&args);
    assert_eq!(report["format"], "bwf");
    assert_eq!(report["bwf_from"], "take");
    assert_eq!(fs::read(workspace.0.join("output.BWF")).unwrap(), copied);
    workspace.workspace_fails("audio", &args);
    for invalid in [
        ["output.wav", "take"],
        ["missing.bwf", "no-such-clip"],
        ["empty.bwf", ""],
    ] {
        workspace.workspace_fails(
            "audio",
            &["bounce", PROJECT, invalid[0], "--bwf-from", invalid[1]],
        );
        assert!(!workspace.0.join(invalid[0]).exists());
    }
}

#[test]
fn docs_live_chart_queries_and_exports_follow_sheet_values() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&["add-sheet", PROJECT, "sales"]);
    docs(&[
        "set-range",
        PROJECT,
        "sales",
        "A1",
        "--values",
        r#"[["Month","Projection","Actual"],["Jan","=C2*2",3],["Feb","=C3*2",4]]"#,
    ]);
    let help = docs(&["describe", "add-chart"]);
    assert_eq!(help["chart"]["limits"]["maximum_charts"], 16);
    assert_eq!(help["batch_example"][0]["op"], "add_chart");
    docs(&[
        "add-chart",
        PROJECT,
        "sales",
        "trend",
        "--range",
        "A1:C3",
        "--kind",
        "line",
        "--title",
        "--if-revision",
        "--if-revision",
        "2",
    ]);
    let read = || docs(&["read-chart", PROJECT, "sales", "trend"]);
    let first = read();
    assert_eq!(first["chart"]["title"], "--if-revision");
    assert_eq!(first["categories"], serde_json::json!(["Jan", "Feb"]));
    assert_eq!(first["series"][0]["name"], "Projection");
    assert_eq!(first["series"][0]["values"][0].as_f64(), Some(6.0));
    assert_eq!(first["series"][0]["values"][1].as_f64(), Some(8.0));
    docs(&["set-cell", PROJECT, "sales", "C3", "--input", "7"]);
    let edited = read();
    assert_eq!(edited["series"][0]["values"][0].as_f64(), Some(6.0));
    assert_eq!(edited["series"][0]["values"][1].as_f64(), Some(14.0));
    let pinned = edited["revision"].as_u64().unwrap().to_string();
    let svg = workspace
        .workspace_command(
            "docs",
            &[
                "export-chart",
                PROJECT,
                "sales",
                "trend",
                "-",
                "--if-revision",
                &pinned,
            ],
        )
        .output()
        .unwrap();
    assert!(
        svg.status.success(),
        "{}",
        String::from_utf8_lossy(&svg.stderr)
    );
    let xml = roxmltree::Document::parse(std::str::from_utf8(&svg.stdout).unwrap()).unwrap();
    assert_eq!(xml.root_element().tag_name().name(), "svg");
    let target = ["export-chart", PROJECT, "sales", "trend", "trend.SVG"];
    docs(&target);
    assert_eq!(fs::read(workspace.0.join("trend.SVG")).unwrap(), svg.stdout);
    workspace.workspace_fails("docs", &target);
    workspace.workspace_fails(
        "docs",
        &[
            "export-chart",
            PROJECT,
            "sales",
            "trend",
            "stale.svg",
            "--if-revision",
            "0",
        ],
    );
    workspace.workspace_fails(
        "docs",
        &[
            "set-chart",
            PROJECT,
            "sales",
            "trend",
            "--header-row",
            "maybe",
        ],
    );
    assert!(!workspace.0.join("stale.svg").exists());
    assert_eq!(read(), edited);
    docs(&[
        "set-chart",
        PROJECT,
        "sales",
        "trend",
        "--by",
        "rows",
        "--legend",
        "none",
    ]);
    let modified = read();
    assert_eq!(modified["chart"]["header_row"], true);
    assert_eq!(modified["chart"]["header_column"], true);
    assert_eq!(
        modified["categories"],
        serde_json::json!(["Projection", "Actual"])
    );
    docs(&["remove-chart", PROJECT, "sales", "trend"]);
    workspace.workspace_fails("docs", &["read-chart", PROJECT, "sales", "trend"]);
    docs(&["undo", PROJECT]);
    assert_eq!(read()["chart"], modified["chart"]);
}

#[test]
fn docs_named_tables_discover_settings_and_keep_their_live_cells() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&["add-sheet", PROJECT, "sales"]);
    docs(&[
        "set-range",
        PROJECT,
        "sales",
        "A1",
        "--values",
        r#"[["Item","Item","","item"],["Hat",3,"=B2*2",true],["Scarf",4,"=B3*2",false]]"#,
    ]);
    let help = docs(&["describe", "add-table"]);
    assert_eq!(help["table"]["limits"]["maximum_tables_per_workbook"], 32);
    assert_eq!(help["table"]["defaults"]["style"], "TableStyleMedium2");
    assert_eq!(help["batch_example"][0]["op"], "add_table");
    let created = docs(&[
        "add-table",
        PROJECT,
        "sales",
        "stock",
        "--range",
        "A1:D3",
        "--if-revision",
        "2",
    ]);
    let revision = created["revision"].as_u64().unwrap().to_string();
    let read = || docs(&["read-table", PROJECT, "sales", "stock"]);
    let first = docs(&[
        "read-table",
        PROJECT,
        "sales",
        "stock",
        "--if-revision",
        &revision,
    ]);
    assert_eq!(first["table"]["name"], "Table1");
    assert_eq!(first["table"]["banded_rows"], true);
    assert_eq!(
        first["table"]["columns"],
        serde_json::json!(["Item", "Item2", "Column3", "item3"])
    );
    assert_eq!(first["rows"][0][2]["value"].as_f64(), Some(6.0));
    assert_eq!(
        first["rows"],
        docs(&["read-range", PROJECT, "sales", "A2:D3"])["rows"]
    );
    workspace.workspace_fails(
        "docs",
        &[
            "read-table",
            PROJECT,
            "sales",
            "stock",
            "--if-revision",
            "0",
        ],
    );

    docs(&[
        "set-table",
        PROJECT,
        "sales",
        "stock",
        "--name",
        "Orders",
        "--style",
        "TableStyleMedium4",
        "--banded-rows",
        "false",
        "--banded-columns",
        "true",
        "--first-column",
        "true",
        "--last-column",
        "true",
    ]);
    docs(&["set-cell", PROJECT, "sales", "B2", "--input", "7"]);
    let edited = read();
    assert_eq!(edited["table"]["id"], "stock");
    assert_eq!(edited["table"]["name"], "Orders");
    assert_eq!(edited["table"]["style"], "TableStyleMedium4");
    assert_eq!(edited["table"]["banded_rows"], false);
    for setting in ["banded_columns", "first_column", "last_column"] {
        assert_eq!(edited["table"][setting], true);
    }
    assert_eq!(edited["rows"][0][2]["value"].as_f64(), Some(14.0));
    docs(&["format-range", PROJECT, "sales", "C2", "--bold", "true"]);
    docs(&[
        "add-chart",
        PROJECT,
        "sales",
        "overview",
        "--range",
        "A1:D3",
        "--header-row",
        "true",
        "--header-column",
        "true",
    ]);
    let chart = docs(&["read-chart", PROJECT, "sales", "overview"])["chart"].clone();
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for invalid in [
        &["add-table", PROJECT, "sales", "overlap", "--range", "C1:E3"][..],
        &[
            "set-table",
            PROJECT,
            "sales",
            "stock",
            "--last-column",
            "yes",
        ],
        &[
            "set-table",
            PROJECT,
            "sales",
            "stock",
            "--first-column",
            "false",
            "--first-column",
            "true",
        ],
        &["set-table", PROJECT, "sales", "stock", "--range", "A2:D4"],
        &[
            "remove-table",
            PROJECT,
            "sales",
            "stock",
            "--if-revision",
            "0",
        ],
    ] {
        workspace.workspace_fails("docs", invalid);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    docs(&["remove-table", PROJECT, "sales", "stock"]);
    workspace.workspace_fails("docs", &["read-table", PROJECT, "sales", "stock"]);
    assert_eq!(
        docs(&["read-range", PROJECT, "sales", "A2:D3"])["rows"],
        edited["rows"]
    );
    assert_eq!(
        docs(&["read-range", PROJECT, "sales", "C2"])["styles"]["C2"]["bold"],
        true
    );
    assert_eq!(
        docs(&["read-chart", PROJECT, "sales", "overview"])["chart"],
        chart
    );
    docs(&["undo", PROJECT]);
    assert_eq!(read()["table"], edited["table"]);
}

#[test]
fn docs_pivot_reports_refresh_explicitly_and_keep_source_cells() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&["add-sheet", PROJECT, "sales"]);
    docs(&[
        "set-range",
        PROJECT,
        "sales",
        "A1",
        "--values",
        r#"[["Region","Product","Sales"],["East","Fig",10],["east","Rose","=C2+1"],["South","Rose",7],["West","Fig",24]]"#,
    ]);
    docs(&["add-table", PROJECT, "sales", "orders", "--range", "A1:C5"]);
    let described = docs(&["describe", "add-pivot"]);
    assert_eq!(
        described["pivot"]["limits"]["maximum_pivots_per_workbook"],
        16
    );
    assert_eq!(described["batch_example"][0]["op"], "add_pivot");
    docs(&[
        "add-pivot",
        PROJECT,
        "sales",
        "summary",
        "--table",
        "orders",
        "--at",
        "F2",
        "--rows",
        "region",
        "--columns",
        "Product",
        "--values",
        "Sales",
        "--if-revision",
        "3",
    ]);
    let read = || docs(&["read-pivot", PROJECT, "sales", "summary"]);
    let first = docs(&[
        "read-pivot",
        PROJECT,
        "sales",
        "summary",
        "--if-revision",
        "4",
    ]);
    assert_eq!(first["pivot"]["range"], "A1:C5");
    assert_eq!(first["pivot"]["function"], "sum");
    let data = |result: &Value| {
        result["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row.as_array()
                    .unwrap()
                    .iter()
                    .map(|cell| cell["value"].clone())
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    let first_data = data(&first);
    assert_eq!(first_data[2][0], "East");
    assert_eq!(first_data[2][3].as_f64(), Some(21.0));
    assert!(first_data[3][1].is_null());
    assert_eq!(first_data.last().unwrap()[3].as_f64(), Some(52.0));

    docs(&["set-cell", PROJECT, "sales", "C2", "--input", "13"]);
    assert_eq!(data(&read()), first_data);
    let path = workspace.0.join(PROJECT);
    let state = fs::read(&path).unwrap();
    for invalid in [
        &[
            "refresh-pivot",
            PROJECT,
            "sales",
            "summary",
            "--if-revision",
            "4",
        ][..],
        &["set-cell", PROJECT, "sales", "G5", "--input", "overlap"],
        &[
            "set-pivot",
            PROJECT,
            "sales",
            "summary",
            "--table",
            "orders",
            "--range",
            "A1:C3",
        ],
        &["set-pivot", PROJECT, "sales", "summary", "--at", "A1"],
    ] {
        workspace.workspace_fails("docs", invalid);
        assert_eq!(fs::read(&path).unwrap(), state);
    }
    docs(&[
        "refresh-pivot",
        PROJECT,
        "sales",
        "summary",
        "--if-revision",
        "5",
    ]);
    assert_eq!(data(&read()).last().unwrap()[3].as_f64(), Some(58.0));

    docs(&[
        "set-pivot",
        PROJECT,
        "sales",
        "summary",
        "--at",
        "J2",
        "--columns",
        "",
    ]);
    let moved = read();
    assert_eq!(moved["pivot"]["at"], "J2");
    assert!(moved["pivot"].get("columns").is_none());
    assert_eq!(data(&moved).last().unwrap()[1].as_f64(), Some(58.0));
    assert!(docs(&["read-range", PROJECT, "sales", "F2"])["rows"][0][0].is_null());
    docs(&["remove-pivot", PROJECT, "sales", "summary"]);
    workspace.workspace_fails("docs", &["read-pivot", PROJECT, "sales", "summary"]);
    assert_eq!(
        docs(&["read-range", PROJECT, "sales", "C2"])["rows"][0][0]["value"].as_f64(),
        Some(13.0)
    );
    docs(&["undo", PROJECT]);
    assert_eq!(read()["pivot"], moved["pivot"]);
    docs(&["redo", PROJECT]);
    workspace.workspace_fails("docs", &["read-pivot", PROJECT, "sales", "summary"]);
}

#[test]
fn canvas_font_tools_scan_inspect_and_preview_without_a_project() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let catalog = workspace.0.join("fonts");
    fs::create_dir_all(catalog.join("nested")).unwrap();
    fs::create_dir_all(catalog.join(".hidden")).unwrap();
    let font = support::synthetic_ttf();
    fs::write(catalog.join("fixture.TTF"), &font).unwrap();
    fs::write(catalog.join("nested/Faces.OTF"), &font).unwrap();
    fs::write(catalog.join("nested/bad.ttf"), b"bad").unwrap();
    fs::write(catalog.join(".hidden/ignored.ttf"), b"not scanned").unwrap();
    fs::write(catalog.join("other.txt"), b"not scanned").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(catalog.join("fixture.TTF"), catalog.join("linked.ttf"))
            .unwrap();
        std::os::unix::fs::symlink(&catalog, workspace.0.join("linked")).unwrap();
        workspace.workspace_fails("canvas", &["scan-fonts", "linked"]);
        workspace.workspace_fails("canvas", &["scan-fonts", "linked/"]);
    }

    let help = canvas(&["describe", "inspect-font"]);
    assert_eq!(help["arguments"].as_array().unwrap().len(), 1);
    assert_eq!(help["arguments"][0]["name"], "font");
    assert!(
        !help["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "--if-revision")
    );
    let info = canvas(&["inspect-font", "fonts/fixture.TTF", "--sample", "AØA"]);
    assert_eq!(info["usable"], true);
    assert_eq!(info["coverage"].as_array().unwrap().len(), 2);
    assert_eq!(info["coverage"][0]["character"], "A");
    assert!(info["coverage"][0]["glyph_id"].is_u64());
    assert_eq!(info["coverage"][1]["codepoint"], 216);
    assert!(info["coverage"][1]["glyph_id"].is_null());

    let scanned = canvas(&["scan-fonts", "fonts", "--sample", "AØA"]);
    let face = &scanned["families"][0]["faces"][0];
    assert_eq!(scanned["families"].as_array().unwrap().len(), 1);
    assert_eq!(
        face["paths"],
        serde_json::json!(["fixture.TTF", "nested/Faces.OTF"])
    );
    assert_eq!(face["id"], info["id"]);
    assert_eq!(face["coverage"], info["coverage"]);
    assert_eq!(scanned["errors"].as_array().unwrap().len(), 1);
    assert_eq!(scanned["errors"][0]["path"], "nested/bad.ttf");
    assert_eq!(canvas(&["scan-fonts", "fonts", "--sample", "AØA"]), scanned);

    let mut stdin = workspace
        .workspace_command("canvas", &["preview-font", "-", "-", "--sample", "AB"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    stdin.stdin.take().unwrap().write_all(&font).unwrap();
    let preview = stdin.wait_with_output().unwrap();
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let svg = roxmltree::Document::parse(std::str::from_utf8(&preview.stdout).unwrap()).unwrap();
    assert_eq!(svg.root_element().tag_name().name(), "svg");
    assert!(svg.descendants().any(|node| node.has_tag_name("path")));
    assert!(!svg.descendants().any(|node| node.has_tag_name("text")));
    let output = [
        "preview-font",
        "fonts/fixture.TTF",
        "lettering.svg",
        "--sample",
        "AB",
    ];
    assert_eq!(canvas(&output)["bytes"], preview.stdout.len());
    workspace.workspace_fails("canvas", &output);
    assert_eq!(
        fs::read(workspace.0.join("lettering.svg")).unwrap(),
        preview.stdout
    );
    workspace.workspace_fails(
        "canvas",
        &[
            "preview-font",
            "fonts/fixture.TTF",
            "missing.svg",
            "--sample",
            "Ø",
        ],
    );
    assert!(!workspace.0.join("missing.svg").exists());

    fs::create_dir(workspace.0.join("empty")).unwrap();
    workspace.workspace_fails("canvas", &["scan-fonts", "empty", "--sample", ""]);
    assert_eq!(
        canvas(&["scan-fonts", "empty"])["families"],
        serde_json::json!([])
    );
    for i in 0..=128 {
        fs::write(
            workspace.0.join("empty").join(format!("{i:03}.ttf")),
            b"bad",
        )
        .unwrap();
    }
    workspace.workspace_fails("canvas", &["scan-fonts", "empty"]);
    assert!(!workspace.0.join(PROJECT).exists());
}

#[test]
fn variable_font_cli_axes_change_and_restore_editable_outlines() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    fs::write(
        workspace.0.join("variable.ttf"),
        support::synthetic_font::synthetic_variable_ttf(),
    )
    .unwrap();
    fs::write(workspace.0.join("static.ttf"), support::synthetic_ttf()).unwrap();
    let metadata = canvas(&["inspect-font", "variable.ttf", "--sample", "AB"]);
    assert_eq!(metadata["usable"], true);
    assert_eq!(metadata["axes"][0]["tag"], "wdth");
    assert_eq!(metadata["axes"][0]["min"].as_f64(), Some(50.0));
    assert_eq!(metadata["axes"][0]["max"].as_f64(), Some(150.0));
    for command in ["add-text", "set-text", "text-on-path", "preview-font"] {
        let help = canvas(&["describe", command]);
        assert!(
            help["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["name"] == "--axes")
        );
    }
    let preview = |args: &[&str]| {
        let bytes = workspace
            .workspace_command("canvas", args)
            .output()
            .unwrap();
        assert!(
            bytes.status.success(),
            "{}",
            String::from_utf8_lossy(&bytes.stderr)
        );
        bytes.stdout
    };
    let default_svg = preview(&["preview-font", "variable.ttf", "-", "--sample", "AB"]);
    let varied_svg = preview(&[
        "preview-font",
        "variable.ttf",
        "-",
        "--axes",
        r#"{"wdth":150}"#,
        "--sample",
        "AB",
    ]);
    assert_ne!(default_svg, varied_svg);

    draw(&["new", PROJECT, "--width", "120", "--height", "80"]);
    canvas(&[
        "add-text",
        PROJECT,
        "label",
        "--text",
        "AB",
        "--font-file",
        "variable.ttf",
        "--x",
        "2",
        "--y",
        "3",
        "--size",
        "20",
        "--axes",
        r#"{"wdth":150}"#,
    ]);
    let inspect = |id| draw(&["inspect", PROJECT, id]);
    let varied = inspect("label");
    assert_eq!(varied["typography"]["font"], metadata["id"]);
    assert_eq!(varied["typography"]["axes"]["wdth"].as_f64(), Some(150.0));
    assert_eq!(varied["typography"]["available_axes"], metadata["axes"]);
    assert_eq!(varied["view_width"].as_f64(), Some(28.0));
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for axes in [
        "null",
        r#"{"wdth":151}"#,
        r#"{"wdth":"150"}"#,
        r#"{"WDTH":150}"#,
        r#"{"wdth":100,"wdth":150}"#,
    ] {
        workspace.fails(&["set-text", PROJECT, "label", "--axes", axes]);
        workspace.workspace_fails(
            "canvas",
            &[
                "preview-font",
                "variable.ttf",
                "refused.svg",
                "--sample",
                "AB",
                "--axes",
                axes,
            ],
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(!workspace.0.join("refused.svg").exists());
    }

    draw(&[
        "set-text",
        PROJECT,
        "label",
        "--axes",
        "{}",
        "--if-revision",
        "1",
    ]);
    let reset = inspect("label");
    assert!(reset["typography"].get("axes").is_none());
    assert_eq!(reset["view_width"].as_f64(), Some(26.0));
    assert_ne!(reset["d"], varied["d"]);
    draw(&["undo", PROJECT]);
    assert_eq!(inspect("label")["d"], varied["d"]);
    draw(&["redo", PROJECT]);
    assert_eq!(inspect("label")["d"], reset["d"]);

    draw(&[
        "create",
        PROJECT,
        "path",
        "baseline",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "100",
        "--height",
        "20",
        "--d",
        "M0 10 L100 10",
    ]);
    let id = metadata["id"].as_str().unwrap();
    draw(&[
        "text-on-path",
        PROJECT,
        "baseline",
        "--text",
        "AB",
        "--font",
        id,
        "--size",
        "20",
        "--axes",
        r#"{"wdth":150}"#,
    ]);
    let on_path = inspect("baseline");
    assert_eq!(on_path["typography"]["font"], metadata["id"]);
    assert_eq!(on_path["typography"]["axes"]["wdth"].as_f64(), Some(150.0));
    draw(&["set-text", PROJECT, "baseline", "--tracking", "5"]);
    assert_eq!(
        inspect("baseline")["typography"]["axes"],
        on_path["typography"]["axes"]
    );
    draw(&["set-text", PROJECT, "baseline", "--font-file", "static.ttf"]);
    let changed = inspect("baseline");
    assert!(changed["typography"].get("axes").is_none());
    assert_ne!(changed["typography"]["font"], metadata["id"]);
}

#[test]
fn canvas_font_collections_embed_once_and_share_fonts_with_draw() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    canvas(&["new", PROJECT, "--width", "100", "--height", "100"]);
    let collections = || canvas(&["font-collections", PROJECT]);
    assert_eq!(
        collections(),
        serde_json::json!({"revision":0,"font_collections":[]})
    );
    let help = canvas(&["describe", "add-font"]);
    assert_eq!(
        help["exactly_one_of"],
        serde_json::json!(["--font-file", "--font"])
    );
    assert_eq!(
        help["font_collections"]["limits"]["maximum_collections"],
        32
    );
    canvas(&[
        "add-font-collection",
        PROJECT,
        "posters",
        "--name",
        "--if-revision",
        "--if-revision",
        "0",
    ]);
    assert_eq!(
        collections()["font_collections"][0]["name"],
        "--if-revision"
    );
    assert_eq!(collections()["font_collections"][0]["color"], "#4776cf");
    canvas(&[
        "set-font-collection",
        PROJECT,
        "posters",
        "--name",
        "Posters",
        "--color",
        "#314159",
    ]);

    let font = support::synthetic_font::synthetic_variable_ttf();
    let mut add = workspace
        .workspace_command(
            "canvas",
            &[
                "add-font",
                PROJECT,
                "posters",
                "--font-file",
                "-",
                "--if-revision",
                "2",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    add.stdin.take().unwrap().write_all(&font).unwrap();
    let reports = add.wait_with_output().unwrap();
    assert!(
        reports.status.success(),
        "{}",
        String::from_utf8_lossy(&reports.stderr)
    );
    let listed = collections();
    let face = &listed["font_collections"][0]["fonts"][0];
    let id = face["font"].as_str().unwrap();
    assert_eq!(id.len(), 64);
    assert_eq!(face["family"], "Liris Fixture");
    assert_eq!(face["available_axes"][0]["tag"], "wdth");
    assert_eq!(listed["font_collections"][0]["color"], "#314159");
    assert_eq!(
        draw(&["inspect", PROJECT])["font_collections"],
        listed["font_collections"]
    );
    workspace.workspace_fails(
        "canvas",
        &["font-collections", PROJECT, "--if-revision", "0"],
    );

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    fs::write(
        workspace.0.join("restricted.ttf"),
        support::synthetic_font::synthetic_ttf_with_permissions(Some(0x0002)),
    )
    .unwrap();
    for invalid in [
        &["add-font", PROJECT, "posters", "--font", id][..],
        &[
            "add-font",
            PROJECT,
            "posters",
            "--font-file",
            "restricted.ttf",
        ],
        &[
            "add-font",
            PROJECT,
            "posters",
            "--font",
            id,
            "--font-file",
            "restricted.ttf",
        ],
        &["remove-font", PROJECT, "posters", id, "--if-revision", "1"],
    ] {
        workspace.workspace_fails("canvas", invalid);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    canvas(&["add-font-collection", PROJECT, "body", "--name", "Body"]);
    canvas(&["add-font", PROJECT, "body", "--font", id]);
    draw(&[
        "add-text",
        PROJECT,
        "heading",
        "--text",
        "AB",
        "--font",
        id,
        "--x",
        "0",
        "--y",
        "0",
        "--axes",
        r#"{"wdth":150}"#,
    ]);
    let text = draw(&["inspect", PROJECT, "heading"]);
    canvas(&["remove-font", PROJECT, "posters", id]);
    assert_eq!(collections()["font_collections"][1]["fonts"][0]["font"], id);
    canvas(&["remove-font-collection", PROJECT, "body"]);
    assert_eq!(draw(&["inspect", PROJECT, "heading"])["d"], text["d"]);
    canvas(&["add-font", PROJECT, "posters", "--font", id]);
    canvas(&["undo", PROJECT]);
    assert_eq!(
        collections()["font_collections"][0]["fonts"],
        serde_json::json!([])
    );
    canvas(&["redo", PROJECT]);
    assert_eq!(collections()["font_collections"][0]["fonts"][0]["font"], id);
    canvas(&["remove-font", PROJECT, "posters", id]);
    draw(&["outline-text", PROJECT, "heading"]);
    workspace.workspace_fails("canvas", &["add-font", PROJECT, "posters", "--font", id]);
}

#[test]
fn video_saved_tracks_preserve_timings_and_control_picture_stacking() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    workspace.workspace_fails("video", &["save-tracks", PROJECT]);
    video(&["new", "empty.json", "--width", "16", "--height", "16"]);
    video(&["set-timeline", "empty.json", "--fps", "12", "--frames", "8"]);
    video(&["save-tracks", "empty.json", "--if-revision", "1"]);
    assert!(video(&["lanes", "empty.json"])["tracks"].is_object());

    video(&[
        "apply",
        PROJECT,
        r##"[
            {"op":"set_timeline","fps":12,"frames":8},
            {"op":"create","kind":"rectangle","id":"base","x":0,"y":0,"width":8,"height":8,"fill":"#993311"},
            {"op":"set_span","id":"base","start":1,"end":7},
            {"op":"create","kind":"rectangle","id":"overlay","x":1,"y":1,"width":6,"height":6,"fill":"#228844"},
            {"op":"set_span","id":"overlay","start":2,"end":6},
            {"op":"create","kind":"rectangle","id":"untimed","x":12,"y":12,"width":2,"height":2,"fill":"#1155cc"}
        ]"##,
    ]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    workspace.workspace_ok(
        "audio",
        &["place", PROJECT, "overlay", "tone.wav", "--start", "8031"],
    );

    let lanes = || video(&["lanes", PROJECT]);
    let automatic = lanes();
    assert!(automatic.get("tracks").is_none());
    workspace.workspace_fails(
        "video",
        &[
            "add-track",
            PROJECT,
            "titles",
            "--kind",
            "video",
            "--name",
            "Titles",
        ],
    );
    let render = || {
        let output = workspace
            .workspace_command("video", &["render", PROJECT, "-", "--frame", "3"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let before = render();
    video(&["save-tracks", PROJECT, "--if-revision", "2"]);
    let saved = lanes();
    assert_eq!(
        saved["tracks"]["video"],
        serde_json::json!([
            {"id":"video-1","name":"Video 1","locked":false,"sync_lock":true},{"id":"video-2","name":"Video 2","locked":false,"sync_lock":true}
        ])
    );
    assert_eq!(
        saved["tracks"]["audio"],
        serde_json::json!([{"id":"audio-1","name":"Audio 1","locked":false,"sync_lock":true}])
    );
    assert_eq!(saved["video"], automatic["video"]);
    assert_eq!(saved["audio"], automatic["audio"]);
    assert_eq!(before, render());
    workspace.workspace_fails("video", &["save-tracks", PROJECT]);
    workspace.workspace_fails("video", &["move-to-track", PROJECT, "overlay", "video-1"]);
    workspace.workspace_fails("video", &["remove-track", PROJECT, "video-2"]);

    video(&[
        "add-track",
        PROJECT,
        "titles",
        "--kind",
        "video",
        "--name",
        "Titles",
        "--position",
        "1",
    ]);
    let inserted = lanes();
    assert_eq!(inserted["tracks"]["video"][0]["id"], "titles");
    assert_eq!(inserted["video"][0]["lane"], 2);
    assert_eq!(before, render());
    video(&[
        "move-to-track",
        PROJECT,
        "overlay",
        "titles",
        "--if-revision",
        "4",
    ]);
    let moved = lanes();
    assert_eq!(moved["video"][0]["id"], "overlay");
    assert_eq!(moved["video"][0]["start"], 2);
    assert_eq!(moved["video"][0]["end"], 6);
    assert_eq!(moved["audio"], saved["audio"]);
    let (_, _, pixels) = decode_rgba_png(&render());
    assert_eq!(
        &pixels[(3 * 16 + 3) * 4..(3 * 16 + 3) * 4 + 4],
        &[0x99, 0x33, 0x11, 255]
    );

    video(&[
        "add-track",
        PROJECT,
        "sound",
        "--kind",
        "audio",
        "--name",
        "Sound",
    ]);
    video(&["move-to-track", PROJECT, "overlay", "sound"]);
    let audio_moved = lanes();
    assert_eq!(audio_moved["video"], moved["video"]);
    assert_eq!(audio_moved["audio"][0]["lane"], 2);
    assert_eq!(audio_moved["audio"][0]["sample_start"], 8031);
    assert_eq!(
        audio_moved["audio"][0]["sample_end"],
        saved["audio"][0]["sample_end"]
    );

    video(&[
        "set-track",
        PROJECT,
        "titles",
        "--name",
        "--if-revision",
        "--position",
        "3",
        "--if-revision",
        "7",
    ]);
    let reordered = lanes();
    assert_eq!(reordered["tracks"]["video"][2]["name"], "--if-revision");
    assert_eq!(reordered["video"][1]["id"], "overlay");
    assert_eq!(before, render());
    let file = workspace.0.join(PROJECT);
    let snapshot = fs::read(&file).unwrap();
    for invalid in [
        &["set-track", PROJECT, "titles", "--position", "0"][..],
        &[
            "set-track",
            PROJECT,
            "titles",
            "--position",
            "3",
            "--position",
            "2",
        ],
        &[
            "move-to-track",
            PROJECT,
            "overlay",
            "video-2",
            "--if-revision",
            "3",
        ],
    ] {
        workspace.workspace_fails("video", invalid);
        assert_eq!(fs::read(&file).unwrap(), snapshot);
    }

    video(&["remove-track", PROJECT, "video-2"]);
    assert_eq!(lanes()["tracks"]["video"].as_array().unwrap().len(), 2);
    video(&["undo", PROJECT]);
    assert_eq!(lanes()["tracks"], reordered["tracks"]);
    video(&["redo", PROJECT]);
    assert_eq!(lanes()["tracks"]["video"].as_array().unwrap().len(), 2);
    video(&["split-layer", PROJECT, "base", "tail", "--frame", "4"]);
    let split = lanes();
    let base = split["video"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "base")
        .unwrap();
    let tail = split["video"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "tail")
        .unwrap();
    assert_eq!(base["lane"], tail["lane"]);
    assert_eq!(base["end"], tail["start"]);
    video(&["clear-span", PROJECT, "tail"]);
    assert!(
        lanes()["video"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["id"] != "tail")
    );
}

#[test]
fn video_track_locks_protect_members_and_ripple_keeps_stationary_tracks() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let frames = workspace.0.join("frames");
    fs::create_dir(&frames).unwrap();
    for index in 0..4 {
        fs::write(
            frames.join(format!("shot{index}.png")),
            support::photo_png([index * 40, 20, 90, 255]),
        )
        .unwrap();
    }
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "10"]);
    video(&[
        "place-sequence",
        PROJECT,
        "middle",
        "frames",
        "--start",
        "2",
    ]);
    video(&[
        "apply",
        PROJECT,
        r##"[
        {"op":"create","kind":"rectangle","id":"next","x":1,"y":1,"width":4,"height":4,"fill":"#227799"},
        {"op":"set_span","id":"next","start":6,"end":8},
        {"op":"create","kind":"rectangle","id":"stationary","x":1,"y":1,"width":4,"height":4,"fill":"#772299"},
        {"op":"set_span","id":"stationary","start":5,"end":10}
    ]"##,
    ]);
    fs::write(workspace.0.join("tone.wav"), support::pulse_wav(2, 48_000)).unwrap();
    audio(&["place", PROJECT, "cue", "tone.wav", "--start", "28001"]);
    audio(&["set-clip", PROJECT, "cue", "--locked", "true"]);
    video(&["save-tracks", PROJECT]);
    let lanes = || video(&["lanes", PROJECT]);
    let describe = video(&["describe", "set-track"]);
    assert!(
        describe["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "--sync-lock")
    );
    video(&["set-track", PROJECT, "video-1", "--sync-lock", "false"]);
    video(&["set-track", PROJECT, "video-2", "--locked", "true"]);
    video(&["set-track", PROJECT, "video-2", "--name", "Fixed overlay"]);
    video(&[
        "set-track",
        PROJECT,
        "audio-1",
        "--locked",
        "true",
        "--sync-lock",
        "false",
    ]);
    audio(&["set-clip", PROJECT, "cue", "--locked", "false"]);
    let cue = audio(&["inspect", PROJECT, "cue"]);
    assert_eq!(cue["locked"], false);
    assert_eq!(cue["track_locked"], true);
    workspace.workspace_fails("audio", &["set-clip", PROJECT, "cue", "--muted", "true"]);
    audio(&["set-clip", PROJECT, "cue", "--locked", "true"]);
    let original = lanes();
    assert_eq!(original["tracks"]["video"][1]["name"], "Fixed overlay");
    let stationary = original["video"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["id"] == "stationary")
        .unwrap();
    assert_eq!(stationary["locked"], false);
    assert_eq!(stationary["track_locked"], true);
    assert_eq!(original["audio"][0]["locked"], true);
    assert_eq!(original["audio"][0]["track_locked"], true);
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    for invalid in [
        &["set-track", PROJECT, "video-2", "--position", "1"][..],
        &["set-track", PROJECT, "video-1", "--position", "2"],
        &[
            "set-track",
            PROJECT,
            "video-2",
            "--sync-lock",
            "false",
            "--sync-lock",
            "true",
        ],
        &["set-track", PROJECT, "video-2", "--locked", "yes"],
        &["move-to-track", PROJECT, "middle", "video-2"],
    ] {
        workspace.workspace_fails("video", invalid);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
    workspace.fails(&["delete", PROJECT, "stationary"]);
    workspace.workspace_fails(
        "audio",
        &[
            "set-clip", PROJECT, "cue", "--locked", "false", "--muted", "true",
        ],
    );
    assert_eq!(fs::read(&path).unwrap(), before);

    let cut = r#"{"op":"ripple","id":"middle","edge":"out","frames":-1}"#;
    let revision = original["revision"].as_u64().unwrap().to_string();
    let planned = video(&["preview-edit", PROJECT, cut, "--if-revision", &revision]);
    assert_eq!(planned["applied_frames"], -1);
    assert_eq!(
        planned["timeline"],
        serde_json::json!({"before":10,"after":10})
    );
    assert_eq!(planned["layers"][1]["id"], "next");
    assert_eq!(planned["layers"][1]["after"]["start"], 5);
    assert_eq!(fs::read(&path).unwrap(), before);
    video(&[
        "ripple",
        PROJECT,
        "middle",
        "--edge",
        "out",
        "--frames",
        "-1",
        "--if-revision",
        &revision,
    ]);
    let changed = lanes();
    assert_eq!(changed["frames"], 10);
    assert_eq!(changed["audio"], original["audio"]);
    assert!(
        changed["video"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry == stationary)
    );
    video(&["undo", PROJECT]);
    assert_eq!(lanes()["video"], original["video"]);
    video(&["set-track", PROJECT, "audio-1", "--locked", "false"]);
    let unlocked = lanes();
    assert_eq!(unlocked["audio"][0]["locked"], true);
    assert!(unlocked["audio"][0].get("track_locked").is_none());
    workspace.workspace_fails("audio", &["set-clip", PROJECT, "cue", "--muted", "true"]);
    audio(&["set-clip", PROJECT, "cue", "--locked", "false"]);
    audio(&["set-clip", PROJECT, "cue", "--muted", "true"]);
}

#[test]
fn photo_library_cli_imports_filters_and_places_originals_atomically() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    photo(&["new", PROJECT, "--width", "32", "--height", "24"]);
    fs::create_dir(workspace.0.join("shoot")).unwrap();
    fs::write(
        workspace.0.join("shoot/Été.PNG"),
        support::photo_png([120, 40, 20, 255]),
    )
    .unwrap();
    let reserve = liris::Document::from_png(&support::photo_png([25, 70, 180, 255]), "reserve")
        .unwrap()
        .render_jpeg(None, 1, None, 90)
        .unwrap();
    fs::write(workspace.0.join("shoot/Reserve.png"), reserve).unwrap();
    fs::write(workspace.0.join("shoot/bad.png"), b"bad").unwrap();
    let path = workspace.0.join(PROJECT);
    let original = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "photo",
        &[
            "add-photos",
            PROJECT,
            "frame",
            "shoot/Été.PNG",
            "invalid",
            "shoot/bad.png",
        ],
    );
    assert_eq!(fs::read(&path).unwrap(), original);
    photo(&[
        "add-photos",
        PROJECT,
        "frame",
        "shoot/Été.PNG",
        "reserve",
        "shoot/Reserve.png",
        "--if-revision",
        "0",
    ]);
    let list = || photo(&["photos", PROJECT]);
    let records = list();
    assert_eq!(records["photos"][0]["name"], "Été.PNG");
    assert_eq!(records["photos"][1]["name"], "Reserve.png");
    assert!(
        photo(&["inspect", PROJECT])["layers"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let asset = records["photos"][0]["asset"].as_str().unwrap();
    photo(&[
        "set-photo",
        PROJECT,
        "frame",
        "--rating",
        "4",
        "--flag",
        "pick",
        "--label",
        "green",
    ]);
    photo(&["add-album", PROJECT, "prints", "--name", "Prints"]);
    photo(&["include-photo", PROJECT, "prints", "frame"]);
    photo(&["set-album", PROJECT, "prints", "--name", "--if-revision"]);
    photo(&[
        "save-filter",
        PROJECT,
        "best",
        "--name",
        "Best",
        "--album",
        "prints",
        "--rating",
        "4",
        "--rating-op",
        "exactly",
        "--flag",
        "pick",
        "--label",
        "green",
        "--search",
        "été.png",
    ]);
    let filtered = photo(&["photos", PROJECT, "--filter", "best"]);
    assert_eq!(filtered["photos"].as_array().unwrap().len(), 1);
    assert_eq!(filtered["photos"][0]["id"], "frame");
    assert_eq!(filtered["albums"][0]["name"], "--if-revision");
    assert_eq!(
        photo(&["photos", PROJECT, "--rating", "0", "--rating-op", "exactly"])["photos"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    workspace.workspace_fails(
        "photo",
        &["photos", PROJECT, "--filter", "best", "--rating", "0"],
    );
    workspace.workspace_fails("photo", &["photos", PROJECT, "--if-revision", "0"]);
    workspace.workspace_fails("photo", &["remove-album", PROJECT, "prints"]);
    photo(&["set-photo", PROJECT, "frame", "--rating", "5"]);
    assert_eq!(
        photo(&["photos", PROJECT, "--filter", "best"])["photos"],
        serde_json::json!([])
    );
    photo(&["undo", PROJECT]);
    assert_eq!(
        photo(&["photos", PROJECT, "--filter", "best"])["photos"],
        filtered["photos"]
    );

    photo(&[
        "place-photo",
        PROJECT,
        "frame",
        "print-layer",
        "--x",
        "3",
        "--y",
        "4",
    ]);
    let placed = photo(&["inspect", PROJECT, "print-layer"]);
    assert_eq!(placed["raster"]["asset"], asset);
    assert_eq!(placed["x"], 3.0);
    photo(&["adjust", PROJECT, "print-layer", "--invert"]);
    assert_ne!(
        photo(&["inspect", PROJECT, "print-layer"])["raster"]["asset"],
        asset
    );
    assert_eq!(list()["photos"][0]["asset"], asset);
    photo(&["remove-photo", PROJECT, "frame"]);
    assert_eq!(list()["albums"][0]["photos"], serde_json::json!([]));
    assert_eq!(
        photo(&["inspect", PROJECT, "print-layer"])["kind"],
        "raster"
    );
    photo(&["undo", PROJECT]);
    assert_eq!(list()["photos"][0]["asset"], asset);
    photo(&["remove-filter", PROJECT, "best"]);
    photo(&["exclude-photo", PROJECT, "prints", "frame"]);
    photo(&["remove-album", PROJECT, "prints"]);
    assert_eq!(list()["albums"], serde_json::json!([]));

    let mut input = workspace
        .workspace_command("photo", &["add-photo", PROJECT, "stdin-frame", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    input
        .stdin
        .take()
        .unwrap()
        .write_all(&support::photo_png([2, 3, 4, 255]))
        .unwrap();
    let report = input.wait_with_output().unwrap();
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    assert_eq!(list()["photos"][2]["name"], "stdin-frame");
}

#[test]
fn photo_development_cli_preserves_dng_and_exports_preview_pixels_without_mutating() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    photo(&["new", PROJECT, "--width", "16", "--height", "16"]);
    let dng = support::tiny_linear_dng();
    fs::write(workspace.0.join("raw.dng"), &dng).unwrap();
    fs::write(
        workspace.0.join("srgb.png"),
        support::photo_png([118, 118, 118, 255]),
    )
    .unwrap();
    photo(&["add-photos", PROJECT, "raw", "raw.dng", "srgb", "srgb.png"]);
    let initial = photo(&["photos", PROJECT]);
    let raw = &initial["photos"][0];
    let original_png = raw["asset"].as_str().unwrap();
    assert_eq!(raw["width"], 2);
    assert_eq!(raw["height"], 2);
    assert!(raw["raw_asset"].as_str().is_some());
    assert!(raw.get("source_asset").is_none());
    assert!(!initial.to_string().contains(&STANDARD.encode(&dng)));
    let path = workspace.0.join(PROJECT);
    let saved_data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let asset = &saved_data["raw_assets"][0];
    assert_eq!(asset["asset"], raw["raw_asset"]);
    assert_eq!(
        STANDARD.decode(asset["dng"].as_str().unwrap()).unwrap(),
        dng
    );

    let read = |args: &[&str]| {
        let output = workspace.workspace_command("photo", args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let source = read(&["export-photo", PROJECT, "raw", "-"]);
    assert_eq!(decode_rgba_png(&source).2[..4], [118, 118, 118, 255]);
    let saved = fs::read(&path).unwrap();
    let preview = read(&[
        "preview-development",
        PROJECT,
        "raw",
        "-",
        "--exposure",
        "1",
        "--if-revision",
        "1",
    ]);
    assert_eq!(decode_rgba_png(&preview).2[..4], [162, 162, 162, 255]);
    assert_eq!(fs::read(&path).unwrap(), saved);
    workspace.workspace_fails(
        "photo",
        &[
            "preview-development",
            PROJECT,
            "raw",
            "stale.png",
            "--reset",
            "--if-revision",
            "0",
        ],
    );
    assert!(!workspace.0.join("stale.png").exists());

    photo(&["place-photo", PROJECT, "raw", "before"]);
    photo(&["develop", PROJECT, "raw", "--exposure", "1"]);
    assert_eq!(read(&["export-photo", PROJECT, "raw", "-"]), preview);
    let catalog = photo(&["photos", PROJECT]);
    let developed = &catalog["photos"][0];
    assert_eq!(developed["source_asset"], original_png);
    assert_eq!(developed["raw_asset"], raw["raw_asset"]);
    assert_eq!(developed["development"]["temperature"], 6500);
    assert_eq!(developed["development"]["exposure"].as_f64(), Some(1.0));
    photo(&["place-photo", PROJECT, "raw", "after"]);
    assert_eq!(
        photo(&["inspect", PROJECT, "before"])["raster"]["asset"],
        original_png
    );
    assert_eq!(
        photo(&["inspect", PROJECT, "after"])["raster"]["asset"],
        developed["asset"]
    );

    photo(&[
        "export-photo",
        PROJECT,
        "raw",
        "print.JPG",
        "--quality",
        "75",
    ]);
    let jpeg = fs::read(workspace.0.join("print.JPG")).unwrap();
    assert!(jpeg.starts_with(b"\xff\xd8\xff"));
    assert_eq!(
        read(&[
            "export-photo",
            PROJECT,
            "raw",
            "-",
            "--format",
            "jpeg",
            "--quality",
            "75"
        ]),
        jpeg
    );
    workspace.workspace_fails("photo", &["export-photo", PROJECT, "raw", "print.JPG"]);
    workspace.workspace_fails(
        "photo",
        &["export-photo", PROJECT, "raw", "bad.png", "--quality", "75"],
    );
    workspace.workspace_fails(
        "photo",
        &["develop", PROJECT, "raw", "--reset", "--exposure", "1"],
    );
    photo(&["develop", PROJECT, "raw", "--reset"]);
    assert_eq!(read(&["export-photo", PROJECT, "raw", "-"]), source);
    let reset = photo(&["photos", PROJECT]);
    assert!(reset["photos"][0].get("development").is_none());
    assert!(reset["photos"][0].get("source_asset").is_none());
    photo(&["undo", PROJECT]);
    assert_eq!(read(&["export-photo", PROJECT, "raw", "-"]), preview);
}

#[test]
fn photo_development_masks_accept_files_and_stdin_without_overwriting_preview() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    for verb in ["develop", "preview-development"] {
        let discovery = photo(&["describe", verb]);
        assert_eq!(
            discovery["photo_development"]["local_masks"]["max_input_bytes"],
            65_536
        );
        let description = discovery.to_string();
        assert!(description.contains("--masks FILE|-"));
        assert!(description.contains("--clear-masks"));
    }
    photo(&["new", PROJECT, "--width", "16", "--height", "16"]);
    fs::write(workspace.0.join("source.dng"), support::tiny_linear_dng()).unwrap();
    photo(&["add-photo", PROJECT, "raw", "source.dng"]);
    let masks = br#"[{"id":"sky","name":"Sky","exposure":1,"components":[{"kind":"linear","start":[0.25,0],"end":[0.75,0]}]}]"#;
    fs::write(workspace.0.join("masks.json"), masks).unwrap();
    fs::write(workspace.0.join("large.json"), vec![b' '; 65_537]).unwrap();
    fs::write(workspace.0.join("invalid.json"), b"[null]").unwrap();
    let project = workspace.0.join(PROJECT);
    let initial = fs::read(&project).unwrap();
    photo(&[
        "preview-development",
        PROJECT,
        "raw",
        "preview.png",
        "--masks",
        "masks.json",
        "--if-revision",
        "1",
    ]);
    let preview = fs::read(workspace.0.join("preview.png")).unwrap();
    assert_eq!(
        decode_rgba_png(&preview).2[..8],
        [162, 162, 162, 255, 118, 118, 118, 255]
    );
    workspace.workspace_fails(
        "photo",
        &[
            "preview-development",
            PROJECT,
            "raw",
            "preview.png",
            "--clear-masks",
        ],
    );
    assert_eq!(fs::read(workspace.0.join("preview.png")).unwrap(), preview);
    for flags in [
        &["--masks", "large.json"][..],
        &["--masks", "invalid.json"],
        &["--reset", "--clear-masks"],
        &["--clear-masks", "--masks", "masks.json"],
        &["--masks", "masks.json", "--if-revision", "0"],
    ] {
        let mut args = vec!["develop", PROJECT, "raw"];
        args.extend_from_slice(flags);
        workspace.workspace_fails("photo", &args);
    }
    assert_eq!(fs::read(&project).unwrap(), initial);
    let mut child = workspace
        .workspace_command(
            "photo",
            &[
                "develop",
                PROJECT,
                "raw",
                "--masks",
                "-",
                "--if-revision",
                "1",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(masks).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        photo(&["photos", PROJECT])["photos"][0]["local_masks"][0]["id"],
        "sky"
    );
    photo(&["develop", PROJECT, "raw", "--exposure", "0.5"]);
    assert_eq!(
        photo(&["photos", PROJECT])["photos"][0]["local_masks"][0]["id"],
        "sky"
    );
    photo(&[
        "develop",
        PROJECT,
        "raw",
        "--clear-masks",
        "--if-revision",
        "3",
    ]);
    let state = photo(&["photos", PROJECT]);
    assert!(state["photos"][0].get("local_masks").is_none());
    assert_eq!(state["photos"][0]["development"]["exposure"], 0.5);
    photo(&["undo", PROJECT]);
    assert_eq!(
        photo(&["photos", PROJECT])["photos"][0]["local_masks"][0]["id"],
        "sky"
    );
    fs::write(workspace.0.join("masks.json"), b"[]").unwrap();
    photo(&["develop", PROJECT, "raw", "--masks", "masks.json"]);
    let empty = photo(&["photos", PROJECT]);
    assert!(empty["photos"][0].get("local_masks").is_none());
    assert_eq!(empty["photos"][0]["development"]["exposure"], 0.5);
}

#[test]
fn photo_xmp_cli_previews_then_imports_multiple_targets_atomically() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    photo(&["new", PROJECT, "--width", "16", "--height", "16"]);
    fs::write(
        workspace.0.join("source.png"),
        support::photo_png([118, 118, 118, 255]),
    )
    .unwrap();
    photo(&[
        "add-photos",
        PROJECT,
        "first",
        "source.png",
        "second",
        "source.png",
    ]);
    let packet = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"/></rdf:RDF>"#;
    fs::write(workspace.0.join("review.xmp"), packet).unwrap();
    let path = workspace.0.join(PROJECT);
    let base = fs::read(&path).unwrap();
    let preview = photo(&[
        "preview-xmp",
        PROJECT,
        "first",
        "review.xmp",
        "--also",
        "second",
        "--scope",
        "metadata",
        "--if-revision",
        "1",
    ]);
    assert_eq!(preview["ids"], json!(["first", "second"]));
    assert_eq!(preview["metadata"]["rating"], 4);
    assert_eq!(preview["revision"], 1);
    assert_eq!(fs::read(&path).unwrap(), base);
    for flags in [
        &["--also", "unknown"][..],
        &["--also", "first"],
        &["--if-revision", "0"],
        &["--scope", "metadata", "--scope", "all"],
    ] {
        let mut args = vec!["import-xmp", PROJECT, "first", "review.xmp"];
        args.extend_from_slice(flags);
        workspace.workspace_fails("photo", &args);
    }
    assert_eq!(fs::read(&path).unwrap(), base);
    let mut child = workspace
        .workspace_command(
            "photo",
            &[
                "import-xmp",
                PROJECT,
                "first",
                "-",
                "--also",
                "second",
                "--if-revision",
                "1",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(packet).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let state = photo(&["photos", PROJECT]);
    assert_eq!(state["revision"], 2);
    assert_eq!(state["photos"][0]["rating"], 4);
    assert_eq!(state["photos"][1]["rating"], 4);
    photo(&[
        "export-xmp",
        PROJECT,
        "first",
        "saved.XMP",
        "--if-revision",
        "2",
    ]);
    let exported = fs::read(workspace.0.join("saved.XMP")).unwrap();
    let stdout = workspace
        .workspace_command("photo", &["export-xmp", PROJECT, "first", "-"])
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(stdout.stdout, exported);
    workspace.workspace_fails("photo", &["export-xmp", PROJECT, "first", "saved.XMP"]);
    workspace.workspace_fails("photo", &["export-xmp", PROJECT, "first", "incorrect.txt"]);
    assert_eq!(fs::read(workspace.0.join("saved.XMP")).unwrap(), exported);
    photo(&["undo", PROJECT]);
    assert_ne!(photo(&["photos", PROJECT])["photos"][1]["rating"], 4);
}

#[test]
fn photo_slides_cli_previews_selected_album_and_exports_without_mutating() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    photo(&["new", PROJECT, "--width", "16", "--height", "16"]);
    let image = support::photo_png([118, 118, 118, 255]);
    fs::write(workspace.0.join("First.png"), &image).unwrap();
    fs::write(workspace.0.join("Second.png"), &image).unwrap();
    photo(&[
        "add-photos",
        PROJECT,
        "first",
        "First.png",
        "second",
        "Second.png",
        "skip",
        "First.png",
    ]);
    photo(&["add-album", PROJECT, "chosen", "--name", "Chosen"]);
    photo(&["include-photo", PROJECT, "chosen", "first"]);
    photo(&["include-photo", PROJECT, "chosen", "second"]);
    let saved_path = workspace.0.join(PROJECT);
    let saved = fs::read(&saved_path).unwrap();
    let options = [
        "--album",
        "chosen",
        "--layout",
        "2title",
        "--captions",
        "--if-revision",
        "4",
    ];
    let preview = photo(&[&["preview-slides", PROJECT][..], &options].concat());
    assert_eq!(preview["revision"], 4);
    assert_eq!(preview["width"], 960);
    assert_eq!(preview["height"], 540);
    assert_eq!(preview["slides"].as_array().unwrap().len(), 1);
    let slide = &preview["slides"][0];
    assert_eq!(slide["title"], "First");
    assert_eq!(slide["pictures"][0]["caption"], "First");
    assert_eq!(slide["pictures"][1]["id"], "second");
    assert!(
        slide["pictures"][0]["x"].as_f64().unwrap() < slide["pictures"][1]["x"].as_f64().unwrap()
    );

    let describe = photo(&["describe", "export-slides"]);
    assert_eq!(describe["photo_slides"]["default_layout"], "fit");
    let loose = [&["export-slides", PROJECT, "album.PPTX"][..], &options].concat();
    let result = photo(&loose);
    assert_eq!(result["layout"], "2title");
    assert_eq!(result["captions"], true);
    let bytes = fs::read(workspace.0.join("album.PPTX")).unwrap();
    let stdout = workspace
        .workspace_command(
            "photo",
            &[&["export-slides", PROJECT, "-"][..], &options].concat(),
        )
        .output()
        .unwrap();
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    assert_eq!(bytes, stdout.stdout);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let slide = std::io::read_to_string(zip.by_name("ppt/slides/slide1.xml").unwrap()).unwrap();
    assert!(slide.contains("<p:pic>"));
    assert!(slide.contains("First"));
    assert_eq!(
        zip.file_names()
            .map(Result::unwrap)
            .filter(|name| name.starts_with("ppt/media/"))
            .count(),
        1
    );
    workspace.workspace_fails("photo", &loose);
    workspace.workspace_fails("photo", &["export-slides", PROJECT, "wrong.zip"]);
    workspace.workspace_fails(
        "photo",
        &["export-slides", PROJECT, "stale.pptx", "--if-revision", "3"],
    );
    workspace.workspace_fails(
        "photo",
        &[
            "preview-slides",
            PROJECT,
            "--album",
            "chosen",
            "--filter",
            "chosen",
        ],
    );
    workspace.workspace_fails("photo", &["preview-slides", PROJECT, "--layout", "3"]);
    assert!(!workspace.0.join("stale.pptx").exists());
    assert_eq!(fs::read(&saved_path).unwrap(), saved);
}

#[test]
fn docs_slide_images_zip_uses_requested_order_and_guards_destinations() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&["add-slide", PROJECT, "first", "--title", "First"]);
    docs(&["add-slide", PROJECT, "hidden", "--hidden", "true"]);
    docs(&["add-slide", PROJECT, "third", "--title", "Third"]);
    let path = workspace.0.join(PROJECT);
    let initial = fs::read(&path).unwrap();
    let args = [
        "export-slides",
        PROJECT,
        "images.ZIP",
        "--slides",
        "3,2,1,3",
        "--transparent",
        "--if-revision",
        "3",
    ];
    let result = docs(&args);
    assert_eq!(result["transparent"], true);
    assert_eq!(result["format"], "zip");
    let bytes = fs::read(workspace.0.join("images.ZIP")).unwrap();
    let zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    assert_eq!(
        zip.file_names().map(Result::unwrap).collect::<Vec<_>>(),
        ["slide-03.png", "slide-01.png"]
    );
    let stdout = workspace
        .workspace_command(
            "docs",
            &[
                "export-slides",
                PROJECT,
                "-",
                "--format",
                "zip",
                "--slides",
                "3,2,1,3",
                "--transparent",
            ],
        )
        .output()
        .unwrap();
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    assert_eq!(stdout.stdout, bytes);
    workspace.workspace_fails("docs", &args);
    workspace.workspace_fails(
        "docs",
        &[
            "export-slides",
            PROJECT,
            "bad.zip",
            "--image-format",
            "jpeg",
            "--transparent",
        ],
    );
    workspace.workspace_fails(
        "docs",
        &["export-slides", PROJECT, "bad.zip", "--if-revision", "2"],
    );
    workspace.workspace_fails(
        "docs",
        &["export-slides", PROJECT, "bad.pdf", "--scale", "2"],
    );
    assert!(!workspace.0.join("bad.zip").exists());
    assert_eq!(fs::read(path).unwrap(), initial);
}

#[test]
fn sculpt_usdz_export_discovers_format_and_protects_destinations() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("tri.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "tri.obj"]);
    sculpt(&["set-mesh", PROJECT, "--x", "2"]);
    let describe = sculpt(&["describe", "export"]);
    assert_eq!(describe["usdz"]["media_type"], "model/vnd.usdz+zip");
    assert!(describe["syntax"].as_str().unwrap().contains("OUTPUT.usdz"));
    let result = sculpt(&["export", PROJECT, "model.USDZ", "--if-revision", "1"]);
    let bytes = fs::read(workspace.0.join("model.USDZ")).unwrap();
    assert_eq!(result["revision"], 1);
    assert_eq!(result["format"], "usdz");
    assert_eq!(result["bytes"], bytes.len());
    assert_eq!(&bytes[..4], b"PK\x03\x04");
    let stdout = workspace
        .workspace_command("sculpt", &["export", PROJECT, "-", "--format", "usdz"])
        .output()
        .unwrap();
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    assert_eq!(stdout.stdout, bytes);

    for args in [
        vec!["export", PROJECT, "model.USDZ"],
        vec!["export", PROJECT, "stale.usdz", "--if-revision", "0"],
        vec!["export", PROJECT, "conflict.usdz", "--format", "glb"],
        vec!["export", PROJECT, "conflict.obj", "--format", "usdz"],
    ] {
        workspace.workspace_fails("sculpt", &args);
    }
    assert_eq!(fs::read(workspace.0.join("model.USDZ")).unwrap(), bytes);
    for name in ["stale.usdz", "conflict.usdz", "conflict.obj"] {
        assert!(!workspace.0.join(name).exists());
    }
}

#[test]
fn docs_review_cli_keeps_accepted_mail_merge_text_and_restores_review_with_undo() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    fs::write(workspace.0.join("names.csv"), "Name\nMira\n").unwrap();
    docs(&["import", PROJECT, "names.csv"]);
    docs(&[
        "add-paragraph",
        PROJECT,
        "greeting",
        "--text",
        "Hello {{Name}}",
    ]);
    let describe = docs(&["describe", "propose-paragraph"]);
    assert_eq!(describe["review"]["route"], "POST [PROJECT_PREFIX]/apply");
    docs(&[
        "propose-paragraph",
        PROJECT,
        "change-1",
        "greeting",
        "--author",
        "Jo",
        "--text",
        "Hi {{Name}}",
        "--if-revision",
        "1",
    ]);
    docs(&[
        "add-comment",
        PROJECT,
        "comment-1",
        "greeting",
        "--author",
        "Mira",
        "--start",
        "0",
        "--end",
        "5",
        "--text",
        "Consider a shorter greeting",
    ]);
    docs(&[
        "reply-comment",
        PROJECT,
        "reply-1",
        "comment-1",
        "--author",
        "Jo",
        "--text",
        "Proposed",
    ]);
    docs(&["resolve-comment", PROJECT, "comment-1"]);
    let saved = docs(&["read-review", PROJECT, "--if-revision", "5"]);
    assert_eq!(saved["changes"][0]["text"], "Hi {{Name}}");
    assert_eq!(saved["comments"][0]["anchor"]["quote"], "Hello");
    assert_eq!(saved["comments"][0]["replies"][0]["author"], "Jo");
    assert_eq!(saved["comments"][0]["resolved"], true);
    let merged = docs(&["preview-merge", PROJECT, "--sheet", "sheet-1"]);
    assert_eq!(merged["paragraphs"][0]["text"], "Hello Mira");
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    workspace.workspace_fails(
        "docs",
        &["accept-change", PROJECT, "change-1", "--if-revision", "4"],
    );
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
    docs(&["accept-change", PROJECT, "--all", "--if-revision", "5"]);
    let merged = docs(&["preview-merge", PROJECT, "--sheet", "sheet-1"]);
    assert_eq!(merged["paragraphs"][0]["text"], "Hi Mira");
    let accepted = docs(&["read-review", PROJECT]);
    assert_eq!(accepted["changes"], json!([]));
    assert_eq!(accepted["comments"][0]["anchor"]["detached"], true);
    docs(&["undo", PROJECT, "--if-revision", "6"]);
    let mut reopened = docs(&["read-review", PROJECT]);
    reopened["revision"] = json!(5);
    assert_eq!(reopened, saved);
    docs(&["redo", PROJECT, "--if-revision", "7"]);
    let mut reopened = docs(&["read-review", PROJECT]);
    reopened["revision"] = json!(6);
    assert_eq!(reopened, accepted);
}

#[test]
fn audio_recording_pcm_and_midi_survive_split_move_reopen_and_undo() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    audio(&["new", PROJECT]);
    let pcm = [100_i16, -100, 650, -650, 212, -212, 9, -9]
        .into_iter()
        .flat_map(i16::to_le_bytes)
        .collect::<Vec<_>>();
    let pcm_options = [
        "record-pcm",
        PROJECT,
        "cue",
        "-",
        "--start",
        "300",
        "--sample-rate",
        "48000",
        "--channels",
        "2",
        "--format",
        "s16le",
        "--frames",
        "4",
        "--if-revision",
        "0",
    ];
    let p = audio_stdin(&workspace, &pcm_options, &pcm);
    assert_eq!(p["revision"], 1);
    assert_eq!(p["input_frames"], 4);
    let midi = br#"{"type":"message","frame":0,"data":[144,60,100]}
{"type":"message","frame":12000,"data":[128,60,0]}
{"type":"message","frame":24000,"data":[144,64,100]}
{"type":"stop","frame":36000}
"#;
    let p = audio_stdin(
        &workspace,
        &[
            "record-midi",
            PROJECT,
            "phrase",
            "-",
            "--start",
            "24000",
            "--track",
            "2",
            "--if-revision",
            "1",
        ],
        midi,
    );
    assert_eq!(p["revision"], 2);
    audio(&["split-clip", PROJECT, "cue", "cue-tail", "--at", "302"]);
    audio(&["move-clip", PROJECT, "cue-tail", "--start", "340"]);
    audio(&[
        "split-placement",
        PROJECT,
        "phrase",
        "phrase-tail",
        "--at",
        "192",
    ]);
    audio(&["set-placement", PROJECT, "phrase-tail", "--start", "480"]);
    let state = audio(&["inspect", PROJECT]);
    let clips = state["audio"]["clips"].as_array().unwrap();
    assert_eq!(clips[0]["start"], 300);
    assert_eq!(clips[1]["start"], 340);
    assert_eq!(clips[0]["length"], 2);
    assert_eq!(clips[1]["offset"], 2);
    let sequence = &state["audio"]["sequence"];
    assert_eq!(sequence["placements"][0]["start"], 96);
    assert_eq!(sequence["placements"][1]["start"], 480);
    assert_eq!(sequence["placements"][1]["track"], 2);
    assert_eq!(sequence["patterns"][0]["take_ticks"], 96);
    assert_eq!(sequence["patterns"][1]["take_ticks"], 48);
    assert_eq!(sequence["patterns"][1]["notes"][0]["key"], 64);
    audio(&[
        "bounce", PROJECT, "cue.wav", "--start", "300", "--end", "342",
    ]);
    let rendered = fs::read(workspace.0.join("cue.wav")).unwrap();
    let (_, _, samples) = support::decode_pcm16(&rendered);
    assert_eq!(&samples[..4], &[100, -100, 650, -650]);
    assert!(samples[4..80].iter().all(|&sample| sample == 0));
    assert_eq!(&samples[80..], &[212, -212, 9, -9]);
    audio(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(
        audio(&["inspect", PROJECT])["audio"]["sequence"]["placements"][1]["start"],
        192
    );
    audio(&["redo", PROJECT, "--if-revision", "7"]);
    assert_eq!(audio(&["inspect", PROJECT])["audio"]["sequence"], *sequence);
}

#[test]
fn audio_recording_rejects_timeout_cancel_invalid_streams_and_stale_placements() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    audio(&["new", PROJECT]);
    let path = workspace.0.join(PROJECT);
    let saved = fs::read(&path).unwrap();
    let cancelled = audio_stdin(
        &workspace,
        &["record-midi", PROJECT, "take", "-", "--start", "0"],
        br#"{"type":"cancel"}"#,
    );
    assert_eq!(cancelled["cancelled"], true);
    fs::write(workspace.0.join("short.pcm"), [1]).unwrap();
    workspace.workspace_fails(
        "audio",
        &[
            "record-pcm",
            PROJECT,
            "bad",
            "short.pcm",
            "--start",
            "0",
            "--sample-rate",
            "48000",
            "--channels",
            "1",
            "--format",
            "s16le",
        ],
    );
    let args = [
        "record-pcm",
        PROJECT,
        "cue",
        "-",
        "--start",
        "0",
        "--sample-rate",
        "48000",
        "--channels",
        "1",
        "--format",
        "s16le",
        "--if-revision",
        "0",
    ];
    let mut timed = workspace
        .workspace_command("audio", &args)
        .args(["--timeout", "1"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let blocked = timed.stdin.take().unwrap();
    let timeout = timed.wait_with_output().unwrap();
    drop(blocked);
    assert!(!timeout.status.success());
    assert!(String::from_utf8_lossy(&timeout.stderr).contains("timed out"));
    assert_eq!(fs::read(&path).unwrap(), saved);
    let recovery_directories = || {
        fs::read_dir(&workspace.0)
            .unwrap()
            .map(|item| item.unwrap().path())
            .filter(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".liris-recording-recovery-")
            })
            .collect::<Vec<_>>()
    };
    assert!(recovery_directories().is_empty());

    let mut child = workspace
        .workspace_command("audio", &args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    // Fill the input pipe so the recorder must read against revision 0
    // before the competing edit, then keep the writer open until it commits.
    let raw = vec![42_u8; 2 * 1024 * 1024];
    input.write_all(&raw).unwrap();
    audio(&["set-tempo", PROJECT, "--bpm", "105", "--if-revision", "0"]);
    let current = fs::read(&path).unwrap();
    drop(input);
    let rejected = child.wait_with_output().unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Revision conflict"));
    assert_eq!(fs::read(&path).unwrap(), current);
    let recoveries = recovery_directories();
    assert_eq!(recoveries.len(), 1, "one stale stdin take was kept");
    let recovery = &recoveries[0];
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(recovery).unwrap().permissions().mode() & 0o077,
            0
        );
    }
    let message: Value = serde_json::from_slice(&rejected.stderr).unwrap();
    let error = message["error"].as_str().unwrap();
    assert!(error.contains(recovery.file_name().unwrap().to_str().unwrap()));
    assert!(error.contains("liris audio record-pcm"));
    assert!(error.contains("--sample-rate 48000 --channels 1 --format s16le --if-revision 1"));
    assert!(error.contains("Remove the private recovery directory"));
    assert_eq!(fs::read(recovery.join("take.pcm")).unwrap(), raw);
    let info: Value =
        serde_json::from_slice(&fs::read(recovery.join("capture.json")).unwrap()).unwrap();
    assert_eq!(info["capture_revision"], 0);
    assert_eq!(info["current_revision"], 1);
    assert_eq!(info["input"]["format"], "s16le");
    let source = recovery.join("take.pcm");
    assert!(error.contains(source.to_str().unwrap()));
    audio(&[
        "record-pcm",
        PROJECT,
        "cue",
        source.to_str().unwrap(),
        "--start",
        "0",
        "--sample-rate",
        "48000",
        "--channels",
        "1",
        "--format",
        "s16le",
        "--if-revision",
        "1",
    ]);
    let saved = audio(&["inspect", PROJECT]);
    assert_eq!(saved["audio"]["clips"][0]["length"], raw.len() / 2);
}

#[test]
fn photo_smart_sources_reject_sketch_content_without_mutating_the_host() {
    let workspace = Workspace::new();
    workspace.workspace_ok("sculpt", &["new-sketch", "source-sketch.json"]);
    workspace.workspace_ok(
        "photo",
        &["new", PROJECT, "--width", "64", "--height", "48"],
    );
    let original = fs::read(workspace.0.join(PROJECT)).unwrap();
    workspace.workspace_fails(
        "photo",
        &[
            "place-smart",
            PROJECT,
            "example",
            "source-sketch.json",
            "--x",
            "0",
            "--y",
            "0",
        ],
    );
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), original);
}

#[test]
fn photo_smart_objects_keep_editable_contents_linked_and_undoable() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let png = support::clone_png_row(&[[30, 100, 175, 255]; 8]);
    fs::write(workspace.0.join("ink.png"), &png).unwrap();
    fs::write(
        workspace.0.join("small.png"),
        support::clone_png_row(&[[90, 15, 30, 255]; 3]),
    )
    .unwrap();
    photo(&[
        "new",
        "source.json",
        "--width",
        "8",
        "--height",
        "1",
        "--background",
        "#183141",
    ]);
    photo(&[
        "place",
        "source.json",
        "ink",
        "ink.png",
        "--x",
        "0",
        "--y",
        "0",
    ]);
    photo(&["export", "source.json", "source.ora"]);
    photo(&[
        "new",
        PROJECT,
        "--width",
        "24",
        "--height",
        "12",
        "--background",
        "#20303c",
    ]);
    photo(&["add-mask", PROJECT, "image"]);
    photo(&["set-mask", PROJECT, "image", "--density", "0.45"]);

    let place = photo(&["describe", "place-smart"]);
    assert_eq!(
        place["smart_objects"]["maximum_source_bytes"],
        8 * 1024 * 1024
    );
    let placed = photo(&[
        "place-smart",
        PROJECT,
        "art",
        "source.ora",
        "--x",
        "3",
        "--y",
        "2",
        "--if-revision",
        "2",
    ]);
    assert_eq!(placed["revision"], 3);
    let source = photo(&["read-smart", PROJECT, "@selection"]);
    assert_eq!(source["document"]["layers"].as_array().unwrap().len(), 2);
    assert_eq!(source["document"]["width"], 8.0);
    assert_eq!(source["document"]["height"], 1.0);
    let original_source = source["document"].clone();
    let top_id = source["document"]["layers"][1]["id"].as_str().unwrap();
    photo(&["transform", PROJECT, "art", "--matrix", "2,0.25,-0.5,2,1,2"]);
    photo(&["add-mask", PROJECT, "art"]);
    photo(&[
        "paint",
        PROJECT,
        "art",
        "--target",
        "mask",
        "--color",
        "#000000",
        "--points",
        "[[2.5,0.5]]",
        "--size",
        "2",
    ]);
    photo(&["duplicate", PROJECT, "art", "twin"]);
    photo(&["move", PROJECT, "twin", "--x", "8", "--y", "2"]);
    let before = photo(&["inspect", PROJECT]);
    let transform = before["layers"][1]["transform"].clone();
    let mask = before["layers"][1]["raster"]["mask"].clone();
    let change = json!([{"op":"set","id":top_id,"opacity":0.35}]).to_string();
    let revised = photo_stdin(
        &workspace,
        &["edit-smart", PROJECT, "twin", "-", "--if-revision", "8"],
        change.as_bytes(),
    );
    assert_eq!(revised["revision"], 9);
    let update = photo(&["read-smart", PROJECT, "art"]);
    assert_eq!(update["instances"], 2);
    assert_eq!(update["document"]["layers"][1]["opacity"], 0.35);
    assert_ne!(source["preview"], update["preview"]);
    assert_eq!(
        update["document"],
        photo(&["read-smart", PROJECT, "twin"])["document"]
    );
    let after = photo(&["inspect", PROJECT]);
    assert_eq!(after["layers"][0], before["layers"][0]);
    assert_eq!(after["layers"][1]["transform"], transform);
    assert_eq!(after["layers"][1]["raster"]["mask"], mask);
    assert_eq!(after["layers"][2]["x"], 8.0);
    assert_eq!(after["layers"][2]["raster"]["mask"], mask);
    assert_eq!(
        after["layers"][1]["raster"]["asset"],
        after["layers"][2]["raster"]["asset"]
    );

    photo(&[
        "export-smart",
        PROJECT,
        "art",
        "export.json",
        "--if-revision",
        "9",
    ]);
    let exported = fs::read(workspace.0.join("export.json")).unwrap();
    let streamed = workspace
        .workspace_command("photo", &["export-smart", PROJECT, "art", "-"])
        .output()
        .unwrap();
    assert_eq!(streamed.stdout, exported);
    assert_eq!(
        photo(&["inspect", "export.json"])["layers"][1]["opacity"],
        0.35
    );

    let path = workspace.0.join(PROJECT);
    let before_errors = fs::read(&path).unwrap();
    for args in [
        &["replace-smart", PROJECT, "art", PROJECT][..],
        &["replace-smart", PROJECT, "art", "small.png"],
        &[
            "edit-smart",
            PROJECT,
            "art",
            r#"[{"op":"edit_smart","id":"ink","changes":[]}]"#,
        ],
        &["export", PROJECT, "flattened.ora"],
        &["export", PROJECT, "flattened.psd"],
        &["export", PROJECT, "flattened.psb"],
        &["export", PROJECT, "flattened.svg"],
        &["adjust", PROJECT, "twin", "--invert"],
        &["apply-mask", PROJECT, "twin"],
        &["export-smart", PROJECT, "art", "export.json"],
        &["rasterize-smart", PROJECT, "art", "--if-revision", "8"],
    ] {
        workspace.workspace_fails("photo", args);
        assert_eq!(fs::read(&path).unwrap(), before_errors, "{args:?}");
    }
    assert_eq!(fs::read(workspace.0.join("export.json")).unwrap(), exported);

    photo(&["undo", PROJECT, "--if-revision", "9"]);
    assert_eq!(
        photo(&["read-smart", PROJECT, "twin"])["document"],
        original_source
    );
    photo(&["redo", PROJECT, "--if-revision", "10"]);
    assert_eq!(
        photo(&["read-smart", PROJECT, "art"])["document"],
        update["document"]
    );
    photo_stdin(
        &workspace,
        &["replace-smart", PROJECT, "twin", "-", "--if-revision", "11"],
        &png,
    );
    let replaced = photo(&["read-smart", PROJECT, "art"]);
    assert_eq!(replaced["document"]["layers"].as_array().unwrap().len(), 1);
    assert_eq!(replaced["instances"], 2);

    let render = || {
        workspace
            .workspace_command("photo", &["render", PROJECT, "-"])
            .output()
            .unwrap()
    };
    let original_render = render();
    assert!(original_render.status.success());
    photo(&["render", PROJECT, "composite.jpg"]);
    photo(&["rasterize-smart", PROJECT, "twin", "--if-revision", "12"]);
    let raster = photo(&["inspect", PROJECT])["layers"][2]["raster"].clone();
    assert!(raster.get("smart").is_none());
    assert_eq!(raster["mask"], mask);
    assert_eq!(photo(&["read-smart", PROJECT, "art"])["instances"], 1);
    assert_eq!(original_render.stdout, render().stdout);
    photo(&["undo", PROJECT, "--if-revision", "13"]);
    assert_eq!(photo(&["read-smart", PROJECT, "twin"])["instances"], 2);
}

#[test]
fn sculpt_prints_associative_details_from_a_saved_revision() {
    let workspace = Workspace::new();
    let cad = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    cad(&["new-sketch", PROJECT, "--unit", "mm"]);
    cad(&[
        "apply",
        PROJECT,
        r#"[
          {"op":"edit_sketch","edit":{"action":"add_layer","id":"template","name":"Block source"}},
          {"op":"edit_sketch","edit":{"action":"set_layer","id":"template","visible":false}},
          {"op":"edit_sketch","edit":{"action":"add_dimension","id":"radius","value":4}},
          {"op":"edit_sketch","edit":{"action":"add_entity","id":"plate","layer":"drawing","geometry":{"kind":"rectangle","origin":[0,0],"width":100,"height":50}}},
          {"op":"edit_sketch","edit":{"action":"add_entity","id":"hole","layer":"template","geometry":{"kind":"circle","center":[0,0],"radius":{"dimension":"radius"}}}}
        ]"#,
    ]);
    for (verb, id, spec) in [
        (
            "set-block",
            "bore",
            r#"{"name":"Mounting bore","base":[0,0],"members":["hole"]}"#,
        ),
        (
            "set-block-instance",
            "left",
            r#"{"block":"bore","layer":"drawing","at":[12,12]}"#,
        ),
        (
            "set-block-instance",
            "right",
            r#"{"block":"bore","layer":"drawing","at":[88,12]}"#,
        ),
        (
            "set-hatch",
            "cut",
            r#"{"layer":"drawing","boundary":"plate","cutouts":[{"instance":"left","member":"hole"},{"instance":"right","member":"hole"}],"spacing":2,"angle":45}"#,
        ),
        (
            "set-measurement",
            "span",
            r#"{"layer":"drawing","kind":"horizontal","from":{"entity":"plate","feature":"top-left"},"to":{"entity":"plate","feature":"top-right"},"offset":10}"#,
        ),
    ] {
        cad(&[verb, PROJECT, id, "--spec", spec]);
    }
    cad(&[
        "set-sketch-plot",
        PROJECT,
        "--spec",
        r#"{"paper":"a4","landscape":true,"scale":2,"title":"Bracket section"}"#,
    ]);
    let before = cad(&["inspect", PROJECT]);
    assert_eq!(before["revision"], 7);
    cad(&[
        "set-dimension",
        PROJECT,
        "radius",
        "--value",
        "6",
        "--if-revision",
        "7",
    ]);
    let after = cad(&["inspect", PROJECT]);
    let resolved = &after["sketch"]["resolved_details"];
    let circles = resolved
        .as_array()
        .unwrap()
        .iter()
        .filter(|mark| mark["kind"] == "instance")
        .map(|mark| &mark["shapes"][0])
        .collect::<Vec<_>>();
    assert_eq!(circles.len(), 2);
    assert!(circles.iter().all(|circle| circle["radius"] == 6.0));
    let hatch = |state: &Value| {
        state["sketch"]["resolved_details"]
            .as_array()
            .unwrap()
            .iter()
            .find(|mark| mark["kind"] == "hatch")
            .unwrap()["shapes"]
            .clone()
    };
    assert_ne!(hatch(&before), hatch(&after));
    let info = cad(&["read-sketch-plot", PROJECT, "--if-revision", "8"]);
    assert_eq!(info["sheet"]["scale"], 2.0);
    assert_eq!(info["paper_mm"], json!([297.0, 210.0]));
    workspace.workspace_fails(
        "sculpt",
        &["plot-sketch", PROJECT, "bracket.pdf", "--if-revision", "7"],
    );
    assert!(!workspace.0.join("bracket.pdf").exists());
    cad(&["plot-sketch", PROJECT, "bracket.pdf", "--if-revision", "8"]);
    let pdf = fs::read(workspace.0.join("bracket.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(String::from_utf8_lossy(&pdf).contains("(100 mm) Tj"));
    workspace.workspace_fails("sculpt", &["plot-sketch", PROJECT, "bracket.pdf"]);
    assert_eq!(fs::read(workspace.0.join("bracket.pdf")).unwrap(), pdf);
    cad(&["undo", PROJECT, "--if-revision", "8"]);
    assert_eq!(cad(&["inspect", PROJECT])["sketch"], before["sketch"]);
}

#[test]
fn audio_mixer_cli_reads_guards_and_moves_saved_tracks_without_losing_automation() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    audio(&["new", PROJECT]);
    let data = (0..200)
        .flat_map(|_| 16_000_i16.to_le_bytes())
        .collect::<Vec<_>>();
    audio_stdin(
        &workspace,
        &[
            "record-pcm",
            PROJECT,
            "cue",
            "-",
            "--start",
            "20",
            "--sample-rate",
            "48000",
            "--channels",
            "1",
            "--format",
            "s16le",
            "--if-revision",
            "0",
        ],
        &data,
    );
    let default = audio(&["read-mixer", PROJECT, "--if-revision", "1"]);
    assert_eq!(default["saved_tracks"], false);
    assert_eq!(default["tracks"][0]["clips"], json!(["cue"]));
    audio(&[
        "set-mix-track",
        PROJECT,
        "audio:audio-1",
        "--gain-db",
        "-6",
        "--pan",
        "-1",
        "--gain-keys",
        r#"[{"frame":20,"value":-3},{"frame":200,"value":0}]"#,
        "--if-revision",
        "1",
    ]);
    let mixer = audio(&["read-mixer", PROJECT, "--if-revision", "2"]);
    assert_eq!(mixer["saved_tracks"], true);
    assert_eq!(mixer["tracks"][0]["mix"]["gain_keys"][1]["frame"], 200);
    workspace.workspace_fails("audio", &["read-mixer", PROJECT, "--if-revision", "1"]);
    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "audio",
        &[
            "set-mix-track",
            PROJECT,
            "audio:audio-1",
            "--gain-db",
            "0",
            "--if-revision",
            "1",
        ],
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    audio(&[
        "add-track",
        PROJECT,
        "other",
        "--kind",
        "audio",
        "--name",
        "Other",
    ]);
    audio(&["move-to-track", PROJECT, "cue", "other"]);
    let moved = audio(&["read-mixer", PROJECT, "--if-revision", "4"]);
    assert_eq!(moved["tracks"][0]["mix"], mixer["tracks"][0]["mix"]);
    assert_eq!(moved["tracks"][0]["clips"], json!([]));
    assert_eq!(moved["tracks"][1]["clips"], json!(["cue"]));
    audio(&["undo", PROJECT, "--if-revision", "4"]);
    audio(&["bounce", PROJECT, "mixed.wav"]);
    let wav = fs::read(workspace.0.join("mixed.wav")).unwrap();
    let (_, _, samples) = support::decode_pcm16(&wav);
    assert!(samples.chunks_exact(2).all(|frame| frame[1] == 0));
    assert!(samples.chunks_exact(2).skip(20).all(|frame| frame[0] > 0));
}

#[test]
fn closed_output_pipes_report_structured_errors_for_json_and_svg() {
    let workspace = Workspace::new();
    workspace.create_project();
    for args in [&["describe", "export"][..], &["export", PROJECT, "-"]] {
        let (read, write) = std::io::pipe().unwrap();
        drop(read);
        let output = workspace
            .workspace_command("canvas", args)
            .stdout(write)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let report: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert!(
            report["error"]
                .as_str()
                .unwrap()
                .contains("could not write stdout")
        );
    }
}

#[test]
fn canvas_publication_overrides_inherit_siblings_and_proofs_use_physical_page_sizes() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.create_project();
    workspace.create_dot();
    let original = workspace.ok(&["inspect", PROJECT])["layers"][0].clone();
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "100",
        "--height-mm",
        "120",
        "--start-number",
        "10",
        "--if-revision",
        "1",
    ]);
    for (id, name) in [("page-2", "Verso"), ("page-3", "Recto")] {
        canvas(&[
            "add-page", PROJECT, id, "--name", name, "--parent", "parent-a",
        ]);
    }
    let publication = || canvas(&["read-publication", PROJECT]);
    let initial = publication();
    assert_eq!(
        initial["spreads"],
        json!([["page-1"], ["page-2", "page-3"]])
    );
    assert_eq!(initial["pages"][0]["number"], 10);
    assert_eq!(initial["pages"][1]["number"], 11);
    assert_eq!(initial["pages"][0]["resolved_margins"]["left"], 18.0);
    assert_eq!(initial["pages"][1]["resolved_margins"]["left"], 12.0);
    let board = &initial["parents"][0]["board"];
    let x = board["x"].as_f64().unwrap();
    let y = board["y"].as_f64().unwrap();
    let create = |id: &str, x: f64, y: f64, color: &str| {
        workspace.ok(&[
            "create",
            PROJECT,
            "rectangle",
            id,
            "--x",
            &x.to_string(),
            "--y",
            &y.to_string(),
            "--width",
            "14",
            "--height",
            "12",
            "--fill",
            color,
        ])
    };
    create("mark", x + 12.0, y + 10.0, "#aa3333");
    create("sibling", x + 57.0, y + 10.0, "#284f56");
    let svg = |board: &str| {
        let output = workspace
            .workspace_command("canvas", &["export", PROJECT, "-", "--board", board])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(svg("page-1").contains("#aa3333"));
    assert!(svg("page-1").contains("publication-folio-0"));
    assert!(!svg("page-1").contains("id=\"dot\""));

    canvas(&[
        "override-item",
        PROJECT,
        "page-1",
        "mark",
        "--if-revision",
        "6",
    ]);
    let local = publication()["pages"][0]["overrides"][0]["copy"]
        .as_str()
        .unwrap()
        .to_owned();
    workspace.ok(&["set", PROJECT, &local, "--fill", "#22cc33"]);
    workspace.ok(&["set", PROJECT, "mark", "--fill", "#ccaa33"]);
    workspace.ok(&["set", PROJECT, "sibling", "--fill", "#116688"]);
    let one = svg("page-1");
    assert!(one.contains("#22cc33") && one.contains("#116688"));
    assert!(!one.contains("#ccaa33"));
    let two = svg("page-2");
    assert!(two.contains("#ccaa33") && two.contains("#116688"));

    canvas(&["revert-item", PROJECT, "page-1", "mark"]);
    assert!(svg("page-1").contains("#ccaa33"));
    canvas(&["undo", PROJECT]);
    assert!(svg("page-1").contains("#22cc33"));
    canvas(&["redo", PROJECT]);
    assert!(svg("page-1").contains("#ccaa33"));
    canvas(&["detach-page", PROJECT, "page-2"]);
    workspace.ok(&["set", PROJECT, "sibling", "--fill", "#6633aa"]);
    assert!(svg("page-2").contains("#116688"));
    canvas(&["revert-page", PROJECT, "page-2"]);
    assert!(svg("page-2").contains("#6633aa"));

    let page_one_board = publication()["pages"][0]["board"].clone();
    canvas(&["move-page", PROJECT, "page-1", "2"]);
    let moved = publication();
    assert_eq!(moved["spreads"], json!([["page-2"], ["page-1", "page-3"]]));
    assert_eq!(moved["pages"][1]["board"], page_one_board);
    assert_eq!(moved["pages"][1]["number"], 11);
    assert_eq!(moved["pages"][1]["resolved_margins"]["right"], 18.0);
    canvas(&["set-page", PROJECT, "page-1", "--folio", "42"]);
    assert_eq!(publication()["pages"][1]["number"], 42);
    assert_eq!(workspace.ok(&["inspect", PROJECT])["layers"][0], original);

    let path = workspace.0.join(PROJECT);
    let before = fs::read(&path).unwrap();
    workspace.workspace_fails(
        "canvas",
        &["move-page", PROJECT, "page-1", "1", "--if-revision", "1"],
    );
    workspace.workspace_fails("canvas", &["set-board", PROJECT, "page-1", "--width", "10"]);
    workspace.workspace_fails(
        "canvas",
        &["export-proof", PROJECT, "bad.pdf", "--scale", "4"],
    );
    let proof = canvas(&[
        "export-proof",
        PROJECT,
        "proof.pdf",
        "--layout",
        "spreads",
        "--scale",
        "1",
    ]);
    assert_eq!(proof["proof"]["sheets"], 2);
    assert_eq!(proof["proof"]["pages"], 3);
    let bytes = fs::read(workspace.0.join("proof.pdf")).unwrap();
    assert!(bytes.starts_with(b"%PDF-1.7"));
    let proof_text = String::from_utf8_lossy(&bytes);
    assert!(proof_text.contains("/MediaBox [0 0 283.46456693 340.15748031]"));
    assert!(proof_text.contains("/MediaBox [0 0 566.92913386 340.15748031]"));
    let stdout = workspace
        .workspace_command(
            "canvas",
            &[
                "export-proof",
                PROJECT,
                "-",
                "--layout",
                "spreads",
                "--scale",
                "1",
            ],
        )
        .output()
        .unwrap();
    assert_eq!(stdout.stdout, bytes);
    workspace.workspace_fails("canvas", &["export-proof", PROJECT, "proof.pdf"]);
    assert_eq!(fs::read(&path).unwrap(), before);
    canvas(&["set-publication-layout", PROJECT, "--layout", "single"]);
    let single = publication();
    assert_eq!(single["spreads"].as_array().unwrap().len(), 3);
    for page in single["pages"].as_array().unwrap() {
        assert_eq!(page["side"], "single");
        assert_eq!(page["resolved_margins"]["left"], 18.0);
    }
    canvas(&["set-publication-layout", PROJECT, "--layout", "facing"]);
    assert_eq!(publication()["pages"][1]["side"], "left");
}

#[test]
fn canvas_publication_editions_keep_text_order_and_require_loss_consent() {
    use std::io::{Cursor, Read};
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.create_project();
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "101.6",
        "--height-mm",
        "152.4",
    ]);
    canvas(&["add-page", PROJECT, "page-2", "--name", "Second"]);
    canvas(&[
        "add-story",
        PROJECT,
        "intro",
        "--name",
        "Introduction",
        "--text",
        "Harbor & currents\n\nCafé Δ",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "first",
        "--page",
        "page-1",
        "--name",
        "First",
        "--rect-mm",
        "10,10,80,60",
        "--story",
        "intro",
    ]);
    canvas(&[
        "add-story",
        PROJECT,
        "end",
        "--name",
        "End",
        "--text",
        "Second page",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "second",
        "--page",
        "page-2",
        "--name",
        "Second",
        "--rect-mm",
        "10,10,80,60",
        "--story",
        "end",
    ]);
    let saved = fs::read(workspace.0.join(PROJECT)).unwrap();
    canvas(&[
        "export-publication",
        PROJECT,
        "book.epub",
        "--title",
        "Harbor & survey",
        "--language",
        "fr-CA",
    ]);
    canvas(&[
        "export-publication",
        PROJECT,
        "again.epub",
        "--title",
        "Harbor & survey",
        "--language",
        "fr-CA",
    ]);
    let epub = fs::read(workspace.0.join("book.epub")).unwrap();
    assert_eq!(fs::read(workspace.0.join("again.epub")).unwrap(), epub);
    let mut archive = zip::ZipArchive::new(Cursor::new(epub)).unwrap();
    let mut mime = String::new();
    let mut member = archive.by_index(0).unwrap();
    assert_eq!(member.name().unwrap(), "mimetype");
    assert_eq!(member.compression(), zip::CompressionMethod::Stored);
    member.read_to_string(&mut mime).unwrap();
    drop(member);
    assert_eq!(mime, "application/epub+zip");
    let mut xhtml = String::new();
    archive
        .by_name("EPUB/book.xhtml")
        .unwrap()
        .read_to_string(&mut xhtml)
        .unwrap();
    assert!(xhtml.contains("Harbor &amp; currents"));
    assert!(xhtml.contains("<p>&#160;</p>"));
    assert!(xhtml.find("Café Δ").unwrap() < xhtml.find("Second page").unwrap());
    canvas(&[
        "export-publication",
        PROJECT,
        "fixed.epub",
        "--format",
        "fixed-epub",
        "--pages",
        "2,2",
    ]);
    let archive = fs::read(workspace.0.join("fixed.epub")).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    assert!(archive.by_name("EPUB/page-2.png").is_ok());
    assert!(archive.by_name("EPUB/page-1.png").is_err());
    let report = canvas(&[
        "inspect-publication-export",
        PROJECT,
        "--format",
        "pptx",
        "--pages",
        "2,1,2",
    ]);
    assert_eq!(report["report"]["pages"], json!([2, 1]));
    assert_eq!(report["report"]["losses"], json!([]));
    canvas(&["export-publication", PROJECT, "editable.pptx"]);
    let deck = fs::read(workspace.0.join("editable.pptx")).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(deck)).unwrap();
    let mut slide = String::new();
    archive
        .by_name("ppt/slides/slide1.xml")
        .unwrap()
        .read_to_string(&mut slide)
        .unwrap();
    assert!(slide.contains("txBox=\"1\""));
    assert!(slide.contains("Harbor &amp; currents"));
    assert!(slide.contains("Café Δ"));
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), saved);
    canvas(&[
        "add-story",
        PROJECT,
        "overset",
        "--name",
        "Unplaced",
        "--text",
        "Still present in reflow",
    ]);
    workspace.workspace_fails(
        "canvas",
        &["export-publication", PROJECT, "unapproved.pptx"],
    );
    assert!(!workspace.0.join("unapproved.pptx").exists());
    canvas(&[
        "export-publication",
        PROJECT,
        "approved.pptx",
        "--allow-loss",
        "true",
    ]);
    canvas(&["export-publication", PROJECT, "includes-unplaced.epub"]);
    let epub = fs::read(workspace.0.join("includes-unplaced.epub")).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(epub)).unwrap();
    let mut text = String::new();
    archive
        .by_name("EPUB/book.xhtml")
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert!(text.contains("Still present in reflow"));
}

#[test]
fn canvas_publication_press_preserves_print_geometry_and_embeds_the_supplied_profile() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.create_project();
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "101.6",
        "--height-mm",
        "152.4",
    ]);
    let profile = include_bytes!("support/publication-press.icc");
    fs::write(workspace.0.join("fixture.icc"), profile).unwrap();
    fs::write(workspace.0.join("invalid.icc"), b"bad profile").unwrap();
    let report = canvas(&[
        "inspect-press-pdf",
        PROJECT,
        "--profile",
        "fixture.icc",
        "--bleed-mm",
        "3.175",
        "--crop-marks",
        "true",
        "--scale",
        "1",
    ]);
    let reported = &report["report"];
    assert_eq!(reported["output_color"], "CMYK");
    assert_eq!(reported["max_ink_percent"], Value::Null);
    let trim = reported["trim_box_pt"].as_array().unwrap();
    for (observed, expected) in trim.iter().zip([33.0, 33.0, 321.0, 465.0]) {
        assert!((observed.as_f64().unwrap() - expected).abs() < 1e-6);
    }
    let original = fs::read(workspace.0.join(PROJECT)).unwrap();
    let result = canvas(&[
        "export-press-pdf",
        PROJECT,
        "press.pdf",
        "--profile",
        "fixture.icc",
        "--bleed-mm",
        "3.175",
        "--crop-marks",
        "true",
        "--scale",
        "1",
        "--if-revision",
        "1",
    ]);
    assert!(result["report"]["max_ink_percent"].is_number());
    let pdf = fs::read(workspace.0.join("press.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF-1.6"));
    assert!(pdf.windows(profile.len()).any(|bytes| bytes == profile));
    let bodies = String::from_utf8_lossy(&pdf);
    assert!(bodies.contains("/ColorSpace /DeviceCMYK"));
    assert!(bodies.contains("/GTS_PDFXVersion (PDF/X-4)"));
    assert!(bodies.contains("/TrimBox [33.00000000 33.00000000 321.00000000 465.00000000]"));
    assert!(bodies.contains("0 0 0 1 K"));
    for (output, profile, tail) in [
        ("invalid.pdf", "invalid.icc", vec![]),
        (
            "missing-bleed.pdf",
            "fixture.icc",
            vec!["--bleed-marks", "true"],
        ),
        ("stale.pdf", "fixture.icc", vec!["--if-revision", "0"]),
    ] {
        let mut args = vec!["export-press-pdf", PROJECT, output, "--profile", profile];
        args.extend(tail);
        workspace.workspace_fails("canvas", &args);
        assert!(!workspace.0.join(output).exists());
    }
    workspace.workspace_fails(
        "canvas",
        &[
            "export-press-pdf",
            PROJECT,
            "press.pdf",
            "--profile",
            "fixture.icc",
        ],
    );
    assert_eq!(fs::read(workspace.0.join("press.pdf")).unwrap(), pdf);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), original);
    canvas(&["export-proof", PROJECT, "rgb.pdf", "--scale", "1"]);
    assert!(
        fs::read(workspace.0.join("rgb.pdf"))
            .unwrap()
            .starts_with(b"%PDF-1.7")
    );
}

#[test]
fn canvas_publication_commands_are_verb_first_and_discoverable() {
    let workspace = Workspace::new();
    let help = workspace.workspace_ok("canvas", &["help"]);
    let verbs = [
        "start-publication",
        "read-publication",
        "set-publication-layout",
        "add-parent",
        "set-parent",
        "add-page",
        "set-page",
        "move-page",
        "remove-page",
        "override-item",
        "revert-item",
        "detach-page",
        "revert-page",
        "export-proof",
    ];
    for verb in verbs {
        let description = workspace.workspace_ok("canvas", &["describe", verb]);
        assert_eq!(description["verb"], verb);
        assert_eq!(help["commands"][verb], description["syntax"]);
        assert_eq!(description["arguments"][0]["name"], "file");
        assert!(
            description["options"]
                .as_array()
                .unwrap()
                .iter()
                .any(|field| field["name"] == "--if-revision")
        );
        assert!(
            description["examples"][0]
                .as_str()
                .unwrap()
                .starts_with(&format!("liris canvas {verb} document.json"))
        );
        assert_eq!(
            description,
            workspace.workspace_ok("canvas", &[verb, "--help"])
        );
    }
    assert!(help["commands"].get("publication").is_none());
    workspace.workspace_fails("canvas", &["describe", "publication"]);
}

#[test]
fn video_captions_cli_import_export_title_discovery_and_guards() {
    let ws = Workspace::new();
    let run = |args: &[&str]| ws.workspace_ok("video", args);
    run(&["new", PROJECT, "--width", "320", "--height", "180"]);
    run(&[
        "set-timeline",
        PROJECT,
        "--fps",
        "24",
        "--frames",
        "80",
        "--if-revision",
        "0",
    ]);
    let desc = run(&["describe", "import-captions"]);
    assert_eq!(desc["arguments"][1]["name"], "track");
    assert!(
        desc["captions"]["timing"]
            .as_str()
            .unwrap()
            .contains("end-exclusive")
    );
    let desc = run(&["describe", "render"]);
    assert!(
        desc["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|option| option["name"] == "--burn-captions")
    );
    fs::write(ws.0.join("captions.vtt"), "WEBVTT\n\nNOTE original field cue\n\naltitude\n00:00.125 --> 00:00.500\nCrête &amp; neige\nSecond line\n").unwrap();
    let args = [
        "import-captions",
        PROJECT,
        "fr",
        "captions.vtt",
        "--name",
        "Français",
        "--language",
        "fr",
        "--if-revision",
        "1",
    ];
    assert_eq!(run(&args)["revision"], 2);
    ws.workspace_fails("video", &args);
    ws.workspace_fails("video", &["read-captions", PROJECT, "--if-revision", "1"]);
    let state = run(&["read-captions", PROJECT, "--if-revision", "2"]);
    assert_eq!(state["tracks"][0]["cues"][0]["start"], 3);
    assert_eq!(state["tracks"][0]["cues"][0]["end"], 12);
    run(&[
        "export-captions",
        PROJECT,
        "fr",
        "translated.srt",
        "--if-revision",
        "2",
    ]);
    assert_eq!(
        fs::read_to_string(ws.0.join("translated.srt")).unwrap(),
        "1\n00:00:00,125 --> 00:00:00,500\nCrête &amp; neige\nSecond line\n\n"
    );
    ws.workspace_fails(
        "video",
        &[
            "export-captions",
            PROJECT,
            "fr",
            "translated.srt",
            "--if-revision",
            "2",
        ],
    );
    run(&[
        "add-title",
        PROJECT,
        "intro",
        "The ridgeline",
        "--start",
        "0",
        "--end",
        "3",
        "--x",
        "22",
        "--y",
        "16",
        "--size",
        "24",
        "--if-revision",
        "2",
    ]);
    run(&[
        "set-text",
        PROJECT,
        "intro",
        "--text",
        "Above the ridgeline",
        "--if-revision",
        "3",
    ]);
    run(&[
        "render",
        PROJECT,
        "quiet.png",
        "--frame",
        "4",
        "--if-revision",
        "4",
    ]);
    run(&[
        "render",
        PROJECT,
        "burned.png",
        "--frame",
        "4",
        "--burn-captions",
        "fr",
        "--if-revision",
        "4",
    ]);
    assert_ne!(
        fs::read(ws.0.join("quiet.png")).unwrap(),
        fs::read(ws.0.join("burned.png")).unwrap()
    );
    run(&[
        "render",
        PROJECT,
        "burned.mov",
        "--from",
        "2",
        "--to",
        "4",
        "--burn-captions",
        "fr",
        "--if-revision",
        "4",
    ]);
    run(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(
        run(&["inspect", PROJECT])["layers"][0]["typography"]["text"],
        "The ridgeline"
    );
}

#[test]
fn sculpt_dxf_preflights_attaches_and_undoes_inch_model_geometry() {
    let workspace = Workspace::new();
    let cad = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    let fixture = [
        "0",
        "SECTION",
        "2",
        "HEADER",
        "9",
        "$ACADVER",
        "1",
        "AC1021",
        "9",
        "$INSUNITS",
        "70",
        "1",
        "0",
        "ENDSEC",
        "0",
        "SECTION",
        "2",
        "ENTITIES",
        "0",
        "LINE",
        "5",
        "A0",
        "8",
        "Plate",
        "10",
        "0",
        "20",
        "0",
        "11",
        "4",
        "21",
        "0",
        "0",
        "CIRCLE",
        "5",
        "A1",
        "8",
        "Plate",
        "10",
        "3.25",
        "20",
        "1",
        "40",
        "0.125",
        "0",
        "ENDSEC",
        "0",
        "EOF",
        "",
    ]
    .join("\n");
    fs::write(workspace.0.join("drawing.dxf"), fixture).unwrap();
    let info = cad(&["read-dxf", "drawing.dxf"]);
    assert_eq!(info["unit"], "in");
    assert_eq!(info["entities"], 2);
    assert!(!workspace.0.join(PROJECT).exists());
    workspace.create_project();
    workspace.workspace_fails("sculpt", &["import-dxf", PROJECT, "drawing.dxf"]);
    workspace.workspace_fails(
        "sculpt",
        &["import-dxf", PROJECT, "drawing.dxf", "--if-revision", "1"],
    );
    assert_eq!(
        cad(&["import-dxf", PROJECT, "drawing.dxf", "--if-revision", "0"])["revision"],
        1
    );
    let sketch = cad(&["read-sketch", PROJECT, "--if-revision", "1"]);
    assert_eq!(sketch["resolved"][0]["geometry"]["to"], json!([101.6, 0.0]));
    assert_eq!(sketch["resolved"][1]["geometry"]["radius"], 3.175);
    let output = cad(&["export-dxf", PROJECT, "export.dxf", "--if-revision", "1"]);
    assert_eq!(output["revision"], 1);
    workspace.workspace_fails("sculpt", &["export-dxf", PROJECT, "export.dxf"]);
    assert_eq!(cad(&["read-dxf", "export.dxf"])["entities"], 2);
    workspace.workspace_fails(
        "sculpt",
        &["import-dxf", PROJECT, "drawing.dxf", "--if-revision", "1"],
    );
    cad(&["undo", PROJECT, "--if-revision", "1"]);
    assert!(cad(&["inspect", PROJECT]).get("sketch").is_none());
    cad(&["redo", PROJECT, "--if-revision", "2"]);
    assert_eq!(
        cad(&["read-sketch", PROJECT])["resolved"],
        sketch["resolved"]
    );
}

#[test]
fn canvas_story_threads_reflow_and_preserve_exact_overset_manuscripts() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.create_project();
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "100",
        "--height-mm",
        "120",
    ]);
    canvas(&[
        "add-page",
        PROJECT,
        "page-2",
        "--name",
        "Continuation",
        "--parent",
        "parent-a",
    ]);
    let words = "One bright morning a sailor followed a river between fields.         Café readers found a quiet bench. Ελληνικά γράμματα εδώ.         This final line arrives at the second page. ";
    let manuscript = format!("{words}\n\n{}", " ".repeat(15));
    fs::write(workspace.0.join("manuscript.txt"), &manuscript).unwrap();
    canvas(&[
        "add-story-style",
        PROJECT,
        "feature",
        "--name",
        "Feature",
        "--font",
        "bundled",
        "--size",
        "14",
        "--leading",
        "1.4",
        "--fill",
        "#a04036",
    ]);
    canvas(&[
        "add-story",
        PROJECT,
        "article",
        "--name",
        "Article",
        "--style",
        "feature",
        "--text-file",
        "manuscript.txt",
    ]);
    let read = || canvas(&["read-stories", PROJECT]);
    assert_eq!(read()["stories"][0]["overset"]["text"], manuscript);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "opening",
        "--name",
        "Opening",
        "--page",
        "page-1",
        "--rect-mm",
        "12,15,36,13,1",
        "--story",
        "article",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "continuation",
        "--name",
        "Continuation",
        "--page",
        "page-2",
        "--rect-mm",
        "10,12,85,95,2",
    ]);
    let before = read();
    assert_eq!(before["stories"][0]["frames"], json!(["opening"]));
    let start = before["stories"][0]["overset"]["start"].as_u64().unwrap() as usize;
    let tail: String = manuscript.chars().skip(start).collect();
    assert_eq!(before["stories"][0]["overset"]["text"], tail);
    assert!(start > 0 && !tail.is_empty());
    workspace.workspace_fails(
        "canvas",
        &["export-proof", PROJECT, "blocked.pdf", "--scale", "1"],
    );
    assert!(!workspace.0.join("blocked.pdf").exists());
    let acknowledged = canvas(&[
        "export-proof",
        PROJECT,
        "allowed.pdf",
        "--scale",
        "1",
        "--allow-overset",
        "true",
    ]);
    assert_eq!(
        acknowledged["proof"]["overset_characters"],
        tail.chars().count()
    );
    canvas(&[
        "link-story-frame",
        PROJECT,
        "opening",
        "continuation",
        "--if-revision",
        "6",
    ]);
    let composed = read();
    assert_eq!(composed["stories"][0]["text"], manuscript);
    assert_eq!(composed["stories"][0]["overset"]["characters"], 0);
    assert_eq!(
        composed["frames"][0]["range"]["end"],
        composed["frames"][1]["range"]["start"]
    );
    let reassembled = format!(
        "{}{}",
        composed["frames"][0]["visible_text"].as_str().unwrap(),
        composed["frames"][1]["visible_text"].as_str().unwrap()
    );
    assert_eq!(reassembled, manuscript);
    let svg = || {
        let output = workspace
            .workspace_command("canvas", &["export", PROJECT, "-", "--board", "page-2"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(svg().contains("publication-story-line-"));
    assert!(svg().contains("#a04036"));
    canvas(&[
        "set-story-style",
        PROJECT,
        "feature",
        "--fill",
        "#16754b",
        "--align",
        "center",
    ]);
    assert!(svg().contains("#16754b"));
    canvas(&["export-proof", PROJECT, "complete.pdf", "--scale", "1"]);
    assert!(
        fs::read(workspace.0.join("complete.pdf"))
            .unwrap()
            .starts_with(b"%PDF-")
    );
    workspace.workspace_fails("canvas", &["remove-page", PROJECT, "page-2"]);
    canvas(&["move-story-frame", PROJECT, "continuation", "1"]);
    assert_eq!(read()["frames"][1]["range"]["start"], 0);
    canvas(&["unlink-story-frame", PROJECT, "continuation"]);
    let unlinked = read();
    assert_eq!(unlinked["stories"][0]["text"], manuscript);
    assert_eq!(unlinked["stories"][0]["overset"]["text"], tail);
    assert!(unlinked["frames"][1].get("story").is_none());
    canvas(&["undo", PROJECT]);
    assert_eq!(read()["stories"][0]["overset"]["characters"], 0);
    canvas(&["redo", PROJECT]);
    assert_eq!(read()["stories"][0]["overset"]["text"], tail);
    canvas(&["remove-story-frame", PROJECT, "continuation"]);
    canvas(&["remove-page", PROJECT, "page-2"]);
    assert_eq!(read()["stories"][0]["text"], manuscript);
}

#[test]
fn canvas_story_reports_whitespace_overset_and_oversized_words_without_truncation() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.create_project();
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "100",
        "--height-mm",
        "120",
    ]);
    canvas(&[
        "add-story",
        PROJECT,
        "story",
        "--name",
        "Story",
        "--text",
        "\n\t   \n",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "tiny",
        "--name",
        "Tiny",
        "--page",
        "page-1",
        "--rect-mm",
        "2,2,15,1",
        "--story",
        "story",
    ]);
    let state = canvas(&["read-stories", PROJECT]);
    assert_eq!(state["stories"][0]["overset"]["text"], "\n\t   \n");
    assert_eq!(state["stories"][0]["overset"]["characters"], 6);
    canvas(&["set-story-frame", PROJECT, "tiny", "--rect-mm", "2,2,5,12"]);
    let word = "EnormousUnbrokenWordé";
    canvas(&["set-story", PROJECT, "story", "--text", word]);
    let state = canvas(&["read-stories", PROJECT]);
    assert_eq!(state["stories"][0]["overset"]["reason"], "word_too_wide");
    assert_eq!(state["stories"][0]["overset"]["text"], word);
    canvas(&["set-story-frame", PROJECT, "tiny", "--rect-mm", "2,2,90,30"]);
    assert_eq!(
        canvas(&["read-stories", PROJECT])["stories"][0]["overset"]["characters"],
        0
    );

    let commands = canvas(&["help"]);
    for verb in [
        "add-story",
        "read-stories",
        "add-story-style",
        "set-story-style",
        "add-story-frame",
        "link-story-frame",
        "unlink-story-frame",
        "move-story-frame",
    ] {
        let spec = canvas(&["describe", verb]);
        assert_eq!(spec["verb"], verb);
        assert_eq!(commands["commands"][verb], spec["syntax"]);
        assert!(
            spec["examples"][0]
                .as_str()
                .unwrap()
                .starts_with(&format!("liris canvas {verb} "))
        );
    }
}

#[test]
fn canvas_story_style_retains_an_embedded_face_and_preserves_missing_glyph_text() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.create_project();
    fs::write(workspace.0.join("face.ttf"), support::synthetic_ttf()).unwrap();
    let font = canvas(&["inspect-font", "face.ttf"]);
    let face = font["id"].as_str().unwrap();
    canvas(&[
        "add-font-collection",
        PROJECT,
        "fixture",
        "--name",
        "Fixture",
    ]);
    canvas(&["add-font", PROJECT, "fixture", "--font-file", "face.ttf"]);
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "100",
        "--height-mm",
        "120",
    ]);
    canvas(&[
        "add-story-style",
        PROJECT,
        "title",
        "--name",
        "Title",
        "--font",
        face,
    ]);
    canvas(&[
        "add-story",
        PROJECT,
        "sequence",
        "--name",
        "Sequence",
        "--style",
        "title",
        "--text",
        "AΩ",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "frame",
        "--name",
        "Frame",
        "--page",
        "page-1",
        "--rect-mm",
        "10,10,40,20",
        "--story",
        "sequence",
    ]);
    canvas(&["remove-font", PROJECT, "fixture", face]);
    let state = canvas(&["read-stories", PROJECT]);
    assert_eq!(state["styles"][1]["font"], face);
    assert_eq!(state["stories"][0]["overset"]["reason"], "missing_glyph");
    assert_eq!(state["stories"][0]["overset"]["text"], "AΩ");
    let result = workspace
        .workspace_command("canvas", &["render", PROJECT, "-", "--board", "page-1"])
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(&result.stdout[..8], b"\x89PNG\r\n\x1a\n");
    assert!(String::from_utf8_lossy(&result.stderr).contains("overset_characters"));
    canvas(&["set-story", PROJECT, "sequence", "--text", "AB"]);
    assert_eq!(
        canvas(&["read-stories", PROJECT])["overset"]["characters"],
        0
    );
    let output = workspace
        .workspace_command("canvas", &["export", PROJECT, "-", "--board", "page-1"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("publication-story-line"));
}

#[test]
fn draw_and_video_symbols_reuse_guarded_scopes_and_export_deterministic_frames() {
    let ws = Workspace::new();
    ws.ok(&["new", PROJECT, "--width", "96", "--height", "48"]);
    ws.ok(&[
        "set-timeline",
        PROJECT,
        "--fps",
        "12",
        "--frames",
        "8",
        "--if-revision",
        "0",
    ]);
    assert_eq!(
        ws.ok(&["describe", "edit-symbol"])["arguments"][2]["type"],
        "scoped-edit-array-or-stdin"
    );
    ws.ok(&[
        "add-symbol",
        PROJECT,
        "flag",
        "--name",
        "Flag",
        "--width",
        "20",
        "--height",
        "20",
        "--frames",
        "3",
        "--if-revision",
        "1",
    ]);
    let changes = r##"[{"op":"create","kind":"rectangle","id":"object","x":1,"y":2,"width":4,"height":8,"fill":"#ed472c"},{"op":"set_key","id":"object","frame":0,"x":1},{"op":"set_key","id":"object","frame":2,"x":12}]"##;
    ws.ok(&[
        "edit-symbol",
        PROJECT,
        "flag",
        changes,
        "--if-revision",
        "2",
    ]);
    ws.fails(&[
        "edit-symbol",
        PROJECT,
        "flag",
        changes,
        "--if-revision",
        "2",
    ]);
    ws.workspace_ok(
        "video",
        &[
            "place-symbol",
            PROJECT,
            "a",
            "flag",
            "--x",
            "12",
            "--y",
            "8",
            "--offset",
            "2",
            "--playback",
            "once",
            "--if-revision",
            "3",
        ],
    );
    ws.ok(&[
        "place-symbol",
        PROJECT,
        "b",
        "flag",
        "--x",
        "46",
        "--y",
        "8",
        "--if-revision",
        "4",
    ]);
    ws.fails(&["read-symbols", PROJECT, "--if-revision", "4"]);
    assert_eq!(
        ws.ok(&["read-symbols", PROJECT, "--if-revision", "5"])["symbols"][0]["uses"],
        2
    );
    assert_eq!(
        ws.workspace_ok(
            "video",
            &["read-symbol", PROJECT, "flag", "--if-revision", "5"]
        )["layers"][0]["keyframes"][1]["x"],
        12.0
    );
    let frame = ws.ok(&["sample", PROJECT, "--frame", "2", "--if-revision", "5"]);
    assert_eq!(frame["layers"][0]["symbol_frame"], 2);
    assert_eq!(frame["layers"][1]["symbol_frame"], 2);
    ws.ok(&[
        "render",
        PROJECT,
        "draw.png",
        "--frame",
        "2",
        "--if-revision",
        "5",
    ]);
    ws.workspace_ok(
        "video",
        &[
            "render",
            PROJECT,
            "video.png",
            "--frame",
            "2",
            "--if-revision",
            "5",
        ],
    );
    assert_eq!(
        fs::read(ws.0.join("draw.png")).unwrap(),
        fs::read(ws.0.join("video.png")).unwrap()
    );
    ws.ok(&[
        "render",
        PROJECT,
        "animated.png",
        "--format",
        "apng",
        "--from",
        "0",
        "--to",
        "4",
        "--if-revision",
        "5",
    ]);
    let bytes = fs::read(ws.0.join("animated.png")).unwrap();
    assert!(bytes.windows(4).any(|bytes| bytes == b"acTL"));
    ws.ok(&[
        "render-symbol",
        PROJECT,
        "flag",
        "symbol.svg",
        "--frame",
        "2",
        "--if-revision",
        "5",
    ]);
    assert!(
        fs::read_to_string(ws.0.join("symbol.svg"))
            .unwrap()
            .contains("#ed472c")
    );
    ws.fails(&[
        "render-symbol",
        PROJECT,
        "flag",
        "symbol.svg",
        "--frame",
        "2",
        "--if-revision",
        "5",
    ]);
    ws.ok(&["undo", PROJECT, "--if-revision", "5"]);
    assert_eq!(
        ws.ok(&["read-symbols", PROJECT, "--if-revision", "6"])["symbols"][0]["uses"],
        1
    );
    ws.workspace_ok("video", &["redo", PROJECT, "--if-revision", "6"]);
    assert_eq!(
        ws.ok(&["read-symbols", PROJECT, "--if-revision", "7"])["symbols"][0]["uses"],
        2
    );
}

#[test]
fn draw_symbols_render_alongside_video_titles_and_smart_artwork_without_changing_either() {
    let ws = Workspace::new();
    let photo = |args: &[&str]| ws.workspace_ok("photo", args);
    let video = |args: &[&str]| ws.workspace_ok("video", args);
    photo(&[
        "new",
        "source.json",
        "--width",
        "8",
        "--height",
        "8",
        "--background",
        "#347aba",
    ]);
    photo(&["export", "source.json", "source.ora"]);
    ws.ok(&["new", PROJECT, "--width", "96", "--height", "64"]);
    photo(&[
        "place-smart",
        PROJECT,
        "badge",
        "source.ora",
        "--x",
        "6",
        "--y",
        "7",
    ]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "6"]);
    video(&[
        "add-title",
        PROJECT,
        "title",
        "Alpine",
        "--start",
        "0",
        "--end",
        "6",
        "--x",
        "18",
        "--y",
        "4",
        "--size",
        "14",
    ]);
    ws.ok(&[
        "add-symbol",
        PROJECT,
        "mark",
        "--name",
        "Mark",
        "--width",
        "20",
        "--height",
        "20",
        "--frames",
        "3",
    ]);
    ws.ok(&["edit-symbol",PROJECT,"mark",r##"[{"op":"create","kind":"rectangle","id":"face","x":0,"y":0,"width":16,"height":14,"fill":"#e23c28"},{"op":"set_key","id":"face","frame":0,"x":0},{"op":"set_key","id":"face","frame":2,"x":6}]"##]);
    ws.ok(&[
        "place-symbol",
        PROJECT,
        "stamp",
        "mark",
        "--x",
        "55",
        "--y",
        "34",
    ]);
    let saved = fs::read(ws.0.join(PROJECT)).unwrap();
    for suffix in ["a", "b"] {
        let png = format!("{suffix}.png");
        let mov = format!("{suffix}.mov");
        video(&[
            "render",
            PROJECT,
            &png,
            "--frame",
            "2",
            "--if-revision",
            "6",
        ]);
        video(&[
            "render",
            PROJECT,
            &mov,
            "--audio",
            "none",
            "--if-revision",
            "6",
        ]);
    }
    for extension in ["png", "mov"] {
        assert_eq!(
            fs::read(ws.0.join(format!("a.{extension}"))).unwrap(),
            fs::read(ws.0.join(format!("b.{extension}"))).unwrap()
        );
    }
    assert_eq!(fs::read(ws.0.join(PROJECT)).unwrap(), saved);
    let surface = video(&["sample", PROJECT, "--frame", "2"]);
    assert!(surface["layers"][0]["raster"]["smart"].is_object());
    assert_eq!(surface["layers"][1]["typography"]["text"], "Alpine");
    assert_eq!(surface["layers"][2]["symbol_frame"], 2);
    ws.workspace_fails("draw", &["export", PROJECT, "unsupported.svg"]);
}

#[test]
fn sculpt_material_cli_applies_native_maps_as_one_undoable_guarded_edit() {
    let workspace = Workspace::new();
    let sculpt = |arguments: &[&str]| workspace.workspace_ok("sculpt", arguments);
    let mesh = b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl plate\nf 1/1 2/2 3/3 4/4\n";
    fs::write(workspace.0.join("plate.obj"), mesh).unwrap();
    sculpt(&["import", PROJECT, "plate.obj"]);
    sculpt(&[
        "init-material",
        PROJECT,
        "--preset",
        "slate",
        "--seed",
        "55",
        "--if-revision",
        "0",
    ]);
    let node = sculpt(&["read-material", PROJECT, "--if-revision", "1"]);
    assert_eq!(node["seed"], 55);
    sculpt(&[
        "export-material-map",
        PROJECT,
        "roughness",
        "rough.png",
        "--width",
        "64",
        "--height",
        "64",
        "--depth",
        "16",
    ]);
    workspace.workspace_fails(
        "sculpt",
        &[
            "apply-material",
            PROJECT,
            "plate",
            "1001",
            "--size",
            "64",
            "--if-revision",
            "0",
        ],
    );
    let baked = sculpt(&[
        "apply-material",
        PROJECT,
        "plate",
        "1001",
        "--size",
        "64",
        "--if-revision",
        "1",
    ]);
    assert_eq!(baked["revision"], 2);
    let inspect = sculpt(&["inspect", PROJECT]);
    assert_eq!(inspect["sculpt"]["textures"][0]["material"], "plate");
    assert_eq!(inspect["sculpt"]["mesh_maps"][0]["map"], "normal");
    workspace.workspace_fails(
        "sculpt",
        &[
            "apply-material",
            PROJECT,
            "plate",
            "1001",
            "--size",
            "64",
            "--if-revision",
            "2",
        ],
    );
    sculpt(&["undo", PROJECT, "--if-revision", "2"]);
    let undone = sculpt(&["inspect", PROJECT]);
    assert_eq!(undone["material_graph"]["seed"], 55);
    assert!(
        undone["sculpt"]
            .get("textures")
            .is_none_or(|maps| maps.as_array().unwrap().is_empty())
    );
    sculpt(&["redo", PROJECT, "--if-revision", "3"]);
    assert_eq!(
        sculpt(&["inspect", PROJECT])["sculpt"]["textures"][0]["material"],
        "plate"
    );
    sculpt(&[
        "add-texture-layer",
        PROJECT,
        "--material",
        "plate",
        "--tile",
        "1001",
        "--layer",
        "ink",
        "--if-revision",
        "4",
    ]);
    let painted = sculpt(&["inspect", PROJECT]);
    let before = &painted["sculpt"];
    assert_eq!(before["textures"][0]["layers"].as_array().unwrap().len(), 2);
    for flags in [["false", "5"], ["true", "4"]] {
        workspace.workspace_fails(
            "sculpt",
            &[
                "apply-material",
                PROJECT,
                "plate",
                "1001",
                "--size",
                "128",
                "--replace",
                flags[0],
                "--if-revision",
                flags[1],
            ],
        );
        assert_eq!(sculpt(&["inspect", PROJECT]), painted);
    }
    sculpt(&[
        "apply-material",
        PROJECT,
        "plate",
        "1001",
        "--size",
        "128",
        "--replace",
        "true",
        "--if-revision",
        "5",
    ]);
    let after = sculpt(&["inspect", PROJECT]);
    assert_eq!(after["revision"], 6);
    assert_eq!(
        after["sculpt"]["textures"][0]["layers"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(after["sculpt"]["textures"][0]["width"], 128);
    assert_eq!(after["sculpt"]["mesh_maps"][0]["width"], 128);
    sculpt(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(&sculpt(&["inspect", PROJECT])["sculpt"], before);
}

#[test]
fn canvas_idml_exchange_is_editable_and_guarded() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let rejects = |args: &[&str]| workspace.workspace_fails("canvas", args);
    fs::write(
        workspace.0.join("in.idml"),
        support::idml::fixture(false, false),
    )
    .unwrap();
    let report = canvas(&["inspect-idml", "in.idml"]);
    assert_eq!(report["warnings"], json!([]));
    assert_eq!(report["pages"], 3);
    assert_eq!(report["parents"], 1);
    assert_eq!(report["artwork"], 1);
    assert_eq!(report["frames"], 2);
    let help = canvas(&["help"]);
    for verb in [
        "inspect-idml",
        "import-idml",
        "place-idml",
        "inspect-idml-export",
        "export-idml",
    ] {
        let description = canvas(&["describe", verb]);
        assert_eq!(help["commands"][verb], description["syntax"]);
        assert_eq!(description, canvas(&[verb, "--help"]));
    }
    canvas(&["import-idml", PROJECT, "in.idml"]);
    let publication = canvas(&["read-publication", PROJECT]);
    assert_eq!(
        publication["spreads"],
        json!([["page-1"], ["page-2", "page-3"]])
    );
    assert_eq!(publication["start_number"], 9);
    assert_eq!(publication["pages"][2]["name"], "Right");
    assert!(
        publication["pages"][0]["resolved_margins"]["left"]
            .as_f64()
            .unwrap()
            < publication["pages"][1]["resolved_margins"]["left"]
                .as_f64()
                .unwrap()
    );
    let layout = canvas(&["read-stories", PROJECT]);
    assert_eq!(layout["stories"][0]["text"], support::idml::TEXT);
    assert_eq!(
        layout["stories"][0]["frames"],
        json!(["idml-frame-1", "idml-frame-2"])
    );
    assert_eq!(layout["frames"][1]["page"], "page-2");
    assert!(
        (layout["frames"][0]["rect"]["x_mm"].as_f64().unwrap() - 20.0 * 25.4 / 72.0).abs() < 1e-8
    );
    assert!(
        layout["styles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|style| style["name"] == "Tide Body" && style["align"] == "center")
    );
    let original = fs::read(workspace.0.join(PROJECT)).unwrap();
    rejects(&["import-idml", PROJECT, "in.idml"]);
    rejects(&["export-idml", PROJECT, "out.idml", "--if-revision", "1"]);
    assert!(!workspace.0.join("out.idml").exists());
    canvas(&["export-idml", PROJECT, "out.idml", "--if-revision", "0"]);
    let outgoing = fs::read(workspace.0.join("out.idml")).unwrap();
    rejects(&["export-idml", PROJECT, "out.idml"]);
    assert_eq!(outgoing, fs::read(workspace.0.join("out.idml")).unwrap());
    assert_eq!(original, fs::read(workspace.0.join(PROJECT)).unwrap());

    workspace.ok(&["new", "existing.json", "--width", "64", "--height", "32"]);
    workspace.ok(&[
        "create",
        "existing.json",
        "rectangle",
        "idml-art-1",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "5",
        "--height",
        "5",
    ]);
    rejects(&[
        "place-idml",
        "existing.json",
        "out.idml",
        "--if-revision",
        "0",
    ]);
    let mut place = workspace
        .workspace_command(
            "canvas",
            &["place-idml", "existing.json", "-", "--if-revision", "1"],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    place.stdin.take().unwrap().write_all(&outgoing).unwrap();
    let placed = place.wait_with_output().unwrap();
    assert!(
        placed.status.success(),
        "{}",
        String::from_utf8_lossy(&placed.stderr)
    );
    let reopened = canvas(&["read-stories", "existing.json"]);
    assert_eq!(layout["stories"][0]["text"], reopened["stories"][0]["text"]);
    assert_eq!(
        layout["styles"].as_array().unwrap().len(),
        reopened["styles"].as_array().unwrap().len()
    );
    canvas(&["undo", "existing.json", "--if-revision", "2"]);
    assert!(workspace.ok(&["inspect", "existing.json"])["publication"].is_null());
    canvas(&["redo", "existing.json", "--if-revision", "3"]);
    assert_eq!(
        canvas(&["read-stories", "existing.json"])["stories"][0]["text"],
        support::idml::TEXT
    );
}

#[test]
fn canvas_idml_preserves_named_styles_in_mixed_stories_and_reviews_inline_loss() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let fails = |args: &[&str]| workspace.workspace_fails("canvas", args);
    fs::write(
        workspace.0.join("styled.indd"),
        support::idml::paragraph_fixture(false),
    )
    .unwrap();
    let report = canvas(&["inspect-idml", "styled.indd"]);
    assert_eq!(report["styled_paragraphs"], 2);
    assert_eq!(report["warnings"], json!([]));
    canvas(&["import-idml", PROJECT, "styled.indd"]);
    let first = canvas(&["read-stories", PROJECT]);
    let story = &first["stories"][0];
    assert_eq!(story["text"], support::idml::TEXT);
    let heading = first["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|style| style["name"] == "Harbor Heading")
        .unwrap();
    assert_eq!(heading["align"], "right");
    assert_eq!(
        story["paragraph_styles"],
        json!({"2": heading["id"], "3": heading["id"]})
    );
    let id = story["id"].as_str().unwrap();
    let style = heading["id"].as_str().unwrap();
    let file = liris::ProjectFile::new(workspace.0.join(PROJECT));
    let mut document = file.read().unwrap().document;
    document.edit(&[
        json!({"op":"story","edit":{"action":"set_story","id":id,"text":support::idml::TEXT.replace('水', "tide")}}),
        json!({"op":"story","edit":{"action":"set_style","id":style,"fill":"#c13d67"}}),
        json!({"op":"story","edit":{"action":"set_frame","id":"idml-frame-1","rect":{"x_mm":7,"y_mm":10,"width_mm":56,"height_mm":65}}}),
    ]).unwrap();
    let combined_ink = ["page-1", "page-2"]
        .map(|page| document.publication_story_svg(page).unwrap())
        .join("");
    assert!(
        combined_ink.contains("#c13d67"),
        "the composed heading should use its paragraph color"
    );
    fails(&["remove-story-style", PROJECT, style]);
    fails(&[
        "set-story-paragraph-style",
        PROJECT,
        id,
        "5",
        "--style",
        style,
    ]);
    let text = format!("Author's note\n{}", support::idml::TEXT);
    canvas(&[
        "set-story",
        PROJECT,
        id,
        "--text",
        &text,
        "--if-revision",
        "0",
    ]);
    let edited = canvas(&["read-stories", PROJECT]);
    assert_eq!(
        edited["stories"][0]["paragraph_styles"],
        json!({"3": style, "4": style})
    );
    fails(&[
        "set-story-paragraph-style",
        PROJECT,
        id,
        "2",
        "--style",
        style,
        "--if-revision",
        "0",
    ]);
    canvas(&[
        "set-story-paragraph-style",
        PROJECT,
        id,
        "3",
        "--if-revision",
        "1",
    ]);
    canvas(&[
        "export-idml",
        PROJECT,
        "roundtrip.idml",
        "--if-revision",
        "2",
    ]);
    canvas(&["import-idml", "roundtrip.json", "roundtrip.idml"]);
    let reopened = canvas(&["read-stories", "roundtrip.json"]);
    assert_eq!(reopened["stories"][0]["text"], text);
    let reopened_heading = reopened["styles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["name"] == "Harbor Heading")
        .unwrap();
    assert_eq!(
        reopened["stories"][0]["paragraph_styles"],
        json!({"4": reopened_heading["id"]})
    );

    fs::write(
        workspace.0.join("inline.idml"),
        support::idml::paragraph_fixture(true),
    )
    .unwrap();
    assert!(
        canvas(&["inspect-idml", "inline.idml"])["warnings"]
            .to_string()
            .contains("single paragraph")
    );
    fails(&["import-idml", "consent.json", "inline.idml"]);
    assert!(!workspace.0.join("consent.json").exists());
    canvas(&[
        "import-idml",
        "consent.json",
        "inline.idml",
        "--allow-loss",
        "true",
    ]);
}

#[test]
fn canvas_story_runs_keep_unicode_offsets_properties_and_history() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let fails = |args: &[&str]| workspace.workspace_fails("canvas", args);
    canvas(&["new", PROJECT, "--width", "320", "--height", "320"]);
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "100",
        "--height-mm",
        "90",
    ]);
    canvas(&[
        "add-story",
        PROJECT,
        "text",
        "--name",
        "Fixture",
        "--text",
        "A😀é B",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "first",
        "--name",
        "First",
        "--page",
        "page-1",
        "--rect-mm",
        "10,12,55,35",
        "--story",
        "text",
    ]);
    canvas(&[
        "set-story-run",
        PROJECT,
        "text",
        "1",
        "3",
        "--size",
        "24",
        "--fill",
        "#783488",
        "--if-revision",
        "3",
    ]);
    canvas(&[
        "set-story-run",
        PROJECT,
        "text",
        "1",
        "2",
        "--fill",
        "#114466",
        "--if-revision",
        "4",
    ]);
    fails(&[
        "set-story-run",
        PROJECT,
        "text",
        "1",
        "2",
        "--clear-size",
        "true",
        "--if-revision",
        "4",
    ]);
    fails(&[
        "set-story-run",
        PROJECT,
        "text",
        "1",
        "6",
        "--size",
        "14",
        "--if-revision",
        "5",
    ]);
    let edited = canvas(&["read-stories", PROJECT]);
    assert_eq!(
        edited["stories"][0]["runs"],
        json!([
            {"start":1,"end":2,"size":24.0,"fill":"#114466"},
            {"start":2,"end":3,"size":24.0,"fill":"#783488"}
        ])
    );
    canvas(&[
        "export-idml",
        PROJECT,
        "story.idml",
        "--allow-loss",
        "true",
        "--if-revision",
        "5",
    ]);
    canvas(&["import-idml", "roundtrip.json", "story.idml"]);
    let reopened = canvas(&["read-stories", "roundtrip.json"]);
    assert_eq!(reopened["stories"][0]["text"], "A😀é B");
    assert_eq!(reopened["stories"][0]["runs"], edited["stories"][0]["runs"]);
    canvas(&["undo", PROJECT, "--if-revision", "5"]);
    assert_eq!(
        canvas(&["read-stories", PROJECT])["stories"][0]["runs"],
        json!([{"start":1,"end":3,"size":24.0,"fill":"#783488"}])
    );
}

#[test]
fn canvas_story_first_baseline_round_trips_and_keeps_guarded_history() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let fails = |args: &[&str]| workspace.workspace_fails("canvas", args);
    canvas(&["new", PROJECT, "--width", "320", "--height", "320"]);
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "100",
        "--height-mm",
        "90",
    ]);
    canvas(&["set-page", PROJECT, "page-1", "--folio", "hidden"]);
    canvas(&["set-story-style", PROJECT, "body", "--size", "24"]);
    canvas(&[
        "add-story",
        PROJECT,
        "text",
        "--name",
        "Test",
        "--text",
        "HIT tale\nFurther text",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "first",
        "--name",
        "First",
        "--page",
        "page-1",
        "--rect-mm",
        "10,12,55,9,0.8",
        "--story",
        "text",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "second",
        "--name",
        "Second",
        "--page",
        "page-1",
        "--rect-mm",
        "10,42,55,30",
        "--story",
        "text",
    ]);
    let original = canvas(&["read-stories", PROJECT]);
    assert!(original["frames"][0].get("first_baseline").is_none());
    assert_eq!(original["frames"][0]["lines"], 1);
    assert_eq!(original["frames"][1]["visible_text"], "Further text");
    let revision = original["revision"].as_u64().unwrap();
    let old = revision.to_string();
    let current = (revision + 1).to_string();
    let restored = (revision + 2).to_string();
    let ink_top = |file: &str| {
        let (width, _, rgba) = decode_rgba_png(&fs::read(workspace.0.join(file)).unwrap());
        rgba.chunks_exact(4)
            .position(|pixel| pixel[3] >= 128)
            .unwrap()
            / width as usize
    };
    let render = |project: &str, file: &str| {
        canvas(&["render", project, file, "--board", "page-1", "--scale", "3"]);
    };
    render(PROJECT, "legacy.png");
    canvas(&[
        "set-story-frame",
        PROJECT,
        "first",
        "--first-baseline",
        "ascent",
        "--if-revision",
        &old,
    ]);
    render(PROJECT, "ascent.png");
    assert!((ink_top("legacy.png") - ink_top("ascent.png")).abs_diff(12) <= 1);
    let saved = fs::read(workspace.0.join(PROJECT)).unwrap();
    fails(&[
        "set-story-frame",
        PROJECT,
        "first",
        "--first-baseline",
        "fixed",
        "--if-revision",
        &old,
    ]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), saved);
    canvas(&[
        "export-idml",
        PROJECT,
        "frame.idml",
        "--if-revision",
        &current,
    ]);
    canvas(&["import-idml", "roundtrip.json", "frame.idml"]);
    let reopened = canvas(&["read-stories", "roundtrip.json"]);
    assert_eq!(
        reopened["frames"][0]["first_baseline"],
        json!({"mode":"ascent","minimum_mm":0.0})
    );
    render("roundtrip.json", "roundtrip.png");
    assert_eq!(ink_top("ascent.png"), ink_top("roundtrip.png"));
    canvas(&[
        "export-proof",
        PROJECT,
        "ascent.pdf",
        "--scale",
        "1",
        "--if-revision",
        &current,
    ]);
    assert!(
        fs::read(workspace.0.join("ascent.pdf"))
            .unwrap()
            .starts_with(b"%PDF")
    );
    canvas(&["undo", PROJECT, "--if-revision", &current]);
    render(PROJECT, "undone.png");
    assert_eq!(
        fs::read(workspace.0.join("undone.png")).unwrap(),
        fs::read(workspace.0.join("legacy.png")).unwrap()
    );
    canvas(&[
        "set-story-frame",
        PROJECT,
        "first",
        "--first-baseline",
        "fixed",
        "--baseline-minimum-mm",
        "15",
        "--if-revision",
        &restored,
    ]);
    let moved = canvas(&["read-stories", PROJECT]);
    assert_eq!(moved["frames"][0]["lines"], 0);
    assert_eq!(moved["frames"][1]["visible_text"], "HIT tale\nFurther text");
    canvas(&["export-idml", PROJECT, "fixed.idml"]);
    canvas(&["import-idml", "fixed.json", "fixed.idml"]);
    let fixed = canvas(&["read-stories", "fixed.json"]);
    assert_eq!(fixed["frames"][0]["first_baseline"]["mode"], "fixed");
    assert!(
        (fixed["frames"][0]["first_baseline"]["minimum_mm"]
            .as_f64()
            .unwrap()
            - 15.0)
            .abs()
            < 1e-8
    );
    assert_eq!(fixed["frames"][0]["lines"], 0);
    canvas(&[
        "set-story-frame",
        PROJECT,
        "second",
        "--first-baseline",
        "fixed",
        "--baseline-minimum-mm",
        "50",
    ]);
    assert!(
        canvas(&["read-stories", PROJECT])["overset"]["characters"]
            .as_u64()
            .unwrap()
            > 0
    );
    fails(&["export-proof", PROJECT, "overset.pdf"]);
    assert!(!workspace.0.join("overset.pdf").exists());
}

#[test]
fn canvas_story_incoming_leading_survives_idml_and_preserves_history() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let fails = |args: &[&str]| workspace.workspace_fails("canvas", args);
    canvas(&["new", PROJECT, "--width", "300", "--height", "300"]);
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "80",
        "--height-mm",
        "80",
    ]);
    canvas(&["set-page", PROJECT, "page-1", "--folio", "hidden"]);
    canvas(&[
        "set-story-style",
        PROJECT,
        "body",
        "--size",
        "24",
        "--leading",
        "1",
        "--fill",
        "#12623f",
    ]);
    canvas(&[
        "add-story-style",
        PROJECT,
        "second",
        "--name",
        "Fixed line",
        "--size",
        "16",
        "--fixed-leading",
        "20",
        "--fill",
        "#782455",
    ]);
    canvas(&[
        "add-story",
        PROJECT,
        "article",
        "--name",
        "Article",
        "--text",
        "HI\nHI\nHI",
    ]);
    canvas(&[
        "set-story-paragraph-style",
        PROJECT,
        "article",
        "2",
        "--style",
        "second",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "text",
        "--name",
        "Text",
        "--page",
        "page-1",
        "--rect-mm",
        "10,10,50,40",
        "--story",
        "article",
    ]);
    let render = |project: &str, file: &str| {
        canvas(&["render", project, file, "--board", "page-1", "--scale", "2"]);
        fs::read(workspace.0.join(file)).unwrap()
    };
    let original = render(PROJECT, "legacy-leading.png");
    let initial = canvas(&["read-stories", PROJECT]);
    let revision = initial["revision"].as_u64().unwrap();
    assert!(initial["frames"][0].get("line_spacing").is_none());
    let before = revision.to_string();
    let after = (revision + 1).to_string();
    canvas(&[
        "set-story-frame",
        PROJECT,
        "text",
        "--line-spacing",
        "leading",
        "--first-baseline",
        "leading",
        "--if-revision",
        &before,
    ]);
    let changed = render(PROJECT, "leading.png");
    let (width, _, rgba) = decode_rgba_png(&changed);
    let last_ink = |color: [u8; 4], first_row_only: bool| {
        let mut rows = rgba
            .chunks_exact(4)
            .enumerate()
            .filter_map(|(index, pixel)| (pixel == color).then_some(index / width as usize));
        let top = rows.next().expect("colored text row");
        rows.filter(|&row| !first_row_only || row < top + 38)
            .max()
            .unwrap_or(top)
    };
    let first = last_ink([18, 98, 63, 255], true);
    let second = last_ink([120, 36, 85, 255], false);
    assert!((second - first).abs_diff(40) <= 1);
    assert_ne!(original, changed);
    fails(&[
        "set-story-frame",
        PROJECT,
        "text",
        "--line-spacing",
        "legacy",
        "--if-revision",
        &before,
    ]);
    canvas(&[
        "export-idml",
        PROJECT,
        "leading.idml",
        "--if-revision",
        &after,
    ]);
    canvas(&["import-idml", "roundtrip.json", "leading.idml"]);
    let roundtrip = canvas(&["read-stories", "roundtrip.json"]);
    assert_eq!(roundtrip["frames"][0]["line_spacing"], "leading");
    assert_eq!(roundtrip["frames"][0]["first_baseline"]["mode"], "leading");
    assert_eq!(
        roundtrip["styles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|style| style["name"] == "Fixed line")
            .unwrap()["fixed_leading"],
        20.0
    );
    assert_eq!(render("roundtrip.json", "roundtrip-leading.png"), changed);
    canvas(&["undo", PROJECT, "--if-revision", &after]);
    assert_eq!(render(PROJECT, "undo-leading.png"), original);
}

#[test]
fn canvas_indd_preflights_bounded_native_metadata_and_guards_existing_projects() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let fails = |args: &[&str]| workspace.workspace_fails("canvas", args);
    let source = support::idml::native_envelope("PNG", &support::photo_png([22, 61, 143, 255]));
    fs::write(workspace.0.join("native.indt"), &source).unwrap();
    fs::write(workspace.0.join("truncated.indd"), &source[..16]).unwrap();
    let inspected = canvas(&["inspect-indd", "native.indt"]);
    assert_eq!(inspected["creator_tool"], "Fixture author");
    assert_eq!(inspected["title"], "Tide & harbor");
    assert_eq!(inspected["editable"], false);
    assert_eq!(inspected["preview"]["media_type"], "image/png");
    let data = inspected["preview"]["data"].as_str().unwrap();
    assert!(STANDARD.decode(data).unwrap().starts_with(b"\x89PNG"));
    let discovery = canvas(&["describe", "inspect-indd"]);
    assert_eq!(discovery["syntax"], "SOURCE");
    assert_eq!(discovery["arguments"].as_array().unwrap().len(), 1);
    assert_eq!(discovery["options"], json!([]));
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .encode(&[22, 61, 143], 1, 1, image::ExtendedColorType::Rgb8)
        .unwrap();
    fs::write(
        workspace.0.join("jpeg.indd"),
        support::idml::native_envelope("JPEG", &jpeg),
    )
    .unwrap();
    let thumbnail = &canvas(&["inspect-indd", "jpeg.indd"])["preview"];
    assert_eq!(thumbnail["width"], 1);
    assert_eq!(thumbnail["media_type"], "image/png");
    let mut big = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut big, 1025, 1);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[0; 1025 * 3]).unwrap();
    }
    fs::write(
        workspace.0.join("big.indd"),
        support::idml::native_envelope("PNG", &big),
    )
    .unwrap();
    assert!(canvas(&["inspect-indd", "big.indd"])["preview"].is_null());
    fails(&["inspect-indd", "truncated.indd"]);
    fails(&["import-idml", PROJECT, "native.indt"]);
    assert!(!workspace.0.join(PROJECT).exists());
    workspace.ok(&["new", PROJECT, "--width", "64", "--height", "32"]);
    let saved = fs::read(workspace.0.join(PROJECT)).unwrap();
    fails(&[
        "place-idml",
        PROJECT,
        "native.indt",
        "--if-revision",
        "0",
        "--allow-loss",
        "true",
    ]);
    assert_eq!(saved, fs::read(workspace.0.join(PROJECT)).unwrap());
    let placement = canvas(&["describe", "place-indd-preview"]);
    assert!(
        placement["options"]
            .as_array()
            .unwrap()
            .iter()
            .any(|option| option["name"] == "--if-revision" && option["required"] == true)
    );
    fails(&["place-indd-preview", PROJECT, "native.indt", "reference"]);
    for source in ["truncated.indd", "big.indd"] {
        fails(&[
            "place-indd-preview",
            PROJECT,
            source,
            "reference",
            "--if-revision",
            "0",
        ]);
    }
    assert_eq!(saved, fs::read(workspace.0.join(PROJECT)).unwrap());
    let placed = canvas(&[
        "place-indd-preview",
        PROJECT,
        "native.indt",
        "reference",
        "--if-revision",
        "0",
        "--x",
        "5",
        "--y",
        "7",
    ]);
    assert_eq!(placed["editable"], false);
    assert_eq!(placed["revision"], 1);
    let state = workspace.ok(&["inspect", PROJECT]);
    assert!(state["publication"].is_null());
    assert_eq!(state["layers"][0]["id"], "reference");
    assert_eq!(state["layers"][0]["kind"], "raster");
    assert_eq!(state["layers"][0]["x"], 5.0);
    assert_eq!(state["layers"][0]["y"], 7.0);
    fails(&[
        "place-indd-preview",
        PROJECT,
        "native.indt",
        "another",
        "--if-revision",
        "0",
    ]);
    canvas(&["undo", PROJECT, "--if-revision", "1"]);
    assert_eq!(workspace.ok(&["inspect", PROJECT])["layers"], json!([]));
    assert_eq!(source, fs::read(workspace.0.join("native.indt")).unwrap());
}

#[test]
fn video_compositions_preserve_trimmed_imported_movie_handles_and_history() {
    let ws = Workspace::new();
    let video = |args: &[&str]| ws.workspace_ok("video", args);
    video(&["new", "source.json", "--width", "32", "--height", "20"]);
    video(&[
        "apply",
        "source.json",
        r##"[
        {"op":"set_timeline","fps":12,"frames":6},
        {"op":"create","kind":"rectangle","id":"badge","x":3,"y":3,"width":12,"height":10,"fill":"#e67732"},
        {"op":"set_key","id":"badge","frame":0,"x":0},
        {"op":"set_key","id":"badge","frame":5,"x":18}
    ]"##,
    ]);
    fs::write(ws.0.join("cue.wav"), support::pulse_wav(2, 48_000)).unwrap();
    ws.workspace_ok(
        "audio",
        &["place", "source.json", "cue", "cue.wav", "--start", "0"],
    );
    video(&["render", "source.json", "source.mov"]);
    video(&["new", PROJECT, "--width", "32", "--height", "20"]);
    video(&[
        "set-timeline",
        PROJECT,
        "--fps",
        "12",
        "--frames",
        "8",
        "--if-revision",
        "0",
    ]);
    video(&[
        "place-mov",
        PROJECT,
        "shot",
        "source.mov",
        "--start",
        "2",
        "--from",
        "1",
        "--to",
        "3",
        "--if-revision",
        "1",
    ]);
    let linked = fs::read(ws.0.join(PROJECT)).unwrap();
    let precompose = [
        "precompose",
        PROJECT,
        "nest",
        "slot",
        "--name",
        "Nested Shot",
        "--layer",
        "shot",
    ];
    ws.workspace_fails("video", &precompose);
    assert_eq!(fs::read(ws.0.join(PROJECT)).unwrap(), linked);
    video(&["unlink", PROJECT, "shot", "--if-revision", "2"]);
    video(&[
        "render",
        PROJECT,
        "before.png",
        "--frame",
        "3",
        "--if-revision",
        "3",
    ]);
    assert_eq!(video(&precompose)["revision"], 4);
    let scope = video(&["read-composition", PROJECT, "nest", "--if-revision", "4"]);
    assert_eq!(scope["timeline"]["frames"], 3);
    assert_eq!(
        scope["layers"][0]["raster"]["sequence"]["frames"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    assert_eq!(scope["lanes"]["video"][0]["source_in"], 1);
    assert_eq!(scope["lanes"]["video"][0]["source_out"], 4);
    assert_eq!(
        video(&["lanes", PROJECT])["audio"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    video(&[
        "render",
        PROJECT,
        "after.png",
        "--frame",
        "3",
        "--if-revision",
        "4",
    ]);
    assert_eq!(
        fs::read(ws.0.join("before.png")).unwrap(),
        fs::read(ws.0.join("after.png")).unwrap()
    );
    video(&[
        "edit-composition",
        PROJECT,
        "nest",
        r#"[{"op":"slip","id":"shot","frames":1}]"#,
        "--if-revision",
        "4",
    ]);
    assert_eq!(
        video(&["read-composition", PROJECT, "nest"])["lanes"]["video"][0]["source_in"],
        2
    );
    video(&["render", PROJECT, "nested.mov", "--if-revision", "5"]);
    ws.workspace_fails(
        "video",
        &["read-composition", PROJECT, "nest", "--if-revision", "4"],
    );
    video(&["undo", PROJECT, "--if-revision", "5"]);
    assert_eq!(
        video(&["read-composition", PROJECT, "nest"])["lanes"]["video"][0]["source_in"],
        1
    );
    video(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(
        video(&["read-compositions", PROJECT])["compositions"],
        json!([])
    );
    video(&["redo", PROJECT, "--if-revision", "7"]);
    assert_eq!(
        video(&["read-compositions", PROJECT])["instances"][0]["span"],
        json!({"start":2,"end":5})
    );
}

#[test]
fn canvas_idml_rejects_unsafe_parts_invalid_threads_and_geometry_in_preflight() {
    let workspace = Workspace::new();
    for (path, data) in [
        ("bad-links.idml", support::idml::fixture(true, false)),
        ("past-bleed.idml", support::idml::fixture(false, true)),
        (
            "traversal.idml",
            support::idml::package(&[("../unsafe.xml", "<Data/>")]),
        ),
        (
            "case-alias.idml",
            support::idml::package(&[("designmap.xml", "one"), ("Designmap.xml", "two")]),
        ),
        (
            "doctype.idml",
            support::idml::package(&[(
                "designmap.xml",
                r#"<!DOCTYPE Document [<!ENTITY data SYSTEM "file:///path.invalid">]><Document>&data;</Document>"#,
            )]),
        ),
    ] {
        fs::write(workspace.0.join(path), data).unwrap();
        workspace.workspace_fails("canvas", &["inspect-idml", path]);
        workspace.workspace_fails(
            "canvas",
            &["import-idml", PROJECT, path, "--allow-loss", "true"],
        );
        assert!(!workspace.0.join(PROJECT).exists());
    }
}

#[test]
fn sculpt_sbs_cli_installs_an_editable_graph_and_preserves_output_files() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    sculpt(&[
        "new-material",
        "donor.json",
        "--preset",
        "sbs",
        "--seed",
        "42",
    ]);
    assert_eq!(sculpt(&["read-material-sbs", "donor.json"])["nodes"], 4);
    sculpt(&["export-sbs", "donor.json", "transfer.sbs"]);
    workspace.workspace_fails("sculpt", &["export-sbs", "donor.json", "transfer.sbs"]);
    let file = fs::read(workspace.0.join("transfer.sbs")).unwrap();
    assert!(
        std::str::from_utf8(&file)
            .unwrap()
            .contains("pixelprocessor")
    );
    assert_eq!(sculpt(&["read-sbs", "transfer.sbs"])["losses"], json!([]));
    workspace.create_project();
    workspace.workspace_fails("sculpt", &["import-sbs", PROJECT, "transfer.sbs"]);
    workspace.workspace_fails(
        "sculpt",
        &["import-sbs", PROJECT, "transfer.sbs", "--if-revision", "1"],
    );
    let loaded = sculpt(&["import-sbs", PROJECT, "transfer.sbs", "--if-revision", "0"]);
    assert_eq!(loaded["revision"], 1);
    let graph = sculpt(&["read-material", PROJECT]);
    assert_eq!(graph["seed"], 42);
    assert_eq!(graph["nodes"].as_array().unwrap().len(), 4);
    sculpt(&[
        "export-material-map",
        PROJECT,
        "normal",
        "loaded-normal.png",
        "--width",
        "128",
        "--height",
        "64",
        "--depth",
        "16",
    ]);
    sculpt(&[
        "export-material-map",
        "donor.json",
        "normal",
        "source-normal.png",
        "--width",
        "128",
        "--height",
        "64",
        "--depth",
        "16",
    ]);
    assert_eq!(
        fs::read(workspace.0.join("source-normal.png")).unwrap(),
        fs::read(workspace.0.join("loaded-normal.png")).unwrap()
    );
    sculpt(&["undo", PROJECT, "--if-revision", "1"]);
    assert!(
        sculpt(&["inspect", PROJECT])
            .get("material_graph")
            .is_none()
    );
}

#[test]
fn canvas_publication_wrap_reflows_overrides_and_keeps_proofs_guarded() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let rejects = |args: &[&str]| workspace.workspace_fails("canvas", args);
    let read = || canvas(&["read-stories", PROJECT]);
    let wrap = || canvas(&["read-text-wrap", PROJECT]);
    let publication = || canvas(&["read-publication", PROJECT]);
    workspace.create_project();
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "100",
        "--height-mm",
        "120",
    ]);
    canvas(&[
        "add-page",
        PROJECT,
        "page-2",
        "--name",
        "Continuation",
        "--parent",
        "parent-a",
    ]);
    let manuscript =
        "Harbor lamps shine over salt water. The afternoon ferry rises on the tide.\n".repeat(8);
    canvas(&[
        "add-story",
        PROJECT,
        "tide",
        "--name",
        "Tide note",
        "--text",
        &manuscript,
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "first",
        "--page",
        "page-1",
        "--name",
        "First",
        "--rect-mm",
        "10,10,80,48",
        "--story",
        "tide",
    ]);
    canvas(&[
        "add-story-frame",
        PROJECT,
        "last",
        "--page",
        "page-2",
        "--name",
        "Last",
        "--rect-mm",
        "10,9,80,102",
        "--story",
        "tide",
    ]);
    let before = read();
    let origin = publication();
    let board = &origin["parents"][0]["board"];
    let px = 96.0 / 25.4;
    let x = board["x"].as_f64().unwrap();
    let y = board["y"].as_f64().unwrap();
    workspace.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "beacon",
        "--x",
        &(x + 36.0 * px).to_string(),
        "--y",
        &(y + 14.0 * px).to_string(),
        "--width",
        &(23.0 * px).to_string(),
        "--height",
        &(21.0 * px).to_string(),
        "--fill",
        "#ce4925",
    ]);
    for verb in ["read-text-wrap", "set-text-wrap", "clear-text-wrap"] {
        let description = canvas(&["describe", verb]);
        assert_eq!(description, canvas(&[verb, "--help"]));
        assert_eq!(canvas(&["help"])["commands"][verb], description["syntax"]);
    }
    rejects(&[
        "set-text-wrap",
        PROJECT,
        "beacon",
        "--mode",
        "jump",
        "--side",
        "left",
    ]);
    rejects(&[
        "set-text-wrap",
        PROJECT,
        "beacon",
        "--mode",
        "bounds",
        "--offset-mm",
        "NaN",
    ]);
    canvas(&[
        "set-text-wrap",
        PROJECT,
        "beacon",
        "--mode",
        "bounds",
        "--offset-mm",
        "2,1,3,4",
    ]);
    assert_eq!(wrap()["pages"], json!({}));
    assert_eq!(read()["frames"][0]["range"], before["frames"][0]["range"]);
    canvas(&["override-item", PROJECT, "page-1", "beacon"]);
    let local = wrap();
    assert_eq!(local["pages"]["page-1"][0]["rule_source"], "beacon");
    assert!(local["pages"]["page-2"].is_null());
    assert!(
        read()["frames"][0]["range"]["end"].as_u64().unwrap()
            < before["frames"][0]["range"]["end"].as_u64().unwrap()
    );
    canvas(&["revert-item", PROJECT, "page-1", "beacon"]);
    assert_eq!(read()["frames"][0]["range"], before["frames"][0]["range"]);
    canvas(&[
        "set-text-wrap",
        PROJECT,
        "beacon",
        "--mode",
        "bounds",
        "--offset-mm",
        "2,1,3,4",
        "--apply-to-inherited",
        "true",
    ]);
    let resolved = wrap();
    assert_eq!(
        resolved["rules"]["beacon"]["offsets_mm"],
        json!([2.0, 1.0, 3.0, 4.0])
    );
    for id in ["page-1", "page-2"] {
        let rect = resolved["pages"][id][0]["rect_mm"].as_array().unwrap();
        assert!(
            rect.iter()
                .zip([35.0, 12.0, 28.0, 26.0])
                .all(|(actual, expected)| (actual.as_f64().unwrap() - expected).abs() < 1e-8)
        );
    }
    let wrapped = read();
    assert!(
        wrapped["frames"][0]["fragments"].as_u64().unwrap()
            > wrapped["frames"][0]["lines"].as_u64().unwrap()
    );
    assert!(
        wrapped["frames"][0]["range"]["end"].as_u64().unwrap()
            < before["frames"][0]["range"]["end"].as_u64().unwrap()
    );
    assert_eq!(wrapped["stories"][0]["text"], manuscript);
    assert_eq!(
        wrapped["frames"][0]["range"]["end"],
        wrapped["frames"][1]["range"]["start"]
    );
    canvas(&["override-item", PROJECT, "page-1", "beacon"]);
    let overridden = publication();
    let copy = overridden["pages"][0]["overrides"][0]["copy"]
        .as_str()
        .unwrap();
    assert_eq!(wrap()["pages"]["page-1"][0]["object"], copy);
    assert_eq!(wrap()["pages"]["page-1"][0]["rule_source"], "beacon");
    assert_eq!(wrap()["pages"]["page-2"][0]["object"], "beacon");
    canvas(&["set-text-wrap", PROJECT, copy, "--mode", "off"]);
    assert!(wrap()["pages"]["page-1"].is_null());
    assert_eq!(read()["frames"][0]["range"], before["frames"][0]["range"]);
    canvas(&["clear-text-wrap", PROJECT, copy]);
    let page_board = &overridden["pages"][0]["board"];
    let page_y = page_board["y"].as_f64().unwrap();
    workspace.ok(&[
        "move",
        PROJECT,
        copy,
        "--x",
        &(page_board["x"].as_f64().unwrap() + 36.0 * px).to_string(),
        "--y",
        &(page_y + 78.0 * px).to_string(),
    ]);
    let moved = read();
    assert_eq!(moved["frames"][0]["range"], before["frames"][0]["range"]);
    canvas(&["undo", PROJECT]);
    assert_eq!(read()["frames"][0]["range"], wrapped["frames"][0]["range"]);
    canvas(&["redo", PROJECT]);
    assert_eq!(read()["frames"][0]["range"], moved["frames"][0]["range"]);
    canvas(&["revert-item", PROJECT, "page-1", "beacon"]);
    assert_eq!(read()["frames"][0]["range"], wrapped["frames"][0]["range"]);

    workspace.ok(&[
        "set",
        PROJECT,
        "beacon",
        "--width",
        &(86.0 * px).to_string(),
        "--height",
        &(100.0 * px).to_string(),
    ]);
    workspace.ok(&[
        "move",
        PROJECT,
        "beacon",
        "--x",
        &(x + 8.0 * px).to_string(),
        "--y",
        &(y + 9.0 * px).to_string(),
    ]);
    canvas(&[
        "set-text-wrap",
        PROJECT,
        "beacon",
        "--mode",
        "jump",
        "--offset-mm",
        "1",
        "--apply-to-inherited",
        "true",
    ]);
    let blocked = read();
    assert_eq!(blocked["frames"][0]["visible_text"], "");
    assert!(blocked["frames"][0]["blocked_rows"].as_u64().unwrap() > 0);
    assert_eq!(blocked["stories"][0]["text"], manuscript);
    assert!(
        blocked["stories"][0]["overset"]["characters"]
            .as_u64()
            .unwrap()
            > 0
    );
    rejects(&["export-proof", PROJECT, "blocked.pdf", "--scale", "1"]);
    assert!(!workspace.0.join("blocked.pdf").exists());
    let proof = canvas(&[
        "export-proof",
        PROJECT,
        "allowed.pdf",
        "--scale",
        "1",
        "--allow-overset",
        "true",
    ]);
    assert_eq!(
        proof["proof"]["overset_characters"],
        blocked["stories"][0]["overset"]["characters"]
    );
    assert!(
        fs::read(workspace.0.join("allowed.pdf"))
            .unwrap()
            .starts_with(b"%PDF")
    );
    let idml_report = canvas(&["inspect-idml-export", PROJECT]);
    assert!(
        idml_report["report"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning.as_str().unwrap().contains("text wrap"))
    );
    rejects(&["export-idml", PROJECT, "book.idml"]);
    assert!(!workspace.0.join("book.idml").exists());
    canvas(&["export-idml", PROJECT, "book.idml", "--allow-loss", "true"]);
    workspace.ok(&["delete", PROJECT, "beacon"]);
    assert_eq!(wrap()["rules"], json!({}));
    assert_eq!(read()["frames"][0]["range"], before["frames"][0]["range"]);
    canvas(&["undo", PROJECT]);
    assert_eq!(read()["frames"][0]["range"], blocked["frames"][0]["range"]);
}

#[test]
fn photo_depth_cli_preserves_hdr_and_requires_loss_acceptance() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let fail = |args: &[&str]| workspace.workspace_fails("photo", args);
    let mut hdr = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 2\n".to_vec();
    hdr.extend([128, 64, 32, 132, 128, 32, 16, 128]);
    fs::write(workspace.0.join("source.hdr"), hdr).unwrap();
    for verb in [
        "read-depth-source",
        "import-depth",
        "read-depth",
        "set-depth",
        "convert-depth-to-eight",
        "preview-depth-export",
        "export-depth",
    ] {
        let help = photo(&["describe", verb]);
        assert!(help["syntax"].as_str().unwrap().contains(verb));
        assert!(help["examples"][0].as_str().unwrap().contains(verb));
    }
    let imported = photo(&["import-depth", PROJECT, "source.hdr"]);
    let revision = imported["revision"].as_u64().unwrap().to_string();
    assert_eq!(imported["linear_range"][1], 8.0);
    let changed = photo(&[
        "set-depth",
        PROJECT,
        "--if-revision",
        &revision,
        "--exposure",
        "-1",
        "--crop",
        "0,0,1,1",
    ]);
    assert_eq!(changed["linear_range"][1], 4.0);
    let changed_revision = changed["revision"].as_u64().unwrap().to_string();
    fail(&[
        "set-depth",
        PROJECT,
        "--if-revision",
        &revision,
        "--exposure",
        "0",
    ]);
    fail(&["set-depth", PROJECT, "--exposure", "NaN"]);
    fail(&["export-depth", PROJECT, "unapproved.png"]);
    assert!(!workspace.0.join("unapproved.png").exists());
    let tiff = photo(&[
        "export-depth",
        PROJECT,
        "cropped.tiff",
        "--depth",
        "32",
        "--if-revision",
        &changed_revision,
    ]);
    assert_eq!(tiff["encoding"], "float32");
    let recovered = photo(&["read-depth-source", "cropped.tiff"]);
    assert_eq!(recovered["input_depth"], 32);
    assert_eq!(recovered["width"], 1);
    assert_eq!(recovered["linear_range"][1], 4.0);
    photo(&["undo", PROJECT, "--if-revision", &changed_revision]);
    assert_eq!(photo(&["read-depth", PROJECT])["linear_range"][1], 8.0);
}

#[test]
fn sculpt_stencil_cli_reopens_outline_edits_and_exports_physical_svg() {
    let workspace = Workspace::new();
    let cut = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    let reject = |args: &[&str]| workspace.workspace_fails("sculpt", args);
    for verb in [
        "import-stencil",
        "trace-stencil",
        "read-stencil",
        "move-stencil-contour",
        "set-stencil-point",
        "remove-stencil-contour",
        "set-stencil-sheet",
        "export-stencil",
    ] {
        let explanation = cut(&["describe", verb]);
        assert_eq!(explanation, cut(&[verb, "--help"]));
        assert!(explanation["syntax"].as_str().unwrap().contains(verb));
        assert!(!explanation["examples"].as_array().unwrap().is_empty());
    }
    fs::write(
        workspace.0.join("paper.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg"
        width="50.8mm" height="25.4mm" viewBox="0 0 48 24">
        <path fill-rule="evenodd" d="M2 2 H23 V22 H2 Z M8 8 H16 V16 H8 Z"/>
        <rect x="30" y="4" width="10" height="10"/></svg>"#,
    )
    .unwrap();
    assert_eq!(
        cut(&["import-stencil", PROJECT, "paper.svg"])["revision"],
        0
    );
    let original = cut(&["read-stencil", PROJECT, "--if-revision", "0"]);
    assert_eq!(original["contour_count"], 3);
    assert_eq!(original["unit"], "mm");
    reject(&["import-stencil", PROJECT, "paper.svg"]);
    reject(&[
        "set-stencil-sheet",
        PROJECT,
        "--width",
        "5",
        "--height",
        "25",
    ]);
    cut(&[
        "move-stencil-contour",
        PROJECT,
        "contour-3",
        "--dx",
        "1",
        "--dy",
        "2",
        "--if-revision",
        "0",
    ]);
    reject(&["read-stencil", PROJECT, "--if-revision", "0"]);
    reject(&[
        "move-stencil-contour",
        PROJECT,
        "contour-3",
        "--dx",
        "0",
        "--dy",
        "1",
        "--if-revision",
        "0",
    ]);
    cut(&[
        "set-stencil-point",
        PROJECT,
        "contour-3",
        "--segment",
        "0",
        "--point",
        "0",
        "--x",
        "34",
        "--y",
        "7",
        "--if-revision",
        "1",
    ]);
    let edited = cut(&["read-stencil", PROJECT]);
    let contour = &edited["shapes"][1]["contours"][0];
    assert_eq!(contour["points"][0]["x"], 34.0);
    assert_eq!(contour["points"][0]["y"], 7.0);
    cut(&["undo", PROJECT, "--if-revision", "2"]);
    cut(&["undo", PROJECT, "--if-revision", "3"]);
    assert_eq!(
        cut(&["read-stencil", PROJECT])["shapes"],
        original["shapes"]
    );
    cut(&["redo", PROJECT, "--if-revision", "4"]);
    cut(&["redo", PROJECT, "--if-revision", "5"]);
    assert_eq!(cut(&["read-stencil", PROJECT])["shapes"], edited["shapes"]);
    cut(&[
        "export-stencil",
        PROJECT,
        "paper-cuts.svg",
        "--if-revision",
        "6",
    ]);
    let exported = fs::read_to_string(workspace.0.join("paper-cuts.svg")).unwrap();
    assert!(exported.contains("width=\"50.8mm\" height=\"25.4mm\""));
    assert_eq!(exported.matches("Z").count(), 3);
    reject(&["export-stencil", PROJECT, "paper-cuts.svg"]);
    cut(&[
        "remove-stencil-contour",
        PROJECT,
        "contour-3",
        "--if-revision",
        "6",
    ]);
    assert_eq!(cut(&["read-stencil", PROJECT])["contour_count"], 2);
}

#[test]
fn sculpt_stencil_production_exports_repeatable_sheets_and_dry_run() {
    let workspace = Workspace::new();
    let cut = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    let reject = |args: &[&str]| workspace.workspace_fails("sculpt", args);
    for verb in [
        "set-stencil-production",
        "read-stencil-production",
        "export-stencil-sheet",
        "dry-run-stencil",
    ] {
        let describe = cut(&["describe", verb]);
        assert_eq!(describe, cut(&[verb, "--help"]));
        assert!(!describe["examples"].as_array().unwrap().is_empty());
    }
    fs::write(
        workspace.0.join("vinyl.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg"
      width="80mm" height="52mm" viewBox="0 0 80 52">
      <path fill-rule="evenodd" d="M5 6H52V39H5Z M15 14H30V28H15Z"/>
      <rect x="58" y="26" width="16" height="16"/></svg>"#,
    )
    .unwrap();
    cut(&["import-stencil", PROJECT, "vinyl.svg"]);
    cut(&[
        "set-stencil-production",
        PROJECT,
        "--kerf",
        "0.8",
        "--tile-width",
        "36",
        "--tile-height",
        "30",
        "--overlap",
        "5",
        "--registration",
        "true",
        "--if-revision",
        "0",
    ]);
    let read = cut(&[
        "read-stencil-production",
        PROJECT,
        "--sheet",
        "6",
        "--if-revision",
        "1",
    ]);
    assert_eq!(read["sheets"].as_array().unwrap().len(), 6);
    assert_eq!(read["selected"]["origin"], json!([62.0, 25.0]));
    assert!((read["selected"]["width"].as_f64().unwrap() - 18.0).abs() < 1e-10);
    reject(&[
        "set-stencil-production",
        PROJECT,
        "--kerf",
        "0.6",
        "--if-revision",
        "0",
    ]);
    reject(&["set-stencil-production", PROJECT, "--overlap", "36"]);
    reject(&[
        "export-stencil-sheet",
        PROJECT,
        "wrong.svg",
        "--format",
        "dxf",
    ]);
    reject(&["dry-run-stencil", PROJECT, "--sheet", "0"]);
    let dry = cut(&["dry-run-stencil", PROJECT, "--sheet", "6"]);
    assert_eq!(dry["axis"], "x-right_y-down");
    assert_eq!(
        dry["paths"].as_array().unwrap().len(),
        read["selected"]["paths"].as_u64().unwrap() as usize
    );
    assert!(dry.get("registration").is_none());
    for (format, ext) in [("svg", "sheet.svg"), ("dxf", "sheet.dxf")] {
        cut(&[
            "export-stencil-sheet",
            PROJECT,
            ext,
            "--sheet",
            "6",
            "--if-revision",
            "1",
        ]);
        let expected = fs::read(workspace.0.join(ext)).unwrap();
        let again = workspace
            .workspace_command(
                "sculpt",
                &[
                    "export-stencil-sheet",
                    PROJECT,
                    "-",
                    "--sheet",
                    "6",
                    "--format",
                    format,
                ],
            )
            .output()
            .unwrap();
        assert!(again.status.success());
        assert_eq!(again.stdout, expected);
        reject(&["export-stencil-sheet", PROJECT, ext, "--sheet", "6"]);
    }
    cut(&["undo", PROJECT, "--if-revision", "1"]);
    assert_eq!(
        cut(&["read-stencil-production", PROJECT])["sheets"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    cut(&["redo", PROJECT, "--if-revision", "2"]);
    let reopened = cut(&["read-stencil-production", PROJECT, "--sheet", "6"]);
    assert_eq!(reopened["selected"], read["selected"]);
}

#[test]
fn canvas_publication_tables_preserve_cells_anchors_and_threaded_pagination() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let rejects = |args: &[&str]| workspace.workspace_fails("canvas", args);
    let read = || canvas(&["read-story-tables", PROJECT]);
    workspace.create_project();
    canvas(&[
        "start-publication",
        PROJECT,
        "--width-mm",
        "100",
        "--height-mm",
        "120",
    ]);
    for (page, name) in [("page-2", "Middle"), ("page-3", "End")] {
        canvas(&["add-page", PROJECT, page, "--name", name]);
    }
    let original = "Coast watch distances\nSigned at the harbor.";
    canvas(&[
        "add-story",
        PROJECT,
        "report",
        "--name",
        "Coast watch",
        "--text",
        original,
    ]);
    for (id, page, rect) in [
        ("first", "page-1", "7,8,85,34"),
        ("second", "page-2", "7,8,85,50"),
        ("third", "page-3", "7,8,85,91"),
    ] {
        canvas(&[
            "add-story-frame",
            PROJECT,
            id,
            "--page",
            page,
            "--name",
            id,
            "--rect-mm",
            rect,
            "--story",
            "report",
        ]);
    }
    for command in [
        "read-story-tables",
        "add-story-table",
        "set-story-table",
        "set-table-cell",
        "set-table-row",
        "set-table-column",
        "merge-table-cells",
        "split-table-cell",
        "insert-table-row",
        "insert-table-column",
        "remove-table-row",
        "remove-table-column",
        "remove-story-table",
    ] {
        let described = canvas(&["describe", command]);
        assert_eq!(described, canvas(&[command, "--help"]));
        assert_eq!(described["syntax"], canvas(&["help"])["commands"][command]);
    }
    rejects(&[
        "add-story-table",
        PROJECT,
        "report",
        "bad",
        "--width-mm",
        "77",
        "--anchor",
        "3",
    ]);
    canvas(&[
        "add-story-table",
        PROJECT,
        "report",
        "tide",
        "--name",
        "Coast distances",
        "--width-mm",
        "77",
        "--rows",
        "11",
        "--columns",
        "3",
        "--header-rows",
        "1",
        "--anchor",
        "22",
    ]);
    let values = [
        ["Station", "Distance", "Tide"],
        ["North quay", "4 nm", "Low"],
        ["Glass Cove", "11 nm", "Flood"],
        ["Herring Point", "17 nm", "Slack"],
        ["Fen River", "23 nm", "Ebb"],
        ["Long Shoal", "28 nm", "Low"],
        ["Pine Jetty", "34 nm", "Flood"],
        ["Wick Harbor", "38 nm", "Slack"],
        ["Dell Ferry", "45 nm", "Ebb"],
        ["Grey Tower", "52 nm", "Low"],
        ["Moor Keep", "60 nm", "Flood"],
    ];
    let cells: Vec<_> = values
        .iter()
        .enumerate()
        .flat_map(|(row, record)| {
            record
                .iter()
                .enumerate()
                .map(move |(column, text)| json!({"row":row+1,"column":column+1,"text":text}))
        })
        .collect();
    workspace.ok(&["apply",PROJECT,&json!([{"op":"story","edit":{"action":"table","edit":{"action":"set_cells","id":"tide","cells":cells}}}]).to_string()]);
    canvas(&[
        "set-story-table",
        PROJECT,
        "tide",
        "--header-fill",
        "#193852",
        "--repeat-header",
        "true",
    ]);
    canvas(&["set-table-column", PROJECT, "tide", "2", "--width-mm", "21"]);
    canvas(&["set-table-row", PROJECT, "tide", "3", "--height-mm", "9"]);
    canvas(&["merge-table-cells", PROJECT, "tide", "B4:C5"]);
    rejects(&[
        "set-table-cell",
        PROJECT,
        "tide",
        "C5",
        "--text",
        "Won't overwrite",
    ]);
    rejects(&["insert-table-row", PROJECT, "tide", "5"]);
    let merged = read();
    let table = &merged["tables"][0];
    assert_eq!(table["style"]["header_fill"], "#193852");
    assert_eq!(table["rows"][4]["cells"][2]["text"], "Ebb");
    assert_eq!(table["flow"]["unplaced_rows"], 0);
    assert_eq!(table["flow"]["cell_overset"], json!([]));
    let segments = table["flow"]["segments"].as_array().unwrap();
    assert_eq!(segments[0]["first_row"], 1);
    assert_eq!(segments.last().unwrap()["last_row"], 11);
    assert!(
        segments
            .iter()
            .any(|segment| segment["page"] == "page-2" && segment["repeated_header"] == true)
    );
    assert!(segments.iter().any(|segment| {
        segment["first_row"].as_u64().unwrap() <= 4 && segment["last_row"].as_u64().unwrap() >= 5
    }));
    canvas(&["split-table-cell", PROJECT, "tide", "C5"]);
    assert!(read()["tables"][0].get("merges").is_none());
    assert_eq!(read()["tables"][0]["rows"][4]["cells"][2]["text"], "Ebb");
    canvas(&[
        "insert-table-column",
        PROJECT,
        "tide",
        "2",
        "--width-mm",
        "10",
    ]);
    assert_eq!(read()["tables"][0]["rows"][4]["cells"][3]["text"], "Ebb");
    canvas(&["remove-table-column", PROJECT, "tide", "2"]);
    canvas(&["insert-table-row", PROJECT, "tide", "2"]);
    canvas(&["remove-table-row", PROJECT, "tide", "2"]);
    let wrapped_source = "Éditorial\nCoast watch distances\nSigned at the harbor.";
    canvas(&["set-story", PROJECT, "report", "--text", wrapped_source]);
    assert_eq!(read()["tables"][0]["anchor"], 32);
    let after_anchor = read();
    rejects(&[
        "set-story",
        PROJECT,
        "report",
        "--text",
        "One rewritten paragraph.",
    ]);
    assert_eq!(read(), after_anchor);
    rejects(&["remove-story", PROJECT, "report"]);
    assert_eq!(
        canvas(&["read-stories", PROJECT])["stories"][0]["text"],
        wrapped_source
    );

    canvas(&[
        "set-table-cell",
        PROJECT,
        "tide",
        "A3",
        "--text",
        "Harbor forms require more than one line of detailed text. The next cells remain editable.",
    ]);
    canvas(&[
        "set-table-row",
        PROJECT,
        "tide",
        "3",
        "--height-mm",
        "7.5",
        "--exact",
        "true",
    ]);
    let overflow = read();
    assert_eq!(overflow["overset"]["characters"], 0);
    assert_eq!(overflow["overset"]["table_rows"], 0);
    assert_eq!(overflow["overset"]["table_cells"], 1);
    assert_eq!(overflow["tables"][0]["flow"]["cell_overset"][0]["row"], 3);
    rejects(&[
        "export-proof",
        PROJECT,
        "with-cell-overflow.pdf",
        "--scale",
        "1",
    ]);
    assert!(!workspace.0.join("with-cell-overflow.pdf").exists());
    canvas(&["undo", PROJECT]);
    let before_tall = read();
    assert_eq!(before_tall["overset"]["table_cells"], 0);
    canvas(&[
        "set-table-row",
        PROJECT,
        "tide",
        "3",
        "--height-mm",
        "110",
        "--exact",
        "true",
    ]);
    let tall = read();
    assert!(tall["overset"]["table_rows"].as_u64().unwrap() > 0);
    assert_eq!(tall["tables"][0]["flow"]["first_unplaced_row"], 3);
    assert_eq!(
        tall["tables"][0]["flow"]["unplaced_reason"],
        "row_group_too_tall"
    );
    let proof = canvas(&[
        "export-proof",
        PROJECT,
        "accepted.pdf",
        "--scale",
        "1",
        "--allow-overset",
        "true",
    ]);
    assert!(proof["proof"]["overset_table_rows"].as_u64().unwrap() > 0);
    assert!(
        fs::read(workspace.0.join("accepted.pdf"))
            .unwrap()
            .starts_with(b"%PDF")
    );
    rejects(&[
        "export-idml",
        PROJECT,
        "blocked.idml",
        "--allow-loss",
        "true",
    ]);
    assert!(!workspace.0.join("blocked.idml").exists());
    canvas(&["undo", PROJECT]);
    assert_eq!(read()["tables"], before_tall["tables"]);
    assert_eq!(read()["overset"], before_tall["overset"]);
    canvas(&[
        "set-table-cell",
        PROJECT,
        "tide",
        "A3",
        "--text",
        "Glass Cove",
    ]);
    assert_eq!(read()["overset"]["table_rows"], 0);
    let image = workspace
        .workspace_command("canvas", &["export", PROJECT, "-", "--board", "page-1"])
        .output()
        .unwrap();
    assert!(image.status.success());
    let svg = String::from_utf8(image.stdout).unwrap();
    assert!(svg.contains("publication-table-cell"));
    assert!(svg.contains("#193852"));
}

#[test]
fn beats_two_cli_discovers_instruments_and_round_trips_tempo_midi() {
    let workspace = Workspace::new();
    workspace.create_project();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    fs::write(workspace.0.join("pulse.wav"), support::pulse_wav(2, 44_100)).unwrap();
    let commands = audio(&["help"]);
    for verb in [
        "set-tempo-map",
        "read-beat-clock",
        "read-beat-instruments",
        "set-beat-sample",
        "set-beat-sample-controls",
        "set-beat-synth",
        "reset-beat-instrument",
    ] {
        let description = audio(&["describe", verb]);
        assert_eq!(commands["commands"][verb], description["syntax"]);
        assert!(
            description["examples"][0]
                .as_str()
                .unwrap()
                .starts_with(&format!("liris audio {verb} "))
        );
    }
    audio(&[
        "set-tempo-map",
        PROJECT,
        "--points",
        r#"[{"tick":96,"bpm":60},{"tick":192,"bpm":180}]"#,
    ]);
    let clock = audio(&[
        "read-beat-clock",
        PROJECT,
        "--tick",
        "192",
        "--if-revision",
        "1",
    ]);
    assert_eq!(clock["sample"], 72_000);
    let sample = audio(&[
        "set-beat-sample",
        PROJECT,
        "keys",
        "pulse.wav",
        "--name",
        "Bell",
        "--if-revision",
        "1",
    ]);
    assert_eq!(
        sample["slots"][4]["instrument"]["source"]["sample_rate"],
        44_100
    );
    workspace.workspace_fails(
        "audio",
        &[
            "set-beat-sample",
            PROJECT,
            "keys",
            "pulse.wav",
            "--if-revision",
            "1",
        ],
    );
    let control = audio(&[
        "set-beat-sample-controls",
        PROJECT,
        "keys",
        "--name",
        "Bell",
        "--root-key",
        "62",
        "--playback",
        "one-shot",
        "--if-revision",
        "2",
    ]);
    assert_eq!(control["slots"][4]["instrument"]["source"]["root_key"], 62);
    audio(&[
        "set-beat-synth",
        PROJECT,
        "bass",
        "--waveform",
        "triangle",
        "--if-revision",
        "3",
    ]);
    audio(&[
        "apply",
        PROJECT,
        r#"[
        {"op":"add_pattern","id":"p"},
        {"op":"add_note","pattern":"p","id":"bell","voice":"keys","start":40,"length":240,"key":62},
        {"op":"add_note","pattern":"p","id":"bass","voice":"bass","start":110,"length":32},
        {"op":"place_pattern","id":"cut","pattern":"p","start":0,"offset":40,"length":220}
    ]"#,
        "--if-revision",
        "4",
    ]);
    let midi = audio(&["export-midi", PROJECT, "song.mid", "--split", "single"]);
    assert!(!midi["warnings"].as_array().unwrap().is_empty());
    let source = audio(&["midi-info", "song.mid"]);
    assert_eq!(source["tempo_points"], 2);
    assert_eq!(source["duration_ticks"], 220);
    audio(&["import", "midi-reopened.json", "song.mid"]);
    assert_eq!(
        audio(&["read-beat-clock", "midi-reopened.json", "--tick", "192"])["sample"],
        72_000
    );
    audio(&[
        "reset-beat-instrument",
        PROJECT,
        "keys",
        "--if-revision",
        "5",
    ]);
    assert_eq!(
        audio(&["read-beat-instruments", PROJECT])["slots"][4]["instrument"]["kind"],
        "builtin"
    );
    audio(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(
        audio(&["read-beat-instruments", PROJECT])["slots"][4]["instrument"]["kind"],
        "sample"
    );
}

#[path = "support/pdf.rs"]
mod pdf_fixture;

#[test]
fn docs_pdf_page_preview_uses_stable_ids_and_guards_source_artwork() {
    let workspace = Workspace::new();
    let pdf = |args: &[&str]| workspace.workspace_ok("docs", args);
    fs::write(workspace.0.join("letter.pdf"), pdf_fixture::two_pages()).unwrap();
    pdf(&["import-pdf", PROJECT, "letter.pdf"]);
    pdf(&["rotate-pdf-page", PROJECT, "page-4", "--degrees", "90"]);
    let preview = |file: &str, page: &str, rev: &str| {
        workspace
            .workspace_command(
                "docs",
                &[
                    "preview-pdf-page",
                    PROJECT,
                    file,
                    "--page",
                    page,
                    "--if-revision",
                    rev,
                ],
            )
            .output()
            .unwrap()
    };
    let result = preview("current.svg", "page-4", "1");
    assert!(result.status.success());
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["source_only"], true);
    let source = fs::read(workspace.0.join("current.svg")).unwrap();
    assert!(String::from_utf8_lossy(&source).contains("viewBox=\"0 0 792 612\""));
    assert_eq!(source, preview("-", "page-4", "1").stdout);
    for (file, page, rev) in [
        ("current.svg", "page-6", "1"),
        ("stale.svg", "page-4", "0"),
        ("missing.svg", "page-0", "1"),
        ("wrong.pdf", "page-4", "1"),
    ] {
        assert!(!preview(file, page, rev).status.success());
        if file != "current.svg" {
            assert!(!workspace.0.join(file).exists());
        }
    }
    assert_eq!(fs::read(workspace.0.join("current.svg")).unwrap(), source);
}

#[test]
fn docs_pdf_cli_persists_search_annotations_and_portable_export() {
    let workspace = Workspace::new();
    let pdf = |args: &[&str]| workspace.workspace_ok("docs", args);
    let reject = |args: &[&str]| workspace.workspace_fails("docs", args);
    for verb in [
        "import-pdf",
        "read-pdf",
        "preview-pdf-page",
        "search-pdf",
        "move-pdf-page",
        "rotate-pdf-page",
        "remove-pdf-page",
        "set-pdf-annotation",
        "remove-pdf-annotation",
        "save-pdf-location",
        "remove-pdf-location",
        "export-pdf",
    ] {
        let describe = pdf(&["describe", verb]);
        assert_eq!(describe, pdf(&[verb, "--help"]));
        assert!(
            describe["examples"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
        );
    }
    fs::write(workspace.0.join("field.pdf"), pdf_fixture::two_pages()).unwrap();
    pdf(&["import-pdf", PROJECT, "field.pdf"]);
    let matching = pdf(&["search-pdf", PROJECT, "glacier field", "--if-revision", "0"]);
    assert_eq!(matching["hits"][0]["page"], "page-4");
    pdf(&[
        "save-pdf-location",
        PROJECT,
        "field-match",
        "--query",
        "glacier field",
        "--hit",
        "1",
        "--if-revision",
        "0",
    ]);
    pdf(&[
        "set-pdf-annotation",
        PROJECT,
        "review-a",
        "--page",
        "page-4",
        "--kind",
        "note",
        "--bounds",
        "54,110,72,128",
        "--text",
        "Compare ✓",
        "--if-revision",
        "1",
    ]);
    pdf(&[
        "move-pdf-page",
        PROJECT,
        "page-4",
        "--to",
        "2",
        "--if-revision",
        "2",
    ]);
    pdf(&[
        "rotate-pdf-page",
        PROJECT,
        "page-4",
        "--degrees",
        "90",
        "--if-revision",
        "3",
    ]);
    let read = pdf(&[
        "read-pdf",
        PROJECT,
        "--page",
        "page-4",
        "--if-revision",
        "4",
    ]);
    assert_eq!(read["pages"][0]["id"], "page-6");
    assert_eq!(read["selected"]["annotations"][0]["text"], "Compare ✓");
    assert_eq!(read["locations"][0]["position"], 2);
    assert_eq!(
        read["locations"][0]["bounds"],
        matching["hits"][0]["bounds"]
    );
    assert_ne!(
        read["locations"][0]["bounds"],
        read["locations"][0]["display_bounds"]
    );
    let payload =
        serde_json::from_slice::<Value>(&fs::read(workspace.0.join(PROJECT)).unwrap()).unwrap();
    assert_eq!(payload["pdf_assets"].as_array().unwrap().len(), 1);
    reject(&["read-pdf", PROJECT, "--if-revision", "3"]);
    reject(&[
        "rotate-pdf-page",
        PROJECT,
        "page-4",
        "--degrees",
        "90",
        "--if-revision",
        "3",
    ]);
    pdf(&["export-pdf", PROJECT, "reviewed.pdf", "--if-revision", "4"]);
    let bytes = fs::read(workspace.0.join("reviewed.pdf")).unwrap();
    let stdout = workspace
        .workspace_command("docs", &["export-pdf", PROJECT, "-", "--if-revision", "4"])
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(stdout.stdout, bytes);
    reject(&["export-pdf", PROJECT, "reviewed.pdf"]);
    pdf(&["import-pdf", "reviewed.json", "reviewed.pdf"]);
    let reopened = pdf(&["read-pdf", "reviewed.json", "--page", "page-4"]);
    assert_eq!(reopened["selected"]["annotations"][0]["id"], "review-a");
    assert_eq!(reopened["selected"]["rotation"], 90);
    pdf(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(
        pdf(&["read-pdf", PROJECT, "--page", "page-4"])["selected"]["rotation"],
        0
    );
    pdf(&["redo", PROJECT, "--if-revision", "5"]);
    assert_eq!(
        pdf(&["read-pdf", PROJECT, "--page", "page-4"])["selected"]["rotation"],
        90
    );
}

#[test]
fn canvas_components_keep_linked_roles_colors_and_prototypes_through_switch_and_detach() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let rejects = |args: &[&str]| workspace.workspace_fails("canvas", args);
    let inspect = || canvas(&["read-components", PROJECT]);
    let get =
        |id: &str| canvas(&["read-components", PROJECT, "--instance", id])["instances"][0].clone();
    workspace.ok(&["new", PROJECT, "--width", "720", "--height", "400"]);
    fs::write(
        workspace.0.join("label.ttf"),
        support::synthetic_font::synthetic_ttf(),
    )
    .unwrap();
    for (variant, background, label, shape, y, paint) in [
        (
            "primary-art",
            "primary-bg",
            "primary-label",
            "rectangle",
            "18",
            "#286372",
        ),
        (
            "quiet-art",
            "quiet-bg",
            "quiet-label",
            "rectangle",
            "86",
            "#5c6389",
        ),
        (
            "bad-art",
            "bad-bg",
            "bad-label",
            "ellipse",
            "154",
            "#8c6290",
        ),
    ] {
        workspace.ok(&[
            "create", PROJECT, shape, background, "--x", "20", "--y", y, "--width", "142",
            "--height", "46", "--fill", paint,
        ]);
        canvas(&[
            "add-text",
            PROJECT,
            label,
            "--text",
            "AB",
            "--font-file",
            "label.ttf",
            "--size",
            "15",
            "--x",
            "38",
            "--y",
            &(y.parse::<u32>().unwrap() + 12).to_string(),
            "--fill",
            "#ffffff",
        ]);
        workspace.ok(&["group", PROJECT, variant, background, label]);
    }
    canvas(&[
        "apply",
        PROJECT,
        r#"[{"op":"add_board","id":"detail","name":"Detail","x":800,"y":0,"width":320,"height":240}]"#,
    ]);
    for verb in [
        "read-components",
        "create-component",
        "add-component-variant",
        "place-component",
        "set-component-instance",
        "set-component-override",
        "clear-component-override",
        "detach-component-instance",
    ] {
        let help = canvas(&["describe", verb]);
        assert_eq!(canvas(&["help"])["commands"][verb], help["syntax"]);
        assert_eq!(canvas(&[verb, "--help"]), help);
    }
    canvas(&[
        "create-component",
        PROJECT,
        "ferry",
        "primary-art",
        "--name",
        "Ferry",
        "--variant",
        "primary",
    ]);
    let before_bad = fs::read(workspace.0.join(PROJECT)).unwrap();
    rejects(&["add-component-variant", PROJECT, "ferry", "bad", "bad-art"]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before_bad);
    canvas(&[
        "add-component-variant",
        PROJECT,
        "ferry",
        "quiet",
        "quiet-art",
    ]);
    canvas(&[
        "place-component",
        PROJECT,
        "ferry",
        "reserved",
        "--x",
        "300",
        "--y",
        "24",
    ]);
    canvas(&[
        "place-component",
        PROJECT,
        "ferry",
        "walk-up",
        "--x",
        "475",
        "--y",
        "24",
    ]);
    let before = get("reserved");
    assert_eq!(before["bounds"]["x"].as_f64(), Some(300.0));
    assert_eq!(before["bounds"]["width"].as_f64(), Some(142.0));
    let label_id = before["roles"][2]["node"].as_str().unwrap().to_owned();
    let paint_id = before["roles"][1]["node"].as_str().unwrap().to_owned();
    assert_eq!(before["roles"][1]["role"], "primary-bg");
    canvas(&[
        "set-interaction",
        PROJECT,
        &paint_id,
        "--board",
        "main",
        "--trigger",
        "click",
        "--target",
        "detail",
    ]);
    canvas(&["add-color", PROJECT, "brand", "--value", "#663399"]);
    canvas(&[
        "bind-color",
        PROJECT,
        "primary-bg",
        "--field",
        "fill",
        "--token",
        "brand",
    ]);
    canvas(&["set-color", PROJECT, "brand", "--value", "#8e482c"]);
    assert_eq!(
        get("walk-up")["roles"][1]["effective_values"]["fill"],
        "#8e482c"
    );
    assert_eq!(
        get("reserved")["roles"][1]["effective_values"]["fill_token"],
        "brand"
    );
    let revision = inspect()["revision"].to_string();
    canvas(&[
        "set-component-override",
        PROJECT,
        "reserved",
        "primary-label",
        "--text",
        "BB A",
    ]);
    rejects(&[
        "set-component-instance",
        PROJECT,
        "reserved",
        "--variant",
        "quiet",
        "--if-revision",
        &revision,
    ]);
    assert_eq!(get("reserved")["variant"], "primary");

    let state = fs::read(workspace.0.join(PROJECT)).unwrap();
    let batch = json!([
        {"op":"set","id":"primary-bg","fill":"#000000"},
        {"op":"set","id":label_id,"visible":false}
    ]);
    rejects(&["apply", PROJECT, &batch.to_string()]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), state);
    workspace.fails(&["ungroup", PROJECT, "primary-art"]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), state);
    canvas(&["set-text", PROJECT, "primary-label", "--text", "AAA"]);
    assert_eq!(
        get("walk-up")["roles"][2]["effective_values"]["text"],
        "AAA"
    );
    assert_eq!(
        get("reserved")["roles"][2]["effective_values"]["text"],
        "BB A"
    );
    assert_eq!(get("reserved")["roles"][2]["source_values"]["text"], "AAA");

    canvas(&[
        "set-component-instance",
        PROJECT,
        "reserved",
        "--variant",
        "quiet",
    ]);
    let quiet = get("reserved");
    assert_eq!(quiet["roles"][1]["node"], paint_id);
    assert_eq!(quiet["roles"][2]["node"], label_id);
    assert_eq!(quiet["roles"][1]["effective_values"]["fill"], "#5c6389");
    assert_eq!(quiet["roles"][2]["effective_values"]["text"], "BB A");
    assert_eq!(quiet["bounds"], before["bounds"]);
    assert_eq!(
        canvas(&["preview", PROJECT, "--click", &paint_id])["board"],
        "detail"
    );

    workspace.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "mate",
        "--x",
        "311",
        "--y",
        "100",
        "--width",
        "20",
        "--height",
        "20",
    ]);
    workspace.ok(&["group", PROJECT, "button-row", "reserved", "mate"]);
    let output = workspace.run(&["duplicate", PROJECT, "button-row", "copy-row"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("lose its component linkage"));
    assert_eq!(get("reserved")["roles"], quiet["roles"]);
    let svg = || {
        workspace
            .workspace_command("canvas", &["export", PROJECT, "-", "--board", "main"])
            .output()
            .unwrap()
    };
    let with_link = svg();
    assert!(with_link.status.success());
    assert!(
        String::from_utf8_lossy(&with_link.stderr).contains("without native links or variants")
    );
    canvas(&["detach-component-instance", PROJECT, "reserved"]);
    rejects(&["read-components", PROJECT, "--instance", "reserved"]);
    assert_eq!(svg().stdout, with_link.stdout);
    assert_eq!(
        canvas(&["preview", PROJECT, "--click", &paint_id])["board"],
        "detail"
    );
    canvas(&["undo", PROJECT]);
    assert_eq!(get("reserved"), quiet);
    canvas(&["redo", PROJECT]);
    workspace.ok(&["set", PROJECT, "quiet-bg", "--fill", "#127d6f"]);
    let state = workspace.ok(&["inspect", PROJECT]);
    let detached = state["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["id"] == paint_id)
        .unwrap();
    assert_eq!(detached["fill"], "#5c6389");
    assert_eq!(
        state["components"]["instances"].as_array().unwrap().len(),
        1
    );

    workspace.ok(&[
        "create",
        PROJECT,
        "ellipse",
        "seal-source",
        "--x",
        "20",
        "--y",
        "240",
        "--width",
        "12",
        "--height",
        "18",
    ]);
    canvas(&["create-component", PROJECT, "seal", "seal-source"]);
    let before_delete = fs::read(workspace.0.join(PROJECT)).unwrap();
    workspace.fails(&["delete", PROJECT, "seal-source"]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before_delete);
}

#[test]
fn canvas_components_place_a_nested_card_in_existing_auto_layout() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "960", "--height", "400"]);
    fs::write(
        workspace.0.join("label.ttf"),
        support::synthetic_font::synthetic_ttf(),
    )
    .unwrap();
    for (id, x, y, w, h) in [
        ("surface", "20", "18", "236", "126"),
        ("spacer-a", "420", "20", "18", "18"),
        ("spacer-b", "455", "20", "18", "18"),
    ] {
        workspace.ok(&[
            "create",
            PROJECT,
            "rectangle",
            id,
            "--x",
            x,
            "--y",
            y,
            "--width",
            w,
            "--height",
            h,
            "--fill",
            "#ece3cd",
        ]);
    }
    for (id, text, y) in [("title", "AB", "34"), ("note", "BA", "71")] {
        canvas(&[
            "add-text",
            PROJECT,
            id,
            "--text",
            text,
            "--font-file",
            "label.ttf",
            "--size",
            "18",
            "--x",
            "38",
            "--y",
            y,
        ]);
    }
    workspace.ok(&["group", PROJECT, "card-copy", "title", "note"]);
    workspace.ok(&["group", PROJECT, "card-art", "surface", "card-copy"]);
    canvas(&[
        "add-frame",
        PROJECT,
        "rail",
        "spacer-a",
        "spacer-b",
        "--x",
        "420",
        "--y",
        "20",
        "--direction",
        "row",
        "--width",
        "350",
        "--height",
        "180",
        "--gap",
        "8",
    ]);
    canvas(&["create-component", PROJECT, "card", "card-art"]);
    canvas(&[
        "place-component",
        PROJECT,
        "card",
        "card-one",
        "--x",
        "0",
        "--y",
        "0",
        "--parent",
        "rail",
    ]);
    canvas(&[
        "set-component-override",
        PROJECT,
        "card-one",
        "note",
        "--visible",
        "false",
    ]);
    canvas(&[
        "set-component-override",
        PROJECT,
        "card-one",
        "title",
        "--text",
        "AA B",
    ]);
    let first =
        canvas(&["read-components", PROJECT, "--instance", "card-one"])["instances"][0].clone();
    let width = first["bounds"]["width"].as_f64().unwrap();
    assert!((width - 236.0).abs() < 1e-7);
    let get_x = |item: &Value| item["bounds"]["x"].as_f64().unwrap();
    assert!(get_x(&first) > 450.0);
    canvas(&["set-frame", PROJECT, "rail", "--gap", "16"]);
    let shifted =
        canvas(&["read-components", PROJECT, "--instance", "card-one"])["instances"][0].clone();
    assert!((get_x(&shifted) - get_x(&first) - 16.0).abs() < 1e-7);
    let role = |value: &Value, key: &str| {
        value["roles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["role"] == key)
            .unwrap()
            .clone()
    };
    assert_eq!(role(&shifted, "note")["effective_values"]["visible"], false);
    assert_eq!(role(&shifted, "title")["effective_values"]["text"], "AA B");
    canvas(&["set-text", PROJECT, "title", "--text", "BB"]);
    canvas(&[
        "clear-component-override",
        PROJECT,
        "card-one",
        "title",
        "--field",
        "text",
    ]);
    let updated =
        canvas(&["read-components", PROJECT, "--instance", "card-one"])["instances"][0].clone();
    assert_eq!(role(&updated, "title")["effective_values"]["text"], "BB");
    let emitted = workspace
        .workspace_command("canvas", &["export", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(emitted.status.success());
    assert!(String::from_utf8_lossy(&emitted.stdout).contains("#ece3cd"));
}

#[test]
fn docs_pdf_form_edits_share_widget_values_and_reopen_as_real_fields() {
    let workspace = Workspace::new();
    let pdf = |args: &[&str]| workspace.workspace_ok("docs", args);
    let reject = |args: &[&str]| workspace.workspace_fails("docs", args);
    for verb in ["read-pdf-form", "set-pdf-field"] {
        assert_eq!(pdf(&["describe", verb]), pdf(&[verb, "--help"]));
    }
    fs::write(workspace.0.join("paper.pdf"), pdf_fixture::classic_form()).unwrap();
    pdf(&["import-pdf", PROJECT, "paper.pdf"]);
    let original = pdf(&["read-pdf-form", PROJECT, "--if-revision", "0"]);
    assert_eq!(
        original["fields"][0]["widgets"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        original["fields"][1]["widgets"][0]["display_bounds"],
        json!([68.0, 50.0, 88.0, 70.0])
    );
    assert_eq!(original["fields"][2]["read_only"], true);
    reject(&["set-pdf-field", PROJECT, "field-11", "--text", "Revised"]);
    reject(&["set-pdf-field", PROJECT, "field-7", "--checked", "true"]);
    pdf(&[
        "set-pdf-field",
        PROJECT,
        "field-7",
        "--text",
        "New winter team",
        "--if-revision",
        "0",
    ]);
    pdf(&[
        "set-pdf-field",
        PROJECT,
        "field-10",
        "--checked",
        "true",
        "--if-revision",
        "1",
    ]);
    reject(&["read-pdf-form", PROJECT, "--if-revision", "1"]);
    let second = pdf(&["read-pdf-form", PROJECT, "--page", "page-5"]);
    assert_eq!(second["fields"][0]["value"], "New winter team");
    assert_eq!(second["fields"][1]["value"], true);
    pdf(&["export-pdf", PROJECT, "completed.pdf", "--if-revision", "2"]);
    let bytes = fs::read(workspace.0.join("completed.pdf")).unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("/AcroForm"));
    assert!(String::from_utf8_lossy(&bytes).contains("/AS /Ready"));
    pdf(&["import-pdf", "complete.json", "completed.pdf"]);
    let reopened = pdf(&["read-pdf-form", "complete.json"]);
    assert_eq!(
        reopened["fields"][0]["widgets"].as_array().unwrap().len(),
        2
    );
    assert_eq!(reopened["fields"][0]["value"], "New winter team");
    assert_eq!(reopened["fields"][1]["value"], true);
    assert_eq!(reopened["fields"][2]["read_only"], true);
    pdf(&["undo", PROJECT, "--if-revision", "2"]);
    assert_eq!(
        pdf(&["read-pdf-form", PROJECT])["fields"][1]["value"],
        false
    );
    pdf(&["redo", PROJECT, "--if-revision", "3"]);
    assert_eq!(pdf(&["read-pdf-form", PROJECT])["fields"][1]["value"], true);
}

#[test]
fn docs_pdf_privacy_discovers_missing_helpers_without_exposing_stdin() {
    let workspace = Workspace::new();
    fs::write(workspace.0.join("source.pdf"), pdf_fixture::two_pages()).unwrap();
    let command = |args: &[&str]| {
        let mut command = workspace.workspace_command("docs", args);
        command
            .env("LIRIS_QPDF", "untrusted-relative-qpdf")
            .env("LIRIS_PYHANKO_PYTHON", "untrusted-relative-python");
        command
    };
    let status = command(&["pdf-security-status"]).output().unwrap();
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["passwords"]["available"], false);
    assert_eq!(status["signatures"]["available"], false);
    let mut open = command(&["import-protected-pdf", PROJECT, "source.pdf"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    open.stdin
        .take()
        .unwrap()
        .write_all(b"sample-stdin-canary\n")
        .unwrap();
    let result = open.wait_with_output().unwrap();
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(!result.status.success());
    assert!(error.contains("Local qpdf is unavailable"));
    assert!(!error.contains("sample-stdin-canary"));
    assert!(result.stdout.is_empty());
    assert!(!workspace.0.join(PROJECT).exists());
    let result = command(&["verify-pdf-signatures", "source.pdf"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(
        String::from_utf8(result.stderr)
            .unwrap()
            .contains("Local pyHanko is unavailable")
    );
}

#[test]
fn docs_pdf_redaction_is_export_only_and_irreversible() {
    let workspace = Workspace::new();
    let pdf = |args: &[&str]| workspace.workspace_ok("docs", args);
    let reject = |args: &[&str]| workspace.workspace_fails("docs", args);
    for verb in [
        "set-pdf-redaction",
        "remove-pdf-redaction",
        "review-pdf-redaction",
        "export-redacted-pdf",
    ] {
        assert_eq!(pdf(&["describe", verb]), pdf(&[verb, "--help"]));
    }
    fs::write(workspace.0.join("source.pdf"), pdf_fixture::two_pages()).unwrap();
    pdf(&["import-pdf", PROJECT, "source.pdf"]);
    reject(&["export-redacted-pdf", PROJECT, "empty.pdf"]);
    reject(&[
        "set-pdf-redaction",
        PROJECT,
        "outside",
        "--page",
        "page-4",
        "--bounds",
        "0,0,900,900",
    ]);
    pdf(&[
        "set-pdf-redaction",
        PROJECT,
        "glacier",
        "--page",
        "page-4",
        "--bounds",
        "50,160,200,186",
        "--if-revision",
        "0",
    ]);
    let review = pdf(&[
        "review-pdf-redaction",
        PROJECT,
        "--dpi",
        "72",
        "--if-revision",
        "1",
    ]);
    assert_eq!(review["ready"], true);
    assert_eq!(review["page_count"], 2);
    assert_eq!(review["affected_pages"], 1);
    assert_eq!(review["pages_losing_text_search"], 2);
    assert_eq!(pdf(&["read-pdf", PROJECT])["pending_redactions"], 1);
    for output in ["-", "leak.pdf"] {
        reject(&["export-pdf", PROJECT, output]);
        reject(&["export-pdf", PROJECT, output, "--allow-unredacted", "false"]);
    }
    reject(&[
        "export-redacted-pdf",
        PROJECT,
        "leak.pdf",
        "--allow-unredacted",
        "true",
    ]);
    assert!(!workspace.0.join("leak.pdf").exists());
    pdf(&[
        "export-pdf",
        PROJECT,
        "original-content.pdf",
        "--allow-unredacted",
        "true",
    ]);
    let original = fs::read(workspace.0.join("original-content.pdf")).unwrap();
    assert!(String::from_utf8_lossy(&original).contains("Glacier field notes"));
    reject(&[
        "export-redacted-pdf",
        PROJECT,
        "stale.pdf",
        "--if-revision",
        "0",
    ]);
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    pdf(&[
        "export-redacted-pdf",
        PROJECT,
        "flattened.pdf",
        "--dpi",
        "72",
        "--if-revision",
        "1",
    ]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
    let output = fs::read(workspace.0.join("flattened.pdf")).unwrap();
    let cli = workspace
        .workspace_command(
            "docs",
            &[
                "export-redacted-pdf",
                PROJECT,
                "-",
                "--dpi",
                "72",
                "--if-revision",
                "1",
            ],
        )
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(output, cli.stdout);
    pdf(&["import-pdf", "flat.json", "flattened.pdf"]);
    assert_eq!(
        pdf(&["search-pdf", "flat.json", "Moraine survey"])["hits"],
        json!([])
    );
    assert_eq!(
        pdf(&["search-pdf", PROJECT, "Glacier field"])["hits"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    reject(&[
        "export-redacted-pdf",
        PROJECT,
        "flattened.pdf",
        "--dpi",
        "72",
    ]);
    pdf(&[
        "remove-pdf-redaction",
        PROJECT,
        "glacier",
        "--if-revision",
        "1",
    ]);
    assert_eq!(pdf(&["review-pdf-redaction", PROJECT])["ready"], false);
}

#[test]
fn penpot_component_source_stays_visible_above_its_backdrop() {
    let w = Workspace::new();
    let canvas = |args: &[&str]| w.workspace_ok("canvas", args);
    canvas(&["new", PROJECT, "--width", "96", "--height", "64"]);
    w.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "sky",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "96",
        "--height",
        "64",
        "--fill",
        "#17274a",
    ]);
    w.ok(&[
        "create", PROJECT, "ellipse", "light", "--x", "8", "--y", "8", "--width", "30", "--height",
        "32", "--fill", "#ff8053",
    ]);
    canvas(&[
        "create-component",
        PROJECT,
        "lantern",
        "light",
        "--name",
        "Lantern",
    ]);
    canvas(&[
        "place-component",
        PROJECT,
        "lantern",
        "second",
        "--x",
        "52",
        "--y",
        "8",
    ]);
    canvas(&["export-penpot", PROJECT, "night.penpot"]);
    canvas(&["import-penpot", "returned.json", "night.penpot"]);
    w.ok(&["render", PROJECT, "before.png"]);
    w.ok(&["render", "returned.json", "after.png"]);
    assert_eq!(
        fs::read(w.0.join("before.png")).unwrap(),
        fs::read(w.0.join("after.png")).unwrap()
    );

    // A new foreground object straddles the source. A single screen
    // cannot represent both the background and foreground ordering.
    w.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "tag",
        "--x",
        "8",
        "--y",
        "16",
        "--width",
        "40",
        "--height",
        "4",
        "--fill",
        "#ffffff",
    ]);
    let report = canvas(&["inspect-penpot-export", PROJECT]);
    assert!(
        report["report"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("stacking order"))
    );
    w.workspace_fails("canvas", &["export-penpot", PROJECT, "unreviewed.penpot"]);
    assert!(!w.0.join("unreviewed.penpot").exists());
}

#[test]
fn canvas_penpot_round_trip_keeps_editable_sources_variants_tokens_layout_and_navigation() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let rejects = |args: &[&str]| workspace.workspace_fails("canvas", args);
    workspace.ok(&["new", PROJECT, "--width", "350", "--height", "200"]);
    let font = workspace.0.join("label.ttf");
    fs::write(
        &font,
        include_bytes!("../src/docs/slides/fonts/DejaVuSans.ttf"),
    )
    .unwrap();
    let rectangle = |id, x, y, fill| {
        json!({
            "op":"create","id":id,"kind":"rectangle","x":x,"y":y,"width":142,"height":46,"fill":fill
        })
    };
    let component = |edit| json!({"op":"component","edit":edit});
    let seed = json!([
        rectangle("primary-bg", 20, 230, "#286372"),
        rectangle("quiet-bg", 20, 300, "#5c6389"),
        {"op":"add_board","id":"detail","name":"Confirmation","x":380,"y":0,"width":350,"height":200},
        {"op":"add_color","id":"accent","name":"Surface.Accent","value":"#286372"},
        {"op":"bind_color","id":"primary-bg","field":"fill","token":"accent"},
        {"op":"add_color_mode","id":"night","name":"Night"},
        {"op":"set_color","id":"accent","mode":"night","value":"#7456a5"},
        {"op":"create","kind":"rectangle","id":"first","x":0,"y":0,"width":50,"height":30,"fill":"#e6bb63"},
        {"op":"create","kind":"ellipse","id":"second","x":0,"y":0,"width":50,"height":30,"fill":"#739dba"},
    ]);
    canvas(&["apply", PROJECT, &seed.to_string()]);
    for (id, y, text) in [
        ("primary", "244", "Book a ferry"),
        ("quiet", "314", "Check next sail"),
    ] {
        canvas(&[
            "add-text",
            PROJECT,
            &format!("{id}-label"),
            "--text",
            text,
            "--font-file",
            "label.ttf",
            "--size",
            "15",
            "--x",
            "37",
            "--y",
            y,
            "--fill",
            "#ffffff",
        ]);
        workspace.ok(&[
            "group",
            PROJECT,
            &format!("{id}-art"),
            &format!("{id}-bg"),
            &format!("{id}-label"),
        ]);
    }
    canvas(&[
        "add-frame",
        PROJECT,
        "rail",
        "first",
        "second",
        "--x",
        "10",
        "--y",
        "100",
        "--width",
        "280",
        "--height",
        "60",
        "--direction",
        "row",
        "--gap",
        "12",
        "--padding",
        "8,8,8,8",
    ]);
    let setup = json!([
        component(
            json!({"action":"create","id":"button","root":"primary-art","name":"Booking button","variant":"primary","variant_name":"Primary"})
        ),
        component(
            json!({"action":"add_variant","id":"button","root":"quiet-art","variant":"quiet","name":"Quiet"})
        ),
        component(
            json!({"action":"place","id":"booking-a","component":"button","variant":"primary","name":"First booking","x":20,"y":24})
        ),
        component(
            json!({"action":"place","id":"booking-b","component":"button","variant":"quiet","name":"Second booking","x":175,"y":24})
        ),
        component(
            json!({"action":"set_override","id":"booking-b","role":"primary-label","fields":{"text":"Two seats"}})
        ),
    ]);
    canvas(&["apply", PROJECT, &setup.to_string()]);
    let state = canvas(&["read-components", PROJECT, "--instance", "booking-a"]);
    let bg = state["instances"][0]["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|role| role["role"] == "primary-bg")
        .unwrap();
    let link = json!([{"op":"set_interaction","id":bg["node"],"board":"main","trigger":"click","action":"navigate","target":"detail"}]);
    canvas(&["apply", PROJECT, &link.to_string()]);
    let revision = workspace.inspect()["revision"]
        .as_u64()
        .unwrap()
        .to_string();
    for verb in [
        "inspect-penpot",
        "import-penpot",
        "inspect-penpot-place",
        "place-penpot",
        "inspect-penpot-export",
        "export-penpot",
    ] {
        let info = canvas(&["describe", verb]);
        assert_eq!(info["verb"], verb);
        assert!(!info["examples"].as_array().unwrap().is_empty());
        assert_eq!(canvas(&[verb, "--help"]), info);
    }
    let export = canvas(&["inspect-penpot-export", PROJECT, "--if-revision", &revision]);
    assert_eq!(export["report"]["components"], 1);
    assert_eq!(export["report"]["variants"], 2);
    assert_eq!(export["report"]["instances"], 2);
    assert_eq!(export["report"]["bindings"], 2);
    assert_eq!(export["report"]["interactions"], 1);
    assert_eq!(export["report"]["warnings"], json!([]));
    canvas(&[
        "export-penpot",
        PROJECT,
        "design.penpot",
        "--if-revision",
        &revision,
    ]);
    rejects(&["export-penpot", PROJECT, "design.penpot"]);
    rejects(&[
        "export-penpot",
        PROJECT,
        "stale.penpot",
        "--if-revision",
        "0",
    ]);
    assert!(!workspace.0.join("stale.penpot").exists());
    let source_report = canvas(&["inspect-penpot", "design.penpot"]);
    assert_eq!(source_report["components"], 1);
    assert_eq!(source_report["instances"], 2);
    assert_eq!(source_report["interactions"], 1);
    assert_eq!(source_report["warnings"], json!([]));
    let reopened = "reopened.json";
    canvas(&["import-penpot", reopened, "design.penpot"]);
    let reopened_state = canvas(&["inspect", reopened]);
    let screen = reopened_state["artboards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|board| board["name"] == "Confirmation")
        .unwrap();
    assert_eq!(screen["x"], 380.0);
    let rail = reopened_state["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "rail")
        .unwrap();
    assert_eq!(rail["frame"]["gap"], 12.0);
    let state = canvas(&["read-components", reopened]);
    let first = state["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|instance| instance["bounds"]["x"] == 20.0)
        .unwrap();
    let second = state["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|instance| instance["bounds"]["x"] == 175.0)
        .unwrap();
    let first_bg = first["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|role| role["effective_values"]["fill"] == "#286372")
        .unwrap();
    let second_text = second["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|role| role["effective_values"]["text"] == "Two seats")
        .unwrap();
    let first_bg_id = first_bg["node"].as_str().unwrap();
    let token = reopened_state["color_tokens"][0]["id"].as_str().unwrap();
    let source_id = first_bg["source"].as_str().unwrap();
    let change = json!([
        {"op":"set_color","id":token,"value":"#007744"},
        {"op":"set","id":source_id,"width":160}
    ]);
    canvas(&["apply", reopened, &change.to_string(), "--if-revision", "0"]);
    let edited = canvas(&["inspect", reopened]);
    let bg = edited["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["id"] == first_bg_id)
        .unwrap();
    assert_eq!(bg["fill"], "#007744");
    assert_eq!(bg["width"], 160.0);
    let retained = canvas(&["read-components", reopened]);
    let second_now = retained["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|instance| instance["id"] == second["id"])
        .unwrap();
    assert!(
        second_now["roles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|role| role["node"] == second_text["node"]
                && role["effective_values"]["text"] == "Two seats")
    );

    canvas(&[
        "new",
        "destination.json",
        "--width",
        "350",
        "--height",
        "200",
    ]);
    // A new destination's initial board covers the linked button. Its
    // imported hotspot must still navigate from the imported screen.
    canvas(&["new", "stacked.json", "--width", "1024", "--height", "600"]);
    canvas(&[
        "place-penpot",
        "stacked.json",
        "design.penpot",
        "--if-revision",
        "0",
    ]);
    let stacked = canvas(&["inspect-penpot-export", "stacked.json"]);
    assert_eq!(stacked["report"]["interactions"], 1);
    assert!(
        stacked["report"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|msg| msg.as_str().unwrap().contains("overlapping"))
    );
    canvas(&[
        "export-penpot",
        "stacked.json",
        "stacked.penpot",
        "--allow-loss",
        "true",
    ]);
    assert_eq!(
        canvas(&["inspect-penpot", "stacked.penpot"])["interactions"],
        1
    );
    let preview = canvas(&[
        "inspect-penpot-place",
        "destination.json",
        "design.penpot",
        "--library-only",
        "true",
        "--if-revision",
        "0",
    ]);
    assert_eq!(preview["collisions"], json!([]));
    assert_eq!(preview["report"]["instances"], 0);
    rejects(&[
        "place-penpot",
        "destination.json",
        "design.penpot",
        "--library-only",
        "true",
    ]);
    canvas(&[
        "place-penpot",
        "destination.json",
        "design.penpot",
        "--library-only",
        "true",
        "--if-revision",
        "0",
    ]);
    let snapshot = canvas(&["read-components", "destination.json"]);
    assert_eq!(snapshot["definitions"].as_object().unwrap().len(), 1);
    assert!(snapshot["instances"].as_array().unwrap().is_empty());
    let colliding = canvas(&[
        "inspect-penpot-place",
        "destination.json",
        "design.penpot",
        "--library-only",
        "true",
        "--if-revision",
        "1",
    ]);
    assert!(
        colliding["collisions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry == "Component name \"Booking button\"")
    );
    let before = fs::read(workspace.0.join("destination.json")).unwrap();
    rejects(&[
        "place-penpot",
        "destination.json",
        "design.penpot",
        "--library-only",
        "true",
        "--if-revision",
        "1",
    ]);
    assert_eq!(
        fs::read(workspace.0.join("destination.json")).unwrap(),
        before
    );
    canvas(&["undo", "destination.json", "--if-revision", "1"]);
    assert!(
        canvas(&["read-components", "destination.json"])["definitions"]
            .as_object()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn aaf_cli_selects_one_track_and_reopens_with_exact_clip_ranges() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    fs::write(
        workspace.0.join("edit.aaf"),
        support::aaf::file(support::aaf::Case::default()),
    )
    .unwrap();
    fs::write(workspace.0.join("source.wav"), support::aaf::mono_wav()).unwrap();
    let plan = audio(&["read-aaf", "edit.aaf"]);
    let id = plan["tracks"][0]["clips"][0]["source"].as_str().unwrap();
    let mapping = format!("{id}=source.wav");
    for verb in ["read-aaf", "import-aaf", "place-aaf"] {
        for describe in [&audio as &dyn Fn(&[&str]) -> Value, &video] {
            let spec = describe(&["describe", verb]);
            assert!(spec["syntax"].as_str().unwrap().contains(verb));
            assert!(spec["examples"][0].as_str().unwrap().contains(verb));
        }
    }
    workspace.workspace_fails(
        "audio",
        &["import-aaf", "missing.json", "edit.aaf", "--tracks", "7"],
    );
    assert!(!workspace.0.join("missing.json").exists());
    audio(&[
        "import-aaf",
        PROJECT,
        "edit.aaf",
        "--tracks",
        "7",
        "--media",
        &mapping,
        "--offset-samples",
        "321",
    ]);
    let state = audio(&["inspect", PROJECT]);
    assert_eq!(state["audio"]["clips"][0]["start"], 561);
    assert_eq!(state["audio"]["clips"][0]["offset"], 1250);
    assert_eq!(state["audio"]["clips"][0]["length"], 840);
    assert_eq!(state["tracks"]["audio"][0]["name"], "Rain");
    workspace.workspace_fails(
        "audio",
        &[
            "place-aaf",
            PROJECT,
            "edit.aaf",
            "--tracks",
            "7",
            "--media",
            &mapping,
            "--if-revision",
            "1",
        ],
    );
    assert_eq!(audio(&["inspect", PROJECT]), state);
    audio(&[
        "place-aaf",
        PROJECT,
        "edit.aaf",
        "--tracks",
        "7",
        "--media",
        &mapping,
        "--prefix",
        "new",
        "--if-revision",
        "0",
    ]);
    assert_eq!(
        audio(&["inspect", PROJECT])["tracks"]["audio"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    audio(&["undo", PROJECT, "--if-revision", "1"]);
    let restored = audio(&["inspect", PROJECT]);
    assert_eq!(restored["audio"], state["audio"]);
    assert_eq!(restored["tracks"], state["tracks"]);
}

#[test]
fn docs_report_cli_describes_guards_persists_and_exports_pdf() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let reject = |args: &[&str]| workspace.workspace_fails("docs", args);
    let help = docs(&["help"]);
    for verb in [
        "start-report",
        "read-report",
        "render-report-page",
        "export-report",
        "set-report-style",
        "apply-report-style",
        "remove-report-style",
        "set-report-section",
        "remove-report-section",
        "set-report-table",
        "remove-report-table",
        "set-report-reference",
        "remove-report-reference",
    ] {
        let description = docs(&["describe", verb]);
        assert_eq!(description, docs(&[verb, "--help"]));
        assert_eq!(description["syntax"], help["commands"][verb]);
        assert!(
            description["examples"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item
                    .as_str()
                    .unwrap()
                    .starts_with(&format!("liris docs {verb} ")))
        );
    }
    docs(&["new", PROJECT]);
    docs(&[
        "add-paragraph",
        PROJECT,
        "opening",
        "--text",
        "Café observations",
    ]);
    docs(&[
        "add-paragraph",
        PROJECT,
        "methods",
        "--text",
        "Methods",
        "--after",
        "opening",
    ]);
    docs(&[
        "start-report",
        PROJECT,
        "--width",
        "360",
        "--height",
        "300",
        "--margin",
        "30",
        "--if-revision",
        "2",
    ]);
    docs(&[
        "set-report-style",
        PROJECT,
        "lead",
        "--name",
        "Field lead",
        "--size",
        "16",
    ]);
    docs(&["apply-report-style", PROJECT, "opening", "--style", "lead"]);
    docs(&[
        "set-report-section",
        PROJECT,
        "appendix",
        "--start",
        "methods",
        "--start-number",
        "7",
        "--header",
        "Appendix",
    ]);
    docs(&[
        "set-report-table",
        PROJECT,
        "readings",
        "--after",
        "opening",
        "--rows",
        r#"[["Station","Depth"],["Ridge","80 cm"]]"#,
        "--header",
        "true",
    ]);
    docs(&[
        "set-report-reference",
        PROJECT,
        "method-ref",
        "--paragraph",
        "opening",
        "--target",
        "methods",
        "--format",
        "page",
        "--prefix",
        " See page ",
        "--suffix",
        ".",
    ]);
    let read = docs(&["read-report", PROJECT, "--page", "1", "--if-revision", "8"]);
    assert_eq!(read["report"]["assignments"]["opening"], "lead");
    assert_eq!(read["references"]["method-ref"]["text"], " See page 7.");
    assert_eq!(read["references"]["method-ref"]["physical"], 2);
    assert_eq!(
        read["page"]["blocks"][0]["lines"][0],
        "Café observations See page 7."
    );
    reject(&["read-report", PROJECT, "--if-revision", "7"]);
    reject(&[
        "set-report-section",
        PROJECT,
        "appendix",
        "--start",
        "methods",
        "--if-revision",
        "7",
    ]);
    docs(&["render-report-page", PROJECT, "proof.svg", "--page", "2"]);
    assert!(
        fs::read_to_string(workspace.0.join("proof.svg"))
            .unwrap()
            .contains("Appendix")
    );
    docs(&["export-report", PROJECT, "proof.pdf", "--if-revision", "8"]);
    let bytes = fs::read(workspace.0.join("proof.pdf")).unwrap();
    let output = workspace
        .workspace_command(
            "docs",
            &["export-report", PROJECT, "-", "--if-revision", "8"],
        )
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, bytes);
    reject(&["export-report", PROJECT, "proof.pdf"]);
    docs(&["export", PROJECT, "report.docx"]);
    docs(&["undo", PROJECT, "--if-revision", "8"]);
    assert_eq!(docs(&["read-report", PROJECT])["references"], json!({}));
    docs(&["redo", PROJECT, "--if-revision", "9"]);
    assert_eq!(
        docs(&["read-report", PROJECT])["references"],
        read["references"]
    );
}

#[test]
fn live_compound_retains_members_repairs_result_and_preserves_nested_undo() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.ok(args);
    let read = || draw(&["read-compounds", PROJECT, "banner"])["compounds"][0].clone();
    workspace.ok(&["new", PROJECT, "--width", "240", "--height", "160"]);
    let seed = json!([
        {"op":"create","id":"back","kind":"rectangle","x":12,"y":16,"width":68,"height":52,"fill":"#c06a42","stroke":"#512c2c","stroke_width":2},
        {"op":"create","id":"marker","kind":"rectangle","x":2,"y":3,"width":5,"height":8,"fill":"#459a65"},
        {"op":"create","id":"middle","kind":"rectangle","x":44,"y":26,"width":76,"height":52,"fill":"#45899e","stroke":"#224568","stroke_width":3},
        {"op":"create","id":"front","kind":"rectangle","x":62,"y":44,"width":71,"height":57,"fill":"#8b6db4","stroke":"#52345a","stroke_width":4}
    ]);
    draw(&["apply", PROJECT, &seed.to_string()]);
    for verb in [
        "read-compounds",
        "make-compound",
        "set-compound-mode",
        "move-compound-member",
        "release-compound",
        "expand-compound",
        "divide-shapes",
        "trim-shapes",
        "crop-shapes",
    ] {
        assert_eq!(draw(&["describe", verb]), draw(&[verb, "--help"]));
        assert!(
            !draw(&["describe", verb])["examples"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    draw(&[
        "make-compound",
        PROJECT,
        "banner",
        "front",
        "back",
        "middle",
        "--name",
        "Harbor banner",
        "--if-revision",
        "1",
    ]);
    let initial = read();
    assert_eq!(initial["result"], "banner-result");
    assert_eq!(initial["bounds"]["width"], 121.0);
    assert_eq!(initial["bounds"]["height"], 85.0);
    let order = |status: &Value| {
        status["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|member| member["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&initial), ["back", "middle", "front"]);
    let result = |state: &Value| {
        state["layers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|layer| layer["id"] == "banner-result")
            .unwrap()
            .clone()
    };
    let before = result(&workspace.inspect());
    draw(&[
        "set-compound-mode",
        PROJECT,
        "banner",
        "middle",
        "--mode",
        "subtract",
        "--if-revision",
        "2",
    ]);
    let mixed = result(&workspace.inspect());
    assert_ne!(before["d"], mixed["d"]);
    draw(&[
        "move",
        PROJECT,
        "middle",
        "--x",
        "58",
        "--y",
        "26",
        "--if-revision",
        "3",
    ]);
    assert_ne!(mixed["d"], result(&workspace.inspect())["d"]);
    draw(&["set", PROJECT, "front", "--visible", "false"]);
    let hidden = result(&workspace.inspect());
    assert_eq!(hidden["fill"], "#8b6db4");
    assert_eq!(read()["bounds"]["width"], 68.0);
    let path = workspace.0.join(PROJECT);
    let prior = fs::read(&path).unwrap();
    let illegal = json!([
        {"op":"move","id":"middle","x":60,"y":31},
        {"op":"set","id":"banner-result","fill":"#aa3377"},
        {"op":"compound","edit":{"action":"set_mode","id":"banner","member":"middle","mode":"add"}}
    ]);
    workspace.fails(&["apply", PROJECT, &illegal.to_string()]);
    workspace.fails(&["delete", PROJECT, "middle"]);
    workspace.fails(&["duplicate", PROJECT, "banner", "copy"]);
    workspace.fails(&[
        "set-compound-mode",
        PROJECT,
        "banner",
        "--mode",
        "exclude",
        "--if-revision",
        "1",
    ]);
    assert_eq!(fs::read(&path).unwrap(), prior);
    draw(&["set", PROJECT, "middle", "--locked", "true"]);
    workspace.fails(&["move", PROJECT, "middle", "--x", "65", "--y", "25"]);
    workspace.fails(&["expand-compound", PROJECT, "banner"]);
    draw(&["set", PROJECT, "middle", "--locked", "false"]);
    draw(&["set", PROJECT, "front", "--visible", "true"]);
    draw(&["move-compound-member", PROJECT, "banner", "front", "2"]);
    assert_eq!(order(&read()), ["back", "front", "middle"]);
    draw(&["move-compound-member", PROJECT, "banner", "front", "3"]);
    draw(&["group", PROJECT, "layout", "marker", "banner"]);
    draw(&["transform", PROJECT, "layout", "--translate", "13,9"]);
    draw(&["transform", PROJECT, "banner", "--translate", "4,7"]);
    workspace.fails(&["duplicate", PROJECT, "layout", "layout-copy"]);
    let nested = read();
    assert_eq!(nested["bounds"]["x"], 29.0);
    assert_eq!(nested["bounds"]["y"], 32.0);
    draw(&[
        "apply",
        PROJECT,
        r#"[{"op":"set_interaction","board":"main","id":"middle","trigger":"click","action":"back"}]"#,
    ]);
    let nested_revision = workspace.inspect()["revision"].as_u64().unwrap();
    let nested_geometry = result(&workspace.inspect());

    let mut damaged: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let projection = damaged["document"]["layers"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|layer| layer["id"] == "banner-result")
        .unwrap();
    projection["d"] = json!("M0 0 L3 0 L3 3 Z");
    projection["width"] = json!(91);
    fs::write(workspace.0.join("recover.json"), damaged.to_string()).unwrap();
    let clean = draw(&["inspect", "recover.json"]);
    assert_eq!(result(&clean)["d"], nested_geometry["d"]);
    assert_eq!(result(&clean)["width"], nested_geometry["width"]);

    draw(&[
        "release-compound",
        PROJECT,
        "banner",
        "--if-revision",
        &nested_revision.to_string(),
    ]);
    let released = workspace.inspect();
    assert!(released.get("compounds").is_none());
    assert_eq!(draw(&["bounds", PROJECT, "middle"])["x"], 75.0);
    assert_eq!(draw(&["bounds", PROJECT, "middle"])["y"], 42.0);
    assert_eq!(released["selection"], "front");
    assert_eq!(released["interactions"][0]["id"], "middle");
    draw(&["undo", PROJECT]);
    assert_eq!(read(), nested);
    draw(&["expand-compound", PROJECT, "banner"]);
    let expanded = workspace.inspect();
    let path = expanded["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["id"] == "banner")
        .unwrap();
    assert_eq!(path["d"], nested_geometry["d"]);
    assert_eq!(path["name"], "Harbor banner");
    assert_eq!(draw(&["bounds", PROJECT, "banner"])["x"], 29.0);
    assert!(expanded.get("compounds").is_none());
    assert!(expanded.get("interactions").is_none());
    draw(&["undo", PROJECT]);
    assert_eq!(read(), nested);
    draw(&["ungroup", PROJECT, "layout"]);
    assert_eq!(read()["bounds"], nested["bounds"]);
    draw(&[
        "set-compound-mode",
        PROJECT,
        "banner",
        "--mode",
        "intersect",
    ]);
    draw(&["move", PROJECT, "middle", "--x", "200", "--y", "110"]);
    assert_eq!(read()["empty"], true);
    assert!(read()["bounds"].is_null());
    workspace.fails(&["expand-compound", PROJECT, "banner"]);
    draw(&["release-compound", PROJECT, "banner"]);
    assert_eq!(draw(&["read-compounds", PROJECT])["compounds"], json!([]));
}

#[test]
fn pathfinder_divide_trim_and_crop_make_independent_editable_regions() {
    let workspace = Workspace::new();
    for (verb, expected, keep_stroke) in [
        ("divide-shapes", 7, true),
        ("trim-shapes", 3, false),
        ("crop-shapes", 1, false),
    ] {
        let project = format!("{verb}.json");
        workspace.ok(&["new", &project, "--width", "160", "--height", "120"]);
        let seed = json!([
            {"op":"create","id":"back","kind":"rectangle","x":12,"y":16,"width":68,"height":52,"fill":"#c06a42","stroke":"#512c2c","stroke_width":2},
            {"op":"create","id":"middle","kind":"rectangle","x":44,"y":26,"width":76,"height":52,"fill":"#45899e","stroke":"#224568","stroke_width":3},
            {"op":"create","id":"front","kind":"rectangle","x":62,"y":44,"width":71,"height":57,"fill":"#8b6db4","stroke":"#52345a","stroke_width":4}
        ]);
        workspace.ok(&["apply", &project, &seed.to_string()]);
        workspace.fails(&[
            verb,
            &project,
            "stale",
            "back",
            "middle",
            "front",
            "--if-revision",
            "0",
        ]);
        workspace.ok(&[
            verb,
            &project,
            "pieces",
            "back",
            "middle",
            "front",
            "--if-revision",
            "1",
        ]);
        let state = workspace.ok(&["inspect", &project]);
        let layers = state["layers"].as_array().unwrap();
        assert_eq!(layers.len(), expected);
        assert!(
            layers
                .iter()
                .all(|layer| layer["kind"] == "path" && (layer["stroke"] != "none") == keep_stroke)
        );
        assert_eq!(
            state["groups"][0]["members"].as_array().unwrap().len(),
            expected
        );
        if verb == "crop-shapes" {
            assert_eq!(layers[0]["fill"], "#45899e");
            assert_eq!(layers[0]["width"], 58.0);
            assert_eq!(layers[0]["height"].as_f64().unwrap().round(), 34.0);
        }
        workspace.ok(&[
            "move-point",
            &project,
            "pieces-1",
            "--segment",
            "0",
            "--point",
            "0",
            "--x",
            "4",
            "--y",
            "12",
        ]);
        workspace.ok(&["undo", &project]);
        workspace.ok(&["undo", &project]);
        let back = workspace.ok(&["inspect", &project]);
        assert_eq!(back["layers"][0]["id"], "back");
        assert_eq!(back["layers"][2]["id"], "front");
        assert!(back.get("groups").is_none());
    }
    let project = "nested-division.json";
    workspace.ok(&["new", project, "--width", "200", "--height", "140"]);
    let nested = json!([
        {"op":"create","kind":"path","id":"ring","x":0,"y":0,"width":100,"height":100,
            "fill":"#286372","fill_rule":"evenodd",
            "d":"M0 0 L100 0 L100 100 L0 100 Z M20 20 L80 20 L80 80 L20 80 Z M40 40 L60 40 L60 60 L40 60 Z"},
        {"op":"create","kind":"rectangle","id":"tile","x":130,"y":12,"width":18,"height":20,"fill":"#cc6622"}
    ]);
    workspace.ok(&["apply", project, &nested.to_string()]);
    workspace.ok(&["divide-shapes", project, "pieces", "ring", "tile"]);
    let split = workspace.ok(&["inspect", project]);
    let shapes = split["layers"].as_array().unwrap();
    assert_eq!(shapes.len(), 3);
    let ring_parts = shapes
        .iter()
        .filter(|shape| shape["fill"] == "#286372")
        .map(|shape| shape["d"].as_str().unwrap().matches('M').count())
        .collect::<Vec<_>>();
    assert_eq!(ring_parts, [2, 1]);
}

#[test]
fn video_multicam_cli_discovers_guarded_edits_and_reopens_graded_cuts() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "16", "--height", "16"]);
    video(&["set-timeline", PROJECT, "--fps", "24", "--frames", "6"]);
    for (name, color) in [("west", [120, 50, 30, 255]), ("east", [35, 70, 185, 255])] {
        let directory = workspace.0.join(name);
        fs::create_dir_all(&directory).unwrap();
        for index in 0..6 {
            let color = [color[0] + index, color[1], color[2], color[3]];
            fs::write(
                directory.join(format!("take_{index:03}.png")),
                support::photo_png(color),
            )
            .unwrap();
        }
        video(&["place-sequence", PROJECT, name, name]);
    }
    let verbs = [
        "read-multicam",
        "create-multicam",
        "switch-angle",
        "remove-multicam-cut",
        "set-multicam-angle",
        "set-multicam-grade",
        "set-multicam-audio",
        "set-multicam-range",
        "remove-multicam",
    ];
    let help = video(&["help"]);
    for verb in verbs {
        let discovery = video(&["describe", verb]);
        assert_eq!(discovery["syntax"], help["commands"][verb]);
        assert!(
            discovery["examples"][0]
                .as_str()
                .unwrap()
                .starts_with(&format!("liris video {verb} "))
        );
    }
    let created = video(&[
        "create-multicam",
        PROJECT,
        "program",
        "--start",
        "0",
        "--end",
        "5",
        "--angle",
        "west:1",
        "--angle",
        "east:0",
        "--if-revision",
        "3",
    ]);
    assert_eq!(created["revision"], 4);
    workspace.workspace_fails(
        "video",
        &["switch-angle", PROJECT, "2", "east", "--if-revision", "3"],
    );
    assert_eq!(
        video(&["switch-angle", PROJECT, "2", "east", "--if-revision", "4"])["revision"],
        5
    );
    let graded = video(&[
        "set-multicam-grade",
        PROJECT,
        "--frame",
        "2",
        "--saturation",
        "0",
        "--if-revision",
        "5",
    ]);
    assert_eq!(graded["revision"], 6);
    let read = video(&["read-multicam", PROJECT, "--if-revision", "6"]);
    assert_eq!(read["multicam"]["cuts"][1]["grade"]["saturation"], 0.0);
    let output = workspace
        .workspace_command("video", &["render", PROJECT, "-", "--frame", "2"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (_, _, rgba) = decode_rgba_png(&output.stdout);
    assert_eq!(rgba[0], rgba[1]);
    assert_eq!(rgba[1], rgba[2]);
    video(&["undo", PROJECT, "--if-revision", "6"]);
    let restored = video(&["read-multicam", PROJECT]);
    assert_eq!(restored["revision"], 7);
    assert_eq!(
        restored["multicam"]["cuts"][1]["grade"]["saturation"],
        100.0
    );
    video(&["remove-multicam", PROJECT, "--if-revision", "7"]);
    let removed = video(&["inspect", PROJECT]);
    assert!(removed["multicam"].is_null());
    assert_eq!(removed["layers"].as_array().unwrap().len(), 2);
    assert!(
        removed["layers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|layer| layer["visible"] == true)
    );
    video(&["undo", PROJECT, "--if-revision", "8"]);
    let reopened = video(&["inspect", PROJECT]);
    assert_eq!(reopened["multicam"]["cuts"][1]["angle"], "east");
    assert_eq!(reopened["layers"][0]["visible"], false);
    assert_eq!(reopened["layers"][1]["visible"], false);
}

#[test]
fn docs_interchange_cli_exchanges_reports_and_guards_outputs() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let reject = |args: &[&str]| workspace.workspace_fails("docs", args);
    let help = docs(&["help"]);
    assert!(
        help["commands"]["import"]
            .as_str()
            .unwrap()
            .contains("odt|rtf|doc")
    );
    assert!(
        help["commands"]["export"]
            .as_str()
            .unwrap()
            .contains("odt|rtf|pdf")
    );
    assert_eq!(docs(&["describe", "export"]), docs(&["export", "--help"]));
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r#"[
      {"op":"add_paragraph","id":"title","text":"Moraine survey"},
      {"op":"add_paragraph","id":"method","text":"Methods","after":"title"},
      {"op":"edit_report","edit":{"kind":"set-paper","paper":{"width":360,"height":300,"margin":36}}},
      {"op":"edit_report","edit":{"kind":"set-section","id":"appendix","section":{"start":"method","header":"Appendix","start_number":7}}},
      {"op":"edit_report","edit":{"kind":"set-table","id":"rows","table":{"after":"title","caption":"Sites","header":true,"rows":[["Site","Depth"],["Ridge","80 cm"]]}}},
      {"op":"edit_report","edit":{"kind":"set-reference","id":"page","reference":{"paragraph":"title","target":"method","format":"page","prefix":" See page ","suffix":"."}}}
    ]"#,
    ]);
    for format in ["docx", "odt"] {
        let file = format!("report.{format}");
        let reopened = format!("{format}.json");
        let output = docs(&["export", PROJECT, &file, "--if-revision", "1"]);
        assert_eq!(output["format"], format);
        let streamed = workspace
            .workspace_command(
                "docs",
                &[
                    "export",
                    PROJECT,
                    "-",
                    "--format",
                    format,
                    "--if-revision",
                    "1",
                ],
            )
            .output()
            .unwrap();
        assert!(streamed.status.success());
        assert_eq!(streamed.stdout, fs::read(workspace.0.join(&file)).unwrap());
        reject(&["export", PROJECT, &file]);
        reject(&["export", PROJECT, "stale.odt", "--if-revision", "0"]);
        assert!(!workspace.0.join("stale.odt").exists());
        docs(&["import", &reopened, &file]);
        reject(&["import", &reopened, &file]);
        let model = docs(&["read-report", &reopened]);
        assert_eq!(model["report"]["tables"]["table-1"]["rows"][1][1], "80 cm");
        assert_eq!(model["references"]["reference-1"]["label"], "7");
        assert_eq!(model["references"]["reference-1"]["physical"], 2);
    }
    reject(&["export", PROJECT, "report.rtf"]);
    reject(&["export", PROJECT, "report.doc"]);
    docs(&["export", PROJECT, "report.pdf"]);
    let stream = workspace
        .workspace_command("docs", &["export-report", PROJECT, "-"])
        .output()
        .unwrap();
    assert!(stream.status.success());
    assert_eq!(
        stream.stdout,
        fs::read(workspace.0.join("report.pdf")).unwrap()
    );
}

#[test]
fn video_motion_scene_cli_keys_rig_masks_and_mattes_with_revisioned_history() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "120", "--height", "80"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "18"]);
    workspace.workspace_ok("draw", &["apply",PROJECT,r##"[
        {"op":"create","id":"card","kind":"rectangle","x":40,"y":25,"width":40,"height":30,"fill":"#ce7140"},
        {"op":"create","id":"shutter","kind":"rectangle","x":36,"y":8,"width":44,"height":64,"fill":"#aaaaaa"}
    ]"##]);
    for verb in [
        "read-motion",
        "set-mask-key",
        "set-matte",
        "set-depth-key",
        "set-camera-key",
        "set-light-key",
        "remove-motion-key",
        "clear-layer-motion",
        "clear-motion",
    ] {
        let details = video(&["describe", verb]);
        assert!(
            details["syntax"]
                .as_str()
                .unwrap()
                .starts_with(&format!("liris video {verb} "))
        );
        assert!(!details["examples"][0].as_str().unwrap().is_empty());
    }
    video(&[
        "set-mask-key",
        PROJECT,
        "card",
        "0",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "40",
        "--height",
        "30",
        "--if-revision",
        "2",
    ]);
    video(&[
        "set-mask-key",
        PROJECT,
        "card",
        "12",
        "--x",
        "6",
        "--y",
        "0",
        "--width",
        "34",
        "--height",
        "30",
        "--opacity",
        "0.4",
    ]);
    video(&[
        "set-matte",
        PROJECT,
        "card",
        "shutter",
        "--mode",
        "luma-inverted",
    ]);
    video(&["set-depth-key", PROJECT, "card", "0", "--z", "0"]);
    video(&[
        "set-camera-key",
        PROJECT,
        "12",
        "--x",
        "68",
        "--y",
        "40",
        "--zoom",
        "90",
        "--distance",
        "80",
    ]);
    video(&[
        "set-light-key",
        PROJECT,
        "12",
        "--intensity",
        "50",
        "--color",
        "#ffe2a0",
        "--if-revision",
        "7",
    ]);
    let sample = video(&["read-motion", PROJECT, "--frame", "6", "--if-revision", "8"]);
    assert_eq!(
        sample["motion"]["sample"]["layers"]["card"]["mask"]["x"],
        3.0
    );
    assert_eq!(
        sample["motion"]["sample"]["layers"]["card"]["matte"]["mode"],
        "luma_inverted"
    );
    assert_eq!(sample["motion"]["sample"]["light"]["intensity"], 0.5);
    workspace.workspace_fails(
        "video",
        &[
            "set-depth-key",
            PROJECT,
            "card",
            "6",
            "--z",
            "-100",
            "--if-revision",
            "8",
        ],
    );
    workspace.workspace_fails("video", &["clear-motion", PROJECT, "--if-revision", "7"]);
    let saved = video(&["read-motion", PROJECT, "--if-revision", "8"]);
    assert!(!saved["motion"]["scene"].is_null());
    video(&["clear-motion", PROJECT, "--if-revision", "8"]);
    assert!(video(&["read-motion", PROJECT])["motion"]["scene"].is_null());
    video(&["undo", PROJECT, "--if-revision", "9"]);
    assert_eq!(
        video(&["read-motion", PROJECT])["motion"]["scene"],
        saved["motion"]["scene"]
    );
}

#[test]
fn draw_appearance_tiles_copy_art_wrap_transparency_and_roundtrip_svg() {
    let workspace = Workspace::new();
    let run = |args: &[&str]| workspace.ok(args);
    let render = |project: &str, scale: &str| {
        let rendered = workspace.run(&["render", project, "-", "--scale", scale]);
        assert!(
            rendered.status.success(),
            "{}",
            String::from_utf8_lossy(&rendered.stderr)
        );
        rendered.stdout
    };
    run(&["new", PROJECT, "--width", "180", "--height", "132"]);
    let seed = json!([
        {"op":"create","id":"motif","kind":"rectangle","x":6,"y":2,"width":10,"height":8,"fill":"#388aca"},
        {"op":"create","id":"panel","kind":"rectangle","x":30,"y":18,"width":130,"height":99,"fill":"#ead6b0"},
        {"op":"create","id":"label","kind":"ellipse","x":12,"y":102,"width":14,"height":14,"fill":"#d34f33"}
    ]);
    run(&["apply", PROJECT, &seed.to_string()]);
    run(&[
        "create-pattern",
        PROJECT,
        "seam",
        "motif",
        "--name",
        "Open seam",
        "--width",
        "20",
        "--height",
        "16",
        "--origin",
        "12,2",
        "--if-revision",
        "1",
    ]);
    run(&[
        "bind-pattern",
        PROJECT,
        "panel",
        "seam",
        "--matrix",
        "1,0,0,1,33,19",
        "--if-revision",
        "2",
    ]);
    let state = run(&["inspect", PROJECT]);
    assert_eq!(
        state["draw_appearance"]["tiles"]["seam"]["period"],
        json!([20.0, 16.0])
    );
    let original_tile = state["patterns"]["seam"].clone();
    for scale in [1, 2, 4] {
        let bytes = render(PROJECT, &scale.to_string());
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut rgba = vec![0; reader.output_buffer_size().unwrap()];
        let page = reader.next_frame(&mut rgba).unwrap();
        let at = |x: u32, y: u32| -> &[u8] {
            let start = ((y * scale * page.width + x * scale) * 4) as usize;
            &rgba[start..start + 4]
        };
        assert_eq!(at(34, 21), &[56, 138, 202, 255]);
        assert_eq!(at(40, 21)[3], 0);
        assert_eq!(at(51, 21), &[56, 138, 202, 255]);
    }
    run(&[
        "set",
        PROJECT,
        "motif",
        "--fill",
        "#fd6b59",
        "--if-revision",
        "3",
    ]);
    assert_eq!(
        run(&["inspect", PROJECT])["patterns"]["seam"],
        original_tile
    );
    run(&[
        "replace-pattern-art",
        PROJECT,
        "seam",
        "motif",
        "--if-revision",
        "4",
    ]);
    let replacement = run(&["inspect", PROJECT])["patterns"]["seam"]["art"][0].clone();
    assert_eq!(replacement["fill"], "#fd6b59");
    assert_eq!(
        replacement["transform"],
        original_tile["art"][0]["transform"]
    );
    run(&["undo", PROJECT]);
    assert_eq!(
        run(&["inspect", PROJECT])["patterns"]["seam"],
        original_tile
    );
    run(&[
        "place-pattern-art",
        PROJECT,
        "seam",
        "editable",
        "--x",
        "5",
        "--y",
        "30",
    ]);
    run(&["set", PROJECT, "editable-1", "--fill", "#8000cc"]);
    assert_eq!(
        run(&["inspect", PROJECT])["patterns"]["seam"],
        original_tile
    );
    workspace.fails(&["remove-pattern", PROJECT, "seam"]);
    run(&[
        "set-pattern",
        PROJECT,
        "seam",
        "--layout",
        "brick-row",
        "--offset",
        "0.6",
    ]);
    run(&[
        "add-live-effect",
        PROJECT,
        "panel",
        "--kind",
        "drop-shadow",
        "--x",
        "7",
        "--y",
        "3",
        "--blur",
        "6",
        "--color",
        "#482146",
        "--opacity",
        "0.45",
    ]);
    run(&[
        "add-live-effect",
        PROJECT,
        "panel",
        "--kind",
        "gaussian-blur",
        "--radius",
        "2",
    ]);
    run(&["move-live-effect", PROJECT, "panel", "1", "0"]);
    run(&["export", PROJECT, "exchange.svg"]);
    let svg = fs::read_to_string(workspace.0.join("exchange.svg")).unwrap();
    assert!(svg.contains("data-liris-layout=\"brick-row\""));
    assert!(svg.contains("patternTransform=\"matrix(1 0 0 1 33 19)\""));
    assert!(svg.contains("<feMerge"));
    run(&["import", "reopened.json", "exchange.svg"]);
    assert_eq!(render(PROJECT, "2"), render("reopened.json", "2"));
    let reopened = run(&["read-appearance", "reopened.json", "panel"]);
    assert_eq!(
        reopened["appearance"]["effects"][0]["kind"],
        "gaussian-blur"
    );
    assert_eq!(reopened["appearance"]["pattern"]["pattern"], "seam");
    assert_eq!(reopened["patterns"][0]["layout"], "brick-row");
    run(&["enable-live-effect", PROJECT, "panel", "0", "false"]);
    assert!(
        run(&["inspect", PROJECT])["draw_appearance"]["svg_losses"]
            .to_string()
            .contains("bypassed")
    );
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    workspace.fails(&[
        "bind-pattern",
        PROJECT,
        "panel",
        "seam",
        "--if-revision",
        "0",
    ]);
    workspace.fails(&[
        "bind-pattern",
        PROJECT,
        "panel",
        "seam",
        "--matrix",
        "0,0,0,1,0,0",
    ]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
    run(&[
        "bind-pattern",
        PROJECT,
        "panel",
        "seam",
        "--matrix",
        "100,0,0,100,0,0",
    ]);
    workspace.fails(&["render", PROJECT, "big.png", "--scale", "8"]);
}

#[test]
fn draw_appearance_gradient_midpoints_reverse_and_repeat_with_svg_roundtrip() {
    let workspace = Workspace::new();
    workspace.ok(&["new", PROJECT, "--width", "80", "--height", "40"]);
    let gradient = json!({"kind":"radial","cx":0.55,"cy":0.5,"fx":0.45,"fy":0.5,"r":0.5,
        "spread":"reflect","repeats":3,"stops":[{"offset":0,"color":"#002244","midpoint":0.2},
        {"offset":0.4,"color":"#446688","opacity":0.6,"midpoint":0.7},{"offset":1,"color":"#88aacc"}]});
    workspace.ok(&[
        "create",
        PROJECT,
        "rectangle",
        "ramp",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "80",
        "--height",
        "40",
        "--gradient",
        &gradient.to_string(),
    ]);
    workspace.ok(&["reverse-gradient", PROJECT, "ramp", "--if-revision", "1"]);
    let current = workspace.ok(&["read-appearance", PROJECT, "ramp"]);
    let reverse = &current["appearance"]["gradient"];
    assert_eq!(reverse["stops"][0]["color"], "#88aacc");
    assert!((reverse["stops"][0]["midpoint"].as_f64().unwrap() - 0.3).abs() < 1e-10);
    assert_eq!(reverse["stops"][1]["midpoint"], 0.8);
    assert_eq!(reverse["repeats"], 3);
    workspace.ok(&["export", PROJECT, "ramp.svg"]);
    let svg = fs::read_to_string(workspace.0.join("ramp.svg")).unwrap();
    assert!(svg.contains("data-liris-repeats=\"3\""));
    assert_eq!(svg.matches("data-liris-midpoint=").count(), 2);
    workspace.ok(&["import", "ramp-copy.json", "ramp.svg"]);
    let reopened = workspace.ok(&["read-appearance", "ramp-copy.json", "ramp"]);
    let imported = &reopened["appearance"]["gradient"];
    assert_eq!(imported["stops"], reverse["stops"]);
    assert!((imported["r"].as_f64().unwrap() - 0.5).abs() < 1e-10);
    assert_eq!(imported["repeats"], 3);
    for verb in workspace.ok(&["help"])["appearance"]["commands"]
        .as_array()
        .unwrap()
    {
        let verb = verb.as_str().unwrap();
        let description = workspace.ok(&["describe", verb]);
        assert_eq!(workspace.ok(&[verb, "--help"]), description);
        assert!(description["examples"][0].as_str().unwrap().contains(verb));
    }
}

#[test]
fn docs_workbook_exchange_retains_opaque_vba_across_guarded_history() {
    use std::io::{Cursor, Read};
    use zip::ZipArchive;

    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let reject = |args: &[&str]| workspace.workspace_fails("docs", args);
    fs::write(
        workspace.0.join("field.xlsm"),
        support::workbook_fixture::xlsm(None, false, true),
    )
    .unwrap();
    reject(&["import", PROJECT, "field.xlsm"]);
    reject(&["import", PROJECT, "field.xlsm", "--format", "xlsx"]);
    assert!(!workspace.0.join(PROJECT).exists());
    docs(&["import", PROJECT, "field.xlsm", "--preserve-vba"]);
    let info = docs(&["read-workbook-macros", PROJECT, "--if-revision", "0"]);
    assert_eq!(info["retained"], true);
    assert_eq!(info["bytes"], 1536);
    assert_eq!(
        info["sha256"],
        "a4cc51315c9cec0a967dc301564ccb834adcc6824c8a1862450e14ee592e283f"
    );
    assert_eq!(info["worksheets"][0]["code_name"], "FieldSurvey");
    assert_eq!(info["workbook_code_name"], "FieldBook");
    let state = docs(&["inspect", PROJECT]);
    assert_eq!(state["docs"]["workbook_macros"]["sha256"], info["sha256"]);
    assert!(
        !state["docs"]["workbook_macros"]
            .as_object()
            .unwrap()
            .contains_key("data")
    );
    assert!(state["docs"]["workbook_macros"]["bytes"].is_number());
    assert_eq!(
        docs(&["read-range", PROJECT, "sheet-2", "A1"])["rows"][0][0]["value"].as_f64(),
        Some(160.0)
    );
    reject(&["rename-sheet", PROJECT, "sheet-1", "--name", "Renamed"]);
    reject(&["export", PROJECT, "field-copy.xlsm"]);
    reject(&["export", PROJECT, "field-copy.xlsx"]);
    docs(&[
        "set-cell",
        PROJECT,
        "sheet-1",
        "B1",
        "--input",
        "125",
        "--if-revision",
        "0",
    ]);
    assert_eq!(
        docs(&["read-range", PROJECT, "sheet-2", "A1"])["rows"][0][0]["value"].as_f64(),
        Some(250.0)
    );
    docs(&[
        "export",
        PROJECT,
        "field-copy.xlsm",
        "--preserve-vba",
        "--if-revision",
        "1",
    ]);
    let bytes = fs::read(workspace.0.join("field-copy.xlsm")).unwrap();
    let stdout = workspace
        .workspace_command(
            "docs",
            &[
                "export",
                PROJECT,
                "-",
                "--format",
                "xlsm",
                "--preserve-vba",
                "--if-revision",
                "1",
            ],
        )
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(stdout.stdout, bytes);
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut payload = Vec::new();
    zip.by_name("xl/vbaProject.bin")
        .unwrap()
        .read_to_end(&mut payload)
        .unwrap();
    assert_eq!(payload, support::workbook_fixture::inert_compound());
    docs(&[
        "import",
        "round-trip.json",
        "field-copy.xlsm",
        "--preserve-vba",
    ]);
    assert_eq!(
        docs(&["read-workbook-macros", "round-trip.json"])["sha256"],
        info["sha256"]
    );
    reject(&["remove-workbook-macros", PROJECT, "--if-revision", "0"]);
    docs(&["remove-workbook-macros", PROJECT, "--if-revision", "1"]);
    assert_eq!(docs(&["read-workbook-macros", PROJECT])["retained"], false);
    docs(&["export", PROJECT, "field-copy.xlsx"]);
    docs(&["undo", PROJECT, "--if-revision", "2"]);
    assert_eq!(
        docs(&["read-workbook-macros", PROJECT])["sha256"],
        info["sha256"]
    );
    docs(&["redo", PROJECT, "--if-revision", "3"]);
    docs(&["rename-sheet", PROJECT, "sheet-1", "--name", "Renamed"]);
}

#[test]
fn docs_workbook_exchange_imports_ods_saved_values_and_rejects_unbound_macro_packages() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let reject = |args: &[&str]| workspace.workspace_fails("docs", args);
    fs::write(
        workspace.0.join("values.ods"),
        support::workbook_fixture::ods(None, true),
    )
    .unwrap();
    docs(&["import", PROJECT, "values.ods"]);
    let read = docs(&["read-range", PROJECT, "sheet-1", "A1:C2"]);
    assert_eq!(read["rows"][0][0]["value"], "005");
    assert_eq!(read["rows"][0][1]["value"].as_f64(), Some(46371.0));
    assert_eq!(read["rows"][0][2]["value"].as_f64(), Some(0.125));
    assert_eq!(read["rows"][1][0]["value"], "Café  ridge\n東京");
    assert_eq!(read["rows"][1][1]["value"].as_f64(), Some(999.0));
    assert!(read["rows"][1][2].is_null());
    assert_eq!(read["rows"][1][1]["input"], "999");
    let linked = docs(&["read-range", PROJECT, "sheet-2", "A1:B1"]);
    assert_eq!(linked["rows"][0][0]["value"], true);
    assert_eq!(linked["rows"][0][1]["value"], "=literal");
    docs(&["export", PROJECT, "values.xlsx"]);
    reject(&["export", PROJECT, "illegal.ods"]);
    fs::write(
        workspace.0.join("uncached.ods"),
        support::workbook_fixture::ods(None, false),
    )
    .unwrap();
    reject(&["import", "uncached.json", "uncached.ods"]);
    fs::write(
        workspace.0.join("active.ods"),
        support::workbook_fixture::ods(Some("Scripts/placeholder"), true),
    )
    .unwrap();
    reject(&["import", "active.json", "active.ods"]);
    for (name, body) in [
        (
            "sidecar.xlsm",
            support::workbook_fixture::xlsm(Some("xl/vbaProjectSignature.bin"), false, true),
        ),
        (
            "external.xlsm",
            support::workbook_fixture::xlsm(None, true, true),
        ),
        (
            "missing.xlsm",
            support::workbook_fixture::xlsm(None, false, false),
        ),
    ] {
        fs::write(workspace.0.join(name), body).unwrap();
        reject(&["import", "rejected.json", name, "--preserve-vba"]);
        assert!(!workspace.0.join("rejected.json").exists());
    }
}

#[test]
fn video_expression_queue_replays_revision_and_preserves_existing_outputs() {
    let workspace = Workspace::new();
    let video = |args: &[&str]| workspace.workspace_ok("video", args);
    video(&["new", PROJECT, "--width", "120", "--height", "80"]);
    video(&["set-timeline", PROJECT, "--fps", "12", "--frames", "12"]);
    workspace.workspace_ok(
        "draw",
        &[
            "create",
            PROJECT,
            "rectangle",
            "lamp",
            "--x",
            "40",
            "--y",
            "27",
            "--width",
            "40",
            "--height",
            "26",
            "--fill",
            "#c46836",
        ],
    );
    video(&[
        "set-key",
        PROJECT,
        "lamp",
        "--frame",
        "0",
        "--opacity",
        "0.7",
    ]);
    video(&[
        "set-expression",
        PROJECT,
        "lamp",
        "opacity",
        "value + 0.15*sin(time*pi)",
        "--if-revision",
        "3",
    ]);
    video(&["set-blur", PROJECT, "lamp", "2"]);
    video(&["set-expression", PROJECT, "lamp", "blur", "value + 2*time"]);
    let sampled = video(&["read-expressions", PROJECT, "6"]);
    assert_eq!(
        sampled["expressions"]["sample"]["sampled_blur"]["lamp"],
        3.0
    );
    let job = video(&[
        "queue-render",
        PROJECT,
        "png",
        "6",
        "6",
        "--if-revision",
        "6",
    ]);
    let id = job["id"].as_str().unwrap();
    video(&["render", PROJECT, "snapshot.png", "--frame", "6"]);
    video(&["set-expression", PROJECT, "lamp", "opacity", "1/0"]);
    assert_eq!(video(&["run-render", PROJECT, id])["status"], "done");
    video(&["export-render", PROJECT, id, "finished.png"]);
    assert_eq!(
        fs::read(workspace.0.join("snapshot.png")).unwrap(),
        fs::read(workspace.0.join("finished.png")).unwrap()
    );
    workspace.workspace_fails("video", &["export-render", PROJECT, id, "finished.png"]);
    let failed = video(&[
        "queue-render",
        PROJECT,
        "png",
        "6",
        "6",
        "--if-revision",
        "7",
    ]);
    let failed = failed["id"].as_str().unwrap();
    assert_eq!(video(&["run-render", PROJECT, failed])["status"], "failed");
    let pending = video(&[
        "queue-render",
        PROJECT,
        "apng",
        "0",
        "11",
        "--if-revision",
        "7",
    ]);
    let pending = pending["id"].as_str().unwrap();
    assert_eq!(
        video(&["cancel-render", PROJECT, pending])["status"],
        "cancelled"
    );
    workspace.workspace_fails(
        "video",
        &["export-render", PROJECT, pending, "cancelled.png"],
    );
    let list = video(&["list-renders", PROJECT]);
    assert_eq!(list["jobs"].as_array().unwrap().len(), 3);
}

#[test]
fn draw_vector_pdf_imports_editable_geometry_and_guards_placement() {
    let workspace = Workspace::new();
    fs::write(
        workspace.0.join("portable.ai"),
        pdf_fixture::vector_artwork(true, false),
    )
    .unwrap();
    fs::write(
        workspace.0.join("action.pdf"),
        pdf_fixture::vector_artwork(false, true),
    )
    .unwrap();
    let report = workspace.ok(&["inspect-vector-pdf", "portable.ai"]);
    assert_eq!(report["width"], 90.0);
    assert_eq!(report["height"], 120.0);
    assert_eq!(report["path_count"], 1);
    assert_eq!(report["warnings"].as_array().unwrap().len(), 1);
    workspace.fails(&["inspect-vector-pdf", "action.pdf"]);
    workspace.fails(&["import-vector-pdf", PROJECT, "portable.ai"]);
    assert!(!workspace.0.join(PROJECT).exists());
    workspace.ok(&[
        "import-vector-pdf",
        PROJECT,
        "portable.ai",
        "--allow-loss",
        "true",
    ]);
    let editable = workspace.ok(&["inspect", PROJECT, "pdf-path-1"]);
    assert_eq!(editable["fill"], "#336699");
    assert_eq!(editable["stroke"], "#1a1a1a");
    assert_eq!(editable["stroke_style"]["dashes"], json!([4.0, 3.0]));
    let points = workspace.ok(&["points", PROJECT, "pdf-path-1"]);
    assert!(points.to_string().contains("\"command\":\"C\""));
    workspace.ok(&[
        "move-point",
        PROJECT,
        "pdf-path-1",
        "--segment",
        "1",
        "--point",
        "0",
        "--x",
        "42",
        "--y",
        "59",
        "--if-revision",
        "0",
    ]);
    workspace.ok(&[
        "export-vector-pdf",
        PROJECT,
        "edited.ai",
        "--if-revision",
        "1",
    ]);
    let exported = fs::read(workspace.0.join("edited.ai")).unwrap();
    assert!(exported.starts_with(b"%PDF-1.7"));
    assert!(!exported.windows(12).any(|word| word == b"EmbeddedFile"));
    workspace.ok(&["import-vector-pdf", "edited.json", "edited.ai"]);
    workspace.fails(&[
        "export-vector-pdf",
        PROJECT,
        "edited.ai",
        "--if-revision",
        "1",
    ]);
    assert_eq!(fs::read(workspace.0.join("edited.ai")).unwrap(), exported);
    workspace.fails(&[
        "place-vector-pdf",
        PROJECT,
        "portable.ai",
        "badge",
        "--allow-loss",
        "true",
        "--if-revision",
        "0",
    ]);
    workspace.ok(&[
        "place-vector-pdf",
        PROJECT,
        "portable.ai",
        "badge",
        "--x",
        "20",
        "--y",
        "11",
        "--allow-loss",
        "true",
        "--if-revision",
        "1",
    ]);
    let placed = workspace.ok(&["inspect", PROJECT]);
    assert!(
        placed["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|group| group["id"] == "badge")
    );
    workspace.ok(&["undo", PROJECT, "--if-revision", "2"]);
    let undone = workspace.ok(&["inspect", PROJECT]);
    assert!(
        !undone["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|group| group["id"] == "badge")
    );
    workspace.fails(&["inspect-vector-pdf", "portable.ai", "--page", "2"]);
    workspace.ok(&["export-vector-pdf", PROJECT, "all.pdf", "--all", "true"]);
    for command in workspace.ok(&["help"])["vector_pdf"]["commands"]
        .as_array()
        .unwrap()
    {
        let verb = command.as_str().unwrap();
        assert_eq!(
            workspace.ok(&["describe", verb]),
            workspace.ok(&[verb, "--help"])
        );
    }
}

#[test]
fn draw_vector_pdf_roundtrips_clipped_rgb_gradient_and_board_dimensions() {
    let workspace = Workspace::new();
    fs::write(workspace.0.join("ramp.svg"),r##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="56">
        <defs><linearGradient id="ramp"><stop offset="0" stop-color="#30527a"/><stop offset="0.6" stop-color="#b46856"/><stop offset="1" stop-color="#f1c879"/></linearGradient>
        <clipPath id="trim"><path d="M4 4 L92 4 L92 52 L4 52 Z M44 22 L60 22 L60 33 L44 33 Z" clip-rule="evenodd"/></clipPath></defs>
        <g clip-path="url(#trim)"><rect id="picture" x="0" y="0" width="96" height="56" fill="url(#ramp)"/></g>
        </svg>"##).unwrap();
    workspace.ok(&["import", PROJECT, "ramp.svg"]);
    workspace.ok(&["export-vector-pdf", PROJECT, "painted.pdf"]);
    let pdf_bytes = fs::read(workspace.0.join("painted.pdf")).unwrap();
    let pdf = String::from_utf8_lossy(&pdf_bytes);
    assert!(pdf.contains("/ShadingType 2"));
    assert!(pdf.contains("W* n"));
    workspace.ok(&["import-vector-pdf", "reopened.json", "painted.pdf"]);
    let reopened = workspace.ok(&["inspect", "reopened.json", "pdf-path-1"]);
    assert_eq!(reopened["gradient"]["stops"].as_array().unwrap().len(), 3);
    for scale in ["1", "2", "4"] {
        let before = workspace.run(&["render", PROJECT, "-", "--scale", scale]);
        let after = workspace.run(&["render", "reopened.json", "-", "--scale", scale]);
        assert!(before.status.success() && after.status.success());
        assert_eq!(before.stdout, after.stdout);
    }
    workspace.fails(&["inspect-vector-pdf-export", PROJECT, "--board", "missing"]);
    workspace.fails(&["export-vector-pdf", PROJECT, "bad.svg"]);
}

#[path = "support/draw_animation.rs"]
mod draw_animation_fixture;

#[test]
fn draw_animation_import_fla_xfl_retains_symbols_morphs_spans_and_pixels() {
    use draw_animation_fixture::{CHIP, XFL, archive};
    let workspace = Workspace::new();
    fs::write(workspace.0.join("stage.fla"), archive(false)).unwrap();
    fs::write(workspace.0.join("unsafe.fla"), archive(true)).unwrap();
    fs::create_dir_all(workspace.0.join("Stage/LIBRARY")).unwrap();
    fs::write(workspace.0.join("Stage/DOMDocument.xml"), XFL).unwrap();
    fs::write(workspace.0.join("Stage/Stage.xfl"), "PROXY-CS5").unwrap();
    fs::write(workspace.0.join("Stage/LIBRARY/Chip.xml"), CHIP).unwrap();
    let report = workspace.ok(&["inspect-draw-animation", "stage.fla"]);
    assert_eq!(report["fps"], 12.0);
    assert_eq!(report["frames"], 7);
    assert_eq!(report["symbol_count"], 1);
    assert_eq!(report["layers"][0]["keyframes"][0]["tween"], "classic");
    assert_eq!(report["layers"][1]["keyframes"][0]["tween"], "shape");
    assert_eq!(report["layers"][1]["keyframes"][2]["objects"], 0);
    assert!(report["warnings"].as_array().unwrap().is_empty());
    workspace.ok(&["import-draw-animation", PROJECT, "stage.fla"]);
    workspace.ok(&["import-draw-animation", "folder.json", "Stage/Stage.xfl"]);
    workspace.fails(&["inspect-draw-animation", "unsafe.fla"]);
    let project = workspace.ok(&["inspect", PROJECT]);
    let layers = project["layers"].as_array().unwrap();
    let classic = layers
        .iter()
        .find(|layer| layer["id"] == "xfl-1-0-1")
        .unwrap();
    assert_eq!(classic["keyframes"][1]["x"], 60.0);
    assert_eq!(classic["instance"]["symbol"], "graphic-1");
    assert_eq!(classic["span"], json!({"start":0,"end":4}));
    let morph = layers
        .iter()
        .find(|layer| layer["id"] == "xfl-2-0-1")
        .unwrap();
    assert_eq!(morph["keyframes"][1]["shape"]["fill"], "#805040");
    for frame in 0..7 {
        let frame = frame.to_string();
        let fla = workspace.run(&["render", PROJECT, "-", "--frame", &frame]);
        let xfl = workspace.run(&["render", "folder.json", "-", "--frame", &frame]);
        assert!(fla.status.success() && xfl.status.success());
        assert_eq!(fla.stdout, xfl.stdout);
    }
    let snapshot = liris::ProjectFile::new(workspace.0.join(PROJECT))
        .read()
        .unwrap();
    let frame = snapshot.document.at_frame(2).unwrap();
    let svg = frame.svg().unwrap();
    let reopened = liris::Document::from_svg(&svg).unwrap();
    let image = frame.render_png(None, 2, None).unwrap();
    assert_eq!(image, reopened.render_png(None, 2, None).unwrap());
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    workspace.fails(&[
        "replace-draw-animation",
        PROJECT,
        "unsafe.fla",
        "--if-revision",
        "0",
    ]);
    workspace.fails(&[
        "replace-draw-animation",
        PROJECT,
        "stage.fla",
        "--if-revision",
        "9",
    ]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
}

#[test]
fn draw_animation_import_svg_transform_and_opacity_remain_editable() {
    let workspace = Workspace::new();
    fs::write(workspace.0.join("motion.svg"), draw_animation_fixture::SVG).unwrap();
    let report = workspace.ok(&["inspect-draw-animation", "motion.svg", "--fps", "12"]);
    assert_eq!(report["animated_channels"], 3);
    assert_eq!(report["frames"], 13);
    workspace.ok(&[
        "import-draw-animation",
        PROJECT,
        "motion.svg",
        "--fps",
        "12",
    ]);
    let sample = workspace.ok(&["sample", PROJECT, "--frame", "6"]);
    let badge = sample["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["id"] == "badge")
        .unwrap();
    assert_eq!(badge["x"], 57.5);
    assert_eq!(badge["y"], 32.5);
    assert_eq!(badge["opacity"], 0.4);
    let risky =
        draw_animation_fixture::SVG.replace("dur=\"1s\"", "dur=\"1s\" repeatCount=\"indefinite\"");
    fs::write(workspace.0.join("warning.svg"), risky).unwrap();
    let report = workspace.ok(&["inspect-draw-animation", "warning.svg"]);
    assert!(!report["warnings"].as_array().unwrap().is_empty());
    workspace.fails(&[
        "replace-draw-animation",
        PROJECT,
        "warning.svg",
        "--if-revision",
        "0",
    ]);
    workspace.ok(&[
        "replace-draw-animation",
        PROJECT,
        "warning.svg",
        "--allow-loss",
        "true",
        "--if-revision",
        "0",
    ]);
    assert_eq!(workspace.ok(&["inspect", PROJECT])["timeline"]["frames"], 1);
    workspace.ok(&["undo", PROJECT, "--if-revision", "1"]);
    assert_eq!(
        workspace.ok(&["inspect", PROJECT])["timeline"]["frames"],
        13
    );
    for verb in workspace.ok(&["help"])["animation_import"]["commands"]
        .as_array()
        .unwrap()
    {
        let verb = verb.as_str().unwrap();
        assert_eq!(
            workspace.ok(&["describe", verb]),
            workspace.ok(&[verb, "--help"])
        );
    }
}

#[test]
fn live_motion_guide_updates_atomically_and_detaches_without_changing_timing() {
    let ws = Workspace::new();
    let draw = |args: &[&str]| ws.workspace_ok("draw", args);
    draw(&["new", PROJECT, "--width", "120", "--height", "80"]);
    draw(&[
        "apply",
        PROJECT,
        r##"[
            {"op":"create","kind":"path","id":"curve","x":0,"y":0,"width":120,"height":80,"d":"M10 20 L90 20","fill":"#39a"},
            {"op":"create","kind":"rectangle","id":"mark","x":0,"y":0,"width":20,"height":10,"fill":"#f30"},
            {"op":"set_timeline","fps":12,"frames":11}
        ]"##,
    ]);
    assert_eq!(
        draw(&["describe", "set-guide"])["batch_example"][0]["op"],
        "set_guide"
    );
    assert_eq!(
        draw(&["describe", "detach-motion-guide"])["batch_example"][0]["op"],
        "detach_motion_guide"
    );
    draw(&["set-guide", PROJECT, "curve", "--guide", "true"]);
    draw(&[
        "set-motion-path",
        PROJECT,
        "mark",
        "--from",
        "0",
        "--to",
        "10",
        "--guide",
        "curve",
        "--orient",
        "true",
    ]);
    let track = || draw(&["inspect", PROJECT, "mark"])["motion_paths"][0].clone();
    let original = track();
    assert_eq!(original["guide"], "curve");
    assert_eq!(original["samples"][5], json!([50.0, 20.0, 0.0]));
    let before = fs::read(ws.0.join(PROJECT)).unwrap();
    for args in [
        vec!["delete", PROJECT, "curve"],
        vec!["set-guide", PROJECT, "curve", "--guide", "false"],
        vec![
            "move",
            PROJECT,
            "curve",
            "--x",
            "0",
            "--y",
            "20",
            "--if-revision",
            "0",
        ],
    ] {
        ws.workspace_fails("draw", &args);
        assert_eq!(fs::read(ws.0.join(PROJECT)).unwrap(), before);
    }
    draw(&["move", PROJECT, "curve", "--x", "0", "--y", "20"]);
    assert_eq!(track()["samples"][5], json!([50.0, 40.0, 0.0]));
    draw(&["undo", PROJECT]);
    assert_eq!(track(), original);
    draw(&[
        "apply",
        PROJECT,
        r#"[{"op":"move","id":"curve","x":0,"y":10},{"op":"detach_motion_guide","id":"mark","from":0},{"op":"delete","id":"curve"}]"#,
    ]);
    let detached = track();
    assert!(detached.get("guide").is_none());
    assert_eq!(detached["samples"][5], json!([50.0, 30.0, 0.0]));
    assert_eq!(detached["to"], original["to"]);
    draw(&["undo", PROJECT]);
    assert_eq!(track(), original);
}

#[test]
fn xfl_import_preserves_static_motion_guide_and_nested_graphic_exposure() {
    use draw_animation_fixture::{CHIP, XFL};
    let ws = Workspace::new();
    fs::create_dir_all(ws.0.join("Stage/LIBRARY")).unwrap();
    fs::write(ws.0.join("Stage/Stage.xfl"), "PROXY-CS5").unwrap();
    let xfl = XFL
        .replace(r#"<Include href="Chip.xml"/>"#, r#"<Include href="Chip.xml"/><Include href="Outer.xml"/>"#)
        .replace(r#"libraryItemName="Chip""#, r#"libraryItemName="Outer""#)
        .replace(r#"<DOMLayer name="Graphic">"#, r##"<DOMLayer name="Curve" layerType="guide"><frames>
          <DOMFrame index="0" duration="7"><elements><DOMShape><strokes><StrokeStyle index="1"><SolidStroke weight="1"><fill><SolidColor color="#ba5620"/></fill></SolidStroke></StrokeStyle></strokes><edges><Edge strokeStyle="1" edges="!240 360[720 100 1200 560"/></edges></DOMShape></elements></DOMFrame>
          </frames></DOMLayer><DOMLayer name="Graphic" layerType="guided" parentLayerIndex="0">"##);
    fs::write(ws.0.join("Stage/DOMDocument.xml"), xfl).unwrap();
    fs::write(ws.0.join("Stage/LIBRARY/Chip.xml"), CHIP).unwrap();
    fs::write(ws.0.join("Stage/LIBRARY/Outer.xml"), r#"<DOMSymbolItem name="Outer" symbolType="graphic">
      <timeline><DOMTimeline name="Outer"><layers><DOMLayer name="Nested"><frames>
      <DOMFrame index="0" duration="1"><elements/></DOMFrame>
      <DOMFrame index="1" duration="2"><elements><DOMSymbolInstance libraryItemName="Chip" loop="single frame" firstFrame="1"><matrix><Matrix tx="4" ty="5"/></matrix></DOMSymbolInstance></elements></DOMFrame>
      </frames></DOMLayer></layers></DOMTimeline></timeline></DOMSymbolItem>"#).unwrap();
    let report = ws.ok(&["import-draw-animation", PROJECT, "Stage/Stage.xfl"]);
    assert_eq!(report["import"]["warnings"], json!([]));
    assert_eq!(report["import"]["symbol_count"], 2);
    let marker = ws.ok(&["inspect", PROJECT, "xfl-2-0-1"]);
    assert_eq!(marker["motion_paths"][0]["guide"], "xfl-1-0-1");
    assert_eq!(
        marker["motion_paths"][0]["samples"][4],
        json!([60.0, 28.0, 0.0])
    );
    assert!(marker["motion_paths"][0]["samples"][2][1].as_f64().unwrap() < 18.0);
    let snapshot = liris::ProjectFile::new(ws.0.join(PROJECT)).read().unwrap();
    let frame = |number| snapshot.document.at_frame(number).unwrap().svg().unwrap();
    assert!(!frame(0).contains("#4c8574"));
    assert!(frame(2).contains("#4c8574"));
    assert!(!frame(2).contains("xfl-1-0-1"));
}

#[test]
fn sculpt_standalone_usd_preserves_assets_and_refuses_unsafe_outputs() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("tri.obj"), support::TRIANGLE_OBJ).unwrap();
    sculpt(&["import", PROJECT, "tri.obj"]);
    let report = sculpt(&["export", PROJECT, "raw.usda", "--format", "usd"]);
    assert_eq!(report["assets"], json!([]));
    let stdout = workspace
        .workspace_command("sculpt", &["export", PROJECT, "-", "--format", "usd"])
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(
        stdout.stdout,
        fs::read(workspace.0.join("raw.usda")).unwrap()
    );

    sculpt(&[
        "create-texture",
        PROJECT,
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--width",
        "2",
        "--height",
        "2",
        "--background",
        "#804020",
    ]);
    let path = workspace.0.join(PROJECT);
    let native = fs::read(&path).unwrap();
    let report = sculpt(&["export", PROJECT, "é [model].usd", "--if-revision", "1"]);
    assert_eq!(report["format"], "usd");
    let sidecar = report["assets"][0].as_str().unwrap();
    let layer = fs::read_to_string(workspace.0.join("é [model].usd")).unwrap();
    assert!(layer.starts_with("#usda 1.0"));
    assert!(layer.contains(&format!("@{sidecar}@")));
    let asset = workspace.0.join(sidecar);
    let original = fs::read(&asset).unwrap();
    assert!(original.starts_with(b"\x89PNG\r\n\x1a\n"));
    workspace.workspace_fails("sculpt", &["export", PROJECT, "é [model].usd"]);
    fs::remove_file(workspace.0.join("é [model].usd")).unwrap();
    workspace.workspace_fails("sculpt", &["export", PROJECT, "é [model].usd"]);
    assert_eq!(fs::read(asset).unwrap(), original);
    assert!(!workspace.0.join("é [model].usd").exists());
    for args in [
        vec!["export", PROJECT, "stale.usd", "--if-revision", "0"],
        vec!["export", PROJECT, "conflict.usd", "--format", "glb"],
        vec!["export", PROJECT, "wrong.txt", "--format", "usd"],
    ] {
        workspace.workspace_fails("sculpt", &args);
        assert!(!workspace.0.join(args[2]).exists());
    }
    let stdout = workspace
        .workspace_command("sculpt", &["export", PROJECT, "-", "--format", "usd"])
        .output()
        .unwrap();
    assert!(!stdout.status.success());
    assert!(stdout.stdout.is_empty());
    assert_eq!(fs::read(path).unwrap(), native);
}

#[test]
fn canvas_penpot_refresh_keeps_link_ids_and_local_overrides() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let apply = |file: &str, changes: Value| canvas(&["apply", file, &changes.to_string()]);
    let source = "source.json";
    canvas(&["new", source, "--width", "240", "--height", "160"]);
    apply(
        source,
        json!([
            {"op":"create","id":"tile","kind":"rectangle","x":0,"y":0,"width":42,"height":26,"fill":"#287e9b"},
            {"op":"component","edit":{"action":"create","id":"ticket","root":"tile","name":"Ticket","variant":"default"}},
            {"op":"add_color","id":"accent","name":"Palette.Accent","value":"#287e9b"},
            {"op":"add_color_mode","id":"night","name":"Night"},
            {"op":"set_color","id":"accent","mode":"night","value":"#305050"}
        ]),
    );
    canvas(&["export-penpot", source, "first.penpot"]);
    apply(
        source,
        json!([
            {"op":"set","id":"tile","width":63},
            {"op":"set_color","id":"accent","mode":"base","value":"#336633"},
            {"op":"set_color","id":"accent","mode":"night","value":"#665599"}
        ]),
    );
    canvas(&["export-penpot", source, "next.penpot"]);

    canvas(&["new", PROJECT, "--width", "240", "--height", "160"]);
    canvas(&[
        "place-penpot",
        PROJECT,
        "first.penpot",
        "--library-only",
        "true",
        "--if-revision",
        "0",
    ]);
    let state = canvas(&["inspect", PROJECT]);
    let component = state["components"]["definitions"]
        .as_object()
        .unwrap()
        .keys()
        .next()
        .unwrap();
    let token = state["color_tokens"][0]["id"].as_str().unwrap();
    let night = state["color_modes"][0]["id"].as_str().unwrap();
    apply(
        PROJECT,
        json!([
            {"op":"component","edit":{"action":"place","id":"instance","component":component,"x":50,"y":8}},
            {"op":"create","id":"chip","kind":"rectangle","x":0,"y":0,"width":10,"height":10,"fill":"#101010"},
            {"op":"bind_color","id":"chip","field":"fill","token":token},
            {"op":"set_color","id":token,"mode":night,"value":"#999933"}
        ]),
    );
    let state = canvas(&["read-components", PROJECT]);
    let first = &state["instances"][0];
    let role = first["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|role| role["effective_values"]["fill"] == "#287e9b")
        .unwrap();
    apply(
        PROJECT,
        json!([
            {"op":"component","edit":{"action":"set_override","id":"instance","role":role["role"],"fields":{"fill":"#112233"}}}
        ]),
    );
    let revision = canvas(&["inspect", PROJECT])["revision"]
        .as_u64()
        .unwrap()
        .to_string();
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    let preview = canvas(&[
        "inspect-penpot-refresh",
        PROJECT,
        "next.penpot",
        "--if-revision",
        &revision,
    ]);
    assert_eq!(preview["refresh"]["conflicts"], json!([]));
    assert_eq!(preview["refresh"]["instances"], 1);
    assert_eq!(preview["refresh"]["retained"].as_array().unwrap().len(), 1);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
    for args in [
        vec!["refresh-penpot-library", PROJECT, "next.penpot"],
        vec![
            "refresh-penpot-library",
            PROJECT,
            "next.penpot",
            "--if-revision",
            "0",
        ],
    ] {
        workspace.workspace_fails("canvas", &args);
    }
    canvas(&[
        "refresh-penpot-library",
        PROJECT,
        "next.penpot",
        "--if-revision",
        &revision,
    ]);
    let state = canvas(&["inspect", PROJECT]);
    let instance = &state["components"]["instances"][0];
    let effective = instance["roles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|updated| updated["node"] == role["node"])
        .unwrap();
    assert_eq!(instance["id"], first["id"]);
    assert_eq!(effective["role"], role["role"]);
    assert_eq!(effective["effective_values"]["fill"], "#112233");
    let chip = state["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["id"] == "chip")
        .unwrap();
    assert_eq!(chip["fill"], "#336633");
    assert_eq!(state["color_modes"][0]["values"][token], "#999933");
    assert_eq!(instance["bounds"]["width"], 63.0);
    assert_eq!(
        canvas(&["inspect-penpot-refresh", PROJECT, "next.penpot"])["refresh"]["changed"],
        false
    );
    workspace.ok(&["undo", PROJECT]);
    let undone = canvas(&["inspect", PROJECT]);
    assert_eq!(
        undone["components"]["instances"][0]["bounds"]["width"],
        42.0
    );
    workspace.ok(&["redo", PROJECT]);
    let redone = canvas(&["inspect", PROJECT]);
    assert_eq!(redone["components"], state["components"]);
    assert_eq!(redone["penpot_libraries"], state["penpot_libraries"]);
}

#[test]
fn canvas_sketch_artboard_clip_preserves_transparent_pixels() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="64"><rect x="12" y="6" width="23" height="18" fill="#e45731"/></svg>"##;
    fs::write(workspace.0.join("tile.svg"), svg).unwrap();
    canvas(&["import", PROJECT, "tile.svg"]);
    canvas(&["render", PROJECT, "before.png"]);
    canvas(&["export-sketch", PROJECT, "tile.sketch"]);
    canvas(&["import-sketch", "copy.json", "tile.sketch"]);
    canvas(&["render", "copy.json", "after.png"]);
    assert_eq!(
        fs::read(workspace.0.join("before.png")).unwrap(),
        fs::read(workspace.0.join("after.png")).unwrap()
    );
    let report = canvas(&["inspect-sketch-export", "copy.json"]);
    assert_eq!(report["report"]["warnings"], json!([]));
    assert_eq!(report["report"]["shapes"], 1);
}

#[test]
fn canvas_sketch_file_interchange_reviews_losses_and_remains_editable() {
    let workspace = Workspace::new();
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let input = workspace.0.join("draft.sketch");
    fs::write(&input, support::sketch_design_fixture()).unwrap();
    let checked = canvas(&["inspect-sketch", "draft.sketch"]);
    assert_eq!(checked["artboards"], 1);
    assert_eq!(checked["shapes"], 1);
    assert_eq!(checked["warnings"].as_array().unwrap().len(), 1);
    workspace.workspace_fails("canvas", &["import-sketch", PROJECT, "draft.sketch"]);
    assert!(!workspace.0.join(PROJECT).exists());
    canvas(&[
        "import-sketch",
        PROJECT,
        "draft.sketch",
        "--allow-loss",
        "true",
    ]);
    let state = canvas(&["inspect", PROJECT]);
    assert_eq!(state["artboards"][0]["name"], "Badge review");
    let source = state["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["name"] == "Badge")
        .unwrap();
    assert_eq!(source["fill"], "#336699");
    canvas(&[
        "apply",
        PROJECT,
        &json!([{"op":"set","id":source["id"],"width":56,"fill":"#562b72"}]).to_string(),
        "--if-revision",
        "0",
    ]);
    let report = canvas(&["inspect-sketch-export", PROJECT, "--if-revision", "1"]);
    assert_eq!(report["report"]["warnings"], json!([]));
    canvas(&[
        "export-sketch",
        PROJECT,
        "edited.sketch",
        "--if-revision",
        "1",
    ]);
    workspace.workspace_fails("canvas", &["export-sketch", PROJECT, "edited.sketch"]);
    workspace.workspace_fails(
        "canvas",
        &[
            "export-sketch",
            PROJECT,
            "stale.sketch",
            "--if-revision",
            "0",
        ],
    );
    assert!(!workspace.0.join("stale.sketch").exists());
    let stdout = workspace
        .workspace_command(
            "canvas",
            &["export-sketch", PROJECT, "-", "--if-revision", "1"],
        )
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(
        stdout.stdout,
        fs::read(workspace.0.join("edited.sketch")).unwrap()
    );
    canvas(&["import-sketch", "reopened.json", "edited.sketch"]);
    let state = canvas(&["inspect", "reopened.json"]);
    let updated = state["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["name"] == "Badge")
        .unwrap();
    assert_eq!(updated["width"], 56.0);
    assert_eq!(updated["fill"], "#562b72");
}

#[test]
fn revision_review_preserves_ids_notes_and_unrelated_layer_edits() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let fails = |args: &[&str]| workspace.workspace_fails("draw", args);
    draw(&["new", PROJECT, "--width", "60", "--height", "40"]);
    draw(&[
        "create",
        PROJECT,
        "rectangle",
        "mark",
        "--x",
        "2",
        "--y",
        "3",
        "--width",
        "16",
        "--height",
        "12",
        "--fill",
        "#123456",
    ]);
    draw(&[
        "create", PROJECT, "ellipse", "edge", "--x", "20", "--y", "4", "--width", "8", "--height",
        "10", "--fill", "#990033",
    ]);
    draw(&[
        "apply",
        PROJECT,
        r##"[{"op":"set","id":"mark","fill":"#ffffff"},{"op":"move","id":"mark","x":6,"y":3}]"##,
        "--if-revision",
        "2",
    ]);
    draw(&[
        "move",
        PROJECT,
        "mark",
        "--x",
        "6",
        "--y",
        "8",
        "--if-revision",
        "3",
    ]);
    draw(&[
        "move",
        PROJECT,
        "edge",
        "--x",
        "23",
        "--y",
        "4",
        "--if-revision",
        "4",
    ]);
    let review = canvas(&["compare-revisions", PROJECT, "2", "3", "--if-revision", "5"]);
    assert_eq!(review["layers"][0]["id"], "mark");
    assert_eq!(review["layers"][0]["revertible"], true);
    assert_eq!(
        review["layers"][0]["fields"],
        json!([
            {"field":"fill","before":"#123456","after":"#ffffff"},
            {"field":"x","before":2.0,"after":6.0}
        ])
    );
    let render = |id| {
        let output = workspace
            .workspace_command(
                "draw",
                &["render-revision", PROJECT, id, "--if-revision", "5"],
            )
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.starts_with(b"\x89PNG\r\n\x1a\n"));
        output.stdout
    };
    assert_ne!(render("2"), render("3"));
    let original = fs::read(workspace.0.join(PROJECT)).unwrap();
    fails(&[
        "revert-revision-layer",
        PROJECT,
        "2",
        "3",
        "mark",
        "--if-revision",
        "4",
    ]);
    fails(&[
        "comment-revision",
        PROJECT,
        "2",
        "3",
        "edge",
        "Unchanged",
        "--if-revision",
        "5",
    ]);
    assert_eq!(original, fs::read(workspace.0.join(PROJECT)).unwrap());
    draw(&[
        "comment-revision",
        PROJECT,
        "2",
        "3",
        "mark",
        "Compare the café sign.",
        "--if-revision",
        "5",
    ]);
    draw(&[
        "revert-revision-layer",
        PROJECT,
        "2",
        "3",
        "mark",
        "--if-revision",
        "6",
    ]);
    let saved = draw(&["inspect", PROJECT]);
    assert_eq!(saved["layers"][0]["fill"], "#123456");
    assert_eq!(saved["layers"][0]["x"], 2.0);
    assert_eq!(saved["layers"][0]["y"], 8.0);
    assert_eq!(saved["layers"][1]["x"], 23.0);
    draw(&["undo", PROJECT, "--if-revision", "7"]);
    assert_eq!(draw(&["inspect", PROJECT, "mark"])["fill"], "#ffffff");
    let history = draw(&["list-revisions", PROJECT]);
    assert_eq!(history["revision"], 8);
    assert_eq!(history["current"], 5);
    assert_eq!(
        history["entries"].as_array().unwrap().last().unwrap(),
        &json!({"id":7,"location":"redo"})
    );
    assert_eq!(
        draw(&["compare-revisions", PROJECT, "2", "3"])["comments"][0]["text"],
        "Compare the café sign."
    );
    draw(&["redo", PROJECT, "--if-revision", "8"]);
    assert_eq!(draw(&["list-revisions", PROJECT])["current"], 7);
    draw(&["undo", PROJECT, "--if-revision", "9"]);
    draw(&[
        "set",
        PROJECT,
        "mark",
        "--fill",
        "#000000",
        "--if-revision",
        "10",
    ]);
    fails(&["compare-revisions", PROJECT, "2", "7"]);
    assert_eq!(
        draw(&["compare-revisions", PROJECT, "2", "3"])["layers"][0]["revertible"],
        false
    );
    fails(&[
        "revert-revision-layer",
        PROJECT,
        "2",
        "3",
        "mark",
        "--if-revision",
        "11",
    ]);
    draw(&["delete", PROJECT, "mark", "--if-revision", "11"]);
    draw(&[
        "create",
        PROJECT,
        "rectangle",
        "mark",
        "--x",
        "6",
        "--y",
        "8",
        "--width",
        "16",
        "--height",
        "12",
        "--fill",
        "#ffffff",
        "--if-revision",
        "12",
    ]);
    assert_eq!(
        draw(&["compare-revisions", PROJECT, "2", "3"])["layers"][0]["revertible"],
        false
    );
    fails(&[
        "revert-revision-layer",
        PROJECT,
        "2",
        "3",
        "mark",
        "--if-revision",
        "13",
    ]);
}

#[test]
fn revision_history_accepts_legacy_projects_and_prunes_evicted_notes() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    let fails = |args: &[&str]| workspace.workspace_fails("draw", args);
    draw(&["new", PROJECT, "--width", "32", "--height", "20"]);
    draw(&[
        "create",
        PROJECT,
        "rectangle",
        "mark",
        "--x",
        "2",
        "--y",
        "3",
        "--width",
        "8",
        "--height",
        "10",
    ]);
    let path = workspace.0.join(PROJECT);
    let mut legacy: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    legacy.as_object_mut().unwrap().remove("review");
    fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    assert_eq!(
        draw(&["list-revisions", PROJECT]),
        json!({
            "revision":1,"current":1,"entries":[{"id":1,"location":"current"}],"unidentified":1
        })
    );
    fails(&["compare-revisions", PROJECT, "0", "1"]);
    draw(&["undo", PROJECT]);
    assert_eq!(
        draw(&["list-revisions", PROJECT])["entries"],
        json!([
            {"id":2,"location":"current"},{"id":1,"location":"redo"}
        ])
    );
    draw(&["redo", PROJECT]);
    draw(&[
        "comment-revision",
        PROJECT,
        "2",
        "1",
        "mark",
        "Original",
        "--if-revision",
        "3",
    ]);
    for x in 4..55 {
        draw(&["move", PROJECT, "mark", "--x", &x.to_string(), "--y", "3"]);
    }
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved["past"].as_array().unwrap().len(), 50);
    assert_eq!(saved["review"]["past"].as_array().unwrap().len(), 50);
    assert!(saved["review"]["comments"].is_null());
    fails(&["compare-revisions", PROJECT, "2", "1"]);
}

#[test]
fn action_recipe_capture_preview_and_replay_remap_native_edits_atomically() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let fails = |args: &[&str]| workspace.workspace_fails("draw", args);
    draw(&["new", "author.json", "--width", "96", "--height", "64"]);
    draw(&[
        "create",
        "author.json",
        "rectangle",
        "subject",
        "--x",
        "3",
        "--y",
        "4",
        "--width",
        "12",
        "--height",
        "9",
    ]);
    draw(&["select", "author.json", "subject"]);
    let batch = json!([
        {"op":"set","id":"@selection","fill":"#176d94"},
        {"op":"duplicate","id":"@selection","new_id":"badge"},
        {"op":"move","id":"badge","x":23,"y":19}
    ]);
    fs::write(
        workspace.0.join("batch.json"),
        serde_json::to_vec(&batch).unwrap(),
    )
    .unwrap();
    let recipe = draw(&[
        "capture-action",
        "author.json",
        "batch.json",
        "--name",
        "Harbor marks",
        "--if-revision",
        "2",
    ]);
    assert_eq!(recipe["name"], "Harbor marks");
    assert_eq!(recipe["steps"][0]["id"], "subject");
    assert_eq!(draw(&["inspect", "author.json"])["revision"], 3);
    fs::write(
        workspace.0.join("recipe.json"),
        serde_json::to_vec(&recipe).unwrap(),
    )
    .unwrap();
    let info = canvas(&["inspect-action", "recipe.json"]);
    assert_eq!(info["targets"], json!(["subject"]));
    assert_eq!(info["outputs"], json!(["badge"]));
    assert_eq!(info["operations"], json!(["set", "duplicate", "move"]));

    draw(&["new", PROJECT, "--width", "100", "--height", "80"]);
    draw(&[
        "create", PROJECT, "ellipse", "rebound", "--x", "8", "--y", "7", "--width", "10",
        "--height", "13",
    ]);
    draw(&[
        "create",
        PROJECT,
        "rectangle",
        "action-badge-1",
        "--x",
        "40",
        "--y",
        "10",
        "--width",
        "8",
        "--height",
        "9",
    ]);
    let target = r#"{"subject":"rebound"}"#;
    let previous = fs::read(workspace.0.join(PROJECT)).unwrap();
    let previous_layers = draw(&["inspect", PROJECT])["layers"].clone();
    fails(&[
        "preview-action",
        PROJECT,
        "recipe.json",
        "--if-revision",
        "2",
    ]);
    fails(&[
        "replay-action",
        PROJECT,
        "recipe.json",
        "--map",
        target,
        "--if-revision",
        "1",
    ]);
    let preview = canvas(&[
        "preview-action",
        PROJECT,
        "recipe.json",
        "--map",
        target,
        "--if-revision",
        "2",
    ]);
    assert_eq!(
        preview["mapping"],
        json!({"subject":"rebound","badge":"action-badge-2"})
    );
    assert_eq!(preview["layers"][0]["fill"], "#176d94");
    assert_eq!(preview["layers"][1]["x"], 23.0);
    assert_eq!(previous, fs::read(workspace.0.join(PROJECT)).unwrap());

    let mut invalid = recipe.clone();
    invalid["steps"]
        .as_array_mut()
        .unwrap()
        .push(json!({"op":"reorder","id":"badge","index":99999}));
    fs::write(
        workspace.0.join("invalid.json"),
        serde_json::to_vec(&invalid).unwrap(),
    )
    .unwrap();
    fails(&[
        "replay-action",
        PROJECT,
        "invalid.json",
        "--map",
        target,
        "--if-revision",
        "2",
    ]);
    assert_eq!(previous, fs::read(workspace.0.join(PROJECT)).unwrap());

    let replay = draw(&[
        "replay-action",
        PROJECT,
        "recipe.json",
        "--map",
        target,
        "--if-revision",
        "2",
    ]);
    assert_eq!(replay["revision"], 3);
    assert_eq!(replay["mapping"], preview["mapping"]);
    assert_eq!(replay["layers"], preview["layers"]);
    assert_eq!(draw(&["inspect", PROJECT, "action-badge-2"])["y"], 19.0);
    draw(&["undo", PROJECT, "--if-revision", "3"]);
    assert_eq!(draw(&["inspect", PROJECT])["layers"], previous_layers);

    let mut host = recipe;
    host["steps"][0] = json!({"op":"file.open","path":"../other.json"});
    fs::write(
        workspace.0.join("host.json"),
        serde_json::to_vec(&host).unwrap(),
    )
    .unwrap();
    let output = workspace
        .workspace_command("draw", &["inspect-action", "host.json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("no portable recipe operation"));
    let before = fs::read(workspace.0.join("author.json")).unwrap();
    fs::write(
        workspace.0.join("unsupported-capture.json"),
        br#"[{"op":"select","id":"subject"}]"#,
    )
    .unwrap();
    fails(&[
        "capture-action",
        "author.json",
        "unsupported-capture.json",
        "--name",
        "Unsupported",
        "--if-revision",
        "3",
    ]);
    assert_eq!(before, fs::read(workspace.0.join("author.json")).unwrap());
}

#[test]
fn inspect_app_captures_from_stdin_and_exports_a_revisioned_handoff() {
    let workspace = Workspace::new();
    workspace.create_project();
    let sample = workspace.workspace_ok("inspect-app", &["sample"]);
    let bytes = serde_json::to_vec(&sample).unwrap();
    let mut capture = workspace
        .workspace_command(
            "inspect-app",
            &[
                "capture",
                PROJECT,
                "-",
                "--approve-owned",
                "true",
                "--if-revision",
                "0",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    capture.stdin.take().unwrap().write_all(&bytes).unwrap();
    let outcome = capture.wait_with_output().unwrap();
    assert!(outcome.status.success());
    let info = workspace.workspace_ok("inspect-app", &["inspect", PROJECT, "--if-revision", "1"]);
    assert_eq!(info["evidence"]["steps"].as_array().unwrap().len(), 3);
    let history = workspace.workspace_ok("draw", &["list-revisions", PROJECT]);
    assert_eq!(history["current"], 1);
    assert_eq!(history["unidentified"], 0);
    assert_eq!(history["entries"].as_array().unwrap().len(), 2);
    assert!(info["evidence"]["steps"][0].get("screenshot_png").is_none());
    fs::write(workspace.0.join("sample.json"), bytes).unwrap();
    for args in [
        &["capture", PROJECT, "sample.json"][..],
        &[
            "capture",
            PROJECT,
            "sample.json",
            "--approve-owned",
            "true",
            "--mode",
            "replace",
        ],
        &[
            "capture",
            PROJECT,
            "sample.json",
            "--approve-owned",
            "true",
            "--mode",
            "replace",
            "--if-revision",
            "0",
        ],
        &[
            "capture",
            PROJECT,
            "sample.json",
            "--approve-owned",
            "true",
            "--mode",
            "append",
            "--if-revision",
            "1",
        ],
    ] {
        workspace.workspace_fails("inspect-app", args);
    }
    let mut addition = sample.clone();
    addition["steps"] = json!([{"id":"reopen","action":"Open a sent item","facts":[{"id":"phase","value":"Sent"}]}]);
    fs::write(
        workspace.0.join("addition.json"),
        serde_json::to_vec(&addition).unwrap(),
    )
    .unwrap();
    let changed = workspace.workspace_ok(
        "inspect-app",
        &[
            "capture",
            PROJECT,
            "addition.json",
            "--approve-owned",
            "true",
            "--mode",
            "append",
            "--if-revision",
            "1",
        ],
    );
    assert_eq!(changed["revision"], 2);
    assert_eq!(changed["evidence"]["steps"].as_array().unwrap().len(), 4);
    workspace.workspace_ok(
        "inspect-app",
        &["handoff", PROJECT, "handoff.zip", "--if-revision", "2"],
    );
    let stdout = workspace
        .workspace_command(
            "inspect-app",
            &["handoff", PROJECT, "-", "--if-revision", "2"],
        )
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(
        stdout.stdout,
        fs::read(workspace.0.join("handoff.zip")).unwrap()
    );
    workspace.ok(&["undo", PROJECT, "--if-revision", "2"]);
    let reverted = workspace.workspace_ok("inspect-app", &["inspect", PROJECT]);
    assert_eq!(reverted["evidence"]["steps"].as_array().unwrap().len(), 3);
    let mut candidate = sample;
    candidate["scope"]["implementation"] = json!("independent-example");
    fs::write(
        workspace.0.join("candidate.json"),
        serde_json::to_vec(&candidate).unwrap(),
    )
    .unwrap();
    let report = workspace.workspace_ok(
        "inspect-app",
        &["verify", PROJECT, "candidate.json", "--if-revision", "3"],
    );
    assert_eq!(report["passed"], true);
}

#[test]
fn portable_asset_link_reopens_without_files_and_refreshes_every_reviewed_copy() {
    let workspace = Workspace::new();
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let rejects = |args: &[&str]| workspace.workspace_fails("photo", args);
    let original = workspace.0.join("coast.png");
    fs::write(&original, support::photo_png([22, 76, 144, 255])).unwrap();
    let mut different = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut different, 4, 2);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[126, 193, 63, 255].repeat(8))
            .unwrap();
    }
    fs::write(workspace.0.join("new-color.png"), different).unwrap();
    let path = workspace.0.join(PROJECT);
    draw(&["new", PROJECT, "--width", "32", "--height", "20"]);
    let legacy = fs::read(&path).unwrap();
    assert_eq!(canvas(&["list-asset-links", PROJECT])["links"], json!([]));
    assert_eq!(fs::read(&path).unwrap(), legacy);
    draw(&[
        "place-asset-link",
        PROJECT,
        "cover",
        "coast.png",
        "--source-id",
        "coast",
        "--x",
        "3",
        "--y",
        "4",
        "--if-revision",
        "0",
    ]);
    draw(&["duplicate", PROJECT, "cover", "copy", "--if-revision", "1"]);
    draw(&[
        "move",
        PROJECT,
        "copy",
        "--x",
        "12",
        "--y",
        "9",
        "--if-revision",
        "2",
    ]);
    let stored = fs::read(&path).unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(workspace.0.to_str().unwrap()));
    let unchecked = canvas(&["compare-asset-link", PROJECT, "cover", "--if-revision", "3"]);
    assert_eq!(unchecked["status"], "unchecked");
    assert_eq!(unchecked["link"]["copies"], json!(["cover", "copy"]));
    let render = || {
        let output = workspace
            .workspace_command("draw", &["render", PROJECT, "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let image = render();
    fs::rename(&original, workspace.0.join("coast-moved.png")).unwrap();
    let missing = canvas(&[
        "compare-asset-link",
        PROJECT,
        "cover",
        "coast.png",
        "--if-revision",
        "3",
    ]);
    assert_eq!(missing["status"], "missing");
    assert_eq!(image, render());
    assert_eq!(fs::read(&path).unwrap(), stored);
    let same = canvas(&[
        "compare-asset-link",
        PROJECT,
        "copy",
        "coast-moved.png",
        "--if-revision",
        "3",
    ]);
    assert_eq!(same["status"], "same");
    assert_eq!(same["pixels_match"], true);
    draw(&[
        "relink-asset-link",
        PROJECT,
        "cover",
        "coast-moved.png",
        "--if-revision",
        "3",
    ]);
    assert_eq!(image, render());
    let differing = canvas(&[
        "compare-asset-link",
        PROJECT,
        "cover",
        "new-color.png",
        "--if-revision",
        "4",
    ]);
    assert_eq!(differing["status"], "different");
    assert_eq!(differing["pixels_match"], false);
    assert_eq!(differing["width"], 4);
    let sha = differing["candidate"]["sha256"].as_str().unwrap();
    rejects(&[
        "refresh-asset-link",
        PROJECT,
        "cover",
        "new-color.png",
        "--source-sha256",
        &"0".repeat(64),
        "--if-revision",
        "4",
    ]);
    rejects(&[
        "relink-asset-link",
        PROJECT,
        "cover",
        "new-color.png",
        "--if-revision",
        "4",
    ]);
    let before = draw(&["inspect", PROJECT]);
    let protected = fs::read(&path).unwrap();
    rejects(&[
        "apply",
        PROJECT,
        r#"[{"op":"edit_smart","id":"cover","changes":[{"op":"set","id":"source","opacity":0.5}]}]"#,
        "--if-revision",
        "4",
    ]);
    assert_eq!(fs::read(&path).unwrap(), protected);
    let refreshed = draw(&[
        "refresh-asset-link",
        PROJECT,
        "cover",
        "new-color.png",
        "--source-sha256",
        sha,
        "--if-revision",
        "4",
    ]);
    assert_eq!(refreshed["affected"], json!(["cover", "copy"]));
    assert_ne!(image, render());
    let after = draw(&["inspect", PROJECT]);
    for (old, new) in before["layers"]
        .as_array()
        .unwrap()
        .iter()
        .zip(after["layers"].as_array().unwrap())
    {
        assert_eq!(old["x"], new["x"]);
        assert_eq!(old["y"], new["y"]);
        assert_eq!(old["width"], new["width"]);
        assert_eq!(old["height"], new["height"]);
        assert_ne!(old["raster"]["asset"], new["raster"]["asset"]);
    }
    draw(&["undo", PROJECT, "--if-revision", "5"]);
    assert_eq!(image, render());

    let mut tampered: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    tampered["document"]["layers"][0]["raster"]["smart"]["origin"]["name"] =
        json!("C:\\secret\\source.png");
    fs::write(
        workspace.0.join("tampered.json"),
        serde_json::to_vec(&tampered).unwrap(),
    )
    .unwrap();
    rejects(&["list-asset-links", "tampered.json"]);
    tampered["document"]["layers"][0]["raster"]["smart"]["origin"]["name"] =
        json!("different-basename.png");
    fs::write(
        workspace.0.join("disagree.json"),
        serde_json::to_vec(&tampered).unwrap(),
    )
    .unwrap();
    rejects(&["list-asset-links", "disagree.json"]);
    rejects(&[
        "compare-asset-link",
        PROJECT,
        "cover",
        "https://example.invalid/test.png",
        "--if-revision",
        "6",
    ]);

    fs::copy(&path, workspace.0.join("template-copy.json")).unwrap();
    fs::write(
        workspace.0.join("hide.json"),
        br#"{"version":1,"name":"Without a cover","visibility":{"coast":false}}"#,
    )
    .unwrap();
    let copy_before = fs::read(workspace.0.join("template-copy.json")).unwrap();
    let preview = canvas(&[
        "preview-asset-variant",
        "template-copy.json",
        "hide.json",
        "--if-revision",
        "6",
    ]);
    assert_eq!(preview["layers"].as_array().unwrap().len(), 2);
    assert_eq!(
        copy_before,
        fs::read(workspace.0.join("template-copy.json")).unwrap()
    );
    let applied = draw(&[
        "apply-asset-variant",
        "template-copy.json",
        "hide.json",
        "--if-revision",
        "6",
    ]);
    assert_eq!(applied["layers"], preview["layers"]);
    assert_eq!(applied["revision"], 7);
    assert_eq!(
        draw(&["inspect", "template-copy.json", "cover"])["visible"],
        false
    );
    assert_eq!(draw(&["inspect", PROJECT, "cover"])["visible"], true);
    draw(&["undo", "template-copy.json", "--if-revision", "7"]);
    assert_eq!(
        draw(&["inspect", "template-copy.json", "cover"])["visible"],
        true
    );
}

#[test]
fn preferences_discovery_uses_verbs_and_revision_guarded_scopes() {
    let workspace = Workspace::new();
    workspace.create_project();
    let run = |args: &[&str]| workspace.workspace_ok("preferences", args);
    let help = run(&["help"]);
    assert_eq!(help["commands"], json!(["show", "set", "reset"]));
    for verb in ["show", "set", "reset"] {
        let command = run(&["describe", verb]);
        assert_eq!(command, run(&[verb, "--help"]));
        assert_eq!(command["verb"], verb);
        assert_eq!(command["requires_revision"], verb != "show");
        for usage in command["usage"].as_array().unwrap() {
            assert!(
                usage
                    .as_str()
                    .unwrap()
                    .starts_with(&format!("liris preferences {verb} "))
            );
        }
    }
    let old = run(&["show", "project", PROJECT]);
    let revision = old["revision"].to_string();
    let updated = run(&[
        "set",
        "project",
        PROJECT,
        "--show-grid",
        "false",
        "--if-revision",
        &revision,
    ]);
    assert_eq!(updated["settings"]["show_grid"], false);
    let revision = updated["revision"].to_string();
    assert_eq!(
        run(&["reset", "project", PROJECT, "--if-revision", &revision])["settings"],
        old["settings"]
    );
}

#[test]
fn preferences_hosts_compare_revisions_and_do_not_modify_projects() {
    let workspace = Workspace::new();
    workspace.create_project();
    let project_before = fs::read(workspace.0.join(PROJECT)).unwrap();
    let path = workspace.0.join("host/preferences.json");
    let command = |args: &[&str]| {
        let mut cmd = workspace.workspace_command("preferences", args);
        cmd.env("LIRIS_PREFERENCES_FILE", &path);
        cmd
    };
    let show = || {
        let output = command(&["host", "show"]).output().unwrap();
        assert!(output.status.success());
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    assert_eq!(
        show()["settings"],
        json!({"startup_workspace":"auto","motion":"system"})
    );
    assert!(!path.parent().unwrap().exists());
    let missing = command(&["host", "set", "--motion", "reduce"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(!path.parent().unwrap().exists());
    let a = command(&["host", "set", "--if-revision", "0", "--motion", "reduce"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let b = command(&[
        "host",
        "set",
        "--if-revision",
        "0",
        "--startup-workspace",
        "canvas",
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    let outputs = [a.wait_with_output().unwrap(), b.wait_with_output().unwrap()];
    assert_eq!(
        outputs
            .iter()
            .filter(|output| output.status.success())
            .count(),
        1
    );
    let lost = outputs
        .iter()
        .find(|output| !output.status.success())
        .unwrap();
    assert!(String::from_utf8_lossy(&lost.stderr).contains("revision"));
    assert_eq!(show()["revision"], 1);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), project_before);
    let reset = command(&["host", "reset", "--if-revision", "1"])
        .output()
        .unwrap();
    assert!(reset.status.success());
    assert_eq!(show()["revision"], 2);
    assert_eq!(
        show()["settings"],
        json!({"startup_workspace":"auto","motion":"system"})
    );
}

#[test]
fn preferences_project_open_legacy_update_undo_and_reset() {
    let workspace = Workspace::new();
    let old = br#"{"format":1,"revision":0,"document":{"width":192,"height":96,"layers":[],"selection":null},"past":[],"future":[]}"#;
    fs::write(workspace.0.join(PROJECT), old).unwrap();
    let show = || workspace.workspace_ok("preferences", &["project", "show", PROJECT]);
    assert_eq!(show()["settings"]["show_grid"], true);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), old);
    workspace.workspace_fails(
        "preferences",
        &["project", "set", PROJECT, "--show-grid", "false"],
    );
    let changed = workspace.workspace_ok(
        "preferences",
        &[
            "project",
            "set",
            PROJECT,
            "--if-revision",
            "0",
            "--show-grid",
            "false",
        ],
    );
    assert_eq!(changed["revision"], 1);
    assert_eq!(show()["settings"]["show_grid"], false);
    workspace.workspace_fails(
        "preferences",
        &["project", "reset", PROJECT, "--if-revision", "0"],
    );
    workspace.ok(&["undo", PROJECT, "--if-revision", "1"]);
    assert_eq!(show()["settings"]["show_grid"], true);
    workspace.ok(&["redo", PROJECT, "--if-revision", "2"]);
    assert_eq!(show()["settings"]["show_grid"], false);
    let reset = workspace.workspace_ok(
        "preferences",
        &["project", "reset", PROJECT, "--if-revision", "3"],
    );
    assert_eq!(reset["revision"], 4);
    assert_eq!(show()["settings"]["show_grid"], true);
    let bytes = fs::read(workspace.0.join(PROJECT)).unwrap();
    let clean = workspace.workspace_ok(
        "preferences",
        &["project", "reset", PROJECT, "--if-revision", "4"],
    );
    assert_eq!(clean["revision"], 4);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), bytes);
}

#[test]
fn extension_manifest_registry_review_replay_and_run_last_require_both_revisions() {
    let ws = Workspace::new();
    let draw = |args: &[&str]| ws.workspace_ok("draw", args);
    let canvas = |args: &[&str]| ws.workspace_ok("canvas", args);
    let fails = |args: &[&str]| ws.workspace_fails("draw", args);
    fs::create_dir(ws.0.join("library")).unwrap();
    let manifest = support::extension_manifest();
    fs::write(
        ws.0.join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let inspection = draw(&["inspect-extension", "manifest.json"]);
    let digest = inspection["digest"].as_str().unwrap();
    assert_eq!(inspection["permissions"], json!(["edit-artwork"]));
    assert_eq!(
        inspection["commands"][0]["recipe"]["targets"],
        json!(["subject"])
    );
    let registry_path = ws.0.join("library/liris-extensions.json");
    fails(&[
        "install-extension",
        "manifest.json",
        "--library",
        "library",
        "--registry-revision",
        "0",
        "--digest",
        digest,
    ]);
    assert!(!registry_path.exists());
    let installed = draw(&[
        "install-extension",
        "manifest.json",
        "--library",
        "library",
        "--registry-revision",
        "0",
        "--digest",
        digest,
        "--allow-edit",
        "true",
    ]);
    assert_eq!(installed["revision"], 1);
    assert_eq!(
        canvas(&["list-extensions", "--library", "library"])["installed"][0]["digest"],
        digest
    );
    fails(&[
        "install-extension",
        "manifest.json",
        "--library",
        "library",
        "--registry-revision",
        "1",
        "--digest",
        digest,
        "--allow-edit",
        "true",
    ]);
    draw(&["new", PROJECT, "--width", "64", "--height", "48"]);
    draw(&[
        "create",
        PROJECT,
        "rectangle",
        "mark",
        "--x",
        "2",
        "--y",
        "3",
        "--width",
        "12",
        "--height",
        "8",
    ]);
    let inputs = r##"{"caption":"Private label","ink":"#4075bc","place_x":21}"##;
    let mapping = r#"{"subject":"mark"}"#;
    let run = |verb, project, registry, revision, digest, inputs, map| {
        vec![
            verb,
            project,
            "coastal",
            "decorate",
            "--library",
            "library",
            "--registry-revision",
            registry,
            "--digest",
            digest,
            "--if-revision",
            revision,
            "--params",
            inputs,
            "--map",
            map,
        ]
    };
    let original = fs::read(ws.0.join(PROJECT)).unwrap();
    let registry_before = fs::read(&registry_path).unwrap();
    let preview = canvas(&run(
        "preview-extension",
        PROJECT,
        "1",
        "1",
        digest,
        inputs,
        mapping,
    ));
    assert_eq!(
        preview["result"]["mapping"],
        json!({"subject":"mark","badge":"action-badge-1"})
    );
    assert_eq!(preview["result"]["layers"][1]["x"], 21.0);
    let mut process = ws
        .workspace_command(
            "canvas",
            &run("preview-extension", PROJECT, "1", "1", digest, "-", mapping),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(inputs.as_bytes())
        .unwrap();
    let supplied = process.wait_with_output().unwrap();
    assert!(
        supplied.status.success(),
        "{}",
        String::from_utf8_lossy(&supplied.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&supplied.stdout).unwrap(),
        preview
    );
    assert_eq!(original, fs::read(ws.0.join(PROJECT)).unwrap());
    assert_eq!(registry_before, fs::read(&registry_path).unwrap());
    fails(&run(
        "run-extension",
        PROJECT,
        "0",
        "1",
        digest,
        inputs,
        mapping,
    ));
    fails(&run(
        "run-extension",
        PROJECT,
        "1",
        "0",
        digest,
        inputs,
        mapping,
    ));
    let wrong_digest = "0".repeat(64);
    fails(&run(
        "run-extension",
        PROJECT,
        "1",
        "1",
        &wrong_digest,
        inputs,
        mapping,
    ));
    let result = draw(&run(
        "run-extension",
        PROJECT,
        "1",
        "1",
        digest,
        inputs,
        mapping,
    ));
    assert_eq!(result["result"]["revision"], 2);
    assert_eq!(result["registry_revision"], 2);
    assert_eq!(result["result"]["mapping"], preview["result"]["mapping"]);
    assert_eq!(result["result"]["layers"], preview["result"]["layers"]);
    assert!(
        !fs::read_to_string(&registry_path)
            .unwrap()
            .contains("Private label")
    );
    let last = draw(&["list-extensions", "--library", "library"])["last"].clone();
    assert_eq!(last["parameters"]["ink"], "#4075bc");
    assert_eq!(last["required_text"], json!(["caption"]));
    draw(&["undo", PROJECT, "--if-revision", "2"]);
    assert_eq!(
        draw(&["inspect", PROJECT])["layers"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    draw(&["new", "fresh.json", "--width", "64", "--height", "48"]);
    draw(&[
        "create",
        "fresh.json",
        "ellipse",
        "fresh",
        "--x",
        "2",
        "--y",
        "3",
        "--width",
        "12",
        "--height",
        "8",
    ]);
    let fresh = r#"{"subject":"fresh"}"#;
    let repeat = |verb, inputs| {
        vec![
            verb,
            "fresh.json",
            "--library",
            "library",
            "--registry-revision",
            "2",
            "--digest",
            digest,
            "--if-revision",
            "1",
            "--params",
            inputs,
            "--map",
            fresh,
        ]
    };
    fails(&repeat("preview-last-extension", "{}"));
    let fresh_preview = draw(&repeat(
        "preview-last-extension",
        r#"{"caption":"Fresh label"}"#,
    ));
    let fresh_replay = draw(&repeat(
        "run-last-extension",
        r#"{"caption":"Fresh label"}"#,
    ));
    assert_eq!(
        fresh_replay["result"]["layers"],
        fresh_preview["result"]["layers"]
    );
    assert_eq!(fresh_replay["result"]["layers"][0]["fill"], "#4075bc");
    assert_eq!(fresh_replay["result"]["layers"][0]["name"], "Fresh label");
    draw(&[
        "clear-last-extension",
        "--library",
        "library",
        "--registry-revision",
        "3",
    ]);
    assert!(draw(&["list-extensions", "--library", "library"])["last"].is_null());
    let mut update = manifest;
    update["release"] = json!("1.1");
    fs::write(
        ws.0.join("update.json"),
        serde_json::to_vec(&update).unwrap(),
    )
    .unwrap();
    let new = draw(&["inspect-extension", "update.json"]);
    let updated = new["digest"].as_str().unwrap();
    assert_ne!(updated, digest);
    fails(&[
        "install-extension",
        "update.json",
        "--library",
        "library",
        "--registry-revision",
        "4",
        "--digest",
        digest,
        "--allow-edit",
        "true",
        "--replace",
        "true",
    ]);
    draw(&[
        "install-extension",
        "update.json",
        "--library",
        "library",
        "--registry-revision",
        "4",
        "--digest",
        updated,
        "--allow-edit",
        "true",
        "--replace",
        "true",
    ]);
    fails(&run(
        "preview-extension",
        PROJECT,
        "5",
        "3",
        digest,
        inputs,
        mapping,
    ));
    draw(&[
        "uninstall-extension",
        "coastal",
        "--library",
        "library",
        "--registry-revision",
        "5",
        "--digest",
        updated,
    ]);
    assert_eq!(
        draw(&["list-extensions", "--library", "library"])["installed"],
        json!([])
    );
}

#[test]
fn plugin_bounce_cli_round_trips_muted_audio_with_undo() {
    use std::io::Read;
    let ws = Workspace::new();
    fs::write(ws.0.join("dry.wav"), support::pulse_wav(2, 48000)).unwrap();
    ws.workspace_ok("audio", &["import", PROJECT, "dry.wav"]);
    let metadata = ws.workspace_ok(
        "audio",
        &["plugin-bounce-tracks", PROJECT, "--if-revision", "0"],
    );
    let track = metadata["tracks"][0]["id"].as_str().unwrap();
    ws.workspace_ok(
        "audio",
        &[
            "export-plugin-bounce",
            PROJECT,
            "request.zip",
            "--track",
            track,
            "--from",
            "4",
            "--to",
            "36",
            "--if-revision",
            "0",
        ],
    );
    let mut zip = zip::ZipArchive::new(fs::File::open(ws.0.join("request.zip")).unwrap()).unwrap();
    let mut data = Vec::new();
    zip.by_name("input.wav")
        .unwrap()
        .read_to_end(&mut data)
        .unwrap();
    fs::write(ws.0.join("wet.wav"), &data).unwrap();
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))]
    {
        use sha2::{Digest, Sha256};
        let marker = b"Bypass never loads this file.";
        let digest = format!("{:x}", Sha256::digest(marker));
        fs::write(ws.0.join("effect.clap"), marker).unwrap();
        let output = ws.0.join("bypass.wav");
        let mut command = vec![
            "process-plugin-bounce",
            PROJECT,
            "request.zip",
            "bypass.wav",
            "--clap",
            "effect.clap",
            "--effect",
            "org.liris.test-effect",
            "--sha256",
            &digest,
            "--if-revision",
            "0",
            "--bypass",
            "true",
        ];
        let spec = ws.workspace_ok("audio", &["describe", command[0]]);
        assert_eq!(spec["options"][3]["name"], "--execute");
        ws.workspace_fails("audio", &command);
        assert!(!output.exists());
        command.extend(["--execute", "true"]);
        command[9] = "0000000000000000000000000000000000000000000000000000000000000000";
        ws.workspace_fails("audio", &command);
        assert!(!output.exists());
        command[9] = &digest;
        let processed = ws.workspace_ok("audio", &command);
        assert_eq!(processed["bypassed"], true);
        assert_eq!(processed["frames"], 32);
        assert_eq!(fs::read(output).unwrap(), data);
        ws.workspace_fails("audio", &command);
    }
    let inspect = ws.workspace_ok(
        "audio",
        &[
            "inspect-plugin-bounce",
            PROJECT,
            "request.zip",
            "wet.wav",
            "--id",
            "return",
            "--plugin",
            "Local gain",
            "--if-revision",
            "0",
        ],
    );
    assert_eq!(inspect["take"]["frames"], 32);
    assert_eq!(inspect["new_clip_muted"], true);
    let before = fs::read(ws.0.join(PROJECT)).unwrap();
    let mut insert = vec![
        "import-plugin-bounce",
        PROJECT,
        "request.zip",
        "wet.wav",
        "--id",
        "return",
        "--plugin",
        "Local gain",
        "--if-revision",
        "0",
    ];
    ws.workspace_fails("audio", &insert);
    assert_eq!(fs::read(ws.0.join(PROJECT)).unwrap(), before);
    insert.extend(["--approve", "true"]);
    assert_eq!(ws.workspace_ok("audio", &insert)["revision"], 1);
    ws.workspace_fails("audio", &insert);
    let saved = ws.workspace_ok("audio", &["inspect", PROJECT]);
    let clip = saved["audio"]["clips"]
        .as_array()
        .unwrap()
        .iter()
        .find(|clip| clip["id"] == "return")
        .unwrap();
    assert_eq!(clip["start"], 4);
    assert_eq!(clip["muted"], true);
    assert_eq!(clip["external_bounce"]["plug_in"], "Local gain");
    ws.workspace_ok("audio", &["undo", PROJECT, "--if-revision", "1"]);
    assert_eq!(
        ws.workspace_ok("audio", &["inspect", PROJECT])["audio"]["clips"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn project_sync_preserves_assets_checkpoints_history_and_offline_edits() {
    let ws = Workspace::new();
    fs::create_dir(ws.0.join("shared")).unwrap();
    ws.create_project();
    ws.create_dot();
    fs::write(
        ws.0.join("pixel.png"),
        support::photo_png([41, 98, 163, 255]),
    )
    .unwrap();
    ws.workspace_ok(
        "photo",
        &[
            "place",
            PROJECT,
            "pixel",
            "pixel.png",
            "--x",
            "1",
            "--y",
            "1",
        ],
    );
    ws.ok(&["move", PROJECT, "dot", "--x", "25", "--y", "32"]);
    ws.ok(&[
        "comment-revision",
        PROJECT,
        "2",
        "3",
        "dot",
        "Local pencil note",
        "--if-revision",
        "3",
    ]);

    let compare = |file| {
        ws.workspace_ok(
            "canvas",
            &["sync-compare", file, "card", "--sync-root", "shared"],
        )
    };
    let change = |verb: &str, file: &str, reviewed: &Value, flags: &[&str]| {
        let revision = reviewed["revision"].to_string();
        let head = reviewed["head"]["token"].as_str().unwrap_or("empty");
        let mut args = vec![
            verb,
            file,
            "card",
            "--sync-root",
            "shared",
            "--if-revision",
            &revision,
            "--if-head",
            head,
        ];
        args.extend_from_slice(flags);
        ws.run(&args)
    };
    let value = |output: Output| {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };

    let virgin = fs::read(ws.0.join(PROJECT)).unwrap();
    let first = compare(PROJECT);
    assert_eq!(first["state"], "empty");
    assert_eq!(fs::read_dir(ws.0.join("shared")).unwrap().count(), 0);
    assert!(
        !change("sync-publish", PROJECT, &first, &[])
            .status
            .success()
    );
    assert_eq!(fs::read(ws.0.join(PROJECT)).unwrap(), virgin);
    let first = value(change(
        "sync-publish",
        PROJECT,
        &first,
        &["--allow-history", "true"],
    ));
    let remote = &first["comparison"]["head"];
    assert_eq!(first["published"], true);
    assert_eq!(first["comparison"]["revision"], 5);
    assert_eq!(remote["generation"], 1);
    assert_eq!(remote["undo_entries"], 3);
    let snapshot =
        ws.0.join("shared/liris-sync-v1/card/snapshots")
            .join(format!("{}.json", remote["snapshot"].as_str().unwrap()));
    let prior_bytes = fs::read(&snapshot).unwrap();
    let archive: Value = serde_json::from_slice(&prior_bytes).unwrap();
    assert!(archive.get("sync").is_none());
    assert!(archive["review"].get("comments").is_none());
    assert_eq!(archive["assets"].as_array().unwrap().len(), 1);
    assert_eq!(archive["past"].as_array().unwrap().len(), 3);
    assert!(!String::from_utf8_lossy(&prior_bytes).contains("Local pencil note"));
    let saved = ws.ok(&["compare-revisions", PROJECT, "2", "3"]);
    assert_eq!(saved["comments"][0]["text"], "Local pencil note");
    assert_eq!(ws.ok(&["list-revisions", PROJECT])["current"], 3);

    fs::remove_file(ws.0.join("pixel.png")).unwrap();
    ws.ok(&["new", "copy.json", "--width", "192", "--height", "96"]);
    let unpaired = compare("copy.json");
    assert_eq!(unpaired["state"], "unpaired");
    assert!(
        !change("sync-pull", "copy.json", &unpaired, &[])
            .status
            .success()
    );
    let pulled = value(change(
        "sync-pull",
        "copy.json",
        &unpaired,
        &["--resolve", "use-shared"],
    ));
    assert_eq!(pulled["pulled"], true);
    assert_eq!(pulled["comparison"]["revision"], 1);
    ws.ok(&["render", PROJECT, "source.png"]);
    ws.ok(&["render", "copy.json", "copy.png"]);
    assert_eq!(
        fs::read(ws.0.join("source.png")).unwrap(),
        fs::read(ws.0.join("copy.png")).unwrap()
    );

    fs::rename(ws.0.join("shared"), ws.0.join("offline")).unwrap();
    ws.ok(&["move", PROJECT, "dot", "--x", "40", "--y", "32"]);
    ws.ok(&["move", "copy.json", "dot", "--x", "60", "--y", "32"]);
    fs::rename(ws.0.join("offline"), ws.0.join("shared")).unwrap();
    let a = compare(PROJECT);
    let b = compare("copy.json");
    assert_eq!(a["state"], "local-only");
    assert_eq!(b["state"], "local-only");
    let published = value(change(
        "sync-publish",
        PROJECT,
        &a,
        &["--allow-history", "true"],
    ));
    assert_eq!(published["comparison"]["head"]["generation"], 2);
    assert!(
        !change(
            "sync-publish",
            "copy.json",
            &b,
            &["--allow-history", "true"]
        )
        .status
        .success()
    );
    let conflict = compare("copy.json");
    assert_eq!(conflict["state"], "both-changed");
    assert!(
        !change("sync-pull", "copy.json", &conflict, &[])
            .status
            .success()
    );
    let resolved = value(change(
        "sync-pull",
        "copy.json",
        &conflict,
        &["--resolve", "use-shared"],
    ));
    assert_eq!(resolved["comparison"]["revision"], 3);
    assert_eq!(compare("copy.json")["state"], "matched");
    assert_eq!(ws.ok(&["inspect", "copy.json"])["layers"][0]["x"], 40.0);
    ws.ok(&["undo", "copy.json", "--if-revision", "3"]);
    assert_eq!(ws.ok(&["inspect", "copy.json"])["layers"][0]["x"], 60.0);
    assert_eq!(compare("copy.json")["state"], "local-only");
    ws.ok(&["redo", "copy.json", "--if-revision", "4"]);
    let matched = compare("copy.json");
    assert_eq!(matched["state"], "matched");
    assert_eq!(matched["revision"], 5);
    assert_eq!(matched["checkpoint_current"], true);
    let repeated = value(change("sync-pull", "copy.json", &matched, &[]));
    assert_eq!(repeated["comparison"]["revision"], 5);
    assert_eq!(repeated["checkpoint_saved"], false);
    assert_eq!(fs::read(snapshot).unwrap(), prior_bytes);
}

#[test]
fn project_sync_rejects_corrupt_unrelated_and_stale_heads() {
    let ws = Workspace::new();
    for folder in ["shared", "other", "empty"] {
        fs::create_dir(ws.0.join(folder)).unwrap();
    }
    ws.create_project();
    ws.create_dot();
    ws.ok(&["new", "copy.json", "--width", "192", "--height", "96"]);
    ws.ok(&[
        "create",
        "copy.json",
        "ellipse",
        "dot",
        "--x",
        "20",
        "--y",
        "28",
        "--width",
        "40",
        "--height",
        "40",
        "--fill",
        "#ff6535",
    ]);
    let publish = |file, root| {
        ws.ok(&[
            "sync-publish",
            file,
            "card",
            "--sync-root",
            root,
            "--if-revision",
            "1",
            "--if-head",
            "empty",
            "--allow-history",
            "true",
        ])
    };
    let first = publish(PROJECT, "shared");
    publish("copy.json", "other");
    let compare = |root| ws.ok(&["sync-compare", PROJECT, "card", "--sync-root", root]);
    let foreign = compare("other");
    assert_eq!(foreign["state"], "unpaired");
    assert_eq!(foreign["local_content"], foreign["head"]["content"]);
    assert_eq!(foreign["paired"], false);
    ws.fails(&["sync-compare", PROJECT, "card", "--sync-root", "empty"]);
    ws.fails(&["sync-compare", PROJECT, "../card", "--sync-root", "shared"]);
    let base = ws.0.join("shared/liris-sync-v1/card");
    let head = base.join("head.json");
    let old_head = fs::read(&head).unwrap();
    ws.ok(&["move", PROJECT, "dot", "--x", "28", "--y", "34"]);
    let token = first["comparison"]["head"]["token"].as_str().unwrap();
    ws.fails(&[
        "sync-publish",
        PROJECT,
        "card",
        "--sync-root",
        "shared",
        "--if-revision",
        "2",
        "--if-head",
        token,
        "--allow-history",
        "true",
    ]);
    let saved = ws.ok(&[
        "sync-publish",
        PROJECT,
        "card",
        "--sync-root",
        "shared",
        "--if-revision",
        "3",
        "--if-head",
        token,
        "--allow-history",
        "true",
    ]);
    let new_head = fs::read(&head).unwrap();
    fs::write(&head, old_head).unwrap();
    ws.fails(&["sync-compare", PROJECT, "card", "--sync-root", "shared"]);
    fs::write(&head, b"{}").unwrap();
    ws.fails(&["sync-compare", PROJECT, "card", "--sync-root", "shared"]);
    fs::remove_file(&head).unwrap();
    ws.fails(&["sync-compare", PROJECT, "card", "--sync-root", "shared"]);
    fs::write(&head, new_head).unwrap();
    let snapshot = base.join("snapshots").join(format!(
        "{}.json",
        saved["comparison"]["head"]["snapshot"].as_str().unwrap()
    ));
    let original = fs::read(&snapshot).unwrap();
    fs::write(&snapshot, b"{}").unwrap();
    ws.fails(&["sync-compare", PROJECT, "card", "--sync-root", "shared"]);
    fs::write(&snapshot, original).unwrap();
    assert_eq!(compare("shared")["state"], "matched");
}

#[cfg(unix)]
#[test]
fn project_sync_rejects_linked_storage_entries_and_editable_projects_in_the_root() {
    use std::os::unix::fs::symlink;
    let ws = Workspace::new();
    let root = ws.0.join("shared");
    fs::create_dir(&root).unwrap();
    ws.create_project();
    symlink(&root, ws.0.join("aliased")).unwrap();
    ws.fails(&["sync-compare", PROJECT, "card", "--sync-root", "aliased"]);
    let child = root.join("inside.json");
    fs::copy(ws.0.join(PROJECT), child).unwrap();
    ws.fails(&[
        "sync-compare",
        "shared/inside.json",
        "card",
        "--sync-root",
        "shared",
    ]);
    symlink(&ws.0, root.join("liris-sync-v1")).unwrap();
    ws.fails(&["sync-compare", PROJECT, "card", "--sync-root", "shared"]);
    fs::remove_file(root.join("liris-sync-v1")).unwrap();
    fs::create_dir(root.join("liris-sync-v1")).unwrap();
    symlink(&ws.0, root.join("liris-sync-v1/card")).unwrap();
    ws.fails(&["sync-compare", PROJECT, "card", "--sync-root", "shared"]);
    fs::remove_file(root.join("liris-sync-v1/card")).unwrap();
    fs::create_dir(root.join("liris-sync-v1/card")).unwrap();
    symlink(
        ws.0.join(PROJECT),
        root.join("liris-sync-v1/card/head.json"),
    )
    .unwrap();
    ws.fails(&["sync-compare", PROJECT, "card", "--sync-root", "shared"]);
    assert_eq!(ws.inspect()["revision"], 0);
}

#[test]
fn project_sync_serializes_two_first_publications_without_clobbering() {
    let ws = Workspace::new();
    fs::create_dir(ws.0.join("shared")).unwrap();
    ws.create_project();
    ws.create_dot();
    ws.ok(&["new", "other.json", "--width", "120", "--height", "72"]);
    ws.ok(&[
        "create",
        "other.json",
        "rectangle",
        "card",
        "--x",
        "4",
        "--y",
        "6",
        "--width",
        "10",
        "--height",
        "12",
    ]);
    let publish = |file| {
        ws.command(&[
            "sync-publish",
            file,
            "race",
            "--sync-root",
            "shared",
            "--if-revision",
            "1",
            "--if-head",
            "empty",
            "--allow-history",
            "true",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
    };
    let a = publish(PROJECT);
    let b = publish("other.json");
    let a = a.wait_with_output().unwrap();
    let b = b.wait_with_output().unwrap();
    assert_ne!(a.status.success(), b.status.success());
    let base = ws.0.join("shared/liris-sync-v1/race");
    assert_eq!(fs::read_dir(base.join("snapshots")).unwrap().count(), 1);
    let (winner, loser, result) = if a.status.success() {
        (PROJECT, "other.json", &a.stdout)
    } else {
        ("other.json", PROJECT, &b.stdout)
    };
    let result: Value = serde_json::from_slice(result).unwrap();
    assert_eq!(result["comparison"]["head"]["generation"], 1);
    assert_eq!(ws.ok(&["inspect", winner])["revision"], 2);
    assert_eq!(ws.ok(&["inspect", loser])["revision"], 1);
}

#[cfg(target_os = "linux")]
#[test]
fn organization_access_local_service_guards_archives_agents_and_audit() {
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::process::Child;

    struct Running(Child);
    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let ws = Workspace::new();
    let uid = ws.0.metadata().unwrap().uid().to_string();
    let root = ws.0.join("data");
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    ws.workspace_fails("org", &["init", "data", "Field studio", &uid]);
    let initial = ws.workspace_ok(
        "org",
        &[
            "init",
            "data",
            "Field studio",
            &uid,
            "--demo-same-uid",
            "true",
        ],
    );
    let organization = initial["organization"].as_str().unwrap();
    assert_eq!(initial["demo_same_uid"], true);
    assert_eq!(ws.workspace_ok("org", &["status"])["available"], true);
    let start = |socket: &str| {
        let mut server = Running(
            ws.workspace_command("org", &["serve", "data", socket])
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        let mut line = String::new();
        BufReader::new(server.0.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let status: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(status["ready"], true);
        server
    };
    let describe = ws.workspace_ok("org", &["describe", "publish"]);
    assert_eq!(describe, ws.workspace_ok("org", &["publish", "--help"]));
    assert_eq!(describe["verb"], "publish");
    assert_eq!(
        describe["required_client_options"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(describe["examples"].as_array().unwrap().len(), 1);
    let service = start("s");
    let call = |args: &[&str]| {
        let mut command = ws.workspace_command("org", args);
        command
            .args(["--socket", "s", "--service-uid", &uid])
            .output()
            .unwrap()
    };
    let success = |args: &[&str]| {
        let result = call(args);
        assert!(
            result.status.success(),
            "{}: {}",
            args[0],
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let failure = |args: &[&str]| {
        let result = call(args);
        assert!(!result.status.success(), "unexpected success: {}", args[0]);
    };
    ws.workspace_fails(
        "org",
        &["list", "--socket", "s", "--service-uid", "4294967294"],
    );
    assert_eq!(success(&["list"])["organizations"][0]["id"], organization);
    let a = success(&[
        "create-project",
        organization,
        "Field report",
        "--if-access",
        "0",
    ]);
    let b = success(&[
        "create-project",
        organization,
        "Private draft",
        "--if-access",
        "1",
    ]);
    let a = a["id"].as_str().unwrap();
    let b = b["id"].as_str().unwrap();

    ws.create_project();
    ws.create_dot();
    let state = success(&["compare", a]);
    assert!(state["head"].is_null());
    assert_eq!(state["access_revision"], 2);
    let publish = |guard| {
        success(&[
            "publish",
            a,
            PROJECT,
            "--if-access",
            "2",
            "--if-head",
            guard,
            "--if-revision",
            "1",
            "--allow-history",
            "true",
        ])
    };
    failure(&[
        "publish",
        a,
        PROJECT,
        "--if-access",
        "2",
        "--if-head",
        "empty",
        "--if-revision",
        "0",
        "--allow-history",
        "true",
    ]);
    let shared = publish("empty");
    let head = shared["head"]["token"].as_str().unwrap();
    let digest = shared["head"]["snapshot"]["digest"].as_str().unwrap();
    let blob = root.join(format!("snapshot-{digest}.json"));
    let archive = fs::read(&blob).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&archive).unwrap()["past"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    failure(&[
        "publish",
        a,
        PROJECT,
        "--if-access",
        "2",
        "--if-head",
        "empty",
        "--if-revision",
        "1",
        "--allow-history",
        "true",
    ]);
    success(&[
        "checkout",
        a,
        "received.json",
        "--if-access",
        "2",
        "--if-head",
        head,
    ]);
    assert_eq!(fs::read(ws.0.join("received.json")).unwrap(), archive);
    failure(&[
        "checkout",
        a,
        "received.json",
        "--if-access",
        "2",
        "--if-head",
        head,
    ]);

    let issued = success(&[
        "issue-agent",
        a,
        &uid,
        "read",
        "--if-access",
        "2",
        "--credential-output",
        "agent.key",
    ]);
    let agent = issued["agent"].as_str().unwrap();
    assert_eq!(issued["credential_saved"], true);
    let key_path = ws.0.join("agent.key");
    let key = fs::read_to_string(&key_path).unwrap();
    assert_eq!(key.len(), 64);
    assert_eq!(key_path.metadata().unwrap().mode() & 0o777, 0o600);
    assert!(!issued.to_string().contains(&key));
    let listed = success(&["list", "--credential-file", "agent.key"]);
    assert_eq!(listed["projects"].as_array().unwrap().len(), 1);
    assert_eq!(listed["projects"][0]["id"], a);
    failure(&["compare", b, "--credential-file", "agent.key"]);
    failure(&[
        "publish",
        a,
        PROJECT,
        "--if-access",
        "3",
        "--if-head",
        head,
        "--if-revision",
        "1",
        "--allow-history",
        "true",
        "--credential-file",
        "agent.key",
    ]);
    let mut child = ws
        .workspace_command(
            "org",
            &[
                "compare",
                a,
                "--socket",
                "s",
                "--service-uid",
                &uid,
                "--credential-file",
                "-",
            ],
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(key.as_bytes())
        .unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    success(&["revoke-agent", a, agent, "--if-access", "3"]);
    failure(&["compare", a, "--credential-file", "agent.key"]);

    let other = success(&["create-org", "Review studio", &uid, "--if-access", "4"]);
    let other = other["id"].as_str().unwrap();
    success(&["grant-read", a, other, &uid, "--if-access", "5"]);
    failure(&[
        "checkout",
        a,
        "stale.json",
        "--if-access",
        "5",
        "--if-head",
        head,
    ]);
    assert!(!ws.0.join("stale.json").exists());
    success(&["revoke-read", a, other, &uid, "--if-access", "6"]);
    let audit = success(&["audit", other]);
    for action in ["grant-read", "revoke-read"] {
        assert!(
            audit["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| event["operation"] == action)
        );
    }
    assert!(
        !fs::read_to_string(root.join("organization.json"))
            .unwrap()
            .contains(&key)
    );
    drop(service);
    let _reopened = start("r");
    assert_eq!(
        ws.workspace_ok(
            "org",
            &["compare", a, "--socket", "r", "--service-uid", &uid]
        )["head"]["token"],
        head
    );
    assert_eq!(fs::read(blob).unwrap(), archive);
}

#[test]
fn audio_strip_silence_previews_exact_gaps_preserves_assets_and_is_undoable() {
    let workspace = Workspace::new();
    let audio = |args: &[&str]| workspace.workspace_ok("audio", args);
    let mut source = support::pulse_wav(2, 48_000);
    let frame = |sample: i16| [sample.to_le_bytes(), (-sample).to_le_bytes()].concat();
    let original: Vec<_> = (0..9000)
        .flat_map(|i| {
            frame(
                if (801..1501).contains(&i)
                    || (2501..3803).contains(&i)
                    || (6203..8300).contains(&i)
                {
                    5000
                } else {
                    23
                },
            )
        })
        .collect();
    source.truncate(44);
    source.extend_from_slice(&original);
    let riff_size = (source.len() - 8) as u32;
    source[4..8].copy_from_slice(&riff_size.to_le_bytes());
    source[40..44].copy_from_slice(&(original.len() as u32).to_le_bytes());
    fs::write(workspace.0.join("strip.wav"), &source).unwrap();
    audio(&["import", PROJECT, "strip.wav", "--id", "signal"]);
    audio(&["move-clip", PROJECT, "signal", "--start", "101"]);
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    let selection = [
        PROJECT,
        "--track",
        "audio-1",
        "--from",
        "503",
        "--to",
        "8701",
        "--threshold-db",
        "-40",
        "--min-length-ms",
        "50",
        "--pad-before-ms",
        "1",
        "--pad-after-ms",
        "2",
        "--if-revision",
        "1",
    ];
    let preview = audio(&[&["preview-strip-silence"][..], &selection].concat());
    assert_eq!(
        preview["plan"]["kept"],
        json!([{"start":854,"end":4000},{"start":6256,"end":8497}])
    );
    let fragments = &preview["plan"]["clips"][0]["fragments"];
    assert_eq!(
        fragments[0],
        json!({"id":"signal","start":101,"end":503,"offset":0})
    );
    assert_eq!(
        fragments[2],
        json!({"id":"signal-strip-3","start":6256,"end":8497,"offset":6155})
    );
    assert_eq!(preview["plan"]["saves_tracks"], true);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
    assert_eq!(
        audio(&[&["strip-silence"][..], &selection].concat()),
        json!({"revision":2,"changed":true})
    );
    workspace.workspace_fails("audio", &[&["strip-silence"][..], &selection].concat());
    let trimmed = audio(&["inspect", PROJECT, "signal-strip-3"]);
    assert_eq!(trimmed["offset"], 6155);
    assert_eq!(
        trimmed["asset"],
        audio(&["inspect", PROJECT, "signal"])["asset"]
    );
    let pin = audio(&["list-revisions", PROJECT, "--if-revision", "2"]);
    assert_eq!(pin["revision"], 2);
    audio(&["undo", PROJECT, "--if-revision", "2"]);
    assert_eq!(audio(&["inspect", PROJECT, "signal"])["length"], 9000);
}

fn png_density_tuple(value: Option<png::PixelDimensions>) -> Option<(u32, u32, png::Unit)> {
    value.map(|density| (density.xppu, density.yppu, density.unit))
}

#[test]
fn photo_dimensions_round_trip_anisotropic_density_crop_resize_undo_and_scale() {
    use png::{BitDepth, Decoder, PixelDimensions, Unit};
    use std::io::Cursor;

    let ws = Workspace::new();
    let photo = |args: &[&str]| ws.workspace_ok("photo", args);
    let fail = |args: &[&str]| ws.workspace_fails("photo", args);
    let density = PixelDimensions {
        xppu: 11811,
        yppu: 5906,
        unit: Unit::Meter,
    };
    fs::write(
        ws.0.join("photo.png"),
        support::density_png(Some(density), BitDepth::Eight),
    )
    .unwrap();
    photo(&["import", PROJECT, "photo.png"]);
    let read = || photo(&["read-dimensions", PROJECT]);
    let render = |output: &str| {
        photo(&["render", PROJECT, output]);
        let bytes = fs::read(ws.0.join(output)).unwrap();
        let mut decoder = Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let (width, height, density) = (
            decoder.info().width,
            decoder.info().height,
            decoder.info().pixel_dims,
        );
        let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
        decoder.next_frame(&mut pixels).unwrap();
        (width, height, density, pixels)
    };
    let original = read();
    assert_eq!(
        original["density"],
        json!({"x_ppu":11811,"y_ppu":5906,"unit":"meter"})
    );
    let original_print = original["print_mm"].as_array().unwrap();
    assert!((original_print[0].as_f64().unwrap() - 8000.0 / 11811.0).abs() < 1e-9);
    assert!((original_print[1].as_f64().unwrap() - 6000.0 / 5906.0).abs() < 1e-9);
    let raw = render("before.png");
    photo(&["set-density", PROJECT, "--ppi", "240", "--if-revision", "0"]);
    let edited = render("density-only.png");
    assert_eq!(edited.2.unwrap().xppu, 9449);
    assert_eq!(raw.3, edited.3);
    photo(&["undo", PROJECT, "--if-revision", "1"]);
    assert_eq!(read()["density"], original["density"]);
    fail(&["crop", PROJECT, "--rect", "1,1,4,2", "--if-revision", "1"]);
    let cropped = photo(&["crop", PROJECT, "--rect", "1,1,4,2", "--if-revision", "2"]);
    assert_eq!(cropped["revision"], 3);
    assert_eq!(cropped["density"], original["density"]);
    let crop_png = render("crop.png");
    assert_eq!((crop_png.0, crop_png.1), (4, 2));
    assert_eq!(
        png_density_tuple(crop_png.2),
        Some((11811, 5906, Unit::Meter))
    );
    assert_eq!(&crop_png.3[..4], &[21, 34, 24, 255]);
    let resized = photo(&[
        "set-density",
        PROJECT,
        "--x-ppi",
        "600",
        "--y-ppi",
        "300",
        "--keep-print-size",
        "true",
        "--if-revision",
        "3",
    ]);
    assert_eq!(
        (resized["width"].as_f64(), resized["height"].as_f64()),
        (Some(8.0), Some(4.0))
    );
    for (before, after) in cropped["print_mm"]
        .as_array()
        .unwrap()
        .iter()
        .zip(resized["print_mm"].as_array().unwrap())
    {
        assert!((before.as_f64().unwrap() - after.as_f64().unwrap()).abs() < 0.0001);
    }
    let resized_png = render("resized.png");
    assert_eq!(&resized_png.3[..8], &[21, 34, 24, 255, 21, 34, 24, 255]);
    photo(&["render", PROJECT, "twice.png", "--scale", "2"]);
    let double = fs::read(ws.0.join("twice.png")).unwrap();
    let format = Decoder::new(Cursor::new(&double)).read_info().unwrap();
    assert_eq!((format.info().width, format.info().height), (16, 8));
    assert_eq!(
        png_density_tuple(format.info().pixel_dims),
        Some((47244, 23622, Unit::Meter))
    );
    photo(&["import", "reopened.json", "twice.png"]);
    assert_eq!(
        photo(&["read-dimensions", "reopened.json"])["print_mm"],
        resized["print_mm"]
    );
    photo(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(read()["print_mm"], cropped["print_mm"]);
    photo(&["redo", PROJECT, "--if-revision", "5"]);
    assert_eq!(read()["print_mm"], resized["print_mm"]);
    fail(&[
        "resize",
        PROJECT,
        "--width",
        "16384",
        "--height",
        "16384",
        "--if-revision",
        "6",
    ]);
    assert_eq!(read()["revision"], 6);
}

#[test]
fn photo_dimensions_preserve_unknown_units_legacy_and_sixteen_bit_crops() {
    use png::{BitDepth, Decoder, PixelDimensions, Unit};
    use std::io::Cursor;

    let ws = Workspace::new();
    let photo = |args: &[&str]| ws.workspace_ok("photo", args);
    let fail = |args: &[&str]| ws.workspace_fails("photo", args);
    let unknown = PixelDimensions {
        xppu: 4,
        yppu: 3,
        unit: Unit::Unspecified,
    };
    let extreme = PixelDimensions {
        xppu: u32::MAX,
        yppu: u32::MAX,
        unit: Unit::Meter,
    };
    let zero = PixelDimensions {
        xppu: 0,
        yppu: 900,
        unit: Unit::Meter,
    };
    for (name, value) in [
        ("absent", None),
        ("unknown", Some(unknown)),
        ("extreme", Some(extreme)),
        ("zero", Some(zero)),
    ] {
        let png = format!("{name}.png");
        let project = format!("{name}.json");
        let output = format!("{name}-out.png");
        fs::write(
            ws.0.join(&png),
            support::density_png(value, BitDepth::Eight),
        )
        .unwrap();
        photo(&["import", &project, &png]);
        photo(&["render", &project, &output]);
        let bytes = fs::read(ws.0.join(output)).unwrap();
        let info = Decoder::new(Cursor::new(&bytes)).read_info().unwrap();
        assert_eq!(
            png_density_tuple(info.info().pixel_dims),
            png_density_tuple(if name == "zero" { None } else { value })
        );
        let dimensions = photo(&["read-dimensions", &project]);
        if name != "extreme" {
            assert!(dimensions["print_mm"].is_null());
        }
    }
    let unknown_dimensions = photo(&["read-dimensions", "unknown.json"]);
    assert_eq!(unknown_dimensions["pixel_aspect_ratio"], json!([3, 4]));
    fail(&[
        "set-density",
        "unknown.json",
        "--ppi",
        "300",
        "--keep-print-size",
        "true",
        "--if-revision",
        "0",
    ]);
    fail(&[
        "set-density",
        "unknown.json",
        "--ppi",
        "10001",
        "--if-revision",
        "0",
    ]);
    fail(&["render", "extreme.json", "exceeds.png", "--scale", "2"]);
    let native =
        |name| serde_json::from_slice::<Value>(&fs::read(ws.0.join(name)).unwrap()).unwrap();
    assert!(
        native("absent.json")["document"]
            .get("print_density")
            .is_none()
    );
    assert_eq!(
        native("absent.json")["assets"],
        native("unknown.json")["assets"]
    );
    photo(&[
        "set-density",
        "unknown.json",
        "--clear",
        "true",
        "--if-revision",
        "0",
    ]);
    assert!(photo(&["read-dimensions", "unknown.json"])["density"].is_null());

    let metric = PixelDimensions {
        xppu: 11811,
        yppu: 11811,
        unit: Unit::Meter,
    };
    fs::write(
        ws.0.join("linear.png"),
        support::density_png(Some(metric), BitDepth::Sixteen),
    )
    .unwrap();
    photo(&["import-depth", "linear.json", "linear.png"]);
    photo(&[
        "set-depth",
        "linear.json",
        "--crop",
        "1,1,4,2",
        "--if-revision",
        "0",
    ]);
    assert_eq!(
        photo(&["read-dimensions", "linear.json"])["density"]["x_ppu"],
        11811
    );
    photo(&[
        "export-depth",
        "linear.json",
        "linear-out.png",
        "--format",
        "png",
        "--depth",
        "16",
        "--if-revision",
        "1",
    ]);
    let bytes = fs::read(ws.0.join("linear-out.png")).unwrap();
    let info = Decoder::new(Cursor::new(&bytes)).read_info().unwrap();
    assert_eq!(
        (info.info().width, info.info().height, info.info().bit_depth),
        (4, 2, BitDepth::Sixteen)
    );
    assert_eq!(
        png_density_tuple(info.info().pixel_dims),
        Some((11811, 11811, Unit::Meter))
    );
}

#[test]
fn photo_dimensions_reject_lossy_layered_resize_without_writes() {
    let ws = Workspace::new();
    ws.create_project();
    ws.create_dot();
    let photo = |args: &[&str]| ws.workspace_ok("photo", args);
    let current = photo(&["set-density", PROJECT, "--ppi", "300", "--if-revision", "1"]);
    assert_eq!(current["can_edit_pixels"], false);
    let original = fs::read(ws.0.join(PROJECT)).unwrap();
    ws.workspace_fails(
        "photo",
        &[
            "resize",
            PROJECT,
            "--width",
            "80",
            "--height",
            "48",
            "--if-revision",
            "2",
        ],
    );
    assert_eq!(fs::read(ws.0.join(PROJECT)).unwrap(), original);
}

#[test]
fn cli_descriptions_cover_advertised_commands_in_every_workspace_without_project_io() {
    let workspace = Workspace::new();
    for (namespace, detailed_aliases) in [
        ("draw", &["apply-gradient-preset"][..]),
        ("canvas", &["apply-gradient-preset"]),
        ("photo", &["render"]),
        (
            "video",
            &[
                "read-expressions",
                "set-expression",
                "remove-expression",
                "set-blur",
                "queue-render",
                "list-renders",
                "run-render",
                "cancel-render",
                "export-render",
                "remove-render",
            ],
        ),
        (
            "audio",
            &[
                "strip-silence-tracks",
                "preview-strip-silence",
                "strip-silence",
                "plugin-bounce-tracks",
                "export-plugin-bounce",
                "inspect-plugin-bounce",
                "import-plugin-bounce",
                "process-plugin-bounce",
            ],
        ),
        ("sculpt", &["inspect"]),
        ("docs", &["read-range"]),
    ] {
        let help = workspace.workspace_ok(namespace, &["help"]);
        let advertised = help["commands"].as_object().expect("workspace commands");
        assert!(!advertised.is_empty(), "{namespace}");
        for (command, syntax) in advertised {
            let description = workspace.workspace_ok(namespace, &["describe", command]);
            assert_eq!(
                description["verb"],
                command.as_str(),
                "{namespace} {command}"
            );
            assert_eq!(&description["syntax"], syntax, "{namespace} {command}");
            for field in ["arguments", "options"] {
                let entries = description[field]
                    .as_array()
                    .unwrap_or_else(|| panic!("{namespace} {command} has no {field} array"));
                for entry in entries {
                    assert!(
                        entry["name"].as_str().is_some_and(|name| !name.is_empty())
                            && entry["type"].as_str().is_some_and(|kind| !kind.is_empty())
                            && entry["required"].is_boolean(),
                        "{namespace} {command} has incomplete {field}: {entry}"
                    );
                }
            }
            assert!(
                description["examples"].as_array().is_some_and(|examples| {
                    !examples.is_empty()
                        && examples.iter().all(|example| {
                            example.as_str().is_some_and(|line| !line.trim().is_empty())
                        })
                }),
                "{namespace} {command} has no usable examples"
            );
        }
        for command in detailed_aliases {
            assert!(advertised.contains_key(*command), "{namespace} {command}");
            let description = workspace.workspace_ok(namespace, &["describe", command]);
            assert_eq!(
                workspace.workspace_ok(namespace, &[command, "--help"]),
                description,
                "{namespace} {command}"
            );
        }
    }

    for (namespace, verb, expected_arguments, required_flags) in [
        (
            "video",
            "read-expressions",
            &[("project", true), ("frame", false)][..],
            &[][..],
        ),
        (
            "video",
            "queue-render",
            &[
                ("project", true),
                ("format", true),
                ("from", true),
                ("to", true),
            ],
            &["--if-revision"],
        ),
        (
            "video",
            "export-render",
            &[("project", true), ("job", true), ("output", true)],
            &[],
        ),
        (
            "audio",
            "preview-strip-silence",
            &[("project", true)],
            &["--if-revision", "--track"],
        ),
        (
            "audio",
            "export-plugin-bounce",
            &[("project", true), ("output", true)],
            &["--track", "--from", "--to", "--if-revision"],
        ),
        (
            "audio",
            "inspect-plugin-bounce",
            &[("project", true), ("request", true), ("take", true)],
            &["--id", "--plugin", "--if-revision"],
        ),
        (
            "audio",
            "import-plugin-bounce",
            &[("project", true), ("request", true), ("take", true)],
            &["--id", "--plugin", "--approve", "--if-revision"],
        ),
        (
            "audio",
            "process-plugin-bounce",
            &[("project", true), ("request", true), ("output", true)],
            &[
                "--clap",
                "--sha256",
                "--effect",
                "--execute",
                "--if-revision",
            ],
        ),
    ] {
        let description = workspace.workspace_ok(namespace, &["describe", verb]);
        let arguments = description["arguments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|argument| {
                (
                    argument["name"].as_str().unwrap(),
                    argument["required"].as_bool().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        let flags = description["options"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|option| option["required"] == true)
            .map(|option| option["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            arguments.as_slice(),
            expected_arguments,
            "{namespace} {verb}"
        );
        assert_eq!(flags.as_slice(), required_flags, "{namespace} {verb}");
    }
    assert!(fs::read_dir(&workspace.0).unwrap().next().is_none());
}

#[test]
fn gradient_presets_transfer_editable_stops_and_fit_the_target_without_repositioning() {
    let workspace = Workspace::new();
    for namespace in ["draw", "canvas"] {
        for (verb, expected) in [
            ("gradient-presets", vec!["project"]),
            ("save-gradient-preset", vec!["project", "id"]),
            ("apply-gradient-preset", vec!["project", "id", "layers"]),
            ("remove-gradient-preset", vec!["project", "id"]),
            ("export-gradient-presets", vec!["project", "output"]),
            ("import-gradient-presets", vec!["project", "input"]),
        ] {
            let help = workspace.workspace_ok(namespace, &["describe", verb]);
            let args = help["arguments"].as_array().unwrap();
            let names: Vec<_> = args
                .iter()
                .map(|arg| arg["name"].as_str().unwrap())
                .collect();
            assert_eq!(names, expected, "{namespace} {verb}");
            if verb == "apply-gradient-preset" {
                assert_eq!(args[2]["variadic"], true);
                assert_eq!(args[2]["required"], false);
                assert_eq!(args[2]["default"][0], "@selection");
            }
        }
    }
    let draw = |args: &[&str]| workspace.workspace_ok("draw", args);
    let canvas = |args: &[&str]| workspace.workspace_ok("canvas", args);
    let paint = r##"{"kind":"radial","stops":[{"offset":0.0,"color":"#284860","midpoint":0.65},{"offset":0.63,"color":"#b76037","opacity":0.7},{"offset":1.0,"color":"#edc694"}],"spread":"reflect","repeats":2}"##;
    draw(&["new", "source.json", "--width", "100", "--height", "80"]);
    draw(&[
        "save-gradient-preset",
        "source.json",
        "lamp",
        "--paint",
        paint,
        "--name",
        "Reading lamp",
        "--if-revision",
        "0",
    ]);
    draw(&[
        "export-gradient-presets",
        "source.json",
        "carry.json",
        "--if-revision",
        "1",
    ]);
    workspace.workspace_fails(
        "draw",
        &[
            "export-gradient-presets",
            "source.json",
            "carry.json",
            "--if-revision",
            "1",
        ],
    );
    let portable = fs::read(workspace.0.join("carry.json")).unwrap();
    let bundle: Value = serde_json::from_slice(&portable).unwrap();
    assert_eq!(bundle["version"], 1);
    assert_eq!(
        bundle["presets"][0]["paint"],
        serde_json::from_str::<Value>(paint).unwrap()
    );

    canvas(&["new", PROJECT, "--width", "250", "--height", "100"]);
    draw(&[
        "create",
        PROJECT,
        "rectangle",
        "body",
        "--x",
        "11",
        "--y",
        "15",
        "--width",
        "160",
        "--height",
        "34",
        "--fill",
        "#22bbcc",
    ]);
    draw(&[
        "create", PROJECT, "ellipse", "guard", "--x", "180", "--y", "18", "--width", "32",
        "--height", "54", "--locked", "true",
    ]);
    canvas(&[
        "import-gradient-presets",
        PROJECT,
        "carry.json",
        "--if-revision",
        "2",
    ]);
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    for rejected in [
        &[
            "import-gradient-presets",
            PROJECT,
            "carry.json",
            "--if-revision",
            "3",
        ][..],
        &[
            "apply-gradient-preset",
            PROJECT,
            "lamp",
            "body",
            "guard",
            "--if-revision",
            "3",
        ][..],
        &[
            "apply-gradient-preset",
            PROJECT,
            "lamp",
            "body",
            "--if-revision",
            "2",
        ][..],
    ] {
        workspace.workspace_fails("canvas", rejected);
        assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
    }
    draw(&[
        "apply-gradient-preset",
        PROJECT,
        "lamp",
        "body",
        "--if-revision",
        "3",
    ]);
    let first = draw(&["inspect", PROJECT, "body"]);
    let gradient = &first["gradient"];
    assert_eq!(gradient["units"], "userSpaceOnUse");
    assert_eq!(gradient["cx"], 91.0);
    assert_eq!(gradient["cy"], 32.0);
    assert_eq!(gradient["r"], 80.0);
    assert_eq!(gradient["stops"], bundle["presets"][0]["paint"]["stops"]);
    canvas(&[
        "remove-gradient-preset",
        PROJECT,
        "lamp",
        "--if-revision",
        "4",
    ]);
    assert_eq!(draw(&["inspect", PROJECT, "body"]), first);
    draw(&["undo", PROJECT, "--if-revision", "5"]);
    assert_eq!(
        draw(&["gradient-presets", PROJECT, "--if-revision", "6"])["presets"],
        bundle["presets"]
    );
    assert_eq!(fs::read(workspace.0.join("carry.json")).unwrap(), portable);
}

#[test]
fn docs_slide_web_links_round_trip_guard_text_and_remove() {
    use std::io::{Cursor, Read};

    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r#"[{"op":"add_slide","id":"pier","title":"É🚢 Harbor index","body":"First\r\nChoose a pier"}]"#,
    ]);
    let rectangle = docs(&["describe", "add-slide-rectangle"]);
    assert!(rectangle["model"].as_str().unwrap().contains("rectangle"));
    let unguarded = workspace
        .workspace_command("docs", &["add-slide-rectangle", PROJECT, "pier", "map"])
        .output()
        .unwrap();
    assert!(!unguarded.status.success());
    let error: Value = serde_json::from_slice(&unguarded.stderr).unwrap();
    assert_eq!(
        error["error"],
        "add-slide-rectangle requires --if-revision N"
    );
    docs(&[
        "add-slide-rectangle",
        PROJECT,
        "pier",
        "map",
        "--bounds",
        "90,180,170,75",
        "--fill",
        "#38617D",
        "--name",
        "Port map",
        "--if-revision",
        "1",
    ]);
    docs(&[
        "set-slide-link",
        PROJECT,
        "pier",
        "label",
        "--text",
        "title",
        "--start",
        "1",
        "--end",
        "9",
        "--url",
        "https://harbor.example.test/index#pier",
        "--if-revision",
        "2",
    ]);
    docs(&[
        "set-slide-link",
        PROJECT,
        "pier",
        "body-link",
        "--text",
        "body",
        "--start",
        "7",
        "--end",
        "13",
        "--url",
        "https://harbor.example.test/choose",
        "--if-revision",
        "3",
    ]);
    let active = docs(&[
        "set-slide-link",
        PROJECT,
        "pier",
        "button",
        "--shape",
        "map",
        "--tooltip",
        "Port & map",
        "--url",
        "https://harbor.example.test/map?a=1&b=2",
        "--if-revision",
        "4",
    ]);
    assert_eq!(active["revision"], 5);
    assert_eq!(active["links"].as_array().unwrap().len(), 3);
    let bytes = fs::read(workspace.0.join(PROJECT)).unwrap();
    for url in [
        "javascript:alert(1)",
        "file:///tmp/pier",
        "//harbor.example.test",
        "https://user@harbor.example.test/",
        "https://harbor.example.test\\@other.example.test/",
        "https://harbor%2Eexample.test/",
    ] {
        workspace.workspace_fails(
            "docs",
            &[
                "set-slide-link",
                PROJECT,
                "pier",
                "button",
                "--shape",
                "map",
                "--url",
                url,
                "--if-revision",
                "5",
            ],
        );
    }
    workspace.workspace_fails(
        "docs",
        &[
            "set-slide-link",
            PROJECT,
            "pier",
            "bad",
            "--text",
            "title",
            "--start",
            "0",
            "--end",
            "4",
            "--url",
            "https://harbor.example.test",
            "--if-revision",
            "5",
        ],
    );
    workspace.workspace_fails(
        "docs",
        &[
            "set-slide",
            PROJECT,
            "pier",
            "--title",
            "New heading",
            "--if-revision",
            "5",
        ],
    );
    workspace.workspace_fails(
        "docs",
        &[
            "remove-slide-link",
            PROJECT,
            "pier",
            "button",
            "--if-revision",
            "4",
        ],
    );
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), bytes);

    docs(&["export-slides", PROJECT, "pier.pptx", "--if-revision", "5"]);
    let package = fs::read(workspace.0.join("pier.pptx")).unwrap();
    let mut archive = zip::ZipArchive::new(Cursor::new(package)).unwrap();
    let mut rels = String::new();
    archive
        .by_name("ppt/slides/_rels/slide1.xml.rels")
        .unwrap()
        .read_to_string(&mut rels)
        .unwrap();
    assert_eq!(rels.matches(r#"TargetMode="External""#).count(), 3);
    assert!(rels.contains("?a=1&amp;b=2"));
    let mut slide = String::new();
    archive
        .by_name("ppt/slides/slide1.xml")
        .unwrap()
        .read_to_string(&mut slide)
        .unwrap();
    assert!(slide.contains(">🚢 Harbor<"));
    assert!(slide.contains(">Choose<"));
    assert!(slide.contains(r#" tooltip="Port &amp; map""#));

    docs(&["import", "reopened.json", "pier.pptx"]);
    let links = docs(&["read-slide-links", "reopened.json", "slide-1"]);
    assert_eq!(links["links"][0]["target"], active["links"][0]["target"]);
    assert_eq!(links["links"][1]["target"]["start"], 6);
    assert_eq!(links["links"][2]["target"], active["links"][2]["target"]);
    assert_eq!(links["links"][2]["url"], active["links"][2]["url"]);
    assert_eq!(links["links"][2]["tooltip"], "Port & map");
    docs(&[
        "remove-slide-link",
        PROJECT,
        "pier",
        "label",
        "--if-revision",
        "5",
    ]);
    docs(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(
        docs(&["read-slide-links", PROJECT, "pier"])["links"],
        active["links"]
    );
    docs(&[
        "remove-slide-object",
        PROJECT,
        "pier",
        "map",
        "--if-revision",
        "7",
    ]);
    assert_eq!(
        docs(&["read-slide-links", PROJECT, "pier"])["links"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn sculpt_detail_source_lifecycle_and_projection_refusals() {
    let workspace = Workspace::new();
    let sculpt = |args: &[&str]| workspace.workspace_ok("sculpt", args);
    fs::write(workspace.0.join("target.obj"), support::TRIANGLE_OBJ).unwrap();
    fs::write(
        workspace.0.join("source.obj"),
        b"v -12 -12 0.25\nv 12 -12 0.25\nv 0 24 0.25\nvn 0 0.6 0.8\nf 1//1 2//1 3//1\n",
    )
    .unwrap();
    sculpt(&["import", PROJECT, "target.obj"]);
    let original = sculpt(&["mesh", PROJECT]);
    workspace.workspace_fails(
        "sculpt",
        &[
            "set-detail-source",
            PROJECT,
            "source.obj",
            "--name",
            "/tmp/private",
            "--if-revision",
            "0",
        ],
    );
    let source = sculpt(&[
        "set-detail-source",
        PROJECT,
        "source.obj",
        "--name",
        "Paint grooves",
        "--if-revision",
        "0",
    ]);
    assert_eq!(source["source"]["triangles"], 1);
    fs::remove_file(workspace.0.join("source.obj")).unwrap();
    assert_eq!(sculpt(&["read-detail-source", PROJECT]), source);
    assert_eq!(sculpt(&["mesh", PROJECT]), original);
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    for (file, map, front, rear) in [
        ("invalid.png", "detail-normal", "0", "0"),
        ("invalid.png", "detail-normal", "4.01", "0"),
        ("invalid.png", "normal", "1", "1"),
    ] {
        workspace.workspace_fails(
            "sculpt",
            &[
                "bake",
                PROJECT,
                file,
                "--material",
                "Stone",
                "--tile",
                "1001",
                "--map",
                map,
                "--frontal",
                front,
                "--rear",
                rear,
                "--if-revision",
                "1",
            ],
        );
        assert!(!workspace.0.join(file).exists());
    }
    workspace.workspace_fails(
        "sculpt",
        &["clear-detail-source", PROJECT, "--if-revision", "0"],
    );
    let map = sculpt(&[
        "bake",
        PROJECT,
        "transfer.png",
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--map",
        "detail-normal",
        "--size",
        "16",
        "--frontal",
        "1",
        "--rear",
        "0",
        "--if-revision",
        "1",
    ]);
    assert!(map["coverage"]["hits"].as_u64().unwrap() > 0);
    assert_eq!(map["coverage"]["misses"], 0);
    assert_eq!(
        map["coverage"]["hits"].as_u64().unwrap() + map["coverage"]["uncovered"].as_u64().unwrap(),
        16 * 16
    );
    let baked = fs::read(workspace.0.join("transfer.png")).unwrap();
    for (output, revision) in [("transfer.png", "1"), ("stale.png", "0")] {
        workspace.workspace_fails(
            "sculpt",
            &[
                "bake",
                PROJECT,
                output,
                "--material",
                "Stone",
                "--tile",
                "1001",
                "--map",
                "detail-normal",
                "--if-revision",
                revision,
            ],
        );
    }
    assert_eq!(fs::read(workspace.0.join("transfer.png")).unwrap(), baked);
    assert!(!workspace.0.join("stale.png").exists());
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);
    assert!(sculpt(&["clear-detail-source", PROJECT, "--if-revision", "1"])["source"].is_null());
    workspace.workspace_fails(
        "sculpt",
        &[
            "bake",
            PROJECT,
            "missing.png",
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--map",
            "detail-normal",
            "--if-revision",
            "2",
        ],
    );
    assert!(!workspace.0.join("missing.png").exists());
    sculpt(&["undo", PROJECT, "--if-revision", "2"]);
    assert_eq!(
        sculpt(&["read-detail-source", PROJECT])["source"],
        source["source"]
    );
    sculpt(&["redo", PROJECT, "--if-revision", "3"]);
    assert!(sculpt(&["read-detail-source", PROJECT])["source"].is_null());
}

#[test]
fn docs_slide_jumps_preserve_stable_destinations_through_powerpoint_and_undo() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r##"[
            {"op":"add_slide","id":"entrance","title":"🌕 Entrance"},
            {"op":"add_slide","id":"hall","title":"Hall"},
            {"op":"add_slide","id":"gallery","title":"Gallery","hidden":true},
            {"op":"edit_slide_links","edit":{"action":"add-rectangle","slide":"entrance","id":"arrow","name":"Map","bounds":[80,250,180,70],"fill":"#385C7D"}}
        ]"##,
    ]);
    docs(&[
        "set-slide-link",
        PROJECT,
        "entrance",
        "title-jump",
        "--text",
        "title",
        "--start",
        "0",
        "--end",
        "2",
        "--destination-slide",
        "gallery",
        "--if-revision",
        "1",
    ]);
    docs(&[
        "set-slide-link",
        PROJECT,
        "entrance",
        "shape-jump",
        "--shape",
        "arrow",
        "--destination-slide",
        "entrance",
        "--if-revision",
        "2",
    ]);
    workspace.workspace_fails(
        "docs",
        &[
            "set-slide-link",
            PROJECT,
            "entrance",
            "shape-jump",
            "--shape",
            "arrow",
            "--url",
            "https://example.test",
            "--destination-slide",
            "gallery",
            "--if-revision",
            "3",
        ],
    );
    workspace.workspace_fails(
        "docs",
        &[
            "set-slide-link",
            PROJECT,
            "entrance",
            "shape-jump",
            "--shape",
            "arrow",
            "--destination-slide",
            "nonexistent",
            "--if-revision",
            "3",
        ],
    );
    docs(&[
        "duplicate-slide",
        PROJECT,
        "entrance",
        "copy",
        "--if-revision",
        "3",
    ]);
    docs(&["move-slide", PROJECT, "gallery", "1", "--if-revision", "4"]);
    let copy = docs(&["read-slide-links", PROJECT, "copy"]);
    assert_eq!(copy["links"][0]["slide_id"], "gallery");
    assert_eq!(copy["links"][1]["slide_id"], "entrance");
    assert_eq!(copy["destinations"][1]["hidden"], true);
    let subset = docs(&[
        "export-slides",
        PROJECT,
        "selected.pptx",
        "--slides",
        "3,1",
        "--if-revision",
        "5",
    ]);
    assert_eq!(subset["omitted_slide_links"], 2);
    docs(&["import", "selected.json", "selected.pptx"]);
    let selected = docs(&["read-slide-links", "selected.json", "slide-1"]);
    assert_eq!(selected["links"].as_array().unwrap().len(), 1);
    assert_eq!(selected["links"][0]["slide_id"], "slide-2");
    docs(&["export-slides", PROJECT, "full.pptx", "--if-revision", "5"]);
    docs(&["import", "full.json", "full.pptx"]);
    let full = docs(&["read-slide-links", "full.json", "slide-1"]);
    assert_eq!(full["links"][0]["slide_id"], "slide-2");
    assert_eq!(full["links"][0]["target"]["end"], 2);
    let saved = fs::read(workspace.0.join(PROJECT)).unwrap();
    workspace.workspace_fails(
        "docs",
        &["remove-slide", PROJECT, "gallery", "--if-revision", "4"],
    );
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), saved);
    let removed = docs(&["remove-slide", PROJECT, "gallery", "--if-revision", "5"]);
    assert_eq!(removed["removed_slide_links"], 2);
    assert_eq!(
        docs(&["read-slide-links", PROJECT, "copy"])["links"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    docs(&["undo", PROJECT, "--if-revision", "6"]);
    assert_eq!(
        docs(&["read-slide-links", PROJECT, "copy"])["links"],
        copy["links"]
    );
}

#[test]
fn docs_inline_list_validation_rejects_or_reports_writes_and_round_trips_xlsx() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    let fails = |args: &[&str]| workspace.workspace_fails("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r##"[
          {"op":"add_sheet","id":"orders","name":"Orders"},
          {"op":"set_range","sheet":"orders","start":"A1","values":[
            ["=2+3","Ready"],[null,"Old"],[null,"=B1"],[null,"'007"]
          ]},
          {"op":"format_range","sheet":"orders","range":"B2","bold":true,"fill":"#82CBB1"}
        ]"##,
    ]);
    docs(&[
        "set-list-validation",
        PROJECT,
        "orders",
        "B1:B6",
        "--values",
        r#"["Ready","Café","007","C & D"]"#,
        "--if-revision",
        "1",
    ]);
    let read = docs(&[
        "read-list-validation",
        PROJECT,
        "orders",
        "--if-revision",
        "2",
    ]);
    assert_eq!(read["invalid"], json!(["B2", "B3"]));
    assert_eq!(read["rules"][0]["policy"], "stop");
    for (input, expected) in [
        ("READY", true),
        (" Café", false),
        ("'007", true),
        ("007", false),
        ("=B1", false),
    ] {
        let check = docs(&[
            "check-list-validation",
            PROJECT,
            "orders",
            "B2",
            "--input",
            input,
            "--if-revision",
            "2",
        ]);
        assert_eq!(check["valid"], expected, "{input}");
    }
    let before = fs::read(workspace.0.join(PROJECT)).unwrap();
    fails(&["set-cell", PROJECT, "orders", "B1", "--input", "Blocked"]);
    fails(&[
        "set-range",
        PROJECT,
        "orders",
        "A1",
        "--values",
        r#"[[99,"Blocked"]]"#,
    ]);
    fails(&[
        "apply",
        PROJECT,
        r#"[
      {"op":"set_cell","sheet":"orders","cell":"A1","input":"99"},
      {"op":"set_cell","sheet":"orders","cell":"B1","input":"Blocked"}
    ]"#,
    ]);
    fails(&[
        "clear-list-validation",
        PROJECT,
        "orders",
        "B2",
        "--if-revision",
        "1",
    ]);
    assert_eq!(fs::read(workspace.0.join(PROJECT)).unwrap(), before);

    let warned = docs(&[
        "apply",
        PROJECT,
        r#"[
          {"op":"set_list_validation","sheet":"orders","range":"B4:B6","values":["Ready"],"policy":"warn","allow_blank":false},
          {"op":"set_range","sheet":"orders","start":"B4","values":[["Blocked"],["Ready"],[null]]}
        ]"#,
        "--if-revision",
        "2",
    ]);
    assert_eq!(
        warned["list_validation_issues"][0]["first_cells"],
        json!(["B2", "B3", "B4", "B6"])
    );
    let ruled = docs(&["read-list-validation", PROJECT, "orders"]);
    assert_eq!(ruled["rules"][0]["range"], "B1:B3");
    assert_eq!(ruled["rules"][1]["policy"], "warn");
    assert_eq!(ruled["rules"][1]["allow_blank"], false);

    docs(&[
        "clear-list-validation",
        PROJECT,
        "orders",
        "B2:B4",
        "--if-revision",
        "3",
    ]);
    let partial = docs(&["read-list-validation", PROJECT, "orders"]);
    assert_eq!(partial["rules"][0]["range"], "B1");
    assert_eq!(partial["rules"][1]["range"], "B5:B6");
    assert_eq!(partial["invalid"], json!(["B6"]));
    docs(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(
        docs(&["read-list-validation", PROJECT, "orders"])["rules"],
        ruled["rules"]
    );
    docs(&["export", PROJECT, "rules.xlsx", "--if-revision", "5"]);
    docs(&["import", "roundtrip.json", "rules.xlsx"]);
    let reopened = docs(&["read-list-validation", "roundtrip.json", "sheet-1"]);
    assert_eq!(reopened["rules"], ruled["rules"]);
    assert_eq!(reopened["invalid"], ruled["invalid"]);
    let cells = docs(&["read-range", "roundtrip.json", "sheet-1", "A1:B4"]);
    assert_eq!(cells["rows"][0][0]["input"], "=2+3");
    assert_eq!(cells["rows"][1][1]["value"], "Old");
    assert_eq!(cells["rows"][2][1]["input"], "=B1");
    assert_eq!(cells["rows"][3][1]["value"], "Blocked");
    assert_eq!(cells["styles"]["B2"]["bold"], true);
    assert_eq!(cells["styles"]["B2"]["fill"], "#82CBB1");
}

#[test]
fn photo_contact_sheet_plans_and_exports_saved_images_without_mutating() {
    let workspace = Workspace::new();
    let photo = |args: &[&str]| workspace.workspace_ok("photo", args);
    let fails = |args: &[&str]| workspace.workspace_fails("photo", args);
    photo(&["new", PROJECT, "--width", "16", "--height", "16"]);
    fs::write(
        workspace.0.join("Alder.png"),
        support::photo_png([70, 100, 140, 255]),
    )
    .unwrap();
    fs::write(
        workspace.0.join("Café.png"),
        support::photo_png([141, 73, 49, 255]),
    )
    .unwrap();
    photo(&[
        "add-photos",
        PROJECT,
        "alder",
        "Alder.png",
        "cafe",
        "Café.png",
    ]);
    photo(&[
        "develop",
        PROJECT,
        "cafe",
        "--exposure",
        "1",
        "--if-revision",
        "1",
    ]);
    photo(&[
        "apply",
        PROJECT,
        r#"[
      {"op":"set_photo","id":"cafe","flag":"reject"},
      {"op":"add_album","id":"shortlist","name":"Shortlist"},
      {"op":"include_photo","album":"shortlist","id":"alder"},
      {"op":"save_filter","id":"rejects","name":"Rejects","query":{"flag":"reject"}}
    ]"#,
    ]);
    let project = workspace.0.join(PROJECT);
    let before = fs::read(&project).unwrap();
    let options = [
        "--photos",
        "cafe,alder,cafe",
        "--columns",
        "2",
        "--rows",
        "1",
        "--paper",
        "letter",
        "--landscape",
        "--if-revision",
        "3",
    ];
    let preview = photo(&[&["preview-contact-sheet", PROJECT][..], &options].concat());
    assert_eq!(preview["revision"], 3);
    assert_eq!(preview["width"], 792.0);
    assert_eq!(preview["height"], 612.0);
    assert_eq!(preview["pixel_width"], 1584);
    assert_eq!(preview["dpi"], 144);
    assert_eq!(preview["pages"].as_array().unwrap().len(), 2);
    assert_eq!(preview["pages"][0]["pictures"][0]["caption"], "Café.png");
    assert_eq!(preview["pages"][0]["pictures"][1]["id"], "alder");
    assert_eq!(preview["pages"][1]["pictures"][0]["id"], "cafe");
    photo(
        &[
            &["preview-contact-sheet", PROJECT, "page.png", "--page", "2"][..],
            &options,
        ]
        .concat(),
    );
    photo(
        &[
            &["export-contact-sheet", PROJECT, "sheet.pdf"][..],
            &options,
        ]
        .concat(),
    );
    let png = fs::read(workspace.0.join("page.png")).unwrap();
    let pdf = fs::read(workspace.0.join("sheet.pdf")).unwrap();
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert!(pdf.starts_with(b"%PDF-1.7"));
    assert!(
        pdf.windows(b"/Count 2".len())
            .any(|part| part == b"/Count 2")
    );
    assert_eq!(
        photo(&["preview-contact-sheet", PROJECT, "--album", "shortlist"])["pages"][0]["pictures"]
            [0]["id"],
        "alder"
    );
    assert_eq!(
        photo(&["preview-contact-sheet", PROJECT, "--filter", "rejects"])["pages"][0]["pictures"]
            [0]["id"],
        "cafe"
    );
    for args in [
        &["preview-contact-sheet", PROJECT, "--photos", "unknown"][..],
        &[
            "preview-contact-sheet",
            PROJECT,
            "--album",
            "shortlist",
            "--filter",
            "rejects",
        ],
        &["preview-contact-sheet", PROJECT, "--columns", "9"],
        &[
            "preview-contact-sheet",
            PROJECT,
            "invalid.png",
            "--page",
            "5",
        ],
        &["preview-contact-sheet", PROJECT, "page.png"],
        &["export-contact-sheet", PROJECT, "sheet.pdf"],
        &[
            "export-contact-sheet",
            PROJECT,
            "stale.pdf",
            "--if-revision",
            "2",
        ],
    ] {
        fails(args);
    }
    assert!(!workspace.0.join("stale.pdf").exists());
    assert!(!workspace.0.join("invalid.png").exists());
    assert_eq!(fs::read(workspace.0.join("sheet.pdf")).unwrap(), pdf);
    assert_eq!(fs::read(workspace.0.join("page.png")).unwrap(), png);
    assert_eq!(fs::read(&project).unwrap(), before);
}

#[test]
fn docs_highlight_rules_round_trip_priority_and_direct_styles() {
    let workspace = Workspace::new();
    let docs = |args: &[&str]| workspace.workspace_ok("docs", args);
    docs(&["new", PROJECT]);
    docs(&[
        "apply",
        PROJECT,
        r##"[
          {"op":"add_sheet","id":"sales","name":"Sales"},
          {"op":"set_range","sheet":"sales","start":"A1","values":[[2],[5],["=A2+1"]]},
          {"op":"format_range","sheet":"sales","range":"A3","bold":true,"fill":"#00BB00"}
        ]"##,
    ]);
    let file = workspace.0.join(PROJECT);
    let before = fs::read(&file).unwrap();
    workspace.workspace_fails(
        "docs",
        &[
            "add-highlight-rule",
            PROJECT,
            "sales",
            "A1:A3",
            "--comparison",
            "between",
            "--threshold",
            "1",
        ],
    );
    assert_eq!(fs::read(&file).unwrap(), before);
    docs(&[
        "add-highlight-rule",
        PROJECT,
        "sales",
        "A2:A4",
        "--comparison",
        "greater_than",
        "--threshold",
        "5",
        "--if-revision",
        "1",
    ]);
    docs(&[
        "add-highlight-rule",
        PROJECT,
        "sales",
        "A2:A4",
        "--comparison",
        "equal",
        "--threshold",
        "0",
        "--color",
        "#2563EB",
        "--if-revision",
        "2",
    ]);
    let rules = docs(&[
        "read-highlight-rules",
        PROJECT,
        "sales",
        "--if-revision",
        "3",
    ])["rules"]
        .clone();
    assert_eq!(rules[0]["rule"]["comparison"], "equal");
    let view = docs(&["read-range", PROJECT, "sales", "A1:A4"]);
    assert_eq!(view["rows"][2][0]["input"], "=A2+1");
    assert_eq!(view["rows"][3][0], Value::Null);
    assert_eq!(view["styles"]["A3"], json!({"fill":"#00BB00","bold":true}));
    assert_eq!(
        view["highlights"],
        json!({
            "A3":{"fill":"#FFC7CE","color":"#9C0006"},"A4":{"color":"#2563EB"}
        })
    );
    docs(&["export", PROJECT, "rules.xlsx"]);
    docs(&["import", "reopened.json", "rules.xlsx"]);
    let reopened = docs(&["read-range", "reopened.json", "sheet-1", "A1:A4"]);
    assert_eq!(reopened["styles"], view["styles"]);
    assert_eq!(reopened["highlights"], view["highlights"]);
    assert_eq!(reopened["rows"], view["rows"]);
    assert_eq!(
        docs(&["read-highlight-rules", "reopened.json", "sheet-1"])["rules"],
        rules
    );
    docs(&[
        "clear-highlight-rules",
        PROJECT,
        "sales",
        "A3",
        "--if-revision",
        "3",
    ]);
    assert!(
        docs(&["read-range", PROJECT, "sales", "A1:A4"])
            .get("highlights")
            .is_none()
    );
    docs(&["undo", PROJECT, "--if-revision", "4"]);
    assert_eq!(
        docs(&["read-range", PROJECT, "sales", "A1:A4"])["highlights"],
        view["highlights"]
    );
}

#[test]
fn named_versions_are_discoverable_in_every_workspace_and_guard_mutations() {
    let workspace = Workspace::new();
    workspace.ok(&["new", PROJECT, "--width", "24", "--height", "16"]);
    for name in [
        "draw", "canvas", "photo", "video", "audio", "docs", "sculpt",
    ] {
        let info = workspace.workspace_ok(name, &["describe", "create-version"]);
        assert_eq!(info["verb"], "create-version");
        assert_eq!(
            workspace.workspace_ok(name, &["list-versions", PROJECT])["versions"],
            json!([])
        );
    }
    workspace.workspace_fails("photo", &["create-version", PROJECT, "proof", "Proof"]);
    let created = workspace.workspace_ok(
        "docs",
        &[
            "create-version",
            PROJECT,
            "proof",
            "Proof",
            "--if-revision",
            "0",
        ],
    );
    assert_eq!(created["revision"], 1);
    assert_eq!(
        workspace.workspace_ok("sculpt", &["list-versions", PROJECT, "--if-revision", "1"])["versions"]
            [0]["id"],
        "proof"
    );
    workspace.workspace_fails(
        "canvas",
        &["delete-version", PROJECT, "proof", "--if-revision", "1"],
    );
    workspace.workspace_fails(
        "audio",
        &[
            "replace-version",
            PROJECT,
            "proof",
            "--confirm",
            "--if-revision",
            "0",
        ],
    );
    let removed = workspace.workspace_ok(
        "video",
        &[
            "delete-version",
            PROJECT,
            "proof",
            "--confirm",
            "--if-revision",
            "1",
        ],
    );
    assert_eq!(removed["revision"], 2);
    assert_eq!(
        workspace.ok(&["list-versions", PROJECT])["versions"],
        json!([])
    );
}
