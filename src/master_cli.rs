use std::collections::BTreeMap;

use liris::{EditBatch, ProjectEdit, ProjectError, ProjectFile};
use serde_json::{Map, Value, json};

use crate::{Result, argument, option};

pub(super) const VERBS: &[&str] = &[
    "read-slide-masters",
    "set-master-theme",
    "remove-master-theme",
    "set-slide-master",
    "remove-slide-master",
    "set-master-placeholder",
    "remove-master-placeholder",
    "set-master-layout",
    "remove-master-layout",
    "set-layout-placeholder",
    "reset-layout-placeholder",
    "apply-master-layout",
    "set-slide-placeholder",
    "reset-slide-placeholder",
    "set-slide-background",
];

pub(super) fn help() -> Value {
    json!({
        "model":"Named palettes can serve multiple masters. Masters supply base text placeholders. Custom layouts can override their positions, styling or visibility and add their own text slots. Slides inherit both levels and can keep individual local overrides. Reset restores the layout or master setting while keeping slide text.",
        "placeholders":"Bounds are left, top, width and height in points on the 960 by 540 slide. Supported text roles are title, body and text. The canonical title, body and secondary IDs share the existing slide text. Additional text slots are keyed by their stable IDs. A slide-local patch can change position, size, colors and alignment without changing the layout.",
        "palette":"Choose a #RRGGBB value or the inherited ink, accent or background color. Sans and serif use bundled native faces. Imported PowerPoint faces normalize to the corresponding family.",
        "exchange":"PPTX, POTX and PPSX use editable internal relationships for themes, masters, layouts, text placeholders and notes. Native raster and PDF renders share the same master resolution. Static horizontal text is supported. Decorative shapes, multimedia, active links and unsupported vertical or mixed text layout remain outside this exchange.",
        "limits":{"themes":16,"masters":16,"layouts":48,"placeholders_each":16,"size_points":[960,540]},
        "batch_example":[{"op":"edit_slide_master","edit":{"kind":"set-master","id":"field","name":"Field slides"}},{"op":"edit_slide_master","edit":{"kind":"set-layout","id":"observations","name":"Observations","master":"field"}},{"op":"edit_slide_master","edit":{"kind":"use-layout","slide":"opening","layout":"observations"}}]
    })
}

const SLOT_SYNTAX: &str = "[--font sans|serif] [--size PT] [--color COLOR] [--align left|center|right] [--vertical top|middle|bottom] [--visible BOOL]";
const SLOT_OPTIONS: &[(&str, &str, bool)] = &[
    ("font", "sans|serif", false),
    ("size", "points", false),
    ("color", "#RRGGBB|ink|accent|background", false),
    ("align", "left|center|right", false),
    ("vertical", "top|middle|bottom", false),
    ("visible", "true|false", false),
];
const SLOT_BOUNDS: &str = "x,y,width,height-points";

