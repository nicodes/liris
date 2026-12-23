"""Assemble the Liris site from the verified manual, CLI catalog and projects."""

from collections import Counter
from html import escape
from pathlib import Path
import shutil
import subprocess

import alpine
import guides
import projects
import reference
import setup_guide
from layout import REPO, SITE, aside, heading, link, listing, page

SOURCE = Path(__file__).resolve().parent
IMPORT = "liris draw import alpine.json alpine.svg"
APPLY = "liris draw apply alpine.json - --if-revision 0 < twilight.json"
RENDER = "liris draw render alpine.json twilight.png --if-revision 1"
UNDO = "liris draw undo alpine.json --if-revision 1"


def comparison() -> str:
    return f"""<figure class="alpine">
<div class="alpine-controls">
<span class="filename">alpine.json</span>
<div class="compare" role="group" aria-label="Compare rendered revisions" hidden>
<button type="button" aria-pressed="true" aria-controls="sunset" data-command="{IMPORT}">Sunset</button>
<button type="button" aria-pressed="false" aria-controls="twilight" data-command="{escape(APPLY)}">Twilight</button>
</div></div>
<img id="sunset" class="alpine-art" width="1000" height="625" src="examples/alpine.png"
 alt="A golden sun sinks behind sharp teal peaks reflected in a pine-framed lake.">
<img id="twilight" class="alpine-art" width="1000" height="625" src="examples/twilight.png"
 alt="The same mountain lake in violet twilight, lit by a pale moon." hidden>
<figcaption class="alpine-caption"><code aria-live="polite">{IMPORT}</code><a href="start/#project">Try this project →</a></figcaption>
</figure>"""


def home(cards: list[dict]) -> str:
    return f"""<section class="hero">
<div class="hero-copy">
<p class="eyebrow">Liris Studio</p>
<h1>Edit by hand <em>or by command.</em></h1>
<p class="lede">Work in Studio while your own agent edits the same local project from the command line. You share one undo history.</p>
<div class="actions"><a class="button primary" href="start/">Get started</a>
<a class="button secondary" href="commands/">Find a command</a></div>
</div>
{comparison()}
</section>
<section class="home-section"><h2>Seven workspaces, one project</h2>
<p>Choose an example to download the editable file, see the result and run the commands that made it.</p>
{projects.gallery(cards, home=True)}
</section>
<section class="home-section"><h2>Work with your own agent</h2>
<p>Give your agent the project path. It can discover commands and check the current revision before saving an edit.
Open Studio to review the result.</p>
{listing("liris find change the color of a shape" + chr(10) + "liris draw describe set")}
<nav class="actions" aria-label="Learn more">
<a class="button primary" href="guides/">Browse task guides</a>
<a class="button secondary" href="setup/">Tools and troubleshooting</a></nav>
</section>"""


def studio_shot(palette: str, alternative: str, caption: str) -> str:
    image = f"../assets/studio-{palette}.png"
    return f"""<figure class="studio-shot"><a href="{image}">
<img loading="lazy" src="{image}" width="1480" height="935" alt="{escape(alternative)}"></a>
<figcaption>{escape(caption)} <a href="{image}">View full size</a></figcaption></figure>"""


