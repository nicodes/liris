"""Render the setup page and public shared command reference."""

from html import escape

from layout import aside, heading, link, listing


TASKS = (
    ("help", "List the contributor tasks."),
    ("setup", "Install the locked tools and fetch Cargo dependencies."),
    ("build", "Build and verify the native CLI in .artifacts/build/."),
    ("test", "Run the repository checks."),
    ("test:lint", "Check configuration, workflows, shell scripts, formatting, and Rust diagnostics."),
    ("lint:rust", "Run Clippy for this machine, or for the Rust targets in LIRIS_LINT_TARGETS."),
    ("test:unit", "Run Rust library, CLI, and Studio tests."),
    ("test:security", "Scan the source and audit the Cargo lockfile."),
    ("test:docs", "Check example script syntax and download bytes. On Linux with Python 3.10 or later, also verify the guides, CLI descriptions, example replays, and generated site using the existing build."),
    ("fmt", "Format Rust source."),
    ("clean", "Remove local Cargo and native build outputs."),
    ("setup:desktop", "Fetch and verify the pinned Electron runtime."),
    ("build:desktop", "Package Studio with the existing native build."),
    ("e2e:desktop", "Exercise the packaged Studio in a graphical session."),
    ("e2e:keyboard", "Check keyboard editing with local Playwright CLI and Chromium."),
)

DISCOVERY = """liris --version
liris commands --help
liris find render png
liris commands --workspace draw --limit 5 --details
liris draw describe render"""

STUDIO = """liris studio list-projects alpine.json --library ./projects
liris studio alpine.json --library ./projects --title 'Alpine study'"""

OPTIONAL_TOOLS = """liris video codec-status
liris docs pdf-ocr-status
liris docs pdf-security-status"""

BUILD = """mise run help
mise run setup
mise run build
./.artifacts/build/liris --version"""


def task_table() -> str:
    rows = "".join(
        f"<tr><td><code>mise run {escape(task)}</code></td><td>{escape(description)}</td></tr>"
        for task, description in TASKS
    )
    return (
        '<div class="table-wrap"><table><thead><tr><th scope="col">Task</th>'
        f'<th scope="col">What it does</th></tr></thead><tbody>{rows}</tbody></table></div>'
    )