pub(super) fn describe(verb: &str) -> Option<Value> {
    let file = argument("file", "project-file", true);
    let id = || argument("id", "stable-id", true);
    let slot = || argument("placeholder", "stable-placeholder-id", true);
    let options = |items: &[(&str, &str, bool)]| {
        items
            .iter()
            .map(|&(name, kind, required)| option(name, kind, required))
            .collect::<Vec<_>>()
    };
    let name = ("name", "display-name", true);
    let (arguments, mut flags, mut syntax, example, slots) = match verb {
        "read-slide-masters" => (
            vec![file],
            options(&[("slide", "slide-id", false)]),
            "FILE [--slide ID]",
            "deck.json --slide opening",
            false,
        ),
        "set-master-theme" => (
            vec![file, id()],
            options(&[
                name,
                ("background", "#RRGGBB", true),
                ("ink", "#RRGGBB", true),
                ("accent", "#RRGGBB", true),
            ]),
            "FILE ID --name TEXT --background HEX --ink HEX --accent HEX",
            "deck.json ridge --name 'Ridge palette' --background '#f7f1e5' --ink '#232b3d' --accent '#206064'",
            false,
        ),
        "remove-master-theme" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "deck.json ridge",
            false,
        ),
        "set-slide-master" => (
            vec![file, id()],
            options(&[name, ("theme", "theme-id", false)]),
            "FILE ID --name TEXT [--theme ID]",
            "deck.json field --name 'Field session' --theme ridge",
            false,
        ),
        "remove-slide-master" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "deck.json field",
            false,
        ),
        "set-master-placeholder" => (
            vec![file, id(), slot()],
            options(&[
                ("bounds", SLOT_BOUNDS, true),
                ("kind", "title|body|text", false),
            ]),
            "FILE MASTER SLOT --bounds X,Y,W,H [--kind ROLE]",
            "deck.json field sidebar --bounds 610,168,260,105 --kind text --size 24",
            true,
        ),
        "remove-master-placeholder" => (
            vec![file, id(), slot()],
            vec![],
            "FILE MASTER SLOT",
            "deck.json field sidebar",
            false,
        ),
        "set-master-layout" => (
            vec![file, id()],
            options(&[
                name,
                ("master", "master-id", true),
                ("background", "#RRGGBB|ink|accent|background", false),
            ]),
            "FILE ID --name TEXT --master ID [--background COLOR]",
            "deck.json observations --name 'Field observations' --master field",
            false,
        ),
        "remove-master-layout" => (
            vec![file, id()],
            vec![],
            "FILE ID",
            "deck.json observations",
            false,
        ),
        "set-layout-placeholder" => (
            vec![file, id(), slot()],
            options(&[
                ("bounds", SLOT_BOUNDS, false),
                ("kind", "title|body|text", false),
            ]),
            "FILE LAYOUT SLOT [--bounds X,Y,W,H] [--kind ROLE]",
            "deck.json observations body --bounds 120,208,455,105",
            true,
        ),
        "reset-layout-placeholder" => (
            vec![file, id(), slot()],
            vec![],
            "FILE LAYOUT SLOT",
            "deck.json observations body",
            false,
        ),
        "apply-master-layout" => (
            vec![file, id()],
            options(&[("layout", "custom-layout-id", false)]),
            "FILE SLIDE [--layout ID]",
            "deck.json opening --layout observations",
            false,
        ),
        "set-slide-placeholder" => (
            vec![file, id(), slot()],
            options(&[
                ("bounds", SLOT_BOUNDS, false),
                ("text", "placeholder-text", false),
            ]),
            "FILE SLIDE SLOT [--bounds X,Y,W,H] [--text TEXT]",
            "deck.json opening body --text 'Frozen transect' --bounds 155,234,430,110",
            true,
        ),
        "reset-slide-placeholder" => (
            vec![file, id(), slot()],
            vec![],
            "FILE SLIDE SLOT",
            "deck.json opening body",
            false,
        ),
        "set-slide-background" => (
            vec![file, id()],
            options(&[("color", "#RRGGBB|ink|accent|background", false)]),
            "FILE SLIDE [--color COLOR]",
            "deck.json opening --color accent",
            false,
        ),
        _ => return None,
    };
    if slots {
        flags.extend(options(SLOT_OPTIONS));
    }
    flags.push(option("if-revision", "nonnegative-integer", false));
    let full;
    if slots {
        full = format!("{syntax} {SLOT_SYNTAX}");
        syntax = &full;
    }
    Some(
        json!({"verb":verb,"syntax":format!("liris docs {verb} {syntax} [--if-revision N]"),
        "arguments":arguments,"options":flags,"examples":[format!("liris docs {verb} {example}")],"slide_masters":help()}),
    )
}

type Flags<'a> = BTreeMap<&'a str, &'a str>;

