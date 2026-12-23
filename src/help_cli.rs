//! The text that an agent reads first. It must stay small: a list of all
//! commands with their options costs more than a whole task.

use std::fmt::Write;

use crate::{
    Workspace,
    discovery_cli::{self, summaries},
};

const WIDTH: usize = 100;

pub(crate) const ORDER: [Workspace; 7] = [
    Workspace::Draw,
    Workspace::Canvas,
    Workspace::Photo,
    Workspace::Video,
    Workspace::Audio,
    Workspace::Sculpt,
    Workspace::Docs,
];

struct Guide {
    scope: &'static str,
    /// Commands that work as they are, in an empty folder.
    example: &'static str,
    notes: &'static str,
}

const fn guide(workspace: Workspace) -> Guide {
    match workspace {
        Workspace::Draw => Guide {
            scope: "Illustration and 2D animation",
            example: "\
liris draw new poster.json --width 640 --height 360
liris draw create poster.json rectangle sky --x 0 --y 0 --width 640 --height 360 --fill '#20304a'
liris draw create poster.json ellipse sun --x 260 --y 120 --width 120 --height 120 --fill '#f6b942'
liris draw render poster.json poster.png
liris draw set-timeline poster.json --fps 12 --frames 24
liris draw set-key poster.json sun --frame 0 --y 300
liris draw set-key poster.json sun --frame 23 --y 120
liris draw render poster.json sunrise.gif",
            notes: "\
Coordinates are pixels from the top left. x and y are the top left corner of a layer.
The layer that you add last is in front. `reorder` index 0 is the back.
Paint is #RGB, #RRGGBB or none. --gradient takes JSON, see `describe create`.
A path uses absolute M, L, Q, C and Z commands, relative to the x and y of its layer.
Text needs --font-file with a .ttf or .otf file the first time. The project keeps the font.
@selection stands for the ID of the selected layer.",
        },
        Workspace::Canvas => Guide {
            scope: "Graphic design, UI design, layout and typography",
            example: "\
liris canvas new campaign.json --width 1200 --height 630
liris canvas set-board campaign.json main --name Banner
liris canvas add-board campaign.json story --name Story --x 1300 --y 0 --width 1080 --height 1920
liris draw create campaign.json rectangle back --x 1300 --y 0 --width 1080 --height 1920 --fill '#0f766e'
liris canvas boards campaign.json
liris canvas render campaign.json story.png --board story",
            notes: "\
Artboards share one plane. A layer shows on each artboard that it overlaps.
Coordinates of layers and artboards are pixels on that plane, not on the artboard.
The first artboard has the ID main. Draw shapes with `liris draw` in the same project.
Text needs --font-file with a .ttf or .otf file the first time. The project keeps the font.",
        },
        Workspace::Photo => Guide {
            scope: "Photo editing, RAW development and retouching",
            example: "\
liris photo new picture.json --width 640 --height 360 --background '#dfe7ea' --id base
liris photo paint picture.json base --points '[[80,80],[400,240]]' --size 40 --color '#c2410c'
liris photo add-mask picture.json base
liris photo set-mask picture.json base --density 0.8
liris photo render picture.json picture.png",
            notes: "\
`import` opens a picture as a new project. `place` adds a picture to a project.
`crop` and `resize` change the whole picture. `set` and `transform` change one layer.
`develop` works on photos of the library, which `add-photo` fills.",
        },
        Workspace::Video => Guide {
            scope: "Video editing, compositing and effects",
            example: "\
liris video new clip.json --width 640 --height 360
liris video set-timeline clip.json --fps 24 --frames 72
liris video add-title clip.json opening 'North pier' --start 0 --end 48 --x 40 --y 200 --size 48
liris video set-key clip.json opening --frame 0 --opacity 0
liris video set-key clip.json opening --frame 12 --opacity 1
liris video render clip.json frame.png --frame 24
liris video render clip.json clip.webp",
            notes: "\
Frames count from zero. A span includes its start and excludes its end.
Video, Draw and Photo layers are the same layers. Set a timeline before the first key.
A render to .mp4 needs ffmpeg: `codec-status` tells if Liris finds it.
Sound clips come from `liris audio`. A render to .mp4 or .mov can include them.",
        },
        Workspace::Audio => Guide {
            scope: "Audio editing, music production and mixing",
            example: "\
liris audio new song.json
liris audio set-tempo song.json --bpm 96
liris audio add-pattern song.json beat --bars 1
liris audio add-note song.json beat first --voice kick --start 0
liris audio place-pattern song.json opening --pattern beat --start 0
liris audio bounce song.json song.wav",
            notes: "\
Clips use sample frames: at 48000 Hz, one second is 48000. Patterns use ticks.
A range includes its start and excludes its end.
`read-beat-clock` converts between ticks, bars and samples.",
        },
        Workspace::Sculpt => Guide {
            scope: "3D modeling and materials, CAD and fabrication",
            example: "\
liris sculpt new model.json
liris sculpt edit-scene model.json '{\"operations\":[{\"action\":\"create_primitive\",\"id\":\"box\",\"name\":\"Box\",\"primitive\":{\"kind\":\"box\",\"width\":40,\"height\":15,\"depth\":30},\"unit\":\"cm\"}]}' --if-revision 0
liris sculpt read-scene model.json
liris sculpt render model.json model.png --yaw 35 --pitch 20
liris sculpt export-scene-glb model.json model.glb",
            notes: "\
A scene holds objects. `edit-scene` adds, moves and removes them.
Length is in meters where a command does not name a unit.",
        },
        Workspace::Docs => Guide {
            scope: "Documents, spreadsheets, presentations and PDF",
            example: "\
liris docs new report.json
liris docs add-paragraph report.json title --text 'Harbor plan' --style heading-1
liris docs add-paragraph report.json body --text 'The north pier opens first.'
liris docs export report.json report.docx
liris docs add-sheet report.json costs
liris docs set-cell report.json costs A1 --input '=2*21'
liris docs export report.json costs.csv --sheet costs",
            notes: "\
One project holds paragraphs, sheets and slides.
Paragraphs, sheets and slides have IDs that you choose.
PDF files have their own commands: search for them with `liris find pdf`.",
        },
    }
}

