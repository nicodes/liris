mod support;

use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{Shutdown, TcpStream},
    path::PathBuf,
    process::{self, Child, Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const IO_TIMEOUT: Duration = Duration::from_secs(5);

#[test]
fn studio_shortcuts_share_host_revision_with_cli_and_reset_only_bindings() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let prefs = workspace.0.join("test-preferences.json");
    // A version-1 profile from before shortcut overrides remains readable.
    fs::write(
        &prefs,
        br#"{"version":1,"revision":7,"settings":{"startup_workspace":"video","motion":"reduce"}}"#,
    )
    .unwrap();
    let original = fs::read(&prefs).unwrap();
    let cli = |args: &[&str]| {
        workspace
            .liris()
            .arg("preferences")
            .args(args)
            .output()
            .unwrap()
    };
    let read = |args: &[&str]| {
        let result = cli(args);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let key = |profile: &Value, id: &str| {
        profile["bindings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()["key"]
            .clone()
    };
    let before = read(&["show", "shortcuts", "--if-revision", "7"]);
    assert_eq!(key(&before, "draw.pen"), "p");
    assert_eq!(key(&before, "video.forward"), "ArrowRight");
    assert_eq!(fs::read(&prefs).unwrap(), original);
    for (id, shortcut, revision, error) in [
        ("draw.pen", "r", "7", "conflicts"),
        ("draw.pen", "Control+w", "7", "Browser modifier"),
        ("draw.pen", "F5", "7", "Browser modifier"),
        ("draw.pen", "g", "7", "reserved"),
        ("draw.pen", "ArrowLeft", "7", "Video seeks"),
        ("missing", "q", "7", "Unknown Studio shortcut"),
        ("draw.pen", "q", "6", "revision"),
    ] {
        let output = cli(&[
            "set",
            "shortcuts",
            "--id",
            id,
            "--key",
            shortcut,
            "--if-revision",
            revision,
        ]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(error));
        assert_eq!(fs::read(&prefs).unwrap(), original);
    }
    let set = read(&[
        "set",
        "shortcuts",
        "--id",
        "draw.pen",
        "--key",
        "Q",
        "--if-revision",
        "7",
    ]);
    assert_eq!(set["revision"], 8);
    assert_eq!(key(&set, "draw.pen"), "q");
    let same = read(&[
        "set",
        "shortcuts",
        "--id",
        "draw.pen",
        "--key",
        "q",
        "--if-revision",
        "8",
    ]);
    assert_eq!(same["revision"], 8);

    let studio = workspace.serve(&["main.json"]);
    assert_eq!(studio.get("/preferences-shortcuts").json(), set);
    let change = json!({"action":"set","id":"video.forward","key":"q"});
    studio
        .post(
            "/preferences-shortcuts",
            json!({"revision":7,"changes":change}),
        )
        .assert_status(409);
    let assigned = studio.post(
        "/preferences-shortcuts",
        json!({"revision":8,"changes":change}),
    );
    assigned.assert_status(200);
    assert_eq!(key(&assigned.json(), "video.forward"), "q");
    assert_eq!(assigned.json()["revision"], 9);
    studio
        .post(
            "/preferences-shortcuts",
            json!({"revision":9,"changes":{
                "action":"set","id":"timeline.onion-skin","key":"q",
            }}),
        )
        .assert_status(422);
    assert_eq!(read(&["show", "shortcuts"])["revision"], 9);

    let single = read(&[
        "reset",
        "shortcuts",
        "--id",
        "draw.pen",
        "--if-revision",
        "9",
    ]);
    assert_eq!(key(&single, "draw.pen"), "p");
    assert_eq!(key(&single, "video.forward"), "q");
    let reset = studio.post(
        "/preferences-shortcuts",
        json!({"revision":10,"reset":true}),
    );
    reset.assert_status(200);
    assert_eq!(reset.json()["revision"], 11);
    assert_eq!(key(&reset.json(), "video.forward"), "ArrowRight");
    let host = read(&["show", "host"]);
    assert_eq!(
        host["settings"],
        json!({"startup_workspace":"video","motion":"reduce"})
    );
    assert_eq!(host["revision"], 11);
    assert_eq!(workspace.draw(&["inspect", "main.json"])["revision"], 0);
}

#[test]
fn studio_sculpt_geometry_previews_guarded_typed_edits_and_rejects_malformed_graphs() {
    let workspace = Workspace::new();
    workspace.new_project("vase.json");
    let studio = workspace.serve(&["vase.json"]);
    let request = |operation: &str, revision: u64, body: Value| {
        studio.post(
            &format!("/sculpt-geometry?revision={revision}"),
            json!({"action":operation,"edit":body}),
        )
    };
    let state = studio.post(
        "/sculpt-geometry?revision=0",
        json!({"action":"read","object":null}),
    );
    state.assert_status(200);
    let graph = state.json()["template"].clone();
    let create = json!({"action":"create","id":"vase","name":"Fluted vase","graph":graph});
    let original = fs::read(workspace.0.join("vase.json")).unwrap();
    request("preview", 1, create.clone()).assert_status(409);
    let preview = request("preview", 0, create.clone());
    preview.assert_status(200);
    assert!(preview.json()["png"].as_str().unwrap().starts_with("iVBOR"));
    assert_eq!(fs::read(workspace.0.join("vase.json")).unwrap(), original);
    let mut wrong = create.clone();
    wrong["graph"]["nodes"][1]["effect"]["profile"] = json!("vase");
    let cycle = request("apply", 0, wrong);
    cycle.assert_status(422);
    assert!(cycle.json()["error"].as_str().unwrap().contains("cycle"));
    assert_eq!(fs::read(workspace.0.join("vase.json")).unwrap(), original);
    let applied = request("apply", 0, create);
    applied.assert_status(200);
    assert_eq!(applied.json()["revision"], 1);
    assert_eq!(
        applied.json()["geometry"]["asset"],
        preview.json()["geometry"]["asset"]
    );
    let result = studio.post(
        "/sculpt-geometry?revision=1",
        json!({"action":"read","object":"vase"}),
    );
    result.assert_status(200);
    assert_eq!(result.json()["geometry"], applied.json()["geometry"]);
}

#[test]
fn studio_sculpt_rig_guards_preview_and_saved_joint_binding() {
    let workspace = Workspace::new();
    fs::write(
        workspace.0.join("arm.obj"),
        "v 0 0 0\nv 0.2 0 0\nv 0 2 0\nf 1 2 3\n",
    )
    .unwrap();
    let output = workspace
        .liris()
        .args(["sculpt", "import", "rig.json", "arm.obj"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let studio = workspace.serve(&["rig.json"]);
    let get = studio.post(
        "/sculpt-rig?revision=0",
        json!({"action":"read","object":"object"}),
    );
    get.assert_status(200);
    let asset = get.json()["rig"]["asset"].clone();
    let build = json!({"object":"object","expected_asset":asset,"operations":[
        {"action":"set_bone","bone":{"id":"root","name":"Root","length":1}},
        {"action":"bind","automatic":{"kind":"root","bone":"root"}}
    ]});
    let before = fs::read(workspace.0.join("rig.json")).unwrap();
    studio
        .post(
            "/sculpt-rig?revision=9",
            json!({"action":"preview","edit":build}),
        )
        .assert_status(409);
    let preview = studio.post(
        "/sculpt-rig?revision=0",
        json!({"action":"preview","edit":build}),
    );
    preview.assert_status(200);
    assert!(preview.json()["png"].as_str().unwrap().starts_with("iVBOR"));
    assert_eq!(fs::read(workspace.0.join("rig.json")).unwrap(), before);
    let saved = studio.post(
        "/sculpt-rig?revision=0",
        json!({"action":"apply","edit":build}),
    );
    saved.assert_status(200);
    assert_eq!(saved.json()["revision"], 1);
    assert_eq!(
        saved.json()["rig"]["joints"],
        preview.json()["rig"]["joints"]
    );
    studio
        .post(
            "/sculpt-rig?revision=1",
            json!({"action":"read","object":"object","vertices":[0]}),
        )
        .assert_status(200);
    let key = |frame, translation| {
        json!({"action":"set_bone_key","object":"object","bone":"root",
        "key":{"frame":frame,"pose":{"translation":translation,"rotation_xyzw":[0,0,0,1],"scale":[1,1,1]}}})
    };
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"set_timeline","fps":"30000/1001","frames":5},
        {"op":"sculpt_animation","edit":{"operations":[key(0,[0,0,0]),key(4,[0,2,0])]}}]}),
        )
        .assert_status(200);
    let sampled = studio.get("/sculpt-animation?revision=2&frame=2");
    sampled.assert_status(200);
    assert_eq!(
        sampled.json()["rigs"]["object"]["joints"][0]["posed_head"],
        json!([0.0, 1.0, 0.0])
    );
}

#[test]
fn studio_episode_package_requires_saved_revision_and_registered_thumbnail() {
    let workspace = Workspace::new();
    workspace.new_project("delivery.json");
    let studio = workspace.serve(&["delivery.json"]);
    let body = json!({"action":"inspect","id":"render","folder":"Review","thumbnail":null});
    studio
        .post("/episode-package", body.clone())
        .assert_status(400);
    studio
        .post("/episode-package?revision=9", body.clone())
        .assert_status(409);
    let mut outside = body;
    outside["thumbnail"] = json!({"project":"../outside.json","revision":0});
    studio
        .post("/episode-package?revision=0", outside)
        .assert_status(404);
    assert!(!workspace.0.join("Review").exists());
}

#[test]
fn studio_episode_product_insert_uses_a_library_project_at_its_saved_revision() {
    let workspace = Workspace::new();
    workspace.new_project("delivery.json");
    support::transcript::recording(&workspace.0.join("delivery.json"));
    let studio = workspace.serve(&["delivery.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":24,"frames":96}]}),
        )
        .assert_status(200);
    let proposal = json!({"brief":{"audience":"Viewers","target_duration_us":2_000_000},"clips":[
        {"id":"shot","source":{"recording":"take","start_us":0,"end_us":2_000_000},"reason":"Product detail"}
    ]});
    for (revision, edit) in [
        (1, json!({"action":"save","proposal":proposal})),
        (
            2,
            json!({"action":"decide","id":"shot","decision":"accepted"}),
        ),
        (3, json!({"action":"apply"})),
    ] {
        studio
            .post(
                &format!("/episode?revision={revision}"),
                json!({"action":"edit","edit":edit}),
            )
            .assert_status(200);
    }
    let id = "12345678123441238123000000000042";
    let source = studio.library.join(id);
    fs::create_dir(&source).unwrap();
    fs::write(source.join("title"), "Sculpt sample").unwrap();
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    let invoke = |args: &[&str]| {
        let output = workspace.liris().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let source_project = source.join("project.json");
    invoke(&[
        "sculpt",
        "import",
        source_project.to_str().unwrap(),
        "mesh.obj",
    ]);
    invoke(&[
        "sculpt",
        "add-camera",
        source_project.to_str().unwrap(),
        "Portrait",
        "--projection",
        "perspective",
        "--if-revision",
        "0",
    ]);
    let render = json!({"source_label":"Sculpt sample","camera":"Portrait","width":128,"height":96,"view":"shaded"});
    let preview = json!({"source_project":id,"source_revision":1,"operation":{"action":"preview","render":render}});
    studio
        .post("/product-insert?revision=3", preview.clone())
        .assert_status(409);
    let mut outside = preview.clone();
    outside["source_project"] = json!("../outside");
    studio
        .post("/product-insert?revision=4", outside)
        .assert_status(404);
    let response = studio.post("/product-insert?revision=4", preview);
    response.assert_status(200);
    let result = response.json();
    assert_eq!(result["insert"]["projection"], "perspective");
    assert!(
        !result
            .to_string()
            .contains(source_project.to_str().unwrap())
    );
    let placed=studio.post("/product-insert?revision=4",json!({"source_project":id,"source_revision":1,
        "operation":{"action":"place","render":render,"approval":result["approval"],"placement":{"id":"model","anchor":{"kind":"output","start_frame":2,"end_frame":16}}}}));
    placed.assert_status(200);
    assert_eq!(placed.json()["insert"]["asset"], result["insert"]["asset"]);
    assert_eq!(
        studio.get("/state").json()["episode"]["graphics"][0]["spec"]["id"],
        "model"
    );
}

#[test]
fn studio_episode_publication_exposes_guarded_captions_and_public_copy() {
    let workspace = Workspace::new();
    workspace.new_project("delivery.json");
    let data = support::transcript::recording(&workspace.0.join("delivery.json"));
    let studio = workspace.serve(&["delivery.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":24,"frames":96}]}),
        )
        .assert_status(200);
    studio
        .post(
            "/transcripts?revision=1",
            json!({"action":"import","id":"take","data":data}),
        )
        .assert_status(200);
    let proposal = json!({"brief":{"audience":"private planning","target_duration_us":2_000_000},"clips":[
        {"id":"approved","source":{"recording":"take","start_us":0,"end_us":2_000_000},"reason":"private reason"}
    ]});
    for (revision, edit) in [
        (2, json!({"action":"save","proposal":proposal})),
        (
            3,
            json!({"action":"decide","id":"approved","decision":"accepted"}),
        ),
        (4, json!({"action":"apply"})),
    ] {
        studio
            .post(
                &format!("/episode?revision={revision}"),
                json!({"action":"edit","edit":edit}),
            )
            .assert_status(200);
    }
    let info = studio.post("/episode-publication?revision=5", json!({"action":"read"}));
    info.assert_status(200);
    assert_eq!(
        info.json()["publication"]["cues"][0]["text"],
        "Test the microphone"
    );
    let edited = json!({"action":"edit","edit":{"action":"metadata","field":"title","text":"Set the microphone"}});
    studio
        .post("/episode-publication?revision=4", edited.clone())
        .assert_status(409);
    studio
        .post("/episode-publication?revision=5", edited)
        .assert_status(200);
    let result = studio.post(
        "/episode-publication?revision=6",
        json!({"action":"metadata_file"}),
    );
    result.assert_status(200);
    assert_eq!(
        result.json()["metadata"]["copy"]["title"],
        "Set the microphone"
    );
    assert!(!result.json().to_string().contains("private"));
    let sidecar = studio.post(
        "/episode-publication?revision=6",
        json!({"action":"caption_file","format":"vtt"}),
    );
    sidecar.assert_status(200);
    assert!(
        sidecar.json()["text"]
            .as_str()
            .unwrap()
            .starts_with("WEBVTT\n")
    );
}

#[test]
fn studio_episode_speech_reviews_and_corrects_source_words_at_a_guarded_revision() {
    let workspace = Workspace::new();
    workspace.new_project("speech.json");
    let path = workspace.0.join("speech.json");
    let data = support::transcript::recording(&path);
    let studio = workspace.serve(&["speech.json"]);
    studio
        .post(
            "/transcripts?revision=0",
            json!({"action":"import","id":"take","data":data}),
        )
        .assert_status(200);
    let body = json!({"action":"search","search":{"phrase":"test the microphone"}});
    let found = studio.post("/speech?revision=1", body);
    found.assert_status(200);
    let proposal = &found.json()["results"]["matches"][0];
    assert_eq!(proposal["source"]["start_us"], 250_000);
    let segment = studio.post(
        "/speech?revision=1",
        json!({"action":"search","search":{"phrase":"begin the interview"}}),
    );
    segment.assert_status(200);
    assert_eq!(segment.json()["results"]["matches"][0]["segment"], 2);
    let correction =
        json!({"action":"correct","correction":{"recording":"take","word":1,"text":"Check"}});
    studio
        .post("/speech?revision=0", correction.clone())
        .assert_status(409);
    studio
        .post("/speech?revision=1", correction)
        .assert_status(200);
    let preview = studio.post("/speech?revision=2",json!({"action":"preview","preview":{"selection":{"recording":"take","first_word":1,"last_word":2}}}));
    preview.assert_status(200);
    assert_eq!(preview.json()["proof"]["text"], "Check the microphone");
    assert_eq!(preview.json()["proof"]["source"], proposal["source"]);
}

#[test]
fn studio_recording_transcript_shares_preview_import_and_revisions_with_the_cli() {
    let workspace = Workspace::new();
    workspace.new_project("take.json");
    let path = workspace.0.join("take.json");
    let input = support::transcript::recording(&path);
    let studio = workspace.serve(&["take.json"]);
    let before = fs::read(&path).unwrap();
    let preview = studio.post(
        "/transcripts?revision=0",
        json!({"action":"preview","id":"take","data":input}),
    );
    preview.assert_status(200);
    assert_eq!(
        preview.json()["transcript"]["segments"][0]["words"][0]["id"],
        1
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    studio
        .post(
            "/transcripts?revision=1",
            json!({"action":"import","id":"take","data":input}),
        )
        .assert_status(409);
    assert_eq!(fs::read(&path).unwrap(), before);
    studio
        .post(
            "/transcripts?revision=0",
            json!({"action":"import","id":"take","data":input}),
        )
        .assert_status(200);
    let read = studio.post(
        "/transcripts?revision=1",
        json!({"action":"read","id":"take"}),
    );
    read.assert_status(200);
    assert_eq!(
        read.json()["speakers"],
        json!([{"speaker":"Host","display_name":"Host","segments":1,"words":2}])
    );
    let cli = workspace
        .liris()
        .args(["video", "read-transcript", "take.json", "take"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(
        read.json(),
        serde_json::from_slice::<Value>(&cli.stdout).unwrap()
    );
    studio
        .post(
            "/transcripts?revision=0",
            json!({"action":"remove","id":"take"}),
        )
        .assert_status(409);
    studio
        .post(
            "/transcripts?revision=1",
            json!({"action":"remove","id":"take"}),
        )
        .assert_status(200);
    studio
        .post(
            "/transcripts?revision=2",
            json!({"action":"read","id":"take"}),
        )
        .assert_status(422);
}

struct Workspace(PathBuf);
struct Running(Child);

struct Studio {
    _running: Running,
    project: PathBuf,
    library: PathBuf,
    authority: String,
}

struct Reply {
    status: u16,
    headers: String,
    body: Vec<u8>,
}

impl Workspace {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let folder = std::env::temp_dir().join(format!("liris-studio-{}-{id}", process::id()));
            match fs::create_dir(&folder) {
                Ok(()) => return Self(folder),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create {}: {error}", folder.display()),
            }
        }
    }

    fn liris(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_liris"));
        command.current_dir(&self.0).env(
            "LIRIS_PREFERENCES_FILE",
            self.0.join("test-preferences.json"),
        );
        command
    }

    fn draw(&self, args: &[&str]) -> Value {
        let output = self.liris().arg("draw").args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn new_project(&self, path: &str) {
        self.draw(&["new", path, "--width", "64", "--height", "32"]);
    }

    fn serve(&self, args: &[&str]) -> Studio {
        let mut running = Running(
            self.liris()
                .arg("studio")
                .args(args)
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        let stdout = running.0.stdout.take().unwrap();
        let (sender, receiver) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut line = String::new();
            BufReader::new(stdout).read_line(&mut line).unwrap();
            sender.send(line).unwrap();
        });
        let line = receiver
            .recv_timeout(IO_TIMEOUT)
            .expect("read Studio startup record");
        reader.join().unwrap();
        let startup: Value = serde_json::from_str(&line).expect("parse Studio startup record");
        let url = startup["url"].as_str().unwrap();
        let authority = url
            .strip_prefix("http://")
            .unwrap()
            .strip_suffix('/')
            .unwrap()
            .to_owned();
        assert!(authority.starts_with("127.0.0.1:"));
        assert_ne!(authority, "127.0.0.1:0");
        Studio {
            _running: running,
            project: startup["project"].as_str().unwrap().into(),
            library: startup["library"].as_str().unwrap().into(),
            authority,
        }
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Studio {
    fn raw(&self, head: &str, body: &[u8]) -> Reply {
        self.raw_with_read_timeout(head, body, IO_TIMEOUT)
    }

    fn raw_with_read_timeout(&self, head: &str, body: &[u8], read_timeout: Duration) -> Reply {
        let mut stream = TcpStream::connect(&self.authority).unwrap();
        stream.set_read_timeout(Some(read_timeout)).unwrap();
        stream.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body).unwrap();
        Reply::read(BufReader::new(stream)).unwrap_or_else(|error| {
            let request = head.lines().next().unwrap_or("unknown request");
            panic!("read Studio response for {request}: {error}")
        })
    }

    fn get(&self, path: &str) -> Reply {
        self.raw(
            &format!("GET {path} HTTP/1.1\r\nHost: {}\r\n\r\n", self.authority),
            b"",
        )
    }

    fn post_png(&self, path: &str, filename: &str, body: &[u8]) -> Reply {
        self.raw(
            &format!(
                "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: image/png\r\nX-Liris-Filename: {filename}\r\nContent-Length: {1}\r\n\r\n",
                self.authority, body.len(),
            ),
            body,
        )
    }

    fn post_wav(&self, path: &str, filename: &str, body: &[u8]) -> Reply {
        self.raw(
            &format!(
                "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: audio/wav\r\nX-Liris-Filename: {filename}\r\nContent-Length: {1}\r\n\r\n",
                self.authority, body.len(),
            ),
            body,
        )
    }

    fn post(&self, path: &str, body: Value) -> Reply {
        self.post_with_read_timeout(path, body, IO_TIMEOUT)
    }

    fn post_with_read_timeout(&self, path: &str, body: Value, read_timeout: Duration) -> Reply {
        let data = serde_json::to_vec(&body).unwrap();
        self.raw_with_read_timeout(
            &format!(
                "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/json\r\nContent-Length: {1}\r\n\r\n",
                self.authority, data.len(),
            ),
            &data,
            read_timeout,
        )
    }
}

impl Reply {
    fn read(mut reader: impl BufRead) -> io::Result<Self> {
        let invalid = |message| io::Error::new(io::ErrorKind::InvalidData, message);
        let mut headers = String::new();
        let mut line = String::new();
        loop {
            if reader.read_line(&mut line)? == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "incomplete HTTP headers",
                ));
            }
            if line == "\r\n" {
                break;
            }
            if !line.ends_with("\r\n") {
                return Err(invalid("missing CRLF in HTTP headers"));
            }
            headers.push_str(&line);
            line.clear();
        }
        let mut lines = headers.lines();
        let status = lines
            .next()
            .and_then(|line| line.split_ascii_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .ok_or_else(|| invalid("invalid HTTP status line"))?;
        let mut length = None;
        for line in lines {
            let (name, value) = line
                .split_once(':')
                .ok_or_else(|| invalid("invalid HTTP header"))?;
            if name.eq_ignore_ascii_case("transfer-encoding") {
                return Err(invalid("unexpected HTTP Transfer-Encoding from Studio"));
            }
            if name.eq_ignore_ascii_case("content-length") {
                if length.is_some() {
                    return Err(invalid("duplicate HTTP Content-Length"));
                }
                length = Some(
                    value
                        .trim()
                        .parse::<u64>()
                        .map_err(|_| invalid("invalid HTTP Content-Length"))?,
                );
            }
        }
        let length = match status {
            204 | 304 => 0,
            _ => length.ok_or_else(|| invalid("missing HTTP Content-Length"))?,
        };
        // Early rejection can leave bytes unread on the server, causing a TCP
        // reset after the response. Content-Length marks the message boundary.
        let mut body = Vec::new();
        reader.take(length).read_to_end(&mut body)?;
        if body.len() as u64 != length {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "incomplete HTTP body",
            ));
        }
        headers.truncate(headers.len() - 2);
        Ok(Self {
            status,
            headers,
            body,
        })
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|error| {
            panic!("{error}: {}", String::from_utf8_lossy(&self.body));
        })
    }

    fn assert_status(&self, expected: u16) {
        assert_eq!(
            self.status,
            expected,
            "{}",
            String::from_utf8_lossy(&self.body)
        );
    }

    fn text(&self) -> &str {
        std::str::from_utf8(&self.body).unwrap()
    }
}

fn desktop_frame(
    running: &mut Running,
    method: &str,
    target: &str,
    origin: &str,
    body: Option<Value>,
) -> (u64, Vec<u8>) {
    let header = serde_json::to_vec(&json!({
        "method":method,"target":target,
        "headers":[["origin",origin],["content-type","application/json"]]
    }))
    .unwrap();
    let body = body
        .map(|data| serde_json::to_vec(&data).unwrap())
        .unwrap_or_default();
    let input = running.0.stdin.as_mut().unwrap();
    for data in [
        &(header.len() as u32).to_be_bytes()[..],
        &(body.len() as u32).to_be_bytes()[..],
        &header,
        &body,
    ] {
        input.write_all(data).unwrap();
    }
    input.flush().unwrap();
    let stdout = running.0.stdout.as_mut().unwrap();
    let mut prefix = [0; 8];
    stdout.read_exact(&mut prefix).unwrap();
    let mut reply = vec![0; u32::from_be_bytes(prefix[..4].try_into().unwrap()) as usize];
    let mut bytes = vec![0; u32::from_be_bytes(prefix[4..].try_into().unwrap()) as usize];
    stdout.read_exact(&mut reply).unwrap();
    stdout.read_exact(&mut bytes).unwrap();
    let reply: Value = serde_json::from_slice(&reply).unwrap();
    (reply["status"].as_u64().unwrap(), bytes)
}

#[test]
fn studio_desktop_frames_share_project_revisions_and_export() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let mut running = Running(
        workspace
            .liris()
            .args(["studio", "--stdio", "main.json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut exchange = |method: &str, target: &str, origin: &str, body: Option<Value>| {
        desktop_frame(&mut running, method, target, origin, body)
    };
    let origin = "liris-studio://editor";
    assert_eq!(exchange("GET", "//external.test/app", origin, None).0, 400);
    assert_eq!(
        exchange(
            "POST",
            "/undo",
            "https://external.test",
            Some(json!({"revision":0}))
        )
        .0,
        403
    );
    let (_, original) = exchange("GET", "/state", origin, None);
    assert_eq!(
        serde_json::from_slice::<Value>(&original).unwrap()["revision"],
        0
    );
    workspace.draw(&[
        "create",
        "main.json",
        "rectangle",
        "original",
        "--x",
        "5",
        "--y",
        "6",
        "--width",
        "10",
        "--height",
        "8",
    ]);
    assert_eq!(
        exchange("POST", "/undo", origin, Some(json!({"revision":0}))).0,
        409
    );
    assert_eq!(
        exchange("POST", "/undo", origin, Some(json!({"revision":1}))).0,
        200
    );
    assert_eq!(
        exchange("POST", "/redo", origin, Some(json!({"revision":2}))).0,
        200
    );
    let (status, svg) = exchange("GET", "/export.svg?revision=3", origin, None);
    assert_eq!(status, 200);
    let cli = workspace
        .liris()
        .args([
            "draw",
            "export",
            "main.json",
            "expected.svg",
            "--if-revision",
            "3",
        ])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(svg, fs::read(workspace.0.join("expected.svg")).unwrap());
    drop(running.0.stdin.take());
    assert!(running.0.wait().unwrap().success());
}

#[test]
fn studio_sculpt_drafting_shares_atomic_constraints_with_the_cli() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    assert!(studio.get("/state").json().get("sketch").is_none());
    studio.get("/cad.js").assert_status(200);
    studio.get("/sketch.svg?revision=0").assert_status(422);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"edit_sketch","edit":{"action":"init","unit":"cm"}},
        {"op":"edit_sketch","edit":{"action":"add_dimension","id":"span","value":8}},
        {"op":"edit_sketch","edit":{"action":"add_entity","id":"beam","layer":"drawing",
            "geometry":{"kind":"line","from":[0,0],"to":[{"dimension":"span"},0]}}},
        {"op":"edit_sketch","edit":{"action":"add_layer","id":"bores","name":"Install & mounts"}},
        {"op":"edit_sketch","edit":{"action":"add_entity","id":"bore","layer":"bores",
            "geometry":{"kind":"circle","center":{"entity":"beam","feature":"end","offset":[-0.8,0.8]},"radius":0.3}}}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    assert_eq!(
        before["sketch"]["resolved"][1]["geometry"]["center"],
        json!([72.0, 8.0])
    );
    let change =
        json!({"op":"edit_sketch","edit":{"action":"set_dimension","id":"span","value":9.6}});
    studio
        .post("/apply", json!({"revision":0,"changes":[change]}))
        .assert_status(409);
    assert_eq!(studio.get("/state").json(), before);
    studio
        .post("/apply", json!({"revision":1,"changes":[change]}))
        .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(
        state["sketch"]["resolved"][1]["geometry"]["center"],
        json!([88.0, 8.0])
    );
    studio.get("/sketch.svg?revision=1").assert_status(409);
    studio.get("/sketch.svg").assert_status(400);
    let output = studio.get("/sketch.svg?revision=2");
    output.assert_status(200);
    assert!(output.headers.contains("filename=\"main-sketch.svg\""));
    let cli = workspace
        .liris()
        .args([
            "sculpt",
            "export-sketch",
            "main.json",
            "-",
            "--if-revision",
            "2",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(output.body, cli.stdout);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["sketch"], before["sketch"]);
}

#[test]
fn response_reader_requires_complete_http_framing_before_reset() {
    struct Reset;
    impl Read for Reset {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::ConnectionReset.into())
        }
    }

    let read = |bytes: &[u8]| Reply::read(BufReader::new(bytes.chain(Reset)));
    let complete = read(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 3\r\n\r\nbad").unwrap();
    assert_eq!(complete.status, 400);
    assert_eq!(complete.body, b"bad");
    assert_eq!(
        read(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 4\r\n\r\nbad")
            .err()
            .unwrap()
            .kind(),
        io::ErrorKind::ConnectionReset
    );
    assert_eq!(
        Reply::read(&b"HTTP/1.1 400 Bad Request\r\nContent-Length: 4\r\n\r\nbad"[..])
            .err()
            .unwrap()
            .kind(),
        io::ErrorKind::UnexpectedEof
    );
    assert!(
        read(b"HTTP/1.1 304 Not Modified\r\nETag: \"same\"\r\n\r\n")
            .unwrap()
            .body
            .is_empty()
    );
}

#[test]
fn boots_on_loopback_and_serves_assets_and_compatible_project_metadata() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let output = workspace
        .liris()
        .args(["studio", "api", "licenses"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let help: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(help["licenses"], "/licenses");

    let studio = workspace.serve(&["main.json", "--title", "My Drawing", "--port", "0"]);
    assert_eq!(studio.project.file_name().unwrap(), "main.json");
    assert_eq!(
        studio.library.file_name().unwrap(),
        "main.json.studio-projects"
    );
    let page = studio.get("/");
    page.assert_status(200);
    assert!(page.text().contains("app.js"));
    let headers = page.headers.to_ascii_lowercase();
    for (name, value) in [
        ("cache-control", "no-store"),
        ("content-security-policy", "default-src 'self'"),
        ("x-content-type-options", "nosniff"),
        ("cross-origin-resource-policy", "same-origin"),
    ] {
        assert!(headers.contains(&format!("{name}: {value}")), "{headers}");
    }
    assert!(headers.contains("; img-src 'self' data: blob:;"));
    assert!(headers.contains("; media-src 'self' blob:;"));
    assert!(headers.contains("; object-src 'none';"));
    for path in [
        "/app.js",
        "/style.css",
        "/icons.svg",
        "/inter.woff2",
        "/mono.woff2",
        "/licenses",
    ] {
        studio.get(path).assert_status(200);
    }
    assert!(
        studio
            .get("/licenses")
            .headers
            .to_ascii_lowercase()
            .contains("text/plain")
    );
    assert_eq!(studio.get("/setup").json()["name"], "My Drawing");
    assert_eq!(studio.get("/setup").json()["demo"], false);
    assert!(studio.get("/setup").json().get("progress_url").is_none());

    let reply = studio.post(
        "/new",
        json!({"name":"Ébauche & Draft","width":80,"height":24}),
    );
    reply.assert_status(201);
    let entry = reply.json();
    let id = entry["id"].as_str().unwrap();
    let url = entry["url"].as_str().unwrap();
    assert_eq!(id.len(), 32);
    assert_eq!(&id[12..13], "4");
    assert_eq!(entry["filename"], "ebauche-draft.svg");
    assert_eq!(
        fs::read_to_string(studio.library.join(id).join("title")).unwrap(),
        "Ébauche & Draft"
    );
    studio.get(url).assert_status(200);
    assert_eq!(studio.get(&format!("{url}state")).json()["width"], 80);
    assert_eq!(studio.get(&format!("{url}setup")).json()["id"], id);
    assert_eq!(studio.get("/projects").json()[1], entry);

    let export = studio.get(&format!("{url}export.svg"));
    export.assert_status(200);
    assert!(
        export
            .headers
            .contains("attachment; filename=\"ebauche-draft.svg\"")
    );
    assert!(export.text().contains("width=\"80\""));
}

#[test]
fn local_library_verbs_share_studio_ids_and_revisions_without_path_disclosure() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let root = fs::canonicalize(&workspace.0).unwrap();
    let primary = root.join("main.json");
    let primary_bytes = fs::read(&primary).unwrap();
    let run = |args: &[&str]| {
        let output = workspace.liris().arg("studio").args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let missing = run(&["list-projects", "main.json"]);
    assert_eq!(missing["projects"].as_array().unwrap().len(), 1);
    assert_eq!(missing["projects"][0]["primary"], true);
    assert_eq!(missing["projects"][0]["id"], "");
    assert_eq!(missing["projects"][0]["path"], json!(primary));
    assert!(!root.join("main.json.studio-projects").exists());
    assert_eq!(
        run(&["list-projects", "main.json", "--library", "projects"]),
        missing
    );
    let titled = run(&[
        "list-projects",
        "main.json",
        "--title",
        "Primary workspace",
        "--filter",
        "workspace",
    ]);
    assert_eq!(titled["projects"][0]["name"], "Primary workspace");
    assert!(!root.join("main.json.studio-projects").exists());
    assert_eq!(
        run(&["describe", "create-project"])["verb"],
        "create-project"
    );
    for args in [
        &[
            "create-project",
            "main.json",
            "--library",
            "projects",
            "--name",
            "",
        ][..],
        &[
            "create-project",
            "main.json",
            "--library",
            "projects",
            "--name",
            "Bad",
            "--width",
            "0",
        ][..],
        &[
            "list-projects",
            "main.json",
            "--library",
            "projects",
            "--library",
            "other",
        ][..],
    ] {
        let output = workspace.liris().arg("studio").args(args).output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!root.join("projects").exists());
    }

    let a = run(&[
        "create-project",
        "main.json",
        "--library",
        "projects",
        "--name",
        "Ébauche",
        "--width",
        "80",
        "--height",
        "24",
    ]);
    let first_path = a["path"].as_str().unwrap();
    let first_id = a["id"].as_str().unwrap();
    let first_url = a["url"].as_str().unwrap();
    assert_eq!(first_url, format!("/projects/{first_id}/"));
    assert_eq!(
        PathBuf::from(first_path),
        root.join("projects").join(first_id).join("project.json")
    );
    let first_bytes = fs::read(first_path).unwrap();
    let b = run(&[
        "create-project",
        "main.json",
        "--library",
        "projects",
        "--name",
        "Ébauche",
    ]);
    assert_ne!(a["id"], b["id"]);
    assert_ne!(a["path"], b["path"]);
    assert_eq!(fs::read(first_path).unwrap(), first_bytes);
    let filtered = run(&[
        "list-projects",
        "main.json",
        "--library",
        "projects",
        "--filter",
        "ÉBAUCHE",
    ]);
    assert_eq!(filtered["projects"].as_array().unwrap().len(), 2);
    assert!(
        filtered["projects"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["name"] == "Ébauche")
    );
    let studio = workspace.serve(&["main.json", "--library", "projects"]);
    studio.get(first_url).assert_status(200);
    assert_eq!(studio.get(&format!("{first_url}state")).json()["width"], 80);
    for item in studio.get("/projects").json().as_array().unwrap() {
        assert!(item.get("path").is_none());
        assert!(item.get("primary").is_none());
    }

    let change =
        r#"[{"op":"create","kind":"rectangle","id":"from_cli","x":2,"y":3,"width":5,"height":7}]"#;
    workspace.draw(&["apply", first_path, change, "--if-revision", "0"]);
    let changed = studio.get(&format!("{first_url}state")).json();
    assert_eq!(changed["revision"], 1);
    assert_eq!(changed["layers"][0]["id"], "from_cli");
    let expired = workspace
        .liris()
        .args(["draw", "apply", first_path, change, "--if-revision", "0"])
        .output()
        .unwrap();
    assert!(!expired.status.success());
    assert!(String::from_utf8_lossy(&expired.stderr).contains("revision"));
    studio
        .post(&format!("{first_url}undo"), json!({"revision":1}))
        .assert_status(200);
    assert_eq!(
        studio.get(&format!("{first_url}state")).json()["layers"],
        json!([])
    );

    let made = studio.post(
        "/new",
        json!({"name":"Studio → CLI","width":50,"height":30}),
    );
    made.assert_status(201);
    let made = made.json();
    assert!(made.get("path").is_none());
    let listed = run(&[
        "list-projects",
        "main.json",
        "--library",
        "projects",
        "--filter",
        "studio → cli",
    ]);
    let row = &listed["projects"][0];
    assert_eq!(row["id"], made["id"]);
    assert_eq!(row["url"], made["url"]);
    workspace.draw(&[
        "apply",
        row["path"].as_str().unwrap(),
        change,
        "--if-revision",
        "0",
    ]);
    assert_eq!(
        studio
            .get(&format!("{}state", row["url"].as_str().unwrap()))
            .json()["layers"][0]["id"],
        "from_cli"
    );
    assert_eq!(fs::read(primary).unwrap(), primary_bytes);
}

#[test]
fn persists_native_edits_and_rejects_stale_concurrent_requests() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);

    let mut changes = vec![json!({
        "op":"create", "kind":"rectangle","id":"tile","x":2,"y":3,"width":5,"height":7
    })];
    changes.extend((0..20).map(|_| json!({"op":"select","id":"tile"})));
    // A valid batch can be larger than the Python adapter's former 16 KiB limit.
    let mut large = vec![b' '; 17 * 1024];
    large.extend(serde_json::to_vec(&json!({"revision":0,"changes":changes})).unwrap());
    let created = studio.raw(
        &format!(
            "POST /apply HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/json\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, large.len(),
        ),
        &large,
    );
    created.assert_status(200);
    assert_eq!(created.json(), json!({"revision":1,"action":"apply"}));
    assert_eq!(workspace.draw(&["selection", "main.json"])["id"], "tile");

    let results = thread::scope(|scope| {
        let edit = |x| {
            studio.post(
                "/apply",
                json!({
                    "revision":1, "changes":[{"op":"move","id":"tile","x":x,"y":3}]
                }),
            )
        };
        let first = scope.spawn(move || edit(10));
        let second = scope.spawn(move || edit(12));
        [first.join().unwrap(), second.join().unwrap()]
    });
    let mut statuses = results.map(|reply| reply.status);
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    assert_eq!(studio.get("/state").json()["revision"], 2);

    workspace.draw(&["set", "main.json", "tile", "--fill", "#336699"]);
    assert_eq!(studio.get("/state").json()["layers"][0]["fill"], "#336699");
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    studio
        .post("/redo", json!({"revision":4}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"][0]["fill"], "#336699");

    let before = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":5,"changes":[{"op":"delete","id":"missing"}]}),
        )
        .assert_status(422);
    studio
        .post("/apply", json!({"revision":5,"changes":[],"extra":true}))
        .assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
}

#[test]
fn studio_geometry_batch_keeps_selection_and_undoes_position_and_size_together() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"create","kind":"rectangle","id":"shape","x":2,"y":3,"width":5,"height":7},
                {"op":"select","id":"shape"}
            ]}),
        )
        .assert_status(200);

    let geometry = |revision, width| {
        studio.post(
            "/apply",
            json!({"revision":revision,"changes":[
                {"op":"move","id":"shape","x":10,"y":11},
                {"op":"set","id":"shape","width":width,"height":17}
            ]}),
        )
    };
    let assert_geometry = |revision, x, y, width, height| {
        let state = studio.get("/state").json();
        assert_eq!(state["revision"], revision);
        assert_eq!(state["selection"], "shape");
        let layer = &state["layers"][0];
        assert_eq!(layer["x"].as_f64(), Some(f64::from(x)));
        assert_eq!(layer["y"].as_f64(), Some(f64::from(y)));
        assert_eq!(layer["width"].as_f64(), Some(f64::from(width)));
        assert_eq!(layer["height"].as_f64(), Some(f64::from(height)));
    };

    geometry(0, 19).assert_status(409);
    geometry(1, -1).assert_status(422);
    assert_geometry(1, 2, 3, 5, 7);
    geometry(1, 19).assert_status(200);
    assert_geometry(2, 10, 11, 19, 17);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_geometry(3, 2, 3, 5, 7);
    studio
        .post("/redo", json!({"revision":3}))
        .assert_status(200);
    assert_geometry(4, 10, 11, 19, 17);
}

#[test]
fn checks_request_authority_origin_body_size_and_routes() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let host = &studio.authority;
    let local = host.replace("127.0.0.1", "localhost");

    for headers in [
        "Host: example.invalid\r\n".to_owned(),
        format!("Host: {host}\r\nHost: {host}\r\n"),
        format!("Host: {host}\r\nOrigin: http://{local}\r\n"),
        format!("Host: {host}\r\nOrigin: null\r\n"),
    ] {
        studio
            .raw(&format!("GET /state HTTP/1.1\r\n{headers}\r\n"), b"")
            .assert_status(403);
    }
    studio
        .raw(
            &format!("GET /state HTTP/1.1\r\nHost: {local}\r\nOrigin: http://{local}\r\n\r\n"),
            b"",
        )
        .assert_status(200);
    studio
        .raw(
            &format!("POST /new HTTP/1.1\r\nHost: {host}\r\nContent-Length: 2\r\n\r\n"),
            b"{}",
        )
        .assert_status(403);
    studio.raw(&format!("POST /new HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nOrigin: http://{host}\r\nContent-Length: 2\r\n\r\n"), b"{}").assert_status(403);
    studio.raw(&format!("POST /new HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\n"), b"{}").assert_status(400);
    studio.raw(&format!("POST /new HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Type: application/json\r\nContent-Length: 4097\r\n\r\n"), b"").assert_status(400);
    studio.raw(&format!("POST /new HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n"), b"2\r\n{}\r\n0\r\n\r\n").assert_status(400);
    studio
        .raw(
            &format!("GET http://{host}/state HTTP/1.1\r\nHost: {host}\r\n\r\n"),
            b"",
        )
        .assert_status(400);
    for path in [
        "/projects/../state",
        "/projects/%2e%2e/state",
        "/projects/not-a-project/state",
        "/main.json",
    ] {
        studio.get(path).assert_status(404);
    }
    assert_eq!(studio.get("/state").json()["revision"], 0);
    assert_eq!(fs::read_dir(&studio.library).unwrap().count(), 0);
}

#[test]
fn imports_svg_and_keeps_progress_metadata_explicit() {
    let workspace = Workspace::new();
    workspace.new_project("alpine.json");
    {
        let studio = workspace.serve(&["alpine.json", "--title", "Alpine Lake"]);
        let setup = studio.get("/setup").json();
        assert_eq!(setup["demo"], true);
        assert!(setup.get("progress_url").is_none());
    }
    let studio = workspace.serve(&[
        "alpine.json",
        "--title",
        "Alpine Lake",
        "--progress-port",
        "4395",
        "--library",
        "projects",
    ]);
    assert_eq!(
        studio.get("/setup").json()["progress_url"],
        "http://localhost:4395/"
    );
    assert_eq!(studio.library.file_name().unwrap(), "projects");
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect id="tile" width="4" height="4"/></svg>"#;
    let response = studio.raw(
        &format!(
            "POST /import HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: image/svg+xml\r\nContent-Length: {1}\r\nX-Liris-Filename: %2Ftmp%2FExample%20Icon.SVG\r\n\r\n",
            studio.authority, svg.len(),
        ),
        svg,
    );
    response.assert_status(201);
    let created = response.json();
    assert_eq!(created["name"], "Example Icon");
    let url = created["url"].as_str().unwrap();
    assert_eq!(
        studio.get(&format!("{url}state")).json()["layers"][0]["id"],
        "tile"
    );
    let setup = studio.get(&format!("{url}setup")).json();
    assert_eq!(setup["demo"], false);
    assert_eq!(setup["progress_url"], "http://localhost:4395/");
}

#[test]
fn refuses_invalid_projects_before_listening() {
    let workspace = Workspace::new();
    fs::write(workspace.0.join("broken.json"), b"{}").unwrap();
    for project in ["missing.json", "broken.json", "."] {
        let output = workspace
            .liris()
            .args(["studio", project])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(serde_json::from_slice::<Value>(&output.stderr).unwrap()["error"].is_string());
    }
    assert!(!workspace.0.join("broken.json.studio-projects").exists());
}

#[cfg(unix)]
#[test]
fn refuses_symlinked_libraries_project_folders_and_project_files() {
    use std::os::unix::fs::symlink;
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let library = workspace.0.join("library");
    fs::create_dir(&library).unwrap();
    symlink(&library, workspace.0.join("linked")).unwrap();
    let output = workspace
        .liris()
        .args(["studio", "main.json", "--library", "linked"])
        .output()
        .unwrap();
    assert!(!output.status.success());

    let folder_link = "a0000000000040008000000000000000";
    let file_link = "b0000000000040008000000000000000";
    symlink(&workspace.0, library.join(folder_link)).unwrap();
    fs::create_dir(library.join(file_link)).unwrap();
    symlink(
        workspace.0.join("main.json"),
        library.join(file_link).join("project.json"),
    )
    .unwrap();
    fs::write(library.join(file_link).join("title"), "Linked").unwrap();

    symlink(
        workspace.0.join("main.json"),
        workspace.0.join("linked-main.json"),
    )
    .unwrap();
    for args in [
        &["list-projects", "main.json", "--library", "linked"][..],
        &[
            "create-project",
            "main.json",
            "--library",
            "linked",
            "--name",
            "Refused",
        ][..],
        &["list-projects", "linked-main.json", "--library", "library"][..],
    ] {
        let output = workspace.liris().arg("studio").args(args).output().unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
    }
    let listed = workspace
        .liris()
        .args([
            "studio",
            "list-projects",
            "main.json",
            "--library",
            "library",
        ])
        .output()
        .unwrap();
    assert!(listed.status.success());
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["projects"].as_array().unwrap().len(), 1);
    let studio = workspace.serve(&["main.json", "--library", "library"]);
    for id in [folder_link, file_link] {
        studio
            .get(&format!("/projects/{id}/state"))
            .assert_status(404);
    }
    assert_eq!(studio.get("/projects").json().as_array().unwrap().len(), 1);
    assert_eq!(workspace.draw(&["inspect", "main.json"])["revision"], 0);
    assert!(library.join(file_link).join("project.json").is_symlink());
}

#[test]
fn opens_a_preexisting_prototype_library_without_rewriting_it() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    workspace.new_project("existing.json");
    let id = "62ac8e252bef4e9d85a1f42ce83c139c";
    let folder = workspace.0.join("projects").join(id);
    fs::create_dir_all(&folder).unwrap();
    let project = folder.join("project.json");
    fs::copy(workspace.0.join("existing.json"), &project).unwrap();
    fs::write(folder.join("title"), "Existing Studio Drawing").unwrap();
    let before = fs::read(&project).unwrap();

    let studio = workspace.serve(&["main.json", "--library", "projects"]);
    let entry = &studio.get("/projects").json()[1];
    assert_eq!(entry["id"], id);
    assert_eq!(entry["name"], "Existing Studio Drawing");
    assert_eq!(entry["url"], format!("/projects/{id}/"));
    assert_eq!(
        studio.get(&format!("/projects/{id}/state")).json()["revision"],
        0
    );
    assert_eq!(fs::read(project).unwrap(), before);
    assert!(!folder.join("project.json.liris-lock").exists());
}

#[test]
fn exports_selected_artboards_for_primary_and_library_projects() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Board Example"]);
    let created = studio.post(
        "/new",
        json!({"name":"Second Drawing","width":64,"height":32}),
    );
    created.assert_status(201);
    let project_url = created.json()["url"].as_str().unwrap().to_owned();

    for (url, slug) in [("/", "board-example"), (&project_url, "second-drawing")] {
        let add = studio.post(
            &format!("{url}apply"),
            json!({"revision":0,"changes":[
                {"op":"add_board","id":"Detail_1","name":"Detail","x":20.25,"y":-14,"width":72,"height":64},
                {"op":"reorder_board","id":"Detail_1","index":0},
            ]}),
        );
        add.assert_status(200);
        let route = format!("{url}export.svg");

        let export = studio.get(&format!("{route}?board=Detail%5F1"));
        export.assert_status(200);
        assert!(
            export
                .text()
                .contains("width=\"72\" height=\"64\" viewBox=\"20.25 -14 72 64\"")
        );
        assert!(
            export
                .headers
                .contains(&format!("attachment; filename=\"{slug}-Detail_1.svg\""))
        );

        let original = studio.get(&format!("{route}?board=main"));
        original.assert_status(200);
        assert!(
            original
                .text()
                .contains("width=\"64\" height=\"32\" viewBox=\"0 0 64 32\"")
        );
        assert!(
            original
                .headers
                .contains(&format!("attachment; filename=\"{slug}-main.svg\""))
        );

        let default = studio.get(&route);
        default.assert_status(200);
        assert_eq!(default.body, export.body);
        assert!(
            default
                .headers
                .contains(&format!("attachment; filename=\"{slug}.svg\""))
        );

        studio
            .get(&format!("{route}?board=absent"))
            .assert_status(404);
        for query in [
            "",
            "board",
            "board=",
            "board=main&board=Detail_1",
            "board=main&x=1",
            "other=main",
            "board=%",
            "board=%FF",
            "board=main%2f..",
            "board=main%0d%0aOther%3a",
            "board=%40selection",
        ] {
            let invalid = studio.get(&format!("{route}?{query}"));
            invalid.assert_status(400);
            assert!(!invalid.headers.contains("content-disposition"));
        }
        let longest = "a".repeat(128);
        studio.post(
            &format!("{url}apply"),
            json!({"revision":1,"changes":[
                {"op":"add_board","id":longest,"name":"Long ID","x":0,"y":0,"width":8,"height":4},
            ]}),
        ).assert_status(200);
        let long_export = studio.get(&format!("{route}?board={longest}"));
        long_export.assert_status(200);
        assert!(
            long_export
                .headers
                .contains(&format!("attachment; filename=\"{slug}-{longest}.svg\""))
        );
        studio
            .get(&format!("{route}?board={longest}a"))
            .assert_status(400);
    }
}

#[test]
fn exports_real_pngs_on_both_project_routes_and_reads_current_revision() {
    use resvg::tiny_skia::Pixmap;

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Raster Example"]);
    let created = studio.post(
        "/new",
        json!({"name":"Library Example","width":64,"height":32}),
    );
    created.assert_status(201);
    let library_url = created.json()["url"].as_str().unwrap().to_owned();

    for (root, slug) in [("/", "raster-example"), (&library_url, "library-example")] {
        let changes = json!({"revision":0,"changes":[
            {"op":"create","kind":"rectangle","id":"tile","x":10,"y":11,"width":5,"height":5,"fill":"#24589a"},
            {"op":"add_board","id":"detail","name":"Detail","x":8,"y":10,"width":8,"height":6},
        ]});
        let apply = format!("{root}apply");
        studio.post(&apply, changes).assert_status(200);
        let route = format!("{root}export.png");
        let plain = studio.get(&route);
        plain.assert_status(200);
        assert!(plain.headers.contains("content-type: image/png"));
        assert!(plain.headers.contains("cache-control: no-store"));
        assert!(
            plain
                .headers
                .contains(&format!("attachment; filename=\"{slug}.png\""))
        );
        assert_eq!(&plain.body[..8], b"\x89PNG\r\n\x1a\n");
        let pixmap = Pixmap::decode_png(&plain.body).unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (64, 32));
        assert_eq!(pixmap.pixel(0, 0).unwrap().alpha(), 0);
        let artwork = pixmap.pixel(12, 13).unwrap();
        assert_eq!(
            (
                artwork.red(),
                artwork.green(),
                artwork.blue(),
                artwork.alpha()
            ),
            (0x24, 0x58, 0x9a, 255)
        );

        let named = format!("{route}?scale=2&board=%64etail&background=%23FAEAC1");
        let selected = studio.get(&named);
        selected.assert_status(200);
        assert!(
            selected
                .headers
                .contains(&format!("attachment; filename=\"{slug}-detail.png\""))
        );
        let pixmap = Pixmap::decode_png(&selected.body).unwrap();
        assert_eq!((pixmap.width(), pixmap.height()), (16, 12));
        let background = pixmap.pixel(0, 0).unwrap();
        assert_eq!(
            (
                background.red(),
                background.green(),
                background.blue(),
                background.alpha()
            ),
            (0xfa, 0xea, 0xc1, 255)
        );
        assert_eq!(pixmap.pixel(6, 6).unwrap(), artwork);

        studio
            .post(
                &apply,
                json!({"revision":1,"changes":[{"op":"set","id":"tile","fill":"#d21831"}]}),
            )
            .assert_status(200);
        let current = studio.get(&named);
        current.assert_status(200);
        let current = Pixmap::decode_png(&current.body)
            .unwrap()
            .pixel(6, 6)
            .unwrap();
        assert_eq!(
            (
                current.red(),
                current.green(),
                current.blue(),
                current.alpha()
            ),
            (0xd2, 0x18, 0x31, 255)
        );
    }
}

#[test]
fn rejects_malformed_png_queries_unknown_boards_and_oversized_renders() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post(
        "/apply",
        json!({"revision":0,"changes":[
            {"op":"add_board","id":"wide","name":"Wide","x":0,"y":0,"width":9000,"height":1},
            {"op":"add_board","id":"large","name":"Large","x":0,"y":0,"width":4000,"height":2300},
        ]}),
    ).assert_status(200);

    for query in [
        "",
        "board",
        "board=",
        "board=@selection",
        "board=%ff",
        "board=main&board=main",
        "scale=0",
        "scale=9",
        "scale=0.05",
        "scale=%2B1",
        "scale=",
        "scale=1&%73cale=2",
        "background=red",
        "background=%23abc",
        "background=%23FFFFFF00",
        "background=%",
        "background=%23000000&background=%23FFFFFF",
        "board=main&",
        "unused=1",
    ] {
        let invalid = studio.get(&format!("/export.png?{query}"));
        invalid.assert_status(400);
        assert!(invalid.json()["error"].is_string());
        assert!(!invalid.headers.contains("content-disposition"));
    }
    studio.get("/export.png?board=missing").assert_status(404);
    let wide = studio.get("/export.png?board=wide&scale=2");
    wide.assert_status(422);
    assert!(
        wide.json()["error"]
            .as_str()
            .unwrap()
            .contains("dimensions")
    );
    let large = studio.get("/export.png?board=large");
    large.assert_status(422);
    assert!(large.json()["error"].as_str().unwrap().contains("pixels"));

    studio
        .raw(
            &format!(
                "GET /export.png HTTP/1.1\r\nHost: {}\r\nOrigin: http://example.test\r\n\r\n",
                studio.authority
            ),
            b"",
        )
        .assert_status(403);
    studio
        .raw(
            "GET /export.png HTTP/1.1\r\nHost: example.test\r\n\r\n",
            b"",
        )
        .assert_status(403);
    studio.get("/export.png").assert_status(200);
}

#[test]
fn imports_png_projects_places_images_and_serves_only_current_project_assets() {
    use resvg::tiny_skia::Pixmap;

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);

    let imported = support::photo_png([255, 0, 0, 255]);
    let result = studio.post_png("/import-png", "Indoor%20light.PNG", &imported);
    result.assert_status(201);
    let info = result.json();
    assert_eq!(info["name"], "Indoor light");
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let state = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(state["revision"], 0);
    assert_eq!(state["selection"], "image-1");
    assert_eq!(state["layers"][0]["kind"], "raster");
    let asset = state["layers"][0]["raster"]["asset"].as_str().unwrap();
    let asset_path = format!("{prefix}/assets/{asset}.png");
    let red = studio.get(&asset_path);
    red.assert_status(200);
    assert!(red.headers.contains("content-type: image/png"));
    assert!(
        red.headers
            .contains("cross-origin-resource-policy: same-origin")
    );
    assert_eq!(
        Pixmap::decode_png(&red.body)
            .unwrap()
            .pixel(0, 0)
            .unwrap()
            .red(),
        255
    );
    studio
        .get(&format!("/assets/{asset}.png"))
        .assert_status(404);

    let placed = support::photo_png([0, 0, 255, 255]);
    let reply = studio.post_png(
        "/place-png?id=preview&revision=0&x=3&y=4",
        "blue.png",
        &placed,
    );
    reply.assert_status(200);
    assert_eq!(reply.json(), json!({"revision":1,"action":"place"}));
    let state = studio.get("/state").json();
    assert_eq!(state["selection"], "preview");
    let asset = state["layers"][0]["raster"]["asset"].as_str().unwrap();
    studio
        .get(&format!("{prefix}/assets/{asset}.png"))
        .assert_status(404);
    studio
        .get(&format!("/assets/{asset}.png"))
        .assert_status(200);

    let library_place = studio.post_png(
        &format!("{prefix}/place-png?id=purple&revision=0&x=0&y=0"),
        "blue.png",
        &placed,
    );
    library_place.assert_status(200);
    assert_eq!(library_place.json()["revision"], 1);
    studio
        .get(&format!("{prefix}/assets/{asset}.png"))
        .assert_status(200);

    let exported = studio.get("/export.png");
    exported.assert_status(200);
    let pixmap = Pixmap::decode_png(&exported.body).unwrap();
    assert_eq!(pixmap.pixel(3, 4).unwrap().blue(), 255);
    assert_eq!(pixmap.pixel(2, 4).unwrap().alpha(), 0);
    assert_eq!(workspace.draw(&["inspect", "main.json"]), state);
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    studio
        .get(&format!("/assets/{asset}.png"))
        .assert_status(404);
    studio
        .post("/redo", json!({"revision":2}))
        .assert_status(200);
    studio
        .get(&format!("/assets/{asset}.png"))
        .assert_status(200);
}

#[test]
fn rejects_malformed_png_uploads_stale_edits_and_asset_traversal() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let bytes = support::photo_png([32, 90, 190, 255]);
    let before = fs::read(&studio.project).unwrap();

    for query in [
        "",
        "id=ok&revision=0&x=0",
        "id=ok&revision=0&x=NaN&y=0",
        "id=ok&revision=%2b0&x=0&y=0",
        "id=ok&revision=0&x=0&y=0&%78=1",
        "id=ok&revision=0&x=0&y=0&source=file.png",
        "id=%ff&revision=0&x=0&y=0",
    ] {
        studio
            .post_png(&format!("/place-png?{query}"), "", &bytes)
            .assert_status(400);
    }
    studio
        .post_png("/place-png?id=ok&revision=1&x=0&y=0", "", &bytes)
        .assert_status(409);
    studio
        .post_png("/place-png?id=ok&revision=0&x=0&y=0", "", b"invalid png")
        .assert_status(422);
    studio
        .post_png("/import-png", "invalid.png", b"invalid png")
        .assert_status(422);
    studio
        .post_png("/import-png?source=file.png", "", &bytes)
        .assert_status(400);
    for path in [
        "/assets/%2fetc%2fpasswd.png",
        "/assets/../main.json",
        "/assets/local.png",
    ] {
        studio.get(path).assert_status(404);
    }

    let host = &studio.authority;
    studio.raw(
        &format!("POST /import-png HTTP/1.1\r\nHost: {host}\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n", bytes.len()),
        &bytes,
    ).assert_status(403);
    studio.raw(
        &format!("POST /import-png HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n", 16 * 1024 * 1024 + 1),
        b"",
    ).assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    assert_eq!(studio.get("/projects").json().as_array().unwrap().len(), 1);
    let replies = thread::scope(|scope| {
        let place = |id| {
            studio.post_png(
                &format!("/place-png?id={id}&revision=0&x=0&y=0"),
                "",
                &bytes,
            )
        };
        let first = scope.spawn(move || place("first"));
        let second = scope.spawn(move || place("second"));
        [first.join().unwrap().status, second.join().unwrap().status]
    });
    assert!(
        replies.contains(&200) && replies.contains(&409),
        "{replies:?}"
    );
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 1);
    assert_eq!(state["layers"].as_array().unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn conditional_state_checks_the_current_project_file_and_origin() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let etag = |reply: &Reply| {
        reply
            .headers
            .lines()
            .find_map(|line| line.strip_prefix("etag: "))
            .expect("state response has ETag")
            .to_owned()
    };
    let conditional = |path: &str, tag: &str| {
        studio.raw(
            &format!(
                "GET {path} HTTP/1.1\r\nHost: {}\r\nIf-None-Match: {tag}\r\n\r\n",
                studio.authority,
            ),
            b"",
        )
    };

    let initial = studio.get("/state");
    initial.assert_status(200);
    let tag = etag(&initial);
    assert!(tag.starts_with("W/\""));
    let unchanged = conditional("/state", &tag);
    unchanged.assert_status(304);
    assert!(unchanged.body.is_empty());
    assert_eq!(etag(&unchanged), tag);
    assert!(unchanged.headers.contains("cache-control: no-store"));

    studio.raw(&format!(
        "GET /state HTTP/1.1\r\nHost: {}\r\nOrigin: http://example.test\r\nIf-None-Match: {tag}\r\n\r\n",
        studio.authority,
    ), b"").assert_status(403);

    workspace.draw(&[
        "create",
        "main.json",
        "rectangle",
        "edit",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "8",
        "--height",
        "8",
    ]);
    let edited = conditional("/state", &tag);
    edited.assert_status(200);
    let edit_tag = etag(&edited);
    assert_ne!(edit_tag, tag);
    assert_eq!(edited.json()["revision"], 1);
    conditional("/state", &edit_tag).assert_status(304);

    let new_project = studio.post("/new", json!({"name":"Other","width":64,"height":32}));
    new_project.assert_status(201);
    let other = format!("{}state", new_project.json()["url"].as_str().unwrap());
    let fresh = conditional(&other, &edit_tag);
    fresh.assert_status(200);
    let fresh_tag = etag(&fresh);
    assert_ne!(fresh_tag, edit_tag);
    assert_eq!(fresh.json()["revision"], 0);
    conditional(&other, &fresh_tag).assert_status(304);

    fs::remove_file(&studio.project).unwrap();
    conditional("/state", &edit_tag).assert_status(404);
}

#[test]
fn adjusts_one_raster_across_studio_and_cli_using_shared_history() {
    use resvg::tiny_skia::Pixmap;

    let workspace = Workspace::new();
    let source = support::photo_png([32, 90, 190, 255]);
    fs::write(workspace.0.join("photo.png"), &source).unwrap();
    let cli = |args: &[&str]| {
        let output = workspace.liris().arg("photo").args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    cli(&["import", "main.json", "photo.png"]);
    let studio = workspace.serve(&["main.json"]);
    let state = || studio.get("/state").json();
    let original = state()["layers"][0]["raster"]["asset"]
        .as_str()
        .unwrap()
        .to_owned();
    let after = studio.post(
        "/apply",
        json!({
            "revision":0,
            "changes":[{"op":"adjust","id":"@selection","adjustment":{"kind":"invert"}}],
        }),
    );
    after.assert_status(200);
    assert_eq!(after.json()["revision"], 1);
    let adjusted = state();
    let raster = &adjusted["layers"][0]["raster"];
    let inverted = raster["asset"].as_str().unwrap();
    assert_eq!(raster["original"], original);
    assert_ne!(inverted, original);
    let upload = studio.get(&format!("/assets/{inverted}.png"));
    upload.assert_status(200);
    let pixel = Pixmap::decode_png(&upload.body)
        .unwrap()
        .pixel(0, 0)
        .unwrap();
    assert_eq!(
        (pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()),
        (223, 165, 65, 255)
    );

    let threshold = cli(&[
        "adjust",
        "main.json",
        "@selection",
        "--threshold",
        "160",
        "--if-revision",
        "1",
    ]);
    assert_eq!(threshold["revision"], 2);
    let exported = studio.get("/export.png");
    exported.assert_status(200);
    let pixel = Pixmap::decode_png(&exported.body)
        .unwrap()
        .pixel(0, 0)
        .unwrap();
    assert_eq!(
        (pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()),
        (255, 255, 255, 255)
    );

    let before = fs::read(&studio.project).unwrap();
    studio.post("/apply", json!({
        "revision":1,"changes":[{"op":"adjust","id":"image-1","adjustment":{"kind":"reset"}}]
    })).assert_status(409);
    studio.post("/apply", json!({
        "revision":2,"changes":[{"op":"adjust","id":"image-1","adjustment":{"kind":"posterize","levels":1}}]
    })).assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), before);

    studio
        .post(
            "/apply",
            json!({
                "revision":2,"changes":[{"op":"set","id":"image-1","locked":true}]
            }),
        )
        .assert_status(200);
    let locked = fs::read(&studio.project).unwrap();
    studio.post("/apply", json!({
        "revision":3,"changes":[{"op":"adjust","id":"image-1","adjustment":{"kind":"invert"}}]
    })).assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), locked);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    assert_eq!(state()["layers"][0]["raster"]["asset"], inverted);
    cli(&[
        "adjust",
        "main.json",
        "image-1",
        "--reset",
        "--if-revision",
        "5",
    ]);
    let restored = state();
    assert_eq!(restored["revision"], 6);
    assert_eq!(restored["layers"][0]["raster"]["asset"], original);
    assert!(restored["layers"][0]["raster"].get("original").is_none());
}

#[test]
fn shared_canvas_fit_updates_studio_view_and_exports_without_moving_layers() {
    use resvg::tiny_skia::Pixmap;

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({
        "revision":0,
        "changes":[
            {"op":"create","kind":"rectangle","id":"tile","x":3.25,"y":4.5,"width":7.5,"height":5.25,"fill":"#336699"},
            {"op":"create","kind":"rectangle","id":"outside","x":80.5,"y":45.25,"width":3.25,"height":4.5,"fill":"#993366"},
        ]
    })).assert_status(200);
    let before = studio.get("/state").json();
    let fit = studio.post(
        "/apply",
        json!({
            "revision":1,"changes":[{"op":"fit_board","id":"main"}]
        }),
    );
    fit.assert_status(200);
    assert_eq!(fit.json()["revision"], 2);
    let fitted = studio.get("/state").json();
    assert_eq!(fitted["layers"], before["layers"]);
    let board = &fitted["artboards"][0];
    assert_eq!(board["x"].as_f64(), Some(3.25));
    assert_eq!(board["y"].as_f64(), Some(4.5));
    assert_eq!(board["width"], 7.5);
    assert_eq!(board["height"], 5.25);
    let svg = studio.get("/export.svg?board=main");
    svg.assert_status(200);
    assert!(svg.text().contains(r#"viewBox="3.25 4.5 7.5 5.25""#));
    let png = studio.get("/export.png?board=main");
    png.assert_status(200);
    let raster = Pixmap::decode_png(&png.body).unwrap();
    assert_eq!((raster.width(), raster.height()), (8, 5));

    let output = workspace
        .liris()
        .args([
            "canvas",
            "fit-board",
            "main.json",
            "main",
            "--target",
            "outside",
            "--if-revision",
            "2",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let from_cli = studio.get("/state").json();
    assert_eq!(from_cli["revision"], 3);
    assert_eq!(from_cli["layers"], before["layers"]);
    let board = &from_cli["artboards"][0];
    assert_eq!(board["x"].as_f64(), Some(80.5));
    assert_eq!(board["y"].as_f64(), Some(45.25));
    assert_eq!(board["width"], 3.25);
    assert_eq!(board["height"], 4.5);

    let persisted = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({
                "revision":2,"changes":[{"op":"fit_board","id":"main","target":"tile"}]
            }),
        )
        .assert_status(409);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    let undone = studio.get("/state").json();
    assert_eq!(undone["artboards"], fitted["artboards"]);
    assert_eq!(undone["layers"], before["layers"]);
}

#[test]
fn studio_exports_sampled_timeline_frames_and_shares_edits_with_the_cli() {
    use resvg::tiny_skia::Pixmap;

    let workspace = Workspace::new();
    let created = workspace
        .liris()
        .args([
            "video",
            "new",
            "main.json",
            "--width",
            "144",
            "--height",
            "96",
        ])
        .output()
        .unwrap();
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let studio = workspace.serve(&["main.json"]);
    studio.get("/export.png?frame=0").assert_status(422);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"badge","x":2,"y":1,"width":16,"height":12,"fill":"#ff6535"},
        {"op":"set_timeline","fps":12,"frames":24},
        {"op":"set_key","id":"badge","frame":3,"x":8,"y":12,"opacity":1},
        {"op":"set_key","id":"badge","frame":15,"x":104,"y":60,"opacity":0.25}
    ]})).assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 1);
    assert_eq!(state["layers"][0]["x"].as_f64(), Some(2.0));
    assert_eq!(state["timeline"]["frames"], 24);

    let base = studio.get("/export.png");
    base.assert_status(200);
    let base = Pixmap::decode_png(&base.body).unwrap();
    assert_eq!(base.pixel(2, 1).unwrap().alpha(), 255);
    assert_eq!(base.pixel(56, 36).unwrap().alpha(), 0);

    let frame = studio.get("/export.png?frame=9&board=main&scale=2");
    frame.assert_status(200);
    assert!(
        frame
            .headers
            .contains("attachment; filename=\"main-main.png\"")
    );
    let frame = Pixmap::decode_png(&frame.body).unwrap();
    assert_eq!((frame.width(), frame.height()), (288, 192));
    assert_eq!(frame.pixel(112, 72).unwrap().alpha(), 159);
    assert_eq!(frame.pixel(111, 72).unwrap().alpha(), 0);
    assert_eq!(frame.pixel(4, 2).unwrap().alpha(), 0);
    assert_eq!(fs::read(&studio.project).unwrap(), before);

    for invalid in [
        "frame",
        "frame=",
        "frame=-1",
        "frame=%2B1",
        "frame=1.5",
        "frame=4294967296",
        "frame=1&%66rame=2",
    ] {
        let error = studio.get(&format!("/export.png?{invalid}"));
        error.assert_status(400);
        assert!(error.json()["error"].is_string());
        assert!(!error.headers.contains("content-disposition"));
    }
    studio.get("/export.png?frame=24").assert_status(422);

    let output = workspace
        .liris()
        .args([
            "video",
            "remove-key",
            "main.json",
            "badge",
            "--frame",
            "15",
            "--property",
            "opacity",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let updated = studio.get("/export.png?frame=9");
    updated.assert_status(200);
    assert_eq!(
        Pixmap::decode_png(&updated.body)
            .unwrap()
            .pixel(56, 36)
            .unwrap()
            .alpha(),
        255
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    let undone = studio.get("/export.png?frame=9");
    undone.assert_status(200);
    assert_eq!(
        Pixmap::decode_png(&undone.body)
            .unwrap()
            .pixel(56, 36)
            .unwrap()
            .alpha(),
        159
    );
}

#[test]
fn studio_exports_revision_checked_apng_with_inclusive_range_and_loop_count() {
    let workspace = Workspace::new();
    workspace.draw(&["new", "main.json", "--width", "144", "--height", "96"]);
    let studio = workspace.serve(&["main.json"]);
    studio.get("/export.apng?revision=0").assert_status(422);
    let changes: Value = serde_json::from_str(support::ANIMATED_BADGE).unwrap();
    studio
        .post("/apply", json!({"revision":0,"changes":changes}))
        .assert_status(200);
    let source = fs::read(&studio.project).unwrap();

    let reply = studio
        .get("/export.apng?revision=1&board=main&scale=2&from=6&to=9&loop=3&background=%23FFFFFF");
    reply.assert_status(200);
    assert!(reply.headers.contains("content-type: image/apng"));
    assert!(
        reply
            .headers
            .contains("attachment; filename=\"main-main.png\"")
    );
    let (plays, frames) = support::read_apng(&reply.body);
    assert_eq!(plays, 3);
    assert_eq!(frames.len(), 4);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(frame.size, (288, 192));
        assert_eq!(frame.delay, (1, 12));
        assert_eq!(&frame.pixels[..4], &[255; 4]);
        let still = studio.get(&format!(
            "/export.png?board=main&scale=2&frame={}&background=%23FFFFFF",
            index + 6
        ));
        still.assert_status(200);
        let mut reader = png::Decoder::new(std::io::Cursor::new(still.body))
            .read_info()
            .unwrap();
        let mut expected = vec![0; reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut expected).unwrap();
        assert_eq!(frame.pixels, expected);
    }
    assert_eq!(fs::read(&studio.project).unwrap(), source);

    for invalid in [
        "",
        "from=0",
        "revision=-1",
        "revision=1&revision=1",
        "revision=1&frame=9",
        "revision=1&loop=4294967296",
        "revision=1&from=0&%66rom=1",
    ] {
        let response = studio.get(&format!("/export.apng?{invalid}"));
        response.assert_status(400);
        assert!(!response.headers.contains("content-disposition"));
    }
    studio
        .get("/export.apng?revision=1&from=9&to=6")
        .assert_status(422);
    studio
        .get("/export.apng?revision=1&to=24")
        .assert_status(422);
    studio
        .get("/export.apng?revision=1&board=missing")
        .assert_status(404);
    studio
        .get("/export.png?revision=1&from=0")
        .assert_status(400);

    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_timeline","fps":29.97,"frames":24}
            ]}),
        )
        .assert_status(200);
    let stale = studio.get("/export.apng?revision=1&from=6&to=9");
    stale.assert_status(409);
    assert!(
        stale.json()["error"]
            .as_str()
            .unwrap()
            .contains("Current revision is 2")
    );
    let current = studio.get("/export.apng?revision=2&from=9&to=9");
    current.assert_status(200);
    let (plays, one) = support::read_apng(&current.body);
    assert_eq!(plays, 0);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].delay, (100, 2997));
}

#[test]
fn studio_webp_download_matches_cli_and_requires_current_revision() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Timed Clip"]);
    studio.get("/export.webp?revision=0").assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_timeline","fps":29.97,"frames":5},
                {"op":"create","kind":"rectangle","id":"marker","x":3,"y":5,"width":8,"height":9,"opacity":0.5},
                {"op":"set_span","id":"marker","start":1,"end":3}
            ]}),
        )
        .assert_status(200);
    let source = fs::read(&studio.project).unwrap();
    let reply = studio
        .get("/export.webp?revision=1&board=main&scale=2&from=1&to=4&loop=3&direction=ping-pong");
    reply.assert_status(200);
    assert!(reply.headers.contains("content-type: image/webp"));
    assert!(reply.headers.contains("cache-control: no-store"));
    assert!(
        reply
            .headers
            .contains("attachment; filename=\"timed-clip-main.webp\"")
    );
    let cli = workspace
        .liris()
        .args([
            "draw",
            "render",
            "main.json",
            "-",
            "--format",
            "webp",
            "--board",
            "main",
            "--scale",
            "2",
            "--from",
            "1",
            "--to",
            "4",
            "--loop",
            "3",
            "--direction",
            "ping-pong",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(reply.body, cli.stdout);
    for (query, status) in [
        ("", 400),
        ("revision=0", 409),
        ("revision=1&loop=65536", 400),
        ("revision=1&direction=backwards", 400),
        ("revision=1&direction=reverse&%64irection=forward", 400),
        ("revision=1&frame=1", 400),
        ("revision=1&from=4&to=1", 422),
        ("revision=1&board=missing", 404),
    ] {
        let reply = studio.get(&format!("/export.webp?{query}"));
        reply.assert_status(status);
        assert!(!reply.headers.contains("content-disposition"));
    }
    assert_eq!(fs::read(&studio.project).unwrap(), source);
}

#[test]
fn disconnecting_an_animated_export_client_releases_the_shared_render_slot() {
    let workspace = Workspace::new();
    workspace.draw(&["new", "main.json", "--width", "600", "--height", "600"]);
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"create","kind":"rectangle","id":"badge","x":0,"y":0,"width":16,"height":12},
                {"op":"set_timeline","fps":12,"frames":600},
                {"op":"set_key","id":"badge","frame":0,"x":0},
                {"op":"set_key","id":"badge","frame":599,"x":584}
            ]}),
        )
        .assert_status(200);

    // An unknown board probes the shared slot without rasterizing a second
    // image. It returns 404 when free or 503 while another render holds it.
    let probe = || studio.get("/export.png?board=missing");
    let wait_for_free = || {
        let until = Instant::now() + IO_TIMEOUT;
        loop {
            let response = probe();
            if response.status == 404 {
                return;
            }
            response.assert_status(503);
            assert!(
                Instant::now() < until,
                "disconnected animation export still holds the render slot"
            );
            thread::sleep(Duration::from_millis(5));
        }
    };
    for (endpoint, query) in [
        ("export.apng", ""),
        ("export.gif", ""),
        ("export.mov", ""),
        ("export.sprite-sheet.zip", "&to=23&columns=5"),
        ("export.lottie.json", "&lottie_mode=frames&to=15"),
        ("onion.png", "&frame=300&before=12&after=12"),
    ] {
        let until = Instant::now() + IO_TIMEOUT;
        let client = loop {
            wait_for_free();
            let mut client = TcpStream::connect(&studio.authority).unwrap();
            write!(
                client,
                "GET /{endpoint}?revision=1{query} HTTP/1.1\r\nHost: {}\r\n\r\n",
                studio.authority,
            )
            .unwrap();
            thread::sleep(Duration::from_millis(5));
            let response = probe();
            if response.status == 503 {
                break client;
            }
            // The probe can win the slot. Retry from a known free state.
            response.assert_status(404);
            drop(client);
            assert!(
                Instant::now() < until,
                "{endpoint} never acquired the render slot"
            );
        };
        client.shutdown(Shutdown::Both).unwrap();
        wait_for_free();
        studio.get("/export.png").assert_status(200);
    }
}

#[test]
fn studio_wav_assets_and_bounces_remain_project_scoped_and_share_cli_edits() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.get("/bounce.wav?revision=0").assert_status(422);

    let stereo = support::pulse_wav(2, 48_000);
    let mono = support::pulse_wav(1, 48_000);
    let imported = studio.post_wav("/import-wav", "Stereo%20pulse.WAV", &stereo);
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Stereo pulse");
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let library_state = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(library_state["revision"], 0);
    assert!(library_state.get("audio_assets").is_none());
    let clip = &library_state["audio"]["clips"][0];
    assert_eq!(clip["id"], "clip-1");
    let digest = clip["asset"].as_str().unwrap();
    let asset_path = format!("{prefix}/assets/{digest}.wav");
    let asset = studio.get(&asset_path);
    asset.assert_status(200);
    assert!(asset.headers.contains("content-type: audio/wav"));
    assert!(
        asset
            .headers
            .contains("cross-origin-resource-policy: same-origin")
    );
    assert_eq!(
        support::decode_pcm16(&asset.body),
        support::decode_pcm16(&stereo)
    );
    studio
        .get(&format!("/assets/{digest}.wav"))
        .assert_status(404);
    studio
        .get(&format!("{prefix}/assets/{digest}.png"))
        .assert_status(404);

    let placed = studio.post_wav(
        "/place-wav?id=voice&start=2400&revision=0",
        "voice.wav",
        &mono,
    );
    placed.assert_status(200);
    assert_eq!(placed.json(), json!({"revision":1,"action":"place"}));
    let state = studio.get("/state").json();
    let voice = state["audio"]["clips"][0]["asset"].as_str().unwrap();
    assert_eq!(state["audio"]["clips"][0]["start"], 2400);
    studio
        .get(&format!("{prefix}/assets/{voice}.wav"))
        .assert_status(404);
    studio
        .get(&format!("/assets/{voice}.wav"))
        .assert_status(200);

    let nested = studio.post_wav(
        &format!("{prefix}/place-wav?id=overdub&start=4800&revision=0"),
        "mono.wav",
        &mono,
    );
    nested.assert_status(200);
    studio
        .get(&format!("{prefix}/assets/{voice}.wav"))
        .assert_status(200);
    let nested_bounce = studio.get(&format!(
        "{prefix}/bounce.wav?revision=1&start=4800&end=4801"
    ));
    nested_bounce.assert_status(200);
    assert_eq!(support::decode_pcm16(&nested_bounce.body).2, [13991, 1703]);

    let change = workspace
        .liris()
        .args([
            "audio",
            "set-clip",
            "main.json",
            "voice",
            "--gain-db",
            "-6",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        change.status.success(),
        "{}",
        String::from_utf8_lossy(&change.stderr)
    );
    studio.get("/bounce.wav?revision=1").assert_status(409);
    let bounce = studio.get("/bounce.wav?revision=2&start=2400&end=2404");
    bounce.assert_status(200);
    assert!(bounce.headers.contains("content-type: audio/wav"));
    assert!(bounce.headers.contains("attachment; filename=\"main.wav\""));
    let (channels, rate, samples) = support::decode_pcm16(&bounce.body);
    assert_eq!((channels, rate, samples.len()), (2, 48_000, 8));
    let sample = (8192.0 * 10_f64.powf(-9.0 / 20.0)).round() as i16;
    assert_eq!(&samples[..2], &[sample, sample]);

    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"move_clip","id":"voice","start":4800}
            ]}),
        )
        .assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "audio",
            "bounce",
            "main.json",
            "-",
            "--start",
            "4800",
            "--end",
            "4804",
        ])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(cli.stdout, bounce.body);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["audio"]["clips"][0]["start"],
        2400
    );
}

#[test]
fn studio_rejects_malformed_wav_requests_and_preserves_revision_and_locked_audio() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let wav = support::pulse_wav(1, 48_000);
    let before = fs::read(&studio.project).unwrap();

    for url in [
        "/place-wav",
        "/place-wav?id=voice&revision=0",
        "/place-wav?id=voice&revision=0&start=1.5",
        "/place-wav?id=voice&revision=0&start=-1",
        "/place-wav?id=voice&revision=0&start=1&%73tart=2",
        "/place-wav?id=voice&revision=0&start=1&end=2",
    ] {
        studio.post_wav(url, "", &wav).assert_status(400);
    }
    studio
        .post_wav("/import-wav", "bad.wav", b"broken WAV")
        .assert_status(422);
    studio
        .post_wav("/import-wav?path=file.wav", "", &wav)
        .assert_status(400);
    studio
        .post_wav("/place-wav?id=voice&revision=1&start=0", "", &wav)
        .assert_status(409);
    studio.get("/assets/%2fetc%2fpasswd.wav").assert_status(404);

    let host = &studio.authority;
    studio.raw(&format!(
        "POST /import-wav HTTP/1.1\r\nHost: {host}\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\n\r\n",
        wav.len()
    ), &wav).assert_status(403);
    studio.raw(&format!(
        "POST /import-wav HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\n\r\n",
        1024 * 1024 * 1024 + 1
    ), b"").assert_status(400);
    studio.raw(&format!(
        "POST /import-wav HTTP/1.1\r\nHost: {host}\r\nOrigin: http://{host}\r\nContent-Type: image/png\r\nContent-Length: {}\r\n\r\n",
        wav.len()
    ), &wav).assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), before);

    studio
        .post_wav("/place-wav?id=voice&revision=0&start=0", "", &wav)
        .assert_status(200);
    let placed = fs::read(&studio.project).unwrap();
    studio
        .post_wav("/place-wav?id=voice&revision=1&start=0", "", &wav)
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), placed);
    for query in [
        "",
        "start=0",
        "revision=%2B1",
        "revision=1&start=1.5",
        "revision=1&end=10&end=9",
    ] {
        studio
            .get(&format!("/bounce.wav?{query}"))
            .assert_status(400);
    }
    studio
        .get("/bounce.wav?revision=1&start=20&end=10")
        .assert_status(422);
    studio
        .get("/bounce.wav?revision=1&end=86400001")
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_clip","id":"voice","locked":true}
            ]}),
        )
        .assert_status(200);
    let locked = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"move_clip","id":"voice","start":2400}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), locked);
}

#[test]
fn studio_audio_batch_fades_and_splits_are_visible_to_cli_and_bounce() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post_wav(
            "/place-wav?id=voice&start=2400&revision=0",
            "tone.wav",
            &support::constant_stereo_wav(),
        )
        .assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"fade_clip","id":"voice","side":"in","length":2400,"shape":"equal-power"},
                {"op":"fade_clip","id":"voice","side":"out","length":4800,"shape":"s-curve"}
            ]}),
        )
        .assert_status(200);
    let full = studio.get("/bounce.wav?revision=2");
    full.assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"split_clip","id":"voice","new_id":"tail","at":8200}
            ]}),
        )
        .assert_status(200);

    let state = studio.get("/state").json();
    let clips = state["audio"]["clips"].as_array().unwrap();
    assert_eq!(clips.len(), 2);
    assert_eq!(
        clips[0]["fade_in"],
        json!({"length":2400,"shape":"equal-power"})
    );
    assert!(clips[0].get("fade_out").is_none());
    assert_eq!(
        clips[1]["fade_out"],
        json!({"length":4800,"shape":"s-curve"})
    );
    assert!(clips[1].get("fade_in").is_none());
    assert_eq!(clips[1]["offset"], 5800);
    assert_eq!(clips[0]["asset"], clips[1]["asset"]);
    assert_eq!(workspace.draw(&["inspect", "main.json"]), state);

    let split = studio.get("/bounce.wav?revision=3");
    split.assert_status(200);
    assert_eq!(split.body, full.body);
    let saved = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                {"op":"fade_clip","id":"tail","side":"out","length":0,"shape":"linear"},
                {"op":"split_clip","id":"voice","new_id":"tail","at":3600}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"fade_clip","id":"tail","side":"out","length":0,"shape":"linear"}
            ]}),
        )
        .assert_status(409);

    let output = workspace
        .liris()
        .args([
            "audio",
            "fade-clip",
            "main.json",
            "tail",
            "--side",
            "out",
            "--length",
            "0",
            "--if-revision",
            "3",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cleared = studio.get("/bounce.wav?revision=4&start=14399&end=14400");
    cleared.assert_status(200);
    assert_eq!(support::decode_pcm16(&cleared.body).2, support::FADE_SAMPLE);
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    let restored = studio.get("/bounce.wav?revision=5");
    restored.assert_status(200);
    assert_eq!(restored.body, split.body);
}

#[test]
fn studio_video_audio_export_matches_sample_bounce_and_validates_scope_and_revision() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let wav = support::pulse_wav(2, 48_000);
    let imported = studio.post_wav("/import-wav", "Time%20Pulse.wav", &wav);
    imported.assert_status(201);
    let info = imported.json();
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    studio
        .get(&format!("{prefix}/video.wav?revision=0"))
        .assert_status(422);
    studio.get("/video.wav?revision=0").assert_status(422);
    let timeline = |fps, frames| json!({"revision":0,"changes":[{"op":"set_timeline","fps":fps,"frames":frames}]});
    studio
        .post(&format!("{prefix}/apply"), timeline(29.97, 24))
        .assert_status(200);
    studio.post("/apply", timeline(12.0, 24)).assert_status(200);
    studio.get("/video.wav?revision=1").assert_status(422);

    let video = studio.get(&format!("{prefix}/video.wav?revision=1&from=1&to=2"));
    video.assert_status(200);
    assert!(video.headers.contains("content-type: audio/wav"));
    assert!(video.headers.contains("cache-control: no-store"));
    assert!(
        video
            .headers
            .contains("attachment; filename=\"time-pulse-video.wav\"")
    );
    let audio = studio.get(&format!(
        "{prefix}/bounce.wav?revision=1&start=1601&end=4804"
    ));
    audio.assert_status(200);
    assert_eq!(video.body, audio.body);
    assert_eq!(
        support::decode_pcm16(&video.body).2.len(),
        (4804 - 1601) * 2
    );

    let end = studio.get(&format!("{prefix}/video.wav?revision=1&from=23"));
    end.assert_status(200);
    let samples = support::decode_pcm16(&end.body).2;
    assert_eq!(samples.len(), (38438 - 36836) * 2);
    assert!(samples.iter().all(|&sample| sample == 0));

    for query in [
        "revision=1&from=2&to=1",
        "revision=1&to=24",
        "revision=1&from=4294967295",
    ] {
        studio
            .get(&format!("{prefix}/video.wav?{query}"))
            .assert_status(422);
    }
    for query in [
        "",
        "?from=1",
        "?revision=1&start=1",
        "?revision=1&end=2",
        "?revision=1&from=-1",
        "?revision=1&to=1.5",
        "?revision=1&to=4294967296",
        "?revision=1&to=1&%74o=2",
        "?revision=1&%72evision=1",
        "?revision=1&from=%",
    ] {
        studio
            .get(&format!("{prefix}/video.wav{query}"))
            .assert_status(400);
    }
    studio
        .get(&format!("{prefix}/video.wav?revision=0&to=24"))
        .assert_status(409);
    assert_eq!(studio.get(&format!("{prefix}/state")).json()["revision"], 1);
}

#[test]
fn studio_txt_import_exports_and_cli_share_revisioned_paragraphs() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let upload = |path: &str, media: &str, filename: &str, body: &[u8]| {
        studio.raw(
            &format!(
                "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: {filename}\r\nContent-Length: {1}\r\n\r\n",
                studio.authority, body.len(),
            ),
            body,
        )
    };

    studio.get("/export.txt?revision=0").assert_status(422);
    let input = "Morning light\r\nThe ridge glows.\r\n\r\nA café by the lake 🏔\r\n";
    let imported = upload(
        "/import-txt",
        "text/plain; charset=utf-8",
        "Draft%20notes.TXT",
        input.as_bytes(),
    );
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Draft notes");
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let get = |path: &str| studio.get(&format!("{prefix}{path}"));
    let state = get("/state").json();
    assert_eq!(state["revision"], 0);
    assert_eq!(state["docs"]["paragraphs"].as_array().unwrap().len(), 5);
    assert_eq!(state["docs"]["paragraphs"][4]["text"], "");
    let text = get("/export.txt?revision=0");
    text.assert_status(200);
    assert!(
        text.headers
            .contains("content-type: text/plain; charset=utf-8")
    );
    assert!(text.headers.contains("content-disposition: attachment;"));
    assert!(text.headers.contains("draft-notes.txt"));
    assert_eq!(text.text(), input);

    let style = studio.post(
        &format!("{prefix}/apply"),
        json!({"revision":0,"changes":[
            {"op":"set_paragraph","id":"p-1","style":"heading-1"},
            {"op":"set_paragraph","id":"p-4","style":"quote"}
        ]}),
    );
    style.assert_status(200);
    let md = get("/export.md?revision=1");
    md.assert_status(200);
    assert!(
        md.headers
            .contains("content-type: text/markdown; charset=utf-8")
    );
    assert!(md.headers.contains("draft-notes.md"));
    assert_eq!(
        md.text(),
        "# Morning light\n\nThe ridge glows.\n\n> A café by the lake 🏔\n"
    );
    let setup = get("/setup").json();
    let output = workspace
        .liris()
        .args([
            "docs",
            "set-paragraph",
            setup["project"].as_str().unwrap(),
            "p-2",
            "--text",
            "Clouds roll in.",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    get("/export.md?revision=1").assert_status(409);
    let new_text = get("/export.txt?revision=2");
    new_text.assert_status(200);
    assert_eq!(
        new_text.text(),
        input.replace("The ridge glows.", "Clouds roll in.")
    );
    studio.get("/export.txt?revision=0").assert_status(422);
    for query in [
        "",
        "revision=-1",
        "revision=2&revision=2",
        "revision=2&extra=1",
    ] {
        get(&format!("/export.txt?{query}")).assert_status(400);
    }
    upload("/import-txt", "text/html", "draft.txt", b"Hello").assert_status(400);
    upload("/import-txt", "text/plain", "draft.txt", &[0xff]).assert_status(422);
    studio.raw(
        &format!("POST /import-txt HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: text/plain\r\nContent-Length: 1048577\r\n\r\n", studio.authority),
        b"",
    ).assert_status(400);
    studio.raw(
        &format!("POST /import-txt HTTP/1.1\r\nHost: {}\r\nContent-Type: text/plain\r\nContent-Length: 0\r\n\r\n", studio.authority),
        b"",
    ).assert_status(403);
    upload(
        &format!("{prefix}/import-txt"),
        "text/plain",
        "draft.txt",
        b"Hello",
    )
    .assert_status(404);

    let empty = upload("/import-txt", "text/plain", "empty.txt", b"");
    empty.assert_status(201);
    let empty_info = empty.json();
    let empty_prefix = empty_info["url"].as_str().unwrap().trim_end_matches('/');
    let empty_text = studio.get(&format!("{empty_prefix}/export.txt?revision=0"));
    empty_text.assert_status(200);
    assert!(empty_text.body.is_empty());
    let empty_md = studio.get(&format!("{empty_prefix}/export.md?revision=0"));
    empty_md.assert_status(200);
    assert_eq!(empty_md.text(), "\n");
}

#[test]
fn studio_docx_downloads_and_imports_share_saved_paragraphs() {
    const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
    let workspace = Workspace::new();
    let docs = |args: &[&str]| {
        let output = workspace.liris().arg("docs").args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    docs(&["new", "main.json"]);
    docs(&[
        "add-paragraph",
        "main.json",
        "title",
        "--text",
        "Heading & <weather>\t ",
        "--style",
        "heading-1",
    ]);
    docs(&["export", "main.json", "initial.docx", "--format", "docx"]);
    let initial = fs::read(workspace.0.join("initial.docx")).unwrap();
    let help = workspace
        .liris()
        .args(["studio", "api", "docs_routes", "sculpt_routes"])
        .output()
        .unwrap();
    assert!(help.status.success());
    let help = serde_json::from_slice::<Value>(&help.stdout).unwrap();
    assert_eq!(help["docs_routes"]["docx_media_type"], DOCX);
    assert_eq!(
        help["docs_routes"]["maximum_docx_upload_bytes"],
        16 * 1024 * 1024
    );
    let studio = workspace.serve(&["main.json"]);
    let upload = |path: &str, media: &str, body: &[u8], length: usize| {
        studio.raw(&format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: Field%20notes.DOCX\r\nContent-Length: {length}\r\n\r\n",
            studio.authority,
        ), body)
    };
    let exported = studio.get("/export.docx?revision=1");
    exported.assert_status(200);
    assert!(exported.headers.contains(&format!("content-type: {DOCX}")));
    assert!(
        exported
            .headers
            .contains("content-disposition: attachment; filename=\"main.docx\"")
    );
    assert!(exported.headers.contains("x-content-type-options: nosniff"));
    assert!(exported.headers.contains("cache-control: no-store"));
    assert_eq!(exported.body, initial);
    studio.raw(
        &format!(
            "GET /export.docx?revision=1 HTTP/1.1\r\nHost: {}\r\nOrigin: http://example.org\r\n\r\n",
            studio.authority,
        ),
        b"",
    ).assert_status(403);
    let imported = upload("/import-docx", DOCX, &initial, initial.len());
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Field notes");
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let get = |path: &str| studio.get(&format!("{prefix}{path}"));
    let state = get("/state").json();
    assert_eq!(
        state["docs"]["paragraphs"],
        json!([
            {"id":"p-1","text":"Heading & <weather>\t ","style":"heading-1"}
        ])
    );
    let path = get("/setup").json()["project"].as_str().unwrap().to_owned();
    docs(&[
        "set-paragraph",
        &path,
        "p-1",
        "--text",
        "Revision two",
        "--style",
        "quote",
        "--if-revision",
        "0",
    ]);
    get("/export.docx?revision=0").assert_status(409);
    let changed = get("/export.docx?revision=1");
    changed.assert_status(200);
    assert!(changed.headers.contains("filename=\"field-notes.docx\""));
    assert_ne!(changed.body, initial);
    fs::write(workspace.0.join("changed.docx"), changed.body).unwrap();
    docs(&["import", "changed.json", "changed.docx"]);
    assert_eq!(
        docs(&["inspect", "changed.json", "p-1"]),
        json!({
            "id":"p-1","text":"Revision two","style":"quote"
        })
    );
    assert_eq!(studio.get("/export.docx?revision=1").body, initial);

    for query in ["", "?revision=-1", "?revision=1&revision=1", "?board=main"] {
        get(&format!("/export.docx{query}")).assert_status(400);
    }
    upload("/import-docx", "application/zip", &initial, initial.len()).assert_status(400);
    upload("/import-docx", DOCX, b"", 0).assert_status(400);
    upload("/import-docx", DOCX, b"", 16 * 1024 * 1024 + 1).assert_status(400);
    upload("/import-docx", DOCX, b"Not a DOCX", 10).assert_status(422);
    upload(
        &format!("{prefix}/import-docx"),
        DOCX,
        &initial,
        initial.len(),
    )
    .assert_status(404);
    studio.raw(&format!(
        "POST /import-docx HTTP/1.1\r\nHost: {}\r\nContent-Type: {DOCX}\r\nContent-Length: 0\r\n\r\n",
        studio.authority,
    ), b"").assert_status(403);
}

#[test]
fn studio_obj_routes_share_revisioned_meshes_with_cli() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let help = workspace
        .liris()
        .args(["studio", "api", "docs_routes", "sculpt_routes"])
        .output()
        .unwrap();
    assert!(help.status.success());
    let help = serde_json::from_slice::<Value>(&help.stdout).unwrap();
    assert_eq!(
        help["sculpt_routes"]["scene"]["edit"],
        "POST [PROJECT_PREFIX]/apply"
    );
    assert!(help["docs_routes"].get("sculpt_routes").is_none());
    assert!(
        help["sculpt_routes"]["lighting"]["environment"]
            .as_str()
            .is_some_and(|route| route.contains("/sculpt-environment?revision="))
    );
    assert_eq!(
        help["sculpt_routes"]["maximum_upload_bytes"],
        8 * 1024 * 1024
    );
    let studio = workspace.serve(&["main.json"]);
    let request_obj = |path: &str, media: &str, body: &[u8], length: usize| {
        studio.raw(&format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: Stone%20peak.OBJ\r\nContent-Length: {length}\r\n\r\n",
            studio.authority,
        ), body)
    };
    let obj = support::TRIANGLE_OBJ;
    studio.get("/mesh.json?revision=0").assert_status(422);
    let imported = request_obj("/import-obj", "text/plain; charset=utf-8", obj, obj.len());
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Stone peak");
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let get = |path: &str| studio.get(&format!("{prefix}{path}"));
    let state = get("/state").json();
    assert_eq!(state["sculpt"]["summary"]["triangles"], 1);
    assert!(state["sculpt"].get("positions").is_none());
    let mesh = get("/mesh.json?revision=0");
    mesh.assert_status(200);
    assert_eq!(mesh.json()["triangles"], json!([[0, 1, 2]]));
    assert!(mesh.json().get("mesh").is_none());
    assert!(mesh.headers.contains("content-type: application/json"));
    assert!(mesh.headers.contains("cache-control: no-store"));
    let exported = get("/export.obj?revision=0");
    exported.assert_status(200);
    assert!(exported.headers.contains("content-type: model/obj"));
    assert!(
        exported
            .headers
            .contains("content-disposition: attachment; filename=\"stone-peak.obj\"")
    );
    assert!(exported.headers.contains("x-content-type-options: nosniff"));
    let project = get("/setup").json()["project"].as_str().unwrap().to_owned();
    let cli = workspace
        .liris()
        .args(["sculpt", "export", &project, "-"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(exported.body, cli.stdout);

    let edited = studio.post(
        &format!("{prefix}/apply"),
        json!({"revision":0,"changes":[
            {"op":"set_mesh","y":4,"rotate_x":90}
        ]}),
    );
    edited.assert_status(200);
    get("/mesh.json?revision=0").assert_status(409);
    get("/export.obj?revision=0").assert_status(409);
    let cli = workspace
        .liris()
        .args(["sculpt", "mesh", &project])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(
        get("/mesh.json?revision=1").json(),
        serde_json::from_slice::<Value>(&cli.stdout).unwrap()
    );
    assert_ne!(get("/export.obj?revision=1").body, exported.body);

    let place = |revision| {
        request_obj(
            &format!("/place-obj?revision={revision}"),
            "text/plain",
            obj,
            obj.len(),
        )
    };
    let mut statuses = thread::scope(|scope| {
        let first = scope.spawn(|| place(0).status);
        let second = scope.spawn(|| place(0).status);
        [first.join().unwrap(), second.join().unwrap()]
    });
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 409]);
    place(1).assert_status(422);
    studio.get("/mesh.json?revision=1").assert_status(200);
    studio.get("/export.obj?revision=1").assert_status(200);
    assert_eq!(studio.get("/state").json()["sculpt"], state["sculpt"]);
    assert_eq!(get("/state").json()["sculpt"]["transform"]["y"], 4.0);

    for query in ["", "?revision=-1", "?revision=1&revision=1", "?name=mesh"] {
        get(&format!("/mesh.json{query}")).assert_status(400);
        request_obj(&format!("/place-obj{query}"), "text/plain", obj, obj.len()).assert_status(400);
    }
    request_obj("/import-obj", "model/obj", obj, obj.len()).assert_status(400);
    request_obj("/import-obj", "text/plain", b"", 0).assert_status(400);
    request_obj("/import-obj", "text/plain", b"", 8 * 1024 * 1024 + 1).assert_status(400);
    request_obj(
        "/import-obj",
        "text/plain",
        b"v 0 0 0\nf 1 2 3\n",
        b"v 0 0 0\nf 1 2 3\n".len(),
    )
    .assert_status(422);
    request_obj(
        &format!("{prefix}/import-obj"),
        "text/plain",
        obj,
        obj.len(),
    )
    .assert_status(404);
    studio.raw(
        &format!("GET /mesh.json?revision=1 HTTP/1.1\r\nHost: {}\r\nOrigin: http://example.org\r\n\r\n", studio.authority),
        b"",
    ).assert_status(403);
}

#[test]
fn studio_sculpt_png_is_revisioned_and_matches_cli_bytes() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.get("/sculpt.png?revision=0").assert_status(422);
    let obj = support::TRIANGLE_OBJ;
    let imported = studio.raw(
        &format!(
            "POST /import-obj HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: text/plain\r\nX-Liris-Filename: Triangle.OBJ\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, obj.len(),
        ),
        obj,
    );
    imported.assert_status(201);
    let info = imported.json();
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let get = |path: &str| studio.get(&format!("{prefix}{path}"));
    let project_name = get("/setup").json()["project"].as_str().unwrap().to_owned();
    let project = PathBuf::from(&project_name);
    let before = fs::read(&project).unwrap();
    let flags = [
        "--width",
        "144",
        "--height",
        "100",
        "--view",
        "wire",
        "--projection",
        "perspective",
        "--yaw",
        "21.5",
        "--pitch",
        "-5.5",
        "--zoom",
        "2",
        "--background",
        "#124578",
    ];
    let query = "width=144&height=100&view=wire&projection=perspective&yaw=21.5&pitch=-5.5&zoom=2&background=%23124578";
    let png = get(&format!("/sculpt.png?revision=0&{query}"));
    png.assert_status(200);
    assert!(png.headers.contains("content-type: image/png"));
    assert!(
        png.headers
            .contains("content-disposition: attachment; filename=\"triangle.png\"")
    );
    assert!(png.headers.contains("cache-control: no-store"));
    let cli = workspace
        .liris()
        .args(["sculpt", "render", &project_name, "-"])
        .args(flags)
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(png.body, cli.stdout);
    assert_eq!(fs::read(&project).unwrap(), before);

    for invalid in [
        "",
        "?width=144",
        "?revision=-1",
        "?revision=0&revision=0",
        "?revision=0&width=200&%77idth=300",
        "?revision=0&height=1.5",
        "?revision=0&width=4096&height=4096",
        "?revision=0&view=solid",
        "?revision=0&projection=foo",
        "?revision=0&yaw=NaN",
        "?revision=0&pitch=91",
        "?revision=0&zoom=13",
        "?revision=0&background=%23abc",
        "?revision=0&background=%ZZ",
        "?revision=0&frame=oops",
        "?revision=0&",
    ] {
        get(&format!("/sculpt.png{invalid}")).assert_status(400);
    }

    studio
        .post(
            &format!("{prefix}/apply"),
            json!({"revision": 0, "changes": [
                {"op":"set_mesh","rotate_y":60}
            ]}),
        )
        .assert_status(200);
    get(&format!("/sculpt.png?revision=0&{query}")).assert_status(409);
    get("/sculpt.png?revision=1&frame=0").assert_status(422);
    let revised = get(&format!("/sculpt.png?revision=1&{query}"));
    revised.assert_status(200);
    assert_ne!(revised.body, png.body);
    studio.get("/sculpt.png?revision=0").assert_status(422);
    studio.raw(
        &format!("GET {prefix}/sculpt.png?revision=1 HTTP/1.1\r\nHost: {}\r\nOrigin: http://example.org\r\n\r\n", studio.authority),
        b"",
    ).assert_status(403);
}

#[test]
fn studio_texture_query_preserves_material_names_and_shares_cli_assets() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let material = "Café + Stone & Sand";
    let obj = String::from_utf8(support::TRIANGLE_OBJ.to_vec())
        .unwrap()
        .replace("usemtl Stone", &format!("usemtl {material}"));
    let imported = studio.raw(
        &format!(
            "POST /import-obj HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: text/plain\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, obj.len(),
        ),
        obj.as_bytes(),
    );
    imported.assert_status(201);
    let info = imported.json();
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let get = |path: &str| studio.get(&format!("{prefix}{path}"));
    let post_png = |query: &str, bytes: &[u8]| {
        studio.post_png(&format!("{prefix}/set-texture{query}"), "base.png", bytes)
    };
    let red = support::photo_png([230, 30, 45, 255]);
    let blue = support::photo_png([26, 39, 231, 255]);
    let query = "material=Caf%C3%A9+%2B+Stone+%26+Sand&tile=1001";
    studio.raw(
        &format!(
            "POST {prefix}/set-texture?revision=0&{query} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: image/png\r\nContent-Length: {1}\r\n\r\n",
            studio.authority,
            liris::PNG_IMPORT_MAX_BYTES + 1,
        ),
        b"",
    ).assert_status(400);
    studio.raw(
        &format!(
            "POST {prefix}/set-texture?revision=0&{query} HTTP/1.1\r\nHost: {}\r\nContent-Type: image/png\r\nContent-Length: 0\r\n\r\n",
            studio.authority,
        ),
        b"",
    ).assert_status(403);
    let placed = post_png(&format!("?revision=0&{query}"), &red);
    placed.assert_status(200);
    assert_eq!(placed.json(), json!({"revision":1,"action":"set-texture"}));
    let state = get("/state").json();
    let texture = &state["sculpt"]["textures"][0];
    assert_eq!(texture["material"], material);
    assert_eq!(texture["tile"], 1001);
    let asset = texture["asset"].as_str().unwrap();
    let url = format!("/assets/{asset}.png");
    let loaded = get(&url);
    loaded.assert_status(200);
    studio.get(&url).assert_status(404);
    assert!(loaded.headers.contains("content-type: image/png"));
    let path = get("/setup").json()["project"].as_str().unwrap().to_owned();
    let cli = workspace
        .liris()
        .args([
            "sculpt",
            "export-texture",
            &path,
            "-",
            "--material",
            material,
            "--tile",
            "1001",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, loaded.body);
    let rendered = get("/sculpt.png?revision=1&view=color&width=96&height=96");
    rendered.assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "sculpt", "render", &path, "-", "--view", "color", "--width", "96", "--height", "96",
        ])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(cli.stdout, rendered.body);

    post_png(&format!("?revision=0&{query}"), &blue).assert_status(409);
    for invalid in [
        "",
        "?revision=1&material=Caf%XY&tile=1001",
        "?revision=1&material=%ff&tile=1001",
        "?revision=1&material=%20Stone&tile=1001",
        "?revision=1&material=Stone%0A&tile=1001",
        "?revision=1&material=Stone&tile=+1001",
        "?revision=1&material=Stone&tile=999",
        "?revision=1&material=Stone&tile=1001.0",
        "?revision=1&material=Stone&tile=4294967296",
        "?revision=1&material=Stone&%6Daterial=Stone&tile=1001",
        "?revision=1&revision=1&material=Stone&tile=1001",
        "?revision=1&material=Stone&tile=1001&unknown=1",
    ] {
        post_png(invalid, &blue).assert_status(400);
    }
    post_png(&format!("?revision=1&{query}"), b"invalid png").assert_status(422);
    post_png(
        "?revision=1&material=Caf%C3%A9+%2B+Stone+%26+Sand&tile=1002",
        &blue,
    )
    .assert_status(422);
    assert_eq!(get("/state").json(), state);
    post_png(
        "?revision=1&material=Caf%C3%A9%20%2b%20Stone%20%26%20Sand&tile=1001",
        &blue,
    )
    .assert_status(200);
    get("/sculpt.png?revision=1&view=color").assert_status(409);
    let changed = get("/sculpt.png?revision=2&view=color&width=96&height=96");
    changed.assert_status(200);
    assert_ne!(changed.body, rendered.body);

    studio
        .post(
            &format!("{prefix}/apply"),
            json!({"revision":2,"changes":[
                {"op":"remove_texture","material":material,"tile":1001}
            ]}),
        )
        .assert_status(200);
    assert!(
        get("/state").json()["sculpt"]["textures"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );
    studio
        .post(&format!("{prefix}/undo"), json!({"revision":3}))
        .assert_status(200);
    assert_eq!(
        get("/sculpt.png?revision=4&view=color&width=96&height=96").body,
        changed.body
    );
}

#[test]
fn studio_accepts_fractional_new_board_dimensions_and_scales_frame_exports() {
    use resvg::tiny_skia::Pixmap;
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    for width in [json!(0.9), json!(4294967295.5), json!("31.25"), json!(null)] {
        studio
            .post(
                "/new",
                json!({"name":"Invalid","width":width,"height":20.25}),
            )
            .assert_status(400);
    }
    let new = studio.post(
        "/new",
        json!({"name":"Fractional","width":31.25,"height":20.25}),
    );
    new.assert_status(201);
    let info = new.json();
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let get = |uri: &str| studio.get(&format!("{prefix}{uri}"));
    let state = get("/state").json();
    assert_eq!(state["width"], 31.25);
    assert_eq!(state["height"], 20.25);
    studio.post(&format!("{prefix}/apply"), json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"shape","x":0,"y":0,"width":19.75,"height":11.25},
        {"op":"add_board","id":"detail","name":"Detail","x":0.25,"y":0.125,"width":19.75,"height":11.25},
        {"op":"set_timeline","fps":12,"frames":2},
        {"op":"set_key","id":"shape","frame":0,"x":0},
        {"op":"set_key","id":"shape","frame":1,"x":1}
    ]})).assert_status(200);
    let svg = get("/export.svg?board=detail");
    svg.assert_status(200);
    assert!(svg.text().contains(r#"viewBox="0.25 0.125 19.75 11.25""#));
    let reopened = studio.raw(
        &format!(
            "POST /import HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: image/svg+xml\r\nContent-Length: {1}\r\n\r\n",
            studio.authority,
            svg.body.len(),
        ),
        &svg.body,
    );
    reopened.assert_status(201);
    let reopened_info = reopened.json();
    let reopened_state = studio
        .get(&format!("{}state", reopened_info["url"].as_str().unwrap()))
        .json();
    let main = &reopened_state["artboards"][0];
    assert_eq!(main["x"], 0.25);
    assert_eq!(main["y"], 0.125);
    assert_eq!(main["width"], 19.75);
    assert_eq!(main["height"], 11.25);
    assert_eq!(reopened_state["layers"][0]["x"].as_f64(), Some(0.0));
    assert_eq!(reopened_state["layers"][0]["y"].as_f64(), Some(0.0));

    let original_png = get("/export.png?board=detail&scale=2");
    original_png.assert_status(200);
    let reopened_png = studio.get(&format!(
        "{}export.png?scale=2",
        reopened_info["url"].as_str().unwrap(),
    ));
    reopened_png.assert_status(200);
    assert_eq!(reopened_png.body, original_png.body);

    let png = get("/export.png?board=detail&scale=2&frame=1");
    png.assert_status(200);
    let pixmap = Pixmap::decode_png(&png.body).unwrap();
    assert_eq!((pixmap.width(), pixmap.height()), (40, 23));
    let apng = get("/export.apng?revision=1&board=detail&scale=2&from=0&to=1");
    apng.assert_status(200);
    let (_, frames) = support::read_apng(&apng.body);
    assert_eq!(frames.len(), 2);
    assert!(frames.iter().all(|frame| frame.size == (40, 23)));

    studio.post(
        &format!("{prefix}/apply"),
        json!({"revision":1,"changes":[{"op":"set_board","id":"detail","width":19.25,"height":11.75}]}),
    ).assert_status(200);
    assert_eq!(get("/state").json()["artboards"][1]["width"], 19.25);
    let resized = get("/export.png?board=detail&scale=2&frame=1");
    resized.assert_status(200);
    let pixmap = Pixmap::decode_png(&resized.body).unwrap();
    assert_eq!((pixmap.width(), pixmap.height()), (39, 24));
    get("/export.apng?revision=1&board=detail&scale=2").assert_status(409);
    studio
        .post(
            &format!("{prefix}/apply"),
            json!({"revision":2,"changes":[{"op":"set_board","id":"detail","height":0.8}]}),
        )
        .assert_status(422);
    assert_eq!(get("/state").json()["revision"], 2);
}

#[test]
fn studio_layer_names_and_blends_match_cli_and_fail_atomically() {
    use resvg::tiny_skia::Pixmap;

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let work = studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","id":"back","kind":"rectangle","x":0,"y":0,"width":32,"height":32,"fill":"#c86432"},
        {"op":"create","id":"front","kind":"rectangle","x":0,"y":0,"width":32,"height":32,"fill":"#64c8f0"},
        {"op":"create","id":"hidden","kind":"rectangle","x":0,"y":0,"width":32,"height":32,"visible":false},
        {"op":"group","id":"group","members":["front","hidden"]},
        {"op":"set","id":"front","blend":"multiply","name":"雪 & <mark>"},
    ]}));
    work.assert_status(200);
    let edited = studio.get("/state").json();
    assert_eq!(edited["layers"][1]["name"], "雪 & <mark>");
    assert_eq!(edited["layers"][1]["blend"], "multiply");
    let render = studio.get("/export.png");
    render.assert_status(200);
    let pixel = Pixmap::decode_png(&render.body)
        .unwrap()
        .pixel(4, 4)
        .unwrap();
    assert_eq!(pixel.alpha(), 255);
    for (actual, expected) in [pixel.red(), pixel.green(), pixel.blue()]
        .into_iter()
        .zip([78u8, 78, 47])
    {
        assert!(actual.abs_diff(expected) <= 1);
    }
    let cli = workspace
        .liris()
        .args([
            "photo",
            "set",
            "main.json",
            "group",
            "--name",
            "007",
            "--blend",
            "normal",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let isolated = studio.get("/state").json();
    assert_eq!(isolated["groups"][0]["name"], "007");
    assert_eq!(isolated["groups"][0]["blend"], "normal");
    let exported = studio.get("/export.png");
    let pixel = Pixmap::decode_png(&exported.body)
        .unwrap()
        .pixel(4, 4)
        .unwrap();
    assert_eq!(
        [pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()],
        [100, 200, 240, 255]
    );
    let same = workspace
        .liris()
        .args(["draw", "render", "main.json", "-"])
        .output()
        .unwrap();
    assert!(same.status.success());
    assert_eq!(same.stdout, exported.body);

    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"set","id":"group","name":"stale"}]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"set","id":"group","name":"changes would rollback","opacity":0.25},
                {"op":"set","id":"front","blend":"pass-through"}
            ]}),
        )
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[{"op":"set","id":"front","name":"control\u{7f}"}]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), isolated);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png").body, render.body);
    studio
        .post("/redo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png").body, exported.body);
}

#[test]
fn studio_photoshop_upload_and_download_preserve_layers_and_guard_revisions() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let photo = |args: &[&str]| {
        let output = workspace.liris().arg("photo").args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    photo(&[
        "new",
        "source.json",
        "--width",
        "33",
        "--height",
        "13",
        "--background",
        "#305161",
    ]);
    photo(&["add-mask", "source.json", "image"]);
    photo(&["set", "source.json", "image", "--name", "Paper 雪"]);
    let studio = workspace.serve(&["main.json"]);
    let media = "image/vnd.adobe.photoshop";
    for (format, version) in [("psd", 1), ("psb", 2)] {
        let bytes = photo(&["export", "source.json", "-", "--format", format]);
        let upload = |path: &str, content_type: &str| {
            studio.raw(&format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {content_type}\r\nX-Liris-Filename: Night%20Sky.{format}\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, bytes.len(),
        ), &bytes)
        };
        upload(&format!("/import-{format}?unexpected=1"), media).assert_status(400);
        upload(&format!("/import-{format}"), "image/png").assert_status(400);
        let imported = upload(&format!("/import-{format}"), media);
        imported.assert_status(201);
        let info = imported.json();
        assert_eq!(info["name"], "Night Sky");
        let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
        let state = studio.get(&format!("{prefix}/state")).json();
        assert_eq!(state["revision"], 0);
        assert_eq!(state["layers"][0]["name"], "Paper 雪");
        assert_eq!(state["layers"][0]["raster"]["mask"]["enabled"], true);
        studio
            .get(&format!("{prefix}/export.{format}?revision=5"))
            .assert_status(409);
        studio
            .get(&format!("{prefix}/export.{format}"))
            .assert_status(400);
        let download = studio.get(&format!("{prefix}/export.{format}?revision=0"));
        download.assert_status(200);
        assert!(download.headers.contains(&format!("content-type: {media}")));
        assert!(
            download
                .headers
                .contains(&format!("filename=\"night-sky.{format}\""))
        );
        assert!(download.headers.contains("x-content-type-options: nosniff"));
        assert_eq!(&download.body[..6], &[b'8', b'B', b'P', b'S', 0, version]);
        assert_eq!(download.body, bytes);
    }
}

#[test]
fn studio_openraster_import_export_is_project_scoped_and_revision_guarded() {
    const ORA: &str = "image/openraster";
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    workspace.draw(&[
        "create",
        "main.json",
        "rectangle",
        "blocked",
        "--x",
        "0",
        "--y",
        "0",
        "--width",
        "4",
        "--height",
        "4",
    ]);
    fs::write(
        workspace.0.join("source.png"),
        support::photo_png([40, 214, 131, 255]),
    )
    .unwrap();
    let photo = |args: &[&str]| {
        let output = workspace.liris().arg("photo").args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    photo(&["import", "source.json", "source.png", "--id", "source"]);
    photo(&["set", "source.json", "source", "--name", "雪 & ink"]);
    let bytes = photo(&["export", "source.json", "-", "--format", "ora"]);
    let studio = workspace.serve(&["main.json"]);
    studio.get("/export.ora?revision=1").assert_status(422);
    let upload = |path: &str, media: &str, data: &[u8], length: usize| {
        studio.raw(&format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: Winter%20ink.ORA\r\nContent-Length: {length}\r\n\r\n",
            studio.authority,
        ), data)
    };
    let imported = upload("/import-ora", ORA, &bytes, bytes.len());
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Winter ink");
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let get = |uri: &str| studio.get(&format!("{prefix}{uri}"));
    let initially = get("/state").json();
    assert_eq!(initially["revision"], 0);
    assert_eq!(initially["layers"][0]["name"], "雪 & ink");
    let project = get("/setup").json()["project"].as_str().unwrap().to_owned();
    let before = fs::read(&project).unwrap();
    let attachment = get("/export.ora?revision=0");
    attachment.assert_status(200);
    assert!(
        attachment
            .headers
            .contains("content-type: image/openraster")
    );
    assert!(
        attachment
            .headers
            .contains("content-disposition: attachment; filename=\"winter-ink.ora\"")
    );
    assert!(
        attachment
            .headers
            .contains("x-content-type-options: nosniff")
    );
    assert_eq!(
        attachment.body,
        photo(&["export", &project, "-", "--format", "ora"])
    );
    assert_eq!(fs::read(&project).unwrap(), before);

    let id = initially["layers"][0]["id"].as_str().unwrap();
    photo(&[
        "set",
        &project,
        id,
        "--name",
        "different",
        "--if-revision",
        "0",
    ]);
    get("/export.ora?revision=0").assert_status(409);
    let updated = get("/export.ora?revision=1");
    updated.assert_status(200);
    assert_ne!(updated.body, attachment.body);
    assert_eq!(
        updated.body,
        photo(&["export", &project, "-", "--format", "ora"])
    );

    for query in [
        "",
        "?revision=-1",
        "?revision=1&revision=1",
        "?revision=1&board=main",
    ] {
        get(&format!("/export.ora{query}")).assert_status(400);
    }
    upload("/import-ora", "application/zip", &bytes, bytes.len()).assert_status(400);
    upload("/import-ora", ORA, b"bad", 3).assert_status(422);
    upload("/import-ora", ORA, b"", liris::ORA_MAX_BYTES + 1).assert_status(400);
    upload("/import-ora?mode=other", ORA, &bytes, bytes.len()).assert_status(400);
    upload(&format!("{prefix}/import-ora"), ORA, &bytes, bytes.len()).assert_status(404);
}

#[test]
fn studio_applies_and_exports_gradient_fills_with_shared_history() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let linear = json!({"kind":"linear","x1":2,"y1":0,"x2":18,"y2":0,"units":"userSpaceOnUse","spread":"repeat",
        "transform":[1,0,0,1,1,0],
        "stops":[{"offset":0,"color":"#cc2244"},{"offset":1,"color":"#2233ee","opacity":0.75}]});
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","id":"field","kind":"rectangle","x":0,"y":0,"width":32,"height":16,"gradient":linear}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    let layer = &state["layers"][0];
    assert_eq!(layer["fill"], "#cc2244");
    assert_eq!(layer["gradient"]["units"], "userSpaceOnUse");
    assert_eq!(layer["gradient"]["spread"], "repeat");
    let svg = studio.get("/export.svg");
    svg.assert_status(200);
    let xml = roxmltree::Document::parse(svg.text()).unwrap();
    let gradient = xml
        .descendants()
        .find(|node| node.has_tag_name("linearGradient"))
        .unwrap();
    assert_eq!(gradient.attribute("gradientUnits"), Some("userSpaceOnUse"));
    assert_eq!(gradient.attribute("spreadMethod"), Some("repeat"));
    assert_eq!(
        gradient.attribute("gradientTransform"),
        Some("matrix(1 0 0 1 1 0)")
    );
    let png = studio.get("/export.png");
    png.assert_status(200);
    let cli = workspace
        .liris()
        .args(["draw", "render", "main.json", "-"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(cli.stdout, png.body);

    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set","id":"field","fill":"none"}]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set","id":"field","name":"must rollback"},
                {"op":"set","id":"field","fill":"none","gradient":linear}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), state);

    let output = workspace
        .liris()
        .args([
            "draw",
            "set",
            "main.json",
            "field",
            "--fill",
            "none",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let update = studio.get("/state").json();
    assert_eq!(update["layers"][0]["fill"], "none");
    assert!(update["layers"][0].get("gradient").is_none());
    assert_ne!(studio.get("/export.png").body, png.body);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png").body, png.body);
}

#[test]
fn studio_stroke_style_batches_match_cli_scaled_previews_and_preserve_history() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let style =
        json!({"cap":"round","join":"bevel","dashes":[4,3,2],"dash_offset":-1,"scaling":"fixed"});
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","id":"line","kind":"path","x":8,"y":8,"width":24,"height":12,
        "d":"M 0 10 L 11 0 L 24 10","fill":"none","stroke":"#2f65a9","stroke_width":4,"stroke_style":style}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    let saved = &state["layers"][0]["stroke_style"];
    assert_eq!(saved["cap"], "round");
    assert_eq!(saved["scaling"], "fixed");
    assert_eq!(saved["join"], "bevel");
    assert_eq!(saved["dash_offset"].as_f64(), Some(-1.0));
    let values: Vec<f64> = saved["dashes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_f64().unwrap())
        .collect();
    assert_eq!(values, [4.0, 3.0, 2.0, 4.0, 3.0, 2.0]);

    let svg = studio.get("/export.svg");
    svg.assert_status(200);
    let xml = roxmltree::Document::parse(svg.text()).unwrap();
    let path = xml
        .descendants()
        .find(|node| node.attribute("id") == Some("line"))
        .unwrap();
    assert_eq!(path.attribute("stroke-linecap"), Some("round"));
    assert_eq!(path.attribute("vector-effect"), Some("non-scaling-stroke"));
    assert_eq!(path.attribute("stroke-linejoin"), Some("bevel"));
    assert_eq!(path.attribute("stroke-dashoffset"), Some("-1"));
    assert!(path.attribute("stroke-dasharray").is_some());

    let png = studio.get("/export.png?scale=2");
    png.assert_status(200);
    let cli = workspace
        .liris()
        .args(["draw", "render", "main.json", "-", "--scale", "2"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(cli.stdout, png.body);

    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set","id":"line","name":"would be renamed"},
                {"op":"set","id":"line","stroke_style":{"scaling":true}}
            ]}),
        )
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set","id":"line","stroke_style":{}}
            ]}),
        )
        .assert_status(409);
    assert_eq!(studio.get("/state").json(), state);

    let output = workspace
        .liris()
        .args([
            "draw",
            "set",
            "main.json",
            "line",
            "--stroke-style",
            "{}",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        studio.get("/state").json()["layers"][0]
            .get("stroke_style")
            .is_none()
    );
    assert_ne!(studio.get("/export.png?scale=2").body, png.body);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png?scale=2").body, png.body);
}

#[test]
fn studio_transform_keys_flip_and_collapse_scaled_frames_and_share_cli_edits() {
    use resvg::tiny_skia::Pixmap;

    let workspace = Workspace::new();
    workspace.draw(&["new", "main.json", "--width", "144", "--height", "96"]);
    let studio = workspace.serve(&["main.json"]);
    let edit = studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"badge","x":40,"y":25,"width":16,"height":10,"fill":"#ff6535"},
        {"op":"set_timeline","fps":12,"frames":5},
        {"op":"set_key","id":"badge","frame":0,"scale_x":1,"anchor_x":0,"anchor_y":0},
        {"op":"set_key","id":"badge","frame":4,"scale_x":-1}
    ]}));
    edit.assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(
        state["layers"][0]["keyframes"][1]["scale_x"].as_f64(),
        Some(-1.0)
    );
    assert!(state["layers"][0].get("motion").is_none());
    let frame = |index| {
        let reply = studio.get(&format!("/export.png?scale=2&frame={index}"));
        reply.assert_status(200);
        reply.body
    };
    let normal = frame(0);
    let flipped = frame(4);
    let collapsed = frame(2);
    let normal_pixels = Pixmap::decode_png(&normal).unwrap();
    let flipped_pixels = Pixmap::decode_png(&flipped).unwrap();
    assert_eq!(
        (flipped_pixels.width(), flipped_pixels.height()),
        (288, 192)
    );
    assert_eq!(normal_pixels.pixel(82, 52).unwrap().alpha(), 255);
    assert_eq!(normal_pixels.pixel(50, 52).unwrap().alpha(), 0);
    assert_eq!(flipped_pixels.pixel(50, 52).unwrap().alpha(), 255);
    assert_eq!(flipped_pixels.pixel(82, 52).unwrap().alpha(), 0);
    assert!(
        Pixmap::decode_png(&collapsed)
            .unwrap()
            .data()
            .iter()
            .all(|&byte| byte == 0)
    );
    let cli = workspace
        .liris()
        .args([
            "video",
            "render",
            "main.json",
            "-",
            "--scale",
            "2",
            "--frame",
            "4",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, flipped);
    let cli = workspace
        .liris()
        .args(["video", "sample", "main.json", "--frame", "2"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let sample = serde_json::from_slice::<Value>(&cli.stdout).unwrap();
    assert_eq!(sample["layers"][0]["visible"], false);
    assert_eq!(sample["layers"][0]["motion"]["scale_x"].as_f64(), Some(0.0));
    assert_eq!(
        sample["layers"][0]["motion"]["anchor_x"].as_f64(),
        Some(0.0)
    );
    let apng = studio.get("/export.apng?revision=1&scale=2&from=1&to=3");
    apng.assert_status(200);
    let (_, frames) = support::read_apng(&apng.body);
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[1].size, (288, 192));
    assert!(frames[1].pixels.iter().all(|&byte| byte == 0));

    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_key","id":"badge","frame":2,"rotation":90}]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_key","id":"badge","frame":2,"scale_y":2},
                {"op":"set_key","id":"badge","frame":3,"anchor_x":null}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), state);
    let updated = workspace
        .liris()
        .args([
            "draw",
            "remove-key",
            "main.json",
            "badge",
            "--frame",
            "4",
            "--property",
            "scale-x",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        updated.status.success(),
        "{}",
        String::from_utf8_lossy(&updated.stderr)
    );
    assert_eq!(frame(4), normal);
    studio.get("/export.apng?revision=1").assert_status(409);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(frame(4), flipped);
}

#[test]
fn studio_key_easing_batches_drive_preview_exports_and_share_cli_undo() {
    use resvg::tiny_skia::Pixmap;

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","id":"badge","kind":"rectangle","x":4,"y":3,"width":8,"height":8,"fill":"#ff6535"},
        {"op":"set_timeline","fps":12,"frames":9},
        {"op":"set_key","id":"badge","frame":0,"x":4,"y":3,"easing":{"x":"hold"}},
        {"op":"set_key","id":"badge","frame":8,"x":44,"y":19}
    ]})).assert_status(200);
    let held = studio.get("/export.png?frame=4");
    held.assert_status(200);
    let pixmap = Pixmap::decode_png(&held.body).unwrap();
    assert_eq!(pixmap.pixel(7, 13).unwrap().alpha(), 255);
    assert_eq!(pixmap.pixel(27, 13).unwrap().alpha(), 0);
    let state = studio.get("/state").json();
    assert_eq!(state["layers"][0]["keyframes"][0]["easing"]["x"], "hold");
    let source = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_key","id":"badge","frame":0,"easing":{"x":"ease-out"}},
                {"op":"set_key","id":"badge","frame":0,"easing":{"y":[0,0,1.1,1]}}
            ]}),
        )
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_key","id":"badge","frame":0,"easing":{"x":"ease-in"}}
            ]}),
        )
        .assert_status(409);
    assert_eq!(fs::read(&studio.project).unwrap(), source);

    let edit = workspace
        .liris()
        .args([
            "draw",
            "set-key",
            "main.json",
            "badge",
            "--frame",
            "0",
            "--easing",
            r#"{"x":"ease-out"}"#,
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        edit.status.success(),
        "{}",
        String::from_utf8_lossy(&edit.stderr)
    );
    let sample = workspace
        .liris()
        .args(["video", "sample", "main.json", "--frame", "4"])
        .output()
        .unwrap();
    assert!(sample.status.success());
    let sample = serde_json::from_slice::<Value>(&sample.stdout).unwrap();
    assert!(sample["layers"][0]["x"].as_f64().unwrap() > 24.0);
    assert_eq!(sample["layers"][0]["y"].as_f64(), Some(11.0));
    let motion = studio.get("/export.png?frame=4");
    motion.assert_status(200);
    let cli = workspace
        .liris()
        .args(["video", "render", "main.json", "-", "--frame", "4"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(motion.body, cli.stdout);
    assert_ne!(motion.body, held.body);

    studio.get("/export.apng?revision=1").assert_status(409);
    let apng = studio.get("/export.apng?revision=2&from=4&to=4");
    apng.assert_status(200);
    let (_, frames) = support::read_apng(&apng.body);
    let mut png = png::Decoder::new(std::io::Cursor::new(motion.body))
        .read_info()
        .unwrap();
    let mut data = vec![0; png.output_buffer_size().unwrap()];
    let frame = png.next_frame(&mut data).unwrap();
    assert_eq!(frames[0].pixels, data[..frame.buffer_size()]);

    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png?frame=4").body, held.body);
}

#[test]
fn studio_wav_depth_downloads_match_cli_and_respect_revision_and_duration_limits() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let setup = studio.get("/setup").json();
    assert_eq!(
        setup["wav_bounce"]["bit_depths"],
        json!(["16", "24", "32f"])
    );
    assert_eq!(setup["wav_bounce"]["default_bit_depth"], "16");
    assert_eq!(
        setup["wav_bounce"]["maximum_output_sample_frames_by_bit_depth"]["32f"],
        liris::WavDepth::Float32.max_frames()
    );
    let wav = support::depth_wav("32f", [1.25, -1.25]);
    studio
        .post_wav("/place-wav?id=over&start=0&revision=0", "float.wav", &wav)
        .assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"set_timeline","fps":12,"frames":3}]}),
        )
        .assert_status(200);
    let state = studio.get("/state").json();
    let clip = &state["audio"]["clips"][0];
    assert_eq!(clip["bit_depth"], "32f");
    let asset = studio.get(&format!("/assets/{}.wav", clip["asset"].as_str().unwrap()));
    asset.assert_status(200);
    let source = support::decode_depth_wav(&asset.body);
    assert_eq!(
        (
            source.format,
            source.bits,
            source.frames,
            source.fact_frames
        ),
        (3, 32, 32, Some(32))
    );
    assert_eq!(
        f32::from_le_bytes(source.samples[..4].try_into().unwrap()),
        1.25
    );

    let before = fs::read(&studio.project).unwrap();
    for (depth, code, bits) in [("16", 1, 16), ("24", 1, 24), ("32f", 3, 32)] {
        let audio = studio.get(&format!(
            "/bounce.wav?revision=2&start=0&end=4000&bit_depth={depth}"
        ));
        let video = studio.get(&format!(
            "/video.wav?revision=2&from=0&to=0&bit_depth={depth}"
        ));
        audio.assert_status(200);
        video.assert_status(200);
        assert_eq!(audio.body, video.body);
        assert!(video.headers.contains("content-type: audio/wav"));
        let wave = support::decode_depth_wav(&video.body);
        assert_eq!((wave.format, wave.bits, wave.frames), (code, bits, 4000));
        let cli = workspace
            .liris()
            .args([
                "video",
                "bounce",
                "main.json",
                "-",
                "--from",
                "0",
                "--to",
                "0",
                "--bit-depth",
                depth,
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(cli.stdout, video.body);
        if depth == "16" {
            assert_eq!(
                studio.get("/video.wav?revision=2&from=0&to=0").body,
                video.body
            );
        }
    }

    studio
        .get("/video.wav?revision=1&bit_depth=32f")
        .assert_status(409);
    studio
        .get("/bounce.wav?revision=1&bit_depth=24")
        .assert_status(409);
    for invalid in [
        "bit_depth=32",
        "bit_depth=32F",
        "bit_depth=24&%62it_depth=16",
        "bit_depth=",
    ] {
        studio
            .get(&format!("/bounce.wav?revision=2&{invalid}"))
            .assert_status(400);
        studio
            .get(&format!("/video.wav?revision=2&{invalid}"))
            .assert_status(400);
    }
    let oversized = liris::WavDepth::Float32.max_frames() + 1;
    studio
        .get(&format!(
            "/bounce.wav?revision=2&end={oversized}&bit_depth=32f"
        ))
        .assert_status(422);
    studio
        .post_wav(
            "/place-wav?id=wrong&start=0&revision=2&bit_depth=24",
            "float.wav",
            &wav,
        )
        .assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
}

#[test]
fn studio_docs_inline_formatting_shares_cli_and_keeps_direct_marks_in_docx() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let text = " A\t雪🏔 z ";
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_paragraph","id":"note","text":text,"style":"quote",
         "runs":[{"start":0,"end":3,"bold":false,"italic":true}]},
        {"op":"format_text","id":"note","start":3,"end":7,"bold":true,"underline":true,"strike":true}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    let para = &state["docs"]["paragraphs"][0];
    assert_eq!(para["text"], text);
    assert_eq!(
        para["runs"],
        json!([
            {"start":0,"end":3,"bold":false,"italic":true},
            {"start":3,"end":7,"bold":true,"underline":true,"strike":true}
        ])
    );
    let saved = studio.get("/export.docx?revision=1");
    saved.assert_status(200);
    let cli = workspace
        .liris()
        .args(["docs", "export", "main.json", "-", "--format", "docx"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(saved.body, cli.stdout);
    let plain = studio.get("/export.txt?revision=1");
    plain.assert_status(200);
    assert_eq!(plain.text(), text);
    let markdown = studio.get("/export.md?revision=1");
    markdown.assert_status(200);
    assert_eq!(markdown.text(), ">  A    雪🏔 z \n");

    let imported = studio.raw(
        &format!(
            "POST /import-docx HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/vnd.openxmlformats-officedocument.wordprocessingml.document\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, saved.body.len()
        ),
        &saved.body,
    );
    imported.assert_status(201);
    let info = imported.json();
    let reopened = studio
        .get(&format!("{}state", info["url"].as_str().unwrap()))
        .json();
    assert_eq!(reopened["docs"]["paragraphs"][0]["text"], text);
    assert_eq!(reopened["docs"]["paragraphs"][0]["style"], "quote");
    assert_eq!(reopened["docs"]["paragraphs"][0]["runs"], para["runs"]);

    let before = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"format_text","id":"note","start":0,"end":1,"clear":true}
            ]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"format_text","id":"note","start":0,"end":1,"clear":true},
                {"op":"format_text","id":"note","start":0,"end":100,"bold":true}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    let clear = workspace
        .liris()
        .args([
            "docs",
            "format-text",
            "main.json",
            "note",
            "--start",
            "3",
            "--end",
            "7",
            "--clear",
            "true",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        clear.status.success(),
        "{}",
        String::from_utf8_lossy(&clear.stderr)
    );
    assert_eq!(
        studio.get("/state").json()["docs"]["paragraphs"][0]["runs"],
        json!([
            {"start":0,"end":3,"bold":false,"italic":true}
        ])
    );
    studio.get("/export.docx?revision=1").assert_status(409);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/export.docx?revision=3").body, saved.body);
}

#[test]
fn studio_gif_download_matches_cli_and_rejects_invalid_or_stale_ranges() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "GIF Test"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"badge","x":2,"y":1,"width":5,"height":4,"fill":"#ff6535"},
        {"op":"set_timeline","fps":24,"frames":8},
        {"op":"set_key","id":"badge","frame":1,"x":8},
        {"op":"set_key","id":"badge","frame":5,"x":20}
    ]})).assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    let gif = studio
        .get("/export.gif?revision=1&from=2&to=5&loop=4&scale=2&background=%23225887&board=main");
    gif.assert_status(200);
    assert!(gif.headers.contains("content-type: image/gif"));
    assert!(
        gif.headers
            .contains("content-disposition: attachment; filename=\"gif-test-main.gif\"")
    );
    assert!(gif.headers.contains("cache-control: no-store"));
    let cli = workspace
        .liris()
        .args([
            "video",
            "render",
            "main.json",
            "-",
            "--format",
            "gif",
            "--from",
            "2",
            "--to",
            "5",
            "--loop",
            "4",
            "--scale",
            "2",
            "--background",
            "#225887",
            "--board",
            "main",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(gif.body, cli.stdout);
    let (repeat, frames) = support::read_gif(&gif.body);
    assert_eq!(repeat, gif::Repeat::Finite(3));
    assert_eq!(frames.len(), 4);
    for (frame, delay) in frames.iter().zip([4, 4, 5, 4]) {
        assert_eq!(frame.delay, delay);
        assert_eq!(frame.size, (128, 64));
        assert_eq!(&frame.pixels[..4], &[0x22, 0x58, 0x87, 255]);
    }
    for invalid in [
        "",
        "revision=1&loop=65537",
        "revision=1&loop=-1",
        "revision=1&loop=2&%6coop=3",
        "revision=1&frame=2",
        "revision=1&unknown=2",
    ] {
        studio
            .get(&format!("/export.gif?{invalid}"))
            .assert_status(400);
    }
    studio.get("/export.gif?revision=0").assert_status(409);
    studio
        .get("/export.gif?revision=1&from=5&to=1")
        .assert_status(422);
    studio
        .get("/export.gif?revision=1&board=unknown")
        .assert_status(404);
    assert_eq!(fs::read(&studio.project).unwrap(), before);

    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"set_timeline","fps":101,"frames":8}]}),
        )
        .assert_status(200);
    studio.get("/export.gif?revision=1").assert_status(409);
    let fast = studio.get("/export.gif?revision=2");
    fast.assert_status(200);
    let (_, frames) = support::read_gif(&fast.body);
    assert_eq!(frames.len(), 8);
    assert!(frames.iter().all(|frame| frame.delay == 2));
    studio.get("/export.apng?revision=2").assert_status(200);
}

#[test]
fn studio_arrangement_batches_share_cli_geometry_and_revision_guards() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({
        "revision":0,
        "changes":[
            {"op":"create","id":"a","kind":"rectangle","x":1,"y":2,"width":4,"height":6},
            {"op":"create","id":"b","kind":"rectangle","x":16,"y":15,"width":10,"height":10},
            {"op":"create","id":"c","kind":"rectangle","x":35,"y":30,"width":6,"height":2},
            {"op":"select","id":"b"}
        ]
    })).assert_status(200);
    studio.post("/apply", json!({
        "revision":1,
        "changes":[
            {"op":"align","ids":["a","@selection","c"],"vertical":"center","key":"@selection"},
            {"op":"distribute","ids":["c","@selection","a"],"horizontal":"gap","key":"@selection","spacing":-1}
        ]
    })).assert_status(200);
    for (id, expected) in [
        ("a", [13.0, 17.0]),
        ("b", [16.0, 15.0]),
        ("c", [25.0, 19.0]),
    ] {
        let output = workspace
            .liris()
            .args(["draw", "bounds", "main.json", id])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let bounds: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(bounds["revision"], 2);
        assert_eq!(bounds["x"].as_f64(), Some(expected[0]));
        assert_eq!(bounds["y"].as_f64(), Some(expected[1]));
    }

    let persisted = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({
                "revision":2,
                "changes":[
                    {"op":"align","ids":["a"],"horizontal":"left","board":"main"},
                    {"op":"distribute","ids":["a","b","c"],"horizontal":"center","board":"missing"}
                ]
            }),
        )
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({
                "revision":1,"changes":[{"op":"align","ids":["a","b"],"horizontal":"left"}]
            }),
        )
        .assert_status(409);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["layers"][0]["x"].as_f64(),
        Some(1.0)
    );
}

#[test]
fn imports_and_places_jpeg_as_normalized_png_with_studio_guards() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let bytes = support::photo_jpeg(8);
    let post = |path: &str, filename: &str, media: &str, origin: &str, body: &[u8]| {
        studio.raw(
            &format!(
                "POST {path} HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Type: {media}\r\nX-Liris-Filename: {filename}\r\nContent-Length: {}\r\n\r\n",
                studio.authority, body.len(),
            ),
            body,
        )
    };
    let origin = format!("http://{}", studio.authority);
    let jpeg = |path, filename, body| post(path, filename, "image/jpeg", &origin, body);
    let import = jpeg("/import-jpeg", "Snow%20field%2EJPG", &bytes);
    import.assert_status(201);
    let info = import.json();
    assert_eq!(info["name"], "Snow field");
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let state = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(state["selection"], "image-1");
    let raster = &state["layers"][0]["raster"];
    assert_eq!(raster["width"], 2);
    assert_eq!(raster["height"], 3);
    let asset_path = format!("/assets/{}.png", raster["asset"].as_str().unwrap());
    let image = studio.get(&format!("{prefix}{asset_path}"));
    image.assert_status(200);
    assert!(image.headers.contains("content-type: image/png"));
    let pixels = resvg::tiny_skia::Pixmap::decode_png(&image.body).unwrap();
    assert_eq!((pixels.width(), pixels.height()), (2, 3));
    assert_eq!(pixels.data(), [128, 128, 128, 255].repeat(6));
    studio.get(&asset_path).assert_status(404);

    let path = "/place-jpeg?id=jpeg&revision=0&x=1.25&y=-3";
    post(path, "upload.jpg", "image/png", &origin, &bytes).assert_status(400);
    post(
        path,
        "upload.jpg",
        "image/jpeg",
        "http://example.test",
        &bytes,
    )
    .assert_status(403);
    jpeg(path, "upload.jpg", b"invalid").assert_status(422);
    jpeg(
        "/place-jpeg?id=jpeg&revision=0&x=nan&y=0",
        "upload.jpg",
        &bytes,
    )
    .assert_status(400);
    jpeg("/import-jpeg?revision=0", "upload.jpg", &bytes).assert_status(400);
    assert_eq!(studio.get("/state").json()["revision"], 0);
    let placed = jpeg(path, "upload.jpg", &bytes);
    placed.assert_status(200);
    assert_eq!(placed.json(), json!({"revision":1,"action":"place"}));
    assert_eq!(studio.get(&asset_path).body, image.body);
    jpeg(path, "upload.jpg", &bytes).assert_status(409);

    let output = workspace
        .liris()
        .args(["photo", "inspect", "main.json", "jpeg"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let placed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(placed["x"], 1.25);
    assert_eq!(placed["y"], -3.0);
    assert_eq!(placed["raster"], *raster);
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    studio.get(&asset_path).assert_status(404);
}

#[test]
fn studio_jpeg_download_matches_cli_and_guards_revision_and_options() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Mountains & Sky"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","id":"box","kind":"rectangle","x":0,"y":0,"width":15,"height":8,"fill":"#675432"},
        {"op":"set_timeline","fps":30,"frames":2},
        {"op":"set_key","id":"box","frame":1,"x":15}
    ]})).assert_status(200);
    let before = fs::read(&studio.project).unwrap();

    let request = "revision=1&board=main&frame=1&quality=12&scale=2&background=%23335599";
    let jpeg = studio.get(&format!("/export.jpg?{request}"));
    jpeg.assert_status(200);
    assert!(jpeg.headers.contains("content-type: image/jpeg"));
    assert!(
        jpeg.headers.contains("mountains-sky-main.jpg"),
        "{}",
        jpeg.headers
    );
    assert!(jpeg.body.starts_with(&[0xff, 0xd8]));
    let cli = workspace
        .liris()
        .args([
            "draw",
            "render",
            "main.json",
            "-",
            "--format",
            "jpeg",
            "--board",
            "main",
            "--frame",
            "1",
            "--quality",
            "12",
            "--scale",
            "2",
            "--background",
            "#335599",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(jpeg.body, cli.stdout);

    let default = studio.get("/export.jpg?revision=1");
    default.assert_status(200);
    assert_eq!(
        default.body,
        studio.get("/export.jpg?revision=1&quality=90").body
    );
    for query in [
        "",
        "?quality=50",
        "?revision=1&revision=1",
        "?revision=1&quality=0",
        "?revision=1&quality=101",
        "?revision=1&quality=%2B20",
        "?revision=1&quality=40&%71uality=20",
        "?revision=1&from=0",
        "?revision=1&to=1",
        "?revision=1&loop=1",
        "?revision=1&background=bad",
    ] {
        studio
            .get(&format!("/export.jpg{query}"))
            .assert_status(400);
    }
    studio.get("/export.jpg?revision=0").assert_status(409);
    studio
        .get("/export.jpg?revision=1&board=missing")
        .assert_status(404);
    studio
        .get("/export.jpg?revision=1&frame=2")
        .assert_status(422);
    studio.get("/export.png?frame=1").assert_status(200);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
}

#[test]
fn studio_paint_applies_one_guarded_stroke_and_shares_undo_with_cli() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post_png(
            "/place-png?id=tile&revision=0&x=5&y=7",
            "tile.png",
            &support::photo_png([80, 140, 200, 255]),
        )
        .assert_status(200);
    let initial = studio.get("/state").json();
    let original = &initial["layers"][0]["raster"]["asset"];
    let stroke = json!({
        "op":"paint","id":"@selection","points":[[0.5,0.5,0.5]],"size":10,
        "mode":"erase","pressure":"opacity"
    });
    studio
        .post("/apply", json!({"revision":1,"changes":[stroke]}))
        .assert_status(200);
    let after = studio.get("/state").json();
    assert_eq!(after["revision"], 2);
    let tile = &after["layers"][0];
    assert_eq!(tile["x"], 5.0);
    assert_eq!(tile["y"], 7.0);
    let asset = tile["raster"]["asset"].as_str().unwrap();
    assert_ne!(asset, original.as_str().unwrap());
    let asset_png = studio.get(&format!("/assets/{asset}.png"));
    asset_png.assert_status(200);
    let image = resvg::tiny_skia::Pixmap::decode_png(&asset_png.body).unwrap();
    assert!(
        image
            .data()
            .chunks_exact(4)
            .all(|pixel| pixel[3].abs_diff(127) <= 1)
    );
    let rendered = studio.get("/export.png");
    rendered.assert_status(200);
    let image = resvg::tiny_skia::Pixmap::decode_png(&rendered.body).unwrap();
    assert!(image.pixel(5, 7).unwrap().alpha().abs_diff(127) <= 1);
    assert_eq!(image.pixel(0, 0).unwrap().alpha(), 0);
    let persisted = fs::read(&studio.project).unwrap();
    studio
        .post("/apply", json!({"revision":1,"changes":[stroke]}))
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"paint","id":"tile","points":[[0.5,0.5]],"mode":"erase"},
                {"op":"paint","id":"missing","points":[[0.5,0.5]]}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);

    let undo = workspace
        .liris()
        .args(["photo", "undo", "main.json", "--if-revision", "2"])
        .output()
        .unwrap();
    assert!(
        undo.status.success(),
        "{}",
        String::from_utf8_lossy(&undo.stderr)
    );
    let restored = studio.get("/state").json();
    assert_eq!(restored["revision"], 3);
    assert_eq!(restored["layers"][0]["raster"]["asset"], *original);
}

#[test]
fn studio_can_create_a_photo_project_with_a_blank_paint_target() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    for background in [Value::Null, json!(8), json!("white")] {
        studio
            .post(
                "/new",
                json!({"name":"Invalid New","width":16,"height":12,"background":background}),
            )
            .assert_status(400);
    }
    let started = studio.post(
        "/new",
        json!({
            "name":"Blank Photo","width":12.5,"height":9.25,"background":"transparent"
        }),
    );
    started.assert_status(201);
    let info = started.json();
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let state = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(state["selection"], "image");
    assert_eq!(state["layers"][0]["raster"]["width"], 13);
    assert_eq!(state["layers"][0]["raster"]["height"], 9);
    let transparent = studio.get(&format!("{prefix}/export.png"));
    transparent.assert_status(200);
    assert!(
        resvg::tiny_skia::Pixmap::decode_png(&transparent.body)
            .unwrap()
            .data()
            .iter()
            .all(|byte| *byte == 0)
    );

    let apply = format!("{prefix}/apply");
    studio
        .post(
            &apply,
            json!({"revision":0,"changes":[
                {"op":"paint","id":"@selection","points":[[3.5,3.5]],"size":5,"color":"#22aaff"}
            ]}),
        )
        .assert_status(200);
    let painted = studio.get(&format!("{prefix}/export.png"));
    let painted = resvg::tiny_skia::Pixmap::decode_png(&painted.body).unwrap();
    assert_eq!(painted.pixel(3, 3).unwrap().alpha(), 255);

    studio
        .post(
            &apply,
            json!({"revision":1,"changes":[
                {"op":"add_raster","id":"paper","width":3,"x":1.5,"background":"#123456"}
            ]}),
        )
        .assert_status(200);
    let state = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(state["selection"], "paper");
    let layer = state["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["id"] == "paper")
        .unwrap();
    assert_eq!(layer["x"], 1.5);
    assert_eq!(layer["raster"]["width"], 3);
    assert_eq!(layer["raster"]["height"], 9);
    let root = studio.get("/state").json();
    assert_eq!(root["revision"], 0);
    assert_eq!(root["layers"], json!([]));
}

#[test]
fn studio_clone_samples_locked_layer_in_local_pixels_and_rolls_back_invalid_batches() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let red = [255, 0, 0, 255];
    let translucent_blue = [0, 0, 255, 128];
    let clear = [0, 0, 0, 0];
    studio
        .post_png(
            "/place-png?id=source&revision=0&x=25&y=5",
            "source.png",
            &support::clone_png_row(&[red, clear, translucent_blue]),
        )
        .assert_status(200);
    studio.post("/apply", json!({"revision":1,"changes":[
        {"op":"transform","id":"source","matrix":[2,0,0,2,0,0]},
        {"op":"set","id":"source","locked":true},
        {"op":"add_raster","id":"target","width":4,"height":1,"x":8,"y":4,"background":"#22aa77"}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    let source = &before["layers"][0]["raster"]["asset"];
    let clone = json!({
        "op":"clone","id":"@selection","source_layer":"source","points":[[0.5,0.5],[3.75,0.5]],
        "offset":[0,0],"size":4,"spacing":0.25
    });
    studio
        .post("/apply", json!({"revision":2,"changes":[clone]}))
        .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 3);
    assert_eq!(state["selection"], "target");
    assert_eq!(state["layers"][0]["raster"]["asset"], *source);
    let asset = state["layers"][1]["raster"]["asset"].as_str().unwrap();
    let raster = studio.get(&format!("/assets/{asset}.png"));
    raster.assert_status(200);
    let pixels = resvg::tiny_skia::Pixmap::decode_png(&raster.body).unwrap();
    assert_eq!((pixels.width(), pixels.height()), (4, 1));
    let base = [0x22, 0xaa, 0x77, 255];
    let expected = [red, base, [17, 85, 187, 255], base];
    for (actual, expected) in pixels.data().iter().zip(expected.as_flattened()) {
        assert!(
            actual.abs_diff(*expected) <= 1,
            "{actual} differs from {expected}"
        );
    }

    let persisted = fs::read(&studio.project).unwrap();
    studio
        .post("/apply", json!({"revision":2,"changes":[clone]}))
        .assert_status(409);
    studio.post("/apply", json!({"revision":3,"changes":[
        {"op":"clone","id":"target","source_layer":"source","points":[[1.5,0.5]],"source":[0.5,0.5],"size":2},
        {"op":"clone","id":"target","source_layer":"missing","points":[[0.5,0.5]],"offset":[0,0],"size":2}
    ]})).assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                {"op":"clone","id":"target","points":[[0.5,0.5]],"source":[0,0],"offset":[0,0]}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);
    let undo = workspace
        .liris()
        .args(["photo", "undo", "main.json", "--if-revision", "3"])
        .output()
        .unwrap();
    assert!(
        undo.status.success(),
        "{}",
        String::from_utf8_lossy(&undo.stderr)
    );
    assert_eq!(studio.get("/state").json()["layers"], before["layers"]);
}

#[test]
fn studio_edits_typography_with_embedded_fonts_and_shared_cli_history() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let font_data = STANDARD.encode(support::synthetic_ttf());
    let add = json!({
        "op":"add_text","id":"caption","text":"AB","font_data":font_data,
        "x":2.5,"y":4.25,"size":18
    });
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                add,
                {"op":"transform","id":"caption","matrix":[1,0.15,0,1,3,2]},
                {"op":"set","id":"caption","opacity":0.65,"stroke":"#777777","stroke_width":1}
            ]}),
        )
        .assert_status(200);
    let state = studio.get("/state").json();
    let first = &state["layers"][0];
    assert_eq!(first["kind"], "path");
    assert_eq!(first["typography"]["family"], "Liris Fixture");
    assert_eq!(first["typography"]["text"], "AB");
    let font = first["typography"]["font"].as_str().unwrap();
    assert!(!state.to_string().contains(&font_data));
    let png = studio.get("/export.png");
    png.assert_status(200);
    let original_svg = studio.get("/export.svg");
    original_svg.assert_status(200);
    assert!(original_svg.text().contains("<path"));
    assert!(!original_svg.text().contains("<text"));
    let cli = workspace
        .liris()
        .args([
            "canvas",
            "set-text",
            "main.json",
            "caption",
            "--text",
            "BA",
            "--font",
            font,
            "--align",
            "right",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let state = studio.get("/state").json();
    let updated = &state["layers"][0];
    assert_eq!(updated["typography"]["text"], "BA");
    assert_eq!(updated["typography"]["align"], "right");
    assert_eq!(updated["x"], first["x"]);
    assert_eq!(updated["y"], first["y"]);
    for field in ["transform", "opacity", "stroke", "stroke_width"] {
        assert_eq!(updated[field], first[field], "{field}");
    }
    let svg = studio.get("/export.svg");
    let persisted = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"outline_text","id":"caption"}]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"set_text","id":"caption","text":"B"},
                {"op":"add_text","id":"bad","text":"A","font_data":"b64-invalid#","x":1,"y":1}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[{"op":"outline_text","id":"caption"}]}),
        )
        .assert_status(200);
    let outlined = studio.get("/state").json();
    assert!(outlined["layers"][0].get("typography").is_none());
    assert_eq!(studio.get("/export.svg").body, svg.body);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["layers"][0]["typography"],
        updated["typography"]
    );
}

#[test]
fn studio_edits_path_text_and_preserves_clipped_input_through_history() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let font = STANDARD.encode(support::synthetic_ttf());
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","kind":"path","id":"curve","x":3,"y":8,"width":50,"height":35,"d":"M0 20 L50 20","stroke":"#112233"}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    let initial = &before["layers"][0];
    studio.post("/apply", json!({"revision":1,"changes":[
        {"op":"text_on_path","id":"curve","text":"ABABAB","font_data":font,"size":20,"end":0.65}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 2);
    let typography = &state["layers"][0]["typography"];
    assert_eq!(typography["overflow"], true);
    assert_eq!(typography["text"], "ABABAB");
    assert_eq!(typography["baseline"]["d"], initial["d"]);
    assert_eq!(typography["baseline"]["end"], 0.65);
    let svg = studio.get("/export.svg");
    svg.assert_status(200);
    assert!(svg.text().contains("<path"));
    assert!(!svg.text().contains("<text"));

    let persisted = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"set_text","id":"curve","text":"B"}]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"set_text","id":"curve","text":"B"},
                {"op":"set_text","id":"curve","baseline":{"d":"M0 0 L0 0"}}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);

    let cli = workspace
        .liris()
        .args([
            "canvas",
            "set-text",
            "main.json",
            "curve",
            "--text",
            "B",
            "--baseline",
            r#"{"d":"M0 25 Q25 0 50 25","start":0.1,"end":0.95,"offset":-2}"#,
            "--if-revision",
            "2",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let updated = studio.get("/state").json();
    let typography = &updated["layers"][0]["typography"];
    assert_eq!(typography["text"], "B");
    assert_eq!(typography["overflow"], false);
    assert_eq!(typography["baseline"]["start"], 0.1);
    assert_eq!(typography["baseline"]["end"], 0.95);
    assert_eq!(typography["baseline"]["offset"].as_f64(), Some(-2.0));
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"], state["layers"]);
    studio
        .post(
            "/apply",
            json!({"revision":4,"changes":[
                {"op":"set_text","id":"curve","baseline":{"d":"M0 20 L50 20","end":0.01}}
            ]}),
        )
        .assert_status(200);
    let wholly_clipped = studio.get("/state").json();
    assert_eq!(wholly_clipped["layers"][0]["typography"]["text"], "ABABAB");
    assert_eq!(wholly_clipped["layers"][0]["typography"]["overflow"], true);
    let png = studio.get("/export.png");
    png.assert_status(200);
    let image = resvg::tiny_skia::Pixmap::decode_png(&png.body).unwrap();
    assert!(image.data().iter().all(|channel| *channel == 0));
}

#[test]
fn studio_spreadsheet_batches_share_cli_calculation_and_atomic_history() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_paragraph","id":"notes","text":"Trip notes"},
        {"op":"add_sheet","id":"totals","name":"Trip totals"},
        {"op":"add_sheet","id":"next"},
        {"op":"set_range","sheet":"totals","start":"A1","values":[[2,3,"=A1*B1"],[4,5,"=A2*B2"],[null,null,"=SUM(C1:C2)"]]},
        {"op":"set_cell","sheet":"totals","cell":"E1","input":"=SEQUENCE(2,2,10,2)"},
        {"op":"set_cell","sheet":"totals","cell":"G1","input":"=SUM(E1#)"}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    let cells = &before["docs"]["sheets"][0]["cells"];
    assert_eq!(before["docs"]["paragraphs"][0]["text"], "Trip notes");
    assert_eq!(cells["C3"]["value"].as_f64(), Some(26.0));
    assert_eq!(cells["G1"]["value"].as_f64(), Some(52.0));
    assert_eq!(cells["F2"]["spill_from"], "E1");
    assert!(cells.get("A3").is_none());

    let read = workspace
        .liris()
        .args(["docs", "read-range", "main.json", "totals", "A1:C3"])
        .output()
        .unwrap();
    assert!(
        read.status.success(),
        "{}",
        String::from_utf8_lossy(&read.stderr)
    );
    let read: Value = serde_json::from_slice(&read.stdout).unwrap();
    assert_eq!(read["revision"], 1);
    assert_eq!(read["rows"][2][2], cells["C3"]);
    assert!(read["rows"][2][0].is_null());

    let stored = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"clear_range","sheet":"totals","range":"A1:C3"}]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_cell","sheet":"totals","cell":"A1","input":"9"},
                {"op":"set_cell","sheet":"totals","cell":"B1","input":"=SUM("}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), stored);
    assert_eq!(studio.get("/state").json()["docs"], before["docs"]);

    let edit = workspace
        .liris()
        .args([
            "docs",
            "set-cell",
            "main.json",
            "totals",
            "A1",
            "--input",
            "8",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        edit.status.success(),
        "{}",
        String::from_utf8_lossy(&edit.stderr)
    );
    let updated = studio.get("/state").json();
    assert_eq!(updated["revision"], 2);
    assert_eq!(
        updated["docs"]["sheets"][0]["cells"]["C3"]["value"].as_f64(),
        Some(44.0)
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["docs"], before["docs"]);
}

#[test]
fn studio_delimited_routes_use_revision_guards_and_match_cli_bytes() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let upload = |route: &str, media: &str, filename: &str, body: &[u8]| {
        studio.raw(&format!(
            "POST {route} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: {filename}\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, body.len()
        ), body)
    };
    let imported = upload(
        "/import-csv",
        "text/csv",
        "Trip%20funds.CSV",
        b"a,2\n=\"oops",
    );
    imported.assert_status(422);
    upload(
        "/import-csv",
        "text/tab-separated-values",
        "wrong.csv",
        b"a,b",
    )
    .assert_status(400);
    upload(
        "/import-tsv?revision=0",
        "text/tab-separated-values",
        "wrong.tsv",
        b"a\tb",
    )
    .assert_status(400);
    studio.raw(&format!(
        "POST /import-csv HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: text/csv\r\nContent-Length: 4194305\r\n\r\n",
        studio.authority,
    ), b"").assert_status(400);
    let imported = upload(
        "/import-csv",
        "text/csv",
        "Trip%20funds.CSV",
        b"a,2\n=unsafe,3\n",
    );
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Trip funds");
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let get = |endpoint: &str| studio.get(&format!("{prefix}{endpoint}"));
    let state = get("/state").json();
    assert_eq!(state["revision"], 0);
    assert_eq!(
        state["docs"]["sheets"][0]["cells"]["A2"]["value"],
        "=unsafe"
    );

    studio.post(&format!("{prefix}/apply"),json!({"revision":0,"changes":[
        {"op":"add_sheet","id":"totals"},
        {"op":"set_range","sheet":"totals","start":"A1","values":[[3,4],["=SUM(A1:B1)",false]]}
    ]})).assert_status(200);
    let tsv = get("/export.tsv?sheet=to%74als&revision=1");
    tsv.assert_status(200);
    assert!(
        tsv.headers
            .contains("content-type: text/tab-separated-values; charset=utf-8")
    );
    assert!(tsv.headers.contains("trip-funds-totals.tsv"));
    assert_eq!(tsv.body, b"3\t4\r\n7\tFALSE\r\n");
    let setup = get("/setup").json();
    let path = setup["project"].as_str().unwrap();
    let cli = workspace
        .liris()
        .args([
            "docs", "export", path, "-", "--format", "tsv", "--sheet", "totals",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, tsv.body);
    let csv = get("/export.csv?revision=1");
    csv.assert_status(200);
    assert!(
        csv.headers
            .contains("content-type: text/csv; charset=utf-8")
    );
    assert_eq!(csv.body, b"a,2\r\n=unsafe,3\r\n");

    for query in [
        "",
        "?sheet=totals",
        "?revision=1&sheet=totals&sheet=totals",
        "?revision=1&sheet=%0A",
        "?revision=1&other=yes",
    ] {
        get(&format!("/export.tsv{query}")).assert_status(400);
    }
    get("/export.csv?revision=0").assert_status(409);
    get("/export.csv?revision=1&sheet=missing").assert_status(422);
    let tsv_project = upload(
        "/import-tsv",
        "text/tab-separated-values; charset=UTF-8",
        "Other.tsv",
        b"a\tb\r\n",
    );
    tsv_project.assert_status(201);
    let tsv_info = tsv_project.json();
    let other_prefix = tsv_info["url"].as_str().unwrap().trim_end_matches('/');
    assert_eq!(
        studio
            .get(&format!("{other_prefix}/export.csv?revision=0"))
            .body,
        b"a,b\r\n"
    );
    assert_eq!(studio.get("/state").json()["revision"], 0);
}

#[test]
fn studio_xlsx_routes_guard_and_round_trip_a_whole_workbook() {
    const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Spring Budget"]);
    studio.get("/export.xlsx?revision=0").assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_sheet","id":"numbers"},
                {"op":"add_sheet","id":"other","name":"Other"},
                {"op":"set_cell","sheet":"numbers","cell":"A1","input":"=SEQUENCE(2,2,1,1)"},
                {"op":"set_cell","sheet":"other","cell":"A1","input":"=SUM(numbers!A1#)"},
                {"op":"add_chart","sheet":"numbers","id":"trend","range":"A1:B2","kind":"line","title":"Quarterly trend","header_row":false,"header_column":false},
                {"op":"set_range","sheet":"other","start":"D1","values":[["Name","Value"],["West",42]]},
                {"op":"add_table","sheet":"other","id":"regional","range":"D1:E2","name":"Regional"}
            ]}),
        )
        .assert_status(200);
    let response = studio.get("/export.xlsx?revision=1");
    response.assert_status(200);
    assert!(response.headers.contains(&format!("content-type: {XLSX}")));
    assert!(response.headers.contains("spring-budget.xlsx"));
    let cli = workspace
        .liris()
        .args(["docs", "export", "main.json", "-", "--format", "xlsx"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(response.body, cli.stdout);
    studio.get("/export.xlsx?revision=0").assert_status(409);
    studio
        .get("/export.xlsx?revision=1&sheet=other")
        .assert_status(400);
    studio.get("/export.xlsx").assert_status(400);

    let upload = |query, media, body: &[u8]| {
        studio.raw(&format!(
        "POST /import-xlsx{query} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: Spring%20Copy.XLSX\r\nContent-Length: {1}\r\n\r\n",
        studio.authority, body.len()
    ), body)
    };
    upload("", "application/zip", &response.body).assert_status(400);
    upload("", XLSX, b"not an xlsx").assert_status(422);
    studio.raw(&format!(
        "POST /import-xlsx HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {XLSX}\r\nContent-Length: 16777217\r\n\r\n",
        studio.authority
    ),b"").assert_status(400);
    let imported = upload("", XLSX, &response.body);
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Spring Copy");
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let reopened = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(reopened["revision"], 0);
    assert_eq!(
        reopened["docs"]["sheets"][1]["cells"]["A1"]["value"].as_f64(),
        Some(10.0)
    );
    let chart = &reopened["docs"]["sheets"][0]["charts"][0];
    assert_eq!(chart["title"], "Quarterly trend");
    assert_eq!(chart["range"], "A1:B2");
    assert_eq!(chart["kind"], "line");
    let table = &reopened["docs"]["sheets"][1]["tables"][0];
    assert_eq!(table["name"], "Regional");
    assert_eq!(table["range"], "D1:E2");
    assert_eq!(table["columns"], json!(["Name", "Value"]));
    for query in [
        "?without_charts=false",
        "?without_charts=true&without_charts=true",
        "?without_charts=true&extra=1",
        "?without_tables=false",
        "?without_tables=true&without_tables=true",
        "?without_tables=true&",
        "?without_tables=true&without_charts=false",
    ] {
        upload(query, XLSX, &response.body).assert_status(400);
    }
    let cells_only = upload("?without_charts=true", XLSX, &response.body);
    cells_only.assert_status(201);
    let info = cells_only.json();
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let cells_only = studio.get(&format!("{prefix}/state")).json();
    assert!(cells_only["docs"]["sheets"][0].get("charts").is_none());
    assert_eq!(
        cells_only["docs"]["sheets"][1]["cells"]["A1"]["value"].as_f64(),
        Some(10.0)
    );
    upload("?without_charts=true", XLSX, b"not an xlsx").assert_status(422);
    assert_eq!(
        cells_only["docs"]["sheets"][1]["tables"][0]["name"],
        "Regional"
    );
    for (query, has_charts) in [
        ("?without_tables=true", true),
        ("?without_tables=true&without_charts=true", false),
        ("?without_charts=true&without_tables=true", false),
    ] {
        let result = upload(query, XLSX, &response.body);
        result.assert_status(201);
        let info = result.json();
        let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
        let state = studio.get(&format!("{prefix}/state")).json();
        assert_eq!(
            state["docs"]["sheets"][0].get("charts").is_some(),
            has_charts
        );
        assert!(state["docs"]["sheets"][1].get("tables").is_none());
        assert_eq!(
            state["docs"]["sheets"][1]["cells"]["A1"]["value"].as_f64(),
            Some(10.0)
        );
    }
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_mail_merge_routes_match_cli_and_guard_cached_preview_and_downloads() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Welcome Letters"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_sheet","id":"contacts"},
        {"op":"set_range","sheet":"contacts","start":"A1","values":[["Name","Seats"],["Lea",2],["Min",3]]},
        {"op":"add_paragraph","id":"line","text":"Dear {{Name}}, seats: {{Seats}}"}
    ]})).assert_status(200);
    let persisted = fs::read(&studio.project).unwrap();
    let preview = studio.get("/merge.json?record=2&sheet=co%6Etacts&revision=1");
    preview.assert_status(200);
    let preview = preview.json();
    assert_eq!(preview["revision"], 1);
    assert_eq!(preview["records"], 2);
    assert_eq!(preview["row"], 3);
    assert_eq!(preview["paragraphs"][0]["text"], "Dear Min, seats: 3");

    for (format, media) in [
        (
            "docx",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        ),
        ("txt", "text/plain; charset=utf-8"),
        ("md", "text/markdown; charset=utf-8"),
    ] {
        let download = studio.get(&format!(
            "/merge.{format}?revision=1&sheet=contacts&from=2&to=2"
        ));
        download.assert_status(200);
        assert!(download.headers.contains(&format!("content-type: {media}")));
        assert!(
            download
                .headers
                .contains(&format!("welcome-letters-merge.{format}"))
        );
        let cli = workspace
            .liris()
            .args([
                "docs",
                "merge",
                "main.json",
                "-",
                "--sheet",
                "contacts",
                "--format",
                format,
                "--from",
                "2",
                "--to",
                "2",
                "--if-revision",
                "1",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(download.body, cli.stdout);
    }
    for invalid in [
        "/merge.json?sheet=contacts",
        "/merge.json?revision=1&record=1",
        "/merge.json?revision=1&sheet=contacts&record=0",
        "/merge.json?revision=1&sheet=contacts&from=1",
        "/merge.json?revision=1&sheet=contacts&record=1&%72ecord=1",
        "/merge.txt?revision=1&sheet=contacts&record=1",
        "/merge.txt?revision=1&sheet=%0A",
    ] {
        studio.get(invalid).assert_status(400);
    }
    studio
        .get("/merge.json?revision=0&sheet=contacts")
        .assert_status(409);
    studio
        .get("/merge.docx?revision=0&sheet=contacts")
        .assert_status(409);
    studio
        .get("/merge.docx?revision=1&sheet=contacts&from=2&to=1")
        .assert_status(422);
    studio
        .get("/merge.json?revision=1&sheet=contacts&record=3")
        .assert_status(422);
    studio
        .get("/merge.json?revision=1&sheet=missing")
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);

    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_paragraph","id":"line","text":"Dear {{Unknown}}"}
            ]}),
        )
        .assert_status(200);
    studio
        .get("/merge.json?revision=1&sheet=contacts")
        .assert_status(409);
    studio
        .get("/merge.json?revision=2&sheet=contacts")
        .assert_status(422);
    studio
        .get("/merge.docx?revision=2&sheet=contacts")
        .assert_status(422);
}

#[test]
fn studio_import_sheet_requires_revision_and_preserves_project_isolation() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_paragraph","id":"intro","text":"Existing paragraph"},
                {"op":"add_sheet","id":"before"}
            ]}),
        )
        .assert_status(200);
    let upload = |route: &str, media: &str, bytes: &[u8]| {
        studio.raw(&format!(
            "POST {route} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, bytes.len()
        ),bytes)
    };
    let before = fs::read(&studio.project).unwrap();
    let csv = b"0012,TRUE,5.00,'pear,=HYPERLINK(1)\r\n";
    for route in [
        "/import-sheet.csv?id=labels",
        "/import-sheet.csv?revision=1",
        "/import-sheet.csv?id=labels&revision=1&as_text=1",
        "/import-sheet.csv?id=labels&revision=1&name=Broken%FF",
        "/import-sheet.csv?id=labels&revision=1&name=Broken%2",
        "/import-sheet.csv?id=labels&revision=1&as_text=true&as_te%78t=false",
        "/import-sheet.csv?id=labels&revision=1&surprise=1",
    ] {
        upload(route, "text/csv", csv).assert_status(400);
    }
    upload("/import-sheet.csv?id=labels&revision=0", "text/csv", csv).assert_status(409);
    upload(
        "/import-sheet.csv?id=labels&revision=1",
        "text/tab-separated-values",
        csv,
    )
    .assert_status(400);
    upload(
        "/import-sheet.csv?id=labels&revision=1",
        "text/csv",
        b"\"unfinished",
    )
    .assert_status(422);
    upload("/import-sheet.csv?id=before&revision=1", "text/csv", csv).assert_status(422);
    studio.raw(&format!(
        "POST /import-sheet.csv?id=labels&revision=1 HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: text/csv\r\nContent-Length: 4194305\r\n\r\n",
        studio.authority
    ),b"").assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), before);

    let imported = upload(
        "/import-sheet.csv?id=labels&revision=1&name=Mira+%2B+%E9%9B%AA&as_text=true",
        "text/csv; charset=utf-8",
        csv,
    );
    imported.assert_status(200);
    assert_eq!(
        imported.json(),
        json!({"revision":2,"action":"import-sheet","sheet":"labels"})
    );
    let state = studio.get("/state").json();
    let sheet = &state["docs"]["sheets"][1];
    assert_eq!(sheet["id"], "labels");
    assert_eq!(sheet["name"], "Mira + 雪");
    assert_eq!(sheet["cells"]["A1"]["value"], "0012");
    assert_eq!(sheet["cells"]["B1"]["value"], "TRUE");
    assert_eq!(sheet["cells"]["C1"]["value"], "5.00");
    assert_eq!(sheet["cells"]["D1"]["value"], "'pear");
    assert_eq!(sheet["cells"]["E1"]["value"], "=HYPERLINK(1)");
    assert_eq!(state["docs"]["paragraphs"][0]["text"], "Existing paragraph");
    let cli = workspace
        .liris()
        .args(["docs", "read-range", "main.json", "labels", "A1:E1"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&cli.stdout).unwrap()["rows"][0][0]["value"],
        "0012"
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["docs"]["sheets"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let new_project = studio.post("/new", json!({"name":"Separate","width":64,"height":32}));
    new_project.assert_status(201);
    let info = new_project.json();
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let imported = upload(
        &format!("{prefix}/import-sheet.tsv?id=typed&revision=0&as_text=false"),
        "text/tab-separated-values",
        b"0012\tTRUE",
    );
    imported.assert_status(200);
    let other = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(other["revision"], 1);
    assert_eq!(other["docs"]["sheets"][0]["name"], "typed");
    assert_eq!(
        other["docs"]["sheets"][0]["cells"]["A1"]["value"].as_f64(),
        Some(12.0)
    );
    assert_eq!(other["docs"]["sheets"][0]["cells"]["B1"]["value"], true);
    assert_eq!(studio.get("/state").json()["revision"], 3);
}

#[test]
fn studio_timed_layer_operations_share_cli_visibility_and_atomicity() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"badge","x":3,"y":2,"width":10,"height":6,"fill":"#00cc55"},
        {"op":"set_timeline","fps":10,"frames":7},
        {"op":"set_span","id":"badge","start":1,"end":5},
        {"op":"split_layer","id":"badge","new_id":"tail","frame":3}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 1);
    assert_eq!(state["selection"], "tail");
    assert_eq!(state["layers"][0]["span"], json!({"start":1,"end":3}));
    assert_eq!(state["layers"][1]["span"], json!({"start":3,"end":5}));

    let timed = |frame: u32| {
        let reply = studio.get(&format!("/export.png?frame={frame}"));
        reply.assert_status(200);
        let pixmap = resvg::tiny_skia::Pixmap::decode_png(&reply.body).unwrap();
        pixmap.pixel(3, 2).unwrap().alpha()
    };
    assert_eq!(timed(0), 0);
    assert_eq!(timed(1), 255);
    assert_eq!(timed(3), 255);
    assert_eq!(timed(5), 0);

    let persisted = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"clear_span","id":"tail"}]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"clear_span","id":"tail"},
                {"op":"split_layer","id":"badge","new_id":"bad","frame":3}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);

    let cli = workspace
        .liris()
        .args([
            "draw",
            "move-span",
            "main.json",
            "tail",
            "--start",
            "5",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(timed(3), 0);
    assert_eq!(timed(5), 255);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"], state["layers"]);
    assert_eq!(timed(3), 255);
    assert_eq!(timed(5), 0);
}

#[test]
fn studio_places_png_sequence_from_base64_and_shares_cli_frame_output() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_timeline","fps":12,"frames":4}
            ]}),
        )
        .assert_status(200);
    let frames = json!([
        {"name":"tile002.PNG","png":STANDARD.encode(support::photo_png([220,30,0,255]))},
        {"name":"tile001.png","png":STANDARD.encode(support::photo_png([15,70,230,255]))}
    ]);
    studio
        .post(
            "/place-sequence",
            json!({"revision":1,"id":"motion","frames":frames}),
        )
        .assert_status(200);
    let state = studio.get("/state").json();
    let layer = &state["layers"][0];
    assert_eq!(state["selection"], "motion");
    assert_eq!(layer["span"], json!({"start":0,"end":2}));
    let digest = layer["raster"]["sequence"]["frames"][1].as_str().unwrap();
    studio
        .get(&format!("/assets/{digest}.png"))
        .assert_status(200);

    for (frame, rgba) in [
        (0, [15, 70, 230, 255]),
        (1, [220, 30, 0, 255]),
        (2, [0, 0, 0, 0]),
    ] {
        let response = studio.get(&format!("/export.png?frame={frame}"));
        response.assert_status(200);
        let decoded = resvg::tiny_skia::Pixmap::decode_png(&response.body).unwrap();
        assert_eq!(&decoded.data()[..4], &rgba);
        let cli = workspace
            .liris()
            .args([
                "video",
                "render",
                "main.json",
                "-",
                "--frame",
                &frame.to_string(),
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(cli.stdout, response.body);
    }

    let persisted = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/place-sequence",
            json!({"revision":1,"id":"late","frames":frames}),
        )
        .assert_status(409);
    studio
        .post("/place-sequence", json!({"id":"late","frames":frames}))
        .assert_status(400);
    studio
        .post(
            "/place-sequence",
            json!({"revision":2,"id":"late","frames":frames,"x":null}),
        )
        .assert_status(400);
    studio
        .post(
            "/place-sequence",
            json!({"revision":2,"id":"late","frames":frames,"unknown":false}),
        )
        .assert_status(400);
    studio
        .post(
            "/place-sequence?revision=2",
            json!({"revision":2,"id":"late","frames":frames}),
        )
        .assert_status(400);
    let mut bad = frames.clone();
    bad[0]["name"] = json!("tile003.png");
    studio
        .post(
            "/place-sequence",
            json!({"revision":2,"id":"gap","frames":bad}),
        )
        .assert_status(422);
    bad = frames.clone();
    bad[0]["png"] = json!("not padded base64!");
    studio
        .post(
            "/place-sequence",
            json!({"revision":2,"id":"invalid","frames":bad}),
        )
        .assert_status(422);
    bad = frames.clone();
    bad[0]["name"] = json!("../tile002.png");
    studio
        .post(
            "/place-sequence",
            json!({"revision":2,"id":"traversal","frames":bad}),
        )
        .assert_status(422);
    studio.raw(&format!(
        "POST /place-sequence HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/json\r\nContent-Length: 25165825\r\n\r\n",
        studio.authority
    ),b"").assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"], json!([]));
}

#[test]
fn studio_cut_preview_is_revision_guarded_and_matches_cli_and_commit() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":12,"frames":12}]}),
        )
        .assert_status(200);
    let frames: Vec<_> = (0..6)
        .map(|frame| {
            json!({
                "name":format!("frame_{frame}.png"),
                "png":STANDARD.encode(support::photo_png([frame*20,0,170,255]))
            })
        })
        .collect();
    for (revision, id, start) in [(1, "left", 0), (2, "right", 2)] {
        studio
            .post(
                "/place-sequence",
                json!({"revision":revision,"id":id,"start":start,"frames":frames}),
            )
            .assert_status(200);
    }
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                {"op":"set_span","id":"left","start":1,"end":3},
                {"op":"set_span","id":"right","start":3,"end":6}
            ]}),
        )
        .assert_status(200);

    let request = json!({"op":"roll","left":"left","right":"right","frames":-9});
    let persisted = fs::read(&studio.project).unwrap();
    let preview = studio.post("/preview-edit", json!({"revision":4,"change":request}));
    preview.assert_status(200);
    let preview = preview.json();
    assert_eq!(preview["revision"], 4);
    assert_eq!(preview["requested_frames"], -9);
    assert_eq!(preview["applied_frames"], -1);
    assert_eq!(preview["layers"][0]["after"]["end"], 2);
    assert_eq!(preview["layers"][1]["after"]["start"], 2);
    let cli = workspace
        .liris()
        .args([
            "video",
            "preview-edit",
            "main.json",
            &request.to_string(),
            "--if-revision",
            "4",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&cli.stdout).unwrap(),
        preview
    );

    studio
        .post("/preview-edit", json!({"revision":3,"change":request}))
        .assert_status(409);
    studio
        .post("/preview-edit", json!({"change":request}))
        .assert_status(400);
    studio
        .post(
            "/preview-edit?revision=4",
            json!({"revision":4,"change":request}),
        )
        .assert_status(400);
    studio
        .post(
            "/preview-edit",
            json!({"revision":4,"change":request,"unexpected":true}),
        )
        .assert_status(400);
    studio
        .post(
            "/preview-edit",
            json!({"revision":4,"change":{"op":"clear_span","id":"right"}}),
        )
        .assert_status(422);
    studio
        .post(
            "/preview-edit",
            json!({"revision":4,"change":{"op":"roll","left":"right","right":"left","frames":1}}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);
    studio
        .post("/apply", json!({"revision":4,"changes":[request]}))
        .assert_status(200);
    let committed = studio.get("/state").json();
    assert_eq!(committed["revision"], 5);
    for index in 0..2 {
        let range = &preview["layers"][index]["after"];
        assert_eq!(
            committed["layers"][index]["span"],
            json!({"start":range["start"],"end":range["end"]})
        );
    }
    studio
        .post("/undo", json!({"revision":5}))
        .assert_status(200);
    let undone = studio.get("/state").json();
    assert_eq!(undone["revision"], 6);
    for index in 0..2 {
        let range = &preview["layers"][index]["before"];
        assert_eq!(
            undone["layers"][index]["span"],
            json!({"start":range["start"],"end":range["end"]})
        );
    }
}

#[test]
fn studio_quicktime_download_matches_video_cli_and_guards_query_revisions() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Forest Preview"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"badge","x":1,"y":2,"width":8,"height":6,"fill":"#2244aa","opacity":0.7},
        {"op":"set_timeline","fps":12,"frames":3},
        {"op":"set_key","id":"badge","frame":2,"x":10}
    ]})).assert_status(200);
    studio
        .post_wav(
            "/place-wav?id=tone&revision=1&start=0",
            "tone.wav",
            &support::pulse_wav(2, 48_000),
        )
        .assert_status(200);
    let persisted = fs::read(&studio.project).unwrap();
    for audio in ["auto", "none"] {
        let reply = studio.get(&format!("/export.mov?revision=2&from=1&to=2&quality=82&board=main&scale=2&background=%23123456&audio={audio}"));
        reply.assert_status(200);
        assert!(reply.headers.contains("content-type: video/quicktime"));
        assert!(reply.headers.contains("forest-preview-main.mov"));
        let tracks = support::mov_tracks(&reply.body);
        assert_eq!(tracks[0], (*b"vide", *b"jpeg"));
        if audio == "auto" {
            assert_eq!(tracks.get(1), Some(&(*b"soun", *b"sowt")));
        } else {
            assert_eq!(tracks.len(), 1);
        }
        let cli = workspace
            .liris()
            .args([
                "video",
                "render",
                "main.json",
                "-",
                "--format",
                "mov",
                "--from",
                "1",
                "--to",
                "2",
                "--quality",
                "82",
                "--board",
                "main",
                "--scale",
                "2",
                "--background",
                "#123456",
                "--audio",
                audio,
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(cli.stdout, reply.body);
    }
    for query in [
        "",
        "?audio=auto",
        "?revision=2&frame=1",
        "?revision=2&loop=0",
        "?revision=2&quality=0",
        "?revision=2&audio=wav",
        "?revision=2&audio=auto&%61udio=none",
        "?revision=2&quality=80&quality=10",
        "?revision=2&scale=0",
        "?revision=2&background=%2312",
    ] {
        studio
            .get(&format!("/export.mov{query}"))
            .assert_status(400);
    }
    studio.get("/export.mov?revision=1").assert_status(409);
    studio
        .get("/export.mov?revision=2&board=missing")
        .assert_status(404);
    studio
        .get("/export.mov?revision=2&from=2&to=1")
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);
}

#[test]
fn studio_prores_download_requires_current_revision_and_valid_profile_options() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    for query in [
        "?profile=hq",
        "?revision=0&profile=unknown",
        "?revision=0&profile=hq&alpha=true",
        "?revision=0&profile=4444&alpha=true&background=%23123456",
        "?revision=0&profile=4444&alpha=1",
        "?revision=0&alpha=false&alpha=true",
        "?revision=0&quality=80",
    ] {
        studio
            .get(&format!("/export.prores.mov{query}"))
            .assert_status(400);
    }
    studio
        .get("/export.mov?revision=0&alpha=false")
        .assert_status(400);
    studio
        .get("/export.prores.mov?revision=1")
        .assert_status(409);
}

#[test]
fn studio_imports_quicktime_as_a_new_project_and_rejects_bad_uploads() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"badge","x":1,"y":2,"width":8,"height":6,"fill":"#2244aa"},
        {"op":"set_timeline","fps":12,"frames":2},
        {"op":"set_key","id":"badge","frame":0,"x":1},
        {"op":"set_key","id":"badge","frame":1,"x":10}
    ]})).assert_status(200);
    let persisted = fs::read(&studio.project).unwrap();
    let movie = studio.get("/export.mov?revision=1&audio=none");
    movie.assert_status(200);
    let upload = |media: &str, origin: &str, length: usize, file: &[u8]| {
        studio.raw(&format!(
            "POST /import-mov HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Type: {media}\r\nContent-Length: {length}\r\nX-Liris-Filename: Field%20notes.MOV\r\n\r\n",
            studio.authority,
        ), file)
    };
    let origin = format!("http://{}", studio.authority);
    upload(
        "video/quicktime",
        "http://example.invalid",
        movie.body.len(),
        &movie.body,
    )
    .assert_status(403);
    upload("application/octet-stream", &origin, 3, b"bad").assert_status(400);
    upload("video/quicktime", &origin, 32 * 1024 * 1024 + 1, b"").assert_status(400);
    upload("video/quicktime", &origin, 3, b"bad").assert_status(422);
    assert_eq!(studio.get("/projects").json().as_array().unwrap().len(), 1);

    let imported = upload("video/quicktime", &origin, movie.body.len(), &movie.body);
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Field notes");
    let url = info["url"].as_str().unwrap();
    let state = studio.get(&format!("{url}state")).json();
    assert_eq!(state["revision"], 0);
    assert_eq!(state["timeline"]["frames"], 2);
    assert_eq!(state["layers"][0]["id"], "video");
    let sequence = state["layers"][0]["raster"]["sequence"]["frames"]
        .as_array()
        .unwrap();
    assert_eq!(sequence.len(), 2);
    assert_ne!(sequence[0], sequence[1]);
    studio
        .get(&format!("{url}export.png?frame=1"))
        .assert_status(200);
    assert_eq!(fs::read(&studio.project).unwrap(), persisted);
}

#[test]
fn studio_linked_clips_follow_span_edits_and_revision_guards() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"badge","x":1,"y":2,"width":8,"height":6,"fill":"#2244aa"},
        {"op":"set_timeline","fps":12,"frames":3}
    ]})).assert_status(200);
    studio
        .post_wav(
            "/place-wav?id=tone&revision=1&start=0",
            "tone.wav",
            &support::pulse_wav(2, 48_000),
        )
        .assert_status(200);
    let movie = studio.get("/export.mov?revision=2");
    movie.assert_status(200);
    let imported = studio.raw(&format!(
        "POST /import-mov HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: video/quicktime\r\nContent-Length: {1}\r\nX-Liris-Filename: Linked.mov\r\n\r\n",
        studio.authority, movie.body.len()),
        &movie.body);
    imported.assert_status(201);
    let info = imported.json();
    let url = info["url"].as_str().unwrap();
    let read = || studio.get(&format!("{url}state")).json();
    let initial = read();
    assert_eq!(initial["audio"]["clips"][0]["linked_layer"], "video");
    assert_eq!(initial["audio"]["clips"][0]["length"], 12_000);
    let apply = |revision: u32, changes: Value| {
        studio.post(
            &format!("{url}apply"),
            json!({"revision":revision,"changes":changes}),
        )
    };
    apply(0, json!([{"op":"set_span","id":"video","start":1,"end":3}])).assert_status(200);
    let trimmed = read();
    assert_eq!(trimmed["audio"]["clips"][0]["start"], 4_000);
    assert_eq!(trimmed["audio"]["clips"][0]["offset"], 4_000);
    let preview = studio.post(
        &format!("{url}preview-edit"),
        json!({"revision":1,"change":{"op":"slip","id":"video","frames":-1}}),
    );
    preview.assert_status(200);
    let delta = preview.json();
    assert_eq!(delta["applied_frames"], -1);
    assert_eq!(
        delta["audio"][0],
        json!({
            "id":"soundtrack",
            "linked_layer":"video",
            "before":{"start":4000,"offset":4000,"length":8000},
            "after":{"start":4000,"offset":0,"length":8000}
        })
    );
    assert_eq!(read(), trimmed);
    apply(0, json!([{"op":"unlink","id":"video"}])).assert_status(409);
    apply(
        1,
        json!([{"op":"unlink","id":"video"},{"op":"link","id":"video","clip":"missing"}]),
    )
    .assert_status(422);
    assert_eq!(read(), trimmed);
    apply(
        1,
        json!([{"op":"unlink","id":"video"},{"op":"link","id":"video","clip":"soundtrack"}]),
    )
    .assert_status(200);
    apply(2, json!([{"op":"clear_span","id":"video"}])).assert_status(200);
    assert_eq!(read()["audio"]["clips"], initial["audio"]["clips"]);
}

#[test]
fn studio_ripple_preview_is_read_only_and_reports_independent_audio_shift() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":12,"frames":9}]}),
        )
        .assert_status(200);
    let frames: Vec<_> = (0..4)
        .map(|frame| {
            json!({
                "name":format!("take{frame}.png"),
                "png":STANDARD.encode(support::photo_png([frame * 60,20,90,255]))
            })
        })
        .collect();
    studio
        .post(
            "/place-sequence",
            json!({"revision":1,"id":"middle","start":2,"frames":frames}),
        )
        .assert_status(200);
    studio
        .post_wav(
            "/place-wav?id=tone&revision=2&start=24000",
            "tone.wav",
            &support::pulse_wav(2, 48_000),
        )
        .assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    let change = json!({"op":"ripple","id":"@selection","edge":"out","frames":-1});
    let preview = studio.post("/preview-edit", json!({"revision":3,"change":change}));
    preview.assert_status(200);
    let preview = preview.json();
    assert_eq!(preview["revision"], 3);
    assert_eq!(preview["timeline"], json!({"before":9,"after":8}));
    assert_eq!(
        preview["layers"][0]["after"],
        json!({"start":2,"end":5,"source_in":0,"source_out":3})
    );
    let audio = &preview["audio"][0];
    assert_eq!(audio["id"], "tone");
    assert_eq!(audio.get("linked_layer"), Some(&Value::Null));
    assert_eq!(audio["before"]["start"], 24_000);
    assert_eq!(audio["after"]["start"], 20_000);
    assert_eq!(audio["before"]["length"], audio["after"]["length"]);
    studio
        .post("/preview-edit", json!({"revision":2,"change":change}))
        .assert_status(409);
    for bad in [
        json!({"op":"ripple","id":"middle","edge":"out","frames":1.5}),
        json!({"op":"ripple","id":["middle"],"edge":"out","frames":-1}),
        json!({"op":"ripple","id":"middle","edge":"out","frames":-1,"timeline":{"after":1}}),
    ] {
        studio
            .post("/preview-edit", json!({"revision":3,"change":bad}))
            .assert_status(422);
    }
    studio
        .post("/apply", json!({"revision":2,"changes":[change]}))
        .assert_status(409);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    studio
        .post("/apply", json!({"revision":3,"changes":[change]}))
        .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 4);
    assert_eq!(state["timeline"]["frames"], 8);
    assert_eq!(state["audio"]["clips"][0]["start"], 20_000);
}

#[test]
fn studio_place_mov_writes_guarded_linked_picture_and_sound_to_project_prefix() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"badge","x":1,"y":2,"width":8,"height":6,"fill":"#2244aa"},
        {"op":"set_timeline","fps":12,"frames":4}
    ]})).assert_status(200);
    studio
        .post_wav(
            "/place-wav?id=tone&revision=1&start=0",
            "tone.wav",
            &support::pulse_wav(2, 48_000),
        )
        .assert_status(200);
    let movie = studio.get("/export.mov?revision=2");
    movie.assert_status(200);
    let created = studio.post("/new", json!({"name":"Cut","width":64,"height":32}));
    created.assert_status(201);
    let info = created.json();
    let url = info["url"].as_str().unwrap();
    studio
        .post(
            &format!("{url}apply"),
            json!({"revision":0,"changes":[
                {"op":"set_timeline","fps":12,"frames":3}
            ]}),
        )
        .assert_status(200);
    let upload = |query: &str, media: &str, bytes: &[u8], size: usize| {
        studio.raw(&format!(
            "POST {url}place-mov?{query} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nContent-Length: {size}\r\n\r\n",
            studio.authority),
            bytes,
        )
    };
    let root = fs::read(&studio.project).unwrap();
    let state = || studio.get(&format!("{url}state")).json();
    let initial = state();
    for query in [
        "id=take",
        "revision=1",
        "revision=1&id=take&silent=false",
        "revision=1&id=take&from=+1",
        "revision=1&id=take&from=0&%66rom=1",
        "revision=1&id=take&url=file:///etc/passwd",
    ] {
        upload(query, "video/quicktime", &movie.body, movie.body.len()).assert_status(400);
    }
    upload(
        "revision=1&id=take",
        "video/quicktime",
        b"",
        32 * 1024 * 1024 + 1,
    )
    .assert_status(400);
    upload("revision=1&id=take", "application/octet-stream", b"bad", 3).assert_status(400);
    upload("revision=1&id=take", "video/quicktime", b"bad", 3).assert_status(422);
    upload(
        "revision=0&id=take",
        "video/quicktime",
        &movie.body,
        movie.body.len(),
    )
    .assert_status(409);
    assert_eq!(state(), initial);
    let result = upload(
        "revision=1&id=take&start=4&from=1&to=2",
        "video/quicktime",
        &movie.body,
        movie.body.len(),
    );
    result.assert_status(200);
    assert_eq!(result.json(), json!({"revision":2,"action":"place-mov"}));
    let placed = state();
    assert_eq!(placed["layers"][0]["span"], json!({"start":4,"end":6}));
    assert_eq!(placed["audio"]["clips"][0]["linked_layer"], "take");
    assert_eq!(placed["audio"]["clips"][0]["offset"], 4_000);
    upload(
        "revision=2&id=tail&from=2&to=2&silent=true",
        "video/quicktime",
        &movie.body,
        movie.body.len(),
    )
    .assert_status(200);
    assert_eq!(state()["audio"]["clips"], placed["audio"]["clips"]);
    assert_eq!(state()["selection"], "tail");
    upload(
        "revision=3&id=one&from=2&to=2",
        "video/quicktime",
        &movie.body,
        movie.body.len(),
    )
    .assert_status(200);
    let one = state();
    assert_eq!(one["layers"][2]["span"], json!({"start":0,"end":1}));
    assert_eq!(one["audio"]["clips"][1]["linked_layer"], "one");
    assert_eq!(fs::read(&studio.project).unwrap(), root);
}

#[test]
fn studio_video_lanes_matches_cli_and_optionally_pins_revision() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.get("/video-lanes").assert_status(422);
    let created = studio.post("/new", json!({"name":"Cut","width":64,"height":32}));
    created.assert_status(201);
    let info = created.json();
    let url = info["url"].as_str().unwrap();
    studio.post(&format!("{url}apply"),json!({"revision":0,"changes":[
        {"op":"set_timeline","fps":29.97,"frames":20},
        {"op":"create","kind":"rectangle","id":"title","x":1,"y":2,"width":8,"height":6,"fill":"#2244aa"},
        {"op":"set_span","id":"title","start":3,"end":6}
    ]})).assert_status(200);
    studio
        .post_wav(
            &format!("{url}place-wav?id=tone&revision=1&start=4804"),
            "tone.wav",
            &support::pulse_wav(2, 48_000),
        )
        .assert_status(200);
    let setup = studio.get(&format!("{url}setup")).json();
    let path = setup["project"].as_str().unwrap();
    let before = fs::read(path).unwrap();
    let response = studio.get(&format!("{url}video-lanes?revision=2"));
    response.assert_status(200);
    let projected = response.json();
    assert_eq!(projected, studio.get(&format!("{url}video-lanes")).json());
    assert_eq!(projected["audio"][0]["start"], 3);
    assert_eq!(projected["audio"][0]["end"], 11);
    assert_eq!(projected["video"][0]["id"], "title");
    assert_eq!(projected["revision"], 2);
    let output = workspace
        .liris()
        .args(["video", "lanes", path, "--if-revision", "2"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        projected
    );
    studio
        .get(&format!("{url}video-lanes?revision=1"))
        .assert_status(409);
    for query in [
        "?revision=-1",
        "?revision=2&revision=2",
        "?foo=2",
        "?revision=%FF",
    ] {
        studio
            .get(&format!("{url}video-lanes{query}"))
            .assert_status(400);
    }
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn studio_video_seek_matches_cli_and_checks_revision_without_editing_history() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .get("/video-seek?revision=0&from=0&to=end")
        .assert_status(422);
    let created = studio.post("/new", json!({"name":"Cut","width":64,"height":32}));
    created.assert_status(201);
    let info = created.json();
    let url = info["url"].as_str().unwrap();
    studio.post(&format!("{url}apply"), json!({"revision":0,"changes":[
        {"op":"set_timeline","fps":24,"frames":20},
        {"op":"create","kind":"rectangle","id":"title","x":1,"y":2,"width":8,"height":6,"fill":"#2244aa"},
        {"op":"set_span","id":"title","start":3,"end":20},
        {"op":"select","id":"title"}
    ]})).assert_status(200);
    let setup = studio.get(&format!("{url}setup")).json();
    let path = setup["project"].as_str().unwrap();
    let before = fs::read(path).unwrap();
    let seek = |query: &str| studio.get(&format!("{url}video-seek?{query}"));
    let response = seek("revision=1&from=4&to=next-edit&track=video-1");
    response.assert_status(200);
    let body = response.json();
    assert_eq!(body["frame"], 20);
    assert_eq!(body["preview_frame"], 19);
    assert_eq!(body["matches"][0]["id"], "title");
    let output = workspace
        .liris()
        .args([
            "video",
            "seek",
            path,
            "--from",
            "4",
            "--to",
            "next-edit",
            "--track",
            "video-1",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        body
    );
    let clip = seek("revision=1&from=4&to=clip-end&clip=video%3Atitle");
    clip.assert_status(200);
    assert_eq!(clip.json()["frame"], 19);
    seek("revision=0&from=4&to=next-edit").assert_status(409);
    seek("from=4&to=next-edit").assert_status(400);
    seek("revision=1&from=4&from=2&to=next-edit").assert_status(400);
    seek("revision=1&from=4&to=next-edit&track=nope").assert_status(422);
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn studio_span_preview_matches_cli_and_rejects_stale_and_invalid_edits() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"set_timeline","fps":12,"frames":10},
        {"op":"create","kind":"rectangle","id":"title","x":1,"y":2,"width":8,"height":6,"fill":"#2244aa"},
        {"op":"set_span","id":"title","start":3,"end":7},
        {"op":"set_key","id":"title","frame":4,"x":9},
        {"op":"create","kind":"rectangle","id":"untimed","x":0,"y":0,"width":1,"height":1},
        {"op":"select","id":"title"}
    ]})).assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    let change = json!({"op":"move_span","id":"@selection","start":2});
    let preview = studio.post("/preview-edit", json!({"revision":1,"change":change}));
    preview.assert_status(200);
    let preview = preview.json();
    assert_eq!(
        preview,
        json!({"op":"move_span","revision":1,"layers":[
            {"id":"title","before":{"start":3,"end":7},"after":{"start":2,"end":6},"key_shift":-1}
        ]})
    );
    let output = workspace
        .liris()
        .args([
            "video",
            "preview-edit",
            "main.json",
            &change.to_string(),
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        preview
    );

    let trim = json!({"op":"set_span","id":"untimed","start":4,"end":8});
    let projected = studio.post("/preview-edit", json!({"revision":1,"change":trim}));
    projected.assert_status(200);
    assert_eq!(
        projected.json()["layers"][0],
        json!({"id":"untimed","key_shift":0,
        "before":{"start":0,"end":10},"after":{"start":4,"end":8}})
    );
    studio
        .post("/preview-edit", json!({"revision":0,"change":change}))
        .assert_status(409);
    studio
        .post("/preview-edit", json!({"change":change}))
        .assert_status(400);
    for invalid in [
        json!({"op":"move_span","id":"title","start":9}),
        json!({"op":"set_span","id":"title","start":4,"end":4}),
        json!({"op":"set_span","id":"title","start":4,"end":8,"key_shift":1}),
    ] {
        studio
            .post("/preview-edit", json!({"revision":1,"change":invalid}))
            .assert_status(422);
    }
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    studio
        .post("/apply", json!({"revision":1,"changes":[change,trim]}))
        .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["layers"][0]["span"], json!({"start":2,"end":6}));
    assert_eq!(state["layers"][0]["keyframes"][0]["frame"], 3);
    assert_eq!(state["layers"][1]["span"], json!({"start":4,"end":8}));
}

#[test]
fn studio_otio_and_fcpxml_download_match_guarded_cli_and_reject_invalid_requests() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    let studio = {
        workspace.draw(&["new", "main.json", "--width", "2", "--height", "2"]);
        workspace.serve(&["main.json", "--title", "Editorial Cut"])
    };
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":12,"frames":8}]}),
        )
        .assert_status(200);
    let frames: Vec<_> = (0..4)
        .map(|frame| {
            json!({
                "name":format!("take{frame}.png"),
                "png":STANDARD.encode(support::photo_png([frame * 60,20,90,255]))
            })
        })
        .collect();
    studio
        .post(
            "/place-sequence",
            json!({"revision":1,"id":"take","start":2,"frames":frames}),
        )
        .assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[{"op":"set_span","id":"take","start":3,"end":5}]}),
        )
        .assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    let upload = |endpoint: &str, media: &str, size: usize, input: &[u8], filename: &str| {
        studio.raw(
            &format!(
                "POST {endpoint} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nContent-Length: {size}\r\nX-Liris-Filename: {filename}\r\n\r\n",
                studio.authority,
            ),
            input,
        )
    };
    upload(
        "/import-timeline",
        "application/zip",
        3,
        b"bad",
        "Broken.zip",
    )
    .assert_status(422);
    upload(
        "/import-timeline",
        "application/zip",
        64 * 1024 * 1024 + 1,
        b"",
        "Large.zip",
    )
    .assert_status(400);
    upload(
        "/import-timeline",
        "application/octet-stream",
        3,
        b"bad",
        "Wrong.zip",
    )
    .assert_status(400);
    assert_eq!(studio.get("/projects").json().as_array().unwrap().len(), 1);
    for format in ["otio", "fcpxml"] {
        let route = format!("/export.{format}.zip");
        let export = studio.get(&format!("{route}?revision=3"));
        export.assert_status(200);
        assert!(export.headers.contains("content-type: application/zip"));
        assert!(
            export
                .headers
                .contains(&format!("editorial-cut.{format}.zip"))
        );
        let cli = workspace
            .liris()
            .args([
                "video",
                &format!("export-{format}"),
                "main.json",
                "-",
                "--if-revision",
                "3",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(export.body, cli.stdout);
        let filename = format!("Fresh%20Cut.{format}.ZIP");
        if format == "fcpxml" {
            upload(
                "/import-otio",
                "application/zip",
                export.body.len(),
                &export.body,
                &filename,
            )
            .assert_status(422);
        }
        let imported = upload(
            "/import-timeline",
            "application/zip",
            export.body.len(),
            &export.body,
            &filename,
        );
        imported.assert_status(201);
        let info = imported.json();
        assert_eq!(info["name"], "Fresh Cut");
        let url = info["url"].as_str().unwrap();
        let state = studio.get(&format!("{url}state")).json();
        assert_eq!(state["revision"], 0);
        assert_eq!(state["timeline"]["frames"], 8);
        assert_eq!(state["layers"][0]["span"], json!({"start":3,"end":5}));
        for query in [
            "",
            "?width=2",
            "?revision=-3",
            "?revision=3&revision=3",
            "?revision=3&frame=0",
        ] {
            studio.get(&format!("{route}{query}")).assert_status(400);
        }
        studio
            .get(&format!("{route}?revision=2"))
            .assert_status(409);
    }
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                {"op":"create","id":"untimed","kind":"rectangle","x":0,"y":0,"width":2,"height":2}
            ]}),
        )
        .assert_status(200);
    studio.get("/export.otio.zip?revision=4").assert_status(422);
    studio
        .get("/export.fcpxml.zip?revision=4")
        .assert_status(422);
}

#[test]
fn disconnecting_otio_or_fcpxml_download_releases_the_shared_export_slot() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    // Keep enough frames to observe the active export while limiting the
    // PNG decode work in the setup request on slower debug builds.
    const SIDE: u32 = 192;
    let side = SIDE.to_string();
    let workspace = Workspace::new();
    workspace.draw(&["new", "main.json", "--width", &side, "--height", &side]);
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":12,"frames":48}]}),
        )
        .assert_status(200);
    let mut images = Vec::new();
    for color in [[30, 110, 210, 255], [170, 90, 40, 255]] {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, SIDE, SIDE);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&color.repeat((SIDE * SIDE) as usize))
            .unwrap();
        writer.finish().unwrap();
        images.push(STANDARD.encode(bytes));
    }
    let frames: Vec<_> = (0..48)
        .map(|frame| {
            json!({
                "name":format!("take{frame}.png"),
                "png":images[frame % images.len()]
            })
        })
        .collect();
    studio
        .post(
            "/place-sequence",
            json!({"revision":1,"id":"take","frames":frames}),
        )
        .assert_status(200);
    let probe = || studio.get("/export.png?board=missing");
    let wait_for_free = || {
        let until = Instant::now() + IO_TIMEOUT;
        loop {
            let response = probe();
            if response.status == 404 {
                break;
            }
            response.assert_status(503);
            assert!(
                Instant::now() < until,
                "disconnected timeline export still holds the render slot"
            );
            thread::sleep(Duration::from_millis(5));
        }
    };
    for format in ["otio", "fcpxml"] {
        let until = Instant::now() + IO_TIMEOUT;
        let client = loop {
            wait_for_free();
            let mut client = TcpStream::connect(&studio.authority).unwrap();
            write!(
                client,
                "GET /export.{format}.zip?revision=2 HTTP/1.1\r\nHost: {}\r\n\r\n",
                studio.authority
            )
            .unwrap();
            thread::sleep(Duration::from_millis(5));
            let response = probe();
            if response.status == 503 {
                break client;
            }
            response.assert_status(404);
            drop(client);
            assert!(
                Instant::now() < until,
                "{format} export never acquired the render slot"
            );
        };
        client.shutdown(Shutdown::Both).unwrap();
        wait_for_free();
        studio.get("/export.png").assert_status(200);
    }
}

#[test]
fn studio_imports_otio_as_new_project_and_rejects_failed_uploads() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.draw(&["new", "main.json", "--width", "2", "--height", "2"]);
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":12,"frames":8}]}),
        )
        .assert_status(200);
    let frames: Vec<_> = (0..4)
        .map(|frame| {
            json!({
                "name":format!("take{frame}.png"),
                "png":STANDARD.encode(support::photo_png([frame * 60,20,90,255]))
            })
        })
        .collect();
    studio
        .post(
            "/place-sequence",
            json!({"revision":1,"id":"take","start":2,"frames":frames}),
        )
        .assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[{"op":"set_span","id":"take","start":3,"end":5}]}),
        )
        .assert_status(200);
    let archive = studio.get("/export.otio.zip?revision=3");
    archive.assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    let upload = |type_, origin, size, bytes: &[u8]| {
        studio.raw(&format!(
        "POST /import-otio HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Type: {type_}\r\nContent-Length: {size}\r\nX-Liris-Filename: Forest%20Edit.OTIO.ZIP\r\n\r\n",
        studio.authority,
    ),bytes)
    };
    let origin = format!("http://{}", studio.authority);
    upload(
        "application/zip",
        "http://example.invalid",
        archive.body.len(),
        &archive.body,
    )
    .assert_status(403);
    upload("application/octet-stream", &origin, 3, b"bad").assert_status(400);
    upload("application/zip", &origin, 64 * 1024 * 1024 + 1, b"").assert_status(400);
    upload("application/zip", &origin, 3, b"bad").assert_status(422);
    assert_eq!(studio.get("/projects").json().as_array().unwrap().len(), 1);

    let response = upload(
        "application/zip",
        &origin,
        archive.body.len(),
        &archive.body,
    );
    response.assert_status(201);
    let entry = response.json();
    assert_eq!(entry["name"], "Forest Edit");
    let url = entry["url"].as_str().unwrap();
    let added = studio.get(&format!("{url}state")).json();
    assert_eq!(added["revision"], 0);
    assert_eq!(added["timeline"]["frames"], 8);
    assert_eq!(added["layers"][0]["span"], json!({"start":3,"end":5}));
    assert_eq!(
        added["layers"][0]["raster"]["sequence"]["frames"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(fs::read(&studio.project).unwrap(), before);
}

#[test]
fn studio_imports_flat_otio_only_with_explicit_valid_movie_audio_references() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":12,"frames":4}]}),
        )
        .assert_status(200);
    let wav = support::pulse_wav(2, 48_000);
    studio
        .post_wav("/place-wav?id=tone&revision=1&start=0", "tone.wav", &wav)
        .assert_status(200);
    let movie = studio.get("/export.mov?revision=2");
    movie.assert_status(200);
    let silent = studio.get("/export.mov?revision=2&audio=none");
    silent.assert_status(200);
    let time = |value| json!({"OTIO_SCHEMA":"RationalTime.1","value":value,"rate":12});
    let range = |start, len| json!({"OTIO_SCHEMA":"TimeRange.1","start_time":time(start),"duration":time(len)});
    let clip = |name, url, start, len, available| {
        json!({
            "OTIO_SCHEMA":"Clip.2","name":name,"source_range":range(start,len),
            "active_media_reference_key":"DEFAULT_MEDIA",
            "media_references":{"DEFAULT_MEDIA":{"OTIO_SCHEMA":"ExternalReference.1",
                "target_url":url,"available_range":range(0,available)}}
        })
    };
    let upload = |url| {
        let document = json!({"OTIO_SCHEMA":"Timeline.1","tracks":{"OTIO_SCHEMA":"Stack.1","children":[
            {"OTIO_SCHEMA":"Track.1","kind":"Video","children":[clip("Picture","media/source.mov",0,3,4)]},
            {"OTIO_SCHEMA":"Track.1","kind":"Audio","children":[
                clip("Movie audio",url,1,1,4),
                clip("WAV audio","media/tone.wav",1,1,3)
            ]}
        ]}});
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (path, bytes) in [
            ("timeline.otio", document.to_string().as_bytes()),
            ("media/source.mov", movie.body.as_slice()),
            ("media/tone.wav", wav.as_slice()),
        ] {
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(bytes).unwrap();
        }
        if url == "media/silent.mov" {
            zip.start_file("media/silent.mov", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(&silent.body).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        studio.raw(&format!(
            "POST /import-otio HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/zip\r\nContent-Length: {1}\r\nX-Liris-Filename: Source%20Edit.otio.zip\r\n\r\n",
            studio.authority,bytes.len()
        ),&bytes)
    };
    upload("media/silent.mov").assert_status(422);
    assert_eq!(studio.get("/projects").json().as_array().unwrap().len(), 1);
    let created = upload("media/source.mov");
    created.assert_status(201);
    let info = created.json();
    assert_eq!(info["name"], "Source Edit");
    let url = info["url"].as_str().unwrap();
    let state = studio.get(&format!("{url}state")).json();
    let audio = state["audio"]["clips"].as_array().unwrap();
    assert_eq!(audio.len(), 2);
    assert_eq!(audio[0]["start"], 0);
    assert_eq!(audio[1]["start"], 4_000);
    for clip in audio {
        assert_eq!(clip["offset"], 4_000);
        assert_eq!(clip["length"], 4_000);
        assert!(clip.get("linked_layer").is_none());
    }
}

#[test]
fn studio_heal_matches_cli_pixels_and_guards_the_shared_stroke() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post_png(
            "/place-png?id=target&revision=0&x=0&y=0",
            "target.png",
            &support::heal_png(true),
        )
        .assert_status(200);
    studio
        .post_png(
            "/place-png?id=sample&revision=1&x=80&y=0",
            "sample.png",
            &support::heal_png(false),
        )
        .assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"set","id":"sample","locked":true},{"op":"select","id":"target"}
            ]}),
        )
        .assert_status(200);
    let before = studio.get("/state").json();
    let saved = fs::read(&studio.project).unwrap();
    let heal = json!({"op":"heal","id":"@selection","points":[[20.5,20.5]],"offset":[-1,0],"source_layer":"sample","size":18,"flow":0.5});
    studio
        .post("/apply", json!({"revision":2,"changes":[heal]}))
        .assert_status(409);
    studio.post("/apply",json!({"revision":3,"changes":[heal,{
        "op":"heal","id":"target","points":[[20.5,20.5]],"offset":[0,0],"source_layer":"missing","size":18
    }]})).assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
    studio
        .post("/apply", json!({"revision":3,"changes":[heal]}))
        .assert_status(200);
    let api = studio.get("/state").json();
    let digest = api["layers"][0]["raster"]["asset"].as_str().unwrap();
    let raster = studio.get(&format!("/assets/{digest}.png"));
    raster.assert_status(200);
    let pixels = resvg::tiny_skia::Pixmap::decode_png(&raster.body).unwrap();
    let center = (20 * 40 + 20) * 4;
    assert_eq!(&pixels.data()[center..center + 4], &[95, 95, 95, 255]);
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"], before["layers"]);
    let cli = workspace
        .liris()
        .args([
            "photo",
            "heal",
            "main.json",
            "@selection",
            "--points",
            "[[20.5,20.5]]",
            "--offset",
            "-1,0",
            "--source-layer",
            "sample",
            "--size",
            "18",
            "--flow",
            "0.5",
            "--if-revision",
            "5",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(studio.get("/state").json()["layers"], api["layers"]);
    assert_eq!(
        studio.get(&format!("/assets/{digest}.png")).body,
        raster.body
    );
}

#[test]
fn studio_repair_import_and_edit_match_cli_and_reject_invalid_batches() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let input = support::heal_png(true);
    let imported = studio.post_png("/import-png", "Blemish.png", &input);
    imported.assert_status(201);
    let info = imported.json();
    let url = info["url"].as_str().unwrap();
    let setup = studio.get(&format!("{url}setup")).json();
    let project = setup["project"].as_str().unwrap();
    let apply = |revision, changes: Value| {
        studio.post(
            &format!("{url}apply"),
            json!({"revision":revision,"changes":changes}),
        )
    };
    let before = studio.get(&format!("{url}state")).json();
    let before_bytes = fs::read(project).unwrap();
    let edit = json!({"op":"repair","id":"@selection","method":"texture","preserve_edges":true,"stroke_smoothing":12.5,"points":[[20.5,20.5],[26.5,23.5],[25.5,28.5]],"size":12});
    let preview = |revision, change: Value| {
        studio.post(
            &format!("{url}preview-repair"),
            json!({"revision":revision,"change":change}),
        )
    };
    preview(1, edit.clone()).assert_status(409);
    preview(0, json!({"op":"delete","id":"@selection"})).assert_status(422);
    let mut unsupported = edit.clone();
    unsupported["method"] = json!("proximity");
    preview(0, unsupported.clone()).assert_status(422);
    apply(0, json!([unsupported])).assert_status(422);
    let mut invalid = edit.clone();
    invalid["stroke_smoothing"] = json!("true");
    preview(0, invalid.clone()).assert_status(422);
    apply(0, json!([invalid])).assert_status(422);
    let proposed = preview(0, edit.clone());
    proposed.assert_status(200);
    let cli_preview = workspace
        .liris()
        .args([
            "photo",
            "preview-repair",
            project,
            "@selection",
            "-",
            "--points",
            "[[20.5,20.5],[26.5,23.5],[25.5,28.5]]",
            "--method",
            "texture",
            "--preserve-edges",
            "true",
            "--stroke-smoothing",
            "12.5",
            "--size",
            "12",
            "--if-revision",
            "0",
        ])
        .output()
        .unwrap();
    assert!(
        cli_preview.status.success(),
        "{}",
        String::from_utf8_lossy(&cli_preview.stderr)
    );
    assert_eq!(cli_preview.stdout, proposed.body);
    apply(1, json!([edit])).assert_status(409);
    apply(
        0,
        json!([edit,{"op":"repair","id":"@selection","points":[[20.5,20.5]],"offset":[0,0]}]),
    )
    .assert_status(422);
    assert_eq!(fs::read(project).unwrap(), before_bytes);
    apply(0, json!([edit])).assert_status(200);
    let after = studio.get(&format!("{url}state")).json();
    let png = studio.get(&format!("{url}export.png"));
    png.assert_status(200);
    assert_eq!(png.body, proposed.body);
    let pixels = resvg::tiny_skia::Pixmap::decode_png(&png.body).unwrap();
    let spot = (20 * 40 + 20) * 4;
    assert_eq!(&pixels.data()[spot..spot + 4], &[160, 160, 160, 255]);

    studio
        .post(&format!("{url}undo"), json!({"revision":1}))
        .assert_status(200);
    assert_eq!(
        studio.get(&format!("{url}state")).json()["layers"],
        before["layers"]
    );
    let cli = workspace
        .liris()
        .args([
            "photo",
            "repair",
            project,
            "@selection",
            "--points",
            "[[20.5,20.5],[26.5,23.5],[25.5,28.5]]",
            "--method",
            "texture",
            "--preserve-edges",
            "true",
            "--stroke-smoothing",
            "12.5",
            "--size",
            "12",
            "--if-revision",
            "2",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(
        studio.get(&format!("{url}state")).json()["layers"],
        after["layers"]
    );
    assert_eq!(studio.get(&format!("{url}export.png")).body, png.body);
    let id = before["layers"][0]["id"].as_str().unwrap();
    apply(3, json!([{"op":"set","id":id,"locked":true}])).assert_status(200);
    let locked = fs::read(project).unwrap();
    apply(4, json!([edit])).assert_status(422);
    assert_eq!(fs::read(project).unwrap(), locked);
}

#[test]
fn studio_layer_mask_exposes_alpha_assets_and_shares_revision_history() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let row = [[51, 92, 101, 0], [130, 62, 22, 128], [42, 84, 126, 255]];
    studio
        .post_png(
            "/place-png?id=target&revision=0&x=0&y=0",
            "scan.png",
            &support::clone_png_row(&row),
        )
        .assert_status(200);
    let initial = studio.get("/state").json();
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"add_mask","id":"@selection","from":"alpha"}]}),
        )
        .assert_status(200);
    let state = studio.get("/state").json();
    let layer = &state["layers"][0]["raster"];
    let get_asset = |digest: &Value| {
        let reply = studio.get(&format!("/assets/{}.png", digest.as_str().unwrap()));
        reply.assert_status(200);
        let mut decoder = png::Decoder::new(std::io::Cursor::new(&reply.body))
            .read_info()
            .unwrap();
        let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
        let output = decoder.next_frame(&mut pixels).unwrap();
        assert_eq!(output.color_type, png::ColorType::Rgba);
        pixels.truncate(output.buffer_size());
        pixels
    };
    assert_eq!(
        get_asset(&layer["mask"]["asset"]),
        [
            [255, 255, 255, 0],
            [255, 255, 255, 128],
            [255, 255, 255, 255]
        ]
        .as_flattened()
    );
    assert_eq!(
        get_asset(&layer["asset"]),
        [[51, 92, 101, 255], [130, 62, 22, 255], [42, 84, 126, 255]].as_flattened()
    );
    let before = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"remove_mask","id":"target"}]}),
        )
        .assert_status(409);
    studio.post("/apply",json!({"revision":2,"changes":[
        {"op":"set_mask","id":"target","density":0.5},{"op":"set_mask","id":"target","density":-1}
    ]})).assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    let cli = workspace
        .liris()
        .args([
            "photo",
            "set-mask",
            "main.json",
            "target",
            "--enabled",
            "false",
            "--if-revision",
            "2",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let disabled = studio.get("/state").json();
    assert_eq!(disabled["layers"][0]["raster"]["mask"]["enabled"], false);
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[{"op":"apply_mask","id":"target"}]}),
        )
        .assert_status(200);
    let applied = studio.get("/state").json();
    assert_eq!(applied["layers"][0]["raster"]["asset"], layer["asset"]);
    assert!(applied["layers"][0]["raster"].get("mask").is_none());
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    studio
        .post("/undo", json!({"revision":5}))
        .assert_status(200);
    studio
        .post("/undo", json!({"revision":6}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"], initial["layers"]);
    studio
        .post(
            "/apply",
            json!({"revision":7,"changes":[{"op":"set","id":"target","locked":true}]}),
        )
        .assert_status(200);
    let locked = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":8,"changes":[{"op":"add_mask","id":"target","from":"reveal"}]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), locked);
}

#[test]
fn studio_sprite_sheet_download_matches_cli_and_checks_revision_and_options() {
    let workspace = Workspace::new();
    workspace.draw(&["new", "main.json", "--width", "8", "--height", "6"]);
    let studio = workspace.serve(&["main.json", "--title", "Character Sheet"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"mark","kind":"rectangle","x":0,"y":0,"width":2,"height":2,"fill":"#2299cc"},
        {"op":"set_timeline","fps":60,"frames":4},
        {"op":"set_key","id":"mark","frame":0,"x":0},
        {"op":"set_key","id":"mark","frame":3,"x":6}
    ]})).assert_status(200);
    let saved = fs::read(&studio.project).unwrap();
    let response = studio.get("/export.sprite-sheet.zip?revision=1&board=main&scale=2&background=%23123456&from=1&to=3&columns=9&padding=1");
    response.assert_status(200);
    assert!(response.headers.contains("content-type: application/zip"));
    assert!(
        response
            .headers
            .contains("character-sheet-main.sprite-sheet.zip")
    );
    let output = workspace
        .liris()
        .args([
            "draw",
            "render",
            "main.json",
            "-",
            "--format",
            "sprite-sheet",
            "--board",
            "main",
            "--scale",
            "2",
            "--background",
            "#123456",
            "--from",
            "1",
            "--to",
            "3",
            "--columns",
            "9",
            "--padding",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(response.body, output.stdout);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&response.body)).unwrap();
    let manifest: Value = serde_json::from_reader(zip.by_name("sheet.json").unwrap()).unwrap();
    assert_eq!(manifest["meta"]["size"], json!({"w":50,"h":12}));
    assert_eq!(manifest["frames"]["sheet_0004"]["duration"], 20);
    for query in [
        "",
        "?revision=1&columns=0",
        "?revision=1&columns=601",
        "?revision=1&padding=16385",
        "?revision=1&padding=2&%70adding=1",
        "?revision=1&frame=0",
        "?revision=1&loop=0",
        "?revision=1&quality=90",
        "?revision=1&scale=0",
        "?revision=1&background=%2312",
    ] {
        studio
            .get(&format!("/export.sprite-sheet.zip{query}"))
            .assert_status(400);
    }
    studio
        .get("/export.sprite-sheet.zip?revision=0")
        .assert_status(409);
    studio
        .get("/export.sprite-sheet.zip?revision=1&board=missing")
        .assert_status(404);
    studio
        .get("/export.sprite-sheet.zip?revision=1&padding=16384")
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
}

#[test]
fn studio_lottie_payload_modes_match_cli_and_enforce_revision_and_options() {
    let workspace = Workspace::new();
    workspace.draw(&["new", "main.json", "--width", "8", "--height", "6"]);
    let studio = workspace.serve(&["main.json", "--title", "Character motion"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"mark","kind":"rectangle","x":0,"y":0,"width":2,"height":2,
         "gradient":{"kind":"linear","x1":0,"y1":0,"x2":1,"y2":0,
          "stops":[{"offset":0,"color":"#2299cc"},{"offset":1,"color":"#f40"}]}},
        {"op":"create","id":"accent","kind":"ellipse","x":0,"y":0,"width":2,"height":2,"fill":"#fde"},
        {"op":"group","id":"inner","members":["mark","accent"]},
        {"op":"transform","id":"inner","matrix":[1,0,0,1,2,1]},
        {"op":"create","id":"window","kind":"rectangle","x":1,"y":0,"width":5,"height":5,"fill":"#fff"},
        {"op":"group","id":"outer","members":["inner","window"]},
        {"op":"clip","id":"outer","mask":"window"},
        {"op":"transform","id":"outer","matrix":[0,1,-1,0,5,0]},
        {"op":"set_timeline","fps":12,"frames":4},
        {"op":"set_key","id":"window","frame":0,"shape":{"kind":"rectangle","width":4,"height":4,"fill":"#000000"}},
        {"op":"set_key","id":"window","frame":3,"shape":{"kind":"ellipse","width":6,"height":5,"fill":"#ffffff"}},
        {"op":"set_key","id":"mark","frame":0,"x":0},
        {"op":"set_key","id":"mark","frame":3,"x":3},
        {"op":"set_span","id":"accent","start":2,"end":4}
    ]})).assert_status(200);
    let saved = fs::read(&studio.project).unwrap();
    for mode in ["vector", "frames"] {
        let response = studio.get(&format!("/export.lottie.json?revision=1&board=main&scale=2&background=%23123456&from=1&to=2&lottie_mode={mode}"));
        response.assert_status(200);
        assert!(response.headers.contains("content-type: application/json"));
        assert!(
            response
                .headers
                .contains("character-motion-main.lottie.json")
        );
        let document = response.json();
        assert_eq!(document["ip"].as_f64(), Some(0.0));
        assert_eq!(document["op"].as_f64(), Some(2.0));
        assert_eq!(document["w"], 16);
        assert_eq!(document["h"], 12);
        if mode == "vector" {
            let find_layer = |layers: &Value, name: &str| {
                layers
                    .as_array()
                    .unwrap()
                    .iter()
                    .position(|layer| layer["nm"] == name)
                    .unwrap_or_else(|| panic!("missing Lottie layer {name} in {layers}"))
            };
            let root = &document["layers"];
            let outer = &root[find_layer(root, "outer")];
            let assets = document["assets"].as_array().unwrap();
            assert_eq!(outer["ty"], 0);
            assert_eq!(outer["ks"]["r"]["k"].as_f64(), Some(90.0));
            let clip = &outer["masksProperties"][0];
            assert_eq!(clip["mode"], "a");
            assert_eq!(clip["pt"]["a"], 1);
            let masks = clip["pt"]["k"].as_array().unwrap();
            assert_eq!(masks.first().unwrap()["t"].as_f64(), Some(0.0));
            assert_eq!(masks.last().unwrap()["t"].as_f64(), Some(1.0));
            assert_eq!(masks.first().unwrap()["s"][0]["c"], true);
            assert_ne!(masks.first().unwrap()["s"], masks.last().unwrap()["s"]);
            assert!(assets.iter().all(|asset| asset.get("p").is_none()));
            let outer_layers = &assets
                .iter()
                .find(|asset| asset["id"] == outer["refId"])
                .unwrap()["layers"];
            let inner = &outer_layers[find_layer(outer_layers, "inner")];
            assert_eq!(inner["ty"], 0);
            let inner_layers = &assets
                .iter()
                .find(|asset| asset["id"] == inner["refId"])
                .unwrap()["layers"];
            let mark = &inner_layers[find_layer(inner_layers, "mark")];
            assert_eq!(mark["ty"], 4);
            assert_eq!(mark["ks"]["p"]["a"], 1);
            assert!(
                mark["shapes"][0]["it"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|paint| paint["ty"] == "gf" && paint["g"]["p"] == 2)
            );
            let accent = &inner_layers[find_layer(inner_layers, "accent")];
            assert_eq!(accent["ip"].as_f64(), Some(1.0));
            assert_eq!(accent["op"].as_f64(), Some(2.0));
        }
        let output = workspace
            .liris()
            .args([
                "draw",
                "render",
                "main.json",
                "-",
                "--format",
                "lottie",
                "--board",
                "main",
                "--scale",
                "2",
                "--background",
                "#123456",
                "--from",
                "1",
                "--to",
                "2",
                "--lottie-mode",
                mode,
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(response.body, output.stdout);
    }
    let default = studio.get("/export.lottie.json?revision=1");
    default.assert_status(200);
    assert_eq!(
        default.body,
        studio
            .get("/export.lottie.json?revision=1&lottie_mode=vector")
            .body
    );
    for query in [
        "",
        "?revision=1&lottie_mode=auto",
        "?revision=1&lottie_mode=frames&%6cottie_mode=vector",
        "?revision=1&frame=0",
        "?revision=1&loop=0",
        "?revision=1&columns=4",
        "?revision=1&quality=90",
    ] {
        studio
            .get(&format!("/export.lottie.json{query}"))
            .assert_status(400);
    }
    studio
        .get("/export.lottie.json?revision=0")
        .assert_status(409);
    studio
        .get("/export.lottie.json?revision=1&board=missing")
        .assert_status(404);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
    studio
        .post_png(
            "/place-png?id=photo&revision=1&x=0&y=0",
            "photo.png",
            &support::photo_png([200, 30, 100, 255]),
        )
        .assert_status(200);
    let incompatible = studio.get("/export.lottie.json?revision=2");
    incompatible.assert_status(422);
    let error = incompatible.json();
    let error = error["error"].as_str().unwrap();
    assert!(
        error.contains("raster") && error.contains("use frames mode"),
        "{error}"
    );
    let fallback = studio.get("/export.lottie.json?revision=2&lottie_mode=frames");
    fallback.assert_status(200);
    assert!(
        fallback.json()["assets"][0]["p"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
}

#[test]
fn studio_onion_preview_matches_cli_and_guards_persisted_layer_switch() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let new = studio.post("/new", json!({"name":"Study","width":12,"height":5}));
    new.assert_status(201);
    let info = new.json();
    let url = info["url"].as_str().unwrap();
    let setup = studio.get(&format!("{url}setup")).json();
    let project = setup["project"].as_str().unwrap();
    studio.post(&format!("{url}apply"),json!({"revision":0,"changes":[
        {"op":"create","id":"mark","kind":"rectangle","x":0,"y":0,"width":2,"height":2,"fill":"#ee2222"},
        {"op":"set_timeline","fps":12,"frames":3},
        {"op":"set_key","id":"mark","frame":0,"x":0},
        {"op":"set_key","id":"mark","frame":2,"x":8}
    ]})).assert_status(200);
    let before = fs::read(project).unwrap();
    let onion=studio.get(&format!("{url}onion.png?revision=1&frame=1&board=main&scale=2&before=1&after=1&opacity=0.5&keys_only=true&before_color=%230000ff&after_color=%2300ff00&overlay_only=true"));
    onion.assert_status(200);
    assert!(onion.headers.contains("content-type: image/png"));
    assert!(onion.headers.contains("study-main-onion.png"));
    let output = workspace
        .liris()
        .args([
            "video",
            "onion",
            project,
            "-",
            "--frame",
            "1",
            "--board",
            "main",
            "--scale",
            "2",
            "--before",
            "1",
            "--after",
            "1",
            "--opacity",
            "0.5",
            "--keys-only",
            "true",
            "--before-color",
            "#0000ff",
            "--after-color",
            "#00ff00",
            "--overlay-only",
            "true",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(onion.body, output.stdout);
    let current = studio.get(&format!("{url}onion.png?revision=1&frame=1"));
    current.assert_status(200);
    let pixels = resvg::tiny_skia::Pixmap::decode_png(&current.body).unwrap();
    assert_eq!(pixels.data()[16..20], [238, 34, 34, 255]);
    for query in [
        "",
        "?frame=1",
        "?revision=1",
        "?revision=1&frame=1&overlay-only=true",
        "?revision=1&frame=1&%66rame=0",
        "?revision=1&frame=1&before=-1",
        "?revision=1&frame=1&tint=none",
        "?revision=1&frame=1&after_color=%2312",
        "?revision=1&frame=1&before=0&after=0",
    ] {
        studio
            .get(&format!("{url}onion.png{query}"))
            .assert_status(400);
    }
    studio
        .get(&format!("{url}onion.png?revision=0&frame=1"))
        .assert_status(409);
    studio
        .get(&format!("{url}onion.png?revision=1&frame=1&board=missing"))
        .assert_status(404);
    assert_eq!(fs::read(project).unwrap(), before);
    studio
        .post(
            &format!("{url}apply"),
            json!({"revision":1,"changes":[
                {"op":"set_onion","id":"mark","enabled":false}
            ]}),
        )
        .assert_status(200);
    let hidden = studio.get(&format!(
        "{url}onion.png?revision=2&frame=1&overlay_only=true"
    ));
    hidden.assert_status(200);
    let hidden = resvg::tiny_skia::Pixmap::decode_png(&hidden.body).unwrap();
    assert!(hidden.data().iter().all(|byte| *byte == 0));
    studio
        .get("/onion.png?revision=0&frame=1")
        .assert_status(422);
}

#[test]
fn studio_shape_tween_batches_match_render_and_reject_invalid_shape_edits() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let start = json!({"kind":"rectangle","width":8.0,"height":6.0,"fill":"#000000"});
    let end = json!({"kind":"path","width":12.0,"height":10.0,"fill":"#c86432","d":"M0 0 L12 0 L12 5 L8 10 L0 10 Z"});
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"mark","kind":"rectangle","x":3,"y":3,"width":8,"height":6,"fill":"#123456"},
        {"op":"set_timeline","fps":12,"frames":5},
        {"op":"set_key","id":"mark","frame":0,"shape":start,"easing":{"shape":"linear"}},
        {"op":"set_key","id":"mark","frame":4,"shape":end}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["layers"][0]["keyframes"][0]["shape"], start);
    assert_eq!(state["layers"][0]["keyframes"][1]["shape"], end);
    let preview = studio.get("/export.png?frame=2");
    preview.assert_status(200);
    let pixmap = resvg::tiny_skia::Pixmap::decode_png(&preview.body).unwrap();
    assert!(
        pixmap
            .data()
            .chunks_exact(4)
            .any(|pixel| pixel == [100, 50, 25, 255])
    );
    let cli = workspace
        .liris()
        .args(["video", "render", "main.json", "-", "--frame", "2"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, preview.body);

    let before = fs::read(&studio.project).unwrap();
    let remove = json!({"op":"remove_key","id":"mark","frame":4,"property":"shape"});
    studio
        .post("/apply", json!({"revision":0,"changes":[remove]}))
        .assert_status(409);
    studio.post("/apply",json!({"revision":1,"changes":[remove,{
        "op":"set_key","id":"mark","frame":4,
        "shape":{"kind":"path","width":12,"height":10,"fill":"#c86432","d":"M0 0 L2 2 Z M3 4 L5 6"}
    }]})).assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    let vector = studio.get("/export.lottie.json?revision=1&from=1&to=3");
    vector.assert_status(200);
    let editable = vector.json();
    assert!(editable["assets"].as_array().unwrap().is_empty());
    let layer = editable["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["nm"] == "mark")
        .unwrap();
    let items = layer["shapes"][0]["it"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|shape| shape["ty"] == "sh" && shape["ks"]["a"] == 1)
    );
    assert!(
        items
            .iter()
            .any(|shape| shape["ty"] == "fl" && shape["c"]["a"] == 1)
    );
    let json_cli = workspace
        .liris()
        .args([
            "draw",
            "render",
            "main.json",
            "-",
            "--format",
            "lottie",
            "--from",
            "1",
            "--to",
            "3",
        ])
        .output()
        .unwrap();
    assert!(
        json_cli.status.success(),
        "{}",
        String::from_utf8_lossy(&json_cli.stderr)
    );
    assert_eq!(json_cli.stdout, vector.body);
    let frames = studio.get("/export.lottie.json?revision=1&lottie_mode=frames");
    frames.assert_status(200);
    assert!(
        frames.json()["assets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|asset| asset["p"]
                .as_str()
                .is_some_and(|url| url.starts_with("data:image/png;base64,")))
    );
    studio
        .post("/apply", json!({"revision":1,"changes":[remove]}))
        .assert_status(200);
    assert_ne!(studio.get("/export.png?frame=2").body, preview.body);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png?frame=2").body, preview.body);
}

#[test]
fn studio_compound_shape_keys_share_prepared_contours_and_exports_with_cli() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","id":"art","kind":"rectangle","x":2,"y":2,"width":12,"height":8,"fill":"#ff0000"},
        {"op":"set_timeline","fps":12,"frames":5},
        {"op":"set_key","id":"art","frame":0,"shape":{"kind":"rectangle","width":12,"height":8,"fill":"#ff0000"}},
        {"op":"set_key","id":"art","frame":4,"shape":{"kind":"path","width":12,"height":8,"fill":"#ff0000",
            "d":"M0 0 L12 0 L12 8 L0 8 Z M2 2 L2 6 L10 6 L10 2 Z"}}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    let span = &state["layers"][0]["shape_segments"][0];
    assert_eq!(span["contours"].as_array().unwrap().len(), 2);
    assert_eq!(span["from"], 0);
    assert_eq!(span["to"], 4);
    let preview = studio.get("/export.png?revision=1&frame=2");
    preview.assert_status(200);
    let pixmap = resvg::tiny_skia::Pixmap::decode_png(&preview.body).unwrap();
    assert_eq!(pixmap.pixel(4, 5).unwrap().alpha(), 255);
    assert_eq!(pixmap.pixel(8, 5).unwrap().alpha(), 0);
    let cli = workspace
        .liris()
        .args(["video", "render", "main.json", "-", "--frame", "2"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, preview.body);
    let vector = studio.get("/export.lottie.json?revision=1");
    vector.assert_status(422);
    assert!(String::from_utf8_lossy(&vector.body).contains("use frames mode"));
    studio
        .get("/export.lottie.json?revision=1&lottie_mode=frames")
        .assert_status(200);
}

#[test]
fn studio_shape_hints_share_guarded_edits_with_cli_and_update_normal_exports() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"mark","kind":"rectangle","x":2,"y":2,"width":8,"height":6,"fill":"#4488cc"},
        {"op":"set_timeline","fps":12,"frames":5},
        {"op":"set_key","id":"mark","frame":0,"shape":{"kind":"rectangle","width":8,"height":6,"fill":"#4488cc"}},
        {"op":"set_key","id":"mark","frame":4,"shape":{"kind":"path","width":8,"height":6,"fill":"#4488cc","d":"M0 0 L8 0 L8 6 L0 6 Z"}},
        {"op":"select","id":"mark"}
    ]})).assert_status(200);
    let original = studio.get("/export.png?frame=2");
    original.assert_status(200);
    let add = json!({"op":"add_hint","id":"@selection","frame":0,"start":[0,0]});
    let before = fs::read(&studio.project).unwrap();
    studio
        .post("/apply", json!({"revision":0,"changes":[add]}))
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[add,
                {"op":"move_hint","id":"mark","frame":0,"hint":"b","side":"end","x":8,"y":6}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    studio
        .post("/apply", json!({"revision":1,"changes":[add]}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png?frame=2").body, original.body);
    let output = workspace
        .liris()
        .args([
            "draw",
            "move-hint",
            "main.json",
            "@selection",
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
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let state = studio.get("/state").json();
    let hint = &state["layers"][0]["keyframes"][0]["hints"][0];
    assert_eq!(hint["start"], json!([0.0, 0.0]));
    assert_eq!(hint["end"], json!([8.0, 6.0]));
    let changed = studio.get("/export.png?frame=2");
    changed.assert_status(200);
    assert_ne!(changed.body, original.body);
    let animation = studio.get("/export.lottie.json?revision=3");
    animation.assert_status(200);
    let raw = workspace
        .liris()
        .args(["video", "render", "main.json", "-", "--format", "lottie"])
        .output()
        .unwrap();
    assert!(
        raw.status.success(),
        "{}",
        String::from_utf8_lossy(&raw.stderr)
    );
    assert_eq!(raw.stdout, animation.body);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png?frame=2").body, original.body);
}

#[test]
fn studio_motion_path_batches_match_cli_and_preserve_guarded_preview() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"mark","kind":"rectangle","width":2,"height":2,"x":15,"y":3,"fill":"#224466"},
        {"op":"set_timeline","fps":12,"frames":12},
        {"op":"select","id":"mark"}
    ]})).assert_status(200);
    let path = json!({"op":"set_motion_path","id":"@selection","from":2,"to":10,
        "d":"M2 4 L10 4 L10 12","orient":true,"pins":[{"anchor":1,"frame":6}]});
    let original = fs::read(&studio.project).unwrap();
    studio
        .post("/apply", json!({"revision":0,"changes":[path]}))
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[path,
                {"op":"set_motion_path","id":"mark","from":8,"to":10,"d":"M2 4 L10 4"}
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), original);
    studio
        .post("/apply", json!({"revision":1,"changes":[path]}))
        .assert_status(200);
    let state = studio.get("/state").json();
    let path = &state["layers"][0]["motion_paths"][0];
    assert_eq!(path["samples"][4], json!([10.0, 4.0, 0.0]));
    let preview = studio.get("/export.png?frame=6");
    preview.assert_status(200);
    let pixmap = resvg::tiny_skia::Pixmap::decode_png(&preview.body).unwrap();
    assert_eq!(
        &pixmap.data()[(4 * 64 + 10) * 4..(4 * 64 + 10) * 4 + 4],
        &[34, 68, 102, 255]
    );
    let apng = studio.get("/export.apng?revision=2&from=2&to=10");
    apng.assert_status(200);
    let lottie = studio.get("/export.lottie.json?revision=2&from=2&to=10");
    lottie.assert_status(200);
    for (format, body) in [("apng", apng.body), ("lottie", lottie.body)] {
        let cli = workspace
            .liris()
            .args([
                "draw",
                "render",
                "main.json",
                "-",
                "--format",
                format,
                "--from",
                "2",
                "--to",
                "10",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(cli.stdout, body);
    }
    let clear = workspace
        .liris()
        .args([
            "video",
            "clear-motion-path",
            "main.json",
            "mark",
            "--from",
            "2",
            "--if-revision",
            "2",
        ])
        .output()
        .unwrap();
    assert!(
        clear.status.success(),
        "{}",
        String::from_utf8_lossy(&clear.stderr)
    );
    assert_ne!(studio.get("/export.png?frame=6").body, preview.body);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png?frame=6").body, preview.body);
}

#[test]
fn studio_keep_area_matches_cli_and_geometric_apng_and_lottie_samples() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"mark","x":12,"y":10,"width":4,"height":4,"fill":"#2288bb"},
        {"op":"set_timeline","fps":12,"frames":5},
        {"op":"set_key","id":"mark","frame":0,"scale_x":1,"scale_y":1},
        {"op":"set_key","id":"mark","frame":4,"scale_x":4}
    ]})).assert_status(200);
    let ordinary = studio.get("/export.png?frame=2");
    ordinary.assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    let enable = json!({"op":"set_keep_area","id":"mark","enabled":true});
    studio
        .post("/apply", json!({"revision":0,"changes":[enable]}))
        .assert_status(409);
    studio.post("/apply",json!({"revision":1,"changes":[enable,{"op":"set_keep_area","id":"unknown","enabled":false}]})).assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    studio
        .post("/apply", json!({"revision":1,"changes":[enable]}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"][0]["keep_area"], true);
    let sampled = studio.get("/export.png?frame=2");
    sampled.assert_status(200);
    assert_ne!(sampled.body, ordinary.body);
    let apng = studio.get("/export.apng?revision=2&from=0&to=4");
    apng.assert_status(200);
    let lottie = studio.get("/export.lottie.json?revision=2&from=0&to=4");
    lottie.assert_status(200);
    let lottie_json = lottie.json();
    let shape = lottie_json["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["nm"] == "mark")
        .unwrap();
    let midpoint = shape["ks"]["s"]["k"]
        .as_array()
        .unwrap()
        .iter()
        .find(|key| key["t"].as_f64() == Some(2.0))
        .unwrap();
    assert_eq!(midpoint["s"], json!([200.0, 50.0, 100.0]));
    for (format, body) in [("apng", apng.body), ("lottie", lottie.body)] {
        let output = workspace
            .liris()
            .args([
                "draw",
                "render",
                "main.json",
                "-",
                "--format",
                format,
                "--from",
                "0",
                "--to",
                "4",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, body);
    }
    let disable = workspace
        .liris()
        .args([
            "video",
            "set-keep-area",
            "main.json",
            "mark",
            "--enabled",
            "false",
            "--if-revision",
            "2",
        ])
        .output()
        .unwrap();
    assert!(
        disable.status.success(),
        "{}",
        String::from_utf8_lossy(&disable.stderr)
    );
    assert_eq!(studio.get("/export.png?frame=2").body, ordinary.body);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(studio.get("/export.png?frame=2").body, sampled.body);
}

#[test]
fn studio_mask_feather_asset_and_render_match_guarded_cli_edits() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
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
    studio
        .post_png(
            "/place-png?id=edge&revision=0&x=0&y=0",
            "edge.png",
            &support::clone_png_row(&row),
        )
        .assert_status(200);
    let apply = |revision, changes: Value| {
        studio.post("/apply", json!({"revision":revision,"changes":changes}))
    };
    apply(1, json!([{"op":"add_mask","id":"edge","from":"alpha"}])).assert_status(200);
    let mask = || studio.get("/state").json()["layers"][0]["raster"]["mask"].clone();
    let original = mask();
    let before = fs::read(&studio.project).unwrap();
    let change = json!({"op":"set_mask","id":"edge","feather":2.5,"density":0.75});
    apply(1, json!([change])).assert_status(409);
    apply(
        2,
        json!([change,{"op":"set_mask","id":"edge","feather":1001}]),
    )
    .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    apply(2, json!([change])).assert_status(200);
    let softened = mask();
    assert_eq!(softened["asset"], original["asset"]);
    let digest = softened["feather_asset"].as_str().unwrap();
    let url = format!("/assets/{digest}.png");
    let asset = studio.get(&url);
    asset.assert_status(200);
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&asset.body));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut decoder = decoder.read_info().unwrap();
    let mut pixels = vec![0; decoder.output_buffer_size().unwrap()];
    let info = decoder.next_frame(&mut pixels).unwrap();
    assert_eq!((info.width, info.height), (8, 1));
    assert!(
        pixels[..info.buffer_size()]
            .chunks_exact(4)
            .all(|pixel| pixel[..3] == [255, 255, 255])
    );
    assert!(pixels[4 * 3 + 3] > 0);
    assert!(pixels[4 * 4 + 3] < 255);
    let image = studio.get("/export.png");
    image.assert_status(200);
    let rendered = workspace
        .liris()
        .args(["photo", "render", "main.json", "-"])
        .output()
        .unwrap();
    assert!(rendered.status.success());
    assert_eq!(rendered.stdout, image.body);

    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(mask(), original);
    let edit = workspace
        .liris()
        .args([
            "photo",
            "set-mask",
            "main.json",
            "edge",
            "--density",
            "0.75",
            "--feather",
            "2.5",
            "--if-revision",
            "4",
        ])
        .output()
        .unwrap();
    assert!(
        edit.status.success(),
        "{}",
        String::from_utf8_lossy(&edit.stderr)
    );
    assert_eq!(mask(), softened);
    assert_eq!(studio.get(&url).body, asset.body);
    assert_eq!(studio.get("/export.png").body, image.body);
    apply(5, json!([{"op":"set","id":"edge","locked":true}])).assert_status(200);
    let locked = fs::read(&studio.project).unwrap();
    apply(6, json!([{"op":"set_mask","id":"edge","feather":0}])).assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), locked);
}

#[test]
fn studio_aiff_routes_validate_magic_and_match_cli_bounce() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Room tone"]);
    let wave = support::pulse_wav(2, 48_000);
    studio
        .post_wav("/place-wav?id=source&revision=0&start=0", "tone.wav", &wave)
        .assert_status(200);
    let root = fs::read(&studio.project).unwrap();
    let probe = |depth| {
        studio.get(&format!(
            "/bounce.aiff?revision=1&start=0&end=3&bit_depth={depth}"
        ))
    };
    let classic = probe("16");
    classic.assert_status(200);
    assert!(classic.headers.contains("content-type: audio/aiff"));
    assert!(classic.headers.contains("room-tone.aiff"));
    assert_eq!(&classic.body[8..12], b"AIFF");
    let float = probe("32f");
    float.assert_status(200);
    assert_eq!(&float.body[8..12], b"AIFC");
    for (depth, reply) in [("16", &classic), ("24", &probe("24")), ("32f", &float)] {
        reply.assert_status(200);
        let cli = workspace
            .liris()
            .args([
                "audio",
                "bounce",
                "main.json",
                "-",
                "--format",
                "aiff",
                "--bit-depth",
                depth,
                "--start",
                "0",
                "--end",
                "3",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(cli.stdout, reply.body);
    }
    studio.get("/bounce.aiff?revision=0").assert_status(409);
    studio.get("/bounce.aiff").assert_status(400);
    studio
        .get("/bounce.aiff?revision=1&bit_depth=20")
        .assert_status(400);
    studio
        .get("/bounce.aiff?revision=1&format=wav")
        .assert_status(400);
    let upload = |path: &str, media: &str, body: &[u8]| {
        studio.raw(&format!(
        "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: Studio%20mix.AIFC\r\nContent-Length: {1}\r\n\r\n",
        studio.authority,body.len(),
    ),body)
    };
    upload("/import-aiff", "audio/wav", &wave).assert_status(400);
    upload("/import-aiff", "audio/aiff", &wave).assert_status(422);
    upload("/import-wav", "audio/wav", &classic.body).assert_status(422);
    upload("/place-aiff?id=bad&revision=1&start=3", "audio/aiff", &wave).assert_status(422);
    assert_eq!(studio.get("/projects").json().as_array().unwrap().len(), 1);
    assert_eq!(fs::read(&studio.project).unwrap(), root);

    let imported = upload("/import-aiff", "audio/aiff", &float.body);
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Studio mix");
    let url = info["url"].as_str().unwrap();
    let state = studio.get(&format!("{url}state")).json();
    let clip = &state["audio"]["clips"][0];
    assert_eq!(clip["length"], 3);
    assert_eq!(clip["bit_depth"], "32f");
    let asset = clip["asset"].as_str().unwrap();
    let waveform = studio.get(&format!("{url}assets/{asset}.wav"));
    waveform.assert_status(200);
    assert_eq!(&waveform.body[..4], b"RIFF");
    assert!(waveform.headers.contains("content-type: audio/wav"));
    upload(
        &format!("{url}place-aiff?id=tail&revision=1&start=3"),
        "audio/aiff",
        &classic.body,
    )
    .assert_status(409);
    let added = upload(
        &format!("{url}place-aiff?id=tail&revision=0&start=3"),
        "audio/aiff",
        &classic.body,
    );
    added.assert_status(200);
    assert_eq!(added.json(), json!({"revision":1,"action":"place"}));
    assert_eq!(
        studio.get(&format!("{url}state")).json()["audio"]["clips"][1]["start"],
        3
    );
    assert_eq!(fs::read(&studio.project).unwrap(), root);
}

#[test]
fn studio_sculpt_texture_paint_matches_cli_assets_and_rolls_back_batches() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let imported=studio.raw(&format!(
        "POST /import-obj HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: text/plain\r\nContent-Length: {1}\r\n\r\n",
        studio.authority,support::TRIANGLE_OBJ.len()
    ),support::TRIANGLE_OBJ);
    imported.assert_status(201);
    let info = imported.json();
    let url = info["url"].as_str().unwrap();
    let setup = studio.get(&format!("{url}setup")).json();
    let project = setup["project"].as_str().unwrap();
    let apply = |revision, changes: Value| {
        studio.post(
            &format!("{url}apply"),
            json!({"revision":revision,"changes":changes}),
        )
    };
    let create = json!({"op":"create_texture","material":"Stone","tile":1001,"width":8,"height":8,"background":"#000000"});
    let paint = json!({"op":"paint_texture","material":"Stone","tile":1001,"points":[[4.5,4.5]],"size":4,"opacity":0.5,"color":"#ffffff"});
    apply(0, json!([create])).assert_status(200);
    let initial = fs::read(project).unwrap();
    apply(0, json!([paint])).assert_status(409);
    apply(1, json!([paint, create])).assert_status(422);
    assert_eq!(fs::read(project).unwrap(), initial);
    apply(1, json!([paint])).assert_status(200);
    let state = studio.get(&format!("{url}state")).json();
    let digest = state["sculpt"]["textures"][0]["asset"].as_str().unwrap();
    let asset = studio.get(&format!("{url}assets/{digest}.png"));
    asset.assert_status(200);
    let pixels = resvg::tiny_skia::Pixmap::decode_png(&asset.body).unwrap();
    let spot = (4 * 8 + 4) * 4;
    assert_eq!(&pixels.data()[spot..spot + 4], &[188, 188, 188, 255]);
    let cli = workspace
        .liris()
        .args([
            "sculpt",
            "export-texture",
            project,
            "-",
            "--material",
            "Stone",
            "--tile",
            "1001",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, asset.body);
    studio
        .post(&format!("{url}undo"), json!({"revision":2}))
        .assert_status(200);
    let paint = workspace
        .liris()
        .args([
            "sculpt",
            "paint-texture",
            project,
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--points",
            "[[4.5,4.5]]",
            "--size",
            "4",
            "--opacity",
            "0.5",
            "--color",
            "#ffffff",
            "--if-revision",
            "3",
        ])
        .output()
        .unwrap();
    assert!(
        paint.status.success(),
        "{}",
        String::from_utf8_lossy(&paint.stderr)
    );
    assert_eq!(
        studio.get(&format!("{url}state")).json()["sculpt"]["textures"][0]["asset"],
        digest
    );
}

#[test]
fn studio_docs_format_range_guards_shared_style_edits() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_sheet","id":"budget"},
        {"op":"set_cell","sheet":"budget","cell":"A1","input":"0.25"},
        {"op":"format_range","sheet":"budget","range":"A1:B1","number_format":"percent","decimals":0,"italic":true}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    let sheet = &state["docs"]["sheets"][0];
    assert_eq!(sheet["cells"]["A1"]["display"], "25%");
    assert_eq!(sheet["styles"]["B1"]["italic"], true);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"format_range","sheet":"budget","range":"A1:B1","clear":true}
            ]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"format_range","sheet":"budget","range":"A1:B1","clear":true},
                {"op":"format_range","sheet":"budget","range":"A1","decimals":10}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), state);
    let output = workspace
        .liris()
        .args([
            "docs",
            "format-range",
            "main.json",
            "budget",
            "A1:B1",
            "--clear",
            "true",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        studio.get("/state").json()["docs"]["sheets"][0]
            .get("styles")
            .is_none()
    );
}

#[test]
fn studio_audio_sequencer_shares_guarded_edits_and_bounce_with_cli() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_tempo","bpm":100},
                {"op":"add_pattern","id":"riff"},
                {"op":"add_note","pattern":"riff","id":"bass","voice":"bass","start":0,"key":36},
                {"op":"place_pattern","id":"first","pattern":"riff","start":0}
            ]}),
        )
        .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(
        state["audio"]["sequence"]["placements"][0]["pattern"],
        "riff"
    );
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"remove_placement","id":"first"}
            ]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_placement","id":"first","muted":true},
                {"op":"add_note","pattern":"riff","id":"bad","voice":"bass","start":1,"unknown":1}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), state);
    let http = studio.get("/bounce.wav?revision=1");
    http.assert_status(200);
    assert!(http.headers.contains("content-type: audio/wav"));
    let cli = workspace
        .liris()
        .args(["audio", "bounce", "main.json", "-"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(http.body, cli.stdout);
    assert!(cli.stdout[44..].iter().any(|byte| *byte != 0));
    studio.get("/bounce.wav?revision=0").assert_status(409);
}

#[test]
fn studio_audio_beat_exports_match_cli_and_guard_requests() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Beat Study"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_pattern","id":"intro"},
                {"op":"add_note","pattern":"intro","id":"note","voice":"keys","start":0}
            ]}),
        )
        .assert_status(200);
    let before = studio.get("/state").json();
    for (route, command, flags, media, filename) in [
        (
            "/export.mid?revision=1&pattern=intro&timing=written&split=single&drums=authored",
            "export-midi",
            &[
                "--pattern",
                "intro",
                "--timing",
                "written",
                "--split",
                "single",
                "--drums",
                "authored",
            ][..],
            "audio/midi",
            "beat-study.mid",
        ),
        (
            "/stems.zip?revision=1&group=voice&bit_depth=24&start=0&end=1200",
            "export-stems",
            &[
                "--group",
                "voice",
                "--bit-depth",
                "24",
                "--start",
                "0",
                "--end",
                "1200",
            ][..],
            "application/zip",
            "beat-study-stems.zip",
        ),
    ] {
        let response = studio.get(route);
        response.assert_status(200);
        assert!(response.headers.contains(&format!("content-type: {media}")));
        assert!(response.headers.contains(filename));
        let cli = workspace
            .liris()
            .args(["audio", command, "main.json", "-"])
            .args(flags)
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(response.body, cli.stdout);
    }
    for route in [
        "/export.mid",
        "/stems.zip?group=voice",
        "/export.mid?revision=1&timing=bad",
        "/export.mid?revision=1&pattern=%ZZ",
        "/export.mid?revision=1&pattern=intro&pattern=intro",
        "/stems.zip?revision=1&bit_depth=8",
        "/stems.zip?revision=1&ignored=1",
    ] {
        studio.get(route).assert_status(400);
    }
    studio.get("/export.mid?revision=0").assert_status(409);
    studio.get("/stems.zip?revision=0").assert_status(409);
    studio
        .get("/stems.zip?revision=1&start=200&end=100")
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), before);
}

#[test]
fn studio_audio_midi_import_preview_and_place_share_native_project_data() {
    // Format 0, 96 PPQ, 100 BPM, one note at ticks 0–24.
    let midi = b"MThd\0\0\0\x06\0\0\0\x01\0\x60MTrk\0\0\0\x13\0\xff\x51\x03\x09\x27\xc0\0\x90\x3c\x64\x18\x80\x3c\0\0\xff\x2f\0";
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let post = |path: &str, content_type: &str, bytes: &[u8]| {
        studio.raw(
        &format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {content_type}\r\nX-Liris-Filename: Study.MIDI\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, bytes.len(),
        ),
        bytes,
    )
    };
    let preview = post("/midi-info?split=channel", "audio/midi", midi);
    preview.assert_status(200);
    assert_eq!(preview.json()["notes"], 1);
    assert_eq!(preview.json()["bpm"].as_f64(), Some(100.0));
    post("/midi-info?split=invalid", "audio/midi", midi).assert_status(400);
    post("/midi-info?split=track&split=single", "audio/midi", midi).assert_status(400);
    post("/import-midi", "audio/wav", midi).assert_status(400);
    let oversize = studio.raw(
        &format!("POST /midi-info HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: audio/midi\r\nContent-Length: {1}\r\n\r\n", studio.authority, 8 * 1024 * 1024 + 1),
        b"",
    );
    oversize.assert_status(400);
    post("/import-midi", "audio/midi", b"MThd").assert_status(422);
    let opened = post("/import-midi?split=single", "audio/midi", midi);
    opened.assert_status(201);
    let opened = opened.json();
    assert_eq!(opened["name"], "Study");
    let prefix = format!("/projects/{}", opened["id"].as_str().unwrap());
    let before = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(before["audio"]["sequence"]["bpm"].as_f64(), Some(100.0));
    let place = format!("{prefix}/place-midi?id=new-riff&start=384");
    post(&place, "audio/midi", midi).assert_status(400);
    post(&format!("{place}&revision=1"), "audio/midi", midi).assert_status(409);
    assert_eq!(studio.get(&format!("{prefix}/state")).json(), before);
    let placed = post(
        &format!("{place}&revision=0&split=track"),
        "audio/midi",
        midi,
    );
    placed.assert_status(200);
    assert_eq!(placed.json()["revision"], 1);
    let state = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(
        state["audio"]["sequence"]["patterns"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(studio.get("/state").json()["revision"], 0);
}

#[test]
fn studio_canvas_frames_share_native_layout_and_atomic_history() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","id":"first","kind":"rectangle","x":0,"y":0,"width":10,"height":6,"fill":"#123456"},
        {"op":"create","id":"second","kind":"rectangle","x":0,"y":0,"width":8,"height":6,"fill":"#123456"},
        {"op":"group","id":"cards","members":["first","second"]},
        {"op":"set_frame","id":"cards","x":10,"y":20,"width":40,"height":30,"direction":"column","gap":2,"padding":[1,2,3,4],"align":"center"}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["groups"][0]["frame"]["direction"], "column");
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"clear_frame","id":"cards"},
                {"op":"set_frame","id":"cards","x":10,"y":20,"width":0,"height":30}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), state);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"clear_frame","id":"cards"}]}),
        )
        .assert_status(409);
    let cli = workspace
        .liris()
        .args([
            "canvas",
            "set-frame",
            "main.json",
            "cards",
            "--gap",
            "4",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 2);
    assert_eq!(state["groups"][0]["frame"]["direction"], "column");
    assert_eq!(state["groups"][0]["frame"]["gap"].as_f64(), Some(4.0));
    let baked = state["layers"].clone();
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[{"op":"clear_frame","id":"cards"}]}),
        )
        .assert_status(200);
    let cleared = studio.get("/state").json();
    assert!(cleared["groups"][0].get("frame").is_none());
    assert_eq!(cleared["layers"], baked);
}

#[test]
fn studio_canvas_frame_item_replacement_is_atomic_and_visible_to_cli() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"fixed","kind":"rectangle","x":0,"y":0,"width":20,"height":10,"fill":"#112233"},
        {"op":"create","id":"card","kind":"ellipse","x":0,"y":0,"width":12,"height":10,"fill":"#112233"},
        {"op":"group","id":"cards","members":["fixed","card"]},
        {"op":"set_frame","id":"cards","x":0,"y":0,"width":100,"height":40,"gap":10},
        {"op":"set_frame_item","id":"card","fill_width":true,"min_width":40,"max_width":60}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    assert_eq!(
        before["groups"][0]["frame_items"]["card"]["max_width"].as_f64(),
        Some(60.0)
    );
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"clear_frame_item","id":"card"},
                {"op":"set_frame_item","id":"card","max_width":50}
            ]}),
        )
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"clear_frame_item","id":"card"}
            ]}),
        )
        .assert_status(409);
    assert_eq!(studio.get("/state").json(), before);
    let output = workspace
        .liris()
        .args([
            "canvas",
            "set-frame-item",
            "main.json",
            "card",
            "--max-width",
            "none",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let after = studio.get("/state").json();
    assert_eq!(
        after["groups"][0]["frame_items"]["card"]["fill_width"],
        true
    );
    assert!(
        after["groups"][0]["frame_items"]["card"]
            .get("max_width")
            .is_none()
    );
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"set_frame_item","id":"card","absolute":true}
            ]}),
        )
        .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(
        state["groups"][0]["frame_items"]["card"],
        json!({"absolute":true})
    );
}

#[test]
fn studio_canvas_wrap_column_between_and_rejects_invalid_json_atomically() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","id":"first","kind":"rectangle","x":0,"y":0,"width":10,"height":20},
        {"op":"create","id":"second","kind":"rectangle","x":0,"y":0,"width":10,"height":20},
        {"op":"create","id":"third","kind":"rectangle","x":0,"y":0,"width":10,"height":20},
        {"op":"group","id":"cards","members":["first","second","third"]},
        {"op":"set_frame","id":"cards","x":0,"y":0,"width":40,"height":42,"direction":"column","gap":2,"wrap":true,"line_gap":3,"lines":"between"}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    assert_eq!(before["groups"][0]["frame"]["lines"], "between");
    assert_eq!(before["groups"][0]["frame"]["line_gap"].as_f64(), Some(3.0));
    assert_eq!(
        workspace.draw(&["bounds", "main.json", "third"])["x"].as_f64(),
        Some(30.0)
    );
    studio.post("/apply", json!({"revision":1,"changes":[
        {"op":"clear_frame","id":"cards"},
        {"op":"set_frame","id":"cards","x":0,"y":0,"width":40,"height":42,"wrap":true,"lines":"stretch"}
    ]})).assert_status(422);
    assert_eq!(studio.get("/state").json(), before);
}

#[test]
fn studio_canvas_grid_supports_tracks_and_rejects_mismatched_batches() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"first","kind":"rectangle","x":0,"y":0,"width":15,"height":8},
        {"op":"create","id":"second","kind":"rectangle","x":0,"y":0,"width":10,"height":6},
        {"op":"group","id":"cards","members":["first","second"]},
        {"op":"set_frame","id":"cards","x":0,"y":0,"width":70,"height":40,"direction":"grid","columns":2,"rows":1,"gap":5,"column_tracks":["auto","1.5fr"],"row_tracks":["1fr"]}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    assert_eq!(
        before["groups"][0]["frame"]["column_tracks"],
        json!(["auto", "1.5fr"])
    );
    assert_eq!(
        workspace.draw(&["bounds", "main.json", "second"])["x"].as_f64(),
        Some(20.0)
    );
    studio.post("/apply",json!({"revision":1,"changes":[
        {"op":"clear_frame","id":"cards"},
        {"op":"set_frame","id":"cards","x":0,"y":0,"width":70,"height":40,"direction":"grid","columns":3,"column_tracks":["auto","1.5fr"]}
    ]})).assert_status(422);
    assert_eq!(studio.get("/state").json(), before);
}

#[test]
fn studio_canvas_grid_spans_align_and_bad_batch_does_not_clear_overrides() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"first","kind":"rectangle","x":0,"y":0,"width":10,"height":10},
        {"op":"create","id":"pin","kind":"rectangle","x":0,"y":0,"width":10,"height":10},
        {"op":"group","id":"cards","members":["first","pin"]},
        {"op":"set_frame","id":"cards","x":0,"y":0,"width":90,"height":60,"direction":"grid","columns":3},
        {"op":"set_frame_item","id":"pin","column":0,"row":0,"column_span":2,"horizontal":"end"}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    assert_eq!(
        before["groups"][0]["frame_items"]["pin"]["horizontal"],
        "end"
    );
    assert_eq!(
        workspace.draw(&["bounds", "main.json", "pin"])["x"].as_f64(),
        Some(50.0)
    );
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"clear_frame_item","id":"pin"},
                {"op":"set_frame_item","id":"pin","row_span":129}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), before);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"clear_frame_item","id":"pin"}
            ]}),
        )
        .assert_status(409);
}

#[test]
fn studio_canvas_prototype_preview_is_revision_guarded_and_read_only() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_board","id":"detail","name":"Detail","x":2000,"y":100,"width":200,"height":100},
        {"op":"create","id":"open","kind":"rectangle","x":15,"y":10,"width":20,"height":10},
        {"op":"create","id":"home","kind":"rectangle","x":2015,"y":105,"width":12,"height":6},
        {"op":"set_interaction","id":"open","board":"main","trigger":"click","action":"navigate","target":"detail"},
        {"op":"set_interaction","id":"home","board":"detail","trigger":"click","action":"back"},
        {"op":"set_interaction","id":"open","board":"main","trigger":"press","action":"navigate","target":"detail"},
        {"op":"set_interaction","id":"home","board":"detail","trigger":"hover","action":"back"}
    ]})).assert_status(200);
    let pinned_png = studio.get("/export.png?board=detail&revision=1");
    pinned_png.assert_status(200);
    assert!(pinned_png.headers.contains("content-type: image/png"));
    assert_eq!(pinned_png.body, studio.get("/export.png?board=detail").body);
    studio
        .get("/export.png?board=detail&revision=0")
        .assert_status(409);
    studio
        .get("/export.png?revision=1&revision=1")
        .assert_status(400);
    let state = studio.get("/state").json();
    let response = studio.post("/prototype", json!({"revision":1,"clicks":["open"]}));
    response.assert_status(200);
    let preview = response.json();
    assert_eq!(preview["board"], "detail");
    assert_eq!(preview["revision"], 1);
    assert_eq!(preview["hotspots"][0]["y"].as_f64(), Some(5.0));
    let cli = workspace
        .liris()
        .args(["canvas", "preview", "main.json", "--click", "open"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&cli.stdout).unwrap(),
        preview
    );
    studio
        .post("/prototype", json!({"revision":0,"clicks":[]}))
        .assert_status(409);
    studio
        .post(
            "/prototype",
            json!({"revision":1,"start":"missing","clicks":[]}),
        )
        .assert_status(422);
    studio
        .post("/prototype", json!({"revision":1,"clicks":"open"}))
        .assert_status(400);
    let events = json!([{"trigger":"press","id":"open"},{"trigger":"hover","id":"home"}]);
    let response = studio.post("/prototype", json!({"revision":1,"events":events}));
    response.assert_status(200);
    assert_eq!(response.json()["board"], "main");
    let command = workspace
        .liris()
        .args([
            "canvas",
            "preview",
            "main.json",
            "--press",
            "open",
            "--hover",
            "home",
        ])
        .output()
        .unwrap();
    assert!(command.status.success());
    assert_eq!(
        response.json(),
        serde_json::from_slice::<Value>(&command.stdout).unwrap()
    );
    for malformed in [
        json!({"revision":1,"clicks":[],"events":[]}),
        json!({"revision":1,"events":null}),
        json!({"revision":1,"events":[{"trigger":"delay","id":"open"}]}),
        json!({"revision":1}),
    ] {
        studio.post("/prototype", malformed).assert_status(400);
    }
    assert_eq!(studio.get("/state").json(), state);
}

#[test]
fn studio_can_download_pinned_prototype_html_with_cli_parity() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "UI Study"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_board","id":"detail","name":"Detail","x":64,"y":0,"width":64,"height":32},
        {"op":"create","id":"open","kind":"rectangle","x":5,"y":5,"width":10,"height":10},
        {"op":"set_interaction","id":"open","board":"main","trigger":"click","action":"navigate","target":"detail"}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    let response = studio.get("/prototype.html?revision=1&start=detail");
    response.assert_status(200);
    assert!(
        response
            .headers
            .contains("content-type: text/html; charset=utf-8")
    );
    assert!(
        response
            .headers
            .contains("content-disposition: attachment; filename=\"ui-study-prototype.html\"")
    );
    assert!(response.headers.contains("x-content-type-options: nosniff"));
    let cli = workspace
        .liris()
        .args([
            "canvas",
            "export-prototype",
            "main.json",
            "-",
            "--start",
            "detail",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(response.body, cli.stdout);
    studio
        .get("/prototype.html?revision=0&start=detail")
        .assert_status(409);
    studio
        .get("/prototype.html?revision=1&start=wrong")
        .assert_status(404);
    studio
        .get("/prototype.html?start=detail")
        .assert_status(400);
    studio
        .get("/prototype.html?revision=1&start=main&start=detail")
        .assert_status(400);
    assert_eq!(studio.get("/state").json(), state);
}

#[test]
fn studio_canvas_color_tokens_share_guarded_cli_and_native_edits() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"box","kind":"rectangle","x":5,"y":5,"width":10,"height":10,"stroke_width":2},
        {"op":"add_color","id":"ink","value":"#123456"},
        {"op":"bind_color","id":"box","field":"stroke","token":"ink"},
        {"op":"set","id":"box","visible":false,"locked":true}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_color","id":"ink","value":"#abcdef"},
                {"op":"unbind_color","id":"box","field":"stroke"}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), before);
    let cli = workspace
        .liris()
        .args([
            "canvas",
            "set-color",
            "main.json",
            "ink",
            "--value",
            "#abcdef",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let after = studio.get("/state").json();
    assert_eq!(after["revision"], 2);
    assert_eq!(after["layers"][0]["stroke_token"], "ink");
    assert_eq!(
        after["layers"][0]["stroke"]
            .as_str()
            .unwrap()
            .to_ascii_lowercase(),
        "#abcdef"
    );
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"remove_color","id":"ink"}]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[{"op":"remove_color","id":"ink"}]}),
        )
        .assert_status(200);
    let removed = studio.get("/state").json();
    assert!(removed["layers"][0].get("stroke_token").is_none());
    assert_eq!(removed["layers"][0]["stroke"], after["layers"][0]["stroke"]);
}

#[test]
fn studio_canvas_color_modes_apply_project_wide_and_roll_back_invalid_batch() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"create","id":"box","kind":"rectangle","x":5,"y":5,"width":10,"height":10},
                {"op":"add_color","id":"accent","value":"#abc"},
                {"op":"bind_color","id":"box","field":"fill","token":"accent"},
                {"op":"add_color_mode","id":"dark"},
                {"op":"set_color","id":"accent","value":"#246","mode":"dark"},
                {"op":"set","id":"box","locked":true}
            ]}),
        )
        .assert_status(200);
    let before = studio.get("/state").json();
    assert_eq!(before["layers"][0]["fill"], "#abc");
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"use_color_mode","id":"dark"},
                {"op":"set_color","id":"accent","value":"#000","mode":"missing"}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), before);
    let cli = workspace
        .liris()
        .args([
            "canvas",
            "use-color-mode",
            "main.json",
            "dark",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let after = studio.get("/state").json();
    assert_eq!(after["active_color_mode"], "dark");
    assert_eq!(after["layers"][0]["fill"], "#246");
    assert_eq!(after["color_tokens"][0]["value"], "#abc");
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"use_color_mode","id":"base"}]}),
        )
        .assert_status(409);
    assert_eq!(studio.get("/state").json(), after);
}

#[test]
fn studio_canvas_palette_exports_match_cli_and_are_revision_guarded() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Palette Study"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_color","id":"accent","name":"Brand / Accent","value":"#010203"},
                {"op":"add_color_mode","id":"dark","name":"Dark"},
                {"op":"set_color","id":"accent","value":"#aabbcc","mode":"dark"}
            ]}),
        )
        .assert_status(200);
    let before = studio.get("/state").json();
    for (path, format, media) in [
        ("colors.json", "dtcg", "application/json"),
        ("colors.css", "css", "text/css; charset=utf-8"),
    ] {
        let result = studio.get(&format!("/{path}?revision=1&collection=Brand+Kit"));
        result.assert_status(200);
        assert!(result.headers.contains(&format!("content-type: {media}")));
        assert!(result.headers.contains(&format!("palette-study-{path}")));
        let cli = workspace
            .liris()
            .args([
                "canvas",
                "export-colors",
                "main.json",
                "-",
                "--format",
                format,
                "--collection",
                "Brand Kit",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(result.body, cli.stdout);
    }
    studio.get("/colors.css?revision=0").assert_status(409);
    studio.get("/colors.json").assert_status(400);
    studio
        .get("/colors.json?revision=1&collection=one&collection=two")
        .assert_status(400);
    assert_eq!(studio.get("/state").json(), before);
}

#[test]
fn studio_canvas_palette_import_preview_is_read_only_and_apply_guarded() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let source = r##"{"Project":{"Swatch":{"$type":"color","$value":"#123"}}}"##;
    let before = studio.get("/state").json();
    let preview = studio.post("/preview-colors", json!({"revision":0,"json":source}));
    preview.assert_status(200);
    let preview = preview.json();
    assert_eq!(preview["revision"], 0);
    assert_eq!(preview["added"], 1);
    assert_eq!(preview["colors"][0]["name"], "Swatch");
    assert_eq!(studio.get("/state").json(), before);
    studio
        .post("/preview-colors", json!({"revision":1,"json":source}))
        .assert_status(409);
    studio
        .post("/preview-colors", json!({"revision":0,"json":"malformed"}))
        .assert_status(422);
    studio
        .post("/preview-colors", json!({"revision":0,"json":{}}))
        .assert_status(400);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_colors","json":source}]}),
        )
        .assert_status(200);
    let after = studio.get("/state").json();
    assert_eq!(after["color_tokens"][0]["id"], preview["colors"][0]["id"]);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"import_colors","json":source}]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), after);
}

#[test]
fn studio_docs_slides_apply_and_cli_share_deck_state() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_slide","id":"intro","layout":"title","title":"Deck","notes":"Only the presenter"},
        {"op":"set_slide_theme","theme":"citrus"}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    assert_eq!(before["docs"]["deck"]["theme"], "citrus");
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_slide","id":"intro","hidden":true},
                {"op":"move_slide","id":"intro","index":3}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), before);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"remove_slide","id":"intro"}]}),
        )
        .assert_status(409);
    let cli = workspace
        .liris()
        .args(["docs", "slides", "main.json", "--visible"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let visible: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(visible["theme"], "citrus");
    assert_eq!(visible["slides"][0]["title"], "Deck");
    assert!(visible["slides"][0].get("notes").is_none());
}

#[test]
fn studio_slide_pptx_is_revision_guarded_and_matches_cli() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Slide Study"]);
    studio
        .get("/slides.pptx?revision=0&visible=false")
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_slide","id":"front","title":"Front","notes":"Speaker notes"},
                {"op":"add_slide","id":"secret","title":"Secret","hidden":true}
            ]}),
        )
        .assert_status(200);
    for visible in [true, false] {
        let response = studio.get(&format!("/slides.pptx?revision=1&visible={visible}"));
        response.assert_status(200);
        assert!(
            response.headers.contains(
                "application/vnd.openxmlformats-officedocument.presentationml.presentation"
            )
        );
        let filename = if visible {
            "slide-study-visible-slides.pptx"
        } else {
            "slide-study-full-deck.pptx"
        };
        assert!(response.headers.contains(filename));
        let mut cmd = workspace.liris();
        cmd.args(["docs", "export-slides", "main.json", "-"]);
        if visible {
            cmd.arg("--visible");
        }
        let cli = cmd.output().unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(response.body, cli.stdout);
    }
    studio
        .get("/slides.pptx?revision=0&visible=true")
        .assert_status(409);
    studio.get("/slides.pptx?revision=1").assert_status(400);
    studio
        .get("/slides.pptx?revision=1&visible=1")
        .assert_status(400);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_slide_masters_guard_resolved_preview_and_editable_exchange() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_slide","id":"ridge","title":"Survey ridge","body":"Control point","notes":"Wind record"},
        {"op":"edit_slide_master","edit":{"kind":"set-master","id":"field","name":"Field"}},
        {"op":"edit_slide_master","edit":{"kind":"set-layout","id":"station","name":"Station","master":"field"}},
        {"op":"edit_slide_master","edit":{"kind":"set-layout-placeholder","layout":"station","id":"body","patch":{"bounds":[132,192,450,112]}}},
        {"op":"edit_slide_master","edit":{"kind":"use-layout","slide":"ridge","layout":"station"}}
    ]})).assert_status(200);
    studio
        .get("/slide-masters?revision=0&slide=ridge")
        .assert_status(409);
    let response = studio.get("/slide-masters?revision=1&slide=ridge");
    response.assert_status(200);
    assert_eq!(
        response.json()["selected"]["slots"]["body"]["bounds"],
        json!([132.0, 192.0, 450.0, 112.0])
    );
    let stale = workspace
        .liris()
        .args([
            "docs",
            "read-slide-masters",
            "main.json",
            "--if-revision",
            "0",
        ])
        .output()
        .unwrap();
    assert!(!stale.status.success());
    let png = studio.get("/slide.png?revision=1&id=ridge");
    png.assert_status(200);
    assert!(png.body.starts_with(b"\x89PNG"));
    for format in ["pptx", "potx", "ppsx"] {
        studio
            .get(&format!("/slides.{format}?revision=0&visible=false"))
            .assert_status(409);
        let response = studio.get(&format!("/slides.{format}?revision=1&visible=false"));
        response.assert_status(200);
        let cli = workspace
            .liris()
            .args([
                "docs",
                "export-slides",
                "main.json",
                "-",
                "--format",
                format,
                "--if-revision",
                "1",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(response.body, cli.stdout);
    }
}

#[test]
fn studio_slide_clip_exchange_retains_video_and_poster_across_projects() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let video = include_bytes!("support/slide-exchange.webm");
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_slide","id":"ridge","layout":"blank"},
        {"op":"edit_slide_av","edit":{"kind":"place","slide":"ridge","id":"field","name":"field.webm","data":STANDARD.encode(video)}}
    ]})).assert_status(200);
    let output = studio.get("/slides.ppsx?revision=1&visible=false");
    output.assert_status(200);
    let imported = studio.raw(
        &format!(
            "POST /import-ppsx HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/vnd.openxmlformats-officedocument.presentationml.slideshow\r\nX-Liris-Filename: Field.ppsx\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, output.body.len()
        ),
        &output.body,
    );
    imported.assert_status(201);
    let info = imported.json();
    let url = info["url"].as_str().unwrap();
    let clip = studio.get(&format!(
        "{url}slide-clip?revision=0&slide=slide-1&clip=field"
    ));
    clip.assert_status(200);
    assert!(clip.headers.contains("content-type: video/webm"));
    assert_eq!(clip.body, video.as_slice());
    let poster = studio.get(&format!(
        "{url}slide-clip-poster?revision=0&slide=slide-1&clip=field"
    ));
    poster.assert_status(200);
    assert!(poster.headers.contains("content-type: image/png"));
    assert!(poster.body.starts_with(b"\x89PNG"));
    studio
        .get(&format!(
            "{url}slide-clip-poster?revision=1&slide=slide-1&clip=field"
        ))
        .assert_status(409);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_slide_media_guards_layout_and_chart_edits_and_shared_exports() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_slide","id":"ridge","layout":"blank"},
        {"op":"edit_slide_media","edit":{"kind":"set-chart","slide":"ridge","id":"visits","chart":{"kind":"bar","title":"Visits","categories":["Mar","Apr"],"series":[{"name":"North","values":[12,null]}]}}}
    ]})).assert_status(200);
    let listing = studio.get("/slide-media?revision=1&slide=ridge");
    listing.assert_status(200);
    assert_eq!(
        listing.json()["objects"][0]["bounds"],
        json!([144.0, 81.0, 672.0, 378.0])
    );
    assert_eq!(
        listing.json()["objects"][0]["content"]["chart"]["series"][0]["values"],
        json!([12.0, null])
    );
    studio
        .get("/slide-media?revision=0&slide=ridge")
        .assert_status(409);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"edit_slide_media","edit":{"kind":"remove-object","slide":"ridge","id":"visits"}}
    ]})).assert_status(409);
    let preview = studio.get("/slide.png?revision=1&id=ridge");
    preview.assert_status(200);
    assert!(preview.body.starts_with(b"\x89PNG"));
    for ext in ["pdf", "pptx"] {
        let options = if ext == "pptx" { "&visible=false" } else { "" };
        let response = studio.get(&format!("/slides.{ext}?revision=1{options}"));
        response.assert_status(200);
        let cli = workspace
            .liris()
            .args([
                "docs",
                "export-slides",
                "main.json",
                "-",
                "--format",
                ext,
                "--if-revision",
                "1",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(response.body, cli.stdout);
    }
}

#[test]
fn studio_import_pptx_creates_new_editable_project_and_rejects_bad_uploads() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"set_slide_theme","theme":"citrus"},
        {"op":"add_slide","id":"title","layout":"title","title":"Import me","notes":"Speaker"},
        {"op":"add_slide","id":"hidden","layout":"blank","hidden":true}
    ]})).assert_status(200);
    let export = studio.get("/slides.pptx?revision=1&visible=false");
    export.assert_status(200);
    let upload = |path: &str, media: &str, body: &[u8]| {
        studio.raw(
        &format!("POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: Deck.PPTX\r\nContent-Length: {1}\r\n\r\n",studio.authority,body.len()),
        body
    )
    };
    let media = "application/vnd.openxmlformats-officedocument.presentationml.presentation";
    upload("/import-pptx", media, b"broken").assert_status(422);
    upload("/import-pptx", "application/zip", &export.body).assert_status(400);
    upload("/import-pptx?mode=add", media, &export.body).assert_status(400);
    let opened = upload("/import-pptx", media, &export.body);
    opened.assert_status(201);
    let info = opened.json();
    assert_eq!(info["name"], "Deck");
    let state = studio
        .get(&format!("{}state", info["url"].as_str().unwrap()))
        .json();
    assert_eq!(state["revision"], 0);
    assert_eq!(state["docs"]["deck"]["theme"], "citrus");
    assert_eq!(state["docs"]["deck"]["slides"][0]["notes"], "Speaker");
    assert_eq!(state["docs"]["deck"]["slides"][1]["hidden"], true);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_docs_outline_preview_matches_guarded_apply() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let before = studio.get("/state").json();
    let text = "# Intro\n- First point\n\n# Next\n- Final point\n";
    let response = studio.post(
        "/preview-outline",
        json!({"revision":0,"text":text,"format":"markdown"}),
    );
    response.assert_status(200);
    let preview = response.json();
    assert_eq!(preview["revision"], 0);
    assert_eq!(preview["added"], 2);
    assert_eq!(preview["slides"][0]["id"], "slide-1");
    studio
        .post(
            "/preview-outline",
            json!({"revision":0,"text":text,"after":"missing"}),
        )
        .assert_status(422);
    studio
        .post("/preview-outline", json!({"revision":1,"text":text}))
        .assert_status(409);
    studio
        .post(
            "/preview-outline",
            json!({"revision":0,"text":text,"format":null}),
        )
        .assert_status(400);
    studio
        .post(
            "/preview-outline",
            json!({"revision":0,"text":text,"after":null}),
        )
        .assert_status(400);
    assert_eq!(studio.get("/state").json(), before);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_outline","text":text}]}),
        )
        .assert_status(200);
    let deck = studio.get("/state").json();
    assert_eq!(deck["revision"], 1);
    let slides = deck["docs"]["deck"]["slides"].as_array().unwrap();
    for (slide, planned) in slides.iter().zip(preview["slides"].as_array().unwrap()) {
        for field in ["id", "title", "body"] {
            assert_eq!(slide[field], planned[field]);
        }
    }
}

#[test]
fn studio_renders_pinned_slide_images_with_cli_parity() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_slide","id":"intro","title":"Morning","notes":"Private note","hidden":true}
    ]})).assert_status(200);
    for (ext, format, media) in [("png", "png", "image/png"), ("jpg", "jpeg", "image/jpeg")] {
        let response = studio.get(&format!("/slide.{ext}?revision=1&id=intro"));
        response.assert_status(200);
        assert!(response.headers.contains(&format!("content-type: {media}")));
        assert!(response.headers.contains(&format!("-slide.{ext}")));
        let cli = workspace
            .liris()
            .args([
                "docs",
                "render-slide",
                "main.json",
                "intro",
                "-",
                "--format",
                format,
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(response.body, cli.stdout);
    }
    let transparent = studio.get("/slide.png?revision=1&id=intro&transparent=true");
    transparent.assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "docs",
            "render-slide",
            "main.json",
            "intro",
            "-",
            "--transparent",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(transparent.body, cli.stdout);
    studio
        .get("/slide.jpg?revision=1&id=intro&transparent=true")
        .assert_status(400);
    studio
        .get("/slide.png?revision=0&id=intro")
        .assert_status(409);
    studio.get("/slide.jpg?revision=1").assert_status(400);
    studio
        .get("/slide.png?revision=1&id=intro&scale=0")
        .assert_status(400);
    studio
        .get("/slide.png?revision=1&id=intro&id=intro")
        .assert_status(400);
    studio
        .get("/slide.png?revision=1&id=missing")
        .assert_status(422);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_slide_gif_pins_export_and_validates_query_options() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_slide","id":"intro","title":"Intro","notes":"Private"},
                {"op":"add_slide","id":"hidden","title":"Hidden","hidden":true}
            ]}),
        )
        .assert_status(200);
    let response = studio.get("/slides.gif?revision=1&width=80&seconds_per_slide=2.5&once=true&slides=2%2C1&include_hidden=true");
    response.assert_status(200);
    assert!(response.headers.contains("content-type: image/gif"));
    assert!(response.headers.contains("-slides.gif"));
    let output = workspace
        .liris()
        .args([
            "docs",
            "export-slides",
            "main.json",
            "-",
            "--format",
            "gif",
            "--width",
            "80",
            "--seconds-per-slide",
            "2.5",
            "--once",
            "--slides",
            "2,1",
            "--include-hidden",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, response.body);
    studio.get("/slides.gif?revision=0").assert_status(409);
    studio.get("/slides.gif?width=80").assert_status(400);
    studio
        .get("/slides.gif?revision=1&once=yes")
        .assert_status(400);
    studio
        .get("/slides.gif?revision=1&width=80&width=90")
        .assert_status(400);
    studio
        .get("/slides.gif?revision=1&slides=2")
        .assert_status(422);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_slide_pdf_matches_cli_and_guards_notes_exports() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_slide","id":"intro","title":"Intro","notes":"Speaker notes"},
                {"op":"add_slide","id":"end","title":"End"}
            ]}),
        )
        .assert_status(200);
    let response = studio.get("/slides.pdf?revision=1&layout=notes&slides=1&paper=legal&orientation=landscape&frame=false&text_layer=false");
    response.assert_status(200);
    assert!(response.headers.contains("content-type: application/pdf"));
    assert!(response.headers.contains("-speaker-notes.pdf"));
    let cli = workspace
        .liris()
        .args([
            "docs",
            "export-slides",
            "main.json",
            "-",
            "--format",
            "pdf",
            "--layout",
            "notes",
            "--slides",
            "1",
            "--paper",
            "legal",
            "--orientation",
            "landscape",
            "--no-frame",
            "--no-text-layer",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(response.body, cli.stdout);
    studio.get("/slides.pdf?revision=0").assert_status(409);
    studio.get("/slides.pdf?layout=notes").assert_status(400);
    studio
        .get("/slides.pdf?revision=1&frame=true")
        .assert_status(400);
    studio
        .get("/slides.pdf?revision=1&layout=notes&per_page=6")
        .assert_status(400);
    studio
        .get("/slides.pdf?revision=1&text_layer=yes")
        .assert_status(400);
    studio
        .get("/slides.pdf?revision=1&slides=3")
        .assert_status(422);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_sculpt_binary_mesh_exports_match_pinned_cli() {
    let workspace = Workspace::new();
    fs::write(
        workspace.0.join("tri.obj"),
        b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
    )
    .unwrap();
    let created = workspace
        .liris()
        .args(["sculpt", "import", "main.json", "tri.obj"])
        .output()
        .unwrap();
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let studio = workspace.serve(&["main.json", "--title", "Mesh Study"]);
    for (format, media) in [("glb", "model/gltf-binary"), ("usdz", "model/vnd.usdz+zip")] {
        let path = format!("/export.{format}");
        let pinned = format!("{path}?revision=0");
        let response = studio.get(&pinned);
        response.assert_status(200);
        assert!(response.headers.contains(&format!("content-type: {media}")));
        assert!(response.headers.contains(&format!("mesh-study.{format}")));
        let cli = workspace
            .liris()
            .args([
                "sculpt",
                "export",
                "main.json",
                "-",
                "--format",
                format,
                "--if-revision",
                "0",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(response.body, cli.stdout);
        studio.get(&format!("{path}?revision=1")).assert_status(409);
        studio.get(&path).assert_status(400);
        studio
            .get(&format!("{pinned}&format=obj"))
            .assert_status(400);
        studio
            .get(&format!("{pinned}&revision=0"))
            .assert_status(400);
    }
    studio.get("/export.obj?revision=0").assert_status(200);
    assert_eq!(studio.get("/state").json()["revision"], 0);
}

#[test]
fn studio_glb_upload_reuses_guarded_mesh_placement() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    fs::write(workspace.0.join("source.obj"), support::TRIANGLE_OBJ).unwrap();
    let imported = workspace
        .liris()
        .args(["sculpt", "import", "source.json", "source.obj"])
        .output()
        .unwrap();
    assert!(imported.status.success());
    let export = workspace
        .liris()
        .args(["sculpt", "export", "source.json", "-", "--format", "glb"])
        .output()
        .unwrap();
    assert!(
        export.status.success(),
        "{}",
        String::from_utf8_lossy(&export.stderr)
    );
    let studio = workspace.serve(&["main.json"]);
    let upload = |path: &str, media: &str, body: &[u8]| {
        studio.raw(
        &format!("POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: Mesh.GLB\r\nContent-Length: {1}\r\n\r\n",studio.authority,body.len()),
        body
    )
    };
    let media = "model/gltf-binary";
    upload("/import-glb", media, b"glTFbad").assert_status(422);
    upload("/import-glb", "text/plain", &export.stdout).assert_status(400);
    let imported = upload("/import-glb", media, &export.stdout);
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Mesh");
    let source = studio
        .get(&format!(
            "{}mesh.json?revision=0",
            info["url"].as_str().unwrap()
        ))
        .json();
    upload("/place-glb?revision=1", media, &export.stdout).assert_status(409);
    assert!(studio.get("/state").json().get("sculpt").is_none());
    upload("/place-glb?revision=0", media, &export.stdout).assert_status(200);
    assert_eq!(studio.get("/mesh.json?revision=1").json(), source);
    upload("/place-glb?revision=1", media, &export.stdout).assert_status(200);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert!(studio.get("/state").json().get("sculpt").is_none());
}

#[test]
fn studio_sculpt_texture_layers_use_revisioned_atomic_batches() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.raw(&format!("POST /place-obj?revision=0 HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: text/plain\r\nContent-Length: {1}\r\n\r\n",studio.authority,support::TRIANGLE_OBJ.len()),support::TRIANGLE_OBJ).assert_status(200);
    studio.post("/apply",json!({"revision":1,"changes":[
        {"op":"create_texture","material":"Stone","tile":1001,"width":8,"height":8},
        {"op":"add_texture_layer","material":"Stone","tile":1001,"layer":"ink","background":"#ff0000"}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    studio.post("/apply",json!({"revision":2,"changes":[
        {"op":"set_texture_layer","material":"Stone","tile":1001,"layer":"ink","visible":false},
        {"op":"paint_texture","material":"Stone","tile":1001,"layer":"ink","points":[[2,2]]}
    ]})).assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"flatten_texture","material":"Stone","tile":1001}
            ]}),
        )
        .assert_status(409);
    assert_eq!(studio.get("/state").json(), before);
    assert_eq!(before["sculpt"]["textures"][0]["layers"][1]["id"], "ink");
}

#[test]
fn studio_sculpt_texture_mask_has_guarded_png_and_batch_rollback() {
    let workspace = Workspace::new();
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    let imported = workspace
        .liris()
        .args(["sculpt", "import", "main.json", "mesh.obj"])
        .output()
        .unwrap();
    assert!(imported.status.success());
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create_texture","material":"Stone","tile":1001,"width":8,"height":8},
        {"op":"add_texture_mask","material":"Stone","tile":1001,"layer":"base","background":"white"}
    ]})).assert_status(200);
    let before = studio.get("/state").json();
    let target = "/texture-mask.png?material=Stone&tile=1001&layer=base";
    let response = studio.get(&format!("{target}&revision=1"));
    response.assert_status(200);
    assert!(response.headers.contains("content-type: image/png"));
    let cli = workspace
        .liris()
        .args([
            "sculpt",
            "export-texture-mask",
            "main.json",
            "-",
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--layer",
            "base",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(response.body, cli.stdout);
    studio
        .get(&format!("{target}&revision=0"))
        .assert_status(409);
    studio
        .get("/texture-mask.png?material=Stone&tile=1001&revision=1")
        .assert_status(400);
    studio.post("/apply",json!({"revision":1,"changes":[
        {"op":"set_texture_mask","material":"Stone","tile":1001,"layer":"base","enabled":false},
        {"op":"paint_texture_mask","material":"Stone","tile":1001,"layer":"base","points":[[2,2]]}
    ]})).assert_status(422);
    assert_eq!(studio.get("/state").json(), before);
}

#[test]
fn studio_sculpt_texture_channel_png_shares_cli_and_revision_guards() {
    let workspace = Workspace::new();
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    let created = workspace
        .liris()
        .args(["sculpt", "import", "main.json", "mesh.obj"])
        .output()
        .unwrap();
    assert!(created.status.success());
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create_texture","material":"Stone","tile":1001,"width":8,"height":8},
        {"op":"fill_texture_channel","material":"Stone","tile":1001,"layer":"base","channel":"roughness","value":0.3}
    ]})).assert_status(200);
    let route = "/texture-channel.png?material=Stone&tile=1001&channel=roughness";
    let response = studio.get(&format!("{route}&revision=1&layer=base"));
    response.assert_status(200);
    assert!(response.headers.contains("content-type: image/png"));
    let cli = workspace
        .liris()
        .args([
            "sculpt",
            "export-texture-channel",
            "main.json",
            "-",
            "--material",
            "Stone",
            "--tile",
            "1001",
            "--channel",
            "roughness",
            "--layer",
            "base",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(response.body, cli.stdout);
    studio
        .get(&format!("{route}&revision=0"))
        .assert_status(409);
    studio
        .get(&format!("{route}&revision=1&channel=metallic"))
        .assert_status(400);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_glb_material_channels_restore_through_guarded_placement() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    let run = |args: &[&str]| {
        let output = workspace.liris().args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    run(&["sculpt", "import", "source.json", "mesh.obj"]);
    run(&[
        "sculpt",
        "apply",
        "source.json",
        r#"[
        {"op":"create_texture","material":"Stone","tile":1001,"width":8,"height":8},
        {"op":"fill_texture_channel","material":"Stone","tile":1001,"layer":"base","channel":"metallic","value":0.75}
    ]"#,
    ]);
    let glb = run(&["sculpt", "export", "source.json", "-", "--format", "glb"]);
    let studio = workspace.serve(&["main.json"]);
    let place = |revision| {
        studio.raw(&format!(
        "POST /place-glb?revision={revision} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: model/gltf-binary\r\nContent-Length: {1}\r\n\r\n",studio.authority,glb.len()
    ),&glb)
    };
    place(1).assert_status(409);
    assert!(studio.get("/state").json().get("sculpt").is_none());
    place(0).assert_status(200);
    let state = studio.get("/state").json();
    let base = &state["sculpt"]["textures"][0]["layers"][0];
    assert!(base["roughness"]["asset"].is_string());
    assert!(base["metallic"]["asset"].is_string());
    let map =
        studio.get("/texture-channel.png?revision=1&material=Stone&tile=1001&channel=metallic");
    map.assert_status(200);
    let cli = run(&[
        "sculpt",
        "export-texture-channel",
        "main.json",
        "-",
        "--material",
        "Stone",
        "--tile",
        "1001",
        "--channel",
        "metallic",
        "--if-revision",
        "1",
    ]);
    assert_eq!(map.body, cli);
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert!(studio.get("/state").json().get("sculpt").is_none());
}

#[test]
fn studio_sculpt_material_views_match_cli_and_pin_revision() {
    let workspace = Workspace::new();
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    let created = workspace
        .liris()
        .args(["sculpt", "import", "main.json", "mesh.obj"])
        .output()
        .unwrap();
    assert!(created.status.success());
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create_texture","material":"Stone","tile":1001,"width":8,"height":8,"background":"#263c62"},
        {"op":"fill_texture_channel","material":"Stone","tile":1001,"layer":"base","channel":"roughness","value":0.1},
        {"op":"fill_texture_channel","material":"Stone","tile":1001,"layer":"base","channel":"metallic","value":0.8}
    ]})).assert_status(200);
    for view in ["material", "roughness", "metallic"] {
        let response = studio.get(&format!(
            "/sculpt.png?revision=1&view={view}&width=120&height=90&projection=perspective"
        ));
        response.assert_status(200);
        assert!(response.headers.contains("content-type: image/png"));
        let cli = workspace
            .liris()
            .args([
                "sculpt",
                "render",
                "main.json",
                "-",
                "--view",
                view,
                "--width",
                "120",
                "--height",
                "90",
                "--projection",
                "perspective",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(response.body, cli.stdout);
        studio
            .get(&format!("/sculpt.png?revision=0&view={view}"))
            .assert_status(409);
    }
    studio
        .get("/sculpt.png?revision=1&view=unknown")
        .assert_status(400);
}

#[test]
fn studio_sculpt_bake_matches_cli_with_escaped_material_and_revision_guard() {
    let workspace = Workspace::new();
    let obj = std::str::from_utf8(support::TRIANGLE_OBJ)
        .unwrap()
        .replace("usemtl Stone", "usemtl Stone + Tile&Co");
    fs::write(workspace.0.join("mesh.obj"), obj).unwrap();
    let imported = workspace
        .liris()
        .args(["sculpt", "import", "main.json", "mesh.obj"])
        .output()
        .unwrap();
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let studio = workspace.serve(&["main.json"]);
    let route = "/sculpt-bake.png?material=Stone+%2B+Tile%26Co&tile=1001";
    for map in ["normal", "world-normal", "ambient-occlusion"] {
        let suffix = if map == "ambient-occlusion" {
            "&rays=8&distance=0.75"
        } else {
            ""
        };
        let response = studio.get(&format!("{route}&revision=0&map={map}&size=16{suffix}"));
        response.assert_status(200);
        assert!(response.headers.contains("content-type: image/png"));
        assert!(
            response
                .headers
                .contains(&format!("-stone-tile-co-1001-{map}.png"))
        );
        let mut command = workspace.liris();
        command.args([
            "sculpt",
            "bake",
            "main.json",
            "-",
            "--material",
            "Stone + Tile&Co",
            "--tile",
            "1001",
            "--map",
            map,
            "--size",
            "16",
        ]);
        if map == "ambient-occlusion" {
            command.args(["--rays", "8", "--distance", "0.75"]);
        }
        let cli = command.output().unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(response.body, cli.stdout);
    }
    studio
        .get(&format!("{route}&revision=1&map=normal"))
        .assert_status(409);
    studio
        .get(&format!("{route}&map=normal"))
        .assert_status(400);
    studio
        .get(&format!("{route}&revision=0&map=normal&distance=1"))
        .assert_status(400);
    studio
        .get(&format!("{route}&revision=0&map=normal&map=world-normal"))
        .assert_status(400);
    assert_eq!(studio.get("/state").json()["revision"], 0);
}

#[test]
fn studio_sculpt_mesh_map_upload_and_revisioned_get_match_cli() {
    let workspace = Workspace::new();
    let obj = std::str::from_utf8(support::TRIANGLE_OBJ)
        .unwrap()
        .replace("usemtl Stone", "usemtl Stone + Tile&Co");
    fs::write(workspace.0.join("mesh.obj"), obj).unwrap();
    let created = workspace
        .liris()
        .args(["sculpt", "import", "main.json", "mesh.obj"])
        .output()
        .unwrap();
    assert!(created.status.success());
    let studio = workspace.serve(&["main.json"]);
    let target = "material=Stone+%2B+Tile%26Co&tile=1001&map=normal";
    let baked = studio.get(&format!("/sculpt-bake.png?revision=0&size=16&{target}"));
    baked.assert_status(200);
    let upload = |query: &str, body: &[u8]| {
        studio.raw(&format!("POST /set-mesh-map?{query} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: image/png\r\nContent-Length: {1}\r\n\r\n",
        studio.authority,body.len()),body)
    };
    upload(&format!("revision=1&{target}"), &baked.body).assert_status(409);
    upload(&format!("revision=0&{target}"), b"invalid PNG").assert_status(422);
    assert_eq!(studio.get("/state").json()["revision"], 0);
    let saved = upload(&format!("revision=0&{target}"), &baked.body);
    saved.assert_status(200);
    assert_eq!(saved.json()["revision"], 1);
    let response = studio.get(&format!("/mesh-map.png?revision=1&{target}"));
    response.assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "sculpt",
            "export-mesh-map",
            "main.json",
            "-",
            "--material",
            "Stone + Tile&Co",
            "--tile",
            "1001",
            "--map",
            "normal",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(response.body, cli.stdout);
    studio
        .get(&format!("/mesh-map.png?revision=0&{target}"))
        .assert_status(409);
    studio
        .get(&format!(
            "/mesh-map.png?revision=1&{target}&map=ambient-occlusion"
        ))
        .assert_status(400);
}

#[test]
fn studio_onion_fixed_ranges_share_cli_pixels_and_validate_combinations() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"create","id":"mark","kind":"rectangle","x":0,"y":1,"width":2,"height":2},
                {"op":"set_timeline","fps":12,"frames":3},
                {"op":"set_key","id":"mark","frame":0,"x":0},
                {"op":"set_key","id":"mark","frame":2,"x":12}
            ]}),
        )
        .assert_status(200);
    let fixed = studio.get("/onion.png?revision=1&frame=1&from=0&to=2");
    fixed.assert_status(200);
    let all = studio.get("/onion.png?revision=1&frame=1&all=true");
    all.assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "video",
            "onion",
            "main.json",
            "-",
            "--frame",
            "1",
            "--from",
            "0",
            "--to",
            "2",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(fixed.body, cli.stdout);
    assert_eq!(all.body, cli.stdout);
    studio
        .get("/onion.png?revision=0&frame=1&all=true")
        .assert_status(409);
    for suffix in [
        "from=0",
        "all=true&before=1",
        "all=true&all=true",
        "from=0&to=600",
        "from=-1&to=2",
    ] {
        studio
            .get(&format!("/onion.png?revision=1&frame=1&{suffix}"))
            .assert_status(400);
    }
}

#[test]
fn studio_flac_roundtrips_guarded_bounces_and_uploads() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Room tone"]);
    let wave = support::pulse_wav(2, 48_000);
    studio
        .post_wav("/place-wav?id=tone&revision=0&start=0", "tone.wav", &wave)
        .assert_status(200);
    let bounced = studio.get("/bounce.flac?revision=1&start=0&end=3&bit_depth=24");
    bounced.assert_status(200);
    assert!(bounced.headers.contains("content-type: audio/flac"));
    assert!(bounced.headers.contains("room-tone.flac"));
    assert!(bounced.body.starts_with(b"fLaC"));
    let cli = workspace
        .liris()
        .args([
            "audio",
            "bounce",
            "main.json",
            "-",
            "--format",
            "flac",
            "--bit-depth",
            "24",
            "--end",
            "3",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(bounced.body, cli.stdout);
    studio.get("/bounce.flac?revision=0").assert_status(409);
    studio.get("/bounce.flac").assert_status(400);
    studio
        .get("/bounce.flac?revision=1&bit_depth=32f")
        .assert_status(400);

    let upload = |path: &str, media_type: &str, bytes: &[u8]| {
        studio.raw(&format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media_type}\r\nX-Liris-Filename: Clean%20tone.FLAC\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, bytes.len(),
        ), bytes)
    };
    upload("/import-flac", "audio/wav", &bounced.body).assert_status(400);
    upload("/import-flac", "audio/flac", &wave).assert_status(422);
    upload("/import-wav", "audio/wav", &bounced.body).assert_status(422);
    upload("/import-flac", "audio/flac", &bounced.body[..10]).assert_status(422);

    let imported = upload("/import-flac", "audio/flac", &bounced.body);
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Clean tone");
    let url = info["url"].as_str().unwrap();
    let state = || studio.get(&format!("{url}state")).json();
    let initial = state();
    assert_eq!(initial["audio"]["clips"][0]["bit_depth"], "24");
    assert_eq!(initial["audio"]["clips"][0]["length"], 3);
    let asset = initial["audio"]["clips"][0]["asset"].as_str().unwrap();
    let stored = studio.get(&format!("{url}assets/{asset}.wav"));
    stored.assert_status(200);
    assert!(stored.body.starts_with(b"RIFF"));
    let wav = studio.get(&format!("{url}bounce.wav?revision=0&bit_depth=24"));
    wav.assert_status(200);
    assert_eq!(
        wav.body,
        studio.get("/bounce.wav?revision=1&end=3&bit_depth=24").body
    );
    upload(
        &format!("{url}place-flac?id=tail&revision=1&start=3"),
        "audio/flac",
        &bounced.body,
    )
    .assert_status(409);
    assert_eq!(state(), initial);
    upload(
        &format!("{url}place-flac?id=tail&revision=0&start=3"),
        "audio/flac",
        &bounced.body,
    )
    .assert_status(200);
    let placed = state();
    assert_eq!(placed["revision"], 1);
    assert_eq!(placed["audio"]["clips"][1]["id"], "tail");
    assert_eq!(placed["audio"]["clips"][1]["start"], 3);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_bwf_uses_wav_upload_and_requires_explicit_metadata_source() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--title", "Room"]);
    studio
        .post_wav(
            "/place-wav?id=plain&revision=0&start=0",
            "source.wav",
            &support::pulse_wav(2, 48_000),
        )
        .assert_status(200);
    let blank = studio.get("/bounce.bwf?revision=1&start=2&end=6");
    blank.assert_status(200);
    assert!(blank.headers.contains("content-type: audio/wav"));
    assert!(blank.headers.contains("room.bwf"));
    assert!(blank.body.windows(4).any(|bytes| bytes == b"bext"));
    studio
        .get("/bounce.bwf?revision=0&start=2&end=6")
        .assert_status(409);
    studio
        .get("/bounce.bwf?revision=1&bwf_from=plain")
        .assert_status(422);
    studio
        .get("/bounce.bwf?revision=1&bwf_from=")
        .assert_status(400);
    studio
        .get("/bounce.bwf?revision=1&bwf_from=plain&bwf_from=plain")
        .assert_status(400);
    studio
        .get("/bounce.wav?revision=1&bwf_from=plain")
        .assert_status(400);

    let imported = studio.post_wav("/import-wav", "Archive%20take.BWF", &blank.body);
    imported.assert_status(201);
    let info = imported.json();
    assert_eq!(info["name"], "Archive take");
    let url = info["url"].as_str().unwrap();
    let state = studio.get(&format!("{url}state")).json();
    let clip = &state["audio"]["clips"][0];
    assert_eq!(clip["start"], 0);
    assert_eq!(clip["bwf"]["time_reference"], "2");
    let id = clip["id"].as_str().unwrap();
    let asset = clip["asset"].as_str().unwrap();
    let wav = studio.get(&format!("{url}assets/{asset}.wav"));
    wav.assert_status(200);
    assert!(!wav.body.windows(4).any(|bytes| bytes == b"bext"));

    let query = format!("{url}bounce.bwf?revision=0&bwf_from={id}&bit_depth=32f&start=1&end=4");
    let rendered = studio.get(&query);
    rendered.assert_status(200);
    let hook = rendered
        .body
        .windows(4)
        .position(|bytes| bytes == b"bext")
        .unwrap()
        + 8
        + 338;
    assert_eq!(&rendered.body[hook..hook + 8], &3u64.to_le_bytes());
    let project = studio
        .library
        .join(info["id"].as_str().unwrap())
        .join("project.json");
    let cli = workspace
        .liris()
        .args(["audio", "bounce"])
        .arg(project)
        .args([
            "-",
            "--format",
            "bwf",
            "--bwf-from",
            id,
            "--bit-depth",
            "32f",
            "--start",
            "1",
            "--end",
            "4",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, rendered.body);
}

#[test]
fn studio_charts_share_guarded_live_svg_with_docs_cli() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_sheet","id":"live"},
        {"op":"set_range","sheet":"live","start":"A1","values":[["Day","Count"],["M < N",2],["T & Q","=B2*2"]]},
        {"op":"add_chart","sheet":"live","id":"trend","range":"A1:B3","title":"<script>alert(1)</script>"}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    let chart = &state["docs"]["sheets"][0]["charts"][0];
    assert_eq!(chart["id"], "trend");
    assert_eq!(chart["header_column"], true);
    assert!(chart.get("series").is_none());
    let request = "/chart.svg?revision=1&sheet=live&chart=trend";
    let svg = studio.get(request);
    svg.assert_status(200);
    assert!(svg.headers.contains("content-type: image/svg+xml"));
    let xml = roxmltree::Document::parse(svg.text()).unwrap();
    assert!(!xml.descendants().any(|node| node.has_tag_name("script")));
    let cli = workspace
        .liris()
        .args(["docs", "export-chart", "main.json", "live", "trend", "-"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, svg.body);
    studio
        .get("/chart.svg?revision=0&sheet=live&chart=trend")
        .assert_status(409);
    for path in [
        "/chart.svg?sheet=live&chart=trend",
        "/chart.svg?revision=1&sheet=live&chart=",
        "/chart.svg?revision=1&sheet=live&chart=trend&%63hart=trend",
        "/chart.svg?revision=1&sheet=live&chart=trend&extra=1",
    ] {
        studio.get(path).assert_status(400);
    }
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_cell","sheet":"live","cell":"B2","input":"7"}
            ]}),
        )
        .assert_status(200);
    studio.get(request).assert_status(409);
    let updated = studio.get("/chart.svg?revision=2&sheet=live&chart=trend");
    updated.assert_status(200);
    assert_ne!(updated.body, svg.body);
}

#[test]
fn studio_tables_share_cli_state_and_guard_batched_header_changes() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_sheet","id":"data"},
        {"op":"set_range","sheet":"data","start":"A1","values":[["Product","Sales",""],["Hat",2,"=B2*2"],["Coat",3,"=B3*2"]]},
        {"op":"add_table","sheet":"data","id":"entries","range":"A1:C3","name":"SalesData"}
    ]})).assert_status(200);
    let current = || studio.get("/state").json();
    let state = current();
    let table = &state["docs"]["sheets"][0]["tables"][0];
    assert_eq!(table["columns"], json!(["Product", "Sales", "Column3"]));
    let cli = workspace
        .liris()
        .args([
            "docs",
            "read-table",
            "main.json",
            "data",
            "entries",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let read: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(&read["table"], table);
    assert_eq!(read["rows"][0][2]["value"].as_f64(), Some(4.0));

    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_table","sheet":"data","id":"entries","banded_columns":true}
            ]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_table","sheet":"data","id":"entries","banded_columns":true},
                {"op":"set_cell","sheet":"data","cell":"A1","input":"=1+2"}
            ]}),
        )
        .assert_status(422);
    assert_eq!(current(), state);

    studio.post("/apply", json!({"revision":1,"changes":[
        {"op":"set_cell","sheet":"data","cell":"A1","input":"Sales"},
        {"op":"set_table","sheet":"data","id":"entries","banded_columns":true,"banded_rows":false}
    ]})).assert_status(200);
    let changed = current();
    let table = &changed["docs"]["sheets"][0]["tables"][0];
    assert_eq!(table["columns"], json!(["Sales2", "Sales", "Column3"]));
    assert_eq!(table["banded_columns"], true);
    assert_eq!(table["banded_rows"], false);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(current()["docs"], state["docs"]);
}

#[test]
fn studio_pivots_share_cli_reports_and_rollback_failed_refreshes() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let state = || studio.get("/state").json();
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_sheet","id":"data"},
        {"op":"set_range","sheet":"data","start":"A1","values":[["Region","Amount"],["East",2],["east","=B2*3"],["West",4]]},
        {"op":"add_pivot","sheet":"data","id":"totals","range":"A1:B4","at":"D1","rows":"Region","values":"Amount","function":"sum"}
    ]})).assert_status(200);
    let created = state();
    let sheet = &created["docs"]["sheets"][0];
    assert_eq!(sheet["pivots"][0]["id"], "totals");
    assert_eq!(sheet["cells"]["E2"]["value"].as_f64(), Some(8.0));
    let cli = workspace
        .liris()
        .args([
            "docs",
            "read-pivot",
            "main.json",
            "data",
            "totals",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let read: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(read["pivot"], sheet["pivots"][0]);
    assert_eq!(read["rows"][1][1], sheet["cells"]["E2"]);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_cell","sheet":"data","cell":"B2","input":"3"}
            ]}),
        )
        .assert_status(200);
    let stale = state();
    assert_eq!(
        stale["docs"]["sheets"][0]["cells"]["E2"]["value"].as_f64(),
        Some(8.0)
    );
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"refresh_pivot","sheet":"data","id":"totals"}
            ]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"set_cell","sheet":"data","cell":"B1","input":"Missing"},
                {"op":"refresh_pivot","sheet":"data","id":"totals"}
            ]}),
        )
        .assert_status(422);
    assert_eq!(state(), stale);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"refresh_pivot","sheet":"data","id":"totals"}
            ]}),
        )
        .assert_status(200);
    assert_eq!(
        state()["docs"]["sheets"][0]["cells"]["E2"]["value"].as_f64(),
        Some(12.0)
    );
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(state()["docs"], stale["docs"]);
}

#[test]
fn studio_font_tools_use_guarded_bounded_uploads_without_saving_fonts() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let font = support::synthetic_ttf();
    let original = fs::read(&studio.project).unwrap();
    let request = |path: &str, headers: &str, media: &str, data: &[u8], length: usize| {
        studio.raw(
            &format!("POST {path} HTTP/1.1\r\nHost: {}\r\n{headers}Content-Type: {media}\r\nContent-Length: {length}\r\n\r\n",studio.authority),
            data,
        )
    };
    let origin = format!("Origin: http://{}\r\n", studio.authority);
    let sample_header = |sample| format!("{origin}X-Liris-Sample: {sample}\r\n");
    let binary = "application/octet-stream";
    let inspection = request(
        "/inspect-font",
        &sample_header("A%C3%98A"),
        binary,
        &font,
        font.len(),
    );
    inspection.assert_status(200);
    let info = inspection.json();
    assert_eq!(info["coverage"].as_array().unwrap().len(), 2);
    assert_eq!(info["coverage"][1]["character"], "Ø");
    assert!(info["coverage"][1]["glyph_id"].is_null());
    let preview = request(
        "/preview-font.svg",
        &sample_header("AB"),
        binary,
        &font,
        font.len(),
    );
    preview.assert_status(200);
    assert!(preview.headers.contains("content-type: image/svg+xml"));
    assert!(preview.headers.contains("x-content-type-options: nosniff"));
    fs::write(workspace.0.join("face.ttf"), &font).unwrap();
    let cli = workspace
        .liris()
        .args(["canvas", "preview-font", "face.ttf", "-", "--sample", "AB"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, preview.body);
    request("/inspect-font", &origin, binary, b"broken", 6).assert_status(422);
    request("/inspect-font", "", binary, &font, font.len()).assert_status(403);
    request("/inspect-font", &origin, "font/ttf", &font, font.len()).assert_status(400);
    request("/inspect-font", &origin, binary, b"", 4 * 1024 * 1024 + 1).assert_status(400);
    request(
        "/inspect-font?path=face.ttf",
        &origin,
        binary,
        &font,
        font.len(),
    )
    .assert_status(400);
    for sample in ["%C3", "%zz", "A%0AB", ""] {
        request(
            "/inspect-font",
            &sample_header(sample),
            binary,
            &font,
            font.len(),
        )
        .assert_status(400);
    }
    request(
        "/inspect-font",
        &format!("{}X-Liris-Sample: B\r\n", sample_header("A")),
        binary,
        &font,
        font.len(),
    )
    .assert_status(400);
    request(
        "/preview-font.svg",
        &sample_header("%C3%98"),
        binary,
        &font,
        font.len(),
    )
    .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), original);
    assert_eq!(studio.get("/projects").json().as_array().unwrap().len(), 1);
}

#[test]
fn studio_variable_font_preview_and_edits_match_the_cli() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let font = support::synthetic_font::synthetic_variable_ttf();
    fs::write(workspace.0.join("variable.ttf"), &font).unwrap();
    let upload = |path: &str, axes: &str| {
        studio.raw(&format!(
        "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nX-Liris-Sample: AB\r\n{axes}Content-Type: application/octet-stream\r\nContent-Length: {1}\r\n\r\n",
        studio.authority,font.len()
    ),&font)
    };
    let axis = "X-Liris-Axes: %7B%22wdth%22%3A150%7D\r\n";
    let varied = upload("/preview-font.svg", axis);
    varied.assert_status(200);
    assert_ne!(varied.body, upload("/preview-font.svg", "").body);
    let cli = workspace
        .liris()
        .args([
            "canvas",
            "preview-font",
            "variable.ttf",
            "-",
            "--sample",
            "AB",
            "--axes",
            r#"{"wdth":150}"#,
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, varied.body);
    upload("/inspect-font", axis).assert_status(400);
    upload("/preview-font.svg", &format!("{axis}{axis}")).assert_status(400);
    upload("/preview-font.svg", "X-Liris-Axes: %zz\r\n").assert_status(400);
    upload(
        "/preview-font.svg",
        "X-Liris-Axes: %7B%22wdth%22%3A100%2C%22wdth%22%3A150%7D\r\n",
    )
    .assert_status(400);
    upload(
        "/preview-font.svg",
        "X-Liris-Axes: %7B%22wdth%22%3A200%7D\r\n",
    )
    .assert_status(422);

    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_text","id":"label","text":"AB","x":2,"y":3,"size":20,
                    "font_data":STANDARD.encode(&font),"axes":{"wdth":150}}
            ]}),
        )
        .assert_status(200);
    let state = || studio.get("/state").json();
    let original = state();
    let layer = &original["layers"][0];
    assert_eq!(layer["typography"]["axes"]["wdth"].as_f64(), Some(150.0));
    assert_eq!(layer["typography"]["available_axes"][0]["tag"], "wdth");
    let inspect = workspace
        .liris()
        .args(["canvas", "inspect", "main.json", "label"])
        .output()
        .unwrap();
    assert!(inspect.status.success());
    let json: Value = serde_json::from_slice(&inspect.stdout).unwrap();
    assert_eq!(json["d"], layer["d"]);
    assert_eq!(json["typography"], layer["typography"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_text","id":"label","axes":{}}
            ]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_text","id":"label","text":"A"},
                {"op":"set_text","id":"label","axes":{"wght":700}}
            ]}),
        )
        .assert_status(422);
    assert_eq!(state(), original);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_text","id":"label","axes":{}}
            ]}),
        )
        .assert_status(200);
    assert_ne!(state()["layers"][0]["d"], layer["d"]);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(state()["layers"][0]["typography"], layer["typography"]);
}

#[test]
fn studio_font_collections_use_shared_apply_for_project_fonts_and_history() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let font = STANDARD.encode(support::synthetic_font::synthetic_variable_ttf());
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_font_collection","id":"posters","name":"Posters"},
                {"op":"add_font","collection":"posters","font_data":font}
            ]}),
        )
        .assert_status(200);
    let state = || studio.get("/state").json();
    let saved = state();
    let collection = &saved["font_collections"][0];
    let face = &collection["fonts"][0];
    let id = face["font"].as_str().unwrap();
    assert_eq!(collection["color"], "#4776cf");
    assert_eq!(face["available_axes"][0]["tag"], "wdth");
    assert!(!saved.to_string().contains(&font));
    let cli = workspace
        .liris()
        .args([
            "canvas",
            "font-collections",
            "main.json",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let listed: Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(listed["font_collections"], saved["font_collections"]);

    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_font_collection","id":"posters","name":"stale"}
            ]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_font_collection","id":"posters","name":"rolled back"},
                {"op":"add_font","collection":"posters","font":id,"font_data":font}
            ]}),
        )
        .assert_status(422);
    assert_eq!(state(), saved);
    studio.post("/apply",json!({"revision":1,"changes":[
        {"op":"add_text","id":"heading","font":id,"text":"AB","x":4,"y":3,"axes":{"wdth":150}},
        {"op":"remove_font_collection","id":"posters"}
    ]})).assert_status(200);
    let changed = state();
    assert_eq!(changed["layers"][0]["typography"]["font"], id);
    assert_eq!(
        changed["layers"][0]["typography"]["axes"]["wdth"].as_f64(),
        Some(150.0)
    );
    assert!(
        changed
            .get("font_collections")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    let restored = state();
    assert_eq!(restored["font_collections"], saved["font_collections"]);
    assert!(restored["layers"].as_array().unwrap().is_empty());
}

#[test]
fn studio_saved_video_tracks_share_guarded_edits_and_legacy_lane_projection() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_timeline","fps":24,"frames":8},
                {"op":"create","kind":"rectangle","id":"caption","x":0,"y":0,"width":4,"height":4},
                {"op":"set_span","id":"caption","start":2,"end":7}
            ]}),
        )
        .assert_status(200);
    let lanes = || studio.get("/video-lanes").json();
    let automatic = lanes();
    assert!(automatic.get("tracks").is_none());
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"save_tracks"},
                {"op":"add_track","id":"titles","kind":"video","name":"Titles"},
                {"op":"move_to_track","id":"caption","track":"titles"}
            ]}),
        )
        .assert_status(200);
    let saved = lanes();
    assert_eq!(
        saved["tracks"]["video"],
        json!([
            {"id":"video-1","name":"Video 1","locked":false,"sync_lock":true,"enabled":true},{"id":"titles","name":"Titles","locked":false,"sync_lock":true,"enabled":true}
        ])
    );
    assert_eq!(saved["video"][0]["lane"], 2);
    assert_eq!(saved["video"][0]["start"], automatic["video"][0]["start"]);
    assert_eq!(saved["video"][0]["end"], automatic["video"][0]["end"]);
    assert_eq!(studio.get("/state").json()["tracks"], saved["tracks"]);
    let cli = workspace
        .liris()
        .args(["video", "lanes", "main.json", "--if-revision", "2"])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(serde_json::from_slice::<Value>(&cli.stdout).unwrap(), saved);

    studio.get("/video-lanes?revision=1").assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_track","id":"titles","name":"stale"}
            ]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"set_track","id":"titles","name":"rolled back"},
                {"op":"remove_track","id":"titles"}
            ]}),
        )
        .assert_status(422);
    assert_eq!(lanes(), saved);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    let restored = lanes();
    assert!(restored.get("tracks").is_none());
    assert_eq!(restored["video"], automatic["video"]);
    studio
        .post("/redo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(lanes()["tracks"], saved["tracks"]);
}

#[test]
fn studio_track_lock_flags_guard_preview_and_shared_edits() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_timeline","fps":12,"frames":8}
            ]}),
        )
        .assert_status(200);
    let frames: Vec<_> = (0..3).map(|index| json!({
        "name":format!("shot{index}.png"),"png":STANDARD.encode(support::photo_png([index*40,90,20,255]))
    })).collect();
    studio
        .post(
            "/place-sequence",
            json!({"revision":1,"id":"shot","start":2,"frames":frames}),
        )
        .assert_status(200);
    studio.post("/apply",json!({"revision":2,"changes":[
        {"op":"save_tracks"},
        {"op":"set_track","id":"video-1","locked":true,"sync_lock":false},
        {"op":"add_track","id":"empty","kind":"audio","name":"Empty sound","locked":true,"sync_lock":false}
    ]})).assert_status(200);
    let state = || studio.get("/state").json();
    let locked = state();
    assert_eq!(locked["layers"][0]["locked"], false);
    assert_eq!(locked["layers"][0]["track_locked"], true);
    assert_eq!(locked["tracks"]["video"][0]["locked"], true);
    assert_eq!(locked["tracks"]["video"][0]["sync_lock"], false);
    let lanes = studio.get("/video-lanes?revision=3").json();
    assert_eq!(lanes["tracks"], locked["tracks"]);
    assert_eq!(lanes["video"][0]["track_locked"], true);
    let ripple = json!({"op":"ripple","id":"shot","edge":"out","frames":-1});
    studio
        .post("/preview-edit", json!({"revision":3,"change":ripple}))
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                {"op":"set_track","id":"video-1","name":"would be rolled back"},
                {"op":"set","id":"shot","opacity":0.5}
            ]}),
        )
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                {"op":"set_track","id":"video-1","locked":null}
            ]}),
        )
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                {"op":"remove_track","id":"empty"}
            ]}),
        )
        .assert_status(422);
    assert_eq!(state(), locked);

    let cli = workspace
        .liris()
        .args([
            "video",
            "set-track",
            "main.json",
            "video-1",
            "--locked",
            "false",
            "--if-revision",
            "3",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let unlocked = state();
    assert!(unlocked["layers"][0].get("track_locked").is_none());
    assert_eq!(unlocked["tracks"]["video"][0]["sync_lock"], false);
    studio
        .post("/preview-edit", json!({"revision":3,"change":ripple}))
        .assert_status(409);
    let accepted = studio.post("/preview-edit", json!({"revision":4,"change":ripple}));
    accepted.assert_status(200);
    assert_eq!(accepted.json()["applied_frames"], -1);
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    assert_eq!(state()["tracks"], locked["tracks"]);
    assert_eq!(state()["layers"][0]["track_locked"], true);
}

#[test]
fn studio_photo_queries_share_native_filters_and_asset_placement() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let first = STANDARD.encode(support::photo_png([200, 60, 100, 255]));
    let second = STANDARD.encode(support::photo_png([25, 40, 180, 255]));
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_photo","id":"first","name":"Été.png","image_data":first},
        {"op":"add_photo","id":"second","name":"Snow.png","image_data":second},
        {"op":"set_photo","id":"first","rating":4,"flag":"pick","label":"red"},
        {"op":"add_album","id":"shoot","name":"Shoot"},
        {"op":"include_photo","album":"shoot","id":"first"},
        {"op":"save_filter","id":"best","name":"Best","query":{"album":"shoot","rating":4,"flag":"pick","search":"ÉTÉ"}}
    ]})).assert_status(200);
    let state = || studio.get("/state").json();
    let initial = state();
    assert!(initial["layers"].as_array().unwrap().is_empty());
    let catalog = &initial["photo_library"];
    assert_eq!(catalog["photos"].as_array().unwrap().len(), 2);
    assert!(!initial.to_string().contains(&first));
    let filtered = studio.post("/photos", json!({"revision":1,"filter":"best"}));
    filtered.assert_status(200);
    let filtered = filtered.json();
    assert_eq!(filtered["photos"], json!([catalog["photos"][0]]));
    let equivalent = studio.post(
        "/photos",
        json!({"revision":1,"query":{"search":"été","album":"shoot","rating":4,"flag":"pick"}}),
    );
    equivalent.assert_status(200);
    assert_eq!(equivalent.json(), filtered);

    let cli = workspace
        .liris()
        .args([
            "photo",
            "photos",
            "main.json",
            "--filter",
            "best",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&cli.stdout).unwrap(),
        filtered
    );
    let asset = catalog["photos"][0]["asset"].as_str().unwrap();
    let original = studio.get(&format!("/assets/{asset}.png"));
    original.assert_status(200);
    assert!(original.body.starts_with(b"\x89PNG"));

    for malformed in [
        json!({"revision":1,"query":null}),
        json!({"revision":1,"filter":null}),
        json!({"revision":1,"query":{},"filter":"best"}),
        json!({"revision":1,"query":{"search":"x","unknown":true}}),
        json!({"revision":1,"query":{"rating_op":"invalid"}}),
    ] {
        studio.post("/photos", malformed).assert_status(400);
    }
    studio
        .post("/photos", json!({"revision":0,"query":{}}))
        .assert_status(409);
    studio
        .post("/photos", json!({"revision":1,"filter":"unknown"}))
        .assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"place_photo","id":"first","layer":"copy"},
                {"op":"remove_album","id":"shoot"}
            ]}),
        )
        .assert_status(422);
    assert_eq!(state(), initial);

    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"place_photo","id":"first","layer":"copy"},
                {"op":"remove_photo","id":"first"}
            ]}),
        )
        .assert_status(200);
    let changed = state();
    assert_eq!(changed["layers"][0]["raster"]["asset"], asset);
    assert_eq!(changed["photo_library"]["albums"][0]["photos"], json!([]));
    assert_eq!(
        studio.get(&format!("/assets/{asset}.png")).body,
        original.body
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(state()["photo_library"], initial["photo_library"]);
}

#[test]
fn studio_photo_development_preview_and_export_share_cli_without_writing() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let original_raw = STANDARD.encode(support::tiny_linear_dng());
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_photo","id":"frame","name":"Frame.png",
                 "image_data":STANDARD.encode(support::photo_png([118,118,118,128]))},
                {"op":"add_photo","id":"raw","name":"Raw.dng","image_data":original_raw}
            ]}),
        )
        .assert_status(200);
    let state = studio.get("/state");
    let state_json = state.json();
    assert!(!state.text().contains(&original_raw));
    let raw_digest = state_json["photo_library"]["photos"][1]["raw_asset"]
        .as_str()
        .unwrap();
    studio
        .get(&format!("/assets/{raw_digest}.png"))
        .assert_status(404);
    let path = &studio.project;
    let saved = fs::read(path).unwrap();
    let preview = studio.post(
        "/preview-development",
        json!({"revision":1,"id":"frame","exposure":1.0}),
    );
    preview.assert_status(200);
    assert!(preview.headers.contains("content-type: image/png"));
    let cli = workspace
        .liris()
        .args([
            "photo",
            "preview-development",
            "main.json",
            "frame",
            "-",
            "--exposure",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, preview.body);
    let mut png = png::Decoder::new(std::io::Cursor::new(&preview.body))
        .read_info()
        .unwrap();
    let mut pixels = vec![0; png.output_buffer_size().unwrap()];
    png.next_frame(&mut pixels).unwrap();
    assert_eq!(&pixels[..4], &[162, 162, 162, 128]);

    for malformed in [
        json!({"revision":1,"id":"frame","exposure":null}),
        json!({"revision":1,"id":"frame","temperature":5200.5}),
        json!({"revision":1,"id":"frame","tint":0,"unknown":1}),
    ] {
        studio
            .post("/preview-development", malformed)
            .assert_status(400);
    }
    studio
        .post(
            "/preview-development",
            json!({"revision":0,"id":"frame","exposure":1}),
        )
        .assert_status(409);
    studio
        .post(
            "/preview-development",
            json!({"revision":1,"id":"frame","exposure":6}),
        )
        .assert_status(422);
    studio
        .post("/export-photo", json!({"revision":0,"id":"frame"}))
        .assert_status(409);
    studio
        .post(
            "/export-photo",
            json!({"revision":1,"id":"frame","format":null}),
        )
        .assert_status(400);
    studio
        .post(
            "/export-photo",
            json!({"revision":1,"id":"frame","quality":null}),
        )
        .assert_status(400);
    studio
        .post(
            "/export-photo",
            json!({"revision":1,"id":"frame","quality":80}),
        )
        .assert_status(422);
    assert_eq!(fs::read(path).unwrap(), saved);

    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{
                "op":"develop_photo","id":"frame","exposure":1.0
            }]}),
        )
        .assert_status(200);
    let exported = studio.post("/export-photo", json!({"revision":2,"id":"frame"}));
    exported.assert_status(200);
    assert_eq!(exported.body, preview.body);
    let jpeg = studio.post(
        "/export-photo",
        json!({"revision":2,"id":"frame","format":"jpeg","quality":80}),
    );
    jpeg.assert_status(200);
    assert!(jpeg.headers.contains("content-type: image/jpeg"));
    assert!(jpeg.headers.contains("-photo.jpg"));
    let cli = workspace
        .liris()
        .args([
            "photo",
            "export-photo",
            "main.json",
            "frame",
            "-",
            "--format",
            "jpeg",
            "--quality",
            "80",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, jpeg.body);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                {"op":"place_photo","id":"frame","layer":"copy"},
                {"op":"adjust","id":"copy","adjustment":{"kind":"invert"}}
            ]}),
        )
        .assert_status(200);
    let current = studio.post("/export-photo", json!({"revision":3,"id":"frame"}));
    current.assert_status(200);
    assert_eq!(current.body, exported.body);
    let current_jpeg = studio.post(
        "/export-photo",
        json!({"revision":3,"id":"frame","format":"jpeg","quality":80}),
    );
    current_jpeg.assert_status(200);
    assert_eq!(current_jpeg.body, jpeg.body);
}

#[test]
fn studio_photo_development_masks_preview_matches_committed_export() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_photo","id":"raw","name":"Raw.dng","image_data":STANDARD.encode(support::tiny_linear_dng())}
    ]})).assert_status(200);
    let initial = fs::read(&studio.project).unwrap();
    let masks = json!([{"id":"sky","name":"Sky","exposure":1,"components":[{"kind":"linear","start":[0.25,0],"end":[0.75,0]}]}]);
    let preview = studio.post(
        "/preview-development",
        json!({"revision":1,"id":"raw","masks":masks}),
    );
    preview.assert_status(200);
    studio
        .post(
            "/preview-development",
            json!({"revision":0,"id":"raw","masks":masks}),
        )
        .assert_status(409);
    for invalid in [
        Value::Null,
        json!([{"id":"sky","name":"Sky","exposure":1,"components":[{"kind":"linear","start":[0,0],"end":[1,0],"unknown":true}]}]),
    ] {
        studio
            .post(
                "/preview-development",
                json!({"revision":1,"id":"raw","masks":invalid}),
            )
            .assert_status(400);
    }
    let duplicate = masks[0].clone();
    studio
        .post(
            "/preview-development",
            json!({"revision":1,"id":"raw","masks":[duplicate,duplicate]}),
        )
        .assert_status(422);
    let body = br#"{"revision":1,"id":"raw","masks":[],"masks":[]}"#;
    studio.raw(&format!("POST /preview-development HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/json\r\nContent-Length: {1}\r\n\r\n", studio.authority, body.len()), body).assert_status(400);
    let mut padded = serde_json::to_vec(&json!({"revision":1,"id":"raw","masks":masks})).unwrap();
    padded.resize(9 * 1024, b' ');
    let headers = |path, len| {
        format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/json\r\nContent-Length: {len}\r\n\r\n",
            studio.authority
        )
    };
    assert_eq!(
        studio
            .raw(&headers("/preview-development", padded.len()), &padded)
            .body,
        preview.body
    );
    studio
        .raw(&headers("/preview-development", 72 * 1024 + 1), b"")
        .assert_status(400);
    studio
        .raw(&headers("/export-photo", padded.len()), b"")
        .assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), initial);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"develop_photo","id":"raw","masks":masks}]}),
        )
        .assert_status(200);
    let exported = studio.post("/export-photo", json!({"revision":2,"id":"raw"}));
    exported.assert_status(200);
    assert_eq!(exported.body, preview.body);
}

#[test]
fn studio_photo_xmp_requires_strict_revisioned_requests_and_matches_cli() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let source = STANDARD.encode(support::photo_png([118, 118, 118, 255]));
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_photo","id":"first","name":"First","image_data":source},
                {"op":"add_photo","id":"second","name":"Second","image_data":source}
            ]}),
        )
        .assert_status(200);
    let packet = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="5"/></rdf:RDF>"#;
    let saved = fs::read(&studio.project).unwrap();
    for invalid in [
        json!({"revision":1,"ids":["first"],"xmp":packet,"scope":null}),
        json!({"revision":1,"ids":["first"],"xmp":packet,"path":"ignored.xmp"}),
        json!({"ids":["first"],"xmp":packet}),
    ] {
        studio.post("/preview-xmp", invalid).assert_status(400);
    }
    studio
        .post(
            "/preview-xmp",
            json!({"revision":0,"ids":["first"],"xmp":packet}),
        )
        .assert_status(409);
    let preview = studio.post(
        "/preview-xmp",
        json!({"revision":1,"ids":["first","second"],"xmp":packet,"scope":"metadata"}),
    );
    preview.assert_status(200);
    assert_eq!(preview.json()["metadata"]["rating"], 5);
    assert_eq!(preview.json()["revision"], 1);
    let dtd = format!("<!DOCTYPE x [<!ENTITY value SYSTEM 'file:///path'>]>{packet}");
    studio
        .post(
            "/preview-xmp",
            json!({"revision":1,"ids":["first"],"xmp":dtd}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"import_xmp","ids":["first","second"],"xmp":packet,"scope":"metadata"}
            ]}),
        )
        .assert_status(200);
    studio
        .post("/export-xmp", json!({"revision":1,"id":"first"}))
        .assert_status(409);
    let exported = studio.post("/export-xmp", json!({"revision":2,"id":"first"}));
    exported.assert_status(200);
    assert!(
        exported
            .headers
            .contains("content-type: application/rdf+xml")
    );
    assert!(exported.headers.contains("-photo.xmp"));
    let cli = workspace
        .liris()
        .args([
            "photo",
            "export-xmp",
            "main.json",
            "first",
            "-",
            "--if-revision",
            "2",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, exported.body);
}

#[test]
fn studio_photo_slides_validates_revision_options_and_matches_cli_pptx() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_photo","id":"first","name":"First.png","image_data":STANDARD.encode(support::photo_png([118,118,118,255]))},
                {"op":"save_filter","id":"chosen","name":"Chosen","query":{"search":"First"}}
            ]}),
        )
        .assert_status(200);
    let saved = fs::read(&studio.project).unwrap();
    let request = json!({"revision":1,"filter":"chosen","layout":"1title","captions":true});
    let plan = studio.post("/preview-photo-slides", request.clone());
    plan.assert_status(200);
    assert_eq!(plan.json()["revision"], 1);
    assert_eq!(plan.json()["slides"][0]["title"], "First");
    for invalid in [
        json!({"revision":1,"filter":null}),
        json!({"revision":1,"layout":"3"}),
        json!({"revision":1,"path":"other.pptx"}),
        json!({"filter":"chosen"}),
    ] {
        studio
            .post("/preview-photo-slides", invalid)
            .assert_status(400);
    }
    studio
        .post(
            "/preview-photo-slides",
            json!({"revision":1,"filter":"chosen","album":"other"}),
        )
        .assert_status(422);
    studio
        .post(
            "/export-photo-slides",
            json!({"revision":0,"filter":"chosen"}),
        )
        .assert_status(409);
    let export = studio.post("/export-photo-slides", request);
    export.assert_status(200);
    assert!(
        export
            .headers
            .contains("application/vnd.openxmlformats-officedocument.presentationml.presentation")
    );
    assert!(export.headers.contains("-photo-slides.pptx"));
    let cli = workspace
        .liris()
        .args([
            "photo",
            "export-slides",
            "main.json",
            "-",
            "--filter",
            "chosen",
            "--layout",
            "1title",
            "--captions",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(export.body, cli.stdout);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
}

#[test]
fn studio_slide_images_zip_matches_cli_and_pins_revision() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_slide","id":"first","title":"First"},
                {"op":"add_slide","id":"hidden","title":"Second","hidden":true}
            ]}),
        )
        .assert_status(200);
    let saved = fs::read(&studio.project).unwrap();
    let endpoint = "/export-slides-images";
    for invalid in [
        json!({"revision":1,"slides":null}),
        json!({"revision":1,"format":"jpeg","transparent":true}),
        json!({"revision":1,"scale":5}),
        json!({"revision":1,"unknown":true}),
    ] {
        studio.post(endpoint, invalid).assert_status(400);
    }
    studio
        .post(endpoint, json!({"revision":0}))
        .assert_status(409);
    let response = studio.post(
        endpoint,
        json!({"revision":1,"format":"jpeg","slides":"2,1","include_hidden":true}),
    );
    response.assert_status(200);
    assert!(response.headers.contains("content-type: application/zip"));
    assert!(response.headers.contains("-slide-images.zip"));
    let zip = zip::ZipArchive::new(std::io::Cursor::new(&response.body)).unwrap();
    assert_eq!(
        zip.file_names().map(Result::unwrap).collect::<Vec<_>>(),
        ["slide-02.jpg", "slide-01.jpg"]
    );
    let cli = workspace
        .liris()
        .args([
            "docs",
            "export-slides",
            "main.json",
            "-",
            "--format",
            "zip",
            "--image-format",
            "jpeg",
            "--slides",
            "2,1",
            "--include-hidden",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(cli.stdout, response.body);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
}

#[test]
fn studio_docs_review_uses_shared_guarded_revisions_and_undo() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_paragraph","id":"story","text":"A calm pond."},
        {"op":"add_comment","id":"comment-1","paragraph":"story","author":"Mira","start":7,"end":11,"text":"Retain this wording."}
    ]})).assert_status(200);
    studio.post("/apply", json!({"revision":1,"changes":[
        {"op":"propose_paragraph","id":"proposal-1","paragraph":"story","author":"Mira","text":"The calm pond."}
    ]})).assert_status(200);
    let pending = studio.get("/state").json();
    assert_eq!(pending["docs"]["paragraphs"][0]["text"], "A calm pond.");
    assert_eq!(pending["docs"]["review"]["changes"][0]["id"], "proposal-1");
    let decide = |revision| {
        studio.post(
            "/apply",
            json!({"revision":revision,"changes":[
                {"op":"decide_review","id":"proposal-1","decision":"accept"}
            ]}),
        )
    };
    decide(1).assert_status(409);
    assert_eq!(studio.get("/state").json(), pending);
    decide(2).assert_status(200);
    let accepted = studio.get("/state").json();
    assert_eq!(accepted["docs"]["paragraphs"][0]["text"], "The calm pond.");
    assert_eq!(
        accepted["docs"]["review"]["comments"][0]["anchor"]["start"],
        9
    );
    assert!(accepted["docs"]["review"]["changes"].is_null());
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    let undo = studio.get("/state").json();
    assert_eq!(undo["docs"], pending["docs"]);
}

#[test]
fn studio_recording_routes_audition_and_commit_simulated_takes_with_revision_guards() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let upload = |path: &str, media: &str, body: &[u8]| {
        studio.raw(
            &format!("POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nContent-Length: {1}\r\n\r\n",
                studio.authority, body.len()), body
        )
    };
    let samples = [0.25_f32, -0.5, 0.125, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
    let pcm = "/record-pcm?revision=0&id=mic&start=240&sample-rate=48000&channels=1&format=f32le";
    upload(pcm, "audio/wav", &samples).assert_status(400);
    upload(pcm, "application/octet-stream", &samples[1..]).assert_status(422);
    assert_eq!(studio.get("/state").json()["revision"], 0);
    upload(pcm, "application/octet-stream", &samples).assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["audio"]["clips"][0]["start"], 240);
    assert_eq!(state["audio"]["clips"][0]["length"], 4);
    assert_eq!(state["audio"]["clips"][0]["bit_depth"], "32f");

    let midi = br#"{"type":"message","frame":0,"data":[144,60,120]}
{"type":"message","frame":12000,"data":[128,60,0]}
{"type":"message","frame":12000,"data":[144,64,100]}
{"type":"stop","frame":24000}
"#;
    let preview = upload(
        "/preview-record-midi?revision=1&id=phrase&start=0",
        "application/x-ndjson",
        midi,
    );
    preview.assert_status(200);
    assert_eq!(&preview.body[..4], b"RIFF");
    assert_eq!(studio.get("/state").json(), state);
    let path = "/record-midi?revision=1&id=phrase&start=48000&track=4";
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"set_clip","id":"mic","gain_db":-3}]}),
        )
        .assert_status(200);
    upload(path, "application/x-ndjson", midi).assert_status(409);
    assert!(studio.get("/state").json()["audio"]["sequence"].is_null());
    upload(
        &path.replace("revision=1", "revision=2"),
        "application/x-ndjson",
        midi,
    )
    .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 3);
    assert_eq!(state["audio"]["sequence"]["placements"][0]["start"], 192);
    assert_eq!(state["audio"]["sequence"]["placements"][0]["track"], 4);
    assert_eq!(state["audio"]["sequence"]["patterns"][0]["take_ticks"], 96);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert!(studio.get("/state").json()["audio"]["sequence"].is_null());
    studio
        .post("/redo", json!({"revision":4}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["audio"], state["audio"]);
    studio.get("/audio-recording.js").assert_status(200);
    studio.get("/audio-capture-worklet.js").assert_status(200);
}

#[test]
fn studio_photo_smart_upload_and_contents_are_revisioned() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let png = support::clone_png_row(&[[18, 105, 190, 255]; 3]);
    let upload = |url: &str, media: &str, origin: &str, bytes: &[u8]| {
        studio.raw(&format!(
            "POST {url} HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Type: {media}\r\nContent-Length: {}\r\n\r\n",
            studio.authority, bytes.len(),
        ), bytes)
    };
    let origin = format!("http://{}", studio.authority);
    let octet = "application/octet-stream";
    let position = "/place-smart?revision=0&id=paper&x=4&y=2";
    upload(position, octet, "http://localhost:9", &png).assert_status(403);
    upload(position, "image/png", &origin, &png).assert_status(400);
    upload("/place-smart?id=paper&x=4&y=2", octet, &origin, &png).assert_status(400);
    let placed = upload(position, octet, &origin, &png);
    placed.assert_status(200);
    assert_eq!(placed.json()["revision"], 1);
    upload(position, octet, &origin, &png).assert_status(409);
    studio.get("/smart.json?id=paper").assert_status(400);
    studio
        .get("/smart.json?id=paper&revision=1&id=paper")
        .assert_status(400);
    studio
        .get("/smart-project.json?id=paper&revision=1&path=unapproved")
        .assert_status(400);
    studio
        .get("/smart-project.json?id=paper&revision=0")
        .assert_status(409);
    let inspect = studio.get("/smart.json?id=%40selection&revision=1");
    inspect.assert_status(200);
    assert_eq!(inspect.json()["layer"], "paper");
    let download = studio.get("/smart-project.json?id=paper&revision=1");
    download.assert_status(200);
    assert!(
        download
            .headers
            .contains("content-disposition: attachment;")
    );
    assert!(download.headers.contains("x-content-type-options: nosniff"));
    assert_eq!(download.json()["document"]["width"], 3.0);
    assert_eq!(download.json()["document"]["layers"][0]["id"], "source");
    studio.get("/export.ora?revision=1").assert_status(422);
    studio.get("/export.png?revision=1").assert_status(200);

    let edit = studio.post(
        "/apply",
        json!({"revision":1,"changes":[
            {"op":"edit_smart","id":"paper","changes":[{"op":"set","id":"source","opacity":0.5}]}
        ]}),
    );
    edit.assert_status(200);
    assert_eq!(
        studio.get("/smart.json?id=paper&revision=2").json()["document"]["layers"][0]["opacity"],
        0.5
    );
    upload(
        "/replace-smart?revision=1&id=paper",
        octet,
        &origin,
        &download.body,
    )
    .assert_status(409);
    upload(
        "/replace-smart?revision=2&id=paper",
        octet,
        &origin,
        &download.body,
    )
    .assert_status(200);
    assert_eq!(
        studio.get("/smart.json?id=paper&revision=3").json()["document"]["layers"][0]["opacity"],
        1.0
    );
}

#[test]
fn studio_stack_preview_apply_revert_and_undo_share_default_http_worker() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let mut upload = Vec::new();
    for sample in [[20, 40, 80, 255], [60, 100, 160, 128], [200, 190, 180, 255]] {
        let png = support::clone_png_row(&[sample; 4]);
        upload.extend_from_slice(&(png.len() as u32).to_le_bytes());
        upload.extend_from_slice(&png);
    }
    studio.raw(&format!(
        "POST /place-smart-stack?revision=0&id=stack&x=0&y=0 HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/octet-stream\r\nContent-Length: {1}\r\n\r\n",
        studio.authority, upload.len()
    ), &upload).assert_status(200);
    let project = workspace.0.join("main.json");
    let bytes = || fs::read(&project).unwrap();
    let inspect = |revision| {
        studio
            .get(&format!("/smart.json?id=stack&revision={revision}"))
            .json()
    };
    let preview = |revision, mode| {
        studio.get(&format!(
            "/smart-stack-preview.png?id=stack&revision={revision}&mode={mode}"
        ))
    };
    let edit =
        |revision, id, mode| {
            studio.post("/apply", json!({
        "revision":revision, "changes":[{"op":"set_smart_stack_mode","id":id,"mode":mode}]
    }))
        };

    let before = bytes();
    let initial = inspect(1);
    assert_eq!(initial["stack_mode"], "median");
    let proposed = preview(1, "maximum");
    proposed.assert_status(200);
    assert!(proposed.headers.contains("content-type: image/png"));
    assert_ne!(proposed.body, preview(1, "median").body);
    preview(0, "maximum").assert_status(409);
    edit(0, "stack", "maximum").assert_status(409);
    edit(1, "missing", "maximum").assert_status(422);
    assert_eq!(bytes(), before);

    edit(1, "stack", "maximum").assert_status(200);
    assert_eq!(inspect(2)["document"], initial["document"]);
    assert_eq!(inspect(2)["stack_mode"], "maximum");
    assert_eq!(preview(2, "maximum").body, proposed.body);
    edit(2, "stack", "none").assert_status(200);
    assert_eq!(inspect(3)["document"], initial["document"]);
    assert_eq!(inspect(3)["stack_mode"], "none");

    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(inspect(4)["stack_mode"], "maximum");
    assert_eq!(preview(4, "maximum").body, proposed.body);
}

#[test]
fn studio_mixer_revision_and_audio_download_match_cli_replay() {
    let workspace = Workspace::new();
    let path = workspace.0.join("main.json");
    let tone = support::pulse_wav(2, 48_000);
    let media = workspace.0.join("tone.wav");
    fs::write(&media, tone).unwrap();
    let imported = workspace
        .liris()
        .args([
            "audio",
            "import",
            path.to_str().unwrap(),
            media.to_str().unwrap(),
            "--id",
            "cue",
        ])
        .output()
        .unwrap();
    assert!(imported.status.success());
    let studio = workspace.serve(&["main.json"]);
    studio.get("/mixer").assert_status(400);
    let base = studio.get("/mixer?revision=0").json();
    assert_eq!(base["tracks"][0]["id"], "audio:audio-1");
    let mix = json!({"op":"set_mix_track","track":"audio:audio-1","mix":{
        "gain_db":-6,"low_pass_hz":2700,"pan_keys":[{"frame":12,"value":-1},{"frame":90,"value":1}]
    }});
    studio
        .post("/apply", json!({"revision":0,"changes":[mix]}))
        .assert_status(200);
    studio.get("/mixer?revision=0").assert_status(409);
    let saved = studio.get("/mixer?revision=1").json();
    assert_eq!(saved["tracks"][0]["mix"]["gain_db"].as_f64(), Some(-6.0));
    studio
        .post("/apply", json!({"revision":0,"changes":[mix]}))
        .assert_status(409);
    let wav = studio.get("/bounce.wav?revision=1&bit_depth=32f");
    wav.assert_status(200);
    let replay = workspace
        .liris()
        .args([
            "audio",
            "bounce",
            path.to_str().unwrap(),
            "-",
            "--bit-depth",
            "32f",
        ])
        .output()
        .unwrap();
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert_eq!(wav.body, replay.stdout);
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert_eq!(
        studio.get("/mixer?revision=2").json()["tracks"],
        base["tracks"]
    );
}

#[test]
fn studio_canvas_publication_preview_and_proof_share_guarded_edits() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let edit = |revision, edit: Value| {
        studio.post(
            "/apply",
            json!({"revision":revision,"changes":[{"op":"publication","edit":edit}]}),
        )
    };
    edit(0, json!({"action":"start","width_mm":100,"height_mm":120})).assert_status(200);
    let state = studio.get("/state").json();
    let parent = &state["publication"]["parents"][0]["board"];
    let x = parent["x"].as_f64().unwrap() + 10.0;
    let y = parent["y"].as_f64().unwrap() + 10.0;
    studio.post("/apply",json!({"revision":1,"changes":[{"op":"create","kind":"rectangle","id":"mark","x":x,"y":y,"width":18,"height":14,"fill":"#225た"}]}))
        .assert_status(422);
    studio.post("/apply",json!({"revision":1,"changes":[{"op":"create","kind":"rectangle","id":"mark","x":x,"y":y,"width":18,"height":14,"fill":"#225587"}]}))
        .assert_status(200);
    studio
        .get("/publication-overlay.svg?board=page-1")
        .assert_status(400);
    studio
        .get("/publication-overlay.svg?revision=1&board=page-1")
        .assert_status(409);
    studio
        .get("/publication-overlay.svg?revision=2&board=page-1&board=parent-a")
        .assert_status(400);
    let overlay = studio.get("/publication-overlay.svg?revision=2&board=page-1");
    overlay.assert_status(200);
    assert!(String::from_utf8(overlay.body).unwrap().contains("#225587"));
    studio
        .get("/export.png?revision=2&board=page-1")
        .assert_status(200);
    edit(
        2,
        json!({"action":"override_item","page":"page-1","source":"mark"}),
    )
    .assert_status(200);
    let overlay = studio.get("/publication-overlay.svg?revision=3&board=page-1");
    assert!(!String::from_utf8(overlay.body).unwrap().contains("#225587"));
    studio
        .get("/publication-proof.pdf?revision=2")
        .assert_status(409);
    studio
        .get("/publication-proof.pdf?revision=3&scale=4")
        .assert_status(400);
    studio
        .get("/publication-proof.pdf?revision=3&path=elsewhere")
        .assert_status(400);
    let proof = studio.get("/publication-proof.pdf?revision=3&layout=spreads&scale=1");
    proof.assert_status(200);
    assert!(proof.headers.contains("content-type: application/pdf"));
    assert!(proof.headers.contains("content-disposition: attachment;"));
    assert!(proof.body.starts_with(b"%PDF-1.7"));
    assert_eq!(studio.get("/state").json()["revision"], 3);

    let pixels = support::clone_png_row(&[[19, 80, 103, 255]; 3]);
    studio.raw(
        &format!(
            "POST /place-smart?revision=3&id=badge&x={x}&y={y} HTTP/1.1\r\nHost: {}\r\nOrigin: http://{}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",
            studio.authority, studio.authority, pixels.len(),
        ),
        &pixels,
    ).assert_status(200);
    let overlay = studio.get("/publication-overlay.svg?revision=4&board=page-1");
    overlay.assert_status(200);
    assert!(
        String::from_utf8(overlay.body)
            .unwrap()
            .contains("data:image/png")
    );
    studio
        .get("/publication-proof.pdf?revision=4")
        .assert_status(200);
    studio
        .get("/smart-project.json?revision=4&id=badge")
        .assert_status(200);
}

#[test]
fn studio_video_captions_guard_sidecar_overlay_and_burned_exports() {
    let ws = Workspace::new();
    ws.new_project("main.json");
    let studio = ws.serve(&["main.json"]);
    studio.get("/video-captions.js").assert_status(200);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"set_timeline","fps":24,"frames":12},
        {"op":"add_board","id":"crop","name":"Crop","x":8,"y":4,"width":40,"height":24},
        {"op":"import_captions","track":"en","name":"English","format":"srt","source":"1\n00:00:00,042 --> 00:00:00,125\nCrête\n"}
    ]})).assert_status(200);
    studio.get("/captions").assert_status(400);
    studio.get("/captions?revision=0").assert_status(409);
    let snapshot = studio.get("/captions?revision=1").json();
    assert_eq!(snapshot["tracks"][0]["cues"][0]["start"], 1);
    assert_eq!(snapshot["tracks"][0]["cues"][0]["end"], 3);
    studio
        .get("/caption-overlay?track=en&revision=0&frame=1")
        .assert_status(409);
    let overlay = studio
        .get("/caption-overlay?track=en&revision=1&frame=1&board=crop")
        .json();
    assert_eq!(overlay["layers"].as_array().unwrap().len(), 2);
    assert_eq!(
        studio
            .get("/caption-overlay?track=en&revision=1&frame=3")
            .json()["layers"],
        json!([])
    );
    assert!(
        String::from_utf8(studio.get("/export.vtt?track=en&revision=1").body)
            .unwrap()
            .contains("00:00:00.042 --> 00:00:00.125\nCrête")
    );
    studio
        .get("/export.png?frame=1&burn_captions=en")
        .assert_status(400);
    studio
        .get("/export.png?frame=1&revision=0&burn_captions=en")
        .assert_status(409);
    let burned = studio.get("/export.png?frame=1&revision=1&board=crop&burn_captions=en");
    burned.assert_status(200);
    assert_ne!(
        burned.body,
        studio.get("/export.png?frame=1&revision=1&board=crop").body
    );
    let cli = ws
        .liris()
        .args([
            "video",
            "render",
            "main.json",
            "-",
            "--frame",
            "1",
            "--board",
            "crop",
            "--burn-captions",
            "en",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(burned.body, cli.stdout);
    studio
        .get("/export.mov?revision=1&from=0&to=3&burn_captions=en")
        .assert_status(200);
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    studio.get("/captions?revision=2").assert_status(422);
    studio
        .post("/redo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/captions?revision=3").json()["tracks"],
        snapshot["tracks"]
    );
}

#[test]
fn sketch_dxf_upload_and_export_require_current_revisions_and_explicit_losses() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--port", "0"]);
    let drawing = b"0\nSECTION\n2\nENTITIES\n0\nCIRCLE\n10\n3\n20\n5\n40\n1\n0\nENDSEC\n0\nEOF\n";
    let upload = |path: &str| {
        studio.raw(
        &format!("POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/dxf\r\nContent-Length: {1}\r\n\r\n",
            studio.authority,drawing.len()),
        drawing,
    )
    };
    upload("/preview-sketch.dxf").assert_status(400);
    upload("/preview-sketch.dxf?revision=1").assert_status(409);
    let preview = upload("/preview-sketch.dxf?revision=0");
    preview.assert_status(200);
    assert_eq!(preview.json()["requires_allow_loss"], true);
    assert_eq!(studio.get("/state").json()["revision"], 0);
    assert!(studio.get("/state").json().get("sketch").is_none());
    upload("/import-sketch.dxf?revision=0").assert_status(422);
    upload("/import-sketch.dxf?revision=0&allow_loss=true").assert_status(200);
    assert_eq!(studio.get("/state").json()["revision"], 1);
    studio.get("/sketch.dxf").assert_status(400);
    studio.get("/sketch.dxf?revision=0").assert_status(409);
    studio.get("/sketch-dxf.json?revision=1").assert_status(200);
    let exported = studio.get("/sketch.dxf?revision=1");
    exported.assert_status(200);
    assert!(
        exported
            .headers
            .to_ascii_lowercase()
            .contains("content-type: application/dxf")
    );
    assert_eq!(
        liris::SketchDxfImport::read(&exported.body)
            .unwrap()
            .report()["entities"],
        1
    );
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert!(studio.get("/state").json().get("sketch").is_none());
}

#[test]
fn sketch_offset_endpoints_preview_and_commit_one_guarded_edit() {
    let workspace = Workspace::new();
    let cad = |args: &[&str]| {
        let output = workspace.liris().arg("sculpt").args(args).output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    cad(&["new-sketch", "main.json", "--unit", "mm"]);
    cad(&[
        "add-sketch-entity",
        "main.json",
        "rim",
        "--layer",
        "drawing",
        "--geometry",
        r#"{"kind":"arc","center":[2,3],"radius":12,"start_angle":295,"sweep_angle":145}"#,
    ]);
    let studio = workspace.serve(&["main.json"]);
    let request = json!({"source":"rim","id":"rim-offset","distance":4,"side":[-14,3]});
    let body = |revision| json!({"revision":revision,"request":request});
    let before = fs::read(&studio.project).unwrap();
    studio
        .post("/preview-sketch-offset", body(0))
        .assert_status(409);
    studio
        .post("/apply-sketch-offset", json!({"request":request}))
        .assert_status(400);
    let boundary = json!({"revision":1,"request":{"source":"rim","id":"rim-offset","distance":4,"side":[-10,3]}});
    studio
        .post("/apply-sketch-offset", boundary)
        .assert_status(422);
    let reply = studio.post("/preview-sketch-offset", body(1));
    reply.assert_status(200);
    let plan = reply.json()["plan"].clone();
    assert_eq!(plan["geometry"]["arc"]["radius"], 16.0);
    assert_eq!(plan["geometry"]["arc"]["sweep_angle"], 145.0);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    cad(&[
        "set-sketch-layer",
        "main.json",
        "drawing",
        "--color",
        "#195768",
        "--if-revision",
        "1",
    ]);
    let concurrent = fs::read(&studio.project).unwrap();
    studio
        .post("/apply-sketch-offset", body(1))
        .assert_status(409);
    assert_eq!(fs::read(&studio.project).unwrap(), concurrent);
    studio
        .post("/apply-sketch-offset", body(2))
        .assert_status(200);
    let saved = cad(&["read-sketch", "main.json"]);
    assert_eq!(saved["revision"], 3);
    assert_eq!(saved["resolved"][0]["geometry"], plan["source_geometry"]);
    assert_eq!(saved["resolved"][1]["geometry"], plan["geometry"]);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    let undone = cad(&["read-sketch", "main.json"]);
    assert_eq!(undone["resolved"].as_array().unwrap().len(), 1);
    assert_eq!(undone["layers"][0]["color"], "#195768");
}

#[test]
fn studio_canvas_story_overlay_and_overset_proof_are_revision_guarded() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let edit = |revision, changes: Vec<Value>| {
        studio.post("/apply", json!({"revision":revision,"changes":changes}))
    };
    edit(
        0,
        vec![json!({"op":"publication","edit":{"action":"start","width_mm":100,"height_mm":120}})],
    )
    .assert_status(200);
    edit(1,vec![
        json!({"op":"story","edit":{"action":"add_story","id":"essay","name":"Essay","text":"Morning light; evening skies."}}),
        json!({"op":"story","edit":{"action":"add_frame","id":"small","name":"First","page":"page-1","story":"essay","rect":{"x_mm":10,"y_mm":10,"width_mm":40,"height_mm":6}}}),
    ]).assert_status(200);
    let state = studio.get("/state").json();
    assert!(
        state["publication"]["story"]["overset"]["characters"]
            .as_u64()
            .unwrap()
            > 0
    );
    studio
        .get("/publication-story.svg?board=page-1")
        .assert_status(400);
    studio
        .get("/publication-story.svg?revision=1&board=page-1")
        .assert_status(409);
    studio
        .get("/publication-story.svg?revision=2&board=parent-a")
        .assert_status(422);
    let text = studio.get("/publication-story.svg?revision=2&board=page-1");
    text.assert_status(200);
    assert!(text.headers.contains("x-liris-overset-characters:"));
    let page = studio.get("/publication-page.png?revision=2&board=page-1");
    page.assert_status(200);
    assert!(page.headers.contains("content-type: image/png"));
    assert!(page.headers.contains("x-liris-overset-characters:"));
    assert!(
        String::from_utf8(text.body)
            .unwrap()
            .contains("publication-story-line-")
    );
    studio
        .get("/publication-proof.pdf?revision=2&scale=1")
        .assert_status(422);
    studio
        .get("/publication-proof.pdf?revision=2&scale=1&allow_overset=true")
        .assert_status(200);
    studio
        .get("/publication-overlay.svg?revision=2&board=page-1&allow_overset=true")
        .assert_status(400);
    edit(
        1,
        vec![json!({"op":"story","edit":{"action":"set_story","id":"essay","text":"Stale"}})],
    )
    .assert_status(409);
    assert_eq!(
        studio.get("/state").json()["publication"]["story"]["stories"][0]["text"],
        "Morning light; evening skies."
    );
}

#[test]
fn studio_canvas_story_first_baseline_shares_rendering_and_undo() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"publication","edit":{"action":"start","width_mm":100,"height_mm":120}},
        {"op":"story","edit":{"action":"add_story","id":"essay","name":"Essay","text":"Morning light."}},
        {"op":"story","edit":{"action":"add_frame","id":"main","name":"Frame","page":"page-1","story":"essay",
            "rect":{"x_mm":10,"y_mm":10,"width_mm":50,"height_mm":40}}}
    ]})).assert_status(200);
    let original = studio.get("/publication-story.svg?revision=1&board=page-1");
    original.assert_status(200);
    let patch = |revision| {
        studio.post("/apply", json!({"revision":revision,"changes":[
        {"op":"story","edit":{"action":"set_frame","id":"main","first_baseline":{"mode":"fixed","minimum_mm":9}}}
    ]}))
    };
    patch(0).assert_status(409);
    patch(1).assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(
        state["publication"]["story"]["frames"][0]["first_baseline"],
        json!({"mode":"fixed","minimum_mm":9.0})
    );
    let updated = studio.get("/publication-story.svg?revision=2&board=page-1");
    assert_ne!(original.body, updated.body);
    studio
        .get("/publication-proof.pdf?revision=2&scale=1")
        .assert_status(200);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    let undone = studio.get("/publication-story.svg?revision=3&board=page-1");
    assert_eq!(original.body, undone.body);
}

#[test]
fn studio_canvas_publication_editions_share_revision_guards_and_cli_bytes() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"publication","edit":{"action":"start","width_mm":100,"height_mm":120}},
        {"op":"story","edit":{"action":"add_story","id":"harbor","name":"Harbor","text":"Café tide & current."}},
        {"op":"story","edit":{"action":"add_frame","id":"first","name":"First","page":"page-1","rect":{"x_mm":9,"y_mm":11,"width_mm":82,"height_mm":54},"story":"harbor"}}
    ]})).assert_status(200);
    for (format, extension) in [("epub", "epub"), ("fixed-epub", "epub"), ("pptx", "pptx")] {
        let report = studio.get(&format!(
            "/publication-edition?revision=1&format={format}&title=Harbor"
        ));
        report.assert_status(200);
        assert_eq!(report.json()["report"]["losses"], json!([]));
        let response = studio.get(&format!(
            "/publication-edition.{extension}?revision=1&format={format}&title=Harbor"
        ));
        response.assert_status(200);
        let cli = workspace
            .liris()
            .args([
                "canvas",
                "export-publication",
                "main.json",
                "-",
                "--format",
                format,
                "--title",
                "Harbor",
                "--if-revision",
                "1",
            ])
            .output()
            .unwrap();
        assert!(
            cli.status.success(),
            "{}",
            String::from_utf8_lossy(&cli.stderr)
        );
        assert_eq!(response.body, cli.stdout);
    }
    studio
        .get("/publication-edition?revision=0&format=epub")
        .assert_status(409);
    studio
        .get("/publication-edition.epub?revision=1&format=pptx")
        .assert_status(400);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_canvas_publication_press_uses_the_uploaded_profile_and_pinned_revision() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"publication","edit":{"action":"start","width_mm":101.6,"height_mm":152.4}}
            ]}),
        )
        .assert_status(200);
    let profile = include_bytes!("support/publication-press.icc");
    fs::write(workspace.0.join("fixture.icc"), profile).unwrap();
    let post = |target: &str, body: &[u8]| {
        studio.raw(
        &format!("POST {target} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/octet-stream\r\nContent-Length: {1}\r\n\r\n",studio.authority,body.len()), body)
    };
    post("/publication-press?revision=0", profile).assert_status(409);
    post("/publication-press?revision=1", b"bad profile").assert_status(422);
    let review = post(
        "/publication-press?revision=1&bleed_mm=3.175&crop_marks=true&scale=1",
        profile,
    );
    review.assert_status(200);
    assert_eq!(review.json()["report"]["dpi"], 96);
    let pdf = post(
        "/publication-press.pdf?revision=1&bleed_mm=3.175&crop_marks=true&scale=1",
        profile,
    );
    pdf.assert_status(200);
    assert!(pdf.headers.contains("content-type: application/pdf"));
    let cli = workspace
        .liris()
        .args([
            "canvas",
            "export-press-pdf",
            "main.json",
            "-",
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
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(pdf.body, cli.stdout);
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_canvas_story_publication_preview_renders_smart_objects_without_unblocking_svg() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"publication","edit":{
                "action":"start","width_mm":100,"height_mm":120
            }}]}),
        )
        .assert_status(200);
    let state = studio.get("/state").json();
    let board = &state["publication"]["pages"][0]["board"];
    let x = board["x"].as_f64().unwrap() + 20.0;
    let y = board["y"].as_f64().unwrap() + 12.0;
    let png = support::clone_png_row(&[[27, 169, 79, 255]; 10]);
    studio.raw(&format!(
        "POST /place-smart?id=art&revision=1&x={x}&y={y} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/octet-stream\r\nContent-Length: {1}\r\n\r\n",
        studio.authority,png.len(),
    ),&png).assert_status(200);
    studio
        .get("/publication-page.png?revision=2&board=main")
        .assert_status(422);
    studio
        .get("/publication-page.png?revision=2&board=parent-a")
        .assert_status(422);
    studio
        .get("/publication-page.png?revision=2&board=page-1&scale=8")
        .assert_status(400);
    let preview = studio.get("/publication-page.png?revision=2&board=page-1");
    preview.assert_status(200);
    let image = resvg::tiny_skia::Pixmap::decode_png(&preview.body).unwrap();
    let inside = image.pixel(22, 12).unwrap();
    assert!(inside.green() > 120 && inside.red() < 65);
    let white = image.pixel(0, 0).unwrap();
    assert_eq!(
        [white.red(), white.green(), white.blue(), white.alpha()],
        [255, 255, 255, 255]
    );

    let svg = studio.get("/export.svg?board=page-1");
    assert_ne!(svg.status, 200);
    assert!(
        svg.json()["error"]
            .as_str()
            .unwrap()
            .contains("Smart Objects")
    );
}

#[test]
fn studio_symbols_revisioned_preview_matches_native_cli_and_undo() {
    let ws = Workspace::new();
    ws.new_project("main.json");
    let studio = ws.serve(&["main.json"]);
    studio.get("/symbols.js").assert_status(200);
    studio.get("/symbols").assert_status(400);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"set_timeline","fps":12,"frames":6},
        {"op":"add_symbol","id":"flag","name":"Flag","width":20,"height":20,"frames":3},
        {"op":"edit_symbol","id":"flag","changes":[
            {"op":"create","kind":"rectangle","id":"front","x":1,"y":2,"width":8,"height":10,"fill":"#bb3322"},
            {"op":"set_key","id":"front","frame":0,"x":1},
            {"op":"set_key","id":"front","frame":2,"x":12}
        ]},
        {"op":"place_symbol","id":"left","symbol":"flag","x":8,"y":3,"offset":2,"playback":"hold"}
    ]})).assert_status(200);
    studio.get("/symbols?revision=0").assert_status(409);
    assert_eq!(
        studio.get("/symbols?revision=1").json()["symbols"][0]["uses"],
        1
    );
    assert_eq!(
        studio.get("/symbol?id=flag&revision=1").json()["timeline"]["frames"],
        3
    );
    studio
        .get("/symbols.svg?revision=0&frame=1")
        .assert_status(409);
    let preview = studio.get("/symbols.svg?revision=1&frame=1");
    preview.assert_status(200);
    assert!(String::from_utf8_lossy(&preview.body).contains("#bb3322"));
    let pose = studio.get("/symbols.svg?revision=1&symbol=flag&frame=2");
    pose.assert_status(200);
    let cli = ws
        .liris()
        .args([
            "draw",
            "render-symbol",
            "main.json",
            "flag",
            "-",
            "--frame",
            "2",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(pose.body, cli.stdout);
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert_eq!(
        studio.get("/symbols?revision=2").json()["symbols"],
        json!([])
    );
    studio
        .post("/redo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/symbols.svg?revision=3&frame=1").body,
        preview.body
    );
}

#[test]
fn studio_material_exposed_controls_share_preview_bindings_and_revision_guards() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--port", "0"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"edit_material","edit":{"action":"new","name":"Original sample"}},
        {"op":"edit_material","edit":{"action":"add_node","id":"body","label":"Body","spec":{"kind":"value","value":0.2}}},
        {"op":"edit_material","edit":{"action":"add_node","id":"trim","label":"Trim","spec":{"kind":"value","value":0.75}}},
        {"op":"edit_material","edit":{"action":"assign","output":"height","source":"body"}},
        {"op":"edit_material","edit":{"action":"assign","output":"roughness","source":"trim"}},
        {"op":"edit_material","edit":{"action":"controls","edit":{"action":"expose","id":"level","node":"body","parameter":"value"}}},
        {"op":"edit_material","edit":{"action":"controls","edit":{"action":"bind","id":"level","node":"trim","parameter":"value"}}}
    ]})).assert_status(200);
    let map = |revision, channel| {
        studio.get(&format!(
            "/material-map.png?revision={revision}&channel={channel}&width=16&height=16"
        ))
    };
    let before = map(1, "height");
    before.assert_status(200);
    assert_eq!(before.body, map(1, "roughness").body);
    let stored = fs::read(&studio.project).unwrap();
    let edit = |revision, value| {
        studio.post("/apply",json!({"revision":revision,"changes":[
        {"op":"edit_material","edit":{"action":"controls","edit":{"action":"set","id":"level","value":value}}}
    ]}))
    };
    edit(0, 0.8).assert_status(409);
    edit(1, 1.1).assert_status(422);
    assert_eq!(stored, fs::read(&studio.project).unwrap());
    edit(1, 0.8).assert_status(200);
    map(1, "height").assert_status(409);
    let raised = map(2, "height");
    assert_ne!(raised.body, before.body);
    assert_eq!(raised.body, map(2, "roughness").body);
    let view = studio.get("/material-graph.json?revision=2");
    view.assert_status(200);
    assert_eq!(view.json()["controls"][0]["value"], 0.8);
    assert_eq!(
        view.json()["control_fields"]["trim"]["value"]["fallback"],
        0.75
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(map(3, "height").body, before.body);
    assert_eq!(map(3, "roughness").body, before.body);
}

#[test]
fn studio_material_presets_share_guarded_edits_and_read_only_renders() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--port", "0"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"edit_material","edit":{"action":"new","name":"Original sample"}},
        {"op":"edit_material","edit":{"action":"add_node","id":"body","label":"Body","spec":{"kind":"color","color":"#335874"}}},
        {"op":"edit_material","edit":{"action":"assign","output":"base-color","source":"body"}},
        {"op":"edit_material","edit":{"action":"controls","edit":{"action":"expose","id":"glaze","node":"body","parameter":"color"}}}
    ]})).assert_status(200);
    let edit = |revision, change| {
        studio.post(
            "/apply",
            json!({"revision":revision,"changes":[
                {"op":"edit_material","edit":{"action":"controls","edit":change}}
            ]}),
        )
    };
    let map = |revision, query: &str| {
        studio.get(&format!(
            "/material-map.png?revision={revision}&channel=base-color&width=32&height=32{query}"
        ))
    };
    let cool = map(1, "");
    cool.assert_status(200);
    edit(
        1,
        json!({"action":"save_preset","name":"Sea mist + cobalt"}),
    )
    .assert_status(200);
    edit(2, json!({"action":"set","id":"glaze","value":"#a64f2b"})).assert_status(200);
    let stored = fs::read(&studio.project).unwrap();
    let name = "&control_preset=Sea+mist+%2B+cobalt";
    let warm = map(3, "");
    warm.assert_status(200);
    assert_ne!(warm.body, cool.body);
    map(2, name).assert_status(409);
    let projected = map(3, name);
    projected.assert_status(200);
    assert_eq!(projected.body, cool.body);
    let render = studio.get(&format!(
        "/material-preview.png?revision=3&width=64&height=64&size=32{name}"
    ));
    render.assert_status(200);
    let apply = json!({"action":"apply_preset","name":"Sea mist + cobalt"});
    edit(2, apply.clone()).assert_status(409);
    assert_eq!(fs::read(&studio.project).unwrap(), stored);
    edit(3, apply).assert_status(200);
    assert_eq!(map(4, "").body, cool.body);
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    assert_eq!(map(5, "").body, warm.body);
    assert_eq!(map(5, name).body, cool.body);
}

#[test]
fn material_graph_previews_are_read_only_and_optimistic() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--port", "0"]);
    studio.post("/apply", json!({
        "revision":0,
        "changes":[{"op":"edit_material","edit":{"action":"new","name":"Surface sample","preset":"slate","seed":18}}]
    })).assert_status(200);
    let state = studio.get("/material-graph.json?revision=1");
    state.assert_status(200);
    assert_eq!(state.json()["seed"], 18);
    assert_eq!(state.json()["ports"]["normal"]["output"], "normal");
    studio.get("/material-preview.png").assert_status(400);
    studio
        .get("/material-preview.png?revision=0")
        .assert_status(409);
    studio
        .get("/material-map.png?revision=1&channel=height&node=grain")
        .assert_status(400);
    let height =
        studio.get("/material-map.png?revision=1&channel=height&width=48&height=32&depth=16");
    height.assert_status(200);
    assert_eq!(&height.body[16..26], &[0, 0, 0, 48, 0, 0, 0, 32, 16, 0]);
    studio
        .get("/material-preview.png?revision=1&width=128&height=96&size=48")
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["revision"], 1);
    studio.post("/apply", json!({
        "revision":1,
        "changes":[{"op":"edit_material","edit":{"action":"connect","node":"normal","port":"source","source":"color"}}]
    })).assert_status(422);
    assert_eq!(studio.get("/state").json()["revision"], 1);
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert!(studio.get("/state").json().get("material_graph").is_none());
}

#[test]
fn studio_compositions_expose_pinned_timing_scope_preview_and_history() {
    let ws = Workspace::new();
    ws.new_project("main.json");
    let studio = ws.serve(&["main.json"]);
    studio.get("/compositions.js").assert_status(200);
    studio.get("/compositions").assert_status(400);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"set_timeline","fps":12,"frames":8},
        {"op":"create","kind":"rectangle","id":"shape","x":4,"y":4,"width":20,"height":10,"fill":"#ef6119"},
        {"op":"set_span","id":"shape","start":2,"end":6},
        {"op":"precompose","id":"composite","instance":"clip","name":"Cutaway","layers":["shape"]}
    ]})).assert_status(200);
    studio.get("/compositions?revision=0").assert_status(409);
    let listing = studio.get("/compositions?revision=1").json();
    assert_eq!(listing["compositions"][0]["frames"], 4);
    assert_eq!(listing["instances"][0]["span"], json!({"start":2,"end":6}));
    let scope = studio.get("/composition?id=composite&revision=1").json();
    assert_eq!(scope["layers"][0]["span"], json!({"start":0,"end":4}));
    let view = studio.get("/symbols.svg?revision=1&symbol=composite&frame=1");
    view.assert_status(200);
    let cli = ws
        .liris()
        .args([
            "video",
            "render-composition",
            "main.json",
            "composite",
            "-",
            "--frame",
            "1",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(view.body, cli.stdout);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_composition_instance","id":"clip","source_in":1,"end":5}
            ]}),
        )
        .assert_status(200);
    assert_eq!(
        studio.get("/compositions?revision=2").json()["instances"][0]["source_in"],
        1
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    let restored = studio.get("/compositions?revision=3").json();
    assert_eq!(restored["instances"], listing["instances"]);
}

#[test]
fn studio_canvas_idml_requires_preflight_review_and_projects_retain_editable_threads() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let source = support::idml::fixture(false, false);
    let post = |path: &str, bytes: &[u8], media: &str| {
        studio.raw(&format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {media}\r\nX-Liris-Filename: Leaf.idml\r\nContent-Length: {1}\r\n\r\n",
            studio.authority,bytes.len(),
        ),bytes)
    };
    let mime = support::idml::MEDIA;
    post("/inspect-idml", &source, "application/zip").assert_status(400);
    let inspected = post("/inspect-idml", &source, mime);
    inspected.assert_status(200);
    assert_eq!(inspected.json()["report"]["frames"], 2);
    post("/place-idml?revision=2", &source, mime).assert_status(409);
    assert!(studio.get("/state").json()["publication"].is_null());
    post("/place-idml?revision=0", &source, mime).assert_status(200);
    assert_eq!(
        studio.get("/state").json()["publication"]["story"]["stories"][0]["text"],
        support::idml::TEXT
    );
    studio.get("/idml-info?revision=0").assert_status(409);
    studio
        .get("/idml-info?revision=1&allow_loss=true")
        .assert_status(400);
    let info = studio.get("/idml-info?revision=1");
    info.assert_status(200);
    assert_eq!(info.json()["report"]["pages"], 3);
    studio.get("/export.idml?revision=0").assert_status(409);
    let download = studio.get("/export.idml?revision=1");
    download.assert_status(200);
    assert!(download.headers.contains(mime));
    assert!(download.body.starts_with(b"PK\x03\x04"));
    let reopened = post("/import-idml", &download.body, mime);
    reopened.assert_status(201);
    let prefix = reopened.json()["project"]["url"]
        .as_str()
        .unwrap()
        .trim_end_matches('/')
        .to_owned();
    let state = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(
        state["publication"]["story"]["stories"][0]["text"],
        support::idml::TEXT
    );
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert!(studio.get("/state").json()["publication"].is_null());
    studio
        .post("/redo", json!({"revision":2}))
        .assert_status(200);
    studio.post("/apply",json!({"revision":3,"changes":[{"op":"publication","edit":{"action":"set_page","id":"page-1","folio":{"number":42}}}]})).assert_status(200);
    let info = studio.get("/idml-info?revision=4").json();
    assert!(!info["report"]["warnings"].as_array().unwrap().is_empty());
    studio.get("/export.idml?revision=4").assert_status(422);
    studio
        .get("/export.idml?revision=4&allow_loss=true")
        .assert_status(200);
}

#[test]
fn studio_canvas_indd_preview_is_read_only_and_idml_paragraph_edits_are_guarded() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let source = support::idml::native_envelope("PNG", &support::photo_png([32, 123, 170, 255]));
    let post = |path: &str, bytes: &[u8], filename: &str| {
        studio.raw(&format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {2}\r\nX-Liris-Filename: {filename}\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, bytes.len(), support::idml::MEDIA
        ),bytes)
    };
    let before = studio.get("/state").json();
    let preview = post("/inspect-idml", &source, "Tide.INDD");
    preview.assert_status(200);
    assert_eq!(preview.json()["native_indesign"]["editable"], false);
    assert_eq!(preview.json()["native_indesign"]["title"], "Tide & harbor");
    assert_eq!(
        preview.json()["native_indesign"]["preview"]["media_type"],
        "image/png"
    );
    post("/inspect-idml", &source[..16], "Truncated.indt").assert_status(422);
    post("/import-idml", &source, "Tide.indd").assert_status(422);
    post(
        "/place-idml?revision=0&allow_loss=true",
        &source,
        "Tide.indd",
    )
    .assert_status(422);
    let native_pages = support::idml::native_page_envelope();
    let first = post("/inspect-idml", &native_pages, "Pages.indt").json();
    assert_eq!(first["native_indesign"]["preview_page"], 2);
    let later = post("/inspect-idml?page=5", &native_pages, "Pages.indt").json();
    assert_eq!(later["native_indesign"]["preview_page"], 5);
    assert_ne!(
        first["native_indesign"]["preview"]["data"],
        later["native_indesign"]["preview"]["data"]
    );
    post("/inspect-idml?page=8", &native_pages, "Pages.indt").assert_status(422);
    post("/inspect-idml?page=0", &native_pages, "Pages.indt").assert_status(400);
    post("/inspect-idml?page=5&page=2", &native_pages, "Pages.indt").assert_status(400);
    assert_eq!(studio.get("/state").json(), before);

    let recovery = support::idml::recovery_fixture();
    post("/inspect-idml", &recovery, "Recovery.idml").assert_status(422);
    let reviewed = post("/inspect-idml?recover=true", &recovery, "Recovery.idml");
    reviewed.assert_status(200);
    assert_eq!(
        reviewed.json()["report"]["linked_assets"][0]["name"],
        "drawing sheet.png"
    );
    post(
        "/place-idml?revision=0&recover=true",
        &recovery,
        "Recovery.idml",
    )
    .assert_status(422);
    assert_eq!(studio.get("/state").json(), before);

    let linked_story = support::idml::native_linked_story_fixture(false);
    let review = post("/inspect-indd-stories", &linked_story, "Graphics.indt");
    review.assert_status(200);
    let review = review.json();
    let assets = review["report"]["linked_assets"].as_array().unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0]["name"], "proof-plate.png");
    assert_eq!(assets[0]["native_placement"]["page"], 1);
    assert_eq!(review["report"]["artwork"], 0);
    assert_eq!(studio.get("/state").json(), before);

    let (cached_source, expected) = support::idml::native_cached_raster_story_fixture();
    let cached_download = post(
        "/export-indd-rendition?graphic=22",
        &cached_source,
        "Graphics.indt",
    );
    cached_download.assert_status(200);
    assert_eq!(cached_download.body, expected);
    post(
        "/export-indd-rendition?graphic=28",
        &cached_source,
        "Graphics.indt",
    )
    .assert_status(422);
    post(
        "/export-indd-rendition?graphic=22&graphic=28",
        &cached_source,
        "Graphics.indt",
    )
    .assert_status(400);
    assert_eq!(studio.get("/state").json(), before);

    let native_story = support::idml::native_story_fixture();
    let native_review = post("/inspect-indd-stories", &native_story, "Story.indt");
    native_review.assert_status(200);
    assert_eq!(native_review.json()["report"]["stories"], 1);
    assert_eq!(
        native_review.json()["native_provenance"]["stories"][0]["source_uid"],
        4
    );
    post("/import-indd-stories", &native_story, "Story.indt").assert_status(400);
    assert_eq!(studio.get("/state").json(), before);
    post(
        "/import-indd-stories?allow_loss=true",
        &native_story,
        "Story.indt",
    )
    .assert_status(201);
    assert_eq!(studio.get("/state").json(), before);

    let idml = support::idml::paragraph_fixture(false);
    let info = post("/inspect-idml", &idml, "Tide.indd").json();
    assert_eq!(info["report"]["styled_paragraphs"], 2);
    post("/place-idml?revision=0", &idml, "Tide.indd").assert_status(200);
    let edit = json!({"op":"story","edit":{"action":"set_paragraph_style","id":"idml-story-1","paragraph":2,"style":null}});
    studio
        .post("/apply", json!({"revision":0,"changes":[edit]}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":1,"changes":[edit]}))
        .assert_status(200);
    let output = studio.get("/export.idml?revision=2");
    output.assert_status(200);
    assert_eq!(
        post("/inspect-idml", &output.body, "Edited.idml").json()["report"]["styled_paragraphs"],
        1
    );
}

#[test]
fn studio_sbs_preview_and_edit_are_revision_guarded() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let mut donor = liris::Document::new(64, 32).unwrap();
    donor.edit(&[json!({"op":"edit_material","edit":{"action":"new","preset":"sbs","name":"Original glaze","seed":42}})]).unwrap();
    let bytes = donor.material_sbs(false).unwrap();
    let studio = workspace.serve(&["main.json", "--port", "0"]);
    let upload = |path: &str| {
        studio.raw(
        &format!("POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/xml\r\nContent-Length: {1}\r\n\r\n",studio.authority,bytes.len()),
        &bytes,
    )
    };
    upload("/preview-material.sbs").assert_status(400);
    upload("/preview-material.sbs?revision=1").assert_status(409);
    let checked = upload("/preview-material.sbs?revision=0");
    checked.assert_status(200);
    assert_eq!(checked.json()["nodes"], 4);
    assert!(studio.get("/state").json().get("material_graph").is_none());
    upload("/import-material.sbs?revision=0").assert_status(200);
    upload("/import-material.sbs?revision=0").assert_status(409);
    upload("/import-material.sbs?revision=1").assert_status(422);
    studio
        .get("/material-sbs.json?revision=1")
        .assert_status(200);
    studio.get("/material.sbs?revision=0").assert_status(409);
    let exchange = studio.get("/material.sbs?revision=1");
    exchange.assert_status(200);
    assert!(
        exchange
            .headers
            .to_ascii_lowercase()
            .contains("content-type: application/xml")
    );
    assert_eq!(
        liris::MaterialSbsImport::read(&exchange.body)
            .unwrap()
            .report()["seed"],
        42
    );
    assert_eq!(studio.get("/state").json()["revision"], 1);
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert!(studio.get("/state").json().get("material_graph").is_none());
}

#[test]
fn studio_canvas_publication_wrap_recomposes_the_guarded_story_overlay() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"publication","edit":{
                "action":"start","width_mm":100,"height_mm":120
            }}]}),
        )
        .assert_status(200);
    let board = studio.get("/state").json()["publication"]["pages"][0]["board"].clone();
    let x = board["x"].as_f64().unwrap();
    let y = board["y"].as_f64().unwrap();
    let story = "The ferry arrives after sunset. Shore lights line the headland.";
    studio.post("/apply", json!({"revision":1,"changes":[
        {"op":"create","id":"lantern","kind":"rectangle","x":x+25.0,"y":y+25.0,"width":275,"height":200,"fill":"#d85b33"},
        {"op":"story","edit":{"action":"add_story","id":"log","name":"Night log","text":story}},
        {"op":"story","edit":{"action":"add_frame","id":"opening","name":"Opening","page":"page-1","story":"log",
            "rect":{"x_mm":12,"y_mm":12,"width_mm":60,"height_mm":28}}},
    ]})).assert_status(200);
    let overlay = |revision: u64| {
        studio.get(&format!(
            "/publication-story.svg?revision={revision}&board=page-1"
        ))
    };
    assert!(
        String::from_utf8(overlay(2).body)
            .unwrap()
            .contains("publication-story-line")
    );
    let changes = json!([{"op":"publication","edit":{"action":"set_text_wrap","id":"lantern","rule":{"mode":"jump","offsets_mm":[2,2,2,2]}}}]);
    studio
        .post("/apply", json!({"revision":1,"changes":changes}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":2,"changes":changes}))
        .assert_status(200);
    let blocked = studio.get("/state").json();
    assert_eq!(
        blocked["publication"]["story"]["stories"][0]["overset"]["text"],
        story
    );
    assert!(
        blocked["publication"]["story"]["frames"][0]["blocked_rows"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_eq!(
        blocked["publication"]["text_wrap"]["lantern"]["mode"],
        "jump"
    );
    assert_eq!(
        blocked["publication"]["pages"][0]["artwork"],
        json!(["lantern"])
    );
    overlay(2).assert_status(409);
    let wrapped = overlay(3);
    wrapped.assert_status(200);
    assert!(
        !String::from_utf8(wrapped.body)
            .unwrap()
            .contains("publication-story-line")
    );
    let page = studio.get("/publication-page.png?revision=3&board=page-1");
    page.assert_status(200);
    let page = resvg::tiny_skia::Pixmap::decode_png(&page.body).unwrap();
    let artwork = page.pixel(28, 28).unwrap();
    assert_eq!(
        [
            artwork.red(),
            artwork.green(),
            artwork.blue(),
            artwork.alpha()
        ],
        [216, 91, 51, 255]
    );
    studio
        .get("/publication-proof.pdf?revision=3&scale=1")
        .assert_status(422);
    studio
        .get("/publication-proof.pdf?revision=3&scale=1&allow_overset=true")
        .assert_status(200);
    studio.get("/export.idml?revision=3").assert_status(422);
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[{"op":"move","id":"lantern","x":x+25.0,"y":y+320.0}]}),
        )
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["publication"]["story"]["stories"][0]["overset"]["characters"],
        0
    );
    assert!(
        String::from_utf8(overlay(4).body)
            .unwrap()
            .contains("publication-story-line")
    );
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["publication"]["story"]["stories"][0]["overset"]["text"],
        story
    );
}

#[test]
fn studio_photo_depth_has_revision_guarded_reads_edits_and_exports() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--port", "0"]);
    let mut hdr = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 2\n".to_vec();
    hdr.extend([128, 64, 32, 132, 128, 32, 16, 128]);
    let imported = studio.raw(
        &format!("POST /import-depth-photo HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/octet-stream\r\nContent-Length: {1}\r\nX-Liris-Filename: Highlight.hdr\r\n\r\n", studio.authority, hdr.len()),
        &hdr,
    );
    assert_eq!(imported.status, 201, "{}", imported.json());
    let info = imported.json();
    let base = info["url"].as_str().unwrap();
    let first = studio.get(&format!("{base}state")).json();
    let revision = first["revision"].as_u64().unwrap();
    let guarded = format!("revision={revision}");
    assert_eq!(studio.get(&format!("{base}photo-depth.json")).status, 400);
    let current = studio
        .get(&format!("{base}photo-depth.json?{guarded}"))
        .json();
    assert_eq!(current["linear_range"][1], 8.0);
    let report = studio.get(&format!("{base}depth-export.json?{guarded}&format=png"));
    assert_eq!(report.json()["requires_allow_loss"], true);
    let denied = studio.get(&format!("{base}depth-image?{guarded}&format=png"));
    assert!(denied.status >= 400);
    let save = studio.post(&format!("{base}apply"), json!({
        "revision":revision,"changes":[{"op":"edit_depth_photo","edit":{"action":"adjust","exposure":-1,"crop":[0,0,1,1]}}]
    }));
    assert_eq!(save.status, 200, "{}", save.json());
    assert_eq!(
        studio
            .get(&format!("{base}depth-image?{guarded}&format=tiff&depth=32"))
            .status,
        409
    );
    let artifact = studio.get(&format!(
        "{base}depth-image?revision={}&format=tiff&depth=32",
        revision + 1
    ));
    assert_eq!(artifact.status, 200);
    assert!(artifact.headers.contains("image/tiff"));
    let read_back = liris::Document::inspect_depth_source(&artifact.body, None).unwrap();
    assert_eq!(read_back["linear_range"][1], 4.0);
    assert_eq!(read_back["width"], 1);
    assert_eq!(
        studio.get(&format!("{base}state")).json()["revision"],
        revision + 1
    );
    assert_eq!(
        studio
            .post(&format!("{base}undo"), json!({"revision":revision+1}))
            .status,
        200
    );
    let restored = studio
        .get(&format!("{base}photo-depth.json?revision={}", revision + 2))
        .json();
    assert_eq!(restored["linear_range"][1], 8.0);
    assert_eq!(restored["crop"], json!([0, 0, 2, 1]));
}

#[test]
fn studio_sculpt_stencil_edits_share_guarded_file_and_history() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.get("/stencil.js").assert_status(200);
    studio.get("/stencil?revision=0").assert_status(422);
    let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50.8mm" height="25.4mm" viewBox="0 0 48 24">
       <path fill-rule="evenodd" d="M2 2H24V22H2Z M8 8H16V16H8Z"/></svg>"#;
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"import_stencil","svg":source}
            ]}),
        )
        .assert_status(200);
    studio.get("/stencil?revision=0").assert_status(409);
    studio.get("/stencil.svg").assert_status(400);
    let before = studio.get("/stencil?revision=1").json();
    assert_eq!(before["contour_count"], 2);
    let action = json!({"op":"edit_stencil","edit":{
        "kind":"move_contour","id":"contour-2","dx":1.0,"dy":1.0
    }});
    studio
        .post("/apply", json!({"revision":0,"changes":[action]}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":1,"changes":[action]}))
        .assert_status(200);
    let after = studio.get("/stencil?revision=2").json();
    assert_ne!(before["shapes"], after["shapes"]);
    let svg = studio.get("/stencil.svg?revision=2");
    svg.assert_status(200);
    assert!(svg.headers.contains("filename=\"main-stencil.svg\""));
    assert!(svg.text().contains("fill-rule=\"evenodd\""));
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/stencil?revision=3").json()["shapes"],
        before["shapes"]
    );
    studio
        .post("/redo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(
        studio.get("/stencil?revision=4").json()["shapes"],
        after["shapes"]
    );
}

#[test]
fn studio_sculpt_stencil_production_guards_sheet_preview_and_exchange() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.get("/stencil-production.js").assert_status(200);
    let source = r#"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="52mm" viewBox="0 0 80 52">
        <path fill-rule="evenodd" d="M5 6H52V39H5Z M15 14H30V28H15Z"/></svg>"#;
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_stencil","svg":source}]}),
        )
        .assert_status(200);
    let action = json!({"op":"edit_stencil","edit":{"kind":"set_production","production":{
        "kerf":0.8,"tiles":{"width":36,"height":30,"overlap":5},"registration":true
    }}});
    studio
        .post("/apply", json!({"revision":0,"changes":[action]}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":1,"changes":[action]}))
        .assert_status(200);
    studio
        .get("/stencil-production?revision=1&sheet=1")
        .assert_status(409);
    studio.get("/stencil-production?sheet=1").assert_status(400);
    studio
        .get("/stencil-production?revision=2&sheet=0")
        .assert_status(400);
    studio.get("/stencil-dry-run?revision=2").assert_status(400);
    for path in [
        "/stencil-sheet.svg",
        "/stencil-sheet.dxf",
        "/stencil-dry-run",
    ] {
        studio
            .get(&format!("{path}?revision=1&sheet=1"))
            .assert_status(409);
    }
    let plan = studio.get("/stencil-production?revision=2&sheet=2").json();
    assert_eq!(plan["selected"]["origin"], json!([31.0, 0.0]));
    assert_eq!(plan["selected"]["registration_marks"], 3);
    let dry = studio.get("/stencil-dry-run?revision=2&sheet=2").json();
    assert_eq!(dry["paths"][0]["cut"], plan["selected"]["cut"][0]);
    let svg = studio.get("/stencil-sheet.svg?revision=2&sheet=2");
    svg.assert_status(200);
    assert!(svg.headers.contains("filename=\"main-sheet-2.svg\""));
    let dxf = studio.get("/stencil-sheet.dxf?revision=2&sheet=2");
    dxf.assert_status(200);
    assert!(dxf.text().contains("$INSUNITS\n70\n4"));
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/stencil-production?revision=3").json()["sheets"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    studio
        .post("/redo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(
        studio.get("/stencil-production?revision=4&sheet=2").json()["selected"],
        plan["selected"]
    );
}

#[test]
fn studio_canvas_table_only_overflow_guards_the_print_proof() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"publication","edit":{"action":"start","width_mm":100,"height_mm":120}},
        {"op":"story","edit":{"action":"add_story","id":"empty","name":"Only table"}},
        {"op":"story","edit":{"action":"add_frame","id":"first","name":"Table frame","page":"page-1","story":"empty",
            "rect":{"x_mm":10,"y_mm":10,"width_mm":80,"height_mm":22}}},
        {"op":"story","edit":{"action":"table","edit":{"action":"add","id":"grid","story":"empty","name":"Piers","rows":5,"columns":2,
            "header_rows":1,"width_mm":74}}},
    ]})).assert_status(200);
    let first = studio.get("/state").json();
    let placed = &first["publication"]["story"];
    assert_eq!(placed["stories"][0]["text"], "");
    assert_eq!(placed["overset"]["characters"], 0);
    assert_eq!(placed["overset"]["table_rows"], 3);
    assert_eq!(placed["tables"][0]["flow"]["segments"][0]["last_row"], 2);
    studio
        .get("/publication-proof.pdf?revision=1&scale=1")
        .assert_status(422);
    studio
        .get("/publication-proof.pdf?revision=1&scale=1&allow_overset=true")
        .assert_status(200);
    let info = studio.get("/idml-info?revision=1");
    info.assert_status(200);
    assert_eq!(info.json()["report"]["tables"], 1);
    studio.get("/idml-info?revision=0").assert_status(409);
    let cells = json!([{"op":"story","edit":{"action":"table","edit":{"action":"set_cells","id":"grid","cells":[{"row":1,"column":1,"text":"Harbor","fill":"#ab482e"}]}}}]);
    studio
        .post("/apply", json!({"revision":0,"changes":cells}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":1,"changes":cells}))
        .assert_status(200);
    let overlay = studio.get("/publication-story.svg?board=page-1&revision=2");
    overlay.assert_status(200);
    let svg = String::from_utf8(overlay.body).unwrap();
    assert!(svg.contains("publication-table-cell") && svg.contains("#ab482e"));
    studio
        .get("/publication-story.svg?board=page-1&revision=1")
        .assert_status(409);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["publication"]["story"]["tables"][0]["rows"][0]["cells"][0]["text"],
        ""
    );
}

#[test]
fn beats_two_studio_upload_and_batch_share_revision_and_instrument_state() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let asset = support::pulse_wav(1, 48_000);
    let upload = |revision, playback| {
        studio.raw(
        &format!(
            "POST /beat-sample?revision={revision}&voice=keys&name=Pulse&root_key=60&playback={playback} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/octet-stream\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, asset.len()
        ),
        &asset,
    )
    };
    assert!(upload(0, "invalid").status >= 400);
    let fresh = upload(0, "gate");
    assert_eq!(fresh.status, 200, "{}", fresh.json());
    assert_eq!(fresh.json()["revision"], 1);
    assert_eq!(upload(0, "gate").status, 409);
    let changed = studio.post("/apply", json!({"revision":1,"changes":[
        {"op":"set_tempo_map","points":[{"tick":96,"bpm":60}]},
        {"op":"set_beat_sample_controls","voice":"keys","options":{"name":"Pulse","root_key":61,"playback":"one-shot"}},
        {"op":"add_pattern","id":"p"},
        {"op":"add_note","pattern":"p","id":"note","start":96,"length":24,"voice":"keys","key":61}
    ]}));
    assert_eq!(changed.status, 200, "{}", changed.json());
    let state = studio.get("/state").json();
    assert_eq!(
        state["audio"]["beat_clock"]["sections"][1]["frame"],
        24_000.0
    );
    assert_eq!(
        state["audio"]["sequence"]["instruments"]["keys"]["source"]["root_key"],
        61
    );
    assert_eq!(studio.get("/bounce.wav?revision=1").status, 409);
    let mix = studio.get("/bounce.wav?revision=2&bit_depth=32f&start=23999&end=24012");
    assert_eq!(mix.status, 200);
    assert_eq!(&mix.body[..4], b"RIFF");
    assert_eq!(studio.post("/undo", json!({"revision":2})).status, 200);
    let restored = studio.get("/state").json();
    assert!(restored["audio"]["sequence"]["tempo_points"].is_null());
    assert_eq!(
        restored["audio"]["sequence"]["instruments"]["keys"]["source"]["root_key"],
        60
    );
}

#[test]
fn studio_saves_controls_for_a_zoned_primary_sample() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    for (file, channels, rate, keys) in [
        ("primary.wav", 1, 48_000, "36:47"),
        ("middle.wav", 2, 48_000, "48:59"),
        ("upper.wav", 1, 44_100, "60:71"),
    ] {
        fs::write(workspace.0.join(file), support::pulse_wav(channels, rate)).unwrap();
        let output = workspace
            .liris()
            .args([
                "audio",
                "set-beat-sample",
                "main.json",
                "keys",
                file,
                "--keys",
                keys,
                "--velocities",
                "0.25:1",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let studio = workspace.serve(&["main.json"]);
    let state = studio.get("/state").json();
    let revision = state["revision"].as_u64().unwrap();
    let instrument = |state: Value| state["audio"]["sequence"]["instruments"]["keys"].clone();
    let before = instrument(state);
    assert_eq!(before["source"]["keys"], json!([36, 47]));
    assert_eq!(before["source"]["velocities"], json!([0.25, 1.0]));
    assert_eq!(before["zones"].as_array().unwrap().len(), 2);

    // Submit the same controls as the Studio form, including its stored ranges.
    let mut expected = before.clone();
    expected["source"]["name"] = json!("Renamed sample");
    expected["source"]["root_key"] = json!(42);
    expected["source"]["playback"] = json!("gate");
    let mut options = expected["source"].clone();
    for field in ["asset", "sample_rate", "frames"] {
        options.as_object_mut().unwrap().remove(field);
    }
    let save = |revision, options| {
        studio.post("/apply", json!({
        "revision":revision,"changes":[{"op":"set_beat_sample_controls","voice":"keys","options":options}]
    }))
    };
    let mut changed_range = options.clone();
    changed_range["keys"] = json!([36, 48]);
    save(revision, changed_range).assert_status(422);
    save(revision, options.clone()).assert_status(200);
    assert_eq!(instrument(studio.get("/state").json()), expected);

    options["name"] = json!("Controls without ranges");
    for field in ["keys", "velocities"] {
        options.as_object_mut().unwrap().remove(field);
    }
    expected["source"]["name"] = options["name"].clone();
    save(revision + 1, options).assert_status(200);
    assert_eq!(instrument(studio.get("/state").json()), expected);
}

#[path = "support/pdf.rs"]
mod pdf_fixture;

#[test]
fn studio_docs_pdf_guards_search_geometry_annotations_and_download() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.get("/pdf-editor.js").assert_status(200);
    let data = STANDARD.encode(pdf_fixture::two_pages());
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_pdf","data":data}]}),
        )
        .assert_status(200);
    let read = studio.get("/pdf-pages?revision=1&page=page-4").json();
    assert_eq!(read["selected"]["text"], "Glacier field notes");
    assert!(studio.get("/state").json().get("pdf_assets").is_none());
    let search = studio
        .get("/pdf-search?revision=1&query=Glacier+field")
        .json();
    assert_eq!(search["hits"][0]["page"], "page-4");
    let bounds = search["hits"][0]["bounds"].clone();
    let svg = studio.get("/pdf-page.svg?revision=1&page=page-4");
    svg.assert_status(200);
    assert!(svg.text().contains("viewBox=\"0 0 612 792\""));
    let source = workspace
        .liris()
        .args([
            "docs",
            "preview-pdf-page",
            "main.json",
            "-",
            "--page",
            "page-4",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(source.status.success());
    assert_eq!(svg.body, source.stdout);
    let annotation = json!({"op":"edit_pdf","edit":{"kind":"set_annotation","id":"glacier",
        "page":"page-4","annotation":"highlight","bounds":bounds,"text":"Verify"}});
    studio
        .post("/apply", json!({"revision":0,"changes":[annotation]}))
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[annotation,
                {"op":"edit_pdf","edit":{"kind":"rotate_page","page":"page-4","degrees":90}},
                {"op":"edit_pdf","edit":{"kind":"move_page","page":"page-4","to":2}}
            ]}),
        )
        .assert_status(200);
    studio
        .get("/pdf-search?revision=1&query=glacier")
        .assert_status(409);
    studio.get("/pdf-export.pdf").assert_status(400);
    let read = studio.get("/pdf-pages?revision=2&page=page-4").json();
    assert_eq!(read["selected"]["annotations"][0]["bounds"], bounds);
    assert_ne!(read["selected"]["annotations"][0]["display_bounds"], bounds);
    assert_eq!(read["selected"]["position"], 2);
    let exported = studio.get("/pdf-export.pdf?revision=2");
    exported.assert_status(200);
    let cli = workspace
        .liris()
        .args(["docs", "export-pdf", "main.json", "-", "--if-revision", "2"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(exported.body, cli.stdout);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    let read = studio.get("/pdf-pages?revision=3&page=page-4").json();
    assert_eq!(read["selected"]["annotations"], json!([]));
    assert_eq!(read["selected"]["position"], 1);
}

#[test]
fn studio_canvas_components_share_atomic_variant_and_local_override_edits() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let component = |edit| json!({"op":"component","edit":edit});
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"sun","kind":"rectangle","x":1,"y":1,"width":10,"height":8,"fill":"#286372"},
        {"op":"create","id":"moon","kind":"rectangle","x":1,"y":12,"width":10,"height":8,"fill":"#5c6389"},
        component(json!({"action":"create","id":"signal","root":"sun","name":"Signal","variant":"day"})),
        component(json!({"action":"add_variant","id":"signal","variant":"night","root":"moon","name":"Night"})),
        component(json!({"action":"place","id":"signal-a","component":"signal","x":30,"y":3})),
        component(json!({"action":"place","id":"signal-b","component":"signal","x":44,"y":3})),
    ]})).assert_status(200);
    let shown = studio.get("/state").json();
    let role = shown["components"]["instances"][0]["roles"][0].clone();
    assert_eq!(role["role"], "sun");
    let node = role["node"].as_str().unwrap();
    let wrapped = component(
        json!({"action":"set_override","id":"signal-a","role":"sun","fields":{"fill":"#7f281a"}}),
    );
    studio
        .post("/apply", json!({"revision":0,"changes":[wrapped]}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":1,"changes":[wrapped]}))
        .assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[
                component(json!({"action":"set_instance","id":"signal-a","variant":"night"})),
                {"op":"set","id":"sun","fill":"#e39b64"},
            ]}),
        )
        .assert_status(200);
    let switched = studio.get("/state").json();
    let a = &switched["components"]["instances"][0];
    let b = &switched["components"]["instances"][1];
    assert_eq!(a["roles"][0]["node"], node);
    assert_eq!(a["roles"][0]["source_values"]["fill"], "#5c6389");
    assert_eq!(a["roles"][0]["effective_values"]["fill"], "#7f281a");
    assert_eq!(b["roles"][0]["effective_values"]["fill"], "#e39b64");
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[{"op":"set","id":node,"visible":false}]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json()["revision"], 3);
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[component(json!({"action":"detach","id":"signal-a"}))]}),
        )
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["components"]["instances"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    let restored = studio.get("/state").json();
    assert_eq!(restored["components"]["instances"][0], *a);
}

#[test]
fn studio_docs_pdf_form_values_are_typed_and_revision_guarded() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let data = STANDARD.encode(pdf_fixture::classic_form());
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_pdf","data":data}]}),
        )
        .assert_status(200);
    let one = studio.get("/pdf-form?revision=1&page=page-3").json();
    assert_eq!(one["fields"][0]["value"], "Alpine team");
    assert_eq!(one["fields"][1]["read_only"], true);
    let edit = json!({"op":"edit_pdf","edit":{"kind":"set_field","id":"field-7","value":"New winter team"}});
    studio
        .post("/apply", json!({"revision":0,"changes":[edit]}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":1,"changes":[edit]}))
        .assert_status(200);
    studio
        .get("/pdf-form?revision=1&page=page-5")
        .assert_status(409);
    let two = studio.get("/pdf-form?revision=2&page=page-5").json();
    assert_eq!(two["fields"][0]["value"], "New winter team");
    assert_eq!(
        two["fields"][1]["widgets"][0]["display_bounds"],
        json!([68.0, 50.0, 88.0, 70.0])
    );
    let exported = studio.get("/pdf-export.pdf?revision=2");
    exported.assert_status(200);
    let cli = workspace
        .liris()
        .args(["docs", "export-pdf", "main.json", "-", "--if-revision", "2"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(exported.body, cli.stdout);
}

#[test]
fn studio_docs_pdf_credentials_are_scoped_and_omitted_from_errors() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let source = STANDARD.encode(pdf_fixture::two_pages());
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_pdf","data":source}]}),
        )
        .assert_status(200);
    let status = studio.get("/pdf-security-status").json();
    assert_eq!(status["offline"], true);
    assert_eq!(status["passwords"]["encryption"], "AES-256");
    assert_eq!(status["signatures"]["certificate_trust"], "not_assessed");
    for (route, payload) in [
        (
            "/pdf-protect",
            json!({"revision":0,"password":"sample-only-canary"}),
        ),
        (
            "/pdf-unlock",
            json!({"revision":0,"password":"sample-only-canary","data":source,"replace":true}),
        ),
        (
            "/pdf-sign",
            json!({"revision":0,"password":"sample-only-canary","identity":"AA=="}),
        ),
    ] {
        let response = studio.post(route, payload.clone());
        response.assert_status(409);
        assert!(!response.text().contains("sample-only-canary"));
        let mut invalid = payload;
        invalid["sample-only-canary"] = json!("file.pdf");
        let response = studio.post(route, invalid);
        response.assert_status(400);
        assert!(!response.text().contains("sample-only-canary"));
    }
    let state = studio.get("/state");
    assert!(!state.text().contains("sample-only-canary"));
    assert_eq!(state.json()["revision"], 1);
}

#[test]
fn studio_docs_pdf_ocr_requires_a_current_revision_and_has_no_path_option() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let data = STANDARD.encode(pdf_fixture::two_pages());
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_pdf","data":data}]}),
        )
        .assert_status(200);
    let status = studio.get("/pdf-ocr-status").json();
    assert_eq!(status["offline"], true);
    assert!(status["languages"].is_array());
    studio
        .get("/pdf-ocr-status?engine=local")
        .assert_status(400);
    let current = studio.get("/pdf-ocr?page=page-4&revision=1").json();
    assert_eq!(current["recognized"], false);
    assert_eq!(current["words"], json!([]));
    studio
        .get("/pdf-ocr?page=page-4&revision=0")
        .assert_status(409);
    studio.get("/pdf-ocr?revision=1").assert_status(400);
    studio
        .post(
            "/pdf-recognize",
            json!({"revision":0,"page":"page-4","language":"eng"}),
        )
        .assert_status(409);
    studio
        .post(
            "/pdf-recognize",
            json!({"revision":1,"page":"page-4","language":"eng","path":"scan.pdf"}),
        )
        .assert_status(400);
    let reply = studio.post(
        "/pdf-recognize",
        json!({"revision":1,"page":"page-4","language":"eng"}),
    );
    reply.assert_status(422);
    assert!(reply.text().contains("already contains searchable text"));
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_docs_pdf_redaction_requires_revision_and_exports_fresh_page_images() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let data = STANDARD.encode(pdf_fixture::two_pages());
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_pdf","data":data}]}),
        )
        .assert_status(200);
    studio
        .get("/pdf-redacted.pdf?revision=1&dpi=72")
        .assert_status(422);
    let region = json!({"op":"edit_pdf","edit":{"kind":"set_redaction","id":"test","page":"page-4","bounds":[50,160,200,186]}});
    studio
        .post("/apply", json!({"revision":1,"changes":[region]}))
        .assert_status(200);
    studio
        .get("/pdf-redacted.pdf?revision=1&dpi=72")
        .assert_status(409);
    studio.get("/pdf-export.pdf?revision=2").assert_status(422);
    studio
        .get("/pdf-export.pdf?revision=2&allow_unredacted=false")
        .assert_status(422);
    studio
        .get("/pdf-export.pdf?revision=2&allow_unredacted=1")
        .assert_status(400);
    studio
        .get("/pdf-pages?revision=2&allow_unredacted=true")
        .assert_status(400);
    let ordinary = studio.get("/pdf-export.pdf?revision=2&allow_unredacted=true");
    ordinary.assert_status(200);
    assert!(
        ordinary
            .headers
            .contains("filename=\"main-unredacted.pdf\"")
    );
    assert!(String::from_utf8_lossy(&ordinary.body).contains("Glacier field notes"));
    let review = studio.get("/pdf-redaction-review?revision=2&dpi=72").json();
    assert_eq!(review["ready"], true);
    assert_eq!(review["pages_losing_text_search"], 2);
    let pdf = studio.get("/pdf-redacted.pdf?revision=2&dpi=72");
    pdf.assert_status(200);
    assert!(pdf.headers.contains("filename=\"main-redacted.pdf\""));
    let raw = String::from_utf8_lossy(&pdf.body);
    assert!(!raw.contains("Glacier field notes"));
    assert!(!raw.contains("/Font"));
    let same = workspace
        .liris()
        .args([
            "docs",
            "export-redacted-pdf",
            "main.json",
            "-",
            "--dpi",
            "72",
            "--if-revision",
            "2",
        ])
        .output()
        .unwrap();
    assert!(same.status.success());
    assert_eq!(pdf.body, same.stdout);
    assert_eq!(
        studio.get("/pdf-search?revision=2&query=Glacier").json()["hits"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn studio_canvas_penpot_preflight_guards_losses_conflicts_and_snapshot_placement() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    workspace.draw(&["new", "source.json", "--width", "240", "--height", "160"]);
    workspace.draw(&["apply","source.json",r##"[
        {"op":"create","id":"tile","kind":"rectangle","x":12,"y":12,"width":42,"height":26,"fill":"#287e9b"},
        {"op":"component","edit":{"action":"create","id":"ticket","root":"tile","name":"Ticket","variant":"default"}}
    ]"##]);
    let archive = workspace
        .liris()
        .args(["canvas", "export-penpot", "source.json", "-"])
        .output()
        .unwrap();
    assert!(
        archive.status.success(),
        "{}",
        String::from_utf8_lossy(&archive.stderr)
    );
    let studio = workspace.serve(&["main.json"]);
    let upload = |path: &str, body: &[u8]| {
        studio.raw(
        &format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/vnd.penpot\r\nX-Liris-Filename: Ticket.penpot\r\nContent-Length: {1}\r\n\r\n",
            studio.authority,body.len()
        ), body,
    )
    };
    assert_eq!(studio.get("/penpot.js").status, 200);
    let input = upload("/inspect-penpot", &archive.stdout);
    input.assert_status(200);
    assert_eq!(input.json()["report"]["components"], 1);
    let preflight = upload(
        "/inspect-penpot-place?revision=0&library_only=true",
        &archive.stdout,
    );
    preflight.assert_status(200);
    assert_eq!(preflight.json()["collisions"], json!([]));
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"native","kind":"ellipse","x":0,"y":0,"width":12,"height":10,"fill":"#ad5588"}
    ]})).assert_status(200);
    upload(
        "/place-penpot?revision=0&library_only=true",
        &archive.stdout,
    )
    .assert_status(409);
    upload("/place-penpot?library_only=true", &archive.stdout).assert_status(400);
    upload(
        "/place-penpot?revision=1&library_only=true",
        &archive.stdout,
    )
    .assert_status(200);
    let placed = studio.get("/state").json();
    assert_eq!(placed["revision"], 2);
    assert_eq!(
        placed["components"]["definitions"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    let collision = upload(
        "/inspect-penpot-place?revision=2&library_only=true",
        &archive.stdout,
    )
    .json();
    assert!(
        collision["collisions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item == "Component name \"Ticket\"")
    );
    upload(
        "/place-penpot?revision=2&library_only=true",
        &archive.stdout,
    )
    .assert_status(422);
    studio.get("/penpot-info?revision=1").assert_status(409);
    let report = studio.get("/penpot-info?revision=2").json();
    assert_eq!(report["report"]["components"], 1);
    let download = studio.get("/export.penpot?revision=2");
    download.assert_status(200);
    assert!(
        download
            .headers
            .to_ascii_lowercase()
            .contains("content-type: application/vnd.penpot")
    );
    assert!(download.body.starts_with(b"PK\x03\x04"));
    let reopened = upload("/import-penpot", &download.body);
    reopened.assert_status(201);
    let url = reopened.json()["project"]["url"]
        .as_str()
        .unwrap()
        .to_owned();
    let opened = studio.get(&format!("{url}state")).json();
    assert_eq!(
        opened["components"]["definitions"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert!(studio.get("/state").json().get("components").is_none());

    let mut invalid = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    invalid
        .start_file("../manifest.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    invalid.write_all(b"{}").unwrap();
    let invalid = invalid.finish().unwrap().into_inner();
    upload("/inspect-penpot", &invalid).assert_status(422);
}

#[test]
fn aaf_studio_places_selected_audio_on_active_video_with_revision_guards() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    workspace.draw(&[
        "apply",
        "main.json",
        r#"[{"op":"set_timeline","fps":24,"frames":48}]"#,
    ]);
    let studio = workspace.serve(&["main.json"]);
    let file = support::aaf::file(support::aaf::Case {
        nested_second: true,
        ..Default::default()
    });
    let binary = |route: &str, bytes: &[u8]| {
        studio.raw(&format!(
        "POST {route} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/octet-stream\r\nContent-Length: {1}\r\n\r\n",
        studio.authority, bytes.len()),bytes)
    };
    let plan = binary("/read-aaf", &file);
    assert_eq!(plan.status, 200, "{}", plan.json());
    let info = plan.json();
    let id = info["tracks"][0]["clips"][0]["source"].as_str().unwrap();
    assert!(info["tracks"][1]["unsupported"].is_string());
    let media = support::aaf::mono_wav();
    let envelope = |ids: Vec<u32>| {
        let header = serde_json::to_vec(&json!({
            "options":{"destination":"video","tracks":ids,"prefix":"aaf","offset":1},
            "aaf_bytes":file.len(),"media":[{"id":id,"bytes":media.len()}]
        }))
        .unwrap();
        let mut bytes = (header.len() as u32).to_le_bytes().to_vec();
        bytes.extend(header);
        bytes.extend(&file);
        bytes.extend(&media);
        bytes
    };
    assert_eq!(studio.get("/state").json()["revision"], 1);
    let bump = studio.post(
        "/apply",
        json!({"revision":1,"changes":[{"op":"set_timeline","fps":24,"frames":50}]}),
    );
    assert_eq!(bump.status, 200, "{}", bump.json());
    let attempted = binary("/place-aaf?revision=1", &envelope(vec![7]));
    assert_eq!(attempted.status, 409, "{}", attempted.json());
    assert_eq!(studio.get("/state").json()["revision"], 2);
    let blocked = binary("/place-aaf?revision=2", &envelope(vec![7, 8]));
    assert!(blocked.status >= 400);
    assert_eq!(studio.get("/state").json()["revision"], 2);
    let committed = binary("/place-aaf?revision=2", &envelope(vec![7]));
    assert_eq!(committed.status, 200, "{}", committed.json());
    let saved = studio.get("/state").json();
    assert_eq!(saved["audio"]["clips"][0]["start"], 2240);
    assert_eq!(saved["audio"]["clips"][0]["offset"], 1250);
    assert_eq!(saved["timeline"]["frames"], 50);
    assert_eq!(saved["tracks"]["audio"][0]["name"], "Rain");
    assert_eq!(studio.post("/undo", json!({"revision":3})).status, 200);
    assert!(studio.get("/state").json()["audio"].is_null());
}

#[test]
fn studio_docs_report_shares_pagination_guards_and_history() {
    let workspace = Workspace::new();
    assert!(
        workspace
            .liris()
            .args(["docs", "new", "main.json"])
            .status()
            .unwrap()
            .success()
    );
    let studio = workspace.serve(&["main.json"]);
    studio.get("/docs-report.js").assert_status(200);
    studio.get("/report?revision=0").assert_status(422);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_paragraph","id":"opening","text":"North Cirque study"},
        {"op":"add_paragraph","id":"method","text":"Traverse","after":"opening"},
        {"op":"edit_report","edit":{"kind":"set-paper","paper":{"width":360,"height":300,"margin":30}}},
        {"op":"edit_report","edit":{"kind":"set-section","id":"methods","section":{"start":"method","header":"Methods","start_number":7}}},
        {"op":"edit_report","edit":{"kind":"set-reference","id":"where","reference":{"paragraph":"opening","target":"method","format":"page","prefix":" See page ","suffix":"."}}},
    ]})).assert_status(200);
    assert_eq!(
        studio.get("/state").json()["docs"]["report"]["sections"]["methods"]["header"],
        "Methods"
    );
    let read = studio.get("/report?revision=1&page=1").json();
    assert_eq!(read["references"]["where"]["text"], " See page 7.");
    assert_eq!(read["references"]["where"]["physical"], 2);
    let preview = studio.get("/report-page.svg?revision=1&page=2");
    preview.assert_status(200);
    assert!(String::from_utf8(preview.body).unwrap().contains("Methods"));
    studio.get("/report-page.svg?revision=1").assert_status(400);
    studio
        .get("/report.pdf?revision=1&page=1")
        .assert_status(400);
    studio.get("/report?revision=0").assert_status(409);
    let output = workspace
        .liris()
        .args([
            "docs",
            "export-report",
            "main.json",
            "-",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(studio.get("/report.pdf?revision=1").body, output.stdout);
    studio.post("/apply",json!({"revision":1,"changes":[
        {"op":"edit_report","edit":{"kind":"set-section","id":"methods","section":{"start":"method","header":"Changed","start_number":9}}}
    ]})).assert_status(200);
    studio.get("/report.pdf?revision=1").assert_status(409);
    assert_eq!(
        studio.get("/report?revision=2").json()["references"]["where"]["text"],
        " See page 9."
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/report?revision=3").json()["references"]["where"]["text"],
        " See page 7."
    );
}

#[test]
fn studio_live_compound_uses_shared_member_edit_guards_and_undo() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    assert_eq!(studio.get("/compounds.js").status, 200);
    let compound = |edit| json!({"op":"compound","edit":edit});
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"base","kind":"rectangle","x":1,"y":2,"width":24,"height":12,"fill":"#a67942"},
        {"op":"create","id":"mid","kind":"ellipse","x":9,"y":4,"width":18,"height":12,"fill":"#378092"},
        {"op":"create","id":"fin","kind":"path","x":14,"y":10,"width":26,"height":16,"fill":"#8b6db4",
            "d":"M0 2 L12 0 Q28 3 22 12 L0 16 Z"},
        compound(json!({"action":"create","id":"mark","members":["fin","base","mid"],"name":"Ferry mark"}))
    ]})).assert_status(200);
    let initial = studio.get("/state").json();
    assert_eq!(initial["compounds"]["mark"]["modes"]["fin"], "add");
    let select = |state: &Value| {
        state["layers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|layer| layer["id"] == "mark-result")
            .unwrap()
            .clone()
    };
    let projected = select(&initial);
    let svg = studio.get("/export.svg?revision=1");
    svg.assert_status(200);
    assert!(
        svg.headers
            .to_ascii_lowercase()
            .contains("x-liris-export-note: live-compounds-flattened")
    );
    studio.get("/export.svg?revision=0").assert_status(409);
    let svg = String::from_utf8(svg.body).unwrap();
    assert!(svg.contains("id=\"mark-result\""));
    assert!(!svg.contains("id=\"fin\""));
    assert!(!svg.contains("id=\"mark-sources\""));
    workspace.draw(&[
        "move-point",
        "main.json",
        "fin",
        "--segment",
        "1",
        "--point",
        "0",
        "--x",
        "14",
        "--y",
        "1",
        "--if-revision",
        "1",
    ]);
    let moved = studio.get("/state").json();
    assert_ne!(select(&moved)["d"], projected["d"]);
    let mode = compound(json!({"action":"set_mode","id":"mark","member":"mid","mode":"subtract"}));
    studio
        .post("/apply", json!({"revision":1,"changes":[mode]}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":2,"changes":[mode]}))
        .assert_status(200);
    let changed = studio.get("/state").json();
    assert_eq!(changed["compounds"]["mark"]["modes"]["mid"], "subtract");
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                {"op":"set","id":"mark-result","fill":"#cc1155"}
            ]}),
        )
        .assert_status(422);
    assert_eq!(studio.get("/state").json(), changed);
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                compound(json!({"action":"expand","id":"mark"}))
            ]}),
        )
        .assert_status(200);
    let expanded = studio.get("/state").json();
    assert!(expanded.get("compounds").is_none());
    assert_eq!(expanded["layers"][0]["id"], "mark");
    assert_eq!(expanded["layers"][0]["d"], select(&changed)["d"]);
    studio.get("/export.svg?revision=3").assert_status(409);
    let current = studio.get("/export.svg?revision=4");
    current.assert_status(200);
    assert!(
        !current
            .headers
            .to_ascii_lowercase()
            .contains("live-compounds-flattened")
    );
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    let reopened = studio.get("/state").json();
    assert_eq!(reopened["compounds"], changed["compounds"]);
    assert_eq!(select(&reopened), select(&changed));
}

#[test]
fn video_multicam_studio_previews_native_frames_and_guards_concurrent_edits() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":24,"frames":4}]}),
        )
        .assert_status(200);
    for (revision, id, color) in [
        (1, "wide", [42, 86, 120, 255]),
        (2, "near", [100, 65, 22, 255]),
    ] {
        let frames = (0..4).map(|index| {
            let pixel = [color[0]+index,color[1],color[2],color[3]];
            json!({"name":format!("index{index:03}.png"),"png":STANDARD.encode(support::photo_png(pixel))})
        }).collect::<Vec<_>>();
        studio
            .post(
                "/place-sequence",
                json!({"revision":revision,"id":id,"frames":frames}),
            )
            .assert_status(200);
    }
    let edit = |change| json!({"op":"edit_multicam","edit":change});
    studio
        .post(
            "/apply",
            json!({"revision":3,"changes":[
                edit(json!({"kind":"create","id":"program","start":0,"end":4,
                    "angles":[{"layer":"wide"},{"layer":"near"}]})),
                edit(json!({"kind":"switch","frame":2,"angle":"near"})),
            ]}),
        )
        .assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":4,"changes":[{"op":"set_timeline","fps":24,"frames":6}]}),
        )
        .assert_status(200);
    let grade = edit(json!({"kind":"set_grade","frame":2,"grade":{"exposure":1,"saturation":0}}));
    studio
        .post("/apply", json!({"revision":4,"changes":[grade]}))
        .assert_status(409);
    studio
        .get("/multicam.png?revision=4&frame=2")
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":5,"changes":[grade]}))
        .assert_status(200);
    let camera = studio.get("/multicam.png?revision=6&frame=2&angle=near");
    let program = studio.get("/multicam.png?revision=6&frame=2");
    camera.assert_status(200);
    program.assert_status(200);
    assert_ne!(camera.body, program.body);
    let composed = studio.get("/export.png?revision=6&frame=2");
    composed.assert_status(200);
    let decode = |data: &[u8]| resvg::tiny_skia::Pixmap::decode_png(data).unwrap();
    let composed = decode(&composed.body);
    let sample = decode(&program.body);
    assert_eq!(&composed.data()[..4], &sample.data()[..4]);
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 6);
    assert_eq!(state["timeline"]["frames"], 6);
    studio
        .post("/undo", json!({"revision":6}))
        .assert_status(200);
    let restored = studio.get("/state").json();
    assert_eq!(restored["revision"], 7);
    assert_eq!(
        restored["multicam"]["cuts"][1]["grade"]["saturation"],
        100.0
    );
}

#[test]
fn studio_docs_interchange_reopens_guarded_odt_and_rtf() {
    let workspace = Workspace::new();
    assert!(
        workspace
            .liris()
            .args(["docs", "new", "main.json"])
            .status()
            .unwrap()
            .success()
    );
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_paragraph","id":"title","text":"Sierra Café"},
        {"op":"add_paragraph","id":"methods","text":"Methods","after":"title"},
        {"op":"edit_report","edit":{"kind":"set-paper","paper":{"width":360,"height":300,"margin":36}}},
        {"op":"edit_report","edit":{"kind":"set-section","id":"appendix","section":{"start":"methods","header":"Appendix","start_number":7}}}
    ]})).assert_status(200);
    for extension in ["docx", "odt"] {
        let cli = workspace
            .liris()
            .args([
                "docs",
                "export",
                "main.json",
                "-",
                "--format",
                extension,
                "--if-revision",
                "1",
            ])
            .output()
            .unwrap();
        assert!(cli.status.success());
        let reply = studio.get(&format!("/export.{extension}?revision=1"));
        reply.assert_status(200);
        assert_eq!(reply.body, cli.stdout);
        studio
            .get(&format!("/export.{extension}?revision=0"))
            .assert_status(409);
    }
    studio.get("/export.rtf?revision=1").assert_status(422);
}

#[test]
fn video_motion_scene_studio_guards_reads_and_uses_the_native_frame_renderer() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let changes = json!([
        {"op":"set_timeline","fps":12,"frames":18},
        {"op":"create","id":"card","kind":"rectangle","x":3,"y":2,"width":10,"height":8,"fill":"#ce7140"},
        {"op":"edit_motion","edit":{"kind":"set_mask_key","layer":"card","key":{"frame":0,"value":{"x":1,"y":1,"width":8,"height":6,"opacity":1}}}},
        {"op":"edit_motion","edit":{"kind":"set_mask_key","layer":"card","key":{"frame":12,"value":{"x":2,"y":1,"width":7,"height":6,"opacity":0.4}}}},
    ]);
    studio
        .post("/apply", json!({"revision":0,"changes":changes}))
        .assert_status(200);
    let read = studio.get("/motion?revision=1&frame=6");
    read.assert_status(200);
    assert_eq!(
        read.json()["motion"]["sample"]["layers"]["card"]["mask"]["x"],
        1.5
    );
    let preview = studio.get("/motion.png?revision=1&frame=6");
    preview.assert_status(200);
    let export = studio.get("/export.png?revision=1&frame=6");
    export.assert_status(200);
    assert_eq!(preview.body, export.body);
    let cli = workspace
        .liris()
        .args([
            "video",
            "render",
            "main.json",
            "-",
            "--frame",
            "6",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(preview.body, cli.stdout);
    let external = json!([{"op":"set_timeline","fps":12,"frames":20}]);
    studio
        .post("/apply", json!({"revision":1,"changes":external}))
        .assert_status(200);
    studio
        .get("/motion.png?revision=1&frame=6")
        .assert_status(409);
    studio.get("/motion.png?revision=2").assert_status(400);
    let clear = json!([{"op":"edit_motion","edit":{"kind":"clear"}}]);
    studio
        .post("/apply", json!({"revision":1,"changes":clear}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":2,"changes":clear}))
        .assert_status(200);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    let saved = studio.get("/state").json();
    assert_eq!(saved["revision"], 4);
    assert_eq!(saved["timeline"]["frames"], 20);
    assert!(saved["motion_scene"]["layers"]["card"]["mask"].is_array());
}

#[test]
fn studio_draw_appearance_shared_edits_lifecycle_and_svg_losses() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.get("/draw-appearance.js").assert_status(200);
    let change = |edit| json!({"op":"appearance","edit":edit});
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"ink","kind":"ellipse","x":4,"y":4,"width":8,"height":8,"fill":"#52a18f"},
        {"op":"create","id":"panel","kind":"rectangle","x":30,"y":22,"width":58,"height":39,"fill":"#edb754"},
        change(json!({"action":"create_pattern","id":"cells","members":["ink"],"width":16,"height":16})),
        change(json!({"action":"bind_pattern","id":"panel","pattern":"cells"})),
        change(json!({"action":"add_effect","id":"panel","effect":{"kind":"drop-shadow","x":6,"y":8,"blur":10,"color":"#1c3044","opacity":0.5}})),
        change(json!({"action":"add_effect","id":"panel","effect":{"kind":"gaussian-blur","radius":4,"enabled":false}}))
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(
        state["draw_appearance"]["tiles"]["cells"]["period"],
        json!([16.0, 16.0])
    );
    assert!(state["effect_filters"]["panel"].is_string());
    assert_eq!(
        state["draw_appearance"]["svg_losses"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    studio.get("/export.svg?revision=0").assert_status(409);
    let svg = studio.get("/export.svg?revision=1");
    svg.assert_status(200);
    assert!(
        svg.headers
            .to_ascii_lowercase()
            .contains("x-liris-export-note: svg omits bypassed live effects.")
    );
    let source = String::from_utf8(svg.body).unwrap();
    assert!(source.contains("patternUnits=\"userSpaceOnUse\""));
    assert_eq!(source.matches("<feGaussianBlur ").count(), 1);
    let disable =
        change(json!({"action":"set_effect_enabled","id":"panel","index":0,"enabled":false}));
    studio
        .post("/apply", json!({"revision":0,"changes":[disable.clone()]}))
        .assert_status(409);
    assert_eq!(studio.get("/state").json(), state);
    studio
        .post("/apply", json!({"revision":1,"changes":[disable]}))
        .assert_status(200);
    assert!(studio.get("/state").json()["effect_filters"]["panel"].is_null());
    workspace.draw(&["undo", "main.json", "--if-revision", "2"]);
    assert_eq!(
        studio.get("/state").json()["draw_appearance"],
        state["draw_appearance"]
    );
    assert_eq!(
        studio.get("/state").json()["effect_filters"],
        state["effect_filters"]
    );
}

#[test]
fn studio_workbook_exchange_requires_vba_confirmation_and_keeps_ods_values() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let upload = |endpoint: &str, mime: &str, name: &str, body: &[u8]| {
        studio.raw(&format!(
        "POST {endpoint} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {mime}\r\nX-Liris-Filename: {name}\r\nContent-Length: {1}\r\n\r\n",
        studio.authority,body.len()),body)
    };
    let mime = "application/vnd.ms-excel.sheet.macroEnabled.12";
    let data = support::workbook_fixture::xlsm(None, false, true);
    upload("/import-xlsm", mime, "field.xlsm", &data).assert_status(422);
    let created = upload("/import-xlsm?preserve_vba=true", mime, "field.xlsm", &data);
    created.assert_status(201);
    let info = created.json();
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let state = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(
        state["docs"]["workbook_macros"]["bytes"],
        support::workbook_fixture::inert_compound().len()
    );
    studio
        .get(&format!("{prefix}/export.xlsm?revision=0"))
        .assert_status(422);
    studio
        .get(&format!(
            "{prefix}/export.xlsm?revision=1&preserve_vba=true"
        ))
        .assert_status(409);
    let download = studio.get(&format!(
        "{prefix}/export.xlsm?revision=0&preserve_vba=true"
    ));
    download.assert_status(200);
    let mut zip = zip::ZipArchive::new(io::Cursor::new(download.body)).unwrap();
    let mut payload = Vec::new();
    zip.by_name("xl/vbaProject.bin")
        .unwrap()
        .read_to_end(&mut payload)
        .unwrap();
    assert_eq!(payload, support::workbook_fixture::inert_compound());
    studio
        .post(
            &format!("{prefix}/apply"),
            json!({"revision":0,"changes":[{"op":"remove_workbook_macros"}]}),
        )
        .assert_status(200);
    studio
        .get(&format!("{prefix}/export.xlsx?revision=1"))
        .assert_status(200);
    studio
        .post(&format!("{prefix}/undo"), json!({"revision":1}))
        .assert_status(200);
    assert_eq!(
        studio.get(&format!("{prefix}/state")).json()["docs"]["workbook_macros"]["sha256"],
        state["docs"]["workbook_macros"]["sha256"]
    );
    let ods = support::workbook_fixture::ods(None, true);
    let created = upload(
        "/import-ods",
        "application/vnd.oasis.opendocument.spreadsheet",
        "values.ods",
        &ods,
    );
    created.assert_status(201);
    let info = created.json();
    let prefix = info["url"].as_str().unwrap().trim_end_matches('/');
    let state = studio.get(&format!("{prefix}/state")).json();
    assert_eq!(state["docs"]["sheets"][0]["cells"]["B2"]["input"], "999");
}

#[test]
fn video_expression_render_queue_shares_cli_history_and_scope_with_studio() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let changes = json!([
        {"op":"set_timeline","fps":12,"frames":12},
        {"op":"create","id":"lamp","kind":"rectangle","x":1,"y":1,"width":12,"height":10,"fill":"#c46836"},
        {"op":"edit_expression","edit":{"kind":"set","layer":"lamp","property":"opacity","source":"0.4+0.1*sin(time*pi)"}},
    ]);
    studio
        .post("/apply", json!({"revision":0,"changes":changes}))
        .assert_status(200);
    let preview = studio.get("/motion.png?revision=1&frame=6");
    preview.assert_status(200);
    studio
        .post(
            "/render-queue",
            json!({"action":"enqueue","revision":0,"spec":{"format":"png","from":6,"to":6}}),
        )
        .assert_status(409);
    let queued = studio.post(
        "/render-queue",
        json!({"action":"enqueue","revision":1,"spec":{"format":"png","from":6,"to":6}}),
    );
    queued.assert_status(200);
    let job = queued.json();
    let id = job["id"].as_str().unwrap();
    let download = format!("/render-output/{id}");
    assert!(studio.get(&download).status >= 400);
    studio.post("/apply",json!({"revision":1,"changes":[{"op":"edit_expression","edit":{"kind":"set","layer":"lamp","property":"opacity","source":"1"}}]})).assert_status(200);
    let cli = workspace
        .liris()
        .args(["video", "run-render", "main.json", id])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    let finished: serde_json::Value = serde_json::from_slice(&cli.stdout).unwrap();
    assert_eq!(finished["status"], "done");
    assert_eq!(finished["revision"], 1);
    let downloaded = studio.get(&download);
    downloaded.assert_status(200);
    assert_eq!(downloaded.body, preview.body);
    assert!(
        studio
            .get(&format!(
                "/projects/00000000000000000000000000000000/render-output/{id}"
            ))
            .status
            >= 400
    );
    let listed = studio.get("/render-queue").json();
    assert_eq!(listed["jobs"][0]["revision"], 1);
    assert_eq!(studio.get("/state").json()["revision"], 2);
}

#[test]
fn studio_draw_vector_pdf_preflights_and_places_using_guarded_history() {
    let workspace = Workspace::new();
    workspace.new_project("draft.json");
    let studio = workspace.serve(&["draft.json"]);
    studio.get("/vector-pdf.js").assert_status(200);
    let pdf = pdf_fixture::vector_artwork(true, false);
    let post = |path: &str| {
        studio.raw(&format!(
        "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/pdf\r\nX-Liris-Filename: artwork.ai\r\nContent-Length: {1}\r\n\r\n",
        studio.authority,pdf.len()),&pdf)
    };
    let preview = post("/inspect-vector-pdf?page=1");
    preview.assert_status(200);
    assert_eq!(preview.json()["report"]["path_count"], 1);
    assert!(preview.json()["svg"].as_str().unwrap().contains("<path"));
    post("/place-vector-pdf?revision=0&page=1&id=motif").assert_status(422);
    post("/place-vector-pdf?revision=0&page=1&id=motif&allow_loss=true").assert_status(200);
    post("/place-vector-pdf?revision=0&page=1&id=stale&allow_loss=true").assert_status(409);
    studio.get("/vector-pdf-info?revision=0").assert_status(409);
    studio.get("/vector-pdf-info?revision=1").assert_status(200);
    let export = studio.get("/export-vector.ai?revision=1");
    export.assert_status(200);
    assert!(export.body.starts_with(b"%PDF-1.7"));
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert!(
        studio.get("/state").json()["layers"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn video_animation_exchange_inspects_without_writes_and_opens_isolated_project() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let input = json!({"v":"5.12.0","nm":"Map card","ip":0,"op":12,"fr":12,"w":64,"h":32,
        "layers":[
            {"ty":1,"ind":1,"nm":"Amber","ip":0,"op":12,"sw":20,"sh":16,"sc":"#e28828","ks":{"p":{"a":0,"k":[5,5]}}},
            {"ty":2,"ind":2,"nm":"External","ip":0,"op":12,"refId":"linked"}
        ],
        "assets":[{"id":"linked","w":1,"h":1,"u":"file:///","p":"private.png","e":0}]
    });
    let input = serde_json::to_vec(&input).unwrap();
    let upload = |path: &str, origin: &str| {
        studio.raw(
        &format!("POST {path} HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n",studio.authority,input.len()), &input)
    };
    let origin = format!("http://{}", studio.authority);
    let inspect = upload("/read-animation?format=lottie", &origin);
    inspect.assert_status(200);
    let comp = &inspect.json()["compositions"][0];
    assert_eq!(comp["editable_layers"], 1);
    assert!(
        comp["losses"][0]
            .as_str()
            .unwrap()
            .contains("external image")
    );
    upload("/import-animation?format=lottie", "http://example.invalid").assert_status(403);
    upload("/import-animation?format=lottie", &origin).assert_status(422);
    assert!(!studio.library.exists() || fs::read_dir(&studio.library).unwrap().next().is_none());
    let saved = upload(
        "/import-animation?format=lottie&composition=1&allow_loss=true",
        &origin,
    );
    saved.assert_status(201);
    let saved = saved.json();
    assert_eq!(saved["project"]["name"], "Map card");
    let project_url = saved["project"]["url"].as_str().unwrap();
    let project = project_url.trim_end_matches('/');
    let initial = studio.get(&format!("{project}/state")).json();
    assert_eq!(initial["revision"], 0);
    assert_eq!(initial["layers"][0]["name"], "Amber");
    studio
        .post(
            &format!("{project}/apply"),
            json!({"revision":0,"changes":[{"op":"set_key","id":"animation-1","frame":4,"x":27}]}),
        )
        .assert_status(200);
    studio
        .post(
            &format!("{project}/apply"),
            json!({"revision":0,"changes":[{"op":"set_key","id":"animation-1","frame":4,"x":22}]}),
        )
        .assert_status(409);
    studio
        .post(&format!("{project}/undo"), json!({"revision":1}))
        .assert_status(200);
    let reverted = studio.get(&format!("{project}/state")).json();
    assert_eq!(reverted["layers"], initial["layers"]);
    assert_eq!(studio.get("/state").json()["revision"], 0);

    fs::write(workspace.0.join("exchange.json"), &input).unwrap();
    let cli = |args: &[&str]| workspace.liris().arg("video").args(args).output().unwrap();
    assert!(cli(&["read-animation", "exchange.json"]).status.success());
    assert!(
        !cli(&["import-animation", "native.json", "exchange.json"])
            .status
            .success()
    );
    assert!(!workspace.0.join("native.json").exists());
    let imported = cli(&[
        "import-animation",
        "native.json",
        "exchange.json",
        "--allow-loss",
    ]);
    assert!(
        imported.status.success(),
        "{}",
        String::from_utf8_lossy(&imported.stderr)
    );
    let bytes = fs::read(workspace.0.join("native.json")).unwrap();
    assert!(
        !cli(&[
            "import-animation",
            "native.json",
            "exchange.json",
            "--allow-loss"
        ])
        .status
        .success()
    );
    assert_eq!(fs::read(workspace.0.join("native.json")).unwrap(), bytes);
}

#[path = "support/draw_animation.rs"]
mod draw_animation_fixture;

#[test]
fn studio_draw_animation_import_previews_and_replaces_with_revision_guard() {
    use draw_animation_fixture::{CHIP, SVG, XFL, archive};
    let workspace = Workspace::new();
    workspace.new_project("stage.json");
    let studio = workspace.serve(&["stage.json"]);
    studio.get("/draw-animation-import.js").assert_status(200);
    let post = |path: &str, media: &str, bytes: &[u8]| {
        studio.raw(&format!(
        "POST {path} HTTP/1.1\r\nHost: {}\r\nOrigin: http://{}\r\nContent-Type: {media}\r\nX-Liris-Filename: Stage.fla\r\nContent-Length: {}\r\n\r\n",
        studio.authority,studio.authority,bytes.len()),bytes)
    };
    let fla = archive(false);
    let preview = post(
        "/inspect-draw-animation?format=fla&frame=2",
        "application/octet-stream",
        &fla,
    );
    preview.assert_status(200);
    assert_eq!(preview.json()["report"]["symbol_count"], 1);
    assert!(preview.json()["svg"].as_str().unwrap().contains("<path"));
    use base64::{Engine, engine::general_purpose::STANDARD};
    let files = json!({"files":[{"path":"DOMDocument.xml","base64":STANDARD.encode(XFL)},
        {"path":"LIBRARY/Chip.xml","base64":STANDARD.encode(CHIP)}]});
    post(
        "/inspect-draw-animation?format=xfl&folder=true",
        "application/json",
        &serde_json::to_vec(&files).unwrap(),
    )
    .assert_status(200);
    post(
        "/replace-draw-animation?format=fla&revision=2",
        "application/octet-stream",
        &fla,
    )
    .assert_status(409);
    post(
        "/replace-draw-animation?format=fla&revision=0",
        "application/octet-stream",
        &fla,
    )
    .assert_status(200);
    assert_eq!(studio.get("/state").json()["timeline"]["frames"], 7);
    let svg = post(
        "/inspect-draw-animation?format=svg&fps=12&frame=6",
        "application/octet-stream",
        SVG.as_bytes(),
    );
    svg.assert_status(200);
    assert_eq!(svg.json()["report"]["animated_channels"], 3);
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert!(studio.get("/state").json()["timeline"].is_null());
}

#[test]
fn aaf_studio_export_checks_revision_and_matches_cli_linked_package() {
    let workspace = Workspace::new();
    let bytes = support::aaf::file(support::aaf::Case {
        embedded_first: true,
        ..Default::default()
    });
    fs::write(workspace.0.join("source.aaf"), bytes).unwrap();
    let run = |args: &[&str]| workspace.liris().arg("audio").args(args).output().unwrap();
    let help = run(&["describe", "export-aaf"]);
    assert!(help.status.success());
    let description: serde_json::Value = serde_json::from_slice(&help.stdout).unwrap();
    assert_eq!(
        description["examples"][1],
        "liris audio export-aaf scene.json exchange.aaf.zip --linked-audio"
    );
    let import = run(&["import-aaf", "main.json", "source.aaf", "--tracks", "7"]);
    assert!(
        import.status.success(),
        "{}",
        String::from_utf8_lossy(&import.stderr)
    );
    let studio = workspace.serve(&["main.json", "--port", "0"]);
    let request = "/read-aaf-export?revision=0&destination=audio&linked_audio=true";
    let preflight = studio.get(request);
    preflight.assert_status(200);
    assert_eq!(preflight.json()["linked_wav_sources"], 1);
    studio
        .get("/export-aaf?revision=1&destination=audio")
        .assert_status(409);
    studio
        .get("/export-aaf?revision=0&destination=audio&destination=audio")
        .assert_status(400);
    let downloadable = studio.get("/export-aaf?revision=0&destination=audio&linked_audio=true");
    downloadable.assert_status(200);
    assert!(downloadable.headers.contains(".aaf.zip"));
    assert_eq!(studio.get("/state").json()["revision"], 0);
    let exported = run(&[
        "export-aaf",
        "main.json",
        "export.aaf.zip",
        "--linked-audio",
        "--if-revision",
        "0",
    ]);
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let output = workspace.0.join("export.aaf.zip");
    assert_eq!(fs::read(&output).unwrap(), downloadable.body);
    assert!(
        !run(&[
            "export-aaf",
            "main.json",
            "export.aaf.zip",
            "--linked-audio"
        ])
        .status
        .success()
    );
    assert_eq!(fs::read(&output).unwrap(), downloadable.body);
    let reopened = run(&[
        "import-aaf",
        "reopened.json",
        "export.aaf.zip",
        "--tracks",
        "2",
    ]);
    assert!(
        reopened.status.success(),
        "{}",
        String::from_utf8_lossy(&reopened.stderr)
    );
}

#[test]
fn studio_nested_timeline_preview_requires_approval_and_matches_cli() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::Cursor;
    let workspace = Workspace::new();
    workspace.draw(&["new", "main.json", "--width", "2", "--height", "2"]);
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":12,"frames":8}]}),
        )
        .assert_status(200);
    let frames=(0..4).map(|frame|json!({"name":format!("take{frame}.png"),"png":STANDARD.encode(support::photo_png([frame*60,20,90,255]))})).collect::<Vec<_>>();
    studio
        .post(
            "/place-sequence",
            json!({"revision":1,"id":"take","start":2,"frames":frames}),
        )
        .assert_status(200);
    let source = studio.get("/export.otio.zip?revision=2");
    source.assert_status(200);
    let mut original = zip::ZipArchive::new(Cursor::new(source.body)).unwrap();
    let mut timeline = Vec::new();
    original
        .by_name("timeline.otio")
        .unwrap()
        .read_to_end(&mut timeline)
        .unwrap();
    let mut timeline: Value = serde_json::from_slice(&timeline).unwrap();
    let child = timeline["tracks"]["children"].clone();
    let time = |value| json!({"OTIO_SCHEMA":"RationalTime.1","value":value,"rate":12});
    timeline["tracks"]["children"][0]["children"] = json!([{
        "OTIO_SCHEMA":"Stack.1","name":"Child","children":child,
        "source_range":{"OTIO_SCHEMA":"TimeRange.1","start_time":time(1),"duration":time(4)}
    }]);
    timeline["metadata"]["liris"] = Value::Null;
    let mut mov = Vec::new();
    original
        .by_name("media/clip-1.mov")
        .unwrap()
        .read_to_end(&mut mov)
        .unwrap();
    let mut package = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    package.start_file("timeline.otio", options).unwrap();
    serde_json::to_writer(&mut package, &timeline).unwrap();
    package.start_file("media/clip-1.mov", options).unwrap();
    package.write_all(&mov).unwrap();
    let bytes = package.finish().unwrap().into_inner();
    let upload = |path: &str, origin: &str| {
        studio.raw(
        &format!("POST {path} HTTP/1.1\r\nHost: {}\r\nOrigin: {origin}\r\nContent-Type: application/zip\r\nContent-Length: {}\r\nX-Liris-Filename: Nested.otio.zip\r\n\r\n",studio.authority,bytes.len()),&bytes)
    };
    let origin = format!("http://{}", studio.authority);
    let report = upload("/read-timeline", &origin);
    report.assert_status(200);
    let report = report.json();
    assert_eq!(report["frames"], 4);
    assert_eq!(report["flattened_nest_placements"], 1);
    assert_eq!(report["losses"].as_array().unwrap().len(), 1);
    upload("/import-timeline", &origin).assert_status(422);
    upload("/import-timeline?allow_loss=true", "http://example.invalid").assert_status(403);
    assert_eq!(studio.get("/projects").json().as_array().unwrap().len(), 1);
    let imported = upload("/import-timeline?allow_loss=true", &origin);
    imported.assert_status(201);
    let state = studio
        .get(&format!(
            "{}state",
            imported.json()["url"].as_str().unwrap()
        ))
        .json();
    assert_eq!(state["layers"][0]["span"], json!({"start":1,"end":4}));
    assert_eq!(studio.get("/state").json()["revision"], 2);

    fs::write(workspace.0.join("source.zip"), &bytes).unwrap();
    let run = |args: &[&str]| workspace.liris().arg("video").args(args).output().unwrap();
    let inspected = run(&["read-timeline", "source.zip"]);
    assert!(inspected.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&inspected.stdout).unwrap(),
        report
    );
    assert!(
        !run(&["import", "nested.json", "source.zip"])
            .status
            .success()
    );
    assert!(!workspace.0.join("nested.json").exists());
    assert!(
        run(&["import", "nested.json", "source.zip", "--allow-loss"])
            .status
            .success()
    );
    let saved = fs::read(workspace.0.join("nested.json")).unwrap();
    assert!(
        !run(&["import", "nested.json", "source.zip", "--allow-loss"])
            .status
            .success()
    );
    assert_eq!(fs::read(workspace.0.join("nested.json")).unwrap(), saved);
}

#[test]
fn sculpt_dwg_upload_and_physical_png_plot_have_revision_guards() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json", "--port", "0"]);
    let mut source = liris::Document::new_sketch(liris::SketchUnit::Millimetres).unwrap();
    source.edit(&[json!({"op":"edit_sketch","edit":{"action":"add_entity","id":"ring","layer":"drawing","geometry":{
        "kind":"circle","center":[30,20],"radius":10
    }}})]).unwrap();
    let drawing = source.export_sketch_dwg(false).unwrap();
    let upload = |path: &str, bytes: &[u8]| {
        studio.raw(
            &format!("POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/acad\r\nContent-Length: {1}\r\n\r\n",
                studio.authority, bytes.len()),
            bytes,
        )
    };
    upload("/preview-sketch.dwg?revision=1", &drawing).assert_status(409);
    upload("/import-sketch.dwg?revision=0", b"AC1018").assert_status(422);
    let preview = upload("/preview-sketch.dwg?revision=0", &drawing);
    preview.assert_status(200);
    assert_eq!(preview.json()["version"], "AC1018");
    assert_eq!(studio.get("/state").json()["revision"], 0);
    upload("/import-sketch.dwg?revision=0&allow_loss=true", &drawing).assert_status(200);
    upload("/import-sketch.dwg?revision=0&allow_loss=true", &drawing).assert_status(409);
    studio.get("/sketch-dwg.json?revision=1").assert_status(200);
    studio.get("/sketch.dwg?revision=0").assert_status(409);
    let dwg = studio.get("/sketch.dwg?revision=1&allow_loss=true");
    dwg.assert_status(200);
    assert_eq!(
        liris::SketchDxfImport::read_dwg(&dwg.body)
            .unwrap()
            .report()["entities"],
        1
    );
    studio.post("/apply", json!({"revision":1,"changes":[{"op":"edit_sketch","edit":{"action":"detail","edit":{
        "action":"set_plot","spec":{"paper":"a4","landscape":true,"scale":2,"title":"Measurement panel"}
    }}}]})).assert_status(200);
    assert_eq!(
        studio.get("/sketch-dwg.json?revision=2").json()["requires_allow_loss"],
        true
    );
    studio.get("/sketch.dwg?revision=2").assert_status(422);
    studio
        .get("/sketch.dwg?revision=2&allow_loss=true")
        .assert_status(200);
    studio.get("/sketch-plot.png?revision=1").assert_status(409);
    let reply = studio.get("/sketch-plot.png?revision=2");
    reply.assert_status(200);
    let decoder = png::Decoder::new(std::io::Cursor::new(reply.body));
    let reader = decoder.read_info().unwrap();
    let info = reader.info();
    assert_eq!((info.width, info.height), (3508, 2480));
    let density = info.pixel_dims.unwrap();
    assert_eq!(
        (density.xppu, density.yppu, density.unit),
        (11811, 11811, png::Unit::Meter)
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert!(studio.get("/state").json().get("sketch").is_none());
}

#[test]
fn studio_standalone_usd_download_contains_the_cli_scene_and_companions() {
    use std::io::Read;
    let workspace = Workspace::new();
    fs::write(workspace.0.join("tri.obj"), support::TRIANGLE_OBJ).unwrap();
    for args in [
        vec!["sculpt", "import", "main.json", "tri.obj"],
        vec![
            "sculpt",
            "create-texture",
            "main.json",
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
        ],
        vec![
            "sculpt",
            "export",
            "main.json",
            "model.usd",
            "--if-revision",
            "1",
        ],
    ] {
        let result = workspace.liris().args(args).output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let studio = workspace.serve(&["main.json", "--title", "Mesh Study"]);
    studio.get("/export.usd.zip").assert_status(400);
    studio.get("/export.usd.zip?revision=0").assert_status(409);
    let reply = studio.get("/export.usd.zip?revision=1");
    reply.assert_status(200);
    assert!(reply.headers.contains("content-type: application/zip"));
    assert!(reply.headers.contains("mesh-study-usd.zip"));
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(reply.body)).unwrap();
    assert_eq!(zip.len(), 2);
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        assert_eq!(
            bytes,
            fs::read(workspace.0.join(entry.name().unwrap().as_ref())).unwrap()
        );
    }
    assert_eq!(studio.get("/state").json()["revision"], 1);
}

#[test]
fn studio_penpot_library_refresh_matches_cli_review_and_guards_revision() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    workspace.draw(&["new", "source.json", "--width", "240", "--height", "160"]);
    workspace.draw(&["apply","source.json",r##"[
        {"op":"create","id":"tile","kind":"rectangle","x":12,"y":12,"width":42,"height":26,"fill":"#287e9b"},
        {"op":"component","edit":{"action":"create","id":"ticket","root":"tile","name":"Ticket","variant":"default"}}
    ]"##]);
    let export = |name: &str| {
        let out = workspace
            .liris()
            .args(["canvas", "export-penpot", "source.json", name])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        fs::read(workspace.0.join(name)).unwrap()
    };
    let first = export("first.penpot");
    workspace.draw(&[
        "apply",
        "source.json",
        r##"[{"op":"set","id":"tile","width":62,"fill":"#658352"}]"##,
    ]);
    let next = export("next.penpot");
    let studio = workspace.serve(&["main.json"]);
    let upload = |path: &str, body: &[u8]| {
        studio.raw(
        &format!("POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/vnd.penpot\r\nX-Liris-Filename: library.penpot\r\nContent-Length: {1}\r\n\r\n", studio.authority, body.len()), body)
    };
    upload("/place-penpot?revision=0&library_only=true", &first).assert_status(200);
    let review = upload("/inspect-penpot-refresh?revision=1", &next);
    review.assert_status(200);
    let output = workspace
        .liris()
        .args([
            "canvas",
            "inspect-penpot-refresh",
            "main.json",
            "next.penpot",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        review.json(),
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    );
    assert_eq!(review.json()["refresh"]["changed"], true);

    studio.post("/apply", json!({"revision":1,"changes":[{"op":"create","id":"local","kind":"rectangle","x":0,"y":0,"width":4,"height":4,"fill":"#113355"}]})).assert_status(200);
    upload("/refresh-penpot-library?revision=1", &next).assert_status(409);
    upload("/refresh-penpot-library?revision=2", b"broken").assert_status(422);
    upload("/refresh-penpot-library?revision=2", &next).assert_status(200);
    let updated = studio.get("/state").json();
    let layer = updated["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["fill"] == "#658352")
        .unwrap();
    assert_eq!(layer["width"], 62.0);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    let prior = studio.get("/state").json();
    let layer = prior["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layer| layer["fill"] == "#287e9b")
        .unwrap();
    assert_eq!(layer["width"], 42.0);
}

#[test]
fn studio_sketch_design_requires_loss_review_and_uses_the_saved_revision() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let source = support::sketch_design_fixture();
    let upload = |path: &str, data: &[u8]| {
        studio.raw(
        &format!("POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/vnd.sketch\r\nX-Liris-Filename: Fixture.sketch\r\nContent-Length: {1}\r\n\r\n",studio.authority,data.len()),data)
    };
    let preview = upload("/inspect-sketch", &source);
    preview.assert_status(200);
    assert_eq!(preview.json()["report"]["shapes"], 1);
    upload("/import-sketch", &source).assert_status(422);
    upload("/inspect-sketch", b"bad zip").assert_status(422);
    let accepted = upload("/import-sketch?allow_loss=true", &source);
    accepted.assert_status(201);
    let accepted = accepted.json();
    let path = accepted["project"]["url"].as_str().unwrap();
    let state = studio.get(&format!("{path}state")).json();
    assert_eq!(state["artboards"][0]["name"], "Badge review");
    assert_eq!(state["revision"], 0);
    studio
        .get(&format!("{path}export.sketch?revision=1"))
        .assert_status(409);
    studio
        .get(&format!("{path}export.sketch"))
        .assert_status(400);
    let result = studio.get(&format!("{path}export.sketch?revision=0"));
    result.assert_status(200);
    assert!(
        result
            .headers
            .contains("content-type: application/vnd.sketch")
    );
    assert!(result.headers.contains("fixture.sketch"));
    let check = liris::PreparedSketchDesign::read(&result.body).unwrap();
    assert_eq!(check.report().shapes, 1);
    assert_eq!(check.report().warnings.len(), 0);
    assert_eq!(studio.get("/state").json()["revision"], 0);
}

#[test]
fn studio_revision_routes_use_shared_snapshot_ids_and_guard_layer_changes() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","kind":"rectangle","id":"mark","x":2,"y":3,"width":14,"height":10,"fill":"#123456"},
        {"op":"create","kind":"ellipse","id":"spare","x":18,"y":5,"width":8,"height":10}
    ]})).assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"set","id":"mark","fill":"#abcdef"}]}),
        )
        .assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":2,"changes":[{"op":"move","id":"spare","x":18,"y":12}]}),
        )
        .assert_status(200);
    studio
        .get("/revision-history?revision=2")
        .assert_status(409);
    let history = studio.get("/revision-history?revision=3").json();
    assert_eq!(history["current"], 3);
    assert_eq!(history["entries"].as_array().unwrap().len(), 4);
    let difference = studio.get("/revision-diff?revision=3&from=1&to=2");
    difference.assert_status(200);
    assert_eq!(
        difference.json()["layers"][0]["fields"][0]["after"],
        "#abcdef"
    );
    let before = studio.get("/revision-preview.png?revision=3&saved=1");
    let after = studio.get("/revision-preview.png?revision=3&saved=2");
    before.assert_status(200);
    after.assert_status(200);
    assert!(before.body.starts_with(b"\x89PNG"));
    assert_ne!(before.body, after.body);
    let target = json!({"from":1,"to":2,"layer":"mark"});
    studio
        .post(
            "/revision-comment",
            json!({"revision":2,"target":target,"text":"Keep checking"}),
        )
        .assert_status(409);
    studio
        .post(
            "/revision-comment",
            json!({"revision":3,"target":target,"text":"Look at the café sign."}),
        )
        .assert_status(200);
    let notes = studio.get("/revision-diff?revision=4&from=1&to=2").json();
    assert_eq!(notes["comments"][0]["text"], "Look at the café sign.");
    studio
        .post(
            "/revert-revision-layer",
            json!({"revision":3,"target":target}),
        )
        .assert_status(409);
    studio
        .post(
            "/revert-revision-layer",
            json!({"revision":4,"target":target}),
        )
        .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["layers"][0]["fill"], "#123456");
    assert_eq!(state["layers"][1]["y"], 12.0);
    studio
        .post("/undo", json!({"revision":5}))
        .assert_status(200);
    assert_eq!(
        studio.get("/revision-history?revision=6").json()["current"],
        3
    );
    assert_eq!(studio.get("/state").json()["layers"][0]["fill"], "#abcdef");
    assert_eq!(
        studio.get("/revision-diff?revision=6&from=1&to=2").json()["comments"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn studio_action_recipe_captures_only_successful_edits_and_guards_portable_replay() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let captured = studio.post("/apply",json!({"revision":0,"capture_action":"Proof marks","changes":[
        {"op":"create","kind":"rectangle","id":"mark","x":3,"y":4,"width":9,"height":8,"fill":"#176d94"},
        {"op":"move","id":"mark","x":7,"y":5}
    ]}));
    captured.assert_status(200);
    let captured = captured.json();
    assert_eq!(captured["revision"], 1);
    assert_eq!(captured["recipe"]["steps"].as_array().unwrap().len(), 2);
    let recipe = &captured["recipe"];
    let inspect = studio.post("/inspect-action", recipe.clone());
    inspect.assert_status(200);
    assert_eq!(inspect.json()["outputs"], json!(["mark"]));
    let unsupported = studio.post(
        "/apply",
        json!({"revision":1,"capture_action":"Selection","changes":[
            {"op":"select","id":"mark"}
        ]}),
    );
    unsupported.assert_status(200);
    assert!(
        unsupported.json()["capture_error"]
            .as_str()
            .unwrap()
            .contains("no portable recipe operation")
    );
    assert_eq!(studio.get("/state").json()["revision"], 2);
    studio
        .post(
            "/apply",
            json!({"revision":2,"capture_action":"Invalid creation","changes":[
                {"op":"create","kind":"rectangle","id":"mark","x":3,"y":4,"width":9,"height":8}
            ]}),
        )
        .assert_status(422);
    let before = studio.get("/state").json();
    let use_recipe = |revision| json!({"revision":revision,"recipe":recipe});
    studio
        .post("/preview-action", use_recipe(1))
        .assert_status(409);
    let first = studio.post("/preview-action", use_recipe(2)).json();
    let second = studio.post("/preview-action", use_recipe(2)).json();
    assert_eq!(first, second);
    assert_eq!(first["mapping"]["mark"], "action-mark-1");
    assert_eq!(first["layers"][0]["x"], 7.0);
    assert_eq!(studio.get("/state").json(), before);
    studio
        .post("/replay-action", use_recipe(1))
        .assert_status(409);
    let replay = studio.post("/replay-action", use_recipe(2)).json();
    assert_eq!(replay["revision"], 3);
    assert_eq!(replay["mapping"], first["mapping"]);
    assert_eq!(replay["layers"], first["layers"]);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"], before["layers"]);
}

#[test]
fn inspection_studio_requires_approval_and_reuses_cli_packet() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let sample = studio.get("/inspection-sample.json").json();
    studio
        .post("/inspection-preflight?revision=0", sample.clone())
        .assert_status(200);
    studio
        .post("/inspection-capture?revision=0", sample.clone())
        .assert_status(400);
    let created = studio.post(
        "/inspection-capture?revision=0&approve_owned=true",
        sample.clone(),
    );
    created.assert_status(200);
    assert_eq!(created.json()["revision"], 1);
    studio
        .post(
            "/inspection-capture?revision=0&approve_owned=true&mode=replace",
            sample.clone(),
        )
        .assert_status(409);
    studio
        .get("/inspection-screenshot/open.png?revision=1")
        .assert_status(200);
    let packet = studio.get("/inspection-handoff.zip?revision=1");
    packet.assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "inspect-app",
            "handoff",
            "main.json",
            "-",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(cli.stdout, packet.body);
    let mut candidate = sample;
    candidate["scope"]["implementation"] = json!("independent-fixture");
    candidate["steps"][2]
        .as_object_mut()
        .unwrap()
        .remove("screenshot_png");
    let reply = studio
        .post("/inspection-verify?revision=1", candidate)
        .json();
    assert_eq!(reply["passed"], false);
    assert_eq!(reply["steps"][2]["visual"]["status"], "missing_screenshot");
    assert_eq!(
        studio.get("/inspection?revision=1").json()["evidence"]["scope"]["implementation"],
        "studio-sample"
    );
}

#[test]
fn studio_inspection_hypotheses_are_guarded_and_link_existing_observations() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let sample = liris::inspection::sample().unwrap();
    studio
        .post(
            "/inspection-capture?revision=0&approve_owned=true",
            sample.clone(),
        )
        .assert_status(200);
    let add = json!({"action":"add","id":"queue","prediction":"Review enables Send.","observations":["review"]});
    let endpoint = "/inspection-hypothesis?revision=1";
    studio.post(endpoint, add.clone()).assert_status(200);
    studio.post(endpoint, add).assert_status(409);
    let original = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/inspection-hypothesis?revision=2",
            json!({
                "action":"update","id":"queue","observations":["missing"]
            }),
        )
        .assert_status(422);
    let mut replacement = sample;
    replacement["steps"][1]["action"] = json!("A different authored observation");
    studio
        .post(
            "/inspection-capture?revision=2&approve_owned=true&mode=replace",
            replacement,
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), original);
    studio.post("/inspection-hypothesis?revision=2",json!({
        "action":"update","id":"queue","status":"recorded","outcome":"Send became available."
    })).assert_status(200);
    let current = studio.get("/inspection?revision=3").json();
    assert_eq!(current["evidence"]["hypotheses"][0]["status"], "recorded");
    assert_eq!(
        current["evidence"]["hypotheses"][0]["observations"],
        json!(["review"])
    );
    studio
        .get("/inspection-handoff.zip?revision=3")
        .assert_status(200);
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    let undone = studio.get("/inspection?revision=4").json();
    assert_eq!(undone["evidence"]["hypotheses"][0]["status"], "proposed");
    assert_eq!(
        undone["evidence"]["hypotheses"][0]["prediction"],
        "Review enables Send."
    );
}

#[test]
fn studio_portable_asset_compare_and_refresh_share_guarded_fallbacks() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let original = support::photo_png([36, 76, 158, 255]);
    let changed = support::photo_png([177, 65, 40, 255]);
    let upload = |path: &str, bytes: &[u8], name: &str| {
        studio.raw(
        &format!("POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: application/octet-stream\r\nX-Liris-Filename: {name}\r\nContent-Length: {1}\r\n\r\n",studio.authority,bytes.len()),bytes
    )
    };
    let place = "/asset-link/place?revision=0&layer=badge&source_id=brand&x=4&y=3";
    upload(place, &original, "controlled%2Fpathname.png").assert_status(422);
    upload(place, &original, "Badge.png").assert_status(200);
    let initial = studio.get("/asset-links?revision=1").json();
    assert_eq!(initial["links"][0]["status"], "unchecked");
    assert_eq!(initial["links"][0]["origin"]["name"], "Badge.png");
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"duplicate","id":"badge","new_id":"copy"}]}),
        )
        .assert_status(200);
    let revision = 2;
    let compare = upload(
        "/asset-link/compare?revision=2&layer=copy",
        &changed,
        "Alternate.png",
    );
    compare.assert_status(200);
    let compare = compare.json();
    assert_eq!(compare["status"], "different");
    assert_eq!(compare["link"]["copies"], json!(["badge", "copy"]));
    let sha = compare["candidate"]["sha256"].as_str().unwrap();
    let refresh = |revision| {
        format!("/asset-link/refresh?revision={revision}&layer=copy&source_sha256={sha}")
    };
    upload(&refresh(1), &changed, "Alternate.png").assert_status(409);
    upload(&refresh(2), &original, "Alternate.png").assert_status(422);
    assert_eq!(studio.get("/state").json()["revision"], revision);
    let saved = upload(&refresh(2), &changed, "Alternate.png");
    saved.assert_status(200);
    let links = saved.json();
    assert_eq!(links["links"][0]["copies"], json!(["badge", "copy"]));
    let state = studio.get("/state").json();
    assert_eq!(
        state["layers"][0]["raster"]["asset"],
        state["layers"][1]["raster"]["asset"]
    );
    assert_ne!(links["links"][0]["preview"], initial["links"][0]["preview"]);
    assert_eq!(studio.get("/state").json()["layers"][0]["x"], 4.0);
    let variant = json!({"version":1,"name":"Hide the badges","visibility":{"brand":false}});
    let plan = studio
        .post("/asset-variant/preview?revision=3", variant.clone())
        .json();
    assert_eq!(plan["layers"].as_array().unwrap().len(), 2);
    assert_eq!(studio.get("/state").json()["layers"][0]["visible"], true);
    studio
        .post("/asset-variant/apply?revision=3", variant)
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"][0]["visible"], false);
    studio
        .post("/undo", json!({"revision":4}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"][0]["visible"], true);
    studio
        .post("/asset-link/embed?revision=5&layer=badge", json!({}))
        .assert_status(200);
    assert_eq!(
        studio.get("/asset-links?revision=6").json()["links"],
        json!([])
    );
}

#[test]
fn preferences_studio_pins_host_and_project_independently() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    assert_eq!(studio.get("/preferences-host").json()["revision"], 0);
    assert!(!workspace.0.join("test-preferences.json").exists());
    assert_eq!(
        studio.get("/preferences-project").json()["settings"]["show_grid"],
        true
    );
    studio
        .post(
            "/preferences-host",
            json!({"revision":0,"changes":{"motion":"reduce"}}),
        )
        .assert_status(200);
    studio
        .post("/preferences-host", json!({"revision":0,"reset":true}))
        .assert_status(409);
    assert_eq!(studio.get("/state").json()["revision"], 0);
    studio
        .post(
            "/preferences-project",
            json!({"revision":0,"changes":{"show_grid":false}}),
        )
        .assert_status(200);
    studio
        .post("/preferences-project", json!({"revision":0,"reset":true}))
        .assert_status(409);
    assert_eq!(
        studio.get("/preferences-project").json()["settings"]["show_grid"],
        false
    );
    assert_eq!(
        studio.get("/preferences-host").json()["settings"]["motion"],
        "reduce"
    );
    let cli = workspace
        .liris()
        .args([
            "preferences",
            "project",
            "show",
            "main.json",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&cli.stdout).unwrap(),
        studio.get("/preferences-project").json()
    );
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert_eq!(
        studio.get("/preferences-project").json()["settings"]["show_grid"],
        true
    );
    studio
        .post("/preferences-host", json!({"revision":1,"reset":true}))
        .assert_status(200);
    assert_eq!(
        studio.get("/preferences-host").json()["settings"]["motion"],
        "system"
    );
}

#[test]
fn studio_extension_manifest_persists_and_rejects_registry_conflicts() {
    let ws = Workspace::new();
    ws.new_project("main.json");
    let studio = ws.serve(&["main.json", "--library", "local-projects"]);
    let manifest = support::extension_manifest();
    let inspect = studio.post("/extensions/inspect", manifest.clone());
    inspect.assert_status(200);
    let info = inspect.json();
    let digest = info["digest"].as_str().unwrap();
    let install = |revision, allow| json!({"manifest":manifest,"registry_revision":revision,"digest":digest,"allow_edit":allow});
    studio
        .post("/extensions/install", install(0, false))
        .assert_status(422);
    studio
        .post("/extensions/install", install(0, true))
        .assert_status(200);
    studio
        .post("/extensions/install", install(0, true))
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"create","kind":"rectangle","id":"local","x":2,"y":3,"width":8,"height":9}
            ]}),
        )
        .assert_status(200);
    let request = |r, d| {
        json!({"registry_revision":r,"revision":d,"digest":digest,"extension":"coastal",
        "command":"decorate","parameters":{"ink":"#e14a57"},"targets":{"subject":"local"}})
    };
    studio
        .post("/extensions/preview", request(0, 1))
        .assert_status(409);
    studio
        .post("/extensions/preview", request(1, 0))
        .assert_status(409);
    let preview = studio.post("/extensions/preview", request(1, 1)).json();
    assert_eq!(studio.get("/state").json()["revision"], 1);
    let result = studio.post("/extensions/run", request(1, 1)).json();
    assert_eq!(result["result"]["mapping"], preview["result"]["mapping"]);
    assert_eq!(result["result"]["layers"], preview["result"]["layers"]);
    studio
        .post("/extensions/run", request(1, 2))
        .assert_status(409);
    assert_eq!(studio.get("/state").json()["revision"], 2);
    let listing = studio.get("/extensions").json();
    assert_eq!(listing["last"]["digest"], digest);
    drop(studio);
    let reopened = ws.serve(&["main.json", "--library", "local-projects"]);
    assert_eq!(reopened.get("/extensions").json(), listing);
    let wrong = json!({"registry_revision":2,"revision":2,"digest":"0".repeat(64),"targets":{"subject":"local"}});
    reopened
        .post("/extensions/preview-last", wrong)
        .assert_status(422);
    let request =
        json!({"registry_revision":2,"revision":2,"digest":digest,"targets":{"subject":"local"}});
    reopened
        .post("/extensions/preview-last", request)
        .assert_status(200);
    reopened
        .post("/extensions/clear-last", json!({"registry_revision":2}))
        .assert_status(200);
    assert!(reopened.get("/extensions").json()["last"].is_null());
}

#[test]
fn studio_plugin_bounce_checks_revision_and_explicit_approval() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::Cursor;
    let workspace = Workspace::new();
    fs::write(workspace.0.join("source.wav"), support::pulse_wav(2, 48000)).unwrap();
    let created = workspace
        .liris()
        .args(["audio", "import", "main.json", "source.wav"])
        .output()
        .unwrap();
    assert!(created.status.success());
    let studio = workspace.serve(&["main.json"]);
    let tracks = studio.get("/plugin-bounce-tracks?revision=0").json();
    let id = tracks["tracks"][0]["id"].as_str().unwrap();
    let packet = studio.get(&format!(
        "/plugin-bounce.zip?revision=0&track={id}&from=4&to=36"
    ));
    packet.assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "audio",
            "export-plugin-bounce",
            "main.json",
            "-",
            "--track",
            id,
            "--from",
            "4",
            "--to",
            "36",
            "--if-revision",
            "0",
        ])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(cli.stdout, packet.body);
    let mut zip = zip::ZipArchive::new(Cursor::new(&packet.body)).unwrap();
    let mut wet = Vec::new();
    zip.by_name("input.wav")
        .unwrap()
        .read_to_end(&mut wet)
        .unwrap();
    let mut request = json!({"revision":0,"id":"wet","plugin":"Trusted return","packet_base64":STANDARD.encode(&packet.body),"take_base64":STANDARD.encode(wet)});
    studio
        .post("/plugin-bounce-preview", request.clone())
        .assert_status(200);
    studio
        .post("/plugin-bounce-import", request.clone())
        .assert_status(400);
    assert_eq!(studio.get("/state").json()["revision"], 0);
    request["approved"] = json!(true);
    studio
        .post("/plugin-bounce-import", request.clone())
        .assert_status(200);
    studio
        .post("/plugin-bounce-import", request)
        .assert_status(409);
    let state = studio.get("/state").json();
    assert_eq!(state["audio"]["clips"][1]["muted"], true);
    assert_eq!(
        state["audio"]["clips"][1]["external_bounce"]["request"]["start"],
        4
    );
}

#[test]
fn studio_project_handoff_note_is_local_and_revision_guarded() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    assert_eq!(
        studio.get("/project-handoff").json(),
        json!({"revision":0,"note":null})
    );
    let created = studio.post("/new", json!({"name":"Other","width":20,"height":20}));
    created.assert_status(201);
    let url = created.json();
    let other = url["url"].as_str().unwrap();
    let set = studio.post(
        "/project-handoff",
        json!({"action":"set","revision":0,
        "note":"\tCompare β punctuation: yes!\r\nOpen on the narrow screen."}),
    );
    set.assert_status(200);
    let note = "\tCompare β punctuation: yes!\nOpen on the narrow screen.";
    assert_eq!(set.json(), json!({"revision":1,"note":note}));
    assert_eq!(studio.get("/project-handoff?revision=1").json(), set.json());
    assert_eq!(
        studio.get(&format!("{other}project-handoff")).json(),
        json!({"revision":0,"note":null})
    );
    studio.get("/project-handoff?revision=0").assert_status(409);
    studio
        .get("/project-handoff?revision=1&extra=1")
        .assert_status(400);
    let before = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/project-handoff",
            json!({"action":"set","revision":0,"note":"Stale"}),
        )
        .assert_status(409);
    studio
        .post("/project-handoff", json!({"action":"clear"}))
        .assert_status(400);
    studio
        .post(
            "/project-handoff",
            json!({"action":"clear","revision":1,"note":"Unexpected"}),
        )
        .assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    let state = studio.get("/state").json();
    assert_eq!(state["revision"], 1);
    assert!(state.get("handoff").is_none());
    let cleared = studio.post("/project-handoff", json!({"action":"clear","revision":1}));
    cleared.assert_status(200);
    assert_eq!(cleared.json(), json!({"revision":2,"note":null}));
    assert_eq!(studio.get("/project-handoff").json(), cleared.json());
}

#[test]
fn studio_project_sync_is_opt_in_and_shares_cli_guards_and_checkpoints() {
    let ws = Workspace::new();
    ws.new_project("main.json");
    fs::create_dir(ws.0.join("share")).unwrap();
    {
        let studio = ws.serve(&["main.json"]);
        assert_eq!(studio.get("/project-sync").json()["enabled"], false);
        assert_eq!(studio.get("/setup").json()["project_sync"], false);
        studio
            .post("/project-sync/compare", json!({"channel":"card"}))
            .assert_status(404);
    }
    let studio = ws.serve(&["main.json", "--sync-root", "share"]);
    assert_eq!(studio.get("/project-sync").json()["enabled"], true);
    assert_eq!(studio.get("/setup").json()["project_sync"], true);
    let compare = |url: &str| studio.post(url, json!({"channel":"card"})).json();
    studio
        .post(
            "/project-sync/compare",
            json!({"channel":"card","root":"another"}),
        )
        .assert_status(400);
    assert_eq!(compare("/project-sync/compare")["state"], "empty");
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"create","kind":"rectangle","id":"head","x":3,"y":4,"width":10,"height":8}
            ]}),
        )
        .assert_status(200);
    let publish = |revision, allow| {
        json!({"channel":"card","guard":{
            "if_revision":revision,"if_head":"empty","allow_history":allow
        }})
    };
    studio
        .post("/project-sync/publish", publish(0, true))
        .assert_status(409);
    studio
        .post("/project-sync/publish", publish(1, false))
        .assert_status(422);
    let published = studio
        .post("/project-sync/publish", publish(1, true))
        .json();
    let remote = published["comparison"]["head"]["token"].as_str().unwrap();

    let new = studio
        .post(
            "/new",
            json!({"name":"Disposable copy","width":64,"height":32}),
        )
        .json();
    let prefix = new["url"].as_str().unwrap().trim_end_matches('/');
    let reviewed = compare(&format!("{prefix}/project-sync/compare"));
    assert_eq!(reviewed["state"], "unpaired");
    let payload = |token: &str| {
        json!({"channel":"card","guard":{
            "if_revision":0,"if_head":token,"resolve":"use-shared"
        }})
    };
    let pull = format!("{prefix}/project-sync/pull");
    studio
        .post(&pull, payload(&"0".repeat(64)))
        .assert_status(409);
    let pulled = studio.post(&pull, payload(remote)).json();
    assert_eq!(pulled["pulled"], true);
    let copy = studio
        .library
        .join(new["id"].as_str().unwrap())
        .join("project.json");
    let comparison = ws.draw(&[
        "sync-compare",
        copy.to_str().unwrap(),
        "card",
        "--sync-root",
        "share",
    ]);
    assert_eq!(comparison, pulled["comparison"]);
    let state_path = format!("{prefix}/state");
    assert_eq!(studio.get(&state_path).json()["layers"][0]["id"], "head");
    studio
        .post(&format!("{prefix}/undo"), json!({"revision":1}))
        .assert_status(200);
    assert_eq!(
        studio.get(&state_path).json()["layers"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[cfg(target_os = "linux")]
#[test]
fn organization_desktop_only_routes_share_cli_guards_assets_and_audit() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let ws = Workspace::new();
    ws.new_project("main.json");
    ws.draw(&[
        "create",
        "main.json",
        "rectangle",
        "harbor",
        "--x",
        "3",
        "--y",
        "5",
        "--width",
        "18",
        "--height",
        "12",
    ]);
    let private = ws.0.join("private");
    fs::create_dir(&private).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir(ws.0.join("sync")).unwrap();
    let uid = ws.0.metadata().unwrap().uid().to_string();
    let org_cli = |args: &[&str], connected| {
        let mut command = ws.liris();
        command.arg("org").args(args);
        if connected {
            command.args(["--socket", "s", "--service-uid", &uid]);
        }
        let result = command.output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let boot = org_cli(
        &[
            "init",
            "private",
            "Source studio",
            &uid,
            "--demo-same-uid",
            "true",
        ],
        false,
    );
    let source = boot["organization"].as_str().unwrap();
    let mut service = Running(
        ws.liris()
            .args(["org", "serve", "private", "s"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
    );
    let mut line = String::new();
    BufReader::new(service.0.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["ready"], true);

    let created = org_cli(
        &[
            "create-project",
            source,
            "Harbor artwork",
            "--if-access",
            "0",
        ],
        true,
    );
    let remote = created["id"].as_str().unwrap();
    let recipient = org_cli(
        &["create-org", "Review studio", &uid, "--if-access", "1"],
        true,
    );
    let recipient = recipient["id"].as_str().unwrap();

    let http_attempt = ws
        .liris()
        .args([
            "studio",
            "main.json",
            "--org-socket",
            "s",
            "--org-service-uid",
            &uid,
        ])
        .output()
        .unwrap();
    assert!(!http_attempt.status.success());
    assert!(String::from_utf8_lossy(&http_attempt.stderr).contains("--stdio"));
    let http = ws.serve(&["main.json", "--library", "http-projects"]);
    http.get("/organizations").assert_status(404);
    http.post("/organizations/publish", json!({}))
        .assert_status(404);
    assert_eq!(http.get("/setup").json()["organizations"], false);

    let mut native = Running(
        ws.liris()
            .args([
                "studio",
                "--stdio",
                "main.json",
                "--library",
                "local",
                "--sync-root",
                "sync",
                "--org-socket",
                "s",
                "--org-service-uid",
                &uid,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let origin = "liris-studio://editor";
    assert_eq!(
        desktop_frame(
            &mut native,
            "POST",
            "/organizations/audit",
            "https://untrusted.test",
            Some(json!({"organization":source}))
        )
        .0,
        403
    );
    let mut frame = |method: &str, path: &str, body: Option<Value>, status: u64| {
        let (actual, result) = desktop_frame(&mut native, method, path, origin, body);
        assert_eq!(
            actual,
            status,
            "{path}: {}",
            String::from_utf8_lossy(&result)
        );
        serde_json::from_slice::<Value>(&result).unwrap()
    };
    let setup = frame("GET", "/setup", None, 200);
    assert_eq!(setup["organizations"], true);
    assert_eq!(setup["project_sync"], true);
    assert!(setup.get("org_socket").is_none());
    assert!(setup.get("org_service_uid").is_none());
    let available = frame("GET", "/organizations", None, 200);
    assert_eq!(available["organizations"][0]["role"], "owner");
    assert_eq!(available["demo_same_uid"], true);
    assert_eq!(available["projects"][0]["can_manage_access"], true);
    frame(
        "POST",
        "/organizations/compare",
        Some(json!({"project":remote,"credential":"injection"})),
        400,
    );
    frame(
        "POST",
        "/project-sync/compare",
        Some(json!({"channel":"independent"})),
        200,
    );
    let reviewed = frame(
        "POST",
        "/organizations/compare",
        Some(json!({"project":remote})),
        200,
    );
    assert_eq!(reviewed["local_revision"], 1);
    assert!(reviewed["artwork_matches"].is_null());
    ws.draw(&["move", "main.json", "harbor", "--x", "9", "--y", "8"]);
    let publish = |revision, allow| {
        json!({"project":remote,"if_revision":revision,"if_access":2,
        "if_head":"empty","allow_history":allow})
    };
    frame(
        "POST",
        "/organizations/publish",
        Some(publish(1, true)),
        409,
    );
    frame(
        "POST",
        "/organizations/publish",
        Some(publish(2, false)),
        422,
    );
    let published = frame(
        "POST",
        "/organizations/publish",
        Some(publish(2, true)),
        200,
    );
    let old_head = published["head"]["token"].as_str().unwrap();
    let scoped = org_cli(&["compare", remote], true);
    assert_eq!(published["head"], scoped["head"]);
    let same = frame(
        "POST",
        "/organizations/compare",
        Some(json!({"project":remote})),
        200,
    );
    assert_eq!(same["artwork_matches"], true);

    ws.draw(&["move", "main.json", "harbor", "--x", "15", "--y", "8"]);
    let new = org_cli(
        &[
            "publish",
            remote,
            "main.json",
            "--if-revision",
            "3",
            "--if-access",
            "2",
            "--if-head",
            old_head,
            "--allow-history",
            "true",
        ],
        true,
    );
    let new_head = new["head"]["token"].as_str().unwrap();
    frame(
        "POST",
        "/organizations/checkout",
        Some(json!({"project":remote,"if_access":2,"if_head":old_head})),
        409,
    );
    let copy = frame(
        "POST",
        "/organizations/checkout",
        Some(json!({"project":remote,"if_access":2,"if_head":new_head})),
        201,
    );
    let id = copy["id"].as_str().unwrap();
    let file = ws.0.join("local").join(id).join("project.json");
    org_cli(
        &[
            "checkout",
            remote,
            "separate.json",
            "--if-access",
            "2",
            "--if-head",
            new_head,
        ],
        true,
    );
    assert_eq!(
        fs::read(file).unwrap(),
        fs::read(ws.0.join("separate.json")).unwrap()
    );
    let persisted = frame("GET", &format!("/projects/{id}/state"), None, 200);
    assert_eq!(persisted["layers"][0]["x"], 15.0);

    let share = |if_access| {
        json!({"project":remote,"recipient_org":recipient,
        "recipient_uid":uid.parse::<u32>().unwrap(),"if_access":if_access})
    };
    frame("POST", "/organizations/grant-read", Some(share(2)), 200);
    frame("POST", "/organizations/revoke-read", Some(share(2)), 409);
    let updated = frame(
        "POST",
        "/organizations/compare",
        Some(json!({"project":remote})),
        200,
    );
    assert_eq!(updated["remote"]["read_grants"][0]["org"], recipient);
    frame("POST", "/organizations/revoke-read", Some(share(3)), 200);
    let audit = frame(
        "POST",
        "/organizations/audit",
        Some(json!({"organization":recipient})),
        200,
    );
    let operations = audit["events"].as_array().unwrap();
    assert!(
        operations
            .iter()
            .any(|event| event["operation"] == "grant-read")
    );
    assert!(
        operations
            .iter()
            .any(|event| event["operation"] == "revoke-read")
    );
}

#[test]
fn studio_photo_dimensions_share_revision_guards_and_png_bytes() {
    use png::{BitDepth, PixelDimensions, Unit};
    let ws = Workspace::new();
    ws.new_project("main.json");
    let studio = ws.serve(&["main.json"]);
    let density = PixelDimensions {
        xppu: 11811,
        yppu: 5906,
        unit: Unit::Meter,
    };
    let png = support::density_png(Some(density), BitDepth::Eight);
    let image = studio.post_png("/import-png", "print-study.png", &png);
    image.assert_status(201);
    let data = image.json();
    let base = data["url"].as_str().unwrap().trim_end_matches('/');
    let inspect = |rev| studio.get(&format!("{base}/photo-dimensions?revision={rev}"));
    let read = inspect(0).json();
    assert_eq!(read["density"]["x_ppu"], 11811);
    assert_eq!(read["density"]["y_ppu"], 5906);
    assert_eq!(read["can_edit_pixels"], true);
    let change = |revision| {
        json!({"revision":revision,"changes":[{"op":"edit_photo_dimensions",
        "edit":{"action":"crop","x":1,"y":1,"width":4,"height":2}}]})
    };
    let apply = format!("{base}/apply");
    studio.post(&apply, change(1)).assert_status(409);
    studio.post(&apply, change(0)).assert_status(200);
    inspect(0).assert_status(409);
    let edited = inspect(1).json();
    assert_eq!(edited["density"], read["density"]);
    assert_eq!(edited["width"], 4.0);
    assert_eq!(edited["height"], 2.0);
    let actual = studio.get(&format!("{base}/export.png?revision=1"));
    actual.assert_status(200);
    let file = studio
        .library
        .join(data["id"].as_str().unwrap())
        .join("project.json");
    let output = ws
        .liris()
        .args([
            "photo",
            "render",
            file.to_str().unwrap(),
            "-",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(actual.body, output.stdout);
    studio
        .post(&format!("{base}/undo"), json!({"revision":1}))
        .assert_status(200);
    assert_eq!(inspect(2).json()["print_mm"], read["print_mm"]);
}

#[test]
fn studio_slide_web_links_use_guarded_snapshot_and_shared_pptx() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_slide","id":"pier","title":"Harbor index"},
                {"op":"edit_slide_links","edit":{"action":"set","slide":"pier","link":{
                    "id":"label","target":{"kind":"text","field":"title","start":0,"end":6},
                    "url":"https://harbor.example.test/index#pier"
                }}}
            ]}),
        )
        .assert_status(200);
    studio
        .get("/slide-links?revision=0&slide=pier")
        .assert_status(409);
    studio.get("/slide-links?revision=1").assert_status(400);
    let active = studio.get("/slide-links?revision=1&slide=pier");
    active.assert_status(200);
    assert_eq!(active.json()["links"][0]["target"]["end"], 6);
    let cli = workspace
        .liris()
        .args([
            "docs",
            "read-slide-links",
            "main.json",
            "pier",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&cli.stdout).unwrap(),
        active.json()
    );
    let studio_pptx = studio.get("/slides.pptx?revision=1&visible=false");
    studio_pptx.assert_status(200);
    let cli_pptx = workspace
        .liris()
        .args([
            "docs",
            "export-slides",
            "main.json",
            "-",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(cli_pptx.status.success());
    assert_eq!(studio_pptx.body, cli_pptx.stdout);
}

#[test]
fn studio_sculpt_detail_upload_and_projection_match_agent_cli() {
    let workspace = Workspace::new();
    fs::write(workspace.0.join("mesh.obj"), support::TRIANGLE_OBJ).unwrap();
    assert!(
        workspace
            .liris()
            .args(["sculpt", "import", "main.json", "mesh.obj"])
            .status()
            .unwrap()
            .success()
    );
    let studio = workspace.serve(&["main.json"]);
    let bake =
        "/sculpt-bake.png?material=Stone&tile=1001&map=detail-normal&frontal=1&rear=0&size=16";
    let source = b"v -12 -12 0.2\nv 12 -12 0.2\nv 0 24 0.2\nvn 0 0.6 0.8\nf 1//1 2//1 3//1\n";
    let upload = |route: &str, body: &[u8]| {
        studio.raw(&format!("POST {route} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {2}\r\nContent-Length: {1}\r\n\r\n", studio.authority, body.len(), if route.starts_with("/clear") { "application/json" } else { "text/plain" }),body)
    };
    studio.get(&format!("{bake}&revision=0")).assert_status(422);
    upload("/set-detail-source?revision=0&name=private%2Fpart", source).assert_status(422);
    let placed = upload("/set-detail-source?revision=0&name=Fine+details", source);
    placed.assert_status(200);
    assert_eq!(placed.json()["source"]["name"], "Fine details");
    studio.get(&format!("{bake}&revision=0")).assert_status(409);
    let response = studio.get(&format!("{bake}&revision=1"));
    response.assert_status(200);
    assert!(response.headers.contains("x-liris-bake-coverage:"));
    let output = workspace
        .liris()
        .args([
            "sculpt",
            "bake",
            "main.json",
            "-",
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
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, response.body);
    upload("/clear-detail-source?revision=0", b"{}").assert_status(409);
    upload("/clear-detail-source?revision=1", b"{}").assert_status(200);
    assert!(
        studio.get("/state").json()["sculpt"]
            .get("bake_source")
            .is_none()
    );
}

#[test]
fn studio_photo_print_layout_shares_guarded_page_and_template_exports() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .get("/photo-print-layout?revision=0")
        .assert_status(200);
    let response = studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_photo","id":"one","name":"One.png","image_data":STANDARD.encode(support::photo_png([70,100,140,255]))},
        {"op":"edit_photo_print","edit":{"action":"set_settings","settings":{"ppi":72}}},
        {"op":"edit_photo_print","edit":{"action":"add_cell","cell":{"id":"card","photo":"one","page":1,
            "rect":{"x":1,"y":1,"width":3,"height":2}}}},
        {"op":"edit_photo_print","edit":{"action":"save_template","id":"folio","name":"Proof"}}
    ]}));
    response.assert_status(200);
    let source = fs::read(&studio.project).unwrap();
    studio
        .get("/photo-print-layout?revision=0")
        .assert_status(409);
    studio.get("/photo-print-layout").assert_status(400);
    let layout = studio.get("/photo-print-layout?revision=1");
    layout.assert_status(200);
    assert_eq!(layout.json()["layout"]["cells"][0]["photo"], "one");
    let template = studio.get("/photo-print-template?revision=1&id=folio");
    template.assert_status(200);
    assert!(
        template.json()["template"]["layout"]["cells"][0]
            .get("photo")
            .is_none()
    );
    studio
        .post("/photo-print-page.png", json!({"revision":0,"page":1}))
        .assert_status(409);
    studio
        .post("/photo-print-page.png", json!({"revision":1,"page":2}))
        .assert_status(422);
    studio
        .post("/photo-print.pdf", json!({"revision":1,"page":1}))
        .assert_status(400);
    for (endpoint, verb, body) in [
        (
            "/photo-print-page.png",
            "render-print-page",
            json!({"revision":1,"page":1}),
        ),
        (
            "/photo-print.pdf",
            "export-print-layout",
            json!({"revision":1}),
        ),
    ] {
        let rendered = studio.post(endpoint, body);
        rendered.assert_status(200);
        let output = workspace
            .liris()
            .args(["photo", verb, "main.json", "-", "--if-revision", "1"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(rendered.body, output.stdout);
    }
    assert_eq!(fs::read(&studio.project).unwrap(), source);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"remove_photo","id":"one"}]}),
        )
        .assert_status(200);
    let after = studio.get("/photo-print-layout?revision=2").json();
    assert!(after["layout"]["cells"][0].get("photo").is_none());
}

#[test]
fn studio_photo_contact_sheet_guards_revision_and_shares_cli_outputs() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_photo","id":"first","name":"First.png","image_data":STANDARD.encode(support::photo_png([11,81,101,255]))},
        {"op":"add_photo","id":"second","name":"Second.png","image_data":STANDARD.encode(support::photo_png([155,81,49,255]))}
    ]})).assert_status(200);
    let saved = fs::read(&studio.project).unwrap();
    let options = json!({"photos":["second","first"],"paper":"a4","columns":1,"rows":1});
    let plan = studio.post(
        "/preview-photo-contact-sheet",
        json!({"revision":1,"options":options}),
    );
    plan.assert_status(200);
    assert_eq!(
        plan.json()["plan"]["pages"][0]["pictures"][0]["id"],
        "second"
    );
    assert_eq!(
        plan.json()["plan"]["pages"][1]["pictures"][0]["id"],
        "first"
    );
    studio
        .post(
            "/render-photo-contact-sheet",
            json!({"revision":0,"options":options,"page":2}),
        )
        .assert_status(409);
    studio
        .post(
            "/export-photo-contact-sheet",
            json!({"revision":0,"options":options}),
        )
        .assert_status(409);
    studio
        .post(
            "/render-photo-contact-sheet",
            json!({"revision":1,"options":options,"page":3}),
        )
        .assert_status(422);
    for (route, verb, mime, page) in [
        (
            "/render-photo-contact-sheet",
            "preview-contact-sheet",
            "image/png",
            Some(2),
        ),
        (
            "/export-photo-contact-sheet",
            "export-contact-sheet",
            "application/pdf",
            None,
        ),
    ] {
        let mut request = json!({"revision":1,"options":options});
        if let Some(page) = page {
            request["page"] = json!(page);
        }
        let download = studio.post_with_read_timeout(route, request, Duration::from_secs(30));
        download.assert_status(200);
        assert!(download.headers.contains(mime));
        let mut cli = workspace.liris();
        cli.args([
            "photo",
            verb,
            "main.json",
            "-",
            "--photos",
            "second,first",
            "--paper",
            "a4",
            "--columns",
            "1",
            "--rows",
            "1",
            "--if-revision",
            "1",
        ]);
        if page.is_some() {
            cli.args(["--page", "2"]);
        }
        let result = cli.output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(download.body, result.stdout);
    }
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
}

#[test]
fn studio_named_versions_follow_write_guards_and_shared_project_history() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let endpoint = "/project-version";
    studio
        .post(
            endpoint,
            json!({"revision":0,"edit":{"action":"create","id":"first","name":"First"}}),
        )
        .assert_status(200);
    let saved = fs::read(&studio.project).unwrap();
    studio
        .post(
            endpoint,
            json!({"revision":0,"edit":{"action":"delete","id":"first","confirm":true}}),
        )
        .assert_status(409);
    studio
        .post(
            endpoint,
            json!({"revision":1,"edit":{"action":"replace","id":"first","confirm":false}}),
        )
        .assert_status(422);
    studio
        .post(endpoint, json!({"edit":{"action":"restore","id":"first"}}))
        .assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
    let list = studio.get("/project-versions?revision=1");
    list.assert_status(200);
    assert_eq!(list.json()["versions"][0]["name"], "First");
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"create","id":"mark","kind":"rectangle","x":1,"y":1,"width":5,"height":5}
            ]}),
        )
        .assert_status(200);
    studio
        .post(
            endpoint,
            json!({"revision":2,"edit":{"action":"restore","id":"first"}}),
        )
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"], json!([]));
    studio
        .post("/undo", json!({"revision":3}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["layers"][0]["id"], "mark");
    assert_eq!(
        studio.get("/project-versions?revision=4").json()["versions"][0]["id"],
        "first"
    );
}

#[test]
fn studio_viewport_bounds_share_cli_world_coordinates_and_reject_stale_reads() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post("/apply", json!({"revision":0,"changes":[
            {"op":"create","id":"outside","kind":"rectangle","x":-1100.0,"y":-450.0,"width":360,"height":280}
        ]}))
        .assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    studio
        .get("/view-bounds?revision=0&target=all")
        .assert_status(409);
    studio
        .get("/view-bounds?revision=1&target=selection:missing")
        .assert_status(400);
    studio.get("/view-bounds?target=all").assert_status(400);
    let response = studio.get("/view-bounds?revision=1&board=main&target=all");
    response.assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "canvas",
            "view-bounds",
            "main.json",
            "all",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(
        response.json(),
        serde_json::from_slice::<Value>(&cli.stdout).unwrap()
    );
    assert_eq!(fs::read(studio.project).unwrap(), before);
}

#[test]
fn clipboard_selection_studio_requires_reviewed_revision_and_shares_preview_plan() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"create","id":"shape","kind":"rectangle","x":10,"y":20,"width":30,"height":40},
        {"op":"select","id":"shape"},
    ]})).assert_status(200);
    let original = fs::read(&studio.project).unwrap();
    studio
        .post("/copy-selection", json!({"revision":0}))
        .assert_status(409);
    let copied = studio.post("/copy-selection", json!({"revision":1}));
    copied.assert_status(200);
    let bundle = copied.json();
    assert_eq!(bundle["format"], "liris-selection");
    let options = json!({"revision":1,"offset":[0,8],"selection":bundle});
    let preview = studio.post("/preview-paste", options.clone());
    preview.assert_status(200);
    assert_eq!(preview.json()["bounds"], json!([10.0, 28.0, 30.0, 40.0]));
    assert_eq!(fs::read(&studio.project).unwrap(), original);
    let saved = studio.post("/paste-selection", options.clone());
    saved.assert_status(200);
    assert_eq!(saved.json(), preview.json());
    studio.post("/paste-selection", options).assert_status(409);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["layers"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn studio_sketch_array_commit_inherits_revision_and_exports_live_geometry() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let changes = json!([
        {"op":"edit_sketch","edit":{"action":"init","unit":"mm"}},
        {"op":"edit_sketch","edit":{"action":"add_entity","id":"bore","layer":"drawing","geometry":{"kind":"circle","center":[0,0],"radius":2}}},
        {"op":"edit_sketch","edit":{"action":"detail","edit":{"action":"set_block","id":"module","spec":{"name":"Module","base":[0,0],"members":["bore"]}}}},
        {"op":"edit_sketch","edit":{"action":"detail","edit":{"action":"set_array","id":"arc","spec":{
            "block":"module","layer":"drawing","at":[20,0],"pattern":{"kind":"polar","center":[0,0],"count":3,"sweep":90,"rotate":false}
        }}}}
    ]);
    studio
        .post("/apply", json!({"revision":0,"changes":changes}))
        .assert_status(200);
    studio
        .post("/apply", json!({"revision":0,"changes":changes}))
        .assert_status(409);
    let state = studio.get("/state").json();
    assert_eq!(state["sketch"]["resolved_details"][0]["kind"], "array");
    assert_eq!(
        state["sketch"]["resolved_details"][0]["shapes"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let svg = studio.get("/sketch.svg?revision=1");
    svg.assert_status(200);
    assert!(String::from_utf8(svg.body).unwrap().contains("array-arc"));
}

#[test]
fn studio_timeline_markers_share_revision_guards_and_csv_bytes() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"set_timeline","fps":24,"frames":20},
                {"op":"edit_timeline_marker","edit":{"action":"add","marker":{
                    "id":"range","kind":"range","start":12,"end":16,"name":"Pylon review"
                }}}
            ]}),
        )
        .assert_status(200);
    studio.get("/markers.csv?revision=0").assert_status(409);
    let csv = studio.get("/markers.csv?revision=1");
    csv.assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "video",
            "export-markers",
            "main.json",
            "-",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(cli.status.success());
    assert_eq!(csv.body, cli.stdout);
    let before = studio.get("/state").json();
    assert_eq!(before["timeline_markers"][0]["end"], 16);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"edit_timeline_marker","edit":{"action":"delete","id":"range"}}
            ]}),
        )
        .assert_status(409);
    assert_eq!(studio.get("/state").json(), before);
}

#[test]
fn path_simplification_studio_preview_matches_cli_and_apply() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"create","id":"ink","kind":"path","x":10,"y":20,"width":20,"height":10,"fill":"none","d":"M 0 0 L 10 0.2 L 20 0"}
    ]})).assert_status(200);
    let original = fs::read(&studio.project).unwrap();
    let options = json!({"revision":1,"id":"ink","options":{"tolerance":0.5}});
    let preview = studio.post("/preview-simplify-path", options.clone());
    preview.assert_status(200);
    let cli = workspace
        .liris()
        .args([
            "draw",
            "preview-simplify-path",
            "main.json",
            "ink",
            "--tolerance",
            "0.5",
            "--if-revision",
            "1",
        ])
        .output()
        .unwrap();
    assert!(
        cli.status.success(),
        "{}",
        String::from_utf8_lossy(&cli.stderr)
    );
    assert_eq!(
        preview.json(),
        serde_json::from_slice::<Value>(&cli.stdout).unwrap()
    );
    studio
        .post(
            "/simplify-path",
            json!({"revision":0,"id":"ink","options":{"tolerance":0.5}}),
        )
        .assert_status(409);
    studio
        .post(
            "/simplify-path",
            json!({"id":"ink","options":{"tolerance":0.5}}),
        )
        .assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), original);
    studio.post("/simplify-path", options).assert_status(200);
    assert_eq!(
        studio.get("/state").json()["layers"][0]["d"],
        "M 0 0 L 20 0"
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["layers"][0]["d"],
        "M 0 0 L 10 0.2 L 20 0"
    );
}

#[test]
fn studio_pivot_controls_create_details_atomically_with_revision_checks() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let state = || studio.get("/state").json();
    studio.post("/apply", json!({"revision":0,"changes":[
        {"op":"add_sheet","id":"data"},
        {"op":"set_range","sheet":"data","start":"A1","values":[["District","Quarter","Paid"],["Alpha","Q1",3],["Beta","Q2",4],["Beta","Q1","=C3+4"],["Zulu","Q1",10]]},
        {"op":"add_pivot","sheet":"data","id":"rollup","range":"A1:C5","at":"F2","rows":"District","columns":"Quarter","values":"Paid",
            "row_items":["alpha","Beta"],"row_sort":"total-desc","column_sort":"label-desc","grand_totals":"columns"}
    ]})).assert_status(200);
    let before = state();
    let bytes = fs::read(&studio.project).unwrap();
    let sheet = &before["docs"]["sheets"][0];
    assert_eq!(sheet["pivots"][0]["output_range"], "F2:H6");
    assert_eq!(sheet["cells"]["F4"]["value"], "Beta");
    assert_eq!(sheet["cells"]["G3"]["value"], "Q2");
    assert_eq!(sheet["cells"]["H6"]["value"].as_f64(), Some(11.0));

    let show = json!({"op":"show_pivot_details","sheet":"data","id":"rollup","cell":"H4","into":"detail","name":"Behind Beta"});
    studio
        .post("/apply", json!({"revision":0,"changes":[show]}))
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_cell","sheet":"data","cell":"B4","input":"Q9"},
                show
            ]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), bytes);
    assert_eq!(state(), before);

    studio
        .post("/apply", json!({"revision":1,"changes":[show]}))
        .assert_status(200);
    let shown = state();
    let details = &shown["docs"]["sheets"][0];
    assert_eq!(details["id"], "detail");
    assert_eq!(details["name"], "Behind Beta");
    assert_eq!(details["cells"]["C2"]["input"], "8");
    assert_eq!(shown["docs"]["sheets"][1], *sheet);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(state()["docs"], before["docs"]);
}

#[test]
fn studio_docs_paragraph_comparison_verifies_inline_plan_and_disjoint_choices() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_paragraph","id":"p","text":"red keep blue end"},
        {"op":"add_paragraph","id":"tail","text":"Tail note"},
        {"op":"add_comment","id":"span","paragraph":"p","author":"Pat","text":"keep anchor","start":4,"end":8}
    ]})).assert_status(200);
    let source = STANDARD.encode("amber keep green end!\nTail added");
    let base = json!({"revision":1,"format":"txt","source":source,"granularity":"character"});
    let response = studio.post("/compare-docs", base.clone());
    response.assert_status(200);
    let view = response.json();
    let mut update = base;
    update["plan"] = view["plan"].clone();
    update["changes"] = json!([1]);
    update["inline"] =
        json!({"plan":view["inline_plan"],"spans":[{"change":1,"span":1},{"change":1,"span":3}]});
    let bytes = fs::read(&studio.project).unwrap();
    studio
        .post("/accept-docs-comparison", update.clone())
        .assert_status(422);
    update["changes"] = json!([2]);
    let mut wrong = update.clone();
    wrong["inline"]["plan"] = json!("0".repeat(64));
    studio
        .post("/accept-docs-comparison", wrong)
        .assert_status(422);
    let mut stale = update.clone();
    stale["revision"] = json!(0);
    studio
        .post("/accept-docs-comparison", stale)
        .assert_status(409);
    assert_eq!(fs::read(&studio.project).unwrap(), bytes);
    studio
        .post("/accept-docs-comparison", update)
        .assert_status(200);
    let result = studio.get("/state").json();
    assert_eq!(
        result["docs"]["paragraphs"][0]["text"],
        "amber keep blue end!"
    );
    assert_eq!(result["docs"]["paragraphs"][1]["text"], "Tail added");
    assert_eq!(
        result["docs"]["review"]["comments"][0]["anchor"]["start"],
        6
    );
    assert_eq!(result["docs"]["review"]["comments"][0]["anchor"]["end"], 10);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["docs"]["paragraphs"][0]["text"],
        "red keep blue end"
    );
}

#[test]
fn studio_docs_paragraph_comparison_guards_reviewed_selections_and_preserves_conflicts() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let state = || studio.get("/state").json();
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_paragraph","id":"intro","text":"North"},
        {"op":"add_paragraph","id":"middle","text":"Ridge"},
        {"op":"add_paragraph","id":"end","text":"Camp 🍎"},
        {"op":"propose_paragraph","id":"draft","paragraph":"intro","author":"Jen","text":"North route"}
    ]})).assert_status(200);
    let before = state();
    let saved = fs::read(&studio.project).unwrap();
    let source = STANDARD.encode("South\nRidge\nCamp 🍐\nShelter");
    let preview = studio.post(
        "/compare-docs",
        json!({"revision":1,"format":"txt","source":source,"granularity":"character"}),
    );
    preview.assert_status(200);
    let plan = preview.json();
    assert_eq!(plan["revision"], 1);
    assert_eq!(plan["changes"][0]["blocked"], true);
    assert_eq!(
        plan["changes"][1]["text_changes"][0]["original"]["text"],
        "🍎"
    );
    assert_eq!(plan["changes"][2]["kind"], "insert");
    assert_eq!(fs::read(&studio.project).unwrap(), saved);

    let request = |revision, digest: &Value, choices: Value, text: &str| json!({"revision":revision,"format":"txt","source":text,"granularity":"character","plan":digest,"changes":choices});
    studio
        .post(
            "/accept-docs-comparison",
            request(0, &plan["plan"], json!([2]), &source),
        )
        .assert_status(409);
    studio
        .post(
            "/accept-docs-comparison",
            request(1, &plan["plan"], json!([1, 2]), &source),
        )
        .assert_status(422);
    studio
        .post(
            "/accept-docs-comparison",
            request(
                1,
                &plan["plan"],
                json!([2]),
                &STANDARD.encode("South\nRidge\nCamp 🍇\nShelter"),
            ),
        )
        .assert_status(422);
    studio
        .post(
            "/accept-docs-comparison",
            request(1, &plan["plan"], Value::Null, &source),
        )
        .assert_status(400);
    studio
        .post(
            "/compare-docs",
            json!({"revision":1,"format":"native","source":STANDARD.encode(&saved)}),
        )
        .assert_status(422);
    studio
        .post(
            "/compare-docs",
            json!({"revision":1,"format":"docx","source":STANDARD.encode(b"bad package")}),
        )
        .assert_status(400);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);

    let result = studio.post(
        "/accept-docs-comparison",
        request(1, &plan["plan"], json!([2, 3]), &source),
    );
    result.assert_status(200);
    assert_eq!(result.json()["revision"], 2);
    let accepted = state();
    assert_eq!(accepted["docs"]["paragraphs"][0]["text"], "North");
    assert_eq!(accepted["docs"]["paragraphs"][2]["id"], "end");
    assert_eq!(accepted["docs"]["paragraphs"][2]["text"], "Camp 🍐");
    assert_eq!(accepted["docs"]["paragraphs"][3]["text"], "Shelter");
    assert_eq!(accepted["docs"]["review"], before["docs"]["review"]);
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(state()["docs"], before["docs"]);
}

#[test]
fn studio_range_list_validation_options_guard_revision_and_destination() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"add_sheet","id":"orders","name":"Orders"},
        {"op":"add_sheet","id":"stock","name":"Stock"},
        {"op":"set_range","sheet":"stock","start":"A1","values":[["Ready"],["Hold"],[12]]},
        {"op":"set_list_validation","sheet":"orders","range":"A1:A3","source":{"sheet":"stock","range":"A1:A3"}}
    ]})).assert_status(200);
    let url = "/list-validation-options?revision=1&sheet=orders&cell=A1";
    let response = studio.get(url);
    response.assert_status(200);
    assert_eq!(response.json()["revision"], 1);
    assert_eq!(
        response.json()["choices"],
        json!([
            {"value":"Ready","input":"'Ready"},
            {"value":"Hold","input":"'Hold"},
            {"value":"12","input":"12"}
        ])
    );
    studio
        .get("/list-validation-options?revision=0&sheet=orders&cell=A1")
        .assert_status(409);
    studio
        .get("/list-validation-options?revision=1&sheet=orders&cell=A1&cell=A2")
        .assert_status(400);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[
                {"op":"set_cell","sheet":"stock","cell":"A1","input":"Sent"}
            ]}),
        )
        .assert_status(200);
    studio.get(url).assert_status(409);
    let updated = studio
        .get("/list-validation-options?revision=2&sheet=orders&cell=A1")
        .json();
    assert_eq!(updated["choices"][0]["value"], "Sent");
    assert_eq!(updated["sheet"], "orders");
    assert_eq!(updated["cell"], "A1");
}

#[test]
fn frame_rate_studio_guards_fraction_input_and_persists_numeric_timeline() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":"30000/1001","frames":24}]}),
        )
        .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(
        state["timeline_clock"],
        json!({"numerator":30000,"denominator":1001})
    );
    assert!(state["timeline"]["fps"].is_number());
    let saved = fs::read(&studio.project).unwrap();
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":"2997/100","frames":24}]}),
        )
        .assert_status(409);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"set_timeline","fps":"30000/0","frames":24}]}),
        )
        .assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), saved);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"set_timeline","fps":"29.97","frames":25}]}),
        )
        .assert_status(200);
    assert_eq!(
        studio.get("/state").json()["timeline_clock"],
        json!({"numerator":2997,"denominator":100})
    );
}

#[test]
fn studio_command_finder_shares_canonical_metadata_and_is_read_only() {
    let workspace = Workspace::new();
    workspace.new_project("finder.json");
    let studio = workspace.serve(&["finder.json"]);
    let original = fs::read(&studio.project).unwrap();
    let search = |path: &str| studio.get(path).json();

    for name in [
        "audio", "canvas", "docs", "draw", "photo", "sculpt", "video",
    ] {
        let page = search(&format!("/commands?workspace={name}"));
        assert_eq!(page["workspace"], name);
        let rows = page["commands"].as_array().unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row["workspace"] == name));
        assert_eq!(rows[0]["rank"], 1);
        let offset = page["next_offset"].as_u64().unwrap();
        let next = search(&format!("/commands?workspace={name}&offset={offset}"));
        assert_eq!(next["commands"][0]["rank"], offset + 1);
        assert_ne!(rows[0]["verb"], next["commands"][0]["verb"]);
    }

    let exact = search("/commands?workspace=docs&query=read%20table");
    assert_eq!(exact["commands"][0]["verb"], "read-table");
    let photo = search("/commands?query=Photo+library");
    let row = &photo["commands"][0];
    assert_eq!(row["workspace"], "photo");
    assert_eq!(row["verb"], "photos");
    assert_eq!(row["studio"]["control"], "photo-library");
    let cli = workspace
        .liris()
        .args(["commands", "--workspace", "photo", "--limit", "100"])
        .output()
        .unwrap();
    assert!(cli.status.success());
    let cli: Value = serde_json::from_slice(&cli.stdout).unwrap();
    let metadata = cli["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["verb"] == "photos")
        .unwrap();
    assert_eq!(row["syntax"], metadata["syntax"]);
    assert_eq!(row["example"], metadata["example"]);
    assert!(metadata.get("studio").is_none());
    assert!(metadata.get("rank").is_none());

    let deletion = search("/commands?workspace=photo&query=remove%20photo");
    assert_eq!(deletion["commands"][0]["verb"], "remove-photo");
    assert!(deletion["commands"][0].get("studio").is_none());
    assert_eq!(search("/commands?query=utterly-nonexistent")["count"], 0);
    for invalid in [
        "/commands?workspace=secret",
        "/commands?workspace=docs&workspace=draw",
        "/commands?query=%zz",
        "/commands?offset=-1",
        "/commands?execute=draw",
    ] {
        assert_eq!(studio.get(invalid).status, 400, "{invalid}");
    }
    assert_ne!(
        studio
            .post("/commands", json!({"verb":"remove-photo"}))
            .status,
        200
    );
    assert_eq!(fs::read(&studio.project).unwrap(), original);
}

#[test]
fn studio_layer_comp_exports_match_guarded_cli_and_reject_unsafe_collisions() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let photo = |args: &[&str]| workspace.liris().arg("photo").args(args).output().unwrap();
    let ok = |args: &[&str]| {
        let output = photo(args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let revision = || ok(&["layer-comps", "main.json"])["revision"].to_string();
    let edit = |value: Value| {
        ok(&[
            "edit-layer-comps",
            "main.json",
            &value.to_string(),
            "--if-revision",
            &revision(),
        ])
    };
    fs::write(
        workspace.0.join("image.png"),
        support::clone_png_row(&[[15, 50, 95, 255]; 4]),
    )
    .unwrap();
    ok(&[
        "place",
        "main.json",
        "ink",
        "image.png",
        "--x",
        "2",
        "--y",
        "1",
    ]);
    ok(&[
        "place",
        "main.json",
        "accent",
        "image.png",
        "--x",
        "8",
        "--y",
        "2",
    ]);
    edit(json!({"action":"capture","id":"first","name":"../First","comment":"A proof"}));
    ok(&["set", "main.json", "ink", "--opacity", "0.5"]);
    edit(json!({"action":"capture","id":"second","name":"Second"}));
    ok(&["delete", "main.json", "accent"]);
    ok(&[
        "place",
        "main.json",
        "support",
        "image.png",
        "--x",
        "18",
        "--y",
        "5",
    ]);
    ok(&["group", "main.json", "parent", "ink", "support"]);

    let options = json!({"ids":["second","first"],"prefix":"../unsafe/path","format":"png"});
    let params = options.to_string();
    let current = revision();
    let project = workspace.0.join("main.json");
    let before = fs::read(&project).unwrap();
    let planned = ok(&[
        "plan-layer-comp-export",
        "main.json",
        "--if-revision",
        &current,
        "--options",
        &params,
    ]);
    let files = planned["files"].as_array().unwrap();
    assert_eq!(files[0]["id"], "first");
    assert_eq!(files[1]["id"], "second");
    assert_eq!(files[0]["report"]["missing"], json!(["accent"]));
    assert_eq!(files[0]["report"]["position_skipped"], json!(["ink"]));
    for entry in files {
        let name = entry["filename"].as_str().unwrap();
        assert!(name.ends_with(".png"));
        assert!(!name.starts_with('.'));
        assert!(!name.contains(['/', '\\', ':']));
        assert_eq!(std::path::Path::new(name).components().count(), 1);
    }
    let output = ok(&[
        "export-layer-comps",
        "main.json",
        "--if-revision",
        &current,
        "--directory",
        "images",
        "--options",
        &params,
    ]);
    assert_eq!(output["files"], planned["files"]);
    let argument = [
        "export-layer-comps",
        "main.json",
        "--if-revision",
        &current,
        "--zip",
        "-",
        "--options",
        &params,
    ];
    let stdout = photo(&argument);
    assert!(
        stdout.status.success(),
        "{}",
        String::from_utf8_lossy(&stdout.stderr)
    );
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&stdout.stdout)).unwrap();
    assert_eq!(zip.len(), 2);
    for (index, entry) in files.iter().enumerate() {
        let name = entry["filename"].as_str().unwrap();
        let mut member = zip.by_index(index).unwrap();
        assert_eq!(member.name().unwrap(), name);
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut member, &mut bytes).unwrap();
        assert_eq!(
            bytes,
            fs::read(workspace.0.join("images").join(name)).unwrap()
        );
    }
    let studio = workspace.serve(&["main.json"]);
    let body = |output, options| json!({"revision":current.parse::<u64>().unwrap(),"options":options,"output":output});
    let plan = studio.post("/export-layer-comps", body("plan", options.clone()));
    plan.assert_status(200);
    assert_eq!(plan.json()["files"], planned["files"]);
    let zipped = studio.post("/export-layer-comps", body("zip", options.clone()));
    zipped.assert_status(200);
    assert_eq!(zipped.body, stdout.stdout);
    let single = studio.post(
        "/export-layer-comps",
        body("image", json!({"ids":["first"],"prefix":"../unsafe/path"})),
    );
    single.assert_status(200);
    assert_eq!(
        single.body,
        fs::read(
            workspace
                .0
                .join("images")
                .join(files[0]["filename"].as_str().unwrap())
        )
        .unwrap()
    );
    let stale = studio.post("/export-layer-comps", json!({"revision":0,"output":"zip"}));
    stale.assert_status(409);
    assert_eq!(fs::read(&project).unwrap(), before);

    fs::write(workspace.0.join("held.zip"), b"existing ZIP").unwrap();
    let refused = photo(&[
        "export-layer-comps",
        "main.json",
        "--if-revision",
        &current,
        "--zip",
        "held.zip",
    ]);
    assert!(!refused.status.success());
    assert_eq!(
        fs::read(workspace.0.join("held.zip")).unwrap(),
        b"existing ZIP"
    );
    let refused = photo(&[
        "export-layer-comps",
        "main.json",
        "--if-revision",
        &current,
        "--directory",
        "images",
    ]);
    assert!(!refused.status.success());
    assert_eq!(fs::read_dir(workspace.0.join("images")).unwrap().count(), 2);

    for (a, b) in [
        ("Harbor", "harbor"),
        ("Écran", "E\u{301}cran"),
        ("Straße", "STRASSE"),
    ] {
        edit(json!({"action":"set_options","id":"first","name":a}));
        edit(json!({"action":"set_options","id":"second","name":b}));
        let refused = photo(&[
            "export-layer-comps",
            "main.json",
            "--if-revision",
            &revision(),
            "--directory",
            "collision",
            "--options",
            r#"{"index":false,"comments":false}"#,
        ]);
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("filename collision"));
        assert!(!workspace.0.join("collision").exists());
    }
    let unknown = photo(&[
        "plan-layer-comp-export",
        "main.json",
        "--if-revision",
        &revision(),
        "--options",
        r#"{"ids":["first","unknown"]}"#,
    ]);
    assert!(!unknown.status.success());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(workspace.0.join("images"), workspace.0.join("linked-dir"))
            .unwrap();
        let refused = photo(&[
            "export-layer-comps",
            "main.json",
            "--if-revision",
            &revision(),
            "--directory",
            "linked-dir",
        ]);
        assert!(!refused.status.success());
        assert_eq!(fs::read_dir(workspace.0.join("images")).unwrap().count(), 2);
    }
    ok(&["set", "main.json", "ink", "--locked", "true"]);
    let refused = photo(&[
        "export-layer-comps",
        "main.json",
        "--if-revision",
        &revision(),
        "--directory",
        "locked",
    ]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("locked"));
    assert!(!workspace.0.join("locked").exists());
}

#[test]
fn studio_saved_artwork_views_share_revision_guards_and_png_proof() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.get("/artwork-views?revision=0").assert_status(200);
    let edit = json!({"action":"add","name":"Proof + edge","board":"main",
        "area":{"kind":"rect","bounds":{"x":-10,"y":-5,"width":80,"height":40}}});
    studio
        .post("/edit-artwork-view", json!({"revision":0,"edit":edit}))
        .assert_status(200);
    let before = fs::read(workspace.0.join("main.json")).unwrap();
    assert_eq!(
        studio.get("/artwork-views?revision=1").json()["views"][0]["center"],
        json!({"x":30.0,"y":15.0})
    );
    let png = studio.get("/artwork-view.png?revision=1&name=Proof+%2B+edge");
    png.assert_status(200);
    assert_eq!(&png.body[16..24], &[0, 0, 0, 80, 0, 0, 0, 40]);
    workspace.draw(&[
        "proof-artwork-view",
        "main.json",
        "Proof + edge",
        "proof.png",
        "--if-revision",
        "1",
    ]);
    assert_eq!(png.body, fs::read(workspace.0.join("proof.png")).unwrap());
    studio.get("/artwork-views?revision=0").assert_status(409);
    studio
        .get("/artwork-view.png?revision=0&name=Proof+%2B+edge")
        .assert_status(409);
    studio
        .get("/artwork-view.png?revision=1&name=missing")
        .assert_status(400);
    studio
        .post(
            "/edit-artwork-view",
            json!({"revision":0,"edit":{"action":"remove","name":"Proof + edge"}}),
        )
        .assert_status(409);
    assert_eq!(fs::read(workspace.0.join("main.json")).unwrap(), before);
}

#[test]
fn studio_idml_tables_share_guarded_preflight_and_round_trip() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let post = |path: &str, data: &[u8]| {
        studio.raw(&format!(
            "POST {path} HTTP/1.1\r\nHost: {0}\r\nOrigin: http://{0}\r\nContent-Type: {2}\r\nX-Liris-Filename: Tide.idml\r\nContent-Length: {1}\r\n\r\n",
            studio.authority, data.len(), support::idml::MEDIA
        ),data)
    };
    let fixture = support::idml::table_fixture(None);
    let original = fs::read(&studio.project).unwrap();
    let inspected = post("/inspect-idml", &fixture);
    inspected.assert_status(200);
    assert_eq!(inspected.json()["report"]["tables"], 1);
    post("/place-idml?revision=1", &fixture).assert_status(409);
    let invalid = support::idml::table_fixture(Some(("RowSpan=\"2\"", "RowSpan=\"9\"")));
    post("/place-idml?revision=0&allow_loss=true", &invalid).assert_status(422);
    assert_eq!(fs::read(&studio.project).unwrap(), original);
    post("/place-idml?revision=0", &fixture).assert_status(200);
    let exported = studio.get("/export.idml?revision=1");
    exported.assert_status(200);
    assert_eq!(
        post("/inspect-idml", &exported.body).json()["report"]["tables"],
        1
    );
    studio
        .post("/undo", json!({"revision":1}))
        .assert_status(200);
    assert!(studio.get("/state").json()["publication"].is_null());
}

#[test]
fn studio_scene_detection_preview_checks_revision_and_serves_original_cut_images() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"set_timeline","fps":24,"frames":18}]}),
        )
        .assert_status(200);
    let before = support::photo_png([25, 56, 175, 255]);
    let after = support::photo_png([190, 42, 20, 255]);
    let third = support::photo_png([32, 172, 62, 255]);
    let images: Vec<_> = (0..18)
        .map(|index| {
            let png = if index < 8 {
                &before
            } else if index < 14 {
                &after
            } else {
                &third
            };
            json!({"name":format!("take-{index:02}.png"),
                "png":STANDARD.encode(png)})
        })
        .collect();
    studio
        .post(
            "/place-sequence",
            json!({"revision":1,"id":"take","frames":images}),
        )
        .assert_status(200);
    let file = fs::read(&studio.project).unwrap();
    let options = json!({"layer":"take"});
    let request = json!({"revision":2,"options":options});
    let response = studio.post("/preview-scene-detection", request);
    response.assert_status(200);
    let result = response.json();
    assert_eq!(result["plan"]["cuts"][0]["frame"], 8);
    assert_eq!(result["plan"]["cuts"][1]["frame"], 14);
    for (side, pixels) in [
        ("before_asset", [25, 56, 175, 255]),
        ("after_asset", [190, 42, 20, 255]),
    ] {
        let id = result["plan"]["cuts"][0][side].as_str().unwrap();
        let raw = studio.get(&format!("/assets/{id}.png"));
        raw.assert_status(200);
        let decoded = resvg::tiny_skia::Pixmap::decode_png(&raw.body).unwrap();
        assert_eq!(&decoded.data()[..4], &pixels);
    }
    assert_eq!(
        workspace
            .liris()
            .args([
                "video",
                "preview-scene-detection",
                "main.json",
                &options.to_string(),
                "--if-revision",
                "2"
            ])
            .output()
            .map(|output| serde_json::from_slice::<Value>(&output.stdout).unwrap())
            .unwrap(),
        result
    );
    assert_eq!(fs::read(&studio.project).unwrap(), file);
    studio
        .post(
            "/preview-scene-detection",
            json!({"revision":1,"options":options}),
        )
        .assert_status(409);
    let edit = json!({"options":options,"cuts":[8],"output":"markers"});
    studio
        .post("/apply-scene-detection", json!({"revision":1,"edit":edit}))
        .assert_status(409);
    studio
        .post("/apply-scene-detection", json!({"revision":2,"edit":edit}))
        .assert_status(200);
    let state = studio.get("/state").json();
    assert_eq!(state["timeline_markers"][0]["start"], 8);
    assert_eq!(state["timeline_markers"][0]["comment"], "Source frame 8");
    assert_eq!(state["timeline_markers"].as_array().unwrap().len(), 1);
    assert_eq!(state["layers"].as_array().unwrap().len(), 1);
}

#[test]
fn studio_split_preview_is_read_only_and_stale_edits_conflict() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[
                {"op":"add_sheet","id":"labels"},
                {"op":"set_cell","sheet":"labels","cell":"A1","input":"京都•009•=2+1"}
            ]}),
        )
        .assert_status(200);
    let initial = studio.get("/state").json();
    let query = "/preview-split-column?revision=1&sheet=labels&range=A1&separator=%E2%80%A2";
    let preview = studio.get(query);
    preview.assert_status(200);
    assert_eq!(preview.json()["rows"], json!([["京都", "009", "=2+1"]]));
    assert_eq!(studio.get("/state").json(), initial);
    let split = json!({"op":"split_column","sheet":"labels","range":"A1","separator":"•"});
    studio
        .post("/apply", json!({"revision":1,"changes":[split]}))
        .assert_status(200);
    studio.get(query).assert_status(409);
    studio
        .post("/apply", json!({"revision":1,"changes":[split]}))
        .assert_status(409);
    let current = studio.get("/state").json();
    assert_eq!(current["docs"]["sheets"][0]["cells"]["C1"]["value"], "=2+1");
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(studio.get("/state").json()["docs"], initial["docs"]);
}

#[test]
fn draw_scene_reads_and_scoped_edits_share_studio_revisions() {
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio.post("/apply",json!({"revision":0,"changes":[
        {"op":"edit_draw_scene","edit":{"action":"create","id":"rise","name":"Rise","frames":3}},
        {"op":"edit_draw_scene","edit":{"action":"create","id":"fade","name":"Fade","frames":4}},
        {"op":"edit_draw_scene","edit":{"action":"edit","id":"fade","changes":[
            {"op":"create","kind":"rectangle","id":"picture","x":1,"y":1,"width":15,"height":12,"fill":"#6731c0"}
        ]}}
    ]})).assert_status(200);
    let state = studio.get("/state").json();
    let preview = studio.get("/draw-scenes?revision=1");
    preview.assert_status(200);
    assert_eq!(preview.json()["scenes"], state["scene_sequence"]["scenes"]);
    let later = studio.get("/draw-scenes?revision=1&id=rise&step=next");
    later.assert_status(200);
    assert_eq!(later.json()["start"], 3);
    studio
        .get("/symbols.svg?revision=1&frame=3")
        .assert_status(200);
    assert_eq!(studio.get("/state").json(), state);
    let edit = json!({"op":"edit_draw_scene","edit":{"action":"reorder","id":"fade","index":0}});
    studio
        .post("/apply", json!({"revision":1,"changes":[edit]}))
        .assert_status(200);
    studio.get("/draw-scenes?revision=1").assert_status(409);
    studio
        .post("/apply", json!({"revision":1,"changes":[edit]}))
        .assert_status(409);
    assert_eq!(
        studio.get("/draw-scenes?revision=2").json()["scenes"][0]["id"],
        "fade"
    );
    studio
        .post("/undo", json!({"revision":2}))
        .assert_status(200);
    assert_eq!(
        studio.get("/draw-scenes?revision=3").json()["scenes"],
        state["scene_sequence"]["scenes"]
    );
}

#[test]
fn studio_extract_pdf_pages_is_a_revision_guarded_read() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    let data = STANDARD.encode(pdf_fixture::two_pages());
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_pdf","data":data}]}),
        )
        .assert_status(200);
    let before = studio.get("/state").json();
    let selected = studio.get("/pdf-extraction?revision=1&pages=page-6%2Cpage-4");
    selected.assert_status(200);
    assert_eq!(selected.json()["pages"][0]["id"], "page-6");
    let pdf = studio.get("/pdf-extracted.pdf?revision=1&pages=page-6%2Cpage-4");
    pdf.assert_status(200);
    assert!(pdf.body.starts_with(b"%PDF"));
    assert_eq!(studio.get("/state").json(), before);
    studio
        .get("/pdf-extraction?revision=0&pages=page-6")
        .assert_status(409);
    studio
        .get("/pdf-extracted.pdf?revision=0&pages=page-6")
        .assert_status(409);
    let private = studio.get("/pdf-extracted.pdf?revision=1&pages=page-6%2Cpage-6");
    assert!(private.status >= 400 && !private.body.starts_with(b"%PDF"));
}

#[test]
fn studio_pdf_placed_text_uses_the_shared_revision_guard_and_is_searchable() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"import_pdf",
        "data":STANDARD.encode(pdf_fixture::two_pages())}]}),
        )
        .assert_status(200);
    let changes = json!([{"op":"edit_pdf","edit":{"kind":"set_page_text","id":"proof",
        "page":"page-4","at":[20,70],"size":12,"text":"Desk review"}}]);
    studio
        .post("/apply", json!({"revision":0,"changes":changes}))
        .assert_status(409);
    studio
        .post("/apply", json!({"revision":1,"changes":changes}))
        .assert_status(200);
    let search = studio.get("/pdf-search?revision=2&query=Desk%20review");
    search.assert_status(200);
    assert_eq!(search.json()["hits"][0]["page"], "page-4");
    let pdf = studio.get("/pdf-export.pdf?revision=2");
    pdf.assert_status(200);
    assert!(pdf.body.starts_with(b"%PDF"));
    let marker = b"4465736B20726576696577";
    assert!(pdf.body.windows(marker.len()).any(|part| part == marker));
}

#[test]
fn studio_photo_master_curve_and_local_color_preview_is_revision_guarded() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"add_photo","id":"frame",
        "name":"Frame","image_data":STANDARD.encode(support::photo_png([72,48,32,255]))}]}),
        )
        .assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    let curve = json!([[0, 0], [0.25, 0.4], [1, 1]]);
    let mask = json!([{"id":"color","name":"color","saturation":-90,"shadows":27,
        "components":[{"kind":"radial","center":[0.5,0.5],"rx":1,"ry":1}]}]);
    let mut request = json!({"revision":0,"id":"frame","master_curve":curve,"masks":mask});
    studio
        .post("/preview-development", request.clone())
        .assert_status(409);
    request["revision"] = json!(1);
    let preview = studio.post("/preview-development", request);
    preview.assert_status(200);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"develop_photo","id":"frame",
        "master_curve":curve,"masks":mask}]}),
        )
        .assert_status(200);
    let saved = studio.post("/export-photo", json!({"revision":2,"id":"frame"}));
    saved.assert_status(200);
    assert_eq!(saved.body, preview.body);
}

#[test]
fn studio_catalog_optics_uses_checked_preview_and_committed_export() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"add_photo","id":"lens","name":"Lens",
        "image_data":STANDARD.encode(support::photo_png([118,118,118,255]))}]}),
        )
        .assert_status(200);
    let before = fs::read(&studio.project).unwrap();
    let optics = json!({"distortion":-35,"vignetting":45});
    studio
        .post(
            "/preview-development",
            json!({"revision":0,"id":"lens","optics":optics}),
        )
        .assert_status(409);
    let review = studio.post(
        "/preview-development",
        json!({"revision":1,"id":"lens","optics":optics}),
    );
    review.assert_status(200);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"develop_photo","id":"lens","optics":optics}]}),
        )
        .assert_status(200);
    let saved = studio.post("/export-photo", json!({"revision":2,"id":"lens"}));
    saved.assert_status(200);
    assert_eq!(review.body, saved.body);
}

#[test]
fn studio_photo_crop_and_full_frame_preview_match_revisioned_exports() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let workspace = Workspace::new();
    workspace.new_project("main.json");
    let studio = workspace.serve(&["main.json"]);
    studio
        .post(
            "/apply",
            json!({"revision":0,"changes":[{"op":"add_photo","id":"frame","name":"Frame",
        "image_data":STANDARD.encode(support::tiny_linear_dng())}]}),
        )
        .assert_status(200);
    let full = studio.post("/export-photo", json!({"revision":1,"id":"frame"}));
    full.assert_status(200);
    let crop = json!({"x":1,"y":0,"width":1,"height":1});
    studio
        .post(
            "/preview-development",
            json!({"revision":0,"id":"frame","crop":crop}),
        )
        .assert_status(409);
    let result = studio.post(
        "/preview-development",
        json!({"revision":1,"id":"frame","crop":crop}),
    );
    result.assert_status(200);
    studio
        .post(
            "/apply",
            json!({"revision":1,"changes":[{"op":"develop_photo","id":"frame","crop":crop}]}),
        )
        .assert_status(200);
    let rendered = studio.post("/export-photo", json!({"revision":2,"id":"frame"}));
    rendered.assert_status(200);
    assert_eq!(result.body, rendered.body);
    let before = fs::read(&studio.project).unwrap();
    let frame = studio.post(
        "/preview-development",
        json!({"revision":2,"id":"frame","crop":{"reset":true}}),
    );
    frame.assert_status(200);
    assert_eq!(frame.body, full.body);
    assert_eq!(fs::read(&studio.project).unwrap(), before);
}