pub(super) fn run(verb: &str, args: &[String]) -> Result<Option<Value>> {
    let positional = match verb {
        "read-slide-masters" => 1,
        "set-master-placeholder"
        | "remove-master-placeholder"
        | "set-layout-placeholder"
        | "reset-layout-placeholder"
        | "set-slide-placeholder"
        | "reset-slide-placeholder" => 3,
        _ => 2,
    };
    if args.len() < positional || !(args.len() - positional).is_multiple_of(2) {
        return Err(format!(
            "Incomplete slide master command. Run liris docs describe {verb}"
        ));
    }
    let mut flags = Flags::new();
    for pair in args[positional..].chunks_exact(2) {
        if flags.insert(pair[0].as_str(), pair[1].as_str()).is_some() {
            return Err(format!("Repeated slide master option {}", pair[0]));
        }
    }
    let expected = flags
        .remove("--if-revision")
        .map(str::parse::<u64>)
        .transpose()
        .map_err(|_| "Invalid revision")?;
    let project = ProjectFile::new(&args[0]);
    let snapshot = project.read().map_err(|error| error.to_string())?;
    if expected.is_some_and(|revision| revision != snapshot.revision) {
        return Err(ProjectError::Conflict {
            current_revision: snapshot.revision,
        }
        .to_string());
    }
    if verb == "read-slide-masters" {
        let slide = flags.remove("--slide");
        finish(&flags)?;
        let mut read = snapshot.document.read_slide_masters(slide)?;
        read["revision"] = json!(snapshot.revision);
        return Ok(Some(read));
    }
    let id = &args[1];
    let target = args.get(2);
    let edit = match verb {
        "set-master-theme" => json!({"kind":"set-theme","id":id,"theme":{
            "name":required(&mut flags,"--name")?,"background":required(&mut flags,"--background")?,
            "ink":required(&mut flags,"--ink")?,"accent":required(&mut flags,"--accent")?,
        }}),
        "remove-master-theme" => json!({"kind":"remove-theme","id":id}),
        "set-slide-master" => {
            json!({"kind":"set-master","id":id,"name":required(&mut flags,"--name")?,"theme":flags.remove("--theme")})
        }
        "remove-slide-master" => json!({"kind":"remove-master","id":id}),
        "set-master-placeholder" => {
            let bounds = required(&mut flags, "--bounds")?;
            let mut slot = patch(&mut flags)?;
            slot.insert("bounds".into(), json!(bounds_value(bounds)?));
            json!({"kind":"set-master-placeholder","master":id,"id":target,"slot":slot})
        }
        "remove-master-placeholder" => {
            json!({"kind":"remove-master-placeholder","master":id,"id":target})
        }
        "set-master-layout" => {
            json!({"kind":"set-layout","id":id,"name":required(&mut flags,"--name")?,
                "master":required(&mut flags,"--master")?,"background":flags.remove("--background"),
            })
        }
        "remove-master-layout" => json!({"kind":"remove-layout","id":id}),
        "set-layout-placeholder" => {
            json!({"kind":"set-layout-placeholder","layout":id,"id":target,"patch":patch(&mut flags)?})
        }
        "reset-layout-placeholder" => {
            json!({"kind":"reset-layout-placeholder","layout":id,"id":target})
        }
        "apply-master-layout" => {
            json!({"kind":"use-layout","slide":id,"layout":flags.remove("--layout")})
        }
        "set-slide-placeholder" => {
            json!({"kind":"set-slide-placeholder","slide":id,"id":target,"patch":patch(&mut flags)?,"text":flags.remove("--text")})
        }
        "reset-slide-placeholder" => {
            json!({"kind":"reset-slide-placeholder","slide":id,"id":target})
        }
        "set-slide-background" => {
            json!({"kind":"set-slide-background","slide":id,"background":flags.remove("--color")})
        }
        _ => return Err(format!("Unknown slide master command {verb}")),
    };
    finish(&flags)?;
    let batch = EditBatch::try_from(vec![json!({"op":"edit_slide_master","edit":edit})])
        .map_err(|error| error.to_string())?;
    let saved = project
        .update(Some(snapshot.revision), ProjectEdit::Batch(batch))
        .map_err(|error| error.to_string())?;
    Ok(Some(json!({"action":verb,"revision":saved.revision})))
}

fn patch(flags: &mut Flags<'_>) -> Result<Map<String, Value>> {
    let mut values = Map::new();
    for key in ["kind", "font", "color", "align", "vertical"] {
        if let Some(value) = flags.remove(format!("--{key}").as_str()) {
            values.insert(key.into(), json!(value));
        }
    }
    if let Some(value) = flags.remove("--visible") {
        values.insert(
            "visible".into(),
            json!(
                value
                    .parse::<bool>()
                    .map_err(|_| "Expected --visible true or false")?
            ),
        );
    }
    if let Some(value) = flags.remove("--size") {
        values.insert("size".into(), json!(point(value)?));
    }
    if let Some(value) = flags.remove("--bounds") {
        values.insert("bounds".into(), json!(bounds_value(value)?));
    }
    Ok(values)
}

fn bounds_value(value: &str) -> Result<[f32; 4]> {
    value
        .split(',')
        .map(point)
        .collect::<Result<Vec<_>>>()?
        .try_into()
        .map_err(|_| "Expected four comma-separated placeholder bounds".into())
}

fn point(value: &str) -> Result<f32> {
    value
        .parse::<f32>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| "Expected finite slide point units".into())
}

fn required<'a>(flags: &mut Flags<'a>, name: &str) -> Result<&'a str> {
    flags
        .remove(name)
        .ok_or_else(|| format!("{name} is required"))
}

fn finish(flags: &Flags<'_>) -> Result<()> {
    if let Some(flag) = flags.keys().next() {
        Err(format!("Unknown slide master option {flag}"))
    } else {
        Ok(())
    }
}
