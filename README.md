<!-- Generated from private documentation source. Do not edit directly. Source SHA256: d137e882e732ca0e0a31c7b71e4c0023ea67d8ebce9b43f4ae08b0c4407637a0 -->

# Liris

Edit artwork, animate layers, mix audio, inspect 3D geometry and write documents in a local project from the shell or Studio.

Use `liris help` for a short start page and `liris find` to search the commands in plain words. Use `liris draw` for illustration, `liris canvas` for artboards, `liris photo` for image layers, `liris video` for animation, `liris audio` for recording, music patterns and WAV, BWF, AIFF and FLAC clips, `liris sculpt` for sketches and meshes and `liris docs` for text, spreadsheets and slides. All seven workspaces edit the same project and share its undo history. Existing `liris vector` commands remain compatible.

[Quickstart](https://nicodes.github.io/liris/start/) · [Example projects](https://nicodes.github.io/liris/workspaces/) · [Task guides](https://nicodes.github.io/liris/guides/) · [Command reference](https://nicodes.github.io/liris/commands/)

## Find a command

Describe the task in plain words. The best command comes first, with a summary, its syntax and an example. None of these commands reads a project.

```sh
liris help                               # what Liris is and where to start
liris find crop a photo                  # search the commands of all workspaces
liris find fade out --workspace audio --limit 3
liris find fit text to a box            # also finds options, and shows them
liris photo help                         # an example and the commands of one workspace
liris photo describe crop                # every argument, option and limit of one command
```

`find` returns 5 matches, or up to 25 with `--limit`. If several workspaces share a command, it appears once and `also_in` names the others. If you use a wrong verb, the error suggests the right command.

For programs, `liris commands` lists every command as JSON, ordered by workspace and verb. Filter with `--workspace`, or add `--details` for the complete `describe` record of each command. Pass `next_offset` as `--offset` until it is null. The page size is 20 by default and 100 at most.

In Studio, choose **Find command** or press **Ctrl+Shift+K** (**Command+Shift+K** on Mac). Type a few words such as `stack mode`, then use the arrow keys to inspect a match. Choose **Copy usage command** to get its `describe` command, or **Copy example** when available. Replace the sample paths and revision before running it. Linked results can open a control in the active workspace. For example, in Draw, search for `set pattern` and choose **Open Patterns and live effects**. Use **More results** for the next page. If a result needs a different workspace or an unavailable control, you can still copy its command. Searching and opening a control leave the project unchanged.

## Getting started

From a checkout with Mise 2026.9.12 and a native linker installed, use `mise run help` for the task list, `mise run setup` to prepare dependencies, `mise run build` to build and verify the executable and `mise run test` for checks. For a development executable outside Mise, use Rust 1.94.0 with `cargo build --locked --target-dir target` and run `target/debug/liris` in place of `liris` below.

```sh
liris draw describe create
liris draw new lake.json --width 960 --height 720
liris draw create lake.json ellipse sun --x 484 --y 70 --width 292 --height 292 --fill '#fa5737'
liris draw create lake.json path ridge --x 0 --y 200 --width 960 --height 300 --d 'M 0 300 L 510 0 L 960 300 Z' --fill '#567c66' --stroke '#284333' --stroke-width 2
liris draw points lake.json ridge
liris draw move-point lake.json ridge --segment 1 --point 0 --x 480 --y 20
liris draw select lake.json sun
liris draw selection lake.json
liris draw set lake.json @selection --fill '#f6b942'
liris draw inspect lake.json
liris draw export lake.json lake.svg --if-revision 5
```

A command that writes a file refuses to replace an existing one. Add `--overwrite true` to change, render and look again with the same name. The new file is complete before it replaces the old one. Liris never replaces a project, a file that the same command reads, or a recording, a sound or a picture that the project links to. A sequence of frames needs a new directory. While a command changes a project, a `.liris-lock` file is beside it. The command removes that file at the end. Before a command saves a project, it opens the result again. If that fails, it saves nothing, and your project and its Undo history stay as they were.

To work alongside another editor, use the `revision` returned by `inspect` or the last successful edit. Append `--if-revision N` to a project read, export or edit to require that snapshot. Without the option, a command works on the revision that the project has now. The example creates five revisions before exporting. If the saved revision has changed, the CLI reports a conflict before writing output. Inspect the latest state before retrying. A long export uses the snapshot it read at the start.

Each command opens the specified project. Coordinates are pixels from the upper left of the canvas. For an ellipse, x and y locate the upper left of its bounding box. The first layer is at the back. Use `liris draw help` for the list of commands.

Paths are stored as absolute M, L, Q, C and Z commands with local coordinates. `--d` accepts any SVG path data, and `--points` draws a smooth curve through places; see [Draw with points and ink](#draw-with-points-and-ink). Segment indices count every command from zero, including M and Z. Point indices count coordinate pairs within a segment from zero. The last pair is the anchor. Earlier pairs are control points. Set the fill and stroke separately using hex colors or `none`. Use `liris draw describe VERB` for structured command details.

The [Liris documentation site](https://nicodes.github.io/liris/) includes editable projects and examples for all seven workspaces. To change the site, edit the generator and example sources in `docs-src/`. On Linux with Python 3.10 or later, run `python3 docs-src/build.py` after `mise run build`. It builds and verifies the site in `.artifacts/site`. GitHub publishes the site after each change on `main`.

## Open Studio

Run `liris studio lake.json` after creating the example project. Open the URL in the first JSON line on standard output. Keep the process running while working in the browser. Use Ctrl+C in that terminal to stop it. The editor and its assets are built into Liris.

Use **CLI setup** in Studio to copy shell commands for the active file. An external agent can use the same file while Studio is open. Studio polls for saved revisions and checks the revision before writing an edit. If another editor saved first, review the updated file and retry the change.

Use Tab to reach the project menu or the workspace switcher. From Draw, press R for a rectangle or E for an ellipse, then Enter to place it in the center. Use the skip links to reach the layers or the inspector. In **Geometry**, enter dimensions or a position and choose **Apply**. An edit to several fields saves in one step. If another process changes the project, compare the saved values and choose **Review latest** before applying your draft. Press Escape to close the narrow inspector. Use Ctrl+Z to undo and Ctrl+Shift+Z to redo, or Command on macOS. Text fields keep their ordinary editing shortcuts.

Open the workspace menu in the top left and choose **Canvas** to add or reframe an artboard. Choose **Draw** to edit shapes or **Photo** to work with images. Switching workspaces keeps the same project and artboard. The address bar records the active view. The exported SVG uses that artboard.

Use the selection tool to resize an unlocked shape or group from a corner. Hold Shift to keep its proportions or Alt to resize around the center. Drag the round handle to rotate. Hold Shift to snap to 15° increments. Escape cancels the preview. Each completed gesture saves a single edit. The inspector also accepts numeric transforms.

The project menu can create drawings, import SVG, JPEG, PNG, ORA, PSD, PSB, WAV, BWF, AIFF, FLAC or MIDI and switch projects. The starting file stays in place. By default, additional drawings live in a sibling directory named `lake.json.studio-projects`. Use `--library DIR` to share an existing Studio library across sessions. Use `--title NAME` to change the starting project's display name and `--port 4391` to choose a fixed port. The server listens on IPv4 loopback. Use it on a trusted local machine, since local processes can access its projects. See `liris studio --help` for all options and `liris studio api` for the HTTP routes.

### Open the desktop editor

The desktop window and the browser use the same Studio controls. The desktop app starts its own Rust engine on a private pipe. It opens no listening port. Device access is disabled in this build. Use browser Studio to record from a microphone or MIDI input. Your agent can edit the same file with the CLI. A stale edit prompts you to reload the current project.

To package a local build, run `mise run setup` and `mise run build` first. Then run these commands from the repository root on x86-64 Linux, Apple silicon or x86-64 Windows with Bash. The setup step downloads and verifies the pinned Electron runtime. The packaging step uses the CLI you already built.

```sh
mise run setup:desktop
mise run build:desktop
```

The build prints the executable path. Open it to choose a project, or pass the path to an existing JSON project. For example, on Linux you can open the drawing from Getting started with a separate project library.

```sh
editor=".artifacts/desktop/$(cat .artifacts/desktop/linux-x64.current)/editor"
mkdir -p studio-library
"$editor/liris-studio" lake.json --library studio-library --title "Lake study"
```

For macOS the bundle is `Liris Studio.app`. For Windows, launch `Liris Studio.exe`. These are development builds. The macOS build uses an ad hoc signature.

To check a package with a graphical session, use `mise run e2e:desktop`. It edits a disposable drawing, makes a concurrent CLI edit, checks the export and reopens the file. On Linux you can use `xvfb-run -a mise run e2e:desktop` with a working Chromium sandbox. For the separate browser keyboard check, install Playwright CLI and Chromium and run `mise run e2e:keyboard`. Set `LIRIS_PLAYWRIGHT_CONFIG` for a custom browser configuration and `LIRIS_KEYBOARD_PORT` to change the default port of 4508.

### Exchange snapshots in a shared folder

Choose a trusted folder that everyone using it may read and change. Keep your editable projects outside it. The default Studio session has no shared folder. Start `liris studio master.json --sync-root shared-art` or pass the same option to the packaged editor. Open **Project sync** from the project menu, enter a channel and select **Compare** before publishing or pulling.

This example starts in an empty directory. Python 3 reads the token of the version you reviewed. The second drawing gets the artwork as one undoable change.

```sh
mkdir shared-art
liris draw new master.json --width 360 --height 200
liris draw create master.json ellipse moon --x 60 --y 32 --width 90 --height 90 --fill '#f39b5f'
liris draw sync-compare master.json poster --sync-root shared-art
liris draw sync-publish master.json poster --sync-root shared-art --if-revision 1 --if-head empty --allow-history true
liris draw new local-copy.json --width 360 --height 200
liris draw sync-compare local-copy.json poster --sync-root shared-art > reviewed-head.json
liris draw sync-pull local-copy.json poster --sync-root shared-art --if-head "$(python3 -c 'import json; print(json.load(open("reviewed-head.json"))["head"]["token"])')" --if-revision 0 --resolve use-shared
liris draw inspect local-copy.json
liris draw undo local-copy.json --if-revision 1
```

Publishing includes embedded assets and Undo and Redo history, even versions you removed from the visible page. Earlier snapshots remain in the shared folder. Local revision comments and sync checkpoints stay local. Saving a checkpoint advances your local write revision. Check it again before your next edit.

If both copies have changed, review both versions. **Keep local and publish** uses `--resolve keep-local` with `sync-publish`. **Use shared copy** uses `--resolve use-shared` with `sync-pull`. A pull clears local Redo. A stale project revision or a changed shared head requires a new comparison. Folder permissions control access to every snapshot in it. Use a local filesystem with working locks and atomic file replacement.

### Share with another organization on Linux

A local service can keep its snapshots separate from client project directories. It uses a Unix socket and checks the numeric Linux user ID of each connection. Both organizations need accounts on the same Linux host. This feature is optional and opens no network port.

Use a dedicated service account and separate accounts for people and agents. The service owns an empty private data directory with mode 0700 and a separate socket directory that clients may traverse but may not write. Keep the directories free of symbolic links. Run `liris org init private 'Field Studio' 12001` once as the service account, substituting the actual owner's user ID and data directory. Run `liris org serve private local/organization.sock` as that same service account. Keep its data and socket paths stable.

Discover the supported operations without running a service.

```sh
liris org status
liris org describe init
liris org describe list
liris org describe set-member
liris org describe create-project
liris org describe publish
liris org describe checkout
liris org describe issue-agent
liris org describe grant-read
liris org describe revoke-read
liris org describe audit
```

From the owner's account, use `liris org list --socket /absolute/path/to/organization.sock --service-uid 12000` with the real service UID. Add these two options to each client command. Use current IDs and the access revision returned by the service. Compare a project to review its head before you publish a snapshot or check out a new local file. Publishing includes embedded data and Undo and Redo history. Earlier snapshots stay in service storage.

- Use `create-project` and `set-member` for projects, editors and viewers. The initial administrator can create another organization with `create-org`. The project owner can use `grant-read` or `revoke-read` for a specific member of that organization. This read grant covers the selected project. Revocation blocks future access. Copies already checked out remain with their recipients.
- Use `issue-agent` for a dedicated agent UID and a single project. Choose `read` or `publish` and a fresh credential output path. Deliver the file privately to that account. Supply it with `--credential-file` or use `--credential-file -` and pipe the credential through standard input. An agent needs both the correct OS identity and the credential. Revoke it with `revoke-agent`.
- Use `audit` on either side to check access changes. The service retains its latest 1,024 events. Save any required history before older events roll off.

To use the same service from the packaged Linux editor, open the project with `--org-socket PATH --org-service-uid UID`. Select **Organization projects** to compare, publish or open a new local copy. This connection is available in the desktop app and CLI. The browser interface stays local to its own project and optional shared folder.

The explicit `--demo-same-uid true` option to `init` is for a disposable demonstration. Anyone running under the same account can reach its storage directly.

### List and create local Studio projects from the CLI

Use the same primary project and optional library directory as the Studio session. The local commands work with Studio open or closed.

```sh
liris studio list-projects drawing.json --library ./projects
liris studio create-project drawing.json --library ./projects --name "Cover study" --width 960 --height 540
liris studio list-projects drawing.json --library ./projects --filter "cover"
```

The CLI returns each project’s ID, picker URL and absolute native project path. Use the returned path with the workspace CLI and pass the expected revision when editing a project open in Studio. The HTTP picker still returns only existing browser metadata. Listing a missing library returns the primary project without creating storage. Duplicate names remain separate UUIDs. In Studio, **Filter projects by name** narrows the picker and lists a distinguishing ID for duplicates.

### Set local and project preferences

Choose **Preferences** from the project menu. Startup workspace and reduced motion belong to the local profile. A workspace link opens that workspace even when the profile has another preference. The grid default travels with the project and participates in Undo. Toggle the grid for a temporary change, then select **Use project grid** to restore the saved choice.

```sh
liris preferences describe host
liris preferences describe session
liris draw new grid-study.json --width 500 --height 300
liris preferences set project grid-study.json --show-grid false --if-revision 0
liris preferences show project grid-study.json
liris preferences reset project grid-study.json --if-revision 1
```

For an isolated session, set `LIRIS_PREFERENCES_FILE` to an absolute path for both Studio and the CLI. Use `liris preferences show host` to read its revision before saving. For example, `liris preferences set host --if-revision 0 --startup-workspace photo --motion reduce` initializes a fresh profile. The project revision stays unchanged.

### Customize Studio keyboard shortcuts

Open **Preferences → Keyboard shortcuts**. Choose one of the listed Draw tools, Onion skin, or Video timeline navigation actions. Enter a letter or Shift+letter and select **Save shortcut**. Video seeks also accept arrows, Home, and End with optional Shift. The editor refuses conflicts in overlapping workspaces and keeps browser-modifier combinations outside the configurable set. **Reset selected shortcut** restores one default. **Reset all shortcuts** preserves other host preferences.

```text
liris preferences show shortcuts
liris preferences set shortcuts --id draw.pen --key q --if-revision 4
liris preferences reset shortcuts --id draw.pen --if-revision 5
```

The CLI and Studio use the same host profile and revision. Open Preferences or open a new Studio view to see changes made externally. Shortcuts do not run while composing text, typing in an editable control, or using an open modal dialog.

### Export an animated Sculpt scene

In Sculpt, open **Export 3D model → Export animated scene GLB**. Enter the first frame and the frame to stop before. For example, a start of 8 and an end of 32 export 24 frames. The resulting clip starts at file time zero. It keeps the project’s frame rate and holds the last pose through the final frame.

```text
liris sculpt export-animated-scene-glb scene.json moving.glb --start 8 --end 32 --if-revision 12
```

The GLB embeds visible meshes, their parent hierarchy and supported textures. Object motion is exported as translation, rotation and scale. Cameras, lighting, normal maps and occlusion maps stay outside the export. To export a character with its clips, use `export-scene-glb`. Scenes with rigs, physics, enabled cross-object Boolean modifiers or local shear need a still export. The existing **Download scene GLB** action can bake the evaluated pose at one frame.

### Fit a Sculpt shot to output pixels

In **Sculpt → Cameras**, enter the width, height, and pixel margin for the intended PNG. Select **Fit camera** to use the current view angle and projection. Then **Save current camera** to keep the fitted pose with the project. Use the same dimensions and saved camera when exporting. Undo removes a camera save in one edit.

```text
liris sculpt fit-camera scene.json --width 1080 --height 1920 --margin 60 --projection perspective --yaw 32 --pitch 20 --if-revision 4
liris sculpt fit-camera scene.json --width 1600 --height 900 --margin 48 --camera "Wing profile" --frame 12 --if-revision 4
```

The CLI reports the suggested pose and pixel bounds in left, top, right, bottom order. Pass that pose to `add-camera` or `set-camera` with the reported revision. Use `--object ID` to fit one visible object in the scene. Fit each needed frame when motion changes the composition.

### Crop a PDF page and restore its source crop

In Docs, select a page under **PDF pages → Page crop**. Enter left, bottom, right and top in absolute unrotated PDF points. The coordinates stay fixed when the page rotates. **Restore source crop** returns to the imported page’s crop. A duplicate starts with the same crop and can be changed independently.

```text
liris docs read-pdf survey.json
liris docs set-pdf-page-crop survey.json page-8 --box 40,20,230,130 --if-revision 0
liris docs reset-pdf-page-crop survey.json page-8 --if-revision 1
```

Each change uses one Undo step. Keep annotations, form widgets and saved search locations inside the visible page. Pages with saved recognition or pending redactions keep their current crop. Cropping hides artwork and text in Liris’s page preview and search. Ordinary PDF export still contains the underlying content.

### Preserve imported PDF annotations

Open **PDF pages** in Docs to see verified highlight regions and choose a note or reply. The annotation picker shows its author and parent when available. You can revise the text or rotate and reorder the page while keeping the original highlight geometry. Remove replies before deleting their parent.

```text
liris docs import-pdf survey.json survey.pdf
liris docs read-pdf survey.json --page page-6 --if-revision 0
liris docs rotate-pdf-page survey.json page-6 --degrees 90 --if-revision 0
liris docs export-pdf survey.json rotated-survey.pdf --if-revision 1
```

Use the page ID reported by `read-pdf`. Imported authors, validated highlight quads and same-page Text replies survive editable PDF export. Import supports those fields within the existing ordinary PDF limits. A flattened redacted copy discards annotations and all searchable text.

### Edit an ordered PDF bookmark list

Open **Docs → PDF pages → Page bookmarks**. Add a title and select a target page. Choose an existing bookmark to open that page, save a title, retarget it, move it within the list, or remove it. Page reordering and rotation keep each bookmark attached to its target. Deleting a page removes its bookmarks in the same undoable edit.

```text
liris docs read-pdf-bookmarks field.json
liris docs add-pdf-bookmark field.json ridge --title "Ridge measurements" --page page-6 --if-revision 2
liris docs move-pdf-bookmark field.json ridge --to 1 --if-revision 3
liris docs export-pdf field.json field-guide.pdf --if-revision 4
```

Ordinary PDF export writes a flat outline with local page destinations. Clean classic-xref PDFs can reopen with checked flat /Fit and /XYZ destinations. An unsupported original outline is reported and blocks edited PDF export. The image-only redaction export omits bookmarks and their titles.

### Extract selected PDF pages

Open **Docs → PDF pages → Extract selected pages**. Add pages in the order they should appear in the copy. Move or remove entries, then choose **Review selection** to check the page order, annotation count and retained bookmarks. Download after review. If the saved PDF changes, review the selection again.

```text
liris docs read-pdf guide.json
liris docs extract-pdf-pages guide.json handout.pdf --pages page-10,page-6 --if-revision 0
```

Use saved page IDs and a new output path. The copy preserves supported page content, crops, rotation, annotations and bookmarks to included pages. Pending redactions anywhere in the project prevent extraction. Some original structures, including interactive forms and reusable form graphics, require a simpler source PDF.

### Insert or duplicate a PDF page

In **Docs → PDF pages → Insert pages**, enter a one-based position. Use the slot before an existing page, or one after the final page to append. Set the width and height in points for **Insert blank page**, or choose **Duplicate current page**. The new page is selected after saving. It has its own rotation, page edits, and bookmark targets. Use Undo to restore the previous arrangement.

```text
liris docs insert-pdf-blank-page field.json --at 2 --width 115 --height 95 --if-revision 4
liris docs duplicate-pdf-page field.json page-6 --at 4 --if-revision 5
```

Duplication copies source artwork and current rotation from a page without annotations, saved recognition, interactive form widgets, or pending redactions. Existing bookmarks stay on their original pages. Remove other copies of shared artwork before marking a redaction.

### Place searchable text on a PDF page

Open **Docs → PDF pages → Place searchable text**. Choose a page, enter a single line and set the baseline X and Y in points from the top-left of the unrotated page crop. The text uses regular black Courier, at 4–96 pt, with up to 160 printable WinAnsi characters. Choose an existing label to update or remove it. A quarter-turn keeps the label on the same source page. Use Undo to recover a previous edit.

```text
liris docs read-pdf survey.json --page page-6
liris docs set-pdf-page-text survey.json station --page page-6 --at 28,103.4 --size 12 --text 'Café station' --if-revision 0
liris docs export-pdf survey.json marked.pdf --if-revision 1
```

Ordinary PDF export and ordered page extraction write placed text as selectable page content. Reopen the original Liris project to edit the placement. Image-only redaction paints placed text before applying the mask. A page with pending redactions is closed to new placement and editing. Remove editable labels before duplicating their page.

### Shift selected Draw keys together

Open **Draw → Shift keys**, or **Shift scene keys** in Scene artwork. Pick a layer, select the key channels to move, and enter a signed frame shift. **Preview shift** shows one common delta, limiting keys or timeline boundary, and the destination frames. **Apply shift** saves one Undo step. Values and their outgoing easing move together.

```text
liris draw preview-shift-keys motion.json '{"id":"needle","by":5,"keys":[{"frame":3,"property":"x"},{"frame":3,"property":"rotation"}]}' --if-revision 4
liris draw shift-keys motion.json '{"id":"needle","by":5,"keys":[{"frame":3,"property":"x"},{"frame":3,"property":"rotation"}]}' --if-revision 4
```

Use `--scene ID` for zero-based local scene frames. A shift stops before an unselected key on the same channel. Shape keys with defined hints and position moves through a motion path require separate editing.

### Shape the easing between position keys

Select a Draw layer with at least two X or Y keys and choose **Edit position easing**. In the Video easing inspector choose **Curve points** and enter one to eight points. Each time must be strictly inside 0–1 and greater than the preceding time. Progress can range from −1 to 2. The curve joins the points with straight segments from the fixed start to the fixed end. A midpoint with progress 1.25 moves the object a quarter of the way beyond the destination before it returns to the end key.

```text
liris draw set-key motion.json dot --frame 0 --easing '{"x":{"points":[[0.5,1.25],[0.875,1.02]]}}' --if-revision 4
liris draw sample motion.json --frame 4
```

The outgoing key owns the curve. X and Y are separate. Other channels keep their existing hold, cubic and preset easing. Preview before choosing **Apply easing**. Undo restores the previous curve. Native projects retain the editable points, while frame-based animation exports contain their sampled motion.

### Edit reviewed caption cues visually

In Video, open **Episode cut → Captions → Reviewed caption pass** and choose an approved clip. Find cues by wording, ID or time and use the previous and next controls to move through the list. Edit wording or enter clip-relative seconds with up to six decimal places. The program interval appears beneath the time fields.

Use **Add cue after** to fill a free interval. To split a cue, place the wording cursor at the split and enter a time inside the cue. Use **Merge with next** or **Remove cue** as needed. Local Undo and discard apply to the draft. **Preview caption pass** and review coverage before approving. If the clip changed, review the updated clock while keeping the draft’s clip-relative timings.

Open **Advanced JSON** to edit or transfer cue arrays with integer microseconds. Use **Use JSON in cue editor** to continue visually, or preview the JSON directly. The native commands remain `read-episode-caption-pass`, `preview-episode-caption-pass` and `edit-episode-caption-pass`.

### Log a recording’s scene and take

Open **Video → Recordings → Source slate**. Choose a linked recording and enter its scene, take, shot, camera angle, description or log note. Review the changed fields and the existing Episode references before applying. Browse the source log by ID or search its saved text, including when the movie is offline.

```text
liris video read-recording-slate edit.json --query 'Shore 07'
liris video preview-recording-slate edit.json --id shore --patch '{"scene":"Shore 07","take":"02B"}' --if-revision 6
liris video set-recording-slate edit.json --id shore --patch '{"scene":"Shore 07","take":"02B"}' --plan PLAN --if-revision 6
```

Use the plan and revision from your own review. An empty string clears that field. A byte-identical relink keeps the slate, and an Episode shot follows the slate of its replacement source. Source logging stays in the project. It leaves clip names, independent trims, transcript text and the movie bytes intact. Undo restores the prior fields in one step.

### Review a caption pass for one Episode clip

In **Episode cut → Captions → Reviewed caption pass**, choose an approved clip and edit its cue JSON. Preview timing and wording before approving the whole replacement. Times are integer microseconds relative to the approved clip’s playable start. Cue ends are exclusive. Use one or two nonempty lines per cue, up to 42 characters per line.

```text
liris video read-episode-caption-pass episode.json --clip main --if-revision 7
liris video preview-episode-caption-pass episode.json --spec - --if-revision 7 < pass.json
liris video edit-episode-caption-pass episode.json --spec - --if-revision 7 < approval.json
```

The approval document uses `action: apply`, the exact `pass` specification and the preview’s `review` token. A pass lists a clip and its ordered cues, each with an ID, start, end and text. Overlapping or out-of-clip cues fail. Acknowledge uncovered generated timing with `allow_uncovered` and list any correction IDs to keep dormant in `acknowledge_corrections`. Clear the saved pass to restore the generated cues and their corrections.

The pass feeds subtitle export, package sidecars and burned captions. Source timing or transcript changes can stale a pass. Re-review or clear it before delivering captions.

### Adjust Bézier handles on position easing

In **Draw → Edit position easing → Curve points**, choose **Edit Bézier handles**. Each segment has an outgoing handle on its left point and an incoming handle on its right point. Edit their absolute normalized time and progress to change the tangent near either end. Handle times must stay in the segment and in order. Progress may range from −0.5 to 1.5. The handles move independently. Align tangents on either side of a point for a smooth join.

```text
liris draw set-key motion.json dot --frame 0 --easing '{"x":{"points":[[0.5,1.25]],"handles":[[[0.18,0.32],[0.35,1.05]],[[0.66,1.48],[0.84,1.12]]]}}' --if-revision 4
```

Supply one outgoing and incoming control pair for every segment, including the first and last segments. Each control is a time and progress pair. Choose **Use straight segments** to remove handles or to change the number of points. Apply to save the draft, or Undo to restore the previous curve. Moving selected keys or stretching their scene keeps the normalized handles attached to the outgoing key.

### Shape catalog tone and local color

Open **Photo library → Develop**. Use **Master tone curve** to place input and output luma points between the fixed black and white endpoints. Keep outputs nondecreasing. In **Local development masks**, add or select a mask to adjust its saturation and shadows alongside exposure. The existing linear and radial shapes determine where each adjustment applies. Saturation and shadows range from −100 to 100. Shadow changes taper toward highlights.

```text
printf '%s\n' '[[0,0],[0.19,0.3],[0.48,0.44],[0.77,0.67],[1,1]]' > curve.json
liris photo preview-development catalog.json ridge review.png --master-curve curve.json --if-revision 3
liris photo develop catalog.json ridge --master-curve curve.json --if-revision 3
liris photo develop catalog.json ridge --clear-master-curve --if-revision 4
```

The curve works on rendered sRGB code-value luma and preserves chroma within gamut. Reset just the curve or reset the whole development. The original and earlier placed layers stay unchanged. Ordinary PNG and JPEG exports include the rendered adjustments. XMP sidecars omit the native curve and local masks.

### Check saved transcript word timing

In **Video → Episode cut → Speech**, choose the recording and open **Check word timing**. The default lists words whose start and end stamps are equal. Read each occurrence’s source and approved episode positions, or select **Review word** to open the exact word in the existing segment editor. The check never edits timing.

```text
liris video check-transcript-timing episode.json take --if-revision 8
liris video check-transcript-timing episode.json take --approved-only true --limit 20 --if-revision 8
liris video check-transcript-timing episode.json take --kind overlap --clip fast --min-overlap-us 40000 --if-revision 8
```

Each approved repeat is shown separately at its own speed-mapped position. A zero stamp counts at a clip’s start and is excluded from its end. Use `next_offset` from the report as the next request’s `--offset` with the same revision and filters.

### Adjust manual catalog lens optics

Open **Photo library → Develop → Manual lens optics**. Distortion moves pixels radially about the center. The original canvas size stays fixed and the resampler extends source edges when needed. Positive corner illumination brightens corners. Negative values darken them. Both controls range from −100 to 100. Corner illumination adjusts developed source pixels in linear light before distortion, up to ±1.5 EV at the normalized corners.

```text
liris photo preview-development catalog.json ridge review.png --distortion -35 --vignetting 45 --if-revision 3
liris photo develop catalog.json ridge --distortion -35 --vignetting 45 --if-revision 3
liris photo develop catalog.json ridge --reset-optics --if-revision 4
```

Existing mask positions refer to the original photo, so the interactive placement handles are hidden while distortion is active. Numeric positions remain editable. Resetting optics retains exposure, white balance, curves and local adjustments. Normal image exports include the rendered result. XMP omits the catalog lens settings.

### Reuse saved local mask settings

Open **Photo library → Mask effects…**. Choose a saved mask and capture exposure, saturation, shadows or a subset. Select an effect and add one or more existing masks. **Preview effect** shows the exact slider changes and offers a before and after comparison of the first changed photo. **Apply effect** saves the reviewed changes in one edit.

```text
capture='{"id":"shaft","name":"Light shaft","source":{"photo":"cedar","mask":"west"},"fields":["exposure","saturation"]}'
apply='{"effect":"shaft","targets":[{"photo":"dune","mask":"reflect"}],"fields":["exposure"]}'
liris photo save-mask-effect library.json --spec "$capture" --if-revision 3
liris photo preview-mask-effect library.json --spec "$apply" --if-revision 4
liris photo apply-mask-effect library.json --spec "$apply" --if-revision 4
```

Effects are project-local. Each target keeps its mask geometry, its global development and unselected adjustments. You can rename or delete a preset through the dialog. Deleting it keeps adjustments already applied. The commands require a saved revision. Use one Undo to recover all masks changed in that application.

### Save reusable Photo export presets

Open **Photo library → Export collection… → Export presets**. Set PNG or JPEG, max side and the numbered filenames in File settings. Give those defaults a preset name and save. Later choose the preset and use **Use preset settings**. Pick the photos for that delivery, preview the filenames and sizes, then download the ZIP.

```text
defaults='{"prefix":"proof","start":7,"padding":2,"max_edge":1200,"format":"jpeg","quality":83}'
liris photo save-photo-export-preset collection.json proof 'Field proof' "$defaults" --if-revision 3
liris photo read-photo-export-preset collection.json proof --if-revision 4
liris photo preview-collection-export collection.json --preset proof --ids '["dune","harbor"]' --directory proofs --if-revision 4
liris photo export-collection collection.json --preset proof --ids '["dune","harbor"]' --directory proofs --if-revision 4
```

Presets keep their numbered filename defaults, format, JPEG quality and maximum side in the current project. Each delivery supplies its own ordered photo IDs and destination. Review and export leave the preset unchanged. Renaming or deleting a preset is undoable. Loose-file export refuses occupied names unless you explicitly select Skip existing, and ZIP requires a new destination.

### Export a numbered collection of developed photos

Open **Photo library → Export collection…**. Add photos in the delivery order, choose the filename prefix, starting number, minimum digits and maximum side, then **Preview export** and **Download ZIP**. Review each filename and both image sizes before downloading. The file list follows the order you set.

```text
spec='{"ids":["cedar","dune"],"prefix":"proof","start":7,"padding":2,"max_edge":1200,"format":"png"}'
liris photo preview-collection-export collection.json --spec "$spec" --if-revision 3 --directory proofs
liris photo export-collection collection.json --spec "$spec" --if-revision 3 --directory proofs --skip-existing
liris photo export-collection collection.json --spec "$spec" --if-revision 3 --zip proofs.zip
```

Use an existing directory for loose files. Existing names block export by default. **--skip-existing** preserves an occupied name and continues with the original numbering. ZIP output requires a new name. Export uses committed developed pixels, including crop, and preserves aspect ratio without enlarging images. PNG preserves alpha and JPEG uses a white matte. One batch accepts up to 32 items, with output and source pixel limits.

### Crop a catalog photo without losing the original

In **Photo library → Develop → Crop photo**, enter a whole-pixel rectangle or choose **Edit on full frame** and drag a crop. **Fit aspect** centers the chosen ratio within the current rectangle. Choose **Review cropped result** before applying. **Clear crop** restores the full frame with other adjustments still applied.

```text
liris photo preview-development catalog.json grid review.png --crop 16,9,87,67 --if-revision 2
liris photo develop catalog.json grid --crop 16,9,87,67 --if-revision 2
liris photo develop catalog.json grid --clear-crop --if-revision 3
```

Coordinates are left, top, width and height in pixels from the top-left of the full developed frame after optics. Cropping copies pixels without resizing. Mask positions stay in original source coordinates. Future placements, photo export, contact sheets, slides and print use the saved crop. Earlier placed layers keep their original pixels. A virtual copy can keep a different crop of the same source. Use the editable project to recover outside pixels.

### Measure the encoded episode master

In **Video → Render episode**, choose a completed job and select **Verify delivery**. The report measures the finished stereo AAC at 48 kHz across its approved audible samples and excludes AAC tail padding. A local package preflight shows the same readings and advisories.

```text
liris video verify-episode-delivery episode.json JOB_ID
liris video inspect-episode-package episode.json JOB_ID Review --if-revision 7
```

The report distinguishes the measured integrated LUFS and dBTP from any references saved in the render’s pinned mix settings. A difference greater than 1 LU, true peak above the reference, silence or unavailable measurements are advisory. Existing structural delivery checks still determine readiness. Meter references do not change audio level.

### Master full-program episode audio

Save the loudness and true-peak targets in **Episode audio**. In **Render episode**, opt into **Master full-program audio** and choose a limit for makeup gain. The default limit is 24 dB for an opted-in render. You can choose 0–30 dB. The job uses the saved mix at its queued revision and measures the whole program before applying gain and linked stereo peak protection. This can leave the result quieter than the requested target.

```text
liris video queue-episode-render episode.json --filename mastered.mp4 --mastering true --max-makeup-db 30 --if-revision 7
liris video run-episode-render episode.json JOB_ID
liris video verify-episode-delivery episode.json JOB_ID
```

Mastering is off by default. Short or silent unmeasurable programs receive peak protection without estimated loudness makeup. The job reports PCM levels before AAC encoding and reserves 0.5 dB for encoder headroom. **Verify delivery** measures the separate encoded movie and alerts you if encoding raises the true peak above the delivery target. The short mix preview cannot predict full-program mastering.

### Find similar Draw layers

In **Draw → Layers**, select a reference layer and choose **Find similar**. Preview matches by saved fill color, stroke color, stroke weight, fill and stroke colors, shape type, opacity or blend mode. Hidden and locked matches are listed separately. **Use as multi-selection** loads the eligible IDs into the regular multi-selection controls.

```sh
liris draw find-similar poster.json @selection --by fill --if-revision 4 > matches.json
python3 -c 'import json; print(json.dumps([{"op":"set","id":layer,"opacity":0.75} for layer in json.load(open("matches.json"))["ids"]]))' > edit.json
liris draw apply poster.json - --if-revision 4 < edit.json
liris draw undo poster.json --if-revision 5
```

The query includes its reference and returns eligible IDs in stack order from back to front. Paint matching uses supported solid colors or None. Opacity and blend use saved leaf properties, and stroke width is the stored value. Group appearance and render transforms can change how those properties look. Guides, masks, instances and compound parts are excluded.

### Retry a delivery above the AAC peak target

When **Verify delivery** flags an encoded true peak, choose **Prepare a retry with more AAC headroom**. Studio fills a suggested margin for the verified revision. Give the retry a new MP4 filename, review the settings, queue, render and verify it. The original delivery and receipt stay available.

```text
liris video queue-episode-render episode.json --if-revision 7 --filename retry.mp4 --mastering true --aac-headroom-db 3
liris video run-episode-render episode.json JOB_ID
liris video verify-episode-delivery episode.json JOB_ID
```

Set 0.5–6 dB with mastering enabled. The default is 0.5 dB. With a −1 dBTP target and 3 dB of headroom, the PCM peak ceiling is −4 dBTP. A larger margin can lower loudness and the encoded peak still depends on AAC. Verify the new movie to measure the result. If a job needs more than 6 dB of headroom, review a lower saved true-peak target.

### Detach one Draw symbol into editable artwork

Select the linked symbol instance in Draw and choose **Detach symbol…** in Design. Review the matching stage image, generated child IDs and remaining stage links. **Detach instance** leaves an ordinary group at the original position and stack slot. Select its children in Layers to edit the independent artwork, or Undo to restore the link.

```text
liris draw preview-detach-symbol drawing.json second --if-revision 5
liris draw preview-detach-symbol drawing.json second --if-revision 5 --png detached-preview.png
liris draw detach-symbol drawing.json second --if-revision 5
```

Use a visible, unlocked stage instance of a static one-frame graphic with flat vector layers. Placement, affine transforms and opacity carry over. The definition and other instances stay linked. Animated or nested symbols, nested groups, protected or effected artwork, compositions and layer-only dependencies must remain linked. PNG review compares the two saved stage renders at frame 0 on stages up to 4,194,304 pixels. The editable group plan is available at larger sizes.

### Include grouped objects in a Draw fill blend

Open **Draw → Layers → Edit colors**, choose **Blend fills**, then turn on **Include group contents**. Inspect the ordered fills and the included or skipped groups. Ordinary nested groups can contribute their eligible shapes. Choosing a group and one of its children counts the child once.

```text
liris draw preview-color-edit poster.json --spec '{"ids":["left","motifs","right"],"fill":true,"stroke":false,"operation":{"kind":"blend","direction":"horizontal","expand_groups":true}}' --if-revision 4
liris draw edit-colors poster.json --spec '{"ids":["left","motifs","right"],"fill":true,"stroke":false,"operation":{"kind":"blend","direction":"horizontal","expand_groups":true}}' --if-revision 4
```

The blend preserves the hierarchy, transforms and strokes. Locked and hidden shapes and protected structures such as clipping groups or live blends are skipped. Three eligible fills are required. Turning off group expansion keeps group selections skipped as before.

### Blend fill colors across selected Draw objects

Select at least three solid-filled shapes in **Draw → Layers → Select multiple**, then choose **Edit colors → Blend fills**. Choose front to back, left to right or top to bottom. The two endpoint colors stay in place. Intermediate objects receive colors based on the order shown in the preview. Apply saves the new fills together and Undo restores the earlier colors.

```text
liris draw preview-color-edit poster.json --spec '{"ids":["left","middle","right"],"fill":true,"stroke":false,"operation":{"kind":"blend","direction":"horizontal"}}' --if-revision 4
liris draw edit-colors poster.json --spec '{"ids":["left","middle","right"],"fill":true,"stroke":false,"operation":{"kind":"blend","direction":"horizontal"}}' --if-revision 4
```

Left-to-right and top-to-bottom use the centers of the transformed shapes. Ties follow the back-to-front paint stack. Uneven spacing gives the same colors as even spacing in the same order. Stroke, opacity and geometry remain unchanged. Select ordinary shapes individually inside a group. The review lists skipped hidden or locked objects, non-solid fills and protected structures.

### Adjust colors on selected Draw objects

Select the shapes in **Draw → Layers** and open **Edit colors**. Choose RGB balance, saturation, inversion or grayscale, then choose Fill, Stroke or both. Preview the exact before and after colors, including any skipped paints. Apply saves the reviewed edits together. Undo restores the previous palette.

```text
liris draw preview-color-edit poster.json --spec '{"ids":["badge","outline"],"fill":true,"stroke":false,"operation":{"kind":"balance","red":21,"green":-13,"blue":4}}' --if-revision 4
liris draw edit-colors poster.json --spec '{"ids":["badge","outline"],"fill":true,"stroke":false,"operation":{"kind":"balance","red":21,"green":-13,"blue":4}}' --if-revision 4
```

These edits act on literal sRGB paints in ordinary rectangles, ellipses and paths. Layer opacity, shape geometry and stroke width stay in place. Locked and hidden objects, linked colors and special structures are reported and skipped. Select individual shapes inside groups to review their paints.

### Save and recall Draw selections

Use **Select multiple** in Layers and select the objects you want to revisit. Open **Saved selections** and save the current selection under a name. Later choose the set, use **Review recall**, then **Recall selection** to bring the available objects into multi-selection.

```text
liris draw save-selection print.json 'Trim marks' '["north","south"]' --if-revision 4
liris draw list-selections print.json --if-revision 5
liris draw recall-selection print.json 'Trim marks' --if-revision 5
liris draw rename-selection print.json 'Trim marks' 'Registration marks' --if-revision 5
liris draw delete-selection print.json 'Registration marks' --if-revision 6
```

CLI recall returns eligible IDs in saved order and gives reasons for skipped objects. Listing and recall keep the project and primary selection unchanged. Each set is saved in its native project and can contain up to 64 distinct objects. Renaming a layer's display label keeps it in the set. Deleting an object leaves a missing member even if another object later reuses its ID. Undo works for changes to saved sets.

### Average and join open path endpoints

In **Draw → Design**, select an open path and choose **Edit endpoints**. Select another path or use both ends of the current path. Averaging X moves each selected end left or right while preserving Y. Averaging Y moves it up or down while preserving X. Automatic endpoints pick the closest pair when using two paths.

```text
liris draw preview-path-endpoints drawing.json --spec '{"action":"join","first":"left","second":"right","first_end":"last","second_end":"first"}' --if-revision 3
liris draw edit-path-endpoints drawing.json --spec '{"action":"average_join","first":"left","second":"right","seam":"preserve"}' --if-revision 3
```

Join bridges separate ends with a straight segment, or closes one contour. Average and join meets at the midpoint. Preserve keeps the adjacent handles’ offsets, Corner retracts the seam handles, and Smooth aligns the handles along the chord between adjacent anchors. Two-path joins keep the first path ID and require adjacent, unfilled, fully opaque, normal-blend paths with matching undashed solid strokes. Work with static top-level single contours at native scale. The operation saves as one edit.

### Jump to a saved revision

Open **Projects → Revision history**, choose a saved revision and select **Preview jump**. The preview shows how many Undo or Redo steps the jump will take and what differs. Select **Jump to revision** to move the history cursor in one save. You can jump back to the previous state until a new edit replaces the Redo path.

```text
liris draw list-revisions trail.json
liris draw preview-revision-jump trail.json 1 --if-revision 3
liris draw jump-revision trail.json 1 --if-revision 3
liris draw jump-revision trail.json 3 --if-revision 4
```

Replace the numbers with the retained saved IDs and the current write revision from list-revisions. A jump updates the write revision once. It preserves saved IDs, named versions, notes and retained content on both sides of the cursor. Unidentified legacy entries can remain in the path but cannot be selected by ID. Use the same verbs in any workspace. If another editor saves, refresh and preview again.

### Create a linked subtotal worksheet

In Docs Sheets, open **Subtotals**. Choose the source range, grouping column, value columns and function. The preview shows each consecutive group and its source rows. Apply creates a new worksheet with real detail links, group subtotals and a grand total. Edits to source values recalculate the report. Group boundaries are set when you create it. Undo removes the report in one step.

```text
liris docs preview-group-subtotals stock.json sheet-1 A1:B5 --id totals --name 'Zone totals' --group A --column B --header --if-revision 4
liris docs group-subtotals stock.json sheet-1 A1:B5 --id totals --name 'Zone totals' --group A --column B --header --if-revision 4
```

XLSX preserves the worksheet outline and the supported SUM, AVERAGE, COUNT, MIN and MAX variants of SUBTOTAL. Both forms exclude rows filtered out on the worksheet where the subtotal reads its detail. Modes 101, 102, 104, 105 and 109 also exclude independently hidden detail. The linked worksheet uses its own row visibility. Hiding rows in the source worksheet does not exclude them from the report.

### Remove duplicate worksheet rows

Select the rectangle to compact and open **Remove duplicates** in Docs Sheets. Mark the first row as a header if needed, then add the key columns. Preview shows which original rows match, which first occurrences stay, and where the kept rows will go. The selected columns compact in place and the vacated cells at the end clear.

```text
liris docs preview-distinct-rows stock.json sheet-1 A1:C7 --header --key A --key B --if-revision 7
liris docs distinct-rows stock.json sheet-1 A1:C7 --header --key A --key B --if-revision 7
```

Keys compare calculated values as case-insensitive text without trimming. The number 2 matches text “2.” A blank cell matches empty text. Kept formulas retain their original references, so review changed results before applying. A calculation error in a key or a surviving key that changes during compaction blocks the edit. Hidden rows, imported merges, table intersections, pivot output and array spills also block it. One Undo restores the earlier cells and styles.

### Sort a worksheet range

Select a rectangle in Docs Sheets and open **Sort range**. Choose whether the first row is a header, then add up to four column keys in priority order. Preview shows which original rows will move and their new locations. Ties stay in the same order.

```text
liris docs preview-sort-range stock.json sheet-1 A1:E6 --header --key B:asc --key C:desc --if-revision 7
liris docs sort-range stock.json sheet-1 A1:E6 --header --key B:asc --key C:desc --if-revision 7
```

Ascending groups numbers, case-insensitive text, and booleans. Descending reverses the comparison. Blanks stay last in either direction. Row inputs and direct styles move only within the selected rectangle. Relative formula rows shift and anchored rows keep their addresses. Outside formulas can recalculate. Hidden rows, table intersections, merged-sheet imports, pivot output, array spills and calculated keys that change when moved block the sort. Undo restores the earlier order.

### Fill a range down a worksheet

Select two or more rows in Docs Sheets, open **Fill Down**, and preview the changes. Each column takes its first cell’s value or formula and direct formatting. The preview shows the original and proposed cell values. Relative row references move with the destination. Locked rows, columns, sheet qualifiers and literal values keep their definitions.

```text
liris docs preview-fill-down inventory.json sheet-1 D2:E6 --if-revision 4
liris docs preview-fill-down inventory.json sheet-1 D2:E6 --if-revision 4 --overwrite
liris docs fill-down inventory.json sheet-1 D2:E6 --if-revision 4 --overwrite
```

Check **Allow overwriting occupied cells** only after reviewing the destinations. A blank first-row cell can clear values below it. Hidden rows, array spills, table headers and pivot outputs block the operation. Use one Undo to restore the earlier contents and formatting.

### Filter a worksheet range

In Docs Sheets, open **Filter rows** and enter a range that includes the header. Match whole text values or blanks, or choose a comparison for numeric cells. Each displayed data row must match every configured column. Row numbers and addresses stay tied to the original worksheet. **Clear filter** reveals filtered rows and keeps independently hidden rows. Undo restores the prior filter.

```text
liris docs set-range-filter inventory.json sheet-1 '{"range":"A1:C6","criteria":[{"column":"B","condition":{"kind":"text","values":["North"]}},{"column":"C","condition":{"kind":"number","operator":"greater_than","value":3}}]}' --if-revision 0
liris docs read-range-filter inventory.json sheet-1 --if-revision 1
liris docs export inventory.json filtered.xlsx --format xlsx
liris docs clear-range-filter inventory.json sheet-1 --if-revision 1
```

XLSX keeps the active worksheet filter and the underlying rows. Numeric comparisons use actual numeric cells and calculated results. CSV and TSV still include all rows. Sort state, active table filters, date groups and color criteria are outside this exchange. XLSX can distinguish independent hiding only where a row passes the filter or falls outside its range.

### Freeze worksheet panes

In **Docs → Sheets → Freeze panes**, use the active cell, freeze the top row or first column, or enter the first scrolling cell. Rows above and columns left of that cell stay visible when there is room. The app keeps the saved boundary even if the window is too small to show a frozen region alongside scrolling cells.

```text
liris docs read-freeze-panes budget.json sheet-1 --if-revision 8
liris docs set-freeze-panes budget.json sheet-1 B2 --if-revision 8
liris docs clear-freeze-panes budget.json sheet-1 --if-revision 9
```

Workbook notes and cell inputs stay unchanged. Each sheet saves its own boundary, and A1 clears both axes. XLSX exchanges ordinary frozen panes. If an imported worksheet has a split, combined split and frozen, or ambiguous pane layout, the cells open with a diagnostic and the unsupported view is omitted.

### Replace a Video clip’s picture on a fixed cut

With a timed raster clip selected, choose **Layer timing → Replace picture**. Pick another saved picture in the same project. For a moving source, enter its zero-based start frame. Review the current and proposed first and last program frames before applying. Undo restores the original picture. The timeline span, layer geometry, effects and current sound stay in place.

```text
liris video preview-clip-picture-replacement edit.json shot alternate --source-frame 2 --if-revision 7
liris video preview-clip-picture-replacement edit.json shot alternate --source-frame 2 --view after-last --if-revision 7 > last.png
liris video replace-clip-picture edit.json shot alternate --source-frame 2 --if-revision 7
```

Use a same-aspect still or ordinary moving picture already saved as a root layer. A still uses frame zero. Moving donors need enough frames to cover the cut. Preview uses the complete composited frame, up to 1280 × 720. Retime, holds, grouped artwork and multicamera programs are outside this workflow. A linked clip must retain the same sample window. If it cannot, choose a compatible donor or unlink the recorder first.

### Hold a single picture across a Video clip

Select an ordinary timed image sequence or embedded movie clip and open **Animation → Layer timing → Frame hold**. Choose the first or last visible frame, an absolute timeline frame within the visible clip, or any zero-based original source frame. **Review hold** shows the stored picture before effects and reports linked audio positions. **Apply frame hold**, **Undo** and **Turn off hold** use the existing project history.

```text
liris video read-frame-hold edit.json shot --if-revision 7
liris video preview-frame-hold edit.json shot --at source --frame 1 --if-revision 7
liris video set-frame-hold edit.json shot --at source --frame 1 --if-revision 7
liris video set-frame-hold edit.json shot --at off --if-revision 8
```

Add `--preview-png true` to write the original picture to standard output. A hold covers the clip’s existing half-open range. Your source frames, trim, linked audio and timed effects stay editable and retain their values. Retimed and multicam clips, inserting a hold segment, and editable OTIO, FCPXML or AAF export with a hold are outside this workflow. Render the timeline when you need the visible result.

### Lift or extract a range of Video frames

Open **Video → Timeline lanes → Lift / extract…** after saving the track layout. Choose a picture track, enter the first frame and the exclusive end frame, then choose **Review range**. Apply the reviewed edit in one step and reverse it with Undo.

Review the extract first. Then choose one edit. Each example starts from revision 7. To review the lift instead, use `--mode lift` in the first command.

```sh
liris video preview-range-edit cut.json --track video-1 --start 3 --end 10 --mode extract --scope track --if-revision 7
liris video extract-range cut.json --track video-1 --start 3 --end 10 --scope track --if-revision 7
liris video lift-range cut.json --track video-1 --start 3 --end 10 --scope track --if-revision 7
```

Lift leaves later positions fixed. Extract moves later participating material left. Both keep the project duration and report the selected track's trailing blank interval. Retained frames reference their original source. Linked sound stays with its picture, including the saved recorder source offsets.

Synchronized scope follows the saved track sync locks. Projects with saved Beats or MIDI patterns need the selected-track scope. The edit keeps those patterns, markers and captions at their original times. Gain automation and effects use timeline time, so moving a recording can still change the mix. It refuses cuts through independently timed sound or protected markers and captions during extract. Choose **Selected picture track and its linked audio** to keep other tracks and absolute times fixed. This workflow covers ordinary timed image sequences, including supported imported footage. It refuses locked edits, retiming, holds, cuts that would reshape saved audio fades and edits that would change exact linked PCM bounds.

### Find and close Video timeline gaps

Open **Timeline lanes → Gaps** to choose a picture track, navigate to the previous or next gap, or select an exact interval. Select **Review close gap** before applying one undoable edit. The review shows each moved picture range in frames, linked audio positions in samples, and clips held fixed.

```text
liris video find-video-gaps cut.json --track video-1 --frame 8 --if-revision 7
liris video preview-close-gap cut.json --track video-1 --start 8 --end 13 --scope sync --if-revision 7
liris video close-gap cut.json --track video-1 --start 8 --end 13 --scope sync --if-revision 7
```

Intervals include their start and exclude their end. The trailing blank range remains visible for review; a gap can close only when a clip follows it. Save explicit video tracks before editing. The default synchronized scope keeps locked or sync-disabled tracks fixed and refuses a close over intervening synchronized material. Choose **Selected track and its linked audio only** to keep unrelated clips, captions, markers and timeline duration fixed. The selected picture and its linked audio stay together. Cases requiring changes to protected samples, mixed timeline models, retiming, compositions or grouped picture are refused.

### Save and exchange timeline label presets

Choose **Video → Timeline lanes → Clip labels → Label presets**. Create a named preset, choose a stable swatch slot, and enter a display name and RGB color. Review and save it, then review activation. The preview lists changed swatches and counts the clips using those slots. Select **Default** to restore the original display palette. Activate another palette before deleting an active preset. Each applied change has one Undo step.

```sh
liris video read-label-presets edit.json --if-revision 4
liris video edit-label-preset edit.json '{"kind":"save","preset":{"version":1,"id":"pickup","name":"Pickup notes","swatches":[{"id":"rose","name":"Needs review","color":"#397dcb"}]}}' --if-revision 4
liris video preview-label-preset edit.json '{"kind":"activate","id":"pickup"}' --if-revision 5
liris video edit-label-preset edit.json '{"kind":"activate","id":"pickup"}' --if-revision 5
liris video export-label-preset edit.json pickup --if-revision 6 > pickup.json
liris video preview-import-label-preset other.json pickup.json --if-revision 3
liris video import-label-preset other.json pickup.json --if-revision 3
```

The native version 1 preset contains names and colors for up to 16 stable slots. Unspecified slots keep their default display. Import adds an inactive preset and refuses an existing ID or name. Export does not include clip IDs or media. Commands still select and query clips by their original stable label IDs, such as `rose`. Activation updates timeline display without changing picture, sound, or stored clip labels.

### Label and find timeline clips

In **Video → Timeline lanes → Clip labels**, choose a label or kind to find matching clips. Use **Previous match** or **Next match** to navigate, or pick unlocked clips and choose an editorial color. Clear a label from the same controls.

```text
liris video read-clip-labels edit.json --label rose --if-revision 4
liris video set-clip-label edit.json rose video:cutaway audio:ambience --if-revision 4
liris video set-clip-label edit.json none video:cutaway --if-revision 5
```

Labels belong to timed picture layers and individual waveform clips, including each member of a linked pair independently. Matching IDs carry a video or audio prefix. Results use frame ranges with exclusive ends and include sample positions for sound. Move and trim preserve labels, and split passes the label to both pieces. Labels affect timeline organization only, leaving grading and the saved mix unchanged.

### Recover loudness lost to peak limiting

On a new mastered job, opt into **Recover loudness lost to limiting**. If the initial gain and linked peak limiter leave the complete program too quiet, Liris measures a bounded set of extra gains within your existing makeup limit. It chooses an improvement when one is measured and then renders the final audio without changing your edit.

```text
liris video queue-episode-render episode.json --filename recovery.mp4 --if-revision 7 --mastering true --max-makeup-db 30 --recover-limiter-loss true
liris video run-episode-render episode.json JOB_ID
liris video verify-episode-delivery episode.json JOB_ID
```

Recovery is off by default. The job reports estimated baseline PCM loudness where measured, additional gain, number of dry measurements, and whether the mastered PCM met the target. When the cap or peak ceiling prevents reaching the target, the original settings are kept. Short and silent material still receives no inferred gain. Verify the encoded MP4 separately.

### Flatten a multicamera program into editable clips

In **Video → Multicam → Flatten multicam**, select **Preview flatten**. Compare each cut’s exclusive-end timeline and source ranges. Choose **Flatten to editable clips** to replace the program in one Undo step. The cut layers retain the program’s assigned track, picture stacking and editorial label. The original angles stay available as hidden layers and the existing recorder continues through the mixer.

```text
liris video preview-flatten-multicam edit.json --if-revision 12
liris video flatten-multicam edit.json --if-revision 12
liris video undo edit.json --if-revision 13
```

Neutral cuts reuse the existing source frames. For a graded cut, Liris applies the camera grade followed by the cut grade to its entire source range, including trim handles. The preview lists this work before you commit. The resulting cut uses baked picture pixels and the original angle remains available. Restore the program with Undo to change its multicamera grading. Flatten refuses retimed sources, unsupported dependencies and excessive baked media. Native clips remain editable. Separate OTIO and FCPXML restrictions still apply to timelines with hidden layers, transforms or unsupported media.

### Link independently recorded sound

In **Video → Linked audio**, choose an independent recorder clip. Align its active timeline start and end with the picture first. Choose **Preview aligned windows** to inspect their separate source ranges, then **Link aligned windows** to keep their timing together.

```text
liris video preview-link-windows edit.json camera recorder --if-revision 8
liris video link-windows edit.json camera recorder --if-revision 8
liris video move-span edit.json camera --start 12 --if-revision 9
```

Picture and recorder sources may start at different positions and have different durations. Linking preserves the current sound sample-for-sample. Moving and trimming use the original calibration phase, so at fractional frame rates a moved sample boundary can be one sample from the absolute frame rounding. Ordinary linked split stays sample-contiguous. Edits that require unavailable source frames or samples are refused. Unlink before changing the clip speed or exporting the pair as independent editable tracks in OTIO, FCPXML or Video AAF.

### Choose how an episode dissolve blends color

In **Video → Episode cut**, enter the centered dissolve length and choose **Encoded** or **Linear light**. Save the dissolve and apply the reviewed cut to update the approved episode.

```text
liris video edit-episode-choice edit.json --if-revision 7 --spec '{"action":"dissolve","id":"left","to":"right","frames":10,"blend":"linear_light"}'
liris video apply-episode edit.json --if-revision 8
liris video preview-episode-caption edit.json --if-revision 9 --frame 24 --burn false
```

Encoded keeps the existing gradual mix of encoded picture values and reaches full incoming on the final included frame. Linear light uses the verified sRGB or BT.709 transfer and reaches full incoming at the exclusive end. Both use the same centered edit, timing and sound. Linear light needs square pixels, BT.709 primaries and the same sRGB or BT.709 transfer in both recordings. A recording without a color tag counts as BT.709. For other material from one recording, choose Encoded, or convert the recording first. Episode graphics keep their existing alpha compositing after the picture blend.

### Open editable object motion from GLB

In Studio, open **Projects → Open animated GLB as project**. Leave the sampling rate blank to use the saved clock from a Liris animated GLB. For a GLB from another tool, enter a decimal or fractional rate that puts the clip end on a frame. Review and edit the imported keys under **Sculpt → Motion → Animation**.

```text
liris sculpt import-animated-scene-glb reopened.json saved-motion.glb
liris sculpt import-animated-scene-glb opened.json object-clip.glb --fps 24
liris sculpt sample-animation reopened.json 0 --if-revision 0
```

Import creates a new project. Liris exports retain the exact fractional clock and duration and restart at frame zero. Other files include the terminal pose as a visible frame. The command reports both source seconds and saved duration. Each animated object receives editable local TRS frame keys. Parent placement and nonuniform positive scale are composed in world space. Motion between frame samples can differ from the original.

Supported files contain one self-contained triangle scene and one LINEAR or STEP transform clip, with position, normal and UV0 attributes and compatible double-sided materials. Use 32 MiB or less and up to 4,096 editable keys. Rigs, morphs, transform-only group nodes, cubic channels, and materials requiring unsupported maps or texture sampling are refused.

### Trim or extend draft lines

In **Sculpt → Drafting → Trim or extend**, choose a source and one or more boundary lines. Click the part you want to remove or enter its coordinates. For Extend, pick toward the start or end you want to join. Preview the affected interval and resulting entity IDs, then apply the edit. Undo restores the original line and removes any extra piece.

```text
liris sculpt preview-sketch-boundary profile.json --spec '{"kind":"trim","source":"strip","boundaries":["left","right"],"pick":[10,0],"new_id":"tail"}' --if-revision 3
liris sculpt apply-sketch-boundary profile.json --spec '{"kind":"trim","source":"strip","boundaries":["left","right"],"pick":[10,0],"new_id":"tail"}' --if-revision 3
```

Pick coordinates use the current sketch unit. Preview reports millimetres. The first surviving piece keeps the source ID. On a split, omit `new_id` to allocate an ID automatically. Extend uses the nearest forward intersection with a selected finite edge. Each operation requires the saved revision.

Use visible, unlocked, literal straight lines. An ambiguous pick, collinear or unstable intersection, already-touching extension, parallel follower, or a source with dependent snaps, dimensions or blocks requires a different selection or an explicit change to the dependencies first.

### Label a circle radius or diameter

In **Sculpt → Drafting → Inspector → Circle measurements**, choose a circle and a radius or diameter label. Set the leader angle from the positive X axis, the distance beyond the rim, and the number of decimal places. Save the measurement. Select an existing label to reposition or remove it.

```text
liris sculpt set-radial-measurement profile.json bore-size --spec '{"layer":"drawing","circle":"bore","kind":"diameter","angle":40,"leader":6,"precision":2}' --if-revision 3
liris sculpt read-sketch profile.json --if-revision 4
liris sculpt remove-sketch-detail profile.json radial bore-size --if-revision 4
```

The native measurement follows the circle after resize or move. The label uses the current drawing unit and read-sketch reports exact physical values in `radial_values_mm`. The leaders use readable `R` and `DIA` labels in SVG and plotted SVG, PDF and PNG. Before deleting or replacing the source circle, remove or retarget its labels. A locked label layer protects its derived geometry.

DXF and DWG can carry the circle. They omit the native radial labels and require explicit loss approval. Use a native project for further label edits or plot the drawing to share the visible callouts.

### Count and total matching worksheet cells

In **Docs → Sheets**, enter `COUNTIF`, `COUNTIFS`, `SUMIF` or `SUMIFS` in the formula bar. Use a cell, range or spill as the range and a scalar value or formula as the criterion. All supplied ranges must have the same dimensions. With no separate amount range, `SUMIF` totals numeric values from the criterion range itself.

```text
liris docs set-cell orders.json dispatch F2 --input '=COUNTIFS(A2:A12,"Pear",C2:C12,"Ready")' --if-revision 8
liris docs set-cell orders.json dispatch F3 --input '=SUMIFS(B2:B12,A2:A12,"Pear",C2:C12,"Ready")' --if-revision 9
liris docs read-range orders.json dispatch F2:F3 --if-revision 10
```

Text matching ignores case. Use `*` for any number of characters, `?` for one character and `~` to escape a wildcard. Numeric equality can match text that represents the same number, while numeric comparisons use numeric cells. An empty string criterion matches both missing cells and cells returning empty text. A standalone `=` matches missing cells. XLSX import and export keep the formula editable.

### Select and move draft geometry in a window

In **Sculpt → Drafting → Window selection**, choose **Enclosed** for complete outlines or **Crossing** for outlines inside or touching the rectangle. Drag in the drawing preview or enter its opposite corners. The order of the corners can be reversed. Read the selected entity IDs, then enter a displacement and preview the move before applying it. Undo restores all moved entities together.

```text
liris sculpt read-sketch-window profile.json --spec '{"mode":"crossing","corners":[[0,-1],[20,2]]}' --if-revision 4
liris sculpt preview-sketch-window-move profile.json --spec '{"selection":{"mode":"crossing","corners":[[0,-1],[20,2]]},"delta":[0,10]}' --if-revision 4
liris sculpt apply-sketch-window-move profile.json --spec '{"selection":{"mode":"crossing","corners":[[0,-1],[20,2]]},"delta":[0,10]}' --if-revision 4
```

Inputs use the current sketch unit. Preview geometry uses millimetres. Lines, rectangle edges, circle outlines and actual arc sweeps can be selected. A window wholly inside an outline picks nothing unless it touches the boundary. Hidden layers are excluded. Visible locked hits are reported and prevent the full move.

The move preserves supported driven sizes and snaps within the selected group. External snapped positions, selected parallel constraints, and measurements, blocks, hatches or geometry that depend on the selection need review before moving. Re-read and preview after a revision conflict.

### Find a worksheet record exactly

In **Docs → Sheets**, use `XLOOKUP` to retrieve one value from a matching row or column. Use `MATCH` with mode `0` to find a 1-based position and `INDEX` to read one cell at that position.

```text
liris docs set-cell inventory.json parts F2 --input '=XLOOKUP(E2,A2:A12,B2:B12,"Check code")' --if-revision 8
liris docs set-cell inventory.json parts F3 --input '=INDEX(B2:C12,MATCH(E2,A2:A12,0),2)' --if-revision 9
liris docs read-range inventory.json parts F2:F3 --if-revision 10
```

Text matching ignores case. Number, text and boolean keys stay distinct. MATCH supports wildcard characters `*` and `?` and uses `~` to escape them. XLOOKUP exact mode treats them literally. Its lookup and return vectors must have the same shape. XLOOKUP returns the first match by default. For the last match supply search direction `-1` as the sixth argument after a fallback and match mode `0`.

A missing lookup returns `#N/A` unless XLOOKUP provides a scalar fallback. A matched empty return cell yields zero. A formula error in the selected return cell stays visible. INDEX uses positive, 1-based coordinates, discards fractional coordinate parts and requires a column coordinate for a 2D range. XLSX keeps supported formulas editable. Approximate or binary searches and multi-cell lookup results are outside this support.

### Calculate weighted totals with SUMPRODUCT

Use **Docs → Sheets → Formula input** to multiply corresponding numeric cells and sum the terms. For example, multiply four quantities by their prices, or restrict the same total to rows whose site is North.

```text
liris docs set-cell book.json dispatch E1 --input '=SUMPRODUCT(B2:B5,C2:C5)' --if-revision 3
liris docs set-cell book.json dispatch E2 --input '=SUMPRODUCT((A2:A5="North")*B2:B5*C2:C5)' --if-revision 4
liris docs read-range book.json dispatch E1:E2 --if-revision 5
```

Separate arguments need identical row and column counts. Multi-cell inputs contribute zero for text, blanks, and Booleans. A one-cell text factor returns #VALUE!. Explicit arithmetic can coerce Boolean masks, and calculation errors propagate. Inside an argument, existing operators work elementwise with singleton axes. Ranges, qualified references and supported SEQUENCE and spill inputs work within the shared calculation budget. Inline array constants are unsupported.

XLSX import and export keep supported SUMPRODUCT formulas editable. Changing a source cell recalculates the total.

### Display worksheet numbers with custom formats

In **Docs → Sheets → Format cells**, choose **Custom** and enter a format code. For example, `00000` adds leading zeroes, `#,##0.0##` groups digits and keeps up to three decimal places, `yyyy-mm-dd` displays a calendar date, and `hh:mm:ss` displays the clock time. A format changes display only. The cell keeps its underlying number or formula, and the formula bar still shows its input.

```text
liris docs format-range inventory.json parts A2:A12 --format-code '00000' --if-revision 8
liris docs format-range inventory.json parts B2:B12 --format-code 'yyyy-mm-dd hh:mm:ss' --if-revision 9
liris docs read-range inventory.json parts A2:B12 --if-revision 10
```

The grid uses Excel's 1900 serial system with the historical serial 60 displayed as February 29, 1900. Unsupported serial dates show a diagnostic. Workbooks using the 1904 epoch are refused. XLSX preserves supported fixed decimal and date/time patterns, including formatting on empty cells. Unsupported imported styles, such as elapsed hours or multi-section masks, are retained for XLSX exchange. Liris shows the raw value with a warning until you replace or clear the style. CSV and TSV carry cell values without formatting.

### Move picture layers with a transform controller

In **Video → Motion effects → Transform controllers**, add a controller with a short ID. Save horizontal and vertical positions at zero-based timeline frames, then attach each picture layer at the frame you want to preserve. The controller never appears in the frame. Later key edits move every attached layer while preserving its independent position and opacity keys.

```text
liris video edit-motion-controller cut.json '{"kind":"add","id":"slide"}' --if-revision 1
liris video edit-motion-controller cut.json '{"kind":"set_key","id":"slide","key":{"frame":0,"position":[0,0]}}' --if-revision 2
liris video edit-motion-controller cut.json '{"kind":"set_key","id":"slide","key":{"frame":10,"position":[40,0]}}' --if-revision 3
liris video edit-motion-controller cut.json '{"kind":"attach","id":"slide","layer":"label","frame":0}' --if-revision 4
liris video read-motion-controllers cut.json --frame 6 --if-revision 5
liris video edit-motion-controller cut.json '{"kind":"detach","layer":"label","frame":6}' --if-revision 5
```

Attach records the controller's position at that frame as the offset origin. Future edits to the controller can change where the picture appears at that frame. Detach keeps the current offset as a constant across the child's keys. The detached picture can move differently on other frames. Undo reverses the edit.

Use one composition and ungrouped 2D layers. Depth, scale, rotation, envelopes, expressions, and motion paths require detaching the layer first. Duplicate and Split retain the controller link. Detach before deleting a linked layer or removing its controller. Export finished frames or a movie to preserve the visible motion. Editable timeline exchange and vector Lottie refuse projects with controllers.

### Hold replacement text on a timed title

Select an editable timed title in **Video**, then open **Title text keys** in the inspector. Enter a frame and replacement text, or use the playhead for the frame. Existing keys can be edited or removed. The base title text appears before the first key. Each key applies from its own frame until the next key. All its text uses the title's saved styling and animation.

```text
liris video read-title-keys edit.json title --frame 5 --if-revision 3
liris video set-title-key edit.json title --frame 6 --text 'West pier' --if-revision 3
liris video set-title-key edit.json title --frame 10 --text 'North pier' --if-revision 4
liris video remove-title-key edit.json title --frame 6 --if-revision 5
```

Moving the title shifts every key with it. Trimming retains the keys. A key before the visible span still supplies text until the next key, and extending the span can show trimmed keys again. New keys must lie inside the visible span. An empty value (`--text ''`) hides the title until the following key or the end of the span. The original title still needs visible text. Remove the keys before clearing the title span or outlining the title. Native projects keep the keys editable. Rendered frames, movies and frames-mode Lottie include the held text. Editable OTIO, FCPXML and vector Lottie do not exchange this title animation.

### Meter an approved plug-in monitor mix

On supported x86-64 GNU/Linux, add both `--monitor-wet` and `--monitor-gain-db` to an approved effect stream. Supply raw stereo f32le PCM at the declared sample rate and length. Use the exact module SHA-256 and explicitly selected CLAP effect or VST3 class as for normal streaming. No audio device is opened.

```text
liris audio stream-approved-effect --clap ./gain.clap --effect EFFECT_ID --sha256 MODULE_SHA256 --execute true --sample-rate 48000 --frames 2065 --monitor-wet 0.5 --monitor-gain-db -12 < authored.pcm > monitor.pcm 2> status.ndjson
```

Wet fraction runs from 0 through 1 and dry weight is one minus that fraction. Gain runs from −96 through 0 dB. The parent applies gain to the blend, then clamps to ±1 before emitting samples. Stereo meters report input, processed and output peaks, earlier over-full-scale sample counts and actual clamped output counts. When exchanging blocks with the process, read the PCM block and its meter line before sending the next block. The last block can be shorter than 1024 frames. Treat PCM as provisional until the process exits successfully with a `complete` line.

Both monitor options can be omitted for the original fully processed output and two-line status protocol. ***Audio → External plug-in bounce*** contains a terminal command template. Its approved offline bounce and audition controls remain separate from monitoring.

### Resize absolute items with their frame

Select a frame in **Canvas → Frame → Item sizing**. Choose a direct child and enable **Absolute**. Set its horizontal and vertical resize rules independently. Fixed keeps existing placement. Choose an edge or the center to move with that reference. Stretch keeps both margins, and Scale keeps the relative position and size. Rules use the frame's local origin and final size, including a nested frame resized by its surrounding layout.

```text
liris canvas set-frame-item layout.json badge --absolute true --resize-x high --resize-y center --if-revision 6
liris canvas set-frame layout.json card --width 180 --height 120 --if-revision 7
liris canvas inspect layout.json badge --if-revision 8
```

Move-only rules apply to ordinary translation-only static layers. Stretch and Scale apply to rectangles and ellipses. An edit that would move a locked child, create nonpositive dimensions or change unsupported geometry is refused as a whole. Set an axis to `fixed` to remove its resize rule, or turn off Absolute to return the item to flow. Native projects retain the rules. Penpot's export review reports that the current geometry is retained while the resize rules are omitted.

### Insert anchors on a path

In Draw, select a path and choose **Insert anchors** in its path controls. Choose **All usable segments** or a single drawing command, enter a parameter, and preview the anchor locations. Apply inserts the points into the original editable contour while retaining its style and placement. Undo restores the original path data.

```text
liris draw preview-insert-path-anchors badge.json @selection --segment 1 --parameter 0.5 --if-revision 3
liris draw insert-path-anchors badge.json @selection --segment 1 --parameter 0.5 --if-revision 3
```

Segment numbers match the zero-based path commands returned by **Points**, including each move command in the numbering. Omit the segment to subdivide all usable lines, quadratics, cubics and closing edges. Use a parameter strictly between zero and one. The default 0.5 is a parametric midpoint, so it can differ from halfway by distance. Bulk insertion skips zero edges and stationary split points. Closing edges retain their close command. Subdivision preserves the curve. Antialiasing can change at some stroke edges.

Use clean, visible path artwork with a solid stroke or no stroke. The preview refuses a locked path, dashed stroke, shape tween geometry, live effect, envelope, guide, mask, or other protected artwork. Regular position animation can continue using the same path.

### Split a rectangle into a grid

In Draw, select a plain rectangle and choose **Split into grid**. Enter the row and column counts, independent gutters, and an optional cell ID prefix. Preview the dimensions and placement. Apply replaces the original rectangle at the same stacking position and selects the first cell. Undo restores the original.

```text
liris draw preview-split-grid poster.json panel --rows 2 --columns 3 --row-gutter 6 --column-gutter 4 --prefix label --if-revision 4
liris draw split-grid poster.json panel --rows 2 --columns 3 --row-gutter 6 --column-gutter 4 --prefix label --if-revision 4
```

The six IDs in this example run from label-r1-c1 to label-r2-c3. The default prefix appends -grid to the source ID. Use a different prefix if a cell ID is already in use. Cells occupy the original geometry bounds and retain the solid fill, stroke and opacity. A stroke can extend into a gutter, which is measured between rectangle edges.

Use a visible, unlocked, untransformed rectangle without rounded corners or protected references. Use nonnegative gutters and cells at least one pixel wide and high. The grid supports up to 64 rows or columns and up to 256 cells in one edit.

### Review a Sculpt motion range

In **Sculpt → Motion → Motion review**, choose a saved camera, first and last frame, sample count, and cell size. Render the review to inspect the frames and their coverage. Select a cell to review that frame and camera in the viewport. Download the lossless PNG and matching JSON at the saved revision.

```text
liris sculpt inspect-motion-sheet turn.json --spec '{"camera":"Review","from":0,"to":24,"samples":7,"columns":4,"width":192,"height":144,"view":"material"}' --if-revision 3
liris sculpt render-motion-sheet turn.json review.png --spec '{"camera":"Review","from":0,"to":24,"samples":7,"columns":4,"width":192,"height":144,"view":"material"}' --if-revision 3
```

The inclusive frame range includes both endpoints. Short ranges use fewer samples to avoid duplicates. Choose material, shaded, or wireframe. The native renderer uses a transparent background and packs each evaluated cell without resizing it. The PNG and JSON are written without replacing existing files. Inspect renders the same sampled frames to calculate coverage and returns JSON without saving files.

The JSON gives the zero-based frame, exact timestamp as a rational number of seconds, cell rectangle, and nonzero-alpha bounds within that cell. A blank tile has no nonzero-alpha pixels. A touched edge indicates possible cropping. The review supports up to 16 samples and 512 pixels per cell side, subject to the total sheet size limit.

### Save a Photo smart album

In **Photo → Photo library → Manage albums → Smart albums**, name an album and add conditions. Use **Match all** or **Match any** to group conditions, and **Exclude a condition** to negate a condition. Preview matches at the current revision, then save. Select the album in the library, slides or contact sheets. Membership updates when saved catalog fields change.

```text
liris photo preview-smart-album shoot.json --spec '{"action":"create","id":"keepers","name":"Reviewed keepers","rule":{"kind":"all","rules":[{"kind":"any","rules":[{"kind":"rating","op":"at-least","value":4},{"kind":"flag","value":"pick"}]},{"kind":"not","rule":{"kind":"flag","value":"reject"}}]}}' --if-revision 7
liris photo edit-smart-album shoot.json --spec '{"action":"create","id":"keepers","name":"Reviewed keepers","rule":{"kind":"all","rules":[{"kind":"any","rules":[{"kind":"rating","op":"at-least","value":4},{"kind":"flag","value":"pick"}]},{"kind":"not","rule":{"kind":"flag","value":"reject"}}]}}' --if-revision 7
liris photo read-smart-albums shoot.json keepers --if-revision 8
liris photo photos shoot.json --album keepers
```

Use `update` with the same ID and the complete new rule and name, or `remove` with only the ID. A smart album referenced by a saved filter can be removed after that filter is removed. Removing an album keeps its photos. Rating 0 matches unrated items when used with the **Exactly** comparison. Text checks match case-insensitive substrings in the selected saved field. The catalog supports up to 32 smart albums, with up to six levels and 32 nodes per rule.

### Organize a Photo stack

In **Photo → Photo library → Photo stacks**, name a stack and add two or more photos. Arrange members with **Move up**, **Move down** or **Make cover**. The first photo is the cover. Preview and apply the edit. Open an existing stack to edit its order, collapse or expand it, or unstack its photos.

```text
liris photo preview-photo-stack shoot.json --spec '{"action":"create","id":"bracket","name":"Window bracket","members":["middle","dark","bright"],"collapsed":true}' --if-revision 3
liris photo edit-photo-stack shoot.json --spec '{"action":"create","id":"bracket","name":"Window bracket","members":["middle","dark","bright"],"collapsed":true}' --if-revision 3
liris photo read-photo-stacks shoot.json bracket --if-revision 4
liris photo edit-photo-stack shoot.json --spec '{"action":"set_cover","id":"bracket","photo":"bright"}' --if-revision 4
```

Use **Show all photos** to browse every stack member without saving a change. Filters and searches include every matching photo. CLI queries, albums and print/export selections retain all photos in catalog order. Each photo can belong to one stack, with 2–32 members per stack. Virtual copies start outside stacks. Before deleting a photo in a stack, remove it from the stack or unstack. Unstack retains every original and its catalog metadata. Stack edits are undoable.

### Recover a library photo

In **Photo → Photo library**, select a photo and choose **Move to trash**. Preview the change, then confirm. Open **Recently deleted** to select a photo, preview the surviving album memberships and restore it. Later edits to other photos stay in place.

```text
liris photo preview-photo-trash shoot.json --spec '{"action":"trash","id":"cedar"}' --if-revision 6
liris photo edit-photo-trash shoot.json --spec '{"action":"trash","id":"cedar"}' --if-revision 6
liris photo read-photo-trash shoot.json cedar
liris photo preview-photo-trash shoot.json --spec '{"action":"restore","id":"cedar"}' --if-revision 7
liris photo edit-photo-trash shoot.json --spec '{"action":"restore","id":"cedar"}' --if-revision 7
```

The project keeps the original source, edited image, settings, metadata and stable ID in Recently deleted. Live queries and exports exclude the photo until it is restored. Restore returns it to the catalog and to surviving manual albums in their retained order. If an album was removed, preview reports that membership as skipped even if another album now uses the same ID. Smart albums reevaluate from current metadata.

Detach linked virtual copies, remove stack membership and unassign print cells before moving the photo to trash. Recently deleted holds up to 24 photos and does not expire entries. Moving or restoring a photo is undoable. This workflow leaves files outside the project untouched.

### Exchange cut-only SVG artwork

Open **Sculpt → Modeling tools → Stencil** and import an SVG with closed artwork. Keep the intended width and height in the SVG, review the physical size in millimetres and download editable SVG after making changes.

```text
liris sculpt import-stencil card.json cut-art.svg
liris sculpt read-stencil card.json --if-revision 0
liris sculpt export-stencil card.json checked.svg --if-revision 0
```

An SVG may carry inert `class` attributes. The Stencil importer does not apply stylesheets. Supported inline paint, transforms and visibility still apply. Hidden and unpainted geometry contribute no cuts. Use solid, closed outline strokes for cut paths. An explicit `data-layer`, `data-kind` or `data-operation` value must be `cut`. Export engravings, guides, registration marks and other non-cut layers separately.

A marked stroke-only outline uses even-odd nesting when its SVG supplies no local or inherited fill rule. This makes a closed contour inside another contour a hole. An explicit SVG fill rule still takes precedence. Unmarked SVG keeps its usual fill rule. Scripts, links, stylesheets, unsupported effects and dashed cut strokes are refused. Use **Replace saved stencil** or `--replace true --if-revision N` when replacing an existing stencil.

### Annotate a material graph

In **Sculpt → Material graph**, open **Graph comments**. Create a comment with text and signed X/Y coordinates, then save. Select a saved comment or its board card to edit the text and position. You can also drag a saved card to move it. Delete a comment through the panel. The graph’s Undo and Redo cover each saved comment edit.

```text
liris sculpt add-material-comment surface.json grain --text 'Compare the roughness here' --x 28 --y 140 --if-revision 1
liris sculpt set-material-comment surface.json grain --x -30 --y 180 --if-revision 2
liris sculpt read-material-comments surface.json --if-revision 3
liris sculpt remove-material-comment surface.json grain --if-revision 3
```

Comments stay in the native project and preserve all rendered maps. Text may contain tabs and multiple lines. Each material graph can store up to 32 comments. SBS preflight reports that graph comments are omitted and requires explicit acknowledgment before export.

### Lay out selected material nodes

In **Sculpt → Material graph → Lay out selected**, choose the nodes and the operation. Use **Preview layout** to review the before and after positions, then apply. **Arrange nodes** still arranges the whole graph.

```text
liris sculpt preview-material-layout glaze.json hdistribute --nodes gradient,color,roughness --if-revision 3
liris sculpt layout-material-nodes glaze.json hdistribute --nodes gradient,color,roughness --if-revision 3
```

Use `left`, `right`, `top`, `bottom`, `hcenter`, `vcenter`, `hdistribute` or `vdistribute`. Alignment uses two or more nodes and moves their selected axis to its minimum, maximum or midpoint. Distribution uses three or more nodes, keeps the endpoints and spaces the interior anchors evenly. Coordinate ties sort by stable node ID. Fractional positions round to the nearest integer, with half ties away from zero. Distribution requires enough room for distinct integer positions.

These operations use saved node anchors. Node card sizes can vary in Studio. Links, output assignments, parameters and rendered maps stay intact. Applying a layout makes one Undo step.

### Export SBS normal maps

Choose the **SBS** method on a **Height to normal** node and assign its output to **Normal**. In **Material graph → 2D map**, choose **Normal**, set the export depth and download PNG.

```text
liris sculpt export-material-map surface.json normal surface-normal.png --width 256 --height 256 --depth 16 --if-revision 2
```

SBS mode encodes exactly neutral X and Y at code 127 in an 8-bit PNG or 32767 in a 16-bit PNG. These codes match the tested SBS exchange path. Slopes and OpenGL direction use the existing calculations. The **Central** method keeps its prior quantization. Saved graph parameters and previously baked maps stay as saved. Export or bake again to generate a PNG with this encoding.

### Pick a texture layer at a pixel

In **Sculpt → Textures → Paint texture**, select **Pick layer** and click the tile. With the canvas focused, press **R** to toggle the picker, use the arrow keys to position the cursor and press **Space** to list layers. Pick the top layer or choose another listed contributor. The picker uses the shown editing channel. Switch to **Brush** or **Eraser** to paint.

```text
liris sculpt read-texture-layers-at panel.json --material Enamel --tile 1001 --pixel 16,12 --channels base-color,roughness --if-revision 4
liris sculpt pick-texture-layer panel.json --material Enamel --tile 1001 --pixel 16,12 --channels base-color,roughness --layer ink --if-revision 4
```

Tile pixel coordinates start at zero at the top left, increasing right and down. Omit `--channels` to look up base color, roughness and metallic together. The report lists layers top first and includes each contributing channel and its effective source coverage after opacity and the enabled mask. A covered lower layer can still contribute at that pixel. Omit `--layer` to pick the top contribution. An explicit layer must contribute in a requested channel. CLI lookup and picking read the saved revision without editing it. Studio selection is local to the paint editor.

### Pick texture from a projected mesh

In **Sculpt**, choose **Pick texture** in the viewport controls. Once the native view is ready, click the mesh to list contributors at the hit. Focus the viewport and use the arrow keys to move the cursor, **Space** to list contributors and **Escape** to leave picking. Select a listed layer or **Pick top layer** to open Texture paint at that layer.

```text
liris sculpt read-texture-ray surface.json --spec '{"point":[320.5,240.5],"render":{"width":640,"height":480,"view":"material","projection":"perspective","yaw":0,"pitch":0}}' --if-revision 5
liris sculpt pick-texture-ray surface.json --spec '{"point":[320.5,240.5],"render":{"width":640,"height":480,"view":"material","projection":"perspective","yaw":0,"pitch":0}}' --layer ink --if-revision 5
```

Use continuous viewport coordinates measured from the top left. A screen pixel center is at its integer position plus 0.5. The picker resolves the visible triangle's position and perspective-correct UV, then selects the nearest editable pixel in the resolved UDIM. The viewport render uses bilinear filtering. At a UV tile edge, the integer boundary belongs to the next tile. An untextured front surface still occludes a textured rear surface.

Use a saved standalone mesh in the native shaded, color, material, roughness or metallic view, with an orthographic or perspective camera. Explicit scene objects, animated frames, path lighting, wire and UV views require a different workflow. Both commands read a pinned saved revision. Picking changes the editor selection without saving a project edit.

### Leave a project note

In **Projects → Handoff note**, save one note for whoever opens the same file next. All seven workspaces can read and edit the same note. An external agent can read it explicitly. Liris never executes the text.

```sh
liris draw new north-elevation.json --width 480 --height 360
liris draw set-handoff north-elevation.json 'Check the east margin.' --if-revision 0
liris canvas read-handoff north-elevation.json --if-revision 1
printf '%s\n%s' 'Margin checked.' 'Keep the β label.' | liris docs set-handoff north-elevation.json - --if-revision 1
liris audio read-handoff north-elevation.json --if-revision 2
liris draw clear-handoff north-elevation.json --if-revision 2
```

Saving or clearing increments the project revision and leaves artwork Undo alone. A missing note reads as null. Empty text clears the note. Newlines are normalized to LF and the maximum is 8,192 UTF-8 bytes. Shared snapshots, inspection exports and embedded Smart Objects omit the note. Anyone receiving the original native project file can read it.

### Review edits with an external agent

Use the same Liris build for Studio and the CLI. Current builds read older projects, but earlier builds reject the revision history data saved by a new edit. Keep an untouched copy if you need to return to an older build.

Choose **Revision history** from the project menu. Select two saved revisions in history order and choose **Compare**. The previews show the first artwork board. Pick a changed layer to leave a local comment or restore supported properties. Refresh history after another editor saves.

Here the second editor moves a circle after the first changes the panel color. Revert the fill and leave the circle at its new position.

```sh
liris draw new panel-review.json --width 240 --height 180
liris draw create panel-review.json rectangle panel --x 12 --y 12 --width 216 --height 156 --fill '#1f5b6c'
liris draw create panel-review.json ellipse spot --x 24 --y 24 --width 60 --height 60 --fill '#f2ab63'
liris draw set panel-review.json panel --fill '#714375' --if-revision 2
liris draw move panel-review.json spot --x 146 --y 50 --if-revision 3
liris canvas list-revisions panel-review.json
liris draw compare-revisions panel-review.json 2 3 --if-revision 4
liris draw render-revision panel-review.json 3 --if-revision 4 > review-before.png
liris draw comment-revision panel-review.json 2 3 panel 'Keep the teal panel.' --if-revision 4
liris canvas revert-revision-layer panel-review.json 2 3 panel --if-revision 5
liris draw render panel-review.json review-after.png --if-revision 6
```

Use `revision` as the current write guard and entries from `list-revisions` as the comparison IDs. A comment advances the write guard without adding an artwork snapshot. Comments travel in the project file for as long as the compared snapshots are retained. Older files can include unidentified steps. A selective revert creates one undoable edit for an existing top-level vector layer. It refuses conflicting changes, locked or removed layers, unsupported structure and asset-backed edits.

### Keep a named version

In **Project → Named versions**, save the current document under a name. Each workspace reads the same collection. An agent can recheck the revision and version ID before restoring a previous design.

```sh
liris draw new orchard.json --width 360 --height 240
liris draw create orchard.json ellipse fruit --x 100 --y 40 --width 160 --height 160 --fill '#d96c3c'
liris draw create-version orchard.json apricot 'First color' --if-revision 1
liris canvas list-versions orchard.json --if-revision 2
liris draw set orchard.json fruit --fill '#618966' --if-revision 2
liris photo rename-version orchard.json apricot 'Apricot' --if-revision 3
liris draw restore-version orchard.json apricot --if-revision 4
liris draw undo orchard.json --if-revision 5
liris draw replace-version orchard.json apricot --confirm --if-revision 6
liris draw delete-version orchard.json apricot --confirm --if-revision 7
```

The ID stays the same when a version is renamed or replaced. Restoring adds an Undo step and clears Redo. Saving, renaming, replacing and deleting versions change the project revision while keeping its artwork history. Replace and delete both require confirmation. A project holds up to 16 named versions with names up to 80 characters. These versions survive ordinary history trimming. A save can fail when the project has no space for another snapshot.

A copy of the native file includes its named versions. Older readers may reject files that contain them. Shared sync omits version metadata and assets used only in those versions. A pull preserves local versions. Once you restore a version, its artwork can be shared through the current document or approved history.

### Impose a Canvas printer booklet

Open **Pages → Proof → Printer booklet**. Choose **Saddle stitch** or **Two-up consecutive**, choose a gutter in points, and select **Review booklet**. Switch PDF pages to inspect the left and right slots, including blanks. The review uses the saved publication revision. Downloading creates an RGB PDF of printer spreads at the publication’s physical trim size.

```text
liris canvas preview-booklet field-guide.json --type saddle-stitch --space-between 12.5 --if-revision 7
liris canvas export-booklet field-guide.json printer-spreads.pdf --type saddle-stitch --space-between 12.5 --if-revision 7
liris canvas export-booklet handouts.json pairs.pdf --type two-up-consecutive --if-revision 3
```

Saddle stitch pads to a multiple of four and shows the front and back of each sheet. Consecutive pairs pages in saved reading order and pads the last right slot when needed. The gutter widens the PDF without changing either page’s artwork. Negative CLI gutter values become zero. Use a uniform-page Canvas publication. Overset blocks export until the option to export only content that fits is explicitly accepted. An output path must be new, or use a dash for stdout. The PDF contains no printer-specific controls.

### Start a Canvas numbering section

Open **Pages → Section labels**. Choose the first physical page of the section. Set a starting number or leave it empty to continue the preceding count. Choose the format, an optional prefix and a section marker, then review the resulting labels before applying one undoable edit.

```text
liris canvas read-publication-numbering book.json --if-revision 6
liris canvas preview-publication-numbering book.json --edit '{"kind":"set","page":"page-1","section":{"start":1,"style":"lower-roman","prefix":"F-","include_prefix":true,"marker":"Front matter"}}' --if-revision 6
liris canvas apply-publication-numbering book.json --edit '{"kind":"set","page":"page-1","section":{"start":1,"style":"lower-roman","prefix":"F-","include_prefix":true,"marker":"Front matter"}}' --if-revision 6
```

Sections support standard Arabic, Roman through 3,999, repeated upper/lower letters through 208, and two- through four-digit Arabic padding. Roman uses Arabic above 3,999. Use at most eight printable ASCII characters for the prefix and omit plus or comma. The marker is separate metadata. Hidden or manually overridden folios keep those settings while the page’s logical label follows its section. Numbering edits keep the current paper side and facing layout. Single-page PDF proof adds PDF navigation labels, and a facing proof combines the two labels on each spread. IDML carries supported section fields and reports omitted folio artwork separately. Chapter settings and Kanji numbering are outside this workflow.

### Relink a selection of missing publication artwork

In Canvas, choose **Projects → Relink multiple artwork files** and select local PNG or JPEG files. **Preview matches** shows which recovered frames have an exact filename match, which files are unused and which placements need more evidence. Check the verified placements to restore and choose **Review selected placements**. You can render one affected page before applying. The saved batch takes one Undo step.

```text
liris canvas preview-publication-relink-batch book.json --file map.png --file photo.png --use imported-graphic-4 --use imported-graphic-5 --if-revision 4 --proof-page page-2 --proof-output proof.png
liris canvas apply-publication-relink-batch book.json --file map.png --file photo.png --use imported-graphic-4 --use imported-graphic-5 --if-revision 4 --plan PLAN
```

Use the plan from the preview with the same files, placement IDs and saved revision. An exact basename can serve multiple frames when the import verified the same source. Conflicting basenames, unverified geometry and unmatched links stay unresolved. An explicit folder option reads only its immediate regular files. Imported reference paths are never opened. Relinking keeps verified frame position, size and supported rotation. The replacement uses centered cover.

### Refresh linked artwork

In **Linked assets**, place a PNG or JPEG and give it a source ID. The project stores an embedded copy and a source fingerprint. Move the original and the project still opens. To point to an unchanged file under a different name, compare it and choose **Relink all copies**. To replace the pixels, review the selected file and refresh the link.

A linked picture is also a slot in a template. The slot is a box, and each new picture keeps its proportions in it. With `--fit contain` the whole picture shows. With `--fit cover` no part of the box stays empty: place the layer inside a shape to cut what is too large. `--anchor 0.5,1` puts the picture at the bottom of the box.

```sh
liris draw new wide.json --width 90 --height 40
liris draw create wide.json rectangle field --x 0 --y 0 --width 90 --height 40 --fill '#5d8a66'
liris draw render wide.json wide.png
liris draw new tall.json --width 40 --height 90
liris draw create tall.json ellipse tower --x 0 --y 0 --width 40 --height 90 --fill '#b5483a'
liris draw render tall.json tall.png
liris draw new card.json --width 200 --height 160
liris draw create card.json rectangle paper --x 0 --y 0 --width 200 --height 160 --fill '#f4ead4'
liris draw place-asset-link card.json picture wide.png --source-id hero --x 40 --y 30 --width 120 --height 100 --anchor 0.5,1
liris draw refresh-asset-link card.json picture tall.png
liris draw render card.json card.png
```

The answer to `refresh-asset-link` gives the new position and size. If you move or resize the layer, its new box is the slot. A picture that you stretch to other proportions stays stretched, until you give another `--fit`.

The next example creates two linked copies of one image and updates them together. It compares the new file first, and Python 3 reads the fingerprint from the comparison. With `--source-sha256` a file that changed after the comparison is refused.

```sh
liris draw new tile-art.json --width 60 --height 60
liris draw create tile-art.json ellipse fruit --x 6 --y 6 --width 48 --height 48 --fill '#cf7735'
liris draw render tile-art.json citrus.png
liris draw new stamps.json --width 160 --height 80
liris draw place-asset-link stamps.json stamp citrus.png --source-id orchard --x 10 --y 10 --if-revision 0
liris draw duplicate stamps.json stamp repeat --if-revision 1
liris draw move stamps.json repeat --x 90 --y 10 --if-revision 2
liris draw set tile-art.json fruit --fill '#935096'
liris draw render tile-art.json plum.png
liris canvas compare-asset-link stamps.json stamp plum.png --if-revision 3 > orchard-review.json
liris canvas refresh-asset-link stamps.json stamp plum.png --source-sha256 "$(python3 -c 'import json; print(json.load(open("orchard-review.json"))["candidate"]["sha256"])')" --if-revision 3
liris photo render stamps.json plums.png
printf '%s\n' '{"version":1,"name":"Plain","visibility":{"orchard":false}}' > plain-edition.json
liris canvas preview-asset-variant stamps.json plain-edition.json --if-revision 4
liris canvas apply-asset-variant stamps.json plain-edition.json --if-revision 4
liris draw undo stamps.json --if-revision 5
```

The visibility map uses source IDs. A variant changes all instances of the listed sources in one edit.

### Reuse an editing action

Open **Editing actions** in Draw or Canvas. Choose **Capture next edit**, perform a supported vector edit, then reopen the dialog to download the recipe. Open a second project, choose that file, assign each input layer to its destination, and preview before replaying. If another editor changes the project, preview again.

This example records a recolor, duplication and move as one action. The input selection resolves to `sun`. Replay maps that input to `porthole` and allocates an unused ID for the duplicate. Preview shows the IDs without changing the project. A single undo reverts the replay.

```sh
liris draw new warmup.json --width 160 --height 80
liris draw create warmup.json ellipse sun --x 12 --y 16 --width 48 --height 48 --fill '#c83f42'
liris draw select warmup.json sun
printf '%s\n' '[{"op":"set","id":"@selection","fill":"#276e9c"},{"op":"duplicate","id":"@selection","new_id":"echo"},{"op":"move","id":"echo","x":96,"y":16}]' > repeat.json
liris draw capture-action warmup.json repeat.json --name 'Pair' --if-revision 2 > pair.json
liris canvas inspect-action pair.json
liris canvas new windows.json --width 160 --height 80
liris draw create windows.json ellipse porthole --x 16 --y 16 --width 48 --height 48 --fill '#cb7635'
liris canvas preview-action windows.json pair.json --map '{"sun":"porthole"}' --if-revision 1
liris canvas replay-action windows.json pair.json --map '{"sun":"porthole"}' --if-revision 1
liris canvas render windows.json pair.png
liris canvas undo windows.json --if-revision 2
```

### Run a local extension

Use **Local extensions** in Draw or Canvas to review a command, approve its artwork permission and install it in the current library. Map the input to a layer and preview the result. The registry revision and the project revision must still match when you run the command. **Use last command** keeps non-text choices and asks for text again.

A manifest contains data. Its steps use the supported artwork operations. It cannot execute a program, load a script or request network access. Inspect the manifest before granting permission. Supply the reviewed digest, even if the file changes between inspection and installation.

These commands use a new local library in a clean directory. Python 3 reads the digest from the saved review. The example changes the fill and display name of an explicitly mapped shape.

```sh
printf '%s\n' '{"version":1,"id":"brush","name":"Brush marks","release":"1.0","permissions":["edit-artwork"],"commands":{"tint":{"label":"Tint a shape","parameters":{"paint":{"type":"color","default":"#193f56"},"caption":{"type":"text","default":"First wash"}},"steps":[{"op":"set","id":"mark","fill":{"$input":"paint"},"name":{"$input":"caption"}}]}}}' > brush.json
liris draw inspect-extension brush.json > brush-review.json
mkdir local-tools
liris draw install-extension brush.json --library local-tools --registry-revision 0 --digest "$(python3 -c 'import json; print(json.load(open("brush-review.json"))["digest"])')" --allow-edit true
liris draw list-extensions --library local-tools
liris draw new wash.json --width 160 --height 120
liris draw create wash.json rectangle canvas --x 20 --y 16 --width 120 --height 88 --fill '#1e475b'
liris draw preview-extension wash.json brush tint --library local-tools --registry-revision 1 --digest "$(python3 -c 'import json; print(json.load(open("brush-review.json"))["digest"])')" --if-revision 1 --map '{"mark":"canvas"}' --params '{"paint":"#de7238","caption":"Ochre"}'
liris draw run-extension wash.json brush tint --library local-tools --registry-revision 1 --digest "$(python3 -c 'import json; print(json.load(open("brush-review.json"))["digest"])')" --if-revision 1 --map '{"mark":"canvas"}' --params '{"paint":"#de7238","caption":"Ochre"}'
liris draw inspect wash.json
```

### Record a prediction and outcome

Open **Projects → Inspect app** and capture your owned sample. In **Predictions and outcomes**, give the hypothesis a stable ID, write a prediction, and optionally link saved observations. Record the outcome and notes when you finish reviewing it.

```text
liris inspect-app edit-hypothesis project.json '{"action":"add","id":"first-card","prediction":"The first card opens in Waiting.","observations":["open"]}' --if-revision 1
liris inspect-app edit-hypothesis project.json '{"action":"update","id":"first-card","status":"recorded","outcome":"The authored card opened in Waiting."}' --if-revision 2
```

Reopen the project to see the latest ledger. The local handoff includes predictions, outcomes, notes, links and the saved observations.

### Compare two saved screenshots

Open **Inspect app → Compare saved screenshots**. Select two screenshot observations from the existing approved local capture. Review how many pixels exceed the channel tolerance, the largest channel difference and the changed bounds. The downloads contain the difference mask. The saved observations, project data and revision stay unchanged.

```sh
liris inspect-app compare-images observations.json open review --if-revision 1
liris inspect-app compare-images observations.json open review --if-revision 1 --channel-tolerance 2 --pixel-tolerance 15
liris inspect-app compare-images observations.json open review --if-revision 1 --output png > difference.png
```

Compare equal-size PNGs up to 2,048 pixels per side and 2,073,600 total pixels. RGB is weighted by alpha and rounded to a byte. Alpha is also compared, so hidden RGB in fully transparent pixels does not affect the result. A pixel counts when its largest channel difference exceeds the selected tolerance. The result passes when the count is within the pixel budget. Bounds use zero-based coordinates with exclusive right and bottom edges.

The PNG mask is transparent outside the marked pink pixels. Identical images produce a transparent mask. Unequal sizes appear in the JSON report and have no mask. This command reads saved images from one local capture and performs no new collection.

### Give an external agent a local inspection task

Open **Inspect app** from the project menu. Expand **Capture the local review queue sample**. Choose **Capture current step** before **Mark reviewed**, after it and again after **Send item**. Then review the facts and screenshots, then confirm that you control the example before saving. Only use approved, local input. The project and handoff contain the observed data, including screenshots. Review the ZIP before sharing it.

```sh
liris draw new observations.json --width 240 --height 120
liris inspect-app sample > queue.json
liris inspect-app capture observations.json queue.json --approve-owned true --if-revision 0
liris inspect-app inspect observations.json --if-revision 1
liris inspect-app handoff observations.json task.zip --if-revision 1
liris inspect-app describe verify
```

Give an independent implementation the requirements in `task.json`. Have it record a new capture with its own implementation ID, the same sample and step IDs and its own facts and screenshots. Run `liris inspect-app verify observations.json candidate.json --if-revision 1`. Check `passed`, then inspect the individual behavior and image results to distinguish a missing observation from a mismatch. Liris does not launch an external application or agent.

## Import an SVG

Create an editable project from an SVG. The destination must be new. Use `-` for standard input.

```sh
liris draw import imported.json lake.svg
liris draw set imported.json ridge --fill-rule evenodd
liris draw points imported.json ridge
liris draw export imported.json revised.svg
```

The importer accepts UTF-8 SVG up to 4 MiB with whole or fractional viewport dimensions. When the viewBox and viewport have the same size, the artboard retains the viewBox origin and artwork keeps its original coordinates. It reads rectangles, circles, ellipses, lines, polylines, polygons and paths. It expands relative commands, repeated pairs, horizontal and vertical segments and smooth curves into editable absolute commands. It approximates elliptical arcs with editable cubic Bézier segments of at most a quarter turn each. Each imported path has a 512 KiB and 32,768 segment limit. It keeps groups with multiple children and groups that carry clipping or appearance settings. It applies the transforms of plain single-child wrappers directly to their contents. It supports affine transforms, solid paint, linear and radial gradient fills and nonzero or even-odd fill rules. A group may reference a local clip path containing one shape in user space. Each use becomes an independently editable mask. Imported path coordinates remain local to the original SVG frame. Unsupported features such as text, external images and gradient strokes produce errors. Export writes visible layers only. Use the project file to retain hidden layers, locks and history.

## Open an editable PDF or AI drawing

In Draw, choose **Projects → Open editable PDF or AI** to start a new drawing. **Place editable PDF or AI** adds a page as a cropped group to the current drawing. Pick a page, inspect the preview and review any omissions. Page numbers start at one. Each drawing unit equals one PDF point.

```sh
liris draw new mark.json --width 80 --height 80
liris draw create mark.json path sail --x 10 --y 10 --width 60 --height 60 --d 'M0 60 L42 0 L60 60 Z' --fill '#145866'
liris draw inspect-vector-pdf-export mark.json
liris draw export-vector-pdf mark.json sail.ai
liris draw inspect-vector-pdf sail.ai --page 1
liris draw import-vector-pdf reopened-mark.json sail.ai
liris draw new boats.json --width 180 --height 100
liris draw place-vector-pdf boats.json sail.ai ship --x 16 --y 10 --if-revision 0
liris draw export-vector-pdf boats.json fleet.pdf
```

Use **Export drawing PDF or AI** to export one artboard or all of them. On the CLI, use `--board ID` or `--all true`. Add `--allow-loss true` only after inspecting the reported omissions. The AI file contains portable PDF paths and supported gradients. It omits private Illustrator editing data. Import covers classic PDF 1.0 through 1.7 cross-reference tables. Older PostScript AI, object streams, raster images, unoutlined fonts and some color spaces and effects are outside the editable subset.

## Copy an editable selection between drawings

Choose **Copy selection** in the Projects menu. Switch projects, choose **Paste selection**, review the position, then paste. The same shortcuts as the system clipboard work over the drawing surface. Editing an offset changes the preview. A new revision requires another review.

```sh
liris draw new seal-art.json --width 240 --height 240
liris draw create seal-art.json ellipse outer --x 24 --y 24 --width 192 --height 192 --fill '#1c574d'
liris draw create seal-art.json ellipse center --x 96 --y 96 --width 48 --height 48 --fill '#eadbb1'
liris draw group seal-art.json seal outer center
liris draw copy-selection seal-art.json seal-copy.json --ids seal --if-revision 3
liris canvas new envelope-art.json --width 640 --height 400
liris canvas preview-paste envelope-art.json seal-copy.json --dx 200 --dy 80 --if-revision 0
liris canvas paste-selection envelope-art.json seal-copy.json --dx 200 --dy 80 --if-revision 0
liris canvas render envelope-art.json sealed.png
liris canvas undo envelope-art.json --if-revision 1
```

Use `-` for standard output or input. With no offsets the paste keeps document coordinates. The preview reports fresh IDs, roots, positions and the revision after a successful paste. The copied selection can contain up to 512 layers and groups in 8 MiB, including referenced still images and fonts. For a live symbol, linked color, effect or timed layer, make a static copy or unlink the dependency before transfer. Publication layout is outside the selection format.

## Add and edit text in Draw and Canvas

Choose **Text** or press **T** and click the artboard. Enter the text, choose a supported .ttf or .otf file with TrueType outlines, then apply. To reuse the same typeface, select an embedded font in the editor. Liris embeds the complete font in the project so another machine can edit the lettering without the original file. Use only fonts you have permission to embed and share.

This example uses a local font named `lettering.ttf` in the current directory.

```sh
liris draw new cover.json --width 720 --height 360
liris draw add-text cover.json title --text 'Night Ferry' --font-file lettering.ttf --size 68 --x 48 --y 105 --fill '#243651'
liris canvas set-text cover.json title --text 'Last Ferry' --tracking 40
liris draw inspect cover.json title
liris canvas render cover.json cover.png
liris draw export cover.json cover.svg
liris draw outline-text cover.json title
liris draw undo cover.json
```

Use `--font-file -` to read the font from standard input. To reuse an embedded font by ID, pass the value of `typography.font` from `inspect` as `--font ID`. In a batch, use `add_text`, `set_text` and `outline_text`. They take `font_file` with the path of the file, or `font` with the ID of an embedded font.

The position is the top-left of the logical text box. Size is in pixels (0.1 to 1,296, default 32). Set `--tracking` in thousandths of an em (−500 to 5,000, default 0). For multiple lines, separate lines with a newline. Use `--leading` to set the distance between baselines as a multiple of the size (0.5 to 10, default 1.2) and `--align left|center|right` to position shorter lines. Each line is shaped in one direction, with one font for the layer. Use separate layers for mixed styles or directions.

To fill a box, give `--fit-width`, `--fit-height` or both in place of `--size`. Liris takes the largest size at which the letters fit, and `--x` and `--y` are the top left of the box. `--align` gives the horizontal place in the box, and `--vertical top|middle|bottom` the vertical place. `--max-size` keeps short words from becoming too large.

```sh
liris draw new banner.json --width 720 --height 360
liris draw add-text banner.json title --text 'Night Ferry' --font-file lettering.ttf --x 60 --y 40 --fit-width 600 --fit-height 120 --align center
liris draw set-text banner.json title --text 'The last ferry to the islands'
liris draw render banner.json banner.png
```

The rule stays in the project, so `set-text` with other words gives a new size in the same box. If you move the layer, the box moves with it. `--size` ends the rule. Text on a path and timed titles do not fit a box.

The answer to `add-text`, `set-text` and `apply` has a `text` list with the size and the `bounds` of the written letters. `inside` names the artboard that contains all letters. It is `null` if a letter is outside every artboard.

Keep the Liris project for editable text. The layer uses vector outlines in `d` and stores the text and settings in `typography`. Use `set-text` to revise the lettering and `set` to change its fill, stroke or dimensions. **Outline text** converts it to an ordinary path for node editing. Undo restores the text layer. SVG exports the shapes of the letters. Opening the exported SVG gives you paths.

Text can contain up to 1,024 Unicode characters and 64 lines with at least one visible glyph. Each font file may use up to 4 MiB. Up to 32 fonts can use a combined 16 MiB including history, subject to the project size limit. Complex outlines may reach the layout limit sooner. TrueType collection files (.ttc) and CFF or CFF2 outlines are unsupported.

### Compare local fonts

Choose **Browse local fonts** in the Canvas or Draw text editor. Pick files or, if your browser supports it, a folder. Filter by family or style and select up to two faces. Enter comparison text and open **Sample glyphs** to check individual characters. **Use font** fills the text draft. Save the draft to embed the chosen font. Browsing leaves the project unchanged. The catalog lasts until you reload or leave the page.

You can scan, inspect and preview local fonts without a project. Try them in a folder containing `lettering.ttf`.

```sh
liris canvas scan-fonts . --sample 'Liris 123'
liris canvas inspect-font lettering.ttf --sample 'Café Ω'
liris canvas preview-font lettering.ttf comparison.svg --sample 'Liris 123'
```

`scan-fonts` groups matching .ttf and .otf files by family and lists relative paths for each distinct face. It skips dot-prefixed entries, symbolic links and special files. Inspect `errors` for invalid candidates. A scan accepts up to 8 subdirectory levels, 4,096 directory entries, 128 font files and 64 MiB of font data. Each file can be up to 4 MiB. Exceeding these limits stops the command.

`inspect-font` reports the SHA-256 ID, names, weight, width class, italic flag, units per em, glyph count and variable axes. The `usable` and `reason` fields describe editable text support. Each distinct sample character has a nominal glyph ID or `null` if unavailable. Actual text shaping can combine characters. The sample defaults to `Liris 123` and accepts 1–128 Unicode characters without control characters.

`preview-font` writes a new SVG with outlined text. Supply a supported font and a sample with visible glyphs. Use `-` for font input on either single-file command or for SVG output on `preview-font`. To embed a font for the first time, pass `--font-file` to `add-font`, `add-text`, `set-text` or `text-on-path`. After embedding you can reuse its ID with `--font` in the same project.

### Label and filter project font families

Open **Canvas → Project fonts → Family tags and filters**. Choose an embedded family, enter one tag per line, and optionally mark it as a favorite. Create a smart filter that matches all or any listed tags. Add a favorite condition to limit that filter to starred or unstarred families. Choose a filter or **Favorites** under **Show families**.

```text
liris canvas read-project-font-labels design.json --if-revision 3
liris canvas edit-project-font-labels design.json "{\"action\":\"set_family\",\"font\":\"$FONT\",\"tags\":[\"Editorial\"],\"favorite\":true}" --if-revision 3
liris canvas edit-project-font-labels design.json '{"action":"save_filter","id":"shortlist","name":"Editorial shortlist","tags":["Editorial"],"tag_match":"all","favorite":true}' --if-revision 4
liris canvas read-project-font-labels design.json --filter shortlist --if-revision 5
```

Set `FONT` to a real face digest returned by the first command. The family edit replaces its tags and favorite state together. Use the same saved filter ID to update it, or use `remove_filter` to remove it. Use `@favorites` in place of a filter ID to read starred families.

Families and tags compare exact Unicode spellings. Unnamed fallback faces remain separate. New faces join a saved filter as soon as they meet its family criteria. Labels can survive a temporarily absent family without retaining its font file. These project edits support Undo and leave the existing manual collections independent.

### Export a temporary font session kit

In **Canvas → Project fonts → Font session kit**, choose up to eight embedded faces. Review each face’s technical embedding flags. Download only after confirming your permission to copy and share every full font file. A missing OS/2 table or nonzero `fsType` blocks full-file kit export. The flags alone do not establish permission. The kit carries each chosen original face, including its own variation ranges.

```text
liris canvas read-project-font-labels design.json --if-revision 3
liris canvas preview-font-session design.json --font "$FONT" --if-revision 3
liris canvas export-font-session design.json fonts.zip --font "$FONT" --if-revision 3 --plan "$PLAN" --acknowledge-rights true
```

Set `FONT` to a real face digest from the first command and `PLAN` to the review token. Repeat `--font` for several faces. Use a new ZIP destination. If the saved revision changes, preview again.

On a Fontconfig system, extract the ZIP into a new private directory and follow its README. Set `FONTCONFIG_FILE` to the extracted `fonts.conf`, `FONTCONFIG_PATH` to the extraction directory, and `XDG_CACHE_HOME` to a separate temporary cache for a new process. Use `fc-list` to verify what that process can see. This configuration discovers only the kit fonts. End the process and start normally to leave the session. Liris leaves existing font directories and settings untouched.

### Save fonts with a project

In Canvas or Draw, click the project name and choose **Project fonts**. Give a collection a name and color, save it, then add a supported font file or choose a font already in the project. The font is available in both text editors even before you create a text layer. You can reopen the project without access to the original font file. Only add fonts you have permission to embed.

```sh
liris canvas new posters.json --width 960 --height 540
liris canvas add-font-collection posters.json posters --name Posters --color '#376350'
liris canvas add-font posters.json posters --font-file lettering.ttf
liris canvas set-font-collection posters.json posters --name 'Poster titles'
liris canvas font-collections posters.json
```

Each entry in `font_collections` lists its `id`, `name`, `color` and `fonts`. Copy a face’s `font` ID to use it with `--font` on a text command or to add it to another collection. You can also pass `--font-file -` to read a file from standard input. Variable font settings belong to each text layer.

A project can have up to 32 collections. Each name can contain up to 80 characters. A face shared by several collections and layers uses one copy of the file. Use `liris canvas remove-font PROJECT COLLECTION FONT_ID` to remove one membership or `liris canvas remove-font-collection PROJECT COLLECTION` to remove a collection. Text layers and other collections keep their fonts. Undo history can still contain an embedded font after the last use is removed.

### Collect related font styles

In Canvas or Draw, open **Project fonts** and select a project collection. Choose the local TrueType files for one family. Check the detected family and style names, then apply the selection as one edit. Expand the family row to inspect or remove individual styles.

`canvas add-font-family` accepts repeated `--font-file` paths and `--font` IDs from the project. Provide the current revision. A mixed selection is rejected as one edit. Removing a face from a collection preserves it when a text layer or another collection still uses it.

### Adjust a variable font

In the font browser, select a supported variable TrueType face. Adjust its sliders or enter axis values. **Use font** copies those settings into the draft. You can adjust the axes again when you edit the text. A reset returns them to the font’s defaults.

Start with `inspect-font` to find the four-character tags and ranges for your file. This example uses a variable font named `variable.ttf` with a width axis from 75 to 100 and a weight axis from 100 to 800.

```sh
liris canvas inspect-font variable.ttf
liris canvas preview-font variable.ttf headline.svg --axes '{"wdth":75,"wght":797}'
liris canvas new lettering.json --width 640 --height 240
liris canvas add-text lettering.json headline --font-file variable.ttf --text 'Liris 123' --axes '{"wdth":75,"wght":797}' --x 24 --y 32 --size 64
liris draw set-text lettering.json headline --axes '{"wdth":90,"wght":550}'
liris canvas inspect lettering.json headline
liris draw set-text lettering.json headline --axes '{}'
```

Use `--axes` on `canvas preview-font` and on the Canvas and Draw commands `add-text`, `set-text` and `text-on-path`. Pass `axes` as an object in a batch edit. Axis tags are case sensitive. Each value must be a finite number within the axis range. The object replaces the previous settings, so omitted tags use the font’s defaults. Omit the option to preserve the current settings when editing the same font. Selecting a different font clears the previous overrides. Each text layer can use its own settings while sharing an embedded font.

### Project a path in perspective

In Draw, select a straight-sided path and open **Perspective grid**. Choose **Use normal grid**, pick a side, and preview before applying the projection. To move the artwork along that plane, give the start and end positions of the drag.

```sh
liris draw new panel.json --width 320 --height 220
liris draw create panel.json path sign --x 151 --y 121 --width 24 --height 18 --d 'M 0 0 L 24 0 L 24 18 L 0 18 Z' --fill '#d8542e'
liris draw edit-perspective panel.json '{"action":"normal"}' --if-revision 1
liris draw read-perspective panel.json --if-revision 2
liris draw preview-perspective panel.json '{"action":"attach","id":"sign","plane":"right"}' --if-revision 2
liris draw edit-perspective panel.json '{"action":"attach","id":"sign","plane":"right"}' --if-revision 2
liris draw preview-perspective panel.json '{"action":"move","id":"sign","from":[151,121],"to":[163,128]}' --if-revision 3
liris draw edit-perspective panel.json '{"action":"move","id":"sign","from":[151,121],"to":[163,128]}' --if-revision 3
liris draw export panel.json attached.svg
liris draw edit-perspective panel.json '{"action":"release","id":"sign"}' --if-revision 4
liris draw export panel.json released.svg
```

The grid has two vanishing points. Choose `left` or `right`. A linked path retains its own plane when the visible grid changes. **Release path** keeps the projected outline. SVG contains the geometry. Keep the native file to edit the grid and attachments.

Use an unlocked top-level path at its original scale, with straight segments and a solid fill or stroke. Curves, groups, live effects, text, transformed paths and animated artwork require separate preparation.

### Convert a stroke to editable fills

Select a static path in Draw and open **Outline stroke**. Review the contours before applying the conversion at the saved revision. Caps, joins, dashes and supported transforms affect the preview. An opaque normal-blend fill can remain beneath the new outline.

```text
liris draw preview-outline-stroke art.json mark --if-revision 1
liris draw outline-stroke art.json mark --if-revision 1
```

Edit the resulting filled paths or use Undo to return to the original stroke.

### Pin part of a Draw envelope

Open the envelope editor for an existing shape. Place a pin inside the mesh, then drag it or enter a target coordinate. A newly added pin keeps the current shape. A second pin can hold an adjacent part in place.

```text
liris draw add-envelope-pin art.json panel bend --u 0.6 --v 0.5 --if-revision 1
liris draw move-envelope-pin art.json panel bend --x 100 --y 60 --if-revision 2
liris draw read-envelope art.json panel --if-revision 3
```

Source coordinates are normalized across the shape. Targets use project coordinates before the layer transform. Draw rejects stability violations and sampled folds.

### Put text on a path

Select an unlocked path in Draw or Canvas and choose **Type on path**. This turns the path into a text layer, replacing its fill and stroke with the lettering. Duplicate the path first if you want to keep the original shape. The dashed line and endpoint markers are editing guides. Use **Edit text** to change the interval or the curve. Undo the conversion to get the original path back.

```sh
liris draw new ferry.json --width 540 --height 210
liris draw create ferry.json path arch --x 0 --y 0 --width 540 --height 210 --d 'M40 130 C160 10 290 20 490 110' --fill none --stroke '#245585' --stroke-width 2
liris draw text-on-path ferry.json arch --text 'Late ferry' --font-file lettering.ttf --size 32 --align center --start 0.1 --end 0.9 --offset -4
liris canvas set-text ferry.json arch --text 'Morning ferry' --baseline '{"d":"M40 110 C150 190 300 155 480 56","end":0.95}'
liris draw inspect ferry.json arch
liris canvas render ferry.json ferry.png
```

Use one open or closed contour and one line of text. The path keeps its layer ID, location, coordinate system and transforms. The CLI takes fractions of path length from 0 to 1 for `--start` and `--end`. Studio shows percentages. Positive `--offset` moves the letters down on a horizontal path running from left to right. The offset uses the path's local pixels.

Inspect `typography.baseline` for the guide and `typography.overflow` for letters that did not fit. Liris keeps the complete text so you can widen the interval or reduce the size. In `set-text`, leave out `--baseline` to keep the guide. When updating the baseline, supply its path data in `d`. Omitted start, end and offset values stay unchanged. Use `text_on_path` and `set_text` in a batch. Outlining converts only the visible letters to a path.

## Draw with points and ink

Write the places that a line passes through. Liris makes the smooth curve, so you never calculate a Bezier handle. Give the line a width at each point to draw it like ink.

```sh
liris draw new leaf.json --width 480 --height 320
liris draw apply leaf.json - <<'JSON'
[
  {"op":"create","kind":"path","id":"leaf","points":"60,220* 120,110 250,60 420,70* 390,190 250,260 z","fill":"#8fae6b","stroke":"#20301f","stroke_width":9,"stroke_style":{"light":{"from":[-1,-1],"amount":0.5},"pressure":0.12}},
  {"op":"create","kind":"path","id":"rib","points":"40,262@0 90,205@9 230,135@6 400,78@0","fill":"none","stroke":"#20301f"},
  {"op":"create","kind":"path","id":"vein","points":"173,168 205,190 260,205","fill":"none","stroke":"#20301f","stroke_width":5,"stroke_style":{"profile":"taper-end"}}
]
JSON
liris draw points leaf.json rib
liris draw move-point leaf.json rib --segment 2 --x 240 --y 150
liris draw render leaf.json leaf.png
```

`points` holds one word for each point:

| Form | Meaning |
| --- | --- |
| `120,110` | The curve passes through this place. |
| `60,220*` | A sharp corner. The path is straight between two corners. |
| `90,205@9` | The width of the stroke here, as a part of `stroke_width`. The standard `stroke_width` is 1, so 9 is 9 pixels. |
| `z` | Closes the contour. |
| `;` | Ends an open contour. More points start the next one. |

Widths between two points change smoothly. A width of 0 at an end makes a sharp point. The project keeps the points as you wrote them. `points` lists them, and `move-point` moves one while the curve stays smooth. If you replace the path data or move a Bezier handle, the layer becomes an ordinary path and keeps its look.

A path without `x`, `y`, `width` and `height` uses document pixels. In place of `points`, `d` takes any SVG path data. Liris stores it as absolute `M`, `L`, `Q`, `C` and `Z`.

These settings of `stroke_style` make a drawn line on every vector shape, and need no points:

| Setting | Behavior |
| --- | --- |
| `profile` | `taper` ends in a point on both sides, `taper-start` and `taper-end` on one side. Pairs of position and width, such as `[[0,0],[0.4,1],[1,0]]`, make another shape. |
| `pressure` | From 0 to 1. A slow, irregular change of the width, like a hand. |
| `seed` | Selects another pattern for `pressure`. |
| `light` | `from` is the direction towards the light and `amount` is from 0 to 1. The outline becomes thinner on the lit side and thicker on the far side. |
| `edge` | A second line in another `color`, only where the outline faces the light. It ends in points and follows each change of the shape. `width` is in pixels, and `offset` moves it from the middle of the outline to the outside. `from` is the direction towards the light. Without it, the edge takes the direction of `light`. |

For a bright edge on the lit side of a shape:

```sh
liris draw new lantern.json --width 320 --height 320
liris draw create lantern.json path lantern --points '110,90* 210,90* 240,230 160,270 80,230 z' --fill '#3d2b2f' --stroke '#120c0e' --stroke-width 10 --stroke-style '{"light":{"from":[-1,-0.3],"amount":0.45},"edge":{"color":"#ffb84d","width":6,"offset":4}}'
liris draw render lantern.json lantern.png
```

The light belongs to the shape: if you rotate the shape with `transform`, the direction of `light` and `edge` turns with it. They work together with each other, and with caps and joins. They exclude dashes and need `scaling` set to `transform`. Use `outline-stroke` to turn the line into a filled path. PDF, Penpot, Sketch and Lottie exports contain the filled shape of the line.

## Style a stroke

Select an outlined shape in Draw or Video and open **Stroke style**. Set the cap at the ends of open lines, choose a join for corners and enter dash lengths separated by spaces or commas. The preview updates while you edit. Choose **Apply style** to save the settings.

```sh
liris draw set imported.json ridge --stroke '#284333' --stroke-width 4 --stroke-style '{"cap":"round","join":"bevel","dashes":[12,6,2,6],"dash_offset":-3.5}'
liris draw export imported.json dashed.svg
liris draw set imported.json ridge --stroke-style '{}'
```

Use `--stroke-style` with `create` or `set`. Each edit replaces the entire style. The empty object restores the defaults without changing stroke color or width. Set `cap` to `butt` (default), `round` or `square`. Set `join` to `miter` (default), `round` or `bevel`. The default `miter_limit` is 4. Values must be at least 1.

Choose **Stroke scaling** to control how the stroke follows changes in size. The same rule applies to the dash lengths and offset.

| `scaling` | Behavior |
| --- | --- |
| `transform` | Follows both axes of the artwork. This is the default. |
| `fixed` | Keeps the width in document pixels, even under a group transform. |
| `uniform` | Multiplies the width by the square root of the change in area. Doubling both dimensions doubles the width. Doubling the width while halving the height leaves the stroke unchanged. |

Zoom and raster output scale magnify the result in all three modes. Fixed and uniform strokes use SVG’s `non-scaling-stroke` vector effect. Liris includes the uniform scale factor in the SVG for reimport. Other SVG viewers can keep the stroke at screen width when zooming. To include either style in Lottie, choose **Rendered frames**.

The `dashes` array alternates painted lengths and gaps. An empty array gives a solid stroke. For a dotted line, use a round cap and `[0,12]`. Lengths must be nonnegative and a nonempty pattern must have a positive total. Liris repeats an odd-length list twice and stores up to 64 lengths after expansion. Use `dash_offset` to shift the pattern in either direction. The default is zero.

To limit rendering work, Liris estimates the number of dash intervals across the drawing from path lengths and control polygons. A project can use up to 131,072 estimated intervals.

## Edit gradient fills

In Draw, select a shape and choose **Linear** or **Radial** under **Fill**. Select a stop to edit its color, position and opacity. Use **Geometry** for direction, coordinates and spread. Choose **Apply fill** to save the edits together or **Discard** to revert the preview.

```sh
liris draw set imported.json ridge --gradient '{"kind":"linear","x1":0,"y1":0,"x2":0,"y2":1,"stops":[{"offset":0,"color":"#77977c"},{"offset":0.55,"color":"#2b6963"},{"offset":1,"color":"#123643"}]}'
liris draw set imported.json sun --gradient '{"kind":"radial","cx":0.5,"cy":0.5,"r":0.5,"fx":0.35,"fy":0.28,"stops":[{"offset":0,"color":"#fff6bf"},{"offset":1,"color":"#fa5737","opacity":0.9}]}'
liris draw export imported.json sunset.svg
liris draw import sunset.json sunset.svg
liris draw inspect sunset.json sun
```

Use `--gradient` on `create` or `set`. Each fill accepts 2 to 64 stops in ascending order of offset. Equal offsets create a hard transition. Offsets and optional stop opacity range from 0 to 1. Colors accept `#RGB` or `#RRGGBB`. Inspection exposes the full `gradient` and its first color in `fill`. Setting `--fill` replaces the gradient. Use only one of these flags per command.

By default, coordinates are fractions of the shape bounds. Use `"units":"userSpaceOnUse"` for local artwork coordinates. Linear fills default to a horizontal transition from left to right. A radial fill defaults to a centered circle of radius 0.5 in object coordinates. Its focus follows its center unless you set `fx` or `fy`. Use `spread` to choose `pad`, `repeat` or `reflect` outside the stops. An optional `transform` takes six numbers in SVG matrix order.

SVG import resolves local gradient references in `defs`. Each layer gets its own editable copy. Gradients apply to fills only. Give both shapes solid or empty fills before combining them with a boolean operation.

Use **Midpoint to next %** to shift the halfway color between distinct stops, or **Reverse** to change direction. For a stop on the CLI, use `"midpoint":0.35` to put that halfway color 35% of the way to the next stop. Supported values run from 0.13 to 0.87. A repeating or reflected gradient can specify `"repeats":3` to fit three periods across the vector.

### Share a gradient between drawings

In Draw or Canvas, open **Gradient presets** from the project menu. Save a selected gradient, apply it to other layers or exchange a JSON collection. Applying a preset copies editable stops. A target with the same gradient type keeps its own placement. Removing a preset leaves the applied paint intact.

```sh
liris draw new sunrise.json --width 240 --height 128
liris draw create sunrise.json ellipse disc --x 12 --y 16 --width 96 --height 96 --fill '#ffcd75'
liris draw set sunrise.json disc --gradient '{"kind":"linear","x1":0,"y1":0,"x2":0,"y2":1,"stops":[{"offset":0,"color":"#ffcd75"},{"offset":0.58,"color":"#ac415a"},{"offset":1,"color":"#301f45"}]}'
liris draw save-gradient-preset sunrise.json dusk --from disc --name 'Evening sky' --if-revision 2
liris draw export-gradient-presets sunrise.json evening-gradients.json --if-revision 3
liris canvas new banner.json --width 384 --height 144
liris draw create banner.json rectangle band --x 8 --y 8 --width 368 --height 128
liris canvas import-gradient-presets banner.json evening-gradients.json --if-revision 1
liris canvas gradient-presets banner.json --if-revision 2
liris canvas apply-gradient-preset banner.json dusk band --if-revision 2
liris canvas remove-gradient-preset banner.json dusk --if-revision 3
liris draw export banner.json evening.svg
```

A project holds up to 32 presets. Use `--replace true` to replace a matching ID. Import accepts up to 512 KiB. Presets cover linear and radial fills.

### Make a repeating tile

In Draw, select the artwork for a tile. Open **Projects → Patterns and live effects**. Name a pattern, choose grid or staggered rows or columns, then apply the fill to another shape. This example draws a flower from four shapes. The card has a separate shadow.

```sh
liris draw new garden.json --width 384 --height 216
liris draw create garden.json path petal --x 17 --y 0 --width 24 --height 34 --d 'M12 0 Q35 23 12 34 Q-11 23 12 0 Z' --fill '#fb9c74'
liris draw create garden.json path leaf --x 0 --y 18 --width 28 --height 25 --d 'M0 0 Q25 1 28 25 Q1 22 0 0 Z' --fill '#9ed5b6'
liris draw create garden.json path bud --x 30 --y 18 --width 28 --height 25 --d 'M28 0 Q3 1 0 25 Q27 22 28 0 Z' --fill '#468786'
liris draw create garden.json ellipse seed --x 25 --y 17 --width 8 --height 8 --fill '#ffdc90'
liris draw create-pattern garden.json blossom petal leaf bud seed --width 68 --height 57 --layout brick-row --offset 0.5
liris draw create garden.json rectangle paper --x 0 --y 0 --width 384 --height 216 --fill '#f9e5c3'
liris draw create garden.json rectangle card --x 24 --y 20 --width 336 --height 176 --fill '#173b4c'
liris draw add-live-effect garden.json card --kind drop-shadow --x 0 --y 6 --blur 9 --color '#6e3c2e' --opacity 0.5
liris draw create garden.json rectangle print --x 24 --y 20 --width 336 --height 176 --fill '#173b4c'
liris draw bind-pattern garden.json print blossom --matrix 1,0,0,1,22,23
liris draw read-appearance garden.json print
liris draw export garden.json garden.svg
liris draw import returned-garden.json garden.svg
liris draw render returned-garden.json cloth.png --scale 2
```

The swatch copies its artwork. Later edits to the original shapes leave it unchanged. To revise every bound fill, use **Place editable copy**, edit that copy, then use **Replace tile artwork**. Use `set-pattern` for tile spacing and `bind-pattern` with a six-number matrix for the placement on one shape. Use `clear-pattern` to restore its solid fill before removing a bound swatch.

## Draw a whole page in one batch

`apply` takes a list of operations, as one edit and one Undo step. If one operation fails, nothing is saved. Each command that changes the project is an operation too:

- Write the name of the command with underscores in `op`, such as `add_live_effect`.
- Write its arguments and options by name, such as `"fit_width":380`. The object of the command is `id`.
- A list is a JSON list, such as `"translate":[10,20]`.
- A path starts at the folder where you run the command.

```sh
liris draw new sign.json --width 480 --height 200
liris draw apply sign.json - <<'JSON'
[
  {"op":"create","kind":"rectangle","id":"board","x":40,"y":40,"width":400,"height":120,"fill":"#2c4a52"},
  {"op":"add_text","id":"words","text":"Low tide","font_file":"lettering.ttf","x":60,"y":60,"fit_width":360,"fit_height":80,"align":"center","fill":"#f4e9cf"},
  {"op":"make_envelope","id":"words","bend":0.2},
  {"op":"add_live_effect","id":"words","kind":"outline","width":4,"color":"#1b2b30"}
]
JSON
```

An error names the operation: `change 3 (make_envelope "words"): ...`. One answer lists up to 10 errors that do not depend on each other. `draw describe apply` lists the operations, and `draw describe add_text` shows one of them.

## Add a shadow, a blur or an outline

An effect works on everything that an object draws. The object can be a shape, live text, a picture, a symbol instance or a group. An effect on a group sees one silhouette, so an outline goes around the whole group and one shadow falls from it.

```sh
liris draw new badge.json --width 420 --height 220
liris draw apply badge.json - <<'JSON'
[
  {"op":"create","kind":"rectangle","id":"sky","x":0,"y":0,"width":420,"height":220,"fill":"#3f7f8c"},
  {"op":"create","kind":"ellipse","id":"left","x":70,"y":70,"width":120,"height":90,"fill":"#f4b860"},
  {"op":"create","kind":"ellipse","id":"right","x":230,"y":60,"width":120,"height":100,"fill":"#e2725b"},
  {"op":"create","kind":"path","id":"wire","points":"150,110@0 210,60@9 270,110@0","fill":"none","stroke":"#26343a"},
  {"op":"group","id":"badge","members":["left","right","wire"]},
  {"op":"add_live_effect","id":"badge","kind":"outline","width":8,"color":"#fff6e0"},
  {"op":"add_live_effect","id":"badge","kind":"drop-shadow","x":0,"y":6,"blur":10,"opacity":0.45}
]
JSON
liris draw render badge.json badge.png
```

Effects run in order: here the shadow falls from the outlined group. The numbers use the pixels of the parent, so a scaled object keeps the width of its outline. The command `draw add-live-effect` adds one effect, and `draw describe add-live-effect` lists the settings. In Studio, open **Projects → Patterns and live effects** and choose **Live effects** to add, reorder, bypass or remove them. SVG export omits bypassed effects, so keep the project to restore them.

## Place an object by name

An object keeps the same place on the page when you move it in the paint order. Use the names of other objects:

```sh
liris draw new mug.json --width 320 --height 240
liris draw create mug.json rectangle table --x 0 --y 170 --width 320 --height 70 --fill '#8a5a3b'
liris draw create mug.json path cup --points '90,60* 210,60* 200,190 150,204 100,190 z' --fill '#e8dcc4' --stroke '#2b2320' --stroke-width 6
liris draw create mug.json rectangle wall --x 0 --y 0 --width 320 --height 170 --fill '#c9d8d2' --to back
liris draw create mug.json path shade --points '165,40* 230,40* 230,220* 140,220* 178,130' --fill '#b9a88a' --inside cup
liris draw create mug.json path stripe --points '80,110 150,122 220,110' --fill none --stroke '#b5483a' --stroke-width 14 --inside cup
liris draw create mug.json path handle --points '205,90@1 256,110@1.3 202,160@1' --fill none --stroke '#2b2320' --stroke-width 12 --below cup
liris draw reorder mug.json stripe --below shade
liris draw render mug.json mug.png
```

| Option | Place |
| --- | --- |
| `--above ID`, `--below ID` | Next to that object, in the same group. |
| `--to front`, `--to back` | The end of its group. |
| `--index N` | Behind it are N objects of its group. A group counts as one object. |
| `--inside GROUP` | Into a group. Without another option it goes to the front. |
| `--inside SHAPE` | Into a shape, which cuts it to its outline. |
| `--inside page` | Out of all groups. |

`reorder` takes them for a layer or a group. A group that loses its last member goes away. `create`, `add-text`, `text-on-path`, `duplicate` and `group` take them too, and so do the same operations in a batch, for example `"inside":"cup"`.

A shape with content keeps its fill below the content and its stroke above it. There is one outline to change: edit the points of `cup` and the content is cut to the new outline.

`cup` is now the cup with everything in it:

```sh
liris draw move mug.json cup --x 12 --y 0
liris draw transform mug.json cup --rotate 4 --origin 150,120
liris draw set mug.json cup --opacity 0.9
liris draw duplicate mug.json cup bowl
liris draw transform mug.json bowl --translate -60,20
liris draw delete mug.json bowl
```

| Command on `cup` | Changes |
| --- | --- |
| `move`, `transform`, `align`, `distribute`, `reorder`, `group`, `duplicate`, `delete` | The shape and its content |
| `set --opacity`, `--visible` or `--blend`, live effects, keys, expressions, a new envelope | The shape and its content |
| `set --fill`, `--stroke`, `--points`, `--width` or `--height`, `move-point`, patterns | The outline only |

Liris keeps the shape and its content in a clipped group, here `cup-inside`. You do not need that name. `inspect mug.json cup` shows the group under `inside`, with its members, transform and opacity. To cut objects with a shape that moves on its own, use `group` and `clip` as in the next section.

## Copy and delete objects

`duplicate` and `delete` take a layer or a group, at any depth. A group goes with everything in it. A group that loses its last member goes too.

A copy is in front in the same group. `--above`, `--below`, `--to` and `--inside` give it another place. The new ID names the copy, and its members get names from it:

| Original | In `duplicate drawing.json cup bowl` |
| --- | --- |
| `cup` | `bowl` |
| `cup-handle` | `bowl-handle` |
| `shade` | `bowl-shade` |

If a name is taken, Liris adds a number. The answer lists all new names under `ids`.

## Group, transform and clip

Group one or more objects of the same group by ID. Membership follows the original paint order, with the group occupying the position of its frontmost member. Groups can contain groups. Use a leaf layer for the active selection.

```sh
liris draw group lake.json landscape sun ridge
liris draw transform lake.json landscape --scale 0.8,0.8 --origin 480,360
liris draw transform lake.json landscape --rotate 8 --origin 480,360
liris draw create lake.json rectangle window --x 100 --y 60 --width 760 --height 600
liris draw group lake.json framed landscape window
liris draw clip lake.json framed window
liris draw inspect lake.json framed
liris draw bounds lake.json framed
liris draw export lake.json framed.svg
liris draw unclip lake.json framed
liris draw ungroup lake.json framed
```

Use exactly one of `--translate X,Y`, `--rotate DEGREES`, `--scale X,Y` or `--matrix a,b,c,d,e,f` with `transform`. Transforms apply in the parent's coordinate space. Positive angles turn clockwise. Rotations and scaling use the origin (0, 0) by default. The six matrix numbers follow SVG order. Use `inspect` to read the accumulated matrix on an individual object.

Use `liris draw bounds PROJECT ID` to measure a layer, group or `@selection`. The response gives the saved revision and the axis-aligned box in document pixels after all transforms. Measurements include hidden and locked geometry and exclude stroke width. A clipped group returns the bounds of its mask. Query a child directly for its full bounds before clipping.

Clipping uses a shape or path directly inside the group. It clears the mask's fill and stroke and moves it behind the other members. You can set a new fill behind the artwork or stroke in front. Releasing the clip keeps its current paint. Undo the clip to restore the earlier paint and order. Unclip before ungrouping. Ungrouping carries transforms over to the children. Keep the native project to preserve editable groups and masks.

## Align and distribute artwork

In Draw choose **Select multiple** in Layers. In Canvas open **Layers** in the inspector first. Pick layers or groups, then choose **Arrange**. Align edges or centers, distribute them at equal intervals or choose **Equal gaps** to space objects of different widths or heights. Leave one axis at **No change** to keep its current positions.

This example aligns three blocks along the bottom of the main artboard and spaces them across its width. Then it fixes the middle block in place and sets a 12-pixel gap to either side.

```sh
liris canvas new row.json --width 360 --height 120
liris draw create row.json rectangle start --x 12 --y 20 --width 40 --height 70 --fill '#286b78'
liris draw create row.json rectangle middle --x 75 --y 25 --width 80 --height 54 --fill '#fa6c3d'
liris draw create row.json rectangle end --x 250 --y 45 --width 55 --height 60 --fill '#e2ac52'
liris canvas align row.json start middle end --vertical bottom --board main
liris canvas distribute row.json start middle end --horizontal gap --board main
liris draw distribute row.json start middle end --horizontal gap --key middle --spacing 12
liris draw bounds row.json start
```

Use `--horizontal left|center|right`, `--vertical top|center|bottom` or both. For distribution, either axis also accepts `gap`. Targets work as follows.

- With no target, alignment uses the combined bounds of two or more items. Distribution needs three or more items and keeps the outermost positions fixed.
- With `--board ID`, align one or more items to an artboard or distribute two or more across its full width or height.
- With `--key ID`, one of the listed items stays fixed. For distribution also set `--spacing` to the distance between corresponding edges or centers, or between adjacent items for `gap`. Negative gaps overlap items.

Arrangement moves items in document coordinates using geometric bounds before animation. Stroke width is excluded. A group with a layout uses its frame. Other clipped groups use their mask. Items can belong to different groups. Exclude locked items and avoid picking a group along with any of its descendants. Layer order and the saved selection stay unchanged.

## Lay out a frame in Canvas

In **Layers**, choose **Select multiple**, pick at least two unlocked siblings and choose **Create frame**. To use an existing group, select it and open **Frame**. Change the direction, alignment, gap or padding and choose **Apply layout**. Drag the lower right corner to resize fixed dimensions or choose **Hug** to size an axis automatically. Children keep their own sizes by default.

Use the three layers from the previous example. The first command groups the layers and lays them out in one edit. The next two commands change the frame and widen a child. Its neighbors move automatically.

```sh
liris canvas add-frame row.json tiles start middle end --x 10 --y 10 --width 340 --height 100 --padding 12 --gap 10 --justify center --align center
liris canvas set-frame row.json tiles --padding 8,12,8,12 --hug-height true
liris draw set row.json middle --width 96
liris draw bounds row.json tiles
liris canvas inspect row.json
liris canvas render row.json tiles.png
liris canvas clear-frame row.json tiles
```

Choose `--direction row|column`. Use `--justify start|center|end` for a fixed gap, including negative values to overlap items. Use `between`, `around` or `evenly` to distribute spare space automatically. With a hugged main axis the gap contributes to the frame size before distribution. Use `--align start|center|end` across the flow. Padding takes one nonnegative value or four in top, right, bottom, left order.

Frames follow the group's back-to-front member order. Hidden members and dedicated clip masks take no space. Layout uses geometric bounds in group-local coordinates. Nested frames reflow from the inside out, so changing a child can resize its ancestors. A frame adds no background or clip to the artwork. An artboard still controls the export viewport. Animation runs on top of the saved layout.

`set-frame` patches a saved layout. For a group without a frame supply x, y, width and height. `clear-frame` leaves the group and its arranged children in place. A surrounding layout can then reposition that group by its artwork bounds. Both commands accept `@selection` for the selected layer's immediate parent. In a batch, `set_frame` replaces the entire layout. Use `liris canvas describe set-frame` for the fields and defaults.

### Stretch individual items

In **Frame → Item sizing**, choose a direct child. Set its width or height to **Fill**, add optional limits, then choose **Apply item**. **Reset item** restores ordinary flow at the current size. Choose **Absolute** to keep the current position and size while other items reflow around the available space. An absolute item reserves no space.

The previous example left the group intact. Give it a frame again and stretch the middle and last blocks. The middle block stops growing at 112 pixels. Any remaining width goes to the last block.

```sh
liris canvas set-frame row.json tiles --x 10 --y 10 --width 340 --height 100 --padding 12 --gap 10
liris canvas set-frame-item row.json middle --fill-width true --max-width 112
liris canvas set-frame-item row.json end --fill-width true --min-width 80
liris draw bounds row.json end
liris canvas set-frame row.json tiles --width 320
liris canvas set-frame-item row.json middle --max-width none
liris canvas clear-frame-item row.json end
liris canvas set-frame-item row.json end --absolute true
liris canvas inspect row.json
```

Fill works on rectangles, ellipses and nested frames with translation only. A nested frame must have Hug turned off on the axis it fills. Enabling Fill along the flow freezes the parent's hugged dimension at its current size. Across the flow, hugged frames measure the children with fixed sizes first. A filled child must have positive space or a positive minimum. In a tight frame minimums can push content outside the frame.

Fixed gaps reserve space before distribution. Automatic spacing divides the space left after sizing. Each filled axis accepts a nonnegative minimum and a positive maximum. Use `none` to remove a limit. Turning off Fill clears limits on that axis. When switching a stretching item to absolute positioning, also turn off its filled axes.

`set-frame-item` edits individual settings. Batch changes use `set_frame_item` to replace settings and `clear_frame_item` to remove them. Both accept `@selection` for the selected child. Use `liris canvas describe set-frame-item` for an example.

### Suggest a layout from artwork

In **Canvas**, select sibling layers or an ordinary group and choose **Suggest layout**. Preview the positions and review which elements would stay fixed. **Apply suggestion** turns the arrangement into editable frames. Change the gap to see the contents move together.

```sh
liris canvas new trio.json --width 480 --height 180
liris draw create trio.json rectangle berry --x 30 --y 30 --width 96 --height 96 --fill '#a6364c'
liris draw create trio.json ellipse honey --x 140 --y 30 --width 96 --height 96 --fill '#dba24e'
liris draw create trio.json rectangle pine --x 264 --y 30 --width 96 --height 96 --fill '#205349'
liris canvas suggest-layout trio.json trio berry honey pine --direction row --if-revision 3
liris canvas apply-layout-suggestion trio.json trio berry honey pine --direction row --if-revision 3
liris canvas set-frame trio.json trio --gap 35 --if-revision 4
liris canvas render trio.json spacing.png
```

Omit the direction to infer a layout. The preview reports the original and proposed bounds for each item. A row or column starts with the shortest gap. Grids use explicit tracks. Locked items, mixed parents, framed targets and inseparable overlaps may prevent a suggestion. A stale revision needs a new preview.

### Wrap a frame into rows or columns

Choose **Wrap items** in the Frame inspector. A row needs a fixed width to break into multiple rows. A column needs a fixed height to break into multiple columns. Set the other dimension to **Hug** to fit the resulting lines.

This example returns the last block to the flow and wraps the three blocks from the previous example. Widen the frame to bring them back to one row.

```sh
liris canvas clear-frame-item row.json end
liris canvas clear-frame-item row.json middle
liris canvas set-frame row.json tiles --width 204 --wrap true --line-gap 8 --lines packed --hug-height true
liris canvas render row.json wrapped.png
liris canvas set-frame row.json tiles --width 340
liris draw bounds row.json tiles
```

Each line takes as many items as will fit, in layer order. Filled items count at their minimum size when choosing line breaks. A negative item gap overlaps neighbors after the breaks are chosen. A single oversized item can overflow. Each line distributes its own spare space.

With `--lines packed`, `--line-gap` sets the distance between rows or columns. Negative values overlap them. With `--lines between`, available space spreads the lines apart. Alignment positions the block of lines and the items within each line. Use `--wrap false` to return to a single line without clearing the saved line settings.

### Arrange items in a grid

Select the frame in **Layers**, set **Direction** to **Grid** and choose the number of columns and rows. With automatic placement, the first visible item in paint order starts at the top left. Each row fills from left to right. If necessary, the frame adds rows below the configured rows. Hidden items, clip masks and absolute items leave their cells available to other children.

Use the existing `tiles` group. Give the first column its content width, keep the second at 100 pixels and let the third take the remaining space. Then switch to proportional widths and stretch the last block inside its cell.

```sh
liris canvas set-frame row.json tiles --direction grid --rows 1 --columns 3 --width 340 --height 100 --hug-height false --gap 8 --line-gap 6 --justify center --align center
liris canvas set-frame row.json tiles --column-tracks auto,100,1fr
liris canvas render row.json columns.png
liris canvas set-frame row.json tiles --column-tracks 1fr,2fr,1fr
liris canvas set-frame-item row.json end --fill-width true
liris draw bounds row.json end
liris canvas render row.json weighted.png
```

In **Custom track sizes**, enter one value per column or row, separated by spaces or commas. Leave the field empty for equal sizes. A positive number sets a pixel size. An `auto` track fits the largest item on that axis. Items set to Fill contribute their minimum. After fixed sizes, automatic sizes and gaps, the remaining space is shared by weight. A `2fr` track receives twice the space of a `1fr` track. On a hugged axis weighted tracks fit their contents. A cell can be smaller than its artwork.

Use `--columns` and `--rows` for 1 to 128 configured tracks per axis. Each defaults to two. Supplying a count alone restores equal sizing on that axis. A comma-separated list for `--column-tracks` or `--row-tracks` sets the count automatically. Use `none` for equal sizing without changing the count. The grid uses `--gap` between columns and `--line-gap` between rows. Choose `start`, `center` or `end` with `--justify` for horizontal and `--align` for vertical alignment within each cell.

### Position an item in a grid

In a grid frame’s item controls, choose a child and use **Grid placement**. Studio counts from 1. The CLI and JSON count from 0 through 127. Leave a position blank in Studio or use `auto` in the CLI to let the grid choose it. Each span counts tracks, from 1 through 128.

Pin the last block across the first two columns. Its saved Fill setting stretches it across both cells and the gap. Then return it to automatic placement.

```sh
liris canvas set-frame row.json tiles --hug-height true
liris canvas set-frame-item row.json end --column 0 --row 0 --column-span 2 --vertical end
liris canvas render row.json pinned.png
liris canvas set-frame-item row.json end --column auto --row auto --column-span 1 --vertical auto
```

Items with both coordinates set reserve space first and may overlap. With only a column set, the grid searches down that column for room. With only a row set, it tries each column in order and falls back to the first column if the row is full. Column positions and spans clamp to fit. Rows can extend the grid.

Use `--row-span` to cover multiple rows. Set `--horizontal` or `--vertical` to `start`, `center` or `end` to align within the whole span. Use `auto` to inherit the frame’s alignment again. Grid settings stay saved when an item becomes absolute or the frame switches to rows or columns.

## Combine two shapes

```sh
liris draw new badge.json --width 192 --height 96
liris draw create badge.json rectangle base --x 10 --y 15 --width 86 --height 48 --fill '#205c68'
liris draw create badge.json ellipse disk --x 53 --y 3 --width 48 --height 44 --fill '#fe824e'
liris draw combine badge.json badge base disk --mode subtract
liris draw points badge.json @selection
liris draw export badge.json badge.svg
```

The command replaces two unlocked, visible top-level layers with a selected, editable path. Undo restores both inputs. Paint order determines which layer is in front regardless of argument order. Use `union`, `intersect` or `exclude` to keep front paint. Use `subtract` to cut the front shape from the back and keep back paint. Use `reverse-subtract` to cut the back shape from the front and keep front paint.

Each path input can have up to 128 commands and 64 KiB of path data. A combination can have up to 16,384 edges after splitting at intersections. The resulting path can have up to 4,096 commands and 512 KiB of data. Unfilled paths must close their contours. Empty results, unsupported stroke transforms and geometry too small at the working precision return an error without saving the change.

## Bend a shape, a word or a group

An envelope bends everything in it with one mesh: a shape, live text or a whole group. `--bend` makes an arch. The number is the height of the arch as a part of the width, and a negative number hangs the middle down.

```sh
liris draw new sign.json --width 520 --height 240
liris draw create sign.json rectangle board --x 40 --y 130 --width 440 --height 70 --fill '#b5483a' --stroke '#2b2320' --stroke-width 5
liris draw create sign.json path wave --points '70,165@2 150,145@7 260,185@7 370,145@7 450,165@2' --fill none --stroke '#f4ead4'
liris draw group sign.json banner board wave
liris draw make-envelope sign.json banner --bend 0.2
liris draw render sign.json sign.png
```

The members stay editable. Change the words of a text in the group, and the new words fill the same arch. A stroke keeps its width. Effects on the group follow the bent artwork. Pictures, symbols, pattern fills and animated members cannot bend. To move a bent sign in time, animate its group.

For another form, move the points of the mesh. In Studio, select a rectangle, ellipse, path or text in Draw. Choose **Make envelope** and turn on **Mesh controls**. Drag a point or enter its coordinates. A corner or edge handle changes the curvature. You can still edit the source path. SVG and PNG exports show the warped artwork.

```sh
liris draw new ribbon.json --width 240 --height 180
liris draw create ribbon.json rectangle banner --x 30 --y 40 --width 180 --height 90 --fill '#296f9d'
liris draw make-envelope ribbon.json banner --rows 2 --columns 2 --if-revision 1
liris draw read-envelope ribbon.json banner --if-revision 2
liris draw set-envelope-point ribbon.json banner 1 --x 120 --y 18 --if-revision 2
liris draw set-envelope-point ribbon.json banner 4 --x 132 --y 110 --if-revision 3
liris draw set-envelope-point ribbon.json banner 1 --handle right --x 139 --y 11 --if-revision 4
liris draw export ribbon.json arch.svg
liris draw release-envelope ribbon.json banner --if-revision 5
liris draw undo ribbon.json --if-revision 6
liris draw expand-envelope ribbon.json banner --if-revision 7
```

Choose one to four rows and columns of patches. Points start at zero and run left to right, then top to bottom. Coordinates are in drawing units before layer and group transforms. Mesh edits that collapse or fold a patch are refused. **Release envelope** recovers the editable source. **Expand envelope** keeps the warped outline as a regular path. Studio shows bent groups, but only the commands edit the mesh of a group.

## Keep a compound editable in Draw

Select **Layers**, choose several shapes and use **Compound or split**. Their layer order determines the operation. You can also open **Projects → Compounds and Pathfinder** to edit the mode of an individual member. Select **Edit member** for geometry and path points.

Here the circular cutout stays editable while you move it. The exported SVG contains the visible path. The last two commands turn the compound into a path and undo that change.

```sh
liris draw new guild.json --width 288 --height 160
liris draw create guild.json rectangle back --x 24 --y 24 --width 124 --height 96 --fill '#18465c'
liris draw create guild.json ellipse cut --x 80 --y 18 --width 68 --height 68 --fill '#ef9456'
liris draw create guild.json rectangle front --x 134 --y 48 --width 130 --height 86 --fill '#ac5138'
liris draw make-compound guild.json emblem back cut front --mode add
liris draw set-compound-mode guild.json emblem cut --mode subtract
liris draw move guild.json cut --x 72 --y 29
liris draw read-compounds guild.json
liris draw export guild.json emblem.svg
liris draw expand-compound guild.json emblem --if-revision 6
liris draw undo guild.json --if-revision 7
```

Choose `add`, `subtract`, `intersect` or `exclude`. Use `move-compound-member` to change the stacking order or `release-compound` to restore the individual shapes. The project retains the live members. SVG and bitmap exports show their current result.

For independent pieces, start with ordinary overlapping shapes. Use `divide-shapes` to split at intersections and keep strokes, `trim-shapes` to keep the visible fill of each shape or `crop-shapes` to cut the lower shapes with the top shape. Each takes a project, a new result ID and the source IDs. Undo reverses the whole operation.

## Frame artwork in Canvas

A drawing starts with one artboard named Artboard 1 and ID `main`. An artboard frames a region in document coordinates. Adding, moving or removing a frame leaves the artwork in place.

```sh
liris canvas new card.json --width 31.25 --height 20.25
liris canvas render card.json card.png --scale 2
liris canvas boards lake.json
liris canvas add-board lake.json detail --name Detail --x 360 --y 60 --width 440 --height 360
liris draw export lake.json detail.svg --board detail
liris canvas set-board lake.json detail --name 'Lake detail' --x 300
liris canvas reorder-board lake.json detail --index 0
liris canvas export lake.json frames --range 1-2
liris canvas set-board lake.json detail --locked true
liris canvas set-board lake.json detail --locked false
liris canvas remove-board lake.json detail
```

Use an ID of up to 128 ASCII characters, starting with a letter or underscore and containing letters, digits, underscores, periods or hyphens. Artboard names may contain spaces. Project and artboard sizes can include fractional pixels. Each dimension must be between 1 and 4,294,967,295 pixels. Unlock a locked board before changing it. Keep at least one board.

Reordering uses zero-based indices. SVG export defaults to the first board. Use `--board ID` to export one viewport, or `--range 1-3,5` for one-based board numbers in document order. Ranges require a new directory and write one SVG per board. Each output filename starts with its board number. If a later file fails, the directory retains completed exports. Keep the project file to preserve the full set of artboards.

### Simplify a line drawing

Select a path in **Draw** and choose **Simplify path**. Compare the outlines, review the number of anchors and check the largest deviation before applying. The tolerance uses document pixels after transforms. Set `--corner-angle` in degrees to protect sharp turns. The default is 30 degrees.

```sh
liris draw new outline.json --width 240 --height 180
liris draw apply outline.json '[{"op":"create","id":"ink","kind":"path","x":20,"y":30,"width":160,"height":110,"fill":"none","stroke":"#1b4255","d":"M 0 0 L 40 0.2 L 80 0 L 80 20 L 80.1 40 L 80 60"}]'
liris draw preview-simplify-path outline.json ink --tolerance 0.5 --if-revision 1
liris draw simplify-path outline.json ink --tolerance 0.5 --if-revision 1
liris draw undo outline.json --if-revision 2
```

Use line segments with explicit `M`, `L` and `Z` commands. Simplification keeps open endpoints and checks for intersections and changed containment of closed contours. Curves, dashes, dependent geometry and paths with over 2,048 commands require separate editing. The deviation measures the outline. Painted joins can still look different.

### Snap a layer to an artboard guide

In Draw or Canvas, open **Layout guides** in the project menu. Choose an artboard, then add horizontal or vertical guides. Use pixels for a fixed offset from that board’s origin, or a percentage to follow its size. A layer can snap by its start, center or end on each axis.

```sh
liris canvas new wayfinding.json --width 400 --height 250
liris draw create wayfinding.json rectangle plaque --x 65 --y 64 --width 120 --height 72 --fill '#cd4b23'
liris canvas edit-layout-guides wayfinding.json '{"action":"add","board":"main","guide":{"id":"middle","orientation":"vertical","position":{"unit":"percent","value":50}}}' --if-revision 1
liris draw edit-layout-guides wayfinding.json '{"action":"add","board":"main","guide":{"id":"top","orientation":"horizontal","position":{"unit":"px","value":42}}}' --if-revision 2
liris canvas list-layout-guides wayfinding.json main --if-revision 3
liris draw preview-guide-snap wayfinding.json '{"board":"main","id":"plaque","x":143,"y":44,"tolerance":5,"anchor_x":"center"}' --if-revision 3
liris canvas edit-layout-guides wayfinding.json '{"action":"snap","request":{"board":"main","id":"plaque","x":143,"y":44,"tolerance":5,"anchor_x":"center"}}' --if-revision 3
liris draw render wayfinding.json wayfinding.png
```

The proposed top left is (140, 42). The layer’s center meets the vertical guide at x = 200. Preview and apply share a revision so a later edit can invalidate the plan. A clear operation keeps hidden and locked guides. The guides stay in the native project and are omitted from rendered artwork.

### Inspect artwork beyond the artboard

In Draw or Canvas, use **Shift+1** to see all artwork, **Shift+2** to fit the selection, **0** to fit the artboard or **Shift+0** for actual size. The zoom percentage opens the same options. Zoom with the wheel over a point. Hold Space and drag to pan. Each tab can keep its own view of each project, workspace and artboard.

```sh
liris draw new panorama.json --width 640 --height 360
liris draw create panorama.json rectangle sky --x 0 --y 0 --width 640 --height 360 --fill '#47648d'
liris draw create panorama.json ellipse moon --x 740 --y 52 --width 85 --height 85 --fill '#ead39a'
liris draw view-bounds panorama.json all --if-revision 2
liris canvas view-bounds panorama.json selection:moon --if-revision 2
liris canvas view-bounds panorama.json artboard --board main --if-revision 2
```

`view-bounds` reports document coordinates. It leaves the file unchanged. The moon is beyond the right edge and will be left out of a main artboard export. To edit the artboard itself, use `fit-board`.

### Save a view in Draw or Canvas

Open **Saved views** in the project menu. Pan to a detail and choose **Use current viewport**, or pick the bounds of the selection, the artboard or all artwork. Give the view a name and select **Save view**. Choose **Go to view** to fit the area in the current window or **Preview PNG** to check the crop.

```sh
liris draw edit-artwork-view panorama.json '{"action":"add","name":"Moon","board":"main","area":{"kind":"bounds","target":"selection:moon"}}' --if-revision 2
liris canvas list-artwork-views panorama.json --if-revision 3
liris draw proof-artwork-view panorama.json Moon moon-detail.png --if-revision 3
```

The crop uses fixed document coordinates and can extend outside the artboard. Moving the moon or its artboard leaves the saved rectangle in place. **Update area** changes it. Removing the artboard also removes its views. Undo restores both. A project can hold 25 named views. Each transparent PNG fits within 1,536 pixels per edge.

### Paste editable artwork to artboards

In Draw or Canvas, select visible top-level vector layers or whole ordinary groups. Open **Paste to artboards** in the Layers panel. Confirm the source artboard and choose every other artboard, all artboards, or selected destinations. **Preview artboard copies** shows the new identities and the translation for each board. **Paste artwork** saves the copies in one edit. Undo removes the complete set.

```sh
liris draw preview-paste-to-artboards poster.json main mark caption --to others --if-revision 6
liris draw paste-to-artboards poster.json main mark caption --to others --if-revision 6
liris canvas preview-paste-to-artboards edition.json main @selection --to wide,detail --if-revision 9
```

Copies keep the same offsets from their board origins. They receive independent layer and group IDs and names while retaining project paint references. Choosing all artboards also creates a copy directly over the artwork on the source, which can change its appearance if it uses transparency. The operation refuses locked or too-small boards and copies that would also appear on another board. It supports ordinary static vector artwork without live effects, clips or frame layouts. Publication page copying uses its own workflow.

### Fit an artboard to artwork

In Canvas choose **Fit to artwork** for the full bounds of artwork overlapping the active frame. Hidden and unpainted layers are excluded. A layer with opacity zero still counts if its visibility is on. Objects that only touch the frame edge are excluded. **Fit to selection** uses the saved selection, even outside the frame. Apply or discard any pending edits to the frame first.

```sh
liris canvas fit-board badge.json main
liris canvas fit-board lake.json main --target sun
liris canvas boards lake.json
liris canvas undo lake.json
```

Omit `--target` for overlapping artwork. Give a layer ID, group ID or `@selection` to fit a specific object. The fit includes strokes and transforms and uses the mask bounds for clipped groups. Images include transparent margins. The fit preserves fractional origins and dimensions. Each fitted dimension is at least one pixel. Fitting changes the frame and leaves layer coordinates untouched.

## Flow text through facing pages

In Canvas, choose **New publication**. Set the trim size in millimetres and choose which side the first page starts on. **Add page** creates another artboard. Use **Parents** to put recurring artwork on several pages. Override an inherited item to change it on one page, or restore it to follow the parent again.

Choose **Manuscripts** and enter the text once. Choose **Add text frame** on a page and select the manuscript. To continue the text on another page, add an unlinked frame there and choose **Link after frame**. Unlinking a frame keeps all the manuscript text.

```sh
liris canvas new harbour-book.json --width 400 --height 600
liris canvas start-publication harbour-book.json --width-mm 100 --height-mm 150 --start-side left --start-number 8 --margins 12,14,17,10
liris canvas add-page harbour-book.json east --name 'East quay' --parent parent-a
liris canvas add-story-style harbour-book.json body-blue --name 'Blue ink' --size 16 --leading 1.4 --fill '#264968'
liris canvas add-story harbour-book.json dawn --name 'A walk at dawn' --style body-blue --text 'The tide has fallen. A blue boat rocks beside the old lighthouse. From the east quay, the long breakwater looks like a pencil line on the sea.'
liris canvas add-story-frame harbour-book.json start --name 'Opening' --page page-1 --rect-mm 12,18,46,16,1 --story dawn
liris canvas read-stories harbour-book.json
liris canvas add-story-frame harbour-book.json ending --name 'Continuation' --page east --rect-mm 17,18,70,90,1
liris canvas link-story-frame harbour-book.json start ending --if-revision 6
liris canvas read-stories harbour-book.json
liris canvas render harbour-book.json east.png --board east
liris canvas export-proof harbour-book.json harbour-spread.pdf --layout spreads --scale 2
```

The first report shows exactly which text has yet to fit. The second shows the visible range in each frame, counted in Unicode characters. Frame rectangles use x, y, width, height and optional inset in millimetres. Text size is in CSS pixels. The story uses a single style and wraps at whitespace or explicit line breaks.

Choose **Proof** to preview spreads. PDF output uses lossless RGB page images with the physical dimensions of the page or spread. Use `--scale 1`, `2` or `3` for 96, 192 or 288 pixels per inch. Proofs stop if text is overset. Increase the frame size, link another frame or explicitly pass `--allow-overset true` to print the visible portion. The proof is a raster preview and does not contain selectable text or press color separations.

### Flow a story through columns

In Canvas, open the publication’s **Text frames**. Set **Columns** and **Column gutter (mm)** on a frame. The story fills one column from top to bottom before continuing in the next. Leftover text flows to a linked frame or appears in the overset report.

```sh
liris canvas new column-news.json --width 600 --height 360
liris canvas start-publication column-news.json --width-mm 150 --height-mm 90 --layout single
liris canvas set-parent column-news.json parent-a --folios false
liris canvas add-story-style column-news.json news-body --name "News body" --size 14 --fixed-leading 19 --fill '#164038'
liris canvas add-story column-news.json walk --name 'The coast path' --style news-body --text 'Begin on the timber path at the edge of the salt marsh. Look for sandpipers on the shore. The path turns under the bridge and climbs to a bench. On a clear morning the island is visible from here.'
liris canvas add-story-frame column-news.json guide --name Guide --page page-1 --rect-mm 10,12,130,62,2 --story walk --columns 2 --column-gutter-mm 6 --if-revision 4
liris canvas read-stories column-news.json
liris canvas set-story-frame column-news.json guide --columns 3 --column-gutter-mm 4 --if-revision 5
liris canvas export-idml column-news.json column-news.idml
liris canvas import-idml column-copy.json column-news.idml
liris canvas read-stories column-copy.json
```

`column_flows` shows the lines and text assigned to each column. Frames support 1 to 40 equal-width columns with room for the gutters and insets. The default gap is 12 points, about 4.23 mm. Set zero for touching columns. Check the layout after IDML exchange. Balanced columns, fixed or flexible column widths and rules between columns can prevent import.

### Position the first line in a text frame

Choose **Publication text → Frames** and set the first baseline for the frame. Ascent follows the font ascender. Cap height and x-height use the heights of uppercase and lowercase letters. Fixed uses the specified distance below the top inset. In the other metric modes the minimum keeps the first line from moving closer to the top.

```sh
liris canvas new headline.json --width 520 --height 320
liris canvas start-publication headline.json --width-mm 130 --height-mm 80 --layout single
liris canvas set-parent headline.json parent-a --folios false
liris canvas add-story-style headline.json serif --name 'Serif blue' --size 27 --fill '#192e5c'
liris canvas add-story headline.json morning --name Morning --style serif --text 'An early start'
liris canvas add-story-frame headline.json banner --name 'Heading' --page page-1 --rect-mm 10,12,110,48,2 --story morning --first-baseline ascent --if-revision 4
liris canvas read-stories headline.json
liris canvas set-story-frame headline.json banner --first-baseline fixed --baseline-minimum-mm 18 --if-revision 5
liris canvas export-idml headline.json headline.idml --if-revision 6
liris canvas import-idml headline-copy.json headline.idml
liris canvas render headline-copy.json typeset.png --board page-1 --scale 2
```

The `legacy` setting preserves the previous native layout. The baseline is set separately in each continuation frame. Review any import warnings, the resulting line breaks and overset before printing.

### Set the distance between baselines

Choose **Style leading** on a story frame to set the distance to each new baseline from the incoming line. Fixed leading uses a distance in CSS pixels. Automatic leading multiplies the largest visible type size on that row. **Leading** as a first baseline uses the same spacing at the top of the frame, subject to the saved minimum.

```sh
liris canvas new timetable.json --width 480 --height 320
liris canvas start-publication timetable.json --width-mm 120 --height-mm 80 --layout single
liris canvas set-parent timetable.json parent-a --folios false
liris canvas add-story-style timetable.json times --name Times --size 18 --fixed-leading 30
liris canvas add-story timetable.json board --name Departures --style times --text 'Early departures on the coast line run every twenty minutes from North Pier to Ferry Square.'
liris canvas add-story-frame timetable.json west --name West --page page-1 --rect-mm 8,10,100,60,3 --story board --line-spacing leading --first-baseline leading --if-revision 4
liris canvas read-stories timetable.json
liris canvas set-story-style timetable.json times --leading 1.4 --if-revision 5
liris canvas export-idml timetable.json timetable.idml --if-revision 6
```

IDML import uses style leading. Fixed distances convert to points for interchange. Use `--line-spacing legacy` on a frame to return to native line boxes. Other saved frames retain their spacing.

### Adjust line spacing inside a paragraph

In Canvas, set a story frame to **Style leading** and select a range in the manuscript. Choose fixed leading, automatic leading or inheritance from the paragraph. Fixed distances are in CSS pixels. Automatic spacing uses the paragraph multiplier at each character's size. The largest effective spacing on the incoming line determines its advance.

```sh
liris canvas new recital.json --width 520 --height 340
liris canvas start-publication recital.json --width-mm 130 --height-mm 85 --layout single
liris canvas set-parent recital.json parent-a --folios false
liris canvas add-story-style recital.json program --name Program --size 24 --fixed-leading 32
liris canvas add-story recital.json solo --name 'Solo set' --style program --text 'Evening recital with music for two guitars'
liris canvas add-story-frame recital.json column --name Program --page page-1 --rect-mm 10,12,76,64,1 --story solo --first-baseline em-box --line-spacing leading --if-revision 4
liris canvas set-story-run recital.json solo 16 26 --fixed-leading 44 --if-revision 5
liris canvas set-story-run recital.json solo 31 42 --auto-leading true --if-revision 6
liris canvas read-stories recital.json --if-revision 7
liris canvas export-idml recital.json program.idml --if-revision 7
liris canvas set-story-run recital.json solo 16 26 --clear-leading true --if-revision 7
```

Ranges count Unicode scalar values from zero and exclude the end. An Em box first baseline uses the face's cap height and em size. IDML preserves fixed distances, automatic overrides and this first-baseline choice. Review any import warning for an unsupported local automatic percentage.

### Flow a table across pages and wrap text around art

In a publication, choose **Tables** to add a table at a paragraph boundary. Use the arrow keys to move between cells. Set the header fill and repetition in **Table settings**. Use **Row, column and merge options** to group cells. Splitting a merge brings back the covered values. A group of vertically merged cells moves as a unit.

In this timetable, the first and last stops span two pages. The illustration on the second page pushes the text to its right.

```sh
liris canvas new rail.json --width 420 --height 640
liris canvas start-publication rail.json --width-mm 105 --height-mm 148 --start-side left
liris canvas set-parent rail.json parent-a --folios false
liris canvas add-page rail.json last --name 'Last train' --parent parent-a
liris canvas add-story-style rail.json marine --name Marine --size 18 --leading 1.3 --fill '#163c54'
liris canvas add-story rail.json service --name 'Coast line' --style marine --text 'Take the late train for a view of the evening tide. From the last stop a short path leads to the sea. Bring a coat for the walk back to the platform. The wind picks up just after sunset.'
liris canvas add-story-frame rail.json first --name 'First stops' --page page-1 --story service --rect-mm 10,12,85,56,1
liris canvas add-story-frame rail.json final --name 'Last stops' --page last --rect-mm 10,12,85,119,1
liris canvas link-story-frame rail.json first final
liris canvas add-story-table rail.json service times --name 'Coast line' --anchor 0 --rows 8 --columns 3 --width-mm 82 --header-rows 1
liris canvas set-story-table rail.json times --header-fill '#163c54' --header-text '#fff8dc' --alternate-fill '#a9ddce' --body-fill '#fff8dc' --padding-mm 1.8 --border none
liris canvas set-table-cell rail.json times A1 --text Station
liris canvas set-table-cell rail.json times B1 --text Day
liris canvas set-table-cell rail.json times C1 --text Night
liris canvas set-table-cell rail.json times A2 --text Cliff
liris canvas set-table-cell rail.json times B2 --text '07:10'
liris canvas set-table-cell rail.json times A8 --text Headland
liris canvas set-table-cell rail.json times C8 --text '19:42'
liris draw create rail.json rectangle sea --x 0 --y 4597 --width 396 --height 58 --fill '#197e83'
liris draw create rail.json rectangle shore --x 0 --y 4622 --width 396 --height 33 --fill '#163c54'
liris draw create rail.json ellipse dusk --x 3160 --y 4412 --width 214 --height 214 --fill '#ee7141'
liris draw create rail.json ellipse beacon --x 6195 --y 4310 --width 105 --height 105 --fill '#ee7141'
liris canvas set-text-wrap rail.json beacon --mode bounds --side right --offset-mm 2
liris canvas merge-table-cells rail.json times B3:C3
liris canvas set-table-cell rail.json times B3 --text Express --align center
liris canvas read-story-tables rail.json
liris canvas read-stories rail.json
liris canvas export-proof rail.json timetable.pdf --layout spreads --scale 2
```

Open **Text wrap** to choose an object and allow text beside its bounding box or skip the entire occupied band. Offsets use millimetres in top, left, bottom, right order. A rule on parent artwork normally affects local overrides. Set `--apply-to-inherited true` to include pages still using the parent copy. Use `clear-text-wrap` to return to an inherited rule. Contours and transparent pixels do not affect these bounds.

Inspect `read-story-tables` for the row range and repeated header on each page. Check unplaced rows and clipped cell text before exporting. A fixed row height can leave text out of the proof. Use a minimum height or increase available space. IDML export carries supported tables and warns before omitting wrap rules.

### Duplicate a publication page or spread

Select a page in **Canvas**, then open **Duplicate page or spread** in its page controls. Choose the current page or both pages of its spread. Review the new order, IDs, parent references and any changes to facing sides or folios before saving as one undoable edit.

```text
liris canvas preview-publication-duplicate book.json page-2 --scope spread --new-ids left-copy,right-copy --if-revision 5
liris canvas duplicate-publication-pages book.json page-2 --scope spread --new-ids left-copy,right-copy --if-revision 5
```

Copies use new page and artwork IDs, retain local artwork positions, and keep existing board coordinates. A complete selected story thread becomes an independent editable story. Artwork retains its saved embedded data and supported link identity. Copy a facing pair at a matching spread boundary. Use a separate page copy for repagination. Incomplete threads, index-linked stories, unverified artwork and unsupported object dependencies require a different selection.

### Package an editable publication

In Canvas, open **Projects → Package publication** and review the contents. The ZIP contains a fresh editable `publication.json`, deduplicated artwork PNGs and a manifest with hashes and uses. Hidden layers, off-page artwork, parent pages and unplaced editable text remain in the editable copy. Undo history, named versions and sync or review state are omitted. The usual printable RGB proof is included unless you turn it off. Confirm that you may share any embedded custom fonts, then download the reviewed ZIP.

```text
liris canvas preview-publication-package book.json --if-revision 4 > review.json
plan=$(python3 -c 'import json; print(json.load(open("review.json"))["plan"])')
liris canvas export-publication-package book.json handoff.zip --if-revision 4 --plan "$plan"
```

Supply the same options to both commands. Use `--proof false` for an editable-only ZIP or `--acknowledge-fonts true` when the review lists shareable custom fonts. Resolve missing imported artwork first. Package export uses only saved, embedded artwork and writes to a new ZIP path.

### Hand off an editable publication table

An IDML table belongs at a paragraph boundary in a text thread. In Canvas, review the number of editable tables and any font substitutions when you open an IDML file. Use **Tables** to edit cells. Review **Export IDML** before handing the document back.

```sh
liris canvas new timings.json --width 360 --height 480
liris canvas start-publication timings.json --width-mm 105 --height-mm 148 --start-side left
liris canvas set-parent timings.json parent-a --folios false
liris canvas add-story-style timings.json ink --name Ink --size 12 --leading 1.3 --fill '#203949'
liris canvas add-story timings.json hours --name Hours --style ink --text 'Doors open ten minutes before the talk.'
liris canvas add-story-frame timings.json panel --name Panel --page page-1 --story hours --rect-mm 8,12,89,100,1
liris canvas add-story-table timings.json hours hall --name Hall --anchor 0 --rows 2 --columns 2 --width-mm 84 --header-rows 1
liris canvas set-table-cell timings.json hall A1 --text Room
liris canvas set-table-cell timings.json hall B1 --text Doors
liris canvas set-table-cell timings.json hall A2 --text Auditorium
liris canvas set-table-cell timings.json hall B2 --text 17:50
liris canvas inspect-idml-export timings.json --if-revision 10
liris canvas export-idml timings.json hall.idml --if-revision 10
liris canvas inspect-idml hall.idml
liris canvas import-idml handoff.json hall.idml
liris canvas read-stories handoff.json
```

Check the returned table ID before calling `set-table-cell` on the new project. Column widths, row heights, repeating headers, ordinary merges, plain cell text, alignment, solid colors and uniform padding and borders are supported. A merge with hidden values or hidden formatting must be split before export. Imports reject overlapping cells, footer rows and unsupported styles such as diagonal strokes. Acknowledging other losses does not override those checks.

### Generate an editable publication index

In Canvas **Pages**, open **Index**, choose a manuscript and record a topic at a character in the source. Add more references, select an index page with room for a frame, and choose **Generate**. The editable index groups matching topics and lists the current folios. An unplaced or overset reference needs attention before generation.

After rearranging pages or changing text flow, inspect the index status and choose **Refresh and replace index text**. This keeps the same story and frame while replacing its text. Review any manual edits before refreshing. Use `canvas read-publication-index` to inspect the current references and `canvas refresh-publication-index` with the saved revision to update the index.

### Exchange an editable publication

In Canvas, open the project menu and choose **Open InDesign file** or **Add IDML publication**. Adding a publication requires a project without one and can be undone. Choose **Export IDML** on the publication to inspect the editable contents and any conversion warnings.

```sh
liris canvas new almanac.json --width 480 --height 640
liris canvas start-publication almanac.json --width-mm 105 --height-mm 148 --start-number 4 --start-side left
liris canvas set-parent almanac.json parent-a --folios false
liris canvas add-page almanac.json evening --name 'Evening' --parent parent-a
liris canvas add-story-style almanac.json ink --name 'Marine' --size 19 --leading 1.3 --fill '#145a74'
liris canvas add-story almanac.json entry --name 'The tidal pool' --style ink --text 'A crab hides beneath a silver fan of kelp. Below it, one long strand of sea lettuce traces the current. A small wave covers the pool and the crab is gone.'
liris canvas add-story-frame almanac.json head --name 'First lines' --page page-1 --story entry --rect-mm 14,22,76,18,1
liris canvas add-story-frame almanac.json rest --name 'Last lines' --page evening --rect-mm 14,22,76,98,1
liris canvas link-story-frame almanac.json head rest
liris canvas inspect-idml-export almanac.json
liris canvas export-idml almanac.json almanac.idml --if-revision 8
liris canvas inspect-idml almanac.idml
liris canvas import-idml reflow.json almanac.idml
liris canvas read-stories reflow.json
liris canvas export-proof reflow.json spread.pdf --layout spreads
```

The imported manuscript stays editable across two linked frames. The PDF shows the full spread. Review the warnings before using `--allow-loss true` for a conversion. For an existing project use `place-idml` with its current revision.

The IDML subset covers uniform page sizes, facing pages, simple parent artwork, named paragraph styles, text threads, rectangles and ellipses. A manuscript can have a default style with overrides on individual paragraphs. Font substitution and omitted artwork appear in the report. Other editors can rename stories or supply default styles. Linked media and broken frame threads are unsupported.

To style one paragraph in the story editor, choose its number in **Paragraph style**, select the style and choose **Save paragraph style**. Count from one, including empty paragraphs. This example gives the heading a larger type size and a different ink.

```sh
liris canvas new herb-book.json --width 420 --height 520
liris canvas start-publication herb-book.json --width-mm 105 --height-mm 148 --layout single
liris canvas set-parent herb-book.json parent-a --folios false
liris canvas add-story-style herb-book.json title --name 'Heading' --size 27 --leading 1.2 --fill '#a6503c'
liris canvas add-story herb-book.json flora --name 'Field notes' --text "$(printf 'Rosemary\nThe long green leaves have a pale underside.')"
liris canvas set-story-paragraph-style herb-book.json flora 1 --style title
liris canvas add-story-frame herb-book.json opening --name 'Opening' --page page-1 --rect-mm 12,16,81,82 --story flora
liris canvas export-idml herb-book.json plants.idml
liris canvas import-idml planted.json plants.idml
liris canvas read-stories planted.json
```

Omit `--style` from `set-story-paragraph-style` to return to the manuscript default.

For a paragraph with one consistent size and color override, importing IDML creates a style for its effective appearance. Read `liris canvas read-stories reflow.json` to find the style attached to a paragraph. Use `set-story-style` with the returned ID to edit it. Different overrides on the same named source style can produce different editable styles.

### Recover grouped text from an IDML package

If opening an IDML file stops on unsupported groups or artwork, choose **Review text recovery** in Canvas. Check the page size, warnings and omitted links before accepting the changes. Use the following commands on an existing IDML file that needs recovery.

```text
liris canvas inspect-idml leaflet.idml --recover true
liris canvas import-idml recovered.json leaflet.idml --recover true --allow-loss true
liris canvas read-stories recovered.json
```

Recovery uses default formatting. A translated group can retain supported rectangular frame positions. Other text can appear in stories with no assigned frame, and long articles may split into continuation stories. Check all story text, unplaced frames and linked artwork before export. Recovery leaves the package untouched and does not follow links to other files.

### Choose an embedded page preview

Open **Canvas → Projects → Open InDesign file** and select an INDD document or INDT template. Review the embedded metadata, choose a saved page, then use **Download preview PNG** or **Place flattened preview**. A file may have just one document thumbnail, a few page previews, or no saved images.

Check `preview_pages` first. These are saved page numbers, which can have gaps. The following example assumes a template with a preview for page 2 and an existing Canvas project at revision 2.

```text
liris canvas inspect-indd guide.indt
liris canvas inspect-indd guide.indt --page 2
liris canvas export-indd-preview guide.indt proof.png --page 2
liris canvas place-indd-preview book.json guide.indt proof --page 2 --x 24 --y 24 --if-revision 2
```

The first command reports the default preview. A missing page fails without substituting another image. Use `-` as the PNG destination for standard output. Placement adds one raster layer at the saved image dimensions and can be undone in one step.

For editable pages, open an IDML export from the source application. A file with an INDD extension that already contains an IDML package can also open for editing.

### Recover editable text from a native template

Use **Canvas → Projects → Open InDesign file → Review native text recovery**. For supported CS6 templates, the report lists source stories, text frames and rectangular placements that Canvas could verify. Some stories split into continuation parts. Check which frames are unplaced.

```text
liris canvas inspect-indd-stories sample.indt
liris canvas import-indd-stories recovered.json sample.indt --allow-loss true
liris canvas read-stories recovered.json
```

Inspect before accepting the listed losses. Opening makes a new project and leaves the source untouched. The editable text may have different line breaks, fonts or layout. Native recovery does not restore the full publication.

### Inspect the saved version of a binary document

For supported CS6 documents and templates, `canvas inspect-indd-stories` identifies the saved object map and follows story parts that cross storage blocks. Check `native_provenance.object_map_page` alongside the recovered text. The map number is an internal file location, separate from the publication page number.

Native recovery can place text frames inside verified, translated groups. Rotated, sheared, ambiguous or out-of-page frames can remain unresolved. Check the story report for unplaced text. Footnotes and table cells can move to the end of a story and lose their links to the original positions.

```text
liris canvas inspect-indd-stories issue.indd
liris canvas import-indd-stories issue.json issue.indd --allow-loss true
liris canvas read-stories issue.json
```

If the saved version cannot be identified reliably, obtain an IDML export from the source application.

### Open text from a supported older InDesign file

The same native recovery commands accept some big-endian InDesign 3 documents. Check `native_provenance.profile`, then compare text, page dimensions and frame positions with the original. Empty stories and repeated placements can be meaningful. Review the warnings and any text that has no verified frame before using the project.

### Review omitted graphic links

In a native text recovery report, expand the linked artwork list. Check each saved name, format, page and clipping rectangle before choosing replacement artwork. The corresponding CLI fields are under `report.linked_assets` in `canvas inspect-indd-stories`. A verified rectangle describes where a graphic was clipped. It does not recover the complete crop, the source file or its transform.

Canvas leaves external links unopened. The original path is omitted from the link name.

### Export a cached picture from a native document

Choose **Review native text recovery**, inspect a listed graphic, then use **Download cached JPEG** or **Download cached TIFF** when available. Compare the saved dimensions with the original. A reduced preview may be too small for print.

Use the `graphic_uid` and image type under `report.linked_assets[].cached_rendition`. For example, if graphic 22 has a verified TIFF cache, run these commands with your file.

```text
liris canvas inspect-indd-stories issue.indt
liris canvas export-indd-rendition issue.indt 22 proof.tiff
```

The download preserves all saved bytes, including pixels outside the visible frame and any embedded metadata. Inspect it before sharing. Export requires the matching extension and a new destination. Text recovery does not automatically place cached pictures.

### Resolve artwork in a recovered publication

After recovering an IDML or INDD publication, open **Project → Imported artwork**. Select a verified source frame and choose a local PNG or JPEG. Preview the page and confirm the image before applying. If another edit changes the project, preview again.

The first replacement covers the saved rectangular frame with a centered crop. Review the crop because the source rotation and crop transform may be unavailable. Later replacements preserve the linked layer’s placement. Unverified frames stay listed for review.

```text
liris canvas read-publication-artwork book.json --if-revision 0
liris canvas preview-publication-relink book.json imported-graphic-1 replacement.png review.png --if-revision 0
liris canvas relink-publication-artwork book.json imported-graphic-1 replacement.png --if-revision 0
```

### Preserve the original image crop when relinking IDML artwork

In **Canvas → Imported artwork**, choose a missing frame. Studio shows **Verified IDML crop** when the import can locate the frame’s visible rectangle inside the original image. Choose a PNG or JPEG with the same image aspect ratio, then preview the page before applying. Batch relink uses the same crop for each selected frame, even when several frames share one artwork file.

```text
liris canvas inspect-idml brochure.idml --recover true
liris canvas read-publication-artwork book.json --if-revision 0
liris canvas preview-publication-relink book.json imported-graphic-1 artwork.png review.png --if-revision 0
liris canvas relink-publication-artwork book.json imported-graphic-1 artwork.png --if-revision 0
```

The crop follows verified image scale and offset, with supported right-angle image orientation and frame rotation. Missing bounds, partial image coverage and unverified transforms keep the explicitly labeled centered-cover fit where the frame can still be resolved. Earlier recoveries must be reimported to read the new crop metadata. Native INDD recovery reports its own fit for each slot. A JPEG without a verified viewport can use centered cover. Preview and print proof show the rendered result.

### Resolve artwork in a rotated IDML frame

Open the recovered IDML publication, then choose **Imported artwork…** in Canvas. Studio shows the source page, the verified frame angle and any right-angle image rotation. Choose a PNG or JPEG and preview the page before applying the replacement.

```text
liris canvas inspect-idml brochure.idml --recover true
liris canvas preview-publication-relink book.json imported-graphic-1 replacement.png review.png --if-revision 0
liris canvas relink-publication-artwork book.json imported-graphic-1 replacement.png --if-revision 0
liris canvas export-proof book.json proof.pdf --if-revision 1
```

Rotated artwork recovery supports straight rectangular frames and verified rotations or translations through ordinary groups. The full rotated frame must fit one page. The image uses a verified IDML crop where available, or centered cover, with any verified right-angle orientation. Skewed frames, curved corners and ambiguous page assignments stay unavailable for relink. Moving or resizing a resolved layer remains editable.

### Place a cached picture in its original frame

Recover a native document with **Recover editable stories**. In Canvas, open **Project → Imported artwork** and select a missing graphic with a verified JPEG cache. Under **Artwork source**, choose **Original native file · cached JPEG** and select the exact local INDD or INDT used for recovery. Preview the page, then place the reviewed picture as editable artwork. Undo restores the missing graphic. Existing projects without a verified source binding can use fresh Story recovery to create a project with that binding.

```text
liris canvas import-indd-stories book.json source.indt --allow-loss true
liris canvas preview-native-cached-artwork book.json imported-graphic-1 source.indt --if-revision 0 --proof-output review.png
liris canvas place-native-cached-artwork book.json imported-graphic-1 source.indt --if-revision 0 --plan "$REVIEWED_PLAN"
```

Set `REVIEWED_PLAN` to the `plan` from preview. Compare the cached and original dimensions. A JPEG can be a reduced proxy. Check the reported fit and inspect any transparent padding or clipping. The centered-cover fallback can crop the picture. If the source or revision changes, preview again. Linked locations are never opened. You can extract a supported TIFF or restore it directly with a verified crop.

### Relink multiple publication artwork files

In a recovered Canvas publication, open **Project → Relink multiple artwork files**. Select local PNG or JPEG files and preview the matches. The review shows each verified placement and page, along with unmatched uses, files left unused, and conflicts. Apply the reviewed set in one edit.

```text
liris canvas preview-publication-relink-batch book.json --folder replacements --if-revision 7
liris canvas apply-publication-relink-batch book.json --folder replacements --plan "$REVIEWED_PLAN" --if-revision 7
```

For the second command, set `REVIEWED_PLAN` to the `plan` value returned by the preview. Repeat `--file PATH` to choose individual files. Folder selection reads only immediate regular PNG or JPEG files and lists skipped entries. Filenames match exactly, including case. A shared source can fill multiple verified uses. Duplicate names or uncertain source identities need a revised selection. Preview again after changing the project or selected bytes. Undo restores all affected placements together.

### Format part of a manuscript

Open **Publication text** in Canvas. Save any changes to the manuscript, select characters, enter a size or hex color in **Character formatting**, then choose **Apply to selection**. **Inherit size** and **Inherit color** remove their overrides independently.

This example changes the first word of a paragraph, then lets its color follow the paragraph style again. CLI offsets count Unicode scalar values starting at zero and exclude the end. For example, a single smiling face counts as one scalar. An accented character made of a base and a combining mark counts as two.

```sh
liris canvas new field.json --width 420 --height 520
liris canvas start-publication field.json --width-mm 105 --height-mm 148 --layout single
liris canvas set-parent field.json parent-a --folios false
liris canvas add-story field.json article --name 'The inlet' --text 'Harbor lights appear just before dusk.'
liris canvas add-story-frame field.json entry --name 'Opening' --page page-1 --rect-mm 12,16,81,82 --story article
liris canvas set-story-run field.json article 0 6 --size 24 --fill '#087b77' --if-revision 4
liris canvas read-stories field.json
liris canvas export-idml field.json field.idml --if-revision 5
liris canvas set-story-run field.json article 0 6 --clear-fill true --if-revision 5
```

Direct size and color overrides can cross linked text frames and survive supported IDML exchange. Check line breaks and vertical placement after opening the file in another editor. Mixed leading and some character effects need loss review. Reflowable EPUB omits these overrides.

### Publish a book or a slide deck

Choose **Projects → Export publication** in Canvas. A reflowable EPUB follows the stories, including text without a frame. Fixed-layout EPUB keeps each page at its original size. The PowerPoint export turns supported shapes and composed text boxes into editable slide elements. Check the conversion report for omissions before you export.

Use the almanac from the previous example. Select a page by its one-based position in the publication, even if the printed folio starts on a different number.

```sh
liris canvas inspect-publication-export almanac.json --format epub
liris canvas export-publication almanac.json tides.epub --title 'A walk at low tide' --language en
liris canvas export-publication almanac.json plates.epub --format fixed-epub --title 'A walk at low tide'
liris canvas inspect-publication-export almanac.json --format pptx --pages 1-2
liris canvas export-publication almanac.json tides.pptx --pages 1-2 --if-revision 8
```

If the report lists losses you can accept, repeat the export with `--allow-loss true`. The source stays editable.

### Prepare a CMYK print file

Get a CMYK output profile from your print provider and save it as `printer.icc`. Use **Projects → CMYK press PDF** to choose the profile, check trim and bleed, and add marks. Extend the artwork beyond the trim if it should reach the edge.

```sh
liris canvas inspect-press-pdf almanac.json --profile printer.icc --bleed-mm 3 --crop-marks true
liris canvas export-press-pdf almanac.json press.pdf --profile printer.icc --bleed-mm 3 --crop-marks true --scale 3 --if-revision 8
```

Press export converts flattened pages to CMYK and embeds the output profile with PDF/X-4 intent metadata. Scale 3 renders at 288 pixels per inch. Review the result with your printer’s preflight tool for full conformance. Use `export-proof` for an RGB proof without a printer profile.

## Reuse artwork with Canvas components

Open **Projects → Components** in Canvas. Choose a top-level group or shape and name its first variant. To make a second variant, prepare artwork with matching layer types and group structure. Place a linked instance on the artboard or in an existing layout frame.

Here the two instances start with the same fill. The east pass switches to the night variant and keeps its gold stroke. Changing the day source updates only the west pass. Detach it to edit the current appearance independently.

```sh
liris canvas new tickets.json --width 580 --height 224
liris draw create tickets.json rectangle sea --x 24 --y 20 --width 140 --height 48 --fill '#236671'
liris draw create tickets.json rectangle dusk --x 24 --y 94 --width 140 --height 48 --fill '#65538e'
liris canvas create-component tickets.json pass sea --name 'Ferry pass' --variant day --variant-name Day
liris canvas add-component-variant tickets.json pass night dusk --name Night
liris canvas place-component tickets.json pass east --x 206 --y 60 --variant day
liris canvas place-component tickets.json pass west --x 372 --y 60 --variant day
liris canvas set-component-override tickets.json east sea --stroke '#dda538'
liris canvas set-component-instance tickets.json east --variant night
liris canvas read-components tickets.json --instance east
liris draw set tickets.json sea --fill '#347252'
liris canvas detach-component-instance tickets.json west
liris draw render tickets.json tickets.png
```

Use `read-components` to see source values, local overrides and effective values. The role ID comes from the first source, so it stays the same across variants. Apply local text, fill, stroke, visibility or opacity with `set-component-override`. Clear one field with `clear-component-override` and `--field`, or omit the field to inherit everything for that role. In Studio, **Review** lets you inspect saved changes before restoring a local draft to the same target.

Keep the project file for editable links. SVG and raster exports preserve the current appearance. Use static vector shapes, point text or embedded raster artwork. A project can hold 32 definitions, 12 variants per definition, 64 roles per definition and 96 instances, subject to the total layer limit.

### Reset and promote component overrides

Open **Components → Instances → Reset or promote overrides**. Choose the selected role or all saved roles, then choose all fields or one field. Preview reset or promotion to review the source, effective instance values, and any changes to placement bounds. Apply the preview to save one undoable edit.

```text
liris canvas preview-component-overrides design.json reserve --mode promote --roles button-caption --fields text --if-revision 10
liris canvas promote-component-overrides design.json reserve --roles button-caption --fields text --if-revision 10
liris canvas reset-component-overrides design.json reserve --if-revision 11
```

Reset restores source values for the requested fields on one instance. Promotion updates the active named variant and clears the promoted fields on the originating instance. Siblings keep their local overrides and inherit promoted values for fields they have left linked. Other variant sources remain unchanged. The CLI accepts comma-separated role IDs and fields. Omit both filters to transfer all saved overrides in scope. Use the revision from the corresponding preview.

Promoting fill or stroke requires an editable, compatible source. Linked color bindings, gradient and pattern fills, and tracked Penpot library sources are protected from promotion. A reset can still restore inherited paint. Review up to 2,048 selected field-instance pairs at a time.

### Share a design or a component library

Open **Projects → Export Penpot** in Canvas to inspect the archive before saving. A collaborator can choose **Open Penpot as project** to make a new project or **Add Penpot design or library** to place editable artwork in the current one. Import just the local components and color tokens to reuse those without adding the original screens. The imported copy is independent of the archive.

The following commands reuse the previous ticket design. The new project has two variants and one linked instance. The library copy has both sources and no instances.

```sh
liris canvas inspect-penpot-export tickets.json
liris canvas export-penpot tickets.json ferry.penpot --if-revision 10
liris canvas inspect-penpot ferry.penpot
liris canvas import-penpot kiosk.json ferry.penpot
liris canvas read-components kiosk.json
liris canvas new signs.json --width 640 --height 360
liris canvas inspect-penpot-place signs.json ferry.penpot --library-only true --if-revision 0
liris canvas place-penpot signs.json ferry.penpot --library-only true --if-revision 0
liris canvas read-components signs.json
```

Use Penpot 2.x archives up to 16 MiB. The exchange covers basic shapes, screens, flex frames, point text, local components, color modes, linked paints and simple click actions. Check the reported changes before choosing `--allow-loss true`. On overlapping screens, shared artwork appears once. If a paint and its token disagree, the visible color takes priority. Resolve component, layer and token conflicts before placing a library. Use a fresh project to inspect a conflicting package separately.

### Refresh an imported library

Use **Projects → Refresh Penpot library** to preview a newer archive from the same file. Inspect the changed components, colors, conflicts and links before applying the update. This example repaints the day ticket in the source project and refreshes the separate library in `signs.json`.

```sh
liris draw set tickets.json sea --fill '#dc6947'
liris canvas export-penpot tickets.json updated.penpot --if-revision 11
liris canvas inspect-penpot-refresh signs.json updated.penpot --if-revision 1
liris canvas refresh-penpot-library signs.json updated.penpot --if-revision 1
liris canvas read-components signs.json
```

A refresh is one undoable edit. Compatible instances retain their IDs and local overrides. Locally changed color values stay in place. Resolve conflicting component changes before retrying. If the project predates library tracking, supply the original archive once to establish its source, then inspect the replacement.

### Exchange a Sketch design

In Canvas, choose **Projects → Open Sketch as project** or **Export Sketch**. Review any warnings before saving. Modern Sketch ZIP files can carry artboards, groups, rectangles, ellipses, simple cubic paths, point text and embedded PNG or JPEG data. An import arranges multiple pages vertically. An export uses a single Sketch page.

```sh
liris canvas new badge-card.json --width 280 --height 180
liris draw create badge-card.json rectangle paper --x 25 --y 18 --width 230 --height 144 --fill '#35565d'
liris draw create badge-card.json ellipse seal --x 156 --y 40 --width 68 --height 68 --fill '#e9b17a'
liris canvas inspect-sketch-export badge-card.json
liris canvas export-sketch badge-card.json day-pass.sketch --if-revision 2
liris canvas inspect-sketch day-pass.sketch
liris canvas import-sketch delivered-pass.json day-pass.sketch
liris canvas inspect delivered-pass.json
```

The inspector reports conversion changes before editing. Only pass `--allow-loss true` if you accept the listed differences.

## Link artboards and preview a prototype

In Canvas, open **Artboard → Prototype**. Choose a layer and its trigger, then choose **Go to artboard** and a destination, or **Go back**. Save the link. Open **Preview artboard** to test navigation without changing the editor’s artboard or selection. Hotspots can also receive keyboard focus. Restart after another client edits the project.

Create two screens with a button in the same place on each. Their artboards use different document origins.

```sh
liris canvas new tour.json --width 240 --height 160
liris canvas set-board tour.json main --name Home
liris canvas add-board tour.json detail --name Detail --x 300 --y 0 --width 240 --height 160
liris draw create tour.json rectangle open --x 12 --y 20 --width 80 --height 46 --fill '#3060ab'
liris draw create tour.json rectangle home --x 312 --y 20 --width 80 --height 46 --fill '#ea6a37'
liris canvas set-interaction tour.json open --board main --trigger click --target detail
liris canvas set-interaction tour.json home --board detail --back
liris canvas preview tour.json --start main
liris canvas preview tour.json --start main --click open
liris canvas preview tour.json --start main --click open --click home
```

Each preview starts fresh on the specified artboard or the first artboard. It returns the revision, current board, history and active hotspots in paint order, back to front. Replay up to 128 events by layer ID, in command order. Back with empty history stays on the same artboard. An event without an active binding fails. Preview leaves the project unchanged.

Use `liris canvas clear-interaction tour.json open --board main` to remove the click link. Specify `--trigger hover` or `--trigger press` to clear a different binding. Each layer can have one action per trigger on each artboard, up to 4,096 links in a project. Removing a layer or artboard removes its links. Undo restores them.

Hotspots use rectangular geometry bounds clipped to the artboard and enclosing mask bounds. Coordinates in preview are local to the displayed artboard. Hidden layers and clip masks are inactive. Transparent artwork can still act as a button. A shape’s unpainted corners inside its bounding box can respond to clicks. SVG and PNG exports show the artwork alone. The native project preserves the links.

### Preview hover and press interactions

**Hover** runs when the pointer moves onto a hotspot. **Press** runs on the primary pointer or touch down. If that changes screens, releasing does not click the next screen. Use separate hotspots when the same pointer gesture could trigger competing destinations. In the Studio preview and downloaded HTML player, focus a hotspot and press H for hover or P for press. Enter activates the first available action.

```sh
liris canvas set-interaction tour.json open --board main --trigger hover --target detail
liris canvas set-interaction tour.json home --board detail --trigger press --back
liris canvas preview tour.json --hover open --press home --click open
liris canvas export-prototype tour.json pointer.html
liris canvas clear-interaction tour.json open --board main --trigger hover
liris canvas clear-interaction tour.json home --board detail --trigger press
```

The three events open the detail board, go back and open it again. Omitting `--trigger` when creating a link selects click.

### Advance a prototype on a timer

Select **Artboard → Prototype → Trigger → After delay**, enter the delay in milliseconds, select a destination and save the link. Both Studio preview and the downloaded player start the timer when the artboard appears. Leaving the board cancels its pending actions.

```sh
liris canvas set-interaction tour.json open --board main --trigger delay --delay-ms 1800 --target detail
liris canvas preview tour.json --start main --wait 1799
liris canvas preview tour.json --start main --wait 1800
liris canvas preview tour.json --start main --wait 1800 --click home --wait 700
liris canvas export-prototype tour.json timed-tour.html --start main
liris canvas clear-interaction tour.json open --board main --trigger delay
```

`--wait` advances the preview clock immediately. The first preview reports one millisecond remaining. The second reaches the detail screen. The third returns home and leaves 1,100 milliseconds on the new timer. Use delays from 1 to 600,000 milliseconds. **Hover** and **Press** also accept a delay after the gesture. The preview limits automatic loops to 128 events.

### Open a card over an artboard

Use **Artboard → Prototype** to open another artboard as an overlay. Choose an anchor and position, then decide whether an outside click closes it. In a preview, only the top card responds to input. Escape dismisses that card. **Swap overlay** replaces it in place.

```sh
liris canvas new counter.json --width 280 --height 180
liris canvas add-board counter.json slip --name Receipt --x 320 --y 0 --width 108 --height 80
liris draw create counter.json rectangle total --x 50 --y 35 --width 58 --height 22 --fill '#176458'
liris draw create counter.json rectangle paper --x 320 --y 0 --width 108 --height 80 --fill '#f5e8bd'
liris draw create counter.json rectangle done --x 338 --y 47 --width 70 --height 18 --fill '#d65a37'
liris canvas set-interaction counter.json total --board main --open-overlay slip --anchor trigger-outside --position bottom-left --dismiss-outside true
liris canvas set-interaction counter.json done --board slip --close-overlay
liris canvas preview counter.json --click total
liris canvas preview counter.json --click total --dismiss-overlay outside
liris canvas preview counter.json --click total --click done
liris canvas export-prototype counter.json counter.html
```

The first result keeps `main` as the base board. The foreground is `slip`. Its top left is at (50, 57), just below the button. Both other previews end with no overlay open. You can open up to eight layers of cards. The downloaded player includes overlays and their contents.

### Branch on a prototype Boolean

In Canvas, open the prototype editor. Define a Boolean and its initial value, add a Set Boolean interaction, then add a branch with matching and else artboards.

```text
liris canvas set-prototype-boolean flow.json submitted --name Submitted --initial false --if-revision 1
liris canvas set-interaction flow.json submit --board main --set-boolean submitted --value true --if-revision 2
liris canvas set-interaction flow.json continue --board main --branch submitted --value true --then ready --else retry --if-revision 3
```

The authoring project stores the initial value. Playing a preview changes only that session, and restarting restores the initial values. Offline HTML uses the same rules.

### Apply a color mode to an artboard

Select an artboard in Canvas and choose **Artboard color mode** in its inspector. Inherit the project mode, choose Base, or assign a named mode. Token-bound layers that cross artboards can render in a different mode on each board. The assignment applies to SVG, PNG, vector PDF pages and offline prototype images. Layered interchange can lose artboard mode assignments.

```text
liris canvas set-board-color-mode design.json secondary dusk --if-revision 3
liris canvas render design.json secondary.png --board secondary --if-revision 4
liris canvas set-board-color-mode design.json secondary - --if-revision 4
```

### Download an offline prototype

In **Artboard → Prototype**, choose **Download player** to start on the active artboard. Open the HTML file in a browser. Use Tab and Enter or click a hotspot to navigate. **Back** returns to the previous screen, **Restart** clears history, and **Hotspots** toggles the hints.

**The file includes every artboard, even unlinked ones.** Review the full artboard list before sharing. The file contains PNGs, artboard names and IDs, and active interaction targets with their triggers and layer IDs. Keep the project for editing.

```sh
liris canvas boards tour.json
liris canvas export-prototype tour.json tour.html --start main
```

The CLI starts on the first board by default. Use `-` as the output for HTML on stdout. To export a specific revision, add `--if-revision N`. Each board renders at 1× with the ordinary PNG limits. The player supports up to 64 artboards, 64 million total output pixels and 32 MiB of HTML. Rendering also limits cumulative source image pixels to 240 million and generated SVG work to 256 MiB.

## Reuse project colors

In Canvas, open **Artboard → Project colors**. Add a color with a stable ID, a display name and a hex value. Choose a layer, its fill or stroke, and the project color to link. Draw shows the linked color beside the paint. Editing the project color updates every linked paint, including those on hidden and locked layers.

Reuse the two buttons from the prototype example. Link both fills, check where the color is used, and change them together. Then unlink one and remove the color.

```sh
liris canvas add-color tour.json accent --name 'Primary button' --value '#3167ab'
liris canvas bind-color tour.json open --field fill --token accent
liris canvas bind-color tour.json home --field fill --token accent
liris canvas colors tour.json
liris canvas set-color tour.json accent --value '#62b694'
liris canvas unbind-color tour.json home --field fill
liris canvas remove-color tour.json accent
```

Use `--field stroke` for an outline. Colors accept `#RGB` or `#RRGGBB`. Name and value can change independently. To change a link, unlock the layer first. Replacing a linked paint with a different color detaches that paint. Unlinking or removing a color keeps the displayed value.

A linked fill replaces a gradient. Applying a gradient detaches the fill. Duplicated layers inherit links. Shape keys still provide their own animated fills. SVG and PNG use the resolved paints. The native project retains the bindings.

### Switch color modes

A mode gives every project color a value. Start with **Base**, copy a palette, then edit the copy. The active mode applies across all workspaces and artboards. You can also set values in another mode without changing the art you see.

```sh
liris canvas add-color tour.json button --value '#3167ab'
liris canvas bind-color tour.json open --field fill --token button
liris canvas bind-color tour.json home --field fill --token button
liris canvas add-color-mode tour.json night --name Night
liris canvas set-color tour.json button --mode night --value '#fbc71b'
liris canvas use-color-mode tour.json night
liris canvas colors tour.json
liris canvas export-prototype tour.json night.html
liris canvas add-color-mode tour.json muted --from night
liris canvas rename-color-mode tour.json muted --name Dusk
liris canvas use-color-mode tour.json base
liris canvas remove-color-mode tour.json muted
```

A new mode copies Base unless you choose a source with `--from`. The copy is independent. New colors start with the same value in every mode. In `canvas colors`, `color_tokens` lists Base values, `color_modes` holds the extra palettes, `active_color_mode` identifies the current one, and `resolved` shows the active values by color ID.

Without `--mode`, `set-color` edits the current value. Renaming a color affects all modes. Removing the active mode selects Base. Base keeps its name and cannot be removed. A project supports 32 extra modes and up to 32,768 values across them.

### Export a palette

In **Project colors → Export colors**, enter a collection name and download JSON or CSS. Both formats include all saved modes, with Base as the default. The collection name defaults to `Project`.

```sh
liris canvas export-colors tour.json palette.json --collection Brand
liris canvas export-colors tour.json palette.css --collection Brand
liris canvas export-colors tour.json - --format css
```

The file extension selects DTCG JSON or CSS. Use `--format dtcg` or `--format css` to choose explicitly. Standard output defaults to JSON. Pass `--if-revision N` to export the version you inspected.

DTCG JSON stores solid sRGB colors. Slashes in display names create groups, so `Buttons/Primary` puts Primary inside Buttons. Extra modes use an extension. Readers that ignore it see Base. Use distinct names and avoid a name that doubles as a group path.

CSS declares custom properties on `:root`. With the collection Brand, add `data-brand="Night"` to a container to apply the Night values. A color named `Buttons/Primary` becomes `--buttons-primary`. Duplicate CSS names get numeric suffixes. Each download is limited to 8 MiB.

### Import a palette

Choose **Canvas → Project colors → Import JSON** to review the Base swatches, other mode names and any matches before saving. To try the same workflow from the CLI, use the JSON file from the previous example.

```sh
liris canvas new brand-review.json --width 240 --height 160
liris canvas preview-colors brand-review.json palette.json
liris canvas import-colors brand-review.json palette.json --if-revision 0
liris canvas colors brand-review.json
liris canvas import-colors brand-review.json palette.json --update --if-revision 1
```

Both commands accept a file or `-` for standard input. Preview returns the current revision, collection, colors, extra modes and counts. Use that revision when importing. If another editor makes a change, preview again.

Exact color names require explicit confirmation or `--update`. Matching colors keep their IDs and layer bindings. Replacing a color changes every bound layer, including locked layers. Use undo to reverse the import in one step.

Import accepts one DTCG JSON collection up to 8 MiB. Use opaque sRGB values, `#RGB` or `#RRGGBB`. Nested groups become slash-separated names. The first mode maps to Base. Other modes match by name or are added, and the active mode stays selected. Aliases, ambiguous matches and duplicate JSON keys are rejected.

## Render a PNG

Draw, Canvas, Photo and Video use the same renderer. Choose a scale from 0.1 to 8. A scale below 1 gives a small draft. Each raster dimension is rounded to the nearest pixel after scaling, with halves rounded up. For example, a 31.25 × 20.25 frame produces 31 × 20 pixels at scale 1 and 63 × 41 at scale 2. The outermost pixel can include artwork just beyond the fractional edge. Animated PNGs and frame sequences follow the same rule. The background is transparent unless you specify a solid hex color.

```sh
liris draw render lake.json lake.png --scale 2
liris canvas render lake.json print.png --board main --background '#ffffff'
```

To look at a detail, render only a part of the picture:

```sh
liris draw render lake.json sun.png --around sun --scale 2
liris draw render lake.json parts.png --around sun --around ridge --area 400,180,200,150
```

`--around ID` takes the bounds of a layer or a group, with a margin of a tenth of its longer side. `--margin N` sets the margin in pixels. IDs with commas between them, such as `sun,ridge`, make one part. `--area X,Y,WIDTH,HEIGHT` takes document pixels. More than one part gives a sheet on white, with a number below each part. The answer lists the `areas` in this order. A part ignores the camera of the stage. The limit of 9 million pixels is for the part and not for the whole picture.

The ending of the name and the format of the file must agree. `export` writes SVG, so `draw export lake.json lake.pdf` refuses and names the command for a PDF.

In Draw and Canvas, open the arrow next to **Export SVG**. In Photo, choose **Export image** and then **Export PNG**. Set the scale and background, check the dimensions and download the active artboard. In the CLI use `-` as the destination to write PNG bytes to standard output. A file destination must be new. Omit `--board` to render the first artboard.

A solid rectangle that stays aligned to the pixel axes can be thinner than one output pixel. Its fill opacity accounts for how much of each pixel it covers. The original vector dimensions are preserved.

The scaled raster can have up to 9,000,000 pixels, with neither dimension exceeding 16,384 pixels. The estimated raster surface budget is 1 GiB including isolated groups and masks. For hue, saturation, color and luminosity blends, extra compositing passes can cover up to 36 million pixels per frame, counting clipping separately. Encoded output is limited to 32 MiB. Use `liris draw describe render` to inspect the limits.

## Render a JPEG

In Draw or Canvas, open the arrow beside **Export SVG** and choose JPEG. In Photo, choose **Export image** and then **Export JPEG**. In Video choose **Export video** and select JPEG to save the current frame. Set the quality and choose a solid color for transparent areas.

```sh
liris photo render lake.json lake.jpg --quality 90
liris canvas render lake.json poster.jpeg --board main --scale 2 --background '#e8edfd'
liris draw render lake.json preview.jpg --format jpeg --quality 75
```

The CLI recognizes `.jpg` and `.jpeg` regardless of case. Use `--format jpeg` with `-` for binary output on standard output. Set `--quality` to an integer from 1 through 100. Higher values generally preserve more detail and increase file size. The default is 90. The default background is white.

JPEG uses lossy compression and flattens visible layers onto the background. Keep the project file for editing or choose PNG for transparency. The same scale and pixel limits apply to PNG and JPEG. JPEG output is limited to 32 MiB. For images you plan to reopen in Photo, the separate 16 MiB import and normalized asset limits also apply.

## Keep the print size of a PNG

Choose **Image dimensions** from the Photo project menu to inspect the pixel dimensions and print size. Changing print density leaves the pixels intact. **Keep print size** resamples the pixels for a new density. Crop and Resize use nearest-neighbor sampling and require one unlocked, unmasked 8-bit image covering the canvas with no transformation. Density-only edits can also be made in layered projects.

```sh
liris photo new stamp.json --width 320 --height 240 --background '#617848'
liris photo set-density stamp.json --ppi 300 --if-revision 0
liris photo read-dimensions stamp.json
liris photo set-density stamp.json --ppi 150 --keep-print-size true --if-revision 1
liris photo crop stamp.json --rect 20,10,100,80 --if-revision 2
liris photo resize stamp.json --width 200 --height 160 --ppi 300 --if-revision 3
liris photo render stamp.json stamp.png
liris photo import label-proof.json stamp.png
liris photo read-dimensions label-proof.json
```

A PNG stores density as whole pixels per metre. Converting to pixels per inch can introduce a small rounding difference. A unitless ratio describes pixel aspect only. Missing or zero density leaves the print size unknown. Valid unequal axes are retained.

## Straighten a photographed page

In **Photo**, open the project menu and choose **Perspective crop**. Drag the four corners or enter their pixel coordinates. Use **Preview crop** to check the edges before **Apply crop**. Supply the points in order, starting at the page’s upper left and continuing to the upper right, lower right and lower left.

```sh
liris photo import flat-print.json stamp.png
liris photo preview-perspective-crop flat-print.json --corners '[[18,14],[178,20],[186,140],[9,148]]' --width 240 --output preview-crop.png --if-revision 0
liris photo perspective-crop flat-print.json --corners '[[18,14],[178,20],[186,140],[9,148]]' --width 240 --if-revision 0
liris photo render flat-print.json corrected.png
```

The preview PNG matches the applied result and leaves the project unchanged. Set both output dimensions to specify the page shape. With one or neither dimension supplied, Liris estimates the proportions using the longest opposing edges. Use `--interpolation nearest` for hard pixel edges, `bilinear` for a smoother result or the default `bicubic`. Reversing the corner order can mirror the image.

Start with one unlocked, unmasked 8-bit image covering the canvas without a transform. The four points must enclose a convex shape. A crop outside the image can introduce transparent edges.

## Keep highlight detail in Photo

Choose **Open high-depth** to keep a single source as linear floating-point RGBA. **Exposure and crop** edits that source. The 8-bit layer shown in Studio is a preview. **Convert to 8-bit** keeps the visible result for ordinary layer editing. Undo can recover the source.

The example brightens an illustration by two stops. Inspect the PNG warning, save a floating-point TIFF to keep values above white, then reopen it and lower the exposure before making a 16-bit print image.

```sh
liris draw new dunes.json --width 640 --height 360
liris draw create dunes.json rectangle sky --x 0 --y 0 --width 640 --height 360 --fill '#902f56'
liris draw set dunes.json sky --gradient '{"kind":"linear","x1":0,"y1":0,"x2":0,"y2":1,"stops":[{"offset":0,"color":"#291b49"},{"offset":0.54,"color":"#b4485a"},{"offset":1,"color":"#ec994e"}]}'
liris draw create dunes.json ellipse sunset --x 348 --y 60 --width 178 --height 178 --fill '#f9cc80'
liris draw create dunes.json path valley --x 0 --y 0 --width 640 --height 360 --fill '#3b2146' --d 'M0 327 Q221 294 394 231 Q567 168 640 221 L640 360 L0 360 Z'
liris draw render dunes.json sunset.png
liris photo read-depth-source sunset.png
liris photo import-depth dusk.json sunset.png
liris photo set-depth dusk.json --exposure 2 --if-revision 0
liris photo preview-depth-export dusk.json --format png --depth 16
liris photo export-depth dusk.json sunlight.tiff --format tiff --depth 32 --if-revision 1
liris photo import-depth evening.json sunlight.tiff
liris photo set-depth evening.json --exposure -2.125 --crop 32,18,576,324 --if-revision 0
liris photo preview-depth-export evening.json --format png --depth 16
liris photo export-depth evening.json dunes-print.png --depth 16 --allow-loss true --if-revision 1
```

**Inspect export** reports clipping, quantization, transparency loss and lossy compression for the saved revision. Review the report before allowing a lossy conversion. A 16-bit file can still round edited floating-point values. Use `--full true` to undo a crop without changing exposure.

This workflow supports PNG and uncompressed single-image classic TIFF at 8 or 16 bits, linear float32 TIFF, 8-bit JPEG and Radiance RGBE. JPEG and RGBE composite transparency over white. Use sRGB or linear sRGB sources. Other gamuts and unsupported profiles are rejected. Images must fit within 4,096 pixels per side and 750,000 total pixels.

## Work with image layers in Photo

In Studio choose **Open image** to create a project from JPEG, PNG or OpenRaster at its original dimensions. Choose **Place image** to add a JPEG or PNG layer at the upper left of the active artboard. You can then move, resize, rotate, hide or reorder the layer and adjust its opacity.

The CLI accepts a file path or `-` for PNG input on standard input. Placement coordinates use document pixels. `--width` and `--height` give the picture a size. With only one of them, the picture keeps its shape. The example uses the lake image and badge project from above.

```sh
liris draw render badge.json badge.png
liris photo import montage.json lake.png --id lake
liris photo place montage.json badge badge.png --x 48 --y 36 --if-revision 0
liris photo set montage.json badge --opacity 0.75
liris photo inspect montage.json
liris photo render montage.json montage.png
liris photo export montage.json montage.svg
```

For a JPEG file, use `liris photo import portrait.json photo.jpg` or `liris photo place montage.json portrait photo.jpeg --x 0 --y 0`. Liris recognizes `.jpg` and `.jpeg` regardless of case. For JPEG data on standard input, use `-` with `--format jpeg`. Both import and placement also accept `--format jpg`.

To build a page with many pictures, place them in one batch with shapes, groups and keys. `apply` takes the JSON array itself, a file or `-`. The order of the changes is the order of the layers.

```json
[
  {"op":"create","id":"ground","kind":"rectangle","x":0,"y":0,"width":1280,"height":720,"fill":"#1d2a38"},
  {"op":"place_image","id":"badge","source":"badge.png","x":48,"y":36},
  {"op":"place_image","id":"badge-small","source":"badge.png","x":900,"y":36,"width":120}
]
```

```text
liris photo apply montage.json page.json
```

`source` is a PNG or JPEG file. A relative path starts at the folder where you run the command. Without `width` and `height` the picture keeps its native size. With one of them the other follows. `above`, `below`, `to` and `inside` place the picture among the other objects by name. Layers with the same file share its pixels in the project.

Photo accepts 8-bit baseline or progressive grayscale, YCbCr and RGB JPEGs. It applies EXIF orientation, including mirrored orientations, before placing the pixels. It stores a normalized PNG and discards the original metadata. If the file has an ICC profile, Liris converts the colors to sRGB. CMYK and YCCK are unsupported. To export edited pixels, choose PNG or JPEG, or use OpenRaster for editable layers.

Use any static PNG. Liris stores it as 8-bit RGBA in sRGB. If the file declares another color space, such as Display P3 or linear light, Liris converts the colors. Frames that FFmpeg writes from ordinary video keep their pixels. A picture with HDR color (PQ or HLG) is refused, because it needs a tone curve first. The 16 MiB limit applies to both input and normalized PNG data. The same per-image dimensions and pixel limits apply as for rendering. The images that one frame shows can have up to 360 million source pixels, counting each placement. Liris draws an image that is much smaller than its source from a reduced copy, and skips images outside the frame, so a few large cut-outs do not make a film slow. Many of them on one frame do: a frame with 28 cut-outs of 1324 × 2320 pixels needs several seconds. Save them near the size at which the film shows them.

Liris embeds each distinct normalized PNG once across the project and its history. The asset pool allows up to 128 ordinary images and 1,024 additional PNGs used only for footage, with a combined limit of 312 million source pixels. The project size limit still applies. Inspection returns the asset identifier and original dimensions. Bounds include transparent margins. SVG export embeds visible images. Keep the project file for editing because the SVG importer does not accept embedded images.

### Correct radial lens distortion

Select the full-canvas image and open **Lens correction**. Try a signed amount and check the center, straight lines near the edge and the image corners in the preview. Select transparent edges, extension, black or white before applying. Undo restores the prior raster.

After importing a single raster into a new Photo project, review at revision 0 and apply the same settings.

```sh
liris photo import architectural-photo.json lake.png
liris photo preview-lens-correction architectural-photo.json --distortion -35 --edge transparency --if-revision 0 --output lens-proof.png
liris photo lens-correction architectural-photo.json --distortion -35 --edge transparency --if-revision 0
```

The correction keeps the image dimensions. It requires one unlocked, untransformed, unmasked full-canvas raster.

## Save alternate views of the same layers

In Photo, open **Layer compositions**, name a view and choose **Capture current**. Select which properties to recall. **Preview** shows the result without applying it. **Restore working state** returns to the arrangement from before you applied a composition, keeping later changes to individual properties.

```sh
liris draw new window-views.json --width 360 --height 176
liris draw create window-views.json rectangle sky --x 0 --y 0 --width 360 --height 176 --fill '#326683'
liris draw create window-views.json ellipse sun --x 36 --y 40 --width 72 --height 72 --fill '#ffcb78'
liris photo edit-layer-comps window-views.json '{"action":"capture","id":"early","name":"East window"}' --if-revision 2
liris draw move window-views.json sun --x 232 --y 67
liris photo edit-layer-comps window-views.json '{"action":"capture","id":"late","name":"West window"}' --if-revision 4
liris photo layer-comps window-views.json
liris photo preview-layer-comp window-views.json early --if-revision 5 --output east-window.png
liris photo edit-layer-comps window-views.json '{"action":"apply","id":"early"}' --if-revision 5
liris photo edit-layer-comps window-views.json '{"action":"restore"}' --if-revision 6
liris photo render window-views.json west-window.png
```

A view can recall visibility, position, and opacity and blend settings. Resizing an object keeps its new size. The preview report lists missing objects, blocked edits and positions managed by a layout. A locked change stops the apply. A replacement with a deleted object's ID stays separate. Keep the native project to preserve these views.

### Unpack one Video composition instance

Select a placed instance and open **Compositions**. Under **Unpack selected instance**, choose a stage frame and preview it. The preview compares the exact picture before and after unpacking. Apply to replace the selected instance with an ordinary editable group and viewport clip. The original definition and other instances stay linked. The first new editable layer becomes selected. Use Undo to restore the instance.

```text
liris video read-composition-unpack cut.json inset --if-revision 2
liris video preview-unpack-composition cut.json inset review.png --frame 12 --if-revision 2
liris video unpack-composition cut.json inset --if-revision 2
```

The plan shows each new child ID, its stage interval and which layers remain only in the definition because they fall outside the placed time range. Use a visible, fully opaque root instance with translation and flat vector or raster contents. Nested compositions, scale, rotation, keys, masks and live adjustments are outside this workflow.

### Export a set of compositions

Open **Layer compositions → Export image set**. Choose a set and image format. **Preview filenames** shows the names in composition order. Check for locked or missing layers, then download one image or a ZIP.

This example uses the two views in `window-views.json` above.

```sh
liris photo plan-layer-comp-export window-views.json --if-revision 7 --options '{"prefix":"Sky","ids":["late","early"]}'
liris photo export-layer-comps window-views.json --if-revision 7 --options '{"prefix":"Sky","ids":["late","early"]}' --zip sky-views.zip
liris photo export-layer-comps window-views.json --if-revision 7 --options '{"format":"jpeg","prefix":"Sky","comments":false}' --directory sky-jpeg
```

The first image is East window, even if you list its ID last. Omit `ids` to include all views. To export the last applied composition, pass `{"active_only":true}`. Use a new directory or ZIP path. Liris checks for collisions after making the filenames safe. The project stays at the same revision. For a pipeline, `--zip -` writes the archive to standard output.

## Organize photos before placing them

Open **Photo library** in Photo to add PNG, JPEG or supported DNG images to a project. Choose a thumbnail to rate it, flag it as a pick or a reject, or assign a color label. Albums hold the images you choose. Saved filters find matching images each time you use them.

```sh
liris photo new shoot.json --width 960 --height 540
liris photo add-photos shoot.json wide lake.jpg detail badge.png
liris photo set-photo shoot.json wide --rating 5 --flag pick --label blue
liris photo set-photo shoot.json detail --rating 3 --label yellow
liris photo add-album shoot.json water --name Water
liris photo include-photo shoot.json water wide
liris photo photos shoot.json --album water
liris photo save-filter shoot.json best --name Favorites --rating 4 --flag pick
liris photo photos shoot.json --filter best
liris photo place-photo shoot.json wide landscape --x 0 --y 0
liris photo render shoot.json landscape.png
```

`add-photos` takes pairs of IDs and files in one undoable change. Use `add-photo PROJECT ID FILE` for one image. Pass `-` to read from standard input and `--name` for a custom display name. For JPEG and PNG, the project stores normalized pixels and library details. Keep the source files for the original encoding and metadata. For DNG, the project also embeds the original file, including any private metadata. Undo history can retain a removed image. Adding a photo leaves the canvas untouched. Placing it adds an editable image layer. Changes to that layer leave the library image intact.

Combine `--search`, `--album`, `--rating`, `--flag` and `--label` on `photos` or `save-filter`. Search matches part of a name regardless of case. Choose `--rating-op at-least`, `at-most` or `exactly`. Ratings run from 1 to 5. A rating of 0 clears a photo’s rating and disables the rating constraint in a query. Flags are `pick`, `reject` and `none`. Labels are `red`, `yellow`, `green`, `blue`, `purple` and `none`. To reuse a saved query, pass `--filter ID` alone.

`exclude-photo` removes one membership. `remove-photo` takes the photo out of the library and its albums without changing existing layers. To remove an album referenced by a saved filter, use `remove-filter` first. Projects support up to 128 library photos, 64 albums and 64 saved filters, subject to the shared image limits and 32 MiB project size including undo history.

## Print a contact sheet

In **Photo library → Contact sheet**, review the entire library, an album, a saved filter or an ordered selection. Choose A4 or Letter, orientation, grid size and captions. Inspect individual pages as PNGs and download the complete PDF.

```sh
liris photo preview-contact-sheet shoot.json --album water --if-revision 7
liris photo preview-contact-sheet shoot.json proof-sheet.png --page 1 --filter best --columns 2 --rows 2 --if-revision 7
liris photo export-contact-sheet shoot.json print-sheet.pdf --photos detail,wide --paper letter --landscape --columns 2 --rows 1 --captions --page-numbers --if-revision 7
```

Without an output path, preview returns the sheet plan and image bounds in points. The default is an A4 portrait sheet with three columns, four rows and filename captions. Choose 1–8 columns and 1–10 rows. The library and filters keep display order. An explicit list can include a photo more than once. Rejected photos print when included in the selection.

Each page uses the saved development settings and preserves image proportions. Each PDF page embeds the same 144 dpi pixels as the PNG preview, including captions. The limits are 128 entries, 128 million decoded image pixels and a 32 MiB PDF.

## Arrange a print layout

In **Photo library → Print layout**, choose paper, margins and a resolution. Add cells to a page and assign photos. Select a cell on the proof to edit its geometry or change its stacking order. Use **Fit** to keep the whole image or **Fill** for a centered crop.

```sh
liris photo new folio.json --width 640 --height 420
liris photo add-photos folio.json landscape lake.jpg detail badge.png
liris photo edit-print-layout folio.json '{"action":"set_settings","settings":{"paper":"letter","ppi":144,"fit":"fit","margins":{"top":0.5,"bottom":0.5,"left":0.5,"right":0.5}}}' --if-revision 1
liris photo edit-print-layout folio.json '{"action":"add_cell","cell":{"id":"cover","page":1,"photo":"landscape","rect":{"x":0.75,"y":1,"width":7,"height":5}}}' --if-revision 2
liris photo edit-print-layout folio.json '{"action":"add_page"}' --if-revision 3
liris photo edit-print-layout folio.json '{"action":"add_cell","cell":{"id":"inset","page":2,"photo":"detail","rect":{"x":2.25,"y":3.5,"width":4,"height":4}}}' --if-revision 4
liris photo edit-print-layout folio.json '{"action":"save_template","id":"spread","name":"Two prints"}' --if-revision 5
liris photo read-print-layout folio.json --if-revision 6
liris photo render-print-page folio.json inset.png --page 2 --if-revision 6
liris photo export-print-layout folio.json folio.pdf --if-revision 6
liris photo export-print-template folio.json spread spread.json --if-revision 6
liris photo new second-folio.json --width 640 --height 420
liris photo import-print-template second-folio.json spread.json --if-revision 0
liris photo edit-print-layout second-folio.json '{"action":"apply_template","id":"spread"}' --if-revision 1
```

Page numbers start at 1. Rectangles are in inches from the upper left of the paper. Read back the saved bounds to see the effect of the margins. A template carries paper settings and ordered rectangles across projects. Imported templates stay in the list until applied. Applying one replaces the active layout with empty slots. Assign photos from the receiving project before printing.

### Review photo imports for duplicates

In **Photo library**, choose files with **Add photos** and open **Review duplicates or apply a recipe**. Choose **Skip matches** or **Keep as separate photos**. Optionally enter exposure, white balance or tint for the new photos. **Review photos** lists each proposed import and its matches. **Import reviewed photos** applies the accepted entries and their adjustments as one undoable change. For a deliberate import without review, the ordinary **Import photos** control is still available.

```sh
printf '%s\n' '{"exposure":0.5}' > recipe.json
liris photo preview-import-photos catalog.json dune dune.png harbor harbor.png --duplicates skip --recipe recipe.json --if-revision 6 > review.json
receipt=$(python3 -c 'import json; print(json.load(open("review.json"))["batch_sha256"])')
liris photo import-photos catalog.json dune dune.png harbor harbor.png --duplicates skip --recipe recipe.json --if-revision 6 --if-batch "$receipt"
```

The preview compares normalized PNG and JPEG originals by pixel content and retained DNG originals by exact bytes. It also reports reused IDs and matching files earlier in the batch. Choosing **Keep** requires distinct unused IDs. Paths and names do not establish matches. The receipt binds the ordered IDs, names, input data, policy and recipe. Changes to the inputs or project require a new review. The recipe accepts only `exposure`, `temperature` and `tint`, and affects only accepted new catalog entries.

## Develop and export a library photo

In **Photo library**, choose a photo and select **Develop**. Preview exposure and white balance, compare with the original, then save the settings. You can also use the CLI on the same project.

```sh
liris photo preview-development shoot.json wide draft.png --exposure 0.75 --temperature 5500 --tint 15
liris photo develop shoot.json wide --exposure 0.75 --temperature 5500 --tint 15
liris photo export-photo shoot.json wide developed.jpg --quality 94
liris photo export-photo shoot.json wide developed.png
liris photo develop shoot.json wide --reset
```

Each edit starts from the source. Unspecified settings keep their previous values. Exposure runs from −5 to 5 stops, temperature from 2000 to 50000 K and tint from −150 to 150. The neutral settings are 0, 6500 and 0. Higher temperatures warm the image. Positive tint adds magenta. Use `--reset` by itself to return to the original. Previously placed layers keep their pixels. Place the photo again to use its new appearance.

Preview writes a PNG without saving edits. Export uses the saved appearance at the library image’s own dimensions, independent of the canvas. Give a new path or use `-` for standard output. Choose `--format png` or `--format jpeg` when streaming. JPEG uses a white background and accepts quality 1 through 100.

DNG support covers small, single-image classic TIFF files with uncompressed 16-bit strips, 2 × 2 RGB Bayer patterns or three-channel linear RGB, a single camera matrix and as-shot neutral values. Both byte orders are supported. Development uses bilinear interpolation for Bayer data and a linear exposure adjustment before conversion to sRGB. Temperature and tint are relative adjustments. Previews, placed pixels and exports are 8-bit. Compressed or tiled DNG, embedded preview directories, rotated or cropped data, dual profiles and other camera RAW formats are unsupported. The original bytes and previews share the project's size limit.

### Compare a virtual copy

In the Photo library, select a catalog photo and choose **Create virtual copy**. Name the new entry and adjust its development independently. The new copy starts with the selected variant’s settings and continues to point to the first original. Export the entries separately to compare their adjustment choices.

Keep the original while variants refer to it. Use **Detach copy** to turn a variant into an independent catalog entry while preserving its current image and adjustments. Use `photo photos` to inspect origin IDs and `photo create-virtual-copy` or `photo detach-virtual-copy` with the current revision.

### Bypass Light or white balance during development

In **Photo library → Develop → Global adjustments**, turn off **Enable Light** or **Enable white balance** to compare a render with that section bypassed. Apply the adjustments to save the enabled state. The exposure, temperature and tint controls stay editable while their sections are off. Turn the section back on to see the current values take effect.

```text
liris photo preview-development catalog.json cedar muted.png --light-enabled false --if-revision 6
liris photo develop catalog.json cedar --light-enabled false --if-revision 6
liris photo develop catalog.json cedar --exposure 0.75 --if-revision 7
liris photo develop catalog.json cedar --light-enabled true --if-revision 8
```

Light bypass renders global exposure at 0 EV. White balance bypass uses the neutral temperature and tint. Local masks, master tone curve, manual optics and crop stay active. Reset development reenables both sections and clears all adjustments. Develop variants store both enables and the visible slider values. A native catalog transfer copies the selected section's saved values and enabled state. XMP export uses the effective numeric settings. XMP import updates saved sliders and preserves each photo's native enabled state. Bypass changes and edits to a photo with a section bypassed require the current project revision.

### Save named Develop variants

Open **Photo library**, select a photo and choose **Develop → Develop variants**. Save the current development under a name. Later select the variant, use **Review restore** and apply **Restore variant**. Save or discard pending adjustment drafts before using variants. You can rename or remove a saved variant directly.

```text
liris photo save-develop-variant catalog.json cedar warm 'Warm exposure' --if-revision 6
liris photo list-develop-variants catalog.json cedar
liris photo preview-develop-variant catalog.json cedar warm --if-revision 7
liris photo restore-develop-variant catalog.json cedar warm --if-revision 7
liris photo rename-develop-variant catalog.json cedar warm 'Window light' --if-revision 8
liris photo remove-develop-variant catalog.json cedar warm --if-revision 9
```

Variants remember exposure, white balance, tint, the master tone curve, local masks, manual optics and crop using the selected photo's retained original. The preview reports current and proposed settings, dimensions and the predicted PNG digest. Restore changes only that photo's development in one undoable edit. Catalog metadata, other photos, and pixels on already placed layers keep their own edits. A newly created virtual copy starts with its own empty set of variants. The limits are 16 variants per photo and 256 per library.

## Adjust exposure in part of a photo

Open **Develop** for a library photo and expand **Local exposure masks**. A linear gradient starts at full strength and fades to zero. A radial mask changes exposure inside an ellipse. Drag the handles on the picture or enter the coordinates in the editor. These adjustments belong to the library photo. A raster layer mask controls the transparency of a placed layer.

```sh
printf '%s\n' '[{"id":"sky","name":"Sky","exposure":-0.75,"components":[{"kind":"linear","start":[0.5,0.15],"end":[0.5,0.65]},{"kind":"radial","op":"subtract","center":[0.65,0.22],"rx":0.12,"ry":0.12,"feather":50}]}]' > sky-masks.json
liris photo preview-development shoot.json wide sky-preview.png --masks sky-masks.json
liris photo develop shoot.json wide --masks sky-masks.json
liris photo export-photo shoot.json wide sky-adjusted.png
liris photo develop shoot.json wide --clear-masks
```

Pass a JSON array to `--masks FILE` or read from standard input with `--masks -`. The array replaces the photo’s local masks. Omitting the option preserves them when you change global settings. `--clear-masks` keeps those settings. `--reset` removes both local and global adjustments. Use `local_masks` from `photos` to inspect or reuse saved masks. In a batch, send the array as `masks` on `develop_photo`.

Each mask has a unique ID, a display name, an exposure from −5 to 5 stops and one or more components. Set `visible` to false to disable a mask. Set `invert` on a component or an entire mask to swap the affected area. Start with `add`, the default. Additional components can `add`, `subtract` or `intersect`. Up to eight masks and eight components per mask are supported, with 16 components total.

Positions run from 0 to 1 across the width and height, starting at the upper left. Both radii use the longer side as the unit. A radial mask accepts a clockwise `angle` in degrees and `feather` from 0 to 100 percent. The example darkens the top of the photo and leaves a soft circular opening.

## Exchange photo ratings and adjustments with XMP

Use an XMP sidecar to transfer photo metadata or apply the same global exposure and white balance to several shots. Select the photo in **Photo library**, preview the fields in the sidecar, then choose which photos to update. Review the targets before applying.

```sh
liris photo export-xmp shoot.json wide lakeside.xmp
liris photo preview-xmp shoot.json detail lakeside.xmp
liris photo import-xmp shoot.json detail lakeside.xmp --scope metadata
liris photo import-xmp shoot.json wide lakeside.xmp --also detail --scope development
```

Use `-` to read or write an XMP packet through standard input or output. A file destination must be new. You can repeat `--also ID` to apply one sidecar to multiple library photos in a single undoable edit. By default, import applies all supported fields present in the packet. Choose `--scope metadata` for rating, color label and flag or `--scope development` for global exposure, temperature and tint. Missing fields stay unchanged. Local masks and previously placed layers stay in the project.

Liris reads standard XMP rating and label properties, Camera Raw exposure and custom white balance controls, and a subset of photo flag and adjustment extensions. A rating of −1 rejects the photo and clears its stars. As Shot restores the neutral white balance. Export creates a fresh sidecar with the supported fields. It leaves out source paths, camera metadata, other application settings and local masks. Keep the original sidecar to preserve other metadata. Input must be UTF-8 XML up to 256 KiB without a document type declaration.

## Make a PowerPoint presentation from photos

In **Photo library**, open **Photo slides** to preview and download a separate presentation. Choose the whole library, an album or a saved filter. Changes you have already applied to the photos appear in the deck.

```sh
liris photo preview-slides shoot.json --album water --layout 2title --captions
liris photo export-slides shoot.json album.pptx --layout 2 --captions
```

Use `--filter best` for the saved Favorites filter. Leave out both selectors to include the whole library in library order. The default `fit` layout fits one picture inside a narrow margin. Use `1`, `2` or `4` for a wider margin and a regular grid. Append `title` to a grid layout to use the first photo name on each slide as its heading. Titles and captions show photo names without the last extension.

The slides contain editable PowerPoint pictures of the developed photos. They leave out original RAW files and existing project slides. Use a new `.pptx` path or `-` for standard output. Export leaves the project unchanged. The Docs text slide importer cannot reopen picture slides.

## Edit PSD and PSB layers

In Photo choose **Open image** and select a PSD or PSB. Open **Export image** and choose **Download PSD** or **Download PSB** to share the edited layers and a merged preview. Keep your Liris project for undo history.

```sh
liris photo new mist.json --width 240 --height 180 --background '#244155'
liris photo add-layer mist.json fog
liris photo paint mist.json fog --points '[[48,115],[120,95],[190,102]]' --size 36 --color '#bad3da'
liris photo add-mask mist.json fog --from alpha
liris photo export mist.json mist.psd --if-revision 3
liris photo import mist-reopened.json mist.psd
liris photo inspect mist-reopened.json
liris photo export mist-reopened.json - --format psb | liris photo import mist-copy.json - --format psb
```

Both formats support 8-bit RGB raster layers, alpha, Raw or PackBits compression, signed whole-pixel offsets, names, compatible blend modes, opacity, visibility, full edit locks and simple pixel masks. Use one whole-pixel artboard at the origin. Files are limited to 32 MiB, with up to 128 layers and 16 million layer and mask pixels in total. PSB uses the same Liris limits as PSD.

Groups, effects, clipped layers, editable text, vector artwork, embedded color profiles, live adjustments, resized or rotated layers, and masks with density or feather cannot be represented by this workflow. For a flat copy, use **Export PNG**.

## Exchange layered images with OpenRaster

In Photo, choose **Open image** to open a layered `.ora` file in a new project. To save the latest project revision as ORA, choose **Export image** and then **Download ORA**. Use **Export PNG** in the same menu for a flattened image.

```sh
liris photo export montage.json layered.ora
liris photo import reopened.json layered.ora
liris photo inspect reopened.json
liris photo export reopened.json - --format ora | liris photo import streamed.json - --format ora
```

A `.ora` suffix selects OpenRaster. On streams, use `--format ora` on both commands. The defaults for streams are PNG input and SVG output. Import creates a new project with new layer and group IDs. Use `inspect` to find the IDs. Pass `--id` only for PNG input.

ORA preserves native-size PNG layers, nested groups, names, layer edit locks, signed whole-pixel offsets, visibility, opacity, blend modes and image resolution. Missing resolution defaults to 72 on each axis. Exports include a merged image and a thumbnail with a longest side of at most 256 pixels. The export uses the base artwork. Keep the Liris project for history, original adjustment sources, animation, other workspaces and revision tracking.

Use one origin-zero artboard matching the document with whole-pixel dimensions. Liris folds whole-pixel layer translations into offsets. It rejects vector artwork, resized or rotated images, masks, group transforms, group locks and pass-through groups with reduced opacity. Choose **Normal** on a group to isolate its contents before fading it.

An archive can contain up to 512 entries, 4,096 layers and groups together, and 64 nested group levels. The archive limit is 32 MiB with at most 64 MiB of expanded entries and a 2 MiB `stack.xml`. Each PNG must fit the PNG import limits. The native project must also fit its size limits.

### Combine several exposures

In Photo, open **Stack exposures** in the project menu. Choose two to twelve aligned PNG or JPEG files. Open the Smart Object, choose a **Stack mode**, then preview and apply. The individual images remain editable.

```sh
liris draw new exposure.json --width 176 --height 96
liris draw create exposure.json rectangle water --x 0 --y 0 --width 176 --height 96 --fill '#29758b'
liris draw create exposure.json ellipse boat --x 15 --y 37 --width 25 --height 12 --fill '#f7e4bd'
liris draw render exposure.json boat-one.png
liris draw move exposure.json boat --x 75 --y 37
liris draw render exposure.json boat-two.png
liris draw move exposure.json boat --x 135 --y 37
liris draw render exposure.json boat-three.png
liris photo new water.json --width 176 --height 96
liris photo place-smart-stack water.json crossing boat-one.png boat-two.png boat-three.png --mode mean --if-revision 0
liris photo preview-smart-stack water.json crossing --mode median --output still.png --if-revision 1
liris photo preview-smart-stack water.json crossing --mode entropy --output changes.png --if-revision 1
liris photo preview-smart-stack water.json crossing --mode standard-deviation --output spread.png --if-revision 1
liris photo set-smart-stack-mode water.json crossing --mode median --if-revision 1
liris photo read-smart water.json crossing
```

The boat visits each position just once. **Mean** shows three faint boats. **Median** keeps the water. **Entropy** marks the three places where the samples differ. **Standard deviation** shows the spread in each channel. **Variance** emphasizes larger differences. Use **Skewness** to see which side of the average has the longer tail. Values lighter than middle gray indicate a brighter tail. **Kurtosis** highlights occasional extreme values.

**Minimum**, **Maximum**, **Range** and **Summation** operate on each channel. Choose **None** to return to ordinary compositing. The statistical modes skip transparent samples and give all remaining samples equal weight. A pixel with at least one contributor becomes opaque.

Source files can total up to 8 MiB. Place the images with matching framing. They start at the top left. A change to the shared source updates its linked copies.

### Share editable source artwork

In Photo, choose **Place Smart Object** in the project menu to embed a still image or a layered Liris project. Duplicate the layer, move one copy, then select **Edit contents**. Both copies follow edits to the source. Each keeps its own position, transform and mask.

```sh
liris draw new logo-source.json --width 120 --height 80
liris draw create logo-source.json rectangle card --x 0 --y 0 --width 120 --height 80 --fill '#23394a'
liris draw create logo-source.json ellipse dot --x 36 --y 16 --width 48 --height 48 --fill '#e99663'
liris photo new badges.json --width 280 --height 112
liris photo place-smart badges.json first logo-source.json --x 12 --y 16
liris photo duplicate badges.json first second
liris photo move badges.json second --x 148 --y 16
liris photo read-smart badges.json first
liris photo edit-smart badges.json first '[{"op":"set","id":"dot","fill":"#64cfad"}]' --if-revision 3
liris photo export-smart badges.json second edited-logo.json --if-revision 4
liris photo rasterize-smart badges.json second --if-revision 4
liris photo replace-smart badges.json first logo-source.json --if-revision 5
liris photo render badges.json badges.png
```

The second copy keeps the green dot after you rasterize it. Replacing the shared source restores the orange dot on the first copy. Export a source as an editable Liris project before working on it separately. Replacing a masked source requires matching pixel dimensions.

Photo accepts PNG, JPEG, OpenRaster, PSD, PSB and still Liris projects up to 8 MiB for this workflow. The project embeds its sources. External links and nested Smart Objects are unsupported. Rasterize each instance before exporting to a layered interchange format. The PNG or JPEG preview uses the rendered composite.

## Name and blend layers

Select a layer or group in Studio. Use **Appearance** to change its display name, blend mode and opacity, then choose **Apply**. Names may repeat. Use the ID below the name field in commands. Renaming keeps the same ID and animation keys. Clear the name with `--name ''`. Names can use up to 512 UTF-8 bytes and cannot contain control characters.

```sh
liris photo set montage.json badge --name 'Lake badge' --blend multiply --opacity 0.625
liris photo group montage.json marks lake badge
liris photo set montage.json marks --name 'Paint & Ink' --blend normal --opacity 0.8
liris photo render montage.json marks.png
liris photo set montage.json marks --blend pass-through --opacity 1
liris photo ungroup montage.json marks
```

Use `set` in Draw, Photo or Video. Opacity ranges from 0 to 1 in the CLI and from 0 to 100% in Studio. Choose from `normal`, `multiply`, `screen`, `overlay`, `darken`, `lighten`, `color-dodge`, `color-burn`, `hard-light`, `soft-light`, `difference`, `exclusion`, `hue`, `saturation`, `color` and `luminosity`.

New groups use `pass-through` so their children can blend with layers below the group. Choose `normal` to blend the children against a transparent background first. Other group blend modes combine the finished group with the layers below it. Group opacity applies to the composite. To ungroup, remove any clip, show the group and restore full opacity and `pass-through`.

## Paint on an image or a blank layer

In Photo, choose **New project** and pick a transparent, white or custom background. Use **New layer** to put paint on its own transparent image above existing artwork. Select the image and press **P** for Brush or **E** for Eraser. Open the brush settings to change color, size, softness and pen pressure. Drag to paint, release to commit one undo step or press Escape to cancel before release. With the artwork focused, use arrow keys to move the brush, Shift to move ten pixels and Space to stamp a dot.

```sh
liris photo new retouch.json --width 320 --height 200 --background '#354976'
liris photo add-layer retouch.json ink
liris photo paint retouch.json ink --points '[[20,110,0.3],[100,60,1],[250,120,0.7]]' --size 24 --pressure size --hardness 0.5 --opacity 0.8 --color '#ffc885'
liris photo paint retouch.json ink --points '[[145,40],[145,130]]' --size 12 --mode erase
liris photo render retouch.json retouch.png
liris photo export retouch.json retouch.ora
```

`photo new` without a background starts with an empty artboard. Supply `--background transparent` or a quoted `#RRGGBB` value to create an initial image named `image`. Use `--id` to choose its ID. `add-layer` defaults to transparent at the board origin, with the board dimensions rounded to whole pixels. Use `--board`, `--x`, `--y`, `--width`, `--height` and `--background` to override those defaults.

Pass 1 to 8,192 points as `[x,y]` or `[x,y,pressure]` in the original image's pixels, independent of its position, scaling or rotation. The upper-left pixel center is `[0.5,0.5]`. Pressure ranges from 0 to 1 and defaults to 1. Choose `--pressure size`, `opacity`, `both` or `none` (default). The brush starts black with a 20 px diameter. Set `--size` from 0.5 to 5,000 and `--spacing` from 0 to 10 diameters (default 0.1, minimum step 0.25 px). Hardness, flow per dab and opacity per stroke each range from 0 to 1 and default to 1. Studio shows these settings and spacing as percentages.

A stroke may place up to 65,536 dabs. Paint counts the image, each clipped dab rectangle and any additional sampling for tiny brushes toward the shared limit of 36 million pixels for layer creation, painting and color adjustments per batch. In `photo apply`, use `add_raster` and `paint` with explicit layer IDs when creating and painting in a single batch. `@selection` refers to the selection before the batch. **Reset to original** clears paint, erasures, clone strokes, repairs and color adjustments made since the image’s starting point.

### Review a stroke after another edit

If someone saves a change while you paint, Studio keeps the unsaved stroke in the open tab. The review dialog shows the saved image and shades the area you painted. Check the target and, for Clone or Heal, the sample. Applying the same stroke to changed pixels can produce a different result.

Choose **Apply stroke** to retry on the reviewed revision or **Discard stroke** to leave the project as it is. If the project changes again, choose **Review latest** first. Studio blocks a retry when the target is locked, hidden, missing or incompatible. Closing or reloading the tab loses the pending stroke.

### Protect visible detail during Photo repair

Open a Spot repair preview and expand **Protect pixels**. Add up to eight rectangles in source-layer pixels, then **Update preview**. Cyan marks the part of the brush that can change. Magenta marks protected source pixels. Review the complete result before applying.

```text
liris photo preview-repair photo.json image protected.png --points '[[60,34]]' --size 22 --method texture --context-padding 32 --protect-rects '[[54,30,7,7]]' --view areas --if-revision 0
liris photo repair photo.json image --points '[[60,34]]' --size 22 --method texture --context-padding 32 --protect-rects '[[54,30,7,7]]' --if-revision 0
```

Rectangles use integer `[x,y,width,height]` coordinates with exclusive right and bottom edges. Overlaps count once. Protected pixels retain their original RGBA values. Edge repair and Guided corner also skip protected pixels when estimating a boundary, so adding a rectangle can change or prevent the proposal. A fully protected brush is refused.

### Retouch with the clone stamp

To work on a separate layer, select **New layer** in Photo and keep the transparent background. Press **S** to choose Clone stamp. In brush settings, choose the image under **Source layer**. To retouch an image directly, leave **Current layer** selected. Alt-click the patch to sample, or choose **Set source** and tap it. Paint over the area to repair. The cross shows where pixels come from. **Keep source aligned** retains the offset across strokes. Clear the checkbox to restart each stroke from the same source point.

```sh
liris photo add-layer retouch.json repairs
liris photo clone retouch.json repairs --source-layer ink --source 100,60 --points '[[100,135],[125,145]]' --size 28
liris photo clone retouch.json repairs --source-layer ink --offset 0,-75 --points '[[140,150],[175,165]]' --size 28
liris photo render retouch.json repaired.png
```

Choose exactly one of `--source X,Y` (the source pixel at the first point) or `--offset DX,DY` (source minus destination). Both positions use their own image's original pixel coordinates. Liris rounds the offset to the nearest pixel, with ties away from zero. The stamp reads pixels as they were at the start of the stroke, even when the stroke crosses its source. Layer transforms, layer opacity and blend modes do not change sampled pixels. Transparent or out-of-bounds samples leave the destination unchanged.

Use the same size, pressure, hardness, flow, opacity and spacing as `paint`. The source supplies the color. A clone stroke counts the source and destination images separately toward the raster work limit, even for one layer. For batches use `{"op":"clone","id":"repairs","source_layer":"ink","source":[100,60],"points":[[100,135]],"size":28}`. To repeat a spot correction at a different position, change `points` and keep `source` fixed.

### Smooth a repair stroke

Choose **Smoothing** in the brush settings for Clone stamp, sampled Heal or Spot repair. A higher percentage rounds changes of direction. The brush can fall behind a fast pointer, so check the end of the stroke. Pressure follows the original samples. Use zero for exact input coordinates.

```sh
liris photo new smooth.json --width 288 --height 160 --background '#f6e8bc'
liris photo paint smooth.json image --points '[[26,36],[70,29],[117,46],[142,22],[186,37],[252,42]]' --color '#205667' --size 14
liris photo clone smooth.json image --offset 0,-70 --points '[[26,106],[70,99],[117,116],[142,92],[186,107],[252,112]]' --size 34 --stroke-smoothing 37.5 --if-revision 1
liris photo render smooth.json smooth.png
```

Use `--stroke-smoothing` on `clone`, `heal`, `repair` or `preview-repair`. In an edit batch use `stroke_smoothing`. The range is 0 to 100 percent and the default is zero. Fractions are allowed. Values of 95 and above share the same maximum effect.

### Remove a spot or scratch automatically

Select an unlocked image in Photo and press **Shift+J** for **Spot repair**. Click a spot or drag along a scratch. Keep the brush a little wider than the mark. The overlay shows the path, and releasing the pointer applies the repair. Press Escape during a stroke to cancel.

```sh
liris photo new sample.json --width 160 --height 96 --background '#56775b'
liris photo paint sample.json image --points '[[60,48],[80,48]]' --size 5 --color '#ffeed0'
liris photo repair sample.json image --points '[[60,48],[80,48]]' --size 14 --if-revision 1
liris photo render sample.json repaired-surface.png
```

In brush settings, choose **Content aware** to follow surrounding detail, **Proximity match** for a nearby patch or **Create texture** to rebuild detail from local samples. A proximity stroke with multiple dabs follows the same edges as Content aware. Use `--method content-aware`, `--method proximity` or `--method texture` from the CLI, or set `"method"` in an edit batch. Omitting the option chooses Content aware.

In **Create texture**, try **Preserve edges** near a corner where the repair crosses two different surfaces. It is off by default. Use **Preview next stroke** to inspect the full result before committing. This option can change how detail is synthesized. Check the result against your own original.

```sh
liris photo new patch.json --width 160 --height 96 --background '#56775b'
liris photo paint patch.json image --points '[[60,48],[80,48]]' --size 5 --color '#ffeed0'
liris photo preview-repair patch.json image texture-preview.png --points '[[60,48],[80,48]]' --size 14 --method texture --preserve-edges true --if-revision 1
liris photo repair patch.json image --points '[[60,48],[80,48]]' --size 14 --method texture --preserve-edges true --if-revision 1
liris photo render patch.json texture-repaired.png
```

Spot repair uses surrounding pixels on that image. It works best on small marks with clean texture nearby. Check edges and fine details after the repair. Undo the stroke and try **Heal** to choose a sample yourself if the result looks wrong. Keep enough clean pixels around each mark. The brush can follow a consistent row or column of pixels, or look for matching patches up to 64 pixels away. The repair area and its border must fit 524,288 pixels. Each stroke allows up to 12 million search steps within the shared batch limit. Use a smaller brush or shorter strokes if a repair exceeds those limits.

Use the same size, hardness, pressure, spacing, flow and opacity settings as the paint brush. Omit color, mode and sample coordinates. In an edit batch, use `{"op":"repair","id":"image","points":[[60,48]],"size":14}`.

### Repair a repeating texture

For a small mark on striped paper or cloth, choose **Create texture**, turn on **Preserve edges**, and set the brush just wider than the mark. Clean repetitions around the stroke help the repair continue the pattern. Use **Preview next stroke** to check the spacing and color of the repaired area against its surroundings.

The earlier spot-repair example leaves `patch.json` at revision 2. This read-only command previews an additional point on that image.

```sh
liris photo preview-repair patch.json image repeat-preview.png --points '[[71,48]]' --size 14 --method texture --preserve-edges true --if-revision 2
```

### Repair a mark at a corner

Use **Create texture** with **Preserve edges** where a blemish covers the meeting point of two visible edges. Center a short stroke on the mark and keep clean portions of both edge directions beside it. In the preview, check where the two edges meet and compare the grain on each side. Use a smaller stroke when nearby detail changes.

### Check an oblique repair

At an angled join, keep the brush close to the blemish so nearby pixels still show the direction and contrast of both sides. Zoom in on the preview and inspect the transition through the stroke and any fine detail beside it. For a soft transition or a large missing region, compare a smaller automatic stroke with sampled **Heal**.

### Review a targeted repair area

In Photo, choose **Spot repair → Create texture** and enable **Targeted repair** in brush settings. Brush over the pixels you want to change, then inspect the affected pixels and the larger context in the review. Context padding runs from 32 to 64 source pixels around the affected brush and clips at image edges. The repair keeps the source alpha channel. The brush still determines what changes, so review narrow strokes that cross a mark or an edge.

With an imported layer named `image` at revision 0, save the marked crop or stream the proposed artboard for review before applying.

```text
liris photo preview-repair project.json image areas.png --method texture --size 11 --points '[[36.5,36.5]]' --context-padding 32 --view areas --if-revision 0
liris photo preview-repair project.json image - --method texture --size 11 --points '[[36.5,36.5]]' --context-padding 32 --if-revision 0 > proposed.png
liris photo repair project.json image --method texture --size 11 --points '[[36.5,36.5]]' --context-padding 32 --if-revision 0
```

The marked crop is in layer source coordinates. The cyan region shows affected brush pixels and amber shows the inference context. Omitting context padding keeps the standard repair.

### Repair an interruption across an edge

In **Photo → Spot repair → Edge repair**, mark one small blemish where it crosses a straight boundary or a corner. Use a single dab 4–32 source pixels wide. Studio compares the original and proposed source pixels side by side. Switch **Compare** to **Artboard** to check the composite. If a letter or small design feature should stay intact, mark it under **Protect pixels** and update the preview.

```text
liris photo preview-repair edge.json image before.png --points '[[48,46]]' --size 18 --method edge-repair --view source-before --if-revision 0
liris photo preview-repair edge.json image after.png --points '[[48,46]]' --size 18 --method edge-repair --view source-result --if-revision 0
liris photo preview-repair edge.json image area.png --points '[[48,46]]' --size 18 --method edge-repair --view areas --if-revision 0
liris photo repair edge.json image --points '[[48,46]]' --size 18 --method edge-repair --if-revision 0
```

Replace the layer ID, mark and revision with those from the saved project. The example assumes opaque material on each side and a small break near the center of the dab. Use the same settings and revision for preview and apply. A conflicting edit requires a fresh review.

The crop views show uncomposited source pixels and preserve source alpha. File output includes the source rectangle. Omit `--board` for those views. A regular result preview still shows the artboard. The repair uses a default 32-pixel context and refuses competing or weak boundaries. For a curved edge, use **Guided arc**. For a failed corner estimate, try **Guided corner** or sample a clean patch with Heal.

### Guide a repair around a straight-edged corner

In **Photo → Spot repair**, choose **Guided corner** and set a small brush. Pick the intended meeting point, then one clean point on each visible edge beyond the brush. Review the saved image, proposed result and affected area. Add protected rectangles if the brush covers a nearby detail you want to keep. Apply or discard the reviewed stroke.

```text
liris photo preview-repair corner.json image proposed.png --points '[[38,36]]' --edge-points '[[38,36],[57,36],[38,55]]' --size 14 --method guided-corner --if-revision 0
liris photo repair corner.json image --points '[[38,36]]' --edge-points '[[38,36],[57,36],[38,55]]' --size 14 --method guided-corner --if-revision 0
```

The native coordinates are source pixels. Guides form two rays 35–145 degrees apart around a vertex near the center of one dab up to 32 pixels wide. Use this on two opaque, visibly contrasting surfaces with clean support on the sides. Complex patterns, unclear transitions and insufficient samples can stop a preview. The brush changes only unprotected color and preserves alpha. Use Guided arc for circular rims, or sampled Heal and Clone for other surfaces.

### Guide a repair along a circular edge

Choose **Spot repair → Guided arc** in Photo. Pick three points on the visible boundary of the same circular edge, with guides on both sides of the damaged section. Make one small dab over the blemish. Review the saved and proposed artboards and keep incidental detail outside the cyan brush area. Apply to save one undoable edit or discard the proposal.

Guided arc uses opaque supporting pixels and preserves the layer’s alpha and pixels outside the dab. It refuses inconsistent guides, unsupported edges and dabs that cover the guide samples. For shapes that need a sampled repair, choose Heal or Clone.

```text
liris photo preview-repair edge.json image proposed.png --method guided-arc --points '[[48.77,36.30]]' --edge-points '[[39.75,16.25],[44.24,20.99],[40.95,53.03]]' --size 13.4 --if-revision 0
```

The example uses the circular sign recipe. Use `--view before` for the saved artboard and `--view areas` for the marked source crop. Apply the same options with `liris photo repair` and the reviewed revision. The optional context padding is 32–64 source pixels.

### Edit catalog photo captions, credits and keywords

Open **Photo library**, select a photo and choose **Editorial fields**. Edit its title, caption, creator, copyright or keywords, then preview and apply. Enter one keyword per line. To copy saved values, choose **Copy saved fields to other photos**, mark the destinations and fields, and review each change before applying.

```text
liris photo preview-catalog-fields shoot.json --spec '{"action":"copy","source":"ridge","targets":["harbor","orchard"],"fields":["title","keywords"]}' --if-revision 3
liris photo edit-catalog-fields shoot.json --spec '{"action":"copy","source":"ridge","targets":["harbor","orchard"],"fields":["title","keywords"]}' --if-revision 3
```

Read saved values from each photo’s `editorial` object in `photo photos`. To change one photo, use `{"action":"set","id":"ridge","fields":{"caption":"North ridge at dawn"}}`. Supply `null` to clear a field. An empty source clears the selected destination field, and keywords replace the selected list in order. Editorial values stay in the catalog and stay out of ordinary image and XMP exports.

### Transfer catalog photo settings

Open **Photo library**, select the source photo, then choose **Transfer settings**. Choose destination photos and the saved settings to copy. Review the before and after values, then apply as one undoable edit. Choose **Review latest photos** if a project change makes the preview stale.

```text
liris photo preview-catalog-sync shoot.json ridge --target harbor --target orchard --group exposure --if-revision 2
liris photo sync-catalog shoot.json ridge --target harbor --target orchard --group exposure --if-revision 2
```

Use the revision returned by `photo photos` for preview and keep that revision for apply. Repeat `--group` to combine exposure, white-balance or masks. Masks replace the entire destination list and use the same normalized coordinates on each photo. An empty source mask list clears destination masks. The preview describes settings changes. Existing placed layers keep their pixels.

### Save and replay a Photo action

In Photo, open **Projects → Photo actions**. Give the action a name and stable ID, add adjustments in order, then save the definition. Choose an editable raster layer and preview its saved and proposed pixels. **Apply reviewed action** writes one undoable edit. Use the move buttons to revise the order and save changes. Use **Transfer action JSON** to carry the definition to another project.

```text
liris photo save-action photo.json --spec '{"version":1,"id":"dusk","name":"Dusk proof","steps":[{"kind":"exposure","stops":-0.5},{"kind":"posterize","levels":8}]}' --if-revision 0
liris photo preview-action photo.json dusk image proof.png --if-revision 1
liris photo replay-action photo.json dusk image --if-revision 1
```

Use `list-actions` to discover the project’s saved actions and `read-action` to retrieve one portable definition. Pass the JSON to `save-action --spec -` in another project. Revisions require `--replace true` and the same stable ID. The steps are Exposure, Posterize, Threshold, Desaturate and Invert. Each definition holds at most 12 steps.

### Blend a sampled repair into an image

In Photo select the image to repair and press **J** for Heal. Alt-click a clean patch or choose **Set source** and tap it. Paint over the blemish and release to see the repair. Heal takes texture from the sample and blends it into the colors around the stroke. Use a brush slightly larger than the mark so the surrounding pixels are clean. A stroke that straddles a sharp edge can soften it.

For keyboard sampling, choose **Set source**, move with the arrow keys and press Space. Use Shift with an arrow to move ten pixels. The Clone and Heal tools keep separate source points. Choose a **Source layer** in Heal settings to sample another image. The target supplies the surrounding color and opacity, so apply Heal to an existing image with visible pixels around the repair.

```sh
liris photo new surface.json --width 160 --height 96 --background '#998169'
liris photo paint surface.json image --points '[[104,48]]' --size 8 --color '#36241b'
liris photo heal surface.json image --source 40,48 --points '[[104,48]]' --size 22 --if-revision 1
liris photo render surface.json restored.png
```

Use the same coordinates, source options and brush settings as Clone. A locked layer can supply the sample. The target must be editable. The repair area, including its border, must fit 524,288 pixels. Computing the blend also counts toward the 36 million pixel work limit per batch. Use shorter strokes or a smaller brush if a repair exceeds either limit. Each stroke can be undone.

## Hide or reveal parts of an image

In Photo select an unlocked still image. Under **Layer mask**, choose **Reveal all** and click **Add mask**. Use the brush to paint black over the areas to hide. Paint white or use Eraser to reveal them again. Select **Image pixels** to go back to editing the picture. Clone, Heal, Spot repair and color adjustments always work on the underlying image.

```sh
liris photo new masked.json --width 160 --height 96 --background '#238489'
liris photo add-mask masked.json image
liris photo paint masked.json image --target mask --color '#000000' --size 24 --points '[[36,48],[124,48]]' --if-revision 1
liris photo set-mask masked.json image --enabled true --density 0.75 --feather 4.25
liris photo render masked.json preview-mask.png
liris photo apply-mask masked.json image
liris photo export masked.json applied.ora
liris photo undo masked.json
liris photo remove-mask masked.json image
```

Each image can have one mask. Use `--from hide` for a fully hidden image or `--from alpha` to move transparency into the mask. The latter makes the underlying image opaque, so disabling or removing the mask can expose colors that were invisible. The mask follows the image as it moves, scales or rotates.

Use `--target mask` for mask strokes. Omitting the target paints the image pixels. On a mask, grays reveal the image partially and colors are converted to brightness. Use `set-mask` with `--enabled false` to bypass the mask, or lower `--density` to weaken it. The CLI uses 0 to 1 and Studio uses 0% to 100%.

Use **Feather** or `--feather` to soften edges before density is applied. Enter a radius from 0 to 1000 in source pixels. The brush edits the original mask, so returning to 0 restores its sharp edges. The brush preview during a stroke is approximate. Up to 128 masks covering 36 million source pixels in total can have a positive radius, including disabled masks.

**Remove mask** discards the mask and keeps the image. **Apply mask** combines the enabled mask with the image alpha and removes the mask. Applying a disabled mask just discards it. Applying an enabled mask or creating one from alpha gives **Reset to original** a new starting image. Use **Undo** to restore the previous state.

For an atomic batch use `add_mask`, `paint` with `"target":"mask"`, `set_mask`, `remove_mask` and `apply_mask`. Use `liris photo describe add-mask` for examples. Inspect the layer’s `raster.mask` for the original mask asset, enabled state, density and feather radius. With a positive radius, `feather_asset` identifies the generated preview PNG before density is applied. Only the original mask and its settings are saved.

The project and SVG can include hidden pixels. Render a PNG to share the visible result. OpenRaster export requires applying or removing every layer mask first.

## Adjust image colors

Select an unlocked image in Photo. In **Adjustments**, choose an effect and apply it to the current pixels. Each adjustment keeps the alpha channel, layer position and opacity intact. **Undo** reverses the last edit. **Reset to original** restores the starting pixels and leaves any current mask intact. The starting image comes from creation, import or placement until you extract alpha into a mask or apply an enabled mask.

```sh
liris photo adjust montage.json lake --exposure 0.5
liris photo adjust montage.json lake --posterize 7
liris photo render montage.json poster.png
liris photo adjust montage.json lake --reset
liris photo apply montage.json '[{"op":"adjust","id":"badge","adjustment":{"kind":"invert"}}]'
```

Pass one option per adjustment. Exposure accepts −20 to 20 stops. Posterize accepts 2 to 255 whole levels. Threshold accepts a whole number from 1 to 255. Use `--desaturate`, `--invert` and `--reset` without values. Use `@selection` in place of a layer ID to target the current selection. Adjustments in one batch can process up to 36 million source pixels in total, counting repeated operations on the same layer.

## Share a symbol between video clips

In Draw or Video, open **Symbols**. Create one definition, add artwork and set motion keys on its local timeline. Place it more than once on the stage or nest it in a second definition. Choose **Loop**, **Play once** or **Hold a frame** for each instance. Editing the definition updates every placement.

In Video, use **Compositions → Precompose layers** to group consecutive picture layers into a reusable clip. Select a composition to edit its contents and preview a frame. Change the source in point to trim one placement without changing the others. Slip the footage inside a composition to update all of its placements.

```sh
liris draw new fireflies.json --width 360 --height 200
liris video set-timeline fireflies.json --fps 12 --frames 24
liris draw create fireflies.json rectangle dusk --x 0 --y 0 --width 360 --height 200 --gradient '{"kind":"linear","x1":0,"y1":0,"x2":0,"y2":1,"stops":[{"offset":0,"color":"#172044"},{"offset":1,"color":"#259588"}]}'
liris draw create fireflies.json path bank --x 0 --y 100 --width 360 --height 100 --d 'M0 36 Q68 94 175 64 Q290 40 360 0 L360 100 L0 100 Z' --fill '#134855'
liris draw create fireflies.json path reeds --x 0 --y 124 --width 360 --height 76 --d 'M0 0 L12 41 L17 16 L20 42 Q52 58 89 57 L82 35 L96 57 L100 14 L106 58 Q167 67 219 60 Q316 53 330 30 L320 4 L340 29 L349 3 L351 24 L360 5 L360 76 L0 76 Z' --fill '#0c2d42'
liris draw add-symbol fireflies.json lamp --name 'Firefly' --width 48 --height 64 --frames 12
printf '%s\n' '[{"op":"create","kind":"ellipse","id":"glow","x":0,"y":4,"width":40,"height":40,"gradient":{"kind":"radial","cx":0.5,"cy":0.5,"fx":0.5,"fy":0.5,"r":0.5,"stops":[{"offset":0,"color":"#fff796"},{"offset":1,"color":"#dfed69","opacity":0}]},"opacity":0.65},{"op":"create","kind":"ellipse","id":"light","x":15,"y":19,"width":9,"height":9,"fill":"#ffffc4"},{"op":"set_key","id":"light","frame":0,"opacity":0.3},{"op":"set_key","id":"light","frame":5,"opacity":1},{"op":"set_key","id":"light","frame":11,"opacity":0.3}]' | liris draw edit-symbol fireflies.json lamp -
liris draw place-symbol fireflies.json first lamp --x 38 --y 94 --offset 0 --playback loop --start 0 --end 12
liris draw place-symbol fireflies.json second lamp --x 118 --y 30 --offset 6 --playback loop --start 0 --end 12
liris video precompose fireflies.json pair opening --name 'Firefly pair' --layer first --layer second --if-revision 8
liris video place-composition fireflies.json echo pair --x 132 --y 34 --start 6 --end 18
liris video place-composition fireflies.json last pair --x 50 --y 8 --start 12 --end 24
liris video read-composition fireflies.json pair
liris video render fireflies.json fireflies.gif --format gif
liris video render fireflies.json fireflies.png --frame 9
```

The two lights share one symbol. Their offsets make them pulse six frames apart. Each placement of the pair reuses the same twelve frames. The end frame is exclusive.

Use `read-symbols` or `read-compositions` for IDs and `edit-symbol` or `edit-composition` for an array of local edits. Use `--if-revision` on a write after reading the project. Editable compositions support simple vector artwork, stills, frame sequences and nested instances. They share the project frame rate. Unlink any attached sound before precomposing. Live text, embedded editable objects and color tokens cannot be precomposed.

## Animate a layer in Video

In Studio open **Video** and create a timeline. Select a layer, choose a frame and key its position, opacity or transform. Play the animation or drag the playhead to preview it. Export the current frame as a PNG. Switching back to Draw or Photo returns to the base artwork.

The following example takes two seconds at 12 frames per second. Frames start at zero. The orange badge moves and fades from frame 3 through frame 15.

```sh
liris draw new scene.json --width 144 --height 96
liris draw create scene.json rectangle badge --x 8 --y 12 --width 16 --height 12 --fill '#ff6535'
liris video set-timeline scene.json --fps 12 --frames 24
liris video set-key scene.json badge --frame 3 --x 8 --y 12 --opacity 1
liris video set-key scene.json badge --frame 15 --x 104 --y 60 --opacity 0.25
liris video sample scene.json --frame 9
liris video render scene.json frame.png --frame 9
liris video remove-key scene.json badge --frame 15 --property opacity
liris video undo scene.json
```

At frame 9 the badge is at (56,36) with opacity 0.625. By default, each channel interpolates linearly between its own keys and holds the closest value beyond them. A channel without keys uses its base value. X and Y use the layer's local coordinates before its transform. The CLI accepts opacity from 0 to 1. Studio displays it as a percentage.

Use `set-key` to change one or more channels on a frame. Omit `--property` from `remove-key` to remove all keys for the layer at that frame. The ID can also be a group. The whole group then moves, turns, scales and fades as one. Its `x` and `y` keys are offsets from its saved place, and its anchor is the centre of its members unless a key sets it. Set a rate from 1 to 240 fps, including fractional rates such as 29.97, and a length from 1 to 1,000,000 frames. Shortening a timeline past a key or an explicit layer range fails. Frame count and key indices stay fixed when changing only the rate.

These timeline commands also work in Draw. Use `sample` and `render --frame` for an evaluated frame. Ordinary inspection, SVG export and PNG rendering without a frame use base artwork. Save the project file to keep the animation.

### Choose an exact frame rate

In **Video**, open the timeline settings. Select the **29.97 NTSC** preset or type `30000/1001`, apply the settings and check **Saved movie clock**. Use `29.97` for the distinct decimal rate of 2997/100 frames per second.

```sh
liris video new dial.json --width 160 --height 90
liris video set-timeline dial.json --fps 30000/1001 --frames 900 --if-revision 0
liris video inspect dial.json
liris video render dial.json dial.mov --from 0 --to 9
```

Read `timeline_clock` in the saved timeline response for the movie numerator and denominator. A fraction must contain two positive integers and evaluate to 1 through 240 fps. The project stores a numeric rate. The movie clock uses a denominator of at most 1,000,000, so arbitrary fractions can round. Unlink paired clips before changing frame rate.

### Animate rotation, scale and the pivot

Open **Transform** in the Video keyframe controls. Use **Rotation** for clockwise degrees and **Scale X** and **Scale Y** for percentages. The anchor marker shows the pivot. To spin the moving badge through one full turn while changing its proportions, add these keys to the previous example.

```sh
liris video set-key scene.json badge --frame 3 --rotation -90 --scale-x 0.5 --scale-y 1.5
liris video set-key scene.json badge --frame 15 --rotation 270 --scale-x 2.5 --scale-y 0.5
liris video sample scene.json --frame 9
liris video render scene.json spin.png --frame 9
```

The CLI takes scale ratios. A value of 1 keeps the original size, a negative value mirrors that axis and zero hides the layer at that frame. A collapsed clipping mask hides its whole group. Rotation follows the angles you enter, including full turns. At frame 9 the sample reports 90 degrees and scales of 1.5 and 1 under the layer's `motion` field.

Use `--anchor-x` and `--anchor-y` to set pivot offsets in local document units from the layer's sampled X and Y. The defaults are half the layer's width and height. For an imported path these dimensions can describe its SVG viewport. The animation scales and then rotates around the pivot before applying existing layer and group transforms.

To remove just the horizontal scale key, use `liris video remove-key scene.json badge --frame 15 --property scale-x`. In JSON batches, use `scale_x`, `scale_y`, `anchor_x` and `anchor_y` alongside `rotation`. Editing one property leaves the other keys on that frame intact.

### Squash and stretch a layer

In Video open **Transform** and switch on **Keep area**. Animate just Scale X or Scale Y with at least two keys. As the layer gets wider, it gets shorter. The preview shows the resulting scale separately from the editable values. A single key on the other axis sets its starting scale. To control that axis independently, give it at least two keys, even if the values are the same.

```sh
liris draw new stretch.json --width 160 --height 112
liris draw create stretch.json rectangle patch --x 68 --y 50 --width 24 --height 12 --fill '#f98528'
liris video set-timeline stretch.json --frames 9 --fps 12
liris video set-key stretch.json patch --frame 0 --scale-x 1
liris video set-key stretch.json patch --frame 8 --scale-x 2
liris draw set-keep-area stretch.json patch --enabled true
liris draw set stretch.json patch --stroke '#1b2a4a' --stroke-width 2 --stroke-style '{"scaling":"uniform","join":"round"}'
liris video render stretch.json uniform.png --frame 4
liris video sample stretch.json --frame 4
liris video set-keep-area stretch.json patch --enabled false
```

At frame 4 the width is about 141.42% and the height is about 70.71%. Both return to ordinary interpolation when you turn the option off. The layer keeps its original keys. When both axes have multiple keys, their magnitudes interpolate geometrically after easing, so the area can change if their products or timings differ. Scale changes to or through zero use ordinary interpolation. At exactly zero the layer disappears. Here the uniform stroke stays two pixels wide as long as the area stays constant.

### Turn audio levels into animation keys

Select an unlocked visual layer in a Video project with audio. Open **Audio to keyframes** in the timeline inspector, choose a channel and review the values. Choose **Bake keys** to apply them as editable keys. Undo reverses the whole change.

```sh
liris video new pulse.json --width 220 --height 144
liris video set-timeline pulse.json --fps 24 --frames 12
liris draw create pulse.json ellipse light --x 62 --y 24 --width 96 --height 96 --fill '#f7ac35'
liris audio place pulse.json music source.wav --start 0
liris video preview-audio-keys pulse.json '{"target":"light","property":"opacity","from":0,"until":12,"channel":"both","silence":0.15,"full":1}' --if-revision 3
liris video bake-audio-keys pulse.json '{"target":"light","property":"opacity","from":0,"until":12,"channel":"both","silence":0.15,"full":1}' --if-revision 3
liris video sample pulse.json --frame 3
```

The preview reports mean absolute levels in percent for the mixed left and right channels and their average. `silence` and `full` map zero and full scale to property values. Choose `x`, `y`, `opacity` or `rotation`. The interval starts at `from` and ends just before `until`, with at most 1,024 frames.

If the preview lists keys that would be replaced, review them before adding `--replace` to the bake command. Other properties stay intact. Interpolation outside this interval can change. Saved keys remain independent of later changes to the audio.

### Drive several properties from an audio level

In **Video → Audio level controls**, preview and save a set of levels. Link properties to its left, right or combined channel. Editing one sample changes all properties linked to that channel at that frame. The other two channels keep their own samples.

```sh
liris video new meter.json --width 220 --height 144
liris video set-timeline meter.json --fps 24 --frames 12
liris draw create meter.json ellipse glow --x 36 --y 40 --width 64 --height 64 --fill '#f05c39'
liris draw create meter.json ellipse echo --x 120 --y 40 --width 64 --height 64 --fill '#138579'
liris audio place meter.json sound source.wav --start 0
liris video preview-level-control meter.json '{"id":"song","name":"Song","from":0,"until":12}' --if-revision 4
liris video edit-level-controls meter.json '{"action":"capture","id":"song","name":"Song","from":0,"until":12}' --if-revision 4
liris video edit-level-controls meter.json '{"action":"link","layer":"glow","property":"opacity","link":{"control":"song","channel":"both","silence":0,"full":1}}' --if-revision 5
liris video edit-level-controls meter.json '{"action":"link","layer":"echo","property":"opacity","link":{"control":"song","channel":"both","silence":0,"full":1}}' --if-revision 6
liris video edit-level-controls meter.json '{"action":"sample","id":"song","frame":3,"channel":"both","value":37}' --if-revision 7
liris video read-level-controls meter.json --if-revision 8
liris video sample meter.json --frame 3
liris video edit-level-controls meter.json '{"action":"unlink","layer":"glow","property":"opacity"}' --if-revision 8
```

Both layers reach 37% opacity at frame 3. Each link maps levels from 0 through 100 to the chosen `silence` and `full` values. Supported properties are `x`, `y` and `opacity`. Any existing formula receives that mapped value as its input. Removing a link restores the previous property input, including its keyframes.

The capture runs from `from` up to but excluding `until`. Outside that range, links hold the nearest end sample. Captures stay at their original frame numbers across later audio or timing edits. A set can hold up to 1,024 frames. Each project can hold 16 sets and up to 8,192 rows in total. Unlink every property before removing a set. Use a native project or render frames to retain the effect.

### Insert or remove frames in a Draw scene

In **Draw → Scenes**, select a scene and open **Insert or remove frames**. Enter a zero-based local frame and count. Insert adds time **after** that frame. Remove cuts the half-open interval **from** that frame. Preview the shifted keys, visibility cuts, scene duration and downstream cut positions before applying. The preview renders a frame from the proposed result.

```text
liris draw preview-scene-frame-time drawing.json opening insert --frame 4 --count 3 --if-revision 7 --sample 5
liris draw edit-scene-frame-time drawing.json opening insert --frame 4 --count 3 --if-revision 7 --plan "$PLAN"
```

Set `PLAN` to the preview’s `plan` field and repeat the same edit at the same revision. Choose `remove` to shorten the beat. The edit extends a hold or changes the speed of a tween crossing the edited interval. To protect authored work, a removal that intersects a key or erases a full visibility span is refused. Edit that key or span explicitly before retrying.

Later scenes move together and preserve their local artwork and animation. Independent project tracks keep their saved clock. The selected scene must stay within 1–10,000 frames. Locked timing, timed motion paths and independent layer clocks are outside this operation. Undo restores the previous scene sequence in one step.

### Stretch the animation inside a Draw scene

Open **Scenes**, change the scene frame count and select **Stretch local keys and visibility cuts**. Preview the mapped keys, the new cut and the scene at a proposed local frame. Save the reviewed change in one Undo step. Ordinary scene resize keeps the saved key frames.

```text
liris draw preview-scene-stretch signal.json dial --frames 13 --if-revision 5 > stretch.json
edit=$(python3 -c 'import json; r=json.load(open("stretch.json")); print(json.dumps(dict(action="resize",id=r["id"],frames=13,scale_keys=True,plan=r["plan"])))')
liris draw edit-draw-scene signal.json "$edit" --if-revision 5
```

Frame zero and the last scene frame anchor the key map. Visibility cuts use the scene’s start and exclusive end. Whole-frame rounding moves exact halves toward the end. If keys would collide or a visibility cut would collapse, choose a duration that keeps them distinct. Stretch preserves key values and easing. Independent nested playback, image sequences and motion paths with their own timing require the ordinary resize.

### Control timing between keyframes

In Studio, select the layer in Video, move to the first key or a frame between the two keys and open **Easing**. Choose a channel and check the frame range above the curve. Choose a preset or enter two control points for a custom curve. The graph and artwork preview your changes. Select **Apply easing** to use the new timing in playback and exports.

Easing applies from a key to the next key on that same property. For example, you can hold rotation until frame 15 while the position moves smoothly from frame 3. Other properties keep their own timing.

```sh
liris video set-key scene.json badge --frame 3 --x 8 --y 12 --ease ease-in-out
liris video set-key scene.json badge --frame 3 --easing '{"rotation":"hold","opacity":[0.7,0,0.85,1]}'
liris video sample scene.json --frame 6
liris video render scene.json timed.png --format apng
```

Use `--ease` for all values supplied by the same command. Use `--easing` instead for a map of specific channels. A map can also update an existing key without resending its value. Use the same `easing` object in a `set_key` batch edit. Omitting a curve preserves its current setting. Setting `linear` clears it. Removing a key removes its outgoing curve.

Choose `linear` for constant speed, `hold` to keep the first value until the next key, `ease-in` for a slow start, `ease-out` for a slow finish or `ease-in-out` for both. `back-out` goes past the next value and comes back, `back-in` first moves away, and `back-in-out` does both. `spring` swings around the next value until it is still, and `bounce-out` bounces on it. A custom cubic Bézier curve takes four numbers `[x1,y1,x2,y2]`. The X values are elapsed time, from 0 to 1. The Y values are progress toward the next value, from −1 to 2. Below 0 and above 1 the value goes past its keys. Opacity stays from 0 to 1, and a scale that ends at 0 stops there. Shape tweens and motion paths need progress from 0 to 1.

### Paste selected Video animation keys

Select a Video layer and open **Layer keyframes → Paste keys**. Choose the source and destination, select exact scalar keys by frame and property, and enter the destination frame for the earliest selected key. Preview lists each add, replacement, or unchanged key, including saved values and outgoing easing. Allow replacement explicitly if a destination property already has a different key on the same frame.

```text
liris video preview-paste-keys motion.json lead echo --at 14 --keys '[{"frame":2,"property":"x"},{"frame":5,"property":"x"},{"frame":6,"property":"opacity"}]' --if-revision 4
liris video paste-keys motion.json lead echo --at 14 --keys '[{"frame":2,"property":"x"},{"frame":5,"property":"x"},{"frame":6,"property":"opacity"}]' --if-revision 4
```

All selected properties share one relative time origin. Other keys keep their authored values. A new key can change interpolation between surrounding keys. Add `--replace true` to allow the reviewed replacements. Pasting to a later part of the source layer repeats the selected motion with one Undo. Copied values remain on the same scalar properties. Choose ordinary top-level layers, an unlocked destination and frames inside its visible span. This operation has no clipboard state. Shape, controller and expression edits, motion-path position keys and Keep area scale keys require their own tools.

### Reverse selected animation keys

In **Video → Key Inspector → Reverse keys**, choose which saved keys to reverse. Narrow the displayed frame interval when a layer has many keys. Select at least two adjacent saved keys on each property, then preview the old and new frames and their outgoing easing. Apply once to save one undoable edit.

Each property reverses within its own first and last selected frames. Other properties keep their keys, even on frames used by the reversal. Continuous easing follows the reversed segment, including position knots and Bézier handles. The easing outside the selected interval stays in place.

```text
liris video preview-reverse-keys motion.json beacon --keys '[{"frame":2,"property":"x"},{"frame":5,"property":"x"},{"frame":11,"property":"x"}]' --if-revision 4
liris video reverse-keys motion.json beacon --keys '[{"frame":2,"property":"x"},{"frame":5,"property":"x"},{"frame":11,"property":"x"}]' --if-revision 4
```

The edit supports up to 512 saved position, opacity, rotation, scale or anchor selections on one editable top-level layer. Same-property keys within the selected interval must all be included. Interior holds, shape keys, overlapping motion paths, expressions and controller-driven keys require a different edit. If the saved revision changes, review and preview the latest keys before applying.

### Set position velocity

In **Video → Easing → Position velocity**, choose Horizontal or Vertical position and place the playhead inside the segment you want to edit. In Draw, **Edit position easing** opens the same inspector. Enter signed speed in pixels per second and influence as a percentage of the interval. Preview the motion, then apply the change. Undo restores the previous outgoing curve.

```text
liris video preview-position-velocity cut.json '{"id":"badge","property":"x","from":2,"to":10,"outgoing":{"speed":115,"influence":61},"incoming":{"speed":-112,"influence":42}}' --if-revision 3
liris video apply-position-velocity cut.json '{"id":"badge","property":"x","from":2,"to":10,"outgoing":{"speed":115,"influence":61},"incoming":{"speed":-112,"influence":42}}' --if-revision 3
```

The same commands are available in Draw. The frame numbers select existing adjacent keys on one axis. Omit the destination frame field to choose the next key on that axis. Positive speed increases the coordinate. Negative speed decreases it. The saved frame clock determines elapsed seconds. Applying replaces the outgoing easing for this channel, including a Hold. Key positions, adjacent intervals and the other axis keep their existing values.

Use influence from 0.1% to 100% and a speed magnitude of at most 1,000,000 px/s. The proposed curve must fit the existing bounded progression and layer coordinate limits. An interval with equal positions, an overlapping motion path, depth, a controller link, or expressions requires a different segment or control.

### Find and replace artwork text

In Draw or Canvas, open **Projects → Find artwork text**. Enter a literal query, with line breaks if needed. **Match case** and **Whole words** narrow the results. Use **Previous** or **Next** to inspect the matched text in its layer. **Review this match** or **Review all matches** shows the full text of each changed layer. Apply the review to save the replacements as one Undo step.

```text
liris draw find-artwork-text card.json orchard --whole-word
liris draw preview-artwork-replace card.json orchard grove --whole-word --occurrence 2 --if-revision 4
liris draw replace-artwork-text card.json orchard grove --whole-word --occurrence 2 --plan PLAN --if-revision 4
```

Use the saved revision and plan from your own preview. Omit the occurrence to review all matches. An empty replacement deletes the matched characters. Find searches ordinary editable text layers and reports skipped protected type. It leaves layer names, publication stories, linked component type, text on paths, outlines and image text outside the search.

### Place a blend along a path

In **Draw → Projects → Object blend**, choose an existing rectangle or ellipse blend, then choose **Replace spine** from **Blend edit**. Select one standalone open path. Preview the proposed distribution and apply the edit. The path is consumed. Shape centers follow approximate equal arc length between the curve endpoints while color and size follow the saved keys. Shapes keep their orientation on the page.

```text
liris draw preview-object-blend-spine drawing.json blend replace sweep --if-revision 5
liris draw replace-object-blend-spine drawing.json blend sweep --if-revision 5
liris draw preview-object-blend-spine drawing.json blend reverse --if-revision 6
liris draw reverse-object-blend-spine drawing.json blend --if-revision 6
```

Use **Reverse spine** to swap endpoint destinations while retaining the key IDs and their appearances. **Clear spine** keeps the current key positions and returns to a straight blend. Undo restores the previous blend and, after replacement, the consumed path. Expand keeps the positions and appearance of the preview.

Use a single open contour with at most 64 M/L/Q/C commands and 4 KiB of normalized geometry. The path can be transformed and the blend group must be untransformed when attaching a new spine. Clear the spine before moving or resizing the endpoints independently. Closed paths, multiple contours, path-shape endpoints and tangent rotation are outside this workflow.

### Blend two editable shapes

In Draw, choose **Projects → Object blend**. Choose two adjacent, ungrouped shapes with solid fills and set 1–32 intermediate steps. Use two rectangles, two ellipses, or two paths with matching commands and fill rule. Preview the result before applying. The two endpoints remain editable. The intervening steps follow supported position, size, shape and fill changes.

```text
liris draw preview-object-blend artwork.json blend left right --steps 3 --if-revision 2
liris draw make-object-blend artwork.json blend left right --steps 3 --if-revision 2
liris draw set-object-blend artwork.json blend --steps 5 --if-revision 3
```

Use **Release originals** to drop the intermediates and keep the endpoints. Use **Expand to editable art** to keep the whole blend as ordinary editable artwork. The native project retains the live blend. SVG, PNG and vector PDF use its current rendering. This workflow uses straight, evenly spaced, solid-filled shapes without strokes.

### Tween between shapes

In Video, select a solid vector layer, choose a frame and open **Shape tween**. Save the first shape key, move to a later frame and save a different shape, size or fill. Scrub to compare intermediate poses. **Use original shape** starts from Draw's base artwork. **Use sampled shape** captures the current interpolated pose. To change a transition, use **Tween easing** on its starting key. An unsaved draft previews while paused. Playback and exports use the saved keys.

This nine-frame example changes an orange rectangle to a blue ellipse. The center frame has a curved outline and a fill of `#84787d`.

```sh
liris draw new morph.json --width 160 --height 112
liris draw create morph.json rectangle badge --x 12 --y 16 --width 40 --height 32 --fill '#ed6a2c'
liris video set-timeline morph.json --frames 9 --fps 12
liris draw set-key morph.json badge --frame 0 --x 12 --y 16 --shape '{"kind":"rectangle","width":40,"height":32,"fill":"#ed6a2c"}'
liris video set-key morph.json badge --frame 8 --x 76 --y 48 --shape '{"kind":"ellipse","width":64,"height":40,"fill":"#1b86ce"}'
liris video sample morph.json --frame 4
liris video render morph.json tween.png --format apng
liris draw add-hint morph.json badge --frame 0 --start '[20,0]' --end '[64,20]'
liris video move-hint morph.json badge --frame 0 --hint a --side end --x 32 --y 40
liris draw inspect morph.json
liris video render morph.json guided.png --frame 4
liris draw remove-hint morph.json badge --frame 0 --hint a
liris video set-key morph.json badge --frame 0 --easing '{"shape":"hold"}'
liris draw remove-key morph.json badge --frame 8 --property shape
```

A shape key sets `kind`, positive `width` and `height`, and a six-digit solid `fill`. Position, opacity, stroke and transforms remain independent. The default motion pivot follows the sampled size. Before the first shape key and after the last, the nearest shape holds. Removing the shape channel keeps other values on that frame.

For `"kind":"path"`, include `"d":"M32 0 L64 20 L32 40 L0 20 Z"` or another closed path in local pixels. Use absolute M, L, Q, C and Z commands. Each path can have up to 16 closed contours, 128 segments in total and 16 KiB of path data. Supply coordinates at the desired size in CLI and batch edits. Studio scales the coordinates when you resize a path in the shape inspector. Mixed outlines use cubic curves. The engine pairs their starting points and subdivides curves to match the segment counts. Inspect `shape_segments` for the derived pairs. A complex outline can fold during a transition.

Start each contour with M and close it with Z. For holes, reverse the direction of the inner contour and use the nonzero fill rule. Liris pairs contours from largest to smallest by enclosed area, using their order in the path to break ties. Unpaired contours grow from a point or shrink away. This example animates a hole opening inside a rectangle.

```sh
liris draw new opening.json --width 160 --height 112
liris draw create opening.json rectangle tile --x 20 --y 20 --width 100 --height 70 --fill '#4055cc'
liris video set-timeline opening.json --frames 9 --fps 12
liris draw set-key opening.json tile --frame 0 --shape '{"kind":"rectangle","width":100,"height":70,"fill":"#4055cc"}'
liris draw set-key opening.json tile --frame 8 --shape '{"kind":"path","width":100,"height":70,"fill":"#4055cc","d":"M0 0 L100 0 L100 70 L0 70 Z M20 10 L20 55 L80 55 L80 10 Z"}'
liris video render opening.json opening-animation.png --format apng
liris video render opening.json opening-lottie.json --format lottie --lottie-mode frames
```

Raster layers, gradients and editable text cannot receive shape keys. A clip with no base fill stays unpainted. Set its fill explicitly in Draw to show the keyed colors behind its contents. Single-contour shapes support shape hints and editable Lottie export. For compound shape keys, use **Rendered frames** or `--lottie-mode frames`.

### Guide a tween with shape hints

Select a layer with at least two shape keys. In Draw choose **Edit shape hints in Video**, or open **Shape hints** in Video. Pick a span and choose **Add hint**. Click near each outline to match the two points, or choose a side, enter local X and Y and choose **Place point**. Scrub between the two frames to see the effect. A hold keeps the original shape until the next key.

Use the starting key's frame for all four hint commands. Both coordinate pairs on `add-hint` are optional. Liris snaps each point to its outline in the shape's own pixels, before position or transforms. A pair becomes active once both points are placed. Inspect `layers[].keyframes[].hints` for the saved positions. The first entry is `a`, the next `b`, up to `z`. Removing a hint changes the letters of later hints. Read the current revision before editing them.

Use distinct points in matching order around both contours. Liris accounts for reversed path direction and rejects conflicting placements. It matches the portions between points by approximate distance along each curve. The original key poses stay intact. Before changing an endpoint's geometry, deleting a shape key or inserting another one inside a guided span, remove its hints with `clear-hints PROJECT ID --frame N`. You can still edit the fill, easing or position. Across the document, the number of hints multiplied by the combined segment count of each pair of outlines, summed over all spans, cannot exceed 32,768. Each outline counts for at least eight segments.

### Tint the lower layers for a frame range

In Video, place a tint adjustment above the layers you want to grade. Set the first frame, the exclusive end frame, shadow and highlight colors, and amount. Upper layers keep their own paint and the composite retains its transparency.

```text
liris video add-adjustment-layer film.json grade --start 12 --end 48 --black '#201936' --white '#f5c68b' --amount 0.8 --if-revision 3
liris video set-adjustment-layer film.json grade --amount 0.55 --if-revision 4
```

Keep the adjustment at the top level. Preview the range and export the composited frames.

### Move a layer along a path

With a timeline and a layer selected, choose **Edit motion path in Video** from Draw or open **Motion path** in Video. Pick a frame range and choose **Line preset** or **Arc preset**. Drag numbered anchors or curve handles in the preview. For exact coordinates, choose a point or focus it and press Enter, then edit X and Y. Select an interior anchor and use **Set pin** to reach it at a specific frame. Choose **Save path** and scrub the timeline. Use **Clear path** to restore the original X and Y keys.

```sh
liris draw new flight.json --width 160 --height 112
liris draw create flight.json rectangle wing --x 8 --y 72 --width 24 --height 12 --fill '#f98528'
liris video set-timeline flight.json --frames 9 --fps 12
liris draw set-motion-path flight.json wing --from 0 --to 8 --d 'M20 78 Q58 -40 138 70' --orient true
liris video sample flight.json --frame 4
liris video set-motion-path flight.json wing --from 0 --to 8 --d 'M20 78 L60 78 L120 18' --pins '[{"anchor":1,"frame":6}]' --ease ease-in-out
liris draw render flight.json flight.png --format apng
liris video clear-motion-path flight.json wing --from 0
```

The pivot follows the path before the layer's base transform. It defaults to the center of the sampled shape. The path takes precedence over X and Y within the inclusive range. Setting a path with the same first frame replaces the previous path. Different paths on one layer cannot share frames. Clearing a path leaves the underlying keys alone.

Use one continuous contour with absolute M, L, Q and C commands and an optional final Z. Motion follows approximate distance along the curve. **Turn with the path** adds the change in tangent angle to the layer's rotation. At corners the incoming direction applies. The first interior anchor is 1. Pin anchors and frame numbers must both increase. Easing applies between successive pins and endpoints. Inspect `motion_paths` on the layer for the pivot X, pivot Y and added angle in degrees at every frame. Stored pin offsets move with the key.

Each path allows 128 segments and 16 KiB of path data. Each segment needs positive length. A document allows 8,192 motion segments and 65,536 path samples, counting both endpoints of each span.

### Animate along an editable guide

In Draw, select a path and choose **Use as motion guide**. Select the moving layer, choose **Edit motion path in Video** and pick the guide. Moving the guide changes the motion. The guide stays out of exported artwork. In **Symbols**, use **Motion guides** to set up a path inside a reusable symbol.

```sh
liris draw new glide.json --width 160 --height 96
liris video set-timeline glide.json --frames 12 --fps 12
liris draw create glide.json path route --x 0 --y 0 --width 160 --height 96 --d 'M15 58 Q68 2 145 61' --fill none --stroke '#226488'
liris draw create glide.json ellipse glider --x 5 --y 52 --width 20 --height 12 --fill '#ec6632'
liris draw set-guide glide.json route --guide true
liris draw set-motion-path glide.json glider --from 0 --to 11 --guide route --orient true
liris draw move glide.json route --x 0 --y 6
liris draw inspect glide.json glider
liris video detach-motion-guide glide.json glider --from 0
liris draw render glide.json glide.gif --format gif
```

A guide must be a static top-level path. Set one of `--guide` and `--d` when defining the motion. Detaching copies the evaluated route to the moving layer and keeps its timing. Clearing a motion path removes the motion. Detach the followers before turning a guide back into ordinary artwork.

### Trim, move and split artwork

Select a layer in Video and open **Layer timing**. **Start here** and **End here** keep the frame under the playhead. For a precise range, enter its first frame and the first frame to exclude. For example, start 5 and end 9 show frames 5 through 8. The end can equal the timeline length.

```sh
liris video set-span scene.json badge --start 5 --end 9
liris video move-span scene.json badge --start 7
liris video split-layer scene.json badge tail --frame 9
liris video sample scene.json --frame 9
liris video undo scene.json
liris video clear-span scene.json badge
```

Trimming keeps every key. Moving shifts the range and all its keys together, including keys outside the visible range. Both the range and the keys must fit within the timeline. Clearing the range shows the layer throughout the timeline and keeps its current keys.

Split a top-level layer strictly inside its range. The original ends just before the cut. The new layer starts at the cut, sits immediately above the original and becomes selected. Both keep the original animation so a cut between keys preserves interpolation. Untimed views and exports include both layers. A clipping mask outside its range hides the entire clipped group in timed views.

### Compare poses with onion skin

Pause on a frame in Video and choose **Onion skin** or press **Alt+Shift+O**. In Draw, **Onion skin in Video** opens the same artboard and enables the preview. Blue shows earlier poses and green shows later ones. The preview hides during playback. Regular exports leave it out.

Open the arrow beside **Onion skin** to adjust the frame range, opacity and colors. **Outlines** shows the inner edge of the combined silhouette. **Keyframes only** includes neighboring frames where an eligible layer has a key or starts a visible range. Your preview settings stay in this browser.

Drag the brackets above the Video ruler or focus one and use the arrow keys. Press **Escape** to cancel a drag. **±2** and **±5** follow the playhead. Choose **Anchor markers** to hold the range in place while you scrub, then adjust **Start** and **End**. Moving a bracket across the playhead or beyond the 12-frame limit also anchors the range. **All** selects the whole timeline. Turn on **Always show markers** to keep the brackets visible when the preview is off. This browser remembers fixed ranges separately for each project.

Use the onion button beside a layer to include or exclude it. Alt-click the button or choose **Solo selected layer** to isolate a layer. Repeat to restore all unlocked layers. Hidden and locked artwork stays out of the ghosts. Lock a background to keep it visible at the current frame without tinting the whole scene. Layer choices are saved in the project and support undo.

```sh
liris draw onion scene.json poses.png --frame 9
liris draw onion scene.json anchored.png --frame 9 --from 2 --to 7
liris video onion scene.json all-poses.png --frame 9 --all true
liris video onion scene.json pose-outlines.png --frame 9 --before 5 --after 1 --outlines true --overlay-only true
liris draw set-onion scene.json badge --enabled false
liris draw set-onion scene.json badge --enabled true
```

Both commands work in Draw and Video. Use `-` as the destination for raw PNG bytes. A file destination must be new. The preview includes the current frame by default. Use `--overlay-only true` for a transparent overlay. Choose 0 to 12 frames on each side, with at least one side above zero. Defaults are two per side at 0.35 opacity, divided by distance. Use `--fade false` for uniform opacity, `--tint false` for the original colors or `--before-color` and `--after-color` with quoted `#RRGGBB` values. Other options include `--keys-only true`, `--board ID` and `--scale N`.

For a fixed range, supply both `--from` and `--to` as zero-based, inclusive frame numbers. Use `--all true` for the entire timeline. Choose one range mode per request. The playhead can be outside the range and never appears as a ghost. Distance for fading and tint direction always use the playhead position. Fixed ranges and **All** can span up to 600 frames, subject to rendering limits. For a large timeline, narrow the range or use relative counts.

Omit `--enabled` to toggle a layer or use `--solo` to isolate or restore. In an edit batch use `{"op":"set_onion","id":"badge","enabled":false}` or `{"op":"set_onion","id":"badge","solo":true}`.

### Add a timed title and captions

In Video, choose **Add title** for a text layer that appears during part of a shot. Use **Captions** to create a track, import SRT or WebVTT, split a cue or save a subtitle file. Choose **Preview captions** to see a track on the stage.

```sh
liris video new pier.json --width 480 --height 270
liris video set-timeline pier.json --fps 24 --frames 48
liris draw create pier.json rectangle sea --x 0 --y 0 --width 480 --height 270 --fill '#17394f'
liris video add-title pier.json opening 'North pier' --start 0 --end 24 --x 24 --y 55 --size 34 --fill '#fbdb89'
liris video add-caption-track pier.json english --name English --language en
liris video add-caption pier.json english first --start 6 --end 36 --text 'A boat approaches.'
liris video read-captions pier.json
liris video export-captions pier.json english pier.vtt --format vtt
liris video export-captions pier.json english pier.srt --format srt
liris video render pier.json preview-pier.png --frame 12 --burn-captions english
liris video render pier.json pier.mov --format mov --audio none --burn-captions english
```

The frame at 12 contains both lines. The title disappears at frame 24 and the cue disappears at frame 36. Caption ranges include the start frame and exclude the end frame. Tracks store Unicode text and language. Keep the sidecar file to let viewers turn captions off, or pass `--burn-captions` to include a specific enabled track in the pixels. A timed title is part of the picture either way.

### Move and trim caption cues by frames

In **Video → Captions → Relative timing**, select one or more cues on a track. Choose **Move cues**, **Trim starts**, or **Trim ends**, and enter a signed frame change. Preview to see the requested change, the applied change and each resulting range. Apply when the preview matches your intent. **Undo timing edit** restores the preceding cue ranges.

Moves keep cue durations and spacing. Trims change the chosen edge and keep each cue at least one frame long. All selected cues share the same applied change. It stops at the tightest limit from another cue, frame zero or the timeline end. A request that cannot move leaves history unchanged.

```text
liris video preview-caption-gesture edit.json en --cues intro,reply --action move --frames -12 --if-revision 5
liris video apply-caption-gesture edit.json en --cues intro,reply --action move --frames -12 --if-revision 5
liris video preview-caption-gesture edit.json en --cues reply --action trim-end --frames 8 --if-revision 6
```

Use the current revision and stable cue IDs. Starts are inclusive and ends exclusive. Locked tracks reject relative edits. Use the cue form or the set-caption command for exact timing edits, where invalid intervals raise an error.

### Merge or repeat a caption

Open **Captions** in Video and choose a saved cue. **Merge with next** joins it to the following cue on the same track, keeping the first ID and joining the text with a line break. The merged cue also covers any gap between the two. Use **Duplicate cue** to choose a free start frame for a copy with the same text and duration.

```text
liris video merge-caption-with-next cut.json english opening --if-revision 3
liris video duplicate-caption cut.json english opening repeat --start 84 --if-revision 4
```

Copies must fit inside the timeline without overlapping another cue on the track. Track style remains in the project when you download SRT or WebVTT. Both edits can be undone.

### Combine layer mask shapes in Video

Select a top-level picture layer and open **Motion effects → Layer mask stack**. Add rectangles or ellipses using pixel bounds relative to the layer’s top left. Review the transparent frame before applying. Shapes follow the picture’s transform. The stack intersects the existing keyed rectangle and track matte.

```text
liris video preview-layer-masks sequence.json badge '[{"id":"window","shape":"rectangle","mode":"add","x":0,"y":0,"width":40,"height":30},{"id":"hole","shape":"ellipse","mode":"subtract","x":12,"y":4,"width":18,"height":20}]' --frame 6 --if-revision 4 > proof.png
liris video set-layer-masks sequence.json badge '[{"id":"window","shape":"rectangle","mode":"add","x":0,"y":0,"width":40,"height":30},{"id":"hole","shape":"ellipse","mode":"subtract","x":12,"y":4,"width":18,"height":20}]' --if-revision 4
```

Shapes are applied from top to bottom. A leading Add starts transparent. A leading Subtract starts with the whole picture. Set an empty array to clear the shape stack. The shapes are static and have no feather control. Render finished frames or a movie when sharing an active mask stack.

### Animate a mask, matte, camera and light

In Video, open **Motion effects**. Choose a layer mask, track matte, layer depth, stage camera or ambient light. Select the frame before saving a key. Scrub to check the result. The camera and light affect only picture layers with depth keys. Move closer by increasing the camera zoom or decreasing the layer depth.

```sh
liris video new studio-rig.json --width 120 --height 80
liris video set-timeline studio-rig.json --fps 12 --frames 18
liris draw create studio-rig.json rectangle card --x 18 --y 12 --width 84 --height 56 --fill '#ce7140'
liris draw create studio-rig.json ellipse gate --x 23 --y 5 --width 50 --height 70 --fill '#aaaaaa'
liris video set-mask-key studio-rig.json card 0 --x 4 --y 4 --width 46 --height 46 --opacity 1
liris video set-mask-key studio-rig.json card 12 --x 30 --y 4 --width 46 --height 46 --opacity 0.4
liris video set-matte studio-rig.json card gate --mode alpha
liris video set-depth-key studio-rig.json card 0 --z 0
liris video set-camera-key studio-rig.json 0 --x 60 --y 40 --zoom 80 --distance 80
liris video set-camera-key studio-rig.json 12 --x 72 --y 40 --zoom 120 --distance 80
liris video set-light-key studio-rig.json 0 --intensity 100 --color '#ffffff'
liris video set-light-key studio-rig.json 12 --intensity 40 --color '#ffcc99'
liris video read-motion studio-rig.json --frame 6
liris video render studio-rig.json mid-rig.png --frame 6
liris video render studio-rig.json full-rig.png --format apng
```

Mask coordinates are relative to the layer. A track matte uses a second picture layer’s alpha or luminance and can invert that value. Choose a different layer without its own matte. Each effect also works on a group, a symbol or a composition, at any depth, and treats it as one picture. Clip masks and multicamera layers have no effects of their own. Key interpolation supports linear changes and holds. The camera is front-facing and the light is uniform. Use `read-motion` to inspect the stored settings and the values evaluated for a single frame.

### Animate a formula and save a render job

Open **Video → Expressions and renders** with a timeline. Choose a layer and set a formula for X, Y, opacity or blur. Set a blur radius before attaching a formula to it. Use `value` for the underlying property, `frame` for the frame number and `time` for seconds. Opacity runs from zero to one. A blur or a formula also works on a group or a composition as one picture. Formulas use arithmetic, `pi`, `sin`, `cos`, `abs`, `min`, `max` and `clamp`.

```sh
liris video new blink.json --width 128 --height 72
liris video set-timeline blink.json --frames 12 --fps 12
liris draw create blink.json ellipse lamp --x 56 --y 28 --width 16 --height 16 --fill '#f38052'
liris video set-blur blink.json lamp 2
liris video set-expression blink.json lamp opacity '0.6 + 0.4*sin(2*pi*time)'
liris video set-expression blink.json lamp blur 'value + time'
liris video read-expressions blink.json 3
liris video render blink.json blink.png --frame 3 --format png
liris video queue-render blink.json apng 0 11 --if-revision 5
liris video list-renders blink.json
```

**Capture revision** saves a snapshot beside the project. Later edits leave that snapshot unchanged. Choose a PNG frame or an inclusive APNG range of up to 96 frames. Start the job with **Run**, or pass the returned ID to `liris video run-render blink.json JOB`. Use `liris video export-render blink.json JOB result.png` to save a finished render. Use `cancel-render` to stop queued or running work and `remove-render` to discard a finished job and its local copies.

### Export an animation

Choose **Export video** in Video or the arrow beside **Export SVG** in Draw to download a still PNG or JPEG, animated PNG (APNG), GIF or WebP. For animation, choose the first and last frames, scale, background and play count. A play count of zero repeats forever. Each export reads one saved project revision.

```sh
liris video render scene.json movie.mp4
liris video render scene.json draft.mp4 --scale 0.5 --step 2
liris video render scene.json shot.png --format contact-sheet --from 0 --to 119
liris video render scene.json frame-9.jpg --frame 9 --quality 95
liris video render scene.json motion.png --format apng
liris draw render scene.json badge.webp --from 6 --to 11 --direction ping-pong --loop 3
liris video render scene.json badge.gif --loop 2 --background '#ffffff'
liris video render scene.json excerpt.png --format apng --from 6 --to 9 --scale 2 --background '#ffffff' --loop 3
liris draw render scene.json sequence --format sequence --from 6 --to 9
```

The .gif, .apng and .webp suffixes select their encoders in Draw and Video, ignoring case. An explicit format must agree with either suffix. Both endpoints are inclusive and zero-based. Omit them for the full timeline. Use `-` as the GIF, APNG or WebP output to write binary data to standard output. For individual PNGs, give the CLI a new directory. Sequence filenames count from one, so frames 6 through 9 produce `frame_00007.png` through `frame_00010.png`. Existing files and directories are protected. An interruption may leave an incomplete sequence.

**Animated WebP** keeps lossless color and transparency. Choose `forward`, `reverse` or `ping-pong` with `--direction`. Ping-pong turns back without repeating the end frames. Durations follow the timeline rounded to millisecond boundaries. Identical frames can share a longer hold. Use `--loop 0` to repeat forever or 1 to 65,535 for a finite number of plays. This encoder works offline without optional movie codecs.

GIF stores one image per frame with a palette of up to 256 colors. A transparent background reserves one palette entry. Pixels below half opacity become transparent and the rest become opaque. Choose a solid background to blend translucent artwork against that color. Use APNG to preserve partial transparency.

GIF delays use hundredths of a second. Liris rounds the accumulated time at each frame boundary. Above 50 fps, GIF keeps every frame and plays at 50 fps, so the animation lasts longer. Use APNG for the original speed. GIF accepts a play count of 0 for continuous playback or 1 through 65,536 for a finite number of plays.

MP4, ProRes and PNG sequence exports have no limit of length when you write to a file. Only the usual limits for one PNG frame apply. Motion JPEG MOV files, and any movie written to standard output or downloaded from Studio, are limited to 32 MiB. A render that takes longer than ten seconds reports its progress as JSON lines on standard error.

Liris draws the frames of movies, sequences and contact sheets on several threads. The default is half of the processor cores. Use `--jobs N` to change it. The result does not depend on it.

To check a draft faster, use a scale below 1, such as `--scale 0.5`. Add `--step N` to draw only each Nth frame of a movie or a sequence. A movie holds each drawn frame, so its length and its sound stay correct. For a look at a whole shot in one picture, use `--format contact-sheet` with a PNG or JPEG file. It shows 12 frames, evenly spread from the first to the last, with the frame number and the time under each. Use `--count` for 1 to 64 frames, and `--columns` or `--scale` for another layout.

GIF, APNG, WebP, sprite sheet and Lottie exports keep all frames in memory. They accept up to 600 frames, 240 million output pixels and 240 million input image pixels across the range. If a range is too long, the error names the last frame that fits. GIF and APNG files are limited to 32 MiB each. Very complex projects can also exceed the 256 MiB budget for intermediate SVG data and blend processing. For movies and sequences this budget applies to each frame. Each additional pixel processed for hue, saturation, color or luminosity counts as one byte toward that budget. Shorten the range or use a smaller artboard if necessary. Keep the project for editing. Photo accepts JPEGs, static PNGs and layered OpenRaster files.

### Export a sprite sheet and frame map

In Draw use the arrow beside **Export SVG** or in Video open **Export video**. With a timeline, choose **Sprite sheet (ZIP)**. Set the frame range and scale. Leave **Columns** blank for automatic layout or set it yourself. **Padding** adds transparent space between cells in output pixels. Check the sheet size before downloading.

```sh
liris draw render scene.json badge-run.png --format sprite-sheet --from 3 --to 9 --columns 3 --padding 2
liris video render scene.json badge-run.zip --format sprite-sheet --from 6 --to 9 --scale 2 --columns 3 --padding 3 --background '#ffffff'
```

The first command creates `badge-run.png` and `badge-run.json` together. Choose a filename stem of up to 128 UTF-8 bytes without path separators, control characters or reserved filename punctuation. Both paths must be free. A process interruption can leave a partial pair. Studio, a ZIP destination and standard output (`-`) provide a single archive with `sheet.png` and `sheet.json`.

The sheet includes a full cell for every frame, including holds. Cells run left to right, then top to bottom. Automatic layout rounds the square root of the frame count up to a whole column. Set 1 to 600 columns, up to the number of frames. Unused cells and gaps stay transparent even with a solid background. The whole sheet must fit 9 million pixels with at most 16,384 pixels per side.

The TexturePacker JSON frame map uses the filename stem with the original one-based frame number. Timeline frame 3 is `badge-run_0004` in the first example. Each entry includes an untrimmed rectangle and a duration in milliseconds. Durations use the same rounding and 50 fps playback limit as GIF. The metadata records the original frame rate.

### Bring an animation into Draw

In **Draw → Projects → Import Animate or SVG animation**, select a file or an XFL folder. Review the scene, frame count, editable channels and omissions. Open it as a new drawing or replace the current drawing in one undoable edit.

```sh
printf '%s\n' '<svg xmlns="http://www.w3.org/2000/svg" width="160" height="80"><rect id="marker" x="8" y="25" width="30" height="30" fill="#cf6127"><animate attributeName="x" values="8;122;8" keyTimes="0;0.5;1" dur="2s" fill="freeze"/></rect></svg>' > marker.svg
liris draw inspect-draw-animation marker.svg --fps 12
liris draw import-draw-animation marker.json marker.svg --fps 12
liris video render marker.json midpoint.png --frame 12 --format png
liris draw new rehearsal.json --width 160 --height 80
liris draw replace-draw-animation rehearsal.json marker.svg --fps 12 --if-revision 0
liris draw undo rehearsal.json
```

Pass a ZIP-based FLA file or XFL project to the same commands. Use `--scene 2` for the second scene. These projects supply their own frame rate. Convert binary FLA files to XFL first. In SVG, supported one-shot opacity, rectangle position and translation animations become editable keys. Review any warnings before adding `--allow-loss true`. A replacement requires the saved revision and replaces the entire document. Keep a separate project for other work.

### Import a composition or Lottie file

In **Video → Projects → Import animation**, choose an AEP, AEPX or Lottie JSON file. Inspect the composition IDs and supported layers before opening a new Video project.

```sh
liris video new signal.json --width 160 --height 80
liris video set-timeline signal.json --frames 12 --fps 12
liris draw create signal.json ellipse light --x 8 --y 24 --width 32 --height 32 --fill '#22a488'
liris video set-key signal.json light --frame 0 --x 8
liris video set-key signal.json light --frame 11 --x 120
liris video render signal.json signal-motion.json --format lottie
liris video read-animation signal-motion.json
liris video import-animation reopened-signal.json signal-motion.json --composition 1
liris video render reopened-signal.json signal.png --format png --frame 11
```

Inspect with `read-animation`, then pass the selected ID to `import-animation`. Add `--allow-loss` only after checking the selected composition's omissions. With standard input, specify `--format aep`, `--format aepx` or `--format lottie`.

AEP and AEPX import supports flat 2D solid layers with static anchor, scale and rotation and whole-frame position and opacity keys. Lottie imports supported flat vector shapes, static parent transforms and embedded PNGs. A PNG remains a raster layer. Linked footage, nested compositions, expressions, masks and effects are outside this importer.

### Export a Lottie animation

In Draw or Video choose **Lottie JSON** in the export settings. **Editable vectors** keeps supported shapes and their motion editable. Choose **Rendered frames** to include raster images, masks or other unsupported artwork as composited PNG frames. Both produce a single self-contained, silent JSON file.

```sh
liris draw render scene.json motion.json --format lottie --from 6 --to 9
liris video render scene.json painted.json --format lottie --lottie-mode frames --scale 2 --background '#ffffff'
```

Use a `.json` destination or `-` for JSON on standard output. Frame numbers are zero-based and inclusive. The exported range starts at time zero, keeps its source frame rate and ends just after the last selected frame. For example, frames 6 through 9 become four frames with an exclusive out point of 4. Set looping in the player.

Vector mode keeps rectangles, ellipses and paths editable, including solid fills, linear gradients and circular radial gradients. It preserves nested groups, group opacity and animated clips made from one unpainted rectangle, ellipse or single-contour path with a nonzero fill rule. Motion includes position, opacity, rotation, scale and pivot. Liris samples animated properties at the original frame rate. Playback between frames can differ from the original curves.

Single-contour shape tweens export as editable paths, including animated clips. When the number of vertices changes, Liris splits curves to give each pose the same number of points. Playback holds at changes of contour direction or starting point that could twist the shape between source frames. Shape animation allows up to 65,536 sampled vertices per layer and 130,000 across artwork. Animated masks share a separate limit of 65,536. Shorten the range or choose **Rendered frames** if the animation exceeds these limits.

Convert editable text to outlines first. Use rendered frames for raster layers, painted or compound clips, even-odd path clips, repeated or reflected gradients, elliptical radial gradients, unsupported transforms and non-normal blending. Liris reports unsupported artwork instead of automatically changing modes.

Rendered frames preserve the visible composite at the chosen scale. Identical images share one embedded PNG. This mode loses shape editability and can produce large files. Both modes use the animation range and pixel limits above, with a 32 MiB JSON limit. For complex artwork, shorten the range or reduce the scale.

### Place a PNG sequence in Video

Add a run of numbered images to an existing timeline as one layer. In Studio choose **Place PNGs**, select the files together and choose where the first frame should appear. The dialog starts at the playhead. The CLI reads PNG files directly inside a directory. Position defaults to the top left and the CLI start frame defaults to zero.

This example uses the four numbered frames exported above. It places them on frames 2 through 5 and cuts before frame 4.

```sh
liris video new edit.json --width 144 --height 96
liris video set-timeline edit.json --fps 12 --frames 12
liris video place-sequence edit.json shot sequence --start 2 --if-revision 1
liris video split-layer edit.json shot closeup --frame 4
liris video move-span edit.json closeup --start 7
liris video sample edit.json --frame 7
```

Use 2 to 1,024 same-size PNGs. Names must share a prefix and finish with consecutive numbers before the PNG extension. Frame numbers can start anywhere. The order is numeric, so `shot9.png` precedes `shot10.png`. The whole run must fit the timeline at one image per frame. The input files together and the unique normalized images each have a 16 MiB limit. The pictures together can have 240 million pixels, for example 260 pictures of 1280 × 720. For a longer film, use `place-recording`. It links the file and has no such limit.

The project embeds its frames, so moving the source directory is safe after placement. Inspect `raster.sequence.frames` for the ordered image IDs and `raster.sequence.start` for the timeline position of the first source image. A trimmed sequence can move far enough left that its source starts before zero. Use `sample` to read the displayed image ID in `raster.frame_asset` at an active frame. The base artwork uses the first image.

Trimming keeps the hidden source frames. Clearing a range restores the available footage within the timeline. A split shares the source and keeps two independent ranges. To edit a single image in Photo, render the frame and import that PNG. Painting directly on a sequence, adjusting its pixels and exporting it as OpenRaster are unsupported.

### Review and split scene cuts

In Video, choose **Detect scene cuts** from the project menu. Select an ordinary forward clip with an embedded MOV or a PNG sequence. Preview the changes and compare neighboring source pictures. Select the cuts to keep. Choose splits, timeline markers or both, then apply in one edit.

```sh
liris video new lighting.json --width 144 --height 96
liris video set-timeline lighting.json --fps 12 --frames 16
liris draw create lighting.json rectangle backdrop --x 0 --y 0 --width 144 --height 96 --fill '#10213b'
liris draw create lighting.json rectangle daylight --x 0 --y 0 --width 144 --height 96 --fill '#ffd197'
liris video set-key lighting.json daylight --frame 0 --x 144
liris video set-key lighting.json daylight --frame 7 --x 144
liris video set-key lighting.json daylight --frame 8 --x 0
liris video render lighting.json lighting-frames --format sequence
liris video new scene-review.json --width 144 --height 96
liris video set-timeline scene-review.json --fps 12 --frames 16
liris video place-sequence scene-review.json take lighting-frames --if-revision 1
liris video preview-scene-detection scene-review.json '{"layer":"take","from":0,"through":15,"sensitivity":50,"min_shot_frames":6}' --if-revision 2
liris video apply-scene-detection scene-review.json '{"options":{"layer":"take","from":0,"through":15,"sensitivity":50,"min_shot_frames":6},"cuts":[8],"output":"split-and-markers"}' --if-revision 2
```

The example switches from night to day at frame 8. The preview reports adjacent asset IDs, cut scores, the frame rate and suggested shot ranges. Both search endpoints are included. Each proposed shot excludes its end frame. Markers record the original source frame in their comments. Splits keep linked sound together with the picture and refuse cuts through linked fades. If another edit changes the revision, preview again before applying.

Use a sensitivity of 0 to 100 and a minimum shot length of 1 to 1,024 frames. At most 128 candidate cuts can be reviewed at once. Choose a shorter interval if necessary.

### Follow a moving point or steady a shot

In Video, choose **Track point**, pick a footage layer and mark a distinct corner on the isolated image. Choose a short frame range. Check the trajectory and scrub the frames before applying it. **Follow** writes horizontal and vertical keys on another layer. **Stabilize** moves the source in the opposite direction.

Use the four PNGs from the animation export above. Track the orange rectangle from its top left.

```sh
liris video new steady-shot.json --width 144 --height 96
liris video set-timeline steady-shot.json --frames 4 --fps 12
liris video place-sequence steady-shot.json shot sequence --if-revision 1
liris video point-track-frame steady-shot.json '{"source":"shot","board":"main","frame":0}' --if-revision 2 > steady-anchor.png
liris video preview-point-track steady-shot.json '{"options":{"source":"shot","board":"main","anchor":0,"point":[9,13],"from":0,"through":3}}' --if-revision 2
liris video apply-point-track steady-shot.json '{"options":{"source":"shot","board":"main","anchor":0,"point":[9,13],"from":0,"through":3},"application":{"mode":"stabilize"}}' --if-revision 2
liris video render steady-shot.json steady.png --frame 3
liris video undo steady-shot.json --if-revision 3
```

The corner moves from (9, 13) to (34, 21). The final key offsets that movement by (−25, −8). The tracker handles translation over up to 120 frames with an 11 × 11 pixel patch. Pick a different point or shorten the range if it disappears or two matches look alike. Incomplete tracks cannot be applied. To protect existing animation, review any key replacements and add boundary keys if the editor requests them.

### Check a longer shot

At 30 frames per second, a 900-frame image sequence lasts 30 seconds. For numbered PNGs in a folder called `beacon`, first make a timeline of that length, then use `liris video place-sequence project.json shot beacon`. Scrub to frame 899 in Studio or render it with `liris video render project.json last.png --frame 899`.

Clip length and decoded pixel count are separate limits. A 640 × 360 shot of 900 frames has 207,360,000 decoded pixels. The same number of frames at 1280 × 720 exceeds the limit of 240 million pixels. A slower speed repeats pictures and does not count them again. The compressed size must also fit. Use smaller source images or split large material into separate projects.

### Join a continuous footage cut

In **Video → Timeline Inspector → Through edits**, choose a cut, review its picture range and any linked sample count, then choose **Join the cut**. The earlier clip ID stays, the later clip is removed, and nothing shifts on the timeline. Undo restores both clips.

```text
liris video find-through-edits program.json --if-revision 7
liris video preview-join-through-edit program.json walk walk-tail --if-revision 7
liris video join-through-edit program.json walk walk-tail --if-revision 7
```

A supported through edit uses two consecutive ordinary footage layers on one track with matching appearance, frame keys and editorial state. Their saved source and timeline windows must touch. If there is linked sound, both sides must match their source, gain, track and sample calibration and have no fade at the cut. Outer fades stay. Retimed clips, external effects and dependent artwork require separate editing. The timeline render and linked mix keep their coverage. Untimed artwork views show one layer after the join. Use **Review latest timeline** and preview again if another editor saves.

### Preview and edit cuts

Use **Slip** to change the source frames inside a shot while keeping its position and duration. **Roll** moves one cut between two shots, giving one shot the frames the other loses. **Slide** moves a shot and its keyframes, trimming its two neighbors to fit. These edits work on unlocked PNG sequence layers. Neighboring shots must share a parent and meet at a cut without a gap or overlap.

This example reuses the four PNGs above for a three-shot timeline. Each shot starts with two visible frames and one spare frame at each end. Previewing a slide by three frames shows that only one frame is available.

```sh
liris video new cuts.json --width 144 --height 96
liris video set-timeline cuts.json --fps 12 --frames 8
liris video place-sequence cuts.json first sequence
liris video place-sequence cuts.json middle sequence --start 2
liris video place-sequence cuts.json last sequence --start 4
liris video apply cuts.json '[{"op":"set_span","id":"first","start":1,"end":3},{"op":"set_span","id":"middle","start":3,"end":5},{"op":"set_span","id":"last","start":5,"end":7}]'
liris video preview-edit cuts.json '{"op":"slide","left":"first","id":"middle","right":"last","frames":3}' --if-revision 5
liris video slide cuts.json first middle last --frames 3 --if-revision 5
liris video undo cuts.json
liris video slip cuts.json middle --frames -1
liris video undo cuts.json
liris video roll cuts.json first middle --frames 1
```

The preview reports the requested and applied offsets, allowed limits, and each affected shot’s old and new ranges. A positive slip selects later source frames. A positive roll or slide moves the cut or shot later. The edit stops at the available footage, the timeline edge or a keyframe limit and keeps at least one frame per shot. Pass the preview revision to the edit to guard against another writer changing the project.

## Edit and mix WAV, BWF, AIFF and FLAC clips

Choose **Audio** in Studio. **Open audio** starts a new project. **Place audio** adds a clip at the playhead in the current project. Select a waveform, adjust its gain or open **Position and trim** to edit its timing. Play the mix, then choose **Export audio** to download it.

For this example use a 48 kHz signed 16-bit PCM file called `source.wav` at least a quarter second long. The first edit moves the clip to 50 ms. The second keeps the interval from 75 ms up to 250 ms. The last command adds the same recording to the animation project above.

```sh
liris audio import sound.json source.wav --id voice
liris audio move-clip sound.json voice --start 2400 --if-revision 0
liris audio trim-clip sound.json voice --start 3600 --end 12000
liris audio set-clip sound.json voice --gain-db -6 --muted false
liris audio inspect sound.json voice
liris audio bounce sound.json mix.wav --start 3600 --end 12000
liris audio place scene.json voice source.wav --start 0
```

Positions count sample frames from zero, including the start and excluding the end. Trimming preserves the source. Use `--locked true` with `set-clip` to protect a clip and `--locked false` alone to unlock it. Gain ranges from −144 to +36 dB. The stereo mix centers mono clips at −3 dB per channel. Bounce defaults to the start of the project through the end of the longest clip or pattern arrangement, including silence. Use `-` for WAV, BWF, AIFF or FLAC input on standard input or bounce output on standard output. GIFs and animated PNGs are silent.

Use mono or stereo WAV, BWF, AIFF or FLAC files up to 1 GiB, all at the same rate of 44.1 or 48 kHz. You can mix signed 16-bit PCM, signed 24-bit PCM and 32-bit IEEE float clips. Float samples must be finite. Extensible WAV input requires matching valid and container bit counts and a standard mono or stereo channel mask or an unspecified mask.

A project accepts up to 128 clips. Up to 4 MiB of sound stays inside the project file. Larger sounds are WAV files in a folder next to it: `song.json` has the folder `song.json.liris-media`. Move or copy the two together. Liris removes a sound from the folder when no clip and no Undo step uses it. The last clip or bounce must end by sample frame 86,400,000, which is 30 minutes at 48 kHz.

Liris detects the file format from its contents. It reads PCM from AIFF and accepts AIFF-C with a version chunk and these encodings. Use `NONE` for big-endian PCM, `sowt` for little-endian PCM, or `fl32` and `FL32` for float. Liris embeds the original sample values as WAV. Broadcast Wave metadata stays on the clip.

Use native FLAC for lossless 16-bit or 24-bit integer audio. Liris checks frame integrity and the audio checksum when present. The decoded WAV asset must fit within 1 GiB. Ogg FLAC, cover art and tags are outside this import workflow. A mono 24-bit WAV may omit the final padding byte if its declared size and all samples are intact.

### Place a clip on a track

`place` puts a sound at a sample, and one command can give the clip its track, part, level and fades. The answer names the track.

```sh
liris audio new beat.json
liris audio place beat.json low kick.wav --start 0 --track drums
liris audio place beat.json low-2 kick.wav --start 24000 --track drums --to 9600 --gain-db -3 --fade-out 480
liris audio set-mix-track beat.json audio:drums --gain-db -6
```

The first `place` answers `{"action":"place","clip":"low","length":12000,"revision":1,"start":0,"track":"drums"}`. If the track does not exist, `place` creates it. Two clips cannot overlap on one track. `--from` and `--to` choose the part of the file, in its sample frames.

Without `--track`, each clip gets a new track: `audio-1`, `audio-2` and so on. An earlier edit of the mixer does not change this. In a project with a video timeline, the clip goes to the first track that is free at its time. In a batch, `place_clip` takes the same settings as `track`, `from`, `to`, `gain_db`, `fade_in`, `fade_out` and `muted`, and the answer lists the new clips in `clips`.

### Record a take

In **Audio**, use **Record** to capture a microphone or MIDI input at the playhead. **Start recording** asks for device access. Stop to preview the take, save a separate WAV or MIDI event log, keep it as a single edit or discard it. The first press of **Review latest** after a concurrent save lets you check the new revision. **Keep take** saves to that revision.

The CLI accepts raw little-endian PCM or timestamped MIDI events from a file or standard input. This example adds eight sample frames of stereo PCM followed by two notes. It requires no devices.

```sh
liris audio new takes.json
printf '\000\020\000\360\000\040\000\340\000\100\000\300\000\000\000\000\000\360\000\020\000\340\000\040\000\300\000\100\000\000\000\000' | liris audio record-pcm takes.json count - --start 0 --sample-rate 48000 --channels 2 --format s16le --frames 8
printf '%s\n' '{"type":"message","frame":0,"data":[144,60,100]}' '{"type":"message","frame":12000,"data":[128,60,0]}' '{"type":"message","frame":24000,"data":[144,64,100]}' '{"type":"stop","frame":36000}' | liris audio record-midi takes.json phrase - --start 24000 --track 2 --if-revision 1
liris audio split-placement takes.json phrase answer --at 192
liris audio set-placement takes.json answer --start 288
liris audio bounce takes.json take-mix.wav
```

Use project sample frames for the take start and relative project sample frames for MIDI timestamps. Each line contains one channel message. A stop record closes held notes, and `{"type":"cancel"}` discards a take. The CLI numbers Beats tracks from 0 through 15 and edits placements in ticks at 96 ticks per quarter note. The example runs at 48 kHz and 120 BPM. It splits the placement at the absolute tick corresponding to one second.

PCM accepts mono or stereo `s16le`, `s24le` or `f32le` samples. Without `--frames` the capture ends at EOF. Use `--timeout` to set a wall-clock limit of 1 to 120 seconds. Each take can contain up to 30 seconds of audio or MIDI, with a further limit of 16 bars for MIDI. If a completed standard input take conflicts with another save, the CLI tries to retain it in a new recovery directory beside the project and prints a replay command. Review the edit before replaying and remove the private files when finished.

### Monitor a microphone during recording

Start a microphone take in **Audio → Record** to see live input peaks. With headphones connected, explicitly choose **Monitor input** to hear the dry microphone. The monitor starts off. Its gain defaults to −24 dB and is capped at −12 dB. Choose **Mute monitor** to disconnect it immediately. Stop, closing the dialog, capture interruption or leaving the workspace clears consent. The saved dry take keeps its original samples.

The CLI form uses standard input and output with no device or project. Give it interleaved s16, s24 or float32 little-endian PCM, the sample rate, channel count and explicit gain. Standard error carries one JSON object per meter window.

```text
liris audio monitor-pcm --sample-rate 48000 --channels 2 --format f32le --gain-db -24 --frames 24000 < input.pcm > monitored.pcm 2> peaks.ndjson
```

The meter reports input peaks and post-gain peaks separately. The stream stops at EOF or the configured frame limit, up to 30 seconds. This monitor path applies gain directly and does not load effects.

### Listen through a built-in low-pass while recording

Start a microphone take with monitoring off. In **Microphone monitor**, choose **Low-pass**, set a cutoff from 500 to 12,000 Hz and select **Monitor input**. Use headphones to reduce feedback through the microphone. The low-pass option works at 44.1 or 48 kHz and affects only what you hear. Saving or downloading the take keeps the dry samples. **Mute monitor** silences the listen path while the take continues.

```sh
liris audio monitor-pcm --sample-rate 48000 --channels 2 --format f32le --gain-db -24 --low-pass-hz 2300 < input.pcm > monitor.pcm 2> peaks.ndjson
```

The CLI reads interleaved PCM, writes the monitored samples in the same format and reports input and monitor peaks separately. No device access is required. Omitting the cutoff keeps the dry monitor. The filter adds 16 samples of group delay, with device and browser latency separate from this delay.

### Inspect a saved CLAP editor report

Open **Audio → Editor report…**, choose a local version 1 snapshot or interaction JSON and select **Inspect report**. A snapshot shows the image and ordered parameter observations. An interaction shows the before and after images, selected parameter values and changed pixel count. A parameter with no observed value is marked unavailable.

```sh
liris audio inspect-clap-editor-report review.json
liris audio inspect-clap-editor-report - < review.json
```

This read-only command accepts snapshots up to 6 MiB and interactions up to 12 MiB. It checks each embedded 8-bit RGB PNG against its declared size, up to 1024 × 768. Interaction images must match in size. It recomputes the changed pixel count and checks the reported change in the selected parameter. The output includes hashes of the PNGs and decoded RGB bytes. A saved file cannot prove which module produced its observations. Inspection loads no plug-in, requires no Linux capture runtime and leaves the project untouched.

### Review an approved native CLAP editor

On supported x86-64 GNU/Linux, approve a local CLAP module by exact file digest and effect ID to take a screenshot of its embedded X11 editor. The command requires the fixed local Bubblewrap, Xvfb, X11 and keyboard runtime. It starts a private authenticated virtual display and closes it after capture.

```sh
liris audio review-clap-editor --clap ./gain.clap --effect org.example.gain --sha256 "$APPROVED_SHA256" --execute true > review.json
python3 -c 'import base64,json; d=json.load(open("review.json")); open("editor.png","wb").write(base64.b64decode(d["image"]["data"], validate=True))'
```

The version 1 report includes the effect ID and digest, a base64 PNG up to 1024 × 768, and any available parameter definitions and current values observed from a fresh instance. Use a successful command's report. Native review supports self-contained CLAP editors that embed in X11 and draw using the available worker services. A capture requires a visible child at the declared size and two matching snapshots. A panel that continually animates can therefore fail to settle. Floating editors, VST3 editors, extra GUI services and unsupported setups may refuse. Review opens no audio device, sends no keyboard or pointer input, runs no audio processing and changes no project. Studio does not launch the native editor.

### Test a single click in an approved CLAP editor

First inspect a snapshot from the exact module and effect you intend to run. Choose a zero-based pixel inside the editor and the ID of a visible, writable parameter with a current value. In a new directory, use the approved module path and SHA-256. The pixel and parameter below are examples.

```text
liris audio interact-clap-editor --clap ./gain.clap --effect org.example.gain --sha256 "$APPROVED_SHA256" --execute true --click 20,20 --parameter 17 > interaction.json
liris audio inspect-clap-editor-report interaction.json
```

The CLI opens a fresh instance on a private Linux display, captures a stable panel, sends one synthetic primary click to the embedded X11 window and captures it again. Inspect `interaction.parameter_changed`, `interaction.values` and `interaction.changed_pixels`. A valid report can show no change. Some editors ignore synthetic input or do not settle. The instance is discarded. The command opens no audio device and writes no plug-in state to the project. Studio reads the saved report only.

### Stream PCM through one approved VST3 effect

On supported x86-64 GNU/Linux, choose one local stereo VST3 class and its exact module SHA-256. Pass explicit execution approval and a declared frame count. The worker keeps the same effect instance across 1,024-frame blocks and allows one shorter final block. Input and output are raw interleaved stereo float32 little-endian at 44.1 or 48 kHz.

```sh
liris audio stream-approved-effect --vst3 ./Gain.vst3 --class-id 00000000000000000000000000000001 --sha256 "$APPROVED_SHA256" --execute true --sample-rate 48000 --frames 2304 < input.pcm > provisional.pcm 2> status.ndjson
```

Close input after exactly the declared frames. An interactive client can send one block and read its exact byte count before sending the next. The CLI reports `ready` on standard error after approval and initialization. Keep the streamed PCM only after a zero exit status and the final `complete` acknowledgment. A failure can leave a prefix on stdout. This operation opens no audio devices or project, writes no output file, and refuses effects reporting latency or a tail. The input is limited to ten seconds. Pass `--automation FILE` for the same versioned, identity-matched sample offsets used by an offline VST3 bounce.

### Stream PCM through one approved CLAP effect

Use the same bounded PCM protocol with an explicitly approved local CLAP module. Pass its effect ID and exact SHA-256. The effect must have one stereo input and output, explicitly report zero latency and zero tail, and complete processing without host callbacks or restart requests.

```sh
liris audio stream-approved-effect --clap ./Gain.clap --effect org.example.gain --sha256 "$APPROVED_SHA256" --execute true --sample-rate 44100 --frames 2304 < input.pcm > provisional.pcm 2> status.ndjson
```

The worker keeps the effect active across two 1,024-frame blocks and a 256-frame final block in this example. Use the optional versioned automation document to supply native CLAP parameter values at absolute stream sample offsets. Keep the PCM only after a successful exit and the `complete` acknowledgment. This local agent protocol opens no audio device and makes no real-time or hardware latency guarantee.

### Prepare an offline Audio return test

Open **Audio → Measure delay → Prepare a return test**. Choose 44.1 or 48 kHz and the search limit. Generate a 2.5-second mono PCM16 file with three different tapered noise packets, separated by silence. The maximum sample level is −30.10 dBFS. Download the reference WAV and exact settings, or choose **Use generated reference** to fill the measurement settings in Studio.

```sh
liris audio prepare-return-test --sample-rate 48000 --max-delay-ms 100 --output wav > reference.wav
liris audio prepare-return-test --sample-rate 48000 --max-delay-ms 100 > settings.json
liris audio measure-roundtrip reference.wav return.wav --test-settings settings.json --same-origin true
```

Record or render the return in your own setup while preserving the shared sample clock and sample-frame zero. Keep the original reference file and follow the minimum return length in the settings. For a stereo return, choose the relevant zero-based channel. An independent playback start and recording start do not give the two files a shared origin. The result measures the relative signal path recorded in those files. Any capture offsets contribute to that delay.

Review all three windows. Differing delays leave the overall estimate empty and show the spread and change between the first and last window. The tool also reports polarity and gain. The workflow uses prepared files and a separate recorded return. Liris does not play the signal, open audio devices or apply compensation.

To create the reference and print its matching settings in one command, use a new, empty directory. Liris refuses an existing WAV destination. The shell opens the JSON destination before the command runs, so redirect to a fresh filename.

```text
liris audio prepare-return-test reference.wav --sample-rate 48000 --max-delay-ms 100 > settings.json
```

For a hardware test, place the reference at sample zero and capture its return in one synchronized transport pass. Mute input monitoring on the return track. Start with the output level down. Export only the return, starting at the same sample zero and keeping the original rate and silence. Save the route, buffer size, rate and any automatic compensation beside the measurement. Repeat the test after changing the path.

### Correct a recorded take with a return test

In **Audio → Measure delay**, prepare and use a generated reference at the project sample rate. Choose the corresponding calibration return WAV and confirm the reference and return share sample zero. Under **Correct a recorded take**, select an intact PCM take and confirm it used the same signal path. Review the measured delay and proposed start and end. Apply once to move that take earlier, and use Undo to restore its former placement.

```sh
liris audio preview-take-timing session.json take return-settings.json calibration.wav --if-revision 2 --same-origin true --same-path true > review.json
review=$(python3 -c 'import json; print(json.load(open("review.json"))["review"])')
liris audio correct-take-timing session.json take return-settings.json calibration.wav --if-revision 2 --same-origin true --same-path true --review "$review"
```

The only timing change is to the take's position in exact project samples. Capture and project rates must match. Three unambiguous, separated windows must agree exactly. The move cannot cross sample zero or another clip on the same track. Imported WAVs, older takes lacking capture provenance, altered or linked takes, and duplicate corrections are refused. This is an operator-confirmed relative signal measurement. It does not measure device latency on its own or configure monitoring.

### Measure relative delay between WAVs

Use two recordings made on the same clock. Their sample frame zero must represent the same instant. In **Audio → Measure delay**, select the reference and return WAVs, confirm that origin, and choose the channel in each file. The editor analyzes the selected sample data without playing or recording audio or editing the project.

```text
liris audio measure-roundtrip send.wav captured.wav --same-origin true --max-delay-ms 80
liris audio measure-roundtrip send.wav captured.wav --same-origin true --return-channel 1 --max-delay-ms 40 --window-ms 64 --starts '[0,12000,24000]'
```

Use local mono or stereo PCM16, PCM24 or float32 WAVs at the same 44.1 or 48 kHz rate, up to 4 MiB each. Channel numbers start at zero. By default the tool compares three separated 125 ms windows with a nonnegative 100 ms delay search. Specify up to eight increasing sample-frame starts to compare other regions. Windows cannot overlap and each needs enough return samples to test the entire delay range.

Each reliable window reports the delay, signed correlation and gain, polarity, and competing peak. Weak, silent and repeated signals leave the overall estimate unset. If reliable window delays differ, review their spread and first-to-last change. A single window does not measure drift. The result describes relative delay in this file pair. Any captured path, source timing or recording offsets contribute to it.

### Work with Broadcast Wave recordings

Open or place a WAV or BWF file with one Broadcast Wave extension (`bext`, version 0, 1 or 2). Choose the clip to see its source metadata. A new recording opens at sample zero. Placing it uses the requested timeline position. Trimming, moving and splitting keep the original metadata.

`liris audio inspect` returns a `bwf` object on each clip that has this metadata. It holds `description`, `originator`, `originator_reference`, `origination_date`, `origination_time` and `time_reference`. The last field is a decimal string giving the original sample clock. Parse it as an unsigned 64-bit integer for calculations. Text must be printable UTF-8. Liris skips UMID, loudness and coding history fields.

Choose **Broadcast Wave** in **Export audio** for a stereo version 0 file. By default the text fields are blank and the sample clock is the mix start. Use **Copy source metadata** or `--bwf-from` with a clip ID to include that recording’s details. The exported clock equals the source clock plus the clip’s source offset plus the mix start minus the clip’s timeline start. If that value falls outside the unsigned 64-bit range, choose another source or omit it. Ordinary WAV mixes and stems omit these fields.

```sh
liris audio bounce sound.json take.bwf --start 3600 --end 12000
liris audio import recording.json take.bwf --id take
liris audio inspect recording.json take
liris audio bounce recording.json cue.bwf --bwf-from take --start 120 --bit-depth 24
```

### Choose the output format and bit depth

In Audio, **Export audio** offers WAV, BWF, AIFF and FLAC mixes, MIDI and WAV stems. For the CLI, use `.bwf` for Broadcast Wave, an `.aif`, `.aiff` or `.aifc` extension for AIFF or `.flac` for FLAC. A name without an ending and standard output give WAV. An ending that Liris does not know, such as `.mp3`, is an error. Pass `--format wav`, `--format bwf`, `--format aiff` or `--format flac` to override this choice. AIFF exports use AIFF-C for float and standard AIFF for integer samples. Video audio export uses WAV.

Choose **Bit depth** in **Export audio** in Audio or **Export WAV** in Video. The CLI accepts the same choices with `--bit-depth`. The default is 16-bit PCM. The mixer keeps the source precision until export. Integer formats round and clip peaks at full scale without dithering. Choose float to preserve peaks above full scale for further editing.

```sh
liris audio bounce sound.json mix-24.wav --bit-depth 24
liris audio bounce sound.json mix-float.wav --bit-depth 32f
liris audio bounce sound.json mix.aiff --bit-depth 24
liris audio bounce sound.json mix.flac --bit-depth 24
liris audio import lossless.json mix.flac
liris audio bounce lossless.json - --format flac --bit-depth 16 > preview.flac
liris audio import session.json mix.aiff
liris audio place session.json backing source.wav --start 2400
liris audio bounce session.json - --format aiff --bit-depth 32f > stereo.aifc
```

A stereo audio export can hold a complete session of 30 minutes at each depth. The CLI values for the depth are `16`, `24` and `32f`. FLAC accepts 16 or 24 bits. Use WAV or AIFF-C for 32-bit float.

### Remove quiet sections without shifting the take

Choose **Strip silence** from the Audio project menu. Select a track, set the sample range and choose **Preview**. Check the retained regions before applying. Trimming a quiet passage leaves its space on the timeline. The remaining clips keep their original positions and source offsets.

This Python 3 example records two short tones separated by a quiet interval. The range includes the start and excludes the end.

```sh
liris audio new room.json
python3 -c 'import math,struct,sys; sys.stdout.buffer.write(b"".join(struct.pack("<h",round(6000*math.sin(2*math.pi*440*i/48000)) if 2000<=i<6000 or 10000<=i<14000 else 0) for i in range(16000)))' | liris audio record-pcm room.json call - --start 0 --sample-rate 48000 --channels 1 --format s16le --frames 16000
liris audio strip-silence-tracks room.json --if-revision 1
liris audio preview-strip-silence room.json --track audio-1 --from 0 --to 16000 --threshold-db -36 --min-length-ms 50 --pad-before-ms 5 --pad-after-ms 10 --if-revision 1
liris audio strip-silence room.json --track audio-1 --from 0 --to 16000 --threshold-db -36 --min-length-ms 50 --pad-before-ms 5 --pad-after-ms 10 --if-revision 1
liris audio inspect room.json
liris audio undo room.json --if-revision 2
```

The detector uses the peak of either channel after clip gain and fades, before the track mixer. It joins interior quiet gaps shorter than the minimum, then adds padding. Trimming refuses locked or linked clips and cuts that would alter retained fade samples.

### Split clips and create fades

With the trimmed voice clip above, fade in for 25 ms and out for 50 ms. Split it at 150 ms to edit the tail separately. Both clips share the embedded recording.

```sh
liris audio fade-clip sound.json voice --side in --length 1200 --shape equal-power
liris audio fade-clip sound.json voice --side out --length 2400 --shape s-curve
liris audio split-clip sound.json voice tail --at 7200
liris audio inspect sound.json tail
liris audio bounce sound.json faded.wav
```

In Studio select a clip, set the fade lengths and curves, and choose **Apply fades**. To split, set the playhead inside the clip and choose **Split**. The original keeps its fade-in and the new clip keeps the fade-out. A cut through a fade shortens it to fit. Overlapping fades multiply. Use **Clear** or set a length of zero to remove a fade. Curve names are `linear` (default), `equal-power`, `s-curve`, `exponential` and `logarithmic`.

### Heal a continuous Audio cut

In **Audio → Clips**, select a clip and choose **Heal clip cut** in its inspector. Choose the earlier and later clips. Preview the exact arrangement and source window, then apply to keep the earlier clip and remove the cut in one undoable edit.

```text
liris audio preview-heal-clip edit.json lead tail --if-revision 4
liris audio heal-clip edit.json lead tail --if-revision 4
```

Both halves need to touch in timeline samples and in the same embedded source, with matching gain, mute and editorial properties. Compatible fades at the outer ends and the shared saved track's mixer processing stay intact. An unmixed standalone session with only the two clips can use its automatic layout. Locks, picture links, inner fades, retained fade fragments and unsupported source provenance require keeping the cut.

### Replace a recorded passage with another take

In **Audio → Clips**, select the recording you want to edit and choose **Punch in…**. Choose a second clip as the alternate take. Set the inclusive first timeline sample, exclusive end and the starting sample measured from the alternate clip’s trimmed start. Review the pieces and choose either boundary to prepare the original or proposed audio for playback. Apply the reviewed punch as one Undo step.

```text
liris audio preview-punch-range session.json voice alternate --from 2400 --to 6800 --take-from 120 --if-revision 7
liris audio preview-punch-range session.json voice alternate --from 2400 --to 6800 --take-from 120 --if-revision 7 --output after-beginning > proposed.wav
liris audio punch-range session.json voice alternate --from 2400 --to 6800 --take-from 120 --if-revision 7
```

The edit uses existing WAV samples and preserves the alternate clip. The replacement inherits the destination clip’s constant gain and track. At least one part of the original clip must remain. The result has hard edit boundaries. Each audition is capped at eight seconds. Use the ending audition to review the far seam of a longer replacement.

Choose ordinary standalone WAV clips with matching sample rates and channel counts. The command refuses locked, linked or provenance-bearing clips, fades, audible overlaps on the destination track, an audible alternate crossing the replacement area, and mixers with automation or effects. Move the alternate out of the passage or mute it if needed. Source length, timeline duration and supported mixer settings retain their values.

### Consolidate a range of clips on one track

In **Audio → Clips**, choose **Consolidate clips**. Select a saved PCM track and set the inclusive first sample and exclusive end. The new clip replaces audio within that range, fills gaps with silence, and leaves track gain, pan, routing and effects live. The Studio view selects the consolidated clip. Undo restores the source edits and clips.

```text
liris audio consolidate-clips session.json joined --track audio-1 --from 0 --to 8400 --if-revision 4
liris audio inspect session.json joined
liris audio undo session.json --if-revision 5
```

The result is an embedded float32 WAV using the selected source channel count. The operation preserves supported source trims, clip gain and fades. It refuses overlapping or mixed-channel selections, affected locked or muted clips, linked or retimed media, protected recording or plug-in provenance, video timelines, and edits that cut through a fade in a way that would change retained audio.

### Repeat a clip to an exact sample length

In **Audio → Clips**, select the original clip and choose **Repeat clip**. Enter the total sample count starting at the original clip start, including the original clip. Preview the source waveform and exact boundaries, then apply. A 960-sample clip repeated to 2,400 samples has two full periods and a final 480-sample clip.

```text
liris audio preview-repeat-clip session.json cue --length 2400 --if-revision 4
liris audio repeat-clip session.json cue --length 2400 --if-revision 4
liris audio undo session.json --if-revision 5
```

Each occurrence remains editable and keeps the media, source offset, clip gain and fade shapes. A shorter final piece clamps each fade to its duration. Clips may end exactly next to a neighbor. Liris refuses overlap on the source track, locked edits and lengths that would shorten the original. Linked, retimed and provenance-bearing clips and Video timelines are outside this workflow. Applying to automatic Audio lanes saves their current layout to keep all repeats together.

### Review stereo and mono compatibility

In **Audio → Mixer → Stereo compatibility**, enter a range of absolute sample positions and choose **Review saved stereo mix**. Choose a reported window to review its peaks, RMS, phase correlation and mono fold level. **Select first flagged window** takes you to the first flagged window. **Play mono window** auditions the selected window through the saved mixer transport.

```sh
liris audio review-stereo-mix session.json --from 48000 --to 96000 --if-revision 4 --window-ms 100
liris audio review-stereo-mix session.json --from 48000 --to 96000 --if-revision 4 --output mono > fold.wav
```

The range includes its first sample and excludes its end. The review uses the saved stereo master mix, including routing, processing and automation. A request covers up to eight seconds and reports windows of 50 to 1000 milliseconds. The mono signal is the arithmetic mean of the left and right samples. Correlation is a normalized zero-lag comparison and is unavailable in a window with a digitally silent channel. Sample peaks above full scale describe the rendered samples. Metering and audition leave the saved project untouched.

### Measure a mix without hearing it

`analyze` answers the questions that you normally answer by ear. Give it a project, or a WAV, AIFF or FLAC file. It changes nothing.

```sh
liris audio analyze song.json --png song.png
liris audio analyze song.json --track beats:3 --from bar:5 --to bar:9
liris audio analyze mix.wav --bpm 120
liris audio analyze mix.wav --bpm 120 --since mix-before.wav
```

Read `warnings` first. It names problems in words: clipping, clicks, a cut end, silences, a track that other tracks hide, a written note that has no tone, sound that a phone speaker cannot play, and loss in mono. The rest is numbers:

- `loudness` holds the integrated loudness, the loudness range, the loudest 3 seconds and 400 ms, and the true peak. They follow ITU-R BS.1770 and EBU R 128. `lufs` is null for a sound that is shorter than 400 ms.
- `levels` has one row for each bar: loudness, the level below 200 Hz, up to 2 kHz and above, and the strongest pitches without their overtones. Without a tempo there is one row for each second. A long program joins 2, 4 or more bars, so there are at most 40 rows.
- `hits` compares the starts that can be heard with the written notes and clips. `off_ms` lists starts that are more than 12 ms early (negative) or late. For a sound file with `--bpm`, it compares with the nearest sixteenth.
- `tracks` has the level of each mixer channel after its fader, and before its bus and the master. `hidden_percent` counts the rows in which other tracks cover at least three quarters of its sound.
- `changes` appears with `--since`. It says where the sound differs from an earlier project or file, how much louder it is, which rows changed, and which hits are new or lost.

Times are seconds, `bar:9`, or `bar:9:2.5` for a beat in that bar. Bars and beats count from one. A pitch such as `A3+14c` is 14 cents sharp, and `C4` is MIDI key 60. A full-scale sine in both channels is 0 dB.

`--track` measures one channel instead of the mix, with its own hits and pitches. `--full true` adds octave bands, the loudest track in each band, every hit, every bar and up to six pitches. `--png` draws one picture: pitch over time with bars, hits and clicks, then the level, then one lane for each track with a red line where it is hidden. It replaces an existing PNG at that path. A range can hold up to 30 minutes.

The measurement of hidden tracks is an estimate. It compares the energy in thirds of an octave, and it counts a sound as covered when the other tracks are at least 6 dB stronger there.

### Master a mix to a loudness

Video sites and broadcasters play sound at a fixed loudness. Give `bounce` that number, and it finds the gain and limits the peaks.

```sh
liris audio bounce song.json song.wav --loudness -14 --true-peak -1
liris audio export-stems song.json song-stems.zip --loudness -14 --true-peak -1
liris audio analyze song.wav
```

`--loudness` is the integrated loudness in LUFS, as ITU-R BS.1770 defines it. Common targets are -14 for online video, -16 for speech and -23 for European broadcast. `--true-peak` is the ceiling in dB, and -1 is the default. Use one of the two options or both. With only `--true-peak`, the level stays and the limiter catches the peaks. The saved project does not change.

The report has `mastering`, with values that are measured on the result: `lufs`, `true_peak_db`, the `gain_db` that was added, `limited_percent` of the time, and `largest_reduction_db`. Read its `warnings`. A reduction above 6 dB can be heard. Then lower the loudest sound in the mix, or choose a lower target. An M4A can add up to about 1 dB to the peaks, so use a ceiling of -2 for it.

The limiter looks 5 ms ahead, and it moves both sides together. Stems get the same gain as the complete mix at each moment. If you add the stems, you get the mastered mix. Use `32f`, which is the default for stems.

For one track or bus, use a compressor insert. It lowers the sound above its threshold: a ratio of 3 leaves a third of the excess. `output_db` brings the level back.

```sh
liris audio set-mix-track song.json beats:1 --inserts '[{"effect":{"kind":"compressor","threshold_db":-20,"ratio":4,"attack_ms":10,"release_ms":150,"output_db":4}}]'
```

A compressor reacts to the sum of its input, so stems with an active compressor do not add up. Bypass it before you export stems.

### Find transients in a saved clip

In **Audio**, select a recorded PCM clip and open **Find transients** in its inspector. Enter a timeline sample range and sensitivity, then choose **Find transients**. Use **Previous attack**, **Next attack** or **Jump to attack** to place the local playhead. **Play saved mix at attack** auditions up to one second from the selected result. The audition uses the saved mix.

```sh
liris audio find-transients session.json recording --from 320 --to 6220 --if-revision 1
liris audio find-transients session.json recording --from 320 --to 6220 --at 800 --seek next --if-revision 1
liris audio find-transients session.json recording --from 320 --to 6220 --at 2720 --seek exact --if-revision 1
```

The scan detects probable attacks from abrupt peak rises in the saved PCM, before clip gain, fades and mixer processing. Sensitivity ranges from 0 to 1 and defaults to 0.5. Higher sensitivity can pick up quieter attacks. The detector takes the strongest channel and groups close candidates. Review a half-open range of up to eight seconds inside the clip trim. Each result gives an absolute timeline sample, a source sample and a zero-based channel. Previous and next skip the anchor itself. Exact seek reports a result only where an attack was detected. Review and navigation do not edit the saved project.

### Keep a track audible during solo

In **Audio → Mixer**, select an Audio or Beats source track, check **Solo Safe**, then choose **Apply mix**. The track remains in the saved mix when another source is soloed. Manual mute still silences it and its sends. Solo Safe by itself leaves the mix unchanged.

```sh
liris audio read-mixer mix.json --if-revision 3
liris audio set-mix-track mix.json audio:audio-2 --solo-safe true --if-revision 3
liris audio set-mix-track mix.json audio:audio-1 --solo true --if-revision 4
liris audio bounce mix.json focused.wav --end 960 --bit-depth 32f --if-revision 5
```

Use the saved track ID and current project revision from `liris audio read-mixer`. To turn Solo Safe off, run `set-mix-track` with `--solo-safe false`. Undo restores the prior setting. Playback, saved-range audition, bounces, stems and Video WAV share the source mixer. The control preserves existing routing and respects muted aux returns. Aux returns and master receive their existing inputs and have no Solo Safe switch.

In a project with saved tracks, a configured mixer can change Track-grouped stem exports from one file per recorded clip to one file per audio track. Turning on Solo Safe is enough to activate that grouping. Choose Voice grouping to keep recorded clips in separate files.

### Listen to a saved mixer range

In **Audio → Mixer**, open **Audition saved sample range** and enter the first sample and exclusive end. Use **Start at playhead** to set the first sample from the timeline. Select **Loop range** to repeat until you stop. Playback uses the saved mix at that project revision and supports windows of up to eight seconds. A change to the saved revision stops the audition.

```text
liris audio audition-mix-range session.json --from 2400 --to 12000 --if-revision 5
liris audio audition-mix-range session.json --from 2400 --to 12000 --if-revision 5 --output wav > window.wav
```

The default CLI output describes the bounds, format and revision. The WAV contains 32-bit float stereo samples and preserves mixer processing before and inside the chosen range.

### Write an exact mixer automation range

In **Audio → Mixer**, select a track and open **Write automation range**. Choose **Gain (dB)** or **Pan**, enter the first sample and exclusive end, then enter a value. Preview the first and last affected values and the adjacent samples before selecting **Write range**. The underlying keys continue to govern the rest of the lane. A later write replaces an earlier hold only on their shared interval.

```text
liris audio preview-mix-range session.json audio:audio-1 --lane gain --from 120 --to 400 --value -6 --if-revision 4
liris audio write-mix-range session.json audio:audio-1 --lane gain --from 120 --to 400 --value -6 --if-revision 4
liris audio undo session.json --if-revision 5
```

Gain accepts −144 to 36 dB and pan accepts −1 to +1. The endpoints are absolute sample numbers, with a single-sample hold specified as `--from N --to N+1`. Mixer effects with memory can carry an audible effect beyond the written interval. A pan edit that would regroup mixed mono and stereo clips outside the range is refused.

### Transfer a mixer automation range

Open **Audio → Mixer → Transfer automation**. Choose a source track, gain or pan lane and a half-open sample range. Copy or move to an explicit destination track and first sample. Clear or move resets the source range to the static slider value at review while preserving its underlying keys and exact lane values outside the range. Review the endpoints and any destination collision before applying. One Undo restores the previous ranges.

```sh
edit='{"action":"copy","source":"audio:audio-1","lane":"gain","start":1000,"end":2200,"destination":"master","at":48000}'
liris audio preview-mix-transfer session.json "$edit" --if-revision 4
liris audio transfer-mix-automation session.json "$edit" --if-revision 4
```

Use `replace:true` to replace existing destination automation after reviewing the preview. Select `move` to reset the source in the same edit, or `clear` with no destination. Track IDs include `audio:ID`, `beats:N`, `bus:ID` and `master`. Gain copies to gain in dB, and pan copies to pan in balance units. The operation preserves the original interpolation phase even when the range starts or ends inside a ramp. A same-lane move cannot overlap its source. Edits that change mono routing are refused. Mixer effects with memory can carry a change beyond the automation range. Offline plug-in requests have their own automation editor.

### Thin mixer automation

In **Audio → Mixer**, select a track and open **Thin automation keys**. Choose gain or pan, enter a first sample and exclusive end, and set a maximum error. Preview the point counts and measured error before applying. One Undo restores the original keys.

```text
liris audio preview-mix-thinning session.json --track audio:audio-1 --lane gain --start 200 --end 900 --tolerance 0.02 --if-revision 4
liris audio thin-mix-automation session.json --track audio:audio-1 --lane gain --start 200 --end 900 --tolerance 0.02 --if-revision 4
```

Gain error is measured in dB, and pan error in balance units. Zero requires exact computed lane values. Thinning retains the first and last existing selected keys and every key and lane value outside the interval. Saved automation holds stay in place. The preview also measures the underlying keys before holds mask any difference. Mixer effects with memory can carry an audible effect beyond the selection.

### Adjust, bypass and render clip gain

In the **Audio clip inspector**, enter the gain or nudge it by 1 dB. **Bypass clip gain** uses unity clip gain while retaining the saved dB value. **Enable clip gain** restores that value. Fades and track processing remain active.

```text
liris audio edit-clip-gain session.json cue --delta-db -1 --if-revision 6
liris audio edit-clip-gain session.json cue --bypass true --if-revision 7
liris audio preview-render-clip-gain session.json cue --if-revision 8
liris audio render-clip-gain session.json cue --if-revision 8
```

Enable nonzero gain before rendering it. The result is a full-length float32 source, leaving the trim offset and unused handles available. The clip gain resets to 0 dB and the original source remains embedded and downloadable in Studio. A render requires an unlocked, unlinked native source. Retimed and approved bounce sources are refused, and the float32 source must fit the native 16 MiB WAV limit and project capacity.

### Consolidate through fades

In **Audio → Consolidate clips**, enter an inclusive first sample and exclusive end sample, then choose **Preview range**. Surviving clips keep their source offsets, editable gain and original fade phase. The new clip renders the selected samples to float32 and keeps mixer routing live. Undo restores the original clips.

```text
liris audio preview-consolidate-clips session.json take --track audio-1 --from 256 --to 4544 --if-revision 2
liris audio consolidate-clips session.json take --track audio-1 --from 256 --to 4544 --if-revision 2
```

Cuts through retained fades require exact mixer input by default. For an audible nonlinear fade or clip gain that needs more precision, preview with **Allow bounded float32 rounding** or add `--allow-float32-rounding true`. The preview reports the measured maximum absolute difference at mixer input, before track or master processing. In that mode the limit is 0.000001 digital full scale. The surviving clips keep their exact source samples and fade phase in both modes.

Replace or clear a retained fade before trimming, splitting, repeating, stripping silence or linking that fragment to picture. Native WAV range bounces play the retained fade, and editable AAF export refuses retained phase.

### Synchronize a recorder clip to scratch audio

Select the recorder clip in **Audio** and choose **Synchronize waveform**. Pick the scratch reference and enter a candidate start range. The comparison offset is measured from the recorder clip’s trimmed start. Preview the integer-sample move and compare its correlation with the distinct runner-up, then choose **Apply reviewed move**.

```text
liris audio preview-waveform-sync session.json recorder --reference scratch --from 10000 --to 28000 --length 12000 --if-revision 3
liris audio apply-waveform-sync session.json recorder --reference scratch --from 10000 --to 28000 --length 12000 --if-revision 3 --at 20037
```

The search interval uses absolute project sample frames and an exclusive end. It may span up to four seconds. The comparison measures dry saved PCM from one eighth to two seconds at the project's 44.1 or 48 kHz rate. Stereo channels are averaged. Choose a unique, audible section with the same sound on both clips. Use another window or narrower search when several places match, leaving enough range for a competing match. The recorder clip must be unlocked and unlinked. The scratch sound can stay linked to picture and stays in place. Apply keeps the recorder’s source, trim, fades and gain and creates one Undo step.

### Read the approved effect’s parameters in Studio

Start loopback Studio with the same trusted local approval manifest used for isolated audition.

```text
liris studio session.json --approved-plugin approved-effect.json
```

Open **External plug-in bounce → Plug-in automation**, check **Approve one isolated parameter read**, then choose **Read approved parameters**. The separate approval is consumed on each attempt. Use **Cancel parameter read** to stop a pending request. Inspect parameter IDs, default values, bounds, units and read-only status. The named point editor offers only visible writable automation parameters. If the current draft is incomplete or identifies another effect, inspect the result without changing the draft. Use the discovered catalog after correcting the draft.

Studio runs the single manifest-pinned CLAP or VST3 module in the existing bounded Linux isolation. It verifies the module digest and identity and returns metadata without processing audio. Discovery leaves the project and automation draft intact. CLAP parameters use plain values and VST3 parameters use normalized values. You can also load the JSON from `liris audio discover-plugin-parameters` in Studio without asking Studio to execute an effect.

### Make one playlist pattern independent

In **Audio → Beats → Playlist**, select a placement that shares its pattern with another placement and choose **Make pattern unique…**. Give the new pattern a name and preview the copy. The review lists the placements that stay on the original. Apply to open the independent pattern for editing.

```text
liris audio preview-make-pattern-unique song.json second verse-copy --name 'Verse variation' --if-revision 4
liris audio make-pattern-unique song.json second verse-copy --name 'Verse variation' --if-revision 4
```

The placement keeps its start, track, mute and source range. The copy preserves note IDs within its own pattern, their timing, pitch, velocity and pan, and the exact duration of any recorded MIDI take. Other placements still use the original. Undo restores the shared pattern. Beats instrument settings are shared by voice across the project. Use an unused new ID and stay within the ordinary pattern and note limits.

### Save alternative pattern arrangements

In **Audio → Beats**, open **Arrangements…** to review the saved pattern playlists. Clone an arrangement to keep its placements and edit only the new layout, or add an empty arrangement. Select which arrangement plays. Rename, reorder or remove saved arrangements through the same preview. One Undo restores the prior playlist and active choice.

```sh
liris audio list-arrangements session.json --if-revision 1
edit='{"action":"clone","source":"main","id":"lift","name":"Lift"}'
liris audio preview-arrangement-edit session.json --spec "$edit" --if-revision 1
liris audio edit-arrangements session.json --spec "$edit" --if-revision 1
liris audio edit-arrangements session.json --spec '{"action":"select","id":"main"}' --if-revision 2
```

Each arrangement has its own placements, including trims, mutes and held-note splits. Patterns, tempo, instruments, mixer and recorded audio are shared. To change notes in just one arrangement, first use **Make pattern unique** on the placement. An empty active arrangement contributes no notes to playback or song MIDI. Explicitly exporting one pattern from the MIDI menu still works. The first arrangement edit preserves any first pattern that played implicitly by creating an equivalent placement in Main. You can keep up to eight arrangements and 4,096 placements in total. A pattern in use by any arrangement and the last arrangement cannot be deleted. This applies to Audio projects without a Video timeline or Episode.

### Split an authored pattern without interrupting held notes

In **Audio → Beats → Playlist**, select an authored placement and choose **Split pattern placement…**. Set an absolute tick strictly inside the placement, then preview the two resulting ranges and apply. The two clips still reference the same pattern. The left placement keeps its ID, and the right starts at the computed source offset. The original outside trim still determines playback and MIDI boundaries. Holds and sample tails continue across the internal cut.

```text
liris audio preview-split-placement song.json bridge continuation --at 154 --if-revision 4
liris audio split-placement song.json bridge continuation --at 154 --if-revision 4
```

Moving, trimming, changing the source, or changing the track of a fragment detaches it. Removing one exposes the remaining edge. Muting a fragment opens a seam where the neighboring mute states differ, and matching those states again can restore the seam. At an open seam the surviving fragments use ordinary clip trim. A sound that began before a right fragment does not get a new attack there. Shared note edits affect both pieces.

Make pattern unique refuses a fragment while it is joined across the cut. Detaching can shorten a held note or tail. Independently created adjacent placements still have ordinary trims. Recorded MIDI takes keep their original split behavior, which ends crossing notes on the left and retriggers them on the right.

### Slice, chop and glue piano-roll notes

In **Audio → Beats → Note tools**, select notes from one voice and choose **Slice**, **Chop** or **Glue**. Preview the note IDs, timing, pitch, velocity and pan before applying one undoable edit. Every placement using the edited pattern plays the result. The piano roll follows the pattern’s 96-tick-per-quarter-note clock.

```text
liris audio preview-note-tool song.json phrase --notes '["lead","harmony"]' --tool '{"kind":"slice","tick":48}' --if-revision 7
liris audio note-tool song.json phrase --notes '["lead","harmony"]' --tool '{"kind":"slice","tick":48}' --if-revision 7
liris audio preview-note-tool song.json phrase --notes '["lead"]' --tool '{"kind":"chop","grid":12,"gate":0.5}' --if-revision 8
liris audio preview-note-tool song.json phrase --notes '["lead","cut-1"]' --tool '{"kind":"glue"}' --if-revision 8
```

Slice splits each note strictly crossing the specified pattern tick. Chop divides selected notes longer than its step, starting at each note’s onset. Each piece sounds for the gate fraction of its own length, rounded to at least one tick. The first piece keeps the original note ID. Playing two pieces creates two attacks.

Glue merges selected touching or overlapping notes of the same pitch. The earliest note keeps its ID, velocity and pan. Preview lists the absorbed notes and leaves gaps, other pitches and unselected notes in place. Both commands require the saved revision for these tools. A preview with no planned changes gives the selected IDs that stayed as they were.

### Edit a group of notes

Choose a pattern and voice in **Audio → Beats**, then open **Note tools**. Select the notes, choose an operation and preview changes. The example moves the starts and ends halfway toward a 24-tick grid, then transposes the notes together.

```sh
liris audio new phrase.json
liris audio add-pattern phrase.json bar --name 'First bar'
liris audio add-note phrase.json bar low --voice keys --key 60 --start 7 --length 39
liris audio add-note phrase.json bar high --voice keys --key 67 --start 94 --length 42
liris audio preview-note-tool phrase.json bar --notes '["low","high"]' --tool '{"kind":"quantize","grid":24,"strength":0.5,"ends":true}' --if-revision 3
liris audio note-tool phrase.json bar --notes '["low","high"]' --tool '{"kind":"quantize","grid":24,"strength":0.5,"ends":true}' --if-revision 3
liris audio note-tool phrase.json bar --notes '["low","high"]' --tool '{"kind":"transpose","semitones":5}' --if-revision 4
liris audio export-midi phrase.json phrase.mid --pattern bar --timing written --split single
```

Each operation covers a single voice in one pattern. Quantizing starts alone preserves lengths. Quantizing ends also snaps their absolute positions, targeting at least one grid interval at full strength. A transpose keeps the intervals between notes. Legato extends to the next selected onset, staccato multiplies durations by a factor and `set-length` uses ticks. Review `clamped` for notes affected by pitch or pattern boundaries.

### Turn selected chord notes into an arpeggio

In **Audio → Beats → Note tools**, select two or more notes from one voice that start together. Choose **Arpeggiate**, then set the step in ticks, the direction and the number of octaves. Preview the proposed note changes and apply after reading the pitch and timing details. Undo restores the original chord.

```text
liris audio preview-note-tool song.json phrase --notes '["low","middle","high"]' --tool '{"kind":"arpeggiate","grid":12,"direction":"up","range":1}' --if-revision 4
liris audio note-tool song.json phrase --notes '["low","middle","high"]' --tool '{"kind":"arpeggiate","grid":12,"direction":"up","range":1}' --if-revision 4
```

Each resulting note carries its source pitch's velocity and pan. The pattern stays the same length, and the final step can be shorter to fit the chord's latest ending. Other notes stay in place. Liris refuses staggered or duplicate pitches, overlapping octave expansions, and timing that would drop a selected pitch. The preview reports any expanded pitches omitted above MIDI key 127.

### Arpeggiate selected chord groups

In **Audio → Beats → Note tools**, select notes from one pattern and one sound. Choose **Arpeggiate**, then **Group chords by start tick**. Set the step, direction and octave range. Preview the chord windows, timing changes and any isolated notes that stay in place.

```text
liris audio preview-note-tool song.json verse --notes '["c","e","passing","d","a"]' --tool '{"kind":"arpeggiate","grid":12,"grouping":"by-onset"}' --if-revision 6
liris audio note-tool song.json verse --notes '["c","e","passing","d","a"]' --tool '{"kind":"arpeggiate","grid":12,"grouping":"by-onset"}' --if-revision 6
```

Each chord starts at its existing tick and ends at the longest selected note’s end. Groups may overlap. The tool retains pitch velocity and pan, and Undo restores all affected groups together. The default still requires one simultaneous chord. An invalid chord prevents the grouped edit.

### Set an exact note duration

In **Audio → Beats → Note tools**, select one or more notes and choose **Set length**. Enter the duration in ticks, preview and apply. The selected notes keep their starts, pitches and velocities. Undo restores their previous durations.

```text
liris audio preview-note-tool phrase.json bar --notes '["low"]' --tool '{"kind":"set-length","length":20}' --if-revision 5
liris audio note-tool phrase.json bar --notes '["low"]' --tool '{"kind":"set-length","length":20}' --if-revision 5
```

### Audition and place a sample

In **Audio → Samples**, pick individual files or a folder, then filter and play a sample. Select **Place at playhead** to add the recording to the timeline, or **Load into instrument** to play it with notes. Export favorites to keep a list of relative file names. The list does not contain the recordings.

```sh
liris audio inspect-sample source.wav
liris audio preview-sample source.wav audition.wav
liris audio import session-samples.json source.wav --id original
liris audio place-sample session-samples.json source.wav --id echo --start 9600 --if-revision 0
liris audio place-sample session-samples.json source.wav --voice keys --root-key 60 --name Pulse --if-revision 1
liris audio read-beat-instruments session-samples.json
```

The start is a sample frame. At 48 kHz, 9,600 frames is 200 ms. To index a local WAV or BWF folder, supply it explicitly.

```text
liris audio browse-samples ./Kit --query hat
liris audio favorite-sample ./Kit Hats/closed.wav --on true --output picks.json
liris audio browse-samples ./Kit --favorites picks.json --favorites-only true
```

The CLI skips symbolic links in the folder. It limits traversal to eight levels and 2,048 entries, with up to 512 results. Use a narrower folder to work with a larger collection.

### Make a beat with a piano line

Choose **Audio → Beats** and click **New pattern**. Click steps to add drums. In the piano roll, choose **Keys** or **Bass** and click a pitch. Select an existing note to change its start, length, velocity or pan, or remove it. Use the note list to reach overlapping notes. In **Playlist**, set **Repeats** to 2 and click **Place pattern**. Play the mix or choose **Export audio**.

This example builds one bar and places it twice. The final note edit changes both occurrences.

```sh
liris audio new groove.json
liris audio set-tempo groove.json --bpm 120 --swing 0.5
liris audio add-pattern groove.json loop --name 'After dark'
liris audio add-note groove.json loop pulse --voice kick --start 0
liris audio add-note groove.json loop accent --voice hat --start 24 --velocity 0.55
liris audio add-note groove.json loop backbeat --voice snare --start 96
liris audio add-note groove.json loop root --voice bass --start 0 --key 45 --length 72
liris audio add-note groove.json loop melody --voice keys --key 64 --start 192 --length 96
liris audio place-pattern groove.json first --pattern loop --start 0
liris audio place-pattern groove.json second --pattern loop --start 384
liris audio set-note groove.json loop melody --key 67 --pan 0.25 --if-revision 9
liris audio inspect groove.json
liris audio bounce groove.json groove.wav
```

Note and placement positions count ticks from zero. A quarter note lasts 96 ticks, a sixteenth lasts 24 and a bar of 4/4 lasts 384. The example produces four seconds at 120 BPM. Swing delays the second sixteenth of each pair by up to eight ticks. At 50% the hat moves from tick 24 to tick 28 in each bar. Only exact offbeats move. Notes must fit in their pattern before swing. A delayed note can ring across a placement boundary until the arrangement ends.

Tempo accepts 10 to 522 BPM. CLI swing and velocity run from 0 to 1. Studio shows percentages. Pan ranges from −1 on the left to 1 on the right. Keys and bass use MIDI pitches 0 to 127, with 69 for A at 440 Hz. The three drum sounds have fixed timbres. All five voices are synthesized locally. Define more voices with names of your own, as “Design an instrument and test one note” shows. Note IDs belong to their pattern. Inspect `audio.sequence` for the saved patterns, notes and placements.

Without placements, the first pattern plays. Once you place a pattern, all unmuted placements play alongside recorded clips. Overlapping sounds mix together. Use `set-placement` to move or mute one occurrence. CLI tracks 0 through 15 correspond to tracks 1 through 16 in Studio. Remove placements before removing a pattern. A new sequence uses the existing project sample rate or starts at 48 kHz.

A sequence holds up to 128 patterns of 1 to 16 bars each, 4,096 notes in total and 1,024 placements. Playback allows up to 65,536 sounding notes after repetition and 4 billion sample frames summed over those notes, which is 23 hours at 48 kHz. The project audio duration limit also applies. WAV, AIFF and QuickTime mixes include the sequence. OTIO and FCPXML exports reject projects containing patterns.

### Process a track in an external plug-in host

In **Audio**, open the project menu and choose **External plug-in bounce**. Select a track and a range in sample frames. The ZIP includes `input.wav` and a request that identifies the revision, range and audio. Process the stereo WAV in your own host. Return a stereo WAV at the same sample rate with exactly the original frame count. Keep the ZIP unchanged. Liris reads the audio and request without loading the plug-in.

This example uses `mix.wav` from the earlier clip edit. It sends 8,400 frames to an external app. To try a round trip with only the CLI, the second project below simulates the return by applying a quieter gain to the same audio.

```sh
liris audio import original.json mix.wav --id voice
liris audio plugin-bounce-tracks original.json --if-revision 0
liris audio export-plugin-bounce original.json processing.zip --track audio-1 --from 0 --to 8400 --if-revision 0
liris audio import gain-test.json mix.wav --id voice
liris audio set-clip gain-test.json voice --gain-db -6 --if-revision 0
liris audio bounce gain-test.json return.wav --bit-depth 24
liris audio inspect-plugin-bounce original.json processing.zip return.wav --id quieter --plugin "Gain test" --if-revision 0
liris audio import-plugin-bounce original.json processing.zip return.wav --id quieter --plugin "Gain test" --if-revision 0 --approve true
liris audio inspect original.json quieter
```

Inspect the return before approving it. The new clip starts muted at the requested position so the original mix stays audible. Mute the original and unmute the new clip to audition this full-length example. If the project has changed, export a fresh request. A request covers up to one million sample frames.

### Discover plug-in parameters and edit offline automation

In **Audio → Project → External plug-in bounce**, expand **Plug-in automation**. Load a parameter catalog from the CLI, choose an editable parameter, then set or remove points at sample offsets inside the requested window. The export packages the dry WAV, request and automation. Use **Existing request ZIP** and **Load automation** to reopen and edit the points. Exporting and reopening requests leave the saved project unchanged.

The catalog identifies an exact effect and module digest and supplies native parameter IDs, bounds and defaults. Parameter discovery can load executable plug-in code and requires explicit execution in the isolated offline worker. Use a locally reviewed CLAP module or VST3 bundle on a supported Linux host.

```text
liris audio discover-plugin-parameters --clap ./gain.clap --effect EFFECT_ID --sha256 MODULE_SHA256 --execute true
liris audio read-plugin-automation original.json processing.zip --if-revision 0
liris audio edit-plugin-automation original.json processing.zip revised.zip --automation points.json --if-revision 0
```

The automation document contains version `1`, format `clap` or `vst3`, the effect or class ID in `effect`, the exact digest in `plugin_sha256`, and `points` with `sample`, `parameter` and `value`. Sample offsets start at zero in the request rather than the project and end before the exclusive request length. Only processing in a compatible host applies the points. The isolated processor checks the module identity and native parameter values again before rendering.

### Compare dry and processed audio before importing a take

In **External plug-in bounce → Compare dry and processed audio**, choose the original request ZIP and completed stereo WAV. Specify a window using request-relative sample offsets with an exclusive end. Load the comparison, then choose **Play** and switch between the dry and processed sources at the same position. Seek or loop the loaded window. Changing the requested range or saved project revision invalidates the comparison.

```text
liris audio audition-plugin-bounce original.json processing.zip return.wav --if-revision 0 --from 1024 --to 4096
liris audio audition-plugin-bounce original.json processing.zip return.wav --if-revision 0 --from 1024 --to 4096 --output dry > dry-window.wav
liris audio audition-plugin-bounce original.json processing.zip return.wav --if-revision 0 --from 1024 --to 4096 --output processed > processed-window.wav
```

The default output reports both request and project sample positions. WAV output preserves the selected samples from either side. The complete return must match the request's sample rate, stereo format and frame count. Audition leaves project audio and revision unchanged.

### Audition one explicitly approved local effect

On supported x86-64 GNU/Linux, an operator can start a loopback Studio server with one reviewed local effect. Use an approval JSON with `version` set to `1`, a visible `label`, `format` set to `clap` or `vst3`, the local absolute `path`, the exact `effect` ID or class ID, and the module's lowercase `sha256`. The approval file stays local to the server.

```text
liris studio original.json --approved-plugin approved-effect.json
liris audio render-plugin-audition original.json processing.zip --approved-plugin approved-effect.json --execute true --if-revision 0 --from 1024 --to 4096
```

In **External plug-in bounce → Compare dry and processed audio**, select the request ZIP, review the effect, and check the one-use consent before choosing **Render and load audition**. Cancel can stop an outstanding render. Choose **Play** after it finishes to compare the result. A changed or replaced project invalidates the workflow. With no startup approval, Studio offers only audition of existing returns. This bounded offline job uses one effect and leaves the saved project unchanged.

### Transfer approved plug-in automation

In **Audio → External plug-in bounce → Plug-in automation**, select an existing request ZIP and open **Transfer approved automation**. This control is available when the local Studio session was started with an approved effect manifest matching the request. Choose a native parameter ID, a half-open source range and a destination sample within the same request. Preview any displaced and restored events, then download a new request ZIP. The saved project, source request, dry WAV and Studio automation draft stay intact.

```sh
edit='{"action":"copy","parameter":7,"from":12,"to":40,"at":100}'
liris audio preview-plugin-automation-transfer session.json request.zip "$edit" --approved-plugin approved.json --if-revision 2 > review.json
review=$(python3 -c 'import json; print(json.load(open("review.json"))["review"])')
liris audio transfer-plugin-automation session.json request.zip adjusted.zip "$edit" --approved-plugin approved.json --if-revision 2 --review "$review"
```

Offsets start at zero in the request. Source and destination ranges must be disjoint. Both need a saved parameter value at or before their beginning. Moving events also needs a saved value strictly before the source so it can reset the vacated range. Set `replace:true` only after reviewing a destination collision. The edited request restores the prior event value outside the transfer. Individual processors can interpolate or carry signal history, so this does not guarantee identical rendered PCM for arbitrary effects. Preparing a request does not read or run its module. Rendering remains a separate approval.

### Read a VST3 bundle without loading the plug-in

To check an effect before sending a track to a host, select the local `.vst3` directory explicitly.

```sh
liris audio describe inspect-vst3
```

```text
liris audio inspect-vst3 "./Local Filter.vst3"
```

The CLI reports declared audio classes from `Contents/Resources/moduleinfo.json` and fingerprints module files in supported Linux, Windows and macOS bundle locations. A matching file header identifies an architecture. It cannot establish whether the effect will load or whether you can trust it. Compare the reported SHA-256 with a trusted value.

In **Audio → External plug-in bounce → Inspect VST3 identity**, choose the manifest or module file to view its digest locally. The browser reads the files without uploading or executing them. Inspecting metadata leaves the bounce approval unchanged. The manifest limit is 256 KiB and 256 class declarations. Each module can be up to 128 MiB.

### Process a trusted VST3 effect offline

The optional offline worker supports one stereo effect on x86-64 GNU/Linux with the same isolation requirements as the CLAP worker below. Start with a fresh exported bounce request. Inspect the local bundle and independently verify the module’s SHA-256. Use a declared effect class ID, the 64-digit lowercase **module** digest and the project revision from the request.

```text
liris audio process-plugin-bounce original.json processing.zip wet.wav --vst3 "./Local Filter.vst3" --class-id EFFECT_CLASS_ID --sha256 VERIFIED_MODULE_SHA256 --execute true --if-revision 0
```

This command runs plug-in code. Only use a trusted effect. It must have a declared `Fx` class, a standard Linux x86-64 module no larger than 32 MiB, one stereo input and output, 32-bit floating-point processing, and no reported latency or tail. The worker uses default settings. Modules requiring a UI, extra resources or other libraries may fail. A recognized manifest or matching header alone does not verify an effect.

Use `--bypass true` for a dry copy after identity checks. Processing leaves the project unchanged. Review `wet.wav` with `inspect-plugin-bounce` or in Studio before importing it. The approved take starts muted.

### Process one local CLAP effect offline

You can use a trusted CLAP effect instead of a separate host to produce the return WAV. This optional command runs on x86-64 GNU/Linux as a non-root user. It needs `/usr/bin/bwrap` with file descriptor mounts and user namespace restrictions, and the supported glibc library layout. Both CLAP and VST3 require Linux process descriptors (pidfds), permission to signal the isolated worker and access to its status under `/proc`. The worker waits for the launcher to verify its identity before loading the effect. If the 12-second limit expires, cleanup takes up to another 500 milliseconds. The command reports a failure if it cannot confirm shutdown. Studio never scans for or launches plug-ins.

```sh
liris audio describe process-plugin-bounce
```

First export the request shown above. Select the plug-in file yourself and verify its SHA-256 against a trusted value. Supply the effect ID, exact digest and consent on each run. The following template assumes the source is still at revision 0.

```text
liris audio process-plugin-bounce original.json processing.zip processed.wav --clap ./effect.clap --effect EFFECT_ID --sha256 VERIFIED_SHA256 --execute true --if-revision 0
```

The effect processes one stereo stream at 44.1 or 48 kHz, using default settings and at most one million sample frames. Use a regular `.clap` file up to 32 MiB. The worker has a 12-second deadline. It requires zero reported latency and returns the same length without a tail. `--bypass true` verifies the selected file and copies the original audio without loading it. Live audio, plug-in controls, state and automation are outside this workflow.

Use `inspect-plugin-bounce` to review the WAV, then approve it with `import-plugin-bounce` or in Studio. Processing alone leaves the saved project unchanged. An approved return starts as a muted take.

### Automate a mix

In Audio, open **Mixer** to adjust gain, pan, solo, mute, low-pass filtering and echo. Select a gain or pan lane, enter a sample frame and value, then choose **Set key at frame**. Use **Apply mix** to save the changes before playing or exporting.

```sh
liris audio new automate.json
printf '%s\n' '{"type":"message","frame":0,"data":[144,60,100]}' '{"type":"message","frame":12000,"data":[128,60,0]}' '{"type":"message","frame":14000,"data":[144,64,96]}' '{"type":"message","frame":24000,"data":[128,64,0]}' '{"type":"stop","frame":24500}' | liris audio record-midi automate.json phrase - --start 0 --track 2 --if-revision 0
liris audio read-mixer automate.json --if-revision 1
liris audio set-mix-track automate.json beats:3 --gain-keys '[{"frame":0,"value":-12},{"frame":12000,"value":0}]' --pan -0.25 --echo '{"delay_ms":120,"mix":0.28}' --if-revision 1
liris audio set-mix-track automate.json master --gain-db -3 --low-pass-hz 5200 --if-revision 2
liris audio bounce automate.json phrase.wav --end 36000 --bit-depth 24
liris audio export-stems automate.json phrase-stems.zip --group track --end 36000 --bit-depth 32f
```

The placement's `--track` starts at zero. Mixer names start at one. Find the channel containing your placement ID in `read-mixer` or match its `placement_track` field. Here, track 2 feeds `beats:3`. Recorded clips route through `audio:ID` channels. The master processes their combined stereo output.

Keys use absolute project sample frames and interpolate linearly in dB or pan. Supply `[]` to clear a lane. For a range export, the engine reads preceding samples to warm up effects. Extend `--end` beyond the last clip or pattern to include the echo tail.

### Route a send through an effects bus

In **Mixer**, open **Buses** to create a stereo return. Select a channel to edit **Output and sends** or reorder effects in the **Insert rack**. This example sends part of the phrase from the previous section to a short sample delay. The channel also plays through its original output.

```sh
liris audio read-mix-effects
liris audio add-mix-bus automate.json room --name 'Short return' --if-revision 3
liris audio set-mix-track automate.json beats:3 --sends '[{"bus":"room","gain_db":-6,"pre_fader":true}]' --if-revision 4
liris audio set-mix-track automate.json bus:room --inserts '[{"effect":{"kind":"time_shift","samples":3600}},{"effect":{"kind":"gain","db":-4}}]' --if-revision 5
liris audio read-mixer automate.json
liris audio bounce automate.json room-return.wav --end 48000 --bit-depth 24
```

Set `--output` to `master`, `bus:room` or `none`. A pre-fader send taps the signal after the channel inserts and before gain, pan, filtering and echo. Mute silences the sends too. Each send list or insert list replaces the previous one. Pass `[]` to clear a list. The built-in inserts adjust gain, invert polarity, delay samples, rectify, compress or reverberate the signal. Use linear processing when you need stems that add back up to the mix. Disconnect references before removing a bus.

### Put tracks in a room with a reverb

A `reverb` insert goes on a bus. The tracks send to the bus, and each send level says how far away its track sounds.

```sh
liris audio add-mix-bus song.json hall --name Hall
liris audio set-mix-track song.json bus:hall --inserts '[{"effect":{"kind":"reverb","t60":2.8,"pre_delay_ms":25,"damping_hz":5000,"wet_db":0}}]'
liris audio set-mix-track song.json beats:1 --sends '[{"bus":"hall","gain_db":-10}]'
liris audio analyze song.json --track bus:hall
```

- `t60` is the time in seconds in which the tail falls by 60 dB. A room has about 0.5, a hall 2 and a cathedral 6.
- `damping_hz` is the frequency that falls in half of that time. A lower value sounds darker and further away.
- `pre_delay_ms` is the silence before the reverb. 20 to 40 keeps a hit clear. `size` from 0.2 to 3 changes the distance between the echoes.
- `low_cut_hz` keeps low drums and bass out of the reverb.
- With `wet_db` 0, a steady sound comes back as loud as it goes in. A short hit comes back quieter.
- `dry` is 0 on a bus. Set it to 1 if you put the reverb directly on a track.

The same project always gives the same reverb, and nothing in it moves. So stems with a reverb still add up to the mix. A tail stops at the end of the program. Add an empty bar if you need it.

### Export MIDI or separate WAV stems

In **Audio → Export audio**, choose **MIDI** to take the notes into another editor. Use **Stems (ZIP)** for separate audio files that play in sync. Both options use the saved revision. If another writer updates the project while you choose settings, review the changes before downloading.

```sh
liris audio export-midi groove.json song.mid --if-revision 10
liris audio export-midi groove.json pattern.mid --pattern loop --timing written --split single --drums authored
liris audio export-stems groove.json stems.zip
liris audio export-stems groove.json first-bar.zip --group track --bit-depth 24 --start 0 --end 96000
```

MIDI exports the playlist or, if there are no placements, the first pattern. Choose a pattern to export it once starting at zero. The default `played` timing includes swing and the entire gate of a delayed note. Use `written` to export the original ticks. Muted placements and zero-velocity notes are skipped. MIDI carries tempo, 4/4 meter and notes at 96 ticks per quarter. It omits recorded audio, per-note pan and the sound of the instruments. Receivers can pair overlapping notes of the same pitch on the same channel differently.

The default `--split voice` writes a type 1 file with a tempo track and a track per sounding voice. Choose `--split single` for one type 0 track. The default `--drums gm` sends kick, snare and hi-hat on channel 10 as General MIDI notes 36, 38 and 42. Use `--drums authored` to retain their saved key numbers on separate channels.

Stems cover the same sample range as the stereo bounce. Start is inclusive and end is exclusive. Each recorded clip has its own stereo WAV. Sequenced notes are grouped by instrument voice or, with `--group track`, by playlist track. Without placements the first pattern uses track 0. Track filenames use the one-based numbers shown in Studio. The ZIP includes `manifest.json` with the sample rate, depth, common range and filenames mapped to clip IDs, voice names or zero-based tracks.

Line up all files at the same start. Muted sources contribute silence. Stems include gain, pan and fades. Use the default `32f` to preserve headroom when recombining. Integer stems at 16 or 24 bits round and clip independently. All WAVs together can have up to 2 GiB. Shorten the range to export longer projects in parts. Use `-` for binary MIDI or ZIP on standard output.

### Design an instrument and test one note

A note names its voice. `kick`, `snare`, `hat`, `bass` and `keys` always have a sound. Any other name works after you define its instrument, and a project can hold 64 of them. An instrument is one JSON value: up to 32 layers of waves and noise that share an envelope, a filter, a pitch fall and a vibrato.

Save this bell as `bell.json`:

```json
{
  "gain_db": -14,
  "layers": [
    {"wave": "sine", "ratio": 0.5, "db": -8, "t60": 7},
    {"wave": "sine", "t60": 4},
    {"wave": "sine", "ratio": 1.2, "db": -4, "t60": 2.6, "cents": 3},
    {"wave": "sine", "ratio": 2, "db": -3, "t60": 1.8},
    {"wave": "sine", "ratio": 2.7, "db": -9, "t60": 0.9},
    {"wave": "noise", "db": -20, "t60": 0.03, "band_hz": [3000, 9000]}
  ],
  "amp": {"attack_ms": 0, "ring": true}
}
```

Test one note before you write a song with it. Then give the instrument a name and play it.

```sh
liris audio test-instrument bell.json --key 69
liris audio new chimes.json
liris audio set-instrument chimes.json bell bell.json
liris audio add-pattern chimes.json loop --bars 2
liris audio add-note chimes.json loop first --voice bell --start 0 --key 69
liris audio add-note chimes.json loop second --voice bell --start 192 --key 64 --velocity 0.5
liris audio test-instrument chimes.json bell --key 64 --velocity 0.5 --wav bell.wav
liris audio analyze chimes.json
```

`test-instrument` answers with the level, the time to half of the peak, the time of a 60 dB fall, the brightness in `center_hz`, the level of each octave, and up to 12 separate tones. Each tone has its pitch, its ratio to the note, its level and its fall. Change the JSON and test again until the numbers are right.

- `t60`, `decay_ms` and `release_ms` are all the time of a 60 dB fall. A layer without `t60` holds its level.
- `ratio` follows the note, and `hz` stays at one frequency. A struck bell or a metal plate has ratios that are not whole numbers.
- `amp.ring` lets a note sound until its layers are silent, whatever its length. Without it, the note falls in `release_ms` after its end. Both can sound past the end of a placed pattern, up to the end of the arrangement. Add an empty bar for the last tail.
- `pitch` starts the note higher and lets it fall, as a drum does. `filter.semitones` does the same with the cutoff.
- `soft_db` on a layer and `soft_semitones` on the filter make soft notes dull. That sounds more natural than a change of level alone.

A full-scale wave has 0 dB, so an instrument with many layers needs a negative `gain_db`. `liris audio describe set-instrument` lists every field with examples of a bell, a deep drum, strings and a pluck. The result is always the same for the same project. Noise depends on the note ID, so two hits with different IDs differ a little. Studio plays named voices and shows them in the piano roll. Edit their layers with the CLI. MIDI export gives each named voice its own track and leaves out its sound.

### Change tempo and instrument sounds

In **Audio → Beats**, choose **Tempo map** to add stepped changes at song ticks. The original BPM applies up to the first point. Give each point a unique tick. In the CLI, list the points in increasing order. Pass `--points '[]'` to clear them. Use `read-beat-clock` to convert a tick to a sample frame at the project rate.

**Instruments** lets you give each voice its own sound. This example reuses the previous mix as a pitched sample. A gate fades the sample after note-off, in `--release-ms`. A one-shot plays through note-off, up to the end of the placed pattern.

```sh
liris audio set-tempo-map groove.json --points '[{"tick":192,"bpm":90},{"tick":384,"bpm":134}]'
liris audio read-beat-clock groove.json --tick 384
liris audio set-beat-synth groove.json bass --waveform triangle --gain 0.45 --attack-ms 4 --release-ms 24
liris audio set-beat-sample groove.json keys groove.wav --name 'Loop slice' --root-key 64 --playback gate
liris audio read-beat-instruments groove.json
liris audio bounce groove.json variations.wav --bit-depth 32f
```

Choose sine, triangle, saw or square for the oscillator. Load a local WAV, AIFF or FLAC file of up to 16 MiB and 60 seconds at 44.1 or 48 kHz. The project embeds the sample. Use `set-beat-sample-controls` to retune it or change playback without the original file. MIDI carries note timing, pitches and stepped tempo. Export WAV or stems to share the sounds.

### Play a melody with samples

A sample becomes an instrument if it is in tune, holds long notes and ends softly. These options do that:

```sh
liris audio set-beat-sample song.json horn horn-a3.wav --root-key 57 --tune-cents -12 --attack-ms 5 --release-ms 250 --loop-ms 400:1900
liris audio set-beat-sample song.json horn horn-a4.wav --root-key 69 --keys 64:80 --release-ms 250
liris audio set-beat-sample song.json drum soft.wav --playback one-shot
liris audio set-beat-sample song.json drum hard.wav --playback one-shot --velocities 0.7:1
liris audio add-note song.json loop call --voice horn --start 0 --length 192 --key 62 --cents 8 --brightness -0.3
liris audio test-instrument song.json horn --key 62 --seconds 3
```

- `--root-key` and `--tune-cents` say which note the file has. `test-instrument` shows the pitch that comes out. Set the tuning until it reads as the key.
- `--loop-ms FROM:TO` repeats a part of the file while the key is held. Choose a part with a whole number of waves, or you hear a click in each turn. `--start-ms` skips the beginning.
- `--release-ms` is the time of a 60 dB fall after the note. The default is 5, which prevents a click.
- `--keys` and `--velocities` make a zone. The file then plays only these keys or velocities. A file without them plays all other notes. A second file for the same zone replaces the first. A voice can hold 64 zones.

Each note can have `cents` from -1200 to 1200, and `brightness` from -1 to 1. Brightness turns the sound above 2 kHz up or down by up to 24 dB. Use it to make quiet hits duller and loud hits brighter. Both work with every voice.

### Build a song in one batch

`liris audio apply` runs many operations as one revision and one undo step. If one operation is wrong, it changes nothing.

```sh
liris audio apply song.json '[
  {"op":"place_clip","id":"rain","path":"rain.wav","start":0,"gain_db":-12},
  {"op":"set_beat_sample","voice":"keys","path":"bell.wav"},
  {"op":"add_pattern","id":"loop"},
  {"op":"add_note","pattern":"loop","id":"n1","voice":"keys","start":0,"key":60}
]'
liris audio describe apply
liris audio describe set_beat_synth
```

`describe apply` lists the operations for sound. `describe OPERATION` gives the fields of one operation, their types, which fields it needs and an example that you can copy. It works for the operations of every workspace. `place_clip` and `set_beat_sample` read a local file from `path`. A wrong operation name gives the three closest names.

### Open and add MIDI files

Preview the song exported above, open it as a new project and add a second file two bars in. Use `-` for a MIDI source on standard input.

```sh
liris audio midi-info song.mid
liris audio import song-project.json song.mid --split track
liris audio place-midi song-project.json reply pattern.mid --start 768 --split single --if-revision 0
liris audio inspect song-project.json
liris audio bounce song-project.json reply.wav
```

In Audio → Beats, choose **Open MIDI** for a new project or **Add MIDI** for the current project. Check the tempo, note count, pattern count and warnings. Duration runs through the last note, excluding any trailing silence. Split by source track (default), MIDI channel or a single combined group. Longer parts can span multiple patterns. Each group starts on its own playlist track, counting from the first track even if it already has placements.

Placement adds a tick offset to all parts at 96 ticks per quarter note. Pick a unique prefix for the generated pattern and placement IDs (`reply`, `reply-2` and so on). A single undo removes the entire addition. Existing recordings stay in place. An existing sequence keeps its tempo and swing, and a first pattern playing on its own gets an explicit placement at zero. Otherwise the file sets the tempo.

Liris reads Standard MIDI type 0 and 1 files up to 8 MiB with quarter-note timing, constant tempo from 10 to 522 BPM and 4/4 meter. Sustain extends note lengths. Channel 10 maps to kick, snare and hat. Track names can also select these drum voices. Bass programs select bass and other instruments use keys. Original key numbers remain editable. Pitch bends and many controllers are ignored. Review `midi-info` warnings before importing.

Files may have up to 128 source tracks and 4,096 notes. The result must fit the project's 16 playlist tracks, 128 patterns and audio length limit. Individual notes can last up to 16 bars.

### Export audio by video frame

In the animation example, `scene.json` now has both a timeline and an audio clip. Play the timeline in Video to hear the mix. Choose **Export WAV** in the timeline, set the first and last frames and choose **Download WAV**. Preview mute leaves the exported mix unchanged.

```sh
liris video bounce scene.json scene.wav
liris video bounce scene.json opening.wav --from 0 --to 2 --bit-depth 24
```

Frame ranges include the first and last frame. At 12 fps and 48 kHz, frames 0 through 2 contain 12,000 sample frames. For fractional rates, Liris rounds down the sample position at the start of the first frame and the start of the frame following the last one. The latter boundary is exclusive. The WAV includes silence where no clips play. The Audio bounce limit applies. Use `-` to send the WAV to standard output.

### Save a QuickTime movie

In Video choose **Export video**, select **QuickTime (MOV)** and set the first and last frames. Select **Saved stereo mix** to include the project's audio or **Silent** to leave it out. Click **Download MOV**. Without a saved audio session the movie is silent.

```sh
liris video render scene.json cut.mov --from 0 --to 2 --quality 90
liris video render scene.json - --format mov --audio none --background '#183452' > silent.mov
```

The first command saves three frames with the same audio range as `opening.wav`, encoded as 16-bit stereo PCM. The second streams the whole timeline without audio. Use a new filename for shell redirection, which can overwrite a file. The CLI protects existing files when you pass a destination directly. Add `--overwrite true` to replace the file.

MOV stores each frame as a JPEG. Quality ranges from 1 to 100 and defaults to 90. Transparent areas use black unless you set a background color. Use `--scale` and `--board` to choose the output size and artboard. The animation work limits and WAV range limits apply. The entire movie must fit in 32 MiB.

### Export ProRes

With local FFmpeg including `prores_ks` and FFprobe, select **ProRes (MOV)** in Video. The HQ profile is the default. Use 4444 or 4444 XQ to preserve transparency. Leave **Preserve transparency** off for an opaque background. The CLI requires `--format prores` because a `.mov` suffix by itself selects Motion JPEG.

Run these examples with the animation from above after configuring the optional tools.

```sh
  liris video render scene.json master.mov --format prores --from 0 --to 5 --prores-profile hq
  liris video render scene.json overlay.mov --format prores --from 0 --to 5 --prores-profile 4444 --alpha true --audio none
```

Choose `proxy`, `lt`, `standard`, `hq`, `4444` or `4444xq`. The renderer supplies 8-bit RGBA in SDR. A higher output bit depth cannot restore extra source precision. When included, the soundtrack is stereo PCM24. Only export is supported.

### Link a recording in place

Keep long takes in a media folder. Choose a folder containing only footage you intend to make available. Set `LIRIS_MEDIA_ROOT` before starting Studio or pass `--media-root DIR` to individual CLI commands. A project stores a relative path, a stable recording ID, a SHA-256 digest and stream metadata. Moving the whole folder only requires updating the root on the machine.

A project can keep its media folder, relative to the project file. `build-episode` saves it. Without `--media-root`, a command looks in the folder that the project keeps, in `LIRIS_MEDIA_ROOT` and in the folder of the project, and takes the one with the most recordings of the project. A media folder can contain `..`, but no symbolic link.

In Video, open **Recordings**. Choose **Browse folder**, pick a movie and select **Probe file** to review it. **Source ID** lets you provide a name that another tool can reuse. Choose **Attach** to save the link. Use **Check file** to distinguish a missing file from changed content.

With a self-contained `intro.mp4` in a dedicated media folder, use a shell like Bash to link it to a new project.

```text
export LIRIS_MEDIA_ROOT="$HOME/Movies/Interview"
liris video new interview.json --width 1920 --height 1080
liris video browse-recordings
liris video probe-recording intro.mp4
liris video attach-recording interview.json intro.mp4 --id main-camera --if-revision 0
liris video list-recordings interview.json
liris video recording-status interview.json main-camera --if-revision 1
```

If the file moves into a subfolder, preview the new link and check `can_relink`. Apply it only when the new path contains the identical recording.

```text
liris video preview-relink-recording interview.json main-camera archive/intro.mp4 --if-revision 1
liris video relink-recording interview.json main-camera archive/intro.mp4 --if-revision 1
liris video remove-recording interview.json main-camera --if-revision 2
liris video undo interview.json --if-revision 3
```

Removing a link leaves the recording on disk. Leave out `--id` to generate a new identifier. A project can hold up to 256 links. Each path must stay under the media root. Symbolic links and movies with external data references are refused. The supported inputs are local MOV and MP4 files. Probing requires local FFmpeg and FFprobe, including support for seekable `fd:` input. Listing saved metadata works offline without the original. Checking the file reads the full contents in blocks and can take time on long recordings.

### Put a recording on the timeline as a layer

`place-recording` adds a shot of any length as one picture layer. The project saves the path, the digest and the used range. The pictures stay in the recording, so the project file stays small. Set the project clock first, and keep `intro.mp4` in the folder of the project or in the media root.

```text
liris video set-timeline interview.json --fps 60 --frames 600
liris video place-recording interview.json shot intro.mp4 --start 60 --from 120 --frames 240
liris video place-recording interview.json inset intro.mp4 --x 1240 --y 640 --width 640 --rate 50
liris video apply interview.json '[{"op":"set_key","id":"shot","frame":60,"opacity":0},{"op":"set_key","id":"shot","frame":75,"opacity":1}]'
liris video render interview.json film.mp4
```

`--start` and `--frames` count timeline frames. `--from` and `--to` count project frames in the recording at normal speed, also if the recording has a different frame rate. `--rate 50` plays at half speed, and `retime-clip` changes the speed later. `--reverse true` plays the range from its end to its start. Each project frame shows the last source picture at or before its time. Without a position and size, the picture fits inside the artboard. With only `--width` or `--height` it keeps its proportions. `--crop 420,0,1080,1080` uses only this part of the recording, given as X, Y, width and height in its pixels. `crop-recording` changes it later and keeps what stays visible in place.

Draw above the layer, move and scale it with keys, and use blend modes, opacity and clip grades. To mask it, put it in a group with a shape and use `clip`. It also works inside a composition. `set-span`, `move-span`, `split-layer`, `slip`, `roll`, `slide` and `ripple` keep the unused parts of the recording. A batch can add many shots at once with the operation `place_recording`, which takes the ID of a linked recording. The sound of the recording is not placed.

Every render command looks for the recording in the media folder that the project keeps, in `LIRIS_MEDIA_ROOT` and then in the folder of the project. Use `render --media-root DIR` for another folder. Liris compares the file with the saved digest, then reads it as a stream through FFmpeg. Rec. 709 SDR sources of up to 9 million pixels in one picture are supported. Transparent parts of a source with alpha, such as ProRes 4444, show the layers below. HDR sources are refused. In an SVG export or in Studio, a footage layer whose recording is absent shows a grey rectangle.

### Check a picture and its sound at the same source time

In **Recordings**, select a linked source and enter a time. For the linked interview above, these commands use the original recording directly. Use an available time inside the take and the revision reported by `list-recordings`.

```text
liris video preview-recording interview.json main-camera --time 3003/1000 --duration-ms 250 --if-revision 4
liris video preview-recording interview.json main-camera --time 3.003 --output png --if-revision 4 > picture.png
liris video preview-recording interview.json main-camera --time 3.003 --duration-ms 250 --output wav --if-revision 4 > phrase.wav
```

The JSON response carries a PNG and, when the source has audio, a stereo WAV. Binary output writes one of the two to standard output. The picture fits within 640 × 360 pixels. Audio uses 48,000 samples per second with up to two seconds per request. For a project with a saved timeline, `--frame N` converts a zero-based frame using that timeline’s exact rate. This frame number refers to elapsed source time. Use the picture timestamp to check which source frame covers the requested instant, including between keyframes and on variable-rate media.

### Preview lower-resolution copies

To work away from your originals, create a proxy in an existing folder separate from the media root. Set `LIRIS_PROXY_CACHE` before starting Studio. In **Recordings**, select a linked file, open **Editing proxy** and choose **Create proxy**. Choose **Proxy** under **Source preview** to use the cached copy even when the original is offline.

With the restored link above and the original available, run these commands in Bash.

```text
mkdir -p "$HOME/Movies/LirisProxies"
export LIRIS_PROXY_CACHE="$HOME/Movies/LirisProxies"
liris video create-recording-proxy interview.json main-camera --if-revision 4 --progress
liris video inspect-recording-proxy interview.json main-camera --if-revision 4
liris video preview-recording interview.json main-camera --time 0 --if-revision 4 --representation proxy
liris video preview-recording interview.json main-camera --time 0 --if-revision 4 --representation original
```

You can pass `--proxy-cache DIR` to individual commands. To explicitly allow a verified original when a proxy is unavailable, choose `--representation proxy-or-original`. Inspect `representation` and `fallback_reason` in the JSON reply. Original playback is the default. The two files can have different container start times.

For progress and cancellation, run `recording-proxy-progress` or `cancel-recording-proxy` in another terminal with the same project and recording ID. Use `rebuild-recording-proxy` to replace an existing copy and `remove-recording-proxy` to clear one. A cancelled rebuild leaves the previous generation available. None of these cache operations edits the project.

Proxies use local FFmpeg with an H.264 encoder and seekable descriptor support. Pictures fit inside 960 × 540 pixels. When present, sound is stereo AAC at 48 kHz. The cache supports up to 64 entries and 12 GiB of derived media, with a maximum of 4 GiB per proxy.

### Correct a transcript segment without moving the cut

Find the segment ID under **Recordings** after reading the saved transcript. In **Episode cut**, open **Speech** and choose **Correct segment timing and text**. Load the segment, edit its source times in microseconds or change the wording, then preview the correction. Review affected generated captions, existing caption corrections that need review and changes to speech-linked graphics. The saved cut intervals and linked media stay fixed. Use **Apply reviewed correction** and Undo as needed.

```text
liris video read-transcript-segment episode.json --spec '{"recording":"take","segment":1}' --if-revision 4
liris video preview-transcript-segment-correction episode.json --spec '{"recording":"take","patch":{"segment":1,"end_us":1800000,"words":[{"id":2,"end_us":1750000}]}}' --if-revision 4
```

Omit any timing or text field you want to keep. Word edits use existing IDs within that segment. Pass the exact request and returned review digest to `correct-transcript-segment` at the reviewed revision. The command help includes a copyable apply example.

### Read and save a transcript

Select a recording with audio under **Video → Recordings**. Choose a JSON file and preview the words before importing. Search the saved text, open a segment to see time and confidence information, or download a copy. A replacement requires confirmation. To unlink a transcribed recording, first remove its transcript.

The restored interview example accepts a local transcription file for `main-camera`.

```text
liris video preview-transcript interview.json main-camera words.json --if-revision 4
liris video import-transcript interview.json main-camera words.json --if-revision 4
liris video read-transcript interview.json main-camera --if-revision 5
liris video export-transcript interview.json main-camera saved-words.json --if-revision 5
```

Use a native Liris transcript, Whisper JSON with segment and word times in seconds, or whisper.cpp full JSON with offsets in milliseconds. Native exports retain word and segment IDs and identify the original recording, audio stream and duration. Source times are in integer microseconds. A word with a single time point stays searchable. Entered speech files can be up to 16 MiB. Native transcripts are limited to 4 MiB each and 8 MiB of current text per project. History shares identical transcripts.

You can also transcribe on the local machine using your own whisper.cpp CLI and model. For a fresh recording without a transcript, supply the current revision, executable, model and a private writable cache directory.

```text
liris video transcribe-recording interview.json main-camera --if-revision 4 --whisper /opt/whisper/bin/whisper-cli --model /opt/whisper/models/ggml-base.bin --cache-dir "$HOME/Movies/InterviewTranscripts"
```

To process an excerpt, add `--start-us` and `--end-us`. Rerun the same request to reuse completed 30-second chunks after an interruption. The cache contains transcript text. Liris saves to the project once the request succeeds. To replace existing text, supply `--replace` and the latest project revision. Review recognition errors before using the words as edit points.

### Find transcript text and review speaker names

Open **Video → Recordings**, choose a source and **Read saved transcript**. Search for literal text and page through matches. Each row shows the range in the recording clock and opens a source preview at its exact start. A timed word match uses the corresponding word range. Segment-only matches report the segment time.

```text
liris video search-transcript interview.json take --query 'Café light' --if-revision 7
liris video list-transcript-speakers interview.json take --if-revision 7
liris video preview-transcript-speaker interview.json take --speaker 'Speaker 1' --name 'Field Lead' --if-revision 7
liris video rename-transcript-speaker interview.json take --speaker 'Speaker 1' --name 'Field Lead' --if-revision 7
```

In **Speaker display names**, choose the original label and preview the name before applying. Name changes are undoable and local to the saved recording transcript. The original labels remain the stable keys and stay in the portable transcript JSON. Speaker names do not change speech, timing, captions or media. **Restore original label** clears an override. Replacing or removing the transcript clears its display names. Search uses case-insensitive literal text inside each segment.

### Retry oversized speech timestamps

When local whisper.cpp emits valid speech timings more than two seconds beyond an audio window, retry with shorter windows by adding `--retry-overhang`. The tool and model still need to be explicitly selected local files.

```text
mkdir -p transcript-cache
liris video transcribe-recording interview.json main-camera --if-revision 4 --whisper /opt/whisper/bin/whisper-cli --model /opt/whisper/models/ggml-base.bin --cache-dir "$PWD/transcript-cache" --retry-overhang
```

Recovery splits a window at its midpoint up to two levels and accepts speech only within the usual two-second tolerance. A terminal standalone `[BLANK_AUDIO]` or `>> [BLANK_AUDIO]` marker can be removed when its text and words agree. This marker is what the recognizer emitted. Check the source audio when a passage matters.

The response lists retried source ranges in `overhang_recovery.retries` and removed markers in `overhang_recovery.removed_sentinels`. Marker ranges may extend past the audio window. Retry mode has its own checkpoints, so repeating the same range, source, tool and model reuses completed windows and their diagnostics. A failed window is decoded again. The mode permits up to 128 splits for the request and 30 minutes of extra process time per run. Invalid timestamps and unresolved overhangs still fail before saving a transcript.

### Check recording chunk boundaries

The `video transcribe-recording` command reports `chunk_edge_adjustments` when your local Whisper executable returns timestamps up to two seconds past the end of a decoded audio chunk. The report counts clipped and dropped segments and words. Resuming with the same audio range and cache returns the same counts. Imported transcripts and cache entries still need valid timestamps within their stated ranges.

Automatic text, detected language and timestamps are estimates. Read the reopened transcript and check clipped speech against the recording before using it for captions.

### Hold one picture while narration continues

In **Video → Episode cut**, open **Picture hold** for a shot in an approved episode. Enter the first held frame, the first frame after the hold, and the shot frame to repeat. Use zero-based frame offsets from the start of the shot. Preview the still, save the hold, accept the changed choice and apply it. The original sound, captions and source-linked graphics keep their playback timing.

```text
liris video preview-episode-picture-hold cut.json --if-revision 7 --spec '{"id":"opening","hold":{"start_frame":8,"end_frame":24,"picture_frame":7}}'
liris video edit-episode-choice cut.json --if-revision 7 --spec '{"action":"set_picture_hold","id":"opening","hold":{"start_frame":8,"end_frame":24,"picture_frame":7}}'
```

Choose **Clear picture hold** and approve the edit to restore motion. **Discard picture hold edit** restores the approved hold before reapproval. Clear a hold before changing the shot trim, replacing its source, or using the shot in a centered dissolve. Choose a hold interval outside protected picture moments.

### Preview estimated word starts

Run an optional local Whisper alignment preview for an explicit range of up to thirty seconds. Choose the preset matching the family and language variant of your installed model. The preview uses CPU decoding with flash attention disabled.

```text
liris video preview-transcript-alignment interview.json main-camera --if-revision 5 --whisper "$PWD/whisper-cli" --model "$PWD/ggml-tiny.en.bin" --dtw-preset tiny.en --start-us 60000000 --end-us 85000000 --media-root recordings > alignment-review.json
```

The report includes the decoded audio window, tool and model digests, ordinary reported ranges and optional aligned word starts. Missing, collapsed, out-of-range or decreasing estimates have explicit diagnostics. The reported text and times come from the same alignment decode. A standard decode may produce different words. Aligned starts use the recognizer’s 10 ms clock and carry no end-time estimate. The saved project and transcript stay unchanged.

### Review an episode cut

A person and an external agent can use the same project for a proposed edit. The agent supplies a brief, the source ranges and the reasons for keeping each shot. In Video, open **Episode cut** to preview a proposal, review a saved draft, trim or reorder its clips, and accept or reject each choice. You can lock a choice to protect its position and contents. The original recordings stay on disk.

This example starts a new project using at least twelve seconds of `intro.mp4` in your media root.

```text
liris video new episode.json --width 1920 --height 1080
liris video set-timeline episode.json --fps 30 --frames 360
liris video attach-recording episode.json intro.mp4 --id host --if-revision 1
```

Save the following proposal as `proposal.json`. Times are measured in whole microseconds from the original recording. The end of each range is exclusive.

```json
{
  "brief": {
    "audience": "First-time visitors",
    "target_duration_us": 6000000,
    "protected": [
      {"id":"result","label":"Show the finished object","source":{"recording":"host","start_us":8500000,"end_us":9000000}}
    ]
  },
  "clips": [
    {"id":"reveal","reason":"Open on the result","source":{"recording":"host","start_us":8000000,"end_us":11000000}},
    {"id":"setup","reason":"Explain the first step","source":{"recording":"host","start_us":2000000,"end_us":5000000}}
  ]
}
```

Inspect the preview for omitted ranges and any uncovered protected moments. Saving a draft keeps the last approved cut in place. Applying the accepted choices is one reversible project edit.

```text
liris video preview-episode episode.json --input proposal.json --if-revision 2
liris video save-episode-draft episode.json --input proposal.json --if-revision 2
liris video edit-episode-choice episode.json --spec '{"action":"decide","id":"reveal","decision":"accepted"}' --if-revision 3
liris video edit-episode-choice episode.json --spec '{"action":"decide","id":"setup","decision":"accepted"}' --if-revision 4
liris video apply-episode episode.json --if-revision 5
liris video read-episode episode.json
```

If someone edits the project during review, read it again. Check that the proposed choices still make sense before running `review-episode-draft` with the latest revision. That review is itself an edit. Use the returned revision for the next command. Each approved clip has an output frame range and a stereo audio range at 48,000 sample frames per second. The project clock sets the picture rate.

### Choose a take by its words

In **Episode cut**, search for a repeated phrase or a pause. Compare the surrounding words, speaker information, available confidence values and nearby source picture and sound. The search uses transcript text and timing. A person or external agent chooses which take to use.

For a transcribed recording, get the exact word or segment IDs before making a selection. Here the linked recording is `main-camera`, the project is at revision 5 and the desired words have IDs 1 through 3.

```text
liris video search-speech interview.json --spec '{"phrase":"the camera is","minimum_pause_us":1000000}' --if-revision 5
liris video preview-speech-range interview.json --spec '{"selection":{"recording":"main-camera","first_word":1,"last_word":3},"media":"start"}' --if-revision 5
```

The first and last word are both included. For a transcript without individual words, specify a `segment` ID in place of the two word IDs. The preview returns source timestamps and context. Choose `before`, `start` or `end` for a media preview, or omit `media` for a text-only review.

To add the selection to an empty draft, start with a project that has a saved timeline. Supply a brief on the first choice. Omit it for later choices. This example assumes the same source and selection are available in `speech.json` at revision 3.

```text
liris video edit-episode-choice speech.json --spec '{"action":"stage_speech","id":"first","selection":{"recording":"main-camera","first_word":1,"last_word":3},"reason":"Introduce the camera","brief":{"audience":"New operators","target_duration_us":3000000}}' --if-revision 3
liris video read-episode speech.json
```

Use `trim_speech` to adjust an existing choice by word IDs. Ordinary decision, move and lock actions work on the same draft. If recognition got a word wrong, `correct-transcript-word` changes the text while keeping the original media, timestamps and approved clip ranges.

### Replace one approved shot

In **Video → Episode cut → Review**, expand **Replace source** on an approved shot. Choose a different linked recording and enter a source range of exactly the same duration. The draft becomes Pending. Preview and accept the candidate to use it when you next apply the cut.

```text
liris video edit-episode-choice episode.json --if-revision 7 --media-root recordings --spec '{"action":"replace_source","id":"arrival","source":{"recording":"alternate","start_us":500000,"end_us":1500000}}'
liris video edit-episode-choice episode.json --if-revision 8 --spec '{"action":"decide","id":"arrival","decision":"accepted"}'
liris video apply-episode episode.json --if-revision 9 --media-root recordings
```

The existing cut remains approved while you work. Use **Discard replacement** to recover the original accepted shot, or **Discard all replacements** when their protected moments depend on one another. To remove the shot from the cut, discard its alternate first and then reject the original.

### Render an approved episode

Open **Render episode** in Video. Choose a new MP4 filename beside the project. The queue uses the approved choices and the picture size, frame rate and original recordings from the saved project revision. Use even dimensions. Local FFmpeg and FFprobe must support seekable inputs, H.264 encoding and AAC audio.

One command renders the film:

```text
liris video render-episode episode.json look.mp4 --draft true --from 12 --to 20
liris video render-episode episode.json crossing.mp4
```

The film goes into the folder of the project. Give its name, or a path to that folder.

If the project does not find its recordings, add `--media-root DIR` with their folder.

- `--draft true` gives half the width and height with fast compression. `--from` and `--to` are seconds of the film. Use them to look at your cut before you render all of it.
- Liris makes several parts of the film at one time. `--jobs N` sets how many. The default is half of the processor cores, and the film does not depend on the number.
- If a full render stops, give the same command again. It continues after the last finished part.
- The answer to a full render names its job. `verify-episode-delivery` and `package-episode` need that name. A draft or a part leaves no job.

Use a queue to render later, or to follow and stop a render from another terminal:

```text
liris video queue-episode-render episode.json --filename crossing.mp4 --if-revision 6
liris video list-episode-renders episode.json
liris video run-episode-render episode.json JOB_ID --media-root ./recordings
liris video inspect-episode-render episode.json JOB_ID
```

Replace `JOB_ID` with the returned `job.id`. A running job reports verified frame and sample counts. You can run `liris video cancel-episode-render episode.json JOB_ID` from another terminal, then repeat the same run command to resume. The completed MP4 appears after inspection. A cancelled job retains its checked work beside the project. Use `liris video remove-episode-render episode.json JOB_ID` to remove a finished or cancelled job and its local working files. This leaves an exported movie in place.

Keep the originals available, even if you used proxies to choose the shots. Allow extra disk space for compressed picture chunks and uncompressed audio while the job runs. Edits made after queuing require a fresh job.

### Audition and mix an episode

Open **Episode cut → Dialogue and mix**. Pick a short excerpt across a cut, listen to the original dialogue and the processed mix, then check the loudness, true peak and clipping report. You can adjust the settings and listen again before saving. The loudness and peak targets are reference readings. An excerpt measures just that interval.

The following commands assume the approved episode at revision 6 and a local media root. They compare the same 1.5 seconds of original and processed audio without editing the project.

```text
liris video read-episode-audio episode.json
liris video preview-episode-audio episode.json --from-sample 0 --duration-ms 1500 --output dry --if-revision 6 > original.wav
liris video preview-episode-audio episode.json --from-sample 0 --duration-ms 1500 --spec '{"dialogue":{"noise":{"threshold_db":-45,"reduction_db":12},"fade_ms":12}}' --output processed --if-revision 6 > audition.wav
liris video set-episode-audio episode.json --spec '{"dialogue":{"noise":{"threshold_db":-45,"reduction_db":12},"fade_ms":12}}' --if-revision 6
```

Episode time is measured in stereo sample frames at 48 kHz. Request 1 to 2,000 ms per preview. For music and sound effects, place the files in Audio. Each sound on the timeline is in the film at its own level. To change the level of a track or to duck it, read the track IDs with `read-episode-audio` and assign them under **Mix**. Enable ducking to lower music during speech. The settings follow the approved program. Save them before queuing a new movie. Pass `--spec null` to `set-episode-audio` with the current revision to reset them.

### Build an episode from one file

Write the full episode in one JSON file and run one command. Liris makes the project, links the recordings, cuts the clips, places graphics and sound, and writes the publication text.

```json
{
  "width": 1920, "height": 1080, "fps": 30,
  "media_root": "footage",
  "recordings": {"harbor": "harbor.mp4"},
  "clips": [
    {"id": "dawn", "recording": "harbor", "start": 0, "end": 12.5, "chapter": "Dawn", "dissolve": 12},
    {"id": "boats", "recording": "harbor", "start": 40, "end": 64, "speed": 2, "chapter": "The boats leave"},
    {"id": "market", "recording": "harbor", "start": 90, "end": 104, "chapter": "The market"}
  ],
  "graphics": [
    {"id": "title", "from": 0, "to": 2.5, "content": {"kind": "title", "title": "A harbor at work"}},
    {"id": "place", "clip": "market", "from": 1, "to": 5, "content": {"kind": "lower_third", "name": "Ada", "role": "Fish market"}}
  ],
  "audio": [{"id": "music", "file": "music.wav", "start": 0, "gain_db": -6}],
  "metadata": {"title": "A harbor at work", "description": "One morning in a small harbor."},
  "captions_from_graphics": true
}
```

```text
liris video build-episode harbor.json harbor-plan.json
```

`media_root` is the folder of the recordings, relative to the plan. It can go up, as in `../footage`. Without it, recordings are relative to the plan, or to `LIRIS_MEDIA_ROOT` if you set it. The project keeps this folder, so the next commands find the recordings without an option.

A dissolve takes pictures of both recordings: half of its frames after the first shot and half before the second one. If a recording does not have them, nothing is saved. The error names the shot, the recording, the missing frames and the times that work. A recording without a tag for its color transfer counts as BT.709, and the answer says so under `warnings`.

A graphic with `clip` shows from second `from` to second `to` of that clip and follows it. Without `clip`, the seconds count from the start of the film.

Then look at the film with `liris video render-episode harbor.json look.mp4 --draft true`.

Change the file and run the command again. Liris changes only what differs and lists it. If nothing differs, the project keeps its revision. A part that is absent from the plan stays as it is in the project. If a part is wrong, nothing is saved, and the error names the field, for example `clips[2]`. The commands for single changes work on the same project.

### If the colors of a recording are wrong

A video file says with a tag how its values become colors. Liris uses the tag. Without a tag it reads the file as BT.601, because FFmpeg writes such files when it makes a video from pictures. The answer then has a warning. With a wrong matrix, the grays are correct but reds and greens shift a little.

Name the matrix yourself if it is wrong. Your choice wins over the tag, for footage layers, scenes and episodes:

```json
"recordings": {"harbor": {"file": "harbor.mp4", "matrix": "bt709"}}
```

```text
liris video place-recording edit.json shot take.mp4 --matrix bt709
liris video set-recording-matrix edit.json take bt709 --if-revision 3
```

The values are `bt601`, `bt709` and `auto`. `auto` goes back to the tag or the rule.

### Put your own animated drawing over a film

A graphic can be a Liris project. Draw a name tag, an arrow or a full title in Canvas or Video, animate it, and place it with the kind `scene`:

```json
{"id": "ada", "clip": "dawn", "from": 1, "to": 5,
 "content": {"kind": "scene", "file": "name-tag.json", "text": {"name": "Ada"}, "hold_at": 20}}
```

- Transparent parts of the drawing show the film.
- The drawing can show a recording, also a transparent one. Render a character with `liris sculpt render-frames hero.json hero.mov`, put it into the drawing with `liris video place-recording name-tag.json hero hero.mov`, and use the drawing as the scene. The movie stays where it is, and the episode keeps a link to it. If the file changed or is not there, the build and the render stop and name it.
- `text` gives new words to editable text layers, by layer ID. One name tag serves each name.
- With `hold_at` the drawing waits on this frame. The frames after it play at the end of the graphic, so one animation fits each length. Without it the drawing stays on its last frame. `"playback": "loop"` repeats it.
- The drawing fills the picture by default and keeps its proportions. Use `placement` for a smaller box.
- Liris puts a copy of the drawing into the episode when you save the graphic. After a change to the drawing, save the graphic or run `build-episode` again.

### Review subtitles and publication text

For an approved episode with timed transcripts, open **Episode cut → Captions and publication copy**. The approved order, source trims and playback speeds determine cue timing. Check the clip and source ranges, inspect estimated times, and compare an original frame with a caption preview. Edit the words and line breaks without changing the source transcript.

```text
liris video read-episode-publication episode.json --if-revision 7
liris video preview-episode-caption episode.json --frame 12 --burn true --if-revision 7
liris video edit-episode-publication episode.json --spec '{"action":"metadata","field":"title","text":"A night crossing"}' --if-revision 7
liris video export-episode-captions episode.json crossing.srt --format srt --if-revision 8
liris video export-episode-captions episode.json crossing.vtt --format vtt --if-revision 8
liris video export-episode-metadata episode.json publication.json --if-revision 8
```

The title, description and show notes start with excerpts from approved speech. A chapter starts at each timeline marker of the kind `chapter`, and at each clip with a chapter title. The chapter of a clip follows the clip when the cut changes. Use a marker of the kind `point` for a private note.

```text
liris video edit-episode-publication episode.json --spec '{"action":"chapter","id":"clip:harbor","text":"The harbor at dawn"}' --if-revision 8
```

`read-episode-publication` lists `chapter_problems`: video platforms want the first chapter at 0:00, at least three chapters, and at least 10 seconds each. If there is no problem, the exported description ends with the chapter lines.

A film without speech can have subtitles too. `{"action":"captions_from_graphics","enabled":true}` makes cues from the words of titles, lower thirds and callouts, and they follow the cut. They go to SRT and WebVTT files and are not burned into the picture. For your own words, write a caption pass for a clip. It does not need a transcript.

Check missing transcripts and revise the suggested copy before sharing. For example, use `{"action":"caption","id":"CUE_ID","text":"The lights come on."}` with the returned cue ID and current revision. Set the text to `null` to clear that correction. Changes to the edit or transcript can make corrections stale. Resolve any affected items before exporting. Files are written locally.

### Check the delivery copy

Inspect the local encoding preset, then verify a completed render with its job ID. Studio offers **Verify delivery** and **Download MP4** in **Render episode**. You can repeat the check on the downloaded copy.

```text
liris video episode-delivery-preset
liris video verify-episode-delivery episode.json JOB_ID --media-root ./recordings
liris video verify-episode-delivery episode.json JOB_ID --media-root ./recordings --candidate ./downloads/crossing.mp4
```

Check the report’s `ready` field, individual checks, warnings and revision. Verification compares source identities and the file digest, then checks decoded picture and sound against the approved timing and the progressive H.264 and 48 kHz stereo AAC-LC preset. A queued revision can differ from the current project.

To check subtitle timing as well, supply `--caption-timing timing.json` with an array of cue IDs, starts and ends in microseconds. A single entry looks like `[{"id":"opening","start_us":100000,"end_us":800000}]`. Use the cue ranges for the pinned cut. This timing check does not review spelling or meaning. Listen to the result and inspect the picture before sharing.

### Include subtitles in the picture

When the words are approved, select the caption option in **Render episode** to include them in the saved video. You can also request it when queuing a new job.

```text
liris video queue-episode-render episode.json --filename crossing-captioned.mp4 --burn-captions true --if-revision 8
```

Open the job and render as usual. Captions are fixed into the image on frames inside the approved cues. A clean version can use a separate job with the option off and an SRT or WebVTT file for selectable subtitles.

A resumed render verifies its saved work. If the video color conversion has changed, Studio and `inspect-episode-render` report that cached pictures need rebuilding. Verified audio can be reused. To make a new version of a completed movie, queue a new job with a different filename.

### Time a title to an approved cut

In Video, open **Episode cut → Graphics and diagrams**. Add a title, lower third, callout or diagram. The graphic stays editable. To connect an explanation to the words that motivated it, use a speech anchor with the clip ID and a selection of transcript word IDs. Other anchors use a source interval in a clip, a marker or output frames.

For an approved episode with at least 48 frames at revision 8, create a two-second title at 24 fps and inspect its transparent preview.

```text
liris video edit-episode-graphics episode.json --if-revision 8 --spec '{"action":"set","spec":{"id":"opening","anchor":{"kind":"output","start_frame":0,"end_frame":48},"content":{"kind":"title","title":"Last boat home"},"keys":[{"at":0,"opacity":0,"y":25},{"at":200,"opacity":1000},{"at":1000,"opacity":1000}]}}'
liris video read-episode-graphics episode.json --if-revision 9
liris video preview-episode-graphics episode.json --if-revision 9 --frame 12 --output title.png
liris video preview-episode-graphics episode.json --if-revision 9 --frame 12 --source true --media-root recordings --output frame.png
```

`--output` writes a new PNG file. Without it the preview returns a base64 PNG in `png`. With `--source true` you see the recording with the graphic over it, with the same frame, framing and pixel values as the exported movie. The preview has the size of the project unless you give an even `--width` and `--height`. The end frame is excluded. Animation time and opacity run from 0 to 1000. Placement and translation use thousandths of the picture dimensions. For diagrams, supply named nodes, optional reveal times and links by ID. Pin a graphic to keep the current output interval through a later edit. Read the resolved intervals after revising the cut, then queue a new render to include the changes.

### Use one channel style across projects

A Canvas brand kit has a stable ID, a version, three base colors and optional named colors, layouts, a font and a logo. For example, save the following in `coast.json`.

```json
{"id":"coast","version":1,"palette":{"foreground":"#fcf6e6","background":"#173e52","accent":"#f6a747"},"layouts":[{"id":"speaker","role":"lower_third","x_bp":600,"y_bp":7200,"width_bp":6000,"height_bp":1800}]}
```

Layout coordinates are measured in ten-thousandths of the picture. Pack the kit once. Preview it against the project revision before installing it.

```text
liris canvas pack-brand-kit coast-kit.json --input coast.json
liris canvas preview-brand-kit episode.json coast-kit.json --if-revision 8
liris canvas apply-brand-kit episode.json coast-kit.json --if-revision 8
liris canvas read-brand-kit episode.json
liris canvas export-brand-kit episode.json copy.json --if-revision 9
```

Use `--font` and `--logo` with `pack-brand-kit` to embed a supported font and a PNG logo. In Studio open **Brand kit** from the project menu. Select **Use channel style** when adding a graphic in Video. The equivalent graphic specification includes `"brand":{"layout":"speaker"}` for a lower third. Set a project override to keep a local color when updating the kit. The portable export contains the original kit. Project overrides stay in the project.

### Review a Sculpt insert before placing it

Open **Episode cut → Sculpt product inserts** in Video. Pick a registered Sculpt project with a saved camera, choose a view and preview the transparent image against a light or dark background. Set the first frame and the exclusive end frame, then approve the insert.

For the CLI, check the revision of both projects. Here the episode is at revision 8 and the Sculpt project is at revision 7.

```text
liris video preview-product-insert episode.json ferry.json --source-revision 7 --if-revision 8 --spec '{"render":{"source_label":"Albatross","camera":"Deck","view":"material","width":480,"height":280}}' > proof.json
```

Review the base64 PNG in `png`. Use the returned `approval` value in the placement command, keeping the render settings identical.

```text
liris video place-product-insert episode.json ferry.json --source-revision 7 --if-revision 8 --spec '{"render":{"source_label":"Albatross","camera":"Deck","view":"material","width":480,"height":280},"approval":"REVIEWED_VALUE","placement":{"id":"boat","anchor":{"kind":"output","start_frame":3,"end_frame":38}}}'
```

The episode stores the approved image. A camera or material change in Sculpt leaves that picture intact. To refresh it, preview the new revision first. Use `refresh-product-insert` with the new approval and `id` in place of `placement`. The existing interval, placement and animation stay with the shot.

### Make an editable thumbnail from a cut

Open **Episode thumbnail** in the project menu. Pick an approved output frame, choose a focal point and preview the crop. Check the full-resolution source and the small preview before creating a Photo project. Compare variants using the same frame, then render the one you want.

```text
liris photo preview-thumbnail episode.json --if-revision 8 --frame 49 --output original.png
liris photo create-thumbnail episode.json cover.json --if-revision 8 --frame 49 --spec '{"variant":"close","title":"Last boat home","crop":{"focus_x_bp":7400,"focus_y_bp":4200,"zoom_bp":17500}}'
liris photo check-thumbnail cover.json episode.json
liris photo set-thumbnail-crop cover.json --if-revision 0 --spec '{"focus_x_bp":6300,"focus_y_bp":4600,"zoom_bp":14500}'
liris photo render cover.json cover.png
```

The default canvas is 1280 × 720. Focal positions run from 0 to 10000. A zoom of 10000 fits the crop and 20000 doubles it. The new project retains its own native frame, separate title and logo layers when supplied, and the source timestamp, digest and episode revision. The original recording is required for a fresh capture. You can keep working with a saved capture after moving the recording. Use `check-thumbnail` to see whether the source and episode revision still match.

### Capture a tagged SDR original

When you use **Episode thumbnail**, the frame is decoded at its native display size. It has the colors that a video player shows. HDR recordings are refused. The saved thumbnail retains the original recording digest and presentation timestamp. Changing the focal crop changes the composition while keeping the same captured raster.

```text
liris photo preview-thumbnail cut.json --frame 7 --if-revision 5 --output original.png
liris photo create-thumbnail cut.json cover.json --frame 7 --if-revision 5
liris photo check-thumbnail cover.json cut.json --if-revision 0
```

### Build a Draw scene sequence

Open **Scenes** in Draw to add an animation scene, change its duration, duplicate it, or move it anywhere in the sequence. Select **Edit scene artwork** to add editable vector layers and local motion keys. Use **Show on stage** to check the chosen frame in the whole drawing.

```text
liris draw edit-draw-scene story.json '{"action":"create","id":"intro","name":"Intro","frames":12}' --if-revision 0
liris draw read-scenes story.json --if-revision 1
liris draw seek-scene story.json intro --if-revision 1
liris draw render story.json sequence.png --format apng --if-revision 1
```

Each scene has a zero-based local clock. The scene list shows its global start and exclusive end frame. Reordering moves the scene and its artwork as a unit. Other layers, audio and keys keep their global positions. When the global timeline continues past the sequence, the scene list reports the retained tail.

### Review a proposed cut in Studio

Open **Video → Episode cut → Review**. Search the reasons for a shot, filter by decision or lock, and pick a clip name. Use **Preview start** and **Preview end** to see an original frame and hear up to 700 ms at that edge. Previewing leaves the draft untouched. If you reject a shot covering a protected passage, check the warning and choose another range that covers it before approval.

Use the recording ID and source times from the draft for the same checks at the command line. For example, to see the first frame of a selection beginning 400 ms into `host` and listen to the following half second, set the original media root and run these commands at revision 3.

```text
liris video read-episode episode.json --if-revision 3
liris video preview-recording episode.json host --time 2/5 --output png --if-revision 3 > opening.png
liris video preview-recording episode.json host --time 2/5 --duration-ms 500 --output wav --if-revision 3 > opening.wav
```

The source time refers to the original recording. A clip can move to a different point in the episode without changing those source bounds. After accepting a choice, lock it to keep it in place during further editing. Use **Apply approved choices** once all the decisions are ready.

### Assemble a local episode folder

Open **Render episode** and choose **Package locally** on a completed job. Enter a new folder name, optionally choose a saved Photo cover, and press **Inspect package**. Review the files, omissions and blocking issues. **Export package** creates the folder beside the project. It leaves an existing destination untouched.

Use `list-episode-renders` to find a completed job. Replace `JOB_ID` with its identifier. The following example uses revision 22 of the current project and revision 0 of the saved thumbnail.

```text
liris video list-episode-renders episode.json
liris video inspect-episode-package episode.json JOB_ID Review --if-revision 22 --media-root originals --thumbnail cover.json --thumbnail-revision 0
liris video export-episode-package episode.json JOB_ID Review --if-revision 22 --media-root originals --thumbnail cover.json --thumbnail-revision 0
```

The saved render revision determines the movie, chapters, caption text and public copy. Use a thumbnail created from that same approved episode. Omit both thumbnail flags to export without a cover. Look in `manifest.json` for byte counts, SHA-256 digests and explanations of omitted files. The package includes `master.mp4`, `metadata.json`, `chapters.txt`, and available `captions.srt`, `captions.vtt` and `thumbnail.png`. Nothing is uploaded.

### Edit graphics over an approved episode

In Video, open **Episode cut → Graphics**. Choose a title, lower third, diagram or callout, then start a new graphic. Set its text, source or output frame range, placement and animation keys. Drag diagram nodes on the board or enter their coordinates. Preview a saved frame before exporting. Output intervals include the first frame and exclude the end frame.

```text
liris video edit-episode-graphics episode.json --if-revision 5 --spec '{"action":"set","spec":{"id":"arrival","anchor":{"kind":"output","start_frame":2,"end_frame":20},"content":{"kind":"title","title":"At the marsh"}}}'
liris video preview-episode-graphics episode.json --if-revision 6 --frame 7 --output arrival.png
```

The preview is a transparent PNG. Add `--source true` to see it over the recording. `preview-episode-caption` and `preview-episode-picture-hold` accept `--output` too. If another edit advances the project revision, review the latest graphic and explicitly reapply your draft.

### Reuse a channel kit through episode revisions

Apply a channel kit with an original PNG logo and optional editable font. Later edits share those assets across the project history. Undo can recover an earlier kit. A portable export carries the source kit and its embedded assets for sharing separately.

```text
liris canvas apply-brand-kit episode.json channel-kit.json --if-revision 5
liris canvas export-brand-kit episode.json copied-kit.json --if-revision 6
```

Existing projects with embedded assets reopen as before. The newer pooled project format requires a build that supports it.

### Center a dissolve on an episode cut

In Video, open **Episode cut → Review**. On an outgoing included shot, choose an even duration from 2 to 60 frames and save the dissolve to the next included shot. Both recordings need enough picture before and after the cut. Two different recordings need the same size, square pixels, BT.709 color primaries, and the same transfer: BT.709 or sRGB. A recording without a color tag counts as BT.709. For other recordings, the error names the value that must change: convert the recording first.

```text
liris video edit-episode-choice episode.json --if-revision 7 --spec '{"action":"dissolve","id":"arrival","to":"room","frames":12}'
liris video apply-episode episode.json --if-revision 8
```

The dissolve changes the picture around the saved cut. Audio, captions and the episode clock retain their existing timing. Set `frames` to `null` in the edit to remove the dissolve, then apply the reviewed choices again.

### Open a short QuickTime movie

In Video choose **Open movie**. Liris creates a new local project and embeds the decoded frames and sound. The original movie can then be moved. Multi-frame footage becomes one timed image sequence. A one-frame movie opens as a timed still. If present, the sound opens as a clip named `soundtrack` in Audio. Liris links that clip to multi-frame footage when their full source durations match within one sample frame. Other soundtracks remain independent.

```sh
liris video import review.json cut.mov --id take
liris video inspect review.json
liris video render review.json first-frame.png --frame 0
liris audio bounce review.json soundtrack.wav
liris video import picture.json - --format mov < silent.mov
```

The image layer defaults to `video`. For a movie on standard input, specify `--format mov`. Standard input otherwise expects SVG.

Use a self-contained, fixed-rate QuickTime file with one Motion JPEG video track and optional stereo 16-bit little-endian PCM at 44.1 or 48 kHz. This built-in reader rejects edit lists, rotated footage and external media references. For H.264 and AAC see the optional media tools below. Import accepts 1 to 1,024 frames, 240 million decoded pixels in total and files up to 32 MiB. Unique normalized images and the WAV asset each have a 16 MiB limit. The saved project must also fit in 32 MiB. For larger projects, export a shorter range or use a smaller artboard.

### Set the speed of a clip

In Video, select a movie clip and open **Speed and duration**. Enter a percentage and optionally enable reverse playback. Linked audio follows the picture and changes pitch by default. Select **Preserve audio pitch** to keep voices and music near their original pitch. By default, other clips and keyframes stay in place. Choose **Ripple following clips** to preview how a speed change moves later picture and sound. Changes on another client require a fresh preview.

```sh
liris video import speed-study.json cut.mov --id shot
liris video retime-clip speed-study.json shot --rate 50 --reverse true --if-revision 0
liris video lanes speed-study.json
liris video render speed-study.json slow-reverse.mov --from 0 --to 5 --if-revision 1
liris video undo speed-study.json --if-revision 1
liris video preview-edit speed-study.json '{"op":"retime_clip","id":"shot","rate":50,"ripple":true}' --if-revision 2
liris video retime-clip speed-study.json shot --rate 50 --ripple true --if-revision 2
liris video lanes speed-study.json
```

This command samples the trimmed source at a constant rate from 1 to 1,000 percent, with up to two decimal places. One retimed image sequence supports up to 1,024 frames. Pitch preservation works at 50 through 200 percent, forward or reversed. The edit aligns short, overlapping sections of audio. It can introduce artifacts in transients and very short clips. Any extra time from rounding up to a frame is silent. Variable speed and retiming linked Broadcast Wave clocks are unsupported.

```sh
liris video retime-clip speed-study.json shot --rate 125 --preserve-pitch true --if-revision 3
liris video lanes speed-study.json
liris video undo speed-study.json --if-revision 4
```

A ripple edit moves following clips and keys together. Locked tracks and tracks excluded from synchronization stay fixed, except that the selected picture and its linked audio must move as a pair. A lock on either half, a split pair or a collision can block the entire edit. Undo restores the previous timing in one step.

### Choose how to handle a partial frame

Under **Speed and duration → Duration rounding**, choose **Whole frames** and preview the timing. This rounds down and keeps at least one frame. **Round up** remains the default for a new clip. A later edit keeps the saved mode unless you specify another one.

```sh
liris video import whole-shot.json cut.mov --id shot
liris video preview-edit whole-shot.json '{"op":"retime_clip","id":"shot","rate":137.5,"duration":"whole-frames","reverse":true}' --if-revision 0
liris video retime-clip whole-shot.json shot --rate 137.5 --duration whole-frames --reverse true --if-revision 0
liris video lanes whole-shot.json
liris video retime-clip whole-shot.json shot --rate 100 --duration round-up --if-revision 1
```

For whole frames, `timing` reports the requested duration and rate, output length, source interval and applied rate. The requested rate holds through any discarded fractional tail. If the selection would play for less than one frame, the linked audio fills the one-frame minimum from within the selection. Preview reports the sample count for linked sound. The original source interval remains available for another speed edit.

### Exchange H.264 video and AAC audio

The optional codec path uses locally installed FFmpeg and FFprobe. Encoding H.264 requires a build with libx264. Put both tools on your executable search path or set `LIRIS_FFMPEG` and `LIRIS_FFPROBE` to trusted absolute executable paths before starting Liris. The status command reports discovery. It does not run either tool or check the available encoders.

```sh
liris video codec-status
```

When the tools are available, try a short excerpt from the scene above. These commands render an inclusive range of frames and a separate range of audio samples with an exclusive end.

```sh
  liris video render scene.json opening.mp4 --from 0 --to 5 --quality 90
  liris video import watch-cut.json opening.mp4
  liris video lanes watch-cut.json
  liris audio bounce scene.json opening.m4a --start 0 --end 12000
  liris audio import listen.json opening.m4a
  liris audio inspect listen.json
```

In Video, **Open movie** creates a project. **Place movie** adds footage to an existing timeline. Use **Export video** to download an MP4. In Audio, choose **Open audio** or **Place audio** for M4A and **Bounce** for AAC export. Compressed media is decoded locally. Reopening the native project does not require the codec tools.

Use self-contained, fixed-rate H.264 in MP4 or MOV, with 8-bit 4:2:0 SDR picture, square pixels and no rotation. Video import accepts up to 1,024 frames, 240 million pixels and 32 MiB. MP4 output needs even dimensions. Movie audio uses stereo AAC-LC at 44.1 or 48 kHz. M4A also accepts mono. To read compressed movie bytes on standard input, specify `--format mp4`. For native exchange without these tools use Motion JPEG MOV and PCM WAV.

### Keep sound with the picture

Select an image sequence in Video and look under **Layer timing** for **Linked audio**. Trimming, moving, slipping, rolling or sliding the picture also changes its linked sound. A split creates a second linked pair. The new audio clip takes the new layer ID. The outside fades stay at the two ends. Undo restores both picture and sound together.

Try this on the three-frame movie above. Unlinking keeps both clips in place. Linking checks the existing positions and the full source durations.

```sh
liris video unlink review.json take
liris video link review.json take soundtrack
liris video split-layer review.json take ending --frame 1
liris video preview-edit review.json '{"op":"roll","left":"take","right":"ending","frames":1}'
liris video roll review.json take ending --frames 1 --if-revision 3
liris video inspect review.json
```

In the preview, `layers` uses video frames and `audio` gives each affected clip’s timeline start, source offset and length in sample frames. Inspect `audio.clips[].linked_layer` to find the current pairs. Use the preview revision when saving an edit.

Choose **Unlink** before changing the frame rate, editing sound timing separately or deleting either member. Gain, mute and fades still work in Audio. A lock on either member protects timing for both. To link again, align the start, source offset and length to the picture and select the clip in **Linked audio**. A sequence accepts one matching clip. Linking never moves audio to fit.

### Ripple trim a shot

To tighten the cut above, remove one frame from the end of `take`. The next shot and its sound move one frame earlier. The preview shows the old and new timeline lengths in `timeline`, along with the affected `layers` and `audio`.

```sh
liris video preview-edit review.json '{"op":"ripple","id":"take","edge":"out","frames":-1}'
liris video ripple review.json take --edge out --frames -1 --if-revision 4
liris video undo review.json
```

In Video, select a sequence and choose **Footage edits…** then **Ripple**. On the **In** edge, positive frames trim the beginning and negative frames restore earlier footage. The shot stays at the same timeline start. On the **Out** edge, negative frames trim the end and positive frames extend it. Check `applied_frames` before saving. Liris limits the change to available footage and keeps at least one frame.

By default, timed layers starting at or after the original edge move with their keys and linked sound. Independent audio starting there or later moves too. Saved tracks can stay fixed. Liris preserves timeline padding. A trim that would remove part of another participating layer or audio clip is refused. Locked items and keys that would fall outside the timeline can also block the edit.

### Place a movie in the current project

Use **Place movie** in Video to add a shot to an existing timeline. Choose **Append** to start at the end, **Use playhead** to start at the current frame or enter a frame number. To use part of the movie, choose **Excerpt** and enter the first and last source frames. Both are included. Frame numbers start at zero.

The example below appends the last two frames of the three-frame movie to the edit above. The second command overlays the same movie without sound starting at frame 1.

```sh
liris video place-mov review.json reprise cut.mov --start 3 --from 1 --to 2 --if-revision 6
liris video place-mov review.json overlay cut.mov --start 1 --silent
liris video inspect review.json
liris video undo review.json
```

Placement selects a new top layer at native size in the upper left. The timeline grows to fit. Existing shots stay in place and their sound mixes with the new clip. A multi-frame movie keeps its full source for later trims and slips, even when you place just one frame. Use a unique ID for the layer and its linked audio clip. Undo removes both together.

The movie must match the timeline frame rate. For example, 29.97 and 30000/1001 are different rates. An included soundtrack must match the project sample rate and line up with the full video within one sample frame. For incompatible timing or sound from a one-frame movie, choose **Place without audio** or use `--silent`. The same QuickTime format and file limits apply. Use `-` for standard input.

### Mark a chapter or frame range

In **Video → Markers**, choose a point, chapter or range. Select a marker to jump to it or edit its text. In Studio, set **Last frame** to the last included frame. The CLI and CSV use an exclusive end. A range starting at 12 and ending at 16 covers frames 12 through 15.

```sh
liris video new cues.json --width 320 --height 180
liris video set-timeline cues.json --fps 24 --frames 32
liris video add-marker cues.json beacon --kind point --start 3 --name Beacon --comment 'First view' --color '#30a68d' --if-revision 1
liris video add-marker cues.json pier --kind range --start 12 --end 16 --name 'Pier review' --if-revision 2
liris video set-marker cues.json beacon --kind chapter --name 'Beacon chapter' --if-revision 3
liris video list-markers cues.json --if-revision 4
liris video next-marker cues.json --frame 3 --if-revision 4
liris video previous-marker cues.json --frame 12 --if-revision 4
liris video export-markers cues.json cues.csv --if-revision 4
liris video delete-marker cues.json beacon --if-revision 4
liris video undo cues.json --if-revision 5
```

Up to 128 markers keep their absolute frame positions through clip edits and changes of frame rate. Multiple markers may start together. Navigation jumps to the next distinct start. Move or remove markers outside a proposed shorter timeline first. CSV export protects existing files and accepts `-` for standard output.

### Read the timeline lanes

Open **Timeline lanes** in Video to see the timed picture layers and audio clips together. Click a shot or its linked sound to seek and select the picture. Clicking an independent sound or a gap only moves the playhead. Use the left and right arrow keys to focus adjacent clips in a lane and press Enter to go to the first frame of a clip. Use **Zoom** to inspect short clips.

```sh
liris video lanes review.json
liris video lanes review.json --if-revision 9
```

The CLI returns `video` and `audio` arrays from the same saved revision. Use the item IDs for edits. By default, lane numbers are calculated from overlaps and can change when clips move. Higher video lanes appear above lower ones. Untimed artwork stays in the Layers panel. The CLI includes audio beyond the video duration. Studio shows only the visible time range.

For example, a clip with `start` 3 and `end` 5 covers frames 3 and 4. The same exclusive-end convention applies to `source_in` and `source_out` for sequences, and to `sample_start` and `sample_end` for audio. The sound's `offset` counts sample frames from the start of its source. For linked sound, `linked_layer` identifies the picture. Independent clips round outward to the frames they touch. Use sample positions for precise audio edits.

### Trace source frames and repeated footage

In **Video → Timeline lanes → Source frames**, choose a clip and a zero-based timeline frame, then select **Match frame**. The dialog shows the original sampled frame before effects and compositing. Use **Find timeline uses** with an original source frame number to see every active occurrence, including repeated samples within a slow clip. Choose a range to move the playhead without saving an edit.

Choose **List reused frames** to find ranges drawn from the same source frame in two or more clips. **Show reused ranges in timeline lanes** marks those ranges without changing the project. Saved hidden clips are included.

```text
liris video match-source-frame edit.json take 14 --if-revision 8
liris video reverse-match-source-frame edit.json take 12 --if-revision 8
liris video list-duplicate-frames edit.json --if-revision 8
liris video render-source-frame edit.json take 14 --if-revision 8 > original.png
```

CLI ranges use an inclusive start and exclusive end. The source key uses the entire ordered manifest of original image assets, so one shared image alone cannot match unrelated footage. Identical complete manifests share a key. Ordinary trimmed, retimed and reversed image sequences and supported imported movies are included. Static or generated images, grouped and nested footage, and multicamera programs do not have an editable source mapping here. Each timeline scan allows up to 256 clips, 128,000 active frames and 4,096 ranges.

### Move to a cut or a clip boundary

In Video, choose **Navigate** and select a target track. Use Up or Down for the preceding or following edit. Hold Shift to search all tracks. Left and Right step by one frame, or five with Shift. Home and End visit the timeline boundaries. Shift+Home and Shift+End visit the first and last included frames of the selected clip.

```sh
liris video new seek-cuts.json --width 240 --height 140
liris video apply seek-cuts.json '[{"op":"set_timeline","fps":24,"frames":48},{"op":"create","kind":"rectangle","id":"day","x":0,"y":0,"width":240,"height":140,"fill":"#7cb9ce"},{"op":"set_span","id":"day","start":0,"end":24},{"op":"create","kind":"rectangle","id":"dusk","x":0,"y":0,"width":240,"height":140,"fill":"#773568"},{"op":"set_span","id":"dusk","start":24,"end":48}]'
liris video seek seek-cuts.json --from 12 --to next-edit --track video-1 --if-revision 1
liris video seek seek-cuts.json --from 24 --to clip-end --clip video:dusk --if-revision 1
liris video seek seek-cuts.json --from 47 --to end --if-revision 1
```

`seek` returns a position, preview frame and any matching clip edges. The first example finds the cut at frame 24. The last picture in the second clip is frame 47. The timeline ends at position 48, where the preview stays on frame 47. Edit searches are strictly directional and stay put if no edge is found. Pass comma-separated track IDs for targeted searches and use `previous-edit-all` or `next-edit-all` to include all tracks. Seeking leaves the saved document and the other editor's playhead unchanged.

### Reuse a mixer strip preset

In **Audio → Mixer**, choose the saved channel, expand **Mixer strip preset**, and download the saved strip. Select a destination, choose the JSON file and preview the changed settings before applying. Changes to the project require a new preview. Undo restores the preceding strip.

```text
liris audio export-mix-strip source.json audio:audio-1 --if-revision 7 > strip.json
liris audio inspect-mix-strip strip.json
liris audio preview-mix-strip target.json bus:room strip.json --if-revision 2
liris audio apply-mix-strip target.json bus:room strip.json --if-revision 2
```

Presets carry static gain, pan, low-pass, echo, and ordered built-in inserts with bypass settings. The receiving channel keeps its routing, sends, automation, sidechain, clip assignments, mute and solo. Existing automation can still override the transferred static values. A source with a sidechain cannot be exported. Portable strips do not contain native plug-in state.

### Lower a track when another plays

In **Mixer**, select the track to turn down. Open **Sidechain ducking** and choose a **Key input**. Set a threshold and ratio, then choose **Apply mix**. With a voice as the key, quiet passages let the music return to its usual level.

Here the bass briefly drops when the kick plays. Listen to the two bounces. The kick still controls the bass in the second one, even though the kick itself is silent.

```sh
liris audio new duck.json
liris audio add-pattern duck.json pulse --name Kick
liris audio add-note duck.json pulse kick --voice kick --start 96
liris audio add-pattern duck.json music --name Bass
liris audio add-note duck.json music root --voice bass --key 45 --start 0 --length 360
liris audio place-pattern duck.json bed --pattern music --start 0 --track 0
liris audio place-pattern duck.json beat --pattern pulse --start 0 --track 1
liris audio set-mix-track duck.json beats:1 --sidechain '{"key":"beats:2","threshold_db":-24,"ratio":4,"attack_ms":4,"release_ms":180}' --if-revision 6
liris audio bounce duck.json together.wav --bit-depth 16
liris audio set-mix-track duck.json beats:2 --output none --if-revision 7
liris audio bounce duck.json bass-only.wav --bit-depth 16
liris audio set-mix-track duck.json beats:1 --sidechain off --if-revision 8
```

The key can be an audio track, a Beats track or a bus. The detector follows the key's peak after its effects and fader. **Attack** controls how quickly the level falls. **Release** controls how quickly it comes back. Set the key output to **Disconnected** to keep only the control signal. Muting the key also mutes that signal. A track cannot drive itself, even through another bus.

### Split a stereo track into mono tracks

In **Audio → Mixer**, select a stereo track and open **Split stereo to mono**. Name the two destinations, preview their placements, and choose **Split into mono tracks**. The left copy is panned hard left and the right copy hard right. The stereo source and its clips stay available on a muted track. One Undo restores the prior mix and track layout.

```sh
liris audio preview-split-mono session.json audio-1 voice-left voice-right --if-revision 4
liris audio split-track-mono session.json audio-1 voice-left voice-right --if-revision 4
```

Each new mono WAV retains its raw channel samples and bit depth. Clip placement, source offsets, fades, clip gain and clip mute are preserved. Both tracks receive the original gain lane. Solo transfers to both outputs when the original was soloed. This workflow requires a centered, direct-master stereo track and refuses muted or locked source tracks, locked or linked clips, incompatible source metadata, and source effects, sends, pan automation or sidechains. The normal mono pan law still applies during mixing. Unmuting the stereo original while listening to both copies adds the original signal again.

### Print a wet track and retain the editable source

In **Audio → Mixer**, select a saved Audio track and open **Print wet track**. Preview the proposed clip, tail and output before printing. The new stereo float32 track carries the direct output and post-fader sends. The original is muted and retains its editable clips, automation and inserts. Solo, if active, moves to the print. Undo restores the original tracks and settings.

```text
liris audio preview-track-print session.json audio-1 wet-track wet-clip --name 'Wet dialogue' --if-revision 5
liris audio print-track session.json audio-1 wet-track wet-clip --name 'Wet dialogue' --if-revision 5
```

The finite source-strip tail is included automatically. An optional larger tail extends the new clip. Bus and master effects stay live, so their downstream tails can require a longer bounce range. Prints use built-in finite processing. Source sidechain dependencies, pre-fader sends, active rectifier history, linked or Video timelines and prints above the WAV source limit are refused.

### Save and organize tracks

In Video, open **Timeline lanes**, choose **Tracks**, then **Save tracks**. This saves the current layout. You can now click a track heading to rename or reorder the track, move clips between tracks of the same kind, or create an empty track. Saving the layout is undoable.

```sh
liris video new tracks.json --width 640 --height 360
liris video set-timeline tracks.json --fps 24 --frames 72
liris video create tracks.json rectangle banner --x 20 --y 30 --width 360 --height 70 --fill '#7e4854'
liris video set-span tracks.json banner --start 12 --end 48
liris video save-tracks tracks.json
liris video add-track tracks.json titles --kind video --name Titles
liris video move-to-track tracks.json banner titles
liris video set-track tracks.json titles --name 'Opening titles' --position 1
liris video remove-track tracks.json video-1
liris video lanes tracks.json
```

The saved `tracks.video` and `tracks.audio` arrays in `lanes` and `inspect` include empty tracks. Each clip’s lane is its track’s position, starting at 1. Use the stable track ID for edits. Each kind supports up to 128 tracks. Names can contain up to 80 characters. Use `--kind audio` to add a sound track.

The destination track determines whether `move-to-track` moves a timed layer or a sound clip. Their timing and links stay intact. Higher video track numbers paint above lower ones. An edit that would overlap clips on the same track fails. Move grouped pictures out of their group before changing their track. Remove only empty tracks. A sound clip outside the visible timeline still occupies its track.

Saved track names and empty tracks stay in the project. OpenTimelineIO and Final Cut Pro XML exports calculate compact lanes from picture stacking and sound timing.

### Control saved track output

Open **Timeline lanes**, then **Tracks** and select a saved track. Switch **Enable picture output** on a picture track, or set **Mute audio track** and **Solo audio track** on an Audio track. Review the proposed output settings before applying. Track output leaves individual clip visibility, locks and timing intact. Unlock a track before changing its output.

```text
liris video lanes scene.json
liris video preview-edit scene.json '{"op":"set_track","id":"video-2","enabled":false}' --if-revision 8
liris video set-track scene.json video-2 --enabled false --if-revision 8
liris video preview-edit scene.json '{"op":"set_track","id":"audio-2","solo":true}' --if-revision 9
liris video set-track scene.json audio-2 --solo true --if-revision 9
```

Mute and solo share the saved Audio mixer settings. A muted soloed track stays silent, and other sources stay suppressed while a solo is active. Export finished frames, a video or a WAV mix to carry the resulting output. Editable exchange reports when it cannot preserve the settings.

### Protect a track or hold its position

In **Timeline lanes**, click a saved track heading. **Lock track** protects its clips. Clear **Follow ripple edits** to hold that track in place while trimming other tracks. Choose **Save track** to apply the settings.

```sh
liris video set-track tracks.json titles --sync-lock false
liris video set-track tracks.json titles --locked true
liris video lanes tracks.json
liris video set-track tracks.json titles --locked false --sync-lock true
```

You can also pass these flags to `add-track`. New tracks start unlocked with `sync_lock` enabled. In `lanes`, check the clip’s own `locked` flag and its inherited `track_locked` flag. A missing `track_locked` means false. Unlocking a track preserves separate locks on individual clips.

A ripple always moves later clips on the edited picture track and its paired sound track. Both tracks must be unlocked. A locked track holds still during other ripple edits. If different track settings would move only one half of a linked pair, the edit fails. Give both tracks the same settings or unlink the pair first. A stationary clip at the end can keep the timeline from shrinking.

### Move or trim a shot in the lanes

Drag the middle of a picture clip to move it with its keys. Drag either edge to change the visible range while keeping the keyframes in place. The preview shows where the picture and linked sound will land. Release to save a valid change or press Escape to cancel. One undo restores the prior timing and selection. You can also type frame numbers in **Layer timing**.

Preview the change before saving it from the CLI. This example moves the two-frame shot in the previous example one frame earlier, then previews a shorter version. Other shots keep their timing. Overlaps need separate lanes.

```sh
liris video preview-edit review.json '{"op":"move_span","id":"reprise","start":2}' --if-revision 9
liris video move-span review.json reprise --start 2 --if-revision 9
liris video preview-edit review.json '{"op":"set_span","id":"reprise","start":2,"end":3}' --if-revision 10
```

Each preview reports the saved revision, the before and after ranges, the signed frame shift for keys in `layers[].key_shift` and any linked sound changes. The requested range must fit the timeline and available footage. A trim keeps at least one frame. If a key would move outside the timeline or a linked clip is locked, the edit fails.

### Switch cameras without cutting the recorder

Choose **Multicam** in Video. Set a frame range, choose timed picture layers and enter the source frame that lines up with the program start for each angle. Select a continuous recorder clip already in the mix. Choose a frame and click a camera to insert or replace a cut. The sources stay in the project. Removing the program restores them.

This example uses the earlier silent movie twice with different offsets to demonstrate synchronization. The second angle starts four source frames ahead. One grade applies only from frame 6 through frame 14.

```sh
liris video new switch.json --width 144 --height 96
liris video set-timeline switch.json --fps 12 --frames 24
liris video place-mov switch.json day silent.mov --silent
liris video place-mov switch.json night silent.mov --silent
liris audio place switch.json recorder scene.wav --start 0
liris video create-multicam switch.json program --start 0 --end 20 --angle day:0 --angle night:4 --audio recorder
liris video switch-angle switch.json 6 night --if-revision 5
liris video switch-angle switch.json 15 day --if-revision 6
liris video set-multicam-grade switch.json --frame 6 --exposure -0.6 --contrast 10 --saturation 70
liris video read-multicam switch.json
liris video render switch.json program.mov --from 0 --to 19 --audio auto
```

The program end is exclusive. A movie export includes its last requested frame. Use `set-multicam-angle` to correct sync and `set-multicam-grade --angle` or `--frame` to grade a whole camera or one cut. Offsets must cover every active frame of the angle. When the project changes, review the new revision before saving.

A centered mono recording starts at −3 dB per channel. For a unity-gain dual-mono copy of a recording at its original level, use `liris audio set-clip switch.json recorder --gain-db 3`. Check the combined level if other clips play at the same time. Export a rendered movie to carry the cuts and grades. Editable OTIO, FCPXML and vector Lottie exchange do not carry a live multicamera program.

### Bring in selected AAF tracks

Choose **Projects → Import AAF** in Video or Audio. Pick a composition, select the tracks you need and provide the indicated files for linked media. The inspector lists unsupported cuts by track. Choose a new project or place the tracks in the current timeline. After a concurrent edit, review the updated revision before placing.

For a file named `editorial.aaf`, start with `liris video read-aaf editorial.aaf` or `liris audio read-aaf editorial.aaf`. Use the returned track IDs and source IDs. For example, if track 4 contains only embedded sound, run `liris audio import-aaf cue.json editorial.aaf --tracks 4`. To place it one second into a 48 kHz project at revision 6, run `liris audio place-aaf cut.json editorial.aaf --tracks 4 --offset-samples 48000 --if-revision 6`. For picture tracks, use `liris video place-aaf` and `--offset-frames`.

Pass `--composition ID` when needed and repeat `--media SOURCE-ID=FILE` for every selected external source. Liris never opens embedded file paths or URLs. Supported inputs include flat cuts, 16-bit or 24-bit mono or stereo PCM at a common 44.1 or 48 kHz, and explicitly mapped Motion JPEG MOV pictures in Video. The AAF and the selected media each have a 24 MiB limit.

### Send picture cuts and sound through AAF

In Video or Audio open **Projects → Export AAF**. Review the saved tracks, source count and any settings that will be lost. Video writes a ZIP containing `timeline.aaf` and the accompanying MOV files. Sound is embedded PCM by default. Use **Link WAV files in the ZIP** for separate WAV sources. Keep the extracted media directory next to the AAF when opening it in a different editor.

```sh
liris video import take-aaf.json cut.mov --id shot
liris video read-aaf-export take-aaf.json --linked-audio
liris video export-aaf take-aaf.json take.aaf.zip --linked-audio --allow-loss
liris video read-aaf take.aaf.zip
liris video import-aaf reshoot.json take.aaf.zip --tracks 2,3
liris audio read-aaf-export take-aaf.json
liris audio export-aaf take-aaf.json soundtrack.aaf --allow-loss
liris audio read-aaf soundtrack.aaf
liris audio import-aaf return-audio.json soundtrack.aaf --tracks 2
```

In this example, `--allow-loss` permits the split between linked picture and sound edits. The sample offsets and trims remain. Check the report before enabling it for other projects. Use `--if-revision` to pin both inspection and export to the same revision. Only straight cuts from supported sources can be exported. Render unsupported layers or effects first. Video picture sources are re-encoded as opaque Motion JPEG.

### Send an editable timeline to another editor

In Video open **Export** and choose **OpenTimelineIO (ZIP)**. This packages the whole saved timeline, including cuts, gaps and separate sound clips. Unzip the package and open `timeline.otio` in an editor that supports OpenTimelineIO. Keep the `media` folder beside it.

```sh
liris video export-otio review.json edit.otio.zip --if-revision 10
```

**Check the full footage before sharing.** Anyone with the ZIP can see and hear unused frames and samples around your cuts. Each distinct source in the current edit is included once. Picture sources are recompressed as silent Motion JPEG movies. Sound sources are normalized WAV files. Undo history stays out of the package.

Use visible, opaque image sequences that match the project size at the origin. Straight cuts and overlapping tracks are supported. Remove transforms, animation, vector artwork, fades, gain changes and muted clips before exporting. Keep all sound inside the timeline. Across all full sources, stay within 600 picture frames and 240 million pixels. The timeline can have up to 4,096 picture and sound clips combined. Each movie must fit in 32 MiB and the ZIP in 64 MiB. Use `-` as the destination for binary output on standard output.

### Open an OpenTimelineIO package

Choose **Open timeline ZIP** in Video and select a ZIP to start a new project. The project embeds the media, so you can move the ZIP after import. Try trimming or slipping a shot to reveal frames outside the original cut.

```sh
liris video read-timeline edit.otio.zip
liris video import reopened-edit.json edit.otio.zip
liris video lanes reopened-edit.json
liris video import streamed-edit.json - --format otio < edit.otio.zip
```

To bring a supported edit back from another editor, put `timeline.otio` and the `media/` folder at the root of the ZIP. Include only referenced media. Use relative paths such as `media/take.mov` or `media/music.wav`. Use simple filenames with letters, digits, periods, underscores or hyphens.

A video track uses the pictures from a Motion JPEG movie. An audio track can reference either a WAV file or the stereo PCM16 soundtrack inside a movie. A video reference alone keeps the shot silent. Keep the link metadata if you want timing edits to affect both clips. Without an explicit link the sound remains independent, even when both tracks use the same file.

Liris reads the frame size, frame rate and sample rate from the referenced media. Any timeline settings must agree. Use the same size and frame rate for all picture sources and a single sample rate for sound, either 44.1 or 48 kHz. Liris reads straight cuts, gaps and linked or independent sound. Picture edits must land on whole frames. Enabled effects, transitions, markers and external files are unsupported.

Liris embeds the full sources and rebuilds lanes from overlaps. Track names and empty tracks are omitted. A ZIP and its expanded contents can each be up to 64 MiB. The decoded media must fit the same limits as ordinary movie and WAV imports, including the 32 MiB saved project limit.

### Send an edit as Final Cut Pro XML

In Video choose **Export** and select **Final Cut Pro XML (ZIP)**. Unzip the file and keep `timeline.fcpxml` beside its `media/` folder. Open the XML in an editor that supports FCPXML 1.10. This example uses the same saved edit as the OpenTimelineIO example.

```sh
liris video export-fcpxml review.json edit.fcpxml.zip --if-revision 10
```

**The ZIP includes full untrimmed media.** Check the unused footage and sound before sharing. Liris recompresses picture sources as Motion JPEG movies and includes linked sound in those movies as 16-bit stereo PCM. Independent sound stays in normalized WAV files. If the same pictures have different linked soundtracks, the package can contain more than one movie.

The first video lane in the compact export forms the primary storyline. Overlays and independent sound attach to it at their timeline positions. The XML includes gaps to the end of the saved timeline. Some editors shorten the timeline to the last piece of media. The same straight-cut restrictions and size limits apply as for OpenTimelineIO.

### Open a Final Cut Pro XML package

Choose **Open timeline ZIP** in Video to create a project from the archive. You can trim, move and split the imported shots. The full sources travel with the project.

```sh
liris video read-timeline edit.fcpxml.zip
liris video import reopened-story.json edit.fcpxml.zip
liris video lanes reopened-story.json
liris video import streamed-story.json - --format fcpxml < edit.fcpxml.zip
```

Use a ZIP with one `timeline.fcpxml` at the root and only the referenced MOV and WAV files in `media/`. Liris identifies the format of a ZIP file by the timeline inside. To bring an edit from another editor, change any absolute media references to relative paths such as `media/take.mov` before packing. Liris never opens files outside the ZIP to locate media.

Use one FCPXML 1.10 sequence starting at zero with straight cuts, gaps and clips connected to the primary storyline. A movie with sound imports as a linked pair by default. Video-only cuts stay silent. Separate WAV clips keep their own timing. Picture must match the sequence dimensions and rate. The same media and size limits apply as for OpenTimelineIO. Transitions, nontrivial transforms and effects are unsupported.

### Review nested edits

Run `liris video read-timeline` with an OpenTimelineIO or Final Cut Pro XML ZIP before import. Supported nested stacks and compound clips can become individual cuts. The report describes this change. To accept it, add `--allow-loss` to `liris video import` or check **Open nested timelines as individual cuts** in Studio.

Liris uses the child source range and the parent cut to determine visible frames and audio samples. Links between matching clips survive. The new project keeps the source media for later trims. Export writes a flat sequence. Keep the original ZIP for the nested structure. Use matching formats and rates across the sequences. Import stops on reference cycles, mismatched rates or more than eight levels of nesting.

## Prepare a paper stencil in Sculpt

Open **Stencil** to import closed SVG outlines. For a high-contrast image, use **Trace image** or `liris sculpt trace-stencil paper.json silhouette.png --threshold 128 --dpi 96`. Check the size in millimetres before moving contours or editing points. Importing a replacement requires explicit consent.

This compass uses six sheets. **Prepare sheets** shows the stock layout and the geometry on each sheet. Select sheet 2 and turn on **Show dry-run travel** to inspect movement between paths.

```sh
printf '%s\n' '<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="52mm" viewBox="0 0 80 52"><path fill-rule="evenodd" d="M40 3 L44 16 L55 11 L50 22 L63 26 L50 30 L55 41 L44 36 L40 49 L36 36 L25 41 L30 30 L17 26 L30 22 L25 11 L36 16 Z M40 20 L46 26 L40 32 L34 26 Z"/><path d="M10 17 L12 24 L15 26 L12 28 L10 35 L8 28 L4 26 L8 24 Z M70 17 L72 24 L76 26 L72 28 L70 35 L68 28 L65 26 L68 24 Z"/></svg>' > compass-source.svg
liris sculpt import-stencil compass.json compass-source.svg
liris sculpt read-stencil compass.json
liris sculpt export-stencil compass.json compass.svg
liris sculpt set-stencil-production compass.json --kerf 0.4 --tile-width 36 --tile-height 30 --overlap 5 --registration true --if-revision 0
liris sculpt read-stencil-production compass.json --sheet 2
liris sculpt export-stencil-sheet compass.json compass-2.svg --sheet 2 --if-revision 1
liris sculpt export-stencil-sheet compass.json compass-2.dxf --sheet 2 --if-revision 1
liris sculpt dry-run-stencil compass.json --sheet 2 --if-revision 1 > route.json
```

Kerf is the full width of material removed, from 0 to 5 mm. Positive offsets can join nearby regions and close narrow holes. Inspect the topology report. To preserve regions and very small openings separately, use `--kerf-mode separate`. Check each sheet for open paths at the edges. The overlap must be smaller than both stock dimensions. Plans are limited to 128 sheets.

The JSON dry run lists travel and cut lengths in millimetres. Coordinates start at the top left of each sheet, with positive Y down. DXF uses positive Y up. These commands produce local files only.

### Review every prepared stencil sheet

In **Sculpt → Stencil → Prepare sheets**, open **All sheets**. Choose the wrapping columns and **Review sheet map**. The overview shows the stock boundaries, cuts, registration marks and overlap guides for automatic sheets and assigned manual mats. Use a numbered button in the list to review that individual sheet.

```text
liris sculpt read-stencil-sheet-map stencil.json --columns 2 --if-revision 4
liris sculpt export-stencil-sheet-map stencil.json sheet-map.svg --columns 2 --if-revision 4
```

Each sheet keeps its local millimetre coordinates and common scale. Column wrapping changes only the overview layout. Open-path summaries count two endpoints per open path. A corner contributes to both of its sides. Download the map as a review SVG and use the individual sheet exports for cut geometry. Export requires the reviewed revision and a new filename.

### Make a colored stencil print proof

In **Sculpt → Stencil → Print proof**, choose US Letter or A4, set the DPI and review the page with the source centered or at an explicit top-left position in millimetres. Choose a default fill and override individual pieces as needed. Select **Preview print proof**, confirm the position and download the density-tagged PNG. Print at actual size (100%) for hand alignment. The optional marks are manual guides.

```text
liris sculpt read-stencil-print-proof stencil.json --spec '{"paper":"letter","dpi":50,"bleed_mm":1.4,"marks":true,"default_color":"#984621"}' --if-revision 0
liris sculpt export-stencil-print-proof stencil.json proof.png --spec '{"paper":"letter","dpi":50,"bleed_mm":1.4,"marks":true,"default_color":"#984621"}' --if-revision 0
```

The proof retains the saved artwork’s original size and positions. A 4 mm page margin must contain the artwork, bleed and marks. Bleed can shrink holes and bridge narrow gaps, so review them before downloading. Kerf compensation, tiling, mats and cutting devices remain separate. Export requires the reviewed revision and a new filename.

### Print a manual stencil alignment sheet

Open **Stencil → Manual registration** to review a printable sheet with the original outlines and three manual alignment marks. **Download registration SVG** saves the current review. Print at **Actual size (100%)**. On a 90 × 60 mm original, the 12 mm inset produces a 114 × 84 mm sheet.

```text
liris sculpt inspect-stencil-registration stencil.json --if-revision 3
liris sculpt export-stencil-registration stencil.json registration.svg --if-revision 3
```

The SVG is a manual paper guide. Use **Prepare sheets** for kerf, tiling and cut layouts. The registration preview and export share the original outline geometry and keep the project unchanged. A newer revision requires a refreshed preview. The CLI requires a fresh SVG destination or a dash for stdout.

### Repeat or mirror stencil pieces

Open **Stencil → Place copies** and choose the whole pieces to repeat or reflect. **Review placement** shows the original outlines, proposed copies, their millimetre bounds and new piece IDs. **Apply placement** makes one undoable edit.

```text
liris sculpt preview-stencil-placement stencil.json --pieces contour-1,contour-3 --axis horizontal --count 2 --gap 5 --if-revision 3
liris sculpt apply-stencil-placement stencil.json --pieces contour-1,contour-3 --axis horizontal --count 2 --gap 5 --if-revision 3
liris sculpt preview-stencil-placement stencil.json --pieces contour-1 --mirror left --gap 4 --if-revision 4
```

Array count includes the original selection. Horizontal arrays extend right, vertical arrays extend down, and a reflected copy can go left, right, above or below. Sheet coordinates use a top-left origin. Above decreases Y and below increases Y. The gap is measured between the group bounds and the copy bounds in millimetres. Holes, curve geometry and original piece identities carry through. New copies use automatic stock. Existing mat assignments stay in place. The original sheet and current production limits must accommodate the proposed copy.

Select up to 16 pieces. One edit can add up to 96 pieces, with an array count from 2 through 32 and a nonnegative gap. Use **Read stencil** or **Prepare sheets** to find current whole-piece IDs.

### Assign whole stencil pieces to named mats

Open **Sculpt → Modeling → Stencil → Prepare sheets**, then expand **Manual mats**. Create a named mat with its stock width and height, preview it, and apply. Choose a piece and destination. Preview placement and stock fit before applying. Pick **Automatic** to release a piece. Remove a mat after releasing its pieces.

```text
liris sculpt read-stencil-production paper.json
liris sculpt set-stencil-mat paper.json --mat blue-stock --width 70 --height 45 --if-revision 0
liris sculpt preview-stencil-mat paper.json --piece contour-1 --mat blue-stock --if-revision 1
liris sculpt assign-stencil-mat paper.json --piece contour-1 --mat blue-stock --if-revision 1
liris sculpt read-stencil-production paper.json --if-revision 2
```

Piece IDs represent entire silhouettes, including their holes. Occupied manual mats appear after the automatic sheets. Use the reported sheet number at the current revision to export SVG, DXF or dry-run travel. Manual packing uses whole pieces without rotating them. A piece or assignment that exceeds stock is rejected before saving. Empty manual mats remain saved without emitting cuts. Undo restores the previous assignment or mat definition.

## Draft a dimensioned shape in Sculpt

Choose **Sculpt → Drafting** to work in millimetres, centimetres or inches. Draw a rectangle and place a circle by snapping to a corner. Named dimensions can drive lengths and offsets. Use the inspector to set values, inspect a live connection or export an SVG with physical dimensions.

```sh
liris sculpt new-sketch bracket.json --unit mm
liris sculpt add-sketch-layer bracket.json holes --name "Mounting holes" --color '#087d78'
liris sculpt add-dimension bracket.json width --value 80
liris sculpt add-sketch-entity bracket.json body --layer drawing --geometry '{"kind":"rectangle","origin":[0,0],"width":{"dimension":"width"},"height":45}'
liris sculpt add-sketch-entity bracket.json hole --layer holes --geometry '{"kind":"circle","center":{"entity":"body","feature":"bottom-right","offset":[-8,8]},"radius":3}'
liris sculpt snap-sketch bracket.json --x 79.9 --y 0.1 --tolerance 0.5
liris sculpt set-dimension bracket.json width --value 96 --if-revision 4
liris sculpt read-sketch bracket.json --if-revision 5
liris sculpt export-sketch bracket.json bracket.svg --if-revision 5
```

The hole moves from (72, 8) to (88, 8) when the width changes. Positive Y points up. The input unit controls numeric literals. Solved geometry is in millimetres. The SVG retains hidden layer groups and converts Y for display. Keep the project for editable dimensions and snaps. Use `init-sketch` on an existing project. The sketch solver follows explicit dependencies and rejects cycles. It does not solve arbitrary simultaneous constraints.

### Make a parallel or concentric copy

Choose **Offset** in the drawing controls for a sketch. Select a line, circle, arc or axis-aligned rectangle, name the new entity and enter the distance. Click a point on the desired side of the drawing or enter the coordinates, then preview and apply.

```sh
liris sculpt new-sketch offset-ring.json --unit mm
liris sculpt add-sketch-layer offset-ring.json allowance --name Allowance --color '#285b84' --if-revision 0
liris sculpt add-sketch-entity offset-ring.json rim --layer drawing --geometry '{"kind":"circle","center":[36,32],"radius":20}' --if-revision 1
liris sculpt preview-sketch-offset offset-ring.json --spec '{"source":"rim","id":"bore","distance":3,"side":[36,32],"layer":"allowance"}' --if-revision 2
liris sculpt apply-sketch-offset offset-ring.json --spec '{"source":"rim","id":"bore","distance":3,"side":[36,32],"layer":"allowance"}' --if-revision 2
liris sculpt export-sketch offset-ring.json offset-ring.svg --if-revision 3
```

The point inside the rim gives a second circle of radius 17. The new geometry is independent. Distances and side coordinates use the saved sketch unit. Preview coordinates use millimeters. Leave out `layer` to use the source layer. Both layers must be visible and unlocked. A point on the boundary or an offset that would collapse a shape is refused.

### Save and restore sketch layer states

In **Sculpt → Drafting → Sketch layers → Layer states**, name and save the current visibility, RGB colors and geometry locks. Later, choose the state and preview its restore. Review the affected layers and any missing or newly added layers, then select **Restore reviewed layers**. Undo restores the prior settings. Rename, replace or delete saved states in the same dialog.

```sh
liris sculpt save-sketch-layer-state bracket.json issue --name 'Issue drawing' --if-revision 4
liris sculpt read-sketch-layer-states bracket.json --if-revision 5
liris sculpt preview-restore-sketch-layer-state bracket.json issue --if-revision 7
liris sculpt restore-sketch-layer-state bracket.json issue --if-revision 7
```

A state matches original native layer IDs. A deleted layer stays missing even if its ID was reused later. New and recreated layers retain their current settings. Restoration leaves geometry, layer names and layer order intact. Keep the native project to retain named states. DXF and DWG exchange the current supported layer settings.

### Keep sketch lines parallel

In Sculpt drafting, select a follower line and open **Parallel constraint**. Pick the driver and the follower endpoint that should stay in place. Choose which direction the line should point, then save. Edits to the driver update the follower while keeping its length. Removing the constraint keeps the evaluated line at its current endpoints.

With a driver named `guide` and a free line named `rail` at revision 2, link the rail’s starting endpoint.

```text
liris sculpt set-sketch-parallel bracket.json rail --driver guide --anchor start --if-revision 2
```

The sketch keeps the editable constraint. DXF export uses evaluated lines and requires acknowledging that loss.

### Construct a circular arc

Open **Sculpt → Drafting → Construct arc…** and choose a construction method. Enter your points and measurements, choose a visible unlocked layer, and preview the curve before creating it. Undo removes the new arc in one step.

Run these commands in an empty directory to build a 5 mm-radius arc between two points 8 mm apart.

```sh
liris sculpt new-sketch arc-demo.json --unit mm
spec='{"id":"edge","layer":"drawing","construction":{"kind":"end_radius","start":[0,0],"end":[8,0],"radius":5,"center_side":"left"}}'
liris sculpt preview-sketch-arc arc-demo.json --spec "$spec" --if-revision 0 > review.json
liris sculpt create-sketch-arc arc-demo.json --spec "$spec" --if-revision 0
liris sculpt export-sketch arc-demo.json curve.svg --if-revision 1
liris sculpt export-dxf arc-demo.json curve.dxf --if-revision 1
```

The center is at (4, 3). Left and right are measured looking from the requested start toward the end. Changing the side with the same direction selects a different curve. The preview reports requested endpoint order in sketch units and canonical counterclockwise geometry in millimetres. Clockwise arcs reverse endpoint order in canonical storage and DXF.

Build an arc through three points or specify two endpoints and a radius, sweep or starting tangent. With a known center and start, specify the endpoint, sweep or chord length. You can also use a center, radius and two angles. A chord length is a straight-line measurement. Positive sweeps are counterclockwise. A start tangent is a forward angle from the positive X axis. Construction places one editable arc from literal inputs. Ill-conditioned points, unequal center-to-endpoint radii and full turns are refused.

### Round or bevel a sketch corner

Choose **Treat corner** in Sculpt. Pick two straight lines sharing an endpoint, then choose **Fillet** for a circular arc or **Chamfer** for a straight cut. Select **Preview corner** to see the trimmed legs. **Apply corner** commits both trims and the new connector together.

```sh
liris sculpt new-sketch elbow.json --unit mm
liris sculpt add-sketch-entity elbow.json base --layer drawing --geometry '{"kind":"line","from":[40,0],"to":[0,0]}'
liris sculpt add-sketch-entity elbow.json rise --layer drawing --geometry '{"kind":"line","from":[0,0],"to":[0,30]}'
liris sculpt preview-sketch-corner elbow.json --spec '{"first":"base","second":"rise","id":"curve","treatment":{"kind":"fillet","radius":8}}' --if-revision 2
liris sculpt apply-sketch-corner elbow.json --spec '{"first":"base","second":"rise","id":"curve","treatment":{"kind":"fillet","radius":8}}' --if-revision 2
liris sculpt export-dxf elbow.json rounded.dxf --if-revision 3
liris sculpt undo elbow.json --if-revision 3
liris sculpt apply-sketch-corner elbow.json --spec '{"first":"base","second":"rise","id":"bevel","treatment":{"kind":"chamfer","first_distance":6,"second_distance":4}}' --if-revision 4
liris sculpt export-sketch elbow.json bevel.svg --if-revision 5
```

The 8 mm arc touches the lines at (8, 0) and (0, 8). The bevel joins (6, 0) to (0, 4). Enter dimensions in the sketch unit. Preview coordinates are in millimetres. The lines must be visible, unlocked and defined by literal endpoints. A cut must leave part of each line. Resolve dependent snaps, dimensions or block references first.

### Repeat an editable block

In **Sculpt → Arrays**, select a block and the layer to draw on. Set an origin and a rectangular or polar pattern. Editing the source block updates all placements. The example hides the source circle and plots its copies on the drawing layer.

```sh
liris sculpt new-sketch plate-array.json --unit mm
liris sculpt add-sketch-layer plate-array.json template --name Template
liris sculpt set-sketch-layer plate-array.json template --visible false
liris sculpt add-sketch-entity plate-array.json hole --layer template --geometry '{"kind":"circle","center":[0,0],"radius":2}'
liris sculpt set-block plate-array.json bore --spec '{"name":"Bore","base":[0,0],"members":["hole"]}'
liris sculpt set-sketch-array plate-array.json holes --spec '{"block":"bore","layer":"drawing","at":[4,7],"pattern":{"kind":"rectangular","rows":2,"columns":3,"row_spacing":12,"column_spacing":18}}' --if-revision 4
liris sculpt export-sketch plate-array.json rows.svg --if-revision 5
liris sculpt set-sketch-array plate-array.json holes --spec '{"block":"bore","layer":"drawing","at":[20,0],"pattern":{"kind":"polar","center":[0,0],"count":6,"sweep":360,"rotate":true}}' --if-revision 5
liris sculpt read-sketch plate-array.json
liris sculpt export-sketch plate-array.json ring.svg --if-revision 6
liris sculpt remove-sketch-detail plate-array.json array holes --if-revision 6
liris sculpt undo plate-array.json --if-revision 7
```

Spacing uses the active sketch unit and can be negative. A full circle uses each position once. A partial circle with two or more positions includes both ends of the sweep. A sketch holds up to 16 arrays with up to 64 placements each. DXF and DWG represent these placements as individual block insertions. Keep the native project to change the array as a unit.

### Plot a drawing

Reuse a circle for two mounting holes, hatch the plate around them and label the width. In Sculpt's drafting view, use **Block definitions** to group the source geometry. Use **Block instances** to place copies relative to a point or feature. Choose the holes as cutouts under **Section hatches**.

```sh
liris sculpt new-sketch mount.json --unit mm
liris sculpt add-sketch-layer mount.json template --name "Hole source"
liris sculpt add-dimension mount.json bore --value 4
liris sculpt add-sketch-entity mount.json panel --layer drawing --geometry '{"kind":"rectangle","origin":[0,0],"width":100,"height":50}'
liris sculpt add-sketch-entity mount.json ring --layer template --geometry '{"kind":"circle","center":[0,0],"radius":{"dimension":"bore"}}'
liris sculpt set-sketch-layer mount.json template --visible false
liris sculpt set-block mount.json hole --spec '{"name":"Mounting hole","base":[0,0],"members":["ring"]}'
liris sculpt set-block-instance mount.json left --spec '{"block":"hole","layer":"drawing","at":{"entity":"panel","feature":"bottom-left","offset":[12,12]}}'
liris sculpt set-block-instance mount.json right --spec '{"block":"hole","layer":"drawing","at":{"entity":"panel","feature":"bottom-right","offset":[-12,12]}}'
liris sculpt set-hatch mount.json section --spec '{"layer":"drawing","boundary":"panel","cutouts":[{"instance":"left","member":"ring"},{"instance":"right","member":"ring"}],"spacing":2,"angle":45}'
liris sculpt set-measurement mount.json span --spec '{"layer":"drawing","kind":"horizontal","from":{"entity":"panel","feature":"top-left"},"to":{"entity":"panel","feature":"top-right"},"offset":8}'
liris sculpt set-sketch-plot mount.json --spec '{"paper":"a4","landscape":true,"scale":2,"margin_mm":10,"title":"Mounting plate"}'
liris sculpt read-sketch-plot mount.json --if-revision 11
liris sculpt plot-sketch mount.json mount.pdf --if-revision 11
liris sculpt plot-sketch mount.json mount.svg --if-revision 11
```

**Plot sheet** saves paper size, orientation, margin in millimetres, scale and title. A scale of 2 draws 100 mm at 50 mm on paper. Print at actual size. Each plot uses one sheet of A4, A3 or US Letter. If the drawing does not fit, choose a larger sheet or increase the scale denominator. Hatch boundaries are rectangles or circles with optional circular cutouts.

### Exchange a DXF drawing

In Sculpt, choose **Drafting** and use **Import DXF** in a project with no sketch, or **Export DXF** in a project with a sketch. Both show the unit, geometry counts and any changes needed to exchange the drawing.

```sh
liris sculpt new-sketch flange.json --unit mm
liris sculpt add-dimension flange.json span --value 100
liris sculpt add-sketch-entity flange.json plate --layer drawing --geometry '{"kind":"rectangle","origin":[0,0],"width":{"dimension":"span"},"height":50}'
liris sculpt add-sketch-entity flange.json hole --layer drawing --geometry '{"kind":"circle","center":[12,12],"radius":3}'
liris sculpt read-sketch-dxf flange.json
liris sculpt export-dxf flange.json flange.dxf --if-revision 3 --allow-loss true
liris sculpt read-dxf flange.dxf
liris sculpt import-dxf copy-flange.json flange.dxf
liris sculpt read-sketch copy-flange.json
```

Here the width becomes a fixed 100 mm in DXF. Use `--allow-loss true` only after reviewing the conversion report. The native project keeps the dimension editable. To import into an existing project with no sketch, pass its current revision with `--if-revision`.

The reader accepts a subset of planar ASCII DXF, including line segments, circles, rectangles, compatible block inserts, measurements and hatches. Unsupported geometry and binary DXF are rejected. Use a plotted SVG, PDF or PNG for sheet layout.

### Exchange a DWG drawing and print to scale

In Sculpt, select a DWG file or use **Export DWG**. Read the conversion report before accepting losses. The example uses the mounting plate above. The sheet and editable constraints stay in the native project. DWG can carry the geometry, block instances, measurement and hatch.

```sh
liris sculpt read-sketch-dwg mount.json --if-revision 11
liris sculpt export-dwg mount.json mount.dwg --allow-loss true --if-revision 11
liris sculpt read-dwg mount.dwg
liris sculpt import-dwg imported-mount.json mount.dwg --allow-loss true
liris sculpt read-sketch imported-mount.json
liris sculpt plot-sketch mount.json mount.png --if-revision 11
```

Use an unencrypted 2004, 2010, 2013 or 2018 DWG up to 8 MiB with supported planar model space geometry. Liris writes the 2004 format. A PNG plot carries the sheet dimensions at 300 DPI. Use actual size when printing a scale drawing.

## Build a procedural material

In Sculpt, open **Material graph** and start with slate, mineral glaze, an empty graph or an editable SBS file. Connect an output to a matching input, then assign it to a channel. Use **Arrange nodes** to separate cards by their dependencies. Toggle **2D map** and **3D surface** to inspect an output or orbit a sphere or plane.

```sh
liris sculpt new-material glaze.json --preset sbs --name 'Moss glaze' --seed 42
liris sculpt set-material-node glaze.json gradient --spec '{"kind":"random","limit":0.85}' --label 'Grain'
liris sculpt arrange-material glaze.json --if-revision 1
liris sculpt read-material glaze.json
liris sculpt export-material-map glaze.json normal glaze-normal.png --width 256 --height 256 --depth 16
liris sculpt render-material glaze.json glaze.png --mesh sphere --width 480 --height 360 --size 256
liris sculpt read-material-sbs glaze.json
liris sculpt export-sbs glaze.json glaze.sbs --if-revision 2
liris sculpt import-sbs reopened-glaze.json glaze.sbs
```

Use `describe add-material-node` to see node specifications and compatible ports. A fixed seed makes repeated exports deterministic in Liris. Other applications can draw different random pixels for the same seed. The supported SBS XML subset includes uniform colors and values, coordinate gradients, random pixels, two-stop ramps, simple levels and normal maps. Check `read-sbs` before importing and `read-material-sbs` before exporting. Only accept reported losses after review. SBS archives and external resources are unsupported.

In a mesh project, use `init-material` to add a graph. **Apply to mesh** bakes base color, roughness, metallic and an optional normal map to a material and UV tile. The CLI equivalent is `liris sculpt apply-material mesh.json Stone 1001 --size 256 --if-revision 3`. For an occupied slot, `--replace true` replaces all texture layers, masks and the normal map there. Undo restores them together. Export height separately. For a surface preview, `--size` sets the map resolution while `--width` and `--height` set the PNG dimensions.

### Bypass a material processor

In **Sculpt → Material graph**, select connected **Levels** or **Invert**, then choose **Bypass processor**. While bypassed, the node passes its scalar input through to downstream nodes, previews and any new texture application. Its connections, parameters and exposed controls remain editable. Toggle bypass off to apply the current parameters, or use **Undo** to restore the previous state.

```text
liris sculpt read-material material.json
liris sculpt set-material-node-bypass material.json roughness --bypassed true --if-revision 3
liris sculpt export-material-map material.json roughness bypassed.png --depth 16 --if-revision 4
liris sculpt set-material-node-bypass material.json roughness --bypassed false --if-revision 4
```

Bypass needs a connected scalar source. Turn bypass off before disconnecting or deleting its source. Native projects retain the authored state. For SBS-compatible Levels, editable exchange preserves the `materialcraftDisabled` bypass extension. Export requires **Accept the listed losses** or **--allow-loss true** because other SBS readers may ignore that extension. Invert and other unsupported graph setups stay native.

### Connect material parameters

In the material graph, **Expose** creates a control from a node parameter. Bind other compatible parameters to that control. Set a value once to update the previews and baked results together. Supported types include numeric values, integers and colors.

```sh
liris sculpt new-material glaze-pair.json --name 'Two glazes'
liris sculpt add-material-node glaze-pair.json primer --spec '{"kind":"color","color":"#336699"}'
liris sculpt add-material-node glaze-pair.json trim --spec '{"kind":"color","color":"#ae452f"}'
liris sculpt edit-material-controls glaze-pair.json '{"action":"expose","id":"tint","node":"primer","parameter":"color","label":"Tint"}' --if-revision 2
liris sculpt edit-material-controls glaze-pair.json '{"action":"bind","id":"tint","node":"trim","parameter":"color"}' --if-revision 3
liris sculpt edit-material-controls glaze-pair.json '{"action":"set","id":"tint","value":"#e6ac1c"}' --if-revision 4
liris sculpt read-material glaze-pair.json
liris sculpt material-node-png glaze-pair.json trim linked-trim.png --width 96 --height 96
liris sculpt edit-material-controls glaze-pair.json '{"action":"unbind","node":"trim","parameter":"color"}' --if-revision 5
liris sculpt material-node-png glaze-pair.json trim original-trim.png --width 96 --height 96
liris sculpt read-material-sbs glaze-pair.json
```

**Reset** restores the control default. Unbinding restores the node’s own saved value. Numeric edits must stay inside the declared range and all bound fields must accept that range. Review the SBS report before export. SBS receives current values as literals and loses the controls and bindings.

### Save named material settings

Open the Sculpt material editor and expose the node inputs you want to vary. In **Controls**, type a name and choose **Save preset**. Change the inputs and save a second preset. Select a name under **Preview values** to inspect its output. Use **Apply preset** to save its inputs as the current graph values.

Pass `--control-preset NAME` to `sculpt export-material-map` to render a saved set without changing the graph. Presets stay in the Liris material project. SBS export reports their loss and requires explicit acceptance.

## Inspect a mesh in Sculpt

In Studio choose **Sculpt**. **Open mesh** creates a separate project. **Place mesh** attaches a mesh to the current project. Drag to orbit, scroll or pinch to zoom, and use **Fit mesh** to bring the mesh back into view. Switch between **Shaded**, **Color**, **Wireframe** and **UV**. The geometry panel reports counts, bounds, material names and UV coverage.

Try a square panel in an empty directory. The first command creates a plain text Wavefront OBJ. The following commands open it, transform the mesh, inspect its evaluated geometry and export the result.

```sh
printf '%s\n' 'v -1 0 0' 'v 1 0 0' 'v 1 2 0' 'v -1 2 0' 'f 1 2 3 4' > panel.obj
liris sculpt import model.json panel.obj
liris sculpt set-mesh model.json --rotate-y 30 --scale 1.5 --x 2 --if-revision 0
liris sculpt inspect model.json
liris sculpt mesh model.json
liris sculpt export model.json tilted.obj
liris sculpt undo model.json
liris sculpt redo model.json
```

Transform values are absolute. Scale is uniform and positive. Sculpt scales about the center of the original bounds, rotates in degrees around X, Y and Z in order, then translates. `mesh` returns the resulting positions, normals, UV coordinates, zero-based triangle indices, material names and material indices. `inspect` reports the transform and summary without sending the vertex arrays.

To add geometry to the drawing from Getting started, place the same OBJ into that project.

```sh
liris sculpt place lake.json panel.obj
liris sculpt remove-mesh lake.json
liris sculpt undo lake.json
```

The OBJ placement command requires a project without a mesh. To add more objects, use the scene editor. Use `-` for OBJ input or output on standard streams. Export writes triangles with the saved transform applied. Material names are preserved. OBJ import ignores external material libraries and linked images. Assign PNG textures explicitly. Missing UVs receive a generated projection. The overlap percentage is an estimate and can be unavailable for very complex or degenerate UVs.

OBJ input and output are limited to 8 MiB each. Use triangles or convex polygons with at most 64 corners. The mesh limits are 80,000 vertices after splitting seams, 120,000 triangles and 256 material names. A triangulated export can be larger than its input.

### Build a scene from primitives

In Sculpt, open **Scene**. Name each part, enter its dimensions and choose **Queue primitive**. Use **Apply primitives** to commit the group as one edit. Select an object to rename it, assign a collection or choose a parent. Leave **Keep world transform when reparenting** checked to preserve its placement.

This little display stand has a 20 cm ball resting on a 10 cm plinth. The final edit attaches the ball to the plinth, so moving the plinth carries the ball with it.

```sh
liris sculpt new stand.json
liris sculpt edit-scene stand.json '{"operations":[{"action":"create_primitive","id":"base","name":"Plinth","unit":"cm","primitive":{"kind":"box","width":32,"height":10,"depth":32}},{"action":"create_primitive","id":"ball","name":"Ball","unit":"cm","primitive":{"kind":"sphere","diameter":20},"local":[[1,0,0,0],[0,1,0,0.15],[0,0,1,0]]}]}' --if-revision 0
liris sculpt edit-scene stand.json '{"operations":[{"action":"reparent","id":"ball","parent":"base","keep_world":true},{"action":"collect","id":"ball","collection":"Display"}]}' --if-revision 1
liris sculpt read-scene stand.json
liris sculpt render stand.json stand.png --if-revision 2 --projection perspective --yaw 24 --pitch 12
```

Use the IDs from `read-scene` for subsequent edits. Its `local` matrix acts relative to the parent and `world` includes the full chain. Translations in both matrices use meters, even when the primitive dimensions use centimeters. Pass `-` in place of the edit to read JSON from standard input.

### Edit part of a mesh

Select an object and open **Mesh components**. Choose **Move vertices**, **Extrude face** or **Bevel edge**. Select IDs from the list and enter an offset, distance or width. **Preview edit** shows the proposed geometry without saving. **Apply edit** creates one undoable change.

This example uses Python 3 to choose the upward-facing polygon on a box and carry the object and base mesh identity into both commands.

```sh
liris sculpt new block.json
liris sculpt edit-scene block.json '{"operations":[{"action":"create_primitive","id":"block","name":"Block","primitive":{"kind":"box","width":1,"height":1,"depth":1}}]}' --if-revision 0
liris sculpt read-components block.json --kind faces --limit 12 > components.json
spec=$(python3 -c 'import json; data=json.load(open("components.json")); print(json.dumps({"target":data["page"]["target"],"operation":{"action":"extrude_face","face":next(f["id"] for f in data["page"]["items"] if f["normal"][1]>0.99),"distance":0.3}}))')
liris sculpt preview-component-edit block.json --spec "$spec" --if-revision 1
liris sculpt apply-component-edit block.json --spec "$spec" --if-revision 1
liris sculpt read-components block.json --kind edges --limit 8
```

Read the selection again after a geometry edit. Face IDs belong to the reviewed mesh, and an edge ID is a pair of vertex IDs. Complete extrusion and beveling before painting or baking. Both operations reject a textured mesh to protect its surface mapping.

### Light the scene

Choose **Lighting** in Sculpt, create a named setup and add a lamp. Point lights radiate from a position. Directional lights and spots also use an aim point. Adjust ambient red, green and blue independently in linear color space. **Preview setup** changes the view and leaves the other setups available for comparison.

```sh
liris sculpt new plinth.json
liris sculpt edit-scene plinth.json '{"operations":[{"action":"create_primitive","id":"plinth","name":"Plinth","primitive":{"kind":"box","width":1,"height":0.6,"depth":0.8}}]}' --if-revision 0
liris sculpt edit-lighting plinth.json '{"operations":[{"action":"create","id":"evening","name":"Evening"},{"action":"set_lamp","setup":"evening","lamp":{"id":"window","name":"Window","intensity":3,"color":[1,0.75,0.55],"shadows":true,"source":{"kind":"directional","position":[2,5,3],"target":[0,0,0]}}}]}' --if-revision 1
liris sculpt read-lighting plinth.json
liris sculpt render plinth.json evening.png --view material --lighting evening --width 400 --height 300 --if-revision 2
```

For a panoramic environment, use a 2:1 equirectangular PNG between 4 and 2,048 pixels wide. For example, `liris sculpt set-environment plinth.json evening room.png --if-revision 2` adds the image to the saved setup. Control the image intensity, rotation and visibility behind the objects separately. A quick material preview uses one sample per pixel and can look grainy. Increase samples in **Final render** for the finished image.

### Edit a modifier stack

Select an object, open **Modifiers** and choose **Subdivision**, **Bevel** or **Boolean**. Use **Preview addition** to compare the result with the original mesh. **Save reviewed edit** keeps each setting available for later changes. You can disable, move or remove a row. **Apply to base** incorporates the first enabled row at the top of the stack into the base mesh and removes that row.

The example adds one subdivision level. Compare `base.topology.triangles` with `evaluated.topology.triangles` in the final review. The box still has 12 triangles under the modifier, and the visible surface has 48.

```sh
liris sculpt new seat.json
liris sculpt edit-scene seat.json '{"operations":[{"action":"create_primitive","id":"seat","name":"Seat","primitive":{"kind":"box","width":0.8,"height":0.25,"depth":0.55}}]}' --if-revision 0
liris sculpt read-modifiers seat.json > modifiers.json
spec=$(python3 -c 'import json; data=json.load(open("modifiers.json")); print(json.dumps({"target":data["review"]["target"],"operation":{"action":"add","modifier":{"id":"soft","enabled":True,"effect":{"kind":"subdivision","levels":1,"smooth":True}}}}))')
liris sculpt preview-modifier-edit seat.json --spec "$spec" --if-revision 1
liris sculpt apply-modifier-edit seat.json --spec "$spec" --if-revision 1
liris sculpt read-modifiers seat.json
liris sculpt render seat.json seat-smoothed.png --view material --projection perspective
```

To bevel an edge, use `read-modifier-edges` with the insertion position. The edge is tied to the geometry at that point in the stack. A Boolean combines two closed, consistently wound solids by union, difference or intersection. Moving the second object changes the result. Bevel and Boolean operations require unpainted geometry.

### Resume a final render

In **Lighting**, expand **Final render**. Choose a saved camera or keep the viewport, then select image size, sample count, bounce limit, exposure and tone mapping. A seed makes repeated renders comparable. The still option downloads a PNG. For a sequence, enter a new folder name and a frame range. The end is exclusive.

This example renders a still and a four-frame hold. It uses a frame rate of 30000/1001. The second sequence command checks and reuses the saved images.

```sh
liris sculpt new medal.json
liris sculpt edit-scene medal.json '{"operations":[{"action":"create_primitive","id":"medal","name":"Medal","primitive":{"kind":"box","width":1,"height":0.18,"depth":0.94}}]}' --if-revision 0
liris sculpt add-camera medal.json Detail --yaw 19 --pitch 34 --if-revision 1
liris video set-timeline medal.json --fps 30000/1001 --frames 8 --if-revision 2
liris sculpt path-render medal.json detail.png '{"camera":{"camera":"Detail","width":240,"height":160},"seed":33,"samples":4,"bounces":1,"tone_mapping":"filmic"}' --if-revision 3
liris sculpt path-sequence medal.json hold 0 4 '{"camera":{"camera":"Detail","width":144,"height":96},"seed":33,"samples":3,"bounces":1}' --if-revision 3
liris sculpt inspect-path medal.json hold --if-revision 3
liris sculpt path-sequence medal.json hold 0 4 '{"camera":{"camera":"Detail","width":144,"height":96},"seed":33,"samples":3,"bounces":1}' --if-revision 3
```

To resume an interrupted sequence, keep the folder and repeat the request with the same revision, settings and frame range. A changed output fails verification. Choose a fresh folder after an edit. Inspect the effective camera and color profile in the render response.

### Shape a fluted vessel

In **Geometry nodes**, start a vase or select one that already has a graph. Change its profile, flute spacing or revolve resolution, then choose **Preview geometry**. Check the mesh before you choose **Apply geometry**.

This shell example creates a vase and then changes just the flute count. It reads the saved mesh identifier before the second edit, so an agent can check both the mesh and the project revision.

```sh
liris sculpt new vase.json
liris sculpt geometry-template > starter.json
spec=$(python3 -c 'import json; data=json.load(open("starter.json")); data.update(action="create", id="vase", name="Fluted vase"); print(json.dumps(data))')
liris sculpt preview-geometry vase.json --spec "$spec" --if-revision 0
liris sculpt edit-geometry vase.json --spec "$spec" --if-revision 0
liris sculpt read-geometry vase.json --object vase > vessel.json
spec=$(python3 -c 'import json; asset=json.load(open("vessel.json"))["geometry"]["asset"]; print(json.dumps(dict(action="parameters", object="vase", expected_asset=asset, values={"flute-count":{"type":"count","value":16}})))')
liris sculpt preview-geometry vase.json --spec "$spec" --if-revision 1
liris sculpt edit-geometry vase.json --spec "$spec" --if-revision 1
liris sculpt read-geometry vase.json --object vase
```

The graph supports a vase profile, optional radial flutes and one surface of revolution. Choose at least four sides per flute to keep the grooves visible.

### Review an OBJ before adding it to a scene

Choose **Import dense OBJ…** in the project menu. Select a file, choose your preparation budget and run **Preflight**. The estimate includes the source positions, triangle count after tessellation, working memory and reasons an import might be refused.

Here is a small ridge you can use to try the same steps in a shell. The import checks the SHA-256 of the reviewed file and the revision of the destination scene.

```sh
printf 'o Ridge\nusemtl Stone\nv -2 0 -1\nv -2 0 1\nv 0 1 -1\nv 0 1 1\nv 2 0 -1\nv 2 0 1\nf 1 2 4 3\nf 3 4 6 5\n' > ridge.obj
liris sculpt new terrain.json
liris sculpt preflight-dense-mesh ridge.obj --memory-mib 224 > ridge-estimate.json
spec=$(python3 -c 'import json; data=json.load(open("ridge-estimate.json")); assert data["can_prepare"]; print(data["source_sha256"])')
liris sculpt import-dense-mesh terrain.json ridge.obj --id ridge --name Ridge --sha256 "$spec" --memory-mib 224 --if-revision 0
liris sculpt read-scene terrain.json
```

The source can be up to 24 MiB, with at most 160,000 render vertices and 256,000 triangles. UV or normal seams may require additional vertices. Choose 32–256 MiB for the preparation estimate. The rest of the application also uses memory. To cancel a pending CLI import, supply `--cancel-file stop.txt` and create that file while the command is preparing the mesh.

### Animate a model and inspect the in-between frames

In **Motion → Animation**, set a frame rate and a frame count. Choose an object, enter a frame number and set its local transform. Save another key on a later frame. You can also key the current view for a saved camera. Scrub the timeline to inspect interpolation or return to **Base pose** to see the scene without animation.

The commands below turn a tile through a quarter turn. The middle of this five-frame sequence is frame 2, at exactly 2002/30000 seconds.

```sh
liris sculpt new turn.json
liris sculpt edit-scene turn.json '{"operations":[{"action":"create_primitive","id":"tile","name":"Tile","primitive":{"kind":"box","width":1.6,"height":0.7,"depth":0.1}}]}' --if-revision 0
liris video set-timeline turn.json --fps 30000/1001 --frames 5 --if-revision 1
liris sculpt edit-animation turn.json '{"operations":[{"action":"set_object_key","object":"tile","key":{"frame":0,"pose":{"translation":[0,0,0],"rotation_xyzw":[0,0,0,1],"scale":[1,1,1]}}},{"action":"set_object_key","object":"tile","key":{"frame":4,"pose":{"translation":[0,0,0],"rotation_xyzw":[0,0,0.7071067811865476,0.7071067811865476],"scale":[1,1,1]}}}]}' --if-revision 2
liris sculpt read-animation turn.json
liris sculpt sample-animation turn.json 2 --if-revision 3
liris sculpt render turn.json turn-midpoint.png --frame 2 --width 384 --height 256 --if-revision 3
```

Object keys store translation in metres, a rotation quaternion in XYZW order and three positive scale factors. Linear keys use the shortest rotation path. Use `"interpolation":"hold"` on a key to keep the pose until the next one.

### Rig and pose a flexible form

In **Motion → Rigging**, choose a mesh and select **Create two-bone chain**. Adjust the lower bone’s rotation, then preview and save the pose. Inspect the rest bounds and posed bounds separately. You can edit individual weights, set rotation limits or use a two-bone target. In **Animation**, key a bone pose to move it on the shared timeline.

The example builds a joint chain along a reed’s local Y axis. It binds the mesh to the nearest bones, previews the bend and commits all four operations as one edit.

```sh
liris sculpt new reed.json
liris sculpt edit-scene reed.json '{"operations":[{"action":"create_primitive","id":"stem","name":"Stem","primitive":{"kind":"cylinder","diameter":0.16,"height":1}}]}' --if-revision 0
liris sculpt read-rig reed.json --object stem --if-revision 1 > stem.json
spec=$(python3 -c 'import json; rig=json.load(open("stem.json"))["rig"]; pose=lambda y,z,w:dict(translation=[0,y,0],rotation_xyzw=[0,0,z,w],scale=[1,1,1]); upper=dict(id="upper",name="Base",length=0.5,rest=pose(-0.5,0,1)); lower=dict(id="lower",name="Tip",length=0.5,parent="upper",rest=pose(0.5,0,1)); ops=[dict(action="set_bone",bone=upper),dict(action="set_bone",bone=lower),dict(action="bind",automatic=dict(kind="nearest")),dict(action="set_pose",bone="lower",pose=pose(0,0.3826834323650898,0.9238795325112867))]; print(json.dumps(dict(object="stem",expected_asset=rig["asset"],operations=ops)))')
liris sculpt preview-rig reed.json --spec "$spec" --if-revision 1 > bent-preview.json
liris sculpt edit-rig reed.json --spec "$spec" --if-revision 1
liris sculpt read-rig reed.json --object stem --if-revision 2
liris sculpt render reed.json bent.png --width 240 --height 320
```

### Pose a character from a GLB

Open a character that a modelling program exported, and choose a moment of one of its animation clips. All meshes on one skeleton become one object. Its bones, skin weights and clips come with it.

```text
liris sculpt import hero.json hero.glb
liris sculpt add-clips hero.json sword-moves.glb
liris sculpt pose hero.json
liris sculpt pose hero.json --clip Slash --at 40%
liris sculpt place hero.json sword.glb
liris sculpt attach hero.json sword --bone hand.R
liris sculpt render hero.json slash.png --width 1200 --height 1200
```

`add-clips` takes clips from a separate file, which needs no mesh. Tracks and bones match by name. The answer lists the clips, the names without a bone, and the clips that move no bone. A clip with a known name replaces the old one.

`pose` without options lists the clips and their lengths in seconds. `--at` takes seconds or a part of the clip, such as `40%`. `pose hero.json --at 0.3` moves inside the clip that is shown, and `--rest` returns to the rest pose. Bone poses from `edit-rig` are added to the clip. Renders and exports show the character in its pose. Only a GLB is different: it has the skeleton, and thus every pose.

The character gets its id from the name of its file, here `hero`. A second character from the same file is `hero-2`.

`attach` hangs an object on a bone. The object follows every pose, and its transform counts from the bone. If a model has several parts, such as blade and handle, `attach` with the name of its file moves all parts together. A mesh below a bone in the file, such as a sword in a hand, is attached already. Take an object off with the `reparent` action of `edit-scene` and a null parent.

A skeleton can have up to 255 bones, and a character up to 256 clips. Four bones can move one vertex. Bones with a skew or a negative scale are refused. Each command makes one revision with Undo. Several characters in one scene need `--object ID`. A thing with its own skeleton that hangs from a character does not count.

### Take a character to a game engine

Export the character as GLB. The file has the mesh in the rest pose, the bones, the weights and all clips.

```text
liris sculpt export hero.json hero-out.glb
liris sculpt export-scene-glb hero.json hero-with-sword.glb
```

`export` writes only the active object. `export-scene-glb` writes all visible objects, and a sword that hangs from a hand stays on that bone. The object, the bones, the clips and the materials keep their names. The answer lists each character with the number of its bones and clips.

- The moment that `pose` shows does not change the file. A clip keeps its own keys.
- A pose that you made with `edit-rig` becomes one more clip with the name `Pose`. The answer gives its name in `pose_clip`. The other clips stay as they are.
- IK and rotation limits become keys, at the frame rate of the project, or 30 in each second without a timeline. Only the bones that they move get new keys.
- The animation of the timeline does not go into the file. Neither do normal and occlusion maps.
- An object with another place than the origin gets one node more, which carries the skeleton. If you open the file again, this node is one more bone.

Sometimes a file cannot have the skeleton: a modifier is on, the transform of the object is mirrored or skewed, or the mesh is not bound. Then the file has the mesh in its pose, and `left_out` gives the reason. To get a still model on purpose, use `export-scene-glb` with `--frame N`.

### Make a moving picture of a character

Play clips on the timeline, render the frames with a transparent background, and put them into a film.

```text
liris sculpt play hero.json Slash
liris sculpt play hero.json Idle --frame 24 --repeat --blend 0.2
liris sculpt render-frames hero.json slash.mov --view ink --width 1080 --height 1080
liris video new film.json --width 1920 --height 1080
liris video set-timeline film.json --fps 30 --frames 90
liris video place-recording film.json hero slash.mov
liris video render film.json film.mp4
```

A clip goes on until the next clip of that character starts. At its end it keeps the last moment, or starts again with `--repeat`. `--from` starts inside the clip, and `--speed 0.5` is slow motion. `--blend 0.2` moves the character over from the clip before in 0.2 seconds, while both clips run. Without it, the character jumps if the two clips do not meet in the same pose. If the project has no timeline, `play` makes one of 30 frames per second that is as long as the clip. Each later clip makes it longer. If you give it another length with `set-timeline`, it keeps that length, and `play` refuses a `--frame` after its end. `--stop` takes all clips of the character off the timeline. The pose of the project itself does not change.

`render-frames` takes the options of `render`, and `--first` and `--last` for a part of the timeline. A name that ends in `.mov` gives a ProRes 4444 movie with alpha, of any length. Any other name gives a new directory with one PNG for each frame. `place-recording` links the movie and shows what lies under its transparent parts. `place-sequence` stores the PNG files inside the project, so use it only for short clips. A camera with keys moves as in `render --frame`.

### Film a character inside a set

Place a camera in units of the scene, give the hero project the same view, and lay the two pictures on each other. A GLB model counts in metres.

```text
liris sculpt set-timeline set.json --fps 30 --frames 90
liris sculpt add-camera set.json Close --from 1.5,1.6,2.4 --look-at 0,1.2,0 --fov 35
liris sculpt set-camera set.json Close --frame 0
liris sculpt set-camera set.json Close --frame 89 --from -1.5,1.6,2.4
liris sculpt copy-camera hero.json set.json Close
liris sculpt render-frames set.json set.mov --camera Close --view ink --width 1920 --height 1080
liris sculpt render-frames hero.json hero.mov --camera Close --view ink --width 1920 --height 1080
```

`--from` is the place of the camera, `--look-at` is the place in the middle of the picture, and `--fov` is the angle that the height of the picture covers, 40 degrees without it. The camera can stand between the objects, and does not show what is behind it. `render` and `render-frames` take the three options too. `--yaw`, `--pitch`, `--zoom`, `--target` and `--distance` are the other way to place a camera: they count from the middle of the mesh in radii, so the view changes when the scene grows. A camera uses one of the two ways.

`set-camera --frame` makes a key, and the camera moves in a straight line from key to key. `copy-camera` brings the camera and its keys, and also changes a perspective camera in radii into units of the scene. Run it again after a change: it replaces the camera with the same name. `fit-camera` works only with a camera in radii.

### Capture a sculpt brush stroke for review

Choose **Sculpt brushes…** in the project menu, select a brush and set its radius. Use a pointer gesture or **Try brush at center**. Inspect the preview before saving. Local refinement adds triangles near the stroke. Draw, grab, smooth and mask strokes remain individually editable until you bake the stack.

A CLI agent can use normalized view coordinates. This example captures a mirrored indentation, checks the resulting object-space samples, then previews and saves that exact edit.

```sh
liris sculpt new pebble.json
liris sculpt edit-scene pebble.json '{"operations":[{"action":"create_primitive","id":"stone","name":"Stone","primitive":{"kind":"sphere","diameter":1}}]}' --if-revision 0
liris sculpt read-sculpt-strokes pebble.json --if-revision 1 > pebble-base.json
spec=$(python3 -c 'import json; target=json.load(open("pebble-base.json"))["review"]["target"]; profile=dict(radius=0.15,strength=0.48,symmetry=[True,False,False],brush=dict(kind="draw",inward=True)); samples=[dict(position=[0.38,0.46],pressure_bp=8400)]; print(json.dumps(dict(target=target,gesture=dict(id="dimples",view="front",profile=profile,samples=samples))))')
liris sculpt capture-sculpt-stroke pebble.json --spec "$spec" --if-revision 1 > dimples.json
spec=$(python3 -c 'import json; print(json.dumps(json.load(open("dimples.json"))["edit"]))')
liris sculpt preview-sculpt-stroke pebble.json --spec "$spec" --if-revision 1 > dimples-preview.json
liris sculpt apply-sculpt-stroke pebble.json --spec "$spec" --if-revision 1
liris sculpt read-sculpt-strokes pebble.json --if-revision 2
```

Use `front`, `right` or `three_quarter` for capture. Pressure ranges from 0 to 10,000. Strokes accept up to 128 samples. The stack holds up to 96 strokes, with a separate limit on the work needed to replay them.

### Bake a falling object and inspect its trajectory

In **Motion → Physics**, give an object a role and add a ground plane or a fixed box. Set the exclusive end frame and bake the motion. You can scrub a baked frame or render it with a saved camera. Use `liris sculpt read-physics` in the CLI to check whether the cache is still usable after editing the scene.

```sh
liris sculpt new drop.json
liris sculpt edit-scene drop.json '{"operations":[{"action":"create_primitive","id":"ball","name":"Ball","primitive":{"kind":"sphere","diameter":0.24},"local":[[1,0,0,0],[0,1,0,1.3],[0,0,1,0]]},{"action":"create_primitive","id":"platform","name":"Platform","primitive":{"kind":"box","width":1.6,"height":0.08,"depth":1.2},"local":[[1,0,0,0],[0,1,0,-0.04],[0,0,1,0]]}]}' --if-revision 0
liris video set-timeline drop.json --fps 24 --frames 36 --if-revision 1
liris sculpt set-physics drop.json '{"gravity":[0,-9.81,0],"substeps":8,"end_frame":36,"bodies":{"ball":{"shape":"sphere","mass":1,"restitution":0.65,"friction":0.25,"initial_velocity":[0.15,0,0]}},"colliders":[{"kind":"plane","id":"ground","normal":[0,1,0],"offset":0}]}' --if-revision 2
liris sculpt bake-physics drop.json --if-revision 3
liris sculpt read-physics drop.json --if-revision 4
liris sculpt sample-physics drop.json 12 --if-revision 4
liris sculpt render drop.json landing.png --frame 12 --width 384 --height 256 --yaw 15 --pitch 14 --background '#22344c' --if-revision 4
```

Frame 0 is the initial pose. Each bake covers up to 240 frames and 16 substeps per frame. Rigid bodies use spheres or boxes. For cloth, specify the pinned vertex indices, stiffness and damping. Supply `--cancel-file stop.txt` when baking to let another process request cancellation.

### Hand a scene back and forth

In Studio, the active object is named beside the scene count. **Scene** holds object selection and transforms. **Modeling** groups geometry nodes, the material graph, drafting and stencil tools. **Motion** groups animation, rigging and physics. Open **Lighting** to compare setups or render a final image.

A person and an external agent can edit the same local project. The agent should read the current object IDs, parent transforms and revision before proposing a change. If another edit lands first, read the scene again and review the new state before retrying.

```sh
liris sculpt new workshop.json
liris sculpt edit-scene workshop.json '{"operations":[{"action":"create_primitive","id":"tray","name":"Tray","primitive":{"kind":"cylinder","diameter":1,"height":0.06}},{"action":"create_primitive","id":"bead","name":"Bead","primitive":{"kind":"sphere","diameter":0.18},"local":[[1,0,0,-0.16],[0,1,0,0.12],[0,0,1,0]]},{"action":"select","id":"tray"}]}' --if-revision 0
liris sculpt read-scene workshop.json --if-revision 1
liris sculpt edit-scene workshop.json '{"operations":[{"action":"select","id":"bead"},{"action":"transform","id":"bead","local":[[1,0,0,0.21],[0,1,0,0.12],[0,0,1,0.04]]}]}' --if-revision 1
liris sculpt render workshop.json placement.png --yaw 23 --pitch 29 --if-revision 2
liris sculpt undo workshop.json --if-revision 2
liris sculpt read-scene workshop.json --if-revision 3
```

The last three commands render the new position, undo the agent’s edit and inspect the restored scene. Undo itself advances the revision.

### Exchange an assembly as a binary glTF scene

Choose **Export 3D model → Download scene GLB** for the visible assembly. The separate **Download GLB** action exports the active mesh. To bring an assembly back as a new project, choose **Open OBJ or GLB as project…** in the project menu.

```sh
liris sculpt new parcel.json
liris sculpt edit-scene parcel.json '{"operations":[{"action":"create_primitive","id":"case","name":"Case","primitive":{"kind":"box","width":0.84,"height":0.42,"depth":0.56}},{"action":"create_primitive","id":"lid","name":"Lid","primitive":{"kind":"box","width":0.88,"height":0.09,"depth":0.6},"local":[[1,0,0,0],[0,1,0,0.255],[0,0,1,0]]},{"action":"reparent","id":"lid","parent":"case","keep_world":true}]}' --if-revision 0
liris sculpt export-scene-glb parcel.json parcel.glb --if-revision 1
liris sculpt import reopened-parcel.json parcel.glb
liris sculpt read-scene reopened-parcel.json
```

To export a single pose from an animated scene, pass `--frame N` or preview a frame before downloading. Without a frame, characters keep their skeletons and clips. The file contains evaluated geometry, placements, composited color and supported packed roughness and metallic maps. Review the export summary for skipped hidden objects and omitted normal or occlusion maps.

Keep the native project for cameras, lighting, editable texture layers, rigs and animation. See [Open a binary glTF model](#open-a-binary-gltf-model) for what an import keeps.

### Render a mesh preview

In **Material views**, choose **Material** to see how base color, roughness and metallic respond to fixed studio lights. To check a mask or a painted patch on the model, choose **Roughness** or **Metallic**. These two views show the saved values in grayscale from black (0) to white (1). Unpainted areas use 0.5 for roughness and 0 for metallic. Apply or discard pending transforms before previewing or exporting these views.

Choose **Perspective** to switch from the default orthographic view. Use **PNG** beside **Model** to download the current view with a transparent or solid background. Studio uses the saved mesh and leaves out viewport guides. **CLI setup** shows the equivalent command for the current camera.

```sh
liris sculpt render model.json shaded.png --projection perspective --yaw 45 --pitch 15
liris sculpt render model.json material.png --view material --projection perspective
liris sculpt render model.json rough-view.png --view roughness
liris sculpt render model.json metal-view.png --view metallic
liris sculpt render model.json edges.png --view wire --background '#20242d'
liris sculpt render model.json layout.png --view uv --width 1024 --height 1024
```

Use `-` for PNG on standard output. The CLI defaults to a transparent 960 × 720 shaded image. The 3D views take `--projection ortho` or `--projection perspective`. Yaw and pitch are in degrees. At zero the camera looks toward the mesh from positive Z. UV view uses the texture coordinates. All views accept `--zoom` from 0.25 through 12. Each side can be 1 to 4,096 pixels, with up to 4,194,304 pixels total. If overlapping faces exceed the rendering work limit, try a smaller output size or lower zoom.

### Draw a model like a comic

The `ink` view draws flat color in bands of light, with ink lines. Every model works, also one without textures. A line runs around each object, where one part stands in front of another, and at each sharp corner.

```sh
liris sculpt new crate.json
liris sculpt edit-scene crate.json '{"operations":[{"action":"create_primitive","id":"crate","name":"Crate","primitive":{"kind":"box","width":0.9,"height":0.6,"depth":0.6}}]}' --if-revision 0
liris sculpt render crate.json crate.png --view ink --yaw 35 --pitch 25
liris sculpt render crate.json poster.png --view ink --yaw 35 --pitch 25 --bands 2 --line-width 5 --line-color '#201a33' --shade-color '#6d6a9c' --light-yaw -50
```

- `--line-width` is in pixels. Without it, the outline is the shorter side of the picture divided by 400. Lines at corners are thinner. Use 0 for no lines.
- `--crease` is the angle in degrees from which a corner gets a line. A lower number gives more lines, and 180 leaves only the outlines.
- `--bands` is the number of steps from light to dark. One band is flat color.
- `--shade-color` multiplies the color of the darkest band. A blue or violet shade is colder than a gray one.
- `--light-yaw` and `--light-pitch` say where the light comes from, as the angles of a camera at that place.

### Resume an offline Sculpt still

Set `offline` to true for a tiled path render. Use a checkpoint directory for progress and recovery. Repeat with the same project revision, dimensions, camera, sample count and seed to reuse verified tiles.

```text
liris sculpt path-render scene.json still.png '{"offline":true,"samples":4,"camera":{"width":640,"height":360}}' --checkpoint-dir tiles --cancel-file stop --if-revision 4
liris sculpt inspect-path scene.json tiles --tiles --if-revision 4
```

Create the named cancellation file to stop. Remove it before resuming, and give the final PNG a new filename if the previous output already exists. In Studio, open Sculpt export and select offline tiles for a path-traced PNG.

### Save a camera view

In **Sculpt**, use the camera controls to look from a standard direction, switch projection or save the current view. A named view belongs to the project and survives replacing the mesh. Pass its name to render the same pose from the CLI.

```sh
liris sculpt import exhibit.json panel.obj
liris sculpt add-camera exhibit.json 'Corner view' --projection perspective --yaw 32 --pitch 18 --distance 4 --if-revision 0
liris sculpt set-camera exhibit.json 'Corner view' --zoom 1.1 --target 0.1,0,0 --if-revision 1
liris sculpt read-cameras exhibit.json --if-revision 2
liris sculpt render exhibit.json corner-view.png --camera 'Corner view' --width 480 --height 360 --if-revision 2
liris sculpt rename-camera exhibit.json 'Corner view' 'Gallery view' --if-revision 2
liris sculpt remove-camera exhibit.json 'Gallery view' --if-revision 3
```

The file render response reports the effective projection of the saved view. Use `-` as the output for raw PNG bytes. Up to 32 names can be saved. Angles are degrees. Targets are relative to the center of the current mesh bounds, measured in units of half the diagonal. Perspective distance uses the same units. Orthographic views ignore distance. A render accepts a named camera or explicit pose settings. Omitting both keeps the default view.

### Bake maps from the mesh

In **Textures**, select a material and UV tile. Open **Bake maps**, choose a map and size, then select **Bake preview**. Use **Download PNG** to save those pixels. Baking works without a color texture. It leaves the project unchanged.

```sh
liris sculpt bake model.json panel-normal.png --material Default --tile 1001 --map normal
liris sculpt bake model.json panel-world.png --material Default --tile 1001 --map world-normal
liris sculpt bake model.json panel-ao.png --material Default --tile 1001 --map ambient-occlusion --size 128 --rays 64 --distance 1
```

All three outputs are linear 16-bit PNGs. Use `-` as the destination for standard output. Use `--if-revision N` to require a particular saved revision. Existing files are protected.

- **Normal** records the face direction relative to the interpolated surface in tangent space. A flat panel gives a uniform blue normal map. Smooth vertex normals can reveal individual facets.
- **World normal** records interpolated surface directions in world coordinates, including saved rotations.
- **Ambient occlusion** measures how much of the surrounding space is open. Nearby faces darken the grayscale map. A panel by itself appears white. Other materials and tiles can cast shadows.

Use `--size` from 16 to 1,024 for a square map, default 128. For ambient occlusion, choose 1 to 128 rays per covered pixel, default 64. The ray distance must be positive and at most 4. A distance of 1 reaches the longest side length of the transformed mesh's bounding box. Each bake allows up to 16,777,216 rays. For dense or overlapping meshes, lower the size or ray count if the work limit is exceeded.

A tile must contain a covered pixel center. For overlapping UVs, the first triangle at that center wins. Uncovered pixels use an open sky or a normal pointing along positive Z. Custom projection cages are unsupported.

### Bake surface detail from a second mesh

In Sculpt, open **Textures → Bake maps** and choose a **High-detail source**. Supply an aligned OBJ in project coordinates. The target mesh provides the UVs. Choose **High-detail normal**, preview the coverage and save a PNG or apply the result as a normal map. This example uses two triangles and a sloped source.

```sh
printf '%s\n' 'usemtl Field' 'v 0 0 0' 'v 1 0 0' 'v 1 1 0' 'v 0 1 0' 'vt 0 0' 'vt 1 0' 'vt 1 1' 'vt 0 1' 'f 1/1 2/2 3/3' 'f 1/1 3/3 4/4' > field-bake.obj
printf '%s\n' 'v 0 0 .1' 'v 1 0 .1' 'v 1 1 .35' 'v 0 1 .35' 'f 1 2 3' 'f 1 3 4' > field-relief.obj
liris sculpt import field-bake.json field-bake.obj
liris sculpt set-detail-source field-bake.json field-relief.obj --name 'Sloped surface' --if-revision 0
liris sculpt read-detail-source field-bake.json
liris sculpt bake field-bake.json field-relief.png --map detail-normal --material Field --tile 1001 --size 128 --frontal 0.5 --rear 0 --if-revision 1
liris sculpt set-mesh-map field-bake.json field-relief.png --map normal --material Field --tile 1001 --if-revision 1
liris sculpt clear-detail-source field-bake.json --if-revision 2
liris sculpt undo field-bake.json --if-revision 3
```

The source is embedded in the native project. The bake starts at the frontal limit, traces inward and uses the first front-facing surface within the two limits. Enter each distance as a fraction of the evaluated target bounds, from 0 through 4, with at least one positive value. Misses and uncovered pixels are neutral. When writing to a file the command reports hits and misses. Review these counts before assigning the map.

### Use normal and occlusion maps on a material

After baking **Tangent-space normal** or **Ambient occlusion**, choose **Apply to material**, then **View material**. A world-space normal bake is available for download only. To bring in a PNG from another tool, open **Textures**, choose the material and tile, then select a map kind under **Mesh maps** and choose **Assign PNG**. Replacing or removing a map is undoable.

```sh
liris sculpt import mapped-panel.json panel.obj
liris sculpt set-mesh-map mapped-panel.json panel-normal.png --map normal --material Default --tile 1001
liris sculpt set-mesh-map mapped-panel.json panel-ao.png --map ambient-occlusion --material Default --tile 1001
liris sculpt render mapped-panel.json applied.png --view material
liris sculpt export-mesh-map mapped-panel.json stored-ao.png --map ambient-occlusion --material Default --tile 1001
liris sculpt remove-mesh-map mapped-panel.json --map normal --material Default --tile 1001
liris sculpt remove-mesh-map mapped-panel.json --map ambient-occlusion --material Default --tile 1001
```

Input and output accept `-` for standard streams. Use `--if-revision N` to pin the saved revision. Each material tile can have one tangent-space normal and one ambient occlusion map, independent of its color texture. Normal maps change the direction used for lighting. Ambient occlusion darkens the indirect light. Both affect **Material** previews and rendered PNGs. OBJ and GLB export omit these maps, so download them separately when sharing.

Supply noninterlaced PNGs with linear 8-bit or 16-bit samples. Use RGB for tangent-space normals and grayscale for occlusion. Each side may be up to 1,024 pixels and each input may be up to 8 MiB. Export writes linear 16-bit samples. Each normal map counts as two images and each occlusion map as one against the shared texture pixel budget. A project can hold 32 mesh maps.

### Add color textures

With an OBJ open, choose **Textures**, select the material and UV tile, then use **Set PNG**. **Color** shows the base colors without lighting. **Shaded** adds lighting. Transparent areas show the material's default color.

Use the panel above and the `lake.png` image from Render a PNG to try the same workflow from the CLI.

```sh
liris sculpt inspect model.json
liris sculpt set-texture model.json lake.png --material Default --tile 1001 --if-revision 3
liris sculpt render model.json preview.png --view color
liris sculpt export-texture model.json saved.png --material Default --tile 1001
liris sculpt remove-texture model.json --material Default --tile 1001
liris sculpt undo model.json
```

Each name in `sculpt.summary.materials` has a list at the same index in `sculpt.material_tiles`. Only tiles occupied by that material can receive a texture. UV tile numbers start at 1001, advance by one across a row and by ten up a row. Assigning another PNG replaces the texture for that material and tile. Liris embeds the normalized pixels and lists assigned images in `sculpt.textures`. Use `-` to supply or receive a PNG over standard streams.

Use static 8-bit RGB or RGBA sRGB PNG files up to 16 MiB and 4,096 pixels per side. Each project supports up to 16 texture assignments with a combined limit of 16,777,216 pixels. The project file size limit also applies. OBJ export preserves material names. For OBJ, export the textures separately.

### Paint a texture tile

Choose **Textures**, select a material and tile, then choose **Create texture** on an empty tile or **Paint texture** on an assigned one. Drag to paint or erase. To place a single mark with the keyboard, focus the canvas, move with the arrow keys and press Space. **UV wire** shows how the faces of the mesh fit onto the image. Choose **Done** to see the texture on the model.

The example starts another project with the panel from above and paints a curved stripe on its base color.

```sh
liris sculpt import stripe.json panel.obj
liris sculpt create-texture stripe.json --material Default --tile 1001 --width 256 --height 256 --background '#2444c6'
liris sculpt paint-texture stripe.json --material Default --tile 1001 --points '[[40,96],[75,72],[128,64],[181,72],[216,96]]' --color '#f55821' --size 24 --hardness 0.8 --if-revision 1
liris sculpt paint-texture stripe.json --material Default --tile 1001 --mode erase --points '[[128,64]]' --size 12
liris sculpt export-texture stripe.json stripe.png --material Default --tile 1001
liris sculpt render stripe.json panel-color.png --view color
```

Coordinates start at the top left of the texture in pixels. Brush size is the diameter. Optional pressure is the third number in a point. Use `--pressure size`, `opacity` or `both` to apply it. Hardness, opacity and flow range from 0 to 1. Spacing is a fraction of the diameter. The brush mixes colors in linear light and the eraser lowers alpha. The default background is transparent.

Each stroke updates one tile. Use `create_texture` and `paint_texture` in an `apply` batch to create and paint in one revision. Creating a texture refuses to replace an occupied tile. The editor can undo and redo strokes from the current session. Use project undo outside the editor for earlier changes. If another process updates the project during a stroke, check the saved texture before trying again. Complex strokes and large textures count toward the shared 36 million pixel work limit per batch.

### Share a painted model

Choose **Sculpt → Model → Download GLB** or **Download USDZ** to save the transformed mesh and its material maps together. Apply any pending transform edits first. Choose **Download OBJ** for geometry and material names alone.

```sh
liris sculpt export stripe.json painted.glb --if-revision 3
liris sculpt export stripe.json - --format glb > streamed.glb
liris sculpt export stripe.json painted.usdz --if-revision 3
liris sculpt export stripe.json painted.usd --if-revision 3
```

A `.glb` filename selects binary glTF 2.0. A `.usdz` filename or `--format usdz` selects a self-contained USD package with a USDA scene, Y-up geometry in meters and embedded textures. Open the exported package in a USD viewer. A GLB keeps the skeleton and the clips of a character, as [Take a character to a game engine](#take-a-character-to-a-game-engine) says. The other formats have the mesh in its pose. `export` writes one object, and `export-scene-glb` writes all of them. The answer of the command names what is missing in `left_out`. Liris imports OBJ and GLB. Standard output defaults to OBJ. File export refuses to replace an existing file, unless you add `--overwrite true`.

For editable USD text choose **Download standalone USD** in Studio. Extract the ZIP and keep `model.usd` alongside its texture folder. In the CLI, use a new `.usd` or `.usda` path. Both select USDA text with Y-up geometry in metres. Companion textures go into a separate folder named for the destination. Move the scene and folder together. A standalone scene can include tangent-space normal and ambient occlusion maps. Streaming to `-` requires a scene with no texture files.

If a material has one color texture without transparent pixels, or with a cutout, the export contains the original picture. Materials with the same picture share one copy. In all other cases, these formats pack the color tiles for each material into a PNG atlas. Tiles use the largest assigned width and height for that material. Sculpt fills gaps and transparent areas with the material color, so exported surfaces are opaque. A material with a cutout keeps its holes. A material with a repeated texture keeps its texture coordinates. Viewers can blend adjacent tile edges during filtering. The output includes base color, any saved roughness and metallic maps, positions, normals, triangle indices and texture coordinates. Keep the original project for editable strokes, assigned normal and occlusion maps, and history.

Each atlas is limited to 8,192 pixels per side, with 33,554,432 pixels total across atlases and 32 MiB for each exported file. Original pictures and shared copies do not count. If an export needs too many pixels, the error names the material and its size. Widely separated UV tiles can exceed these limits. If the coordinates lose precision and a triangle collapses at export, move the model closer to the origin or use OBJ.

### Open a binary glTF model

Choose **Open mesh** for a new project or **Place mesh** to add a model to the current one. A single undo removes the placed mesh and its color textures together.

```sh
liris sculpt import reopened-model.json painted.glb
liris sculpt inspect reopened-model.json
liris sculpt export-texture reopened-model.json imported-color.png --material Default --tile 1001
liris docs new gallery.json
liris sculpt place gallery.json streamed.glb --if-revision 0
liris sculpt undo gallery.json
```

The CLI recognizes binary glTF from the file header, including on standard input. Use a self-contained GLB 2.0 file up to 32 MiB. Each mesh in the file becomes one object, up to 128. Its id comes from its name in the file: `Front Door` becomes `front-door`. If the file holds one object, the id comes from the name of the file. If it holds several, `read-scene` shows the name of the file as their `collection`. Parents stay. A node without a mesh only moves its children. **Place mesh** adds the objects to the scene, and an id that is already in use gets a number.

Read the `report` in the answer of `import`. It lists the objects, their sizes, the materials and the clips in the file. `skipped` names each part of the file that Liris does not show, where it is, and what the effect is. Optional glTF extensions, cameras, lights, emission, vertex colors and custom attributes are skipped. The import refuses only what it cannot show correctly: external files, mesh compression, other extensions that the file marks as required, and bones with a skew or a negative scale. [Pose a character from a GLB](#pose-a-character-from-a-glb) shows what to do with a skeleton. The error names the part of the file and what to do.

Embedded PNG and JPEG base-color textures become editable textures on tile 1001, up to 4096 pixels per side. A metallic-roughness texture restores both scalar channels on the base layer, resized to the color texture if necessary. Materials without a texture keep their color, roughness and metallic values. Texture repeats, single-sided materials and alpha cutouts also stay. A blended material becomes a cutout, because Sculpt has no partial transparency. Normal and occlusion textures are omitted. All textures together hold up to 33,554,432 pixels. Materials that share a picture without layers count it once. A packed material texture costs four times its pixel count.

### Stack color layers on a texture

In the texture editor, choose **Add layer** to work above the existing paint. Choose a transparent start or a solid color. The canvas shows just the selected layer for painting and erasing. Turn on **Composite** to check all visible layers together. Turn it off to resume painting. Save layer settings before switching layers. If the project changes while you edit settings, review the latest values before saving.

```sh
liris sculpt add-texture-layer reopened-model.json --material Default --tile 1001 --layer glint --name Highlights
liris sculpt paint-texture reopened-model.json --material Default --tile 1001 --layer glint --points '[[32,40],[90,62],[180,48]]' --color '#ffd88a' --size 22
liris sculpt set-texture-layer reopened-model.json --material Default --tile 1001 --layer glint --blend screen --opacity 0.7 --if-revision 2
liris sculpt duplicate-texture-layer reopened-model.json --material Default --tile 1001 --layer glint --new-layer glow
liris sculpt set-texture-layer reopened-model.json --material Default --tile 1001 --layer glow --index 1 --visible false
liris sculpt inspect reopened-model.json
liris sculpt remove-texture-layer reopened-model.json --material Default --tile 1001 --layer glow
liris sculpt export-texture reopened-model.json highlights.png --material Default --tile 1001
liris sculpt flatten-texture reopened-model.json --material Default --tile 1001
liris sculpt undo reopened-model.json
```

Each material and tile starts with a single implicit layer named **Base** with ID `base`. Adding a layer puts it on top. Pass `--background '#345678'` to start with solid paint. Duplicating a layer creates an independent copy immediately above it. Use `--index 0` to move a layer to the bottom. The `sculpt.textures[].layers` array lists layers from bottom to top. Once present, painting needs a visible layer ID. Use up to 64 ASCII letters, digits, hyphens or underscores for IDs. Layer names may contain up to 128 characters.

Blend modes are `normal`, `multiply`, `screen` and `add`. Blending uses linear light. The CLI takes opacity from 0 to 1. Studio shows percentages. PNG and GLB export use the saved composite. **Flatten** keeps the composite as a single texture, discarding hidden layers and individual settings. Undo restores them. Flatten before replacing a layered PNG.

A tile can have up to 16 layers including the base. Each explicit layer and the saved composite count separately toward the project’s 16,777,216 texture pixels, including hidden layers and duplicate images. For example, a single 2048 × 2048 tile has room for three layers plus the composite. A full 4096 × 4096 texture can only be painted as a plain texture.

### Edit selected texture layers together

In **Sculpt → Textures → Paint texture**, open **Selected layer actions**. Check layer IDs for the current material and tile, then choose show, hide, move, duplicate or remove. Preview the resulting order and visibility, then apply one undoable edit. The review displays layers from top to bottom. The move field starts at 1 for the bottom position.

```text
liris sculpt preview-texture-stack mesh.json --spec '{"material":"Card","tile":1001,"layers":["ink","shade"],"action":{"kind":"move","index":2}}' --if-revision 5
liris sculpt edit-texture-stack mesh.json --spec '{"material":"Card","tile":1001,"layers":["ink","shade"],"action":{"kind":"move","index":2}}' --if-revision 5
```

Find layer IDs and the saved revision with `sculpt inspect mesh.json`. Move requires a contiguous block. Its CLI index is the final zero-based position from the bottom. For duplication, use `"kind":"duplicate","new_ids":["ink-copy","shade-copy"]` in the action. Pair each new ID with the corresponding input ID. Copies preserve original relative order, channel data, masks and editable decals. The texture keeps at least one layer and allows at most sixteen. Preview and apply require the saved revision.

### Blend texture channels independently

In **Sculpt → Textures → Paint texture**, select a paint layer and open **Channel blending**. Inspect the effective opacity and blend for base color, roughness and metallic. Override either property on the channels present, preview the settings and apply one undoable edit. Use **Use layer defaults** to clear both channel overrides. A channel can also inherit just one property.

```text
liris sculpt read-texture-channel-mix mesh.json --spec '{"material":"Badge","tile":1001,"layer":"ink"}' --if-revision 5
liris sculpt preview-texture-channel-mix mesh.json --spec '{"material":"Badge","tile":1001,"layer":"ink","channels":{"base-color":{"kind":"set","opacity":0.25,"blend":"multiply"}}}' --if-revision 5
liris sculpt edit-texture-channel-mix mesh.json --spec '{"material":"Badge","tile":1001,"layer":"ink","channels":{"base-color":{"kind":"set","opacity":0.25,"blend":"multiply"}}}' --if-revision 5
```

Supported blends are `normal`, `multiply`, `screen` and `add`. A saved override replaces the matching layer property. Source coverage, layer visibility and the enabled mask still apply. The texture and scalar composite exports, GLB and contributing-layer inspection use the effective settings. Individual layer plane exports keep the raw paint. Removing a scalar plane clears its overrides.

### Paint a layer mask

In the texture editor, select a layer and choose **Add mask**. A white background shows the layer. Black hides it. Set the paint target to **Layer mask** to paint gray values. In Studio, 100% ink reveals and 0% hides. Use the eraser to bring back the background. Select **Composite** to check the result.

```sh
liris sculpt add-texture-mask reopened-model.json --material Default --tile 1001 --layer glint --background black
liris sculpt paint-texture-mask reopened-model.json --material Default --tile 1001 --layer glint --points '[[40,42],[92,62],[168,50]]' --value 0.85 --size 52 --hardness 0.4
liris sculpt export-texture-mask reopened-model.json glint-mask.png --material Default --tile 1001 --layer glint
liris sculpt set-texture-mask reopened-model.json --material Default --tile 1001 --layer glint --enabled false
liris sculpt set-texture-mask reopened-model.json --material Default --tile 1001 --layer glint --enabled true --background white
liris sculpt invert-texture-mask reopened-model.json --material Default --tile 1001 --layer glint
liris sculpt clear-texture-mask reopened-model.json --material Default --tile 1001 --layer glint
liris sculpt remove-texture-mask reopened-model.json --material Default --tile 1001 --layer glint
```

The CLI takes a linear `--value` from 0 to 1, defaulting to 1. The other brush settings and pixel coordinates match `paint-texture`. A mask changes the layer’s contribution to the composite without changing its paint. Changing the background preserves painted areas. Inverting changes both the background and painted values. Clearing keeps the current background. Disabling bypasses the mask and keeps it for later.

**Download mask** and `export-texture-mask` save the enabled mask across the entire tile as a 16-bit grayscale PNG. Use `-` for standard output. A mask counts as another tile image toward the texture pixel limit, even when disabled.

### Import a texture layer bitmap mask

Open **Textures → Paint texture**, choose the layer and open **Mask → Import bitmap mask**. Choose a grayscale PNG with the selected tile’s exact dimensions. For a layer that already has a mask, choose **Replace the selected layer’s mask**. The import is one undoable edit. The bitmap remains editable with the mask brush, eraser, invert and clear controls.

```text
liris sculpt import-texture-mask scene.json scan.png --material Stone --tile 1001 --layer base --if-revision 3
liris sculpt import-texture-mask scene.json - --material Stone --tile 1001 --layer base --replace true --if-revision 4 < replacement.png
liris sculpt export-texture-mask scene.json mask.png --material Stone --tile 1001 --layer base --if-revision 5
```

Use an 8-bit or 16-bit grayscale PNG up to 16 MiB. Liris keeps row order and exact 16-bit codes, and multiplies each 8-bit code by 257. It treats the values as scalar mask values without color conversion. Alpha, PNG transparency, animation, embedded color profiles and resizing are unsupported. A new mask is enabled with a black erase background. Replacement keeps the previous background and enabled setting. **Download mask** and the CLI exporter write the evaluated enabled mask as 16-bit grayscale, including pixels outside UV coverage. CLI export accepts a dash for stdout and refuses to overwrite an existing path.

### Invert a texture mask while keeping its clear color

In the texture layer mask controls, choose **Invert mask values** to invert the whole evaluated tile and keep the saved background. Each 16-bit code becomes 65,535 minus its previous value. The result has full coverage, including areas that were previously unpainted or partly painted. **Erase** and **Clear** reveal the saved background. Changing the background afterward changes what those controls reveal and leaves the fully covered samples intact.

```text
liris sculpt invert-texture-mask-values scene.json --material Stone --tile 1001 --layer base --if-revision 6
liris sculpt clear-texture-mask scene.json --material Stone --tile 1001 --layer base --if-revision 7
```

Use **Invert mask and background** or the existing CLI verb **invert-texture-mask** when the background should also flip. Both inversions are undoable. The value-only CLI and batch edit require the current revision.

### Copy a texture layer mask

In **Paint texture**, choose the destination paint layer. Under **Mask**, choose the source in **Copy mask from**. Review any existing destination and check the replacement field if you want to overwrite it. Choose **Copy to selected layer**. Use **Undo texture edit** to restore the previous destination.

`sculpt copy-texture-mask` takes the material, tile, source and destination layer IDs and saved revision. Use `--replace true` for an existing mask. Copying preserves the 16-bit values, enabled flag and mask background inside that tile. Later paints can change either layer independently.

### Project an editable image decal

In Sculpt, open **Textures**, select an existing material and UV tile, and choose **Decals**. Pick a local PNG for a new decal or select a saved decal to reposition it. Set the center, normal, up direction, size, roll and depth in base-mesh coordinates. Inspect the UV and model previews before applying.

Only front-facing surfaces within the depth slab receive the projection. Limit depth when nearby surfaces should stay clear. Overlapping UV texels that would share the decal are refused. Use the texture layer’s mask, opacity or order to change the composite while keeping the projector editable. Remove or flatten the decal before replacing its base mesh or UVs or adding modifiers.

```text
liris sculpt read-texture-decals panel.json --if-revision 2
liris sculpt preview-texture-decal panel.json --spec '{"action":"set","material":"Enamel","tile":1001,"layer":"mark","projector":{"center":[0.3,0.1,0],"normal":[0,0,1],"up":[0,1,0],"size":[0.8,0.5],"roll":25,"depth":0.15}}' --output decal-review.png --if-revision 2
```

Use `edit-texture-decal` with the reviewed revision to apply. The texture PNG includes the composite’s alpha. GLB bakes the composite through the material atlas and keeps projector editing in the Liris project.

### Paint roughness and metallic channels

Choose a material and UV tile, then open **Paint texture**. Switch the channel to **Roughness** or **Metallic**. The canvas shows a grayscale map. Pick a value and paint or fill the layer. Erasing reveals contributions from lower layers. Turn on **Composite** to check layer order, opacity, blending and masks. Channel values are independent of color paint, so transparent paint layers can carry surface detail.

```sh
liris sculpt fill-texture-channel reopened-model.json --material Default --tile 1001 --layer base --channel roughness --value 0.3
liris sculpt fill-texture-channel reopened-model.json --material Default --tile 1001 --layer base --channel metallic --value 0.75
liris sculpt paint-texture-channel reopened-model.json --material Default --tile 1001 --layer glint --channel roughness --value 0.8 --points '[[32,40],[90,62],[180,48]]' --size 32
liris sculpt paint-texture-channel reopened-model.json --material Default --tile 1001 --layer glint --channel metallic --value 0.15 --points '[[32,40],[90,62],[180,48]]' --size 32
liris sculpt export-texture-channel reopened-model.json roughness.png --material Default --tile 1001 --channel roughness
liris sculpt export-texture-channel reopened-model.json metallic.png --material Default --tile 1001 --channel metallic
liris sculpt remove-texture-channel reopened-model.json --material Default --tile 1001 --layer glint --channel metallic
liris sculpt undo reopened-model.json
```

CLI values range from 0 to 1. Studio shows percentages. The defaults are 0.5 for roughness and 0 for metallic. A mask affects all the channels of its layer together. Use `--mode erase` to remove a stroke’s coverage. Each channel image on a layer counts toward the texture pixel limit.

`export-texture-channel` writes the evaluated channel as a 16-bit grayscale PNG. Use `-` for stdout. Pass `--layer ID` to inspect a single layer over the default value without its mask, opacity or blend settings. Flattening a texture with channel data keeps a single explicit base layer with the baked channels. To replace the texture, remove the channels and flatten again.

The **Material** preview uses both channels. **Shaded** keeps the simpler lighting based on color. Use the channel PNG commands for full-resolution linear data without the camera projection.

### Share material maps in GLB

When a material includes a roughness or metallic channel, GLB adds a second PNG atlas. Green stores roughness and blue stores metallic, both in linear 8-bit values. Red is reserved and set to white. This atlas uses the same tile positions as the base color. Unpainted areas use roughness 0.5 and metallic 0. GLB stores the evaluated results. Keep the Liris project to preserve editable layers, masks, tile assignments and 16-bit precision.

```sh
liris sculpt export reopened-model.json finish.glb
liris sculpt import finish.json finish.glb
liris sculpt export-texture-channel finish.json finish-metallic.png --material Default --tile 1001 --channel metallic
```

## Write in Docs

In Studio, open **Docs** and add a paragraph, or choose **Open text document** to start a project from a file. Click a paragraph on the page to edit it. Choose a style in the inspector. Press Enter to split at the cursor or Ctrl+S (⌘S on Mac) to save the current draft. Pasting multiple lines and saving creates one paragraph per line in a single edit.

Drafts stay in the browser until saved. Exports reflect saved paragraphs. If the CLI saves a change while you type, review the latest paragraph before saving your draft or discard the draft to keep the saved version.

A paragraph has an ID, text and a style. Use the ID to edit a paragraph even after its position changes. The first example creates a document, inserts a paragraph between two others and saves it as Markdown.

```sh
liris docs new story.json
liris docs add-paragraph story.json title --style heading-1 --text "Morning light"
liris docs add-paragraph story.json ending --text "The boat drifts home."
liris docs add-paragraph story.json opening --text "The ridge glows." --after title --if-revision 2
liris docs set-paragraph story.json ending --style quote
liris docs inspect story.json opening
liris docs export story.json story.md --format md
liris docs export story.json story.txt --format txt
liris docs import copy.json story.txt
```

Use `normal`, `heading-1`, `heading-2`, `heading-3` or `quote` for the style. Adding a paragraph appends it by default. Use `move-paragraph` with a zero-based final index to reorder paragraphs. To add notes to an existing artwork, use the same project file.

```sh
liris docs move-paragraph story.json ending --index 1
liris docs remove-paragraph story.json opening
liris docs undo story.json
liris docs add-paragraph scene.json caption --text "A badge crosses the frame."
liris docs export scene.json - --format txt
```

TXT import reads UTF-8 and assigns IDs starting at `p-1`. Each line becomes a paragraph, including blank lines and a final empty line after a newline. TXT export uses CRLF line endings and drops styles. Markdown includes headings and quotations, escapes formatting characters and skips empty paragraphs. Keep the project file to preserve IDs, styles and history. Use `-` to read TXT from standard input or write an export to standard output.

Each project accepts up to 4,096 paragraphs, 64 KiB per paragraph and 1 MiB of UTF-8 paragraph text in total. TXT imports are limited to 1 MiB including line endings.

### Calculate an order in Sheets

Open **Docs → Sheets** and choose **New sheet**. Select a cell and type, or double-click to edit its saved input in the formula bar. Enter saves and moves down, Tab moves right, Alt+Enter inserts a line break and Escape discards the selected draft. Type a cell or range such as `B2:C3` in the address box to jump there. Paste tab-separated rows into the grid to update a block in one edit. If another writer saves first, review the saved input before applying your draft.

```sh
liris docs new supplies.json
liris docs add-sheet supplies.json orders --name 'Orders'
liris docs set-range supplies.json orders A1 --values '[["Item","Units","Price","Total"],["Tea",3,2.25,"=B2*C2"],["Coffee",2,4.5,"=B3*C3"],["Total",null,null,"=SUM(D2:D3)"]]'
liris docs set-cell supplies.json orders F2 --input '=SEQUENCE(B2,2,10,2)'
liris docs set-cell supplies.json orders H2 --input '=SUM(F2#)'
liris docs read-range supplies.json orders A1:H4
liris docs set-cell supplies.json orders B2 --input 4 --if-revision 4
liris docs read-range supplies.json orders D2:H5
liris docs clear-range supplies.json orders F2:H5
liris docs rename-sheet supplies.json orders --name 'Café orders'
liris docs inspect supplies.json
```

The initial total in D4 is 15.75. The formula in F2 fills three rows and two columns with even numbers starting at 10. H2 sums that entire range using `F2#`. Changing B2 to 4 updates D4 to 18 and expands the range through G5. H2 changes from 90 to 136. Entering a value inside the output blocks the array with `#SPILL!`. Clear the blocking cell to restore it.

Use stable sheet IDs in commands. `read-range` returns a revision and rectangular rows with `null` for empty cells. `docs inspect` lists populated cells by address in `docs.sheets`. Each saved input has a calculated `value` or an `error`. An array's first cell reports `spill_range`, and the other cells have `spill_from` instead of an input. For batch writes, pass a rectangular JSON array to `--values` or read it from stdin with `--values -`. An empty string or JSON null clears a cell. Prefix text with an apostrophe to keep a literal such as `001` or `=A1`.

Formulas support same-sheet and cross-sheet A1 references, ranges, arithmetic, comparisons, concatenation with `&`, `SUM`, `MIN`, `MAX`, `COUNT`, `AVERAGE`, `IF`, `IFERROR` and `SEQUENCE`. The document can hold 16 sheets with addresses from A1 through IV65536. Each read or edit spans up to 16,384 cells. All sheets together can hold 16,384 populated cells including array outputs, with 4,096 UTF-8 bytes per input and 1 MiB each for total input and calculated text. Calculation depth and work are bounded. Sheets share project history with paragraphs and artwork. TXT, Markdown and DOCX exports contain only the paragraphs.

### Format a range

Drag across a range, extend a selection with Shift and the arrow keys, or type a range in the address box. Choose **Format** or press Ctrl+Shift+F with the grid focused. On a Mac use Command+Shift+F. Only the properties you change apply to the whole selection. If another writer saves first, review the updated formatting before applying your changes.

```sh
liris docs format-range supplies.json orders A1:D1 --bold true --fill '#124b42' --color '#f7ffe5' --align center
liris docs format-range supplies.json orders C2:D4 --number-format currency --decimals 2
liris docs format-range supplies.json orders D4 --underline true
liris docs read-range supplies.json orders C2:D4
```

D4 displays `$18.00` and keeps its value of 18 and its formula. A formatted number has a `display` string alongside its `value`. The optional `styles` map in `read-range` or an inspected sheet includes only addresses with formatting, including styled blank cells and array outputs. Calculations, delimited exports and mail merge use the underlying values.

Set `--bold`, `--italic`, `--underline` or `--strike` to `true` or `false`. Use `#RRGGBB` or `auto` for text color and fill. Alignment accepts `left`, `center`, `right` or `auto`. Choose `number`, `percent` or `currency` for fixed decimals, percentages or dollar amounts. Precision defaults to two places and accepts zero through nine. Setting decimals alone changes general numbers to fixed decimals. Use `--number-format general` to reset the number format and precision.

Use `--clear true` alone to remove all formatting from a range. The separate `clear-range` command removes contents and leaves styles in place. A workbook can hold 16,384 styled cells across all sheets. A batch of `format_range` operations may visit up to 65,536 positions, counting overlapping ranges each time.

### Keep a dropdown in sync with a sheet

Use one row or column of cells as the choice list. In **Docs → Sheets → Validation**, set **List source** to **Use a cell range**, select a sheet and enter the addresses. To use a range on the current sheet, pass `--source D1:D6`. For another sheet, include its ID.

```sh
liris docs new bookings.json
liris docs add-sheet bookings.json trips --name 'Trips'
liris docs add-sheet bookings.json stops --name 'Possible stops'
liris docs set-range bookings.json stops A1 --values '[["Jetty"],["Cove"],["Ridge"]]'
liris docs set-list-validation bookings.json trips B2:B9 --source 'stops!A1:A3' --if-revision 3
liris docs read-list-validation-options bookings.json trips B2 --if-revision 4
liris docs set-cell bookings.json trips B2 --input Cove --if-revision 4
liris docs set-cell bookings.json stops A2 --input Beach --if-revision 5
liris docs read-list-validation bookings.json trips B2:B9 --if-revision 6
liris docs set-cell bookings.json trips B2 --input Beach --if-revision 6
liris docs export bookings.json bookings.xlsx --if-revision 7
```

The cell keeps its old value when the source changes. Review the invalid cells, then decide which ones to update. `read-list-validation-options` returns choices in source order, omitting empty cells and retaining duplicates. Use each choice’s `input` to preserve its type. XLSX exports use an absolute range or a workbook name that points to the other sheet.

### Choose cell values from a list

Open **Docs → Sheets → Validation**. Select a range and enter the choices. **Stop** rejects an invalid change, including a multi-cell paste. **Warn** keeps the edit and marks the cells to review. To check a value without saving it, use `check-list-validation`.

```sh
liris docs new packing.json
liris docs add-sheet packing.json gear --name 'Packing list'
liris docs set-range packing.json gear A1 --values '[["Gear","Status"],["Flask","Packed"],["Lamp","Check"]]'
liris docs set-list-validation packing.json gear B2:B6 --values '["Check","Packed","Leave"]' --if-revision 2
liris docs check-list-validation packing.json gear B3 --input Packed --if-revision 3
liris docs set-cell packing.json gear B3 --input Packed --if-revision 3
liris docs set-list-validation packing.json gear B4:B6 --values '["Check","Packed","Leave"]' --policy warn --if-revision 4
liris docs set-cell packing.json gear B4 --input Review --if-revision 5
liris docs read-list-validation packing.json gear B2:B6 --if-revision 6
liris docs export packing.json packing.xlsx --if-revision 6
liris docs import packing-copy.json packing.xlsx
liris docs read-list-validation packing-copy.json sheet-1 B2:B6
liris docs clear-list-validation packing.json gear B6 --if-revision 6
```

Rules leave existing cells intact. Compare literal values without regard to ASCII case. Use `--allow-blank false` to require an entry. Clearing part of a range preserves the rest. Review the invalid cells before distributing a sheet.

XLSX and XLSM carry inline lists with visible dropdowns and Stop or Warning alerts. Each list allows up to 64 distinct, nonempty strings and 255 UTF-16 units including separators. Commas, double quotes and control characters are excluded. Each sheet supports up to 64 nonoverlapping rectangles covering 16,384 cells in total. Other validation types, unsupported source formulas, custom alerts and hidden dropdowns prevent import. CSV and TSV carry values only.

### Turn a range into a named table

Open **Docs → Sheets**, select a header row and at least one data row, then open **Tables**. Choose a name, style and banding options and select **Create table**. To resize, select the new range, choose the existing table in **Tables** and apply **Use selection**. The new range must overlap the old one and keep the same header row. **Convert to range** keeps cell contents, formulas and direct formatting.

```sh
liris docs new shop.json
liris docs add-sheet shop.json catalog --name Products
liris docs set-range shop.json catalog A1 --values '[["Item","Units","Price","Value"],["Tea",4,3,"=B2*C2"],["Cocoa",2,5,"=B3*C3"]]'
liris docs add-table shop.json catalog stock --range A1:D3 --name Inventory
liris docs read-table shop.json catalog stock
liris docs set-table shop.json catalog stock --range A1:D4 --style TableStyleMedium9 --first-column true
liris docs set-range shop.json catalog A4 --values '[["Coffee",3,7,"=B4*C4"]]'
liris docs read-table shop.json catalog stock
liris docs remove-table shop.json catalog stock
liris docs undo shop.json
```

Use the table ID (`stock`) for edits even after a rename. `read-table` returns the revision, sheet ID, table settings, resolved column names and calculated rows without the header. Inspect `docs.sheets[].tables` to list definitions. Valid styles are `TableStyleMedium2` (default), `TableStyleMedium4`, `TableStyleMedium9` and `TableStyleLight9`. Set `--banded-rows`, `--banded-columns`, `--first-column` and `--last-column` to `true` or `false`.

Headers become literal text. Blank headings get a name such as `Column3`. Duplicates gain a numeric suffix, ignoring case. Prefix a numeric heading with an apostrophe to keep leading zeros. Formula and spill headers are rejected. Table names must be unique across the workbook, ignoring case. Start with an ASCII letter or underscore, then use ASCII letters, digits, underscores and periods. Cell references, `R` and `C` are reserved. Table names and headings each allow up to 255 UTF-8 bytes.

Tables cannot overlap. A workbook accepts up to 32 tables, each covering at most 16,384 positions. Table formulas use ordinary cell addresses. Structured references, total rows, filters and sorting are outside this workflow. XLSX preserves supported tables by name, including their ranges, headers, style, banding and column emphasis. CSV and TSV only contain cell values.

```sh
liris docs export shop.json catalog.xlsx
liris docs import catalog-copy.json catalog.xlsx
liris docs read-table catalog-copy.json sheet-1 table-1
liris docs import catalog-cells.json catalog.xlsx --without-tables
```

On import, each sheet gets new table IDs starting at `table-1`. Find them with `liris docs inspect catalog-copy.json`. The table above keeps its name `Inventory`.

### Highlight cells by value

In **Docs → Sheets → Conditional colors**, choose a rectangular range, a comparison and a number. Set the background, the text color or both. This example turns low stock red and marks the reorder window in yellow.

```sh
liris docs new inventory.json
liris docs add-sheet inventory.json stock --name Stock
liris docs set-range inventory.json stock A1 --values '[["Item","Boxes","Units"],["Tea",3,"=B2*4"],["Cocoa",1,"=B3*4"],["Mint",2,"=B4*4"]]'
liris docs add-highlight-rule inventory.json stock C2:C4 --comparison less_than --threshold 6 --if-revision 2
liris docs add-highlight-rule inventory.json stock C2:C4 --comparison between --threshold 6 --upper 10 --fill '#FFE299' --if-revision 3
liris docs read-highlight-rules inventory.json stock C2:C4 --if-revision 4
liris docs read-range inventory.json stock A1:C4 --if-revision 4
liris docs export inventory.json inventory.xlsx
liris docs import stock.json inventory.xlsx
liris docs clear-highlight-rules inventory.json stock C3 --if-revision 4
liris docs undo inventory.json --if-revision 5
```

New rules have first priority. Each color comes from its first matching rule. Use `--stop-if-true true` to skip lower rules on a match. Clearing a range removes each entire rule that intersects it. The calculated colors stay separate from the cell's direct style and update as formulas change.

The eight comparisons are `greater_than`, `greater_than_or_equal`, `less_than`, `less_than_or_equal`, `equal`, `not_equal`, `between` and `not_between`. Blanks compare as zero, text and booleans sort above numbers, and errors do not match. Between comparisons take ordered inclusive bounds. A sheet holds up to 64 rules, covering at most 65,536 cell positions across the workbook in total. XLSX import rejects unsupported rule types, multi-area rules, formula thresholds and unsupported styles.

### Inspect records behind a pivot value

Use the pivot report controls in **Docs → Sheets** to include selected labels, sort by aggregate or label and choose which grand totals to keep. Select a value or a total and choose **Show details** to copy its contributing records into a sheet. For agents, `read-pivot-details` returns current row numbers and calculated values without changing the project.

```sh
liris docs new markets.json
liris docs add-sheet markets.json orders
liris docs set-range markets.json orders A1 --values '[["District","Month","Crates"],["Cove","May",6],["Cove","May",4],["Bay","June",12],["Bay","May",18],["Hill","June",20]]'
liris docs add-pivot markets.json orders crates --range A1:C6 --at F2 --rows District --columns Month --values Crates --function sum --if-revision 2
liris docs set-pivot markets.json orders crates --row-sort total-desc --column-sort label-desc --row-items '["Cove","Bay"]' --grand-totals columns --if-revision 3
liris docs read-pivot markets.json orders crates
liris docs read-pivot-details markets.json orders crates G4 --if-revision 4
liris docs show-pivot-details markets.json orders crates G4 --into receipts --name 'Source rows' --if-revision 4
liris docs read-range markets.json receipts A1:C2
liris docs undo markets.json --if-revision 5
```

Use `--row-items all` or `--column-items all` to remove an inclusion filter. Filter matching ignores letter case. Grouping preserves typed values. Aggregate errors sort last. Refresh stale reports before drilling down. The new sheet contains calculated values in source order and sits immediately before the source sheet.

### Summarize a range with a pivot report

In **Docs → Sheets**, select the source including its header row, then open **Pivot**. Choose a row field, an optional column field, a value field and a calculation. Enter a starting cell for the report or select **Find open space**. Select **Create report**. To recalculate after editing the source, select a cell in the report, open **Pivot** and choose **Refresh**.

```sh
liris docs new regions.json
liris docs add-sheet regions.json sales
liris docs set-range regions.json sales A1 --values '[["Region","Product","Sales"],["East","Fig",10],["West","Rose",12],["West","Fig",24],["East","Rose",11]]'
liris docs add-pivot regions.json sales revenue --range A1:C5 --at E2 --rows Region --columns Product --values Sales --function sum
liris docs read-pivot regions.json sales revenue
liris docs set-cell regions.json sales C2 --input 40
liris docs refresh-pivot regions.json sales revenue
liris docs read-range regions.json sales H6
liris docs set-pivot regions.json sales revenue --columns '' --function average
liris docs read-pivot regions.json sales revenue
liris docs remove-pivot regions.json sales revenue
liris docs undo regions.json
```

The first report totals 57. After refresh it totals 87. The last report averages sales by region. `read-pivot` returns the revision, sheet ID, settings, output range and saved rows including headings and totals. Inspect `docs.sheets[].pivots` to find report IDs. Supported calculations are `sum`, `count`, `count-numbers`, `distinct-count`, `average`, `min`, `max` and `product`. Each grand total uses the underlying records.

Source and report must share a sheet. Use unique text headings. To capture a named table’s current range, replace `--range A1:C5` with `--table TABLE_ID`. If the table grows, repeat `--table TABLE_ID` with `set-pivot` to include its new rows. Changing report settings also recalculates the report.

Report cells support formatting and can feed formulas and charts. The entire rectangle, including blank intersections, is reserved until you remove or move the report. A refresh that would overwrite other data fails without changing the saved report. A workbook supports up to 16 reports within its existing cell limits. Keep the Liris project for refresh and editing. XLSX, CSV and TSV exports carry the displayed report cells without the pivot definition.

### Chart a range

In **Docs → Sheets**, select the cells, including any labels. Open **Charts** and choose **Create chart**. Use **New chart** to add another. Change the data range, chart type, series direction, title, headers or legend and choose **Save chart**. **Actual size** lets you scroll the full chart on smaller screens. **Fit** restores the scaled preview. Choose **Download SVG** for the saved chart.

```sh
liris docs new sales.json
liris docs add-sheet sales.json shop --name Orders
liris docs set-range sales.json shop A1 --values '[["Month","Online","Store"],["Jan",21,14],["Feb",32,20],["Mar","=B3+4",27]]'
liris docs add-chart sales.json shop trend --range A1:C4 --kind column --title 'Monthly orders'
liris docs read-chart sales.json shop trend
liris docs set-cell sales.json shop B3 --input 41
liris docs set-chart sales.json shop trend --kind line --by columns --legend bottom
liris docs export-chart sales.json shop trend orders.svg
liris docs export-chart sales.json shop trend - > copy.svg
liris docs remove-chart sales.json shop trend
liris docs undo sales.json
```

The March online total changes from 36 to 45 when you edit B3. Charts use saved, calculated cell values. Blanks, errors and nonnumeric values leave gaps. Chart settings appear in `docs.sheets[].charts` in the inspection result. Use `read-chart` for the revision, categories and series with `null` at gaps.

Choose `column`, `bar`, `line` or `area`. Use `--by rows` to plot each row as a series. The default is columns except for a one-row source. Header detection runs when creating a chart or changing the source range. Set `--header-row` and `--header-column` to `true` or `false` to override it. Changing values or switching direction preserves the header choices. Hide the legend with `--legend none`.

An atomic batch can trigger up to 16 intermediate recalculations for chart header detection and table spill checks after cell edits. Put all cell updates first or set both header flags to avoid repeated recalculation.

A workbook supports 16 charts. Each uses a rectangular range on the same sheet with up to 8 series, 128 categories and a single-line title up to 256 UTF-8 bytes. Labels use up to 128 characters and can appear shorter in the image. Export writes an 800 × 480 SVG. Keep the project to edit the chart again. XLSX includes supported charts as editable workbook objects. CSV and TSV contain only cell values.

### Format a range using a conditional formula

In **Docs → Sheets**, open **Highlight rules**. Enter a target range, choose a formula rule and set the fill or text color. Formula references start from the top-left cell of the selected range. Use dollar signs to anchor a row or column. When a dependent cell changes, Studio re-evaluates the colors, including on empty target cells.

```text
liris docs add-highlight-rule ledger.json table B2:C4 --formula '=$A2="due"' --fill '#FFC777' --if-revision 2
liris docs read-highlight-rules ledger.json table
```

Choose a saved rule to replace it and use its current priority with `--replace-priority` for CLI edits. Supported bounded scalar expressions and single-cell references travel as native XLSX expression rules. References that use ranges, external workbooks or sheet-qualified references are outside this workflow. Use **Reload saved rules** after a stale update to review the current version.

### Split a column of delimited text

In **Docs → Sheets**, select a single column or enter its range in **Split column…**. Choose the separator, optionally enter an empty destination cell, then select **Preview split** and **Apply split**. The default destination starts at the source cell. A separate destination keeps the original column intact.

```text
liris docs preview-split-column ledger.json shipments A2:A8 --separator ',' --destination C2 --if-revision 5
liris docs split-column ledger.json shipments A2:A8 --separator ',' --destination C2 --if-revision 5
```

Double quotes protect a separator or line break inside a field. Write a doubled quote for a literal quote inside a quoted field. Blank fields occupy their own column. Leading zeros, Boolean-looking labels and formula-looking fields stay literal. Use a new preview after a revision conflict. Undo restores the original cells.

### Open CSV or TSV and export a sheet

Choose a CSV or TSV file from the project menu or **Docs → Sheets**. Each file opens as a new project with one sheet, `sheet-1`. **Export sheet** downloads the active sheet's saved values. The CLI uses the first sheet unless you pass `--sheet ID`.

```sh
printf 'Item,Units,Price,Total\r\n"Tea, iced",4,2.25,=B2*C2\r\n' > drinks.csv
liris docs import drinks.json drinks.csv
liris docs read-range drinks.json sheet-1 A1:D2
liris docs set-cell drinks.json sheet-1 D2 --input '=B2*C2'
liris docs export drinks.json drinks.tsv --sheet sheet-1
liris docs export drinks.json - --format csv
printf 'Name\tCount\nCup\t4\n' | liris docs import cups.json - --format tsv
```

D2 imports as literal text. Setting its input to the same expression in Liris makes it a formula, so the export contains 9. Delimited files store values and error codes. Keep the project to retain formulas and other sheets. Leading equals signs in imported text stay literal in Liris, but other spreadsheet apps may interpret them as formulas when opening an export. Plain numbers and booleans are recognized on import, so a field such as `001` becomes 1.

Use UTF-8 files of up to 4 MiB. CSV detects commas, semicolons and tabs outside quoted fields and remembers the separator for CSV export. Check `csv_separator` in `docs inspect` to see which one was chosen. An initial separator directive such as `sep=;` overrides detection. TSV uses tabs. Enclose fields containing a separator or a line break in double quotes and double any quotation marks inside. Exports use CRLF line endings and include the rectangle from A1 through the last used row and column, up to 16,384 positions including blanks. File extensions select CSV or TSV. For a pipe, specify `--format csv` or `--format tsv`.

### Add a list to an existing project

In **Docs → Sheets**, choose **Add from file** to create a new sheet in your current project. In **Mail merge**, choose **Add recipients from file** to add the list and select it for your letter. Both accept CSV or TSV and leave the other sheets, paragraphs and artwork in place. Undo removes the whole import in one step.

**Keep values as text** starts checked for recipients. It preserves customer numbers like `009` and amounts like `5.00`. When adding a regular sheet, this option starts unchecked so numbers and booleans can be used in calculations. Both modes keep incoming expressions such as `=B2*C2` as literal text.

```sh
liris docs new invitation.json
liris docs add-paragraph invitation.json invite --text 'Welcome, {{Name}}. Your badge is {{Code}}.'
printf 'Name\tCode\nJoão\t009\nMira\t012\n' | liris docs import-sheet invitation.json guests - --format tsv --as-text --name 'Guest list' --if-revision 1
liris docs preview-merge invitation.json --sheet guests --record 1
liris docs merge invitation.json invitations.docx --sheet guests
```

Use a new sheet ID and a unique name. The name defaults to the ID. Omit `--format` for a file ending in `.csv` or `.tsv`. Include it for stdin. The file and workbook limits also apply to added sheets.

### Import OpenDocument data or preserve an Excel macro project

In **Docs → Sheets**, choose **Open as new project**. An ODS file imports sheet names, text, booleans, numbers and saved formula results. Dates and durations become numeric serials. To continue calculating, enter fresh formulas in the project. Save the workbook as XLSX to pass on your edits.

For XLSM files with VBA, Studio asks before retaining the embedded project. Liris stores the original bytes and code names without executing or editing VBA. Check the fingerprint with `liris docs read-workbook-macros book.json`. The CLI requires `--preserve-vba` on both import and export when the workbook contains VBA.

```sh
liris docs import book.json survey.xlsm --preserve-vba
liris docs read-workbook-macros book.json
liris docs set-cell book.json sheet-1 B2 --input 87 --if-revision 0
liris docs export book.json revised.xlsm --preserve-vba --if-revision 1
liris docs remove-workbook-macros book.json --if-revision 1
liris docs export book.json revised.xlsx --if-revision 2
```

Use **Export sheet → Remove VBA project** before changing the worksheet roster or saving as XLSX. Undo restores the retained project. An earlier revision can still contain the original bytes. Retention covers one unsigned internal VBA project in a supported workbook with visible worksheets. Signed, linked and other unsupported content may prevent import.

### Link sheets and exchange XLSX workbooks

This example continues with `supplies.json`. Commands select sheets by ID, while formulas refer to their names. Use single quotes around names containing spaces or punctuation and double any apostrophe inside the name, as in `='Mira''s Café'!B2`.

```sh
liris docs add-sheet supplies.json totals --name 'Report'
liris docs set-cell supplies.json totals A1 --input "=SUM('Café orders'!D2:D3)"
liris docs rename-sheet supplies.json orders --name Costs
liris docs read-range supplies.json totals A1
liris docs export supplies.json orders.xlsx
liris docs import reopened-orders.json orders.xlsx
liris docs inspect reopened-orders.json
liris docs set-cell reopened-orders.json sheet-1 B2 --input 2
liris docs read-range reopened-orders.json sheet-2 A1
```

A1 totals 18 before export. Renaming the source sheet updates the formula. Editing B2 in the reopened workbook changes the total to 13.5. Deleting a referenced sheet leaves `#REF!` in affected formulas. Undo restores the sheet and its references. You can also use a range such as `Costs!B2:B3` or a spill reference such as `Costs!F2#`.

Open an XLSX file in Studio from the project menu or **Docs → Sheets**. The workbook opens as a new project with sheet IDs `sheet-1`, `sheet-2` and so on in workbook order. Choose **Export sheet → Download XLSX workbook** to write all saved sheets. On the CLI, use a file ending in `.xlsx` or pass `--format xlsx` when reading or writing a pipe. The `--sheet` option applies to CSV and TSV only.

XLSX can carry live column, bar, line and area charts with a rectangular source on the same sheet. The file includes references to source cells and their current calculated results. Liris recalculates the series when opening a workbook. The chart title, series direction and source labels remain editable. A visible legend appears at the bottom. Positions, dimensions and styling use defaults.

```sh
liris docs export sales.json sales.xlsx
liris docs import sales-copy.json sales.xlsx
liris docs inspect sales-copy.json
liris docs set-cell sales-copy.json sheet-1 B3 --input 50
liris docs export sales-copy.json updated.xlsx
liris docs import data-only.json sales.xlsx --without-charts
```

Use `docs inspect` to find the chart IDs on each imported sheet. If a chart cannot be represented, Studio offers **Open without charts**. That option and `--without-charts` omit every chart from the new project and keep supported cells, formatting and formulas. If a table uses an unsupported feature such as a custom style, choose **Open without tables** or use `--without-tables` to omit all table definitions and keep the worksheet data. Each option affects only its own feature. To skip both, use `--without-tables --without-charts`. The original file stays untouched.

XLSX exchange covers sheet names, cell values and supported formulas. Liris expands ordinary shared formulas and recalculates from their inputs when opening a workbook. Direct cell formatting includes bold, italic, single underline, strikethrough, RGB text and solid fills, horizontal alignment and supported fixed decimal, percent and dollar formats. XLSX supports up to 4,095 distinct nondefault cell formats and 4,094 custom fills on export and 4,096 entries per style table on import. Theme colors, row and column styling, dates, other custom formats and sheet layout are omitted. Dates stored as numbers remain serial numbers. Workbooks with macros, external workbook links or unsupported formulas cannot be opened. Input is limited to 16 MiB compressed, 32 MiB expanded and the native grid limits. Export requires Excel-compatible sheet names of up to 31 UTF-16 units. Keep the original file when it contains features outside this scope.

### Format part of a paragraph

Select text in Studio and use **Bold**, **Italic**, **Underline** or **Strikethrough**. **Clear** returns the selection to its paragraph style. Use **Preview** to check the styled paragraph and **Save draft** to save the changes. The editor uses plain text while you type. The available fonts on your device determine which characters you can see.

For the paragraph “The ridge glows.”, the following commands make “ridge” bold and italic, then underline “glows”.

```sh
liris docs format-text story.json opening --start 4 --end 9 --bold true --italic true
liris docs format-text story.json opening --start 10 --end 15 --underline true
liris docs inspect story.json opening
```

Count Unicode scalar values from zero. Include the start and exclude the end. A single emoji such as 🌊 counts as one. Combining marks and joined emoji may occupy several positions. Set `--strike true` to strike through text. Use `false` to turn off a mark explicitly, even if the paragraph style enables it. Use `--clear true` alone with the range to remove all direct formatting there.

A run is a range with the same formatting. The `--runs` option on `add-paragraph` and `set-paragraph` supplies a complete list. Each run must specify at least one mark. Use sorted, nonempty ranges without overlap. Adjacent runs with identical marks merge. Pass `[]` to clear all runs. The limits are 2,048 runs per paragraph and 16,384 per document.

```sh
liris docs set-paragraph story.json ending --runs '[{"start":4,"end":8,"italic":true,"strike":true}]'
liris docs format-text story.json ending --start 4 --end 8 --clear true
```

When you replace text without specifying runs, the CLI preserves formatting on the unchanged prefix and suffix. Replacement text inherits formatting from the preceding character or, at the beginning, the first replaced character. For several separate changes, use explicit runs to control the result. TXT and Markdown exports omit inline marks.

### Filter and sort mail merge recipients

In **Docs → Document → Mail merge**, select a saved worksheet, then open **Filter and sort recipients**. Add rules and up to three sort keys. Preview the ordered source rows and choose a sample record. Download all reviewed letters, the sample or an inclusive range in the reviewed order. The sheet and letter template stay unchanged.

```text
spec='{"sheet":"recipients","rules":[{"field":"Region","op":"equal","value":"North"}],"sort":[{"field":"Qty","descending":true}]}'
liris docs read-merge-recipient-fields letters.json --spec '{"sheet":"recipients"}' --if-revision 2
liris docs preview-merge-recipients letters.json --spec "$spec" --if-revision 2 > review.json
review=$(python3 -c 'import json; print(json.load(open("review.json"))["review"])')
liris docs merge-recipients letters.json selected.docx --spec "$spec" --if-revision 2 --review "$review"
```

AND binds before OR. Text comparisons ignore case, and finite numeric strings compare numerically. Ordered comparisons exclude blanks and mixed numeric/text values. Choose **Is blank** to include blanks. Equal sort keys preserve source order. Finish requires the reviewed query and revision. Preview supports up to 8,192 input rows and 12 rules, within the ordinary mail merge output limits.

### Make personalized letters from a sheet

Use a saved sheet as a recipient list in the same project as your letter. In **Docs → Document**, choose **Mail merge**, select the sheet and use **Insert field** to put a placeholder at the cursor. Save the paragraph and step through the recipients. The preview and downloads use saved values, including formula results. If another writer changes the project, refresh the preview before downloading.

```sh
printf 'Name,Item,Total\r\nMira,"Coffee, dark",15.75\r\nJoão,Tea,9\r\n' > recipients.csv
liris docs import letters.json recipients.csv
liris docs add-paragraph letters.json title --style heading-1 --text 'Receipt for {{Name}}'
liris docs add-paragraph letters.json body --text 'Thank you, {{Name}}! You ordered {{Item}}.'
liris docs format-text letters.json body --start 11 --end 19 --bold true
liris docs add-paragraph letters.json due --style quote --text 'Due ${{Total}}'
liris docs preview-merge letters.json --sheet sheet-1 --record 2
liris docs merge letters.json receipts.docx --sheet sheet-1 --if-revision 4
liris docs merge letters.json - --sheet sheet-1 --format txt --from 2 --to 2
```

The first nonblank row supplies the field names. Matching ignores capitalization and surrounding spaces. Each subsequent row with data under at least one header is a record. Blank field values insert empty text. Duplicate headers and unknown fields cause an error. Values are inserted once, so braces in a recipient's name stay literal.

The preview includes the record count, source row, available fields, styled paragraphs and revision. To download what you reviewed, use that revision with `--if-revision`. Both commands leave the template and source sheet unchanged. Record numbers start at 1 and both range limits are inclusive. Omit the limits to include everyone.

DOCX preserves the style at the first opening brace and starts each letter on a new page. TXT and Markdown omit inline marks. Downloads require at least one field. The merged document must fit the document limits, including 4,096 paragraphs and 1 MiB of text. Split large lists into smaller ranges.

### Compare two drafts

Open **Docs → Review → Compare documents** and choose a revised TXT, DOCX or Liris project. Choose **Word** or **Character** for the detail displayed within each paragraph. Select the paragraphs to keep from the revision and choose **Accept selected**. Undo restores the earlier draft in one step.

```sh
printf '%s\n%s\n%s' 'Museum shop' 'Open until five.' 'Admission is free.' > museum.txt
printf '%s\n%s\n%s' 'Museum shop' 'Open until six.' 'Admission is free on Fridays.' > updates.txt
liris docs import museum.json museum.txt
liris docs compare museum.json updates.txt --if-revision 0 > changes.json
liris docs accept-comparison museum.json updates.txt --changes 1 --plan "$(python3 -c 'import json; print(json.load(open("changes.json"))["plan"])')" --if-revision 0
liris docs export museum.json hours.txt --format txt
```

Here only the closing time changes. Python 3 reads the plan digest from the preview. Use `--changes 1,3` for several paragraph changes or `--all` for every change. Repeat the same `--level` option on both commands. A revised file that changes the plan or a new project revision needs a fresh comparison.

For stdin, use `-` and specify `--format txt`, `--format docx` or `--format native`. This workflow compares paragraph text, styles, marks and page breaks. Rich report blocks and incoming comments or unresolved proposals need separate review. Other workspaces in a project stay separate.

### Keep only part of a paragraph revision

Open **Choose individual changes** in the comparison and check the edits you want. To keep a whole paragraph instead, select its paragraph checkbox. A single acceptance can mix whole paragraphs and individual edits on other paragraphs.

```sh
printf '%s' 'Meet at noon near the east door.' > meeting.txt
printf '%s' 'Meet at four near the west door.' > new-meeting.txt
liris docs import meeting.json meeting.txt
liris docs compare meeting.json new-meeting.txt --level word --if-revision 0 > meeting-review.json
liris docs accept-comparison meeting.json new-meeting.txt --level word --inline 1:2 --plan "$(python3 -c 'import json; print(json.load(open("meeting-review.json"))["plan"])')" --inline-plan "$(python3 -c 'import json; print(json.load(open("meeting-review.json"))["inline_plan"])')" --if-revision 0
liris docs export meeting.json chosen.txt --format txt
```

This keeps noon and changes east to west. In `--inline 1:2` the first number is the paragraph change ID and the second is its text change ID. Select several with `--inline 1:2,1:4`. Review the returned IDs at the chosen granularity. Supply both digests from that preview and its exact revision when accepting the selection.

An individual edit copies its revised text and direct formatting. Paragraph style and page breaks require a whole paragraph decision. A comment on replaced text can lose its anchor. Reopen the comparison for a fresh set of IDs after any edits.

### Review a draft

In **Docs → Review**, enter a reviewer name after turning on **Track paragraph edits**. Save a proposal and expand the comparison to inspect it before accepting or rejecting. Select text in a saved paragraph to start a comment. The quoted text takes you back to its location.

```sh
liris docs new notice.json
liris docs add-paragraph notice.json hours --text 'The doors open Thursday.'
liris docs add-comment notice.json check hours --author Mira --start 4 --end 9 --text 'Keep the wording.'
liris docs reply-comment notice.json reply check --author Ana --text 'Agreed.'
liris docs resolve-comment notice.json check
liris docs propose-paragraph notice.json date hours --author Ana --text 'The doors open Friday.'
liris docs read-review notice.json --if-revision 5
liris docs export notice.json proposed.docx --if-revision 5
liris docs accept-change notice.json date --if-revision 5
liris docs export notice.json accepted.txt
```

A paragraph can have one pending proposal for its text, style or inline formatting. Use `accept-change` or `reject-change` with the proposal ID or `--all`. The accepted text supplies plain text, Markdown and mail merge. DOCX keeps supported changes by one author per paragraph and anchored comments with replies and resolution. Import assigns new IDs. Comment ranges count Unicode scalar values from zero and exclude the end. When an edit overlaps a range, the thread can detach. Detached threads keep their quotes in the local project and are omitted from DOCX.

The export filename selects TXT, Markdown (`.md`), DOCX, ODT, RTF, PDF, CSV, TSV, XLSX or XLSM. PDF text export requires a report. Use `--format` for standard output.

### Lay out a report for print

In Docs, open **Report** on a saved text document. Set the page dimensions and margin in points. Define a text style and assign it to one or more paragraphs. A named section starts on a new page. A header or footer can contain `{page}` to show the current logical label.

This example puts the route notes on the second physical page and restarts numbering there at 7. The body reference updates as edits move its target.

```sh
liris docs new trip.json
liris docs add-paragraph trip.json title --text 'Along the river'
liris docs add-paragraph trip.json entry --text 'Distances in miles.' --after title
liris docs add-paragraph trip.json notes --text 'Route notes' --after entry
liris docs start-report trip.json --width 360 --height 300 --margin 36
liris docs set-report-style trip.json lead --name 'Field heading' --font serif --size 23 --leading 29 --color '#204752'
liris docs apply-report-style trip.json title --style lead
liris docs apply-report-style trip.json notes --style lead
liris docs set-report-section trip.json main --header 'RIVER WALK' --footer 'Field notes    /    {page}'
liris docs set-report-section trip.json end --start notes --header 'APPENDIX' --footer 'Routes    /    {page}' --start-number 7
liris docs set-report-table trip.json walks --after entry --rows '[["Stop","Miles"],["Marsh","2.8"],["Cove","4.1"]]' --header true
liris docs set-report-reference trip.json guide --paragraph entry --target notes --format page --prefix ' Routes on page ' --suffix '.'
liris docs read-report trip.json --page 2
liris docs render-report-page trip.json river.svg --page 1
liris docs export-report trip.json river.pdf
```

`read-report --page` takes a one-based physical page. Check `references` for the resolved text, physical target and logical label. You can reference paragraph text, a table caption, a table number or a page. The table header can repeat on later pages. The row height is a minimum, and a whole row must fit on a page.

The report uses left-to-right text and bundled fonts. Check the preview for supported glyphs. Use the PDF for the complete paginated result or `render-report-page` for an SVG of one page. The native project keeps the editable styles, paragraph anchors, sections and references.

### Place an editable text watermark behind report content

Open **Docs → Report → Text watermark** to enter one line of text, choose a color, set opacity and turn on **Diagonal** for a rising 45-degree mark. Select the physical pages to review the repeating result. The mark appears behind the report body and does not replace the running header. Remove and undo the watermark with the report controls.

```text
liris docs set-report-watermark field.json --text 'FIELD COPY' --color '#B2B7C1' --opacity 0.5 --diagonal true --if-revision 5
liris docs render-report-page field.json proof.svg --page 2 --if-revision 6
liris docs export field.json editable.docx --if-revision 6
```

Page SVG and print PDF show the watermark. Editable DOCX stores it as a simple centered text shape in the document header. Liris accepts supported text-only shapes without external links. Watermarked reports decline editable ODT export. The mark is limited to 128 visible single-line characters.

### Place a note at a word in a report

In Docs, open **Report** and expand **Footnotes and endnotes**. Select a paragraph. Click after the word in **Anchor text**, then choose **Use text cursor**. Choose a note type, enter the note, and select **Save note**. **Preview note page** shows the printed result.

```sh
liris docs new survey.json
liris docs add-paragraph survey.json log --text 'Café marsh. We saw two rails.'
liris docs start-report survey.json --width 380 --height 320 --margin 36
liris docs set-report-note survey.json point --kind footnote --paragraph log --offset 11 --text 'North edge of the boardwalk.' --if-revision 2
liris docs set-report-note survey.json method --kind endnote --paragraph log --offset 29 --text 'Counted at first light.' --if-revision 3
liris docs read-report survey.json --page 1 --if-revision 4
liris docs export survey.json field-notes.docx --if-revision 4
liris docs export-report survey.json field-notes.pdf --if-revision 4
liris docs remove-report-note survey.json point --if-revision 4
liris docs undo survey.json --if-revision 5
```

`--offset` counts Unicode scalar values before the marker. Here the first marker follows the period after “marsh”. Moving the text moves the marker. If you replace text across a marker, move or remove the note first. To revise a note, reuse its ID. Omit the number in the note body. Liris numbers footnotes with decimal digits at the foot of the page and endnotes with lowercase Roman numerals after the report body.

DOCX supports plain note paragraphs with standard markers. Custom marks, styled note bodies, alternate numbering and ODT export with notes are unsupported. A footnote and its reference line must fit on the same page for print. If the preview reports that they are too tall, shorten the note, enlarge the page or make it an endnote.

### Copy formatted text between Docs projects

In **Docs**, select saved text, open **Text fragment…**, and choose **Download selected text**. In another project, place the caret or select the text to replace, open the same dialog, choose the fragment file and pick **Keep direct formatting** or **Text only**. Choose **Preview paste**, then **Paste fragment**. Undo restores the replaced text, its formatting and any shifted anchors.

```sh
liris docs copy-text-fragment source.json '{"id":"origin","start":0,"end":12}' --if-revision 3 --output fragment.json
liris docs inspect-text-fragment fragment.json
liris docs preview-paste-text-fragment recipient.json fragment.json '{"id":"target","start":7,"end":11}' --mode rich --if-revision 3
liris docs paste-text-fragment recipient.json fragment.json '{"id":"target","start":7,"end":11}' --mode rich --if-revision 3
```

A fragment holds one nonempty range, up to 16 KiB of text and 512 direct formatting runs in at most 64 KiB of JSON. Offsets count Unicode scalars, with an exclusive end, and cannot divide a grapheme. The pasted text must keep a grapheme boundary on both sides in the resulting paragraph. Equal destination offsets insert at the caret. Rich mode retains bold, italic, underline and strikethrough, including explicit off values. Plain mode uses the destination paragraph style without direct marks. This workflow keeps the paragraph style and preserves neighboring runs. It refuses to copy overlapping review comments or report note anchors and refuses edits through protected anchors. Unsupported paragraph-spanning content must be copied as separate fragments.

### Paint character formatting across paragraphs

In **Docs**, place the caret or select text in a saved paragraph, then choose **Pick formatting**. Select target text in the same or another saved paragraph and choose **Add paint range**. You can queue up to 32 disjoint ranges. Choose **Review formatting** to see the old and new marks, then **Apply formatting**. One Undo restores all selected ranges.

```sh
liris docs pick-text-format report.json '{"id":"p-1","start":0,"end":5}' --if-revision 4
edit='{"source":{"id":"p-1","start":0},"targets":[{"id":"p-2","start":1,"end":4}]}'
liris docs preview-format-painter report.json "$edit" --if-revision 4
liris docs paint-text-format report.json "$edit" --if-revision 4
```

The painter takes direct bold, italic, underline and strikethrough from the first selected Unicode scalar. A plain source clears the corresponding direct marks in the targets. Explicit off values are preserved. Paragraph styles, text, fonts, colors, review anchors and note markers stay in place. Offsets count Unicode scalars, with an exclusive end. Save drafts and resolve pending paragraph reviews before copying or painting them.

### Organize report heading subtrees

Open **Docs → Report → Structure** and choose a heading. Expand **Heading and its blocks** to see the complete subtree. Choose **Move up with children**, **Move down with children**, **Promote headings** or **Demote headings**. Review the proposed order or heading levels before applying one undoable edit.

```text
liris docs read-report-structure report.json --if-revision 7
liris docs preview-report-structure report.json orchard --action move-down --if-revision 7
liris docs apply-report-structure report.json orchard --action move-down --if-revision 7
```

Use the stable heading paragraph ID from the read result. Body paragraphs keep their styles and travel with the subtree. Heading levels run from 1 to 3. Level changes preserve relationships outside the selection. Moves swap adjacent siblings with the same parent and level, and refuse to cross named section starts or an anchored table of contents. Pending tracked changes must be resolved on affected paragraphs first. ID-anchored comments, notes, references, tables and formatting stay with their original paragraphs. A saved table of contents is regenerated from the new heading order.

### Cite sources in a report

In **Docs → Report → Sources and bibliography**, add a source with a stable ID, an author or organization, a work title and a publication year. A short title and an HTTPS link are optional. Choose a saved source and a paragraph for each citation. The citation appears at the end of the paragraph and can include a locator such as **p. 7**.

Set the bibliography title and place it after a chosen paragraph or at the end of the report. Preview each draft before saving, then open **Page text** to inspect the print layout. Edits to a source update every citation and its bibliography entry. Bibliography entries include only cited works, ordered by author, year, title and source ID.

```text
liris docs preview-report-sources notes.json --edits '[{"action":"set-source","id":"guide","source":{"author":"Watershed Lab","title":"Survey Field Guide","year":2026}}]' --if-revision 4
liris docs edit-report-sources notes.json --edits '[{"action":"set-source","id":"guide","source":{"author":"Watershed Lab","title":"Survey Field Guide","year":2026}}]' --if-revision 4
liris docs edit-report-sources notes.json --edits '[{"action":"set-citation","id":"guide-note","citation":{"paragraph":"survey","source":"guide","locator":"p. 7"}},{"action":"set-bibliography","bibliography":{"title":"Sources","after":"survey"}}]' --if-revision 5
liris docs read-report notes.json --page 1 --if-revision 6
liris docs export-report notes.json notes.pdf --if-revision 6
```

Use the stable paragraph ID from the saved Docs project and the current project revision. Source edits are undoable. Remove or update citations before removing a source they use. Remove or move citations and the bibliography before deleting their paragraph anchors. One report supports up to 64 sources, 128 citations and one bibliography. PDF and standalone SVG preserve visible citations and bibliography links. Keep the native project to retain editability. Editable DOCX and ODT refuse these report fields.

### Build a table of contents

Use **Heading 1**, **Heading 2** or **Heading 3** for the paragraphs you want to list. In Docs, open **Report** and expand **Table of contents**. Pick the deepest heading level to include, then choose **Add table of contents**. Use an entry to preview its destination.

```sh
liris docs new soundings.json
liris docs add-paragraph soundings.json intro --text 'Harbour survey'
liris docs add-paragraph soundings.json bank --text 'North bank' --style heading-1 --after intro
liris docs add-paragraph soundings.json depth --text 'Low water' --style heading-2 --after bank
liris docs add-paragraph soundings.json reach --text 'South reach' --style heading-1 --after depth
liris docs start-report soundings.json --width 440 --height 520 --margin 44
liris docs set-report-section soundings.json main --numbering lower-roman --start-number 4
liris docs set-report-section soundings.json south --start reach --numbering lower-roman
liris docs set-report-contents soundings.json --before bank --title 'Stations' --levels 2 --leader dot --if-revision 7
liris docs read-report soundings.json --page 1 --if-revision 8
liris docs export-report soundings.json stations.pdf --if-revision 8
liris docs export soundings.json stations.docx --if-revision 8
liris docs import revised-stations.json stations.docx
liris docs read-report revised-stations.json --page 1
liris docs remove-report-contents soundings.json --if-revision 8
```

The table updates after edits. The first two entries use page iv and the last uses v. Click an entry in the PDF to jump to its heading. Omit `--before` to place the table first. Use `--page-numbers false` to keep the links and hide the labels. For an editable copy, select **Download editable DOCX** in Report. Refresh the table in the receiving editor after changing a heading. On import, Liris rebuilds the entries from the headings.

The DOCX table supports heading levels 1 through 3, a single leader style and a common page number setting. **Show automatic page number** controls the running page number separately. Locked fields, custom switches and mixed label ranges are unsupported. Remove the generated table before exporting to ODT.

### Find and replace in a styled report

In Docs, choose **Find and replace**, enter the text, and use **Previous** and **Next** to review the matches. Select **Show in paragraph** to put the match in the editor. Enter replacement text and preview the current match or every match. Review the before and after excerpts, then apply in one Undo step. An empty replacement deletes the matches.

```sh
liris docs find-report report.json 'water' --whole-word
liris docs preview-replace-report report.json 'water' 'lagoon' --whole-word --occurrence 1 --if-revision 4 > review.json
plan=$(python3 -c 'import json; print(json.load(open("review.json"))["plan"])')
liris docs replace-report report.json 'water' 'lagoon' --whole-word --occurrence 1 --if-revision 4 --plan "$plan"
```

Use the saved revision reported by Find and the exact options from Preview. Omit `--occurrence` to replace all matches. Search covers literal text inside accepted body paragraphs, including words split across styles. Composed and decomposed forms match. Replacement text inherits the first matched character’s inline marks. Edits that cross a note or overlap a live comment require resolving the anchor first. Tables, separate note text, headers and footers remain outside the search.

### Exchange text and reports

Use DOCX to transfer paragraph text, the five supported paragraph styles and direct bold, italic, single underline and strikethrough formatting. In Studio choose **Export** and **Download DOCX**. Each export creates a new document. Keep your original if you need other formatting, page layout, metadata or other content beyond these paragraphs.

```sh
liris docs export story.json draft.docx --format docx
liris docs import revised.json draft.docx
liris docs inspect revised.json p-1
```

The importer recognizes a `.docx` extension regardless of case. For a stream use `liris docs import revised.json - --format docx` with a fresh destination. Use `--format txt` to select plain text explicitly. Imported paragraphs get new IDs in document order.

In Docs, use **Open text document** for TXT, DOCX, ODT, RTF or DOC. The following commands use the river report and revised document above. Open the returned report’s second sheet to inspect its printed number.

```sh
liris docs export trip.json river.docx
liris docs import returned-trip.json river.docx
liris docs export returned-trip.json river.odt
liris docs import second-trip.json river.odt
liris docs read-report second-trip.json --page 2
liris docs export second-trip.json returned-trip.pdf
liris docs export revised.json revised.rtf
liris docs import returned-text.json revised.rtf
```

DOCX and ODT can carry editable reports with named paragraph styles, next-page sections, running headers and footers, rectangular tables, repeated headers and page or text references. Liris maps external typefaces to supported fonts and normalizes columns to equal widths. Keep the project for original IDs, exact typography, table numbers and review history. Compare the PDF when page layout matters.

RTF supports ordinary text and direct marks. Legacy Word 97–2003 DOC import reads supported main text, paragraph breaks, tabs and soft breaks. It does not preserve the page layout or formatting. These importers accept up to 16 MiB per document. The text limit is 1 MiB. Complex fields, embedded objects, encryption, macros, merged table cells and unsupported layout features have no editable conversion. Keep your source files.

### Build and present slides

Choose **Docs → Slides** to add a slide, choose its layout and edit the text. Save each draft before presenting. The preview shows your draft. **Present** uses the saved deck, skips hidden slides and keeps speaker notes off the screen. Use the arrow keys to move, Home and End to jump, and Escape to exit.

```sh
liris docs new trails.json
liris docs add-slide trails.json intro --layout title --title 'Island trails' --body 'A walk along the coast'
liris docs add-slide trails.json kit --layout two-column --title 'Packing list' --body 'Water and sunscreen' --secondary 'Wool socks and tea'
liris docs set-slide trails.json kit --notes 'Ask about the weather' --if-revision 2
liris docs duplicate-slide trails.json kit backup
liris docs set-slide trails.json backup --title 'Extra supplies' --hidden true
liris docs move-slide trails.json backup 1
liris docs set-slide-theme trails.json midnight
liris docs slides trails.json
liris docs slides trails.json --visible --if-revision 7
liris docs remove-slide trails.json backup --if-revision 7
liris docs undo trails.json
```

A deck can share a project with text and sheets. Stable slide IDs are independent of paragraph and sheet IDs. New slides append unless you specify `--after ID`. Duplicates follow their source. A move uses the zero-based index in the final order.

Choose `title`, `content`, `section`, `two-column`, `title-only` or `blank`. Changing layout keeps the text. The second column only appears in `two-column`. The whole deck uses one theme, either `paper`, `midnight` or `citrus`.

`slides` returns the revision, theme and ordered slides. Use `--visible` to omit hidden slides and speaker notes. The native project and full inspection include both. A deck supports 512 slides and up to 4 MiB of text in total. Each title allows 1 KiB and each body, second column and notes field allows 64 KiB of UTF-8 text.

### Turn an outline into slides

In **Docs → Slides**, open **From outline**, paste text or choose a Markdown or text file, then preview the slide titles and bodies. Append to the deck or insert after the current slide. Review the preview again if the project changes.

```sh
printf '# Morning walk\n- Start at the pier\n- Check the tide\n## Afternoon\n- Follow the coast\n' > walk.md
liris docs new coast.json
liris docs add-slide coast.json intro --layout title --title 'Exploring the shore'
liris docs preview-outline coast.json walk.md --after intro
liris docs import-outline coast.json walk.md --after intro --if-revision 1
liris docs slides coast.json
liris docs export-slides coast.json coast.pptx --visible
```

Preview returns the project revision and proposed slide IDs, titles and body text. Pass that revision to `import-outline`. The slides are inserted together as one undoable edit. Use `-` to read UTF-8 text from standard input. The input limit is 1 MiB.

Automatic mode looks for Markdown headings with one to six `#` characters followed by a space or the end of a line. Each heading starts a slide. Text before the first heading is skipped. List items become plain lines. If there are no headings, the importer uses the text outline format.

In a text outline, each unindented line starts a slide. Indent body lines with a tab or at least two spaces. Use `--format text` to treat heading markers literally. Blank lines are ignored.

### Save a slide as an image

Select a slide in **Docs → Slides** and choose **Export → Slide image**. Preview the saved slide, choose PNG or JPEG and download the result. Speaker notes stay out of the image. You can export a hidden slide by selecting it explicitly.

```sh
liris docs render-slide trails.json intro opening.png --scale 2 --if-revision 9
liris docs render-slide trails.json kit supplies.jpg
liris docs render-slide trails.json intro overlay.png --transparent
liris docs render-slide trails.json intro - --format png > title-slide.png
```

Use `--scale` from 1 to 4 for output from 960 × 540 to 3840 × 2160 pixels. The filename selects the format. Standard output defaults to PNG. Use `--transparent` on PNG to omit the background for overlays. JPEG uses quality 90. The CLI and Studio use the same renderer with bundled DejaVu fonts. Line breaks and letter spacing can differ from the browser editor and PowerPoint. Shorten text that cannot fit or choose characters the export fonts support.

### Save several slide images in one ZIP

In **Docs → Slides → Export**, choose **Images ZIP**, then select a format, scale and slide range. Hidden slides are skipped unless you include them. The archive keeps the original slide numbers, so selecting slides 3 and 1 produces `slide-03.png` and `slide-01.png` in that order. Repeated slide numbers appear only once.

```sh
liris docs export-slides trails.json previews.zip --slides 3,1 --scale 2 --transparent
liris docs export-slides trails.json reviews.zip --image-format jpeg --include-hidden
liris docs export-slides trails.json - --format zip > slides.zip
```

PNG is the default. Use `--transparent` with PNG to omit the background. The pictures use the single-slide renderer and leave out speaker notes. Each export is limited to 128 million pixels in total and 64 MiB for the archive. Split a large deck into ranges or reduce the scale to fit.

### Export a slideshow as a GIF

In **Docs → Slides → Export**, choose **Animated GIF**, pick a width and set the time per slide. Preview the animation before downloading. Changing the settings or saving a slide invalidates the earlier preview.

```sh
liris docs export-slides trails.json coast.gif --width small --seconds-per-slide 2.5 --if-revision 9
liris docs export-slides trails.json gear.gif --slides 3,1-2 --include-hidden --once
liris docs export-slides trails.json - --format gif --slides 1,3 > highlights.gif
```

GIF export skips hidden slides by default and always leaves out speaker notes. Count slides from 1 in the full deck, including hidden slides. The range `3,1-2` plays slide 3 first, followed by slides 1 and 2. Reversed endpoints expand in ascending order. Repeated numbers keep their first occurrence. Select at least one slide that will be included.

The default is 960 × 540, five seconds per slide, looping forever. Use `--once` for a single play. Set `--width` from 16 to 3840 pixels or choose `small`, `medium`, `large` or `extra-large` for 640, 960, 1280 or 1920 pixels. The height follows the widescreen aspect ratio. Durations from 0.1 to 600 seconds round to the nearest hundredth of a second. The total frame area is limited to 240 million pixels. Use a smaller width or fewer slides for longer decks.

### Review slides with pinned comments

Open **Docs → Slides → Comments**. Choose a slide and enter your display name and note. Click the preview to set the pin or edit **Pin X** and **Pin Y** with the keyboard. Coordinates are points on a 960 × 540 slide, measured from its top left.

Add a pinned comment, then use the thread picker to reply, resolve, reopen or move its pin. **Previous comment** and **Next comment** follow deck order. **Go to reviewed slide** opens the active review slide in the editor. A saved comment stays with its slide when you reorder the deck. Copies start without review threads. Remove a thread before deleting the slide it reviews. Review actions can be undone.

```text
liris docs edit-slide-comments briefing.json --edit '{"action":"add","id":"roster","slide":"harbor","point":[320,140],"author":"Mira","text":"Verify the night roster."}' --if-revision 4
liris docs edit-slide-comments briefing.json --edit '{"action":"reply","id":"roster","author":"Parker","text":"The watch is confirmed."}' --if-revision 5
liris docs edit-slide-comments briefing.json --edit '{"action":"set-resolved","id":"roster","resolved":true}' --if-revision 6
liris docs read-slide-comments briefing.json --slide harbor --if-revision 7
```

Both commands require the current revision. Use `--from ID --direction next` or `previous` for ordered navigation, with a null target at either end. Authors are user-supplied labels stored in the native project. Presenter and rendered PDF, image and GIF exports omit comments. Editable PowerPoint export refuses selections that include reviewed slides, including resolved threads. Export a clean slide selection or share the presentation PDF.

### Add a recurring footer and slide numbers

In **Docs → Slides**, open **Footer**. Enter one line of text, enable slide numbers, or set both. Choose whether to skip title-layout slides, then save. Reordering slides updates the displayed numbers. Raster and print use the full deck position, including hidden slides. A filtered PowerPoint export uses its exported slide sequence.

```text
liris docs set-slide-footer story.json 'Field notes' true true --if-revision 2
liris docs export-slides story.json editable.pptx --if-revision 3
```

The editable PowerPoint deck carries native footer and number fields. For the CLI, the first boolean controls numbering and the second skips title layouts. Pass empty text and disable numbering to clear the footer. Liris supports a single deck-wide policy with up to 64 characters of footer text. Arbitrary foreign placement, dates and individual slide overrides are outside the supported edit.

### Print a slide deck or share a PDF

In **Docs → Slides → Export**, choose **PDF**. Each slide fills one widescreen page by default. Choose **Handouts** to fit several slides on a sheet. With three slides per page, the right side has ruled space for writing. **Speaker notes** prints each slide with its saved notes below. Choose this layout only when you intend to share the notes.

```sh
liris docs export-slides trails.json trails.pdf --if-revision 9
liris docs export-slides trails.json handouts.pdf --layout handouts --per-page 3 --paper a4 --no-frame
liris docs export-slides trails.json presenter.pdf --layout notes --include-hidden
liris docs export-slides trails.json - --format pdf --slides 1,3 --no-text-layer > paths.pdf
```

Use the same slide numbers and ranges as GIF export. Hidden slides stay out unless you pass `--include-hidden`. PDF text is searchable by default. Use `--no-text-layer` for outlines. Visible text remains readable.

For notes and handouts, use `--paper letter|legal|a4|a3`, `--orientation portrait|landscape` and `--no-frame` to adjust printed pages. The default is portrait Letter with frames. Handouts accept `--per-page` values of 1, 2, 3, 4, 6 or 9 and default to 6.

### Review a PDF in Docs

Open **PDF pages** to import a local PDF. Select a search result and save its location or highlight it. Click the preview to place a note. You can rotate pages by quarter turns, reorder them or remove a page. Undo restores a removed page with its annotations and saved locations.

The slide PDF above has two pages. The first page has the stable ID `page-3`. Read your own file to find its IDs. Search results give both original and displayed rectangles. For annotations, use the original bounds in points from the top left of the unrotated crop. Page positions and hit numbers start at one.

```sh
liris docs import-pdf passage.json trails.pdf
liris docs read-pdf passage.json
liris docs search-pdf passage.json 'Island trails'
liris docs save-pdf-location passage.json opening --query 'Island trails' --hit 1
liris docs set-pdf-annotation passage.json check --page page-3 --kind highlight --bounds 76.8,208.08,572.38,281.04 --text 'Confirm the route'
liris docs move-pdf-page passage.json page-3 --to 2 --if-revision 2
liris docs rotate-pdf-page passage.json page-3 --degrees 90 --if-revision 3
liris docs read-pdf passage.json --page page-3
liris docs export-pdf passage.json route-review.pdf --if-revision 4
```

The exported PDF contains retained pages, text notes and highlights. Saved search locations stay in the project. Replacing an existing PDF requires `--replace true`. Use static PDFs up to 8 MiB with classic cross-reference tables. Search depends on the text encoding. The preview can omit complex graphics. Scans need a text layer for search. Encrypted files, active actions and incremental saves are outside this workflow.

### Number a set of separate PDFs

Open **Docs → PDF pages → Bates numbering**. Add saved local PDF projects and arrange them in the desired order. Set the first number and digit count and, optionally, a prefix or suffix. Preview each document's inclusive range before downloading. The ZIP contains individually numbered searchable PDFs plus a manifest. The input PDFs and saved projects stay unchanged.

```text
{"settings":{"prefix":"REC-","start":7,"digits":4},"documents":[{"project":"first.json","revision":0,"output":"first-numbered.pdf"},{"project":"second.json","revision":0,"output":"second-numbered.pdf"}]}
```

Save this manifest as `set.json` and use `liris docs preview-pdf-bates set.json --output numbered.zip` followed by `liris docs export-pdf-bates set.json numbered.zip`. Use each source's own revision, page order and portable PDF output name. If a source changes, remove it and add its latest saved revision before previewing again. A set holds 2–16 distinct projects and up to 256 retained pages. The numbering width must accommodate the entire range. Finish pending redaction work on the source before using it here.

### Recognize text on a scanned PDF page

Install a local Tesseract executable and the required language data. Put the executable on your search path or set `LIRIS_TESSERACT` to its absolute path before starting Liris. Check the available languages first.

```sh
liris docs pdf-ocr-status
```

Open **Docs → PDF pages → Recognize and review text**. Choose a language and resolution, then choose **Recognize page**. Check the highlighted words against the page. Select a word and choose **Save review** after correcting it. Review the remaining words as well.

For an image-only `ledger.pdf`, check the page ID with `read-pdf` and the word ID with `read-pdf-ocr` before editing. These commands use the third PDF object as the first page and review the thirteenth word in that scan.

```sh
  liris docs import-pdf scan.json ledger.pdf
  liris docs read-pdf scan.json
  liris docs recognize-pdf scan.json page-3 --language eng --dpi 144 --if-revision 0
  liris docs read-pdf-ocr scan.json page-3
  liris docs correct-pdf-ocr scan.json page-3 --word 13 --text 'QX7W8K reviewed' --if-revision 1
  liris docs export-pdf scan.json searchable.pdf --if-revision 2
```

The project saves the recognized words, confidence and bounds. Corrections change the searchable text and leave the page image intact. You can reopen, review and export without Tesseract. Use the redacted copy workflow below to conceal both the underlying pixels and the search layer.

### Read saved document text aloud

Open **Docs → Document → Read aloud**, choose a paragraph range and speed, and prepare the script. Pick an available voice the browser identifies as local, then press **Play**. Use **Pause**, **Resume**, **Stop**, **Previous segment** and **Next segment** to review. Changing the saved revision stops playback and requires preparing a new script. If the browser has no local voice, you can still prepare and read the text.

```text
liris docs read-aloud-script notes.json --if-revision 4 --from intro --through findings --rate 1.25
liris docs read-aloud-script notes.json --if-revision 4 --include-citations
```

The CLI returns JSON without playing audio. Paragraph range endpoints are inclusive stable IDs. Generated citations and the bibliography are optional. Literal body text remains readable. The script omits review drafts, PDF text, report tables, notes and generated page features. Studio does not select remote voices or start speech automatically.

### Set Video composition guides

Open **Video → Composition guides…** to review a native timeline frame with its guides. Add a horizontal or vertical guide in local pixels or percentages. Moving a guide uses a local pixel coordinate and preserves its saved unit. Converting uses the active artboard dimensions to preserve the current line position. Off-image guides remain listed. Hide the overlay while reviewing the frame, or lock the guide set against edits.

Run this example in an empty directory.

```sh
liris video new guide-demo.json --width 96 --height 54
liris video set-timeline guide-demo.json --fps 12 --frames 16 --if-revision 0
liris video create guide-demo.json rectangle title --x 16 --y 13 --width 46 --height 10 --fill '#54b187' --if-revision 1
liris video render guide-demo.json before.png --format png --frame 4 --if-revision 2
liris video preview-composition-guides guide-demo.json '{"action":"add","guide":{"id":"title-safe","axis":"horizontal","unit":"percent","position":75}}' --if-revision 2
liris video edit-composition-guides guide-demo.json '{"action":"add","guide":{"id":"title-safe","axis":"horizontal","unit":"percent","position":75}}' --if-revision 2
liris video read-composition-guides guide-demo.json --if-revision 3
liris video export-composition-guides guide-demo.json --if-revision 3 > guide-settings.json
liris video render guide-demo.json after.png --format png --frame 4 --if-revision 3
cmp before.png after.png
```

The 75% horizontal guide resolves to 40.5 pixels from the top. Pixel and percentage inputs may go outside the image. Percentage guides resolve against the selected artboard's width or height. Standard renders and Canvas/Draw layout guides are independent.

Export writes portable version 1 JSON. Import appends and refuses duplicate IDs. Confirm **Replace existing guides** in Studio or supply `--replace true` to replace the set. The project saves the guide lock. Overlay visibility is a viewer setting. Exported settings omit both. Preview and apply use the saved revision and each saved guide edit supports Undo.

### Compare a saved Video frame snapshot

In **Video → Video scopes… → Frame snapshots…**, choose a frame and take a reference. Visit another frame or edit the project, then compare against the retained reference. A wipe shows the reference on the left. Difference marks changed pixels, including alpha changes. Download the reference JSON to use it after closing Studio, or load it in another project with the same sampled viewport dimensions.

Run this example in an empty directory.

```sh
liris video new shot.json --width 48 --height 24
liris video set-timeline shot.json --fps 12 --frames 12 --if-revision 0
liris video create shot.json rectangle marker --x 4 --y 5 --width 20 --height 14 --fill '#ea633f' --if-revision 1
liris video take-frame-snapshot shot.json reference.json --frame 0 --if-revision 2
liris video set shot.json marker --opacity 0.5 --if-revision 2
liris video inspect-frame-snapshot reference.json
liris video compare-frame-snapshot shot.json reference.json compare.png --frame 0 --view difference --if-revision 3 > compare.json
```

Snapshots store sampled 8-bit sRGBA PNG pixels, a digest, and descriptive frame, artboard and source revision information. Large boards are sampled proportionally to fit 1920 × 1080. Both sides must use the same board dimensions and sampling scale. Comparisons align pixels relative to each viewport. Capture and comparison read saved revisions and leave standard Video renders unchanged.

### Inspect frame channels and monitor exposure

In **Video → Video scopes → Frame monitor**, choose a frame and channel view. Sample a point by entering its zero-based X and Y coordinates or clicking the proof. Source RGBA describes the rendered sample before monitor processing. Display RGBA describes the diagnostic PNG. Download the diagnostic from the saved revision.

```text
liris video read-frame-monitor shot.json --frame 4 --view rgb-straight --point 12,9 --if-revision 6
liris video render-frame-monitor shot.json proof.png --frame 4 --view red --colorized true --exposure 1 --if-revision 6
```

RGB with alpha retains the rendered transparency. Straight RGB and isolated channels are shown as opaque images. Fully transparent pixels show black because no hidden RGB survives the compositor. Alpha coverage maps to opaque gray. RGB exposure scales linear light through the sRGB transfer function, from −6 to +6 stops. It applies only to the monitor diagnostic. The native sample reports its dimensions and scale and fits within 1920 × 1080.

### Check Video color scopes

Open **Video → Video scopes** to review the saved composited frame. Analyze a frame number or move one frame at a time. RGB histograms show exact code counts. The luma waveform maps Rec.709 luma from left to right across the picture. Download JSON for individual bins, alpha counts, means, percentile and endpoint measurements.

```text
liris video read-scopes edit.json --frame 12 --columns 64 --alpha visible --if-revision 7
```

Measurements describe full-range SDR code values from the native RGBA8 renderer. Visible counts straight RGB once for each nonzero-alpha pixel. Opaque examines only pixels with alpha 255. The reported alpha totals always cover the whole sample. The native sample is at most 1920 × 1080, with its actual dimensions and scale included. Zero and 255 measure output endpoints. The scopes analyze the saved composite without adding a matte or caption burn-in.

### Grade one timed picture clip

In **Video → Clip grade**, choose a timed picture, set exposure, contrast and saturation, and preview an active frame before saving. The preview and time-sampled exports use the same linear-light SDR processing. Reset clears the grade and restores the ungraded appearance. The saved picture media, source timing, transparency and linked sound are retained.

```text
liris video preview-clip-grade edit.json shot --exposure 0.5 --saturation 85 --frame 0 --if-revision 6
liris video set-clip-grade edit.json shot --exposure 0.5 --saturation 85 --if-revision 6
liris video read-clip-grade edit.json shot --if-revision 7
```

Exposure ranges from −4 to 4 stops, contrast from −100% to 100% and saturation from 0% to 200%. Unspecified fields keep their saved values. A split or duplicate inherits the grade. Replacing picture keeps the target clip’s grade. Ordinary top-level timed rasters support up to 2,073,600 source pixels per graded clip. Multicam uses its own grade controls. Use rendered output for interchange when the destination cannot preserve the edit.

### Reuse a portable clip grade

In **Video → Timeline lanes → Paste attributes**, select a source and the **Grade** group to reuse the saved grade in the same project. Open **Portable grade preset** to download the source grade as version 1 JSON or choose a previously saved JSON file. Select targets and review their before and after settings. Compare the actual composited first frame for any target, then replace the reviewed grade in one edit.

```text
liris video export-clip-grade source.json blue --name 'Window light' --if-revision 3 > window.json
liris video preview-paste-attributes edit.json --preset window.json --target first --target second --if-revision 7 --proof first
liris video paste-attributes edit.json --preset window.json --target first --target second --if-revision 7 --plan "$plan"
```

Use the plan returned by preview. The preset carries a name and complete exposure, contrast and saturation values. A neutral preset clears the selected grades. A selected locked clip or a grade outside native limits blocks the whole selection. The review leaves source media, frame timing, framing, linked sound and unselected grades intact.

### Paste selected picture attributes between shots

In **Video → Timeline lanes → Paste attributes**, select an ordinary timed source picture, up to 24 targets and the groups to replace. Compare framing, opacity and blend values. **Compare first frame** renders the selected target's composited first frame before and after the proposed edit. **Replace reviewed attributes** applies the changes in one Undo step.

```text
spec='{"source":"lead","targets":["echo","tail"],"groups":["framing","opacity"]}'
liris video preview-paste-attributes scene.json --spec "$spec" --if-revision 5 --proof echo
liris video paste-attributes scene.json --spec "$spec" --if-revision 5 --plan "$plan"
```

Set $plan to the token returned by preview. Framing copies the native position, size and affine transform and requires equal source aspect ratios. Selected groups with keys or overriding animation dependencies, locked targets and multicam are refused. Source footage, picture and sound timing, masks, effects, grades and unselected properties retain their saved values. The composited result still depends on the surrounding edit.

### Frame a Draw animation with a scene camera

Open **Draw → Scene camera** on a project with a timeline. Add a camera at rest, review a global frame and save an absolute camera center and zoom percentage. Choose Linear for a smooth move or Hold for a cut at the following key. The camera preview uses the native frame renderer and shows its bounds in stage pixels. Remove one key or the entire camera with Undo.

```text
liris draw add-scene-camera story.json --if-revision 3
liris draw set-scene-camera story.json --frame 12 --x 80 --y 40 --zoom 200 --if-revision 4
liris draw read-scene-camera story.json --frame 6 --if-revision 5
liris draw render story.json framed.png --frame 6 --if-revision 5
```

The camera follows the global timeline as scenes and layer keys are edited. Time-sampled stills and animated exports include framing. The ordinary artwork canvas and untimed exports retain the full stage. Whole-stage framing supports one artboard and 5% to 2000% zoom. It supports pan and zoom.

### Build a live alphabetical report index

Open **Docs → Report → Alphabetical index**. Enter a term and choose its anchor paragraph. Preview the mark before applying. Set a title to print the index as an appendix. The same term can point to several paragraphs. Reflow and page numbering changes update the appendix and the page navigation in Studio.

```text
liris docs set-report-index-mark field.json harbor --paragraph overview --term Harbor --if-revision 5
liris docs set-report-index field.json --title 'Field index' --if-revision 6
liris docs read-report-index field.json --if-revision 7
liris docs export-report field.json field.pdf --if-revision 7
```

An anchor points to the first laid-out page of its paragraph. Entries group by normalized spelling, ignoring capitalization, and repeated printed labels appear once. Hiding the index keeps its marks. Remove a mark before deleting its anchor. Keep the editable project and use the searchable PDF for sharing. DOCX and ODT exchange with index marks or a configured index requires removing them first.

### Restore a batch of verified cached pictures

After recovering native stories, open **Canvas → Projects → Restore cached artwork**. Supply the original local INDD or INDT file and select up to eight artwork placements. Review each selected slot and render the combined proof for each affected page. Restore the verified selection in one edit. Undo restores the previous state of all selected placements.

```text
liris canvas preview-native-cached-batch book.json original.indt --use imported-graphic-1 --use imported-graphic-2 --if-revision 0 --proof-page page-1 --proof-output review.png
liris canvas place-native-cached-batch book.json original.indt --use imported-graphic-1 --use imported-graphic-2 --if-revision 0 --plan "$plan"
```

Set `plan` to the token returned by preview. Every selected slot must be ready. Apply rechecks the source, selection, frame geometry, crop option and revision. Inspect the proof for reduced detail, transparent padding and any centered-cover fit. Linked files remain unopened.

### Review pictures that cross a page edge

Open **Restore cached artwork** and select **Crop pictures that cross the original page edge**. The option starts off. It crops a verified picture at the page boundary and preserves the source scale and offset on the visible part. The single-picture tool still requires a fully visible frame. For a single crossing picture, use a batch with one slot.

```text
liris canvas preview-native-cached-batch book.json original.indd --use imported-graphic-5 --if-revision 0 --allow-partial-page true --proof-page page-1 --proof-output page-edge.png
liris canvas place-native-cached-batch book.json original.indd --use imported-graphic-5 --if-revision 0 --allow-partial-page true --plan "$plan"
```

Use the actual slot and page IDs from your recovery. Inspect `visible_native_bounds_mm` and the PNG before setting `plan` to the returned token. Changing the selection, source, page geometry or crop option requires a new preview. Undo removes the placed pictures together.

### Exchange editable report indexes in DOCX

Use **Docs → Report → Download indexed DOCX** to include editable flat XE terms and a titled INDEX field. Each mark is placed at its anchor paragraph start. Open through **Projects → Open indexed DOCX…** to create a separate editable report. The reopened project assigns its own paragraph IDs and recalculates page labels from its layout.

```text
liris docs export-index-docx field.json marked.docx --if-revision 7
liris docs import-index-docx reopened.json marked.docx
liris docs read-report-index reopened.json --if-revision 0
```

Review page references after importing or updating fields in another editor. Report pagination can differ between editors. Supported fields are flat terms and a final titled alphabetical index. Terms containing quotes, backslashes or colons and unsupported field switches require separate review. Standard DOCX and ODT continue to refuse live indexes or saved marks.

### Add editable text and checkbox fields to a PDF

In **Docs → PDF pages**, choose a page and open **Add form field**. Enter a flat field name, choose Text or Checkbox, and set left, top, right and bottom in displayed points. Center on page can set initial bounds. Preview the widget's position before creating it, then use the ordinary **Form fields** controls to fill it. Undo removes a newly added field.

```text
liris docs preview-pdf-field form.json visitor --page page-4 --name Visitor --type text --bounds 24,60,144,81 --if-revision 0
liris docs add-pdf-field form.json visitor --page page-4 --name Visitor --type text --bounds 24,60,144,81 --if-revision 0
liris docs set-pdf-field form.json visitor --text 'Café visitor' --if-revision 1
liris docs export-pdf form.json editable.pdf --if-revision 2
```

New widgets remain editable in the exported PDF and carry visible appearances and typed values. Bounds follow the page crop and rotation. Text uses WinAnsi, with optional multiple lines. A new field needs a unique name and room inside the visible page without overlapping other widgets. Review pending redactions separately. Field scripts, buttons and other control types are outside this workflow.

### Fill forms and make a separate redacted PDF

In **PDF pages**, use **Form fields** to edit supported text fields and checkboxes. Repeated widgets share one value. Read the field IDs with `liris docs read-pdf-form form.json`, then use a command such as `liris docs set-pdf-field form.json field-7 --text 'Harbor crew'` or `liris docs set-pdf-field form.json field-10 --checked true`. Text uses WinAnsi characters. Length limits, multiline settings and read-only flags apply. An ordinary PDF export preserves supported editable fields.

For a static document, mark a region using **Choose page corners** or **Use search bounds**. Review the page count, regions and rendering checks, then export a separate image-only copy. This example covers the title on the rotated page from the previous example. Coordinates stay in the original unrotated crop.

```sh
liris docs preview-pdf-page passage.json original-page.svg --page page-3 --if-revision 4
liris docs set-pdf-redaction passage.json title --page page-3 --bounds 65,192,588,299 --if-revision 4
liris docs review-pdf-redaction passage.json --dpi 96 --if-revision 5
liris docs export-redacted-pdf passage.json route-copy.pdf --dpi 96 --if-revision 5
```

**The source PDF, SVG preview and project history retain the original content.** Pending marks alone do not remove it. An ordinary export is blocked while marks are pending. The explicit `--allow-unredacted true` option or the one-use Studio confirmation retains the original content under every mark.

Inspect the separate copy before sharing. Flattening replaces marked pixels and removes searchable text, annotations and comments from every page. The supported resolution is 72–240 dpi. Documents with interactive form fields or unsupported source artwork cannot be flattened here.

### Open a protected PDF and check signatures

Open **PDF pages**. For an encrypted import, enter the opening password before importing. **Protect PDF copy** exports a separate AES-256 PDF. **Digital signatures** uses a local PKCS#12 file up to 1 MiB. Complete any redaction first and reopen the redacted copy in a clean project before signing or protecting it.

```sh
liris docs pdf-security-status
```

Set `LIRIS_QPDF` to the absolute path of the qpdf executable. For signatures set `LIRIS_PYHANKO_PYTHON` to the absolute path of a Python interpreter with pyHanko installed. Open Studio from that environment. These local tools are optional.

The commands below use Bash. Supply each password as one UTF-8 line on standard input, from 1 to 127 bytes without control characters. In an agent workflow, pipe it from your secret provider. Keep passwords out of command arguments, logs and project files.

```sh
  read -rs -p 'PDF password ' answer
  printf '%s\n' "$answer" | liris docs export-protected-pdf packet.json protected.pdf --if-revision 0
  printf '%s\n' "$answer" | liris docs import-protected-pdf unlocked.json protected.pdf
  unset answer
  read -rs -p 'Signing identity password ' answer
  printf '%s\n' "$answer" | liris docs sign-pdf unlocked.json signed.pdf --identity identity.p12 --if-revision 0
  unset answer
  liris docs verify-pdf-signatures signed.pdf
```

Here `packet.json` is a freshly imported, supported PDF. **The unlocked project and its history contain the decrypted document.** A signature report describes integrity and the byte range covered by each signature. Check both fields. Liris does not establish signer identity, certificate trust or revocation status.

### Reuse slide masters and layouts

Open **Docs → Slides → Masters**. Set the palette on a theme, define the default placeholders on a master and adjust their positions for each layout. Apply the layout by slide ID. A local position override stays on its slide when you edit the parent layout.

```sh
liris docs new watch.json
liris docs add-slide watch.json opening --layout content --title 'Winter sky' --body 'Look to the east.' --notes 'Wait for the stars.'
liris docs set-master-theme watch.json polar --name 'Polar night' --background '#102d40' --ink '#ffefce' --accent '#84d4bd'
liris docs set-slide-master watch.json field --name 'Field notes' --theme polar
liris docs set-master-layout watch.json guide --name 'Observation' --master field
liris docs set-layout-placeholder watch.json guide title --bounds 72,72,816,95 --font serif --size 48
liris docs apply-master-layout watch.json opening --layout guide
liris docs set-slide-placeholder watch.json opening body --bounds 76,220,650,100 --size 28
liris docs read-slide-masters watch.json --slide opening
liris docs export-slides watch.json field.potx
liris docs import observing.json field.potx
liris docs read-slide-masters observing.json --slide slide-1
liris docs export-slides observing.json observing.ppsx
```

Bounds are x, y, width and height in points. Use `reset-slide-placeholder` to clear a local override. Use `reset-layout-placeholder` to remove a layout override. Inspect the effective slide after changing an ancestor. The theme, master and layout commands share revision checks with Studio.

### Align and distribute slide objects

Open **Slides → Slide objects → Arrange objects**, select the saved objects, then choose an alignment edge or distribution axis. Set the reference to **Selection** or **Slide**. **Review arrangement** shows the before and after rectangles in points. **Apply arrangement** saves one undoable edit.

```text
liris docs preview-slide-arrangement deck.json frame --objects map,key,caption --distribute horizontal --to selection --if-revision 7
liris docs apply-slide-arrangement deck.json frame --objects map,key,caption --distribute horizontal --to selection --if-revision 7
```

Alignment uses the outside edges or center of the selected bounds or the slide. Distribution equalizes gaps between object edges, using selection order to break ties along the axis. With one or two objects, distribution uses the slide. An overlapping selection can produce a negative gap. Positions move while sizes, stack order, object IDs, links and animations stay in place. Select editable pictures, rectangles, charts or tables on one slide. Placeholders, master artwork and media clips are outside this selection. The new bounds must still fit the slide.

### Edit slide pictures and charts

In **Docs → Slides → Pictures and charts**, select a PNG or JPEG. Adjust the picture bounds and crop, then save. Use **Chart data** to insert or update a chart. The first row supplies series names. Leave a measurement empty for a gap.

```sh
liris docs new harbor.json
liris docs add-slide harbor.json visits --title 'Lake visits' --layout content
liris docs place-slide-picture harbor.json visits lake lake.png --bounds 76,150,330,273
liris docs set-slide-object harbor.json visits lake --crop 0.1,0,0.1,0
printf '%s\n' '{"kind":"column","title":"Monthly visits","categories":["Apr","May","Jun"],"series":[{"name":"Pier","values":[20,31,28]},{"name":"Beach","values":[12,null,24]}]}' > counts.json
liris docs set-slide-chart harbor.json visits chart counts.json --bounds 430,150,454,273
liris docs read-slide-media harbor.json visits
liris docs export-slides harbor.json harbor.pptx
liris docs import harbor-return.json harbor.pptx
liris docs read-slide-media harbor-return.json slide-1
```

Bounds are left, top, width and height in points. Crop values are the left, top, right and bottom fractions to remove. The original image stays in the document. Pictures and charts stack above the text. Move them with `move-slide-object`, starting at index zero for the back object. Each chart holds up to 48 categories and eight series. The supported kinds are `column`, `bar`, `line` and `area`. PowerPoint export writes an embedded data sheet for each chart. Import uses saved chart values and can adjust styling.

### Edit a slide table

In **Slide objects → Slide tables**, create a grid, select a cell and change its text, fill or alignment. You can also insert, delete or resize rows and columns. The CLI uses points for geometry and zero-based indexes for cells and tracks.

```sh
liris docs new stops.json
liris docs add-slide stops.json route --layout blank
printf '%s\n' '{"name":"First departures","bounds":[100,130,760,240],"rows":2,"columns":2,"changes":[{"op":"set-style","header_row":true,"banded_rows":true},{"op":"set-cells","cells":[{"row":0,"column":0,"text":"Station"},{"row":0,"column":1,"text":"First departure"},{"row":1,"column":0,"text":"North quay"},{"row":1,"column":1,"text":"07:10","fill":"#F6C55B","align":"center"}]}]}' > stops-grid.json
liris docs add-slide-table stops.json route schedule stops-grid.json --if-revision 1
printf '%s\n' '[{"op":"resize-track","axis":"column","index":0,"size":450,"keep_total":true},{"op":"insert-track","axis":"row","index":1,"after":true},{"op":"set-cells","cells":[{"row":2,"column":0,"text":"Lighthouse"},{"row":2,"column":1,"text":"07:35","align":"center"}]}]' > morning.json
liris docs set-slide-table stops.json route schedule morning.json --if-revision 2
liris docs read-slide-table stops.json route schedule --if-revision 3
liris docs render-slide stops.json route departures.png
liris docs export-slides stops.json departures.pdf
liris docs export-slides stops.json departures.pptx --if-revision 3
liris docs import reopened-stops.json departures.pptx
liris docs read-slide-media reopened-stops.json slide-1
```

The first column grows to 450 points and the next shrinks to 310. Each batch saves as one edit. If text would be clipped or the table would extend past the slide, resize it first. Use PowerPoint for editable tables or PDF for a fixed layout. Open the presentation in Studio and return to **Slide objects → Slide tables** to continue editing.

Supported widescreen PPTX, POTX and PPSX files can carry rectangular grids, cell text, alignment, solid RGB fills and one text style per cell. Supported table presets include Accent 1, Grid and No Style. Fonts and theme colors can look different after import. Merged cells, custom table styles, rotated tables and text that does not fit can prevent import.

### Even out rows and columns

In **Slide objects → Slide tables**, choose the row or column axis, then **Insert before** or **Insert after** to add space beside the current selection. The new track uses the previous track’s size, or the first size at the beginning. Choose the first and last tracks and press **Distribute tracks** to share their current total evenly. Studio numbers them from one.

```sh
liris docs new agenda.json
liris docs add-slide agenda.json evening --layout blank
printf '%s\n' '{"name":"Evening program","bounds":[80,96,800,288],"rows":3,"columns":3,"changes":[{"op":"resize-track","axis":"row","index":1,"size":68}]}' > layout.json
liris docs add-slide-table agenda.json evening times layout.json --if-revision 1
printf '%s\n' '[{"op":"insert-track","axis":"row","index":2,"after":false},{"op":"distribute-tracks","axis":"row","range":[1,3]},{"op":"set-cells","cells":[{"row":0,"column":0,"text":"Opening"},{"row":1,"column":0,"text":"First set"},{"row":2,"column":0,"text":"Interval"},{"row":3,"column":0,"text":"Second set"}]}]' > interval.json
liris docs set-slide-table agenda.json evening times interval.json --if-revision 2
liris docs read-slide-table agenda.json evening times --if-revision 3
liris docs render-slide agenda.json evening program.png --if-revision 3
```

Both endpoints of the zero-based JSON range are included. Leave out `range` to distribute the entire axis. The table must still fit the slide and the text must fit its cells.

Studio shares duplicate slide previews. If another export is busy, the preview waits and retries up to six times. Reopen the preview to try again. If the project changed, reload the saved slide to see the new revision.

### Add a web link to a slide

Open **Links** in the slide editor. Select a range on one line of text or a supported shape, then enter an HTTP or HTTPS address. Review links in presentation mode. The browser follows one only after an explicit click. Packaged Studio displays the address for copying.

```sh
liris docs new routes.json
liris docs add-slide routes.json pier --layout title --title 'Harbor guide' --body 'Open the map'
liris docs add-slide-rectangle routes.json pier map --bounds 90,180,170,75 --fill '#38617d' --name 'Port map' --if-revision 1
liris docs set-slide-link routes.json pier guide --text title --start 0 --end 6 --url https://harbor.example.test/guide --if-revision 2
liris docs set-slide-link routes.json pier port --shape map --url 'https://harbor.example.test/map?a=1&b=2' --tooltip 'Port map' --if-revision 3
liris docs read-slide-links routes.json pier
liris docs export-slides routes.json routes.pptx --if-revision 4
liris docs import destinations.json routes.pptx
liris docs read-slide-links destinations.json slide-1
liris docs remove-slide-link routes.json pier port --if-revision 4
```

Text positions count Unicode scalar values. The end is exclusive. Editing the deck, opening a PowerPoint file and exporting it leave link destinations offline.

### Jump to a slide and return

In **Docs → Slides → Links**, choose **Slide in this deck**. Select text or a shape and pick a destination. In Present, use **Slide links** to take that route and **Back** to return. Next and Previous skip hidden slides. An explicit link can reach one, so keep confidential material out of a shared deck.

```sh
liris docs new footpaths.json
liris docs add-slide footpaths.json coast --title 'Harbor walk'
liris docs add-slide footpaths.json tides --title 'Tide chart' --hidden true
liris docs add-slide footpaths.json end --title 'The boat house'
liris docs set-slide-link footpaths.json coast detail --text title --start 0 --end 6 --destination-slide tides --if-revision 3
liris docs read-slide-links footpaths.json coast
liris docs export-slides footpaths.json walks.pptx --if-revision 4
liris docs import walks-copy.json walks.pptx
liris docs read-slide-links walks-copy.json slide-1
liris docs export-slides footpaths.json short-walk.pptx --slides 3,1 --if-revision 4
```

Links follow slide IDs as you reorder the deck. Deleting a destination also deletes links to it. Undo restores both. A PowerPoint subset uses one-based slide numbers and reports omitted jumps when you leave out a destination.

### Copy or clear slide object timing

In **Docs → Slides**, open **Playback → Copy or clear timing**. Choose a source object with saved effects and select destinations on the same slide. Preview both schedules, then apply one undoable edit.

```text
spec='{"slide":"opening","action":{"kind":"copy","source":"chart","targets":["caption"]}}'
liris docs preview-slide-timing deck.json --spec "$spec" --if-revision 5
liris docs edit-slide-timing deck.json --spec "$spec" --if-revision 5
```

A copy replaces a destination’s contiguous effects in their existing slot. New destinations append in the supplied order. Each copy retains supported effect kinds, durations, delays and start modes. Retiming an unselected effect or moving the time of an existing relative trigger is refused. A new destination needs a click-started source. Interleaved targets and source runs that rely on an intervening object are unsupported. Choose **Clear all slide effects**, or use `"action":{"kind":"clear"}`, to remove the entire slide sequence while keeping its transition, artwork and clips.

### Time a slide and add a sound cue

In **Docs → Slides → Playback**, choose a transition, set a time to advance and add effects to pictures or charts. Here the chart fades in on click, pauses for 120 ms, then pulses. Times are in milliseconds. Use `with-previous` for simultaneous starts. Use `after-previous` to follow the prior effect.

```sh
printf '%s\n' '{"transition":{"kind":"fade","duration_ms":450,"on_click":true,"advance_after_ms":3200},"effects":[{"object":"chart","kind":"fade-in","duration_ms":360},{"object":"chart","kind":"pulse","start":"after-previous","delay_ms":120,"duration_ms":480}]}' > timing.json
liris docs set-slide-playback harbor.json visits timing.json --if-revision 4
liris docs read-slide-playback harbor.json visits
liris docs export-slides harbor.json visits.gif --sample-fps 12 --seconds-per-slide 2 --width 320 --once
liris docs export-slides harbor.json visits.pptx
liris video bounce scene.json visit-cue.wav --from 0 --to 2 --bit-depth 16
liris docs place-slide-clip harbor.json visits cue visit-cue.wav --if-revision 5
liris docs read-slide-playback harbor.json visits
liris docs remove-slide-clip harbor.json visits cue --if-revision 6
```

Slides support fades, left and right wipes, appearance, fade-in, fade-out and pulse. To include animation in a GIF, pass `--sample-fps` from 1 to 20. Without sampling the GIF holds each slide as a still. Supported PowerPoint transitions and object effects can be reopened and edited.

Attach 16-bit PCM WAV (up to 120 seconds) or VP8/VP9 WebM up to 4 MiB per file and 12 MiB per presentation. In the slide show, use the media controls to play the clip. GIFs and PDFs omit live playback. PPTX, POTX and PPSX preserve supported sound, video and poster images. Liris adds a play symbol if the file has no poster. Use manual playback without trim, fades, external links, overlapping media or poster effects. Playback compatibility depends on the receiving presentation app.

To exchange the sound cue, attach it again and open the exported presentation.

```sh
liris docs place-slide-clip harbor.json visits cue visit-cue.wav --if-revision 7
liris docs export-slides harbor.json visits-with-audio.pptx
liris docs import audible.json visits-with-audio.pptx
liris docs read-slide-playback audible.json slide-1
```

### Export a PowerPoint presentation

In **Docs → Slides → Export**, choose **Visible slides** to share a copy that excludes hidden slides and speaker notes. **Full deck** includes both. Save drafts before exporting.

```sh
liris docs export-slides trails.json trails-public.pptx --visible --if-revision 9
liris docs export-slides trails.json trails-full.pptx --if-revision 9
```

The CLI exports a full deck by default. Use `--visible` for a copy to present or share. The result must contain at least one slide. Pass `-` to stream PowerPoint bytes to standard output. Choose a new `.pptx` presentation, `.potx` template or `.ppsx` slide show. When streaming, pass `--format potx` or `--format ppsx` for those package types.

Each widescreen slide contains editable text from its current layout. A blank slide stays blank. A title-only slide omits the body, and only the two-column layout uses the second column. Text in other fields stays in the Liris project. Fonts and line wrapping may vary across viewers.

### Open a PowerPoint presentation

Choose **Open PowerPoint as project** in the project menu or start from an empty Slides view. Import creates a new local project. You can edit the text, change the theme or layout, revise notes and choose which slides to present.

```sh
liris docs import reopened-trails.json trails-full.pptx
liris docs slides reopened-trails.json
liris docs set-slide reopened-trails.json slide-1 --title 'Island trails in spring' --if-revision 0
liris docs export-slides reopened-trails.json spring.pptx --visible --if-revision 1
```

The importer reads supported widescreen PPTX, POTX and PPSX files up to 32 MiB. Use `--format pptx` with standard input. Slide IDs follow the original presentation order, starting at `slide-1`. Reordering a slide in Liris keeps its ID.

The six supported layouts carry over placeholder text, hidden status and speaker notes. Supported custom masters keep their palettes, placeholder bounds, layout choices and slide overrides. Simple decks can fall back to Paper. List items become plain lines. Rich formatting and unsupported layout details can change. Unsupported picture effects, advanced charts, animations, transitions and external resources can prevent import. Keep the original PowerPoint file for its appearance and any content outside this scope.

## Batch edits

```sh
liris draw apply lake.json '[{"op":"move","id":"sun","x":410,"y":50},{"op":"set","id":"sun","opacity":0.8}]'
liris draw undo lake.json
liris draw redo lake.json
```

Pass `-` instead of a JSON array to read it from standard input. An entire batch commits as one revision. An invalid step rejects the batch. The target `@selection` uses the selection at the start of the batch. Pass `--if-revision N` with an edit to reject changes since the revision returned by inspection.

Project files keep up to 50 undo steps. To stay within 32 MiB and the image limits, Liris drops the oldest undo steps first, then the farthest redo steps. If the current document alone exceeds the limit, the write fails and the saved file stays intact. A sibling `.liris-lock` file coordinates concurrent edits. New projects and SVG exports refuse to replace files. Use `liris draw export lake.json -` for SVG on standard output. Other Draw commands emit JSON. Errors return a nonzero exit status and JSON on standard error.

### Suggest guides around a small Photo corner

In **Photo → Spot repair**, choose **Suggest corner guides**. Mark one small damaged spot with a click or keyboard dab. The estimator looks for two straight, contrasting edges in the surrounding source pixels. A supported spot opens a before/after review with both suggested rays marked. Apply saves the reviewed repair. Discard leaves the project untouched.

```text
liris photo suggest-repair-corner corner.json image --spec '{"points":[[42.5,37.5]],"size":16,"context_padding":32}' --if-revision 2 > suggestion.json
change=$(python3 -c 'import json; print(json.dumps([json.load(open("suggestion.json"))["change"]]))')
liris photo apply corner.json "$change" --if-revision 2
```

Inspect the returned change and use its three points and original brush with **preview-repair** before applying. A declined suggestion provides a reason and no edit. The workflow needs two coherent opaque tones around one small spot. Complex or curved edges, weak contrast, partial support and visible detail near the brush may cause a refusal. Use manual Guided corner, protect nearby detail or try a sampled repair when needed.

### Export selected artwork

In Draw or Canvas, select the artwork and choose **Export selection** from the project menu. Choose transparent PNG, SVG or vector PDF, then review the crop before downloading.

```text
liris draw preview-selection-export poster.json --ids badge --format png --if-revision 4
liris draw export-selection poster.json badge.png --ids badge --format png --if-revision 4
```

Omit the IDs to use the saved selection. Use `-` as output to write bytes to stdout. The preview reports the crop's document position and whole-unit dimensions. The export starts at its own top-left origin. The original project and its history stay intact.

Visible locked artwork exports with its group. Hidden artwork and guides are omitted. Pick a clipped group to preserve its clip. Vector files can retain shapes behind the clip as editable geometry. Choose PNG to deliver only painted pixels or to include raster artwork. Selections that need unsupported live dependencies or a backdrop are refused.

### Duplicate a material graph branch

Open **Sculpt → Material graph → Duplicate nodes** and choose one or more source nodes. Set an offset, name the copies if needed and choose whether to retain incoming connections from unselected nodes. Review new IDs and wires before duplicating. Existing output assignments stay in place. Reassign an output when you're ready to try the edited branch.

```text
liris sculpt preview-material-duplicate material.json '{"nodes":["roughness","normal"],"incoming":"keep","offset":[40,40],"ids":{"normal":"alternate-normal"}}' --if-revision 4
liris sculpt duplicate-material-nodes material.json '{"nodes":["roughness","normal"],"incoming":"keep","offset":[40,40],"ids":{"normal":"alternate-normal"}}' --if-revision 4
```

Internal wires always connect the copies. With `"incoming":"omit"`, reconnect any required input before previewing that copy. A bypassed node requires a connected source. Copies use current effective parameter values. Existing controls, presets and comments stay with the original graph. Undo removes the new nodes and their wires together.

### Transfer material nodes between projects

Open **Sculpt → Material graph → Transfer nodes…**. Select the nodes to export and download the branch JSON. In the destination graph, choose **Paste a branch file**, adjust the offset and review the result. **Keep internal links** reconnects selected nodes to each other. Foreign inputs remain disconnected unless you choose a compatible destination node. **Detach all links** pastes the nodes without wires.

Run this example in an empty directory.

```sh
liris sculpt new-material donor.json --preset sbs --name 'Pebble glaze' --seed 13
liris sculpt connect-material donor.json normal source roughness --if-revision 0
liris sculpt new-material target.json --preset sbs --name 'Bottle glaze' --seed 99
liris sculpt export-material-branch donor.json --node roughness --node normal --if-revision 1 > branch.json
liris sculpt preview-paste-material-branch target.json branch.json --bind gradient=gradient --id normal=pebble-normal --if-revision 0 > reviewed.json
liris sculpt paste-material-branch target.json branch.json --bind gradient=gradient --id normal=pebble-normal --if-revision 0
liris sculpt material-node-png target.json pebble-normal pebble.png --width 32 --height 24 --if-revision 1
```

Review the new IDs, positions and connections before applying. Output assignments and the destination seed stay in place. Noise and random nodes can look different when the seeds differ. Branches carry procedural nodes and effective control values. Project assets, assignments, exposed-control definitions, presets and comments stay with their projects. Missing inputs are listed. Reconnect them before rendering the pasted branch. One Undo removes all pasted nodes and their wires.

### Save and restore named worksheet views

Choose **Saved views** in a worksheet to save its current frozen panes and range filter under a name. Review a saved view before restoring it. The filter uses current cell values, including calculated formulas, and the review reports which data rows will be visible. Rename or replace a view to keep its stable ID. Undo restores the previous settings in one step.

This example starts from a sheet with panes frozen at B2. It changes the panes to C2 before restoring the saved view.

```text
liris docs save-sheet-view inventory.json sheet-1 north 'North inventory' --if-revision 4
liris docs read-sheet-views inventory.json sheet-1 --if-revision 5
liris docs set-freeze-panes inventory.json sheet-1 C2 --if-revision 5
liris docs preview-sheet-view inventory.json sheet-1 north --if-revision 6
liris docs restore-sheet-view inventory.json sheet-1 north --if-revision 6
```

Saved views belong to a single worksheet in the native project. XLSX carries the active supported freeze boundary and filter. Saved names, zoom and cell selection are outside XLSX exchange. Restoring a view leaves cell inputs, formatting, charts and manually hidden rows in place.

### Find and fit an artboard

Use **Active artboard** in Draw or Canvas to select a board and fit it in the viewport. With that chooser focused, use **Home**, **Page Up**, **Page Down** and **End** to navigate the saved order. The same actions are in **Zoom options**.

```text
liris draw navigate-artboard drawing.json 2 --if-revision 4
liris canvas navigate-artboard drawing.json 'name:Detail view' --if-revision 4
liris draw proof-artboard drawing.json next detail.png --from id:main --if-revision 4
```

Board numbers start at one. Use an exact name or ID, or prefix a selector with `name:`, `id:` or `number:`. Relative commands require a starting board, and previous or next stops at the ends. Navigation reads the saved revision and fits locally without saving a camera. The transparent PNG proof fits within 1536 pixels per edge and protects existing destinations. Use `-` for PNG bytes on stdout.

### Preserve a native InDesign raster crop

When native story recovery verifies a simple raster viewport, **Imported artwork** keeps the image's saved scale and offset. Supply a PNG or JPEG with the same source aspect ratio. The page proof shows transparent padding where the frame extends beyond the image.

```text
liris canvas inspect-indd-stories brochure.indd
liris canvas import-indd-stories book.json brochure.indd --allow-loss true
liris canvas preview-publication-relink book.json imported-graphic-1 replacement.png review.png --if-revision 0
liris canvas relink-publication-artwork book.json imported-graphic-1 replacement.png --if-revision 0
```

For an approved cached JPEG, choose the original native publication in **Restore cached artwork**. Cached JPEGs can be reduced. For a supplied replacement, the crop comes from the saved project. Cache review checks it against the original native file, revision and placement before saving. Supported InDesign 3 picture paths use closed lines and Bézier curves with even-odd fill. The report identifies these placements as `verified-native-clipping` in the artwork list. The source path can contain up to 32 contours and 1,024 anchors in total. Unverified clipping paths keep the artwork unresolved. Older recovered projects and frames without verified viewports keep the labeled centered-cover behavior. Native artwork and linked files are never opened implicitly.

### Restore verified TIFF artwork from an InDesign cache

In **Imported artwork** or **Restore cached artwork**, choose the exact INDD or INDT used for story recovery. Review the proposed page with the saved crop and any transparent padding. Apply with the same revision and review token. A batch can mix JPEG and supported TIFF caches.

```text
liris canvas preview-native-cached-artwork book.json imported-graphic-1 brochure.indd --if-revision 0 --proof-output page.png
liris canvas place-native-cached-artwork book.json imported-graphic-1 brochure.indd --if-revision 0 --plan REVIEW_TOKEN
```

A supported cache uses 8-bit grayscale, RGB or straight RGBA TIFF strips, uncompressed or LZW, in default color and sample order. A TIFF needs a verified viewport and a matching frame. Use the explicit page crop in **Restore cached artwork** for a supported crossing frame. Placement stores pixels as PNG without the TIFF metadata. Reduced caches can need one row of proxy rounding. Linked originals stay unopened.

### Copy a retained revision to an editable project

In **Projects → Revision history**, choose an identified Undo, current or Redo entry under **Copy a saved revision**. Preview its artwork where available, then download an editable project at revision zero. The source file and its history cursor stay as they are.

```text
liris photo list-revisions photo.json --if-revision 7
liris photo render-revision photo.json 3 --if-revision 7 > reviewed.png
liris photo copy-revision photo.json 3 retouch-copy.json --if-revision 7
```

Use the latest write revision as the guard and the listed saved ID as the target. Pass a new .json destination to have Liris refuse clobbering a file, or use `-` for stdout. Hidden layers and their embedded assets stay editable. Unrelated Undo and Redo content, named versions, local comments, handoff notes and sync settings stay with the original project. The copy may still contain metadata in retained media. Liris refuses embedded Smart Object projects that cannot be verified as standalone snapshots. The destination is a new file and follows local file creation permissions.

### Author a reusable artwork recipe

In **Draw or Canvas → Projects → Editing actions**, choose **New artwork recipe**. Add, reorder or disable steps and give each a target role. **Review step targets** checks the definition. Map each enabled role to a distinct layer, choose a proof artboard and compare **Before** and **After**. Download the recipe to use in another project, or choose **Replay action** to save the reviewed edits together. Undo restores the prior artwork.

```sh
liris draw author-action --spec '{"version":2,"name":"Proof accent","steps":[{"target":"subject","enabled":true,"edit":{"kind":"move","dx":12,"dy":4}},{"target":"subject","enabled":true,"edit":{"kind":"fill","color":"#a9532b"}},{"target":"subject","enabled":false,"edit":{"kind":"opacity","value":0.65}}]}' > action.json
liris draw inspect-action action.json
liris draw preview-action artwork.json action.json --map '{"subject":"mark"}' --proof-output review.png --if-revision 0
liris draw replay-action artwork.json action.json --map '{"subject":"mark"}' --if-revision 0
```

Version two supports relative motion on untransformed layers and literal fill, stroke and opacity on ordinary visible, unlocked top-level vectors. Paint steps refuse linked paints, gradients or patterns in the field being changed. Artboard proofs are limited to two million pixels. Recipe files carry no source paths and run only on explicit replay. Captured version-one actions still use the existing capture and replay workflow.

### Refine the coverage of a Photo layer mask

Open **Layer mask → Refine mask** on a raster layer with a saved mask. Choose Expand, Contract, Border or Invert. The grayscale proof shows stored coverage before feather and density. White reveals, black hides and gray partially reveals. Apply saves one editable mask change and Undo restores the previous coverage. Component definitions and linked replicas require an independent raster layer for refinement.

```sh
liris photo import portrait.json source.png --id image
liris photo apply portrait.json '[{"op":"add_mask","id":"image","from":"alpha"}]' --if-revision 0
spec='{"kind":"expand","radius":1,"footprint":"round"}'
liris photo preview-mask-refinement portrait.json image --spec "$spec" --if-revision 1 --output reviewed.png
liris photo refine-mask portrait.json image --spec "$spec" --if-revision 1
```

The example uses source transparency to initialize the mask. On a layer with an existing mask, start at Preview with the current revision. Square uses neighboring maximum or minimum coverage. Round adds a one-pixel radial falloff and has a smaller work budget. Border is expanded minus contracted coverage. Invert complements each stored value. Pixels outside the layer’s mask are transparent. The source image, mask feather, density and enabled state stay editable and unchanged.

### Show a live trend inside a worksheet cell

In **Sheets → Sparklines**, choose a blank destination and a local row or column with two to 128 cells. Choose a line, column or win/loss chart and review the current values before applying. Line markers are optional. Blank, text and error values appear as gaps. Hidden rows are omitted. Sparklines follow recalculated formulas. Removing a sparkline keeps its source data, and Undo restores the chart.

This example uses an existing workbook with worksheet `sheet-1`, revision 1, values across A1:D1 and a blank E1.

```sh
charts='[{"cell":"E1","range":"A1:D1","kind":"line","markers":true}]'
liris docs preview-sparklines trends.json sheet-1 '{"action":"set","charts":[{"cell":"E1","range":"A1:D1","kind":"line","markers":true}]}' --if-revision 1
liris docs set-sparklines trends.json sheet-1 "$charts" --if-revision 1
liris docs read-sparklines trends.json sheet-1 --if-revision 2
liris docs export trends.json trends.xlsx --format xlsx
```

XLSX carries supported same-sheet definitions with individual chart axes. The Accent 1 color uses the receiving app’s default workbook theme. Sort and remove-duplicates leave sparklines at their cell addresses and refuse ranges that would move those destinations. Custom axes, cross-sheet sources and hidden columns are outside the supported exchange subset. Use the native project for Undo. CSV and TSV cannot contain sparklines and refuse to export a worksheet with them.

### Pin and read color samples in Photo

Open **Color samplers** from the Photo project menu. Place a point with the coordinate map or enter X and Y for exact placement. Show the markers on the artwork if you want to keep them visible while editing. Move or delete a point by selecting it. Add, move, delete and clear are undoable. Readouts use the saved composite at the current revision.

```sh
liris photo import samples.json source.png --id image
liris photo add-sampler-point samples.json shade --x 2.5 --y 1.5 --if-revision 0
liris photo read-sampler-points samples.json --size 3 --if-revision 1
liris photo move-sampler-point samples.json shade --x 4.5 --y 2.5 --if-revision 1
liris photo read-sampler-points samples.json --if-revision 2
```

Here the source is at least five pixels wide and three high. Coordinates start at zero on the top left of the document and snap to the containing pixel. The native project keeps up to ten sampler IDs. Reads report straight RGBA8 of the native rendered composite. Compositing can quantize colors at low alpha. Wider sample windows use alpha-weighted RGB, average alpha and clip at the canvas edge. After a crop or resize, fixed coordinates can become outside the canvas. The current workflow uses a plain static Photo canvas within the native PNG render budget. Sampler marks stay out of image exports.