def quickstart(results: dict[str, str], version: str) -> str:
    steps = [
        ("#build", "Build the CLI"),
        ("#project", "Create the project"),
        ("#open", "Open Studio"),
        ("#edit", "Apply an edit"),
        ("#undo", "Check and undo"),
        ("#discover", "Find a command"),
    ]
    checkout = f"git clone {REPO}.git\ncd liris"
    build = """mise trust
mise run setup
mise run build
export PATH="$PWD/.artifacts/build:$PATH"
liris --version"""
    download = f"""mkdir alpine-demo
cd alpine-demo
curl -fLO {SITE}examples/alpine.svg
curl -fLO {SITE}examples/twilight.json
{IMPORT}"""
    discover = """liris find change several shapes in one step
liris draw describe apply
liris draw inspect alpine.json"""
    intro = heading("Quickstart", "Your first shared edit",
                    "Open a mountain illustration in Studio, change its palette with one command, then undo the edit.")
    return f"""{intro}
<div class="docs-layout">{aside(steps)}<article class="article rich">
<section id="build"><h2>Build the CLI</h2>
<p>Start with Git, Mise 2026.9.12, a native linker and a Bash shell. The browser editor ships inside the CLI.
If you already have <code>liris</code> on your path, <a href="#project">skip to the project</a>.</p>
{listing(checkout)}
<p>Review <a href="{REPO}/blob/main/mise.toml">mise.toml</a> before trusting the checkout.
Setup installs the pinned tools. The build checks the version of the new executable.</p>
{listing(build)}
{listing(version, "Version", "text")}
<p>The <code>export</code> line adds Liris to this terminal session. Repeat it from the repository root in any other terminal you use.</p>
</section>
<section id="project"><h2>Create the project</h2>
<p>The illustration has 46 editable layers. Download the SVG and a list of color edits with <code>curl</code>, then import the SVG into a new project.</p>
{listing(download)}
{listing(results["import"], "Import result", "json")}
<p>Prefer to skip the import? Save the prepared project and the palette in the same new folder and open a terminal there.</p>
<div class="download-links"><a download href="../examples/alpine.json">Project JSON</a>
<a download href="../examples/twilight.json">Twilight palette</a><a download href="../examples/alpine.svg">Source SVG</a></div>
</section>
<section id="open"><h2>Open Studio</h2>
<p>In a second terminal with Liris on your path, change to the folder containing <code>alpine.json</code>. Start the editor and open the local URL in its first line of output.</p>
{listing("liris studio alpine.json")}
<p>Keep this process running. Look at the sunset in Draw and leave the layers unchanged for the next step.
Choose <strong>CLI setup</strong> at the bottom right to copy commands for the open file.</p>
{studio_shot("sunset", "The sunset illustration in Liris Draw with the layer list at left.", "The lower left shows revision r000 and 46 layers.")}
</section>
<section id="edit"><h2>Apply an edit</h2>
<p>Back in the first terminal, run the commands below or let your agent run them from the project folder.
The first command reads the palette from standard input and applies all 46 changes as one edit.
The second saves a PNG of the new revision.</p>
{listing(APPLY + chr(10) + RENDER)}
{listing(results["apply"] + chr(10) + results["render"], "Output", "json")}
<p>Studio picks up the saved revision. The mountains turn purple, and the reflection changes color.
Compare the <a href="../examples/alpine.png">sunset</a> and <a href="../examples/twilight.png">twilight</a> PNGs.</p>
{studio_shot("twilight", "The violet illustration in the same Draw window after the CLI edit.", "The status bar now shows revision r001.")}
</section>
<section id="undo"><h2>Check and undo</h2>
<p><code>--if-revision 0</code> tells Liris to proceed only while the file is still at revision zero. If you repeat the palette edit now, it fails without overwriting your changes.</p>
{listing(results["conflict"], "Expected conflict", "json")}
<p>If another editor has saved, run <code>liris draw inspect alpine.json</code> and review the changes before deciding whether to retry.
This command reverses the palette edit if the project is still at revision one.</p>
{listing(UNDO)}
{listing(results["undo"], "Undo result", "json")}
<p>The sunset is back. Undo records a new revision so other editors can see the change.</p></section>
<section id="discover"><h2>Find a command</h2>
<p>Use <code>find</code> with plain words to get the right command and <code>describe</code> to check a verb’s arguments and examples.
Both work without a project. Use <code>inspect</code> to read the specific file you are editing.</p>
{listing(discover)}
<p>Stop Studio with <kbd>Ctrl</kbd> + <kbd>C</kbd> in its terminal. For project libraries, desktop builds and shortcuts, read the
<a href="../guides/studio-and-desktop/">Studio guide</a>. For build or import issues, see
<a href="../setup/#troubleshooting">troubleshooting</a>.</p></section>
<nav class="step-links" aria-label="Next steps"><a href="../workspaces/">Try another project</a>
<a href="../commands/?workspace=draw">Explore Draw commands →</a></nav>
</article></div>"""


