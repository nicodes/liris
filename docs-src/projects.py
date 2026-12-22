"""Pages for the seven native projects and their reproducible exports."""

from html import escape
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory

from layout import aside, heading, link, listing

WORKSPACES = {
    "canvas": "Lay out a concert poster with editable text frames.",
    "draw": "Illustrate a koi with Bézier curves and a gradient.",
    "photo": "Paint trails of light and shape them with a layer mask.",
    "video": "Animate an orbit and export a looping GIF.",
    "audio": "Sequence drums, bass and keys, then mix down to WAV.",
    "sculpt": "Model a fluted vase and render it in perspective.",
    "docs": "Make a slide deck with notes and a field checklist.",
}

FIRST_STEPS = {
    "canvas": "Select <strong>Page 1</strong> under <strong>Pages</strong> on the left. "
              "The poster lives on this page. The separate <strong>Artboard 1</strong> is blank.",
    "draw": "Choose <strong>Koi</strong> in the Layers panel to inspect the body of the fish. "
            "The fins, markings and currents each have their own layer.",
    "photo": "Select <strong>Ribbons</strong> in Layers. Use the <strong>Image pixels</strong> "
             "and <strong>Mask</strong> tabs in the inspector to switch editing targets.",
    "video": "Press <strong>Play</strong> below the frame to see the small amber light orbit the planet. "
             "Select <strong>Relay</strong> in Layers to inspect the animated object.",
    "audio": "Choose <strong>Beats</strong> next to <strong>Clips</strong>. "
             "The project uses a synthesized pattern, so the clip list starts empty. "
             "Press <strong>Play mix</strong> to hear both bars.",
    "sculpt": "Open <strong>Material views</strong> above the model and choose <strong>Material</strong> "
              "to see the glaze. Drag in the viewport to orbit the vase.",
    "docs": "Choose <strong>Slides</strong> above the blank document. "
            "Select the second slide, <strong>Look closely</strong>, to see the two-column checklist.",
}


def export_samples(output: Path, binary: Path, cards: list[dict]) -> None:
    """Keep the downloads identical to the replayed source files."""
    if [card["workspace"] for card in cards] != list(WORKSPACES):
        raise ValueError("The example projects must match the workspace list")
    destination = output / "examples"
    for card in cards:
        name = card["workspace"] + ".sh"
        script = Path(__file__).with_name("examples") / name
        if card["commands"] != script.read_text(encoding="utf-8").strip():
            raise ValueError(f"Unverified recipe {name}")
        shutil.copyfile(script, destination / name)
        screenshot = f'studio-{card["workspace"]}.png'
        shutil.copyfile(Path(__file__).with_name("art") / screenshot, output / "assets" / screenshot)

    # Keep motion opt-in. Render frame zero without creating a project lock in docs/.
    with TemporaryDirectory(prefix="liris-poster-") as scratch:
        shutil.copyfile(destination / "video.json", Path(scratch) / "video.json")
        subprocess.run(
            [binary.resolve(), "video", "render", "video.json", "poster.png", "--frame", "0"],
            cwd=scratch, check=True, capture_output=True, timeout=30,
        )
        shutil.copyfile(Path(scratch) / "poster.png", destination / "video-poster.png")


def poster(card: dict) -> str:
    return "examples/video-poster.png" if card["workspace"] == "video" else card["preview"]


def gallery(cards: list[dict], *, home: bool) -> str:
    root = "" if home else "../"
    href = "workspaces/" if home else ""
    level = "h3" if home else "h2"
    projects = []
    for card in cards:
        key = card["workspace"]
        label = key.title() if home else f'{key.title()} · {card["title"]}'
        projects.append(
            f'<a class="project" href="{href}{key}/">'
            f'<div class="project-art"><img src="{root}{poster(card)}" loading="lazy" '
            f'alt="{escape(card["alt"])}"></div><div class="project-info">'
            f'<{level}>{escape(label)}</{level}><p>{escape(WORKSPACES[key])}</p></div></a>'
        )
    return '<div class="gallery">' + "".join(projects) + '</div>'