/// `liris help`
pub(crate) fn root() -> String {
    let mut text = String::from(
        "\
Liris edits drawings, layouts, photos, video, sound, 3D models and documents from the shell.
All of them can be in one project file, and every edit can be undone.

FIND A COMMAND
  liris find WORDS...             Search all commands in plain words: liris find fade out music
  liris WORKSPACE help            An example, the main commands and all other names
  liris WORKSPACE describe VERB   Every argument, option and example of one command

WORKSPACES
",
    );
    for workspace in ORDER {
        let count = discovery_cli::verbs(workspace).len();
        let _ = writeln!(
            text,
            "  {:8}{} ({count} commands)",
            workspace.name(),
            guide(workspace).scope
        );
    }
    text.push_str("\nEXAMPLE\n");
    for line in guide(Workspace::Draw).example.lines().take(4) {
        let _ = writeln!(text, "  {line}");
    }
    text.push_str(
        "
HOW IT WORKS
  liris WORKSPACE VERB PROJECT [arguments] [--options]
  - PROJECT is a JSON file. Every workspace can open it: animate in Video what you drew in Draw.
  - You choose the ID of each new layer, clip or artboard.
  - A command prints one line of JSON. An error is JSON on stderr, with exit code 1.
  - Each edit saves the file and adds 1 to its revision. `undo` goes back.
  - `apply` runs many edits from one JSON array, as one revision and one undo step.
  - --if-revision N refuses the edit if somebody changed the file after revision N.
  - Where a command takes a file, - means stdin or stdout.

OTHER COMMANDS
  liris commands       List all commands as data
  liris studio         Open a project in the browser
",
    );
    for (name, summary) in [
        (
            "preferences",
            "Change the editor settings of this machine or a project",
        ),
        ("org", "Share projects through a service on this machine"),
        ("inspect-app", "Compare a layout with a running app"),
    ] {
        let _ = writeln!(text, "  {:21}{summary}", format!("liris {name}"));
    }
    text.push_str("  liris --version\n");
    text
}

/// `liris WORKSPACE help`
pub(crate) fn workspace(workspace: Workspace) -> String {
    let name = workspace.name();
    let guide = guide(workspace);
    let mut text = format!("liris {name}: {}\n\nEXAMPLE\n", guide.scope);
    for line in guide.example.lines() {
        let _ = writeln!(text, "  {line}");
    }
    text.push_str("\nNOTES\n");
    for line in guide.notes.lines() {
        let _ = writeln!(text, "  {line}");
    }

    let verbs = discovery_cli::verbs(workspace);
    // One star is shorter than a second name.
    let label = |verb: &str| {
        let previewed = verbs.contains(format!("preview-{verb}").as_str());
        format!("{verb}{}", if previewed { "*" } else { "" })
    };
    let main = summaries().start(name);
    text.push_str("\nMAIN COMMANDS (* also has preview-NAME, which changes nothing)\n");
    let column = main.iter().map(|verb| verb.len()).max().unwrap_or(0) + 2;
    for verb in main {
        let summary = summaries().get(name, verb).map_or("", |item| item.text);
        let _ = writeln!(text, "  {:column$}{summary}", label(verb));
    }

    let others: Vec<String> = verbs
        .iter()
        .filter(|verb| !main.contains(verb))
        .filter(|verb| {
            verb.strip_prefix("preview-")
                .is_none_or(|verb| !verbs.contains(verb))
        })
        .map(|verb| label(verb))
        .collect();
    text.push_str("\nALL OTHER COMMANDS\n");
    let mut width = 0;
    for verb in others {
        if width == 0 || width + 1 + verb.len() > WIDTH {
            text.push_str(if width == 0 { "  " } else { "\n  " });
            width = 2;
        } else {
            text.push(' ');
            width += 1;
        }
        text.push_str(&verb);
        width += verb.len();
    }
    let _ = write!(
        text,
        "\n\nSearch: liris find WORDS... --workspace {name}\nDetails: liris {name} describe VERB\n"
    );
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_stays_small_enough_to_read_whole() {
        assert!(root().len() < 3_500, "{} bytes", root().len());
        for item in ORDER {
            let text = workspace(item);
            assert!(text.len() < 10_000, "{}: {} bytes", item.name(), text.len());
        }
    }

    #[test]
    fn workspace_help_names_every_command_once() {
        for item in ORDER {
            let text = workspace(item);
            let (_, commands) = text.split_once("\nMAIN COMMANDS").unwrap();
            let (main, others) = commands.split_once("\nALL OTHER COMMANDS\n").unwrap();
            let (others, _) = others.split_once("\n\n").unwrap();
            let main = main.lines().skip(1);
            let mut named = Vec::new();
            for verb in main
                .filter_map(|line| line.split_whitespace().next())
                .chain(others.split_whitespace())
            {
                let plain = verb.trim_end_matches('*');
                named.push(plain.to_owned());
                if plain != verb {
                    named.push(format!("preview-{plain}"));
                }
            }
            named.sort();
            let expected: Vec<_> = discovery_cli::verbs(item).into_iter().collect();
            assert_eq!(named, expected, "{}", item.name());
        }
    }
}