def assets(output: Path) -> None:
    source = SOURCE / "theme"
    studio = SOURCE.parent / "studio"
    destination = output / "assets"
    destination.mkdir()
    for name in (
        "site.js", "preview.js", "filter.js", "liris.svg", "octicons-LICENSE.txt",
        "check-16.svg", "copy-16.svg", "file-16.svg", "terminal-16.svg", "x-16.svg",
    ):
        shutil.copyfile(source / name, destination / name)
    for name in ("inter.woff2", "mono.woff2"):
        shutil.copyfile(studio / name, destination / name)
    for name in ("studio-sunset.png", "studio-twilight.png"):
        shutil.copyfile(SOURCE / "art" / name, destination / name)
    notices = (studio / "NOTICE").read_bytes()
    start = notices.index(b"@fontsource-variable/inter")
    end = notices.index(b"\n---\n", notices.index(b"@fontsource/ibm-plex-mono"))
    (destination / "font-notices.txt").write_bytes(notices[start:end].rstrip() + b"\n")
    styles = [(source / name).read_bytes() for name in ("site.css", "shell.css", "directories.css")]
    (destination / "site.css").write_bytes(b"\n".join(styles))


def render(output: Path, binary: Path, rows: list[dict], chapters: list[dict], cards: list[dict]) -> None:
    assets(output)
    projects.export_samples(output, binary, cards)
    results = alpine.build(binary, output)
    version = subprocess.check_output([binary, "--version"], text=True, timeout=10).strip()
    entries = []

    def write(path: str, title: str, description: str, body: str, image: str = "examples/alpine.png"):
        if path in entries:
            raise ValueError(f"Duplicate page {path}")
        entries.append(path)
        document = page(path, title, description, body, image)
        target = output / path / "index.html"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(document.encode("utf-8"))

    write("", "Liris", "Work with your own agent on the same local project in Studio and the CLI.", home(cards))
    write("start", "Quickstart", "Build Liris, run Studio and recolor an editable illustration from the CLI.",
          quickstart(results, version))
    write("setup", "Tools and troubleshooting", "Shared commands, application settings, contributor tasks and troubleshooting.",
          setup_guide.render())
    write("workspaces", "Workspaces", "Explore seven editable example projects and their commands.", projects.overview(cards))
    verbs = {(row["workspace"], row["verb"]) for row in rows}
    for card in cards:
        key = card["workspace"]
        write(f"workspaces/{key}", f"{key.title()} · {card['title']}", card["description"],
              projects.workspace(card, chapters, verbs), projects.poster(card))

    directory = guides.render(chapters)
    write("guides", "Task guides", "Search Liris guides by task, workspace, command or option.", directory.pop("guides"))
    for chapter in chapters:
        path = "guides/" + chapter["slug"]
        write(path, chapter["title"], chapter["sections"][0]["summary"], directory.pop(path))
    counts = Counter(row["workspace"] for row in rows)
    catalog = reference.render(output, rows, guides.related_topics(chapters))
    write("commands", "Commands", f"Search {len(rows):,} Liris workspace commands, flags and examples.", catalog.pop("commands"))
    for key in projects.WORKSPACES:
        path = "commands/" + key
        write(path, f"{key.title()} commands", f"Syntax, options and examples for {counts[key]} {key.title()} commands.",
              catalog.pop(path))
    if directory or catalog or set(counts) != set(projects.WORKSPACES):
        raise ValueError("A guide or command page was omitted")
    urls = "".join(f"<url><loc>{SITE}{path + '/' if path else ''}</loc></url>\n" for path in entries)
    sitemap = f'<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n{urls}</urlset>\n'
    (output / "sitemap.xml").write_bytes(sitemap.encode("utf-8"))