def overview(cards: list[dict]) -> str:
    intro = heading(
        "Example projects", "Workspaces",
        "Open an editable project in Studio or run its commands in a fresh folder. "
        "You can switch workspaces without leaving the project.",
    )
    return intro + gallery(cards, home=False)


def artwork(card: dict) -> str:
    controls = sound = ""
    path = card["preview"]
    if card["workspace"] == "video":
        controls = (
            f'<button class="play-motion" type="button" aria-controls="preview" '
            f'data-motion="../../{path}" hidden>Play animation</button>'
        )
    if "sound" in card:
        path = card["sound"]
        sound = (
            f'<audio controls preload="none" aria-label="{escape(card["title"])}" '
            f'src="../../{path}"></audio>'
        )
    filename = Path(path).name
    return (
        '<figure class="workspace-art">'
        f'<img id="preview" src="../../{poster(card)}" alt="{escape(card["alt"])}">{sound}'
        f'<figcaption>{controls}<a href="../../{path}" download>Download {filename}</a></figcaption></figure>'
    )


def workspace(card: dict, chapters: list[dict], commands: set[tuple[str, str]]) -> str:
    key = card["workspace"]
    name = key.title()
    project = Path(card["project"]).name
    topics = "".join(
        f'<li>{link("../../guides/" + chapter["slug"] + "/", chapter["title"])}</li>'
        for chapter in chapters if chapter["workspace"] == key
    )
    verbs = dict.fromkeys(re.findall(r"^liris ([\w-]+) ([\w-]+)", card["commands"], re.M))
    if not topics or not verbs or not set(verbs) <= commands:
        raise ValueError(f"Check the guides and commands for {name}")
    used = "".join(
        f'<li><a href="../../commands/{area}/#{verb}"><code>{area} {verb}</code></a></li>'
        for area, verb in verbs
    )
    nav = aside([
        ("#open", "Open the project"),
        ("#build", "Run the example"),
        ("#commands", "Commands used"),
        ("#guides", f"{name} guides"),
    ])
    return f"""<section class="workspace-hero">
<div class="workspace-intro">
<p class="eyebrow">{name} workspace</p>
<h1>{escape(card["title"])}</h1><p class="lede">{escape(card["description"])}</p>
<div class="actions">
<a class="button primary" href="../../{card["project"]}" download>Download {project}</a>
<a class="button secondary" href="#build">View commands</a>
</div></div>
{artwork(card)}
</section>
<div class="docs-layout">{nav}<article class="article rich">
<section id="open"><h2>Open the project</h2>
<p>Follow the <a href="../../start/#build">build instructions</a> if you need the CLI.
Save <code>{project}</code> to a new folder and run this command there.</p>
{listing(f"liris studio {project}")}
<p>Open the URL printed by Liris. Choose <strong>{name}</strong> in the workspace menu at the top left.</p>
<p>{FIRST_STEPS[key]}</p>
<figure class="studio-shot">
<a href="../../assets/studio-{key}.png">
<img src="../../assets/studio-{key}.png" width="1320" height="860" loading="lazy"
 alt="{escape(card['title'])} open in the {name} workspace in Studio"></a>
<figcaption><a href="../../assets/studio-{key}.png">View the full {name} window</a></figcaption>
</figure>
<p>Use <kbd>Ctrl</kbd> + <kbd>C</kbd> in the terminal to stop Studio.</p></section>
<section id="build"><h2>Run the example</h2>
<p>To build the same project from scratch, run this in an empty folder with a POSIX shell.
You can also <a href="../../examples/{key}.sh" download>download the script</a>.</p>
{listing(card["commands"])}
<p>The last command returns the export details.</p>
{listing(card["result"], "Output", "json")}
</section>
<section id="commands"><h2>Commands used</h2>
<ul class="used-commands">{used}</ul>
<p><a href="../../commands/?workspace={key}">Search all {name} commands</a></p></section>
<section id="guides"><h2>{name} guides</h2><ul class="chapter-links">{topics}</ul></section>
<nav class="step-links" aria-label="More projects"><a href="../">All workspaces</a>
<a href="../../guides/?workspace={key}">Search {name} topics</a></nav>
</article></div>"""