def render() -> str:
    sections = [
        (
            "command-line",
            "Discover commands",
            """<p>Use <code>liris help</code> for the start page: what each workspace is for and how to find a command.
            Use <code>liris find WORDS</code> with a task in plain words, such as <code>liris find crop a photo</code>.
            Use <code>liris WORKSPACE help</code> for a workspace’s example and its commands, and
            <code>liris WORKSPACE describe VERB</code> or <code>liris WORKSPACE VERB --help</code>
            to check a command’s arguments, options, and examples. The <code>vector</code> alias still opens Draw.</p>"""
            + listing(DISCOVERY)
            + f"""<p><code>liris commands</code> lists every command as JSON, for programs, without opening a project.
            Its default page size is 20. Pass <code>next_offset</code> as <code>--offset</code> to continue
            until the returned value is <code>null</code>. Add <code>--details</code> for the full command descriptions.
            Browse the {link('../commands/', 'command reference')}.</p>
            <p>Most commands report JSON on standard output. Errors use JSON on standard error and a nonzero exit status.
            Where shown in help, use <code>-</code> to read standard input or write an export to standard output.
            Supported <code>--progress</code> options send events to standard error.</p>
            <ul>
            <li>Use <code>liris preferences --help</code> for host settings, project settings, and keyboard shortcuts.</li>
            <li>Use <code>liris org status</code> to check whether the Linux local organization service is supported.
            See {link('../guides/collaboration-and-history/#share-with-another-organization-on-linux', 'local organization sharing')}.</li>
            <li>Use <code>liris inspect-app --help</code> for authorized local app observations and comparison.
            See {link('../guides/local-app-inspection/', 'local app inspection')}.</li>
            </ul>""",
        ),
        (
            "studio",
            "Open and find projects in Studio",
            f"""<p>Start with the example project from {link('../start/', 'Quickstart')}.
            The browser editor prints its loopback URL as JSON. Open that URL and keep the process running.
            Press Ctrl+C in the launching terminal to close it.</p>"""
            + listing(STUDIO)
            + f"""<p>Use <code>--port N</code> if you need a fixed port, or let Studio choose a free one.
            Use <code>--library DIR</code> to reuse an existing library and <code>--title NAME</code>
            to change the starting project’s display title. Studio defaults to a sibling directory named
            <code>PROJECT.studio-projects</code> and uses the project filename stem as the title.
            Use <code>liris studio create-project --help</code> to see the arguments for creating a project in a library.
            The listing and creation commands also work with Studio closed.</p>
            <p>Browser Studio listens on IPv4 loopback. Open it from a trusted local machine.
            The desktop package opens its own engine over a private pipe. See
            {link('../guides/studio-and-desktop/', 'Studio and the desktop editor')}.</p>
            <ul>
            <li><code>--sync-root DIR</code> enables explicit publish and pull in an existing trusted folder.
            See {link('../guides/collaboration-and-history/#exchange-snapshots-in-a-shared-folder', 'shared-folder sync')}.</li>
            <li><code>--approved-plugin FILE.json</code> enables one explicitly approved local effect.
            See {link('../guides/audio-plugins/', 'audio effects and plug-in workflows')}.</li>
            </ul>""",
        ),
        (
            "preferences-and-storage",
            "Choose preferences and data locations",
            f"""<p>Use <code>liris preferences describe host</code>, <code>describe project</code> or
            <code>describe shortcuts</code> to check fields and revision guards before editing. Startup workspace,
            reduced motion, and keyboard shortcuts are host settings. The project grid default travels with
            the project and participates in Undo. See {link('../guides/studio-and-desktop/#set-local-and-project-preferences', 'preferences and shortcuts')}.</p>
            <p>Set <code>LIRIS_PREFERENCES_FILE</code> to an absolute filename before starting Studio or the CLI
            to use a separate profile. The default filename is <code>preferences.json</code>.</p>
            <ul>
            <li>Linux uses <code>$XDG_CONFIG_HOME/liris/</code> when configured with an absolute directory,
            or <code>~/.config/liris/</code>.</li>
            <li>macOS uses <code>~/Library/Application Support/Liris/</code>.</li>
            <li>Windows uses <code>%LOCALAPPDATA%&#92;Liris&#92;</code>.</li>
            </ul>
            <p>Set <code>LIRIS_MEDIA_ROOT</code> to the local folder for linked recordings. Supported CLI commands
            also accept <code>--media-root DIR</code>. A project made with <code>build-episode</code> keeps its own
            media folder. Restoring or moving the media folder only requires pointing
            Liris at the new root when the relative paths and files still match. Set <code>LIRIS_PROXY_CACHE</code>
            to an existing separate directory for proxy copies. See
            {link('../guides/picture-media/#link-a-recording-in-place', 'linked media and proxies')}.</p>""",
        ),
        (
            "optional-tools",
            "Enable optional local tools",
            """
            <p>Set executable overrides with absolute paths before starting the CLI or Studio. The status
            commands work without a project.</p>"""
            + listing(OPTIONAL_TOOLS)
            + f"""<ul>
            <li>For H.264 or AAC, install FFmpeg and FFprobe on <code>PATH</code> or set
            <code>LIRIS_FFMPEG</code> and <code>LIRIS_FFPROBE</code>. H.264 export requires libx264.
            Status checks discovery. See {link('../guides/picture-media/#exchange-h-264-video-and-aac-audio', 'compressed video and audio')}.</li>
            <li>For PDF OCR, install Tesseract with the required language data. Use <code>PATH</code> or
            <code>LIRIS_TESSERACT</code>. Check that the requested language appears in the status result.
            See {link('../guides/review-and-edit-pdfs/#recognize-text-on-a-scanned-pdf-page', 'PDF text recognition')}.</li>
            <li>For protected PDFs, install qpdf on <code>PATH</code> or set <code>LIRIS_QPDF</code>.
            For PDF signatures, set <code>LIRIS_PYHANKO_PYTHON</code> to a Python executable with pyHanko installed.
            See {link('../guides/review-and-edit-pdfs/#open-a-protected-pdf-and-check-signatures', 'protected PDFs and signatures')}.</li>
            </ul>""",
        ),
        (
            "contributor-tasks",
            "Build and test a checkout",
            """<p>Use Mise 2026.9.12 and a native linker. Run setup once from the checkout to install the pinned
            toolchain and fetch dependencies. The build writes a local executable. On Windows, use <code>liris.exe</code>.</p>"""
            + listing(BUILD)
            + """<p>For a development executable without Mise, use Rust 1.94.0 and run
            <code>cargo build --locked --target-dir target</code>. Run <code>target/debug/liris</code> from the checkout.</p>"""
            + task_table()
            + f"""<p>The tests of recordings and movies need FFmpeg and FFprobe. Without them, each of these tests
            says that it is skipped. In CI it fails.</p>
            <p>Desktop packaging uses Bash on x86-64 Linux, Apple silicon, or x86-64 Windows.
            Run <code>mise run build</code> and <code>mise run setup:desktop</code> before packaging.
            The packaged editor is under <code>.artifacts/desktop/</code>. For the keyboard check,
            <code>LIRIS_PLAYWRIGHT_CONFIG</code> selects a custom browser configuration and
            <code>LIRIS_KEYBOARD_PORT</code> sets the test server port. See
            {link('../guides/studio-and-desktop/#open-the-desktop-editor', 'desktop builds and checks')}.</p>""",
        ),
        (
            "troubleshooting",
            "Troubleshoot setup and edits",
            f"""<ul>
            <li><strong>Command unavailable.</strong> Check <code>liris --version</code>. From a newly built
            checkout, use <code>./.artifacts/build/liris</code> or add the executable’s directory to <code>PATH</code>.
            If Mise reports an untrusted configuration, review <code>mise.toml</code>, run <code>mise trust</code>
            in the checkout, and retry setup.</li>
            <li><strong>Revision conflict.</strong> Use <code>liris draw inspect PROJECT</code> or the
            equivalent workspace command to read the current revision, review the latest state, then pass
            that revision with <code>--if-revision</code>. See {link('../start/', 'Quickstart')} for a complete edit and Undo.</li>
            <li><strong>Studio cannot bind the port.</strong> Omit <code>--port</code> or choose a free local
            port. Open the URL printed by the running process and use the same <code>--library</code> as the project list.</li>
            <li><strong>Optional export or recognition unavailable.</strong> Run its status command and
            check the executable, encoder, or language data before retrying. Restart Studio after changing its environment.</li>
            <li><strong>Export destination already exists.</strong> Add <code>--overwrite true</code> to replace the
            file, or choose a new filename. A project is never replaced. Read the options of a command with <code>liris WORKSPACE describe VERB</code>.</li>
            </ul>""",
        ),
    ]
    contents = aside([(f"#{slug}", title) for slug, title, _ in sections])
    body = "".join(
        f'<section id="{slug}"><h2>{title}</h2>{content}</section>'
        for slug, title, content in sections
    )
    return (
        heading("Documentation", "Setup and shared commands", "")
        + f'<div class="docs-layout">{contents}<article class="article rich">{body}</article></div>'
    )
